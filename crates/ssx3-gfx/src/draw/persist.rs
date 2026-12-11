//! Recorded pipeline descriptors and their background writer.
//! No driver objects or game data.

use super::{FragKey, PipeKey, Prewarm};
use ssx3_core::hash::HashSet;
use ssx3_render::gpu::Program;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

/// Key-file magic: the hard compatibility boundary. A change that alters the
/// record layout or the constructor domain keys map into must bump this (or
/// explicitly reject/migrate the affected records); see `parse_soft`.
const MAGIC: &[u8; 8] = b"SSX3PLK1";
/// Header layout: magic, renderer hash, key count, checksum.
const RENDERER: std::ops::Range<usize> = 8..16;
const COUNT: std::ops::Range<usize> = 16..18;
const SUM: std::ops::Range<usize> = 18..26;
const HEADER: usize = SUM.end;
const RECORD: usize = 24;
// Record layout: kind, blend flag, blend factors and operation, depth state,
// program, lighting paths, keyed flag and fragment key, age.
const KIND: usize = 0;
const BLEND_FLAG: usize = 1;
const BLEND_SRC: usize = 2;
const BLEND_DST: usize = 3;
const BLEND_OP: usize = 4;
const DEPTH: usize = 5;
const DEPTH_WRITE: usize = 6;
const WRITE_MASK: usize = 7;
/// The widest mask (`wgpu::ColorWrites` red, green, blue and alpha).
const WRITE_MASK_MAX: u8 = 15;
const PROGRAM: usize = 8;
const LIT: std::ops::Range<usize> = 9..13;
/// A keyed pipeline's [`FragKey`]: flag, then flags, `tfx`, `atst`, `side`,
/// `src_mode`, `c_kind` (all zero when not keyed).
const KEYED: usize = 13;
const K_FLAGS: std::ops::Range<usize> = 14..18;
const K_TFX: usize = 18;
const K_ATST: usize = 19;
const K_SIDE: usize = 20;
const K_SRC_MODE: usize = 21;
const K_C_KIND: usize = 22;
/// The renderer changes the key has been through without a draw asking for
/// it ([`MAX_AGE`]). A file from before ages has 0 here; a build from before
/// refuses a record with another value.
const AGE: usize = 23;
/// A key no draw asks for is kept through this many renderer changes and
/// dropped at the next. So what the renderer has stopped using leaves the
/// file, and what one short run after an update did not draw stays.
const MAX_AGE: u8 = 2;
/// At most this many generic keys are recorded, and as many keyed ones (a
/// budget of their own: they never take a generic key's place); pipelines
/// past that are created on demand.
const MAX_KEYS: usize = 512;
/// The file's records at most: 1024, so 26 + 1024 × 24 = 24,602 bytes.
const MAX_RECORDS: usize = 2 * MAX_KEYS;
const FILE: &str = "ssx3-pipeline-keys.bin";
/// Present from the start of pipeline setup until its prewarm ends ([`start`]).
const MARKER: &str = "ssx3-pipeline-prewarm.running";

pub(super) const FNV_BASIS: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

pub(super) fn hash(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME);
    }
    h
}

/// Freshness identity for saved keys. Any descriptor, shader or layout change
/// moves it; a mismatch means stale, not corrupt (see `parse_soft`).
pub(super) fn renderer_hash() -> u64 {
    static HASH: OnceLock<u64> = OnceLock::new();
    *HASH.get_or_init(|| {
        let mut h = hash(include_bytes!("../draw.rs"), FNV_BASIS);
        // This file (the record format and what it maps to) and the driver
        // envelope invalidate too.
        h = hash(include_bytes!("persist.rs"), h);
        h = hash(include_bytes!("driver_cache.rs"), h);
        for source in super::GPUVU_SOURCES {
            h = hash(source.as_bytes(), h);
        }
        for source in [
            include_str!("../shadow.wgsl"),
            include_str!("../gpuvu/clip_depth.wgsl"),
        ]
        .into_iter()
        .chain(super::LAYERS_SOURCES)
        {
            h = hash(source.as_bytes(), h);
        }
        // The program numbers saved in the records, and what they draw.
        for v in 0..=u8::MAX {
            if let Some(p) = Program::from_u8(v) {
                h = hash(&[v], h);
                h = hash(p.vs_entry().as_bytes(), h);
            }
        }
        h = hash(
            &(std::mem::size_of::<crate::gs::Vtx>() as u64).to_le_bytes(),
            h,
        );
        hash(&super::BATCH_BYTES.to_le_bytes(), h)
    })
}

/// One table per enum, read both ways, so the file cannot drift from wgpu's
/// numbering: `decode` indexes, `encode` takes the position.
const FACTORS: [wgpu::BlendFactor; 13] = {
    use wgpu::BlendFactor as F;
    [
        F::Zero,
        F::One,
        F::Src,
        F::OneMinusSrc,
        F::SrcAlpha,
        F::OneMinusSrcAlpha,
        F::Dst,
        F::OneMinusDst,
        F::DstAlpha,
        F::OneMinusDstAlpha,
        F::SrcAlphaSaturated,
        F::Constant,
        F::OneMinusConstant,
    ]
};
const OPERATIONS: [wgpu::BlendOperation; 5] = {
    use wgpu::BlendOperation as O;
    [O::Add, O::Subtract, O::ReverseSubtract, O::Min, O::Max]
};
const COMPARES: [wgpu::CompareFunction; 8] = {
    use wgpu::CompareFunction as C;
    [
        C::Never,
        C::Less,
        C::Equal,
        C::LessEqual,
        C::Greater,
        C::NotEqual,
        C::GreaterEqual,
        C::Always,
    ]
};

/// A value wgpu would not accept encodes out of range, which `decode` refuses.
fn table_index<T: PartialEq>(table: &[T], v: T) -> u8 {
    table
        .iter()
        .position(|e| *e == v)
        .unwrap_or(u8::MAX as usize) as u8
}

fn factor(v: u8) -> Option<wgpu::BlendFactor> {
    FACTORS.get(v as usize).copied()
}

fn operation(v: u8) -> Option<wgpu::BlendOperation> {
    OPERATIONS.get(v as usize).copied()
}

fn compare(v: u8) -> Option<wgpu::CompareFunction> {
    COMPARES.get(v.checked_sub(1)? as usize).copied()
}

/// The record kinds ([`Prewarm`]).
const KIND_CPU: u8 = 0;
const KIND_GPU: u8 = 1;
const KIND_SHADOW: u8 = 2;
const KIND_LAYERS: u8 = 3;

/// `None` for a key the record cannot hold (a fragment-key field over 255).
fn encode(key: Prewarm) -> Option<[u8; RECORD]> {
    let (kind, pipe, program, lit, fk) = match key {
        Prewarm::Cpu(k, fk) => (KIND_CPU, Some(k), 0, 0, fk),
        Prewarm::Gpu(k, p, lit, fk) => (KIND_GPU, Some(k), p as u8, lit, fk),
        Prewarm::Shadow(p) => (KIND_SHADOW, None, p as u8, 0, None),
        Prewarm::Layers(k, fk) => (KIND_LAYERS, Some(k), 0, 0, fk),
    };
    let mut b = [0; RECORD];
    if let Some(f) = fk {
        b[KEYED] = 1;
        b[K_FLAGS].copy_from_slice(&f.flags.to_le_bytes());
        for (at, v) in [
            (K_TFX, f.tfx),
            (K_ATST, f.atst),
            (K_SIDE, f.side),
            (K_SRC_MODE, f.src_mode),
            (K_C_KIND, f.c_kind),
        ] {
            b[at] = u8::try_from(v).ok()?;
        }
    }
    b[KIND] = kind;
    if let Some(k) = pipe {
        if let Some((src, dst, op)) = k.blend {
            b[BLEND_FLAG] = 1;
            b[BLEND_SRC] = table_index(&FACTORS, src);
            b[BLEND_DST] = table_index(&FACTORS, dst);
            b[BLEND_OP] = table_index(&OPERATIONS, op);
        }
        // The file numbers compares from 1, as wgpu does.
        b[DEPTH] = table_index(&COMPARES, k.depth).wrapping_add(1);
        b[DEPTH_WRITE] = u8::from(k.depth_write);
        b[WRITE_MASK] = k.write;
    }
    b[PROGRAM] = program;
    b[LIT].copy_from_slice(&lit.to_le_bytes());
    Some(b)
}

/// The record's fragment key: `Some(None)` when not keyed, `None` if invalid.
fn decode_frag_key(b: &[u8]) -> Option<Option<FragKey>> {
    match b[KEYED] {
        0 if b[KEYED..AGE].iter().all(|&v| v == 0) => Some(None),
        1 => Some(Some(FragKey {
            flags: u32::from_le_bytes(b[K_FLAGS].try_into().ok()?),
            tfx: b[K_TFX].into(),
            atst: b[K_ATST].into(),
            side: b[K_SIDE].into(),
            src_mode: b[K_SRC_MODE].into(),
            c_kind: b[K_C_KIND].into(),
        })),
        _ => None,
    }
}

fn decode(b: &[u8]) -> Option<Prewarm> {
    if b.len() != RECORD || b[AGE] > MAX_AGE {
        return None;
    }
    let fk = decode_frag_key(b)?;
    if b[KIND] == KIND_SHADOW {
        if b[BLEND_FLAG..PROGRAM].iter().any(|&v| v != 0)
            || b[LIT].iter().any(|&v| v != 0)
            || fk.is_some()
        {
            return None;
        }
        return Some(Prewarm::Shadow(Program::from_u8(b[PROGRAM])?));
    }
    let blend = match b[BLEND_FLAG] {
        0 if b[BLEND_SRC..=BLEND_OP].iter().all(|&v| v == 0) => None,
        1 => Some((
            factor(b[BLEND_SRC])?,
            factor(b[BLEND_DST])?,
            operation(b[BLEND_OP])?,
        )),
        _ => return None,
    };
    // wgpu rejects Min and Max unless both factors are One.
    if let Some((s, d, wgpu::BlendOperation::Min | wgpu::BlendOperation::Max)) = blend {
        if (s, d) != (wgpu::BlendFactor::One, wgpu::BlendFactor::One) {
            return None;
        }
    }
    if b[DEPTH_WRITE] > 1 || b[WRITE_MASK] > WRITE_MASK_MAX {
        return None;
    }
    let pipe = PipeKey {
        blend,
        depth: compare(b[DEPTH])?,
        depth_write: b[DEPTH_WRITE] != 0,
        write: b[WRITE_MASK],
    };
    let lit = u32::from_le_bytes(b[LIT].try_into().ok()?);
    match b[KIND] {
        KIND_CPU if b[PROGRAM] == 0 && lit == 0 => Some(Prewarm::Cpu(pipe, fk)),
        KIND_LAYERS if b[PROGRAM] == 0 && lit == 0 => Some(Prewarm::Layers(pipe, fk)),
        KIND_GPU if lit <= super::ALL_LIT_PATHS => {
            Some(Prewarm::Gpu(pipe, Program::from_u8(b[PROGRAM])?, lit, fk))
        }
        _ => None,
    }
}

/// The file for `keys`, each with its age.
fn serialize(keys: &[(Prewarm, u8)], renderer: u64) -> Vec<u8> {
    let mut body = Vec::with_capacity(keys.len() * RECORD);
    for &(key, age) in keys {
        let mut record = encode(key).expect("recorded keys encode");
        record[AGE] = age;
        body.extend_from_slice(&record);
    }
    let mut out = Vec::with_capacity(HEADER + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&renderer.to_le_bytes());
    out.extend_from_slice(&(keys.len() as u16).to_le_bytes());
    out.extend_from_slice(&hash(&body, FNV_BASIS).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// The keys file with an explicit renderer identity: every record that still
/// decodes, with its age, plus whether the file hash matches `renderer` (a
/// mismatch is stale). Records a renderer change orphans (reshuffled
/// programs, retired paths) fail `decode` and are skipped instead of
/// rejecting the file; what decodes is a valid key for the current
/// constructors (see the compatibility rule at `MAGIC`). Under that rule
/// the worst case for a stale record is a wasted compile at each start
/// until it has aged out ([`MAX_AGE`]).
fn parse_soft(bytes: &[u8], renderer: u64) -> Option<(Vec<(Prewarm, u8)>, bool)> {
    if bytes.len() < HEADER || bytes.len() > HEADER + MAX_RECORDS * RECORD || &bytes[..8] != MAGIC {
        return None;
    }
    let current = u64::from_le_bytes(bytes[RENDERER].try_into().ok()?) == renderer;
    let count = u16::from_le_bytes(bytes[COUNT].try_into().ok()?) as usize;
    let body = &bytes[HEADER..];
    if count > MAX_RECORDS || body.len() != count * RECORD {
        return None;
    }
    if u64::from_le_bytes(bytes[SUM].try_into().ok()?) != hash(body, FNV_BASIS) {
        return None;
    }
    let mut seen = HashSet::default();
    let mut keys = Vec::with_capacity(count);
    for record in body.chunks_exact(RECORD) {
        if let Some(key) = decode(record) {
            if seen.insert(key) {
                keys.push((key, record[AGE]));
            }
        }
    }
    Some((keys, current))
}

/// The cache folder, if any; none keeps nothing.
pub(super) fn dir() -> Option<PathBuf> {
    ssx3_core::platform_paths::cache_dir()
}

/// Older than this, a temp file is a crashed run's.
const STALE_TMP_AGE: Duration = Duration::from_secs(3600);

/// Remove temporary files a crashed run left behind ([`STALE_TMP_AGE`]).
fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > STALE_TMP_AGE));
        if old && name.starts_with("ssx3-") && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A file's bytes, unless it is missing or unreadable. A file over `max`
/// comes back empty, which every parser rejects as corrupt.
pub(super) fn read_capped(path: &Path, max: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > max {
        bytes.clear();
    }
    Some(bytes)
}

/// A saved file's bytes ([`read_capped`]); starting `fresh`, none, and the
/// file is deleted.
pub(super) fn read_saved(path: &Path, max: usize, fresh: bool) -> Option<Vec<u8>> {
    if fresh {
        let _ = std::fs::remove_file(path);
        return None;
    }
    read_capped(path, max)
}

/// Atomic replace; the temporary name is per process so two running copies
/// cannot write over each other's half-finished file.
pub(super) fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(temp, path)
}

type Job = Box<dyn FnOnce() + Send>;

/// Writes run on their own thread; a cut-off write leaves the last complete file.
pub(super) struct Writer {
    tx: Option<mpsc::Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    /// `None` if the thread cannot start: nothing is written then.
    pub(super) fn start() -> Option<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("pipeline-writer".into())
            .spawn(move || rx.into_iter().for_each(|job| job()))
            .ok()?;
        Some(Self {
            tx: Some(tx),
            thread: Some(thread),
        })
    }

    pub(super) fn run(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Box::new(job));
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Mark setup's start; `true` if the last start did not finish.
pub(super) fn start() -> Option<(StartMark, bool)> {
    let dir = dir()?;
    eprintln!("[gfx] pipeline files in {}", dir.display());
    Some(start_in(&dir))
}

fn start_in(dir: &Path) -> (StartMark, bool) {
    let mark = dir.join(MARKER);
    let found = mark.exists();
    // Without a marker nothing would guard this start: begin without the
    // saved files as well.
    let written = write(&mark, b"");
    if found {
        eprintln!(
            "[gfx] the last start did not finish preparing its pipelines: starting without the saved pipelines"
        );
    } else if let Err(e) = &written {
        eprintln!(
            "[gfx] cannot write {}: {e}: starting without the saved pipelines",
            mark.display()
        );
    }
    (StartMark(mark), found || written.is_err())
}

/// Setup marker: removed on drop, kept on panic.
pub(super) struct StartMark(PathBuf);

impl Drop for StartMark {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// At most one key-file write per interval; the rest waits for the next flush.
const KEY_FLUSH_EVERY: Duration = Duration::from_secs(1);

pub(super) struct KeyStore {
    path: PathBuf,
    renderer: u64,
    /// Each with its age (`AGE`).
    keys: Vec<(Prewarm, u8)>,
    seen: HashSet<Prewarm>,
    dirty: bool,
    last_write: Option<Instant>,
    writer: Arc<Writer>,
    /// The keys came from another renderer's file: the prewarm compiles the
    /// generic ones synchronously during setup.
    stale: bool,
}

impl KeyStore {
    /// The saved keys, or none with `fresh` (the file is then rewritten
    /// empty).
    pub(super) fn open(writer: Arc<Writer>, fresh: bool) -> Option<Self> {
        let folder = dir()?;
        let path = folder.join(FILE);
        writer.run(move || sweep(&folder));
        Some(Self::at(path, renderer_hash(), writer, fresh))
    }

    pub(super) fn at(path: PathBuf, renderer: u64, writer: Arc<Writer>, fresh: bool) -> Self {
        let bytes = read_capped(&path, HEADER + MAX_RECORDS * RECORD);
        let (mut keys, current) = (!fresh)
            .then(|| bytes.as_deref().and_then(|b| parse_soft(b, renderer)))
            .flatten()
            .unwrap_or_default();
        // Another renderer's file: its keys are one change older, and those
        // past `MAX_AGE` go. It is rewritten under the current hash, as a
        // corrupt or unfinished one is (empty).
        if !current {
            keys.retain_mut(|(_, age)| {
                *age += 1;
                *age <= MAX_AGE
            });
        }
        let stale = !current && !keys.is_empty();
        let seen = keys.iter().map(|&(key, _)| key).collect();
        let mut store = Self {
            path,
            renderer,
            keys,
            seen,
            dirty: !current && bytes.is_some(),
            last_write: None,
            writer,
            stale,
        };
        store.flush_due();
        store
    }

    pub(super) fn keys(&self) -> Vec<Prewarm> {
        self.keys.iter().map(|&(key, _)| key).collect()
    }

    /// Whether the keys came from another renderer's file (see the field).
    /// This says nothing about the driver blob, which has its own validity
    /// check.
    pub(super) fn stale(&self) -> bool {
        self.stale
    }

    /// Whether no draw has asked for recorded `key` since a renderer change:
    /// its pipeline waits to be asked for ([`KeyStore::record`]).
    pub(super) fn unasked(&self, key: Prewarm) -> bool {
        self.keys.iter().any(|&(k, age)| k == key && age > 0)
    }

    /// A draw asked for `key`: a new one is added while its kind has room,
    /// and one that had aged is as new again.
    pub(super) fn record(&mut self, key: Prewarm) {
        if self.seen.contains(&key) {
            let aged = self.keys.iter_mut().find(|(k, age)| *k == key && *age > 0);
            if let Some((_, age)) = aged {
                *age = 0;
                self.dirty = true;
                self.flush_due();
            }
            return;
        }
        if encode(key).is_none() {
            return;
        }
        let keyed = key.frag_key().is_some();
        let same_kind = self
            .keys
            .iter()
            .filter(|(k, _)| k.frag_key().is_some() == keyed);
        if same_kind.count() < MAX_KEYS {
            self.seen.insert(key);
            self.keys.push((key, 0));
            self.dirty = true;
            self.flush_due();
        }
    }

    pub(super) fn flush_due(&mut self) {
        let due = self
            .last_write
            .is_none_or(|t| t.elapsed() >= KEY_FLUSH_EVERY);
        if self.dirty && due {
            self.dirty = false;
            self.last_write = Some(Instant::now());
            let (path, bytes) = (self.path.clone(), serialize(&self.keys, self.renderer));
            self.writer.run(move || {
                let _ = write(&path, &bytes);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Prewarm {
        Prewarm::Gpu(
            PipeKey {
                blend: Some((
                    wgpu::BlendFactor::One,
                    wgpu::BlendFactor::DstAlpha,
                    wgpu::BlendOperation::Add,
                )),
                depth: wgpu::CompareFunction::GreaterEqual,
                depth_write: true,
                write: 15,
            },
            Program::Mat5Snow,
            3,
            None,
        )
    }

    fn keyed_sample() -> Prewarm {
        let Prewarm::Gpu(k, p, lit, None) = sample() else {
            unreachable!()
        };
        let fk = FragKey {
            flags: 1 | 2 | 2048 | 0x40000,
            tfx: 1,
            atst: 6,
            side: 2,
            src_mode: 1,
            c_kind: 3,
        };
        Prewarm::Gpu(k, p, lit, Some(fk))
    }

    /// Both directions read one table per enum: every blend and depth state
    /// wgpu accepts must come back the same, and Min or Max with other
    /// factors than One (which wgpu rejects) not at all.
    #[test]
    fn every_key_value_round_trips() {
        use wgpu::{BlendFactor as F, BlendOperation as O, CompareFunction as C};
        let factors = [
            F::Zero,
            F::One,
            F::Src,
            F::OneMinusSrc,
            F::SrcAlpha,
            F::OneMinusSrcAlpha,
            F::Dst,
            F::OneMinusDst,
            F::DstAlpha,
            F::OneMinusDstAlpha,
            F::SrcAlphaSaturated,
            F::Constant,
            F::OneMinusConstant,
        ];
        let ops = [O::Add, O::Subtract, O::ReverseSubtract, O::Min, O::Max];
        let depths = [
            C::Never,
            C::Less,
            C::Equal,
            C::LessEqual,
            C::Greater,
            C::NotEqual,
            C::GreaterEqual,
            C::Always,
        ];
        for &src in &factors {
            for &dst in &factors {
                for &op in &ops {
                    for &depth in &depths {
                        let key = PipeKey {
                            blend: Some((src, dst, op)),
                            depth,
                            depth_write: true,
                            write: 15,
                        };
                        let valid =
                            !matches!(op, O::Min | O::Max) || (src, dst) == (F::One, F::One);
                        for key in [Prewarm::Cpu(key, None), Prewarm::Layers(key, None)] {
                            assert_eq!(decode(&encode(key).unwrap()), valid.then_some(key));
                        }
                    }
                }
            }
        }
        let mut dual_source = encode(sample()).unwrap();
        dual_source[BLEND_SRC] = 13;
        assert_eq!(decode(&dual_source), None);
    }

    #[test]
    fn an_unfinished_start_begins_afresh() {
        let dir = std::env::temp_dir().join(format!("ssx3-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, mark) = (dir.join(FILE), dir.join(MARKER));
        let open = |fresh| KeyStore::at(file.clone(), 9, Arc::new(Writer::start().unwrap()), fresh);
        let mut store = open(false);
        store.record(sample());
        drop(store);
        let (started, unfinished) = start_in(&dir);
        assert!(!unfinished && mark.exists());
        drop(started); // Finished: the marker goes.
        assert!(!mark.exists());
        assert_eq!(open(false).keys(), vec![sample()]);
        std::mem::forget(start_in(&dir).0); // The process died.
        let (started, unfinished) = start_in(&dir);
        assert!(unfinished);
        assert!(open(unfinished).keys().is_empty());
        drop(started);
        assert!(!mark.exists());
        assert!(open(false).keys().is_empty()); // The file was rewritten empty.
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn an_unwritable_marker_begins_afresh() {
        let id = std::process::id();
        let dir = std::env::temp_dir().join(format!("ssx3-unwritable-{id}"));
        let file = std::env::temp_dir().join(format!("ssx3-unwritable-keys-{id}.bin"));
        // A regular file where the folder should be: the marker cannot be
        // written under it.
        std::fs::write(&dir, b"").unwrap();
        let open = |fresh| KeyStore::at(file.clone(), 9, Arc::new(Writer::start().unwrap()), fresh);
        let mut store = open(false);
        store.record(sample());
        drop(store);
        let (started, unfinished) = start_in(&dir);
        assert!(unfinished);
        drop(started);
        assert_eq!(open(false).keys(), vec![sample()]); // The key file is valid,
        assert!(open(unfinished).keys().is_empty()); // but not used.
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_file(&dir).unwrap();
    }

    #[test]
    fn sweep_removes_only_old_temp_files() {
        let dir = std::env::temp_dir().join(format!("ssx3-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(7200);
        let make = |name: &str, aged: bool| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            if aged {
                f.set_modified(old).unwrap();
            }
        };
        make("ssx3-pipeline-keys.123.tmp", true); // A crashed run's: removed.
        make("ssx3-pipeline-keys.456.tmp", false); // Still being written.
        make("other.789.tmp", true); // Not ours.
        make("ssx3-pipeline-keys.bin", true);
        sweep(&dir);
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "other.789.tmp",
                "ssx3-pipeline-keys.456.tmp",
                "ssx3-pipeline-keys.bin"
            ]
        );
        for name in left {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_fresh_start_deletes_the_saved_file() {
        let path = std::env::temp_dir().join(format!("ssx3-fresh-{}.bin", std::process::id()));
        std::fs::write(&path, b"saved").unwrap();
        assert_eq!(read_saved(&path, 16, false), Some(b"saved".to_vec()));
        assert_eq!(read_saved(&path, 16, true), None);
        assert!(!path.exists());
        assert_eq!(read_saved(&path, 16, false), None);
    }

    /// A keyed pipeline's key comes back whole, for each kind it applies to;
    /// a field the record cannot hold is not recorded.
    #[test]
    fn keyed_records_round_trip() {
        let Prewarm::Gpu(k, _, _, fk) = keyed_sample() else {
            unreachable!()
        };
        for key in [keyed_sample(), Prewarm::Cpu(k, fk), Prewarm::Layers(k, fk)] {
            assert_eq!(decode(&encode(key).unwrap()), Some(key));
        }
        let mut wide = fk.unwrap();
        wide.c_kind = 256;
        assert_eq!(encode(Prewarm::Cpu(k, Some(wide))), None);
        let good = encode(keyed_sample()).unwrap();
        let refused = |at: usize, v: u8| {
            let mut b = good;
            b[at] = v;
            decode(&b).is_none()
        };
        assert!(refused(KEYED, 2)); // keyed flag
        let mut keyed_shadow = encode(Prewarm::Shadow(Program::Mat6Skin)).unwrap();
        keyed_shadow[KEYED] = 1;
        assert!(decode(&keyed_shadow).is_none()); // a keyed shadow pipeline
        let mut unkeyed = good;
        unkeyed[KEYED] = 0;
        assert!(decode(&unkeyed).is_none()); // key fields left without the flag
    }

    #[test]
    fn out_of_range_records_are_refused() {
        let good = encode(sample()).unwrap();
        assert_eq!(decode(&good), Some(sample()));
        let refused = |at: usize, v: u8| {
            let mut b = good;
            b[at] = v;
            decode(&b).is_none()
        };
        assert!(refused(KIND, 3)); // kind
        assert!(refused(KIND, KIND_CPU)); // a CPU key with a program and lighting paths
        assert!(refused(KIND, KIND_SHADOW)); // a shadow key with blend and depth fields
        assert!(refused(BLEND_FLAG, 2)); // blend flag
        assert!(refused(BLEND_FLAG, 0)); // blend off with its factors left
        assert!(refused(BLEND_SRC, 13)); // dual-source factor
        assert!(refused(BLEND_OP, 5)); // blend operation
        assert!(refused(DEPTH, 0) && refused(DEPTH, 9)); // depth compare
        assert!(refused(DEPTH_WRITE, 2)); // depth write
        assert!(refused(WRITE_MASK, 16)); // write mask
        assert!(refused(PROGRAM, 255)); // program
        assert!(refused(LIT.start, 64)); // lighting paths
        assert!(refused(AGE, MAX_AGE + 1)); // age
    }

    #[test]
    fn round_trip_stale_corrupt_and_cap() {
        let path = std::env::temp_dir().join(format!(
            "ssx3-pipeline-keys-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        // Dropping a store's writer finishes its queued writes.
        let open = |renderer| {
            KeyStore::at(
                path.clone(),
                renderer,
                Arc::new(Writer::start().unwrap()),
                false,
            )
        };
        let mut store = open(9);
        assert!(store.keys().is_empty()); // No file yet: nothing to prewarm.
        store.record(sample());
        // A second key within a second waits for the next flush; a run that
        // ends first loses it (the engine never drops its renderer).
        store.record(Prewarm::Shadow(Program::Mat6Skin));
        drop(store);
        assert_eq!(open(9).keys(), vec![sample()]);
        // Stale hash: records that still decode are kept, a renderer change
        // older, and the file is rewritten under the new hash.
        assert_eq!(open(10).keys(), vec![sample()]);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(u64::from_le_bytes(bytes[RENDERER].try_into().unwrap()), 10);
        assert_eq!(parse_soft(&bytes, 10), Some((vec![(sample(), 1)], true)));
        std::fs::write(&path, b"bad file").unwrap();
        assert!(open(10).keys().is_empty());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(u64::from_le_bytes(bytes[RENDERER].try_into().unwrap()), 10);
        assert_eq!(parse_soft(&bytes, 10).map(|(k, _)| k), Some(vec![]));
        let oversized = vec![0; HEADER + MAX_RECORDS * RECORD + 1];
        assert!(parse_soft(&oversized, 10).is_none());
        std::fs::write(&path, &oversized).unwrap();
        assert_eq!(read_capped(&path, oversized.len() - 1), Some(vec![]));
        assert!(open(10).keys().is_empty());
        let bytes2 = std::fs::read(&path).unwrap();
        assert_eq!(u64::from_le_bytes(bytes2[RENDERER].try_into().unwrap()), 10);
        assert_eq!(parse_soft(&bytes2, 10).map(|(k, _)| k), Some(vec![]));
        std::fs::remove_file(path).unwrap();
    }

    /// The parser rejects checksum, count, truncation and magic failures,
    /// and skips only the records that no longer decode.
    #[test]
    fn parser_rejects_and_skips() {
        let file = serialize(&[(sample(), 0)], 7);
        assert_eq!(parse_soft(&file, 7), Some((vec![(sample(), 0)], true)));
        assert_eq!(parse_soft(&file, 8), Some((vec![(sample(), 0)], false)));
        // Bad checksum.
        let mut bad = file.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(parse_soft(&bad, 7).is_none());
        // Count/body mismatch.
        let mut bad = file.clone();
        bad[COUNT.start] += 1;
        assert!(parse_soft(&bad, 7).is_none());
        // Truncated body.
        assert!(parse_soft(&file[..file.len() - 1], 7).is_none());
        // Incompatible magic.
        let mut bad = file.clone();
        bad[0] = b'X';
        assert!(parse_soft(&bad, 7).is_none());
        // Invalid program: mutate only PROGRAM, recompute the checksum.
        let mut prog = file.clone();
        prog[HEADER + PROGRAM] = 0xFF;
        let sum = hash(&prog[HEADER..], FNV_BASIS).to_le_bytes();
        prog[SUM.start..SUM.end].copy_from_slice(&sum);
        assert_eq!(parse_soft(&prog, 7), Some((vec![], true)));
        // One valid record plus one with an invalid program: kept and skipped.
        let mut both = serialize(&[(sample(), 0)], 7);
        let mut bad_rec = encode(sample()).unwrap();
        bad_rec[PROGRAM] = 0xFF;
        both.extend_from_slice(&bad_rec);
        both[COUNT.start] = 2;
        let sum = hash(&both[HEADER..], FNV_BASIS).to_le_bytes();
        both[SUM.start..SUM.end].copy_from_slice(&sum);
        assert_eq!(parse_soft(&both, 8), Some((vec![(sample(), 0)], false)));
    }

    /// Missing and corrupt files give nothing; a matching file gives its
    /// keys; so does a stale one, as keys no draw has asked for, and it is
    /// rewritten as a matching file that says so.
    #[test]
    fn missing_matching_stale_and_corrupt_files() {
        let dir = std::env::temp_dir().join(format!("ssx3-cold-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let open = |renderer, fresh| {
            KeyStore::at(
                path.clone(),
                renderer,
                Arc::new(Writer::start().unwrap()),
                fresh,
            )
        };
        // Missing file: nothing to prewarm.
        let store = open(9, false);
        assert!(!store.stale() && store.keys().is_empty());
        drop(store);
        // Matching file: its keys.
        let mut store = open(9, true);
        store.record(sample());
        drop(store);
        let store = open(9, false);
        assert!(!store.stale() && store.keys() == vec![sample()]);
        assert!(!store.unasked(sample()));
        drop(store);
        // Stale file: its keys, not asked for yet; the rewrite matches.
        let store = open(10, false);
        assert!(store.stale() && store.keys() == vec![sample()]);
        assert!(store.unasked(sample()));
        drop(store);
        let store = open(10, false);
        assert!(!store.stale() && store.keys() == vec![sample()]);
        assert!(store.unasked(sample()));
        drop(store);
        // Corrupt file: nothing.
        std::fs::write(&path, b"bad file").unwrap();
        let store = open(10, false);
        assert!(!store.stale() && store.keys().is_empty());
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Opening a matching file writes nothing back.
    #[test]
    fn matching_file_is_not_rewritten() {
        let path = std::env::temp_dir().join(format!("ssx3-cold-nw-{}.bin", std::process::id()));
        std::fs::write(&path, serialize(&[(sample(), 0)], 9)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let store = KeyStore::at(path.clone(), 9, Arc::new(Writer::start().unwrap()), false);
        assert!(!store.stale() && store.keys() == vec![sample()]);
        drop(store);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }

    /// Keyed keys have a budget of their own: recorded first and past it,
    /// they leave the generic keys all of theirs.
    #[test]
    fn keyed_keys_leave_generic_ones_their_budget() {
        let path = std::env::temp_dir().join(format!("ssx3-keyed-cap-{}", std::process::id()));
        let mut store = KeyStore::at(path.clone(), 9, Arc::new(Writer::start().unwrap()), true);
        let Prewarm::Gpu(k, p, _, _) = sample() else {
            unreachable!()
        };
        for flags in 0..600 {
            let fk = FragKey {
                flags,
                ..Default::default()
            };
            store.record(Prewarm::Cpu(k, Some(fk)));
        }
        for n in 0..600u32 {
            let write = (n % 16) as u8;
            store.record(Prewarm::Gpu(PipeKey { write, ..k }, p, n / 16, None));
        }
        let keys = store.keys();
        let generic = keys.iter().filter(|k| k.frag_key().is_none()).count();
        assert_eq!((generic, keys.len() - generic), (512, 512));
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    /// A key no draw asks for is dropped at the renderer change after
    /// `MAX_AGE` of them; one a draw asks for after each change stays.
    #[test]
    fn unused_keys_age_out_and_used_keys_stay() {
        let path = std::env::temp_dir().join(format!("ssx3-key-age-{}.bin", std::process::id()));
        let (used, unused) = (sample(), Prewarm::Shadow(Program::Mat6Skin));
        std::fs::write(&path, serialize(&[(used, 0), (unused, 0)], 0)).unwrap();
        for renderer in 1..=MAX_AGE + 1 {
            let writer = Arc::new(Writer::start().unwrap());
            let mut store = KeyStore::at(path.clone(), renderer.into(), writer, false);
            let kept = renderer <= MAX_AGE;
            let expected = if kept { vec![used, unused] } else { vec![used] };
            assert_eq!(store.keys(), expected);
            assert!(store.unasked(used) && store.unasked(unused) == kept);
            store.record(used);
            assert!(!store.unasked(used));
            // (Written now, not a second after the rewrite at opening.)
            store.last_write = None;
            store.flush_due();
            drop(store);
        }
        std::fs::remove_file(path).unwrap();
    }

    /// Renderer change after renderer change, each with keys of its own:
    /// the old ones age out, so the new ones always fit.
    #[test]
    fn the_budget_does_not_fill_across_renderer_changes() {
        /// As many keys for each renderer as fit beside the aged ones.
        const EACH: u8 = (MAX_KEYS / (MAX_AGE as usize + 1)) as u8;
        let path = std::env::temp_dir().join(format!("ssx3-key-fill-{}.bin", std::process::id()));
        let key = |renderer: u8, n: u8| {
            let (one, add) = (wgpu::BlendFactor::One, wgpu::BlendOperation::Add);
            let pipe = PipeKey {
                blend: Some((factor(n / 16).unwrap(), one, add)),
                depth: compare(renderer + 1).unwrap(),
                depth_write: true,
                write: n % 16,
            };
            Prewarm::Cpu(pipe, None)
        };
        for renderer in 0..8 {
            let writer = Arc::new(Writer::start().unwrap());
            let mut store = KeyStore::at(path.clone(), renderer.into(), writer, false);
            for n in 0..EACH {
                store.record(key(renderer, n));
            }
            let keys = store.keys();
            assert!((0..EACH).all(|n| keys.contains(&key(renderer, n))));
            assert!(keys.len() <= EACH as usize * (MAX_AGE as usize + 1));
            store.last_write = None;
            store.flush_due();
            drop(store);
        }
        std::fs::remove_file(path).unwrap();
    }
}

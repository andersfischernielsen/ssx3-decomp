//! Recorded outcomes of the differential tests: the only oracle left.
//!
//! The generated code once certified each test's outcomes; they were recorded as 32-bit digests
//! of the typed side's outcome per seed (tag `oracle-final`). Now the harness runs the typed side
//! and checks each seed's digest against the recorded one: a difference is a change in
//! behaviour.
//!
//! A digest covers what the harness compared, taken from the typed machine alone: the guest
//! calls made and their arguments (stack pointers as one token), the RAM it leaves (nonzero
//! words of written pages, outside the windows the harness skips), and for `compare` the
//! registers it compared. Digests are kept per test (the test thread's name), in harness-call
//! order, in `crates/<crate>/vectors.bin` (see [`load`] for the format).
//!
//! The workflow is in `docs/porting/oracle-vectors.md`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::prof::trace::BoundaryCall;

use super::fakes::mix;

/// A running 64-bit digest. With `SSX3_VECTORS_TRACE=<file>` it also keeps every item, and
/// [`outcome`] appends them to the file (one line per item, after a line naming the test and
/// outcome): a record trace and a replay trace of one test diff to what changed.
pub struct Digest {
    h: u64,
    /// With `SSX3_VECTORS_REKEY`: the same digest with calls taken by the old signatures.
    old: Option<u64>,
    trace: Option<Vec<u64>>,
}

const SEED: u64 = 0x243f_6a88_85a3_08d3;

impl Default for Digest {
    fn default() -> Self {
        Self {
            h: SEED,
            old: old_signatures().map(|_| SEED),
            trace: std::env::var_os("SSX3_VECTORS_TRACE").map(|_| Vec::new()),
        }
    }
}

fn step(h: u64, v: u64) -> u64 {
    mix(h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15)
}

type Signatures = HashMap<u32, ([u8; 8], [u8; 4])>;

/// A `signatures.tsv` table: start, then the int and float lanes.
fn parse_signatures(text: &str) -> Signatures {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let mut it = l.split('\t');
            let start = u32::from_str_radix(it.next().unwrap(), 16).unwrap();
            let ints = it.next().unwrap().as_bytes().try_into().unwrap();
            let floats = it.next().unwrap().as_bytes().try_into().unwrap();
            (start, (ints, floats))
        })
        .collect()
}

/// The argument lanes the port at `start` declares (`signatures.tsv`, `tools/signatures.py`):
/// a0..a3 and t0..t3 as `b'w'` (32 bits), `b'd'` (64 bits), `b'p'` (handed on as it is to a
/// register-level call: the whole register) or `b'-'`, f12..f15 as `b'f'` or
/// `b'-'`. `None` for a function with no row: every lane at full width.
pub fn signature(start: u32) -> Option<&'static ([u8; 8], [u8; 4])> {
    static TABLE: OnceLock<Signatures> = OnceLock::new();
    TABLE
        .get_or_init(|| parse_signatures(include_str!("signatures.tsv")))
        .get(&start)
}

/// `SSX3_VECTORS_REKEY=<file>`: the signatures the recorded digests were taken with, to re-key
/// them after `signatures.tsv` changed (docs/porting/oracle-vectors.md, "Changing signatures").
fn old_signatures() -> Option<&'static Signatures> {
    static TABLE: OnceLock<Option<Signatures>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let path = std::env::var_os("SSX3_VECTORS_REKEY")?;
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("SSX3_VECTORS_REKEY {path:?}: {e}"));
            Some(parse_signatures(&text))
        })
        .as_ref()
}

/// A register value; one inside `stack` (a pointer into the frames below the fixture's `sp`, laid
/// out as each side likes) counts as one token.
pub fn value_or_stack(v: u64, stack: &std::ops::Range<u32>) -> u64 {
    let on_stack = stack.contains(&(v as u32));
    if on_stack { 0x5ac_0000_0000_5ac } else { v }
}

impl Digest {
    pub fn u64(&mut self, v: u64) {
        self.h = step(self.h, v);
        if let Some(o) = &mut self.old {
            *o = step(*o, v);
        }
        if let Some(t) = &mut self.trace {
            t.push(v);
        }
    }

    /// The 32-bit value kept per seed.
    pub fn value(&self) -> u32 {
        (mix(self.h) >> 32) as u32
    }

    /// [`Digest::value`] by the old signatures (`SSX3_VECTORS_REKEY`).
    fn value_old(&self) -> Option<u32> {
        self.old.map(|o| (mix(o) >> 32) as u32)
    }

    /// The RAM `c` leaves: every nonzero word of the pages written since the machine was made,
    /// outside `skip`. Zero words are left out, so a page written with what it already held
    /// (or only with zeros) counts the same as one never written; inside the game image the
    /// words [`super::elf_image`] wrote are left out the same way.
    pub fn ram(&mut self, c: &Cpu, skip: &[std::ops::Range<u32>]) {
        let ram = &c.bus.ram;
        let (image_start, image_end) = (
            super::IMAGE.0 as u32,
            (super::IMAGE.0 + super::IMAGE.1) as u32,
        );
        for (w, bits) in c.bus.dirty.iter().enumerate() {
            let mut bits = *bits;
            while bits != 0 {
                let page = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let base = page * 4096;
                if base + 4096 > ram.len() {
                    continue;
                }
                let image = (base as u32) < image_end && base as u32 + 4096 > image_start;
                for (i, q) in ram[base..base + 4096].chunks_exact(8).enumerate() {
                    let v = u64::from_le_bytes(q.try_into().unwrap());
                    if v == 0 && !image {
                        continue;
                    }
                    let at = (base + 8 * i) as u32;
                    let (lo, hi) = (v as u32, (v >> 32) as u32);
                    for (a, x) in [(at, lo), (at + 4, hi)] {
                        // Inside the game image a word counts when it differs from what
                        // `elf_image` wrote there (each mode writes its own image) and is not
                        // a jump-table entry (`jump_table_like`: oracle runs have the real ones).
                        let base_word = if image { super::image_word(a) } else { None };
                        let jump = base_word.is_some() && super::jump_table_like(x);
                        if x != base_word.unwrap_or(0)
                            && !jump
                            && !skip.iter().any(|r| r.contains(&a))
                        {
                            self.u64((a as u64) << 32 | x as u64);
                        }
                    }
                }
            }
        }
    }

    /// The scratchpad: every nonzero word with its offset.
    pub fn spr(&mut self, c: &Cpu) {
        for (i, w) in c.bus.spr.chunks_exact(4).enumerate() {
            let x = u32::from_le_bytes(w.try_into().unwrap());
            if x != 0 {
                self.u64((i as u64) << 32 | x as u64);
            }
        }
    }

    /// One boundary call, its arguments as [`value_or_stack`] counts them.
    ///
    /// A callee with a [`signature`] counts by its declared lanes, each at its width; another by
    /// every lane (a0..a3, f12, f13, t0..t3, f14, f15) at full width. (The digests were re-keyed
    /// from every lane to the declared ones by a run that matched the old ones, docs/plans/
    /// delete-oracle.md stage 4.)
    pub fn call(&mut self, k: &BoundaryCall, stack: &std::ops::Range<u32>) {
        let start = k.args[0] as u32;
        let lanes = call_lanes(k, stack, signature(start));
        if let (Some(o), Some(table)) = (&mut self.old, old_signatures()) {
            for v in call_lanes(k, stack, table.get(&start)) {
                *o = step(*o, v);
            }
        }
        self.h = lanes.iter().fold(self.h, |h, &v| step(h, v));
        if let Some(t) = &mut self.trace {
            t.extend_from_slice(&lanes);
        }
    }
}

/// The lanes of call `k`: the ones a callee with signature `sig` declares, each at its width, or
/// every lane at full width.
fn call_lanes(
    k: &BoundaryCall,
    stack: &std::ops::Range<u32>,
    sig: Option<&([u8; 8], [u8; 4])>,
) -> Vec<u64> {
    sig.map(|s| declared(k, stack, s)).unwrap_or_else(|| {
        let mut all = vec![k.args[0]];
        all.extend(k.args[1..5].iter().map(|&v| value_or_stack(v, stack)));
        all.extend_from_slice(&k.args[5..]);
        all.extend(k.extra.iter().map(|&v| value_or_stack(v, stack)));
        all
    })
}

/// The lanes of call `k` its callee declares (`sig`), each at its width.
fn declared(
    k: &BoundaryCall,
    stack: &std::ops::Range<u32>,
    (ints, floats): &([u8; 8], [u8; 4]),
) -> Vec<u64> {
    let int_lanes = [
        k.args[1], k.args[2], k.args[3], k.args[4], k.extra[0], k.extra[1], k.extra[2], k.extra[3],
    ];
    let float_lanes = [k.args[5], k.args[6], k.extra[4], k.extra[5]];
    let int = |i: usize| match ints[i] {
        b'w' => Some(value_or_stack(int_lanes[i] as u32 as u64, stack)),
        b'd' | b'p' => Some(value_or_stack(int_lanes[i], stack)),
        _ => None,
    };
    let float = |i: usize| (floats[i] == b'f').then_some(float_lanes[i] as u32 as u64);
    let mut out = vec![k.args[0]];
    out.extend((0..4).filter_map(int));
    out.extend((0..2).filter_map(float));
    out.extend((4..8).filter_map(int));
    out.extend((2..4).filter_map(float));
    out
}

impl Digest {}

thread_local! {
    /// Values the typed side folded into this seed's outcome ([`note`]).
    static NOTES: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// This test's digests, in harness order: the ones produced (record) or checked so far.
    static TEST: RefCell<TestVectors> = RefCell::new(TestVectors::default());
}

#[derive(Default)]
struct TestVectors {
    /// The test's name, taken at its first outcome (a thread-local destructor may not ask).
    name: Option<String>,
    digests: Vec<u32>,
    /// The test panicked (the panic hook says so): nothing is written or checked at its end.
    failed: bool,
}

/// Mark the test failed when its thread panics, so its end neither records partial outcomes
/// nor reports the missing ones on top of the real failure.
fn watch_panics() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = TEST.try_with(|t| {
                if let Ok(mut t) = t.try_borrow_mut() {
                    t.failed = true;
                }
            });
            prev(info);
        }));
    });
}

/// Append one outcome's items to `SSX3_VECTORS_TRACE`.
fn write_trace(test: &str, i: usize, v: u32, items: &[u64]) {
    use std::fmt::Write as _;
    let Some(path) = std::env::var_os("SSX3_VECTORS_TRACE") else {
        return;
    };
    let mut text = format!("{test} outcome {i}: {v:08x}\n");
    for x in items {
        let _ = writeln!(text, "  {x:016x}");
    }
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(text.as_bytes());
    }
}

impl Drop for TestVectors {
    fn drop(&mut self) {
        // A test thread ends: one that checked fewer outcomes than were recorded stopped short.
        if self.digests.is_empty() || self.failed {
            return;
        }
        let Some(name) = self.name.as_deref() else {
            return;
        };
        let want = recorded(name).map_or(0, |v| v.len());
        if self.digests.len() < want {
            eprintln!(
                "error: {name} checked {} of its {want} recorded outcomes (a harness call or \
                 seeds were dropped; docs/porting/oracle-vectors.md)",
                self.digests.len()
            );
            std::process::abort();
        }
    }
}

/// The test this thread runs (libtest names each test's thread after it).
fn test_name() -> Option<String> {
    let t = std::thread::current();
    let name = t.name()?;
    (name != "main").then(|| name.to_string())
}

/// Fold `v` into the outcome of the current seed: for a test whose typed side compares more
/// than its harness does (a script of fake calls, the result registers). Call it from the typed
/// side only, before the harness takes the seed's outcome.
pub fn note(v: u64) {
    NOTES.with(|n| n.borrow_mut().push(v));
}

/// [`note`] of a value's `Debug` form (FNV-1a over it).
pub fn note_debug(x: &impl std::fmt::Debug) {
    let h = format!("{x:x?}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
        });
    note(h);
}

/// One seed's outcome from the typed side, checked against the recorded digest at this
/// position; `Err` says how it differs.
pub fn outcome(seed: u32, d: &Digest) -> Result<(), String> {
    let notes = NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    let fold = |value: u32| {
        if notes.is_empty() {
            return value;
        }
        let mut e = Digest::default();
        e.u64(value as u64);
        for &n in &notes {
            e.u64(n);
        }
        e.value()
    };
    let new = fold(d.value());
    // Re-keying: the recorded digest is checked by the old signatures, the new one is written.
    let v = d.value_old().map_or(new, fold);
    TEST.with(|t| {
        let mut t = t.borrow_mut();
        if t.name.is_none() {
            t.name = test_name();
            watch_panics();
        }
        let i = t.digests.len();
        t.digests.push(v);
        if let Some(items) = &d.trace {
            write_trace(t.name.as_deref().unwrap_or("?"), i, v, items);
        }
        let name = t.name.clone().unwrap_or_default();
        if d.old.is_some() {
            write_rekey(&name, i, new);
        }
        match recorded(&name) {
            None => Err(format!(
                "no recorded outcomes for {name} (docs/porting/oracle-vectors.md)"
            )),
            Some(want) => match want.get(i) {
                Some(&w) if w == v => Ok(()),
                Some(&w) => Err(format!(
                    "seed {seed}: the typed outcome changed (recorded outcome {i}: {w:08x}, now \
                     {v:08x}; docs/porting/oracle-vectors.md)"
                )),
                None => Err(format!(
                    "seed {seed}: more outcomes than the {} recorded for {name}",
                    want.len()
                )),
            },
        }
    })
}

/// Append the re-keyed digest `v` of outcome `i` of `test` to
/// `target/vectors-rekey/<crate>/<test>` (one file per test: each test runs in its own process;
/// `vectors.py rekey` packs them).
fn write_rekey(test: &str, i: usize, v: u32) {
    use std::io::Write;
    let Some(krate) = crate_dir() else { return };
    let dir = repo().join("target").join("vectors-rekey").join(krate);
    std::fs::create_dir_all(&dir).expect("target/vectors-rekey");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(test))
        .expect("target/vectors-rekey");
    f.write_all(format!("{i}\t{v:08x}\n").as_bytes())
        .expect("target/vectors-rekey");
}

/// [`outcome`], panicking with the difference.
pub fn check_outcome(seed: u32, d: &Digest) {
    if let Err(e) = outcome(seed, d) {
        panic!("{e}");
    }
}

/// The crate whose tests run in this process (the test binary is `<crate>-<hash>`).
fn crate_dir() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?;
    let name = stem.rsplit_once('-').map_or(stem, |(n, _)| n);
    Some(name.replace('_', "-"))
}

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The recorded digests of `test`, from this crate's `vectors.bin`.
fn recorded(test: &str) -> Option<&'static [u32]> {
    static ALL: OnceLock<HashMap<String, Vec<u32>>> = OnceLock::new();
    ALL.get_or_init(|| {
        let Some(krate) = crate_dir() else {
            return HashMap::new();
        };
        let path = repo().join("crates").join(krate).join("vectors.bin");
        std::fs::read(path).map(|b| load(&b)).unwrap_or_default()
    })
    .get(test)
    .map(Vec::as_slice)
}

/// `vectors.bin`: the magic `SSX3VEC1`, then per test (sorted by name) a `u16` name length, the
/// name, a `u32` count and that many `u32` digests, all little-endian.
pub fn load(b: &[u8]) -> HashMap<String, Vec<u32>> {
    let mut out = HashMap::new();
    if b.len() < 8 || &b[..8] != b"SSX3VEC1" {
        return out;
    }
    let mut p = 8;
    let take = |p: &mut usize, n: usize| -> Option<&[u8]> {
        let s = b.get(*p..*p + n)?;
        *p += n;
        Some(s)
    };
    while p < b.len() {
        let Some(n) = take(&mut p, 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as usize) else {
            break;
        };
        let Some(name) = take(&mut p, n).map(|s| String::from_utf8_lossy(s).into_owned()) else {
            break;
        };
        let Some(count) = take(&mut p, 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) else {
            break;
        };
        let Some(raw) = take(&mut p, 4 * count as usize) else {
            break;
        };
        let digests = raw
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect();
        out.insert(name, digests);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_reads_the_packed_layout() {
        let mut b = b"SSX3VEC1".to_vec();
        for (name, ds) in [("a::b", vec![1u32, 2]), ("c", vec![])] {
            b.extend_from_slice(&(name.len() as u16).to_le_bytes());
            b.extend_from_slice(name.as_bytes());
            b.extend_from_slice(&(ds.len() as u32).to_le_bytes());
            for d in ds {
                b.extend_from_slice(&d.to_le_bytes());
            }
        }
        let m = load(&b);
        assert_eq!(m["a::b"], vec![1, 2]);
        assert!(m["c"].is_empty());
        assert!(load(b"nope").is_empty());
    }

    #[test]
    fn digest_ignores_zero_words_and_skipped_ranges() {
        // Above the game image, where only nonzero words count.
        let mut a = super::super::fresh();
        let mut b = super::super::fresh();
        a.bus.write32(0x50_0000, 5);
        b.bus.write32(0x50_0000, 5);
        b.bus.write32(0x60_0000, 0);
        b.bus.write32(0x70_0000, 9);
        let (mut da, mut db) = (Digest::default(), Digest::default());
        da.ram(&a, &[]);
        db.ram(&b, &[0x70_0000..0x70_0004]);
        assert_eq!(da.value(), db.value());
        let mut dc = Digest::default();
        dc.ram(&b, &[]);
        assert_ne!(da.value(), dc.value());
    }
}

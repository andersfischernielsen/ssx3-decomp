//! The game data packed for a standalone build (`tools/bundle.py`).
//!
//! A pack is the disc image without what the game never reads: the padding
//! files (`PAD0.000`, `PAD1.000`) and all-zero sectors. It serves the same
//! 2048-byte sectors as the image ([`crate::iso::Source`]), so the emulated
//! CD, the native file layer and the executable's loader read it unchanged.
//!
//! Layout (little endian):
//!
//! ```text
//! "SSX3PAK1"  u32 total sectors  u32 extents
//! extents x { u32 first sector, u32 sectors, u64 data offset (from the pack start) }
//! data
//! ... and, when appended to an executable, a trailer at the very end:
//! u64 pack start (file offset)  "SSX3PAKT"
//! ```
//!
//! Sectors in no extent read as zeros.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::iso::{Source, SECTOR};

pub const MAGIC: &[u8; 8] = b"SSX3PAK1";
pub const TRAILER: &[u8; 8] = b"SSX3PAKT";

#[derive(Clone, Copy, Debug)]
struct Extent {
    first: u32,
    count: u32,
    offset: u64,
}

/// A pack opened from a file (on its own, or appended to an executable).
pub struct Pack {
    file: File,
    /// File offset of the pack.
    base: u64,
    sectors: u32,
    extents: Vec<Extent>,
}

impl Pack {
    /// Open the pack starting at file offset `base` of `path`.
    pub fn open_at(path: &Path, base: u64) -> std::io::Result<Self> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(base))?;
        let mut head = [0u8; 16];
        file.read_exact(&mut head)?;
        if &head[..8] != MAGIC {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "not an SSX3 pack",
            ));
        }
        let sectors = u32::from_le_bytes(head[8..12].try_into().unwrap());
        let n = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
        let mut table = vec![0u8; n * 16];
        file.read_exact(&mut table)?;
        let extents = table
            .chunks_exact(16)
            .map(|e| Extent {
                first: u32::from_le_bytes(e[0..4].try_into().unwrap()),
                count: u32::from_le_bytes(e[4..8].try_into().unwrap()),
                offset: u64::from_le_bytes(e[8..16].try_into().unwrap()),
            })
            .collect();
        Ok(Self {
            file,
            base,
            sectors,
            extents,
        })
    }

    /// The pack appended to `path` (an executable), if it has one.
    pub fn appended(path: &Path) -> Option<Self> {
        let mut f = File::open(path).ok()?;
        let len = f.metadata().ok()?.len();
        if len < 16 {
            return None;
        }
        f.seek(SeekFrom::Start(len - 16)).ok()?;
        let mut t = [0u8; 16];
        f.read_exact(&mut t).ok()?;
        if &t[8..] != TRAILER {
            return None;
        }
        Self::open_at(path, u64::from_le_bytes(t[..8].try_into().unwrap())).ok()
    }

    /// `SSX3_PACK` or an explicit data root selects the pack exclusively.
    /// Otherwise search the executable's appended pack, adjacent `ssx3.pack`,
    /// then `../Resources/ssx3.pack`. Returns the file and pack offset.
    pub fn locate() -> Option<(PathBuf, u64)> {
        if let Some(p) = crate::platform_paths::pack_override() {
            return Self::open_at(&p, 0).ok().map(|_| (p, 0));
        }
        let exe = std::env::current_exe().ok()?;
        if let Some(p) = Self::appended(&exe) {
            return Some((exe, p.base));
        }
        let dir = exe.parent()?;
        for p in [dir.join("ssx3.pack"), dir.join("../Resources/ssx3.pack")] {
            if Self::open_at(&p, 0).is_ok() {
                return Some((p, 0));
            }
        }
        None
    }

    fn extent_of(&self, sector: u32) -> Option<&Extent> {
        let i = self
            .extents
            .partition_point(|e| e.first + e.count <= sector);
        self.extents.get(i).filter(|e| e.first <= sector)
    }
}

/// Build phase reported to [`BuildOptions::progress`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuildPhase {
    /// Scanning the image for kept sectors (disc padding and all-zero
    /// sectors are dropped, like `tools/bundle.py`).
    Scan,
    /// Writing the pack header, extent table and kept sectors.
    Write,
}

/// Callbacks for [`Pack::build`]: report progress and cancel the build.
///
/// `progress(phase, done, total)` counts sectors in [`BuildPhase::Scan`]
/// and bytes in [`BuildPhase::Write`]. `should_cancel` is polled per
/// read chunk; a cancelled build returns an `Interrupted` error and
/// leaves the output behind for the caller to resume or remove.
pub struct BuildOptions<'a> {
    pub progress: Option<&'a dyn Fn(BuildPhase, u64, u64)>,
    pub should_cancel: Option<&'a dyn Fn() -> bool>,
}

/// What [`Pack::build`] wrote.
#[derive(Debug)]
pub struct BuildReport {
    /// Sectors in the source image (`len / 2048`, like `bundle.py`).
    pub sectors: u32,
    /// Kept (non-padding, non-zero) runs.
    pub extents: u32,
    /// Kept bytes in the pack data section.
    pub kept_bytes: u64,
}

/// Disc files the game never reads (`tools/bundle.py` `SKIP`).
const SKIP_FILES: [&str; 2] = ["/PAD0.000", "/PAD1.000"];

/// Sectors are read in chunks; the writer still decides per sector, so
/// the bytes match a sector-at-a-time build bit for bit.
const SCAN_SECTORS_PER_READ: u64 = 256;
/// Kept data is copied in slices of at most this many bytes (`bundle.py`
/// copies `64 << 20`).
const WRITE_CHUNK: usize = 64 << 20;

fn cancelled(options: &BuildOptions<'_>) -> bool {
    options.should_cancel.is_some_and(|f| f())
}

fn report(options: &BuildOptions<'_>, phase: BuildPhase, done: u64, total: u64) {
    if let Some(f) = options.progress {
        f(phase, done, total);
    }
}

/// Sectors of the padding files (`SKIP_FILES`) in `source`, mirroring
/// `tools/bundle.py:iso_files` (root record at PVD sector 16, byte
/// offsets 2/10/25/32/33, `;1` version suffixes, records never straddle
/// sectors). Only what the pack build needs: the skip bitset.
fn pad_sectors(source: &mut dyn Source, total: u32) -> std::io::Result<Vec<bool>> {
    let invalid =
        || std::io::Error::new(std::io::ErrorKind::InvalidData, "unreadable ISO directory");
    let mut pvd = [0u8; SECTOR];
    source.read_at(16 * SECTOR as u64, &mut pvd)?;
    let root = &pvd[156..190];
    let root_lba = u32::from_le_bytes(root[2..6].try_into().map_err(|_| invalid())?);
    let root_size = u32::from_le_bytes(root[10..14].try_into().map_err(|_| invalid())?);
    let mut skip = vec![false; total as usize];
    // Explicit stack instead of recursion: some discs nest directories.
    let mut stack = vec![(String::from("/"), root_lba, root_size)];
    while let Some((path, dir_lba, dir_size)) = stack.pop() {
        let sectors = (dir_size as u64).div_ceil(SECTOR as u64);
        let mut data = vec![0u8; sectors as usize * SECTOR];
        if !data.is_empty() {
            source.read_at(dir_lba as u64 * SECTOR as u64, &mut data)?;
        }
        let mut off = 0usize;
        while off < data.len().min(dir_size as usize) {
            let n = data[off] as usize;
            if n == 0 {
                off = (off / SECTOR + 1) * SECTOR;
                continue;
            }
            if n < 34 || off + n > data.len() {
                return Err(invalid());
            }
            let r = &data[off..off + n];
            let name_len = r[32] as usize;
            if name_len > n - 33 {
                return Err(invalid());
            }
            let raw = &r[33..33 + name_len];
            if !(name_len == 1 && (raw[0] == 0 || raw[0] == 1)) {
                let decoded = String::from_utf8_lossy(raw);
                let name = decoded.split(';').next().unwrap_or("");
                let child_lba = u32::from_le_bytes(r[2..6].try_into().map_err(|_| invalid())?);
                let child_size = u32::from_le_bytes(r[10..14].try_into().map_err(|_| invalid())?);
                if r[25] & 2 != 0 {
                    let mut child = String::with_capacity(path.len() + name.len() + 1);
                    child.push_str(&path);
                    child.push_str(name);
                    child.push('/');
                    stack.push((child, child_lba, child_size));
                } else {
                    let mut full = String::with_capacity(path.len() + name.len());
                    full.push_str(&path);
                    full.push_str(name);
                    if SKIP_FILES.contains(&full.as_str()) {
                        let first = child_lba.min(total);
                        let last = (child_lba as u64 + (child_size as u64).div_ceil(SECTOR as u64))
                            .min(total as u64) as u32;
                        skip[first as usize..last as usize].fill(true);
                    }
                }
            }
            off += n;
        }
    }
    Ok(skip)
}

impl Pack {
    /// Build a pack from `source` (the disc image, read through
    /// [`Source::read_at`] so a file, a content URI or a security-scoped
    /// handle all work) and write it to `out`.
    ///
    /// The bytes match `tools/bundle.py:make_pack` exactly: the same
    /// header (`SSX3PAK1`, total sectors, run count), the same extent
    /// table (kept runs of non-padding, non-zero sectors) and the same
    /// kept data. `bundle.py` also stamps `.stamp` files and refuses
    /// non-USA images; caching and the USA gate stay with the caller.
    pub fn build(
        source: &mut dyn Source,
        out: &mut dyn Write,
        options: &BuildOptions<'_>,
    ) -> std::io::Result<BuildReport> {
        let total = source.len() / SECTOR as u64;
        if total == 0 || total > u32::MAX as u64 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "image is empty or larger than 8 TiB",
            ));
        }
        let total = total as u32;
        let skip = pad_sectors(source, total)?;
        // Runs of kept, non-zero sectors, exactly like `bundle.py`.
        let mut extents: Vec<(u32, u32)> = Vec::new();
        let zero = [0u8; SECTOR];
        let mut buf = vec![0u8; SCAN_SECTORS_PER_READ as usize * SECTOR];
        let mut scanned = 0u32;
        while scanned < total {
            if cancelled(options) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "pack build cancelled while scanning",
                ));
            }
            let n = (total - scanned).min(SCAN_SECTORS_PER_READ as u32);
            source.read_at(
                scanned as u64 * SECTOR as u64,
                &mut buf[..n as usize * SECTOR],
            )?;
            for s in 0..n {
                let sector = &buf[s as usize * SECTOR..(s as usize + 1) * SECTOR];
                let i = scanned + s;
                if !skip[i as usize] && sector != zero {
                    if let Some(last) = extents.last_mut() {
                        if last.0 + last.1 == i {
                            last.1 += 1;
                            continue;
                        }
                    }
                    extents.push((i, 1));
                }
            }
            scanned += n;
            report(options, BuildPhase::Scan, scanned as u64, total as u64);
        }
        let head_len = 16 + 16 * extents.len() as u64;
        let mut table = Vec::with_capacity(head_len as usize);
        table.extend_from_slice(MAGIC);
        table.extend_from_slice(&total.to_le_bytes());
        table.extend_from_slice(&(extents.len() as u32).to_le_bytes());
        let mut off = head_len;
        for (first, count) in &extents {
            table.extend_from_slice(&first.to_le_bytes());
            table.extend_from_slice(&count.to_le_bytes());
            table.extend_from_slice(&off.to_le_bytes());
            off += *count as u64 * SECTOR as u64;
        }
        out.write_all(&table)?;
        let mut chunk = vec![0u8; WRITE_CHUNK];
        let mut written = 0u64;
        let data_total = off - head_len;
        for (first, count) in &extents {
            let mut left = *count as u64 * SECTOR as u64;
            let mut at = *first as u64 * SECTOR as u64;
            while left > 0 {
                if cancelled(options) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "pack build cancelled while writing",
                    ));
                }
                let n = left.min(WRITE_CHUNK as u64) as usize;
                source.read_at(at, &mut chunk[..n])?;
                out.write_all(&chunk[..n])?;
                at += n as u64;
                left -= n as u64;
                written += n as u64;
                report(options, BuildPhase::Write, written, data_total);
            }
        }
        Ok(BuildReport {
            sectors: total,
            extents: extents.len() as u32,
            kept_bytes: data_total,
        })
    }
}

impl Source for Pack {
    fn len(&self) -> u64 {
        self.sectors as u64 * SECTOR as u64
    }

    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        // Sector by sector run: each run is inside one extent or a hole.
        let mut done = 0usize;
        while done < buf.len() {
            let pos = off + done as u64;
            let sector = (pos / SECTOR as u64) as u32;
            let in_sector = (pos % SECTOR as u64) as usize;
            let (run, src) = match self.extent_of(sector) {
                Some(e) => {
                    let left = (e.first + e.count - sector) as usize * SECTOR - in_sector;
                    let src =
                        e.offset + (sector - e.first) as u64 * SECTOR as u64 + in_sector as u64;
                    (left, Some(src))
                }
                None => {
                    // Up to the next extent (or the end).
                    let next = self
                        .extents
                        .iter()
                        .find(|e| e.first > sector)
                        .map_or(self.sectors, |e| e.first);
                    (
                        (next.max(sector + 1) - sector) as usize * SECTOR - in_sector,
                        None,
                    )
                }
            };
            let n = run.min(buf.len() - done);
            match src {
                Some(src) => {
                    self.file.seek(SeekFrom::Start(self.base + src))?;
                    self.file.read_exact(&mut buf[done..done + n])?;
                }
                None => buf[done..done + n].fill(0),
            }
            done += n;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A pack with sectors 2..4 and 7 present (sector k filled with k),
    /// appended after `prefix` bytes, read back through the trailer.
    #[test]
    fn appended_pack_reads_sectors_and_holes() {
        let dir = std::env::temp_dir().join(format!("ssx3-pack-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("exe");
        let mut f = File::create(&path).unwrap();
        let prefix = vec![0xaau8; 1000];
        f.write_all(&prefix).unwrap();
        let extents = [(2u32, 3u32), (7, 1)];
        let mut head = Vec::new();
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&10u32.to_le_bytes());
        head.extend_from_slice(&(extents.len() as u32).to_le_bytes());
        let mut off = (16 + 16 * extents.len()) as u64;
        let mut data = Vec::new();
        for (first, count) in extents {
            head.extend_from_slice(&first.to_le_bytes());
            head.extend_from_slice(&count.to_le_bytes());
            head.extend_from_slice(&off.to_le_bytes());
            for s in first..first + count {
                data.extend(std::iter::repeat_n(s as u8, SECTOR));
            }
            off += count as u64 * SECTOR as u64;
        }
        f.write_all(&head).unwrap();
        f.write_all(&data).unwrap();
        f.write_all(&(prefix.len() as u64).to_le_bytes()).unwrap();
        f.write_all(TRAILER).unwrap();
        drop(f);
        let mut p = Pack::appended(&path).expect("trailer");
        assert_eq!(p.len(), 10 * SECTOR as u64);
        let mut buf = vec![0xffu8; 10 * SECTOR];
        p.read_at(0, &mut buf).unwrap();
        for s in 0..10u32 {
            let want = if (2..5).contains(&s) || s == 7 {
                s as u8
            } else {
                0
            };
            assert!(
                buf[s as usize * SECTOR..(s as usize + 1) * SECTOR]
                    .iter()
                    .all(|&b| b == want),
                "sector {s}"
            );
        }
        // A read inside a sector across an extent boundary.
        let mut b = [0u8; 100];
        p.read_at(5 * SECTOR as u64 - 50, &mut b).unwrap();
        assert!(b[..50].iter().all(|&x| x == 4) && b[50..].iter().all(|&x| x == 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An in-memory disc image: `Source` over a byte vector, like a
    /// content-URI or security-scoped handle that supports random reads.
    struct MemImage {
        bytes: Vec<u8>,
    }

    impl Source for MemImage {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            let end = off as usize + buf.len();
            if end > self.bytes.len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "read past the image end",
                ));
            }
            buf.copy_from_slice(&self.bytes[off as usize..end]);
            Ok(())
        }
    }

    fn dir_record(lba: u32, size: u32, dir: bool, name: &[u8]) -> Vec<u8> {
        let n = 33 + name.len();
        let mut r = vec![0u8; n];
        r[0] = n as u8;
        r[2..6].copy_from_slice(&lba.to_le_bytes());
        r[10..14].copy_from_slice(&size.to_le_bytes());
        if dir {
            r[25] = 2;
        }
        r[32] = name.len() as u8;
        r[33..].copy_from_slice(name);
        r
    }

    /// 20-sector image: PVD + root dir, a PAD file (sectors 18-19, dropped),
    /// a data file (sectors 6-7, kept), zero holes and one kept sector 2.
    fn tiny_image() -> MemImage {
        let mut bytes = vec![0u8; 20 * SECTOR];
        bytes[2 * SECTOR..3 * SECTOR].fill(0xab);
        bytes[6 * SECTOR..8 * SECTOR].fill(0xef);
        bytes[18 * SECTOR..20 * SECTOR].fill(0xcd);
        // PVD at sector 16 with the root record at 156..190.
        let mut pvd = [0u8; SECTOR];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        let mut root = dir_record(17, SECTOR as u32, true, &[0]);
        root[33] = 0;
        pvd[156..156 + root.len()].copy_from_slice(&root);
        bytes[16 * SECTOR..17 * SECTOR].copy_from_slice(&pvd);
        // Root directory at sector 17.
        let mut dir = Vec::new();
        dir.extend_from_slice(&dir_record(17, SECTOR as u32, true, &[0]));
        dir.extend_from_slice(&dir_record(17, SECTOR as u32, true, &[1]));
        dir.extend_from_slice(&dir_record(18, 2 * SECTOR as u32, false, b"PAD0.000;1"));
        dir.extend_from_slice(&dir_record(6, 2 * SECTOR as u32, false, b"DATA.BIN;1"));
        bytes[17 * SECTOR..17 * SECTOR + dir.len()].copy_from_slice(&dir);
        MemImage { bytes }
    }

    #[test]
    fn build_drops_pad_and_zero_sectors() {
        let mut image = tiny_image();
        let options = BuildOptions {
            progress: None,
            should_cancel: None,
        };
        let mut pack = Vec::new();
        let report = Pack::build(&mut image, &mut pack, &options).unwrap();
        assert_eq!(report.sectors, 20);
        assert_eq!(report.extents, 3);
        assert_eq!(report.kept_bytes, 5 * SECTOR as u64);
        // Header: magic, total, run count, then the three runs.
        assert_eq!(&pack[..8], MAGIC);
        assert_eq!(u32::from_le_bytes(pack[8..12].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(pack[12..16].try_into().unwrap()), 3);
        let mut runs = Vec::new();
        for i in 0..3 {
            let e = &pack[16 + 16 * i..16 + 16 * (i + 1)];
            runs.push((
                u32::from_le_bytes(e[0..4].try_into().unwrap()),
                u32::from_le_bytes(e[4..8].try_into().unwrap()),
            ));
        }
        assert_eq!(runs, vec![(2, 1), (6, 2), (16, 2)]);
        // The PAD sectors are gone: the data section holds 2, 6, 7, 16, 17.
        let data = &pack[16 + 16 * 3..];
        assert_eq!(data.len(), 5 * SECTOR);
        assert!(data[..SECTOR].iter().all(|&b| b == 0xab));
        assert!(data[SECTOR..3 * SECTOR].iter().all(|&b| b == 0xef));
        assert_eq!(
            &data[3 * SECTOR..4 * SECTOR],
            &image.bytes[16 * SECTOR..17 * SECTOR]
        );
        assert_eq!(
            &data[4 * SECTOR..5 * SECTOR],
            &image.bytes[17 * SECTOR..18 * SECTOR]
        );
    }

    #[test]
    fn build_progress_and_cancel() {
        use std::sync::{Arc, Mutex};
        let seen = Arc::new(Mutex::new(Vec::new()));
        let capture = seen.clone();
        let options = BuildOptions {
            progress: Some(&move |phase, done, total| {
                capture.lock().unwrap().push((phase, done, total));
            }),
            should_cancel: None,
        };
        let mut image = tiny_image();
        let mut pack = Vec::new();
        Pack::build(&mut image, &mut pack, &options).unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen.contains(&(BuildPhase::Scan, 20, 20)));
        assert!(seen.contains(&(BuildPhase::Write, 5 * SECTOR as u64, 5 * SECTOR as u64)));
        let cancel = BuildOptions {
            progress: None,
            should_cancel: Some(&|| true),
        };
        let mut image = tiny_image();
        let mut pack = Vec::new();
        let err = Pack::build(&mut image, &mut pack, &cancel).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
    }
}

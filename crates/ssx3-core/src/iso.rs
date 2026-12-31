//! Read-only ISO9660 access to the retail disc image (2048-byte sectors).

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const SECTOR: usize = 2048;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub sector: u32,
    pub size: u32,
    pub dir: bool,
}

/// A file on the image (see [`Disc::files`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// `/DIR/NAME`, no version suffix.
    pub path: String,
    pub sector: u32,
    pub size: u32,
}

/// Where the disc image's bytes come from: a file, or (in the browser) the
/// image the user picked.
pub trait Source: Send {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Fill `buf` from byte offset `off`.
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()>;
}

impl Source for File {
    fn len(&self) -> u64 {
        self.metadata().map_or(0, |m| m.len())
    }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.seek(SeekFrom::Start(off))?;
        self.read_exact(buf)
    }
}

type Opener = Box<dyn Fn() -> std::io::Result<Box<dyn Source>> + Send + Sync>;
static OPENER: std::sync::OnceLock<Opener> = std::sync::OnceLock::new();

/// Make [`Disc::open`] use `f` whatever path it is given (the browser build:
/// the image comes from the page, not a path).
pub fn set_opener(f: Opener) {
    let _ = OPENER.set(f);
}

pub struct Disc {
    pub(crate) src: Box<dyn Source>,
    pub sectors: u64,
}

fn invalid(path: &str, reason: &str) -> Error {
    let path = if path.is_empty() { "/" } else { path };
    Error::new(ErrorKind::InvalidData, format!("{path}: {reason}"))
}

impl Disc {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let src: Box<dyn Source> = match OPENER.get() {
            Some(f) => f()?,
            None => Box::new(File::open(path)?),
        };
        Ok(Self::from_source(src))
    }

    pub fn from_source(src: Box<dyn Source>) -> Self {
        let sectors = src.len() / SECTOR as u64;
        Self { src, sectors }
    }

    pub fn read(&mut self, sector: u32, count: u32, out: &mut [u8]) -> bool {
        let n = count as usize * SECTOR;
        out.len() >= n
            && self
                .src
                .read_at(sector as u64 * SECTOR as u64, &mut out[..n])
                .is_ok()
    }

    pub fn read_vec(&mut self, sector: u32, count: u32) -> Vec<u8> {
        let mut v = vec![0; count as usize * SECTOR];
        self.read(sector, count, &mut v);
        v
    }

    fn list(&mut self, dir: &Entry, path: &str) -> io::Result<Vec<Entry>> {
        let count = dir.size.div_ceil(SECTOR as u32);
        if u64::from(dir.sector) + u64::from(count) > self.sectors {
            return Err(invalid(path, "directory outside the image"));
        }
        let mut data = vec![0; count as usize * SECTOR];
        if !self.read(dir.sector, count, &mut data) {
            return Err(invalid(path, "unreadable directory"));
        }
        data.truncate(dir.size as usize);
        let mut out = Vec::new();
        let mut off = 0;
        while off < data.len() {
            let len = data[off] as usize;
            if len == 0 {
                // Records never straddle sectors; skip to the next one.
                off = (off / SECTOR + 1) * SECTOR;
                continue;
            }
            let record = data.get(off..off + len);
            off += len;
            let Some(r) = record.filter(|r| len > 33 && 33 + r[32] as usize <= len) else {
                eprintln!("skipping a bad directory record in {path}/");
                continue;
            };
            let raw = &r[33..33 + r[32] as usize];
            if !matches!(raw, [] | [0] | [1]) {
                out.push(Entry {
                    name: String::from_utf8_lossy(raw).into_owned(),
                    sector: u32::from_le_bytes(r[2..6].try_into().unwrap()),
                    size: u32::from_le_bytes(r[10..14].try_into().unwrap()),
                    dir: r[25] & 2 != 0,
                });
            }
        }
        Ok(out)
    }

    /// The root directory (from the primary volume descriptor).
    fn root(&mut self) -> io::Result<Entry> {
        let mut pvd = [0; SECTOR];
        if self.sectors <= 16 || !self.read(16, 1, &mut pvd) {
            return Err(invalid("", "unreadable volume descriptor"));
        }
        let root = &pvd[156..190];
        if root[0] != 34 || root[25] & 2 == 0 || root[32] != 1 {
            return Err(invalid("", "bad root record"));
        }
        Ok(Entry {
            name: String::new(),
            sector: u32::from_le_bytes(root[2..6].try_into().unwrap()),
            size: u32::from_le_bytes(root[10..14].try_into().unwrap()),
            dir: true,
        })
    }

    /// Every file on the image, in directory order: `/DIR/NAME` (without the
    /// `;1` version), first sector and size in bytes.
    pub fn files(&mut self) -> io::Result<Vec<FileEntry>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut stack = vec![(String::new(), self.root()?)];
        while let Some((path, dir)) = stack.pop() {
            if !seen.insert(dir.sector) {
                eprintln!("skipping {path}: directory cycle");
                continue;
            }
            let entries = match self.list(&dir, &path) {
                Err(e) if !path.is_empty() => {
                    eprintln!("skipping {e}");
                    continue;
                }
                entries => entries?,
            };
            let mut subdirs = Vec::new();
            for e in entries {
                let p = format!("{path}/{}", e.name.split(';').next().unwrap());
                if e.dir {
                    subdirs.push((p, e));
                } else {
                    out.push(FileEntry {
                        path: p,
                        sector: e.sector,
                        size: e.size,
                    });
                }
            }
            // Depth first, in the order the directory lists them.
            stack.extend(subdirs.into_iter().rev());
        }
        Ok(out)
    }

    /// Resolve `cdrom0:\DIR\FILE.EXT;1` (or `/` separators, any case).
    pub fn find(&mut self, path: &str) -> Option<Entry> {
        let p = path.split_once(':').map(|(_, r)| r).unwrap_or(path);
        let mut cur = self.root().ok()?;
        for part in p.split(['\\', '/']).filter(|s| !s.is_empty()) {
            let want = part.split(';').next().unwrap().to_ascii_uppercase();
            let entries = self.list(&cur, path).ok()?;
            cur = entries
                .into_iter()
                .find(|e| e.name.split(';').next().unwrap().to_ascii_uppercase() == want)?;
        }
        Some(cur)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(crate) struct Mem(pub(crate) Vec<u8>);
    impl Source for Mem {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            // Like a file, a read past the end gives what there is, then an error.
            let rest = &self.0[self.0.len().min(off as usize)..];
            let n = rest.len().min(buf.len());
            buf[..n].copy_from_slice(&rest[..n]);
            match n == buf.len() {
                true => Ok(()),
                false => Err(ErrorKind::UnexpectedEof.into()),
            }
        }
    }

    pub(crate) fn record(name: &[u8], sector: u32, size: u32, dir: bool) -> Vec<u8> {
        let mut len = 33 + name.len();
        len += len & 1;
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        r[2..6].copy_from_slice(&sector.to_le_bytes());
        r[10..14].copy_from_slice(&size.to_le_bytes());
        r[25] = if dir { 2 } else { 0 };
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        r
    }

    /// A tiny image: /A.TXT, /D/B.BIN.
    #[test]
    fn lists_files_in_directories() {
        let mut img = vec![0u8; 22 * SECTOR];
        let root = record(&[0], 18, SECTOR as u32, true);
        img[16 * SECTOR + 156..16 * SECTOR + 156 + root.len()].copy_from_slice(&root);
        let mut put = |sector: usize, recs: &[Vec<u8>]| {
            let mut o = sector * SECTOR;
            for r in recs {
                img[o..o + r.len()].copy_from_slice(r);
                o += r.len();
            }
        };
        put(
            18,
            &[
                record(&[0], 18, 2048, true),
                record(&[1], 18, 2048, true),
                record(b"A.TXT;1", 20, 5, false),
                record(b"D", 19, 2048, true),
            ],
        );
        put(
            19,
            &[
                record(&[0], 19, 2048, true),
                record(b"B.BIN;1", 21, 7, false),
            ],
        );
        let mut disc = Disc::from_source(Box::new(Mem(img)));
        let files = disc.files().unwrap();
        assert_eq!(
            files,
            vec![
                FileEntry {
                    path: "/A.TXT".into(),
                    sector: 20,
                    size: 5
                },
                FileEntry {
                    path: "/D/B.BIN".into(),
                    sector: 21,
                    size: 7
                },
            ]
        );
        assert_eq!(disc.find("D/B.BIN").unwrap().sector, 21);
    }
}

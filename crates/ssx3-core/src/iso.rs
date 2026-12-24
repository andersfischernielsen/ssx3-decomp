//! Read-only ISO9660 access to the retail disc image (2048-byte sectors).

use std::fs::File;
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
    src: Box<dyn Source>,
    pub sectors: u64,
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

    fn list(&mut self, sector: u32, size: u32) -> Vec<Entry> {
        let data = self.read_vec(sector, size.div_ceil(SECTOR as u32));
        let mut out = Vec::new();
        let mut off = 0usize;
        while off < data.len().min(size as usize) {
            let len = data[off] as usize;
            if len == 0 {
                // Records never straddle sectors; skip to the next one.
                off = (off / SECTOR + 1) * SECTOR;
                continue;
            }
            let r = &data[off..off + len];
            let nlen = r[32] as usize;
            let raw = &r[33..33 + nlen];
            if !(nlen == 1 && (raw[0] == 0 || raw[0] == 1)) {
                let name = String::from_utf8_lossy(raw).to_string();
                out.push(Entry {
                    name,
                    sector: u32::from_le_bytes(r[2..6].try_into().unwrap()),
                    size: u32::from_le_bytes(r[10..14].try_into().unwrap()),
                    dir: r[25] & 2 != 0,
                });
            }
            off += len;
        }
        out
    }

    /// The root directory (from the primary volume descriptor).
    fn root(&mut self) -> Entry {
        let pvd = self.read_vec(16, 1);
        let root = &pvd[156..156 + 34];
        Entry {
            name: String::new(),
            sector: u32::from_le_bytes(root[2..6].try_into().unwrap()),
            size: u32::from_le_bytes(root[10..14].try_into().unwrap()),
            dir: true,
        }
    }

    /// Every file on the image, in directory order: `/DIR/NAME` (without the
    /// `;1` version), first sector and size in bytes.
    pub fn files(&mut self) -> Vec<FileEntry> {
        let root = self.root();
        let mut out = Vec::new();
        let mut stack = vec![(String::new(), root)];
        while let Some((path, dir)) = stack.pop() {
            let mut subdirs = Vec::new();
            for e in self.list(dir.sector, dir.size) {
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
        out
    }

    /// Resolve `cdrom0:\DIR\FILE.EXT;1` (or `/` separators, any case).
    pub fn find(&mut self, path: &str) -> Option<Entry> {
        let p = path.split_once(':').map(|(_, r)| r).unwrap_or(path);
        let mut cur = self.root();
        for part in p.split(['\\', '/']).filter(|s| !s.is_empty()) {
            let want = part.split(';').next().unwrap().to_ascii_uppercase();
            let entries = self.list(cur.sector, cur.size);
            cur = entries
                .into_iter()
                .find(|e| e.name.split(';').next().unwrap().to_ascii_uppercase() == want)?;
        }
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>);
    impl Source for Mem {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            buf.copy_from_slice(&self.0[off as usize..off as usize + buf.len()]);
            Ok(())
        }
    }

    fn record(name: &[u8], sector: u32, size: u32, dir: bool) -> Vec<u8> {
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
        let mut img = vec![0u8; 21 * SECTOR];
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
        let files = disc.files();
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

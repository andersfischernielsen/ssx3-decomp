//! Base game files by name. The disc image and the standalone pack both
//! supply a byte source. Extracted files keep their actual spelling on disk.

use crate::iso::{Disc, SECTOR, Source};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};

type Cache = Mutex<Option<(PathBuf, Arc<Assets>)>>;

/// The opener or the player's choice of disc can arrive after an early
/// request for the icon. Reuse a successful open only for the same path.
fn cached(
    slot: &Cache,
    path: &Path,
    open: impl FnOnce() -> io::Result<Assets>,
) -> io::Result<Arc<Assets>> {
    let mut slot = slot.lock().unwrap();
    if let Some((old, assets)) = &*slot
        && old == path
    {
        return Ok(assets.clone());
    }
    let assets = Arc::new(open()?);
    *slot = Some((path.to_owned(), assets.clone()));
    Ok(assets)
}

pub fn game() -> io::Result<Arc<Assets>> {
    static FOLDER: Cache = Mutex::new(None);
    if let Some(dir) = crate::config::var_os("SSX3_DATA_DIR") {
        return cached(&FOLDER, Path::new(&dir), || Assets::folder(Path::new(&dir)));
    }
    image()
}

pub fn image() -> io::Result<Arc<Assets>> {
    static IMAGE: Cache = Mutex::new(None);
    let name = "SSX 3 (USA).iso";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let iso = crate::platform_paths::data_file("SSX3_ISO", name, root.join(name));
    cached(&IMAGE, &iso, || {
        Disc::open(&iso)
            .and_then(Assets::disc)
            .map_err(|e| at(&iso, e))
    })
}

/// An extracted folder can contain just the game's data files. The disc
/// still supplies the executable and IOP version in that case.
pub fn boot_file(name: &str) -> io::Result<Vec<u8>> {
    if let Some(bytes) = game().ok().and_then(|a| a.read(name)) {
        return Ok(bytes);
    }
    image()?
        .read(name)
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "not in the game's files"))
}

fn at(path: &Path, e: Error) -> Error {
    Error::new(e.kind(), format!("{}: {e}", path.display()))
}

pub struct Assets(BTreeMap<String, Location>);

enum Location {
    Image(Asset),
    Host(PathBuf),
}

/// An open file. Offsets are relative to the file, including for packed data.
#[derive(Clone)]
pub struct Asset {
    source: Arc<Mutex<Box<dyn Source>>>,
    start: u64,
    size: u32,
    /// For a file on the image: whether a failed read was reported, shared by all opens.
    image: Option<Arc<Once>>,
}

fn host_size(len: u64) -> io::Result<u32> {
    u32::try_from(len).map_err(|_| Error::other("file too large for EAFile"))
}

impl Asset {
    fn host(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let size = host_size(file.metadata()?.len())?;
        let source = Arc::new(Mutex::new(Box::new(file) as Box<dyn Source>));
        Ok(Self {
            source,
            start: 0,
            image: None,
            size,
        })
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    /// Read into a zeroed buffer. What a damaged or cut image can't give stays zero and the
    /// read still succeeds, because the menu waits forever for a sound bank whose read failed.
    /// Host files keep their errors.
    pub fn read_native(&self, name: &str, offset: u32, out: &mut [u8]) -> bool {
        match (self.read_at(offset, out), &self.image) {
            (Ok(()), _) => true,
            (Err(_), None) => false,
            (Err(e), Some(reported)) => {
                reported.call_once(|| {
                    eprintln!("[native files] {name} at {offset:#x}: {e}, using zeros")
                });
                true
            }
        }
    }

    pub fn read_at(&self, offset: u32, bytes: &mut [u8]) -> io::Result<()> {
        if offset > self.size || bytes.len() > (self.size - offset) as usize {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.source
            .lock()
            .unwrap()
            .read_at(self.start + u64::from(offset), bytes)
    }
}

impl Assets {
    pub fn disc(mut disc: Disc) -> io::Result<Self> {
        let files = disc.files()?;
        let source = Arc::new(Mutex::new(disc.src));
        let mut index = BTreeMap::new();
        for f in files {
            let start = u64::from(f.sector) * SECTOR as u64;
            let asset = Asset {
                source: source.clone(),
                start,
                size: f.size,
                image: Some(Arc::new(Once::new())),
            };
            // Of two files with one name the first counts, as in `Disc::find`.
            index
                .entry(f.path[1..].to_ascii_uppercase())
                .or_insert(Location::Image(asset));
        }
        Ok(Self(index))
    }

    pub fn folder(root: &Path) -> io::Result<Self> {
        let mut index = Self(BTreeMap::new());
        index.visit(root, "", &mut Vec::new())?;
        Ok(index)
    }

    fn visit(&mut self, dir: &Path, prefix: &str, ancestors: &mut Vec<PathBuf>) -> io::Result<()> {
        let target = dir.canonicalize().map_err(|e| at(dir, e))?;
        if ancestors.contains(&target) {
            eprintln!("skipping directory loop: {}", dir.display());
            return Ok(());
        }
        let entries = fs::read_dir(dir).map_err(|e| at(dir, e))?;
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(e) => paths.push(e.path()),
                Err(e) => eprintln!("skipping entry in {}: {e}", dir.display()),
            }
        }
        // Like find_ci: try the exact upper-case component first. A stable
        // sort retains read_dir order among the other spellings.
        paths.sort_by_key(|p| {
            p.file_name()
                .is_some_and(|s| s.as_encoded_bytes().iter().any(u8::is_ascii_lowercase))
        });
        ancestors.push(target);
        for path in paths {
            if let Err(e) = self.add(&path, prefix, ancestors) {
                eprintln!("skipping {}: {e}", path.display());
            }
        }
        ancestors.pop();
        Ok(())
    }

    fn add(&mut self, path: &Path, prefix: &str, ancestors: &mut Vec<PathBuf>) -> io::Result<()> {
        let bad = || Error::new(ErrorKind::InvalidData, "invalid file name");
        let name = path.file_name().and_then(|s| s.to_str()).ok_or_else(bad)?;
        if name.contains([':', '\\', ';']) {
            return Err(bad());
        }
        let key = format!("{prefix}{}", name.to_ascii_uppercase());
        let info = path.metadata()?;
        if info.is_dir() {
            return self.visit(path, &(key + "/"), ancestors);
        }
        if !info.is_file() {
            return Err(Error::other("expected a regular file"));
        }
        host_size(info.len())?;
        if self.0.contains_key(&key) {
            return Err(Error::other(format!("duplicate spelling of {key}")));
        }
        self.0.insert(key, Location::Host(path.to_owned()));
        Ok(())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn open(&self, path: &str) -> Option<Asset> {
        let entry = self.0.get(path).or_else(|| {
            let path = path.split_once(':').map_or(path, |(_, p)| p);
            let key = path
                .split(['/', '\\'])
                .filter(|s| !s.is_empty())
                .map(|s| s.split(';').next().unwrap())
                .collect::<Vec<_>>()
                .join("/")
                .to_ascii_uppercase();
            self.0.get(&key)
        })?;
        match entry {
            Location::Image(file) => Some(file.clone()),
            Location::Host(path) => Asset::host(path).ok(),
        }
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let file = self.open(path)?;
        let mut bytes = vec![0; file.size as usize];
        file.read_native(path, 0, &mut bytes).then_some(bytes)
    }
}

#[cfg(test)]
mod tests;

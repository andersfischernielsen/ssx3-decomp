use super::*;
use crate::iso::tests::{Mem, record};
use crate::pack::{BuildOptions, Pack};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ssx3-assets-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const ROOT: usize = 16 * SECTOR + 156;
const DIR: usize = 17 * SECTOR;

fn image(entries: &[Vec<u8>]) -> Mem {
    let mut bytes = vec![0; 21 * SECTOR];
    bytes[ROOT..ROOT + 34].copy_from_slice(&record(&[0], 17, SECTOR as u32, true));
    let mut at = DIR;
    for entry in entries {
        bytes[at..at + entry.len()].copy_from_slice(entry);
        at += entry.len();
    }
    Mem(bytes)
}

fn index(source: Mem) -> io::Result<Assets> {
    Assets::disc(Disc::from_source(Box::new(source)))
}

fn rejects(source: Mem, path: &str, reason: &str) {
    let error = index(source).err().expect("accepted malformed image");
    let text = error.to_string();
    assert!(text.contains(path) && text.contains(reason), "{text}");
}

#[test]
fn an_early_error_does_not_prevent_a_later_open() {
    let slot = Mutex::new(None);
    assert!(cached(&slot, Path::new("a"), || Err(ErrorKind::NotFound.into())).is_err());
    let first = cached(&slot, Path::new("a"), || {
        index(image(&[record(b"A", 18, 1, false)]))
    })
    .unwrap();
    let again = cached(&slot, Path::new("a"), || panic!("second directory walk")).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(again.read("A"), Some(vec![0]));
    let other = cached(&slot, Path::new("b"), || index(image(&[]))).unwrap();
    assert!(other.read("A").is_none());
}

#[test]
fn invalid_root_and_directory_ranges() {
    rejects(Mem(vec![0; SECTOR]), "/", "volume descriptor");
    let mut bad = image(&[]);
    bad.0[ROOT] = 33;
    rejects(bad, "/", "root record");
    let mut bad = image(&[]);
    bad.0[ROOT + 10..ROOT + 14].copy_from_slice(&u32::MAX.to_le_bytes());
    rejects(bad, "/", "outside the image");
    let files = index(image(&[
        record(b"LOOP", 17, 2048, true),
        record(b"BAD", 21, 2048, true),
        record(b"SHORT", 20, 2049, true),
        record(b"A", 18, 1, false),
    ]))
    .unwrap();
    assert_eq!(files.names().collect::<Vec<_>>(), ["A"]);
}

#[test]
fn keep_good_records_and_read_across_sector_boundaries() {
    let mut short = image(&[record(b"A", 18, 2, false)]);
    short.0[DIR] = 32;
    assert!(index(short).unwrap().open("A").is_none());
    let mut small = image(&[record(b"B", 18, 2, false)]);
    small.0[ROOT + 10..ROOT + 14].copy_from_slice(&33u32.to_le_bytes());
    assert!(index(small).unwrap().open("B").is_none());
    let mut split = image(&[]);
    split.0[ROOT + 10..ROOT + 14].copy_from_slice(&4096u32.to_le_bytes());
    // Eight records of 254 bytes leave just 16 bytes in the first sector.
    for i in 0..8 {
        let pos = DIR + i * 254;
        split.0[pos..pos + 34].copy_from_slice(&record(&[b'A' + i as u8], 20, 1, false));
        split.0[pos] = 254;
    }
    split.0[DIR + 2032..DIR + 2066].copy_from_slice(&record(b"Z", 20, 1, false));
    assert!(index(split).unwrap().open("Z").is_some());
}

#[test]
fn names_must_fit_the_record_and_decode() {
    for len in [0, 2] {
        let mut bad = image(&[record(b"A", 18, 2, false)]);
        bad.0[DIR + 32] = len;
        assert_eq!(index(bad).unwrap().names().count(), 0);
    }
    let files = index(image(&[
        record(&[0xff], 18, 1, false),
        record(b"A;1", 18, 1, false),
        record(b"a;2", 19, 2, false),
    ]))
    .unwrap();
    assert_eq!(files.names().collect::<Vec<_>>(), ["A", "\u{fffd}"]);
    assert_eq!(files.read("a"), Some(vec![0]));
}

#[test]
fn a_trimmed_file_keeps_its_prefix_and_declared_size() {
    let mut src = image(&[
        record(b"TAIL", 20, 2049, false),
        record(b"OUT", 21, 1, false),
        record(b"EMPTY", 22, 0, false),
    ]);
    src.0[21 * SECTOR - 1] = 7;
    let a = index(src).unwrap();
    assert_eq!(a.names().collect::<Vec<_>>(), ["EMPTY", "OUT", "TAIL"]);
    let f = a.open("TAIL").unwrap();
    assert_eq!(f.size(), 2049);
    let mut out = [0; 2];
    assert!(f.read_native("TAIL", 2047, &mut out));
    assert_eq!(out, [7, 0]);
    assert!(a.open("OUT").unwrap().read_native("OUT", 0, &mut [0]));
}

#[test]
fn a_failed_image_read_completes_with_zeros_and_warns_once() {
    struct Broken;
    impl Source for Broken {
        fn len(&self) -> u64 {
            64
        }
        fn read_at(&mut self, _: u64, buf: &mut [u8]) -> io::Result<()> {
            buf[0] = 42;
            Err(Error::other("bad sector"))
        }
    }
    let warning = Arc::new(Once::new());
    let mut f = Asset {
        source: Arc::new(Mutex::new(Box::new(Broken))),
        start: 0,
        size: 64,
        image: Some(warning.clone()),
    };
    for off in [10, 20] {
        let mut buf = [0; 4];
        assert!(f.clone().read_native("BANK", off, &mut buf));
        assert_eq!(buf, [42, 0, 0, 0]);
        assert!(warning.is_completed());
    }
    f.image = None;
    assert!(!f.read_native("HOST", 0, &mut [0; 4]));
}

#[test]
fn same_unaligned_range_and_exact_end_on_all_sources() {
    let dir = Scratch::new("sources");
    let root = dir.0.join("folder");
    fs::create_dir_all(root.join("d")).unwrap();
    let data: Vec<u8> = (0..2051).map(|i| (i % 251) as u8).collect();
    fs::write(root.join("d/Bin"), &data).unwrap();
    let mut src = image(&[record(b"D", 18, 2048, true)]);
    let file = record(b"BIN;1", 19, data.len() as u32, false);
    src.0[18 * SECTOR..18 * SECTOR + file.len()].copy_from_slice(&file);
    src.0[19 * SECTOR..19 * SECTOR + data.len()].copy_from_slice(&data);
    let path = dir.0.join("test.pack");
    Pack::build(
        &mut src,
        &mut File::create(&path).unwrap(),
        &BuildOptions {
            progress: None,
            should_cancel: None,
        },
    )
    .unwrap();
    let pack = Disc::from_source(Box::new(Pack::open_at(&path, 0).unwrap()));
    for a in [
        index(src).unwrap(),
        Assets::disc(pack).unwrap(),
        Assets::folder(&root).unwrap(),
    ] {
        assert_eq!(a.names().collect::<Vec<_>>(), ["D/BIN"]);
        assert_eq!(a.read("cdrom0:\\d\\bin;1").unwrap(), data);
        let f = a.open("/D/Bin").unwrap();
        assert_eq!(f.size(), 2051);
        let mut out = [0; 5];
        f.read_at(2046, &mut out).unwrap();
        assert_eq!(out, data[2046..]);
        assert!(f.read_at(2047, &mut out).is_err());
        assert!(f.read_at(u32::MAX, &mut []).is_err());
        f.read_at(2051, &mut []).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn linked_files_and_folders_work_and_ancestor_links_stop() {
    use std::os::unix::fs::symlink;
    let dir = Scratch::new("links");
    let root = dir.0.join("assets");
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join("data/a"), b"asset").unwrap();
    symlink("data/a", root.join("file")).unwrap();
    symlink("data", root.join("alias")).unwrap();
    symlink("..", root.join("data/loop")).unwrap();
    let files = Assets::folder(&root).unwrap();
    assert_eq!(
        files.names().collect::<Vec<_>>(),
        ["ALIAS/A", "DATA/A", "FILE"]
    );
    for name in files.names() {
        assert_eq!(files.read(name).unwrap(), b"asset");
    }
}

#[test]
fn an_unusable_entry_leaves_other_files_and_the_first_spelling_intact() {
    let dir = Scratch::new("odd");
    let root = dir.0.join("files");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("A"), b"first").unwrap();
    fs::write(dir.0.join("a"), b"second").unwrap();
    assert!(host_size(1 << 32).is_err());
    assert_eq!(host_size(u32::MAX as u64).unwrap(), u32::MAX);
    let mut index = Assets::folder(&root).unwrap();
    // Exercise the collision even on a case-insensitive volume.
    assert!(index.add(&dir.0.join("a"), "", &mut vec![]).is_err());
    assert_eq!(index.names().collect::<Vec<_>>(), ["A"]);
    assert_eq!(index.read("a").unwrap(), b"first");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let odd = root.join(std::ffi::OsStr::from_bytes(&[0xff]));
        assert_eq!(
            index.add(&odd, "", &mut vec![]).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
}

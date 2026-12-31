//! The disc image: the USA check, extraction, the file listing.

use std::path::Path;

use ssx3_core::iso::{Disc, SECTOR};
use ssx3_core::sha256::sha256_hex;

use crate::{Res, root};

/// SLUS_207.72 of SSX 3 (USA), the only version this project supports.
const EXPECTED_SHA256: &str = "1b49d05ca2793922180851b9e1ce9ae2291d61a7863565ac4e71f12e967af7bc";

pub fn open(iso: &Path) -> Res<Disc> {
    if !iso.is_file() {
        return Err(format!(
            "disc image not found: {}\nPut your image at the repository root as 'SSX 3 (USA).iso', \
             set SSX3_ISO or pass --iso.",
            iso.display()
        ));
    }
    Disc::open(iso).map_err(|e| format!("{}: {e}", iso.display()))
}

/// The bytes of the root file `name`.
fn read_root_file(disc: &mut Disc, name: &str) -> Res<Vec<u8>> {
    let e = disc.find(name).filter(|e| !e.dir).ok_or(format!(
        "{name} is not on the image: not the SSX 3 (USA) disc"
    ))?;
    let mut data = disc.read_vec(e.sector, e.size.div_ceil(SECTOR as u32));
    data.truncate(e.size as usize);
    Ok(data)
}

fn check_exe(exe: &[u8], what: &str) -> Res {
    let sha = sha256_hex(exe);
    if sha != EXPECTED_SHA256 {
        return Err(format!(
            "{what} has SHA-256 {sha}\n       expected {EXPECTED_SHA256} (SSX 3, USA, SLUS-20772).\n       \
             Other regions or revisions are not supported."
        ));
    }
    Ok(())
}

/// Check that `iso` is the SSX 3 (USA) disc, from its executable's hash.
pub fn check_usa(iso: &Path) -> Res {
    let mut disc = open(iso)?;
    check_exe(
        &read_root_file(&mut disc, "SLUS_207.72")?,
        "the disc image's SLUS_207.72",
    )?;
    println!("disc image OK (SLUS_207.72 SHA-256 matches SSX 3 USA)");
    Ok(())
}

/// `orig/SLUS_207.72` and `orig/SYSTEM.CNF` from the image, checked.
pub fn extract(iso: &Path) -> Res {
    let mut disc = open(iso)?;
    let out = root().join("orig");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    println!("Extracting from {} ...", iso.display());
    for name in ["SLUS_207.72", "SYSTEM.CNF"] {
        let data = read_root_file(&mut disc, name)?;
        let path = out.join(name);
        // A previous copy may be read-only.
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let exe = std::fs::read(out.join("SLUS_207.72")).map_err(|e| e.to_string())?;
    check_exe(&exe, "orig/SLUS_207.72")?;
    println!("orig/SLUS_207.72 OK (SHA-256 matches SSX 3 USA)");
    Ok(())
}

/// Every file with its sector and size, or the file holding each sector.
pub fn iso_ls(args: &[String]) -> Res {
    let image = args
        .first()
        .ok_or("usage: ssx3-tools iso-ls IMAGE [LSN...]")?;
    let mut disc = open(Path::new(image))?;
    let mut files = disc.files().map_err(|e| format!("{image}: {e}"))?;
    files.sort_by(|a, b| (a.sector, a.size, &a.path).cmp(&(b.sector, b.size, &b.path)));
    if args.len() > 1 {
        for q in &args[1..] {
            let hex = q.trim_start_matches("0x").trim_start_matches("0X");
            let q = u32::from_str_radix(hex, 16).map_err(|_| format!("not a hex sector: {q}"))?;
            for f in &files {
                if f.sector <= q && q < f.sector + f.size.div_ceil(SECTOR as u32) {
                    println!(
                        "{q:#x} -> {} (+{} sectors, size {})",
                        f.path,
                        q - f.sector,
                        f.size
                    );
                }
            }
        }
    } else {
        for f in &files {
            println!("{:#8x} {:10} {}", f.sector, f.size, f.path);
        }
    }
    Ok(())
}

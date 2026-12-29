//! `ssx3-tools`: set up a checkout and package the game from your disc image.
//! Run through the cargo aliases (`cargo setup`, `cargo bundle`, ...).

mod bundle;
mod disc;
mod icons;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
ssx3-tools <command>

  setup [--iso PATH]                       extract orig/, translate VU microcode and IOP modules
  extract [--iso PATH]                     orig/SLUS_207.72 and orig/SYSTEM.CNF from the image
  pack [--iso PATH] [OUT]                  the data pack (default target/bundle/ssx3.pack)
  bundle [--iso PATH] [--out DIR]          the standalone game for this OS (default dist/)
  iso-ls IMAGE [LSN...]                    files on the image, or the file at each sector (hex)

The image is --iso, else $SSX3_ISO, else 'SSX 3 (USA).iso' at the repository root.
";

/// The repository root (this crate is `crates/ssx3-tools`).
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub type Res<T = ()> = Result<T, String>;

/// `--iso PATH` / `--iso=PATH` taken out of `args`; the default image otherwise.
fn take_iso(args: &mut Vec<String>) -> Res<PathBuf> {
    let mut iso = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--iso" {
            if i + 1 >= args.len() {
                return Err("--iso needs a path".into());
            }
            iso = Some(args.remove(i + 1));
            args.remove(i);
        } else if let Some(p) = args[i].strip_prefix("--iso=") {
            iso = Some(p.to_string());
            args.remove(i);
        } else {
            i += 1;
        }
    }
    Ok(iso.map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("SSX3_ISO")
            .map(PathBuf::from)
            .unwrap_or_else(|| root().join("SSX 3 (USA).iso"))
    }))
}

fn run(mut args: Vec<String>) -> Res {
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        print!("{USAGE}");
        return Ok(());
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "setup" => {
            let iso = take_iso(&mut args)?;
            no_more(&args)?;
            bundle::setup(&iso)
        }
        "extract" => {
            let iso = take_iso(&mut args)?;
            no_more(&args)?;
            disc::extract(&iso)
        }
        "pack" => {
            let iso = take_iso(&mut args)?;
            if args.len() > 1 {
                return Err(format!("unexpected argument {}", args[1]));
            }
            let out = args
                .first()
                .map(PathBuf::from)
                .unwrap_or_else(bundle::default_pack);
            disc::check_usa(&iso)?;
            bundle::make_pack(&iso, &out)
        }
        "bundle" => {
            let iso = take_iso(&mut args)?;
            let mut out = root().join("dist");
            if let Some(i) = args
                .iter()
                .position(|a| a == "--out" || a.starts_with("--out="))
            {
                out = match args[i].strip_prefix("--out=") {
                    Some(p) => PathBuf::from(p),
                    None => PathBuf::from(args.get(i + 1).ok_or("--out needs a directory")?),
                };
                args.drain(i..(i + 1 + (args[i] == "--out") as usize));
            }
            no_more(&args)?;
            bundle::bundle(&iso, &out)
        }
        "iso-ls" => disc::iso_ls(&args),
        _ => Err(format!("unknown command {cmd}\n\n{USAGE}")),
    }
}

fn no_more(args: &[String]) -> Res {
    match args.first() {
        Some(a) => Err(format!("unexpected argument {a}")),
        None => Ok(()),
    }
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

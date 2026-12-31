//! Setup, the data pack and the standalone build.
//!
//! `bundle` builds for the OS it runs on, no cross-building: run it on a Mac
//! for macOS, on Linux for Linux, on Windows for Windows (a Linux build can be
//! made anywhere with Docker: `tools/bundle/Dockerfile`).
//!
//! - macOS: `dist/SSX3.app`, the pack in `Contents/Resources` (a signed binary
//!   cannot carry appended data, and Apple Silicon runs only signed code; the
//!   bundle is signed ad hoc).
//! - Linux: `dist/ssx3-linux-<arch>`, one file: the pack appended to the
//!   executable, which reads it back from itself.
//! - Windows: `dist\ssx3-windows-<arch>.exe`, one file, the same way.
//!
//! The pack (`ssx3_core::pack`) is the disc image without the padding files
//! and all-zero sectors, about 2.4 GB. A play build needs nothing generated
//! from the disc, so no full setup is run. The output contains the game: it
//! is for your own use, do not distribute it.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use ssx3_core::iso::SECTOR;
use ssx3_core::pack::{BuildOptions, BuildPhase, Pack, TRAILER};

use crate::{Res, disc, icons, root};

pub fn default_pack() -> PathBuf {
    root().join("target/bundle/ssx3.pack")
}

fn run(cmd: &mut Command) -> Res {
    println!("+ {cmd:?}");
    let st = cmd
        .status()
        .map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{:?} failed ({st})", cmd.get_program()))
    }
}

fn cargo() -> Command {
    let mut c = Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()));
    c.current_dir(root());
    c
}

/// One-time setup of a fresh checkout: `orig/`, then the translated VU microcode and IOP
/// modules in `generated/` (not in git: they are made from your own copy).
pub fn setup(iso: &Path) -> Res {
    disc::extract(iso)?;
    let vu = root().join("generated/vu/mod.rs");
    if !vu.is_file() {
        run(cargo().args(["run", "--release", "-p", "ssx3-ps2", "--bin", "vu_recomp"]))?;
        touch(&root().join("crates/ssx3-vu/build.rs"));
    }
    let abs = std::path::absolute(iso).map_err(|e| e.to_string())?;
    run(cargo()
        .args([
            "run",
            "--release",
            "-p",
            "ssx3-recomp",
            "--bin",
            "recomp-iop",
            "--",
        ])
        .arg(abs))?;
    touch(&root().join("crates/ssx3-iop-gen/build.rs"));
    Ok(())
}

/// Make cargo run a build script again (they watch their own file) after
/// code they include appeared.
fn touch(path: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

fn stamp_of(iso: &Path, extra: &str) -> Res<String> {
    let m = std::fs::metadata(iso).map_err(|e| format!("{}: {e}", iso.display()))?;
    let secs = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Ok(format!("{} {secs}{extra}\n", m.len()))
}

fn stamp_path(out: &Path) -> PathBuf {
    let mut s = out.as_os_str().to_owned();
    s.push(".stamp");
    s.into()
}

/// Write the pack for `iso` to `out` (reused while the image is unchanged).
pub fn make_pack(iso: &Path, out: &Path) -> Res {
    let stamp = stamp_of(iso, "")?;
    let stamp_file = stamp_path(out);
    if out.exists() && std::fs::read_to_string(&stamp_file).ok().as_deref() == Some(&stamp) {
        println!("pack: {} is up to date", out.display());
        return Ok(());
    }
    let mut src = std::fs::File::open(iso).map_err(|e| format!("{}: {e}", iso.display()))?;
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut tmp = out.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let file = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut w = BufWriter::with_capacity(1 << 20, file);
    let last = std::cell::Cell::new((u8::MAX, 0u64));
    let progress = |phase: BuildPhase, done: u64, total: u64| {
        let (name, p) = match phase {
            BuildPhase::Scan => ("scanning", 0),
            BuildPhase::Write => ("writing", 1),
        };
        let pct = if total == 0 { 100 } else { 100 * done / total };
        if last.get() != (p, pct) {
            last.set((p, pct));
            eprint!("\rpack: {name} {pct}%");
            if pct == 100 {
                eprintln!();
            }
        }
    };
    let rep = Pack::build(
        &mut src,
        &mut w,
        &BuildOptions {
            progress: Some(&progress),
            should_cancel: None,
        },
    )
    .map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    drop(w);
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::write(&stamp_file, stamp).map_err(|e| e.to_string())?;
    println!(
        "pack: {}: {:.2} GB of {:.2} GB, {} extents",
        out.display(),
        rep.kept_bytes as f64 / 1e9,
        rep.sectors as f64 * SECTOR as f64 / 1e9,
        rep.extents
    );
    Ok(())
}

/// The app icon from the game's logo: `ssx3.ico` (Windows) and `ssx3.icns`
/// (macOS) in `dir`.
fn make_icons(iso: &Path, dir: &Path) -> Res {
    let stamp = stamp_of(iso, " 0.84")?;
    let stamp_file = dir.join("stamp");
    if dir.join("ssx3.ico").exists()
        && dir.join("ssx3.icns").exists()
        && std::fs::read_to_string(&stamp_file).ok().as_deref() == Some(&stamp)
    {
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    println!("icon: from the logo in DATA/UI/FE_1.SSH");
    let icon = ssx3_core::assets::Assets::disc(disc::open(iso)?)
        .map_err(|e| e.to_string())?
        .read(ssx3_core::icon::SHEET)
        .and_then(|sheet| ssx3_core::icon::from_sheet(&sheet, 1024))
        .ok_or("the logo is not on the disc (DATA/UI/FE_1.SSH)")?;
    let pngs = icons::pngs(&icon);
    std::fs::write(dir.join("ssx3.ico"), icons::ico(&pngs)).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("ssx3.icns"), icons::icns(&pngs)).map_err(|e| e.to_string())?;
    std::fs::write(stamp_file, stamp).map_err(|e| e.to_string())
}

/// The ssx3 window binary for this machine (cargo's `game` profile); on
/// Windows with `ico` compiled in as its icon (`crates/ssx3/build.rs`).
fn build_binary(ico: Option<&Path>) -> Res<PathBuf> {
    let mut c = cargo();
    c.args(["build", "--profile", "game", "-p", "ssx3", "--bin", "ssx3"]);
    if let Some(ico) = ico {
        c.env(
            "SSX3_ICON",
            std::path::absolute(ico).map_err(|e| e.to_string())?,
        );
    }
    run(&mut c)?;
    let target = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(t) => root().join(t),
        None => root().join("target"),
    };
    Ok(target
        .join("game")
        .join(if cfg!(windows) { "ssx3.exe" } else { "ssx3" }))
}

/// `out` = `exe` + `pack` + trailer (the pack's file offset).
fn append_pack(exe: &Path, pack: &Path, out: &Path) -> Res {
    let e = |e: std::io::Error| e.to_string();
    std::fs::copy(exe, out).map_err(e)?;
    let mut o = std::fs::OpenOptions::new()
        .append(true)
        .open(out)
        .map_err(e)?;
    let start = o.metadata().map_err(e)?.len();
    let mut p = std::fs::File::open(pack).map_err(e)?;
    std::io::copy(&mut p, &mut o).map_err(e)?;
    o.write_all(&start.to_le_bytes()).map_err(e)?;
    o.write_all(TRAILER).map_err(e)?;
    drop(o);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o755));
    }
    println!(
        "bundle: {} ({:.2} GB)",
        out.display(),
        std::fs::metadata(out).map_err(e)?.len() as f64 / 1e9
    );
    Ok(())
}

const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>SSX 3</string>
  <key>CFBundleDisplayName</key><string>SSX 3</string>
  <key>CFBundleIdentifier</key><string>local.ssx3.native</string>
  <key>CFBundleExecutable</key><string>ssx3</string>
  <key>CFBundleIconFile</key><string>ssx3</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
"#;

fn bundle_macos(exe: &Path, pack: &Path, icons: &Path, out_dir: &Path) -> Res {
    let e = |e: std::io::Error| e.to_string();
    let app = out_dir.join("SSX3.app");
    let _ = std::fs::remove_dir_all(&app);
    std::fs::create_dir_all(app.join("Contents/MacOS")).map_err(e)?;
    std::fs::create_dir_all(app.join("Contents/Resources")).map_err(e)?;
    std::fs::copy(exe, app.join("Contents/MacOS/ssx3")).map_err(e)?;
    // A hard link where possible (same volume), else a copy.
    let res = app.join("Contents/Resources/ssx3.pack");
    if std::fs::hard_link(pack, &res).is_err() {
        std::fs::copy(pack, &res).map_err(e)?;
    }
    std::fs::copy(
        icons.join("ssx3.icns"),
        app.join("Contents/Resources/ssx3.icns"),
    )
    .map_err(e)?;
    std::fs::write(app.join("Contents/Info.plist"), INFO_PLIST).map_err(e)?;
    run(Command::new("codesign")
        .args(["--force", "--deep", "--sign", "-"])
        .arg(&app))?;
    println!("bundle: {}", app.display());
    Ok(())
}

/// The standalone game for this OS.
pub fn bundle(iso: &Path, out_dir: &Path) -> Res {
    if !cfg!(any(target_os = "macos", target_os = "linux", windows)) {
        return Err(format!("unsupported OS {}", std::env::consts::OS));
    }
    disc::check_usa(iso)?;
    let pack = default_pack();
    make_pack(iso, &pack)?;
    let icons = root().join("target/bundle/icon");
    make_icons(iso, &icons)?;
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let ico = icons.join("ssx3.ico");
    let exe = build_binary(cfg!(windows).then_some(ico.as_path()))?;
    let arch = std::env::consts::ARCH;
    if cfg!(target_os = "macos") {
        bundle_macos(&exe, &pack, &icons, out_dir)
    } else if cfg!(windows) {
        append_pack(
            &exe,
            &pack,
            &out_dir.join(format!("ssx3-windows-{arch}.exe")),
        )
    } else {
        append_pack(&exe, &pack, &out_dir.join(format!("ssx3-linux-{arch}")))
    }
}

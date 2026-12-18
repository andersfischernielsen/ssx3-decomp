use anyhow::{Context, Result, anyhow, bail, ensure};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::release;

fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    // Finder does not load shell profiles; rustup normally lives here.
    let mut paths: Vec<_> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|p| p.join(".cargo")))
    {
        paths.push(home.join("bin"));
    }
    if let Ok(path) = std::env::join_paths(paths) {
        cmd.env("PATH", path);
    }
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn output(cmd: &mut Command) -> Result<String> {
    let p = cmd
        .output()
        .with_context(|| format!("Cannot run {}", cmd.get_program().to_string_lossy()))?;
    ensure!(
        p.status.success(),
        "{}: {} ({})",
        cmd.get_program().to_string_lossy(),
        String::from_utf8_lossy(&p.stderr).trim(),
        p.status
    );
    Ok(String::from_utf8(p.stdout)?.trim().to_owned())
}

pub fn missing_tools() -> Vec<&'static str> {
    ["cargo", "rustc"]
        .into_iter()
        .filter(|p| output(command(p).arg("--version")).is_err())
        .collect()
}

fn stream_log(
    mut output: impl Read,
    mut log: impl Write,
    show: &mut impl FnMut(&[u8]),
) -> io::Result<()> {
    let mut written = Ok(());
    let mut buf = [0; 8192];
    loop {
        let n = match output.read(&mut buf) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            return written;
        }
        // Keep draining and showing output even if the on-disk log is full.
        if written.is_ok() {
            written = log.write_all(&buf[..n]);
        }
        show(&buf[..n]);
    }
}

fn logged(mut cmd: Command, mut log: &File, show: &mut impl FnMut(&[u8])) -> Result<()> {
    let header = format!("+ {cmd:?}\n");
    log.write_all(header.as_bytes())?;
    show(header.as_bytes());
    let program = cmd.get_program().to_owned();
    let (output, writer) = io::pipe()?;
    let mut child = cmd
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()
        .with_context(|| format!("Cannot start {}", program.to_string_lossy()))?;
    drop(cmd); // Only the child should hold the write end while we wait for EOF.
    let copy = stream_log(output, log, show);
    let status = child.wait()?;
    copy.context("Streaming build output to build.log")?;
    ensure!(
        status.success(),
        "{} failed ({status})",
        program.to_string_lossy()
    );
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Cannot read {}", path.display())),
    }
}

pub fn save(home: &Path, name: &str, content: &str) -> Result<()> {
    fs::create_dir_all(home)?;
    let mut tmp = tempfile::NamedTempFile::new_in(home)?;
    tmp.write_all(content.as_bytes())?;
    tmp.persist(home.join(name))?;
    Ok(())
}

pub fn disc(home: &Path) -> Result<PathBuf> {
    Ok(read_optional(&home.join("disc-path"))?
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("SSX3_ISO").map(PathBuf::from))
        .unwrap_or_else(|| home.join("SSX 3 (USA).iso")))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Install {
    pub slot: bool,
    pub revision: String,
    pub bundle: PathBuf,
}

fn bundle_path(dir: &Path) -> PathBuf {
    let arch = std::env::consts::ARCH;
    dir.join(if cfg!(target_os = "macos") {
        "SSX3.app".into()
    } else if cfg!(windows) {
        format!("ssx3-windows-{arch}.exe")
    } else {
        format!("ssx3-linux-{arch}")
    })
}

pub fn installed(home: &Path) -> Result<Option<Install>> {
    let Some(record) = read_optional(&home.join("installed"))? else {
        return Ok(None);
    };
    let Some((slot @ ("0" | "1"), rev)) = record.trim_end().split_once(' ') else {
        bail!(
            "Invalid installation record: {}",
            home.join("installed").display()
        );
    };
    ensure!(
        release::valid_tag(rev) || (rev.len() == 40 && rev.bytes().all(|c| c.is_ascii_hexdigit())),
        "Invalid installed revision"
    );
    Ok(Some(Install {
        slot: slot == "1",
        revision: rev.to_owned(),
        bundle: bundle_path(&home.join(slot)),
    }))
}

fn update_with(
    home: &Path,
    iso: &Path,
    tag: &str,
    build: impl FnOnce(&Path, &File) -> Result<()>,
) -> Result<()> {
    ensure!(iso.is_file(), "Disc image not found: {}", iso.display());
    fs::create_dir_all(home)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("build.lock"))?;
    with_build_lock(lock, || {
        let log = File::create(home.join("build.log"))?;
        let slot = if installed(home)?.is_some_and(|i| !i.slot) {
            "1"
        } else {
            "0"
        };
        let out = home.join(slot);
        build(&out, &log)?;
        ensure!(
            bundle_path(&out).exists(),
            "No game bundle found in {}",
            out.display()
        );
        save(home, "installed", &format!("{slot} {tag}\n"))
    })
}

fn with_build_lock(lock: File, build: impl FnOnce() -> Result<()>) -> Result<()> {
    lock.try_lock()
        .context("Another launcher may already be building")?;
    let result = build();
    // On Unix a concurrently forked child can still hold this file description until exec.
    // Closing our descriptor alone would leave the next build locked out in that window.
    lock.unlock().context("Releasing launcher build lock")?;
    result
}

pub fn update(home: &Path, iso: &Path, tag: &str, mut show: impl FnMut(&[u8])) -> Result<()> {
    let iso = std::path::absolute(iso)?;
    update_with(home, &iso, tag, |out, log| {
        let header = format!("Building source release {tag}\n");
        let mut log = log;
        log.write_all(header.as_bytes())?;
        show(header.as_bytes());
        let source = tempfile::tempdir_in(home)?;
        let repo = release::download(tag, source.path()).context("Downloading release source")?;
        let mut cargo = command("cargo");
        cargo
            // ssx3-tools embeds its source directory; do not reuse it across archives.
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .current_dir(repo)
            .args(["bundle", "--iso"])
            .arg(&iso)
            .arg("--out")
            .arg(out);
        logged(cargo, log, &mut show)
    })
}

pub fn play(home: &Path) -> Result<()> {
    let game = installed(home)?.context("No built game yet")?.bundle;
    if cfg!(target_os = "macos") {
        output(Command::new("open").current_dir(home).arg(game))?;
    } else {
        Command::new(&game)
            .current_dir(home)
            .spawn()
            .map_err(|e| anyhow!("Cannot open {}: {e}", game.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn build_lock_releases_even_if_a_descriptor_was_inherited() -> Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        let lock = file.reopen()?;
        let _inherited = lock.try_clone()?;
        let next = file.reopen()?;
        let result = with_build_lock(lock, || {
            assert!(matches!(
                next.try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ));
            bail!("build failed")
        });
        assert_eq!(result.unwrap_err().to_string(), "build failed");
        with_build_lock(next, || Ok(()))
    }

    #[test]
    fn full_log_still_drains_all_child_output() {
        let bytes = 256 * 1024;
        let mut seen = 0;
        let mut disk = [0; 16];
        let error = stream_log(io::repeat(b'x').take(bytes), &mut disk[..], &mut |chunk| {
            seen += chunk.len() as u64;
        })
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WriteZero);
        assert_eq!(seen, bytes);
    }

    #[test]
    fn failed_command_streams_both_outputs_and_keeps_the_full_log() -> Result<()> {
        let tmp = tempfile::NamedTempFile::new()?;
        let mut cmd = if cfg!(windows) {
            command("cmd")
        } else {
            command("sh")
        };
        if cfg!(windows) {
            cmd.args([
                "/d",
                "/c",
                "echo compiling & echo diagnostic 1>&2 & exit /b 3",
            ]);
        } else {
            cmd.args(["-c", "echo compiling; echo diagnostic >&2; exit 3"]);
        }
        let mut seen = Vec::new();
        assert!(logged(cmd, tmp.as_file(), &mut |b| seen.extend_from_slice(b)).is_err());
        assert_eq!(seen, fs::read(tmp.path())?);
        let lines: Vec<_> = std::str::from_utf8(&seen)?
            .lines()
            .skip(1)
            .map(str::trim)
            .collect();
        assert_eq!(lines, ["compiling", "diagnostic"]);
        Ok(())
    }

    #[test]
    fn update_publishes_only_a_successful_bundle() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path().join("player data");
        let iso = tmp.path().join("my disc.iso");
        let build = |out: &Path, _: &File| {
            fs::create_dir_all(out)?;
            fs::write(bundle_path(out), "playable")?;
            Ok(())
        };
        assert!(update_with(&home, &iso, "v1.0.0", build).is_err());
        File::create(&iso)?;
        update_with(&home, &iso, "v1.0.0", build)?;
        let old = installed(&home)?.unwrap();
        assert_eq!(old.revision, "v1.0.0");
        let failure = update_with(&home, &iso, "v1.0.1", |out, _| {
            fs::create_dir_all(out)?;
            fs::write(bundle_path(out), "partial")?;
            bail!("failed build")
        });
        assert!(failure.is_err());
        assert_eq!(installed(&home)?.unwrap().bundle, old.bundle);
        assert_eq!(fs::read_to_string(&old.bundle)?, "playable");
        update_with(&home, &iso, "v1.0.1", build)?;
        let next = installed(&home)?.unwrap();
        assert_ne!(next.slot, old.slot);
        assert_eq!(next.revision, "v1.0.1");
        fs::remove_file(iso)?;
        assert!(installed(&home)?.unwrap().bundle.exists());
        Ok(())
    }
}

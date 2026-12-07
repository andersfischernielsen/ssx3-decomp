use anyhow::{anyhow, bail, ensure, Context, Result};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REMOTE: &str = "https://github.com/andersfischernielsen/ssx3-decomp.git";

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
    cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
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
    ["git", "cargo", "rustc"]
        .into_iter()
        .filter(|p| output(command(p).arg("--version")).is_err())
        .collect()
}

pub fn latest(remote: &OsStr) -> Result<String> {
    let refs = output(
        command("git")
            .args([
                "-c",
                "http.lowSpeedLimit=1",
                "-c",
                "http.lowSpeedTime=15",
                "ls-remote",
                "--exit-code",
            ])
            .arg(remote)
            .arg("refs/heads/main"),
    )?;
    refs.split_once('\t')
        .map(|(sha, _)| sha.to_owned())
        .filter(|sha| sha.len() == 40 && sha.bytes().all(|c| c.is_ascii_hexdigit()))
        .context("No valid main revision found")
}

fn logged(cmd: &mut Command, log: &File) -> Result<()> {
    writeln!(&*log, "+ {cmd:?}")?;
    let status = cmd
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .status()
        .with_context(|| format!("Cannot start {}", cmd.get_program().to_string_lossy()))?;
    ensure!(
        status.success(),
        "{} failed ({status})",
        cmd.get_program().to_string_lossy()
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

#[derive(Debug)]
pub struct Install {
    slot: bool,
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
        rev.len() == 40 && rev.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid installed revision"
    );
    Ok(Some(Install {
        slot: slot == "1",
        revision: rev.to_owned(),
        bundle: bundle_path(&home.join(slot)),
    }))
}

fn checkout(home: &Path, remote: &OsStr, log: &File) -> Result<(PathBuf, String)> {
    let repo = home.join("source");
    let git = |args: &[&str]| output(command("git").current_dir(&repo).args(args));
    if repo.exists() {
        ensure!(
            git(&["branch", "--show-current"])? == "main"
                && git(&["status", "--porcelain"])?.is_empty(),
            "{} is not a clean main checkout",
            repo.display()
        );
        logged(
            command("git")
                .current_dir(&repo)
                .arg("fetch")
                .arg(remote)
                .arg("refs/heads/main"),
            log,
        )?;
        // Never overwrite local changes or build an unadvertised local commit.
        git(&["merge-base", "--is-ancestor", "HEAD", "FETCH_HEAD"])
            .context("Checkout has diverged from main")?;
        logged(
            command("git")
                .current_dir(&repo)
                .args(["merge", "--ff-only", "FETCH_HEAD"]),
            log,
        )?;
    } else {
        let staging = tempfile::tempdir_in(home)?;
        let dest = staging.path().join("source");
        logged(
            command("git")
                .args(["clone", "--single-branch", "--branch", "main"])
                .arg(remote)
                .arg(&dest),
            log,
        )?;
        fs::rename(dest, &repo)?;
    }
    let rev = git(&["rev-parse", "HEAD"])?;
    Ok((repo, rev))
}

fn update_with(
    home: &Path,
    iso: &Path,
    remote: &OsStr,
    bundle: impl FnOnce(&Path, &Path, &Path, &File) -> Result<()>,
) -> Result<()> {
    ensure!(iso.is_file(), "Disc image not found: {}", iso.display());
    fs::create_dir_all(home)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("build.lock"))?;
    lock.try_lock()
        .context("Another launcher may already be building")?;
    let log = File::create(home.join("build.log"))?;
    let (repo, rev) = checkout(home, remote, &log)?;
    let slot = if installed(home)?.is_some_and(|i| !i.slot) {
        "1"
    } else {
        "0"
    };
    let out = home.join(slot);
    bundle(&repo, iso, &out, &log)?;
    ensure!(
        bundle_path(&out).exists(),
        "No game bundle found in {}",
        out.display()
    );
    save(home, "installed", &format!("{slot} {rev}\n"))
}

pub fn update(home: &Path, iso: &Path) -> Result<()> {
    let iso = std::path::absolute(iso)?;
    update_with(home, &iso, REMOTE.as_ref(), |repo, iso, out, log| {
        logged(
            command("cargo")
                .current_dir(repo)
                .args(["bundle", "--iso"])
                .arg(iso)
                .arg("--out")
                .arg(out),
            log,
        )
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

    #[test]
    fn update_publishes_only_a_successful_bundle() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path().join("player data");
        let remote = tmp.path().join("upstream");
        fs::create_dir(&remote)?;
        let git = |args: &[&str]| output(command("git").current_dir(&remote).args(args));
        git(&["init", "-b", "main"])?;
        git(&["config", "user.name", "Test"])?;
        git(&["config", "user.email", "test@example.invalid"])?;
        git(&["config", "commit.gpgsign", "false"])?;
        git(&["commit", "--allow-empty", "-m", "first"])?;
        let first = latest(remote.as_os_str())?;
        assert!(!home.exists(), "checking must not clone");
        let iso = tmp.path().join("my disc.iso");
        let build = |repo: &Path, image: &Path, out: &Path, _: &File| {
            assert_eq!(repo, home.join("source"));
            assert_eq!(image, iso);
            fs::create_dir_all(out)?;
            fs::write(bundle_path(out), "playable")?;
            Ok(())
        };
        assert!(update_with(&home, &iso, remote.as_os_str(), build).is_err());
        File::create(&iso)?;
        update_with(&home, &iso, remote.as_os_str(), build)?;
        let old = installed(&home)?.unwrap();
        assert_eq!(old.revision, first);
        git(&["commit", "--allow-empty", "-m", "update"])?;
        let failure = update_with(&home, &iso, remote.as_os_str(), |_, _, out, _| {
            fs::create_dir_all(out)?;
            fs::write(bundle_path(out), "partial")?;
            bail!("failed build")
        });
        assert!(failure.is_err());
        assert_eq!(installed(&home)?.unwrap().bundle, old.bundle);
        assert_eq!(fs::read_to_string(&old.bundle)?, "playable");
        update_with(&home, &iso, remote.as_os_str(), build)?;
        let next = installed(&home)?.unwrap();
        assert_ne!(next.slot, old.slot);
        assert_eq!(next.revision, latest(remote.as_os_str())?);
        fs::remove_file(iso)?;
        assert!(installed(&home)?.unwrap().bundle.exists());
        Ok(())
    }
}

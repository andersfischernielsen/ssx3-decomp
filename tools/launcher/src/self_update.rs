use anyhow::{bail, ensure, Context, Result};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::release::{self, Version};

/// The release this launcher was built for; set by `release.yml`, absent in local builds.
pub fn current() -> Option<Version> {
    option_env!("SSX3_LAUNCHER_VERSION").and_then(Version::parse)
}

/// What to replace: the `.app` bundle around the executable on macOS, else the executable.
fn target(exe: &Path) -> PathBuf {
    let bundle = exe
        .parent()
        .filter(|macos| macos.ends_with("Contents/MacOS"))
        .and_then(|macos| macos.parent()?.parent())
        .filter(|app| app.extension().is_some_and(|e| e == "app"));
    match bundle {
        Some(app) if cfg!(target_os = "macos") => app.to_owned(),
        _ => exe.to_owned(),
    }
}

/// Unpacks this platform's release asset into `dir`; returns the replacement for `target`.
fn unpack(bytes: &[u8], dir: &Path, target: &Path) -> Result<PathBuf> {
    if cfg!(target_os = "macos") {
        let zip = dir.join("launcher.zip");
        fs::write(&zip, bytes)?;
        let out = dir.join("unpacked");
        let status = Command::new("ditto")
            .args(["-x", "-k"])
            .arg(&zip)
            .arg(&out)
            .status()
            .context("Cannot run ditto")?;
        ensure!(status.success(), "Cannot unpack the launcher ({status})");
        let app = out.join("SSX3-Launcher.app");
        let exe = app.join("Contents/MacOS/ssx3-launcher");
        ensure!(exe.is_file(), "No launcher in the downloaded archive");
        Ok(if target.extension().is_some_and(|e| e == "app") {
            app
        } else {
            exe
        })
    } else if cfg!(windows) {
        let exe = dir.join("ssx3-launcher.exe");
        fs::write(&exe, bytes)?;
        Ok(exe)
    } else {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
        for entry in archive.entries()? {
            let mut entry = entry?;
            if entry.header().entry_type().is_file()
                && entry.path()?.as_ref() == Path::new("ssx3-launcher")
            {
                let exe = dir.join("ssx3-launcher");
                let mut data = Vec::new();
                entry.read_to_end(&mut data)?;
                fs::write(&exe, data)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
                }
                return Ok(exe);
            }
        }
        bail!("No launcher in the downloaded archive")
    }
}

/// Where the running launcher goes while it is replaced. Windows cannot delete a running
/// executable, so it stays beside the new one until the next start; elsewhere it goes into
/// the staging directory, which is deleted afterwards.
fn retired(target: &Path, staging: &Path) -> PathBuf {
    if cfg!(windows) {
        target.with_extension("old")
    } else {
        staging.join("old")
    }
}

fn replace(target: &Path, new: &Path, old: &Path) -> Result<()> {
    if old.exists() {
        fs::remove_file(old)?;
    }
    fs::rename(target, old).context("Cannot move the running launcher aside")?;
    if let Err(err) = fs::rename(new, target) {
        let _ = fs::rename(old, target);
        return Err(err).context("Cannot put the new launcher in place");
    }
    Ok(())
}

/// Downloads the launcher of a release and puts it where the running one is.
/// Returns the path to start the new launcher from.
pub fn install(asset: &release::Asset) -> Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let target = target(&exe);
    let dir = target
        .parent()
        .context("Launcher has no parent directory")?;
    let bytes = release::fetch(asset).context("Downloading the launcher")?;
    let staging = tempfile::Builder::new()
        .prefix(".ssx3-launcher-update")
        .tempdir_in(dir)
        .with_context(|| format!("Cannot write to {}", dir.display()))?;
    let new = unpack(&bytes, staging.path(), &target)?;
    replace(&target, &new, &retired(&target, staging.path()))?;
    Ok(target)
}

/// Starts the launcher at `target` (from `install`) as a new process.
pub fn relaunch(target: &Path) -> Result<()> {
    let mut cmd = if target.extension().is_some_and(|e| e == "app") {
        let mut open = Command::new("open");
        open.arg("-n").arg(target);
        open
    } else {
        Command::new(target)
    };
    cmd.spawn()
        .with_context(|| format!("Cannot start {}", target.display()))?;
    Ok(())
}

/// Removes the executable a previous update on Windows left behind.
pub fn clean_up() {
    if cfg!(windows) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = fs::remove_file(exe.with_extension("old"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "downloads the public GitHub release; run explicitly"]
    fn published_launcher_downloads_and_unpacks() -> Result<()> {
        let latest = release::latest()?;
        let asset = latest.launcher.context("No launcher for this platform")?;
        let bytes = release::fetch(&asset)?;
        let tmp = tempfile::tempdir()?;
        let exe = unpack(&bytes, tmp.path(), Path::new("/x/ssx3-launcher"))?;
        assert!(fs::metadata(exe)?.len() > 1024 * 1024);
        println!("Verified launcher of {}", latest.tag);
        Ok(())
    }

    #[test]
    fn replaces_the_bundle_on_macos_and_the_executable_elsewhere() {
        let exe = Path::new("/Applications/SSX3-Launcher.app/Contents/MacOS/ssx3-launcher");
        let expected = if cfg!(target_os = "macos") {
            Path::new("/Applications/SSX3-Launcher.app")
        } else {
            exe
        };
        assert_eq!(target(exe), expected);
        let loose = Path::new("/home/me/bin/ssx3-launcher");
        assert_eq!(target(loose), loose);
    }

    #[test]
    fn replace_swaps_in_the_new_launcher_and_restores_on_failure() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let target = tmp.path().join("launcher");
        let old = tmp.path().join("old");
        fs::write(&target, "v1")?;
        assert!(replace(&target, &tmp.path().join("missing"), &old).is_err());
        assert_eq!(fs::read_to_string(&target)?, "v1");
        let new = tmp.path().join("new");
        fs::write(&new, "v2")?;
        replace(&target, &new, &old)?;
        assert_eq!(fs::read_to_string(&target)?, "v2");
        assert_eq!(fs::read_to_string(&old)?, "v1");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unpacks_the_bundle_from_the_macos_archive() -> Result<()> {
        let src = tempfile::tempdir()?;
        let app = src.path().join("SSX3-Launcher.app");
        fs::create_dir_all(app.join("Contents/MacOS"))?;
        fs::write(app.join("Contents/MacOS/ssx3-launcher"), "new")?;
        let zip = src.path().join("launcher.zip");
        let status = Command::new("ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(&app)
            .arg(&zip)
            .status()?;
        assert!(status.success());
        let bytes = fs::read(zip)?;
        let tmp = tempfile::tempdir()?;
        let bundle = unpack(&bytes, tmp.path(), Path::new("/x/SSX3-Launcher.app"))?;
        assert_eq!(bundle.file_name(), app.file_name());
        let loose = tempfile::tempdir()?;
        let exe = unpack(&bytes, loose.path(), Path::new("/x/ssx3-launcher"))?;
        assert_eq!(fs::read_to_string(exe)?, "new");
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn unpacks_the_executable_from_the_linux_archive() -> Result<()> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        tar.append_data(&mut header, "ssx3-launcher", &b"new"[..])?;
        let bytes = tar.into_inner()?.finish()?;
        let tmp = tempfile::tempdir()?;
        let exe = unpack(&bytes, tmp.path(), Path::new("/x/ssx3-launcher"))?;
        assert_eq!(fs::read(&exe)?, b"new");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&exe)?.permissions().mode() & 0o777, 0o755);
        Ok(())
    }
}

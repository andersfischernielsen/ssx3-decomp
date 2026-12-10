use anyhow::{ensure, Context, Result};
use flate2::read::GzDecoder;
use serde::Deserialize;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const REPO: &str = "andersfischernielsen/ssx3-decomp";

fn get(url: &str, timeout: Duration) -> Result<ureq::Body> {
    Ok(ureq::get(url)
        .header("User-Agent", "ssx3-launcher")
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()?
        .into_body())
}

pub fn valid_tag(tag: &str) -> bool {
    tag.strip_prefix('v').is_some_and(|version| {
        version.split('.').count() == 3
            && version
                .split('.')
                .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    })
}

pub fn latest() -> Result<String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }

    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let release: Release = get(&url, Duration::from_secs(20))?.read_json()?;
    ensure!(
        valid_tag(&release.tag_name),
        "Unexpected release tag: {}",
        release.tag_name
    );
    Ok(release.tag_name)
}

pub fn download(tag: &str, dest: &Path) -> Result<PathBuf> {
    ensure!(valid_tag(tag), "Invalid release tag: {tag}");
    let url = format!("https://codeload.github.com/{REPO}/tar.gz/refs/tags/{tag}");
    unpack(get(&url, Duration::from_secs(300))?.into_reader(), dest)
}

fn unpack(reader: impl Read, dest: &Path) -> Result<PathBuf> {
    let mut archive = tar::Archive::new(GzDecoder::new(reader));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        // Git archives include a global PAX record with the commit ID.
        if kind.is_pax_global_extensions() {
            continue;
        }
        ensure!(
            kind.is_dir() || kind.is_file(),
            "Unexpected link or special file in source release"
        );
        ensure!(
            entry.unpack_in(dest)?,
            "Unexpected path outside source directory"
        );
    }
    let mut roots = fs::read_dir(dest)?;
    let root = roots.next().context("Empty source release")??.path();
    ensure!(
        roots.next().is_none() && root.join("Cargo.toml").is_file(),
        "Not an SSX 3 source release"
    );
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "downloads the public GitHub release; run explicitly"]
    fn published_source_archive_build_layout() -> Result<()> {
        let tag = latest()?;
        let staging = tempfile::tempdir()?;
        let repo = download(&tag, staging.path())?;
        assert!(repo.join(".cargo/config.toml").is_file());
        assert!(repo.join("crates/ssx3-tools/src/bundle.rs").is_file());
        assert!(!repo.join(".git").exists());
        println!("Verified source archive for {tag}");
        Ok(())
    }
}

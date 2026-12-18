use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const REPO: &str = "andersfischernielsen/ssx3-decomp";

/// The release asset holding this platform's launcher, as `release.yml` names it.
pub const LAUNCHER_ASSET: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64"))
{
    Some("SSX3-Launcher-macos-arm64.zip")
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some("SSX3-Launcher-macos-x64.zip")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("SSX3-Launcher-linux-x64.tar.gz")
} else if cfg!(all(windows, target_arch = "x86_64")) {
    Some("SSX3-Launcher-windows-x64.exe")
} else {
    None
};

fn get(url: &str, timeout: Duration) -> Result<ureq::Body> {
    Ok(ureq::get(url)
        .header("User-Agent", "ssx3-launcher")
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()?
        .into_body())
}

/// A release tag `vMAJOR.MINOR.PATCH`, ordered by its numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u64, u64, u64);

impl Version {
    pub fn parse(tag: &str) -> Option<Self> {
        let mut parts = tag.strip_prefix('v')?.split('.').map(|n| {
            (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
                .then(|| n.parse().ok())
                .flatten()
        });
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

pub fn valid_tag(tag: &str) -> bool {
    Version::parse(tag).is_some()
}

/// A launcher download of a release and the SHA-256 digest GitHub published for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub url: String,
    pub sha256: [u8; 32],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    /// This platform's launcher, when the release has one with a usable digest.
    pub launcher: Option<Asset>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

fn sha256_hex(text: &str) -> Option<[u8; 32]> {
    let hex = text.strip_prefix("sha256:")?.as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(hex.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn parse_release(api: ApiRelease, asset_name: Option<&str>) -> Result<Release> {
    let version = Version::parse(&api.tag_name)
        .with_context(|| format!("Unexpected release tag: {}", api.tag_name))?;
    let prefix = format!(
        "https://github.com/{REPO}/releases/download/{}/",
        api.tag_name
    );
    let launcher = asset_name.and_then(|name| {
        let asset = api.assets.iter().find(|a| a.name == name)?;
        (asset.browser_download_url == format!("{prefix}{name}")).then_some(())?;
        Some(Asset {
            url: asset.browser_download_url.clone(),
            sha256: sha256_hex(asset.digest.as_deref()?)?,
        })
    });
    Ok(Release {
        tag: api.tag_name,
        version,
        launcher,
    })
}

pub fn latest() -> Result<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let release: ApiRelease = get(&url, Duration::from_secs(20))?.read_json()?;
    parse_release(release, LAUNCHER_ASSET)
}

fn verified(bytes: Vec<u8>, sha256: &[u8; 32]) -> Result<Vec<u8>> {
    ensure!(
        Sha256::digest(&bytes)[..] == sha256[..],
        "Downloaded launcher does not match its published digest"
    );
    Ok(bytes)
}

/// Downloads a launcher asset and checks it against its digest.
pub fn fetch(asset: &Asset) -> Result<Vec<u8>> {
    let bytes = get(&asset.url, Duration::from_secs(300))?
        .with_config()
        .limit(256 * 1024 * 1024)
        .read_to_vec()?;
    verified(bytes, &asset.sha256)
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

    fn api(tag: &str, digest: Option<&str>) -> ApiRelease {
        let name = "SSX3-Launcher-linux-x64.tar.gz";
        ApiRelease {
            tag_name: tag.into(),
            assets: vec![ApiAsset {
                name: name.into(),
                browser_download_url: format!(
                    "https://github.com/{REPO}/releases/download/{tag}/{name}"
                ),
                digest: digest.map(Into::into),
            }],
        }
    }

    #[test]
    fn versions_parse_and_order_numerically() {
        assert_eq!(Version::parse("v0.1.164"), Some(Version(0, 1, 164)));
        assert!(Version::parse("v0.1.164").unwrap() > Version::parse("v0.1.99").unwrap());
        for bad in ["0.1.2", "v0.1", "v0.1.2.3", "v0..2", "v0.1.+2", "v0.1.2-rc"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn release_keeps_only_a_launcher_with_a_digest_from_this_repo() -> Result<()> {
        let digest = format!("sha256:{}", "ab".repeat(32));
        let linux = Some("SSX3-Launcher-linux-x64.tar.gz");
        let release = parse_release(api("v0.1.7", Some(&digest)), linux)?;
        assert_eq!(release.version, Version(0, 1, 7));
        assert_eq!(release.launcher.unwrap().sha256, [0xab; 32]);
        assert!(
            parse_release(api("v0.1.7", Some(&digest)), None)?
                .launcher
                .is_none()
        );
        assert!(
            parse_release(api("v0.1.7", None), linux)?
                .launcher
                .is_none()
        );
        assert!(
            parse_release(api("v0.1.7", Some("sha256:ab")), linux)?
                .launcher
                .is_none()
        );
        let mut moved = api("v0.1.7", Some(&digest));
        moved.assets[0].browser_download_url = "https://example.com/x".into();
        assert!(parse_release(moved, linux)?.launcher.is_none());
        assert!(parse_release(api("latest", Some(&digest)), linux).is_err());
        Ok(())
    }

    #[test]
    fn download_must_match_its_digest() {
        let sha256 = Sha256::digest(b"launcher").into();
        assert!(verified(b"launcher".to_vec(), &sha256).is_ok());
        assert!(verified(b"launchex".to_vec(), &sha256).is_err());
    }

    #[test]
    #[ignore = "downloads the public GitHub release; run explicitly"]
    fn published_source_archive_build_layout() -> Result<()> {
        let tag = latest()?.tag;
        let staging = tempfile::tempdir()?;
        let repo = download(&tag, staging.path())?;
        assert!(repo.join(".cargo/config.toml").is_file());
        assert!(repo.join("crates/ssx3-tools/src/bundle.rs").is_file());
        assert!(!repo.join(".git").exists());
        println!("Verified source archive for {tag}");
        Ok(())
    }
}

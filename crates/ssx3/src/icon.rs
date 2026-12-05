//! The window icon, made from the game's own SSX 3 logo (`ssx3_core::icon`).
//! Linux executables carry no icon of their own, so this is the icon there.

/// The icon as RGBA at `size` x `size`, from the disc (`None` without one).
pub fn from_disc(size: u32) -> Option<Vec<u8>> {
    let iso = ssx3_core::platform_paths::data_file_utf8(
        "SSX3_ISO",
        "SSX 3 (USA).iso",
        ssx3_engine::repo_root().join("SSX 3 (USA).iso"),
    );
    let mut disc = ssx3_core::iso::Disc::open(&iso).ok()?;
    ssx3_core::icon::from_disc(&mut disc, size)
}

#[cfg(test)]
mod tests {
    /// With the disc image present: an opaque square; written to
    /// `target/bundle/icon-preview/window128.png`.
    #[test]
    fn icon_from_disc() {
        let Some(rgba) = super::from_disc(128) else {
            eprintln!("no disc image: skipped");
            return;
        };
        assert_eq!(rgba.len(), 128 * 128 * 4);
        assert!(rgba.chunks(4).all(|p| p[3] == 255));
        assert_eq!(rgba[4 * (64 * 128 + 64) + 3], 255);
        let dir = ssx3_engine::repo_root().join("target/bundle/icon-preview");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join("window128.png"),
            ssx3_core::png::encode_rgba(128, 128, &rgba, 6),
        );
    }
}

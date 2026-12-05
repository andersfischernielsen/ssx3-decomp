//! The app icon in the formats of the platforms: Windows `.ico` and macOS
//! `.icns`, both holding PNG images.

use ssx3_core::icon::resize_rgba;
use ssx3_core::png::encode_rgba;

/// The sizes made, from the 1024 px icon.
pub const SIZES: [u32; 8] = [16, 32, 48, 64, 128, 256, 512, 1024];

/// (size, PNG) for each of [`SIZES`], from the icon at 1024 x 1024.
pub fn pngs(icon1024: &[u8]) -> Vec<(u32, Vec<u8>)> {
    SIZES
        .iter()
        .map(|&s| {
            let n = s as usize;
            let rgba = if s == 1024 {
                icon1024.to_vec()
            } else {
                resize_rgba(icon1024, 1024, 1024, n, n)
            };
            (s, encode_rgba(s, s, &rgba, 9))
        })
        .collect()
}

/// A Windows .ico holding PNG images (Vista+), sizes up to 256.
pub fn ico(pngs: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let items: Vec<_> = pngs.iter().filter(|(s, _)| *s <= 256).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(items.len() as u16).to_le_bytes());
    let mut off = 6 + 16 * items.len() as u32;
    for (s, data) in &items {
        // 256 is stored as 0.
        out.extend_from_slice(&[*s as u8, *s as u8, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&off.to_le_bytes());
        off += data.len() as u32;
    }
    for (_, data) in &items {
        out.extend_from_slice(data);
    }
    out
}

/// A macOS .icns with PNG payloads (`icp4` 16 ... `ic10` 1024).
pub fn icns(pngs: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (s, data) in pngs {
        let kind: &[u8; 4] = match s {
            16 => b"icp4",
            32 => b"icp5",
            64 => b"icp6",
            128 => b"ic07",
            256 => b"ic08",
            512 => b"ic09",
            1024 => b"ic10",
            _ => continue,
        };
        body.extend_from_slice(kind);
        body.extend_from_slice(&(8 + data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&(8 + body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers() {
        let p = vec![(16, vec![1, 2, 3]), (256, vec![4, 5]), (1024, vec![6])];
        let ico = ico(&p);
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!(ico.len(), 6 + 32 + 5);
        assert_eq!(ico[6 + 16], 0); // 256 wide
        let icns = icns(&p);
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
            icns.len()
        );
        assert_eq!(&icns[8..12], b"icp4");
    }
}

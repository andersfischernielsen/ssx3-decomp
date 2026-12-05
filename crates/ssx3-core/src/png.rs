//! A tiny PNG writer (8-bit RGBA, deflate by `miniz_oxide`): screenshots and
//! the app icons.

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, t) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    let mut c = 0xFFFF_FFFFu32;
    for b in data {
        c = table[((c ^ *b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut c = kind.to_vec();
    c.extend_from_slice(data);
    out.extend_from_slice(&c);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
}

/// Encode RGBA bytes (`width * height * 4`) as a PNG; `level` is the deflate
/// level, 0 (stored) to 10.
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8], level: u8) -> Vec<u8> {
    let row = width as usize * 4;
    assert_eq!(rgba.len(), row * height as usize);
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row.max(1)) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, level);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Encode RGBA8 pixels (`0xAABBGGRR` words) as a PNG (fast deflate: for
/// screenshots).
pub fn encode(width: u32, height: u32, rgba: &[u32]) -> Vec<u8> {
    let bytes: Vec<u8> = rgba.iter().flat_map(|p| p.to_le_bytes()).collect();
    encode_rgba(width, height, &bytes, 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip_through_inflate() {
        let px: Vec<u8> = (0..4 * 4 * 4).map(|i| i as u8).collect();
        let png = super::encode_rgba(4, 4, &px, 9);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IDAT starts after the 25 byte signature + IHDR chunk.
        let len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        assert_eq!(&png[37..41], b"IDAT");
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&png[41..41 + len]).unwrap();
        assert_eq!(raw.len(), 4 * 17);
        assert_eq!(&raw[1..17], &px[..16]);
    }
}

//! The app icon, made from the game'"'"'s own SSX 3 logo: the `ssxt` texture of
//! `DATA/UI/FE_1.SSH` on the disc (the title screen'"'"'s logo; the riders'"'"'
//! silhouettes below it on the same sheet are cut off), on a dark blue square.
//! The window sets it at run time; `ssx3-tools bundle` writes it into the
//! macOS app (`.icns`) and the Windows executable (`.ico`).
//!
//! Square on purpose: macOS masks app icons into its own rounded shape (a
//! full-bleed square is what it masks cleanly), Windows and Linux show
//! squares. The logo keeps clear of the corners macOS cuts off.

use crate::iso::Disc;

/// The disc file with the logo and the texture in it.
pub const SHEET: &str = "DATA/UI/FE_1.SSH";
const LOGO: &[u8; 4] = b"ssxt";
/// The logo'"'"'s width as a share of the icon'"'"'s.
const LOGO_WIDTH: f32 = 0.84;

/// The icon as RGBA at `size` x `size`, from the disc (`None` if the disc has
/// no such sheet).
pub fn from_disc(disc: &mut Disc, size: u32) -> Option<Vec<u8>> {
    let e = disc.find(SHEET)?;
    let mut sheet = disc.read_vec(e.sector, e.size.div_ceil(2048));
    sheet.truncate(e.size as usize);
    let (w, h, rgba) = ssh_entry(&sheet, LOGO)?;
    let (lw, lh, logo) = crop_logo(w, h, &rgba)?;
    Some(compose(size, lw, lh, &logo))
}

/// `rgba` (`sw` x `sh`) scaled to `tw` x `th` by area averaging
/// (alpha-weighted colour).
pub fn resize_rgba(rgba: &[u8], sw: usize, sh: usize, tw: usize, th: usize) -> Vec<u8> {
    let (fx, fy) = (sw as f32 / tw as f32, sh as f32 / th as f32);
    let mut out = Vec::with_capacity(tw * th * 4);
    for ty in 0..th {
        let (y0, y1) = (ty as f32 * fy, (ty + 1) as f32 * fy);
        for tx in 0..tw {
            let (x0, x1) = (tx as f32 * fx, (tx + 1) as f32 * fx);
            let (mut acc, mut area) = ([0.0f32; 4], 0.0f32);
            for y in y0 as usize..(y1.ceil() as usize).min(sh) {
                let wy = y1.min(y as f32 + 1.0) - y0.max(y as f32);
                for x in x0 as usize..(x1.ceil() as usize).min(sw) {
                    let wgt = wy * (x1.min(x as f32 + 1.0) - x0.max(x as f32));
                    let p = &rgba[4 * (y * sw + x)..4 * (y * sw + x) + 4];
                    let aw = p[3] as f32 * wgt;
                    for k in 0..3 {
                        acc[k] += p[k] as f32 * aw;
                    }
                    acc[3] += aw;
                    area += wgt;
                }
            }
            if acc[3] > 0.0 {
                out.extend((0..3).map(|k| (acc[k] / acc[3]).round() as u8));
                out.push((acc[3] / area).round() as u8);
            } else {
                out.extend([0; 4]);
            }
        }
    }
    out
}

/// (width, height, RGBA) of an 8-bit paletted SSH entry.
pub fn ssh_entry(d: &[u8], name: &[u8; 4]) -> Option<(usize, usize, Vec<u8>)> {
    let u32_at = |o: usize| {
        d.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    if d.get(..4)? != b"SHPS" {
        return None;
    }
    let count = u32_at(8)? as usize;
    let off = (0..count)
        .find(|i| d.get(16 + 8 * i..20 + 8 * i) == Some(name))
        .and_then(|i| u32_at(20 + 8 * i))? as usize;
    let next = (u32_at(off)? >> 8) as usize;
    let (w, h) = (
        u16::from_le_bytes([d[off + 4], d[off + 5]]) as usize,
        u16::from_le_bytes([d[off + 6], d[off + 7]]) as usize,
    );
    if d[off] != 0x02 || next == 0 || d.get(off + next)? != &0x21 {
        return None;
    }
    let px = d.get(off + 16..off + 16 + w * h)?;
    let pal = d.get(off + next + 16..off + next + 16 + 1024)?;
    // PS2 palettes swap entries 8-15 and 16-23 of each 32 (CSM1); alpha is
    // 0..0x80.
    let lut: Vec<[u8; 4]> = (0..256usize)
        .map(|k| {
            let k = (k & 0xe7) | ((k & 8) << 1) | ((k & 16) >> 1);
            let c = &pal[4 * k..4 * k + 4];
            [c[0], c[1], c[2], (c[3] as u32 * 2).min(255) as u8]
        })
        .collect();
    Some((w, h, px.iter().flat_map(|&i| lut[i as usize]).collect()))
}

/// The logo: the first block of rows with pixels (the silhouettes follow an
/// empty gap), cropped to its pixels.
pub fn crop_logo(w: usize, h: usize, rgba: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let lit = |x: usize, y: usize| rgba[4 * (y * w + x) + 3] > 16;
    let rows: Vec<bool> = (0..h).map(|y| (0..w).any(|x| lit(x, y))).collect();
    let top = rows.iter().position(|&r| r)?;
    let mut bottom = top;
    while bottom < h && rows[bottom..(bottom + 24).min(h)].iter().any(|&r| r) {
        bottom += 1;
    }
    let cols: Vec<bool> = (0..w).map(|x| (top..bottom).any(|y| lit(x, y))).collect();
    let left = cols.iter().position(|&c| c)?;
    let right = w - cols.iter().rev().position(|&c| c)?;
    let mut out = Vec::with_capacity((right - left) * (bottom - top) * 4);
    for y in top..bottom {
        out.extend_from_slice(&rgba[4 * (y * w + left)..4 * (y * w + right)]);
    }
    Some((right - left, bottom - top, out))
}

/// A square with a vertical blue gradient and the logo centred
/// (area-averaged, alpha-weighted).
pub fn compose(size: u32, lw: usize, lh: usize, logo: &[u8]) -> Vec<u8> {
    let s = size as f32;
    let scale = (s * LOGO_WIDTH / lw as f32).min(s * LOGO_WIDTH / lh as f32);
    let (tw, th) = (
        (lw as f32 * scale).round().max(1.0) as usize,
        (lh as f32 * scale).round().max(1.0) as usize,
    );
    let (ox, oy) = (
        ((s - tw as f32) / 2.0).round() as usize,
        ((s - th as f32) / 2.0).round() as usize,
    );
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        let t = y as f32 / (s - 1.0);
        let bg = [10.0 + 8.0 * t, 26.0 + 20.0 * t, 58.0 + 40.0 * t];
        for x in 0..n {
            let mut c = bg;
            if (ox..ox + tw).contains(&x) && (oy..oy + th).contains(&y) {
                let (lx, ly) = (x - ox, y - oy);
                let (x0, x1) = (lx as f32 / scale, (lx + 1) as f32 / scale);
                let (y0, y1) = (ly as f32 / scale, (ly + 1) as f32 / scale);
                let (mut acc, mut area) = ([0.0f32; 4], 0.0f32);
                for sy in y0 as usize..(y1.ceil() as usize).min(lh) {
                    let wy = y1.min(sy as f32 + 1.0) - y0.max(sy as f32);
                    for sx in x0 as usize..(x1.ceil() as usize).min(lw) {
                        let wgt = wy * (x1.min(sx as f32 + 1.0) - x0.max(sx as f32));
                        let p = &logo[4 * (sy * lw + sx)..4 * (sy * lw + sx) + 4];
                        let aw = p[3] as f32 * wgt;
                        for k in 0..3 {
                            acc[k] += p[k] as f32 * aw;
                        }
                        acc[3] += aw;
                        area += wgt;
                    }
                }
                if acc[3] > 0.0 {
                    let k = (acc[3] / area) / 255.0;
                    for i in 0..3 {
                        c[i] = acc[i] / acc[3] * k + c[i] * (1.0 - k);
                    }
                }
            }
            let o = 4 * (y * n + x);
            out[o..o + 4].copy_from_slice(&[
                c[0].round() as u8,
                c[1].round() as u8,
                c[2].round() as u8,
                255,
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_averages() {
        let src = [
            0, 0, 0, 255, 100, 100, 100, 255, //
            200, 200, 200, 255, 100, 100, 100, 255,
        ];
        assert_eq!(resize_rgba(&src, 2, 2, 1, 1), vec![100, 100, 100, 255]);
        assert_eq!(resize_rgba(&src, 2, 2, 2, 2), src.to_vec());
    }
}

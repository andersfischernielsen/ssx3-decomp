//! `SSX3_WAV`: a WAV capture of everything the game mixes. The file takes
//! the layout of the first block; later blocks in another layout are
//! converted to it. The header stays valid after every flush.

use crate::RATE;
use crate::layout::{SpeakerLayout, convert};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};

pub(crate) struct Wav {
    file: File,
    /// Set by the first block.
    layout: Option<SpeakerLayout>,
    bytes: u32,
    pending: Vec<u8>,
    converted: Vec<i16>,
}

impl Wav {
    pub(crate) fn create(path: &str) -> std::io::Result<Self> {
        let mut file = File::create(path)?;
        file.write_all(&header(SpeakerLayout::Stereo, 0))?;
        Ok(Self {
            file,
            layout: None,
            bytes: 0,
            pending: Vec::with_capacity(1 << 16),
            converted: Vec::new(),
        })
    }

    pub(crate) fn push(&mut self, layout: SpeakerLayout, s: &[i16]) {
        let file_layout = *self.layout.get_or_insert(layout);
        if self.bytes == 0 && self.pending.is_empty() && file_layout != SpeakerLayout::Stereo {
            // Nothing written yet: the placeholder header takes the layout.
            let _ = self.file.set_len(0);
            let _ = self.file.seek(SeekFrom::Start(0));
            let _ = self.file.write_all(&header(file_layout, 0));
        }
        let samples = if layout == file_layout {
            s
        } else {
            self.converted.clear();
            convert(layout, file_layout, s, &mut self.converted);
            &self.converted
        };
        for v in samples {
            self.pending.extend_from_slice(&v.to_le_bytes());
        }
        if self.pending.len() >= 1 << 16 {
            self.flush();
        }
    }

    pub(crate) fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let _ = self.file.seek(SeekFrom::End(0));
        let _ = self.file.write_all(&self.pending);
        self.bytes += self.pending.len() as u32;
        self.pending.clear();
        // Keep the header valid so the file is usable even if we never exit cleanly.
        let _ = self.file.seek(SeekFrom::Start(0));
        let _ = self
            .file
            .write_all(&header(self.layout.unwrap_or_default(), self.bytes));
    }
}

impl Drop for Wav {
    fn drop(&mut self) {
        self.flush();
    }
}

/// `KSDATAFORMAT_SUBTYPE_PCM`: 00000001-0000-0010-8000-00aa00389b71.
const SUBTYPE_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
];

/// The header of a 16-bit, 48 kHz file with `bytes` of samples: plain PCM
/// up to two channels, else `WAVE_FORMAT_EXTENSIBLE` with the layout's
/// speaker mask (quad 0x33, 5.1 0x3F).
pub(crate) fn header(layout: SpeakerLayout, bytes: u32) -> Vec<u8> {
    let channels = layout.channels() as u16;
    let extensible = channels > 2;
    let fmt_len: u32 = if extensible { 40 } else { 16 };
    let mut h = Vec::with_capacity(20 + fmt_len as usize + 8);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(20 + fmt_len + bytes).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&fmt_len.to_le_bytes());
    h.extend_from_slice(&(if extensible { 0xfffeu16 } else { 1 }).to_le_bytes());
    h.extend_from_slice(&channels.to_le_bytes());
    h.extend_from_slice(&RATE.to_le_bytes());
    h.extend_from_slice(&(RATE * 2 * u32::from(channels)).to_le_bytes());
    h.extend_from_slice(&(2 * channels).to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    if extensible {
        h.extend_from_slice(&22u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(&layout.channel_mask().to_le_bytes());
        h.extend_from_slice(&SUBTYPE_PCM);
    }
    h.extend_from_slice(b"data");
    h.extend_from_slice(&bytes.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_header_is_plain_pcm() {
        let mut want = Vec::new();
        want.extend_from_slice(b"RIFF");
        want.extend_from_slice(&(36u32 + 400).to_le_bytes());
        want.extend_from_slice(b"WAVEfmt ");
        want.extend_from_slice(&[16, 0, 0, 0, 1, 0, 2, 0]);
        want.extend_from_slice(&48_000u32.to_le_bytes());
        want.extend_from_slice(&192_000u32.to_le_bytes());
        want.extend_from_slice(&[4, 0, 16, 0]);
        want.extend_from_slice(b"data");
        want.extend_from_slice(&400u32.to_le_bytes());
        assert_eq!(header(SpeakerLayout::Stereo, 400), want);
    }

    #[test]
    fn quad_header_is_extensible_with_a_speaker_mask() {
        let h = header(SpeakerLayout::Quad, 800);
        assert_eq!(h.len(), 68);
        assert_eq!(&h[..4], b"RIFF");
        assert_eq!(h[4..8], (60u32 + 800).to_le_bytes());
        assert_eq!(&h[8..16], b"WAVEfmt ");
        assert_eq!(h[16..20], 40u32.to_le_bytes());
        // Tag, channels, rate, bytes per second, block align, bits.
        assert_eq!(h[20..24], [0xfe, 0xff, 4, 0]);
        assert_eq!(h[24..28], 48_000u32.to_le_bytes());
        assert_eq!(h[28..32], 384_000u32.to_le_bytes());
        assert_eq!(h[32..36], [8, 0, 16, 0]);
        // cbSize, valid bits, mask, subformat.
        assert_eq!(h[36..40], [22, 0, 16, 0]);
        assert_eq!(h[40..44], 0x33u32.to_le_bytes());
        assert_eq!(h[44..60], SUBTYPE_PCM);
        assert_eq!(&h[60..64], b"data");
        assert_eq!(h[64..68], 800u32.to_le_bytes());
    }

    #[test]
    fn surround51_header_masks_fl_fr_fc_lfe_bl_br() {
        let h = header(SpeakerLayout::Surround51, 1200);
        assert_eq!(h.len(), 68);
        assert_eq!(h[4..8], (60u32 + 1200).to_le_bytes());
        assert_eq!(h[16..20], 40u32.to_le_bytes());
        assert_eq!(h[20..24], [0xfe, 0xff, 6, 0]);
        assert_eq!(h[24..28], 48_000u32.to_le_bytes());
        assert_eq!(h[28..32], 576_000u32.to_le_bytes());
        assert_eq!(h[32..36], [12, 0, 16, 0]);
        assert_eq!(h[36..40], [22, 0, 16, 0]);
        assert_eq!(h[40..44], 0x3fu32.to_le_bytes());
        assert_eq!(h[44..60], SUBTYPE_PCM);
        assert_eq!(&h[60..64], b"data");
        assert_eq!(h[64..68], 1200u32.to_le_bytes());
        // Quad keeps its mask.
        assert_eq!(
            header(SpeakerLayout::Quad, 0)[40..44],
            0x33u32.to_le_bytes()
        );
    }

    #[test]
    fn capture_takes_the_first_layout_and_converts_the_rest() {
        let dir = std::env::temp_dir().join(format!("ssx3-audio-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |name: &str, push: &dyn Fn(&mut Wav)| {
            let path = dir.join(name);
            let mut w = Wav::create(path.to_str().unwrap()).unwrap();
            push(&mut w);
            drop(w);
            std::fs::read(&path).unwrap()
        };
        let quad = read("quad.wav", &|w| {
            w.push(SpeakerLayout::Quad, &[1, 2, 3, 4]);
            w.push(SpeakerLayout::Stereo, &[5, 6]);
        });
        assert_eq!(quad[..68], header(SpeakerLayout::Quad, 16));
        let samples: Vec<i16> = quad[68..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(samples, [1, 2, 3, 4, 5, 6, 0, 0]);
        let stereo = read("stereo.wav", &|w| {
            w.push(SpeakerLayout::Stereo, &[7, 8]);
            w.push(SpeakerLayout::Quad, &[1000, 0, 0, 1001]);
        });
        assert_eq!(stereo[..44], header(SpeakerLayout::Stereo, 8));
        assert_eq!(stereo[44..], [7, 0, 8, 0, 0xc3, 0x02, 0xc4, 0x02]);
        let s51 = read("s51.wav", &|w| {
            w.push(SpeakerLayout::Surround51, &[1, 2, 3, 4, 5, 6]);
            w.push(SpeakerLayout::Quad, &[7, 8, 9, 10]);
        });
        assert_eq!(s51[..68], header(SpeakerLayout::Surround51, 24));
        let samples: Vec<i16> = s51[68..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(samples, [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 9, 10]);
        // Nothing pushed: an empty stereo file, as before.
        assert_eq!(read("empty.wav", &|_| {}), header(SpeakerLayout::Stereo, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

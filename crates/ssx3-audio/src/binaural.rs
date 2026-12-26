//! The speaker menu's "Headphones": a 5.1 mix rendered binaurally to
//! stereo, every speaker but the LFE through the measured head-related
//! impulse responses of its ITU-R BS.775 position ([`crate::hrir`]).
//!
//! * The responses are scaled so a centre-only signal reaches each ear with
//!   the power the stereo downmix gives it (C/2 in each front), so switching
//!   between "5.1" played on stereo and "Headphones" keeps the loudness. The
//!   other speakers keep their measured level relative to the centre: the
//!   fronts reach the near ear about 1 dB above the downmix's 1/√2, the
//!   rears about 3 dB above it (the head's own gain at the side).
//! * The LFE reaches both ears without a response, at [`LFE_GAIN`]: the
//!   level of a centre-only signal in each ear, as if the LFE were a flat
//!   centre speaker. The downmix drops the LFE (speakers without a
//!   subwoofer); headphones play the game's low-frequency sends instead,
//!   without the +10 dB in-band gain a 5.1 system gives them, which would
//!   clip.
//! * Direct convolution in `f32`, the terms of each output sample summed in
//!   a fixed order (speaker by speaker in frame order, each response's taps
//!   in ascending order, then the LFE) with no fused multiply-add, so every
//!   platform computes the same bits; rounded half away from zero and
//!   clamped to i16.

use crate::hrir::{self, TAPS};

/// The frames rendered in one pass (the driver's tick).
const BLOCK: usize = 512;

/// Input samples kept from earlier calls per speaker.
const HISTORY: usize = TAPS - 1;

/// Channels in a 5.1 frame (FL FR C LFE RL RR).
const CHANNELS: usize = 6;

/// The LFE's channel in a 5.1 frame.
const LFE: usize = 3;

/// The LFE's gain into each ear: a centre-only signal's level there.
pub const LFE_GAIN: f32 = 0.5;

/// The speakers with a response: their channel in a 5.1 frame and their
/// (left ear, right ear) pair.
const SPEAKERS: [(usize, &hrir::Pair); 5] = [
    (0, &hrir::FL),
    (1, &hrir::FR),
    (2, &hrir::C),
    (4, &hrir::RL),
    (5, &hrir::RR),
];

/// The binaural renderer: the convolution state of each speaker across
/// calls. Allocates only in [`Binaural::new`].
pub struct Binaural {
    /// Per speaker of [`SPEAKERS`]: its last [`HISTORY`] samples, then the
    /// pass's samples (`input[s][HISTORY + n]` is frame `n` of the pass).
    input: Box<[[f32; HISTORY + BLOCK]; SPEAKERS.len()]>,
    /// The pass's ear sums before the LFE.
    left: Box<[f32; BLOCK]>,
    right: Box<[f32; BLOCK]>,
}

impl Default for Binaural {
    fn default() -> Self {
        Self::new()
    }
}

impl Binaural {
    /// A renderer with silence before the first frame.
    pub fn new() -> Self {
        Self {
            input: Box::new([[0.0; HISTORY + BLOCK]; SPEAKERS.len()]),
            left: Box::new([0.0; BLOCK]),
            right: Box::new([0.0; BLOCK]),
        }
    }

    /// Forget the frames rendered so far (silence before the next one).
    pub fn reset(&mut self) {
        for x in self.input.iter_mut() {
            x.fill(0.0);
        }
    }

    /// The interleaved 5.1 frames `surround51` (FL FR C LFE RL RR) rendered
    /// for headphones, appended to `out` as interleaved stereo frames. A
    /// trailing partial frame is ignored.
    pub fn render(&mut self, surround51: &[i16], out: &mut Vec<i16>) {
        let frames = surround51.len() / CHANNELS;
        out.reserve(frames * 2);
        for pass in surround51[..frames * CHANNELS].chunks(BLOCK * CHANNELS) {
            self.pass(pass, out);
        }
    }

    /// At most [`BLOCK`] frames.
    fn pass(&mut self, s: &[i16], out: &mut Vec<i16>) {
        let n = s.len() / CHANNELS;
        let left = &mut self.left[..n];
        let right = &mut self.right[..n];
        left.fill(0.0);
        right.fill(0.0);
        for ((channel, (hl, hr)), x) in SPEAKERS.iter().zip(self.input.iter_mut()) {
            for (v, f) in x[HISTORY..HISTORY + n]
                .iter_mut()
                .zip(s.chunks_exact(CHANNELS))
            {
                *v = f32::from(f[*channel]);
            }
            convolve(&x[..HISTORY + n], hl, hr, left, right);
            x.copy_within(n..n + HISTORY, 0);
        }
        for ((l, r), f) in left.iter().zip(right.iter()).zip(s.chunks_exact(CHANNELS)) {
            let lfe = f32::from(f[LFE]) * LFE_GAIN;
            out.push(sample(*l + lfe));
            out.push(sample(*r + lfe));
        }
    }
}

/// `left[n] += Σₖ hl[k]·x[HISTORY + n − k]` (and `right` with `hr`), `k`
/// ascending.
fn convolve(x: &[f32], hl: &[f32; TAPS], hr: &[f32; TAPS], left: &mut [f32], right: &mut [f32]) {
    let n = left.len();
    for (k, (&gl, &gr)) in hl.iter().zip(hr).enumerate() {
        let xs = &x[HISTORY - k..HISTORY - k + n];
        for ((l, r), &v) in left.iter_mut().zip(right.iter_mut()).zip(xs) {
            *l += gl * v;
            *r += gr * v;
        }
    }
}

/// Rounded half away from zero and clamped to i16.
fn sample(v: f32) -> i16 {
    v.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `frames` 5.1 frames with `f(frame, channel)`.
    fn signal(frames: usize, f: impl Fn(usize, usize) -> i16) -> Vec<i16> {
        (0..frames * CHANNELS)
            .map(|i| f(i / CHANNELS, i % CHANNELS))
            .collect()
    }

    /// A deterministic noise-like sample.
    fn noise(i: usize, c: usize) -> i16 {
        let h = (i as u32)
            .wrapping_mul(2_654_435_761)
            .wrapping_add((c as u32).wrapping_mul(40_503))
            .rotate_left(13)
            .wrapping_mul(2_246_822_519);
        (h >> 20) as i16 - 2048
    }

    fn render(s: &[i16]) -> Vec<i16> {
        let mut out = Vec::new();
        Binaural::new().render(s, &mut out);
        out
    }

    /// The (left, right) ear signals.
    fn ears(stereo: &[i16]) -> (Vec<i16>, Vec<i16>) {
        (
            stereo.iter().step_by(2).copied().collect(),
            stereo.iter().skip(1).step_by(2).copied().collect(),
        )
    }

    fn power(x: &[i16]) -> f64 {
        x.iter().map(|&v| f64::from(v).powi(2)).sum()
    }

    /// The first sample above a tenth of the peak.
    fn onset(x: &[i16]) -> usize {
        let peak = x.iter().map(|v| v.unsigned_abs()).max().unwrap();
        x.iter().position(|v| v.unsigned_abs() * 10 > peak).unwrap()
    }

    /// Noise on one channel only: its (left, right) ear signals.
    fn one_channel(channel: usize) -> (Vec<i16>, Vec<i16>) {
        let s = signal(2048, |i, c| if c == channel { noise(i, 0) } else { 0 });
        ears(&render(&s))
    }

    #[test]
    fn centre_reaches_both_ears_equally_at_the_downmix_level() {
        let (l, r) = one_channel(2);
        assert_eq!(l, r);
        // The downmix gives each front C/2: the same power, within 1 dB.
        let s = signal(2048, |i, _| noise(i, 0));
        let input: Vec<i16> = s.iter().step_by(CHANNELS).copied().collect();
        let ratio = power(&l) / (power(&input) / 4.0);
        assert!((0.79..1.26).contains(&ratio), "ratio {ratio}");
    }

    #[test]
    fn fronts_and_rears_are_louder_and_earlier_on_their_side() {
        for (near_left, far_left) in [(0, 1), (4, 5)] {
            let (l, r) = one_channel(near_left);
            assert!(power(&l) > 4.0 * power(&r), "channel {near_left}");
            let impulse = signal(
                512,
                |i, c| if i == 0 && c == near_left { 20_000 } else { 0 },
            );
            let (il, ir) = ears(&render(&impulse));
            assert!(onset(&il) < onset(&ir), "channel {near_left}");
            // The other side is the mirror image.
            let (ml, mr) = one_channel(far_left);
            assert_eq!((ml, mr), (r, l), "channel {far_left}");
        }
    }

    #[test]
    fn an_impulse_comes_out_as_the_scaled_response() {
        let a = 12_345i16;
        for (channel, (hl, hr)) in SPEAKERS {
            let s = signal(TAPS + 10, |i, c| if i == 0 && c == channel { a } else { 0 });
            let (l, r) = ears(&render(&s));
            for (ear, h) in [(&l, hl), (&r, hr)] {
                let want: Vec<i16> = h
                    .iter()
                    .map(|&g| sample(g * f32::from(a)))
                    .chain([0; 10])
                    .collect();
                assert_eq!(ear, &want, "channel {channel}");
            }
        }
        // The LFE reaches both ears at once, at its gain.
        let s = signal(4, |i, c| if i == 1 && c == LFE { 1000 } else { 0 });
        assert_eq!(render(&s), [0, 0, 500, 500, 0, 0, 0, 0]);
    }

    #[test]
    fn state_carries_across_calls() {
        let s = signal(3 * BLOCK + 77, noise);
        let whole = render(&s);
        let mut b = Binaural::new();
        let mut parts = Vec::new();
        // Split inside a pass and off the pass boundary.
        let cut = 300 * CHANNELS;
        b.render(&s[..cut], &mut parts);
        b.render(&s[cut..cut + 5 * CHANNELS], &mut parts);
        b.render(&s[cut + 5 * CHANNELS..], &mut parts);
        assert_eq!(parts, whole);
        // A trailing partial frame is ignored.
        let mut one = Vec::new();
        Binaural::new().render(&s[..CHANNELS + 3], &mut one);
        assert_eq!(one, whole[..2]);
        // A reset forgets the history.
        b.reset();
        let mut again = Vec::new();
        b.render(&s, &mut again);
        assert_eq!(again, whole);
    }

    #[test]
    fn silence_stays_silent() {
        let out = render(&vec![0; 1000 * CHANNELS]);
        assert_eq!(out, vec![0; 2000]);
        // ...also after sound, once the responses have died away.
        let mut b = Binaural::new();
        let mut out = Vec::new();
        b.render(&signal(600, noise), &mut out);
        out.clear();
        b.render(&vec![0; 1000 * CHANNELS], &mut out);
        assert!(out[2 * TAPS..].iter().all(|&v| v == 0));
    }

    #[test]
    fn full_scale_clamps() {
        let s = signal(2048, |i, _| if i % 2 == 0 { i16::MAX } else { i16::MIN });
        let out = render(&s);
        assert!(out.contains(&i16::MAX) && out.contains(&i16::MIN));
        assert_eq!(sample(1e9), i16::MAX);
        assert_eq!(sample(-1e9), i16::MIN);
        assert_eq!(sample(2.5), 3);
        assert_eq!(sample(-2.5), -3);
        assert_eq!(sample(f32::NAN), 0);
    }
}

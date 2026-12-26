//! Speaker layouts, the conversions between them and the routing of a
//! layout onto a device's speakers.
//!
//! One rule places every layout on every set of speakers ([`route`]), and a
//! conversion between layouts is that rule on the target layout's own
//! speakers ([`convert`]), in Q15 integer arithmetic (the same bits on every
//! platform). The downmix normalisation is ITU-R BS.775's coefficients
//! (front 1, centre 1/√2, surround 1/√2) scaled by 1/√2 wherever the
//! surrounds fold into the fronts, which keeps the equal-power quad fold:
//!
//! * no centre speaker: the centre at 1/√2 in both fronts (phantom centre);
//! * no rear speakers: L = (FL + RL)/√2 + C/2, R = (FR + RR)/√2 + C/2 (with
//!   no centre in the source, the quad fold (FL + RL)/√2);
//! * no LFE speaker: the LFE is dropped;
//! * one speaker (mono): the average of that stereo downmix.
//!
//! Every output sample is rounded half away from zero and clamped to i16.

/// The speakers one frame carries, interleaved in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeakerLayout {
    Mono,
    #[default]
    Stereo,
    /// Front left, front right, rear left, rear right (the rears at ±135°).
    Quad,
    /// Front left, front right, centre, LFE, rear left, rear right: the
    /// WAVE/SMPTE order (the rears are the back pair, ±110° to ±135°).
    Surround51,
}

impl SpeakerLayout {
    pub const ALL: [Self; 4] = [Self::Mono, Self::Stereo, Self::Quad, Self::Surround51];

    pub const fn channels(self) -> usize {
        self.speakers().len()
    }

    /// The speaker of each channel, in frame order. Mono is one centre
    /// speaker.
    pub const fn speakers(self) -> &'static [Speaker] {
        use Speaker::*;
        match self {
            Self::Mono => &[FrontCenter],
            Self::Stereo => &[FrontLeft, FrontRight],
            Self::Quad => &[FrontLeft, FrontRight, BackLeft, BackRight],
            Self::Surround51 => &[FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight],
        }
    }

    /// The WAVE channel mask (`SPEAKER_*` bits) of the layout.
    pub const fn channel_mask(self) -> u32 {
        match self {
            Self::Mono => 0x4,
            Self::Stereo => 0x3,
            Self::Quad => 0x33,
            Self::Surround51 => 0x3f,
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// The most channels a [`SpeakerLayout`] carries.
pub const MAX_CHANNELS: usize = 6;

/// One frame in any layout: its first [`SpeakerLayout::channels`] samples.
pub type Frame = [i16; MAX_CHANNELS];

/// Q15 gains: 1, 1/√2 (rounded) and 1/2.
const UNITY: u16 = 32_768;
const INV_SQRT2: u16 = 23_170;
const HALF: u16 = 16_384;

/// Σ v·g / 2¹⁵ over `terms` (sample, Q15 gain), rounded half away from
/// zero and clamped to i16.
fn mix_q15(terms: impl Iterator<Item = (i16, u16)>) -> i16 {
    let s: i64 = terms.map(|(v, g)| i64::from(v) * i64::from(g)).sum();
    let m = ((s.unsigned_abs() + (1 << 14)) >> 15) as i64;
    let v = if s < 0 { -m } else { m };
    v.clamp(i16::MIN.into(), i16::MAX.into()) as i16
}

/// `(a + b) / √2`, rounded half away from zero and clamped to i16.
pub fn fold_pair(a: i16, b: i16) -> i16 {
    mix_q15([(a, INV_SQRT2), (b, INV_SQRT2)].into_iter())
}

/// The equal-power fold of a quad frame: L = (FL + RL)/√2, R = (FR + RR)/√2.
pub fn fold_quad_to_stereo(f: [i16; 4]) -> [i16; 2] {
    [fold_pair(f[0], f[2]), fold_pair(f[1], f[3])]
}

/// One frame of `from` in `to` ([`route`] on `to`'s speakers; see the
/// module docs for the gains).
pub fn convert_frame(from: SpeakerLayout, to: SpeakerLayout, f: &[i16]) -> Frame {
    let mut out = [0; MAX_CHANNELS];
    if from == to {
        out[..f.len()].copy_from_slice(f);
        return out;
    }
    let mut feeds = [Feed::SILENT; MAX_CHANNELS];
    let feeds = &mut feeds[..to.channels()];
    route_into(from, to.speakers(), feeds);
    for (o, feed) in out.iter_mut().zip(feeds.iter()) {
        *o = feed.mix(f);
    }
    out
}

/// Interleaved frames of `from` appended to `out` in `to`.
pub fn convert(from: SpeakerLayout, to: SpeakerLayout, s: &[i16], out: &mut Vec<i16>) {
    if from == to {
        out.extend_from_slice(s);
        return;
    }
    let mut feeds = [Feed::SILENT; MAX_CHANNELS];
    let feeds = &mut feeds[..to.channels()];
    route_into(from, to.speakers(), feeds);
    out.reserve(s.len() / from.channels() * to.channels());
    for f in s.chunks_exact(from.channels()) {
        out.extend(feeds.iter().map(|feed| feed.mix(f)));
    }
}

/// One output channel of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    FrontLeft,
    FrontRight,
    FrontCenter,
    /// Low-frequency effects (the subwoofer).
    Lfe,
    BackLeft,
    BackRight,
    SideLeft,
    SideRight,
    /// Anything else (height, wide, unlabelled, ...): never fed.
    Other,
}

impl Speaker {
    pub const fn short(self) -> &'static str {
        match self {
            Self::FrontLeft => "FL",
            Self::FrontRight => "FR",
            Self::FrontCenter => "FC",
            Self::Lfe => "LFE",
            Self::BackLeft => "BL",
            Self::BackRight => "BR",
            Self::SideLeft => "SL",
            Self::SideRight => "SR",
            Self::Other => "-",
        }
    }
}

/// The most source channels one device channel mixes: a single speaker
/// playing 5.1 (FL FR C RL RR).
pub const MAX_TERMS: usize = 5;

/// What one device channel plays: a sum of source channels, each with a
/// Q15 gain (32768 = 1). A fixed array, so the audio callback never
/// allocates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Feed {
    terms: [(u8, u16); MAX_TERMS],
    len: u8,
}

impl Feed {
    pub const SILENT: Self = Self {
        terms: [(0, 0); MAX_TERMS],
        len: 0,
    };

    /// Source channel `c` at unity gain.
    pub fn channel(c: usize) -> Self {
        Self::SILENT.with(c, UNITY)
    }

    /// This feed plus source channel `c` at `gain` (Q15), added to `c`'s
    /// gain where the feed has it already.
    #[must_use]
    pub fn with(mut self, c: usize, gain: u16) -> Self {
        let c = c as u8;
        let n = usize::from(self.len);
        match self.terms[..n].iter_mut().find(|t| t.0 == c) {
            Some(t) => t.1 += gain,
            None => {
                self.terms[n] = (c, gain);
                self.len += 1;
            }
        }
        self
    }

    /// (source channel, Q15 gain) of each term.
    pub fn terms(&self) -> &[(u8, u16)] {
        &self.terms[..usize::from(self.len)]
    }

    pub fn is_silent(&self) -> bool {
        self.len == 0
    }

    /// The device sample for the integer source frame `f` (its channels
    /// only): rounded half away from zero, clamped.
    pub fn mix(&self, f: &[i16]) -> i16 {
        mix_q15(self.terms().iter().map(|&(c, g)| (f[usize::from(c)], g)))
    }

    /// The device sample for the floating-point source frame `f`.
    pub fn sample(&self, f: &[f32]) -> f32 {
        self.terms()
            .iter()
            .map(|&(c, g)| f[usize::from(c)] * (f32::from(g) / 32768.0))
            .sum()
    }
}

/// Where a layout's channels are in its frame.
struct Channels {
    fl: usize,
    fr: usize,
    centre: Option<usize>,
    lfe: Option<usize>,
    rears: Option<(usize, usize)>,
}

const fn channels_of(layout: SpeakerLayout) -> Channels {
    let (fl, fr, centre, lfe, rears) = match layout {
        SpeakerLayout::Mono => (0, 0, None, None, None),
        SpeakerLayout::Stereo => (0, 1, None, None, None),
        SpeakerLayout::Quad => (0, 1, None, None, Some((2, 3))),
        SpeakerLayout::Surround51 => (0, 1, Some(2), Some(3), Some((4, 5))),
    };
    Channels {
        fl,
        fr,
        centre,
        lfe,
        rears,
    }
}

/// The device's front pair: front left and right, its centre in a phantom
/// centre where `centre` (the device has a centre speaker) is false, the
/// rears folded in where `rears` (it has a rear pair) is false.
fn front_feeds(source: SpeakerLayout, centre: bool, rears: bool) -> [Feed; 2] {
    let s = channels_of(source);
    let fold = s.rears.is_some() && !rears;
    let (front, phantom) = if fold {
        (INV_SQRT2, HALF)
    } else {
        (UNITY, INV_SQRT2)
    };
    let side = |f: usize, rear: Option<usize>| {
        let mut feed = Feed::SILENT.with(f, front);
        if let (Some(c), false) = (s.centre, centre) {
            feed = feed.with(c, phantom);
        }
        if let (Some(r), true) = (rear, fold) {
            feed = feed.with(r, INV_SQRT2);
        }
        feed
    };
    [
        side(s.fl, s.rears.map(|r| r.0)),
        side(s.fr, s.rears.map(|r| r.1)),
    ]
}

/// One speaker: the average of the stereo downmix.
fn mono_feed(source: SpeakerLayout) -> Feed {
    let [l, r] = front_feeds(source, false, false);
    l.terms()
        .iter()
        .chain(r.terms())
        .fold(Feed::SILENT, |f, &(c, g)| f.with(usize::from(c), g / 2))
}

/// Per device channel, what it plays of a `source` frame, into `out`
/// (`device.len()` feeds). The front pair gets front left and right (the
/// first two channels when the device names no front pair); the centre
/// goes to the centre speaker, else into both fronts at 1/√2; the LFE to
/// the LFE speaker, else nowhere; the rears to the back pair, else the
/// side pair, else they fold into the fronts. A single speaker gets the
/// average of the stereo downmix. The rest stays silent.
pub fn route_into(source: SpeakerLayout, device: &[Speaker], out: &mut [Feed]) {
    out.fill(Feed::SILENT);
    match device.len() {
        0 => {}
        1 => out[0] = mono_feed(source),
        _ => {
            let at = |s| device.iter().position(|&d| d == s);
            let (l, r) = at(Speaker::FrontLeft)
                .zip(at(Speaker::FrontRight))
                .unwrap_or((0, 1));
            let free = |i: &usize| *i != l && *i != r;
            let centre = at(Speaker::FrontCenter).filter(free);
            let lfe = at(Speaker::Lfe).filter(free);
            let rears = at(Speaker::BackLeft)
                .zip(at(Speaker::BackRight))
                .or_else(|| at(Speaker::SideLeft).zip(at(Speaker::SideRight)))
                .filter(|(a, b)| free(a) && free(b));
            [out[l], out[r]] = front_feeds(source, centre.is_some(), rears.is_some());
            let s = channels_of(source);
            if let (Some(c), Some(d)) = (s.centre, centre) {
                out[d] = Feed::channel(c);
            }
            if let (Some(c), Some(d)) = (s.lfe, lfe) {
                out[d] = Feed::channel(c);
            }
            if let (Some((rl, rr)), Some((bl, br))) = (s.rears, rears) {
                out[bl] = Feed::channel(rl);
                out[br] = Feed::channel(rr);
            }
        }
    }
}

/// [`route_into`] as a new vector.
pub fn route(source: SpeakerLayout, device: &[Speaker]) -> Vec<Feed> {
    let mut feeds = vec![Feed::SILENT; device.len()];
    route_into(source, device, &mut feeds);
    feeds
}

/// [`route`] for every layout, indexed by [`routes_for`].
pub type Routes = [Vec<Feed>; SpeakerLayout::ALL.len()];

pub fn routes(device: &[Speaker]) -> Routes {
    SpeakerLayout::ALL.map(|l| route(l, device))
}

pub fn routes_for(routes: &Routes, layout: SpeakerLayout) -> &[Feed] {
    &routes[layout.index()]
}

#[cfg(test)]
mod tests {
    use super::Speaker::*;
    use super::*;

    #[test]
    fn fold_is_equal_power_rounded_and_clamped() {
        assert_eq!(fold_quad_to_stereo([0; 4]), [0, 0]);
        // 1000/√2 = 707.1; 1001/√2 = 707.8.
        assert_eq!(fold_quad_to_stereo([1000, 1001, 0, 0]), [707, 708]);
        assert_eq!(fold_quad_to_stereo([500, 0, 500, 1001]), [707, 708]);
        // 8192 * 23170 / 32768 = 5792.5 exactly: half away from zero.
        assert_eq!(fold_pair(8192, 0), 5793);
        assert_eq!(fold_pair(-8192, 0), -5793);
        // Full scale on both: 65534/√2 = 46340 clamps.
        assert_eq!(
            fold_quad_to_stereo([32767, -32768, 32767, -32768]),
            [32767, -32768]
        );
        assert_eq!(fold_pair(23170, 23170), 32767);
    }

    #[test]
    fn fold_is_symmetric() {
        for a in (-23_000i16..23_000).step_by(97) {
            for b in [-1000i16, -1, 0, 1, 77, 999] {
                assert_eq!(fold_pair(a, b), fold_pair(b, a));
                assert_eq!(fold_pair(-a, -b), -fold_pair(a, b));
            }
        }
        let f = [100, -200, 300, -400];
        let [l, r] = fold_quad_to_stereo(f);
        assert_eq!(fold_quad_to_stereo([f[1], f[0], f[3], f[2]]), [r, l]);
    }

    #[test]
    fn conversions_between_layouts() {
        use SpeakerLayout::*;
        let mut out = Vec::new();
        convert(Quad, Stereo, &[1000, 0, 0, 1001, 4, 4, 4, 4], &mut out);
        assert_eq!(out, [707, 708, 6, 6]);
        out.clear();
        convert(Stereo, Quad, &[1, 2, 3, 4], &mut out);
        assert_eq!(out, [1, 2, 0, 0, 3, 4, 0, 0]);
        out.clear();
        convert(Mono, Stereo, &[5, -6], &mut out);
        assert_eq!(out, [5, 5, -6, -6]);
        out.clear();
        // Mono: the average of the stereo downmix, (FL+FR+RL+RR)/(2√2):
        // 10 * 0.35355 = 3.54; -3 * 0.35355 = -1.06.
        convert(Quad, Mono, &[1, 2, 3, 4, -1, -2, 0, 0], &mut out);
        assert_eq!(out, [4, -1]);
        out.clear();
        // (L + R)/2, half away from zero.
        convert(Stereo, Mono, &[3, 4, -3, -4, 6, 8], &mut out);
        assert_eq!(out, [4, -4, 7]);
        out.clear();
        convert(Quad, Quad, &[1, 2, 3, 4], &mut out);
        assert_eq!(out, [1, 2, 3, 4]);
    }

    #[test]
    fn surround51_folds_to_quad_stereo_and_mono() {
        use SpeakerLayout::*;
        let mut out = Vec::new();
        // Quad: the centre at 1/√2 into both fronts, LFE dropped.
        // 1000 + 707.1 = 1707.1; -1000 + 707.1 = -292.9.
        convert(
            Surround51,
            Quad,
            &[1000, -1000, 1000, 5000, 7, -7],
            &mut out,
        );
        assert_eq!(out, [1707, -293, 7, -7]);
        out.clear();
        // Stereo: L = (FL + RL)/√2 + C/2 = 707.1 + 500 + 707.1 = 1914.2.
        convert(
            Surround51,
            Stereo,
            &[1000, 0, 1000, 32767, 1000, 0, 0, 0, 0, 32767, 0, 0],
            &mut out,
        );
        assert_eq!(out, [1914, 500, 0, 0]);
        out.clear();
        // Mono: (L + R)/2 = (FL + FR + RL + RR)/(2√2) + C/2.
        convert(
            Surround51,
            Mono,
            &[1000, 1000, 0, 0, 0, 0, 0, 0, 1000, 0, 0, 0],
            &mut out,
        );
        assert_eq!(out, [707, 500]);
        out.clear();
        // Clamped at full scale, symmetric around zero.
        let full = [32767, 32767, 32767, 0, 32767, 32767];
        let neg = full.map(|v: i16| -v);
        assert_eq!(
            convert_frame(Surround51, Stereo, &full)[..2],
            [32767, 32767]
        );
        assert_eq!(convert_frame(Surround51, Quad, &full)[..4], [32767; 4]);
        assert_eq!(convert_frame(Surround51, Mono, &full)[0], 32767);
        assert_eq!(convert_frame(Surround51, Mono, &neg)[0], -32768);
        for f in [[123, -456, 789, 1, -1011, 1213], [-5, 3, 1, 9, 0, -2]] {
            for to in [Mono, Stereo, Quad] {
                let a = convert_frame(Surround51, to, &f);
                let b = convert_frame(Surround51, to, &f.map(|v: i16| -v));
                assert_eq!(a.map(|v| -v), b, "{to:?}");
            }
        }
    }

    #[test]
    fn surround51_without_centre_folds_as_quad() {
        use SpeakerLayout::*;
        for fl in (-30_000i16..30_000).step_by(1499) {
            for (fr, rl, rr) in [(0, 0, 0), (-1, 1000, -32768), (fl, -fl, 77)] {
                let s = convert_frame(Surround51, Stereo, &[fl, fr, 0, 12345, rl, rr]);
                assert_eq!(s[..2], fold_quad_to_stereo([fl, fr, rl, rr]));
                let q = convert_frame(Surround51, Quad, &[fl, fr, 0, -9, rl, rr]);
                assert_eq!(q[..4], [fl, fr, rl, rr]);
            }
        }
    }

    #[test]
    fn layouts_play_on_the_matching_speakers_of_51() {
        use SpeakerLayout::*;
        let mut out = Vec::new();
        convert(Mono, Surround51, &[5], &mut out);
        convert(Stereo, Surround51, &[1, 2], &mut out);
        convert(Quad, Surround51, &[1, 2, 3, 4], &mut out);
        convert(Surround51, Surround51, &[1, 2, 3, 4, 5, 6], &mut out);
        assert_eq!(
            out,
            [
                5, 5, 0, 0, 0, 0, //
                1, 2, 0, 0, 0, 0, //
                1, 2, 0, 0, 3, 4, //
                1, 2, 3, 4, 5, 6,
            ]
        );
        assert_eq!(Surround51.channels(), 6);
        assert_eq!(
            SpeakerLayout::ALL.map(SpeakerLayout::channels),
            [1, 2, 4, 6]
        );
    }

    /// Device orders of each host.
    const WASAPI_51: [Speaker; 6] = [FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight];
    const WASAPI_51_SIDE: [Speaker; 6] =
        [FrontLeft, FrontRight, FrontCenter, Lfe, SideLeft, SideRight];
    const ALSA_51: [Speaker; 6] = [FrontLeft, FrontRight, BackLeft, BackRight, FrontCenter, Lfe];
    /// CoreAudio over HDMI (CEA-861): LFE in slot 2.
    const CEA_51: [Speaker; 6] = [FrontLeft, FrontRight, Lfe, FrontCenter, BackLeft, BackRight];
    /// CoreAudio's MPEG 5.1 D: C L R Ls Rs LFE.
    const MPEG_51_D: [Speaker; 6] = [FrontCenter, FrontLeft, FrontRight, BackLeft, BackRight, Lfe];
    const WASAPI_71: [Speaker; 8] = [
        FrontLeft,
        FrontRight,
        FrontCenter,
        Lfe,
        BackLeft,
        BackRight,
        SideLeft,
        SideRight,
    ];
    const QUAD: [Speaker; 4] = [FrontLeft, FrontRight, BackLeft, BackRight];
    const STEREO: [Speaker; 2] = [FrontLeft, FrontRight];

    const SILENT: Feed = Feed::SILENT;

    fn ch(c: usize) -> Feed {
        Feed::channel(c)
    }

    fn mix(terms: &[(usize, u16)]) -> Feed {
        terms.iter().fold(Feed::SILENT, |f, &(c, g)| f.with(c, g))
    }

    /// (a + b)/√2.
    fn fold(a: usize, b: usize) -> Feed {
        mix(&[(a, INV_SQRT2), (b, INV_SQRT2)])
    }

    #[test]
    fn surround_devices_get_the_game_only_on_front_left_and_right() {
        let at = |d: &[Speaker]| route(SpeakerLayout::Stereo, d);
        assert_eq!(at(&[FrontCenter]), [mix(&[(0, HALF), (1, HALF)])]);
        assert_eq!(at(&STEREO), [ch(0), ch(1)]);
        assert_eq!(at(&QUAD), [ch(0), ch(1), SILENT, SILENT]);
        assert_eq!(
            at(&WASAPI_51),
            [ch(0), ch(1), SILENT, SILENT, SILENT, SILENT]
        );
        assert_eq!(at(&CEA_51), [ch(0), ch(1), SILENT, SILENT, SILENT, SILENT]);
        assert_eq!(
            at(&WASAPI_71),
            [ch(0), ch(1), SILENT, SILENT, SILENT, SILENT, SILENT, SILENT]
        );
        // Unlabelled channels: the first two are the front pair.
        assert_eq!(at(&[Other, Other, Other]), [ch(0), ch(1), SILENT]);
        assert_eq!(at(&[]), []);
        // Mono plays on both fronts, and as itself on one speaker.
        assert_eq!(
            route(SpeakerLayout::Mono, &QUAD),
            [ch(0), ch(0), SILENT, SILENT]
        );
        assert_eq!(route(SpeakerLayout::Mono, &[FrontCenter]), [ch(0)]);
        // The samples.
        let avg = at(&[FrontCenter])[0];
        assert_eq!(avg.sample(&[0.25, -0.5]), -0.125);
        assert_eq!(avg.mix(&[3, 4]), 4);
        assert_eq!(ch(1).sample(&[0.25, -0.5]), -0.5);
        assert_eq!(ch(1).mix(&[3, -32768]), -32768);
        assert!(SILENT.is_silent() && SILENT.sample(&[1.0]) == 0.0 && SILENT.mix(&[1]) == 0);
    }

    #[test]
    fn quad_reaches_the_back_pair_then_the_sides_then_folds() {
        let at = |d: &[Speaker]| route(SpeakerLayout::Quad, d);
        let q = INV_SQRT2 / 2;
        assert_eq!(at(&[FrontCenter]), [mix(&[(0, q), (2, q), (1, q), (3, q)])]);
        assert_eq!(at(&STEREO), [fold(0, 2), fold(1, 3)]);
        assert_eq!(at(&QUAD), [ch(0), ch(1), ch(2), ch(3)]);
        assert_eq!(at(&WASAPI_51), [ch(0), ch(1), SILENT, SILENT, ch(2), ch(3)]);
        assert_eq!(
            at(&WASAPI_51_SIDE),
            [ch(0), ch(1), SILENT, SILENT, ch(2), ch(3)]
        );
        assert_eq!(at(&ALSA_51), [ch(0), ch(1), ch(2), ch(3), SILENT, SILENT]);
        assert_eq!(at(&CEA_51), [ch(0), ch(1), SILENT, SILENT, ch(2), ch(3)]);
        // 7.1: the back pair, not the sides.
        assert_eq!(
            at(&WASAPI_71),
            [ch(0), ch(1), SILENT, SILENT, ch(2), ch(3), SILENT, SILENT]
        );
        // 3.1: no rear pair, never centre or LFE.
        assert_eq!(
            at(&[FrontLeft, FrontRight, FrontCenter, Lfe]),
            [fold(0, 2), fold(1, 3), SILENT, SILENT]
        );
        // A front pair out of place (CoreAudio's C L R Ls Rs LFE).
        assert_eq!(at(&MPEG_51_D), [SILENT, ch(0), ch(1), ch(2), ch(3), SILENT]);
        // The device's fold is the conversion's.
        let f = [0.5, 0.25, 0.5, -0.25];
        assert!((fold(0, 2).sample(&f) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert_eq!(fold(1, 3).sample(&f), 0.0);
        assert_eq!(fold(0, 2).mix(&[1000, 0, 0, 1001]), 707);
    }

    #[test]
    fn surround51_reaches_centre_lfe_and_rears_where_the_device_has_them() {
        let at = |d: &[Speaker]| route(SpeakerLayout::Surround51, d);
        let all = [ch(0), ch(1), ch(2), ch(3), ch(4), ch(5)];
        assert_eq!(at(&WASAPI_51), all);
        // Rears on the side pair.
        assert_eq!(at(&WASAPI_51_SIDE), all);
        assert_eq!(at(&ALSA_51), [ch(0), ch(1), ch(4), ch(5), ch(2), ch(3)]);
        assert_eq!(at(&CEA_51), [ch(0), ch(1), ch(3), ch(2), ch(4), ch(5)]);
        assert_eq!(at(&MPEG_51_D), [ch(2), ch(0), ch(1), ch(4), ch(5), ch(3)]);
        // 7.1: the back pair, not the sides.
        assert_eq!(
            at(&WASAPI_71),
            [ch(0), ch(1), ch(2), ch(3), ch(4), ch(5), SILENT, SILENT]
        );
        // No centre: a phantom centre in both fronts; no LFE: dropped.
        let phantom = |f| mix(&[(f, UNITY), (2, INV_SQRT2)]);
        assert_eq!(at(&QUAD), [phantom(0), phantom(1), ch(4), ch(5)]);
        assert_eq!(
            at(&[FrontLeft, FrontRight, Lfe, BackLeft, BackRight]),
            [phantom(0), phantom(1), ch(3), ch(4), ch(5)]
        );
        // A centre and no LFE (5.0).
        assert_eq!(
            at(&[FrontLeft, FrontRight, FrontCenter, SideLeft, SideRight]),
            [ch(0), ch(1), ch(2), ch(4), ch(5)]
        );
        // No rears: they fold into the fronts, the centre to its speaker (3.1)...
        assert_eq!(
            at(&[FrontLeft, FrontRight, FrontCenter, Lfe]),
            [fold(0, 4), fold(1, 5), ch(2), ch(3)]
        );
        // ...or at 1/2 into the fronts too (stereo, 2.1, unlabelled).
        let down = |f, r| mix(&[(f, INV_SQRT2), (2, HALF), (r, INV_SQRT2)]);
        assert_eq!(at(&STEREO), [down(0, 4), down(1, 5)]);
        assert_eq!(
            at(&[FrontLeft, FrontRight, Lfe]),
            [down(0, 4), down(1, 5), ch(3)]
        );
        assert_eq!(at(&[Other, Other, Other]), [down(0, 4), down(1, 5), SILENT]);
        // Centre and LFE never take a front channel's place.
        assert_eq!(at(&[FrontCenter, Lfe]), [down(0, 4), down(1, 5)]);
        // One speaker: the average of the stereo downmix.
        let e = INV_SQRT2 / 2;
        assert_eq!(
            at(&[FrontCenter]),
            [mix(&[(0, e), (2, HALF), (4, e), (1, e), (5, e)])]
        );
    }

    #[test]
    fn routes_on_a_layouts_own_speakers_are_its_conversion() {
        use SpeakerLayout::*;
        let f = [1234, -4321, 999, 32767, -32768, 17];
        for from in SpeakerLayout::ALL {
            let src = &f[..from.channels()];
            for to in SpeakerLayout::ALL {
                let feeds = route(from, to.speakers());
                let mixed: Vec<i16> = feeds.iter().map(|d| d.mix(src)).collect();
                assert_eq!(mixed, convert_frame(from, to, src)[..to.channels()]);
            }
        }
        let r = routes(&WASAPI_51);
        assert_eq!(routes_for(&r, Surround51), route(Surround51, &WASAPI_51));
        assert_eq!(routes_for(&r, Mono), route(Mono, &WASAPI_51));
    }
}

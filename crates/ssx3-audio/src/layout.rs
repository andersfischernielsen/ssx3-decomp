//! Speaker layouts, the conversions between them and the routing of a
//! layout onto a device's speakers.

use std::f32::consts::FRAC_1_SQRT_2;

/// The speakers one frame carries, interleaved in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeakerLayout {
    Mono,
    #[default]
    Stereo,
    /// Front left, front right, rear left, rear right (the rears at ±135°).
    Quad,
}

impl SpeakerLayout {
    pub const ALL: [Self; 3] = [Self::Mono, Self::Stereo, Self::Quad];

    pub const fn channels(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Quad => 4,
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// One frame in any layout: its first [`SpeakerLayout::channels`] samples.
pub type Frame = [i16; 4];

/// 1/√2 in Q15, rounded.
const INV_SQRT2_Q15: u32 = 23_170;

/// `(a + b) / √2`, rounded half away from zero and clamped to i16. Integer
/// arithmetic, so the same bits on every platform.
pub fn fold_pair(a: i16, b: i16) -> i16 {
    let s = i32::from(a) + i32::from(b);
    let m = ((s.unsigned_abs() * INV_SQRT2_Q15 + (1 << 14)) >> 15) as i32;
    let v = if s < 0 { -m } else { m };
    v.clamp(i16::MIN.into(), i16::MAX.into()) as i16
}

/// The equal-power fold of a quad frame: L = (FL + RL)/√2, R = (FR + RR)/√2.
pub fn fold_quad_to_stereo(f: [i16; 4]) -> [i16; 2] {
    [fold_pair(f[0], f[2]), fold_pair(f[1], f[3])]
}

/// The average of the frame's channels (rounded down).
fn average(f: &[i16]) -> i16 {
    let sum: i32 = f.iter().map(|&v| i32::from(v)).sum();
    sum.div_euclid(f.len() as i32) as i16
}

/// One frame of `from` in `to`: quad folds to stereo, mono and stereo play
/// on the front pair of quad (silent rears), mono is duplicated and a mono
/// target takes the average.
pub fn convert_frame(from: SpeakerLayout, to: SpeakerLayout, f: &[i16]) -> Frame {
    use SpeakerLayout::*;
    match (from, to) {
        (Mono, Mono) | (Stereo, Stereo) | (Quad, Quad) => {
            let mut out = [0; 4];
            out[..f.len()].copy_from_slice(f);
            out
        }
        (_, Mono) => [average(f), 0, 0, 0],
        (Mono, _) => [f[0], f[0], 0, 0],
        (Stereo, Quad) => [f[0], f[1], 0, 0],
        (Quad, Stereo) => {
            let [l, r] = fold_quad_to_stereo([f[0], f[1], f[2], f[3]]);
            [l, r, 0, 0]
        }
    }
}

/// Interleaved frames of `from` appended to `out` in `to`.
pub fn convert(from: SpeakerLayout, to: SpeakerLayout, s: &[i16], out: &mut Vec<i16>) {
    if from == to {
        out.extend_from_slice(s);
        return;
    }
    for f in s.chunks_exact(from.channels()) {
        out.extend_from_slice(&convert_frame(from, to, f)[..to.channels()]);
    }
}

/// One output channel of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    FrontLeft,
    FrontRight,
    FrontCenter,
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

/// The speakers the user asked for (`SSX3_SPEAKERS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Speakers {
    /// The device's own channels and speaker order.
    #[default]
    Auto,
    /// Only the device's front pair: quad folds to it.
    Stereo,
    /// As [`Speakers::Auto`], opening at least four channels where the
    /// device offers them.
    Quad,
}

impl Speakers {
    /// `SSX3_SPEAKERS`: `stereo`, `quad`, anything else (or unset) auto.
    pub fn parse(v: Option<&str>) -> Self {
        match v {
            Some("stereo") => Self::Stereo,
            Some("quad") => Self::Quad,
            _ => Self::Auto,
        }
    }
}

/// What one device channel plays, from the channels of a source frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    Silent,
    Channel(usize),
    /// The equal-power fold of two source channels: (a + b)/√2.
    Fold(usize, usize),
    /// The average of every source channel (a mono device).
    Average,
}

impl Feed {
    /// The device sample for the source frame `f` (its channels only).
    pub fn sample(self, f: &[f32]) -> f32 {
        match self {
            Self::Silent => 0.0,
            Self::Channel(c) => f[c],
            Self::Fold(a, b) => (f[a] + f[b]) * FRAC_1_SQRT_2,
            Self::Average => f.iter().sum::<f32>() / f.len() as f32,
        }
    }
}

fn pair(device: &[Speaker], l: Speaker, r: Speaker) -> Option<(usize, usize)> {
    let at = |s| device.iter().position(|&d| d == s);
    at(l).zip(at(r))
}

/// Per device channel, what it plays of a `source` frame. The front pair
/// gets front left and right (the first two channels when the device names
/// no front pair); quad's rears go to the back pair, else the side pair,
/// else they fold into the front pair ([`Speakers::Stereo`]: always). A mono
/// device gets the average. Centre, LFE and the rest stay silent.
pub fn route(source: SpeakerLayout, device: &[Speaker], speakers: Speakers) -> Vec<Feed> {
    let mut feeds = vec![Feed::Silent; device.len()];
    if device.len() == 1 {
        feeds[0] = Feed::Average;
    }
    if device.len() < 2 {
        return feeds;
    }
    let (l, r) = pair(device, Speaker::FrontLeft, Speaker::FrontRight).unwrap_or((0, 1));
    let rears = (speakers != Speakers::Stereo)
        .then(|| {
            pair(device, Speaker::BackLeft, Speaker::BackRight)
                .or_else(|| pair(device, Speaker::SideLeft, Speaker::SideRight))
        })
        .flatten();
    match (source, rears) {
        (SpeakerLayout::Mono, _) => {
            feeds[l] = Feed::Channel(0);
            feeds[r] = Feed::Channel(0);
        }
        (SpeakerLayout::Stereo, _) => {
            feeds[l] = Feed::Channel(0);
            feeds[r] = Feed::Channel(1);
        }
        (SpeakerLayout::Quad, Some((bl, br))) => {
            feeds[l] = Feed::Channel(0);
            feeds[r] = Feed::Channel(1);
            feeds[bl] = Feed::Channel(2);
            feeds[br] = Feed::Channel(3);
        }
        (SpeakerLayout::Quad, None) => {
            feeds[l] = Feed::Fold(0, 2);
            feeds[r] = Feed::Fold(1, 3);
        }
    }
    feeds
}

/// [`route`] for every layout, indexed by [`routes_for`].
pub type Routes = [Vec<Feed>; 3];

pub fn routes(device: &[Speaker], speakers: Speakers) -> Routes {
    SpeakerLayout::ALL.map(|l| route(l, device, speakers))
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
        convert(Quad, Mono, &[1, 2, 3, 4, -1, -2, 0, 0], &mut out);
        assert_eq!(out, [2, -1]);
        out.clear();
        convert(Stereo, Mono, &[3, 4], &mut out);
        assert_eq!(out, [3]);
        out.clear();
        convert(Quad, Quad, &[1, 2, 3, 4], &mut out);
        assert_eq!(out, [1, 2, 3, 4]);
    }

    /// Device orders of each host.
    const WASAPI_51: [Speaker; 6] = [FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight];
    const WASAPI_51_SIDE: [Speaker; 6] =
        [FrontLeft, FrontRight, FrontCenter, Lfe, SideLeft, SideRight];
    const ALSA_51: [Speaker; 6] = [FrontLeft, FrontRight, BackLeft, BackRight, FrontCenter, Lfe];
    /// CoreAudio over HDMI (CEA-861): LFE in slot 2.
    const CEA_51: [Speaker; 6] = [FrontLeft, FrontRight, Lfe, FrontCenter, BackLeft, BackRight];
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

    use Feed::{Average, Channel as C, Fold, Silent};

    #[test]
    fn surround_devices_get_the_game_only_on_front_left_and_right() {
        let at = |d: &[Speaker]| route(SpeakerLayout::Stereo, d, Speakers::Auto);
        assert_eq!(at(&[FrontCenter]), [Average]);
        assert_eq!(at(&[FrontLeft, FrontRight]), [C(0), C(1)]);
        assert_eq!(at(&QUAD), [C(0), C(1), Silent, Silent]);
        assert_eq!(at(&WASAPI_51), [C(0), C(1), Silent, Silent, Silent, Silent]);
        assert_eq!(at(&CEA_51), [C(0), C(1), Silent, Silent, Silent, Silent]);
        assert_eq!(
            at(&WASAPI_71),
            [C(0), C(1), Silent, Silent, Silent, Silent, Silent, Silent]
        );
        // Unlabelled channels: the first two are the front pair.
        assert_eq!(at(&[Other, Other, Other]), [C(0), C(1), Silent]);
        // Mono plays on both fronts.
        assert_eq!(
            route(SpeakerLayout::Mono, &QUAD, Speakers::Auto),
            [C(0), C(0), Silent, Silent]
        );
        // The samples: a mono device averages.
        assert_eq!(Average.sample(&[0.25, -0.5]), -0.125);
        assert_eq!(C(1).sample(&[0.25, -0.5]), -0.5);
    }

    #[test]
    fn quad_reaches_the_back_pair_then_the_sides_then_folds() {
        let at = |d: &[Speaker]| route(SpeakerLayout::Quad, d, Speakers::Auto);
        assert_eq!(at(&[FrontCenter]), [Average]);
        assert_eq!(at(&[FrontLeft, FrontRight]), [Fold(0, 2), Fold(1, 3)]);
        assert_eq!(at(&QUAD), [C(0), C(1), C(2), C(3)]);
        assert_eq!(at(&WASAPI_51), [C(0), C(1), Silent, Silent, C(2), C(3)]);
        assert_eq!(
            at(&WASAPI_51_SIDE),
            [C(0), C(1), Silent, Silent, C(2), C(3)]
        );
        assert_eq!(at(&ALSA_51), [C(0), C(1), C(2), C(3), Silent, Silent]);
        assert_eq!(at(&CEA_51), [C(0), C(1), Silent, Silent, C(2), C(3)]);
        // 7.1: the back pair, not the sides.
        assert_eq!(
            at(&WASAPI_71),
            [C(0), C(1), Silent, Silent, C(2), C(3), Silent, Silent]
        );
        // 3.1: no rear pair, never centre or LFE.
        assert_eq!(
            at(&[FrontLeft, FrontRight, FrontCenter, Lfe]),
            [Fold(0, 2), Fold(1, 3), Silent, Silent]
        );
        // A front pair out of place (CoreAudio's C L R Ls Rs LFE).
        assert_eq!(
            at(&[FrontCenter, FrontLeft, FrontRight, BackLeft, BackRight, Lfe]),
            [Silent, C(0), C(1), C(2), C(3), Silent]
        );
        // Quad asked for: the same placement.
        assert_eq!(
            route(SpeakerLayout::Quad, &WASAPI_71, Speakers::Quad),
            at(&WASAPI_71)
        );
    }

    #[test]
    fn stereo_setting_folds_quad_into_the_front_pair() {
        assert_eq!(
            route(SpeakerLayout::Quad, &WASAPI_51, Speakers::Stereo),
            [Fold(0, 2), Fold(1, 3), Silent, Silent, Silent, Silent]
        );
        assert_eq!(
            route(SpeakerLayout::Quad, &[FrontCenter], Speakers::Stereo),
            [Average]
        );
        assert_eq!(
            route(SpeakerLayout::Stereo, &QUAD, Speakers::Stereo),
            [C(0), C(1), Silent, Silent]
        );
        let f = [0.5, 0.25, 0.5, -0.25];
        assert_eq!(Fold(0, 2).sample(&f), FRAC_1_SQRT_2);
        assert_eq!(Fold(1, 3).sample(&f), 0.0);
        assert_eq!(Average.sample(&f), 0.25);
    }

    #[test]
    fn setting_values() {
        assert_eq!(Speakers::parse(None), Speakers::Auto);
        assert_eq!(Speakers::parse(Some("")), Speakers::Auto);
        assert_eq!(Speakers::parse(Some("stereo")), Speakers::Stereo);
        assert_eq!(Speakers::parse(Some("quad")), Speakers::Quad);
    }
}

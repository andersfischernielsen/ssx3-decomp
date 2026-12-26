//! Which speaker each output channel of the default device feeds. cpal
//! opens N channels without speaker positions, so client channel i reaches
//! device channel i, and the host decides what that channel is:
//!
//! * WASAPI: the endpoint mask's bit order ([`mask_order`]), read from the
//!   mix format;
//! * CoreAudio: the device's preferred channel layout ([`coreaudio`]);
//! * ALSA and the rest: the conventional order by count ([`alsa_order`]).
//!
//! The parsers are pure; only [`host_order`] asks the system.

use crate::layout::Speaker::{self, *};

/// `SPEAKER_*` bits of a WAVE/WASAPI channel mask, in channel order.
const MASK_BITS: [Speaker; 11] = [
    FrontLeft,
    FrontRight,
    FrontCenter,
    Lfe,
    BackLeft,
    BackRight,
    Other, // front left of centre
    Other, // front right of centre
    Other, // back centre
    SideLeft,
    SideRight,
];

/// The standard masks by count: mono FC, stereo, quad FL FR BL BR, 5.1
/// FL FR FC LFE BL BR, 7.1 FL FR FC LFE BL BR SL SR.
pub const fn standard_mask(channels: usize) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        4 => 0x33,
        6 => 0x3f,
        8 => 0x63f,
        _ => 0,
    }
}

/// The speakers of a channel mask: channel i is the i-th set bit. Channels
/// beyond the mask's bits feed no speaker ([`Other`]). `None` for a mask of 0
/// (`KSAUDIO_SPEAKER_DIRECTOUT`: no positions).
pub fn mask_order(mask: u32, channels: usize) -> Option<Vec<Speaker>> {
    if mask == 0 {
        return None;
    }
    let set = (0..32).filter(|b| mask & (1 << b) != 0);
    let named = set.map(|b| MASK_BITS.get(b).copied().unwrap_or(Other));
    Some(
        named
            .chain(std::iter::repeat(Other))
            .take(channels)
            .collect(),
    )
}

/// The mask order of the standard layout for `channels` (the front pair,
/// then nothing, for a count without one).
pub fn wave_order(channels: usize) -> Vec<Speaker> {
    mask_order(standard_mask(channels), channels).unwrap_or_else(|| front_then_other(channels))
}

/// ALSA's conventional orders: quad FL FR RL RR, 5.1 FL FR RL RR FC LFE,
/// 7.1 FL FR RL RR FC LFE SL SR.
pub fn alsa_order(channels: usize) -> Vec<Speaker> {
    const ALSA: [Speaker; 8] = [
        FrontLeft,
        FrontRight,
        BackLeft,
        BackRight,
        FrontCenter,
        Lfe,
        SideLeft,
        SideRight,
    ];
    match channels {
        1 => vec![FrontCenter],
        2 | 4 | 6 | 8 => ALSA[..channels].to_vec(),
        _ => front_then_other(channels),
    }
}

fn front_then_other(channels: usize) -> Vec<Speaker> {
    [FrontLeft, FrontRight]
        .into_iter()
        .chain(std::iter::repeat(Other))
        .take(channels)
        .collect()
}

/// The order this platform assumes when the device says nothing.
pub fn standard_order(channels: usize) -> Vec<Speaker> {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        wave_order(channels)
    } else {
        alsa_order(channels)
    }
}

/// The default output device's order for a stream of `channels`, from the
/// system where it says, else [`standard_order`].
#[cfg(not(target_arch = "wasm32"))]
pub fn host_order(channels: usize) -> Vec<Speaker> {
    host::order(channels).unwrap_or_else(|| standard_order(channels))
}

/// `FL FR FC LFE BL BR` for the log.
pub fn describe(order: &[Speaker]) -> String {
    order
        .iter()
        .map(|s| s.short())
        .collect::<Vec<_>>()
        .join(" ")
}

/// CoreAudio channel layouts (`AudioChannelLayout`), parsed from the
/// property's raw words. The label and tag values are Apple's
/// (`CoreAudioBaseTypes.h`); they are stable and also used in CAF files.
pub mod coreaudio {
    use super::*;

    pub const LEFT: u32 = 1;
    pub const RIGHT: u32 = 2;
    pub const CENTER: u32 = 3;
    pub const LFE_SCREEN: u32 = 4;
    pub const LEFT_SURROUND: u32 = 5;
    pub const RIGHT_SURROUND: u32 = 6;
    pub const LEFT_CENTER: u32 = 7;
    pub const RIGHT_CENTER: u32 = 8;
    pub const LEFT_SURROUND_DIRECT: u32 = 10;
    pub const RIGHT_SURROUND_DIRECT: u32 = 11;
    pub const REAR_SURROUND_LEFT: u32 = 33;
    pub const REAR_SURROUND_RIGHT: u32 = 34;
    pub const LFE2: u32 = 37;
    pub const LEFT_TOTAL: u32 = 38;
    pub const RIGHT_TOTAL: u32 = 39;
    pub const MONO: u32 = 42;
    pub const LEFT_SIDE_SURROUND: u32 = 55;
    pub const RIGHT_SIDE_SURROUND: u32 = 56;
    pub const HEADPHONES_LEFT: u32 = 301;
    pub const HEADPHONES_RIGHT: u32 = 302;

    const fn tag(n: u32, channels: u32) -> u32 {
        (n << 16) | channels
    }
    pub const TAG_USE_DESCRIPTIONS: u32 = 0;
    pub const TAG_USE_BITMAP: u32 = 1 << 16;
    pub const TAG_MONO: u32 = tag(100, 1);
    pub const TAG_STEREO: u32 = tag(101, 2);
    pub const TAG_STEREO_HEADPHONES: u32 = tag(102, 2);
    pub const TAG_QUADRAPHONIC: u32 = tag(108, 4);
    pub const TAG_MPEG_5_1_A: u32 = tag(121, 6);
    pub const TAG_MPEG_5_1_B: u32 = tag(122, 6);
    pub const TAG_MPEG_5_1_C: u32 = tag(123, 6);
    pub const TAG_MPEG_5_1_D: u32 = tag(124, 6);
    pub const TAG_MPEG_7_1_A: u32 = tag(126, 8);
    pub const TAG_MPEG_7_1_C: u32 = tag(128, 8);
    pub const TAG_WAVE_4_0_B: u32 = tag(185, 4);
    pub const TAG_WAVE_5_1_B: u32 = tag(187, 6);
    pub const TAG_WAVE_7_1: u32 = tag(189, 8);

    /// A device's channel layout: what `kAudioDevicePropertyPreferredChannelLayout` holds.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Layout {
        /// One label per channel.
        Labels(Vec<u32>),
        /// `kAudioChannelLayoutTag_UseChannelBitmap`: the set bits in order.
        Bitmap(u32),
        /// A layout tag (`kAudioChannelLayoutTag_*`).
        Tag(u32),
    }

    /// The raw `AudioChannelLayout` (tag, bitmap, description count, then
    /// 5 words per description: label, flags, 3 coordinates).
    pub fn parse(words: &[u32]) -> Option<Layout> {
        let (&[tag, bitmap, n], rest) = words.split_first_chunk::<3>()?;
        match tag {
            TAG_USE_DESCRIPTIONS => {
                let descs = rest.get(..n as usize * 5)?;
                Some(Layout::Labels(
                    descs.chunks_exact(5).map(|d| d[0]).collect(),
                ))
            }
            TAG_USE_BITMAP => Some(Layout::Bitmap(bitmap)),
            t => Some(Layout::Tag(t)),
        }
    }

    /// The labels of the common tags, channel by channel.
    pub fn tag_labels(t: u32) -> Option<Vec<u32>> {
        let (l, r, c, lfe, ls, rs) = (
            LEFT,
            RIGHT,
            CENTER,
            LFE_SCREEN,
            LEFT_SURROUND,
            RIGHT_SURROUND,
        );
        let (rls, rrs) = (REAR_SURROUND_LEFT, REAR_SURROUND_RIGHT);
        let labels: &[u32] = match t {
            TAG_MONO => &[MONO],
            TAG_STEREO => &[l, r],
            TAG_STEREO_HEADPHONES => &[HEADPHONES_LEFT, HEADPHONES_RIGHT],
            TAG_QUADRAPHONIC => &[l, r, ls, rs],
            TAG_WAVE_4_0_B => &[l, r, rls, rrs],
            TAG_MPEG_5_1_A => &[l, r, c, lfe, ls, rs],
            TAG_MPEG_5_1_B => &[l, r, ls, rs, c, lfe],
            TAG_MPEG_5_1_C => &[l, c, r, ls, rs, lfe],
            TAG_MPEG_5_1_D => &[c, l, r, ls, rs, lfe],
            TAG_WAVE_5_1_B => &[l, r, c, lfe, rls, rrs],
            TAG_MPEG_7_1_A => &[l, r, c, lfe, ls, rs, LEFT_CENTER, RIGHT_CENTER],
            TAG_MPEG_7_1_C => &[l, r, c, lfe, ls, rs, rls, rrs],
            TAG_WAVE_7_1 => &[l, r, c, lfe, rls, rrs, ls, rs],
            _ => return None,
        };
        Some(labels.to_vec())
    }

    /// A bitmap's labels: bit i is label i + 1 for the eleven ear-level
    /// bits (Left .. RightSurroundDirect); the height bits feed nothing.
    pub fn bitmap_labels(bitmap: u32) -> Vec<u32> {
        (0..32)
            .filter(|b| bitmap & (1 << b) != 0)
            .map(|b| if b <= 10 { b + 1 } else { u32::MAX })
            .collect()
    }

    pub fn labels(layout: &Layout) -> Option<Vec<u32>> {
        match layout {
            Layout::Labels(l) => Some(l.clone()),
            Layout::Bitmap(b) => Some(bitmap_labels(*b)),
            Layout::Tag(t) => tag_labels(*t),
        }
    }

    /// The speaker of each label. CoreAudio's surrounds (`LeftSurround`,
    /// `RightSurround`) are the rear pair of quad and 5.1; with rear
    /// surrounds present too (7.1) they are the sides.
    pub fn speakers(labels: &[u32]) -> Vec<Speaker> {
        let rears = labels.contains(&REAR_SURROUND_LEFT) && labels.contains(&REAR_SURROUND_RIGHT);
        labels
            .iter()
            .map(|&l| match l {
                LEFT | LEFT_TOTAL | HEADPHONES_LEFT => FrontLeft,
                RIGHT | RIGHT_TOTAL | HEADPHONES_RIGHT => FrontRight,
                CENTER | MONO => FrontCenter,
                LFE_SCREEN | LFE2 => Lfe,
                LEFT_SURROUND if rears => SideLeft,
                RIGHT_SURROUND if rears => SideRight,
                LEFT_SURROUND | REAR_SURROUND_LEFT => BackLeft,
                RIGHT_SURROUND | REAR_SURROUND_RIGHT => BackRight,
                LEFT_SURROUND_DIRECT | LEFT_SIDE_SURROUND => SideLeft,
                RIGHT_SURROUND_DIRECT | RIGHT_SIDE_SURROUND => SideRight,
                _ => Other,
            })
            .collect()
    }

    /// The device order from the raw layout, when it names `channels` channels.
    pub fn order(words: &[u32], channels: usize) -> Option<Vec<Speaker>> {
        let labels = labels(&parse(words)?)?;
        (labels.len() == channels).then(|| speakers(&labels))
    }
}

#[cfg(target_os = "macos")]
mod host {
    //! The default output device's `kAudioDevicePropertyPreferredChannelLayout`.
    use super::Speaker;
    use objc2_core_audio::{
        AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
        AudioObjectPropertyAddress, kAudioDevicePropertyPreferredChannelLayout,
        kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyElementMain,
        kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
    };
    use std::ffi::c_void;
    use std::ptr::{NonNull, null};

    /// Reads property `address` of `object` into `out` (`out.len()` words at
    /// most). Returns the words written.
    fn get(object: AudioObjectID, address: AudioObjectPropertyAddress, out: &mut [u32]) -> usize {
        let mut size = std::mem::size_of_val(out) as u32;
        // SAFETY: the address is a local value, `size` holds the buffer's
        // byte size and CoreAudio writes at most that many bytes to `out`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                NonNull::from(&address),
                0,
                null(),
                NonNull::from(&mut size),
                NonNull::new(out.as_mut_ptr().cast::<c_void>()).unwrap(),
            )
        };
        if status == 0 { size as usize / 4 } else { 0 }
    }

    fn size(object: AudioObjectID, address: AudioObjectPropertyAddress) -> usize {
        let mut size = 0u32;
        // SAFETY: as in `get`, with no data buffer.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                object,
                NonNull::from(&address),
                0,
                null(),
                NonNull::from(&mut size),
            )
        };
        if status == 0 { size as usize } else { 0 }
    }

    pub fn order(channels: usize) -> Option<Vec<Speaker>> {
        let default = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut device = [0u32];
        if get(
            kAudioObjectSystemObject as AudioObjectID,
            default,
            &mut device,
        ) != 1
        {
            return None;
        }
        let layout = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyPreferredChannelLayout,
            mScope: kAudioObjectPropertyScopeOutput,
            mElement: kAudioObjectPropertyElementMain,
        };
        let bytes = size(device[0], layout);
        if bytes < 12 {
            return None;
        }
        let mut words = vec![0u32; bytes.div_ceil(4)];
        let n = get(device[0], layout, &mut words);
        super::coreaudio::order(&words[..n], channels)
    }
}

#[cfg(target_os = "windows")]
mod host {
    //! The default render endpoint's mix format channel mask.
    use super::Speaker;
    use windows::Win32::Media::Audio::{
        IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        eConsole, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };

    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;

    /// (channels, channel mask) of the shared-mode mix format.
    fn mix_format() -> Option<(usize, u32)> {
        // SAFETY: plain COM calls on this thread. COM is initialised the way
        // cpal does it (apartment-threaded) and released only if this call
        // initialised it; the mix format is freed with CoTaskMemFree as its
        // documentation asks, after copying the fields out (the structs are
        // packed: fields are read by value, never by reference).
        unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let read = || -> windows::core::Result<(usize, u32)> {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format: *mut WAVEFORMATEX = client.GetMixFormat()?;
                let (tag, channels, extra) =
                    ((*format).wFormatTag, (*format).nChannels, (*format).cbSize);
                let mask = if tag == WAVE_FORMAT_EXTENSIBLE && extra >= 22 {
                    (*format.cast::<WAVEFORMATEXTENSIBLE>()).dwChannelMask
                } else {
                    0
                };
                CoTaskMemFree(Some(format.cast_const().cast()));
                Ok((usize::from(channels), mask))
            };
            let found = read().ok();
            if init {
                CoUninitialize();
            }
            found
        }
    }

    pub fn order(channels: usize) -> Option<Vec<Speaker>> {
        let (mix_channels, mask) = mix_format()?;
        // The mask describes the mix format's channels only.
        (mix_channels == channels)
            .then(|| super::mask_order(mask, channels))
            .flatten()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_arch = "wasm32")))]
mod host {
    /// ALSA without a channel map: the conventional order.
    pub fn order(_channels: usize) -> Option<Vec<super::Speaker>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::coreaudio::*;
    use super::*;

    #[test]
    fn wasapi_masks_place_channels_in_bit_order() {
        assert_eq!(mask_order(0, 2), None);
        assert_eq!(mask_order(0x3, 2).unwrap(), [FrontLeft, FrontRight]);
        assert_eq!(
            mask_order(0x33, 4).unwrap(),
            [FrontLeft, FrontRight, BackLeft, BackRight]
        );
        assert_eq!(
            mask_order(0x3f, 6).unwrap(),
            [FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight]
        );
        // 5.1 (surround): FL FR FC LFE SL SR.
        assert_eq!(
            mask_order(0x60f, 6).unwrap(),
            [FrontLeft, FrontRight, FrontCenter, Lfe, SideLeft, SideRight]
        );
        assert_eq!(
            mask_order(0x63f, 8).unwrap(),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                BackLeft,
                BackRight,
                SideLeft,
                SideRight
            ]
        );
        // 7.1 wide: the front left/right of centre feed nothing here.
        assert_eq!(
            mask_order(0xff, 8).unwrap(),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                BackLeft,
                BackRight,
                Other,
                Other
            ]
        );
        // More channels than bits: unassigned; fewer: the extra bits ignored.
        assert_eq!(mask_order(0x3, 3).unwrap(), [FrontLeft, FrontRight, Other]);
        assert_eq!(mask_order(0x3f, 2).unwrap(), [FrontLeft, FrontRight]);
        // Top speakers (bit 11 and up).
        assert_eq!(
            mask_order(0x1003, 3).unwrap(),
            [FrontLeft, FrontRight, Other]
        );
    }

    #[test]
    fn standard_orders_by_count() {
        assert_eq!(wave_order(1), [FrontCenter]);
        assert_eq!(wave_order(2), [FrontLeft, FrontRight]);
        assert_eq!(wave_order(4), [FrontLeft, FrontRight, BackLeft, BackRight]);
        assert_eq!(wave_order(6), mask_order(0x3f, 6).unwrap());
        assert_eq!(wave_order(8), mask_order(0x63f, 8).unwrap());
        assert_eq!(wave_order(3), [FrontLeft, FrontRight, Other]);
        assert_eq!(alsa_order(2), [FrontLeft, FrontRight]);
        assert_eq!(alsa_order(4), [FrontLeft, FrontRight, BackLeft, BackRight]);
        assert_eq!(
            alsa_order(6),
            [FrontLeft, FrontRight, BackLeft, BackRight, FrontCenter, Lfe]
        );
        assert_eq!(
            alsa_order(8),
            [
                FrontLeft,
                FrontRight,
                BackLeft,
                BackRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight
            ]
        );
        assert_eq!(alsa_order(5), [FrontLeft, FrontRight, Other, Other, Other]);
        assert_eq!(describe(&alsa_order(6)), "FL FR BL BR FC LFE");
    }

    #[test]
    fn layouts_are_the_standard_wave_orders() {
        use crate::layout::SpeakerLayout;
        for l in SpeakerLayout::ALL {
            let n = l.channels();
            assert_eq!(standard_mask(n), l.channel_mask(), "{l:?}");
            assert_eq!(wave_order(n), l.speakers(), "{l:?}");
        }
        // 5.1's centre and LFE in every host's order.
        let at = |o: &[Speaker], s| o.iter().position(|&x| x == s);
        let s51 = SpeakerLayout::Surround51.speakers();
        assert_eq!((at(s51, FrontCenter), at(s51, Lfe)), (Some(2), Some(3)));
        let alsa = alsa_order(6);
        assert_eq!((at(&alsa, FrontCenter), at(&alsa, Lfe)), (Some(4), Some(5)));
        let alsa8 = alsa_order(8);
        assert_eq!(
            (at(&alsa8, FrontCenter), at(&alsa8, Lfe)),
            (Some(4), Some(5))
        );
        // WASAPI 5.1 (surround) and 7.1 masks name them in slots 2 and 3.
        for (mask, n) in [(0x3f, 6), (0x60f, 6), (0x63f, 8)] {
            let o = mask_order(mask, n).unwrap();
            assert_eq!((at(&o, FrontCenter), at(&o, Lfe)), (Some(2), Some(3)));
        }
        // A mask with a centre and no LFE (5.0).
        assert_eq!(
            mask_order(0x37, 5).unwrap(),
            [FrontLeft, FrontRight, FrontCenter, BackLeft, BackRight]
        );
    }

    #[test]
    fn coreaudio_labels_map_to_speakers() {
        // 5.1: the surrounds are the rear pair.
        assert_eq!(
            speakers(&[
                LEFT,
                RIGHT,
                CENTER,
                LFE_SCREEN,
                LEFT_SURROUND,
                RIGHT_SURROUND
            ]),
            [FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight]
        );
        // HDMI (CEA-861) 5.1: LFE in slot 2.
        assert_eq!(
            speakers(&[
                LEFT,
                RIGHT,
                LFE_SCREEN,
                CENTER,
                LEFT_SURROUND,
                RIGHT_SURROUND
            ]),
            [FrontLeft, FrontRight, Lfe, FrontCenter, BackLeft, BackRight]
        );
        // 7.1 with rear surrounds: the surrounds become the sides.
        assert_eq!(
            speakers(&[
                LEFT,
                RIGHT,
                CENTER,
                LFE_SCREEN,
                LEFT_SURROUND,
                RIGHT_SURROUND,
                REAR_SURROUND_LEFT,
                REAR_SURROUND_RIGHT
            ]),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight
            ]
        );
        assert_eq!(
            speakers(&[
                LEFT_SURROUND_DIRECT,
                RIGHT_SURROUND_DIRECT,
                MONO,
                0,
                u32::MAX,
                1 << 16
            ]),
            [SideLeft, SideRight, FrontCenter, Other, Other, Other]
        );
        assert_eq!(
            speakers(&[HEADPHONES_LEFT, HEADPHONES_RIGHT]),
            [FrontLeft, FrontRight]
        );
    }

    /// An `AudioChannelLayout` as the property returns it.
    fn raw(tag: u32, bitmap: u32, labels: &[u32]) -> Vec<u32> {
        let mut w = vec![tag, bitmap, labels.len() as u32];
        for &l in labels {
            w.extend_from_slice(&[l, 0, 0, 0, 0]);
        }
        w
    }

    #[test]
    fn coreaudio_layouts_by_descriptions_bitmap_and_tag() {
        let quad = [FrontLeft, FrontRight, BackLeft, BackRight];
        let descs = raw(
            TAG_USE_DESCRIPTIONS,
            0,
            &[LEFT, RIGHT, LEFT_SURROUND, RIGHT_SURROUND],
        );
        assert_eq!(coreaudio::order(&descs, 4).unwrap(), quad);
        // The layout must name every channel of the stream.
        assert_eq!(coreaudio::order(&descs, 6), None);
        assert_eq!(coreaudio::order(&descs[..8], 4), None);
        assert_eq!(coreaudio::order(&[], 2), None);
        // Bitmap: L R Ls Rs = bits 0, 1, 4, 5.
        assert_eq!(
            coreaudio::order(&raw(TAG_USE_BITMAP, 0x33, &[]), 4).unwrap(),
            quad
        );
        assert_eq!(bitmap_labels(0x80f), [1, 2, 3, 4, u32::MAX]);
        // Tags.
        let tag = |t| coreaudio::order(&raw(t, 0, &[]), (t & 0xffff) as usize);
        assert_eq!(tag(TAG_STEREO).unwrap(), [FrontLeft, FrontRight]);
        assert_eq!(tag(TAG_QUADRAPHONIC).unwrap(), quad);
        assert_eq!(tag(TAG_WAVE_4_0_B).unwrap(), quad);
        assert_eq!(
            tag(TAG_MPEG_5_1_A).unwrap(),
            [FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight]
        );
        assert_eq!(
            tag(TAG_WAVE_5_1_B).unwrap(),
            [FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight]
        );
        assert_eq!(
            tag(TAG_MPEG_5_1_B).unwrap(),
            [FrontLeft, FrontRight, BackLeft, BackRight, FrontCenter, Lfe]
        );
        assert_eq!(
            tag(TAG_MPEG_5_1_C).unwrap(),
            [FrontLeft, FrontCenter, FrontRight, BackLeft, BackRight, Lfe]
        );
        // The second LFE label is an LFE speaker too.
        assert_eq!(speakers(&[LFE2, CENTER]), [Lfe, FrontCenter]);
        assert_eq!(
            tag(TAG_MPEG_5_1_D).unwrap(),
            [FrontCenter, FrontLeft, FrontRight, BackLeft, BackRight, Lfe]
        );
        assert_eq!(
            tag(TAG_MPEG_7_1_C).unwrap(),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight
            ]
        );
        assert_eq!(
            tag(TAG_WAVE_7_1).unwrap(),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                BackLeft,
                BackRight,
                SideLeft,
                SideRight
            ]
        );
        assert_eq!(
            tag(TAG_MPEG_7_1_A).unwrap(),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                Lfe,
                BackLeft,
                BackRight,
                Other,
                Other
            ]
        );
        // An unknown tag says nothing.
        assert_eq!(tag((147 << 16) | 6), None);
    }
}

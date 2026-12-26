//! "Native surround" on macOS: the ring's 5.1 frames played through Apple's
//! spatial mixer (AUSpatialMixer, `kAudioUnitSubType_SpatialMixer`) into the
//! default output unit, so headphones (AirPods) get the system's spatial
//! rendering and speakers its speaker virtualisation.
//!
//! * The 5.1 bed is the mixer's input bus 0: non-interleaved f32 at
//!   [`RATE`], channel layout `kAudioChannelLayoutTag_MPEG_5_1_A` (L R C
//!   LFE Ls Rs: our FL FR C LFE RL RR, CoreAudio's surrounds being the rear
//!   pair of 5.1), source mode `kSpatialMixerSourceMode_AmbienceBed` and the
//!   algorithm `kSpatializationAlgorithm_UseOutputType`.
//! * The output type (`kAudioUnitProperty_SpatialMixerOutputType`) follows
//!   the default device ([`target`]); for headphones the mixer also asks for
//!   the personalized HRTF the system settings choose (macOS 13). Head
//!   tracking stays off: the sound field is fixed to the listener's head.
//! * The mixer renders stereo at [`RATE`]; the default output unit
//!   (AUHAL, which follows the default device) converts to the device's
//!   rate and channels.
//!
//! The render callback takes the ring's lock, as the cpal stream does, and
//! nothing else: no allocation.

use crate::layout::{SpeakerLayout, convert_frame};
use crate::{Queue, RATE, Ring, UNDERRUN_FRAMES, lock, suspended};
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioComponentDescription, AudioComponentFindNext,
    AudioComponentInstanceDispose, AudioComponentInstanceNew, AudioOutputUnitStart,
    AudioOutputUnitStop, AudioUnit, AudioUnitConnection, AudioUnitGetProperty, AudioUnitInitialize,
    AudioUnitRenderActionFlags, AudioUnitSetProperty, AudioUnitUninitialize,
    kAudioUnitManufacturer_Apple, kAudioUnitProperty_AudioChannelLayout,
    kAudioUnitProperty_ElementCount, kAudioUnitProperty_MakeConnection,
    kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_SpatialMixerAnyInputIsUsingPersonalizedHRTF,
    kAudioUnitProperty_SpatialMixerOutputType,
    kAudioUnitProperty_SpatialMixerPersonalizedHRTFMode,
    kAudioUnitProperty_SpatialMixerRenderingFlags, kAudioUnitProperty_SpatialMixerSourceMode,
    kAudioUnitProperty_SpatializationAlgorithm, kAudioUnitProperty_StreamFormat,
    kAudioUnitProperty_UsesInternalReverb, kAudioUnitScope_Global, kAudioUnitScope_Input,
    kAudioUnitScope_Output, kAudioUnitSubType_DefaultOutput, kAudioUnitSubType_SpatialMixer,
    kAudioUnitType_Mixer, kAudioUnitType_Output,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
    kAudioFormatFlagIsNonInterleaved, kAudioFormatFlagsNativeFloatPacked, kAudioFormatLinearPCM,
};
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};

/// The bed's layout: the ring's 5.1.
const BED: SpeakerLayout = SpeakerLayout::Surround51;
const BED_CHANNELS: usize = BED.channels();

/// `kAudioChannelLayoutTag_MPEG_5_1_A`: L R C LFE Ls Rs.
pub(crate) const TAG_MPEG_5_1_A: u32 = (121 << 16) | 6;
/// `kAudioChannelLayoutTag_Stereo`.
pub(crate) const TAG_STEREO: u32 = (101 << 16) | 2;

/// `kSpatializationAlgorithm_UseOutputType`.
const ALGORITHM_USE_OUTPUT_TYPE: u32 = 7;
/// `kSpatialMixerSourceMode_AmbienceBed`.
const SOURCE_MODE_AMBIENCE_BED: u32 = 3;
/// `kSpatialMixerPersonalizedHRTFMode_Auto`: follow the system settings.
const PERSONALIZED_HRTF_AUTO: u32 = 2;

/// The most frames one render asks for (the units' default is 1156; the
/// output unit's converter may ask for more at a high device rate).
const MAX_FRAMES_PER_SLICE: u32 = 4096;

/// `paramErr`.
const PARAM_ERR: i32 = -50;

/// What the mixer renders for (`kSpatialMixerOutputType_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Headphones,
    BuiltInSpeakers,
    ExternalSpeakers,
}

impl Target {
    /// The `kAudioUnitProperty_SpatialMixerOutputType` value.
    pub(crate) const fn output_type(self) -> u32 {
        match self {
            Self::Headphones => 1,
            Self::BuiltInSpeakers => 2,
            Self::ExternalSpeakers => 3,
        }
    }

    pub(crate) const fn describe(self) -> &'static str {
        match self {
            Self::Headphones => "headphones",
            Self::BuiltInSpeakers => "built-in speakers",
            Self::ExternalSpeakers => "external speakers",
        }
    }
}

/// The built-in output's data source when headphones are plugged in
/// (`kIOAudioOutputPortSubTypeHeadphones`, IOAudioTypes.h).
const SOURCE_HEADPHONES: u32 = u32::from_be_bytes(*b"hdpn");
/// `kAudioDeviceTransportType*`.
const TRANSPORT_BUILT_IN: u32 = u32::from_be_bytes(*b"bltn");
const TRANSPORT_BLUETOOTH: u32 = u32::from_be_bytes(*b"blue");
const TRANSPORT_BLUETOOTH_LE: u32 = u32::from_be_bytes(*b"blea");

/// The output type of a device by its transport type and, for the
/// built-in output, its data source: Bluetooth is headphones (AirPods,
/// Beats; a Bluetooth speaker is taken for headphones too), the built-in
/// output is headphones on its headphone jack and its speakers otherwise,
/// anything else (USB, HDMI, AirPlay, ...) external speakers.
pub(crate) fn target(transport: Option<u32>, source: Option<u32>) -> Target {
    match transport {
        Some(TRANSPORT_BLUETOOTH | TRANSPORT_BLUETOOTH_LE) => Target::Headphones,
        Some(TRANSPORT_BUILT_IN) if source == Some(SOURCE_HEADPHONES) => Target::Headphones,
        Some(TRANSPORT_BUILT_IN) => Target::BuiltInSpeakers,
        _ => Target::ExternalSpeakers,
    }
}

/// Non-interleaved native f32 PCM at [`RATE`] with `channels` channels.
pub(crate) fn stream_format(channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: f64::from(RATE),
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagsNativeFloatPacked | kAudioFormatFlagIsNonInterleaved,
        // Non-interleaved: one channel per buffer, so a frame is one sample.
        mBytesPerPacket: 4,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

/// An `AudioChannelLayout` naming its channels by `tag` alone: tag,
/// bitmap 0, no descriptions (the struct's one description slot zeroed).
pub(crate) const fn channel_layout(tag: u32) -> [u32; 8] {
    [tag, 0, 0, 0, 0, 0, 0, 0]
}

/// Fills the bed's channels (`out[c][i]`: channel `c` of frame `i`, all
/// the same length) from the queue: its frames in 5.1 (another layout is
/// converted), scaled to ±1. Missing frames are silence; suspended, the
/// queue is emptied and everything is silence. Returns the frames that
/// were missing (the underrun).
pub(crate) fn render(q: &mut Queue, suspended: bool, mut out: [&mut [f32]; BED_CHANNELS]) -> usize {
    let frames = out.iter().map(|c| c.len()).min().unwrap_or(0);
    if suspended {
        q.clear();
        for c in out {
            c.fill(0.0);
        }
        return 0;
    }
    let mut missing = 0;
    for i in 0..frames {
        let layout = q.layout();
        let f = match q.pop() {
            Some(f) if layout == BED => f,
            Some(f) => convert_frame(layout, BED, &f[..layout.channels()]),
            None => {
                missing += 1;
                [0; crate::MAX_CHANNELS]
            }
        };
        for (c, &v) in out.iter_mut().zip(f.iter()) {
            c[i] = f32::from(v) / 32768.0;
        }
    }
    missing
}

/// What the render callback reads: the ring.
struct Shared {
    ring: Ring,
}

/// The mixer's input bus 0 (`AURenderCallback`).
unsafe extern "C-unwind" fn render_bed(
    refcon: NonNull<c_void>,
    _flags: NonNull<AudioUnitRenderActionFlags>,
    _time: NonNull<AudioTimeStamp>,
    _bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: `refcon` is the `Shared` the `Spatial` owning this callback
    // boxed; it outlives the units (they are disposed before it is freed).
    let shared = unsafe { refcon.cast::<Shared>().as_ref() };
    if data.is_null() {
        return PARAM_ERR;
    }
    let n = frames as usize;
    // SAFETY: `data` is the unit's buffer list: `mNumberBuffers` buffers
    // follow its header (the declared array of one is variable-length).
    let buffers = unsafe {
        let count = (*data).mNumberBuffers as usize;
        let first = std::ptr::addr_of_mut!((*data).mBuffers).cast::<AudioBuffer>();
        std::slice::from_raw_parts_mut(first, count)
    };
    if buffers.len() != BED_CHANNELS
        || buffers
            .iter()
            .any(|b| b.mData.is_null() || (b.mDataByteSize as usize) < n * 4)
    {
        return PARAM_ERR;
    }
    let mut it = buffers.iter_mut();
    let out: [&mut [f32]; BED_CHANNELS] = std::array::from_fn(|_| {
        let b = it.next().expect("six buffers, checked above");
        b.mDataByteSize = (n * 4) as u32;
        // SAFETY: checked above: non-null and at least `n` floats, one
        // buffer per channel, none aliasing another.
        unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), n) }
    });
    let missing = render(&mut lock(&shared.ring), suspended(), out);
    UNDERRUN_FRAMES.fetch_add(missing as u64, std::sync::atomic::Ordering::Relaxed);
    0
}

fn check(status: i32, what: &str) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("{what}: OSStatus {status}"))
    }
}

/// Sets property `id` of `unit` to `value`.
fn set<T>(unit: AudioUnit, id: u32, scope: u32, element: u32, value: &T) -> i32 {
    // SAFETY: `unit` is a live instance; `value` is `size_of::<T>()` bytes
    // the unit copies before returning.
    unsafe {
        AudioUnitSetProperty(
            unit,
            id,
            scope,
            element,
            (value as *const T).cast::<c_void>(),
            std::mem::size_of::<T>() as u32,
        )
    }
}

/// A `u32` property of `unit`.
fn get_u32(unit: AudioUnit, id: u32, scope: u32, element: u32) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    // SAFETY: `unit` is a live instance; the unit writes at most `size`
    // bytes to `v`.
    let status = unsafe {
        AudioUnitGetProperty(
            unit,
            id,
            scope,
            element,
            NonNull::from(&mut v).cast::<c_void>(),
            NonNull::from(&mut size),
        )
    };
    (status == 0 && size == 4).then_some(v)
}

fn new_unit(kind: u32, sub: u32, what: &str) -> Result<AudioUnit, String> {
    let desc = AudioComponentDescription {
        componentType: kind,
        componentSubType: sub,
        componentManufacturer: kAudioUnitManufacturer_Apple,
        componentFlags: 0,
        componentFlagsMask: 0,
    };
    // SAFETY: `desc` is a local value; a null start searches from the first.
    let component = unsafe { AudioComponentFindNext(null_mut(), NonNull::from(&desc)) };
    if component.is_null() {
        return Err(format!("no {what} audio unit"));
    }
    let mut unit: AudioUnit = null_mut();
    // SAFETY: `component` was just found; `unit` receives the instance.
    check(
        unsafe { AudioComponentInstanceNew(component, NonNull::from(&mut unit)) },
        what,
    )?;
    Ok(unit)
}

/// The spatial mixer playing the ring through the default output.
pub(crate) struct Spatial {
    output: AudioUnit,
    mixer: AudioUnit,
    started: bool,
    shared: *mut Shared,
    target: Target,
    personalized: Option<bool>,
}

impl Spatial {
    /// Builds the mixer for the default device's [`current_target`] and
    /// starts it.
    pub(crate) fn start(ring: Ring) -> Result<Self, String> {
        let mut s = Self {
            output: null_mut(),
            mixer: null_mut(),
            started: false,
            shared: Box::into_raw(Box::new(Shared { ring })),
            target: current_target(),
            personalized: None,
        };
        s.build()?;
        Ok(s)
    }

    fn build(&mut self) -> Result<(), String> {
        let (g, input, output) = (
            kAudioUnitScope_Global,
            kAudioUnitScope_Input,
            kAudioUnitScope_Output,
        );
        self.mixer = new_unit(
            kAudioUnitType_Mixer,
            kAudioUnitSubType_SpatialMixer,
            "spatial mixer",
        )?;
        self.output = new_unit(
            kAudioUnitType_Output,
            kAudioUnitSubType_DefaultOutput,
            "default output",
        )?;
        let m = self.mixer;
        // One input bus: the bed. Best effort; the others then stay silent.
        let _ = set(m, kAudioUnitProperty_ElementCount, input, 0, &1u32);
        check(
            set(
                m,
                kAudioUnitProperty_StreamFormat,
                input,
                0,
                &stream_format(6),
            ),
            "mixer input format",
        )?;
        check(
            set(
                m,
                kAudioUnitProperty_AudioChannelLayout,
                input,
                0,
                &channel_layout(TAG_MPEG_5_1_A),
            ),
            "mixer input layout 5.1",
        )?;
        check(
            set(
                m,
                kAudioUnitProperty_StreamFormat,
                output,
                0,
                &stream_format(2),
            ),
            "mixer output format",
        )?;
        let _ = set(
            m,
            kAudioUnitProperty_AudioChannelLayout,
            output,
            0,
            &channel_layout(TAG_STEREO),
        );
        check(
            set(
                m,
                kAudioUnitProperty_SpatialMixerOutputType,
                g,
                0,
                &self.target.output_type(),
            ),
            "output type",
        )?;
        check(
            set(
                m,
                kAudioUnitProperty_SpatializationAlgorithm,
                input,
                0,
                &ALGORITHM_USE_OUTPUT_TYPE,
            ),
            "algorithm",
        )?;
        check(
            set(
                m,
                kAudioUnitProperty_SpatialMixerSourceMode,
                input,
                0,
                &SOURCE_MODE_AMBIENCE_BED,
            ),
            "ambience bed",
        )?;
        // No distance attenuation or interaural delay of its own on a bed,
        // no room reverb: the game mixed its own.
        let _ = set(
            m,
            kAudioUnitProperty_SpatialMixerRenderingFlags,
            input,
            0,
            &0u32,
        );
        let _ = set(m, kAudioUnitProperty_UsesInternalReverb, g, 0, &0u32);
        let _ = set(
            m,
            kAudioUnitProperty_MaximumFramesPerSlice,
            g,
            0,
            &MAX_FRAMES_PER_SLICE,
        );
        if self.target == Target::Headphones {
            // macOS 13: absent before, then the plain HRTF.
            let _ = set(
                m,
                kAudioUnitProperty_SpatialMixerPersonalizedHRTFMode,
                g,
                0,
                &PERSONALIZED_HRTF_AUTO,
            );
        }
        let callback = AURenderCallbackStruct {
            inputProc: Some(render_bed),
            inputProcRefCon: self.shared.cast::<c_void>(),
        };
        check(
            set(m, kAudioUnitProperty_SetRenderCallback, input, 0, &callback),
            "render callback",
        )?;
        let o = self.output;
        check(
            set(
                o,
                kAudioUnitProperty_StreamFormat,
                input,
                0,
                &stream_format(2),
            ),
            "output format",
        )?;
        let _ = set(
            o,
            kAudioUnitProperty_MaximumFramesPerSlice,
            g,
            0,
            &MAX_FRAMES_PER_SLICE,
        );
        // SAFETY: a live, configured instance.
        check(unsafe { AudioUnitInitialize(m) }, "mixer initialize")?;
        let connection = AudioUnitConnection {
            sourceAudioUnit: m,
            sourceOutputNumber: 0,
            destInputNumber: 0,
        };
        check(
            set(o, kAudioUnitProperty_MakeConnection, input, 0, &connection),
            "connect mixer to output",
        )?;
        // SAFETY: as above.
        check(unsafe { AudioUnitInitialize(o) }, "output initialize")?;
        // SAFETY: an initialized output unit.
        check(unsafe { AudioOutputUnitStart(o) }, "output start")?;
        self.started = true;
        // macOS 14; queried once initialized, as the header asks.
        self.personalized = get_u32(
            m,
            kAudioUnitProperty_SpatialMixerAnyInputIsUsingPersonalizedHRTF,
            g,
            0,
        )
        .map(|v| v != 0);
        Ok(())
    }

    pub(crate) fn target(&self) -> Target {
        self.target
    }

    /// The switch's log line.
    pub(crate) fn describe(&self) -> String {
        let hrtf = match self.personalized {
            Some(true) => ", personalized HRTF",
            Some(false) => ", generic HRTF",
            None => "",
        };
        format!(
            "native surround (spatial mixer, {}{hrtf})",
            self.target.describe(),
        )
    }
}

impl Drop for Spatial {
    fn drop(&mut self) {
        // SAFETY: each unit is a live instance or null; stopping the output
        // unit ends its render calls before the units and the callback's
        // state go.
        unsafe {
            if self.started {
                AudioOutputUnitStop(self.output);
            }
            for unit in [self.output, self.mixer] {
                if !unit.is_null() {
                    AudioUnitUninitialize(unit);
                    AudioComponentInstanceDispose(unit);
                }
            }
            drop(Box::from_raw(self.shared));
        }
    }
}

/// A `u32` property of an audio object (the default output device).
fn object_u32(object: u32, selector: u32, scope: u32) -> Option<u32> {
    use objc2_core_audio::{
        AudioObjectGetPropertyData, AudioObjectPropertyAddress, kAudioObjectPropertyElementMain,
    };
    let address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut v = 0u32;
    let mut size = 4u32;
    // SAFETY: the address is a local value; CoreAudio writes at most `size`
    // bytes to `v`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut v).cast::<c_void>(),
        )
    };
    (status == 0 && size == 4).then_some(v)
}

/// The output type of the default output device ([`target`]).
pub(crate) fn current_target() -> Target {
    use objc2_core_audio::{
        kAudioDevicePropertyDataSource, kAudioDevicePropertyTransportType,
        kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
    };
    let device = object_u32(
        kAudioObjectSystemObject as u32,
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
    );
    let transport = device.and_then(|d| {
        object_u32(
            d,
            kAudioDevicePropertyTransportType,
            kAudioObjectPropertyScopeGlobal,
        )
    });
    let source = device.and_then(|d| {
        object_u32(
            d,
            kAudioDevicePropertyDataSource,
            kAudioObjectPropertyScopeOutput,
        )
    });
    target(transport, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::order::coreaudio;

    #[test]
    fn bed_layout_is_our_5_1_order() {
        assert_eq!(TAG_MPEG_5_1_A, coreaudio::TAG_MPEG_5_1_A);
        assert_eq!(TAG_STEREO, coreaudio::TAG_STEREO);
        // The tag's labels are the ring's speakers, channel for channel.
        let labels = coreaudio::tag_labels(TAG_MPEG_5_1_A).unwrap();
        assert_eq!(coreaudio::speakers(&labels), BED.speakers());
        let words = channel_layout(TAG_MPEG_5_1_A);
        assert_eq!(
            std::mem::size_of_val(&words),
            32,
            "sizeof(AudioChannelLayout)"
        );
        assert_eq!(
            coreaudio::parse(&words),
            Some(coreaudio::Layout::Tag(TAG_MPEG_5_1_A))
        );
        assert_eq!(
            TAG_MPEG_5_1_A,
            objc2_core_audio_types::kAudioChannelLayoutTag_MPEG_5_1_A
        );
    }

    #[test]
    fn stream_format_is_non_interleaved_float_at_48k() {
        let f = stream_format(6);
        assert_eq!(f.mSampleRate, 48_000.0);
        assert_eq!(f.mFormatID, u32::from_be_bytes(*b"lpcm"));
        // Float | packed | non-interleaved, native (little) endian.
        assert_eq!(f.mFormatFlags, 1 | 8 | 32);
        assert_eq!(
            (f.mBytesPerPacket, f.mFramesPerPacket, f.mBytesPerFrame),
            (4, 1, 4)
        );
        assert_eq!((f.mChannelsPerFrame, f.mBitsPerChannel), (6, 32));
        assert_eq!(stream_format(2).mChannelsPerFrame, 2);
    }

    #[test]
    fn output_type_follows_the_device() {
        let bltn = Some(u32::from_be_bytes(*b"bltn"));
        assert_eq!(
            target(Some(u32::from_be_bytes(*b"blue")), None),
            Target::Headphones
        );
        assert_eq!(
            target(Some(u32::from_be_bytes(*b"blea")), None),
            Target::Headphones
        );
        assert_eq!(
            target(bltn, Some(u32::from_be_bytes(*b"hdpn"))),
            Target::Headphones
        );
        assert_eq!(
            target(bltn, Some(u32::from_be_bytes(*b"ispk"))),
            Target::BuiltInSpeakers
        );
        assert_eq!(target(bltn, None), Target::BuiltInSpeakers);
        assert_eq!(
            target(Some(u32::from_be_bytes(*b"usb ")), None),
            Target::ExternalSpeakers
        );
        assert_eq!(target(None, None), Target::ExternalSpeakers);
        assert_eq!(
            [
                Target::Headphones,
                Target::BuiltInSpeakers,
                Target::ExternalSpeakers
            ]
            .map(Target::output_type),
            [1, 2, 3]
        );
    }

    fn rendered(q: &mut Queue, suspended: bool, frames: usize) -> (Vec<[f32; 6]>, usize) {
        let mut chans = [(); 6].map(|_| vec![9.0f32; frames]);
        let [a, b, c, d, e, f] = &mut chans;
        let missing = render(q, suspended, [a, b, c, d, e, f]);
        let out = (0..frames)
            .map(|i| std::array::from_fn(|ch| chans[ch][i]))
            .collect();
        (out, missing)
    }

    #[test]
    fn render_deinterleaves_5_1_and_converts_other_layouts() {
        let mut q = Queue::new();
        q.push(
            SpeakerLayout::Surround51,
            &[16384, -16384, 8192, 0, 32767, -32768],
        );
        let (out, missing) = rendered(&mut q, false, 3);
        assert_eq!(out[0], [0.5, -0.5, 0.25, 0.0, 32767.0 / 32768.0, -1.0]);
        // The ring ran dry: silence, counted.
        assert_eq!((out[1], out[2], missing), ([0.0; 6], [0.0; 6], 2));
        // Stereo goes to the fronts of the bed.
        q.push(SpeakerLayout::Stereo, &[16384, -16384]);
        let (out, missing) = rendered(&mut q, false, 1);
        assert_eq!((out[0], missing), ([0.5, -0.5, 0.0, 0.0, 0.0, 0.0], 0));
        // Quad: fronts and rears.
        q.push(SpeakerLayout::Quad, &[1, 2, 3, 4]);
        let (out, _) = rendered(&mut q, false, 1);
        assert_eq!(out[0].map(|v| (v * 32768.0) as i16), [1, 2, 0, 0, 3, 4]);
    }

    #[test]
    fn render_while_suspended_is_silence_and_drops_the_queue() {
        let mut q = Queue::new();
        q.push(SpeakerLayout::Surround51, &[1000; 12]);
        let (out, missing) = rendered(&mut q, true, 4);
        assert!(out.iter().all(|f| *f == [0.0; 6]));
        assert_eq!((missing, q.frames()), (0, 0));
    }
}

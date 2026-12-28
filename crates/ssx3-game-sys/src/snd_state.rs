//! The SND library's settings and the encoder hooks as typed state (`docs/plans/typed-state.md`).
//!
//! The library's global state block `sndgs` (`SNDGLOBALSTATE`, 0x338 bytes at [`SNDGS`]) starts
//! with its options record (`SNDSYSOPTS`, [`SndOptions`]: the platform capabilities, the requested
//! settings and the system callbacks) and the copy of the settings `SND_SetConfig` last applied
//! (`prevset`). [`SndSettings`] is a partial view of the block that owns exactly those (offsets
//! 0 to 0x174); the rest of `sndgs` (the installed flag, the client tables, the channel and bank
//! tables, the effect buses, the heap, the speaker layouts, the tick words) stays guest bytes
//! that the sound code reads by offset.
//!
//! The settings are adopted at the library's start (the first `SND_GetConfig`, which loads the
//! defaults, or `SND_Init`) and never released: the block is a static. Their guest bytes are
//! stale from then on, so every reader goes through [`read_settings`] / [`with_settings`] (or a
//! getter below); a pointer into them handed to a guest callee is lent (`SND_Init` hands the
//! block itself to `SND_GetConfig` and `SND_SetConfig`). Without an adopted object (a boundary
//! fixture) the readers use the guest bytes.
//!
//! The encoder hooks (`SNDENC_InstallDts` fills them; the IOP start and the EE mixer call them)
//! are three words at [`ENCODER_HOOKS`], [`EncoderHooks`], adopted at the library's start and by
//! their installer.
//!
//! Member names are EA's (`SNDSYSCAP`, `SNDSYSSET`, `SNDSYSVEC`, `include/ealib/snd.h` of the
//! reference), in Rust case.

use ssx3_ee_rt::Cpu;

/// `sndgs`: the SND library's global state block.
pub const SNDGS: u32 = 0x0050_a8e8;
/// The encoder hook words (`get_mem_size`, `init`, `encode_frame`).
pub const ENCODER_HOOKS: u32 = 0x0050_c840;

ssx3_ee_rt::guest_record! {
    /// `SNDSYSCAP` (0x20): what the platform supports (`SND_SetDefaultConfig` fills it,
    /// `SND_ApplyConfig` clamps the settings by it).
    pub struct SndSysCap: 0x20 {
        0x00 =>
            /// `outputratemin` (24000).
            pub output_rate_min: u16,
        0x02 =>
            /// `outputratemax` (48000).
            pub output_rate_max: u16,
        0x04 =>
            /// `outputchannelsmin`: the lower bound of `output_channels`.
            pub output_channels_min: u8,
        0x05 =>
            /// `outputchannelsmax`: the upper bound of `output_channels`.
            pub output_channels_max: u8,
        0x06 =>
            /// `voicesmaincpumax`, `voicesiopcpumax`, `voicesspumax`: the bounds of the three
            /// voice counts.
            pub voices_max: [u8; 3],
        0x09 =>
            /// `voicesds2dhwmax`.
            pub voices_ds2d_hw_max: u8,
        0x0a =>
            /// `voicesdspmax`.
            pub voices_dsp_max: u8,
        0x0b =>
            /// `eax`.
            pub eax: u8,
        0x0c =>
            /// The byte `SND_SetDefaultConfig` clears.
            pub unk_0c: u8,
        0x13 =>
            /// `numrendermodes`.
            pub num_render_modes: u8,
        0x14 =>
            /// `rendermode`.
            pub render_mode: [u16; 6],
    }
}

ssx3_ee_rt::guest_record! {
    /// `SNDSYSSET` (0xa0): the requested settings.
    pub struct SndSysSet: 0xa0 {
        0x00 =>
            /// `packetbufsize`.
            pub packet_buf_size: u32,
        0x04 =>
            /// `randomseed`: `SND_Init` seeds the generator with it.
            pub random_seed: u32,
        0x08 =>
            /// `maxbanks`: the bank slots (also the SPU memory manager's segment limit).
            pub max_banks: u16,
        0x0a =>
            /// `outputrate`: the EE output rate (24000, 36000 or 48000).
            pub output_rate: u16,
        0x0c =>
            /// `outputrateiopcpu`: the IOP output rate.
            pub output_rate_iop_cpu: u16,
        0x0e =>
            /// `voicesmaincpu`: the EE voices.
            pub voices_main_cpu: u8,
        0x0f =>
            /// `voicesiopcpu`: the IOP voices (the EE voices' index base).
            pub voices_iop_cpu: u8,
        0x10 =>
            /// `voicesspu`: the SPU voices (the first voice of the IOP block).
            pub voices_spu: u8,
        0x11 =>
            /// `voicesds2dhw`.
            pub voices_ds2d_hw: u8,
        0x12 =>
            /// `voicesdsp`.
            pub voices_dsp: u8,
        0x13 =>
            /// `compatibility`.
            pub compatibility: u8,
        0x14 =>
            /// `updateperiod` (-1.0: external sync, the VBlank).
            pub update_period: f32,
        0x1c =>
            /// `stealequalpriorityvoices`.
            pub steal_equal_priority_voices: u8,
        0x1d =>
            /// `usesse`.
            pub use_sse: u8,
        0x1e =>
            /// `useeax`.
            pub use_eax: u8,
        0x1f =>
            /// `loadiopmodules`: the IOP start loads the IRX modules.
            pub load_iop_modules: u8,
        0x20 =>
            /// `resamplequality`: the EE mixer's mode.
            pub resample_quality: u8,
        0x21 =>
            /// `iopcpuresamplequality`: copied into the IOP voice block.
            pub iop_cpu_resample_quality: u8,
        0x22 =>
            /// `routemaincpufxtoiopcpu`.
            pub route_main_cpu_fx_to_iop_cpu: u8,
        0x23 =>
            /// `routespufxtoiopcpu`.
            pub route_spu_fx_to_iop_cpu: u8,
        0x24 =>
            /// `emulationsubtype`.
            pub emulation_subtype: u8,
        0x25 =>
            /// `initaram`.
            pub init_aram: u8,
        0x26 =>
            /// `maxstreams`.
            pub max_streams: u8,
        0x27 =>
            /// `outputchannels`: the speakers (1, 2, 4 or 5).
            pub output_channels: u8,
        0x28 =>
            /// `outputlfe`: 1 with an LFE plane (exactly at five channels).
            pub output_lfe: u8,
        0x29 =>
            /// `outputspdifmode`: bit 1 PCM, bit 2 S/PDIF (the encoder path).
            pub output_spdif_mode: u8,
        0x2a =>
            /// `dtsquality` (at most 100).
            pub dts_quality: u8,
        0x2b =>
            /// `sndheapthreshold`.
            pub snd_heap_threshold: u8,
        0x2c =>
            /// `numrendermodes`.
            pub num_render_modes: u8,
        0x2d =>
            /// `useASIOdriver`.
            pub use_asio_driver: u8,
        0x2e =>
            /// `rendermode`.
            pub render_mode: [u16; 6],
        0x3c =>
            /// `arampooladdr`.
            pub aram_pool_addr: u32,
        0x40 =>
            /// `arampoolsize`.
            pub aram_pool_size: u32,
        0x44 =>
            /// `fastramaddr`: the preset fast-RAM pool (the EE mixer's buffers, the encoder).
            pub fast_ram_addr: u32,
        0x48 =>
            /// `fastramsize`.
            pub fast_ram_size: u32,
        0x4c =>
            /// `iopmodulepath`: a `char*`, the IRX modules' folder.
            pub iop_module_path: u32,
        0x50 =>
            /// `ASIOconfig`.
            pub asio_config: u32,
        0x54 =>
            /// `snd2asio`.
            pub snd2asio: u32,
        0x58 =>
            /// `virtualspkrcfg3d`: row `n` holds the angles of `n + 1` speakers.
            pub virtual_speakers: [[u16; 6]; 6],
    }
}

ssx3_ee_rt::guest_record! {
    /// `SNDSYSVEC` (0x14): the system's callbacks.
    pub struct SndSysVec: 0x14 {
        0x00 =>
            /// `aramalloc`.
            pub aram_alloc: u32,
        0x04 =>
            /// `aramfree`.
            pub aram_free: u32,
        0x08 =>
            /// `abortmsg`.
            pub abort_msg: u32,
        0x0c =>
            /// `profileenter`.
            pub profile_enter: u32,
        0x10 =>
            /// `profileleave`.
            pub profile_leave: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `SNDSYSOPTS` (0xd4): the record `SND_GetConfig` copies out and `SND_SetConfig` takes.
    pub struct SndOptions: 0xd4 {
        0x00 =>
            /// `cap`.
            pub cap: SndSysCap,
        0x20 =>
            /// `set`.
            pub set: SndSysSet,
        0xc0 =>
            /// `vec`.
            pub vec: SndSysVec,
    }
}

impl SndOptions {
    /// The record's guest bytes.
    pub fn to_bytes(&self) -> [u8; 0xd4] {
        let mut b = [0u8; 0xd4];
        ssx3_ee_rt::guest_struct::GuestField::to_le(self, &mut b);
        b
    }

    /// The record from its guest bytes.
    pub fn from_bytes(b: &[u8; 0xd4]) -> Self {
        ssx3_ee_rt::guest_struct::GuestField::from_le(b)
    }
}

impl SndSysSet {
    /// The settings' guest bytes.
    pub fn to_bytes(&self) -> [u8; 0xa0] {
        let mut b = [0u8; 0xa0];
        ssx3_ee_rt::guest_struct::GuestField::to_le(self, &mut b);
        b
    }

    /// The settings from their guest bytes.
    pub fn from_bytes(b: &[u8; 0xa0]) -> Self {
        ssx3_ee_rt::guest_struct::GuestField::from_le(b)
    }
}

ssx3_ee_rt::guest_struct! {
    /// `sndgs`, owning only its options record and the saved settings.
    pub struct SndSettings: 0x338 {
        0x000 =>
            /// `sso`: the options record.
            pub options: SndOptions,
        0x0d4 =>
            /// `prevset`: the settings `SND_SetConfig` last applied.
            pub prev_set: SndSysSet,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The encoder's entry points on the output path (0 while none is installed).
    pub struct EncoderHooks: 0xc {
        0x0 =>
            /// The buffer sizes query (`SNDENC_GetMemSize`).
            pub get_mem_size: u32,
        0x4 =>
            /// The encoder's start (`SNDENC_Init`).
            pub init: u32,
        0x8 =>
            /// One frame (`SNDENC_EncodeFrame`), called by the EE mixer in S/PDIF mode.
            pub encode_frame: u32,
    }
}

/// Adopt the settings and the encoder hooks (the library's start; idempotent).
pub fn adopt(c: &mut Cpu) {
    c.object::<SndSettings>(SNDGS);
    c.object::<EncoderHooks>(ENCODER_HOOKS);
}

/// Read the settings (the typed ones when adopted, else the guest bytes).
pub fn read_settings<R>(c: &mut Cpu, f: impl FnOnce(&SndSettings) -> R) -> R {
    c.read_object(SNDGS, f)
}

/// Change the settings (the typed ones when adopted, else the guest bytes).
pub fn with_settings<R>(c: &mut Cpu, f: impl FnOnce(&mut SndSettings) -> R) -> R {
    c.with_view(SNDGS, f)
}

/// Read the requested settings (`sso.set`).
pub fn read_set<R>(c: &mut Cpu, f: impl FnOnce(&SndSysSet) -> R) -> R {
    read_settings(c, |s| f(&s.options.set))
}

/// Change the requested settings (`sso.set`).
pub fn with_set<R>(c: &mut Cpu, f: impl FnOnce(&mut SndSysSet) -> R) -> R {
    with_settings(c, |s| f(&mut s.options.set))
}

/// Read the encoder hooks.
pub fn read_hooks<R>(c: &mut Cpu, f: impl FnOnce(&EncoderHooks) -> R) -> R {
    c.read_object(ENCODER_HOOKS, f)
}

// --- The settings the sound code reads most. ----------------------------------------------------

/// `outputrate`.
pub fn output_rate(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.output_rate).into()
}

/// `outputrateiopcpu`.
pub fn output_rate_iop(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.output_rate_iop_cpu).into()
}

/// `voicesmaincpu`.
pub fn voices_main(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.voices_main_cpu).into()
}

/// `voicesiopcpu`.
pub fn voices_iop(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.voices_iop_cpu).into()
}

/// `voicesspu`.
pub fn voices_spu(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.voices_spu).into()
}

/// `outputchannels`.
pub fn output_channels(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.output_channels).into()
}

/// `outputlfe`.
pub fn output_lfe(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.output_lfe).into()
}

/// `outputspdifmode`.
pub fn spdif_mode(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.output_spdif_mode).into()
}

/// `maxbanks`.
pub fn max_banks(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.max_banks).into()
}

/// `maxstreams`.
pub fn max_streams(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.max_streams).into()
}

/// `routemaincpufxtoiopcpu`.
pub fn route_main_fx_to_iop(c: &mut Cpu) -> u32 {
    read_set(c, |s| s.route_main_cpu_fx_to_iop_cpu).into()
}

/// Angle `j` of the `n`-speaker row of `virtualspkrcfg3d` (row `n - 1`). The rows follow each
/// other, so an index past a row is the next row's; a count of 0 or past the six, or an index
/// past the table (states the game never has), reads the halfword where the old code did
/// ([`halfword_at`]: `sndgs + 0x6c + 12 n + 2 j`).
pub fn speaker_angle(c: &mut Cpu, n: u32, j: u32) -> u32 {
    let flat = (n as u64 * 6 + j as u64).checked_sub(6);
    match flat {
        Some(i) if (1..=6).contains(&n) && i < 36 => {
            read_set(c, |s| s.virtual_speakers[i as usize / 6][i as usize % 6]).into()
        }
        _ => {
            let off = 0x6c_u32.wrapping_add(12_u32.wrapping_mul(n));
            halfword_at(c, off.wrapping_add(j.wrapping_mul(2)))
        }
    }
}

/// `rendermode[index]`; an index past the six (a count or cursor the game never has) reads the
/// halfword where the old code did ([`halfword_at`]).
pub fn render_mode(c: &mut Cpu, index: u32) -> u32 {
    match index {
        0..6 => read_set(c, |s| s.render_mode[index as usize]).into(),
        _ => halfword_at(c, 0x4e_u32.wrapping_add(index << 1)),
    }
}

/// The byte at `sndgs + off` (the address wraps): the settings' when it is one of theirs, else
/// the guest byte. For the old code's computed reads past an array.
pub fn byte_at(c: &mut Cpu, off: u32) -> u32 {
    const OWNED: u32 = 0x174;
    if off < OWNED {
        read_settings(c, |s| {
            let opts = s.options.to_bytes();
            let prev = s.prev_set.to_bytes();
            let i = off as usize;
            if i < opts.len() {
                opts[i]
            } else {
                prev[i - opts.len()]
            }
        })
        .into()
    } else {
        c.lbu(SNDGS.wrapping_add(off)) as u32
    }
}

/// The halfword at `sndgs + off` (even; see [`byte_at`]).
pub fn halfword_at(c: &mut Cpu, off: u32) -> u32 {
    byte_at(c, off) | byte_at(c, off.wrapping_add(1)) << 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        SndSettings::check_layout();
        assert_eq!(SndSettings::SIZE, 0x338);
        EncoderHooks::check_layout();
        assert_eq!(EncoderHooks::SIZE, 0xc);
        use ssx3_ee_rt::guest_struct::GuestField;
        assert_eq!(<SndSysCap as GuestField>::SIZE, 0x20);
        assert_eq!(<SndSysSet as GuestField>::SIZE, 0xa0);
        assert_eq!(<SndSysVec as GuestField>::SIZE, 0x14);
        assert_eq!(<SndOptions as GuestField>::SIZE, 0xd4);
    }

    #[test]
    fn fields_sit_at_their_guest_offsets() {
        const AT: u32 = SNDGS;
        let mut c = Cpu::detached();
        c.bus.write16(AT + 0x2a, 36_000);
        c.bus.write8(AT + 0x2f, 8);
        c.bus.write8(AT + 0x30, 0x30);
        c.bus.write8(AT + 0x46, 8);
        c.bus.write8(AT + 0x47, 4);
        c.bus.write8(AT + 0x49, 2);
        c.bus.write16(AT + 0x90, 0x2aaa);
        c.bus.write32(AT + 0xc8, 0x1234);
        c.bus.write8(AT + 0xfb, 5);
        assert_eq!(output_rate(&mut c), 36_000);
        assert_eq!((voices_iop(&mut c), voices_spu(&mut c)), (8, 0x30));
        assert_eq!((max_streams(&mut c), output_channels(&mut c)), (8, 4));
        assert_eq!(spdif_mode(&mut c), 2);
        read_settings(&mut c, |s| {
            assert_eq!(s.options.set.virtual_speakers[2][0], 0x2aaa);
            assert_eq!(s.options.vec.abort_msg, 0x1234);
            assert_eq!(s.prev_set.output_channels, 5);
        });
        assert!(
            c.live_object::<SndSettings>(AT).is_none(),
            "a read does not adopt"
        );
    }

    #[test]
    fn adopted_settings_store_only_their_bytes() {
        let mut c = Cpu::detached();
        c.bus.write8(SNDGS + 0x174, 1);
        adopt(&mut c);
        with_set(&mut c, |s| s.output_channels = 5);
        c.bus.write8(SNDGS + 0x174, 0);
        c.flush_objects();
        assert_eq!(c.bus.read8(SNDGS + 0x47), 5);
        assert_eq!(
            c.bus.read8(SNDGS + 0x174),
            0,
            "the installed flag stays guest"
        );
    }
}

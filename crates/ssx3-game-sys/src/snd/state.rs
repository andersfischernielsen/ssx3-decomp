//! The SND library's channel table, bank table and driver scalars as owned Rust state.
//!
//! The EA SND library keeps its per-voice records (`CHANPUB`, 0x8c bytes, `sndgs.chan`), its
//! loaded-bank table (`BANKLIST`, 16 bytes, `sndgs.banklist`), the scalars of its global state
//! block `sndgs` past the settings (+0x174 .. +0x338) and a few small globals around it in guest
//! RAM. This module is their one typed definition: [`Channel`], [`BankSlot`], [`Driver`] (with
//! [`FxRecord`] and [`SpeakerSlot`]), owned together by [`SndState`] in `c.state::<SndState>()`.
//!
//! Field names follow the C++ (`../devvydont-ssx3/include/ealib/snd.h`: `CHANPUB`, `BANKLIST`,
//! `SNDGLOBALSTATE`) where the ports agree with it, else what the ports do with the field. Every
//! field's doc starts with its offset in the old layout. Widths and signedness are the ones the
//! ports' loads use (`lb`/`lbu`, `lh`/`lhu`, `lw`); where the same bytes are also read as part of
//! a field (the high half of a 16.16 word, the sub-voices, a computed index past a one-element
//! array), the field keeps its widest real use and a helper gives the other access.
//!
//! Guest addresses stay `u32` guest addresses (bank image pointers: envelopes, scaling tables,
//! LFO tables; guest function pointers: callbacks and hooks): they point into memory that is
//! still guest RAM.
//!
//! The `read` / `write` functions serialize each record at its old guest layout, byte for byte
//! (a read and a write round-trip every byte). They exist for tests and for the transition
//! (adopting the guest copy once, handing a copy to register-level code that still reads it);
//! the native code works on the fields.
//!
//! A table at the end of the file maps every offset constant of the old files to its field.

use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::guest_struct::GuestField;

/// `sndgs` (`SNDGLOBALSTATE`, 0x338 bytes).
pub use crate::snd_state::SNDGS;

/// The guest addresses of the old layouts.
pub mod addr {
    /// First byte of `sndgs` that [`super::Driver`] owns (`installed`); `+0 .. +0x174` is the
    /// settings of `crate::snd_state`.
    pub const DRIVER_FROM: u32 = 0x174;
    /// One past the last byte of `sndgs`.
    pub const DRIVER_TO: u32 = 0x338;
    /// The three words of the driver region that are not [`super::Driver`] fields: the channel
    /// table pointer (`chan`, +0x1f0), the bank table pointer (`banklist`, +0x1f4) and the heap
    /// header pointer (`mm`, +0x234). The tables become [`super::SndState::channels`] and
    /// [`super::SndState::banks`]; the heap is its own step. [`super::Driver::write`] leaves
    /// these words as they are.
    pub const DRIVER_EXCLUDED: [u32; 3] = [0x1f0, 0x1f4, 0x234];

    /// `sndvoicereserved` (`short[6]`, `D_0050AC20`): the voices `SND_AllocVoices` picked.
    pub const RESERVED_VOICES: u32 = 0x0050_ac20;
    /// `sndaztospkr_buf` (`D_0050AC30`): the pan table block (`SND_MemAlloc`).
    pub const PAN_BUFFER: u32 = 0x0050_ac30;
    /// `sndaztospkr` (`unsigned char*[6]`, `D_0050AC38`): one row per output channel.
    pub const PAN_ROWS: u32 = 0x0050_ac38;
    /// `SNDIrandseed` (`unsigned int[6]`, `D_0050AC50`): the add-with-carry generator.
    pub const RANDOM: u32 = 0x0050_ac50;
    /// `gotcaps` (`D_0044C45C`).
    pub const GOT_CAPS: u32 = 0x0044_c45c;
    /// `SNDSYS_getopts`' static `ret` (`D_0044C460`): the cached output caps.
    pub const CAPS: u32 = 0x0044_c460;
    /// `systaskadded` (`D_0044C464`).
    pub const SYSTASK_ADDED: u32 = 0x0044_c464;
    /// `lastTick` (`D_0044C468`): the update tick the change callbacks last ran at.
    pub const CHANGE_SEEN: u32 = 0x0044_c468;
    /// `gMutexLockFn` (`D_0044C46C`).
    pub const LOCK_HOOK: u32 = 0x0044_c46c;
    /// `gMutexUnlockFn` (`D_0044C470`).
    pub const UNLOCK_HOOK: u32 = 0x0044_c470;
    /// `SNDVOICEI_alloc`'s static `lasthandle` (`D_0044C478`): the handle serial.
    pub const VOICE_SERIAL: u32 = 0x0044_c478;
    /// `SNDBANKI_findfreekey`'s static `freekey` (`D_0044C588`, a byte): the patch-key serial.
    pub const PATCH_KEY_SERIAL: u32 = 0x0044_c588;

    /// `DefaultMutexLockFn` (`SND_DefaultLock`): the lock hook's initial value in the image.
    pub const DEFAULT_LOCK_FN: u32 = 0x003b_5860;
    /// `DefaultMutexUnlockFn` (`SND_DefaultUnlock`): the unlock hook's initial value.
    pub const DEFAULT_UNLOCK_FN: u32 = 0x003b_5880;
}

/// The size of a channel record in the old layout (`CHANPUB`).
pub const CHANNEL_SIZE: u32 = 0x8c;
/// The size of a bank slot in the old layout (`BANKLIST`).
pub const BANK_SLOT_SIZE: u32 = 0x10;

// --- Guest access for the serializers. -------------------------------------------------------

/// `len` bytes at `at` (both multiples of 4), loaded a word at a time.
fn load(c: &mut Cpu, at: u32, len: u32) -> Vec<u8> {
    debug_assert!(
        at & 3 == 0 && len & 3 == 0,
        "SND state: unaligned load at {at:#x}"
    );
    let mut out = Vec::with_capacity(len as usize);
    for i in (0..len).step_by(4) {
        out.extend_from_slice(&(c.lw(at.wrapping_add(i)) as u32).to_le_bytes());
    }
    out
}

/// Store `bytes` (a multiple of 4) at `at` a word at a time, skipping the words whose offset
/// from `at` is in `skip`.
fn store(c: &mut Cpu, at: u32, bytes: &[u8], skip: &[u32]) {
    debug_assert!(
        at & 3 == 0 && bytes.len() & 3 == 0,
        "SND state: unaligned store at {at:#x}"
    );
    for (i, w) in bytes.chunks(4).enumerate() {
        let off = (i * 4) as u32;
        if skip.contains(&off) {
            continue;
        }
        let word = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        c.sw(at.wrapping_add(off), word as u64);
    }
}

/// A record with a fixed guest layout: the struct, its field table and its codec.
macro_rules! record {
    (
        $(#[$meta:meta])*
        pub struct $name:ident : $size:literal {
            $( $off:literal => $(#[$fmeta:meta])* pub $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl $name {
            /// The record's size in the old layout.
            pub const SIZE: u32 = $size;
            /// Offset and size of every field in the old layout, in order.
            pub const LAYOUT: &'static [(u32, u32)] =
                &[ $( ($off, <$ty as GuestField>::SIZE as u32) ),* ];

            /// Decode the old layout (little-endian; `b` holds at least `SIZE` bytes).
            pub fn from_bytes(b: &[u8]) -> Self {
                Self { $( $field: <$ty as GuestField>::from_le(&b[$off..]), )* }
            }

            /// Encode the old layout.
            pub fn to_bytes(&self) -> [u8; $size] {
                let mut out = [0u8; $size];
                $( GuestField::to_le(&self.$field, &mut out[$off..]); )*
                out
            }

            /// The record at guest address `at` (4-aligned), in the old layout. For tests and
            /// the transition.
            pub fn read(c: &mut Cpu, at: u32) -> Self {
                Self::from_bytes(&load(c, at, $size))
            }

            /// Store the record at guest address `at` (4-aligned), in the old layout, every
            /// byte. For tests and the transition.
            pub fn write(&self, c: &mut Cpu, at: u32) {
                store(c, at, &self.to_bytes(), &[]);
            }

            /// `n` records from the guest table at `at` (transitional).
            pub fn read_table(c: &mut Cpu, at: u32, n: usize) -> Vec<Self> {
                (0..n)
                    .map(|i| Self::read(c, at.wrapping_add((i as u32).wrapping_mul($size))))
                    .collect()
            }

            /// Store `records` as the guest table at `at` (transitional).
            pub fn write_table(c: &mut Cpu, at: u32, records: &[Self]) {
                for (i, r) in records.iter().enumerate() {
                    r.write(c, at.wrapping_add((i as u32).wrapping_mul($size)));
                }
            }
        }

        impl GuestField for $name {
            const SIZE: usize = $size;
            fn from_le(b: &[u8]) -> Self {
                Self::from_bytes(b)
            }
            fn to_le(&self, out: &mut [u8]) {
                out[..$size].copy_from_slice(&self.to_bytes());
            }
        }
    };
}

// --- Channel. --------------------------------------------------------------------------------

record! {
    /// One channel (`CHANPUB`, 0x8c bytes): the state of the voice of the same index (SPU voices
    /// first, then IOP, then EE). A handle of several voices keeps the handle and the voice list
    /// in its first channel (its master); the others have handle -1 and point to it in
    /// [`master`](Self::master).
    pub struct Channel: 0x8c {
        0x00 =>
            /// +0x00: `handle`: the handle's serial (`lasthandle`, steps of 0x100) `|` the first
            /// voice; -1 on a linked (non-master) channel. Tested for sign (`lw`, `< 0`) and
            /// compared with the caller's handle as a whole register (sign-extended).
            pub handle: i32,
        0x04 =>
            /// +0x04: `voices[6]`: the platform voices of the handle (`lh`), valid up to
            /// [`voice_count`](Self::voice_count), on the master channel.
            /// Also read as `+0x06` (the mixer's `CH_SUBVOICES`, five halfwords): see
            /// [`Channel::sub_voices`]; and as `voices + 10` (the sixth, the LFE voice).
            pub voices: [i16; 6],
        0x10 =>
            /// +0x10: `patnum`: the patch number in its bank (`sh` only).
            pub patch_num: u16,
        0x12 =>
            /// +0x12: `bhandle`: the bank slot (`lh`; compared with a bank handle).
            pub bank: i16,
        0x14 =>
            /// +0x14: `frames`: the sample's total frames (`lw`); also the word handed to the EE
            /// voice start (`CH_EE_PARAM`). `SND_GetTimeRemaining` takes it as an `int`
            /// (`CH_END`): cast where a signed value is needed.
            pub frames: u32,
        0x18 =>
            /// +0x18: `sustainend` (`lw`; `SND_GetTimeRemaining` tests `> 0`, `CH_PLAYING`).
            pub sustain_end: i32,
        0x1c =>
            /// +0x1c: `azimuth` (`lhu`): the 3D position's angle (`CH_ANGLE` in the pan code).
            pub azimuth: u16,
        0x1e =>
            /// +0x1e: `elevation` (`sh` only).
            pub elevation: i16,
        0x20 =>
            /// +0x20: `samplerate` (`lhu`; `CH_PITCH` in `snd.rs` and `snd_util.rs`, misnamed:
            /// it is the sample rate the pitch is worked from).
            pub sample_rate: u16,
        0x22 =>
            /// +0x22: `samplerep` (`sb` only).
            pub sample_rep: u8,
        0x23 =>
            /// +0x23: `numchan`: the voices of the handle (`lbu`).
            pub voice_count: u8,
        0x24 =>
            /// +0x24: `rendermode`: the render flags (`lhu`): 4 DSP, 8 SPU, 0x40 smooth pan,
            /// 0x100 IOP; neither 8 nor 0x100 is an EE voice.
            pub render_flags: u16,
        0x26 =>
            /// +0x26: `patchkey`: the patch-key serial a patch's channels share (`lbu`;
            /// `CH_GROUP`, `CH_SERIAL`; sndstrm's `VC_ISMASTER` is this byte).
            pub patch_key: u8,
        0x27 =>
            /// +0x27: `ismaster`: 1 on the channel that owns the patch key (`lbu`;
            /// `CH_GROUP_MASTER`).
            pub patch_master: u8,
        0x28 =>
            /// +0x28: `masterchan`: the master channel's index, -1 on a master (`lh`; `CH_STOP` in
            /// `snd.rs`, misnamed).
            pub master: i16,
        0x2a =>
            /// +0x2a: `priority` (`lbu`; priorities above 100 are never stolen).
            pub priority: u8,
        0x2b =>
            /// +0x2b: `builtinvol`: the patch's volume, 0..127 (`lb`; `CH_PATCH_VOLUME`).
            pub builtin_vol: i8,
        0x2c =>
            /// +0x2c: `timestamp`: the audio tick the channel was claimed or released at (`lw`,
            /// compared unsigned; `CH_TICK`, `CH_RELEASE_TICK`).
            pub start_tick: u32,
        0x30 =>
            /// +0x30: `fadePer100Hz`: the volume fade's step per tick, 16.16 (`lw`, signed;
            /// `CH_SWEEP_STEP`, `CH_FADE`; sndstrm's `VC_PATCHKEY` is this word, misnamed).
            pub fade_step: i32,
        0x34 =>
            /// +0x34: `fadeTargetVol`: the fade's target, 16.16 (`CH_SWEEP_TARGET`).
            pub fade_target: i32,
        0x38 =>
            /// +0x38: `programmedVol`: the volume set on the handle, 16.16 (`CH_SWEEP`,
            /// `CH_PROGRAMMED_VOL`); negative stops the channel.
            /// Also read as `+0x3a` (`lh`, `CH_SET_VOLUME`, `CH_SHORT_VOLUME`): see
            /// [`Channel::volume_hi`].
            pub volume: i32,
        0x3c =>
            /// +0x3c: `envpertick`: the envelope level's step per tick, 16.16 (`lw`).
            pub env_step: i32,
        0x40 =>
            /// +0x40: `envvol`: the envelope level, 16.16 (`lw`).
            /// Also read as `+0x42` (`lh`, `CH_ENVELOPE_LEVEL`): see [`Channel::env_level_hi`].
            pub env_level: i32,
        0x44 =>
            /// +0x44: `envduration`: ticks left in the envelope segment (`lw`; a negative
            /// segment length is stored as 0x7fffffff).
            pub env_ticks: i32,
        0x48 =>
            /// +0x48: `finalvol`: the volume `SND_ChannelCalcVolume` works out (`CH_VOLUME`).
            pub final_volume: FpuF32,
        0x4c =>
            /// +0x4c: `builtinazimuth`: the patch's pan (`lhu`; `CH_PATCH_AZIMUTH`; sndstrm's
            /// `VC_FADE` is this halfword, misnamed).
            pub builtin_azimuth: u16,
        0x4e =>
            /// +0x4e: `isLfe` (no access in the ports).
            pub is_lfe: u8,
        0x4f =>
            /// +0x4f: padding (no access in the ports).
            pub pad_4f: u8,
        0x50 =>
            /// +0x50: `azimuthOffsets[6]`: each voice's angle (`lhu`; `CH_VOICE_ANGLES`).
            pub voice_azimuths: [u16; 6],
        0x5c =>
            /// +0x5c: `numenvelopes`: the envelope's segments (`lb`).
            pub env_segments: i8,
        0x5d =>
            /// +0x5d: `curenvelope`: the current segment (`lb` and `lbu`; signed is the C++).
            pub env_segment: i8,
        0x5e =>
            /// +0x5e: `releaseenvelope`: the release segment, negative for none (`lb`, `lbu`).
            pub release_segment: i8,
        0x5f =>
            /// +0x5f: `drylevel` (`lb`): the dry gain the IOP/EE volume uses (`CH_PAN` in
            /// `snd.rs`) and the effect-enable switch `SND_SetFxEnable` stores and the SPU path
            /// tests (`CH_FX_ENABLE`).
            pub dry_level: i8,
        0x60 =>
            /// +0x60: `progfxlevel[1]`: the programmed effect level of bus 0 (`lb`). The code
            /// indexes it by effect bus (`+0x60 + bus`): see [`Channel::prog_fx_level`].
            pub prog_fx_level: i8,
        0x61 =>
            /// +0x61: `fxsendlevel[1]`: the send level of bus 0 (`lb`; `CH_SENDS`,
            /// `CH_FX_SEND`). Indexed by bus (`+0x61 + bus`): see [`Channel::fx_send_level`].
            pub fx_send_level: i8,
        0x62 =>
            /// +0x62: `fxsend[1]`: the computed send of bus 0 (`lh`; `CH_SEND`). Indexed by bus
            /// (`+0x62 + 2 * bus`): see [`Channel::fx_send`].
            pub fx_send: i16,
        0x64 =>
            /// +0x64: `pitchbend` (`lb`; `CH_BEND`, `CH_PITCH_BEND`).
            pub pitch_bend: i8,
        0x65 =>
            /// +0x65: `vollfolength` (`lbu`).
            pub vol_lfo_len: u8,
        0x66 =>
            /// +0x66: `pitchlfolength` (`lbu`).
            pub pitch_lfo_len: u8,
        0x67 =>
            /// +0x67: `curvollfoentry` (`lbu`).
            pub vol_lfo_pos: u8,
        0x68 =>
            /// +0x68: `curpitchlfoentry` (`lbu`).
            pub pitch_lfo_pos: u8,
        0x69 =>
            /// +0x69: `status` (`lb`; `CH_ALLOCATED`): [`Channel::STATUS_FREE`],
            /// [`Channel::STATUS_PLAYING`], [`Channel::STATUS_WAITING`].
            pub status: i8,
        0x6a =>
            /// +0x6a: `timemult`: the time-stretch factor (`lhu`; `CH_PARAM6A`, `CH_RATE`,
            /// `CH_TIME_MULT`).
            pub time_mult: u16,
        0x6c =>
            /// +0x6c: `paenvelope`: guest address of the envelope (`{ticks, level}` pairs) in
            /// the bank image, or the default envelope 0x44c580 (`CH_ENV_TABLE`).
            pub envelope: u32,
        0x70 =>
            /// +0x70: `pvoltable`: guest address of the volume scaling table (128 `s8`), or 0.
            pub vol_table: u32,
        0x74 =>
            /// +0x74: `pbendtable`: guest address of the bend scaling table, or 0.
            pub bend_table: u32,
        0x78 =>
            /// +0x78: `pvollfo`: guest address of the volume LFO table, or 0.
            pub vol_lfo: u32,
        0x7c =>
            /// +0x7c: `ppitchlfo`: guest address of the pitch LFO table, or 0.
            pub pitch_lfo: u32,
        0x80 =>
            /// +0x80: `pitchlfodepth` (`lh`).
            pub pitch_lfo_depth: i16,
        0x82 =>
            /// +0x82: `bendrange`: cents (`lh`).
            pub bend_range: i16,
        0x84 =>
            /// +0x84: `initialdetune`: the note's cents (`lh`; also `lhu` + add + `sh` in the
            /// random detune, the same low 16 bits).
            pub detune: i16,
        0x86 =>
            /// +0x86: `detunepitch`: the cached 4.12 factor of the cents, 0 = recompute (`lhu`;
            /// `CH_PITCH_CACHE`).
            pub pitch_cache: u16,
        0x88 =>
            /// +0x88: `progpitch`: the pitch factor set on the handle, 4.12 (`lhu`;
            /// `CH_SET_PITCH`, `CH_PROG_PITCH`). `SND_SetPitch` compares it with its whole
            /// argument register.
            pub prog_pitch: u16,
        0x8a =>
            /// +0x8a: `finalpitch`: cache times set factor, 4.12 (`lhu`; `CH_PITCH` in
            /// `snd_handles.rs`, `CH_PITCH_SCALE`).
            pub final_pitch: u16,
    }
}

impl Channel {
    /// [`status`](Self::status): free.
    pub const STATUS_FREE: i8 = 0;
    /// [`status`](Self::status): playing.
    pub const STATUS_PLAYING: i8 = 1;
    /// [`status`](Self::status): stopped, waiting for its voices to finish.
    pub const STATUS_WAITING: i8 = 2;

    /// `+0x06`: the voices after the first (`voices[1..]`; the mixer's `CH_SUBVOICES`).
    pub fn sub_voices(&self) -> &[i16] {
        &self.voices[1..]
    }

    /// `+0x3a` (`lh`): the high half of [`volume`](Self::volume) (16.16), the 0..127 volume
    /// `SND_GetVolume` returns and `SND_ChannelCalcVolume` multiplies.
    pub fn volume_hi(&self) -> i16 {
        (self.volume >> 16) as i16
    }

    /// `+0x42` (`lh`): the high half of [`env_level`](Self::env_level) (16.16), the 0..127
    /// envelope level `SND_ChannelCalcVolume` multiplies.
    pub fn env_level_hi(&self) -> i16 {
        (self.env_level >> 16) as i16
    }

    /// The byte at `off` of the old layout, for the old code's computed offsets (an index past
    /// a one-element array). Panics past the record: the old code would have read the next
    /// channel or beyond, which this state does not model.
    pub fn byte(&self, off: u32) -> u8 {
        assert!(
            off < CHANNEL_SIZE,
            "SND channel: byte {off:#x} is past the record"
        );
        self.to_bytes()[off as usize]
    }

    /// Store the byte at `off` of the old layout (see [`Channel::byte`]).
    pub fn set_byte(&mut self, off: u32, v: u8) {
        assert!(
            off < CHANNEL_SIZE,
            "SND channel: byte {off:#x} is past the record"
        );
        let mut b = self.to_bytes();
        b[off as usize] = v;
        *self = Self::from_bytes(&b);
    }

    /// The halfword at `off` (even) of the old layout (see [`Channel::byte`]).
    pub fn half(&self, off: u32) -> u16 {
        assert!(
            off & 1 == 0 && off + 1 < CHANNEL_SIZE,
            "SND channel: halfword {off:#x} is past the record"
        );
        let b = self.to_bytes();
        u16::from_le_bytes([b[off as usize], b[off as usize + 1]])
    }

    /// Store the halfword at `off` (even) of the old layout (see [`Channel::byte`]).
    pub fn set_half(&mut self, off: u32, v: u16) {
        assert!(
            off & 1 == 0 && off + 1 < CHANNEL_SIZE,
            "SND channel: halfword {off:#x} is past the record"
        );
        let mut b = self.to_bytes();
        b[off as usize..off as usize + 2].copy_from_slice(&v.to_le_bytes());
        *self = Self::from_bytes(&b);
    }

    /// `progfxlevel[bus]` (`lb` at `+0x60 + bus`). Bus 0 is
    /// [`prog_fx_level`](Self::prog_fx_level); a later bus reads the following bytes of the
    /// record, as the old code does (bus 1 is `fxsendlevel[0]`).
    pub fn prog_fx_level(&self, bus: u32) -> i8 {
        match bus {
            0 => self.prog_fx_level,
            _ => self.byte(0x60u32.wrapping_add(bus)) as i8,
        }
    }

    /// `fxsendlevel[bus]` (`lb` at `+0x61 + bus`); see [`Channel::prog_fx_level`].
    pub fn fx_send_level(&self, bus: u32) -> i8 {
        match bus {
            0 => self.fx_send_level,
            _ => self.byte(0x61u32.wrapping_add(bus)) as i8,
        }
    }

    /// Store `fxsendlevel[bus]` (`sb` at `+0x61 + bus`); see [`Channel::prog_fx_level`].
    pub fn set_fx_send_level(&mut self, bus: u32, v: i8) {
        match bus {
            0 => self.fx_send_level = v,
            _ => self.set_byte(0x61u32.wrapping_add(bus), v as u8),
        }
    }

    /// `fxsend[bus]` (`lh` at `+0x62 + 2 * bus`); see [`Channel::prog_fx_level`].
    pub fn fx_send(&self, bus: u32) -> i16 {
        match bus {
            0 => self.fx_send,
            _ => self.half(0x62u32.wrapping_add(bus.wrapping_mul(2))) as i16,
        }
    }

    /// Store `fxsend[bus]` (`sh` at `+0x62 + 2 * bus`); see [`Channel::prog_fx_level`].
    pub fn set_fx_send(&mut self, bus: u32, v: i16) {
        match bus {
            0 => self.fx_send = v,
            _ => self.set_half(0x62u32.wrapping_add(bus.wrapping_mul(2)), v as u16),
        }
    }
}

// --- Bank slot. ------------------------------------------------------------------------------

record! {
    /// One slot of the loaded-bank table (`BANKLIST`, retail 16 bytes), indexed by the bank
    /// handle; `maxbanks` (the settings) slots.
    pub struct BankSlot: 0x10 {
        0x00 =>
            /// +0x0: `phdr`: guest address of the bank image header (`BANKVER5`), 0 when free
            /// (`BE_HDR`). `SND_BankMove` repoints it at the moved copy.
            pub header: u32,
        0x04 =>
            /// +0x4: `iopcpudata`: the IOP/CPU sample section's block (an IOP address from the
            /// SPU memory manager, kind 0x100), or 0 (`BE_IOP_DATA`).
            pub iop_data: u32,
        0x08 =>
            /// +0x8: `spudata`: the SPU sample section's block (kind 8), or 0 (`BE_SPU_DATA`).
            pub spu_data: u32,
        0x0c =>
            /// +0xc: `locked`: set while `SND_BankAdd` uploads (`lb`; `BE_LOCKED`,
            /// `BANK_SLOT_LOCKED`).
            pub locked: i8,
        0x0d =>
            /// +0xd: padding (no access in the ports).
            pub pad_0d: [u8; 3],
    }
}

// --- Driver. ---------------------------------------------------------------------------------

record! {
    /// One effect-bus record of `sndgs` (0x14 bytes, retail-only, no EA name): the three are
    /// the render kinds 4 (+0x1f8), 0x100 (+0x20c) and 8 (+0x220); `SND_GetFxParams(bus, kind)`
    /// returns `record(kind) + bus * 0x14`. See [`Driver::fx`].
    pub struct FxRecord: 0x14 {
        0x00 =>
            /// +0x0: the bus mode / level `SND_SetFx` stores (its `rec_a`, `sh`; read `lh`:
            /// kind 4 `S_FX_BUS_TYPE`, kind 8 the reverb mode, kind 0x100 the level).
            pub mode: i16,
        0x02 =>
            /// +0x2: the send level `SND_SetFxSend` stores (`sb`; `SND_ChannelCalcSend` reads it
            /// `lb`; `ST_SEND_DRY` / `ST_SEND_WET` / `ST_SEND_FX` of `snd_fx.rs`).
            pub send_level: i8,
        0x03 =>
            /// +0x3: padding (no access in the ports).
            pub pad_03: u8,
        0x04 =>
            /// +0x4: `SND_SetFx`'s `rec_b` (`sw`): kind 4 the bus data (`S_FX_BUS_DATA`, `lw`),
            /// kind 0x100 a guest pointer to the IOP effect parameters (`IOP_PARAM_PTR`), kind 8
            /// the reverb depth (its low byte read, `lbu` at +0x224: [`FxRecord::data_lo`]).
            pub data: u32,
        0x08 =>
            /// +0x8: `SND_SetFx`'s `rec_c` (`sw`): kind 8 the reverb delay (its low byte read,
            /// `lbu` at +0x228: [`FxRecord::param_lo`]).
            pub param: u32,
        0x0c =>
            /// +0xc: the pan pair `SND_SetFxVolume` copies (kind 8: `FX_BUS_PAN`, the left and
            /// right gains `SND_SetSpuFxVolume` reads).
            pub pan: [FpuF32; 2],
    }
}

impl FxRecord {
    /// The low byte of [`data`](Self::data) (`lbu` at +4: kind 8's reverb depth,
    /// `ST_REVERB_DEPTH`).
    pub fn data_lo(&self) -> u8 {
        self.data as u8
    }

    /// The low byte of [`param`](Self::param) (`lbu` at +8: kind 8's reverb delay,
    /// `ST_REVERB_DELAY`).
    pub fn param_lo(&self) -> u8 {
        self.param as u8
    }
}

record! {
    /// One speaker of a speaker layout (`sndgs + 0x238`, retail-only).
    pub struct SpeakerSlot: 0x4 {
        0x00 =>
            /// +0: the angle offset added to a voice's angle (`lh` in the gain-table path,
            /// `lhu` in the smooth path: take `angle as u16` there).
            pub angle: i16,
        0x02 =>
            /// +2: the level the voice's outputs are scaled by, over 32767 (`lh`).
            pub level: i16,
    }
}

/// The driver-state scalars: `sndgs` +0x174 .. +0x338 (the settings before it are
/// `crate::snd_state`'s) without the two table pointers and the heap pointer
/// ([`addr::DRIVER_EXCLUDED`]: +0x1f0 `chan`, +0x1f4 `banklist`, +0x234 `mm`), and the small
/// SND globals around `sndgs` ([`addr`]).
///
/// Guest code outside the SND files still reads some of these words, so they keep their guest
/// copy until those readers are native: the lock depth (+0x176) and the two lock hooks
/// (`ssx3-game-fe` `audio_lock_support`), the update tick (+0x1c0, the VBlank handler in
/// `ssx3-game` `bx/handlers.rs`), the update period (+0x1c4, written by `kernel.rs`
/// `SND_IopInit`), the lock depth and audio tick (+0x176, +0x180, read by `kernel.rs`), the
/// MIDI restore hook (+0x1e8, `ealib.rs`), the stream restore hook (+0x1ec, `sndstrm.rs`), the
/// user-data callbacks (+0x179, +0x1c8, `sndstrm.rs`, `snd_dsp.rs`), the resampler mode
/// (+0x17a, `snd/mixer.rs`), the profile hooks and the server tick (+0x328 .. +0x330,
/// `snd_ee.rs`).
///
/// `Default` is the state the image starts with: everything 0 (bss) but the two lock hooks,
/// which the image initialises to `DefaultMutexLockFn` / `DefaultMutexUnlockFn`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Driver {
    /// +0x174: `installed` (`lb`): set by `SND_Init`, cleared by `SND_Shutdown`.
    pub installed: i8,
    /// +0x175: `mastervol`: 0..127 (`lb`; `SND_Init` 0x7f; `S_ABORT` in `snd.rs`, misnamed).
    pub master_volume: i8,
    /// +0x176: `incritical`: the lock depth (`lbu`, wraps).
    pub lock_depth: u8,
    /// +0x177: `numserverclients100hz`: the used entries of
    /// [`tick_callbacks`](Self::tick_callbacks) (`lb` for the slot, `lbu` + 1 for the count).
    pub tick_callback_count: i8,
    /// +0x178: `numserverclients`: the used entries of
    /// [`service_callbacks`](Self::service_callbacks) (`lb`).
    pub service_callback_count: i8,
    /// +0x179: `numuserdataclients`: the used entries of
    /// [`event_callbacks`](Self::event_callbacks) (`lb`).
    pub event_callback_count: i8,
    /// +0x17a: `cputypes`: the resampler mode handed to the decoders (`lbu`, `D_0050AA62`).
    pub resample_mode: u8,
    /// +0x17b: alignment (no access in the ports).
    pub pad_17b: [u8; 3],
    /// +0x17e: `voicestotal`: the channel count (`lh`).
    pub channel_count: i16,
    /// +0x180: `audiotick`: the 100 Hz tick counter (`lw`; compared unsigned by `SND_Service`,
    /// signed by `kernel.rs`).
    pub audio_tick: u32,
    /// +0x184: `serverclient100hz[6]`: guest functions called every tick.
    pub tick_callbacks: [u32; 6],
    /// +0x19c: `serverclient[6]`: guest functions called every service.
    pub service_callbacks: [u32; 6],
    /// +0x1b4: `variabletimerclients`: guest address of the first change-callback node
    /// (`{next, ?, fn, arg}`), or 0.
    pub change_callbacks: u32,
    /// +0x1b8: unknown (no access in the ports).
    pub unk_1b8: [u32; 2],
    /// +0x1c0: `updatetick`: counts sound updates (the VBlank handler or the driver thread;
    /// `S_TICKS` in `snd_ee.rs`, `ST_CHANGE_COUNT`).
    pub update_tick: u32,
    /// +0x1c4: the update period in ms (16.68 / 20 / 10.67; written by `SND_IopInit`).
    pub update_period_ms: FpuF32,
    /// +0x1c8: `userdataclient[4]`: guest functions given each user-data message.
    pub event_callbacks: [u32; 4],
    /// +0x1d8: `restorehook1..3`: guest functions `SND_Shutdown` calls first (none set in the
    /// game).
    pub restore_hooks: [u32; 3],
    /// +0x1e4: `bankremove`: `SND_BankRemove` once a bank was added (guest function).
    pub bank_remove_hook: u32,
    /// +0x1e8: `midirestore` (guest function, `D_0050AAD0`).
    pub midi_restore_hook: u32,
    /// +0x1ec: `streamrestore` (guest function, `D_0050AAD4`).
    pub stream_restore_hook: u32,
    /// +0x1f8: the effect-bus records of the render kinds 4, 0x100 and 8, in that order
    /// ([`Driver::fx_index`]).
    pub fx: [FxRecord; 3],
    /// +0x238: the speaker layouts (seven of six speakers, 0x18 bytes each): layout `l`,
    /// speaker `i` is the old `0x50ab20 + l * 0x18 + i * 4`.
    pub speaker_layouts: [[SpeakerSlot; 6]; 7],
    /// +0x2e0: `srcchancfg3d[6][6]`: row `n - 1` holds the angles of the `n` channels of an
    /// `n`-channel source (`lhu`; `ST_LAYOUT_TABLE`, `CHAN_ROWS`; `S_MIXER_CONFIG` /
    /// `S_MIXER_CONFIG_END` are `[1][0]` / `[1][1]`; `sndgs + 0x2e0 + r * 0xc + 2 * k` is
    /// `[r][k]`).
    pub azimuths: [[u16; 6]; 6],
    /// +0x328: `profileenter`: guest function the driver thread calls before a tick, or 0
    /// (`S_HOOK_A`).
    pub profile_enter: u32,
    /// +0x32c: `profileleave`: guest function called after it, or 0 (`S_HOOK_B`).
    pub profile_leave: u32,
    /// +0x330: `servertick`: counts service calls (reset on a new rate); published to the IOP
    /// as the tag word (`S_TAG_WORD`, `ST_SERVICE_CALLS`; `S_CHANNELS_AUX` in `snd.rs`,
    /// misnamed).
    pub server_tick: u32,
    /// +0x334: `currenttimerhz`: the service rate (`lh`, compared with the whole rate
    /// register; the C++ says unsigned, the port loads it signed).
    pub timer_hz: i16,
    /// +0x336: tail padding (no access in the ports).
    pub pad_336: [u8; 2],

    /// 0x50ac20: `sndvoicereserved[6]` (`lh`): the voices `SND_AllocVoices` selected
    /// (`RESERVED_VOICES`, `k::SELECTED`). The four bytes after it (0x50ac2c) are unused.
    pub reserved_voices: [i16; 6],
    /// 0x50ac30: `sndaztospkr_buf`: guest address of the pan table block, or 0.
    pub pan_buffer: u32,
    /// 0x50ac38: `sndaztospkr[6]`: guest addresses of the pan table rows (a `u8` level per
    /// angle step), one per output channel.
    pub pan_rows: [u32; 6],
    /// 0x50ac50: `SNDIrandseed[6]`: the random generator's words.
    pub random: [u32; 6],
    /// 0x44c45c: `gotcaps`: 1 once `SND_GetConfig` loaded the defaults.
    pub got_caps: u32,
    /// 0x44c460: the cached output caps.
    pub caps: u32,
    /// 0x44c464: `systaskadded`: 1 once the exit task is added.
    pub systask_added: u32,
    /// 0x44c468: `lastTick`: the [`update_tick`](Self::update_tick) the change callbacks last
    /// ran at (`CHANGE_SEEN`).
    pub change_seen: u32,
    /// 0x44c46c: `gMutexLockFn`: guest function `SND_Lock` calls (and the EE thread pass before
    /// the mix, `PRE_MIX_HOOK`).
    pub lock_hook: u32,
    /// 0x44c470: `gMutexUnlockFn`: guest function `SND_Unlock` calls (and the EE thread pass
    /// last, `LAST_HOOK`).
    pub unlock_hook: u32,
    /// 0x44c478: `lasthandle`: the handle serial, in steps of 0x100 (`k::SERIAL`).
    pub voice_serial: u32,
    /// 0x44c588: `freekey`: the patch-key serial (a byte; `HANDLE_SERIAL` in `snd.rs`,
    /// misnamed).
    pub patch_key_serial: u8,
}

impl Default for Driver {
    fn default() -> Self {
        Self {
            installed: 0,
            master_volume: 0,
            lock_depth: 0,
            tick_callback_count: 0,
            service_callback_count: 0,
            event_callback_count: 0,
            resample_mode: 0,
            pad_17b: [0; 3],
            channel_count: 0,
            audio_tick: 0,
            tick_callbacks: [0; 6],
            service_callbacks: [0; 6],
            change_callbacks: 0,
            unk_1b8: [0; 2],
            update_tick: 0,
            update_period_ms: FpuF32::ZERO,
            event_callbacks: [0; 4],
            restore_hooks: [0; 3],
            bank_remove_hook: 0,
            midi_restore_hook: 0,
            stream_restore_hook: 0,
            fx: [FxRecord::default(); 3],
            speaker_layouts: [[SpeakerSlot::default(); 6]; 7],
            azimuths: [[0; 6]; 6],
            profile_enter: 0,
            profile_leave: 0,
            server_tick: 0,
            timer_hz: 0,
            pad_336: [0; 2],
            reserved_voices: [0; 6],
            pan_buffer: 0,
            pan_rows: [0; 6],
            random: [0; 6],
            got_caps: 0,
            caps: 0,
            systask_added: 0,
            change_seen: 0,
            lock_hook: addr::DEFAULT_LOCK_FN,
            unlock_hook: addr::DEFAULT_UNLOCK_FN,
            voice_serial: 0,
            patch_key_serial: 0,
        }
    }
}

/// `sndgs` offset of the driver region's first byte, and its length.
const REGION_BASE: usize = addr::DRIVER_FROM as usize;
const REGION_LEN: usize = (addr::DRIVER_TO - addr::DRIVER_FROM) as usize;

/// The codec of the driver region (`sndgs` offsets).
macro_rules! region {
    ($name:ident, { $( $off:literal => $field:ident : $ty:ty ),* $(,)? }) => {
        impl $name {
            /// Offset (from `sndgs`) and size of every field of the driver region, in order.
            pub const REGION_LAYOUT: &'static [(u32, u32)] =
                &[ $( ($off, <$ty as GuestField>::SIZE as u32) ),* ];

            /// Decode the region's fields from its bytes (`b[0]` is `sndgs + 0x174`).
            fn region_from_bytes(&mut self, b: &[u8]) {
                $( self.$field = <$ty as GuestField>::from_le(&b[$off - REGION_BASE..]); )*
            }

            /// Encode the region's fields; the excluded words stay 0.
            fn region_to_bytes(&self) -> [u8; REGION_LEN] {
                let mut out = [0u8; REGION_LEN];
                $( GuestField::to_le(&self.$field, &mut out[$off - REGION_BASE..]); )*
                out
            }
        }
    };
}

region!(Driver, {
    0x174 => installed: i8,
    0x175 => master_volume: i8,
    0x176 => lock_depth: u8,
    0x177 => tick_callback_count: i8,
    0x178 => service_callback_count: i8,
    0x179 => event_callback_count: i8,
    0x17a => resample_mode: u8,
    0x17b => pad_17b: [u8; 3],
    0x17e => channel_count: i16,
    0x180 => audio_tick: u32,
    0x184 => tick_callbacks: [u32; 6],
    0x19c => service_callbacks: [u32; 6],
    0x1b4 => change_callbacks: u32,
    0x1b8 => unk_1b8: [u32; 2],
    0x1c0 => update_tick: u32,
    0x1c4 => update_period_ms: FpuF32,
    0x1c8 => event_callbacks: [u32; 4],
    0x1d8 => restore_hooks: [u32; 3],
    0x1e4 => bank_remove_hook: u32,
    0x1e8 => midi_restore_hook: u32,
    0x1ec => stream_restore_hook: u32,
    0x1f8 => fx: [FxRecord; 3],
    0x238 => speaker_layouts: [[SpeakerSlot; 6]; 7],
    0x2e0 => azimuths: [[u16; 6]; 6],
    0x328 => profile_enter: u32,
    0x32c => profile_leave: u32,
    0x330 => server_tick: u32,
    0x334 => timer_hz: i16,
    0x336 => pad_336: [u8; 2],
});

impl Driver {
    /// Index into [`fx`](Self::fx) of the effect kind `flags & 0x71c` selects, as
    /// `SND_GetFxParams` does: 4 is 0, 0x100 is 1, 8 is 2; any other kind has no record.
    pub fn fx_index(flags: u32) -> Option<usize> {
        match flags & 0x71c {
            0x4 => Some(0),
            0x100 => Some(1),
            0x8 => Some(2),
            _ => None,
        }
    }

    /// The driver state from guest RAM (the region of `sndgs` and the globals), in the old
    /// layout. For tests and the transition (adopting the guest copy once).
    pub fn read(c: &mut Cpu) -> Driver {
        let mut d = Driver::default();
        let region = load(
            c,
            SNDGS + addr::DRIVER_FROM,
            addr::DRIVER_TO - addr::DRIVER_FROM,
        );
        d.region_from_bytes(&region);
        d.reserved_voices = GuestField::from_le(&load(c, addr::RESERVED_VOICES, 12));
        d.pan_buffer = c.lw(addr::PAN_BUFFER) as u32;
        d.pan_rows = GuestField::from_le(&load(c, addr::PAN_ROWS, 0x18));
        d.random = GuestField::from_le(&load(c, addr::RANDOM, 0x18));
        d.got_caps = c.lw(addr::GOT_CAPS) as u32;
        d.caps = c.lw(addr::CAPS) as u32;
        d.systask_added = c.lw(addr::SYSTASK_ADDED) as u32;
        d.change_seen = c.lw(addr::CHANGE_SEEN) as u32;
        d.lock_hook = c.lw(addr::LOCK_HOOK) as u32;
        d.unlock_hook = c.lw(addr::UNLOCK_HOOK) as u32;
        d.voice_serial = c.lw(addr::VOICE_SERIAL) as u32;
        d.patch_key_serial = c.lbu(addr::PATCH_KEY_SERIAL) as u8;
        d
    }

    /// Store the driver state into guest RAM at the old layout: every byte of the region but
    /// the excluded words ([`addr::DRIVER_EXCLUDED`]), and the globals' own bytes. For tests
    /// and the transition.
    pub fn write(&self, c: &mut Cpu) {
        let skip = addr::DRIVER_EXCLUDED.map(|off| off - addr::DRIVER_FROM);
        store(c, SNDGS + addr::DRIVER_FROM, &self.region_to_bytes(), &skip);
        let mut voices = [0u8; 12];
        self.reserved_voices.to_le(&mut voices);
        store(c, addr::RESERVED_VOICES, &voices, &[]);
        c.sw(addr::PAN_BUFFER, self.pan_buffer as u64);
        let mut words = [0u8; 0x18];
        self.pan_rows.to_le(&mut words);
        store(c, addr::PAN_ROWS, &words, &[]);
        self.random.to_le(&mut words);
        store(c, addr::RANDOM, &words, &[]);
        c.sw(addr::GOT_CAPS, self.got_caps as u64);
        c.sw(addr::CAPS, self.caps as u64);
        c.sw(addr::SYSTASK_ADDED, self.systask_added as u64);
        c.sw(addr::CHANGE_SEEN, self.change_seen as u64);
        c.sw(addr::LOCK_HOOK, self.lock_hook as u64);
        c.sw(addr::UNLOCK_HOOK, self.unlock_hook as u64);
        c.sw(addr::VOICE_SERIAL, self.voice_serial as u64);
        c.sb(addr::PATCH_KEY_SERIAL, self.patch_key_serial as u64);
    }
}

// --- The owner. ------------------------------------------------------------------------------

/// The SND library's channel layer state: the driver scalars, the channel table
/// (`sndgs.chan`, [`Driver::channel_count`] records) and the bank table (`sndgs.banklist`,
/// `maxbanks` slots).
///
/// It lives in `c.state::<SndState>()` ([`snd`]). Borrow it briefly: never hold the borrow
/// across a call that can reach game code, a guest callback (`gcall` of a hook, a tick or
/// service callback, a user-data client) or another SND entry point that borrows it again;
/// copy what you need out (the records are `Copy`), make the call, borrow again.
///
/// `Default` is the state before `SND_Init`: no channels, no banks, the image's driver values.
/// Indices are the old ones: channel `i` is the voice `i` (`SND_HandleToChannel`'s result),
/// bank `b` is the bank handle.
#[derive(Default)]
pub struct SndState {
    /// The driver scalars and globals.
    pub driver: Driver,
    /// The channel table, one per voice.
    pub channels: Vec<Channel>,
    /// The bank table, one per bank handle.
    pub banks: Vec<BankSlot>,
}

/// The machine's [`SndState`].
pub fn snd(c: &mut Cpu) -> &mut SndState {
    c.state::<SndState>()
}

/* The old offset constants and the fields they name, by file (the SND files the channel-layer
   writers rewrite, then the other readers). `ch.` is a `Channel`, `d.` the `Driver`, `b.` a
   `BankSlot`. Constants of the settings (`sndgs` below +0x174: `ST_COUNT_A/B`, `ST_EE_RATE`,
   `S_MAX_BANKS`, `S_STEAL_EQUAL`, `ST_GROUP_COUNT`, ...) are `crate::snd_state`'s and are not
   listed.

   snd.rs (first block, lines ~109-215 and ~1336-1415)
     CH_SIZE 0x8c              CHANNEL_SIZE
     CH_VOICES 0x04            ch.voices (CH_VOICES + 2*i = voices[i]; + 10 = voices[5])
     CH_ANGLE 0x1c             ch.azimuth
     CH_PITCH 0x20             ch.sample_rate (misnamed)
     CH_VOICE_COUNT 0x23       ch.voice_count
     CH_FLAGS 0x24             ch.render_flags
     CH_STOP 0x28              ch.master (misnamed)
     CH_SWEEP_STEP 0x30        ch.fade_step
     CH_SWEEP_TARGET 0x34      ch.fade_target
     CH_SWEEP 0x38             ch.volume
     CH_ENV_STEP 0x3c          ch.env_step
     CH_ENV_LEVEL 0x40         ch.env_level
     CH_ENV_TICKS 0x44         ch.env_ticks
     CH_VOLUME 0x48            ch.final_volume
     CH_VOICE_ANGLES 0x50      ch.voice_azimuths
     CH_ENV_SEGMENTS 0x5c      ch.env_segments
     CH_ENV_SEGMENT 0x5d       ch.env_segment
     CH_PAN 0x5f               ch.dry_level
     CH_SEND 0x62              ch.fx_send / ch.fx_send(bus) (ch + 2*slot + CH_SEND)
     CH_VOL_LFO_LEN 0x65       ch.vol_lfo_len
     CH_PITCH_LFO_LEN 0x66     ch.pitch_lfo_len
     CH_VOL_LFO_POS 0x67       ch.vol_lfo_pos
     CH_PITCH_LFO_POS 0x68     ch.pitch_lfo_pos
     CH_ALLOCATED 0x69         ch.status
     CH_ENV_TABLE 0x6c         ch.envelope
     CH_VOL_LFO 0x78           ch.vol_lfo
     CH_PITCH_LFO 0x7c         ch.pitch_lfo
     CH_PITCH_CACHE 0x86       ch.pitch_cache
     CH_PITCH_SCALE 0x8a       ch.final_pitch
     CH_EE_PARAM 0x14          ch.frames
     CH_SERIAL 0x26            ch.patch_key
     CH_SHORT_VOLUME 0x3a      ch.volume_hi()
     CH_FX_ENABLE 0x5f         ch.dry_level
     sends + 0x60 / + 0x61     ch.prog_fx_level(slot) / ch.fx_send_level(slot)
                               (channel_calc_send: sends = ch + slot)
     STATE 0x50a8e8            SNDGS
     HEAP_PTR, ST_HEAP 0x234   excluded (heap header pointer)
     RAND 0x50ac50             d.random
     FX_BUS 0x50ab08           d.fx[2] (kind 8); FX_BUS + 0xc / + 0x10 = d.fx[2].pan[0] / [1]
     LAYOUTS 0x50ab20          d.speaker_layouts (LAYOUTS + l*0x18 + i*4 = [l][i].angle)
     LAYOUT_LEVELS             d.speaker_layouts[l][i].level
     ST_INSTALLED 0x174        d.installed
     ST_TICK_CBS 0x177         d.tick_callback_count
     ST_EVENT_CBS 0x179        d.event_callback_count
     ST_CHANNEL_COUNT 0x17e    d.channel_count
     ST_TICKS 0x180            d.audio_tick
     ST_TICK_CB_TABLE 0x184    d.tick_callbacks
     ST_EVENT_CB_TABLE 0x1c8   d.event_callbacks
     ST_CHANNELS 0x1f0         excluded: SndState::channels
     ST_REVERB_DEPTH 0x224     d.fx[2].data_lo()
     ST_REVERB_DELAY 0x228     d.fx[2].param_lo()
     RESERVED_VOICES 0x50ac20  d.reserved_voices
     PAN_TABLES 0x50ac38       d.pan_rows
     CHANGE_SEEN 0x44c468      d.change_seen
     HANDLE_SERIAL 0x44c588    d.patch_key_serial (misnamed: the patch-key serial)
     BANKS 0x50aadc            excluded: SndState::banks (the table pointer)
     FX_RECORD_4 0x50aae0      d.fx[0]
     FX_RECORD_100 0x50aaf4    d.fx[1]
     ST_SERVICE_COUNT 0x178    d.service_callback_count
     ST_SERVICE_FNS 0x19c      d.service_callbacks
     ST_CHANGE_LIST 0x1b4      d.change_callbacks
     ST_CHANGE_COUNT 0x1c0     d.update_tick
     ST_LAYOUT_TABLE 0x2e0     d.azimuths (+ row*0xc + 2*k = [row][k])
     STATE + 0x2f8 .. 0x326    d.azimuths[(off - 0x2e0) / 0xc][((off - 0x2e0) % 0xc) / 2]
                               (SND_Init's speaker angles)
   snd.rs, mod k (~2709)
     SELECTED 0x50ac20         d.reserved_voices
     SERIAL 0x44c478           d.voice_serial
     CAPS_SEEN 0x44c45c        d.got_caps
     CAPS 0x44c460             d.caps
     SYSTASK_ADDED 0x44c464    d.systask_added
     S_BANK_REMOVE 0x1e4       d.bank_remove_hook
     S_BANKS 0x1f4             excluded: SndState::banks
     S_MIXER_CONFIG 0x2ec      d.azimuths[1][0]
     S_MIXER_CONFIG_END 0x2ee  d.azimuths[1][1]
     S_CHANNELS_AUX 0x330      d.server_tick (misnamed)
     S_ABORT 0x175             d.master_volume (misnamed)
     CH_HANDLE 0x00            ch.handle
     CH_PATNUM 0x10            ch.patch_num
     CH_BANK 0x12              ch.bank
     CH_FRAMES 0x14            ch.frames
     CH_SUSTAIN_END 0x18       ch.sustain_end
     CH_AZIMUTH 0x1c           ch.azimuth
     CH_ELEVATION 0x1e         ch.elevation
     CH_SAMPLE_RATE 0x20       ch.sample_rate
     CH_SAMPLE_REP 0x22        ch.sample_rep
     CH_PRIORITY 0x2a          ch.priority
     CH_BUILTIN_VOL 0x2b       ch.builtin_vol
     CH_MASTER 0x28            ch.master
     CH_TICK 0x2c              ch.start_tick
     CH_PATCH_KEY 0x26         ch.patch_key
     CH_PATCH_MASTER 0x27      ch.patch_master
     CH_PROGRAMMED_VOL 0x38    ch.volume
     CH_FADE 0x30              ch.fade_step
     CH_BUILTIN_AZIMUTH 0x4c   ch.builtin_azimuth
     CH_PROG_FX 0x60           ch.prog_fx_level
     CH_FX_SEND 0x61           ch.fx_send_level
     CH_PITCH_BEND 0x64        ch.pitch_bend
     CH_VOL_TABLE 0x70         ch.vol_table
     CH_BEND_TABLE 0x74        ch.bend_table
     CH_TIME_MULT 0x6a         ch.time_mult
     CH_RELEASE_ENV 0x5e       ch.release_segment
     CH_PITCH_LFO_DEPTH 0x80   ch.pitch_lfo_depth
     CH_BEND_RANGE 0x82        ch.bend_range
     CH_DETUNE 0x84            ch.detune
     CH_PROG_PITCH 0x88        ch.prog_pitch
     BE_HDR 0x0                b.header
     BE_IOP_DATA 0x4           b.iop_data
     BE_SPU_DATA 0x8           b.spu_data
     BE_LOCKED 0xc             b.locked
     (B_*, H_*, N_* are the bank image, patch header and play options: guest data, not here.)
   snd.rs, mod k4 (~4335)
     PAN_BASE 0x50ac30         d.pan_buffer
     S_MASTER_VOLUME 0x175     d.master_volume
     S_FX_BUS_TYPE 0x1f8       d.fx[0].mode
     S_FX_BUS_DATA 0x1fc       d.fx[0].data

   snd_handles.rs
     ST_INSTALLED 0x174        d.installed
     ST_MASTER_VOLUME 0x175    d.master_volume
     ST_CHANNEL_COUNT 0x17e    d.channel_count
     ST_TICKS 0x180            d.audio_tick
     ST_CHANNELS 0x1f0         excluded: SndState::channels
     ST_SERVICE_CALLS 0x330    d.server_tick
     ST_SERVICE_RATE 0x334     d.timer_hz
     CH_SIZE 0x8c              CHANNEL_SIZE
     CH_HANDLE 0x00            ch.handle
     CH_AZIMUTH 0x1c           ch.azimuth
     CH_ELEVATION 0x1e         ch.elevation
     CH_GROUP 0x26             ch.patch_key
     CH_GROUP_MASTER 0x27      ch.patch_master
     CH_PATCH_VOLUME 0x2b      ch.builtin_vol
     CH_RELEASE_TICK 0x2c      ch.start_tick
     CH_SET_VOLUME 0x3a        ch.volume_hi()
     CH_ENVELOPE_LEVEL 0x42    ch.env_level_hi()
     CH_VOLUME 0x48            ch.final_volume
     CH_PATCH_AZIMUTH 0x4c     ch.builtin_azimuth
     CH_BEND 0x64              ch.pitch_bend
     CH_VOLUME_LFO_POS 0x67    ch.vol_lfo_pos
     CH_PITCH_LFO_POS 0x68     ch.pitch_lfo_pos
     CH_ALLOCATED 0x69         ch.status
     CH_VOLUME_TABLE 0x70      ch.vol_table
     CH_BEND_TABLE 0x74        ch.bend_table
     CH_VOLUME_LFO 0x78        ch.vol_lfo
     CH_PITCH_LFO 0x7c         ch.pitch_lfo
     CH_PITCH_LFO_DEPTH 0x80   ch.pitch_lfo_depth
     CH_BEND_RANGE 0x82        ch.bend_range
     CH_DETUNE 0x84            ch.detune
     CH_PITCH_CACHE 0x86       ch.pitch_cache
     CH_SET_PITCH 0x88         ch.prog_pitch
     CH_PITCH 0x8a             ch.final_pitch
     ALLOCATED_FREE/PLAYING/WAITING   Channel::STATUS_FREE/PLAYING/WAITING

   snd_chan.rs
     ST_INSTALLED 0x174        d.installed
     ST_HOOK1/2/3 0x1d8..0x1e0 d.restore_hooks[0..3]
     ST_BANK_REMOVE 0x1e4      d.bank_remove_hook
     ST_MIDI_RESTORE 0x1e8     d.midi_restore_hook
     ST_STREAM_RESTORE 0x1ec   d.stream_restore_hook
     ST_CHANNELS 0x1f0         excluded: SndState::channels
     ST_BANK_LIST 0x1f4        excluded: SndState::banks
     PAN_TABLE_PTR 0x50ac30    d.pan_buffer
     CHAN_ROWS 0x50abc8        d.azimuths (+ (count-1)*0xc + 2*t = [count-1][t])
     CH_SIZE 0x8c              CHANNEL_SIZE
     CH_VOICES 0x04            ch.voices
     CH_FLAGS 0x24             ch.render_flags
     CH_VOICE_COUNT 0x23       ch.voice_count
     CH_BEND 0x64              ch.pitch_bend
     CH_PARAM6A 0x6a           ch.time_mult
     CH_BEND_RANGE 0x82        ch.bend_range
     CH_PITCH_CACHE 0x86       ch.pitch_cache

   snd_util.rs
     ST_INSTALLED 0x174        d.installed
     ST_SERVICE_CBS 0x178      d.service_callback_count
     ST_EVENT_CBS 0x179        d.event_callback_count
     ST_CHANNEL_COUNT 0x17e    d.channel_count
     ST_SERVICE_TABLE 0x19c    d.service_callbacks
     ST_EVENT_TABLE 0x1c8      d.event_callbacks
     ST_CHANNELS 0x1f0         excluded: SndState::channels
     ST_BANKS 0x1f4            excluded: SndState::banks
     HEAP_RECORD_PTR 0x50ab1c  excluded (heap header pointer, sndgs + 0x234)
     MIDI_STATE_WORD 0x50aad0  d.midi_restore_hook
     CH_SIZE 0x8c              CHANNEL_SIZE
     CH_BANK 0x12              ch.bank
     CH_END 0x14               ch.frames (as i32)
     CH_PLAYING 0x18           ch.sustain_end
     CH_PITCH 0x20             ch.sample_rate (misnamed)
     CH_ENV_STEP 0x3c          ch.env_step
     CH_ENV_LEVEL 0x40         ch.env_level
     CH_ENV_TICKS 0x44         ch.env_ticks
     CH_ENV_SEGMENT 0x5d       ch.env_segment
     CH_RELEASE_SEGMENT 0x5e   ch.release_segment
     CH_SENDS 0x61             ch.fx_send_level(send) / set_fx_send_level (ch + send + CH_SENDS)
     CH_RATE 0x6a              ch.time_mult
     CH_ENV_TABLE 0x6c         ch.envelope
     CH_PITCH_SCALE 0x8a       ch.final_pitch

   snd_lookup.rs
     ST_BANKS 0x1f4            excluded: SndState::banks
     BANK_SLOT_SIZE 0x10       BANK_SLOT_SIZE
     BANK_SLOT_LOCKED 0x0c     b.locked
     (BANK_PATCH_COUNT, BANK_SIZE, BANK_PATCHES are the bank image header: guest data.
      ST_BANK_COUNT 0x28, ST_STREAM_COUNT 0x46 are settings.)

   snd_fx.rs
     ST_CHANNEL_COUNT 0x17e    d.channel_count
     ST_TICKS 0x180            d.audio_tick
     ST_CHANNELS 0x1f0         excluded: SndState::channels
     ST_SEND_DRY 0x1fa         d.fx[0].send_level  } STATE + bus*0x14 + these: record
     ST_SEND_WET 0x20e         d.fx[1].send_level  } (0 + bus), (1 + bus), (2 + bus) for
     ST_SEND_FX 0x222          d.fx[2].send_level  } bus 0; a later bus is not modelled
     FX_BUS_PAN 0x50ab14       d.fx[2].pan (+ bus*0x14: bus 0 only)
     IOP_PARAM_PTR 0x50aaf8    d.fx[1].data
     LAYOUTS 0x50ab20          d.speaker_layouts (SND_IopInitDefaults copies 7 records)
     FX_KINDS 0x1f8            not an offset: the bus-kind bit mask of the flags
     CH_SIZE 0x8c              CHANNEL_SIZE
     CH_SENDS 0x61             ch.fx_send_level(bus) (chan + bus + CH_SENDS)
     CH_FX_ENABLE 0x5f         ch.dry_level

   snd_memory.rs
     HEAP_PTR 0x50ab1c         excluded (heap header pointer, sndgs + 0x234)

   snd_ee.rs (not a channel-layer file; the fields are the driver's)
     S_TICKS 0x1c0             d.update_tick
     S_HOOK_A 0x328            d.profile_enter
     S_HOOK_B 0x32c            d.profile_leave
     S_TAG_WORD 0x330          d.server_tick
     PRE_MIX_HOOK 0x44c46c     d.lock_hook
     LAST_HOOK 0x44c470        d.unlock_hook

   snd_dsp.rs
     EVENT_HANDLER_COUNT 0x179 d.event_callback_count
     EVENT_HANDLERS 0x1c8      d.event_callbacks

   snd/mixer.rs
     RESAMPLE_MODE 0x50aa62    d.resample_mode
     S_CHANNELS 0x1f0          excluded: SndState::channels
     CHANNEL_SIZE 0x8c         CHANNEL_SIZE
     CH_SUBVOICES 0x6          ch.sub_voices()
     CH_MASTER 0x28            ch.master

   sndstrm.rs (SNDPKTPLAY_start's voice record writes)
     SND_CALLBACK_COUNT 0x179  d.event_callback_count
     SND_CALLBACKS 0x1c8       d.event_callbacks
     SND_VOICES 0x1f0          excluded: SndState::channels
     SERVICE_CLIENT_FLAG 0x50aad4   d.stream_restore_hook
     VC_VOICES 0x04            ch.voices
     VC_BHANDLE 0x12           ch.bank
     VC_FRAMES 0x14            ch.frames
     VC_SUSTAINEND 0x18        ch.sustain_end
     VC_AZIMUTH 0x1c           ch.azimuth
     VC_SAMPLERATE 0x20        ch.sample_rate
     VC_SAMPLEREP 0x22         ch.sample_rep
     VC_NUMCHAN 0x23           ch.voice_count
     VC_RENDERMODE 0x24        ch.render_flags
     VC_ISMASTER 0x26 (+1)     ch.patch_key (+1: ch.patch_master) (misnamed)
     VC_BUILTINVOL 0x2b        ch.builtin_vol
     VC_PATCHKEY 0x30          ch.fade_step (misnamed)
     VC_PROGRAMMEDVOL 0x38     ch.volume
     VC_ENVPERTICK 0x3c        ch.env_step
     VC_ENVVOL 0x40            ch.env_level
     VC_ENVDURATION 0x44       ch.env_ticks
     VC_FADE 0x4c              ch.builtin_azimuth (misnamed)
     VC_AZIMUTH_OFFSETS 0x50   ch.voice_azimuths
     VC_NUMENVELOPES 0x5c      ch.env_segments
     VC_CURENVELOPE 0x5d (+1)  ch.env_segment (+1: ch.release_segment)
     VC_DRYLEVEL 0x5f          ch.dry_level
     VC_FXLEVEL 0x60           ch.prog_fx_level
     VC_FXSENDLEVEL 0x61       ch.fx_send_level
     VC_PITCHBEND 0x64         ch.pitch_bend
     VC_TABLES 0x6c + 4*i      ch.envelope, vol_table, bend_table, vol_lfo, pitch_lfo
     VC_BENDRANGE 0x82         ch.bend_range
     VC_INITIALDETUNE 0x84     ch.detune
     VC_DETUNEPITCH 0x86       ch.pitch_cache
     VC_PROGPITCH 0x88         ch.prog_pitch

   Outside ssx3-game-sys/src/snd*:
     ealib.rs MIDI_RESTORE_HOOK 0x50aad0        d.midi_restore_hook
     kernel.rs g + 0x176 / 0x180 / 0x1c4        d.lock_depth / d.audio_tick / d.update_period_ms
     ssx3-game bx/handlers.rs 0x50a8e8 + 0x1c0  d.update_tick
     ssx3-game-fe audio_lock_support.rs SND_LOCK_HOOK 0x44c46c, SND_UNLOCK_HOOK 0x44c470,
       SND_LOCK_DEPTH sndgs + 0x176             d.lock_hook, d.unlock_hook, d.lock_depth
*/

/// The guest bytes this state replaced, owned in guard builds (`ssx3_ee_rt::guard`): a raw
/// access to one of them is a stale read or a lost write. Called by `SND_Init`.
pub fn guard_moved_ranges(c: &mut Cpu) {
    if !ssx3_ee_rt::guard::ENABLED {
        return;
    }
    const RANGES: [(u32, u32); 7] = [
        // The driver scalars of `sndgs`, around the two table pointers and the heap pointer.
        (crate::snd_state::SNDGS + 0x174, 0x1f0 - 0x174),
        (crate::snd_state::SNDGS + 0x1f8, 0x234 - 0x1f8),
        (crate::snd_state::SNDGS + 0x238, 0x338 - 0x238),
        // The reserved voices, the pan buffer and rows, the random generator.
        (0x0050_ac20, 0x0c),
        (0x0050_ac30, 0x0050_ac68 - 0x0050_ac30),
        // The capability, task, change and hook globals, and the two serials.
        (0x0044_c45c, 0x0044_c474 - 0x0044_c45c),
        (0x0044_c478, 4),
    ];
    for (at, len) in RANGES {
        c.bus.guard.own(at, len, true);
    }
    c.bus.guard.own(0x0044_c588, 1, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A byte of a hashed image: different for every address and salt.
    fn hash(at: u32, salt: u32) -> u8 {
        ((at ^ salt.wrapping_mul(0x85eb_ca6b)).wrapping_mul(0x9e37_79b1) >> 24) as u8
    }

    fn fill(c: &mut Cpu, at: u32, len: u32, salt: u32) {
        for i in 0..len {
            c.bus.write8(at + i, hash(at + i, salt));
        }
    }

    fn bytes(c: &mut Cpu, at: u32, len: u32) -> Vec<u8> {
        (0..len).map(|i| c.bus.read8(at + i)).collect()
    }

    /// The fields tile `from .. to` exactly, but for the `holes` (offset, size).
    fn tiles(layout: &[(u32, u32)], from: u32, to: u32, holes: &[(u32, u32)]) {
        let mut spans: Vec<(u32, u32)> = layout.iter().chain(holes).copied().collect();
        spans.sort();
        let mut at = from;
        for (off, size) in spans {
            assert_eq!(off, at, "a gap or an overlap at {at:#x}");
            at = off + size;
        }
        assert_eq!(at, to, "the fields end at {at:#x}");
    }

    #[test]
    fn layouts_tile_their_records() {
        tiles(Channel::LAYOUT, 0, CHANNEL_SIZE, &[]);
        tiles(BankSlot::LAYOUT, 0, BANK_SLOT_SIZE, &[]);
        tiles(FxRecord::LAYOUT, 0, FxRecord::SIZE, &[]);
        tiles(SpeakerSlot::LAYOUT, 0, SpeakerSlot::SIZE, &[]);
        let holes = addr::DRIVER_EXCLUDED.map(|off| (off, 4));
        tiles(
            Driver::REGION_LAYOUT,
            addr::DRIVER_FROM,
            addr::DRIVER_TO,
            &holes,
        );
        assert_eq!(Channel::SIZE, CHANNEL_SIZE);
        assert_eq!(BankSlot::SIZE, BANK_SLOT_SIZE);
    }

    #[test]
    fn a_channel_round_trips_every_byte() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        fill(&mut c, AT, CHANNEL_SIZE, 1);
        let ch = Channel::read(&mut c, AT);
        let mut d = Cpu::detached();
        fill(&mut d, AT, CHANNEL_SIZE, 2);
        ch.write(&mut d, AT);
        assert_eq!(
            bytes(&mut d, AT, CHANNEL_SIZE),
            bytes(&mut c, AT, CHANNEL_SIZE)
        );
        assert_eq!(Channel::from_bytes(&ch.to_bytes()), ch);

        assert_eq!(ch.handle, c.bus.read32(AT) as i32);
        assert_eq!(ch.voices[5], c.bus.read16(AT + 0xe) as i16);
        assert_eq!(ch.master, c.bus.read16(AT + 0x28) as i16);
        assert_eq!(ch.final_volume, FpuF32(c.bus.read32(AT + 0x48)));
        assert_eq!(ch.status, c.bus.read8(AT + 0x69) as i8);
        assert_eq!(ch.final_pitch, c.bus.read16(AT + 0x8a));
        for (k, v) in ch.sub_voices().iter().enumerate() {
            assert_eq!(*v, c.bus.read16(AT + 6 + 2 * k as u32) as i16);
        }
        assert_eq!(ch.volume_hi(), c.bus.read16(AT + 0x3a) as i16);
        assert_eq!(ch.env_level_hi(), c.bus.read16(AT + 0x42) as i16);
    }

    #[test]
    fn bus_indexed_sends_read_the_old_offsets() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        fill(&mut c, AT, CHANNEL_SIZE, 3);
        let mut ch = Channel::read(&mut c, AT);
        for bus in 0..4u32 {
            assert_eq!(ch.prog_fx_level(bus), c.bus.read8(AT + 0x60 + bus) as i8);
            assert_eq!(ch.fx_send_level(bus), c.bus.read8(AT + 0x61 + bus) as i8);
            assert_eq!(ch.fx_send(bus), c.bus.read16(AT + 0x62 + 2 * bus) as i16);
        }
        // Bus 1's send level is the low byte of `fxsend[0]`; bus 1's send is `pitchbend` and
        // `vollfolength`.
        ch.set_fx_send_level(1, -2);
        assert_eq!((ch.fx_send as u16) & 0xff, 0xfe);
        ch.set_fx_send(1, 0x1234);
        assert_eq!((ch.pitch_bend, ch.vol_lfo_len), (0x34, 0x12));
        ch.set_fx_send(0, -5);
        assert_eq!(ch.half(0x62), (-5i16) as u16);
        ch.set_byte(0x48, 0x80);
        assert_eq!(ch.final_volume.0 & 0xff, 0x80);
    }

    #[test]
    fn a_bank_slot_round_trips_every_byte() {
        const AT: u32 = 0x0010_0040;
        let mut c = Cpu::detached();
        fill(&mut c, AT, 3 * BANK_SLOT_SIZE, 4);
        let slots = BankSlot::read_table(&mut c, AT, 3);
        let mut d = Cpu::detached();
        fill(&mut d, AT, 3 * BANK_SLOT_SIZE, 5);
        BankSlot::write_table(&mut d, AT, &slots);
        assert_eq!(
            bytes(&mut d, AT, 3 * BANK_SLOT_SIZE),
            bytes(&mut c, AT, 3 * BANK_SLOT_SIZE)
        );
        assert_eq!(slots[1].header, c.bus.read32(AT + 0x10));
        assert_eq!(slots[2].locked, c.bus.read8(AT + 0x2c) as i8);
    }

    #[test]
    fn the_driver_round_trips_its_bytes_and_leaves_the_rest() {
        // (start, length) of each span the test looks at, and the bytes the driver owns in it.
        let spans: [(u32, u32); 4] = [
            (
                SNDGS + addr::DRIVER_FROM,
                addr::DRIVER_TO - addr::DRIVER_FROM,
            ),
            (addr::RESERVED_VOICES, 0x48),
            (addr::GOT_CAPS, 0x20),
            (addr::PATCH_KEY_SERIAL, 4),
        ];
        let owned = |a: u32| -> bool {
            let region = SNDGS + addr::DRIVER_FROM..SNDGS + addr::DRIVER_TO;
            if region.contains(&a) {
                let off = (a - SNDGS) & !3;
                return !addr::DRIVER_EXCLUDED.contains(&off);
            }
            (addr::RESERVED_VOICES..addr::RESERVED_VOICES + 12).contains(&a)
                || (addr::PAN_BUFFER..addr::PAN_BUFFER + 4).contains(&a)
                || (addr::PAN_ROWS..addr::RANDOM + 0x18).contains(&a)
                || (addr::GOT_CAPS..addr::UNLOCK_HOOK + 4).contains(&a)
                || (addr::VOICE_SERIAL..addr::VOICE_SERIAL + 4).contains(&a)
                || a == addr::PATCH_KEY_SERIAL
        };
        let mut c = Cpu::detached();
        let mut d = Cpu::detached();
        for (at, len) in spans {
            fill(&mut c, at, len, 6);
            fill(&mut d, at, len, 7);
        }
        let drv = Driver::read(&mut c);
        drv.write(&mut d);
        for (at, len) in spans {
            for a in at..at + len {
                let want = if owned(a) { hash(a, 6) } else { hash(a, 7) };
                assert_eq!(d.bus.read8(a), want, "byte {a:#x}");
            }
        }
        assert_eq!(drv.channel_count, c.bus.read16(SNDGS + 0x17e) as i16);
        assert_eq!(drv.fx[2].pan[1], FpuF32(c.bus.read32(SNDGS + 0x230)));
        assert_eq!(drv.fx[2].data_lo(), c.bus.read8(SNDGS + 0x224));
        assert_eq!(
            drv.speaker_layouts[3][2].level,
            c.bus.read16(0x0050_ab20 + 0x48 + 10) as i16
        );
        assert_eq!(drv.azimuths[1][1], c.bus.read16(SNDGS + 0x2ee));
        assert_eq!(drv.timer_hz, c.bus.read16(SNDGS + 0x334) as i16);
        assert_eq!(drv.patch_key_serial, c.bus.read8(addr::PATCH_KEY_SERIAL));
    }

    #[test]
    fn the_default_driver_has_the_images_lock_hooks() {
        let d = Driver::default();
        assert_eq!((d.lock_hook, d.unlock_hook), (0x003b_5860, 0x003b_5880));
        assert_eq!(Driver::fx_index(0x8), Some(2));
        assert_eq!(Driver::fx_index(0x104), None);
        let mut c = Cpu::detached();
        assert!(snd(&mut c).channels.is_empty());
        assert_eq!(snd(&mut c).driver, d);
    }
}

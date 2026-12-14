//! `src/sound/streamsys.cpp`, native (`docs/plans/single-loop.md`, cluster n20, list
//! `list-n20-sound-streamsys-3`): the stream array, stream instance and sound controller
//! constructors, the default-parameter stream creation path and the small stream-instance
//! queries and setters.
//!
//! The objects stay in guest RAM where the register-level sound code still reads them, through
//! named offsets (the C++ field names from `sound/streaminstance.h`, `sound/streamsys.h` and
//! `sound/bankmonitor.h`):
//!
//! - `cStreamInstance` (StreamBuffer, 0x84 bytes): `+0` the stream buffer pointer, `+4` the
//!   external-buffer flag, `+8` the SND stream handle, `+0xc` the base volume byte, `+0x10` the
//!   volume-scale pointer, `+0x14` the big-file name buffer (96 bytes), `+0x74` the big-file
//!   decoder, `+0x7c` the memory type, `+0x80` the starvation counter.
//! - `cStreamSys` (StreamArray): `+0` its virtual-base pointer to the `cBankManager`,
//!   `+0xc` the embedded `cSoundSys` and `+0x14` the embedded `cBankManager` in an in-charge
//!   construction, `+0x1ec` the base manager pointer, `+4` the stream count and `+8` the
//!   stream-pointer table.
//! - `cController` (SSXAudioSystem): the bases at `+0x5728` (`cSoundSys`), `+0x5730`
//!   (`cBankManager`) and `+0x6200` (`cStreamSys`), the `cMusicSys` part at `+0x118` and the
//!   `cSpeechSys` part at `+0x5560`; its three vtables and the controller's vtable fields
//!   (`+0x5558`, `+0x571c`, `+0xc`, `+0x5720`).
//! - `cBankManager` (`+0x1d8` the `cBankMonitor`/`cSndPlayOpts` part; its `mInst` at `+0x1f4`,
//!   `mCurrent` at `+0x1f8`, `mPosition[4]` at `+0x1fc`, `mPosStatic` at `+0x20c`, `mBaseVol`
//!   at `+0x210`, `mVolControl` at `+0x214`; `cSndPlayOpts` `mDefault` at `+0x1dc`,
//!   `mCallback` at `+0x218`, and the pointer arrays at their `bank + 0x1d8 + offset` slots).
//!
//! Floats: the clamped volume products in `StreamBuffer_ctor_2` use `FpuF32` (`cvt.s.w`,
//! `mul.s`, `c.lt.s`/`c.le.s`, `cvt.w.s`) so the PS2 rounding, total-order compares and
//! truncation are exact. The `cvt.s.w` of the status words in `GetRequestPosition` and
//! `GetRequestLength` also use `FpuF32::from_i32`.
//!
//! Calls into every other function stay `gcall`s by address so the call logs match the old
//! bodies (same-unit calls included). Not reproduced on purpose: cycle charges, the guest stack
//! frames and their register saves, and the event delivery inside `StreamArray_ctor`'s clear
//! loop. The stack copies of the not-in-charge vtables in `StreamArray_ctor` and
//! `SSXAudioSystem_BaseCtor` are compatibility writes: g++ 2.95 stores pointers to them in the
//! object's vptr fields during construction; their addresses are reproduced at the old frame's
//! offset below `sp` (the content is written as the old body wrote it). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDSTRM_CREATE: u32 = 0x003b_7818;
const SNDSTRM_QUEUE_FILE: u32 = 0x003b_78d8;
const SNDSTRM_MODIFY_HOLD: u32 = 0x003b_7d80;
const SNDSTRM_PITCH_MULT: u32 = 0x003b_7fb8;
const SNDSTRM_TIME_MULT: u32 = 0x003b_80e0;
const BIG_LOCATE_ENTRY: u32 = 0x003e_2ce0;
const MEMSET: u32 = 0x0041_6210;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const SOUND_SYS_CTOR: u32 = 0x002a_de88;
const BANK_MANAGER_CTOR: u32 = 0x0028_b9b8;
const CROWD_AUDIO_CTOR: u32 = 0x002a_69a0;
const MUSIC_SYS_CTOR: u32 = 0x002b_28c0;
const SPEECH_SYS_CTOR: u32 = 0x002b_07f8;
const STREAM_ARRAY_CTOR: u32 = 0x002a_a490;
const STREAM_ARRAY_CREATE_STREAM: u32 = 0x002a_a7f0;
const STREAM_BUFFER_CTOR_2: u32 = 0x002a_9c00;
const STREAM_GET_STATUS: u32 = 0x002a_a020;
const STREAM_GET_REQUEST_STATUS: u32 = 0x002a_a068;

// --- Guest data. -------------------------------------------------------------------------------

/// `cStreamInstance` (StreamBuffer) fields.
const SB_BUFFER: u32 = 0x00;
const SB_EXTERNAL: u32 = 0x04;
const SB_HANDLE: u32 = 0x08;
const SB_BASE_VOL: u32 = 0x0c;
const SB_VOL_CONTROL: u32 = 0x10;
const SB_BIG_NAME: u32 = 0x14;
const SB_BIG_HEADER: u32 = 0x74;

/// `cStreamSys` (StreamArray) / `cController` fields used by the constructors.
const SA_VBASE: u32 = 0x00;
const SA_SOUND_SYS: u32 = 0x0c;
const SA_BANK_MANAGER: u32 = 0x14;
const SA_COUNT: u32 = 0x04;
const SA_STREAMS: u32 = 0x08;
const SA_BANK_AT: u32 = 0x1ec;

const CTRL_SOUND_SYS_AT: u32 = 0x5728;
const CTRL_BANK_MANAGER_AT: u32 = 0x5730;
const CTRL_STREAM_SYS_AT: u32 = 0x6200;
const CTRL_BANK_PTR_AT: u32 = 0x5908;
const CTRL_MUSIC_PART: u32 = 0x0118;
const CTRL_SPEECH_PART: u32 = 0x5560;
const CTRL_MUSIC_VPTR: u32 = 0x5558;
const CTRL_SPEECH_VPTR: u32 = 0x571c;
const CTRL_VPTR_0C: u32 = 0x000c;
const CTRL_EXEC_FLAG: u32 = 0x5720;

/// `cBankManager` / `cBankMonitor` (`cSndPlayOpts`) layout.
const BM_MON: u32 = 0x01d8;
const BM_VPTR: u32 = 0x01d4;
const BM_MONITOR_VPTR: u32 = 0x0ab0;
/// `lw(bank + 0x1d8)` is the virtual-base pointer to the `cSoundSys`; its vptr is at `+4`.
const BM_SOUND_SYS_PTR: u32 = 0x01d8;
const MON_DEFAULT: u32 = 0x04;
const MON_INST: u32 = 0x1c;
const MON_CURRENT: u32 = 0x20;
const MON_POSITION: u32 = 0x24;
const MON_POS_STATIC: u32 = 0x34;
const MON_BASE_VOL: u32 = 0x38;
const MON_VOL_CONTROL: u32 = 0x3c;
const MON_CALLBACK: u32 = 0x40;
const MON_PTR: u32 = 0x60;
const MON_VIEWPORT: u32 = 0x64;
const MON_VANISH: u32 = 0x68;
const MON_RADIUS: u32 = 0x6c;
const MON_DELAY: u32 = 0x70;
const MON_EXTERNAL_VOL: u32 = 0x74;
const MON_MAP_TO_MAX_VOL: u32 = 0x78;
const MON_CLOSE_ON_END: u32 = 0x7c;
const MON_TWO_PLAYER_PAN: u32 = 0x80;
const MON_TWO_PLAYER_SIDE: u32 = 0x84;
const BM_MON_OFF: u32 = BM_MON;

/// The sound playback option record size (`SNDPLAYOPTS`) and the delay option size.
const PLAY_OPT_SIZE: u32 = 0x18;
const DELAY_OPT_SIZE: u32 = 0x10;
const OPT_VOL: u32 = 0x00;

/// Result status record fields (`SndRequestStatus`/`SndStreamStatus`).
const STATUS_STATE: u32 = 0x0;
const STATUS_TIME: u32 = 0x4;
const STATUS_REMAINING: u32 = 0x8;
const REQUEST_PLAYING: u32 = 2;

/// The sound system allocation tag `"StreamBuffer"`/`"StreamArray"` and object size.
const STREAM_BUFFER_TAG: u32 = 0x0048_3228;
const STREAM_ARRAY_TAG: u32 = 0x0048_3218;
const STREAM_BUFFER_SIZE: u32 = 0x84;

/// The vtables the not-in-charge constructors copy and rebase onto their stack scratch.
const VT_SOUND_SYS_STREAM: u32 = 0x0048_3998;
const VT_BANK_MGR_STREAM: u32 = 0x0048_39b8;
const VT_BANK_MONITOR_STREAM: u32 = 0x0048_3b48;
const VT_SOUND_SYS_CTRL: u32 = 0x0048_37d8;
const VT_BANK_MONITOR_CTRL: u32 = 0x0048_3760;
const VT_BANK_MGR_CTRL: u32 = 0x0048_37a0;
const VT_CTRL_MUSIC: u32 = 0x0048_38f8;
const VT_CTRL_SPEECH: u32 = 0x0048_3870;
const VT_CTRL_0C: u32 = 0x0048_37f8;

/// The default delay values (`cDelayOpts`: 100 / 90 / 50).
const DELAY_TIME: u32 = 100;
const DELAY_FEEDBACK: u32 = 90;
const DELAY_LEVEL: u32 = 50;
const MAP_TO_MAX_VOL: u32 = 127;
const RESUME_PITCH: u32 = 0x1000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

/// The 8 bytes at `a` as an unaligned little-endian `ldl`/`ldr` pair reads them.
fn load_u64_at(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Store the 8 bytes of `v` at `a` as an unaligned little-endian `sdl`/`sdr` pair does.
fn store_u64_at(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy `count` aligned qwords from guest `src` to guest `dst` (the old bodies' `ld`/`sd` copies
/// of a vtable).
fn copy_table(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let v = c.ld(src.wrapping_add(i * 8));
        c.sd(dst.wrapping_add(i * 8), v);
    }
}

/// Runs `f` with `bytes` of scratch below the stack pointer and restores the stack pointer on
/// success (a callee that unwinds leaves the old frame's lowered `sp`, which the typed code
/// keeps too).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// The old bodies' `mtc1`/`cvt.s.w` of a status word: the raw word as a signed integer.
fn status_float(word: u32) -> FpuF32 {
    FpuF32::from_i32(word as i32)
}

// --- Constructors. -----------------------------------------------------------------------------

/// `cStreamSys::cStreamSys(int inCharge, int maxBanks, int count, int audioMode)`
/// (0x002aa490, `StreamArray_ctor`): in an in-charge construction builds the `cSoundSys` and
/// `cBankManager` bases inside `this`; patches the three base vptrs (`0x483998`, `0x483b48`,
/// `0x4839b8`), or copies the two virtual-base vtables to the stack with their `this` deltas
/// rebased when not in charge; allocates and clears the `count`-entry stream table. Returns
/// `this` (whole incoming `a0`).
pub fn stream_array_ctor(
    c: &mut Cpu,
    this: u64,
    in_charge: u64,
    max_banks: u32,
    count: u32,
    audio_mode: u32,
) -> R<u64> {
    let t = this as u32;
    if in_charge != 0 {
        let sound_sys = t.wrapping_add(SA_SOUND_SYS);
        let bank_mgr = t.wrapping_add(SA_BANK_MANAGER);
        wr32(c, t.wrapping_add(SA_VBASE), bank_mgr);
        wr32(c, t.wrapping_add(SA_BANK_AT), sound_sys);
        gcall(c, SOUND_SYS_CTOR, [sound_sys, audio_mode])?;
        let bank = rd32(c, t);
        gcall(c, BANK_MANAGER_CTOR, [bank, 0, max_banks, audio_mode])?;
    }

    let bank = rd32(c, t);
    let sound = rd32(c, bank.wrapping_add(BM_SOUND_SYS_PTR));
    wr32(c, sound.wrapping_add(4), VT_SOUND_SYS_STREAM);
    let bank = rd32(c, t);
    wr32(
        c,
        bank.wrapping_add(BM_MONITOR_VPTR),
        VT_BANK_MONITOR_STREAM,
    );
    let bank = rd32(c, t);
    wr32(c, bank.wrapping_add(BM_VPTR), VT_BANK_MGR_STREAM);

    if in_charge == 0 {
        // g++ 2.95's not-in-charge vtable fix-up: two stack copies with rebased slot-1 deltas.
        let sp = c.g[SP][0] as u32;
        let scratch = sp.wrapping_sub(0xc0);
        let sound_copy = scratch;
        let bank_copy = scratch.wrapping_add(0x20);

        copy_table(c, VT_SOUND_SYS_STREAM, sound_copy, 4);
        let raw1 = c.lhu(VT_SOUND_SYS_STREAM.wrapping_add(8)) as u32;
        let bank1 = rd32(c, t);
        let sound1 = rd32(c, bank1.wrapping_add(BM_SOUND_SYS_PTR));
        wr32(c, sound1.wrapping_add(4), sound_copy);
        let bank2 = rd32(c, t);
        let sound2 = rd32(c, bank2.wrapping_add(BM_SOUND_SYS_PTR));
        let adjust1 = t.wrapping_sub(sound2.wrapping_sub(SA_SOUND_SYS));
        let delta1 = raw1.wrapping_add(adjust1);
        copy_table(c, VT_BANK_MGR_STREAM, bank_copy, 7);
        c.sh(sound_copy.wrapping_add(8), delta1 as u64);
        wr32(c, bank2.wrapping_add(BM_VPTR), bank_copy);
        let raw2 = c.lhu(VT_BANK_MGR_STREAM.wrapping_add(8)) as u32;
        let bank3 = rd32(c, t);
        let adjust2 = t.wrapping_sub(bank3.wrapping_sub(SA_BANK_MANAGER));
        let delta2 = raw2.wrapping_add(adjust2);
        c.sh(bank_copy.wrapping_add(8), delta2 as u64);
    }

    wr32(c, t.wrapping_add(SA_COUNT), count);
    let size = count.wrapping_shl(2);
    let allocated = gcall(c, OPERATOR_NEW, [size, STREAM_ARRAY_TAG, 0, 0])?;
    wr32(c, t.wrapping_add(SA_STREAMS), allocated);

    let n = c.lw(t.wrapping_add(SA_COUNT)) as i64;
    if n > 0 {
        let mut base = rd32(c, t.wrapping_add(SA_STREAMS));
        let mut i: u32 = 0;
        loop {
            let slot = base.wrapping_add(i.wrapping_shl(2));
            wr32(c, slot, 0);
            i = i.wrapping_add(1);
            let count_now = c.lw(t.wrapping_add(SA_COUNT)) as i64;
            if (sx(i) as i64) < count_now {
                base = rd32(c, t.wrapping_add(SA_STREAMS));
            } else {
                break;
            }
        }
    }
    Ok(this)
}

/// `cStreamSys::STREAM_Create(int streamIndex, float *volControl, int memType, int buffSpace)`
/// (0x002aa910, `StreamArray_CreateStreamDefaultParams`): pushes a play-option level with the
/// defaults (delay 100/90/50, map-to-max 127, close-on-end 1), clears its callbacks, stores the
/// volume control, creates the stream instance and pops the level. Returns the decremented
/// level index (`mInst - 1`, sign-extended) as the old body leaves it.
pub fn stream_array_create_stream_default_params(
    c: &mut Cpu,
    this: u32,
    stream_index: u32,
    vol_control: u32,
    mem_type: u32,
    buff_space: u32,
) -> R<u32> {
    let bank = rd32(c, this);

    // mInst++ and copy mDefault into mCurrent[mInst] (three qwords, in order).
    let inst0 = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    wr32(
        c,
        bank.wrapping_add(BM_MON_OFF + MON_INST),
        inst0.wrapping_add(1),
    );
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let current = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_CURRENT));
    let dst = current.wrapping_add(inst.wrapping_mul(PLAY_OPT_SIZE));
    let src = bank.wrapping_add(BM_MON_OFF + MON_DEFAULT);
    for chunk in [0u32, 8, 16] {
        let q = load_u64_at(c, src.wrapping_add(chunk));
        store_u64_at(c, dst.wrapping_add(chunk), q);
    }

    // mPosition[mInst] = 0 (embedded array).
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    wr32(
        c,
        bank.wrapping_add(BM_MON_OFF + MON_POSITION)
            .wrapping_add(inst.wrapping_shl(2)),
        0,
    );
    // mPosStatic[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_POS_STATIC));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mBaseVol[mInst] = (signed char)mCurrent[mInst].vol.
    let inst_a = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let inst_b = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let current = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_CURRENT));
    let base_vol = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_BASE_VOL));
    let cur_addr = current.wrapping_add(inst_a.wrapping_mul(PLAY_OPT_SIZE));
    let bvol_addr = base_vol.wrapping_add(inst_b.wrapping_shl(2));
    let vol = c.lb(cur_addr.wrapping_add(OPT_VOL));
    c.sw(bvol_addr, vol);
    // mVolControl[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_VOL_CONTROL));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);

    // memset(&mCallback[mInst], 0, 8).
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let cb = bank
        .wrapping_add(BM_MON_OFF + MON_CALLBACK)
        .wrapping_add(inst.wrapping_shl(3));
    gcall(c, MEMSET, [cb, 0, 8])?;

    // mPtr[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_PTR));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mViewport[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_VIEWPORT));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mVanish[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_VANISH));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mRadius[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_RADIUS));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mDelay[mInst]: count 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_DELAY));
    wr32(
        c,
        ptr.wrapping_add(inst.wrapping_mul(DELAY_OPT_SIZE))
            .wrapping_add(4),
        0,
    );
    // mDelay[mInst].mTime = 100.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_DELAY));
    wr32(
        c,
        ptr.wrapping_add(inst.wrapping_mul(DELAY_OPT_SIZE)),
        DELAY_TIME,
    );
    // mDelay[mInst].mFeedback = 90.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_DELAY));
    wr32(
        c,
        ptr.wrapping_add(inst.wrapping_mul(DELAY_OPT_SIZE))
            .wrapping_add(8),
        DELAY_FEEDBACK,
    );
    // mDelay[mInst].mLevel = 50.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_DELAY));
    wr32(
        c,
        ptr.wrapping_add(inst.wrapping_mul(DELAY_OPT_SIZE))
            .wrapping_add(0xc),
        DELAY_LEVEL,
    );
    // mExternalVol[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_EXTERNAL_VOL));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mTwoPlayerPan[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_TWO_PLAYER_PAN));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mTwoPlayerSide[mInst] = 0.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_TWO_PLAYER_SIDE));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mMapToMaxVol[mInst] = 127.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_MAP_TO_MAX_VOL));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), MAP_TO_MAX_VOL);
    // mCloseOnEnd[mInst] = 1.
    let inst = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank.wrapping_add(BM_MON_OFF + MON_CLOSE_ON_END));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 1);

    // mVolControl[mInst] = volControl (the bank manager pointer is reloaded).
    let bank2 = rd32(c, this);
    let inst = rd32(c, bank2.wrapping_add(BM_MON_OFF + MON_INST));
    let ptr = rd32(c, bank2.wrapping_add(BM_MON_OFF + MON_VOL_CONTROL));
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), vol_control);

    gcall(
        c,
        STREAM_ARRAY_CREATE_STREAM,
        [this, stream_index, mem_type, buff_space],
    )?;

    // mInst-- (the bank manager pointer is reloaded after the call).
    let bank3 = rd32(c, this);
    let inst = rd32(c, bank3.wrapping_add(BM_MON_OFF + MON_INST));
    let new_inst = inst.wrapping_sub(1);
    wr32(c, bank3.wrapping_add(BM_MON_OFF + MON_INST), new_inst);
    Ok(new_inst)
}

/// `cController::cController(int inCharge, int maxBanks, int maxStreams, int audioMode)`
/// (0x002ab200, `SSXAudioSystem_BaseCtor`): in an in-charge construction builds the three
/// virtual bases (`cSoundSys`, `cBankManager`, `cStreamSys`) inside `this`; always constructs
/// the crowd, music and speech systems; patches the base vptrs (`0x4837d8`, `0x483760`,
/// `0x4837a0`) or copies and rebases the three vtables on the stack when not in charge; then
/// installs the controller vtables (`0x4838f8`, `0x483870`, `0x4837f8`) and clears `execFlag`.
/// Returns `this` (whole incoming `a0`).
pub fn ssx_audio_system_base_ctor(
    c: &mut Cpu,
    this: u64,
    in_charge: u64,
    max_banks: u32,
    max_streams: u32,
    audio_mode: u32,
) -> R<u64> {
    let t = this as u32;
    if in_charge != 0 {
        let sound_sys = t.wrapping_add(CTRL_SOUND_SYS_AT);
        let bank_mgr = t.wrapping_add(CTRL_BANK_MANAGER_AT);
        let stream_sys = t.wrapping_add(CTRL_STREAM_SYS_AT);
        wr32(c, t, bank_mgr);
        wr32(c, t.wrapping_add(CTRL_STREAM_SYS_AT), bank_mgr);
        wr32(c, t.wrapping_add(CTRL_BANK_PTR_AT), sound_sys);
        wr32(c, t.wrapping_add(CTRL_MUSIC_PART), stream_sys);
        wr32(c, t.wrapping_add(CTRL_SPEECH_PART), stream_sys);
        gcall(c, SOUND_SYS_CTOR, [sound_sys, audio_mode])?;
        let bank = rd32(c, t.wrapping_add(CTRL_STREAM_SYS_AT));
        gcall(c, BANK_MANAGER_CTOR, [bank, 0, max_banks, audio_mode])?;
        let stream = rd32(c, t.wrapping_add(CTRL_SPEECH_PART));
        gcall(
            c,
            STREAM_ARRAY_CTOR,
            [stream, 0, max_banks, max_streams, audio_mode],
        )?;
    }

    gcall(
        c,
        CROWD_AUDIO_CTOR,
        [t, 0, max_banks, max_streams, audio_mode],
    )?;
    gcall(
        c,
        MUSIC_SYS_CTOR,
        [
            t.wrapping_add(CTRL_MUSIC_PART),
            0,
            max_banks,
            max_streams,
            audio_mode,
        ],
    )?;
    gcall(
        c,
        SPEECH_SYS_CTOR,
        [
            t.wrapping_add(CTRL_SPEECH_PART),
            0,
            max_banks,
            max_streams,
            audio_mode,
        ],
    )?;

    // Patch the sound-system, bank-monitor and bank-manager vptrs.
    let p = rd32(c, t.wrapping_add(CTRL_MUSIC_PART));
    let bank = rd32(c, p);
    let sound = rd32(c, bank.wrapping_add(BM_SOUND_SYS_PTR));
    wr32(c, sound.wrapping_add(4), VT_SOUND_SYS_CTRL);
    let p = rd32(c, t.wrapping_add(CTRL_MUSIC_PART));
    let bank = rd32(c, p);
    wr32(c, bank.wrapping_add(BM_MONITOR_VPTR), VT_BANK_MONITOR_CTRL);
    let p = rd32(c, t.wrapping_add(CTRL_MUSIC_PART));
    let bank = rd32(c, p);
    wr32(c, bank.wrapping_add(BM_VPTR), VT_BANK_MGR_CTRL);

    if in_charge == 0 {
        let sp = c.g[SP][0] as u32;
        let scratch = sp.wrapping_sub(0x100);
        let sound_copy = scratch;
        let monitor_copy = scratch.wrapping_add(0x20);
        let manager_copy = scratch.wrapping_add(0x60);

        copy_table(c, VT_SOUND_SYS_CTRL, sound_copy, 4);
        let p1 = rd32(c, t.wrapping_add(CTRL_MUSIC_PART));
        let bank1 = rd32(c, p1);
        let sound1 = rd32(c, bank1.wrapping_add(BM_SOUND_SYS_PTR));
        let raw1 = c.lhu(VT_SOUND_SYS_CTRL.wrapping_add(8)) as u32;
        wr32(c, sound1.wrapping_add(4), sound_copy);
        let p2 = rd32(c, t.wrapping_add(CTRL_MUSIC_PART));
        let bank2 = rd32(c, p2);
        let sound2 = rd32(c, bank2.wrapping_add(BM_SOUND_SYS_PTR));
        let adjust1 = t.wrapping_sub(sound2.wrapping_sub(CTRL_SOUND_SYS_AT));
        let delta1 = raw1.wrapping_add(adjust1);

        copy_table(c, VT_BANK_MONITOR_CTRL, monitor_copy, 8);
        c.sh(sound_copy.wrapping_add(8), delta1 as u64);
        let bank2b = rd32(c, p2);
        wr32(c, bank2b.wrapping_add(BM_MONITOR_VPTR), monitor_copy);

        let p3 = rd32(c, t.wrapping_add(CTRL_MUSIC_PART));
        let raw_e1 = c.lhu(VT_BANK_MONITOR_CTRL.wrapping_add(8)) as u32;
        let raw_e5 = c.lhu(VT_BANK_MONITOR_CTRL.wrapping_add(0x28)) as u32;
        let bank3 = rd32(c, p3);
        let adjust2 = t.wrapping_sub(bank3.wrapping_sub(CTRL_BANK_MANAGER_AT));
        let delta_e1 = raw_e1.wrapping_add(adjust2);
        let delta_e5 = raw_e5.wrapping_add(adjust2);

        copy_table(c, VT_BANK_MGR_CTRL, manager_copy, 7);
        c.sh(monitor_copy.wrapping_add(8), delta_e1 as u64);
        c.sh(monitor_copy.wrapping_add(0x28), delta_e5 as u64);
        let raw3 = c.lhu(VT_BANK_MGR_CTRL.wrapping_add(8)) as u32;
        let bank3b = rd32(c, p3);
        let delta3 = raw3.wrapping_add(adjust2);
        wr32(c, bank3b.wrapping_add(BM_VPTR), manager_copy);
        c.sh(manager_copy.wrapping_add(8), delta3 as u64);
    }

    wr32(c, t.wrapping_add(CTRL_MUSIC_VPTR), VT_CTRL_MUSIC);
    wr32(c, t.wrapping_add(CTRL_SPEECH_VPTR), VT_CTRL_SPEECH);
    wr32(c, t.wrapping_add(CTRL_VPTR_0C), VT_CTRL_0C);
    wr32(c, t.wrapping_add(CTRL_EXEC_FLAG), 0);
    Ok(this)
}

/// `cStreamInstance::cStreamInstance1(cSndPlayOpts *p, char *mem, int size, int n, int maxChunks)`
/// (0x002a9c00, `StreamBuffer_ctor_2`): copies the volume control from the play options, scales
/// the level's base volume by it (clamped to 0..127 with PS2 FPU arithmetic) and writes the
/// clamped current `.vol` byte, keeps `mem` as an external buffer and opens the SND stream.
/// Returns `this` (whole incoming `a0`).
pub fn stream_buffer_ctor_2(
    c: &mut Cpu,
    this: u64,
    player: u32,
    mem: u32,
    size: u32,
    n: u32,
    max_chunks: u32,
) -> R<u64> {
    let t = this as u32;

    let inst = rd32(c, player.wrapping_add(0x1c));
    let vol_array = rd32(c, player.wrapping_add(0x3c));
    let vol_control = rd32(c, vol_array.wrapping_add(inst.wrapping_shl(2)));
    wr32(c, t.wrapping_add(SB_VOL_CONTROL), vol_control);

    let inst = rd32(c, player.wrapping_add(0x1c));
    let base_vol_ptr = rd32(c, player.wrapping_add(0x38));
    let base_vol = rd32(c, base_vol_ptr.wrapping_add(inst.wrapping_shl(2)));
    wr8(c, t.wrapping_add(SB_BASE_VOL), base_vol);

    if vol_control != 0 {
        let scale_word = c.bus.read32(vol_control);
        let scale = FpuF32(scale_word);
        let limit = FpuF32(0x42fe_0000); // 127.0f
        let inst_a = rd32(c, player.wrapping_add(0x1c));
        let base_ptr = rd32(c, player.wrapping_add(0x38));
        let value_addr = base_ptr.wrapping_add(inst_a.wrapping_shl(2));
        let raw = c.bus.read32(value_addr);
        let product = FpuF32::from_i32(raw as i32) * scale;
        let clamped = if !product.lt(limit) {
            0x7f
        } else if !FpuF32::ZERO.le(product) {
            0
        } else {
            product.to_i32() as u32
        };
        let store_addr = base_ptr.wrapping_add(inst_a.wrapping_shl(2));
        wr32(c, store_addr, clamped);
    }

    // p->mCurrent[mInst].vol = clamp(p->mBaseVol[mInst], 0, 127).
    let inst = rd32(c, player.wrapping_add(0x1c));
    let current = rd32(c, player.wrapping_add(0x20));
    let base_vol_ptr = rd32(c, player.wrapping_add(0x38));
    let base_addr = base_vol_ptr.wrapping_add(inst.wrapping_shl(2));
    let cur_addr = current.wrapping_add(inst.wrapping_mul(PLAY_OPT_SIZE));
    let raw_base = c.lw(base_addr) as i32;
    let clamped = if raw_base >= 127 {
        0x7f
    } else if raw_base < 0 {
        0
    } else {
        c.lbu(base_addr) as u32
    };
    wr8(c, cur_addr.wrapping_add(OPT_VOL), clamped);

    wr32(c, t.wrapping_add(SB_BUFFER), mem);
    wr32(c, t.wrapping_add(SB_EXTERNAL), 1);

    // The old body reloads mInst and mCurrent after the clamp store.
    let inst = rd32(c, player.wrapping_add(0x1c));
    let current = rd32(c, player.wrapping_add(0x20));
    let desc = current.wrapping_add(inst.wrapping_mul(PLAY_OPT_SIZE));
    let handle = gcall(c, SNDSTRM_CREATE, [desc, n, max_chunks, mem, size])?;
    wr32(c, t.wrapping_add(SB_HANDLE), handle);
    Ok(this)
}

// --- Small stream queries. ---------------------------------------------------------------------

/// `float cStreamInstance::GetTime()` (0x002aa0c0, `StreamBuffer_GetRequestPosition`): the
/// played time of the current request while it plays (state 2), else 0.0.
pub fn stream_buffer_get_request_position(c: &mut Cpu, this: u32) -> R<FpuF32> {
    with_stack(c, 0x20, |c, status| {
        gcall(c, STREAM_GET_REQUEST_STATUS, [this, status, 0])?;
        let state = rd32(c, status.wrapping_add(STATUS_STATE));
        if state == REQUEST_PLAYING {
            Ok(status_float(rd32(c, status.wrapping_add(STATUS_TIME))))
        } else {
            Ok(FpuF32::ZERO)
        }
    })
}

/// `bool cStreamInstance::IsBufferFilled(int minVal)` (0x002aa150,
/// `StreamBuffer_HasBuffered`): whether status word 1 (`+8`, signed) is at least `minVal`
/// (the whole incoming 64-bit argument).
pub fn stream_buffer_has_buffered(c: &mut Cpu, this: u32, min_val: u64) -> R<u32> {
    with_stack(c, 0x30, |c, status| {
        gcall(c, STREAM_GET_STATUS, [this, status])?;
        let value = c.lw(status.wrapping_add(STATUS_REMAINING)) as i64;
        let below = value < (min_val as i64);
        Ok((below as u32) ^ 1)
    })
}

/// `bool cStreamInstance::IsCurrRequestedRead()` (0x002aa188, `StreamBuffer_IsRequestPending`):
/// whether the current request's state is 1 (`kSNDREQUEST_Queued`).
pub fn stream_buffer_is_request_pending(c: &mut Cpu, this: u32) -> R<u32> {
    with_stack(c, 0x20, |c, status| {
        gcall(c, STREAM_GET_REQUEST_STATUS, [this, status, 0])?;
        let state = c.lw(status.wrapping_add(STATUS_STATE));
        Ok(((state ^ 1) < 1) as u32)
    })
}

/// `void cStreamInstance::ReleaseHold()` (0x002aa1e8, `StreamBuffer_ClearPrebuffer`):
/// `SNDSTRM_modifyhold(status.request, 0)` after reading the stream status.
pub fn stream_buffer_clear_prebuffer(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, 0x20, |c, status| {
        gcall(c, STREAM_GET_STATUS, [this, status])?;
        let request = c.lw(status.wrapping_add(STATUS_TIME)) as u32;
        gcall(c, SNDSTRM_MODIFY_HOLD, [request, 0])?;
        Ok(())
    })
}

/// `void cStreamInstance::ReleaseHold1(int requestHandle)` (0x002aa240,
/// `StreamBuffer_ClearPrebufferHandle`): `SNDSTRM_modifyhold(requestHandle, 0)`.
pub fn stream_buffer_clear_prebuffer_handle(c: &mut Cpu, handle: u32) -> R<()> {
    gcall(c, SNDSTRM_MODIFY_HOLD, [handle, 0])?;
    Ok(())
}

/// `float cStreamInstance::GetRequestLength()` (0x002aa260, `StreamBuffer_GetRequestLength`):
/// the sum of the current request's played and remaining times while it plays (state 2), else
/// 0.0.
pub fn stream_buffer_get_request_length(c: &mut Cpu, this: u32) -> R<FpuF32> {
    with_stack(c, 0x20, |c, status| {
        gcall(c, STREAM_GET_REQUEST_STATUS, [this, status, 0])?;
        let state = rd32(c, status.wrapping_add(STATUS_STATE));
        if state == REQUEST_PLAYING {
            let a = rd32(c, status.wrapping_add(STATUS_TIME));
            let b = rd32(c, status.wrapping_add(STATUS_REMAINING));
            Ok(status_float(a.wrapping_add(b)))
        } else {
            Ok(FpuF32::ZERO)
        }
    })
}

/// `void cStreamInstance::Pause()` (0x002aa2b0, `StreamBuffer_Pause`): under the sound lock,
/// sets the stream's pitch multiplier to 0.
pub fn stream_buffer_pause(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, SND_LOCK, [])?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    gcall(c, SNDSTRM_PITCH_MULT, [handle, 0])?;
    gcall(c, SND_UNLOCK, [])?;
    Ok(())
}

/// `void cStreamInstance::Resume()` (0x002aa2e8, `StreamBuffer_Resume`): as `Pause`, with the
/// pitch multiplier 0x1000.
pub fn stream_buffer_resume(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, SND_LOCK, [])?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    gcall(c, SNDSTRM_PITCH_MULT, [handle, RESUME_PITCH])?;
    gcall(c, SND_UNLOCK, [])?;
    Ok(())
}

/// `int cStreamInstance::Queue1(int holdTime, int element, int off)` (0x002aa398,
/// `StreamBuffer_QueueFromBig`): with a big-file decoder, looks up the element's size `n` and
/// queues the big-file name at `off + n`; without one, returns 0. Returns the driver's whole
/// `v0`.
pub fn stream_buffer_queue_from_big(
    c: &mut Cpu,
    this: u32,
    hold_time: u32,
    element: u32,
    off: u32,
) -> R<u64> {
    let decoder = rd32(c, this.wrapping_add(SB_BIG_HEADER));
    if decoder == 0 {
        return Ok(0);
    }
    with_stack(c, 0x50, |c, scratch| {
        gcall(c, BIG_LOCATE_ENTRY, [decoder, 0, element, scratch, 0])?;
        let n = c.lw(scratch) as u32;
        let handle = rd32(c, this.wrapping_add(SB_HANDLE));
        let name = this.wrapping_add(SB_BIG_NAME);
        gcall(
            c,
            SNDSTRM_QUEUE_FILE,
            [handle, hold_time, name, off.wrapping_add(n)],
        )?;
        Ok(c.g[V0][0])
    })
}

/// `int cStreamInstance::TimeMult(int multAmount)` (0x002aa448,
/// `StreamBuffer_SetStreamParam`): under the sound lock, multiplies the stream's timing and
/// returns the driver's whole `v0`.
pub fn stream_buffer_set_stream_param(c: &mut Cpu, this: u32, mult: u32) -> R<u64> {
    gcall(c, SND_LOCK, [])?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    gcall(c, SNDSTRM_TIME_MULT, [handle, mult])?;
    let result = c.g[V0][0];
    gcall(c, SND_UNLOCK, [])?;
    Ok(result)
}

/// `cStreamInstance* cStreamSys::STREAM_CreateInstance1(int idx, int heap, char *mem, int size,
/// int n, int maxChunks)` (0x002aa870, `StreamArray_CreateStreamEx`): allocates a 0x84-byte
/// stream buffer, constructs it from the array's parent's monitor part and stores it in slot
/// `idx`. Returns the constructor's whole `v0`.
pub fn stream_array_create_stream_ex(
    c: &mut Cpu,
    this: u32,
    idx: u32,
    heap: u32,
    mem: u32,
    size: u32,
    n: u32,
    max_chunks: u32,
) -> R<u64> {
    let table = rd32(c, this.wrapping_add(SA_STREAMS));
    let slot = table.wrapping_add(idx.wrapping_shl(2));
    let object = gcall(
        c,
        MEM_MAN_ALLOC,
        [STREAM_BUFFER_SIZE, STREAM_BUFFER_TAG, heap, 0],
    )?;
    let bank = rd32(c, this);
    let player = bank.wrapping_add(BM_SOUND_SYS_PTR);
    gcall(
        c,
        STREAM_BUFFER_CTOR_2,
        [object, player, mem, size, n, max_chunks],
    )?;
    let result = c.g[V0][0];
    wr32(c, slot, result as u32);
    Ok(result)
}

// --- Register adapters (the override table). ----------------------------------------------------

/// Restores the caller's return address on success.
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_whole(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_float(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_stream_array_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_ctor(c, arg64(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_whole(c, ra, r);
}

fn a_stream_array_create_stream_default_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_create_stream_default_params(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
    );
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ssx_audio_system_base_ctor(c, arg64(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_whole(c, ra, r);
}

fn a_stream_buffer_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_buffer_ctor_2(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_whole(c, ra, r);
}

fn a_stream_buffer_get_request_position(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_float(c, ra, stream_buffer_get_request_position(c, arg(c, 0)));
}

fn a_stream_buffer_has_buffered(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_buffer_has_buffered(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_stream_buffer_is_request_pending(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, stream_buffer_is_request_pending(c, arg(c, 0)));
}

fn a_stream_buffer_clear_prebuffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done(c, ra, stream_buffer_clear_prebuffer(c, arg(c, 0)));
}

fn a_stream_buffer_clear_prebuffer_handle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done(c, ra, stream_buffer_clear_prebuffer_handle(c, arg(c, 1)));
}

fn a_stream_buffer_get_request_length(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_float(c, ra, stream_buffer_get_request_length(c, arg(c, 0)));
}

fn a_stream_buffer_pause(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done(c, ra, stream_buffer_pause(c, arg(c, 0)));
}

fn a_stream_buffer_resume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done(c, ra, stream_buffer_resume(c, arg(c, 0)));
}

fn a_stream_buffer_queue_from_big(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_buffer_queue_from_big(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_whole(c, ra, r);
}

fn a_stream_buffer_set_stream_param(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_whole(
        c,
        ra,
        stream_buffer_set_stream_param(c, arg(c, 0), arg(c, 1)),
    );
}

fn a_stream_array_create_stream_ex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_create_stream_ex(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    );
    done_whole(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_a490, a_stream_array_ctor, "StreamArray_ctor"),
    (
        0x002a_a910,
        a_stream_array_create_stream_default_params,
        "StreamArray_CreateStreamDefaultParams",
    ),
    (
        0x002a_b200,
        a_ssx_audio_system_base_ctor,
        "SSXAudioSystem_BaseCtor",
    ),
    (0x002a_9c00, a_stream_buffer_ctor_2, "StreamBuffer_ctor_2"),
    (
        0x002a_a0c0,
        a_stream_buffer_get_request_position,
        "StreamBuffer_GetRequestPosition",
    ),
    (
        0x002a_a150,
        a_stream_buffer_has_buffered,
        "StreamBuffer_HasBuffered",
    ),
    (
        0x002a_a188,
        a_stream_buffer_is_request_pending,
        "StreamBuffer_IsRequestPending",
    ),
    (
        0x002a_a1e8,
        a_stream_buffer_clear_prebuffer,
        "StreamBuffer_ClearPrebuffer",
    ),
    (
        0x002a_a240,
        a_stream_buffer_clear_prebuffer_handle,
        "StreamBuffer_ClearPrebufferHandle",
    ),
    (
        0x002a_a260,
        a_stream_buffer_get_request_length,
        "StreamBuffer_GetRequestLength",
    ),
    (0x002a_a2b0, a_stream_buffer_pause, "StreamBuffer_Pause"),
    (0x002a_a2e8, a_stream_buffer_resume, "StreamBuffer_Resume"),
    (
        0x002a_a398,
        a_stream_buffer_queue_from_big,
        "StreamBuffer_QueueFromBig",
    ),
    (
        0x002a_a448,
        a_stream_buffer_set_stream_param,
        "StreamBuffer_SetStreamParam",
    ),
    (
        0x002a_a870,
        a_stream_array_create_stream_ex,
        "StreamArray_CreateStreamEx",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x25c0;
    const MAGIC: u32 = 0x5e20_004d;
    const SALT: u64 = MAGIC as u64;
    const CTRL: u32 = DATA + 0x30000;
    const COUNTER: u32 = CTRL;
    const UNWIND_AT: u32 = CTRL + 4;
    const SCRIPT: u32 = CTRL + 0x10;
    const LOCK_TARGET: u32 = CTRL + 0x60;
    const LOCK_VALUE: u32 = CTRL + 0x64;
    const CREATE_MUTATE: u32 = CTRL + 0x68;
    const CREATE_INST: u32 = CTRL + 0x6c;
    const RESULT: u32 = CTRL + 0x80;
    const T0_LOG: u32 = CTRL + 0x100;
    const T1_LOG: u32 = CTRL + 0x200;
    const ALLOC: u32 = DATA + 0x2e000;

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        n
    }

    fn finish(c: &mut Cpu, n: u32) {
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn script_word(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(SCRIPT + 4 * (i & 15))
    }

    fn whole_script(c: &mut Cpu, i: u32) -> u64 {
        let lo = script_word(c, i);
        let hi = script_word(c, i + 1);
        u64::from(lo) | (u64::from(hi) << 32)
    }

    fn log_t0(c: &mut Cpu, n: u32) {
        let v = c.g[T0][0] as u32;
        c.bus.write32(T0_LOG + 4 * n, v);
    }

    fn log_t1(c: &mut Cpu, n: u32) {
        let v = c.g[T1][0] as u32;
        c.bus.write32(T1_LOG + 4 * n, v);
    }

    // --- Fakes (gated by GATE; fall back to the real generated bodies when off). ---------------

    fn fake_csound_sys_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_csound_sys_ctor),
                ee::s08::f_002ade88__generated,
            );
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_bank_manager_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bank_manager_ctor),
                ee::s07::f_0028b9b8__generated,
            );
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_stream_array_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stream_array_ctor),
                ee::s08::f_002aa490__generated,
            );
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ee::s10::f_00317e30__generated,
            );
        }
        let n = next_call(c);
        c.g[V0][0] = ALLOC as u64;
        finish(c, n);
    }

    fn fake_mem_man_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_man_alloc),
                ee::s10::f_00317d70__generated,
            );
        }
        let n = next_call(c);
        c.g[V0][0] = ALLOC as u64;
        finish(c, n);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_memset), ee::s15::f_00416210__generated);
        }
        let n = next_call(c);
        let dst = c.g[A0][0] as u32;
        let count = c.g[A2][0] as u32;
        for i in 0..count.min(0x100) {
            c.bus.write8(dst.wrapping_add(i), 0);
        }
        c.g[V0][0] = c.g[A0][0];
        finish(c, n);
    }

    fn fake_create_stream(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_create_stream),
                ee::s08::f_002aa7f0__generated,
            );
        }
        let n = next_call(c);
        if c.bus.read32(CREATE_MUTATE) != 0 {
            let this = c.g[A0][0] as u32;
            let bank = c.bus.read32(this);
            let new_inst = c.bus.read32(CREATE_INST);
            c.bus.write32(bank.wrapping_add(0x1f4), new_inst);
        }
        let v = script_word(c, 0);
        c.g[V0][0] = sx(v);
        finish(c, n);
    }

    fn fake_crowd_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_crowd_ctor),
                ee::s08::f_002a69a0__generated,
            );
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_music_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_music_ctor),
                ee::s08::f_002b28c0__generated,
            );
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_speech_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_speech_ctor),
                ee::s08::f_002b07f8__generated,
            );
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_sndstrm_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sndstrm_create),
                ee::s13::f_003b7818__generated,
            );
        }
        let n = next_call(c);
        log_t0(c, n);
        let v = script_word(c, 0);
        c.g[V0][0] = sx(v);
        finish(c, n);
    }

    fn fake_ctor_2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_ctor_2), ee::s08::f_002a9c00__generated);
        }
        let n = next_call(c);
        log_t0(c, n);
        log_t1(c, n);
        let v = whole_script(c, 0);
        c.g[V0][0] = v;
        finish(c, n);
    }

    fn fake_get_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_status),
                ee::s08::f_002aa020__generated,
            );
        }
        let n = next_call(c);
        let out = c.g[A1][0] as u32;
        for i in 0..4 {
            let v = script_word(c, i);
            c.bus.write32(out.wrapping_add(4 * i), v);
        }
        let v = script_word(c, 4);
        c.g[V0][0] = sx(v);
        finish(c, n);
    }

    fn fake_get_request_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_request_status),
                ee::s08::f_002aa068__generated,
            );
        }
        let n = next_call(c);
        let out = c.g[A1][0] as u32;
        for i in 0..4 {
            let v = script_word(c, i);
            c.bus.write32(out.wrapping_add(4 * i), v);
        }
        let v = script_word(c, 4);
        c.g[V0][0] = sx(v);
        finish(c, n);
    }

    fn fake_modify_hold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_modify_hold),
                ee::s13::f_003b7d80__generated,
            );
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_lock), ee::s13::f_003b58a0__generated);
        }
        let n = next_call(c);
        let target = c.bus.read32(LOCK_TARGET);
        if target != 0 {
            let v = c.bus.read32(LOCK_VALUE);
            c.bus.write32(target, v);
        }
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_unlock), ee::s13::f_003b58d8__generated);
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_pitch_mult(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pitch_mult),
                ee::s13::f_003b7fb8__generated,
            );
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_time_mult(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_time_mult), ee::s13::f_003b80e0__generated);
        }
        let n = next_call(c);
        let v = whole_script(c, 0);
        c.g[V0][0] = v;
        finish(c, n);
    }

    fn fake_big_locate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_big_locate),
                ee::s14::f_003e2ce0__generated,
            );
        }
        let n = next_call(c);
        log_t0(c, n);
        let out = c.g[A3][0] as u32;
        let v = script_word(c, 0);
        c.bus.write32(out, v);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_queue_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_queue_file),
                ee::s13::f_003b78d8__generated,
            );
        }
        let n = next_call(c);
        let v = whole_script(c, 1);
        c.g[V0][0] = v;
        finish(c, n);
    }

    fn install() {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ADE88),
                fake_csound_sys_ctor,
                prev_cell(fake_csound_sys_ctor),
            );
            hook(
                addr_of_mut!(ee::s07::OVERRIDE_0028B9B8),
                fake_bank_manager_ctor,
                prev_cell(fake_bank_manager_ctor),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AA490),
                fake_stream_array_ctor,
                prev_cell(fake_stream_array_ctor),
            );
            hook(
                addr_of_mut!(ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ee::s10::OVERRIDE_00317D70),
                fake_mem_man_alloc,
                prev_cell(fake_mem_man_alloc),
            );
            hook(
                addr_of_mut!(ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AA7F0),
                fake_create_stream,
                prev_cell(fake_create_stream),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002A69A0),
                fake_crowd_ctor,
                prev_cell(fake_crowd_ctor),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002B28C0),
                fake_music_ctor,
                prev_cell(fake_music_ctor),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002B07F8),
                fake_speech_ctor,
                prev_cell(fake_speech_ctor),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B7818),
                fake_sndstrm_create,
                prev_cell(fake_sndstrm_create),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002A9C00),
                fake_ctor_2,
                prev_cell(fake_ctor_2),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AA020),
                fake_get_status,
                prev_cell(fake_get_status),
            );
            hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AA068),
                fake_get_request_status,
                prev_cell(fake_get_request_status),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B7D80),
                fake_modify_hold,
                prev_cell(fake_modify_hold),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B58A0),
                fake_lock,
                prev_cell(fake_lock),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B58D8),
                fake_unlock,
                prev_cell(fake_unlock),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B7FB8),
                fake_pitch_mult,
                prev_cell(fake_pitch_mult),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B80E0),
                fake_time_mult,
                prev_cell(fake_time_mult),
            );
            hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E2CE0),
                fake_big_locate,
                prev_cell(fake_big_locate),
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B78D8),
                fake_queue_file,
                prev_cell(fake_queue_file),
            );
        });
    }

    fn begin(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, SALT ^ u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        install();
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        for i in 0..16 {
            let w = r.next_u32();
            c.bus.write32(SCRIPT + 4 * i, w);
        }
        c.bus.write32(LOCK_TARGET, 0);
        c.bus.write32(LOCK_VALUE, 0);
        c.bus.write32(CREATE_MUTATE, 0);
        c.bus.write32(CREATE_INST, 0);
        c.bus.write32(RESULT, 0);
        r
    }

    fn put_table(c: &mut Cpu, addr: u32, words: &[u64]) {
        for (i, &w) in words.iter().enumerate() {
            c.bus.write64(addr + 8 * i as u32, w);
        }
    }

    const STREAM_SOUND_TABLE: [u64; 4] = [
        0x0000_0000_0000_fff4,
        0x002a_a648_0000_fff4,
        0x002a_df80_0000_0000,
        0x0000_0000_0000_0000,
    ];
    const STREAM_BANK_TABLE: [u64; 8] = [
        0x0000_0000_0000_ffec,
        0x002a_a648_0000_ffec,
        0x0028_beb8_0000_0000,
        0x0028_bee0_0000_0000,
        0x0028_bf10_0000_0000,
        0x0028_bf38_0000_0000,
        0x0000_0000_0000_0000,
        0x0000_0000_0000_ffec,
    ];
    const CTRL_SOUND_TABLE: [u64; 4] = [
        0x0000_0000_0000_a8d8,
        0x002a_b478_0000_a8d8,
        0x002a_df80_0000_0000,
        0x0000_0000_0000_0000,
    ];
    const CTRL_MONITOR_TABLE: [u64; 8] = [
        0x0000_0000_0000_a6f8,
        0x002a_b8e8_0000_a6f8,
        0x002a_d3c0_0000_0000,
        0x002a_d410_0000_0000,
        0x002a_d4d8_0000_0000,
        0x002a_b7a0_0000_a6f8,
        0x0041_1530_0000_0000,
        0x0000_0000_0000_0000,
    ];
    const CTRL_BANK_TABLE: [u64; 7] = [
        0x0000_0000_0000_a8d0,
        0x002a_b478_0000_a8d0,
        0x0028_beb8_0000_0000,
        0x0028_bee0_0000_0000,
        0x0028_bf10_0000_0000,
        0x0028_bf38_0000_0000,
        0x0000_0000_0000_0000,
    ];

    fn old_into_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_into_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_into_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    fn new_into_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    // --- StreamArray_ctor. ---------------------------------------------------------------------

    const OBJ1: u32 = DATA + 0x10000;
    const BANK1: u32 = DATA + 0x12000;
    const SOUND1: u32 = DATA + 0x13000;

    fn old_stream_array_ctor(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa490__generated);
    }

    fn new_stream_array_ctor(c: &mut Cpu) {
        new_into_v0(c, a_stream_array_ctor);
    }

    // Branches: in-charge flag zero / one / high-half-only nonzero (the whole 64-bit test);
    // in-charge calls the sound-system and bank-manager ctors or skips them; not-in-charge
    // copies the two vtables and rebases both slot-1 deltas; each of the three calls (and the
    // not-in-charge clear) can unwind; the stream count is negative, zero or 1..=8 (the clear
    // loop skips or writes count zeros) with `operator new` handing out a fixture buffer; the
    // returned `this` keeps noncanonical upper halves. The rodata vtable tables are written
    // into the fixture from the game image.
    #[test]
    fn stream_array_ctor_boundary() {
        fakes::boundary_mapped(
            old_stream_array_ctor,
            new_stream_array_ctor,
            96,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a490);
                let in_charge: u64 = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_0000_0000,
                };
                let count: i32 = [-2, -1, 0, 1, 2, 3, 5, 8][(seed as usize / 4) % 8];
                let unwind = if in_charge == 0 {
                    [u32::MAX, 0][(seed as usize / 4) % 2]
                } else {
                    [u32::MAX, 0, 1, 2][(seed as usize / 4) % 4]
                };
                c.bus.write32(UNWIND_AT, unwind);
                fill(c, &mut r, OBJ1, 0x400);
                fill(c, &mut r, BANK1, 0x400);
                fill(c, &mut r, SOUND1, 0x40);
                if in_charge == 0 {
                    c.bus.write32(OBJ1, BANK1);
                    c.bus.write32(BANK1.wrapping_add(0x1d8), SOUND1);
                }
                put_table(c, VT_SOUND_SYS_STREAM, &STREAM_SOUND_TABLE);
                put_table(c, VT_BANK_MGR_STREAM, &STREAM_BANK_TABLE);
                let hi = if seed % 5 == 0 {
                    u64::from(r.next_u32()) << 32
                } else {
                    0
                };
                c.g[A0][0] = hi | u64::from(OBJ1);
                c.g[A1][0] = in_charge;
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = sx(count as u32);
                c.g[T0][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamArray_CreateStreamDefaultParams. ------------------------------------------------

    const THIS2: u32 = DATA + 0x10000;
    const BANK2: u32 = DATA + 0x10200;
    const CUR2: u32 = DATA + 0x11000;
    const ARR2: u32 = DATA + 0x11400;
    const ARR2_STRIDE: u32 = 0x60;

    fn arr2(i: u32) -> u32 {
        ARR2 + i * ARR2_STRIDE
    }

    fn old_default_params(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa910__generated);
    }

    fn new_default_params(c: &mut Cpu) {
        new_into_v0(c, a_stream_array_create_stream_default_params);
    }

    // Branches: the level index 0..=4 (all the default-option and delay writes, the mDefault
    // copy and the callback memset), the memset and the stream-creation call each unwinding,
    // the creation call changing `mInst` behind the body's back (re-read after the call), and
    // the returned level index. Fixture arrays are randomized so every store's value and
    // address are compared; the pointer fields and default bytes are randomized per seed.
    #[test]
    fn stream_array_create_stream_default_params_boundary() {
        fakes::boundary_mapped(
            old_default_params,
            new_default_params,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a910);
                let inst: u32 = [0, 1, 2, 3, 4, 3, 2, 1][seed as usize % 8];
                let unwind = match seed % 6 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    _ => u32::MAX,
                };
                c.bus.write32(UNWIND_AT, unwind);
                if seed % 4 == 0 {
                    c.bus.write32(CREATE_MUTATE, 1);
                    c.bus
                        .write32(CREATE_INST, [0, 1, 2, 3][(seed as usize / 4) % 4]);
                }
                c.bus.write32(SCRIPT, r.next_u32());
                fill(c, &mut r, THIS2, 0x10);
                fill(c, &mut r, BANK2, 0x100);
                fill(c, &mut r, CUR2, 0xc0);
                fill(c, &mut r, ARR2, 0x200);
                let mon = BANK2 + BM_MON;
                c.bus.write32(THIS2, BANK2);
                c.bus.write32(BANK2 + BM_MON_OFF + MON_INST, inst);
                c.bus.write32(mon + MON_CURRENT, CUR2);
                c.bus.write32(mon + MON_POS_STATIC, arr2(0));
                c.bus.write32(mon + MON_BASE_VOL, arr2(1));
                c.bus.write32(mon + MON_VOL_CONTROL, arr2(2));
                c.bus.write32(mon + MON_PTR, arr2(3));
                c.bus.write32(mon + MON_VIEWPORT, arr2(4));
                c.bus.write32(mon + MON_VANISH, arr2(5));
                c.bus.write32(mon + MON_RADIUS, arr2(6));
                c.bus.write32(mon + MON_DELAY, arr2(7));
                c.bus.write32(mon + MON_EXTERNAL_VOL, arr2(8));
                c.bus.write32(mon + MON_MAP_TO_MAX_VOL, arr2(9));
                c.bus.write32(mon + MON_CLOSE_ON_END, arr2(10));
                c.bus.write32(mon + MON_TWO_PLAYER_PAN, arr2(11));
                c.bus.write32(mon + MON_TWO_PLAYER_SIDE, arr2(12));
                let hi = if seed % 5 == 0 {
                    u64::from(r.next_u32()) << 32
                } else {
                    0
                };
                c.g[A0][0] = hi | u64::from(THIS2);
                c.g[A1][0] = u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
                c.g[T0][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_BaseCtor. --------------------------------------------------------------

    const CTRL3: u32 = DATA + 0x10000;
    const BANK3: u32 = DATA + 0x1c000;
    const SOUND3: u32 = DATA + 0x1d000;

    fn old_base_ctor(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002ab200__generated);
    }

    fn new_base_ctor(c: &mut Cpu) {
        new_into_v0(c, a_ssx_audio_system_base_ctor);
    }

    // Branches: in-charge flag zero / one / high-half-only nonzero; the in-charge path builds
    // the three bases and calls their ctors, the always path calls crowd, music and speech;
    // any of the six calls can unwind; not-in-charge copies the three vtables and rebases the
    // sound-system slot 1 and bank-monitor entries 1 and 5 plus the bank-manager slot 1;
    // the final controller vptr and execFlag writes; the returned `this` keeps noncanonical
    // upper halves. The tables are written into the fixture from the game image.
    #[test]
    fn ssx_audio_system_base_ctor_boundary() {
        fakes::boundary_mapped(
            old_base_ctor,
            new_base_ctor,
            96,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_b200);
                let in_charge: u64 = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_0000_0000,
                };
                let maxcalls = if in_charge == 0 { 3u32 } else { 6u32 };
                let u = (seed as usize / 4) % 8;
                let unwind = if u == 0 {
                    u32::MAX
                } else {
                    ((u - 1) as u32) % maxcalls
                };
                c.bus.write32(UNWIND_AT, unwind);
                fill(c, &mut r, CTRL3, 0x1e00);
                fill(c, &mut r, BANK3, 0x400);
                fill(c, &mut r, SOUND3, 0x40);
                c.bus
                    .write32(CTRL3 + CTRL_MUSIC_PART, CTRL3 + CTRL_STREAM_SYS_AT);
                c.bus.write32(CTRL3 + CTRL_STREAM_SYS_AT, BANK3);
                c.bus.write32(BANK3 + BM_SOUND_SYS_PTR, SOUND3);
                put_table(c, VT_SOUND_SYS_CTRL, &CTRL_SOUND_TABLE);
                put_table(c, VT_BANK_MONITOR_CTRL, &CTRL_MONITOR_TABLE);
                put_table(c, VT_BANK_MGR_CTRL, &CTRL_BANK_TABLE);
                let hi = if seed % 5 == 0 {
                    u64::from(r.next_u32()) << 32
                } else {
                    0
                };
                c.g[A0][0] = hi | u64::from(CTRL3);
                c.g[A1][0] = in_charge;
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
                c.g[T0][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamBuffer_ctor_2. ------------------------------------------------------------------

    const OBJ4: u32 = DATA + 0x10000;
    const PLAYER4: u32 = DATA + 0x10100;
    const VOLCTL4: u32 = DATA + 0x10200;
    const BASEVOL4: u32 = DATA + 0x10300;
    const CUR4: u32 = DATA + 0x10400;
    const SCALE4: u32 = DATA + 0x10800;

    fn old_ctor_2(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002a9c00__generated);
    }

    fn new_ctor_2(c: &mut Cpu) {
        new_into_v0(c, a_stream_buffer_ctor_2);
    }

    // Branches: null volume control (base volume kept and copied to the current option) vs a
    // scale pointer; product below 0 (clamped to 0), in [0, 127) (truncated), and at or above
    // 127 (clamped to 127) including fractional products and PS2 edge floats; the current
    // option's `.vol` clamp for negative, 0..126 and >= 127 base volumes; level index 0..=3;
    // the stream-create call unwinding; the returned `this` keeps noncanonical upper halves and
    // the fifth argument (size) and handle words are compared.
    #[test]
    fn stream_buffer_ctor_2_boundary() {
        fakes::boundary_mapped(
            old_ctor_2,
            new_ctor_2,
            80,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_9c00);
                let inst = seed % 4;
                let case = seed % 10;
                let base_val: i32 = match case {
                    0 => [-5, 0, 5, 126, 127, 128, 1000, i32::MIN][(seed as usize / 10) % 8],
                    1 => 5,
                    2 => 50,
                    3 => 50,
                    4 => 50,
                    5 => -5,
                    6 => 1,
                    7 => r.next_u32() as i32,
                    8 => 3,
                    _ => [-1, -100, 0, 126, 127, 128, 100000][(seed as usize / 10) % 7],
                };
                let scale_bits: Option<u32> = match case {
                    0 => None,
                    1 => Some((-1.0f32).to_bits()),
                    2 => Some(2.5f32.to_bits()),
                    3 => Some(3.0f32.to_bits()),
                    4 => Some(0.5f32.to_bits()),
                    5 => Some((-0.5f32).to_bits()),
                    6 => Some(127.0f32.to_bits()),
                    7 => Some(r.edge_f32()),
                    8 => Some((-2.0f32).to_bits()),
                    _ => None,
                };
                c.bus
                    .write32(UNWIND_AT, if seed % 8 == 0 { 0 } else { u32::MAX });
                c.bus.write32(SCRIPT, r.next_u32());
                fill(c, &mut r, OBJ4, 0x40);
                fill(c, &mut r, PLAYER4, 0x40);
                fill(c, &mut r, VOLCTL4, 0x10);
                fill(c, &mut r, BASEVOL4, 0x40);
                fill(c, &mut r, CUR4, 0xc0);
                fill(c, &mut r, SCALE4, 4);
                c.bus.write32(PLAYER4 + 0x1c, inst);
                c.bus.write32(PLAYER4 + 0x3c, VOLCTL4);
                c.bus.write32(PLAYER4 + 0x38, BASEVOL4);
                c.bus.write32(PLAYER4 + 0x20, CUR4);
                c.bus.write32(BASEVOL4 + 4 * inst, base_val as u32);
                let ctl_ptr = match scale_bits {
                    Some(bits) => {
                        c.bus.write32(SCALE4, bits);
                        SCALE4
                    }
                    None => 0,
                };
                c.bus.write32(VOLCTL4 + 4 * inst, ctl_ptr);
                let hi = if seed % 3 == 0 {
                    u64::from(r.next_u32()) << 32
                } else {
                    0
                };
                c.g[A0][0] = hi | u64::from(OBJ4);
                c.g[A1][0] = u64::from(PLAYER4);
                c.g[A2][0] = if seed % 7 == 0 {
                    0
                } else {
                    u64::from(r.next_u32())
                };
                c.g[A3][0] = u64::from(r.next_u32());
                c.g[T0][0] = u64::from(r.next_u32());
                c.g[T1][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamBuffer_GetRequestPosition / GetRequestLength / IsRequestPending / queries. ------

    const OBJ5: u32 = DATA + 0x10000;

    fn old_request_position(c: &mut Cpu) {
        old_into_f0(c, ee::s08::f_002aa0c0__generated);
    }

    fn new_request_position(c: &mut Cpu) {
        new_into_f0(c, a_stream_buffer_get_request_position);
    }

    // Branches: state 2 (returns the played time converted with cvt.s.w, including values with
    // the high bit set) and other states (0, 1, 3, -1: returns 0.0); the status call unwinding.
    #[test]
    fn stream_buffer_get_request_position_boundary() {
        fakes::boundary_mapped(
            old_request_position,
            new_request_position,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a0c0);
                c.bus
                    .write32(UNWIND_AT, if seed % 7 == 0 { 0 } else { u32::MAX });
                let state = match seed % 6 {
                    0 | 1 => 2u32,
                    2 => 0,
                    3 => 1,
                    4 => 3,
                    _ => 0xffff_ffff,
                };
                c.bus.write32(SCRIPT, state);
                c.bus.write32(SCRIPT + 4, r.next_u32());
                c.bus.write32(SCRIPT + 8, r.next_u32());
                c.bus.write32(SCRIPT + 12, r.next_u32());
                c.bus.write32(SCRIPT + 16, r.next_u32());
                fill(c, &mut r, OBJ5, 0x10);
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_has_buffered(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa150__generated);
    }

    fn new_has_buffered(c: &mut Cpu) {
        new_into_v0(c, a_stream_buffer_has_buffered);
    }

    // Branches: the buffered word (+8, signed) below vs equal to or above `minVal`, with
    // minVal low words 0, 5, 10 and whole-register values including -1, a high-half-only
    // value, a negative value with low 10 and random 64-bit values; the status call unwinding.
    #[test]
    fn stream_buffer_has_buffered_boundary() {
        fakes::boundary_mapped(
            old_has_buffered,
            new_has_buffered,
            80,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a150);
                c.bus
                    .write32(UNWIND_AT, if seed % 7 == 0 { 0 } else { u32::MAX });
                let min_val: u64 = match seed % 8 {
                    0 => 0,
                    1 => 5,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x0000_0001_0000_0000,
                    4 => 10,
                    5 => 0xffff_ffff_0000_000a,
                    6 => 0x0000_0000_8000_0000,
                    _ => (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32()),
                };
                c.bus.write32(SCRIPT, r.next_u32());
                c.bus.write32(SCRIPT + 4, r.next_u32());
                let buffered: i32 =
                    [-1, 0, 5, 10, 127, i32::MAX, i32::MIN][(seed as usize / 8) % 7];
                c.bus.write32(SCRIPT + 8, buffered as u32);
                c.bus.write32(SCRIPT + 12, r.next_u32());
                c.bus.write32(SCRIPT + 16, r.next_u32());
                fill(c, &mut r, OBJ5, 0x10);
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = min_val;
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_is_request_pending(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa188__generated);
    }

    fn new_is_request_pending(c: &mut Cpu) {
        new_into_v0(c, a_stream_buffer_is_request_pending);
    }

    // Branches: state 1 (true) vs 2, 0, 3, -1, 0x8000_0000 (false); the status call unwinding.
    #[test]
    fn stream_buffer_is_request_pending_boundary() {
        fakes::boundary_mapped(
            old_is_request_pending,
            new_is_request_pending,
            48,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a188);
                c.bus
                    .write32(UNWIND_AT, if seed % 5 == 0 { 0 } else { u32::MAX });
                let state = match seed % 6 {
                    0 | 1 => 1u32,
                    2 => 0,
                    3 => 2,
                    4 => 3,
                    _ => 0x8000_0000,
                };
                c.bus.write32(SCRIPT, state);
                for i in 1..5 {
                    c.bus.write32(SCRIPT + 4 * i, r.next_u32());
                }
                fill(c, &mut r, OBJ5, 0x10);
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_clear_prebuffer(c: &mut Cpu) {
        ee::s08::f_002aa1e8__generated(c);
    }

    fn new_clear_prebuffer(c: &mut Cpu) {
        a_stream_buffer_clear_prebuffer(c);
    }

    // Branches: the status word 1 request handle (including negative/high-bit values); the
    // status call or the modifyhold call unwinding.
    #[test]
    fn stream_buffer_clear_prebuffer_boundary() {
        fakes::boundary_mapped(
            old_clear_prebuffer,
            new_clear_prebuffer,
            48,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a1e8);
                c.bus.write32(
                    UNWIND_AT,
                    match seed % 5 {
                        0 => 0,
                        1 => 1,
                        _ => u32::MAX,
                    },
                );
                c.bus.write32(SCRIPT, r.next_u32());
                c.bus.write32(SCRIPT + 4, r.next_u32());
                c.bus.write32(SCRIPT + 8, r.next_u32());
                c.bus.write32(SCRIPT + 12, r.next_u32());
                c.bus.write32(SCRIPT + 16, r.next_u32());
                fill(c, &mut r, OBJ5, 0x10);
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_clear_prebuffer_handle(c: &mut Cpu) {
        ee::s08::f_002aa240__generated(c);
    }

    fn new_clear_prebuffer_handle(c: &mut Cpu) {
        a_stream_buffer_clear_prebuffer_handle(c);
    }

    // Branches: the forwarded request handle in a1 with random low/high halves (the old body
    // moves the whole a1 to a0); modifyhold unwinding.
    #[test]
    fn stream_buffer_clear_prebuffer_handle_boundary() {
        fakes::boundary_mapped(
            old_clear_prebuffer_handle,
            new_clear_prebuffer_handle,
            32,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a240);
                c.bus
                    .write32(UNWIND_AT, if seed % 5 == 0 { 0 } else { u32::MAX });
                c.g[A0][0] = u64::from(r.next_u32()); // self is ignored
                c.g[A1][0] = if seed % 2 == 0 {
                    u64::from(r.next_u32())
                } else {
                    (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32())
                };
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_request_length(c: &mut Cpu) {
        old_into_f0(c, ee::s08::f_002aa260__generated);
    }

    fn new_request_length(c: &mut Cpu) {
        new_into_f0(c, a_stream_buffer_get_request_length);
    }

    // Branches: state 2 (returned as `(float)(int)(a + b)` with the 32-bit sum wrapping and
    // sign-extended) vs other states (0.0); the two status words sum over overflow/negative
    // pairs; the status call unwinding.
    #[test]
    fn stream_buffer_get_request_length_boundary() {
        fakes::boundary_mapped(
            old_request_length,
            new_request_length,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a260);
                c.bus
                    .write32(UNWIND_AT, if seed % 7 == 0 { 0 } else { u32::MAX });
                let state = match seed % 4 {
                    0 | 1 => 2u32,
                    2 => 0,
                    _ => 3,
                };
                let (a, b): (u32, u32) = match seed % 5 {
                    0 => (0x7fff_ffff, 1),
                    1 => ((-5i32) as u32, 3),
                    2 => (r.next_u32(), r.next_u32()),
                    3 => (0x8000_0000, 0x8000_0000),
                    _ => (r.next_u32(), r.next_u32()),
                };
                c.bus.write32(SCRIPT, state);
                c.bus.write32(SCRIPT + 4, a);
                c.bus.write32(SCRIPT + 8, b);
                c.bus.write32(SCRIPT + 12, r.next_u32());
                c.bus.write32(SCRIPT + 16, r.next_u32());
                fill(c, &mut r, OBJ5, 0x10);
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamBuffer_Pause / Resume. ----------------------------------------------------------

    fn old_pause(c: &mut Cpu) {
        ee::s08::f_002aa2b0__generated(c);
    }

    fn new_pause(c: &mut Cpu) {
        a_stream_buffer_pause(c);
    }

    fn old_resume(c: &mut Cpu) {
        ee::s08::f_002aa2e8__generated(c);
    }

    fn new_resume(c: &mut Cpu) {
        a_stream_buffer_resume(c);
    }

    fn pause_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = begin(c, seed, entry);
        let unwind = match seed % 8 {
            0 => u32::MAX,
            1 => 0,
            2 => 1,
            3 => 2,
            _ => u32::MAX,
        };
        c.bus.write32(UNWIND_AT, unwind);
        fill(c, &mut r, OBJ5, 0x40);
        c.bus.write32(OBJ5 + SB_HANDLE, r.next_u32());
        if seed % 3 == 0 {
            c.bus.write32(OBJ5 + SB_HANDLE, r.next_u32());
            c.bus.write32(LOCK_TARGET, OBJ5 + SB_HANDLE);
            c.bus.write32(LOCK_VALUE, r.next_u32());
        }
        c.g[A0][0] = u64::from(OBJ5);
        c.g[A1][0] = u64::from(r.next_u32());
        c.g[A2][0] = u64::from(r.next_u32());
        c.g[A3][0] = u64::from(r.next_u32());
    }

    // Branches: lock, pitchmult and unlock calls in order; the handle is re-read after the lock
    // (the lock fake changes it on some seeds); each call can unwind.
    #[test]
    fn stream_buffer_pause_boundary() {
        fakes::boundary_mapped(
            old_pause,
            new_pause,
            48,
            &|c, seed| pause_setup(c, seed, 0x002a_a2b0),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: as Pause, with pitch multiplier 0x1000.
    #[test]
    fn stream_buffer_resume_boundary() {
        fakes::boundary_mapped(
            old_resume,
            new_resume,
            48,
            &|c, seed| pause_setup(c, seed, 0x002a_a2e8),
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamBuffer_SetStreamParam. ----------------------------------------------------------

    fn old_set_stream_param(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa448__generated);
    }

    fn new_set_stream_param(c: &mut Cpu) {
        new_into_v0(c, a_stream_buffer_set_stream_param);
    }

    // Branches: lock, timemult and unlock calls; the handle re-read after the lock (mutated by
    // the lock fake on some seeds); the timemult call returning a noncanonical whole 64-bit
    // result that must survive the unlock call (and is lost when unlock unwinds, as in the old
    // body); each call can unwind.
    #[test]
    fn stream_buffer_set_stream_param_boundary() {
        fakes::boundary_mapped(
            old_set_stream_param,
            new_set_stream_param,
            48,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a448);
                let unwind = match seed % 8 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    _ => u32::MAX,
                };
                c.bus.write32(UNWIND_AT, unwind);
                c.bus.write32(SCRIPT, r.next_u32());
                c.bus.write32(SCRIPT + 4, r.next_u32());
                fill(c, &mut r, OBJ5, 0x40);
                let handle = r.next_u32();
                c.bus.write32(OBJ5 + SB_HANDLE, handle);
                if seed % 3 == 0 {
                    c.bus.write32(LOCK_TARGET, OBJ5 + SB_HANDLE);
                    c.bus.write32(LOCK_VALUE, r.next_u32());
                }
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = if seed % 2 == 0 {
                    u64::from(r.next_u32())
                } else {
                    (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32())
                };
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamBuffer_QueueFromBig. ------------------------------------------------------------

    fn old_queue_from_big(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa398__generated);
    }

    fn new_queue_from_big(c: &mut Cpu) {
        new_into_v0(c, a_stream_buffer_queue_from_big);
    }

    // Branches: no big-file decoder (returns whole 0, no calls); a decoder (BIG_locateentry
    // writes its offset word into the stack slot, then queuefile gets the big-file name at
    // this+0x14 and off+n, and its whole 64-bit answer is returned); each call unwinding.
    #[test]
    fn stream_buffer_queue_from_big_boundary() {
        fakes::boundary_mapped(
            old_queue_from_big,
            new_queue_from_big,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a398);
                let has_decoder = seed % 3 != 0;
                let unwind = if !has_decoder {
                    u32::MAX
                } else {
                    match seed % 5 {
                        0 => u32::MAX,
                        1 => 0,
                        2 => 1,
                        _ => u32::MAX,
                    }
                };
                c.bus.write32(UNWIND_AT, unwind);
                c.bus.write32(SCRIPT, r.next_u32());
                c.bus.write32(SCRIPT + 4, r.next_u32());
                c.bus.write32(SCRIPT + 8, r.next_u32());
                fill(c, &mut r, OBJ5, 0x100);
                c.bus.write32(
                    OBJ5 + SB_BIG_HEADER,
                    if has_decoder { r.next_u32() | 1 } else { 0 },
                );
                c.bus.write32(OBJ5 + SB_HANDLE, r.next_u32());
                c.g[A0][0] = u64::from(OBJ5);
                c.g[A1][0] = u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = if seed % 4 == 0 {
                    (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32())
                } else {
                    u64::from(r.next_u32())
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamArray_CreateStreamEx. -----------------------------------------------------------

    const THIS6: u32 = DATA + 0x10000;
    const TBL6: u32 = DATA + 0x10200;
    const BANK6: u32 = DATA + 0x11000;

    fn old_create_stream_ex(c: &mut Cpu) {
        old_into_v0(c, ee::s08::f_002aa870__generated);
    }

    fn new_create_stream_ex(c: &mut Cpu) {
        new_into_v0(c, a_stream_array_create_stream_ex);
    }

    // Branches: level index 0..=5 into the table slot; allocation returns a fixture object;
    // the constructor call gets the parent's monitor pointer, the memory/size/n/maxChunks
    // arguments (n and maxChunks recorded by the fake) and returns a noncanonical whole 64-bit
    // pointer that is stored in the slot (low word) and returned whole; the allocator or the
    // constructor unwinding.
    #[test]
    fn stream_array_create_stream_ex_boundary() {
        fakes::boundary_mapped(
            old_create_stream_ex,
            new_create_stream_ex,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x002a_a870);
                let unwind = match seed % 6 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    _ => u32::MAX,
                };
                c.bus.write32(UNWIND_AT, unwind);
                c.bus.write32(SCRIPT, r.next_u32());
                c.bus.write32(SCRIPT + 4, r.next_u32());
                fill(c, &mut r, THIS6, 0x40);
                fill(c, &mut r, TBL6, 0x40);
                c.bus.write32(THIS6, BANK6);
                c.bus.write32(THIS6 + SA_STREAMS, TBL6);
                c.g[A0][0] = u64::from(THIS6);
                c.g[A1][0] = u64::from(seed % 6);
                c.g[A2][0] = u64::from(r.next_u32());
                c.g[A3][0] = u64::from(r.next_u32());
                c.g[T0][0] = u64::from(r.next_u32());
                c.g[T1][0] = u64::from(r.next_u32());
                c.g[T2][0] = u64::from(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }
}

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
//! The named members of the audio system (the stream array's count and table, the play options,
//! `execFlag`) are typed through `ssx3_game_base::audio`, the virtual-base pointers through
//! `ssx3_game_base::vbase` (the typed word once the audio system adopted it); the vptrs stay
//! guest words, and a pointer into the play options handed to `memset` is lent.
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

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::guest_call;
use crate::ps2f::FpuF32;
use crate::streamsys::{
    STATE_PLAYING, STATE_QUEUED, applied_gain_bits, stream_buffer_get_request_status_value,
    stream_buffer_get_status_value,
};
use crate::streamsys_2::{opts, opts_inst, opts_mut, stream_table};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{STREAM_SYS, read_audio_base, with_audio, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_sys::ealib::big_find_entry_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SNDSTRM_QUEUE_FILE: u32 = 0x003b_78d8;
const SNDSTRM_MODIFY_HOLD: u32 = 0x003b_7d80;
const MUSIC_SYS_CTOR: u32 = 0x002b_28c0;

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

/// `cBankManager` / `cBankMonitor` (`cSndPlayOpts`) layout.
const BM_MON: u32 = 0x01d8;
const BM_VPTR: u32 = 0x01d4;
const BM_MONITOR_VPTR: u32 = 0x0ab0;
/// `lw(bank + 0x1d8)` is the virtual-base pointer to the `cSoundSys`; its vptr is at `+4`.
const BM_SOUND_SYS_PTR: u32 = 0x01d8;
const MON_DEFAULT: u32 = 0x04;
const MON_POSITION: u32 = 0x24;
const MON_CALLBACK: u32 = 0x40;
const BM_MON_OFF: u32 = BM_MON;

/// The sound playback option record size (`SNDPLAYOPTS`) and the delay option size.
const PLAY_OPT_SIZE: u32 = 0x18;
const DELAY_OPT_SIZE: u32 = 0x10;
const OPT_VOL: u32 = 0x00;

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

/// The old bodies' `mtc1`/`cvt.s.w` of a status word: the raw word as a signed integer.
fn status_float(word: u32) -> FpuF32 {
    FpuF32::from_i32(word as i32)
}

/// `cStreamSys::mNumStreams` of the stream array `this`.
fn stream_count(c: &mut Cpu, this: u32) -> i32 {
    read_audio_base(c, this, STREAM_SYS, |a| a.stream_num_streams)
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
        set_vbase(c, t.wrapping_add(SA_VBASE), bank_mgr);
        set_vbase(c, t.wrapping_add(SA_BANK_AT), sound_sys);
        crate::streamsys::call_sound_manager_ref_ctor(c, sound_sys, audio_mode)?;
        let bank = vbase(c, t);
        crate::bankmanager_3::call_snd_bank_man_ctor(c, bank, 0, max_banks, audio_mode)?;
    }

    let bank = vbase(c, t);
    let sound = vbase(c, bank.wrapping_add(BM_SOUND_SYS_PTR));
    wr32(c, sound.wrapping_add(4), VT_SOUND_SYS_STREAM);
    let bank = vbase(c, t);
    wr32(
        c,
        bank.wrapping_add(BM_MONITOR_VPTR),
        VT_BANK_MONITOR_STREAM,
    );
    let bank = vbase(c, t);
    wr32(c, bank.wrapping_add(BM_VPTR), VT_BANK_MGR_STREAM);

    // The not-in-charge vtable copies live in the old frame and their addresses stay in the
    // object's vptrs: the frame is lent at its old size and offsets until the body ends.
    scratch::lend(c, 0xc0, |c, scratch| -> R<u64> {
        if in_charge == 0 {
            // g++ 2.95's not-in-charge vtable fix-up: two stack copies with rebased slot-1 deltas.
            let sound_copy = scratch;
            let bank_copy = scratch.wrapping_add(0x20);

            copy_table(c, VT_SOUND_SYS_STREAM, sound_copy, 4);
            let raw1 = c.lhu(VT_SOUND_SYS_STREAM.wrapping_add(8)) as u32;
            let bank1 = vbase(c, t);
            let sound1 = vbase(c, bank1.wrapping_add(BM_SOUND_SYS_PTR));
            wr32(c, sound1.wrapping_add(4), sound_copy);
            let bank2 = vbase(c, t);
            let sound2 = vbase(c, bank2.wrapping_add(BM_SOUND_SYS_PTR));
            let adjust1 = t.wrapping_sub(sound2.wrapping_sub(SA_SOUND_SYS));
            let delta1 = raw1.wrapping_add(adjust1);
            copy_table(c, VT_BANK_MGR_STREAM, bank_copy, 7);
            c.sh(sound_copy.wrapping_add(8), delta1 as u64);
            wr32(c, bank2.wrapping_add(BM_VPTR), bank_copy);
            let raw2 = c.lhu(VT_BANK_MGR_STREAM.wrapping_add(8)) as u32;
            let bank3 = vbase(c, t);
            let adjust2 = t.wrapping_sub(bank3.wrapping_sub(SA_BANK_MANAGER));
            let delta2 = raw2.wrapping_add(adjust2);
            c.sh(bank_copy.wrapping_add(8), delta2 as u64);
        }

        with_audio_base(c, t, STREAM_SYS, |a| a.stream_num_streams = count as i32);
        let size = count.wrapping_shl(2);
        let allocated =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, size, STREAM_ARRAY_TAG, 0, 0)?;
        with_audio_base(c, t, STREAM_SYS, |a| a.stream_instance = allocated);

        let n = i64::from(stream_count(c, t));
        if n > 0 {
            let mut base = stream_table(c, t);
            let mut i: u32 = 0;
            loop {
                let slot = base.wrapping_add(i.wrapping_shl(2));
                wr32(c, slot, 0);
                i = i.wrapping_add(1);
                let count_now = i64::from(stream_count(c, t));
                if (sx(i) as i64) < count_now {
                    base = stream_table(c, t);
                } else {
                    break;
                }
            }
        }
        Ok(this)
    })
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
    let bank = vbase(c, this);
    // The bank manager's `cBankMonitor` is the audio system's `cSndPlayOpts`.
    let st = bank.wrapping_add(BM_MON_OFF);

    // mInst++ and copy mDefault into mCurrent[mInst] (three qwords, in order).
    let inst0 = opts_inst(c, st);
    opts_mut(c, st, |a| a.opts_inst = inst0.wrapping_add(1) as i32);
    let inst = opts_inst(c, st);
    let current = opts(c, st, |a| a.opts_current);
    let dst = current.wrapping_add(inst.wrapping_mul(PLAY_OPT_SIZE));
    let src = st.wrapping_add(MON_DEFAULT);
    for chunk in [0u32, 8, 16] {
        let q = load_u64_at(c, src.wrapping_add(chunk));
        store_u64_at(c, dst.wrapping_add(chunk), q);
    }

    // mPosition[mInst] = 0 (embedded array).
    let inst = opts_inst(c, st);
    if (inst as usize) < 4 {
        opts_mut(c, st, |a| a.opts_position[inst as usize] = 0);
    } else {
        wr32(
            c,
            st.wrapping_add(MON_POSITION)
                .wrapping_add(inst.wrapping_shl(2)),
            0,
        );
    }
    // mPosStatic[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_pos_static);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mBaseVol[mInst] = (signed char)mCurrent[mInst].vol.
    let inst_a = opts_inst(c, st);
    let inst_b = opts_inst(c, st);
    let current = opts(c, st, |a| a.opts_current);
    let base_vol = opts(c, st, |a| a.opts_base_vol);
    let cur_addr = current.wrapping_add(inst_a.wrapping_mul(PLAY_OPT_SIZE));
    let bvol_addr = base_vol.wrapping_add(inst_b.wrapping_shl(2));
    let vol = c.lb(cur_addr.wrapping_add(OPT_VOL));
    c.sw(bvol_addr, vol);
    // mVolControl[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_vol_control);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);

    // memset(&mCallback[mInst], 0, 8).
    let inst = opts_inst(c, st);
    let cb = st
        .wrapping_add(MON_CALLBACK)
        .wrapping_add(inst.wrapping_shl(3));
    c.lend_at(&[cb], |c| ssx3_game_libc::mem::call_memset(c, cb, 0, 8))?;

    // mPtr[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_ptr);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mViewport[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_viewport);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mVanish[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_vanish);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mRadius[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_radius);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mDelay[mInst]: count 0, then mTime = 100, mFeedback = 90, mLevel = 50.
    for (field, value) in [
        (4, 0),
        (0, DELAY_TIME),
        (8, DELAY_FEEDBACK),
        (0xc, DELAY_LEVEL),
    ] {
        let inst = opts_inst(c, st);
        let ptr = opts(c, st, |a| a.opts_delay);
        wr32(
            c,
            ptr.wrapping_add(inst.wrapping_mul(DELAY_OPT_SIZE))
                .wrapping_add(field),
            value,
        );
    }
    // mExternalVol[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_external_vol);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mTwoPlayerPan[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_two_player_pan);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mTwoPlayerSide[mInst] = 0.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_two_player_side);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 0);
    // mMapToMaxVol[mInst] = 127.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_map_to_max_vol);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), MAP_TO_MAX_VOL);
    // mCloseOnEnd[mInst] = 1.
    let inst = opts_inst(c, st);
    let ptr = opts(c, st, |a| a.opts_close_on_end);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), 1);

    // mVolControl[mInst] = volControl (the bank manager pointer is reloaded).
    let bank2 = vbase(c, this);
    let st2 = bank2.wrapping_add(BM_MON_OFF);
    let inst = opts_inst(c, st2);
    let ptr = opts(c, st2, |a| a.opts_vol_control);
    wr32(c, ptr.wrapping_add(inst.wrapping_shl(2)), vol_control);

    crate::streamsys::call_stream_array_create_stream(c, this, stream_index, mem_type, buff_space)?;

    // mInst-- (the bank manager pointer is reloaded after the call).
    let bank3 = vbase(c, this);
    let st3 = bank3.wrapping_add(BM_MON_OFF);
    let inst = opts_inst(c, st3);
    let new_inst = inst.wrapping_sub(1);
    opts_mut(c, st3, |a| a.opts_inst = new_inst as i32);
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
        set_vbase(c, t, bank_mgr);
        set_vbase(c, t.wrapping_add(CTRL_STREAM_SYS_AT), bank_mgr);
        set_vbase(c, t.wrapping_add(CTRL_BANK_PTR_AT), sound_sys);
        set_vbase(c, t.wrapping_add(CTRL_MUSIC_PART), stream_sys);
        set_vbase(c, t.wrapping_add(CTRL_SPEECH_PART), stream_sys);
        crate::streamsys::call_sound_manager_ref_ctor(c, sound_sys, audio_mode)?;
        let bank = vbase(c, t.wrapping_add(CTRL_STREAM_SYS_AT));
        crate::bankmanager_3::call_snd_bank_man_ctor(c, bank, 0, max_banks, audio_mode)?;
        let stream = vbase(c, t.wrapping_add(CTRL_SPEECH_PART));
        call_stream_array_ctor(c, stream, 0, max_banks, max_streams, audio_mode)?;
    }

    crate::soundsys_25::call_crowd_audio_ctor(c, t, 0, max_banks, max_streams, audio_mode)?;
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
    crate::bankmonitor_8::call_speech_system_ctor(
        c,
        t.wrapping_add(CTRL_SPEECH_PART),
        0,
        max_banks,
        max_streams,
        audio_mode,
    )?;

    // Patch the sound-system, bank-monitor and bank-manager vptrs.
    let p = vbase(c, t.wrapping_add(CTRL_MUSIC_PART));
    let bank = vbase(c, p);
    let sound = vbase(c, bank.wrapping_add(BM_SOUND_SYS_PTR));
    wr32(c, sound.wrapping_add(4), VT_SOUND_SYS_CTRL);
    let p = vbase(c, t.wrapping_add(CTRL_MUSIC_PART));
    let bank = vbase(c, p);
    wr32(c, bank.wrapping_add(BM_MONITOR_VPTR), VT_BANK_MONITOR_CTRL);
    let p = vbase(c, t.wrapping_add(CTRL_MUSIC_PART));
    let bank = vbase(c, p);
    wr32(c, bank.wrapping_add(BM_VPTR), VT_BANK_MGR_CTRL);

    // The not-in-charge vtable copies live in the old frame and their addresses stay in the
    // object's vptrs: the frame is lent at its old size and offsets until the body ends.
    scratch::lend(c, 0x100, |c, scratch| -> R<u64> {
        if in_charge == 0 {
            let sound_copy = scratch;
            let monitor_copy = scratch.wrapping_add(0x20);
            let manager_copy = scratch.wrapping_add(0x60);

            copy_table(c, VT_SOUND_SYS_CTRL, sound_copy, 4);
            let p1 = vbase(c, t.wrapping_add(CTRL_MUSIC_PART));
            let bank1 = vbase(c, p1);
            let sound1 = vbase(c, bank1.wrapping_add(BM_SOUND_SYS_PTR));
            let raw1 = c.lhu(VT_SOUND_SYS_CTRL.wrapping_add(8)) as u32;
            wr32(c, sound1.wrapping_add(4), sound_copy);
            let p2 = vbase(c, t.wrapping_add(CTRL_MUSIC_PART));
            let bank2 = vbase(c, p2);
            let sound2 = vbase(c, bank2.wrapping_add(BM_SOUND_SYS_PTR));
            let adjust1 = t.wrapping_sub(sound2.wrapping_sub(CTRL_SOUND_SYS_AT));
            let delta1 = raw1.wrapping_add(adjust1);

            copy_table(c, VT_BANK_MONITOR_CTRL, monitor_copy, 8);
            c.sh(sound_copy.wrapping_add(8), delta1 as u64);
            let bank2b = vbase(c, p2);
            wr32(c, bank2b.wrapping_add(BM_MONITOR_VPTR), monitor_copy);

            let p3 = vbase(c, t.wrapping_add(CTRL_MUSIC_PART));
            let raw_e1 = c.lhu(VT_BANK_MONITOR_CTRL.wrapping_add(8)) as u32;
            let raw_e5 = c.lhu(VT_BANK_MONITOR_CTRL.wrapping_add(0x28)) as u32;
            let bank3 = vbase(c, p3);
            let adjust2 = t.wrapping_sub(bank3.wrapping_sub(CTRL_BANK_MANAGER_AT));
            let delta_e1 = raw_e1.wrapping_add(adjust2);
            let delta_e5 = raw_e5.wrapping_add(adjust2);

            copy_table(c, VT_BANK_MGR_CTRL, manager_copy, 7);
            c.sh(monitor_copy.wrapping_add(8), delta_e1 as u64);
            c.sh(monitor_copy.wrapping_add(0x28), delta_e5 as u64);
            let raw3 = c.lhu(VT_BANK_MGR_CTRL.wrapping_add(8)) as u32;
            let bank3b = vbase(c, p3);
            let delta3 = raw3.wrapping_add(adjust2);
            wr32(c, bank3b.wrapping_add(BM_VPTR), manager_copy);
            c.sh(manager_copy.wrapping_add(8), delta3 as u64);
        }

        wr32(c, t.wrapping_add(CTRL_MUSIC_VPTR), VT_CTRL_MUSIC);
        wr32(c, t.wrapping_add(CTRL_SPEECH_VPTR), VT_CTRL_SPEECH);
        wr32(c, t.wrapping_add(CTRL_VPTR_0C), VT_CTRL_0C);
        with_audio(c, t, |a| a.exec_flag = 0);
        Ok(this)
    })
}

/// `cStreamInstance::cStreamInstance1(cSndPlayOpts *p, char *mem, int size, int n, int maxChunks)`
/// (0x002a9c00, `StreamBuffer_ctor_2`): copies the volume control from the play options, scales
/// the level's base volume by it (clamped to 0..127 with PS2 FPU arithmetic) and writes the
/// clamped current `.vol` byte (the null-control path skips both), keeps `mem` as an external
/// buffer and opens the SND stream.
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

    let inst = opts_inst(c, player);
    let vol_array = opts(c, player, |a| a.opts_vol_control);
    let vol_control = rd32(c, vol_array.wrapping_add(inst.wrapping_shl(2)));
    wr32(c, t.wrapping_add(SB_VOL_CONTROL), vol_control);

    let inst = opts_inst(c, player);
    let base_vol_ptr = opts(c, player, |a| a.opts_base_vol);
    let base_vol = rd32(c, base_vol_ptr.wrapping_add(inst.wrapping_shl(2)));
    wr8(c, t.wrapping_add(SB_BASE_VOL), base_vol);

    if vol_control != 0 {
        // An applied volume of the audio system, handed out by address.
        let scale_word = applied_gain_bits(c, vol_control);
        let scale = FpuF32(scale_word);
        let limit = FpuF32(0x42fe_0000); // 127.0f
        let inst_a = opts_inst(c, player);
        let base_ptr = opts(c, player, |a| a.opts_base_vol);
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

        // p->mCurrent[mInst].vol = clamp(p->mBaseVol[mInst], 0, 127).
        // Only done when there is a volume-control scale (the old body's early
        // exit on a null mVolControl skips this store too).
        let inst = opts_inst(c, player);
        let current = opts(c, player, |a| a.opts_current);
        let base_vol_ptr = opts(c, player, |a| a.opts_base_vol);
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
    }

    wr32(c, t.wrapping_add(SB_BUFFER), mem);
    wr32(c, t.wrapping_add(SB_EXTERNAL), 1);

    // The old body reloads mInst and mCurrent after the clamp store.
    let inst = opts_inst(c, player);
    let current = opts(c, player, |a| a.opts_current);
    let desc = current.wrapping_add(inst.wrapping_mul(PLAY_OPT_SIZE));
    let handle = ssx3_game_sys::sndstrm::call_adapt_create(c, desc, n, max_chunks, mem, size)?;
    wr32(c, t.wrapping_add(SB_HANDLE), handle);
    Ok(this)
}

// --- Small stream queries. ---------------------------------------------------------------------

/// `float cStreamInstance::GetTime()` (0x002aa0c0, `StreamBuffer_GetRequestPosition`): the
/// played milliseconds of the current request while it plays, else 0.0.
pub fn stream_buffer_get_request_position(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let request = stream_buffer_get_request_status_value(c, this)?;
    Ok(if request.state == STATE_PLAYING {
        status_float(request.position_ms)
    } else {
        FpuF32::ZERO
    })
}

/// `bool cStreamInstance::IsBufferFilled(int minVal)` (0x002aa150,
/// `StreamBuffer_HasBuffered`): whether the stream has at least `min_ms` milliseconds buffered.
/// `min_ms` is compared as a whole signed register.
pub fn stream_buffer_has_buffered(c: &mut Cpu, this: u32, min_ms: u64) -> R<bool> {
    let stream = stream_buffer_get_status_value(c, this)?;
    Ok(i64::from(stream.buffered_ms as i32) >= min_ms as i64)
}

/// `bool cStreamInstance::IsCurrRequestedRead()` (0x002aa188, `StreamBuffer_IsRequestPending`):
/// whether the current request is still queued.
pub fn stream_buffer_is_request_pending(c: &mut Cpu, this: u32) -> R<bool> {
    Ok(stream_buffer_get_request_status_value(c, this)?.state == STATE_QUEUED)
}

/// `void cStreamInstance::ReleaseHold()` (0x002aa1e8, `StreamBuffer_ClearPrebuffer`): let the
/// stream's current request play without waiting for more data. Returns the `v0` that
/// `SNDSTRM_modifyhold` leaves.
pub fn stream_buffer_clear_prebuffer(c: &mut Cpu, this: u32) -> R<u64> {
    let stream = stream_buffer_get_status_value(c, this)?;
    // `SNDSTRM_modifyhold` may leave `v0` alone; the game has the status code in it.
    c.g[V0][0] = sx(stream.code);
    guest_call::call_words(c, SNDSTRM_MODIFY_HOLD, &[sx(stream.request_handle), 0])
}

/// `void cStreamInstance::ReleaseHold1(int requestHandle)` (0x002aa240,
/// `StreamBuffer_ClearPrebufferHandle`): `SNDSTRM_modifyhold(requestHandle, 0)`.
pub fn stream_buffer_clear_prebuffer_handle(c: &mut Cpu, handle: u32) -> R<()> {
    ssx3_game_sys::sndstrm::call_adapt_set_prebuffer(c, handle, 0)?;
    Ok(())
}

/// `float cStreamInstance::GetRequestLength()` (0x002aa260, `StreamBuffer_GetRequestLength`):
/// the sum of the current request's played and remaining milliseconds while it plays, else 0.0.
/// They are added as 32-bit integers.
pub fn stream_buffer_get_request_length(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let request = stream_buffer_get_request_status_value(c, this)?;
    Ok(if request.state == STATE_PLAYING {
        status_float(request.position_ms.wrapping_add(request.remaining_ms))
    } else {
        FpuF32::ZERO
    })
}

/// `void cStreamInstance::Pause()` (0x002aa2b0, `StreamBuffer_Pause`): under the sound lock,
/// sets the stream's pitch multiplier to 0.
pub fn stream_buffer_pause(c: &mut Cpu, this: u32) -> R<()> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    ssx3_game_sys::sndstrm::call_adapt_set_pitch(c, handle, 0)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

/// `void cStreamInstance::Resume()` (0x002aa2e8, `StreamBuffer_Resume`): as `Pause`, with the
/// pitch multiplier 0x1000.
pub fn stream_buffer_resume(c: &mut Cpu, this: u32) -> R<()> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    ssx3_game_sys::sndstrm::call_adapt_set_pitch(c, handle, RESUME_PITCH)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

/// `int cStreamInstance::Queue1(int holdTime, int element, int off)` (0x002aa398,
/// `StreamBuffer_QueueFromBig`): queue entry `element` of the open big file on the buffer's
/// stream, from `off` past the entry's start; an entry the big file does not have starts at 0.
/// Returns 0 without a big file, else the `v0` that `SNDSTRM_queuefile` leaves.
pub fn stream_buffer_queue_from_big(
    c: &mut Cpu,
    this: u32,
    hold_time: u64,
    element: u32,
    off: u32,
) -> R<u64> {
    let big_file = rd32(c, this.wrapping_add(SB_BIG_HEADER));
    if big_file == 0 {
        return Ok(0);
    }
    let entry = big_find_entry_value(c, big_file, 0, element)?;
    // `SNDSTRM_queuefile` may leave `v0` alone; the game has the lookup's answer in it.
    c.g[V0][0] = sx(entry.name);
    let handle = sx(rd32(c, this.wrapping_add(SB_HANDLE)));
    let name = sx(this.wrapping_add(SB_BIG_NAME));
    let off = sx(off.wrapping_add(entry.offset));
    guest_call::call_words(c, SNDSTRM_QUEUE_FILE, &[handle, hold_time, name, off])
}

/// `int cStreamInstance::TimeMult(int multAmount)` (0x002aa448,
/// `StreamBuffer_SetStreamParam`): under the sound lock, multiplies the stream's timing and
/// returns the driver's whole `v0`.
pub fn stream_buffer_set_stream_param(c: &mut Cpu, this: u32, mult: u32) -> R<u64> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    ssx3_game_sys::sndstrm::call_adapt_set_channel_param6a(c, handle, mult)?;
    let result = c.g[V0][0];
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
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
    let table = stream_table(c, this);
    let slot = table.wrapping_add(idx.wrapping_shl(2));
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        STREAM_BUFFER_SIZE,
        STREAM_BUFFER_TAG,
        heap,
        0,
    )?;
    let bank = vbase(c, this);
    let player = bank.wrapping_add(BM_SOUND_SYS_PTR);
    call_stream_buffer_ctor_2(c, object, player, mem, size, n, max_chunks)?;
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
    adapt(c, e_stream_array_ctor)
}

fn e_stream_array_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_array_ctor(
        c,
        a.d(0),
        a.d(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_stream_array_create_stream_default_params(c: &mut Cpu) {
    adapt(c, e_stream_array_create_stream_default_params)
}

fn e_stream_array_create_stream_default_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_array_create_stream_default_params(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_ssx_audio_system_base_ctor(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_base_ctor)
}

fn e_ssx_audio_system_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ssx_audio_system_base_ctor(
        c,
        a.d(0),
        a.d(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_stream_buffer_ctor_2(c: &mut Cpu) {
    adapt(c, e_stream_buffer_ctor_2)
}

fn e_stream_buffer_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_buffer_ctor_2(
        c,
        a.d(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}

fn a_stream_buffer_get_request_position(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_request_position)
}

fn e_stream_buffer_get_request_position(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(stream_buffer_get_request_position(c, a.w(0))?))
}

fn a_stream_buffer_has_buffered(c: &mut Cpu) {
    adapt(c, e_stream_buffer_has_buffered)
}

fn e_stream_buffer_has_buffered(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_buffer_has_buffered(c, a.w(0), a.d(1)).map(u32::from)?,
    ))
}

fn a_stream_buffer_is_request_pending(c: &mut Cpu) {
    adapt(c, e_stream_buffer_is_request_pending)
}

fn e_stream_buffer_is_request_pending(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_buffer_is_request_pending(c, a.w(0)).map(u32::from)?,
    ))
}

fn a_stream_buffer_clear_prebuffer(c: &mut Cpu) {
    adapt(c, e_stream_buffer_clear_prebuffer)
}

fn e_stream_buffer_clear_prebuffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_buffer_clear_prebuffer(c, a.w(0))?))
}

fn a_stream_buffer_clear_prebuffer_handle(c: &mut Cpu) {
    adapt(c, e_stream_buffer_clear_prebuffer_handle)
}

fn e_stream_buffer_clear_prebuffer_handle(c: &mut Cpu, a: &Args) -> Done {
    let handle = a.w(1);
    stream_buffer_clear_prebuffer_handle(c, handle)?;
    Ok(Out::VOID)
}

fn a_stream_buffer_get_request_length(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_request_length)
}

fn e_stream_buffer_get_request_length(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(stream_buffer_get_request_length(c, a.w(0))?))
}

fn a_stream_buffer_pause(c: &mut Cpu) {
    adapt(c, e_stream_buffer_pause)
}

fn e_stream_buffer_pause(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_pause(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_resume(c: &mut Cpu) {
    adapt(c, e_stream_buffer_resume)
}

fn e_stream_buffer_resume(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_resume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_queue_from_big(c: &mut Cpu) {
    adapt(c, e_stream_buffer_queue_from_big)
}

fn e_stream_buffer_queue_from_big(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_buffer_queue_from_big(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_stream_buffer_set_stream_param(c: &mut Cpu) {
    adapt(c, e_stream_buffer_set_stream_param)
}

fn e_stream_buffer_set_stream_param(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.w(1);
    Ok(Out::raw(stream_buffer_set_stream_param(c, a0, a1)?))
}

fn a_stream_array_create_stream_ex(c: &mut Cpu) {
    adapt(c, e_stream_array_create_stream_ex)
}

fn e_stream_array_create_stream_ex(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_array_create_stream_ex(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
    )?))
}

/// The replacements of this unit: (address, register adapter, name).
/// StreamBuffer_HasBuffered called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_has_buffered(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa150;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_has_buffered)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_has_buffered(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_IsRequestPending called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_is_request_pending(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa188;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_is_request_pending)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_is_request_pending(c, x0);
        done_u32(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_ClearPrebuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_clear_prebuffer(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa1e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_clear_prebuffer)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_clear_prebuffer(c, x0);
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_GetRequestLength called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_get_request_length(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_get_request_length)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_get_request_length(c, x0);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_QueueFromBig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_queue_from_big(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_queue_from_big)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_queue_from_big(c, x0, ssx3_ee_rt::cpu::sx(x1), x2, x3);
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_SetStreamParam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_set_stream_param(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_set_stream_param)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let a0 = x0;
        let a1 = x1;
        let r = stream_buffer_set_stream_param(c, a0, a1);
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_ctor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_ctor_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_ctor_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            x1 as u64,
            x2 as u64,
            x3 as u64,
            x4 as u64,
            x5 as u64,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_ctor_2(c, ssx3_ee_rt::cpu::sx(x0), x1, x2, x3, x4, x5);
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_ClearPrebufferHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_clear_prebuffer_handle(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa240;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_clear_prebuffer_handle)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let handle = x1;
        let r = stream_buffer_clear_prebuffer_handle(c, handle);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa490;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            x4 as u64,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_array_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2,
            x3,
            x4,
        );
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_CreateStreamEx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_create_stream_ex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_create_stream_ex)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_array_create_stream_ex(c, x0, x1, x2, x3, x4, x5, x6);
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_CreateStreamDefaultParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_create_stream_default_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_create_stream_default_params)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_array_create_stream_default_params(c, x0, x1, x2, x3, x4);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
        0x002a_a240,
        a_stream_buffer_clear_prebuffer_handle,
        "StreamBuffer_ClearPrebufferHandle",
    ),
    (0x002a_a2b0, a_stream_buffer_pause, "StreamBuffer_Pause"),
    (0x002a_a2e8, a_stream_buffer_resume, "StreamBuffer_Resume"),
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
        0x002a_a260,
        a_stream_buffer_get_request_length,
        "StreamBuffer_GetRequestLength",
    ),
    (
        0x002a_a398,
        a_stream_buffer_queue_from_big,
        "StreamBuffer_QueueFromBig",
    ),
];

#[cfg(test)]
mod tests {
    const SA_STREAMS: u32 = 0x08;
    const MON_INST: u32 = 0x1c;
    const MON_CURRENT: u32 = 0x20;
    const MON_POS_STATIC: u32 = 0x34;
    const MON_BASE_VOL: u32 = 0x38;
    const MON_VOL_CONTROL: u32 = 0x3c;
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
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{
        self, BIG_ENTRIES, LOCK, OBJECT, OTHER, REQUEST_SHAPES, Row, STREAM_SHAPES, Script, UNLOCK,
    };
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
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_bank_manager_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_stream_array_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = ALLOC as u64;
        finish(c, n);
    }

    fn fake_mem_man_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = ALLOC as u64;
        finish(c, n);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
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
            return fall_back(c);
        }
        let n = next_call(c);
        if c.bus.read32(CREATE_MUTATE) != 0 {
            let this = c.g[A0][0] as u32;
            // The array's virtual-base word, typed on the adopted seeds (the guest word else).
            let bank = vbase(c, this);
            let new_inst = c.bus.read32(CREATE_INST);
            c.bus.write32(bank.wrapping_add(0x1f4), new_inst);
        }
        let v = script_word(c, 0);
        c.g[V0][0] = sx(v);
        finish(c, n);
    }

    fn fake_crowd_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_music_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_speech_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        log_t0(c, n);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_sndstrm_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        log_t0(c, n);
        let v = script_word(c, 0);
        c.g[V0][0] = sx(v);
        finish(c, n);
    }

    fn fake_ctor_2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        log_t0(c, n);
        log_t1(c, n);
        let v = whole_script(c, 0);
        c.g[V0][0] = v;
        finish(c, n);
    }

    fn fake_modify_hold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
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
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_pitch_mult(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        c.g[V0][0] = 0;
        finish(c, n);
    }

    fn fake_time_mult(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = next_call(c);
        let v = whole_script(c, 0);
        c.g[V0][0] = v;
        finish(c, n);
    }

    fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002a_de88, fake_csound_sys_ctor);
            hook(0x0028_b9b8, fake_bank_manager_ctor);
            hook(0x002a_a490, fake_stream_array_ctor);
            hook(0x0031_7e30, fake_operator_new);
            hook(0x0031_7d70, fake_mem_man_alloc);
            hook(0x0041_6210, fake_memset);
            hook(0x002a_a7f0, fake_create_stream);
            hook(0x002a_69a0, fake_crowd_ctor);
            hook(0x002b_28c0, fake_music_ctor);
            hook(0x002b_07f8, fake_speech_ctor);
            hook(0x003b_7818, fake_sndstrm_create);
            hook(0x002a_9c00, fake_ctor_2);
            hook(0x003b_7d80, fake_modify_hold);
            hook(0x003b_58a0, fake_lock);
            hook(0x003b_58d8, fake_unlock);
            hook(0x003b_7fb8, fake_pitch_mult);
            hook(0x003b_80e0, fake_time_mult);
        });
    }

    /// On about half the seeds (a hash of the seed): the virtual-base words at `words` are live
    /// typed words with wrong bytes behind them, after every raw write of the fixture.
    fn adopt_vbases_on(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &w in words {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, w);
            }
        }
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

    fn new_into_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- StreamArray_ctor. ---------------------------------------------------------------------

    const OBJ1: u32 = DATA + 0x10000;
    const BANK1: u32 = DATA + 0x12000;
    const SOUND1: u32 = DATA + 0x13000;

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
                if in_charge == 0 {
                    adopt_vbases_on(c, seed, &[OBJ1, BANK1 + 0x1d8]);
                }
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
                adopt_vbases_on(c, seed, &[THIS2]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_BaseCtor. --------------------------------------------------------------

    const CTRL3: u32 = DATA + 0x10000;
    const BANK3: u32 = DATA + 0x1c000;
    const SOUND3: u32 = DATA + 0x1d000;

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
                if in_charge == 0 {
                    adopt_vbases_on(
                        c,
                        seed,
                        &[
                            CTRL3 + CTRL_MUSIC_PART,
                            CTRL3 + CTRL_STREAM_SYS_AT,
                            BANK3 + BM_SOUND_SYS_PTR,
                        ],
                    );
                }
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

    fn new_ctor_2(c: &mut Cpu) {
        new_into_v0(c, a_stream_buffer_ctor_2);
    }

    // Branches: null volume control (base volume kept, current option left untouched) vs a
    // scale pointer; product below 0 (clamped to 0), in [0, 127) (truncated), and at or above
    // 127 (clamped to 127) including fractional products and PS2 edge floats; the current
    // option's `.vol` clamp for negative, 0..126 and >= 127 base volumes; level index 0..=3;
    // the stream-create call unwinding; the returned `this` keeps noncanonical upper halves and
    // the fifth argument (size) and handle words are compared.
    #[test]
    fn stream_buffer_ctor_2_boundary() {
        fakes::boundary_mapped(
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

    // --- StreamBuffer_GetRequestPosition / GetRequestLength / IsRequestPending / queries. -------

    /// The calls of a stream query, and of a request query.
    const STREAM_QUERY: &[u32] = &[LOCK, UNLOCK];
    const REQUEST_QUERY: &[u32] = &[LOCK, UNLOCK, LOCK, UNLOCK];

    /// Every shape of a stream with every shape of its request; the times cover the edges of the
    /// signed conversion and sums that wrap.
    fn request_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let (stream, request) = (seed % STREAM_SHAPES, seed / STREAM_SHAPES % REQUEST_SHAPES);
        driver_fakes::stream_buffer(c, r, s, stream, request);
    }

    #[test]
    fn stream_buffer_get_request_position_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a0c0,
            table: TYPED,
            seeds: 288,
            unwind_seeds: 36,
            fixture: request_fixture,
            exits: &[(REQUEST_QUERY, None)],
            kept: &[],
            watch: &[],
        });
    }

    #[test]
    fn stream_buffer_get_request_length_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a260,
            table: TYPED,
            seeds: 288,
            unwind_seeds: 36,
            fixture: request_fixture,
            exits: &[(REQUEST_QUERY, None)],
            kept: &[],
            watch: &[],
        });
    }

    #[test]
    fn stream_buffer_is_request_pending_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a188,
            table: TYPED,
            seeds: 144,
            unwind_seeds: 36,
            fixture: request_fixture,
            exits: &[(REQUEST_QUERY, Some(0)), (REQUEST_QUERY, Some(1))],
            kept: &[],
            watch: &[],
        });
    }

    /// Every shape of a stream, against limits around what a buffer of 1,000 frames at 1,000 Hz
    /// holds, around 0, and ones that only the upper half of the register makes large, small or
    /// negative.
    #[test]
    fn stream_buffer_has_buffered_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a150,
            table: TYPED,
            seeds: 288,
            unwind_seeds: 24,
            fixture: |c, r, s, seed| {
                driver_fakes::stream_buffer(c, r, s, seed % STREAM_SHAPES, 0);
                driver_fakes::buffered(c, s, 1000);
                let random = driver_fakes::rand64(r);
                c.g[A1][0] = [
                    999,
                    1000,
                    1001,
                    0,
                    1,
                    u64::MAX,
                    1 << 32,
                    1 << 63 | 2000,
                    0x8000_0000,
                    random,
                ][(seed / STREAM_SHAPES % 10) as usize];
            },
            exits: &[(STREAM_QUERY, Some(0)), (STREAM_QUERY, Some(1))],
            kept: &[],
            watch: &[],
        });
    }

    /// Every shape of a stream; the hold is cleared for request 0 when it has none.
    #[test]
    fn stream_buffer_clear_prebuffer_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a1e8,
            table: TYPED,
            seeds: 120,
            unwind_seeds: 24,
            fixture: |c, r, s, seed| {
                driver_fakes::stream_buffer(c, r, s, seed % STREAM_SHAPES, 0);
            },
            exits: &[(&[LOCK, UNLOCK, SNDSTRM_MODIFY_HOLD], None)],
            kept: &[],
            watch: &[],
        });
    }

    const OBJ5: u32 = DATA + 0x10000;

    fn new_clear_prebuffer_handle(c: &mut Cpu) {
        a_stream_buffer_clear_prebuffer_handle(c);
    }

    // Branches: the forwarded request handle in a1 with random low/high halves (the old body
    // moves the whole a1 to a0); modifyhold unwinding.
    #[test]
    fn stream_buffer_clear_prebuffer_handle_boundary() {
        fakes::boundary_mapped(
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

    // --- StreamBuffer_Pause / Resume. ----------------------------------------------------------

    fn new_pause(c: &mut Cpu) {
        a_stream_buffer_pause(c);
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
            new_resume,
            48,
            &|c, seed| pause_setup(c, seed, 0x002a_a2e8),
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamBuffer_SetStreamParam. ----------------------------------------------------------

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

    // --- StreamBuffer_QueueFromBig. -------------------------------------------------------------

    /// Without a big file (nothing is called, 0 is returned); with one and the index of each of
    /// its entries, the one after the last, or -1. `hold_time` has a random upper half.
    #[test]
    fn stream_buffer_queue_from_big_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a398,
            table: TYPED,
            seeds: 140,
            unwind_seeds: 28,
            fixture: |c, r, s, seed| {
                driver_fakes::stream_buffer(c, r, s, 0, 0);
                driver_fakes::big_file(c, r, 0);
                let shape = seed % (BIG_ENTRIES + 3);
                let big_file = if shape == BIG_ENTRIES + 2 { 0 } else { OTHER };
                c.bus.write32(OBJECT + SB_BIG_HEADER, big_file);
                let index = if shape == BIG_ENTRIES + 1 {
                    u32::MAX
                } else {
                    shape
                };
                c.g[A1][0] = driver_fakes::rand64(r);
                c.g[A2][0] = sx(index);
                c.g[A3][0] = driver_fakes::rand64(r);
            },
            exits: &[(&[], Some(0)), (&[SNDSTRM_QUEUE_FILE], None)],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamArray_CreateStreamEx. -----------------------------------------------------------

    const THIS6: u32 = DATA + 0x10000;
    const TBL6: u32 = DATA + 0x10200;
    const BANK6: u32 = DATA + 0x11000;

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
                adopt_vbases_on(c, seed, &[THIS6]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

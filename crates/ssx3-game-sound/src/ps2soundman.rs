//! `src/sound/ps2soundman.cpp`, native (cluster n20, list `list-n20-sound-ps2soundman-1`):
//! `cSndPlayOpts`'s constructor, destructor and `OPTS_Radius` (the play-option stack of the
//! sound system).
//!
//! The `cSndPlayOpts` object stays in guest RAM at its layout (other sound code still reads it),
//! through the named offsets below (the C++ member names from `sound/bankmonitor.h`, the
//! `SNDPLAYOPTS` layout from `ealib/snd.h`). The one guest-RAM scratch the old bodies expose is
//! the stack copy of the `cSoundSys` vtable: the constructor and destructor write its address into
//! the virtual base's vptr (`*(*(this) + 4)`) when not in charge (`in_charge` / `flags` zero), so
//! both keep the old frame size (`0x50`) and write the same copied table at the same stack address.
//!
//! Calls into code that is still register-level (`operator new[]`, `operator delete`,
//! `EA_MemFree`, `memset`, `SNDplaysetdef`, `SoundManagerRef_ctor` / `_dtor`) are `gcall`s by
//! address so the call logs match. Stale argument registers the old bodies leave for callees that
//! do not read them are not reproduced (`a2`/`a3` of SoundManagerRef_ctor, the leftover delay
//! constants in `a1`..`a3` of SNDplaysetdef, `a3` of memset, the prologue/loop leftovers of the
//! free calls).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (except the vtable
//! copy's address), `LO`/`HI` of the address multiplies, the FPU condition bit and `f0` of
//! `SndPlayParams_SetRadiusVanish`. Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SND_PLAY_OPTS, SsxAudio, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- cSndPlayOpts / SNDPLAYOPTS offsets (sound/bankmonitor.h, ealib/snd.h). --------------------

/// Virtual base pointer (`_vb$9cSoundSys`, `this + 0x88` in a complete object).
const SNDP_VBASE: u32 = 0x00;
/// `SNDPLAYOPTS mDefault` (0x18 bytes).
const SNDP_DEFAULT: u32 = 0x04;
/// `volatile int mInst`: the current option level (-1 when empty).
#[cfg(test)]
const SNDP_INST: u32 = 0x1c;
#[cfg(test)]
const SNDP_CURRENT: u32 = 0x20;
/// `mPosition[4]`, inline.
const SNDP_POSITION: u32 = 0x24;
#[cfg(test)]
const SNDP_POS_STATIC: u32 = 0x34;
#[cfg(test)]
const SNDP_BASE_VOL: u32 = 0x38;
#[cfg(test)]
const SNDP_VOL_CONTROL: u32 = 0x3c;
/// `tSndCallback mCallback[4]`, 8 bytes each.
const SNDP_CALLBACK: u32 = 0x40;
#[cfg(test)]
const SNDP_PTR: u32 = 0x60;
#[cfg(test)]
const SNDP_VIEWPORT: u32 = 0x64;
#[cfg(test)]
const SNDP_VANISH: u32 = 0x68;
#[cfg(test)]
const SNDP_RADIUS: u32 = 0x6c;
#[cfg(test)]
const SNDP_DELAY: u32 = 0x70;
#[cfg(test)]
const SNDP_EXTERNAL_VOL: u32 = 0x74;
#[cfg(test)]
const SNDP_MAP_TO_MAX_VOL: u32 = 0x78;
#[cfg(test)]
const SNDP_CLOSE_ON_END: u32 = 0x7c;
#[cfg(test)]
const SNDP_TWO_PLAYER_PAN: u32 = 0x80;
#[cfg(test)]
const SNDP_TWO_PLAYER_SIDE: u32 = 0x84;

/// `sizeof(SNDPLAYOPTS)` and `sizeof(cDelayOpts)`.
const SNDP_OPT_SIZE: u32 = 0x18;
const SNDP_DELAY_SIZE: u32 = 0x10;
const SNDP_DELAY_TIME: u32 = 0x0;
const SNDP_DELAY_COUNT: u32 = 0x4;
const SNDP_DELAY_FEEDBACK: u32 = 0x8;
const SNDP_DELAY_LEVEL: u32 = 0xc;

/// The `cSndPlayOpts_cSoundSys_vtbl` table (0x483be0; 0x20 bytes in the old stack copy).
const SNDP_SOUND_SYS_VTABLE: u32 = 0x0048_3be0;
/// `kSNDMaxVol` (the default `mMapToMaxVol`), and the delay defaults (`mTime`/`mFeedback`/`mLevel`).
const SND_MAX_VOL: u32 = 127;
const DELAY_TIME: u32 = 100;
const DELAY_FEEDBACK: u32 = 90;
const DELAY_LEVEL: u32 = 50;
/// The member pointers the destructor frees, in order (from `mCurrent` through `mTwoPlayerSide`).
#[cfg(test)]
const DTOR_MEMBERS: [u32; 14] = [
    SNDP_CURRENT,
    SNDP_POS_STATIC,
    SNDP_BASE_VOL,
    SNDP_VOL_CONTROL,
    SNDP_PTR,
    SNDP_VIEWPORT,
    SNDP_VANISH,
    SNDP_RADIUS,
    SNDP_DELAY,
    SNDP_EXTERNAL_VOL,
    SNDP_MAP_TO_MAX_VOL,
    SNDP_CLOSE_ON_END,
    SNDP_TWO_PLAYER_PAN,
    SNDP_TWO_PLAYER_SIDE,
];

// --- Guest memory helpers. --------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

fn rd16(c: &mut Cpu, a: u32) -> u16 {
    c.bus.read16(a)
}

fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.bus.write16(a, v);
}

fn rd8(c: &mut Cpu, a: u32) -> u8 {
    c.bus.read8(a)
}

fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.bus.write8(a, v);
}

fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    let mut bytes = [0u8; 0x20];
    debug_assert!(len <= bytes.len() as u32);
    for i in 0..len as usize {
        bytes[i] = rd8(c, src.wrapping_add(i as u32));
    }
    for i in 0..len as usize {
        wr8(c, dst.wrapping_add(i as u32), bytes[i]);
    }
}

/// The old frame size of the constructor and the destructor, lent for the vtable copy whose
/// address the virtual base keeps.
const VTABLE_COPY_FRAME: u32 = 0x50;

/// Point the sound system's vtable at `0x483be0`, or when not in charge (`flag == 0`) at the
/// adjusted stack copy in `frame_base` (g++ 2.95's virtual-base vtable fix-up).
fn fix_vtable(c: &mut Cpu, this: u32, flag: u32, frame_base: u32) {
    let sys = vbase(c, this.wrapping_add(SNDP_VBASE));
    wr32(c, sys.wrapping_add(4), SNDP_SOUND_SYS_VTABLE);
    if flag == 0 {
        copy_bytes(c, SNDP_SOUND_SYS_VTABLE, frame_base, 0x20);
        wr32(c, sys.wrapping_add(4), frame_base);
        let delta = rd16(c, SNDP_SOUND_SYS_VTABLE.wrapping_add(8));
        let vbase_now = vbase(c, this.wrapping_add(SNDP_VBASE));
        let adjust = this.wrapping_sub(vbase_now.wrapping_sub(0x88));
        wr16(
            c,
            frame_base.wrapping_add(8),
            delta.wrapping_add(adjust as u16),
        );
    }
}

// --- Tables of the play-option stack. ---------------------------------------------------------

/// The `cSndPlayOpts` members of the audio system around the base `this`.
fn opts<R>(c: &mut Cpu, this: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, this, SND_PLAY_OPTS, f)
}

/// Change the `cSndPlayOpts` members of the audio system around the base `this`.
fn opts_mut<R>(c: &mut Cpu, this: u32, f: impl FnOnce(&mut SsxAudio) -> R) -> R {
    with_audio_base(c, this, SND_PLAY_OPTS, f)
}

/// `mInst`.
fn inst(c: &mut Cpu, this: u32) -> u32 {
    opts(c, this, |a| a.opts_inst as u32)
}

/// `mCurrent[index]`'s address (0x18-byte `SNDPLAYOPTS` entries of the heap array).
fn current_entry(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let base = opts(c, this, |a| a.opts_current);
    base.wrapping_add(index.wrapping_mul(SNDP_OPT_SIZE))
}

/// The entry `index` of the 4-byte member arrays (`mViewport`, `mRadius`, ...): `table` picks
/// the array's pointer.
fn word_array_entry(
    c: &mut Cpu,
    this: u32,
    index: u32,
    table: impl FnOnce(&SsxAudio) -> u32,
) -> u32 {
    let base = opts(c, this, table);
    base.wrapping_add(index.wrapping_mul(4))
}

/// The same for the 0x10-byte `cDelayOpts` entries.
fn delay_entry(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let base = opts(c, this, |a| a.opts_delay);
    base.wrapping_add(index.wrapping_mul(SNDP_DELAY_SIZE))
}

/// Store the per-level array pointer `index` (the order of [`array_member`]).
fn set_array_member(a: &mut SsxAudio, index: usize, p: u32) {
    *[
        &mut a.opts_current,
        &mut a.opts_pos_static,
        &mut a.opts_base_vol,
        &mut a.opts_vol_control,
        &mut a.opts_ptr,
        &mut a.opts_viewport,
        &mut a.opts_vanish,
        &mut a.opts_radius,
        &mut a.opts_delay,
        &mut a.opts_external_vol,
        &mut a.opts_map_to_max_vol,
        &mut a.opts_close_on_end,
        &mut a.opts_two_player_pan,
        &mut a.opts_two_player_side,
    ][index] = p;
}

/// The per-level array pointers the destructor frees, in order (`mCurrent` through
/// `mTwoPlayerSide`).
fn array_member(a: &SsxAudio, index: usize) -> u32 {
    [
        a.opts_current,
        a.opts_pos_static,
        a.opts_base_vol,
        a.opts_vol_control,
        a.opts_ptr,
        a.opts_viewport,
        a.opts_vanish,
        a.opts_radius,
        a.opts_delay,
        a.opts_external_vol,
        a.opts_map_to_max_vol,
        a.opts_close_on_end,
        a.opts_two_player_pan,
        a.opts_two_player_side,
    ][index]
}

// --- SndPlayParams_SetRadiusVanish (0x2a9988). -----------------------------------------------

/// `void SndPlayParams_SetRadiusVanish(SndPlayParams* params, float radius, float vanish)`
/// (0x2a9988, `cSndPlayOpts::OPTS_Radius`): store `radius` at the current level's `mRadius`
/// entry, then `vanish` at its `mVanish` entry, or `radius` when `vanish < 0.0` (PS2 float
/// compare order). Each lookup reloads the volatile `mInst` and the table pointer after the
/// preceding store. `params` is the `cSndPlayOpts` object (`mInst` dropped 0x18 into the old
/// `SndPlayParams` wrapper's pointer arithmetic in callers, but the fields are the ones at
/// 0x1c/0x68/0x6c).
pub fn snd_play_params_set_radius_vanish(c: &mut Cpu, params: u32, radius: FpuF32, vanish: FpuF32) {
    let slot = inst(c, params);
    let radius_table = opts(c, params, |a| a.opts_radius);
    let use_radius = vanish.lt(FpuF32::ZERO);
    let entry = radius_table.wrapping_add(slot.wrapping_mul(4));
    wr32(c, entry, radius.0);
    let slot_now = inst(c, params);
    let vanish_table = opts(c, params, |a| a.opts_vanish);
    let entry = vanish_table.wrapping_add(slot_now.wrapping_mul(4));
    let value = if use_radius { radius } else { vanish };
    wr32(c, entry, value.0);
}

fn a_snd_play_params_set_radius_vanish(c: &mut Cpu) {
    adapt(c, e_snd_play_params_set_radius_vanish)
}

fn e_snd_play_params_set_radius_vanish(c: &mut Cpu, a: &Args) -> Done {
    let params = a.w(0);
    let radius = a.f(0);
    let vanish = a.f(1);
    snd_play_params_set_radius_vanish(c, params, radius, vanish);
    Ok(Out::VOID)
}

// --- SndPlayParams_ctor (0x2a9350). -----------------------------------------------------------

/// `cSndPlayOpts::cSndPlayOpts(this, in_charge, audioMode)` (0x2a9350): when in charge construct
/// the `cSoundSys` virtual base at `this + 0x88` and point `this` at it; fix the base's vtable
/// (a stack copy when not in charge); allocate the fourteen per-level arrays and push level 0
/// with its defaults; call `SNDplaysetdef` on the level's descriptor, copy it into `mDefault` and
/// pop the level back to -1.
pub fn snd_play_params_ctor(c: &mut Cpu, this: u32, in_charge: u32, audio_mode: u32) -> R<()> {
    lend(c, VTABLE_COPY_FRAME, |c, base| {
        if in_charge != 0 {
            let vbase = this.wrapping_add(0x88);
            set_vbase(c, this.wrapping_add(SNDP_VBASE), vbase);
            // The `cSoundSys` constructor sets `pManager`, the word at `vbase`.
            c.lend_at(&[vbase], |c| {
                crate::streamsys::call_sound_manager_ref_ctor(c, vbase, audio_mode)
            })?;
        }
        fix_vtable(c, this, in_charge, base);

        // mInst = -1.
        opts_mut(c, this, |a| a.opts_inst = -1);

        // The fourteen allocations (sizes 0x60, 12 x 0x10 and 0x40; tags are the member string
        // addresses the retail binary passes).
        let allocs: [(u32, u32); 14] = [
            (0x60, 0x0048_3178),
            (0x10, 0x0048_3188),
            (0x10, 0x0048_3198),
            (0x10, 0x0048_31a8),
            (0x10, 0x004a_3750),
            (0x10, 0x0048_31b8),
            (0x10, 0x004a_3758),
            (0x10, 0x004a_3760),
            (0x40, 0x004a_3768),
            (0x10, 0x0048_31c8),
            (0x10, 0x0048_31d8),
            (0x10, 0x0048_31e8),
            (0x10, 0x0048_31f8),
            (0x10, 0x0048_3208),
        ];
        for (index, (size, tag)) in allocs.into_iter().enumerate() {
            let p = ssx3_game_mem::allocate::call_operator_new_named_a(c, size, tag, 0, 0)?;
            opts_mut(c, this, |a| set_array_member(a, index, p));
        }

        // mInst++ (from -1 to 0); mCurrent[mInst] = mDefault (24 bytes, all read before write).
        let next = inst(c, this).wrapping_add(1);
        opts_mut(c, this, |a| a.opts_inst = next as i32);
        let at = inst(c, this);
        let current_entry_at = current_entry(c, this, at);
        copy_bytes(
            c,
            this.wrapping_add(SNDP_DEFAULT),
            current_entry_at,
            SNDP_OPT_SIZE,
        );

        // mPosition[mInst] = 0 (inline); mPosStatic[mInst] = 0.
        let at = inst(c, this);
        if (at as usize) < 4 {
            opts_mut(c, this, |a| a.opts_position[at as usize] = 0);
        } else {
            let position = this.wrapping_add(SNDP_POSITION);
            wr32(c, position.wrapping_add(at.wrapping_mul(4)), 0);
        }
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_pos_static);
        wr32(c, addr, 0);

        // mBaseVol[mInst] = mCurrent[mInst].vol (a signed byte, sign-extended into the word).
        let at = inst(c, this);
        let base_vol_entry = word_array_entry(c, this, at, |a| a.opts_base_vol);
        let at = inst(c, this);
        let current_entry_at = current_entry(c, this, at);
        let vol = rd8(c, current_entry_at) as i8 as i32;
        wr32(c, base_vol_entry, vol as u32);

        // mVolControl[mInst] = 0.
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_vol_control);
        wr32(c, addr, 0);

        // memset(&mCallback[mInst], 0, 8) (a null member-function pointer).
        let at = inst(c, this);
        let callback = this
            .wrapping_add(SNDP_CALLBACK)
            .wrapping_add(at.wrapping_mul(8));
        c.lend_at(&[callback], |c| {
            ssx3_game_libc::mem::call_memset(c, callback, 0, 8)
        })?;

        // mPtr[mInst] = 0.
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_ptr);
        wr32(c, addr, 0);

        // mViewport[mInst], mVanish[mInst] and mRadius[mInst] = 0.
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_viewport);
        wr32(c, addr, 0);
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_vanish);
        wr32(c, addr, 0);
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_radius);
        wr32(c, addr, 0);

        // mDelay[mInst]: mCount 0, mTime 100, mFeedback 90, mLevel 50.
        let at = inst(c, this);
        let addr = delay_entry(c, this, at);
        wr32(c, addr.wrapping_add(SNDP_DELAY_COUNT), 0);
        let at = inst(c, this);
        let addr = delay_entry(c, this, at);
        wr32(c, addr.wrapping_add(SNDP_DELAY_TIME), DELAY_TIME);
        let at = inst(c, this);
        let addr = delay_entry(c, this, at);
        wr32(c, addr.wrapping_add(SNDP_DELAY_FEEDBACK), DELAY_FEEDBACK);
        let at = inst(c, this);
        let addr = delay_entry(c, this, at);
        wr32(c, addr.wrapping_add(SNDP_DELAY_LEVEL), DELAY_LEVEL);

        // mExternalVol[mInst], mTwoPlayerPan[mInst], mTwoPlayerSide[mInst] = 0.
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_external_vol);
        wr32(c, addr, 0);
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_two_player_pan);
        wr32(c, addr, 0);
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_two_player_side);
        wr32(c, addr, 0);

        // mMapToMaxVol[mInst] = kSNDMaxVol; mCloseOnEnd[mInst] = 1.
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_map_to_max_vol);
        wr32(c, addr, SND_MAX_VOL);
        let at = inst(c, this);
        let addr = word_array_entry(c, this, at, |a| a.opts_close_on_end);
        wr32(c, addr, 1);

        // SNDplaysetdef(&mCurrent[mInst]).
        let at = inst(c, this);
        let desc = current_entry(c, this, at);
        ssx3_game_sys::snd_handles::call_init_play_params(c, desc)?;

        // mDefault = mCurrent[mInst] (24 bytes, all read before write), then mInst--.
        let at = inst(c, this);
        let desc = current_entry(c, this, at);
        copy_bytes(c, desc, this.wrapping_add(SNDP_DEFAULT), SNDP_OPT_SIZE);
        let last = inst(c, this).wrapping_sub(1);
        opts_mut(c, this, |a| a.opts_inst = last as i32);
        Ok(())
    })
}

fn a_snd_play_params_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let in_charge = arg(c, 1);
    let audio_mode = arg(c, 2);
    if snd_play_params_ctor(c, this as u32, in_charge, audio_mode).is_ok() {
        c.g[V0][0] = this;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SndPlayParams_dtor (0x2a97c0). -----------------------------------------------------------

/// `void cSndPlayOpts::~cSndPlayOpts(this, flags)` (0x2a97c0): fix the sound system's vtable
/// (stack copy when `flags == 0`), free each non-null per-level array in order, destroy the
/// `cSoundSys` virtual base when `flags & 2` and delete the object when `flags & 1`.
pub fn snd_play_params_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    lend(c, VTABLE_COPY_FRAME, |c, base| {
        fix_vtable(c, this, flags, base);

        for index in 0..14 {
            let p = opts(c, this, |a| array_member(a, index));
            if p != 0 {
                ssx3_game_mem::delete::call_ea_mem_free_a(c, p)?;
            }
        }
        if flags & 2 != 0 {
            let vbase = vbase(c, this.wrapping_add(SNDP_VBASE));
            c.lend_at(&[vbase], |c| {
                crate::streamsys::call_sound_manager_ref_dtor(c, vbase, 0)
            })?;
        }
        if flags & 1 != 0 {
            ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
        }
        Ok(())
    })
}

fn a_snd_play_params_dtor(c: &mut Cpu) {
    adapt(c, e_snd_play_params_dtor)
}

fn e_snd_play_params_dtor(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    let flags = a.w(1);
    snd_play_params_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

// --- Replacements. ----------------------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
/// SndPlayParams_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_play_params_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a97c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_play_params_dtor)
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
        let this = x0;
        let flags = x1;
        if snd_play_params_dtor(c, this, flags).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndPlayParams_SetRadiusVanish called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_play_params_set_radius_vanish(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_play_params_set_radius_vanish)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let params = x0;
        let radius = ssx3_game_base::ps2f::FpuF32(f0);
        let vanish = ssx3_game_base::ps2f::FpuF32(f1);
        snd_play_params_set_radius_vanish(c, params, radius, vanish);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndPlayParams_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_play_params_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_play_params_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let in_charge = x1;
        let audio_mode = x2;
        if snd_play_params_ctor(c, this as u32, in_charge, audio_mode).is_ok() {
            c.g[V0][0] = this;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_9988,
        a_snd_play_params_set_radius_vanish,
        "SndPlayParams_SetRadiusVanish",
    ),
    (0x002a_9350, a_snd_play_params_ctor, "SndPlayParams_ctor"),
    (0x002a_97c0, a_snd_play_params_dtor, "SndPlayParams_dtor"),
];

// --- Tests. -----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill, scramble};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 240;

    /// Gate word and magic for this module's gated fakes (other modules of the crate hook the
    /// same override slots; the gate keeps them apart).
    const GATE: u32 = DATA + 0x22d0;
    const MAGIC: u32 = 0x5e20_001e;

    // Fixture words live in DATA+0x10000..0x40000.
    /// Control block: allocator call count, shared hooked-call count and the call index (1-based)
    /// at which a fake unwinds (0: none), plus the fixture objects.
    const CTRL: u32 = DATA + 0x10000;
    const ALLOC_N: u32 = CTRL;
    const CALL_N: u32 = CTRL + 4;
    const UNWIND_AT: u32 = CTRL + 8;
    const THIS: u32 = DATA + 0x11000;
    const VBASE: u32 = DATA + 0x12000;
    const MEMBER: u32 = DATA + 0x13000;
    const ARENA: u32 = DATA + 0x20000;
    /// The play options' radius/vanish tables and slot region of the SetRadiusVanish fixture.
    const PARAMS: u32 = DATA + 0x10000;
    const RADII: u32 = DATA + 0x14000;
    const VANISH: u32 = DATA + 0x15000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// True when this machine opened the gate for this module's fakes.
    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    /// Count a hooked call and answer/return or unwind as the fixture scripts.
    fn finish(c: &mut Cpu, value: u32) {
        let n = c.bus.read32(CALL_N).wrapping_add(1);
        c.bus.write32(CALL_N, n);
        if c.bus.read32(UNWIND_AT) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.g[V0][0] = sx(value);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_sound_manager_ref_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        finish(c, c.g[A0][0] as u32);
    }

    fn fake_sound_manager_ref_dtor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        finish(c, 0);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        let n = c.bus.read32(ALLOC_N);
        c.bus.write32(ALLOC_N, n.wrapping_add(1));
        let p = ARENA.wrapping_add(0x100u32.wrapping_mul(n % 64));
        finish(c, p);
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        finish(c, 0);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        finish(c, 0);
    }

    fn arm() {
        hook(0x002a_de88, fake_sound_manager_ref_ctor);
        hook(0x002a_dee8, fake_sound_manager_ref_dtor);
        hook(0x0031_7e30, fake_operator_new);
        hook(0x0031_7e98, fake_ea_mem_free);
        hook(0x0031_7e50, fake_builtin_delete);
    }

    /// `SndPlayParams_SetRadiusVanish`: random slot, separate or shared radius/vanish tables,
    /// random table contents and edge-case radii (negative, -0, +0, NaN-like bit patterns), both
    /// compare outcomes.
    #[test]
    fn snd_play_params_set_radius_vanish_boundary() {
        fakes::boundary_mapped(
            a_snd_play_params_set_radius_vanish,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x2a_9988 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                c.pc = 0x002a_9988;
                c.g[RA][0] = crate::difftest::RA as u64;
                put32(c, PARAMS + SNDP_INST, r.next_u32() % 4);
                put32(c, PARAMS + SNDP_RADIUS, RADII);
                let vanish_table = if seed % 5 == 0 { RADII } else { VANISH };
                put32(c, PARAMS + SNDP_VANISH, vanish_table);
                // Random initial table contents around the entries.
                fill(c, &mut r, RADII, 0x40);
                if vanish_table != RADII {
                    fill(c, &mut r, VANISH, 0x40);
                }
                c.f[12] = r.edge_f32();
                c.f[13] = match seed % 3 {
                    0 => r.f32(100.0) | 0x8000_0000,
                    1 => r.f32(100.0) & 0x7fff_ffff,
                    _ => r.edge_f32(),
                };
                c.g[A0][0] = sx(PARAMS);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Fixture of `SndPlayParams_ctor`: in-charge and not-in-charge, random audio mode, the
    /// seeded `0x483be0` vtable, a random `this` object and the fakes (some seeds unwind at a
    /// hooked call).
    fn ctor_setup(c: &mut Cpu, seed: u32) {
        arm();
        let mut r = fakes::machine(c, seed, 0x5e20_001e ^ 0x2a_9350, 0);
        c.pc = 0x002a_9350;
        put32(c, GATE, MAGIC);
        put32(c, ALLOC_N, 0);
        put32(c, CALL_N, 0);
        put32(
            c,
            UNWIND_AT,
            if seed % 7 == 0 {
                1 + (seed / 7) % 17
            } else {
                0
            },
        );
        // The vtable table the stack copy / fix-up reads.
        for i in 0..16 {
            put32(c, SNDP_SOUND_SYS_VTABLE + 4 * i, r.next_u32());
        }
        fill(c, &mut r, THIS, 0x30);
        put32(c, THIS, VBASE);
        put32(c, VBASE + 4, r.next_u32());
        fill(c, &mut r, ARENA, 0x1000);
        c.g[A0][0] = u64::from(seed % 3) << 32 | sx(THIS);
        c.g[A1][0] = (seed % 2) as u64;
        let mode = [0u32, 1, 2, 5, 0xffff_ffff][((seed / 2) % 5) as usize];
        c.g[A2][0] = sx(mode);
        adopt_vbase_on_coin(c, seed);
    }

    /// About half of the seeds (a hash of the seed), after every raw write: `_vb$9cSoundSys` is a
    /// live typed word with wrong bytes behind it.
    fn adopt_vbase_on_coin(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + SNDP_VBASE);
        }
    }

    /// `SndPlayParams_ctor` against its generated twin: both in-charge paths, all the allocations
    /// and array defaults, the real `memset` and `SNDplaysetdef`, the copy back to `mDefault`,
    /// and unwinds through each call.
    #[test]
    fn snd_play_params_ctor_boundary() {
        fakes::boundary(a_snd_play_params_ctor, SEEDS, &ctor_setup);
    }

    /// Fixture of `SndPlayParams_dtor`: random member pointers (null or live-looking) and all
    /// flag combinations (bits 0 and 1), plus fakes that unwind at some call indices.
    fn dtor_setup(c: &mut Cpu, seed: u32) {
        arm();
        let mut r = fakes::machine(c, seed, 0x5e20_001e ^ 0x2a_97c0, 0);
        c.pc = 0x002a_97c0;
        put32(c, GATE, MAGIC);
        put32(c, ALLOC_N, 0);
        put32(c, CALL_N, 0);
        put32(
            c,
            UNWIND_AT,
            if seed % 7 == 0 {
                1 + (seed / 7) % 17
            } else {
                0
            },
        );
        for i in 0..16 {
            put32(c, SNDP_SOUND_SYS_VTABLE + 4 * i, r.next_u32());
        }
        fill(c, &mut r, THIS, 0x30);
        put32(c, THIS, VBASE);
        put32(c, VBASE + 4, r.next_u32());
        for off in DTOR_MEMBERS {
            let v = if r.next_u32() % 3 == 0 {
                0
            } else {
                MEMBER + off
            };
            put32(c, THIS + off, v);
        }
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = (seed % 8) as u64;
        adopt_vbase_on_coin(c, seed);
    }

    /// `SndPlayParams_dtor` against its generated twin: both vtable paths, every member freed or
    /// skipped, the sound system destructor and delete by flag bits, unwinds.
    #[test]
    fn snd_play_params_dtor_boundary() {
        fakes::boundary(a_snd_play_params_dtor, SEEDS, &dtor_setup);
    }
}

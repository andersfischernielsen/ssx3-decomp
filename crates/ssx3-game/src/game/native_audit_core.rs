//! Native versions of the callees the n8 dropped-argument audit of the AI crate read
//! (`docs/porting/ai-dropped-args.tsv`, callees 0x0014d000..0x002d0000): `BELibrary_GetInterface`,
//! `SectionMan_FindLogicalSection`, `GameModule_GetSplashManager`, `Replay_OnRiderReset`, the
//! `SSXAudioSystem` wipeout, collision, paint, release and trick-meter functions and the
//! `BankMonitor` instance search and stop. Their old bodies were register-level (`audio.rs`,
//! `audio_system.rs`, `dispatch.rs`, `world.rs`, `game/sound/*`, `replay_script.rs`).
//!
//! The audio system, its sound manager and the bank monitor stay in guest RAM where the
//! register-level code still reads them, through named offsets (`M_*` for the manager's words and
//! arrays); the rider's named fields go through the typed rider (`read_rider` / `with_rider`). `Replay_OnRiderLand` and
//! `Replay_OnRiderCheckpoint` are native already (`ssx3-game-replay`), and
//! `Replay_FindRiderIndex` too: they are not repeated here and are called by address.
//!
//! Calls into code that is still register-level stay `gcall` / `gvcall` by address; the float
//! arguments of those calls are set where the old body set them (`f12` at the view-range checks,
//! `f12` / `f13` at `SetRadiusVanish`, the curve input and the rounded distance).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the registers the
//! old bodies left behind (`v0` / `v1` after early returns, `s` registers, the VU0 registers,
//! `ACC`, `Q`, `LO` / `HI`, `f0` / `f1` / `f20`), the stack copies of the VU quadwords, the
//! unaligned 8-byte copies of the manager's template (six word copies), the lowered `sp` that
//! `BELibrary_GetInterface`'s method sees, and the loops' `wc == 0` case (the old body checked
//! the pointer after it had already read through it: unreachable).

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, BANK_MONITOR, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
    with_audio_base,
};
use ssx3_game_base::race::{GameModule, read_rider, with_rider};
use ssx3_game_base::replay::{read_replay, replay_state};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// Callees that stay register-level (called by address).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const REPLAY_FIND_RIDER_INDEX: u32 = 0x0027_0730;
const REPLAY_CANCEL_HIGHLIGHT: u32 = 0x0027_0de0;
const REPLAY_CANCEL_INSTANT_REPLAY: u32 = 0x0027_0628;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const IS_ANY_VIEW_IN_RANGE: u32 = 0x0028_8c08;
const IS_SOUND_MODE_2: u32 = 0x0028_99e8;
const APPLY_MUSIC_TRIGGER_PAINT: u32 = 0x0028_99f8;
const APPLY_MIX_PAINT: u32 = 0x0028_9c98;
const IS_GAME_MUSIC_ENABLED: u32 = 0x0028_d960;
const HANDLE_MUSIC_TRIGGER: u32 = 0x0028_d988;
const PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const EVAL_CURVE5: u32 = 0x0029_0b58;
const EVAL_CURVE_TABLE: u32 = 0x0029_0c10;
const KILL_RIDER_TIMERS: u32 = 0x0029_2ae8;
const IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const TRACK_SOUND: u32 = 0x0029_5628;
const SET_RADIUS_VANISH: u32 = 0x002a_9988;
const BANK_RESET: u32 = 0x002a_bb38;
const BANK_POLL_FREE: u32 = 0x002a_bb80;
const BANK_FADE_VOLUME: u32 = 0x002a_cb80;
const AUDIO_RAND: u32 = 0x002a_df60;
const MEMSET: u32 = 0x0041_6210;

// Game globals.
const GP_BASE: u32 = 0x004a_30f0;
/// The index of the BELibrary instance (`gp - 0x1efc`) and the table of the instances.
const BE_INDEX: u32 = GP_BASE - 0x1efc;
const BE_TABLE: u32 = 0x0053_08a8;
/// The replay check of the loops and the impact applies while this byte is 2.
const REPLAY_MODE_BYTE: u32 = 0x0053_5c11;
/// Fifty `{.., world section, ..}` records of 16 bytes (the id at `+4`).
const SECTION_TABLE: u32 = 0x0044_2168;
const SECTION_COUNT: u32 = 50;
/// The ten words of the volume curve that `EvalCurve5` is given on the stack.
const CURVE_TEMPLATE: u32 = 0x0048_2da0;
/// The two method-pointer words each wipeout loop stores in the manager's record.
const PTMF_LOOP1: u32 = 0x004a_36b0;
const PTMF_LOOP2: u32 = 0x004a_36b8;
/// The floats the paint sampler is called with in `f14` (`gp - 0x45e0`, `gp - 0x45dc`).
const PAINT_SCALE_MUSIC: u32 = GP_BASE - 0x45e0;
const PAINT_SCALE_SOUND: u32 = GP_BASE - 0x45dc;
/// The range of the view checks (100.0) and the `-1.0` of `SetRadiusVanish`'s second argument.
const VIEW_RANGE: u32 = 0x42c8_0000;
const MINUS_ONE: u32 = 0xbf80_0000;

// The audio system (`this`): the holder is the stream system `cMusicSys::_vb$10cStreamSys`
// names (the vbase word at `+0x118`), and the holder's own `cStreamSys::_vb$12cBankManager` word
// names the bank manager; the named fields are `SsxAudio`'s.
/// Sound IDs: the track slot of the collision sound.
const SOUND_COLLISION: u32 = 7;

// The bank manager (`cBankSys::_vb$12cBankManager` at `this + 0`, and the holder's vbase for
// the viewer side): the play-option levels of `cSndPlayOpts` live in `SsxAudio` (`opts_*`); the
// rest is guest.
const M_PARAMS: u32 = 0x1d8;
const M_TEMPLATE: u32 = 0x1dc;
const ENTRY_SIZE: u32 = 0x18;
/// The inline position words (`opts_position`) and 8-byte callback records (`opts_callback`);
/// an open level past the four (never in the game) falls back to the guest words at these.
const M_POS: u32 = 0x1fc;
const M_RECORD: u32 = 0x218;
/// The play-option levels' arrays: each an array pointer indexed by the open level.
#[derive(Clone, Copy)]
enum Level {
    PosStatic,
    BaseVol,
    VolControl,
    Ptr,
    Viewport,
    Vanish,
    Radius,
    ExternalVol,
    MapToMaxVol,
    CloseOnEnd,
    TwoPlayerPan,
    TwoPlayerSide,
}

fn level_array(a: &SsxAudio, l: Level) -> u32 {
    match l {
        Level::PosStatic => a.opts_pos_static,
        Level::BaseVol => a.opts_base_vol,
        Level::VolControl => a.opts_vol_control,
        Level::Ptr => a.opts_ptr,
        Level::Viewport => a.opts_viewport,
        Level::Vanish => a.opts_vanish,
        Level::Radius => a.opts_radius,
        Level::ExternalVol => a.opts_external_vol,
        Level::MapToMaxVol => a.opts_map_to_max_vol,
        Level::CloseOnEnd => a.opts_close_on_end,
        Level::TwoPlayerPan => a.opts_two_player_pan,
        Level::TwoPlayerSide => a.opts_two_player_side,
    }
}

/// The open level (`mInst`) of the play options at the bank manager `base`.
fn opts_inst(c: &mut Cpu, base: u32) -> u32 {
    read_audio_base(c, base, BANK_MANAGER, |a| a.opts_inst as u32)
}

fn set_opts_inst(c: &mut Cpu, base: u32, v: u32) {
    with_audio_base(c, base, BANK_MANAGER, |a| a.opts_inst = v as i32);
}

/// The levels' `SNDPLAYOPTS` array (`mCurrent`).
fn opts_current(c: &mut Cpu, base: u32) -> u32 {
    read_audio_base(c, base, BANK_MANAGER, |a| a.opts_current)
}

/// The address of the 8-byte callback record of the open level `cur`.
fn callback_record(base: u32, cur: u32) -> u32 {
    base.wrapping_add(M_RECORD)
        .wrapping_add(cur.wrapping_mul(8))
}

// A rider: `mPosition` and `mVelocity` (what the getters in slots 5 and 2 answer).
const RIDER_POS: u32 = 0x110;
const RIDER_VELOCITY: u32 = 0x1e0;
const RIDER_OBJ: u32 = 0x6c0;
/// The embedded object's method-table slots.
const SLOT_VELOCITY: u32 = 2;
const SLOT_POS: u32 = 5;
const SLOT_COMPUTER: u32 = 9;
/// A paint layer: its vtable pointer at `+4`, the sampler in slot 2.
const LAYER_VTABLE: u32 = 4;
const LAYER_SAMPLE_SLOT: u32 = 2;
/// A wipeout loop's controller (`wc`, `cRiderWipeoutControl`): its `_vb$6cRider` word at
/// `+0x80` names the rider.
const WC_RIDER: u32 = 0x80;
/// A replay's `AutoReplay` and `InstantReplay` words (the fixture writes them raw).
#[cfg(test)]
const REPLAY_BUSY_A: u32 = 0x61c;
#[cfg(test)]
const REPLAY_BUSY_B: u32 = 0x620;
/// The bank monitor's array of 64 instances of 0xc0 bytes (`bank_monitor_instance`).
/// The guest offsets of the typed fields, for the fixtures that lay them out as guest bytes.
#[cfg(test)]
mod guest_offsets {
    pub const AS_HOLDER: u32 = 0x118;
    pub const AS_BANKS: u32 = 4;
    pub const AS_PATCHES: u32 = 8;
    pub const AS_TRICK_HANDLE: u32 = 0x5fdc;
    pub const AS_PAINT_MUSIC: u32 = 0x625c;
    pub const AS_PAINT_MIX: u32 = 0x6c80;
    pub const AS_PAINT_SOUND: u32 = 0x5fa0;
    pub const M_CUR: u32 = 0x1f4;
    pub const M_ENTRIES: u32 = 0x1f8;
    pub const M_ZERO_20C: u32 = 0x20c;
    pub const M_VOLUMES: u32 = 0x210;
    pub const M_ANSWERS: u32 = 0x214;
    pub const M_WC: u32 = 0x238;
    pub const M_VIEWS: u32 = 0x23c;
    pub const M_ARR_240: u32 = 0x240;
    pub const M_ARR_244: u32 = 0x244;
    pub const M_REC16: u32 = 0x248;
    pub const M_ARR_24C: u32 = 0x24c;
    pub const M_ARR_250: u32 = 0x250;
    pub const M_LOOPING: u32 = 0x254;
    pub const M_LISTENER: u32 = 0x258;
    pub const M_LISTENER_PLAYER: u32 = 0x25c;
    pub const BM_INSTANCES: u32 = 0x8ec;
}
#[cfg(test)]
use guest_offsets::*;
const INSTANCE_SIZE: u32 = 0xc0;
const INSTANCE_COUNT: u32 = 64;
const SIGNED_MINUS_ONE: u32 = 0xffff_ffff;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A call whose whole 64-bit `v0` the caller tests.
fn gcall64(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

fn gvcall64(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, a: &[u32]) -> R<u64> {
    gvcall(c, obj, vtoff, slot, a)?;
    Ok(c.g[V0][0])
}

/// A VU0 quadword (x, y, z, w).
type Quad = [VuF32; 4];

fn rd_quad(c: &mut Cpu, a: u32) -> Quad {
    let q = c.bus.read128(a);
    [0, 1, 2, 3].map(|i| VuF32((q >> (32 * i)) as u32))
}

/// The quad a rider getter answered (`lq`): the typed `mPosition` / `mVelocity` (`field`) when
/// the answer is that field of `rider` (at a 16-byte aligned address, where `lq` reads exactly
/// the field), else the guest quad through a window.
fn rider_quad_at(c: &mut Cpu, rider: u32, at: u32, field: u32) -> Quad {
    if at & 0xf == 0 && at == rider.wrapping_add(field) {
        let v = read_rider(c, rider, |r| {
            if field == RIDER_VELOCITY {
                r.velocity
            } else {
                r.position
            }
        });
        return v.map(|x| VuF32(x.to_bits()));
    }
    c.peek_at(&[at], |c| rd_quad(c, at))
}

/// The shared bank manager (`cBankSys::_vb$12cBankManager`, the vbase word at `this + 0`).
fn bank_manager(c: &mut Cpu, this: u32) -> u32 {
    audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE)
}

/// The holder: the stream system `cMusicSys::_vb$10cStreamSys` names (`this + 0x118`).
fn holder_of(c: &mut Cpu, this: u32) -> u32 {
    audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE)
}

/// `((a.x * b.x + a.y * b.y) + a.z * b.z) + a.w * b.w`, each sum one VU add.
fn dot4(a: Quad, b: Quad) -> VuF32 {
    let p = [0, 1, 2, 3].map(|i| a[i] * b[i]);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

// --- BELibrary, sections, splash managers, replay, the audio system's small functions. ---------

/// `void* BELibrary_GetInterface(BELibrary*, kind)` (0x14dd58): the method in slot 1 of the
/// current library's table, called with the library (adjusted by the slot's `this` delta), the
/// kind in the 64-bit `a1` and the library itself in `a2`; its answer is the answer of this.
/// `a3` reaches the method as the caller left it, like the old body (the method has two
/// parameters: the `a3` listed by the audit is stale).
pub fn be_library_get_interface(c: &mut Cpu, kind: u64) -> R<()> {
    let index = rd32(c, BE_INDEX);
    let lib = rd32(c, BE_TABLE.wrapping_add(index.wrapping_mul(4)));
    let table = rd32(c, lib.wrapping_add(4));
    let delta = c.lh(table.wrapping_add(8)) as u32;
    let method = rd32(c, table.wrapping_add(0xc));
    c.g[A0][0] = sx(lib.wrapping_add(delta));
    c.g[A1][0] = kind;
    c.g[A2][0] = sx(lib);
    call_ptr(c, method, JOB_RA)
}

/// `int SectionMan_FindLogicalSection(SectionMan*, world_section)` (0x22e0e0): the index of
/// the record whose id is the 64-bit `world_section`, or 50 (`a0` is not read).
pub fn section_man_find_logical_section(c: &mut Cpu, world_section: u64) -> u32 {
    for i in 0..SECTION_COUNT {
        let id = c.lw(SECTION_TABLE.wrapping_add(16 * i + 4));
        if id == world_section {
            return i;
        }
    }
    SECTION_COUNT
}

/// `void* GameModule_GetSplashManager(GameModule*, int index)` (0x2306a8).
pub fn game_module_get_splash_manager(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let slot =
        c.read_object::<GameModule, _>(this, |g| g.splash_manager.get(index as usize).copied());
    match slot {
        Some(v) => v,
        None => {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "GameModule_GetSplashManager: index past the two splash managers",
            );
            0
        }
    }
}

/// `void Replay_OnRiderReset(Replay*, rider)` (0x270970): unless a replay is busy, the highlight
/// of the rider's index is cancelled and the instant replay with it. The audit's `a2` / `a3` are
/// stale.
pub fn replay_on_rider_reset(c: &mut Cpu, replay: u32, rider: u32) -> R<()> {
    let busy = read_replay(c, replay, |r| r.auto_replay != 0 || r.instant_replay != 0);
    if busy || replay_state(c, replay) != 0 {
        return Ok(());
    }
    let index = gcall64(c, REPLAY_FIND_RIDER_INDEX, [rider])?;
    if (index as i64) < 0 {
        return Ok(());
    }
    gcall(c, REPLAY_CANCEL_HIGHLIGHT, [replay, index as u32])?;
    gcall(c, REPLAY_CANCEL_INSTANT_REPLAY, [replay])?;
    Ok(())
}

/// `void SSXAudioSystem_RiderRelease(SSXAudioSystem*, Rider*)` (0x289af8): stops the sounds that
/// belong to the rider.
pub fn ssx_audio_system_rider_release(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    gcall(c, KILL_RIDER_TIMERS, [this, rider])?;
    Ok(())
}

// --- BankMonitor. -------------------------------------------------------------------------------

/// `BankInstance* BankMonitor_FindInstance(BankMonitor*, id, kind)` (0x2ad550): the first of the
/// 64 instances that `BankInstance_PollFree` reports 0 for and whose kind and id words are the
/// 64-bit `kind` and `id`; 0 if none. The audit's `a3` is stale.
pub fn bank_monitor_find_instance(c: &mut Cpu, bm: u32, id: u64, kind: u64) -> R<u32> {
    let mut off = 0u32;
    for _ in 0..INSTANCE_COUNT {
        let base = read_audio_base(c, bm, BANK_MONITOR, |a| a.bank_monitor_instance);
        let polled = gcall64(c, BANK_POLL_FREE, [base.wrapping_add(off)])?;
        if polled == 0 {
            let base = read_audio_base(c, bm, BANK_MONITOR, |a| a.bank_monitor_instance);
            let p = base.wrapping_add(off);
            let (inst_kind, inst_handle) = c
                .read_object::<ssx3_game_sound::sound_state::BankMonitorInstance, _>(p, |i| {
                    (i.kind, i.handle)
                });
            if sx(inst_kind) == kind && sx(inst_handle) == id {
                return Ok(p);
            }
        }
        off = off.wrapping_add(INSTANCE_SIZE);
    }
    Ok(0)
}

/// `void BankMonitor_StopHandle(BankMonitor*, id, kind, float fade)` (0x2ad5f0): the found
/// instance is reset (`fade == 0`) or faded out. `fade` is in `f12`, which the search calls see
/// too and may change, so it is loaded again for the fade. The audit's `a3` is stale.
pub fn bank_monitor_stop_handle(c: &mut Cpu, bm: u32, id: u64, kind: u64, fade: FpuF32) -> R<()> {
    c.f[12] = fade.0;
    let instance = bank_monitor_find_instance(c, bm, id, kind)?;
    if instance == 0 {
        return Ok(());
    }
    if fade.eq_s(FpuF32::ZERO) {
        gcall(c, BANK_RESET, [instance])?;
    } else {
        c.f[12] = fade.0;
        gcall(c, BANK_FADE_VOLUME, [instance, SIGNED_MINUS_ONE, 1])?;
    }
    Ok(())
}

/// `void SSXAudioSystem_StopTrickMeterSound(SSXAudioSystem*, Rider*)` (0x29b3c0): stops the
/// trick-meter handle when there is no rider (the 64-bit pointer is 0) or the rider has both
/// listener flags. The audit's `a3` is stale.
pub fn stop_trick_meter_sound(c: &mut Cpu, this: u32, rider: u64) -> R<()> {
    if rider != 0 {
        let rider = rider as u32;
        let (human, local) = read_rider(c, rider, |r| (r.is_human, r.is_local));
        if human == 0 || local == 0 {
            return Ok(());
        }
    }
    let handle = read_audio(c, this, |a| a.uber_spin_handle as u32);
    if handle == SIGNED_MINUS_ONE {
        return Ok(());
    }
    let holder = holder_of(c, this);
    let vs = vbase(c, holder);
    bank_monitor_stop_handle(c, vs.wrapping_add(M_PARAMS), sx(handle), 1, FpuF32::ZERO)?;
    with_audio(c, this, |a| a.uber_spin_handle = -1);
    Ok(())
}

// --- The sound manager's per-sound arrays. -------------------------------------------------------

/// `array[cur] = v` for the array pointer at `base + arr`, `cur` and the pointer read each time.
fn put_cur(c: &mut Cpu, base: u32, level: Level, v: u32) {
    let (cur, array) = read_audio_base(c, base, BANK_MANAGER, |a| {
        (a.opts_inst as u32, level_array(a, level))
    });
    wr32(c, array.wrapping_add(cur.wrapping_mul(4)), v);
}

/// The inline position word of the open level.
fn put_position(c: &mut Cpu, base: u32, v: u32) {
    let cur = opts_inst(c, base);
    if cur < 4 {
        with_audio_base(c, base, BANK_MANAGER, |a| a.opts_position[cur as usize] = v);
    } else {
        wr32(
            c,
            base.wrapping_add(cur.wrapping_mul(4)).wrapping_add(M_POS),
            v,
        );
    }
}

/// The viewer-side sound manager: the bank manager the holder's
/// `cStreamSys::_vb$12cBankManager` word names.
fn viewer_side(c: &mut Cpu, this: u32) -> u32 {
    let holder = holder_of(c, this);
    vbase(c, holder)
}

fn put_viewer(c: &mut Cpu, this: u32, level: Level, v: u32) {
    let vs = viewer_side(c, this);
    put_cur(c, vs, level, v);
}

fn store_pos(c: &mut Cpu, this: u32, pos: u32) {
    let vs = viewer_side(c, this);
    put_position(c, vs, pos);
}

/// The listener index of `who` goes in the viewer side's views array (the holder is read before
/// the call, the viewer side after).
fn view_of(c: &mut Cpu, this: u32, who: u32) -> R<()> {
    let holder = holder_of(c, this);
    let view = gcall(c, GET_RIDER_LISTENER_INDEX, [this, who])?;
    let vs = vbase(c, holder);
    put_cur(c, vs, Level::Viewport, view);
    Ok(())
}

/// Begin a sound: the next record of the manager is filled from the template and the defaults,
/// bank and patch are stored, the volume goes in the viewer side's array and its low byte
/// (clamped to 0..=127) in the record's first byte, and the channel gain pointer is the answer
/// word.
fn sfx_begin(c: &mut Cpu, this: u32, bank: u32, patch: u32, vol: u32) -> R<()> {
    let mgr = bank_manager(c, this);
    let cur = opts_inst(c, mgr).wrapping_add(1);
    set_opts_inst(c, mgr, cur);

    let entries = opts_current(c, mgr);
    let mut template = [0u32; 6];
    for (i, w) in template.iter_mut().enumerate() {
        *w = rd32(c, mgr.wrapping_add(M_TEMPLATE + 4 * i as u32));
    }
    let entry = entries.wrapping_add(cur.wrapping_mul(ENTRY_SIZE));
    for (i, w) in template.iter().enumerate() {
        wr32(c, entry.wrapping_add(4 * i as u32), *w);
    }
    put_position(c, mgr, 0);
    put_cur(c, mgr, Level::PosStatic, 0);
    let cur = opts_inst(c, mgr);
    let entries = opts_current(c, mgr);
    let first = c.lb(entries.wrapping_add(cur.wrapping_mul(ENTRY_SIZE))) as u32;
    put_cur(c, mgr, Level::BaseVol, first);
    put_cur(c, mgr, Level::VolControl, 0);
    // The callback record is cleared by the guest `memset`: lent to it.
    let record = callback_record(mgr, cur);
    c.lend_at(&[record], |c| gcall(c, MEMSET, [record, 0, 8]))?;
    for level in [Level::Ptr, Level::Viewport, Level::Vanish, Level::Radius] {
        put_cur(c, mgr, level, 0);
    }
    for (off, v) in [(4u32, 0u32), (0, 100), (8, 90), (0xc, 50)] {
        let (cur, records) =
            read_audio_base(c, mgr, BANK_MANAGER, |a| (a.opts_inst as u32, a.opts_delay));
        wr32(
            c,
            records.wrapping_add(cur.wrapping_mul(16)).wrapping_add(off),
            v,
        );
    }
    for (level, v) in [
        (Level::ExternalVol, 0u32),
        (Level::TwoPlayerPan, 0),
        (Level::TwoPlayerSide, 0),
        (Level::MapToMaxVol, 0x7f),
        (Level::CloseOnEnd, 1),
    ] {
        put_cur(c, mgr, level, v);
    }

    let mgr = bank_manager(c, this);
    let banks = read_audio(c, this, |a| a.bank_sys_bank);
    let cur = opts_inst(c, mgr);
    wr32(c, banks.wrapping_add(cur.wrapping_mul(4)), bank);
    let mgr = bank_manager(c, this);
    let patches = read_audio(c, this, |a| a.bank_sys_patch);
    let cur = opts_inst(c, mgr);
    wr32(c, patches.wrapping_add(cur.wrapping_mul(4)), patch);

    let vs = viewer_side(c, this);
    put_cur(c, vs, Level::BaseVol, vol);
    let (cur, volumes, entries) = read_audio_base(c, vs, BANK_MANAGER, |a| {
        (a.opts_inst as u32, a.opts_base_vol, a.opts_current)
    });
    let level = rd32(c, volumes.wrapping_add(cur.wrapping_mul(4))) as i32;
    let byte = if level >= 127 {
        0x7f
    } else if level < 0 {
        0
    } else {
        level as u8
    };
    c.sb(
        entries.wrapping_add(cur.wrapping_mul(ENTRY_SIZE)),
        byte as u64,
    );

    let holder = holder_of(c, this);
    let gain = gcall(c, GET_CHANNEL_GAIN_PTR, [this, 5, 0])?;
    let vs = vbase(c, holder);
    put_cur(c, vs, Level::VolControl, gain);
    Ok(())
}

fn has_listener(c: &mut Cpu, rider: u32) -> bool {
    let (human, local) = read_rider(c, rider, |r| (r.is_human, r.is_local));
    human != 0 && local != 0
}

/// Whether the rider's sound is audible: a rider without a computer and with the second
/// listener flag set always is, otherwise some view has to be in range (`f12` = 100.0 reaches
/// the check; a negative answer means none).
fn wipeout_in_range(c: &mut Cpu, this: u32, rider: u32) -> R<bool> {
    let computer = gvcall64(c, rider.wrapping_add(RIDER_OBJ), 0, SLOT_COMPUTER, &[])?;
    if computer == 0 && read_rider(c, rider, |r| r.is_local) != 0 {
        return Ok(true);
    }
    let pos = gvcall(c, rider.wrapping_add(RIDER_OBJ), 0, SLOT_POS, &[])?;
    c.f[12] = VIEW_RANGE;
    let view = gcall64(c, FIND_VIEW_IN_RANGE, [this, pos])?;
    Ok((view as i64) >= 0)
}

/// The volume (0..=127) of the rider's curve: `EvalCurve5` on a copy of the ten curve words with
/// the rider's volume in `f12`.
fn curve_volume(c: &mut Cpu, rider: u32) -> R<u32> {
    c.f[12] = read_rider(c, rider, |r| r.last_land_speed).to_bits();
    // The copy is lent: `EvalCurve5` reads the curve through its address.
    ssx3_game_base::scratch::lend(c, 0x28, |c, buf| {
        for i in 0..10 {
            let w = rd32(c, CURVE_TEMPLATE + 4 * i);
            wr32(c, buf + 4 * i, w);
        }
        gcall(c, EVAL_CURVE5, [buf])
    })?;
    Ok(FpuF32(c.f[0]).to_i32().clamp(0, 127) as u32)
}

/// Whether the listener answers are recorded: the rider has both listener flags and the replay
/// check passes (no replay is playing while the mode byte is 2).
fn replay_flag(c: &mut Cpu, this: u32, rider: u32) -> R<bool> {
    if !has_listener(c, rider) {
        return Ok(false);
    }
    let be = gcall(c, BE_GET_INSTANCE, [0u32; 0])?;
    gcall(c, BE_GET_INTERFACE, [be, 0])?;
    if c.lb(REPLAY_MODE_BYTE) != 2 {
        return Ok(false);
    }
    Ok(gcall64(c, IS_REPLAY_PLAYING, [this])? == 0)
}

// --- The wipeout sounds. -------------------------------------------------------------------------

/// `void SSXAudioSystem_PlayWipeoutImpact(SSXAudioSystem*, Rider*)` (0x296310): the audit's
/// `a2` / `a3` are stale.
pub fn play_wipeout_impact(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    if !wipeout_in_range(c, this, rider)? {
        return Ok(());
    }
    let vol = curve_volume(c, rider)?;
    let state = read_rider(c, rider, |r| r.surface_type) as u32;
    let (bank, patch) = if state == 2 || state == 3 {
        (10, 9)
    } else {
        // `Audio_Rand` gets the sound system the viewer side's play options name
        // (`cSndPlayOpts::_vb$9cSoundSys`, the vbase word at `M_PARAMS`).
        let vs = viewer_side(c, this);
        let sound_sys = vbase(c, vs.wrapping_add(M_PARAMS));
        let rand = gcall(c, AUDIO_RAND, [sound_sys])? & 0x7fff;
        (0, rand.wrapping_mul(3) / 0x7fff + 0x30)
    };
    let flag = replay_flag(c, this, rider)?;
    sfx_begin(c, this, bank, patch, vol)?;
    store_pos(c, this, rider.wrapping_add(RIDER_POS));
    view_of(c, this, rider)?;
    if flag {
        put_viewer(c, this, Level::TwoPlayerPan, 1);
        let player = read_rider(c, rider, |r| r.view_index) as u32;
        put_viewer(c, this, Level::TwoPlayerSide, player);
    }
    gcall(c, PLAY_PUSHED_SOUND, [this])?;
    Ok(())
}

/// What differs between the two wipeout loops: the rider's handle word, the patch and the
/// method-pointer words stored in the record.
struct Loop {
    /// Which handle word: the slide (first loop) or the tumble (second).
    tumble: bool,
    patch: u32,
    ptmf: u32,
}

const LOOP1: Loop = Loop {
    tumble: false,
    patch: 0x33,
    ptmf: PTMF_LOOP1,
};
const LOOP2: Loop = Loop {
    tumble: true,
    patch: 0x34,
    ptmf: PTMF_LOOP2,
};

fn start_wipeout_loop_with(c: &mut Cpu, this: u32, wc: u32, l: &Loop) -> R<()> {
    let rider = vbase(c, wc.wrapping_add(WC_RIDER));
    let handle = read_rider(c, rider, |r| {
        if l.tumble {
            r.wipeout_tumble_handle
        } else {
            r.wipeout_slide_handle
        }
    });
    if handle >= 0 {
        return Ok(());
    }
    if !wipeout_in_range(c, this, rider)? {
        return Ok(());
    }
    let vol = curve_volume(c, rider)?;
    let flag = replay_flag(c, this, rider)?;
    sfx_begin(c, this, 0, l.patch, vol)?;

    let rider = vbase(c, wc.wrapping_add(WC_RIDER));
    store_pos(c, this, rider.wrapping_add(RIDER_POS));
    let rider = vbase(c, wc.wrapping_add(WC_RIDER));
    view_of(c, this, rider)?;
    put_viewer(c, this, Level::Ptr, wc);
    let lo = rd32(c, l.ptmf);
    let hi = rd32(c, l.ptmf.wrapping_add(4));
    let vs = viewer_side(c, this);
    let cur = opts_inst(c, vs);
    if cur < 4 {
        with_audio_base(c, vs, BANK_MANAGER, |a| {
            let cb = &mut a.opts_callback[cur as usize];
            cb.delta = lo as i16;
            cb.index = (lo >> 16) as i16;
            cb.pfn = hi;
        });
    } else {
        let record = callback_record(vs, cur);
        wr32(c, record, lo);
        wr32(c, record.wrapping_add(4), hi);
    }
    put_viewer(c, this, Level::CloseOnEnd, 0);
    if flag {
        put_viewer(c, this, Level::TwoPlayerPan, 1);
        let rider = vbase(c, wc.wrapping_add(WC_RIDER));
        let player = read_rider(c, rider, |r| r.view_index) as u32;
        put_viewer(c, this, Level::TwoPlayerSide, player);
    }
    let handle = gcall(c, PLAY_PUSHED_SOUND, [this])?;
    let rider = vbase(c, wc.wrapping_add(WC_RIDER));
    with_rider(c, rider, |r| {
        if l.tumble {
            r.wipeout_tumble_handle = handle as i32;
        } else {
            r.wipeout_slide_handle = handle as i32;
        }
    });
    Ok(())
}

/// `void SSXAudioSystem_StartWipeoutLoop(SSXAudioSystem*, WipeoutController*)` (0x296868): the
/// audit's `a2` / `a3` are stale.
pub fn start_wipeout_loop(c: &mut Cpu, this: u32, wc: u32) -> R<()> {
    start_wipeout_loop_with(c, this, wc, &LOOP1)
}

/// `void SSXAudioSystem_StartWipeoutLoop2(SSXAudioSystem*, WipeoutController*)` (0x296e80): the
/// same with the second handle word, patch and record words.
pub fn start_wipeout_loop2(c: &mut Cpu, this: u32, wc: u32) -> R<()> {
    start_wipeout_loop_with(c, this, wc, &LOOP2)
}

/// `void SSXAudioSystem_PlayRiderCollisionSound(SSXAudioSystem*, Rider* a, Rider* b)` (0x298488):
/// when a view is in range of `a` and one of the riders has both listener flags, no collision
/// sound is playing, the volume comes from the distance of the two riders' quads
/// (`sqrt(|qa + qb|^2)`, truncated) through the curve table. The audit's `a3` is stale.
pub fn play_rider_collision_sound(c: &mut Cpu, this: u32, a: u32, b: u32) -> R<()> {
    let pos = gvcall(c, a.wrapping_add(RIDER_OBJ), 0, SLOT_POS, &[])?;
    c.f[12] = VIEW_RANGE;
    let view = gcall64(c, FIND_VIEW_IN_RANGE, [this, pos])?;
    if (view as i64) < 0 {
        return Ok(());
    }
    let pos = gvcall(c, a.wrapping_add(RIDER_OBJ), 0, SLOT_POS, &[])?;
    c.f[12] = VIEW_RANGE;
    if gcall64(c, IS_ANY_VIEW_IN_RANGE, [this, pos])? == 0 {
        return Ok(());
    }
    if !has_listener(c, a) && !has_listener(c, b) {
        return Ok(());
    }
    if gcall64(c, IS_TRACKED_SOUND_PLAYING, [this, SOUND_COLLISION, 0])? != 0 {
        return Ok(());
    }
    let vel_a = gvcall(c, a.wrapping_add(RIDER_OBJ), 0, SLOT_VELOCITY, &[])?;
    let vel_b = gvcall(c, b.wrapping_add(RIDER_OBJ), 0, SLOT_VELOCITY, &[])?;
    let qa = rider_quad_at(c, a, vel_a, RIDER_VELOCITY);
    let qb = rider_quad_at(c, b, vel_b, RIDER_VELOCITY);
    let sum = [0, 1, 2, 3].map(|i| qa[i] + qb[i]);
    let length = VuF32::sqrt(dot4(sum, sum));
    let rounded = FpuF32(length.0).to_i32();
    c.f[12] = FpuF32::from_i32(rounded).0;
    gcall(c, EVAL_CURVE_TABLE, [1])?;
    let vol = FpuF32(c.f[0]).to_i32() as u32;
    sfx_begin(c, this, 0, 0x36, vol)?;

    c.f[12] = VIEW_RANGE;
    c.f[13] = MINUS_ONE;
    let vs = viewer_side(c, this);
    gcall(c, SET_RADIUS_VANISH, [vs.wrapping_add(M_PARAMS)])?;
    view_of(c, this, a)?;
    store_pos(c, this, a.wrapping_add(RIDER_POS));
    let handle = gcall(c, PLAY_PUSHED_SOUND, [this])?;
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    let vs = viewer_side(c, this);
    let track = read_audio_base(c, vs, BANK_MANAGER, |a| a.monitor_counter as u32);
    gcall(
        c,
        TRACK_SOUND,
        [this, SOUND_COLLISION, handle, track.wrapping_add(0x32)],
    )?;
    Ok(())
}

// --- Rider paint. -------------------------------------------------------------------------------

/// A paint layer's sampler (slot 2 of the layer's table): the rider's position in `f12` / `f13`,
/// the scale in `f14`, the layer as the argument; its answer.
fn sample(c: &mut Cpu, layer: u32, x: u32, y: u32, scale: u32) -> R<u32> {
    c.f[12] = x;
    c.f[13] = y;
    c.f[14] = scale;
    gvcall(c, layer, LAYER_VTABLE, LAYER_SAMPLE_SLOT, &[layer])
}

/// `void SSXAudioSystem_UpdateRiderWorldPaint(SSXAudioSystem*, Rider*)` (0x2898a8): the audit's
/// `a2` / `a3` are not read.
pub fn update_rider_world_paint(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    let player = read_rider(c, rider, |r| r.view_index) as u32;
    if player >= 2 {
        return Ok(());
    }
    let pos = gvcall(c, rider.wrapping_add(RIDER_OBJ), 0, SLOT_POS, &[])?;
    let q = rider_quad_at(c, rider, pos, RIDER_POS);
    let (x, y) = (q[0].0, q[1].0);
    if gcall64(c, IS_GAME_MUSIC_ENABLED, [sys])? != 0 {
        let scale = rd32(c, PAINT_SCALE_MUSIC);
        let layer = read_audio(c, sys, |a| a.music_trigger_query[player as usize]);
        let v = sample(c, layer, x, y, scale)?;
        gcall(c, HANDLE_MUSIC_TRIGGER, [sys, rider, v])?;
        let layer = read_audio(c, sys, |a| a.mix_query[player as usize]);
        let v = sample(c, layer, x, y, scale)?;
        gcall(c, APPLY_MIX_PAINT, [sys, rider, v])?;
    }
    if gcall64(c, IS_SOUND_MODE_2, [sys])? != 0 {
        let layer = read_audio(c, sys, |a| a.ambience_query[player as usize]);
        let scale = rd32(c, PAINT_SCALE_SOUND);
        let v = sample(c, layer, x, y, scale)?;
        gcall(c, APPLY_MUSIC_TRIGGER_PAINT, [sys, rider, v])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound). `v0` is whatever the last callee left.
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], with an integer result.
fn done_v(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_library_get_interface(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let kind = arg64(c, 1);
    let r = be_library_get_interface(c, kind);
    done(c, ra, r);
}

fn a_section_man_find_logical_section(c: &mut Cpu) {
    let v = section_man_find_logical_section(c, arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_game_module_get_splash_manager(c: &mut Cpu) {
    let v = game_module_get_splash_manager(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_replay_on_rider_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = replay_on_rider_reset(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_ssx_audio_system_rider_release(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_rider_release(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_bank_monitor_find_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_find_instance(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_v(c, ra, r);
}

fn a_bank_monitor_stop_handle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fade = farg(c, 0);
    let r = bank_monitor_stop_handle(c, arg(c, 0), arg64(c, 1), arg64(c, 2), fade);
    done(c, ra, r);
}

fn a_stop_trick_meter_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stop_trick_meter_sound(c, arg(c, 0), arg64(c, 1));
    done(c, ra, r);
}

fn a_update_rider_world_paint(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_rider_world_paint(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_play_wipeout_impact(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = play_wipeout_impact(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_start_wipeout_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_wipeout_loop(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_start_wipeout_loop2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_wipeout_loop2(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_play_rider_collision_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = play_rider_collision_sound(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_dd58,
        a_be_library_get_interface,
        "BELibrary_GetInterface",
    ),
    (
        0x0022_e0e0,
        a_section_man_find_logical_section,
        "SectionMan_FindLogicalSection",
    ),
    (
        0x0023_06a8,
        a_game_module_get_splash_manager,
        "GameModule_GetSplashManager",
    ),
    (0x0027_0970, a_replay_on_rider_reset, "Replay_OnRiderReset"),
    (
        0x0028_98a8,
        a_update_rider_world_paint,
        "SSXAudioSystem_UpdateRiderWorldPaint",
    ),
    (
        0x0028_9af8,
        a_ssx_audio_system_rider_release,
        "SSXAudioSystem_RiderRelease",
    ),
    (
        0x0029_6310,
        a_play_wipeout_impact,
        "SSXAudioSystem_PlayWipeoutImpact",
    ),
    (
        0x0029_6868,
        a_start_wipeout_loop,
        "SSXAudioSystem_StartWipeoutLoop",
    ),
    (
        0x0029_6e80,
        a_start_wipeout_loop2,
        "SSXAudioSystem_StartWipeoutLoop2",
    ),
    (
        0x0029_8488,
        a_play_rider_collision_sound,
        "SSXAudioSystem_PlayRiderCollisionSound",
    ),
    (
        0x0029_b3c0,
        a_stop_trick_meter_sound,
        "SSXAudioSystem_StopTrickMeterSound",
    ),
    (
        0x002a_d550,
        a_bank_monitor_find_instance,
        "BankMonitor_FindInstance",
    ),
    (
        0x002a_d5f0,
        a_bank_monitor_stop_handle,
        "BankMonitor_StopHandle",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::vbase::adopt_vbases;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x7f0;
    const MAGIC: u32 = 0x4e38_4301;
    const SALT: u64 = 0x4e38_4301;

    // Rider fields the fixtures write raw.
    const RIDER_STATE: u32 = 0x438;
    const RIDER_VOLUME: u32 = 0x770;
    const RIDER_LOOP1: u32 = 0x774;
    const RIDER_LOOP2: u32 = 0x778;
    const RIDER_PLAYER: u32 = 0x870;
    const RIDER_LISTENER_A: u32 = 0x874;
    const RIDER_LISTENER_B: u32 = 0x87c;

    // The fixtures live in `DATA + 0x10000..0x20000`.
    const W: u32 = DATA + 0x1_0000;
    /// The number of method-table fakes called so far.
    const VN: u32 = W;
    /// What the method-table fakes answer (by call index modulo 16) and the `f14` they saw.
    const VSCRIPT: u32 = W + 0x10;
    const F14LOG: u32 = W + 0x50;
    /// `TrackSound`'s `t0` / `t1`, `KillRiderTimers`' rider, the recorded curve buffers.
    const REC_T0: u32 = W + 0x90;
    const REC_T1: u32 = W + 0x94;
    const REC_RIDER: u32 = W + 0x98;
    const REC_N: u32 = W + 0xa0;
    const REC: u32 = W + 0x100;
    /// What `BankInstance_PollFree` answers per instance.
    const POLLS: u32 = W + 0x200;
    /// The answers of the fakes (one word each).
    const ANS: u32 = W + 0x400;
    const RES: u32 = W + 0x600;
    const RIDER_A: u32 = W + 0x1000;
    const VT: u32 = W + 0x1a00;
    const RIDER_B: u32 = W + 0x2000;
    const WC: u32 = W + 0x2a00;
    const LAYERS: u32 = W + 0x2b00;
    const LVT: u32 = W + 0x2c00;
    const HOLDER: u32 = W + 0x2d00;
    const QUAD_A: u32 = W + 0x2e00;
    const QUAD_B: u32 = W + 0x2e40;
    const QUAD_P: u32 = W + 0x2e80;
    const MGR: u32 = W + 0x3000;
    const VMGR: u32 = W + 0x3400;
    const ARR_M: u32 = W + 0x3800;
    const ARR_V: u32 = W + 0x4000;
    const BANKS: u32 = W + 0x4800;
    const PATCHES: u32 = W + 0x4840;
    const INST: u32 = W + 0x5000;
    const THIS: u32 = W + 0x8000;
    const VS: u32 = W + 0x9000;
    const REPLAY: u32 = W + 0x9c00;
    const BM: u32 = W + 0xa400;
    const LIBS: u32 = W + 0xb000;
    const LIB_VTS: u32 = W + 0xc000;

    // The cells of `ANS`.
    const A_BE_GET: u32 = 0;
    const A_FIND_RIDER: u32 = 1;
    const A_GAIN: u32 = 2;
    const A_LISTENER: u32 = 3;
    const A_REPLAYING: u32 = 4;
    const A_FIND_VIEW: u32 = 5;
    const A_ANY_VIEW: u32 = 6;
    const A_MUSIC: u32 = 7;
    const A_SOUND2: u32 = 8;
    const A_PUSHED: u32 = 9;
    const A_TRACKED: u32 = 10;
    const A_RAND: u32 = 11;
    const A_CURVE5: u32 = 12;
    const A_CURVE_TABLE: u32 = 13;

    /// The method-table targets (`FAKE + off`): the rider's quad (2), position (5) and computer
    /// (9) methods, a layer's sampler and a library's interface method.
    const T_QUAD: u32 = fakes::FAKE + 0x20;
    const T_POS: u32 = fakes::FAKE + 0x50;
    const T_COMPUTER: u32 = fakes::FAKE + 0x90;
    const T_SAMPLE: u32 = fakes::FAKE + 0xa0;
    const T_LIBRARY: u32 = fakes::FAKE + 0xb0;

    /// The manager's array pointers: (offset, array index).
    const ARRAY_PTRS: [(u32, u32); 14] = [
        (M_ZERO_20C, 0),
        (M_VOLUMES, 1),
        (M_ANSWERS, 2),
        (M_WC, 3),
        (M_VIEWS, 4),
        (M_ARR_240, 5),
        (M_ARR_244, 6),
        (M_REC16, 7),
        (M_ARR_24C, 8),
        (M_ARR_250, 9),
        (M_LOOPING, 10),
        (M_LISTENER, 11),
        (M_LISTENER_PLAYER, 12),
        (M_ENTRIES, 13),
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn ans(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(ANS + 4 * i)
    }

    fn ans_put(c: &mut Cpu, i: u32, v: u32) {
        put32(c, ANS + 4 * i, v);
    }

    fn script(c: &mut Cpu, v: &[u32]) {
        for (i, w) in v.iter().enumerate() {
            put32(c, VSCRIPT + 4 * i as u32, *w);
        }
    }

    /// `EvalCurve5` records the ten words it is given.
    fn record_curve(c: &mut Cpu) {
        let buf = c.g[A0][0] as u32;
        let n = c.bus.read32(REC_N);
        for i in 0..10 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(REC + 0x40 * n + 4 * i, w);
        }
        c.bus.write32(REC_N, n + 1);
    }

    /// The real call may destroy `f12`.
    fn poll(c: &mut Cpu) -> u32 {
        c.f[12] = 0x7f7f_dead;
        let n = ((c.g[A0][0] as u32).wrapping_sub(INST) / INSTANCE_SIZE) & 63;
        c.bus.read32(POLLS + 4 * n)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| ans(c, A_BE_GET);
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |_| 0;
        fake_find_rider s07 OVERRIDE_00270730 f_00270730__generated |c| ans(c, A_FIND_RIDER);
        fake_cancel_highlight s07 OVERRIDE_00270DE0 f_00270de0__generated |_| 0;
        fake_cancel_instant s07 OVERRIDE_00270628 f_00270628__generated |_| 0;
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| ans(c, A_GAIN);
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| ans(c, A_LISTENER);
        fake_replaying s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| ans(c, A_REPLAYING);
        fake_find_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| ans(c, A_FIND_VIEW);
        fake_any_view s07 OVERRIDE_00288C08 f_00288c08__generated |c| ans(c, A_ANY_VIEW);
        fake_music s07 OVERRIDE_0028D960 f_0028d960__generated |c| ans(c, A_MUSIC);
        fake_music_trigger s07 OVERRIDE_0028D988 f_0028d988__generated |_| 0;
        fake_sound2 s07 OVERRIDE_002899E8 f_002899e8__generated |c| ans(c, A_SOUND2);
        fake_music_paint s07 OVERRIDE_002899F8 f_002899f8__generated |_| 0;
        fake_mix_paint s07 OVERRIDE_00289C98 f_00289c98__generated |_| 0;
        fake_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| ans(c, A_PUSHED);
        fake_curve5 s07 OVERRIDE_00290B58 f_00290b58__generated |c| {
            record_curve(c);
            c.f[0] = ans(c, A_CURVE5);
            0
        };
        fake_curve_table s07 OVERRIDE_00290C10 f_00290c10__generated |c| {
            c.f[0] = ans(c, A_CURVE_TABLE);
            0
        };
        fake_kill_timers s07 OVERRIDE_00292AE8 f_00292ae8__generated |c| {
            // The harness takes a 0 in `a1` for an argument that is not passed.
            let rider = c.g[A1][0] as u32;
            c.bus.write32(REC_RIDER, rider);
            0
        };
        fake_tracked s08 OVERRIDE_00295028 f_00295028__generated |c| ans(c, A_TRACKED);
        fake_track_sound s08 OVERRIDE_00295628 f_00295628__generated |c| {
            let (t0, t1) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
            c.bus.write32(REC_T0, t0);
            c.bus.write32(REC_T1, t1);
            0
        };
        fake_radius s08 OVERRIDE_002A9988 f_002a9988__generated |_| 0;
        fake_reset s08 OVERRIDE_002ABB38 f_002abb38__generated |_| 0;
        fake_poll s08 OVERRIDE_002ABB80 f_002abb80__generated poll;
        fake_fade s08 OVERRIDE_002ACB80 f_002acb80__generated |_| 0;
        fake_rand s08 OVERRIDE_002ADF60 f_002adf60__generated |c| ans(c, A_RAND);
    }

    /// The method-table calls (targets `FAKE + off`) answer the next word of `VSCRIPT` and log
    /// the `f14` they saw; the rest maps as the kernel boundary does.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (fakes::FAKE..fakes::FAKE + 0x100).contains(&t) {
            let n = c.bus.read32(VN);
            c.bus.write32(VN, n + 1);
            let v = c.bus.read32(VSCRIPT + 4 * (n & 15));
            let f14 = c.f[14];
            c.bus.write32(F14LOG + 4 * (n & 15), f14);
            return Map::AsWith(*r, sx(v));
        }
        fakes::kernel_map(c, r)
    }

    /// As [`vmap`]; the old stop and search bodies are reached through traced calls that the
    /// typed chain makes natively.
    fn smap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x002a_d550 | 0x002a_d5f0 => Map::Drop(0),
            _ => vmap(c, r),
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// A machine for the function at `entry`: scrambled registers, `pc` at the entry (the old
    /// bodies written as loops start from it), the fakes armed.
    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        r
    }

    /// The constants of the game image that the bodies read.
    fn constants(c: &mut Cpu, r: &mut Rng) {
        for i in 0..10 {
            let v = r.f32(50.0);
            put32(c, CURVE_TEMPLATE + 4 * i, v);
        }
        for at in [PTMF_LOOP1, PTMF_LOOP2] {
            let (lo, hi) = (r.next_u32(), r.next_u32());
            put32(c, at, lo);
            put32(c, at + 4, hi);
        }
        let mode = pick(r, &[2, 2, 0, 5]);
        c.sb(REPLAY_MODE_BYTE, mode as u64);
        let (a, b) = (r.f32(100.0), r.f32(100.0));
        put32(c, GAME_GP - 0x45e0, a);
        put32(c, GAME_GP - 0x45dc, b);
    }

    /// What the faked callees answer.
    fn answers(c: &mut Cpu, r: &mut Rng) {
        let v = r.next_u32() | 1;
        ans_put(c, A_BE_GET, v);
        let v = pick(r, &[u32::MAX, 0, 3, 0x7fff_ffff, 0x8000_0000]);
        ans_put(c, A_FIND_RIDER, v);
        let v = r.next_u32();
        ans_put(c, A_GAIN, v);
        let v = pick(r, &[0, 1, 2, u32::MAX]);
        ans_put(c, A_LISTENER, v);
        let v = pick(r, &[0, 1, 0, 7]);
        ans_put(c, A_REPLAYING, v);
        let v = pick(r, &[0, 5, u32::MAX, 0x8000_0000, 3, 7]);
        ans_put(c, A_FIND_VIEW, v);
        let v = pick(r, &[0, 1, 5]);
        ans_put(c, A_ANY_VIEW, v);
        let v = pick(r, &[0, 1]);
        ans_put(c, A_MUSIC, v);
        let v = pick(r, &[0, 1, 0x1234]);
        ans_put(c, A_SOUND2, v);
        let v = pick(r, &[0, 3, 0x1234, u32::MAX, 0x7fff_ffff]);
        ans_put(c, A_PUSHED, v);
        let v = pick(r, &[0, 0, 1]);
        ans_put(c, A_TRACKED, v);
        let v = pick(
            r,
            &[0, 1, 0x7fff, 0x8000, 0x1234, 0xffff, 0x2345_6789, 0x4000],
        );
        ans_put(c, A_RAND, v);
        let v = pickf(
            r,
            &[1e10, -5.0, 126.9, 127.5, 300.0, 0.0, 12.3, -300.0, 77.7],
        );
        ans_put(c, A_CURVE5, v);
        let v = pickf(
            r,
            &[1e10, -5.0, 126.9, 127.5, 300.0, 0.0, 12.3, -300.0, 77.7],
        );
        ans_put(c, A_CURVE_TABLE, v);
    }

    /// One sound manager at `at` with its arrays at `arrays` and the current record `cur`.
    fn manager(c: &mut Cpu, r: &mut Rng, at: u32, arrays: u32, cur: u32) {
        for k in 0..14 {
            fill(c, r, arrays + 0x80 * k, 0x20);
        }
        fill(c, r, at + M_PARAMS, 0x2b);
        for (off, k) in ARRAY_PTRS {
            put32(c, at + off, arrays + 0x80 * k);
        }
        put32(c, at + M_CUR, cur);
    }

    /// The audio system: its manager, the viewer side (a second manager, or the same in about a
    /// quarter of the seeds), the holder, the bank and patch arrays.
    fn audio(c: &mut Cpu, r: &mut Rng) {
        let alias = r.next_u32() % 4 == 0;
        let cur = pick(r, &[u32::MAX, 0, 1, 2]);
        manager(c, r, MGR, ARR_M, cur);
        let vs = if alias {
            MGR
        } else {
            let cur = r.next_u32() % 4;
            manager(c, r, VMGR, ARR_V, cur);
            VMGR
        };
        put32(c, HOLDER, vs);
        put32(c, THIS, MGR);
        put32(c, THIS + AS_BANKS, BANKS);
        put32(c, THIS + AS_PATCHES, PATCHES);
        put32(c, THIS + AS_HOLDER, HOLDER);
        fill(c, r, BANKS, 0x10);
        fill(c, r, PATCHES, 0x10);
    }

    /// The rider's method table: slots 2, 5 and 9 point at distinct fakes, with random deltas.
    fn rider_vt(c: &mut Cpu, r: &mut Rng) {
        for (slot, target) in [
            (SLOT_VELOCITY, T_QUAD),
            (SLOT_POS, T_POS),
            (SLOT_COMPUTER, T_COMPUTER),
        ] {
            let delta = (r.next_u32() % 16 * 4) as u16;
            c.bus.write16(VT + 8 * slot, delta);
            put32(c, VT + 8 * slot + 4, target);
        }
    }

    /// A rider; `flags` bits 0 and 1 clear the two listener flags.
    fn rider(c: &mut Cpu, r: &mut Rng, at: u32, flags: u32) {
        fill(c, r, at, 0x240);
        put32(c, at + RIDER_OBJ, VT);
        let v = if flags & 1 != 0 { 0 } else { r.next_u32() | 1 };
        put32(c, at + RIDER_LISTENER_A, v);
        let v = if flags & 2 != 0 { 0 } else { r.next_u32() | 1 };
        put32(c, at + RIDER_LISTENER_B, v);
        let v = pick(r, &[2, 3, 0, 1, 4]);
        put32(c, at + RIDER_STATE, v);
        let v = pickf(r, &[0.0, 0.5, 1.0, 100.0, -3.0]);
        put32(c, at + RIDER_VOLUME, v);
        for off in [RIDER_LOOP1, RIDER_LOOP2] {
            let v = pick(r, &[u32::MAX, 0x8000_0000, u32::MAX, 0, 7]);
            put32(c, at + off, v);
        }
    }

    /// The bank monitor's 64 instances (kind and id words from small sets) and what
    /// `PollFree` answers for each.
    fn instances(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, INST, 64 * 0x30);
        for i in 0..64 {
            let kind = pick(r, &[1, 1, 2, 3]);
            let id = pick(r, &[5, 5, 6, 0x8000_0001]);
            put32(c, INST + INSTANCE_SIZE * i, kind);
            put32(c, INST + INSTANCE_SIZE * i + 4, id);
            let p = pick(r, &[0, 0, 0, 1, u32::MAX]);
            put32(c, POLLS + 4 * i, p);
        }
    }

    /// The wipeout fixtures: the audio system, a rider, the constants and the answers.
    fn wipeout(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = start(c, seed, entry);
        constants(c, &mut r);
        audio(c, &mut r);
        answers(c, &mut r);
        rider_vt(c, &mut r);
        let b = r.next_u32();
        rider(c, &mut r, RIDER_A, b);
        let computer = if b & 4 != 0 { 0 } else { 0x1234 };
        script(c, &[computer, QUAD_P]);
    }

    /// About half the seeds: the vbase words the bodies follow (the audio system's bank-manager
    /// and holder words, the holder's, the managers' play-option words and `extra`) are typed
    /// `VbPtr`s. Called after every raw write of the fixture.
    fn adopt_audio_vbases(c: &mut Cpu, seed: u32, extra: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            adopt_vbases(
                c,
                0,
                &[
                    THIS,
                    THIS + AS_HOLDER,
                    HOLDER,
                    MGR + M_PARAMS,
                    VMGR + M_PARAMS,
                ],
            );
            adopt_vbases(c, 0, extra);
        }
    }

    fn quad(c: &mut Cpu, r: &mut Rng, at: u32) {
        let v = match r.next_u32() % 4 {
            0 => [0; 4],
            1 => [1e20f32.to_bits(); 4],
            _ => [r.f32(100.0), r.f32(100.0), r.f32(100.0), r.f32(100.0)],
        };
        put_vec(c, at, v);
    }

    /// The method answers (kind 1 = BE library 1) of `BELibrary_GetInterface`: any of nine
    /// libraries, the table's delta, a 64-bit `kind` with and without sign extension, the answer
    /// of the library's method passed back as it is.
    #[test]
    fn be_library_get_interface_boundary() {
        store_v0!(o, ssx3_ee::s01::f_0014dd58__generated);
        store_v0!(t, a_be_library_get_interface);
        fakes::boundary_mapped(
            o,
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x14dd58, 0);
                c.pc = 0x0014_dd58;
                let index = r.next_u32() % 9;
                put32(c, BE_INDEX, index);
                for i in 0..9 {
                    put32(c, BE_TABLE + 4 * i, LIBS + 0x100 * i);
                    put32(c, LIBS + 0x100 * i + 4, LIB_VTS + 0x40 * i);
                    let delta = (r.next_u32() % 16 * 4) as u16;
                    c.bus.write16(LIB_VTS + 0x40 * i + 8, delta);
                    put32(c, LIB_VTS + 0x40 * i + 0xc, T_LIBRARY);
                }
                let v = r.next_u32();
                script(c, &[v]);
                let be = pick(&mut r, &[0, 0x1234_5678, LIBS]);
                let kind = pick(&mut r, &[0, 1, 5, 0x8000_0000]);
                args(c, &[be, kind]);
                if seed % 3 == 0 {
                    c.g[A1][0] = 0x1_0000_0000 | kind as u64;
                }
            },
            vmap,
            &[],
        );
    }

    /// Found at several indices, not found (50), and a 64-bit id that matches no sign-extended
    /// table word.
    #[test]
    fn section_man_find_logical_section_boundary() {
        store_v0!(o, ssx3_ee::s05::f_0022e0e0__generated);
        store_v0!(t, a_section_man_find_logical_section);
        fakes::boundary_mapped(
            o,
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x22e0e0, 0);
                c.pc = 0x0022_e0e0;
                for i in 0..50 {
                    let id = r.next_u32() % 64;
                    put32(c, SECTION_TABLE + 16 * i + 4, id);
                }
                let want = r.next_u32() % 64;
                let id = match seed % 4 {
                    0 => 0x1234,
                    _ => want,
                };
                args(c, &[0, id]);
                if seed % 7 == 0 {
                    c.g[A1][0] = 0x1_0000_0000 | id as u64;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Both indices of the table (the typed port halts past it: a state the game never reaches).
    #[test]
    fn game_module_get_splash_manager_boundary() {
        store_v0!(o, ssx3_ee::s06::f_002306a8__generated);
        store_v0!(t, a_game_module_get_splash_manager);
        fakes::boundary_mapped(
            o,
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x2306a8, 0);
                c.pc = 0x0023_06a8;
                fill(c, &mut r, THIS, 0x40);
                let index = pick(&mut r, &[0, 1]);
                args(c, &[THIS, index]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The three busy words (each clear in three quarters of the seeds: all clear reaches the
    /// calls), the rider index answers (negative, 0, 3, large): highlight and instant replay
    /// only for a non-negative index.
    #[test]
    fn replay_on_rider_reset_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s07::f_00270970__generated,
            a_replay_on_rider_reset,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x0027_0970);
                answers(c, &mut r);
                fill(c, &mut r, REPLAY, 0x20);
                let b = r.next_u32();
                for (n, off) in [REPLAY_BUSY_A, REPLAY_BUSY_B, 0].into_iter().enumerate() {
                    let v = if (b >> (2 * n)) & 3 == 0 {
                        r.next_u32() | 1
                    } else {
                        0
                    };
                    put32(c, REPLAY + off, v);
                }
                let rider = pick(&mut r, &[1, 2, 0x1234_5678, 0xffff_fff0]);
                if seed % 2 == 1 {
                    adopt_replay(c, REPLAY);
                }
                args(c, &[REPLAY, rider]);
            },
            vmap,
            &[],
        );
    }

    /// One call with both arguments passed on.
    #[test]
    fn ssx_audio_system_rider_release_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s07::f_00289af8__generated,
            a_ssx_audio_system_rider_release,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x0028_9af8);
                let (this, rider) = (r.next_u32(), r.next_u32());
                args(c, &[this, rider]);
            },
            vmap,
            &[],
        );
    }

    /// 64 instances with kinds and ids from small sets: a match at some index, none (0), a
    /// poll answer that rejects an instance, a 64-bit id without sign extension.
    #[test]
    fn bank_monitor_find_instance_boundary() {
        store_v0!(o, ssx3_ee::s08::f_002ad550__generated);
        store_v0!(t, a_bank_monitor_find_instance);
        fakes::boundary_mapped(
            o,
            t,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x002a_d550);
                instances(c, &mut r);
                put32(c, BM + BM_INSTANCES, INST);
                let id = pick(&mut r, &[5, 6, 0x8000_0001, 9]);
                let kind = pick(&mut r, &[1, 2, 3, 4]);
                args(c, &[BM, id, kind]);
                if seed % 5 == 0 {
                    c.g[A1][0] = 0x1_0000_0000 | id as u64;
                }
            },
            vmap,
            &[],
        );
    }

    /// The same instances; the fade `0.0`, `-0.0` (reset), `0.5`, a denormal and `-2.0` (fade
    /// out) in `f12`, which the search's poll calls see.
    #[test]
    fn bank_monitor_stop_handle_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002ad5f0__generated,
            a_bank_monitor_stop_handle,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x002a_d5f0);
                instances(c, &mut r);
                put32(c, BM + BM_INSTANCES, INST);
                let id = pick(&mut r, &[5, 6, 0x8000_0001, 9]);
                let kind = pick(&mut r, &[1, 2, 3, 4]);
                args(c, &[BM, id, kind]);
                c.f[12] = pickf(&mut r, &[0.0, -0.0, 0.5, 1e-40, -2.0]);
            },
            smap,
            &[],
        );
    }

    /// No rider, or a rider with the listener flags set or clear; the handle `-1` (nothing to
    /// stop), a small one or a negative one; found or not among the instances.
    #[test]
    fn stop_trick_meter_sound_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_0029b3c0__generated,
            a_stop_trick_meter_sound,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x0029_b3c0);
                instances(c, &mut r);
                let b = r.next_u32();
                rider(c, &mut r, RIDER_A, b);
                put32(c, THIS + AS_HOLDER, HOLDER);
                put32(c, HOLDER, VS);
                put32(c, VS + M_PARAMS + BM_INSTANCES, INST);
                let handle = pick(&mut r, &[u32::MAX, 5, 0x8000_0001, 6, 9]);
                put32(c, THIS + AS_TRICK_HANDLE, handle);
                let who = if b & 4 != 0 { 0 } else { RIDER_A };
                args(c, &[THIS, who]);
                adopt_audio_vbases(c, seed, &[]);
            },
            smap,
            &[],
        );
    }

    /// Players 0, 1 and out of range (returns at once); the music and sound-mode answers in all
    /// combinations; the layers' sampler answers, the position pair and the two `f14` scales are
    /// compared through the fakes.
    #[test]
    fn update_rider_world_paint_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s07::f_002898a8__generated,
            a_update_rider_world_paint,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x0028_98a8);
                constants(c, &mut r);
                answers(c, &mut r);
                rider_vt(c, &mut r);
                let b = r.next_u32();
                rider(c, &mut r, RIDER_A, b);
                let player = pick(&mut r, &[0, 1, 0, 1, 2, 5, 0x8000_0000]);
                put32(c, RIDER_A + RIDER_PLAYER, player);
                quad(c, &mut r, QUAD_P);
                c.bus.write16(LVT + 0x10, (r.next_u32() % 16 * 4) as u16);
                put32(c, LVT + 0x14, T_SAMPLE);
                for i in 0..6 {
                    put32(c, LAYERS + 0x20 * i + LAYER_VTABLE, LVT);
                }
                for (base, kind) in [(AS_PAINT_MUSIC, 0), (AS_PAINT_MIX, 1), (AS_PAINT_SOUND, 2)] {
                    for p in 0..2 {
                        put32(c, THIS + base + 4 * p, LAYERS + 0x20 * (2 * kind + p));
                    }
                }
                let samples = [r.next_u32(), r.next_u32(), r.next_u32()];
                // Half the seeds: `getPosition` answers the rider's own `mPosition` (typed read).
                let pos = if seed & 2 != 0 {
                    quad(c, &mut r, RIDER_A + RIDER_POS);
                    RIDER_A + RIDER_POS
                } else {
                    QUAD_P
                };
                script(c, &[pos, samples[0], samples[1], samples[2]]);
                args(c, &[THIS, RIDER_A]);
            },
            vmap,
            &[],
        );
    }

    /// A rider without a computer and with the second listener flag (no range check), a negative
    /// view answer (silent), the state 2 / 3 (bank 10, patch 9) and the others (bank 0, a random
    /// patch from `Audio_Rand`, which may exceed 0x7fff), the replay flag (both listener flags,
    /// the mode byte, `IsReplayPlaying`), curve answers across the clamp, the viewer side the
    /// same as the manager or not, current records -1..2.
    #[test]
    fn play_wipeout_impact_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_00296310__generated,
            a_play_wipeout_impact,
            SEEDS,
            &|c, seed| {
                wipeout(c, seed, 0x0029_6310);
                args(c, &[THIS, RIDER_A]);
                adopt_audio_vbases(c, seed, &[]);
            },
            vmap,
            &[],
        );
    }

    /// As the impact, with the controller: a non-negative handle word returns at once; the
    /// handle word, the record words, the controller and the rider are stored.
    #[test]
    fn start_wipeout_loop_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_00296868__generated,
            a_start_wipeout_loop,
            SEEDS,
            &|c, seed| {
                wipeout(c, seed, 0x0029_6868);
                put32(c, WC + WC_RIDER, RIDER_A);
                args(c, &[THIS, WC]);
                adopt_audio_vbases(c, seed, &[WC + WC_RIDER]);
            },
            vmap,
            &[],
        );
    }

    /// The second loop: its handle word, patch and record words.
    #[test]
    fn start_wipeout_loop2_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_00296e80__generated,
            a_start_wipeout_loop2,
            SEEDS,
            &|c, seed| {
                wipeout(c, seed, 0x0029_6e80);
                put32(c, WC + WC_RIDER, RIDER_A);
                args(c, &[THIS, WC]);
                adopt_audio_vbases(c, seed, &[WC + WC_RIDER]);
            },
            vmap,
            &[],
        );
    }

    /// Two riders with every combination of the listener flags, the view answers (negative, 0,
    /// in range), a collision sound already playing, quads of zeros, huge values and random
    /// floats (the distance and the curve answers across the clamp-free truncation).
    #[test]
    fn play_rider_collision_sound_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_00298488__generated,
            a_play_rider_collision_sound,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x0029_8488);
                constants(c, &mut r);
                audio(c, &mut r);
                answers(c, &mut r);
                rider_vt(c, &mut r);
                let b = r.next_u32();
                rider(c, &mut r, RIDER_A, b);
                rider(c, &mut r, RIDER_B, b >> 2);
                quad(c, &mut r, QUAD_A);
                quad(c, &mut r, QUAD_B);
                quad(c, &mut r, QUAD_P);
                // Half the seeds: `getVelocity` answers the riders' own `mVelocity` (typed reads).
                let (va, vb) = if seed & 2 != 0 {
                    quad(c, &mut r, RIDER_A + RIDER_VELOCITY);
                    quad(c, &mut r, RIDER_B + RIDER_VELOCITY);
                    (RIDER_A + RIDER_VELOCITY, RIDER_B + RIDER_VELOCITY)
                } else {
                    (QUAD_A, QUAD_B)
                };
                script(c, &[QUAD_P, QUAD_P, va, vb]);
                args(c, &[THIS, RIDER_A, RIDER_B]);
                adopt_audio_vbases(c, seed, &[]);
            },
            vmap,
            &[],
        );
    }
}

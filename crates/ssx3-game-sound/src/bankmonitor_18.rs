//! `bankmonitor_18` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-18`): the PATH
//! platform's stop-all/all-voices, fade volume / aux-send, settle-fade stops, volume-ramp step,
//! event flush, max branch ratio and fatal-exit entry points.
//!
//! PATH global state (the initialised byte, selected id/player pointer, tick and the four
//! 0x928-byte player records with their ramp settings, voice and event lists, branches and
//! segment tables) stays in guest RAM at its game address and layout, through named offsets.
//! Calls to every other function stay `gcall`/`gcall_full` calls by address so the call logs
//! match the generated bodies.
//!
//! The 32-bit mask / player id comparisons keep their whole 64-bit register values (the old
//! bodies compare `lw` sign-extended words against the full 64-bit incoming mask; `mask`,
//! `targetVol`, `fadeMs` and the FATAL variadic register lanes are therefore carried as `u64`).
//! All PATH FPU arithmetic (`PATH_TrackUpdateVolumeFade`, `PATH_GetMaxBranchRatio` and its
//! segment scan) uses `FpuF32` in the old operation order, with the old `cvt.s.w` / `cvt.w.s`
//! soft conversions (including the unsigned split pattern).
//!
//! `PATH_FatalExit`'s dead variadic stack spills (the frame is never restored because `exit(0)`
//! never returns) are not reproduced, nor are cycle charges, guest stack frames and saved
//! registers, stale argument lanes for callees that ignore them, and the void functions' `v0`
//! leftovers. The structured loop back edges keep the old event checks (`event_due` /
//! `deliver_event_here`); no kernel services are used.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::pathfinder::{read_track, with_track};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATH_SELECT_PLAYER: u32 = 0x003d_5450;
const PATH_FIND_MAP: u32 = 0x003d_4bb0;
const PATH_REMOVE_EVENT: u32 = 0x003d_1ba8;
const PATH_DEBUG_PRINTF: u32 = 0x003d_1658;
const PATH_TRACK_FADE_VOLUME: u32 = 0x003d_6318;
const PATH_TRACK_SET_AUX_SEND_FADE: u32 = 0x003d_6360;
const PATH_PLAT_STOP_TRACK_SOUND: u32 = 0x002a_f838;
const PATH_PLAT_GET_TRACK_VOLUME: u32 = 0x002a_f428;
const PATH_PLAT_SET_VOLUME: u32 = 0x002a_f6c0;
const EXIT: u32 = 0x0041_1310;
const FPTODP: u32 = 0x0041_3af8;
const DPADD: u32 = 0x0041_1f18;
const DTOUL: u32 = 0x0041_26a0;

// --- Guest globals and offsets. ----------------------------------------------------------------

const PATH_INITIALIZED: u32 = 0x0044_f42c;
const PATH_SELECTED_ID: u32 = 0x0044_f430;
const PATH_SELECTED_PLAYER: u32 = 0x0044_f420;
const PATH_TICK: u32 = 0x0044_f438;
const PATH_PLAYERS: u32 = 0x0051_7610;
const PATH_PLAYER_SIZE: u32 = 0x928;

const PLAYER_RAMP_DUR: u32 = 0x14;
const PLAYER_RAMP_MODE: u32 = 0x18;
const PLAYER_PATH_ID: u32 = 0x30;
const PLAYER_PATH_DATA: u32 = 0x34;
const PLAYER_BRANCH_BASE: u32 = 0x34;
const PLAYER_BRANCH_TAB: u32 = 0x4c;
const PLAYER_VOICES: u32 = 0x58;
const PLAYER_EVENTS: u32 = 0xdc;
const PLAYER_CONTEXT: u32 = 0x18;

/// The voices are `PathTrack`s: the gain is `volume`, the ramp's start tick `level_tick`, its
/// start, middle and target bytes `level`, the node volume `scale`. The offsets the fixtures
/// write:
#[cfg(test)]
const VOICE_GAIN: u32 = 0x4;
#[cfg(test)]
const VOICE_START_TICK: u32 = 0x8;
#[cfg(test)]
const VOICE_START: u32 = 0xc;
#[cfg(test)]
const VOICE_TARGET: u32 = 0xe;
#[cfg(test)]
const VOICE_NODE_VOL: u32 = 0x34;
#[cfg(test)]
const VOICE_NODE: u32 = 0x36;
#[cfg(test)]
const VOICE_HANDLE: u32 = 0x54;

const BRANCH_COUNT: u32 = 0x0d;
const MINUS_ONE_F32: FpuF32 = FpuF32(0xbf80_0000);
const TWENTY_FIVE_F32: FpuF32 = FpuF32(0x41c8_0000);
const HALF_DOUBLE_BITS: u64 = 0x3fe0_0000_0000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and
/// return its whole 64-bit `v0`.
fn gcall_full(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    assert!(
        a.len() <= 8,
        "gcall_full accepts at most eight register arguments"
    );
    for i in 0..4 {
        c.g[A0 + i][0] = a.get(i).copied().unwrap_or(0);
    }
    for (i, v) in a.iter().copied().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The common player-scan prelude: ready/selected checks and the `PATHI_selectPlayer(-1)` probe.
/// Returns false when the caller should return immediately.
fn path_ready(c: &mut Cpu) -> R<bool> {
    if c.lbu(PATH_INITIALIZED) == 0 {
        return Ok(false);
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(false);
    }
    Ok(gcall(c, PATH_SELECT_PLAYER, [u32::MAX])? != 0)
}

/// Does the player's class/group mask hit the whole 64-bit `mask` in both nibbles?
fn player_mask_hits(c: &mut Cpu, base: u32, mask: u64) -> bool {
    let id = c.lw(base.wrapping_add(PLAYER_PATH_ID));
    ((id & 0xffff_ffff_f000_0000u64) & mask) != 0 && ((id & 0x0f00_0000u64) & mask) != 0
}

// --- PATH_StopAllTracks (0x003d1470). ----------------------------------------------------------

/// `void PATH_StopAllTracks(unsigned int mask)` (0x003d1470): stop and invalidate (`+0x36 = -1`)
/// every voice of each loaded player whose path id matches `mask` in both nibbles.
pub fn path_stop_all_tracks(c: &mut Cpu, mask: u64) -> R<()> {
    if !path_ready(c)? {
        return Ok(());
    }
    for i in 0..4u32 {
        let base = PATH_PLAYERS.wrapping_add(i.wrapping_mul(PATH_PLAYER_SIZE));
        if c.lw(base.wrapping_add(PLAYER_PATH_DATA)) == 0 {
            continue;
        }
        if !player_mask_hits(c, base, mask) {
            continue;
        }
        if gcall(c, PATH_SELECT_PLAYER, [i])? == 0 {
            continue;
        }
        for j in 0..24u32 {
            let selected = rd32(c, PATH_SELECTED_PLAYER);
            let voice = rd32(
                c,
                selected
                    .wrapping_add(PLAYER_VOICES)
                    .wrapping_add(j.wrapping_mul(4)),
            );
            if voice != 0 {
                let handle = read_track(c, voice, |t| t.handle);
                gcall(c, PATH_PLAT_STOP_TRACK_SOUND, [handle])?;
                with_track(c, voice, |t| t.node = -1);
            }
            if j + 1 < 24 && event_due(c) {
                deliver_event_here(c, 0x003d_1548);
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_14e8);
        }
    }
    wr32(c, PATH_SELECTED_PLAYER, 0);
    wr32(c, PATH_SELECTED_ID, 0);
    Ok(())
}

// --- PATH_FatalExit (0x003d1608). --------------------------------------------------------------

/// `void PATH_FatalExit(const char* fmt, ...)` (0x003d1608): mark the selected path id busy (-1),
/// call `exit(0)`, and (if it ever returns) tail-call the compiled-out `PATH_DebugPrintf` with the
/// same live argument registers.
pub fn path_fatal_exit(
    c: &mut Cpu,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<()> {
    wr32(c, PATH_SELECTED_ID, u32::MAX);
    gcall_full(c, EXIT, &[0, a1, a2, a3, t0, t1, t2, t3])?;
    gcall_full(c, PATH_DEBUG_PRINTF, &[0, a1, a2, a3, t0, t1, t2, t3])?;
    Ok(())
}

// --- PATH_FlushEvents (0x003d1940). ------------------------------------------------------------

/// `void PATH_FlushEvents(int mask)` (0x003d1940): for each loaded player matching `mask`, remove
/// every pending event of the selected player (mode 2) and forget the selection.
pub fn path_flush_events(c: &mut Cpu, mask: u64) -> R<()> {
    if !path_ready(c)? {
        return Ok(());
    }
    for i in 0..4u32 {
        let base = PATH_PLAYERS.wrapping_add(i.wrapping_mul(PATH_PLAYER_SIZE));
        if c.lw(base.wrapping_add(PLAYER_PATH_DATA)) == 0 {
            continue;
        }
        if !player_mask_hits(c, base, mask) {
            continue;
        }
        if gcall(c, PATH_SELECT_PLAYER, [i & 0xff])? == 0 {
            continue;
        }
        for j in 0..16u32 {
            let selected = rd32(c, PATH_SELECTED_PLAYER);
            let event = rd32(
                c,
                selected
                    .wrapping_add(PLAYER_EVENTS)
                    .wrapping_add(j.wrapping_mul(4)),
            );
            if event != 0 {
                gcall(c, PATH_REMOVE_EVENT, [j, 2])?;
            }
            if j + 1 < 16 && event_due(c) {
                deliver_event_here(c, 0x003d_1a10);
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_19c0);
        }
    }
    wr32(c, PATH_SELECTED_PLAYER, 0);
    wr32(c, PATH_SELECTED_ID, 0);
    Ok(())
}

// --- PATH_GetMaxBranchRatio (0x003d2c20). ------------------------------------------------------

/// `int PATH_GetMaxBranchRatio(unsigned int pathId, int scale)` (0x003d2c20): -18 if the path
/// system is busy/not ready; finds the map of pathId's top byte, scans the branch given by the
/// lowest set bit of pathId for `(seg[2] - seg[0]) << 7 / seg[1]` (PS2 float ops), tracks the
/// maximum, and returns `dptoul(dpadd(fptodp(ratio * scale), 0.5))` (using the last ratio).
pub fn path_get_max_branch_ratio(c: &mut Cpu, path_id: u64, scale: u64) -> R<u32> {
    if c.lbu(PATH_INITIALIZED) == 0 {
        return Ok(0xffff_ffee);
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(0xffff_ffee);
    }
    if gcall(c, PATH_SELECT_PLAYER, [u32::MAX])? == 0 {
        return Ok(0xffff_ffee);
    }
    let mask_arg = path_id & 0xffff_ffff_ff00_0000u64;
    let map = gcall_full(c, PATH_FIND_MAP, &[mask_arg])?;
    if map == 0 {
        return Ok(0);
    }

    // Lowest set bit of pathId among bits 0..23 (do-while: bit 0 is tested first).
    let mut i: u32 = 0;
    let mut at_head = false;
    loop {
        if at_head && i >= 24 {
            break;
        }
        if ((path_id >> (i & 63)) & 1) != 0 {
            break;
        }
        i += 1;
        if event_due(c) {
            deliver_event_here(c, 0x003d_2ca8);
        }
        at_head = true;
    }

    let selected = rd32(c, PATH_SELECTED_PLAYER);
    let base = rd32(c, selected.wrapping_add(PLAYER_BRANCH_BASE));
    let count = c.lbu(base.wrapping_add(BRANCH_COUNT));
    if count < i as u64 {
        return Ok(0);
    }
    let tab = rd32(c, selected.wrapping_add(PLAYER_BRANCH_TAB));
    let f1 = FpuF32::from_i32(scale as u32 as i32);
    let idx_at = (i.wrapping_shl(2)).wrapping_add(tab);
    let tab_i = c.lw(idx_at);
    let tab_i1 = c.lw(idx_at.wrapping_add(4));
    let start = base.wrapping_add((tab_i as u32).wrapping_shl(2));
    let end = base
        .wrapping_add((tab_i1 as u32).wrapping_shl(2))
        .wrapping_sub(8);
    let mut a0 = sx(start);
    let a1 = sx(end);
    let mut ratio = FpuF32::ZERO;
    let mut max = FpuF32::ZERO;

    if a0 < a1 {
        let mut seg2 = c.lw((a0 as u32).wrapping_add(8));
        loop {
            let seg0 = c.lw(a0 as u32);
            let diff = (seg2 as u32).wrapping_sub(seg0 as u32);
            let shifted = sx(diff.wrapping_shl(7));
            let numerator = if (shifted as i64) < 0 {
                let f = FpuF32::from_i32(((shifted as u32) >> 1) as i32);
                f + f
            } else {
                FpuF32::from_i32(shifted as u32 as i32)
            };
            let seg1 = c.lw((a0 as u32).wrapping_add(4));
            let denominator = if (seg1 as i64) < 0 {
                let u = ((seg1 as u32) >> 1) | ((seg1 as u32) & 1);
                let f = FpuF32::from_i32(u as i32);
                f + f
            } else {
                FpuF32::from_i32(seg1 as u32 as i32)
            };
            ratio = numerator.div(denominator);
            if max.lt(ratio) {
                max = ratio;
            }
            a0 = sx((a0 as u32).wrapping_add(8));
            if a0 < a1 {
                seg2 = c.lw((a0 as u32).wrapping_add(8));
                if event_due(c) {
                    deliver_event_here(c, 0x003d_2d28);
                }
            } else {
                break;
            }
        }
    }

    // 0x3d2dac: mul.s f12, f20, f1; fptodp; dpadd(..., 0.5); dptoul; clear selection.
    let product = ratio * f1;
    c.f[12] = product.0;
    let to_dp = gcall_full(c, FPTODP, &[])?;
    let summed = gcall_full(c, DPADD, &[to_dp, HALF_DOUBLE_BITS])?;
    let rounded = gcall_full(c, DTOUL, &[summed])?;
    wr32(c, PATH_SELECTED_ID, 0);
    wr32(c, PATH_SELECTED_PLAYER, 0);
    Ok(rounded as u32)
}

// --- PATH_FadeVolume / PATH_FadeAuxSend (0x003d5698 / 0x003d5800). -----------------------------

/// `void PATH_FadeVolume(unsigned int mask, int targetVol, int fadeMs)` (0x003d5698): start the
/// volume fade on every voice of matching players whose bit is set in `mask`.
pub fn path_fade_volume(c: &mut Cpu, mask: u64, target_vol: u64, fade_ms: u64) -> R<()> {
    if !path_ready(c)? {
        return Ok(());
    }
    for i in 0..4u32 {
        let base = PATH_PLAYERS.wrapping_add(i.wrapping_mul(PATH_PLAYER_SIZE));
        if c.lw(base.wrapping_add(PLAYER_PATH_DATA)) == 0 {
            continue;
        }
        if !player_mask_hits(c, base, mask) {
            continue;
        }
        if gcall(c, PATH_SELECT_PLAYER, [i])? == 0 {
            continue;
        }
        for j in 0..24u32 {
            let selected = rd32(c, PATH_SELECTED_PLAYER);
            let voice = c.lw(selected
                .wrapping_add(PLAYER_VOICES)
                .wrapping_add(j.wrapping_mul(4)));
            if voice != 0 && (((mask as u32) >> (j & 31)) & 1) != 0 {
                let context = c.lw(selected.wrapping_add(PLAYER_CONTEXT));
                gcall_full(
                    c,
                    PATH_TRACK_FADE_VOLUME,
                    &[voice, target_vol, fade_ms, context],
                )?;
            }
            if j + 1 < 24 && event_due(c) {
                deliver_event_here(c, 0x003d_5770);
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_5718);
        }
    }
    wr32(c, PATH_SELECTED_PLAYER, 0);
    wr32(c, PATH_SELECTED_ID, 0);
    Ok(())
}

/// `void PATH_FadeAuxSend(unsigned int mask, int sendTarget, int b)` (0x003d5800): set the
/// effect-send fade target on every voice of matching players whose bit is set in `mask`.
pub fn path_fade_aux_send(c: &mut Cpu, mask: u64, send_target: u64, b: u64) -> R<()> {
    if !path_ready(c)? {
        return Ok(());
    }
    for i in 0..4u32 {
        let base = PATH_PLAYERS.wrapping_add(i.wrapping_mul(PATH_PLAYER_SIZE));
        if c.lw(base.wrapping_add(PLAYER_PATH_DATA)) == 0 {
            continue;
        }
        if !player_mask_hits(c, base, mask) {
            continue;
        }
        if gcall(c, PATH_SELECT_PLAYER, [i])? == 0 {
            continue;
        }
        for j in 0..24u32 {
            let selected = rd32(c, PATH_SELECTED_PLAYER);
            let voice = c.lw(selected
                .wrapping_add(PLAYER_VOICES)
                .wrapping_add(j.wrapping_mul(4)));
            if voice != 0 && (((mask as u32) >> (j & 31)) & 1) != 0 {
                let context = c.lw(selected.wrapping_add(PLAYER_CONTEXT));
                gcall_full(
                    c,
                    PATH_TRACK_SET_AUX_SEND_FADE,
                    &[voice, send_target, b, context],
                )?;
            }
            if j + 1 < 24 && event_due(c) {
                deliver_event_here(c, 0x003d_58d8);
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_5880);
        }
    }
    wr32(c, PATH_SELECTED_PLAYER, 0);
    wr32(c, PATH_SELECTED_ID, 0);
    Ok(())
}

// --- PATH_UpdateFadeStops (0x003d5968). --------------------------------------------------------

/// `void PATH_UpdateFadeStops(unsigned int mask)` (0x003d5968): settle the fades of the selected
/// player's voices; a reached fade applies the node volume, or stops the voice when the target is
/// zero, and clears the target byte.
pub fn path_update_fade_stops(c: &mut Cpu, mask: u32) -> R<()> {
    for i in 0..24u32 {
        let selected = rd32(c, PATH_SELECTED_PLAYER);
        let voice = rd32(
            c,
            selected
                .wrapping_add(PLAYER_VOICES)
                .wrapping_add(i.wrapping_mul(4)),
        );
        if voice != 0 && (((mask >> (i & 31)) & 1) != 0) {
            let node = read_track(c, voice, |t| t.node as i64);
            if node >= 0 {
                let (node_byte, gain, fade_target) = read_track(c, voice, |t| {
                    (
                        t.scale as i32,
                        t.volume as i8 as i32,
                        t.level[2] as i8 as i32,
                    )
                });
                let node_vol = node_byte.wrapping_mul(gain) / 100;
                if fade_target >= 0 {
                    let scaled = fade_target.wrapping_mul(gain) / 100;
                    let handle = sx(read_track(c, voice, |t| t.handle));
                    let volume = gcall_full(c, PATH_PLAT_GET_TRACK_VOLUME, &[handle, 0x64])?;
                    if sx(scaled as u32) == volume {
                        if read_track(c, voice, |t| t.level[2]) != 0 {
                            if node_vol >= 0 {
                                let h = read_track(c, voice, |t| t.handle);
                                gcall(c, PATH_PLAT_SET_VOLUME, [h, node_vol as u32])?;
                            }
                            with_track(c, voice, |t| t.level[2] = 0xff);
                        } else {
                            let h = read_track(c, voice, |t| t.handle);
                            gcall(c, PATH_PLAT_STOP_TRACK_SOUND, [h])?;
                            with_track(c, voice, |t| {
                                t.node = -1;
                                t.level[2] = 0xff;
                            });
                        }
                    }
                } else {
                    if node_vol >= 0 {
                        let h = read_track(c, voice, |t| t.handle);
                        gcall(c, PATH_PLAT_SET_VOLUME, [h, node_vol as u32])?;
                    }
                    with_track(c, voice, |t| t.level[2] = 0xff);
                }
            }
        }
        if i + 1 < 24 && event_due(c) {
            deliver_event_here(c, 0x003d_59a8);
        }
    }
    Ok(())
}

// --- PATH_TrackUpdateVolumeFade (0x003d5a98). --------------------------------------------------

/// `void PATH_TrackUpdateVolumeFade(PathVoice* voice, ...)` (0x003d5a98): step the voice's volume
/// fade; once the ramp has run out apply the node volume and clear the ramp fields, otherwise
/// evaluate the player's curve (mode 1 linear, 2 square, 3 hyperbolic) with PS2 float ops and set
/// the scaled volume when the curve is in 0..1.
pub fn path_track_update_volume_fade(c: &mut Cpu, voice: u32) -> R<()> {
    let (target, start) = read_track(c, voice, |t| {
        (t.level[2] as i8 as i32, t.level[0] as i8 as i32)
    });
    let diff = FpuF32::from_i32(target) - FpuF32::from_i32(start);
    let neg = !diff.lt(FpuF32::ZERO);
    let selected = rd32(c, PATH_SELECTED_PLAYER);
    let mode_word = c.lw(selected.wrapping_add(PLAYER_RAMP_MODE));
    let dur = c.lhu(selected.wrapping_add(PLAYER_RAMP_DUR));

    let tick = c.lw(PATH_TICK) as u32;
    let start_tick = read_track(c, voice, |t| t.level_tick);
    let ticks = tick.wrapping_sub(start_tick);
    let elapsed_ticks = if (ticks as i32) < 0 {
        let u = (ticks >> 1) | (ticks & 1);
        let f = FpuF32::from_i32(u as i32);
        f + f
    } else {
        FpuF32::from_i32(ticks as i32)
    };
    let dur_f = FpuF32::from_i32(dur as i32);
    let elapsed = elapsed_ticks.div(dur_f);

    if FpuF32::ONE.le(elapsed) {
        let (handle, node_vol) = read_track(c, voice, |t| (t.handle, t.scale as i32 as u32));
        gcall(c, PATH_PLAT_SET_VOLUME, [handle, node_vol])?;
        with_track(c, voice, |t| {
            t.scale = -1;
            t.level = [0xff; 3];
            t.level_tick = 0;
        });
        return Ok(());
    }

    let elapsed = if neg { FpuF32::ONE - elapsed } else { elapsed };
    let mode = mode_word & 0x7f;
    let curve = match mode {
        1 => FpuF32::ONE - elapsed,
        2 => {
            let square = elapsed * elapsed;
            FpuF32::ONE - square
        }
        3 => FpuF32::ONE.div(elapsed).div(TWENTY_FIVE_F32),
        _ => MINUS_ONE_F32,
    };

    let (target_now, start_now) = read_track(c, voice, |t| {
        (t.level[2] as i8 as i32, t.level[0] as i8 as i32)
    });
    let low = if target_now < start_now {
        target_now
    } else {
        start_now
    };
    let low_f = FpuF32::from_i32(low);
    let abs_diff = if diff.lt(FpuF32::ZERO) { -diff } else { diff };

    if FpuF32::ZERO.le(curve) && curve.le(FpuF32::ONE) {
        let product = abs_diff * curve;
        let sum = low_f + product;
        let value = sum.to_i32();
        let handle = read_track(c, voice, |t| t.handle);
        gcall(c, PATH_PLAT_SET_VOLUME, [handle, value as u32])?;
    }
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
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

fn a_path_stop_all_tracks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_stop_all_tracks(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_path_fatal_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_fatal_exit(
        c,
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_void(c, ra, r);
}

fn a_path_flush_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_flush_events(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_path_get_max_branch_ratio(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_get_max_branch_ratio(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_path_fade_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_fade_volume(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_path_fade_aux_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_fade_aux_send(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_path_update_fade_stops(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_update_fade_stops(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_path_track_update_volume_fade(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_update_volume_fade(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_1470, a_path_stop_all_tracks, "PATH_StopAllTracks"),
    (0x003d_1608, a_path_fatal_exit, "PATH_FatalExit"),
    (0x003d_1940, a_path_flush_events, "PATH_FlushEvents"),
    (
        0x003d_2c20,
        a_path_get_max_branch_ratio,
        "PATH_GetMaxBranchRatio",
    ),
    (0x003d_5698, a_path_fade_volume, "PATH_FadeVolume"),
    (0x003d_5800, a_path_fade_aux_send, "PATH_FadeAuxSend"),
    (
        0x003d_5968,
        a_path_update_fade_stops,
        "PATH_UpdateFadeStops",
    ),
    (
        0x003d_5a98,
        a_path_track_update_volume_fade,
        "PATH_TrackUpdateVolumeFade",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x22a0;
    const MAGIC: u32 = 0x5e20_001b;
    const CFG: u32 = DATA + 0x10000;
    const RESULT: u32 = CFG + 0x300;

    const CFG_SALT: u32 = 0x04;
    const CFG_FIRST: u32 = 0x08;
    const CFG_SELECT: u32 = 0x10; // 4 player answers
    const CFG_FIND: u32 = 0x20;
    const CFG_GETVOL: u32 = 0x40; // 24 answers, by handle 0x100..0x118

    const LIST: u32 = DATA + 0x18000;
    const PLAYER_SIZE: u32 = 0x928;
    const VOICES: u32 = DATA + 0x20000;
    const VOICE_STRIDE: u32 = 0x80;
    const EVENTS: u32 = DATA + 0x22000;
    const BRANCH_BASE: u32 = DATA + 0x24000;
    const BRANCH_TAB: u32 = DATA + 0x26000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_select s14 OVERRIDE_003D5450 f_003d5450__generated |c| {
            let a = c.g[A0][0];
            let v = if a == u64::MAX {
                c.bus.read32(CFG + CFG_FIRST)
            } else {
                c.bus.read32(CFG + CFG_SELECT + 4 * ((a as u32) & 3))
            };
            answer(c, v)
        };
        fake_stop_track_sound s08 OVERRIDE_002AF838 f_002af838__generated |c| answer(c, 0);
        fake_get_track_volume s08 OVERRIDE_002AF428 f_002af428__generated |c| {
            let h = c.g[A0][0] as u32;
            let v = if (0x100..0x118).contains(&h) {
                c.bus.read32(CFG + CFG_GETVOL + 4 * (h - 0x100))
            } else {
                0
            };
            answer(c, v)
        };
        fake_set_volume s08 OVERRIDE_002AF6C0 f_002af6c0__generated |c| answer(c, 0);
        fake_remove_event s14 OVERRIDE_003D1BA8 f_003d1ba8__generated |c| answer(c, 0);
        fake_track_fade_volume s14 OVERRIDE_003D6318 f_003d6318__generated |c| answer(c, 0);
        fake_track_aux_send s14 OVERRIDE_003D6360 f_003d6360__generated |c| answer(c, 0);
        fake_exit s15 OVERRIDE_00411310 f_00411310__generated |c| answer(c, 0);
        fake_debug_printf s14 OVERRIDE_003D1658 f_003d1658__generated |c| answer(c, 0);
        fake_find_map s14 OVERRIDE_003D4BB0 f_003d4bb0__generated |c| {
            let v = c.bus.read32(CFG + CFG_FIND);
            answer(c, v)
        };
        fake_fptodp s15 OVERRIDE_00413AF8 f_00413af8__generated |c| {
            let f = c.f[12] as u64;
            let salt = c.bus.read32(CFG + CFG_SALT) as u64;
            let v = fakes::mix(f ^ salt.rotate_left(17));
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        };
        fake_dpadd s15 OVERRIDE_00411F18 f_00411f18__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let salt = c.bus.read32(CFG + CFG_SALT) as u64;
            let v = fakes::mix(a0 ^ a1.rotate_left(29) ^ salt);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        };
        fake_dptoul s15 OVERRIDE_004126A0 f_004126a0__generated |c| {
            let a0 = c.g[A0][0];
            let salt = c.bus.read32(CFG + CFG_SALT) as u64;
            let v = fakes::mix(a0 ^ salt.rotate_left(7)) as u32;
            answer(c, v)
        };
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn start(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, salt ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        c.bus.write32(CFG + CFG_SALT, r.next_u32());
        r
    }

    /// Seed the four PATH player records with random loaded ids and select answers. `mode`
    /// selects the id pattern distribution; both call returns and the 64-bit mask nibble tests
    /// are included.
    fn setup_players(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for i in 0..4u32 {
            let base = PATH_PLAYERS.wrapping_add(i.wrapping_mul(PLAYER_SIZE));
            let data = if (seed + i) % 5 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            put32(c, base.wrapping_add(PLAYER_PATH_DATA), data);
            let id = match (seed + i) % 6 {
                0 => 0,
                1 => 0x1000_0000 | (r.next_u32() & 0x00ff_ffff),
                2 => 0x7000_0000,
                3 => 0x8000_0000 | (r.next_u32() & 0x0fff_ffff),
                _ => {
                    (0x1000_0000u32.wrapping_mul(1 + (r.next_u32() % 15)))
                        | (1 << 24)
                        | (r.next_u32() & 0x00ff_ffff)
                }
            };
            put32(c, base.wrapping_add(PLAYER_PATH_ID), id);
            let ans = if r.next_u32() % 4 == 0 {
                0
            } else {
                1 + (r.next_u32() % 4)
            };
            put32(c, CFG + CFG_SELECT + 4 * i, ans);
        }
    }

    /// A 64-bit mask aimed at the seeded player ids, with random high words on some seeds so the
    /// wide register comparisons are exercised.
    fn setup_mask(c: &mut Cpu, r: &mut Rng, seed: u32) -> u64 {
        match seed % 5 {
            0 => u64::MAX,
            1 => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            _ => {
                let mut m = 0u64;
                for i in 0..4u32 {
                    let id = c.bus.read32(
                        PATH_PLAYERS
                            .wrapping_add(i * PLAYER_SIZE)
                            .wrapping_add(PLAYER_PATH_ID),
                    );
                    m |= (sx(id) & 0xffff_ffff_f000_0000u64) | (id as u64 & 0x0f00_0000);
                }
                if m == 0 {
                    m = u64::MAX;
                }
                m | ((r.next_u32() as u64 & 3) << 32)
            }
        }
    }

    fn setup_list_with_voices(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, LIST, 0x120 / 4);
        for j in 0..24u32 {
            let voice = if r.next_u32() % 3 == 0 {
                0
            } else {
                VOICES + VOICE_STRIDE * j
            };
            put32(
                c,
                LIST.wrapping_add(PLAYER_VOICES).wrapping_add(4 * j),
                voice,
            );
        }
        fill(c, r, VOICES, 24 * VOICE_STRIDE / 4);
        for j in 0..24u32 {
            let voice = VOICES + VOICE_STRIDE * j;
            put32(c, voice.wrapping_add(VOICE_HANDLE), 0x100 + j);
            let node: u16 = if (seed + j) % 5 == 0 {
                0x8000 | (r.next_u32() as u16 & 0x7fff)
            } else {
                r.next_u32() as u16 & 0x7fff
            };
            put16(c, voice.wrapping_add(VOICE_NODE), node);
        }
    }

    // --- PATH_StopAllTracks. -------------------------------------------------------------------

    // Branches: initialized byte clear, selected id busy, select(-1) zero; player data zero,
    // 64-bit class/group mask miss in each nibble, select(i) zero; 24 voice slots null and live
    // (stop call and node short set to -1); both loop back edges on the seeded path.
    #[test]
    fn path_stop_all_tracks_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003d1470__generated,
            a_path_stop_all_tracks,
            300,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0001, 0x003d_1470);
                put8(
                    c,
                    PATH_INITIALIZED,
                    if seed % 11 == 0 {
                        0
                    } else {
                        1 + (r.next_u32() % 255) as u8
                    },
                );
                put32(
                    c,
                    PATH_SELECTED_ID,
                    if seed % 13 == 0 { r.next_u32() | 1 } else { 0 },
                );
                put32(
                    c,
                    CFG + CFG_FIRST,
                    if seed % 7 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 3
                    },
                );
                put32(c, PATH_SELECTED_PLAYER, LIST);
                setup_list_with_voices(c, &mut r, seed);
                fill(c, &mut r, EVENTS, 0x100 / 4);
                setup_players(c, &mut r, seed);
                let mask = setup_mask(c, &mut r, seed);
                c.g[A0][0] = mask;
            },
        );
    }

    // --- PATH_FatalExit. -----------------------------------------------------------------------

    // Branches: straight-line entry: selected id set to -1, exit(0) called with the incoming
    // variadic register lanes, then the live path through PATH_DebugPrintf.
    #[test]
    fn path_fatal_exit_boundary() {
        fakes::boundary(
            |c| fakes::run_past_last_call(c, ssx3_ee::s14::f_003d1608__generated),
            a_path_fatal_exit,
            100,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0002, 0x003d_1608);
                put32(c, PATH_SELECTED_ID, r.next_u32() | 1);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                for reg in [A1, A2, A3, T0, T1, T2, T3] {
                    c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                }
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
                c.f[14] = r.next_u32();
                c.f[16] = r.next_u32();
                c.f[18] = r.next_u32();
            },
        );
    }

    // --- PATH_FlushEvents. ---------------------------------------------------------------------

    // Branches: the same three early exits and player nibble tests; select(i) zero/nonzero; 16
    // event slots null/non-null (PATH_RemoveEvent slot, mode 2); final selected id/player clear.
    #[test]
    fn path_flush_events_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003d1940__generated,
            a_path_flush_events,
            300,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0003, 0x003d_1940);
                put8(
                    c,
                    PATH_INITIALIZED,
                    if seed % 11 == 0 {
                        0
                    } else {
                        1 + (r.next_u32() % 255) as u8
                    },
                );
                put32(
                    c,
                    PATH_SELECTED_ID,
                    if seed % 13 == 0 { r.next_u32() | 1 } else { 0 },
                );
                put32(
                    c,
                    CFG + CFG_FIRST,
                    if seed % 7 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 3
                    },
                );
                put32(c, PATH_SELECTED_PLAYER, LIST);
                fill(c, &mut r, LIST, 0x120 / 4);
                fill(c, &mut r, EVENTS, 0x100 / 4);
                for j in 0..16u32 {
                    let ev = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        EVENTS + 0x10 * j
                    };
                    put32(c, LIST.wrapping_add(PLAYER_EVENTS).wrapping_add(4 * j), ev);
                }
                setup_players(c, &mut r, seed);
                let mask = setup_mask(c, &mut r, seed);
                c.g[A0][0] = mask;
            },
        );
    }

    // --- PATH_GetMaxBranchRatio. ----------------------------------------------------------------

    wrapped!(old_max_branch_ratio, ssx3_ee::s14::f_003d2c20__generated);
    wrapped!(new_max_branch_ratio, a_path_get_max_branch_ratio);

    fn setup_max_branch(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x51a0_0004, 0x003d_2c20);
        put8(
            c,
            PATH_INITIALIZED,
            if seed % 11 == 0 {
                0
            } else {
                1 + (r.next_u32() % 255) as u8
            },
        );
        put32(
            c,
            PATH_SELECTED_ID,
            if seed % 13 == 0 { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            CFG + CFG_FIRST,
            if seed % 7 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            },
        );
        put32(
            c,
            CFG + CFG_FIND,
            if seed % 5 == 0 {
                0
            } else {
                1 + r.next_u32() % 4
            },
        );
        put32(c, PATH_SELECTED_PLAYER, LIST);
        fill(c, &mut r, LIST, 0x120 / 4);
        put32(c, LIST.wrapping_add(PLAYER_BRANCH_BASE), BRANCH_BASE);
        put32(c, LIST.wrapping_add(PLAYER_BRANCH_TAB), BRANCH_TAB);
        fill(c, &mut r, BRANCH_BASE, 0x600 / 4);
        fill(c, &mut r, BRANCH_TAB, 0x100 / 4);
        // Build a monotone tab array with the chosen spans (value k covers
        // [tab[k], tab[k+1]) words); spans 0/2 make empty intervals, 3/6/8 give 1..4 segments.
        let mut cursor = 0x20u32;
        for k in 0..32u32 {
            put32(c, BRANCH_TAB.wrapping_add(4 * k), cursor);
            let span = match (seed + k) % 5 {
                0 => 0,
                1 => 2,
                2 => 3,
                3 => 6,
                _ => 8,
            };
            cursor = cursor.wrapping_add(span);
        }
        put32(c, BRANCH_TAB.wrapping_add(4 * 32), cursor);
        // Branch index i from the trailing-one position chosen in the low 24 bits (or none).
        let low: u32 = match seed % 9 {
            0 => 0,
            1 => 1u32 << 23,
            k => 1u32 << ((seed + k) % 24),
        };
        let i = if low == 0 { 24 } else { low.trailing_zeros() };
        let count = if (seed + 1) % 6 == 0 {
            i.saturating_sub(1) as u8
        } else {
            (i + (r.next_u32() % 12)) as u8
        };
        put8(c, BRANCH_BASE.wrapping_add(BRANCH_COUNT), count);
        let upper = match seed % 4 {
            0 => 0u32,
            1 => 0x11u32,
            2 => 0x7fu32,
            _ => 0xffu32,
        };
        let high = if seed % 3 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        };
        let path_id = ((upper as u64) << 24) | low as u64 | high;
        let scale = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A0][0] = path_id;
        c.g[A1][0] = scale;
    }

    // Branches: not ready/busy/select fail (-18); find-map zero (0); bit-scan exits at bit 0,
    // mid position and none (24); count < branch index (0); empty branch interval and 1..4
    // segments; signed numerator/denominator conversions (negative float split paths), PS2
    // division, max update, soft-float fptodp/dpadd/dptoul and final selection clear.
    #[test]
    fn path_get_max_branch_ratio_boundary() {
        fakes::boundary(
            old_max_branch_ratio,
            new_max_branch_ratio,
            400,
            &|c, seed| setup_max_branch(c, seed),
        );
    }

    // --- PATH_FadeVolume. ----------------------------------------------------------------------

    // Branches: all early exits and player mask tests; 24 voices null/live with mask bit clear or
    // set (call with full 64-bit targetVol/fadeMs and the player's +0x18 context); clear at end.
    #[test]
    fn path_fade_volume_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003d5698__generated,
            a_path_fade_volume,
            300,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0005, 0x003d_5698);
                put8(
                    c,
                    PATH_INITIALIZED,
                    if seed % 11 == 0 {
                        0
                    } else {
                        1 + (r.next_u32() % 255) as u8
                    },
                );
                put32(
                    c,
                    PATH_SELECTED_ID,
                    if seed % 13 == 0 { r.next_u32() | 1 } else { 0 },
                );
                put32(
                    c,
                    CFG + CFG_FIRST,
                    if seed % 7 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 3
                    },
                );
                put32(c, PATH_SELECTED_PLAYER, LIST);
                setup_list_with_voices(c, &mut r, seed);
                put32(
                    c,
                    LIST.wrapping_add(PLAYER_CONTEXT),
                    r.next_u32() | (if seed % 2 == 0 { 0x8000_0000 } else { 0 }),
                );
                setup_players(c, &mut r, seed);
                let mut mask = setup_mask(c, &mut r, seed);
                mask = (mask & 0xffff_ffff_0000_0000) | ((r.next_u32() | 0x5555_5555) as u64);
                c.g[A0][0] = mask;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- PATH_FadeAuxSend. ---------------------------------------------------------------------

    // Same branch set as PATH_FadeVolume, calling PATH_TrackSetAuxSendFade instead.
    #[test]
    fn path_fade_aux_send_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003d5800__generated,
            a_path_fade_aux_send,
            300,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0006, 0x003d_5800);
                put8(
                    c,
                    PATH_INITIALIZED,
                    if seed % 11 == 0 {
                        0
                    } else {
                        1 + (r.next_u32() % 255) as u8
                    },
                );
                put32(
                    c,
                    PATH_SELECTED_ID,
                    if seed % 13 == 0 { r.next_u32() | 1 } else { 0 },
                );
                put32(
                    c,
                    CFG + CFG_FIRST,
                    if seed % 7 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 3
                    },
                );
                put32(c, PATH_SELECTED_PLAYER, LIST);
                setup_list_with_voices(c, &mut r, seed);
                put32(
                    c,
                    LIST.wrapping_add(PLAYER_CONTEXT),
                    r.next_u32() | (if seed % 2 == 0 { 0x8000_0000 } else { 0 }),
                );
                setup_players(c, &mut r, seed);
                let mut mask = setup_mask(c, &mut r, seed);
                mask = (mask & 0xffff_ffff_0000_0000) | ((r.next_u32() | 0xaaaa_aaaa) as u64);
                c.g[A0][0] = mask;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- PATH_UpdateFadeStops. -----------------------------------------------------------------

    // Branches: 24 slots null/live, mask bit clear/set, node id negative/zero/positive, fade
    // target negative/zero/positive, measured volume unequal/equal, node volume negative vs
    // non-negative: skip, stop (node -1), set node volume, or just clear the fade target.
    #[test]
    fn path_update_fade_stops_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003d5968__generated,
            a_path_update_fade_stops,
            300,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0007, 0x003d_5968);
                put32(c, PATH_SELECTED_PLAYER, LIST);
                setup_list_with_voices(c, &mut r, seed);
                fill(c, &mut r, VOICES, 24 * VOICE_STRIDE / 4);
                for j in 0..24u32 {
                    let voice = VOICES + VOICE_STRIDE * j;
                    put32(c, voice.wrapping_add(VOICE_HANDLE), 0x100 + j);
                    let gain = (r.next_u32() % 256) as u8;
                    let node_byte = (r.next_u32() % 256) as u8;
                    put8(c, voice.wrapping_add(VOICE_GAIN), gain);
                    put8(c, voice.wrapping_add(VOICE_NODE_VOL), node_byte);
                    let target: i8 = match r.next_u32() % 4 {
                        0 => -1,
                        1 => 0,
                        _ => (r.next_u32() % 127) as i8,
                    };
                    put8(c, voice.wrapping_add(VOICE_TARGET), target as u8);
                    let node: u16 = if r.next_u32() % 5 == 0 {
                        0x8000 | (r.next_u32() as u16 & 0x7fff)
                    } else {
                        r.next_u32() as u16 & 0x7fff
                    };
                    put16(c, voice.wrapping_add(VOICE_NODE), node);
                    let scaled = if target >= 0 {
                        (target as i32).wrapping_mul(gain as i8 as i32) / 100
                    } else {
                        0
                    };
                    let vol = if (seed + j) % 3 != 0 {
                        scaled as u32
                    } else {
                        (scaled as u32).wrapping_add(1 + r.next_u32() % 5)
                    };
                    put32(c, CFG + CFG_GETVOL + 4 * j, vol);
                }
                let mask = r.next_u32() | 0x0f0f_0f0f;
                c.g[A0][0] = (r.next_u32() as u64) << 32 | mask as u64;
            },
        );
    }

    // --- PATH_TrackUpdateVolumeFade. -----------------------------------------------------------

    // Branches: ramp already over (elapsed >= 1, including wrapped/negative tick delta and zero
    // duration) applies node volume and clears the ramp fields; running ramp with mirrored
    // (rising) and direct elapsed, modes 0/1/2/3/other, low level from start or target, curve in
    // and out of 0..1, and the PS2 float -> integer volume.
    #[test]
    fn path_track_update_volume_fade_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003d5a98__generated,
            a_path_track_update_volume_fade,
            300,
            &|c, seed| {
                let mut r = start(c, seed, 0x51a0_0008, 0x003d_5a98);
                fill(c, &mut r, LIST, 0x40 / 4);
                let dur_choices = [0u16, 1, 2, 10, 100, 1000, 0x8000, 0xffff];
                let dur = dur_choices[(seed as usize) % dur_choices.len()];
                put16(c, LIST.wrapping_add(PLAYER_RAMP_DUR), dur);
                let modes = [0u32, 1, 2, 3, 4, 0x7f, 0x80, 0xff];
                let mode = modes[(seed as usize / 3) % modes.len()];
                let mode_word = (r.next_u32() & !0x7fu32) | (mode & 0x7f);
                put32(c, LIST.wrapping_add(PLAYER_RAMP_MODE), mode_word);
                put32(c, PATH_SELECTED_PLAYER, LIST);

                let voice = VOICES;
                fill(c, &mut r, voice, VOICE_STRIDE / 4);
                put32(c, voice.wrapping_add(VOICE_HANDLE), 0x100);
                put8(
                    c,
                    voice.wrapping_add(VOICE_NODE_VOL),
                    (r.next_u32() % 256) as u8,
                );
                let start_byte = (r.next_u32() % 256) as u8;
                let target_byte = (r.next_u32() % 256) as u8;
                put8(c, voice.wrapping_add(VOICE_START), start_byte);
                put8(c, voice.wrapping_add(VOICE_TARGET), target_byte);

                let tick = 1000u32.wrapping_add(r.next_u32() % 100);
                let ticks: u32 = match seed % 5 {
                    0 => r.next_u32() % 3,
                    1 => dur as u32 / 2,
                    2 => dur as u32 + 1,
                    3 => 0xffff_fff0,
                    _ => r.next_u32(),
                };
                let start_tick = tick.wrapping_sub(ticks);
                put32(c, PATH_TICK, tick);
                put32(c, voice.wrapping_add(VOICE_START_TICK), start_tick);
                c.g[A0][0] = sx(voice);
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }
}

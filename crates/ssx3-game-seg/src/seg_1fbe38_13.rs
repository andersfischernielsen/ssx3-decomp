//! `seg_1fbe38_13` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-13`): the camera-shake script function, the screen-flash/lightning
//! script function, the avalanche factory, the trigger/start script function and the avalanche
//! spline-modifier script function, in list order.
//!
//! The view manager's player cameras are read through the typed helpers
//! (`ssx3_game_base::view_man::view_camera`), the world-script manager through
//! `wscript_state::read_wscript_man` (`being`, `inst`). The world-cache tag tables,
//! app/game/AI/rider chain, instance records, active nodes and their v-tables, the `gp`-relative
//! init flags, templates and type tables, `luno_gLunoNil` and the fixture-owned objects stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets below. Calls
//! into code that is still register-level stay `call_full`/`gcall` calls by address with whole
//! 64-bit argument lanes (the virtual queries and the shake/lightning/avalanche/move-node callees),
//! so the call logs match the generated bodies'. `MEM_copy` is still called with the old frame's
//! stack destination for the call log (and real guest side effect), but the typed body keeps the
//! parameter record in a Rust array, reads the template source directly and never reads
//! callee-written stack scratch back. The one-time default writes, the trailing template bytes
//! (left untouched) and the 12-byte `luno_gLunoNil` result copy stay in guest memory. An argument
//! index outside the record halts with a diagnostic instead of writing past the old stack buffer
//! (unreached by the fixtures and real script data).
//!
//! Floats: the parameter fill's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`);
//! the camera-shake distance is [`VuF32`] in the old VU0 order (`vaddw` -> `vmul` ->
//! `vadday`/`vmaddaz`/`vmaddw` -> `vsqrt`) and its `dist * scale` product uses [`FpuF32`]
//! (`mul.s`), with `f12 = 1.0f`; the avalanche node call's `f12`..`f15` are the raw record words.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, VU0/FPU register leftovers (no caller reads
//! them; the boundary oracle compares RAM and calls), and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due; the
//! camera-shake rider walks have no back edge at all).
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_camera;
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::read_wscript_man;

type R<T> = Result<T, Unwound>;

/// `GameModule.ai` of the game module at `game`.
fn game_ai(c: &mut Cpu, game: u32) -> u32 {
    c.read_object::<GameModule, _>(game, |g| g.ai)
}

/// `Ai.riders[being]`: the word at `ai + 0x28 + 4 * being`. An index the game does not produce
/// halts; -1/-2 and 6/7 land on the neighbouring typed fields as the raw address did.
fn ai_rider(c: &mut Cpu, ai: u32, being: u32) -> u32 {
    let word = c.read_object::<Ai, _>(ai, |a| match being as i32 {
        -2 => Some(a.podium_actors[0]),
        -1 => Some(a.podium_actors[1]),
        0..=5 => Some(a.riders[being as usize]),
        6 | 7 => Some(a.players[being as usize - 6]),
        _ => None,
    });
    word.unwrap_or_else(|| {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "AI rider index outside the rider table");
        0
    })
}

/// The word at `ai + 0x40 + 4 * index` (`Ai.players`, running on into `computers`, `actors` and
/// the mission rider as the raw address did). An index past those halts.
fn ai_player(c: &mut Cpu, ai: u32, index: u32) -> u32 {
    let word = c.read_object::<Ai, _>(ai, |a| match index {
        0..=1 => Some(a.players[index as usize]),
        2..=6 => Some(a.computers[index as usize - 2]),
        7..=11 => Some(a.actors[index as usize - 7]),
        12 => Some(a.mission_rider),
        _ => None,
    });
    word.unwrap_or_else(|| {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "AI player index outside the player table");
        0
    })
}

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const CAMERA_SHAKE_CAMERA: u32 = 0x0015_e360;
const DO_LIGHTNING_FLASH: u32 = 0x0039_0ec8;
const AVALANCHE_ADD_NODE: u32 = 0x002d_92d0;
const AVALANCHE_TRIGGER: u32 = 0x002d_97a8;
const MOVE_NODE_ADD_AVA_SPLINE: u32 = 0x0035_5a78;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp`-relative globals: app pointer (`gp - 0x848`), script manager, world-cache root, shake
/// type word and avalanche bad-cookie word.
const GP_APP: u32 = 0x0848;
const GP_MANAGER: u32 = 0x0ce8;
const GP_SHAKE_TYPE: u32 = 0x0ae8;
const GP_AVALANCHE_BAD_COOKIE: u32 = 0x09d4;

/// App / game / AI / view-manager chain.
const APP_GAME: u32 = 0x84;

/// Player record -> rider base (`+0x18`, the ground-motion part's virtual-base pointer: `vbase`);
/// rider `cBeing` subobject at `+0x6c0`; view index at `+0x870`; local flag at `+0x87c`.
const PLAYER_RIDER: u32 = 0x18;
const RIDER_BEING: u32 = 0x6c0;

/// `cGameViewMan::PlayerCamera[0]` (the code reads `PlayerCamera[viewIndex]` through
/// `view_camera`).
#[cfg(test)]
const VIEW_PLAYER_CAMERA: u32 = 0x04;

/// Instance record active node (`+0xc`), node v-table (`+0xc`), and virtual slots
/// (`{i16 delta; i16; u32 fn}`): `getPosition` +0x28, `getAIIndex` +0x38, `isHuman` +0x40,
/// `isMoveNode` +0x80, `getRootTransform` +0xc0.
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;
const VT_GET_POSITION: u32 = 0x28;
const VT_GET_AI_INDEX: u32 = 0x38;
const VT_IS_HUMAN: u32 = 0x40;
const VT_IS_MOVE_NODE: u32 = 0x80;
const VT_GET_ROOT_TRANSFORM: u32 = 0xc0;

/// `luno_gLunoNil` (12 bytes at `0x4d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

/// `eLunoVar_Float`: the type table value that requests int-to-float conversion.
const LUNO_TYPE_FLOAT: u32 = 2;

// WScriptFn_CameraShake (`0x3050f0`).
const CAMERA_INIT_FLAG: u32 = 0x274c;
const CAMERA_TEMPLATE: u32 = 0x004f_bd40;
const CAMERA_TYPES: u32 = 0x0044_6690;
const CAMERA_COPY_LEN: u32 = 0x14;
const CAMERA_WORDS: usize = 5;
const CAMERA_FILL_HEAD: u32 = 0x0030_51a8;

// WScriptFn_ScreenFlash (`0x305660`).
const SCREEN_INIT_FLAG: u32 = 0x2760;
const SCREEN_TEMPLATE: u32 = 0x2758;
const SCREEN_NULL_BYTE: u32 = 0x275c;
const SCREEN_TYPES: u32 = 0x0ca0;
const SCREEN_COPY_LEN: u32 = 8;
const SCREEN_WORDS: usize = 2;
const SCREEN_FILL_HEAD: u32 = 0x0030_56e0;

// WorldObjFactory_Avalanche (`0x3059a0`).
const AVA_INIT_FLAG: u32 = 0x2768;
const AVA_TEMPLATE: u32 = 0x004f_bd90;
const AVA_TYPES: u32 = 0x0044_66d8;
const AVA_COPY_LEN: u32 = 0xc8;
const AVA_WORDS: usize = 50;
const AVA_FILL_HEAD: u32 = 0x0030_5b38;
const AVA_NODE_LOOP_HEAD: u32 = 0x0030_5ba8;

// WScriptFn_StartAvalanche (`0x305c88`).
const START_INIT_FLAG: u32 = 0x2778;
const START_TEMPLATE: u32 = 0x2770;
const START_NULL_BYTE: u32 = 0x2774;
const START_TYPES: u32 = 0x0ca8;
const START_COPY_LEN: u32 = 8;
const START_WORDS: usize = 2;
const START_FILL_HEAD: u32 = 0x0030_5cf0;

// WScriptFn_AddAvaSplineModifier (`0x305d90`).
const ADD_AVA_INIT_FLAG: u32 = 0x2788;
const ADD_AVA_TEMPLATE: u32 = 0x2780;
const ADD_AVA_NULL_BYTE: u32 = 0x2784;
const ADD_AVA_TYPES: u32 = 0x0cb0;
const ADD_AVA_COPY_LEN: u32 = 8;
const ADD_AVA_WORDS: usize = 2;
const ADD_AVA_FILL_HEAD: u32 = 0x0030_5e10;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally
/// and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The `(index, value, kind)` parameter fill shared by the script functions: each entry is 16
/// bytes at `params` (count `count` signed 64-bit); the value goes into `block[index]`,
/// converting int to a PS2 float when the table's expected kind is 2 and the entry's kind does
/// not match. The old body writes the same word into its stack buffer; the typed body keeps the
/// record in Rust (no callee receives the buffer pointer).
fn fill_block(c: &mut Cpu, block: &mut [u32], count: u64, params: u64, table: u32, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut rec = params;
    loop {
        let ent = rec as u32;
        let index = rd32(c, ent);
        let kind = rd32(c, ent.wrapping_add(0x0c));
        let shifted = index.wrapping_shl(2);
        let expected = rd32(c, table.wrapping_add(shifted));
        let raw = rd32(c, ent.wrapping_add(0x04));
        let bits = if kind == expected || expected != LUNO_TYPE_FLOAT {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        if (index as usize) < block.len() {
            block[index as usize] = bits;
        } else {
            (c.hooks.fatal)(
                c,
                head,
                "wscript argument index outside the parameter block",
            );
            return;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        let more = remaining != 0;
        rec = sx((rec as u32).wrapping_add(0x10));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Resolve a script instance id (`0xffffffff`: the manager's current instance) through the
/// world-cache tag tables; the result is the instance record pointer or 0.
fn lookup_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return read_wscript_man(c, manager, |m| m.inst);
    }
    find_instance(c, id)
}

/// Copy the 12-byte static `luno_gLunoNil` into `dst`: the old unaligned 8-byte store followed
/// by the 32-bit store of the third word.
fn write_nil(c: &mut Cpu, dst: u32) {
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(LUNO_NIL.wrapping_add(i as u32));
    }
    for (i, &b) in bytes[..8].iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
    let w = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    c.sw(dst.wrapping_add(8), w as u64);
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `Vec4Length` in the old VU0 order: `vf6.x = 1`, `vf4 = v*v`, `ACC.x = x^2 + y^2`,
/// `ACC.x += z^2`, `vf4.x = ACC.x + w^2`, `Q = sqrt(vf4.x)`.
fn vec_len(v: [VuF32; 4]) -> VuF32 {
    let one = VuF32::ZERO + VuF32::ONE;
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, one, sq[2]);
    let sum = VuF32::madd(acc, one, sq[3]);
    VuF32::sqrt(sum)
}

// --- WScriptFn_CameraShake (0x003050f0). -------------------------------------------------------

/// One local rider's camera shake in the object-present walk: shake the local rider's camera by
/// its distance from the object (times the record scale). Re-reads the AI/player/rider chain
/// after the virtual calls, as the old body does.
fn shake_by_distance(
    c: &mut Cpu,
    gp: u32,
    game: u32,
    count_word: u32,
    obj: u32,
    scale_bits: u32,
) -> R<()> {
    let limit = count_word as i32 as i64;
    if limit <= 0 {
        return Ok(());
    }
    let mut index: u32 = 0;
    let mut ai = game_ai(c, game);
    loop {
        let offset = index.wrapping_shl(2);
        let player = ai_player(c, ai, offset.wrapping_shr(2));
        let core = vbase(c, player.wrapping_add(PLAYER_RIDER));
        let base = core.wrapping_add(RIDER_BEING);
        let vt = c.lw(base) as u32;
        let delta = c.lh(vt.wrapping_add(VT_GET_POSITION)) as u32;
        let target = c.lw(vt.wrapping_add(VT_GET_POSITION + 4)) as u32;
        let this = sx(base.wrapping_add(delta));
        let pos_full = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let node = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE)) as u32;
        let trans_addr = if node == 0 {
            obj.wrapping_add(0x10).wrapping_add(0x30)
        } else {
            let nvt = c.lw(node.wrapping_add(NODE_VTABLE)) as u32;
            let ndelta = c.lh(nvt.wrapping_add(VT_GET_ROOT_TRANSFORM)) as u32;
            let ntarget = c.lw(nvt.wrapping_add(VT_GET_ROOT_TRANSFORM + 4)) as u32;
            let nthis = sx(node.wrapping_add(ndelta));
            let rt_full = call_full(c, ntarget, [nthis, 0, 0, 0, 0, 0, 0, 0])?;
            (rt_full as u32).wrapping_add(0x30)
        };
        let trans = rdq(c, trans_addr);
        let pos = c.peek_at(&[pos_full as u32], |c| rdq(c, pos_full as u32));
        let delta_v = [
            pos[0] - trans[0],
            pos[1] - trans[1],
            pos[2] - trans[2],
            pos[3] - trans[3],
        ];
        let dist = vec_len(delta_v);
        // The old body moves the VU0 Q result to `f13` (`cfc2`/`mtc1`) before testing the
        // local flag, so the next iteration's virtual calls observe it even when no shake runs.
        c.f[13] = dist.0;

        let ai2 = game_ai(c, game);
        let player2 = ai_player(c, ai2, offset.wrapping_shr(2));
        let core2 = vbase(c, player2.wrapping_add(PLAYER_RIDER));
        let (local, view) = read_rider(c, core2, |x| (x.is_local != 0, x.view_index as u32));
        if local {
            let viewman = c.read_object::<GameModule, _>(game, |g| g.view_man);
            let scaled = (FpuF32(dist.0) * FpuF32(scale_bits)).0;
            let shake_type = c.lw(gp.wrapping_add(GP_SHAKE_TYPE));
            let camera = sx(view_camera(c, viewman, view));
            c.f[12] = 0x3f80_0000;
            c.f[13] = scaled;
            call_full(
                c,
                CAMERA_SHAKE_CAMERA,
                [camera, shake_type, 0, 0, 0, 0, 0, 0],
            )?;
        }

        index = index.wrapping_add(1);
        let next = index as i32 as i64;
        if !(next < limit) {
            break;
        }
        ai = game_ai(c, game);
    }
    Ok(())
}

/// The object-absent walk: find the local rider whose AI index equals the script's being and
/// shake its camera once at distance 0.
fn shake_being(c: &mut Cpu, gp: u32, game: u32, count_word: u32, being: u64) -> R<()> {
    let limit = count_word as i32 as i64;
    if limit <= 0 {
        return Ok(());
    }
    let mut index: u32 = 0;
    let mut ai = game_ai(c, game);
    loop {
        let offset = index.wrapping_shl(2);
        let player = ai_player(c, ai, offset.wrapping_shr(2));
        let core = vbase(c, player.wrapping_add(PLAYER_RIDER));
        let base = core.wrapping_add(RIDER_BEING);
        let vt = c.lw(base) as u32;
        let delta = c.lh(vt.wrapping_add(VT_GET_AI_INDEX)) as u32;
        let target = c.lw(vt.wrapping_add(VT_GET_AI_INDEX + 4)) as u32;
        let this = sx(base.wrapping_add(delta));
        let res = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let matched = res == being;
        index = index.wrapping_add(1);
        if matched {
            let ai2 = game_ai(c, game);
            let player2 = ai_player(c, ai2, offset.wrapping_shr(2));
            let core2 = vbase(c, player2.wrapping_add(PLAYER_RIDER));
            let (local, view) = read_rider(c, core2, |x| (x.is_local != 0, x.view_index as u32));
            if !local {
                return Ok(());
            }
            let viewman = c.read_object::<GameModule, _>(game, |g| g.view_man);
            let shake_type = c.lw(gp.wrapping_add(GP_SHAKE_TYPE));
            let camera = sx(view_camera(c, viewman, view));
            c.f[12] = 0x3f80_0000;
            c.f[13] = 0;
            call_full(
                c,
                CAMERA_SHAKE_CAMERA,
                [camera, shake_type, 0, 0, 0, 0, 0, 0],
            )?;
            return Ok(());
        }
        let next = index as i32 as i64;
        if next < limit {
            ai = game_ai(c, game);
        } else {
            break;
        }
    }
    Ok(())
}

/// `Result* WScriptFn_CameraShake(Result* out, int n, Arg* params)` (0x3050f0): initialise the
/// 20-byte shake record once (Type 0, Proximity 1, InstId -1, Scale 1.0f), copy and fill it,
/// resolve its target object when Proximity is set, shake the local riders' cameras by distance
/// when Type is 0 and there is an object, or shake the rider whose AI index is the script's
/// being when there is none; copy the nil value into `out` and return the whole incoming `out`.
pub fn wscript_fn_camera_shake(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x100, |c, frame| {
        if rd32(c, gp.wrapping_add(CAMERA_INIT_FLAG)) == 0 {
            let block = CAMERA_TEMPLATE;
            let byte = c.bus.read8(block.wrapping_add(0x10));
            c.sw(block, 0);
            c.sb(block.wrapping_add(0x10), byte as u64);
            c.sw(block.wrapping_add(0x08), 0xffff_ffff);
            c.sw(block.wrapping_add(0x0c), 0x3f80_0000);
            c.sw(gp.wrapping_add(CAMERA_INIT_FLAG), 1);
            c.sw(block.wrapping_add(0x04), 1);
        }
        let mut block = [0u32; CAMERA_WORDS];
        let dst = frame.wrapping_add(0x10);
        c.sw(dst.wrapping_add(0x08), 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [
                sx(dst),
                sx(CAMERA_TEMPLATE),
                CAMERA_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        for (i, w) in block.iter_mut().enumerate() {
            *w = rd32(c, CAMERA_TEMPLATE.wrapping_add(4 * i as u32));
        }
        fill_block(c, &mut block, count, params, CAMERA_TYPES, CAMERA_FILL_HEAD);

        let obj = if block[1] == 0 {
            0
        } else {
            lookup_instance(c, gp, block[2])
        };
        let keyword = block[0];
        let scale_bits = block[3];
        if keyword == 0 {
            let app = rd32(c, gp.wrapping_sub(GP_APP));
            let game = rd32(c, app.wrapping_add(APP_GAME));
            let ai = game_ai(c, game);
            let count_word = c.read_object::<Ai, _>(ai, |a| a.players_allocated) as u32;
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            let being = sx(read_wscript_man(c, manager, |m| m.being) as u32);
            if obj != 0 {
                shake_by_distance(c, gp, game, count_word, obj, scale_bits)?;
            } else {
                shake_being(c, gp, game, count_word, being)?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_ScreenFlash (0x00305660). -------------------------------------------------------

/// `Result* WScriptFn_ScreenFlash(Result* out, int n, Arg* params)` (0x305660): initialise the
/// 8-byte flash record once (InstId -1), copy and fill it, and when the script's being is not
/// -1 (whole 64-bit `lw` result) and that rider answers `isHuman` non-zero, call
/// `DoLightningFlash(0.0f)`; copy the nil value into `out` and return the whole `out`.
pub fn wscript_screen_flash(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(SCREEN_INIT_FLAG)) == 0 {
            let _trailing = c.bus.read8(gp.wrapping_add(SCREEN_NULL_BYTE));
            c.sw(gp.wrapping_add(SCREEN_TEMPLATE), 0xffff_ffff);
            c.sw(gp.wrapping_add(SCREEN_INIT_FLAG), 1);
        }
        let mut block = [0u32; SCREEN_WORDS];
        let dst = frame.wrapping_add(0x10);
        let src = gp.wrapping_add(SCREEN_TEMPLATE);
        c.sw(dst, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [sx(dst), sx(src), SCREEN_COPY_LEN as u64, 0, 0, 0, 0, 0],
        )?;
        for (i, w) in block.iter_mut().enumerate() {
            *w = rd32(c, src.wrapping_add(4 * i as u32));
        }
        fill_block(
            c,
            &mut block,
            count,
            params,
            gp.wrapping_add(SCREEN_TYPES),
            SCREEN_FILL_HEAD,
        );

        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being = sx(read_wscript_man(c, manager, |m| m.being) as u32);
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        if being != u64::MAX {
            let game = rd32(c, app.wrapping_add(APP_GAME));
            let ai = game_ai(c, game);
            let rider = sx(ai_rider(c, ai, being as u32));
            let base = if rider == 0 {
                0
            } else {
                (rider as u32).wrapping_add(RIDER_BEING)
            };
            let vt = c.lw(base) as u32;
            let delta = c.lh(vt.wrapping_add(VT_IS_HUMAN)) as u32;
            let target = c.lw(vt.wrapping_add(VT_IS_HUMAN + 4)) as u32;
            let this = sx(base.wrapping_add(delta));
            let human = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
            if human != 0 {
                c.f[12] = 0;
                call_full(c, DO_LIGHTNING_FLASH, [0, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_Avalanche (0x003059a0). ---------------------------------------------------

/// The one-time defaults of the 200-byte avalanche record: AvalancheId 0, eight InstIds -1,
/// eight Types 0, Life 10.0f, FadeIn 0.0f, FadeOut 3.0f, Speed 1.0f; the trailing byte at +0xc4
/// is left untouched.
fn avalanche_init(c: &mut Cpu, gp: u32) {
    let base = AVA_TEMPLATE;
    c.sw(base.wrapping_add(0x60), 0x4120_0000);
    c.sw(base.wrapping_add(0x20), 0xffff_ffff);
    c.sw(base.wrapping_add(0x80), 0);
    c.sw(base, 0);
    for off in [0x44u32, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c] {
        c.sw(base.wrapping_add(off), 0x4120_0000);
    }
    for off in [0x04u32, 0x08, 0x0c, 0x10, 0x14, 0x18, 0x1c] {
        c.sw(base.wrapping_add(off), 0xffff_ffff);
    }
    for off in [0x24u32, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40] {
        c.sw(base.wrapping_add(off), 0);
    }
    for off in [0x64u32, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c] {
        c.sw(base.wrapping_add(off), 0);
    }
    c.sw(base.wrapping_add(0x84), 0x4040_0000);
    let _trailing = c.bus.read8(base.wrapping_add(0xc4));
    c.sw(base.wrapping_add(0xa0), 0x4040_0000);
    c.sw(base.wrapping_add(0xc0), 0x3f80_0000);
    c.sw(gp.wrapping_add(AVA_INIT_FLAG), 1);
    for off in [0x88u32, 0x8c, 0x90, 0x94, 0x98, 0x9c] {
        c.sw(base.wrapping_add(off), 0x4040_0000);
    }
    for off in [0xa4u32, 0xa8, 0xac, 0xb0, 0xb4, 0xb8, 0xbc] {
        c.sw(base.wrapping_add(off), 0x3f80_0000);
    }
}

/// `Result* WorldObjFactory_Avalanche(Result* out, int n, Arg* params)` (0x3059a0): initialise
/// the 200-byte avalanche record once, copy and fill it, then for each of the eight InstId slots
/// that is not -1 resolve its instance through the world-cache tag tables and call
/// `cAvalanche_addAvalancheNode(AvalancheId, instance, Type, Life, FadeIn, FadeOut, Speed)`;
/// copy the nil value into `out` and return the sign-extended low word of the incoming `out`
/// (the old body spilled `a0` with `sw` and reloaded with `lw`).
pub fn world_obj_factory_avalanche(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x190, |c, frame| {
        if rd32(c, gp.wrapping_add(AVA_INIT_FLAG)) == 0 {
            avalanche_init(c, gp);
        }
        let mut block = [0u32; AVA_WORDS];
        let dst = frame.wrapping_add(0x10);
        for i in 1..=8u32 {
            c.sw(dst.wrapping_add(4 * i), 0xffff_ffff);
        }
        call_full(
            c,
            MEM_COPY,
            [
                sx(dst),
                sx(AVA_TEMPLATE),
                AVA_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        for (i, w) in block.iter_mut().enumerate() {
            *w = rd32(c, AVA_TEMPLATE.wrapping_add(4 * i as u32));
        }
        fill_block(c, &mut block, count, params, AVA_TYPES, AVA_FILL_HEAD);

        for i in 0..8usize {
            let id = block[1 + i];
            if id == 0xffff_ffff {
                continue;
            }
            let inst = sx(find_instance(c, id));
            c.f[12] = block[17 + i];
            c.f[13] = block[25 + i];
            c.f[14] = block[33 + i];
            c.f[15] = block[41 + i];
            gcall(
                c,
                AVALANCHE_ADD_NODE,
                &[block[0], inst as u32, block[9 + i]][..],
            )?;
            if i < 7 && event_due(c) {
                deliver_event_here(c, AVA_NODE_LOOP_HEAD);
            }
        }
        write_nil(c, out);
        Ok(sx(out_full as u32))
    })
}

// --- WScriptFn_StartAvalanche (0x305c88). ------------------------------------------------------

/// `Result* WScriptFn_StartAvalanche(Result* out, int n, Arg* params)` (0x305c88): initialise
/// the 8-byte start record once (AvalancheId 0), copy and fill it, call
/// `cAvalanche_triggerAvalanche(record[0])` when the global at `gp+0x9d4` is zero; copy the nil
/// value into `out` and return the whole incoming `out`.
pub fn wscript_start_avalanche(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(START_INIT_FLAG)) == 0 {
            let _trailing = c.bus.read8(gp.wrapping_add(START_NULL_BYTE));
            c.sw(gp.wrapping_add(START_INIT_FLAG), 1);
            c.sw(gp.wrapping_add(START_TEMPLATE), 0);
        }
        let mut block = [0u32; START_WORDS];
        let dst = frame.wrapping_add(0x10);
        let src = gp.wrapping_add(START_TEMPLATE);
        call_full(
            c,
            MEM_COPY,
            [sx(dst), sx(src), START_COPY_LEN as u64, 0, 0, 0, 0, 0],
        )?;
        for (i, w) in block.iter_mut().enumerate() {
            *w = rd32(c, src.wrapping_add(4 * i as u32));
        }
        fill_block(
            c,
            &mut block,
            count,
            params,
            gp.wrapping_add(START_TYPES),
            START_FILL_HEAD,
        );
        if rd32(c, gp.wrapping_add(GP_AVALANCHE_BAD_COOKIE)) == 0 {
            gcall(c, AVALANCHE_TRIGGER, &[block[0]][..])?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddAvaSplineModifier (0x305d90). -----------------------------------------------

/// `Result* WScriptFn_AddAvaSplineModifier(Result* out, int n, Arg* params)` (0x305d90):
/// initialise the 8-byte spline record once (InstId -1), copy and fill it, resolve its instance
/// (`-1` is the manager's current instance, otherwise through the world-cache tag tables); when
/// the instance has an active node that answers `isMoveNode` non-zero (whole 64-bit result),
/// call `cMoveNode_addAvaSpline(node, instance)`; copy the nil value into `out` and return the
/// whole incoming `out`.
pub fn wscript_add_ava_spline_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(ADD_AVA_INIT_FLAG)) == 0 {
            let _trailing = c.bus.read8(gp.wrapping_add(ADD_AVA_NULL_BYTE));
            c.sw(gp.wrapping_add(ADD_AVA_TEMPLATE), 0xffff_ffff);
            c.sw(gp.wrapping_add(ADD_AVA_INIT_FLAG), 1);
        }
        let mut block = [0u32; ADD_AVA_WORDS];
        let dst = frame.wrapping_add(0x10);
        let src = gp.wrapping_add(ADD_AVA_TEMPLATE);
        c.sw(dst, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [sx(dst), sx(src), ADD_AVA_COPY_LEN as u64, 0, 0, 0, 0, 0],
        )?;
        for (i, w) in block.iter_mut().enumerate() {
            *w = rd32(c, src.wrapping_add(4 * i as u32));
        }
        fill_block(
            c,
            &mut block,
            count,
            params,
            gp.wrapping_add(ADD_AVA_TYPES),
            ADD_AVA_FILL_HEAD,
        );

        let id = block[0];
        let instance = if id == 0xffff_ffff {
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            sx(read_wscript_man(c, manager, |m| m.inst))
        } else {
            sx(find_instance(c, id))
        };
        if instance != 0 {
            let inst_low = instance as u32;
            let node = c.lw(inst_low.wrapping_add(INSTANCE_ACTIVE_NODE));
            if node != 0 {
                let node_low = node as u32;
                let vt = c.lw(node_low.wrapping_add(NODE_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(VT_IS_MOVE_NODE)) as u32;
                let target = c.lw(vt.wrapping_add(VT_IS_MOVE_NODE + 4)) as u32;
                let this = sx(node_low.wrapping_add(delta));
                let movable = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
                if movable != 0 {
                    gcall(
                        c,
                        MOVE_NODE_ADD_AVA_SPLINE,
                        &[node as u32, instance as u32][..],
                    )?;
                }
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_wscript_fn_camera_shake(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_camera_shake(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_screen_flash(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_screen_flash(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_avalanche(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_avalanche(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_start_avalanche(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_start_avalanche(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_add_ava_spline_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_add_ava_spline_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_50f0,
        a_wscript_fn_camera_shake,
        "WScriptFn_CameraShake",
    ),
    (0x0030_5660, a_wscript_screen_flash, "WScriptFn_ScreenFlash"),
    (
        0x0030_59a0,
        a_world_obj_factory_avalanche,
        "WorldObjFactory_Avalanche",
    ),
    (
        0x0030_5c88,
        a_wscript_start_avalanche,
        "WScriptFn_StartAvalanche",
    ),
    (
        0x0030_5d90,
        a_wscript_add_ava_spline_modifier,
        "WScriptFn_AddAvaSplineModifier",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const RIDER_VIEW_INDEX: u32 = 0x870;
    const RIDER_IS_LOCAL: u32 = 0x87c;
    use super::*;
    use crate::difftest::{hold_live, maybe_stale};
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    /// `cWScriptMan::Inst`.
    const MANAGER_INSTANCE: u32 = 0x290;
    const CACHE_SECTIONS: u32 = 0x08;
    const GP_WORLD_CACHE: u32 = 0x16c8;
    const SECTION_TAG_ENTRIES: u32 = 0x1c;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const GAME_VIEW_MAN: u32 = 0x84;
    const AI_PLAYERS: u32 = 0x40;
    const AI_PLAYER_COUNT: u32 = 0x7c;
    const AI_RIDERS: u32 = 0x28;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_13`).
    const GATE: u32 = DATA + 0x4540;
    const MAGIC: u32 = 0x5e31_0012;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const CFG_BOOL: u32 = FX + 0x10;
    const CFG_POS: u32 = FX + 0x18;
    const CFG_ROOT: u32 = FX + 0x20;
    const CFG_AI_COUNT: u32 = FX + 0x28;
    const CFG_AI_SEQ: u32 = FX + 0x30;
    const CFG_JOURNAL_COUNT: u32 = FX + 0x80;
    const CFG_JOURNAL: u32 = FX + 0x90;

    const PARAMS: u32 = FX + 0x1000;
    const OUT: u32 = FX + 0x2000;
    const MANAGER: u32 = FX + 0x3000;
    const INSTANCE: u32 = FX + 0x3500;
    const NODE: u32 = FX + 0x3600;
    const NODE_VT: u32 = FX + 0x3700;
    const PLAYER: u32 = FX + 0x9000;
    const RIDER: u32 = FX + 0x10000;
    const VIEW_MAN: u32 = FX + 0x20400;
    const APP: u32 = FX + 0x20000;
    const GAME: u32 = FX + 0x20100;
    const AI: u32 = FX + 0x20200;
    const CACHE: u32 = FX + 0x21000;
    const TABLE: u32 = FX + 0x21100;
    const SECTIONS: u32 = FX + 0x21200;
    const SECTION: u32 = FX + 0x22000;
    const ENTRIES: u32 = FX + 0x23000;

    const POS: u32 = FX + 0x30000;
    const ROOT_TRANS: u32 = FX + 0x30100;

    const FUNC_BOOL: u32 = 0x0014_06c0;
    const FUNC_AI_INDEX: u32 = 0x0014_06c8;
    const FUNC_POSITION: u32 = 0x0014_06d0;
    const FUNC_ROOT_TRANSFORM: u32 = 0x0014_06e0;

    const DELTAS: [u16; 4] = [0, 4, 0xfffc, 0x7ffc];

    // --- Gated fake callees. -------------------------------------------------------------------

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn fake_bool(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = c.bus.read64(CFG_BOOL);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(c, prev_cell(fake_bool), ssx3_ee::s01::f_001406c0__generated);
    }

    fn fake_ai_index(c: &mut Cpu) {
        if put_gate(c) {
            let n = c.bus.read32(CFG_AI_COUNT);
            c.bus.write32(CFG_AI_COUNT, n.wrapping_add(1));
            let k = n.min(7) as u32;
            c.g[V0][0] = c.bus.read64(CFG_AI_SEQ.wrapping_add(8 * k));
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_ai_index),
            ssx3_ee::s01::f_001406c8__generated,
        );
    }

    fn fake_position(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = c.bus.read64(CFG_POS);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_position),
            ssx3_ee::s01::f_001406d0__generated,
        );
    }

    fn fake_root_transform(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = c.bus.read64(CFG_ROOT);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_root_transform),
            ssx3_ee::s01::f_001406e0__generated,
        );
    }

    fn fake_camera_shake(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_camera_shake),
            ssx3_ee::s01::f_0015e360__generated,
        );
    }

    fn fake_do_flash(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_do_flash),
            ssx3_ee::s12::f_00390ec8__generated,
        );
    }

    fn fake_add_node(c: &mut Cpu) {
        if put_gate(c) {
            let n = c.bus.read32(CFG_JOURNAL_COUNT);
            c.bus.write32(CFG_JOURNAL_COUNT, n.wrapping_add(1));
            let k = n.min(7) as u32;
            let base = CFG_JOURNAL.wrapping_add(0x30 * k);
            c.bus.write64(base, c.g[A0][0]);
            c.bus.write64(base.wrapping_add(8), c.g[A1][0]);
            c.bus.write64(base.wrapping_add(0x10), c.g[A2][0]);
            c.bus.write32(base.wrapping_add(0x18), c.f[12]);
            c.bus.write32(base.wrapping_add(0x1c), c.f[13]);
            c.bus.write32(base.wrapping_add(0x20), c.f[14]);
            c.bus.write32(base.wrapping_add(0x24), c.f[15]);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_add_node),
            ssx3_ee::s09::f_002d92d0__generated,
        );
    }

    fn fake_trigger(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_trigger),
            ssx3_ee::s09::f_002d97a8__generated,
        );
    }

    fn fake_add_spline(c: &mut Cpu) {
        if put_gate(c) {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_add_spline),
            ssx3_ee::s11::f_00355a78__generated,
        );
    }

    fn put_gate(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_bool,
                prev_cell(fake_bool),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C8),
                fake_ai_index,
                prev_cell(fake_ai_index),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406D0),
                fake_position,
                prev_cell(fake_position),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406E0),
                fake_root_transform,
                prev_cell(fake_root_transform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015E360),
                fake_camera_shake,
                prev_cell(fake_camera_shake),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00390EC8),
                fake_do_flash,
                prev_cell(fake_do_flash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D92D0),
                fake_add_node,
                prev_cell(fake_add_node),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D97A8),
                fake_trigger,
                prev_cell(fake_trigger),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355A78),
                fake_add_spline,
                prev_cell(fake_add_spline),
            );
        });
        put32(c, GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.g[GP][0] = if seed % 4 == 0 {
            0xdead_beef_0000_0000u64 | GAME_GP as u64
        } else {
            sx(GAME_GP)
        };
        arm(c);
        r
    }

    fn seed_chain(c: &mut Cpu, seed: u32) {
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_AI, AI);
        put32(c, GAME + GAME_VIEW_MAN, VIEW_MAN);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, GAME_GP.wrapping_add(GP_WORLD_CACHE), CACHE);
        put32(c, CACHE, TABLE);
        hold_live::<World>(c, CACHE);
        put32(c, TABLE.wrapping_add(CACHE_SECTIONS), SECTIONS);
        let _ = seed;
    }

    fn seed_cache(c: &mut Cpu, seed: u32) {
        for sec in 0..4u32 {
            let s = if (seed / (4 + sec)) % 4 == 0 {
                0
            } else {
                SECTION + 0x80 * sec
            };
            put32(c, SECTIONS + 4 * sec, s);
            let entries = ENTRIES + 0x40 * sec;
            put32(c, SECTION + 0x80 * sec + SECTION_TAG_ENTRIES, entries);
            for slot in 0..4u32 {
                let tag = if (seed / (8 + sec * 4 + slot)) % 3 == 0 {
                    0
                } else {
                    ((INSTANCE >> 2) << 8) | ((seed + slot) & 0xff)
                };
                put32(c, entries + 4 * slot, tag);
            }
        }
    }

    /// The four riders: player records, rider bases, the `cBeing` v-table (getPosition /
    /// getAIIndex slots) and the local/view fields.
    fn seed_riders(c: &mut Cpu, seed: u32, with_ai: bool) {
        for i in 0..4u32 {
            let player = PLAYER + 0x40 * i;
            let rider = RIDER + 0x1000 * i;
            let vt = FX + 0x12000 + 0x200 * i;
            put32(c, AI + AI_PLAYERS + 4 * i, player);
            put32(c, player + PLAYER_RIDER, rider);
            put32(c, rider + RIDER_BEING, vt);
            put16(
                c,
                vt + VT_GET_POSITION,
                DELTAS[((seed / 3 + i) % 4) as usize],
            );
            put32(c, vt + VT_GET_POSITION + 4, FUNC_POSITION);
            put16(
                c,
                vt + VT_GET_AI_INDEX,
                DELTAS[((seed / 5 + i) % 4) as usize],
            );
            put32(c, vt + VT_GET_AI_INDEX + 4, FUNC_AI_INDEX);
            put32(c, rider + RIDER_VIEW_INDEX, (seed / 7 + i) % 4);
            put32(c, rider + RIDER_IS_LOCAL, ((seed / 11 + i) % 3 != 0) as u32);
            if with_ai {
                let r = if (seed / 13 + i) % 4 == 0 { 0 } else { RIDER };
                put32(c, AI + AI_RIDERS + 4 * i, r);
            }
            put32(
                c,
                VIEW_MAN + VIEW_PLAYER_CAMERA + 4 * i,
                FX + 0x20500 + 0x10 * i,
            );
        }
    }

    fn seed_node(c: &mut Cpu, seed: u32) {
        put32(
            c,
            INSTANCE + INSTANCE_ACTIVE_NODE,
            if (seed / 17) % 3 == 0 { 0 } else { NODE },
        );
        put32(c, NODE + NODE_VTABLE, NODE_VT);
        put16(
            c,
            NODE_VT + VT_GET_ROOT_TRANSFORM,
            DELTAS[((seed / 19) % 4) as usize],
        );
        put32(c, NODE_VT + VT_GET_ROOT_TRANSFORM + 4, FUNC_ROOT_TRANSFORM);
        put16(
            c,
            NODE_VT + VT_IS_MOVE_NODE,
            DELTAS[((seed / 23) % 4) as usize],
        );
        put32(c, NODE_VT + VT_IS_MOVE_NODE + 4, FUNC_BOOL);
    }

    fn seed_quad(c: &mut Cpu, r: &mut Rng, addr: u32) {
        for i in 0..4u32 {
            put32(c, addr + 4 * i, r.next_u32());
        }
    }

    fn seed_types(c: &mut Cpu, r: &mut Rng, table: u32, n: u32) {
        for i in 0..n {
            put32(c, table + 4 * i, r.next_u32() % 3);
        }
    }

    fn zero_params(c: &mut Cpu) {
        for i in 0..8u32 {
            let e = PARAMS + 16 * i;
            put32(c, e, 0);
            put32(c, e + 4, 0);
            put32(c, e + 0x0c, 0);
        }
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- WScriptFn_CameraShake. -----------------------------------------------------------------
    // Branches reached: init flag clear/set; count 0/negative/1..4 and high-word positive; fill
    // kind match, int mismatch and cvt.s.w conversion; Proximity 0/1; id -1 with manager instance
    // 0/present and table ids through missing section, zero tag and resolved instance; Type 0 and
    // nonzero; object present with player count 0/negative and 1..3, per-player getPosition
    // virtual call, node null (object transform quad) and node present (getRootTransform virtual
    // call), local and non-local riders, four view indices and signed v-table deltas, camera shake
    // call with f12=1.0f and f13=dist*scale; object absent with player count <=0, getAIIndex
    // virtual calls, non-matching (including high-word-only mismatch), matching non-local and
    // matching local (f12=1.0f, f13=0.0f), and exhausted loop; nil copy with high-junk out and
    // whole-64 returned out; half the seeds with the view manager typed (view indexes 2 and 3
    // read the words after `PlayerCamera`). Not reached: the out-of-record argument fatal path
    // (not fed). The old body's rider-walk event back-edges are dropped on purpose.

    pair!(
        old_camera_shake,
        new_camera_shake,
        ssx3_ee::s10::f_003050f0__generated,
        a_wscript_fn_camera_shake
    );

    #[test]
    fn wscript_fn_camera_shake_boundary() {
        fakes::boundary(old_camera_shake, new_camera_shake, 320, &|c, seed| {
            let mut r = prepare(c, seed, 0x3050_f0, 0x0030_50f0);
            seed_chain(c, seed);
            seed_cache(c, seed);
            seed_riders(c, seed, false);
            seed_node(c, seed);

            put32(c, GAME_GP.wrapping_add(CAMERA_INIT_FLAG), seed % 2);
            put32(c, GAME_GP.wrapping_add(GP_SHAKE_TYPE), r.next_u32());
            let keyword = ((seed / 3) % 4 == 0) as u32;
            let proximity = ((seed / 5) % 2) as u32;
            let id = match (seed / 7) % 6 {
                0 => 0xffff_ffff,
                1 => ((seed / 13) % 4) << 8 | ((seed / 17) % 4),
                2 => 0x0000_0000,
                3 => 0x0000_0100,
                4 => 0x0000_0201,
                _ => r.next_u32(),
            };
            let scale = r.next_u32();

            for i in 0..CAMERA_WORDS as u32 {
                put32(c, CAMERA_TEMPLATE + 4 * i, r.next_u32());
            }
            put32(c, CAMERA_TEMPLATE, keyword);
            put32(c, CAMERA_TEMPLATE + 4, proximity);
            put32(c, CAMERA_TEMPLATE + 8, id);
            put32(c, CAMERA_TEMPLATE + 0x0c, scale);
            put32(c, CAMERA_TEMPLATE + 0x10, r.next_u32());

            seed_types(c, &mut r, CAMERA_TYPES, 5);
            zero_params(c);
            let count = match seed % 9 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0001,
                _ => (seed % 5) as u64,
            };
            let n = (count as u32).min(4);
            for i in 0..n {
                let e = PARAMS + 16 * i;
                put32(c, e, i);
                let v = match i {
                    0 => keyword,
                    1 => proximity,
                    2 => id,
                    3 => scale,
                    _ => r.next_u32(),
                };
                put32(c, e + 4, v);
                put16(c, e + 0x0e, 0);
                put32(c, e + 0x0c, r.next_u32() % 3);
            }

            put32(
                c,
                AI + AI_PLAYER_COUNT,
                match (seed / 11) % 6 {
                    0 => 0,
                    1 => u32::MAX,
                    _ => ((seed / 23) % 4) as u32,
                },
            );
            put32(c, MANAGER, (seed / 29) % 4);
            put32(
                c,
                MANAGER + MANAGER_INSTANCE,
                if (seed / 31) % 3 == 0 { 0 } else { INSTANCE },
            );

            put32(c, CFG_BOOL, 0);
            put64(c, CFG_POS, sx(POS));
            put64(c, CFG_ROOT, sx(ROOT_TRANS));
            seed_quad(c, &mut r, POS);
            seed_quad(c, &mut r, ROOT_TRANS + 0x30);
            seed_quad(c, &mut r, INSTANCE + 0x40);

            let being_word = (seed / 37) % 4;
            put32(c, MANAGER, being_word);
            let being_full = sx(being_word) as u64;
            put32(c, CFG_AI_COUNT, 0);
            let match_at = (seed / 41) % 6;
            for i in 0..8u32 {
                let v = if i == match_at {
                    being_full
                } else if (seed / 43 + i) % 3 == 0 {
                    0x0000_0001_0000_0000u64 | being_full
                } else {
                    sx(being_word.wrapping_add(1))
                };
                put64(c, CFG_AI_SEQ + 8 * i, v);
            }

            // Half the seeds: the view manager is typed (its block stale).
            if (seed / 2) % 2 == 1 {
                hold_live::<ssx3_game_base::view_man::GameViewMan>(c, VIEW_MAN);
            }
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);

            let out_low = OUT.wrapping_add(seed % 8);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | out_low as u64
            } else {
                out_low as u64
            };
            c.g[A1][0] = count;
            c.g[A2][0] = if seed % 5 == 0 {
                0x0000_beef_0000_0000u64 | PARAMS as u64
            } else {
                PARAMS as u64
            };
            c.g[A3][0] = r.next_u32() as u64;
            // Half the seeds each: a player's rider word is a live typed virtual-base pointer.
            for i in 0..4u32 {
                maybe_stale::<VbPtr>(c, &mut r, PLAYER + 0x40 * i + PLAYER_RIDER);
            }
        });
    }

    // --- WScriptFn_ScreenFlash. -----------------------------------------------------------------
    // Branches reached: init flag clear/set (InstId -1, trailing byte kept); parameter fill
    // kinds/count; manager being -1 (skip), 0..3 with non-null rider and null-rider quirk
    // (virtual read at address 0 and call through target 0); isHuman returning zero, one,
    // high-word-only nonzero and random; DoLightningFlash(0.0f) with inherited f13; nil copy
    // with aligned/unaligned out and whole-64 returned out. Not reached: event back-edge (60 Hz
    // fixtures) and the out-of-record argument fatal path (not fed).

    pair!(
        old_screen_flash,
        new_screen_flash,
        ssx3_ee::s10::f_00305660__generated,
        a_wscript_screen_flash
    );

    #[test]
    fn wscript_screen_flash_boundary() {
        fakes::boundary(old_screen_flash, new_screen_flash, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x3056_60, 0x0030_5660);
            seed_chain(c, seed);
            seed_riders(c, seed, true);
            put32(c, GAME_GP.wrapping_add(SCREEN_INIT_FLAG), seed % 2);
            for i in 0..2u32 {
                let w = r.next_u32();
                put32(c, GAME_GP.wrapping_add(SCREEN_TEMPLATE) + 4 * i, w);
            }
            put32(
                c,
                GAME_GP.wrapping_add(SCREEN_NULL_BYTE),
                r.next_u32() & 0xff,
            );
            seed_types(c, &mut r, GAME_GP.wrapping_add(SCREEN_TYPES), 4);
            zero_params(c);
            let count = match seed % 7 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0001,
                _ => (seed % 5) as u64,
            };
            let n = (count as u32).min(4);
            for i in 0..n {
                let e = PARAMS + 16 * i;
                put32(c, e, i % SCREEN_WORDS as u32);
                put32(c, e + 4, r.next_u32());
                put32(c, e + 0x0c, r.next_u32() % 3);
            }

            let being = match (seed / 5) % 5 {
                0 => 0xffff_ffffu32,
                k => k - 1,
            };
            put32(c, MANAGER, being);
            put32(c, MANAGER + MANAGER_INSTANCE, 0);
            if (seed / 7) % 6 == 0 {
                // Null rider slot; the v-table is the zero word at address 0.
                for i in 0..4u32 {
                    put32(c, AI + AI_RIDERS + 4 * i, 0);
                }
            }
            let vt = FX + 0x12000;
            put16(c, vt + VT_IS_HUMAN, DELTAS[((seed / 9) % 4) as usize]);
            put32(c, vt + VT_IS_HUMAN + 4, FUNC_BOOL);
            put64(
                c,
                CFG_BOOL,
                match (seed / 11) % 5 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 0x0000_0001_0000_0000u64,
                    3 => full64(&mut r),
                    _ => 0xffff_ffff_ffff_ffffu64,
                },
            );
            put32(c, CFG_AI_COUNT, 0);
            put64(c, CFG_POS, 0);
            put64(c, CFG_ROOT, 0);
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);

            let out_low = OUT.wrapping_add(seed % 8);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | out_low as u64
            } else {
                out_low as u64
            };
            c.g[A1][0] = count;
            c.g[A2][0] = PARAMS as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- WorldObjFactory_Avalanche. -------------------------------------------------------------
    // Branches reached: init flag clear/set (all 50 record words, trailing byte kept); copy and
    // parameter fill across AvalancheId, InstId/Type/Life/FadeIn/FadeOut/Speed groups and all
    // kind paths; count 0/negative/positive/high-word positive; eight node slots with InstId -1
    // skip, missing section, zero tag, resolved instance and full 64-bit AvalancheId/Type; the
    // journaled node call checks a0..a2 and f12..f15; nil copy with high-junk out returning the
    // sign-extended low word of a0. Not reached: event back-edge (60 Hz fixtures) and the
    // out-of-record argument fatal path (not fed).

    pair!(
        old_avalanche,
        new_avalanche,
        ssx3_ee::s10::f_003059a0__generated,
        a_world_obj_factory_avalanche
    );

    #[test]
    fn world_obj_factory_avalanche_boundary() {
        fakes::boundary(old_avalanche, new_avalanche, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x3059_a0, 0x0030_59a0);
            seed_chain(c, seed);
            seed_cache(c, seed);
            put32(c, GAME_GP.wrapping_add(AVA_INIT_FLAG), seed % 2);

            for i in 0..AVA_WORDS as u32 {
                put32(c, AVA_TEMPLATE + 4 * i, r.next_u32());
            }
            put32(c, AVA_TEMPLATE, r.next_u32());
            for i in 0..8u32 {
                let id = if (seed / (3 + i)) % 3 == 0 {
                    0xffff_ffff
                } else {
                    (((seed / (11 + i)) % 4) << 8) | ((seed / (19 + i)) % 4)
                };
                put32(c, AVA_TEMPLATE + 4 + 4 * i, id);
            }
            seed_types(c, &mut r, AVA_TYPES, AVA_WORDS as u32);
            zero_params(c);
            let count = match seed % 11 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0001,
                _ => (seed % 9) as u64,
            };
            let n = (count as u32).min(8);
            for i in 0..n {
                let e = PARAMS + 16 * i;
                let idx = match i {
                    0 => 0,
                    1 => 1 + ((seed / 7) % 8),
                    _ => match (seed + i) % 6 {
                        0 => 1 + ((seed + i) % 8),
                        1 => 9 + ((seed + i) % 8),
                        2 => 17 + ((seed + i) % 8),
                        3 => 25 + ((seed + i) % 8),
                        4 => 33 + ((seed + i) % 8),
                        _ => 41 + ((seed + i) % 8),
                    },
                };
                let v = if i == 1 {
                    if (seed / 5) % 4 == 0 {
                        0xffff_ffff
                    } else {
                        (((seed / 13) % 4) << 8) | ((seed / 17) % 4)
                    }
                } else {
                    r.next_u32()
                };
                put32(c, e, idx);
                put32(c, e + 4, v);
                put32(c, e + 0x0c, r.next_u32() % 3);
            }
            put32(c, CFG_JOURNAL_COUNT, 0);
            put32(c, CFG_AI_COUNT, 0);
            put64(c, CFG_BOOL, 0);
            put64(c, CFG_POS, 0);
            put64(c, CFG_ROOT, 0);

            let out_low = OUT.wrapping_add(seed % 8);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | out_low as u64
            } else {
                out_low as u64
            };
            c.g[A1][0] = count;
            c.g[A2][0] = if seed % 5 == 0 {
                0x0000_beef_0000_0000u64 | PARAMS as u64
            } else {
                PARAMS as u64
            };
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- WScriptFn_StartAvalanche. --------------------------------------------------------------
    // Branches reached: init flag clear/set (AvalancheId 0, trailing byte and word kept); copy
    // and parameter fill with kinds/counts (including high-bit AvalancheId); bad-cookie word
    // zero calling cAvalanche_triggerAvalanche with the sign-extended record word and nonzero
    // skipping it; nil copy with high-junk out returning the whole 64-bit out. Not reached:
    // event back-edge (60 Hz fixtures) and the out-of-record argument fatal path (not fed).

    pair!(
        old_start_avalanche,
        new_start_avalanche,
        ssx3_ee::s10::f_00305c88__generated,
        a_wscript_start_avalanche
    );

    #[test]
    fn wscript_start_avalanche_boundary() {
        fakes::boundary(old_start_avalanche, new_start_avalanche, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x305c_88, 0x0030_5c88);
            seed_chain(c, seed);
            put32(c, GAME_GP.wrapping_add(START_INIT_FLAG), seed % 2);
            for i in 0..2u32 {
                put32(
                    c,
                    GAME_GP.wrapping_add(START_TEMPLATE) + 4 * i,
                    r.next_u32(),
                );
            }
            put32(
                c,
                GAME_GP.wrapping_add(START_NULL_BYTE),
                r.next_u32() & 0xff,
            );
            seed_types(c, &mut r, GAME_GP.wrapping_add(START_TYPES), 4);
            zero_params(c);
            let count = match seed % 7 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0001,
                _ => (seed % 5) as u64,
            };
            let n = (count as u32).min(4);
            for i in 0..n {
                let e = PARAMS + 16 * i;
                put32(c, e, if i == 0 { 0 } else { 1 });
                let v = if i == 0 && seed % 3 == 0 {
                    0x8000_0000 | r.next_u32() & 0x7fff_ffff
                } else {
                    r.next_u32()
                };
                put32(c, e + 4, v);
                put32(c, e + 0x0c, r.next_u32() % 3);
            }
            put32(
                c,
                GAME_GP.wrapping_add(GP_AVALANCHE_BAD_COOKIE),
                if (seed / 3) % 2 == 0 {
                    0
                } else {
                    1 + (seed % 5)
                },
            );
            put32(c, CFG_AI_COUNT, 0);
            put64(c, CFG_BOOL, 0);
            put64(c, CFG_POS, 0);
            put64(c, CFG_ROOT, 0);

            let out_low = OUT.wrapping_add(seed % 8);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | out_low as u64
            } else {
                out_low as u64
            };
            c.g[A1][0] = count;
            c.g[A2][0] = PARAMS as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- WScriptFn_AddAvaSplineModifier. --------------------------------------------------------
    // Branches reached: init flag clear/set (InstId -1, trailing byte kept); copy/fill kinds and
    // counts; id -1 with manager instance 0, non-null instance with null active node and with a
    // live node; table ids with missing section, zero tag, resolved instance and high-byte
    // selection; active node `isMoveNode` returning zero, one and high-word-only nonzero; signed
    // v-table deltas and the `cMoveNode_addAvaSpline(node, instance)` call; nil copy with
    // high-junk out returning the whole 64-bit out. Not reached: event back-edge (60 Hz fixtures)
    // and the out-of-record argument fatal path (not fed).

    pair!(
        old_add_ava_spline,
        new_add_ava_spline,
        ssx3_ee::s10::f_00305d90__generated,
        a_wscript_add_ava_spline_modifier
    );

    #[test]
    fn wscript_add_ava_spline_modifier_boundary() {
        fakes::boundary(old_add_ava_spline, new_add_ava_spline, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x305d_90, 0x0030_5d90);
            seed_chain(c, seed);
            // Deterministic tag sections: 0 present (tag at 0 and 3), 1 missing,
            // 2 present with zero tags, 3 present with a tag at 0.
            for sec in 0..4u32 {
                let s = if sec == 1 { 0 } else { SECTION + 0x80 * sec };
                put32(c, SECTIONS + 4 * sec, s);
                let entries = ENTRIES + 0x40 * sec;
                put32(c, SECTION + 0x80 * sec + SECTION_TAG_ENTRIES, entries);
                let tag = if sec == 2 {
                    0
                } else {
                    ((INSTANCE >> 2) << 8) | 5
                };
                for slot in 0..4u32 {
                    put32(c, entries + 4 * slot, tag);
                }
            }
            // Section 0: slot 0 and 3 resolve; slots 1 and 2 are zero.
            put32(c, ENTRIES, ((INSTANCE >> 2) << 8) | 5);
            put32(c, ENTRIES + 4, 0);
            put32(c, ENTRIES + 8, 0);
            put32(c, ENTRIES + 12, ((INSTANCE >> 2) << 8) | 5);
            // Section 3: slot 0 resolves? make all zero to test missing tag too.
            for slot in 0..4u32 {
                put32(c, ENTRIES + 0xc0 + 4 * slot, 0);
            }
            seed_node(c, seed);
            put32(c, GAME_GP.wrapping_add(ADD_AVA_INIT_FLAG), seed % 2);
            for i in 0..2u32 {
                put32(
                    c,
                    GAME_GP.wrapping_add(ADD_AVA_TEMPLATE) + 4 * i,
                    r.next_u32(),
                );
            }
            put32(
                c,
                GAME_GP.wrapping_add(ADD_AVA_NULL_BYTE),
                r.next_u32() & 0xff,
            );
            seed_types(c, &mut r, GAME_GP.wrapping_add(ADD_AVA_TYPES), 4);
            zero_params(c);
            let id = match (seed / 3) % 6 {
                0 => 0xffff_ffffu32,
                1 => 0x0000_0100,
                2 => 0x0000_0001,
                3 => 0x0000_0200,
                4 => 0x0000_0103,
                _ => 0x0000_0300,
            };
            put32(c, GAME_GP.wrapping_add(ADD_AVA_TEMPLATE), id);
            let count = match seed % 7 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0001,
                _ => (seed % 5) as u64,
            };
            let n = (count as u32).min(4);
            for i in 0..n {
                let e = PARAMS + 16 * i;
                put32(c, e, if i == 0 { 0 } else { 1 });
                put32(c, e + 4, if i == 0 { id } else { r.next_u32() });
                put32(c, e + 0x0c, r.next_u32() % 3);
            }
            put32(
                c,
                MANAGER + MANAGER_INSTANCE,
                if (seed / 5) % 3 == 0 { 0 } else { INSTANCE },
            );
            put32(c, CFG_AI_COUNT, 0);
            put64(
                c,
                CFG_BOOL,
                match (seed / 7) % 5 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 0x0000_0001_0000_0000u64,
                    3 => full64(&mut r),
                    _ => 0xffff_ffff_ffff_ffffu64,
                },
            );
            put64(c, CFG_POS, 0);
            put64(c, CFG_ROOT, 0);
            put32(c, CFG_JOURNAL_COUNT, 0);
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);

            let out_low = OUT.wrapping_add(seed % 8);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | out_low as u64
            } else {
                out_low as u64
            };
            c.g[A1][0] = count;
            c.g[A2][0] = PARAMS as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }
}

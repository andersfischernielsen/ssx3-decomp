//! `misc_7` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-misc-7`): the 2D crowd script command, the stream chunk classifier, the
//! grind-orientation reset, the object factory and the UV-scroll script command.
//!
//! The AI actors, stream files, riders, world-cache tables, script defaults and script values
//! stay in guest RAM at their real layouts, through the named offsets below. Calls into code
//! that is still register-level are `gcall`s by address, so the call logs match the old bodies'.
//! `Rider_ResetGrindOrientation`'s `Math_SinCos` calls (0x0031_be50) are folded to the pure PS2
//! float core (the same operation order as the installed `ssx3_game_util::math_sincos::sin_cos`;
//! this crate does not depend on `ssx3-game-util`) and their old call records are dropped in the
//! boundary fixture with `boundary_mapped`. Floats go through [`FpuF32`] in the old operation
//! order; the `.lit4` constants the old `Math_SinCos` leaf reads are fixture data in the tests.
//!
//! The script commands' parameter blocks are owned by Rust values. The old `EA_MemCopy`
//! (0x003e_6574) call is kept for the call log, into a scratch frame of the old size, but its
//! destination is never read back: the block words come from the defaults source in guest RAM
//! and the script arguments, and the block passed to `WorldObjFactory_AttachModifier` /
//! `ModObj_AddUVScrollModifier` is filled by the typed code itself (a `with_stack` buffer lent to
//! that one call).
//!
//! Held out of `TYPED`: `ComputerActorRider_ThinkNaturalAir` (0x0010_b590). Rule 4:
//! `ComputerActorRider_GetSteerTarget` (0x0010_0610) writes the 16-byte steer-target vector at
//! the old frame's `frame+0x00..frame+0x0f`, which is passed on to
//! `ComputerActorRider_ComputeSteer` (0x0010_0348). Frontier: `frame+0x00..frame+0x0f`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the typed-owned scratch buffers above), event delivery in loops, FPU/VU register leftovers,
//! the stale argument registers of callees that ignore them, and the static-init stack tag
//! writes. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{gcall, Unwound};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// `EA_MemCopy` (0x003e_6574).
const MEM_COPY: u32 = 0x003e_6574;
/// `CrowdMan2d_BindInstanceFrame` (0x0022_9820), `CrowdMan2d_Add` (0x0022_9788),
/// `CrowdMan2d_Remove` (0x0022_97d8).
const CROWD_BIND: u32 = 0x0022_9820;
const CROWD_ADD: u32 = 0x0022_9788;
const CROWD_REMOVE: u32 = 0x0022_97d8;
/// `WorldObjFactory_AttachModifier` / `checkActiveNode` (0x002f_ae38),
/// `cMemMan_alloc` (0x0031_7d70) and `cObjectNode` ctor (0x0035_6db0).
const WOF_ATTACH_MODIFIER: u32 = 0x002f_ae38;
const WOF_ALLOC_NAMED: u32 = 0x0031_7d70;
const WOF_OBJECT_CTOR: u32 = 0x0035_6db0;
/// `ModObj_AddUVScrollModifier` (0x0035_5b90).
const WSUV_ADD_MODIFIER: u32 = 0x0035_5b90;
/// `Rider_GetMainState` (0x0011_fe98), `Rider_RotateAroundAxis` (0x0011_dfe0),
/// `Rider_EmptyStanceHook` (0x0011_6930), `AnimController_RotateRoots` (0x0031_1b48) and
/// `cRiderAnimBase_play` (0x0031_28e8).
const RGO_GET_MAIN_STATE: u32 = 0x0011_fe98;
const RGO_ROTATE_AROUND_AXIS: u32 = 0x0011_dfe0;
const RGO_EMPTY_STANCE_HOOK: u32 = 0x0011_6930;
const RGO_ROTATE_ROOTS: u32 = 0x0031_1b48;
const RGO_PLAY: u32 = 0x0031_28e8;

// --- Guest data and layouts. --------------------------------------------------------------------

/// The script commands' static "nil" result (`D_004C9098`, 12 bytes, 0x4d0000 - 0x6f68).
const SCRIPT_NONE_RESULT: u32 = 0x004c_9098;

/// `StreamFile_ClassifyChunk`: classifier table pointer (+0x1c), entry count (+0x20) and a
/// 12-byte entry `{mask, value, result}`.
const SFC_ENTRIES: u32 = 0x1c;
const SFC_COUNT: u32 = 0x20;
const SFC_ENTRY_SIZE: u32 = 0x0c;
const SFC_ENTRY_VALUE: u32 = 0x04;
const SFC_ENTRY_RESULT: u32 = 0x08;
/// Script argument entry fields: index at +0, value at +4, type at +0xc (16-byte stride).
const SCRIPT_ARG_STRIDE: u32 = 0x10;
const SCRIPT_ARG_TYPE: u32 = 0x0c;
/// Declared script parameter kind 2 is a float (an int value is converted with `cvt.s.w`).
const SCRIPT_KIND_FLOAT: u32 = 2;

/// `WScriptFn_Crowd2dControl`'s static defaults (`sCrowd2dDefaults`, 5 words: handle -1, mode
/// -1, mesh 0, context 0, tag), its guard (`gp + 0x26f0`), the parameter type table
/// (`D_004465D8`), the script's instance (world default object at `world + 0x290`) and the 2D
/// crowd manager (`gp - 0x6f0`).
const CROWD_DEFAULTS: u32 = 0x004f_bc80;
const CROWD_GUARD_GP: u32 = 0x26f0;
const CROWD_PARAM_TYPES: u32 = 0x0044_65d8;
const CROWD_TABLES_GP: u32 = 0x16c8;
const CROWD_WORLD_GP: u32 = 0xce8;
const CROWD_WORLD_SELF: u32 = 0x290;
const CROWD_INSTANCE: u32 = 0x78;
const CROWD_MAN_GP: u32 = 0x6f0;
const CROWD_BLOCK_WORDS: usize = 5;

/// `WorldObjFactory_Object`'s static defaults (`{id = -1, 0, 0, tag}`, 4 words), guard
/// (`gp + 0x24f0`), parameter kinds (`D_00445F90`), object active node (`+0xc`) and `Object`
/// allocation tag `str_Object_b` (0x004a_3bf8).
const WOF_DEFAULTS: u32 = 0x004f_b4f0;
const WOF_GUARD_GP: u32 = 0x24f0;
const WOF_PARAM_KINDS: u32 = 0x0044_5f90;
const WOF_WORLD_GP: u32 = 0xce8;
const WOF_WORLD_SELF: u32 = 0x290;
const WOF_TABLES_GP: u32 = 0x16c8;
const WOF_OBJECT_NODE: u32 = 0x0c;
const WOF_DEFAULTS_TAG: u32 = 0x0c;
const WOF_ALLOC_TAG: u32 = 0x004a_3bf8;
const WOF_BLOCK_WORDS: usize = 4;

/// `WScriptFn_AddUVScrollModifier`'s static defaults (`sUVScrollDefaults`, 13 words), guard
/// (`gp + 0x252c`), the `1/60` literal slot (`gp - 0x3384`), the declared types table
/// (`D_00446238`) and the world / object-table chain.
const WSUV_DEFAULTS: u32 = 0x004f_b7e0;
const WSUV_GUARD_GP: u32 = 0x252c;
const WSUV_SIXTIETH_GP: u32 = 0x3384;
const WSUV_PARAM_TYPES: u32 = 0x0044_6238;
const WSUV_WORLD_GP: u32 = 0xce8;
const WSUV_WORLD_SELF: u32 = 0x290;
const WSUV_TABLES_GP: u32 = 0x16c8;
const WSUV_BLOCK_WORDS: usize = 13;

/// `Rider_ResetGrindOrientation`: rider fields (grind side, rotation axis quadword, animation
/// controller), animation controller root-rotation and heading quadwords, the identity quadword
/// (`0x004ff130`), the up axis (`0x004ff160`), the quarter-turn `.lit4` slots (`gp - 0x7b70` /
/// `gp - 0x7b6c`) and the play blend `-1.0`.
const RGO_GRIND_SIDE: u32 = 0x328;
const RGO_AXIS: u32 = 0x1c0;
const RGO_ANIM: u32 = 0x784;
const RGO_ANIM_ROOT_ROT: u32 = 0x30;
const RGO_ANIM_HEADING: u32 = 0x40;
const RGO_IDENTITY: u32 = 0x004f_f130;
const RGO_UP: u32 = 0x004f_f160;
const RGO_HEADING_X_BASE: u32 = 0x0050_0000;
const RGO_HEADING_X_OFF: u32 = 0x0ea0;
const RGO_QUARTER_TURN_GP: u32 = 0x7b70;
const RGO_NEG_QUARTER_TURN_GP: u32 = 0x7b6c;
const RGO_PLAY_BLEND: u32 = 0xbf80_0000;
const RGO_NEG_ZERO: u32 = 0x8000_0000;

// --- Pure PS2 float Math_SinCos core. -----------------------------------------------------------

/// 2/pi (`.lit4` 0x4a0230), pi/2 (0x4a0234) and the sine coefficients (0x4a0238..0x4a0244).
const TRIG_TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const TRIG_HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const TRIG_SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const TRIG_HALF: FpuF32 = FpuF32(0x3f00_0000);

fn trig_quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TRIG_TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - TRIG_HALF
    } else {
        scaled + TRIG_HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * TRIG_HALF_PI)
}

fn trig_horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

/// The pure `Math_SinCos` core in the installed owner's operation order.
fn fold_sin_cos(x: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = trig_quarter_turns(x);
    let s = p * p;
    let factor = (trig_horner3(s, &TRIG_SIN_POLY) * s + TRIG_SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

// --- Helpers. ----------------------------------------------------------------------------------

/// Run `f` with a guest stack frame of `bytes` below `sp`; restored only on normal return, as
/// the generated prologue/epilogue does.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Resolve a script handle through the world's object table: `gp + table_gp` -> table -> sets
/// pointer -> section entry (`id & 0xff`) -> entries (`id >> 8`) -> object (`entry >> 8 << 2`).
fn resolve_handle(c: &mut Cpu, gp: u32, table_gp: u32, id: u32) -> u32 {
    let p = c.lw(gp.wrapping_add(table_gp)) as u32;
    let q = c.lw(p) as u32;
    let sets = c.lw(q.wrapping_add(8)) as u32;
    let set = c.lw(sets.wrapping_add((id & 0xff) << 2)) as u32;
    if set == 0 {
        return 0;
    }
    let entries = c.lw(set.wrapping_add(0x1c)) as u32;
    let entry = c.lw(entries.wrapping_add((id >> 8) << 2)) as u32;
    let index = entry >> 8;
    if index == 0 {
        0
    } else {
        index << 2
    }
}

/// The world's own object (`world = *(gp + world_gp)`, field at `self_off`).
fn default_object(c: &mut Cpu, gp: u32, world_gp: u32, self_off: u32) -> u32 {
    let world = c.lw(gp.wrapping_add(world_gp)) as u32;
    c.lw(world.wrapping_add(self_off)) as u32
}

/// Apply a script argument list to `block` (old `for (x = params; n; n--, x++)`:
/// `slot = x->index`, declared kind `kinds[slot]`, int-to-float conversion when the argument
/// kind differs and the declared kind is float; whole signed 64-bit `count_full` gating).
fn apply_script_args(
    c: &mut Cpu,
    block: &mut [u32],
    count_full: u64,
    params: u32,
    kinds: u32,
    at: u32,
    what: &'static str,
) -> R<()> {
    let mut remaining = count_full;
    let mut p = params;
    if (remaining as i64) > 0 {
        loop {
            let slot = c.lw(p) as u32;
            let given = c.lw(p.wrapping_add(SCRIPT_ARG_TYPE)) as u32;
            let idx = slot as usize;
            if idx >= block.len() {
                (c.hooks.fatal)(c, at, what);
                return Err(Unwound);
            }
            let off = slot << 2;
            let declared = c.lw(kinds.wrapping_add(off)) as u32;
            let raw = c.lw(p.wrapping_add(4)) as u32;
            let value = if given != declared && declared == SCRIPT_KIND_FLOAT {
                FpuF32::from_i32(raw as i32).0
            } else {
                raw
            };
            block[idx] = value;
            remaining = sx((remaining as u32).wrapping_sub(1));
            p = p.wrapping_add(SCRIPT_ARG_STRIDE);
            if remaining == 0 {
                break;
            }
        }
    }
    Ok(())
}

/// Copy the 12-byte static script result at `src` to `dst` with the old `ldl`/`ldr`,
/// `lw`, `sdl`/`sdr`, `sw` sequence (an unaligned hidden-result copy).
fn copy_script_result(c: &mut Cpu, dst: u32) {
    let src = SCRIPT_NONE_RESULT;
    let head = Addr(src).read_u64_unaligned(c);
    let tail = c.lw(src.wrapping_add(8));
    Addr(dst).write_u64_unaligned(c, head);
    c.sw(dst.wrapping_add(8), tail);
}

fn fpu_at(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn write_quad(c: &mut Cpu, a: u32, w: [FpuF32; 4]) {
    let q = (w[0].0 as u128)
        | ((w[1].0 as u128) << 32)
        | ((w[2].0 as u128) << 64)
        | ((w[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

// --- WScriptFn_Crowd2dControl (0x00303ba0). ----------------------------------------------------

/// `WScriptResult WScriptFn_Crowd2dControl(int argc, WScriptArg* args)` (0x0030_3ba0, hidden
/// result pointer in a0): fills a 5-word 2D-crowd parameter block from the static defaults and
/// the script arguments, resolves the object handle (-1: the world's default object) and runs
/// the mode on the 2D crowd manager: 0 bind instance frame, 1 nothing, 2 add, 3 remove. Returns
/// the static nil script value through the hidden pointer.
pub fn wscript_fn_crowd2d_control(
    c: &mut Cpu,
    result_full: u64,
    argc_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(CROWD_GUARD_GP)) == 0 {
        let d = CROWD_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(0x10));
        c.sw(d, 0xffff_ffff);
        c.sb(d.wrapping_add(0x10), tag);
        c.sw(d.wrapping_add(4), 0xffff_ffff);
        c.sw(gp.wrapping_add(CROWD_GUARD_GP), 1);
        c.sw(d.wrapping_add(8), 0);
        c.sw(d.wrapping_add(0xc), 0);
    }
    // The old EA_MemCopy call is kept, into the old frame offset; its destination is not read
    // back (the block words come from the defaults source).
    with_stack(c, 0x80, |c, frame| -> R<()> {
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        gcall(c, MEM_COPY, [buf, CROWD_DEFAULTS, 0x14])?;
        Ok(())
    })?;
    let mut block = [0u32; CROWD_BLOCK_WORDS];
    for (i, w) in block.iter_mut().enumerate() {
        *w = c.lw(CROWD_DEFAULTS.wrapping_add(4 * i as u32)) as u32;
    }
    apply_script_args(
        c,
        &mut block,
        argc_full,
        params,
        CROWD_PARAM_TYPES,
        0x0030_3ba0,
        "WScriptFn_Crowd2dControl: argument slot out of range",
    )?;
    let id = block[0];
    let obj = if id == u32::MAX {
        default_object(c, gp, CROWD_WORLD_GP, CROWD_WORLD_SELF)
    } else {
        resolve_handle(c, gp, CROWD_TABLES_GP, id)
    };
    if obj != 0 {
        let mode = block[1];
        let inst = c.lw(obj.wrapping_add(CROWD_INSTANCE)) as u32;
        let mesh = block[2];
        let context = block[3];
        if mode == 0 {
            let crowd = c.lw(gp.wrapping_sub(CROWD_MAN_GP)) as u32;
            gcall(c, CROWD_BIND, [crowd, inst, mesh, context])?;
        } else if mode == 2 {
            let crowd = c.lw(gp.wrapping_sub(CROWD_MAN_GP)) as u32;
            gcall(c, CROWD_ADD, [crowd, inst, mesh, context])?;
        } else if mode == 3 {
            let crowd = c.lw(gp.wrapping_sub(CROWD_MAN_GP)) as u32;
            gcall(c, CROWD_REMOVE, [crowd, inst, mesh, context])?;
        }
    }
    copy_script_result(c, result_full as u32);
    Ok(result_full)
}

// --- StreamFile_ClassifyChunk (0x003dfe88). ----------------------------------------------------

/// `int StreamFile_ClassifyChunk(StreamFile* self, const int* chunk_id)` (0x003d_fe88): the
/// result of the first classifier entry whose `(id & mask) == value`, or -2 when none matches.
pub fn stream_file_classify_chunk(c: &mut Cpu, this: u32, key_ptr: u32) -> i32 {
    let count = c.lw(this.wrapping_add(SFC_COUNT)) as i32;
    let key = c.lw(key_ptr) as u32;
    if count > 0 {
        let entries = c.lw(this.wrapping_add(SFC_ENTRIES)) as u32;
        for i in 0..count as u32 {
            let entry = entries.wrapping_add(i.wrapping_mul(SFC_ENTRY_SIZE));
            let mask = c.lw(entry) as u32;
            let value = c.lw(entry.wrapping_add(SFC_ENTRY_VALUE)) as u32;
            if key & mask == value {
                return c.lw(entry.wrapping_add(SFC_ENTRY_RESULT)) as u32 as i32;
            }
        }
    }
    -2
}

// --- Rider_ResetGrindOrientation (0x00115640). -------------------------------------------------

fn rgo_reset_root(c: &mut Cpu, rider: u32) -> (FpuF32, FpuF32) {
    let anim = c.lw(rider.wrapping_add(RGO_ANIM)) as u32;
    let identity = c.bus.read128(RGO_IDENTITY);
    c.bus
        .write128(anim.wrapping_add(RGO_ANIM_ROOT_ROT), identity);
    fold_sin_cos(FpuF32(RGO_NEG_ZERO))
}

fn rgo_store_heading(c: &mut Cpu, rider: u32, sin: FpuF32, cos: FpuF32) {
    let anim = c.lw(rider.wrapping_add(RGO_ANIM)) as u32;
    let s = sin;
    let y = fpu_at(c, RGO_UP.wrapping_add(8));
    let x = fpu_at(c, RGO_HEADING_X_BASE.wrapping_sub(RGO_HEADING_X_OFF));
    let z = fpu_at(c, RGO_UP.wrapping_add(4));
    let f1 = s * y;
    let f2 = s * x;
    let f0 = s * z;
    write_quad(c, anim.wrapping_add(RGO_ANIM_HEADING), [f2, f0, f1, cos]);
}

fn rgo_turn_sideways(c: &mut Cpu, rider: u32, frame: u32, lit_gp: u32) -> R<(FpuF32, FpuF32)> {
    let axis = c.bus.read128(rider.wrapping_add(RGO_AXIS));
    c.bus.write128(frame, axis);
    let gp = c.g[GP][0] as u32;
    let angle = FpuF32(c.lw(gp.wrapping_sub(lit_gp)) as u32);
    c.f[12] = angle.0;
    gcall(c, RGO_ROTATE_AROUND_AXIS, [rider, frame])?;
    let anim = c.lw(rider.wrapping_add(RGO_ANIM)) as u32;
    c.f[12] = angle.0;
    gcall(c, RGO_ROTATE_ROOTS, [anim])?;
    Ok(rgo_reset_root(c, rider))
}

/// `void Rider_ResetGrindOrientation(Rider* rider)` (0x0011_5640): when the rider leaves a
/// grind (orientation at +0x328 non-zero), restore its animation. In main state 1, a sideways
/// grind (3 / 4) resets the root rotation and heading and plays 0x11a / 0x115 (else 0x10c). In
/// main state 0, a sideways grind turns the rider back by a quarter turn (+pi/2 for 3, -pi/2
/// for 4) first, and animation 5 plays. Other main states only clear the orientation. Then
/// `Rider_EmptyStanceHook`. Returns the old body's final `v0`.
pub fn rider_reset_grind_orientation(c: &mut Cpu, rider: u32) -> R<u64> {
    let side_loaded = c.lw(rider.wrapping_add(RGO_GRIND_SIDE));
    if side_loaded == 0 {
        return Ok(side_loaded);
    }
    with_stack(c, 0x90, |c, frame| -> R<u64> {
        let main_state = gcall(c, RGO_GET_MAIN_STATE, [rider])?;
        if main_state == 1 {
            let side = c.lw(rider.wrapping_add(RGO_GRIND_SIDE)) as u32;
            if side.wrapping_sub(3) < 2 {
                let (sin, cos) = rgo_reset_root(c, rider);
                rgo_store_heading(c, rider, sin, cos);
            }
            let side = c.lw(rider.wrapping_add(RGO_GRIND_SIDE)) as u32;
            let anim = c.lw(rider.wrapping_add(RGO_ANIM)) as u32;
            let id = if side == 3 {
                0x11a
            } else if side == 4 {
                0x115
            } else {
                0x10c
            };
            c.f[12] = RGO_PLAY_BLEND;
            gcall(c, RGO_PLAY, [anim, id, 0])?;
            c.sw(rider.wrapping_add(RGO_GRIND_SIDE), 0);
        } else {
            let state2 = gcall(c, RGO_GET_MAIN_STATE, [rider])?;
            if state2 == 0 {
                let side = c.lw(rider.wrapping_add(RGO_GRIND_SIDE)) as u32;
                if side == 3 {
                    let (sin, cos) = rgo_turn_sideways(c, rider, frame, RGO_QUARTER_TURN_GP)?;
                    rgo_store_heading(c, rider, sin, cos);
                } else if side == 4 {
                    let (sin, cos) = rgo_turn_sideways(c, rider, frame, RGO_NEG_QUARTER_TURN_GP)?;
                    rgo_store_heading(c, rider, sin, cos);
                }
                let anim = c.lw(rider.wrapping_add(RGO_ANIM)) as u32;
                c.f[12] = RGO_PLAY_BLEND;
                gcall(c, RGO_PLAY, [anim, 5, 0])?;
            }
            c.sw(rider.wrapping_add(RGO_GRIND_SIDE), 0);
        }
        gcall(c, RGO_EMPTY_STANCE_HOOK, [rider])?;
        Ok(c.g[V0][0])
    })
}

// --- WorldObjFactory_Object (0x002fc0d0). ------------------------------------------------------

/// `Result WorldObjFactory_Object(Param* params, int count)` (0x002f_c0d0; hidden result in a0,
/// a1 = count, a2 = params): fills a 4-word parameter block from the static defaults and the
/// `{slot, value, -, kind}` script arguments (an int given for a float slot is converted), looks
/// the object id up (-1: the world's default object), and unless the object has an active node
/// of kind 0x11 that `WorldObjFactory_AttachModifier` keeps, allocates and constructs an
/// `Object` (0x2c bytes) from the block. Returns the factory's nil result through a0.
pub fn world_obj_factory_object(
    c: &mut Cpu,
    result_full: u64,
    count_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(WOF_GUARD_GP)) == 0 {
        let d = WOF_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(WOF_DEFAULTS_TAG));
        c.sw(d, 0xffff_ffff);
        c.sb(d.wrapping_add(WOF_DEFAULTS_TAG), tag);
        c.sw(gp.wrapping_add(WOF_GUARD_GP), 1);
        c.sw(d.wrapping_add(4), 0);
        c.sw(d.wrapping_add(8), 0);
    }
    with_stack(c, 0x80, |c, frame| -> R<()> {
        let block = frame.wrapping_add(0x10);
        c.sw(block, 0xffff_ffff);
        gcall(c, MEM_COPY, [block, WOF_DEFAULTS, 0x10])?;
        Ok(())
    })?;
    let mut block = [0u32; WOF_BLOCK_WORDS];
    for (i, w) in block.iter_mut().enumerate() {
        *w = c.lw(WOF_DEFAULTS.wrapping_add(4 * i as u32)) as u32;
    }
    apply_script_args(
        c,
        &mut block,
        count_full,
        params,
        WOF_PARAM_KINDS,
        0x002f_c0d0,
        "WorldObjFactory_Object: argument slot out of range",
    )?;
    let id = block[0];
    let obj = if id == u32::MAX {
        default_object(c, gp, WOF_WORLD_GP, WOF_WORLD_SELF)
    } else {
        resolve_handle(c, gp, WOF_TABLES_GP, id)
    };
    if obj != 0 {
        let node = c.lw(obj.wrapping_add(WOF_OBJECT_NODE)) as u32;
        let create = if node != 0 {
            let res = with_stack(c, 0x80, |c, frame| -> R<u32> {
                let buf = frame.wrapping_add(0x10);
                for (i, w) in block.iter().enumerate() {
                    c.sw(buf.wrapping_add(4 * i as u32), *w as u64);
                }
                gcall(c, WOF_ATTACH_MODIFIER, [node, 0x11, buf])
            })?;
            res == 0
        } else {
            true
        };
        if create {
            let alloc = gcall(c, WOF_ALLOC_NAMED, [0x2c, WOF_ALLOC_TAG, 0x2000_0000, 0])?;
            let solid = block[1];
            let force_visible = (block[2] != 0) as u32;
            gcall(c, WOF_OBJECT_CTOR, [alloc, 1, obj, solid, force_visible])?;
        }
    }
    copy_script_result(c, result_full as u32);
    Ok(result_full)
}

// --- WScriptFn_AddUVScrollModifier (0x002fe2c0). ----------------------------------------------

/// `ScriptValue WScriptFn_AddUVScrollModifier(int argc, Arg* args)` (0x002f_e2c0; hidden result
/// in a0): fills a 13-word UV-scroll parameter block from the static defaults and the script
/// arguments, resolves the object id in word 0 (-1: the world itself), and if the object has a
/// model instance whose virtual `+0x80` check passes, adds the modifier to it. Returns the void
/// script value through a0.
pub fn wscript_fn_add_uv_scroll_modifier(
    c: &mut Cpu,
    result_full: u64,
    argc_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(WSUV_GUARD_GP)) == 0 {
        let d = WSUV_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(0x30));
        let sixtieth = c.lw(gp.wrapping_sub(WSUV_SIXTIETH_GP)) as u32;
        c.sw(d, 0xffff_ffff);
        c.sb(d.wrapping_add(0x30), tag);
        c.sw(d.wrapping_add(4), 5);
        c.sw(d.wrapping_add(0x14), sixtieth as u64);
        c.sw(d.wrapping_add(0x28), 0);
        c.sw(d.wrapping_add(0x2c), 0x3f80_0000);
        c.sw(gp.wrapping_add(WSUV_GUARD_GP), 1);
        c.sw(d.wrapping_add(8), 0);
        c.sw(d.wrapping_add(0xc), 0);
        c.sw(d.wrapping_add(0x10), sixtieth as u64);
        c.sw(d.wrapping_add(0x18), 0x3f80_0000);
        c.sw(d.wrapping_add(0x1c), 0);
        c.sw(d.wrapping_add(0x20), 0);
        c.sw(d.wrapping_add(0x24), 0);
    }
    with_stack(c, 0xa0, |c, frame| -> R<()> {
        let block = frame.wrapping_add(0x10);
        c.sw(block, 0xffff_ffff);
        gcall(c, MEM_COPY, [block, WSUV_DEFAULTS, 0x34])?;
        Ok(())
    })?;
    let mut block = [0u32; WSUV_BLOCK_WORDS];
    for (i, w) in block.iter_mut().enumerate() {
        *w = c.lw(WSUV_DEFAULTS.wrapping_add(4 * i as u32)) as u32;
    }
    apply_script_args(
        c,
        &mut block,
        argc_full,
        params,
        WSUV_PARAM_TYPES,
        0x002f_e2c0,
        "WScriptFn_AddUVScrollModifier: argument slot out of range",
    )?;
    let id = block[0];
    let obj = if id == u32::MAX {
        default_object(c, gp, WSUV_WORLD_GP, WSUV_WORLD_SELF)
    } else {
        resolve_handle(c, gp, WSUV_TABLES_GP, id)
    };
    let inst = c.lw(obj.wrapping_add(0xc)) as u32;
    if inst != 0 {
        let vt = c.lw(inst.wrapping_add(0xc)) as u32;
        let delta = c.lh(vt.wrapping_add(0x80)) as u32;
        let method = c.lw(vt.wrapping_add(0x84)) as u32;
        let this = inst.wrapping_add(delta);
        if gcall(c, method, [this])? != 0 {
            with_stack(c, 0xa0, |c, frame| -> R<()> {
                let buf = frame.wrapping_add(0x10);
                for (i, w) in block.iter().enumerate() {
                    c.sw(buf.wrapping_add(4 * i as u32), *w as u64);
                }
                gcall(c, WSUV_ADD_MODIFIER, [inst, buf])?;
                Ok(())
            })?;
        }
    }
    copy_script_result(c, result_full as u32);
    Ok(result_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_wscript_fn_crowd2d_control(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result_full = arg64(c, 0);
    let argc_full = arg64(c, 1);
    let params = arg(c, 2);
    if let Ok(v) = wscript_fn_crowd2d_control(c, result_full, argc_full, params) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_stream_file_classify_chunk(c: &mut Cpu) {
    let v = stream_file_classify_chunk(c, arg(c, 0), arg(c, 1));
    crate::abi::set_ret(c, v as u32);
    ret(c);
}

fn a_rider_reset_grind_orientation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = rider_reset_grind_orientation(c, arg(c, 0)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_world_obj_factory_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result_full = arg64(c, 0);
    let count_full = arg64(c, 1);
    let params = arg(c, 2);
    if let Ok(v) = world_obj_factory_object(c, result_full, count_full, params) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_wscript_fn_add_uv_scroll_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result_full = arg64(c, 0);
    let argc_full = arg64(c, 1);
    let params = arg(c, 2);
    if let Ok(v) = wscript_fn_add_uv_scroll_modifier(c, result_full, argc_full, params) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_3ba0,
        a_wscript_fn_crowd2d_control,
        "WScriptFn_Crowd2dControl",
    ),
    (
        0x003d_fe88,
        a_stream_file_classify_chunk,
        "StreamFile_ClassifyChunk",
    ),
    (
        0x0011_5640,
        a_rider_reset_grind_orientation,
        "Rider_ResetGrindOrientation",
    ),
    (
        0x002f_c0d0,
        a_world_obj_factory_object,
        "WorldObjFactory_Object",
    ),
    (
        0x002f_e2c0,
        a_wscript_fn_add_uv_scroll_modifier,
        "WScriptFn_AddUVScrollModifier",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA, GAME_GP, SP as STACK};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_7`).
    const GATE: u32 = DATA + 0x4970;
    const MAGIC: u32 = 0x5e32_0028;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG: u32 = F + 0x40;
    const CFG_ATTACH: u32 = CFG;
    const CFG_MAIN_STATE: u32 = CFG + 4;
    const CFG_UNWIND: u32 = CFG + 8;
    const JOURNAL: u32 = F + 0x100;
    const JOURNAL_AXIS: u32 = JOURNAL + 0x40;
    const JOURNAL_CTOR: u32 = JOURNAL + 0x60;
    const ALLOC_PTR: u32 = F + 0x7000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        r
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

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn unwind_at(c: &mut Cpu, level: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == level {
            c.g[V0][0] = sx(0x7777_0000 | level);
            c.pc = 0xdead_0000 | level;
            true
        } else {
            false
        }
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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_memcpy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            if unwind_at(c, 1) {
                return;
            }
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            let mut i = 0u32;
            while i < n {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                i += 1;
            }
            answer(c, dst);
        };
        fake_bind s05 OVERRIDE_00229820 f_00229820__generated |c| {
            if unwind_at(c, 2) {
                return;
            }
            answer(c, 0);
        };
        fake_add s05 OVERRIDE_00229788 f_00229788__generated |c| {
            if unwind_at(c, 3) {
                return;
            }
            answer(c, 0);
        };
        fake_remove s05 OVERRIDE_002297D8 f_002297d8__generated |c| {
            if unwind_at(c, 4) {
                return;
            }
            answer(c, 0);
        };
        fake_attach s10 OVERRIDE_002FAE38 f_002fae38__generated |c| {
            if unwind_at(c, 2) {
                return;
            }
            let buf = c.g[A2][0] as u32;
            for i in 0..4u32 {
                let w = c.bus.read32(buf.wrapping_add(4 * i));
                c.bus.write32(JOURNAL + 4 * i, w);
            }
            let res = c.bus.read32(CFG_ATTACH);
            answer(c, res);
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            if unwind_at(c, 3) {
                return;
            }
            answer(c, ALLOC_PTR);
        };
        fake_obj_ctor s11 OVERRIDE_00356DB0 f_00356db0__generated |c| {
            if unwind_at(c, 4) {
                return;
            }
            for (i, r) in [A0, A1, A2, A3, T0].into_iter().enumerate() {
                c.bus
                    .write64(JOURNAL_CTOR + 8 * i as u32, c.g[r][0]);
            }
            answer(c, 0);
        };
        fake_add_uv s11 OVERRIDE_00355B90 f_00355b90__generated |c| {
            if unwind_at(c, 2) {
                return;
            }
            let block = c.g[A1][0] as u32;
            for i in 0..13u32 {
                let w = c.bus.read32(block.wrapping_add(4 * i));
                c.bus.write32(JOURNAL + 4 * i, w);
            }
            answer(c, 0);
        };
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            if unwind_at(c, 1) {
                return;
            }
            let s = c.bus.read32(CFG_MAIN_STATE);
            c.g[V0][0] = sx(s);
            c.pc = c.g[RA][0] as u32;
        };
        fake_rotate_axis s00 OVERRIDE_0011DFE0 f_0011dfe0__generated |c| {
            if unwind_at(c, 2) {
                return;
            }
            let axis = c.g[A1][0] as u32;
            for i in 0..4u32 {
                let w = c.bus.read32(axis.wrapping_add(4 * i));
                c.bus.write32(JOURNAL_AXIS + 4 * i, w);
            }
            answer(c, 0);
        };
        fake_rotate_roots s10 OVERRIDE_00311B48 f_00311b48__generated |c| {
            if unwind_at(c, 3) {
                return;
            }
            answer(c, 0);
        };
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            if unwind_at(c, 4) {
                return;
            }
            answer(c, 0);
        };
        fake_stance_hook s00 OVERRIDE_00116930 f_00116930__generated |c| {
            if unwind_at(c, 5) {
                return;
            }
            let v = (c.g[A0][0] as u32) ^ 0x5a5a_0000;
            answer(c, v);
        };
    }

    // --- WScriptFn_Crowd2dControl. -------------------------------------------------------------
    // Branches: defaults guard set / clear (static init), argc zero / negative / noncanonical
    // 64-bit positive and negative / 2..6 args; slots 0..4, declared int/float with int-to-float
    // conversion; handle -1 with the default object present or absent, lookups with a missing
    // section, empty entry and found object; modes bind / none / add / remove / unknown; whole
    // hidden result pointer (unaligned 4-byte offsets, noncanonical high word) and the 12-byte
    // result copy; unwinds at EA_MemCopy, BindInstanceFrame, Add and Remove.

    pair!(
        old_crowd2d,
        new_crowd2d,
        ssx3_ee::s10::f_00303ba0__generated,
        a_wscript_fn_crowd2d_control
    );

    #[test]
    fn wscript_fn_crowd2d_control_boundary() {
        fakes::boundary(old_crowd2d, new_crowd2d, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_3ba0);
            arm(c);
            let gp = GAME_GP;
            let unwind = match seed % 29 {
                0 => 1,
                4 => 2,
                8 => 3,
                12 => 4,
                _ => 0,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            let forced = unwind >= 2;
            c.bus
                .write32(gp + CROWD_GUARD_GP, if forced { 1 } else { seed % 2 });
            fill(c, &mut r, CROWD_DEFAULTS, 5);
            c.bus.write32(CROWD_DEFAULTS, u32::MAX);
            c.bus.write32(CROWD_DEFAULTS + 4, r.next_u32() % 5);
            c.bus.write32(CROWD_PARAM_TYPES, 0);
            c.bus.write32(CROWD_PARAM_TYPES + 4, 0);
            for i in 2..5 {
                c.bus.write32(CROWD_PARAM_TYPES + 4 * i, r.next_u32() % 3);
            }
            fill(c, &mut r, SCRIPT_NONE_RESULT, 3);
            let p = F + 0x2000;
            let q = F + 0x2100;
            let sets = F + 0x2200;
            let set = F + 0x2800;
            let entries = F + 0x2900;
            let obj = F + 0x3000;
            let world = F + 0x3800;
            let crowd = F + 0x4000;
            c.bus.write32(gp + CROWD_TABLES_GP, p);
            c.bus.write32(p, q);
            c.bus.write32(q + 8, sets);
            c.bus.write32(sets + 4 * 3, set);
            c.bus.write32(sets + 4 * 7, 0);
            c.bus.write32(set + 0x1c, entries);
            let found = ((obj >> 2) << 8) | (r.next_u32() & 0xff);
            c.bus.write32(
                entries + 4 * 5,
                if seed / 2 % 4 == 2 {
                    r.next_u32() & 0xff
                } else {
                    found
                },
            );
            c.bus.write32(gp + CROWD_WORLD_GP, world);
            c.bus.write32(
                world + CROWD_WORLD_SELF,
                if forced || seed % 9 != 4 { obj } else { 0 },
            );
            c.bus
                .write32(obj + CROWD_INSTANCE, (r.next_u32() & 0xffff_ff00) | 7);
            c.bus.write32(gp.wrapping_sub(CROWD_MAN_GP), crowd);
            let id = if forced {
                u32::MAX
            } else {
                match (seed / 2) % 4 {
                    0 => u32::MAX,
                    1 => (5 << 8) | 7,
                    _ => (5 << 8) | 3,
                }
            };
            let mode = if forced {
                match unwind {
                    2 => 0,
                    3 => 2,
                    _ => 3,
                }
            } else {
                match (seed / 8) % 5 {
                    4 => r.next_u32() % 16,
                    m => m,
                }
            };
            let args = F + 0x800;
            let extra = if forced { 0 } else { (seed / 3) % 5 };
            let mut given = vec![(0u32, id, 0u32), (1, mode, 0)];
            for _ in 0..extra {
                given.push((2 + r.next_u32() % 3, r.next_u32(), r.next_u32() % 3));
            }
            for (k, &(slot, val, ty)) in given.iter().enumerate() {
                let a = args + 16 * k as u32;
                c.bus.write32(a, slot);
                c.bus.write32(a + 4, val);
                c.bus.write32(a + 8, 0x5555);
                c.bus.write32(a + 0xc, ty);
            }
            let n = given.len() as u64;
            let argc = if forced {
                n
            } else {
                match seed % 11 {
                    0 => 0,
                    5 => sx(0xffff_fffe),
                    7 => (1u64 << 32) | (1 + (seed % 3) as u64),
                    8 => (0xffff_ffffu64 << 32) | (1 + (seed % 3) as u64),
                    _ => n,
                }
            };
            let dst = F + 0x4800 + 4 * (seed % 4);
            let high = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = high | dst as u64;
            c.g[A1][0] = argc;
            c.g[A2][0] = (if seed % 5 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | args as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- StreamFile_ClassifyChunk. -------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map and no skip). Branches: entry counts -1..5, key
    // matching the first, a later or no entry; masks all / some / no bits; result word random;
    // input high register bits ignored; v0 sign-extended result or -2; return pc.

    pair!(
        old_stream,
        new_stream,
        ssx3_ee::s14::f_003dfe88__generated,
        a_stream_file_classify_chunk
    );

    #[test]
    fn stream_file_classify_chunk_boundary() {
        fakes::boundary_mapped(
            old_stream,
            new_stream,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003d_fe88);
                let this = F + 0x1000;
                let key_at = F + 0x1100;
                let entries = F + 0x1200;
                // F + 0x1000 .. F + 0x1300, inside the private fixture range.
                let n = (seed % 7) as i32 - 1;
                c.bus.write32(this + SFC_COUNT, n as u32);
                c.bus.write32(this + SFC_ENTRIES, entries);
                let key = r.next_u32();
                c.bus.write32(key_at, key);
                let hit = if n > 0 && seed % 3 != 0 {
                    (r.next_u32() % n as u32) as i32
                } else {
                    -1
                };
                for i in 0..6u32 {
                    let e = entries + SFC_ENTRY_SIZE * i;
                    let mask = [u32::MAX, 0xffff_0000, 0xff, 0][(r.next_u32() % 4) as usize];
                    let value = if i as i32 == hit {
                        key & mask
                    } else {
                        (key & mask) ^ (1 + r.next_u32() % 0xff)
                    };
                    c.bus.write32(e, mask);
                    c.bus.write32(e + SFC_ENTRY_VALUE, value);
                    c.bus.write32(e + SFC_ENTRY_RESULT, r.next_u32());
                }
                let hi0 = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi1 = if seed % 5 == 0 {
                    0xffff_ffff_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi0 | this as u64;
                c.g[A1][0] = hi1 | key_at as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_ResetGrindOrientation. ----------------------------------------------------------
    // Branches: grind side zero (early return v0 = 0), nonzero; main state 0 (with side 3 / 4 /
    // other), 1 (side 3 / 4 / other), 2..5 (second GetMainState nonzero, no play); both
    // quarter-turn .lit4 angles; axis quad copy to the callee frame; Math_SinCos folded to the
    // pure core (old records dropped); identity root rotation, heading quadword (random identity
    // and up-axis fixtures); v0 from Rider_EmptyStanceHook; unwinds at GetMainState,
    // RotateAroundAxis, RotateRoots, Play and EmptyStanceHook.

    pair!(
        old_rider,
        new_rider,
        ssx3_ee::s00::f_00115640__generated,
        a_rider_reset_grind_orientation
    );

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0031_be50 {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn rider_reset_grind_orientation_boundary() {
        fakes::boundary_mapped(
            old_rider,
            new_rider,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_5640);
                arm(c);
                let gp = GAME_GP;
                c.g[GP][0] = gp as u64;
                for i in 0..0x100u32 {
                    c.bus
                        .write32(STACK.wrapping_sub(0x400).wrapping_add(4 * i), 0);
                }
                // Math_SinCos .lit4 constants (real values) and the quarter-turn angles.
                c.bus.write32(gp.wrapping_sub(0x2ec0), 0x3f22_f983);
                c.bus.write32(gp.wrapping_sub(0x2ebc), 0x3fc9_0fdb);
                c.bus.write32(gp.wrapping_sub(0x2eb8), 0x3638_ef1f);
                c.bus.write32(gp.wrapping_sub(0x2eb4), 0xb950_0d03);
                c.bus.write32(gp.wrapping_sub(0x2eb0), 0x3c08_8889);
                c.bus.write32(gp.wrapping_sub(0x2eac), 0xbe2a_aaab);
                c.bus
                    .write32(gp.wrapping_sub(RGO_QUARTER_TURN_GP), 0x3fc9_0fdb);
                c.bus
                    .write32(gp.wrapping_sub(RGO_NEG_QUARTER_TURN_GP), 0xbfc9_0fdb);
                for i in 0..4u32 {
                    c.bus.write32(RGO_IDENTITY + 4 * i, r.next_u32());
                }
                for i in 0..3u32 {
                    c.bus.write32(RGO_UP + 4 * i, r.f32(2.0));
                }
                let rider = F + 0x10_000;
                let ctrl = F + 0x11_000;
                let state = F + 0x12_000;
                let unwind = match seed % 20 {
                    0 => 1,
                    4 => 2,
                    8 => 3,
                    12 => 4,
                    16 => 5,
                    _ => 0,
                };
                c.bus.write32(CFG_UNWIND, unwind);
                let (side, main_state) = match unwind {
                    1 => (1u32, 2u32),
                    2 | 3 => (3, 0),
                    4 => (1, 1),
                    5 => (1, 2),
                    _ => {
                        let main_state = match seed % 3 {
                            0 => 0,
                            1 => 1,
                            _ => 2 + r.next_u32() % 4,
                        };
                        let side = match (seed / 3) % 5 {
                            0 => 0,
                            1 | 2 => 3,
                            3 => 4,
                            _ => 1 + r.next_u32() % 8,
                        };
                        (side, main_state)
                    }
                };
                c.bus.write32(CFG_MAIN_STATE, main_state);
                fill(c, &mut r, ctrl, 0x80 / 4);
                c.bus.write32(rider + RGO_GRIND_SIDE, side);
                c.bus.write32(rider + RGO_ANIM, ctrl);
                c.bus.write32(rider + 0x77c, state);
                for i in 0..4u32 {
                    c.bus.write32(rider + RGO_AXIS + 4 * i, r.f32(2.0));
                }
                c.g[A0][0] = (if seed % 7 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | rider as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            drop_sin_cos,
            &[],
        );
    }

    // --- WorldObjFactory_Object. ---------------------------------------------------------------
    // Branches: defaults guard set / clear (init preserving the tag word), count zero / negative /
    // noncanonical 64-bit / 1..4 args, slots 0..3 with int/float conversions; handle -1 default
    // object present or absent and lookups with a missing section, empty entry or found object;
    // no node or a node whose AttachModifier returns zero (create: alloc + ctor with t0
    // force-visible journal) or non-zero (kept); 4-word block journal; unwinds at EA_MemCopy,
    // AttachModifier, alloc and ctor; hidden result pointer unaligned 4-byte offsets / high word.

    pair!(
        old_world_obj,
        new_world_obj,
        ssx3_ee::s10::f_002fc0d0__generated,
        a_world_obj_factory_object
    );

    #[test]
    fn world_obj_factory_object_boundary() {
        fakes::boundary(old_world_obj, new_world_obj, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_c0d0);
            arm(c);
            c.g[GP][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | GAME_GP as u64
            } else {
                GAME_GP as u64
            };
            let unwind = match seed % 23 {
                0 => 1,
                3 => 2,
                6 => 3,
                9 => 4,
                _ => 0,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            c.bus.write32(CFG_ATTACH, if seed % 4 == 1 { 1 } else { 0 });
            let forced = unwind >= 2;
            let ready = if forced { 1 } else { (seed % 4 != 0) as u32 };
            c.bus.write32(GAME_GP + WOF_GUARD_GP, ready);
            fill(c, &mut r, WOF_DEFAULTS, 4);
            if forced || (ready != 0 && seed % 3 == 0) {
                c.bus.write32(WOF_DEFAULTS, u32::MAX);
            }
            for i in 0..4 {
                c.bus.write32(WOF_PARAM_KINDS + 4 * i, r.next_u32() % 4);
            }
            let p = F + 0x9000;
            let q = F + 0x9080;
            let table = F + 0x9200;
            let section = F + 0x9300;
            let entries = F + 0x9400;
            let world = F + 0x9a00;
            let node = F + 0x9c00;
            let objs = F + 0xa000;
            let params = F + 0x8000;
            let res_slot = F + 0x8100;
            let has_node = if forced {
                unwind == 2
            } else {
                (seed / 4) % 3 == 0
            };
            c.bus.write32(GAME_GP + WOF_TABLES_GP, p);
            c.bus.write32(p, q);
            c.bus.write32(q + 8, table);
            for i in 0..4u32 {
                c.bus
                    .write32(table + 4 * i, if i == 3 { 0 } else { section });
                let obj = objs + 0x100 * i;
                c.bus.write32(
                    entries + 4 * i,
                    if i == 3 {
                        r.next_u32() & 0xff
                    } else {
                        ((obj >> 2) << 8) | (r.next_u32() & 0xff)
                    },
                );
                fill(c, &mut r, obj, 0x10);
                c.bus.write32(obj + 8, r.next_u32() | 0x100);
                c.bus
                    .write32(obj + WOF_OBJECT_NODE, if has_node { node } else { 0 });
            }
            c.bus.write32(section + 0x1c, entries);
            c.bus.write32(GAME_GP + WOF_WORLD_GP, world);
            c.bus.write32(
                world + WOF_WORLD_SELF,
                if forced {
                    objs + 0x100
                } else if seed % 7 == 0 {
                    0
                } else {
                    objs + 0x100
                },
            );
            fill(c, &mut r, node, 0x20);
            fill(c, &mut r, SCRIPT_NONE_RESULT, 3);
            let count = if forced {
                0
            } else {
                match seed % 11 {
                    0 => 0xffff_ffff_ffff_ffffu64,
                    1 => 0,
                    5 => (1u64 << 32) | 1,
                    6 => (0xffff_ffffu64 << 32) | 2,
                    _ => (seed % 5) as u64,
                }
            };
            for i in 0..4u32 {
                let p = params + 0x10 * i;
                let slot = r.next_u32() % 4;
                let value = if slot == 0 {
                    match r.next_u32() % 4 {
                        0 => u32::MAX,
                        _ => (r.next_u32() % 4) | ((r.next_u32() % 4) << 8),
                    }
                } else {
                    r.next_u32()
                };
                c.bus.write32(p, slot);
                c.bus.write32(p + 4, value);
                c.bus.write32(p + 8, r.next_u32());
                c.bus.write32(p + 0xc, r.next_u32() % 4);
            }
            let dst = res_slot + 4 * (seed % 4);
            let high = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = high | dst as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = (if seed % 6 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | params as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- WScriptFn_AddUVScrollModifier. --------------------------------------------------------
    // Branches: defaults guard set / clear (static init from the 1/60 literal slot), argc zero /
    // negative / noncanonical 64-bit positive and negative / 1..4 args, slots 0..12 with
    // int/float conversions; handle -1, missing section, empty entry, found object; no model
    // instance; instance with virtual check target FAKE (passes -> 13-word block journal, add
    // modifier) or RiderIface_HasVisited 0x1406c0 (returns 0); result copy; unwinds at
    // EA_MemCopy and ModObj_AddUVScrollModifier.

    pair!(
        old_uvscroll,
        new_uvscroll,
        ssx3_ee::s10::f_002fe2c0__generated,
        a_wscript_fn_add_uv_scroll_modifier
    );

    #[test]
    fn wscript_fn_add_uv_scroll_modifier_boundary() {
        fakes::boundary(old_uvscroll, new_uvscroll, 200, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_e2c0);
            arm(c);
            c.g[GP][0] = GAME_GP as u64;
            let unwind = match seed % 23 {
                0 => 1,
                5 => 2,
                _ => 0,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            let forced = unwind == 2;
            let result_slot = F + 0xc100 + 4 * (seed % 4);
            let args = F + 0xc000;
            let world = F + 0xc800;
            let obj = F + 0xc900;
            let inst = F + 0xca00;
            let vt = F + 0xcb00;
            let table = F + 0xd000;
            c.bus.write32(
                GAME_GP + WSUV_GUARD_GP,
                if forced { 1 } else { (seed % 3 == 0) as u32 },
            );
            fill(c, &mut r, WSUV_DEFAULTS, 13);
            c.bus.write32(WSUV_DEFAULTS, u32::MAX);
            fill(c, &mut r, SCRIPT_NONE_RESULT, 3);
            for i in 0..13u32 {
                let t = if i == 0 { 1 } else { r.next_u32() % 4 };
                c.bus.write32(WSUV_PARAM_TYPES + 4 * i, t);
            }
            let n_full = if forced {
                0
            } else {
                match seed % 12 {
                    0 => 0,
                    1 => {
                        let k = -((r.next_u32() % 3) as i32) - 1;
                        sx(k as u32)
                    }
                    2 => (0xffff_ffffu64 << 32) | 1,
                    3 => (1u64 << 32) | 2,
                    _ => (1 + r.next_u32() % 4) as u64,
                }
            };
            let id = if forced {
                None
            } else {
                match (seed / 2) % 5 {
                    0 => None,
                    1 => Some((r.next_u32() % 4) << 8),
                    2 => Some(((r.next_u32() % 4) << 8) | 1),
                    _ => Some(((1 + r.next_u32() % 3) << 8) | (1 + r.next_u32() % 3)),
                }
            };
            for k in 0..4u32 {
                let a = args + 16 * k;
                let idx = if k == 0 && id.is_some() {
                    0
                } else {
                    1 + r.next_u32() % 12
                };
                c.bus.write32(a, idx);
                c.bus.write32(
                    a + 4,
                    if idx == 0 {
                        id.unwrap_or(u32::MAX)
                    } else {
                        r.next_u32()
                    },
                );
                c.bus.write32(a + 8, r.next_u32());
                c.bus.write32(a + 0xc, r.next_u32() % 4);
            }
            c.bus.write32(GAME_GP + WSUV_WORLD_GP, world);
            c.bus.write32(world + WSUV_WORLD_SELF, obj);
            c.bus.write32(GAME_GP + WSUV_TABLES_GP, table);
            c.bus.write32(table, table + 0x100);
            c.bus.write32(table + 0x108, table + 0x200);
            for j in 0..4u32 {
                let slot = if j == 0 { 0 } else { table + 0x300 + 0x10 * j };
                c.bus.write32(table + 0x200 + 4 * j, slot);
                if slot != 0 {
                    c.bus.write32(slot + 0x1c, table + 0x400);
                }
            }
            for k in 0..4u32 {
                let handle = if k == 0 {
                    0x12
                } else {
                    ((obj >> 2) << 8) | (r.next_u32() & 0xff)
                };
                c.bus.write32(table + 0x400 + 4 * k, handle);
            }
            c.bus
                .write32(obj + 0xc, if forced || seed % 7 != 0 { inst } else { 0 });
            c.bus.write32(inst + 0xc, vt);
            c.bus.write16(vt + 0x80, ((r.next_u32() % 4) * 4) as u16);
            c.bus.write32(
                vt + 0x84,
                if forced || seed % 4 != 1 {
                    fakes::FAKE
                } else {
                    0x0014_06c0
                },
            );
            let high = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = high | result_slot as u64;
            c.g[A1][0] = n_full;
            c.g[A2][0] = (if seed % 6 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | args as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }
}

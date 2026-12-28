//! `seg_1fbe38_6` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-6`): the counter, floating and boost world-object factories and the
//! fence / rider-position script modifiers, in list order.
//!
//! The script manager is read typed (`ssx3_game_base::wscript_state`). The world-cache tag tables,
//! app/game/AI/rider chain, instance records, active nodes and their v-tables, the `gp`-relative
//! init flags and type tables, the static parameter templates, `luno_gLunoNil` and the
//! `gp`-relative floating scalar stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls to code that is still register-level stay `call_full`
//! calls by address with whole 64-bit argument lanes, and the two object factories' v-table queries
//! use the slot's signed halfword `this` adjustment. Each factory writes its filled parameter block
//! into the stack scratch buffer handed to the attach/constructor callees (a one-call scratch
//! buffer inside the old frame size).
//!
//! Floats: the parameter loop's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`),
//! matching the old bits. The rider-position modifer's VU matrix/vector product and sum keep the
//! old VU0 `mula` / `madda` / `madda` / `madd` and `add` order through [`VuF32`], and publish the
//! final VF3..VF8, VF12 and ACC leftovers the old body leaves (via `vu0_scratch`) before the
//! position-modifier call. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers, stale argument registers for callees that ignore them, FPU scratch
//! leftovers, and event back-edge delivery timing (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due). Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::wscript_inst;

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

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const ATTACH_MODIFIER: u32 = 0x002f_ae38;
const COUNTER_CTOR: u32 = 0x0034_3768;
const FLOATING_CTOR: u32 = 0x0034_ec58;
const BOOST_CTOR: u32 = 0x0034_1388;
const MOD_OBJ_ADD_POSITION: u32 = 0x0035_58b8;

// --- Guest data, templates and named offsets. --------------------------------------------------

/// `gp + 0xce8`: `cWScriptMan*` (read typed; the fixtures write it and its `Inst`).
#[cfg(test)]
const GP_MANAGER: u32 = 0xce8;
const GP_APP: u32 = 0x848;
const GP_FLOAT_SCALAR: u32 = 0x3394;
const GP_COUNTER_FLAG: u32 = 0x24e0;
const GP_FLOATING_FLAG: u32 = 0x24e4;
const GP_BOOST_FLAG: u32 = 0x24ec;
const GP_FENCE_FLAG: u32 = 0x2504;
const GP_ADDPOS_FLAG: u32 = 0x2518;
const GP_COUNTER_TYPES: u32 = 0xaf0;

#[cfg(test)]
const MANAGER_INSTANCE: u32 = 0x290;
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;

const COUNTER_TEMPLATE: u32 = 0x004f_b468;
const FLOATING_TEMPLATE: u32 = 0x004f_b478;
const BOOST_TEMPLATE: u32 = 0x004f_b4c8;
const FENCE_TEMPLATE: u32 = 0x004f_b5b0;
const ADDPOS_TEMPLATE: u32 = 0x004f_b720;
const FLOATING_TYPES: u32 = 0x0044_5f28;
const BOOST_TYPES: u32 = 0x0044_5f70;
const FENCE_TYPES: u32 = 0x0044_6028;
const ADDPOS_TYPES: u32 = 0x0044_6190;
const LUNO_NIL: u32 = 0x004c_9098;

const APP_GAME: u32 = 0x84;
const RIDER_BEING: u32 = 0x6c0;
const BEING_QUERY_SLOT: u32 = 0x28;
const BEING_TRANSFORM_SLOT: u32 = 0x30;
const NODE_QUERY_SLOT: u32 = 0x80;
const NODE_MOVABLE_SLOT: u32 = 0x84;

/// A factory node's attach type, allocation size and name, constructor and whether the
/// constructor takes the extra `8` argument (`WorldObjFactory_Boost`).
struct NodeSite {
    flag: u64,
    size: u64,
    name: u64,
    ctor: u32,
    five_args: bool,
}

const COUNTER_NODE: NodeSite = NodeSite {
    flag: 7,
    size: 0x24,
    name: 0x004a_3be8,
    ctor: COUNTER_CTOR,
    five_args: false,
};

const FLOATING_NODE: NodeSite = NodeSite {
    flag: 0xe,
    size: 0x7c,
    name: 0x0048_9698,
    ctor: FLOATING_CTOR,
    five_args: false,
};

const BOOST_NODE: NodeSite = NodeSite {
    flag: 8,
    size: 0x50,
    name: 0x004a_3bf0,
    ctor: BOOST_CTOR,
    five_args: true,
};

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

fn vec4(v: [VuF32; 4]) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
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

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old unaligned 8-byte store followed
/// by the 32-bit store of the third word.
fn write_nil(c: &mut Cpu, sret: u32) {
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(LUNO_NIL.wrapping_add(i as u32));
    }
    for (i, &b) in bytes[..8].iter().enumerate() {
        c.bus.write8(sret.wrapping_add(i as u32), b);
    }
    let w = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    c.sw(sret.wrapping_add(8), w as u64);
}

/// Resolve a script instance id (`0xffffffff`: the manager's current instance) through the
/// world-cache tag tables; the result is the instance record pointer or 0.
fn lookup_instance(c: &mut Cpu, id: u32) -> u32 {
    if id == 0xffff_ffff {
        return wscript_inst(c);
    }
    find_instance(c, id)
}

/// Store `buf[0] = -1`, copy the static template into the stack buffer with the old `memcpy`
/// call, and return the template words as Rust state (the buffer receives them too so a legacy
/// callee sees the real block).
fn copy_template(c: &mut Cpu, template: u32, buf: u32, len: u32, block: &mut [u32]) -> R<()> {
    c.sw(buf, 0xffff_ffff);
    call_full(
        c,
        MEM_COPY,
        [sx(buf), sx(template), len as u64, 0, 0, 0, 0, 0],
    )?;
    for (i, word) in block.iter_mut().enumerate() {
        let w = rd32(c, template.wrapping_add(4 * i as u32));
        *word = w;
        c.sw(buf.wrapping_add(4 * i as u32), w as u64);
    }
    Ok(())
}

/// The factory parameter loop: each `(index, raw, kind)` record at `params` (16 bytes) stores
/// its value into `block[index]` and the stack buffer, converting with `cvt.s.w` when the type
/// table expects a float and the record's kind differs.
fn fill_params(
    c: &mut Cpu,
    table: u32,
    buf: u32,
    block: &mut [u32],
    count: u64,
    params: u64,
    head: u32,
) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut rec = params as u32;
    loop {
        let index = rd32(c, rec);
        let kind = rd32(c, rec.wrapping_add(0x0c));
        let expected = rd32(c, table.wrapping_add(index.wrapping_shl(2)));
        let raw = rd32(c, rec.wrapping_add(0x04));
        let bits = if kind == expected || expected != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        if (index as usize) < block.len() {
            block[index as usize] = bits;
            c.sw(buf.wrapping_add(index.wrapping_shl(2)), bits as u64);
        } else {
            (c.hooks.fatal)(c, head, "wscript argument index outside the bind block");
            return;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        if remaining == 0 {
            break;
        }
        rec = rec.wrapping_add(0x10);
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// The attach-or-allocate tail shared by the three world-object factories.
fn attach_or_alloc(c: &mut Cpu, obj: u32, buf: u32, node: &NodeSite) -> R<()> {
    if obj == 0 {
        return Ok(());
    }
    let active = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
    if active != 0 {
        let attached = call_full(
            c,
            ATTACH_MODIFIER,
            [sx(active), node.flag, sx(buf), 0, 0, 0, 0, 0],
        )?;
        if attached != 0 {
            return Ok(());
        }
    }
    let alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [node.size, node.name, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    if node.five_args {
        call_full(c, node.ctor, [alloc, 1, 8, sx(obj), sx(buf), 0, 0, 0])?;
    } else {
        call_full(c, node.ctor, [alloc, 1, sx(obj), sx(buf), 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- WorldObjFactory_Counter (0x2fb8d0). -------------------------------------------------------

/// `Result* WorldObjFactory_Counter(Result* out, int n, Arg* params)` (0x2fb8d0): initialise the
/// 12-byte counter template once (`gp+0x24e0`), copy it into the stack block, fill the block
/// from the script arguments (type table at `gp+0xaf0`), resolve the target instance by the id
/// in the block, attach a counter node (type 7) or allocate one (0x24 bytes, constructor
/// 0x343768), then copy `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn world_obj_factory_counter(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(GP_COUNTER_FLAG);
        if rd32(c, flag) == 0 {
            c.sw(COUNTER_TEMPLATE, 0xffff_ffff);
            c.sw(COUNTER_TEMPLATE.wrapping_add(4), 3);
            c.sw(flag, 1);
        }
        let mut block = [0u32; 3];
        copy_template(c, COUNTER_TEMPLATE, buf, 0x0c, &mut block)?;
        fill_params(
            c,
            gp.wrapping_add(GP_COUNTER_TYPES),
            buf,
            &mut block,
            count,
            params,
            0x002f_b968,
        );
        let obj = lookup_instance(c, block[0]);
        attach_or_alloc(c, obj, buf, &COUNTER_NODE)?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_Floating (0x2fbab0). ------------------------------------------------------

/// `Result* WorldObjFactory_Floating(Result* out, int n, Arg* params)` (0x2fbab0): initialise
/// the 32-byte floating template once (`gp+0x24e4`; the force scale comes from `gp-0x3394`),
/// copy it into the stack block, fill from the script arguments (type table `0x445f28`), resolve
/// the instance and attach a floating node (type 0xe) or allocate one (0x7c bytes, constructor
/// 0x34ec58), then copy `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn world_obj_factory_floating(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(GP_FLOATING_FLAG);
        if rd32(c, flag) == 0 {
            c.sw(FLOATING_TEMPLATE, 0xffff_ffff);
            c.sw(FLOATING_TEMPLATE.wrapping_add(4), 0x4120_0000);
            c.sw(FLOATING_TEMPLATE.wrapping_add(8), 0x4120_0000);
            c.sw(FLOATING_TEMPLATE.wrapping_add(0x0c), 0x4220_0000);
            c.sw(FLOATING_TEMPLATE.wrapping_add(0x10), 0x4120_0000);
            let scalar = rd32(c, gp.wrapping_sub(GP_FLOAT_SCALAR));
            c.sw(FLOATING_TEMPLATE.wrapping_add(0x14), scalar as u64);
            c.sw(FLOATING_TEMPLATE.wrapping_add(0x18), 0x4120_0000);
            c.sw(flag, 1);
        }
        let mut block = [0u32; 8];
        copy_template(c, FLOATING_TEMPLATE, buf, 0x20, &mut block)?;
        fill_params(
            c,
            FLOATING_TYPES,
            buf,
            &mut block,
            count,
            params,
            0x002f_bb70,
        );
        let obj = lookup_instance(c, block[0]);
        attach_or_alloc(c, obj, buf, &FLOATING_NODE)?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_Boost (0x2fbec8). ---------------------------------------------------------

/// `Result* WorldObjFactory_Boost(Result* out, int n, Arg* params)` (0x2fbec8): initialise the
/// 36-byte boost template once (`gp+0x24ec`), copy it into the stack block, fill from the
/// script arguments (type table `0x445f70`), resolve the instance and attach a boost node
/// (type 8) or allocate one (0x50 bytes, constructor 0x341388 with the extra argument 8 and the
/// block in `t0`), then copy `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn world_obj_factory_boost(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xa0, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(GP_BOOST_FLAG);
        if rd32(c, flag) == 0 {
            c.sw(BOOST_TEMPLATE, 0xffff_ffff);
            c.sw(BOOST_TEMPLATE.wrapping_add(4), 0);
            c.sw(BOOST_TEMPLATE.wrapping_add(8), 0x3f80_0000);
            c.sw(BOOST_TEMPLATE.wrapping_add(0x0c), 0);
            c.sw(BOOST_TEMPLATE.wrapping_add(0x10), 0x3f80_0000);
            c.sw(BOOST_TEMPLATE.wrapping_add(0x14), 0);
            c.sw(BOOST_TEMPLATE.wrapping_add(0x18), 0x3f80_0000);
            c.sw(BOOST_TEMPLATE.wrapping_add(0x1c), 0);
            c.sw(flag, 1);
        }
        let mut block = [0u32; 9];
        copy_template(c, BOOST_TEMPLATE, buf, 0x24, &mut block)?;
        fill_params(c, BOOST_TYPES, buf, &mut block, count, params, 0x002f_bf88);
        let obj = lookup_instance(c, block[0]);
        attach_or_alloc(c, obj, buf, &BOOST_NODE)?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_Modifier9 (0x2fcc20). -----------------------------------------------------------

/// `Result* WScriptFn_Modifier9(Result* out, int n, Arg* params)` (0x2fcc20): initialise the
/// 16-byte fence template once (`gp+0x2504`), copy it into the stack block, fill from the
/// script arguments (type table `0x446028`), resolve the instance and, when it has an active
/// node, offer the block to `WorldObjFactory_AttachModifier` (type 9); then copy
/// `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn wscript_fn_modifier9(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(GP_FENCE_FLAG);
        if rd32(c, flag) == 0 {
            c.sw(FENCE_TEMPLATE, 0xffff_ffff);
            c.sw(FENCE_TEMPLATE.wrapping_add(4), 0);
            c.sw(FENCE_TEMPLATE.wrapping_add(8), 0x3f00_0000);
            c.sw(flag, 1);
        }
        let mut block = [0u32; 4];
        copy_template(c, FENCE_TEMPLATE, buf, 0x10, &mut block)?;
        fill_params(c, FENCE_TYPES, buf, &mut block, count, params, 0x002f_ccc8);
        let obj = lookup_instance(c, block[0]);
        if obj != 0 {
            let active = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            if active != 0 {
                call_full(c, ATTACH_MODIFIER, [sx(active), 9, sx(buf), 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddPositionModifier (0x2fd758). -------------------------------------------------

/// `Result* WScriptFn_AddPositionModifier(Result* out, int n, Arg* params)` (0x2fd758):
/// initialise the 24-byte rider-position template once (`gp+0x2518`), copy it into the stack
/// block, fill from the script arguments (type table `0x446190`), resolve the instance, ask its
/// active node whether it is movable, and when the record's being is not `-1`, query the
/// being's position and transform matrices through its v-table, rotate the record's offset with
/// the old VU0 multiply/add order, and call `ModObj_AddPositionModifier(node, position)`; then
/// copy `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn wscript_fn_add_position_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xc0, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(GP_ADDPOS_FLAG);
        if rd32(c, flag) == 0 {
            c.sw(ADDPOS_TEMPLATE, 0xffff_ffff);
            c.sw(ADDPOS_TEMPLATE.wrapping_add(4), 0xffff_ffff);
            c.sw(ADDPOS_TEMPLATE.wrapping_add(8), 0);
            c.sw(ADDPOS_TEMPLATE.wrapping_add(0x0c), 0);
            c.sw(ADDPOS_TEMPLATE.wrapping_add(0x10), 0);
            c.sw(flag, 1);
        }
        let mut block = [0u32; 6];
        copy_template(c, ADDPOS_TEMPLATE, buf, 0x18, &mut block)?;
        fill_params(c, ADDPOS_TYPES, buf, &mut block, count, params, 0x002f_d800);
        let obj = lookup_instance(c, block[0]);
        let active = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
        if active != 0 {
            let vt = rd32(c, active.wrapping_add(NODE_VTABLE));
            let delta = c.lh(vt.wrapping_add(NODE_QUERY_SLOT)) as u32;
            let target = rd32(c, vt.wrapping_add(NODE_MOVABLE_SLOT));
            let this = sx(active.wrapping_add(delta));
            let movable = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])? != 0;
            if movable {
                let being = rd32(c, buf.wrapping_add(4));
                let app = rd32(c, gp.wrapping_sub(GP_APP));
                if being != 0xffff_ffff {
                    let game = rd32(c, app.wrapping_add(APP_GAME));
                    let ai = game_ai(c, game);
                    let rider = ai_rider(c, ai, being);
                    let being_obj = if rider == 0 {
                        0
                    } else {
                        rider.wrapping_add(RIDER_BEING)
                    };
                    let rvt = rd32(c, being_obj);
                    let pdelta = c.lh(rvt.wrapping_add(BEING_QUERY_SLOT)) as u32;
                    let ptarget = rd32(c, rvt.wrapping_add(BEING_QUERY_SLOT + 4));
                    let pthis = sx(being_obj.wrapping_add(pdelta));
                    let pos_ptr_full = call_full(c, ptarget, [pthis, 0, 0, 0, 0, 0, 0, 0])?;
                    let pos_ptr = pos_ptr_full as u32;
                    let pos = c.peek_at(&[pos_ptr], |c| rdq(c, pos_ptr));

                    let app2 = rd32(c, gp.wrapping_sub(GP_APP));
                    let game2 = rd32(c, app2.wrapping_add(APP_GAME));
                    let ai2 = game_ai(c, game2);
                    let being2 = rd32(c, buf.wrapping_add(4));
                    let rider2 = ai_rider(c, ai2, being2);
                    let being_obj2 = if rider2 == 0 {
                        0
                    } else {
                        rider2.wrapping_add(RIDER_BEING)
                    };
                    let rvt2 = rd32(c, being_obj2);
                    let xdelta = c.lh(rvt2.wrapping_add(BEING_TRANSFORM_SLOT)) as u32;
                    let xtarget = rd32(c, rvt2.wrapping_add(BEING_TRANSFORM_SLOT + 4));
                    let xthis = sx(being_obj2.wrapping_add(xdelta));
                    let xform_ptr_full = call_full(c, xtarget, [xthis, 0, 0, 0, 0, 0, 0, 0])?;
                    let xform_ptr = xform_ptr_full as u32;
                    let rows: [[VuF32; 4]; 4] = c.peek_at(&[xform_ptr], |c| {
                        std::array::from_fn(|k| rdq(c, xform_ptr.wrapping_add(0x10 * k as u32)))
                    });
                    let off = [
                        VuF32(rd32(c, buf.wrapping_add(8))),
                        VuF32(rd32(c, buf.wrapping_add(0x0c))),
                        VuF32(rd32(c, buf.wrapping_add(0x10))),
                        VuF32::ZERO,
                    ];
                    let acc0: [VuF32; 4] = std::array::from_fn(|l| rows[0][l] * off[0]);
                    let acc1: [VuF32; 4] =
                        std::array::from_fn(|l| VuF32::madd(acc0[l], rows[1][l], off[1]));
                    let acc2: [VuF32; 4] =
                        std::array::from_fn(|l| VuF32::madd(acc1[l], rows[2][l], off[2]));
                    let rotated: [VuF32; 4] =
                        std::array::from_fn(|l| VuF32::madd(acc2[l], rows[3][l], off[3]));
                    let final_pos: [VuF32; 4] = std::array::from_fn(|l| pos[l] + rotated[l]);

                    // The old body's VU0 scratch leftovers before the modifier call.
                    vu0_scratch::set_vf(c, 3, 0b1111, vec4(pos));
                    vu0_scratch::set_vf(c, 4, 0b1111, vec4(rotated));
                    vu0_scratch::set_vf(c, 5, 0b1111, vec4(final_pos));
                    vu0_scratch::set_vf(c, 6, 0b1111, vec4(rows[2]));
                    vu0_scratch::set_vf(c, 7, 0b1111, vec4(rows[3]));
                    vu0_scratch::set_vf(c, 8, 0b1111, vec4(off));
                    vu0_scratch::set_vf(c, 12, 0b1111, vec4(rotated));
                    vu0_scratch::set_acc(c, 0b1111, vec4(acc2));

                    let pos_buf = frame.wrapping_add(0x30);
                    wrq(c, pos_buf, final_pos);
                    call_full(
                        c,
                        MOD_OBJ_ADD_POSITION,
                        [sx(active), sx(pos_buf), 0, 0, 0, 0, 0, 0],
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

fn a_world_obj_factory_counter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_counter(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_floating(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_floating(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_boost(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_boost(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_modifier9(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_modifier9(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_add_position_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_position_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_b8d0,
        a_world_obj_factory_counter,
        "WorldObjFactory_Counter",
    ),
    (
        0x002f_bab0,
        a_world_obj_factory_floating,
        "WorldObjFactory_Floating",
    ),
    (
        0x002f_bec8,
        a_world_obj_factory_boost,
        "WorldObjFactory_Boost",
    ),
    (0x002f_cc20, a_wscript_fn_modifier9, "WScriptFn_Modifier9"),
    (
        0x002f_d758,
        a_wscript_fn_add_position_modifier,
        "WScriptFn_AddPositionModifier",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    const GP_TAG_ROOT: u32 = 0x16c8;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_MODULE_AI: u32 = 0x0c;
    const AI_RIDERS: u32 = 0x28;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, LiveQuads, Rng, fill, hold_live, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_6`).
    const GATE: u32 = DATA + 0x44d0;
    const MAGIC: u32 = 0x5e31_000b;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const OUT: u32 = FX + 0x100;
    const PARAMS: u32 = FX + 0x1000;
    const JOURNAL_ATTACH: u32 = FX + 0x2000;
    const JOURNAL_CTOR: u32 = FX + 0x2100;
    const JOURNAL_POS: u32 = FX + 0x2200;
    const CONTROL: u32 = FX + 0x3000;
    const CTRL_ATTACH_RET: u32 = CONTROL + 0x00;
    const CTRL_QUERY: u32 = CONTROL + 0x08;
    const CTRL_ALLOC_RET: u32 = CONTROL + 0x10;
    const CTRL_POS_PTR: u32 = CONTROL + 0x14;
    const CTRL_XFORM_PTR: u32 = CONTROL + 0x18;
    const MANAGER: u32 = FX + 0x4000;
    const OBJECT: u32 = FX + 0x5000;
    const ACTIVE: u32 = FX + 0x5100;
    const VT: u32 = FX + 0x5200;
    const RIDER_VT: u32 = FX + 0x5400;
    const TAGS: u32 = FX + 0x6000;
    const TAGS_TABLE: u32 = FX + 0x6040;
    const SECTIONS: u32 = FX + 0x6100;
    const SECTION: u32 = FX + 0x6600;
    const TAG_ENTRIES: u32 = FX + 0x6700;
    const APP: u32 = FX + 0x7000;
    const GAME: u32 = FX + 0x7100;
    const AI: u32 = FX + 0x7200;
    const RIDER: u32 = FX + 0x7400;
    const POS: u32 = FX + 0x7d00;
    const XFORM: u32 = FX + 0x7e00;
    const RESULT: u32 = FX + 0x3_f000;

    /// Virtual-call targets: real functions whose override slots we hook while our gate is on.
    const VIRTUAL_QUERY_TARGET: u32 = 0x002f_b8d0;
    const VIRTUAL_POS_TARGET: u32 = 0x002f_bab0;
    const VIRTUAL_XFORM_TARGET: u32 = 0x002f_bec8;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn params_high(seed: u32) -> u64 {
        if seed % 5 == 0 {
            0x0000_beef_0000_0000
        } else {
            0
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn fake_memcpy(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_attach(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_attach),
                ssx3_ee::s10::f_002fae38__generated,
            );
        }
        let ty = c.g[A1][0] as u32;
        let buf = c.g[A2][0] as u32;
        let words = match ty {
            7 => 3,
            0xe => 8,
            8 => 9,
            9 => 4,
            _ => 0,
        };
        for i in 0..words {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_ATTACH.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = c.bus.read64(CTRL_ATTACH_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ret = c.bus.read32(CTRL_ALLOC_RET);
        c.g[V0][0] = sx(ret);
        c.pc = c.g[RA][0] as u32;
    }

    fn journal_words(c: &mut Cpu, src: u32, dst: u32, words: u32) {
        for i in 0..words {
            let w = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(dst.wrapping_add(4 * i), w);
        }
    }

    fn fake_counter_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_counter_ctor),
                ssx3_ee::s11::f_00343768__generated,
            );
        }
        let buf = c.g[A3][0] as u32;
        journal_words(c, buf, JOURNAL_CTOR, 3);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_floating_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_floating_ctor),
                ssx3_ee::s11::f_0034ec58__generated,
            );
        }
        let buf = c.g[A3][0] as u32;
        journal_words(c, buf, JOURNAL_CTOR, 8);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_boost_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_boost_ctor),
                ssx3_ee::s11::f_00341388__generated,
            );
        }
        let buf = c.g[T0][0] as u32;
        journal_words(c, buf, JOURNAL_CTOR, 9);
        c.bus.write32(JOURNAL_CTOR + 0x40, c.g[T0][0] as u32);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_modpos(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_modpos),
                ssx3_ee::s11::f_003558b8__generated,
            );
        }
        let pos = c.g[A1][0] as u32;
        journal_words(c, pos, JOURNAL_POS, 4);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_query(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s10::f_002fb8d0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CTRL_QUERY);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_pos(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_pos), ssx3_ee::s10::f_002fbab0__generated);
        }
        let ptr = c.bus.read32(CTRL_POS_PTR);
        c.g[V0][0] = ptr as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_xform(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_xform),
                ssx3_ee::s10::f_002fbec8__generated,
            );
        }
        let ptr = c.bus.read32(CTRL_XFORM_PTR);
        c.g[V0][0] = ptr as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FAE38),
                fake_attach,
                prev_cell(fake_attach),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00343768),
                fake_counter_ctor,
                prev_cell(fake_counter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034EC58),
                fake_floating_ctor,
                prev_cell(fake_floating_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00341388),
                fake_boost_ctor,
                prev_cell(fake_boost_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003558B8),
                fake_modpos,
                prev_cell(fake_modpos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FB8D0),
                fake_query,
                prev_cell(fake_query),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FBAB0),
                fake_pos,
                prev_cell(fake_pos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FBEC8),
                fake_xform,
                prev_cell(fake_xform),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- Fixture helpers. ----------------------------------------------------------------------

    fn kind_at(_seed: u32, i: u32) -> u32 {
        if i == 0 {
            2
        } else {
            match (i - 1) % 3 {
                0 => 2,
                1 => 1,
                _ => 0,
            }
        }
    }

    fn counter_kind(seed: u32, i: u32) -> u32 {
        if i == 0 || (seed / 3) % 2 == 0 { 2 } else { 1 }
    }

    fn table_kind(c: &mut Cpu, table: u32, i: u32) -> u32 {
        rd32(c, table.wrapping_add(4 * i))
    }

    fn seed_table(c: &mut Cpu, at: u32, words: u32, seed: u32, pat: fn(u32, u32) -> u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), pat(seed, i));
        }
    }

    fn loop_iters(count: u64) -> u32 {
        if (count as i64) <= 0 {
            return 0;
        }
        let mut a1 = count;
        let mut n = 0;
        loop {
            n += 1;
            a1 = sx((a1 as u32).wrapping_sub(1));
            if a1 == 0 {
                return n;
            }
            if n > 16 {
                return n;
            }
        }
    }

    /// Seed the shared world/script lookup chain and private fixture objects.
    fn seed_common(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, GAME_GP.wrapping_add(GP_TAG_ROOT), TAGS);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, GAME_GP.wrapping_sub(GP_FLOAT_SCALAR), r.next_u32());
        put32(c, TAGS, TAGS_TABLE);
        hold_live::<World>(c, TAGS);
        put32(c, TAGS_TABLE.wrapping_add(8), SECTIONS);
        put32(c, SECTION.wrapping_add(0x1c), TAG_ENTRIES);
        put32(c, CTRL_ALLOC_RET, FX + 0x3_0000);
        put32(c, CTRL_POS_PTR, POS);
        put32(c, CTRL_XFORM_PTR, XFORM);
        fill(c, r, OUT, 4);
        fill(c, r, JOURNAL_ATTACH, 0x40 / 4);
        fill(c, r, JOURNAL_CTOR, 0x80 / 4);
        fill(c, r, JOURNAL_POS, 0x20 / 4);
        fill(c, r, LUNO_NIL, 3);
        fill(c, r, OBJECT, 0x100 / 4);
        fill(c, r, ACTIVE, 0x100 / 4);
        fill(c, r, VT, 0x200 / 4);
        fill(c, r, RIDER_VT, 0x100 / 4);
        fill(c, r, RIDER, 0x800 / 4);
        fill(c, r, APP, 0x100 / 4);
        fill(c, r, GAME, 0x100 / 4);
        fill(c, r, AI, 0x200 / 4);
        fill(c, r, POS, 4);
        fill(c, r, XFORM, 0x40 / 4);
        fill(c, r, MANAGER, 0x400 / 4);
    }

    /// Seed the lookup chain for one category and return the desired id:
    /// 0: id -1, manager instance = OBJECT; 1: id -1, manager instance 0;
    /// 2: other id with missing section; 3: section present, zero tag index;
    /// 4: section present, tag resolving to OBJECT.
    fn seed_lookup(c: &mut Cpu, r: &mut Rng, cat: u32) -> u32 {
        if cat >= 2 {
            let safe = if r.next_u32() % 2 == 0 { OBJECT } else { 0 };
            put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), safe);
        }
        match cat {
            0 => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), OBJECT);
                0xffff_ffff
            }
            1 => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
                0xffff_ffff
            }
            2 => {
                let low = r.next_u32() & 0xff;
                let hi = r.next_u32() & 7;
                put32(c, SECTIONS.wrapping_add(4 * low), 0);
                (hi << 8) | low
            }
            3 => {
                let low = r.next_u32() & 0xff;
                let hi = r.next_u32() & 7;
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                put32(c, TAG_ENTRIES.wrapping_add(4 * hi), r.next_u32() & 0xff);
                (hi << 8) | low
            }
            _ => {
                let low = r.next_u32() & 0xff;
                let hi = r.next_u32() & 7;
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                let tag = ((OBJECT >> 2) << 8) | (r.next_u32() & 0xff);
                put32(c, TAG_ENTRIES.wrapping_add(4 * hi), tag);
                (hi << 8) | low
            }
        }
    }

    fn count_table() -> [u64; 8] {
        [
            0,
            u64::MAX,
            1,
            2,
            4,
            0x8000_0000_0000_0000,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
        ]
    }

    fn seed_attach_control(c: &mut Cpu, seed: u32) {
        let ret = match seed % 3 {
            0 => 0,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        c.bus.write64(CTRL_ATTACH_RET, ret);
    }

    fn seed_object(c: &mut Cpu, seed: u32) {
        let active = if (seed / 4) % 2 == 0 { ACTIVE } else { 0 };
        put32(c, OBJECT.wrapping_add(INSTANCE_ACTIVE_NODE), active);
        put32(c, ACTIVE.wrapping_add(NODE_VTABLE), VT);
    }

    fn seed_template_bytes(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn seed_params_common(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        table: u32,
        words: u32,
        id: u32,
        count: u64,
    ) {
        let iters = loop_iters(count).min(8);
        fill(c, r, PARAMS, (iters as u32 * 4).max(4));
        for j in 0..iters {
            let rec = PARAMS + 16 * j;
            if j == 0 {
                put32(c, rec, 0);
                put32(c, rec.wrapping_add(4), id);
                let kind0 = table_kind(c, table, 0);
                put32(c, rec.wrapping_add(0x0c), kind0);
                continue;
            }
            let mode = ((seed as usize) + 3 * j as usize) % 3;
            let mut index = 1 + ((seed / 3 + j) % (words - 1));
            let mut expected = table_kind(c, table, index);
            if mode == 1 && expected == 2 {
                if let Some(i) = (1..words).find(|&i| table_kind(c, table, i) != 2) {
                    index = i;
                    expected = table_kind(c, table, index);
                }
            } else if mode == 2 && expected != 2 {
                if let Some(i) = (1..words).find(|&i| table_kind(c, table, i) == 2) {
                    index = i;
                    expected = table_kind(c, table, index);
                }
            }
            let effective = if mode == 1 && expected == 2 {
                0
            } else if mode == 2 && expected != 2 {
                1
            } else {
                mode
            };
            let (value, kind) = match effective {
                0 => (r.next_u32(), expected),
                1 => (r.next_u32(), expected.wrapping_add(1)),
                _ => {
                    let raw = match (seed + j) % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    (raw, 0)
                }
            };
            put32(c, rec, index);
            put32(c, rec.wrapping_add(4), value);
            put32(c, rec.wrapping_add(0x0c), kind);
        }
    }

    /// Seed one factory fixture: template and flag, lookup/object/control, and parameter records.
    fn seed_factory(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        template: u32,
        template_words: u32,
        table: u32,
        table_words: u32,
        flag: u32,
        pat: fn(u32, u32) -> u32,
    ) -> (u32, u64, u32) {
        let cat = (seed / 16) % 5;
        let id = seed_lookup(c, r, cat);
        let counts = count_table();
        let count = counts[((seed / 2) % 8) as usize];
        let initialized = seed % 2 == 0;
        put32(
            c,
            GAME_GP.wrapping_add(flag),
            if initialized { 0 } else { 1 },
        );
        seed_template_bytes(c, r, template, template_words);
        if !initialized {
            put32(c, template, id);
        }
        seed_table(c, table, table_words, seed, pat);
        seed_attach_control(c, seed);
        seed_object(c, seed);
        seed_params_common(c, r, seed, table, table_words, id, count);
        (id, count, initialized as u32)
    }

    // --- WorldObjFactory_Counter. --------------------------------------------------------------
    // Branches: template init vs already initialised (trailing byte preserved); parameter
    // count 0/negative/positive/high-word; fill int match, int expected != 2 and cvt.s.w float
    // conversion; lookup id -1 (instance OBJECT or 0), missing section, zero tag index and
    // OBJECT tag; object missing; attach active missing; attach returning 0/nonzero (including
    // high-word-only nonzero) then allocation and constructor; buffered block content journalled
    // by the attach/ctor fakes; nil copy and whole 64-bit out return.

    pair!(
        old_world_obj_factory_counter,
        new_world_obj_factory_counter,
        ssx3_ee::s10::f_002fb8d0__generated,
        a_world_obj_factory_counter
    );

    #[test]
    fn world_obj_factory_counter_boundary() {
        fakes::boundary(
            old_world_obj_factory_counter,
            new_world_obj_factory_counter,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x2fb8_d0, 0x002f_b8d0);
                seed_common(c, &mut r);
                let (_id, count, _) = seed_factory(
                    c,
                    &mut r,
                    seed,
                    COUNTER_TEMPLATE,
                    3,
                    GAME_GP.wrapping_add(GP_COUNTER_TYPES),
                    2,
                    GP_COUNTER_FLAG,
                    counter_kind,
                );
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | PARAMS as u64;
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            },
        );
    }

    // --- WorldObjFactory_Floating. -------------------------------------------------------------
    // Branches: template init (force scale read from gp-0x3394, trailing byte preserved) vs
    // initialised; parameter count 0/negative/positive/high-word; fill int match, int
    // expected != 2 and float conversion; lookup categories and object/attach outcomes; node
    // allocation (0x7c) and floating constructor journal; nil copy and whole 64-bit return.

    pair!(
        old_world_obj_factory_floating,
        new_world_obj_factory_floating,
        ssx3_ee::s10::f_002fbab0__generated,
        a_world_obj_factory_floating
    );

    #[test]
    fn world_obj_factory_floating_boundary() {
        fakes::boundary(
            old_world_obj_factory_floating,
            new_world_obj_factory_floating,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x2fba_b0, 0x002f_bab0);
                seed_common(c, &mut r);
                let (_id, count, _) = seed_factory(
                    c,
                    &mut r,
                    seed,
                    FLOATING_TEMPLATE,
                    8,
                    FLOATING_TYPES,
                    8,
                    GP_FLOATING_FLAG,
                    kind_at,
                );
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | PARAMS as u64;
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            },
        );
    }

    // --- WorldObjFactory_Boost. ----------------------------------------------------------------
    // Branches: template init (1.0/0.0 fields, trailing byte preserved) vs initialised;
    // parameter count 0/negative/positive/high-word; fill int match, int expected != 2 and
    // float conversion; lookup categories and object/attach outcomes; allocation (0x50) and
    // boost constructor with extra argument 8 and the block in t0 (journalled); nil copy and
    // whole 64-bit return.

    pair!(
        old_world_obj_factory_boost,
        new_world_obj_factory_boost,
        ssx3_ee::s10::f_002fbec8__generated,
        a_world_obj_factory_boost
    );

    #[test]
    fn world_obj_factory_boost_boundary() {
        fakes::boundary(
            old_world_obj_factory_boost,
            new_world_obj_factory_boost,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x2fbe_c8, 0x002f_bec8);
                seed_common(c, &mut r);
                let (_id, count, _) = seed_factory(
                    c,
                    &mut r,
                    seed,
                    BOOST_TEMPLATE,
                    9,
                    BOOST_TYPES,
                    8,
                    GP_BOOST_FLAG,
                    kind_at,
                );
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | PARAMS as u64;
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            },
        );
    }

    // --- WScriptFn_Modifier9. ------------------------------------------------------------------
    // Branches: template init vs initialised (trailing byte preserved); parameter count
    // 0/negative/positive/high-word; fill int match, int expected != 2 and float conversion;
    // lookup categories; object missing; active node missing vs present with attach (type 9)
    // whose buffer content is journalled; nil copy and whole 64-bit return.

    pair!(
        old_wscript_fn_modifier9,
        new_wscript_fn_modifier9,
        ssx3_ee::s10::f_002fcc20__generated,
        a_wscript_fn_modifier9
    );

    #[test]
    fn wscript_fn_modifier9_boundary() {
        fakes::boundary(
            old_wscript_fn_modifier9,
            new_wscript_fn_modifier9,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x2fcc_20, 0x002f_cc20);
                seed_common(c, &mut r);
                let (_id, count, _) = seed_factory(
                    c,
                    &mut r,
                    seed,
                    FENCE_TEMPLATE,
                    4,
                    FENCE_TYPES,
                    4,
                    GP_FENCE_FLAG,
                    kind_at,
                );
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | PARAMS as u64;
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            },
        );
    }

    // --- WScriptFn_AddPositionModifier. --------------------------------------------------------
    // Branches: template init vs initialised (trailing byte preserved); parameter count
    // 0/negative/positive/high-word; fill int match, int expected != 2 and float conversion
    // (with id/Being/offsets); lookup categories and object/active-node paths; node movable
    // query returning zero, low-only nonzero and high-word-only nonzero; Being -1 vs valid
    // rider index; v-table deltas including negatives; position/transform virtual calls; VU
    // matrix/offset product and sum (final vector journalled by the modifier fake); nil copy
    // and whole 64-bit return.

    pair!(
        old_wscript_fn_add_position_modifier,
        new_wscript_fn_add_position_modifier,
        ssx3_ee::s10::f_002fd758__generated,
        a_wscript_fn_add_position_modifier
    );

    #[test]
    fn wscript_fn_add_position_modifier_boundary() {
        fakes::boundary(
            old_wscript_fn_add_position_modifier,
            new_wscript_fn_add_position_modifier,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x2fd7_58, 0x002f_d758);
                seed_common(c, &mut r);
                let cat = (seed / 16) % 5;
                let id = seed_lookup(c, &mut r, cat);
                let counts = [0u64, u64::MAX, 1, 4, 2, 4, 3, 4];
                let count = counts[((seed / 2) % 8) as usize];
                let initialized = seed % 2 == 0;
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_ADDPOS_FLAG),
                    if initialized { 0 } else { 1 },
                );
                seed_template_bytes(c, &mut r, ADDPOS_TEMPLATE, 6);
                let being = if (seed / 8) % 2 == 0 {
                    0xffff_ffff
                } else {
                    seed % 4
                };
                if !initialized {
                    put32(c, ADDPOS_TEMPLATE, id);
                    put32(c, ADDPOS_TEMPLATE.wrapping_add(4), being);
                }
                seed_table(c, ADDPOS_TYPES, 6, seed, kind_at);
                seed_attach_control(c, seed);
                seed_object(c, seed);
                // Node v-table query slot with varied signed delta and the movable target.
                put16(
                    c,
                    VT.wrapping_add(0x80),
                    (((seed % 5) as i16 - 2) * 4) as u16,
                );
                put32(c, VT.wrapping_add(0x84), VIRTUAL_QUERY_TARGET);
                let query = match seed % 3 {
                    0 => 0u64,
                    1 => 1u64,
                    _ => 0x0000_0001_0000_0000u64,
                };
                c.bus.write64(CTRL_QUERY, query);
                // Rider chain and being v-table query/transform slots.
                put32(c, APP.wrapping_add(APP_GAME), GAME);
                put32(c, GAME.wrapping_add(GAME_MODULE_AI), AI);
                for i in 0..4u32 {
                    put32(c, AI.wrapping_add(AI_RIDERS).wrapping_add(4 * i), RIDER);
                }
                if (seed / 16) % 2 == 0 {
                    put32(c, AI.wrapping_add(AI_RIDERS).wrapping_add(12), 0);
                }
                put32(c, RIDER.wrapping_add(RIDER_BEING), RIDER_VT);
                put16(
                    c,
                    RIDER_VT.wrapping_add(0x28),
                    ((seed % 5) as i16 * 4 - 8) as u16,
                );
                put32(c, RIDER_VT.wrapping_add(0x2c), VIRTUAL_POS_TARGET);
                put16(
                    c,
                    RIDER_VT.wrapping_add(0x30),
                    (((seed % 3) as i16 - 1) * 4) as u16,
                );
                put32(c, RIDER_VT.wrapping_add(0x34), VIRTUAL_XFORM_TARGET);
                // Parameter records: id, Being (raw), and offset records covering raw/convert.
                let iters = loop_iters(count).min(8);
                fill(c, &mut r, PARAMS, (iters as u32 * 4).max(4));
                for j in 0..iters {
                    let rec = PARAMS + 16 * j;
                    if j == 0 {
                        put32(c, rec, 0);
                        put32(c, rec.wrapping_add(4), id);
                        put32(c, rec.wrapping_add(0x0c), kind_at(seed, 0));
                    } else if j == 1 {
                        put32(c, rec, 1);
                        put32(c, rec.wrapping_add(4), being);
                        put32(c, rec.wrapping_add(0x0c), kind_at(seed, 1));
                    } else {
                        let idx = [2u32, 3, 4][((seed as usize) + j as usize) % 3];
                        let expected = rd32(c, ADDPOS_TYPES.wrapping_add(4 * idx));
                        let mode = ((seed as usize) + j as usize) % 3;
                        let (value, kind) = match mode {
                            0 => (r.next_u32(), expected),
                            1 => (r.next_u32(), expected.wrapping_add(1)),
                            _ => {
                                let raw = match (seed + j) % 4 {
                                    0 => 0,
                                    1 => 1,
                                    2 => 0xffff_ffff,
                                    _ => r.next_u32(),
                                };
                                (raw, 0)
                            }
                        };
                        put32(c, rec, idx);
                        put32(c, rec.wrapping_add(4), value);
                        put32(c, rec.wrapping_add(0x0c), kind);
                    }
                }
                // Ordinary lanes, so that no term swallows another.
                for i in 0..4 {
                    put32(c, POS + 4 * i, r.f32(1000.0));
                }
                for i in 0..16 {
                    put32(c, XFORM + 4 * i, r.f32(1.0));
                }
                hold_live::<LiveQuads>(c, POS);
                hold_live::<LiveQuads>(c, XFORM);
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | PARAMS as u64;
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            },
        );
    }
}

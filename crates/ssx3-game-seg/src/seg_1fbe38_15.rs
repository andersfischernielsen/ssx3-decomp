//! `seg_1fbe38_15` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-15`): the career-check script function, the dead-fade and flex-bridge
//! factories, and the roller and multi-spline modifier builders, in list order.
//!
//! The world-script manager is typed (`wscript_state::read_wscript_man`: `inst`, `collide_info`,
//! `intersect_info`). The static parameter templates, their guarded init flags and `.lit4` words,
//! the gp-relative kind tables, the world-cache tag tables, the instance records, the active nodes
//! and their v-tables, and `luno_gLunoNil` stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Each factory copies its template into a stack scratch
//! buffer of the old frame's size and fills the parameter block in place (the old argument loop
//! writes the same guest stack buffer), and hands that buffer to the attach check, constructor or
//! node-add call that reads it. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes (same-unit calls included), and the node v-table
//! queries use the slot's signed halfword `this` adjustment.
//!
//! Floats: the argument loop's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`); all
//! template constants are stored as their raw bit patterns and the `.lit4` words are read from
//! guest memory. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! stale argument registers for callees that ignore them, FPU scratch leftovers, and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). A script argument index outside the stack block halts with a diagnostic
//! instead of writing past the old buffer (unreached by fixtures and real script data). Kernel
//! services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::read_wscript_man;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const CAN_OPEN_MESSAGE_CENTER: u32 = 0x001e_3570;
const LUNO_REGISTER_AS_INT: u32 = 0x0022_6610;
const ATTACH_MODIFIER: u32 = 0x002f_ae38;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const DEAD_FADE_CTOR: u32 = 0x0035_0750;
const FLEX_BRIDGE_CTOR: u32 = 0x0034_6350;
const ADD_ROLLER: u32 = 0x0035_5db8;
const ADD_MULTI_SPLINE: u32 = 0x0035_5b30;

// --- Guest data, templates and named offsets. --------------------------------------------------

const LUNO_NIL: u32 = 0x004c_9098;
const LUNO_TYPE_WORD: u32 = 0x08;
const LUNO_TYPE_INT: u32 = 1;

/// `gp + 0xce8`: `cWScriptMan*` (typed: `inst`, `collide_info`, `intersect_info`).
const GP_MANAGER: u32 = 0xce8;

const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;
const NODE_VT_IS_MOVE_NODE: u32 = 0x80;

// WScriptFn_CareerCheck (`0x307020`).
const CAREER_FLAG: u32 = 0x27d0;
const CAREER_KINDS_GP: u32 = 0x0ce0;
const CAREER_TEMPLATE: u32 = 0x004f_c070;
const CAREER_COPY_LEN: u32 = 0x0c;
const CAREER_BLOCK_WORDS: u32 = 4;
const CAREER_FILL_HEAD: u32 = 0x0030_7098;

// WorldObjFactory_DeadFade (`0x2fc5d8`).
const DEAD_FADE_FLAG: u32 = 0x24f8;
const DEAD_FADE_TEMPLATE: u32 = 0x004f_b510;
const DEAD_FADE_TYPES: u32 = 0x0044_5fa0;
const DEAD_FADE_NAME: u64 = 0x0048_96d8;
const DEAD_FADE_BLOCK_WORDS: u32 = 5;
const DEAD_FADE_COPY_LEN: u32 = 0x14;
const DEAD_FADE_ATYPE: u64 = 0x16;
const DEAD_FADE_SIZE: u64 = 0x3c;
const DEAD_FADE_FILL_HEAD: u32 = 0x002f_c688;

// WorldObjFactory_FlexBridge (`0x2fcdc8`).
const FLEX_BRIDGE_FLAG: u32 = 0x2508;
const FLEX_BRIDGE_LIT_DAMP: u32 = 0x3390;
const FLEX_BRIDGE_TEMPLATE: u32 = 0x004f_b5c0;
const FLEX_BRIDGE_TYPES: u32 = 0x0044_6038;
const FLEX_BRIDGE_NAME: u64 = 0x0048_96f8;
const FLEX_BRIDGE_ID_OFFSET: u32 = 0x20;
const FLEX_BRIDGE_BLOCK_WORDS: u32 = 10;
const FLEX_BRIDGE_COPY_LEN: u32 = 0x28;
const FLEX_BRIDGE_ATYPE: u64 = 5;
const FLEX_BRIDGE_SIZE: u64 = 0xb0;
const FLEX_BRIDGE_FILL_HEAD: u32 = 0x002f_cea8;

// WScriptFn_AddRollerModifier (`0x2fd250`).
const ROLLER_FLAG: u32 = 0x2510;
const ROLLER_LIT_ELAST: u32 = 0x3388;
const ROLLER_TEMPLATE: u32 = 0x004f_b628;
const ROLLER_TYPES: u32 = 0x0044_60a0;
const ROLLER_BLOCK_WORDS: u32 = 5;
const ROLLER_COPY_LEN: u32 = 0x14;
const ROLLER_FILL_HEAD: u32 = 0x002f_d300;

// WScriptFn_AddMultiSplineModifier (`0x2fe0c0`).
const MULTI_FLAG: u32 = 0x2528;
const MULTI_TEMPLATE: u32 = 0x004f_b7a8;
const MULTI_TYPES: u32 = 0x0044_6208;
const MULTI_BLOCK_WORDS: u32 = 13;
const MULTI_COPY_LEN: u32 = 0x34;
const MULTI_FILL_HEAD: u32 = 0x002f_e198;

const ALLOC_FLAGS: u64 = 0x2000_0000;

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

/// Copy the 12-byte `luno_gLunoNil` (`ldl`/`ldr` + word load, then `sdl`/`sdr` + word store)
/// into `out`.
fn write_luno_nil(c: &mut Cpu, out: u32) {
    let lo = Addr(LUNO_NIL).read_u64_unaligned(c);
    let w = rd32(c, LUNO_NIL.wrapping_add(8));
    Addr(out).write_u64_unaligned(c, lo);
    c.sw(out.wrapping_add(8), w as u64);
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

/// The factory parameter loop: each `(index, raw, kind)` record at `params` (16 bytes) stores
/// its value into `block[index]` in guest RAM, converting with `cvt.s.w` when the type table
/// expects a float and the record's kind differs. The old stack block is filled in place.
fn fill_args(c: &mut Cpu, table: u32, buf: u32, words: u32, count: u64, params: u64, head: u32) {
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
        if index < words {
            c.sw(buf.wrapping_add(index.wrapping_shl(2)), bits as u64);
        } else {
            (c.hooks.fatal)(c, head, "script argument index outside the record");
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

/// `activeNode->isMoveNode()`: virtual slot at v-table offset `0x80`, `this = node + delta`.
fn move_node_query(c: &mut Cpu, node: u32) -> R<u64> {
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(NODE_VT_IS_MOVE_NODE)) as u32;
    let target = rd32(c, vt.wrapping_add(NODE_VT_IS_MOVE_NODE + 4));
    let this = sx(node.wrapping_add(delta));
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- WScriptFn_CareerCheck (0x00307020). -------------------------------------------------------

/// `Luno* WScriptFn_CareerCheck(out, n, params)` (0x307020, `ShowMessageIconFunc`): initialises the
/// 12-byte message-icon defaults once (`gp+0x27d0` sets TitleId/MsgId to 0; the trailing byte is
/// preserved), copies them into the stack block, applies the script arguments (type table at
/// `gp+0xce0`), calls `canOpenMessageCenter(title, msg)`, stores `1` as the result type word at
/// `out + 8`, registers `out` as an int Luno value (`LUNO_REGISTER_AS_INT`), writes `1` when the
/// answer is non-zero else `0` at the registered slot, and returns the whole incoming `out`.
pub fn wscript_fn_career_check(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(CAREER_FLAG)) == 0 {
            let byte = c.lbu(CAREER_TEMPLATE.wrapping_add(0x08));
            c.sw(CAREER_TEMPLATE, 0);
            c.sw(CAREER_TEMPLATE.wrapping_add(0x04), 0);
            c.sb(CAREER_TEMPLATE.wrapping_add(0x08), byte);
            c.sw(gp.wrapping_add(CAREER_FLAG), 1);
        }
        let buf = frame.wrapping_add(0x10);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(CAREER_TEMPLATE),
                CAREER_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(
            c,
            gp.wrapping_add(CAREER_KINDS_GP),
            buf,
            CAREER_BLOCK_WORDS,
            count,
            params,
            CAREER_FILL_HEAD,
        );
        let title = rd32(c, buf);
        let msg = rd32(c, buf.wrapping_add(0x04));
        let shown = call_full(
            c,
            CAN_OPEN_MESSAGE_CENTER,
            [sx(title), sx(msg), 0, 0, 0, 0, 0, 0],
        )?;
        let answer = (shown != 0) as u32;
        c.sw(out.wrapping_add(LUNO_TYPE_WORD), LUNO_TYPE_INT as u64);
        let ptr = call_full(c, LUNO_REGISTER_AS_INT, [out_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(ptr as u32, answer as u64);
        Ok(out_full)
    })
}

// --- WorldObjFactory_DeadFade (0x002fc5d8). ----------------------------------------------------

/// `Luno* WorldObjFactory_DeadFade(out, n, params)` (0x2fc5d8, `MakeDeadFadeFunc`): initialises the
/// 20-byte dead-fade template once (`gp+0x24f8`: InstId -1, Type 0, FadeTime 2.0f, ZVel 25.0f,
/// trailing byte preserved), copies it into the stack block, applies the script arguments (type
/// table `0x00445fa0`), resolves the instance named by word 0 (`-1` the manager's current
/// instance), checks an active node with `checkActiveNode(node, 0x16, block)`, and otherwise
/// allocates a 0x3c-byte node (`0x004896d8`) and builds it with the constructor (fifth argument
/// `t0 = 0`). Copies `luno_gLunoNil` to `out` and returns the whole incoming `out`.
pub fn world_obj_factory_dead_fade(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        if rd32(c, gp.wrapping_add(DEAD_FADE_FLAG)) == 0 {
            let byte = c.lbu(DEAD_FADE_TEMPLATE.wrapping_add(0x10));
            c.sw(DEAD_FADE_TEMPLATE, 0xffff_ffff);
            c.sw(DEAD_FADE_TEMPLATE.wrapping_add(0x04), 0);
            c.sw(DEAD_FADE_TEMPLATE.wrapping_add(0x08), 0x4000_0000);
            c.sw(DEAD_FADE_TEMPLATE.wrapping_add(0x0c), 0x41c8_0000);
            c.sb(DEAD_FADE_TEMPLATE.wrapping_add(0x10), byte);
            c.sw(gp.wrapping_add(DEAD_FADE_FLAG), 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(DEAD_FADE_TEMPLATE),
                DEAD_FADE_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(
            c,
            DEAD_FADE_TYPES,
            buf,
            DEAD_FADE_BLOCK_WORDS,
            count,
            params,
            DEAD_FADE_FILL_HEAD,
        );
        let id = rd32(c, buf);
        let obj = lookup_instance(c, gp, id);
        if obj != 0 {
            let active = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            let build = if active == 0 {
                true
            } else {
                call_full(
                    c,
                    ATTACH_MODIFIER,
                    [active, DEAD_FADE_ATYPE, sx(buf), 0, 0, 0, 0, 0],
                )? == 0
            };
            if build {
                let mem = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [DEAD_FADE_SIZE, DEAD_FADE_NAME, ALLOC_FLAGS, 0, 0, 0, 0, 0],
                )?;
                call_full(c, DEAD_FADE_CTOR, [mem, 1, sx(obj), sx(buf), 0, 0, 0, 0])?;
            }
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_FlexBridge (0x002fcdc8). --------------------------------------------------

/// `Luno* WorldObjFactory_FlexBridge(out, n, params)` (0x2fcdc8, `MakeFlexBridgeFunc`): initialises
/// the 0x28-byte flex-bridge template once (`gp+0x2508`; the two 0.1f damp words come from the
/// `.lit4` word at `gp-0x3390`, the trailing byte is preserved), copies it into the stack block,
/// applies the script arguments (type table `0x00446038`), resolves the instance named by word 8
/// (`-1` the manager's current instance), checks an active node with `checkActiveNode(node, 5,
/// block)`, and otherwise allocates a 0xb0-byte node (`0x004896f8`) and builds it with the
/// constructor. Copies `luno_gLunoNil` to `out` and returns the whole incoming `out`.
pub fn world_obj_factory_flex_bridge(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xa0, |c, frame| {
        if rd32(c, gp.wrapping_add(FLEX_BRIDGE_FLAG)) == 0 {
            let byte = c.lbu(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x24));
            let damp = rd32(c, gp.wrapping_sub(FLEX_BRIDGE_LIT_DAMP));
            c.sw(FLEX_BRIDGE_TEMPLATE, 0x43fa_0000);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x04), 0x3f80_0000);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x08), 0x4516_0000);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x0c), damp as u64);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x10), damp as u64);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x14), 0x4120_0000);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x18), 0);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x1c), 0x10);
            c.sw(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x20), 0xffff_ffff);
            c.sb(FLEX_BRIDGE_TEMPLATE.wrapping_add(0x24), byte);
            c.sw(gp.wrapping_add(FLEX_BRIDGE_FLAG), 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf.wrapping_add(FLEX_BRIDGE_ID_OFFSET), 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(FLEX_BRIDGE_TEMPLATE),
                FLEX_BRIDGE_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(
            c,
            FLEX_BRIDGE_TYPES,
            buf,
            FLEX_BRIDGE_BLOCK_WORDS,
            count,
            params,
            FLEX_BRIDGE_FILL_HEAD,
        );
        let id = rd32(c, buf.wrapping_add(FLEX_BRIDGE_ID_OFFSET));
        let obj = lookup_instance(c, gp, id);
        if obj != 0 {
            let active = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            let build = if active == 0 {
                true
            } else {
                call_full(
                    c,
                    ATTACH_MODIFIER,
                    [active, FLEX_BRIDGE_ATYPE, sx(buf), 0, 0, 0, 0, 0],
                )? == 0
            };
            if build {
                let mem = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [
                        FLEX_BRIDGE_SIZE,
                        FLEX_BRIDGE_NAME,
                        ALLOC_FLAGS,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                call_full(c, FLEX_BRIDGE_CTOR, [mem, 1, sx(obj), sx(buf), 0, 0, 0, 0])?;
            }
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddRollerModifier (0x002fd250). ------------------------------------------------

/// `Luno* WScriptFn_AddRollerModifier(out, n, params)` (0x2fd250, `AddRollerFunc`): initialises
/// the 20-byte roller template once (`gp+0x2510`: InstId -1, Mass 1.0f, Elast from the `.lit4`
/// word at `gp-0x3388`, Friction 0.5f, trailing byte preserved), copies it into the stack block,
/// applies the script arguments (type table `0x004460a0`), resolves the instance named by word 0
/// (`-1` the manager's current instance), and when that instance's active node answers
/// `isMoveNode()` non-zero calls `cMoveNode_addRoller(node, block, *(manager+0x298),
/// *(manager+0x294))`. Copies `luno_gLunoNil` to `out` and returns the whole incoming `out`.
pub fn wscript_fn_add_roller_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, frame| {
        if rd32(c, gp.wrapping_add(ROLLER_FLAG)) == 0 {
            let byte = c.lbu(ROLLER_TEMPLATE.wrapping_add(0x10));
            let elast = rd32(c, gp.wrapping_sub(ROLLER_LIT_ELAST));
            c.sw(ROLLER_TEMPLATE, 0xffff_ffff);
            c.sw(ROLLER_TEMPLATE.wrapping_add(0x04), 0x3f80_0000);
            c.sw(ROLLER_TEMPLATE.wrapping_add(0x08), elast as u64);
            c.sw(ROLLER_TEMPLATE.wrapping_add(0x0c), 0x3f00_0000);
            c.sb(ROLLER_TEMPLATE.wrapping_add(0x10), byte);
            c.sw(gp.wrapping_add(ROLLER_FLAG), 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(ROLLER_TEMPLATE),
                ROLLER_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(
            c,
            ROLLER_TYPES,
            buf,
            ROLLER_BLOCK_WORDS,
            count,
            params,
            ROLLER_FILL_HEAD,
        );
        let id = rd32(c, buf);
        let obj = lookup_instance(c, gp, id);
        let node = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
        if node != 0 {
            let movable = move_node_query(c, node)?;
            if movable != 0 {
                let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
                let (collide, intersect) =
                    read_wscript_man(c, manager, |m| (sx(m.collide_info), sx(m.intersect_info)));
                call_full(
                    c,
                    ADD_ROLLER,
                    [sx(node), sx(buf), intersect, collide, 0, 0, 0, 0],
                )?;
            }
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddMultiSplineModifier (0x002fe0c0). --------------------------------------------

/// `Luno* WScriptFn_AddMultiSplineModifier(out, n, params)` (0x2fe0c0, `AddMultiSplineFunc`):
/// initialises the 0x34-byte multi-spline template once (`gp+0x2528`: InstId/SplineId -1,
/// Orient 3, Speed 20.0f, Heading/StartDistance 0, ColourA 1.0f, ColourR/G/B 0, DrawSpline 1,
/// NumModels 2, trailing byte preserved), copies it into the stack block, applies the script
/// arguments (type table `0x00446208`), resolves the instance named by word 0 (`-1` the
/// manager's current instance), and when word 1 is not `-1` and the active node answers
/// `isMoveNode()` non-zero calls `cMoveNode_addSpline(node, block)`. Copies `luno_gLunoNil` to
/// `out` and returns the whole incoming `out`.
pub fn wscript_add_multi_spline_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xa0, |c, frame| {
        if rd32(c, gp.wrapping_add(MULTI_FLAG)) == 0 {
            let byte = c.lbu(MULTI_TEMPLATE.wrapping_add(0x30));
            c.sw(MULTI_TEMPLATE, 0xffff_ffff);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x04), 0xffff_ffff);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x08), 3);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x0c), 0x41a0_0000);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x10), 0);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x14), 0);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x18), 0x3f80_0000);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x1c), 0);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x20), 0);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x24), 0);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x28), 1);
            c.sw(MULTI_TEMPLATE.wrapping_add(0x2c), 2);
            c.sb(MULTI_TEMPLATE.wrapping_add(0x30), byte);
            c.sw(gp.wrapping_add(MULTI_FLAG), 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        c.sw(buf.wrapping_add(0x04), 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(MULTI_TEMPLATE),
                MULTI_COPY_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(
            c,
            MULTI_TYPES,
            buf,
            MULTI_BLOCK_WORDS,
            count,
            params,
            MULTI_FILL_HEAD,
        );
        let id = rd32(c, buf);
        let spline_id = rd32(c, buf.wrapping_add(0x04));
        let obj = lookup_instance(c, gp, id);
        if spline_id != 0xffff_ffff {
            let node = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            if node != 0 {
                let movable = move_node_query(c, node)?;
                if movable != 0 {
                    call_full(c, ADD_MULTI_SPLINE, [sx(node), sx(buf), 0, 0, 0, 0, 0, 0])?;
                }
            }
        }
        write_luno_nil(c, out);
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

fn a_wscript_fn_career_check(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_career_check(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_dead_fade(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_dead_fade(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_flex_bridge(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_flex_bridge(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_add_roller_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_roller_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_add_multi_spline_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_add_multi_spline_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_7020,
        a_wscript_fn_career_check,
        "WScriptFn_CareerCheck",
    ),
    (
        0x002f_c5d8,
        a_world_obj_factory_dead_fade,
        "WorldObjFactory_DeadFade",
    ),
    (
        0x002f_cdc8,
        a_world_obj_factory_flex_bridge,
        "WorldObjFactory_FlexBridge",
    ),
    (
        0x002f_d250,
        a_wscript_fn_add_roller_modifier,
        "WScriptFn_AddRollerModifier",
    ),
    (
        0x002f_e0c0,
        a_wscript_add_multi_spline_modifier,
        "WScriptFn_AddMultiSplineModifier",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{adopt_stale, hold_live};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    /// `cWScriptMan::Inst`, `CollideInfo` and `IntersectInfo`.
    const MANAGER_INSTANCE: u32 = 0x290;
    const MANAGER_COLLIDE: u32 = 0x294;
    const MANAGER_INTERSECT: u32 = 0x298;

    const GP_TAG_ROOT: u32 = 0x16c8;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_15`).
    const GATE: u32 = DATA + 0x4560;
    const MAGIC: u32 = 0x5e31_0014;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const CTRL: u32 = FX + 0x10;
    const CTRL_COUNT: u32 = CTRL;
    const CTRL_UNWIND: u32 = CTRL + 4;
    const CFG_ATTACH_RET: u32 = CTRL + 8;
    const CFG_ALLOC_RET: u32 = CTRL + 16;
    const CFG_MOVE_RET: u32 = CTRL + 24;
    const CFG_CAN_OPEN_RET: u32 = CTRL + 32;
    const CFG_REGISTER_RET: u32 = CTRL + 40;
    const OUT: u32 = FX + 0x100;
    const PARAMS: u32 = FX + 0x1000;
    const JOURNAL_MEM: u32 = FX + 0x2000;
    const JOURNAL_ATTACH: u32 = FX + 0x2200;
    const JOURNAL_CTOR: u32 = FX + 0x2400;
    const JOURNAL_ADD: u32 = FX + 0x2600;
    const REG_OUT: u32 = FX + 0x2800;
    const SECTIONS: u32 = FX + 0x4000;
    const SECTION: u32 = FX + 0x4400;
    const TAG_ENTRIES: u32 = FX + 0x4500;
    const TAGS_TABLE: u32 = FX + 0x4600;
    const TAGS: u32 = FX + 0x4700;
    const MANAGER: u32 = FX + 0x4800;
    const OBJECT: u32 = FX + 0x5000;
    const ACTIVE: u32 = FX + 0x5100;
    const NODE: u32 = FX + 0x5300;
    const NODE_VT: u32 = FX + 0x5400;
    const ALLOC_MEM: u32 = FX + 0x30000;

    const ENTRY_CAREER: u32 = 0x0030_7020;
    const ENTRY_DEAD_FADE: u32 = 0x002f_c5d8;
    const ENTRY_FLEX_BRIDGE: u32 = 0x002f_cdc8;
    const ENTRY_ROLLER: u32 = 0x002f_d250;
    const ENTRY_MULTI: u32 = 0x002f_e0c0;
    const MOVE_NODE_LEAF: u32 = 0x0014_06c0;

    // Real field counts of the script records (the type tables end at these words).
    const DEAD_FADE_FIELDS: u32 = 4;
    const FLEX_BRIDGE_FIELDS: u32 = 9;
    const FLEX_BRIDGE_ID_INDEX: u32 = 8;
    const ROLLER_FIELDS: u32 = 4;
    const MULTI_FIELDS: u32 = 12;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, entry as u64 ^ 0x9e37, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    /// Count a fake call and return `false` when this call index is the seed's unwind point.
    fn begin_fake(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        if c.bus.read32(CTRL_UNWIND) == n {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return false;
        }
        true
    }

    fn journal_buffer(c: &mut Cpu, src: u32, dst: u32, words: u32) {
        for i in 0..words {
            let w = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(dst.wrapping_add(4 * i), w);
        }
    }

    fn fake_memcpy(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        journal_buffer(c, dst, JOURNAL_MEM, (len / 4).min(16));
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
        if !begin_fake(c) {
            return;
        }
        let ty = c.g[A1][0] as u32;
        let buf = c.g[A2][0] as u32;
        let words = if ty == DEAD_FADE_ATYPE as u32 {
            DEAD_FADE_BLOCK_WORDS
        } else if ty == FLEX_BRIDGE_ATYPE as u32 {
            FLEX_BRIDGE_BLOCK_WORDS
        } else {
            0
        };
        journal_buffer(c, buf, JOURNAL_ATTACH, words);
        c.g[V0][0] = c.bus.read64(CFG_ATTACH_RET);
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
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_deadfade_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_deadfade_ctor),
                ssx3_ee::s11::f_00350750__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, DEAD_FADE_BLOCK_WORDS);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flex_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_flex_ctor),
                ssx3_ee::s11::f_00346350__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, FLEX_BRIDGE_BLOCK_WORDS);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_move_node(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_move_node),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_MOVE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_roller(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_add_roller),
                ssx3_ee::s11::f_00355db8__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        journal_buffer(c, c.g[A1][0] as u32, JOURNAL_ADD, ROLLER_BLOCK_WORDS);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_spline(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_add_spline),
                ssx3_ee::s11::f_00355b30__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        journal_buffer(c, c.g[A1][0] as u32, JOURNAL_ADD, MULTI_BLOCK_WORDS);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_can_open(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_can_open),
                ssx3_ee::s04::f_001e3570__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_CAN_OPEN_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_register_int(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_register_int),
                ssx3_ee::s05::f_00226610__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_REGISTER_RET);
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
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E3570),
                fake_can_open,
                prev_cell(fake_can_open),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226610),
                fake_register_int,
                prev_cell(fake_register_int),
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
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00350750),
                fake_deadfade_ctor,
                prev_cell(fake_deadfade_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00346350),
                fake_flex_ctor,
                prev_cell(fake_flex_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_move_node,
                prev_cell(fake_move_node),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355DB8),
                fake_add_roller,
                prev_cell(fake_add_roller),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355B30),
                fake_add_spline,
                prev_cell(fake_add_spline),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, c.pc as u64);
            }
        };
    }

    // --- Fixture helpers. ----------------------------------------------------------------------

    fn kind_at(i: u32) -> u32 {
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

    fn seed_table(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), kind_at(i));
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

    fn seed_common(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, CTRL, 0x40 / 4);
        fill(c, r, OUT, 8);
        fill(c, r, PARAMS, 0x100 / 4);
        fill(c, r, JOURNAL_MEM, 0x100 / 4);
        fill(c, r, JOURNAL_ATTACH, 0x100 / 4);
        fill(c, r, JOURNAL_CTOR, 0x100 / 4);
        fill(c, r, JOURNAL_ADD, 0x100 / 4);
        fill(c, r, REG_OUT, 8);
        fill(c, r, LUNO_NIL, 3);
        fill(c, r, OBJECT, 0x100 / 4);
        fill(c, r, ACTIVE, 0x100 / 4);
        fill(c, r, NODE, 0x100 / 4);
        fill(c, r, NODE_VT, 0x200 / 4);
        fill(c, r, MANAGER, 0x400 / 4);
        fill(c, r, SECTIONS, 0x400 / 4);
        fill(c, r, SECTION, 0x100 / 4);
        fill(c, r, TAG_ENTRIES, 0x100 / 4);
        fill(c, r, TAGS_TABLE, 0x40 / 4);
        fill(c, r, TAGS, 0x40 / 4);
        put32(c, GAME_GP.wrapping_add(GP_TAG_ROOT), TAGS);
        put32(c, TAGS, TAGS_TABLE);
        hold_live::<World>(c, TAGS);
        put32(c, TAGS_TABLE.wrapping_add(8), SECTIONS);
        put32(c, SECTION.wrapping_add(0x1c), TAG_ENTRIES);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
        put32(c, MANAGER.wrapping_add(MANAGER_COLLIDE), r.next_u32() | 1);
        put32(c, MANAGER.wrapping_add(MANAGER_INTERSECT), r.next_u32() | 1);
    }

    fn seed_lookup(c: &mut Cpu, r: &mut Rng, cat: u32) -> u32 {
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

    fn seed_object_state(c: &mut Cpu, seed: u32) {
        let active = if (seed / 4) % 3 == 0 { 0 } else { ACTIVE };
        put32(c, OBJECT.wrapping_add(INSTANCE_ACTIVE_NODE), active);
    }

    fn seed_move_node(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, ACTIVE.wrapping_add(NODE_VTABLE), NODE_VT);
        let delta = match (seed / 7) % 4 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            _ => 0x10,
        };
        put16(c, NODE_VT.wrapping_add(NODE_VT_IS_MOVE_NODE), delta as u16);
        put32(
            c,
            NODE_VT.wrapping_add(NODE_VT_IS_MOVE_NODE + 4),
            MOVE_NODE_LEAF,
        );
        let ret = match (seed / 8) % 4 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            _ => full64(r) | 1,
        };
        c.bus.write64(CFG_MOVE_RET, ret);
    }

    /// Script arguments for the factories: entry 0 overwrites the instance-id field, the rest
    /// stay within the real field table (`fields` words) and exercise int stores, matches and
    /// float conversions.
    fn seed_params(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        fields: u32,
        id_idx: u32,
        id: u32,
        count: u64,
    ) {
        let iters = loop_iters(count).min(8);
        for j in 0..iters {
            let rec = PARAMS + 16 * j;
            if j == 0 {
                put32(c, rec, id_idx);
                put32(c, rec.wrapping_add(4), id);
                put32(c, rec.wrapping_add(8), r.next_u32());
                put32(c, rec.wrapping_add(0x0c), kind_at(id_idx));
                continue;
            }
            let mode = (seed as usize + 3 * j as usize) % 3;
            let mut index = 1 + (((seed as usize / 3 + j as usize) % (fields as usize - 1)) as u32);
            if index == id_idx {
                index = if index + 1 < fields { index + 1 } else { 0 };
            }
            let mut expected = kind_at(index);
            if mode == 1 && expected == 2 {
                if let Some(alt) =
                    (0..fields).find(|&i| i != id_idx && i != index && kind_at(i) != 2)
                {
                    index = alt;
                    expected = kind_at(index);
                }
            } else if mode == 2 && expected != 2 {
                if let Some(alt) =
                    (0..fields).find(|&i| i != id_idx && i != index && kind_at(i) == 2)
                {
                    index = alt;
                    expected = kind_at(index);
                }
            }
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
            put32(c, rec, index);
            put32(c, rec.wrapping_add(4), value);
            put32(c, rec.wrapping_add(8), r.next_u32());
            put32(c, rec.wrapping_add(0x0c), kind);
        }
    }

    // --- WScriptFn_CareerCheck. ----------------------------------------------------------------
    // Branches: once-init flag clear/set (TitleId/MsgId 0, trailing byte preserved); count
    // 0/negative/positive/high-word; fill int match/mismatch and float conversion; canOpen answer
    // zero, one and high-word-only non-zero (shown 0/1); type word written before the int register
    // call; registered slot pointer high bits; unwinds at MEM_copy, canOpen and the registration
    // call; whole 64-bit out pointer.

    pair!(
        old_career_check,
        new_career_check,
        ssx3_ee::s10::f_00307020__generated,
        a_wscript_fn_career_check
    );

    #[test]
    fn wscript_fn_career_check_boundary() {
        fakes::boundary(old_career_check, new_career_check, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CAREER);
            seed_common(c, &mut r);
            let initialized = seed % 2 == 1;
            put32(c, GAME_GP.wrapping_add(CAREER_FLAG), initialized as u32);
            fill(c, &mut r, CAREER_TEMPLATE, 3);
            put32(c, GAME_GP.wrapping_add(CAREER_KINDS_GP), 0);
            put32(c, GAME_GP.wrapping_add(CAREER_KINDS_GP + 4), 2);
            let count = count_table()[((seed / 2) % 8) as usize];
            let iters = loop_iters(count).min(8);
            for j in 0..iters {
                let rec = PARAMS + 16 * j;
                let idx = j % 2;
                let expected = if idx == 0 { 0 } else { 2 };
                let kind = match (seed as usize + j as usize) % 4 {
                    0 => expected,
                    1 => 2,
                    2 => 0,
                    _ => 3,
                };
                let val = match (seed + j) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, rec, idx);
                put32(c, rec.wrapping_add(4), val);
                put32(c, rec.wrapping_add(8), r.next_u32());
                put32(c, rec.wrapping_add(0x0c), kind);
            }
            let answer = match (seed / 8) % 5 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => 0x8000_0000_0000_0000,
                _ => full64(&mut r) | 1,
            };
            c.bus.write64(CFG_CAN_OPEN_RET, answer);
            let reg = high_bits(&mut r, seed) | REG_OUT as u64;
            c.bus.write64(CFG_REGISTER_RET, reg);
            let unwind = match (seed / 32) % 4 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                _ => 2,
            };
            put32(c, CTRL_COUNT, 0);
            put32(c, CTRL_UNWIND, unwind);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }

    // --- WorldObjFactory_DeadFade. -------------------------------------------------------------
    // Branches: init clear/set (template words 0..3, trailing byte preserved); count/fill variants
    // with int match/mismatch and float conversion; lookup categories (manager present/absent,
    // missing section, zero tag, object); object missing; active node absent; checkActiveNode
    // 0/nonzero/high-only; allocation whole lane and constructor buffer journal; unwinds at
    // MEM_copy, attach, alloc and constructor; nil copy and whole 64-bit out.

    pair!(
        old_dead_fade,
        new_dead_fade,
        ssx3_ee::s10::f_002fc5d8__generated,
        a_world_obj_factory_dead_fade
    );

    #[test]
    fn world_obj_factory_dead_fade_boundary() {
        fakes::boundary(old_dead_fade, new_dead_fade, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DEAD_FADE);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            if (seed / 3) % 2 == 1 {
                adopt_stale::<WScriptMan>(c, MANAGER);
            }
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(c, GAME_GP.wrapping_add(DEAD_FADE_FLAG), initialized as u32);
            fill(c, &mut r, DEAD_FADE_TEMPLATE, 0x14 / 4);
            if initialized {
                put32(c, DEAD_FADE_TEMPLATE, id);
            }
            seed_table(c, DEAD_FADE_TYPES, DEAD_FADE_FIELDS);
            seed_object_state(c, seed);
            let attach = match seed % 3 {
                0 => 0,
                1 => 1,
                _ => 0x0000_0001_0000_0000,
            };
            c.bus.write64(CFG_ATTACH_RET, attach);
            let alloc = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CFG_ALLOC_RET, alloc);
            seed_params(c, &mut r, seed, DEAD_FADE_FIELDS, 0, id, count);
            let unwind = match (seed / 32) % 5 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                _ => 3,
            };
            put32(c, CTRL_COUNT, 0);
            put32(c, CTRL_UNWIND, unwind);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }

    // --- WorldObjFactory_FlexBridge. -----------------------------------------------------------
    // Branches: init clear/set (template words 0..8, damp `.lit4` word, trailing byte preserved);
    // count/fill variants; lookup categories; object missing; active node absent; attach
    // 0/nonzero/high-only; allocation whole lane and constructor 10-word buffer journal; unwinds
    // at MEM_copy, attach, alloc and constructor; nil copy and whole 64-bit out.

    pair!(
        old_flex_bridge,
        new_flex_bridge,
        ssx3_ee::s10::f_002fcdc8__generated,
        a_world_obj_factory_flex_bridge
    );

    #[test]
    fn world_obj_factory_flex_bridge_boundary() {
        fakes::boundary(old_flex_bridge, new_flex_bridge, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FLEX_BRIDGE);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            if (seed / 3) % 2 == 1 {
                adopt_stale::<WScriptMan>(c, MANAGER);
            }
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(
                c,
                GAME_GP.wrapping_add(FLEX_BRIDGE_FLAG),
                initialized as u32,
            );
            fill(c, &mut r, FLEX_BRIDGE_TEMPLATE, 0x28 / 4);
            if initialized {
                put32(c, FLEX_BRIDGE_TEMPLATE.wrapping_add(0x20), id);
            }
            put32(c, GAME_GP.wrapping_sub(FLEX_BRIDGE_LIT_DAMP), r.next_u32());
            seed_table(c, FLEX_BRIDGE_TYPES, FLEX_BRIDGE_FIELDS);
            seed_object_state(c, seed);
            let attach = match seed % 3 {
                0 => 0,
                1 => 1,
                _ => 0x0000_0001_0000_0000,
            };
            c.bus.write64(CFG_ATTACH_RET, attach);
            let alloc = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CFG_ALLOC_RET, alloc);
            seed_params(
                c,
                &mut r,
                seed,
                FLEX_BRIDGE_FIELDS,
                FLEX_BRIDGE_ID_INDEX,
                id,
                count,
            );
            let unwind = match (seed / 32) % 5 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                _ => 3,
            };
            put32(c, CTRL_COUNT, 0);
            put32(c, CTRL_UNWIND, unwind);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }

    // --- WScriptFn_AddRollerModifier. ----------------------------------------------------------
    // Branches: init clear/set (template words 0..3, `.lit4` Elast, trailing byte preserved);
    // count/fill variants; lookup categories; missing object active-node read; active node absent;
    // isMoveNode 0/nonzero/high-only with signed deltas; addRoller with whole manager fields and
    // 5-word buffer journal; unwinds at MEM_copy, query and addRoller; nil copy and whole 64-bit
    // out.

    pair!(
        old_roller,
        new_roller,
        ssx3_ee::s10::f_002fd250__generated,
        a_wscript_fn_add_roller_modifier
    );

    #[test]
    fn wscript_fn_add_roller_modifier_boundary() {
        fakes::boundary(old_roller, new_roller, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ROLLER);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            if (seed / 3) % 2 == 1 {
                adopt_stale::<WScriptMan>(c, MANAGER);
            }
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(c, GAME_GP.wrapping_add(ROLLER_FLAG), initialized as u32);
            fill(c, &mut r, ROLLER_TEMPLATE, 0x14 / 4);
            if initialized {
                put32(c, ROLLER_TEMPLATE, id);
            }
            put32(c, GAME_GP.wrapping_sub(ROLLER_LIT_ELAST), r.next_u32());
            seed_table(c, ROLLER_TYPES, ROLLER_FIELDS);
            seed_object_state(c, seed);
            seed_move_node(c, &mut r, seed);
            seed_params(c, &mut r, seed, ROLLER_FIELDS, 0, id, count);
            let unwind = match (seed / 32) % 4 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                _ => 2,
            };
            put32(c, CTRL_COUNT, 0);
            put32(c, CTRL_UNWIND, unwind);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }

    // --- WScriptFn_AddMultiSplineModifier. -----------------------------------------------------
    // Branches: init clear/set (template words 0..11, trailing byte preserved); count/fill
    // variants; lookup categories; spline id -1 skip vs set; missing object active-node read;
    // active node absent; isMoveNode 0/nonzero/high-only with signed deltas; addSpline with
    // 13-word buffer journal; unwinds at MEM_copy, query and addSpline; nil copy and whole 64-bit
    // out.

    pair!(
        old_multi,
        new_multi,
        ssx3_ee::s10::f_002fe0c0__generated,
        a_wscript_add_multi_spline_modifier
    );

    #[test]
    fn wscript_add_multi_spline_modifier_boundary() {
        fakes::boundary(old_multi, new_multi, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_MULTI);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            if (seed / 3) % 2 == 1 {
                adopt_stale::<WScriptMan>(c, MANAGER);
            }
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(c, GAME_GP.wrapping_add(MULTI_FLAG), initialized as u32);
            fill(c, &mut r, MULTI_TEMPLATE, 0x34 / 4);
            if initialized {
                put32(c, MULTI_TEMPLATE, id);
            }
            let spline_skip = ((seed / 7) % 2) == 0;
            put32(
                c,
                MULTI_TEMPLATE.wrapping_add(0x04),
                if spline_skip {
                    0xffff_ffff
                } else {
                    r.next_u32() | 1
                },
            );
            seed_table(c, MULTI_TYPES, MULTI_FIELDS);
            seed_object_state(c, seed);
            seed_move_node(c, &mut r, seed);
            seed_params(c, &mut r, seed, MULTI_FIELDS, 0, id, count);
            if loop_iters(count).min(8) >= 2 {
                let rec = PARAMS + 16;
                put32(c, rec, 1);
                put32(
                    c,
                    rec.wrapping_add(4),
                    if spline_skip {
                        0xffff_ffff
                    } else {
                        r.next_u32() | 1
                    },
                );
                put32(c, rec.wrapping_add(8), r.next_u32());
                put32(c, rec.wrapping_add(0x0c), kind_at(1));
            }
            let unwind = match (seed / 32) % 4 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                _ => 2,
            };
            put32(c, CTRL_COUNT, 0);
            put32(c, CTRL_UNWIND, unwind);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }
}

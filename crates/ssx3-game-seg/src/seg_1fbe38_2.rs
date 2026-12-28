//! `seg_1fbe38_2` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-2`): the script functions `AddSplineModifier`, `WorldObjFactory_Hide`,
//! `MissionCommand`, `ObjectExists`, `GetProgressFlagBit` and `AddRailModifier`, in list order.
//!
//! The script manager is read typed (`ssx3_game_base::wscript_state`). The world-cache tag tables,
//! `gp`-relative once-init flags and type tables, the static default records, the shared id buffer
//! and the career-rule flags stay in guest RAM at their real addresses and layouts, reached through
//! the named offsets below. Calls into code that is still register-level stay `call_full` calls by
//! address with whole 64-bit argument lanes (same-unit calls included), so the call logs match the
//! generated bodies'. The parameter record is a Rust `Vec<u32>` read directly from the static
//! template; `MEM_copy` is still called with the old frame's `frame+0x10` scratch destination for
//! the call log (and real guest side effect), but the typed body does not read the copied scratch
//! back. A Rust-filled record is written into that same scratch only when a legacy callee receives
//! its pointer (`cMoveNode_addSpline1` and `cMoveNode_addRail`); the virtual queries and the Hide
//! allocator/constructor are called with arguments only.
//!
//! Floats: the argument loop's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`),
//! matching the old bits; static template constants are stored as their raw bit patterns. Not
//! reproduced on purpose: cycle charges, guest stack frames and saved registers, stale argument
//! registers for callees that ignore them, FPU register leftovers, and event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due). A script parameter index outside the record halts with a diagnostic instead of writing
//! past the old stack buffer (unreached by fixtures and real script data). Kernel services: none.
//! No function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::{the_wscript_man, wscript_inst};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const LUNO_REGISTER_AS_INT: u32 = 0x0022_6610;
const MOVE_ADD_SPLINE: u32 = 0x0035_5ad0;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const HIDE_CTOR: u32 = 0x0035_0e90;
const WSCRIPT_MAN_MISSION_COMMAND: u32 = 0x0030_a868;
const MOVE_ADD_RAIL: u32 = 0x0035_5e38;

// --- Guest data, constants and named offsets. --------------------------------------------------

/// World-cache lookup: root at `gp+0x16c8`, sections list at `root+8`, section entries at
/// `section+0x1c`; id `-1` is the script manager's current instance (`manager+0x290`, read
/// typed; the fixtures write these words).
#[cfg(test)]
const GP_MANAGER: u32 = 0x0ce8;
#[cfg(test)]
const MANAGER_INSTANCE: u32 = 0x290;

/// `tInstanceRecord::m_pActiveNode` and `cInstanceNode` vtable (+0xc).
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;

/// Virtual slots (`{i16 delta; i16; u32 fn}`): deleting destructor at `+8`, `isType(type)` at
/// `+0x50`, `isMoveNode()` at `+0x80`.
const VT_DESTRUCTOR: u32 = 0x08;
const VT_IS_TYPE: u32 = 0x50;
const VT_IS_MOVE_NODE: u32 = 0x80;

const ATYPE_HIDE: u32 = 0x10;
const ATYPE_DEAD: u32 = 0x06;
const DELETE_FLAGS: u32 = 3;

/// A luno result slot: type word at `+8`; `luno_gLunoNil` is 12 bytes at `0x004d0000 - 0x6f68`.
const LUNO_TYPE: u32 = 0x08;
const LUNO_TYPE_INT: u32 = 1;
const LUNO_TYPE_FLOAT: u32 = 2;
const LUNO_NIL: u32 = 0x004c_9098;

// AddSplineModifier (`0x2fded0`).
const SPLINE_INIT_FLAG: u32 = 0x2524;
const SPLINE_TEMPLATE: u32 = 0x004f_b778;
const SPLINE_KINDS: u32 = 0x0044_61d8;
const SPLINE_FILL_HEAD: u32 = 0x002f_df98;
const SPLINE_WORDS: usize = 12;
const SPLINE_COPY_LEN: u32 = 0x30;

// WorldObjFactory_Hide (`0x2ffb50`): the 8-byte defaults at `gp+0x2558`, flag at `gp+0x2560`.
const HIDE_INIT_FLAG: u32 = 0x2560;
const HIDE_TEMPLATE: u32 = 0x2558;
const HIDE_KINDS: u32 = 0x0b20;
const HIDE_FILL_HEAD: u32 = 0x002f_fbd8;
const HIDE_WORDS: usize = 2;
const HIDE_COPY_LEN: u32 = 8;
const HIDE_ALLOC_SIZE: u32 = 0x1c;
const HIDE_ALLOC_NAME: u32 = 0x004a_3c18;

// WScriptFn_MissionCommand (`0x3012f0`).
const MISSION_INIT_FLAG: u32 = 0x25c8;
const MISSION_TEMPLATE: u32 = 0x004f_bbe0;
const MISSION_KINDS: u32 = 0x0b80;
const MISSION_FILL_HEAD: u32 = 0x0030_1378;
const MISSION_WORDS: usize = 3;
const MISSION_COPY_LEN: u32 = 0x0c;

// WScriptFn_ObjectExists (`0x303130`): shared 12-byte id buffer at `D_004FBC50`.
const OBJECT_EXISTS_INIT_FLAG: u32 = 0x26c4;
const OBJECT_EXISTS_IDS: u32 = 0x004f_bc50;
const OBJECT_EXISTS_KINDS: u32 = 0x0c28;
const OBJECT_EXISTS_FILL_HEAD: u32 = 0x0030_31c0;
const OBJECT_EXISTS_WORDS: usize = 3;
const OBJECT_EXISTS_COPY_LEN: u32 = 0x0c;

// WScriptFn_GetProgressFlagBit (`0x3061b0`): 8-byte defaults at `gp+0x2790`, init flag at
// `gp+0x2798`, rule flags at `0x005308d0`.
const PROGRESS_INIT_FLAG: u32 = 0x2798;
const PROGRESS_BLOCK: u32 = 0x2790;
const PROGRESS_KINDS: u32 = 0x0cb8;
const PROGRESS_FILL_HEAD: u32 = 0x0030_6218;
const PROGRESS_WORDS: usize = 2;
const PROGRESS_COPY_LEN: u32 = 8;
const PROGRESS_FLAGS: u32 = 0x0053_08d0;

// WScriptFn_AddRailModifier (`0x2ff1c8`).
const RAIL_INIT_FLAG: u32 = 0x2540;
const RAIL_TEMPLATE: u32 = 0x004f_ba28;
const RAIL_KINDS: u32 = 0x0044_6470;
const RAIL_FILL_HEAD: u32 = 0x002f_f268;
const RAIL_WORDS: usize = 4;
const RAIL_COPY_LEN: u32 = 0x10;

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

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old unaligned 8-byte copy followed by
/// the 32-bit store of the third word.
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

/// Resolve a world-script instance id: `-1` is the script manager's current instance, otherwise
/// the low byte selects a cache section and the rest an entry whose packed handle (`memloc`) is
/// decoded as `(value >> 8) << 2`; missing sections/entries/handles yield 0.
fn lookup_instance(c: &mut Cpu, id: u32) -> u32 {
    if id == 0xffff_ffff {
        return wscript_inst(c);
    }
    find_instance(c, id)
}

/// Read a static record from guest RAM into a Rust value.
fn read_words(c: &mut Cpu, addr: u32, words: usize) -> Vec<u32> {
    let mut rec = Vec::with_capacity(words);
    for i in 0..words {
        rec.push(rd32(c, addr.wrapping_add((i as u32) * 4)));
    }
    rec
}

/// Store a Rust record into the guest stack scratch a legacy callee reads through its pointer.
fn write_record(c: &mut Cpu, dst: u32, rec: &[u32]) {
    for (i, &w) in rec.iter().enumerate() {
        c.sw(dst.wrapping_add((i as u32) * 4), w as u64);
    }
}

/// The parameter loop shared by the script functions: each `(idx, val, type)` entry at `params`
/// (count `count`) stores its value into `rec[idx]`, converting an int to a PS2 float when the
/// type table says `eLunoVar_Float` and the entry's type does not match.
fn fill_record(c: &mut Cpu, rec: &mut [u32], count: u64, params: u64, types: u32, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut rec_full = params;
    loop {
        let ent = rec_full as u32;
        let idx = rd32(c, ent);
        let kind = rd32(c, ent.wrapping_add(0x0c));
        let expected = rd32(c, types.wrapping_add(idx.wrapping_shl(2)));
        let raw = rd32(c, ent.wrapping_add(4));
        let bits = if kind == expected || expected != LUNO_TYPE_FLOAT {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        let slot = idx as usize;
        if slot < rec.len() {
            rec[slot] = bits;
        } else {
            (c.hooks.fatal)(c, head, "script argument index outside record");
            return;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        let more = remaining != 0;
        rec_full = sx((rec_full as u32).wrapping_add(0x10));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Read a `{i16 delta; u16; u32 fn}` virtual slot of `node` (`vt = *(node + 0xc)`) and call it
/// with `this = node + delta`, the optional `a1` word, and the remaining lanes zero.
fn call_vslot(c: &mut Cpu, node: u32, slot: u32, a1: u64) -> R<u64> {
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = rd32(c, vt.wrapping_add(slot.wrapping_add(4)));
    let this = sx(node.wrapping_add(delta));
    call_full(c, func, [this, a1, 0, 0, 0, 0, 0, 0])
}

/// Set the luno result slot `self + 8` to type 1, call `LunoVMRegister_AsInt(self)` with the
/// whole 64-bit `self` pointer, and store `value`'s low word at the returned address.
fn store_int_result(c: &mut Cpu, self_full: u64, value: u32) -> R<()> {
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), LUNO_TYPE_INT as u64);
    let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(ptr as u32, value as u64);
    Ok(())
}

// --- WScriptFn_AddSplineModifier (0x002fded0). ------------------------------------------------

/// `V3 WScriptFn_AddSplineModifier(out, n, params)` (0x2fded0, `AddSplineFunc`): builds the
/// 48-byte spline description from the static defaults and the script arguments, resolves the
/// instance named by its first word (with `-1` the manager's current instance), and when the
/// second word is not `-1`, the instance has an active node and that node answers `isMoveNode`
/// non-zero, calls `cMoveNode_addSpline1(node, record)`. Copies the static nil result to `out`
/// and returns the whole incoming `out` pointer.
pub fn wscript_fn_add_spline_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        if rd32(c, gp.wrapping_add(SPLINE_INIT_FLAG)) == 0 {
            let t = SPLINE_TEMPLATE;
            c.sw(t, 0xffff_ffff);
            c.sw(t.wrapping_add(4), 0xffff_ffff);
            c.sw(t.wrapping_add(8), 1);
            c.sw(t.wrapping_add(0x0c), 3);
            c.sw(t.wrapping_add(0x10), 0x41a0_0000);
            c.sw(t.wrapping_add(0x14), 0);
            c.sw(t.wrapping_add(0x18), 0);
            c.sw(t.wrapping_add(0x1c), 0);
            c.sw(t.wrapping_add(0x20), 1);
            c.sw(t.wrapping_add(0x24), 0);
            c.sw(t.wrapping_add(0x28), 0);
            c.sw(gp.wrapping_add(SPLINE_INIT_FLAG), 1);
        }
        let mut rec = read_words(c, SPLINE_TEMPLATE, SPLINE_WORDS);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(
            c,
            MEM_COPY,
            &[buf_ptr, SPLINE_TEMPLATE, SPLINE_COPY_LEN][..],
        )?;
        fill_record(c, &mut rec, count, params, SPLINE_KINDS, SPLINE_FILL_HEAD);

        let instance = lookup_instance(c, rec[0]);
        if rec[1] != 0xffff_ffff {
            let node = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE_NODE));
            if node != 0 {
                let movable = call_vslot(c, node, VT_IS_MOVE_NODE, 0)?;
                if movable != 0 {
                    write_record(c, buf_ptr, &rec);
                    call_full(
                        c,
                        MOVE_ADD_SPLINE,
                        [sx(node), sx(buf_ptr), 0, 0, 0, 0, 0, 0],
                    )?;
                }
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_Hide (0x002ffb50). -------------------------------------------------------

/// `V3 WorldObjFactory_Hide(out, n, params)` (0x2ffb50, `HideInstanceFunc`): builds the 8-byte
/// hide parameter block from the static defaults and the script arguments and resolves the
/// instance named by its first word. A missing instance does nothing. Otherwise its active node,
/// when present, is skipped if it answers `isType(0x10)` or `isType(6)` non-zero, and otherwise
/// deleted (destructor slot `+8` with flags 3); a `Hide` node (0x1c bytes, name `0x004a3c18`) is
/// then allocated on the instance. Copies the static nil result to `out` and returns the whole
/// incoming `out` pointer.
pub fn world_obj_factory_hide(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, frame| {
        if rd32(c, gp.wrapping_add(HIDE_INIT_FLAG)) == 0 {
            c.sw(gp.wrapping_add(HIDE_TEMPLATE), 0xffff_ffff);
            c.sw(gp.wrapping_add(HIDE_INIT_FLAG), 1);
        }
        let src = gp.wrapping_add(HIDE_TEMPLATE);
        let mut rec = read_words(c, src, HIDE_WORDS);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf_ptr, src, HIDE_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(HIDE_KINDS),
            HIDE_FILL_HEAD,
        );

        let instance = lookup_instance(c, rec[0]);
        if instance != 0 {
            let node = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE_NODE));
            let mut hide = true;
            if node != 0 {
                if call_vslot(c, node, VT_IS_TYPE, ATYPE_HIDE as u64)? != 0 {
                    hide = false;
                } else if call_vslot(c, node, VT_IS_TYPE, ATYPE_DEAD as u64)? != 0 {
                    hide = false;
                } else {
                    call_vslot(c, node, VT_DESTRUCTOR, DELETE_FLAGS as u64)?;
                }
            }
            if hide {
                let alloc = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [
                        HIDE_ALLOC_SIZE as u64,
                        sx(HIDE_ALLOC_NAME),
                        0x2000_0000u64,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                call_full(c, HIDE_CTOR, [alloc, sx(instance), 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_MissionCommand (0x003012f0). ---------------------------------------------------

/// `int* WScriptFn_MissionCommand(out, n, params)` (0x3012f0, `MissionFunc`): builds the
/// 12-byte mission command block from the static defaults and the script arguments. When the
/// mission id is not `-1`, calls `WScriptMan_MissionCommand(manager, id, cmd, -1)` and stores
/// its low-word result as an int script value in `out` (`type = 1` at `+8`); otherwise copies
/// the static nil value into `out`. Returns the whole incoming `out` pointer.
pub fn wscript_fn_mission_command(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(MISSION_INIT_FLAG)) == 0 {
            c.sw(MISSION_TEMPLATE, 0xffff_ffff);
            c.sw(MISSION_TEMPLATE.wrapping_add(4), 0xffff_ffff);
            c.sw(gp.wrapping_add(MISSION_INIT_FLAG), 1);
        }
        let mut rec = read_words(c, MISSION_TEMPLATE, MISSION_WORDS);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(
            c,
            MEM_COPY,
            &[buf_ptr, MISSION_TEMPLATE, MISSION_COPY_LEN][..],
        )?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(MISSION_KINDS),
            MISSION_FILL_HEAD,
        );

        if rec[0] != 0xffff_ffff {
            let manager = sx(the_wscript_man(c));
            let result = call_full(
                c,
                WSCRIPT_MAN_MISSION_COMMAND,
                [manager, sx(rec[0]), sx(rec[1]), u64::MAX, 0, 0, 0, 0],
            )?;
            store_int_result(c, out_full, result as u32)?;
        } else {
            write_nil(c, out);
        }
        Ok(out_full)
    })
}

// --- WScriptFn_ObjectExists (0x00303130). -----------------------------------------------------

/// `V3* WScriptFn_ObjectExists(out, n, params)` (0x303130, `HasActiveObjectFunc`): builds the
/// 12-byte instance-id block from the shared `D_004FBC50` defaults (initialised on the first
/// call to `{-1, 1, ...}`) and the script arguments, resolves the instance named by its first
/// word, and stores `1` iff the instance exists and its active-node word (`+0xc`) is non-zero,
/// as an int script value in `out` (`type = 1` at `+8`). Returns the whole incoming `out`.
pub fn wscript_fn_object_exists(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(OBJECT_EXISTS_INIT_FLAG)) == 0 {
            c.sw(OBJECT_EXISTS_IDS, 0xffff_ffff);
            c.sw(OBJECT_EXISTS_IDS.wrapping_add(4), 1);
            c.sw(gp.wrapping_add(OBJECT_EXISTS_INIT_FLAG), 1);
        }
        let mut rec = read_words(c, OBJECT_EXISTS_IDS, OBJECT_EXISTS_WORDS);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(
            c,
            MEM_COPY,
            &[buf_ptr, OBJECT_EXISTS_IDS, OBJECT_EXISTS_COPY_LEN][..],
        )?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(OBJECT_EXISTS_KINDS),
            OBJECT_EXISTS_FILL_HEAD,
        );

        let instance = lookup_instance(c, rec[0]);
        let live = instance != 0 && rd32(c, instance.wrapping_add(INSTANCE_ACTIVE_NODE)) != 0;
        store_int_result(c, out_full, live as u32)?;
        Ok(out_full)
    })
}

// --- WScriptFn_GetProgressFlagBit (0x003061b0). -----------------------------------------------

/// `int* WScriptFn_GetProgressFlagBit(out, n, params)` (0x3061b0, `IsIconEnabledFunc`): builds
/// the 8-byte block from the static defaults at `gp+0x2790` (first call sets the first word to
/// 0) and the script arguments. The first word selects bits 6 (0), 8 (1) or 7 (2) of the rule
/// word `0x005308d0`; the answer is 1 when that bit is clear, 0 when set, and any other value
/// gives 1. Stores it as an int script value in `out` (`type = 1` at `+8`) and returns the whole
/// incoming `out`.
pub fn wscript_fn_get_progress_flag_bit(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(PROGRESS_INIT_FLAG)) == 0 {
            c.sw(gp.wrapping_add(PROGRESS_BLOCK), 0);
            c.sw(gp.wrapping_add(PROGRESS_INIT_FLAG), 1);
        }
        let src = gp.wrapping_add(PROGRESS_BLOCK);
        let mut rec = read_words(c, src, PROGRESS_WORDS);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf_ptr, src, PROGRESS_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(PROGRESS_KINDS),
            PROGRESS_FILL_HEAD,
        );

        let flags = rd32(c, PROGRESS_FLAGS) as i32;
        let enabled = match rec[0] {
            0 => (((flags >> 6) & 1) == 0) as u32,
            1 => (((flags >> 8) & 1) == 0) as u32,
            2 => (((flags >> 7) & 1) == 0) as u32,
            _ => 1,
        };
        store_int_result(c, out_full, enabled)?;
        Ok(out_full)
    })
}

// --- WScriptFn_AddRailModifier (0x002ff1c8). --------------------------------------------------

/// `V3 WScriptFn_AddRailModifier(out, n, params)` (0x2ff1c8, `AddRailFunc`): builds the 16-byte
/// rail record from the static defaults and the script arguments, resolves the instance named by
/// its first word, and when the rail id (second word) is not `-1`, the instance has an active
/// node and that node answers `isMoveNode` non-zero, calls `cMoveNode_addRail(node, record)`.
/// Copies the static nil result to `out` and returns the whole incoming `out` pointer.
pub fn wscript_fn_add_rail_modifier(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(RAIL_INIT_FLAG)) == 0 {
            let t = RAIL_TEMPLATE;
            c.sw(t, 0xffff_ffff);
            c.sw(t.wrapping_add(4), 0xffff_ffff);
            c.sw(t.wrapping_add(8), 0xffff_ffff);
            c.sw(gp.wrapping_add(RAIL_INIT_FLAG), 1);
        }
        let mut rec = read_words(c, RAIL_TEMPLATE, RAIL_WORDS);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf_ptr, RAIL_TEMPLATE, RAIL_COPY_LEN][..])?;
        fill_record(c, &mut rec, count, params, RAIL_KINDS, RAIL_FILL_HEAD);

        let instance = lookup_instance(c, rec[0]);
        if rec[1] != 0xffff_ffff {
            let node = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE_NODE));
            if node != 0 {
                let movable = call_vslot(c, node, VT_IS_MOVE_NODE, 0)?;
                if movable != 0 {
                    write_record(c, buf_ptr, &rec);
                    call_full(c, MOVE_ADD_RAIL, [sx(node), sx(buf_ptr), 0, 0, 0, 0, 0, 0])?;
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
        ret(c);
    }
}

fn a_wscript_fn_add_spline_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_spline_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_hide(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_hide(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_mission_command(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_mission_command(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_object_exists(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_object_exists(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_progress_flag_bit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_progress_flag_bit(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_add_rail_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_rail_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_ded0,
        a_wscript_fn_add_spline_modifier,
        "WScriptFn_AddSplineModifier",
    ),
    (
        0x002f_fb50,
        a_world_obj_factory_hide,
        "WorldObjFactory_Hide",
    ),
    (
        0x0030_12f0,
        a_wscript_fn_mission_command,
        "WScriptFn_MissionCommand",
    ),
    (
        0x0030_3130,
        a_wscript_fn_object_exists,
        "WScriptFn_ObjectExists",
    ),
    (
        0x0030_61b0,
        a_wscript_fn_get_progress_flag_bit,
        "WScriptFn_GetProgressFlagBit",
    ),
    (
        0x002f_f1c8,
        a_wscript_fn_add_rail_modifier,
        "WScriptFn_AddRailModifier",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    const GP_WORLD_CACHE: u32 = 0x16c8;
    const SECTION_ENTRIES: u32 = 0x1c;
    const WORLD_SECTIONS: u32 = 0x08;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_2`).
    const GATE: u32 = DATA + 0x4490;
    const MAGIC: u32 = 0x5e31_0007;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const CTRL_COUNT: u32 = FX + 0x10;
    const CTRL_UNWIND: u32 = FX + 0x14;
    const CFG_IS16_RET: u32 = FX + 0x40;
    const CFG_IS6_RET: u32 = FX + 0x48;
    const CFG_ALLOC_RET: u32 = FX + 0x50;
    const CFG_MISSION_RET: u32 = FX + 0x58;
    const CFG_UNARY_RET: u32 = FX + 0x60;
    const JOURNAL_CTOR: u32 = FX + 0x100;
    const JOURNAL_BUFFER: u32 = FX + 0x140;
    const PARAMS: u32 = FX + 0x1000;
    const OUT: u32 = FX + 0x2000;
    const MANAGER: u32 = FX + 0x3000;
    const INST0: u32 = FX + 0x3500;
    const INST1: u32 = FX + 0x3600;
    const NODE0: u32 = FX + 0x3700;
    const VT0: u32 = FX + 0x3800;
    const CACHE: u32 = FX + 0x4000;
    const ROOT: u32 = FX + 0x4100;
    const SECTIONS: u32 = FX + 0x4200;
    const SECTION0: u32 = FX + 0x4300;
    const ENTRIES: u32 = FX + 0x4400;

    /// Real leaves used as the fixture's virtual targets (gated here, so only the call and the
    /// configured answer are observed).
    const VT_UNARY: u32 = 0x0014_06c8;
    const VT_TYPE: u32 = 0x0014_06c0;

    const ID_CASES: [u32; 8] = [
        0xffff_ffff,
        0x0000_0000,
        0x0000_0100,
        0x0000_0200,
        0x0000_0300,
        0x0000_0400,
        0x0000_0001,
        0x0000_0101,
    ];
    const COUNTS: [u64; 8] = [
        0,
        1,
        2,
        3,
        4,
        u64::MAX,
        0x8000_0000_0000_0000,
        0x0000_0001_0000_0001,
    ];
    const SPLINE_IDS: [u32; 4] = [0xffff_ffff, 0, 0x0000_0001, 0x8000_0000];
    const RAIL_IDS: [u32; 6] = [0xffff_ffff, 0, 1, 0x8000_0000, 0x7fff_ffff, 0x1234_5678];
    const MISSION_IDS: [u32; 6] = [0xffff_ffff, 0, 1, 0x8000_0000, 0x7fff_ffff, 0x1234_5678];
    const KEY_CASES: [u32; 8] = [
        0,
        1,
        2,
        3,
        0xffff_ffff,
        0x8000_0000,
        0x7fff_ffff,
        0x1234_5678,
    ];

    // --- Gated fake callees. -------------------------------------------------------------------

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

    /// `isType(type)` queries of WorldObjFactory_Hide (`a1` is 0x10 or 6).
    fn fake_type_query(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_type_query),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        let ty = c.g[A1][0] as u32;
        let res = if ty == ATYPE_HIDE {
            c.bus.read64(CFG_IS16_RET)
        } else if ty == ATYPE_DEAD {
            c.bus.read64(CFG_IS6_RET)
        } else {
            0
        };
        c.g[V0][0] = res;
        c.pc = c.g[RA][0] as u32;
    }

    /// Unary query (`isMoveNode`) and the Hide destructor slot.
    fn fake_unary_query(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_unary_query),
                ssx3_ee::s01::f_001406c8__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_UNARY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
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

    fn fake_hide_ctor(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hide_ctor),
                ssx3_ee::s11::f_00350e90__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.bus.write64(JOURNAL_CTOR, c.g[A0][0]);
        c.bus.write64(JOURNAL_CTOR.wrapping_add(8), c.g[A1][0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_spline(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_spline),
                ssx3_ee::s11::f_00355ad0__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..SPLINE_WORDS as u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_BUFFER.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_rail(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_rail),
                ssx3_ee::s11::f_00355e38__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..RAIL_WORDS as u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_BUFFER.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mission_cmd(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mission_cmd),
                ssx3_ee::s10::f_0030a868__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_MISSION_RET);
        c.pc = c.g[RA][0] as u32;
    }

    /// `LunoVMRegister_AsInt`: returns its whole 64-bit `a0` like the real leaf.
    fn fake_register_as_int(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_register_as_int),
                ssx3_ee::s05::f_00226610__generated,
            );
        }
        if !begin_fake(c) {
            return;
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_type_query,
                prev_cell(fake_type_query),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C8),
                fake_unary_query,
                prev_cell(fake_unary_query),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A868),
                fake_mission_cmd,
                prev_cell(fake_mission_cmd),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226610),
                fake_register_as_int,
                prev_cell(fake_register_as_int),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00350E90),
                fake_hide_ctor,
                prev_cell(fake_hide_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355AD0),
                fake_add_spline,
                prev_cell(fake_add_spline),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355E38),
                fake_add_rail,
                prev_cell(fake_add_rail),
            );
        });
        put32(c, GATE, MAGIC);
    }

    // --- Fixture helpers. ---------------------------------------------------------------------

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

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0x0000_0001_0000_0000,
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
        c.bus.write64(RESULT_PC, 0);
        c.g[GP][0] = if seed % 4 == 0 {
            0xdead_beef_0000_0000u64 | GAME_GP as u64
        } else {
            sx(GAME_GP)
        };
        arm(c);
        r
    }

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            let w = r.next_u32();
            put32(c, LUNO_NIL.wrapping_add(4 * i), w);
        }
    }

    fn seed_template(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for i in 0..words {
            let w = r.next_u32();
            put32(c, addr.wrapping_add(4 * i), w);
        }
    }

    fn seed_types(c: &mut Cpu, addr: u32, vals: &[u32]) {
        for (i, &v) in vals.iter().enumerate() {
            put32(c, addr.wrapping_add(4 * i as u32), v);
        }
    }

    fn put_record(c: &mut Cpu, i: u32, idx: u32, val: u32, kind: u32) {
        let p = PARAMS.wrapping_add(16 * i);
        put32(c, p, idx);
        put32(c, p.wrapping_add(4), val);
        put32(c, p.wrapping_add(8), 0);
        put32(c, p.wrapping_add(0x0c), kind);
    }

    fn packed(addr: u32, low: u8) -> u32 {
        ((addr >> 2) << 8) | low as u32
    }

    fn seed_world(c: &mut Cpu, mgr_inst: u32, tag0: u32, tag1: u32, tag2: u32) {
        put32(c, GAME_GP.wrapping_add(GP_WORLD_CACHE), CACHE);
        put32(c, CACHE, ROOT);
        hold_live::<World>(c, CACHE);
        put32(c, ROOT.wrapping_add(WORLD_SECTIONS), SECTIONS);
        put32(c, SECTIONS, SECTION0);
        put32(c, SECTIONS.wrapping_add(4), 0);
        put32(c, SECTION0.wrapping_add(SECTION_ENTRIES), ENTRIES);
        put32(c, ENTRIES, tag0);
        put32(c, ENTRIES.wrapping_add(4), tag1);
        put32(c, ENTRIES.wrapping_add(8), tag2);
        put32(c, ENTRIES.wrapping_add(12), 0);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), mgr_inst);
    }

    fn delta_for(seed: u32, salt: u32) -> i16 {
        match seed.wrapping_add(salt.wrapping_mul(17)) % 4 {
            0 => 0,
            1 => 4,
            2 => -4,
            _ => 0x10,
        }
    }

    fn seed_node_queries(c: &mut Cpu, seed: u32) {
        put32(c, NODE0.wrapping_add(NODE_VTABLE), VT0);
        let d0 = delta_for(seed, 1);
        put16(c, VT0.wrapping_add(VT_IS_MOVE_NODE), d0 as u16);
        put32(c, VT0.wrapping_add(VT_IS_MOVE_NODE + 4), VT_UNARY);
        let d1 = delta_for(seed, 2);
        put16(c, VT0.wrapping_add(VT_IS_TYPE), d1 as u16);
        put32(c, VT0.wrapping_add(VT_IS_TYPE + 4), VT_TYPE);
        let d2 = delta_for(seed, 3);
        put16(c, VT0.wrapping_add(VT_DESTRUCTOR), d2 as u16);
        put32(c, VT0.wrapping_add(VT_DESTRUCTOR + 4), VT_UNARY);
    }

    fn set_ctrl(
        c: &mut Cpu,
        is16: u64,
        is6: u64,
        alloc: u64,
        mission: u64,
        unary: u64,
        unwind: u32,
    ) {
        put64(c, CFG_IS16_RET, is16);
        put64(c, CFG_IS6_RET, is6);
        put64(c, CFG_ALLOC_RET, alloc);
        put64(c, CFG_MISSION_RET, mission);
        put64(c, CFG_UNARY_RET, unary);
        put32(c, CTRL_COUNT, 0);
        put32(c, CTRL_UNWIND, unwind);
    }

    fn seed_instances(c: &mut Cpu, active_sel: u32) {
        let a0 = if matches!(active_sel % 4, 1 | 3) {
            NODE0
        } else {
            0
        };
        let a1 = if matches!((active_sel + 1) % 4, 1 | 3) {
            NODE0
        } else {
            0
        };
        put32(c, INST0.wrapping_add(INSTANCE_ACTIVE_NODE), a0);
        put32(c, INST1.wrapping_add(INSTANCE_ACTIVE_NODE), a1);
    }

    fn seed_scene(c: &mut Cpu, r: &mut Rng, seed: u32, with_node: bool) -> u32 {
        if with_node {
            seed_node_queries(c, seed);
        }
        let id_case = ((seed / 2) % 8) as usize;
        let mgr = if id_case == 0 && (seed / 32) % 2 == 0 {
            INST0
        } else if id_case == 0 {
            0
        } else {
            INST0
        };
        seed_world(
            c,
            mgr,
            packed(INST0, r.next_u32() as u8),
            packed(INST1, r.next_u32() as u8),
            0x55,
        );
        seed_instances(c, (seed / 16) % 4);
        ID_CASES[id_case]
    }

    // --- Pairs. -------------------------------------------------------------------------------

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

    // --- WScriptFn_AddSplineModifier. ---------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0..10 written, trailing tag word
    // preserved); count 0/1/2/3/4/negative/high-word; fill int match/mismatch and float
    // conversion (all 12 record words journaled through addSpline); id lookup -1/manager,
    // valid instance, missing section, zero/low-only handle; spline id -1 skip vs set; instance
    // 0 (reads address 0xc), active 0, active node with `isMoveNode` false/true/high-only;
    // `cMoveNode_addSpline1` with whole sign-extended node and stack record pointer; unwinds at
    // the query and at addSpline; nil copy and whole 64-bit returned out pointer. Not reached:
    // out-of-record parameter index (typed halts) and event back-edge delivery.

    pair!(
        old_add_spline,
        new_add_spline,
        ssx3_ee::s10::f_002fded0__generated,
        a_wscript_fn_add_spline_modifier
    );

    #[test]
    fn wscript_fn_add_spline_modifier_boundary() {
        fakes::boundary(old_add_spline, new_add_spline, 512, &|c, seed| {
            let mut r = prepare(c, seed, 0x2fded0, 0x002f_ded0);
            seed_nil(c, &mut r);
            let flag = seed % 2;
            put32(c, GAME_GP.wrapping_add(SPLINE_INIT_FLAG), flag);
            seed_template(c, &mut r, SPLINE_TEMPLATE, SPLINE_WORDS as u32);
            let id = seed_scene(c, &mut r, seed, true);
            let spline = SPLINE_IDS[((seed / 32) % 4) as usize];
            if flag == 1 {
                put32(c, SPLINE_TEMPLATE, id);
                put32(c, SPLINE_TEMPLATE.wrapping_add(4), spline);
            }
            let types = [0u32, 0, 2, 1, 2, 0, 2, 1, 0, 2, 1, 0];
            seed_types(c, SPLINE_KINDS, &types);
            put_record(c, 0, 0, id, 0);
            put_record(c, 1, 1, spline, 0);
            for j in 2..4u32 {
                let idx = 2 + ((seed / 4 + j) % 10);
                let expected = types[idx as usize];
                let kind = match (seed + j) % 3 {
                    0 => expected,
                    1 => (expected + 1) % 3,
                    _ => {
                        if expected == 2 {
                            0
                        } else {
                            2
                        }
                    }
                };
                let val = match (seed + j) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put_record(c, j, idx, val, kind);
            }
            let unary = match (seed / 128) % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            };
            let unwind = match ((seed / 256) % 2, (seed / 64) % 2) {
                (0, _) => u32::MAX,
                (_, 0) => 0,
                _ => 1,
            };
            set_ctrl(c, 0, 0, 0, 0, unary, unwind);
            let count = COUNTS[((seed / 16) % 8) as usize];
            fill(c, &mut r, OUT, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }

    // --- WorldObjFactory_Hide. ----------------------------------------------------------------
    // Branches: once-init flag clear/set (word 0 set -1, word 1 preserved); count/fill variants
    // with int match/mismatch and float conversion; id lookup all cases (-1 manager, valid
    // instance, low-only/zero handle, missing section); instance 0 early skip; active node 0
    // (alloc+ctor), `isType(0x10)` / `isType(6)` false/true/low and high-only values; destructor
    // slot +8 with flags 3; allocation whole 64-bit result journaled through the constructor
    // along with the instance; unwinds at query, destructor, allocation and constructor; nil
    // copy and whole 64-bit returned out pointer. Not reached: out-of-record parameter index and
    // event back-edge delivery.

    pair!(
        old_hide,
        new_hide,
        ssx3_ee::s10::f_002ffb50__generated,
        a_world_obj_factory_hide
    );

    #[test]
    fn world_obj_factory_hide_boundary() {
        fakes::boundary(old_hide, new_hide, 384, &|c, seed| {
            let mut r = prepare(c, seed, 0x2ffb50, 0x002f_fb50);
            seed_nil(c, &mut r);
            let flag = seed % 2;
            put32(c, GAME_GP.wrapping_add(HIDE_INIT_FLAG), flag);
            let src = GAME_GP.wrapping_add(HIDE_TEMPLATE);
            seed_template(c, &mut r, src, HIDE_WORDS as u32);
            let id = seed_scene(c, &mut r, seed, true);
            if flag == 1 {
                put32(c, src, id);
            }
            let conv_id = (seed / 4) % 5 == 0;
            seed_types(c, GAME_GP.wrapping_add(HIDE_KINDS), &[2, 0]);
            if conv_id {
                put_record(c, 0, 0, 0, 0);
            } else {
                put_record(c, 0, 0, id, 2);
            }
            for j in 1..4u32 {
                let val = match (seed + j) % 4 {
                    0 => 0x8000_0001,
                    1 => 0,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let kind = match (seed + j) % 3 {
                    0 => 0,
                    1 => 2,
                    _ => 3,
                };
                put_record(c, j, 1, val, kind);
            }
            let is16 = match (seed / 8) % 3 {
                0 => 0,
                1 => 1,
                _ => 0x0000_0001_0000_0000,
            };
            let is6 = match (seed / 24) % 3 {
                0 => 0,
                1 => 1,
                _ => 0x0000_0001_0000_0000,
            };
            let alloc = match seed % 4 {
                0 => 0x0000_0001_0000_0000u64,
                1 => 0x1234_5678_9abc_def0,
                2 => 0xffff_ffff_8000_0000,
                _ => full64(&mut r),
            };
            let unwind = match (seed / 32) % 6 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => 4,
            };
            set_ctrl(c, is16, is6, alloc, 0, 0, unwind);
            let count = COUNTS[((seed / 2) % 8) as usize];
            fill(c, &mut r, OUT, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }

    // --- WScriptFn_MissionCommand. ------------------------------------------------------------
    // Branches: once-init flag clear/set (words 0/1 set -1, tag word preserved); count/fill
    // variants with id raw, cmd raw/conversion and index-2 match/mismatch; id `-1` nil copy vs
    // other ids passed sign-extended with manager and cmd and `-1`; `WScriptMan_MissionCommand`
    // result stored as int (type word at +8); whole 64-bit returned out pointer; unwinds at the
    // manager call and at the int registration call (after the type write). Not reached:
    // out-of-record parameter index and event back-edge delivery.

    pair!(
        old_mission,
        new_mission,
        ssx3_ee::s10::f_003012f0__generated,
        a_wscript_fn_mission_command
    );

    #[test]
    fn wscript_fn_mission_command_boundary() {
        fakes::boundary(old_mission, new_mission, 384, &|c, seed| {
            let mut r = prepare(c, seed, 0x3012f0, 0x0030_12f0);
            seed_nil(c, &mut r);
            let flag = seed % 2;
            put32(c, GAME_GP.wrapping_add(MISSION_INIT_FLAG), flag);
            seed_template(c, &mut r, MISSION_TEMPLATE, MISSION_WORDS as u32);
            let id = MISSION_IDS[((seed / 2) % 6) as usize];
            let cmd = match (seed / 4) % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            if flag == 1 {
                put32(c, MISSION_TEMPLATE, id);
                put32(c, MISSION_TEMPLATE.wrapping_add(4), cmd);
            }
            put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
            seed_types(c, GAME_GP.wrapping_add(MISSION_KINDS), &[0, 2, 0]);
            put_record(c, 0, 0, id, 0);
            let cmd_kind = match (seed / 8) % 3 {
                0 => 2,
                1 => 0,
                _ => 3,
            };
            put_record(c, 1, 1, cmd, cmd_kind);
            for j in 2..4u32 {
                let kind = match (seed + j) % 3 {
                    0 => 0,
                    1 => 2,
                    _ => 3,
                };
                let val = match (seed + j) % 4 {
                    0 => 0x8000_0001,
                    1 => 0,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put_record(c, j, 2, val, kind);
            }
            let ret = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => full64(&mut r),
            };
            let unwind = match (seed / 32) % 4 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                _ => u32::MAX,
            };
            set_ctrl(c, 0, 0, 0, ret, 0, unwind);
            let count = COUNTS[((seed / 16) % 8) as usize];
            fill(c, &mut r, OUT, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }

    // --- WScriptFn_ObjectExists. --------------------------------------------------------------
    // Branches: once-init flag clear/set (word 0 -1, word 1 1, tag word preserved); count/fill
    // variants with id conversion (from 0) and raw match/mismatch branches on extra words; id
    // lookup all cases; instance 0 -> 0, instance active word 0/1/0x80000000 -> 0/1; int result
    // stored at the registered slot, type word 1; whole 64-bit returned out pointer; unwind at
    // the int registration call (after the type write). Not reached: out-of-record parameter
    // index and event back-edge delivery.

    pair!(
        old_object_exists,
        new_object_exists,
        ssx3_ee::s10::f_00303130__generated,
        a_wscript_fn_object_exists
    );

    #[test]
    fn wscript_fn_object_exists_boundary() {
        fakes::boundary(old_object_exists, new_object_exists, 384, &|c, seed| {
            let mut r = prepare(c, seed, 0x303130, 0x0030_3130);
            let flag = seed % 2;
            put32(c, GAME_GP.wrapping_add(OBJECT_EXISTS_INIT_FLAG), flag);
            seed_template(c, &mut r, OBJECT_EXISTS_IDS, OBJECT_EXISTS_WORDS as u32);
            let id = seed_scene(c, &mut r, seed, false);
            if flag == 1 {
                put32(c, OBJECT_EXISTS_IDS, id);
            }
            let conv_id = (seed / 4) % 5 == 0;
            seed_types(c, GAME_GP.wrapping_add(OBJECT_EXISTS_KINDS), &[2, 0, 0]);
            if conv_id {
                put_record(c, 0, 0, 0, 0);
            } else {
                put_record(c, 0, 0, id, 2);
            }
            for j in 1..4u32 {
                let idx = 1 + ((seed + j) % 2);
                let kind = match (seed + j) % 3 {
                    0 => 0,
                    1 => 2,
                    _ => 3,
                };
                let val = match (seed + j) % 4 {
                    0 => 0x8000_0001,
                    1 => 0,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put_record(c, j, idx, val, kind);
            }
            let unwind = if (seed / 32) % 4 == 0 { 0 } else { u32::MAX };
            set_ctrl(c, 0, 0, 0, 0, 0, unwind);
            let count = COUNTS[((seed / 2) % 8) as usize];
            fill(c, &mut r, OUT, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }

    // --- WScriptFn_GetProgressFlagBit. --------------------------------------------------------
    // Branches: once-init flag clear/set (block word 0 set 0, tag word preserved); count/fill
    // variants with key conversion (from 0) and raw match/mismatch; keys 0, 1, 2, 3, -1, sign-bit
    // and positive outliers; rule flags bits 6, 7 and 8 clear/set combinations (answer is the
    // complement, default 1); int result stored and type word 1; whole 64-bit returned out
    // pointer; unwind at the int registration call. Not reached: out-of-record parameter index
    // and event back-edge delivery.

    pair!(
        old_progress_flag,
        new_progress_flag,
        ssx3_ee::s10::f_003061b0__generated,
        a_wscript_fn_get_progress_flag_bit
    );

    #[test]
    fn wscript_fn_get_progress_flag_bit_boundary() {
        fakes::boundary(old_progress_flag, new_progress_flag, 384, &|c, seed| {
            let mut r = prepare(c, seed, 0x3061b0, 0x0030_61b0);
            let flag = seed % 2;
            put32(c, GAME_GP.wrapping_add(PROGRESS_INIT_FLAG), flag);
            let src = GAME_GP.wrapping_add(PROGRESS_BLOCK);
            seed_template(c, &mut r, src, PROGRESS_WORDS as u32);
            let key = KEY_CASES[((seed / 2) % 8) as usize];
            if flag == 1 {
                put32(c, src, key);
            }
            let conv_key = (seed / 4) % 5 == 0;
            seed_types(c, GAME_GP.wrapping_add(PROGRESS_KINDS), &[2, 0]);
            if conv_key {
                put_record(c, 0, 0, 0, 0);
            } else {
                put_record(c, 0, 0, key, 2);
            }
            for j in 1..4u32 {
                let kind = match (seed + j) % 3 {
                    0 => 0,
                    1 => 2,
                    _ => 3,
                };
                let val = match (seed + j) % 4 {
                    0 => 0x8000_0001,
                    1 => 0,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put_record(c, j, 1, val, kind);
            }
            let flags = match seed % 8 {
                0 => 0u32,
                1 => 0xffff_ffff,
                2 => 1u32 << 6,
                3 => 1u32 << 7,
                4 => 1u32 << 8,
                5 => (1u32 << 6) | (1u32 << 8),
                6 => (1u32 << 7) | (1u32 << 8),
                _ => r.next_u32(),
            };
            put32(c, PROGRESS_FLAGS, flags);
            let unwind = if (seed / 32) % 4 == 0 { 0 } else { u32::MAX };
            set_ctrl(c, 0, 0, 0, 0, 0, unwind);
            let count = COUNTS[((seed / 16) % 8) as usize];
            fill(c, &mut r, OUT, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
        });
    }

    // --- WScriptFn_AddRailModifier. -----------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0..2 -1, tag word preserved); count/fill
    // variants with int match/mismatch and float conversion (all 4 record words journaled
    // through addRail); id lookup all cases; rail id -1 skip vs set (including 0); instance 0
    // (reads address 0xc), active 0, active node with `isMoveNode` false/true/low and high-only
    // values; `cMoveNode_addRail` with whole sign-extended node and stack record pointer; unwinds
    // at the query and at addRail; nil copy and whole 64-bit returned out pointer. Not reached:
    // out-of-record parameter index and event back-edge delivery.

    pair!(
        old_add_rail,
        new_add_rail,
        ssx3_ee::s10::f_002ff1c8__generated,
        a_wscript_fn_add_rail_modifier
    );

    #[test]
    fn wscript_fn_add_rail_modifier_boundary() {
        fakes::boundary(old_add_rail, new_add_rail, 512, &|c, seed| {
            let mut r = prepare(c, seed, 0x2ff1c8, 0x002f_f1c8);
            seed_nil(c, &mut r);
            let flag = seed % 2;
            put32(c, GAME_GP.wrapping_add(RAIL_INIT_FLAG), flag);
            seed_template(c, &mut r, RAIL_TEMPLATE, RAIL_WORDS as u32);
            let id = seed_scene(c, &mut r, seed, true);
            let rail = RAIL_IDS[((seed / 32) % 6) as usize];
            if flag == 1 {
                put32(c, RAIL_TEMPLATE, id);
                put32(c, RAIL_TEMPLATE.wrapping_add(4), rail);
            }
            let types = [0u32, 0, 2, 0];
            seed_types(c, RAIL_KINDS, &types);
            put_record(c, 0, 0, id, 0);
            put_record(c, 1, 1, rail, 0);
            for j in 2..4u32 {
                let idx = j;
                let expected = types[idx as usize];
                let kind = match (seed + j) % 3 {
                    0 => expected,
                    1 => (expected + 1) % 3,
                    _ => {
                        if expected == 2 {
                            0
                        } else {
                            2
                        }
                    }
                };
                let val = match (seed + j) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put_record(c, j, idx, val, kind);
            }
            let unary = match (seed / 128) % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            };
            let unwind = match ((seed / 256) % 2, (seed / 64) % 2) {
                (0, _) => u32::MAX,
                (_, 0) => 0,
                _ => 1,
            };
            set_ctrl(c, 0, 0, 0, 0, unary, unwind);
            let count = COUNTS[((seed / 16) % 8) as usize];
            fill(c, &mut r, OUT, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }
}

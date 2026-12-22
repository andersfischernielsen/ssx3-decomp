//! `seg_1fbe38_5` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-5`): three world-script bind functions (object slot 36, collect
//! items, collect set) and three world-object factories (anim delta, anim combo, conveyor).
//!
//! The script manager, world-cache tag tables, `gp`-relative globals, static default records,
//! type tables and the result slot stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'. The parameter block is kept in a Rust array;
//! `MEM_copy` is still called with the old frame's stack destination for the call log, but the
//! typed body reads the default record directly and does not read callee-written stack scratch.
//! Only the blocks that are passed on to a legacy callee (the collect-items manager's `args + 1`
//! pointer and the factories' attach/allocate/constructor buffer) are written into a stack
//! scratch buffer of the old frame's size for that one call.
//!
//! Floats: the parameter fill's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`)
//! and the factories' static initialisers write the exact float bit patterns the generated
//! bodies store, matching the old bits. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers, stale argument registers for callees that ignore them, FPU
//! register leftovers (no caller reads them; the boundary oracle compares RAM and calls), and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const WORLD_OBJ_FACTORY_ATTACH_MODIFIER: u32 = 0x002f_ae38;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const WSCRIPT_MAN_ADD_COLLECT_ITEMS: u32 = 0x0030_bac8;
const WSCRIPT_MAN_DEFINE_COLLECT_SET: u32 = 0x0030_b928;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp + 0xce8`: `cWScriptMan*`; its current instance record is at `+0x290`.
const GP_MANAGER: u32 = 0xce8;
/// `gp + 0x16c8`: the world-cache tag root.
const GP_TAG_ROOT: u32 = 0x16c8;
const MANAGER_INSTANCE: u32 = 0x290;
/// Tag lookup: root -> table (`+8` section list) -> section -> tag entries (`+0x1c`).
const SECTIONS_LIST_OFFSET: u32 = 0x08;
const SECTION_TAG_ENTRIES: u32 = 0x1c;
/// Instance record active node (`+0xc`), its vtable (`+0xc`) and the signal slot at `+0x120`.
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;
const NODE_SIGNAL_DELTA: u32 = 0x120;
const NODE_SIGNAL_FN: u32 = 0x124;
/// `luno_gLunoNil` (12 bytes at `0x4d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

/// `WScriptFn_ObjectSlot36`'s static record, guard word, type table, copy size and loop head.
const SIGNAL_DEFAULTS: u32 = 0x004f_baf8;
const SIGNAL_FLAG_GP: u32 = 0x2550;
const SIGNAL_TYPES: u32 = 0x0044_6540;
const SIGNAL_BYTES: u32 = 0x10;
const SIGNAL_WORDS: usize = 4;
const SIGNAL_LOOP_HEAD: u32 = 0x002f_fa40;

/// `WScriptFn_AddCollectItems`'s static record, guard word, type table, copy size and loop head.
const COLLECT_ITEMS_DEFAULTS: u32 = 0x004f_bb78;
const COLLECT_ITEMS_FLAG_GP: u32 = 0x25c0;
const COLLECT_ITEMS_TYPES: u32 = 0x0044_6570;
const COLLECT_ITEMS_BYTES: u32 = 0x58;
const COLLECT_ITEMS_WORDS: usize = 22;
const COLLECT_ITEMS_ARG_COUNT: u32 = 20;
const COLLECT_ITEMS_LOOP_HEAD: u32 = 0x0030_1078;

/// `WScriptFn_DefineCollectSet`'s static record, guard word, type table, copy size and loop head.
const COLLECT_SET_DEFAULTS: u32 = 0x004f_bb68;
const COLLECT_SET_FLAG_GP: u32 = 0x25bc;
const COLLECT_SET_TYPES_GP: u32 = 0x0b70;
const COLLECT_SET_BYTES: u32 = 0x0c;
const COLLECT_SET_LOOP_HEAD: u32 = 0x0030_0ea8;

/// One world-object factory's constants (they share one body).
#[derive(Clone, Copy)]
struct FactorySite {
    frame: u32,
    flag_gp: u32,
    template: u32,
    copy_len: u32,
    table: u32,
    loop_head: u32,
    node_type: u64,
    alloc_size: u64,
    alloc_name: u32,
    ctor: u32,
}

const ANIM_DELTA_SITE: FactorySite = FactorySite {
    frame: 0xa0,
    flag_gp: 0x24d0,
    template: 0x004f_b390,
    copy_len: 0x2c,
    table: 0x0044_5e70,
    loop_head: 0x002f_b128,
    node_type: 2,
    alloc_size: 0x70,
    alloc_name: 0x0048_9658,
    ctor: 0x0035_9228,
};

const ANIM_COMBO_SITE: FactorySite = FactorySite {
    frame: 0xb0,
    flag_gp: 0x24d4,
    template: 0x004f_b3c0,
    copy_len: 0x3c,
    table: 0x0044_5e98,
    loop_head: 0x002f_b350,
    node_type: 3,
    alloc_size: 0x88,
    alloc_name: 0x0048_9668,
    ctor: 0x0035_8c80,
};

const CONVEYOR_SITE: FactorySite = FactorySite {
    frame: 0xb0,
    flag_gp: 0x24dc,
    template: 0x004f_b430,
    copy_len: 0x34,
    table: 0x0044_5ef8,
    loop_head: 0x002f_b788,
    node_type: 0x0f,
    alloc_size: 0x48,
    alloc_name: 0x0048_9688,
    ctor: 0x0034_3010,
};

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

/// Store `buf[0] = -1`, copy the static template into the stack buffer with the old `MEM_copy`
/// call, and return the template words as Rust state (the buffer receives them too so a legacy
/// callee sees the real block).
fn copy_template(c: &mut Cpu, template: u32, buf: u32, len: u32, block: &mut [u32]) -> R<()> {
    c.sw(buf, 0xffff_ffff);
    call_full(c, MEM_COPY, [sx(buf), sx(template), sx(len), 0, 0, 0, 0, 0])?;
    let words = (len / 4) as usize;
    for i in 0..words {
        let word = rd32(c, template.wrapping_add(4 * i as u32));
        block[i] = word;
        c.sw(buf.wrapping_add(4 * i as u32), word as u64);
    }
    Ok(())
}

/// The `(index, value, kind)` parameter loop shared by the script bindings and factories: each
/// record is 16 bytes; a value is converted with `cvt.s.w` when the table's expected kind is 2
/// and the record's own kind differs; the destination slot is `buffer[index]` and the same word
/// is stored into the guest stack block at `buf`.
fn fill_block(
    c: &mut Cpu,
    buffer: &mut [u32],
    buf: u32,
    count: u64,
    params: u64,
    table: u32,
    loop_head: u32,
) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut rec = params as u32;
    loop {
        let index = rd32(c, rec);
        let kind = rd32(c, rec.wrapping_add(0x0c));
        let shifted = index.wrapping_shl(2);
        let expected = rd32(c, table.wrapping_add(shifted));
        let raw = rd32(c, rec.wrapping_add(4));
        let bits = if kind == expected || expected != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        if (index as usize) < buffer.len() {
            buffer[index as usize] = bits;
            c.sw(buf.wrapping_add(shifted), bits as u64);
        } else {
            (c.hooks.fatal)(
                c,
                loop_head,
                "wscript argument index outside the parameter block",
            );
            return;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        let more = remaining != 0;
        rec = rec.wrapping_add(0x10);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
}

/// Resolve a script instance id (`0xffffffff`: the manager's current instance) through the
/// world-cache tag tables; the result is the instance record pointer or 0.
fn lookup_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return rd32(c, manager.wrapping_add(MANAGER_INSTANCE));
    }
    let root = rd32(c, gp.wrapping_add(GP_TAG_ROOT));
    let table = rd32(c, root);
    let sections = rd32(c, table.wrapping_add(SECTIONS_LIST_OFFSET));
    let section = rd32(c, sections.wrapping_add((id & 0xff).wrapping_shl(2)));
    if section == 0 {
        return 0;
    }
    let entries = rd32(c, section.wrapping_add(SECTION_TAG_ENTRIES));
    let tag = rd32(c, entries.wrapping_add((id >> 8).wrapping_shl(2)));
    let index = tag >> 8;
    if index == 0 {
        0
    } else {
        index.wrapping_shl(2)
    }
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

// --- WScriptFn_ObjectSlot36 (0x2ff9a8). --------------------------------------------------------

/// `Result* WScriptFn_ObjectSlot36(Result* out, int n, Arg* entries)` (0x2ff9a8): initialise the
/// 4-word signal record once (InstId -1, Signal -1, Arg 0), copy its type-described parameters,
/// look the target instance up by handle, and call its active node's `signal(args[1], args[2])`
/// when there is one; copy the nil script value into `out` and return the whole incoming `out`.
pub fn w_script_fn_object_slot36(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(SIGNAL_FLAG_GP)) == 0 {
            c.sw(SIGNAL_DEFAULTS, 0xffff_ffff);
            c.sw(SIGNAL_DEFAULTS.wrapping_add(4), 0xffff_ffff);
            c.sw(SIGNAL_DEFAULTS.wrapping_add(8), 0);
            c.sw(gp.wrapping_add(SIGNAL_FLAG_GP), 1);
        }
        let mut block = [0u32; SIGNAL_WORDS];
        let dst = frame.wrapping_add(0x10);
        copy_template(c, SIGNAL_DEFAULTS, dst, SIGNAL_BYTES, &mut block)?;
        fill_block(
            c,
            &mut block,
            dst,
            count,
            params,
            SIGNAL_TYPES,
            SIGNAL_LOOP_HEAD,
        );
        let object = lookup_instance(c, gp, block[0]);
        let active = rd32(c, object.wrapping_add(INSTANCE_ACTIVE_NODE));
        if active != 0 {
            let vt = rd32(c, active.wrapping_add(NODE_VTABLE));
            let delta = c.lh(vt.wrapping_add(NODE_SIGNAL_DELTA));
            let target = rd32(c, vt.wrapping_add(NODE_SIGNAL_FN));
            c.f[12] = block[2];
            let this = sx(active.wrapping_add(delta as u32));
            let _ = call_full(c, target, [this, sx(block[1]), 0, 0, 0, 0, 0, 0])?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddCollectItems (0x300f50). ------------------------------------------------------

/// `Result* WScriptFn_AddCollectItems(Result* out, int n, Arg* entries)` (0x300f50): initialise
/// the 22-word collect-item record once (all 21 ids -1), copy its type-described parameters, and
/// call `WScriptMan_AddCollectItems(manager, args[0], args + 1, 20)` when `args[0]` is not -1;
/// copy the nil script value into `out` and return the whole incoming `out`.
pub fn w_script_fn_add_collect_items(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xc0, |c, frame| {
        if rd32(c, gp.wrapping_add(COLLECT_ITEMS_FLAG_GP)) == 0 {
            for off in (0..=0x50u32).step_by(4) {
                c.sw(COLLECT_ITEMS_DEFAULTS.wrapping_add(off), 0xffff_ffff);
            }
            c.sw(gp.wrapping_add(COLLECT_ITEMS_FLAG_GP), 1);
        }
        let mut block = [0u32; COLLECT_ITEMS_WORDS];
        let dst = frame.wrapping_add(0x10);
        copy_template(
            c,
            COLLECT_ITEMS_DEFAULTS,
            dst,
            COLLECT_ITEMS_BYTES,
            &mut block,
        )?;
        fill_block(
            c,
            &mut block,
            dst,
            count,
            params,
            COLLECT_ITEMS_TYPES,
            COLLECT_ITEMS_LOOP_HEAD,
        );
        let id = block[0];
        if id != 0xffff_ffff {
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            let args = dst | 4;
            let _ = call_full(
                c,
                WSCRIPT_MAN_ADD_COLLECT_ITEMS,
                [
                    sx(manager),
                    sx(id),
                    sx(args),
                    sx(COLLECT_ITEMS_ARG_COUNT),
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_DefineCollectSet (0x300e28). -----------------------------------------------------

/// `Result* WScriptFn_DefineCollectSet(Result* out, int n, Arg* entries)` (0x300e28):
/// initialise the 12-byte collect-set record once (PoolId -1, PoolSize 1), copy its
/// type-described parameters, and call `WScriptMan_DefineCollectSet(manager, args[0], args[1])`
/// when `args[0]` is not -1; copy the nil script value into `out` and return the whole `out`.
pub fn w_script_fn_define_collect_set(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(COLLECT_SET_FLAG_GP)) == 0 {
            c.sw(COLLECT_SET_DEFAULTS, 0xffff_ffff);
            c.sw(COLLECT_SET_DEFAULTS.wrapping_add(4), 1);
            c.sw(gp.wrapping_add(COLLECT_SET_FLAG_GP), 1);
        }
        let mut block = [0u32; 4];
        let dst = frame.wrapping_add(0x10);
        copy_template(c, COLLECT_SET_DEFAULTS, dst, COLLECT_SET_BYTES, &mut block)?;
        let types = gp.wrapping_add(COLLECT_SET_TYPES_GP);
        fill_block(
            c,
            &mut block,
            dst,
            count,
            params,
            types,
            COLLECT_SET_LOOP_HEAD,
        );
        let pool_id = block[0];
        if pool_id != 0xffff_ffff {
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            let _ = call_full(
                c,
                WSCRIPT_MAN_DEFINE_COLLECT_SET,
                [sx(manager), sx(pool_id), sx(block[1]), 0, 0, 0, 0, 0],
            )?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_AnimDelta / AnimCombo / Conveyor (0x2fb060 / 0x2fb270 / 0x2fb6b8). --------

/// One-time animation-delta defaults: InstId -1, Type 1, Dir 0, FromTime/ToTime/StartTime -1,
/// Speed 30, SpeedRange/RandomStart/ForceVisible 0; the trailing null byte is left untouched.
fn anim_delta_init(c: &mut Cpu, gp: u32, site: &FactorySite) {
    let tpl = site.template;
    c.sw(tpl, 0xffff_ffff);
    c.sw(tpl.wrapping_add(4), 1);
    c.sw(tpl.wrapping_add(8), 0);
    c.sw(tpl.wrapping_add(0x0c), 0xbf80_0000);
    c.sw(tpl.wrapping_add(0x10), 0xbf80_0000);
    c.sw(tpl.wrapping_add(0x14), 0x41f0_0000);
    c.sw(tpl.wrapping_add(0x18), 0);
    c.sw(tpl.wrapping_add(0x1c), 0xbf80_0000);
    c.sw(tpl.wrapping_add(0x20), 0);
    c.sw(tpl.wrapping_add(0x24), 0);
    c.sw(gp.wrapping_add(site.flag_gp), 1);
}

/// One-time animation-combo defaults: the delta fields with ToTime 30, FromTime2 31, ToTime2 -1
/// and Speed2 30; the trailing null byte is left untouched.
fn anim_combo_init(c: &mut Cpu, gp: u32, site: &FactorySite) {
    let tpl = site.template;
    c.sw(tpl, 0xffff_ffff);
    c.sw(tpl.wrapping_add(4), 1);
    c.sw(tpl.wrapping_add(8), 0);
    c.sw(tpl.wrapping_add(0x0c), 0xbf80_0000);
    c.sw(tpl.wrapping_add(0x10), 0x41f0_0000);
    c.sw(tpl.wrapping_add(0x14), 0x41f0_0000);
    c.sw(tpl.wrapping_add(0x18), 0);
    c.sw(tpl.wrapping_add(0x1c), 0xbf80_0000);
    c.sw(tpl.wrapping_add(0x20), 0);
    c.sw(tpl.wrapping_add(0x24), 0);
    c.sw(tpl.wrapping_add(0x28), 0x41f8_0000);
    c.sw(tpl.wrapping_add(0x2c), 0xbf80_0000);
    c.sw(tpl.wrapping_add(0x30), 0x41f0_0000);
    c.sw(tpl.wrapping_add(0x34), 0);
    c.sw(gp.wrapping_add(site.flag_gp), 1);
}

/// One-time conveyor defaults: InstId -1, Vel 100, zero scrolls and rotations; the trailing
/// null byte is left untouched.
fn conveyor_init(c: &mut Cpu, gp: u32, site: &FactorySite) {
    let tpl = site.template;
    c.sw(tpl, 0xffff_ffff);
    c.sw(tpl.wrapping_add(4), 0x42c8_0000);
    c.sw(tpl.wrapping_add(8), 0);
    c.sw(tpl.wrapping_add(0x0c), 0);
    for off in (0x10..=0x2c).step_by(4) {
        c.sw(tpl.wrapping_add(off), 0);
    }
    c.sw(gp.wrapping_add(site.flag_gp), 1);
}

/// The shared factory body: one-time template init, copy into the parameter block, type-described
/// parameter fill, instance lookup, attach to the active node (type `site.node_type`) or allocate
/// and construct a node, then copy the nil script value into `out` and return the whole `out`.
fn factory_body(
    c: &mut Cpu,
    site: &FactorySite,
    init: fn(&mut Cpu, u32, &FactorySite),
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, site.frame, |c, frame| {
        if rd32(c, gp.wrapping_add(site.flag_gp)) == 0 {
            init(c, gp, site);
        }
        let words = (site.copy_len / 4) as usize;
        let mut block = [0u32; 22];
        let dst = frame.wrapping_add(0x10);
        copy_template(c, site.template, dst, site.copy_len, &mut block)?;
        fill_block(
            c,
            &mut block[..words],
            dst,
            count,
            params,
            site.table,
            site.loop_head,
        );
        let object = lookup_instance(c, gp, block[0]);
        if object != 0 {
            let active = rd32(c, object.wrapping_add(INSTANCE_ACTIVE_NODE));
            let mut attached = false;
            if active != 0 {
                let answer = call_full(
                    c,
                    WORLD_OBJ_FACTORY_ATTACH_MODIFIER,
                    [sx(active), site.node_type, sx(dst), 0, 0, 0, 0, 0],
                )?;
                attached = answer != 0;
            }
            if !attached {
                let node = call_full(
                    c,
                    EA_MEM_ALLOC_NAMED,
                    [
                        site.alloc_size,
                        sx(site.alloc_name),
                        0x2000_0000,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let _ = call_full(c, site.ctor, [node, 1, sx(object), sx(dst), 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

/// `Result* WorldObjFactory_AnimDelta(Result* out, int n, Arg* params)` (0x2fb060): build the
/// 44-byte anim-delta record, find its target instance, and attach an anim-delta node (type 2)
/// or allocate and construct a 0x70-byte `cAnimDeltaNode`; returns the nil script value.
pub fn world_obj_factory_anim_delta(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    factory_body(
        c,
        &ANIM_DELTA_SITE,
        anim_delta_init,
        out_full,
        count,
        params,
    )
}

/// `Result* WorldObjFactory_AnimCombo(Result* out, int n, Arg* params)` (0x2fb270): build the
/// 60-byte anim-combo record, find its target instance, and attach an anim-combo node (type 3)
/// or allocate and construct a 0x88-byte `cAnimComboNode`; returns the nil script value.
pub fn world_obj_factory_anim_combo(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    factory_body(
        c,
        &ANIM_COMBO_SITE,
        anim_combo_init,
        out_full,
        count,
        params,
    )
}

/// `Result* WorldObjFactory_Conveyor(Result* out, int n, Arg* params)` (0x2fb6b8): build the
/// 52-byte conveyor record, find its target instance, and attach a conveyor node (type 15) or
/// allocate and construct a 0x48-byte `cConveyorNode`; returns the nil script value.
pub fn world_obj_factory_conveyor(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    factory_body(c, &CONVEYOR_SITE, conveyor_init, out_full, count, params)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_w_script_fn_object_slot36(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_fn_object_slot36(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_w_script_fn_add_collect_items(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_fn_add_collect_items(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_w_script_fn_define_collect_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_fn_define_collect_set(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_anim_delta(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_anim_delta(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_anim_combo(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_anim_combo(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_conveyor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_conveyor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_f9a8,
        a_w_script_fn_object_slot36,
        "WScriptFn_ObjectSlot36",
    ),
    (
        0x0030_0f50,
        a_w_script_fn_add_collect_items,
        "WScriptFn_AddCollectItems",
    ),
    (
        0x0030_0e28,
        a_w_script_fn_define_collect_set,
        "WScriptFn_DefineCollectSet",
    ),
    (
        0x002f_b060,
        a_world_obj_factory_anim_delta,
        "WorldObjFactory_AnimDelta",
    ),
    (
        0x002f_b270,
        a_world_obj_factory_anim_combo,
        "WorldObjFactory_AnimCombo",
    ),
    (
        0x002f_b6b8,
        a_world_obj_factory_conveyor,
        "WorldObjFactory_Conveyor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_5`).
    const GATE: u32 = DATA + 0x44c0;
    const MAGIC: u32 = 0x5e31_000a;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x3_ff00;
    const OUT: u32 = FX + 0x100;
    const PARAMS: u32 = FX + 0x2000;
    const TAGS: u32 = FX + 0x3000;
    const TAGS_Q: u32 = FX + 0x3100;
    const SECTIONS: u32 = FX + 0x3200;
    const SECTION: u32 = FX + 0x3300;
    const ENTRIES: u32 = FX + 0x3400;
    const OBJ: u32 = FX + 0x3500;
    const OBJ_MGR: u32 = FX + 0x3600;
    const NODE: u32 = FX + 0x3700;
    const VT: u32 = FX + 0x3800;
    const MANAGER: u32 = FX + 0x3a00;
    /// Fixture-controlled AttachModifier answer (nonzero: high-half-only success).
    const CTRL: u32 = FX + 0x3_fe00;

    const COUNT_CASES: [u64; 7] = [0, 0xffff_ffff_ffff_ffff, 1, 2, 3, 4, 0x0000_0001_0000_0001];

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        let full = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full & 0xffff_ffff_0000_0000,
        }
    }

    fn params_high(seed: u32) -> u64 {
        if seed % 5 == 0 {
            0x0000_beef_0000_0000
        } else {
            0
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
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    macro_rules! gated_fake {
        ($name:ident, $addr:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if !gated(c) {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    gated_fake!(
        fake_add_collect_items,
        WSCRIPT_MAN_ADD_COLLECT_ITEMS,
        ssx3_ee::s10::f_0030bac8__generated
    );
    gated_fake!(
        fake_define_collect_set,
        WSCRIPT_MAN_DEFINE_COLLECT_SET,
        ssx3_ee::s10::f_0030b928__generated
    );
    gated_fake!(
        fake_ctor_delta,
        0x0035_9228,
        ssx3_ee::s11::f_00359228__generated
    );
    gated_fake!(
        fake_ctor_combo,
        0x0035_8c80,
        ssx3_ee::s11::f_00358c80__generated
    );
    gated_fake!(
        fake_ctor_conveyor,
        0x0034_3010,
        ssx3_ee::s11::f_00343010__generated
    );

    /// AttachModifier: nonzero answer is high-half-only (`0x1_0000_0000`) so the caller's
    /// whole-64-bit `v0` test is exercised.
    fn fake_attach_modifier(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_attach_modifier),
                ssx3_ee::s10::f_002fae38__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, WORLD_OBJ_FACTORY_ATTACH_MODIFIER, ra);
        if c.pc == ra {
            c.g[V0][0] = if c.bus.read32(CTRL) != 0 {
                0x0000_0001_0000_0000
            } else {
                0
            };
        }
    }

    /// EA_MemAllocNamed: returns a noncanonical whole-64-bit pointer so passing the allocator's
    /// complete `v0` on to the constructor is checked.
    fn fake_alloc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEM_ALLOC_NAMED, ra);
        if c.pc == ra {
            c.g[V0][0] = 0xdead_beef_0080_2000;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030BAC8),
                fake_add_collect_items,
                prev_cell(fake_add_collect_items),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B928),
                fake_define_collect_set,
                prev_cell(fake_define_collect_set),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FAE38),
                fake_attach_modifier,
                prev_cell(fake_attach_modifier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00359228),
                fake_ctor_delta,
                prev_cell(fake_ctor_delta),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00358C80),
                fake_ctor_combo,
                prev_cell(fake_ctor_combo),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00343010),
                fake_ctor_conveyor,
                prev_cell(fake_ctor_conveyor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixture seeding. ----------------------------------------------------------------------

    /// Lookup ids covering: manager instance missing (cat 0), manager instance present (cat 1),
    /// missing section (cat 2), zero tag entry (cat 3), and a resolved object (cat 4).
    fn lookup_id(cat: u32) -> u32 {
        match cat {
            0 | 1 => 0xffff_ffff,
            2 => 1,
            3 => 0,
            _ => 0x100,
        }
    }

    fn seed_world(c: &mut Cpu, r: &mut Rng, cat: u32, active: bool, delta_idx: u32) {
        fill(c, r, TAGS, 0x40 / 4);
        fill(c, r, TAGS_Q, 0x40 / 4);
        fill(c, r, SECTIONS, 0x40);
        put32(c, GAME_GP + GP_TAG_ROOT, TAGS);
        put32(c, TAGS, TAGS_Q);
        put32(c, TAGS_Q + SECTIONS_LIST_OFFSET, SECTIONS);
        put32(c, SECTIONS, SECTION);
        put32(c, SECTIONS + 4, 0);
        fill(c, r, SECTION, 0x40 / 4);
        put32(c, SECTION + SECTION_TAG_ENTRIES, ENTRIES);
        fill(c, r, ENTRIES, 0x40 / 4);
        put32(c, ENTRIES, 0);
        put32(c, ENTRIES + 4, ((OBJ >> 2) << 8) | 0x5a);
        fill(c, r, MANAGER, 0x400 / 4);
        put32(c, GAME_GP + GP_MANAGER, MANAGER);
        put32(
            c,
            MANAGER + MANAGER_INSTANCE,
            if cat == 1 { OBJ_MGR } else { 0 },
        );
        fill(c, r, OBJ, 0x40 / 4);
        fill(c, r, OBJ_MGR, 0x40 / 4);
        let active_node = if active { NODE } else { 0 };
        put32(c, OBJ + INSTANCE_ACTIVE_NODE, active_node);
        put32(c, OBJ_MGR + INSTANCE_ACTIVE_NODE, active_node);
        fill(c, r, NODE, 0x40 / 4);
        put32(c, NODE + NODE_VTABLE, VT);
        fill(c, r, VT, 0x200 / 4);
        let deltas = [0i16, 4, -4, 0x7ffc];
        put16(
            c,
            VT + NODE_SIGNAL_DELTA,
            deltas[(delta_idx % 4) as usize] as u16,
        );
        put32(c, VT + NODE_SIGNAL_FN, fakes::FAKE + 0x50);
    }

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            put32(c, LUNO_NIL + 4 * i, r.next_u32());
        }
    }

    fn seed_template(
        c: &mut Cpu,
        r: &mut Rng,
        template: u32,
        words: u32,
        flag_gp: u32,
        flag: u32,
        id: u32,
    ) {
        fill(c, r, template, words);
        put32(c, template, id);
        put32(c, GAME_GP.wrapping_add(flag_gp), flag);
    }

    fn seed_types(c: &mut Cpu, table: u32, define_table: bool) {
        put32(c, table, 0);
        if define_table {
            // CollectPoolFunc_types has two entries: PoolId (int) and PoolSize (float).
            put32(c, table + 4, 2);
        } else {
            // Entry 1 is an int slot, entry 2 a float slot.
            put32(c, table + 4, 0);
            put32(c, table + 8, 2);
        }
    }

    fn seed_records(c: &mut Cpu, r: &mut Rng, seed: u32, count: u64, forced_id: u32) {
        fill(c, r, PARAMS, 0x40 / 4);
        let iters = loop_iters(count).min(4);
        if iters == 0 {
            return;
        }
        // Record 0: keep the desired id in slot 0 (table[0] == 0, kind 0 matches).
        put32(c, PARAMS, 0);
        put32(c, PARAMS + 4, forced_id);
        put32(c, PARAMS + 0xc, 0);
        for j in 1..iters {
            let (idx, val, kind) = match (j - 1) % 3 {
                0 => (1u32, r.next_u32(), 0u32),
                1 => (1u32, r.next_u32(), 1u32),
                _ => {
                    let val = match (seed + j) % 4 {
                        0 => 0x8000_0000,
                        1 => 0x7fff_ffff,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    (2u32, val, 1u32)
                }
            };
            let at = PARAMS + 0x10 * j;
            put32(c, at, idx);
            put32(c, at + 4, val);
            put32(c, at + 0xc, kind);
        }
    }

    /// DefineCollectSet's real type table has only two entries (table[0] int, table[1] float):
    /// slot 1 covers kind match and cvt.s.w, slot 0 with a mismatching kind covers the
    /// expected != float int-store path while keeping the desired id in slot 0.
    fn seed_records_define(c: &mut Cpu, r: &mut Rng, seed: u32, count: u64, forced_id: u32) {
        fill(c, r, PARAMS, 0x40 / 4);
        let iters = loop_iters(count).min(4);
        if iters == 0 {
            return;
        }
        put32(c, PARAMS, 0);
        put32(c, PARAMS + 4, forced_id);
        put32(c, PARAMS + 0xc, 0);
        for j in 1..iters {
            let (idx, val, kind) = match (j - 1) % 3 {
                0 => (1u32, r.next_u32(), 2u32),
                1 => (0u32, forced_id, 1u32),
                _ => {
                    let val = match (seed + j) % 4 {
                        0 => 0x8000_0000,
                        1 => 0x7fff_ffff,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    (1u32, val, 1u32)
                }
            };
            let at = PARAMS + 0x10 * j;
            put32(c, at, idx);
            put32(c, at + 4, val);
            put32(c, at + 0xc, kind);
        }
    }

    /// Seed one of the three script bindings and return `(out_full, count, params_full)`.
    fn seed_script(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        template: u32,
        template_words: u32,
        flag_gp: u32,
        table: u32,
        define_table: bool,
    ) -> (u64, u64, u64) {
        let flag = seed % 2;
        let count = COUNT_CASES[((seed / 2) % 7) as usize];
        let cat = (seed / 14) % 5;
        let active = ((seed / 70) % 2) == 1;
        let attach_ok = ((seed / 35) % 2) == 1;
        let id = lookup_id(cat);
        seed_world(c, r, cat, active, (seed / 2) % 4);
        seed_nil(c, r);
        fill(c, r, OUT, 0x40 / 4);
        seed_template(c, r, template, template_words, flag_gp, flag, id);
        seed_types(c, table, define_table);
        if define_table {
            seed_records_define(c, r, seed, count, id);
        } else {
            seed_records(c, r, seed, count, id);
        }
        put32(c, CTRL, if attach_ok { 1 } else { 0 });
        (
            high_bits(r, seed) | OUT as u64,
            count,
            params_high(seed) | PARAMS as u64,
        )
    }

    /// Seed one of the three factory functions and return `(out_full, count, params_full)`.
    fn seed_factory(c: &mut Cpu, r: &mut Rng, seed: u32, site: &FactorySite) -> (u64, u64, u64) {
        let flag = seed % 2;
        let count = COUNT_CASES[((seed / 2) % 7) as usize];
        let cat = (seed / 14) % 5;
        let active = ((seed / 70) % 2) == 1;
        let attach_ok = ((seed / 35) % 2) == 1;
        let id = lookup_id(cat);
        seed_world(c, r, cat, active, (seed / 2) % 4);
        seed_nil(c, r);
        fill(c, r, OUT, 0x40 / 4);
        seed_template(
            c,
            r,
            site.template,
            site.copy_len / 4,
            site.flag_gp,
            flag,
            id,
        );
        seed_types(c, site.table, false);
        seed_records(c, r, seed, count, id);
        put32(c, CTRL, if attach_ok { 1 } else { 0 });
        (
            high_bits(r, seed) | OUT as u64,
            count,
            params_high(seed) | PARAMS as u64,
        )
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

    // --- WScriptFn_ObjectSlot36. ----------------------------------------------------------------
    // Branches reached: static init flag clear/set; parameter count 0, negative (signed 64-bit),
    // 1, 2, 3, 4 and a positive high-word count whose 32-bit loop counter is 1; fill kind match,
    // int expected != 2 mismatch, and cvt.s.w float conversion (negative/positive/edge words);
    // lookup manager id -1 with instance null and present, missing section, zero tag entry and
    // resolved object; active node null and present (vtable deltas 0, +4, -4, 0x7ffc) with the
    // signal call's a1/f12; nil copy into a pre-filled out slot; whole-64-bit returned out.
    // Not reached: object pointer 0 with a nonzero word at address 0xc (the test machine's low
    // memory is zero, so the null-instance read takes the no-call path); the event back-edge
    // branch (60 Hz fixtures charge too few cycles for an event to be due).

    pair!(
        old_object_slot36,
        new_object_slot36,
        ssx3_ee::s10::f_002ff9a8__generated,
        a_w_script_fn_object_slot36
    );

    #[test]
    fn w_script_fn_object_slot36_boundary() {
        fakes::boundary(old_object_slot36, new_object_slot36, 140, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_f9a8, 0x002f_f9a8);
            let (out_full, count, params_full) = seed_script(
                c,
                &mut r,
                seed,
                SIGNAL_DEFAULTS,
                SIGNAL_WORDS as u32,
                SIGNAL_FLAG_GP,
                SIGNAL_TYPES,
                false,
            );
            c.g[A0][0] = out_full;
            c.g[A1][0] = count;
            c.g[A2][0] = params_full;
        });
    }

    // --- WScriptFn_AddCollectItems. -------------------------------------------------------------
    // Branches reached: static init flag clear/set (all 21 ids set to -1, trailing byte kept);
    // parameter count 0, negative, 1, 2, 3, 4 and a positive high-word count; fill kind match,
    // int mismatch and cvt.s.w conversion; args[0] == -1 skips the manager call, any other id
    // calls WScriptMan_AddCollectItems(manager, id, args + 1, 20) with the buffer written in
    // guest stack scratch; nil copy and whole-64-bit returned out. Not reached: the event
    // back-edge branch (60 Hz fixtures never make an event due).

    pair!(
        old_add_collect_items,
        new_add_collect_items,
        ssx3_ee::s10::f_00300f50__generated,
        a_w_script_fn_add_collect_items
    );

    #[test]
    fn w_script_fn_add_collect_items_boundary() {
        fakes::boundary(
            old_add_collect_items,
            new_add_collect_items,
            140,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_0f50, 0x0030_0f50);
                let (out_full, count, params_full) = seed_script(
                    c,
                    &mut r,
                    seed,
                    COLLECT_ITEMS_DEFAULTS,
                    COLLECT_ITEMS_WORDS as u32,
                    COLLECT_ITEMS_FLAG_GP,
                    COLLECT_ITEMS_TYPES,
                    false,
                );
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_full;
            },
        );
    }

    // --- WScriptFn_DefineCollectSet. ------------------------------------------------------------
    // Branches reached: static init flag clear/set (PoolId -1, PoolSize 1, trailing byte kept);
    // parameter count 0, negative, 1, 2, 3, 4 and a positive high-word count; fill kind match
    // (expected int and expected float), int expected != 2 mismatch and cvt.s.w conversion using
    // the real two-entry table; args[0] == -1 skips the manager call, any other id calls
    // WScriptMan_DefineCollectSet(manager, poolId, poolSize); nil copy and whole-64-bit returned
    // out. Not reached: the event back-edge branch (60 Hz fixtures never make an event due).

    pair!(
        old_define_collect_set,
        new_define_collect_set,
        ssx3_ee::s10::f_00300e28__generated,
        a_w_script_fn_define_collect_set
    );

    #[test]
    fn w_script_fn_define_collect_set_boundary() {
        fakes::boundary(
            old_define_collect_set,
            new_define_collect_set,
            140,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_0e28, 0x0030_0e28);
                let (out_full, count, params_full) = seed_script(
                    c,
                    &mut r,
                    seed,
                    COLLECT_SET_DEFAULTS,
                    3,
                    COLLECT_SET_FLAG_GP,
                    GAME_GP + COLLECT_SET_TYPES_GP,
                    true,
                );
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_full;
            },
        );
    }

    // --- WorldObjFactory_AnimDelta. -------------------------------------------------------------
    // Branches reached: template init flag clear/set (all float/int defaults, trailing byte
    // kept); parameter count 0, negative, 1, 2, 3, 4 and a positive high-word count; fill kind
    // match, int mismatch and cvt.s.w conversion; lookup manager zero/object, missing section,
    // zero tag entry and resolved object; object null skips attach and allocation; active node
    // null goes to allocation; attach returning high-half-only nonzero skips allocation; attach
    // returning zero allocates (whole 64-bit allocator v0 forwarded to the constructor) and calls
    // the 0x359228 constructor with `(block, 1, object, buf)`; nil copy and whole-64-bit returned
    // out. Not reached: the event back-edge branch (60 Hz fixtures never make an event due).

    pair!(
        old_anim_delta,
        new_anim_delta,
        ssx3_ee::s10::f_002fb060__generated,
        a_world_obj_factory_anim_delta
    );

    #[test]
    fn world_obj_factory_anim_delta_boundary() {
        fakes::boundary(old_anim_delta, new_anim_delta, 140, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_b060, 0x002f_b060);
            let (out_full, count, params_full) = seed_factory(c, &mut r, seed, &ANIM_DELTA_SITE);
            c.g[A0][0] = out_full;
            c.g[A1][0] = count;
            c.g[A2][0] = params_full;
        });
    }

    // --- WorldObjFactory_AnimCombo. -------------------------------------------------------------
    // Branches reached: combo template init flag clear/set (ToTime 30, FromTime2 31, ToTime2 -1,
    // Speed2 30, trailing byte kept); count cases and fill int/float paths as AnimDelta; every
    // lookup exit and attach/allocate/constructor path as AnimDelta, with node type 3, 0x88-byte
    // allocation and constructor 0x358c80; nil copy and whole-64-bit returned out. Not reached:
    // the event back-edge branch (60 Hz fixtures never make an event due).

    pair!(
        old_anim_combo,
        new_anim_combo,
        ssx3_ee::s10::f_002fb270__generated,
        a_world_obj_factory_anim_combo
    );

    #[test]
    fn world_obj_factory_anim_combo_boundary() {
        fakes::boundary(old_anim_combo, new_anim_combo, 140, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_b270, 0x002f_b270);
            let (out_full, count, params_full) = seed_factory(c, &mut r, seed, &ANIM_COMBO_SITE);
            c.g[A0][0] = out_full;
            c.g[A1][0] = count;
            c.g[A2][0] = params_full;
        });
    }

    // --- WorldObjFactory_Conveyor. --------------------------------------------------------------
    // Branches reached: conveyor template init flag clear/set (Vel 100, zero scrolls/rotations,
    // trailing byte kept); count cases and fill int/float paths; every lookup exit and
    // attach/allocate/constructor path as AnimDelta, with node type 15, 0x48-byte allocation and
    // constructor 0x343010; nil copy and whole-64-bit returned out. Not reached: the event
    // back-edge branch (60 Hz fixtures never make an event due).

    pair!(
        old_conveyor,
        new_conveyor,
        ssx3_ee::s10::f_002fb6b8__generated,
        a_world_obj_factory_conveyor
    );

    #[test]
    fn world_obj_factory_conveyor_boundary() {
        fakes::boundary(old_conveyor, new_conveyor, 140, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_b6b8, 0x002f_b6b8);
            let (out_full, count, params_full) = seed_factory(c, &mut r, seed, &CONVEYOR_SITE);
            c.g[A0][0] = out_full;
            c.g[A1][0] = count;
            c.g[A2][0] = params_full;
        });
    }
}

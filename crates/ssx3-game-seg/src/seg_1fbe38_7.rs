//! `seg_1fbe38_7` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-7`): the world-script parent/tex-flip/boost modifier builders and the
//! float/spring rail factories, in list order.
//!
//! The script manager, world cache tag tables, `gp`-relative once-init flags and type tables, the
//! static default records (`0x004fb738`, `0x004fb818`, `0x004fb830`, `0x004fba38` and
//! `0x004fba90`), the shared nil value (`0x004c9098`) and the fixture-owned instances/nodes stay
//! in guest RAM at their real addresses and layouts, reached through the named offsets below. Calls
//! into code that is still register-level stay `gcall`/`call_full` by address with whole 64-bit
//! argument lanes (same-unit calls included), so the call logs match the generated bodies'. The
//! parameter record is a Rust `Vec<u32>` read directly from the static template; `MEM_copy` is still
//! called with the old frame's `frame+0x10` scratch destination for the call log (and real guest
//! side effect), but the typed body does not read the copied scratch back. A Rust-filled record is
//! written into that same scratch only when a legacy callee receives its pointer (the move-node
//! adds, the rail attach/constructor, and the parent offset array).
//!
//! Floats: the argument loop's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`) and
//! the spring rail's torque-scale multiply uses [`FpuF32`] (`mul.s`), both matching the old bits.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale argument
//! registers for callees that ignore them (including the unary `isMoveNode` call's leftover a1 and
//! the attach call's leftover a3), FPU register leftovers (f0..f3 and the condition bit), and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none. No function is held out of `TYPED`.
//!
//! A script parameter index outside the record halts with a diagnostic instead of writing past the
//! old stack buffer (unreached by fixtures and real script data).

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const MOD_OBJ_ADD_PARENT: u32 = 0x0035_5978;
const MOVE_ADD_TEX_FLIP: u32 = 0x0035_5bf0;
const MOVE_ADD_BOOST: u32 = 0x0035_5c50;
const ATTACH_MODIFIER: u32 = 0x002f_ae38;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const FLOAT_RAIL_CTOR: u32 = 0x0034_8d98;
const SPRING_RAIL_CTOR: u32 = 0x0034_9b48;

// --- Guest data, constants and named offsets. --------------------------------------------------

/// `gp`-relative globals: world cache root, script manager, and the once-init flags.
const GP_MANAGER: u32 = 0x0ce8;
const GP_WORLD_CACHE: u32 = 0x16c8;

const PARENT_INIT_FLAG: u32 = 0x251c;
const TEX_INIT_FLAG: u32 = 0x2530;
const BOOST_INIT_FLAG: u32 = 0x2534;
const FLOAT_RAIL_INIT_FLAG: u32 = 0x2544;
const SPRING_RAIL_INIT_FLAG: u32 = 0x2548;

/// Static default records and their type tables.
const PARENT_TEMPLATE: u32 = 0x004f_b738;
const TEX_TEMPLATE: u32 = 0x004f_b818;
const BOOST_TEMPLATE: u32 = 0x004f_b830;
const FLOAT_RAIL_TEMPLATE: u32 = 0x004f_ba38;
const SPRING_RAIL_TEMPLATE: u32 = 0x004f_ba90;

const PARENT_TYPES: u32 = 0x0044_61a8;
const TEX_TYPES: u32 = 0x0044_6268;
const BOOST_TYPES: u32 = 0x0044_6280;
const FLOAT_RAIL_TYPES: u32 = 0x0044_6480;
const SPRING_RAIL_TYPES: u32 = 0x0044_64d8;

/// `gp - 0x3380`: the 0.1f drag constant copied into the boost template.
const GP_BOOST_DRAG: u32 = 0x3380;
/// `gp - 0x336c`: the spring rail torque-scale multiplier.
const GP_SPRING_SCALE: u32 = 0x336c;

/// `cWScriptMan` instance field.
const MANAGER_INSTANCE: u32 = 0x290;

/// World-cache decode: root -> section table at `+8`; section -> entry table at `+0x1c`.
const CACHE_SECTIONS: u32 = 0x08;
const SECTION_ENTRIES: u32 = 0x1c;

/// `tInstanceRecord::m_pActiveNode` and `cInstanceNode` vtable (+0xc).
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;

/// `cInstanceNode::Instance` (`+0x18`), the parent record passed to `cMoveNode_addParent`.
const NODE_INSTANCE: u32 = 0x18;

/// Virtual slots of `cInstanceNode` (`{i16 delta; i16; u32 fn}`): `isType(type)` at `+0x50`
/// (delta at `+0x50`, function at `+0x54`) and `isMoveNode()` at `+0x80`/`+0x84`.
const VT_IS_TYPE: u32 = 0x50;
const VT_IS_MOVE_NODE: u32 = 0x80;

/// The dead-node type tested by the parent builder's `isType(6)` query.
const ATYPE_DEAD: u32 = 6;
const ATYPE_FLOAT_RAIL: u32 = 0x14;
const ATYPE_SPRING_RAIL: u32 = 0x15;

/// `luno_gLunoNil` (12 bytes at `0x4d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

/// Parameter-loop resume heads (events resume at the old heads).
const PARENT_FILL_HEAD: u32 = 0x002f_daa0;
const TEX_FILL_HEAD: u32 = 0x002f_e550;
const BOOST_FILL_HEAD: u32 = 0x002f_e728;
const FLOAT_RAIL_FILL_HEAD: u32 = 0x002f_f4a8;
const SPRING_RAIL_FILL_HEAD: u32 = 0x002f_f700;

/// Allocation names of the two rail nodes (`0x490000 - offset`).
const FLOAT_RAIL_NAME: u32 = 0x0048_9768;
const SPRING_RAIL_NAME: u32 = 0x0048_9778;

/// `eLunoVar_Float`: the type table value that requests int-to-float conversion.
const LUNO_TYPE_FLOAT: u32 = 2;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` returns normally and
/// left lowered when it unwinds (the old prologue/epilogue).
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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old `ldl`/`ldr` + `sdl`/`sdr` 8-byte
/// copy followed by the aligned-down `sw` of the third word.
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

/// Read a static record from guest RAM into a Rust value.
fn copy_template(c: &mut Cpu, tpl: u32, words: usize) -> Vec<u32> {
    let mut rec = Vec::with_capacity(words);
    for i in 0..words {
        rec.push(rd32(c, tpl.wrapping_add((i as u32) * 4)));
    }
    rec
}

/// Store a Rust record into the guest stack scratch a legacy callee reads through its pointer.
fn write_record(c: &mut Cpu, dst: u32, rec: &[u32]) {
    for (i, &w) in rec.iter().enumerate() {
        c.sw(dst.wrapping_add((i as u32) * 4), w as u64);
    }
}

/// The parameter loop shared by the builders: each `(idx, val, type)` entry at `params` (count
/// `count`) stores its value into `rec[idx]`, converting an int to a PS2 float when the type table
/// says `eLunoVar_Float` and the entry's type does not match.
fn fill_record(
    c: &mut Cpu,
    rec: &mut [u32],
    count: u64,
    params: u64,
    types: u32,
    head: u32,
) -> R<()> {
    if (count as i64) <= 0 {
        return Ok(());
    }
    let mut remaining = count;
    let mut rec_full = params;
    loop {
        let ent = rec_full as u32;
        let idx = rd32(c, ent);
        let kind = rd32(c, ent.wrapping_add(0x0c));
        let expected = rd32(c, types.wrapping_add(idx.wrapping_shl(2)));
        let bits = if kind == expected || expected != LUNO_TYPE_FLOAT {
            rd32(c, ent.wrapping_add(4))
        } else {
            let raw = rd32(c, ent.wrapping_add(4));
            FpuF32::from_i32(raw as i32).0
        };
        let slot = idx as usize;
        if slot < rec.len() {
            rec[slot] = bits;
        } else {
            (c.hooks.fatal)(c, head, "script argument index outside record");
            return Ok(());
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
    Ok(())
}

/// Resolve a world-script instance id: `-1` is the script manager's current instance, otherwise
/// the low byte selects a cache section, the rest an entry whose packed handle (`memloc`) is
/// decoded as `(value >> 8) << 2`; missing sections/entries/handles yield 0.
fn lookup_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return rd32(c, manager.wrapping_add(MANAGER_INSTANCE));
    }
    let world = rd32(c, gp.wrapping_add(GP_WORLD_CACHE));
    let root = rd32(c, world);
    let sections = rd32(c, root.wrapping_add(CACHE_SECTIONS));
    let section = rd32(c, sections.wrapping_add((id & 0xff).wrapping_shl(2)));
    if section == 0 {
        return 0;
    }
    let entries = rd32(c, section.wrapping_add(SECTION_ENTRIES));
    let word = rd32(c, entries.wrapping_add(id.wrapping_shr(8).wrapping_shl(2)));
    let v = word >> 8;
    if v == 0 {
        return 0;
    }
    v.wrapping_shl(2)
}

/// Read a `{i16 delta; u16; u32 fn}` virtual slot of `node` (`vt = *(node + 0xc)`) and call it
/// with `this = node + delta` and the optional second argument in `a1`; returns the whole `v0`.
fn call_vslot(c: &mut Cpu, node: u32, slot: u32, a1: Option<u64>) -> R<u64> {
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot.wrapping_add(4))) as u32;
    let this = sx(node.wrapping_add(delta));
    call_full(c, func, [this, a1.unwrap_or(0), 0, 0, 0, 0, 0, 0])
}

// --- WScriptFn_AddParentModifier (0x002fd9f8). ------------------------------------------------

/// `t3Vector WScriptFn_AddParentModifier(out, n, params)` (0x2fd9f8): builds the 28-byte
/// `tAddParentData` record from the static defaults and the script arguments, resolves the child
/// and parent instances, and when the parent's active node is not dead (`!isType(6)`) and the
/// child's node is a move node (`isMoveNode`), calls `cMoveNode_addParent(childNode, parentNode->
/// Instance, mesh, &offset)` with the three record floats and a zero `w`. Copies the static nil
/// value to `out` and returns the whole `out` pointer.
pub fn wscript_fn_add_parent_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        if rd32(c, gp.wrapping_add(PARENT_INIT_FLAG)) == 0 {
            c.sw(PARENT_TEMPLATE, 0xffff_ffff);
            c.sw(PARENT_TEMPLATE.wrapping_add(4), 0xffff_ffff);
            c.sw(PARENT_TEMPLATE.wrapping_add(8), 0);
            c.sw(PARENT_TEMPLATE.wrapping_add(0x0c), 0);
            c.sw(PARENT_TEMPLATE.wrapping_add(0x10), 0);
            c.sw(PARENT_TEMPLATE.wrapping_add(0x14), 0);
            c.sw(gp.wrapping_add(PARENT_INIT_FLAG), 1);
        }
        let mut rec = copy_template(c, PARENT_TEMPLATE, 7);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf_ptr, PARENT_TEMPLATE, 0x1c])?;
        fill_record(c, &mut rec, count, params, PARENT_TYPES, PARENT_FILL_HEAD)?;

        // Child instance (id word 0); a missing instance is not checked before reading its node
        // (`lw 0xc`), matching the old body.
        let child_inst = lookup_instance(c, gp, rec[0]);
        let parent_id = rec[1];
        if parent_id != 0xffff_ffff {
            let parent_inst = lookup_instance(c, gp, parent_id);
            let parent_node = if parent_inst == 0 {
                0
            } else {
                rd32(c, parent_inst.wrapping_add(INSTANCE_ACTIVE_NODE))
            };
            if parent_node != 0 {
                let is_dead = call_vslot(c, parent_node, VT_IS_TYPE, Some(ATYPE_DEAD as u64))?;
                if is_dead == 0 {
                    let child_node = rd32(c, child_inst.wrapping_add(INSTANCE_ACTIVE_NODE));
                    if child_node != 0 {
                        let movable = call_vslot(c, child_node, VT_IS_MOVE_NODE, None)?;
                        if movable != 0 {
                            let off_ptr = frame.wrapping_add(0x30);
                            c.sw(off_ptr, rec[3] as u64);
                            c.sw(off_ptr.wrapping_add(4), rec[4] as u64);
                            c.sw(off_ptr.wrapping_add(8), rec[5] as u64);
                            c.sw(off_ptr.wrapping_add(0x0c), 0);
                            let parent_record = c.lw(parent_node.wrapping_add(NODE_INSTANCE));
                            call_full(
                                c,
                                MOD_OBJ_ADD_PARENT,
                                [
                                    sx(child_node),
                                    parent_record,
                                    sx(rec[2]),
                                    sx(off_ptr),
                                    0,
                                    0,
                                    0,
                                    0,
                                ],
                            )?;
                        }
                    }
                }
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddTexFlipModifier (0x002fe4a8) and AddBoostModifier (0x002fe668). -------------

struct ModSite {
    frame: u32,
    flag_gp: u32,
    template: u32,
    copy_len: u32,
    words: usize,
    types: u32,
    fill_head: u32,
    move_fn: u32,
    boost: bool,
}

const TEX_SITE: ModSite = ModSite {
    frame: 0x80,
    flag_gp: TEX_INIT_FLAG,
    template: TEX_TEMPLATE,
    copy_len: 0x18,
    words: 6,
    types: TEX_TYPES,
    fill_head: TEX_FILL_HEAD,
    move_fn: MOVE_ADD_TEX_FLIP,
    boost: false,
};

const BOOST_SITE: ModSite = ModSite {
    frame: 0x90,
    flag_gp: BOOST_INIT_FLAG,
    template: BOOST_TEMPLATE,
    copy_len: 0x24,
    words: 9,
    types: BOOST_TYPES,
    fill_head: BOOST_FILL_HEAD,
    move_fn: MOVE_ADD_BOOST,
    boost: true,
};

/// Shared body of the two modifier builders: one-time template defaults, the parameter record,
/// instance lookup, and the `isMoveNode` -> `cMoveNode_add*` tail. Returns the whole `out` pointer
/// after copying nil to it.
fn wsm_add_modifier(c: &mut Cpu, site: &ModSite, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, site.frame, |c, frame| {
        if rd32(c, gp.wrapping_add(site.flag_gp)) == 0 {
            let t = site.template;
            if site.boost {
                let drag = rd32(c, gp.wrapping_sub(GP_BOOST_DRAG));
                c.sw(t, 0xffff_ffff);
                c.sw(t.wrapping_add(0x04), 1);
                c.sw(t.wrapping_add(0x08), 0);
                c.sw(t.wrapping_add(0x0c), drag as u64);
                c.sw(t.wrapping_add(0x10), 0x41a0_0000);
                c.sw(t.wrapping_add(0x14), 0);
                c.sw(t.wrapping_add(0x18), 0);
                c.sw(t.wrapping_add(0x1c), 0x3f80_0000);
            } else {
                c.sw(t, 0xffff_ffff);
                c.sw(t.wrapping_add(0x04), 0);
                c.sw(t.wrapping_add(0x08), 0);
                c.sw(t.wrapping_add(0x0c), 0);
                c.sw(t.wrapping_add(0x10), 0x4000_0000);
            }
            c.sw(gp.wrapping_add(site.flag_gp), 1);
        }
        let mut rec = copy_template(c, site.template, site.words);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf_ptr, site.template, site.copy_len])?;
        fill_record(c, &mut rec, count, params, site.types, site.fill_head)?;
        let inst = lookup_instance(c, gp, rec[0]);
        let node = rd32(c, inst.wrapping_add(INSTANCE_ACTIVE_NODE));
        if node != 0 {
            let movable = call_vslot(c, node, VT_IS_MOVE_NODE, None)?;
            if movable != 0 {
                write_record(c, buf_ptr, &rec);
                call_full(c, site.move_fn, [sx(node), sx(buf_ptr), 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

/// `t3Vector WScriptFn_AddTexFlipModifier(out, n, params)` (0x2fe4a8): adds a tex-flip modifier
/// (24-byte record, defaults `InstId -1`, `Speed 2.0f`) to the instance's move node.
pub fn wscript_add_tex_flip_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    wsm_add_modifier(c, &TEX_SITE, out_full, count, params)
}

/// `t3Vector WScriptFn_AddBoostModifier(out, n, params)` (0x2fe668): adds a boost modifier
/// (36-byte record, defaults `InstId -1`, `Type 1`, `Drag` from `gp-0x3380`, `MaxSpeed 20.0f`,
/// `BoostZ 1.0f`) to the instance's move node.
pub fn wscript_add_boost_modifier(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    wsm_add_modifier(c, &BOOST_SITE, out_full, count, params)
}

// --- WorldObjFactory_FloatRail (0x002ff390) and _SpringRail (0x002ff5e8). ---------------------

struct RailSite {
    flag_gp: u32,
    template: u32,
    types: u32,
    fill_head: u32,
    attach_type: u64,
    name: u32,
    ctor: u32,
    spring: bool,
}

const FLOAT_RAIL_SITE: RailSite = RailSite {
    flag_gp: FLOAT_RAIL_INIT_FLAG,
    template: FLOAT_RAIL_TEMPLATE,
    types: FLOAT_RAIL_TYPES,
    fill_head: FLOAT_RAIL_FILL_HEAD,
    attach_type: ATYPE_FLOAT_RAIL as u64,
    name: FLOAT_RAIL_NAME,
    ctor: FLOAT_RAIL_CTOR,
    spring: false,
};

const SPRING_RAIL_SITE: RailSite = RailSite {
    flag_gp: SPRING_RAIL_INIT_FLAG,
    template: SPRING_RAIL_TEMPLATE,
    types: SPRING_RAIL_TYPES,
    fill_head: SPRING_RAIL_FILL_HEAD,
    attach_type: ATYPE_SPRING_RAIL as u64,
    name: SPRING_RAIL_NAME,
    ctor: SPRING_RAIL_CTOR,
    spring: true,
};

/// The shared body of the two rail factories: one-time 88-byte template defaults (`InstId0..8`
/// and `Mesh1..8` = -1, `Flags` = 1, spring/damp 0.5f, scale 1.0f), the parameter record, instance
/// lookup, `checkActiveNode(node, type, buf)` and the node allocation/constructor tail. The spring
/// variant scales the record's `TorqueScale` word (`+0x50`) by `*(gp-0x336c)` with PS2 `mul.s`
/// before allocating. Returns the whole `out` pointer after copying nil to it.
fn wsc_rail_factory(
    c: &mut Cpu,
    site: &RailSite,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xd0, |c, frame| {
        if rd32(c, gp.wrapping_add(site.flag_gp)) == 0 {
            let t = site.template;
            for i in 0..17u32 {
                c.sw(t.wrapping_add(i * 4), 0xffff_ffff);
            }
            c.sw(t.wrapping_add(0x44), 1);
            c.sw(t.wrapping_add(0x48), 0x3f00_0000);
            c.sw(t.wrapping_add(0x4c), 0x3f00_0000);
            c.sw(t.wrapping_add(0x50), 0x3f80_0000);
            c.sw(gp.wrapping_add(site.flag_gp), 1);
        }
        let mut rec = copy_template(c, site.template, 22);
        let buf_ptr = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf_ptr, site.template, 0x58])?;
        fill_record(c, &mut rec, count, params, site.types, site.fill_head)?;
        let inst = lookup_instance(c, gp, rec[0]);
        if inst != 0 {
            let node = rd32(c, inst.wrapping_add(INSTANCE_ACTIVE_NODE));
            let mut attached = false;
            if node != 0 {
                write_record(c, buf_ptr, &rec);
                let res = call_full(
                    c,
                    ATTACH_MODIFIER,
                    [sx(node), site.attach_type, sx(buf_ptr), 0, 0, 0, 0, 0],
                )?;
                attached = res != 0;
            }
            if !attached {
                if site.spring {
                    let scale = rd32(c, gp.wrapping_sub(GP_SPRING_SCALE));
                    rec[20] = (FpuF32(rec[20]) * FpuF32(scale)).0;
                }
                write_record(c, buf_ptr, &rec);
                let alloc = call_full(
                    c,
                    MEM_MAN_ALLOC,
                    [0x80, sx(site.name), 0x2000_0000, 0, 0, 0, 0, 0],
                )?;
                call_full(c, site.ctor, [alloc, sx(inst), sx(buf_ptr), 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

/// `t3Vector WorldObjFactory_FloatRail(out, n, params)` (0x2ff390): builds a float-rail record and
/// attaches a float-rail node when the instance has no active node or `checkActiveNode` refuses.
pub fn world_obj_factory_float_rail(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    wsc_rail_factory(c, &FLOAT_RAIL_SITE, out_full, count, params)
}

/// `t3Vector WorldObjFactory_SpringRail(out, n, params)` (0x2ff5e8): the spring-rail variant,
/// scaling the record's torque scale before the node constructor.
pub fn world_obj_factory_spring_rail(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    wsc_rail_factory(c, &SPRING_RAIL_SITE, out_full, count, params)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_wscript_fn_add_parent_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_parent_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_add_tex_flip_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_add_tex_flip_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_add_boost_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_add_boost_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_float_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_float_rail(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_spring_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_spring_rail(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_d9f8,
        a_wscript_fn_add_parent_modifier,
        "WScriptFn_AddParentModifier",
    ),
    (
        0x002f_e4a8,
        a_wscript_add_tex_flip_modifier,
        "WScriptFn_AddTexFlipModifier",
    ),
    (
        0x002f_e668,
        a_wscript_add_boost_modifier,
        "WScriptFn_AddBoostModifier",
    ),
    (
        0x002f_f390,
        a_world_obj_factory_float_rail,
        "WorldObjFactory_FloatRail",
    ),
    (
        0x002f_f5e8,
        a_world_obj_factory_spring_rail,
        "WorldObjFactory_SpringRail",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_7`).
    const GATE: u32 = DATA + 0x44e0;
    const MAGIC: u32 = 0x5e31_000c;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const CFG: u32 = FX + 0x100;
    const CFG_ATTACH_RET: u32 = CFG;
    const CFG_ALLOC_RET: u32 = CFG + 0x08;
    const CFG_Q0_THIS: u32 = CFG + 0x10;
    const CFG_Q0_RET: u32 = CFG + 0x18;
    const CFG_Q1_THIS: u32 = CFG + 0x20;
    const CFG_Q1_RET: u32 = CFG + 0x28;
    const PARAMS: u32 = FX + 0x1000;
    const OUT: u32 = FX + 0x2000;
    const JOURNAL_ATTACH: u32 = FX + 0x2100;
    const JOURNAL_CTOR: u32 = FX + 0x2200;
    const JOURNAL_MOVE: u32 = FX + 0x2300;
    const JOURNAL_PARENT: u32 = FX + 0x2400;
    const WCACHE: u32 = FX + 0x4000;
    const WROOT: u32 = FX + 0x4020;
    const WSECTIONS: u32 = FX + 0x4100;
    const WSECTION: u32 = FX + 0x4600;
    const WENTRIES: u32 = FX + 0x4800;
    const MANAGER: u32 = FX + 0x5000;
    const INST0: u32 = FX + 0x5700;
    const INST1: u32 = FX + 0x5800;
    const NODE0: u32 = FX + 0x5900;
    const VT0: u32 = FX + 0x5a00;
    const PARENT_NODE: u32 = FX + 0x5b00;
    const PARENT_VT: u32 = FX + 0x5c00;
    const PARENT_RECORD: u32 = FX + 0x5d00;
    const CHILD_NODE: u32 = FX + 0x5e00;
    const CHILD_VT: u32 = FX + 0x5f00;

    /// A real leaf used by the fixtures as the virtual query target (`isType` returns 0).
    const QUERY_FUNC: u32 = 0x0014_06c0;

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_query(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let res = if this == rd32(c, CFG_Q0_THIS) {
            c.bus.read64(CFG_Q0_RET)
        } else if this == rd32(c, CFG_Q1_THIS) {
            c.bus.read64(CFG_Q1_RET)
        } else {
            0
        };
        c.g[V0][0] = res;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_attach(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_attach),
                ssx3_ee::s10::f_002fae38__generated,
            );
        }
        let buf = c.g[A2][0] as u32;
        for i in 0..22u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_ATTACH.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = c.bus.read64(CFG_ATTACH_RET);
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
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_float_ctor(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_float_ctor),
                ssx3_ee::s11::f_00348d98__generated,
            );
        }
        let buf = c.g[A2][0] as u32;
        for i in 0..22u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_CTOR.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spring_ctor(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spring_ctor),
                ssx3_ee::s11::f_00349b48__generated,
            );
        }
        let buf = c.g[A2][0] as u32;
        for i in 0..22u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_CTOR.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_parent_mod(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_parent_mod),
                ssx3_ee::s11::f_00355978__generated,
            );
        }
        let off = c.g[A3][0] as u32;
        for i in 0..4u32 {
            let w = c.bus.read32(off.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_PARENT.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_move_tex(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_move_tex),
                ssx3_ee::s11::f_00355bf0__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..6u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_MOVE.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_move_boost(c: &mut Cpu) {
        if rd32(c, GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_move_boost),
                ssx3_ee::s11::f_00355c50__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..9u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_MOVE.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_query,
                prev_cell(fake_query),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FAE38),
                fake_attach,
                prev_cell(fake_attach),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00348D98),
                fake_float_ctor,
                prev_cell(fake_float_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00349B48),
                fake_spring_ctor,
                prev_cell(fake_spring_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355978),
                fake_parent_mod,
                prev_cell(fake_parent_mod),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355BF0),
                fake_move_tex,
                prev_cell(fake_move_tex),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355C50),
                fake_move_boost,
                prev_cell(fake_move_boost),
            );
        });
        c.bus.write32(GATE, MAGIC);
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

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        arm(c);
        r
    }

    fn tag(ptr: u32) -> u32 {
        ptr.wrapping_shr(2).wrapping_shl(8)
    }

    fn delta_for(seed: u32, salt: u32) -> i16 {
        match seed.wrapping_add(salt.wrapping_mul(17)) % 4 {
            0 => 0,
            1 => 4,
            2 => -4,
            _ => 0x10,
        }
    }

    fn adjust_this(node: u32, delta: i16) -> u32 {
        node.wrapping_add(delta as i32 as u32)
    }

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            let w = r.next_u32();
            put32(c, LUNO_NIL.wrapping_add(4 * i), w);
        }
    }

    fn seed_template(c: &mut Cpu, r: &mut Rng, tpl: u32, words: u32) {
        for i in 0..words {
            let w = r.next_u32();
            put32(c, tpl.wrapping_add(4 * i), w);
        }
    }

    fn seed_types(c: &mut Cpu, addr: u32, vals: &[u32]) {
        for (i, &v) in vals.iter().enumerate() {
            put32(c, addr.wrapping_add(4 * i as u32), v);
        }
    }

    fn seed_world(c: &mut Cpu, inst0: u32, inst1: u32, mgr_inst: u32) {
        put32(c, GAME_GP + GP_WORLD_CACHE, WCACHE);
        put32(c, WCACHE, WROOT);
        put32(c, WROOT + CACHE_SECTIONS, WSECTIONS);
        put32(c, WSECTIONS, WSECTION);
        put32(c, WSECTIONS + 4, 0);
        put32(c, WSECTION + SECTION_ENTRIES, WENTRIES);
        put32(c, WENTRIES, tag(inst0));
        put32(c, WENTRIES + 4, tag(inst1));
        put32(c, WENTRIES + 8, 0);
        put32(c, WENTRIES + 12, 0x80);
        put32(c, GAME_GP + GP_MANAGER, MANAGER);
        put32(c, MANAGER + MANAGER_INSTANCE, mgr_inst);
    }

    fn seed_query_node(c: &mut Cpu, node: u32, vt: u32, slot: u32, delta: i16) {
        put32(c, node + NODE_VTABLE, vt);
        put16(c, vt + slot, delta as u16);
        put32(c, vt + slot + 4, QUERY_FUNC);
    }

    fn write_entry(c: &mut Cpu, at: u32, idx: u32, val: u32, kind: u32) {
        put32(c, at, idx);
        put32(c, at + 4, val);
        put32(c, at + 8, 0);
        put32(c, at + 0x0c, kind);
    }

    // --- WScriptFn_AddParentModifier fixture. -------------------------------------------------

    fn parent_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2fd9f8, 0x002f_d9f8);
        let k = seed;
        let flag = if k % 2 == 0 { 0u32 } else { 1 };
        put32(c, GAME_GP + PARENT_INIT_FLAG, flag);
        seed_types(c, PARENT_TYPES, &[0, 0, 1, 2, 1, 2]);
        seed_template(c, &mut r, PARENT_TEMPLATE, 7);

        let child_case = (k / 8) % 7;
        let child_id = match child_case {
            0 | 1 => 0xffff_ffff,
            2 | 3 => 0,
            4 => 0x200,
            5 => 0x300,
            _ => 1,
        };
        let child_node_on = matches!(child_case, 0 | 2);
        let mgr_inst = if child_case == 1 { 0 } else { INST0 };

        let parent_case = (k / 56) % 6;
        let parent_id = match parent_case {
            0 => 0xffff_ffff,
            1 => 0x200,
            _ => 0x100,
        };
        let parent_node_on = matches!(parent_case, 3 | 4 | 5);

        if flag == 1 {
            put32(c, PARENT_TEMPLATE, child_id);
            put32(c, PARENT_TEMPLATE + 4, parent_id);
        }

        let cm = (k / 2) % 4;
        let (count, n) = match cm {
            0 => (0u64, 0u32),
            1 => (1, 1),
            2 => (2, 2),
            _ => (3, 3),
        };
        if n >= 1 {
            write_entry(c, PARAMS, 0, child_id, 0);
        }
        if n >= 2 {
            write_entry(c, PARAMS + 16, 1, parent_id, 0);
        }
        if n >= 3 {
            let (idx, kind, val) = match (k / 4) % 3 {
                0 => (3u32, 0u32, 0x8000_0001u32),
                1 => (4, 0, 0xffff_ffff),
                _ => (5, 2, r.next_u32()),
            };
            write_entry(c, PARAMS + 32, idx, val, kind);
        }

        seed_world(c, INST0, INST1, mgr_inst);
        put32(
            c,
            INST0 + INSTANCE_ACTIVE_NODE,
            if child_node_on { CHILD_NODE } else { 0 },
        );
        put32(
            c,
            INST1 + INSTANCE_ACTIVE_NODE,
            if parent_node_on { PARENT_NODE } else { 0 },
        );
        let child_delta = delta_for(seed, 1);
        seed_query_node(c, CHILD_NODE, CHILD_VT, VT_IS_MOVE_NODE, child_delta);
        let parent_delta = delta_for(seed, 2);
        seed_query_node(c, PARENT_NODE, PARENT_VT, VT_IS_TYPE, parent_delta);
        put32(c, PARENT_NODE + NODE_INSTANCE, PARENT_RECORD);

        put32(c, CFG_Q0_THIS, adjust_this(PARENT_NODE, parent_delta));
        let parent_ret = if parent_case == 3 {
            match seed % 3 {
                0 => 1u64,
                1 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            }
        } else {
            0
        };
        put64(c, CFG_Q0_RET, parent_ret);
        put32(c, CFG_Q1_THIS, adjust_this(CHILD_NODE, child_delta));
        let child_ret = if parent_case == 5 {
            match (seed / 3) % 3 {
                0 => 1u64,
                1 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            }
        } else {
            0
        };
        put64(c, CFG_Q1_RET, child_ret);

        seed_nil(c, &mut r);
        fill(c, &mut r, OUT, 4);
        c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
        c.g[A1][0] = count;
        c.g[A2][0] = high_bits(&mut r, seed / 2) | PARAMS as u64;
    }

    // --- Modifier fixture (tex flip / boost). -------------------------------------------------

    fn mod_fixture(c: &mut Cpu, seed: u32, site: &ModSite, entry: u32) {
        let mut r = prepare(c, seed, entry as u64 ^ 0x5e31, entry);
        let k = seed;
        let flag = if k % 2 == 0 { 0u32 } else { 1 };
        put32(c, GAME_GP + site.flag_gp, flag);
        seed_types(c, site.types, &[0, 1, 2]);
        seed_template(c, &mut r, site.template, site.words as u32);

        let case = (k / 10) % 8;
        let id = match case {
            0 | 1 | 2 => 0xffff_ffff,
            3 | 4 => 0,
            5 => 1,
            6 => 0x200,
            _ => 0x300,
        };
        let node_on = matches!(case, 0 | 4);
        let mgr_inst = if case == 2 { 0 } else { INST0 };
        if flag == 1 {
            put32(c, site.template, id);
        }

        let cm = (k / 2) % 5;
        let (count, n) = match cm {
            0 => (0u64, 0u32),
            1 => (1, 1),
            2 => (2, 2),
            3 => (3, 3),
            _ => (u64::MAX, 0),
        };
        if n >= 1 {
            write_entry(c, PARAMS, 0, id, 0);
        }
        if n >= 2 {
            let raw = match seed % 4 {
                0 => 0x8000_0001,
                1 => 0,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            write_entry(c, PARAMS + 16, 1, raw, 0);
        }
        if n >= 3 {
            let kind = if (seed / 4) % 2 == 0 { 0 } else { 2 };
            let raw = match seed % 4 {
                0 => 0x8000_0001,
                1 => 0,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            write_entry(c, PARAMS + 32, 2, raw, kind);
        }

        seed_world(c, INST0, INST1, mgr_inst);
        put32(
            c,
            INST0 + INSTANCE_ACTIVE_NODE,
            if node_on { NODE0 } else { 0 },
        );
        let delta = delta_for(seed, 3);
        seed_query_node(c, NODE0, VT0, VT_IS_MOVE_NODE, delta);
        put32(c, CFG_Q0_THIS, adjust_this(NODE0, delta));
        let mov = match (k / 80) % 3 {
            0 => 0u64,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        put64(c, CFG_Q0_RET, mov);

        seed_nil(c, &mut r);
        fill(c, &mut r, OUT, 4);
        c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
        c.g[A1][0] = count;
        c.g[A2][0] = high_bits(&mut r, seed / 2) | PARAMS as u64;
    }

    // --- Rail fixture (float / spring). -------------------------------------------------------

    fn rail_fixture(c: &mut Cpu, seed: u32, site: &RailSite, entry: u32) {
        let mut r = prepare(c, seed, entry as u64 ^ 0x5e32, entry);
        let k = seed;
        let flag = if k % 2 == 0 { 0u32 } else { 1 };
        put32(c, GAME_GP + site.flag_gp, flag);
        seed_types(c, site.types, &[0, 0, 2, 1, 2]);
        seed_template(c, &mut r, site.template, 22);

        let case = (k / 10) % 7;
        let id = match case {
            0 | 1 => 0xffff_ffff,
            2 | 3 => 0,
            4 => 1,
            5 => 0x200,
            _ => 0x300,
        };
        let node_on = matches!(case, 0 | 3);
        let mgr_inst = if case == 1 { 0 } else { INST0 };
        if flag == 1 {
            put32(c, site.template, id);
        }

        let cm = (k / 2) % 5;
        let (count, n) = match cm {
            0 => (0u64, 0u32),
            1 => (1, 1),
            2 => (2, 2),
            3 => (3, 3),
            _ => (u64::MAX, 0),
        };
        if n >= 1 {
            write_entry(c, PARAMS, 0, id, 0);
        }
        if n >= 2 {
            let (idx, raw) = if (seed / 4) % 2 == 0 {
                (
                    2u32,
                    match seed % 4 {
                        0 => 0x8000_0001,
                        1 => 0,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                )
            } else {
                (
                    3u32,
                    match seed % 4 {
                        0 => 0x8000_0001,
                        1 => 0,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                )
            };
            write_entry(c, PARAMS + 16, idx, raw, 0);
        }
        if n >= 3 {
            let raw = match seed % 4 {
                0 => 0x8000_0001,
                1 => 0,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            write_entry(c, PARAMS + 32, 4, raw, 2);
        }

        seed_world(c, INST0, INST1, mgr_inst);
        put32(
            c,
            INST0 + INSTANCE_ACTIVE_NODE,
            if node_on { NODE0 } else { 0 },
        );
        let attach_ret = match seed % 3 {
            0 => 0u64,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        put64(c, CFG_ATTACH_RET, attach_ret);
        let alloc_ret = match seed % 4 {
            0 => 0x0000_0001_0000_0000u64,
            1 => 0x1234_5678_9abc_def0,
            2 => 0xffff_ffff_8000_0000,
            _ => full64(&mut r),
        };
        put64(c, CFG_ALLOC_RET, alloc_ret);
        let scale = match seed % 5 {
            0 => 0x3f80_0000u32,
            1 => 0x3f00_0000,
            2 => 0x0000_0001,
            3 => 0x7f7f_ffff,
            _ => r.edge_f32(),
        };
        put32(c, GAME_GP.wrapping_sub(GP_SPRING_SCALE), scale);

        seed_nil(c, &mut r);
        fill(c, &mut r, OUT, 4);
        c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
        c.g[A1][0] = count;
        c.g[A2][0] = high_bits(&mut r, seed / 2) | PARAMS as u64;
    }

    // --- Pairs. -------------------------------------------------------------------------------

    fn old_add_parent(c: &mut Cpu) {
        ssx3_ee::s10::f_002fd9f8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_add_parent(c: &mut Cpu) {
        a_wscript_fn_add_parent_modifier(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_add_tex(c: &mut Cpu) {
        ssx3_ee::s10::f_002fe4a8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_add_tex(c: &mut Cpu) {
        a_wscript_add_tex_flip_modifier(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_add_boost(c: &mut Cpu) {
        ssx3_ee::s10::f_002fe668__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_add_boost(c: &mut Cpu) {
        a_wscript_add_boost_modifier(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_float_rail(c: &mut Cpu) {
        ssx3_ee::s10::f_002ff390__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_float_rail(c: &mut Cpu) {
        a_world_obj_factory_float_rail(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_spring_rail(c: &mut Cpu) {
        ssx3_ee::s10::f_002ff5e8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_spring_rail(c: &mut Cpu) {
        a_world_obj_factory_spring_rail(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- WScriptFn_AddParentModifier. ---------------------------------------------------------
    // Branches: static init flag clear/set; parameter count 0/1/2/3 (loop skip, int store,
    // expected-float conversion and match); child lookup -1/manager, valid instance node on/off,
    // missing entry, zero handle, missing section; parent id -1, missing entry, active node 0,
    // `isType(6)` false/true (including high-word-only true); child node absent/present,
    // `isMoveNode` false/true (including high-word-only true); `cMoveNode_addParent` with the
    // offset array (journaled) and sign-extended mesh/parent-record lanes; nil copy and whole
    // 64-bit returned out pointer. Not reached: parameter index outside the record (typed halts),
    // event delivery at the loop back edge (no cycles in native code / 60 Hz fixtures).

    #[test]
    fn wscript_fn_add_parent_modifier_boundary() {
        fakes::boundary(old_add_parent, new_add_parent, 336, &|c, seed| {
            parent_fixture(c, seed);
        });
    }

    // --- WScriptFn_AddTexFlipModifier. --------------------------------------------------------
    // Branches: static init flag clear/set; parameter count 0/1/2/3/negative (loop skip, int match,
    // expected!=2 int mismatch and float conversion); lookup -1/manager, manager instance 0,
    // valid instance node on/off, missing section/entry, zero handle; node query false/true
    // (including high-word-only true) and `cMoveNode_addTexFlip` with the 6-word record journaled;
    // nil copy and whole 64-bit returned out pointer. Not reached: out-of-record parameter index
    // and event back-edge delivery.

    #[test]
    fn wscript_add_tex_flip_modifier_boundary() {
        fakes::boundary(old_add_tex, new_add_tex, 240, &|c, seed| {
            mod_fixture(c, seed, &TEX_SITE, 0x002f_e4a8);
        });
    }

    // --- WScriptFn_AddBoostModifier. ----------------------------------------------------------
    // Branches: static init flag clear/set (drag word from gp, 1/0/20.0f/0/0/1.0f fields);
    // parameter count 0/1/2/3/negative (loop skip, int match/mismatch and float conversion);
    // lookup -1/manager, manager instance 0, valid instance node on/off, missing section/entry,
    // zero handle; node query false/true (including high-word-only true) and
    // `cMoveNode_addBoost` with the 9-word record journaled; nil copy and whole 64-bit returned
    // out pointer. Not reached: out-of-record parameter index and event back-edge delivery.

    #[test]
    fn wscript_add_boost_modifier_boundary() {
        fakes::boundary(old_add_boost, new_add_boost, 240, &|c, seed| {
            mod_fixture(c, seed, &BOOST_SITE, 0x002f_e668);
        });
    }

    // --- WorldObjFactory_FloatRail. -----------------------------------------------------------
    // Branches: static init flag clear/set (17 -1 words, Flags 1, 0.5/0.5/1.0 floats, untouched
    // trailing word); parameter count 0/1/2/3/negative (loop skip, int match/mismatch and float
    // conversion); lookup -1/manager, manager instance 0 early return, valid instance node
    // off/on, missing section/entry, zero handle; `checkActiveNode` returning false (node tail)
    // and true with low value and high-word-only value (nil epilogue only); allocation result
    // whole 64-bit forwarded to the constructor; attach and constructor buffer journals (22
    // words) plus nil copy and whole 64-bit returned out pointer. Not reached: out-of-record
    // parameter index and event back-edge delivery.

    #[test]
    fn world_obj_factory_float_rail_boundary() {
        fakes::boundary(old_float_rail, new_float_rail, 210, &|c, seed| {
            rail_fixture(c, seed, &FLOAT_RAIL_SITE, 0x002f_f390);
        });
    }

    // --- WorldObjFactory_SpringRail. ----------------------------------------------------------
    // The float-rail branches plus the spring node's `TorqueScale` word scaled by `*(gp-0x336c)`
    // with PS2 `mul.s`: edge float constants and template scales, verified through the
    // constructor buffer journal (`+0x50` word, unscaled in the attach journal when attach ran).
    // Not reached: out-of-record parameter index and event back-edge delivery.

    #[test]
    fn world_obj_factory_spring_rail_boundary() {
        fakes::boundary(old_spring_rail, new_spring_rail, 210, &|c, seed| {
            rail_fixture(c, seed, &SPRING_RAIL_SITE, 0x002f_f5e8);
        });
    }
}

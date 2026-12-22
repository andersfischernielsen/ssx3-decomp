//! `seg_1fbe38_3` (segment loader), native: the halo-modifier and flag script factories,
//! the particle-node factory, the animation-frame query and the two event-type helpers.
//!
//! The script parameter records, the template globals (`D_004FBD68`, `D_004FB640`,
//! `D_004FB540`), the `gp`-relative `D_1680`/`IsEventType` defaults and the world-cache chains
//! stay in guest RAM at their real layouts: the record words are reached through named offsets
//! and the parameter overlay uses the same index/type-table layout as the scripts. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes, so the call logs match the generated bodies' (same-unit calls included). The old
//! bodies' private `MEM_copy` of the static template into the record is folded into Rust
//! (`copy_bytes`); the resulting record bytes are identical and the old call is mapped out in
//! the boundary tests. The two stack record buffers (`0x28`/`0x6c` bytes) are typed-filled
//! scratch lent to the legacy halo-add / flag-node calls (accepted Rule 4 bridge).
//!
//! Floats: the only float work is the PS2 `cvt.s.w` of an integer argument into a type-2 field
//! ([`FpuF32::from_i32`]) and the lifetime clamp's `c.lt.s` comparison ([`FpuF32::lt`]); all
//! values written to guest RAM are bit-exact. Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers (apart from the two accepted record buffers), event delivery
//! at the old parameter-loop back edges (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), stale argument registers for callees that ignore them, and
//! the read-back of the template's trailing `WScriptNullType` byte through a stack copy. Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const CHECK_ACTIVE_NODE: u32 = 0x002f_ae38;
const PARTICLE_CTOR: u32 = 0x0035_78a8;
const FLAG_CTOR: u32 = 0x0034_add8;
const ADD_HALO: u32 = 0x0035_5eb0;
const EVENT_TYPE_MATCHES: u32 = 0x0030_3df8;
const LUNO_CAST_FLOAT: u32 = 0x0022_6618;
const LUNO_CAST_INT: u32 = 0x0022_6610;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The static 12-byte `luno_gLunoNil` result copied to every factory's out pointer.
const RESULT_NIL: u32 = 0x004c_9098;
const RESULT_LEN: u32 = 12;

/// `tAddHaloData` template (`D_004FBD68`), its static-init guard (`gp + 0x2764`) and its
/// script-parameter type table (`AddHaloFunc_types`, `0x0044_66b0`).
const HALO_TEMPLATE: u32 = 0x004f_bd68;
const HALO_TEMPLATE_LEN: u32 = 0x28;
const GP_HALO_GUARD: u32 = 0x2764;
const HALO_PARAM_TYPES: u32 = 0x0044_66b0;

/// `tMakeParticleData` template (`D_004FB640`), its guard (`gp + 0x2514`), its type table
/// (`MakeParticleFunc_types`, `0x0044_60b0`), and the node's object id / lifetime fields.
const PARTICLE_TEMPLATE: u32 = 0x004f_b640;
const PARTICLE_TEMPLATE_LEN: u32 = 0xe0;
const GP_PARTICLE_GUARD: u32 = 0x2514;
const PARTICLE_PARAM_TYPES: u32 = 0x0044_60b0;
const PARTICLE_NODE_OBJECT: u32 = 0xd8;
const PARTICLE_LIFE: u32 = 0x14;
const PARTICLE_LIFE_R: u32 = 0x1c;
const PARTICLE_ATTACH_TYPE: u64 = 0xd;

/// `tMakeFlagData` template (`D_004FB540`), its guard (`gp + 0x2500`) and its type table
/// (`MakeFlagFunc_types`, `0x0044_5fc0`).
const FLAG_TEMPLATE: u32 = 0x004f_b540;
const FLAG_TEMPLATE_LEN: u32 = 0x6c;
const GP_FLAG_GUARD: u32 = 0x2500;
const FLAG_PARAM_TYPES: u32 = 0x0044_5fc0;
const FLAG_ATTACH_TYPE: u64 = 0xa;

/// The world-cache chain: `gp + 0x16c8` world cell, world's cache (`+0`), cache's section
/// table (`+8`), section's entry table (`+0x1c`), and the default-object holder at
/// `gp + 0xce8` whose `+0x290` is the current instance.
const GP_OBJECT_TABLE: u32 = 0x16c8;
const GP_DEFAULT_HOLDER: u32 = 0xce8;
const WORLD_CACHE: u32 = 0x00;
const CACHE_SECTIONS: u32 = 0x08;
const SECTION_ENTRIES: u32 = 0x1c;
const DEFAULT_OBJECT: u32 = 0x290;

/// The `D_1680` shared 8-byte id buffer (`gp + 0x25e0`), its init flag (`gp + 0x25e8`) and
/// the per-slot script type table (`gp + 0xb98`).
const GP_ANIMFRAME_IDS: u32 = 0x25e0;
const GP_ANIMFRAME_INIT: u32 = 0x25e8;
const GP_ANIMFRAME_TYPES: u32 = 0xb98;

/// The `IsEventType` defaults record (`gp + 0x2658`), its init flag (`gp + 0x2660`) and its
/// script type table (`gp + 0xbe8`).
const GP_ISEVENT_DEFAULTS: u32 = 0x2658;
const GP_ISEVENT_INIT: u32 = 0x2660;
const GP_ISEVENT_TYPES: u32 = 0xbe8;

/// `isGameMode` / `EventTypeMatches` map table (`0x0044_65f8`) and current event byte
/// (`0x0053_5c10`).
const EVENT_TYPE_MAP: u32 = 0x0044_65f8;
const CURRENT_EVENT: u32 = 0x0053_5c10;

/// Allocator tag words (`str_MakeParticleData`, `str_ParticleNode`, `str_Flag_b`).
const PARTICLE_DATA_NAME: u32 = 0x0048_9718;
const PARTICLE_NODE_NAME: u32 = 0x0048_9730;
const FLAG_NODE_NAME: u32 = 0x004a_3c08;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const FLAG_NODE_SIZE: u64 = 0x1c;
const PARTICLE_NODE_SIZE: u64 = 0x2c;

/// Vtable slot offsets: `isMoveNode` is slot 16 (`+0x80`), `getAnimFrame` is slot 30
/// (`+0xf0`); each entry is `{ i16 delta; i16; u32 fn }`.
const VT_IS_MOVE_NODE: u32 = 0x80;
const VT_GET_ANIM_FRAME: u32 = 0xf0;
const NODE_VTABLE: u32 = 0x0c;
const OBJ_ACTIVE_NODE: u32 = 0x0c;

/// The nil result type written into a `cLunoVar` (at `ret + 8`).
const LUNO_TYPE_INT: u32 = 1;
const LUNO_TYPE_FLOAT: u32 = 2;
const LUNO_TYPE_OFFSET: u32 = 8;
const NEG_ONE_FLOAT_BITS: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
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

/// Byte-for-byte guest copy (the old `MEM_copy` of a template or result record). Reads the
/// whole source before writing so overlapping buffers behave as the old load/store pair.
fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, len: u32) {
    let mut bytes = Vec::with_capacity(len as usize);
    for i in 0..len {
        bytes.push(c.bus.read8(src.wrapping_add(i)));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

/// Apply the `n` 16-byte script argument entries (`{ index, value, pad, type }`) to a Rust
/// record: an integer stored into a type-2 field is converted with `cvt.s.w`, everything else
/// stores the raw word (the same `setArgField` branch as the old body).
fn overlay_slice(c: &mut Cpu, record: &mut [u32], types: u32, n_full: u64, params: u32) {
    if (n_full as i64) <= 0 {
        return;
    }
    let mut left = n_full;
    let mut p = params;
    loop {
        let idx = c.lw(p) as u32;
        let arg_ty = c.lw(p.wrapping_add(0xc)) as u32;
        let type_addr = types.wrapping_add(idx.wrapping_shl(2));
        let field_ty = c.lw(type_addr) as u32;
        let value = if arg_ty == field_ty || field_ty != 2 {
            c.lw(p.wrapping_add(4)) as u32
        } else {
            let raw = c.lw(p.wrapping_add(4)) as u32;
            FpuF32::from_i32(raw as i32).0
        };
        if let Some(slot) = record.get_mut(idx as usize) {
            *slot = value;
        }
        left = sx((left as u32).wrapping_sub(1));
        p = sx(p.wrapping_add(0x10)) as u32;
        if left == 0 {
            break;
        }
    }
}

/// The same overlay writing straight into a guest record (a heap block or the accepted stack
/// scratch buffer).
fn overlay_guest(c: &mut Cpu, record_addr: u32, types: u32, n_full: u64, params: u32) {
    if (n_full as i64) <= 0 {
        return;
    }
    let mut left = n_full;
    let mut p = params;
    loop {
        let idx = c.lw(p) as u32;
        let arg_ty = c.lw(p.wrapping_add(0xc)) as u32;
        let field_addr = record_addr.wrapping_add(idx.wrapping_shl(2));
        let type_addr = types.wrapping_add(idx.wrapping_shl(2));
        let field_ty = c.lw(type_addr) as u32;
        let value = if arg_ty == field_ty || field_ty != 2 {
            c.lw(p.wrapping_add(4)) as u32
        } else {
            let raw = c.lw(p.wrapping_add(4)) as u32;
            FpuF32::from_i32(raw as i32).0
        };
        c.bus.write32(field_addr, value);
        left = sx((left as u32).wrapping_sub(1));
        p = sx(p.wrapping_add(0x10)) as u32;
        if left == 0 {
            break;
        }
    }
}

/// Resolve a `tResourceID` through the world cache (or `-1` to the current instance): returns
/// the whole sign-extended object pointer, or 0 when the section or entry is missing.
fn resolve_object(c: &mut Cpu, gp: u32, id: u32) -> u64 {
    if id == 0xffff_ffff {
        let holder = c.lw(gp.wrapping_add(GP_DEFAULT_HOLDER)) as u32;
        return c.lw(holder.wrapping_add(DEFAULT_OBJECT));
    }
    let world = c.lw(gp.wrapping_add(GP_OBJECT_TABLE)) as u32;
    let cache = c.lw(world.wrapping_add(WORLD_CACHE)) as u32;
    let sections = c.lw(cache.wrapping_add(CACHE_SECTIONS)) as u32;
    let section = c.lw(sections.wrapping_add((id & 0xff).wrapping_shl(2))) as u32;
    if section == 0 {
        return 0;
    }
    let entries = c.lw(section.wrapping_add(SECTION_ENTRIES)) as u32;
    let word = c.lw(entries.wrapping_add((id >> 8).wrapping_shl(2))) as u32;
    let index = word >> 8;
    if index == 0 {
        0
    } else {
        sx(index.wrapping_shl(2))
    }
}

/// The first-call `sHaloDefaults` initialisation (template `0x004FBD68`): the null byte at
/// `+0x24` is copied back unchanged by the old body and left untouched here.
fn init_halo_defaults(c: &mut Cpu, gp: u32) {
    let t = HALO_TEMPLATE;
    c.bus.write32(t, 0xffff_ffff);
    c.bus.write32(t.wrapping_add(4), 0);
    c.bus.write32(t.wrapping_add(8), 0xffff_ffff);
    for off in [0xc, 0x10, 0x14, 0x18] {
        c.bus.write32(t.wrapping_add(off), 0x3f80_0000);
    }
    c.bus.write32(t.wrapping_add(0x1c), 0x42c8_0000);
    c.bus.write32(t.wrapping_add(0x20), 0);
    c.bus.write32(gp.wrapping_add(GP_HALO_GUARD), 1);
}

/// The first-call `sParticleDefaults` initialisation (template `0x004FB640`); the trailing
/// null byte at `+0xdc` is read only by the old body and left untouched here.
fn init_particle_defaults(c: &mut Cpu, gp: u32) {
    let t = PARTICLE_TEMPLATE;
    c.bus.write32(t, 1);
    c.bus.write32(t.wrapping_add(4), 0);
    c.bus.write32(t.wrapping_add(8), 0xbf80_0000);
    c.bus.write32(t.wrapping_add(0xc), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x10), 0x4080_0000);
    for off in (0x14..=0x80).step_by(4) {
        c.bus.write32(t.wrapping_add(off), 0);
    }
    c.bus.write32(t.wrapping_add(0x84), 0x3f80_0000);
    for off in [0x88, 0x8c, 0x90] {
        c.bus.write32(t.wrapping_add(off), 0);
    }
    for off in [0x94, 0x98, 0x9c, 0xa0, 0xa4] {
        c.bus.write32(t.wrapping_add(off), 0x3f80_0000);
    }
    for off in [0xa8, 0xac, 0xb0] {
        c.bus.write32(t.wrapping_add(off), 0);
    }
    c.bus.write32(t.wrapping_add(0xb4), 0x3f80_0000);
    for off in [0xb8, 0xbc, 0xc0] {
        c.bus.write32(t.wrapping_add(off), 0);
    }
    c.bus.write32(t.wrapping_add(0xc4), 0x10);
    c.bus.write32(t.wrapping_add(0xc8), 0);
    c.bus.write32(t.wrapping_add(0xcc), 0);
    c.bus.write32(t.wrapping_add(0xd0), 1);
    c.bus.write32(t.wrapping_add(0xd4), 0x41a0_0000);
    c.bus.write32(t.wrapping_add(0xd8), 0xffff_ffff);
    c.bus.write32(gp.wrapping_add(GP_PARTICLE_GUARD), 1);
}

/// The first-call `sFlagDefaults` initialisation (template `0x004FB540`); the trailing null
/// byte at `+0x68` is written back unchanged by the old body and left untouched here.
fn init_flag_defaults(c: &mut Cpu, gp: u32) {
    let t = FLAG_TEMPLATE;
    c.bus.write32(t, 0xffff_ffff);
    c.bus.write32(t.wrapping_add(4), 1);
    c.bus.write32(t.wrapping_add(8), 0);
    c.bus.write32(t.wrapping_add(0xc), 0);
    c.bus.write32(t.wrapping_add(0x10), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x14), 0x41c8_0000);
    c.bus.write32(t.wrapping_add(0x18), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x1c), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x20), 0);
    c.bus.write32(t.wrapping_add(0x24), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x28), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x2c), 0);
    c.bus.write32(t.wrapping_add(0x30), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x34), 0x3f80_0000);
    c.bus.write32(t.wrapping_add(0x38), 0);
    c.bus.write32(t.wrapping_add(0x3c), 0x3f80_0000);
    for off in (0x40..=0x60).step_by(4) {
        c.bus.write32(t.wrapping_add(off), 0);
    }
    c.bus.write32(t.wrapping_add(0x64), 0);
    c.bus.write32(gp.wrapping_add(GP_FLAG_GUARD), 1);
}

// --- WScriptFn_AddHaloModifier (0x003057c0). --------------------------------------------------

/// `cLunoVar WScriptFn_AddHaloModifier(cLunoVar* out, int n, WsParam* params)` (0x3057c0):
/// build the 0x28-byte halo record from the static template (initialised once), overlay the
/// `n` script parameters, resolve the record's id to an object, and when the object's active
/// node answers its `isMoveNode` slot nonzero call `cMoveNode_addHalo(activeNode, record)`.
/// Copies the global nil result to `out` and returns the whole incoming `out`.
pub fn wscript_fn_add_halo_modifier(
    c: &mut Cpu,
    out_full: u64,
    n_full: u64,
    params_full: u64,
) -> R<u64> {
    let out = out_full as u32;
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x90, |c, base| {
        if c.lw(gp.wrapping_add(GP_HALO_GUARD)) == 0 {
            init_halo_defaults(c, gp);
        }
        let buf = base.wrapping_add(0x10);
        copy_bytes(c, buf, HALO_TEMPLATE, HALO_TEMPLATE_LEN);
        overlay_guest(c, buf, HALO_PARAM_TYPES, n_full, params_full as u32);
        let id = c.bus.read32(buf);
        let obj = resolve_object(c, gp, id);
        if obj != 0 {
            let obj_low = obj as u32;
            let active = c.lw(obj_low.wrapping_add(OBJ_ACTIVE_NODE)) as u32;
            if active != 0 {
                let vt = c.lw(active.wrapping_add(NODE_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(VT_IS_MOVE_NODE)) as u32;
                let func = c.lw(vt.wrapping_add(VT_IS_MOVE_NODE + 4)) as u32;
                let this = sx(active.wrapping_add(delta)) as u64;
                if call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])? != 0 {
                    call_full(c, ADD_HALO, [sx(active), sx(buf), 0, 0, 0, 0, 0, 0])?;
                }
            }
        }
        copy_bytes(c, out, RESULT_NIL, RESULT_LEN);
        Ok(out_full)
    })
}

// --- WorldObjFactory_ParticleNode (0x002fd420). -----------------------------------------------

/// `Result WorldObjFactory_ParticleNode(Result* out, int n, Param* params)` (0x2fd420;
/// the 12-byte result through the hidden pointer in `a0`): allocate the 0xe0-byte particle
/// record from the default template, overlay the `n` parameters, resolve its instance id,
/// delete it when the instance is missing or `checkActiveNode` rejects it (positive result),
/// clamp `LifeR` to `Life`, and otherwise allocate/construct the 0x2c-byte particle node on the
/// instance. Copies the global nil result to `out` and returns the whole incoming `out`.
pub fn world_obj_factory_particle_node(
    c: &mut Cpu,
    out_full: u64,
    n_full: u64,
    params_full: u64,
) -> R<u64> {
    let out = out_full as u32;
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_PARTICLE_GUARD)) == 0 {
        init_particle_defaults(c, gp);
    }
    let node_full = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            PARTICLE_TEMPLATE_LEN as u64,
            sx(PARTICLE_DATA_NAME),
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let node = node_full as u32;
    c.sw(node.wrapping_add(PARTICLE_NODE_OBJECT), 0xffff_ffff as u64);
    copy_bytes(c, node, PARTICLE_TEMPLATE, PARTICLE_TEMPLATE_LEN);
    overlay_guest(c, node, PARTICLE_PARAM_TYPES, n_full, params_full as u32);
    let id = c.bus.read32(node.wrapping_add(PARTICLE_NODE_OBJECT));
    let obj = resolve_object(c, gp, id);
    if obj == 0 {
        call_full(c, BUILTIN_DELETE, [node_full, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        let obj_low = obj as u32;
        let active = c.lw(obj_low.wrapping_add(OBJ_ACTIVE_NODE)) as u32;
        let mut create = true;
        if active != 0 {
            let check = call_full(
                c,
                CHECK_ACTIVE_NODE,
                [sx(active), PARTICLE_ATTACH_TYPE, node_full, 0, 0, 0, 0, 0],
            )?;
            if check != 0 {
                if (check as i64) > 0 {
                    call_full(c, BUILTIN_DELETE, [node_full, 0, 0, 0, 0, 0, 0, 0])?;
                }
                create = false;
            }
        }
        if create {
            let life = FpuF32(c.bus.read32(node.wrapping_add(PARTICLE_LIFE)));
            let life_r = FpuF32(c.bus.read32(node.wrapping_add(PARTICLE_LIFE_R)));
            if life.lt(life_r) {
                c.bus.write32(node.wrapping_add(PARTICLE_LIFE_R), life.0);
            }
            let particle_full = call_full(
                c,
                MEM_ALLOC_NAMED,
                [
                    PARTICLE_NODE_SIZE,
                    sx(PARTICLE_NODE_NAME),
                    ALLOC_FLAGS,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            call_full(
                c,
                PARTICLE_CTOR,
                [particle_full, 1, obj, node_full, 0, 0, 0, 0],
            )?;
        }
    }
    copy_bytes(c, out, RESULT_NIL, RESULT_LEN);
    Ok(out_full)
}

// --- WScriptFn_GetObjectSlot30 (0x00301680). -------------------------------------------------

/// `cLunoVar* WScriptFn_GetObjectSlot30(cLunoVar* ret, int n, Ent* entries)` (0x301680):
/// initialise the shared 8-byte id record once (`D_1680`), overlay the `n` arguments, resolve
/// the first id to an instance, and store as a float script value (type 2) either its active
/// node's `getAnimFrame` virtual result (slot 30) or `-1.0f` when the instance/component is
/// missing. Converts through `LunoVMRegister_AsFloat` and returns the whole incoming `ret`.
pub fn wscript_fn_get_object_slot30(
    c: &mut Cpu,
    ret_full: u64,
    n_full: u64,
    params_full: u64,
) -> R<u64> {
    let ret = ret_full as u32;
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_ANIMFRAME_INIT)) == 0 {
        c.bus
            .write32(gp.wrapping_add(GP_ANIMFRAME_IDS), 0xffff_ffff);
        c.bus.write32(gp.wrapping_add(GP_ANIMFRAME_INIT), 1);
    }
    let ids = gp.wrapping_add(GP_ANIMFRAME_IDS);
    let mut record = [c.bus.read32(ids), c.bus.read32(ids.wrapping_add(4))];
    overlay_slice(
        c,
        &mut record,
        gp.wrapping_add(GP_ANIMFRAME_TYPES),
        n_full,
        params_full as u32,
    );
    let obj = resolve_object(c, gp, record[0]);
    let value_bits;
    if obj == 0 {
        value_bits = NEG_ONE_FLOAT_BITS;
    } else {
        let obj_low = obj as u32;
        let active = c.lw(obj_low.wrapping_add(OBJ_ACTIVE_NODE)) as u32;
        if active == 0 {
            value_bits = NEG_ONE_FLOAT_BITS;
        } else {
            let vt = c.lw(active.wrapping_add(NODE_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(VT_GET_ANIM_FRAME)) as u32;
            let func = c.lw(vt.wrapping_add(VT_GET_ANIM_FRAME + 4)) as u32;
            let this = sx(active.wrapping_add(delta)) as u64;
            call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
            value_bits = c.f[0];
        }
    }
    c.bus
        .write32(ret.wrapping_add(LUNO_TYPE_OFFSET), LUNO_TYPE_FLOAT);
    let dst_full = call_full(c, LUNO_CAST_FLOAT, [ret_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.bus.write32(dst_full as u32, value_bits);
    Ok(ret_full)
}

// --- WScriptFn_CreateFlag (0x002fc9c8). -------------------------------------------------------

/// `luno_gLunoNil WScriptFn::CreateFlag(luno_gLunoNil* out, int n, Ent* entries)` (0x2fc9c8):
/// build the 0x6c-byte flag template record (initialised once), overlay the `n` script
/// parameters, resolve the record's id to an instance, and unless it already has an active
/// node accepted by `checkActiveNode(node, ATYPE_FLAG, record)` allocate the 0x1c-byte flag
/// node and construct it on the instance. Copies the global nil result to `out` and returns
/// the whole incoming `out`.
pub fn w_script_fn_create_flag(
    c: &mut Cpu,
    out_full: u64,
    n_full: u64,
    params_full: u64,
) -> R<u64> {
    let out = out_full as u32;
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0xe0, |c, base| {
        if c.lw(gp.wrapping_add(GP_FLAG_GUARD)) == 0 {
            init_flag_defaults(c, gp);
        }
        let buf = base.wrapping_add(0x10);
        copy_bytes(c, buf, FLAG_TEMPLATE, FLAG_TEMPLATE_LEN);
        overlay_guest(c, buf, FLAG_PARAM_TYPES, n_full, params_full as u32);
        let id = c.bus.read32(buf);
        let obj = resolve_object(c, gp, id);
        if obj != 0 {
            let obj_low = obj as u32;
            let active = c.lw(obj_low.wrapping_add(OBJ_ACTIVE_NODE)) as u32;
            let mut create = true;
            if active != 0 {
                let check = call_full(
                    c,
                    CHECK_ACTIVE_NODE,
                    [sx(active), FLAG_ATTACH_TYPE, sx(buf), 0, 0, 0, 0, 0],
                )?;
                if check != 0 {
                    create = false;
                }
            }
            if create {
                let flag_full = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [
                        FLAG_NODE_SIZE,
                        sx(FLAG_NODE_NAME),
                        ALLOC_FLAGS,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                call_full(c, FLAG_CTOR, [flag_full, 1, obj, sx(buf), 0, 0, 0, 0])?;
            }
        }
        copy_bytes(c, out, RESULT_NIL, RESULT_LEN);
        Ok(out_full)
    })
}

// --- WScriptFn_IsEventType (0x00302778). ------------------------------------------------------

/// `cLunoValue* WScriptFn_IsEventType(cLunoValue* ret, int n, Arg* entries)` (0x302778):
/// initialise the 8-byte defaults record once (`gp + 0x2658`, `{-1, ...}`), overlay the `n`
/// arguments, call `isGameMode/first-field predicate` (0x303df8) with the record's first word,
/// store the returned predicate as an integer script value (type 1) through
/// `luno_cLunoVar_castInt`, and return the whole incoming `ret`.
pub fn w_script_fn_is_event_type(
    c: &mut Cpu,
    ret_full: u64,
    n_full: u64,
    params_full: u64,
) -> R<u64> {
    let ret = ret_full as u32;
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_ISEVENT_INIT)) == 0 {
        c.bus
            .write32(gp.wrapping_add(GP_ISEVENT_DEFAULTS), 0xffff_ffff);
        c.bus.write32(gp.wrapping_add(GP_ISEVENT_INIT), 1);
    }
    let defaults = gp.wrapping_add(GP_ISEVENT_DEFAULTS);
    let mut record = [
        c.bus.read32(defaults),
        c.bus.read32(defaults.wrapping_add(4)),
    ];
    overlay_slice(
        c,
        &mut record,
        gp.wrapping_add(GP_ISEVENT_TYPES),
        n_full,
        params_full as u32,
    );
    let result = call_full(c, EVENT_TYPE_MATCHES, [sx(record[0]), 0, 0, 0, 0, 0, 0, 0])?;
    c.bus
        .write32(ret.wrapping_add(LUNO_TYPE_OFFSET), LUNO_TYPE_INT);
    let dst_full = call_full(c, LUNO_CAST_INT, [ret_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.bus.write32(dst_full as u32, result as u32);
    Ok(ret_full)
}

// --- WScriptFn_EventTypeMatches (0x00303df8). -------------------------------------------------

/// `bool WScriptFn_EventTypeMatches(unsigned i)` (0x303df8): for a 64-bit `i` below 8, fetch
/// the BE singleton and interface (results unused), then compare the sign-extended map word
/// `isGameMode_map[i]` (`0x0044_65f8`) with the sign-extended current event byte
/// (`*0x0053_5c10`); 0 for `i >= 8`. Returns the full 64-bit 0/1 predicate.
pub fn wscript_fn_event_type_matches(c: &mut Cpu, i_full: u64) -> R<u64> {
    if i_full >= 8 {
        return Ok(0);
    }
    call_full(c, BE_GET_BE, [0; 8])?;
    let be = c.g[V0][0];
    call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let index = (i_full as u32).wrapping_shl(2);
    let map_word = c.lw(EVENT_TYPE_MAP.wrapping_add(index)) as i64;
    let current = c.lb(CURRENT_EVENT) as i64;
    Ok(((map_word ^ current) == 0) as u64)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_wscript_fn_add_halo_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_halo_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_particle_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_particle_node(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_object_slot30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_object_slot30(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_w_script_fn_create_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_fn_create_flag(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_w_script_fn_is_event_type(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_fn_is_event_type(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_event_type_matches(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_event_type_matches(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_57c0,
        a_wscript_fn_add_halo_modifier,
        "WScriptFn_AddHaloModifier",
    ),
    (
        0x002f_d420,
        a_world_obj_factory_particle_node,
        "WorldObjFactory_ParticleNode",
    ),
    (
        0x0030_1680,
        a_wscript_fn_get_object_slot30,
        "WScriptFn_GetObjectSlot30",
    ),
    (
        0x002f_c9c8,
        a_w_script_fn_create_flag,
        "WScriptFn_CreateFlag",
    ),
    (
        0x0030_2778,
        a_w_script_fn_is_event_type,
        "WScriptFn_IsEventType",
    ),
    (
        0x0030_3df8,
        a_wscript_fn_event_type_matches,
        "WScriptFn_EventTypeMatches",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row
    /// `seg_1fbe38_3`).
    const GATE: u32 = DATA + 0x44a0;
    const MAGIC: u32 = 0x5e31_0008;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const PARAMS: u32 = FIX + 0x0000;
    const ATTACH_RESULT: u32 = FIX + 0x0040;
    const IFACE_RESULT: u32 = FIX + 0x0044;
    const IFACE_FRESULT: u32 = FIX + 0x0048;
    const BE_RESULT: u32 = FIX + 0x004c;
    const OUT: u32 = FIX + 0x0100;
    const RETURN_SLOT: u32 = FIX + 0x0200;
    const WORLD: u32 = FIX + 0x1000;
    const CACHE: u32 = FIX + 0x1100;
    const SECTIONS: u32 = FIX + 0x1200;
    const SECTION: u32 = FIX + 0x1400;
    const ENTRIES: u32 = FIX + 0x1500;
    const OBJ: u32 = FIX + 0x1600;
    const NODE: u32 = FIX + 0x1700;
    const VT: u32 = FIX + 0x1800;
    const DEFAULT_HOLDER: u32 = FIX + 0x1900;
    const ALLOC_E0: u32 = FIX + 0x10000;
    const ALLOC_2C: u32 = FIX + 0x11000;
    const ALLOC_1C: u32 = FIX + 0x12000;

    const MEM_COPY: u32 = 0x003e_6574;

    fn memcpy_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == MEM_COPY {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        arm();
        r
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, base: u32, len: u32) {
        for i in 0..len {
            let b = r.next_u32() as u8;
            c.bus.write8(base.wrapping_add(i), b);
        }
    }

    fn seed_result_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            let w = r.next_u32();
            c.bus.write32(RESULT_NIL + 4 * i, w);
        }
    }

    fn seed_chain(c: &mut Cpu, id: u32, kind: u32, obj: u32, low: u32) {
        c.bus.write32(GAME_GP + GP_OBJECT_TABLE, WORLD);
        c.bus.write32(WORLD + WORLD_CACHE, CACHE);
        c.bus.write32(CACHE + CACHE_SECTIONS, SECTIONS);
        let lo = (id & 0xff) * 4;
        let hi = ((id >> 8) & 0xff) * 4;
        match kind {
            0 => {
                c.bus.write32(SECTIONS + lo, 0);
            }
            1 => {
                c.bus.write32(SECTIONS + lo, SECTION);
                c.bus.write32(SECTION + SECTION_ENTRIES, ENTRIES);
                c.bus.write32(ENTRIES + hi, 0);
            }
            _ => {
                c.bus.write32(SECTIONS + lo, SECTION);
                c.bus.write32(SECTION + SECTION_ENTRIES, ENTRIES);
                let word = ((obj >> 2) << 8) | (low & 0xff);
                c.bus.write32(ENTRIES + hi, word);
            }
        }
    }

    fn seed_default_object(c: &mut Cpu, obj: u32) {
        c.bus.write32(GAME_GP + GP_DEFAULT_HOLDER, DEFAULT_HOLDER);
        c.bus.write32(DEFAULT_HOLDER + DEFAULT_OBJECT, obj);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let size = c.g[A0][0] as u32;
        let ptr = match size {
            0xe0 => ALLOC_E0,
            0x2c => ALLOC_2C,
            0x1c => ALLOC_1C,
            _ => ALLOC_E0,
        };
        c.g[V0][0] = sx(ptr);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_attach_modifier(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_attach_modifier),
                ssx3_ee::s10::f_002fae38__generated,
            );
        }
        let v = c.bus.read32(ATTACH_RESULT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_particle_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_particle_ctor),
                ssx3_ee::s11::f_003578a8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flag_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flag_ctor),
                ssx3_ee::s11::f_0034add8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_halo(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_halo),
                ssx3_ee::s11::f_00355eb0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_node_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_node_interface),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let v = c.bus.read32(IFACE_RESULT);
        let f = c.bus.read32(IFACE_FRESULT);
        c.g[V0][0] = sx(v);
        c.f[0] = f;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_be_get(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_be_get),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        let v = c.bus.read32(BE_RESULT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_be_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_be_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                prev_cell(fake_mem_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_002FAE38),
                fake_attach_modifier,
                prev_cell(fake_attach_modifier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003578A8),
                fake_particle_ctor,
                prev_cell(fake_particle_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034ADD8),
                fake_flag_ctor,
                prev_cell(fake_flag_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355EB0),
                fake_add_halo,
                prev_cell(fake_add_halo),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_node_interface,
                prev_cell(fake_node_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get,
                prev_cell(fake_be_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_interface,
                prev_cell(fake_be_interface),
            );
        });
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RETURN_SLOT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RETURN_SLOT, v);
            }
        };
    }

    // --- WScriptFn_AddHaloModifier. ------------------------------------------------------------
    // Branches reached: template init fresh vs already initialised; n <= 0 (-1, 0) vs positive
    // 1..4 with raw equal-type, raw mismatched type (field != 2) and type-2 int->float stores;
    // id -1 with a live vs null default object; id != -1 with a missing section, empty entry
    // and found object; object with no active node, active node with isMoveNode 0 vs nonzero
    // (adding the halo with signed vtable deltas); copy of the 12-byte nil result.
    pair!(
        old_add_halo,
        new_add_halo,
        ssx3_ee::s10::f_003057c0__generated,
        a_wscript_fn_add_halo_modifier
    );

    #[test]
    fn wscript_fn_add_halo_modifier_boundary() {
        fakes::boundary_mapped(
            old_add_halo,
            new_add_halo,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_57c0);
                let gp = GAME_GP;
                let init = seed % 2;
                c.bus.write32(gp + GP_HALO_GUARD, init);
                fill_random(c, &mut r, HALO_TEMPLATE, HALO_TEMPLATE_LEN);
                let types = [0u32, 2, 2, 0, 1, 2, 0, 2, 1, 0];
                for (i, t) in types.iter().enumerate() {
                    c.bus.write32(HALO_PARAM_TYPES + 4 * i as u32, *t);
                }
                let idmode = seed % 5;
                let n_sel = (seed / 5) % 6;
                let nodemode = (seed / 30) % 4;
                let n = [-1i64, 0, 1, 2, 3, 4][n_sel as usize];
                let id_val = if idmode < 2 { 0xffff_ffff } else { 0x0000_0101 };
                c.bus.write32(HALO_TEMPLATE, id_val);
                c.bus.write32(PARAMS, 0);
                c.bus.write32(PARAMS + 4, id_val);
                c.bus.write32(PARAMS + 8, r.next_u32());
                c.bus
                    .write32(PARAMS + 0xc, if seed % 3 == 0 { 0 } else { 3 });
                c.bus.write32(PARAMS + 0x10, 1);
                c.bus
                    .write32(PARAMS + 0x14, if seed % 2 == 0 { 0x4142_0000 } else { 7 });
                c.bus.write32(PARAMS + 0x18, r.next_u32());
                c.bus
                    .write32(PARAMS + 0x1c, if seed % 2 == 0 { 2 } else { 3 });
                c.bus.write32(PARAMS + 0x20, 3);
                c.bus.write32(PARAMS + 0x24, r.next_u32());
                c.bus.write32(PARAMS + 0x28, r.next_u32());
                c.bus
                    .write32(PARAMS + 0x2c, if seed % 4 == 0 { 3 } else { 0 });
                c.bus.write32(PARAMS + 0x30, 4);
                c.bus.write32(PARAMS + 0x34, r.next_u32());
                c.bus.write32(PARAMS + 0x38, r.next_u32());
                c.bus.write32(PARAMS + 0x3c, 3);
                let (kind, default_obj) = match idmode {
                    0 => (2, OBJ),
                    1 => (2, 0),
                    2 => (0, OBJ),
                    3 => (1, OBJ),
                    _ => (2, OBJ),
                };
                seed_chain(c, 0x0000_0101, kind, OBJ, r.next_u32());
                seed_default_object(c, default_obj);
                let delta = match (seed / 15) % 4 {
                    0 => 0i16,
                    1 => 4,
                    2 => -8,
                    _ => 0x7ffc,
                };
                c.bus
                    .write32(IFACE_RESULT, if nodemode == 1 { 0 } else { 1 });
                if nodemode == 0 {
                    c.bus.write32(OBJ + OBJ_ACTIVE_NODE, 0);
                } else {
                    c.bus.write32(OBJ + OBJ_ACTIVE_NODE, NODE);
                    c.bus.write32(NODE + NODE_VTABLE, VT);
                    c.bus.write16(VT + VT_IS_MOVE_NODE, delta as u16);
                    c.bus.write32(VT + VT_IS_MOVE_NODE + 4, 0x0014_06c0);
                }
                seed_result_nil(c, &mut r);
                for i in 0..3u32 {
                    let w = r.next_u32();
                    c.bus.write32(OUT + 4 * i, w);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
                c.g[A1][0] = sx(n as u32);
                c.g[A2][0] = PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WorldObjFactory_ParticleNode. ---------------------------------------------------------
    // Branches reached: template init fresh vs initialised; n <= 0 vs 1..3 with raw equal,
    // raw mismatched (field != 2) and float-conversion stores; id -1 live/null default object;
    // table missing section / empty entry / found object; missing object (delete); active node
    // with AttachModifier 0 (clamp+create), > 0 (delete, keep record), < 0 (keep record, no
    // delete); lifetime clamp store vs no store; both allocator calls and the particle ctor.
    pair!(
        old_particle_node,
        new_particle_node,
        ssx3_ee::s10::f_002fd420__generated,
        a_world_obj_factory_particle_node
    );

    #[test]
    fn world_obj_factory_particle_node_boundary() {
        fakes::boundary_mapped(
            old_particle_node,
            new_particle_node,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_d420);
                let gp = GAME_GP;
                let init = seed % 2;
                c.bus.write32(gp + GP_PARTICLE_GUARD, init);
                fill_random(c, &mut r, PARTICLE_TEMPLATE, PARTICLE_TEMPLATE_LEN);
                for i in 0..56u32 {
                    c.bus.write32(PARTICLE_PARAM_TYPES + 4 * i, i % 4);
                }
                c.bus.write32(PARTICLE_PARAM_TYPES + 4 * 54, 0);
                c.bus.write32(PARTICLE_PARAM_TYPES + 4 * 3, 2);
                c.bus.write32(PARTICLE_PARAM_TYPES + 4 * 6, 1);
                let ns = [-1i64, 0, 1, 2, 3];
                let n = ns[(seed % 5) as usize];
                let idmode = (seed / 5) % 5;
                let nodemode = (seed / 25) % 4;
                let clamp = (seed / 12) % 3;
                let id_val = if idmode < 2 { 0xffff_ffff } else { 0x0000_0101 };
                c.bus
                    .write32(PARTICLE_TEMPLATE + PARTICLE_NODE_OBJECT, id_val);
                let (life, life_r) = match clamp {
                    0 => (0x3f80_0000u32, 0x4000_0000u32),
                    1 => (0x4000_0000, 0x3f80_0000),
                    _ => (0x3f80_0000, 0x3f80_0000),
                };
                c.bus.write32(PARTICLE_TEMPLATE + PARTICLE_LIFE, life);
                c.bus.write32(PARTICLE_TEMPLATE + PARTICLE_LIFE_R, life_r);
                c.bus.write32(PARAMS, 54);
                c.bus.write32(PARAMS + 4, id_val);
                c.bus.write32(PARAMS + 8, r.next_u32());
                c.bus
                    .write32(PARAMS + 0xc, if seed % 3 == 0 { 0 } else { 3 });
                c.bus.write32(PARAMS + 0x10, 3);
                c.bus
                    .write32(PARAMS + 0x14, if seed % 2 == 0 { 0x4142_0000 } else { 7 });
                c.bus.write32(PARAMS + 0x18, r.next_u32());
                c.bus
                    .write32(PARAMS + 0x1c, if seed % 2 == 0 { 2 } else { 3 });
                c.bus.write32(PARAMS + 0x20, 6);
                c.bus.write32(PARAMS + 0x24, r.next_u32());
                c.bus.write32(PARAMS + 0x28, r.next_u32());
                c.bus.write32(PARAMS + 0x2c, 3);
                let (kind, default_obj) = match idmode {
                    0 => (2, OBJ),
                    1 => (2, 0),
                    2 => (0, OBJ),
                    3 => (1, OBJ),
                    _ => (2, OBJ),
                };
                seed_chain(c, 0x0000_0101, kind, OBJ, r.next_u32());
                seed_default_object(c, default_obj);
                if nodemode == 0 {
                    c.bus.write32(OBJ + OBJ_ACTIVE_NODE, 0);
                } else {
                    c.bus.write32(OBJ + OBJ_ACTIVE_NODE, NODE);
                }
                let attach = match nodemode {
                    0 | 1 => 0u32,
                    2 => 1,
                    _ => 0xffff_ffff,
                };
                c.bus.write32(ATTACH_RESULT, attach);
                seed_result_nil(c, &mut r);
                for i in 0..3u32 {
                    let w = r.next_u32();
                    c.bus.write32(OUT + 4 * i, w);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
                c.g[A1][0] = sx(n as u32);
                c.g[A2][0] = PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_GetObjectSlot30. ------------------------------------------------------------
    // Branches reached: defaults init fresh vs initialised; n <= 0 and 1..3 with raw equal,
    // raw mismatched (field != 2) and float-conversion stores; id -1 live/null default object;
    // table missing section / empty entry / found object; missing object -> -1.0f with no
    // slot call; active node present with signed vtable deltas -> slot-30 float result;
    // LunoVMRegister_AsFloat result store and ret pointer return.
    pair!(
        old_get_object_slot30,
        new_get_object_slot30,
        ssx3_ee::s10::f_00301680__generated,
        a_wscript_fn_get_object_slot30
    );

    #[test]
    fn wscript_fn_get_object_slot30_boundary() {
        fakes::boundary_mapped(
            old_get_object_slot30,
            new_get_object_slot30,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_1680);
                let gp = GAME_GP;
                let init = seed % 2;
                c.bus.write32(gp + GP_ANIMFRAME_TYPES, 0);
                c.bus.write32(gp + GP_ANIMFRAME_TYPES + 4, 2);
                let ns = [-1i64, 0, 1, 2, 3];
                let n = ns[(seed % 5) as usize];
                let idmode = (seed / 5) % 5;
                let activemode = (seed / 25) % 2;
                let (kind, default_obj) = match idmode {
                    0 => (2, OBJ),
                    1 => (2, 0),
                    2 => (0, OBJ),
                    3 => (1, OBJ),
                    _ => (2, OBJ),
                };
                let id_val = if idmode < 2 { 0xffff_ffff } else { 0x0000_0101 };
                c.bus.write32(gp + GP_ANIMFRAME_IDS + 4, r.next_u32());
                c.bus.write32(gp + GP_ANIMFRAME_IDS, id_val);
                c.bus.write32(gp + GP_ANIMFRAME_INIT, init);
                seed_chain(c, 0x0000_0101, kind, OBJ, r.next_u32());
                seed_default_object(c, default_obj);
                let delta = match (seed / 50) % 4 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    _ => 0x7ffc,
                };
                c.bus.write32(IFACE_RESULT, 0);
                c.bus.write32(IFACE_FRESULT, r.next_u32());
                c.bus.write32(
                    OBJ + OBJ_ACTIVE_NODE,
                    if activemode == 0 { 0 } else { NODE },
                );
                c.bus.write32(NODE + NODE_VTABLE, VT);
                c.bus.write16(VT + VT_GET_ANIM_FRAME, delta as u16);
                c.bus.write32(VT + VT_GET_ANIM_FRAME + 4, 0x0014_06c0);
                c.bus.write32(PARAMS, 0);
                c.bus.write32(PARAMS + 4, id_val);
                c.bus.write32(PARAMS + 8, r.next_u32());
                c.bus
                    .write32(PARAMS + 0xc, if seed % 3 == 0 { 0 } else { 3 });
                c.bus.write32(PARAMS + 0x10, 1);
                c.bus
                    .write32(PARAMS + 0x14, if seed % 2 == 0 { 0x4142_0000 } else { 7 });
                c.bus.write32(PARAMS + 0x18, r.next_u32());
                c.bus
                    .write32(PARAMS + 0x1c, if seed % 2 == 0 { 2 } else { 3 });
                c.bus.write32(PARAMS + 0x20, 0);
                c.bus.write32(PARAMS + 0x24, id_val);
                c.bus.write32(PARAMS + 0x28, r.next_u32());
                c.bus.write32(PARAMS + 0x2c, 3);
                for i in 0..3u32 {
                    let w = r.next_u32();
                    c.bus.write32(OUT + 4 * i, w);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
                c.g[A1][0] = sx(n as u32);
                c.g[A2][0] = PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_CreateFlag. -----------------------------------------------------------------
    // Branches reached: template init fresh vs initialised; n <= 0 and 1..3 with raw equal,
    // raw mismatched (field != 2) and float-conversion stores; id -1 live/null default object;
    // table missing section / empty entry / found object; missing object skips both calls;
    // active node with AttachModifier 0 (create) vs nonzero 1/-1 (skip); allocator + flag ctor
    // on the create path; nil result copy.
    pair!(
        old_create_flag,
        new_create_flag,
        ssx3_ee::s10::f_002fc9c8__generated,
        a_w_script_fn_create_flag
    );

    #[test]
    fn w_script_fn_create_flag_boundary() {
        fakes::boundary_mapped(
            old_create_flag,
            new_create_flag,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_c9c8);
                let gp = GAME_GP;
                let init = seed % 2;
                c.bus.write32(gp + GP_FLAG_GUARD, init);
                fill_random(c, &mut r, FLAG_TEMPLATE, FLAG_TEMPLATE_LEN);
                for i in 0..27u32 {
                    c.bus.write32(FLAG_PARAM_TYPES + 4 * i, i % 4);
                }
                c.bus.write32(FLAG_PARAM_TYPES, 0);
                c.bus.write32(FLAG_PARAM_TYPES + 4, 2);
                c.bus.write32(FLAG_PARAM_TYPES + 8, 1);
                let ns = [-1i64, 0, 1, 2, 3];
                let n = ns[(seed % 5) as usize];
                let idmode = (seed / 5) % 5;
                let nodemode = (seed / 25) % 4;
                let id_val = if idmode < 2 { 0xffff_ffff } else { 0x0000_0101 };
                c.bus.write32(FLAG_TEMPLATE, id_val);
                c.bus.write32(PARAMS, 0);
                c.bus.write32(PARAMS + 4, id_val);
                c.bus.write32(PARAMS + 8, r.next_u32());
                c.bus
                    .write32(PARAMS + 0xc, if seed % 3 == 0 { 0 } else { 3 });
                c.bus.write32(PARAMS + 0x10, 1);
                c.bus
                    .write32(PARAMS + 0x14, if seed % 2 == 0 { 0x4142_0000 } else { 7 });
                c.bus.write32(PARAMS + 0x18, r.next_u32());
                c.bus
                    .write32(PARAMS + 0x1c, if seed % 2 == 0 { 2 } else { 3 });
                c.bus.write32(PARAMS + 0x20, 2);
                c.bus.write32(PARAMS + 0x24, r.next_u32());
                c.bus.write32(PARAMS + 0x28, r.next_u32());
                c.bus.write32(PARAMS + 0x2c, 3);
                let (kind, default_obj) = match idmode {
                    0 => (2, OBJ),
                    1 => (2, 0),
                    2 => (0, OBJ),
                    3 => (1, OBJ),
                    _ => (2, OBJ),
                };
                seed_chain(c, 0x0000_0101, kind, OBJ, r.next_u32());
                seed_default_object(c, default_obj);
                if nodemode == 0 {
                    c.bus.write32(OBJ + OBJ_ACTIVE_NODE, 0);
                } else {
                    c.bus.write32(OBJ + OBJ_ACTIVE_NODE, NODE);
                }
                let attach = match nodemode {
                    0 | 1 => 0u32,
                    2 => 1,
                    _ => 0xffff_ffff,
                };
                c.bus.write32(ATTACH_RESULT, attach);
                seed_result_nil(c, &mut r);
                for i in 0..3u32 {
                    let w = r.next_u32();
                    c.bus.write32(OUT + 4 * i, w);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
                c.g[A1][0] = sx(n as u32);
                c.g[A2][0] = PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_IsEventType. ----------------------------------------------------------------
    // Branches reached: defaults init fresh vs initialised; n <= 0 and 1..3 with raw equal,
    // raw mismatched (field != 2) and float-conversion stores; first record word below 8 and
    // at/above 8 (including sign-bit/negative words); EventTypeMatches predicate both 0 and 1
    // through the seeded map/event-byte and faked BE calls; castInt store and ret return.
    pair!(
        old_is_event_type,
        new_is_event_type,
        ssx3_ee::s10::f_00302778__generated,
        a_w_script_fn_is_event_type
    );

    #[test]
    fn w_script_fn_is_event_type_boundary() {
        fakes::boundary_mapped(
            old_is_event_type,
            new_is_event_type,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_2778);
                let gp = GAME_GP;
                let init = seed % 2;
                c.bus.write32(gp + GP_ISEVENT_TYPES, 0);
                c.bus.write32(gp + GP_ISEVENT_TYPES + 4, 2);
                let ns = [-1i64, 0, 1, 2, 3];
                let n = ns[(seed % 5) as usize];
                let rec0_vals = [0u32, 1, 7, 8, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 3];
                let rec0 = rec0_vals[((seed / 5) % 8) as usize];
                c.bus.write32(gp + GP_ISEVENT_DEFAULTS + 4, r.next_u32());
                c.bus.write32(gp + GP_ISEVENT_DEFAULTS, rec0);
                c.bus.write32(gp + GP_ISEVENT_INIT, init);
                c.bus.write32(PARAMS, 0);
                c.bus.write32(PARAMS + 4, rec0);
                c.bus.write32(PARAMS + 8, r.next_u32());
                c.bus
                    .write32(PARAMS + 0xc, if seed % 3 == 0 { 0 } else { 3 });
                c.bus.write32(PARAMS + 0x10, 1);
                c.bus
                    .write32(PARAMS + 0x14, if seed % 2 == 0 { 0x4142_0000 } else { 7 });
                c.bus.write32(PARAMS + 0x18, r.next_u32());
                c.bus
                    .write32(PARAMS + 0x1c, if seed % 2 == 0 { 2 } else { 3 });
                c.bus.write32(PARAMS + 0x20, 0);
                c.bus.write32(PARAMS + 0x24, rec0);
                c.bus.write32(PARAMS + 0x28, r.next_u32());
                c.bus.write32(PARAMS + 0x2c, 3);
                let event_byte = [0u8, 1, 0x7f, 0x80, 0xff][(seed % 5) as usize];
                c.bus.write8(CURRENT_EVENT, event_byte);
                for i in 0..8u32 {
                    let w = match ((seed / 12) + i) % 4 {
                        0 => event_byte as i8 as i32 as u32,
                        1 => event_byte as u32,
                        2 => 0xffff_ffff,
                        _ => 0,
                    };
                    c.bus.write32(EVENT_TYPE_MAP + 4 * i, w);
                }
                c.bus.write32(BE_RESULT, r.next_u32());
                for i in 0..3u32 {
                    let w = r.next_u32();
                    c.bus.write32(OUT + 4 * i, w);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
                c.g[A1][0] = sx(n as u32);
                c.g[A2][0] = PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_EventTypeMatches. -----------------------------------------------------------
    // Branches reached: 64-bit i below 8 (0..7) taking both BE calls and the map/event compare
    // with equal and unequal sign-extended words (event bytes 0, 1, 0x7f, 0x80, 0xff);
    // 64-bit i at/above 8 (8, 9, u64::MAX, 0x1_0000_0000) returning 0 without calls.
    pair!(
        old_event_type_matches,
        new_event_type_matches,
        ssx3_ee::s10::f_00303df8__generated,
        a_wscript_fn_event_type_matches
    );

    #[test]
    fn wscript_fn_event_type_matches_boundary() {
        fakes::boundary_mapped(
            old_event_type_matches,
            new_event_type_matches,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_3df8);
                let values = [
                    0u64,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    0xffff_ffff_ffff_ffff,
                    0x1_0000_0000,
                ];
                let i_full = values[(seed % 12) as usize];
                let event_byte = [0u8, 1, 0x7f, 0x80, 0xff][((seed / 12) % 5) as usize];
                c.bus.write8(CURRENT_EVENT, event_byte);
                for k in 0..8u32 {
                    let w = match ((seed / 12) + k) % 4 {
                        0 => event_byte as i8 as i32 as u32,
                        1 => event_byte as u32,
                        2 => 0xffff_ffff,
                        _ => 0,
                    };
                    c.bus.write32(EVENT_TYPE_MAP + 4 * k, w);
                }
                c.bus.write32(BE_RESULT, r.next_u32());
                c.g[A0][0] = i_full;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            memcpy_map,
            &[],
        );
    }
}

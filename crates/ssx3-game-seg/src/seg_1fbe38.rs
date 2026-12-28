//! `seg_1fbe38` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-1`): the active-node check/attach factory, the dead/restore factory, and
//! the anim-teeter, debounce and mesh-anim script factories, in list order.
//!
//! The script manager is typed (`ssx3_game_base::wscript_state`: `Inst` and `CollideInfo` are
//! read through it). The world-cache tag tables, instance records, active nodes and their
//! v-tables, the `gp`-relative init flags and type tables, the static parameter templates, the
//! `.lit4` words the templates copy, `luno_gLunoNil` and the node/object fields stay in guest RAM
//! at their real addresses and layouts, reached through the named offsets below. Calls into code
//! that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes, and the node v-table queries use the slot's signed halfword `this` adjustment. Each
//! script factory copies its template into a stack scratch buffer of the old frame's size and
//! fills the parameter block in place; the buffer is handed to the attach check and constructor
//! calls.
//!
//! Floats: parameter int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`), matching the
//! old bits; the template `.lit4` reads stay guest-word reads. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers, stale argument registers for callees that
//! ignore them, FPU scratch leftovers, and event back-edge delivery timing (native code charges
//! no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none. No
//! function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_instance, node_type};
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::{read_wscript_man, the_wscript_man, wscript_inst};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const ATTACH_MODIFIER: u32 = 0x002f_ae38;
const ANIM_TEETER_CTOR: u32 = 0x0034_21a0;
const DEBOUNCE_CTOR: u32 = 0x0034_2c08;
const MESH_ANIM_CTOR: u32 = 0x0035_1b40;
const PARTICLE_CTOR: u32 = 0x0035_78a8;
const DEAD_FADE_CTOR: u32 = 0x0035_0750;
const DEAD_NODE_CTOR: u32 = 0x0035_06d8;
const RESTORE_NODE_CTOR: u32 = 0x0035_0f60;

// --- Guest data, templates and named offsets. --------------------------------------------------

const LUNO_NIL: u32 = 0x004c_9098;

#[cfg(test)]
const GP_MANAGER: u32 = 0xce8;

const ANIM_TEETER_TEMPLATE: u32 = 0x004f_b400;
const ANIM_TEETER_FLAG: u32 = 0x24d8;
const ANIM_TEETER_TYPES: u32 = 0x0044_5ed0;
const ANIM_TEETER_LIT_TORQUE: u32 = 0x339c;
const ANIM_TEETER_LIT_SPRING: u32 = 0x3398;
const ANIM_TEETER_NAME: u64 = 0x0048_9678;

const DEBOUNCE_TEMPLATE: u32 = 0x004f_b528;
const DEBOUNCE_FLAG: u32 = 0x24fc;
const DEBOUNCE_TYPES: u32 = 0x0044_5fb0;
const DEBOUNCE_FACTORY_NAME: u64 = 0x0048_96e8;

const MESH_ANIM_TEMPLATE: u32 = 0x004f_b5e8;
const MESH_ANIM_FLAG: u32 = 0x250c;
const MESH_ANIM_TYPES: u32 = 0x0044_6060;
const MESH_ANIM_LIT_DRAG: u32 = 0x338c;
const MESH_ANIM_FACTORY_NAME: u64 = 0x0048_9708;

const DEAD_NODE_NAME: u64 = 0x0048_96b8;
const RESTORE_NODE_NAME: u64 = 0x0048_96c8;

const PARTICLE_NAME: u64 = 0x0048_9618;
const MESH_ANIM_NAME: u64 = 0x0048_9628;
const DEBOUNCE_NAME: u64 = 0x0048_9638;
const DEAD_FADE_NAME: u64 = 0x0048_9648;

/// `cWScriptMan` fields the fixtures write (`Inst`, `CollideInfo`); the code reads them typed.
#[cfg(test)]
const MANAGER_INSTANCE: u32 = 0x290;
#[cfg(test)]
const MANAGER_COLLIDE: u32 = 0x294;

const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const INSTANCE_FLAGS: u32 = 0x08;

const NODE_VTABLE: u32 = 0x0c;
#[cfg(test)]
const NODE_TYPE: u32 = 0x10;
#[cfg(test)]
const NODE_INSTANCE: u32 = 0x18;
const NODE_VT_DELETE: u32 = 0x08;
const NODE_VT_IS_TYPE: u32 = 0x50;
const NODE_VT_REFRESH: u32 = 0x128;

const EVENT_KIND: u32 = 0x04;

const TYPE_DEAD: u64 = 6;
const TYPE_RESTORE: u64 = 0x13;

const TYPE_DEBOUNCE: u64 = 0;
const TYPE_MESH_ANIM: u64 = 0xb;
const TYPE_PARTICLE: u64 = 0xd;
const TYPE_DEAD_FADE: u64 = 0x16;

// --- Helpers. ----------------------------------------------------------------------------------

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

/// Call slot `slot` of the v-table at `node + NODE_VTABLE`, with `this = node + delta` and the
/// given argument lanes (`a1`..`a3`). The v-table pointer and slot are re-read on every call.
fn vcall(c: &mut Cpu, node: u32, slot: u32, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = rd32(c, vt.wrapping_add(slot.wrapping_add(4)));
    let this = sx(node.wrapping_add(delta));
    call_full(c, target, [this, a1, a2, a3, 0, 0, 0, 0])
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
fn lookup_instance(c: &mut Cpu, id: u32) -> u32 {
    if id == 0xffff_ffff {
        return wscript_inst(c);
    }
    find_instance(c, id)
}

/// `TheWScriptMan->CollideInfo` (`+0x294`) as a whole sign-extended argument lane.
fn manager_collide(c: &mut Cpu) -> u64 {
    let man = the_wscript_man(c);
    sx(read_wscript_man(c, man, |m| m.collide_info))
}

/// The factory parameter loop: each `(index, raw, kind)` record at `params` (16 bytes) stores
/// its value into `block[index]` in guest RAM, converting with `cvt.s.w` when the type table
/// expects a float and the record's kind differs.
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

/// Delete a node/object through its deleting destructor slot (`a1 = 3`).
fn delete_object(c: &mut Cpu, obj: u32) -> R<()> {
    vcall(c, obj, NODE_VT_DELETE, 3, 0, 0)?;
    Ok(())
}

// --- WorldObjFactory_AttachModifier (0x2fae38). ------------------------------------------------

/// `int checkActiveNode(Node* node, int type, void* buf)` (0x2fae38): busy nodes (types 9, 6,
/// 22) and nodes already of `type` are kept (the latter refreshed through v-table slot 0x128)
/// returning 1; types 13, 11, 0 and 22 replace the node with a fresh modifier on the node's
/// instance (whose `+0xc` active-node word is cleared) using the allocator and constructor,
/// returning -1; any other type deletes the node and returns 0.
pub fn world_obj_factory_attach_modifier(
    c: &mut Cpu,
    node_full: u64,
    type_full: u64,
    data_full: u64,
) -> R<u64> {
    let node = node_full as u32;
    for busy in [9u64, 6, 22] {
        if vcall(c, node, NODE_VT_IS_TYPE, busy, 0, 0)? != 0 {
            return Ok(1);
        }
    }
    if vcall(c, node, NODE_VT_IS_TYPE, type_full, 0, 0)? != 0 {
        vcall(c, node, NODE_VT_REFRESH, 0, 0, 0)?;
        return Ok(1);
    }
    let object_full = node_instance(c, node) as i32 as i64 as u64;
    let object = object_full as u32;
    let kind: Option<u8> = if type_full == TYPE_MESH_ANIM {
        Some(11)
    } else if (type_full as i64) < 12 {
        if type_full == TYPE_DEBOUNCE {
            Some(0)
        } else {
            None
        }
    } else if type_full == TYPE_PARTICLE {
        Some(13)
    } else if type_full == TYPE_DEAD_FADE {
        Some(22)
    } else {
        None
    };
    let Some(kind) = kind else {
        if node_full != 0 {
            delete_object(c, node)?;
        }
        return Ok(0);
    };
    let (size, name, ctor): (u64, u64, u32) = match kind {
        13 => (0x2c, PARTICLE_NAME, PARTICLE_CTOR),
        11 => (0x6c0, MESH_ANIM_NAME, MESH_ANIM_CTOR),
        0 => (0x34, DEBOUNCE_NAME, DEBOUNCE_CTOR),
        _ => (0x3c, DEAD_FADE_NAME, DEAD_FADE_CTOR),
    };
    c.sw(object.wrapping_add(INSTANCE_ACTIVE_NODE), 0);
    let mem_full = call_full(c, MEM_ALLOC_NAMED, [size, name, 0x2000_0000, 0, 0, 0, 0, 0])?;
    if kind == 11 {
        let collide = manager_collide(c);
        call_full(
            c,
            ctor,
            [
                mem_full,
                1,
                object_full,
                data_full,
                collide,
                node_full,
                0,
                0,
            ],
        )?;
    } else {
        call_full(
            c,
            ctor,
            [mem_full, 1, object_full, data_full, node_full, 0, 0, 0],
        )?;
    }
    Ok(u64::MAX)
}

// --- WorldObjFactory_DeadNode (0x2fc2c0). ------------------------------------------------------

/// `void WorldObjFactory_DeadNode(tInstanceRecord* self, tMakeDeadData* data)` (0x2fc2c0):
/// event kind 0 replaces the instance's active node with a `DeadNode`, kind 1 deletes the node
/// (unless already dead) and folds the instance flags (`(f & 0xffff0300) | >>16 | 2`), kind 3
/// replaces it with a `RestoreNode` (unless dead or restore); any other kind does nothing. The
/// last computed/callee `v0` is returned.
pub fn world_obj_factory_dead_node(c: &mut Cpu, node_full: u64, ev_full: u64) -> R<u64> {
    let node = node_full as u32;
    let ev = ev_full as u32;
    let kind = c.lw(ev.wrapping_add(EVENT_KIND)) as i64;
    match kind {
        1 => {
            let obj = c.lw(node.wrapping_add(INSTANCE_ACTIVE_NODE));
            if obj != 0 {
                let ty = node_type(c, obj as u32) as i64 as u64;
                if ty == TYPE_DEAD {
                    return Ok(TYPE_DEAD);
                }
                delete_object(c, obj as u32)?;
            }
            let raw = c.lw(node.wrapping_add(INSTANCE_FLAGS));
            let kept = raw & 0xffff_ffff_ffff_0300;
            let high = sx(((kept as u32) as i32 >> 16) as u32);
            let flags = kept | high | 2;
            c.sw(node.wrapping_add(INSTANCE_FLAGS), flags);
            Ok(flags)
        }
        0 => {
            let obj = c.lw(node.wrapping_add(INSTANCE_ACTIVE_NODE));
            if obj != 0 {
                let ty = node_type(c, obj as u32) as i64 as u64;
                if ty == TYPE_DEAD {
                    return Ok(TYPE_DEAD);
                }
                delete_object(c, obj as u32)?;
            }
            let mem = call_full(
                c,
                MEM_ALLOC_NAMED,
                [0x1c, DEAD_NODE_NAME, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            call_full(c, DEAD_NODE_CTOR, [mem, node_full, 0, 0, 0, 0, 0, 0])
        }
        3 => {
            let obj = c.lw(node.wrapping_add(INSTANCE_ACTIVE_NODE));
            if obj != 0 {
                let ty = node_type(c, obj as u32) as i64 as u64;
                if ty == TYPE_DEAD || ty == TYPE_RESTORE {
                    return Ok(TYPE_RESTORE);
                }
                delete_object(c, obj as u32)?;
            }
            let mem = call_full(
                c,
                MEM_ALLOC_NAMED,
                [0x1c, RESTORE_NODE_NAME, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            call_full(c, RESTORE_NODE_CTOR, [mem, node_full, 0, 0, 0, 0, 0, 0])
        }
        _ => Ok(if kind < 2 { 1 } else { 3 }),
    }
}

// --- WorldObjFactory_AnimTeeter (0x2fb498). ----------------------------------------------------

/// `Result* WorldObjFactory_AnimTeeter(Result* out, int n, Arg* params)` (0x2fb498): initialise
/// the 44-byte teeter template once (`gp+0x24d8`; the torque/damp and spring words come from
/// `gp-0x339c` / `gp-0x3398`, the trailing byte is preserved), copy it into the stack block,
/// fill from the script arguments (type table `0x445ed0`), resolve the instance, offer the
/// block to `checkActiveNode` (type 4) when the instance has an active node, else allocate
/// (0x80 bytes, constructor 0x3421a0), then copy `luno_gLunoNil` to `out` and return the whole
/// incoming `out`.
pub fn world_obj_factory_anim_teeter(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xa0, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(ANIM_TEETER_FLAG);
        if rd32(c, flag) == 0 {
            let torque = rd32(c, gp.wrapping_sub(ANIM_TEETER_LIT_TORQUE));
            let spring = rd32(c, gp.wrapping_sub(ANIM_TEETER_LIT_SPRING));
            let byte = c.lbu(ANIM_TEETER_TEMPLATE.wrapping_add(0x28));
            c.sw(ANIM_TEETER_TEMPLATE, 0xffff_ffff);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x04), torque as u64);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x08), 0);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x0c), 0x4270_0000);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x10), spring as u64);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x14), 0xc120_0000);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x18), torque as u64);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x1c), 0);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x20), 0xbf80_0000);
            c.sw(ANIM_TEETER_TEMPLATE.wrapping_add(0x24), 0xbf80_0000);
            c.sb(ANIM_TEETER_TEMPLATE.wrapping_add(0x28), byte);
            c.sw(flag, 1);
        }
        c.sw(buf, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(ANIM_TEETER_TEMPLATE), 0x2c, 0, 0, 0, 0, 0],
        )?;
        fill_args(c, ANIM_TEETER_TYPES, buf, 11, count, params, 0x002f_b570);
        let id = rd32(c, buf);
        let obj = lookup_instance(c, id);
        if obj != 0 {
            let active = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            let mut build = true;
            if active != 0
                && call_full(c, ATTACH_MODIFIER, [active, 4, sx(buf), 0, 0, 0, 0, 0])? != 0
            {
                build = false;
            }
            if build {
                let mem = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [0x80, ANIM_TEETER_NAME, 0x2000_0000, 0, 0, 0, 0, 0],
                )?;
                call_full(c, ANIM_TEETER_CTOR, [mem, 1, sx(obj), sx(buf), 0, 0, 0, 0])?;
            }
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_Debounce (0x2fc7d0). ------------------------------------------------------

/// `Result* WorldObjFactory_Debounce(Result* out, int n, Arg* params)` (0x2fc7d0): initialise
/// the 20-byte debounce template once (`gp+0x24fc`, trailing byte preserved), copy it into the
/// stack block, fill from the script arguments (type table `0x445fb0`), resolve the instance,
/// offer the block to `checkActiveNode` (type 0) when it has an active node, else allocate
/// (0x34 bytes, constructor 0x342c08 with `t0 = 0`), then copy `luno_gLunoNil` to `out` and
/// return the whole incoming `out`.
pub fn world_obj_factory_debounce(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(DEBOUNCE_FLAG);
        if rd32(c, flag) == 0 {
            let byte = c.lbu(DEBOUNCE_TEMPLATE.wrapping_add(0x10));
            c.sw(DEBOUNCE_TEMPLATE, 0xffff_ffff);
            c.sw(DEBOUNCE_TEMPLATE.wrapping_add(0x04), 0x3f80_0000);
            c.sw(DEBOUNCE_TEMPLATE.wrapping_add(0x08), 1);
            c.sw(DEBOUNCE_TEMPLATE.wrapping_add(0x0c), 0xffff_ffff);
            c.sb(DEBOUNCE_TEMPLATE.wrapping_add(0x10), byte);
            c.sw(flag, 1);
        }
        c.sw(buf, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(DEBOUNCE_TEMPLATE), 0x14, 0, 0, 0, 0, 0],
        )?;
        fill_args(c, DEBOUNCE_TYPES, buf, 5, count, params, 0x002f_c880);
        let id = rd32(c, buf);
        let obj = lookup_instance(c, id);
        if obj != 0 {
            let active = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            let mut build = true;
            if active != 0
                && call_full(c, ATTACH_MODIFIER, [active, 0, sx(buf), 0, 0, 0, 0, 0])? != 0
            {
                build = false;
            }
            if build {
                let mem = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [0x34, DEBOUNCE_FACTORY_NAME, 0x2000_0000, 0, 0, 0, 0, 0],
                )?;
                call_full(c, DEBOUNCE_CTOR, [mem, 1, sx(obj), sx(buf), 0, 0, 0, 0])?;
            }
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WorldObjFactory_MeshAnim (0x2fcff0). ------------------------------------------------------

/// `Result* WorldObjFactory_MeshAnim(Result* out, int n, Arg* params)` (0x2fcff0): initialise
/// the 64-byte mesh-animation template once (`gp+0x250c`; the drag word comes from
/// `gp-0x338c`, the trailing byte is preserved), copy it into the stack block, fill from the
/// script arguments (type table `0x446060`), resolve the instance, offer the block to
/// `checkActiveNode` (type 11) when it has an active node, else allocate (0x6c0 bytes,
/// constructor 0x351b40 with the manager's collide info and `t1 = 0`), then copy
/// `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn world_obj_factory_mesh_anim(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xb0, |c, frame| {
        let buf = frame.wrapping_add(0x10);
        let flag = gp.wrapping_add(MESH_ANIM_FLAG);
        if rd32(c, flag) == 0 {
            let drag = rd32(c, gp.wrapping_sub(MESH_ANIM_LIT_DRAG));
            let byte = c.lbu(MESH_ANIM_TEMPLATE.wrapping_add(0x3c));
            c.sw(MESH_ANIM_TEMPLATE, 0xffff_ffff);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x04), 0);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x08), drag as u64);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x0c), 0x3f80_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x10), 0x4000_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x14), 0x4416_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x18), 0x4416_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x1c), 0x4396_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x20), 0);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x24), 0);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x28), 0);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x2c), 0x43b4_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x30), 0xbf80_0000);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x34), 0xffff_ffff);
            c.sw(MESH_ANIM_TEMPLATE.wrapping_add(0x38), 0xffff_ffff);
            c.sb(MESH_ANIM_TEMPLATE.wrapping_add(0x3c), byte);
            c.sw(flag, 1);
        }
        c.sw(buf, 0xffff_ffff);
        c.sw(buf.wrapping_add(0x34), 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(MESH_ANIM_TEMPLATE), 0x40, 0, 0, 0, 0, 0],
        )?;
        fill_args(c, MESH_ANIM_TYPES, buf, 16, count, params, 0x002f_d100);
        let id = rd32(c, buf);
        let obj = lookup_instance(c, id);
        if obj != 0 {
            let active = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            let build = if active == 0 {
                true
            } else {
                call_full(c, ATTACH_MODIFIER, [active, 0xb, sx(buf), 0, 0, 0, 0, 0])? == 0
            };
            if build {
                let mem = call_full(
                    c,
                    MEM_ALLOC_NAMED,
                    [0x6c0, MESH_ANIM_FACTORY_NAME, 0x2000_0000, 0, 0, 0, 0, 0],
                )?;
                let collide = manager_collide(c);
                call_full(
                    c,
                    MESH_ANIM_CTOR,
                    [mem, 1, sx(obj), sx(buf), collide, 0, 0, 0],
                )?;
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

fn a_world_obj_factory_attach_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_attach_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_dead_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_dead_node(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_anim_teeter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_anim_teeter(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_debounce(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_debounce(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_obj_factory_mesh_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_mesh_anim(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_ae38,
        a_world_obj_factory_attach_modifier,
        "WorldObjFactory_AttachModifier",
    ),
    (
        0x002f_c2c0,
        a_world_obj_factory_dead_node,
        "WorldObjFactory_DeadNode",
    ),
    (
        0x002f_b498,
        a_world_obj_factory_anim_teeter,
        "WorldObjFactory_AnimTeeter",
    ),
    (
        0x002f_c7d0,
        a_world_obj_factory_debounce,
        "WorldObjFactory_Debounce",
    ),
    (
        0x002f_cff0,
        a_world_obj_factory_mesh_anim,
        "WorldObjFactory_MeshAnim",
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
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    const GP_TAG_ROOT: u32 = 0x16c8;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38`).
    const GATE: u32 = DATA + 0x4480;
    const MAGIC: u32 = 0x5e31_0006;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const CTRL: u32 = FX + 0x100;
    const CTRL_ALLOC_RET: u32 = CTRL;
    const CTRL_ATTACH_RET: u32 = CTRL + 8;
    const OUT: u32 = FX + 0x200;
    const PARAMS: u32 = FX + 0x1000;
    const JOURNAL_ATTACH: u32 = FX + 0x2000;
    const JOURNAL_CTOR: u32 = FX + 0x2200;
    const JOURNAL_DELETE: u32 = FX + 0x2500;
    const JOURNAL_MEM: u32 = FX + 0x2600;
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
    const OBJ_VT: u32 = FX + 0x5600;
    const EVENT: u32 = FX + 0x5800;
    const DATA_BUF: u32 = FX + 0x6000;
    const ALLOC_MEM: u32 = FX + 0x3_0000;

    const IS_TYPE_TARGET: u32 = 0x0036_07a0;
    const REFRESH_TARGET: u32 = 0x0036_09d8;
    const DELETE_TARGET: u32 = 0x0035_4808;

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
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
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

    fn journal_buffer(c: &mut Cpu, src: u32, dst: u32, words: u32) {
        for i in 0..words {
            let w = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(dst.wrapping_add(4 * i), w);
        }
    }

    fn journal_args(c: &mut Cpu, journal: u32, regs: &[usize]) {
        for (i, &r) in regs.iter().enumerate() {
            c.bus.write64(journal + 0x40 + 8 * i as u32, c.g[r][0]);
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
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        let words = (len / 4).min(16);
        journal_buffer(c, dst, JOURNAL_MEM, words);
        c.bus.write64(JOURNAL_MEM + 0x40, c.g[A0][0]);
        c.bus.write64(JOURNAL_MEM + 0x48, c.g[A1][0]);
        c.bus.write64(JOURNAL_MEM + 0x50, c.g[A2][0]);
        c.g[V0][0] = sx(dst);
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
        let ret = c.bus.read64(CTRL_ALLOC_RET);
        c.bus.write64(JOURNAL_CTOR + 0x80, ret);
        c.g[V0][0] = ret;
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
            4 => 11,
            0 => 5,
            0xb => 16,
            _ => 0,
        };
        journal_buffer(c, buf, JOURNAL_ATTACH, words);
        journal_args(c, JOURNAL_ATTACH, &[A0, A1, A2]);
        c.g[V0][0] = c.bus.read64(CTRL_ATTACH_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_anim_teeter_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_anim_teeter_ctor),
                ssx3_ee::s11::f_003421a0__generated,
            );
        }
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, 11);
        journal_args(c, JOURNAL_CTOR, &[A0, A1, A2, A3]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_debounce_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_debounce_ctor),
                ssx3_ee::s11::f_00342c08__generated,
            );
        }
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, 5);
        journal_args(c, JOURNAL_CTOR, &[A0, A1, A2, A3, T0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mesh_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mesh_ctor),
                ssx3_ee::s11::f_00351b40__generated,
            );
        }
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, 16);
        journal_args(c, JOURNAL_CTOR, &[A0, A1, A2, A3, T0, T1]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_particle_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_particle_ctor),
                ssx3_ee::s11::f_003578a8__generated,
            );
        }
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, 11);
        journal_args(c, JOURNAL_CTOR, &[A0, A1, A2, A3, T0]);
        c.g[V0][0] = 0;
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
        journal_buffer(c, c.g[A3][0] as u32, JOURNAL_CTOR, 16);
        journal_args(c, JOURNAL_CTOR, &[A0, A1, A2, A3, T0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_dead_node_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_dead_node_ctor),
                ssx3_ee::s11::f_003506d8__generated,
            );
        }
        c.bus.write64(JOURNAL_CTOR, c.g[A0][0]);
        c.bus.write64(JOURNAL_CTOR + 8, c.g[A1][0]);
        c.g[V0][0] = 0x1357_9bdf;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_restore_node_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_restore_node_ctor),
                ssx3_ee::s11::f_00350f60__generated,
            );
        }
        c.bus.write64(JOURNAL_CTOR, c.g[A0][0]);
        c.bus.write64(JOURNAL_CTOR + 8, c.g[A1][0]);
        c.g[V0][0] = 0x2468_ace0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s11::f_00354808__generated,
            );
        }
        c.bus.write64(JOURNAL_DELETE, c.g[A0][0]);
        c.bus.write64(JOURNAL_DELETE + 8, c.g[A1][0]);
        c.g[V0][0] = 0;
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
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003421A0),
                fake_anim_teeter_ctor,
                prev_cell(fake_anim_teeter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00342C08),
                fake_debounce_ctor,
                prev_cell(fake_debounce_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351B40),
                fake_mesh_ctor,
                prev_cell(fake_mesh_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003578A8),
                fake_particle_ctor,
                prev_cell(fake_particle_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00350750),
                fake_deadfade_ctor,
                prev_cell(fake_deadfade_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003506D8),
                fake_dead_node_ctor,
                prev_cell(fake_dead_node_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00350F60),
                fake_restore_node_ctor,
                prev_cell(fake_restore_node_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00354808),
                fake_delete,
                prev_cell(fake_delete),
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
        fill(c, r, PARAMS, 0x80 / 4);
        fill(c, r, JOURNAL_ATTACH, 0x80 / 4);
        fill(c, r, JOURNAL_CTOR, 0x100 / 4);
        fill(c, r, JOURNAL_DELETE, 0x20 / 4);
        fill(c, r, JOURNAL_MEM, 0x80 / 4);
        fill(c, r, LUNO_NIL, 3);
        fill(c, r, OBJECT, 0x100 / 4);
        fill(c, r, ACTIVE, 0x100 / 4);
        fill(c, r, NODE, 0x100 / 4);
        fill(c, r, NODE_VT, 0x200 / 4);
        fill(c, r, OBJ_VT, 0x200 / 4);
        fill(c, r, EVENT, 0x20 / 4);
        fill(c, r, DATA_BUF, 0x100 / 4);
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
        put32(c, MANAGER.wrapping_add(MANAGER_COLLIDE), r.next_u32());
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

    fn seed_attach_control(c: &mut Cpu, seed: u32) {
        let ret = match seed % 3 {
            0 => 0,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        c.bus.write64(CTRL_ATTACH_RET, ret);
    }

    fn seed_params(c: &mut Cpu, r: &mut Rng, seed: u32, words: u32, id: u32, count: u64) {
        let iters = loop_iters(count).min(8);
        for j in 0..iters {
            let rec = PARAMS + 16 * j;
            if j == 0 {
                put32(c, rec, 0);
                put32(c, rec.wrapping_add(4), id);
                put32(c, rec.wrapping_add(0x0c), kind_at(0));
                continue;
            }
            let mode = ((seed as usize) + 3 * j as usize) % 3;
            let mut index = 1 + (((seed as usize / 3 + j as usize) % (words as usize - 1)) as u32);
            let mut expected = kind_at(index);
            if mode == 1 && expected == 2 {
                index = (1..words).find(|&i| kind_at(i) != 2).unwrap_or(1);
                expected = kind_at(index);
            } else if mode == 2 && expected != 2 {
                index = (1..words).find(|&i| kind_at(i) == 2).unwrap_or(1);
                expected = kind_at(index);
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

    // --- WorldObjFactory_AttachModifier. -------------------------------------------------------
    // Branches: busy kinds 9/6/22 (first, second and third IsType), same-type refresh (fourth
    // IsType + refresh slot), recognized types 13/11/0/22 (object active word cleared, alloc and
    // constructor with extra collide/node lanes), unknown types below and above 12, negative
    // sign-extended types, high-word types whose low word looks recognized, signed v-table deltas
    // for IsType/refresh/delete, and high lanes on node/type/data/allocator results.

    pair!(
        old_attach_modifier,
        new_attach_modifier,
        ssx3_ee::s10::f_002fae38__generated,
        a_world_obj_factory_attach_modifier
    );

    #[test]
    fn world_obj_factory_attach_modifier_boundary() {
        fakes::boundary(old_attach_modifier, new_attach_modifier, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_ae38);
            seed_common(c, &mut r);
            put32(c, NODE.wrapping_add(NODE_VTABLE), NODE_VT);
            put32(c, NODE.wrapping_add(NODE_INSTANCE), OBJECT);
            put32(c, OBJECT.wrapping_add(INSTANCE_ACTIVE_NODE), 0x1111_1111);
            let is_delta = match (seed / 7) % 3 {
                0 => 0x40i16,
                1 => -0x20i16,
                _ => 0i16,
            };
            put16(c, NODE_VT.wrapping_add(NODE_VT_IS_TYPE), is_delta as u16);
            put32(c, NODE_VT.wrapping_add(NODE_VT_IS_TYPE + 4), IS_TYPE_TARGET);
            let refresh_delta = (((seed / 11) % 5) as i16 - 2) * 8;
            put16(
                c,
                NODE_VT.wrapping_add(NODE_VT_REFRESH),
                refresh_delta as u16,
            );
            put32(c, NODE_VT.wrapping_add(NODE_VT_REFRESH + 4), REFRESH_TARGET);
            let delete_delta = (((seed / 13) % 5) as i16 - 2) * 4;
            put16(c, NODE_VT.wrapping_add(NODE_VT_DELETE), delete_delta as u16);
            put32(c, NODE_VT.wrapping_add(NODE_VT_DELETE + 4), DELETE_TARGET);
            let (current, ty) = match seed % 8 {
                0 => (9u16, 1u64),
                1 => (6, 1),
                2 => (22, 1),
                3 => (5, 5),
                4 => (1, [13u64, 11, 0, 22][((seed / 8) % 4) as usize]),
                5 => (1, [2u64, 5, 12, 14, 30, 31][((seed / 8) % 6) as usize]),
                6 => (
                    1,
                    match (seed / 8) % 3 {
                        0 => 0xffff_ffff_ffff_ffff,
                        1 => 0xffff_ffff_ffff_fffe,
                        _ => 0xffff_ffff_ffff_fff0,
                    },
                ),
                _ => (
                    1,
                    (1u64 << 32) | [0u64, 11, 13, 22][((seed / 8) % 4) as usize],
                ),
            };
            let kind_at_node = NODE.wrapping_add(is_delta as u32).wrapping_add(NODE_TYPE);
            put16(c, kind_at_node, current);
            put16(c, NODE.wrapping_add(NODE_TYPE), current);
            let node_full = high_bits(&mut r, seed) | NODE as u64;
            let data_full = high_bits(&mut r, seed / 2) | DATA_BUF as u64;
            let alloc_full = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CTRL_ALLOC_RET, alloc_full);
            c.g[A0][0] = node_full;
            c.g[A1][0] = ty;
            c.g[A2][0] = data_full;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }

    // --- WorldObjFactory_DeadNode. -------------------------------------------------------------
    // Branches: kinds 0/1/3 and others (2, -1, 4, 0x80), no active node vs active object, object
    // types 6/0x13/other (delete through the signed v-table slot), random flag folds including
    // the high bit, allocation and constructor return lanes.

    pair!(
        old_dead_node,
        new_dead_node,
        ssx3_ee::s10::f_002fc2c0__generated,
        a_world_obj_factory_dead_node
    );

    #[test]
    fn world_obj_factory_dead_node_boundary() {
        fakes::boundary(old_dead_node, new_dead_node, 208, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_c2c0);
            seed_common(c, &mut r);
            let kind: u32 = match seed % 7 {
                0 | 1 => 0,
                2 | 3 => 1,
                4 | 5 => 3,
                _ => [2u32, 0xffff_ffff, 4, 0x80][((seed / 7) % 4) as usize],
            };
            put32(c, EVENT.wrapping_add(EVENT_KIND), kind);
            let obj = if (seed / 7) % 4 == 0 { 0 } else { OBJECT };
            put32(c, NODE.wrapping_add(INSTANCE_ACTIVE_NODE), obj);
            put32(c, NODE.wrapping_add(INSTANCE_FLAGS), r.next_u32());
            let delete_delta = (((seed / 5) % 5) as i16 - 2) * 4;
            put32(c, OBJECT.wrapping_add(NODE_VTABLE), OBJ_VT);
            put16(c, OBJ_VT.wrapping_add(NODE_VT_DELETE), delete_delta as u16);
            put32(c, OBJ_VT.wrapping_add(NODE_VT_DELETE + 4), DELETE_TARGET);
            let ty: u16 = match (seed / 3) % 4 {
                0 => 6,
                1 => 0x13,
                _ => (r.next_u32() & 0x1f) as u16,
            };
            put16(c, OBJECT.wrapping_add(NODE_TYPE), ty);
            let node_full = high_bits(&mut r, seed) | NODE as u64;
            let ev_full = high_bits(&mut r, seed / 2) | EVENT as u64;
            let alloc_full = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CTRL_ALLOC_RET, alloc_full);
            c.g[A0][0] = node_full;
            c.g[A1][0] = ev_full;
        });
    }

    // --- WorldObjFactory_AnimTeeter. -----------------------------------------------------------
    // Branches: template init vs already initialised (guest torque/spring lits, trailing byte
    // preserved), count 0/negative/positive/high-word, fill int/float conversion, lookup
    // categories (current instance present/absent, missing section, zero tag, OBJECT), object
    // missing, active node absent, checkActiveNode return 0/nonzero/high-word-only, allocation
    // and constructor with the filled block journaled, unaligned-ish out, nil copy and whole
    // 64-bit out return.

    pair!(
        old_anim_teeter,
        new_anim_teeter,
        ssx3_ee::s10::f_002fb498__generated,
        a_world_obj_factory_anim_teeter
    );

    #[test]
    fn world_obj_factory_anim_teeter_boundary() {
        fakes::boundary(old_anim_teeter, new_anim_teeter, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_b498);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(
                c,
                GAME_GP.wrapping_add(ANIM_TEETER_FLAG),
                if initialized { 1 } else { 0 },
            );
            fill(c, &mut r, ANIM_TEETER_TEMPLATE, 0x2c / 4);
            if initialized {
                put32(c, ANIM_TEETER_TEMPLATE, id);
            }
            put32(
                c,
                GAME_GP.wrapping_sub(ANIM_TEETER_LIT_TORQUE),
                r.next_u32(),
            );
            put32(
                c,
                GAME_GP.wrapping_sub(ANIM_TEETER_LIT_SPRING),
                r.next_u32(),
            );
            seed_table(c, ANIM_TEETER_TYPES, 11);
            seed_object_state(c, seed);
            seed_attach_control(c, seed);
            let alloc_full = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CTRL_ALLOC_RET, alloc_full);
            seed_params(c, &mut r, seed, 11, id, count);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }

    // --- WorldObjFactory_Debounce. -------------------------------------------------------------
    // Branches: template init vs already initialised (trailing byte preserved), count
    // 0/negative/positive/high-word, fill int/float conversion, lookup categories, object
    // missing, active node absent, checkActiveNode return 0/nonzero/high-word-only, allocation
    // and constructor with block and t0 journaled, unaligned-ish out, nil copy and whole 64-bit
    // out return.

    pair!(
        old_debounce,
        new_debounce,
        ssx3_ee::s10::f_002fc7d0__generated,
        a_world_obj_factory_debounce
    );

    #[test]
    fn world_obj_factory_debounce_boundary() {
        fakes::boundary(old_debounce, new_debounce, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_c7d0);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(
                c,
                GAME_GP.wrapping_add(DEBOUNCE_FLAG),
                if initialized { 1 } else { 0 },
            );
            fill(c, &mut r, DEBOUNCE_TEMPLATE, 0x14 / 4);
            if initialized {
                put32(c, DEBOUNCE_TEMPLATE, id);
            }
            seed_table(c, DEBOUNCE_TYPES, 5);
            seed_object_state(c, seed);
            seed_attach_control(c, seed);
            let alloc_full = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CTRL_ALLOC_RET, alloc_full);
            seed_params(c, &mut r, seed, 5, id, count);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }

    // --- WorldObjFactory_MeshAnim. -------------------------------------------------------------
    // Branches: template init vs already initialised (guest drag word, trailing byte preserved),
    // count 0/negative/positive/high-word, fill int/float conversion, lookup categories, object
    // missing, active node absent, checkActiveNode return 0/nonzero/high-word-only, allocation
    // and constructor with block, collide info and t1 journaled, unaligned-ish out, nil copy and
    // whole 64-bit out return.

    pair!(
        old_mesh_anim,
        new_mesh_anim,
        ssx3_ee::s10::f_002fcff0__generated,
        a_world_obj_factory_mesh_anim
    );

    #[test]
    fn world_obj_factory_mesh_anim_boundary() {
        fakes::boundary(old_mesh_anim, new_mesh_anim, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_cff0);
            seed_common(c, &mut r);
            let cat = (seed / 16) % 5;
            let id = seed_lookup(c, &mut r, cat);
            let count = count_table()[((seed / 2) % 8) as usize];
            let initialized = seed % 2 == 1;
            put32(
                c,
                GAME_GP.wrapping_add(MESH_ANIM_FLAG),
                if initialized { 1 } else { 0 },
            );
            fill(c, &mut r, MESH_ANIM_TEMPLATE, 0x40 / 4);
            if initialized {
                put32(c, MESH_ANIM_TEMPLATE, id);
            }
            put32(c, GAME_GP.wrapping_sub(MESH_ANIM_LIT_DRAG), r.next_u32());
            seed_table(c, MESH_ANIM_TYPES, 16);
            seed_object_state(c, seed);
            seed_attach_control(c, seed);
            let alloc_full = high_bits(&mut r, seed / 3) | ALLOC_MEM as u64;
            c.bus.write64(CTRL_ALLOC_RET, alloc_full);
            seed_params(c, &mut r, seed, 16, id, count);
            let out = OUT + 4 * (((seed / 5) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = params_high(seed) | PARAMS as u64;
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
        });
    }
}

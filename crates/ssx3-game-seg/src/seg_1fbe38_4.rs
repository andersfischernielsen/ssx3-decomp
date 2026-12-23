//! `seg_1fbe38_4` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-4`): the world-script magnet/multi-particle modifiers, the reverse
//! parent-modifier builder, object-loop audio detach, random-range call and rider command event,
//! in list order.
//!
//! The script manager, world-cache tag tables, app/game/AI/rider chain, instance records, active
//! nodes and their v-tables, the `gp`-relative init flags and type tables, the static default
//! records, `luno_gLunoNil` and the fixture-owned objects stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full`/`gcall` calls by address with whole 64-bit argument lanes (the
//! virtual methods, the move-node adds, the particle manager, the audio interface, the random
//! helper, the Luno register accessor and `cRider_flagEventWorld`), so the call logs match the
//! generated bodies'. `MEM_copy` is still called with the old frame's `frame+0x10` scratch
//! destination for the call log, but the typed body builds the parameter record from the template
//! source and the argument records directly and never reads callee-written stack scratch back. The
//! old one-time default writes and the 12-byte `luno_gLunoNil` result copy stay in guest memory.
//! An argument index outside the record halts with a diagnostic instead of writing past the old
//! stack buffer (unreached by the fixtures and real script data).
//!
//! Floats: the argument loop's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`),
//! matching the old bits; the float arguments to `Rand_FloatRange` and the magnet add are the raw
//! record words (loaded into `f12`/`f13` as the old `lwc1` did), and the random float returned in
//! `f0` is stored to the pointer returned by `LunoVMRegister_AsFloat` (`swc1`). Not reproduced on
//! purpose: cycle charges, guest stack frames and saved registers, stale argument registers for
//! callees that ignore them, FPU/VU leftovers (no caller reads them), and event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const MOVE_NODE_ADD_MAGNET: u32 = 0x0035_59f8;
const MULTI_PARTICLE_ADD_INST: u32 = 0x0035_7ae8;
const MULTI_PARTICLE_REM_INST: u32 = 0x0035_7b10;
const MOVE_NODE_ADD_PARENT: u32 = 0x0035_5978;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_STOP_OBJECT_LOOP: u32 = 0x0029_7eb8;
const RAND_FLOAT_RANGE: u32 = 0x0031_7830;
const LUNO_REGISTER_AS_FLOAT: u32 = 0x0022_6618;
const RIDER_FLAG_EVENT_WORLD: u32 = 0x0010_f1c0;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp`-relative globals: script manager, world cache, app pointer (`gp - 0x848`), the
/// multi-particle manager pointer and the random parameter kinds.
const GP_MANAGER: u32 = 0x0ce8;
const GP_WORLD_CACHE: u32 = 0x16c8;
const GP_APP: u32 = 0x0848;
const GP_MULTI_PARTICLE_MGR: u32 = 0x0f38;
const GP_RAND_KINDS: u32 = 0x0c30;

/// `cWScriptMan` fields: `Being` (+0) and the current instance (+0x290).
const MANAGER_BEING: u32 = 0x00;
const MANAGER_INSTANCE: u32 = 0x290;

/// World-cache decode: root -> section table at `+8`; section -> tag table at `+0x1c`.
const CACHE_SECTIONS: u32 = 0x08;
const SECTION_TAG_ENTRIES: u32 = 0x1c;

/// Instance / active-node / vtable fields.
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const INSTANCE_RID: u32 = 0x78;
const NODE_VTABLE: u32 = 0x0c;
const NODE_INSTANCE: u32 = 0x18;

/// Virtual slot byte offsets (`{i16 delta; i16; u32 fn}`): `isType(type)` (+0x50),
/// `isMoveNode()` (+0x80) and `getRootTransform()` (+0xc0).
const VT_IS_TYPE: u32 = 0x50;
const VT_IS_MOVE_NODE: u32 = 0x80;
const VT_GET_ROOT_TRANSFORM: u32 = 0xc0;

/// `cInstanceNode::isType(6)` tests the dead-node type.
const IS_TYPE_DEAD: u64 = 6;

/// App / game / AI / rider chain (`SSXApp::Game` at +0x84, game `AI` at +0x0c, `Riders` at
/// +0x28 stride 4).
const APP_GAME: u32 = 0x84;

/// `eLunoVar_Float`: the type table value that requests int-to-float conversion.
const LUNO_TYPE_FLOAT: u32 = 2;
/// Luno register `Type` written by `WScriptFn_RandRange` (`2`) at `self + 8`.
const RAND_RANGE_SELF_TYPE: u32 = 2;
const RAND_RANGE_SELF_TYPE_OFF: u32 = 0x08;

/// `luno_gLunoNil` (12 bytes at `0x4d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

// Static default records, their type tables, init flags and argument-loop resume heads.
const MAGNET_INIT_FLAG: u32 = 0x2750;
const MAGNET_TEMPLATE: u32 = 0x004f_bd58;
const MAGNET_TYPES: u32 = 0x0044_66a0;
const MAGNET_FILL_HEAD: u32 = 0x0030_5520;
const MAGNET_COPY_LEN: u32 = 0x10;

const MULTI_PARTICLE_INIT_FLAG: u32 = 0x27c8;
const MULTI_PARTICLE_TEMPLATE: u32 = 0x004f_c050;
const MULTI_PARTICLE_TYPES: u32 = 0x0044_6970;
const MULTI_PARTICLE_FILL_HEAD: u32 = 0x0030_6d48;
const MULTI_PARTICLE_COPY_LEN: u32 = 0x10;

const PARENT_REV_INIT_FLAG: u32 = 0x2520;
const PARENT_REV_TEMPLATE: u32 = 0x004f_b758;
const PARENT_REV_TYPES: u32 = 0x0044_61c0;
const PARENT_REV_FILL_HEAD: u32 = 0x002f_dd08;
const PARENT_REV_COPY_LEN: u32 = 0x1c;

const STOP_LOOP_INIT_FLAG: u32 = 0x257c;
const STOP_LOOP_TEMPLATE: u32 = 0x004f_bb28;
const STOP_LOOP_TYPES: u32 = 0x0044_6560;
const STOP_LOOP_FILL_HEAD: u32 = 0x0030_02f8;
const STOP_LOOP_COPY_LEN: u32 = 0x10;

const RAND_RANGE_INIT_FLAG: u32 = 0x26c8;
const RAND_RANGE_TEMPLATE: u32 = 0x004f_bc60;
const RAND_RANGE_FILL_HEAD: u32 = 0x0030_3620;
const RAND_RANGE_COPY_LEN: u32 = 0x0c;

const RIDER_COMMAND_INIT_FLAG: u32 = 0x254c;
const RIDER_COMMAND_TEMPLATE: u32 = 0x004f_bae8;
const RIDER_COMMAND_TYPES: u32 = 0x0044_6530;
const RIDER_COMMAND_FILL_HEAD: u32 = 0x002f_f8d8;
const RIDER_COMMAND_COPY_LEN: u32 = 0x10;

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

/// Read a v-table slot `{i16 delta; u16; u32 fn}` of `node` (`vt = *(node + 0xc)`), call it with
/// `this = node + delta` and `a1` (zero when unused); returns the whole 64-bit `v0`.
fn vcall(c: &mut Cpu, node: u32, slot: u32, a1: u64) -> R<u64> {
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = rd32(c, vt.wrapping_add(slot.wrapping_add(4)));
    let this = sx(node.wrapping_add(delta));
    call_full(c, func, [this, a1, 0, 0, 0, 0, 0, 0])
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

/// Resolve a world-script instance id: `-1` is the script manager's current instance; otherwise
/// the low byte selects a cache section, the rest an entry whose packed handle (`memloc`) is
/// decoded as `(value >> 8) << 2`; missing sections/entries/handles yield 0.
fn lookup_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return rd32(c, manager.wrapping_add(MANAGER_INSTANCE));
    }
    let cache = rd32(c, gp.wrapping_add(GP_WORLD_CACHE));
    let root = rd32(c, cache);
    let sections = rd32(c, root.wrapping_add(CACHE_SECTIONS));
    let section = rd32(c, sections.wrapping_add((id & 0xff).wrapping_shl(2)));
    if section == 0 {
        return 0;
    }
    let entries = rd32(c, section.wrapping_add(SECTION_TAG_ENTRIES));
    let word = rd32(c, entries.wrapping_add(id.wrapping_shr(8).wrapping_shl(2)));
    let v = word >> 8;
    if v == 0 {
        0
    } else {
        v.wrapping_shl(2)
    }
}

/// Read a static record from guest RAM into `out`.
fn copy_template(c: &mut Cpu, tpl: u32, out: &mut [u32]) {
    for (i, w) in out.iter_mut().enumerate() {
        *w = rd32(c, tpl.wrapping_add(4 * i as u32));
    }
}

/// The parameter loop shared by the builders: each `(idx, val, kind)` entry at `params` (count
/// `count`) stores its value into `rec[idx]`, converting an int to a PS2 float when the type table
/// says `eLunoVar_Float` and the entry's kind does not match.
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

// --- WScriptFn_AddMagnetModifier (0x00305478). -------------------------------------------------

/// `Result* WScriptFn_AddMagnetModifier(Result* out, int n, Arg* params)` (0x305478): initialise
/// the 16-byte magnet template once (`gp+0x2750`: InstId -1, Speed 400.0f, Radius 30.0f), copy
/// it, fill the parameter record (type table `0x4466a0`), resolve the instance named by its
/// first word, and when its active node answers `isMoveNode` non-zero, call
/// `cMoveNode_addMagnet(node, getRootTransform(), record[1], record[2])`; then copy the nil
/// result block to `out` and return the whole incoming `out`.
pub fn wscript_fn_add_magnet_modifier(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(MAGNET_INIT_FLAG)) == 0 {
            c.sw(MAGNET_TEMPLATE, 0xffff_ffff);
            c.sw(MAGNET_TEMPLATE.wrapping_add(4), 0x43c8_0000);
            c.sw(MAGNET_TEMPLATE.wrapping_add(8), 0x41f0_0000);
            c.sw(gp.wrapping_add(MAGNET_INIT_FLAG), 1);
        }
        let mut block = [0u32; 4];
        copy_template(c, MAGNET_TEMPLATE, &mut block);
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        gcall(c, MEM_COPY, &[buf, MAGNET_TEMPLATE, MAGNET_COPY_LEN][..])?;
        fill_record(c, &mut block, count, params, MAGNET_TYPES, MAGNET_FILL_HEAD)?;
        let obj = lookup_instance(c, gp, block[0]);
        if obj != 0 {
            let node = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            if node != 0 {
                let movable = vcall(c, node, VT_IS_MOVE_NODE, 0)?;
                if movable != 0 {
                    let root_full = vcall(c, node, VT_GET_ROOT_TRANSFORM, 0)?;
                    c.f[12] = block[1];
                    c.f[13] = block[2];
                    call_full(
                        c,
                        MOVE_NODE_ADD_MAGNET,
                        [sx(node), root_full, 0, 0, 0, 0, 0, 0],
                    )?;
                }
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_MultiParticleControl (0x00306cb0). ---------------------------------------------

/// `Result* WScriptFn_MultiParticleControl(Result* out, int n, Arg* params)` (0x306cb0):
/// initialise the 16-byte multi-particle template once (`gp+0x27c8`: Id 0, InstId -1, Cmd 0),
/// copy it, fill the parameter record (type table `0x446970`), resolve the instance named by
/// its `InstId` word (`record[1]`), and call the particle manager add (`record[2] == 0`,
/// `0x357ae8`) or remove (`0x357b10`) with the manager (`gp+0xf38`), Id (`record[0]`) and the
/// object's RID (`+0x78`); then copy the nil result block to `out` and return `out`.
pub fn wscript_fn_multi_particle_control(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(MULTI_PARTICLE_INIT_FLAG)) == 0 {
            c.sw(MULTI_PARTICLE_TEMPLATE, 0);
            c.sw(MULTI_PARTICLE_TEMPLATE.wrapping_add(4), 0xffff_ffff);
            c.sw(MULTI_PARTICLE_TEMPLATE.wrapping_add(8), 0);
            c.sw(gp.wrapping_add(MULTI_PARTICLE_INIT_FLAG), 1);
        }
        let mut block = [0u32; 4];
        copy_template(c, MULTI_PARTICLE_TEMPLATE, &mut block);
        let buf = frame.wrapping_add(0x10);
        c.sw(buf.wrapping_add(4), 0xffff_ffff);
        gcall(
            c,
            MEM_COPY,
            &[buf, MULTI_PARTICLE_TEMPLATE, MULTI_PARTICLE_COPY_LEN][..],
        )?;
        fill_record(
            c,
            &mut block,
            count,
            params,
            MULTI_PARTICLE_TYPES,
            MULTI_PARTICLE_FILL_HEAD,
        )?;
        let obj = lookup_instance(c, gp, block[1]);
        if obj != 0 {
            let target = if block[2] == 0 {
                MULTI_PARTICLE_ADD_INST
            } else {
                MULTI_PARTICLE_REM_INST
            };
            let arg0 = sx(rd32(c, gp.wrapping_add(GP_MULTI_PARTICLE_MGR)));
            let arg1 = sx(block[0]);
            let arg2 = sx(rd32(c, obj.wrapping_add(INSTANCE_RID)));
            call_full(c, target, [arg0, arg1, arg2, 0, 0, 0, 0, 0])?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddParentModifierRev (0x002fdc60). ---------------------------------------------

/// `Result* WScriptFn_AddParentModifierRev(Result* out, int n, Arg* params)` (0x2fdc60):
/// initialise the 28-byte child/parent template once (`gp+0x2520`: child -1, parent -1, flags
/// 0, offsets 0.0f x3), copy it, fill the parameter record (6 fields, type table `0x4461c0`),
/// resolve the first (`record[0]`) and second (`record[1]`) instances; when the second id is not
/// -1, the first instance's active node is non-zero and not `isType(6)`, the second instance's
/// active node is non-zero and answers `isMoveNode`, call `cMoveNode_addParent(secondNode,
/// firstNode->Instance, record[2], &offset)` with the three record floats and zero `w`; then copy
/// the nil result block to `out` and return `out`.
pub fn wscript_fn_add_parent_modifier_rev(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        if rd32(c, gp.wrapping_add(PARENT_REV_INIT_FLAG)) == 0 {
            c.sw(PARENT_REV_TEMPLATE, 0xffff_ffff);
            c.sw(PARENT_REV_TEMPLATE.wrapping_add(4), 0xffff_ffff);
            c.sw(PARENT_REV_TEMPLATE.wrapping_add(8), 0);
            c.sw(PARENT_REV_TEMPLATE.wrapping_add(0x0c), 0);
            c.sw(PARENT_REV_TEMPLATE.wrapping_add(0x10), 0);
            c.sw(PARENT_REV_TEMPLATE.wrapping_add(0x14), 0);
            c.sw(gp.wrapping_add(PARENT_REV_INIT_FLAG), 1);
        }
        let mut block = [0u32; 7];
        copy_template(c, PARENT_REV_TEMPLATE, &mut block);
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        c.sw(buf.wrapping_add(4), 0xffff_ffff);
        gcall(
            c,
            MEM_COPY,
            &[buf, PARENT_REV_TEMPLATE, PARENT_REV_COPY_LEN][..],
        )?;
        fill_record(
            c,
            &mut block,
            count,
            params,
            PARENT_REV_TYPES,
            PARENT_REV_FILL_HEAD,
        )?;
        let first_inst = lookup_instance(c, gp, block[0]);
        if block[1] != 0xffff_ffff {
            let first_node = rd32(c, first_inst.wrapping_add(INSTANCE_ACTIVE_NODE));
            if first_node != 0 {
                let is_dead = vcall(c, first_node, VT_IS_TYPE, IS_TYPE_DEAD)?;
                if is_dead == 0 {
                    let second_inst = lookup_instance(c, gp, block[1]);
                    let second_node = if second_inst == 0 {
                        0
                    } else {
                        rd32(c, second_inst.wrapping_add(INSTANCE_ACTIVE_NODE))
                    };
                    if second_node != 0 {
                        let movable = vcall(c, second_node, VT_IS_MOVE_NODE, 0)?;
                        if movable != 0 {
                            let off_ptr = frame.wrapping_add(0x30);
                            c.sw(off_ptr, block[3] as u64);
                            c.sw(off_ptr.wrapping_add(4), block[4] as u64);
                            c.sw(off_ptr.wrapping_add(8), block[5] as u64);
                            c.sw(off_ptr.wrapping_add(0x0c), 0);
                            let parent_record = rd32(c, first_node.wrapping_add(NODE_INSTANCE));
                            call_full(
                                c,
                                MOVE_NODE_ADD_PARENT,
                                [
                                    sx(second_node),
                                    sx(parent_record),
                                    sx(block[2]),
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

// --- WScriptFn_StopObjectLoop (0x00300260). ---------------------------------------------------

/// `Result* WScriptFn_StopObjectLoop(Result* out, int n, Arg* params)` (0x300260): initialise
/// the 16-byte detach-audio template once (`gp+0x257c`: InstId -1, SoundId -1, Mesh -1), copy it,
/// fill the parameter record (type table `0x446560`), resolve the instance named by `record[0]`,
/// and when it exists call `SSXAudioSystem_GetInstance()` then `StopObjectLoop(audio, obj,
/// record[1], record[2])`; then copy the nil result block to `out` and return `out`.
pub fn wscript_fn_stop_object_loop(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(STOP_LOOP_INIT_FLAG)) == 0 {
            c.sw(STOP_LOOP_TEMPLATE, 0xffff_ffff);
            c.sw(STOP_LOOP_TEMPLATE.wrapping_add(4), 0xffff_ffff);
            c.sw(STOP_LOOP_TEMPLATE.wrapping_add(8), 0xffff_ffff);
            c.sw(gp.wrapping_add(STOP_LOOP_INIT_FLAG), 1);
        }
        let mut block = [0u32; 4];
        copy_template(c, STOP_LOOP_TEMPLATE, &mut block);
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        gcall(
            c,
            MEM_COPY,
            &[buf, STOP_LOOP_TEMPLATE, STOP_LOOP_COPY_LEN][..],
        )?;
        fill_record(
            c,
            &mut block,
            count,
            params,
            STOP_LOOP_TYPES,
            STOP_LOOP_FILL_HEAD,
        )?;
        let obj = lookup_instance(c, gp, block[0]);
        if obj != 0 {
            let audio_full = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
            call_full(
                c,
                AUDIO_STOP_OBJECT_LOOP,
                [audio_full, sx(obj), sx(block[1]), sx(block[2]), 0, 0, 0, 0],
            )?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_RandRange (0x00303598). --------------------------------------------------------

/// `Result* WScriptFn_RandRange(Result* self, int n, Arg* params)` (0x303598): initialise the
/// 12-byte random template once (`gp+0x26c8`: Lo 0, Hi 1.0f), copy it, fill the parameter record
/// (types at `gp+0xc30`), call `Rand_FloatRange(record[0], record[1])`, write `Type = 2` at
/// `self + 8`, ask `LunoVMRegister_AsFloat(self)` for the float slot and store the random bits
/// there; returns the whole incoming `self`.
pub fn wscript_fn_rand_range(c: &mut Cpu, self_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let self_lo = self_full as u32;
    with_frame(c, 0x80, |c, frame| {
        if rd32(c, gp.wrapping_add(RAND_RANGE_INIT_FLAG)) == 0 {
            c.sw(RAND_RANGE_TEMPLATE, 0);
            c.sw(RAND_RANGE_TEMPLATE.wrapping_add(4), 0x3f80_0000);
            c.sw(gp.wrapping_add(RAND_RANGE_INIT_FLAG), 1);
        }
        let mut block = [0u32; 3];
        copy_template(c, RAND_RANGE_TEMPLATE, &mut block);
        let buf = frame.wrapping_add(0x10);
        gcall(
            c,
            MEM_COPY,
            &[buf, RAND_RANGE_TEMPLATE, RAND_RANGE_COPY_LEN][..],
        )?;
        let kinds = gp.wrapping_add(GP_RAND_KINDS);
        fill_record(c, &mut block, count, params, kinds, RAND_RANGE_FILL_HEAD)?;
        c.f[13] = block[1];
        c.f[12] = block[0];
        let _ = call_full(c, RAND_FLOAT_RANGE, [0; 8])?;
        let rand_bits = c.f[0];
        c.sw(
            self_lo.wrapping_add(RAND_RANGE_SELF_TYPE_OFF),
            RAND_RANGE_SELF_TYPE as u64,
        );
        let slot_full = call_full(c, LUNO_REGISTER_AS_FLOAT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.bus.write32(slot_full as u32, rand_bits);
        Ok(self_full)
    })
}

// --- WScriptFn_RiderCommand (0x002ff850). -----------------------------------------------------

/// `Result* WScriptFn_RiderCommand(Result* out, int n, Arg* params)` (0x2ff850): initialise the
/// 16-byte rider-event template once (`gp+0x254c`: Being -1, EventId 0, Arg 0.0f), copy it,
/// fill the parameter record (type table `0x446530`), default `Being -1` to the script manager's
/// `Being`, resolve the rider through `SSXApp->Game->AI->Riders[Being]` and call
/// `cRider_flagEventWorld(rider, EventId, Arg)`; then copy the nil result block to `out` and
/// return the whole incoming `out`.
pub fn wscript_fn_rider_command(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        if rd32(c, gp.wrapping_add(RIDER_COMMAND_INIT_FLAG)) == 0 {
            c.sw(RIDER_COMMAND_TEMPLATE, 0xffff_ffff);
            c.sw(RIDER_COMMAND_TEMPLATE.wrapping_add(4), 0);
            c.sw(RIDER_COMMAND_TEMPLATE.wrapping_add(8), 0);
            c.sw(gp.wrapping_add(RIDER_COMMAND_INIT_FLAG), 1);
        }
        let mut block = [0u32; 4];
        copy_template(c, RIDER_COMMAND_TEMPLATE, &mut block);
        let buf = frame.wrapping_add(0x10);
        gcall(
            c,
            MEM_COPY,
            &[buf, RIDER_COMMAND_TEMPLATE, RIDER_COMMAND_COPY_LEN][..],
        )?;
        fill_record(
            c,
            &mut block,
            count,
            params,
            RIDER_COMMAND_TYPES,
            RIDER_COMMAND_FILL_HEAD,
        )?;
        if block[0] == 0xffff_ffff {
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            block[0] = rd32(c, manager.wrapping_add(MANAGER_BEING));
        }
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
        let riders = c.read_object::<Ai, _>(ai, |a| a.riders);
        let Some(&rider) = riders.get(block[0] as usize) else {
            (c.hooks.fatal)(
                c,
                0x002f_f850,
                "script rider index outside the AI rider table",
            );
            return Ok(out_full);
        };
        c.f[12] = block[2];
        call_full(
            c,
            RIDER_FLAG_EVENT_WORLD,
            [sx(rider), sx(block[1]), 0, 0, 0, 0, 0, 0],
        )?;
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

fn a_wscript_fn_add_magnet_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_magnet_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_multi_particle_control(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_multi_particle_control(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_add_parent_modifier_rev(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_parent_modifier_rev(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_stop_object_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_stop_object_loop(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_rand_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_rand_range(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_rider_command(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_rider_command(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_5478,
        a_wscript_fn_add_magnet_modifier,
        "WScriptFn_AddMagnetModifier",
    ),
    (
        0x0030_6cb0,
        a_wscript_fn_multi_particle_control,
        "WScriptFn_MultiParticleControl",
    ),
    (
        0x002f_dc60,
        a_wscript_fn_add_parent_modifier_rev,
        "WScriptFn_AddParentModifierRev",
    ),
    (
        0x0030_0260,
        a_wscript_fn_stop_object_loop,
        "WScriptFn_StopObjectLoop",
    ),
    (0x0030_3598, a_wscript_fn_rand_range, "WScriptFn_RandRange"),
    (
        0x002f_f850,
        a_wscript_fn_rider_command,
        "WScriptFn_RiderCommand",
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
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_4`).
    const GATE: u32 = DATA + 0x44b0;
    const MAGIC: u32 = 0x5e31_0009;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const PARAMS: u32 = FX + 0x1000;
    const OUT: u32 = FX + 0x1800;

    const MANAGER: u32 = FX + 0x2000;
    const INST_A: u32 = FX + 0x2500;
    const INST_B: u32 = FX + 0x2600;
    const NODE_A: u32 = FX + 0x2800;
    const NODE_B: u32 = FX + 0x2900;
    const VT_A: u32 = FX + 0x2c00;
    const VT_B: u32 = FX + 0x2d00;
    const CACHE: u32 = FX + 0x3000;
    const SECTIONS: u32 = FX + 0x3100;
    const ARRAY: u32 = FX + 0x3200;
    const ENTRY0: u32 = FX + 0x3600;
    const ENTRY1: u32 = FX + 0x3700;
    const TAG0: u32 = FX + 0x3800;
    const TAG1: u32 = FX + 0x3c00;
    const APP: u32 = FX + 0x4000;
    const GAME: u32 = FX + 0x4100;
    const AI: u32 = FX + 0x4200;
    const RIDER: u32 = FX + 0x4600;
    const LUNO_OUT: u32 = FX + 0x4800;
    const MP_MGR: u32 = FX + 0x4900;

    // Per-fake control cells: +0 v0 low, +4 v0 high, +8 unwind, +0xc f0 bits.
    const CFG_MOVE_MAG: u32 = FX + 0x40;
    const CFG_ROOT_MAG: u32 = FX + 0x60;
    const CFG_ADD_MAGNET: u32 = FX + 0x80;
    const CFG_MP_ADD: u32 = FX + 0xa0;
    const CFG_MP_REM: u32 = FX + 0xc0;
    const CFG_IS_TYPE: u32 = FX + 0xe0;
    const CFG_IS_MOVE_CH: u32 = FX + 0x100;
    const CFG_ADD_PARENT: u32 = FX + 0x120;
    const CFG_AUDIO_INST: u32 = FX + 0x140;
    const CFG_AUDIO_STOP: u32 = FX + 0x160;
    const CFG_RAND_FLOAT: u32 = FX + 0x180;
    const CFG_LUNO_FLOAT: u32 = FX + 0x1a0;
    const CFG_RIDER_EVENT: u32 = FX + 0x1c0;

    // Per-fake argument journals: 64-bit args at +0..+0x18, floats at +0x30/+0x34.
    const J_MOVE_MAG: u32 = FX + 0x400;
    const J_ROOT_MAG: u32 = FX + 0x440;
    const J_ADD_MAGNET: u32 = FX + 0x480;
    const J_MP_ADD: u32 = FX + 0x4c0;
    const J_MP_REM: u32 = FX + 0x500;
    const J_IS_TYPE: u32 = FX + 0x540;
    const J_IS_MOVE_CH: u32 = FX + 0x580;
    const J_ADD_PARENT: u32 = FX + 0x5c0;
    const J_AUDIO_INST: u32 = FX + 0x600;
    const J_AUDIO_STOP: u32 = FX + 0x640;
    const J_RAND_FLOAT: u32 = FX + 0x680;
    const J_LUNO_FLOAT: u32 = FX + 0x6c0;
    const J_RIDER_EVENT: u32 = FX + 0x700;

    // Real leaf targets for the fixture v-table slots and direct-call override slots.
    const VT_IS_MOVE_MAG: u32 = 0x0014_06f0;
    const VT_ROOT_MAG: u32 = 0x0014_06f8;
    const VT_IS_TYPE_CHILD: u32 = 0x0014_0700;
    const VT_IS_MOVE_CHILD: u32 = 0x0014_0708;

    const ID_CURRENT: u32 = 0xffff_ffff;
    const ID_INST_A: u32 = 0x0000_0000;
    const ID_INST_B: u32 = 0x0000_0100;
    const ID_MISSING_SECTION: u32 = 0x0000_0003;
    const ID_MISSING_HANDLE: u32 = 0x0000_0200;
    const ID_ZERO_INST: u32 = 0x0000_0300;
    const ID_SEC1_B: u32 = 0x0000_0002;
    const ID_CASES: [u32; 8] = [
        ID_CURRENT,
        ID_INST_A,
        ID_INST_B,
        ID_MISSING_SECTION,
        ID_MISSING_HANDLE,
        ID_ZERO_INST,
        ID_SEC1_B,
        0x0000_0001,
    ];
    const BEINGS: [u32; 8] = [0xffff_ffff, 0, 1, 2, 3, 0xffff_ffff, 1, 3];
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
    const DELTAS: [u16; 8] = [0, 4, 0xfffc, 0x10, 0xfff0, 0x7ffc, 0x8000, 0x20];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn zero(c: &mut Cpu, addr: u32, bytes: u32) {
        for i in 0..bytes / 4 {
            put32(c, addr.wrapping_add(4 * i), 0);
        }
    }

    fn packed(addr: u32, low: u32) -> u32 {
        ((addr >> 2) << 8) | (low & 0xff)
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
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
        c.bus.write64(RESULT_PC, 0);
        c.g[GP][0] = if seed % 4 == 0 {
            0xdead_beef_0000_0000u64 | GAME_GP as u64
        } else {
            sx(GAME_GP)
        };
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn gated(c: &mut Cpu, target: u32, cfg: u32, journal: u32, argc: usize, floats: usize) {
        let regs = [A0, A1, A2, A3];
        for (i, &r) in regs.iter().take(argc).enumerate() {
            c.bus.write64(journal.wrapping_add(8 * i as u32), c.g[r][0]);
        }
        if floats > 0 {
            c.bus.write32(journal.wrapping_add(0x30), c.f[12]);
        }
        if floats > 1 {
            c.bus.write32(journal.wrapping_add(0x34), c.f[13]);
        }
        fakes::fake_call(c, target);
        let lo = c.bus.read32(cfg);
        let hi = c.bus.read32(cfg.wrapping_add(4));
        c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
        c.f[0] = c.bus.read32(cfg.wrapping_add(0xc));
        if c.bus.read32(cfg.wrapping_add(8)) != 0 {
            c.pc = 0xdead_0000;
        }
    }

    macro_rules! fake_fn {
        ($name:ident, $target:expr, $cfg:expr, $journal:expr, $argc:expr, $floats:expr,
         $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                gated(c, $target, $cfg, $journal, $argc, $floats);
            }
        };
    }

    fake_fn!(
        fake_move_mag,
        VT_IS_MOVE_MAG,
        CFG_MOVE_MAG,
        J_MOVE_MAG,
        1,
        0,
        s01,
        f_001406f0__generated
    );
    fake_fn!(
        fake_root_mag,
        VT_ROOT_MAG,
        CFG_ROOT_MAG,
        J_ROOT_MAG,
        1,
        0,
        s01,
        f_001406f8__generated
    );
    fake_fn!(
        fake_add_magnet,
        MOVE_NODE_ADD_MAGNET,
        CFG_ADD_MAGNET,
        J_ADD_MAGNET,
        2,
        2,
        s11,
        f_003559f8__generated
    );
    fake_fn!(
        fake_mp_add,
        MULTI_PARTICLE_ADD_INST,
        CFG_MP_ADD,
        J_MP_ADD,
        3,
        0,
        s11,
        f_00357ae8__generated
    );
    fake_fn!(
        fake_mp_rem,
        MULTI_PARTICLE_REM_INST,
        CFG_MP_REM,
        J_MP_REM,
        3,
        0,
        s11,
        f_00357b10__generated
    );
    fake_fn!(
        fake_is_type,
        VT_IS_TYPE_CHILD,
        CFG_IS_TYPE,
        J_IS_TYPE,
        2,
        0,
        s01,
        f_00140700__generated
    );
    fake_fn!(
        fake_is_move_child,
        VT_IS_MOVE_CHILD,
        CFG_IS_MOVE_CH,
        J_IS_MOVE_CH,
        1,
        0,
        s01,
        f_00140708__generated
    );
    fake_fn!(
        fake_add_parent,
        MOVE_NODE_ADD_PARENT,
        CFG_ADD_PARENT,
        J_ADD_PARENT,
        4,
        0,
        s11,
        f_00355978__generated
    );
    fake_fn!(
        fake_audio_inst,
        AUDIO_GET_INSTANCE,
        CFG_AUDIO_INST,
        J_AUDIO_INST,
        0,
        0,
        s07,
        f_0028b180__generated
    );
    fake_fn!(
        fake_audio_stop,
        AUDIO_STOP_OBJECT_LOOP,
        CFG_AUDIO_STOP,
        J_AUDIO_STOP,
        4,
        0,
        s08,
        f_00297eb8__generated
    );
    fake_fn!(
        fake_rand_float,
        RAND_FLOAT_RANGE,
        CFG_RAND_FLOAT,
        J_RAND_FLOAT,
        0,
        2,
        s10,
        f_00317830__generated
    );
    fake_fn!(
        fake_luno_float,
        LUNO_REGISTER_AS_FLOAT,
        CFG_LUNO_FLOAT,
        J_LUNO_FLOAT,
        1,
        0,
        s05,
        f_00226618__generated
    );
    fake_fn!(
        fake_rider_event,
        RIDER_FLAG_EVENT_WORLD,
        CFG_RIDER_EVENT,
        J_RIDER_EVENT,
        2,
        1,
        s00,
        f_0010f1c0__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406F0),
                fake_move_mag,
                prev_cell(fake_move_mag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406F8),
                fake_root_mag,
                prev_cell(fake_root_mag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003559F8),
                fake_add_magnet,
                prev_cell(fake_add_magnet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00357AE8),
                fake_mp_add,
                prev_cell(fake_mp_add),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00357B10),
                fake_mp_rem,
                prev_cell(fake_mp_rem),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140700),
                fake_is_type,
                prev_cell(fake_is_type),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140708),
                fake_is_move_child,
                prev_cell(fake_is_move_child),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355978),
                fake_add_parent,
                prev_cell(fake_add_parent),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_inst,
                prev_cell(fake_audio_inst),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_00297EB8),
                fake_audio_stop,
                prev_cell(fake_audio_stop),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317830),
                fake_rand_float,
                prev_cell(fake_rand_float),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226618),
                fake_luno_float,
                prev_cell(fake_luno_float),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010F1C0),
                fake_rider_event,
                prev_cell(fake_rider_event),
            );
        });
        put32(c, GATE, MAGIC);
    }

    // --- Fixture helpers. ----------------------------------------------------------------------

    fn seed_template(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for i in 0..words {
            put32(c, addr.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn seed_luno(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            put32(c, LUNO_NIL.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn seed_types(c: &mut Cpu, table: u32, words: u32, seed: u32) {
        for i in 0..words {
            let v = seed.wrapping_add(i) % 3;
            put32(c, table.wrapping_add(4 * i), v);
        }
    }

    fn put_entry(c: &mut Cpu, i: u32, idx: u32, val: u32, kind: u32) {
        let p = PARAMS.wrapping_add(16 * i);
        put32(c, p, idx);
        put32(c, p.wrapping_add(4), val);
        put32(c, p.wrapping_add(8), 0xdead_0000u32 ^ i);
        put32(c, p.wrapping_add(0xc), kind);
    }

    /// Fill `entries` parameter records with indices avoiding `avoid`; each entry exercises one
    /// of the store/conversion branches of the argument loop.
    fn fill_entries_avoid(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        table: u32,
        words: u32,
        entries: u32,
        avoid: &[u32],
    ) {
        let allowed: Vec<u32> = (0..words).filter(|i| !avoid.contains(i)).collect();
        for i in 0..entries {
            let idx = allowed[((seed / 3 + i) as usize) % allowed.len()];
            let expected = c.bus.read32(table.wrapping_add(4 * idx));
            let kind = match (seed as usize + i as usize) % 4 {
                0 => expected,
                1 => {
                    if expected == LUNO_TYPE_FLOAT {
                        0
                    } else {
                        2
                    }
                }
                2 => {
                    if expected == LUNO_TYPE_FLOAT {
                        2
                    } else {
                        0
                    }
                }
                _ => 2,
            };
            let val = match (seed as usize + i as usize) % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                4 => r.edge_f32(),
                _ => r.next_u32(),
            };
            put_entry(c, i, idx, val, kind);
        }
    }

    fn force_entry(c: &mut Cpu, table: u32, i: u32, idx: u32, val: u32) {
        let expected = c.bus.read32(table.wrapping_add(4 * idx));
        put_entry(c, i, idx, val, expected);
    }

    fn cfg_set(c: &mut Cpu, cfg: u32, v0: u64, unwind: bool, f0: u32) {
        put32(c, cfg, v0 as u32);
        put32(c, cfg.wrapping_add(4), (v0 >> 32) as u32);
        put32(c, cfg.wrapping_add(8), unwind as u32);
        put32(c, cfg.wrapping_add(0xc), f0);
    }

    fn seed_scene(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, MANAGER, 0x400 / 4);
        fill(c, r, INST_A, 0x100 / 4);
        fill(c, r, INST_B, 0x100 / 4);
        fill(c, r, NODE_A, 0x40 / 4);
        fill(c, r, NODE_B, 0x40 / 4);
        fill(c, r, VT_A, 0x100 / 4);
        fill(c, r, VT_B, 0x100 / 4);
        fill(c, r, CACHE, 0x40 / 4);
        fill(c, r, SECTIONS, 0x40 / 4);
        fill(c, r, ENTRY0, 0x40 / 4);
        fill(c, r, ENTRY1, 0x40 / 4);
        fill(c, r, APP, 0x40 / 4);
        fill(c, r, GAME, 0x40 / 4);
        fill(c, r, AI, 0x400 / 4);
        fill(c, r, RIDER, 0x100 / 4);
        zero(c, ARRAY, 0x400);
        zero(c, TAG0, 0x400);
        zero(c, TAG1, 0x400);

        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, GAME_GP.wrapping_add(GP_WORLD_CACHE), CACHE);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, GAME_GP.wrapping_add(GP_MULTI_PARTICLE_MGR), MP_MGR);
        put32(c, CACHE, SECTIONS);
        put32(c, SECTIONS.wrapping_add(CACHE_SECTIONS), ARRAY);
        put32(c, APP.wrapping_add(APP_GAME), GAME);
        put32(c, GAME.wrapping_add(0x0c), AI);
        for i in 0..4u32 {
            put32(
                c,
                AI.wrapping_add(0x28).wrapping_add(4 * i),
                RIDER.wrapping_add(0x20 * i),
            );
        }

        put32(c, ARRAY, ENTRY0);
        put32(c, ARRAY.wrapping_add(4 * 2), ENTRY1);
        put32(c, ENTRY0.wrapping_add(SECTION_TAG_ENTRIES), TAG0);
        put32(c, ENTRY1.wrapping_add(SECTION_TAG_ENTRIES), TAG1);
        put32(c, TAG0, packed(INST_A, r.next_u32()));
        put32(c, TAG0.wrapping_add(4), packed(INST_B, r.next_u32()));
        put32(c, TAG0.wrapping_add(8), 0);
        put32(c, TAG0.wrapping_add(12), 0x0000_00ff);
        put32(c, TAG1, packed(INST_B, r.next_u32()));

        put32(
            c,
            INST_A.wrapping_add(INSTANCE_ACTIVE_NODE),
            if seed % 7 == 0 { 0 } else { NODE_A },
        );
        put32(
            c,
            INST_B.wrapping_add(INSTANCE_ACTIVE_NODE),
            if seed % 5 == 0 { 0 } else { NODE_B },
        );
        put32(c, INST_A.wrapping_add(INSTANCE_RID), r.next_u32());
        put32(c, INST_B.wrapping_add(INSTANCE_RID), r.next_u32());
        put32(c, NODE_A.wrapping_add(NODE_VTABLE), VT_A);
        put32(c, NODE_B.wrapping_add(NODE_VTABLE), VT_B);
        put32(c, NODE_A.wrapping_add(NODE_INSTANCE), INST_A);
        put32(c, NODE_B.wrapping_add(NODE_INSTANCE), INST_B);

        let current = [0u32, INST_A, INST_B, 0][((seed / 3) % 4) as usize];
        put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), current);
        put32(c, MANAGER.wrapping_add(MANAGER_BEING), (seed / 5) % 4);
    }

    fn seed_args(c: &mut Cpu, r: &mut Rng, seed: u32, count: u64, out: u32) {
        let a0 = high_bits(r, seed) | out as u64;
        let a2 = params_high(seed) | PARAMS as u64;
        c.g[A0][0] = a0;
        c.g[A1][0] = count;
        c.g[A2][0] = a2;
        c.g[A3][0] = r.next_u32() as u64;
    }

    fn out_ptr(seed: u32) -> u32 {
        OUT.wrapping_add(seed % 8)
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

    // --- WScriptFn_AddMagnetModifier. ----------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0..2, trailing byte preserved); count
    // 0/negative/positive (including high-word positive); fill store and int->float conversion;
    // id -1 (current instance 0/A/B), tagged A/B, missing section/handle and zero instance;
    // active node 0; isMoveNode false/true (including whole-64 high-only non-zero); root transform
    // result 0 / pointer / whole-64 high junk; magnet call with record float words; unwinds at
    // isMoveNode, getRootTransform and addMagnet; nil copy to every alignment with whole-64 high
    // junk returned. Unreached: event back-edge (cycles never reach next_event) and the fatal
    // out-of-record argument index (not fed).

    pair!(
        old_add_magnet,
        new_add_magnet,
        ssx3_ee::s10::f_00305478__generated,
        a_wscript_fn_add_magnet_modifier
    );

    #[test]
    fn wscript_fn_add_magnet_modifier_boundary() {
        fakes::boundary(old_add_magnet, new_add_magnet, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_5478);
            seed_scene(c, &mut r, seed);
            seed_template(c, &mut r, MAGNET_TEMPLATE, 4);
            seed_luno(c, &mut r);
            seed_types(c, MAGNET_TYPES, 4, seed);
            fill_entries_avoid(c, &mut r, seed, MAGNET_TYPES, 4, 4, &[0]);

            let unwind_kind = (seed / 11) % 5; // 1 move, 2 root, 3 add magnet
            let unwind = (1..=3).contains(&unwind_kind);
            let id_case = if unwind { 1 } else { ((seed / 2) % 8) as usize };
            let count_sel = if unwind {
                1
            } else {
                ((seed / 16) % 8) as usize
            };
            force_entry(c, MAGNET_TYPES, 0, 0, ID_CASES[id_case]);
            if unwind {
                put32(c, INST_A.wrapping_add(INSTANCE_ACTIVE_NODE), NODE_A);
            }
            put32(c, GAME_GP.wrapping_add(MAGNET_INIT_FLAG), seed % 2);
            for (vt, k) in [(VT_A, 0u32), (VT_B, 1u32)] {
                c.bus.write16(
                    vt.wrapping_add(VT_IS_MOVE_NODE),
                    DELTAS[(seed as usize + k as usize) % DELTAS.len()],
                );
                put32(c, vt.wrapping_add(VT_IS_MOVE_NODE + 4), VT_IS_MOVE_MAG);
                c.bus.write16(
                    vt.wrapping_add(VT_GET_ROOT_TRANSFORM),
                    DELTAS[(seed as usize + k as usize + 3) % DELTAS.len()],
                );
                put32(c, vt.wrapping_add(VT_GET_ROOT_TRANSFORM + 4), VT_ROOT_MAG);
            }
            let movable: u64 = if unwind_kind == 1 || unwind_kind == 4 {
                ((seed / 3) % 2) as u64
            } else if unwind_kind == 2 || unwind_kind == 3 {
                1
            } else {
                match (seed / 3) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => (r.next_u32() | 1) as u64,
                }
            };
            let root = match (seed / 5) % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_1234,
                2 => 0x0000_0001_0000_0008,
                _ => FX as u64,
            };
            cfg_set(c, CFG_MOVE_MAG, movable, unwind_kind == 1, r.next_u32());
            cfg_set(c, CFG_ROOT_MAG, root, unwind_kind == 2, r.next_u32());
            cfg_set(c, CFG_ADD_MAGNET, 0, unwind_kind == 3, r.next_u32());
            seed_args(c, &mut r, seed, COUNTS[count_sel], out_ptr(seed));
        });
    }

    // --- WScriptFn_MultiParticleControl. -------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0..2, trailing byte preserved); count
    // 0/negative/positive (including high-word positive); fill store and int->float conversion;
    // InstId -1 (current instance 0/A/B), tagged A/B, missing section/handle and zero instance;
    // object missing vs present with Cmd 0 (add) and non-zero (remove) with random RID; unwinds at
    // add and remove; nil copy to every alignment with whole-64 high junk returned. Unreached:
    // event back-edge and the fatal out-of-record argument index (not fed).

    pair!(
        old_multi_particle,
        new_multi_particle,
        ssx3_ee::s10::f_00306cb0__generated,
        a_wscript_fn_multi_particle_control
    );

    #[test]
    fn wscript_fn_multi_particle_control_boundary() {
        fakes::boundary(old_multi_particle, new_multi_particle, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_6cb0);
            seed_scene(c, &mut r, seed);
            seed_template(c, &mut r, MULTI_PARTICLE_TEMPLATE, 4);
            seed_luno(c, &mut r);
            seed_types(c, MULTI_PARTICLE_TYPES, 4, seed);
            fill_entries_avoid(c, &mut r, seed, MULTI_PARTICLE_TYPES, 4, 4, &[1]);

            let unwind_kind = (seed / 13) % 4; // 1 add, 2 remove
            let unwind = unwind_kind == 1 || unwind_kind == 2;
            let (id, cmd, count_sel) = if unwind {
                (ID_INST_A, if unwind_kind == 2 { 1 } else { 0 }, 2)
            } else {
                (
                    ID_CASES[((seed / 2) % 8) as usize],
                    ((seed / 5) % 2) as u32,
                    ((seed / 16) % 8) as usize,
                )
            };
            force_entry(c, MULTI_PARTICLE_TYPES, 0, 1, id);
            force_entry(c, MULTI_PARTICLE_TYPES, 1, 2, cmd);
            put32(c, GAME_GP.wrapping_add(MULTI_PARTICLE_INIT_FLAG), seed % 2);
            cfg_set(c, CFG_MP_ADD, 0, unwind_kind == 1, r.next_u32());
            cfg_set(c, CFG_MP_REM, 0, unwind_kind == 2, r.next_u32());
            seed_args(c, &mut r, seed, COUNTS[count_sel], out_ptr(seed));
        });
    }

    // --- WScriptFn_AddParentModifierRev. -------------------------------------------------------
    // Branches: once-init flag clear/set (words 0..5, trailing word preserved); count
    // 0/negative/positive (including high-word positive); fill store and int->float conversion;
    // first id -1/tagged/missing; second id -1 (skip) vs present; first node 0; isType false/true
    // (including whole-64 high-only non-zero); second lookup missing/handle zero and node 0;
    // isMoveNode false/true; addParent with parent record, mesh and offset vector (bits from
    // record); unwinds at isType, isMoveNode and addParent; nil copy to every alignment with
    // whole-64 high junk returned. Unreached: event back-edge and the fatal out-of-record argument
    // index (not fed).

    pair!(
        old_add_parent_rev,
        new_add_parent_rev,
        ssx3_ee::s10::f_002fdc60__generated,
        a_wscript_fn_add_parent_modifier_rev
    );

    #[test]
    fn wscript_fn_add_parent_modifier_rev_boundary() {
        fakes::boundary(old_add_parent_rev, new_add_parent_rev, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_dc60);
            seed_scene(c, &mut r, seed);
            seed_template(c, &mut r, PARENT_REV_TEMPLATE, 7);
            seed_luno(c, &mut r);
            seed_types(c, PARENT_REV_TYPES, 6, seed);
            fill_entries_avoid(c, &mut r, seed, PARENT_REV_TYPES, 6, 4, &[0, 1]);

            let unwind_kind = (seed / 11) % 5; // 1 isType, 2 isMoveNode, 3 addParent
            let unwind = (1..=3).contains(&unwind_kind);
            let (id_first, id_parent, count_sel) = if unwind {
                (ID_INST_A, ID_INST_B, 2)
            } else {
                (
                    ID_CASES[((seed / 2) % 8) as usize],
                    if seed % 3 == 0 {
                        ID_CURRENT
                    } else {
                        ID_CASES[((seed / 5) % 8) as usize]
                    },
                    ((seed / 17) % 8) as usize,
                )
            };
            force_entry(c, PARENT_REV_TYPES, 0, 0, id_first);
            force_entry(c, PARENT_REV_TYPES, 1, 1, id_parent);
            if unwind {
                put32(c, INST_A.wrapping_add(INSTANCE_ACTIVE_NODE), NODE_A);
                put32(c, INST_B.wrapping_add(INSTANCE_ACTIVE_NODE), NODE_B);
            }
            put32(c, GAME_GP.wrapping_add(PARENT_REV_INIT_FLAG), seed % 2);
            for (vt, k) in [(VT_A, 0u32), (VT_B, 1u32)] {
                c.bus.write16(
                    vt.wrapping_add(VT_IS_TYPE),
                    DELTAS[(seed as usize + k as usize + 1) % DELTAS.len()],
                );
                put32(c, vt.wrapping_add(VT_IS_TYPE + 4), VT_IS_TYPE_CHILD);
                c.bus.write16(
                    vt.wrapping_add(VT_IS_MOVE_NODE),
                    DELTAS[(seed as usize + k as usize + 4) % DELTAS.len()],
                );
                put32(c, vt.wrapping_add(VT_IS_MOVE_NODE + 4), VT_IS_MOVE_CHILD);
            }
            let type_ans: u64 = if unwind_kind == 1 {
                match (seed / 7) % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 0x0000_0001_0000_0000,
                }
            } else if unwind_kind == 2 || unwind_kind == 3 {
                0
            } else {
                match (seed / 7) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => (r.next_u32() | 1) as u64,
                }
            };
            let move_ans: u64 = if unwind_kind == 3 {
                1
            } else {
                match (seed / 9) % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 0x0000_0001_0000_0000,
                }
            };
            cfg_set(c, CFG_IS_TYPE, type_ans, unwind_kind == 1, r.next_u32());
            cfg_set(c, CFG_IS_MOVE_CH, move_ans, unwind_kind == 2, r.next_u32());
            cfg_set(c, CFG_ADD_PARENT, 0, unwind_kind == 3, r.next_u32());
            seed_args(c, &mut r, seed, COUNTS[count_sel], out_ptr(seed));
        });
    }

    // --- WScriptFn_StopObjectLoop. -------------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0..2, trailing byte preserved); count
    // 0/negative/positive (including high-word positive); fill store and int->float conversion;
    // id -1 (current instance 0/A/B), tagged A/B, missing section/handle and zero instance;
    // object missing vs present (getInstance then stop with audio pointer whole 64-bit, obj,
    // sound id and mesh); unwinds at getInstance and at stop; nil copy to every alignment with
    // whole-64 high junk returned. Unreached: event back-edge and the fatal out-of-record argument
    // index (not fed).

    pair!(
        old_stop_object_loop,
        new_stop_object_loop,
        ssx3_ee::s10::f_00300260__generated,
        a_wscript_fn_stop_object_loop
    );

    #[test]
    fn wscript_fn_stop_object_loop_boundary() {
        fakes::boundary(
            old_stop_object_loop,
            new_stop_object_loop,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_0260);
                seed_scene(c, &mut r, seed);
                seed_template(c, &mut r, STOP_LOOP_TEMPLATE, 4);
                seed_luno(c, &mut r);
                seed_types(c, STOP_LOOP_TYPES, 4, seed);
                fill_entries_avoid(c, &mut r, seed, STOP_LOOP_TYPES, 4, 4, &[0]);

                let unwind_kind = (seed / 11) % 4; // 1 getInstance, 2 stop
                let unwind = unwind_kind == 1 || unwind_kind == 2;
                let (id, count_sel) = if unwind {
                    (ID_INST_A, 1)
                } else {
                    (
                        ID_CASES[((seed / 2) % 8) as usize],
                        ((seed / 16) % 8) as usize,
                    )
                };
                force_entry(c, STOP_LOOP_TYPES, 0, 0, id);
                put32(c, GAME_GP.wrapping_add(STOP_LOOP_INIT_FLAG), seed % 2);
                let audio_ptr: u64 = match (seed / 5) % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_1000,
                    2 => 0x0000_0001_0000_2000,
                    _ => 0x0000_0000_0000_3000,
                };
                cfg_set(c, CFG_AUDIO_INST, audio_ptr, unwind_kind == 1, r.next_u32());
                cfg_set(c, CFG_AUDIO_STOP, 0, unwind_kind == 2, r.next_u32());
                seed_args(c, &mut r, seed, COUNTS[count_sel], out_ptr(seed));
            },
        );
    }

    // --- WScriptFn_RandRange. ------------------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0/1, trailing byte preserved); count
    // 0/negative/positive (including high-word positive); fill store and int->float conversion;
    // Rand_FloatRange called with the record words in f12/f13; Type 2 stored at self+8; the
    // random f0 bits stored at the low word of the pointer returned by LunoVMRegister_AsFloat;
    // self pointer unaligned and with whole-64 high junk returned; unwinds at Rand_FloatRange and
    // at LunoVMRegister_AsFloat. Unreached: event back-edge and the fatal out-of-record argument
    // index (not fed).

    pair!(
        old_rand_range,
        new_rand_range,
        ssx3_ee::s10::f_00303598__generated,
        a_wscript_fn_rand_range
    );

    #[test]
    fn wscript_fn_rand_range_boundary() {
        fakes::boundary(old_rand_range, new_rand_range, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_3598);
            seed_scene(c, &mut r, seed);
            seed_template(c, &mut r, RAND_RANGE_TEMPLATE, 3);
            seed_types(c, GAME_GP.wrapping_add(GP_RAND_KINDS), 3, seed);
            fill_entries_avoid(
                c,
                &mut r,
                seed,
                GAME_GP.wrapping_add(GP_RAND_KINDS),
                3,
                4,
                &[],
            );
            let unwind_kind = (seed / 13) % 3; // 1 Rand_FloatRange, 2 LunoVMRegister_AsFloat
            put32(c, GAME_GP.wrapping_add(RAND_RANGE_INIT_FLAG), seed % 2);
            let f0_bits = match (seed / 5) % 4 {
                0 => 0,
                1 => 0x3f80_0000,
                2 => 0xdead_beef,
                _ => r.next_u32(),
            };
            cfg_set(
                c,
                CFG_RAND_FLOAT,
                r.next_u32() as u64,
                unwind_kind == 1,
                f0_bits,
            );
            let slot = LUNO_OUT.wrapping_add(4 * ((seed / 3) % 4));
            let slot_full = ((r.next_u32() as u64) << 32) | slot as u64;
            cfg_set(c, CFG_LUNO_FLOAT, slot_full, unwind_kind == 2, r.next_u32());
            let count_sel = ((seed / 16) % 8) as usize;
            let self_lo = OUT.wrapping_add(seed % 8);
            seed_args(c, &mut r, seed, COUNTS[count_sel], self_lo);
        });
    }

    // --- WScriptFn_RiderCommand. ---------------------------------------------------------------
    // Branches: once-init flag clear/set (template words 0..2, trailing byte preserved); count
    // 0/negative/positive (including high-word positive); fill store and int->float conversion;
    // Being -1 defaulted from the manager's Being vs explicit values 0..3; rider lookup through
    // the app/game/AI/Riders chain; event call with rider, event id and record word in f12;
    // unwind at cRider_flagEventWorld; nil copy to every alignment with whole-64 high junk
    // returned. Unreached: event back-edge and the fatal out-of-record argument index (not fed).

    pair!(
        old_rider_command,
        new_rider_command,
        ssx3_ee::s10::f_002ff850__generated,
        a_wscript_fn_rider_command
    );

    #[test]
    fn wscript_fn_rider_command_boundary() {
        fakes::boundary(old_rider_command, new_rider_command, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_f850);
            seed_scene(c, &mut r, seed);
            seed_template(c, &mut r, RIDER_COMMAND_TEMPLATE, 4);
            put32(c, RIDER_COMMAND_TEMPLATE, BEINGS[((seed / 5) % 8) as usize]);
            seed_luno(c, &mut r);
            seed_types(c, RIDER_COMMAND_TYPES, 4, seed);
            fill_entries_avoid(c, &mut r, seed, RIDER_COMMAND_TYPES, 4, 4, &[0]);
            force_entry(
                c,
                RIDER_COMMAND_TYPES,
                0,
                0,
                BEINGS[((seed / 2) % 8) as usize],
            );
            let unwind_kind = (seed / 13) % 2;
            put32(c, GAME_GP.wrapping_add(RIDER_COMMAND_INIT_FLAG), seed % 2);
            cfg_set(c, CFG_RIDER_EVENT, 0, unwind_kind == 1, r.next_u32());
            let count_sel = ((seed / 16) % 8) as usize;
            seed_args(c, &mut r, seed, COUNTS[count_sel], out_ptr(seed));
        });
    }
}

//! `misc_11` (misc), native (cluster n32, list `list-n32-misc-misc-11`): the dynamic-particle
//! script factory, two script functions (`WScriptFn_PlayObjectSound`, `WScriptFn_SetSelfObject`),
//! `RefPack_Unpack`, `PATH_RemapNode`, `log` and the three computer-rider trick rolls, in list
//! order.
//!
//! Guest state stays in guest RAM at its real layout, reached through the named offsets below
//! (the rider's fields through the typed `Rider`).
//! Calls into code that is still register-level stay `call_full`/`gcall` calls by address with
//! whole 64-bit argument lanes, so the call logs match the old bodies' (same-unit calls
//! included). The two script functions fold the old `MEM_copy` of their static defaults into
//! typed-owned Rust blocks, and the old `MEM_copy` call is mapped out of their boundary logs.
//! Floats: the particle factory's int-to-float conversion and life clamp use [`FpuF32`]
//! (`cvt.s.w`, `c.lt.s`); the trick rolls use [`FpuF32`] multiply/add/compare in the old
//! operation order (`mul_s`, `add_s`, `c.le.s`/`c.lt.s`); `log` is newlib's soft-float wrapper
//! (all double arithmetic is in the called soft-float routines; the exception record is a
//! typed-owned scratch frame lent read-only to `matherr`, whose generated body only reads
//! `arg1`, while `retval` and the zero `err` are carried in Rust).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, FPU register leftovers, the `lbu`/`sb`
//! stack copy of a static default's trailing byte, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none (the held `StreamFile_QueueRange`'s mutex calls stay in its old body).
//!
//! `StreamFile_QueueRange` (0x003e_0c88, n47) is native: the stream block comes from the owned
//! `ssx3_game_sys::ea_stream_file::stream_file_validate_value` core (no out-word scratch);
//! `StreamFile_AllocRequest`, `strncpy`, `StreamFile_EnqueueRequest`, the stream mutex and
//! `StreamFile_StartNextRequest` stay `gcall`s by address. Kernel services: none (the mutex is
//! the register-level `EAMutex_*` pair).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields};
use ssx3_game_sys::ea_stream_file::stream_file_validate_value;

type R<T> = Result<T, Unwound>;

// --- Shared guest functions, data and offsets. -------------------------------------------------

/// The 12-byte shared script result (`luno_gLunoNil`).
const LUNO_NIL: u32 = 0x004c_9098;
/// `EA_MemAllocNamed` flags used by the particle record allocation.
const ALLOC_FLAGS: u64 = 0x2000_0000;
/// `EA_MemAllocNamed` (0x0031_7d70) and `operator delete`/`__builtin_delete` (0x0031_7e50).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EA_MemCopy` (0x003e_6574); mapped out of the two script functions' logs (folded copy).
const MEM_COPY: u32 = 0x003e_6574;

/// `gp + 0x16c8`: the world-cache object chain `gp+0x16c8 -> table -> +8 -> class/section
/// table`; `+0xce8`: the manager/world pointer whose object field is `+0x290`.
const GP_OBJECT_TABLE: u32 = 0x16c8;
const GP_WORLD: u32 = 0xce8;
const WORLD_DEFAULT_OBJECT: u32 = 0x290;
const OBJECT_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;
const NODE_VT_IS_MOVE_NODE: u32 = 0x80;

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

/// Copy the 12-byte static `luno_gLunoNil` into `dst`: the old unaligned 8-byte read/store
/// followed by the 32-bit store of the third word.
fn write_luno_nil(c: &mut Cpu, dst: u32) {
    let head = Addr(LUNO_NIL).read_u64_unaligned(c);
    let tail = Addr(LUNO_NIL).off(8).lw(c);
    Addr(dst).write_u64_unaligned(c, head);
    Addr(dst).off(8).sw(c, tail);
}

/// Resolve a packed object handle through the world-cache chain: `table = *(gp+0x16c8)`,
/// `root = *table`, `classes = *(root + 8)`, class `*(classes + (id & 0xff)*4)`, handler word
/// `*(class + 0x1c) + (id >> 8)*4`; the record pointer is `(handler >> 8) << 2`, sign-extended,
/// or 0 when the class or handler is missing.
fn lookup_object(c: &mut Cpu, gp: u32, id: u32) -> u64 {
    let table = c.lw(gp.wrapping_add(GP_OBJECT_TABLE)) as u32;
    let root = c.lw(table) as u32;
    let classes = c.lw(root.wrapping_add(8)) as u32;
    let class = c.lw(classes.wrapping_add((id & 0xff).wrapping_shl(2))) as u32;
    if class == 0 {
        return 0;
    }
    let handlers = c.lw(class.wrapping_add(0x1c)) as u32;
    let word = c.lw(handlers.wrapping_add((id >> 8).wrapping_shl(2))) as u32;
    let index = word >> 8;
    if index == 0 {
        0
    } else {
        sx(index.wrapping_shl(2))
    }
}

/// The script-argument overlay into a Rust word block: each 16-byte entry stores its value at
/// `block[index]`, converting an int with `cvt.s.w` when the type table expects a float (2) and
/// the entry's own type differs. An index outside the block halts with a message.
fn fill_word_block(c: &mut Cpu, block: &mut [u32], types: u32, count: u64, params: u64, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut left = count;
    let mut p = params;
    loop {
        let at = p as u32;
        let idx = rd32(c, at);
        let kind = rd32(c, at.wrapping_add(0x0c));
        let expected = rd32(c, types.wrapping_add(idx.wrapping_shl(2)));
        let raw = rd32(c, at.wrapping_add(4));
        let value = if kind == expected || expected != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        if let Some(slot) = block.get_mut(idx as usize) {
            *slot = value;
        } else {
            (c.hooks.fatal)(c, head, "script argument slot outside the block");
            return;
        }
        left = sx((left as u32).wrapping_sub(1));
        p = sx((p as u32).wrapping_add(0x10));
        if left == 0 {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

// --- WorldObjFactory_AddDynamicParticleData (0x2fee98). ---------------------------------------

/// `gp + 0x253c`: one-time guard for the default dynamic-particle record.
const DPD_GUARD_GP: u32 = 0x253c;
/// The static default dynamic-particle record (`tAddDynamicParticleData`, 0xf0 bytes).
const DPD_TEMPLATE: u32 = 0x004f_b938;
/// Per-field value types (2: float) of the record.
const DPD_FIELD_TYPES: u32 = 0x0044_6380;
/// Allocation name (`str_AddDynamicParticleData_EE98`).
const DPD_ALLOC_NAME: u32 = 0x0048_9750;
/// `ModObj_AddDynamicParticleModifier` (0x0035_5d10).
const DPD_ADD_MODIFIER: u32 = 0x0035_5d10;
/// `gp + 0xce8`: the script manager, current instance at `+0x290`.
const DPD_SCRIPT_MAN_GP: u32 = 0xce8;
/// Record fields and fill-loop back-edge head.
const DPD_SIZE: u64 = 0xf0;
const DPD_BYTES: u64 = 0xf0;
const DPD_HANDLE: u32 = 0xd8;
const DPD_SLOT: u32 = 0xdc;
const DPD_VEC: u32 = 0xe0;
const DPD_LIFE: u32 = 0x14;
const DPD_LIFE_R: u32 = 0x1c;
const DPD_FILL_HEAD: u32 = 0x002f_f058;

/// The first-call `sDynamicParticleDefaults` initialisation (`0x004fb938`): every word through
/// `+0xe8` is set; the trailing byte at `+0xec` is preserved (the old body only copied it
/// through a dead stack byte).
fn init_particle_defaults(c: &mut Cpu) {
    let t = DPD_TEMPLATE;
    for off in (0..=0xe8).step_by(4) {
        c.sw(t.wrapping_add(off), 0);
    }
    for (off, val) in [
        (0x00u32, 1u32),
        (0x08, 0xbf80_0000),
        (0x0c, 0x3f80_0000),
        (0x10, 0x4080_0000),
        (0x84, 0x3f80_0000),
        (0x94, 0x3f80_0000),
        (0x98, 0x3f80_0000),
        (0x9c, 0x3f80_0000),
        (0xa0, 0x3f80_0000),
        (0xa4, 0x3f80_0000),
        (0xb4, 0x3f80_0000),
        (0xc4, 0x10),
        (0xd0, 1),
        (0xd4, 0x41a0_0000),
        (0xd8, 0xffff_ffff),
    ] {
        c.sw(t.wrapping_add(off), val as u64);
    }
}

/// The record argument overlay (old 0x2ff058 loop): writes directly into the guest record.
fn fill_particle_args(c: &mut Cpu, rec: u32, count: u64, entries: u64) {
    if (count as i64) <= 0 {
        return;
    }
    let mut left = count;
    let mut p = entries;
    loop {
        let at = p as u32;
        let idx = rd32(c, at);
        let kind = rd32(c, at.wrapping_add(0x0c));
        let slot = idx.wrapping_shl(2);
        let expected = rd32(c, DPD_FIELD_TYPES.wrapping_add(slot));
        let raw = rd32(c, at.wrapping_add(0x04));
        let dst = rec.wrapping_add(slot);
        let value = if kind == expected || expected != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        c.sw(dst, value as u64);
        left = sx((left as u32).wrapping_sub(1));
        p = sx((p as u32).wrapping_add(0x10));
        if left == 0 {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, DPD_FILL_HEAD);
        }
    }
}

/// `Result WorldObjFactory_AddDynamicParticleData(Result* out, int n, Entry* entries)`
/// (0x2fee98): build the 0xf0-byte dynamic particle record on the heap from the one-time
/// defaults and the type-described script entries, clamp `LifeR` to `Life` with the FPU compare,
/// resolve the target object (handle `-1`: the script manager's current instance, otherwise the
/// world cache), and when the object's active node's `isMoveNode` virtual (`+0x80`) accepts,
/// hand the record and the `(x, y, z, 1.0)` offset vector to
/// `ModObj_AddDynamicParticleModifier`, else delete the record. Copies the static nil result
/// into `out` and returns the whole incoming `out`.
pub fn world_obj_factory_add_dynamic_particle_data(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    entries: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, frame| {
        if rd32(c, gp.wrapping_add(DPD_GUARD_GP)) == 0 {
            init_particle_defaults(c);
            c.sw(gp.wrapping_add(DPD_GUARD_GP), 1);
        }
        let mem_full = call_full(
            c,
            MEM_ALLOC_NAMED,
            [DPD_SIZE, sx(DPD_ALLOC_NAME), ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        let rec = mem_full as u32;
        c.sw(rec.wrapping_add(DPD_HANDLE), 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [mem_full, sx(DPD_TEMPLATE), DPD_BYTES, 0, 0, 0, 0, 0],
        )?;
        fill_particle_args(c, rec, count, entries);
        let life = FpuF32(c.bus.read32(rec.wrapping_add(DPD_LIFE)));
        let life_r = FpuF32(c.bus.read32(rec.wrapping_add(DPD_LIFE_R)));
        if life.lt(life_r) {
            c.sw(rec.wrapping_add(DPD_LIFE_R), life.0 as u64);
        }
        let handle = c.lw(rec.wrapping_add(DPD_HANDLE));
        let obj_full = if handle == u64::MAX {
            let manager = c.lw(gp.wrapping_add(DPD_SCRIPT_MAN_GP)) as u32;
            c.lw(manager.wrapping_add(WORLD_DEFAULT_OBJECT))
        } else {
            lookup_object(c, gp, handle as u32)
        };
        let obj = obj_full as u32;
        let active = c.lw(obj.wrapping_add(OBJECT_ACTIVE_NODE)) as u32;
        let mut handed_over = false;
        if active != 0 {
            let vt = c.lw(active.wrapping_add(NODE_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(NODE_VT_IS_MOVE_NODE)) as u32;
            let func = c.lw(vt.wrapping_add(NODE_VT_IS_MOVE_NODE + 4)) as u32;
            let this = sx(active.wrapping_add(delta));
            let accepted = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
            if accepted != 0 {
                let vec = frame.wrapping_add(0x10);
                let x = c.bus.read32(rec.wrapping_add(DPD_VEC));
                let y = c.bus.read32(rec.wrapping_add(DPD_VEC + 4));
                let z = c.bus.read32(rec.wrapping_add(DPD_VEC + 8));
                c.sw(vec, x as u64);
                c.sw(vec.wrapping_add(4), y as u64);
                c.sw(vec.wrapping_add(8), z as u64);
                c.sw(vec.wrapping_add(0x0c), 0x3f80_0000);
                let slot = c.lw(rec.wrapping_add(DPD_SLOT));
                call_full(
                    c,
                    DPD_ADD_MODIFIER,
                    [sx(active), mem_full, slot, sx(vec), 0, 0, 0, 0],
                )?;
                handed_over = true;
            }
        }
        if !handed_over {
            call_full(c, BUILTIN_DELETE, [mem_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_PlayObjectSound (0x2fff00). ----------------------------------------------------

/// `gp + 0x2574`: one-time guard for the static default parameter block.
const POS_DEFAULTS_READY_GP: u32 = 0x2574;
/// `gp + 0xb38`: per-slot declared argument types (2: float).
const POS_PARAM_KINDS_GP: u32 = 0xb38;
/// The static default parameter block `{InstId, SoundId, tag}` at `0x004fbb08`.
const POS_DEFAULTS: u32 = 0x004f_bb08;
/// `SSXAudioSystem_GetInstance` (0x0028_b180) and `SSXAudioSystem_PlayObjectSound`
/// (0x0029_74a0).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_OBJECT_SOUND: u32 = 0x0029_74a0;
const POS_FILL_HEAD: u32 = 0x002f_ff90;

/// `Result WScriptFn_PlayObjectSound(Result* out, int n, Arg* params)` (0x2fff00,
/// `PlayAudioFunc`): fill the 3-word parameter block `{InstId, SoundId, tag}` from the
/// one-time defaults and the type-described script arguments, resolve the object id (`-1`:
/// the world's default object) through the world cache, and when there is an object play its
/// sound (`SSXAudioSystem_PlayObjectSound(GetInstance(), obj, sound)`). Copies the static nil
/// result into `out` and returns the whole incoming `out`.
pub fn wscript_fn_play_object_sound(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, _frame| {
        if rd32(c, gp.wrapping_add(POS_DEFAULTS_READY_GP)) == 0 {
            let tag = c.lbu(POS_DEFAULTS.wrapping_add(8));
            c.sw(POS_DEFAULTS, 0xffff_ffff);
            c.sb(POS_DEFAULTS.wrapping_add(8), tag);
            c.sw(POS_DEFAULTS.wrapping_add(4), 0xffff_ffff);
            c.sw(gp.wrapping_add(POS_DEFAULTS_READY_GP), 1);
        }
        let mut block = [
            rd32(c, POS_DEFAULTS),
            rd32(c, POS_DEFAULTS.wrapping_add(4)),
            rd32(c, POS_DEFAULTS.wrapping_add(8)),
        ];
        fill_word_block(
            c,
            &mut block,
            gp.wrapping_add(POS_PARAM_KINDS_GP),
            count,
            params,
            POS_FILL_HEAD,
        );
        let id = block[0];
        let obj_full = if id == 0xffff_ffff {
            let world = c.lw(gp.wrapping_add(GP_WORLD)) as u32;
            c.lw(world.wrapping_add(WORLD_DEFAULT_OBJECT))
        } else {
            lookup_object(c, gp, id)
        };
        if obj_full != 0 {
            let sound = sx(block[1]);
            let audio = call_full(c, AUDIO_GET_INSTANCE, [0, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(
                c,
                AUDIO_PLAY_OBJECT_SOUND,
                [audio, obj_full, sound, 0, 0, 0, 0, 0],
            )?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_SetSelfObject (0x302968). ------------------------------------------------------

/// `gp + 0x2678`: the 2-word default block `{InstId, null/tag}`; its flag byte at `+0x267c` is
/// preserved on initialisation. `gp + 0x2680`: one-time guard. `gp + 0xbf8`: argument types.
const SELF_DEFAULTS_GP: u32 = 0x2678;
const SELF_DEFAULTS_WORD2_GP: u32 = 0x267c;
const SELF_DEFAULTS_READY_GP: u32 = 0x2680;
const SELF_ARG_TYPES_GP: u32 = 0xbf8;
const SELF_WORLD_SELF: u32 = 0x290;
const SELF_FILL_HEAD: u32 = 0x0030_29e8;

/// `Result WScriptFn_SetSelfObject(Result* out, int n, Arg* params)` (0x302968,
/// `SetCurrentInstanceFunc`): fill the 2-word instance block `{InstId, flag}` from the
/// one-time defaults (id `-1`) and the type-described script arguments, resolve the id through
/// the object manager's class/handle tables, store the result in the world's self object field
/// (`+0x290`), copy the static nil result into `out` and return the whole incoming `out`.
pub fn wscript_fn_set_self_object(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, _frame| {
        if rd32(c, gp.wrapping_add(SELF_DEFAULTS_READY_GP)) == 0 {
            let _flag = c.lbu(gp.wrapping_add(SELF_DEFAULTS_WORD2_GP));
            c.sw(gp.wrapping_add(SELF_DEFAULTS_GP), 0xffff_ffff);
            c.sw(gp.wrapping_add(SELF_DEFAULTS_READY_GP), 1);
        }
        let mut block = [
            rd32(c, gp.wrapping_add(SELF_DEFAULTS_GP)),
            rd32(c, gp.wrapping_add(SELF_DEFAULTS_WORD2_GP)),
        ];
        fill_word_block(
            c,
            &mut block,
            gp.wrapping_add(SELF_ARG_TYPES_GP),
            count,
            params,
            SELF_FILL_HEAD,
        );
        let obj = lookup_object(c, gp, block[0]);
        let world = c.lw(gp.wrapping_add(GP_WORLD)) as u32;
        c.sw(world.wrapping_add(SELF_WORLD_SELF), obj);
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- RefPack_Unpack (0x3b4740). ---------------------------------------------------------------

/// `RefPack_Decode` (0x003b_49d0).
const REFPACK_DECODE: u32 = 0x003b_49d0;

/// `int RefPack_Unpack(const u8* src, u8* dst)` (0x3b4740): when the stream marker `src[1]` is
/// `0xfb` and `src[0] & 0xfe` is `0x10` or `0x90`, decode with `RefPack_Decode(dst, src, 0)` and
/// return its whole `v0`; any other header returns 0.
pub fn refpack_unpack(c: &mut Cpu, src: u64, dst: u64) -> R<u64> {
    let srcw = src as u32;
    if c.lbu(srcw.wrapping_add(1)) != 0xfb {
        return Ok(0);
    }
    let kind = c.lbu(srcw) & 0xfe;
    if kind == 0x10 || kind == 0x90 {
        return call_full(c, REFPACK_DECODE, [dst, src, 0, 0, 0, 0, 0, 0]);
    }
    Ok(0)
}

// --- PATH_RemapNode (0x3d3c90). ----------------------------------------------------------------

/// The selected PATH player record (`0x0044f420`): word indices at `+0x34`, id index at
/// `+0x38`, remap range boundaries at `+0x48`.
const PATH_PLAYER_SLOT: u32 = 0x0044_f420;
const PATH_PLAYER_WORDS: u32 = 0x34;
const PATH_PLAYER_INDEX: u32 = 0x38;
const PATH_PLAYER_RANGES: u32 = 0x48;
const PATH_REMAP_LOOP_HEAD: u32 = 0x003d_3cf8;

/// `int PATH_RemapNode(int id, int node)` (0x3d3c90): negative ids return the node unchanged.
/// Otherwise the path's word index `index[id]` selects a word whose byte at `+4` is a range
/// number `k` (0: no remap); the range `ranges[k-1]..ranges[k]` in the words array holds
/// `{from << 16 | to}` entries, and every entry whose sign-extended `from` equals the whole
/// current node replaces it with `to` (chains apply in order).
pub fn path_remap_node(c: &mut Cpu, id_full: u64, node_full: u64) -> u64 {
    let mut mapped = node_full;
    if (id_full as i64) >= 0 {
        let table = c.lw(PATH_PLAYER_SLOT) as u32;
        let index = c.lw(table.wrapping_add(PATH_PLAYER_INDEX)) as u32;
        let words = c.lw(table.wrapping_add(PATH_PLAYER_WORDS)) as u32;
        let entry = (id_full as u32).wrapping_shl(1).wrapping_add(index);
        let word = c.lh(entry) as u32;
        let word_addr = word.wrapping_shl(2).wrapping_add(words);
        let k = c.lbu(word_addr.wrapping_add(4)) as u32;
        if k != 0 {
            let ranges = c.lw(table.wrapping_add(PATH_PLAYER_RANGES)) as u32;
            let range = k.wrapping_shl(2).wrapping_add(ranges);
            let start = c.lw(range.wrapping_sub(4)) as u32;
            let end = c.lw(range) as u32;
            let mut count = sx(end.wrapping_sub(start));
            if (count as i64) > 0 {
                let mut p = words.wrapping_add(start.wrapping_shl(2));
                loop {
                    let w = c.lw(p) as u32;
                    count = sx((count as u32).wrapping_sub(1));
                    p = p.wrapping_add(4);
                    let from = sx(((w as i32) >> 16) as u32);
                    let to = (w & 0xffff) as u64;
                    if mapped == from {
                        mapped = to;
                    }
                    if count == 0 {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, PATH_REMAP_LOOP_HEAD);
                    }
                }
            }
        }
    }
    mapped
}

// --- log (0x40d610). ---------------------------------------------------------------------------

/// `_LIB_VERSION` (-1 IEEE, 0 SVID, 1 XOPEN, 2 POSIX).
const LOG_LIB_VERSION: u32 = 0x0049_9688;
/// The exception's name ("log"), `-HUGE` (SVID) and `HUGE_VAL`.
const LOG_NAME: u32 = 0x0049_9070;
const LOG_MINUS_HUGE: u32 = 0x0049_9078;
const LOG_HUGE_VAL: u32 = 0x0049_9680;
/// `struct exception` on the scratch frame.
const LOG_EXC_TYPE: u32 = 0x00;
const LOG_EXC_NAME: u32 = 0x04;
const LOG_EXC_ARG1: u32 = 0x08;
const LOG_EXC_ARG2: u32 = 0x10;
const LOG_EXC_RETVAL: u32 = 0x18;
const LOG_EXC_ERR: u32 = 0x20;
/// The called libm routines.
const LOG_IEEE754_LOG: u32 = 0x0040_db58;
const LOG_ISNAN: u32 = 0x0040_f840;
const LOG_CMPDF2: u32 = 0x0041_2500;
const LOG_SUBDF3: u32 = 0x0041_1f70;
const LOG_GETREENT: u32 = 0x0041_5fb8;
const LOG_MATHERR: u32 = 0x0040_f878;

/// `double log(double x)` (0x40d610): `__ieee754_log(x)`; outside IEEE mode, for `x <= 0`
/// (not NaN) fill a `struct exception` (SING for 0, DOMAIN for negatives; return `-HUGE` in
/// SVID mode, else `0 - HUGE_VAL`), set errno (ERANGE/EDOM) directly in POSIX mode, otherwise
/// ask `matherr` and set EDOM if it declines; a non-zero `exc.err` goes to errno too. Returns
/// the exception's value. `matherr` (0x40f878) reads only `arg1` and writes nothing, so
/// `retval` is carried in Rust and `err` is the local zero; the record is still filled on the
/// scratch frame for `matherr`'s layout.
pub fn libm_log(c: &mut Cpu, x: u64) -> R<u64> {
    with_frame(c, 0x90, |c, frame| {
        let z = call_full(c, LOG_IEEE754_LOG, [x, 0, 0, 0, 0, 0, 0, 0])?;
        let version = c.lw(LOG_LIB_VERSION);
        if version == u64::MAX {
            return Ok(z);
        }
        let nan = call_full(c, LOG_ISNAN, [x, 0, 0, 0, 0, 0, 0, 0])?;
        if nan != 0 {
            return Ok(z);
        }
        let cmp = call_full(c, LOG_CMPDF2, [x, 0, 0, 0, 0, 0, 0, 0])?;
        if (cmp as i64) > 0 {
            return Ok(z);
        }
        c.sw(frame.wrapping_add(LOG_EXC_ERR), 0);
        c.sd(frame.wrapping_add(LOG_EXC_ARG1), x);
        c.sw(frame.wrapping_add(LOG_EXC_NAME), LOG_NAME as u64);
        c.sd(frame.wrapping_add(LOG_EXC_ARG2), x);
        let retval = if version == 0 {
            c.ld(LOG_MINUS_HUGE)
        } else {
            let huge = c.ld(LOG_HUGE_VAL);
            call_full(c, LOG_SUBDF3, [0, huge, 0, 0, 0, 0, 0, 0])?
        };
        c.sd(frame.wrapping_add(LOG_EXC_RETVAL), retval);
        let zero = call_full(c, LOG_CMPDF2, [x, 0, 0, 0, 0, 0, 0, 0])? == 0;
        let mut ask_matherr = false;
        let mut errno_value = 0u64;
        let mut reent: Option<u32> = None;
        if zero {
            c.sw(frame.wrapping_add(LOG_EXC_TYPE), 2);
            let ver = c.lw(LOG_LIB_VERSION);
            if ver == 2 {
                let p = call_full(c, LOG_GETREENT, [0, 0, 0, 0, 0, 0, 0, 0])?;
                reent = Some(p as u32);
                errno_value = 0x22;
            } else {
                ask_matherr = true;
            }
        } else {
            c.sw(frame.wrapping_add(LOG_EXC_TYPE), 1);
            let ver = c.lw(LOG_LIB_VERSION);
            if ver == 2 {
                errno_value = 0x21;
            } else {
                ask_matherr = true;
            }
        }
        let mut store_errno = if zero && !ask_matherr {
            true
        } else {
            !ask_matherr
        };
        if ask_matherr {
            let handled = call_full(c, LOG_MATHERR, [sx(frame), 0, 0, 0, 0, 0, 0, 0])? != 0;
            if handled {
                store_errno = false;
            } else {
                errno_value = 0x21;
                store_errno = true;
                reent = None;
            }
        }
        if store_errno {
            let p = if let Some(p) = reent {
                p
            } else {
                call_full(c, LOG_GETREENT, [0, 0, 0, 0, 0, 0, 0, 0])? as u32
            };
            c.sw(p, errno_value);
        }
        // `matherr` (0x40f878) writes neither `EXC_ERR` nor `EXC_RETVAL`.
        let err: u32 = 0;
        if err != 0 {
            let p = call_full(c, LOG_GETREENT, [0, 0, 0, 0, 0, 0, 0, 0])? as u32;
            c.sw(p, err as u64);
        }
        Ok(retval)
    })
}

// --- ComputerActorRider_RollSkipTricks (0x10c1d0). --------------------------------------------

/// `Rand_NextGame` (0x0031_7810).
const RAND_NEXT_GAME: u32 = 0x0031_7810;
/// Computer actor offsets: the rider pointer, the trick chance float. (The rider's ability flags,
/// bit 0 = uber tricks, are `Rider::uber_flags`.)
const CAR_RIDER: u32 = 0x18;
/// The computer's trick chance (`mTrickDifficulty`, its own field).
fn trick_difficulty(c: &mut Cpu, me: u32) -> f32 {
    read_computer_fields(c, me.wrapping_add(OWN_FIELDS), |f| f.trick_difficulty)
}
/// Float percentages and the forbidden uber track.
const CAR_HUNDRED: u32 = 0x42c8_0000;
const CAR_SEVENTY: u32 = 0x428c_0000;
const CAR_THIRTY: u32 = 0x41f0_0000;
const CAR_NO_UBER_TRACK: u64 = 0xe;
/// `cBE_getBE` (0x0014_dc80), `cBE_getInterface` (0x0014_dd58) and
/// `BENewRaceInt_GetTrack` (0x0014_4be0).
const CBE_GET_BE: u32 = 0x0014_dc80;
const CBE_GET_INTERFACE: u32 = 0x0014_dd58;
const BENEWRACEINT_GET_TRACK: u32 = 0x0014_4be0;

/// gcc's `(float)(unsigned)v` as the old roll sequences emit it (`cvt.s.w`, or for values
/// `>= 2^31` halve keeping the low bit, convert and double).
fn roll_to_float(v: u32) -> FpuF32 {
    if (v as i32) < 0 {
        let half = FpuF32::from_i32(((v >> 1) | (v & 1)) as i32);
        half + half
    } else {
        FpuF32::from_i32(v as i32)
    }
}

/// `bool ComputerActorRider_RollSkipTricks(ComputerActorRider* self)` (0x10c1d0): roll
/// `Rand_NextGame() % 100` and return whether `chance * 100 <= roll` (whether the AI skips its
/// tricks this time).
pub fn computer_actor_rider_roll_skip_tricks(c: &mut Cpu, me_full: u64) -> R<u64> {
    let me = me_full as u32;
    let rand = call_full(c, RAND_NEXT_GAME, [0, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let chance = FpuF32::from_f32(trick_difficulty(c, me));
    let roll = rand % 100;
    let threshold = chance * FpuF32(CAR_HUNDRED);
    let rolled = roll_to_float(roll);
    let skip = threshold.le(rolled);
    Ok(skip as u64)
}

// --- ComputerActorRider_RollUberTrick (0x10c258). ----------------------------------------------

/// `bool ComputerActorRider_RollUberTrick(ComputerActorRider* self)` (0x10c258): return 0 when
/// the rider's ability flags lack bit 0 (uber tricks locked), or when
/// `BENewRaceInt_GetTrack(BELibrary_GetInterface(BELibrary_GetInstance(), 0))` is track `0xe`;
/// otherwise roll `Rand_NextGame() % 100 < chance * 100`.
pub fn computer_actor_rider_roll_uber_trick(c: &mut Cpu, me_full: u64) -> R<u64> {
    let me = me_full as u32;
    let rider = c.lw(me.wrapping_add(CAR_RIDER)) as u32;
    let flags = read_rider(c, rider, |x| x.uber_flags) as u32;
    if flags & 1 == 0 {
        return Ok(0);
    }
    let belib = call_full(c, CBE_GET_BE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let iface = call_full(c, CBE_GET_INTERFACE, [belib, 0, 0, 0, 0, 0, 0, 0])?;
    let track = call_full(c, BENEWRACEINT_GET_TRACK, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    if track == CAR_NO_UBER_TRACK {
        return Ok(0);
    }
    let rand = call_full(c, RAND_NEXT_GAME, [0, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let chance = FpuF32::from_f32(trick_difficulty(c, me));
    let roll = rand % 100;
    let threshold = chance * FpuF32(CAR_HUNDRED);
    let rolled = roll_to_float(roll);
    let hit = rolled.lt(threshold);
    Ok(hit as u64)
}

// --- ComputerActorRider_RollFittedTrick (0x10c320). --------------------------------------------

/// `bool ComputerActorRider_RollFittedTrick(ComputerActorRider* self)` (0x10c320): roll
/// `Rand_NextGame() % 100 < chance * 70 + 30` (at least 30%).
pub fn computer_actor_rider_roll_fitted_trick(c: &mut Cpu, me_full: u64) -> R<u64> {
    let me = me_full as u32;
    let rand = call_full(c, RAND_NEXT_GAME, [0, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let chance = FpuF32::from_f32(trick_difficulty(c, me));
    let roll = rand % 100;
    let threshold = chance * FpuF32(CAR_SEVENTY) + FpuF32(CAR_THIRTY);
    let rolled = roll_to_float(roll);
    let hit = rolled.lt(threshold);
    Ok(hit as u64)
}

// --- StreamFile_QueueRange (0x003e0c88). --------------------------------------------------------

/// `StreamFile_AllocRequest`, `StreamFile_EnqueueRequest`, `strncpy`, `EAMutex_Lock` /
/// `EAMutex_Unlock` and `StreamFile_StartNextRequest`.
const SF_ALLOC_REQUEST: u32 = 0x003d_fcd8;
const SF_ENQUEUE_REQUEST: u32 = 0x003d_fd58;
const STRNCPY: u32 = 0x0041_6ce0;
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
const SF_START_NEXT_REQUEST: u32 = 0x003e_0270;
/// Stream block: its mutex, the read state (0 idle, set to 1 = busy), the two priorities
/// `StartNextRequest` takes (normal, urgent) and the urgent ("greedy") flag choosing one.
const SF_MUTEX: u32 = 0x4;
const SF_READ_STATE: u32 = 0x38;
const SF_PRIORITY: u32 = 0x3c;
const SF_URGENT_PRIORITY: u32 = 0x40;
const SF_URGENT: u32 = 0x48;
/// Request: the id (word 0), the kind (0: a file range), the name (255 characters), the offset and
/// the size.
const REQ_ID: u32 = 0x0;
const REQ_KIND: u32 = 0x10;
const REQ_NAME: u32 = 0x14;
const REQ_OFFSET: u32 = 0x118;
const REQ_SIZE: u32 = 0x11c;
const REQ_NAME_BYTES: u32 = 0xff;

/// `int StreamFile_QueueRange(StreamFile* file, const char* name, int offset, int size)`
/// (0x3e0c88): queues a read of `size` bytes at `offset` of file `name` on a valid stream. Takes a
/// free request (0 when the stream is invalid or none is free), fills it, appends it to the
/// queue and, when the stream was idle, marks it busy and starts the next request (at the urgent
/// priority when the urgent flag is set). Returns the request's id.
///
/// The validated stream is a Rust value (the old body kept it in out-word scratch at `sp+0..8`).
///
/// Not reproduced on purpose: cycle charges, the frame and saved registers.
pub fn stream_file_queue_range(
    c: &mut Cpu,
    file: u64,
    name: u32,
    offset: u32,
    size: u32,
) -> R<u32> {
    let Some(valid) = stream_file_validate_value(c, file) else {
        return Ok(0);
    };
    let stream = valid.stream;
    let request = gcall(c, SF_ALLOC_REQUEST, [stream])?;
    if request == 0 {
        return Ok(0);
    }
    c.sw(request.wrapping_add(REQ_KIND), 0);
    gcall(
        c,
        STRNCPY,
        [request.wrapping_add(REQ_NAME), name, REQ_NAME_BYTES],
    )?;
    // `strncpy` does not end a name that fills the field.
    c.sb(request.wrapping_add(REQ_NAME + REQ_NAME_BYTES), 0);
    c.sw(request.wrapping_add(REQ_OFFSET), offset as u64);
    c.sw(request.wrapping_add(REQ_SIZE), size as u64);
    gcall(c, SF_ENQUEUE_REQUEST, [stream, request])?;
    gcall(c, EA_MUTEX_LOCK, [stream.wrapping_add(SF_MUTEX)])?;
    let was_idle = rd32(c, stream.wrapping_add(SF_READ_STATE)) == 0;
    if was_idle {
        c.sw(stream.wrapping_add(SF_READ_STATE), 1);
    }
    gcall(c, EA_MUTEX_UNLOCK, [stream.wrapping_add(SF_MUTEX)])?;
    if was_idle {
        let priority_at = if rd32(c, stream.wrapping_add(SF_URGENT)) != 0 {
            SF_URGENT_PRIORITY
        } else {
            SF_PRIORITY
        };
        let priority = rd32(c, stream.wrapping_add(priority_at));
        gcall(c, SF_START_NEXT_REQUEST, [stream, priority])?;
    }
    Ok(rd32(c, request.wrapping_add(REQ_ID)))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_obj_factory_add_dynamic_particle_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_add_dynamic_particle_data(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_play_object_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_play_object_sound(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_self_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_self_object(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_refpack_unpack(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = refpack_unpack(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_path_remap_node(c: &mut Cpu) {
    let v = path_remap_node(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_libm_log(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libm_log(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_computer_actor_rider_roll_skip_tricks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_roll_skip_tricks(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_computer_actor_rider_roll_uber_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_roll_uber_trick(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_computer_actor_rider_roll_fitted_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_roll_fitted_trick(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_stream_file_queue_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_file_queue_range(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if let Ok(id) = r {
        set_ret(c, id);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_0c88,
        a_stream_file_queue_range,
        "StreamFile_QueueRange",
    ),
    (
        0x002f_ee98,
        a_world_obj_factory_add_dynamic_particle_data,
        "WorldObjFactory_AddDynamicParticleData",
    ),
    (
        0x002f_ff00,
        a_wscript_fn_play_object_sound,
        "WScriptFn_PlayObjectSound",
    ),
    (
        0x0030_2968,
        a_wscript_fn_set_self_object,
        "WScriptFn_SetSelfObject",
    ),
    (0x003b_4740, a_refpack_unpack, "RefPack_Unpack"),
    (0x003d_3c90, a_path_remap_node, "PATH_RemapNode"),
    (0x0040_d610, a_libm_log, "log"),
    (
        0x0010_c1d0,
        a_computer_actor_rider_roll_skip_tricks,
        "ComputerActorRider_RollSkipTricks",
    ),
    (
        0x0010_c258,
        a_computer_actor_rider_roll_uber_trick,
        "ComputerActorRider_RollUberTrick",
    ),
    (
        0x0010_c320,
        a_computer_actor_rider_roll_fitted_trick,
        "ComputerActorRider_RollFittedTrick",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_11`).
    /// The rider's `uber_flags` offset (the fixtures write it raw).
    const CAR_RIDER_ABILITY_FLAGS: u32 = 0xb2c;
    /// `mTrickDifficulty`, written raw by the fixtures.
    const CAR_TRICK_SKILL: u32 = 0xdfc;
    const GATE: u32 = DATA + 0x49b0;
    const MAGIC: u32 = 0x5e32_002c;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const CFG: u32 = FX + 0x3_fd00;
    const CFG_ALLOC_RET: u32 = CFG;
    const CFG_AUDIO_RET: u32 = CFG + 8;
    const CFG_RAND_RET: u32 = CFG + 0x10;
    const CFG_BE_RET: u32 = CFG + 0x18;
    const CFG_IFACE_RET: u32 = CFG + 0x20;
    const CFG_TRACK_RET: u32 = CFG + 0x28;
    const JOURNAL_VEC: u32 = FX + 0x3_e000;
    const JOURNAL_AUDIO: u32 = FX + 0x3_e100;

    const ENTRY_DPD: u32 = 0x002f_ee98;
    const ENTRY_POS: u32 = 0x002f_ff00;
    const ENTRY_SELF: u32 = 0x0030_2968;
    const ENTRY_REFPACK: u32 = 0x003b_4740;
    const ENTRY_PATH: u32 = 0x003d_3c90;
    const ENTRY_LOG: u32 = 0x0040_d610;
    const ENTRY_SKIP: u32 = 0x0010_c1d0;
    const ENTRY_UBER: u32 = 0x0010_c258;
    const ENTRY_FITTED: u32 = 0x0010_c320;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            let w = r.next_u32();
            c.bus.write32(LUNO_NIL + 4 * i, w);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        arm();
        r
    }

    fn memcpy_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == MEM_COPY {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    // --- Shared gated fakes. -------------------------------------------------------------------

    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_modifier(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_modifier),
                ssx3_ee::s11::f_00355d10__generated,
            );
        }
        let vec = c.g[A3][0] as u32;
        for i in 0..4u32 {
            let v = c.bus.read32(vec.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_VEC + 4 * i, v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_audio_instance),
                ssx3_ee::s07::f_0028b180__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_AUDIO_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_play(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_audio_play),
                ssx3_ee::s08::f_002974a0__generated,
            );
        }
        c.bus.write64(JOURNAL_AUDIO, c.g[A0][0]);
        c.bus.write64(JOURNAL_AUDIO + 8, c.g[A1][0]);
        c.bus.write64(JOURNAL_AUDIO + 0x10, c.g[A2][0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rand_next_game(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rand_next_game),
                ssx3_ee::s10::f_00317810__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_RAND_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_cbe_get_be(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_cbe_get_be),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_BE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_cbe_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_cbe_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_IFACE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_track(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_track),
                ssx3_ee::s01::f_00144be0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_TRACK_RET);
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
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355D10),
                fake_add_modifier,
                prev_cell(fake_add_modifier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_instance,
                prev_cell(fake_audio_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002974A0),
                fake_audio_play,
                prev_cell(fake_audio_play),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317810),
                fake_rand_next_game,
                prev_cell(fake_rand_next_game),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_cbe_get_be,
                prev_cell(fake_cbe_get_be),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_cbe_get_interface,
                prev_cell(fake_cbe_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BE0),
                fake_get_track,
                prev_cell(fake_get_track),
            );
        });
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

    // --- WorldObjFactory_AddDynamicParticleData. -----------------------------------------------
    // Branches reached: template fresh vs already built (all words overwritten, trailing byte
    // preserved); count 0, negative, positive 2..4 and positive high-word count; fill kind match,
    // expected int mismatch and cvt.s.w conversion; LifeR > Life clamp vs no clamp; handle -1
    // default object present/null, empty section, zero tag and resolved object; active node
    // absent, present rejecting (`isMoveNode` 0x360918) and accepting (0x360dd0) with signed
    // vtable deltas, modifier call with the vector on the stack bridge and the record full pointer,
    // delete path, nil copy and whole-64-bit out return. Not reached: event delivery at the fill
    // back edge and unwind paths (fakes return normally).

    pair!(
        old_dpd,
        new_dpd,
        ssx3_ee::s10::f_002fee98__generated,
        a_world_obj_factory_add_dynamic_particle_data
    );

    #[test]
    fn world_obj_factory_add_dynamic_particle_data_boundary() {
        const DP_PARAMS: u32 = FX + 0x1000;
        const DP_OUT: u32 = FX + 0x2000;
        const DP_SCRIPT_MAN: u32 = FX + 0x6000;
        const DP_TABLE: u32 = FX + 0x6100;
        const DP_ROOT: u32 = FX + 0x6200;
        const DP_CLASSES: u32 = FX + 0x6300;
        const DP_SECTION: u32 = FX + 0x6400;
        const DP_TAGS: u32 = FX + 0x6500;
        const DP_OBJ: u32 = FX + 0x7000;
        const DP_NODE: u32 = FX + 0x7100;
        const DP_VT: u32 = FX + 0x7200;
        const DP_RECORD: u32 = FX + 0x8000;

        fakes::boundary(old_dpd, new_dpd, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DPD);
            c.bus.write32(0x0c, 0);
            let ready = seed % 2 == 1;
            fill(c, &mut r, DPD_TEMPLATE, 0xf0 / 4);
            put32(c, GAME_GP + DPD_GUARD_GP, ready as u32);
            if ready {
                put32(c, DPD_TEMPLATE + DPD_HANDLE, 0xffff_ffff);
            }
            let (life, life_r) = match (seed / 3) % 4 {
                0 => (5.0f32, 10.0f32),
                1 => (10.0f32, 5.0f32),
                2 => (-1.0f32, 0.0f32),
                _ => (2.0f32, 2.0f32),
            };
            put32(c, DPD_TEMPLATE + DPD_LIFE, life.to_bits());
            put32(c, DPD_TEMPLATE + DPD_LIFE_R, life_r.to_bits());
            for i in 0..60u32 {
                let t = [0u32, 2, 0, 2, 1, 0, 2, 1][((i + seed) % 8) as usize];
                put32(c, DPD_FIELD_TYPES + 4 * i, t);
            }
            put32(c, DPD_FIELD_TYPES + 4 * 54, 0);
            put32(c, DPD_FIELD_TYPES + 4 * 55, 0);

            let count = [
                0u64,
                u64::MAX,
                2,
                3,
                4,
                0x0000_0001_0000_0003,
                0x8000_0000_0000_0002,
            ][((seed / 2) % 7) as usize];
            let iters = loop_iters(count).min(5);
            fill(c, &mut r, DP_PARAMS, 0x80 / 4);
            let handle = match (seed / 5) % 4 {
                0 => 0xffff_ffffu32,
                1 => 0x0305,
                2 => 0x0407,
                _ => 0x0207,
            };
            for j in 0..iters {
                let e = DP_PARAMS + 0x10 * j;
                let field = if j + 1 == iters {
                    54
                } else if j == 0 && seed % 3 == 0 {
                    55
                } else {
                    [5u32, 7, 56, 57, 58, 0, 1, 12][((j as u32 + seed) % 8) as usize]
                };
                let value = if field == 54 {
                    handle
                } else {
                    match (seed + j * 3) % 4 {
                        0 => 0x8000_0000,
                        1 => 0x7fff_ffff,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    }
                };
                let expected = c.bus.read32(DPD_FIELD_TYPES + 4 * field);
                let kind = match (seed + j) % 3 {
                    0 => expected,
                    1 => {
                        if expected == 2 {
                            1
                        } else {
                            2
                        }
                    }
                    _ => 0,
                };
                put32(c, e, field);
                put32(c, e + 4, value);
                put32(c, e + 8, r.next_u32());
                put32(c, e + 0xc, kind);
            }
            put32(c, GAME_GP + DPD_SCRIPT_MAN_GP, DP_SCRIPT_MAN);
            put32(
                c,
                DP_SCRIPT_MAN + WORLD_DEFAULT_OBJECT,
                if seed % 11 == 1 { 0 } else { DP_OBJ },
            );
            put32(c, GAME_GP + GP_OBJECT_TABLE, DP_TABLE);
            put32(c, DP_TABLE, DP_ROOT);
            put32(c, DP_ROOT + 8, DP_CLASSES);
            for i in 0..8u32 {
                put32(c, DP_CLASSES + 4 * i, if i == 7 { DP_SECTION } else { 0 });
            }
            put32(c, DP_SECTION + 0x1c, DP_TAGS);
            for i in 0..8u32 {
                put32(c, DP_TAGS + 4 * i, 0);
            }
            put32(
                c,
                DP_TAGS + 4 * 2,
                ((DP_OBJ >> 2) << 8) | (r.next_u32() & 0xff),
            );
            put32(c, DP_TAGS + 4 * 4, r.next_u32() & 0xff);
            put32(c, DP_OBJ + OBJECT_ACTIVE_NODE, 0);
            let node_mode = (seed / 13) % 3;
            if node_mode != 0 {
                put32(c, DP_OBJ + OBJECT_ACTIVE_NODE, DP_NODE);
                put32(c, DP_NODE + NODE_VTABLE, DP_VT);
                let delta = [0i16, 4, -8, 0x7ffc][((seed / 7) % 4) as usize];
                c.bus.write16(DP_VT + NODE_VT_IS_MOVE_NODE, delta as u16);
                put32(
                    c,
                    DP_VT + NODE_VT_IS_MOVE_NODE + 4,
                    if node_mode == 2 {
                        0x0036_0dd0
                    } else {
                        0x0036_0918
                    },
                );
            }
            fill(c, &mut r, DP_RECORD, 0x100 / 4);
            put64(
                c,
                CFG_ALLOC_RET,
                high_bits(&mut r, seed / 3) | DP_RECORD as u64,
            );
            fill(c, &mut r, JOURNAL_VEC, 4);
            seed_nil(c, &mut r);
            let out = DP_OUT + 4 * ((seed / 4) % 4) as u32;
            fill(c, &mut r, DP_OUT, 8);
            put64(c, RESULT, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | DP_PARAMS as u64;
        });
    }

    // --- WScriptFn_PlayObjectSound. ------------------------------------------------------------
    // Branches reached: defaults fresh vs initialised (trailing byte preserved); count 0,
    // negative, positive and positive high-word; fill kind match, int mismatch and cvt.s.w;
    // object id -1 (world default present/null), empty section, zero tag and resolved object;
    // object found -> GetInstance + PlayObjectSound (whole audio pointer forwarded, sound
    // sign-extended) vs absent -> no call; nil copy and whole out return.

    pair!(
        old_pos,
        new_pos,
        ssx3_ee::s10::f_002fff00__generated,
        a_wscript_fn_play_object_sound
    );

    #[test]
    fn wscript_fn_play_object_sound_boundary() {
        const PO_PARAMS: u32 = FX + 0x1000;
        const PO_OUT: u32 = FX + 0x2000;
        const PO_WORLD: u32 = FX + 0x6000;
        const PO_DIR: u32 = FX + 0x6100;
        const PO_ROOT: u32 = FX + 0x6200;
        const PO_TABLE: u32 = FX + 0x6300;
        const PO_SECTION: u32 = FX + 0x6400;
        const PO_TAGS: u32 = FX + 0x6500;
        const PO_OBJ: u32 = FX + 0x7000;

        fakes::boundary_mapped(
            old_pos,
            new_pos,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_POS);
                let ready = seed % 4 != 0;
                fill(c, &mut r, POS_DEFAULTS, 3);
                put32(c, GAME_GP + POS_DEFAULTS_READY_GP, ready as u32);
                let id = match (seed / 3) % 4 {
                    0 => 0xffff_ffffu32,
                    1 => 0x0003,
                    2 => 0x0300,
                    _ => 0x0201,
                };
                if ready {
                    put32(c, POS_DEFAULTS, id);
                }
                put32(c, POS_DEFAULTS + 4, r.next_u32());
                put32(c, POS_DEFAULTS + 8, r.next_u32());
                put32(c, GAME_GP + POS_PARAM_KINDS_GP, 0);
                for i in 1..4u32 {
                    put32(
                        c,
                        GAME_GP + POS_PARAM_KINDS_GP + 4 * i,
                        match (i + seed) % 3 {
                            0 => 0,
                            1 => 1,
                            _ => 2,
                        },
                    );
                }
                let count =
                    [0u64, u64::MAX, 1, 2, 3, 0x0000_0001_0000_0002][((seed / 2) % 6) as usize];
                let iters = loop_iters(count).min(4);
                fill(c, &mut r, PO_PARAMS, 0x40 / 4);
                for j in 0..iters {
                    let e = PO_PARAMS + 0x10 * j;
                    let slot = 1 + ((seed as u32 + j) % 2);
                    let expected = c.bus.read32(GAME_GP + POS_PARAM_KINDS_GP + 4 * slot);
                    let kind = match (seed + j) % 3 {
                        0 => expected,
                        1 => {
                            if expected == 2 {
                                1
                            } else {
                                2
                            }
                        }
                        _ => 0,
                    };
                    let value = [0x8000_0000u32, 0x7fff_ffff, 0, r.next_u32()]
                        [((seed + j * 3) % 4) as usize];
                    put32(c, e, slot);
                    put32(c, e + 4, value);
                    put32(c, e + 8, r.next_u32());
                    put32(c, e + 0xc, kind);
                }
                put32(c, GAME_GP + GP_OBJECT_TABLE, PO_DIR);
                put32(c, PO_DIR, PO_ROOT);
                put32(c, PO_ROOT + 8, PO_TABLE);
                for i in 0..4u32 {
                    put32(c, PO_TABLE + 4 * i, if i == 3 { 0 } else { PO_SECTION });
                }
                put32(c, PO_SECTION + 0x1c, PO_TAGS);
                for i in 0..4u32 {
                    put32(c, PO_TAGS + 4 * i, 0);
                }
                put32(
                    c,
                    PO_TAGS + 4 * 2,
                    ((PO_OBJ >> 2) << 8) | (r.next_u32() & 0xff),
                );
                put32(c, PO_TAGS + 4 * 3, r.next_u32() & 0xff);
                put32(c, GAME_GP + GP_WORLD, PO_WORLD);
                put32(
                    c,
                    PO_WORLD + WORLD_DEFAULT_OBJECT,
                    if seed % 10 == 0 { 0 } else { PO_OBJ },
                );
                put64(
                    c,
                    CFG_AUDIO_RET,
                    high_bits(&mut r, seed / 2) | (FX + 0x6000) as u64,
                );
                fill(c, &mut r, JOURNAL_AUDIO, 6);
                seed_nil(c, &mut r);
                let out = PO_OUT + 4 * ((seed / 4) % 4) as u32;
                fill(c, &mut r, PO_OUT, 8);
                put64(c, RESULT, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PO_PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_SetSelfObject. --------------------------------------------------------------
    // Branches reached: defaults fresh vs initialised (flag byte preserved); count 0, negative,
    // positive and positive high-word; fill match, int mismatch and cvt.s.w on slot 1; id
    // default -1, present and absent classes, zero and non-zero handler words; world self write,
    // nil copy and whole out return. Not reached: event delivery at the fill back edge and
    // argument slots outside the two-word block (halts).

    pair!(
        old_self,
        new_self,
        ssx3_ee::s10::f_00302968__generated,
        a_wscript_fn_set_self_object
    );

    #[test]
    fn wscript_fn_set_self_object_boundary() {
        const SO_PARAMS: u32 = FX + 0x1000;
        const SO_OUT: u32 = FX + 0x2000;
        const SO_WORLD: u32 = FX + 0x6000;
        const SO_MGR: u32 = FX + 0x6100;
        const SO_M: u32 = FX + 0x6200;
        const SO_CLASSES: u32 = FX + 0x6300;
        const SO_CLASS: u32 = FX + 0x6700;
        const SO_HANDLERS: u32 = FX + 0x6800;

        fakes::boundary_mapped(
            old_self,
            new_self,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SELF);
                let ready = seed % 4 != 0;
                put32(c, GAME_GP + SELF_DEFAULTS_READY_GP, ready as u32);
                let defaults_id = match (seed / 3) % 4 {
                    0 => 0xffff_ffffu32,
                    _ => (r.next_u32() % 16) << 8 | (r.next_u32() % 8),
                };
                put32(c, GAME_GP + SELF_DEFAULTS_GP, defaults_id);
                put32(c, GAME_GP + SELF_DEFAULTS_WORD2_GP, r.next_u32());
                put32(c, GAME_GP + SELF_ARG_TYPES_GP, (r.next_u32() % 2) as u32);
                put32(
                    c,
                    GAME_GP + SELF_ARG_TYPES_GP + 4,
                    match (seed / 5) % 3 {
                        0 => 0,
                        1 => 1,
                        _ => 2,
                    },
                );
                put32(c, GAME_GP + SELF_ARG_TYPES_GP + 8, r.next_u32() % 3);
                put32(c, GAME_GP + SELF_ARG_TYPES_GP + 12, r.next_u32() % 3);
                let count =
                    [0u64, u64::MAX, 1, 2, 3, 0x0000_0001_0000_0002][((seed / 2) % 6) as usize];
                let iters = loop_iters(count).min(4);
                fill(c, &mut r, SO_PARAMS, 0x40 / 4);
                for j in 0..iters {
                    let e = SO_PARAMS + 0x10 * j;
                    let slot = if j == 0 && seed % 3 == 0 { 0 } else { 1 };
                    let id = if slot == 0 {
                        match (seed / 7) % 4 {
                            0 => 0xffff_ffffu32,
                            1 => 0xff,
                            2 => (r.next_u32() % 16) << 8 | (r.next_u32() % 8),
                            _ => (r.next_u32() % 8) << 8,
                        }
                    } else {
                        r.next_u32()
                    };
                    let expected = c.bus.read32(GAME_GP + SELF_ARG_TYPES_GP + 4 * slot);
                    let kind = match (seed + j) % 3 {
                        0 => expected,
                        1 => {
                            if expected == 2 {
                                1
                            } else {
                                2
                            }
                        }
                        _ => 0,
                    };
                    put32(c, e, slot);
                    put32(c, e + 4, id);
                    put32(c, e + 8, r.next_u32());
                    put32(c, e + 0xc, kind);
                }
                put32(c, GAME_GP + GP_OBJECT_TABLE, SO_MGR);
                put32(c, SO_MGR, SO_M);
                put32(c, SO_M + 8, SO_CLASSES);
                for k in 0..256u32 {
                    let present = k < 8 && r.next_u32() % 4 != 0;
                    put32(c, SO_CLASSES + 4 * k, if present { SO_CLASS } else { 0 });
                }
                put32(c, SO_CLASS + 0x1c, SO_HANDLERS);
                for k in 0..256u32 {
                    let word = match r.next_u32() % 4 {
                        0 => r.next_u32() & 0xff,
                        1 => (((FX + 0x5000) >> 2) << 8) | (r.next_u32() & 0xff),
                        _ => r.next_u32(),
                    };
                    put32(c, SO_HANDLERS + 4 * k, word);
                }
                put32(c, GAME_GP + GP_WORLD, SO_WORLD);
                fill(c, &mut r, SO_WORLD, 0x40 / 4);
                seed_nil(c, &mut r);
                let out = SO_OUT + 4 * ((seed / 4) % 4) as u32;
                fill(c, &mut r, SO_OUT, 8);
                put64(c, RESULT, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | SO_PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- RefPack_Unpack. -----------------------------------------------------------------------
    // Branches reached: missing `0xfb` marker and every even type byte `0x00..0xfe` (plus odd
    // `0x11`/`0x91`/`0x13`/`0x93`), decoding only `0x10`/`0x90` with the real `RefPack_Decode`
    // into the output buffer; whole 64-bit src/dst lanes and whole decoded `v0`.

    fn refpack_stream(r: &mut Rng, seed: u32) -> Vec<u8> {
        let mut s = Vec::new();
        let four = seed % 2 == 1;
        let skip = seed % 4 >= 2;
        let flags: u16 = 0x10fb | (if four { 0x8000 } else { 0 }) | (if skip { 0x100 } else { 0 });
        s.extend_from_slice(&flags.to_be_bytes());
        let width = if four { 4 } else { 3 };
        for _ in 0..if skip { 2 } else { 1 } {
            let v = r.next_u32();
            s.extend_from_slice(&v.to_be_bytes()[4 - width..]);
        }
        let lit = |r: &mut Rng, s: &mut Vec<u8>, n: u32| {
            for _ in 0..n {
                s.push(r.next_u32() as u8);
            }
        };
        let n = r.next_u32() % 9;
        for _ in 0..n {
            let rl = r.next_u32() % 4;
            match r.next_u32() % 4 {
                0 => {
                    let len = 3 + r.next_u32() % 8;
                    let off = r.next_u32() % 1024;
                    s.push((((off >> 8) << 5) | ((len - 3) << 2) | rl) as u8);
                    s.push(off as u8);
                }
                1 => {
                    let len = 4 + r.next_u32() % 64;
                    let off = r.next_u32() % 0x4000;
                    s.push((0x80 | (len - 4)) as u8);
                    s.push(((rl << 6) | (off >> 8)) as u8);
                    s.push(off as u8);
                }
                2 => {
                    let len = 5 + r.next_u32() % 300;
                    let off = r.next_u32() % 0x2_0000;
                    s.push((0xc0 | ((off >> 16) << 4) | (((len - 5) >> 8) << 2) | rl) as u8);
                    s.push((off >> 8) as u8);
                    s.push(off as u8);
                    s.push((len - 5) as u8);
                }
                _ => {
                    let k = r.next_u32() % 28;
                    s.push((0xe0 | k) as u8);
                    lit(r, &mut s, (k + 1) * 4);
                    continue;
                }
            }
            lit(r, &mut s, rl);
        }
        let rl = r.next_u32() % 4;
        s.push((0xfc | rl) as u8);
        lit(r, &mut s, rl);
        s
    }

    pair!(
        old_refpack,
        new_refpack,
        ssx3_ee::s13::f_003b4740__generated,
        a_refpack_unpack
    );

    #[test]
    fn refpack_unpack_boundary() {
        const RP_SRC: u32 = FX + 0x1000;
        const RP_DST: u32 = FX + 0x1_0000;

        fakes::boundary_mapped(
            old_refpack,
            new_refpack,
            132,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_REFPACK);
                let kind: u8 = match seed {
                    0 => 0x11,
                    1 => 0x91,
                    2 => 0x13,
                    3 => 0x93,
                    _ => (((seed - 4) * 2) & 0xfe) as u8,
                };
                let variant = (kind as u32 >> 7) | ((kind as u32 & 1) << 1);
                let mut stream = refpack_stream(&mut r, variant);
                stream[0] = kind;
                if seed % 11 == 5 {
                    stream[1] = (r.next_u32() as u8) & 0xfa;
                }
                for (i, b) in stream.into_iter().enumerate() {
                    c.bus.write8(RP_SRC + i as u32, b);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | RP_SRC as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | RP_DST as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PATH_RemapNode. -----------------------------------------------------------------------
    // Branches reached: negative and high-positive ids, zero/non-zero range byte k, empty and
    // reversed ranges, entries with positive and negative `from`, chains of remaps and whole
    // 64-bit node matches (high-word mismatches, -1/-2). Not reached: the loop back-edge event
    // (60 Hz fixtures) and huge non-sign-extended counts.

    pair!(
        old_path,
        new_path,
        ssx3_ee::s14::f_003d3c90__generated,
        a_path_remap_node
    );

    #[test]
    fn path_remap_node_boundary() {
        const PR_TABLE: u32 = FX + 0x1000;
        const PR_WORDS: u32 = FX + 0x2000;
        const PR_INDEX: u32 = FX + 0x4000;
        const PR_RANGES: u32 = FX + 0x5000;

        fakes::boundary_mapped(
            old_path,
            new_path,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PATH);
                put32(c, PATH_PLAYER_SLOT, PR_TABLE);
                fill(c, &mut r, PR_TABLE, 0x60 / 4);
                put32(c, PR_TABLE + PATH_PLAYER_WORDS, PR_WORDS);
                put32(c, PR_TABLE + PATH_PLAYER_INDEX, PR_INDEX);
                put32(c, PR_TABLE + PATH_PLAYER_RANGES, PR_RANGES);
                fill(c, &mut r, PR_INDEX, 0x200 / 4);
                fill(c, &mut r, PR_WORDS, 0x2000 / 4);
                let id_low = r.next_u32() % 64;
                let word = r.next_u32() % 0x100;
                c.bus.write16(PR_INDEX + 2 * id_low, word as u16);
                let k = (seed % 4) as u8;
                c.bus.write8(PR_WORDS + 4 * word + 4, k);
                for i in 0..0x300u32 {
                    let from = match r.next_u32() % 8 {
                        0 => 0xffffu32,
                        1 => 0xfffe,
                        _ => r.next_u32() % 6,
                    };
                    let to = if r.next_u32() % 4 == 0 {
                        r.next_u32() & 0xffff
                    } else {
                        r.next_u32() % 6
                    };
                    c.bus.write32(PR_WORDS + 4 * (0x200 + i), (from << 16) | to);
                }
                let mut at = 0x200u32 + r.next_u32() % 32;
                for i in 0..4u32 {
                    put32(c, PR_RANGES + 4 * i, at);
                    at = match r.next_u32() % 6 {
                        0 => at,
                        1 => at.saturating_sub(3),
                        _ => at + 1 + r.next_u32() % 12,
                    };
                }
                let id_full: u64 = match seed % 5 {
                    0 => sx(0x8000_0000 | r.next_u32()),
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => (0x0000_0001u64 << 32) | id_low as u64,
                    _ => id_low as u64,
                };
                let node: u64 = match seed % 6 {
                    0 => (r.next_u32() % 6) as u64,
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => sx(0xffff_fffe),
                    3 => ((r.next_u32() % 6) as u64) | (1u64 << 32),
                    4 => sx(0x8000_0000 | (r.next_u32() % 6)),
                    _ => (r.next_u32() % 6) as u64,
                };
                put64(c, RESULT, 0);
                c.g[A0][0] = id_full;
                c.g[A1][0] = node;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- log. ----------------------------------------------------------------------------------
    // Branches reached: all four `_LIB_VERSION` modes against +0, -0, negative, NaN, +inf, -inf,
    // positive normal and subnormal inputs: IEEE early return, NaN and positive early returns,
    // SVID `-HUGE` vs `0 - HUGE_VAL`, SING vs DOMAIN exception types, POSIX direct errno vs
    // `matherr` decline -> EDOM, real soft-float helpers and errno pointer from the ELF image.

    pair!(
        old_log,
        new_log,
        ssx3_ee::s15::f_0040d610__generated,
        a_libm_log
    );

    #[test]
    fn libm_log_boundary() {
        fakes::boundary_mapped(
            old_log,
            new_log,
            128,
            &|c, seed| {
                elf_image(c);
                let mut r = prepare(c, seed, ENTRY_LOG);
                let version = [u32::MAX, 0, 1, 2][(seed % 4) as usize];
                c.bus.write32(LOG_LIB_VERSION, version);
                let x: f64 = match (seed / 4) % 8 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => -(1.0 + (r.next_u32() % 1000) as f64),
                    3 => f64::NAN,
                    4 => f64::INFINITY,
                    5 => f64::NEG_INFINITY,
                    6 => (r.next_u32() % 100_000) as f64 / 7.0 + 1e-9,
                    _ => f64::from_bits(r.next_u32() as u64),
                };
                c.g[A0][0] = x.to_bits();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ComputerActorRider_RollSkipTricks / RollUberTrick / RollFittedTrick. -----------------
    // Branches reached: chance 0, exact multiples (ties), 1 and edge floats; random remainders
    // 0, 1, 50, 99 and random with non-zero high words ignored by `divu`; both comparisons true
    // and false; for uber tricks ability flags locked/unlocked and track `0xe`, other tracks and
    // a non-canonical high-word `0xe`, whole forwarded audio/track lanes, and the roll or early
    // zero returns. Not reached: the halving arm of `roll_to_float` (remainder is below 100).

    fn chance_bits(r: &mut Rng, seed: u32) -> u32 {
        match seed % 8 {
            0 => 0.0f32.to_bits(),
            1 => 1.0f32.to_bits(),
            2 => 0.5f32.to_bits(),
            3 => 0.25f32.to_bits(),
            4 => 0.99f32.to_bits(),
            5 => (-0.0f32).to_bits(),
            6 => r.edge_f32(),
            _ => ((r.next_u32() % 1001) as f32 / 1000.0).to_bits(),
        }
    }

    fn seed_roll(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let me = FX + 0x2000;
        fill(c, r, me, 0xe00 / 4);
        put32(c, me + CAR_TRICK_SKILL, chance_bits(r, seed));
        let rem = [0u32, 1, 25, 50, 75, 99, seed % 100][((seed / 2) % 7) as usize];
        let q = r.next_u32() % 100_000;
        let low = q.wrapping_mul(100).wrapping_add(rem);
        put64(c, CFG_RAND_RET, high_bits(r, seed / 3) | low as u64);
        put64(c, RESULT, 0);
        c.g[A0][0] = high_bits(r, seed) | me as u64;
    }

    pair!(
        old_skip,
        new_skip,
        ssx3_ee::s00::f_0010c1d0__generated,
        a_computer_actor_rider_roll_skip_tricks
    );

    #[test]
    fn computer_actor_rider_roll_skip_tricks_boundary() {
        fakes::boundary(old_skip, new_skip, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SKIP);
            seed_roll(c, &mut r, seed);
        });
    }

    pair!(
        old_uber,
        new_uber,
        ssx3_ee::s00::f_0010c258__generated,
        a_computer_actor_rider_roll_uber_trick
    );

    #[test]
    fn computer_actor_rider_roll_uber_trick_boundary() {
        fakes::boundary(old_uber, new_uber, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UBER);
            seed_roll(c, &mut r, seed);
            let me = FX + 0x2000;
            let rider = FX + 0x4000;
            put32(c, me + CAR_RIDER, rider);
            let unlocked = seed % 4 != 0;
            let flags = (r.next_u32() & !1) | (unlocked as u32);
            put32(c, rider + CAR_RIDER_ABILITY_FLAGS, flags);
            put64(
                c,
                CFG_BE_RET,
                high_bits(&mut r, seed / 2) | (FX + 0x5000) as u64,
            );
            put64(
                c,
                CFG_IFACE_RET,
                high_bits(&mut r, seed / 3) | (FX + 0x5100) as u64,
            );
            let track = match (seed / 5) % 4 {
                0 => 0xeu64,
                1 => 0x0000_0001_0000_000eu64,
                2 => (r.next_u32() % 0x20) as u64,
                _ => 0xeu64 | full64(&mut r) & 0xffff_ffff_0000_0000,
            };
            put64(c, CFG_TRACK_RET, track);
        });
    }

    pair!(
        old_fitted,
        new_fitted,
        ssx3_ee::s00::f_0010c320__generated,
        a_computer_actor_rider_roll_fitted_trick
    );

    #[test]
    fn computer_actor_rider_roll_fitted_trick_boundary() {
        fakes::boundary(old_fitted, new_fitted, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FITTED);
            seed_roll(c, &mut r, seed);
        });
    }
}

/// `StreamFile_QueueRange` against the generated body (n47), the old side's `StreamFile_Validate`
/// folded, `strncpy` running for real on both sides and every other callee faked (compared by
/// arguments; `StreamFile_AllocRequest` answers a request or 0 through the test map).
///
/// Branches reached: null handle; a block without the signature; a high-bit handle; no free
/// request (0, nothing else called); request taken with a short or a 255+ character name; the
/// stream idle (marked busy, next request started at the urgent priority when the flag is set,
/// else the normal one) and already busy (mutex taken and released, nothing started).
#[cfg(all(test, feature = "ee-reference"))]
mod queue_range_tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// Gate word, magic and fixture block (inside `DATA + 0x174_0000 .. + 0x178_0000`).
    const GATE: u32 = DATA + 0x4e90;
    const MAGIC: u32 = 0x5e47_f203;
    const Q: u32 = DATA + 0x174_0000 + 0x3_4000;
    const ENTRY: u32 = 0x003e_0c88;
    const STREAM: u32 = Q;
    const CHANNEL: u32 = Q + 0x400;
    const REQUEST: u32 = Q + 0x1000;
    const NAME: u32 = Q + 0x1400;
    const ALLOC_ANSWER: u32 = Q + 0x1800;
    const RESULT: u32 = Q + 0x1810;
    const SIGNATURE: u32 = 0x4d52_5453;

    macro_rules! queue_fakes {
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
                            addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    queue_fakes! {
        fake_validate s14 OVERRIDE_003DFBD0 f_003dfbd0__generated |c| fakes::fold(c, ssx3_ee::s14::f_003dfbd0__generated);
        fake_alloc s14 OVERRIDE_003DFCD8 f_003dfcd8__generated |c| {
            fakes::fake_call(c, 0x003d_fcd8);
            c.g[V0][0] = c.bus.read32(ALLOC_ANSWER) as u64;
        };
        fake_enqueue s14 OVERRIDE_003DFD58 f_003dfd58__generated |c| fakes::fake_call(c, 0x003d_fd58);
        fake_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| fakes::fake_call(c, 0x003e_5700);
        fake_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| fakes::fake_call(c, 0x003e_5760);
        fake_start_next s14 OVERRIDE_003E0270 f_003e0270__generated |c| fakes::fake_call(c, 0x003e_0270);
    }

    /// `StreamFile_AllocRequest` answers what the fixture says (a request or 0).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x003d_fcd8 {
            let answer = c.bus.read32(ALLOC_ANSWER) as u64;
            Map::AsWith(*r, answer)
        } else {
            Map::Keep
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, 0x5e47_f203_0000, 0);
        c.pc = ENTRY;
        arm(c);
        c.bus.write32(STREAM, SIGNATURE);
        c.bus.write32(STREAM + SF_MUTEX, r.next_u32());
        let state = if seed % 3 == 0 {
            0
        } else {
            1 + r.next_u32() % 2
        };
        c.bus.write32(STREAM + SF_READ_STATE, state);
        c.bus.write32(STREAM + SF_PRIORITY, 1 + r.next_u32() % 100);
        c.bus
            .write32(STREAM + SF_URGENT_PRIORITY, 101 + r.next_u32() % 100);
        c.bus.write32(STREAM + SF_URGENT, r.next_u32() % 2);
        c.bus.write32(CHANNEL, STREAM);
        // The request: an id the call hands back and random bytes the call overwrites.
        for i in 0..0x120 / 4 {
            c.bus.write32(REQUEST + 4 * i, r.next_u32());
        }
        // The old body leaves the byte after a name that fills the field.
        c.bus.write8(REQUEST + REQ_NAME + REQ_NAME_BYTES, 0);
        c.bus
            .write32(ALLOC_ANSWER, if seed % 7 == 5 { 0 } else { REQUEST });
        // The name: 0 to 299 non-zero characters, then a terminator.
        let len = [0, 1, 7, 100, 254, 255, 256, 299][r.next_u32() as usize % 8];
        for i in 0..len {
            c.bus.write8(NAME + i, 0x41 + (r.next_u32() % 26) as u8);
        }
        c.bus.write8(NAME + len, 0);
        let handle = match seed % 11 {
            3 => 0,
            6 => {
                c.bus.write32(STREAM, r.next_u32() | 1);
                CHANNEL as u64
            }
            9 => CHANNEL as u64 | 1 << 40,
            _ => CHANNEL as u64,
        };
        c.g[A0][0] = handle;
        c.g[A1][0] = sx(NAME);
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s14::f_003e0c88__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new(c: &mut Cpu) {
        a_stream_file_queue_range(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// A name that fills the request's field ends there.
    #[test]
    fn a_long_name_is_ended() {
        let mut c = crate::difftest::fresh();
        setup(&mut c, 0);
        for i in 0..300 {
            c.bus.write8(NAME + i, b'a');
        }
        c.bus.write8(NAME + 300, 0);
        let end = REQUEST + REQ_NAME + REQ_NAME_BYTES;
        c.bus.write8(end, b'z');
        a_stream_file_queue_range(&mut c);
        assert_eq!([c.bus.read8(end - 1), c.bus.read8(end)], [b'a', 0]);
    }

    #[test]
    fn stream_file_queue_range_boundary() {
        fakes::boundary_mapped(old, new, 260, &setup, map, &[]);
    }
}

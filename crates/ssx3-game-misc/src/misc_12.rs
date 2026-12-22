//! `misc_12` (`misc`), native (cluster n32, list `list-n32-misc-misc-12`): the three
//! world-script commands (make dead node, start object loop, particle control), the stream
//! request/queue helpers, the random-trick roll, `isnan`, CRT `frame_dummy`, and the comm
//! system lifecycle/channel methods, in list order.
//!
//! Guest objects, script defaults, result blocks, stream files and comm-system globals stay in
//! guest RAM at their real layouts, reached through the named offsets below. Calls into code
//! that is still register-level go through [`call_full`] (whole 64-bit argument lanes and whole
//! 64-bit `v0` results) by address, so the call logs match the old bodies'. The script commands'
//! parameter blocks are owned by Rust values; the old `EA_MemCopy` call is kept for the call log
//! in a scratch frame of the old size, but its destination is never read back. A block lent to
//! `checkActiveNode` or `WorldObjFactory_DeadNode` is filled by the typed code itself in a
//! fresh single-call stack buffer. The comm-system ctor's fixed clear/fill loops stay exact
//! (the loop re-reads the pool pointer each iteration); the virtual channel slots use the real
//! `cDSockChannel` vtable implementations' addresses in the fixtures.
//!
//! Floats: only `ComputerActorRider_RollRandomTrick` does arithmetic (`mul_s`, `add_s`,
//! `cvt.s.w` and `c.lt.s`), through [`FpuF32`] in the old operation order. Not reproduced on
//! purpose: cycle charges, guest stack frames and saved registers (apart from the typed-owned
//! scratch frames), event back-edge delivery timing (native code charges no cycles, so the
//! 60 Hz fixtures never make an event due), FPU leftovers other than the latency callee's `f0`,
//! and stale argument registers for callees that ignore them. Kernel services: none.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy
//! `StreamFile_Validate` (0x003dfbd0) through its two out-pointers and read back; the typed
//! bodies and boundary tests are kept below in `held`/`tests` for the record):
//! - `StreamFile_GetChannelBytes` (0x003e14c8): `StreamFile_Validate` writes the 4-byte header
//!   pointer at `frame+0x00..frame+0x03` and the 4-byte handle pointer at `frame+0x04..frame+0x07`
//!   (`a1 = frame`, `a2 = frame | 4`); the body reads the handle (`frame+0x04..frame+0x07`) and
//!   loads `handle+8`. Exact frontier: `frame+0x00..frame+0x07` (the header word at
//!   `frame+0x00..frame+0x03` is written but not read).
//! - `StreamFile_IsIdle` (0x003e1530): the same two outputs; the body reads the header
//!   (`frame+0x00..frame+0x03`, `header+0x38`) and the handle (`frame+0x04..frame+0x07`,
//!   `handle+8`). Exact frontier: `frame+0x00..frame+0x07`.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const WOF_ATTACH_MODIFIER: u32 = 0x002f_ae38;
const WOF_DEAD_NODE: u32 = 0x002f_c2c0;
const SSX_AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_START_OBJECT_LOOP: u32 = 0x0029_7950;
const MODIFIER_BLOCK_RESET_PARTICLES: u32 = 0x0035_3228;
const MODIFIER_BLOCK_REMOVE_DEAD_PARTICLES: u32 = 0x0035_3278;
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
const RAND_NEXT_GAME: u32 = 0x0031_7810;
const FRAME_REGISTER_TABLE: u32 = 0x0041_4728;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEMSET: u32 = 0x003e_6448;
const EA_MUTEX_INIT: u32 = 0x003e_5698;
const EA_MUTEX_DESTROY: u32 = 0x003e_56e0;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const NET_CONN_STARTUP: u32 = 0x003f_3b18;
const C_COMM_SYSTEM_CTOR: u32 = 0x0025_58c0;
const C_COMM_SYSTEM_DTOR: u32 = 0x0025_59b0;
const C_DSOCK_CHANNEL_CTOR: u32 = 0x0025_6698;
const C_DSOCK_CHANNEL_LISTEN: u32 = 0x0025_6860;
const C_DSOCK_CHANNEL_CONNECT: u32 = 0x0025_68f8;

// --- Guest data and named offsets. -------------------------------------------------------------

/// The shared script "nil" result (`luno_gLunoNil`, 12 bytes).
const SCRIPT_RESULT: u32 = 0x004c_9098;

/// `WScriptFn_MakeDeadNode`: static defaults (3 words, tag byte at `+8`), guard (`gp + 0x24f4`),
/// parameter kinds (`gp + 0xb10`), world directory (`gp + 0x16c8`), world (`gp + 0xce8`), the
/// world's default object (`+0x290`) and an instance's active node (`+0xc`).
const DEAD_DEFAULTS: u32 = 0x004f_b500;
const DEAD_DEFAULTS_TAG: u32 = 8;
const DEAD_GUARD_GP: u32 = 0x24f4;
const DEAD_KINDS_GP: u32 = 0xb10;
const DEAD_TABLES_GP: u32 = 0x16c8;
const DEAD_WORLD_GP: u32 = 0xce8;
const WORLD_DEFAULT_OBJECT: u32 = 0x290;
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const DEAD_ATTACH_TYPE: u64 = 6;
const DEAD_BLOCK_WORDS: usize = 3;
const DEAD_FRAME: u32 = 0x80;

/// `WScriptFn_StartObjectLoop`: static defaults (4 words, tag byte at `+0xc`), guard
/// (`gp + 0x2578`), declared parameter kinds (`0x0044_6550`), world tables and default object.
const SOL_DEFAULTS: u32 = 0x004f_bb18;
const SOL_DEFAULTS_TAG: u32 = 0x0c;
const SOL_GUARD_GP: u32 = 0x2578;
const SOL_PARAM_KINDS: u32 = 0x0044_6550;
const SOL_TABLES_GP: u32 = 0x16c8;
const SOL_WORLD_GP: u32 = 0xce8;
const SOL_BLOCK_WORDS: usize = 4;
const SOL_FRAME: u32 = 0x70;

/// `WScriptFn_ParticleControl`: static defaults (3 words, tag byte at `+8`), guard
/// (`gp + 0x2644`), declared parameter kinds (`gp + 0xbd8`), world tables, an object's model
/// (`+0xc`), the model's modifiers (`+0x1c`) and the model vtable's "has particles" slot.
const PC_DEFAULTS: u32 = 0x004f_bc30;
const PC_DEFAULTS_TAG: u32 = 8;
const PC_GUARD_GP: u32 = 0x2644;
const PC_KINDS_GP: u32 = 0xbd8;
const PC_TABLES_GP: u32 = 0x16c8;
const PC_WORLD_GP: u32 = 0xce8;
const PC_OBJECT_MODEL: u32 = 0x0c;
const PC_MODEL_MODIFIERS: u32 = 0x1c;
const PC_VT_HAS_PARTICLES: u32 = 0x80;
const PC_BLOCK_WORDS: usize = 3;
const PC_FRAME: u32 = 0x70;

/// Script argument entry: `{slot, value, -, kind}` (16 bytes), declared kind 2 = float.
const SCRIPT_ARG_STRIDE: u32 = 0x10;
const SCRIPT_ARG_TYPE: u32 = 0x0c;
const SCRIPT_KIND_FLOAT: u32 = 2;

/// Stream file and request fields.
const STREAM_MUTEX: u32 = 0x04;
const STREAM_HEAD: u32 = 0x5c;
const STREAM_CURRENT: u32 = 0x60;
const STREAM_TAIL: u32 = 0x64;
const STREAM_FREE: u32 = 0x68;
const REQUEST_STATE: u32 = 0x04;
const REQUEST_PREV: u32 = 0x08;
const REQUEST_NEXT: u32 = 0x0c;
const REQUEST_SERIAL: u32 = 0x0051_9c18;

/// `ComputerActorRider_RollRandomTrick`: the trick skill (`self + 0xdfc`) and 40.0f / 60.0f.
const CAR_TRICK_SKILL: u32 = 0x0dfc;
const CAR_FORTY: u32 = 0x4220_0000;
const CAR_SIXTY: u32 = 0x4270_0000;

/// `frame_dummy` arguments.
const FRAME_TABLE: u32 = 0x0043_ce00;
const FRAME_OBJECT: u32 = 0x004a_5d48;

/// Comm-system fields and constants.
const COMM_MUTEX: u32 = 0x04;
const COMM_POOL: u32 = 0x14;
const COMM_POOL_BASE: u32 = 0x18;
const COMM_END: u32 = 0x1c;
const COMM_STATE: u32 = 0x20;
const COMM_FIELDS24: u32 = 0x24;
const COMM_FIELDS28: u32 = 0x28;
const COMM_FIELDS2C: u32 = 0x2c;
const COMM_FIELDS30: u32 = 0x30;
const COMM_GLOBAL_GP: u32 = 0x238;
const COMM_OTHER_GLOBAL_GP: u32 = 0x234;
const COMM_POOL_BYTES: u32 = 0xfc00;
const COMM_ALLOC_SIZE: u32 = 0xfc00;
const COMM_SYSTEM_SIZE: u32 = 0x34;
const COMM_SYSTEM_TAG: u64 = 0x0048_0300;
const COMM_CHANNEL_SIZE: u32 = 0x20;
const COMM_CHANNEL_TAG: u64 = 0x0048_0350;
const COMM_NET_NAME: u32 = 0x0048_0320;
const COMM_POOL_ENTRY: u32 = 0xfc;
/// Channel object: its vtable at `+0x8`, close/disconnect slot `0x10`, dtor slot `0x8`,
/// connected slot `0x20`, latency slot `0x28`.
const CHANNEL_VTABLE: u32 = 0x08;
const CHANNEL_FIRST_WORD: u32 = 0x00;
const VT_CHANNEL_CLOSE: u32 = 0x10;
const VT_CHANNEL_DTOR: u32 = 0x08;
const VT_CHANNEL_CONNECTED: u32 = 0x20;
const VT_CHANNEL_LATENCY: u32 = 0x28;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal completion (an
/// unwinding callee leaves the old frame lowered, as the generated body does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = sx((saved as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = saved;
    }
    r
}

/// Resolve a world-cache handle through `gp + table_gp`: table pointer, set list at `+8`,
/// section by the low byte, entries at `+0x1c`, entry by the rest; object = `(entry >> 8) << 2`
/// (sign-extended), or 0 when a part is empty.
fn resolve_handle(c: &mut Cpu, gp: u32, table_gp: u32, id: u32) -> u64 {
    let dir = c.lw(gp.wrapping_add(table_gp)) as u32;
    let sections = c.lw(dir) as u32;
    let table = c.lw(sections.wrapping_add(8)) as u32;
    let section = c.lw(table.wrapping_add((id & 0xff).wrapping_shl(2))) as u32;
    if section == 0 {
        return 0;
    }
    let entries = c.lw(section.wrapping_add(0x1c)) as u32;
    let entry = c.lw(entries.wrapping_add((id >> 8).wrapping_shl(2))) as u32;
    let index = entry >> 8;
    if index == 0 {
        0
    } else {
        sx(index.wrapping_shl(2))
    }
}

/// The world's own object (`world = *(gp + world_gp)`, field `self_off`), sign-extended.
fn default_object(c: &mut Cpu, gp: u32, world_gp: u32, self_off: u32) -> u64 {
    let world = c.lw(gp.wrapping_add(world_gp)) as u32;
    c.lw(world.wrapping_add(self_off))
}

/// Apply a script argument list to `block`: 16-byte entries `{slot, value, -, kind}`, declared
/// kinds at `kinds[slot]`; an int given for a declared float slot is converted with `cvt.s.w`.
/// Whole signed 64-bit count gating and 32-bit sign-extended decrement match the old loop.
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
            if slot as usize >= block.len() {
                (c.hooks.fatal)(c, at, what);
                return Err(Unwound);
            }
            let declared = c.lw(kinds.wrapping_add(slot.wrapping_shl(2))) as u32;
            let raw = c.lw(p.wrapping_add(4)) as u32;
            let value = if given != declared && declared == SCRIPT_KIND_FLOAT {
                FpuF32::from_i32(raw as i32).0
            } else {
                raw
            };
            block[slot as usize] = value;
            remaining = sx((remaining as u32).wrapping_sub(1));
            p = p.wrapping_add(SCRIPT_ARG_STRIDE);
            if remaining == 0 {
                break;
            }
        }
    }
    Ok(())
}

/// Copy the 12-byte static script result at [`SCRIPT_RESULT`] to `dst` with the old unaligned
/// `ldl`/`ldr`, `lw`, `sdl`/`sdr`, `sw` sequence.
fn copy_script_result(c: &mut Cpu, dst: u32) {
    let head = Addr(SCRIPT_RESULT).read_u64_unaligned(c);
    let tail = c.lw(SCRIPT_RESULT.wrapping_add(8));
    Addr(dst).write_u64_unaligned(c, head);
    c.sw(dst.wrapping_add(8), tail);
}

// --- WScriptFn_MakeDeadNode (0x002fc420). -----------------------------------------------------

/// `Result WScriptFn_MakeDeadNode(Param* params, int count)` (0x2fc420; hidden result slot in
/// a0, count in a1, params in a2): fill a 3-word dead-node parameter block from the static
/// defaults and the arguments (ints for float slots converted), look the object id up (-1: the
/// world's default object), and unless the object's active node already takes a kind-6
/// modifier for the block, pass it to `WorldObjFactory_DeadNode`. Returns the factory's result
/// through the hidden slot.
pub fn wscript_fn_make_dead_node(
    c: &mut Cpu,
    result_full: u64,
    count_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(DEAD_GUARD_GP)) == 0 {
        let d = DEAD_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(DEAD_DEFAULTS_TAG));
        c.sw(d, 0xffff_ffff);
        c.sb(d.wrapping_add(DEAD_DEFAULTS_TAG), tag);
        c.sw(gp.wrapping_add(DEAD_GUARD_GP), 1);
        c.sw(d.wrapping_add(4), 0);
    }
    with_stack(c, DEAD_FRAME, |c, frame| -> R<u64> {
        let block_ptr = frame.wrapping_add(0x10);
        c.sw(block_ptr, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [block_ptr as u64, DEAD_DEFAULTS as u64, 0x0c, 0, 0, 0, 0, 0],
        )?;
        let mut block = [0u32; DEAD_BLOCK_WORDS];
        for (i, w) in block.iter_mut().enumerate() {
            *w = c.lw(DEAD_DEFAULTS.wrapping_add(4 * i as u32)) as u32;
        }
        apply_script_args(
            c,
            &mut block,
            count_full,
            params,
            gp.wrapping_add(DEAD_KINDS_GP),
            0x002f_c420,
            "WScriptFn_MakeDeadNode: argument slot out of range",
        )?;
        let id = block[0];
        let obj_full = if id == u32::MAX {
            default_object(c, gp, DEAD_WORLD_GP, WORLD_DEFAULT_OBJECT)
        } else {
            resolve_handle(c, gp, DEAD_TABLES_GP, id)
        };
        if obj_full != 0 {
            let obj = obj_full as u32;
            let node_full = c.lw(obj.wrapping_add(INSTANCE_ACTIVE_NODE));
            let mut kill = true;
            if node_full != 0 {
                for (i, w) in block.iter().enumerate() {
                    c.sw(block_ptr.wrapping_add(4 * i as u32), *w as u64);
                }
                let res = call_full(
                    c,
                    WOF_ATTACH_MODIFIER,
                    [node_full, DEAD_ATTACH_TYPE, block_ptr as u64, 0, 0, 0, 0, 0],
                )?;
                kill = res == 0;
            }
            if kill {
                for (i, w) in block.iter().enumerate() {
                    c.sw(block_ptr.wrapping_add(4 * i as u32), *w as u64);
                }
                call_full(
                    c,
                    WOF_DEAD_NODE,
                    [obj_full, block_ptr as u64, 0, 0, 0, 0, 0, 0],
                )?;
            }
        }
        copy_script_result(c, result_full as u32);
        Ok(result_full)
    })
}

// --- WScriptFn_StartObjectLoop (0x003000a8). --------------------------------------------------

/// `Result WScriptFn_StartObjectLoop(Param* params, int count)` (0x3000a8; hidden result slot in
/// a0, count in a1, params in a2): fill a 4-word object-loop parameter block from the static
/// defaults and arguments, look the object up (-1: the world's default object), and when found
/// start the looping sound (`StartObjectLoop(GetInstance(), obj, sound, arg)`). Returns the
/// shared script result through the hidden slot.
pub fn wscript_fn_start_object_loop(
    c: &mut Cpu,
    result_full: u64,
    count_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(SOL_GUARD_GP)) == 0 {
        let d = SOL_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(SOL_DEFAULTS_TAG));
        c.sw(d, 0xffff_ffff);
        c.sb(d.wrapping_add(SOL_DEFAULTS_TAG), tag);
        c.sw(d.wrapping_add(4), 0xffff_ffff);
        c.sw(d.wrapping_add(8), 0xffff_ffff);
        c.sw(gp.wrapping_add(SOL_GUARD_GP), 1);
    }
    with_stack(c, SOL_FRAME, |c, frame| -> R<u64> {
        let block_ptr = frame.wrapping_add(0x10);
        c.sw(block_ptr, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [block_ptr as u64, SOL_DEFAULTS as u64, 0x10, 0, 0, 0, 0, 0],
        )?;
        let mut block = [0u32; SOL_BLOCK_WORDS];
        for (i, w) in block.iter_mut().enumerate() {
            *w = c.lw(SOL_DEFAULTS.wrapping_add(4 * i as u32)) as u32;
        }
        apply_script_args(
            c,
            &mut block,
            count_full,
            params,
            SOL_PARAM_KINDS,
            0x0030_00a8,
            "WScriptFn_StartObjectLoop: argument slot out of range",
        )?;
        let id = block[0];
        let obj_full = if id == u32::MAX {
            default_object(c, gp, SOL_WORLD_GP, WORLD_DEFAULT_OBJECT)
        } else {
            resolve_handle(c, gp, SOL_TABLES_GP, id)
        };
        if obj_full != 0 {
            let inst_full = call_full(c, SSX_AUDIO_GET_INSTANCE, [0; 8])?;
            call_full(
                c,
                SSX_AUDIO_START_OBJECT_LOOP,
                [inst_full, obj_full, sx(block[1]), sx(block[2]), 0, 0, 0, 0],
            )?;
        }
        copy_script_result(c, result_full as u32);
        Ok(result_full)
    })
}

// --- WScriptFn_ParticleControl (0x00302490). --------------------------------------------------

/// `WScriptResult WScriptFn_ParticleControl(int argc, WScriptArg* args)` (0x302490, hidden
/// result slot in a0): fill a 3-word block from the static defaults and arguments, resolve the
/// handle (-1: the world's default object), then if the object's model answers its `+0x80`
/// virtual check, reset (mode 0) or prune (mode 1) the model's modifier block. Returns the
/// shared script result through the hidden slot.
pub fn wscript_fn_particle_control(
    c: &mut Cpu,
    result_full: u64,
    count_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(PC_GUARD_GP)) == 0 {
        let d = PC_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(PC_DEFAULTS_TAG));
        c.sw(d, 0xffff_ffff);
        c.sb(d.wrapping_add(PC_DEFAULTS_TAG), tag);
        c.sw(d.wrapping_add(4), 0xffff_ffff);
        c.sw(gp.wrapping_add(PC_GUARD_GP), 1);
    }
    with_stack(c, PC_FRAME, |c, frame| -> R<u64> {
        let block_ptr = frame.wrapping_add(0x10);
        c.sw(block_ptr, 0xffff_ffff);
        call_full(
            c,
            MEM_COPY,
            [block_ptr as u64, PC_DEFAULTS as u64, 0x0c, 0, 0, 0, 0, 0],
        )?;
        let mut block = [0u32; PC_BLOCK_WORDS];
        for (i, w) in block.iter_mut().enumerate() {
            *w = c.lw(PC_DEFAULTS.wrapping_add(4 * i as u32)) as u32;
        }
        apply_script_args(
            c,
            &mut block,
            count_full,
            params,
            gp.wrapping_add(PC_KINDS_GP),
            0x0030_2490,
            "WScriptFn_ParticleControl: argument slot out of range",
        )?;
        let id = block[0];
        let obj_full = if id == u32::MAX {
            default_object(c, gp, PC_WORLD_GP, WORLD_DEFAULT_OBJECT)
        } else {
            resolve_handle(c, gp, PC_TABLES_GP, id)
        };
        if obj_full != 0 {
            let obj = obj_full as u32;
            let mode = block[1];
            let model_full = c.lw(obj.wrapping_add(PC_OBJECT_MODEL));
            if model_full != 0 {
                let model = model_full as u32;
                let vt = c.lw(model.wrapping_add(0x0c)) as u32;
                let delta = c.lh(vt.wrapping_add(PC_VT_HAS_PARTICLES)) as u32;
                let target = c.lw(vt.wrapping_add(PC_VT_HAS_PARTICLES + 4)) as u32;
                let this_full = sx(model.wrapping_add(delta));
                let has_particles = call_full(c, target, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
                if has_particles != 0 {
                    // The old body reloads the model after the virtual call.
                    let model_after = c.lw(obj.wrapping_add(PC_OBJECT_MODEL)) as u32;
                    if mode == 0 || mode == 1 {
                        let mods_full = c.lw(model_after.wrapping_add(PC_MODEL_MODIFIERS));
                        if mods_full != 0 {
                            let call = if mode == 0 {
                                MODIFIER_BLOCK_RESET_PARTICLES
                            } else {
                                MODIFIER_BLOCK_REMOVE_DEAD_PARTICLES
                            };
                            call_full(c, call, [mods_full, 0, 0, 0, 0, 0, 0, 0])?;
                        }
                    }
                }
            }
        }
        copy_script_result(c, result_full as u32);
        Ok(result_full)
    })
}

// --- StreamFile_AllocRequest (0x003dfcd8). ----------------------------------------------------

/// `StreamFileRequest* StreamFile_AllocRequest(StreamFile* sf)` (0x3dfcd8): under the stream
/// file's mutex, pop a request off the free list, give it the next serial (`serial += 0x100`,
/// skipping 0) in its tag word preserving the low byte; returns it (whole sign-extended `v0`)
/// or 0 when empty.
pub fn stream_file_alloc_request(c: &mut Cpu, sf: u32) -> R<u64> {
    let mutex = sf.wrapping_add(STREAM_MUTEX);
    call_full(c, EA_MUTEX_LOCK, [sx(mutex), 0, 0, 0, 0, 0, 0, 0])?;
    let head_full = c.lw(sf.wrapping_add(STREAM_FREE));
    let mut ret = 0u64;
    if head_full != 0 {
        ret = head_full;
        let req = head_full as u32;
        let serial = c.lw(REQUEST_SERIAL) as u32;
        let next_full = c.lw(req.wrapping_add(REQUEST_NEXT));
        let new_serial = serial.wrapping_add(0x100);
        c.sw(sf.wrapping_add(STREAM_FREE), next_full);
        c.sw(REQUEST_SERIAL, new_serial as u64);
        if new_serial == 0 {
            c.sw(REQUEST_SERIAL, 0x100);
        }
        let serial = c.lw(REQUEST_SERIAL) as u32;
        let low = c.lbu(req) as u32;
        c.sw(req, (low | serial) as u64);
    }
    call_full(c, EA_MUTEX_UNLOCK, [sx(mutex), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(ret)
}

// --- StreamFile_EnqueueRequest (0x003dfd58). --------------------------------------------------

/// `void StreamFile_EnqueueRequest(StreamFile* sf, Request* req)` (0x3dfd58): mark the request
/// queued (state 1, no next) and append it to the stream file's doubly linked list under the
/// file's mutex; an empty list makes it head, current and tail.
pub fn stream_file_enqueue_request(c: &mut Cpu, sf: u32, req: u32) -> R<()> {
    let mutex = sf.wrapping_add(STREAM_MUTEX);
    c.sw(req.wrapping_add(REQUEST_NEXT), 0);
    c.sw(req.wrapping_add(REQUEST_STATE), 1);
    call_full(c, EA_MUTEX_LOCK, [sx(mutex), 0, 0, 0, 0, 0, 0, 0])?;
    let tail_full = c.lw(sf.wrapping_add(STREAM_TAIL));
    if tail_full != 0 {
        c.sw(req.wrapping_add(REQUEST_PREV), tail_full);
        let tail = c.lw(sf.wrapping_add(STREAM_TAIL)) as u32;
        c.sw(tail.wrapping_add(REQUEST_NEXT), req as u64);
        c.sw(sf.wrapping_add(STREAM_TAIL), req as u64);
    } else {
        c.sw(req.wrapping_add(REQUEST_PREV), 0);
        c.sw(sf.wrapping_add(STREAM_TAIL), req as u64);
        c.sw(sf.wrapping_add(STREAM_HEAD), req as u64);
        c.sw(sf.wrapping_add(STREAM_CURRENT), req as u64);
    }
    call_full(c, EA_MUTEX_UNLOCK, [sx(mutex), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- StreamFile_FreeRequest (0x003dfe18). -----------------------------------------------------

/// `void StreamFile_FreeRequest(StreamFile* file, Request* req)` (0x3dfe18): unlink `req` from
/// the file's doubly linked request list (head/tail fixes, current moved to its next neighbour
/// else previous), mark it unused and push it on the free list. Returns the old free head
/// (the live `v0` of the old body).
pub fn stream_file_free_request(c: &mut Cpu, file: u32, req_word: u64) -> u64 {
    let req = req_word as u32;
    let head = c.lw(file.wrapping_add(STREAM_HEAD));
    if req_word != head {
        let prev = c.lw(req.wrapping_add(REQUEST_PREV)) as u32;
        let next = c.lw(req.wrapping_add(REQUEST_NEXT));
        c.sw(prev.wrapping_add(REQUEST_NEXT), next);
    } else {
        let next = c.lw(req.wrapping_add(REQUEST_NEXT));
        c.sw(file.wrapping_add(STREAM_HEAD), next);
    }
    let tail = c.lw(file.wrapping_add(STREAM_TAIL));
    if req_word != tail {
        let next = c.lw(req.wrapping_add(REQUEST_NEXT)) as u32;
        let prev = c.lw(req.wrapping_add(REQUEST_PREV));
        c.sw(next.wrapping_add(REQUEST_PREV), prev);
    } else {
        let prev = c.lw(req.wrapping_add(REQUEST_PREV));
        c.sw(file.wrapping_add(STREAM_TAIL), prev);
    }
    let current = c.lw(file.wrapping_add(STREAM_CURRENT));
    if req_word != current {
        c.sw(req.wrapping_add(REQUEST_STATE), 0);
    } else {
        let next = c.lw(req.wrapping_add(REQUEST_NEXT));
        let neighbor = if next == 0 {
            c.lw(req.wrapping_add(REQUEST_PREV))
        } else {
            next
        };
        c.sw(file.wrapping_add(STREAM_CURRENT), neighbor);
        c.sw(req.wrapping_add(REQUEST_STATE), 0);
    }
    let free = c.lw(file.wrapping_add(STREAM_FREE));
    c.sw(req.wrapping_add(REQUEST_NEXT), free);
    c.sw(file.wrapping_add(STREAM_FREE), req_word);
    free
}

// --- ComputerActorRider_RollRandomTrick (0x0010c3b8). -----------------------------------------

/// `bool ComputerActorRider_RollRandomTrick(ComputerActorRider* self)` (0x10c3b8): a dice roll
/// `Rand_NextGame() % 100 < chance * 40.0f + 60.0f` (chance at `self + 0xdfc`).
pub fn computer_actor_rider_roll_random_trick(c: &mut Cpu, self_ptr: u32) -> R<u64> {
    let rand_full = call_full(c, RAND_NEXT_GAME, [0; 8])?;
    let roll = (rand_full as u32) % 100;
    let chance = FpuF32(c.bus.read32(self_ptr.wrapping_add(CAR_TRICK_SKILL)));
    let threshold = chance * FpuF32(CAR_FORTY) + FpuF32(CAR_SIXTY);
    let rolled = FpuF32::from_i32(roll as i32);
    Ok(rolled.lt(threshold) as u64)
}

// --- isnan (0x0040f840). -----------------------------------------------------------------------

/// `int isnan(double x)` (0x40f840): `((hx & 0x7fffffff) | ((lx | -lx) >> 31)) > 0x7ff00000`,
/// where `lx`/`hx` are the low and high halves of the 64-bit argument word.
pub fn isnan_bits(x: u64) -> u32 {
    let lx = x as u32;
    let hx = (x >> 32) as u32;
    let low_or_neg = lx | lx.wrapping_neg();
    let low_nz = low_or_neg >> 31;
    let magnitude = (hx & 0x7fff_ffff) | low_nz;
    0x7ff0_0000u32.wrapping_sub(magnitude) >> 31
}

// --- frame_dummy (0x001001d8). ----------------------------------------------------------------

/// `static void frame_dummy(void)` (0x1001d8): register the `.eh_frame` table with the static
/// object; returns the registration callee's whole `v0` (the old body leaves it live).
pub fn crt_frame_dummy(c: &mut Cpu) -> R<u64> {
    call_full(
        c,
        FRAME_REGISTER_TABLE,
        [FRAME_TABLE as u64, FRAME_OBJECT as u64, 0, 0, 0, 0, 0, 0],
    )
}

// --- cCommSystem_Create (0x00255860). ---------------------------------------------------------

/// `void cCommSystem_Create()` (0x255860): allocate (`0x34` bytes, tag `0x0048_0300`), construct
/// and publish the comm system behind `gp - 0x238`; returns the constructor's whole `v0`.
pub fn c_comm_system_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            COMM_SYSTEM_SIZE as u64,
            COMM_SYSTEM_TAG,
            0x2000_0000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let ctor = call_full(c, C_COMM_SYSTEM_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_sub(COMM_GLOBAL_GP), ctor);
    Ok(ctor)
}

// --- cCommSystem_Destroy (0x00255898). --------------------------------------------------------

/// `void cCommSystem_Destroy()` (0x255898): when published, destroy (`a1 = 3`) and clear the
/// comm system behind `gp - 0x238`; returns the destructor's whole `v0` (or the incoming `v0`
/// when there is none).
pub fn c_comm_system_destroy(c: &mut Cpu) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let system = c.lw(gp.wrapping_sub(COMM_GLOBAL_GP));
    if system == 0 {
        return Ok(c.g[V0][0]);
    }
    let dtor = call_full(c, C_COMM_SYSTEM_DTOR, [system, 3, 0, 0, 0, 0, 0, 0])?;
    c.sw(gp.wrapping_sub(COMM_GLOBAL_GP), 0);
    Ok(dtor)
}

// --- cCommSystem_ctor (0x002558c0). -----------------------------------------------------------

/// `cCommSystem* cCommSystem_ctor(cCommSystem* self)` (0x2558c0): initialise the mutex, clear
/// the header word, allocate and clear the `0xfc00`-byte pool, fill its fixed 255-entry free
/// pointer table, clear head/current, publish the fixed-state words and start the network.
/// Returns `self` (whole 64-bit).
pub fn c_comm_system_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let self_low = self_full as u32;
    let mutex = self_low.wrapping_add(COMM_MUTEX);
    call_full(c, EA_MUTEX_INIT, [sx(mutex), 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, EA_MEMSET, [self_full, 0, 4, 0, 0, 0, 0, 0])?;
    let alloc = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            COMM_ALLOC_SIZE as u64,
            0x0048_0310,
            0x2000_0000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(self_low.wrapping_add(COMM_POOL), alloc);
    call_full(
        c,
        EA_MEMSET,
        [alloc, 0, COMM_POOL_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    let pool = c.lw(self_low.wrapping_add(COMM_POOL));
    c.sw(self_low.wrapping_add(COMM_POOL_BASE), pool);
    let mut a2: u32 = COMM_POOL_ENTRY;
    let mut a1: u32 = 0;
    let mut a0: u32 = 0xfe;
    loop {
        let pool = c.lw(self_low.wrapping_add(COMM_POOL)) as u32;
        a0 = a0.wrapping_sub(1);
        let value = pool.wrapping_add(a2);
        let addr = pool.wrapping_add(a1);
        a2 = a2.wrapping_add(COMM_POOL_ENTRY);
        c.sw(addr, value as u64);
        let more = (a0 as i32) >= 0;
        a1 = a1.wrapping_add(COMM_POOL_ENTRY);
        if !more {
            break;
        }
    }
    // The second fixed clear loop has a zero counter: it stores one zero at self + 0.
    c.sw(self_low, 0);
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_sub(COMM_OTHER_GLOBAL_GP), 0);
    c.sw(self_low.wrapping_add(COMM_FIELDS24), 0);
    c.sw(self_low.wrapping_add(COMM_FIELDS28), 0);
    c.sw(self_low.wrapping_add(COMM_FIELDS2C), 0);
    c.sw(self_low.wrapping_add(COMM_END), 0xffff_ffff);
    c.sw(self_low.wrapping_add(COMM_STATE), 1);
    c.sw(self_low.wrapping_add(COMM_FIELDS30), 1);
    call_full(
        c,
        NET_CONN_STARTUP,
        [COMM_NET_NAME as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

// --- cCommSystem_dtor (0x002559b0). -----------------------------------------------------------

/// `void cCommSystem_dtor(cCommSystem* self, int flags)` (0x2559b0): destroy the mutex, free
/// the pool when present, clear pool/base words and, when `flags & 1`, delete `self`. Returns
/// the old live `v0` (the delete callee's result on that path, else `flags & 1`).
pub fn c_comm_system_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<u64> {
    let self_low = self_full as u32;
    let mutex = self_low.wrapping_add(COMM_MUTEX);
    call_full(c, EA_MUTEX_DESTROY, [sx(mutex), 0, 0, 0, 0, 0, 0, 0])?;
    let pool = c.lw(self_low.wrapping_add(COMM_POOL));
    let mut v = flags_full & 1;
    if pool != 0 {
        call_full(c, EA_MEM_FREE, [pool, 0, 0, 0, 0, 0, 0, 0])?;
        v = flags_full & 1;
    }
    c.sw(self_low.wrapping_add(COMM_POOL), 0);
    c.sw(self_low.wrapping_add(COMM_POOL_BASE), 0);
    if v != 0 {
        v = call_full(c, BUILTIN_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(v)
}

// --- cCommSystem_CreateChannel (0x00255bf8). --------------------------------------------------

/// `int cCommSystem_CreateChannel(char** slots, const char* addr, int port, int isListener)`
/// (0x255bf8): check slot 0 only; an occupied slot returns -1. Otherwise allocate/construct a
/// channel, listen (`isListener == 0`) or connect (`isListener != 0`) with `port & 0xffff`,
/// store the constructed channel in slot 0 and return 0.
pub fn c_comm_system_create_channel(
    c: &mut Cpu,
    slots: u32,
    addr_full: u64,
    port: u32,
    listener_full: u64,
) -> R<u64> {
    if c.lw(slots) != 0 {
        return Ok(u64::MAX);
    }
    let alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            COMM_CHANNEL_SIZE as u64,
            COMM_CHANNEL_TAG,
            0x2000_0000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let channel = call_full(c, C_DSOCK_CHANNEL_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    let port = (port & 0xffff) as u64;
    if listener_full == 0 {
        call_full(
            c,
            C_DSOCK_CHANNEL_LISTEN,
            [channel, addr_full, port, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            C_DSOCK_CHANNEL_CONNECT,
            [channel, addr_full, port, 0, 0, 0, 0, 0],
        )?;
    }
    c.sw(slots, channel);
    Ok(0)
}

// --- cCommSystem_CloseChannel (0x00255cc8). ---------------------------------------------------

/// `void cCommSystem_CloseChannel(char** base, int index)` (0x255cc8): close the indexed
/// channel: if its first word is nonzero call the vtable `+0x10` method, reload the slot and if
/// still nonzero call the vtable `+0x8` destructor with `a1 = 3`, then clear the slot. Returns
/// the old live `v0` (the last callee's result or the loaded first word).
pub fn c_comm_system_close_channel(c: &mut Cpu, base: u32, index: u32) -> R<u64> {
    let slot_ptr = base.wrapping_add(index.wrapping_shl(2));
    let obj = c.lw(slot_ptr) as u32;
    let first = c.lw(obj.wrapping_add(CHANNEL_FIRST_WORD));
    c.g[V0][0] = first;
    if first != 0 {
        let vt = c.lw(obj.wrapping_add(CHANNEL_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(VT_CHANNEL_CLOSE)) as u32;
        let target = c.lw(vt.wrapping_add(VT_CHANNEL_CLOSE + 4)) as u32;
        let this = sx(obj.wrapping_add(delta));
        call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let obj_full = c.lw(slot_ptr);
    if obj_full != 0 {
        let obj2 = obj_full as u32;
        let vt = c.lw(obj2.wrapping_add(CHANNEL_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(VT_CHANNEL_DTOR)) as u32;
        let target = c.lw(vt.wrapping_add(VT_CHANNEL_DTOR + 4)) as u32;
        let this = sx(obj2.wrapping_add(delta));
        call_full(c, target, [this, 3, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(slot_ptr, 0);
    Ok(c.g[V0][0])
}

// --- cCommSystem_IsChannelConnected (0x00255d50). ---------------------------------------------

/// `int cCommSystem_IsChannelConnected(char** base, int index)` (0x255d50): query the indexed
/// channel's vtable `+0x20` method; returns its whole `v0`.
pub fn c_comm_system_is_channel_connected(c: &mut Cpu, base: u32, index: u32) -> R<u64> {
    let slot = base.wrapping_add(index.wrapping_shl(2));
    let obj = c.lw(slot) as u32;
    let vt = c.lw(obj.wrapping_add(CHANNEL_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_CHANNEL_CONNECTED)) as u32;
    let target = c.lw(vt.wrapping_add(VT_CHANNEL_CONNECTED + 4)) as u32;
    let this = sx(obj.wrapping_add(delta));
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- cCommSystem_GetChannelLatency (0x00255d88). ----------------------------------------------

/// `float cCommSystem_GetChannelLatency(char** base, int index)` (0x255d88): query the indexed
/// channel's vtable `+0x28` method; returns its whole `v0` and leaves its float in `f0`.
pub fn c_comm_system_get_channel_latency(c: &mut Cpu, base: u32, index: u32) -> R<u64> {
    let slot = base.wrapping_add(index.wrapping_shl(2));
    let obj = c.lw(slot) as u32;
    let vt = c.lw(obj.wrapping_add(CHANNEL_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_CHANNEL_LATENCY)) as u32;
    let target = c.lw(vt.wrapping_add(VT_CHANNEL_LATENCY + 4)) as u32;
    let this = sx(obj.wrapping_add(delta));
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_wscript_fn_make_dead_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_make_dead_node(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_start_object_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_start_object_loop(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_particle_control(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_particle_control(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_stream_file_alloc_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_file_alloc_request(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_stream_file_enqueue_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_file_enqueue_request(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_stream_file_free_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = stream_file_free_request(c, arg(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_computer_actor_rider_roll_random_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_roll_random_trick(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_isnan(c: &mut Cpu) {
    let v = isnan_bits(arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_crt_frame_dummy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crt_frame_dummy(c);
    done_u64(c, ra, r);
}

fn a_c_comm_system_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_create(c);
    done_u64(c, ra, r);
}

fn a_c_comm_system_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_destroy(c);
    done_u64(c, ra, r);
}

fn a_c_comm_system_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_comm_system_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_comm_system_create_channel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_create_channel(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_c_comm_system_close_channel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_close_channel(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_c_comm_system_is_channel_connected(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_is_channel_connected(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_c_comm_system_get_channel_latency(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_comm_system_get_channel_latency(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name). The two held entries
/// (`StreamFile_GetChannelBytes`, `StreamFile_IsIdle`) are not installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_c420,
        a_wscript_fn_make_dead_node,
        "WScriptFn_MakeDeadNode",
    ),
    (
        0x0030_00a8,
        a_wscript_fn_start_object_loop,
        "WScriptFn_StartObjectLoop",
    ),
    (
        0x0030_2490,
        a_wscript_fn_particle_control,
        "WScriptFn_ParticleControl",
    ),
    (
        0x003d_fcd8,
        a_stream_file_alloc_request,
        "StreamFile_AllocRequest",
    ),
    (
        0x003d_fd58,
        a_stream_file_enqueue_request,
        "StreamFile_EnqueueRequest",
    ),
    (
        0x003d_fe18,
        a_stream_file_free_request,
        "StreamFile_FreeRequest",
    ),
    (
        0x0010_c3b8,
        a_computer_actor_rider_roll_random_trick,
        "ComputerActorRider_RollRandomTrick",
    ),
    (0x0040_f840, a_isnan, "isnan"),
    (0x0010_01d8, a_crt_frame_dummy, "frame_dummy"),
    (0x0025_5860, a_c_comm_system_create, "cCommSystem_Create"),
    (0x0025_5898, a_c_comm_system_destroy, "cCommSystem_Destroy"),
    (0x0025_58c0, a_c_comm_system_ctor, "cCommSystem_ctor"),
    (0x0025_59b0, a_c_comm_system_dtor, "cCommSystem_dtor"),
    (
        0x0025_5bf8,
        a_c_comm_system_create_channel,
        "cCommSystem_CreateChannel",
    ),
    (
        0x0025_5cc8,
        a_c_comm_system_close_channel,
        "cCommSystem_CloseChannel",
    ),
    (
        0x0025_5d50,
        a_c_comm_system_is_channel_connected,
        "cCommSystem_IsChannelConnected",
    ),
    (
        0x0025_5d88,
        a_c_comm_system_get_channel_latency,
        "cCommSystem_GetChannelLatency",
    ),
];

// --- Held typed bodies (Rule 4; test-only for the record). ------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::{call_full, with_stack, R};
    use crate::abi::arg64;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::Cpu;

    const SFILE_VALIDATE: u32 = 0x003d_fbd0;
    const SFILE_FRAME: u32 = 0x20;
    const SFILE_HEADER_READ_STATE: u32 = 0x38;
    const SFILE_HANDLE_CHANNEL_BYTES: u32 = 8;

    /// `int StreamFile_GetChannelBytes(StreamFile* file)` (0x3e14c8). Held under Rule 4:
    /// `StreamFile_Validate` writes the header/handle out-words at `frame+0x00..frame+0x07`,
    /// and the handle word at `frame+0x04..frame+0x07` is read back.
    pub(crate) fn stream_file_get_channel_bytes(c: &mut Cpu, file_full: u64) -> R<u64> {
        with_stack(c, SFILE_FRAME, |c, frame| -> R<u64> {
            let sp_full = c.g[SP][0];
            let code = call_full(
                c,
                SFILE_VALIDATE,
                [file_full, sp_full, sp_full | 4, 0, 0, 0, 0, 0],
            )?;
            if code != 0 {
                return Ok(0);
            }
            let handle = c.lw(frame.wrapping_add(4)) as u32;
            Ok(c.lw(handle.wrapping_add(SFILE_HANDLE_CHANNEL_BYTES)))
        })
    }

    pub(crate) fn a_stream_file_get_channel_bytes(c: &mut Cpu) {
        let ra = c.g[RA][0];
        if let Ok(v) = stream_file_get_channel_bytes(c, arg64(c, 0)) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    /// `bool StreamFile_IsIdle(StreamFile* file)` (0x3e1530). Held under Rule 4: the same
    /// `StreamFile_Validate` out-words at `frame+0x00..frame+0x07`; both the header
    /// (`frame+0x00..frame+0x03`) and the handle (`frame+0x04..frame+0x07`) are read back.
    pub(crate) fn stream_file_is_idle(c: &mut Cpu, file_full: u64) -> R<u64> {
        with_stack(c, SFILE_FRAME, |c, frame| -> R<u64> {
            let sp_full = c.g[SP][0];
            let code = call_full(
                c,
                SFILE_VALIDATE,
                [file_full, sp_full, sp_full | 4, 0, 0, 0, 0, 0],
            )?;
            if code != 0 {
                return Ok(0);
            }
            let header = c.lw(frame) as u32;
            if c.lw(header.wrapping_add(SFILE_HEADER_READ_STATE)) != 0 {
                return Ok(0);
            }
            let handle = c.lw(frame.wrapping_add(4)) as u32;
            let bytes = c.lw(handle.wrapping_add(SFILE_HANDLE_CHANNEL_BYTES));
            Ok((bytes == 0) as u64)
        })
    }

    pub(crate) fn a_stream_file_is_idle(c: &mut Cpu) {
        let ra = c.g[RA][0];
        if let Ok(v) = stream_file_is_idle(c, arg64(c, 0)) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::*;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_12`).
    const GATE: u32 = DATA + 0x49c0;
    const MAGIC: u32 = 0x5e32_002d;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const RESULT_F0: u32 = F + 16;

    // Config block.
    const CFG_UNWIND: u32 = F + 0x40;
    const CFG_ALLOC_RET: u32 = F + 0x48;
    const CFG_COMM_CTOR_RET: u32 = F + 0x50;
    const CFG_DSOCK_CTOR_RET: u32 = F + 0x58;
    const CFG_ATTACH_RET: u32 = F + 0x60;
    const CFG_GET_INSTANCE_RET: u32 = F + 0x68;
    const CFG_VALIDATE_RET: u32 = F + 0x70;
    const CFG_VALIDATE_HEADER: u32 = F + 0x74;
    const CFG_VALIDATE_HANDLE: u32 = F + 0x78;
    const CFG_RAND_RET: u32 = F + 0x7c;
    const CFG_FRAME_RET: u32 = F + 0x80;
    const CFG_COMM_DTOR_RET: u32 = F + 0x88;
    const CFG_FREE_RET: u32 = F + 0x90;
    const CFG_DELETE_RET: u32 = F + 0x98;
    const CFG_NET_RET: u32 = F + 0xa0;
    const CFG_DISCONNECT_RET: u32 = F + 0xa8;
    const CFG_DSOCK_DTOR_RET: u32 = F + 0xb0;
    const CFG_ISCONN_RET: u32 = F + 0xb8;
    const CFG_LATENCY_RET: u32 = F + 0xc0;
    const CFG_LATENCY_F0: u32 = F + 0xc8;
    const CFG_MUTATE_ADDR: u32 = F + 0xd0;
    const CFG_MUTATE_VAL: u32 = F + 0xd4;

    // Journals.
    const J_ATTACH: u32 = F + 0x100;
    const J_DEAD: u32 = F + 0x120;
    const J_START: u32 = F + 0x140;
    const J_RESET: u32 = F + 0x160;
    const J_REMOVE: u32 = F + 0x168;
    const J_ALLOC: u32 = F + 0x170;
    const J_OPNEW: u32 = F + 0x190;
    const J_MSET: u32 = F + 0x1b0;
    const J_FRAME: u32 = F + 0x1d0;
    const J_VALIDATE: u32 = F + 0x1e0;
    const J_MUTEX: u32 = F + 0x1e8;
    const J_DTOR: u32 = F + 0x1f0;
    const J_FREE: u32 = F + 0x200;
    const J_DELETE: u32 = F + 0x208;
    const J_NET: u32 = F + 0x210;
    const J_DISC: u32 = F + 0x218;
    const J_DSCTOR: u32 = F + 0x220;
    const J_ISCONN: u32 = F + 0x230;
    const J_LAT: u32 = F + 0x238;
    const J_CONN: u32 = F + 0x240;
    const J_LISTEN: u32 = F + 0x258;
    const J_CTOR: u32 = F + 0x270;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn cfg64(c: &mut Cpu, a: u32) -> u64 {
        c.bus.read64(a)
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_u32(c: &mut Cpu, v: u32) {
        answer(c, sx(v));
    }

    fn do_unwind(c: &mut Cpu, level: u32, v: u64) {
        c.g[V0][0] = v;
        c.pc = 0xdead_0000 | level;
    }

    fn maybe_unwind(c: &mut Cpu, level: u32, v: u64) -> bool {
        if cfg32(c, CFG_UNWIND) == level {
            do_unwind(c, level, v);
            true
        } else {
            false
        }
    }

    fn journal(c: &mut Cpu, at: u32, regs: &[usize]) {
        for (i, r) in regs.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, c.g[*r][0]);
        }
    }

    fn journal_words(c: &mut Cpu, at: u32, ptr: u32, n: u32) {
        for i in 0..n {
            let w = c.bus.read32(ptr.wrapping_add(4 * i));
            c.bus.write32(at + 4 * i, w);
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
                    $(hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_memcpy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            if maybe_unwind(c, 1, 0x7777_0001) {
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
            answer(c, sx(dst));
        };
        fake_mutex_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| {
            journal(c, J_MUTEX, &[A0]);
            if maybe_unwind(c, 1, 0x7777_0011) {
                return;
            }
            answer(c, fakes::mix(c.g[A0][0] ^ 0x1111_2222_3333_4444));
        };
        fake_mutex_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| {
            if maybe_unwind(c, 2, 0x7777_0012) {
                return;
            }
            answer(c, fakes::mix(c.g[A0][0] ^ 0x9999_8888_7777_6666));
        };
        fake_validate s14 OVERRIDE_003DFBD0 f_003dfbd0__generated |c| {
            c.bus.write64(J_VALIDATE, c.g[A0][0]);
            if maybe_unwind(c, 1, 0x7777_0021) {
                return;
            }
            let header_ptr = c.g[A1][0] as u32;
            let handle_ptr = c.g[A2][0] as u32;
            let header = cfg32(c, CFG_VALIDATE_HEADER);
            c.bus.write32(header_ptr, header);
            let handle = cfg32(c, CFG_VALIDATE_HANDLE);
            c.bus.write32(handle_ptr, handle);
            let ret = cfg32(c, CFG_VALIDATE_RET);
            answer_u32(c, ret);
        };
        fake_attach s10 OVERRIDE_002FAE38 f_002fae38__generated |c| {
            c.bus.write64(J_ATTACH, c.g[A0][0]);
            c.bus.write64(J_ATTACH + 8, c.g[A1][0]);
            journal_words(c, J_ATTACH + 0x10, c.g[A2][0] as u32, 3);
            if maybe_unwind(c, 2, 0x7777_0022) {
                return;
            }
            let ret = cfg32(c, CFG_ATTACH_RET);
            answer_u32(c, ret);
        };
        fake_dead_node s10 OVERRIDE_002FC2C0 f_002fc2c0__generated |c| {
            c.bus.write64(J_DEAD, c.g[A0][0]);
            journal_words(c, J_DEAD + 8, c.g[A1][0] as u32, 3);
            if maybe_unwind(c, 3, 0x7777_0023) {
                return;
            }
            answer(c, 0x7777_0d0d);
        };
        fake_get_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            if maybe_unwind(c, 2, 0x7777_0024) {
                return;
            }
            let ret = cfg64(c, CFG_GET_INSTANCE_RET);
            answer(c, ret);
        };
        fake_start_object_loop s08 OVERRIDE_00297950 f_00297950__generated |c| {
            journal(c, J_START, &[A0, A1, A2, A3]);
            if maybe_unwind(c, 3, 0x7777_0025) {
                return;
            }
            answer(c, 0x7777_0a0a);
        };
        fake_reset_particles s11 OVERRIDE_00353228 f_00353228__generated |c| {
            c.bus.write64(J_RESET, c.g[A0][0]);
            if maybe_unwind(c, 2, 0x7777_0026) {
                return;
            }
            answer(c, 0x7777_0b0b);
        };
        fake_remove_particles s11 OVERRIDE_00353278 f_00353278__generated |c| {
            c.bus.write64(J_REMOVE, c.g[A0][0]);
            if maybe_unwind(c, 3, 0x7777_0027) {
                return;
            }
            answer(c, 0x7777_0c0c);
        };
        fake_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            journal(c, J_ALLOC, &[A0, A1, A2, A3]);
            if maybe_unwind(c, 1, 0x7777_0031) {
                return;
            }
            let ret = cfg64(c, CFG_ALLOC_RET);
            answer(c, ret);
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            journal(c, J_OPNEW, &[A0, A1, A2, A3]);
            if maybe_unwind(c, 3, 0x7777_0032) {
                return;
            }
            let ret = cfg64(c, CFG_ALLOC_RET);
            answer(c, ret);
        };
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let full = c.g[A2][0] as i64;
            let n = if full > 0 { full as u32 } else { 0 };
            c.bus.write64(J_MSET, c.g[A0][0]);
            c.bus.write64(J_MSET + 8, c.g[A1][0]);
            c.bus.write64(J_MSET + 16, c.g[A2][0]);
            if cfg32(c, CFG_UNWIND) == 2 && n == 4 {
                do_unwind(c, 2, 0x7777_0033);
                return;
            }
            if cfg32(c, CFG_UNWIND) == 4 && n == 0xfc00 {
                do_unwind(c, 4, 0x7777_0034);
                return;
            }
            if val == 0 && (dst & 3) == 0 && (n & 3) == 0 {
                let mut a = dst;
                let end = dst.wrapping_add(n);
                while a != end {
                    c.bus.write32(a, 0);
                    a = a.wrapping_add(4);
                }
            } else {
                let mut i = 0u32;
                while i < n {
                    c.bus.write8(dst.wrapping_add(i), val);
                    i += 1;
                }
            }
            if n == 0xfc00 {
                let m = cfg32(c, CFG_MUTATE_ADDR);
                if m != 0 {
                    let v = cfg32(c, CFG_MUTATE_VAL);
                    c.bus.write32(m, v);
                }
            }
            answer(c, c.g[A0][0]);
        };
        fake_mutex_init s14 OVERRIDE_003E5698 f_003e5698__generated |c| {
            journal(c, J_MUTEX, &[A0]);
            if maybe_unwind(c, 1, 0x7777_0035) {
                return;
            }
            answer(c, 0);
        };
        fake_mutex_destroy s14 OVERRIDE_003E56E0 f_003e56e0__generated |c| {
            journal(c, J_MUTEX, &[A0]);
            if maybe_unwind(c, 1, 0x7777_0036) {
                return;
            }
            answer(c, 0);
        };
        fake_comm_dtor s06 OVERRIDE_002559B0 f_002559b0__generated |c| {
            journal(c, J_DTOR, &[A0, A1]);
            if maybe_unwind(c, 1, 0x7777_0041) {
                return;
            }
            let ret = cfg64(c, CFG_COMM_DTOR_RET);
            answer(c, ret);
        };
        fake_comm_ctor s06 OVERRIDE_002558C0 f_002558c0__generated |c| {
            journal(c, J_CTOR, &[A0]);
            if maybe_unwind(c, 2, 0x7777_0042) {
                return;
            }
            let ret = cfg64(c, CFG_COMM_CTOR_RET);
            answer(c, ret);
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            journal(c, J_FREE, &[A0]);
            if maybe_unwind(c, 2, 0x7777_0043) {
                return;
            }
            let ret = cfg64(c, CFG_FREE_RET);
            answer(c, ret);
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            journal(c, J_DELETE, &[A0]);
            if maybe_unwind(c, 3, 0x7777_0044) {
                return;
            }
            let ret = cfg64(c, CFG_DELETE_RET);
            answer(c, ret);
        };
        fake_net_startup s14 OVERRIDE_003F3B18 f_003f3b18__generated |c| {
            journal(c, J_NET, &[A0]);
            if maybe_unwind(c, 5, 0x7777_0045) {
                return;
            }
            let ret = cfg64(c, CFG_NET_RET);
            answer(c, ret);
        };
        fake_dsock_ctor s06 OVERRIDE_00256698 f_00256698__generated |c| {
            journal(c, J_DSCTOR, &[A0]);
            if maybe_unwind(c, 2, 0x7777_0052) {
                return;
            }
            let ret = cfg64(c, CFG_DSOCK_CTOR_RET);
            answer(c, ret);
        };
        fake_dsock_listen s06 OVERRIDE_00256860 f_00256860__generated |c| {
            journal(c, J_LISTEN, &[A0, A1, A2]);
            if maybe_unwind(c, 3, 0x7777_0053) {
                return;
            }
            answer(c, 0x7777_11ee);
        };
        fake_dsock_connect s06 OVERRIDE_002568F8 f_002568f8__generated |c| {
            journal(c, J_CONN, &[A0, A1, A2]);
            if maybe_unwind(c, 3, 0x7777_0054) {
                return;
            }
            answer(c, 0x7777_11cc);
        };
        fake_disconnect s06 OVERRIDE_00256998 f_00256998__generated |c| {
            c.bus.write64(J_DISC, c.g[A0][0]);
            if maybe_unwind(c, 1, 0x7777_0061) {
                return;
            }
            let m = cfg32(c, CFG_MUTATE_ADDR);
            if m != 0 {
                let v = cfg32(c, CFG_MUTATE_VAL);
                c.bus.write32(m, v);
            }
            let ret = cfg64(c, CFG_DISCONNECT_RET);
            answer(c, ret);
        };
        fake_dsock_dtor s06 OVERRIDE_002566E8 f_002566e8__generated |c| {
            journal(c, J_DSCTOR, &[A0, A1]);
            if maybe_unwind(c, 2, 0x7777_0062) {
                return;
            }
            let ret = cfg64(c, CFG_DSOCK_DTOR_RET);
            answer(c, ret);
        };
        fake_is_connected s07 OVERRIDE_00267E00 f_00267e00__generated |c| {
            c.bus.write64(J_ISCONN, c.g[A0][0]);
            if maybe_unwind(c, 1, 0x7777_0063) {
                return;
            }
            let ret = cfg64(c, CFG_ISCONN_RET);
            answer(c, ret);
        };
        fake_get_latency s06 OVERRIDE_00256BA8 f_00256ba8__generated |c| {
            c.bus.write64(J_LAT, c.g[A0][0]);
            c.f[0] = cfg32(c, CFG_LATENCY_F0);
            if maybe_unwind(c, 1, 0x7777_0064) {
                return;
            }
            let ret = cfg64(c, CFG_LATENCY_RET);
            answer(c, ret);
        };
        fake_rand_next_game s10 OVERRIDE_00317810 f_00317810__generated |c| {
            if maybe_unwind(c, 1, 0x7777_0071) {
                return;
            }
            let ret = cfg32(c, CFG_RAND_RET);
            answer_u32(c, ret);
        };
        fake_frame_register s15 OVERRIDE_00414728 f_00414728__generated |c| {
            journal(c, J_FRAME, &[A0, A1]);
            if maybe_unwind(c, 1, 0x7777_0081) {
                return;
            }
            let ret = cfg64(c, CFG_FRAME_RET);
            answer(c, ret);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(RESULT_F0, 0);
        arm(c);
        r
    }

    fn record(c: &mut Cpu) {
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                record(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                record(c);
            }
        };
    }

    const IDS: [u32; 6] = [
        u32::MAX,
        1,            // section 1, entry 0 -> obj0
        1 << 8,       // section 0, entry 1 -> obj1
        2 << 8,       // entry 2 -> empty
        3 << 8,       // section 0, entry 3 -> obj3
        (1 << 8) | 3, // section 3 missing
    ];

    fn setup_lookup(c: &mut Cpu, base: u32, table_gp: u32, world_gp: u32) -> [u32; 4] {
        let dir = base;
        let sections = base + 0x40;
        let table = base + 0x80;
        let section = base + 0xc0;
        let entries = base + 0x100;
        let objs = [base + 0x400, base + 0x500, base + 0x600, base + 0x700];
        put32(c, GAME_GP + table_gp, dir);
        put32(c, dir, sections);
        put32(c, sections + 8, table);
        for i in 0..4u32 {
            put32(c, table + 4 * i, if i == 3 { 0 } else { section });
        }
        put32(c, section + 0x1c, entries);
        for i in 0..4u32 {
            put32(
                c,
                entries + 4 * i,
                if i == 2 {
                    0x77
                } else {
                    ((objs[i as usize] >> 2) << 8) | i
                },
            );
        }
        let world = base + 0x800;
        put32(c, GAME_GP + world_gp, world);
        put32(c, world + WORLD_DEFAULT_OBJECT, objs[0]);
        objs
    }

    fn fill_params(c: &mut Cpu, r: &mut Rng, at: u32, n: u32, block_words: usize) {
        for i in 0..n {
            let p = at + 16 * i;
            let slot = if i == 0 {
                (r.next_u32() % block_words as u32) as u32
            } else if i == 1 {
                1
            } else {
                r.next_u32() % block_words as u32
            };
            let value = if slot == 0 {
                IDS[(r.next_u32() % IDS.len() as u32) as usize]
            } else {
                r.next_u32()
            };
            put32(c, p, slot);
            put32(c, p + 4, value);
            put32(c, p + 8, r.next_u32());
            put32(c, p + 12, r.next_u32() % 4);
        }
    }

    fn counts(seed: u32) -> u64 {
        match seed % 12 {
            0 => 0,
            1 => sx(0xffff_ffff),
            2 => sx(0xffff_fffb),
            3 => (1u64 << 32) | 1,
            4 => (0xffff_ffffu64 << 32) | 2,
            5 => 1,
            6 => 2,
            7 => 3,
            8 => 4,
            _ => (seed % 4) as u64,
        }
    }

    // --- WScriptFn_MakeDeadNode. ---------------------------------------------------------------
    // Branches: defaults guard clear/set; count 0 / negative / noncanonical signed 64-bit /
    // 1..4; slots 0..2, matching/mismatching kinds and int-for-float conversion; id -1 default
    // object present/absent, missing section, empty entry, found object; node absent, or
    // present with attach returning zero/nonzero/negative; result copy with unaligned dst word
    // and noncanonical hidden pointer; unwinds at EA_MemCopy, attach and dead node.

    pair!(
        old_dead_node,
        new_dead_node,
        ssx3_ee::s10::f_002fc420__generated,
        a_wscript_fn_make_dead_node
    );

    #[test]
    fn wscript_fn_make_dead_node_boundary() {
        fakes::boundary(old_dead_node, new_dead_node, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_c420);
            let gp = GAME_GP;
            let unwind = match seed % 23 {
                0 => 1,
                5 => 2,
                10 => 3,
                _ => 0,
            };
            put32(c, CFG_UNWIND, unwind);
            let ready = if unwind != 0 {
                1
            } else {
                (seed % 3 != 0) as u32
            };
            put32(c, gp + DEAD_GUARD_GP, ready);
            fill(c, &mut r, DEAD_DEFAULTS, 3);
            if ready != 0 {
                let id = if unwind == 2 || unwind == 3 {
                    1 // section 1, entry 0 -> obj0
                } else {
                    IDS[(r.next_u32() % IDS.len() as u32) as usize]
                };
                put32(c, DEAD_DEFAULTS, id);
                put32(c, DEAD_DEFAULTS + 4, r.next_u32() % 4);
            }
            put32(c, DEAD_DEFAULTS + 8, r.next_u32());
            for i in 0..3u32 {
                put32(c, gp + DEAD_KINDS_GP + 4 * i, r.next_u32() % 3);
            }
            put32(c, gp + DEAD_KINDS_GP, 0);
            let objs = setup_lookup(c, F + 0x4000, DEAD_TABLES_GP, DEAD_WORLD_GP);
            for &obj in &objs {
                fill(c, &mut r, obj, 0x10 / 4);
            }
            for i in 0..4u32 {
                let node = if unwind == 2 && i == 0 {
                    0x8000_0000
                } else if unwind == 3 && i == 0 {
                    0
                } else {
                    match (seed / 4 + i as u32) % 4 {
                        0 => 0,
                        1 => 0x8000_0000,
                        2 => F + 0x4f00,
                        _ => 0,
                    }
                };
                put32(c, objs[i as usize] + INSTANCE_ACTIVE_NODE, node);
            }
            if unwind == 3 {
                put32(c, objs[0] + INSTANCE_ACTIVE_NODE, 0);
            }
            let world = gp.wrapping_add(DEAD_WORLD_GP);
            let world_ptr = cfg32(c, world);
            if unwind == 2 || unwind == 3 || seed % 7 != 0 {
                put32(c, world_ptr + WORLD_DEFAULT_OBJECT, objs[0]);
            } else {
                put32(c, world_ptr + WORLD_DEFAULT_OBJECT, 0);
            }
            let attach = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff,
                _ => 0x8000_0000,
            };
            put32(c, CFG_ATTACH_RET, attach);
            fill(c, &mut r, SCRIPT_RESULT, 3);
            let params = F + 0x2000;
            fill_params(c, &mut r, params, 6, DEAD_BLOCK_WORDS);
            if unwind >= 2 {
                for i in 0..6u32 {
                    let p = params + 16 * i;
                    put32(c, p, 0);
                    put32(c, p + 4, 1);
                    put32(c, p + 8, 0);
                    put32(c, p + 12, 2);
                }
            }
            let dst = F + 0x1000 + 4 * (seed % 4);
            let high = match seed % 4 {
                0 => 0xdead_beef_0000_0000u64,
                1 => 0x1_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            let count = counts(seed);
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

    // --- WScriptFn_StartObjectLoop. ------------------------------------------------------------
    // Branches: defaults guard clear/set; count 0 / negative / 64-bit / 1..4; slots 0..3,
    // int-for-float conversion; id -1 default present/absent, missing section, empty entry,
    // found object; full noncanonical GetInstance result and sound/arg sign-extended lanes;
    // result copy with noncanonical hidden pointer; unwinds at EA_MemCopy, GetInstance and
    // StartObjectLoop.

    pair!(
        old_start_loop,
        new_start_loop,
        ssx3_ee::s10::f_003000a8__generated,
        a_wscript_fn_start_object_loop
    );

    #[test]
    fn wscript_fn_start_object_loop_boundary() {
        fakes::boundary(old_start_loop, new_start_loop, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_00a8);
            let gp = GAME_GP;
            let unwind = match seed % 23 {
                0 => 1,
                5 => 2,
                10 => 3,
                _ => 0,
            };
            put32(c, CFG_UNWIND, unwind);
            let ready = if unwind != 0 {
                1
            } else {
                (seed % 3 != 0) as u32
            };
            put32(c, gp + SOL_GUARD_GP, ready);
            fill(c, &mut r, SOL_DEFAULTS, 4);
            if ready != 0 {
                let id = if unwind != 0 {
                    1
                } else {
                    IDS[(r.next_u32() % IDS.len() as u32) as usize]
                };
                put32(c, SOL_DEFAULTS, id);
                put32(
                    c,
                    SOL_DEFAULTS + 4,
                    if seed % 3 == 0 {
                        0x8000_0000 | (r.next_u32() & 0xffff)
                    } else {
                        r.next_u32()
                    },
                );
                put32(c, SOL_DEFAULTS + 8, r.next_u32());
            }
            put32(c, SOL_DEFAULTS + 12, r.next_u32());
            for i in 0..4u32 {
                put32(c, SOL_PARAM_KINDS + 4 * i, r.next_u32() % 3);
            }
            put32(c, SOL_PARAM_KINDS, 0);
            let objs = setup_lookup(c, F + 0x4000, SOL_TABLES_GP, SOL_WORLD_GP);
            for &obj in &objs {
                fill(c, &mut r, obj, 0x20 / 4);
            }
            let world_ptr = cfg32(c, gp + SOL_WORLD_GP);
            if unwind != 0 || seed % 7 != 0 {
                put32(c, world_ptr + WORLD_DEFAULT_OBJECT, objs[0]);
            } else {
                put32(c, world_ptr + WORLD_DEFAULT_OBJECT, 0);
            }
            let inst_high = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64,
                1 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            put64(c, CFG_GET_INSTANCE_RET, inst_high | (F + 0x9000) as u64);
            fill(c, &mut r, SCRIPT_RESULT, 3);
            let params = F + 0x2000;
            fill_params(c, &mut r, params, 6, SOL_BLOCK_WORDS);
            if unwind >= 2 {
                for i in 0..6u32 {
                    let p = params + 16 * i;
                    put32(c, p, 0);
                    put32(c, p + 4, 1);
                    put32(c, p + 8, 0);
                    put32(c, p + 12, 2);
                }
            }
            let dst = F + 0x1000 + 4 * (seed % 4);
            let high = match seed % 4 {
                0 => 0xdead_beef_0000_0000u64,
                1 => 0x1_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            let count = counts(seed);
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

    // --- WScriptFn_ParticleControl. ------------------------------------------------------------
    // Branches: defaults guard clear/set; count 0 / negative / 64-bit / 1..4; slots 0..2,
    // conversions; id -1 present/absent, missing section, empty entry, found object; no model,
    // model virtual false (real 0x0014_06c0) or true (fake), mode 0 reset / mode 1 remove /
    // other, modifiers null/nonzero; result copy; unwinds at EA_MemCopy, reset and remove.

    pair!(
        old_particle_control,
        new_particle_control,
        ssx3_ee::s10::f_00302490__generated,
        a_wscript_fn_particle_control
    );

    #[test]
    fn wscript_fn_particle_control_boundary() {
        fakes::boundary(
            old_particle_control,
            new_particle_control,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_2490);
                let gp = GAME_GP;
                let unwind = match seed % 23 {
                    0 => 1,
                    5 => 2,
                    10 => 3,
                    _ => 0,
                };
                put32(c, CFG_UNWIND, unwind);
                let ready = if unwind != 0 {
                    1
                } else {
                    (seed % 3 != 0) as u32
                };
                put32(c, gp + PC_GUARD_GP, ready);
                fill(c, &mut r, PC_DEFAULTS, 3);
                if ready != 0 {
                    put32(
                        c,
                        PC_DEFAULTS,
                        if unwind != 0 {
                            1
                        } else {
                            IDS[(r.next_u32() % IDS.len() as u32) as usize]
                        },
                    );
                    put32(
                        c,
                        PC_DEFAULTS + 4,
                        if unwind == 2 {
                            0
                        } else if unwind == 3 {
                            1
                        } else {
                            match (seed / 3) % 4 {
                                0 => 0,
                                1 => 1,
                                _ => r.next_u32() % 8,
                            }
                        },
                    );
                }
                put32(c, PC_DEFAULTS + 8, r.next_u32());
                for i in 0..3u32 {
                    put32(c, gp + PC_KINDS_GP + 4 * i, r.next_u32() % 3);
                }
                put32(c, gp + PC_KINDS_GP, 0);
                let objs = setup_lookup(c, F + 0x4000, PC_TABLES_GP, PC_WORLD_GP);
                for &obj in &objs {
                    fill(c, &mut r, obj, 0x10 / 4);
                }
                let model = F + 0x6000;
                let vt = F + 0x6100;
                let mods = F + 0x6200;
                fill(c, &mut r, model, 0x20 / 4);
                for &obj in &objs {
                    put32(
                        c,
                        obj + PC_OBJECT_MODEL,
                        if seed % 7 == 3 { 0 } else { model },
                    );
                }
                if unwind == 2 || unwind == 3 {
                    put32(c, objs[0] + PC_OBJECT_MODEL, model);
                }
                put32(c, model + 0x0c, vt);
                // Nonzero delta variants (including negative).
                let delta = [0i16, 4, -4, 0x10, -8][(seed as usize / 5) % 5];
                c.bus.write16(vt + PC_VT_HAS_PARTICLES, delta as u16);
                let target = if unwind == 2 || unwind == 3 {
                    fakes::FAKE
                } else if (seed / 2) % 4 == 0 {
                    0x0014_06c0
                } else {
                    fakes::FAKE
                };
                put32(c, vt + PC_VT_HAS_PARTICLES + 4, target);
                put32(
                    c,
                    model + PC_MODEL_MODIFIERS,
                    if unwind == 2 || unwind == 3 {
                        mods
                    } else if seed % 6 == 5 {
                        0
                    } else {
                        mods
                    },
                );
                let world_ptr = cfg32(c, gp + PC_WORLD_GP);
                if unwind != 0 || seed % 7 != 0 {
                    put32(c, world_ptr + WORLD_DEFAULT_OBJECT, objs[0]);
                } else {
                    put32(c, world_ptr + WORLD_DEFAULT_OBJECT, 0);
                }
                fill(c, &mut r, SCRIPT_RESULT, 3);
                let params = F + 0x2000;
                fill_params(c, &mut r, params, 6, PC_BLOCK_WORDS);
                if unwind >= 2 {
                    for i in 0..6u32 {
                        let p = params + 16 * i;
                        put32(c, p, 0);
                        put32(c, p + 4, 1);
                        put32(c, p + 8, 0);
                        put32(c, p + 12, 2);
                    }
                }
                let dst = F + 0x1000 + 4 * (seed % 4);
                let high = match seed % 4 {
                    0 => 0xdead_beef_0000_0000u64,
                    1 => 0x1_0000_0000u64,
                    2 => 0xffff_ffff_0000_0000u64,
                    _ => 0,
                };
                let count = if unwind == 2 || unwind == 3 {
                    1
                } else {
                    counts(seed)
                };
                c.g[A0][0] = high | dst as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = (if seed % 6 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                }) | params as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- StreamFile_AllocRequest. --------------------------------------------------------------
    // Branches: free list empty/nonempty, serial += 0x100 normal and wrapping through zero
    // (reset 0x100), low tag byte ORed, mutex lock/unlock full a0, incoming high bits ignored,
    // unwinds at lock and unlock.

    pair!(
        old_alloc_req,
        new_alloc_req,
        ssx3_ee::s14::f_003dfcd8__generated,
        a_stream_file_alloc_request
    );

    #[test]
    fn stream_file_alloc_request_boundary() {
        fakes::boundary(old_alloc_req, new_alloc_req, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x003d_fcd8);
            let sf = F + 0x1000;
            fill(c, &mut r, sf, 0x80 / 4);
            let req = F + 0x2000 + 0x20 * (seed % 8);
            fill(c, &mut r, req, 8);
            put32(c, sf + STREAM_FREE, if seed % 4 == 0 { 0 } else { req });
            let serial = if seed % 5 == 1 {
                0xffff_ff00
            } else {
                r.next_u32()
            };
            put32(c, REQUEST_SERIAL, serial);
            put32(
                c,
                CFG_UNWIND,
                match seed % 23 {
                    0 => 1,
                    5 => 2,
                    _ => 0,
                },
            );
            c.g[A0][0] = (if seed % 7 == 0 {
                0xdeaf_0000_0000_0000u64
            } else {
                0
            }) | sf as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- StreamFile_EnqueueRequest. ------------------------------------------------------------
    // Branches: empty list (head/current/tail = req, prev 0) vs append after tail; request
    // state/next prestores; mutex lock/unlock; unwinds at lock and unlock; incoming high bits
    // ignored; old v0 = unlock callee's v0.

    pair!(
        old_enqueue,
        new_enqueue,
        ssx3_ee::s14::f_003dfd58__generated,
        a_stream_file_enqueue_request
    );

    #[test]
    fn stream_file_enqueue_request_boundary() {
        fakes::boundary(old_enqueue, new_enqueue, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x003d_fd58);
            let sf = F + 0x1000;
            let req = F + 0x2000;
            let tail = F + 0x3000;
            fill(c, &mut r, sf, 0x80 / 4);
            fill(c, &mut r, req, 0x20 / 4);
            fill(c, &mut r, tail, 0x20 / 4);
            put32(c, sf + STREAM_TAIL, if seed % 3 == 0 { 0 } else { tail });
            put32(
                c,
                CFG_UNWIND,
                match seed % 29 {
                    0 => 1,
                    5 => 2,
                    _ => 0,
                },
            );
            c.g[A0][0] = (if seed % 5 == 0 {
                0x1234_0000_0000_0000u64
            } else {
                0
            }) | sf as u64;
            c.g[A1][0] = (if seed % 6 == 0 {
                0xdeaf_0000_0000_0000u64
            } else {
                0
            }) | req as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- StreamFile_FreeRequest (leaf). -------------------------------------------------------
    // Branches: head/tail/middle/only list element, current equal or not, current neighbour
    // falls back to previous when next is 0, free list empty/nonzero, high-bit free head
    // (sign-extended v0), noncanonical high bits in req word defeating the 64-bit compares.

    pair!(
        old_free_req,
        new_free_req,
        ssx3_ee::s14::f_003dfe18__generated,
        a_stream_file_free_request
    );

    #[test]
    fn stream_file_free_request_boundary() {
        fakes::boundary_mapped(
            old_free_req,
            new_free_req,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003d_fe18);
                let file = F + 0x1000;
                let reqs = F + 0x2000;
                let n = 1 + seed % 4;
                let at = |i: u32| reqs + 0x20 * i;
                for i in 0..n {
                    fill(c, &mut r, at(i), 0x20 / 4);
                    put32(c, at(i) + REQUEST_PREV, if i == 0 { 0 } else { at(i - 1) });
                    put32(
                        c,
                        at(i) + REQUEST_NEXT,
                        if i + 1 == n { 0 } else { at(i + 1) },
                    );
                }
                put32(c, file + STREAM_HEAD, at(0));
                put32(c, file + STREAM_TAIL, at(n - 1));
                let pick = (seed / 4) % n;
                put32(
                    c,
                    file + STREAM_CURRENT,
                    match r.next_u32() % 3 {
                        0 => at(pick),
                        1 => at(r.next_u32() % n),
                        _ => 0,
                    },
                );
                let free = match seed % 4 {
                    0 => 0,
                    1 => at(0),
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, file + STREAM_FREE, free);
                let high_word = if seed % 7 == 0 {
                    // Keep both neighbours nonzero for the high-bits compare path.
                    let n3: u32 = 3;
                    for i in 0..n3 {
                        put32(c, at(i) + REQUEST_PREV, if i == 0 { 0 } else { at(i - 1) });
                        put32(
                            c,
                            at(i) + REQUEST_NEXT,
                            if i + 1 == n3 { 0 } else { at(i + 1) },
                        );
                    }
                    put32(c, file + STREAM_HEAD, at(0));
                    put32(c, file + STREAM_TAIL, at(n3 - 1));
                    put32(c, file + STREAM_CURRENT, at(1));
                    0x1234_5678_0000_0000u64 | at(1) as u64
                } else {
                    sx(at(pick))
                };
                c.g[A0][0] = file as u64;
                c.g[A1][0] = high_word;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Held StreamFile_GetChannelBytes. ------------------------------------------------------
    // Branches: Validate invalid (returns 0), valid handle bytes 0 / nonzero / high-bit,
    // noncanonical full a0 lane preserved, unwinds at Validate. Frontier: frame+0x00..0x07
    // (both out-words; the handle word at frame+0x04..0x07 is read back).

    pair!(
        old_channel_bytes,
        new_channel_bytes,
        ssx3_ee::s14::f_003e14c8__generated,
        a_stream_file_get_channel_bytes
    );

    #[test]
    fn stream_file_get_channel_bytes_held_boundary() {
        fakes::boundary(old_channel_bytes, new_channel_bytes, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x003e_14c8);
            let header = F + 0x1000;
            let handle = F + 0x2000;
            fill(c, &mut r, header, 0x40 / 4);
            fill(c, &mut r, handle, 0x20 / 4);
            let bytes = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, handle + 8, bytes);
            put32(
                c,
                CFG_VALIDATE_RET,
                if seed % 5 == 0 {
                    1
                } else if seed % 11 == 0 {
                    0x8000_0000
                } else {
                    0
                },
            );
            put32(c, CFG_VALIDATE_HEADER, header);
            put32(c, CFG_VALIDATE_HANDLE, handle);
            put32(c, CFG_UNWIND, if seed % 23 == 0 { 1 } else { 0 });
            c.g[A0][0] = (if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            }) | (F + 0x3000) as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- Held StreamFile_IsIdle. --------------------------------------------------------------
    // Branches: Validate invalid, valid read-state nonzero, read-state zero with channel
    // bytes 0 / nonzero / high-bit, noncanonical full a0 lane, unwinds at Validate. Frontier:
    // frame+0x00..0x07 (both out-words are read back).

    pair!(
        old_is_idle,
        new_is_idle,
        ssx3_ee::s14::f_003e1530__generated,
        a_stream_file_is_idle
    );

    #[test]
    fn stream_file_is_idle_held_boundary() {
        fakes::boundary(old_is_idle, new_is_idle, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x003e_1530);
            let header = F + 0x1000;
            let handle = F + 0x2000;
            fill(c, &mut r, header, 0x40 / 4);
            fill(c, &mut r, handle, 0x20 / 4);
            put32(
                c,
                header + 0x38,
                match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                },
            );
            let bytes = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                4 => 0,
                _ => r.next_u32(),
            };
            put32(c, handle + 8, bytes);
            put32(
                c,
                CFG_VALIDATE_RET,
                if seed % 5 == 0 {
                    1
                } else if seed % 11 == 0 {
                    0x8000_0000
                } else {
                    0
                },
            );
            put32(c, CFG_VALIDATE_HEADER, header);
            put32(c, CFG_VALIDATE_HANDLE, handle);
            put32(c, CFG_UNWIND, if seed % 23 == 0 { 1 } else { 0 });
            c.g[A0][0] = (if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            }) | (F + 0x3000) as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- ComputerActorRider_RollRandomTrick. ---------------------------------------------------
    // Branches: roll remainders below/above threshold including ties, skill edge floats and
    // negative/out-of-range values, high bits of the Rand result ignored, self high bits
    // ignored, unwind at Rand_NextGame.

    pair!(
        old_random_trick,
        new_random_trick,
        ssx3_ee::s00::f_0010c3b8__generated,
        a_computer_actor_rider_roll_random_trick
    );

    #[test]
    fn computer_actor_rider_roll_random_trick_boundary() {
        fakes::boundary(old_random_trick, new_random_trick, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0010_c3b8);
            let me = F + 0x2000;
            fill(c, &mut r, me, 0xe00 / 4);
            let skill = if seed % 4 == 0 {
                r.edge_f32()
            } else {
                [
                    (-1.0f32).to_bits(),
                    0.0f32.to_bits(),
                    0.25f32.to_bits(),
                    0.5f32.to_bits(),
                    0.75f32.to_bits(),
                    1.0f32.to_bits(),
                    2.0f32.to_bits(),
                    1e30f32.to_bits(),
                ][(seed % 8) as usize]
            };
            put32(c, me + CAR_TRICK_SKILL, skill);
            let rand = match seed % 7 {
                0 => 0,
                1 => 99,
                2 => 100,
                3 => 0xffff_ffff,
                4 => 0x8000_0000,
                5 => (r.next_u32() % 100) as u32,
                _ => r.next_u32(),
            };
            put32(c, CFG_RAND_RET, rand);
            put32(c, CFG_UNWIND, if seed % 17 == 0 { 1 } else { 0 });
            c.g[A0][0] = (if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            }) | me as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- isnan (leaf). ------------------------------------------------------------------------
    // Branches: zero, infinities, quiet/signalling NaN high words, boundary high words
    // 0x7fefffff / 0x7ff00000 / 0x7ff00001, low zero/nonzero, random 64-bit words.

    pair!(
        old_isnan,
        new_isnan,
        ssx3_ee::s15::f_0040f840__generated,
        a_isnan
    );

    #[test]
    fn isnan_boundary() {
        fakes::boundary_mapped(
            old_isnan,
            new_isnan,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_f840);
                let x = match seed % 12 {
                    0 => 0,
                    1 => 0x7ff0_0000_0000_0000,
                    2 => 0xfff0_0000_0000_0001,
                    3 => 0x7ff8_0000_0000_0000,
                    4 => 0x7ff0_0000_7ff0_0000,
                    5 => 0x7fef_ffff_ffff_ffff,
                    6 => 0x7ff0_0001_0000_0000,
                    7 => 0xfff0_0000_0000_0000,
                    8 => 0x7ff0_0000_0000_0001,
                    9 => 0x0000_0000_0000_0000,
                    10 => 0x7fe0_0000_0000_0000,
                    _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                };
                c.g[A0][0] = x;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- frame_dummy. -------------------------------------------------------------------------
    // Branches: normal registration (full v0 returned, a0/a1 journals) and unwind at the
    // registration callee; incoming high bits in a2/a3 ignored.

    pair!(
        old_frame_dummy,
        new_frame_dummy,
        ssx3_ee::s00::f_001001d8__generated,
        a_crt_frame_dummy
    );

    #[test]
    fn crt_frame_dummy_boundary() {
        fakes::boundary(old_frame_dummy, new_frame_dummy, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0010_01d8);
            let ret = match seed % 4 {
                0 => 0xdead_beef_0000_0000u64,
                1 => 0xffff_ffff_0000_0000u64,
                2 => 0x1_0000_0000u64,
                _ => 0,
            };
            put64(c, CFG_FRAME_RET, ret | (F + 0x4000) as u64);
            put32(c, CFG_UNWIND, if seed % 17 == 0 { 1 } else { 0 });
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_Create. ------------------------------------------------------------------
    // Branches: normal alloc + construct publishing low32 ctor result behind gp - 0x238 with
    // whole ctor v0 returned, noncanonical alloc/ctor lane values, noncanonical gp high bits
    // ignored, unwinds at allocation and constructor.

    pair!(
        old_comm_create,
        new_comm_create,
        ssx3_ee::s06::f_00255860__generated,
        a_c_comm_system_create
    );

    #[test]
    fn c_comm_system_create_boundary() {
        fakes::boundary(old_comm_create, new_comm_create, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_5860);
            let gp = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64 | GAME_GP as u64
            } else {
                GAME_GP as u64
            };
            c.g[GP][0] = gp;
            let alloc_high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            let ctor_high = match (seed / 2) % 4 {
                0 => 0x2000_0000_0000_0000u64,
                1 => 0xdeaf_0000_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            put64(c, CFG_ALLOC_RET, alloc_high | (F + 0x4000) as u64);
            put64(c, CFG_COMM_CTOR_RET, ctor_high | (F + 0x4100) as u64);
            put32(
                c,
                CFG_UNWIND,
                match seed % 20 {
                    0 => 1,
                    5 => 2,
                    _ => 0,
                },
            );
            put32(c, gp as u32 - COMM_GLOBAL_GP, r.next_u32());
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_Destroy. -----------------------------------------------------------------
    // Branches: null system (no call, incoming v0 preserved), published system positive and
    // high-bit (sign-extended full a0 to destructor with a1=3) normal clear and unwind.

    pair!(
        old_comm_destroy,
        new_comm_destroy,
        ssx3_ee::s06::f_00255898__generated,
        a_c_comm_system_destroy
    );

    #[test]
    fn c_comm_system_destroy_boundary() {
        fakes::boundary(old_comm_destroy, new_comm_destroy, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_5898);
            let gp = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64 | GAME_GP as u64
            } else {
                GAME_GP as u64
            };
            c.g[GP][0] = gp;
            let dtor_high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            put64(c, CFG_COMM_DTOR_RET, dtor_high | (F + 0x4200) as u64);
            put32(c, CFG_UNWIND, if seed % 17 == 0 { 1 } else { 0 });
            let system = if seed % 4 == 0 {
                0
            } else {
                match (seed / 4) % 3 {
                    0 => F + 0x4300,
                    1 => 0x8123_4567,
                    _ => r.next_u32() | 0x8000_0000,
                }
            };
            put32(c, gp as u32 - COMM_GLOBAL_GP, system);
            c.g[V0][0] = if seed % 5 == 0 {
                0x1234_5678_9abc_def0u64
            } else {
                r.next_u32() as u64
            };
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_ctor. --------------------------------------------------------------------
    // Branches: normal build and unwinds at each of the five calls (mutex init, first memset,
    // operator new, second memset, network startup); whole self/alloc lanes; the 255-entry pool
    // fill table and one-word clear; fake memset writes; pool mutation between memset and loops
    // tests the re-read of self+0x14; return whole self or the unwinding callee's v0.

    pair!(
        old_comm_ctor,
        new_comm_ctor,
        ssx3_ee::s06::f_002558c0__generated,
        a_c_comm_system_ctor
    );

    #[test]
    fn c_comm_system_ctor_boundary() {
        fakes::boundary(old_comm_ctor, new_comm_ctor, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_58c0);
            let self_addr = F + 0x1000;
            let pool1 = F + 0x10000;
            let pool2 = F + 0x20000;
            fill(c, &mut r, self_addr, 0x40 / 4);
            c.g[GP][0] = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64 | GAME_GP as u64
            } else {
                GAME_GP as u64
            };
            let self_high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            let alloc_high = match (seed / 2) % 4 {
                0 => 0x2000_0000_0000_0000u64,
                1 => 0xdeaf_0000_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            let unwind = match seed % 13 {
                0 => 1,
                2 => 2,
                4 => 3,
                6 => 4,
                8 => 5,
                _ => 0,
            };
            put32(c, CFG_UNWIND, unwind);
            put64(c, CFG_ALLOC_RET, alloc_high | pool1 as u64);
            let net_high = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64,
                1 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            put64(c, CFG_NET_RET, net_high | (F + 0x5000) as u64);
            if unwind == 0 && seed % 7 == 0 {
                put32(c, CFG_MUTATE_ADDR, self_addr + COMM_POOL);
                put32(c, CFG_MUTATE_VAL, pool2);
            } else {
                put32(c, CFG_MUTATE_ADDR, 0);
            }
            let gp = c.g[GP][0] as u32;
            put32(c, gp.wrapping_sub(COMM_OTHER_GLOBAL_GP), r.next_u32());
            c.g[A0][0] = self_high | self_addr as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_dtor. --------------------------------------------------------------------
    // Branches: pool null/nonzero (free a0 sign-extended full lane), flags bit0 clear/set and
    // noncanonical high bits, whole self lane to delete, normal return v0 = flags&1 or delete
    // result, unwinds at mutex destroy, free and delete.

    pair!(
        old_comm_dtor,
        new_comm_dtor,
        ssx3_ee::s06::f_002559b0__generated,
        a_c_comm_system_dtor
    );

    #[test]
    fn c_comm_system_dtor_boundary() {
        fakes::boundary(old_comm_dtor, new_comm_dtor, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_59b0);
            let self_addr = F + 0x1000;
            fill(c, &mut r, self_addr, 0x40 / 4);
            let self_high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            let unwind = match seed % 17 {
                0 => 1,
                1 => 2,
                2 => 3,
                _ => 0,
            };
            put32(c, CFG_UNWIND, unwind);
            let pool = if unwind == 2 || seed % 4 != 0 {
                match seed % 3 {
                    0 => F + 0x3000,
                    1 => 0x8123_4567,
                    _ => 0xffff_ffff,
                }
            } else {
                0
            };
            put32(c, self_addr + COMM_POOL, pool);
            let flags = if unwind == 3 || seed % 2 == 0 {
                match seed % 4 {
                    0 => 1u64,
                    1 => 3,
                    2 => 0x1234_0000_0000_0001u64 | 1,
                    _ => 0xffff_ffff_ffff_ffffu64,
                }
            } else {
                match seed % 4 {
                    0 => 0u64,
                    1 => 2,
                    2 => 0x1234_5678_0000_0002u64,
                    _ => 0xffff_ffff_ffff_fffeu64,
                }
            };
            let free_high = match seed % 3 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                _ => 0xffff_ffff_0000_0000u64,
            };
            let delete_high = match (seed / 2) % 3 {
                0 => 0,
                1 => 0xdeaf_0000_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            put64(c, CFG_FREE_RET, free_high | (F + 0x4000) as u64);
            put64(c, CFG_DELETE_RET, delete_high | (F + 0x4100) as u64);
            c.g[A0][0] = self_high | self_addr as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_CreateChannel. -----------------------------------------------------------
    // Branches: slot 0 occupied returning -1, empty with listen (a3 == 0, including only high
    // bits zero) vs connect (a3 nonzero, including high-bit-only), port masked to low 16,
    // noncanonical addr and alloc/ctor lanes journaled, slot store of ctor result, unwinds at
    // allocation, constructor and listen/connect.

    pair!(
        old_create_channel,
        new_create_channel,
        ssx3_ee::s06::f_00255bf8__generated,
        a_c_comm_system_create_channel
    );

    #[test]
    fn c_comm_system_create_channel_boundary() {
        fakes::boundary(old_create_channel, new_create_channel, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_5bf8);
            let slots = F + 0x1000;
            fill(c, &mut r, slots, 4);
            let unwind = match seed % 17 {
                0 => 1,
                1 => 2,
                2 => 3,
                _ => 0,
            };
            put32(c, CFG_UNWIND, unwind);
            let occupied = unwind == 0 && seed % 4 == 0;
            put32(c, slots, if occupied { F + 0x7000 } else { 0 });
            let alloc_high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            let ctor_high = match (seed / 2) % 4 {
                0 => 0x2000_0000_0000_0000u64,
                1 => 0xdeaf_0000_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0,
            };
            put64(c, CFG_ALLOC_RET, alloc_high | (F + 0x3000) as u64);
            put64(c, CFG_DSOCK_CTOR_RET, ctor_high | (F + 0x3100) as u64);
            let addr = (if seed % 3 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | (F + 0x2000) as u64;
            let port = (r.next_u32() & 0xffff)
                | match seed % 3 {
                    0 => 0x1234_0000,
                    1 => 0xabcd_0000,
                    _ => r.next_u32() & 0xffff_0000,
                };
            let listener = if unwind == 3 {
                match seed % 2 {
                    0 => 0,
                    _ => 1,
                }
            } else {
                match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x1234_5678_0000_0000,
                    _ => 2,
                }
            };
            c.g[A0][0] = (if seed % 5 == 0 {
                0xdeaf_0000_0000_0000u64
            } else {
                0
            }) | slots as u64;
            c.g[A1][0] = addr;
            c.g[A2][0] = port as u64;
            c.g[A3][0] = listener;
        });
    }

    // --- cCommSystem_CloseChannel. ------------------------------------------------------------
    // Branches: slot null or object; first word zero/nonzero; first (disconnect) call only
    // when nonzero; slot reload after first call seeing null/other object; second dtor call
    // with a1=3; negative/positive vtable deltas; slot cleared; whole noncanonical v0; unwinds
    // at first and second calls.

    pair!(
        old_close_channel,
        new_close_channel,
        ssx3_ee::s06::f_00255cc8__generated,
        a_c_comm_system_close_channel
    );

    #[test]
    fn c_comm_system_close_channel_boundary() {
        fakes::boundary(old_close_channel, new_close_channel, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_5cc8);
            let base = F + 0x4000;
            fill(c, &mut r, base, 4);
            let index = (seed % 3) as u32;
            let obj0 = F + 0x5000;
            let obj1 = F + 0x5100;
            let vt0 = F + 0x6000;
            let vt1 = F + 0x6100;
            let obj = if seed % 11 == 0 {
                0
            } else if seed % 2 == 0 {
                obj0
            } else {
                obj1
            };
            put32(c, base + 4 * index, obj);
            fill(c, &mut r, obj0, 0x20 / 4);
            fill(c, &mut r, obj1, 0x20 / 4);
            let first0 = if seed % 7 == 0 || seed % 17 == 1 {
                0
            } else {
                r.next_u32() | 1
            };
            let first1 = r.next_u32() | 1;
            put32(c, obj0 + CHANNEL_FIRST_WORD, first0);
            put32(c, obj1 + CHANNEL_FIRST_WORD, first1);
            put32(c, obj0 + CHANNEL_VTABLE, vt0);
            put32(c, obj1 + CHANNEL_VTABLE, vt1);
            for (i, vt) in [vt0, vt1].into_iter().enumerate() {
                let d1 = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize + i) % 5];
                let d2 = [0i16, -4, 8, 0x20, i16::MAX][(seed as usize + i + 2) % 5];
                c.bus.write16(vt + VT_CHANNEL_CLOSE, d1 as u16);
                put32(c, vt + VT_CHANNEL_CLOSE + 4, 0x0025_6998);
                c.bus.write16(vt + VT_CHANNEL_DTOR, d2 as u16);
                put32(c, vt + VT_CHANNEL_DTOR + 4, 0x0025_66e8);
            }
            let unwind = match seed % 23 {
                0 => 1,
                5 => 2,
                _ => 0,
            };
            put32(c, CFG_UNWIND, unwind);
            if unwind == 1 {
                put32(c, base + 4 * index, obj0);
                put32(c, obj0 + CHANNEL_FIRST_WORD, 1);
            }
            if unwind == 2 {
                put32(c, base + 4 * index, obj0);
                put32(c, obj0 + CHANNEL_FIRST_WORD, 1);
                put32(c, CFG_MUTATE_ADDR, 0);
            } else if seed % 5 == 0 {
                put32(c, CFG_MUTATE_ADDR, base + 4 * index);
                put32(
                    c,
                    CFG_MUTATE_VAL,
                    match (seed / 5) % 3 {
                        0 => 0,
                        1 => obj1,
                        _ => obj0,
                    },
                );
            } else {
                put32(c, CFG_MUTATE_ADDR, 0);
            }
            let disc_high = match seed % 3 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                _ => 0xffff_ffff_0000_0000u64,
            };
            let dtor_high = match (seed / 2) % 3 {
                0 => 0x2000_0000_0000_0000u64,
                1 => 0xdeaf_0000_0000_0000u64,
                _ => 0,
            };
            put64(c, CFG_DISCONNECT_RET, disc_high | (F + 0x7000) as u64);
            put64(c, CFG_DSOCK_DTOR_RET, dtor_high | (F + 0x7100) as u64);
            c.g[A0][0] = (if seed % 4 == 0 {
                0x1234_0000_0000_0000u64
            } else {
                0
            }) | base as u64;
            c.g[A1][0] = (if seed % 6 == 0 { 0x4000_0000u64 } else { 0 }) | index as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_IsChannelConnected. ------------------------------------------------------
    // Branches: positive/negative vtable deltas, noncanonical whole v0 result, index shift
    // wrapping high bits, object and base lanes, unwind at the virtual slot.

    pair!(
        old_is_connected,
        new_is_connected,
        ssx3_ee::s06::f_00255d50__generated,
        a_c_comm_system_is_channel_connected
    );

    #[test]
    fn c_comm_system_is_channel_connected_boundary() {
        fakes::boundary(old_is_connected, new_is_connected, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_5d50);
            let base = F + 0x4000;
            let obj = F + 0x5000 + 0x40 * (seed % 4);
            let vt = F + 0x6100;
            fill(c, &mut r, base, 4);
            fill(c, &mut r, obj, 0x20 / 4);
            let idx_sel = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => (1 << 30) | 1,
                _ => (0x4000_0000) | 2,
            };
            let slot_off = idx_sel.wrapping_shl(2);
            put32(c, base.wrapping_add(slot_off), obj);
            put32(c, obj + CHANNEL_VTABLE, vt);
            let delta = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize / 3) % 5];
            c.bus.write16(vt + VT_CHANNEL_CONNECTED, delta as u16);
            put32(c, vt + VT_CHANNEL_CONNECTED + 4, 0x0026_7e00);
            let high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            put64(c, CFG_ISCONN_RET, high | (F + 0x6000) as u64);
            put32(c, CFG_UNWIND, if seed % 17 == 0 { 1 } else { 0 });
            c.g[A0][0] = (if seed % 5 == 0 {
                0xdeaf_0000_0000_0000u64
            } else {
                0
            }) | base as u64;
            c.g[A1][0] = (if seed % 6 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | idx_sel as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- cCommSystem_GetChannelLatency. -------------------------------------------------------
    // Branches: positive/negative vtable deltas, float f0 and whole v0 results passed through,
    // index shift wrapping high bits, unwind at the virtual slot.

    fn old_latency(c: &mut Cpu) {
        ssx3_ee::s06::f_00255d88__generated(c);
        record(c);
        c.bus.write32(RESULT_F0, c.f[0]);
    }

    fn new_latency(c: &mut Cpu) {
        a_c_comm_system_get_channel_latency(c);
        record(c);
        c.bus.write32(RESULT_F0, c.f[0]);
    }

    #[test]
    fn c_comm_system_get_channel_latency_boundary() {
        fakes::boundary(old_latency, new_latency, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_5d88);
            let base = F + 0x4000;
            let obj = F + 0x5000 + 0x40 * (seed % 4);
            let vt = F + 0x6100;
            fill(c, &mut r, base, 4);
            fill(c, &mut r, obj, 0x20 / 4);
            let idx_sel = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => (1 << 30) | 1,
                _ => 0x4000_0000 | 2,
            };
            let slot_off = idx_sel.wrapping_shl(2);
            put32(c, base.wrapping_add(slot_off), obj);
            put32(c, obj + CHANNEL_VTABLE, vt);
            let delta = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize / 3) % 5];
            c.bus.write16(vt + VT_CHANNEL_LATENCY, delta as u16);
            put32(c, vt + VT_CHANNEL_LATENCY + 4, 0x0025_6ba8);
            let high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x1_0000_0000u64,
            };
            put64(c, CFG_LATENCY_RET, high | (F + 0x6200) as u64);
            let f0 = match seed % 5 {
                0 => 0,
                1 => 1.0f32.to_bits(),
                2 => (-0.5f32).to_bits(),
                3 => r.edge_f32(),
                _ => r.next_u32(),
            };
            put32(c, CFG_LATENCY_F0, f0);
            put32(c, CFG_UNWIND, if seed % 17 == 0 { 1 } else { 0 });
            c.g[A0][0] = (if seed % 5 == 0 {
                0xdeaf_0000_0000_0000u64
            } else {
                0
            }) | base as u64;
            c.g[A1][0] = (if seed % 6 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | idx_sel as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }
}

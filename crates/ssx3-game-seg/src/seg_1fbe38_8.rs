//! `seg_1fbe38_8` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-8`): the world-script instance functions (unhide, kill-restorable,
//! kill, reset/place rider at object, rail enable, NIS list).
//!
//! The script manager, world, script engine, the gp-relative static defaults and kind tables, and
//! the world-cache tag tables stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (the five vtable methods,
//! `cRailManNode_addRail` and the NIS list engine), so the call logs match the generated bodies'.
//! `MEM_copy` is still called with the old frame's `frame+0x10` scratch destination for the call
//! log, but the typed body builds the four-word parameter block from the template source and the
//! argument records directly and never reads callee-written stack scratch. The one-time template
//! init writes stay in guest memory at their real addresses. Argument indices past the four-word
//! block (0..3) are outside the struct contract and halt with a diagnostic instead of writing
//! into the old stack frame (the fixture never feeds one; the game's fields are 0..3).
//!
//! Floats: the parameter block's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`),
//! matching the old bits. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due), and FPU/VU leftovers (no caller reads them; the boundary oracle compares RAM and calls).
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

/// `MEM_copy` (`0x003e6574`).
const MEM_COPY: u32 = 0x003e_6574;
/// `cRailManNode_addRail` (`0x00358b28`).
const RAIL_ADD: u32 = 0x0035_8b28;
/// `cSSXScriptEngine_AddToNISListByScriptHashID` (`0x00278ed0`).
const NIS_ADD_BY_HASH: u32 = 0x0027_8ed0;
/// `cSSXScriptEngine_AddToNISListByScriptCategory` (`0x00278e50`).
const NIS_ADD_BY_CATEGORY: u32 = 0x0027_8e50;
/// `cSSXScriptEngine_ReadyNISList` (`0x00278f38`).
const NIS_READY: u32 = 0x0027_8f38;
/// `cSSXScriptEngine_PlayNISList` (`0x00278f68`).
const NIS_PLAY: u32 = 0x0027_8f68;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `luno_gLunoNil` (`0x4d0000 - 0x6f68`, 12 bytes).
const LUNO_NIL: u32 = 0x004c_9098;

/// `gp - 0x848`: `SSXApp*` (`Game` at `+0x84`; game `AI` at `+0x0c`; `Riders` at `+0x28`).
const GP_APP: u32 = 0x848;
/// `gp - 0x84c`: `cSSXScriptEngine*`.
const GP_ENGINE: u32 = 0x84c;
/// `gp + 0xce8`: `cWScriptMan*` (`Being` at `+0`, current instance at `+0x290`).
const GP_MANAGER: u32 = 0xce8;
/// `gp + 0x16c8`: world-cache pointer (`+0` table, `+8` section array, entry `+0x1c` tags).
const GP_WORLD_CACHE: u32 = 0x16c8;

/// `SSXApp::Game` (`+0x84`), game `AI` (`+0x0c`), AI `Riders` (`+0x28` stride 4).
const APP_GAME: u32 = 0x84;

/// `cWScriptMan` fields.
const MANAGER_BEING: u32 = 0x00;
const MANAGER_INSTANCE: u32 = 0x290;

/// Instance / active-node / vtable fields.
const INSTANCE_ACTIVE: u32 = 0x0c;
const INSTANCE_XFORM: u32 = 0x10;
const NODE_VTABLE: u32 = 0x0c;
const RIDER_CORE: u32 = 0x6c0;

/// The vtable slot byte offsets used by these five functions.
const SLOT_DELETE: u32 = 0x08;
const SLOT_GET_ROOT_TRANSFORM: u32 = 0xc0;
const SLOT_IS_TYPE: u32 = 0x50;
const SLOT_EXPIRE: u32 = 0x110;
const SLOT_LOSE_FOCUS: u32 = 0x118;
const SLOT_TRANSPORT: u32 = 0x50;
const SLOT_INIT_FOR_MISSION: u32 = 0x60;

/// `gp` offsets of the kind tables shared by the script functions.
const TYPES_UNHIDE: u32 = 0x0b30;
const TYPES_EXPIRE: u32 = 0x0b40;
const TYPES_KILL: u32 = 0x0b48;
const TYPES_RESET: u32 = 0x0b50;
const TYPES_PLACE: u32 = 0x0b58;
const TYPES_RAIL: u32 = 0x0b60;
const TYPES_NIS: u32 = 0x0b68;

// --- Parameter block descriptors. --------------------------------------------------------------

/// Where a static parameter template lives: gp-relative (the world globals) or an absolute
/// static.
#[derive(Clone, Copy)]
enum TemplateSrc {
    Gp(u32),
    Abs(u32),
}

/// One script function's static-default template and fill-loop descriptor.
struct ScriptBlock {
    /// `gp` offset of the once-init flag.
    flag: u32,
    /// Template address.
    src: TemplateSrc,
    /// Template copy length (8 or 12 bytes).
    len: u32,
    /// Second template word written on the one-time init (`None` keeps the existing word).
    word1: Option<u32>,
    /// `gp` offset of the kind table.
    types: u32,
    /// Event back-edge address of the fill loop.
    head: u32,
    /// Whether the old copy path pre-filled the block's first word with -1 before the copy.
    prefill: bool,
}

const UNHIDE_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x2570,
    src: TemplateSrc::Gp(0x2568),
    len: 8,
    word1: None,
    types: TYPES_UNHIDE,
    head: 0x002f_fdd8,
    prefill: true,
};
const EXPIRE_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x2580,
    src: TemplateSrc::Abs(0x004f_bb38),
    len: 12,
    word1: Some(0),
    types: TYPES_EXPIRE,
    head: 0x0030_04a8,
    prefill: true,
};
const KILL_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x2590,
    src: TemplateSrc::Gp(0x2588),
    len: 8,
    word1: None,
    types: TYPES_KILL,
    head: 0x0030_0668,
    prefill: true,
};
const RESET_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x25a0,
    src: TemplateSrc::Gp(0x2598),
    len: 8,
    word1: None,
    types: TYPES_RESET,
    head: 0x0030_07f0,
    prefill: true,
};
const PLACE_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x25b0,
    src: TemplateSrc::Gp(0x25a8),
    len: 8,
    word1: None,
    types: TYPES_PLACE,
    head: 0x0030_09c8,
    prefill: true,
};
const RAIL_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x25b4,
    src: TemplateSrc::Abs(0x004f_bb48),
    len: 12,
    word1: Some(1),
    types: TYPES_RAIL,
    head: 0x0030_0bb0,
    prefill: true,
};
const NIS_BLOCK: ScriptBlock = ScriptBlock {
    flag: 0x25b8,
    src: TemplateSrc::Abs(0x004f_bb58),
    len: 12,
    word1: Some(0),
    types: TYPES_NIS,
    head: 0x0030_0cf8,
    prefill: false,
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

/// Call the virtual slot at byte offset `slot` of the vtable (`vptr` at `obj + vtoff`):
/// `{i16 delta; i16; u32 fn}`, `this = obj + delta`. Arguments go into `a1..a3` as whole 64-bit
/// lanes; returns the callee's whole 64-bit `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, args: &[u64]) -> R<u64> {
    assert!(args.len() <= 3);
    let vt = rd32(c, obj.wrapping_add(vtoff));
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let func = rd32(c, at.wrapping_add(4));
    let this = sx(obj.wrapping_add(delta));
    let mut regs = [this, 0, 0, 0, 0, 0, 0, 0];
    for (i, &v) in args.iter().enumerate() {
        regs[i + 1] = v;
    }
    call_full(c, func, regs)
}

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old `sdl`/`sdr` unaligned 8-byte
/// store followed by the aligned-down `sw` of the third word.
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

/// Resolve an instance id (`look_FD58` / `instanceAtMemLoc`): `-1` is the manager's current
/// instance; anything else goes through the world-cache section/tag tables and returns
/// `(memloc >> 8) << 2` (0 when missing).
fn resolve_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return rd32(c, manager.wrapping_add(MANAGER_INSTANCE));
    }
    let cache = rd32(c, gp.wrapping_add(GP_WORLD_CACHE));
    let sections = rd32(c, cache);
    let array = rd32(c, sections.wrapping_add(0x08));
    let entry = rd32(c, array.wrapping_add((id & 0xff).wrapping_shl(2)));
    if entry == 0 {
        return 0;
    }
    let tags = rd32(c, entry.wrapping_add(0x1c));
    let memloc = rd32(c, tags.wrapping_add((id >> 8).wrapping_shl(2)));
    let inst = memloc >> 8;
    if inst == 0 {
        0
    } else {
        inst.wrapping_shl(2)
    }
}

/// Run the static init (once), the `MEM_copy` call (with the old frame's `frame+0x10` scratch
/// destination for the call log), and the `(params, count)` fill loop; returns the four-word
/// parameter block.
fn prepare_block(
    c: &mut Cpu,
    gp: u32,
    b: &ScriptBlock,
    count: u64,
    params: u64,
    frame: u32,
) -> R<[u32; 4]> {
    let src = match b.src {
        TemplateSrc::Gp(off) => gp.wrapping_add(off),
        TemplateSrc::Abs(addr) => addr,
    };
    if rd32(c, gp.wrapping_add(b.flag)) == 0 {
        c.sw(src, 0xffff_ffffu64);
        if let Some(v) = b.word1 {
            c.sw(src.wrapping_add(4), v as u64);
        }
        c.sw(gp.wrapping_add(b.flag), 1);
    }
    let mut block = [0u32; 4];
    let words = (b.len / 4) as usize;
    for i in 0..words {
        block[i] = rd32(c, src.wrapping_add(4 * i as u32));
    }
    let dst = frame.wrapping_add(0x10);
    if b.prefill {
        c.sw(dst, 0xffff_ffffu64);
    }
    gcall(c, MEM_COPY, &[dst, src, b.len][..])?;

    if (count as i64) > 0 {
        let kinds = gp.wrapping_add(b.types);
        let mut remaining = count;
        let mut rec = params as u32;
        loop {
            let idx = rd32(c, rec);
            let kind = rd32(c, rec.wrapping_add(0x0c));
            let shifted = idx.wrapping_shl(2);
            let expected = rd32(c, kinds.wrapping_add(shifted));
            let raw = rd32(c, rec.wrapping_add(0x04));
            let bits = if kind == expected || expected != 2 {
                raw
            } else {
                FpuF32::from_i32(raw as i32).0
            };
            if (idx as usize) >= block.len() {
                (c.hooks.fatal)(c, b.head, "wscript argument index outside parameter block");
                return Ok(block);
            }
            block[idx as usize] = bits;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = remaining != 0;
            rec = rec.wrapping_add(0x10);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, b.head);
            }
        }
    }
    Ok(block)
}

// --- WScriptFn_Unhide (0x2ffd58). --------------------------------------------------------------

/// `Result* WScriptFn_Unhide(int n, Arg* params)` (0x2ffd58, `UnhideFunc`): unhide the instance
/// named by the parameter block; when its active node answers `isType(0x10)` non-zero, delete it
/// with flags 3. Returns the nil script value through `sret`.
pub fn wscript_fn_unhide(c: &mut Cpu, sret_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let sret = sret_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_block(c, gp, &UNHIDE_BLOCK, count, params, frame)?;
        let instance = resolve_instance(c, gp, block[0]);
        if instance != 0 {
            let active = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE));
            if active != 0 {
                let typed = vcall(c, active, NODE_VTABLE, SLOT_IS_TYPE, &[0x10])?;
                if typed != 0 {
                    vcall(c, active, NODE_VTABLE, SLOT_DELETE, &[3])?;
                }
            }
        }
        write_nil(c, sret);
        Ok(sret_full)
    })
}

// --- WScriptFn_KillRestorable (0x300418). ------------------------------------------------------

/// `Result* WScriptFn_KillRestorable(int n, Arg* params)` (0x300418, `ExpireFunc`): expire the
/// active node of the instance named by the parameter block with type 0 or 1 (other types do
/// nothing). Returns the nil script value through `sret`.
pub fn wscript_fn_kill_restorable(c: &mut Cpu, sret_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let sret = sret_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_block(c, gp, &EXPIRE_BLOCK, count, params, frame)?;
        let instance = resolve_instance(c, gp, block[0]);
        let active = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE));
        if active != 0 {
            let expire = block[1];
            if expire == 0 {
                vcall(c, active, NODE_VTABLE, SLOT_EXPIRE, &[0])?;
            } else if expire == 1 {
                vcall(c, active, NODE_VTABLE, SLOT_EXPIRE, &[1])?;
            }
        }
        write_nil(c, sret);
        Ok(sret_full)
    })
}

// --- WScriptFn_Kill (0x3005e8). ----------------------------------------------------------------

/// `Result* WScriptFn_Kill(int n, Arg* params)` (0x3005e8, `LoseFocusFunc`): tell the active
/// node of the instance named by the parameter block that it lost focus. Returns the nil script
/// value through `sret`.
pub fn wscript_fn_kill(c: &mut Cpu, sret_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let sret = sret_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_block(c, gp, &KILL_BLOCK, count, params, frame)?;
        let instance = resolve_instance(c, gp, block[0]);
        let active = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE));
        if active != 0 {
            vcall(c, active, NODE_VTABLE, SLOT_LOSE_FOCUS, &[])?;
        }
        write_nil(c, sret);
        Ok(sret_full)
    })
}

// --- WScriptFn_ResetRiderAtObject (0x300770) and PlaceRiderAtObject (0x300948). ----------------

/// The shared body of `ResetRiderAtObject` and `PlaceRiderAtObject`: resolve the instance, and
/// when the manager's rider index is non-negative and the instance exists, get the root
/// transform (active node's virtual slot 24, or `instance + 0x10` without one) and pass it to
/// the rider's transport (`slot` 0x50) or initForMission (slot 0x60).
fn rider_at_object(
    c: &mut Cpu,
    sret_full: u64,
    count: u64,
    params: u64,
    block: &ScriptBlock,
    slot: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let sret = sret_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let words = prepare_block(c, gp, block, count, params, frame)?;
        let instance = resolve_instance(c, gp, words[0]);
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let rider_index = rd32(c, manager.wrapping_add(MANAGER_BEING));
        if (rider_index as i32) >= 0 {
            if instance != 0 {
                let active = rd32(c, instance.wrapping_add(INSTANCE_ACTIVE));
                let root = if active == 0 {
                    sx(instance.wrapping_add(INSTANCE_XFORM))
                } else {
                    vcall(c, active, NODE_VTABLE, SLOT_GET_ROOT_TRANSFORM, &[])?
                };
                let app = rd32(c, gp.wrapping_sub(GP_APP));
                let wobj = rd32(c, app.wrapping_add(APP_GAME));
                let ai = game_ai(c, wobj);
                let rider = ai_rider(c, ai, rider_index);
                let core = rider.wrapping_add(RIDER_CORE);
                vcall(c, core, 0, slot, &[root])?;
            }
        }
        write_nil(c, sret);
        Ok(sret_full)
    })
}

/// `Result* WScriptFn_ResetRiderAtObject(int n, Arg* params)` (0x300770, `TransportFunc`):
/// transport the script's rider to the instance named by the parameter block.
pub fn wscript_fn_reset_rider_at_object(
    c: &mut Cpu,
    sret_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    rider_at_object(c, sret_full, count, params, &RESET_BLOCK, SLOT_TRANSPORT)
}

/// `Result* WScriptFn_PlaceRiderAtObject(int n, Arg* params)` (0x300948,
/// `SetupMissionRiderFunc`): set the script's rider up for a mission at the instance named by
/// the parameter block.
pub fn wscript_fn_place_rider_at_object(
    c: &mut Cpu,
    sret_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    rider_at_object(
        c,
        sret_full,
        count,
        params,
        &PLACE_BLOCK,
        SLOT_INIT_FOR_MISSION,
    )
}

// --- WScriptFn_SetRailEnabled (0x300b20). ------------------------------------------------------

/// `Result* WScriptFn_SetRailEnabled(int n, Arg* params)` (0x300b20, `RailFunc`): switch the
/// spline named by the parameter block on (cmd 1) or off (cmd 0); other commands and spline -1
/// do nothing. Returns the nil script value through `sret`.
pub fn wscript_fn_set_rail_enabled(c: &mut Cpu, sret_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let sret = sret_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_block(c, gp, &RAIL_BLOCK, count, params, frame)?;
        let spline = block[0];
        if spline != 0xffff_ffff {
            let cmd = block[1];
            if cmd == 1 {
                call_full(c, RAIL_ADD, [sx(spline), 1, 0, 0, 0, 0, 0, 0])?;
            } else if cmd == 0 {
                call_full(c, RAIL_ADD, [sx(spline), 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, sret);
        Ok(sret_full)
    })
}

// --- WScriptFn_PlayScriptList (0x300c78). ------------------------------------------------------

/// `Result* WScriptFn_PlayScriptList(int n, Arg* params)` (0x300c78, `NISFunc`): command 0 queues
/// a NIS by script hash and readies the list, command 1 queues by category and readies it,
/// command 2 plays list 0, and other commands do nothing. Returns the nil script value through
/// `sret`.
pub fn wscript_fn_play_script_list(c: &mut Cpu, sret_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let sret = sret_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_block(c, gp, &NIS_BLOCK, count, params, frame)?;
        let cmd = block[1];
        let id = sx(block[0]);
        match cmd {
            0 => {
                let engine = rd32(c, gp.wrapping_sub(GP_ENGINE));
                call_full(
                    c,
                    NIS_ADD_BY_HASH,
                    [sx(engine), 0, id, 3, u64::MAX, u64::MAX, u64::MAX, 0],
                )?;
                let engine = rd32(c, gp.wrapping_sub(GP_ENGINE));
                call_full(c, NIS_READY, [sx(engine), 0, 0, 0, 0, 0, 0, 0])?;
            }
            1 => {
                let engine = rd32(c, gp.wrapping_sub(GP_ENGINE));
                call_full(
                    c,
                    NIS_ADD_BY_CATEGORY,
                    [sx(engine), 0, id, 3, 0, u64::MAX, u64::MAX, u64::MAX],
                )?;
                let engine = rd32(c, gp.wrapping_sub(GP_ENGINE));
                call_full(c, NIS_READY, [sx(engine), 0, 0, 0, 0, 0, 0, 0])?;
            }
            2 => {
                let engine = rd32(c, gp.wrapping_sub(GP_ENGINE));
                call_full(c, NIS_PLAY, [sx(engine), 0, 1, 0, 0, 0, 0, 0])?;
            }
            _ => {}
        }
        write_nil(c, sret);
        Ok(sret_full)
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

fn a_wscript_fn_unhide(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_unhide(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_kill_restorable(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_kill_restorable(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_kill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_kill(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_reset_rider_at_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_reset_rider_at_object(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_place_rider_at_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_place_rider_at_object(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_rail_enabled(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_rail_enabled(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_play_script_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_play_script_list(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002f_fd58, a_wscript_fn_unhide, "WScriptFn_Unhide"),
    (
        0x0030_0418,
        a_wscript_fn_kill_restorable,
        "WScriptFn_KillRestorable",
    ),
    (0x0030_05e8, a_wscript_fn_kill, "WScriptFn_Kill"),
    (
        0x0030_0770,
        a_wscript_fn_reset_rider_at_object,
        "WScriptFn_ResetRiderAtObject",
    ),
    (
        0x0030_0948,
        a_wscript_fn_place_rider_at_object,
        "WScriptFn_PlaceRiderAtObject",
    ),
    (
        0x0030_0b20,
        a_wscript_fn_set_rail_enabled,
        "WScriptFn_SetRailEnabled",
    ),
    (
        0x0030_0c78,
        a_wscript_fn_play_script_list,
        "WScriptFn_PlayScriptList",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const AI_RIDERS: u32 = 0x28;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_8`).
    const GATE: u32 = DATA + 0x44f0;
    const MAGIC: u32 = 0x5e31_000d;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const CTRL_COUNT: u32 = FX + 0x10;
    const CTRL_UNWIND: u32 = FX + 0x14;
    const CTRL_ZERO: u32 = FX + 0x18;
    const CTRL_HI_ORD: u32 = FX + 0x1c;
    const CTRL_HI_BITS: u32 = FX + 0x20;
    const JOURNAL: u32 = FX + 0x100;
    const PARAMS: u32 = FX + 0x1000;
    const SRET: u32 = FX + 0x2000;
    const MANAGER: u32 = FX + 0x3000;
    const OBJ_A: u32 = FX + 0x4000;
    const OBJ_B: u32 = FX + 0x5000;
    const ACTIVE: u32 = FX + 0x6000;
    const VT: u32 = FX + 0x7000;
    const CACHE: u32 = FX + 0x8000;
    const SECTIONS: u32 = FX + 0x8100;
    const ARRAY: u32 = FX + 0x8200;
    const ENTRY0: u32 = FX + 0x8800;
    const ENTRY1: u32 = FX + 0x8900;
    const TAGTBL: u32 = FX + 0x9000;
    const TAGTBL2: u32 = FX + 0x9800;
    const WORLD: u32 = FX + 0xa000;
    const WOBJ: u32 = FX + 0xaa00;
    const RIDERS: u32 = FX + 0xb000;
    const RIDER: u32 = FX + 0xc000;
    const RIDER_VT: u32 = FX + 0xd000;
    const ENGINE: u32 = FX + 0xe000;

    /// Real functions whose overrides the fixture gates for the vtable slots and the script
    /// engine calls (0x1406c0/0x1406c8 are the zero/void leaves; 0x358b28 is addRail).
    const VT_ARITY2: u32 = 0x0014_06c0;
    const VT_ARITY1: u32 = 0x0014_06c8;

    const ID_CASES: [u32; 8] = [
        0xffff_ffff,
        0x0000_0000,
        0x0000_0100,
        0x0000_0200,
        0x0000_0300,
        0x0000_0002,
        0x0000_0102,
        0x0000_0001,
    ];
    const RAIL_IDS: [u32; 8] = [
        0xffff_ffff,
        0x0000_0000,
        0x0000_0001,
        0x8000_0000,
        0x7fff_ffff,
        0x1234_5678,
        0xffff_fffe,
        0x8000_0001,
    ];
    const NIS_IDS: [u32; 8] = [
        0xffff_ffff,
        0x0000_0000,
        0x8000_0000,
        0x7fff_ffff,
        0x1234_5678,
        0x0000_0001,
        0xffff_fffe,
        0xdead_beef,
    ];
    const CMD_CASES: [u32; 6] = [0, 1, 2, 3, 0xffff_ffff, 0x7fff_ffff];
    const RIDER_INDICES: [u32; 8] = [0, 1, 2, 3, 5, 0xffff_ffff, 0x8000_0000, 7];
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
    const KINDS: [u32; 4] = [0, 1, 2, 0];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn gated(c: &mut Cpu, target: u32, arg_words: usize) {
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        let base = JOURNAL.wrapping_add(0x40 * (n & 0xf));
        let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, &r) in regs.iter().take(arg_words).enumerate() {
            c.bus.write64(base.wrapping_add(8 * i as u32), c.g[r][0]);
        }
        fakes::fake_call(c, target);
        let zero = c.bus.read32(CTRL_ZERO);
        let mut v = c.g[V0][0];
        if n < 32 && (zero >> n) & 1 != 0 {
            v = 0;
        }
        if c.bus.read32(CTRL_HI_ORD) == n {
            v |= (c.bus.read32(CTRL_HI_BITS) as u64) << 32;
        }
        c.g[V0][0] = v;
        if c.bus.read32(CTRL_UNWIND) == n {
            c.pc = 0xdead_0000;
        }
    }

    fn fake_arity2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_arity2),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        gated(c, VT_ARITY2, 2);
    }

    fn fake_arity1(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_arity1),
                ssx3_ee::s01::f_001406c8__generated,
            );
        }
        gated(c, VT_ARITY1, 1);
    }

    fn fake_rail(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_rail), ssx3_ee::s11::f_00358b28__generated);
        }
        gated(c, RAIL_ADD, 2);
    }

    fn fake_nis_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_nis_hash),
                ssx3_ee::s07::f_00278ed0__generated,
            );
        }
        gated(c, NIS_ADD_BY_HASH, 7);
    }

    fn fake_nis_cat(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_nis_cat),
                ssx3_ee::s07::f_00278e50__generated,
            );
        }
        gated(c, NIS_ADD_BY_CATEGORY, 8);
    }

    fn fake_nis_ready(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_nis_ready),
                ssx3_ee::s07::f_00278f38__generated,
            );
        }
        gated(c, NIS_READY, 2);
    }

    fn fake_nis_play(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_nis_play),
                ssx3_ee::s07::f_00278f68__generated,
            );
        }
        gated(c, NIS_PLAY, 4);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_arity2,
                prev_cell(fake_arity2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C8),
                fake_arity1,
                prev_cell(fake_arity1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00358B28),
                fake_rail,
                prev_cell(fake_rail),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278ED0),
                fake_nis_hash,
                prev_cell(fake_nis_hash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278E50),
                fake_nis_cat,
                prev_cell(fake_nis_cat),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278F38),
                fake_nis_ready,
                prev_cell(fake_nis_ready),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278F68),
                fake_nis_play,
                prev_cell(fake_nis_play),
            );
        });
        put32(c, GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            put32(c, LUNO_NIL.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn seed_ctrl(c: &mut Cpu, unwind: u32, zero: u32, hi_ord: u32, hi_bits: u32) {
        put32(c, CTRL_COUNT, 0);
        put32(c, CTRL_UNWIND, unwind);
        put32(c, CTRL_ZERO, zero);
        put32(c, CTRL_HI_ORD, hi_ord);
        put32(c, CTRL_HI_BITS, hi_bits);
    }

    fn seed_kinds(c: &mut Cpu, off: u32) {
        for (k, &v) in KINDS.iter().enumerate() {
            put32(c, GAME_GP.wrapping_add(off).wrapping_add(4 * k as u32), v);
        }
    }

    fn put_record(c: &mut Cpu, i: u32, idx: u32, val: u32, kind: u32) {
        let p = PARAMS.wrapping_add(16 * i);
        put32(c, p, idx);
        put32(c, p.wrapping_add(4), val);
        put32(c, p.wrapping_add(0x0c), kind);
    }

    fn seed_fixed_record(c: &mut Cpu, i: u32, idx: u32, val: u32) {
        put_record(c, i, idx, val, KINDS[idx as usize]);
    }

    fn seed_extra_records(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for j in 2..4u32 {
            let idx = if (seed + j) % 2 == 0 { 2 } else { 3 };
            let expected = KINDS[idx as usize];
            let kind = match (seed + j) % 4 {
                0 => expected,
                1 => (expected + 1) % 3,
                2 => (expected + 2) % 3,
                _ => 2,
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
    }

    fn seed_gp_template(c: &mut Cpu, off: u32, flag_off: u32, word0: u32, word1: u32, flag: u32) {
        put32(c, GAME_GP.wrapping_add(off), word0);
        put32(c, GAME_GP.wrapping_add(off).wrapping_add(4), word1);
        put32(c, GAME_GP.wrapping_add(flag_off), flag);
    }

    fn seed_abs_template(
        c: &mut Cpu,
        addr: u32,
        flag_off: u32,
        word0: u32,
        word1: u32,
        word2: u32,
        flag: u32,
    ) {
        put32(c, addr, word0);
        put32(c, addr.wrapping_add(4), word1);
        put32(c, addr.wrapping_add(8), word2);
        put32(c, GAME_GP.wrapping_add(flag_off), flag);
    }

    fn seed_args(c: &mut Cpu, r: &mut Rng, seed: u32, count: u64) {
        let sret_full = high_bits(r, seed) | SRET as u64;
        let params_full = params_high(seed) | PARAMS as u64;
        c.g[A0][0] = sret_full;
        c.g[A1][0] = count;
        c.g[A2][0] = params_full;
        c.g[A3][0] = r.next_u32() as u64;
    }

    /// The manager, world/script-engine pointers, instance records, tag tables, active node,
    /// vtables and rider chain all live inside the private fixture range; the gp globals point
    /// at them.
    fn seed_scene(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, OBJ_A, 0x100 / 4);
        fill(c, r, OBJ_B, 0x100 / 4);
        fill(c, r, ACTIVE, 0x100 / 4);
        fill(c, r, VT, 0x200 / 4);
        fill(c, r, MANAGER, 0x400 / 4);
        fill(c, r, WORLD, 0x100 / 4);
        fill(c, r, WOBJ, 0x100 / 4);
        fill(c, r, RIDERS, 0x200 / 4);
        fill(c, r, RIDER, 0x800 / 4);
        fill(c, r, RIDER_VT, 0x100 / 4);
        fill(c, r, CACHE, 0x100 / 4);
        fill(c, r, SECTIONS, 0x100 / 4);
        fill(c, r, ARRAY, 0x400 / 4);
        fill(c, r, ENTRY0, 0x100 / 4);
        fill(c, r, ENTRY1, 0x100 / 4);
        fill(c, r, TAGTBL, 0x400 / 4);
        fill(c, r, TAGTBL2, 0x400 / 4);

        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, GAME_GP.wrapping_sub(GP_APP), WORLD);
        put32(c, GAME_GP.wrapping_sub(GP_ENGINE), ENGINE);
        put32(c, WORLD.wrapping_add(APP_GAME), WOBJ);
        put32(c, WOBJ.wrapping_add(GAME_AI), RIDERS);
        for i in 0..8u32 {
            put32(c, RIDERS.wrapping_add(AI_RIDERS).wrapping_add(4 * i), RIDER);
        }
        put32(c, RIDER.wrapping_add(RIDER_CORE), RIDER_VT);

        let deltas: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x7ffc, i16::MIN, 0x20];
        let delta = |k: usize| deltas[(seed as usize + k) % deltas.len()] as u16;
        put16(c, VT.wrapping_add(SLOT_IS_TYPE), delta(0));
        put32(c, VT.wrapping_add(SLOT_IS_TYPE + 4), VT_ARITY2);
        put16(c, VT.wrapping_add(SLOT_DELETE), delta(1));
        put32(c, VT.wrapping_add(SLOT_DELETE + 4), VT_ARITY2);
        put16(c, VT.wrapping_add(SLOT_EXPIRE), delta(2));
        put32(c, VT.wrapping_add(SLOT_EXPIRE + 4), VT_ARITY2);
        put16(c, VT.wrapping_add(SLOT_LOSE_FOCUS), delta(3));
        put32(c, VT.wrapping_add(SLOT_LOSE_FOCUS + 4), VT_ARITY1);
        put16(c, VT.wrapping_add(SLOT_GET_ROOT_TRANSFORM), delta(4));
        put32(c, VT.wrapping_add(SLOT_GET_ROOT_TRANSFORM + 4), VT_ARITY1);
        put16(c, RIDER_VT.wrapping_add(SLOT_TRANSPORT), delta(5));
        put32(c, RIDER_VT.wrapping_add(SLOT_TRANSPORT + 4), VT_ARITY2);
        put16(c, RIDER_VT.wrapping_add(SLOT_INIT_FOR_MISSION), delta(6));
        put32(
            c,
            RIDER_VT.wrapping_add(SLOT_INIT_FOR_MISSION + 4),
            VT_ARITY2,
        );
        put32(c, ACTIVE.wrapping_add(NODE_VTABLE), VT);

        put32(
            c,
            OBJ_A.wrapping_add(INSTANCE_ACTIVE),
            if seed % 5 == 0 { 0 } else { ACTIVE },
        );
        put32(
            c,
            OBJ_B.wrapping_add(INSTANCE_ACTIVE),
            if seed % 4 == 0 { 0 } else { ACTIVE },
        );
        put32(c, MANAGER, r.next_u32());
        put32(
            c,
            MANAGER.wrapping_add(MANAGER_INSTANCE),
            if seed % 3 == 0 { 0 } else { OBJ_A },
        );

        put32(c, GAME_GP.wrapping_add(GP_WORLD_CACHE), CACHE);
        put32(c, CACHE, SECTIONS);
        put32(c, SECTIONS.wrapping_add(8), ARRAY);
        for low in 0..256u32 {
            let entry = match low {
                0 | 3 | 4 => ENTRY0,
                2 => ENTRY1,
                _ => 0,
            };
            put32(c, ARRAY.wrapping_add(4 * low), entry);
        }
        put32(c, ENTRY0.wrapping_add(0x1c), TAGTBL);
        put32(c, ENTRY1.wrapping_add(0x1c), TAGTBL2);
        put32(c, TAGTBL, packed(OBJ_A, r.next_u32()));
        put32(c, TAGTBL.wrapping_add(4), packed(OBJ_B, r.next_u32()));
        put32(c, TAGTBL.wrapping_add(8), 0);
        put32(c, TAGTBL.wrapping_add(12), 0x0000_0005);
        put32(c, TAGTBL2, packed(OBJ_B, r.next_u32()));
        put32(c, TAGTBL2.wrapping_add(4), packed(OBJ_A, r.next_u32()));
        put32(c, TAGTBL2.wrapping_add(8), 0);
        put32(c, TAGTBL2.wrapping_add(12), 0);
    }

    fn zero_hi(count_sel: usize) -> (u32, u32, u32) {
        match count_sel % 4 {
            0 => (0, u32::MAX, 0),
            1 => (1, u32::MAX, 0),
            2 => (1, 0, 0xdead_0001),
            _ => (0, u32::MAX, 0),
        }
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

    // --- WScriptFn_Unhide. ---------------------------------------------------------------------
    // Branches: once-init flag clear/set (template word0 overwritten -1 or kept, word1 preserved);
    // count 0/negative/positive (including a positive high-word count with low 1); fill int and
    // float conversion paths; id -1 manager lookup vs tagged (found A/B, missing table entries,
    // zero and low-byte packing); instance 0, active 0, active non-zero; isType false (0), true
    // (hash) and a whole-64 high-only non-zero; delete call; unwinds at isType and delete; nil
    // copy to an aligned slot with whole 64-bit high junk returned. Event back-edges not reached
    // (native code charges no cycles, so the 60 Hz fixture never makes an event due).

    pair!(
        old_unhide,
        new_unhide,
        ssx3_ee::s10::f_002ffd58__generated,
        a_wscript_fn_unhide
    );

    #[test]
    fn wscript_fn_unhide_boundary() {
        fakes::boundary(old_unhide, new_unhide, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_fd58);
            seed_scene(c, &mut r, seed);
            seed_nil(c, &mut r);
            seed_kinds(c, TYPES_UNHIDE);
            let flag = (seed % 2) as u32;
            let id_case = ((seed / 2) % 8) as usize;
            let count_sel = ((seed / 16) % 8) as usize;
            let id = ID_CASES[id_case];
            let word0 = if flag == 0 { r.next_u32() } else { id };
            seed_gp_template(c, 0x2568, 0x2570, word0, r.next_u32(), flag);
            seed_fixed_record(c, 0, 0, id);
            seed_extra_records(c, &mut r, seed);
            let unwind = if id_case == 2 && count_sel % 4 == 0 {
                0
            } else if id_case == 1 && count_sel % 4 == 0 {
                1
            } else {
                u32::MAX
            };
            let (zero, hi_ord, hi_bits) = zero_hi(count_sel);
            seed_ctrl(c, unwind, zero, hi_ord, hi_bits);
            seed_args(c, &mut r, seed, COUNTS[count_sel]);
        });
    }

    // --- WScriptFn_KillRestorable. -------------------------------------------------------------
    // Branches: once-init flag clear/set (word0 -1, word1 default 0 vs kept, byte8 preserved);
    // count/fill variants; id -1/tagged/missing; instance 0 (active word read at null + 0x0c);
    // active 0; active non-zero with expire type 0, 1, 2 and 3; unwind at the expire call; nil
    // copy and whole 64-bit returned sret.

    pair!(
        old_kill_restorable,
        new_kill_restorable,
        ssx3_ee::s10::f_00300418__generated,
        a_wscript_fn_kill_restorable
    );

    #[test]
    fn wscript_fn_kill_restorable_boundary() {
        fakes::boundary(old_kill_restorable, new_kill_restorable, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_0418);
            seed_scene(c, &mut r, seed);
            seed_nil(c, &mut r);
            seed_kinds(c, TYPES_EXPIRE);
            let flag = (seed % 2) as u32;
            let id_case = ((seed / 2) % 8) as usize;
            let count_sel = ((seed / 16) % 8) as usize;
            let expire = (count_sel % 4) as u32;
            let id = ID_CASES[id_case];
            let word0 = if flag == 0 { r.next_u32() } else { id };
            let word1 = if flag == 0 { r.next_u32() } else { expire };
            let byte8 = r.next_u32() as u8;
            let word2 = (r.next_u32() & 0xffff_ff00) | byte8 as u32;
            seed_abs_template(c, 0x004f_bb38, 0x2580, word0, word1, word2, flag);
            seed_fixed_record(c, 0, 0, id);
            seed_fixed_record(c, 1, 1, expire);
            seed_extra_records(c, &mut r, seed);
            let unwind = if count_sel == 4 && id_case == 1 {
                0
            } else {
                u32::MAX
            };
            seed_ctrl(c, unwind, 0, u32::MAX, 0);
            seed_args(c, &mut r, seed, COUNTS[count_sel]);
        });
    }

    // --- WScriptFn_Kill. -----------------------------------------------------------------------
    // Branches: once-init flag clear/set (word0 -1, word1 kept); count/fill variants; id
    // -1/tagged/missing; instance 0 (null active read), active 0 and active non-zero; loseFocus
    // call with varied vtable deltas; unwind at the call; nil copy and whole 64-bit sret.

    pair!(
        old_kill,
        new_kill,
        ssx3_ee::s10::f_003005e8__generated,
        a_wscript_fn_kill
    );

    #[test]
    fn wscript_fn_kill_boundary() {
        fakes::boundary(old_kill, new_kill, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_05e8);
            seed_scene(c, &mut r, seed);
            seed_nil(c, &mut r);
            seed_kinds(c, TYPES_KILL);
            let flag = (seed % 2) as u32;
            let id_case = ((seed / 2) % 8) as usize;
            let count_sel = ((seed / 16) % 8) as usize;
            let id = ID_CASES[id_case];
            let word0 = if flag == 0 { r.next_u32() } else { id };
            seed_gp_template(c, 0x2588, 0x2590, word0, r.next_u32(), flag);
            seed_fixed_record(c, 0, 0, id);
            seed_extra_records(c, &mut r, seed);
            let unwind = if id_case == 1 && count_sel % 4 == 0 {
                0
            } else {
                u32::MAX
            };
            seed_ctrl(c, unwind, 0, u32::MAX, 0);
            seed_args(c, &mut r, seed, COUNTS[count_sel]);
        });
    }

    // --- WScriptFn_ResetRiderAtObject. ---------------------------------------------------------
    // Branches: once-init flag clear/set; count/fill variants; id -1/tagged/missing; rider index
    // negative (0xffffffff, 0x80000000) and non-negative 0..7; instance 0; active 0 (root =
    // instance+0x10) and active non-zero (getRootTransform returns hash, 0, or a whole-64
    // high-only pointer); transport call receives the whole 64-bit root in a1; unwinds at
    // getRootTransform and at transport (skipping the nil copy); nil copy and whole sret.

    pair!(
        old_reset_rider,
        new_reset_rider,
        ssx3_ee::s10::f_00300770__generated,
        a_wscript_fn_reset_rider_at_object
    );

    #[test]
    fn wscript_fn_reset_rider_at_object_boundary() {
        fakes::boundary(old_reset_rider, new_reset_rider, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_0770);
            seed_scene(c, &mut r, seed);
            seed_nil(c, &mut r);
            seed_kinds(c, TYPES_RESET);
            let flag = (seed % 2) as u32;
            let id_case = ((seed / 2) % 8) as usize;
            let count_sel = ((seed / 16) % 8) as usize;
            let rider_sel = (count_sel + id_case) % 8;
            put32(c, MANAGER, RIDER_INDICES[rider_sel]);
            let id = ID_CASES[id_case];
            let word0 = if flag == 0 { r.next_u32() } else { id };
            seed_gp_template(c, 0x2598, 0x25a0, word0, r.next_u32(), flag);
            seed_fixed_record(c, 0, 0, id);
            seed_extra_records(c, &mut r, seed);
            let unwind = if rider_sel == 0 && id_case == 1 {
                0
            } else if rider_sel == 0 && id_case == 2 {
                1
            } else {
                u32::MAX
            };
            let (zero, hi_ord, hi_bits) = zero_hi(count_sel);
            seed_ctrl(c, unwind, zero, hi_ord, hi_bits);
            seed_args(c, &mut r, seed, COUNTS[count_sel]);
        });
    }

    // --- WScriptFn_PlaceRiderAtObject. ---------------------------------------------------------
    // Branches: as ResetRiderAtObject, with the place template/flag and the initForMission
    // vtable slot 0x60.

    pair!(
        old_place_rider,
        new_place_rider,
        ssx3_ee::s10::f_00300948__generated,
        a_wscript_fn_place_rider_at_object
    );

    #[test]
    fn wscript_fn_place_rider_at_object_boundary() {
        fakes::boundary(old_place_rider, new_place_rider, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_0948);
            seed_scene(c, &mut r, seed);
            seed_nil(c, &mut r);
            seed_kinds(c, TYPES_PLACE);
            let flag = (seed % 2) as u32;
            let id_case = ((seed / 2) % 8) as usize;
            let count_sel = ((seed / 16) % 8) as usize;
            let rider_sel = (count_sel + id_case) % 8;
            put32(c, MANAGER, RIDER_INDICES[rider_sel]);
            let id = ID_CASES[id_case];
            let word0 = if flag == 0 { r.next_u32() } else { id };
            seed_gp_template(c, 0x25a8, 0x25b0, word0, r.next_u32(), flag);
            seed_fixed_record(c, 0, 0, id);
            seed_extra_records(c, &mut r, seed);
            let unwind = if rider_sel == 0 && id_case == 1 {
                0
            } else if rider_sel == 0 && id_case == 2 {
                1
            } else {
                u32::MAX
            };
            let (zero, hi_ord, hi_bits) = zero_hi(count_sel);
            seed_ctrl(c, unwind, zero, hi_ord, hi_bits);
            seed_args(c, &mut r, seed, COUNTS[count_sel]);
        });
    }

    // --- WScriptFn_SetRailEnabled. -------------------------------------------------------------
    // Branches: once-init flag clear/set (word0 -1, word1 default 1 vs kept, byte8 preserved);
    // count/fill variants; spline -1 (no call), zero, small, 0x7fffffff and sign-bit/negative
    // ids passed whole sign-extended in a0; cmd 0, 1, 2, 3, -1 and 0x7fffffff; addRail calls
    // with a1 0 and 1; unwind at the call; nil copy and whole sret.

    pair!(
        old_set_rail,
        new_set_rail,
        ssx3_ee::s10::f_00300b20__generated,
        a_wscript_fn_set_rail_enabled
    );

    #[test]
    fn wscript_fn_set_rail_enabled_boundary() {
        fakes::boundary(old_set_rail, new_set_rail, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_0b20);
            seed_scene(c, &mut r, seed);
            seed_nil(c, &mut r);
            seed_kinds(c, TYPES_RAIL);
            let flag = (seed % 2) as u32;
            let mode_case = ((seed / 2) % 6) as usize;
            let k = ((seed / 12) % 8) as usize;
            let count_sel = (k + mode_case) % 8;
            let spline = RAIL_IDS[k];
            let cmd = CMD_CASES[mode_case];
            let word0 = if flag == 0 { r.next_u32() } else { spline };
            let word1 = if flag == 0 { r.next_u32() } else { cmd };
            let byte8 = r.next_u32() as u8;
            let word2 = (r.next_u32() & 0xffff_ff00) | byte8 as u32;
            seed_abs_template(c, 0x004f_bb48, 0x25b4, word0, word1, word2, flag);
            seed_fixed_record(c, 0, 0, spline);
            seed_fixed_record(c, 1, 1, cmd);
            seed_extra_records(c, &mut r, seed);
            let unwind = if (mode_case == 0 || mode_case == 1) && count_sel == 4 && k != 0 {
                0
            } else {
                u32::MAX
            };
            seed_ctrl(c, unwind, 0, u32::MAX, 0);
            seed_args(c, &mut r, seed, COUNTS[count_sel]);
        });
    }

    // --- WScriptFn_PlayScriptList. -------------------------------------------------------------
    // Branches: once-init flag clear/set (word0 -1, word1 default 0 vs kept, byte8 preserved);
    // count/fill variants; cmd 0 (hash add + ready), 1 (category add + ready), 2 (play), 3/-1/
    // 0x7fffffff (nothing); whole sign-extended script ids including 0x80000000/0xdeadbeef in
    // a2; unwinds at the add and at ready; nil copy and whole sret.

    pair!(
        old_play_script_list,
        new_play_script_list,
        ssx3_ee::s10::f_00300c78__generated,
        a_wscript_fn_play_script_list
    );

    #[test]
    fn wscript_fn_play_script_list_boundary() {
        fakes::boundary(
            old_play_script_list,
            new_play_script_list,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_0c78);
                seed_scene(c, &mut r, seed);
                seed_nil(c, &mut r);
                seed_kinds(c, TYPES_NIS);
                let flag = (seed % 2) as u32;
                let mode_case = ((seed / 2) % 6) as usize;
                let k = ((seed / 12) % 8) as usize;
                let count_sel = (k + mode_case) % 8;
                let id = NIS_IDS[k];
                let cmd = CMD_CASES[mode_case];
                let word0 = if flag == 0 { r.next_u32() } else { id };
                let word1 = if flag == 0 { r.next_u32() } else { cmd };
                let byte8 = r.next_u32() as u8;
                let word2 = (r.next_u32() & 0xffff_ff00) | byte8 as u32;
                seed_abs_template(c, 0x004f_bb58, 0x25b8, word0, word1, word2, flag);
                seed_fixed_record(c, 0, 0, id);
                seed_fixed_record(c, 1, 1, cmd);
                seed_extra_records(c, &mut r, seed);
                let unwind = if k == 1 {
                    0
                } else if k == 2 {
                    1
                } else {
                    u32::MAX
                };
                seed_ctrl(c, unwind, 0, u32::MAX, 0);
                seed_args(c, &mut r, seed, COUNTS[count_sel]);
            },
        );
    }
}

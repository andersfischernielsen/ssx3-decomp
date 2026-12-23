//! `seg_1fbe38_9` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-9`): the world-script bind helpers for movie/slot/task/rider/event
//! script functions, in list order.
//!
//! The script manager, world cache tag tables, app/game/AI/rider chain, the script result slot,
//! the `gp`-relative once-init flags and kind tables, and the static default records (including
//! the absolute records at `0x004fbbf0` and `0x004fbc40`) stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'. The bind-block parameter loop
//! has its default block in a Rust `[u32; 3]` value; `MEM_copy` is still called with a stack
//! scratch destination for the call log, but the typed body reads the source words directly and
//! does not read callee-written stack scratch.
//!
//! Floats: the bind block's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`),
//! matching the old bits. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, the discarded register
//! leftovers of the void paths, and event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none. No
//! function is held out of `TYPED`.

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

const MEM_COPY: u32 = 0x003e_6574;
const LUNO_REGISTER_AS_INT: u32 = 0x0022_6610;
const WSCRIPT_MAN_GET_COLLECTED_COUNT: u32 = 0x0030_ba80;
const WSCRIPT_MAN_JUMP_TO_TASK: u32 = 0x0030_a6d8;
const WSCRIPT_MAN_ADVANCE_TO_TASK: u32 = 0x0030_a700;
const WSCRIPT_MAN_PROCESS_COMMAND: u32 = 0x0030_a728;
const WSCRIPT_FN_SET_GAME_PATH: u32 = 0x0030_3d88;
const WSCRIPT_FN_GAME_MODE_MATCHES: u32 = 0x0030_3d90;
const WSCRIPT_FN_EVENT_MATCHES: u32 = 0x0030_3e60;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `gp`-relative globals used by the world-script helpers.
const GP_APP: u32 = 0x848;
const GP_MANAGER: u32 = 0xce8;
const GP_TAG_ROOT: u32 = 0x16c8;

/// `cWScriptMan`: `Being` and the current instance record.
const MANAGER_BEING: u32 = 0x00;
const MANAGER_INSTANCE: u32 = 0x290;

/// `SSXApp` -> game -> AI -> riders[Being].
const APP_GAME: u32 = 0x84;

/// World-cache tag lookup: root -> section table (`+8`) -> section -> tag entries (`+0x1c`).
const SECTIONS_LIST_OFFSET: u32 = 0x08;
const SECTION_TAG_ENTRIES: u32 = 0x1c;

/// `cInstanceRecord` active node and the active node's animation-direction vtable slot.
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;
const NODE_ANIM_DIR_DELTA: u32 = 0xf8;
const NODE_ANIM_DIR_FN: u32 = 0xfc;

/// `cRider`'s `cBeing` subobject at `+0x6c0` and its vtable slot 3 (`isIntersecting`) at
/// `+0x18`/`+0x1c`.
const RIDER_BEING: u32 = 0x6c0;
const BEING_SLOT_DELTA: u32 = 0x18;
const BEING_SLOT_FN: u32 = 0x1c;

/// A luno result slot: type word at `+8`, int value at `+0`.
const LUNO_TYPE: u32 = 0x08;
/// `luno_gLunoNil` (12 bytes at `0x004d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

/// The static 12-byte records that do not live next to their guard word.
const NOP_1440_DEFAULTS: u32 = 0x004f_bbf0;
const PROCESS_DEFAULTS: u32 = 0x004f_bc40;

/// One static bind block: the guard word at `gp + flag`, the default record (8 or 12 bytes) at
/// `src` (gp-relative when `src_is_gp`), and the argument kind table at `gp + kinds`.
#[derive(Clone, Copy)]
struct BindBlock {
    flag: u32,
    src: u32,
    src_is_gp: bool,
    kinds: u32,
    words: usize,
    /// The second default word written on the first call (`None`: left untouched).
    init_word1: Option<u32>,
    /// The fill loop's back-edge resume address.
    loop_head: u32,
}

const NOP_1440: BindBlock = BindBlock {
    flag: 0x25cc,
    src: NOP_1440_DEFAULTS,
    src_is_gp: false,
    kinds: 0xb88,
    words: 3,
    init_word1: Some(1),
    loop_head: 0x0030_14d0,
};

const GET_COLLECTED_COUNT: BindBlock = BindBlock {
    flag: 0x25d8,
    src: 0x25d0,
    src_is_gp: true,
    kinds: 0xb90,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_15d0,
};

const GET_OBJECT_SLOT31: BindBlock = BindBlock {
    flag: 0x25f8,
    src: 0x25f0,
    src_is_gp: true,
    kinds: 0xba0,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_18b0,
};

const JUMP_TO_TASK: BindBlock = BindBlock {
    flag: 0x2608,
    src: 0x2600,
    src_is_gp: true,
    kinds: 0xbb0,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_1bf8,
};

const GOTO_TASK: BindBlock = BindBlock {
    flag: 0x2618,
    src: 0x2610,
    src_is_gp: true,
    kinds: 0xbb8,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_1cf0,
};

const HAS_RIDER_VISITED: BindBlock = BindBlock {
    flag: 0x2628,
    src: 0x2620,
    src_is_gp: true,
    kinds: 0xbc0,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_1df8,
};

const NOP_1F48: BindBlock = BindBlock {
    flag: 0x2638,
    src: 0x2630,
    src_is_gp: true,
    kinds: 0xbc8,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_1fb8,
};

const IS_GAME_MODE: BindBlock = BindBlock {
    flag: 0x2650,
    src: 0x2648,
    src_is_gp: true,
    kinds: 0xbe0,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_26f0,
};

const IS_EVENT: BindBlock = BindBlock {
    flag: 0x2670,
    src: 0x2668,
    src_is_gp: true,
    kinds: 0xbf0,
    words: 2,
    init_word1: None,
    loop_head: 0x0030_28e0,
};

const PROCESS_COMMAND: BindBlock = BindBlock {
    flag: 0x2684,
    src: PROCESS_DEFAULTS,
    src_is_gp: false,
    kinds: 0xc00,
    words: 3,
    init_word1: Some(0),
    loop_head: 0x0030_2b40,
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

fn defaults_addr(gp: u32, b: &BindBlock) -> u32 {
    if b.src_is_gp {
        gp.wrapping_add(b.src)
    } else {
        b.src
    }
}

/// First-call initialisation of a bind block's static default record: word 0 becomes `-1`, the
/// optional second word its init value, and the guard word `1`. The trailing byte at `+8` is
/// copied through unchanged in the old body, so the record content stays as seeded.
fn init_bind_block(c: &mut Cpu, gp: u32, b: &BindBlock) -> u32 {
    let src = defaults_addr(gp, b);
    if rd32(c, gp.wrapping_add(b.flag)) == 0 {
        c.sw(src, 0xffff_ffff);
        if let Some(w1) = b.init_word1 {
            c.sw(src.wrapping_add(4), w1 as u64);
        }
        c.sw(gp.wrapping_add(b.flag), 1);
    }
    src
}

/// The bind-block parameter loop: each record is `{ index, raw value, 12 bytes, kind }`; a
/// `cvt.s.w` store is used when the kind table expects a float (2) and the record kind differs.
fn fill_block(c: &mut Cpu, gp: u32, b: &BindBlock, block: &mut [u32; 3], count: u64, params: u64) {
    if (count as i64) <= 0 {
        return;
    }
    let kinds = gp.wrapping_add(b.kinds);
    let mut remaining = count;
    let mut rec = params as u32;
    loop {
        let index = rd32(c, rec);
        let kind = rd32(c, rec.wrapping_add(0x0c));
        let expected = rd32(c, kinds.wrapping_add(index.wrapping_shl(2)));
        let raw = rd32(c, rec.wrapping_add(0x04));
        let bits = if kind == expected || expected != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        if (index as usize) < b.words {
            block[index as usize] = bits;
        } else {
            (c.hooks.fatal)(
                c,
                b.loop_head,
                "wscript argument index outside the bind block",
            );
            return;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        if remaining == 0 {
            break;
        }
        rec = rec.wrapping_add(0x10);
        if event_due(c) {
            deliver_event_here(c, b.loop_head);
        }
    }
}

/// The shared prologue of a bind block: initialise the default record, read its words, call
/// `MEM_copy(dst, src, len)` with the old frame's `frame+0x10` scratch destination, and fill the
/// block from the argument list.
fn prepare_bind_block(
    c: &mut Cpu,
    gp: u32,
    b: &BindBlock,
    count: u64,
    params: u64,
    frame: u32,
) -> R<[u32; 3]> {
    let src = init_bind_block(c, gp, b);
    let mut block = [0u32; 3];
    for i in 0..b.words {
        block[i] = rd32(c, src.wrapping_add(4 * i as u32));
    }
    let dst = frame.wrapping_add(0x10);
    let len = 4 * b.words as u32;
    gcall(c, MEM_COPY, &[dst, src, len][..])?;
    fill_block(c, gp, b, &mut block, count, params);
    Ok(block)
}

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old unaligned 8-byte store followed
/// by the 32-bit store of the third word.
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
        index << 2
    }
}

/// Set the luno result slot `self + 8` to type 1, call `LUNO_REGISTER_AS_INT(self)` and store
/// the low word of `value` at the returned pointer.
fn store_int_result(c: &mut Cpu, self_full: u64, value: u64) -> R<()> {
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), 1);
    let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(ptr, value);
    Ok(())
}

// --- WScriptFn_Nop_1440 (0x301440). ------------------------------------------------------------

/// `Result* WScriptFn_Nop_1440(Result* out, int n, Arg* params)` (0x301440): bind the 12-byte
/// block (default `-1, 1, ...` set once), then copy the static nil result into `out` and return
/// the whole incoming `out`.
pub fn wscript_fn_nop_1440(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let _block = prepare_bind_block(c, gp, &NOP_1440, count, params, frame)?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_GetCollectedCount (0x301560). ---------------------------------------------------

/// `Result* WScriptFn_GetCollectedCount(Result* self, int n, Arg* params)` (0x301560): bind the
/// 8-byte pool-id block (default `-1`), then store `WScriptMan_GetCollectedCount(manager, id)`
/// (or 0 for id `-1`) as an int result in `self` and return the whole incoming `self`.
pub fn wscript_fn_get_collected_count(
    c: &mut Cpu,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &GET_COLLECTED_COUNT, count, params, frame)?;
        let id = block[0];
        let value = if id == 0xffff_ffff {
            0
        } else {
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            let collected = call_full(
                c,
                WSCRIPT_MAN_GET_COLLECTED_COUNT,
                [sx(manager), sx(id), 0, 0, 0, 0, 0, 0],
            )?;
            collected as u32
        };
        store_int_result(c, self_full, value as u64)?;
        Ok(self_full)
    })
}

// --- WScriptFn_GetObjectSlot31 (0x301830). -----------------------------------------------------

/// `Result* WScriptFn_GetObjectSlot31(Result* self, int n, Arg* params)` (0x301830): bind the
/// 8-byte instance-id block (default `-1`), resolve the instance, call the active node's
/// animation-direction method (`vt+0xf8`) with the signed slot delta, or store 0 when the
/// instance or active node is missing; store as an int result in `self`, return `self`.
pub fn wscript_fn_get_object_slot31(
    c: &mut Cpu,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &GET_OBJECT_SLOT31, count, params, frame)?;
        let object = lookup_instance(c, gp, block[0]);
        let value = if object == 0 {
            0
        } else {
            let active = rd32(c, object.wrapping_add(INSTANCE_ACTIVE_NODE));
            if active == 0 {
                0
            } else {
                let vt = rd32(c, active.wrapping_add(NODE_VTABLE));
                let delta = c.lh(vt.wrapping_add(NODE_ANIM_DIR_DELTA)) as u32;
                let target = rd32(c, vt.wrapping_add(NODE_ANIM_DIR_FN));
                let this = sx(active.wrapping_add(delta));
                let result = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
                result as u32
            }
        };
        store_int_result(c, self_full, value as u64)?;
        Ok(self_full)
    })
}

// --- WScriptFn_JumpToTask / WScriptFn_GotoTask (0x301b88 / 0x301c80). --------------------------

/// The shared task-command body: bind the 8-byte task-id block (default `-1`), call the manager
/// task selector `man_fn(manager, id)`, then store int 0 in `self` and return `self`.
fn task_body(
    c: &mut Cpu,
    b: &BindBlock,
    man_fn: u32,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, b, count, params, frame)?;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        call_full(c, man_fn, [sx(manager), sx(block[0]), 0, 0, 0, 0, 0, 0])?;
        store_int_result(c, self_full, 0)?;
        Ok(self_full)
    })
}

/// `Result* WScriptFn_JumpToTask(Result* self, int n, Arg* params)` (0x301b88): bind the task id
/// block and call `WScriptMan_JumpToTask` (0x30a6d8); returns int 0 in `self`.
pub fn wscript_fn_jump_to_task(c: &mut Cpu, self_full: u64, count: u64, params: u64) -> R<u64> {
    task_body(
        c,
        &JUMP_TO_TASK,
        WSCRIPT_MAN_JUMP_TO_TASK,
        self_full,
        count,
        params,
    )
}

/// `Result* WScriptFn_GotoTask(Result* self, int n, Arg* params)` (0x301c80): bind the task id
/// block and call `WScriptMan_AdvanceToTask` (0x30a700); returns int 0 in `self`.
pub fn wscript_fn_goto_task(c: &mut Cpu, self_full: u64, count: u64, params: u64) -> R<u64> {
    task_body(
        c,
        &GOTO_TASK,
        WSCRIPT_MAN_ADVANCE_TO_TASK,
        self_full,
        count,
        params,
    )
}

// --- WScriptFn_HasRiderVisited (0x301d78). -----------------------------------------------------

/// `Result* WScriptFn_HasRiderVisited(Result* self, int n, Arg* params)` (0x301d78): bind the
/// 8-byte instance-id block (default `-1`), resolve the instance, ask the being's virtual
/// `isIntersecting(this, instance)` (`riderEntry+0x6c0`, vtable slot at `+0x18`) whether the
/// rider has visited it, and store 1 or 0 as an int result in `self`; return `self`.
pub fn wscript_fn_has_rider_visited(
    c: &mut Cpu,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &HAS_RIDER_VISITED, count, params, frame)?;
        let instance = lookup_instance(c, gp, block[0]);
        let mut hit = false;
        if instance != 0 {
            let app = rd32(c, gp.wrapping_sub(GP_APP));
            let game = rd32(c, app.wrapping_add(APP_GAME));
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            let being = rd32(c, manager.wrapping_add(MANAGER_BEING));
            let ai = game_ai(c, game);
            let rider = ai_rider(c, ai, being);
            let vt = rd32(c, rider.wrapping_add(RIDER_BEING));
            let this_base = if rider == 0 {
                sx(RIDER_BEING)
            } else {
                sx(rider.wrapping_add(RIDER_BEING))
            };
            let delta = c.lh(vt.wrapping_add(BEING_SLOT_DELTA)) as u32;
            let target = rd32(c, vt.wrapping_add(BEING_SLOT_FN));
            let this = sx((this_base as u32).wrapping_add(delta));
            let result = call_full(c, target, [this, sx(instance), sx(delta), 0, 0, 0, 0, 0])?;
            hit = result != 0;
        }
        store_int_result(c, self_full, hit as u64)?;
        Ok(self_full)
    })
}

// --- WScriptFn_Nop_1f48 (0x301f48). ------------------------------------------------------------

/// `Result* WScriptFn_Nop_1f48(Result* out, int n, Arg* params)` (0x301f48): bind the 8-byte
/// game-path block (default `-1`), call the empty `setGamePath` helper (0x303d88), then copy the
/// static nil result into `out` and return the whole incoming `out`.
pub fn wscript_fn_nop_1f48(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &NOP_1F48, count, params, frame)?;
        call_full(
            c,
            WSCRIPT_FN_SET_GAME_PATH,
            [sx(block[0]), 0, 0, 0, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_IsGameMode / WScriptFn_IsEvent (0x302680 / 0x302870). ---------------------------

/// The shared bind-match body: bind the 8-byte id block (default `-1`), call the predicate
/// `matches(id)`, then store its low word as an int result in `self` and return `self`.
fn bind_match_body(
    c: &mut Cpu,
    b: &BindBlock,
    matches: u32,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, b, count, params, frame)?;
        let result = call_full(c, matches, [sx(block[0]), 0, 0, 0, 0, 0, 0, 0])?;
        store_int_result(c, self_full, result)?;
        Ok(self_full)
    })
}

/// `Result* WScriptFn_IsGameMode(Result* self, int n, Arg* params)` (0x302680): bind the id
/// block and call `WScriptFn_GameModeMatches` (0x303d90), storing the result as an int in `self`.
pub fn wscript_fn_is_game_mode(c: &mut Cpu, self_full: u64, count: u64, params: u64) -> R<u64> {
    bind_match_body(
        c,
        &IS_GAME_MODE,
        WSCRIPT_FN_GAME_MODE_MATCHES,
        self_full,
        count,
        params,
    )
}

/// `Result* WScriptFn_IsEvent(Result* self, int n, Arg* params)` (0x302870): bind the id block
/// and call `WScriptFn_EventMatches` (0x303e60), storing the result as an int in `self`.
pub fn wscript_fn_is_event(c: &mut Cpu, self_full: u64, count: u64, params: u64) -> R<u64> {
    bind_match_body(
        c,
        &IS_EVENT,
        WSCRIPT_FN_EVENT_MATCHES,
        self_full,
        count,
        params,
    )
}

// --- WScriptFn_ProcessCommand (0x302ac0). ------------------------------------------------------

/// `Result* WScriptFn_ProcessCommand(Result* out, int n, Arg* params)` (0x302ac0): bind the
/// 12-byte process-command block (default `-1, 0, ...` set once), call
/// `WScriptMan_ProcessCommand(manager, id, cmd)` (0x30a728), then copy the static nil result into
/// `out` and return the whole incoming `out`.
pub fn wscript_fn_process_command(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &PROCESS_COMMAND, count, params, frame)?;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        call_full(
            c,
            WSCRIPT_MAN_PROCESS_COMMAND,
            [sx(manager), sx(block[0]), sx(block[1]), 0, 0, 0, 0, 0],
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

fn a_wscript_fn_nop_1440(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_nop_1440(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_collected_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_collected_count(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_object_slot31(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_object_slot31(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_jump_to_task(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_jump_to_task(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_goto_task(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_goto_task(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_has_rider_visited(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_has_rider_visited(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_nop_1f48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_nop_1f48(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_is_game_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_is_game_mode(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_is_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_is_event(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_process_command(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_process_command(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_1440, a_wscript_fn_nop_1440, "WScriptFn_Nop_1440"),
    (
        0x0030_1560,
        a_wscript_fn_get_collected_count,
        "WScriptFn_GetCollectedCount",
    ),
    (
        0x0030_1830,
        a_wscript_fn_get_object_slot31,
        "WScriptFn_GetObjectSlot31",
    ),
    (
        0x0030_1b88,
        a_wscript_fn_jump_to_task,
        "WScriptFn_JumpToTask",
    ),
    (0x0030_1c80, a_wscript_fn_goto_task, "WScriptFn_GotoTask"),
    (
        0x0030_1d78,
        a_wscript_fn_has_rider_visited,
        "WScriptFn_HasRiderVisited",
    ),
    (0x0030_1f48, a_wscript_fn_nop_1f48, "WScriptFn_Nop_1f48"),
    (
        0x0030_2680,
        a_wscript_fn_is_game_mode,
        "WScriptFn_IsGameMode",
    ),
    (0x0030_2870, a_wscript_fn_is_event, "WScriptFn_IsEvent"),
    (
        0x0030_2ac0,
        a_wscript_fn_process_command,
        "WScriptFn_ProcessCommand",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const AI_RIDERS: u32 = 0x28;

    use crate::abi::arg;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_9`).
    const GATE: u32 = DATA + 0x4500;
    const MAGIC: u32 = 0x5e31_000e;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x3_ff00;
    const SELF: u32 = FX + 0x100;
    const MANAGER: u32 = FX + 0x400;
    const PARAMS: u32 = FX + 0x1000;
    const APP: u32 = FX + 0x2000;
    const GAME: u32 = FX + 0x2100;
    const AI: u32 = FX + 0x2200;
    const RIDER: u32 = FX + 0x2400;
    const RIDER_VT: u32 = FX + 0x2c00;
    const TAGS: u32 = FX + 0x3000;
    const TAGS_Q: u32 = FX + 0x3100;
    const SECTIONS: u32 = FX + 0x3200;
    const SECTION: u32 = FX + 0x3700;
    const TAG_ENTRIES: u32 = FX + 0x3800;
    const OBJECT: u32 = FX + 0x3c00;
    const ACTIVE: u32 = FX + 0x3d00;
    const OBJECT_VT: u32 = FX + 0x3e00;

    /// The real empty leaf returning 0 used for the `isIntersecting` miss path.
    const RETURN_ZERO_LEAF: u32 = 0x0014_06c0;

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

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn seed_self(c: &mut Cpu, r: &mut Rng, seed: u32) -> u64 {
        fill(c, r, SELF, 0x100 / 4);
        high_bits(r, seed) | SELF as u64
    }

    fn seed_globals(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, GAME_GP.wrapping_add(GP_TAG_ROOT), TAGS);
        for i in 0..3u32 {
            put32(c, LUNO_NIL + 4 * i, r.next_u32());
        }
    }

    fn pick_count(seed: u32) -> u64 {
        [
            0u64,
            1,
            2,
            3,
            4,
            u64::MAX,
            0x8000_0000_0000_0000,
            0x0000_0001_0000_0001,
        ][(seed % 8) as usize]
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

    fn src_addr(b: &BindBlock) -> u32 {
        if b.src_is_gp {
            GAME_GP.wrapping_add(b.src)
        } else {
            b.src
        }
    }

    /// Seed the static defaults, guard word, kind table and fill records for one bind block.
    /// Kinds `[0, 2, 2, 1]` plus record kinds `0`/`3` exercise int match, int `expected != 2`
    /// and the `cvt.s.w` float path.
    fn seed_bind(c: &mut Cpu, r: &mut Rng, seed: u32, b: &BindBlock, desired0: u32, desired1: u32) {
        let kinds = [0u32, 2, 2, 1];
        let src = src_addr(b);
        put32(c, src, desired0);
        put32(c, src.wrapping_add(4), desired1);
        if b.words > 2 {
            put32(c, src.wrapping_add(8), r.next_u32());
        }
        let flag = if seed % 7 == 0 { 0 } else { 1 };
        put32(c, GAME_GP.wrapping_add(b.flag), flag);
        for k in 0..4u32 {
            put32(
                c,
                GAME_GP.wrapping_add(b.kinds).wrapping_add(4 * k),
                kinds[k as usize],
            );
        }
        let count = pick_count(seed);
        fill(c, r, PARAMS, 0x100 / 4);
        let iters = loop_iters(count).min(4);
        for j in 0..iters {
            let (index, value, kind) = match j {
                0 => (0, desired0, kinds[0]),
                1 => (1, desired1, 0),
                2 => (if b.words > 2 { 2 } else { 1 }, r.next_u32(), 3),
                _ => (0, desired0, 3),
            };
            let rec = PARAMS + 16 * j;
            put32(c, rec, index);
            put32(c, rec.wrapping_add(4), value);
            put32(c, rec.wrapping_add(0x0c), kind);
        }
        c.g[A1][0] = count;
        c.g[A2][0] = params_high(seed) | PARAMS as u64;
    }

    /// Seed the tag chain for a lookup id category, returning the desired low-word id.
    /// Categories: 0 manager instance OBJECT, 1 manager instance 0, 2 section null, 3 section
    /// with zero tag, 4 section with the OBJECT tag, 5 section with a low-only tag (index 0).
    fn seed_lookup(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        put32(c, GAME_GP.wrapping_add(GP_TAG_ROOT), TAGS);
        put32(c, TAGS, TAGS_Q);
        put32(c, TAGS_Q.wrapping_add(SECTIONS_LIST_OFFSET), SECTIONS);
        put32(c, SECTION.wrapping_add(SECTION_TAG_ENTRIES), TAG_ENTRIES);
        let cat = seed % 6;
        let id = if cat <= 1 {
            0xffff_ffff
        } else {
            let low = r.next_u32() & 0xff;
            let high = r.next_u32() & 0xff;
            (high << 8) | low
        };
        let mut instance = 0u32;
        match cat {
            0 => {
                instance = if (seed / 6) % 2 == 0 { OBJECT } else { 0 };
            }
            1 => instance = 0,
            2 => {}
            3 => {
                let low = id & 0xff;
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
            }
            4 => {
                let low = id & 0xff;
                let high = (id >> 8) & 0xff;
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                let index = OBJECT >> 2;
                put32(
                    c,
                    TAG_ENTRIES.wrapping_add(4 * high),
                    (index << 8) | (r.next_u32() & 0xff),
                );
                instance = OBJECT;
            }
            _ => {
                let low = id & 0xff;
                let high = (id >> 8) & 0xff;
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                put32(c, TAG_ENTRIES.wrapping_add(4 * high), r.next_u32() & 0xff);
            }
        }
        fill(c, r, MANAGER, 0x400 / 4);
        let being = (seed / 6) % 4;
        put32(c, MANAGER.wrapping_add(MANAGER_BEING), being);
        put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), instance);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        id
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn fake_cast_int(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_cast_int),
                ssx3_ee::s05::f_00226610__generated,
            );
        }
        let a0 = arg(c, 0);
        c.g[V0][0] = sx(a0.wrapping_add(0x40));
        c.pc = c.g[RA][0] as u32;
    }

    /// Hash only the argument lanes the real callee takes, so stale registers left by the old
    /// body (`a2` after the fill loop) never make the two sides differ.
    fn fake_hash(args: &[u32]) -> u32 {
        let mut v = 0u32;
        for (i, &a) in args.iter().enumerate() {
            let term = if i == 0 {
                a.wrapping_mul(0x9e37_79b9)
            } else {
                a.rotate_left(6 * i as u32 + 1)
            };
            v = v.wrapping_add(term);
        }
        v ^ 0x5f37_5a5a
    }

    macro_rules! gated_hash_fake {
        ($name:ident, $generated:path, [$($lane:expr),* $(,)?]) => {
            fn $name(c: &mut Cpu) {
                if !gated(c) {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let v = fake_hash(&[$(arg(c, $lane)),*]);
                c.g[V0][0] = sx(if v == 0 { 1 } else { v });
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // `WScriptMan_GetCollectedCount(manager, id)`: reads a0, a1.
    gated_hash_fake!(
        fake_collected_count,
        ssx3_ee::s10::f_0030ba80__generated,
        [0, 1]
    );
    // `WScriptMan_JumpToTask(manager)` / `GotoTask(manager)`: read a0 and forward a1.
    gated_hash_fake!(
        fake_jump_to_task,
        ssx3_ee::s10::f_0030a6d8__generated,
        [0, 1]
    );
    gated_hash_fake!(fake_goto_task, ssx3_ee::s10::f_0030a700__generated, [0, 1]);
    // `WScriptMan_ProcessCommand(manager, id, cmd)`: reads a0, a1, a2.
    gated_hash_fake!(
        fake_process_command,
        ssx3_ee::s10::f_0030a728__generated,
        [0, 1, 2]
    );
    // `WScriptFn_GameModeMatches(mode)` / `EventMatches(event)`: read a0 only.
    gated_hash_fake!(
        fake_game_mode_matches,
        ssx3_ee::s10::f_00303d90__generated,
        [0]
    );
    gated_hash_fake!(fake_event_matches, ssx3_ee::s10::f_00303e60__generated, [0]);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226610),
                fake_cast_int,
                prev_cell(fake_cast_int),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030BA80),
                fake_collected_count,
                prev_cell(fake_collected_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A6D8),
                fake_jump_to_task,
                prev_cell(fake_jump_to_task),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A700),
                fake_goto_task,
                prev_cell(fake_goto_task),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A728),
                fake_process_command,
                prev_cell(fake_process_command),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00303D90),
                fake_game_mode_matches,
                prev_cell(fake_game_mode_matches),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00303E60),
                fake_event_matches,
                prev_cell(fake_event_matches),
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

    // --- WScriptFn_Nop_1440. --------------------------------------------------------------------
    // Branches: first-call static init (word 1 set to 1, word 2 preserved) vs already
    // initialised; parameter count 0/negative/positive and a positive high-word count whose
    // 32-bit loop counter is 1; fill int match, int expected != 2, and float conversion paths;
    // static nil copy to an aligned out slot; whole 64-bit returned out pointer.

    pair!(
        old_nop_1440,
        new_nop_1440,
        ssx3_ee::s10::f_00301440__generated,
        a_wscript_fn_nop_1440
    );

    #[test]
    fn wscript_fn_nop_1440_boundary() {
        fakes::boundary(old_nop_1440, new_nop_1440, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_1440, 0x0030_1440);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &NOP_1440, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_GetCollectedCount. -----------------------------------------------------------
    // Branches: init vs initialised static, count 0/negative/positive/high-word, fill int/float
    // paths, id -1 (zero result, no manager call) vs other id (manager call and stored collected
    // count low word); type store, castInt pointer store, whole 64-bit returned self.

    pair!(
        old_get_collected_count,
        new_get_collected_count,
        ssx3_ee::s10::f_00301560__generated,
        a_wscript_fn_get_collected_count
    );

    #[test]
    fn wscript_fn_get_collected_count_boundary() {
        fakes::boundary(
            old_get_collected_count,
            new_get_collected_count,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_1560, 0x0030_1560);
                seed_globals(c, &mut r);
                let self_full = seed_self(c, &mut r, seed);
                let desired0 = if seed % 4 == 0 {
                    0xffff_ffff
                } else {
                    let v = r.next_u32();
                    if v == 0xffff_ffff {
                        0
                    } else {
                        v
                    }
                };
                let desired1 = r.next_u32();
                seed_bind(c, &mut r, seed, &GET_COLLECTED_COUNT, desired0, desired1);
                c.g[A0][0] = self_full;
            },
        );
    }

    // --- WScriptFn_GetObjectSlot31. -------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, id -1 vs tagged id; section null, zero
    // tag, valid OBJECT tag and low-only tag; object null, active node null, active node with
    // vtable delta extremes and virtual target (FAKE miss nonzero, RETURN_ZERO_LEAF zero);
    // castInt pointer store and whole 64-bit returned self.

    pair!(
        old_get_object_slot31,
        new_get_object_slot31,
        ssx3_ee::s10::f_00301830__generated,
        a_wscript_fn_get_object_slot31
    );

    #[test]
    fn wscript_fn_get_object_slot31_boundary() {
        fakes::boundary(
            old_get_object_slot31,
            new_get_object_slot31,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_1830, 0x0030_1830);
                seed_globals(c, &mut r);
                let self_full = seed_self(c, &mut r, seed);
                let id = seed_lookup(c, &mut r, seed);
                fill(c, &mut r, OBJECT, 0x40 / 4);
                fill(c, &mut r, ACTIVE, 0x40 / 4);
                fill(c, &mut r, OBJECT_VT, 0x120 / 4);
                let active = match (seed / 6) % 3 {
                    0 => 0,
                    1 => ACTIVE,
                    _ => ACTIVE,
                };
                put32(c, OBJECT.wrapping_add(INSTANCE_ACTIVE_NODE), active);
                put32(c, ACTIVE.wrapping_add(NODE_VTABLE), OBJECT_VT);
                put16(
                    c,
                    OBJECT_VT.wrapping_add(NODE_ANIM_DIR_DELTA),
                    delta_for(seed, &mut r) as u16,
                );
                let target = if (seed / 6) % 2 == 0 {
                    fakes::FAKE
                } else {
                    RETURN_ZERO_LEAF
                };
                put32(c, OBJECT_VT.wrapping_add(NODE_ANIM_DIR_FN), target);
                let desired1 = r.next_u32();
                seed_bind(c, &mut r, seed, &GET_OBJECT_SLOT31, id, desired1);
                c.g[A0][0] = self_full;
            },
        );
    }

    // --- WScriptFn_JumpToTask. ------------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, manager id argument, int 0 result,
    // castInt pointer store and whole 64-bit returned self.

    pair!(
        old_jump_to_task,
        new_jump_to_task,
        ssx3_ee::s10::f_00301b88__generated,
        a_wscript_fn_jump_to_task
    );

    #[test]
    fn wscript_fn_jump_to_task_boundary() {
        fakes::boundary(old_jump_to_task, new_jump_to_task, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_1b88, 0x0030_1b88);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &JUMP_TO_TASK, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_GotoTask. --------------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, manager id argument, int 0 result,
    // castInt pointer store and whole 64-bit returned self.

    pair!(
        old_goto_task,
        new_goto_task,
        ssx3_ee::s10::f_00301c80__generated,
        a_wscript_fn_goto_task
    );

    #[test]
    fn wscript_fn_goto_task_boundary() {
        fakes::boundary(old_goto_task, new_goto_task, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_1c80, 0x0030_1c80);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &GOTO_TASK, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_HasRiderVisited. -------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, id -1 vs tagged id with section null, zero
    // tag, valid OBJECT tag and low-only tag; instance null vs present; rider entry null vs
    // present; being vtable delta extremes; virtual target nonzero (FAKE) vs zero
    // (RETURN_ZERO_LEAF); hit true/false result; castInt pointer store and whole 64-bit self.

    pair!(
        old_has_rider_visited,
        new_has_rider_visited,
        ssx3_ee::s10::f_00301d78__generated,
        a_wscript_fn_has_rider_visited
    );

    #[test]
    fn wscript_fn_has_rider_visited_boundary() {
        fakes::boundary(
            old_has_rider_visited,
            new_has_rider_visited,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_1d78, 0x0030_1d78);
                seed_globals(c, &mut r);
                let self_full = seed_self(c, &mut r, seed);
                let id = seed_lookup(c, &mut r, seed);
                let being = (seed / 6) % 4;
                put32(c, MANAGER.wrapping_add(MANAGER_BEING), being);
                fill(c, &mut r, APP, 0x100 / 4);
                fill(c, &mut r, GAME, 0x20 / 4);
                fill(c, &mut r, AI, 0x80 / 4);
                fill(c, &mut r, RIDER, 0x800 / 4);
                fill(c, &mut r, RIDER_VT, 0x40 / 4);
                put32(c, APP.wrapping_add(APP_GAME), GAME);
                put32(c, GAME.wrapping_add(GAME_AI), AI);
                let rider = if (seed / 6) % 4 == 0 { 0 } else { RIDER };
                put32(c, AI.wrapping_add(4 * being).wrapping_add(AI_RIDERS), rider);
                put32(c, RIDER.wrapping_add(RIDER_BEING), RIDER_VT);
                put16(
                    c,
                    RIDER_VT.wrapping_add(BEING_SLOT_DELTA),
                    delta_for(seed, &mut r) as u16,
                );
                put32(
                    c,
                    RIDER_VT.wrapping_add(BEING_SLOT_FN),
                    if (seed / 6) % 2 == 0 {
                        fakes::FAKE
                    } else {
                        RETURN_ZERO_LEAF
                    },
                );
                let desired1 = r.next_u32();
                seed_bind(c, &mut r, seed, &HAS_RIDER_VISITED, id, desired1);
                c.g[A0][0] = self_full;
            },
        );
    }

    // --- WScriptFn_Nop_1f48. --------------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, empty setGamePath call argument, static
    // nil copy and whole 64-bit returned out pointer.

    pair!(
        old_nop_1f48,
        new_nop_1f48,
        ssx3_ee::s10::f_00301f48__generated,
        a_wscript_fn_nop_1f48
    );

    #[test]
    fn wscript_fn_nop_1f48_boundary() {
        fakes::boundary(old_nop_1f48, new_nop_1f48, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_1f48, 0x0030_1f48);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &NOP_1F48, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_IsGameMode. ------------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, GameModeMatches call argument and result
    // low word, castInt pointer store and whole 64-bit returned self.

    pair!(
        old_is_game_mode,
        new_is_game_mode,
        ssx3_ee::s10::f_00302680__generated,
        a_wscript_fn_is_game_mode
    );

    #[test]
    fn wscript_fn_is_game_mode_boundary() {
        fakes::boundary(old_is_game_mode, new_is_game_mode, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_2680, 0x0030_2680);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &IS_GAME_MODE, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_IsEvent. ---------------------------------------------------------------------
    // Branches: init vs initialised, count/fill paths, EventMatches call argument and result low
    // word, castInt pointer store and whole 64-bit returned self.

    pair!(
        old_is_event,
        new_is_event,
        ssx3_ee::s10::f_00302870__generated,
        a_wscript_fn_is_event
    );

    #[test]
    fn wscript_fn_is_event_boundary() {
        fakes::boundary(old_is_event, new_is_event, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_2870, 0x0030_2870);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &IS_EVENT, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_ProcessCommand. --------------------------------------------------------------
    // Branches: init (word 1 set to 0, word 2 preserved) vs initialised, count/fill paths,
    // ProcessCommand(manager, id, cmd) arguments, static nil copy and whole 64-bit returned out.

    pair!(
        old_process_command,
        new_process_command,
        ssx3_ee::s10::f_00302ac0__generated,
        a_wscript_fn_process_command
    );

    #[test]
    fn wscript_fn_process_command_boundary() {
        fakes::boundary(old_process_command, new_process_command, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_2ac0, 0x0030_2ac0);
            seed_globals(c, &mut r);
            let self_full = seed_self(c, &mut r, seed);
            let (desired0, desired1) = (r.next_u32(), r.next_u32());
            seed_bind(c, &mut r, seed, &PROCESS_COMMAND, desired0, desired1);
            c.g[A0][0] = self_full;
        });
    }
}

//! `seg_1fbe38_11` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-11`): the world-script functions for the crowd-3D add/remove command,
//! the empty helper, game-mode/event matching, the human-rider query, the three pending-request
//! setters, the HUD height target and the passthrough gate hit.
//!
//! The script manager, process, instance records, rider chain, world-cache tables, `gp`-relative
//! statics and `.rodata` match tables stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `gcall`/`call_full` calls by address (same-unit and same-shard callees included) with whole
//! 64-bit argument lanes, so the call logs match the generated bodies'. `MEM_copy` is still called
//! with the old frame's stack scratch destination for the call log, while the typed bind functions
//! keep their parameter block in a Rust array and do not read callee-written stack scratch.
//!
//! Floats: the bind-block argument fill's int-to-float conversion uses [`FpuF32::from_i32`]
//! (`cvt.s.w`), matching the old bits. A script-argument index outside the four-word stack block
//! halts with a diagnostic instead of writing past the old frame. Not reproduced on purpose:
//! cycle charges, guest stack frames and saved registers, stale argument registers for callees
//! that ignore them, FPU register leftovers (no caller reads them; the boundary oracle compares
//! RAM and calls), and event back-edge delivery timing (native code charges no cycles, so the
//! 60 Hz boundary fixtures never make an event due). Kernel services: none. No function is held
//! out of `TYPED`.

use crate::abi::{arg64, ret};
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

// --- Guest functions and data still reached by address. ----------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const LUNO_REGISTER_AS_INT: u32 = 0x0022_6610;
const GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const RIDER_GATE_HIT: u32 = 0x0023_8550;
const WSCRIPT_MAN_SET_PENDING_A: u32 = 0x0030_b4c0;
const WSCRIPT_MAN_SET_PENDING_B: u32 = 0x0030_b4d8;
const WSCRIPT_MAN_SET_PENDING_C: u32 = 0x0030_b4f0;
const WSCRIPT_MAN_SET_HUD_TARGET: u32 = 0x0030_b508;
const CROWD_MAN_ADD: u32 = 0x0034_3c60;
const CROWD_MAN_REMOVE: u32 = 0x0034_3f38;

/// `luno_gLunoNil` (12 bytes at `0x4d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

// --- Guest field offsets and tables. -----------------------------------------------------------

/// `gp - 0x848`: `SSXApp*` (`Game` at `+0x84`, `GameModeMan` at `+0xc0`).
const GP_APP: u32 = 0x0848;
/// `gp + 0xce8`: `cWScriptMan*` (`Being` at `+0`, current instance at `+0x290`).
const GP_MANAGER: u32 = 0x0ce8;
/// `gp + 0xf00`: `TheCrowdMan3d` pointer.
const GP_CROWD_MAN: u32 = 0x0f00;
/// `gp + 0x16c8`: world-cache pointer whose first word leads to the section table.
const GP_WORLD_CACHE: u32 = 0x16c8;

const APP_GAME: u32 = 0x84;
const APP_GAME_MODE_MAN: u32 = 0xc0;

const MANAGER_BEING: u32 = 0x00;
const MANAGER_INST: u32 = 0x290;
const INSTANCE_RID: u32 = 0x78;

/// The world-cache chain: `cache->[0]` is the table header whose `+8` word is the section array;
/// each section's `+0x1c` word is its tag array. A tag's high 24 bits are the word address of
/// the instance record (`memloc << 2`).
const CACHE_HEADER: u32 = 0x00;
const CACHE_SECTIONS: u32 = 0x08;
const SECTION_TAGS: u32 = 0x1c;
const SECTION_INDEX_MASK: u32 = 0xff;
const TAG_MEMLOC_SHIFT: u32 = 8;

const RIDER_CORE: u32 = 0x6c0;
const RIDER_SLOT_DELTA: u32 = 0x48;
const RIDER_SLOT_FN: u32 = 0x4c;

const LUNO_TYPE: u32 = 0x08;

const MODE_TABLE: u32 = 0x0044_65e8;
const MODE_BYTE: u32 = 0x0053_5c11;
const EVENT_TABLE: u32 = 0x0044_6618;
const EVENT_BYTE: u32 = 0x0053_5c12;

const CROWD_BLOCK: u32 = 0x004f_bc70;
const CROWD_FLAG: u32 = 0x26ec;
const CROWD_KINDS: u32 = 0x0c48;
const CROWD_HEAD: u32 = 0x0030_3a80;

const PENDING_A_BLOCK: u32 = 0x004f_bc98;
const PENDING_A_FLAG: u32 = 0x26f4;
const PENDING_A_KINDS: u32 = 0x0c50;
const PENDING_A_HEAD: u32 = 0x0030_4068;

const PENDING_B_BLOCK: u32 = 0x004f_bca8;
const PENDING_B_FLAG: u32 = 0x26f8;
const PENDING_B_KINDS: u32 = 0x0c58;
const PENDING_B_HEAD: u32 = 0x0030_4178;

const PENDING_C_BLOCK: u32 = 0x004f_bcb8;
const PENDING_C_FLAG: u32 = 0x26fc;
const PENDING_C_KINDS: u32 = 0x0c60;
const PENDING_C_HEAD: u32 = 0x0030_4288;

const HUD_BLOCK: u32 = 0x2700;
const HUD_FLAG: u32 = 0x2708;
const HUD_KINDS: u32 = 0x0c68;
const HUD_HEAD: u32 = 0x0030_43a0;

const V07_BLOCK: u32 = 0x2710;
const V07_FLAG: u32 = 0x2718;
const V07_KINDS: u32 = 0x0c70;
const V07_HEAD: u32 = 0x0030_4518;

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

fn read_words(c: &mut Cpu, src: u32, out: &mut [u32]) {
    for (i, w) in out.iter_mut().enumerate() {
        *w = rd32(c, src.wrapping_add((i * 4) as u32));
    }
}

/// The script-argument fill loop shared by the bind functions: `a1` entries of 16 bytes at
/// `params` (`idx`, `val`, -, `type`); each `val` goes into word `idx` of `block` (a float when
/// the kind table at `gp + kinds_off` says 2 and the entry's type differs). `head` is the loop
/// head the event check reports.
fn fill_args(c: &mut Cpu, block: &mut [u32], count: u64, params: u32, kinds_off: u32, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let gp = c.g[GP][0] as u32;
    let kinds_base = gp.wrapping_add(kinds_off);
    let mut remaining = count;
    let mut rec = params;
    loop {
        let index = rd32(c, rec);
        let kind = rd32(c, rec.wrapping_add(0x0c));
        let shifted = index.wrapping_shl(2);
        let expected = rd32(c, kinds_base.wrapping_add(shifted));
        let raw = rd32(c, rec.wrapping_add(0x04));
        let bits = if kind == expected || expected != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        if (index as usize) < block.len() {
            block[index as usize] = bits;
        } else {
            (c.hooks.fatal)(c, head, "wscript argument index outside the bind block");
            return;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        rec = rec.wrapping_add(0x10);
        if remaining == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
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

/// Resolve a non-`-1` world-instance id (`section | tag << 8`) through the world-cache tables, or
/// return 0 when its section or tag is missing.
fn resolve_by_id(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    let cache = rd32(c, gp.wrapping_add(GP_WORLD_CACHE));
    let header = rd32(c, cache.wrapping_add(CACHE_HEADER));
    let sections = rd32(c, header.wrapping_add(CACHE_SECTIONS));
    let section = rd32(
        c,
        sections.wrapping_add((id & SECTION_INDEX_MASK).wrapping_shl(2)),
    );
    if section == 0 {
        return 0;
    }
    let tags = rd32(c, section.wrapping_add(SECTION_TAGS));
    let tag = rd32(
        c,
        tags.wrapping_add((id >> TAG_MEMLOC_SHIFT).wrapping_shl(2)),
    );
    let memloc = tag >> TAG_MEMLOC_SHIFT;
    if memloc == 0 {
        0
    } else {
        memloc.wrapping_shl(2)
    }
}

// --- WScriptFn_Crowd3dControl (0x3039f0). -----------------------------------------------------

/// `Result* WScriptFn_Crowd3dControl(Result* out, int n, Arg* params)` (0x3039f0, `Crowd3dFunc`):
/// bind the 12-byte parameter block at `0x4fbc70` (defaults `InstId = -1`, `Cmd = -1` set once),
/// resolve the target instance (the manager's own instance for `-1`, else a world-cache record),
/// and for command 0 or 1 add or remove its `m_RID` in `TheCrowdMan3d`. Copies the static nil
/// result to `out` and returns `out`.
pub fn wscript_fn_crowd3d_control(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let gp = c.g[GP][0] as u32;
        if rd32(c, gp.wrapping_add(CROWD_FLAG)) == 0 {
            c.sw(CROWD_BLOCK, 0xffff_ffff);
            c.sw(CROWD_BLOCK.wrapping_add(4), 0xffff_ffff);
            c.sw(gp.wrapping_add(CROWD_FLAG), 1);
        }
        let mut block = [0u32; 4];
        read_words(c, CROWD_BLOCK, &mut block[..3]);
        let dst = frame.wrapping_add(0x10);
        c.sw(dst, 0xffff_ffff);
        gcall(c, MEM_COPY, &[dst, CROWD_BLOCK, 0xc])?;
        fill_args(c, &mut block, count, params as u32, CROWD_KINDS, CROWD_HEAD);
        let id = block[0];
        let obj = if id == u32::MAX {
            let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
            rd32(c, manager.wrapping_add(MANAGER_INST))
        } else {
            resolve_by_id(c, gp, id)
        };
        if obj != 0 {
            let cmd = block[1];
            let rid = rd32(c, obj.wrapping_add(INSTANCE_RID));
            if cmd == 0 {
                let crowd = rd32(c, gp.wrapping_add(GP_CROWD_MAN));
                call_full(c, CROWD_MAN_ADD, [sx(crowd), sx(rid), 0, 0, 0, 0, 0, 0])?;
            } else if cmd == 1 {
                let crowd = rd32(c, gp.wrapping_add(GP_CROWD_MAN));
                call_full(c, CROWD_MAN_REMOVE, [sx(crowd), sx(rid), 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_EmptyHelper (0x303d88). --------------------------------------------------------

/// `void WScriptFn_EmptyHelper(void)` (0x303d88): does nothing and returns.
pub fn wscript_fn_empty_helper(_c: &mut Cpu) {}

// --- WScriptFn_GameModeMatches (0x303d90) and EventMatches (0x303e60). -------------------------

/// Shared body of `WScriptFn_GameModeMatches` and `WScriptFn_EventMatches`: `mode < limit` and the
/// BE's table word at `table + 4 * mode` equals the sign-extended byte at `byte_addr`, else 0.
fn ws_mode_table_matches(c: &mut Cpu, mode: u64, limit: u64, table: u32, byte_addr: u32) -> R<u64> {
    if mode >= limit {
        return Ok(0);
    }
    let be = call_full(c, GET_BE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let offset = sx((mode as u32) << 2);
    let word = rd32(c, table.wrapping_add(offset as u32));
    let byte = c.lb(byte_addr) as u32;
    Ok((word == byte) as u64)
}

/// `bool WScriptFn_GameModeMatches(int mode)` (0x303d90): `mode < 4` and
/// `0x4465e8[mode]` equals the signed byte `cGamePath` (`0x535c11`).
pub fn wscript_fn_game_mode_matches(c: &mut Cpu, mode: u64) -> R<u64> {
    ws_mode_table_matches(c, mode, 4, MODE_TABLE, MODE_BYTE)
}

/// `bool WScriptFn_EventMatches(int event)` (0x303e60): `event < 15` and
/// `0x446618[event]` equals the signed byte `cGameEvent` (`0x535c12`).
pub fn wscript_fn_event_matches(c: &mut Cpu, event: u64) -> R<u64> {
    ws_mode_table_matches(c, event, 0xf, EVENT_TABLE, EVENT_BYTE)
}

// --- WScriptFn_IsHumanRider (0x303ec8). -------------------------------------------------------

/// `Result* WScriptFn_IsHumanRider(Result* self)` (0x303ec8, `RiderIsHumanFunc`): the flag is 0
/// when `WScriptMan->Being` is `-1` or is the rider's `cRider` virtual `isComputer` result is 1,
/// else 1; stores type 1 at `self + 8`, the flag through `LunoVMRegister_AsInt(self)` at
/// `self + 0`, and returns `self`.
pub fn wscript_fn_is_human_rider(c: &mut Cpu, self_full: u64) -> R<u64> {
    let self_word = self_full as u32;
    with_frame(c, 0x30, |c, _frame| {
        let gp = c.g[GP][0] as u32;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being = rd32(c, manager.wrapping_add(MANAGER_BEING));
        let mut v0: u64 = 0;
        if being != u32::MAX {
            let app = rd32(c, gp.wrapping_sub(GP_APP));
            let game = rd32(c, app.wrapping_add(APP_GAME));
            let ai = game_ai(c, game);
            let rider = ai_rider(c, ai, being);
            let v1 = rider.wrapping_add(RIDER_CORE);
            let v1 = if rider == 0 { 0 } else { v1 };
            let a0 = v1.wrapping_sub(RIDER_CORE);
            let a0 = if v1 == 0 { 0 } else { a0 };
            let base = a0.wrapping_add(RIDER_CORE);
            let vt = rd32(c, base);
            let delta = c.lh(vt.wrapping_add(RIDER_SLOT_DELTA)) as u32;
            let target = rd32(c, vt.wrapping_add(RIDER_SLOT_FN));
            let this = base.wrapping_add(delta);
            let ret = call_full(c, target, [sx(this), 0, 0, 0, 0, 0, 0, 0])?;
            v0 = ret ^ 1;
        }
        let value = (v0 != 0) as u64;
        c.sw(self_word.wrapping_add(LUNO_TYPE), 1);
        let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(ptr as u32, value);
        Ok(self_full)
    })
}

// --- WScriptFn_SetPendingRequestA/B/C (0x303ff0, 0x304100, 0x304210). -------------------------

/// One of the three static bind blocks of `WScriptFn_SetPendingRequest*`: its flag word at
/// `gp + flag`, its 12-byte defaults block at `block` (`word1_default` is the second default
/// word), the kind table at `gp + kinds`, the fill loop's back-edge head and the setter call.
#[derive(Clone, Copy)]
struct PendingConfig {
    flag: u32,
    block: u32,
    word1_default: u32,
    kinds: u32,
    head: u32,
    setter: u32,
}

const PENDING_A: PendingConfig = PendingConfig {
    flag: PENDING_A_FLAG,
    block: PENDING_A_BLOCK,
    word1_default: 0xffff_ffff,
    kinds: PENDING_A_KINDS,
    head: PENDING_A_HEAD,
    setter: WSCRIPT_MAN_SET_PENDING_A,
};

const PENDING_B: PendingConfig = PendingConfig {
    flag: PENDING_B_FLAG,
    block: PENDING_B_BLOCK,
    word1_default: 0,
    kinds: PENDING_B_KINDS,
    head: PENDING_B_HEAD,
    setter: WSCRIPT_MAN_SET_PENDING_B,
};

const PENDING_C: PendingConfig = PendingConfig {
    flag: PENDING_C_FLAG,
    block: PENDING_C_BLOCK,
    word1_default: 0xffff_ffff,
    kinds: PENDING_C_KINDS,
    head: PENDING_C_HEAD,
    setter: WSCRIPT_MAN_SET_PENDING_C,
};

fn pending_request(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
    cfg: &PendingConfig,
) -> R<u64> {
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let flag_addr = gp.wrapping_add(cfg.flag);
        if rd32(c, flag_addr) == 0 {
            c.sw(cfg.block, 0);
            c.sw(cfg.block.wrapping_add(4), cfg.word1_default as u64);
            c.sw(flag_addr, 1);
        }
        let mut block = [0u32; 4];
        read_words(c, cfg.block, &mut block[..3]);
        let dst = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[dst, cfg.block, 0xc])?;
        fill_args(c, &mut block, count, params as u32, cfg.kinds, cfg.head);
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        call_full(
            c,
            cfg.setter,
            [sx(manager), sx(block[0]), sx(block[1]), 0, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

/// `Result* WScriptFn_SetPendingRequestA(Result* out, int n, Arg* params)` (0x303ff0): bind the
/// 12-byte block at `0x4fbc98` (defaults 0 and -1 set once), then call
/// `WScriptMan_SetPendingRequestA(manager, block[0], block[1])` and copy the nil result.
pub fn wscript_fn_set_pending_request_a(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    pending_request(c, out_full, count, params, &PENDING_A)
}

/// `Result* WScriptFn_SetPendingRequestB(Result* out, int n, Arg* params)` (0x304100): as A over
/// block `0x4fbca8` (defaults 0 and 0), calling `WScriptMan_SetPendingRequestB`.
pub fn wscript_fn_set_pending_request_b(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    pending_request(c, out_full, count, params, &PENDING_B)
}

/// `Result* WScriptFn_SetPendingRequestC(Result* out, int n, Arg* params)` (0x304210): as A over
/// block `0x4fbcb8` (defaults 0 and -1), calling `WScriptMan_SetPendingRequestC`.
pub fn wscript_fn_set_pending_request_c(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    pending_request(c, out_full, count, params, &PENDING_C)
}

// --- WScriptFn_SetHudHeightTarget (0x304320). ------------------------------------------------

/// `Result* WScriptFn_SetHudHeightTarget(Result* out, int n, Arg* params)` (0x304320,
/// `UpdateDisplayHeightFunc`): bind the 8-byte block at `gp + 0x2700` (default `InstId = -1` set
/// once), resolve the target instance (the manager's own instance for `-1`, else a world-cache
/// record) and call `WScriptMan_SetHudHeightTarget(manager, Being, obj)` when found; copy the
/// nil result.
pub fn wscript_fn_set_hud_height_target(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let block_addr = gp.wrapping_add(HUD_BLOCK);
        let flag_addr = gp.wrapping_add(HUD_FLAG);
        if rd32(c, flag_addr) == 0 {
            c.sw(block_addr, 0xffff_ffff);
            c.sw(flag_addr, 1);
        }
        let mut block = [0u32; 4];
        read_words(c, block_addr, &mut block[..2]);
        let dst = frame.wrapping_add(0x10);
        c.sw(dst, 0xffff_ffff);
        gcall(c, MEM_COPY, &[dst, block_addr, 8])?;
        fill_args(c, &mut block, count, params as u32, HUD_KINDS, HUD_HEAD);
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being = rd32(c, manager.wrapping_add(MANAGER_BEING));
        let id = block[0];
        let obj = if id == u32::MAX {
            rd32(c, manager.wrapping_add(MANAGER_INST))
        } else {
            resolve_by_id(c, gp, id)
        };
        if obj != 0 {
            call_full(
                c,
                WSCRIPT_MAN_SET_HUD_TARGET,
                [sx(manager), sx(being), sx(obj), 0, 0, 0, 0, 0],
            )?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_GameModeHandlerV07 (0x3044a8). ------------------------------------------------

/// `Result* WScriptFn_GameModeHandlerV07(Result* out, int n, Arg* params)` (0x3044a8):
/// `PassthroughGateFunc`. Bind the 8-byte block at `gp + 0x2710` (default `GateId = -1` set
/// once), then call `cGameModeMan_riderGateHit(SSXApp->GameModeMan, Being, block[0])` and copy
/// the nil result.
pub fn wscript_fn_game_mode_handler_v07(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let block_addr = gp.wrapping_add(V07_BLOCK);
        let flag_addr = gp.wrapping_add(V07_FLAG);
        if rd32(c, flag_addr) == 0 {
            c.sw(block_addr, 0xffff_ffff);
            c.sw(flag_addr, 1);
        }
        let mut block = [0u32; 4];
        read_words(c, block_addr, &mut block[..2]);
        let dst = frame.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[dst, block_addr, 8])?;
        fill_args(c, &mut block, count, params as u32, V07_KINDS, V07_HEAD);
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        let being = rd32(c, manager.wrapping_add(MANAGER_BEING));
        let game_mode_man = rd32(c, app.wrapping_add(APP_GAME_MODE_MAN));
        call_full(
            c,
            RIDER_GATE_HIT,
            [sx(game_mode_man), sx(being), sx(block[0]), 0, 0, 0, 0, 0],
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

fn a_wscript_fn_crowd3d_control(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_crowd3d_control(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_empty_helper(c: &mut Cpu) {
    wscript_fn_empty_helper(c);
    ret(c);
}

fn a_wscript_fn_game_mode_matches(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_game_mode_matches(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_event_matches(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_event_matches(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_is_human_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_is_human_rider(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_pending_request_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_pending_request_a(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_pending_request_b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_pending_request_b(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_pending_request_c(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_pending_request_c(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_hud_height_target(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_hud_height_target(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_game_mode_handler_v07(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_game_mode_handler_v07(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_39f0,
        a_wscript_fn_crowd3d_control,
        "WScriptFn_Crowd3dControl",
    ),
    (
        0x0030_3d88,
        a_wscript_fn_empty_helper,
        "WScriptFn_EmptyHelper",
    ),
    (
        0x0030_3d90,
        a_wscript_fn_game_mode_matches,
        "WScriptFn_GameModeMatches",
    ),
    (
        0x0030_3e60,
        a_wscript_fn_event_matches,
        "WScriptFn_EventMatches",
    ),
    (
        0x0030_3ec8,
        a_wscript_fn_is_human_rider,
        "WScriptFn_IsHumanRider",
    ),
    (
        0x0030_3ff0,
        a_wscript_fn_set_pending_request_a,
        "WScriptFn_SetPendingRequestA",
    ),
    (
        0x0030_4100,
        a_wscript_fn_set_pending_request_b,
        "WScriptFn_SetPendingRequestB",
    ),
    (
        0x0030_4210,
        a_wscript_fn_set_pending_request_c,
        "WScriptFn_SetPendingRequestC",
    ),
    (
        0x0030_4320,
        a_wscript_fn_set_hud_height_target,
        "WScriptFn_SetHudHeightTarget",
    ),
    (
        0x0030_44a8,
        a_wscript_fn_game_mode_handler_v07,
        "WScriptFn_GameModeHandlerV07",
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
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, GP, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_11`).
    const GATE: u32 = DATA + 0x4520;
    const MAGIC: u32 = 0x5e31_0010;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const OUT: u32 = FX + 0x100;
    const PARAMS: u32 = FX + 0x200;
    const MANAGER: u32 = FX + 0x400;
    const APP: u32 = FX + 0x500;
    const GAME: u32 = FX + 0x600;
    const AI: u32 = FX + 0x700;
    const CACHE: u32 = FX + 0x1000;
    const CACHE_X: u32 = FX + 0x1010;
    const SECTIONS: u32 = FX + 0x1020;
    const SECTION: u32 = FX + 0x2000;
    const TAGS: u32 = FX + 0x2400;
    const OBJ: u32 = FX + 0x8000;
    const CROWD_MAN: u32 = FX + 0x9000;
    const RIDER: u32 = FX + 0x10000;
    const RIDER_REC: u32 = FX + 0x11000;
    const SELF: u32 = FX + 0x12000;

    const ENTRY_CROWD3D: u32 = 0x0030_39f0;
    const ENTRY_EMPTY: u32 = 0x0030_3d88;
    const ENTRY_GAME_MODE: u32 = 0x0030_3d90;
    const ENTRY_EVENT: u32 = 0x0030_3e60;
    const ENTRY_HUMAN: u32 = 0x0030_3ec8;
    const ENTRY_PENDING_A: u32 = 0x0030_3ff0;
    const ENTRY_PENDING_B: u32 = 0x0030_4100;
    const ENTRY_PENDING_C: u32 = 0x0030_4210;
    const ENTRY_HUD: u32 = 0x0030_4320;
    const ENTRY_V07: u32 = 0x0030_44a8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        arm(c);
        r
    }

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, LUNO_NIL, 3);
    }

    fn pick_count(seed: u32) -> u64 {
        match (seed / 12) % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => u64::MAX,
            6 => 0x8000_0000_0000_0000,
            _ => 0x0000_0001_0000_0001,
        }
    }

    fn seed_out_args(c: &mut Cpu, seed: u32, out: u32, count: u64, params: u32) -> u64 {
        let out_full = (if seed % 5 == 0 {
            0x1234_5678_0000_0000u64
        } else {
            0
        }) | out as u64;
        let params_full = (if seed % 7 == 0 {
            0x0000_beef_0000_0000u64
        } else {
            0
        }) | params as u64;
        c.g[A0][0] = out_full;
        c.g[A1][0] = count;
        c.g[A2][0] = params_full;
        out_full
    }

    /// The world-cache chain (`gp+0x16c8`): cache -> header -> section table (`+8`), four present
    /// sections, each with a tag table at `+0x1c` and four tags pointing at `OBJ + 4*t`.
    fn seed_cache(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP.wrapping_add(GP_WORLD_CACHE), CACHE);
        put32(c, CACHE, CACHE_X);
        put32(c, CACHE_X + 8, SECTIONS);
        for sec in 0..4u32 {
            put32(c, SECTIONS + 4 * sec, SECTION + 0x40 * sec);
            put32(c, SECTION + 0x40 * sec + 0x1c, TAGS + 0x10 * sec);
            for t in 0..4u32 {
                let ptr = OBJ + 4 * t;
                let tag = ((ptr >> 2) << 8) | (r.next_u32() & 0xff);
                put32(c, TAGS + 0x10 * sec + 4 * t, tag);
            }
        }
    }

    /// The kind table at `gp + kinds_off` and four 16-byte script-argument records at `params`.
    /// Index 0 (and index 1 of a three-field block) keeps the caller's key words as ints; the last
    /// field varies the kind so the fill loop reaches the int store, the expected-2 float
    /// conversion and the match/non-match arms.
    fn seed_bind_args(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        params: u32,
        fields: usize,
        kinds_off: u32,
        keys: &[u32],
    ) {
        fill(c, r, params, 0x100 / 4);
        let kinds_base = GAME_GP.wrapping_add(kinds_off);
        let mut kinds = [0u32; 3];
        for i in 0..fields {
            kinds[i] = seed.wrapping_add(5 * i as u32) % 3;
            put32(c, kinds_base + 4 * i as u32, kinds[i]);
        }
        for j in 0..4u32 {
            let idx = j % fields as u32;
            let expected = kinds[idx as usize];
            let is_key = idx == 0 || (fields == 3 && idx == 1);
            let (kind, value) = if is_key {
                (expected, keys.get(idx as usize).copied().unwrap_or(0))
            } else {
                let kind = match (seed / 2 + j) % 4 {
                    0 => expected,
                    1 => (expected + 1) % 3,
                    2 => {
                        if expected == 2 {
                            0
                        } else {
                            expected
                        }
                    }
                    _ => (expected + 2) % 3,
                };
                (kind, r.next_u32())
            };
            let rec = params.wrapping_add(16 * j);
            put32(c, rec, idx);
            put32(c, rec + 4, value);
            put32(c, rec + 0x0c, kind);
        }
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, $answer:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                c.g[V0][0] = $answer;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_get_be, s01, f_0014dc80__generated, 0x0080_1234);
    gated_fake!(fake_get_interface, s01, f_0014dd58__generated, 0x0080_5678);
    gated_fake!(fake_pending_a, s10, f_0030b4c0__generated, 1);
    gated_fake!(fake_pending_b, s10, f_0030b4d8__generated, 1);
    gated_fake!(fake_pending_c, s10, f_0030b4f0__generated, 1);
    gated_fake!(fake_hud_target, s10, f_0030b508__generated, 1);
    gated_fake!(fake_rider_gate_hit, s06, f_00238550__generated, 0);
    gated_fake!(fake_crowd_add, s11, f_00343c60__generated, 0);
    gated_fake!(fake_crowd_remove, s11, f_00343f38__generated, 0);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_be,
                prev_cell(fake_get_be),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B4C0),
                fake_pending_a,
                prev_cell(fake_pending_a),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B4D8),
                fake_pending_b,
                prev_cell(fake_pending_b),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B4F0),
                fake_pending_c,
                prev_cell(fake_pending_c),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B508),
                fake_hud_target,
                prev_cell(fake_hud_target),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238550),
                fake_rider_gate_hit,
                prev_cell(fake_rider_gate_hit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00343C60),
                fake_crowd_add,
                prev_cell(fake_crowd_add),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00343F38),
                fake_crowd_remove,
                prev_cell(fake_crowd_remove),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc as u64;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc as u64;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc);
            }
        };
    }

    // --- WScriptFn_Crowd3dControl. ------------------------------------------------------------
    // Branches: static block first-call init (-1/-1, flag set) vs already initialised; parameter
    // count 0, negative and positive (including high-word 1) with the fill loop's int/float paths;
    // id -1 manager-instance path (null and non-null instance), missing section, zero-memloc tag,
    // found instance with command 0 (add), 1 (remove) and other (no call). Not reached: argument
    // index outside the four-word block (typed halts) and event back-edge delivery (no cycles).

    pair!(
        old_crowd3d_control,
        new_crowd3d_control,
        ssx3_ee::s10::f_003039f0__generated,
        a_wscript_fn_crowd3d_control
    );

    #[test]
    fn wscript_fn_crowd3d_control_boundary() {
        fakes::boundary(old_crowd3d_control, new_crowd3d_control, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x39f0, ENTRY_CROWD3D);
            let k = seed / 6;
            let branch = seed % 6;
            let flag_zero = k % 2 == 0;
            let count = pick_count(seed);
            fill(c, &mut r, MANAGER, 0x300 / 4);
            put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
            seed_cache(c, &mut r);
            let (id, cmd) = match branch {
                0 => {
                    let inst = if (k / 2) % 2 == 0 {
                        0
                    } else {
                        OBJ + 4 * (k % 4)
                    };
                    put32(c, MANAGER + MANAGER_INST, inst);
                    (u32::MAX, if k % 3 == 0 { 0 } else { 1 })
                }
                1 => {
                    let sec = k % 4;
                    put32(c, SECTIONS + 4 * sec, 0);
                    put32(c, MANAGER + MANAGER_INST, OBJ);
                    (sec, 0)
                }
                2 => {
                    let sec = k % 4;
                    let t = (k / 4) % 4;
                    put32(c, TAGS + 0x10 * sec + 4 * t, r.next_u32() & 0xff);
                    put32(c, MANAGER + MANAGER_INST, OBJ);
                    (sec | (t << 8), 0)
                }
                3 | 4 => {
                    let sec = k % 4;
                    let t = (k / 4 + branch as u32) % 4;
                    put32(c, MANAGER + MANAGER_INST, OBJ);
                    (sec | (t << 8), branch - 3)
                }
                _ => {
                    let sec = k % 4;
                    let t = (k / 4) % 4;
                    put32(c, MANAGER + MANAGER_INST, OBJ);
                    (
                        sec | (t << 8),
                        if k % 2 == 0 { 2 } else { r.next_u32() % 4 + 3 },
                    )
                }
            };
            fill(c, &mut r, OBJ, 0x200 / 4);
            put32(c, GAME_GP.wrapping_add(GP_CROWD_MAN), CROWD_MAN);
            put32(c, CROWD_BLOCK, id);
            put32(c, CROWD_BLOCK + 4, cmd);
            put32(c, CROWD_BLOCK + 8, r.next_u32());
            put32(
                c,
                GAME_GP.wrapping_add(CROWD_FLAG),
                if flag_zero { 0 } else { r.next_u32() | 1 },
            );
            seed_bind_args(c, &mut r, seed, PARAMS, 3, CROWD_KINDS, &[id, cmd]);
            seed_nil(c, &mut r);
            seed_out_args(c, seed, OUT, count, PARAMS);
            if seed % 7 == 0 {
                c.g[GP][0] = 0xdead_beef_0000_0000 | GAME_GP as u64;
            }
        });
    }

    // --- WScriptFn_EmptyHelper. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Straight-line:
    // v0 is preserved and the return pc is the incoming ra.

    fn old_empty_helper(c: &mut Cpu) {
        ssx3_ee::s10::f_00303d88__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_empty_helper(c: &mut Cpu) {
        a_wscript_fn_empty_helper(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    #[test]
    fn wscript_fn_empty_helper_boundary() {
        fakes::boundary_mapped(
            old_empty_helper,
            new_empty_helper,
            16,
            &|c, seed| {
                let _ = fakes::machine(c, seed, 0x3d88, 0);
                c.pc = ENTRY_EMPTY;
                c.g[V0][0] = 0xdead_beef_0000_0000u64 | seed as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Seed a mode/event match fixture: table words at `table` (limit entries), the signed byte at
    /// `byte_addr`, and the whole 64-bit mode argument including high-bit values that are not
    /// below the limit.
    fn seed_mode_match(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        table: u32,
        byte_addr: u32,
        limit: u32,
    ) -> u64 {
        let selector = seed % 10;
        let idx = (seed / 10) % limit;
        let mode = match selector {
            0..=5 => idx as u64,
            6 => limit as u64,
            7 => 0x0000_0000_8000_0000u64,
            8 => 0x0000_0001_0000_0000u64 | idx as u64,
            _ => u64::MAX,
        };
        let byte_val = [0u8, 1, 2, 0x7f, 0x80, 0xff][((seed / 10) % 6) as usize];
        for i in 0..limit {
            put32(c, table + 4 * i, r.next_u32());
        }
        if selector < 6 {
            let signed = (byte_val as i8 as i32) as u32;
            let word = match selector {
                0 | 1 | 2 => signed,
                3 => byte_val as u32,
                4 => signed ^ 0x100,
                _ => r.next_u32(),
            };
            put32(c, table + 4 * idx, word);
        }
        c.bus.write8(byte_addr, byte_val);
        mode
    }

    // --- WScriptFn_GameModeMatches. -----------------------------------------------------------
    // Branches: mode < 4 (all four table entries, match and mismatch, byte values 0/1/2/0x7f/
    // 0x80/0xff exercising the signed byte load) and mode >= 4 (exactly 4, sign bit, high-word
    // only with small low word, all ones); two BE calls on the taken path only.

    pair!(
        old_game_mode_matches,
        new_game_mode_matches,
        ssx3_ee::s10::f_00303d90__generated,
        a_wscript_fn_game_mode_matches
    );

    #[test]
    fn wscript_fn_game_mode_matches_boundary() {
        fakes::boundary(
            old_game_mode_matches,
            new_game_mode_matches,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x3d90, ENTRY_GAME_MODE);
                let mode = seed_mode_match(c, &mut r, seed, MODE_TABLE, MODE_BYTE, 4);
                c.g[A0][0] = mode;
            },
        );
    }

    // --- WScriptFn_EventMatches. --------------------------------------------------------------
    // Branches: event < 15 (all fifteen table entries, match and mismatch, signed byte values)
    // and event >= 15 (exactly 15, sign bit, high-word only with small low word, all ones); two
    // BE calls on the taken path only.

    pair!(
        old_event_matches,
        new_event_matches,
        ssx3_ee::s10::f_00303e60__generated,
        a_wscript_fn_event_matches
    );

    #[test]
    fn wscript_fn_event_matches_boundary() {
        fakes::boundary(old_event_matches, new_event_matches, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x3e60, ENTRY_EVENT);
            let mode = seed_mode_match(c, &mut r, seed, EVENT_TABLE, EVENT_BYTE, 0xf);
            c.g[A0][0] = mode;
        });
    }

    // --- WScriptFn_IsHumanRider. --------------------------------------------------------------
    // Branches: Being -1 (no virtual call, result 0), Being 0..3 with a null rider record and a
    // real rider record, vtable slot delta 0/positive/negative, virtual isComputer result 1 (via
    // the gated 0x30b4c0 fake, result 0) and non-1 (miss fake, result 1); whole 64-bit self high
    // junk forwarded to LunoVMRegister_AsInt and returned.

    pair!(
        old_is_human_rider,
        new_is_human_rider,
        ssx3_ee::s10::f_00303ec8__generated,
        a_wscript_fn_is_human_rider
    );

    #[test]
    fn wscript_fn_is_human_rider_boundary() {
        fakes::boundary(old_is_human_rider, new_is_human_rider, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x3ec8, ENTRY_HUMAN);
            let being = if seed % 5 == 4 {
                u32::MAX
            } else {
                (seed / 5) % 4
            };
            put32(c, MANAGER, being);
            put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_AI, AI);
            for i in 0..4u32 {
                put32(c, AI + AI_RIDERS + 4 * i, 0);
            }
            if being != u32::MAX {
                let rider = if seed % 6 == 0 { 0 } else { RIDER };
                let pos = AI
                    .wrapping_add(AI_RIDERS)
                    .wrapping_add(being.wrapping_shl(2));
                put32(c, pos, rider);
                if rider != 0 {
                    fill(c, &mut r, RIDER, 0x800 / 4);
                    put32(c, RIDER + RIDER_CORE, RIDER_REC);
                    let delta: i16 = match (seed / 2) % 5 {
                        0 => 0,
                        1 => -4,
                        2 => 4,
                        3 => 0x20,
                        _ => -0x10,
                    };
                    put16(c, RIDER_REC + RIDER_SLOT_DELTA, delta as u16);
                    let target = if seed % 3 == 0 {
                        WSCRIPT_MAN_SET_PENDING_A
                    } else {
                        fakes::FAKE + 0x20
                    };
                    put32(c, RIDER_REC + RIDER_SLOT_FN, target);
                }
            }
            fill(c, &mut r, SELF, 0x40 / 4);
            let self_full = (if seed % 5 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            }) | SELF as u64;
            c.g[A0][0] = self_full;
        });
    }

    /// The pending-request fixture: flag/mode choices, static defaults block, kind table, four
    /// parameter records, nil source and output pointer.
    fn seed_pending_fixture(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        block: u32,
        flag_off: u32,
        kinds_off: u32,
    ) {
        let mut r = prepare(c, seed, salt, entry);
        let k = seed / 6;
        let flag_zero = k % 2 == 0;
        let count = pick_count(seed);
        fill(c, &mut r, MANAGER, 0x300 / 4);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        let key0 = match seed % 5 {
            0 => u32::MAX,
            1 => 0,
            2 => 0x8000_0000,
            _ => r.next_u32(),
        };
        let key1 = match (seed / 3) % 4 {
            0 => u32::MAX,
            1 => 0,
            2 => 0x7fff_ffff,
            _ => r.next_u32(),
        };
        put32(c, block, key0);
        put32(c, block + 4, key1);
        put32(c, block + 8, r.next_u32());
        put32(
            c,
            GAME_GP.wrapping_add(flag_off),
            if flag_zero { 0 } else { r.next_u32() | 1 },
        );
        seed_bind_args(c, &mut r, seed, PARAMS, 3, kinds_off, &[key0, key1]);
        seed_nil(c, &mut r);
        seed_out_args(c, seed, OUT, count, PARAMS);
        if seed % 7 == 0 {
            c.g[GP][0] = 0xdead_beef_0000_0000 | GAME_GP as u64;
        }
    }

    // --- WScriptFn_SetPendingRequestA. --------------------------------------------------------
    // Branches: static init (word0 0, word1 -1) vs already set; count 0/negative/positive and the
    // fill int/float paths; setter called with (manager, block[0], block[1]) sign-extended;
    // 12-byte nil copy to an aligned out slot with whole 64-bit high junk returned. Not reached:
    // argument index outside the four-word block (typed halts) and event back-edge (no cycles).

    pair!(
        old_set_pending_request_a,
        new_set_pending_request_a,
        ssx3_ee::s10::f_00303ff0__generated,
        a_wscript_fn_set_pending_request_a
    );

    #[test]
    fn wscript_fn_set_pending_request_a_boundary() {
        fakes::boundary(
            old_set_pending_request_a,
            new_set_pending_request_a,
            192,
            &|c, seed| {
                seed_pending_fixture(
                    c,
                    seed,
                    0x3ff0,
                    ENTRY_PENDING_A,
                    PENDING_A_BLOCK,
                    PENDING_A_FLAG,
                    PENDING_A_KINDS,
                );
            },
        );
    }

    // --- WScriptFn_SetPendingRequestB. --------------------------------------------------------
    // Branches: static init (word0 0, word1 0) vs already set; count 0/negative/positive and the
    // fill int/float paths; setter called with (manager, block[0], block[1]); nil copy. Not
    // reached: argument index outside the four-word block (typed halts) and event back-edge.

    pair!(
        old_set_pending_request_b,
        new_set_pending_request_b,
        ssx3_ee::s10::f_00304100__generated,
        a_wscript_fn_set_pending_request_b
    );

    #[test]
    fn wscript_fn_set_pending_request_b_boundary() {
        fakes::boundary(
            old_set_pending_request_b,
            new_set_pending_request_b,
            192,
            &|c, seed| {
                seed_pending_fixture(
                    c,
                    seed,
                    0x4100,
                    ENTRY_PENDING_B,
                    PENDING_B_BLOCK,
                    PENDING_B_FLAG,
                    PENDING_B_KINDS,
                );
            },
        );
    }

    // --- WScriptFn_SetPendingRequestC. --------------------------------------------------------
    // Branches: static init (word0 0, word1 -1) vs already set; count 0/negative/positive and the
    // fill int/float paths; setter called with (manager, block[0], block[1]); nil copy. Not
    // reached: argument index outside the four-word block (typed halts) and event back-edge.

    pair!(
        old_set_pending_request_c,
        new_set_pending_request_c,
        ssx3_ee::s10::f_00304210__generated,
        a_wscript_fn_set_pending_request_c
    );

    #[test]
    fn wscript_fn_set_pending_request_c_boundary() {
        fakes::boundary(
            old_set_pending_request_c,
            new_set_pending_request_c,
            192,
            &|c, seed| {
                seed_pending_fixture(
                    c,
                    seed,
                    0x4210,
                    ENTRY_PENDING_C,
                    PENDING_C_BLOCK,
                    PENDING_C_FLAG,
                    PENDING_C_KINDS,
                );
            },
        );
    }

    // --- WScriptFn_SetHudHeightTarget. --------------------------------------------------------
    // Branches: static init (-1, flag set) vs already set; count 0/negative/positive and the fill
    // int/float paths; id -1 manager instance (null and non-null), missing section, zero-memloc
    // tag, found instance (SetHudHeightTarget with manager, Being, obj) and missing instance (no
    // call); nil copy. Not reached: argument index outside the four-word block (typed halts) and
    // event back-edge (no cycles).

    pair!(
        old_set_hud_height_target,
        new_set_hud_height_target,
        ssx3_ee::s10::f_00304320__generated,
        a_wscript_fn_set_hud_height_target
    );

    #[test]
    fn wscript_fn_set_hud_height_target_boundary() {
        fakes::boundary(
            old_set_hud_height_target,
            new_set_hud_height_target,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x4320, ENTRY_HUD);
                let k = seed / 6;
                let branch = seed % 6;
                let flag_zero = k % 2 == 0;
                let count = pick_count(seed);
                fill(c, &mut r, MANAGER, 0x300 / 4);
                put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
                put32(c, MANAGER, r.next_u32());
                seed_cache(c, &mut r);
                let id = match branch {
                    0 => {
                        let inst = if (k / 2) % 2 == 0 {
                            0
                        } else {
                            OBJ + 4 * (k % 4)
                        };
                        put32(c, MANAGER + MANAGER_INST, inst);
                        u32::MAX
                    }
                    1 => {
                        let sec = k % 4;
                        put32(c, SECTIONS + 4 * sec, 0);
                        put32(c, MANAGER + MANAGER_INST, OBJ);
                        sec
                    }
                    2 => {
                        let sec = k % 4;
                        let t = (k / 4) % 4;
                        put32(c, TAGS + 0x10 * sec + 4 * t, r.next_u32() & 0xff);
                        put32(c, MANAGER + MANAGER_INST, OBJ);
                        sec | (t << 8)
                    }
                    _ => {
                        let sec = k % 4;
                        let t = (k / 4 + branch as u32) % 4;
                        put32(c, MANAGER + MANAGER_INST, OBJ);
                        sec | (t << 8)
                    }
                };
                fill(c, &mut r, OBJ, 0x200 / 4);
                let unused = r.next_u32();
                let block = GAME_GP.wrapping_add(HUD_BLOCK);
                put32(c, block, id);
                put32(c, block + 4, unused);
                put32(
                    c,
                    GAME_GP.wrapping_add(HUD_FLAG),
                    if flag_zero { 0 } else { r.next_u32() | 1 },
                );
                seed_bind_args(c, &mut r, seed, PARAMS, 2, HUD_KINDS, &[id, unused]);
                seed_nil(c, &mut r);
                seed_out_args(c, seed, OUT, count, PARAMS);
                if seed % 7 == 0 {
                    c.g[GP][0] = 0xdead_beef_0000_0000 | GAME_GP as u64;
                }
            },
        );
    }

    // --- WScriptFn_GameModeHandlerV07. --------------------------------------------------------
    // Branches: static init (-1, flag set) vs already set; count 0/negative/positive and the fill
    // int/float paths; Being values including -1/0/0x80000000; GameModeMan pointer zero/nonzero;
    // riderGateHit called with (GameModeMan, Being, block[0]) sign-extended; nil copy. Not
    // reached: argument index outside the four-word block (typed halts) and event back-edge.

    pair!(
        old_game_mode_handler_v07,
        new_game_mode_handler_v07,
        ssx3_ee::s10::f_003044a8__generated,
        a_wscript_fn_game_mode_handler_v07
    );

    #[test]
    fn wscript_fn_game_mode_handler_v07_boundary() {
        fakes::boundary(
            old_game_mode_handler_v07,
            new_game_mode_handler_v07,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x44a8, ENTRY_V07);
                let k = seed / 6;
                let flag_zero = k % 2 == 0;
                let count = pick_count(seed);
                fill(c, &mut r, MANAGER, 0x40 / 4);
                put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
                let being = match k % 5 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, MANAGER, being);
                fill(c, &mut r, APP, 0x100 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
                let game_mode_man = if k % 4 == 0 {
                    0
                } else {
                    match k % 3 {
                        0 => CROWD_MAN,
                        1 => OBJ,
                        _ => r.next_u32(),
                    }
                };
                put32(c, APP + APP_GAME_MODE_MAN, game_mode_man);
                let key0 = match seed % 5 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let unused = r.next_u32();
                let block = GAME_GP.wrapping_add(V07_BLOCK);
                put32(c, block, key0);
                put32(c, block + 4, unused);
                put32(
                    c,
                    GAME_GP.wrapping_add(V07_FLAG),
                    if flag_zero { 0 } else { r.next_u32() | 1 },
                );
                seed_bind_args(c, &mut r, seed, PARAMS, 2, V07_KINDS, &[key0, unused]);
                seed_nil(c, &mut r);
                seed_out_args(c, seed, OUT, count, PARAMS);
                if seed % 7 == 0 {
                    c.g[GP][0] = 0xdead_beef_0000_0000 | GAME_GP as u64;
                }
            },
        );
    }
}

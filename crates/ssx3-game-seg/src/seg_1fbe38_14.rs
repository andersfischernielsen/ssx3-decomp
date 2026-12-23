//! `seg_1fbe38_14` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-14`): the avalanche node-emitter script builder, the career-action
//! message builder, the four danger wrapper script functions and the rider-gate check script
//! function, in list order.
//!
//! The script parameter records, the world-cache section/tag tables, the active instance records,
//! the danger manager chain, the `gp`-relative init flags/type tables and the static template
//! records stay in guest RAM at their real addresses and layouts, reached through the named
//! offsets below. Each script function copies its template into a stack scratch block of the old
//! frame's size and fills the parameter block in place; the buffer is handed to the danger/emitter
//! calls. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes, and the gate result and Luno identity are kept in all 64 bits.
//!
//! Floats: parameter integer-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`), matching
//! the old bits; the static template constants are written as their old `.lit4` words and the
//! danger radius/delay arguments are passed as the raw guest words loaded into `f12`/`f13`.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, FPU scratch leftovers, and event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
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

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const AVALANCHE_SET_NODE_EMITTER: u32 = 0x002d_9538;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const REQUEST_MESSAGE_CENTER: u32 = 0x001e_3510;
const DANGER_MAN_ADD_ELEM: u32 = 0x0010_1728;
const DANGER_MAN_REMOVE_ELEM: u32 = 0x0010_1888;
const DANGER_MAN_ACQUIRE_ZONE: u32 = 0x0010_1900;
const DANGER_MAN_RELEASE_ZONE: u32 = 0x0010_1970;
const WSCRIPT_MAN_CHECK_RIDER_GATE: u32 = 0x0030_bfc0;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const WORLD_SOUND_PLAY: u32 = 0x0029_74a0;
const LUNO_VAR_CAST: u32 = 0x0022_6610;

// --- Guest data, templates and named offsets. --------------------------------------------------

const LUNO_NIL: u32 = 0x004c_9098;
const IS_NETWORK_GAME: u32 = 0x0053_4b30;

/// `gp - 0x848`: the `SSXApp` singleton pointer.
const GP_SSXAPP: u32 = 0x848;
/// `gp + 0xce8`: the world-script manager (`WScriptMan`).
const GP_MANAGER: u32 = 0xce8;
/// `gp + 0x16c8`: the world-cache section table root.
const GP_TAG_ROOT: u32 = 0x16c8;

const SSXAPP_BE: u32 = 0x78;
const SSXAPP_GAME: u32 = 0x84;
const MANAGER_INSTANCE: u32 = 0x290;
const INSTANCE_RID: u32 = 0x78;

const TABLE_SECTIONS: u32 = 0x08;
const SECTION_ENTRIES: u32 = 0x1c;

// The static script templates, flags and type tables.
const AVALANCHE_EMITTER_TEMPLATE: u32 = 0x004f_be58;
const AVALANCHE_EMITTER_INIT_FLAG: u32 = 0x278c;
const AVALANCHE_EMITTER_TYPES: u32 = 0x0044_67a0;

const MESSAGE_CENTER_DEFAULTS: u32 = 0x004f_bf38;
const CAREER_ACTION_INIT_FLAG: u32 = 0x279c;
const CAREER_ACTION_TYPES_OFFSET: u32 = 0xcc0;

const DANGER_START_DEFAULTS: u32 = 0x004f_bf48;
const DANGER_START_INIT_FLAG: u32 = 0x27a0;
const DANGER_START_TYPES: u32 = 0x0044_6880;

const REMOVE_DANGER_DEFAULTS_OFFSET: u32 = 0x27a8;
const REMOVE_DANGER_INIT_FLAG: u32 = 0x27b0;
const REMOVE_DANGER_TYPES_OFFSET: u32 = 0xcc8;

const DANGER_ZONE_DEFAULTS: u32 = 0x004f_bf58;
const ACQUIRE_DANGER_ZONE_INIT_FLAG: u32 = 0x27b4;
const ACQUIRE_DANGER_ZONE_TYPES_OFFSET: u32 = 0xcd0;

const RELEASE_DANGER_ZONE_DEFAULTS_OFFSET: u32 = 0x27b8;
const RELEASE_DANGER_ZONE_INIT_FLAG: u32 = 0x27c0;
const RELEASE_DANGER_ZONE_TYPES_OFFSET: u32 = 0xcd8;

const CHECK_RIDER_GATE_DEFAULTS: u32 = 0x004f_c060;
const CHECK_RIDER_GATE_INIT_FLAG: u32 = 0x27cc;
const CHECK_RIDER_GATE_TYPES: u32 = 0x0044_6980;

// Field offsets of the emitter template (tAddParticleData).
const AE_NUM_PARTICLES: u32 = 0x00;
const AE_NUM_BLUR: u32 = 0x04;
const AE_DURATION: u32 = 0x08;
const AE_DAMP: u32 = 0x0c;
const AE_SIZE: u32 = 0x10;
const AE_LIFE: u32 = 0x14;
const AE_FORCE_Z: u32 = 0x80;
const AE_START_COL_A: u32 = 0x84;
const AE_START_COL_R: u32 = 0x88;
const AE_START_COL_G: u32 = 0x8c;
const AE_START_COL_B: u32 = 0x90;
const AE_END_COL_A: u32 = 0x94;
const AE_R0_A: u32 = 0xa4;
const AE_R0_R: u32 = 0xa8;
const AE_R0_B: u32 = 0xb0;
const AE_R1_A: u32 = 0xb4;
const AE_R1_R: u32 = 0xb8;
const AE_R1_B: u32 = 0xc0;
const AE_TEXTURE_ID: u32 = 0xc4;
const AE_BLEND_MODE: u32 = 0xc8;
const AE_SIZE_FINAL: u32 = 0xcc;
const AE_NUM_FLIP_TEXTURES: u32 = 0xd0;
const AE_FLIP_TEXTURE_RATE: u32 = 0xd4;
const AE_INST_ID: u32 = 0xd8;
const AE_RECORD_SIZE: u32 = 0xe0;

// Field offsets of the small script templates.
const MC_TITLE_ID: u32 = 0x00;
const MC_MSG_ID: u32 = 0x04;
const MC_SIZE: u32 = 0x0c;

const DANGER_START_INST_ID: u32 = 0x00;
const DANGER_START_RADIUS: u32 = 0x04;
const DANGER_START_DELAY: u32 = 0x08;
const DANGER_START_SIZE: u32 = 0x10;

const DANGER_ZONE_INST_ID: u32 = 0x00;
const DANGER_ZONE_LEVEL: u32 = 0x04;
const DANGER_ZONE_SIZE: u32 = 0x0c;

const DANGER_END_INST_ID: u32 = 0x00;
const DANGER_END_SIZE: u32 = 0x08;
const DANGER_ZONE_END_SIZE: u32 = 0x08;

const CHECK_GATE_INST_ID1: u32 = 0x00;
const CHECK_GATE_INST_ID2: u32 = 0x04;
const CHECK_GATE_INST_ID3: u32 = 0x08;
const CHECK_GATE_SIZE: u32 = 0x10;

// Static template float-bit constants.
const F32_ZERO: u32 = 0x0000_0000;
const F32_ONE: u32 = 0x3f80_0000;
const F32_NEG_ONE: u32 = 0xbf80_0000;
const F32_FOUR: u32 = 0x4080_0000;
const F32_TWENTY: u32 = 0x41a0_0000;
const F32_THOUSAND: u32 = 0x447a_0000;

// --- Helpers. ----------------------------------------------------------------------------------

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

/// Copy the 12-byte `luno_gLunoNil` (`ldl`/`ldr` + word load, then `sdl`/`sdr` + word store)
/// into `out`.
fn write_luno_nil(c: &mut Cpu, out: u32) {
    let lo = Addr(LUNO_NIL).read_u64_unaligned(c);
    let w = c.lw(LUNO_NIL.wrapping_add(8));
    Addr(out).write_u64_unaligned(c, lo);
    c.sw(out.wrapping_add(8), w);
}

/// The script parameter loop: each `(index, raw, kind)` 16-byte record at `params` stores its
/// value into `block[index]` in guest RAM, converting with `cvt.s.w` when the type table word
/// is 2 and the record's own kind differs.
fn fill_args(c: &mut Cpu, table: u32, buf: u32, count: u64, params: u64, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut rec = params as u32;
    loop {
        let index = c.lw(rec);
        let kind = c.lw(rec.wrapping_add(0x0c));
        let off = (index as u32).wrapping_shl(2);
        let slot = buf.wrapping_add(off);
        let expected = c.lw(table.wrapping_add(off));
        let raw = c.lw(rec.wrapping_add(0x04));
        if kind == expected || expected != 2 {
            c.sw(slot, raw);
        } else {
            let f = FpuF32::from_i32(raw as u32 as i32);
            c.sw(slot, f.0 as u64);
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

/// Resolve a script id through the world-cache section/tag tables
/// (`root = gp+0x16c8; sections = *(*(root)+8); section = sections[id & 0xff];
/// entries = section+0x1c; result = (tag >> 8) << 2` when nonzero, else 0).
fn lookup_world_cache(c: &mut Cpu, gp: u32, id: u64) -> u32 {
    let id_low = id as u32;
    let root = c.lw(gp.wrapping_add(GP_TAG_ROOT)) as u32;
    let table = c.lw(root) as u32;
    let sections = c.lw(table.wrapping_add(TABLE_SECTIONS)) as u32;
    let section = c.lw(sections.wrapping_add((id_low & 0xff).wrapping_shl(2))) as u32;
    if section == 0 {
        return 0;
    }
    let entries = c.lw(section.wrapping_add(SECTION_ENTRIES)) as u32;
    let tag = c.lw(entries.wrapping_add((id_low >> 8).wrapping_shl(2)));
    let index = (tag as u32) >> 8;
    if index == 0 {
        0
    } else {
        index.wrapping_shl(2)
    }
}

/// The zone-tag lookup of the four danger wrappers: id -1 selects the manager's current
/// instance (`*(gp+0xce8)+0x290`), any other id resolves through the world-cache tables.
fn zone_lookup(c: &mut Cpu, gp: u32, id: u64) -> u32 {
    if id == u64::MAX {
        let manager = c.lw(gp.wrapping_add(GP_MANAGER)) as u32;
        return c.lw(manager.wrapping_add(MANAGER_INSTANCE)) as u32;
    }
    lookup_world_cache(c, gp, id)
}

/// One-time init of the default avalanche emitter record at `0x4fbe58`; the trailing null byte
/// and padding at `+0xdc..+0xdf` are left as they were.
fn init_avalanche_emitter(c: &mut Cpu, gp: u32) {
    let base = AVALANCHE_EMITTER_TEMPLATE;
    c.sw(base.wrapping_add(AE_NUM_PARTICLES), 1);
    c.sw(base.wrapping_add(AE_NUM_BLUR), 0);
    c.sw(base.wrapping_add(AE_DURATION), F32_NEG_ONE as u64);
    c.sw(base.wrapping_add(AE_DAMP), F32_ONE as u64);
    c.sw(base.wrapping_add(AE_SIZE), F32_FOUR as u64);
    for off in (AE_LIFE..=AE_FORCE_Z).step_by(4) {
        c.sw(base.wrapping_add(off), F32_ZERO as u64);
    }
    c.sw(base.wrapping_add(AE_START_COL_A), F32_ONE as u64);
    for off in [AE_START_COL_R, AE_START_COL_G, AE_START_COL_B] {
        c.sw(base.wrapping_add(off), F32_ZERO as u64);
    }
    for off in (AE_END_COL_A..=AE_R0_A).step_by(4) {
        c.sw(base.wrapping_add(off), F32_ONE as u64);
    }
    for off in (AE_R0_R..=AE_R0_B).step_by(4) {
        c.sw(base.wrapping_add(off), F32_ZERO as u64);
    }
    c.sw(base.wrapping_add(AE_R1_A), F32_ONE as u64);
    for off in (AE_R1_R..=AE_R1_B).step_by(4) {
        c.sw(base.wrapping_add(off), F32_ZERO as u64);
    }
    c.sw(base.wrapping_add(AE_TEXTURE_ID), 0x10);
    c.sw(base.wrapping_add(AE_BLEND_MODE), 0);
    c.sw(base.wrapping_add(AE_SIZE_FINAL), F32_ZERO as u64);
    c.sw(base.wrapping_add(AE_NUM_FLIP_TEXTURES), 1);
    c.sw(base.wrapping_add(AE_FLIP_TEXTURE_RATE), F32_TWENTY as u64);
    c.sw(base.wrapping_add(AE_INST_ID), u64::MAX);
    c.sw(gp.wrapping_add(AVALANCHE_EMITTER_INIT_FLAG), 1);
}

// --- WScriptFn_SetAvalancheNodeEmitter (0x305f40). ---------------------------------------------

/// `Result* WScriptFn_SetAvalancheNodeEmitter(Result* out, int n, Arg* params)` (0x305f40):
/// initialise the default emitter record once (`gp+0x278c`), copy it (0xe0 bytes) into the stack
/// block, fill the parameter slots (type table `0x4467a0`), and when the record's instance id is
/// not -1 resolve it through the world-cache tables and call `Avalanche_SetNodeEmitter(obj,
/// record)`; finally copy `luno_gLunoNil` to `out` and return the whole incoming `out`.
pub fn wscript_set_avalanche_node_emitter(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x140, |c, frame| {
        let flag = gp.wrapping_add(AVALANCHE_EMITTER_INIT_FLAG);
        if c.lw(flag) == 0 {
            init_avalanche_emitter(c, gp);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf.wrapping_add(AE_INST_ID), u64::MAX);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(AVALANCHE_EMITTER_TEMPLATE),
                AE_RECORD_SIZE as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(c, AVALANCHE_EMITTER_TYPES, buf, count, params, 0x0030_60c8);
        let id = c.lw(buf.wrapping_add(AE_INST_ID));
        if id != u64::MAX {
            let obj = lookup_world_cache(c, gp, id);
            call_full(
                c,
                AVALANCHE_SET_NODE_EMITTER,
                [sx(obj), sx(buf), 0, 0, 0, 0, 0, 0],
            )?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_CareerAction (0x306300). --------------------------------------------------------

/// `Result* WScriptFn_CareerAction(Result* out, int n, Arg* params)` (0x306300): initialise the
/// message-center defaults once (`gp+0x279c`), copy them (0xc bytes) into the stack block, fill
/// the slots (type table `gp+0xcc0`), call `BELibrary_GetInterface(SSXApp->BE, 7)`, and when no
/// network game runs call `requestMessageCenter(x, y)`; finally copy `luno_gLunoNil` to `out` and
/// return the whole incoming `out`.
pub fn wscript_fn_career_action(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let base = MESSAGE_CENTER_DEFAULTS;
        let flag = gp.wrapping_add(CAREER_ACTION_INIT_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base.wrapping_add(MC_TITLE_ID), 0);
            c.sw(base.wrapping_add(MC_MSG_ID), 0);
            c.sw(flag, 1);
        }
        let buf = frame.wrapping_add(0x10);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(base), MC_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
        fill_args(
            c,
            gp.wrapping_add(CAREER_ACTION_TYPES_OFFSET),
            buf,
            count,
            params,
            0x0030_6378,
        );
        let x = c.lw(buf);
        let y = c.lw(buf.wrapping_add(0x04));
        let app = c.lw(gp.wrapping_sub(GP_SSXAPP));
        let be = c.lw((app as u32).wrapping_add(SSXAPP_BE));
        call_full(c, BE_GET_INTERFACE, [be, 7, 0, 0, 0, 0, 0, 0])?;
        if c.lw(IS_NETWORK_GAME) == 0 {
            call_full(c, REQUEST_MESSAGE_CENTER, [x, y, 0, 0, 0, 0, 0, 0])?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AddDanger (0x306438). -----------------------------------------------------------

/// `Result* WScriptFn_AddDanger(Result* out, int n, Arg* params)` (0x306438): initialise the
/// 16-byte danger-start defaults once (`gp+0x27a0`), copy them into the stack block, fill the
/// slots (type table `0x446880`), resolve the zone tag for the instance id, and when an instance
/// is tagged call `DangerMan->AddDangerElem(ridBuf, radius, delay)` with the raw radius/delay
/// words in `f12`/`f13`; finally copy `luno_gLunoNil` to `out` and return whole `out`.
pub fn wscript_fn_add_danger(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, frame| {
        let base = DANGER_START_DEFAULTS;
        let flag = gp.wrapping_add(DANGER_START_INIT_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base.wrapping_add(DANGER_START_INST_ID), u64::MAX);
            c.sw(base.wrapping_add(DANGER_START_RADIUS), F32_THOUSAND as u64);
            c.sw(base.wrapping_add(DANGER_START_DELAY), F32_ZERO as u64);
            c.sw(flag, 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, u64::MAX);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(base), DANGER_START_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
        fill_args(c, DANGER_START_TYPES, buf, count, params, 0x0030_64d8);
        let id = c.lw(buf);
        let obj = zone_lookup(c, gp, id);
        if obj != 0 {
            let rid = c.lw(obj.wrapping_add(INSTANCE_RID));
            let scratch = frame.wrapping_add(0x20);
            c.sw(scratch, rid);
            c.f[12] = c.lw(buf.wrapping_add(DANGER_START_RADIUS)) as u32;
            c.f[13] = c.lw(buf.wrapping_add(DANGER_START_DELAY)) as u32;
            let app = c.lw(gp.wrapping_sub(GP_SSXAPP));
            let game = c.lw((app as u32).wrapping_add(SSXAPP_GAME));
            let ai = game_ai(c, game as u32);
            let danger = sx(c.read_object::<Ai, _>(ai, |a| a.danger_man));
            call_full(
                c,
                DANGER_MAN_ADD_ELEM,
                [danger, sx(scratch), 0, 0, 0, 0, 0, 0],
            )?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_RemoveDanger (0x3065e8). --------------------------------------------------------

/// `Result* WScriptFn_RemoveDanger(Result* out, int n, Arg* params)` (0x3065e8): initialise the
/// 8-byte danger-end defaults once (`gp+0x27b0`, trailing bytes preserved), copy them into the
/// stack block, fill the slots (type table `gp+0xcc8`), resolve the zone tag, and when tagged
/// call `DangerMan->RemoveDangerElem(ridBuf)`; finally copy `luno_gLunoNil` to `out` and return
/// whole `out`.
pub fn wscript_fn_remove_danger(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, frame| {
        let base = gp.wrapping_add(REMOVE_DANGER_DEFAULTS_OFFSET);
        let flag = gp.wrapping_add(REMOVE_DANGER_INIT_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base.wrapping_add(DANGER_END_INST_ID), u64::MAX);
            c.sw(flag, 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, u64::MAX);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(base), DANGER_END_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
        fill_args(
            c,
            gp.wrapping_add(REMOVE_DANGER_TYPES_OFFSET),
            buf,
            count,
            params,
            0x0030_6668,
        );
        let id = c.lw(buf);
        let obj = zone_lookup(c, gp, id);
        if obj != 0 {
            let rid = c.lw(obj.wrapping_add(INSTANCE_RID));
            let scratch = frame.wrapping_add(0x20);
            c.sw(scratch, rid);
            let app = c.lw(gp.wrapping_sub(GP_SSXAPP));
            let game = c.lw((app as u32).wrapping_add(SSXAPP_GAME));
            let ai = game_ai(c, game as u32);
            let danger = sx(c.read_object::<Ai, _>(ai, |a| a.danger_man));
            call_full(
                c,
                DANGER_MAN_REMOVE_ELEM,
                [danger, sx(scratch), 0, 0, 0, 0, 0, 0],
            )?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_AcquireDangerZone (0x306770). ---------------------------------------------------

/// `Result* WScriptFn_AcquireDangerZone(Result* out, int n, Arg* params)` (0x306770):
/// initialise the 12-byte danger-zone defaults once (`gp+0x27b4`), copy them into the stack
/// block, fill the slots (type table `gp+0xcd0`), resolve the zone tag (with the -1 manager
/// instance path), and when tagged call `DangerMan->AcquireZone(ridPtr, level)`; finally copy
/// `luno_gLunoNil` to `out` and return whole `out`.
pub fn wscript_fn_acquire_danger_zone(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let base = DANGER_ZONE_DEFAULTS;
        let flag = gp.wrapping_add(ACQUIRE_DANGER_ZONE_INIT_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base.wrapping_add(DANGER_ZONE_INST_ID), u64::MAX);
            c.sw(base.wrapping_add(DANGER_ZONE_LEVEL), 0);
            c.sw(flag, 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, u64::MAX);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(base), DANGER_ZONE_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
        fill_args(
            c,
            gp.wrapping_add(ACQUIRE_DANGER_ZONE_TYPES_OFFSET),
            buf,
            count,
            params,
            0x0030_6800,
        );
        let id = c.lw(buf);
        let tagged = zone_lookup(c, gp, id);
        if tagged != 0 {
            let level = c.lw(buf.wrapping_add(DANGER_ZONE_LEVEL));
            let arg1 = sx(tagged.wrapping_add(INSTANCE_RID));
            let app = c.lw(gp.wrapping_sub(GP_SSXAPP));
            let game = c.lw((app as u32).wrapping_add(SSXAPP_GAME));
            let ai = game_ai(c, game as u32);
            let danger = sx(c.read_object::<Ai, _>(ai, |a| a.danger_man));
            call_full(
                c,
                DANGER_MAN_ACQUIRE_ZONE,
                [danger, arg1, level, 0, 0, 0, 0, 0],
            )?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_ReleaseDangerZone (0x306908). ---------------------------------------------------

/// `Result* WScriptFn_ReleaseDangerZone(Result* out, int n, Arg* params)` (0x306908):
/// initialise the 8-byte danger-zone-end defaults once (`gp+0x27c0`, trailing bytes preserved),
/// copy them into the stack block, fill the slots (type table `gp+0xcd8`), resolve the zone tag
/// (with the -1 manager instance path), and when tagged call `DangerMan->ReleaseZone(ridPtr)`;
/// finally copy `luno_gLunoNil` to `out` and return whole `out`.
pub fn wscript_fn_release_danger_zone(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let base = gp.wrapping_add(RELEASE_DANGER_ZONE_DEFAULTS_OFFSET);
        let flag = gp.wrapping_add(RELEASE_DANGER_ZONE_INIT_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base.wrapping_add(DANGER_END_INST_ID), u64::MAX);
            c.sw(flag, 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, u64::MAX);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(base),
                DANGER_ZONE_END_SIZE as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        fill_args(
            c,
            gp.wrapping_add(RELEASE_DANGER_ZONE_TYPES_OFFSET),
            buf,
            count,
            params,
            0x0030_6988,
        );
        let id = c.lw(buf);
        let tagged = zone_lookup(c, gp, id);
        if tagged != 0 {
            let arg1 = sx(tagged.wrapping_add(INSTANCE_RID));
            let app = c.lw(gp.wrapping_sub(GP_SSXAPP));
            let game = c.lw((app as u32).wrapping_add(SSXAPP_GAME));
            let ai = game_ai(c, game as u32);
            let danger = sx(c.read_object::<Ai, _>(ai, |a| a.danger_man));
            call_full(c, DANGER_MAN_RELEASE_ZONE, [danger, arg1, 0, 0, 0, 0, 0, 0])?;
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_CheckRiderGate (0x306e68). ------------------------------------------------------

/// `Result* WScriptFn_CheckRiderGate(Result* out, int n, Arg* params)` (0x306e68): initialise
/// the 16-byte gate defaults once (`gp+0x27cc`), copy them into the stack block, fill the slots
/// (type table `0x446980`), ask `WScriptMan_CheckRiderGate(manager, InstId1, InstId2, InstId3)`,
/// and when the 64-bit result is 1 look up `InstId2` through the world-cache tables and, when it
/// resolves, play world sound 92 via `SSXAudio`; write the integer type word at `out+8`, store
/// the low 32 bits of the gate result through the Luno identity call, and return whole `out`.
pub fn wscript_fn_check_rider_gate(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let base = CHECK_RIDER_GATE_DEFAULTS;
        let flag = gp.wrapping_add(CHECK_RIDER_GATE_INIT_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base.wrapping_add(CHECK_GATE_INST_ID1), u64::MAX);
            c.sw(base.wrapping_add(CHECK_GATE_INST_ID2), u64::MAX);
            c.sw(base.wrapping_add(CHECK_GATE_INST_ID3), u64::MAX);
            c.sw(flag, 1);
        }
        let buf = frame.wrapping_add(0x10);
        c.sw(buf, u64::MAX);
        c.sw(buf.wrapping_add(0x04), u64::MAX);
        c.sw(buf.wrapping_add(0x08), u64::MAX);
        call_full(
            c,
            MEM_COPY,
            [sx(buf), sx(base), CHECK_GATE_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
        fill_args(c, CHECK_RIDER_GATE_TYPES, buf, count, params, 0x0030_6f08);
        let id1 = c.lw(buf.wrapping_add(CHECK_GATE_INST_ID1));
        let id2 = c.lw(buf.wrapping_add(CHECK_GATE_INST_ID2));
        let id3 = c.lw(buf.wrapping_add(CHECK_GATE_INST_ID3));
        let manager = c.lw(gp.wrapping_add(GP_MANAGER));
        let gate_result = call_full(
            c,
            WSCRIPT_MAN_CHECK_RIDER_GATE,
            [manager, id1, id2, id3, 0, 0, 0, 0],
        )?;
        if gate_result == 1 {
            let lookup_id = c.lw(buf.wrapping_add(CHECK_GATE_INST_ID2));
            let obj = lookup_world_cache(c, gp, lookup_id);
            if obj != 0 {
                let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
                call_full(c, WORLD_SOUND_PLAY, [audio, sx(obj), 0x5c, 0, 0, 0, 0, 0])?;
            }
        }
        c.sw(out.wrapping_add(0x08), 1);
        let ptr = call_full(c, LUNO_VAR_CAST, [out_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(ptr as u32, gate_result);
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

fn a_wscript_set_avalanche_node_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_set_avalanche_node_emitter(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_career_action(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_career_action(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_add_danger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_add_danger(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_remove_danger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_remove_danger(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_acquire_danger_zone(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_acquire_danger_zone(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_release_danger_zone(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_release_danger_zone(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_check_rider_gate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_check_rider_gate(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_5f40,
        a_wscript_set_avalanche_node_emitter,
        "WScriptFn_SetAvalancheNodeEmitter",
    ),
    (
        0x0030_6300,
        a_wscript_fn_career_action,
        "WScriptFn_CareerAction",
    ),
    (0x0030_6438, a_wscript_fn_add_danger, "WScriptFn_AddDanger"),
    (
        0x0030_65e8,
        a_wscript_fn_remove_danger,
        "WScriptFn_RemoveDanger",
    ),
    (
        0x0030_6770,
        a_wscript_fn_acquire_danger_zone,
        "WScriptFn_AcquireDangerZone",
    ),
    (
        0x0030_6908,
        a_wscript_fn_release_danger_zone,
        "WScriptFn_ReleaseDangerZone",
    ),
    (
        0x0030_6e68,
        a_wscript_fn_check_rider_gate,
        "WScriptFn_CheckRiderGate",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const AI_DANGER_MAN: u32 = 0xa8;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row
    /// `seg_1fbe38_14`).
    const GATE: u32 = DATA + 0x4550;
    const MAGIC: u32 = 0x5e31_0013;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const CTRL: u32 = FX + 0x100;
    const CTRL_GATE_RESULT: u32 = CTRL;
    const CTRL_AUDIO: u32 = CTRL + 8;
    const OUT: u32 = FX + 0x200;

    const J_MEM: u32 = FX + 0x400;
    const J_AVAL: u32 = FX + 0x500;
    const J_AVAL_OBJ: u32 = FX + 0x5e0;
    const J_BE: u32 = FX + 0x600;
    const J_MSG: u32 = FX + 0x620;
    const J_ADD: u32 = FX + 0x640;
    const J_REM: u32 = FX + 0x680;
    const J_ACQ: u32 = FX + 0x6a0;
    const J_REL: u32 = FX + 0x6e0;
    const J_GATE: u32 = FX + 0x700;
    const J_SOUND: u32 = FX + 0x740;
    const J_IDENT: u32 = FX + 0x780;

    const PARAMS: u32 = FX + 0x1000;
    const ROOT: u32 = FX + 0x3000;
    const TABLE: u32 = FX + 0x3100;
    const SECTIONS: u32 = FX + 0x4000;
    const SECTION: u32 = FX + 0x4400;
    const ENTRIES: u32 = FX + 0x5000;
    const MANAGER: u32 = FX + 0x5400;
    const OBJECT: u32 = FX + 0x5800;
    const APP: u32 = FX + 0x6000;
    const GAME: u32 = FX + 0x6200;
    const AI: u32 = FX + 0x6300;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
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

    fn done(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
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
        let words = (len / 4).min(0x40);
        for i in 0..words {
            let w = c.bus.read32(dst.wrapping_add(4 * i));
            c.bus.write32(J_MEM.wrapping_add(4 * i), w);
        }
        done(c, sx(dst));
    }

    fn fake_avalanche_set_emitter(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_avalanche_set_emitter),
                ssx3_ee::s09::f_002d9538__generated,
            );
        }
        let rec = c.g[A1][0] as u32;
        for i in 0..(AE_RECORD_SIZE / 4) {
            let w = c.bus.read32(rec.wrapping_add(4 * i));
            c.bus.write32(J_AVAL.wrapping_add(4 * i), w);
        }
        c.bus.write64(J_AVAL_OBJ, c.g[A0][0]);
        done(c, 0);
    }

    fn fake_be_get_interface(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_be_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        c.bus.write64(J_BE, c.g[A0][0]);
        c.bus.write64(J_BE + 8, c.g[A1][0]);
        done(c, 0);
    }

    fn fake_request_message_center(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_request_message_center),
                ssx3_ee::s04::f_001e3510__generated,
            );
        }
        c.bus.write64(J_MSG, c.g[A0][0]);
        c.bus.write64(J_MSG + 8, c.g[A1][0]);
        done(c, 0);
    }

    fn fake_add_danger_elem(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_add_danger_elem),
                ssx3_ee::s00::f_00101728__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        c.bus.write64(J_ADD, c.g[A0][0]);
        let v = c.bus.read32(buf) as u64;
        c.bus.write64(J_ADD + 8, v);
        c.bus.write64(J_ADD + 16, c.f[12] as u64);
        c.bus.write64(J_ADD + 24, c.f[13] as u64);
        done(c, 0);
    }

    fn fake_remove_danger_elem(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_remove_danger_elem),
                ssx3_ee::s00::f_00101888__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        c.bus.write64(J_REM, c.g[A0][0]);
        let v = c.bus.read32(buf) as u64;
        c.bus.write64(J_REM + 8, v);
        done(c, 0);
    }

    fn fake_acquire_danger_zone(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_acquire_danger_zone),
                ssx3_ee::s00::f_00101900__generated,
            );
        }
        let rid_ptr = c.g[A1][0] as u32;
        c.bus.write64(J_ACQ, c.g[A0][0]);
        c.bus.write64(J_ACQ + 8, c.g[A1][0]);
        let v = c.bus.read32(rid_ptr) as u64;
        c.bus.write64(J_ACQ + 16, v);
        c.bus.write64(J_ACQ + 24, c.g[A2][0]);
        done(c, 0);
    }

    fn fake_release_danger_zone(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_release_danger_zone),
                ssx3_ee::s00::f_00101970__generated,
            );
        }
        let rid_ptr = c.g[A1][0] as u32;
        c.bus.write64(J_REL, c.g[A0][0]);
        c.bus.write64(J_REL + 8, c.g[A1][0]);
        let v = c.bus.read32(rid_ptr) as u64;
        c.bus.write64(J_REL + 16, v);
        done(c, 0);
    }

    fn fake_check_rider_gate(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_check_rider_gate),
                ssx3_ee::s10::f_0030bfc0__generated,
            );
        }
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write64(J_GATE.wrapping_add(8 * i as u32), c.g[r][0]);
        }
        let v = c.bus.read64(CTRL_GATE_RESULT);
        done(c, v);
    }

    fn fake_audio_get_instance(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_audio_get_instance),
                ssx3_ee::s07::f_0028b180__generated,
            );
        }
        let v = c.bus.read64(CTRL_AUDIO);
        done(c, v);
    }

    fn fake_world_sound_play(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_world_sound_play),
                ssx3_ee::s08::f_002974a0__generated,
            );
        }
        c.bus.write64(J_SOUND, c.g[A0][0]);
        c.bus.write64(J_SOUND + 8, c.g[A1][0]);
        c.bus.write64(J_SOUND + 16, c.g[A2][0]);
        done(c, 0);
    }

    fn fake_luno_var_cast(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_luno_var_cast),
                ssx3_ee::s05::f_00226610__generated,
            );
        }
        c.bus.write64(J_IDENT, c.g[A0][0]);
        done(c, c.g[A0][0]);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D9538),
                fake_avalanche_set_emitter,
                prev_cell(fake_avalanche_set_emitter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_get_interface,
                prev_cell(fake_be_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E3510),
                fake_request_message_center,
                prev_cell(fake_request_message_center),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00101728),
                fake_add_danger_elem,
                prev_cell(fake_add_danger_elem),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00101888),
                fake_remove_danger_elem,
                prev_cell(fake_remove_danger_elem),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00101900),
                fake_acquire_danger_zone,
                prev_cell(fake_acquire_danger_zone),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00101970),
                fake_release_danger_zone,
                prev_cell(fake_release_danger_zone),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030BFC0),
                fake_check_rider_gate,
                prev_cell(fake_check_rider_gate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_get_instance,
                prev_cell(fake_audio_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002974A0),
                fake_world_sound_play,
                prev_cell(fake_world_sound_play),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226610),
                fake_luno_var_cast,
                prev_cell(fake_luno_var_cast),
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

    const COUNTS: [u64; 8] = [
        0,
        u64::MAX,
        1,
        2,
        3,
        4,
        0x0000_0001_0000_0002,
        0x8000_0000_0000_0000,
    ];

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

    fn kind_at(i: u32) -> u32 {
        match i {
            0 | 1 => 2,
            2 => 1,
            _ => 0,
        }
    }

    fn record(c: &mut Cpu, slot: u32, index: u32, value: u32, kind: u32) {
        let p = PARAMS.wrapping_add(16 * slot);
        put32(c, p, index);
        put32(c, p.wrapping_add(4), value);
        put32(c, p.wrapping_add(8), 0x1357_9bdf);
        put32(c, p.wrapping_add(0xc), kind);
    }

    /// The shared world-cache/section tables, danger manager chain, fixture object RID and the
    /// Luno nil global. Per-seed setups overwrite only the slots their branch needs.
    fn seed_common(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP.wrapping_add(GP_TAG_ROOT), ROOT);
        put32(c, ROOT, TABLE);
        put32(c, TABLE.wrapping_add(TABLE_SECTIONS), SECTIONS);
        put32(c, SECTION.wrapping_add(SECTION_ENTRIES), ENTRIES);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
        put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
        put32(c, GAME_GP.wrapping_sub(GP_SSXAPP), APP);
        put32(c, APP.wrapping_add(SSXAPP_BE), r.next_u32());
        put32(c, APP.wrapping_add(SSXAPP_GAME), GAME);
        put32(c, GAME.wrapping_add(GAME_AI), AI);
        put32(c, AI.wrapping_add(AI_DANGER_MAN), r.next_u32());
        put32(c, OBJECT.wrapping_add(INSTANCE_RID), r.next_u32());
        fill(c, r, LUNO_NIL, 3);
    }

    /// The five zone-lookup branches (special id with absent/live manager instance, missing
    /// section, zero tag index, live tag) and the id word that selects them.
    fn seed_zone(c: &mut Cpu, seed: u32, cat: u32) -> u32 {
        let low = (seed / 4) % 8;
        let hi = (seed / 32) % 4;
        match cat {
            0 => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
                u32::MAX
            }
            1 => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), OBJECT);
                u32::MAX
            }
            2 => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
                put32(c, SECTIONS.wrapping_add(4 * low), 0);
                (hi << 8) | low
            }
            3 => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                put32(c, ENTRIES.wrapping_add(4 * hi), 0x0000_00ff);
                (hi << 8) | low
            }
            _ => {
                put32(c, MANAGER.wrapping_add(MANAGER_INSTANCE), 0);
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                put32(
                    c,
                    ENTRIES.wrapping_add(4 * hi),
                    ((OBJECT >> 2) << 8) | (seed & 0xff),
                );
                (hi << 8) | low
            }
        }
    }

    /// The three non-special world-cache lookup branches for `CheckRiderGate` (missing section,
    /// zero tag index, live tag), returning the id word.
    fn seed_gate_lookup(c: &mut Cpu, seed: u32, cat: u32) -> u32 {
        let low = (seed / 4) % 8;
        let hi = (seed / 32) % 4;
        match cat {
            0 => {
                put32(c, SECTIONS.wrapping_add(4 * low), 0);
                (hi << 8) | low
            }
            1 => {
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                put32(c, ENTRIES.wrapping_add(4 * hi), 0x0000_00ff);
                (hi << 8) | low
            }
            _ => {
                put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                put32(
                    c,
                    ENTRIES.wrapping_add(4 * hi),
                    ((OBJECT >> 2) << 8) | (seed & 0xff),
                );
                (hi << 8) | low
            }
        }
    }

    // --- WScriptFn_SetAvalancheNodeEmitter. ---------------------------------------------------
    // Branches: template init vs already initialised (trailing bytes preserved), counts
    // 0/negative/positive/high-word, fill int/equality/conversion modes (including the id slot
    // 54 with a float-typed table entry), id -1 (skip lookup/call), id with missing section,
    // zero tag index (call with obj 0) and live tag (call with fixture object), whole 64-bit out
    // high words, and the aligned/4-byte-offset output pointer. Not reached: the loop back-edge
    // event delivery (native code charges no cycles and the 60 Hz fixture never makes an event
    // due).

    pair!(
        old_set_avalanche_emitter,
        new_set_avalanche_emitter,
        ssx3_ee::s10::f_00305f40__generated,
        a_wscript_set_avalanche_node_emitter
    );

    #[test]
    fn wscript_set_avalanche_node_emitter_boundary() {
        fakes::boundary(
            old_set_avalanche_emitter,
            new_set_avalanche_emitter,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_5f40);
                seed_common(c, &mut r);
                let initialized = seed % 2 == 0;
                let cat = (seed / 2) % 4;
                let id = match cat {
                    0 => u32::MAX,
                    1 => {
                        let low = (seed / 4) % 8;
                        let hi = (seed / 32) % 4;
                        put32(c, SECTIONS.wrapping_add(4 * low), 0);
                        (hi << 8) | low
                    }
                    2 => {
                        let low = (seed / 4) % 8;
                        let hi = (seed / 32) % 4;
                        put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                        put32(c, ENTRIES.wrapping_add(4 * hi), 0x0000_00ff);
                        (hi << 8) | low
                    }
                    _ => {
                        let low = (seed / 4) % 8;
                        let hi = (seed / 32) % 4;
                        put32(c, SECTIONS.wrapping_add(4 * low), SECTION);
                        put32(
                            c,
                            ENTRIES.wrapping_add(4 * hi),
                            ((OBJECT >> 2) << 8) | (seed & 0xff),
                        );
                        (hi << 8) | low
                    }
                };
                put32(
                    c,
                    GAME_GP.wrapping_add(AVALANCHE_EMITTER_INIT_FLAG),
                    if initialized { 1 } else { 0 },
                );
                fill(c, &mut r, AVALANCHE_EMITTER_TEMPLATE, (0xe0 / 4) as u32);
                if initialized {
                    put32(c, AVALANCHE_EMITTER_TEMPLATE.wrapping_add(AE_INST_ID), id);
                }
                for i in 0..4u32 {
                    put32(c, AVALANCHE_EMITTER_TYPES.wrapping_add(4 * i), kind_at(i));
                }
                put32(c, AVALANCHE_EMITTER_TYPES.wrapping_add(4 * 54), kind_at(54));
                let count = COUNTS[((seed / 4) % 8) as usize];
                let iters = loop_iters(count).min(4);
                let id_slot_needed = !initialized && cat != 0;
                let normal_n = if id_slot_needed && iters > 0 {
                    iters - 1
                } else {
                    iters
                };
                for j in 0..normal_n {
                    let index = j % 4;
                    let expected = kind_at(index);
                    let mode = ((seed / 8 + j * 7) % 3) as u32;
                    let kind = match mode {
                        0 => expected,
                        1 => expected.wrapping_add(1),
                        _ => 0,
                    };
                    let raw = match ((seed as usize + j as usize) % 5) as u32 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        _ => r.next_u32(),
                    };
                    record(c, j, index, raw, kind);
                }
                if id_slot_needed && iters > 0 {
                    record(c, iters - 1, 54, id, kind_at(54));
                }
                let out = OUT + 4 * (((seed / 5) % 2) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_CareerAction. --------------------------------------------------------------
    // Branches: defaults init vs already initialised (preserved trailing word), counts
    // 0/negative/positive/high-word, fill equality/mismatch/conversion modes with high-bit raw
    // values, network game word 0 (requestMessageCenter call) vs nonzero (skipped), BE pointer
    // whole-lane journal, whole 64-bit out high words, and aligned/4-byte-offset output.

    pair!(
        old_career_action,
        new_career_action,
        ssx3_ee::s10::f_00306300__generated,
        a_wscript_fn_career_action
    );

    #[test]
    fn wscript_fn_career_action_boundary() {
        fakes::boundary(old_career_action, new_career_action, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_6300);
            seed_common(c, &mut r);
            let initialized = seed % 2 == 0;
            put32(
                c,
                GAME_GP.wrapping_add(CAREER_ACTION_INIT_FLAG),
                if initialized { 1 } else { 0 },
            );
            fill(c, &mut r, MESSAGE_CENTER_DEFAULTS, 3);
            for i in 0..3u32 {
                put32(
                    c,
                    GAME_GP
                        .wrapping_add(CAREER_ACTION_TYPES_OFFSET)
                        .wrapping_add(4 * i),
                    kind_at(i),
                );
            }
            let count = COUNTS[((seed / 2) % 8) as usize];
            let iters = loop_iters(count).min(4);
            for j in 0..iters {
                let index = j % 3;
                let expected = kind_at(index);
                let mode = ((seed / 8 + j) % 3) as u32;
                let kind = match mode {
                    0 => expected,
                    1 => expected.wrapping_add(1),
                    _ => 0,
                };
                let raw = match ((seed as usize + j as usize) % 5) as u32 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                record(c, j, index, raw, kind);
            }
            put32(c, IS_NETWORK_GAME, (seed / 5) % 2);
            let out = OUT + 4 * (((seed / 3) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = PARAMS as u64;
        });
    }

    // --- WScriptFn_AddDanger. -----------------------------------------------------------------
    // Branches: defaults init vs already initialised (radius/delay/trailing byte preserved),
    // counts 0/negative/positive/high-word, fill equality/mismatch/int/conversion modes on
    // slots 1..3, all five zone-lookup branches (special absent/live manager instance, missing
    // section, zero tag, live tag), tagged add call with danger-manager argument, scratch RID
    // and raw f12/f13 words journaled, high-bit level/radius/delay values, whole 64-bit out.

    pair!(
        old_add_danger,
        new_add_danger,
        ssx3_ee::s10::f_00306438__generated,
        a_wscript_fn_add_danger
    );

    #[test]
    fn wscript_fn_add_danger_boundary() {
        fakes::boundary(old_add_danger, new_add_danger, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_6438);
            seed_common(c, &mut r);
            let initialized = seed % 2 == 0;
            let cat = (seed / 2) % 5;
            let id = seed_zone(c, seed, cat);
            put32(
                c,
                GAME_GP.wrapping_add(DANGER_START_INIT_FLAG),
                if initialized { 1 } else { 0 },
            );
            fill(c, &mut r, DANGER_START_DEFAULTS, 4);
            if initialized {
                put32(
                    c,
                    DANGER_START_DEFAULTS.wrapping_add(DANGER_START_INST_ID),
                    id,
                );
            }
            let types = [1u32, 2, 0, 1];
            for i in 0..4u32 {
                put32(c, DANGER_START_TYPES.wrapping_add(4 * i), types[i as usize]);
            }
            let count = COUNTS[((seed / 4) % 8) as usize];
            let iters = loop_iters(count).min(4);
            for j in 0..iters {
                if j == 0 {
                    record(c, 0, 0, id, types[0]);
                } else {
                    let index = 1 + ((j - 1) % 3);
                    let expected = types[index as usize];
                    let mode = ((seed / 8 + j) % 3) as u32;
                    let kind = match mode {
                        0 => expected,
                        1 => expected.wrapping_add(1),
                        _ => 0,
                    };
                    let raw = match ((seed as usize + j as usize) % 5) as u32 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        _ => r.next_u32(),
                    };
                    record(c, j, index, raw, kind);
                }
            }
            let out = OUT + 4 * (((seed / 3) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = PARAMS as u64;
        });
    }

    // --- WScriptFn_RemoveDanger. --------------------------------------------------------------
    // Branches: defaults init vs already initialised (trailing word preserved), counts
    // 0/negative/positive/high-word, fill equality/mismatch on slot 0 and equality/mismatch
    // conversion on slot 1, all five zone-lookup branches, tagged remove call journaling the
    // danger manager, scratch RID and whole 64-bit out high words.

    pair!(
        old_remove_danger,
        new_remove_danger,
        ssx3_ee::s10::f_003065e8__generated,
        a_wscript_fn_remove_danger
    );

    #[test]
    fn wscript_fn_remove_danger_boundary() {
        fakes::boundary(old_remove_danger, new_remove_danger, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_65e8);
            seed_common(c, &mut r);
            let initialized = seed % 2 == 0;
            let cat = (seed / 2) % 5;
            let id = seed_zone(c, seed, cat);
            let base = GAME_GP.wrapping_add(REMOVE_DANGER_DEFAULTS_OFFSET);
            put32(
                c,
                GAME_GP.wrapping_add(REMOVE_DANGER_INIT_FLAG),
                if initialized { 1 } else { 0 },
            );
            fill(c, &mut r, base, 2);
            if initialized {
                put32(c, base, id);
            }
            put32(c, GAME_GP.wrapping_add(REMOVE_DANGER_TYPES_OFFSET), 1);
            put32(
                c,
                GAME_GP
                    .wrapping_add(REMOVE_DANGER_TYPES_OFFSET)
                    .wrapping_add(4),
                2,
            );
            let count = COUNTS[((seed / 4) % 8) as usize];
            let iters = loop_iters(count).min(4);
            for j in 0..iters {
                if j == 0 {
                    let kind = if (seed / 8) % 2 == 0 { 1 } else { 0 };
                    record(c, 0, 0, id, kind);
                } else {
                    let kind = if (seed / 8 + j) % 2 == 0 { 2 } else { 0 };
                    let raw = match ((seed as usize + j as usize) % 5) as u32 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        _ => r.next_u32(),
                    };
                    record(c, j, 1, raw, kind);
                }
            }
            let out = OUT + 4 * (((seed / 3) % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = count;
            c.g[A2][0] = PARAMS as u64;
        });
    }

    // --- WScriptFn_AcquireDangerZone. ----------------------------------------------------------
    // Branches: defaults init vs already initialised (trailing byte preserved), counts
    // 0/negative/positive/high-word, fill equality/mismatch on slot 0 and conversion/int paths
    // on slots 1..2, all five zone-lookup branches (including the to-v1 special path), tagged
    // acquire call journaling danger manager, RID pointer, its word and the whole sign-extended
    // level word, whole 64-bit out high words.

    pair!(
        old_acquire_danger_zone,
        new_acquire_danger_zone,
        ssx3_ee::s10::f_00306770__generated,
        a_wscript_fn_acquire_danger_zone
    );

    #[test]
    fn wscript_fn_acquire_danger_zone_boundary() {
        fakes::boundary(
            old_acquire_danger_zone,
            new_acquire_danger_zone,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_6770);
                seed_common(c, &mut r);
                let initialized = seed % 2 == 0;
                let cat = (seed / 2) % 5;
                let id = seed_zone(c, seed, cat);
                put32(
                    c,
                    GAME_GP.wrapping_add(ACQUIRE_DANGER_ZONE_INIT_FLAG),
                    if initialized { 1 } else { 0 },
                );
                fill(c, &mut r, DANGER_ZONE_DEFAULTS, 3);
                if initialized {
                    put32(
                        c,
                        DANGER_ZONE_DEFAULTS.wrapping_add(DANGER_ZONE_INST_ID),
                        id,
                    );
                }
                put32(c, GAME_GP.wrapping_add(ACQUIRE_DANGER_ZONE_TYPES_OFFSET), 1);
                put32(
                    c,
                    GAME_GP
                        .wrapping_add(ACQUIRE_DANGER_ZONE_TYPES_OFFSET)
                        .wrapping_add(4),
                    2,
                );
                put32(
                    c,
                    GAME_GP
                        .wrapping_add(ACQUIRE_DANGER_ZONE_TYPES_OFFSET)
                        .wrapping_add(8),
                    0,
                );
                let count = COUNTS[((seed / 4) % 8) as usize];
                let iters = loop_iters(count).min(4);
                for j in 0..iters {
                    if j == 0 {
                        let kind = if (seed / 8) % 2 == 0 { 1 } else { 0 };
                        record(c, 0, 0, id, kind);
                    } else {
                        let index = 1 + ((j - 1) % 2);
                        let expected = if index == 1 { 2 } else { 0 };
                        let mode = ((seed / 8 + j) % 2) as u32;
                        let kind = if mode == 0 {
                            expected
                        } else if expected == 2 {
                            0
                        } else {
                            2
                        };
                        let raw = match ((seed as usize + j as usize) % 5) as u32 {
                            0 => 0,
                            1 => 1,
                            2 => 0xffff_ffff,
                            3 => 0x8000_0000,
                            _ => r.next_u32(),
                        };
                        record(c, j, index, raw, kind);
                    }
                }
                let out = OUT + 4 * (((seed / 3) % 2) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_ReleaseDangerZone. ----------------------------------------------------------
    // Branches: defaults init vs already initialised (trailing word preserved), counts
    // 0/negative/positive/high-word, fill equality/mismatch on slot 0 and equality/mismatch
    // conversion on slot 1, all five zone-lookup branches, tagged release call journaling the
    // danger manager, RID pointer and its word, whole 64-bit out high words.

    pair!(
        old_release_danger_zone,
        new_release_danger_zone,
        ssx3_ee::s10::f_00306908__generated,
        a_wscript_fn_release_danger_zone
    );

    #[test]
    fn wscript_fn_release_danger_zone_boundary() {
        fakes::boundary(
            old_release_danger_zone,
            new_release_danger_zone,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_6908);
                seed_common(c, &mut r);
                let initialized = seed % 2 == 0;
                let cat = (seed / 2) % 5;
                let id = seed_zone(c, seed, cat);
                let base = GAME_GP.wrapping_add(RELEASE_DANGER_ZONE_DEFAULTS_OFFSET);
                put32(
                    c,
                    GAME_GP.wrapping_add(RELEASE_DANGER_ZONE_INIT_FLAG),
                    if initialized { 1 } else { 0 },
                );
                fill(c, &mut r, base, 2);
                if initialized {
                    put32(c, base, id);
                }
                put32(c, GAME_GP.wrapping_add(RELEASE_DANGER_ZONE_TYPES_OFFSET), 1);
                put32(
                    c,
                    GAME_GP
                        .wrapping_add(RELEASE_DANGER_ZONE_TYPES_OFFSET)
                        .wrapping_add(4),
                    2,
                );
                let count = COUNTS[((seed / 4) % 8) as usize];
                let iters = loop_iters(count).min(4);
                for j in 0..iters {
                    if j == 0 {
                        let kind = if (seed / 8) % 2 == 0 { 1 } else { 0 };
                        record(c, 0, 0, id, kind);
                    } else {
                        let kind = if (seed / 8 + j) % 2 == 0 { 2 } else { 0 };
                        let raw = match ((seed as usize + j as usize) % 5) as u32 {
                            0 => 0,
                            1 => 1,
                            2 => 0xffff_ffff,
                            3 => 0x8000_0000,
                            _ => r.next_u32(),
                        };
                        record(c, j, 1, raw, kind);
                    }
                }
                let out = OUT + 4 * (((seed / 3) % 2) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_CheckRiderGate. -------------------------------------------------------------
    // Branches: defaults init vs already initialised (trailing bytes preserved), fill
    // equality/mismatch on int-typed slots 0/1 and equality/conversion on float-typed slots
    // 2/3, gate results 0/2/1 (open) and high-word values that are not the 64-bit 1, all three
    // world-cache lookup outcomes on InstId2 (missing section, zero tag, live tag), the audio
    // get + world-sound-92 pair with whole 64-bit audio return, identity call whole 64-bit out,
    // type word and gate result stores, and closed-gate high-bit id arguments journaled.

    pair!(
        old_check_rider_gate,
        new_check_rider_gate,
        ssx3_ee::s10::f_00306e68__generated,
        a_wscript_fn_check_rider_gate
    );

    #[test]
    fn wscript_fn_check_rider_gate_boundary() {
        fakes::boundary(
            old_check_rider_gate,
            new_check_rider_gate,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_6e68);
                seed_common(c, &mut r);
                // CheckRiderGate only forwards the manager pointer; it never dereferences it.
                put32(c, GAME_GP.wrapping_add(GP_MANAGER), 0x8000_0000 | MANAGER);
                let gate_control: u64 = match seed % 8 {
                    0 => 0,
                    1 => 2,
                    2 => 0x0000_0001_0000_0001,
                    3 => 0xdead_beef_0000_0001,
                    _ => 1,
                };
                c.bus.write64(CTRL_GATE_RESULT, gate_control);
                let audio = match seed % 3 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(CTRL_AUDIO, audio);
                let open = gate_control == 1;
                let count: u64 = if open {
                    [2u64, 3, 4][((seed / 8) % 3) as usize]
                } else {
                    COUNTS[((seed / 4) % 8) as usize]
                };
                let iters = loop_iters(count).min(4);
                let cat = if open { ((seed / 24) % 3) as u32 } else { 0 };
                let id2 = if open {
                    seed_gate_lookup(c, seed, cat)
                } else {
                    0x8000_0000 | (seed & 0xffff)
                };
                let id1 = [0x0000_0000u32, 0xffff_ffff, 0x8000_0001, 0x1234_5678]
                    [((seed / 3) % 4) as usize];
                let id3 = [0xffff_ffffu32, 0x7fff_ffff, 0x0000_0002, 0x8000_0000]
                    [((seed / 5) % 4) as usize];
                let initialized = seed % 2 == 0;
                put32(
                    c,
                    GAME_GP.wrapping_add(CHECK_RIDER_GATE_INIT_FLAG),
                    if initialized { 1 } else { 0 },
                );
                fill(c, &mut r, CHECK_RIDER_GATE_DEFAULTS, 4);
                if initialized {
                    put32(
                        c,
                        CHECK_RIDER_GATE_DEFAULTS.wrapping_add(CHECK_GATE_INST_ID1),
                        id1,
                    );
                    put32(
                        c,
                        CHECK_RIDER_GATE_DEFAULTS.wrapping_add(CHECK_GATE_INST_ID2),
                        id2,
                    );
                    put32(
                        c,
                        CHECK_RIDER_GATE_DEFAULTS.wrapping_add(CHECK_GATE_INST_ID3),
                        id3,
                    );
                }
                let types = [1u32, 0, 2, 2];
                for i in 0..4u32 {
                    put32(
                        c,
                        CHECK_RIDER_GATE_TYPES.wrapping_add(4 * i),
                        types[i as usize],
                    );
                }
                for j in 0..iters {
                    match j {
                        0 => {
                            let kind = if (seed / 7) % 2 == 0 { 1 } else { 2 };
                            record(c, 0, 0, id1, kind);
                        }
                        1 => {
                            let kind = if (seed / 9) % 2 == 0 { 0 } else { 2 };
                            record(c, 1, 1, id2, kind);
                        }
                        2 => {
                            let kind = if (seed / 11) % 2 == 0 { 2 } else { 0 };
                            record(c, 2, 2, id3, kind);
                        }
                        3 => {
                            let kind = if (seed / 13) % 2 == 0 { 2 } else { 1 };
                            record(c, 3, 3, r.next_u32(), kind);
                        }
                        _ => {}
                    }
                }
                fill(c, &mut r, OUT, 8);
                let out = OUT + 4 * (((seed / 3) % 2) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = PARAMS as u64;
            },
        );
    }
}

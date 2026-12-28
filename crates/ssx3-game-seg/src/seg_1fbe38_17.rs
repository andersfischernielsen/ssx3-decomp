//! `seg_1fbe38_17` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-17`): the section-event script function, the rider in-tunnel
//! function and the multi-particle spawn script function, in list order.
//!
//! The world-script manager's `being` is read typed (`wscript_state::read_wscript_man`). The rider
//! chain, world-cache/section-manager pointers, `gp`-relative init flags and the static templates
//! stay in guest RAM at their real addresses and layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (the same shard callees included), so the call logs match the generated bodies'.
//! The script parameter records are kept in Rust arrays and the template copy (`MEM_copy`) is still
//! called with the old stack scratch destination for its real side effect and call log; the
//! multi-particle record is written back into that stack buffer only to lend it to the one
//! `CreateSlot` call (accepted Rule 4 bridge).
//!
//! Floats: the parameter integer-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`), and
//! the multi-particle defaults are written as their exact float bit words. Not reproduced on
//! purpose: cycle charges, guest stack frames and saved registers, stale argument registers for
//! callees that ignore them, FPU scratch leftovers, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due). The section
//! command's `.rodata` jump table is folded into a typed action match; its corrupt-table
//! `jump_out` arm is unreachable with the real table. Kernel services: none. No function is held
//! out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule, with_rider};
use ssx3_game_base::wscript_state::read_wscript_man;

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

// SectionEventCommand (0x00302210).
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_LOCATION_ID: u32 = 0x0014_4ce0;
const SECTION_MAN_LOAD: u32 = 0x0022_cea8;
const SECTION_MAN_ACTIVATE: u32 = 0x0022_d088;
const GAME_SET_STATE: u32 = 0x0023_1250;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_BEGIN_SCRIPTED_DJ: u32 = 0x002a_49e8;

// SpawnMultiParticle (0x00306a90).
const MULTIPARTICLE_CREATE_SLOT: u32 = 0x0035_7a78;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `gp - 0x848`: the `SSXApp` singleton pointer (its `Game` at `+0x84`).
const GP_SSXAPP: u32 = 0x848;
/// `gp + 0xce8`: the world-script manager (`WScriptMan`, typed: `being`).
const GP_MANAGER: u32 = 0x0ce8;
/// `gp + 0x0f38`: `TheMultiParticleMan`.
const GP_MULTIPARTICLE_MAN: u32 = 0x0f38;

/// `SSXApp::Game` and `Game::AI` / `Game::SectionMan`.
const APP_GAME: u32 = 0x84;

/// Rider `cBeing` subobject at `+0x6c0` and its v-table slot `{i16 delta; i16; u32 fn}`.
const RIDER_BEING: u32 = 0x6c0;
const BEING_VT_DELTA: u32 = 0x48;
const BEING_VT_FN: u32 = 0x4c;

/// `cSectionMan` sky-swap trigger word (`+0x1a4`).
const SECTION_MAN_SKY_SWAP: u32 = 0x1a4;

/// The 12-byte static `luno_gLunoNil` result copied into every script result pointer.
const LUNO_NIL: u32 = 0x004c_9098;

// SectionEventCommand defaults and tables.
const SECTION_DEFAULTS: u32 = 0x004f_bc20; // 0x500000 - 0x43e0
const SECTION_DEFAULTS_LEN: u32 = 0x10;
const GP_SECTION_DEFAULTS_FLAG: u32 = 0x2640;
const SECTION_PARAM_TYPES: u32 = 0x0044_65c8; // 0x440000 + 0x65c8
const SECTION_MODE_TABLE: u32 = 0x0044_5e40; // 0x440000 + 0x5e40
const SECTION_BLOCK_WORDS: usize = 4;
const SECTION_FILL_HEAD: u32 = 0x0030_22a0;

// MultiParticle defaults record (`tMultiParticleData`, 0xe4 bytes).
const MULTIPARTICLE_DEFAULTS: u32 = 0x004f_bf68; // 0x500000 - 0x4098
const MULTIPARTICLE_RECORD_LEN: u32 = 0xe4;
const MULTIPARTICLE_RECORD_WORDS: usize = 0x39;
const GP_MULTIPARTICLE_DEFAULTS_FLAG: u32 = 0x27c4;
const MULTIPARTICLE_PARAM_TYPES: u32 = 0x0044_6890; // 0x440000 + 0x6890
const MULTIPARTICLE_FILL_HEAD: u32 = 0x0030_6c10;

// `tMultiParticleData` fields.
const MP_NUM_PARTICLES: u32 = 0x00;
const MP_NUM_BLUR: u32 = 0x04;
const MP_DURATION: u32 = 0x08;
const MP_DAMP: u32 = 0x0c;
const MP_SIZE: u32 = 0x10;
const MP_LIFE: u32 = 0x14;
const MP_SIZE_R: u32 = 0x18;
const MP_LIFE_R: u32 = 0x1c;
const MP_BLUR_STEP: u32 = 0x20;
const MP_OFF_X: u32 = 0x24;
const MP_OFF_Y: u32 = 0x28;
const MP_OFF_Z: u32 = 0x2c;
const MP_R0_X: u32 = 0x30;
const MP_R0_Y: u32 = 0x34;
const MP_R0_Z: u32 = 0x38;
const MP_R1_X: u32 = 0x3c;
const MP_R1_Y: u32 = 0x40;
const MP_R1_Z: u32 = 0x44;
const MP_VEL_X: u32 = 0x48;
const MP_VEL_Y: u32 = 0x4c;
const MP_VEL_Z: u32 = 0x50;
const MP_R0V_X: u32 = 0x54;
const MP_R0V_Y: u32 = 0x58;
const MP_R0V_Z: u32 = 0x5c;
const MP_R1V_X: u32 = 0x60;
const MP_R1V_Y: u32 = 0x64;
const MP_R1V_Z: u32 = 0x68;
const MP_R2V_X: u32 = 0x6c;
const MP_R2V_Y: u32 = 0x70;
const MP_R2V_Z: u32 = 0x74;
const MP_FORCE_X: u32 = 0x78;
const MP_FORCE_Y: u32 = 0x7c;
const MP_FORCE_Z: u32 = 0x80;
const MP_START_COL_A: u32 = 0x84;
const MP_START_COL_R: u32 = 0x88;
const MP_START_COL_G: u32 = 0x8c;
const MP_START_COL_B: u32 = 0x90;
const MP_END_COL_A: u32 = 0x94;
const MP_END_COL_R: u32 = 0x98;
const MP_END_COL_G: u32 = 0x9c;
const MP_END_COL_B: u32 = 0xa0;
const MP_R0_A: u32 = 0xa4;
const MP_R0_R: u32 = 0xa8;
const MP_R0_G: u32 = 0xac;
const MP_R0_B: u32 = 0xb0;
const MP_R1_A: u32 = 0xb4;
const MP_R1_R: u32 = 0xb8;
const MP_R1_G: u32 = 0xbc;
const MP_R1_B: u32 = 0xc0;
const MP_TEXTURE_ID: u32 = 0xc4;
const MP_BLEND_MODE: u32 = 0xc8;
const MP_SIZE_FINAL: u32 = 0xcc;
const MP_NUM_FLIP_TEXTURES: u32 = 0xd0;
const MP_FLIP_TEXTURE_RATE: u32 = 0xd4;
const MP_ID: u32 = 0xd8;
const MP_MAX_INST: u32 = 0xdc;

/// Fields initialised to `0.0f` on the first call.
const MP_ZERO_FIELDS: &[u32] = &[
    MP_LIFE,
    MP_SIZE_R,
    MP_LIFE_R,
    MP_BLUR_STEP,
    MP_OFF_X,
    MP_OFF_Y,
    MP_OFF_Z,
    MP_R0_X,
    MP_R0_Y,
    MP_R0_Z,
    MP_R1_X,
    MP_R1_Y,
    MP_R1_Z,
    MP_VEL_X,
    MP_VEL_Y,
    MP_VEL_Z,
    MP_R0V_X,
    MP_R0V_Y,
    MP_R0V_Z,
    MP_R1V_X,
    MP_R1V_Y,
    MP_R1V_Z,
    MP_R2V_X,
    MP_R2V_Y,
    MP_R2V_Z,
    MP_FORCE_X,
    MP_FORCE_Y,
    MP_FORCE_Z,
    MP_START_COL_R,
    MP_START_COL_G,
    MP_START_COL_B,
    MP_R0_R,
    MP_R0_G,
    MP_R0_B,
    MP_R1_R,
    MP_R1_G,
    MP_R1_B,
    MP_SIZE_FINAL,
];

/// Fields initialised to `1.0f` on the first call.
const MP_ONE_FIELDS: &[u32] = &[
    MP_DAMP,
    MP_START_COL_A,
    MP_END_COL_A,
    MP_END_COL_R,
    MP_END_COL_G,
    MP_END_COL_B,
    MP_R0_A,
    MP_R1_A,
];

const F32_ZERO: u32 = 0x0000_0000;
const F32_ONE: u32 = 0x3f80_0000;
const F32_NEG_ONE: u32 = 0xbf80_0000;
const F32_FOUR: u32 = 0x4080_0000;
const F32_TWENTY: u32 = 0x41a0_0000;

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

/// Copy the 12-byte `luno_gLunoNil` (unaligned 8-byte pair plus the trailing word) into `out`.
fn write_luno_nil(c: &mut Cpu, out: u32) {
    let lo = Addr(LUNO_NIL).read_u64_unaligned(c);
    let w = c.lw(LUNO_NIL.wrapping_add(8));
    Addr(out).write_u64_unaligned(c, lo);
    c.sw(out.wrapping_add(8), w);
}

/// The script parameter overlay: `count` 16-byte `{index, raw, pad, kind}` records at `params`
/// store into `block[index]`, converting with `cvt.s.w` when the table word is 2 and the record
/// kind differs. Returns the old loop's advanced `a2` (whole `params` when no record ran).
fn fill_record(
    c: &mut Cpu,
    block: &mut [u32],
    table: u32,
    count: u64,
    params_full: u64,
    head: u32,
) -> u64 {
    if (count as i64) <= 0 {
        return params_full;
    }
    let mut remaining = count;
    let mut rec = params_full;
    loop {
        let rec_addr = rec as u32;
        let index = c.lw(rec_addr) as u32;
        let kind = c.lw(rec_addr.wrapping_add(0x0c)) as u32;
        let off = index.wrapping_shl(2);
        let expected = c.lw(table.wrapping_add(off)) as u32;
        let raw = c.lw(rec_addr.wrapping_add(4)) as u32;
        let slot = index as usize;
        if slot < block.len() {
            block[slot] = if kind == expected || expected != 2 {
                raw
            } else {
                FpuF32::from_i32(raw as i32).0
            };
        } else {
            (c.hooks.fatal)(c, head, "wscript argument index outside the bind block");
            return rec;
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        rec = sx(rec_addr.wrapping_add(0x10));
        if remaining == 0 {
            return rec;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

// --- WScriptFn_SectionEventCommand (0x00302210). ----------------------------------------------

/// `Result* WScriptFn_SectionEventCommand(Result* out, int n, Arg* params)` (0x302210): build
/// the 16-byte section command block from the static defaults (initialised once) and the script
/// arguments, and when the current rider is human resolve the BE interface, mode name and
/// location id and run the action (load, activate, user-select/DJ, sky swap). Copies the static
/// nil result to `out` and returns the whole incoming `out`.
pub fn w_script_fn_section_event_command(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params_full: u64,
) -> R<u64> {
    let out = out_full as u32;
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x90, |c, frame| {
        let base = SECTION_DEFAULTS;
        let flag = gp.wrapping_add(GP_SECTION_DEFAULTS_FLAG);
        if c.lw(flag) == 0 {
            c.sw(base, 0xffff_ffff);
            c.sw(base.wrapping_add(4), 0xffff_ffff);
            c.sw(base.wrapping_add(8), 0xffff_ffff);
            c.sw(flag, 1);
        }
        let vp = frame.wrapping_add(0x10);
        call_full(
            c,
            MEM_COPY,
            [sx(vp), sx(base), SECTION_DEFAULTS_LEN as u64, 0, 0, 0, 0, 0],
        )?;
        let mut block = [0u32; SECTION_BLOCK_WORDS];
        for i in 0..SECTION_BLOCK_WORDS {
            block[i] = c.lw(base.wrapping_add((4 * i) as u32)) as u32;
        }
        let _ = fill_record(
            c,
            &mut block,
            SECTION_PARAM_TYPES,
            count,
            params_full,
            SECTION_FILL_HEAD,
        );
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being = sx(read_wscript_man(c, manager, |m| m.being) as u32);
        let app = rd32(c, gp.wrapping_sub(GP_SSXAPP));
        let mut ok = 0u64;
        if being != u64::MAX {
            let game = rd32(c, app.wrapping_add(APP_GAME));
            let ai = game_ai(c, game);
            let rider = ai_rider(c, ai, being as u32);
            let vt = rd32(c, rider.wrapping_add(RIDER_BEING));
            let delta = c.lh(vt.wrapping_add(BEING_VT_DELTA)) as u32;
            let target = rd32(c, vt.wrapping_add(BEING_VT_FN));
            let this = sx(rider.wrapping_add(RIDER_BEING).wrapping_add(delta));
            let ret = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
            ok = ret ^ 1;
        }
        if ok == 0 {
            write_luno_nil(c, out);
            return Ok(out_full);
        }
        let id = sx(block[0]);
        let action = sx(block[1]);
        let sel = sx(block[2]);
        let be = call_full(c, BE_GET_BE, [0; 8])?;
        let iface = call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let app = rd32(c, gp.wrapping_sub(GP_SSXAPP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let ui = c.read_object::<GameModule, _>(game, |g| g.section_man);
        let mut name = 0u64;
        if sel < 8 {
            let w = rd32(
                c,
                SECTION_MODE_TABLE.wrapping_add((sel as u32).wrapping_shl(2)),
            );
            name = sx(w);
        }
        let hash = call_full(c, BE_LOCATION_ID, [iface, id, 0, 0, 0, 0, 0, 0])?;
        if action < 6 {
            match action as u32 {
                0 => {
                    call_full(c, SECTION_MAN_LOAD, [sx(ui), hash, name, 0, 0, 0, 0, 0])?;
                }
                1 => {}
                2 => {
                    call_full(c, SECTION_MAN_ACTIVATE, [sx(ui), hash, name, 0, 0, 0, 0, 0])?;
                }
                3 => {
                    let app = rd32(c, gp.wrapping_sub(GP_SSXAPP));
                    let game = rd32(c, app.wrapping_add(APP_GAME));
                    call_full(c, GAME_SET_STATE, [sx(game), 0xe, 2, 0, 0, 0, 0, 0])?;
                    let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
                    call_full(c, AUDIO_BEGIN_SCRIPTED_DJ, [audio, 0, 0, 0, 0, 0, 0, 0])?;
                }
                4 => {
                    let app = rd32(c, gp.wrapping_sub(GP_SSXAPP));
                    let game = rd32(c, app.wrapping_add(APP_GAME));
                    call_full(c, GAME_SET_STATE, [sx(game), 0xe, 0, 0, 0, 0, 0, 0])?;
                }
                _ => {
                    c.sw(ui.wrapping_add(SECTION_MAN_SKY_SWAP), 1);
                }
            }
        }
        write_luno_nil(c, out);
        Ok(out_full)
    })
}

// --- RiderInTunnelFunc (0x00303f80). -----------------------------------------------------------

/// `Result* RiderInTunnelFunc(Result* out)` (0x303f80): when the script manager's `Being` is
/// not `-1`, set the rider's `InTunnel` word (`+0x3fc`) to 1, copy the static nil result to
/// `out`, and return the whole incoming `out`.
pub fn rider_in_tunnel_func(c: &mut Cpu, out_full: u64) -> u64 {
    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
    let being = sx(read_wscript_man(c, manager, |m| m.being) as u32);
    if being != u64::MAX {
        let app = rd32(c, gp.wrapping_sub(GP_SSXAPP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let ai = game_ai(c, game);
        let rider = ai_rider(c, ai, being as u32);
        with_rider(c, rider, |r| r.in_tunnel = 1);
    }
    write_luno_nil(c, out_full as u32);
    out_full
}

// --- WScriptFn_SpawnMultiParticle (0x00306a90). -----------------------------------------------

/// The first-call `sMultiParticleDefaults` initialisation: the trailing word at `+0xe0..+0xe3`
/// is read/preserved by the old body and left untouched here.
fn init_multi_particle_defaults(c: &mut Cpu, t: u32, flag: u32) {
    c.sw(t.wrapping_add(MP_NUM_PARTICLES), 1);
    c.sw(t.wrapping_add(MP_NUM_BLUR), 0);
    c.sw(t.wrapping_add(MP_DURATION), F32_NEG_ONE as u64);
    c.sw(t.wrapping_add(MP_SIZE), F32_FOUR as u64);
    for &off in MP_ONE_FIELDS {
        c.sw(t.wrapping_add(off), F32_ONE as u64);
    }
    for &off in MP_ZERO_FIELDS {
        c.sw(t.wrapping_add(off), F32_ZERO as u64);
    }
    c.sw(t.wrapping_add(MP_TEXTURE_ID), 0x10);
    c.sw(t.wrapping_add(MP_BLEND_MODE), 0);
    c.sw(t.wrapping_add(MP_NUM_FLIP_TEXTURES), 1);
    c.sw(t.wrapping_add(MP_FLIP_TEXTURE_RATE), F32_TWENTY as u64);
    c.sw(t.wrapping_add(MP_ID), 0);
    c.sw(t.wrapping_add(MP_MAX_INST), 0x80);
    c.sw(flag, 1);
}

/// `Result* WScriptFn_SpawnMultiParticle(Result* out, int n, Arg* params)` (0x306a90): build
/// the 0xe4-byte multi-particle record from the static defaults (initialised once) and the
/// script arguments, call
/// `MultiParticleMan_CreateSlot(man, record->Id, record, record->MaxInst)`, copy the static nil
/// result to `out` and return the whole incoming `out`.
pub fn wscript_spawn_multi_particle(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params_full: u64,
) -> R<u64> {
    let out = out_full as u32;
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x150, |c, frame| {
        let base = MULTIPARTICLE_DEFAULTS;
        let flag = gp.wrapping_add(GP_MULTIPARTICLE_DEFAULTS_FLAG);
        if c.lw(flag) == 0 {
            init_multi_particle_defaults(c, base, flag);
        }
        let buf = frame.wrapping_add(0x10);
        call_full(
            c,
            MEM_COPY,
            [
                sx(buf),
                sx(base),
                MULTIPARTICLE_RECORD_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let mut block = [0u32; MULTIPARTICLE_RECORD_WORDS];
        for i in 0..MULTIPARTICLE_RECORD_WORDS {
            block[i] = c.lw(base.wrapping_add((4 * i) as u32)) as u32;
        }
        let _ = fill_record(
            c,
            &mut block,
            MULTIPARTICLE_PARAM_TYPES,
            count,
            params_full,
            MULTIPARTICLE_FILL_HEAD,
        );
        for (i, w) in block.iter().enumerate() {
            c.sw(buf.wrapping_add((4 * i) as u32), *w as u64);
        }
        let manager = rd32(c, gp.wrapping_add(GP_MULTIPARTICLE_MAN));
        let id = block[(MP_ID / 4) as usize];
        let max_inst = block[(MP_MAX_INST / 4) as usize];
        call_full(
            c,
            MULTIPARTICLE_CREATE_SLOT,
            [sx(manager), sx(id), sx(buf), sx(max_inst), 0, 0, 0, 0],
        )?;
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

fn a_w_script_fn_section_event_command(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_fn_section_event_command(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_rider_in_tunnel_func(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rider_in_tunnel_func(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_wscript_spawn_multi_particle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_spawn_multi_particle(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_2210,
        a_w_script_fn_section_event_command,
        "WScriptFn_SectionEventCommand",
    ),
    (0x0030_3f80, a_rider_in_tunnel_func, "RiderInTunnelFunc"),
    (
        0x0030_6a90,
        a_wscript_spawn_multi_particle,
        "WScriptFn_SpawnMultiParticle",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{adopt_stale, hold_live};
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::wscript_state::WScriptMan;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const GAME_SECTION_MAN: u32 = 0x78;
    const AI_RIDERS: u32 = 0x28;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row
    /// `seg_1fbe38_17`).
    const GATE: u32 = DATA + 0x4580;
    const MAGIC: u32 = 0x5e31_0016;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;

    const ENTRY_SECTION: u32 = 0x0030_2210;
    const ENTRY_RIDER: u32 = 0x0030_3f80;
    const ENTRY_MULTIPARTICLE: u32 = 0x0030_6a90;

    const SECTION_JUMP_TABLE: u32 = 0x0048_9790;
    const RIDER_IS_COMPUTER: u32 = 0x0014_0bc8;

    // --- SectionEventCommand fixture addresses. ------------------------------------------------
    const PARAMS1: u32 = FX + 0x100;
    const OUT1: u32 = FX + 0x200;
    const APP1: u32 = FX + 0x1000;
    const APP2: u32 = FX + 0x1100;
    const GAME1: u32 = FX + 0x1200;
    const GAME2: u32 = FX + 0x1300;
    const AI1: u32 = FX + 0x1400;
    const AI2: u32 = FX + 0x1500;
    const UI1: u32 = FX + 0x1600;
    const UI2: u32 = FX + 0x1700;
    const MANAGER1: u32 = FX + 0x1800;
    const RIDER1: u32 = FX + 0x4000;
    const VT1: u32 = FX + 0x8000;
    const CTRL1: u32 = FX + 0x9000;
    const CTRL_BE: u32 = CTRL1;
    const CTRL_IFACE: u32 = CTRL1 + 8;
    const CTRL_AUDIO: u32 = CTRL1 + 16;
    const CTRL_MUTATE_APP: u32 = CTRL1 + 24;

    // --- RiderInTunnelFunc fixture addresses. --------------------------------------------------
    const OUT2: u32 = FX + 0x3000;
    const WORLD2: u32 = FX + 0xa000;
    const WORLD2_P: u32 = FX + 0xa100;
    const WORLD2_Q: u32 = FX + 0xa200;
    const MANAGER2: u32 = FX + 0xa300;
    const RIDER2: u32 = FX + 0x12000;

    // --- SpawnMultiParticle fixture addresses. -------------------------------------------------
    const PARAMS3: u32 = FX + 0x5000;
    const OUT3: u32 = FX + 0x6000;
    const MPM_MAN: u32 = FX + 0x7000;
    const JOURNAL3: u32 = FX + 0xb000;

    // Real `.rodata` jump table words: action -> dispatch block address.
    const SECTION_JUMP_WORDS: [u32; 8] = [
        0x0030_23c8,
        0x0030_2448,
        0x0030_23dc,
        0x0030_23f0,
        0x0030_2420,
        0x0030_2440,
        0,
        0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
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

    fn make_machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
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
        done(c, sx(dst));
    }

    fn fake_be_get(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_be_get),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        let v = c.bus.read64(CTRL_BE);
        done(c, v);
    }

    fn fake_be_get_interface(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_be_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        if c.bus.read32(CTRL_MUTATE_APP) != 0 {
            c.bus.write32(GAME_GP.wrapping_sub(GP_SSXAPP), APP2);
        }
        let v = c.bus.read64(CTRL_IFACE);
        done(c, v);
    }

    fn fake_location_id(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_location_id),
                ssx3_ee::s01::f_00144ce0__generated,
            );
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(17) ^ 0x0014_4ce0);
        done(c, h);
    }

    fn fake_section_load(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_section_load),
                ssx3_ee::s05::f_0022cea8__generated,
            );
        }
        done(c, 0);
    }

    fn fake_section_activate(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_section_activate),
                ssx3_ee::s05::f_0022d088__generated,
            );
        }
        done(c, 0);
    }

    fn fake_game_set_state(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_game_set_state),
                ssx3_ee::s06::f_00231250__generated,
            );
        }
        done(c, 0);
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

    fn fake_audio_begin_dj(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_audio_begin_dj),
                ssx3_ee::s08::f_002a49e8__generated,
            );
        }
        done(c, 0);
    }

    fn fake_create_slot(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_create_slot),
                ssx3_ee::s11::f_00357a78__generated,
            );
        }
        let buf = c.g[A2][0] as u32;
        for i in 0..MULTIPARTICLE_RECORD_WORDS {
            let w = c.bus.read32(buf.wrapping_add((4 * i) as u32));
            c.bus.write32(JOURNAL3.wrapping_add((4 * i) as u32), w);
        }
        done(c, 0);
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get,
                prev_cell(fake_be_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_get_interface,
                prev_cell(fake_be_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144CE0),
                fake_location_id,
                prev_cell(fake_location_id),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022CEA8),
                fake_section_load,
                prev_cell(fake_section_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022D088),
                fake_section_activate,
                prev_cell(fake_section_activate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231250),
                fake_game_set_state,
                prev_cell(fake_game_set_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_get_instance,
                prev_cell(fake_audio_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A49E8),
                fake_audio_begin_dj,
                prev_cell(fake_audio_begin_dj),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00357A78),
                fake_create_slot,
                prev_cell(fake_create_slot),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- WScriptFn_SectionEventCommand. --------------------------------------------------------
    // Branches: defaults init vs already set (trailing word preserved), MEM_copy copy, counts
    // 0/negative/positive/high-word, fill equality/mismatch/int-conversion modes on slots 0..3,
    // Being -1 (no virtual call, nil return), Being 0..3 with a real rider record, vtable delta
    // 0/positive/negative/-0x6c0, Rider_IsComputer field 0 (not human, nil return) and nonzero
    // (human), sel < 8 (mode-table word loaded, high-bit sign extension) and sel >= 8, action
    // 0..5 (load/ignored/activate/user-select DJ/user-select/sky-swap) and a non-negative/
    // negative action >= 6 (skip), app-pointer mutation by the BE interface call (UI pointer
    // read afterwards), whole 64-bit BE/interface/audio results forwarded and whole-64-bit out
    // returned, aligned and 4-byte-offset out pointers. Not reached: the null rider-record
    // guard path (valid Beings always have a rider record), the event back-edge (no cycles) and
    // an argument index outside the four-word block (typed halts).

    fn old_section_event(c: &mut Cpu) {
        ssx3_ee::s10::f_00302210__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_section_event(c: &mut Cpu) {
        a_w_script_fn_section_event_command(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn setup_section_event(c: &mut Cpu, seed: u32) {
        let mut r = make_machine(c, seed, ENTRY_SECTION);
        let gp = GAME_GP;

        // Init flag and defaults template (the trailing word of the template is preserved by
        // the first-call init only through its low byte in the old body).
        put32(
            c,
            gp.wrapping_add(GP_SECTION_DEFAULTS_FLAG),
            if seed % 4 == 0 { 0 } else { 1 + seed % 2 },
        );
        fill(c, &mut r, SECTION_DEFAULTS, 4);

        // Parameter type table: mix of int (non-2) and float (2) declarations.
        let types = [
            if (seed / 4) % 2 == 0 { 2u32 } else { 1 },
            if (seed / 8) % 2 == 0 { 2 } else { 0 },
            1 + seed % 2,
            if (seed / 16) % 2 == 0 { 2 } else { 3 },
        ];
        for (i, t) in types.iter().enumerate() {
            put32(c, SECTION_PARAM_TYPES + 4 * i as u32, *t);
        }

        // Mode-name table (random words, including high-bit values).
        for i in 0..8u32 {
            let v = if (seed + i) % 5 == 0 {
                0x8000_0000 | (r.next_u32() & 0x7fff)
            } else {
                r.next_u32()
            };
            put32(c, SECTION_MODE_TABLE + 4 * i, v);
        }

        // The real rodata jump table.
        for (i, w) in SECTION_JUMP_WORDS.iter().enumerate() {
            put32(c, SECTION_JUMP_TABLE + 4 * i as u32, *w);
        }

        fill(c, &mut r, LUNO_NIL, 3);

        // App -> Game -> AI / SectionMan chains (two copies for the mutation case).
        put32(c, gp.wrapping_sub(GP_SSXAPP), APP1);
        put32(c, APP1.wrapping_add(APP_GAME), GAME1);
        put32(c, GAME1.wrapping_add(GAME_AI), AI1);
        put32(c, GAME1.wrapping_add(GAME_SECTION_MAN), UI1);
        put32(c, APP2.wrapping_add(APP_GAME), GAME2);
        put32(c, GAME2.wrapping_add(GAME_AI), AI2);
        put32(c, GAME2.wrapping_add(GAME_SECTION_MAN), UI2);

        let being_word = if seed % 5 == 0 {
            u32::MAX
        } else {
            (seed / 5) % 4
        };
        put32(c, gp.wrapping_add(GP_MANAGER), MANAGER1);
        put32(c, MANAGER1, being_word);
        for k in 0..4u32 {
            put32(c, AI1.wrapping_add(AI_RIDERS + 4 * k), RIDER1);
            put32(c, AI2.wrapping_add(AI_RIDERS + 4 * k), RIDER1);
        }

        // Rider record, its being vtable and the Rider_IsComputer field.
        fill(c, &mut r, RIDER1, 0x2000 / 4);
        fill(c, &mut r, VT1, 0x100 / 4);
        put32(c, RIDER1.wrapping_add(RIDER_BEING), VT1);
        let delta: i16 = match (seed / 3) % 5 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x20,
            _ => -0x6c0,
        };
        put16(c, VT1.wrapping_add(BEING_VT_DELTA), delta as u16);
        put32(c, VT1.wrapping_add(BEING_VT_FN), RIDER_IS_COMPUTER);
        let this_off = 0x6c0u32.wrapping_add(delta as i32 as u32);
        let field_word = if (seed / 7) % 3 == 0 {
            0
        } else {
            match seed % 4 {
                0 => 1,
                1 => 2,
                2 => 0x8000_0000,
                _ => 0xffff_ffff,
            }
        };
        put32(
            c,
            RIDER1.wrapping_add(this_off).wrapping_add(0x874),
            field_word,
        );

        // Whole-lane fake results and the optional app-pointer mutation.
        let be = high_bits(&mut r, seed) | (FX + 0x300) as u64;
        let iface = high_bits(&mut r, seed / 2 + 1) | (FX + 0x340) as u64;
        let audio = high_bits(&mut r, seed / 2 + 2) | (FX + 0x380) as u64;
        c.bus.write64(CTRL_BE, be);
        c.bus.write64(CTRL_IFACE, iface);
        c.bus.write64(CTRL_AUDIO, audio);
        put32(c, CTRL_MUTATE_APP, ((seed / 4) % 3 == 0) as u32);

        // Parameter entries 0..3 and count.
        let count: u64 = match (seed / 3) % 8 {
            0 => 0,
            1 => u64::MAX,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 4,
            6 => 0x0000_0001_0000_0003,
            _ => 0x8000_0000_0000_0000,
        };
        let action_val = match seed % 12 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 6,
            7 => 0xffff_ffff,
            8 => 0x8000_0000,
            9 => 0,
            10 => r.next_u32() % 6,
            _ => r.next_u32(),
        };
        let sel_val = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 7,
            4 => 8,
            5 => 0xffff_ffff,
            6 => r.next_u32() % 8,
            _ => 0x8000_0000 | (r.next_u32() & 7),
        };
        let id_val = match (seed / 7) % 4 {
            0 => 0,
            1 => 0xffff_ffff,
            2 => 0x8000_0000,
            _ => r.next_u32(),
        };
        // Entry 0: slot 0 (id), sometimes an int-to-float conversion.
        let kind0 = if types[0] == 2 && (seed / 32) % 2 == 0 {
            3
        } else {
            types[0]
        };
        let kind3 = if types[3] == 2 { 3 } else { 2 };
        let entries = [
            (0u32, id_val, kind0),
            (1, action_val, types[1]),
            (2, sel_val, types[2]),
            (3, r.next_u32(), kind3),
        ];
        for (j, (idx, val, kind)) in entries.iter().enumerate() {
            let rec = PARAMS1 + 16 * j as u32;
            put32(c, rec, *idx);
            put32(c, rec + 4, *val);
            put32(c, rec + 8, 0x1357_9bdf);
            put32(c, rec + 0xc, *kind);
        }
        if fakes::mix(seed as u64 ^ 0x5c41) & 1 == 1 {
            adopt_stale::<WScriptMan>(c, MANAGER1);
        }
        fill(c, &mut r, OUT1, 8);
        let out = OUT1 + 4 * (((seed / 13) % 2) as u32);
        let out_full = high_bits(&mut r, seed / 3 + 1) | out as u64;
        let params_full = (if seed % 7 == 0 {
            0x0000_beef_0000_0000u64
        } else {
            0
        }) | PARAMS1 as u64;
        c.g[A0][0] = out_full;
        c.g[A1][0] = count;
        c.g[A2][0] = params_full;
        c.g[A3][0] = 0;
    }

    #[test]
    fn w_script_fn_section_event_command_boundary() {
        fakes::boundary(old_section_event, new_section_event, 160, &|c, seed| {
            setup_section_event(c, seed);
        });
    }

    // --- RiderInTunnelFunc. --------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped). Branches: Being -1 (no writes), Being 0..3 with a valid
    // rider record (sets +0x3fc), a null rider record (the old guard path writes low word 0x3fc),
    // gp high-word junk ignored, aligned and 4-byte-offset out slots, whole 64-bit out returned.
    // Not reached: none (Being values beyond -1/0..3 would index unseeded AI slots).

    fn old_rider_in_tunnel(c: &mut Cpu) {
        ssx3_ee::s10::f_00303f80__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_rider_in_tunnel(c: &mut Cpu) {
        a_rider_in_tunnel_func(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn setup_rider_in_tunnel(c: &mut Cpu, seed: u32) {
        let mut r = make_machine(c, seed, ENTRY_RIDER);
        let gp = GAME_GP;
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER2);
        let being = match seed % 7 {
            0 => u32::MAX,
            1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 0,
            _ => u32::MAX,
        };
        put32(c, MANAGER2, being);
        put32(c, GAME_GP.wrapping_sub(GP_SSXAPP), WORLD2);
        put32(c, WORLD2.wrapping_add(APP_GAME), WORLD2_P);
        put32(c, WORLD2_P.wrapping_add(GAME_AI), WORLD2_Q);
        fill(c, &mut r, RIDER2, 0x4000 / 4);
        for k in 0..4u32 {
            let rider = if (seed / 7 + k) % 3 == 0 {
                0
            } else {
                RIDER2 + 0xc00 * k
            };
            put32(c, WORLD2_Q.wrapping_add(AI_RIDERS + 4 * k), rider);
            if rider != 0 {
                hold_live::<Rider>(c, rider);
            }
        }
        if fakes::mix(seed as u64 ^ 0x5c41) & 1 == 1 {
            adopt_stale::<WScriptMan>(c, MANAGER2);
        }
        fill(c, &mut r, LUNO_NIL, 3);
        fill(c, &mut r, OUT2, 4);
        let out = OUT2 + 4 * (((seed / 3) % 2) as u32);
        let out_full = high_bits(&mut r, seed) | out as u64;
        if seed % 5 == 0 {
            c.g[GP][0] = high_bits(&mut r, seed / 2 + 1) | gp as u64;
        }
        c.g[A0][0] = out_full;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    #[test]
    fn rider_in_tunnel_func_boundary() {
        fakes::boundary_mapped(
            old_rider_in_tunnel,
            new_rider_in_tunnel,
            128,
            &|c, seed| setup_rider_in_tunnel(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- WScriptFn_SpawnMultiParticle. ---------------------------------------------------------
    // Branches: defaults init vs already set (trailing bytes at +0xe0..+0xe3 preserved), the
    // 0xe4-byte MEM_copy, counts 0/negative/positive/high-word, fill equality/mismatch/
    // int-conversion modes on all 57 slots (including Id/MaxInst), record bytes journaled at the
    // CreateSlot call (stack buffer matches the old frame's record), whole 64-bit out returned,
    // aligned and 4-byte-offset out. Not reached: the event back-edge (no cycles) and an argument
    // index outside the 57-word record (typed halts).

    fn old_spawn_multi_particle(c: &mut Cpu) {
        ssx3_ee::s10::f_00306a90__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_spawn_multi_particle(c: &mut Cpu) {
        a_wscript_spawn_multi_particle(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn setup_spawn_multi_particle(c: &mut Cpu, seed: u32) {
        let mut r = make_machine(c, seed, ENTRY_MULTIPARTICLE);
        let gp = GAME_GP;
        put32(
            c,
            gp.wrapping_add(GP_MULTIPARTICLE_DEFAULTS_FLAG),
            if seed % 4 == 0 { 0 } else { 1 + seed % 2 },
        );
        fill(
            c,
            &mut r,
            MULTIPARTICLE_DEFAULTS,
            MULTIPARTICLE_RECORD_WORDS as u32,
        );
        for i in 0..MULTIPARTICLE_RECORD_WORDS as u32 {
            let t = match (seed as usize / 2 + i as usize) % 4 {
                0 => 2u32,
                1 => 1,
                2 => 0,
                _ => 2,
            };
            put32(c, MULTIPARTICLE_PARAM_TYPES + 4 * i, t);
        }
        put32(c, gp.wrapping_add(GP_MULTIPARTICLE_MAN), MPM_MAN);
        fill(c, &mut r, LUNO_NIL, 3);
        fill(c, &mut r, JOURNAL3, MULTIPARTICLE_RECORD_WORDS as u32);

        let count: u64 = match (seed / 4) % 8 {
            0 => 0,
            1 => u64::MAX,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 4,
            6 => 0x0000_0001_0000_0003,
            _ => 0x8000_0000_0000_0000,
        };
        let iters = loop_iters(count).min(4);
        for j in 0..iters {
            let idx = match j {
                0 if seed % 5 == 0 => (MP_ID / 4) as u32,
                0 if seed % 7 == 0 => (MP_MAX_INST / 4) as u32,
                _ => r.next_u32() % MULTIPARTICLE_RECORD_WORDS as u32,
            };
            let expected = c
                .bus
                .read32(MULTIPARTICLE_PARAM_TYPES.wrapping_add(idx.wrapping_shl(2)));
            let kind = match ((seed / 8 + j) % 4) as u32 {
                0 => expected,
                1 => {
                    if expected == 2 {
                        3
                    } else {
                        2
                    }
                }
                2 => {
                    if expected == 2 {
                        0
                    } else {
                        expected
                    }
                }
                _ => r.next_u32() % 4,
            };
            let val = match (seed as usize / 3 + j as usize) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            let rec = PARAMS3 + 16 * j;
            put32(c, rec, idx);
            put32(c, rec + 4, val);
            put32(c, rec + 8, 0x1357_9bdf);
            put32(c, rec + 0xc, kind);
        }
        fill(c, &mut r, OUT3, 8);
        let out = OUT3 + 4 * (((seed / 5) % 2) as u32);
        let out_full = high_bits(&mut r, seed) | out as u64;
        let params_full = (if seed % 7 == 0 {
            0x0000_beef_0000_0000u64
        } else {
            0
        }) | PARAMS3 as u64;
        c.g[A0][0] = out_full;
        c.g[A1][0] = count;
        c.g[A2][0] = params_full;
        c.g[A3][0] = 0;
    }

    #[test]
    fn wscript_spawn_multi_particle_boundary() {
        fakes::boundary(
            old_spawn_multi_particle,
            new_spawn_multi_particle,
            160,
            &|c, seed| {
                setup_spawn_multi_particle(c, seed);
            },
        );
    }
}

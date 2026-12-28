//! `seg_1fbe38_16` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-16`): the particle-data factory (`WorldObjFactory_AddParticleData`),
//! the collect-item script function (`WScriptFn_CollectItem`) and the start-event script function
//! (`WScriptFn_StartEvent`), in list order.
//!
//! The world-script manager (`being`, `inst`) and the script engine's `playing_nis_list` are read
//! typed (`read_wscript_man`, `read_script_engine`). The static default records, their once-init
//! flags, the `gp`-relative script type tables, the world-cache tag tables, the `SSXApp` chain, the
//! distance-threshold words, the per-loop rider/cBeing callbacks, the active nodes and their
//! v-tables, the particle-data heap block and `luno_gLunoNil` stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included). The old `MEM_copy` of a static template is folded into Rust byte/word copies
//! and mapped out of the boundary call log; the particle-data block is owned by this function and
//! written directly.
//!
//! Floats: `WorldObjFactory_AddParticleData` computes the viewer distance with the old VU0
//! sequence (`VuF32` `vmul`/`vadd`/`vmadda`/`vmadd`/`vsqrt` order) and compares it with the
//! guest threshold word through [`FpuF32::lt`] (FPU `c.lt.s`), and caps `LifeR` with the same
//! FPU compare; parameter int-to-float conversions use [`FpuF32::from_i32`] (`cvt.s.w`), matching
//! the old bits. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! stale argument registers for callees that ignore them, the template's trailing null byte
//! read-back through a stack copy, FPU/VU scratch leftovers, and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::script_engine::read_script_engine;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::read_wscript_man;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const MODOBJ_ADD_PARTICLE: u32 = 0x0035_5cb0;
const PARTICLE_CTOR: u32 = 0x0035_78a8;
const WSCRIPT_MAN_COLLECT_ITEM: u32 = 0x0030_b9a0;
const WSCRIPT_MAN_DEACTIVATE_ALL: u32 = 0x0030_b7f8;
const LUNO_CAST_INT: u32 = 0x0022_6610;
const SECTION_EVENT_BEGIN: u32 = 0x0022_d6c8;

// --- Guest data, constants and named offsets. --------------------------------------------------

const LUNO_NIL: u32 = 0x004c_9098;
const LUNO_TYPE: u32 = 0x08;
const LUNO_TYPE_INT: u32 = 1;
const ALLOC_FLAGS: u64 = 0x2000_0000;

/// `gp + 0xce8`: `cWScriptMan*` (typed: `being`, `inst`).
const GP_MANAGER: u32 = 0xce8;
const INSTANCE_RID: u32 = 0x78;
const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const INSTANCE_POSITION: u32 = 0x40;

/// `gp - 0x848`: `SSXApp*`; `+0x84` -> game; game `+0x0c` -> AI, `+0x78` -> SectionMan.
const GP_APP_SUB: u32 = 0x848;
const APP_GAME: u32 = 0x84;
/// `gp - 0x84c`: script engine (typed: `playing_nis_list`, 2 selects the viewer loops).
const GP_SCRIPT_ENGINE: u32 = 0x84c;

/// A player record's rider pointer (its ground motion's `_vb$6cRider` word, a typed `VbPtr`);
/// the rider's `position` (`+0x110`), its `cBeing` subobject at `+0x6c0` (the vtable pointer a
/// guest word) and the v-table slots `isComputer` (`+0x48`) and `getPosition` (`+0x28`).
const PLAYER_RIDER: u32 = 0x18;
const RIDER_POSITION: u32 = 0x110;
const RIDER_BEING: u32 = 0x6c0;
const BEING_VT_GET_POSITION: u32 = 0x28;
const BEING_VT_IS_COMPUTER: u32 = 0x48;

/// Active-node v-table slots and the root-transform row-3 offset.
const NODE_VTABLE: u32 = 0x0c;
const VT_IS_MOVE_NODE: u32 = 0x80;
const VT_GET_ROOT_TRANSFORM: u32 = 0xc0;
const MATRIX_ROW3: u32 = 0x30;

// AddParticle (`0x2fe840`).
const ADD_PARTICLE_FLAG_GP: u32 = 0x2538;
const ADD_PARTICLE_DEFAULTS: u32 = 0x004f_b858;
const ADD_PARTICLE_TYPES: u32 = 0x0044_62a0;
const ADD_PARTICLE_BYTES: u32 = 0xe0;
const ADD_PARTICLE_FILL_HEAD: u32 = 0x002f_e9f8;
const ADD_PARTICLE_DATA_SIZE: u64 = 0xe0;
const ADD_PARTICLE_DATA_NAME: u32 = 0x0048_9740;
const ADD_PARTICLE_INST_ID: u32 = 0xd8;
const ADD_PARTICLE_LIFE: u32 = 0x14;
const ADD_PARTICLE_LIFE_R: u32 = 0x1c;
const PARTICLE_NODE_SIZE: u64 = 0x2c;
const PARTICLE_NODE_NAME: u32 = 0x0048_9730;
/// The four gp-relative 30000-unit thresholds: active-node/viewer loops use the first pair,
/// the static-instance pair uses the second.
const GP_DIST_ACTIVE_PLAYERS: u32 = 0x337c;
const GP_DIST_ACTIVE_MISSION: u32 = 0x3378;
const GP_DIST_STATIC_PLAYERS: u32 = 0x3374;
const GP_DIST_STATIC_MISSION: u32 = 0x3370;
const AP_PLAYER_LOOP_ACTIVE: u32 = 0x002f_eb40;
const AP_MISSION_LOOP_ACTIVE: u32 = 0x002f_ebe8;
const AP_PLAYER_LOOP_STATIC: u32 = 0x002f_ecd0;
const AP_MISSION_LOOP_STATIC: u32 = 0x002f_ed78;

// WScriptFn_CollectItem (`0x301120`).
const COLLECT_FLAG_GP: u32 = 0x25c4;
const COLLECT_DEFAULTS: u32 = 0x004f_bbd0;
const COLLECT_TYPES_GP: u32 = 0x0b78;
const COLLECT_FILL_HEAD: u32 = 0x0030_1210;

// WScriptFn_StartEvent (`0x302048`).
const START_EVENT_FLAG_GP: u32 = 0x263c;
const START_EVENT_DEFAULTS: u32 = 0x004f_bc10;
const START_EVENT_TYPES_GP: u32 = 0x0bd0;
const START_EVENT_FILL_HEAD: u32 = 0x0030_20c8;
const SECTION_MODE_TABLE: u32 = 0x0044_5e40;
const SECTION_MODE_FREERIDE: u64 = 1;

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

/// Copy `len` bytes between guest addresses (the folded `MEM_copy` of a static template).
fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, len: u32) {
    let mut bytes = Vec::with_capacity(len as usize);
    for i in 0..len {
        bytes.push(c.bus.read8(src.wrapping_add(i)));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

/// Copy the 12-byte static `luno_gLunoNil` into `dst`: the old unaligned 8-byte read/store
/// followed by the 32-bit store of the third word.
fn write_nil(c: &mut Cpu, dst: u32) {
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(LUNO_NIL.wrapping_add(i as u32));
    }
    for (i, &b) in bytes[..8].iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
    let w = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    c.sw(dst.wrapping_add(8), w as u64);
}

/// Read a quadword as four VU lanes (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// The old four-lane VU0 length (`vaddw` -> `vmul` -> `vadday` -> `vmaddaz` -> `vmaddw` ->
/// `vsqrt`), returning the Q bits.
fn vec_len(v: [VuF32; 4]) -> VuF32 {
    let one = VuF32::ZERO + VuF32::ONE;
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, one, sq[2]);
    let sum = VuF32::madd(acc, one, sq[3]);
    VuF32::sqrt(sum)
}

/// Resolve a script instance id (`-1`: manager's current instance) through the world cache.
fn lookup_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return read_wscript_man(c, manager, |m| m.inst);
    }
    find_instance(c, id)
}

/// The shared script-argument overlay writing straight into a guest record (the heap block):
/// each 16-byte entry stores its value at `record[index]`, converting an int with `cvt.s.w` when
/// the type table expects a float (2) and the entry's own type differs.
fn fill_guest(c: &mut Cpu, record: u32, types: u32, count: u64, params: u64, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut left = count;
    let mut p = params as u32;
    loop {
        let idx = rd32(c, p);
        let arg_ty = rd32(c, p.wrapping_add(0x0c));
        let field_ty = rd32(c, types.wrapping_add(idx.wrapping_shl(2)));
        let raw = rd32(c, p.wrapping_add(4));
        let value = if arg_ty == field_ty || field_ty != 2 {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        let field = record.wrapping_add(idx.wrapping_shl(2));
        c.bus.write32(field, value);
        left = sx((left as u32).wrapping_sub(1));
        p = sx(p.wrapping_add(0x10)) as u32;
        if left == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// The same overlay into a Rust record (the 3-word collect/start-event blocks).
fn fill_slice(c: &mut Cpu, record: &mut [u32], types: u32, count: u64, params: u64, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut left = count;
    let mut p = params as u32;
    loop {
        let idx = rd32(c, p);
        let arg_ty = rd32(c, p.wrapping_add(0x0c));
        let field_ty = rd32(c, types.wrapping_add(idx.wrapping_shl(2)));
        let raw = rd32(c, p.wrapping_add(4));
        let value = if arg_ty == field_ty || field_ty != 2 {
            raw
        } else {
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
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Set the luno result slot `self + 8` to type 1, call `luno_cLunoVar_castInt(self)` with the
/// whole 64-bit `self`, and store `value` in the returned word.
fn store_int_result(c: &mut Cpu, self_full: u64, value: u32) -> R<()> {
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), LUNO_TYPE_INT as u64);
    let ptr = call_full(c, LUNO_CAST_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(ptr as u32, value as u64);
    Ok(())
}

/// The old `call_being_entry` helper of the collect/start-event script functions: fetch the
/// current being's rider (`SSXApp->Game->AI->Riders[being]`), convert the `cRider*` to its
/// `cBeing` subobject at `+0x6c0` with the old null guard, call the `isComputer` v-table slot
/// (`+0x48` delta, `+0x4c` method) with the adjusted `this`, and return the callee's whole `v0`
/// with its low bit inverted (`!isComputer`).
fn call_being_entry(c: &mut Cpu, being: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP_SUB));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let riders = c.read_object::<Ai, _>(ai, |a| a.riders);
    let rider = match riders.get(being as usize) {
        Some(r) => sx(*r),
        None => {
            (c.hooks.fatal)(
                c,
                0x002f_e840,
                "script rider index outside the AI rider table",
            );
            0
        }
    };
    let mut v1 = sx((rider as u32).wrapping_add(RIDER_BEING));
    if rider == 0 {
        v1 = 0;
    }
    let mut a0 = sx((v1 as u32).wrapping_sub(RIDER_BEING));
    if v1 == 0 {
        a0 = 0;
    }
    let block = c.lw((a0 as u32).wrapping_add(RIDER_BEING)) as u32;
    let base = sx((a0 as u32).wrapping_add(RIDER_BEING));
    let delta = c.lh(block.wrapping_add(BEING_VT_IS_COMPUTER)) as u32;
    let func = c.lw(block.wrapping_add(BEING_VT_IS_COMPUTER + 4)) as u32;
    let this = sx((base as u32).wrapping_add(delta));
    let v0 = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(v0 ^ 1)
}

/// `nearViewer`: when the script engine's NIS flag is 2, scan the AI's allocated players and
/// mission riders for one whose `getPosition` is closer than `limit` (VU0 length of the
/// four-lane difference); otherwise return true immediately. `active` selects the active-node
/// threshold pair (`0x337c`/`0x3378`) or the static-instance pair (`0x3374`/`0x3370`).
fn near_viewer(c: &mut Cpu, gp: u32, pos: [VuF32; 4], active: bool) -> R<bool> {
    let engine = rd32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
    if read_script_engine(c, engine, |e| e.playing_nis_list) != 2 {
        return Ok(true);
    }
    let app = rd32(c, gp.wrapping_sub(GP_APP_SUB));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    // One read of the AI's player and mission tables (the loops only run native code and
    // guest callees that do not write the AI).
    let (players_count, players_tab, mission_count, mission_rider) =
        c.read_object::<Ai, _>(ai, |a| {
            (
                a.players_allocated,
                a.players,
                a.mission_riders_loaded,
                a.mission_rider,
            )
        });
    let (plim_off, mlim_off, phead, mhead) = if active {
        (
            GP_DIST_ACTIVE_PLAYERS,
            GP_DIST_ACTIVE_MISSION,
            AP_PLAYER_LOOP_ACTIVE,
            AP_MISSION_LOOP_ACTIVE,
        )
    } else {
        (
            GP_DIST_STATIC_PLAYERS,
            GP_DIST_STATIC_MISSION,
            AP_PLAYER_LOOP_STATIC,
            AP_MISSION_LOOP_STATIC,
        )
    };
    let players = players_count as i64;
    if players > 0 {
        let limit = FpuF32(rd32(c, gp.wrapping_sub(plim_off)));
        let mut i: u64 = 0;
        while (i as i64) < players {
            let Some(&entry) = players_tab.get(i as usize) else {
                (c.hooks.fatal)(c, 0x0030_2048, "AI player index outside the player table");
                return Ok(false);
            };
            if near_entry(c, entry, pos, limit)? {
                return Ok(true);
            }
            i = sx((i as u32).wrapping_add(1));
            if (i as i64) < players && event_due(c) {
                deliver_event_here(c, phead);
            }
        }
    }
    let mission = mission_count as i64;
    if mission > 0 {
        let limit = FpuF32(rd32(c, gp.wrapping_sub(mlim_off)));
        let mut i: u64 = 0;
        while (i as i64) < mission {
            if i != 0 {
                (c.hooks.fatal)(c, 0x0030_2048, "AI mission rider index outside the table");
                return Ok(false);
            }
            let entry = mission_rider;
            if near_entry(c, entry, pos, limit)? {
                return Ok(true);
            }
            i = sx((i as u32).wrapping_add(1));
            if (i as i64) < mission && event_due(c) {
                deliver_event_here(c, mhead);
            }
        }
    }
    Ok(false)
}

/// One `nearViewer` list entry: player record `+0x18` (its `_vb$6cRider` word) -> rider ->
/// `cBeing` v-table slot 5 `getPosition` (+0x28 delta, +0x2c method) -> position quad, then the
/// VU0 length of the four-lane difference against `limit`. The getter answers the rider's own
/// `position` (read typed); any other pointer is read through a window.
fn near_entry(c: &mut Cpu, entry: u32, pos: [VuF32; 4], limit: FpuF32) -> R<bool> {
    let rider = vbase(c, entry.wrapping_add(PLAYER_RIDER));
    let base = rider.wrapping_add(RIDER_BEING);
    let block = rd32(c, base);
    let delta = c.lh(block.wrapping_add(BEING_VT_GET_POSITION)) as u32;
    let func = rd32(c, block.wrapping_add(BEING_VT_GET_POSITION + 4));
    let this = sx(base.wrapping_add(delta));
    let answer = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let other = if answer & 0xf == 0 && answer == rider.wrapping_add(RIDER_POSITION) {
        read_rider(c, rider, |r| r.position.map(|x| VuF32(x.to_bits())))
    } else {
        c.peek_at(&[answer], |c| rdq(c, answer))
    };
    let diff = [
        pos[0] - other[0],
        pos[1] - other[1],
        pos[2] - other[2],
        pos[3] - other[3],
    ];
    let len = vec_len(diff);
    Ok(FpuF32(len.0).lt(limit))
}

// --- WorldObjFactory_AddParticleData (0x2fe840). ----------------------------------------------

/// The first-call `sAddParticleDefaults` initialisation (`0x004fb858`): all words set except
/// the trailing null byte at `+0xdc`, which the old body reads and stores back unchanged.
fn init_add_particle_defaults(c: &mut Cpu, gp: u32) {
    let t = ADD_PARTICLE_DEFAULTS;
    c.sw(t, 1);
    c.sw(t.wrapping_add(4), 0);
    c.sw(t.wrapping_add(8), 0xbf80_0000);
    c.sw(t.wrapping_add(0x0c), 0x3f80_0000);
    c.sw(t.wrapping_add(0x10), 0x4080_0000);
    for off in (0x14..=0x80).step_by(4) {
        c.sw(t.wrapping_add(off), 0);
    }
    c.sw(t.wrapping_add(0x84), 0x3f80_0000);
    for off in [0x88, 0x8c, 0x90] {
        c.sw(t.wrapping_add(off), 0);
    }
    for off in [0x94, 0x98, 0x9c, 0xa0, 0xa4] {
        c.sw(t.wrapping_add(off), 0x3f80_0000);
    }
    for off in [0xa8, 0xac, 0xb0] {
        c.sw(t.wrapping_add(off), 0);
    }
    c.sw(t.wrapping_add(0xb4), 0x3f80_0000);
    for off in [0xb8, 0xbc, 0xc0] {
        c.sw(t.wrapping_add(off), 0);
    }
    c.sw(t.wrapping_add(0xc4), 0x10);
    c.sw(t.wrapping_add(0xc8), 0);
    c.sw(t.wrapping_add(0xcc), 0);
    c.sw(t.wrapping_add(0xd0), 1);
    c.sw(t.wrapping_add(0xd4), 0x41a0_0000);
    c.sw(t.wrapping_add(0xd8), 0xffff_ffff);
    c.sw(gp.wrapping_add(ADD_PARTICLE_FLAG_GP), 1);
}

/// `Result* WorldObjFactory_AddParticleData(Result* out, int n, Arg* params)` (0x2fe840,
/// `AddParticleFunc`): build the 0xe0-byte particle record on the heap (one-time defaults,
/// type-described script parameters, `LifeR` capped at `Life`), resolve its instance id, and
/// either attach it to an active move node (`cMoveNode_addParticle`), construct a new
/// `cParticleNode` on a static instance, or delete it — only when a rider/player view target is
/// within the viewer distance. Copies the static nil result into `out` and returns the whole
/// incoming `out`.
pub fn wof_add_particle_data(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xd0, |c, _frame| {
        if rd32(c, gp.wrapping_add(ADD_PARTICLE_FLAG_GP)) == 0 {
            init_add_particle_defaults(c, gp);
        }
        let buf_full = call_full(
            c,
            MEM_ALLOC_NAMED,
            [
                ADD_PARTICLE_DATA_SIZE,
                sx(ADD_PARTICLE_DATA_NAME),
                ALLOC_FLAGS,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let buf = buf_full as u32;
        c.sw(buf.wrapping_add(ADD_PARTICLE_INST_ID), 0xffff_ffff);
        copy_bytes(c, buf, ADD_PARTICLE_DEFAULTS, ADD_PARTICLE_BYTES);
        fill_guest(
            c,
            buf,
            ADD_PARTICLE_TYPES,
            count,
            params,
            ADD_PARTICLE_FILL_HEAD,
        );
        let life = FpuF32(c.bus.read32(buf.wrapping_add(ADD_PARTICLE_LIFE)));
        let life_r = FpuF32(c.bus.read32(buf.wrapping_add(ADD_PARTICLE_LIFE_R)));
        if life.lt(life_r) {
            c.bus.write32(buf.wrapping_add(ADD_PARTICLE_LIFE_R), life.0);
        }
        let id = c.bus.read32(buf.wrapping_add(ADD_PARTICLE_INST_ID));
        let obj = lookup_instance(c, gp, id);
        let active = rd32(c, obj.wrapping_add(INSTANCE_ACTIVE_NODE));
        if active != 0 {
            let vt = rd32(c, active.wrapping_add(NODE_VTABLE));
            let delta = c.lh(vt.wrapping_add(VT_IS_MOVE_NODE)) as u32;
            let func = rd32(c, vt.wrapping_add(VT_IS_MOVE_NODE + 4));
            let is_move = call_full(
                c,
                func,
                [sx(active.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
            )?;
            if is_move != 0 {
                let vt2 = rd32(c, active.wrapping_add(NODE_VTABLE));
                let delta2 = c.lh(vt2.wrapping_add(VT_GET_ROOT_TRANSFORM)) as u32;
                let func2 = rd32(c, vt2.wrapping_add(VT_GET_ROOT_TRANSFORM + 4));
                let mat = call_full(
                    c,
                    func2,
                    [sx(active.wrapping_add(delta2)), 0, 0, 0, 0, 0, 0, 0],
                )? as u32;
                let pos = rdq(c, mat.wrapping_add(MATRIX_ROW3));
                if near_viewer(c, gp, pos, true)? {
                    call_full(
                        c,
                        MODOBJ_ADD_PARTICLE,
                        [sx(active), buf_full, 0, 0, 0, 0, 0, 0],
                    )?;
                    write_nil(c, out);
                    return Ok(out_full);
                }
            }
            call_full(c, BUILTIN_DELETE, [buf_full, 0, 0, 0, 0, 0, 0, 0])?;
        } else {
            let pos = rdq(c, obj.wrapping_add(INSTANCE_POSITION));
            if near_viewer(c, gp, pos, false)? {
                let node_full = call_full(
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
                    [node_full, 1, sx(obj), buf_full, 0, 0, 0, 0],
                )?;
                write_nil(c, out);
                return Ok(out_full);
            }
            call_full(c, BUILTIN_DELETE, [buf_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_CollectItem (0x301120). --------------------------------------------------------

/// `cLunoVar* WScriptFn_CollectItem(cLunoVar* self, int n, Arg* params)` (0x301120,
/// `CollectFunc`): when the script's rider is a human (`!isComputer`), overlay the 12-byte
/// collect record (PoolId/InstId, defaults `-1,-1`) with the script arguments; when the item id
/// is not `-1`, resolve an instance of `-1` to the manager instance's `m_RID`, call
/// `WScriptMan_CollectItem(manager, being, item, instance)`, and store the int result `1` in
/// `self` (type 1); otherwise store int `0`. Returns the whole incoming `self`.
pub fn wscript_fn_collect_item(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x80, |c, _frame| {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being_full = sx(read_wscript_man(c, manager, |m| m.being) as u32);
        let part_a = if being_full == u64::MAX {
            0u64
        } else {
            call_being_entry(c, being_full as u32)?
        };
        if part_a == 0 {
            store_int_result(c, out_full, 0)?;
            return Ok(out_full);
        }
        if rd32(c, gp.wrapping_add(COLLECT_FLAG_GP)) == 0 {
            c.sw(COLLECT_DEFAULTS, 0xffff_ffff);
            c.sw(COLLECT_DEFAULTS.wrapping_add(4), 0xffff_ffff);
            c.sw(gp.wrapping_add(COLLECT_FLAG_GP), 1);
        }
        let mut rec = [
            rd32(c, COLLECT_DEFAULTS),
            rd32(c, COLLECT_DEFAULTS.wrapping_add(4)),
            rd32(c, COLLECT_DEFAULTS.wrapping_add(8)),
        ];
        fill_slice(
            c,
            &mut rec,
            gp.wrapping_add(COLLECT_TYPES_GP),
            count,
            params,
            COLLECT_FILL_HEAD,
        );
        if rec[0] != 0xffff_ffff {
            let instance = if rec[1] != 0xffff_ffff {
                rec[1]
            } else {
                let manager_now = rd32(c, gp.wrapping_add(GP_MANAGER));
                let inst = read_wscript_man(c, manager_now, |m| m.inst);
                rd32(c, inst.wrapping_add(INSTANCE_RID))
            };
            let manager_full = c.lw(gp.wrapping_add(GP_MANAGER));
            call_full(
                c,
                WSCRIPT_MAN_COLLECT_ITEM,
                [
                    manager_full,
                    being_full,
                    sx(rec[0]),
                    sx(instance),
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            store_int_result(c, out_full, 1)?;
            return Ok(out_full);
        }
        store_int_result(c, out_full, 0)?;
        Ok(out_full)
    })
}

// --- WScriptFn_StartEvent (0x302048). ---------------------------------------------------------

/// `Result* WScriptFn_StartEvent(Result* out, int n, Arg* params)` (0x302048,
/// `SetGameModeFunc`): when the script's rider is a human, overlay the 12-byte event record
/// (`Mode`, `Cmd`) with the script arguments; if the second (command) word is zero, deactivate
/// missions unless the mode is free ride (`1`) and call `cSectionMan_eventbegin(SectionMan,
/// mode)`. Copies the static nil result into `out` and returns the whole incoming `out`.
pub fn wscript_fn_start_event(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, _frame| {
        if rd32(c, gp.wrapping_add(START_EVENT_FLAG_GP)) == 0 {
            c.sw(START_EVENT_DEFAULTS, 0xffff_ffff);
            c.sw(START_EVENT_DEFAULTS.wrapping_add(4), 0xffff_ffff);
            c.sw(gp.wrapping_add(START_EVENT_FLAG_GP), 1);
        }
        let mut rec = [
            rd32(c, START_EVENT_DEFAULTS),
            rd32(c, START_EVENT_DEFAULTS.wrapping_add(4)),
            rd32(c, START_EVENT_DEFAULTS.wrapping_add(8)),
        ];
        fill_slice(
            c,
            &mut rec,
            gp.wrapping_add(START_EVENT_TYPES_GP),
            count,
            params,
            START_EVENT_FILL_HEAD,
        );
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being_full = sx(read_wscript_man(c, manager, |m| m.being) as u32);
        let part_a = if being_full == u64::MAX {
            0u64
        } else {
            call_being_entry(c, being_full as u32)?
        };
        if part_a != 0 {
            let mode_arg = sx(rec[0]);
            let cmd_full = sx(rec[1]);
            let id_in_range = mode_arg < 8u64;
            let app = rd32(c, gp.wrapping_sub(GP_APP_SUB));
            let game = rd32(c, app.wrapping_add(APP_GAME));
            let section_full = c.read_object::<GameModule, _>(game, |g| g.section_man);
            let section_full = sx(section_full);
            let mut mode: u64 = 0;
            if id_in_range {
                let table = SECTION_MODE_TABLE.wrapping_add((mode_arg as u32).wrapping_shl(2));
                mode = c.lw(table);
            }
            if cmd_full == 0 {
                if mode != SECTION_MODE_FREERIDE {
                    let manager_full = c.lw(gp.wrapping_add(GP_MANAGER));
                    call_full(
                        c,
                        WSCRIPT_MAN_DEACTIVATE_ALL,
                        [manager_full, 0, 0, 0, 0, 0, 0, 0],
                    )?;
                }
                call_full(
                    c,
                    SECTION_EVENT_BEGIN,
                    [section_full, mode, 0, 0, 0, 0, 0, 0],
                )?;
            }
        }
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

fn a_wof_add_particle_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wof_add_particle_data(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_collect_item(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_collect_item(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_start_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_start_event(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_e840,
        a_wof_add_particle_data,
        "WorldObjFactory_AddParticleData",
    ),
    (
        0x0030_1120,
        a_wscript_fn_collect_item,
        "WScriptFn_CollectItem",
    ),
    (
        0x0030_2048,
        a_wscript_fn_start_event,
        "WScriptFn_StartEvent",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{adopt_stale, hold_live};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::ScriptEngine;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    /// `cWScriptMan::Inst` and `cSSXScriptEngine::mPlayingNISList`.
    const MANAGER_INSTANCE: u32 = 0x290;
    const ENGINE_NIS_PLAYING: u32 = 0x550;

    const GP_WORLD_CACHE: u32 = 0x16c8;
    const SECTION_ENTRIES: u32 = 0x1c;
    const WORLD_SECTIONS: u32 = 0x08;

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const GAME_SECTION_MAN: u32 = 0x78;
    const AI_RIDERS: u32 = 0x28;
    const AI_PLAYERS: u32 = 0x40;
    const AI_PLAYERS_COUNT: u32 = 0x7c;
    const AI_MISSION_RIDERS: u32 = 0x70;
    const AI_MISSION_COUNT: u32 = 0x88;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row
    /// `seg_1fbe38_16`).
    const GATE: u32 = DATA + 0x4570;
    const MAGIC: u32 = 0x5e31_0015;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x3_ff00;
    const CTRL: u32 = FX + 0x3_fe00;
    const MEM_COPY: u32 = 0x003e_6574;

    // AddParticle fixture addresses (all inside FX..FX+0x40000).
    const AP_PARAMS: u32 = FX + 0x1000;
    const AP_OUT: u32 = FX + 0x2000;
    /// The typed engine (0xa50) and manager (0x498) sit clear of the other blocks.
    const AP_ENGINE: u32 = FX + 0x10000;
    const AP_APP: u32 = FX + 0x3100;
    const AP_GAME: u32 = FX + 0x3200;
    const AP_AI: u32 = FX + 0x3300;
    const AP_OBJ: u32 = FX + 0x3400;
    const AP_MANAGER: u32 = FX + 0x11000;
    const AP_NODE: u32 = FX + 0x3600;
    const AP_VT: u32 = FX + 0x3700;
    const AP_WORLD: u32 = FX + 0x3800;
    const AP_ROOT: u32 = FX + 0x3900;
    const AP_SECTIONS: u32 = FX + 0x3a00;
    const AP_SECTION: u32 = FX + 0x3b00;
    const AP_ENTRIES: u32 = FX + 0x3c00;
    const AP_PLAYER_OBJS: u32 = FX + 0x30000;
    const AP_MISSION_OBJS: u32 = FX + 0x30400;
    const AP_RIDERS: u32 = FX + 0x31000;
    const AP_VBLOCK: u32 = FX + 0x36000;
    const AP_ALLOC_BUF: u32 = FX + 0x37000;
    const AP_ALLOC_NODE: u32 = FX + 0x37200;

    // Shared collect/start-event fixture addresses.
    const CI_PARAMS: u32 = FX + 0x1000;
    const CI_OUT: u32 = FX + 0x1200;
    const CI_MANAGER: u32 = FX + 0x4000;
    const CI_INST: u32 = FX + 0x1500;
    const CI_APP: u32 = FX + 0x1600;
    const CI_GAME: u32 = FX + 0x1700;
    const CI_AI: u32 = FX + 0x1800;
    const CI_RIDER: u32 = FX + 0x1900;
    const CI_VBLOCK: u32 = FX + 0x2000;

    const SE_PARAMS: u32 = FX + 0x1000;
    const SE_OUT: u32 = FX + 0x1200;
    const SE_MANAGER: u32 = FX + 0x4000;
    const SE_APP: u32 = FX + 0x1600;
    const SE_GAME: u32 = FX + 0x1700;
    const SE_SECTION: u32 = FX + 0x1800;
    const SE_AI: u32 = FX + 0x1900;
    const SE_RIDER: u32 = FX + 0x1a00;
    const SE_VBLOCK: u32 = FX + 0x2000;

    // Fixture-only rider/node fields.
    const RIDER_POSITION: u32 = 0x110;
    const RIDER_IS_HUMAN: u32 = 0x874;
    const NODE_INSTANCE: u32 = 0x18;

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
        let full = full64(r);
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full & 0xffff_ffff_0000_0000,
        }
    }

    fn params_high(seed: u32) -> u64 {
        if seed % 5 == 0 {
            0x0000_beef_0000_0000
        } else {
            0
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
        let r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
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
        let ptr = if size == 0xe0 {
            AP_ALLOC_BUF
        } else {
            AP_ALLOC_NODE
        };
        let high = c.bus.read64(CTRL) & 0xffff_ffff_0000_0000;
        c.g[V0][0] = high | ptr as u64;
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

    fn fake_add_particle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_particle),
                ssx3_ee::s11::f_00355cb0__generated,
            );
        }
        c.g[V0][0] = 0;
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

    fn fake_collect_item(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collect_item),
                ssx3_ee::s10::f_0030b9a0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_deactivate_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_deactivate_all),
                ssx3_ee::s10::f_0030b7f8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_event_begin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_begin),
                ssx3_ee::s05::f_0022d6c8__generated,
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
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355CB0),
                fake_add_particle,
                prev_cell(fake_add_particle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003578A8),
                fake_particle_ctor,
                prev_cell(fake_particle_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B9A0),
                fake_collect_item,
                prev_cell(fake_collect_item),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030B7F8),
                fake_deactivate_all,
                prev_cell(fake_deactivate_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022D6C8),
                fake_event_begin,
                prev_cell(fake_event_begin),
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

    // --- WorldObjFactory_AddParticleData. -------------------------------------------------------
    // Branches reached: template init fresh vs initialised (all default words); count 0, negative,
    // positive 1..3 and a positive high-word count; fill kind match, int expected != 2 mismatch and
    // cvt.s.w conversion; LifeR > Life clamp vs no clamp; instance id -1 with live/null manager
    // instance and an id through the world cache with missing section, zero tag and resolved object;
    // active node absent (static position) and present (isMoveNode real false/true leaves, signed
    // vtable deltas, getRootTransform returns the instance matrix); engine NIS flag != 2 (near
    // immediately) and == 2 with player/mission counts negative/zero/positive, loop hit on first or
    // second entry, mission-loop hit after player misses, all-miss; near true active ->
    // cMoveNode_addParticle, near true static -> allocator + particle constructor, both delete
    // paths; nil result copy and whole-64-bit return. Not reached: event delivery at loop back
    // edges (60 Hz fixtures charge too few old cycles for an event to be due).

    pair!(
        old_add_particle,
        new_add_particle,
        ssx3_ee::s10::f_002fe840__generated,
        a_wof_add_particle_data
    );

    #[test]
    fn wof_add_particle_data_boundary() {
        fakes::boundary_mapped(
            old_add_particle,
            new_add_particle,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_e840);
                let init = seed % 2;
                let count =
                    [0u64, u64::MAX, 1, 2, 3, 0x0000_0001_0000_0001][((seed / 2) % 6) as usize];
                let id_mode = (seed / 12) % 5;
                let node_mode = (seed / 30) % 4;
                let near_plan = ((seed / 120) % 2) == 1;
                let loop_mode = (seed / 5) % 5;
                let life_sel = (seed / 7) % 4;
                let engine_flag = match seed % 16 {
                    0 => 0u32,
                    8 => 1,
                    _ => 2,
                };
                fill(c, &mut r, ADD_PARTICLE_DEFAULTS, ADD_PARTICLE_BYTES / 4);
                let (life, life_r) = match life_sel {
                    0 => (5.0f32, 10.0f32),
                    1 => (10.0f32, 5.0f32),
                    2 => (-1.0f32, 0.0f32),
                    _ => (2.0f32, 2.0f32),
                };
                put32(c, ADD_PARTICLE_DEFAULTS + 0x14, life.to_bits());
                put32(c, ADD_PARTICLE_DEFAULTS + 0x1c, life_r.to_bits());
                put32(c, GAME_GP + ADD_PARTICLE_FLAG_GP, init);
                for i in 0..16u32 {
                    let t = [0u32, 2, 0, 2, 1, 0, 2, 1][((i + seed) % 8) as usize];
                    put32(c, ADD_PARTICLE_TYPES + 4 * i, t);
                }
                put32(c, ADD_PARTICLE_TYPES, 0);

                fill(c, &mut r, AP_PARAMS, 0x80 / 4);
                let id_val = if id_mode < 2 {
                    0xffff_ffff
                } else {
                    0x0000_0101
                };
                let iters = loop_iters(count).min(4);
                if iters >= 1 {
                    put32(c, AP_PARAMS, 0);
                    put32(c, AP_PARAMS + 4, id_val);
                    put32(c, AP_PARAMS + 0xc, 0);
                }
                let slots = [1u32, 2, 3, 4, 6, 8, 9, 10];
                for j in 1..iters {
                    let at = AP_PARAMS + 0x10 * j;
                    let idx = slots[((j - 1 + seed) as usize) % slots.len()];
                    let expected = c.bus.read32(ADD_PARTICLE_TYPES + 4 * idx);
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
                    let val = match (seed + j * 3) % 4 {
                        0 => 0x8000_0000,
                        1 => 0x7fff_ffff,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, at, idx);
                    put32(c, at + 4, val);
                    put32(c, at + 0xc, kind);
                }

                put32(c, GAME_GP + GP_WORLD_CACHE, AP_WORLD);
                put32(c, AP_WORLD, AP_ROOT);
                hold_live::<World>(c, AP_WORLD);
                put32(c, AP_ROOT + WORLD_SECTIONS, AP_SECTIONS);
                for i in 0..4u32 {
                    put32(c, AP_SECTIONS + 4 * i, 0);
                }
                if id_mode >= 3 {
                    put32(c, AP_SECTIONS + 4 * (0x101 & 0xff), AP_SECTION);
                }
                put32(c, AP_SECTION + SECTION_ENTRIES, AP_ENTRIES);
                for i in 0..4u32 {
                    put32(c, AP_ENTRIES + 4 * i, 0);
                }
                if id_mode == 4 {
                    let word = ((AP_OBJ >> 2) << 8) | 0x5a;
                    put32(c, AP_ENTRIES + 4 * ((0x101u32 >> 8) & 0xff), word);
                }
                put32(c, GAME_GP + GP_MANAGER, AP_MANAGER);
                put32(c, AP_MANAGER, 0);
                put32(
                    c,
                    AP_MANAGER + MANAGER_INSTANCE,
                    if id_mode == 0 { AP_OBJ } else { 0 },
                );

                put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), AP_ENGINE);
                put32(c, AP_ENGINE + ENGINE_NIS_PLAYING, engine_flag);
                put32(c, GAME_GP.wrapping_sub(GP_APP_SUB), AP_APP);
                put32(c, AP_APP + APP_GAME, AP_GAME);
                put32(c, AP_GAME + GAME_AI, AP_AI);
                let (pc, mc) = match loop_mode {
                    0 => (0i32, 0i32),
                    1 => (2, 0),
                    2 => (0, 1),
                    3 => (2, 1),
                    _ => (2, 1),
                };
                let pc = if seed % 11 == 0 { -1 } else { pc };
                let mc = if seed % 13 == 0 { -1 } else { mc };
                put32(c, AP_AI + AI_PLAYERS_COUNT, pc as u32);
                put32(c, AP_AI + AI_MISSION_COUNT, mc as u32);
                for i in 0..4u32 {
                    let pobj = AP_PLAYER_OBJS + 0x100 * i;
                    let mobj = AP_MISSION_OBJS + 0x100 * i;
                    let prider = AP_RIDERS + 0x900 * i;
                    let mrider = AP_RIDERS + 0x900 * (4 + i);
                    put32(c, AP_AI + AI_PLAYERS + 4 * i, pobj);
                    if i == 0 {
                        put32(c, AP_AI + AI_MISSION_RIDERS, mobj);
                    }
                    put32(c, pobj + PLAYER_RIDER, prider);
                    put32(c, mobj + PLAYER_RIDER, mrider);
                    for rider in [prider, mrider] {
                        put32(c, rider + RIDER_BEING, AP_VBLOCK);
                        put32(c, rider + RIDER_POSITION, 0.5f32.to_bits());
                        put32(c, rider + RIDER_POSITION + 4, 0);
                        put32(c, rider + RIDER_POSITION + 8, 0);
                        put32(c, rider + RIDER_POSITION + 0xc, 0);
                        put32(c, rider + RIDER_IS_HUMAN, 1);
                    }
                }
                put32(c, AP_RIDERS + 0x110, 2.0f32.to_bits());
                put32(c, AP_RIDERS + 0x900 + 0x110, 0.5f32.to_bits());
                put32(c, AP_RIDERS + 0x900 * 4 + 0x110, 0.5f32.to_bits());

                for i in 0..0x40u32 {
                    put32(c, AP_VBLOCK + 4 * i, 0);
                }
                put16(c, AP_VBLOCK + BEING_VT_GET_POSITION, (-0x6c0i16) as u16);
                put32(c, AP_VBLOCK + BEING_VT_GET_POSITION + 4, 0x0014_08f0);
                put16(c, AP_VBLOCK + BEING_VT_IS_COMPUTER, (-0x6c0i16) as u16);
                put32(c, AP_VBLOCK + BEING_VT_IS_COMPUTER + 4, 0x0014_0bc8);

                fill(c, &mut r, AP_OBJ, 0x40 / 4);
                put32(c, AP_OBJ + INSTANCE_ACTIVE_NODE, 0);
                for i in 0..4u32 {
                    put32(c, AP_OBJ + INSTANCE_POSITION + 4 * i, 0);
                }
                for i in 0..0x80u32 {
                    put32(c, AP_VT + 4 * i, 0);
                }
                let (is_move, delta) = match node_mode {
                    0 => (false, 0i16),
                    1 => (false, [0i16, 4, -8, 0x7ffc][((seed / 3) % 4) as usize]),
                    2 => (true, 0i16),
                    _ => (true, 4i16),
                };
                if node_mode != 0 {
                    put32(c, AP_OBJ + INSTANCE_ACTIVE_NODE, AP_NODE);
                    put32(c, AP_NODE + NODE_VTABLE, AP_VT);
                    put32(c, AP_NODE + NODE_INSTANCE, AP_OBJ);
                    put16(c, AP_VT + VT_IS_MOVE_NODE, delta as u16);
                    put32(
                        c,
                        AP_VT + VT_IS_MOVE_NODE + 4,
                        if is_move { 0x0036_0dd0 } else { 0x0036_0918 },
                    );
                    put16(c, AP_VT + VT_GET_ROOT_TRANSFORM, 0);
                    put32(c, AP_VT + VT_GET_ROOT_TRANSFORM + 4, 0x0036_0970);
                }

                let huge = 1.0e30f32.to_bits();
                let neg = (-1.0f32).to_bits();
                let one = 1.0f32.to_bits();
                let sensitive = near_plan && (seed / 3) % 7 == 0;
                let (lim_p, lim_m) = if !near_plan {
                    (neg, neg)
                } else if sensitive {
                    (one, one)
                } else {
                    match loop_mode {
                        3 => (neg, huge),
                        4 => (huge, neg),
                        _ => (huge, huge),
                    }
                };
                let (ap_p, ap_m, st_p, st_m) = if node_mode == 0 {
                    (neg, neg, lim_p, lim_m)
                } else {
                    (lim_p, lim_m, neg, neg)
                };
                put32(c, GAME_GP.wrapping_sub(GP_DIST_ACTIVE_PLAYERS), ap_p);
                put32(c, GAME_GP.wrapping_sub(GP_DIST_ACTIVE_MISSION), ap_m);
                put32(c, GAME_GP.wrapping_sub(GP_DIST_STATIC_PLAYERS), st_p);
                put32(c, GAME_GP.wrapping_sub(GP_DIST_STATIC_MISSION), st_m);

                fill(c, &mut r, AP_OUT, 0x20 / 4);
                fill(c, &mut r, AP_ALLOC_BUF, 0x40);
                c.bus.write64(CTRL, high_bits(&mut r, seed));
                seed_nil(c, &mut r);
                // On about half the seeds the players' `_vb$6cRider` words and the riders the
                // loops reach (players 0, 1 and the mission rider) are typed, as in a race, their
                // blocks made wrong: the getter's answer is then read from the typed rider.
                // Rider 1 overlaps rider 0's block (0x900 apart) and stays a block.
                if fakes::mix(seed as u64 ^ 0x7e57) & 1 == 1 {
                    for i in 0..4u32 {
                        for obj in [AP_PLAYER_OBJS, AP_MISSION_OBJS] {
                            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                                c,
                                obj + 0x100 * i + PLAYER_RIDER,
                            );
                        }
                    }
                    for rider in [AP_RIDERS, AP_RIDERS + 0x900 * 4] {
                        crate::difftest::adopt_stale::<ssx3_game_base::race::Rider>(c, rider);
                    }
                }
                if fakes::mix(seed as u64 ^ 0x5c41) & 1 == 1 {
                    adopt_stale::<WScriptMan>(c, AP_MANAGER);
                    adopt_stale::<ScriptEngine>(c, AP_ENGINE);
                }
                let out_full = high_bits(&mut r, seed) | AP_OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | AP_PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_CollectItem. -----------------------------------------------------------------
    // Branches reached: manager being -1 (skip), riders 0..3; rider slot null / wrap-guard
    // (callback at low 0x6c0 with target 0) and live Rider_IsComputer via the cBeing v-table slot
    // (human vs computer); init flag fresh vs initialised; count 0, negative, 1..3 and fill match,
    // non-float mismatch, int-to-float conversion; item id -1 vs set (0, 0x101, 0x7fffffff),
    // instance id -1 resolved to Inst->m_RID vs kept; WScriptMan_CollectItem call; castInt result
    // pointer store for result 0 and 1 (type word 1); init flag not consulted on non-human paths;
    // whole-64-bit self returned. Not reached: event delivery at loop back edges (60 Hz fixtures
    // charge too few old cycles for an event to be due).

    pair!(
        old_collect_item,
        new_collect_item,
        ssx3_ee::s10::f_00301120__generated,
        a_wscript_fn_collect_item
    );

    #[test]
    fn wscript_fn_collect_item_boundary() {
        fakes::boundary_mapped(
            old_collect_item,
            new_collect_item,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_1120);
                let init = seed % 2;
                let count = [0u64, u64::MAX, 1, 2, 3][((seed / 2) % 5) as usize];
                let being = [0xffff_ffffu32, 0, 1, 2, 3][((seed / 10) % 5) as usize];
                let item_word =
                    [0xffff_ffffu32, 0x0000_0101, 0, 0x7fff_ffff][((seed / 50) % 4) as usize];
                let inst_sel = (seed / 37) % 3;
                let human = (seed / 11) % 2;
                let rider_ptr = match (seed / 23) % 3 {
                    0 => 0u32,
                    1 => 0xffff_f940,
                    _ => CI_RIDER,
                };
                fill(c, &mut r, COLLECT_DEFAULTS, 3);
                put32(c, COLLECT_DEFAULTS, item_word);
                put32(
                    c,
                    COLLECT_DEFAULTS + 4,
                    if inst_sel == 0 { 0xffff_ffff } else { 0x55 },
                );
                put32(c, GAME_GP + COLLECT_FLAG_GP, init);
                put32(c, GAME_GP + COLLECT_TYPES_GP, 0);
                put32(c, GAME_GP + COLLECT_TYPES_GP + 4, 2);
                fill(c, &mut r, CI_PARAMS, 0x80 / 4);
                let iters = loop_iters(count).min(4);
                if iters >= 1 {
                    put32(c, CI_PARAMS, 0);
                    put32(c, CI_PARAMS + 4, item_word);
                    put32(c, CI_PARAMS + 0xc, if seed % 3 == 0 { 1 } else { 0 });
                }
                if iters >= 2 {
                    let at = CI_PARAMS + 0x10;
                    put32(c, at, 1);
                    let (val, kind) = if inst_sel == 0 {
                        (0xffff_ffffu32, 2u32)
                    } else {
                        match (seed / 7) % 3 {
                            0 => (r.next_u32(), 2),
                            1 => (r.next_u32(), 1),
                            _ => (0x3f80_0000, 0),
                        }
                    };
                    put32(c, at + 4, val);
                    put32(c, at + 0xc, kind);
                }
                for j in 2..iters {
                    let at = CI_PARAMS + 0x10 * j;
                    put32(c, at, 0);
                    put32(c, at + 4, item_word);
                    put32(c, at + 0xc, 0);
                }
                put32(c, GAME_GP + GP_MANAGER, CI_MANAGER);
                put32(c, CI_MANAGER, being);
                put32(c, CI_MANAGER + MANAGER_INSTANCE, CI_INST);
                put32(c, CI_INST + INSTANCE_RID, 0x2468_1357);
                put32(c, GAME_GP.wrapping_sub(GP_APP_SUB), CI_APP);
                put32(c, CI_APP + APP_GAME, CI_GAME);
                put32(c, CI_GAME + GAME_AI, CI_AI);
                for slot in 0..4u32 {
                    put32(c, CI_AI + AI_RIDERS + 4 * slot, rider_ptr);
                }
                put32(c, CI_RIDER + RIDER_BEING, CI_VBLOCK);
                put32(c, CI_RIDER + RIDER_IS_HUMAN, human);
                for i in 0..0x40u32 {
                    put32(c, CI_VBLOCK + 4 * i, 0);
                }
                put16(c, CI_VBLOCK + BEING_VT_IS_COMPUTER, (-0x6c0i16) as u16);
                put32(c, CI_VBLOCK + BEING_VT_IS_COMPUTER + 4, 0x0014_0bc8);
                fill(c, &mut r, CI_OUT, 0x20 / 4);
                if fakes::mix(seed as u64 ^ 0x5c41) & 1 == 1 {
                    adopt_stale::<WScriptMan>(c, CI_MANAGER);
                }
                let out_full = high_bits(&mut r, seed) | CI_OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | CI_PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }

    // --- WScriptFn_StartEvent. ------------------------------------------------------------------
    // Branches reached: init flag fresh vs initialised; count 0, negative, 1..3 and fill match,
    // non-float mismatch, int-to-float conversion; being -1 (skip), riders 0..3 with human vs
    // computer via cBeing isComputer; mode index in/out of range (including high-bit words);
    // command word zero vs nonzero; mode table free-ride (skip deactivate) vs other modes
    // (deactivate call); SectionMan eventbegin with SectionMan and mode; nil result copy and
    // whole-64-bit return. Not reached: event delivery at loop back edges (60 Hz fixtures charge
    // too few old cycles for an event to be due).

    pair!(
        old_start_event,
        new_start_event,
        ssx3_ee::s10::f_00302048__generated,
        a_wscript_fn_start_event
    );

    #[test]
    fn wscript_fn_start_event_boundary() {
        fakes::boundary_mapped(
            old_start_event,
            new_start_event,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_2048);
                let init = seed % 2;
                let count = [0u64, u64::MAX, 1, 2, 3][((seed / 2) % 5) as usize];
                let being = [0xffff_ffffu32, 0, 1, 2, 3][((seed / 10) % 5) as usize];
                let human = (seed / 7) % 2;
                let mode_val =
                    [0u32, 1, 2, 7, 8, 0xffff_ffff, 0x7fff_ffff, 3][((seed / 23) % 8) as usize];
                let cmd_val = [0u32, 0, 1, 2, 0xffff_ffff][((seed / 13) % 5) as usize];
                let mode_table = [0u32, 1, 2, 3, 0, 1, 5, 4];
                for (i, &v) in mode_table.iter().enumerate() {
                    put32(c, SECTION_MODE_TABLE + 4 * i as u32, v);
                }
                fill(c, &mut r, START_EVENT_DEFAULTS, 3);
                put32(c, START_EVENT_DEFAULTS, mode_val);
                put32(c, START_EVENT_DEFAULTS + 4, cmd_val);
                put32(c, GAME_GP + START_EVENT_FLAG_GP, init);
                put32(c, GAME_GP + START_EVENT_TYPES_GP, 0);
                put32(
                    c,
                    GAME_GP + START_EVENT_TYPES_GP + 4,
                    if seed % 3 == 0 { 2 } else { 0 },
                );
                fill(c, &mut r, SE_PARAMS, 0x80 / 4);
                let iters = loop_iters(count).min(4);
                if iters >= 1 {
                    put32(c, SE_PARAMS, 0);
                    put32(c, SE_PARAMS + 4, mode_val);
                    put32(c, SE_PARAMS + 0xc, if seed % 5 == 0 { 1 } else { 0 });
                }
                if iters >= 2 {
                    let at = SE_PARAMS + 0x10;
                    put32(c, at, 1);
                    let expected = c.bus.read32(GAME_GP + START_EVENT_TYPES_GP + 4);
                    let kind = match (seed / 7) % 3 {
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
                    put32(c, at + 4, cmd_val);
                    put32(c, at + 0xc, kind);
                }
                for j in 2..iters {
                    let at = SE_PARAMS + 0x10 * j;
                    put32(c, at, 0);
                    put32(c, at + 4, mode_val);
                    put32(c, at + 0xc, 0);
                }
                put32(c, GAME_GP + GP_MANAGER, SE_MANAGER);
                put32(c, SE_MANAGER, being);
                put32(c, SE_MANAGER + MANAGER_INSTANCE, CI_INST);
                put32(c, GAME_GP.wrapping_sub(GP_APP_SUB), SE_APP);
                put32(c, SE_APP + APP_GAME, SE_GAME);
                put32(c, SE_GAME + GAME_AI, SE_AI);
                put32(c, SE_GAME + GAME_SECTION_MAN, SE_SECTION);
                for slot in 0..4u32 {
                    put32(c, SE_AI + AI_RIDERS + 4 * slot, SE_RIDER);
                }
                put32(c, SE_RIDER + RIDER_BEING, SE_VBLOCK);
                put32(c, SE_RIDER + RIDER_IS_HUMAN, human);
                for i in 0..0x40u32 {
                    put32(c, SE_VBLOCK + 4 * i, 0);
                }
                put16(c, SE_VBLOCK + BEING_VT_IS_COMPUTER, (-0x6c0i16) as u16);
                put32(c, SE_VBLOCK + BEING_VT_IS_COMPUTER + 4, 0x0014_0bc8);
                fill(c, &mut r, SE_OUT, 0x20 / 4);
                seed_nil(c, &mut r);
                if fakes::mix(seed as u64 ^ 0x5c41) & 1 == 1 {
                    adopt_stale::<WScriptMan>(c, SE_MANAGER);
                }
                let out_full = high_bits(&mut r, seed) | SE_OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = params_high(seed) | SE_PARAMS as u64;
            },
            memcpy_map,
            &[],
        );
    }
}

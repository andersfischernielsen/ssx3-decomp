//! `worldlightman_10` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-10`): the attached-emitter colour static initialiser and
//! its global constructor, the rider attack-FX constructor/destructor/reset and the world light
//! manager constructor from `src/visualfx/worldlightman.cpp`.
//!
//! `AttachedEmitterTypeData_StaticInit2` writes the 56 16-byte `sColor` records at
//! `0x004f_b010..0x004f_b390`; the compiler unrolled the stores and read each float from the
//! `.lit4` pool, so the typed body embeds the exact words and stores them in record order.
//! `AttachedEmitterTypeData_GlobalCtors2` calls it natively for `(1, 0xffff)` and passes its
//! live `v0` through.
//!
//! `RiderBase_CtorAttackFX` and `RiderBase_DtorAttackFX` (`cPunchFX`) reach the rider through the
//! part's `_vb$6cRider` word (`*this`, `vbase`/`set_vbase`); the rider's table words at
//! `+0x6e8`/`+0x6d0`/`+0x6c0` (its vtables) stay guest words, the rider sub-object is at `+0xb0`. When
//! the argument/flags word is zero they copy the two static table images (`0x0048_87d8`,
//! 0x48 bytes, and `0x0048_8820`, 0xb0 bytes) into lent guest memory (`scratch::lend`) of the old
//! frame size, at the old offsets, and patch their entry-8 halfwords with the sign-extended delta; the object fields then point
//! at the frame. Calls into code that is still register-level go by address through
//! [`call_full`] with whole 64-bit lanes, so the call logs match the generated bodies'.
//! `RiderBase_ResetAttackFX` clears `PunchFx::active` (`+0xa0`) through the typed part.
//! `WorldLightMan_ctor` adopts the light manager (`ssx3_game_base::lighting`), marks its 8 overlap
//! nodes and 32 cache entries with -1, stores `pNash`, calls the typed
//! `world_light_man_alloc_overlap_list` directly, then walks the world/painter/query chain at
//! `gp - 0x848` to call `WorldPainterMan_getQuery` and stores its result as the query.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames/saved registers outside the
//! copied tables, event delivery at loop back edges (native code charges no cycles; the 60 Hz
//! boundary fixtures never make an event due), stale argument lanes for callees that ignore
//! them, and the old body's incidental scratch registers (live `v0` of the void/constructor
//! paths that callers consume is returned explicitly). Kernel services: none.

use crate::call::Unwound;
use crate::worldlightman::world_light_man_alloc_overlap_list;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lighting::{
    ENTRIES, NODES, adopt_world_light_man, entry_addr, node_addr, with_light_entry,
    with_overlap_node, with_world_light_man,
};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::race::rider_handler::with_punch_fx;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_base::world::world_painter_man;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `RiderBase` sub-object constructor `0x0011_b698`.
const RIDER_CTOR: u32 = 0x0011_b698;
/// `RiderBase` destructor `0x0011_b978`.
const RIDER_DTOR: u32 = 0x0011_b978;
/// `operator delete(void*)` at `0x0031_7e50`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `RiderBase_ResetAttackFX` at `0x002f_1148`.
const ATTACK_FX_RESET: u32 = 0x002f_1148;
/// `cWorldPainterMan::getQuery` at `0x002c_0a58`.
const WORLD_PAINTER_GET_QUERY: u32 = 0x002c_0a58;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// `AttachedEmitterTypeData_StaticInit2`: the 56 `sColor` records written at
/// `0x004f_b010..0x004f_b390`. Each row is one record's four float bit patterns; the compiler
/// loaded them from the `.lit4` pool in the old body, and zeros were stored as integer words.
const EMITTER_TYPE_DATA: u32 = 0x004f_b010;
const EMITTER_TYPE_RECORDS: [[u32; 4]; 56] = [
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000],
    [0x3effeeb3, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3e04a01b, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf],
    [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0x00000000],
    [0x3e36323c, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c],
    [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000],
    [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0x00000000],
    [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376],
    [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0x00000000],
    [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f4c3255, 0x00000000],
    [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0x00000000],
    [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666],
    [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000],
    [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3ea61cbd, 0x3f800000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f336178, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b],
    [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255],
    [0x3f800000, 0x3f800000, 0x3f4c386d, 0x00000000],
    [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309],
    [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77],
    [0x3f800000, 0x3f800000, 0x3f4cccab, 0x00000000],
    [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0x00000000],
    [0x3f800000, 0x3f6db329, 0x3eae1262, 0x00000000],
    [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd],
    [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978],
    [0x3f800000, 0x00000000, 0x3f800000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
];
/// The `v0` the old static-init body leaves when it skips the stores (the `0xffff` mask word).
const STATIC_INIT2_SKIP_V0: u32 = 0xffff;
/// The `v0` the old static-init body leaves after writing the records (the last address it
/// computes in `v0`, `0x4fb2d0`).
const STATIC_INIT2_DONE_V0: u32 = 0x004f_b2d0;

/// `RiderBase` attack-FX layout.
const ATTACK_FX_SUB_OFF: u32 = 0xb0;
const ATTACK_FX_FIELD_TABLE_1: u32 = 0x6e8;
const ATTACK_FX_FIELD_TABLE_OTHER: u32 = 0x6d0;
const ATTACK_FX_FIELD_TABLE_2: u32 = 0x6c0;
/// The two table images copied to the stack and the shared third table pointer.
const TABLE_1: u32 = 0x0048_87d8;
const TABLE_2: u32 = 0x0048_8820;
const TABLE_OTHER: u32 = 0x0045_9b90;

/// `gp`-relative world/painter chain used by `WorldLightMan_ctor`.
const GP_WORLD: u32 = 0x848;
const GP_PAINTER_ARG: u32 = 0x24a8;
const WORLD_PAINTER: u32 = 0x84;
#[cfg(test)]
const PAINTER_QUERY_ROOT: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The old frame size: the two table copies stay at the old offsets inside lent memory of this
/// size, so the rider's table words get the old frame's address.
const ATTACK_FX_FRAME: u32 = 0x130;

/// Copy `chunks` 0x20-byte rows from `src` to `dst` with 64-bit loads/stores, as the old copy
/// loops do.
fn copy_table_chunks(c: &mut Cpu, src: u32, dst: u32, chunks: u32) {
    for k in 0..chunks {
        let s = src.wrapping_add(0x20 * k);
        let d = dst.wrapping_add(0x20 * k);
        for j in 0..4u32 {
            let v = c.bus.read64(s.wrapping_add(8 * j));
            c.bus.write64(d.wrapping_add(8 * j), v);
        }
    }
}

// --- AttachedEmitterTypeData_StaticInit2 (0x2fa640). -------------------------------------------

/// `void AttachedEmitterTypeData_StaticInit2(int init, uint mask)` (0x2fa640): when the whole
/// 64-bit `mask` is `0xffff` and `init` is nonzero, write the 56 `sColor` records at
/// `0x004f_b010..0x004f_b390`; otherwise do nothing. Returns the `v0` the old body leaves
/// (`0xffff` on the skip paths, `0x4fb2d0` after the writes).
pub fn attached_emitter_type_data_static_init2(c: &mut Cpu, init: u64, mask: u64) -> u32 {
    if mask != 0xffff {
        return STATIC_INIT2_SKIP_V0;
    }
    if init == 0 {
        return STATIC_INIT2_SKIP_V0;
    }
    for (i, record) in EMITTER_TYPE_RECORDS.iter().enumerate() {
        let at = EMITTER_TYPE_DATA.wrapping_add(16 * i as u32);
        for (j, &word) in record.iter().enumerate() {
            c.sw(at.wrapping_add(4 * j as u32), word as u64);
        }
    }
    STATIC_INIT2_DONE_V0
}

/// `void AttachedEmitterTypeData_GlobalCtors2()` (0x2fae18):
/// `AttachedEmitterTypeData_StaticInit2(1, 0xffff)`, passing its live `v0` through.
pub fn attached_emitter_type_data_global_ctors2(c: &mut Cpu) -> u32 {
    attached_emitter_type_data_static_init2(c, 1, 0xffff)
}

// --- RiderBase attack FX. ----------------------------------------------------------------------

/// `RiderBase* RiderBase_CtorAttackFX(RiderBase* this, int arg)` (0x2f0e88): when the whole
/// 64-bit `arg` is nonzero, build the sub-object at `this + 0xb0`, store its pointer at `*this`
/// and call `RiderBase` ctor; install the three table words; for a zero `arg` copy the two
/// tables into the old-size stack frame, point the object fields at them and patch their entry-8
/// halfwords with the delta; then call `RiderBase_ResetAttackFX` and return the whole incoming
/// `this`.
pub fn rider_base_ctor_attack_fx(c: &mut Cpu, this_full: u64, arg_full: u64) -> R<u64> {
    let this = this_full as u32;
    // The rider's table words keep the copies' address for the whole body.
    lend(c, ATTACK_FX_FRAME, |c, frame| -> R<u64> {
        if arg_full != 0 {
            let sub = this.wrapping_add(ATTACK_FX_SUB_OFF);
            set_vbase(c, this, sub);
            let _ = call_full(c, RIDER_CTOR, [sx(sub), 0, 0, 0, 0, 0, 0, 0])?;
        }
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(ATTACK_FX_FIELD_TABLE_1), TABLE_1 as u64);
        let rider = vbase(c, this);
        c.sw(
            rider.wrapping_add(ATTACK_FX_FIELD_TABLE_OTHER),
            TABLE_OTHER as u64,
        );
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(ATTACK_FX_FIELD_TABLE_2), TABLE_2 as u64);
        if arg_full == 0 {
            copy_table_chunks(c, TABLE_1, frame, 2);
            let rider = vbase(c, this);
            let tail = c.bus.read64(TABLE_1.wrapping_add(0x40));
            c.bus.write64(frame.wrapping_add(0x40), tail);
            c.sw(rider.wrapping_add(ATTACK_FX_FIELD_TABLE_1), frame as u64);
            let rider2 = vbase(c, this);
            let delta = this.wrapping_sub(rider2.wrapping_sub(ATTACK_FX_SUB_OFF));
            let patched = (c.lhu(TABLE_1.wrapping_add(8)) as u32).wrapping_add(delta) as u16;
            c.sh(frame.wrapping_add(8), patched as u64);
            copy_table_chunks(c, TABLE_2, frame.wrapping_add(0x50), 5);
            let rider3 = vbase(c, this);
            let tail0 = c.bus.read64(TABLE_2.wrapping_add(0xa0));
            let tail1 = c.bus.read64(TABLE_2.wrapping_add(0xa8));
            c.bus.write64(frame.wrapping_add(0xf0), tail0);
            c.bus.write64(frame.wrapping_add(0xf8), tail1);
            let patched2 = (c.lhu(TABLE_2.wrapping_add(8)) as u32).wrapping_add(delta) as u16;
            c.sw(
                rider3.wrapping_add(ATTACK_FX_FIELD_TABLE_2),
                frame.wrapping_add(0x50) as u64,
            );
            c.sh(frame.wrapping_add(0x58), patched2 as u64);
        }
        let _ = call_full(c, ATTACK_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(this_full)
    })
}

/// `void RiderBase_DtorAttackFX(RiderBase* this, int flags)` (0x2f0fe8): install the three
/// object table words; for a whole-64-bit-zero `flags` copy the tables into the old-size stack
/// frame and patch their entry-8 halfwords; if bit 1 of `flags` is set destroy the base rider
/// at `*this`; if bit 0 is set delete `this`; returns the delete callee's `v0` or zero.
pub fn rider_base_dtor_attack_fx(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    // The rider's table words keep the copies' address for the whole body.
    lend(c, ATTACK_FX_FRAME, |c, frame| -> R<u64> {
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(ATTACK_FX_FIELD_TABLE_1), TABLE_1 as u64);
        let rider = vbase(c, this);
        c.sw(
            rider.wrapping_add(ATTACK_FX_FIELD_TABLE_OTHER),
            TABLE_OTHER as u64,
        );
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(ATTACK_FX_FIELD_TABLE_2), TABLE_2 as u64);
        if flags_full == 0 {
            copy_table_chunks(c, TABLE_1, frame, 2);
            let rider = vbase(c, this);
            let tail = c.bus.read64(TABLE_1.wrapping_add(0x40));
            c.bus.write64(frame.wrapping_add(0x40), tail);
            c.sw(rider.wrapping_add(ATTACK_FX_FIELD_TABLE_1), frame as u64);
            let rider2 = vbase(c, this);
            let delta = this.wrapping_sub(rider2.wrapping_sub(ATTACK_FX_SUB_OFF));
            let patched = (c.lhu(TABLE_1.wrapping_add(8)) as u32).wrapping_add(delta) as u16;
            c.sh(frame.wrapping_add(8), patched as u64);
            copy_table_chunks(c, TABLE_2, frame.wrapping_add(0x50), 5);
            let rider3 = vbase(c, this);
            let tail0 = c.bus.read64(TABLE_2.wrapping_add(0xa0));
            let tail1 = c.bus.read64(TABLE_2.wrapping_add(0xa8));
            c.bus.write64(frame.wrapping_add(0xf0), tail0);
            c.bus.write64(frame.wrapping_add(0xf8), tail1);
            let patched2 = (c.lhu(TABLE_2.wrapping_add(8)) as u32).wrapping_add(delta) as u16;
            c.sw(
                rider3.wrapping_add(ATTACK_FX_FIELD_TABLE_2),
                frame.wrapping_add(0x50) as u64,
            );
            c.sh(frame.wrapping_add(0x58), patched2 as u64);
        }
        if flags_full & 2 != 0 {
            let rider = sx(vbase(c, this));
            let _ = call_full(c, RIDER_DTOR, [rider, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if flags_full & 1 == 0 {
            return Ok(0);
        }
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])
    })
}

/// `void RiderBase_ResetAttackFX(RiderBase* self)` (0x002f_1148): clear the attack-FX state
/// word at `self + 0xa0`.
pub fn rider_base_reset_attack_fx(c: &mut Cpu, this: u32) {
    with_punch_fx(c, this, |p| p.active = 0);
}

// --- WorldLightMan_ctor (0x2f5180). ------------------------------------------------------------

/// `cWorldLightMan* cWorldLightMan(cWorldLightMan* this, cBXNash* pNash)` (0x2f5180): adopt the
/// manager, mark the eight overlap nodes and 32 cache entries with -1, store `pNash`, build the
/// overlap lists, then resolve the painter query object through `gp - 0x848` and store the query
/// result as the manager's query. Returns the whole incoming `this`.
pub fn world_light_man_ctor(c: &mut Cpu, this_full: u64, p_nash: u32) -> R<u64> {
    let this = this_full as u32;
    adopt_world_light_man(c, this);
    for k in 0..NODES {
        with_overlap_node(c, node_addr(this, k), |n| n.rid = u32::MAX);
    }
    for k in 0..ENTRIES {
        with_light_entry(c, entry_addr(this, k), |e| e.rid = u32::MAX);
    }
    with_world_light_man(c, this, |m| m.nash = p_nash);
    world_light_man_alloc_overlap_list(c, this)?;
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(GP_WORLD)) as u32;
    let a1 = sx(gp.wrapping_add(GP_PAINTER_ARG));
    let painter = c.lw(world.wrapping_add(WORLD_PAINTER)) as u32;
    let a2 = sx(c.read_object::<GameModule, _>(painter, |g| g.world));
    let a0 = sx(world_painter_man(c, a2 as u32));
    let v0 = call_full(c, WORLD_PAINTER_GET_QUERY, [a0, a1, a2, 0, 0, 0, 0, 0])?;
    with_world_light_man(c, this, |m| m.wp_query = v0 as u32);
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_attached_emitter_type_data_static_init2(c: &mut Cpu) {
    adapt(c, e_attached_emitter_type_data_static_init2)
}

fn e_attached_emitter_type_data_static_init2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(attached_emitter_type_data_static_init2(
        c,
        a.d(0),
        a.d(1),
    )))
}

fn a_attached_emitter_type_data_global_ctors2(c: &mut Cpu) {
    adapt(c, e_attached_emitter_type_data_global_ctors2)
}

fn e_attached_emitter_type_data_global_ctors2(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(attached_emitter_type_data_global_ctors2(c)))
}

fn a_rider_base_ctor_attack_fx(c: &mut Cpu) {
    adapt(c, e_rider_base_ctor_attack_fx)
}

fn e_rider_base_ctor_attack_fx(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(rider_base_ctor_attack_fx(c, a.d(0), a.d(1))?))
}

fn a_rider_base_dtor_attack_fx(c: &mut Cpu) {
    adapt(c, e_rider_base_dtor_attack_fx)
}

fn e_rider_base_dtor_attack_fx(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(rider_base_dtor_attack_fx(c, a.d(0), a.d(1))?))
}

fn a_rider_base_reset_attack_fx(c: &mut Cpu) {
    adapt(c, e_rider_base_reset_attack_fx)
}

fn e_rider_base_reset_attack_fx(c: &mut Cpu, a: &Args) -> Done {
    rider_base_reset_attack_fx(c, a.w(0));
    Ok(Out::VOID)
}

fn a_world_light_man_ctor(c: &mut Cpu) {
    adapt(c, e_world_light_man_ctor)
}

fn e_world_light_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_light_man_ctor(c, a.d(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// WorldLightMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_light_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f5180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_light_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_light_man_ctor(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_a640,
        a_attached_emitter_type_data_static_init2,
        "AttachedEmitterTypeData_StaticInit2",
    ),
    (
        0x002f_ae18,
        a_attached_emitter_type_data_global_ctors2,
        "AttachedEmitterTypeData_GlobalCtors2",
    ),
    (
        0x002f_0e88,
        a_rider_base_ctor_attack_fx,
        "RiderBase_CtorAttackFX",
    ),
    (
        0x002f_0fe8,
        a_rider_base_dtor_attack_fx,
        "RiderBase_DtorAttackFX",
    ),
    (
        0x002f_1148,
        a_rider_base_reset_attack_fx,
        "RiderBase_ResetAttackFX",
    ),
    (0x002f_5180, a_world_light_man_ctor, "WorldLightMan_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::world::World;

    const QUERY_OBJECT: u32 = 0x08;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_10`).
    const GATE: u32 = DATA + 0x3fc0;
    const MAGIC: u32 = 0x5e27_0034;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x3_ff00;

    const ENTRY_INIT2: u32 = 0x002f_a640;
    const ENTRY_CTORS2: u32 = 0x002f_ae18;
    const ENTRY_CTOR_FX: u32 = 0x002f_0e88;
    const ENTRY_DTOR_FX: u32 = 0x002f_0fe8;
    const ENTRY_RESET_FX: u32 = 0x002f_1148;
    const ENTRY_WLM_CTOR: u32 = 0x002f_5180;

    /// Fixture object layouts.
    const FX_THIS: u32 = F + 0x100;
    const FX_VBASE: u32 = F + 0x4000;
    const WLM_THIS: u32 = F + 0x1000;
    const WORLD: u32 = F + 0x8000;
    const PAINTER: u32 = F + 0x8100;
    const QUERY_ROOT: u32 = F + 0x8200;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_0011b698, 0x0011_b698, ssx3_ee::s00::OVERRIDE_0011B698, ssx3_game_base::difftest::fakes::deleted_body;
        fake_0011b978, 0x0011_b978, ssx3_ee::s00::OVERRIDE_0011B978, ssx3_game_base::difftest::fakes::deleted_body;
        fake_00317e50, 0x0031_7e50, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002f1148, 0x002f_1148, ssx3_ee::s09::OVERRIDE_002F1148, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002c0a58, 0x002c_0a58, ssx3_ee::s08::OVERRIDE_002C0A58, ssx3_game_base::difftest::fakes::deleted_body;
    }

    macro_rules! pair_u32 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- AttachedEmitterTypeData_StaticInit2 (0x2fa640). ---------------------------------------
    // Branches reached: mask != 0xffff (low-word values and high-word-only/64-bit mismatches) ->
    // skip; mask == 0xffff with init == 0 -> skip; mask == 0xffff with nonzero init (low-word
    // nonzero, high-word-only nonzero, all-ones) -> write all 56 records. The fixture loads the
    // ELF image for the gp-relative literal pool the old body reads, and fills the destination
    // records randomly so every store is observed.

    pair_u32!(new_static_init2, a_attached_emitter_type_data_static_init2);

    fn static_init2_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_INIT2);
        elf_image(c);
        crate::difftest::colour_pool(c, 0x0049_fc40, |k| EMITTER_TYPE_RECORDS[k / 4][k % 4]);
        c.g[GP][0] = GAME_GP as u64;
        fill(c, &mut r, EMITTER_TYPE_DATA, 56 * 4);
        let (init, mask) = match seed % 8 {
            0 => (0u64, 0xffffu64),
            1 => (0x1_0000_0000u64, 0xffff),
            2 => (1u64, 0xffff),
            3 => (0xffff_ffff_ffff_ffffu64, 0xffff),
            4 => (1u64, 0xfffe),
            5 => (0u64, 0),
            6 => (0xdead_beef_0000_0001u64, 0x1_0000_ffff),
            _ => ((r.next_u32() as u64) | 1, 0xffff),
        };
        c.g[A0][0] = init;
        c.g[A1][0] = mask;
    }

    #[test]
    fn attached_emitter_type_data_static_init2_boundary() {
        fakes::boundary_mapped(
            new_static_init2,
            32,
            &|c, seed| static_init2_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AttachedEmitterTypeData_GlobalCtors2 (0x2fae18). --------------------------------------
    // Single straight path: overwrites incoming a0/a1 with 1/0xffff, calls 0x2fa640 and passes
    // its live v0 through. The mapped boundary drops only the old body's internal 0x2fa640 call
    // record (the typed body calls the typed static-init directly); the image fixtures the
    // literal pool and the destination records start random so the writes are compared.

    fn ctors2_map(_c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        if rec[0] as u32 == ENTRY_INIT2 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    pair_u32!(new_ctors2, a_attached_emitter_type_data_global_ctors2);

    fn ctors2_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_CTORS2);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        fill(c, &mut r, EMITTER_TYPE_DATA, 56 * 4);
        c.g[A0][0] = r.next_u32() as u64;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = (r.next_u32() as u64) << 32;
        c.g[A3][0] = r.next_u32() as u64;
    }

    #[test]
    fn attached_emitter_type_data_global_ctors2_boundary() {
        fakes::boundary_mapped(
            new_ctors2,
            12,
            &|c, seed| ctors2_fixture(c, seed),
            ctors2_map,
            &[],
        );
    }

    // --- RiderBase_CtorAttackFX (0x2f0e88). ----------------------------------------------------
    // Branches reached: whole 64-bit arg zero -> table copy path (both chunks, extra 8/16-byte
    // tails, entry-8 delta patches with varied/negative deltas, frame-pointed object fields);
    // arg nonzero (1, random, high-word-only, all ones) -> sub-object store at *this, Rider ctor
    // call with the sign-extended this+0xb0 pointer, no copy; table word writes; ResetAttackFX
    // call with the whole incoming this; whole-64-bit pointer upper words preserved.

    pair_u64!(new_ctor_fx, a_rider_base_ctor_attack_fx);

    fn ctor_fx_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_CTOR_FX);
        fill(c, &mut r, TABLE_1, 0x48 / 4);
        fill(c, &mut r, TABLE_2, 0xb0 / 4);
        fill(c, &mut r, FX_VBASE, 0x1000 / 4);
        let this = FX_THIS + 0x40 * (seed % 4) as u32;
        fill(c, &mut r, this, 0x800 / 4);
        let vbase = FX_VBASE + 0x100 * ((seed / 4) % 4) as u32;
        c.bus.write32(this, vbase);
        let arg = match seed % 8 {
            0 => 0u64,
            1 => 1u64,
            2 => 0xdead_beef_0000_0000u64,
            3 => 1u64 << 32,
            4 => 0xffff_ffff_ffff_ffffu64,
            _ => (r.next_u32() as u64) | 1,
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = arg;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
        if (seed / 16) % 2 == 1 {
            adopt_stale::<VbPtr>(c, this);
        }
    }

    #[test]
    fn rider_base_ctor_attack_fx_boundary() {
        fakes::boundary_mapped(
            new_ctor_fx,
            32,
            &|c, seed| ctor_fx_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_DtorAttackFX (0x2f0fe8). ----------------------------------------------------
    // Branches reached: whole 64-bit flags zero -> table copy path with patches; flags nonzero
    // (bit 1 only, bit 0 only, both, high-word-only, random) -> table stores only; bit 1 calls
    // Rider dtor with the sign-extended *this pointer and a1 = 0; bit 0 deletes the whole
    // incoming this; live v0 (delete callee's result, or zero) returned.

    pair_u64!(new_dtor_fx, a_rider_base_dtor_attack_fx);

    fn dtor_fx_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_DTOR_FX);
        fill(c, &mut r, TABLE_1, 0x48 / 4);
        fill(c, &mut r, TABLE_2, 0xb0 / 4);
        fill(c, &mut r, FX_VBASE, 0x1000 / 4);
        let this = FX_THIS + 0x40 * (seed % 4) as u32;
        fill(c, &mut r, this, 0x100 / 4);
        let vbase = FX_VBASE + 0x100 * ((seed / 4) % 4) as u32;
        c.bus.write32(this, vbase);
        let flags = match seed % 8 {
            0 => 0u64,
            1 => 1u64,
            2 => 2u64,
            3 => 3u64,
            4 => 0x1_0000_0000u64,
            5 => 0xdead_beef_0000_0002u64,
            6 => 0xdead_beef_0000_0001u64,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() as u64),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = flags;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
        if (seed / 16) % 2 == 1 {
            adopt_stale::<VbPtr>(c, this);
        }
    }

    #[test]
    fn rider_base_dtor_attack_fx_boundary() {
        fakes::boundary_mapped(
            new_dtor_fx,
            32,
            &|c, seed| dtor_fx_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_ResetAttackFX (0x002f1148). -------------------------------------------------
    // Leaf: no branches; clears the aligned word at this+0xa0 to zero, ignores upper pointer
    // words and a1..a3, leaves v0 untouched.

    #[test]
    fn rider_base_reset_attack_fx_boundary() {
        fakes::boundary_mapped(
            a_rider_base_reset_attack_fx,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESET_FX);
                let this = FX_THIS + 4 * (seed % 16) as u32;
                fill(c, &mut r, this, 0x120 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldLightMan_ctor (0x2f5180). --------------------------------------------------------
    // Straight-line fixed loops (8 and 32 records): marks the region and cache records -1, stores
    // the low word of pNash, builds the overlap lists, resolves world -> painter -> query-root ->
    // query object through gp-0x848 and stores the query result; returns the whole incoming this.
    // The old body calls AllocOverlapList through its slot and the typed side calls it directly,
    // so both run the real port (no fake, nothing logged); the query call is a gated fake. The
    // fixture varies pNash (zero, pointer, high-word-only, random), this upper words, and the
    // query object word.

    pair_u64!(new_wlm_ctor, a_world_light_man_ctor);

    fn wlm_ctor_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_WLM_CTOR);
        c.g[GP][0] = GAME_GP as u64;
        fill(c, &mut r, WLM_THIS, 0x3200 / 4);
        fill(c, &mut r, WORLD, 0x40 / 4);
        fill(c, &mut r, PAINTER, 0x40 / 4);
        fill(c, &mut r, QUERY_ROOT, 0x40 / 4);
        c.bus.write32(GAME_GP - GP_WORLD, WORLD);
        c.bus.write32(WORLD + WORLD_PAINTER, PAINTER);
        c.bus.write32(PAINTER + PAINTER_QUERY_ROOT, QUERY_ROOT);
        let query_obj = match seed % 4 {
            0 => 0u32,
            1 => F + 0x8400,
            2 => 0x8000_0000u32 | (r.next_u32() & 0xffff),
            _ => r.next_u32(),
        };
        c.bus.write32(QUERY_ROOT + QUERY_OBJECT, query_obj);
        hold_live::<World>(c, QUERY_ROOT);
        let p_nash = match seed % 4 {
            0 => 0u32,
            1 => F + 0x9000,
            2 => (r.next_u32() & 0xffff) | 0x8000_0000,
            _ => r.next_u32(),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | WLM_THIS as u64;
        c.g[A1][0] = match seed % 8 {
            0 => 0u64,
            1 => 1u64 << 32,
            2 => 0xdead_beef_0000_0000u64 | p_nash as u64,
            _ => p_nash as u64,
        };
    }

    /// The old body calls `AllocOverlapList` by address; the typed ctor calls the port directly.
    fn alloc_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x002f_5298 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn world_light_man_ctor_boundary() {
        fakes::boundary_mapped(
            new_wlm_ctor,
            32,
            &|c, seed| wlm_ctor_fixture(c, seed),
            alloc_map,
            &[],
        );
    }
}

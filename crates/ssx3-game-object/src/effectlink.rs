//! `effectlink` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-effectlink-1`): the modifier linked-list helpers, the particle / dynamic
//! particle / halo modifier constructors, destructors, updates, renders and replay-frame
//! serialisers.
//!
//! The modifier links (`cEffectLink`: `next` `+0x00`, `prev` `+0x04`) are the typed
//! [`ModLink`](ssx3_game_base::obj_node::ModLink) keyed at the modifier (and at a modifier
//! block's list heads), adopted by `ParticleModifier_BaseCtor`; the list functions read and write
//! them through its helpers. The link vtable (`+0x08`) and the owner pointer (`+0x0c`) stay in
//! guest RAM. Only the base constructors write the owner pointer.
//! The dynamic modifier's world points (`Pos` `+0x30`, `Vel` `+0x40`) are fields of its typed
//! part: `TransformPoints` writes them typed, and `Update` opens them to `DynamicEmitter_Spawn`,
//! which reads them through its pointers, with a peek.
//! The stream copies the derived fields as bytes. The halo draw takes the texture by pointer.
//!
//! `DynamicParticleModifier_TransformPoints` and `HaloModifier_Render` request the node matrix
//! through `Instance_GetNodeMatrix` (0x34fed8), whose installed typed owner (TYPED in
//! `instancenode`) always writes all `0x40` bytes of the output matrix on every path (matrix
//! copy, mesh matrix + parent chain, or animation matrix). The output is a `with_frame` scratch
//! buffer (at the old frame offset) lent to that one call; in `HaloModifier_Render` the
//! translation row is then copied to a stack quad lent to `HaloModifier_DrawQuad` (accepted
//! Rule 4 bridge). `HaloModifier_Update` keeps the old tick-rate scaling
//! (`ssx3_game_base::tick::rate`).
//!
//! Floats: `HaloModifier_Update`, the done/life comparisons and the VU0 matrix/point products
//! use `FpuF32`/`VuF32` (the same PS2 operation order; `row_combine` is the old
//! `mula`/`madda`/`madda`/`madd` sequence). The matrix copies are whole 128-bit qword copies in
//! the old read-all-then-write order. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers (apart from the two scratch buffers), the event back-edge in the
//! push-back walk (a native loop charges no cycles), the old VU0/FPU/FCC scratch leftovers, and
//! stale argument lanes for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{read_dyn_emitter, read_static_emitter};
use ssx3_game_base::obj_node::{
    adopt_mod_link, mod_link_next, mod_link_prev, set_mod_link_next, set_mod_link_prev,
    with_mod_link,
};

ssx3_ee_rt::guest_struct! {
    /// Rotation and draw parameters after the texture.
    struct HaloModifier: 0x14 {
        0x00 => size: f32,
        0x04 => mode: u32,
        0x08 => node: u32,
        0x0c => step: i32,
        0x10 => spin: f32,
    }
}

const HALO_PARAMS: u32 = 0x20;

ssx3_ee_rt::guest_struct! {
    /// The two words after the emitter. A nonzero shared flag skips update and submission.
    struct ParticleModifier: 0x8 {
        0x0 => definition: u32,
        0x4 => shared: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// The moving emitter's inputs, starting after the effect owner, and its world points. The
    /// emitter itself stays available by address to the particle system.
    pub(crate) struct DynamicParticleModifier: 0x254 {
        0x00 => node: u32,
        0x04 => pub(crate) fade: i32,
        0x08 => done: u32,
        0x10 => local_a: [u32; 4],
        0x20 =>
            /// `Pos` (`+0x30`): `local_a` in world space, read by `DynamicEmitter_Spawn`.
            pos: [u32; 4],
        0x30 =>
            /// `Vel` (`+0x40`): `local_b` in world space, read by `DynamicEmitter_Spawn`.
            vel: [u32; 4],
        0x40 => local_b: [u32; 4],
        0x250 => definition: u32,
    }
    partial: true
}

impl DynamicParticleModifier {
    pub(crate) fn of(modifier: u32) -> u32 {
        modifier.wrapping_add(0x10)
    }
}

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const BASE_CTOR: u32 = 0x0034_5798;
const BASE_DTOR: u32 = 0x0034_5828;
const UNLINK: u32 = 0x0034_5760;
const BASE_SAVE: u32 = 0x0034_5890;
const BASE_CTOR_2: u32 = 0x0034_57c8;
const TRANSFORM_POINTS: u32 = 0x0034_5ef8;
const EMITTER_CTOR: u32 = 0x0037_0018;
const EMITTER_SETUP: u32 = 0x0037_05e0;
const EMITTER_SAVE_AF8: u32 = 0x0037_0af8;
const EMITTER_READ_1318: u32 = 0x0037_1318;
const EMITTER_UPDATE_0788: u32 = 0x0037_0788;
const EMITTER_UPDATE_10D0: u32 = 0x0037_10d0;
const EMITTER_SUBMIT_08C0: u32 = 0x0037_08c0;
const EMITTER_DTOR_0758: u32 = 0x0037_0758;
const EMITTER_DTOR_0C08: u32 = 0x0037_0c08;
const EMITTER_SAVE_0AA8: u32 = 0x0037_0aa8;
const DYNAMIC_EMITTER_CTOR: u32 = 0x0037_0b60;
const DYNAMIC_EMITTER_SETUP: u32 = 0x0037_0dc8;
const DYNAMIC_EMITTER_SAVE: u32 = 0x0037_12b8;
const DYNAMIC_EMITTER_RENDER: u32 = 0x0037_1380;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7d20;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const INSTANCE_GET_NODE_MATRIX: u32 = 0x0034_fed8;
const HALO_DRAW_QUAD: u32 = 0x002d_1d10;

// --- Guest data and offsets. -------------------------------------------------------------------

const PMOD_VTABLE: u32 = 0x0049_12b0;
const PMOD_BASE_VTABLE: u32 = 0x0049_12f8;
const PMOD_DTOR_VTABLE: u32 = 0x0049_1340;
const DPM_VTABLE: u32 = 0x0049_1268;
const DPM_SUB_VTABLE_VALUE: u32 = 0x0049_1370;
const HALO_VTABLE: u32 = 0x0049_1220;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// `gp`-relative counters (positive offsets) and `.lit4` steps (negative offsets).
const MODIFIER_COUNT_GP: u32 = 0xf04;
const PARTICLE_COUNT_GP: u32 = 0xf08;
const DYNAMIC_COUNT_GP: u32 = 0xf0c;
const HALO_COUNT_GP: u32 = 0xf10;
const PMOD_STEP_LIVE_GP: u32 = 0x2b50;
const PMOD_STEP_DEAD_GP: u32 = 0x2b54;
const DPM_STEP_EXPIRED_GP: u32 = 0x2b44;
const DPM_STEP_DYING_GP: u32 = 0x2b40;
const DPM_STEP_LIVE_GP: u32 = 0x2b48;
const DPM_STEP_REPLAY_GP: u32 = 0x2b4c;

/// V-table slot offsets (`{ i16 delta; i16; u32 fn }`).
const VT_SLOT_WRITE: u32 = 0x08;
const VT_SLOT_STREAM_READ: u32 = 0x10;
const VT_SLOT_WRITE_WORD: u32 = 0x28;
const VT_SLOT_ROOT_TRANSFORM: u32 = 0xc0;

/// `ParticleModifier` / `EffectModifier` fields.
const MODIFIER_VTABLE: u32 = 0x08;
const MODIFIER_OWNER: u32 = 0x0c;
/// Owner object v-table offset (WorldObj/ModObj layout).
const OBJ_VTABLE: u32 = 0x0c;
const MODIFIER_MATRIX: u32 = 0x10;
const PMOD_EMITTER: u32 = 0x50;
const PMOD_DEF: u32 = 0x1e0;
const PMOD_SHARED: u32 = 0x1e4;

/// `DynamicParticleModifier` fields: `Pos` and `Vel` (the world points handed to the emitter by
/// address; typed as `DynamicParticleModifier::pos`/`vel`).
const DPM_POS: u32 = 0x30;
const DPM_VEL: u32 = 0x40;
/// The bytes of `Pos` and `Vel` together.
const DPM_POINTS_LEN: u32 = 0x20;
const DPM_EMITTER: u32 = 0x60;
#[cfg(test)]
const DPM_LIVE: u32 = 0x240;
const DPM_SUB_VTABLE: u32 = 0x258;
const DPM_DEF_POINT: u32 = 0x48;

/// `HaloModifier` fields.
const HALO_TEXTURE: u32 = 0x10;

/// The stream write block lengths (`ParticleModifier_Save`, `HaloModifier_Save`, dynamic save).
const BLOCK_SHARED_LEN: u64 = 4;
const BLOCK_TEMPLATE_LEN: u64 = 0xd8;
const BLOCK_TRANSFORM_LEN: u64 = 0x40;
const BLOCK_DPM_SAVE_LEN: u64 = 0x50;
const BLOCK_DPM_STATE_LEN: u64 = 0xd8;
const BLOCK_HALO_SAVE_LEN: u64 = 0x30;
const ALLOC_TEMPLATE_SIZE: u64 = 0xd8;
const ALLOC_DPM_STATE_SIZE: u64 = 0xd8;
const HALO_READ_LEN: u64 = 0x30;
const DPM_READ_LEN: u64 = 0x50;
const DPM_TEMPLATE_READ_LEN: u64 = 0xd8;
const NO_TIME_LEFT_BITS: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdi32(c: &mut Cpu, a: u32) -> i32 {
    rd32(c, a) as i32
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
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

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored by the old instruction;
/// callers pass aligned fixture/stack addresses).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// Copy four quadwords read-all-then-write, as the old `lqc2`/`sqc2` pairs.
fn copy_matrix(c: &mut Cpu, from: u32, to: u32) {
    let rows = [
        rdq(c, from),
        rdq(c, from.wrapping_add(0x10)),
        rdq(c, from.wrapping_add(0x20)),
        rdq(c, from.wrapping_add(0x30)),
    ];
    for (i, row) in rows.into_iter().enumerate() {
        wrq(c, to.wrapping_add(0x10 * i as u32), row);
    }
}

/// The old VU0 `mula` / `madda` / `madda` / `madd` sequence over the four matrix rows.
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// `stream->Write(this, data, size)` through the stream's v-table slot 8.
fn stream_write(c: &mut Cpu, stream_full: u64, data: u64, size: u64) -> R<()> {
    let stream = stream_full as u32;
    let vt = c.lw(stream);
    let slot = VSlot::read(c, vt, VT_SLOT_WRITE);
    call_full(
        c,
        slot.func as u32,
        [slot.this(stream_full), data, size, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModifierList_PushFront. -------------------------------------------------------------------

/// `void ModifierList_PushFront(ModifierList* list, Modifier* m)` (0x345700): push `m` at the
/// head. Returns the old final `v0` (the sign-extended head word reloaded after the first
/// link write: `m` can be the list's own head link).
pub fn modifier_list_push_front(c: &mut Cpu, list_full: u64, m_full: u64) -> u64 {
    let list = list_full as u32;
    let m = m_full as u32;
    let head = mod_link_next(c, list);
    if head != 0 {
        set_mod_link_prev(c, head, m);
    }
    set_mod_link_prev(c, m, list);
    let first = mod_link_next(c, list);
    set_mod_link_next(c, m, first);
    set_mod_link_next(c, list, m);
    sx(first)
}

// --- ModifierList_Unlink. ----------------------------------------------------------------------

/// `void ModifierList_Unlink(Modifier* m)` (0x345760): unlink `m` from its doubly linked list.
/// Returns the old final `v0` when the old body overwrote it; the `next == 0 && prev == 0` path
/// leaves `v0` untouched.
pub fn modifier_list_unlink(c: &mut Cpu, m_full: u64) -> Option<u64> {
    let m = m_full as u32;
    let next = mod_link_next(c, m);
    let mut v0 = None;
    let prev = if next == 0 {
        mod_link_prev(c, m)
    } else {
        let prev = mod_link_prev(c, m);
        set_mod_link_prev(c, next, prev);
        v0 = Some(sx(prev));
        // Read again: `next` can be `m` itself.
        mod_link_prev(c, m)
    };
    if prev != 0 {
        let next = mod_link_next(c, m);
        set_mod_link_next(c, prev, next);
        v0 = Some(sx(next));
    }
    set_mod_link_prev(c, m, 0);
    set_mod_link_next(c, m, 0);
    v0
}

// --- ParticleModifier_BaseCtor. ----------------------------------------------------------------

/// `ParticleModifier* ParticleModifier_BaseCtor(ParticleModifier* m, void* o, ...)` (0x345798):
/// initialise the base fields, adopt the effect link (`ModLink`, cleared) and bump the instance
/// counter. Returns the whole incoming `m`.
pub fn particle_modifier_base_ctor(c: &mut Cpu, this_full: u64, owner_full: u64) -> u64 {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(MODIFIER_COUNT_GP));
    c.sw(this.wrapping_add(MODIFIER_OWNER), owner_full);
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(PMOD_BASE_VTABLE));
    // The effect link is typed from here on (the vtable and owner words stay guest).
    adopt_mod_link(c, this);
    with_mod_link(c, this, |l| {
        l.next = 0;
        l.prev = 0;
    });
    c.sw(
        gp.wrapping_add(MODIFIER_COUNT_GP),
        sx(count.wrapping_add(1)),
    );
    this_full
}

// --- ParticleModifier_BaseDtor. ----------------------------------------------------------------

/// `void ParticleModifier_BaseDtor(ParticleModifier* self, int flags)` (0x345828): retag the
/// v-table twice (this class, then its base), decrement the instance counter, unlink the object
/// from the modifier list and, for `flags & 1`, delete it.
pub fn particle_modifier_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(MODIFIER_COUNT_GP));
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(PMOD_BASE_VTABLE));
    c.sw(
        gp.wrapping_add(MODIFIER_COUNT_GP),
        sx(count.wrapping_sub(1)),
    );
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(PMOD_DTOR_VTABLE));
    call_full(c, UNLINK, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    if (flags_full & 1) != 0 {
        call_full(
            c,
            OPERATOR_DELETE,
            [this_full, flags_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- ParticleModifier_ctor_2. ------------------------------------------------------------------

/// `ParticleModifier* ParticleModifier_ctor_2(ParticleModifier* self, Stream* stream)`
/// (0x3459a8): base constructor, this class's v-table, the emitter at `+0x50`; read the shared
/// flag through stream slot 2 (`vt+0x10`), and either allocate/read the 0xd8-byte template, copy
/// the 0x40-byte transform and set up/read the emitter, or copy the identity matrix and clear
/// the template. Bumps `gp + 0xf08`; returns the whole incoming `self`.
pub fn particle_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let params = this.wrapping_add(PMOD_DEF);
    c.release_object(params);
    let stream = stream_full as u32;
    call_full(c, BASE_CTOR_2, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(PMOD_VTABLE));
    call_full(
        c,
        EMITTER_CTOR,
        [sx(this.wrapping_add(PMOD_EMITTER)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    let vt = c.lw(stream);
    let delta = c.lh((vt as u32).wrapping_add(VT_SLOT_STREAM_READ));
    let target = c.lw((vt as u32).wrapping_add(VT_SLOT_STREAM_READ + 4)) as u32;
    call_full(
        c,
        target,
        [
            sx(stream.wrapping_add(delta as u32)),
            sx(this.wrapping_add(PMOD_SHARED)),
            4,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    if c.read_object(params, |p: &ParticleModifier| p.shared) == 0 {
        let alloc = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [ALLOC_TEMPLATE_SIZE, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.with_view(params, |p: &mut ParticleModifier| {
            p.definition = alloc as u32
        });
        let vt2 = c.lw(stream);
        let delta2 = c.lh((vt2 as u32).wrapping_add(VT_SLOT_STREAM_READ));
        let target2 = c.lw((vt2 as u32).wrapping_add(VT_SLOT_STREAM_READ + 4)) as u32;
        call_full(
            c,
            target2,
            [
                sx(stream.wrapping_add(delta2 as u32)),
                alloc,
                ALLOC_TEMPLATE_SIZE,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let vt3 = c.lw(stream);
        let delta3 = c.lh((vt3 as u32).wrapping_add(VT_SLOT_STREAM_READ));
        let target3 = c.lw((vt3 as u32).wrapping_add(VT_SLOT_STREAM_READ + 4)) as u32;
        call_full(
            c,
            target3,
            [
                sx(stream.wrapping_add(delta3 as u32)),
                sx(this.wrapping_add(MODIFIER_MATRIX)),
                BLOCK_TRANSFORM_LEN,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let template = sx(c.read_object(params, |p: &ParticleModifier| p.definition));
        call_full(
            c,
            EMITTER_SETUP,
            [
                sx(this.wrapping_add(PMOD_EMITTER)),
                sx(this.wrapping_add(MODIFIER_MATRIX)),
                template,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        call_full(
            c,
            EMITTER_SAVE_AF8,
            [
                sx(this.wrapping_add(PMOD_EMITTER)),
                stream_full,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    } else {
        copy_matrix(c, IDENTITY_MATRIX, this.wrapping_add(MODIFIER_MATRIX));
        c.with_view(params, |p: &mut ParticleModifier| p.definition = 0);
    }

    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(PARTICLE_COUNT_GP));
    c.sw(
        gp.wrapping_add(PARTICLE_COUNT_GP),
        sx(count.wrapping_add(1)),
    );
    Ok(this_full)
}

// --- ParticleModifier_dtor. --------------------------------------------------------------------

/// `void ParticleModifier_BaseSave` etc.: `ParticleModifier_dtor(this, flags)` (0x345ad0) frees
/// the template, drops the emitter, runs the base destructor. The old body passes `flags` in
/// `a1` to the base destructor; the `operator delete` path only passes the template pointer.
pub fn particle_modifier_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = this.wrapping_add(PMOD_DEF);
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(PMOD_VTABLE));
    let template = sx(c.read_object(params, |p: &ParticleModifier| p.definition));
    if template != 0 {
        call_full(c, OPERATOR_DELETE, [template, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(PARTICLE_COUNT_GP));
    c.sw(
        gp.wrapping_add(PARTICLE_COUNT_GP),
        sx(count.wrapping_sub(1)),
    );
    call_full(
        c,
        EMITTER_DTOR_0758,
        [sx(this.wrapping_add(PMOD_EMITTER)), 2, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, BASE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- ParticleModifier_Update. ------------------------------------------------------------------

/// The static emitter's `duration` bits (`m + 0x50`).
fn pm_life(c: &mut Cpu, this: u32) -> u32 {
    read_static_emitter(c, this.wrapping_add(PMOD_EMITTER), |e| e.duration.to_bits())
}

/// `void ParticleModifier_Update(ParticleModifier* m)` (0x345b40): unless done (`+0x1e4`),
/// tick the emitter (`m + 0x50`) with the live step (`gp - 0x2b50`); on the non-negative life
/// path re-check the life and mark the modifier done once it has run out. A negative life takes
/// the single-tick path (`gp - 0x2b54`).
pub fn particle_modifier_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = this.wrapping_add(PMOD_DEF);
    if c.object::<ParticleModifier>(params).shared != 0 {
        return Ok(());
    }
    let life = FpuF32(pm_life(c, this));
    let gp = c.g[GP][0] as u32;
    if !life.lt(FpuF32::ZERO) {
        c.f[12] = rd32(c, gp.wrapping_sub(PMOD_STEP_LIVE_GP));
        call_full(
            c,
            EMITTER_UPDATE_0788,
            [sx(this.wrapping_add(PMOD_EMITTER)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let life = FpuF32(pm_life(c, this));
        if life.le(FpuF32::ZERO) {
            c.with_view(params, |p: &mut ParticleModifier| p.shared = 1);
        }
    } else {
        c.f[12] = rd32(c, gp.wrapping_sub(PMOD_STEP_DEAD_GP));
        call_full(
            c,
            EMITTER_UPDATE_0788,
            [sx(this.wrapping_add(PMOD_EMITTER)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- ParticleModifier_Render. ------------------------------------------------------------------

/// `void ParticleModifier_Render(ParticleModifier* m)` (0x345bc8): render the modifier's
/// effect (`m + 0x50`) only while its shared/done word (`+0x1e4`) is still unset.
pub fn particle_modifier_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = this.wrapping_add(PMOD_DEF);
    if c.read_object(params, |p: &ParticleModifier| p.shared) == 0 {
        call_full(
            c,
            EMITTER_SUBMIT_08C0,
            [sx(this.wrapping_add(PMOD_EMITTER)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- DynamicParticleModifier_dtor. -------------------------------------------------------------

/// `void DynamicParticleModifier_dtor(DynamicParticleModifier* self, int flags)` (0x345e88):
/// free the particle data (`+0x260`), drop the embedded dynamic emitter (`+0x60`) and run the
/// base destructor; bumps the dynamic count down at `gp + 0xf0c`.
pub fn dynamic_particle_modifier_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(DPM_VTABLE));
    let state = sx(c.read_object(params, |p: &DynamicParticleModifier| p.definition));
    if state != 0 {
        call_full(c, OPERATOR_DELETE, [state, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(DYNAMIC_COUNT_GP));
    c.sw(gp.wrapping_add(DYNAMIC_COUNT_GP), sx(count.wrapping_sub(1)));
    call_full(
        c,
        EMITTER_DTOR_0C08,
        [sx(this.wrapping_add(DPM_EMITTER)), 2, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, BASE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- HaloModifier_ctor_2. ----------------------------------------------------------------------

/// `HaloModifier* HaloModifier_ctor_2(HaloModifier* self, Stream* stream)` (0x3461c0): base
/// particle-modifier constructor on the stream, this class's v-table, then let the stream's
/// slot 2 (`vt+0x10`) initialise `self + 0x10` with `0x30` bytes. Bumps `gp + 0xf10` and returns
/// the whole incoming `self`.
pub fn halo_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.release_object(this.wrapping_add(HALO_PARAMS));
    let stream = stream_full as u32;
    call_full(c, BASE_CTOR_2, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(HALO_VTABLE));
    let vt = c.lw(stream);
    let delta = c.lh((vt as u32).wrapping_add(VT_SLOT_STREAM_READ));
    let target = c.lw((vt as u32).wrapping_add(VT_SLOT_STREAM_READ + 4)) as u32;
    call_full(
        c,
        target,
        [
            sx(stream.wrapping_add(delta as u32)),
            sx(this.wrapping_add(MODIFIER_MATRIX)),
            HALO_READ_LEN,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(HALO_COUNT_GP));
    c.sw(gp.wrapping_add(HALO_COUNT_GP), sx(count.wrapping_add(1)));
    Ok(this_full)
}

// --- HaloModifier_dtor. ------------------------------------------------------------------------

/// `void HaloModifier_dtor(HaloModifier* self, int flags)` (0x346228): republish the halo
/// v-table, drop the halo live count (`gp + 0xf10`) and run the base destructor with the whole
/// incoming lanes.
pub fn halo_modifier_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(HALO_COUNT_GP));
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(HALO_VTABLE));
    c.sw(gp.wrapping_add(HALO_COUNT_GP), sx(count.wrapping_sub(1)));
    call_full(c, BASE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- HaloModifier_Update. ----------------------------------------------------------------------

/// `void HaloModifier_Update(HaloModifier* h)` (0x00346258): rotate by the per-frame step (an
/// int at `+0x2c`, scaled to the tick rate like the old hand-written body) and wrap the angle
/// at `+0x30` at +-360.
pub fn halo_modifier_update(c: &mut Cpu, h_full: u64) {
    let h = h_full as u32;
    let hz = ssx3_game_base::tick::rate(c);
    let params = h.wrapping_add(HALO_PARAMS);
    let halo = c.object::<HaloModifier>(params);
    let mut step = FpuF32::from_i32(halo.step);
    if hz != 60 {
        step = step * FpuF32::from_f32(60.0 / hz as f32);
    }
    let moved = FpuF32(halo.spin.to_bits()) + step;
    halo.spin = if FpuF32::from_f32(360.0).le(moved) || moved.le(FpuF32::from_f32(-360.0)) {
        0.0
    } else {
        f32::from_bits(moved.0)
    };
}

// --- DynamicParticleModifier_Update. -----------------------------------------------------------

/// `ParticleSystem_Update(system, a, b, emit, dt)` (0x3710d0, other shard), with the old
/// `f12 = *(gp - step)`.
fn particle_update(c: &mut Cpu, s: u32, emit: u64, step: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    c.f[12] = rd32(c, gp.wrapping_sub(step));
    // `DynamicEmitter_Spawn` reads `Pos`/`Vel` through its pointers: open them to it.
    c.peek_span(s.wrapping_add(DPM_POS), DPM_POINTS_LEN, |c| {
        call_full(
            c,
            EMITTER_UPDATE_10D0,
            [
                sx(s.wrapping_add(DPM_EMITTER)),
                sx(s.wrapping_add(DPM_POS)),
                sx(s.wrapping_add(DPM_VEL)),
                emit,
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    Ok(())
}

/// The dynamic emitter's `duration` bits (`m + 0x60`).
fn dpm_life(c: &mut Cpu, this: u32) -> u32 {
    read_dyn_emitter(c, this.wrapping_add(DPM_EMITTER), |e| e.duration.to_bits())
}

/// `void DynamicParticleModifier::Update()` (0x345f90): unless finished (`+0x18`), move the
/// emitter points with the instance (`TransformPoints`), then update the particle system: a
/// continuous emitter (`emit_count > 0`) updates while particles live and finishes when none are
/// left; a one-shot one updates with emission on and finishes once its life (`+0x60`) runs out.
pub fn dynamic_particle_modifier_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    if c.object::<DynamicParticleModifier>(params).done != 0 {
        return Ok(());
    }
    call_full(c, TRANSFORM_POINTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if c.read_object(params, |p: &DynamicParticleModifier| p.fade) > 0 {
        let live = read_dyn_emitter(c, this.wrapping_add(DPM_EMITTER), |e| e.enabled_count);
        if live <= 0 {
            c.with_view(params, |p: &mut DynamicParticleModifier| p.done = 1);
        } else {
            particle_update(c, this, 0, DPM_STEP_LIVE_GP)?;
        }
    } else {
        let life = FpuF32(dpm_life(c, this));
        if life.lt(FpuF32::ZERO) {
            particle_update(c, this, 1, DPM_STEP_EXPIRED_GP)?;
        } else {
            particle_update(c, this, 1, DPM_STEP_DYING_GP)?;
            let life = FpuF32(dpm_life(c, this));
            if life.le(FpuF32::ZERO) {
                c.with_view(params, |p: &mut DynamicParticleModifier| p.done = 1);
            }
        }
    }
    Ok(())
}

// --- DynamicParticleModifier_TransformPoints. -------------------------------------------------

/// `void DynamicParticleModifier_TransformPoints(DynamicParticleModifier* m)` (0x345ef8):
/// fetch the world matrix of the modifier's node on its instance into the old frame's stack
/// matrix, and transform the two node-space points (`+0x20`, `+0x50`) into world space (`Pos`
/// `+0x30`, `Vel` `+0x40`, typed) with the VU0 `mula`/`madda`/`madda`/`madd` sequence.
pub fn dynamic_particle_modifier_transform_points(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    with_frame(c, 0x80, |c, frame| {
        let inst = c.lw(this.wrapping_add(MODIFIER_OWNER));
        let node = sx(c.read_object(params, |p: &DynamicParticleModifier| p.node));
        call_full(
            c,
            INSTANCE_GET_NODE_MATRIX,
            [inst, node, sx(frame), 0, 0, 0, 0, 0],
        )?;
        let rows = [
            rdq(c, frame),
            rdq(c, frame.wrapping_add(0x10)),
            rdq(c, frame.wrapping_add(0x20)),
            rdq(c, frame.wrapping_add(0x30)),
        ];
        let (a, b) = c.read_object(params, |p: &DynamicParticleModifier| {
            (p.local_a.map(VuF32), p.local_b.map(VuF32))
        });
        let pos = row_combine(rows, a).map(|v| v.0);
        let vel = row_combine(rows, b).map(|v| v.0);
        c.with_view(params, |p: &mut DynamicParticleModifier| {
            p.pos = pos;
            p.vel = vel;
        });
        Ok(())
    })
}

// --- DynamicParticleModifier_Render. -----------------------------------------------------------

/// `void DynamicParticleModifier_Render(DynamicParticleModifier* self)` (0x346070): unless
/// hidden (`+0x18`), render the embedded emitter (`DynamicEmitter_Render(&self->emitter, 7)`).
pub fn dynamic_particle_modifier_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    if c.read_object(params, |p: &DynamicParticleModifier| p.done) == 0 {
        call_full(
            c,
            DYNAMIC_EMITTER_RENDER,
            [sx(this.wrapping_add(DPM_EMITTER)), 7, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- HaloModifier_Render. ----------------------------------------------------------------------

/// `void HaloModifier_Render(HaloModifier* self)` (0x3462a0): draw the halo quad at the
/// translation of its instance node's matrix (the old frame's stack matrix and row copy).
pub fn halo_modifier_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let halo = this_full as u32;
    with_frame(c, 0x80, |c, frame| {
        let params = halo.wrapping_add(HALO_PARAMS);
        let inst = c.lw(halo.wrapping_add(MODIFIER_OWNER));
        let node = sx(c.read_object(params, |h: &HaloModifier| h.node));
        call_full(
            c,
            INSTANCE_GET_NODE_MATRIX,
            [inst, node, sx(frame), 0, 0, 0, 0, 0],
        )?;
        let row3 = rdq(c, frame.wrapping_add(0x30));
        wrq(c, frame.wrapping_add(0x40), row3);
        let (size, spin, mode) =
            c.read_object(params, |h: &HaloModifier| (h.size, h.spin, sx(h.mode)));
        c.f[12] = size.to_bits();
        c.f[13] = spin.to_bits();
        call_full(
            c,
            HALO_DRAW_QUAD,
            [
                sx(frame.wrapping_add(0x40)),
                sx(halo.wrapping_add(HALO_TEXTURE)),
                mode,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })
}

// --- ParticleModifier_Save. --------------------------------------------------------------------

/// `void ParticleModifier_Save(ParticleModifier* self, Stream* stream)` (0x345bf0): save the
/// base part, then the shared flag (4 bytes); a modifier with its own template also writes the
/// template (0xd8 bytes), its 0x40-byte transform and its emitter.
pub fn particle_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = this.wrapping_add(PMOD_DEF);
    c.release_object(params);
    call_full(c, BASE_SAVE, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    stream_write(
        c,
        stream_full,
        sx(this.wrapping_add(PMOD_SHARED)),
        BLOCK_SHARED_LEN,
    )?;
    let (shared, definition) =
        c.read_object(params, |p: &ParticleModifier| (p.shared, sx(p.definition)));
    if shared == 0 {
        stream_write(c, stream_full, definition, BLOCK_TEMPLATE_LEN)?;
        stream_write(
            c,
            stream_full,
            sx(this.wrapping_add(MODIFIER_MATRIX)),
            BLOCK_TRANSFORM_LEN,
        )?;
        call_full(
            c,
            EMITTER_SAVE_0AA8,
            [
                sx(this.wrapping_add(PMOD_EMITTER)),
                stream_full,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    Ok(())
}

// --- ParticleModifier_BaseSave. ----------------------------------------------------------------

/// `void ParticleModifier_BaseSave(ParticleModifier* self, Stream* s)` (0x345890): write the
/// modifier's type word (`+0xc`) through the stream's virtual write (slot 0x28).
pub fn particle_modifier_base_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let vt = c.lw(stream);
    let ty = c.lw(this.wrapping_add(MODIFIER_OWNER));
    let slot = VSlot::read(c, vt, VT_SLOT_WRITE_WORD);
    call_full(
        c,
        slot.func as u32,
        [slot.this(stream_full), ty, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- DynamicParticleModifier_Save. -------------------------------------------------------------

/// `void DynamicParticleModifier_Save(DynamicParticleModifier* self, Stream* stream)`
/// (0x3460a0): the base save, the 0x50-byte block at `+0x10`; a non-static modifier also writes
/// its 0xd8-byte state (`+0x260`) and saves its embedded emitter.
pub fn dynamic_particle_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    c.release_object(params);
    call_full(c, BASE_SAVE, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    stream_write(c, stream_full, sx(params), BLOCK_DPM_SAVE_LEN)?;
    let (done, state) = c.read_object(params, |p: &DynamicParticleModifier| {
        (p.done, sx(p.definition))
    });
    if done == 0 {
        stream_write(c, stream_full, state, BLOCK_DPM_STATE_LEN)?;
        call_full(
            c,
            DYNAMIC_EMITTER_SAVE,
            [
                sx(this.wrapping_add(DPM_EMITTER)),
                stream_full,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    Ok(())
}

// --- ParticleModifier_ctor. --------------------------------------------------------------------

/// `ParticleModifier* ParticleModifier_ctor(void* mem, EmitterDef* def, ModObj* owner)`
/// (0x3458c0): the base modifier for `owner`, the class v-table, an emitter at `+0x50`; the
/// matrix at `+0x10` is the owner's object's world matrix (its v-table slot 0xc0 returns the
/// matrix) or, without an object, the owner's own matrix (`+0x10`); then the emitter is set up
/// from `def` with that matrix. Counts the instance (`gp + 0xf08`). Returns the whole incoming
/// `mem`.
pub fn particle_modifier_ctor(
    c: &mut Cpu,
    this_full: u64,
    def_full: u64,
    owner_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let params = this.wrapping_add(PMOD_DEF);
    call_full(c, BASE_CTOR, [this_full, owner_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(PMOD_VTABLE));
    call_full(
        c,
        EMITTER_CTOR,
        [sx(this.wrapping_add(PMOD_EMITTER)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.with_view(params, |p: &mut ParticleModifier| {
        p.definition = def_full as u32
    });
    let owner = c.lw(this.wrapping_add(MODIFIER_OWNER)) as u32;
    let obj_full = c.lw(owner.wrapping_add(MODIFIER_OWNER));
    let to = this.wrapping_add(MODIFIER_MATRIX);
    if obj_full != 0 {
        let obj = obj_full as u32;
        let vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(VT_SLOT_ROOT_TRANSFORM));
        let target = c.lw(vt.wrapping_add(VT_SLOT_ROOT_TRANSFORM + 4)) as u32;
        let from_full = call_full(
            c,
            target,
            [
                sx(obj.wrapping_add(delta as u32)),
                obj_full,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        copy_matrix(c, from_full as u32, to);
    } else {
        copy_matrix(c, owner.wrapping_add(MODIFIER_MATRIX), to);
    }
    let def = sx(c.read_object(params, |p: &ParticleModifier| p.definition));
    call_full(
        c,
        EMITTER_SETUP,
        [
            sx(this.wrapping_add(PMOD_EMITTER)),
            sx(to),
            def,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.with_view(params, |p: &mut ParticleModifier| p.shared = 0);
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(PARTICLE_COUNT_GP));
    c.sw(
        gp.wrapping_add(PARTICLE_COUNT_GP),
        sx(count.wrapping_add(1)),
    );
    Ok(this_full)
}

// --- HaloModifier_Save. ------------------------------------------------------------------------

/// `void HaloModifier_Save(HaloModifier *self, Stream *stream)` (0x346300): the base particle
/// modifier's save, then the 0x30-byte block at `+0x10`.
pub fn halo_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    c.release_object(this.wrapping_add(HALO_PARAMS));
    call_full(c, BASE_SAVE, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    stream_write(
        c,
        stream_full,
        sx(this.wrapping_add(HALO_TEXTURE)),
        BLOCK_HALO_SAVE_LEN,
    )?;
    Ok(())
}

// --- DynamicParticleModifier_ctor. -------------------------------------------------------------

/// `DynamicParticleModifier* DynamicParticleModifier_ctor(DynamicParticleModifier* mem, void*
/// desc, void* inst, int node, sIbVec4* pos)` (0x345c90): initialise the base particle modifier,
/// the emitter sub-object and the two local points, hand the definition's point to the emitter,
/// set it up with no time left, transform the points into world space and count the instance.
/// Returns the whole incoming `mem`.
pub fn dynamic_particle_modifier_ctor(
    c: &mut Cpu,
    this_full: u64,
    desc_full: u64,
    inst_full: u64,
    node_full: u64,
    pos_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    let desc = desc_full as u32;
    call_full(c, BASE_CTOR, [this_full, inst_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(DPM_VTABLE));
    let emitter = sx(this.wrapping_add(DPM_EMITTER));
    call_full(c, DYNAMIC_EMITTER_CTOR, [emitter, 0, 0, 0, 0, 0, 0, 0])?;
    c.with_view(params, |p: &mut DynamicParticleModifier| {
        p.definition = desc_full as u32;
        p.node = node_full as u32;
    });
    c.sw(this.wrapping_add(DPM_SUB_VTABLE), sx(DPM_SUB_VTABLE_VALUE));
    let a = rdq(c, pos_full as u32);
    c.with_view(params, |p: &mut DynamicParticleModifier| {
        p.local_a = a.map(|v| v.0)
    });
    let x = rd32(c, desc.wrapping_add(DPM_DEF_POINT));
    let y = rd32(c, desc.wrapping_add(DPM_DEF_POINT + 4));
    let z = rd32(c, desc.wrapping_add(DPM_DEF_POINT + 8));
    c.with_view(params, |p: &mut DynamicParticleModifier| {
        p.fade = 0;
        p.local_b = [x, y, z, 0];
    });
    c.sw(desc.wrapping_add(DPM_DEF_POINT + 8), 0);
    c.sw(desc.wrapping_add(DPM_DEF_POINT), 0);
    c.sw(desc.wrapping_add(DPM_DEF_POINT + 4), 0);
    let def = sx(c.read_object(params, |p: &DynamicParticleModifier| p.definition));
    c.f[12] = NO_TIME_LEFT_BITS;
    call_full(c, DYNAMIC_EMITTER_SETUP, [emitter, def, 0, 0, 0, 0, 0, 0])?;
    call_full(c, TRANSFORM_POINTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(DYNAMIC_COUNT_GP));
    c.sw(gp.wrapping_add(DYNAMIC_COUNT_GP), sx(count.wrapping_add(1)));
    c.with_view(params, |p: &mut DynamicParticleModifier| p.done = 0);
    Ok(this_full)
}

// --- ModifierList_PushBack. --------------------------------------------------------------------

/// `void ModifierList_PushBack(Link* list, Link* node)` (0x345720): append `node` after the
/// last link of the list (`next` at `+0`, `prev` at `+4`; the list head is a link itself). The
/// final `v0` is zero.
pub fn modifier_list_push_back(c: &mut Cpu, list_full: u64, node_full: u64) -> u64 {
    let list = list_full as u32;
    let node = node_full as u32;
    let mut last = list;
    let mut next = mod_link_next(c, list);
    while next != 0 {
        last = next;
        next = mod_link_next(c, last);
    }
    set_mod_link_next(c, node, 0);
    set_mod_link_prev(c, node, last);
    set_mod_link_next(c, last, node);
    0
}

// --- HaloModifier_ctor. ------------------------------------------------------------------------

/// `HaloModifier* HaloModifier_ctor(HaloModifier* self, HaloDesc* desc, void* owner)`
/// (0x346120): base particle-modifier constructor on `owner`, this class's v-table, then copy
/// the description: words `+4`, `+8` to `+0x24`, `+0x28`; the quaternion stored `(w, x, y, z)` at
/// `+0xc..+0x1c` to `(x, y, z, w)` at `+0x10`; `+0x1c` to `+0x20`, `+0x20` to `+0x2c`;
/// `+0x30 = 0`. Bumps the live halo count at `gp + 0xf10`; returns the whole incoming `self`.
pub fn halo_modifier_ctor(c: &mut Cpu, this_full: u64, desc_full: u64, owner_full: u64) -> R<u64> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    call_full(c, BASE_CTOR, [this_full, owner_full, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(HALO_COUNT_GP));
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(HALO_VTABLE));
    let params = this.wrapping_add(HALO_PARAMS);
    let mode = rd32(c, desc.wrapping_add(4));
    c.with_view(params, |h: &mut HaloModifier| h.mode = mode);
    let node = rd32(c, desc.wrapping_add(8));
    c.with_view(params, |h: &mut HaloModifier| h.node = node);
    let q0 = c.lw(desc.wrapping_add(0x10));
    let q1 = c.lw(desc.wrapping_add(0x14));
    let q2 = c.lw(desc.wrapping_add(0x18));
    let q3 = c.lw(desc.wrapping_add(0x0c));
    c.sw(this.wrapping_add(HALO_TEXTURE), q0);
    c.sw(this.wrapping_add(HALO_TEXTURE + 4), q1);
    c.sw(this.wrapping_add(HALO_TEXTURE + 8), q2);
    c.sw(this.wrapping_add(HALO_TEXTURE + 12), q3);
    let size = f32::from_bits(rd32(c, desc.wrapping_add(0x1c)));
    c.with_view(params, |h: &mut HaloModifier| h.size = size);
    let step = rdi32(c, desc.wrapping_add(0x20));
    c.with_view(params, |h: &mut HaloModifier| {
        h.step = step;
        h.spin = 0.0;
    });
    c.sw(gp.wrapping_add(HALO_COUNT_GP), sx(count.wrapping_add(1)));
    Ok(this_full)
}

// --- DynamicParticleModifier_ctor_2. -----------------------------------------------------------

/// `DynamicParticleModifier* DynamicParticleModifier_ctor_2(DynamicParticleModifier* self,
/// Stream* stream)` (0x345d80): the replay-frame constructor: the base constructor, the emitter,
/// the Mesh block read from the stream (80 bytes); a live emitter (`+0x18 == 0`) gets its
/// particle data read from the stream (216 bytes, a fresh allocation), set up and updated once;
/// otherwise its particle data is cleared. The dynamic count (`gp + 0xf0c`) goes up by one.
/// Returns the whole incoming `self`.
pub fn dynamic_particle_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let params = DynamicParticleModifier::of(this);
    c.release_object(params);
    let stream = stream_full as u32;
    call_full(c, BASE_CTOR_2, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(MODIFIER_VTABLE), sx(DPM_VTABLE));
    let emitter = sx(this.wrapping_add(DPM_EMITTER));
    let matrix = sx(params);
    call_full(c, DYNAMIC_EMITTER_CTOR, [emitter, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(DPM_SUB_VTABLE), sx(DPM_SUB_VTABLE_VALUE));

    let vt = c.lw(stream);
    let delta = c.lh((vt as u32).wrapping_add(VT_SLOT_STREAM_READ));
    let target = c.lw((vt as u32).wrapping_add(VT_SLOT_STREAM_READ + 4)) as u32;
    call_full(
        c,
        target,
        [
            sx(stream.wrapping_add(delta as u32)),
            matrix,
            DPM_READ_LEN,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    if c.read_object(params, |p: &DynamicParticleModifier| p.done) != 0 {
        c.with_view(params, |p: &mut DynamicParticleModifier| p.definition = 0);
    } else {
        let alloc = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [ALLOC_DPM_STATE_SIZE, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.with_view(params, |p: &mut DynamicParticleModifier| {
            p.definition = alloc as u32
        });
        let vt2 = c.lw(stream);
        let delta2 = c.lh((vt2 as u32).wrapping_add(VT_SLOT_STREAM_READ));
        let target2 = c.lw((vt2 as u32).wrapping_add(VT_SLOT_STREAM_READ + 4)) as u32;
        call_full(
            c,
            target2,
            [
                sx(stream.wrapping_add(delta2 as u32)),
                alloc,
                DPM_TEMPLATE_READ_LEN,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        c.f[12] = NO_TIME_LEFT_BITS;
        let state = sx(c.read_object(params, |p: &DynamicParticleModifier| p.definition));
        call_full(c, DYNAMIC_EMITTER_SETUP, [emitter, state, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            EMITTER_READ_1318,
            [emitter, stream_full, 0, 0, 0, 0, 0, 0],
        )?;
        let gp = c.g[GP][0] as u32;
        c.f[12] = rd32(c, gp.wrapping_sub(DPM_STEP_REPLAY_GP));
        call_full(
            c,
            EMITTER_UPDATE_10D0,
            [
                emitter,
                sx(this.wrapping_add(DPM_POS)),
                sx(this.wrapping_add(DPM_VEL)),
                1,
                0,
                0,
                0,
                0,
            ],
        )?;
    }

    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_add(DYNAMIC_COUNT_GP));
    c.sw(gp.wrapping_add(DYNAMIC_COUNT_GP), sx(count.wrapping_add(1)));
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_modifier_list_push_front(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = modifier_list_push_front(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_modifier_list_unlink(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Some(v) = modifier_list_unlink(c, arg64(c, 0)) {
        c.g[V0][0] = v;
    }
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_particle_modifier_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = particle_modifier_base_ctor(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_particle_modifier_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_particle_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_particle_modifier_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_particle_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_particle_modifier_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_dynamic_particle_modifier_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_halo_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = halo_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_halo_modifier_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = halo_modifier_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_halo_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    halo_modifier_update(c, arg64(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_dynamic_particle_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_dynamic_particle_modifier_transform_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_transform_points(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_dynamic_particle_modifier_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_halo_modifier_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = halo_modifier_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_particle_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_particle_modifier_base_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_base_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_dynamic_particle_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_particle_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_halo_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = halo_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_dynamic_particle_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_modifier_list_push_back(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = modifier_list_push_back(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_halo_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = halo_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_dynamic_particle_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_5700,
        a_modifier_list_push_front,
        "ModifierList_PushFront",
    ),
    (0x0034_5760, a_modifier_list_unlink, "ModifierList_Unlink"),
    (
        0x0034_5798,
        a_particle_modifier_base_ctor,
        "ParticleModifier_BaseCtor",
    ),
    (
        0x0034_5828,
        a_particle_modifier_base_dtor,
        "ParticleModifier_BaseDtor",
    ),
    (
        0x0034_59a8,
        a_particle_modifier_ctor_2,
        "ParticleModifier_ctor_2",
    ),
    (
        0x0034_5ad0,
        a_particle_modifier_dtor,
        "ParticleModifier_dtor",
    ),
    (
        0x0034_5b40,
        a_particle_modifier_update,
        "ParticleModifier_Update",
    ),
    (
        0x0034_5bc8,
        a_particle_modifier_render,
        "ParticleModifier_Render",
    ),
    (
        0x0034_5e88,
        a_dynamic_particle_modifier_dtor,
        "DynamicParticleModifier_dtor",
    ),
    (0x0034_61c0, a_halo_modifier_ctor_2, "HaloModifier_ctor_2"),
    (0x0034_6228, a_halo_modifier_dtor, "HaloModifier_dtor"),
    (0x0034_6258, a_halo_modifier_update, "HaloModifier_Update"),
    (
        0x0034_5f90,
        a_dynamic_particle_modifier_update,
        "DynamicParticleModifier_Update",
    ),
    (
        0x0034_5ef8,
        a_dynamic_particle_modifier_transform_points,
        "DynamicParticleModifier_TransformPoints",
    ),
    (
        0x0034_6070,
        a_dynamic_particle_modifier_render,
        "DynamicParticleModifier_Render",
    ),
    (0x0034_62a0, a_halo_modifier_render, "HaloModifier_Render"),
    (
        0x0034_5bf0,
        a_particle_modifier_save,
        "ParticleModifier_Save",
    ),
    (
        0x0034_5890,
        a_particle_modifier_base_save,
        "ParticleModifier_BaseSave",
    ),
    (
        0x0034_60a0,
        a_dynamic_particle_modifier_save,
        "DynamicParticleModifier_Save",
    ),
    (
        0x0034_58c0,
        a_particle_modifier_ctor,
        "ParticleModifier_ctor",
    ),
    (0x0034_6300, a_halo_modifier_save, "HaloModifier_Save"),
    (
        0x0034_5c90,
        a_dynamic_particle_modifier_ctor,
        "DynamicParticleModifier_ctor",
    ),
    (
        0x0034_5720,
        a_modifier_list_push_back,
        "ModifierList_PushBack",
    ),
    (0x0034_6120, a_halo_modifier_ctor, "HaloModifier_ctor"),
    (
        0x0034_5d80,
        a_dynamic_particle_modifier_ctor_2,
        "DynamicParticleModifier_ctor_2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::ModLink;

    /// Adopt the links at `links` (all of them, stale: the block holds other bytes) on about half
    /// of the seeds, after the fixture's raw writes.
    fn maybe_adopt_links(c: &mut Cpu, adopt: bool, links: &[u32]) {
        if adopt {
            for &at in links {
                crate::difftest::adopt_stale::<ModLink>(c, at);
            }
        }
    }

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `effectlink`).
    const GATE: u32 = DATA + 0x2b70;
    const MAGIC: u32 = 0x5e22_0008;
    const DPM_INSTANCE: u32 = 0x0c;
    const DPM_NODE: u32 = 0x10;
    const DPM_DONE: u32 = 0x18;
    const DPM_EMIT_COUNT: u32 = 0x14;
    const DPM_LOCAL_A: u32 = 0x20;
    const DPM_LOCAL_B: u32 = 0x50;
    const DPM_DEFINITION: u32 = 0x260;
    const HALO_INSTANCE: u32 = 0x0c;
    const HALO_SIZE: u32 = 0x20;
    const HALO_MODE: u32 = 0x24;
    const HALO_NODE: u32 = 0x28;
    const HALO_SPIN: u32 = 0x30;

    /// `v0` result word compared outside the stack window.
    const RESULT: u32 = DATA + 0x5f000;

    /// Fixture base for this module (objects, streams, v-tables; DATA + 0x60000 .. 0x64000,
    /// clear of the fake callees' DATA+0..0x40000 result-pointer range).
    const F: u32 = DATA + 0x6_0000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        c.bus.write32(GATE, MAGIC);
        r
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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        c.bus.write16(vt.wrapping_add(off), delta as u16);
        c.bus.write32(vt.wrapping_add(off + 4), target);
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

    fn slot_target(c: &mut Cpu, stream: u32, vt: u32, seed: u32, r: &mut Rng, off: u32) {
        c.bus.write32(stream, vt);
        set_slot(c, vt, off, delta_for(seed, r), fakes::FAKE);
    }

    fn gp(c: &Cpu, off: i32) -> u32 {
        (c.g[GP][0] as u32).wrapping_add(off as u32)
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($fake:ident, $target:expr, $generated:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $generated);
                }
                if matches!($target, BASE_CTOR_2 | BASE_SAVE) {
                    assert!(c.live_object::<DynamicParticleModifier>(F + 0x10).is_none());
                    assert!(c.live_object::<HaloModifier>(F + 0x20).is_none());
                    assert!(c.live_object::<ParticleModifier>(F + 0x1e0).is_none());
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated!(
        fake_base_ctor,
        0x0034_5798,
        ssx3_ee::s11::f_00345798__generated
    );
    gated!(
        fake_base_dtor,
        0x0034_5828,
        ssx3_ee::s11::f_00345828__generated
    );
    gated!(
        fake_unlink,
        0x0034_5760,
        ssx3_ee::s11::f_00345760__generated
    );
    gated!(
        fake_base_save,
        0x0034_5890,
        ssx3_ee::s11::f_00345890__generated
    );
    gated!(
        fake_base_ctor_2,
        0x0034_57c8,
        ssx3_ee::s11::f_003457c8__generated
    );
    gated!(
        fake_transform_points,
        0x0034_5ef8,
        ssx3_ee::s11::f_00345ef8__generated
    );
    gated!(
        fake_emitter_ctor,
        0x0037_0018,
        ssx3_ee::s12::f_00370018__generated
    );
    gated!(
        fake_emitter_setup,
        0x0037_05e0,
        ssx3_ee::s12::f_003705e0__generated
    );
    gated!(
        fake_emitter_save_af8,
        0x0037_0af8,
        ssx3_ee::s12::f_00370af8__generated
    );
    gated!(
        fake_emitter_read_1318,
        0x0037_1318,
        ssx3_ee::s12::f_00371318__generated
    );
    gated!(
        fake_emitter_update_0788,
        0x0037_0788,
        ssx3_ee::s12::f_00370788__generated
    );
    gated!(
        fake_emitter_update_10d0,
        0x0037_10d0,
        ssx3_ee::s12::f_003710d0__generated
    );
    gated!(
        fake_emitter_submit_08c0,
        0x0037_08c0,
        ssx3_ee::s12::f_003708c0__generated
    );
    gated!(
        fake_emitter_dtor_0758,
        0x0037_0758,
        ssx3_ee::s12::f_00370758__generated
    );
    gated!(
        fake_emitter_dtor_0c08,
        0x0037_0c08,
        ssx3_ee::s12::f_00370c08__generated
    );
    gated!(
        fake_emitter_save_0aa8,
        0x0037_0aa8,
        ssx3_ee::s12::f_00370aa8__generated
    );
    gated!(
        fake_dynamic_emitter_ctor,
        0x0037_0b60,
        ssx3_ee::s12::f_00370b60__generated
    );
    gated!(
        fake_dynamic_emitter_setup,
        0x0037_0dc8,
        ssx3_ee::s12::f_00370dc8__generated
    );
    gated!(
        fake_dynamic_emitter_save,
        0x0037_12b8,
        ssx3_ee::s12::f_003712b8__generated
    );
    gated!(
        fake_dynamic_emitter_render,
        0x0037_1380,
        ssx3_ee::s12::f_00371380__generated
    );
    gated!(
        fake_alloc_named,
        0x0031_7d20,
        ssx3_ee::s10::f_00317d20__generated
    );
    gated!(
        fake_delete,
        0x0031_7e50,
        ssx3_ee::s10::f_00317e50__generated
    );
    gated!(
        fake_halo_draw_quad,
        0x002d_1d10,
        ssx3_ee::s09::f_002d1d10__generated
    );

    /// Gated `Instance_GetNodeMatrix`: writes a deterministic full 0x40-byte matrix at `a2` and
    /// journals the call (the installed typed owner always writes every row).
    fn fake_node_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_node_matrix),
                ssx3_ee::s11::f_0034fed8__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let out = c.g[A2][0] as u32;
        for i in 0..16u32 {
            let w = fakes::mix(a0 ^ (a1.rotate_left(17)) ^ i as u64) as u32;
            c.bus.write32(out.wrapping_add(4 * i), w);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0034_fed8, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345798),
                fake_base_ctor,
                prev_cell(fake_base_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345828),
                fake_base_dtor,
                prev_cell(fake_base_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345760),
                fake_unlink,
                prev_cell(fake_unlink),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345890),
                fake_base_save,
                prev_cell(fake_base_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003457C8),
                fake_base_ctor_2,
                prev_cell(fake_base_ctor_2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345EF8),
                fake_transform_points,
                prev_cell(fake_transform_points),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370018),
                fake_emitter_ctor,
                prev_cell(fake_emitter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003705E0),
                fake_emitter_setup,
                prev_cell(fake_emitter_setup),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370AF8),
                fake_emitter_save_af8,
                prev_cell(fake_emitter_save_af8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371318),
                fake_emitter_read_1318,
                prev_cell(fake_emitter_read_1318),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370788),
                fake_emitter_update_0788,
                prev_cell(fake_emitter_update_0788),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003710D0),
                fake_emitter_update_10d0,
                prev_cell(fake_emitter_update_10d0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003708C0),
                fake_emitter_submit_08c0,
                prev_cell(fake_emitter_submit_08c0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370758),
                fake_emitter_dtor_0758,
                prev_cell(fake_emitter_dtor_0758),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370C08),
                fake_emitter_dtor_0c08,
                prev_cell(fake_emitter_dtor_0c08),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370AA8),
                fake_emitter_save_0aa8,
                prev_cell(fake_emitter_save_0aa8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370B60),
                fake_dynamic_emitter_ctor,
                prev_cell(fake_dynamic_emitter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370DC8),
                fake_dynamic_emitter_setup,
                prev_cell(fake_dynamic_emitter_setup),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003712B8),
                fake_dynamic_emitter_save,
                prev_cell(fake_dynamic_emitter_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371380),
                fake_dynamic_emitter_render,
                prev_cell(fake_dynamic_emitter_render),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D20),
                fake_alloc_named,
                prev_cell(fake_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1D10),
                fake_halo_draw_quad,
                prev_cell(fake_halo_draw_quad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FED8),
                fake_node_matrix,
                prev_cell(fake_node_matrix),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    #[test]
    fn freeing_a_halo_writes_back_its_rotation() {
        HaloModifier::check_layout();
        let mut c = crate::difftest::fresh();
        c.note_block(F, 0x40);
        particle_modifier_base_ctor(&mut c, sx(F), 0x8123_4567);
        assert_eq!(c.bus.read32(F + MODIFIER_OWNER), 0x8123_4567);
        c.bus.write32(F + 0x2c, 7);
        c.bus.write32(F + 0x30, 0);
        halo_modifier_update(&mut c, sx(F));
        c.free_block(F);
        assert!(c.live_object::<HaloModifier>(F + 0x20).is_none());
        assert_eq!(c.bus.read32(F + 0xc), 0x8123_4567);
        assert_eq!(c.bus.read32(F + 0x30), 7.0f32.to_bits());
    }

    // --- ModifierList_PushFront (0x345700). ----------------------------------------------------
    // Leaf. Branches: head null (no neighbor write) and head present (writes old head+4);
    // whole-register high bits in the pointers; final v0 is the reloaded head word.

    pair!(
        old_push_front,
        new_push_front,
        ssx3_ee::s11::f_00345700__generated,
        a_modifier_list_push_front
    );

    #[test]
    fn modifier_list_push_front_boundary() {
        const ENTRY: u32 = 0x0034_5700;
        fakes::boundary_mapped(
            old_push_front,
            new_push_front,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let list = F;
                let m = F + 0x100;
                let head = F + 0x200;
                fill(c, &mut r, list, 2);
                fill(c, &mut r, m, 4);
                fill(c, &mut r, head, 4);
                c.bus.write32(list, if seed % 3 == 0 { 0 } else { head });
                c.g[A0][0] = ptr_hi(list, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(m, high_bits(&mut r, seed / 2));
                maybe_adopt_links(c, seed % 2 == 1, &[list, m, head]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ModifierList_Unlink (0x345760). -------------------------------------------------------
    // Leaf. Branches: next null / present and prev null / present (all four combinations):
    // neighbor `prev` write, neighbor `next` write, both link stores, and the untouched-`v0`
    // empty-link path.

    pair!(
        old_unlink,
        new_unlink,
        ssx3_ee::s11::f_00345760__generated,
        a_modifier_list_unlink
    );

    #[test]
    fn modifier_list_unlink_boundary() {
        const ENTRY: u32 = 0x0034_5760;
        fakes::boundary_mapped(
            old_unlink,
            new_unlink,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let m = F;
                let next = F + 0x200;
                let prev = F + 0x300;
                fill(c, &mut r, m, 4);
                fill(c, &mut r, next, 4);
                fill(c, &mut r, prev, 4);
                let has_next = seed % 4 >= 2;
                let has_prev = seed % 2 == 1;
                c.bus.write32(m, if has_next { next } else { 0 });
                c.bus.write32(m + 4, if has_prev { prev } else { 0 });
                c.g[A0][0] = ptr_hi(m, high_bits(&mut r, seed));
                maybe_adopt_links(c, (seed / 4) % 2 == 1, &[m, next, prev]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ParticleModifier_BaseCtor (0x345798). -------------------------------------------------
    // Leaf. Straight line: owner stored at +0xc, this-class vtable at +8, both link words
    // cleared, `gp+0xf04` incremented (including wrap), whole incoming self returned in v0.

    pair!(
        old_base_ctor,
        new_base_ctor,
        ssx3_ee::s11::f_00345798__generated,
        a_particle_modifier_base_ctor
    );

    #[test]
    fn particle_modifier_base_ctor_boundary() {
        const ENTRY: u32 = 0x0034_5798;
        fakes::boundary_mapped(
            old_base_ctor,
            new_base_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F;
                fill(c, &mut r, this, 0x20 / 4);
                let count = match seed % 4 {
                    0 => u32::MAX,
                    1 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(GAME_GP + 0xf04, count);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                // A link already live at the block (the typed side adopts it either way).
                maybe_adopt_links(c, (seed / 4) % 2 == 1, &[this]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ParticleModifier_BaseDtor (0x345828). --------------------------------------------------
    // Branches: delete flag bit clear and set (high flag bits ignored), both vtable stores, count
    // decrement, unlink call with the whole incoming lanes, delete call with whole incoming self.

    pair_void!(
        old_base_dtor,
        new_base_dtor,
        ssx3_ee::s11::f_00345828__generated,
        a_particle_modifier_base_dtor
    );

    #[test]
    fn particle_modifier_base_dtor_boundary() {
        const ENTRY: u32 = 0x0034_5828;
        fakes::boundary(old_base_dtor, new_base_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x40 / 4);
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 2,
                2 => 0xffff_ffff_0000_0001,
                _ => full64(&mut r) | 1,
            };
            c.bus.write32(GAME_GP + 0xf04, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = flags;
        });
    }

    // --- ParticleModifier_ctor_2 (0x3459a8). ---------------------------------------------------
    // Branches: shared flag set (identity matrix copy and template clear) and clear (operator new,
    // two more stream reads, Emitter_Setup and Emitter_Read); signed v-table deltas; whole self
    // returned.

    pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s11::f_003459a8__generated,
        a_particle_modifier_ctor_2
    );

    #[test]
    fn particle_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_59a8;
        fakes::boundary(old_ctor_2, new_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x240 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            fill(c, &mut r, IDENTITY_MATRIX, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x10);
            c.bus.write32(
                this + PMOD_SHARED,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.bus.write32(GAME_GP + 0xf08, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<ParticleModifier>(c, F + 0x1e0);
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }

    // --- ParticleModifier_dtor (0x345ad0). -----------------------------------------------------
    // Branches: template pointer null (no delete) and non-null (delete call); whole flags lane to
    // the base destructor.

    pair_void!(
        old_particle_dtor,
        new_particle_dtor,
        ssx3_ee::s11::f_00345ad0__generated,
        a_particle_modifier_dtor
    );

    #[test]
    fn particle_modifier_dtor_boundary() {
        const ENTRY: u32 = 0x0034_5ad0;
        fakes::boundary(old_particle_dtor, new_particle_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x40 / 4);
            c.bus
                .write32(this + PMOD_DEF, if seed % 2 == 0 { 0 } else { F + 0x1000 });
            c.bus.write32(GAME_GP + 0xf08, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<ParticleModifier>(c, F + 0x1e0);
            c.g[A1][0] = full64(&mut r);
        });
    }

    #[test]
    fn a_shared_particle_adopts_only_its_two_words() {
        ParticleModifier::check_layout();
        let mut c = crate::difftest::fresh();
        c.note_block(F, 0x1f0);
        c.bus.write32(F + 0x1e4, 0x8000_0000);
        particle_modifier_update(&mut c, sx(F)).unwrap();
        let p = c.live_object::<ParticleModifier>(F + 0x1e0).unwrap();
        p.definition = 0x8123_4567;
        c.bus.write32(F + 0x1dc, 9);
        c.free_block(F);
        assert_eq!(c.bus.read32(F + 0x1dc), 9);
        assert_eq!(c.bus.read32(F + 0x1e0), 0x8123_4567);
        assert_eq!(c.bus.read32(F + 0x1e4), 0x8000_0000);
        assert!(c.live_object::<ParticleModifier>(F + 0x1e0).is_none());
    }

    // --- ParticleModifier_Update (0x345b40). ---------------------------------------------------
    // Branches: done nonzero (early return); done zero with negative life (single-tick path using
    // gp-0x2b54); non-negative life with positive and zero life after the tick (done store vs not).

    pair_void!(
        old_particle_update,
        new_particle_update,
        ssx3_ee::s11::f_00345b40__generated,
        a_particle_modifier_update
    );

    #[test]
    fn particle_modifier_update_boundary() {
        const ENTRY: u32 = 0x0034_5b40;
        fakes::boundary(old_particle_update, new_particle_update, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x60 / 4);
            fill(c, &mut r, F + 0x40, 0x20 / 4);
            c.bus
                .write32(this + PMOD_SHARED, if seed % 5 == 0 { 1 } else { 0 });
            let life = match seed % 4 {
                0 => 1.0f32.to_bits() | 0x8000_0000,
                1 => 0,
                2 => 0.5f32.to_bits(),
                _ => 2.0f32.to_bits(),
            };
            c.bus.write32(this + PMOD_EMITTER, life);
            c.bus
                .write32(gp(c, -(PMOD_STEP_LIVE_GP as i32)), 0x3c88_8889);
            c.bus
                .write32(gp(c, -(PMOD_STEP_DEAD_GP as i32)), 0x3c88_888a);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<ParticleModifier>(c, F + 0x1e0);
        });
    }

    // --- ParticleModifier_Render (0x345bc8). ---------------------------------------------------
    // Branches: shared/done word zero (submit call with self+0x50) and nonzero (no call).

    pair_void!(
        old_particle_render,
        new_particle_render,
        ssx3_ee::s11::f_00345bc8__generated,
        a_particle_modifier_render
    );

    #[test]
    fn particle_modifier_render_boundary() {
        const ENTRY: u32 = 0x0034_5bc8;
        fakes::boundary(old_particle_render, new_particle_render, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x40 / 4);
            c.bus.write32(
                this + PMOD_SHARED,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<ParticleModifier>(c, F + 0x1e0);
        });
    }

    // --- DynamicParticleModifier_dtor (0x345e88). ----------------------------------------------
    // Branches: state pointer null and non-null (delete call); whole flags lane to the base dtor.

    pair_void!(
        old_dynamic_dtor,
        new_dynamic_dtor,
        ssx3_ee::s11::f_00345e88__generated,
        a_dynamic_particle_modifier_dtor
    );

    #[test]
    fn dynamic_particle_modifier_dtor_boundary() {
        const ENTRY: u32 = 0x0034_5e88;
        fakes::boundary(old_dynamic_dtor, new_dynamic_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x40 / 4);
            c.bus.write32(
                this + DPM_DEFINITION,
                if seed % 2 == 0 { 0 } else { F + 0x1000 },
            );
            c.bus.write32(GAME_GP + 0xf0c, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- HaloModifier_ctor_2 (0x3461c0). -------------------------------------------------------
    // Straight line: base constructor, halo vtable, stream slot-2 read (signed delta, self+0x10,
    // 0x30), halo count increment, whole self returned.

    pair!(
        old_halo_ctor_2,
        new_halo_ctor_2,
        ssx3_ee::s11::f_003461c0__generated,
        a_halo_modifier_ctor_2
    );

    #[test]
    fn halo_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_61c0;
        fakes::boundary(old_halo_ctor_2, new_halo_ctor_2, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x10);
            c.bus.write32(GAME_GP + 0xf10, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<HaloModifier>(c, F + 0x20);
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }

    // --- HaloModifier_dtor (0x346228). ---------------------------------------------------------
    // Straight line: vtable store, halo count decrement, base-dtor call with whole incoming lanes.

    pair_void!(
        old_halo_dtor,
        new_halo_dtor,
        ssx3_ee::s11::f_00346228__generated,
        a_halo_modifier_dtor
    );

    #[test]
    fn halo_modifier_dtor_boundary() {
        const ENTRY: u32 = 0x0034_6228;
        fakes::boundary(old_halo_dtor, new_halo_dtor, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x20 / 4);
            c.bus.write32(GAME_GP + 0xf10, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- HaloModifier_Update (0x346258). -------------------------------------------------------
    // Leaf. Branches: no wrap, wrap at +360 (including equality), wrap at -360 (including
    // equality); step int converted with cvt.s.w and PS2 add/compare order. The tick-rate != 60
    // branch is not reached in the 60 Hz boundary fixture (it has its own typed-only test).

    pair_void!(
        old_halo_update,
        new_halo_update,
        ssx3_ee::s11::f_00346258__generated,
        a_halo_modifier_update
    );

    #[test]
    fn halo_modifier_update_boundary() {
        const ENTRY: u32 = 0x0034_6258;
        fakes::boundary_mapped(
            old_halo_update,
            new_halo_update,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let h = F;
                fill(c, &mut r, h, 0x40 / 4);
                let (step, angle) = match seed % 8 {
                    0 => (5i32, 0.0f32),
                    1 => (5, 358.0),
                    2 => (-5, 358.0),
                    3 => (-5, -358.0),
                    4 => (360, 0.0),
                    5 => (-360, 0.0),
                    6 => (-1, -0.0),
                    _ => (
                        (r.next_u32() % 721) as i32 - 360,
                        f32::from_bits(r.edge_f32()),
                    ),
                };
                c.bus.write32(h + 0x2c, step as u32);
                c.bus.write32(h + HALO_SPIN, angle.to_bits());
                c.g[A0][0] = ptr_hi(h, high_bits(&mut r, seed));
                crate::difftest::adopt_stale::<HaloModifier>(c, F + 0x20);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The halo's `+0x2c` step is degrees per 60 Hz frame: one second of rotation is the same
    /// angle at any rate (typed-only rate check).
    #[test]
    fn halo_modifier_update_follows_the_rate() {
        let angle = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            c.bus.write32(F + 0x2c, 1);
            c.bus.write32(F + HALO_SPIN, 0);
            for _ in 0..ticks {
                c.g[A0][0] = sx(F);
                halo_modifier_update(&mut c, sx(F));
            }
            let spin = c.live_object::<HaloModifier>(F + 0x20).unwrap().spin;
            c.release_object(F + 0x20);
            assert_eq!(c.bus.read32(F + HALO_SPIN), spin.to_bits());
            spin
        };
        let a60 = angle(60, 60);
        assert_eq!(a60, 60.0);
        assert_eq!(angle(120, 120), a60);
        assert_eq!(angle(240, 240), a60);
    }

    #[test]
    fn a_finished_dynamic_modifier_writes_back_its_world_points_and_leaves_the_emitter() {
        DynamicParticleModifier::check_layout();
        let mut c = crate::difftest::fresh();
        c.note_block(F, 0x270);
        c.bus.write32(F + 0x18, 1);
        dynamic_particle_modifier_update(&mut c, sx(F)).unwrap();
        let p = c.live_object::<DynamicParticleModifier>(F + 0x10).unwrap();
        p.local_a = [1, 2, 3, 4];
        p.pos = [9, 10, 11, 12];
        p.vel = [13, 14, 15, 16];
        p.local_b = [5, 6, 7, 8];
        p.definition = 0x8123_4567;
        for at in [0x60, 0x240, 0x258] {
            c.bus.write32(F + at, !at);
        }
        c.free_block(F);
        assert!(c.live_object::<DynamicParticleModifier>(F + 0x10).is_none());
        for at in [0x60, 0x240, 0x258] {
            assert_eq!(c.bus.read32(F + at), !at);
        }
        assert_eq!(c.bus.read32(F + 0x20), 1);
        assert_eq!(c.bus.read32(F + DPM_POS), 9);
        assert_eq!(c.bus.read32(F + DPM_VEL + 0xc), 16);
        assert_eq!(c.bus.read32(F + 0x5c), 8);
        assert_eq!(c.bus.read32(F + 0x260), 0x8123_4567);
    }

    /// The base constructor adopts the effect link; the list functions then keep it typed, and
    /// the block's free writes it back.
    #[test]
    fn the_base_ctor_adopts_the_effect_link() {
        let mut c = crate::difftest::fresh();
        let head = F + 0x400;
        c.note_block(F, 0x40);
        c.note_block(F + 0x100, 0x40);
        c.bus.write32(head, 0);
        c.bus.write32(head + 4, 0);
        particle_modifier_base_ctor(&mut c, sx(F), 0x8123_4567);
        particle_modifier_base_ctor(&mut c, sx(F + 0x100), 0x8123_4568);
        assert!(c.live_object::<ModLink>(F).is_some());
        assert!(c.live_object::<ModLink>(F + 0x100).is_some());
        modifier_list_push_back(&mut c, sx(head), sx(F));
        modifier_list_push_front(&mut c, sx(head), sx(F + 0x100));
        assert_eq!(mod_link_next(&mut c, head), F + 0x100);
        assert_eq!(mod_link_next(&mut c, F + 0x100), F);
        assert_eq!(mod_link_prev(&mut c, F), F + 0x100);
        modifier_list_unlink(&mut c, sx(F + 0x100));
        assert_eq!(mod_link_next(&mut c, head), F);
        assert_eq!(mod_link_prev(&mut c, F), head);
        c.free_block(F);
        assert!(c.live_object::<ModLink>(F).is_none());
        assert_eq!(c.bus.read32(F), 0);
        assert_eq!(c.bus.read32(F + 4), head);
        assert_eq!(c.bus.read32(F + MODIFIER_VTABLE), PMOD_BASE_VTABLE);
        assert_eq!(c.bus.read32(F + MODIFIER_OWNER), 0x8123_4567);
    }

    // --- DynamicParticleModifier_Update (0x345f90). --------------------------------------------
    // Branches: done nonzero; continuous emitter (`emit_count > 0`) with live count <= 0 (finish
    // without update) and > 0 (live update, emit 0); one-shot emitter with life < 0 (expired
    // step), life == 0 (dying step + finish) and life > 0 (dying step, no finish).

    pair_void!(
        old_dynamic_update,
        new_dynamic_update,
        ssx3_ee::s11::f_00345f90__generated,
        a_dynamic_particle_modifier_update
    );

    #[test]
    fn dynamic_particle_modifier_update_boundary() {
        const ENTRY: u32 = 0x0034_5f90;
        fakes::boundary(old_dynamic_update, new_dynamic_update, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let s = F;
            fill(c, &mut r, s, 0x260 / 4);
            c.bus
                .write32(s + DPM_DONE, if seed % 8 == 0 { 1 } else { 0 });
            let (emit, live, life) = match seed % 7 {
                0 => (5u32, 3u32, 1.0f32.to_bits()),
                1 => (5u32, 0u32, 1.0f32.to_bits()),
                2 => (0, 0, 1.0f32.to_bits() | 0x8000_0000),
                3 => (0, 0, 0.0f32.to_bits()),
                4 => (0, 0, 1.0f32.to_bits()),
                5 => (0xffff_ffff, 0, 0x8000_0000),
                _ => (1, r.next_u32(), r.edge_f32()),
            };
            c.bus.write32(s + DPM_EMIT_COUNT, emit);
            c.bus.write32(s + DPM_LIVE, live);
            c.bus.write32(s + DPM_EMITTER, life);
            c.bus
                .write32(gp(c, -(DPM_STEP_LIVE_GP as i32)), 0x3c88_8889);
            c.bus
                .write32(gp(c, -(DPM_STEP_EXPIRED_GP as i32)), 0x3c88_888a);
            c.bus
                .write32(gp(c, -(DPM_STEP_DYING_GP as i32)), 0x3c88_888b);
            c.g[A0][0] = ptr_hi(s, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
        });
    }

    // --- DynamicParticleModifier_TransformPoints (0x345ef8). ---------------------------------
    // Branches: none (the node-matrix call and the two VU0 point transforms are straight line).
    // The 0x40-byte node matrix is written by the typed `Instance_GetNodeMatrix` owner into the
    // old frame offset; instance/node words include sign-extended negative values.

    pair_void!(
        old_transform_points,
        new_transform_points,
        ssx3_ee::s11::f_00345ef8__generated,
        a_dynamic_particle_modifier_transform_points
    );

    #[test]
    fn dynamic_particle_modifier_transform_points_boundary() {
        const ENTRY: u32 = 0x0034_5ef8;
        fakes::boundary(
            old_transform_points,
            new_transform_points,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let m = F;
                fill(c, &mut r, m, 0x80 / 4);
                c.bus.write32(m + DPM_INSTANCE, F + 0x1000);
                c.bus.write32(
                    m + DPM_NODE,
                    match seed % 4 {
                        0 => u32::MAX,
                        1 => 0,
                        2 => 3,
                        _ => r.next_u32(),
                    },
                );
                for i in 0..4u32 {
                    c.bus.write32(m + DPM_LOCAL_A + 4 * i, r.edge_f32());
                    c.bus.write32(m + DPM_LOCAL_B + 4 * i, r.edge_f32());
                }
                c.g[A0][0] = ptr_hi(m, high_bits(&mut r, seed));
                crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
            },
        );
    }

    // --- DynamicParticleModifier_Render (0x346070). -------------------------------------------
    // Branches: hidden word (`+0x18`) zero (DynamicEmitter_Render call with pass 7) and nonzero.

    pair_void!(
        old_dynamic_render,
        new_dynamic_render,
        ssx3_ee::s11::f_00346070__generated,
        a_dynamic_particle_modifier_render
    );

    #[test]
    fn dynamic_particle_modifier_render_boundary() {
        const ENTRY: u32 = 0x0034_6070;
        fakes::boundary(old_dynamic_render, new_dynamic_render, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            fill(c, &mut r, this, 0x80 / 4);
            c.bus.write32(
                this + DPM_DONE,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
        });
    }

    // --- HaloModifier_Render (0x3462a0). -------------------------------------------------------
    // Branches: none. The typed `Instance_GetNodeMatrix` owner writes the 0x40-byte matrix into
    // the old frame offset; its translation row is copied to the old stack quad and passed with
    // texture, mode, size (f12) and spin (f13) to `HaloModifier_DrawQuad`.

    pair_void!(
        old_halo_render,
        new_halo_render,
        ssx3_ee::s11::f_003462a0__generated,
        a_halo_modifier_render
    );

    #[test]
    fn halo_modifier_render_boundary() {
        const ENTRY: u32 = 0x0034_62a0;
        fakes::boundary(old_halo_render, new_halo_render, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let halo = F;
            fill(c, &mut r, halo, 0x40 / 4);
            c.bus.write32(halo + HALO_INSTANCE, F + 0x1000);
            c.bus.write32(
                halo + HALO_NODE,
                match seed % 4 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 2,
                    _ => r.next_u32(),
                },
            );
            c.bus.write32(halo + HALO_MODE, (seed / 2) % 6);
            for off in [HALO_SIZE, HALO_SPIN] {
                c.bus.write32(halo + off, r.edge_f32());
            }
            fill(c, &mut r, halo + HALO_TEXTURE, 1);
            c.g[A0][0] = ptr_hi(halo, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<HaloModifier>(c, F + 0x20);
        });
    }

    // --- ParticleModifier_Save (0x345bf0). -----------------------------------------------------
    // Branches: shared flag set (only the 4-byte flag write) and clear (template pointer, 0x40
    // transform block and Emitter_Save); stream writes through vtable slot 8 with signed deltas.

    pair_void!(
        old_particle_save,
        new_particle_save,
        ssx3_ee::s11::f_00345bf0__generated,
        a_particle_modifier_save
    );

    #[test]
    fn particle_modifier_save_boundary() {
        const ENTRY: u32 = 0x0034_5bf0;
        fakes::boundary(old_particle_save, new_particle_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x08);
            c.bus.write32(
                this + PMOD_SHARED,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.bus.write32(this + PMOD_DEF, F + 0x2000);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<ParticleModifier>(c, F + 0x1e0);
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }

    // --- ParticleModifier_BaseSave (0x345890). ------------------------------------------------
    // Straight line: stream slot 0x28 write with the sign-extended type word at self+0xc.

    pair_void!(
        old_base_save,
        new_base_save,
        ssx3_ee::s11::f_00345890__generated,
        a_particle_modifier_base_save
    );

    #[test]
    fn particle_modifier_base_save_boundary() {
        const ENTRY: u32 = 0x0034_5890;
        fakes::boundary(old_base_save, new_base_save, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x20 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x28);
            c.bus.write32(
                this + MODIFIER_OWNER,
                match seed % 4 {
                    0 => 0xffff_ffff,
                    1 => 0x8000_0000,
                    _ => r.next_u32(),
                },
            );
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }

    // --- DynamicParticleModifier_Save (0x3460a0). ---------------------------------------------
    // Branches: static flag nonzero (base save + 0x50 block write) and zero (also the 0xd8 state
    // write and DynamicEmitter_Save).

    pair_void!(
        old_dynamic_save,
        new_dynamic_save,
        ssx3_ee::s11::f_003460a0__generated,
        a_dynamic_particle_modifier_save
    );

    #[test]
    fn dynamic_particle_modifier_save_boundary() {
        const ENTRY: u32 = 0x0034_60a0;
        fakes::boundary(old_dynamic_save, new_dynamic_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x280 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x08);
            c.bus.write32(
                this + DPM_DONE,
                if seed % 3 == 0 {
                    1 + r.next_u32() % 9
                } else {
                    0
                },
            );
            c.bus.write32(this + DPM_DEFINITION, F + 0x2000);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }

    // --- ParticleModifier_ctor (0x3458c0). -----------------------------------------------------
    // Branches: owner object present (virtual slot-0xc0 matrix pointer copy) and absent (owner's
    // own matrix at +0x10); whole self returned; emitter setup and count increment.

    pair!(
        old_particle_ctor,
        new_particle_ctor,
        ssx3_ee::s11::f_003458c0__generated,
        a_particle_modifier_ctor
    );

    #[test]
    fn particle_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0034_58c0;
        fakes::boundary(old_particle_ctor, new_particle_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let def = F + 0x1000;
            let owner = F + 0x2000;
            let obj = F + 0x3000;
            let vt = F + 0x3100;
            fill(c, &mut r, this, 0x240 / 4);
            fill(c, &mut r, def, 0x20 / 4);
            fill(c, &mut r, owner, 0x40 / 4);
            fill(c, &mut r, obj, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            // BaseCtor (faked here) records the owner pointer at self+0xc.
            c.bus.write32(this + MODIFIER_OWNER, owner);
            if seed % 4 != 0 {
                c.bus.write32(owner + MODIFIER_OWNER, obj);
                c.bus.write32(obj + OBJ_VTABLE, vt);
                set_slot(
                    c,
                    vt,
                    VT_SLOT_ROOT_TRANSFORM,
                    delta_for(seed, &mut r),
                    fakes::FAKE,
                );
            } else {
                c.bus.write32(owner + MODIFIER_OWNER, 0);
            }
            c.bus.write32(GAME_GP + 0xf08, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<ParticleModifier>(c, F + 0x1e0);
            c.g[A1][0] = ptr_hi(def, high_bits(&mut r, seed / 2));
            c.g[A2][0] = ptr_hi(owner, high_bits(&mut r, seed / 3));
        });
    }

    // --- HaloModifier_Save (0x346300). ---------------------------------------------------------
    // Straight line: base save then the 0x30-byte block at self+0x10 through stream slot 8.

    pair_void!(
        old_halo_save,
        new_halo_save,
        ssx3_ee::s11::f_00346300__generated,
        a_halo_modifier_save
    );

    #[test]
    fn halo_modifier_save_boundary() {
        const ENTRY: u32 = 0x0034_6300;
        fakes::boundary(old_halo_save, new_halo_save, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x08);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<HaloModifier>(c, F + 0x20);
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }

    // --- DynamicParticleModifier_ctor (0x345c90). ----------------------------------------------
    // Straight line: base ctor with the instance, dynamic emitter, sub-vtable, local points from
    // `pos` and the definition's point (zeroed afterwards), emitter setup with -1.0f, transform
    // points, done clear, dynamic count increment; whole self returned.

    pair!(
        old_dynamic_ctor,
        new_dynamic_ctor,
        ssx3_ee::s11::f_00345c90__generated,
        a_dynamic_particle_modifier_ctor
    );

    #[test]
    fn dynamic_particle_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0034_5c90;
        fakes::boundary(old_dynamic_ctor, new_dynamic_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let desc = F + 0x1000;
            let inst = F + 0x2000;
            let pos = F + 0x3000;
            fill(c, &mut r, this, 0x2c0 / 4);
            fill(c, &mut r, desc, 0x100 / 4);
            fill(c, &mut r, inst, 0x80 / 4);
            fill(c, &mut r, pos, 4);
            for i in 0..3u32 {
                c.bus.write32(desc + DPM_DEF_POINT + 4 * i, r.edge_f32());
            }
            c.bus.write32(GAME_GP + 0xf0c, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
            c.g[A1][0] = ptr_hi(desc, high_bits(&mut r, seed / 2));
            c.g[A2][0] = ptr_hi(inst, high_bits(&mut r, seed / 3));
            c.g[A3][0] = match seed % 5 {
                0 => u64::MAX,
                1 => 0xffff_ffff_0000_0000,
                k => k as u64,
            };
            c.g[T0][0] = ptr_hi(pos, high_bits(&mut r, seed / 5));
        });
    }

    // --- ModifierList_PushBack (0x345720). -----------------------------------------------------
    // Leaf. Branches: empty list (no loop) and lists of 1..5 links; node link words overwritten
    // from junk; final v0 zero. The event back-edge inside the walk is not reached in the 60 Hz
    // boundary fixture (cycles advance not at all in native code).

    pair!(
        old_push_back,
        new_push_back,
        ssx3_ee::s11::f_00345720__generated,
        a_modifier_list_push_back
    );

    #[test]
    fn modifier_list_push_back_boundary() {
        const ENTRY: u32 = 0x0034_5720;
        fakes::boundary_mapped(
            old_push_back,
            new_push_back,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let head = F;
                let links = (seed / 2) % 6;
                let mut prev = head;
                for i in 0..links {
                    let link = F + 0x100 + 0x20 * i;
                    fill(c, &mut r, link, 8);
                    c.bus.write32(prev, link);
                    c.bus.write32(link + 4, prev);
                    prev = link;
                }
                c.bus.write32(prev, 0);
                let node = F + 0x1000;
                fill(c, &mut r, node, 4);
                c.g[A0][0] = ptr_hi(head, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(node, high_bits(&mut r, seed / 2));
                let mut links: Vec<u32> = (0..links).map(|i| F + 0x100 + 0x20 * i).collect();
                links.extend([head, node]);
                maybe_adopt_links(c, seed % 2 == 1, &links);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- HaloModifier_ctor (0x346120). ---------------------------------------------------------
    // Straight line: base ctor, halo vtable, description fields copied (including quaternion
    // reorder through the old stack temporary), halo count increment, whole self returned.

    pair!(
        old_halo_ctor,
        new_halo_ctor,
        ssx3_ee::s11::f_00346120__generated,
        a_halo_modifier_ctor
    );

    #[test]
    fn halo_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0034_6120;
        fakes::boundary(old_halo_ctor, new_halo_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let desc = F + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, desc, 0x40 / 4);
            for i in 0..4u32 {
                c.bus.write32(desc + 0xc + 4 * i, r.edge_f32());
            }
            c.bus.write32(GAME_GP + 0xf10, r.next_u32());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<HaloModifier>(c, F + 0x20);
            c.g[A1][0] = ptr_hi(desc, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- DynamicParticleModifier_ctor_2 (0x345d80). --------------------------------------------
    // Branches: complete flag nonzero (only the mesh read and particle-data clear) and zero
    // (operator new, second stream read, emitter setup/read/update); whole self returned.

    pair!(
        old_dynamic_ctor_2,
        new_dynamic_ctor_2,
        ssx3_ee::s11::f_00345d80__generated,
        a_dynamic_particle_modifier_ctor_2
    );

    #[test]
    fn dynamic_particle_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_5d80;
        fakes::boundary(old_dynamic_ctor_2, new_dynamic_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let stream = F + 0x1000;
            let vt = F + 0x1100;
            fill(c, &mut r, this, 0x2c0 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            slot_target(c, stream, vt, seed, &mut r, 0x10);
            c.bus.write32(
                this + DPM_DONE,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.bus.write32(GAME_GP + 0xf0c, r.next_u32());
            c.bus
                .write32(gp(c, -(DPM_STEP_REPLAY_GP as i32)), 0x3c88_8889);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            crate::difftest::adopt_stale::<DynamicParticleModifier>(c, F + 0x10);
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }
}

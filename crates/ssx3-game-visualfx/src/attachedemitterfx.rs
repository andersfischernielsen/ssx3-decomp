//! `attachedemitterfx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-attachedemitterfx-1`): the attached-emitter type data, constructors
//! and init, model/emitter state updates, rendering, bone lookup and reset.
//!
//! The effect's fields (bone indices, emitter slots, model, rider, FE rider, spray flag) are the
//! typed `AttachedEmitterFx` (the constructors adopt it; the other functions go through
//! `read_attached_fx`/`with_attached_fx`); the vtable word `+0xa4` and the global type-data
//! pointers stay raw. A bone index or emitter slot past its array halts. Calls into
//! code that is still register-level stay whole-64-bit `call_full` calls by address (same-unit
//! calls included), so the call logs match the generated bodies'.
//!
//! Floats: scalar FPU arithmetic (`minSpeed * 27.77`, pulse phase, offsets, scaling and their
//! comparisons) uses [`FpuF32`] in the old operation order; the vector work (speed length, bone
//! matrix transform, velocity and direction combination and vector adds) uses [`VuF32`]/[`Vec4`]
//! in the old VU0 FMAC order. The random seed arithmetic is exact 32-bit integer arithmetic.
//! `AttachedEmitterFX_Update` lends a typed-owned stack pair (position at `+0`, velocity at `+0x10`)
//! read-only to one `DynamicEmitter_Spawn` call (Rule 4 bridge). The rider's velocity is the typed
//! `Rider::velocity` when its virtual getter answers `&rider.velocity` (a window otherwise); the
//! rider's `cBeing` vtable word (`+0x6c0`) stays a guest word.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, volatile FPU/VU0 register leftovers, and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due). Kernel services: none. Held out of `TYPED`: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneMatrix, MODEL_SKEL, skel_matrix};
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::{AttachedEmitterFx, read_attached_fx, read_rider, with_attached_fx};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const ATTACHED_EMITTER_FX_LOAD_TYPE_DATA: u32 = 0x002f_17d0;
const ATTACHED_EMITTER_FX_INIT: u32 = 0x002f_18d8;
const ATTACHED_EMITTER_FX_RESET: u32 = 0x002f_1a00;
const ATTACHED_EMITTER_FX_FIND_BONES: u32 = 0x002f_22c8;
const NOISE_FRACTAL1D: u32 = 0x002d_1928;
const DYNAMIC_EMITTER_SPAWN: u32 = 0x0037_10d0;
const OPERATOR_DELETE: u32 = 0x0031_7e98;
const RIDER_MODEL_FIND_BONE: u32 = 0x0031_0c48;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// The vtable word of `AttachedEmitterFX` (the other fields are typed: [`AttachedEmitterFx`]).
const FX_VTABLE: u32 = 0xa4;
const FX_VTABLE_VALUE: u32 = 0x0048_81d0;

/// `AttachedEmitterFX_Render`: info visibility fields and levels.
const INFO_LEVEL: u32 = 0xc2c;
const INFO_VISIBLE: u32 = 0xcc8;
const RENDER_LEVEL_NO_INFO: u64 = 7;
const RENDER_LEVEL_NEGATIVE: u64 = 0x16;

/// `DynamicEmitter` fields the update reads.
const EM_POINT: u32 = 0x200;
const EM_FLAG: u32 = 0x204;
const EM_PHASE: u32 = 0x208;
const EM_DESC: u32 = 0x20c;
const EM_VTABLE: u32 = 0x1f8;
const EM_DTOR_SLOT: u32 = 0x20;

/// `DynamicEmitter`/`Rider` fields used by the rider queries.
const RIDER_INTERFACE: u32 = 0x6c0;
/// `cRider::velocity` (`Rider::velocity`): what the rider's velocity getter answers in the game.
const RIDER_VELOCITY: u32 = 0x1e0;
const UPDATE_ENTRY: u32 = 0x002f_1a08;
const DESTROY_EMITTER_ENTRY: u32 = 0x002f_2218;

/// `AttachedEmitterTypeData` descriptor fields.
const DESC_MIN_SPEED: u32 = 0xfc;
const DESC_MAX_SPEED: u32 = 0x100;
const DESC_CHANCE: u32 = 0x104;
const DESC_PULSE: u32 = 0x108;
const DESC_PULSE_RATE: u32 = 0x10c;
const DESC_VEL_SCALE: u32 = 0xd8;
const DESC_NRM_SCALE: u32 = 0xdc;
const DESC_NRM_SPEED_SCALE: u32 = 0xe0;
const DESC_OFF_X: u32 = 0xe4;
const DESC_OFF_Y: u32 = 0xe8;
const DESC_OFF_Z: u32 = 0xec;
const DESC_DIR_X: u32 = 0xf0;
const DESC_DIR_Y: u32 = 0xf4;
const DESC_DIR_Z: u32 = 0xf8;

/// `gp`-relative game constants and the global random seed.
const GP_SPEED_WINDOW_SCALE: u32 = 0x3928;
const GP_CHANCE_LIMIT: u32 = 0x392c;
const GP_PULSE_TICK: u32 = 0x3924;
const GP_UPDATE_STEP: u32 = 0x3920;
const GP_IDLE_STEP: u32 = 0x391c;
const GP_RAND_SEED: u32 = 0xa0c;
const GP_TYPE_DATA_ARRAY: u32 = 0xac0;
const GP_TYPE_DATA_COUNT: u32 = 0xac4;

/// The global random seed constants (`1.0 | seed & 0x7fffff`, `seed = seed * 0x18fcd + 0xe9507c`).
const RAND_MUL: u32 = 0x0001_8fcd;
const RAND_ADD: u32 = 0x00e9_507c;
const RAND_MASK: u32 = 0x007f_ffff;
const FLOAT_ONE_BITS: u32 = 0x3f80_0000;

/// The zero vector with `w = 1` (`0x500000 - 0xee0`).
const ORIGIN: u32 = 0x004f_f120;

/// The 26 bone names `AttachedEmitterFX_FindBones` looks up: `(skeleton, name)`.
const BONE_NAMES: [(u64, u32); 26] = [
    (0, 0x004a_3bb8),
    (0, 0x004a_3b08),
    (0, 0x0048_7a58),
    (0, 0x0048_7a48),
    (0, 0x0048_7a38),
    (0, 0x004a_3b00),
    (0, 0x0048_7a68),
    (0, 0x0048_7a88),
    (0, 0x0048_7a98),
    (0, 0x0048_7aa8),
    (0, 0x0048_7ab8),
    (0, 0x0048_7ac8),
    (0, 0x0048_7ad8),
    (0, 0x0048_7ae8),
    (0, 0x0048_7af8),
    (0, 0x0048_7a78),
    (0, 0x0048_7a18),
    (0, 0x0048_79d8),
    (0, 0x0048_79e8),
    (0, 0x0048_7a28),
    (0, 0x0048_79f8),
    (0, 0x0048_7a08),
    (1, 0x0048_7cc8),
    (1, 0x0048_7cc8),
    (1, 0x0048_7cc8),
    (1, 0x0048_7cc8),
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp32(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// The next random float seed bits: `((seed * 0x18fcd + 0xe9507c) & 0x7fffff) | 1.0f`.
#[inline]
fn rand_next(seed: u32) -> u32 {
    let product = (seed as i32).wrapping_mul(RAND_MUL as i32) as u32;
    (product.wrapping_add(RAND_ADD) & RAND_MASK) | FLOAT_ONE_BITS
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

/// `vf = v * scalar` as a VU multiply (all four lanes).
fn vscale(v: Vec4, s: VuF32) -> Vec4 {
    Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    }
}

/// `a + b` as a VU add (all four lanes, in operand order).
fn vadd(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

/// Row `row` of a bone matrix as a vector.
fn matrix_row(m: &BoneMatrix, row: usize) -> Vec4 {
    Vec4 {
        x: VuF32(m[4 * row]),
        y: VuF32(m[4 * row + 1]),
        z: VuF32(m[4 * row + 2]),
        w: VuF32(m[4 * row + 3]),
    }
}

/// The matrix of bone `index` in the model's `SkelMatrices`; a missing array or a bone past it
/// halts and gives zeros.
fn bone_matrix(c: &mut Cpu, model: u32, index: u32) -> BoneMatrix {
    match skel_matrix(c, model, MODEL_SKEL, index) {
        Some(m) => m,
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_ENTRY,
                "AttachedEmitterFX_Update: skeleton array missing or bone past its block",
            );
            [0; 16]
        }
    }
}

/// `fx->mBoneIndices[point]` (`-1` kept as `0xffff_ffff`); a point past the 26 entries halts.
fn bone_index(c: &mut Cpu, fx: u32, point: u32) -> Option<u32> {
    let index = read_attached_fx(c, fx, |f| {
        f.bone_indices.get(point as usize).map(|&i| i as u32)
    });
    if index.is_none() {
        (c.hooks.fatal)(
            c,
            UPDATE_ENTRY,
            "AttachedEmitterFX: emitter attachment point past the 26 bone indices",
        );
    }
    index
}

/// The bone matrix rows of bone `index` (`model->bones[indices[emitter->point]]`), with row 3 replaced
/// by the quad read from [`ORIGIN`] (the old `CopyMat` + origin-row store).
fn bone_matrix_rows(c: &mut Cpu, model: u32, index: u32) -> [Vec4; 4] {
    let m = bone_matrix(c, model, index);
    let origin_row = Vec4::from_bits(c.bus.read128(ORIGIN));
    [
        matrix_row(&m, 0),
        matrix_row(&m, 1),
        matrix_row(&m, 2),
        origin_row,
    ]
}

/// `v' = row0 * v.x + row1 * v.y + row2 * v.z + row3 * v.w` in the old VU FMAC order
/// (`mula`, `madda`, `madda`, `madd`).
fn transform_vec(rows: &[Vec4; 4], v: Vec4) -> Vec4 {
    let acc = Vec4 {
        x: rows[0].x * v.x,
        y: rows[0].y * v.x,
        z: rows[0].z * v.x,
        w: rows[0].w * v.x,
    };
    let acc = Vec4 {
        x: VuF32::madd(acc.x, rows[1].x, v.y),
        y: VuF32::madd(acc.y, rows[1].y, v.y),
        z: VuF32::madd(acc.z, rows[1].z, v.y),
        w: VuF32::madd(acc.w, rows[1].w, v.y),
    };
    let acc = Vec4 {
        x: VuF32::madd(acc.x, rows[2].x, v.z),
        y: VuF32::madd(acc.y, rows[2].y, v.z),
        z: VuF32::madd(acc.z, rows[2].z, v.z),
        w: VuF32::madd(acc.w, rows[2].w, v.z),
    };
    Vec4 {
        x: VuF32::madd(acc.x, rows[3].x, v.w),
        y: VuF32::madd(acc.y, rows[3].y, v.w),
        z: VuF32::madd(acc.z, rows[3].z, v.w),
        w: VuF32::madd(acc.w, rows[3].w, v.w),
    }
}

// --- AttachedEmitterFX_FreeTypeData (0x2f1810). -----------------------------------------------

/// `void AttachedEmitterFX_FreeTypeData(void)` (0x2f1810): run the two type-data shutdown hooks;
/// if the global type-data array is present, free it; clear the global.
pub fn attached_emitter_fx_free_type_data(c: &mut Cpu) -> R<()> {
    let _ = crate::worldlightman_7::call_attached_emitter_type_data_free_part1(c)?;
    let _ = crate::worldlightman_7::call_attached_emitter_type_data_free_part2(c)?;
    let gp = gp32(c);
    let data = c.lw(gp.wrapping_add(GP_TYPE_DATA_ARRAY));
    if data != 0 {
        let _ = call_full(c, OPERATOR_DELETE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(gp.wrapping_add(GP_TYPE_DATA_ARRAY), 0);
    Ok(())
}

// --- AttachedEmitterFX_ctor (0x2f1850). --------------------------------------------------------

/// `AttachedEmitterFX* AttachedEmitterFX_ctor(AttachedEmitterFX* this, void* type)` (0x2f1850):
/// clear model and info fields, install the vtable, store the low 32 bits of `type` at `+0x98`,
/// run `AttachedEmitterFX_Init` with the whole incoming `this`, and return the whole `this`.
pub fn attached_emitter_fx_ctor(c: &mut Cpu, this_full: u64, type_full: u64) -> R<u64> {
    let this = this_full as u32;
    let fx = c.object::<AttachedEmitterFx>(this);
    fx.model = 0;
    fx.fe_rider = 0;
    fx.rider = type_full as u32;
    c.sw(this.wrapping_add(FX_VTABLE), FX_VTABLE_VALUE as u64);
    let _ = call_full(
        c,
        ATTACHED_EMITTER_FX_INIT,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- AttachedEmitterFX_ctor_2 (0x2f1890). ------------------------------------------------------

/// `AttachedEmitterFX* AttachedEmitterFX_ctor_2(AttachedEmitterFX* this, int index, void* type)`
/// (0x2f1890): clear model and rider fields, install the vtable, store the low 32 bits of `index`
/// at `+0x9c`, run `Init` with the whole incoming `this` and `Reset` with the whole `this`, and
/// return the whole `this`.
pub fn attached_emitter_fx_ctor_2(c: &mut Cpu, this_full: u64, index_full: u64) -> R<u64> {
    let this = this_full as u32;
    let fx = c.object::<AttachedEmitterFx>(this);
    fx.model = 0;
    fx.rider = 0;
    fx.fe_rider = index_full as u32;
    c.sw(this.wrapping_add(FX_VTABLE), FX_VTABLE_VALUE as u64);
    let _ = call_full(
        c,
        ATTACHED_EMITTER_FX_INIT,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        ATTACHED_EMITTER_FX_RESET,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- AttachedEmitterFX_Init (0x2f18d8). --------------------------------------------------------

/// `void AttachedEmitterFX_Init(AttachedEmitterFX* this)` (0x2f18d8): load the global type data
/// when absent, bump its reference count, and clear the ten emitter slots at `+0x90` down to
/// `+0x6c`.
pub fn attached_emitter_fx_init(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let loaded = c.lw(gp32(c).wrapping_add(GP_TYPE_DATA_COUNT));
    if loaded == 0 {
        let _ = call_full(
            c,
            ATTACHED_EMITTER_FX_LOAD_TYPE_DATA,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let gp = gp32(c);
    let count = c.lw(gp.wrapping_add(GP_TYPE_DATA_COUNT));
    let next = sx((count as u32).wrapping_add(1));
    c.sw(gp.wrapping_add(GP_TYPE_DATA_COUNT), next);
    with_attached_fx(c, this, |f| f.emitters = [0; 10]);
    Ok(())
}

// --- AttachedEmitterFX_SetModel (0x2f19f0). ----------------------------------------------------

/// `void AttachedEmitterFX_SetModel(AttachedEmitterFX* this, void* model)` (0x2f19f0): store the
/// low 32 bits of `model` at `+0x94` and clear the bones-found flag at `+0`.
pub fn attached_emitter_fx_set_model(c: &mut Cpu, this: u32, model: u32) {
    with_attached_fx(c, this, |f| {
        f.model = model;
        f.bones_looked_up = 0;
    });
}

// --- AttachedEmitterFX_Update (0x2f1a08). ------------------------------------------------------

/// `AttachedEmitterFX_Update` body for one non-null emitter slot.
#[allow(clippy::too_many_arguments)]
fn attached_emitter_fx_update_one(
    c: &mut Cpu,
    fx: u32,
    slot: usize,
    mut em: u32,
    vel: Vec4,
    nrm: Vec4,
    speed: FpuF32,
    chance_limit: FpuF32,
) -> R<()> {
    let flag = c.lw(em.wrapping_add(EM_FLAG));
    let desc = c.lw(em.wrapping_add(EM_DESC)) as u32;
    let mut emit = false;

    if flag == 0 {
        let scale = FpuF32(c.bus.read32(gp32(c).wrapping_sub(GP_SPEED_WINDOW_SCALE)));
        let min_speed = FpuF32(c.bus.read32(desc.wrapping_add(DESC_MIN_SPEED))) * scale;
        if min_speed.le(speed) {
            let max_speed = FpuF32(c.bus.read32(desc.wrapping_add(DESC_MAX_SPEED))) * scale;
            if speed.le(max_speed) {
                emit = true;
            }
        }
    }

    let chance = FpuF32(c.bus.read32(desc.wrapping_add(DESC_CHANCE)));
    if chance.lt(chance_limit) {
        let gp = gp32(c);
        let seed = c.lw(gp.wrapping_add(GP_RAND_SEED)) as u32;
        let next = rand_next(seed);
        c.sw(gp.wrapping_add(GP_RAND_SEED), next as u64);
        let random = FpuF32(next) - FpuF32::ONE;
        if chance.lt(random) {
            emit = false;
        }
    }

    let pulse = FpuF32(c.bus.read32(desc.wrapping_add(DESC_PULSE)));
    if pulse.lt(chance_limit) {
        let rate = FpuF32(c.bus.read32(desc.wrapping_add(DESC_PULSE_RATE)));
        let tick = FpuF32(c.bus.read32(gp32(c).wrapping_sub(GP_PULSE_TICK)));
        let step = rate * tick;
        let phase_at = em.wrapping_add(EM_PHASE);
        let phase = FpuF32(c.bus.read32(phase_at)) + step;
        c.bus.write32(phase_at, phase.0);
        let phase_now = FpuF32(c.bus.read32(em.wrapping_add(EM_PHASE)));
        let four = FpuF32(0x4080_0000);
        if four.le(phase_now) {
            let wrapped = phase_now - four;
            c.bus.write32(em.wrapping_add(EM_PHASE), wrapped.0);
        }
        let phase_bits = c.bus.read32(em.wrapping_add(EM_PHASE));
        c.f[12] = phase_bits;
        let _ = gcall(c, NOISE_FRACTAL1D, [3])?;
        let noise_plus_one = FpuF32(c.f[0]) + FpuF32::ONE;
        let pulse_after = FpuF32(c.bus.read32(desc.wrapping_add(DESC_PULSE)));
        let threshold = noise_plus_one * FpuF32(0x3f00_0000);
        if pulse_after.lt(threshold) {
            emit = false;
        }
    }
    em = read_attached_fx(c, fx, |f| f.emitters[slot]);

    let model = read_attached_fx(c, fx, |f| f.model);
    let point = c.lw(em.wrapping_add(EM_POINT)) as u32;
    let Some(index) = bone_index(c, fx, point) else {
        return Ok(());
    };
    let matrix = bone_matrix(c, model, index);
    let mut pos = matrix_row(&matrix, 3);

    let mut off_x = FpuF32(c.bus.read32(desc.wrapping_add(DESC_OFF_X)));
    let off_y = FpuF32(c.bus.read32(desc.wrapping_add(DESC_OFF_Y)));
    let mut off_z = FpuF32(c.bus.read32(desc.wrapping_add(DESC_OFF_Z)));
    let off_w = FpuF32::ONE;

    if point == 0x19 {
        let gp = gp32(c);
        let old_seed = c.lw(gp.wrapping_add(GP_RAND_SEED)) as u32;
        with_attached_fx(c, fx, |f| f.disable_snow_trail_spray = 1);
        let first = rand_next(old_seed);
        let second = rand_next(first);
        c.sw(gp.wrapping_add(GP_RAND_SEED), first as u64);
        c.sw(gp.wrapping_add(GP_RAND_SEED), second as u64);
        let rand1 = FpuF32(first) - FpuF32::ONE;
        let rand2 = FpuF32(second) - FpuF32::ONE;
        let rx = (rand1 * FpuF32(0x432a_0000)) + FpuF32(0xc2aa_0000);
        let rz = (rand2 * FpuF32(0x41e0_0000)) + FpuF32(0xc160_0000);
        off_x = off_x + rx;
        off_z = off_z + rz;
    } else if point == 0x17 {
        off_x = off_x + FpuF32(0x4296_0000);
    } else if point == 0x18 {
        off_x = off_x - FpuF32(0x4296_0000);
    }

    let scale = read_model(c, model, |m| m.scale);
    let (scale_x, scale_y, scale_z) = (
        FpuF32(scale[0].to_bits()),
        FpuF32(scale[1].to_bits()),
        FpuF32(scale[2].to_bits()),
    );
    let off_x = off_x * scale_x;
    let off_y = off_y * scale_y;
    let off_z = off_z * scale_z;
    let zero = FpuF32::ZERO;
    let mut transform = true;
    if off_x.eq_s(zero) && off_y.eq_s(zero) {
        transform = !off_z.eq_s(zero);
    }
    if transform {
        let rows = bone_matrix_rows(c, model, index);
        let off = Vec4 {
            x: VuF32(off_x.0),
            y: VuF32(off_y.0),
            z: VuF32(off_z.0),
            w: VuF32(off_w.0),
        };
        let moved = transform_vec(&rows, off);
        pos = vadd(pos, moved);
    }

    if !emit {
        let gp = gp32(c);
        // Real boundary: the spawn reads the position through `a1`.
        lend(c, 0x10, |c, base| -> R<()> {
            c.bus.write128(base, pos.to_bits());
            c.f[12] = c.bus.read32(gp.wrapping_sub(GP_IDLE_STEP));
            let _ = gcall(c, DYNAMIC_EMITTER_SPAWN, [em, base])?;
            Ok(())
        })
    } else {
        let d8 = VuF32(c.bus.read32(desc.wrapping_add(DESC_VEL_SCALE)));
        let dc = VuF32(c.bus.read32(desc.wrapping_add(DESC_NRM_SCALE)));
        let e0 = VuF32(c.bus.read32(desc.wrapping_add(DESC_NRM_SPEED_SCALE)));
        let sum = vadd(vscale(vel, d8), vscale(nrm, dc));
        let scaled = vscale(vscale(nrm, e0), VuF32(speed.0));
        let mut emit_vel = vadd(sum, scaled);
        let dir_x = FpuF32(c.bus.read32(desc.wrapping_add(DESC_DIR_X)));
        let dir_y = FpuF32(c.bus.read32(desc.wrapping_add(DESC_DIR_Y)));
        let dir_z = FpuF32(c.bus.read32(desc.wrapping_add(DESC_DIR_Z)));
        let turn = !(dir_x.eq_s(zero) && dir_y.eq_s(zero) && dir_z.eq_s(zero));
        if turn {
            let rows = bone_matrix_rows(c, model, index);
            let dir = Vec4 {
                x: VuF32(dir_x.0),
                y: VuF32(dir_y.0),
                z: VuF32(dir_z.0),
                w: VuF32(FLOAT_ONE_BITS),
            };
            let turned = transform_vec(&rows, dir);
            emit_vel = vadd(emit_vel, turned);
        }
        let gp = gp32(c);
        // Real boundary: the spawn reads the position and the velocity through `a1` / `a2`.
        lend(c, 0x20, |c, base| -> R<()> {
            c.bus.write128(base, pos.to_bits());
            c.bus.write128(base + 0x10, emit_vel.to_bits());
            c.f[12] = c.bus.read32(gp.wrapping_sub(GP_UPDATE_STEP));
            let _ = gcall(c, DYNAMIC_EMITTER_SPAWN, [em, base, base + 0x10, 1])?;
            Ok(())
        })
    }
}

/// `void AttachedEmitterFX_Update(AttachedEmitterFX* fx)` (0x2f1a08): look up the attachment bones
/// once, read the rider velocity (virtual `+0x6c0` slot 2) and ground normal, then decide for each
/// of the ten emitters whether it fires (speed window, chance roll, pulse noise), place it at its
/// bone plus the descriptor offset, and spawn it with or without velocity.
pub fn attached_emitter_fx_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let fx = this_full as u32;
    if read_attached_fx(c, fx, |f| f.bones_looked_up) == 0 {
        let _ = call_full(
            c,
            ATTACHED_EMITTER_FX_FIND_BONES,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let mut vel = Vec4::from_bits(c.bus.read128(ORIGIN));
    let rider = with_attached_fx(c, fx, |f| {
        f.disable_snow_trail_spray = 0;
        f.rider
    });
    let mut nrm = Vec4 {
        x: VuF32::ZERO,
        y: VuF32::ZERO,
        z: VuF32::ONE,
        w: VuF32::ONE,
    };
    if rider != 0 {
        let interface = rider.wrapping_add(RIDER_INTERFACE);
        let vt = c.lw(interface) as u32;
        let delta = c.lh(vt.wrapping_add(0x10)) as u32;
        let target = c.lw(vt.wrapping_add(0x14)) as u32;
        let this_arg = interface.wrapping_add(delta);
        let pointer = call_full(c, target, [sx(this_arg), sx(interface), 0, 0, 0, 0, 0, 0])?;
        let at = pointer as u32;
        // The game's getter answers `&rider.velocity`: the typed field. Any other answer is
        // read through a window.
        vel = if at == rider.wrapping_add(RIDER_VELOCITY) {
            Vec4::from_f32s(read_rider(c, rider, |r| r.velocity))
        } else {
            c.peek_at(&[at], |c| Vec4::from_bits(c.bus.read128(at)))
        };
        nrm = Vec4::from_f32s(read_rider(c, rider, |r| r.ground_normal));
    }

    let sq = Vec4 {
        x: vel.x * vel.x,
        y: vel.y * vel.y,
        z: vel.z * vel.z,
        w: vel.w * vel.w,
    };
    let acc = sq.x + sq.y;
    let acc = VuF32::madd(acc, VuF32::ONE, sq.z);
    let len_sq = VuF32::madd(acc, VuF32::ONE, sq.w);
    let speed = FpuF32(VuF32::sqrt(len_sq).0);
    let chance_limit = FpuF32(c.bus.read32(gp32(c).wrapping_sub(GP_CHANCE_LIMIT)));

    for i in 0..10usize {
        let em = read_attached_fx(c, fx, |f| f.emitters[i]);
        if em != 0 {
            attached_emitter_fx_update_one(c, fx, i, em, vel, nrm, speed, chance_limit)?;
        }
    }
    Ok(())
}

// --- AttachedEmitterFX_DestroyEmitter (0x2f2218). ----------------------------------------------

/// `void AttachedEmitterFX_DestroyEmitter(AttachedEmitterFX* this, int index)` (0x2f2218): clear
/// `this->emitters[index]` and, when set, call the emitter's virtual release slot `+0x20` with
/// `this = emitter + delta` and flag `3`.
pub fn attached_emitter_fx_destroy_emitter(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let Some(obj) = read_attached_fx(c, this, |f| f.emitters.get(index as usize).copied()) else {
        (c.hooks.fatal)(
            c,
            DESTROY_EMITTER_ENTRY,
            "AttachedEmitterFX_DestroyEmitter: emitter index past the ten slots",
        );
        return Ok(());
    };
    if obj != 0 {
        let vt = c.lw(obj.wrapping_add(EM_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(EM_DTOR_SLOT)) as u32;
        let target = c.lw(vt.wrapping_add(EM_DTOR_SLOT + 4)) as u32;
        let this_arg = sx(obj.wrapping_add(delta)) as u32;
        let _ = gcall(c, target, [this_arg, 3])?;
    }
    with_attached_fx(c, this, |f| f.emitters[index as usize] = 0);
    Ok(())
}

// --- AttachedEmitterFX_Render (0x2f2088). ------------------------------------------------------

/// `void AttachedEmitterFX_Render(AttachedEmitterFX* fx)` (0x2f2088): draw each used emitter
/// (`DynamicEmitter_Render(emitter, level)`) when the rider or the owner's render info is visible;
/// level is `info->level + 1`, `0x16` when negative, `7` without info.
pub fn attached_emitter_fx_render(c: &mut Cpu, fx: u32) -> R<()> {
    let (emitters, info, rider) = read_attached_fx(c, fx, |f| (f.emitters, f.fe_rider, f.rider));
    for emitter in emitters {
        if emitter != 0 {
            let mut level: u64 = RENDER_LEVEL_NO_INFO;
            if info != 0 {
                let raw = c.lw(info.wrapping_add(INFO_LEVEL)) as i32;
                level = if raw < 0 {
                    RENDER_LEVEL_NEGATIVE
                } else {
                    sx((raw as u32).wrapping_add(1))
                };
            }
            let mut visible = false;
            if rider != 0 {
                visible = read_rider(c, rider, |r| r.is_on_screen) != 0;
            }
            if !visible && info != 0 {
                visible = c.lw(info.wrapping_add(INFO_VISIBLE)) != 0;
            }
            if visible {
                let _ = ssx3_game_render::particle_10::call_dynamic_emitter_render(
                    c,
                    emitter,
                    level as u32,
                )?;
            }
        }
    }
    Ok(())
}

// --- AttachedEmitterFX_LoadTypeData (0x2f17d0). -----------------------------------------------

/// `void AttachedEmitterFX_LoadTypeData(void)` (0x2f17d0): allocate the 5440-byte type-data array,
/// store it at `gp+0xac0`, and run the two fill halves.
pub fn attached_emitter_fx_load_type_data(c: &mut Cpu) -> R<()> {
    let ptr = ssx3_game_mem::allocate::call_operator_new_named_a(c, 0x1540, 0x0048_7c98, 0, 0)?;
    let gp = gp32(c);
    c.sw(gp.wrapping_add(GP_TYPE_DATA_ARRAY), ptr as u64);
    let _ = crate::worldlightman_5::call_attached_emitter_type_data_init_part1(c)?;
    let _ = crate::worldlightman_6::call_attached_emitter_type_data_init_part2(c)?;
    Ok(())
}

// --- AttachedEmitterFX_Reset (0x2f1a00). -------------------------------------------------------

/// `void AttachedEmitterFX_Reset(void* fx)` (0x2f1a00): clear the sparkle/disable flag at `+0xa0`.
pub fn attached_emitter_fx_reset(c: &mut Cpu, fx: u32) {
    with_attached_fx(c, fx, |f| f.disable_snow_trail_spray = 0);
}

// --- AttachedEmitterFX_FindBones (0x2f22c8). ---------------------------------------------------

/// `void AttachedEmitterFX_FindBones(AttachedEmitterFX* self)` (0x2f22c8): look up the 26 bone
/// handles through `RiderModel_FindBone(model, skeleton, name)`, store them at `+4..+0x68`, mark
/// the object ready (`+0 = 1`), and return `1`.
pub fn attached_emitter_fx_find_bones(c: &mut Cpu, this: u32) -> R<u64> {
    for (i, &(skeleton, name)) in BONE_NAMES.iter().enumerate() {
        let model = read_attached_fx(c, this, |f| f.model);
        let handle = call_full(
            c,
            RIDER_MODEL_FIND_BONE,
            [sx(model), skeleton, sx(name), 0, 0, 0, 0, 0],
        )?;
        with_attached_fx(c, this, |f| f.bone_indices[i] = handle as u32 as i32);
    }
    with_attached_fx(c, this, |f| f.bones_looked_up = 1);
    Ok(1)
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

fn a_attached_emitter_fx_free_type_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_free_type_data(c);
    done_void(c, ra, r);
}

fn a_attached_emitter_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_attached_emitter_fx_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_attached_emitter_fx_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_attached_emitter_fx_set_model(c: &mut Cpu) {
    let ra = c.g[RA][0];
    attached_emitter_fx_set_model(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_attached_emitter_fx_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_attached_emitter_fx_destroy_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_destroy_emitter(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_attached_emitter_fx_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_attached_emitter_fx_load_type_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_load_type_data(c);
    done_void(c, ra, r);
}

fn a_attached_emitter_fx_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    attached_emitter_fx_reset(c, arg(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_attached_emitter_fx_find_bones(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = attached_emitter_fx_find_bones(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// AttachedEmitterFX_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_fx_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f1850;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_fx_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let r = attached_emitter_fx_ctor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AttachedEmitterFX_SetModel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_fx_set_model(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f19f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_fx_set_model)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        attached_emitter_fx_set_model(c, x0, x1);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AttachedEmitterFX_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_fx_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f1a00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_fx_reset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        attached_emitter_fx_reset(c, x0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_1810,
        a_attached_emitter_fx_free_type_data,
        "AttachedEmitterFX_FreeTypeData",
    ),
    (
        0x002f_1850,
        a_attached_emitter_fx_ctor,
        "AttachedEmitterFX_ctor",
    ),
    (
        0x002f_1890,
        a_attached_emitter_fx_ctor_2,
        "AttachedEmitterFX_ctor_2",
    ),
    (
        0x002f_18d8,
        a_attached_emitter_fx_init,
        "AttachedEmitterFX_Init",
    ),
    (
        0x002f_19f0,
        a_attached_emitter_fx_set_model,
        "AttachedEmitterFX_SetModel",
    ),
    (
        0x002f_1a08,
        a_attached_emitter_fx_update,
        "AttachedEmitterFX_Update",
    ),
    (
        0x002f_2218,
        a_attached_emitter_fx_destroy_emitter,
        "AttachedEmitterFX_DestroyEmitter",
    ),
    (
        0x002f_2088,
        a_attached_emitter_fx_render,
        "AttachedEmitterFX_Render",
    ),
    (
        0x002f_17d0,
        a_attached_emitter_fx_load_type_data,
        "AttachedEmitterFX_LoadTypeData",
    ),
    (
        0x002f_1a00,
        a_attached_emitter_fx_reset,
        "AttachedEmitterFX_Reset",
    ),
    (
        0x002f_22c8,
        a_attached_emitter_fx_find_bones,
        "AttachedEmitterFX_FindBones",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_game_base::race::Rider;

    const MODEL_SCALE: u32 = 0x140;

    // The offsets of the effect's typed fields, to fill the block.
    const FX_BONES_FOUND: u32 = 0x00;
    const FX_BONES: u32 = 0x04;
    const FX_EMITTERS: u32 = 0x6c;
    const FX_MODEL: u32 = 0x94;
    const FX_RIDER: u32 = 0x98;
    const FX_INFO: u32 = 0x9c;

    // The offsets of typed fields, to fill the block.
    const RIDER_VISIBLE: u32 = 0xb18;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `attachedemitterfx`).
    const GATE: u32 = DATA + 0x3ca0;
    const MAGIC: u32 = 0x5e27_0002;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    /// The velocity getter fake's answer: `RIDER + 0x1e0` or (anything else) `VEL_QUAD`.
    const VEL_ANSWER: u32 = FIX + 0x110;
    const BONE_COUNTER: u32 = FIX + 0x200;
    const JOURNAL_COUNT: u32 = FIX + 0x300;
    const JOURNAL_START: u32 = FIX + 0x320;
    const THIS: u32 = FIX + 0x1000;
    const MODEL: u32 = FIX + 0x2000;
    const BONES: u32 = FIX + 0x3000;
    const RIDER: u32 = FIX + 0x4000;
    const RIDER_VT: u32 = FIX + 0x4200;
    const RIDER_GROUND_NORMAL: u32 = 0x370;
    const VEL_QUAD: u32 = FIX + 0x4300;
    const EM_BASE: u32 = FIX + 0x5000;
    const DESC_BASE: u32 = FIX + 0x8000;
    const ALLOC_RESULT: u32 = FIX + 0x20_000;

    fn em(k: u32) -> u32 {
        EM_BASE + 0x400 * k
    }

    fn desc(k: u32) -> u32 {
        DESC_BASE + 0x200 * k
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putf(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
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

    fn delta_for(seed: u32, r: &mut Rng) -> u32 {
        let d: i16 = match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        };
        d as u16 as u32
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! simple_fake {
        ($name:ident, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    simple_fake!(
        fake_free_part1,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    simple_fake!(
        fake_free_part2,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    simple_fake!(fake_mem_free, ssx3_game_base::difftest::fakes::deleted_body);
    simple_fake!(fake_init, ssx3_game_base::difftest::fakes::deleted_body);
    simple_fake!(fake_reset, ssx3_game_base::difftest::fakes::deleted_body);
    simple_fake!(
        fake_find_bones,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    simple_fake!(
        fake_render_emitter,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    simple_fake!(
        fake_init_part1,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    simple_fake!(
        fake_init_part2,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    fn fake_load_type_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_load_type_data));
        }
        let patch = c.bus.read32(CFG);
        if patch != u32::MAX {
            let gp = c.g[GP][0] as u32;
            c.bus.write32(gp.wrapping_add(GP_TYPE_DATA_COUNT), patch);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_alloc));
        }
        c.g[V0][0] = ALLOC_RESULT as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_noise(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_noise));
        }
        let phase_bits = c.f[12] as u32;
        c.f[0] = if phase_bits & 1 != 0 {
            0x3f80_0000
        } else {
            0x0000_0000
        };
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_virtual_velocity(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_virtual_velocity));
        }
        // The fixture picks the rider's own velocity (the game's getter) or a separate vector.
        let at = match c.bus.read32(VEL_ANSWER) {
            a if a == RIDER + 0x1e0 => a,
            _ => VEL_QUAD,
        };
        c.g[V0][0] = 0xdead_beef_0000_0000 | at as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bone_lookup(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_bone_lookup));
        }
        let n = c.bus.read32(BONE_COUNTER);
        c.bus.write32(BONE_COUNTER, n.wrapping_add(1));
        let h = fakes::mix(n as u64 ^ 0x0031_0c48);
        c.g[V0][0] = 0xdead_beef_0000_0000 | (h as u32 as u64);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spawn(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_spawn));
        }
        let n = c.bus.read32(JOURNAL_COUNT);
        let at = JOURNAL_START + 0x40 * n;
        c.bus.write32(JOURNAL_COUNT, n.wrapping_add(1));
        c.bus.write64(at, c.g[A0][0]);
        c.bus.write64(at + 8, c.g[A3][0]);
        c.bus.write32(at + 0x10, c.f[12]);
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let pos = c.bus.read128(a1);
        for j in 0..4u32 {
            c.bus.write32(at + 0x18 + 4 * j, (pos >> (32 * j)) as u32);
        }
        if c.g[A3][0] != 0 {
            let vel = c.bus.read128(a2);
            for j in 0..4u32 {
                c.bus.write32(at + 0x28 + 4 * j, (vel >> (32 * j)) as u32);
            }
        } else {
            for j in 0..4u32 {
                c.bus.write32(at + 0x28 + 4 * j, 0);
            }
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_hooks() {
        hook(0x002f_8ff8, fake_free_part1, prev_cell(fake_free_part1));
        hook(0x002f_a5f8, fake_free_part2, prev_cell(fake_free_part2));
        hook(0x0031_7e98, fake_mem_free, prev_cell(fake_mem_free));
        hook(0x002f_18d8, fake_init, prev_cell(fake_init));
        hook(0x002f_1a00, fake_reset, prev_cell(fake_reset));
        hook(
            0x002f_17d0,
            fake_load_type_data,
            prev_cell(fake_load_type_data),
        );
        hook(0x002f_22c8, fake_find_bones, prev_cell(fake_find_bones));
        hook(0x002d_1928, fake_noise, prev_cell(fake_noise));
        hook(0x0037_10d0, fake_spawn, prev_cell(fake_spawn));
        hook(
            0x0037_1380,
            fake_render_emitter,
            prev_cell(fake_render_emitter),
        );
        hook(0x0031_0c48, fake_bone_lookup, prev_cell(fake_bone_lookup));
        hook(0x0031_7e30, fake_alloc, prev_cell(fake_alloc));
        hook(0x002f_83b0, fake_init_part1, prev_cell(fake_init_part1));
        hook(0x002f_9838, fake_init_part2, prev_cell(fake_init_part2));
        hook(
            0x002f_19f0,
            fake_virtual_velocity,
            prev_cell(fake_virtual_velocity),
        );
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write32(BONE_COUNTER, 0);
        c.bus.write32(JOURNAL_COUNT, 0);
        r
    }

    // --- AttachedEmitterFX_FreeTypeData. -------------------------------------------------------
    // Branches: type-data array null (calls the two shutdown hooks only) vs non-null (also frees
    // it); the array pointer is cleared in both.

    fn new_free_type_data(c: &mut Cpu) {
        a_attached_emitter_fx_free_type_data(c);
    }

    #[test]
    fn attached_emitter_fx_free_type_data_boundary() {
        arm_hooks();
        fakes::boundary(new_free_type_data, 48, &|c, seed| {
            c.pc = 0x002f_1810;
            let _r = prepare(c, seed, 0x2f18_1000);
            let data = if seed % 2 == 0 { 0 } else { FIX + 0x1000 };
            put32(c, GAME_GP + GP_TYPE_DATA_ARRAY, data);
        });
    }

    // --- AttachedEmitterFX_ctor. ---------------------------------------------------------------
    // Branches: none; checks the vtable/field stores, the low-32 store of the whole 64-bit type
    // argument, the whole incoming this passed to Init, and the whole 64-bit return.

    fn new_ctor(c: &mut Cpu) {
        a_attached_emitter_fx_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn attached_emitter_fx_ctor_boundary() {
        arm_hooks();
        fakes::boundary(new_ctor, 48, &|c, seed| {
            c.pc = 0x002f_1850;
            let mut r = prepare(c, seed, 0x2f18_5000);
            for i in 0..0x120 / 4 {
                put32(c, THIS + 4 * i, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_ctor_2. -------------------------------------------------------------
    // Branches: none; checks the vtable/field stores, the low-32 store of index, the whole this
    // passed to both Init and Reset, and the whole 64-bit return.

    fn new_ctor_2(c: &mut Cpu) {
        a_attached_emitter_fx_ctor_2(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn attached_emitter_fx_ctor_2_boundary() {
        arm_hooks();
        fakes::boundary(new_ctor_2, 48, &|c, seed| {
            c.pc = 0x002f_1890;
            let mut r = prepare(c, seed, 0x2f18_9000);
            for i in 0..0x120 / 4 {
                put32(c, THIS + 4 * i, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_Init. ---------------------------------------------------------------
    // Branches: global type-data count zero (calls LoadTypeData with the whole incoming this) vs
    // non-zero (skips it), then increments the count (re-read after the call; the fake can patch
    // it) and clears the ten emitter slots at +0x90..+0x6c. Event back-edges are never due in the
    // 60 Hz fixtures.

    fn new_init(c: &mut Cpu) {
        a_attached_emitter_fx_init(c);
    }

    #[test]
    fn attached_emitter_fx_init_boundary() {
        arm_hooks();
        fakes::boundary(new_init, 60, &|c, seed| {
            c.pc = 0x002f_18d8;
            let mut r = prepare(c, seed, 0x2f18_d800);
            for i in 0..0x140 / 4 {
                put32(c, THIS + 4 * i, r.next_u32());
            }
            let load = seed % 2 == 0;
            put32(
                c,
                GAME_GP + GP_TYPE_DATA_COUNT,
                if load { 0 } else { (r.next_u32() % 96) + 1 },
            );
            put32(c, CFG, if seed % 4 == 0 { 5 } else { u32::MAX });
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_SetModel. -----------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; stores the low
    // 32 bits of a whole 64-bit model pointer and clears the flag word.

    #[test]
    fn attached_emitter_fx_set_model_boundary() {
        arm_hooks();
        fakes::boundary_mapped(
            a_attached_emitter_fx_set_model,
            32,
            &|c, seed| {
                c.pc = 0x002f_19f0;
                let mut r = prepare(c, seed, 0x2f19_f000);
                for i in 0..0x110 / 4 {
                    put32(c, THIS + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AttachedEmitterFX_Update. -------------------------------------------------------------
    // Branches reached across the 120 seeds (each seed configures ten emitters with cycling
    // patterns): bones_found 0 (FindBones) vs 1; rider null (origin velocity/default normal) vs
    // present (virtual slot call with signed delta and whole a1, rider ground normal); emitter
    // slot null vs used; stopped flag set vs clear; speed window min-fail, max-fail and pass;
    // chance >= limit (skip), chance < limit with chance < randf (clears) and chance >= randf;
    // pulse >= limit (skip), pulse < limit with wrap and no wrap, Noise_Fractal1D call, pulse
    // threshold clears vs keeps; attachment points 0x19 (random offset, SPARKLED set), 0x17,
    // 0x18 and other; model scale zero (transform skipped) and non-zero with offset patterns
    // x != 0, x == 0 y != 0, x == y == 0 z != 0 and all zero; idle spawn (a2 = a3 = 0) and fire
    // spawn (emit velocity, direction all zero skipped vs any nonzero transformed) with the
    // quads journaled by the spawn fake. Seeds with no point 0x19 leave SPARKLED cleared. Event
    // back-edges are never due in the 60 Hz fixtures.

    fn new_update(c: &mut Cpu) {
        a_attached_emitter_fx_update(c);
    }

    #[test]
    fn attached_emitter_fx_update_boundary() {
        arm_hooks();
        fakes::boundary(new_update, 120, &|c, seed| {
            c.pc = 0x002f_1a08;
            let mut r = prepare(c, seed, 0x2f1a_0800);
            putf(c, GAME_GP - GP_SPEED_WINDOW_SCALE, 27.777_778);
            putf(c, GAME_GP - GP_CHANCE_LIMIT, 0.99);
            putf(c, GAME_GP - GP_PULSE_TICK, 1.0 / 60.0);
            putf(c, GAME_GP - GP_UPDATE_STEP, 1.0 / 60.0);
            putf(c, GAME_GP - GP_IDLE_STEP, 1.0 / 60.0);
            put32(c, GAME_GP + GP_RAND_SEED, seed.wrapping_mul(0x9e37_79b1));

            put32(c, ORIGIN, 0.25f32.to_bits());
            put32(c, ORIGIN + 4, 0.5f32.to_bits());
            put32(c, ORIGIN + 8, (-0.75f32).to_bits());
            put32(c, ORIGIN + 12, 1.0f32.to_bits());

            put32(c, THIS + FX_BONES_FOUND, (seed % 3 != 0) as u32);
            for i in 0..26u32 {
                put32(c, THIS + FX_BONES + 4 * i, r.next_u32() % 4);
            }
            put32(c, THIS + FX_MODEL, MODEL);
            c.note_block(BONES, 0x100);
            put32(c, MODEL + MODEL_SKEL, BONES);
            for i in 0..64u32 {
                put32(c, BONES + 4 * i, r.f32(1.0));
            }
            if seed % 8 == 0 {
                put32(c, MODEL + MODEL_SCALE, 0);
                put32(c, MODEL + MODEL_SCALE + 4, 0);
                put32(c, MODEL + MODEL_SCALE + 8, 0);
            } else {
                let scales = match seed % 4 {
                    0 => [1.5f32, -0.5, 2.0],
                    1 => [0.5, 0.25, -0.125],
                    2 => [0.25, 1.0, -0.75],
                    _ => [1.0, 0.5, -0.5],
                };
                putf(c, MODEL + MODEL_SCALE, scales[0]);
                putf(c, MODEL + MODEL_SCALE + 4, scales[1]);
                putf(c, MODEL + MODEL_SCALE + 8, scales[2]);
            }

            let has_rider = seed % 4 != 3;
            put32(c, THIS + FX_RIDER, if has_rider { RIDER } else { 0 });
            if has_rider {
                put32(c, RIDER + RIDER_INTERFACE, RIDER_VT);
                put16(c, RIDER_VT + 0x10, delta_for(seed, &mut r) as u16);
                put32(c, RIDER_VT + 0x14, 0x002f_19f0);
                for j in 0..4u32 {
                    put32(c, RIDER + RIDER_GROUND_NORMAL + 4 * j, r.f32(1.5));
                }
            }
            let vel_q = if seed % 2 == 0 {
                [2.0f32, 0.0, 0.0, 0.0]
            } else {
                [1.0f32, 1.0, 1.0, 1.0]
            };
            for (j, v) in vel_q.into_iter().enumerate() {
                putf(c, VEL_QUAD + 4 * j as u32, v);
            }
            // A third of the seeds answer the rider's own velocity (the typed field).
            let own = seed % 3 == 1;
            put32(c, VEL_ANSWER, if own { RIDER + 0x1e0 } else { VEL_QUAD });
            if own {
                for (j, v) in vel_q.into_iter().enumerate() {
                    putf(c, RIDER + 0x1e0 + 4 * j as u32, v);
                }
            }

            for k in 0..10u32 {
                let slot = THIS + FX_EMITTERS + 4 * k;
                let used = !(k == 5 || (k == 9 && seed % 2 == 0));
                if !used {
                    put32(c, slot, 0);
                    continue;
                }
                let e = em(k);
                let d = desc(k);
                put32(c, slot, e);
                let point = if seed % 16 == 15 {
                    match k % 3 {
                        0 => 0x17,
                        1 => 0x18,
                        _ => 3,
                    }
                } else {
                    match (k + seed) % 5 {
                        0 => 0x19,
                        1 => 0x17,
                        2 => 0x18,
                        _ => {
                            if k % 2 == 0 {
                                3
                            } else {
                                7
                            }
                        }
                    }
                };
                put32(c, e + EM_POINT, point);
                let flag = if k == 0 {
                    0
                } else if (k + seed) % 3 == 0 {
                    1
                } else {
                    0
                };
                put32(c, e + EM_FLAG, flag);
                let (phase_bits, rate) = match k % 4 {
                    0 => (0x3f00_0000u32, 0.0f32),
                    1 => (0x3f00_0001u32, 0.0f32),
                    2 => (3.5f32.to_bits(), 120.0f32),
                    _ => (1.0f32.to_bits(), 0.0f32),
                };
                put32(c, e + EM_PHASE, phase_bits);
                put32(c, e + EM_DESC, d);
                for off in [DESC_VEL_SCALE, DESC_NRM_SCALE, DESC_NRM_SPEED_SCALE] {
                    put32(c, d + off, r.f32(1.5));
                }
                let pat = (k + seed) % 4;
                let (ox, oy, oz) = match pat {
                    0 => (1.0f32, 2.0, 3.0),
                    1 => (0.0, 2.0, 3.0),
                    2 => (0.0, 0.0, 3.0),
                    _ => (0.0, 0.0, 0.0),
                };
                putf(c, d + DESC_OFF_X, ox);
                putf(c, d + DESC_OFF_Y, oy);
                putf(c, d + DESC_OFF_Z, oz);
                let (dx, dy, dz) = match pat {
                    0 => (0.0f32, 0.0, 0.0),
                    1 => (1.0, 0.0, 0.0),
                    2 => (0.0, 1.0, 0.0),
                    _ => (0.0, 0.0, 1.0),
                };
                putf(c, d + DESC_DIR_X, dx);
                putf(c, d + DESC_DIR_Y, dy);
                putf(c, d + DESC_DIR_Z, dz);
                let (min_speed, max_speed) = match k % 3 {
                    0 => (0.0f32, 1.0f32),
                    1 => (1.0f32, 1.0f32),
                    _ => (0.0f32, 0.01f32),
                };
                putf(c, d + DESC_MIN_SPEED, min_speed);
                putf(c, d + DESC_MAX_SPEED, max_speed);
                let chance = if k == 0 {
                    1.0f32
                } else {
                    match k % 5 {
                        0 => 1.0f32,
                        1 => 0.0f32,
                        2 => 0.5f32,
                        3 => 0.95f32,
                        _ => 0.9f32,
                    }
                };
                putf(c, d + DESC_CHANCE, chance);
                let pulse = if k == 0 || k % 4 == 0 {
                    1.0f32
                } else {
                    match k % 4 {
                        1 => 0.9f32,
                        2 => 0.4f32,
                        _ => 0.9f32,
                    }
                };
                putf(c, d + DESC_PULSE, pulse);
                putf(c, d + DESC_PULSE_RATE, rate);
            }

            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_DestroyEmitter. -----------------------------------------------------
    // Branches: slot pointer zero (skips the virtual call, still clears the slot) vs non-zero
    // (reads the vtable at +0x1f8, calls slot +0x20 with emitter + signed delta in a0 and 3 in
    // a1), with signed deltas 0, +/-, extremes and random.

    fn new_destroy_emitter(c: &mut Cpu) {
        a_attached_emitter_fx_destroy_emitter(c);
    }

    #[test]
    fn attached_emitter_fx_destroy_emitter_boundary() {
        arm_hooks();
        fakes::boundary(new_destroy_emitter, 64, &|c, seed| {
            c.pc = 0x002f_2218;
            let mut r = prepare(c, seed, 0x2f22_1800);
            for i in 0..0xa0 / 4 {
                put32(c, THIS + 4 * i, r.next_u32());
            }
            let index = seed % 10;
            let obj_addr = FIX + 0x5000;
            let vt = FIX + 0x6000;
            let obj = if seed % 4 == 0 { 0 } else { obj_addr };
            put32(c, THIS + FX_EMITTERS + 4 * index, obj);
            put32(c, obj_addr + EM_VTABLE, vt);
            put16(c, vt + EM_DTOR_SLOT, delta_for(seed, &mut r) as u16);
            put32(c, vt + EM_DTOR_SLOT + 4, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = index as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_Render. -------------------------------------------------------------
    // Branches: all ten slots null/non-null; info null (level 7) vs present with negative level
    // (0x16), zero (1), positive and wrap-around level; visibility through rider only, info only,
    // both, neither; each visible emitter calls DynamicEmitter_Render with (emitter, level).

    fn new_render(c: &mut Cpu) {
        a_attached_emitter_fx_render(c);
    }

    #[test]
    fn attached_emitter_fx_render_boundary() {
        arm_hooks();
        fakes::boundary(new_render, 96, &|c, seed| {
            c.pc = 0x002f_2088;
            let mut r = prepare(c, seed, 0x2f20_8800);
            for i in 0..0x120 / 4 {
                put32(c, THIS + 4 * i, r.next_u32());
            }
            for i in 0..10u32 {
                let slot = THIS + FX_EMITTERS + 4 * i;
                let used = (i + seed) % 4 != 0;
                put32(c, slot, if used { FIX + 0x5000 + 0x100 * i } else { 0 });
            }
            let rider_obj = FIX + 0x8000;
            let info_obj = FIX + 0x9000;
            let has_rider = seed % 3 != 0;
            let has_info = (seed / 3) % 3 != 0;
            put32(c, THIS + FX_RIDER, if has_rider { rider_obj } else { 0 });
            put32(c, THIS + FX_INFO, if has_info { info_obj } else { 0 });
            put32(c, rider_obj + RIDER_VISIBLE, (seed % 2 != 0) as u32);
            hold_live::<Rider>(c, rider_obj);
            put32(c, info_obj + INFO_VISIBLE, ((seed / 2) % 2 != 0) as u32);
            let level = match seed % 4 {
                0 => 0xffff_fffeu32,
                1 => 0,
                2 => (seed as u32 % 31) + 1,
                _ => 0x7fff_ffffu32,
            };
            put32(c, info_obj + INFO_LEVEL, level);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_LoadTypeData. -------------------------------------------------------
    // Branches: none; allocates with the named tag, stores the low 32 bits of the returned
    // pointer at gp+0xac0 before the two initialization calls.

    fn new_load_type_data(c: &mut Cpu) {
        a_attached_emitter_fx_load_type_data(c);
    }

    #[test]
    fn attached_emitter_fx_load_type_data_boundary() {
        arm_hooks();
        fakes::boundary(new_load_type_data, 32, &|c, seed| {
            c.pc = 0x002f_17d0;
            let mut r = prepare(c, seed, 0x2f17_d000);
            put32(c, GAME_GP + GP_TYPE_DATA_ARRAY, r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AttachedEmitterFX_Reset. --------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; clears +0xa0.

    #[test]
    fn attached_emitter_fx_reset_boundary() {
        arm_hooks();
        fakes::boundary_mapped(
            a_attached_emitter_fx_reset,
            32,
            &|c, seed| {
                c.pc = 0x002f_1a00;
                let mut r = prepare(c, seed, 0x2f1a_0000);
                for i in 0..0x110 / 4 {
                    put32(c, THIS + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AttachedEmitterFX_FindBones. ----------------------------------------------------------
    // Branches: the 26 bone lookups (four repeated board names with skeleton 1), the handle stores
    // at +4..+0x68 from the previous lookup's whole answer (low 32 kept), the ready flag, the
    // return value 1, and the empty 25-check/26-iteration tail loop (its event back-edges are
    // never due in the 60 Hz fixtures).

    fn new_find_bones(c: &mut Cpu) {
        a_attached_emitter_fx_find_bones(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn attached_emitter_fx_find_bones_boundary() {
        arm_hooks();
        fakes::boundary(new_find_bones, 32, &|c, seed| {
            c.pc = 0x002f_22c8;
            let mut r = prepare(c, seed, 0x2f22_c800);
            for i in 0..0x80 / 4 {
                put32(c, THIS + 4 * i, r.next_u32());
            }
            put32(c, THIS + FX_MODEL, MODEL);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

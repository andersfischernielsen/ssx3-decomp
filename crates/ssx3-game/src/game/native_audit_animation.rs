//! Native versions of the callees the n8 dropped-argument audit of the AI crate read
//! (`docs/porting/ai-dropped-args.tsv`, callees from 0x00310000): `AnimController_PlayAnim`,
//! `AnimSequence_SetTrackTime` and `Irradiance_AddCameraRelativeLight`. Their old bodies were
//! register-level (`dispatch.rs`, `anim.rs`, `fe/feridermanager.rs`).
//!
//! The controller and its sequences stay in guest RAM where the register-level code still
//! reads them, through named offsets: the controller keeps its six `{count, head}` sequence
//! lists behind `+0x50`, its method table at `+0x58` and one result word per layer at
//! `+4 * layer`; a sequence has three 0x1c-byte tracks from `+0` (time at `+0x8`) and a dirty
//! flag at `+0xc4`.
//!
//! Calls into code that is still register-level (`AnimTable_GetEntry`,
//! `AnimController_PlayAnimImpl`, the controller's method table) stay `gcall` / `gvcall` by
//! address; float arguments of those calls are set where the old body set them.
//!
//! Not reproduced on purpose: cycle charges, stack frames, the saved registers, the `LO` / `HI`
//! the track index multiply leaves, and the scratch values the old bodies left in registers.
//! The call into the controller's method table (slot 4, the current-animation query) passes the
//! animation only: its one live implementation (`RiderAnim_v04`, the table of `RiderAnim_ctor`)
//! reads `this` and the animation, and the base table holds `__pure_virtual` there.

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    NUM_GAME_ANIMS, read_anim, read_game_anim_map, with_anim, with_sequence,
};

type R<T> = Result<T, Unwound>;

/// `AnimTable_GetEntry(anim)`: the table entry of an animation.
const TABLE_GET_ENTRY: u32 = 0x0031_15c8;
/// `AnimController_PlayAnimImpl(this, list, anim, clip)` with the blend in `f12`, the flags in
/// `t0` and the layer's user word in `t1`.
const PLAY_ANIM_IMPL: u32 = 0x0031_1f00;

const GP: u32 = 0x004a_30f0;
/// `u32**` (`gp + 0xd8c`): per layer a table whose word at `+0x1030 + 4 * anim` packs an
/// animation's clip and bank.
const LAYER_TABLES: u32 = GP + 0xd8c;
/// The user word of each layer (one word per layer).
const LAYER_USER_TABLE: u32 = 0x0049_0000 - 0x27f8;

// The controller (`AnimController`).
const AC_VTABLE: u32 = 0x58;
/// The method-table slot of the current-animation query (`+0x20`).
const AC_SLOT_CURRENT_ANIM: u32 = 4;
/// What the current-animation query answers when the layer plays nothing.
const NO_ANIM: u32 = 0x207;
/// What `PlayAnim` answers then.
const EMPTY_LAYER: u32 = 0x1b6;

// An anim table entry.
const ENTRY_LAYER: u32 = 0xc;
const ENTRY_BLEND_TIME: u32 = 0x10;

// A sequence (`AnimSequence`): the track stride and the time's offset in it, for a track
// index outside the three tracks.
const SEQ_TRACK_SIZE: u32 = 0x1c;
const TRACK_TIME: u32 = 0x8;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn set_t(c: &mut Cpu, i: usize, v: u32) {
    c.g[[T0, T1, T2, T3][i]][0] = sx(v);
}

/// `current_anim_id[layer] = id`; the words after the six (`is_flipped`, `frame_rate_factor`) are
/// what an out-of-range layer lands on.
fn set_layer_anim(c: &mut Cpu, this: u32, layer: u32, id: u32) {
    match layer {
        0..=5 => with_anim(c, this, |a| a.current_anim_id[layer as usize] = id as i32),
        6 => with_anim(c, this, |a| a.is_flipped = id as i32),
        7 => with_anim(c, this, |a| a.frame_rate_factor = f32::from_bits(id)),
        _ => wr32(c, this.wrapping_add(layer.wrapping_shl(2)), id),
    }
}

/// `int AnimController_PlayAnim(AnimController* this, int anim, int flags, float blend)`
/// (0x3128e8): the layer the method table's current-animation query answers for `anim` (0x207:
/// none, answers 0x1b6 without playing); a negative `blend` takes the anim table entry's blend
/// time; starts it with `PlayAnimImpl` on the list of the entry's layer (the packed clip word of
/// the layer table, the flags, the layer's user word) and stores the result at `this + 4 *
/// layer` of the entry.
pub fn anim_controller_play_anim(
    c: &mut Cpu,
    this: u32,
    anim: u32,
    flags: u32,
    blend: FpuF32,
) -> R<u32> {
    let cur = gvcall(c, this, AC_VTABLE, AC_SLOT_CURRENT_ANIM, &[anim])?;
    if cur == NO_ANIM {
        return Ok(EMPTY_LAYER);
    }
    let mut blend = blend;
    if blend.lt(FpuF32::ZERO) {
        let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
        blend = FpuF32(rd32(c, entry.wrapping_add(ENTRY_BLEND_TIME)));
    }
    let tables = rd32(c, LAYER_TABLES);
    let packed = if (cur as usize) < NUM_GAME_ANIMS {
        read_game_anim_map(c, tables, |m| m.map[cur as usize])
    } else {
        rd32(
            c,
            tables
                .wrapping_add(cur.wrapping_shl(2))
                .wrapping_add(0x1030),
        )
    };
    let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
    let layer = rd32(c, entry.wrapping_add(ENTRY_LAYER));
    let lists = read_anim(c, this, |a| a.sequencer);
    let user = rd32(c, LAYER_USER_TABLE.wrapping_add(layer.wrapping_shl(2)));
    c.f[12] = blend.0;
    set_t(c, 0, flags);
    set_t(c, 1, user);
    let r = gcall(
        c,
        PLAY_ANIM_IMPL,
        [
            this,
            lists.wrapping_add(layer.wrapping_shl(3)),
            anim,
            packed,
        ],
    )?;
    set_layer_anim(c, this, layer, r);
    Ok(r)
}

/// `void AnimSequence_SetTrackTime(AnimSequence* seq, int track, float time)` (0x313cf0): the
/// track's playback time, and the sequence's dirty flag.
pub fn anim_sequence_set_track_time(c: &mut Cpu, seq: u32, track: u32, time: FpuF32) {
    match track {
        0..=2 => with_sequence(c, seq, |s| {
            s.sub_anims[track as usize].time = time.to_f32();
            s.check_triggers_at_current_frame = 1;
        }),
        // Past the three tracks: the word after them (`unk_058[1]`), or outside the object.
        3 => with_sequence(c, seq, |s| {
            s.unk_058[1] = time.0;
            s.check_triggers_at_current_frame = 1;
        }),
        _ => {
            let at = seq.wrapping_add(track.wrapping_mul(SEQ_TRACK_SIZE));
            wr32(c, at.wrapping_add(TRACK_TIME), time.0);
            with_sequence(c, seq, |s| s.check_triggers_at_current_frame = 1);
        }
    }
}

// --- Irradiance_AddCameraRelativeLight. --------------------------------------------------------

const IRRADIANCE_ROTATE: u32 = 0x0038_9840;
const IRRADIANCE_ADD_SCALED_W: u32 = 0x0038_9620;
const MATH_SIN_COS: u32 = 0x0031_be50;
const MATH_ASIN: u32 = 0x0031_c128;
const MATH_ATAN: u32 = 0x0031_c228;

/// The camera object (`gp + 0x2a90`): the view matrix comes from slot 35 of the method table at
/// `+0x10d8`.
const CAMERA: u32 = GP + 0x2a90;
const CAMERA_VTABLE: u32 = 0x10d8;
const CAMERA_VIEW_SLOT: u32 = 35;

/// Constant vectors in the image: the pole the elevation is measured against, the two rotation
/// axes (three floats each), the `(0, 0, 0, 1)` row, the base orientation (4x4).
const POLE: u32 = 0x004f_f140;
const AXIS_ELEVATION: u32 = 0x004f_f150;
const AXIS_AZIMUTH: u32 = 0x004f_f160;
const ORIGIN: u32 = 0x004f_f130;
const BASE_FRAME: u32 = 0x004f_f1a0;
/// The axis-swap matrix (4x4), built on the first call (a function static) and its "built" flag.
const SWAP_MATRIX: u32 = 0x0050_0c60;
const SWAP_BUILT: u32 = GP + 0x28b4;

/// Float constants: the lobe's non-zero coefficients, the smallest usable length product, a
/// quarter and a full turn, the scale of the sun term.
const LOBE_0: u32 = GP - 0x2700;
const LOBE_2: u32 = 0x004a_43c0;
const LOBE_3: u32 = GP - 0x26fc;
const LOBE_7: u32 = GP - 0x26f8;
const MIN_NORM_PRODUCT: u32 = GP - 0x26f4;
const QUARTER_TURN: u32 = GP - 0x26f0;
const FULL_TURN: u32 = GP - 0x26ec;
const SUN_SCALE: u32 = GP - 0x26e8;

/// The legacy scratch buffer, `SCRATCH_SIZE` bytes below the caller's `sp` (the thin adapter
/// carves it; the callees' own frames lie below it). Its three parts exist only because the
/// register-level callees take guest pointers: the ten-quad lobe `Irradiance_Rotate` and
/// `Irradiance_AddScaledW` work on (the typed body keeps the coefficients as Rust values and
/// stages only the `w` lanes, see `LOBE_COEFFICIENT`), the packed 3x3 rotation, and the sine and
/// cosine `Math_SinCos` writes.
const LOBE_AT: u32 = 0;
const MAT3_AT: u32 = LOBE_AT + 0xa0;
const SIN_COS_AT: u32 = MAT3_AT + 0x28;
const SCRATCH_SIZE: u32 = SIN_COS_AT + 8;
/// The coefficient of lobe quad `i` lives in its `w` lane. Nothing else of the lobe is ever
/// read: `Irradiance_Rotate(lobe, mat3, 3, 3)` loads and stores only `lobe + 0x10 * k + 4 * lane`
/// for the lanes `a2..=a3`, that is lane 3 (`w`) of quads 1..=9 (quad 0 is not touched), and
/// `Irradiance_AddScaledW` reads only `src + 0x10 * i + 0xc`. The xyz lanes stay whatever the
/// buffer held (the C++ sets only `.w` too).
const LOBE_COEFFICIENT: u32 = 0xc;

/// A VU0 quadword (x, y, z, w) and a 4x4 matrix of its rows.
type Quad = [VuF32; 4];
type Mat = [Quad; 4];

fn rd_f(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn rd_quad(c: &mut Cpu, a: u32) -> Quad {
    let q = c.bus.read128(a);
    [0, 1, 2, 3].map(|i| VuF32((q >> (32 * i)) as u32))
}

fn rd_mat(c: &mut Cpu, a: u32) -> Mat {
    [0, 1, 2, 3].map(|i| rd_quad(c, a.wrapping_add(0x10 * i)))
}

fn scale4(v: Quad, k: VuF32) -> Quad {
    v.map(|x| x * k)
}

fn sub4(a: Quad, b: Quad) -> Quad {
    [0, 1, 2, 3].map(|i| a[i] - b[i])
}

/// `((a.x * b.x + a.y * b.y) + a.z * b.z) + a.w * b.w`, each sum one VU add.
fn dot4(a: Quad, b: Quad) -> VuF32 {
    let p = [0, 1, 2, 3].map(|i| a[i] * b[i]);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `m.row0 * v.x + m.row1 * v.y + m.row2 * v.z + m.row3 * v.w`: a multiply, then three MADDs.
fn mat_vec(m: &Mat, v: Quad) -> Quad {
    [0, 1, 2, 3].map(|l| {
        let acc = m[0][l] * v[0];
        let acc = VuF32::madd(acc, m[1][l], v[1]);
        let acc = VuF32::madd(acc, m[2][l], v[2]);
        VuF32::madd(acc, m[3][l], v[3])
    })
}

/// Row `i` of the product is `a` combined by the elements of row `i` of `b`.
fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    [0, 1, 2, 3].map(|i| mat_vec(a, b[i]))
}

fn transpose(m: &Mat) -> Mat {
    [0, 1, 2, 3].map(|i| [0, 1, 2, 3].map(|j| m[j][i]))
}

/// A float function of one argument (`Math_Atan`, `Math_Asin`): the argument in `f12`, the
/// result in `f0`.
fn float_call(c: &mut Cpu, f: u32, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    gcall(c, f, [0u32; 0])?;
    Ok(FpuF32(c.f[0]))
}

/// The rotation of `frame` by `angle` about the axis (three floats at `axis`): Rodrigues'
/// rotation matrix with the frame's row 3 as its translation row, applied to the frame with
/// row 3 replaced by `origin`. `Math_SinCos` writes the sine and cosine to `sin_cos`.
fn rotate_frame(
    c: &mut Cpu,
    sin_cos: u32,
    frame: &Mat,
    axis: u32,
    angle: FpuF32,
    origin: Quad,
) -> R<Mat> {
    c.f[12] = angle.0;
    gcall(c, MATH_SIN_COS, [sin_cos, sin_cos + 4])?;
    let (sn, cs) = (rd_f(c, sin_cos), rd_f(c, sin_cos + 4));
    let (x, y, z) = (rd_f(c, axis), rd_f(c, axis + 4), rd_f(c, axis + 8));
    let t = FpuF32::ONE - cs;
    let (tx, ty, tz) = (t * x, t * y, t * z);
    let (sn_x, sn_y, sn_z) = (sn * x, sn * y, sn * z);
    let row = |a: FpuF32, b: FpuF32, d: FpuF32| [VuF32(a.0), VuF32(b.0), VuF32(d.0), VuF32::ZERO];
    let rot = [
        row(tx * x + cs, ty * x - sn_z, tz * x + sn_y),
        row(tx * y + sn_z, ty * y + cs, tz * y - sn_x),
        row(tx * z - sn_y, ty * z + sn_x, tz * z + cs),
        frame[3],
    ];
    let mut old = *frame;
    old[3] = origin;
    Ok(mat_mul(&rot, &old))
}

/// `void Irradiance_AddCameraRelativeLight(Irradiance* irr, const Vec4* sunPos, float scale)`
/// (0x389cb8): add the sun to the fourth (`w`) coefficient set of `irr` as a zonal lobe turned
/// toward it as the camera sees it. The lobe's ten coefficients are constants; the camera's
/// position comes from its view matrix (virtual call), the unit direction to `sunPos` gives an
/// elevation (`Math_Atan`) and an azimuth (`Math_Asin` of the cosine against the pole, measured
/// from the quarter turn and mirrored for negative `y`; none without a horizontal part or when
/// the length product is tiny); the base orientation, moved to the camera, is rotated by both
/// angles about their axes (`Math_SinCos`), transposed and multiplied by the axis-swap matrix
/// (built on first use); its 3x3 part rotates the lobe (`Irradiance_Rotate`, order 3) and the lobe
/// scaled by `scale * k` is added to `irr` (`Irradiance_AddScaledW`).
///
/// `scratch` is the legacy scratch buffer (see `LOBE_AT`): the lobe's coefficients, the 3x3
/// rotation and the sine and cosine are Rust values and are staged there only for the
/// register-level callees that take guest pointers.
pub fn irradiance_add_camera_relative_light(
    c: &mut Cpu,
    irr: u32,
    sun: u32,
    scale: FpuF32,
    scratch: u32,
) -> R<()> {
    let lobe_at = scratch.wrapping_add(LOBE_AT);
    let mat3_at = scratch.wrapping_add(MAT3_AT);
    let sin_cos_at = scratch.wrapping_add(SIN_COS_AT);
    let lobe = [
        rd32(c, LOBE_0),
        0,
        rd32(c, LOBE_2),
        rd32(c, LOBE_3),
        0,
        0,
        0,
        rd32(c, LOBE_7),
        0,
        0,
    ];

    // The camera's position in its own frame: -(view^T * view.row3), w = 1.
    let camera = rd32(c, CAMERA);
    let view_at = gvcall(c, camera, CAMERA_VTABLE, CAMERA_VIEW_SLOT, &[])?;
    let view = rd_mat(c, view_at);
    let minus_pos = scale4(view[3], VuF32(0xbf80_0000));
    let mut eye = mat_vec(&transpose(&view), minus_pos);
    eye[3] = VuF32::ONE;

    // The unit direction to the sun; its azimuth source, the horizontal length.
    let sun_pos = rd_quad(c, sun);
    let to_sun = sub4(sun_pos, eye);
    let inv_len = VuF32::rsqrt(VuF32::ONE, dot4(to_sun, to_sun));
    let mut dir = scale4(to_sun, inv_len);
    let z = FpuF32(dir[2].0);
    dir[2] = VuF32::ZERO;
    let flat_sq = dot4(dir, dir);
    let flat_len = FpuF32(VuF32::sqrt(flat_sq).0);
    let elevation = -float_call(c, MATH_ATAN, z.div(flat_len))?;

    let azimuth = if FpuF32::ZERO.lt(flat_len) {
        let pole = rd_quad(c, POLE);
        let norm = (FpuF32(flat_sq.0) * FpuF32(dot4(pole, pole).0)).sqrt();
        let mut azimuth = if norm.lt(rd_f(c, MIN_NORM_PRODUCT)) {
            FpuF32::ZERO
        } else {
            let cos = FpuF32(dot4(dir, pole).0).div(norm);
            let lo = FpuF32(0xbf80_0000);
            let clamped = if lo.le(cos) { cos.min(FpuF32::ONE) } else { lo };
            rd_f(c, QUARTER_TURN) - float_call(c, MATH_ASIN, clamped)?
        };
        if FpuF32(dir[1].0).lt(FpuF32::ZERO) {
            azimuth = rd_f(c, FULL_TURN) - azimuth;
        }
        azimuth
    } else {
        FpuF32::ZERO
    };

    // The base orientation with its translation row moved to the camera, then rotated.
    let mut frame = rd_mat(c, BASE_FRAME);
    let moved = mat_vec(&frame, eye);
    frame[3] = moved;
    let origin = rd_quad(c, ORIGIN);
    let frame = rotate_frame(c, sin_cos_at, &frame, AXIS_ELEVATION, -elevation, origin)?;
    let frame = rotate_frame(c, sin_cos_at, &frame, AXIS_AZIMUTH, -azimuth, origin)?;
    let frame = transpose(&frame);

    if rd32(c, SWAP_BUILT) == 0 {
        const ONE: u32 = 0x3f80_0000;
        const MINUS_ONE: u32 = 0xbf80_0000;
        let rows = [
            [0, 0, ONE, 0],
            [MINUS_ONE, 0, 0, 0],
            [0, ONE, 0, 0],
            [0, 0, 0, ONE],
        ];
        for (i, w) in rows.concat().into_iter().enumerate() {
            wr32(c, SWAP_MATRIX + 4 * i as u32, w);
        }
        wr32(c, SWAP_BUILT, 1);
    }
    let swap = rd_mat(c, SWAP_MATRIX);
    let basis = mat_mul(&swap, &frame);
    let mat3: [u32; 9] = std::array::from_fn(|n| basis[n / 3][n % 3].0);

    for (i, w) in lobe.into_iter().enumerate() {
        wr32(c, lobe_at + 0x10 * i as u32 + LOBE_COEFFICIENT, w);
    }
    for (n, v) in mat3.into_iter().enumerate() {
        wr32(c, mat3_at + 4 * n as u32, v);
    }
    gcall(c, IRRADIANCE_ROTATE, [lobe_at, mat3_at, 3, 3])?;

    let k = rd_f(c, SUN_SCALE);
    c.f[12] = (scale * k).0;
    gcall(c, IRRADIANCE_ADD_SCALED_W, [irr, lobe_at])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound) and leave the integer result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_controller_play_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let blend = farg(c, 0);
    let r = anim_controller_play_anim(c, arg(c, 0), arg(c, 1), arg(c, 2), blend);
    done(c, ra, r);
}

fn a_anim_sequence_set_track_time(c: &mut Cpu) {
    let time = farg(c, 0);
    anim_sequence_set_track_time(c, arg(c, 0), arg(c, 1), time);
    ret(c);
}

/// The legacy buffer ABI lives here: the scratch buffer is `SCRATCH_SIZE` bytes below the caller's
/// `sp`, and `sp` is lowered to it for the register-level callees' own frames. `sp` is given back
/// even if a callee unwinds (the old body left its frame open).
fn a_irradiance_add_camera_relative_light(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let scale = farg(c, 0);
    let sp = c.g[SP][0];
    let scratch = (sp as u32).wrapping_sub(SCRATCH_SIZE);
    c.g[SP][0] = sx(scratch);
    let r = irradiance_add_camera_relative_light(c, arg(c, 0), arg(c, 1), scale, scratch);
    c.g[SP][0] = sp;
    done(c, ra, r.map(|()| 0));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_28e8,
        a_anim_controller_play_anim,
        "AnimController_PlayAnim",
    ),
    (
        0x0031_3cf0,
        a_anim_sequence_set_track_time,
        "AnimSequence_SetTrackTime",
    ),
    (
        0x0038_9cb8,
        a_irradiance_add_camera_relative_light,
        "Irradiance_AddCameraRelativeLight",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, elf_image, fill, put_vec};

    const SEEDS: u32 = 200;
    /// The controller's sequencer block pointer.
    const AC_LISTS: u32 = 0x50;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x7f8;
    const MAGIC: u32 = 0x4e38_4101;
    /// Where the wrapper stores `v0`, and what the faked callees record and answer.
    const RES: u32 = DATA + 0x3_0000;
    const VANS: u32 = DATA + 0x3_0004;
    const ANS_IMPL: u32 = DATA + 0x3_0008;
    const REC_T0: u32 = DATA + 0x3_000c;
    const REC_T1: u32 = DATA + 0x3_0010;
    const REC_COUNT: u32 = DATA + 0x3_0014;
    /// The controller, its method table, the six lists, the layer table, the table entries.
    const SELF: u32 = DATA + 0x3_0100;
    const VT: u32 = DATA + 0x3_0300;
    const LISTS: u32 = DATA + 0x3_0400;
    const TABLE: u32 = DATA + 0x3_1000;
    const ENTRIES: u32 = DATA + 0x3_2000;
    /// A sequence with room for tracks before and after it.
    const SEQ: u32 = DATA + 0x3_3000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// The controller's method-table call (target `FAKE`) answers the word at `VANS`; the rest
    /// maps as the kernel boundary does.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] == fakes::FAKE as u64 {
            return Map::AsWith(*r, c.bus.read32(VANS) as i32 as i64 as u64);
        }
        fakes::kernel_map(c, r)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Fake callees, gated by `GATE`: the real bodies run when it is off. `PlayAnimImpl`
    /// records `t0` and `t1` (the oracle compares only `a0`..`a3`, `f12` and `f13`).
    fn fake_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_entry),
                ssx3_ee::s10::f_003115c8__generated,
            );
        }
        let n = c.g[A0][0] as u32 & 7;
        answer(c, ENTRIES + 0x40 * n);
    }

    fn fake_impl(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_impl), ssx3_ee::s10::f_00311f00__generated);
        }
        let t0 = c.g[T0][0] as u32;
        let t1 = c.g[T1][0] as u32;
        let n = c.bus.read32(REC_COUNT);
        c.bus.write32(REC_T0 + 8 * n, t0);
        c.bus.write32(REC_T1 + 8 * n, t1);
        c.bus.write32(REC_COUNT, n + 1);
        let v = c.bus.read32(ANS_IMPL);
        answer(c, v);
    }

    /// Hook the fakes into the override slots (once per process) and open the gate for this
    /// machine.
    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003115C8),
            fake_entry,
            prev_cell(fake_entry),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311F00),
            fake_impl,
            prev_cell(fake_impl),
        );
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// The query answers 0x207 (nothing: 0x1b6 and no further call), or a random anim index
    /// whose packed word is in the layer table; `blend` negative (the entry's blend time and a
    /// second table lookup), zero, denormal and positive edges; layers 0..8 from the entry (the
    /// user word per layer and the list stride); a random result of `PlayAnimImpl`; the flags
    /// and the user word reach `PlayAnimImpl` in `t0` and `t1`.
    #[test]
    fn anim_controller_play_anim_boundary() {
        store_v0!(o, ssx3_ee::s10::f_003128e8__generated);
        store_v0!(t, a_anim_controller_play_anim);
        fakes::boundary_mapped(
            o,
            t,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0031_28e8;
                let mut r = fakes::machine(c, seed, 0x4e38_4101 ^ 0x28e8, 0);
                arm(c);
                fill(c, &mut r, SELF, 0x20);
                put32(c, SELF + AC_VTABLE, VT);
                put32(c, SELF + AC_LISTS, LISTS.wrapping_add(r.next_u32() & 0xff0));
                c.bus.write16(VT + 0x20, (r.next_u32() % 8 * 4) as u16);
                put32(c, VT + 0x24, fakes::FAKE);
                let cur = if seed % 4 == 0 {
                    NO_ANIM
                } else {
                    r.next_u32() % 16
                };
                put32(c, VANS, cur);
                put32(c, GAME_GP + 0xd8c, TABLE);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, TABLE + 0x1030 + 4 * i, w);
                }
                let rnd = r.next_u32();
                let anim = pick(&mut r, &[0, 1, 2, 5, 7, rnd, seed]);
                for e in 0..8 {
                    let layer = r.next_u32() % 8;
                    put32(c, ENTRIES + 0x40 * e + ENTRY_LAYER, layer);
                    let bt = pickf(&mut r, &[0.5, 2.0, -1.0, 0.0, 1e-40]);
                    put32(c, ENTRIES + 0x40 * e + ENTRY_BLEND_TIME, bt);
                }
                for l in 0..8 {
                    let w = r.next_u32();
                    put32(c, LAYER_USER_TABLE + 4 * l, w);
                }
                put32(c, ANS_IMPL, r.next_u32());
                put32(c, REC_COUNT, 0);
                c.f[12] = pickf(
                    &mut r,
                    &[1.5, -2.5, 0.0, -0.0, 1e-40, -1e-40, 1.0e9, -1.0, 0.25],
                );
                let rnd = r.next_u32();
                let flags = pick(&mut r, &[0, 1, 2, 0x80, rnd]);
                args(c, &[SELF, anim, flags]);
            },
            vmap,
            &[],
        );
    }

    /// Tracks 0..3 and a wrapped negative one, edge-value times (zero, denormal, negative, large),
    /// a sequence of random words around it (the dirty flag and the neighbouring tracks).
    #[test]
    fn anim_sequence_set_track_time_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s10::f_00313cf0__generated,
            a_anim_sequence_set_track_time,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0031_3cf0;
                let mut r = fakes::machine(c, seed, 0x4e38_4101 ^ 0x3cf0, 0);
                fill(c, &mut r, SEQ - 0x40, 0xa0);
                let track = pick(&mut r, &[0, 1, 2, 3, u32::MAX]);
                c.f[12] = pickf(&mut r, &[0.0, -0.0, 1e-40, -3.5, 2.25, 1.0e9]);
                args(c, &[SEQ, track]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The camera, its view matrix, the sun and the irradiance set (after the other fixtures).
    const VIEW: u32 = DATA + 0x3_5000;
    const CAMERA_OBJ: u32 = DATA + 0x3_5100;
    const CAMERA_VT: u32 = DATA + 0x3_5200;
    const SUN: u32 = DATA + 0x3_5400;
    const IRR: u32 = DATA + 0x3_5500;

    fn quad(r: &mut Rng, range: f32) -> [u32; 4] {
        [r.f32(range), r.f32(range), r.f32(range), r.f32(range)]
    }

    fn put_mat(c: &mut Cpu, r: &mut Rng, at: u32, range: f32) {
        for i in 0..4 {
            let v = quad(r, range);
            put_vec(c, at + 0x10 * i, v);
        }
    }

    /// The view-matrix call (target `FAKE`) answers the word at `VANS`. The old body leaves
    /// float temporaries in `f12`/`f13` that the typed side does not reproduce, so the two
    /// registers are not compared for exactly these callees, whose generated bodies were read:
    /// `Irradiance_Rotate` (0x389840) first touches `f12` and `f13` with loads, so neither is an
    /// argument; `Irradiance_AddScaledW` (0x389620) reads `f12` (the factor, compared) and has
    /// no `f13`; `Math_SinCos`, `Math_Asin` and `Math_Atan` (0x31be50, 0x31c128, 0x31c228) are
    /// leaves that read `f12` (the angle or value, compared) and never mention `f13`. Every
    /// other call is compared as the kernel boundary does.
    fn irr_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut x = *r;
        match r[0] as u32 {
            fakes::FAKE => {
                return Map::AsWith(*r, c.bus.read32(VANS) as i32 as i64 as u64);
            }
            IRRADIANCE_ROTATE => {
                x[5] = 0;
                x[6] = 0;
            }
            MATH_ATAN | MATH_ASIN | MATH_SIN_COS | IRRADIANCE_ADD_SCALED_W => x[6] = 0,
            _ => return fakes::kernel_map(c, r),
        }
        Map::As(x)
    }

    /// The camera's view matrix comes from a fake method (a random this-delta); `Math_Atan`,
    /// `Math_Asin`, `Math_SinCos`, `Irradiance_Rotate` and `Irradiance_AddScaledW` run for real
    /// on the image's constants, so the irradiance set (and the call arguments) compare the
    /// whole chain. Branches: a zero view with a sun straight above (no horizontal part), a zero
    /// pole (tiny length product, no azimuth), a huge pole (the cosine outside [-1, 1]: both
    /// clamps), a sun of either `y` sign, the axis-swap matrix built or not, random axes, base
    /// frame, constants and swap matrix.
    ///
    /// The lobe's xyz lanes are never initialised by either side (the old body's lobe is at
    /// `sp - 0x2e0`, the typed one's at `sp - 0xd0`, both inside the stale window); the window
    /// holds random words, NaN/infinity/extreme words, or zeros, by seed. If `Irradiance_Rotate`
    /// (lane 3 only for `(3, 3)`) or `Irradiance_AddScaledW` (`+0xc` only) read an xyz lane, the
    /// w results of the two sides would differ.
    #[test]
    fn irradiance_add_camera_relative_light_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00389cb8__generated,
            a_irradiance_add_camera_relative_light,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0038_9cb8;
                elf_image(c);
                let mut r = fakes::machine(c, seed, 0x0038_9cb8, 0);
                fill(c, &mut r, STACK - 0x300, 0xc0);
                if seed % 3 != 0 {
                    for i in 0..0xc0 {
                        let w = if seed % 3 == 1 {
                            pick(
                                &mut r,
                                &[
                                    0x7fc0_0000,
                                    0x7f80_0000,
                                    0xff80_0000,
                                    0x7f7f_ffff,
                                    0x0000_0001,
                                    0x8000_0000,
                                ],
                            )
                        } else {
                            0
                        };
                        put32(c, STACK - 0x300 + 4 * i, w);
                    }
                }
                put32(c, CAMERA, CAMERA_OBJ);
                put32(c, CAMERA_OBJ + CAMERA_VTABLE, CAMERA_VT);
                let slot = CAMERA_VT + 8 * CAMERA_VIEW_SLOT;
                c.bus.write16(slot, (r.next_u32() as i16 & !3) as u16);
                put32(c, slot + 4, fakes::FAKE);
                put32(c, VANS, VIEW);
                let overhead = seed % 5 == 0;
                if overhead {
                    for i in 0..4 {
                        put_vec(c, VIEW + 0x10 * i, [0; 4]);
                    }
                } else {
                    put_mat(c, &mut r, VIEW, 2.0);
                }
                let mut sun = quad(&mut r, 100.0);
                if overhead {
                    sun[0] = 0;
                    sun[1] = 0;
                    sun[3] = 0x3f80_0000;
                }
                put_vec(c, SUN, sun);
                let pole = match seed % 7 {
                    1 => [0; 4],
                    2 | 4 => quad(&mut r, 1e25),
                    _ => quad(&mut r, 1.0),
                };
                put_vec(c, POLE, pole);
                for at in [AXIS_ELEVATION, AXIS_AZIMUTH, ORIGIN] {
                    let v = quad(&mut r, 1.0);
                    put_vec(c, at, v);
                }
                put_mat(c, &mut r, BASE_FRAME, 2.0);
                put_mat(c, &mut r, SWAP_MATRIX, 2.0);
                put32(c, SWAP_BUILT, seed & 1);
                for i in 0..40 {
                    let v = r.f32(2.0);
                    put32(c, IRR + 4 * i, v);
                }
                args(c, &[IRR, SUN]);
                c.f[12] = r.f32(4.0);
            },
            irr_map,
            &[],
        );
    }
}

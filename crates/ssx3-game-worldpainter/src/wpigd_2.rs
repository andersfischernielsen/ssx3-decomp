//! `wpigd_2` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-wpigd-2`): the world-painter screen-tint, sun, lighting, music,
//! mix, light-glow, sky-box and surface blends; the lighting pair/equality checks and
//! constructor; and the mix/ambience/speech/camera/sky-box replay-frame loads.
//!
//! The records stay in guest RAM at their real layouts through the named offsets below.
//! Calls into code that is still register-level stay `call_full`/`gcall` calls through the
//! function table or the vtable slots (`{ i16 delta; i16; u32 fn }`), reading each slot at the
//! same point as the original so a callback that repoints its vtable is observed. Floats use
//! [`FpuF32`] in the original operation order (each multiply, add and conversion rounded like
//! the PS2 FPU), so every value written to guest memory and every integer conversion is
//! bit-exact, including the unaligned doubleword copies of the lighting blend and the
//! constructor's gp-relative null-name pairs.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers (`a1`..`a3`) for callees that ignore them (the notify/read slots take
//! only `this`, or `this`/buffer/size), FPU register leftovers (`f0`..`f8`, `f20`), and the
//! incidental `v0`/`v1` scratch values at call sites. Kernel services: none.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The notify/update virtual slot of every world-painter record: a signed `this` delta at
/// `vt + 0x218` and the method at `vt + 0x21c`.
const NOTIFY_SLOT: u32 = 0x218;
const NOTIFY_FN: u32 = 0x21c;

/// Every blendable record's vtable pointer sits at `+4` (gcc 2.9x layout).
const RECORD_VTABLE: u32 = 0x04;

/// Paired `(current, target)` floats or words start at `+8`, eight bytes per pair.
const PAIRS: u32 = 0x08;
const PAIR_STRIDE: u32 = 0x08;
const TARGET_DELTA: u32 = 0x04;

/// The screen tint's six key values start at `key + 4`, four bytes apart.
const TINT_PAIRS: usize = 6;
const TINT_KEY_VALUES: u32 = 0x04;

/// The sun's six float pairs, integer pair and two tail float pairs, with the source layout.
const SUN_FLOAT_PAIRS: usize = 6;
const SUN_INT_PAIR: u32 = 0x38;
const SUN_TAIL_PAIRS: u32 = 0x40;
const SUN_SRC_FLOATS: u32 = 0x04;
const SUN_SRC_INT: u32 = 0x1c;
const SUN_SRC_TAIL: u32 = 0x20;
const SUN_SRC_TAIL2: u32 = 0x24;

/// The lighting record's four eight-byte light vectors, two blended scalar offsets and the
/// source offsets.
const LIGHTING_VECTORS: [(u32, u32); 4] = [(0x08, 0x04), (0x18, 0x0c), (0x28, 0x14), (0x38, 0x1c)];
const LIGHTING_LAST_AMBIENT: u32 = 0x48;
const LIGHTING_AMBIENT: u32 = 0x4c;
const LIGHTING_LAST_RIM: u32 = 0x50;
const LIGHTING_RIM: u32 = 0x54;
const LIGHTING_SRC_AMBIENT: u32 = 0x24;
const LIGHTING_SRC_RIM: u32 = 0x28;

/// `tWPIGD_Lighting_IsEqual` pair offsets (`a` field, `b` field) and scalar offsets.
const LIGHTING_PAIR_OFFSETS: [(u32, u32); 4] =
    [(0x08, 0x04), (0x18, 0x0c), (0x28, 0x14), (0x38, 0x1c)];
const LIGHTING_PAIR_DIFFERS: u32 = 0x002b_b100;
const LIGHTING_IS_EQUAL_A_FLOAT: u32 = 0x48;
const LIGHTING_IS_EQUAL_B_FLOAT: u32 = 0x24;
const LIGHTING_IS_EQUAL_A_FLOAT2: u32 = 0x50;
const LIGHTING_IS_EQUAL_B_FLOAT2: u32 = 0x28;

/// The music trigger's two integer parameters and their saved targets, and source offsets.
const MUSIC_TRIGGER_A: u32 = 0x08;
const MUSIC_TRIGGER_A_TARGET: u32 = 0x0c;
const MUSIC_TRIGGER_B: u32 = 0x10;
const MUSIC_TRIGGER_B_TARGET: u32 = 0x14;
const MUSIC_SOURCE_A: u32 = 0x04;
const MUSIC_SOURCE_B: u32 = 0x08;

/// The mix/sky-box/surface single blended value and its target word, with the source offset.
const MIX_VALUE: u32 = 0x08;
const MIX_TARGET: u32 = 0x0c;
const MIX_SOURCE_VALUE: u32 = 0x04;

/// The light glow's seven float pairs and source values.
const GLOW_PAIRS: usize = 7;
const GLOW_SRC_VALUES: u32 = 0x04;

/// `tWPInGameData_Lighting` vtable and constants.
const WPIGD_LIGHTING_VTABLE: u32 = 0x0048_4290;
const WPIGD_LIGHTING_TRAVEL_GP_OFFSET: u32 = 0x42b8;
const WPIGD_LIGHTING_NULL_NAME_GP_OFFSET: u32 = 0x22e0;
const LIGHTING_VTABLE_WORD: u32 = 0x0c;
const LIGHTING_NULL_NAMES: [u32; 4] = [0x10, 0x20, 0x30, 0x40];
const LIGHTING_FLOAT_ONE: u32 = 0x3f80_0000;
const LIGHTING_FLOAT_RIM: u32 = 0x3f40_0000;

/// Replay-frame read slot: signed halfword delta at `+0x10`, method at `+0x14`.
const REPLAY_READ_SLOT: u32 = 0x10;
const REPLAY_READ_FN: u32 = 0x14;
const STATE_FIELD_8: u32 = 0x08;
const TRANSFER_LEN: u64 = 4;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, then `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)
}

/// Call the notify/update slot of a record whose vtable is `vt` (read at the original point),
/// passing `this` adjusted by the slot's signed delta.
fn notify(c: &mut Cpu, this: u32, vt: u32) -> R<()> {
    let delta = c.lh(vt.wrapping_add(NOTIFY_SLOT)) as u32;
    let func = rd32(c, vt.wrapping_add(NOTIFY_FN));
    let obj = this.wrapping_add(delta);
    gcall(c, func, [obj])?;
    Ok(())
}

/// One replay-frame read `frame->vt[slot](buffer, 4)`, reading the frame's vtable fresh and
/// forwarding the whole 64-bit buffer lane.
fn replay_read(c: &mut Cpu, frame: u32, buffer: u64) -> R<()> {
    let vt = rd32(c, frame);
    let delta = c.lh(vt.wrapping_add(REPLAY_READ_SLOT)) as u32;
    let func = rd32(c, vt.wrapping_add(REPLAY_READ_FN));
    let a0 = sx(frame.wrapping_add(delta));
    call_full(c, func, [a0, buffer, TRANSFER_LEN, 0, 0, 0, 0, 0])
}

/// The shared `tWPIGD_*_LoadState` body: read the record's word at `+8` (sign-extended
/// `state + 8`), then its base word (the whole incoming state pointer), four bytes each.
fn wpigd_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    let frame = frame_full as u32;
    let state = state_full as u32;
    let field8 = sx(state.wrapping_add(STATE_FIELD_8));
    replay_read(c, frame, field8)?;
    replay_read(c, frame, state_full)
}

/// The shared scalar blend body (`SkyBox` and `Surface`): notify, blend `self+8` toward
/// `other+4` by `t*t`, save `other+4` at `self+0xc`, notify using the reloaded vtable.
fn blend_scalar(c: &mut Cpu, this: u32, other: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    let other_value = rdf(c, other.wrapping_add(MIX_SOURCE_VALUE));
    let cur = rdf(c, this.wrapping_add(MIX_VALUE));
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    let inv = FpuF32::ONE - w;
    let blended = w * other_value + inv * cur;
    wrf(c, this.wrapping_add(MIX_VALUE), blended);
    let target = rdf(c, other.wrapping_add(MIX_SOURCE_VALUE));
    wrf(c, this.wrapping_add(MIX_TARGET), target);
    notify(c, this, vt)
}

// --- tWPIGD_ScreenTint_Blend (0x002bd1b8). ----------------------------------------------------

/// `void tWPIGD_ScreenTint::Blend(const tWPIGD_ScreenTint* key, float t)` (0x002bd1b8): blend
/// the six `(current, target)` pairs toward `key` with weight `t*t`, calling the vtable notify
/// before and after. Key and target fields are re-read at the original points (the key may
/// alias the record).
pub fn twpigd_screen_tint_blend(c: &mut Cpu, this: u32, key: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    let key0 = rdf(c, key.wrapping_add(TINT_KEY_VALUES));
    let inv = FpuF32::ONE - w;
    let cur: [FpuF32; TINT_PAIRS] =
        std::array::from_fn(|i| rdf(c, this.wrapping_add(PAIRS + PAIR_STRIDE * i as u32)));
    let scaled: [FpuF32; TINT_PAIRS] = cur.map(|v| inv * v);
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    let new0 = w * key0 + scaled[0];
    wrf(c, this.wrapping_add(PAIRS), new0);
    let target0 = rdf(c, key.wrapping_add(TINT_KEY_VALUES));
    wrf(c, this.wrapping_add(PAIRS + TARGET_DELTA), target0);
    for i in 1..TINT_PAIRS {
        let k = i as u32;
        let value = rdf(c, key.wrapping_add(TINT_KEY_VALUES + 4 * k));
        let blended = w * value + scaled[i];
        wrf(c, this.wrapping_add(PAIRS + PAIR_STRIDE * k), blended);
        let target = rdf(c, key.wrapping_add(TINT_KEY_VALUES + 4 * k));
        wrf(
            c,
            this.wrapping_add(PAIRS + PAIR_STRIDE * k + TARGET_DELTA),
            target,
        );
    }
    notify(c, this, vt)
}

// --- tWPIGD_Sun_Blend (0x002bd378). -----------------------------------------------------------

/// `void tWPIGD_Sun::Blend(const SunSource* src, float t)` (0x002bd378): blend the six float
/// pairs, the integer pair and the two tail float pairs toward `src` with weight `t*t`.
pub fn twpigd_sun_blend(c: &mut Cpu, this: u32, src: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    let first = rdf(c, src.wrapping_add(SUN_SRC_FLOATS));
    let current: [FpuF32; SUN_FLOAT_PAIRS] =
        std::array::from_fn(|i| rdf(c, this.wrapping_add(PAIRS + PAIR_STRIDE * i as u32)));
    let old_int = FpuF32::from_i32(rd32(c, this.wrapping_add(SUN_INT_PAIR)) as i32);
    let inv = FpuF32::ONE - w;
    let scaled = current.map(|v| inv * v);
    let scaled_int = inv * old_int;
    for i in 0..SUN_FLOAT_PAIRS {
        let k = i as u32;
        let value = if i == 0 {
            first
        } else {
            rdf(c, src.wrapping_add(SUN_SRC_FLOATS + 4 * k))
        };
        let blended = w * value + scaled[i];
        wrf(c, this.wrapping_add(PAIRS + PAIR_STRIDE * k), blended);
        let target = rdf(c, src.wrapping_add(SUN_SRC_FLOATS + 4 * k));
        wrf(
            c,
            this.wrapping_add(PAIRS + PAIR_STRIDE * k + TARGET_DELTA),
            target,
        );
    }
    let value = FpuF32::from_i32(rd32(c, src.wrapping_add(SUN_SRC_INT)) as i32);
    let blended = w * value + scaled_int;
    wr32(c, this.wrapping_add(SUN_INT_PAIR), blended.to_i32() as u32);
    let target = rd32(c, src.wrapping_add(SUN_SRC_INT));
    wr32(c, this.wrapping_add(SUN_INT_PAIR + TARGET_DELTA), target);

    let src_a = rdf(c, src.wrapping_add(SUN_SRC_TAIL));
    let old_a = inv * rdf(c, this.wrapping_add(SUN_TAIL_PAIRS));
    let old_b = rdf(c, this.wrapping_add(SUN_TAIL_PAIRS + PAIR_STRIDE));
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    let scaled_b = inv * old_b;
    wrf(c, this.wrapping_add(SUN_TAIL_PAIRS), w * src_a + old_a);
    let target_a = rdf(c, src.wrapping_add(SUN_SRC_TAIL));
    wrf(
        c,
        this.wrapping_add(SUN_TAIL_PAIRS + TARGET_DELTA),
        target_a,
    );
    let vb = rdf(c, src.wrapping_add(SUN_SRC_TAIL2));
    let new_b = w * vb + scaled_b;
    wrf(c, this.wrapping_add(SUN_TAIL_PAIRS + PAIR_STRIDE), new_b);
    let target_b = rdf(c, src.wrapping_add(SUN_SRC_TAIL2));
    wrf(
        c,
        this.wrapping_add(SUN_TAIL_PAIRS + PAIR_STRIDE + TARGET_DELTA),
        target_b,
    );
    notify(c, this, vt)
}

// --- tWPIGD_Lighting_Blend (0x002bd5a8). ------------------------------------------------------

/// `void tWPIGD_Lighting::Blend(const tWPIGD_Lighting* p, float t)` (0x002bd5a8): copy the four
/// light vectors from `p` (unaligned doubleword pairs) and blend the two scalar intensity
/// offsets by `t*t`, notifying before and after.
pub fn twpigd_lighting_blend(c: &mut Cpu, this: u32, p: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    for (dst, src) in LIGHTING_VECTORS {
        let block = Addr(p.wrapping_add(src)).read_u64_unaligned(c);
        Addr(this.wrapping_add(dst)).write_u64_unaligned(c, block);
    }
    let inv = FpuF32::ONE - w;
    let p_ambient = rdf(c, p.wrapping_add(LIGHTING_SRC_AMBIENT));
    let this_ambient = rdf(c, this.wrapping_add(LIGHTING_LAST_AMBIENT));
    let blended_ambient = w * p_ambient;
    let this_rim = rdf(c, this.wrapping_add(LIGHTING_LAST_RIM));
    let kept_ambient = inv * this_ambient;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    let kept_rim = inv * this_rim;
    let new_ambient = blended_ambient + kept_ambient;
    wrf(c, this.wrapping_add(LIGHTING_LAST_AMBIENT), new_ambient);
    let target_ambient = rdf(c, p.wrapping_add(LIGHTING_SRC_AMBIENT));
    wrf(c, this.wrapping_add(LIGHTING_AMBIENT), target_ambient);
    let p_rim = rdf(c, p.wrapping_add(LIGHTING_SRC_RIM));
    let new_rim = w * p_rim + kept_rim;
    wrf(c, this.wrapping_add(LIGHTING_LAST_RIM), new_rim);
    let target_rim = rdf(c, p.wrapping_add(LIGHTING_SRC_RIM));
    wrf(c, this.wrapping_add(LIGHTING_RIM), target_rim);
    notify(c, this, vt)
}

// --- tWPIGD_Lighting_IsEqual (0x002bde30). ----------------------------------------------------

/// `bool tWPIGD_Lighting::IsEqual(const tWPIGD_Lighting* a, const Lighting* b)` (0x002bde30):
/// compare the four colour pairs through `PairDiffers`, then the two floats with PS2 `c.eq.s`.
pub fn twpigd_lighting_is_equal(c: &mut Cpu, a: u32, b: u32) -> R<u32> {
    for (oa, ob) in LIGHTING_PAIR_OFFSETS {
        let differs = gcall(
            c,
            LIGHTING_PAIR_DIFFERS,
            [a.wrapping_add(oa), b.wrapping_add(ob)],
        )?;
        if differs != 0 {
            return Ok(0);
        }
    }
    let x = rdf(c, a.wrapping_add(LIGHTING_IS_EQUAL_A_FLOAT));
    let y = rdf(c, b.wrapping_add(LIGHTING_IS_EQUAL_B_FLOAT));
    if !x.eq_s(y) {
        return Ok(0);
    }
    let x = rdf(c, a.wrapping_add(LIGHTING_IS_EQUAL_A_FLOAT2));
    let y = rdf(c, b.wrapping_add(LIGHTING_IS_EQUAL_B_FLOAT2));
    if !x.eq_s(y) {
        return Ok(0);
    }
    Ok(1)
}

// --- tWPIGD_Lighting_PairDiffers (0x002bb100). ------------------------------------------------

/// `bool tWPIGD_Lighting_PairDiffers(const int a[2], const int b[2])` (0x002bb100): whether
/// either word of the pair differs; the second pair is only read when the first agrees.
pub fn t_wpigd_lighting_pair_differs(c: &mut Cpu, a: u32, b: u32) -> u32 {
    if rd32(c, a) != rd32(c, b) {
        return 1;
    }
    if rd32(c, a.wrapping_add(4)) != rd32(c, b.wrapping_add(4)) {
        return 1;
    }
    0
}

// --- tWPIGD_MusicTrigger_Blend (0x002bcc00). --------------------------------------------------

/// `void tWPIGD_MusicTrigger::Blend(const Source* p, float t)` (0x002bcc00): blend the two
/// integer parameters toward `p` by `t*t` (through `cvt.s.w`/`cvt.w.s`), save the targets and
/// notify before and after.
pub fn music_trigger_blend(c: &mut Cpu, this: u32, p: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    let to_a = FpuF32::from_i32(rd32(c, p.wrapping_add(MUSIC_SOURCE_A)) as i32);
    let cur_a = FpuF32::from_i32(rd32(c, this.wrapping_add(MUSIC_TRIGGER_A)) as i32);
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    let inv = FpuF32::ONE - w;
    let new_a = w * to_a;
    let cur_b = FpuF32::from_i32(rd32(c, this.wrapping_add(MUSIC_TRIGGER_B)) as i32);
    let old_a = inv * cur_a;
    let old_b = inv * cur_b;
    let a = new_a + old_a;
    wr32(c, this.wrapping_add(MUSIC_TRIGGER_A), a.to_i32() as u32);
    let target_a = rd32(c, p.wrapping_add(MUSIC_SOURCE_A));
    wr32(c, this.wrapping_add(MUSIC_TRIGGER_A_TARGET), target_a);
    let to_b = FpuF32::from_i32(rd32(c, p.wrapping_add(MUSIC_SOURCE_B)) as i32);
    let b = w * to_b + old_b;
    wr32(c, this.wrapping_add(MUSIC_TRIGGER_B), b.to_i32() as u32);
    let target_b = rd32(c, p.wrapping_add(MUSIC_SOURCE_B));
    wr32(c, this.wrapping_add(MUSIC_TRIGGER_B_TARGET), target_b);
    notify(c, this, vt)
}

// --- tWPIGD_Mix_Blend (0x002bccc8). -----------------------------------------------------------

/// `void tWPIGD_Mix::Blend(const tWPIGD* target, float t)` (0x002bccc8): blend the single
/// integer value toward the target's word at `+4` by `t*t`, save the target and notify.
pub fn twpigd_mix_blend(c: &mut Cpu, this: u32, target: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    let to = FpuF32::from_i32(rd32(c, target.wrapping_add(MIX_SOURCE_VALUE)) as i32);
    let cur = FpuF32::from_i32(rd32(c, this.wrapping_add(MIX_VALUE)) as i32);
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    let inv = FpuF32::ONE - w;
    let blended = w * to + inv * cur;
    wr32(c, this.wrapping_add(MIX_VALUE), blended.to_i32() as u32);
    let target_copy = rd32(c, target.wrapping_add(MIX_SOURCE_VALUE));
    wr32(c, this.wrapping_add(MIX_TARGET), target_copy);
    notify(c, this, vt)
}

// --- tWPIGD_LightGlow_Blend (0x002bd068). -----------------------------------------------------

/// `void tWPIGD::LightGlow_Blend(const float src[8], float t)` (0x002bd068): blend the seven
/// light-glow float pairs toward `src` by `t*t`, notifying before and after.
pub fn t_wpigd_light_glow_blend(c: &mut Cpu, this: u32, src: u32, t: FpuF32) -> R<()> {
    let w = t * t;
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)?;
    let src0 = rdf(c, src.wrapping_add(GLOW_SRC_VALUES));
    let inv = FpuF32::ONE - w;
    let current: [FpuF32; GLOW_PAIRS] =
        std::array::from_fn(|i| rdf(c, this.wrapping_add(PAIRS + PAIR_STRIDE * i as u32)));
    let scaled: [FpuF32; GLOW_PAIRS] = current.map(|v| inv * v);
    let new0 = w * src0 + scaled[0];
    wrf(c, this.wrapping_add(PAIRS), new0);
    let target0 = rdf(c, src.wrapping_add(GLOW_SRC_VALUES));
    wrf(c, this.wrapping_add(PAIRS + TARGET_DELTA), target0);
    for i in 1..GLOW_PAIRS {
        let k = i as u32;
        let value = rdf(c, src.wrapping_add(GLOW_SRC_VALUES + 4 * k));
        let blended = w * value + scaled[i];
        wrf(c, this.wrapping_add(PAIRS + PAIR_STRIDE * k), blended);
        let target = rdf(c, src.wrapping_add(GLOW_SRC_VALUES + 4 * k));
        wrf(
            c,
            this.wrapping_add(PAIRS + PAIR_STRIDE * k + TARGET_DELTA),
            target,
        );
    }
    let vt = rd32(c, this.wrapping_add(RECORD_VTABLE));
    notify(c, this, vt)
}

// --- tWPIGD_SkyBox_Blend (0x002bd2e8) and tWPIGD_Surface_Blend (0x002bd518). -----------------

/// `void tWPIGD_SkyBox::Blend(const tWPIGD_SkyBox* other, float t)` (0x002bd2e8): blend the
/// sky-box value, see [`blend_scalar`].
pub fn twpigd_sky_box_blend(c: &mut Cpu, this: u32, other: u32, t: FpuF32) -> R<()> {
    blend_scalar(c, this, other, t)
}

/// `void tWPIGD_Surface::Blend(const tWPIGD_Surface* other, float t)` (0x002bd518): blend the
/// snow-sparkle density, see [`blend_scalar`].
pub fn twpigd_surface_blend(c: &mut Cpu, this: u32, other: u32, t: FpuF32) -> R<()> {
    blend_scalar(c, this, other, t)
}

// --- tWPIGD_Lighting_ctor (0x002bc9b0). -------------------------------------------------------

/// Store the gp-relative eight-byte null name at `this + hi` and `this + hi - 8`, with the
/// original `sdl`/`sdr` unaligned doubleword pair on each side.
fn null_name_pair(c: &mut Cpu, this: u32, hi: u32) {
    let gp = c.g[GP][0] as u32;
    let name = Addr(gp.wrapping_add(WPIGD_LIGHTING_NULL_NAME_GP_OFFSET)).read_u64_unaligned(c);
    Addr(this.wrapping_add(hi)).write_u64_unaligned(c, name);
    Addr(this.wrapping_add(hi.wrapping_sub(8))).write_u64_unaligned(c, name);
}

/// `tWPInGameData_Lighting::tWPInGameData_Lighting()` (0x002bc9b0): set the vtable and travel
/// distance, clear the irradiance fields, fill the four name pairs from `gp + 0x22e0`, and set
/// the ambient/rim current and target offsets to `1.0` and `0.75`; returns `this`.
pub fn wpigd_lighting_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let travel = rd32(c, gp.wrapping_sub(WPIGD_LIGHTING_TRAVEL_GP_OFFSET));
    wr32(c, this.wrapping_add(LIGHTING_VTABLE_WORD), 0);
    wr32(c, this.wrapping_add(RECORD_VTABLE), WPIGD_LIGHTING_VTABLE);
    wr32(c, this, travel);
    for j in 0..16u32 {
        wr32(c, this.wrapping_add(PAIRS + 4 * j), 0);
    }
    for hi in LIGHTING_NULL_NAMES {
        null_name_pair(c, this, hi);
    }
    wr32(
        c,
        this.wrapping_add(LIGHTING_LAST_AMBIENT),
        LIGHTING_FLOAT_ONE,
    );
    wr32(c, this.wrapping_add(LIGHTING_LAST_RIM), LIGHTING_FLOAT_RIM);
    wr32(c, this.wrapping_add(LIGHTING_AMBIENT), LIGHTING_FLOAT_ONE);
    wr32(c, this.wrapping_add(LIGHTING_RIM), LIGHTING_FLOAT_RIM);
    this_full
}

// --- tWPIGD_*_LoadState (0x002be378, 0x002be3e0, 0x002be448, 0x002be4b0, 0x002be9d0). --------

/// `tWPInGameData_Mix_readFromReplayFrame` (0x002be378, `tWPIGD_Mix_LoadState`): read the mix
/// state's word at `+8` and base word from the replay frame, four bytes each.
pub fn wpigd_mix_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    wpigd_load_state(c, state_full, frame_full)
}

/// `tWPIGD_Ambience_LoadState` (0x002be3e0): the shared replay-frame load-state body.
pub fn wpigd_ambience_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    wpigd_load_state(c, state_full, frame_full)
}

/// `tWPIGD_Speech_LoadState` (0x002be448): the shared replay-frame load-state body.
pub fn wpigd_speech_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    wpigd_load_state(c, state_full, frame_full)
}

/// `tWPIGD_Camera_LoadState` (0x002be4b0): the shared replay-frame load-state body.
pub fn wpigd_camera_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    wpigd_load_state(c, state_full, frame_full)
}

/// `tWPIGD_SkyBox_LoadState` (0x002be9d0): the shared replay-frame load-state body.
pub fn wpigd_skybox_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    wpigd_load_state(c, state_full, frame_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_twpigd_screen_tint_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_screen_tint_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_twpigd_sun_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_sun_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_twpigd_lighting_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_lighting_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_twpigd_lighting_is_equal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_lighting_is_equal(c, arg(c, 0), arg(c, 1));
    done_ret(c, ra, r);
}

fn a_t_wpigd_lighting_pair_differs(c: &mut Cpu) {
    let v = t_wpigd_lighting_pair_differs(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_music_trigger_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_trigger_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_twpigd_mix_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_mix_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_t_wpigd_light_glow_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = t_wpigd_light_glow_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_twpigd_sky_box_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_sky_box_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_twpigd_surface_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_surface_blend(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_wpigd_lighting_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = wpigd_lighting_ctor(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_wpigd_mix_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpigd_mix_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_wpigd_ambience_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpigd_ambience_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_wpigd_speech_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpigd_speech_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_wpigd_camera_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpigd_camera_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_wpigd_skybox_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpigd_skybox_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_d1b8,
        a_twpigd_screen_tint_blend,
        "tWPIGD_ScreenTint_Blend",
    ),
    (0x002b_d378, a_twpigd_sun_blend, "tWPIGD_Sun_Blend"),
    (
        0x002b_d5a8,
        a_twpigd_lighting_blend,
        "tWPIGD_Lighting_Blend",
    ),
    (
        0x002b_de30,
        a_twpigd_lighting_is_equal,
        "tWPIGD_Lighting_IsEqual",
    ),
    (
        0x002b_b100,
        a_t_wpigd_lighting_pair_differs,
        "tWPIGD_Lighting_PairDiffers",
    ),
    (
        0x002b_cc00,
        a_music_trigger_blend,
        "tWPIGD_MusicTrigger_Blend",
    ),
    (0x002b_ccc8, a_twpigd_mix_blend, "tWPIGD_Mix_Blend"),
    (
        0x002b_d068,
        a_t_wpigd_light_glow_blend,
        "tWPIGD_LightGlow_Blend",
    ),
    (0x002b_d2e8, a_twpigd_sky_box_blend, "tWPIGD_SkyBox_Blend"),
    (0x002b_d518, a_twpigd_surface_blend, "tWPIGD_Surface_Blend"),
    (0x002b_c9b0, a_wpigd_lighting_ctor, "tWPIGD_Lighting_ctor"),
    (0x002b_e378, a_wpigd_mix_load_state, "tWPIGD_Mix_LoadState"),
    (
        0x002b_e3e0,
        a_wpigd_ambience_load_state,
        "tWPIGD_Ambience_LoadState",
    ),
    (
        0x002b_e448,
        a_wpigd_speech_load_state,
        "tWPIGD_Speech_LoadState",
    ),
    (
        0x002b_e4b0,
        a_wpigd_camera_load_state,
        "tWPIGD_Camera_LoadState",
    ),
    (
        0x002b_e9d0,
        a_wpigd_skybox_load_state,
        "tWPIGD_SkyBox_LoadState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `wpigd_2`).
    const GATE: u32 = DATA + 0x3c70;
    const MAGIC: u32 = 0x5e26_0015;

    /// Private fixture range `0x01dc_0000 .. 0x01e0_0000` (within RAM, below the stack).
    const BASE: u32 = 0x01dc_0000;
    const OBJ: u32 = BASE + 0x1000;
    const FRAME: u32 = BASE + 0x1800;
    const SRC: u32 = BASE + 0x2000;
    const VT: u32 = BASE + 0x3000;
    const VT2: u32 = BASE + 0x3400;
    const CTRL: u32 = BASE + 0x3f00;
    const CTRL_UNWIND_AT: u32 = CTRL;
    const CTRL_COUNT: u32 = CTRL + 4;
    const CTRL_VT_AT: u32 = CTRL + 8;
    const CTRL_NEW_VT: u32 = CTRL + 12;
    const RESULT: u32 = BASE + 0x3f80;
    const UNWIND_PC: u32 = 0x00de_ad00;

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

    fn t_bits(r: &mut Rng, seed: u32) -> u32 {
        match seed % 4 {
            0 => r.edge_f32(),
            1 => r.f32(2.0),
            2 => 0x3f80_0000,
            _ => r.next_u32(),
        }
    }

    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, mode: u32) {
        for i in 0..words {
            let v = match mode {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            };
            c.bus.write32(at.wrapping_add(4 * i), v);
        }
    }

    /// The miss hook: record the fake call, optionally repoint the vtable word at `CTRL_VT_AT`
    /// to `CTRL_NEW_VT` after the first call, and optionally unwind at `CTRL_UNWIND_AT`.
    fn miss_handler(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        fakes::fake_call(c, target);
        if n == 0 {
            let at = c.bus.read32(CTRL_VT_AT);
            if at != 0 {
                let vt = c.bus.read32(CTRL_NEW_VT);
                c.bus.write32(at, vt);
            }
        }
        if c.bus.read32(CTRL_UNWIND_AT) == n {
            c.pc = UNWIND_PC;
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        for i in 0..4 {
            c.bus.write32(CTRL + 4 * i, 0);
        }
        c.bus.write32(CTRL_UNWIND_AT, u32::MAX);
        c.bus.write64(RESULT, 0);
        c.hooks.miss = miss_handler;
        r
    }

    /// Install the notify slot of `vt` at `vt + 0x218`.
    fn put_notify(c: &mut Cpu, vt: u32, delta: i16, target: u32) {
        put16(c, vt + NOTIFY_SLOT, delta as u16);
        put32(c, vt + NOTIFY_SLOT + 4, target);
    }

    /// Install a replay read slot at `vt + 0x10`.
    fn put_read_slot(c: &mut Cpu, vt: u32, delta: i16, target: u32) {
        put16(c, vt + REPLAY_READ_SLOT, delta as u16);
        put32(c, vt + REPLAY_READ_SLOT + 4, target);
    }

    /// Two-call control words: unwind at call 0, 1 or never, and repoint the vtable after call 0
    /// on alternate seeds.
    fn arm_blend(c: &mut Cpu, seed: u32, vt_at: u32) {
        put32(
            c,
            CTRL_UNWIND_AT,
            match seed % 3 {
                0 => 0,
                1 => 1,
                _ => u32::MAX,
            },
        );
        if seed % 2 == 0 {
            put32(c, CTRL_VT_AT, vt_at);
            put32(c, CTRL_NEW_VT, VT2);
        }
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

    macro_rules! pair_u64 {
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

    fn fill_blend(c: &mut Cpu, r: &mut Rng, seed: u32, this: u32, source: u32) {
        fill(c, r, this, 0x100 / 4);
        fill(c, r, source, 0x100 / 4);
        fill(c, r, VT, 0x300 / 4);
        fill(c, r, VT2, 0x300 / 4);
        fill_floats(c, r, this, 0x100 / 4, seed % 3);
        fill_floats(c, r, source, 0x100 / 4, (seed / 3) % 3);
        let delta = delta_for(seed, r);
        let delta2 = delta_for(seed + 3, r);
        let target = if seed % 2 == 0 {
            fakes::FAKE
        } else {
            fakes::FAKE + 0x10
        };
        let target2 = if seed % 3 == 0 {
            fakes::FAKE + 0x20
        } else {
            fakes::FAKE + 0x10
        };
        put_notify(c, VT, delta, target);
        put_notify(c, VT2, delta2, target2);
        put32(c, this.wrapping_add(RECORD_VTABLE), VT);
        arm_blend(c, seed, this.wrapping_add(RECORD_VTABLE));
        c.g[A0][0] = high_bits(r, seed) | this as u64;
        c.g[A1][0] = high_bits(r, seed / 2) | source as u64;
        c.f[12] = t_bits(r, seed);
    }

    // --- tWPIGD_ScreenTint_Blend. --------------------------------------------------------------
    // Branches reached: both notify calls, the early unwind after call 0 and call 1 (custom miss
    // hook), the vtable reload before the blend loop (first call repoints it to VT2 on even
    // seeds), six pairs with key values read fresh after each target store; aliases key == this,
    // key == this+8/+0x10/+0x20 exercise reads of fields already written by earlier pairs.

    pair_void!(
        old_screen_tint,
        new_screen_tint,
        ssx3_ee::s08::f_002bd1b8__generated,
        a_twpigd_screen_tint_blend
    );

    #[test]
    fn twpigd_screen_tint_blend_boundary() {
        fakes::boundary(old_screen_tint, new_screen_tint, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_d1b8);
            let this = OBJ;
            let key = match seed % 5 {
                0 => this,
                1 => SRC,
                2 => this + 8,
                3 => this + 0x10,
                _ => this + 0x20,
            };
            fill_blend(c, &mut r, seed, this, key);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | key as u64;
        });
    }

    // --- tWPIGD_Sun_Blend. ---------------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), the vtable
    // reload before the tail pairs, six float pairs + integer pair + two tail pairs, with
    // aliases src == this/this+4/this+8/this+0x10 reading overwritten fields and fresh target
    // reads after each store.

    pair_void!(
        old_sun,
        new_sun,
        ssx3_ee::s08::f_002bd378__generated,
        a_twpigd_sun_blend
    );

    #[test]
    fn twpigd_sun_blend_boundary() {
        fakes::boundary(old_sun, new_sun, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_d378);
            let this = OBJ;
            let src = match seed % 5 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                3 => this + 0x10,
                _ => this + 8,
            };
            fill_blend(c, &mut r, seed, this, src);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
        });
    }

    // --- tWPIGD_Lighting_Blend. ----------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), vtable reload
    // before the scalar stores (repointed after call 0 on even seeds), the four unaligned
    // doubleword vector copies, the two blended scalar offsets with fresh target reads; aliases
    // p == this/this+4/this+8/this+0x10 overlap copied vectors and scalar sources.

    pair_void!(
        old_lighting_blend,
        new_lighting_blend,
        ssx3_ee::s08::f_002bd5a8__generated,
        a_twpigd_lighting_blend
    );

    #[test]
    fn twpigd_lighting_blend_boundary() {
        fakes::boundary(old_lighting_blend, new_lighting_blend, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_d5a8);
            let this = OBJ;
            let p = match seed % 5 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                3 => this + 8,
                _ => this + 0x10,
            };
            fill_blend(c, &mut r, seed, this, p);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | p as u64;
        });
    }

    // --- tWPIGD_Lighting_IsEqual. --------------------------------------------------------------
    // Branches reached: pair compare differing at pair 0..3 (break after each; either word
    // differs), all four pairs equal then first float unequal, then second float unequal, and
    // all equal returning 1; PS2-equal float variants (+0/-0, denormal/0) exercise c.eq.s.
    // Not reached: the call-unwind early exit of a PairDiffers call (the real generated callee
    // always returns; boundary fakes cannot intercept a function-table call).

    pair_u64!(
        old_is_equal,
        new_is_equal,
        ssx3_ee::s08::f_002bde30__generated,
        a_twpigd_lighting_is_equal
    );

    #[test]
    fn twpigd_lighting_is_equal_boundary() {
        fakes::boundary(old_is_equal, new_is_equal, 56, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_de30);
            let a = OBJ;
            let b = SRC;
            fill(c, &mut r, a, 0x80 / 4);
            fill(c, &mut r, b, 0x40 / 4);
            let mode = seed % 8;
            for i in 0..4usize {
                let (oa, ob) = LIGHTING_PAIR_OFFSETS[i];
                let equal = !(1..=4).contains(&mode) || i != (mode - 1) as usize;
                if equal {
                    let w0 = r.next_u32();
                    let w1 = r.next_u32();
                    put32(c, a + oa, w0);
                    put32(c, a + oa + 4, w1);
                    put32(c, b + ob, w0);
                    put32(c, b + ob + 4, w1);
                } else {
                    let w0 = r.next_u32();
                    let w1 = r.next_u32();
                    put32(c, a + oa, w0);
                    put32(c, a + oa + 4, w1);
                    if (seed / 8) % 2 == 0 {
                        put32(c, b + ob, w0 ^ (r.next_u32() | 1));
                        put32(c, b + ob + 4, w1);
                    } else {
                        put32(c, b + ob, w0);
                        put32(c, b + ob + 4, w1 ^ (r.next_u32() | 1));
                    }
                }
            }
            let eq_variants = [
                (0u32, 0u32),
                (0, 0x8000_0000),
                (1, 0),
                (0x3f80_0000, 0x3f80_0000),
            ];
            match mode {
                5 => {
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT, 0x3f80_0000);
                    put32(c, b + LIGHTING_IS_EQUAL_B_FLOAT, 0x4000_0000);
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT2, 0x3f80_0000);
                    put32(c, b + LIGHTING_IS_EQUAL_B_FLOAT2, 0x3f80_0000);
                }
                6 => {
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT, 0x3f80_0000);
                    put32(c, b + LIGHTING_IS_EQUAL_B_FLOAT, 0x3f80_0000);
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT2, 0x3f80_0000);
                    put32(c, b + LIGHTING_IS_EQUAL_B_FLOAT2, 0x4000_0000);
                }
                7 => {
                    let (x, y) = eq_variants[(seed as usize / 8) % eq_variants.len()];
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT, x);
                    put32(c, b + LIGHTING_IS_EQUAL_B_FLOAT, y);
                    let (u, v) = eq_variants[(seed as usize / 16) % eq_variants.len()];
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT2, u);
                    put32(c, b + LIGHTING_IS_EQUAL_B_FLOAT2, v);
                }
                _ => {
                    let v = r.next_u32();
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT, v);
                    put32(
                        c,
                        b + LIGHTING_IS_EQUAL_B_FLOAT,
                        if mode == 0 { v } else { r.next_u32() },
                    );
                    let v2 = r.next_u32();
                    put32(c, a + LIGHTING_IS_EQUAL_A_FLOAT2, v2);
                    put32(
                        c,
                        b + LIGHTING_IS_EQUAL_B_FLOAT2,
                        if mode == 0 { v2 } else { r.next_u32() },
                    );
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | a as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | b as u64;
        });
    }

    // --- tWPIGD_Lighting_PairDiffers. ----------------------------------------------------------
    // Branches reached: first word differs (second pair not read), first equal and second word
    // differs, both words equal. No guest calls in either body; `boundary_mapped` allows the
    // call-free leaf.

    pair_u64!(
        old_pair_differs,
        new_pair_differs,
        ssx3_ee::s08::f_002bb100__generated,
        a_t_wpigd_lighting_pair_differs
    );

    #[test]
    fn t_wpigd_lighting_pair_differs_boundary() {
        fakes::boundary_mapped(
            old_pair_differs,
            new_pair_differs,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_b100);
                let a = OBJ;
                let b = SRC;
                fill(c, &mut r, a, 8 / 4);
                fill(c, &mut r, b, 8 / 4);
                let a0 = r.next_u32();
                let a1 = r.next_u32();
                put32(c, a, a0);
                put32(c, a + 4, a1);
                match seed % 3 {
                    0 => {
                        put32(c, b, a0 ^ (r.next_u32() | 1));
                        put32(c, b + 4, r.next_u32());
                    }
                    1 => {
                        put32(c, b, a0);
                        put32(c, b + 4, a1 ^ (r.next_u32() | 1));
                    }
                    _ => {
                        put32(c, b, a0);
                        put32(c, b + 4, a1);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | a as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | b as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_MusicTrigger_Blend. ------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), vtable reload
    // between the two parameters, signed integer conversion and truncation of both blended
    // words; aliases p == this/this+4/this+8 read overwritten parameters and target words.

    pair_void!(
        old_music_trigger,
        new_music_trigger,
        ssx3_ee::s08::f_002bcc00__generated,
        a_music_trigger_blend
    );

    #[test]
    fn music_trigger_blend_boundary() {
        fakes::boundary(old_music_trigger, new_music_trigger, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_cc00);
            let this = OBJ;
            let p = match seed % 4 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                _ => this + 8,
            };
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, p, 0x100 / 4);
            fill(c, &mut r, VT, 0x300 / 4);
            fill(c, &mut r, VT2, 0x300 / 4);
            let delta = delta_for(seed, &mut r);
            let delta2 = delta_for(seed + 3, &mut r);
            let target = if seed % 2 == 0 {
                fakes::FAKE
            } else {
                fakes::FAKE + 0x10
            };
            let target2 = if seed % 3 == 0 {
                fakes::FAKE + 0x20
            } else {
                fakes::FAKE + 0x10
            };
            put_notify(c, VT, delta, target);
            put_notify(c, VT2, delta2, target2);
            put32(c, this.wrapping_add(RECORD_VTABLE), VT);
            arm_blend(c, seed, this.wrapping_add(RECORD_VTABLE));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | p as u64;
            c.f[12] = t_bits(&mut r, seed);
        });
    }

    // --- tWPIGD_Mix_Blend. ---------------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), vtable reload
    // before the value stores, signed integer conversion/truncation; aliases
    // target == this/this+4/this+8 with fresh target copy after the first store.

    pair_void!(
        old_mix,
        new_mix,
        ssx3_ee::s08::f_002bccc8__generated,
        a_twpigd_mix_blend
    );

    #[test]
    fn twpigd_mix_blend_boundary() {
        fakes::boundary(old_mix, new_mix, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_ccc8);
            let this = OBJ;
            let p = match seed % 4 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                _ => this + 8,
            };
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, p, 0x100 / 4);
            fill(c, &mut r, VT, 0x300 / 4);
            fill(c, &mut r, VT2, 0x300 / 4);
            let delta = delta_for(seed, &mut r);
            let delta2 = delta_for(seed + 3, &mut r);
            let target = if seed % 2 == 0 {
                fakes::FAKE
            } else {
                fakes::FAKE + 0x10
            };
            let target2 = if seed % 3 == 0 {
                fakes::FAKE + 0x20
            } else {
                fakes::FAKE + 0x10
            };
            put_notify(c, VT, delta, target);
            put_notify(c, VT2, delta2, target2);
            put32(c, this.wrapping_add(RECORD_VTABLE), VT);
            arm_blend(c, seed, this.wrapping_add(RECORD_VTABLE));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | p as u64;
            c.f[12] = t_bits(&mut r, seed);
        });
    }

    // --- tWPIGD_LightGlow_Blend. ---------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), the vtable read
    // fresh before the second notify, seven float pairs with fresh target reads; aliases
    // src == this/this+4/this+8/this+0x10 read overwritten fields.

    pair_void!(
        old_glow,
        new_glow,
        ssx3_ee::s08::f_002bd068__generated,
        a_t_wpigd_light_glow_blend
    );

    #[test]
    fn t_wpigd_light_glow_blend_boundary() {
        fakes::boundary(old_glow, new_glow, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_d068);
            let this = OBJ;
            let src = match seed % 5 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                3 => this + 8,
                _ => this + 0x10,
            };
            fill_blend(c, &mut r, seed, this, src);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
        });
    }

    // --- tWPIGD_SkyBox_Blend. ------------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), vtable reload
    // before the stores, blended value with fresh target read; aliases
    // other == this/this+4/this+8/this+0x10 (other+4 may overlap the record vtable/fields).

    pair_void!(
        old_sky_box,
        new_sky_box,
        ssx3_ee::s08::f_002bd2e8__generated,
        a_twpigd_sky_box_blend
    );

    #[test]
    fn twpigd_sky_box_blend_boundary() {
        fakes::boundary(old_sky_box, new_sky_box, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_d2e8);
            let this = OBJ;
            let other = match seed % 5 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                3 => this + 8,
                _ => this + 0x10,
            };
            fill_blend(c, &mut r, seed, this, other);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | other as u64;
        });
    }

    // --- tWPIGD_Surface_Blend. -----------------------------------------------------------------
    // Branches reached: both notify calls and both unwind exits (custom miss), vtable reload
    // before the stores, blended value with fresh target read; aliases
    // other == this/this+4/this+8/this+0x10.

    pair_void!(
        old_surface,
        new_surface,
        ssx3_ee::s08::f_002bd518__generated,
        a_twpigd_surface_blend
    );

    #[test]
    fn twpigd_surface_blend_boundary() {
        fakes::boundary(old_surface, new_surface, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_d518);
            let this = OBJ;
            let other = match seed % 5 {
                0 => this,
                1 => SRC,
                2 => this + 4,
                3 => this + 8,
                _ => this + 0x10,
            };
            fill_blend(c, &mut r, seed, this, other);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | other as u64;
        });
    }

    // --- tWPIGD_Lighting_ctor. -----------------------------------------------------------------
    // Branches reached: straight line, no calls or branches: vtable/travel stores, the 16-word
    // clear, the four gp-relative null-name pairs (gp shifted by 0..7 bytes so the unaligned
    // doubleword load/pair stores are exercised), the two 1.0/0.75 pairs, and the whole 64-bit
    // returned `this`. No caller fakes; `boundary_mapped` allows the call-free leaf.

    pair_u64!(
        old_ctor,
        new_ctor,
        ssx3_ee::s08::f_002bc9b0__generated,
        a_wpigd_lighting_ctor
    );

    #[test]
    fn wpigd_lighting_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c9b0);
                let this = OBJ;
                fill(c, &mut r, this, 0x100 / 4);
                let gp = GAME_GP.wrapping_add((seed % 8) as u32);
                c.g[GP][0] = gp as u64;
                let travel = match seed % 3 {
                    0 => (-99999.0f32).to_bits(),
                    1 => r.edge_f32(),
                    _ => r.next_u32(),
                };
                put32(c, gp.wrapping_sub(WPIGD_LIGHTING_TRAVEL_GP_OFFSET), travel);
                let name_addr = gp.wrapping_add(WPIGD_LIGHTING_NULL_NAME_GP_OFFSET);
                let name = full64(&mut r);
                for i in 0..8u32 {
                    c.bus
                        .write8(name_addr.wrapping_add(i), (name >> (8 * i)) as u8);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LoadState shared fixture and tests. ---------------------------------------------------
    // Every LoadState calls the replay frame's read slot twice (first sx(state+8), then the whole
    // incoming state pointer), re-reading the frame's vtable between calls. The fixture covers
    // both unwind exits (custom miss), the vtable repoint from VT to VT2 after call 0 on even
    // seeds, signed deltas, both fake targets, a state/frame alias (seed % 5 == 0), noncanonical
    // high halves on state/frame, and random a2/a3 leftovers.

    fn setup_load(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let state = if seed % 5 == 0 { FRAME } else { OBJ };
        fill(c, &mut r, OBJ, 0x40 / 4);
        fill(c, &mut r, FRAME, 0x40 / 4);
        fill(c, &mut r, VT, 0x40 / 4);
        fill(c, &mut r, VT2, 0x40 / 4);
        put32(c, FRAME, VT);
        let delta = delta_for(seed, &mut r);
        let delta2 = delta_for(seed + 3, &mut r);
        let target = if seed % 2 == 0 {
            fakes::FAKE
        } else {
            fakes::FAKE + 0x10
        };
        let target2 = if seed % 3 == 0 {
            fakes::FAKE + 0x20
        } else {
            fakes::FAKE + 0x10
        };
        put_read_slot(c, VT, delta, target);
        put_read_slot(c, VT2, delta2, target2);
        put32(
            c,
            CTRL_UNWIND_AT,
            match seed % 3 {
                0 => 0,
                1 => 1,
                _ => u32::MAX,
            },
        );
        if seed % 2 == 0 {
            put32(c, CTRL_VT_AT, FRAME);
            put32(c, CTRL_NEW_VT, VT2);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | state as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | FRAME as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_void!(
        old_mix_load,
        new_mix_load,
        ssx3_ee::s08::f_002be378__generated,
        a_wpigd_mix_load_state
    );

    #[test]
    fn wpigd_mix_load_state_boundary() {
        fakes::boundary(old_mix_load, new_mix_load, 48, &|c, seed| {
            setup_load(c, seed, 0x002b_e378);
        });
    }

    pair_void!(
        old_ambience_load,
        new_ambience_load,
        ssx3_ee::s08::f_002be3e0__generated,
        a_wpigd_ambience_load_state
    );

    #[test]
    fn wpigd_ambience_load_state_boundary() {
        fakes::boundary(old_ambience_load, new_ambience_load, 48, &|c, seed| {
            setup_load(c, seed, 0x002b_e3e0);
        });
    }

    pair_void!(
        old_speech_load,
        new_speech_load,
        ssx3_ee::s08::f_002be448__generated,
        a_wpigd_speech_load_state
    );

    #[test]
    fn wpigd_speech_load_state_boundary() {
        fakes::boundary(old_speech_load, new_speech_load, 48, &|c, seed| {
            setup_load(c, seed, 0x002b_e448);
        });
    }

    pair_void!(
        old_camera_load,
        new_camera_load,
        ssx3_ee::s08::f_002be4b0__generated,
        a_wpigd_camera_load_state
    );

    #[test]
    fn wpigd_camera_load_state_boundary() {
        fakes::boundary(old_camera_load, new_camera_load, 48, &|c, seed| {
            setup_load(c, seed, 0x002b_e4b0);
        });
    }

    pair_void!(
        old_skybox_load,
        new_skybox_load,
        ssx3_ee::s08::f_002be9d0__generated,
        a_wpigd_skybox_load_state
    );

    #[test]
    fn wpigd_skybox_load_state_boundary() {
        fakes::boundary(old_skybox_load, new_skybox_load, 48, &|c, seed| {
            setup_load(c, seed, 0x002b_e9d0);
        });
    }
}

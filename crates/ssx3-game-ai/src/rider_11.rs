//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-11`): `Rider_UpdateSlewedParams`,
//! `Rider_UpdateHeadingAndAudio`, `Rider_ComputeLOD`, `Rider_UpdateVisibility`,
//! `Rider_RenderModel`, `Rider_GetStartMarkerPos`, `Rider_IsSpinningFast` and
//! `Rider_UpdateDangerState`.
//!
//! The rider, the world and the draw context stay in guest RAM at their layout (register-level
//! code still reads them), through the named offsets below. Everything else (the slewed
//! values, the heading arithmetic, the level-of-detail ratio, the visibility flags) is Rust
//! values. Callees that are still register-level are `gcall`/`gvcall`s by address with exactly
//! the argument registers the old body set (the unset ones are zeroed); the floats they read
//! (`f12`) are set where the old body set them. The buffers they fill (the sine/cosine pair of
//! the level-of-detail ratio, the box record the visibility test builds) live in a scratch
//! frame below `sp` of the size the old frame gave them.
//!
//! Floats: all FPU code (`add.s`, `sub.s`, `mul.s`, `div.s`, `sqrt.s`, the compares) goes
//! through [`FpuF32`] in the old operation order; the one VU0 expression (the `z` lane of
//! the matrix-times-vector product in `Rider_ComputeLOD`: `mula`, `madda`, `madda`, `madd` on
//! the four rows) goes through [`VuF32`] lane by lane. The `.lit4` constants are read through
//! `gp` as the old bodies do.
//!
//! The visibility test's frustum walk keeps its VU0 macro code on the machine (`lqc2`, `ctc2`,
//! `vcallmsr`, `cfc2`): the microprogram it runs (the sphere-in-five-planes test, VU0 entry
//! 0x828) is VU0 code, not a game function.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the frustum loop, the old
//! frames (callee-saved register and FPR saves, the vector copies on the stack), VU0
//! register/accumulator leftovers, FPR and FCC leftovers, and the argument registers the old
//! bodies left stale for callees that do not read them. `f12` is set where the old body leaves
//! it for the next call. Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, gvcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `void Rider_UpdateSpeedAnims(Rider*)`.
const UPDATE_SPEED_ANIMS: u32 = 0x0012_0378;
/// `SSXAudioSystem* SSXAudioSystem_GetInstance(void)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `void SSXAudioSystem_UpdateRiderWorldPaint(SSXAudioSystem*, Rider*)`.
const AUDIO_UPDATE_RIDER_WORLD_PAINT: u32 = 0x0028_98a8;
/// `int Rider_IsOnGround(Rider*)`.
const IS_ON_GROUND: u32 = 0x0012_31a8;
/// `float Math_Atan(float)` (`f12`, answers in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
/// `void Math_SinCos(float angle, float* sin, float* cos)` (angle in `f12`).
const MATH_SINCOS: u32 = 0x0031_be50;
/// `void Rider_UpdateDangerState(Rider*)`.
const UPDATE_DANGER_STATE: u32 = 0x0012_2cf0;
/// `void Rider_ComputeLOD(Rider*)`.
const COMPUTE_LOD: u32 = 0x0012_1f30;
/// `void RiderModel_Render(Model*, int lod, int a, int b)`.
const RIDER_MODEL_RENDER: u32 = 0x0031_0640;
/// `PathData_FindMarker(table, type, id)` (`cPathSys_getStartpoint`).
const FIND_MARKER: u32 = 0x0026_b5e0;
/// `int DangerMan_GetRiderDanger(DangerMan*, int rider id)`.
const GET_RIDER_DANGER: u32 = 0x0010_1a10;
/// `int Rider_IsOnGround_Wrapper(Rider*)`.
const IS_ON_GROUND_WRAPPER: u32 = 0x0012_2cd0;
/// `int Rider_IsSpinningFast(Rider*)`.
const IS_SPINNING_FAST: u32 = 0x0012_2c98;
/// `RiderMetrix_ReturnZero(obj)`: told when the danger level changed.
const RETURN_ZERO: u32 = 0x0011_a0c0;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The 19 slewed values (`{ value, rate, target }`, 12 bytes each) from `+0x1f0`.
const R_SLEW_FIRST: u32 = 0x1f0;
const SLEW_STRIDE: u32 = 0xc;
const SLEW_COUNT: u32 = 19;
const SLEW_RATE: u32 = 0x4;
const SLEW_TARGET: u32 = 0x8;
/// The ground up vector (`mUp`, x y z words).
const R_UP: u32 = 0x370;
/// The rider's heading (radians) and its danger level.
const R_HEADING: u32 = 0x5b4;
const R_DANGER: u32 = 0x5b0;
/// The rider base object (its vtable pointer is its first word) and the slot that answers the
/// rider's position vector (`+0x28`).
const R_BASE: u32 = 0x6c0;
const BASE_SLOT_POSITION: u32 = 0x28 / 8;
/// The rider's start marker id and the object told of a danger change.
const R_START_ID: u32 = 0x86c;
const R_DANGER_LISTENER: u32 = 0x790;
/// The rider's skeleton model (`+0x780`), its model handler (`+0x77c`, whose box words are at
/// `+0x80`/`+0x90` and whose render state at `+0xd30`) and the level of detail (`+0x898`).
const R_SKELETON: u32 = 0x780;
const R_MODEL: u32 = 0x77c;
const R_LOD: u32 = 0x898;
/// The model record's two flag words (`+0xd30 + 0xa0`, `+0xa4`) the render reads, and the
/// rider's animation phase (`+0x2f4`, below 11 while the board is not in a trick).
const MODEL_STATE: u32 = 0xd30;
const MODEL_FLAG_A: u32 = 0xa0;
const MODEL_FLAG_B: u32 = 0xa4;
const R_PHASE: u32 = 0x2f4;
const PHASE_TRICK: i32 = 11;
/// The model handler's boxes the second visibility test uses.
const MODEL_BOX0: u32 = 0x80;
const MODEL_BOX1: u32 = 0x90;
/// The render flags: the on-screen flag (`+0xb18`) and the shadow flag (`+0xb1c`).
const R_ON_SCREEN: u32 = 0xb18;
const R_SHADOW: u32 = 0xb1c;
/// The rider's render flag, kind (7 while drawn) and visibility-block word.
const R_RENDER_FLAG: u32 = 0x884;
const R_RENDER_KIND: u32 = 0x880;
const R_VIS_BLOCK: u32 = 0xad0;
const RENDER_KIND_DRAWN: u32 = 7;
/// The rider handler's flag word (`+0x150`), the rider's two boxes (`+0x400` min, `+0x410` max)
/// and the bounding sphere (`+0x420`).
const R_HANDLER: u32 = 0x150;
const R_BOX_MIN: u32 = 0x400;
const R_BOX_MAX: u32 = 0x410;
const R_SPHERE: u32 = 0x420;
/// The rider's world position (`+0x110`), passed to the draw setter.
const R_POS: u32 = 0x110;
/// The rider's render matrix record (`+0x7c0`), passed to the render-state setter.
const R_RENDER_MATRIX: u32 = 0x7c0;

/// The world drawer (`gp - 0x854`): its method table is behind `+0x10d8`, its packet cursor
/// behind `+0xe84` (the cursor's word `+4` holds the draw flags).
const GP_DRAWER: u32 = 0x854;
const DRAWER_VT: u32 = 0x10d8;
const DRAWER_PACKET: u32 = 0xe84;
const PACKET_FLAGS: u32 = 0x4;
/// The method table's slots (`{ i16 delta; i16; fn }`, 8 bytes each; slot numbers): the view
/// matrix (`+0x118`), the view angle (`+0xe8`, answers in `f0`), the render-state setter
/// (`+0x228`) and the draw setter (`+0xd8`).
const VT_VIEW_MATRIX: u32 = 0x118 / 8;
const VT_VIEW_ANGLE: u32 = 0xe8 / 8;
const VT_SET_RENDER_STATE: u32 = 0x228 / 8;
const VT_SET_DRAW: u32 = 0xd8 / 8;
/// The method table's byte offsets the box test reads: the box builder (`+0x158`, takes the
/// result buffer first), the `this` adjustment of the box test (`+0x2e8`) and the box test
/// (`+0x2ec`).
const OFF_BOX_BUILD: u32 = 0x158;
const OFF_BOX_THIS: u32 = 0x2e8;
const OFF_BOX_TEST: u32 = 0x2ec;
/// The world singleton (`gp - 0x848`): its instance manager (`+0x84`), whose own manager
/// (`+0x84`) has a "shadows on" flag (`+0x14`), and whose occlusion list (`+0x8c`) holds the
/// instance count (`+0x10c`), the candidate mask (`+0x110`) and the instances from `+8`.
const GP_WORLD: u32 = 0x848;
const WORLD_INSTANCES_MAN: u32 = 0x84;
const MAN_SHADOW_MAN: u32 = 0x84;
const SHADOW_MAN_FLAG: u32 = 0x14;
const MAN_OCCLUSION: u32 = 0x8c;
const OCC_COUNT: u32 = 0x10c;
const OCC_MASK: u32 = 0x110;
const OCC_INSTANCES: u32 = 0x8;
/// An instance's five clip-plane quadwords (`+0x50..+0x9f`).
const INST_CLIP: u32 = 0x50;
/// The danger manager (`man + 0xc -> +0xa8`).
const MAN_DANGER_OBJ: u32 = 0xc;
const DANGER_OBJ_MAN: u32 = 0xa8;

/// The marker table and type `Rider_GetStartMarkerPos` asks for; the marker's position (x y z)
/// is at `+8`.
const MARKER_TABLE: u32 = 0x004d_33a0;
const MARKER_TYPE: u32 = 1;
const MARKER_POS: u32 = 0x8;

/// `.lit4` words (`gp`-relative): the heading targets (-pi/2 and pi/2), the arctangent offsets
/// (pi, pi), the wrap threshold and shift (pi, 2 pi), the lower wrap threshold and shift (-pi,
/// 2 pi), the smoothing factor (0.15), the level of detail scale (0.01) and the spin threshold
/// (0.925).
const LIT_HEADING_NEG: u32 = 0x790c;
const LIT_HEADING_POS: u32 = 0x7908;
const LIT_ATAN_ADD: u32 = 0x7904;
const LIT_ATAN_SUB: u32 = 0x7900;
const LIT_WRAP_HIGH: u32 = 0x78fc;
const LIT_WRAP_HIGH_SHIFT: u32 = 0x78f8;
const LIT_WRAP_LOW: u32 = 0x78f4;
const LIT_WRAP_LOW_SHIFT: u32 = 0x78f0;
const LIT_HEADING_SMOOTH: u32 = 0x78ec;
const LIT_LOD_SCALE: u32 = 0x78c4;
const LIT_SPIN_LIMIT: u32 = 0x78b4;

/// 6.0 and 10.0: the level-of-detail ratio thresholds.
const LOD_NEAR: FpuF32 = FpuF32(0x40c0_0000);
const LOD_FAR: FpuF32 = FpuF32(0x4120_0000);

/// The position record the draw setter is given the second time (a static, `0x4ff120`).
const RENDER_DEFAULT_POS: u32 = 0x004f_f120;

/// The microprogram address `vcallmsr` runs for the frustum test (VU0 `0x828`, as `0x828 / 8`
/// in `vi27`). `vf1..vf5` hold the planes, `vf6` the sphere.
const FRUSTUM_MICROPROGRAM: u32 = 0x828 >> 3;
const PLANES: usize = 5;

/// The scratch frames: the old frames' locals below their register saves. `Rider_ComputeLOD`
/// kept the sine/cosine pair at `sp+0x20` (frame locals reach `0x30`); the visibility test
/// kept the box record at `sp` (locals reach `0x40`).
const LOD_FRAME: u32 = 0x30;
const FR_SIN: u32 = 0x20;
const FR_COS: u32 = 0x24;
const VIS_FRAME: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// The sign-extended halfword at `a`, as a 32-bit value (a `this` adjustment).
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// The world drawer (`*(gp - 0x854)`).
fn drawer(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(GP_DRAWER))
}

/// The world singleton (`*(gp - 0x848)`).
fn world(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(GP_WORLD))
}

/// `gcall`, and the whole 64-bit `v0` (the old bodies test the full register).
fn gcall64(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_UpdateSlewedParams. -----------------------------------------------------------------

/// One slewed value: `x` moved to `target` by at most `rate` (above `target + rate`: `x - rate`;
/// below `target - rate`: `x + rate`; else `target`).
fn slew(x: FpuF32, rate: FpuF32, target: FpuF32) -> FpuF32 {
    if (target + rate).lt(x) {
        x - rate
    } else if x.lt(target - rate) {
        x + rate
    } else {
        target
    }
}

/// `void Rider_UpdateSlewedParams(Rider* r)` (0x1211f8): runs `Rider_UpdateSpeedAnims`, then
/// moves each of the 19 slewed values (`+0x1f0 + 12 * i`: value, rate at `+4`, target at `+8`)
/// toward its target by at most its rate.
pub fn rider_update_slewed_params(c: &mut Cpu, r: u32) -> R<()> {
    gcall(c, UPDATE_SPEED_ANIMS, [r])?;
    for i in 0..SLEW_COUNT {
        let slot = r.wrapping_add(R_SLEW_FIRST + SLEW_STRIDE * i);
        let x = rdf(c, slot);
        let rate = rdf(c, slot.wrapping_add(SLEW_RATE));
        let target = rdf(c, slot.wrapping_add(SLEW_TARGET));
        wrf(c, slot, slew(x, rate, target));
    }
    Ok(())
}

fn a_rider_update_slewed_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_slewed_params(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- Rider_UpdateHeadingAndAudio. --------------------------------------------------------------

/// `void Rider_UpdateHeadingAndAudio(Rider* r)` (0x121950): updates the audio system's world
/// paint for the rider; on the ground, turns the heading (`+0x5b4`) toward the direction of
/// the ground up vector's tilt: the target is the arctangent of the horizontal length over its
/// `z` (shifted by pi on the far side), or a quarter turn when `z` is zero; the heading moves
/// 0.15 of the shortest way round (the difference wrapped into -pi..pi). Then the danger state
/// is updated. `f12` holds the wrapped difference at that call (the old body leaves it there)
/// when the rider is on the ground.
pub fn rider_update_heading_and_audio(c: &mut Cpu, r: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, [r])?;
    gcall(c, AUDIO_UPDATE_RIDER_WORLD_PAINT, [audio, r])?;
    if gcall64(c, IS_ON_GROUND, [r])? != 0 {
        let x = rdf(c, r.wrapping_add(R_UP));
        let y = rdf(c, r.wrapping_add(R_UP + 4));
        let z = rdf(c, r.wrapping_add(R_UP + 8));
        let len = (x * x + y * y).sqrt();
        let zero = FpuF32::ZERO;
        let target = if !z.eq_s(zero) {
            let q = len.div(z);
            c.f[12] = q.0;
            gcall(c, MATH_ATAN, [0u32; 0])?;
            let atan = FpuF32(c.f[0]);
            if z.lt(zero) {
                if zero.lt(len) {
                    atan + lit(c, LIT_ATAN_ADD)
                } else {
                    atan - lit(c, LIT_ATAN_SUB)
                }
            } else {
                atan
            }
        } else if len.eq_s(zero) {
            len
        } else if zero.le(len) {
            lit(c, LIT_HEADING_POS)
        } else {
            lit(c, LIT_HEADING_NEG)
        };
        let old = rdf(c, r.wrapping_add(R_HEADING));
        let mut d = target - old;
        let high = lit(c, LIT_WRAP_HIGH);
        if high.lt(d) {
            d = d - lit(c, LIT_WRAP_HIGH_SHIFT);
        } else {
            let low = lit(c, LIT_WRAP_LOW);
            if d.lt(low) {
                d = d + lit(c, LIT_WRAP_LOW_SHIFT);
            }
        }
        let smooth = lit(c, LIT_HEADING_SMOOTH);
        wrf(c, r.wrapping_add(R_HEADING), old + d * smooth);
        c.f[12] = d.0;
    }
    gcall(c, UPDATE_DANGER_STATE, [r])?;
    Ok(())
}

fn a_rider_update_heading_and_audio(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_heading_and_audio(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- Rider_ComputeLOD. -------------------------------------------------------------------------

/// `void Rider_ComputeLOD(Rider* r)` (0x121f30): the rider's position (the base object's slot
/// `+0x28`) transformed by the drawer's view matrix gives a depth `z` (the `z` lane of the
/// matrix-times-vector product); the drawer's view angle `a` gives the ratio `sin a / cos a`;
/// `z * ratio * 0.01` below 6 is level of detail 0, below 10 level 1, else 2 (`+0x898`).
pub fn rider_compute_lod(c: &mut Cpu, r: u32) -> R<()> {
    framed(c, LOD_FRAME, |c, buf| {
        let d = drawer(c);
        let m = gvcall(c, d, DRAWER_VT, VT_VIEW_MATRIX, &[d])?;
        let base = r.wrapping_add(R_BASE);
        let v = gvcall(c, base, 0, BASE_SLOT_POSITION, &[base])?;
        // The z lane of `vf12 = M * v`: `mula.x`, `madda.y`, `madda.z`, `madd.w` on the rows.
        let vec = rdq(c, v);
        let m0 = rdq(c, m);
        let m1 = rdq(c, m.wrapping_add(0x10));
        let m2 = rdq(c, m.wrapping_add(0x20));
        let m3 = rdq(c, m.wrapping_add(0x30));
        let acc = m0[2] * vec[0];
        let acc = VuF32::madd(acc, m1[2], vec[1]);
        let acc = VuF32::madd(acc, m2[2], vec[2]);
        let z = FpuF32(VuF32::madd(acc, m3[2], vec[3]).0);

        let d = drawer(c);
        gvcall(c, d, DRAWER_VT, VT_VIEW_ANGLE, &[d])?;
        c.f[12] = c.f[0];
        gcall(c, MATH_SINCOS, [buf + FR_SIN, buf + FR_COS])?;
        let sin = rdf(c, buf + FR_SIN);
        let cos = rdf(c, buf + FR_COS);
        let ratio = sin.div(cos);
        let scale = lit(c, LIT_LOD_SCALE);
        let scaled = z * ratio * scale;
        let lod = if scaled.lt(LOD_NEAR) {
            0
        } else if scaled.lt(LOD_FAR) {
            1
        } else {
            2
        };
        wr32(c, r.wrapping_add(R_LOD), lod);
        Ok(())
    })
}

fn a_rider_compute_lod(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_compute_lod(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- Rider_UpdateVisibility. -------------------------------------------------------------------

/// One projection test of the box pair `(min, max)` through the drawer's method table: builds
/// the box record in `buf` (`+0x158`: result buffer first, then the drawer adjusted by its
/// delta), then asks the box test (`+0x2ec`: the drawer adjusted by `+0x2e8`, the two boxes,
/// the record). Answers whether the boxes are on screen (the test answers 1 when they are
/// outside; the old body tests the whole register).
fn box_on_screen(c: &mut Cpu, buf: u32, min: u32, max: u32) -> R<bool> {
    let d = drawer(c);
    let w = rd32(c, d.wrapping_add(DRAWER_VT));
    let this_delta = rd16s(c, w.wrapping_add(OFF_BOX_THIS));
    let build_delta = rd16s(c, w.wrapping_add(OFF_BOX_BUILD));
    let build = rd32(c, w.wrapping_add(OFF_BOX_BUILD + 4));
    gcall(c, build, [buf, d.wrapping_add(build_delta)])?;
    let test = rd32(c, w.wrapping_add(OFF_BOX_TEST));
    let outside = gcall64(c, test, [d.wrapping_add(this_delta), min, max, buf])?;
    Ok(outside ^ 1 != 0)
}

/// `int Rider_UpdateVisibility(Rider* r)` (0x122278): refreshes the on-screen flag (`+0xb18`)
/// and returns it. A rider that is not in the drawn render state (render flag 0, kind other
/// than 7, or the visibility-block word set) is off screen. Otherwise the projection test of
/// the rider's boxes (`+0x400`, `+0x410`) sets the flag; with a handler (`+0x150`) and the
/// rider off screen, the same test against the model handler's boxes (`+0x77c + 0x80/0x90`)
/// decides, and the flag is the answer. With no handler, the frustum test of the rider's sphere
/// (`+0x420`) against each candidate instance of the world's occlusion list (VU0 microprogram
/// 0x828: it answers `vi1 == 1` when the sphere is outside the instance's planes) clears the
/// flag when any instance hides it.
pub fn rider_update_visibility(c: &mut Cpu, r: u32) -> R<u32> {
    let off_screen = rd32(c, r.wrapping_add(R_RENDER_FLAG)) == 0
        || rd32(c, r.wrapping_add(R_RENDER_KIND)) != RENDER_KIND_DRAWN
        || rd32(c, r.wrapping_add(R_VIS_BLOCK)) != 0;
    if off_screen {
        wr32(c, r.wrapping_add(R_ON_SCREEN), 0);
        return Ok(0);
    }
    framed(c, VIS_FRAME, |c, buf| {
        let on = box_on_screen(c, buf, r.wrapping_add(R_BOX_MIN), r.wrapping_add(R_BOX_MAX))?;
        wr32(c, r.wrapping_add(R_ON_SCREEN), on as u32);
        if rd32(c, r.wrapping_add(R_HANDLER)) != 0 {
            if !on {
                let h = rd32(c, r.wrapping_add(R_MODEL));
                let on = box_on_screen(
                    c,
                    buf,
                    h.wrapping_add(MODEL_BOX0),
                    h.wrapping_add(MODEL_BOX1),
                )?;
                wr32(c, r.wrapping_add(R_ON_SCREEN), on as u32);
            }
            if rd32(c, r.wrapping_add(R_HANDLER)) != 0 {
                return Ok(rd32(c, r.wrapping_add(R_ON_SCREEN)));
            }
        }
        // No handler: the frustum test can clear the flag. It walks the world's candidate
        // list (the instances whose bit is set in the mask).
        let w = world(c);
        let man = rd32(c, w.wrapping_add(WORLD_INSTANCES_MAN));
        let list = rd32(c, man.wrapping_add(MAN_OCCLUSION));
        let count = rd32(c, list.wrapping_add(OCC_COUNT)) as i32;
        let mask = rd32(c, list.wrapping_add(OCC_MASK));
        let mut hidden = false;
        let mut i = 0i32;
        while i < count {
            if mask & (1u32 << (i & 31)) != 0 {
                let inst = rd32(
                    c,
                    list.wrapping_add(OCC_INSTANCES).wrapping_add(8 * i as u32),
                );
                for q in 0..PLANES {
                    c.lqc2(
                        1 + q,
                        inst.wrapping_add(INST_CLIP).wrapping_add(0x10 * q as u32),
                    );
                }
                c.lqc2(6, r.wrapping_add(R_SPHERE));
                // `vi27` (the microprogram address) comes from `a3`.
                c.g[A3][0] = sx(FRUSTUM_MICROPROGRAM);
                c.ctc2(7, 27);
                c.vu0().vnop();
                c.vu0().vnop();
                c.vcallmsr();
                c.cfc2(3, 1);
                if c.g[V1][0] == 1 {
                    hidden = true;
                    break;
                }
            }
            i += 1;
        }
        if hidden {
            wr32(c, r.wrapping_add(R_ON_SCREEN), 0);
        }
        Ok(rd32(c, r.wrapping_add(R_ON_SCREEN)))
    })
}

fn a_rider_update_visibility(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_visibility(c, arg(c, 0));
    done(c, ra, r);
}

// --- Rider_RenderModel. ------------------------------------------------------------------------

/// `void Rider_RenderModel(Rider* r)` (0x122448): when the rider is on screen (`+0xb18`),
/// computes the level of detail, sets the drawer's render state for the rider's matrix and its
/// draw flags (the packet cursor's flags with bits 2..6 cleared and 0x14 set), and renders the
/// skeleton model at the level of detail, with the two switches (the model handler's two flag
/// words, or "not in a trick" the animation phase `+0x2f4` >= 11), with `f12 = 0` at the draw
/// setter calls. Then, for every rider, refreshes the shadow flag (`+0xb1c`): unless the
/// world's shadow manager is on (`+0x14`) and the flag is off, it is set when the rider is off
/// screen or at level of detail 2, else cleared.
pub fn rider_render_model(c: &mut Cpu, r: u32) -> R<()> {
    if rd32(c, r.wrapping_add(R_ON_SCREEN)) != 0 {
        let m = rd32(c, r.wrapping_add(R_MODEL));
        let state = if m == 0 {
            0
        } else {
            m.wrapping_add(MODEL_STATE)
        };
        let flag_a = rd32(c, state.wrapping_add(MODEL_FLAG_A));
        let flag_b = rd32(c, state.wrapping_add(MODEL_FLAG_B));
        let in_trick = (rd32(c, r.wrapping_add(R_PHASE)) as i32) >= PHASE_TRICK;
        let switch_a = (flag_a != 0 || in_trick) as u32;
        let switch_b = (flag_b != 0 || in_trick) as u32;

        gcall(c, COMPUTE_LOD, [r])?;
        let d = drawer(c);
        gvcall(
            c,
            d,
            DRAWER_VT,
            VT_SET_RENDER_STATE,
            &[r.wrapping_add(R_RENDER_MATRIX), 1, d],
        )?;
        let d = drawer(c);
        c.f[12] = 0;
        let packet = rd32(c, d.wrapping_add(DRAWER_PACKET));
        let flags = rd32(c, packet.wrapping_add(PACKET_FLAGS));
        wr32(
            c,
            packet.wrapping_add(PACKET_FLAGS),
            (flags & 0xffff_ff83) | 0x14,
        );
        gvcall(c, d, DRAWER_VT, VT_SET_DRAW, &[r.wrapping_add(R_POS), d])?;
        let model = rd32(c, r.wrapping_add(R_SKELETON));
        let lod = rd32(c, r.wrapping_add(R_LOD));
        gcall(c, RIDER_MODEL_RENDER, [model, lod, switch_b, switch_a])?;
        let d = drawer(c);
        c.f[12] = 0;
        gvcall(c, d, DRAWER_VT, VT_SET_DRAW, &[RENDER_DEFAULT_POS, d])?;
    }
    // The shadow flag.
    let w = world(c);
    let man = rd32(c, w.wrapping_add(WORLD_INSTANCES_MAN));
    let shadow_man = rd32(c, man.wrapping_add(MAN_SHADOW_MAN));
    let shadows_on = rd32(c, shadow_man.wrapping_add(SHADOW_MAN_FLAG)) != 0;
    if !shadows_on || rd32(c, r.wrapping_add(R_SHADOW)) != 0 {
        let shadow =
            rd32(c, r.wrapping_add(R_ON_SCREEN)) == 0 || rd32(c, r.wrapping_add(R_LOD)) == 2;
        wr32(c, r.wrapping_add(R_SHADOW), shadow as u32);
    }
    Ok(())
}

fn a_rider_render_model(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_render_model(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- Rider_GetStartMarkerPos. ------------------------------------------------------------------

/// `Vec4* Rider_GetStartMarkerPos(Vec4* out, Rider* r)` (0x122c28): looks up the start marker
/// of the rider's id (type 1) and copies its position `(m+8, m+0xc, m+0x10)` to `out` with
/// `w = 1`; `out`. The words move in the old order (so an `out` overlapping the marker
/// behaves the same).
pub fn rider_get_start_marker_pos(c: &mut Cpu, out: u32, r: u32) -> R<u32> {
    let id = rd32(c, r.wrapping_add(R_START_ID));
    let m = gcall(c, FIND_MARKER, [MARKER_TABLE, MARKER_TYPE, id])?;
    let x = rd32(c, m.wrapping_add(MARKER_POS));
    wr32(c, out, x);
    let y = rd32(c, m.wrapping_add(MARKER_POS + 4));
    wr32(c, out.wrapping_add(4), y);
    let z = rd32(c, m.wrapping_add(MARKER_POS + 8));
    wr32(c, out.wrapping_add(0xc), FpuF32::ONE.0);
    wr32(c, out.wrapping_add(8), z);
    Ok(out)
}

fn a_rider_get_start_marker_pos(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_get_start_marker_pos(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

// --- Rider_IsSpinningFast. ---------------------------------------------------------------------

/// `int Rider_IsSpinningFast(Rider* r)` (0x122c98): whether the heading (`+0x5b4`) is outside
/// `-0.925 < x < 0.925`: at least the limit, or below its negation.
pub fn rider_is_spinning_fast(c: &mut Cpu, r: u32) -> bool {
    let x = rdf(c, r.wrapping_add(R_HEADING));
    let limit = lit(c, LIT_SPIN_LIMIT);
    limit.le(x) || x.lt(-limit)
}

fn a_rider_is_spinning_fast(c: &mut Cpu) {
    let v = rider_is_spinning_fast(c, arg(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

// --- Rider_UpdateDangerState. ------------------------------------------------------------------

/// `void Rider_UpdateDangerState(Rider* r)` (0x122cf0): asks the danger manager for the rider's
/// danger level (by the rider's id) and stores it (`+0x5b0`); with no danger, a rider on the
/// ground that is spinning fast counts as level 1. When the stored level differs from the old
/// one, the danger listener (`+0x790`) is told.
pub fn rider_update_danger_state(c: &mut Cpu, r: u32) -> R<()> {
    let w = world(c);
    let man = rd32(c, w.wrapping_add(WORLD_INSTANCES_MAN));
    let id = rd32(c, r.wrapping_add(R_START_ID));
    let obj = rd32(c, man.wrapping_add(MAN_DANGER_OBJ));
    let before = rd32(c, r.wrapping_add(R_DANGER));
    let danger_man = rd32(c, obj.wrapping_add(DANGER_OBJ_MAN));
    let danger = gcall64(c, GET_RIDER_DANGER, [danger_man, id])?;
    wr32(c, r.wrapping_add(R_DANGER), danger as u32);
    if danger == 0
        && gcall64(c, IS_ON_GROUND_WRAPPER, [r])? != 0
        && gcall64(c, IS_SPINNING_FAST, [r])? != 0
    {
        wr32(c, r.wrapping_add(R_DANGER), 1);
    }
    let now = rd32(c, r.wrapping_add(R_DANGER));
    if before != now {
        let listener = rd32(c, r.wrapping_add(R_DANGER_LISTENER));
        gcall(c, RETURN_ZERO, [listener])?;
    }
    Ok(())
}

fn a_rider_update_danger_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_danger_state(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_11f8,
        a_rider_update_slewed_params,
        "Rider_UpdateSlewedParams",
    ),
    (
        0x0012_1950,
        a_rider_update_heading_and_audio,
        "Rider_UpdateHeadingAndAudio",
    ),
    (0x0012_1f30, a_rider_compute_lod, "Rider_ComputeLOD"),
    (
        0x0012_2278,
        a_rider_update_visibility,
        "Rider_UpdateVisibility",
    ),
    (0x0012_2448, a_rider_render_model, "Rider_RenderModel"),
    (
        0x0012_2c28,
        a_rider_get_start_marker_pos,
        "Rider_GetStartMarkerPos",
    ),
    (
        0x0012_2c98,
        a_rider_is_spinning_fast,
        "Rider_IsSpinningFast",
    ),
    (
        0x0012_2cf0,
        a_rider_update_danger_state,
        "Rider_UpdateDangerState",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA, GAME_GP};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6400;
    const MAGIC: u32 = 0x5e07_0040;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x20000;
    const DRAWER: u32 = DATA + 0x22000;
    const WTAB: u32 = DATA + 0x24000;
    const VT2: u32 = DATA + 0x25000;
    const PACKET: u32 = DATA + 0x25100;
    const MAT: u32 = DATA + 0x25200;
    const VEC: u32 = DATA + 0x25300;
    const WORLD_OBJ: u32 = DATA + 0x25400;
    const MAN: u32 = DATA + 0x25440;
    const SHADOW_MAN: u32 = DATA + 0x25480;
    const LIST: u32 = DATA + 0x25500;
    const INSTANCES: u32 = DATA + 0x26000;
    const MODEL: u32 = DATA + 0x27000;
    const MARKER: u32 = DATA + 0x27200;
    const OUT: u32 = DATA + 0x27300;
    const DANGER_OBJ: u32 = DATA + 0x27400;
    const DANGER_MAN: u32 = DATA + 0x27440;
    /// Where the wrappers store the old and the typed `v0`.
    const RES: u32 = DATA + 0x27f00;
    /// Scripted answers of the methods behind the `FAKE` addresses: per method `k` (target
    /// `FAKE + 0x10 * k`) flags (bit 0: a `v0` answer, bit 1: an `f0` answer), the `v0` answers
    /// (first and second call), the `f0` answer and the call counter.
    const ANS_FLAGS: u32 = DATA + 0x28000;
    const ANS_V: u32 = DATA + 0x28100;
    const ANS_F: u32 = DATA + 0x28200;
    const ANS_N: u32 = DATA + 0x28300;
    /// The words the direct fakes answer from.
    const FX_GROUND: u32 = DATA + 0x28400;
    const FX_WRAPPER: u32 = DATA + 0x28404;
    const FX_SPIN: u32 = DATA + 0x28408;
    const FX_DANGER: u32 = DATA + 0x2840c;
    const FX_MARKER: u32 = DATA + 0x28410;

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// The methods behind the `FAKE` addresses: logged like every fake call, then answered
    /// from the script (`v0` and `f0`).
    fn miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        let k = target.wrapping_sub(fakes::FAKE) / 0x10;
        if target >= fakes::FAKE && k < 16 {
            let flags = c.bus.read32(ANS_FLAGS + 4 * k);
            let n = c.bus.read32(ANS_N + 4 * k);
            c.bus.write32(ANS_N + 4 * k, n + 1);
            if flags & 1 != 0 {
                let v = c.bus.read32(ANS_V + 8 * k + 4 * n.min(1));
                c.g[V0][0] = sx(v);
            }
            if flags & 2 != 0 {
                c.f[0] = c.bus.read32(ANS_F + 4 * k);
            }
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_speed_anims s00 OVERRIDE_00120378 f_00120378__generated |c| { 0 }
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| { DATA + 0x2340 }
        fake_audio_paint s07 OVERRIDE_002898A8 f_002898a8__generated |c| { 0 }
        fake_on_ground s00 OVERRIDE_001231A8 f_001231a8__generated |c| { c.bus.read32(FX_GROUND) }
        fake_wrapper s00 OVERRIDE_00122CD0 f_00122cd0__generated |c| { c.bus.read32(FX_WRAPPER) }
        fake_spinning s00 OVERRIDE_00122C98 f_00122c98__generated |c| { c.bus.read32(FX_SPIN) }
        fake_rider_danger s00 OVERRIDE_00101A10 f_00101a10__generated |c| { c.bus.read32(FX_DANGER) }
        fake_return_zero s00 OVERRIDE_0011A0C0 f_0011a0c0__generated |c| { 0 }
        fake_find_marker s07 OVERRIDE_0026B5E0 f_0026b5e0__generated |c| { c.bus.read32(FX_MARKER) }
        fake_danger_state s00 OVERRIDE_00122CF0 f_00122cf0__generated |c| { 0 }
        fake_compute_lod s00 OVERRIDE_00121F30 f_00121f30__generated |c| { 0 }
        fake_model_render s10 OVERRIDE_00310640 f_00310640__generated |c| { 0 }
        // The arctangent of `f12` (a function of its argument alone).
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let y = f32::from_bits(c.f[12]).atan();
            c.f[0] = if y.is_finite() { y.to_bits() } else { 0 };
            0
        }
        // The sine and cosine of `f12` through the two pointers; pi/2 has an exact zero cosine.
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            let bits = c.f[12];
            let (mut s, mut co) = f32::from_bits(bits).sin_cos();
            if !s.is_finite() || !co.is_finite() {
                s = 0.0;
                co = 1.0;
            }
            if bits == 0x3fc9_0fdb {
                co = 0.0;
            }
            c.bus.write32(a0, s.to_bits());
            c.bus.write32(a1, co.to_bits());
            0
        }
    }

    /// A scrambled machine at the entry, the game image (the `.lit4` constants), the fakes
    /// armed, the script's methods behind `miss` and random words in the rider.
    fn machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x5e07_0040_0000 ^ entry as u64, 0);
        elf_image(c);
        arm(c);
        c.hooks.miss = miss;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for k in 0..16 {
            c.bus.write32(ANS_FLAGS + 4 * k, 0);
            c.bus.write32(ANS_N + 4 * k, 0);
        }
        for off in (0..0xb40).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(RIDER + off, w);
        }
        r
    }

    fn put_vec(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    fn pick<T: Copy>(r: &mut Rng, xs: &[T]) -> T {
        xs[(r.next_u32() as usize) % xs.len()]
    }

    /// A signed halfword delta, a multiple of 4 (the `this` adjustment of a method).
    fn delta(r: &mut Rng) -> u16 {
        (((r.next_u32() % 0x100) as i16 - 0x80) * 4) as u16
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    // --- Rider_UpdateSlewedParams. ---------------------------------------------------------

    fn slewed_old(c: &mut Cpu) {
        ssx3_ee::s00::f_001211f8__generated(c);
    }

    fn slewed_new(c: &mut Cpu) {
        a_rider_update_slewed_params(c);
    }

    /// By seed, each of the 19 values: far above, far below, inside the band, exactly on its
    /// two edges, or an edge float; rates positive, zero, or an edge float. Every branch of
    /// the slew both ways in each slot. Not reachable: none.
    #[test]
    fn rider_update_slewed_params_boundary() {
        fakes::boundary_mapped(
            slewed_old,
            slewed_new,
            500,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1211f8);
                for i in 0..SLEW_COUNT {
                    let slot = RIDER + R_SLEW_FIRST + SLEW_STRIDE * i;
                    let rate = match r.next_u32() % 6 {
                        0 => 0,
                        1 => r.edge_f32(),
                        _ => r.f32(2.0) & 0x7fff_ffff,
                    };
                    let target = r.f32(10.0);
                    let (rf, tf) = (f32::from_bits(rate), f32::from_bits(target));
                    let x = match r.next_u32() % 7 {
                        0 => (tf + rf * 3.0 + 1.0).to_bits(),
                        1 => (tf - rf * 3.0 - 1.0).to_bits(),
                        2 => (tf + rf * 0.5).to_bits(),
                        3 => (tf + rf).to_bits(),
                        4 => (tf - rf).to_bits(),
                        5 => r.edge_f32(),
                        _ => r.f32(12.0),
                    };
                    c.bus.write32(slot, x);
                    c.bus.write32(slot + SLEW_RATE, rate);
                    c.bus.write32(slot + SLEW_TARGET, target);
                }
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_UpdateHeadingAndAudio. ------------------------------------------------------

    fn heading_old(c: &mut Cpu) {
        ssx3_ee::s00::f_00121950__generated(c);
    }

    fn heading_new(c: &mut Cpu) {
        a_rider_update_heading_and_audio(c);
    }

    /// By seed: off the ground (1 in 5: only the audio calls and the danger update), on the
    /// ground with the up vector's `z` zero (+0 or -0), with its horizontal length zero (the
    /// target is the length) or positive (the target is +pi/2); with `z` positive (the
    /// arctangent as it is) or negative (shifted by +pi with a positive length, or -pi with a
    /// zero length); the old heading anywhere in +-7 so the wrapped difference falls above pi
    /// (-2 pi), below -pi (+2 pi) or between. Not reachable: a negative horizontal length (the
    /// square root of a sum of squares), so the -pi/2 target is not reached.
    #[test]
    fn rider_update_heading_and_audio_boundary() {
        fakes::boundary_mapped(
            heading_old,
            heading_new,
            800,
            &|c, seed| {
                let mut r = machine(c, seed, 0x121950);
                let ground = if seed % 5 == 0 {
                    0
                } else {
                    pick(&mut r, &[1u32, 1, 2, 0x8000_0000])
                };
                c.bus.write32(FX_GROUND, ground);
                let (x, y) = match r.next_u32() % 5 {
                    0 => (0, 0),
                    1 => (0x8000_0000, 0),
                    2 => (r.f32(1.0), 0),
                    3 => (r.edge_f32(), r.f32(1.0)),
                    _ => (r.f32(1.0), r.f32(1.0)),
                };
                let z = match r.next_u32() % 7 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => r.f32(1.0) & 0x7fff_ffff,
                    3 => r.f32(1.0) | 0x8000_0000,
                    4 => r.edge_f32(),
                    5 => r.f32(0.01),
                    _ => r.f32(2.0),
                };
                c.bus.write32(RIDER + R_UP, x);
                c.bus.write32(RIDER + R_UP + 4, y);
                c.bus.write32(RIDER + R_UP + 8, z);
                let old = r.f32(7.0);
                c.bus.write32(RIDER + R_HEADING, old);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_ComputeLOD. -----------------------------------------------------------------

    fn lod_old(c: &mut Cpu) {
        ssx3_ee::s00::f_00121f30__generated(c);
    }

    fn lod_new(c: &mut Cpu) {
        a_rider_compute_lod(c);
    }

    /// By seed: the product's scale 1, 10, 100 or 1000 and the view angle zero, pi/2 (an exact
    /// zero cosine: the division by zero), a few fixed angles or random ones, so the scaled
    /// ratio falls below 6 (level 0), between 6 and 10 (level 1) and above (level 2), either
    /// sign; an edge float in the vector now and then. Not reachable: none.
    #[test]
    fn rider_compute_lod_boundary() {
        fakes::boundary_mapped(
            lod_old,
            lod_new,
            800,
            &|c, seed| {
                let mut r = machine(c, seed, 0x121f30);
                c.bus.write32(GAME_GP - GP_DRAWER, DRAWER);
                c.bus.write32(DRAWER + DRAWER_VT, WTAB);
                // Method k = 1: the view matrix; k = 2: the base's position; k = 3: the angle.
                c.bus.write16(WTAB + 0x118, delta(&mut r));
                c.bus.write32(WTAB + 0x11c, fakes::FAKE + 0x10);
                c.bus.write16(WTAB + 0xe8, delta(&mut r));
                c.bus.write32(WTAB + 0xec, fakes::FAKE + 0x30);
                c.bus.write32(RIDER + R_BASE, VT2);
                c.bus.write16(VT2 + 0x28, delta(&mut r));
                c.bus.write32(VT2 + 0x2c, fakes::FAKE + 0x20);
                c.bus.write32(ANS_FLAGS + 4, 1);
                c.bus.write32(ANS_V + 8, MAT);
                c.bus.write32(ANS_V + 12, MAT);
                c.bus.write32(ANS_FLAGS + 8, 1);
                c.bus.write32(ANS_V + 16, VEC);
                c.bus.write32(ANS_V + 20, VEC);
                let angle = match r.next_u32() % 8 {
                    0 => 0,
                    1 => 0x3fc9_0fdb,
                    2 => 0x3f00_0000,
                    3 => 0xbf33_3333,
                    4 => 0x3f99_999a,
                    5 => 0xbf80_0000,
                    6 => r.edge_f32(),
                    _ => r.f32(1.5),
                };
                c.bus.write32(ANS_FLAGS + 12, 2);
                c.bus.write32(ANS_F + 12, angle);
                let range = [1.0f32, 10.0, 100.0, 1000.0][(seed % 4) as usize];
                for q in 0..4 {
                    let row = [r.f32(range), r.f32(range), r.f32(range), r.f32(range)];
                    put_vec(c, MAT + 0x10 * q, row);
                }
                let mut v = [r.f32(range), r.f32(range), r.f32(range), r.f32(range)];
                if seed % 7 == 0 {
                    v[(r.next_u32() % 4) as usize] = r.edge_f32();
                }
                put_vec(c, VEC, v);
                c.bus.write32(RIDER + R_LOD, r.next_u32());
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_RenderModel. ----------------------------------------------------------------

    fn render_old(c: &mut Cpu) {
        ssx3_ee::s00::f_00122448__generated(c);
    }

    fn render_new(c: &mut Cpu) {
        a_rider_render_model(c);
    }

    /// By seed: off screen (1 in 3: only the shadow flag), on screen with the model record
    /// null (the words read at 0xa0/0xa4) or set, each flag word zero or not, the animation
    /// phase below and above 11 (each switch both ways), the packet's flags random; the shadow
    /// manager's flag 0/1, the old shadow flag 0/1, the level of detail 0..3 (2 in one in
    /// four) (every branch of the shadow flag). Not reachable: none.
    #[test]
    fn rider_render_model_boundary() {
        fakes::boundary_mapped(
            render_old,
            render_new,
            800,
            &|c, seed| {
                let mut r = machine(c, seed, 0x122448);
                c.bus.write32(GAME_GP - GP_DRAWER, DRAWER);
                c.bus.write32(GAME_GP - GP_WORLD, WORLD_OBJ);
                c.bus.write32(DRAWER + DRAWER_VT, WTAB);
                c.bus.write32(DRAWER + DRAWER_PACKET, PACKET);
                c.bus.write32(PACKET + PACKET_FLAGS, r.next_u32());
                c.bus.write16(WTAB + 0x228, delta(&mut r));
                c.bus.write32(WTAB + 0x22c, fakes::FAKE + 0x10);
                c.bus.write16(WTAB + 0xd8, delta(&mut r));
                c.bus.write32(WTAB + 0xdc, fakes::FAKE + 0x20);
                c.bus.write32(WORLD_OBJ + WORLD_INSTANCES_MAN, MAN);
                c.bus.write32(MAN + MAN_SHADOW_MAN, SHADOW_MAN);
                c.bus
                    .write32(SHADOW_MAN + SHADOW_MAN_FLAG, r.next_u32() % 2);
                let on_screen = if seed % 3 == 0 { 0 } else { r.next_u32() % 3 };
                c.bus.write32(RIDER + R_ON_SCREEN, on_screen);
                c.bus.write32(RIDER + R_SHADOW, r.next_u32() % 2);
                let model = if r.next_u32() % 3 == 0 { 0 } else { MODEL };
                c.bus.write32(RIDER + R_MODEL, model);
                let flag = |r: &mut Rng| {
                    if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    }
                };
                let (fa, fb) = (flag(&mut r), flag(&mut r));
                c.bus.write32(MODEL + MODEL_STATE + MODEL_FLAG_A, fa);
                c.bus.write32(MODEL + MODEL_STATE + MODEL_FLAG_B, fb);
                let (la, lb) = (flag(&mut r), flag(&mut r));
                c.bus.write32(0xa0, la);
                c.bus.write32(0xa4, lb);
                let phase = pick(&mut r, &[0u32, 5, 10, 11, 12, 30, 0xffff_fff0]);
                c.bus.write32(RIDER + R_PHASE, phase);
                c.bus.write32(RIDER + R_SKELETON, r.next_u32());
                let lod = if r.next_u32() % 4 == 0 {
                    2
                } else {
                    r.next_u32() % 4
                };
                c.bus.write32(RIDER + R_LOD, lod);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_UpdateVisibility. -----------------------------------------------------------

    fn visibility_old(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s00::f_00122278__generated);
    }

    fn visibility_new(c: &mut Cpu) {
        store_v0(c, a_rider_update_visibility);
    }

    /// The frustum microprogram: `vi1 = vi14` (run by the reference interpreter); `vi14` is
    /// what the fixture wants the test to answer.
    fn put_frustum_microprogram(c: &mut Cpu, answer: u32) {
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_ps2::vu::reference::run_program);
        let at = 0x1100_0000 + 0x828;
        c.bus.write32(at, 0x8000_7070); // IADD vi1, vi14, vi0
        c.bus.write32(at + 4, 0x4000_02ff); // NOP, E
        c.g[14][0] = answer as u64;
        c.ctc2(14, 14);
    }

    /// By seed: the render flag 0, the kind other than 7, the visibility-block word set (each an
    /// early off-screen return) or drawn; the box test answering 1 (outside), 0, 2 or a large
    /// value (inside), first and second; a handler flag set or not (with it: first test on
    /// screen, or off screen and the second test deciding; without: the frustum walk with no
    /// instances, masks with no bit set, the first bit, other bits, and the microprogram
    /// answering 1 (hidden), 0 or 2), instance counts 0..4 and negative ones. Not reachable: a
    /// count above 32 (the mask repeats; the loop is the same) and a handler flag that a
    /// callee clears between the two reads.
    #[test]
    fn rider_update_visibility_boundary() {
        fakes::boundary_mapped(
            visibility_old,
            visibility_new,
            1200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x122278);
                put_frustum_microprogram(c, pick(&mut r, &[0u32, 1, 1, 2]));
                c.bus.write32(GAME_GP - GP_DRAWER, DRAWER);
                c.bus.write32(GAME_GP - GP_WORLD, WORLD_OBJ);
                c.bus.write32(DRAWER + DRAWER_VT, WTAB);
                c.bus.write16(WTAB + OFF_BOX_BUILD, delta(&mut r));
                c.bus.write32(WTAB + OFF_BOX_BUILD + 4, fakes::FAKE + 0x10);
                c.bus.write16(WTAB + OFF_BOX_THIS, delta(&mut r));
                c.bus.write32(WTAB + OFF_BOX_TEST, fakes::FAKE + 0x20);
                c.bus.write32(ANS_FLAGS + 8, 1);
                let answer = |r: &mut Rng| pick(r, &[0u32, 1, 1, 2, 0x7fff_ffff]);
                let (a0, a1) = (answer(&mut r), answer(&mut r));
                c.bus.write32(ANS_V + 16, a0);
                c.bus.write32(ANS_V + 20, a1);
                let early = r.next_u32() % 5;
                c.bus
                    .write32(RIDER + R_RENDER_FLAG, if early == 0 { 0 } else { 1 });
                c.bus.write32(
                    RIDER + R_RENDER_KIND,
                    if early == 1 { 3 } else { RENDER_KIND_DRAWN },
                );
                c.bus
                    .write32(RIDER + R_VIS_BLOCK, if early == 2 { 5 } else { 0 });
                c.bus.write32(RIDER + R_ON_SCREEN, r.next_u32());
                let handler = r.next_u32() % 2;
                c.bus.write32(RIDER + R_HANDLER, handler);
                c.bus.write32(RIDER + R_MODEL, MODEL);
                let sphere = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                put_vec(c, RIDER + R_SPHERE, sphere);
                c.bus.write32(WORLD_OBJ + WORLD_INSTANCES_MAN, MAN);
                c.bus.write32(MAN + MAN_OCCLUSION, LIST);
                let count = pick(&mut r, &[0i32, 1, 2, 3, 4, -1, -5]);
                c.bus.write32(LIST + OCC_COUNT, count as u32);
                let x = r.next_u32();
                let mask = pick(&mut r, &[0u32, 1, 2, 4, 6, x & 0xf, x | 1, 0xffff_ffff]);
                c.bus.write32(LIST + OCC_MASK, mask);
                for i in 0..4u32 {
                    let inst = INSTANCES + 0x100 * i;
                    c.bus.write32(LIST + OCC_INSTANCES + 8 * i, inst);
                    for q in 0..5u32 {
                        let plane = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                        put_vec(c, inst + INST_CLIP + 0x10 * q, plane);
                    }
                }
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_GetStartMarkerPos. ----------------------------------------------------------

    fn marker_old(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s00::f_00122c28__generated);
    }

    fn marker_new(c: &mut Cpu) {
        store_v0(c, a_rider_get_start_marker_pos);
    }

    /// By seed: random marker words; the destination apart from the marker, or overlapping it
    /// (the marker's own position words, 4 bytes below, 4 above), so the order of the loads and
    /// stores shows. Not reachable: none.
    #[test]
    fn rider_get_start_marker_pos_boundary() {
        fakes::boundary_mapped(
            marker_old,
            marker_new,
            400,
            &|c, seed| {
                let mut r = machine(c, seed, 0x122c28);
                c.bus.write32(FX_MARKER, MARKER);
                for i in 0..10u32 {
                    let w = r.next_u32();
                    c.bus.write32(MARKER + 4 * i, w);
                }
                c.bus.write32(RIDER + R_START_ID, r.next_u32());
                let out = match seed % 5 {
                    0 => MARKER + 8,
                    1 => MARKER + 4,
                    2 => MARKER + 0xc,
                    _ => OUT,
                };
                c.g[A0][0] = sx(out);
                c.g[A1][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_IsSpinningFast. -------------------------------------------------------------

    fn spinning_old(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s00::f_00122c98__generated);
    }

    fn spinning_new(c: &mut Cpu) {
        store_v0(c, a_rider_is_spinning_fast);
    }

    /// By seed: the heading far inside, exactly at and just beside the limit and its negation,
    /// beyond them, and edge floats. Both outcomes of both compares. Not reachable: none.
    #[test]
    fn rider_is_spinning_fast_boundary() {
        fakes::boundary_mapped(
            spinning_old,
            spinning_new,
            400,
            &|c, seed| {
                let mut r = machine(c, seed, 0x122c98);
                let limit = 0x3f6c_d22cu32;
                let x = match r.next_u32() % 9 {
                    0 => limit,
                    1 => limit | 0x8000_0000,
                    2 => limit + 1,
                    3 => limit - 1,
                    4 => (limit + 1) | 0x8000_0000,
                    5 => (limit - 1) | 0x8000_0000,
                    6 => r.edge_f32(),
                    7 => r.f32(3.0),
                    _ => r.f32(0.5),
                };
                c.bus.write32(RIDER + R_HEADING, x);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_UpdateDangerState. ----------------------------------------------------------

    fn danger_old(c: &mut Cpu) {
        ssx3_ee::s00::f_00122cf0__generated(c);
    }

    fn danger_new(c: &mut Cpu) {
        a_rider_update_danger_state(c);
    }

    /// By seed: the manager's answer zero (then the ground wrapper answering 0, 1 or 2 and the
    /// spin test answering 0 or 1: level 1 or not) or 1..3, the old stored level equal to the
    /// new one or not (the listener told or not). Not reachable: none.
    #[test]
    fn rider_update_danger_state_boundary() {
        fakes::boundary_mapped(
            danger_old,
            danger_new,
            600,
            &|c, seed| {
                let mut r = machine(c, seed, 0x122cf0);
                c.bus.write32(GAME_GP - GP_WORLD, WORLD_OBJ);
                c.bus.write32(WORLD_OBJ + WORLD_INSTANCES_MAN, MAN);
                c.bus.write32(MAN + MAN_DANGER_OBJ, DANGER_OBJ);
                c.bus.write32(DANGER_OBJ + DANGER_OBJ_MAN, DANGER_MAN);
                let danger = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() % 4
                };
                c.bus.write32(FX_DANGER, danger);
                c.bus.write32(FX_WRAPPER, r.next_u32() % 3);
                c.bus.write32(FX_SPIN, r.next_u32() % 2);
                c.bus.write32(RIDER + R_DANGER, r.next_u32() % 4);
                c.bus.write32(RIDER + R_START_ID, r.next_u32());
                c.bus.write32(RIDER + R_DANGER_LISTENER, r.next_u32());
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-11`): `Rider_UpdateSlewedParams`,
//! `Rider_UpdateHeadingAndAudio`, `Rider_ComputeLOD`, `Rider_UpdateVisibility`,
//! `Rider_RenderModel`, `Rider_GetStartMarkerPos`, `Rider_IsSpinningFast` and
//! `Rider_UpdateDangerState`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`/`with_rider`); the
//! world and the draw context stay in guest RAM at their layout (register-level code still
//! reads them), through the named offsets below. Everything else (the slewed
//! values, the heading arithmetic, the level-of-detail ratio, the visibility flags, the
//! frustum walk) is Rust values. Callees that are still register-level are `gcall`/`gvcall`s
//! by address with exactly the argument registers the old body set (the unset ones are
//! zeroed); the floats they read (`f12`) are set by the `*_f12` call helpers right before the
//! call, and the one that answers in `f0` through `gvcall_f0`.
//!
//! Two legacy callees take a RAM buffer, and only their shims know it: `legacy_sincos`
//! (`Math_SinCos`'s two out-pointers) and `drawer_box_on_screen` (the box record the drawer's
//! box builder fills for its box test). Each lends guest memory for the calls
//! ([`ssx3_game_base::scratch::lend`]) and answers Rust values; the function bodies have no frames, no locals in guest memory. A shim
//! goes with the rewrite of its callee.
//!
//! Floats: all FPU code (`add.s`, `sub.s`, `mul.s`, `div.s`, `sqrt.s`, the compares) goes
//! through [`FpuF32`] in the old operation order; the VU0 expressions (the `z` lane of the
//! matrix-times-vector product in `Rider_ComputeLOD`: `mula`, `madda`, `madda`, `madd` on the
//! four rows; the sphere against five planes of the visibility test, the VU0 microprogram
//! at 0x828: [`sphere_inside_planes`]) go through [`VuF32`] lane by lane. The `.lit4`
//! constants are read through `gp` as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the frustum loop, the old
//! frames (callee-saved register and FPR saves, the vector copies on the stack), VU0
//! register/accumulator/integer-register leftovers (`vf1..vf7`, `ACC`, `vi1`, `vi27`, the MAC
//! flags the frustum microprogram left), FPR and FCC leftovers, and the argument registers the
//! old bodies left stale for callees that do not read them. `f12` is set where the old body
//! leaves it for the next call. Kernel services: none.

use crate::abi::set_ret;
use crate::call::{Unwound, VSlot, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::lighting::{HANDLER_PLAYER_LIGHTS, read_player_lights};
use ssx3_game_base::race::rider::PLAYER_IRRADIANCE;
use ssx3_game_base::race::{Ai, GameModule, OcclusionMan, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::current_view;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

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
/// `int DangerMan_GetRiderDanger(DangerMan*, int rider id)`.
const GET_RIDER_DANGER: u32 = 0x0010_1a10;
/// `int Rider_IsOnGround_Wrapper(Rider*)`.
const IS_ON_GROUND_WRAPPER: u32 = 0x0012_2cd0;
/// `int Rider_IsSpinningFast(Rider*)`.
const IS_SPINNING_FAST: u32 = 0x0012_2c98;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The rider base object (its vtable pointer is its first word; not a named field of the typed
/// rider) and the slot that answers the rider's position vector (`+0x28`).
const R_BASE: u32 = 0x6c0;
const BASE_SLOT_POSITION: u32 = 0x28 / 8;
/// The animation phase (`uber_level`) from which the board is in a trick (the render's
/// switches, with the handler's `cPlayerLights` additive flags).
const PHASE_TRICK: i32 = 11;
/// The model handler's boxes the second visibility test uses.
const MODEL_BOX0: u32 = 0x80;
const MODEL_BOX1: u32 = 0x90;
/// The rider's kind (`load_step`: 7 while drawn).
const RENDER_KIND_DRAWN: i32 = 7;
/// The rider's two boxes (`+0x400` min, `+0x410` max; the box test reads them through their
/// addresses) and its world position (`+0x110`), passed to the draw setter (and what the base's
/// position getter answers). The irradiance set (`PLAYER_IRRADIANCE`) goes to the render-state
/// setter as a pointer: `SetLighting` reads it typed.
const R_BOX_MIN: u32 = 0x400;
const R_BOX_MAX: u32 = 0x410;
const R_POS: u32 = 0x110;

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
/// The method table's byte offsets of the two slots the box test uses: the box builder (`+0x158`;
/// it takes the result buffer first, then `this`) and the box test (`+0x2e8`).
const OFF_BOX_BUILD: u32 = 0x158;
const OFF_BOX_TEST: u32 = 0x2e8;
/// The world singleton (`gp - 0x848`): its game module (`+0x84`), whose view manager's current
/// view (`m_uiCurrentView`) gates the shadow flag.
const GP_WORLD: u32 = 0x848;
const WORLD_INSTANCES_MAN: u32 = 0x84;
/// An instance's five clip-plane quadwords (`+0x50..+0x9f`).
const INST_CLIP: u32 = 0x50;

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

/// The clip planes of an occluder instance (the frustum microprogram's `vf1..vf5`).
const PLANES: usize = 5;
/// The sign bit of a float (the MAC x sign flag of the frustum microprogram).
const SIGN_BIT: u32 = 0x8000_0000;

/// The legacy ABIs' buffers (lent guest memory): the sine/cosine pair `Math_SinCos`
/// fills (sine, then cosine) and the box record the drawer's box builder fills for the box
/// test.
const SINCOS_PAIR: u32 = 0x10;
const BOX_RECORD: u32 = 0x40;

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

/// `gvcall` of a method taking a float in `f12` (the register-level callee reads it there).
fn gvcall_f12(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, f12: FpuF32, a: &[u32]) -> R<u32> {
    c.f[12] = f12.0;
    gvcall(c, obj, vtoff, slot, a)
}

/// `gvcall` of a method that answers a float in `f0`.
fn gvcall_f0(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, a: &[u32]) -> R<FpuF32> {
    gvcall(c, obj, vtoff, slot, a)?;
    Ok(FpuF32(c.f[0]))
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
    crate::rider_10::call_rider_update_speed_anims(c, r)?;
    with_rider(c, r, |x| {
        for ch in x.slewed.iter_mut() {
            let (cur, rate, target) = (
                FpuF32::from_f32(ch.cur),
                FpuF32::from_f32(ch.rate),
                FpuF32::from_f32(ch.target),
            );
            ch.cur = slew(cur, rate, target).to_f32();
        }
    });
    Ok(())
}

fn a_rider_update_slewed_params(c: &mut Cpu) {
    adapt(c, e_rider_update_slewed_params)
}

fn e_rider_update_slewed_params(c: &mut Cpu, a: &Args) -> Done {
    rider_update_slewed_params(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_UpdateHeadingAndAudio. --------------------------------------------------------------

/// `void Rider_UpdateHeadingAndAudio(Rider* r)` (0x121950): updates the audio system's world
/// paint for the rider; on the ground, turns the heading (`+0x5b4`) toward the direction of
/// the ground up vector's tilt: the target is the arctangent of the horizontal length over its
/// `z` (shifted by pi on the far side), or a quarter turn when `z` is zero; the heading moves
/// 0.15 of the shortest way round (the difference wrapped into -pi..pi) per 60 Hz frame. Then the
/// danger state is updated. `f12` holds the wrapped difference at that call (the old body leaves it there)
/// when the rider is on the ground.
pub fn rider_update_heading_and_audio(c: &mut Cpu, r: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, [r])?;
    gcall(c, AUDIO_UPDATE_RIDER_WORLD_PAINT, [audio, r])?;
    if gcall64(c, IS_ON_GROUND, [r])? != 0 {
        let [x, y, z, _] = read_rider(c, r, |x| x.ground_normal).map(FpuF32::from_f32);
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
        let old = FpuF32::from_f32(read_rider(c, r, |x| x.smoothed_heading));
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
        let smooth = ssx3_game_base::tick::share_from_frame60(c, smooth);
        let heading = (old + d * smooth).to_f32();
        with_rider(c, r, |x| x.smoothed_heading = heading);
        c.f[12] = d.0;
    }
    call_rider_update_danger_state(c, r)?;
    Ok(())
}

fn a_rider_update_heading_and_audio(c: &mut Cpu) {
    adapt(c, e_rider_update_heading_and_audio)
}

fn e_rider_update_heading_and_audio(c: &mut Cpu, a: &Args) -> Done {
    rider_update_heading_and_audio(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_ComputeLOD. -------------------------------------------------------------------------

/// The `z` lane of `vf12 = M * v` (the VU0 sequence `vmulax`, `vmadday`, `vmaddaz`, `vmaddw`
/// over the four rows `m`: the accumulator starts as `row0.z * v.x`, each next row adds
/// `row.z * v.lane` with its own rounding).
fn depth(m: &[V4; 4], v: V4) -> FpuF32 {
    let acc = m[0][2] * v[0];
    let acc = VuF32::madd(acc, m[1][2], v[1]);
    let acc = VuF32::madd(acc, m[2][2], v[2]);
    FpuF32(VuF32::madd(acc, m[3][2], v[3]).0)
}

/// `void Math_SinCos(float angle, float* sin, float* cos)` through its legacy ABI: the angle in
/// `f12` and the two answers through out-pointers, a lent pair for the call. The sine and the cosine.
fn legacy_sincos(c: &mut Cpu, angle: FpuF32) -> R<(FpuF32, FpuF32)> {
    lend(c, SINCOS_PAIR, |c, pair| {
        c.f[12] = angle.0;
        gcall(c, MATH_SINCOS, [pair, pair.wrapping_add(4)])?;
        Ok((rdf(c, pair), rdf(c, pair.wrapping_add(4))))
    })
}

/// `void Rider_ComputeLOD(Rider* r)` (0x121f30): the rider's position (the base object's slot
/// `+0x28`) transformed by the drawer's view matrix gives a depth `z` (the `z` lane of the
/// matrix-times-vector product); the drawer's view angle `a` gives the ratio `sin a / cos a`;
/// `z * ratio * 0.01` below 6 is level of detail 0, below 10 level 1, else 2 (`+0x898`).
pub fn rider_compute_lod(c: &mut Cpu, r: u32) -> R<()> {
    let d = drawer(c);
    let m = gvcall(c, d, DRAWER_VT, VT_VIEW_MATRIX, &[d])?;
    let base = r.wrapping_add(R_BASE);
    let v = gvcall(c, base, 0, BASE_SLOT_POSITION, &[base])?;
    let rows = std::array::from_fn(|k| rdq(c, m.wrapping_add(0x10 * k as u32)));
    // The getter answers the rider's own position (typed); any other vector is read through
    // its pointer.
    let point = if v == r.wrapping_add(R_POS) {
        read_rider(c, r, |x| lanes(x.position))
    } else {
        c.peek_at(&[v], |c| rdq(c, v))
    };
    let z = depth(&rows, point);

    let d = drawer(c);
    let angle = gvcall_f0(c, d, DRAWER_VT, VT_VIEW_ANGLE, &[d])?;
    let (sin, cos) = legacy_sincos(c, angle)?;
    let scaled = z * sin.div(cos) * lit(c, LIT_LOD_SCALE);
    let lod: i32 = if scaled.lt(LOD_NEAR) {
        0
    } else if scaled.lt(LOD_FAR) {
        1
    } else {
        2
    };
    with_rider(c, r, |x| x.lod = lod);
    Ok(())
}

fn a_rider_compute_lod(c: &mut Cpu) {
    adapt(c, e_rider_compute_lod)
}

fn e_rider_compute_lod(c: &mut Cpu, a: &Args) -> Done {
    rider_compute_lod(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_UpdateVisibility. -------------------------------------------------------------------

/// One projection test of the box pair `(min, max)` through the drawer's method table, in its
/// legacy ABI: the box builder (`+0x158`: the record buffer first, then the drawer adjusted by
/// its delta) fills a record, lent for the two calls, then the box test
/// (`+0x2e8`: the drawer adjusted by its delta, the two boxes, the record) reads it. Answers
/// whether the boxes are on screen (the test answers 1 when they are outside; the old body
/// tests the whole register). The sequencing is the old body's: the table pointer is read once,
/// the test's `this` before the builder runs, the test's function pointer after it (the
/// builder may rewrite its slot).
fn drawer_box_on_screen(c: &mut Cpu, min: u32, max: u32) -> R<bool> {
    // The box is the rider's own bounds or its model's.
    c.peek_at(&[min, max], |c| box_on_screen(c, min, max))
}

fn box_on_screen(c: &mut Cpu, min: u32, max: u32) -> R<bool> {
    lend(c, BOX_RECORD, |c, record| {
        let d = drawer(c);
        let vt = rd32(c, d.wrapping_add(DRAWER_VT));
        let test_this = d.wrapping_add(c.lh(vt.wrapping_add(OFF_BOX_TEST)) as u32);
        let build = VSlot::read(c, vt as u64, OFF_BOX_BUILD);
        gcall(c, build.func as u32, [record, build.this(d as u64) as u32])?;
        let test_fn = rd32(c, vt.wrapping_add(OFF_BOX_TEST + 4));
        let outside = gcall64(c, test_fn, [test_this, min, max, record])?;
        Ok(outside ^ 1 != 0)
    })
}

/// The frustum microprogram (VU0 `0x828`) on values: whether the sphere `s` (centre xyz, radius
/// w) is on the positive side of all five `planes` (xyz the normal, w the offset), inside the
/// occluder's volume. The microprogram scales each plane's xyz by the centre (`mul.xyz`), sums
/// the distance in `ACC.x` as `x + y`, `+ 1 * z`, `+ 1 * w` (`vf7.x = 1`: each step rounded),
/// and takes the MAC x sign of `ACC.x - 1 * radius`: set means the sphere is not entirely in
/// front of the plane (the sign bit alone, so `-0` counts as set). It answers `vi1 = 1` when no
/// plane sets it; its early exits on the first set sign skip the other planes' work and change
/// no result.
pub fn sphere_inside_planes(planes: &[V4; PLANES], s: V4) -> bool {
    planes.iter().all(|p| {
        let (x, y, z) = (p[0] * s[0], p[1] * s[1], p[2] * s[2]);
        let distance = VuF32::madd(VuF32::madd(x + y, VuF32::ONE, z), VuF32::ONE, p[3]);
        VuF32::msub(distance, VuF32::ONE, s[3]).0 & SIGN_BIT == 0
    })
}

/// The five clip planes of an occluder instance (`+0x50`, quadwords).
fn clip_planes(c: &mut Cpu, inst: u32) -> [V4; PLANES] {
    std::array::from_fn(|q| {
        rdq(
            c,
            inst.wrapping_add(INST_CLIP).wrapping_add(0x10 * q as u32),
        )
    })
}

/// Whether one of the instances of the world's candidate list (the occlusion list: the
/// instances whose bit is set in its mask) hides the rider's sphere (`+0x420`): the sphere
/// is inside the instance's five planes.
fn hidden_by_occluder(c: &mut Cpu, r: u32) -> bool {
    let w = world(c);
    let man = rd32(c, w.wrapping_add(WORLD_INSTANCES_MAN));
    let list = c.read_object::<GameModule, _>(man, |g| g.occlusion_man);
    let mut curtains = c.read_object::<OcclusionMan, _>(list, |man| man.active_in(man.mask));
    let sphere = lanes(read_rider(c, r, |x| x.bound_sphere));
    curtains.any(|(_, curtain)| sphere_inside_planes(&clip_planes(c, curtain), sphere))
}

/// Whether the rider's boxes are on screen (the rider is in its drawn render state): the box
/// test of the rider's boxes (`+0x400`, `+0x410`); with a handler (`+0x150`) and the rider off
/// screen, the same test against the model handler's boxes (`+0x77c + 0x80/0x90`) decides and
/// is the answer; with no handler, an occluder that hides the rider's sphere clears it. (The
/// old body walked the occluders also when the rider was off screen; the walk reads only, so
/// it is skipped.)
fn rider_on_screen(c: &mut Cpu, r: u32) -> R<bool> {
    let mut on = drawer_box_on_screen(c, r.wrapping_add(R_BOX_MIN), r.wrapping_add(R_BOX_MAX))?;
    if read_rider(c, r, |x| x.use_root_pose_override) != 0 {
        if !on {
            let h = read_rider(c, r, |x| x.rider_handler);
            on = drawer_box_on_screen(c, h.wrapping_add(MODEL_BOX0), h.wrapping_add(MODEL_BOX1))?;
        }
        if read_rider(c, r, |x| x.use_root_pose_override) != 0 {
            return Ok(on);
        }
    }
    Ok(on && !hidden_by_occluder(c, r))
}

/// `int Rider_UpdateVisibility(Rider* r)` (0x122278): refreshes the on-screen flag (`+0xb18`)
/// and returns it. A rider that is not in the drawn render state (render flag `+0x884` 0, kind
/// `+0x880` other than 7, or the visibility-block word `+0xad0` set) is off screen; otherwise
/// the flag is [`rider_on_screen`].
pub fn rider_update_visibility(c: &mut Cpu, r: u32) -> R<u32> {
    let drawn = read_rider(c, r, |x| {
        x.render_flag != 0 && x.load_step == RENDER_KIND_DRAWN && x.hidden_nis == 0
    });
    let on = drawn && rider_on_screen(c, r)?;
    with_rider(c, r, |x| x.is_on_screen = on as i32);
    Ok(on as u32)
}

fn a_rider_update_visibility(c: &mut Cpu) {
    adapt(c, e_rider_update_visibility)
}

fn e_rider_update_visibility(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_update_visibility(c, a.w(0))?))
}

// --- Rider_RenderModel. ------------------------------------------------------------------------

/// `void Rider_RenderModel(Rider* r)` (0x122448): when the rider is on screen (`+0xb18`),
/// computes the level of detail, sets the drawer's render state for the rider's matrix and its
/// draw flags (the packet cursor's flags with bits 2..6 cleared and 0x14 set), and renders the
/// skeleton model at the level of detail, with the two switches (the model handler's two flag
/// words, or "not in a trick" the animation phase `+0x2f4` >= 11), with `f12 = 0` at the draw
/// setter calls. Then, for every rider, refreshes the shadow flag (`+0xb1c`): unless the view
/// manager's current view is not 0 and the flag is off, it is set when the rider is off screen
/// or at level of detail 2, else cleared.
///
/// The two flag words are the handler's `cPlayerLights` (`mPlayerIsAdditive`,
/// `mBoardIsAdditive`), typed; without a handler the old body read the words at `0xa0`/`0xa4`,
/// read here as the same view at address 0.
pub fn rider_render_model(c: &mut Cpu, r: u32) -> R<()> {
    if read_rider(c, r, |x| x.is_on_screen) != 0 {
        let (m, phase) = read_rider(c, r, |x| (x.rider_handler, x.uber_level));
        let lights = if m == 0 {
            0
        } else {
            m.wrapping_add(HANDLER_PLAYER_LIGHTS)
        };
        let (flag_a, flag_b) =
            read_player_lights(c, lights, |l| (l.player_is_additive, l.board_is_additive));
        let in_trick = phase >= PHASE_TRICK;
        let switch_a = (flag_a != 0 || in_trick) as u32;
        let switch_b = (flag_b != 0 || in_trick) as u32;

        call_rider_compute_lod(c, r)?;
        let d = drawer(c);
        gvcall(
            c,
            d,
            DRAWER_VT,
            VT_SET_RENDER_STATE,
            &[r.wrapping_add(PLAYER_IRRADIANCE), 1, d],
        )?;
        let d = drawer(c);
        let packet = rd32(c, d.wrapping_add(DRAWER_PACKET));
        let flags = rd32(c, packet.wrapping_add(PACKET_FLAGS));
        wr32(
            c,
            packet.wrapping_add(PACKET_FLAGS),
            (flags & 0xffff_ff83) | 0x14,
        );
        gvcall_f12(
            c,
            d,
            DRAWER_VT,
            VT_SET_DRAW,
            FpuF32::ZERO,
            &[r.wrapping_add(R_POS), d],
        )?;
        let (model, lod) = read_rider(c, r, |x| (x.anim_model, x.lod as u32));
        ssx3_game_animation::animmodel::call_render(c, model, lod, switch_b, switch_a)?;
        let d = drawer(c);
        gvcall_f12(
            c,
            d,
            DRAWER_VT,
            VT_SET_DRAW,
            FpuF32::ZERO,
            &[RENDER_DEFAULT_POS, d],
        )?;
    }
    // The shadow flag.
    let w = world(c);
    let man = rd32(c, w.wrapping_add(WORLD_INSTANCES_MAN));
    let view_man = c.read_object::<GameModule, _>(man, |g| g.view_man);
    let shadows_on = current_view(c, view_man) != 0;
    if !shadows_on || read_rider(c, r, |x| x.update_min_anim_only) != 0 {
        with_rider(c, r, |x| {
            x.update_min_anim_only = (x.is_on_screen == 0 || x.lod == 2) as i32;
        });
    }
    Ok(())
}

fn a_rider_render_model(c: &mut Cpu) {
    adapt(c, e_rider_render_model)
}

fn e_rider_render_model(c: &mut Cpu, a: &Args) -> Done {
    rider_render_model(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_GetStartMarkerPos. ------------------------------------------------------------------

/// `Vec4* Rider_GetStartMarkerPos(Vec4* out, Rider* r)` (0x122c28): looks up the start marker
/// of the rider's id (type 1) and copies its position `(m+8, m+0xc, m+0x10)` to `out` with
/// `w = 1`; `out`. The words move in the old order (so an `out` overlapping the marker
/// behaves the same).
pub fn rider_get_start_marker_pos(c: &mut Cpu, out: u32, r: u32) -> R<u32> {
    let id = read_rider(c, r, |x| x.ai_index) as u32;
    let m = ssx3_game_path::pathsys::call_find_marker(c, MARKER_TABLE, MARKER_TYPE, id)?;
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
    adapt(c, e_rider_get_start_marker_pos)
}

fn e_rider_get_start_marker_pos(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_get_start_marker_pos(c, a.w(0), a.w(1))?))
}

// --- Rider_IsSpinningFast. ---------------------------------------------------------------------

/// `int Rider_IsSpinningFast(Rider* r)` (0x122c98): whether the heading (`+0x5b4`) is outside
/// `-0.925 < x < 0.925`: at least the limit, or below its negation.
pub fn rider_is_spinning_fast(c: &mut Cpu, r: u32) -> bool {
    let x = FpuF32::from_f32(read_rider(c, r, |x| x.smoothed_heading));
    let limit = lit(c, LIT_SPIN_LIMIT);
    limit.le(x) || x.lt(-limit)
}

fn a_rider_is_spinning_fast(c: &mut Cpu) {
    adapt(c, e_rider_is_spinning_fast)
}

fn e_rider_is_spinning_fast(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_is_spinning_fast(c, a.w(0)) as u32))
}

// --- Rider_UpdateDangerState. ------------------------------------------------------------------

/// `void Rider_UpdateDangerState(Rider* r)` (0x122cf0): asks the danger manager for the rider's
/// danger level (by the rider's id) and stores it (`+0x5b0`); with no danger, a rider on the
/// ground that is spinning fast counts as level 1. When the stored level differs from the old
/// one, the danger listener (`+0x790`) is told.
pub fn rider_update_danger_state(c: &mut Cpu, r: u32) -> R<()> {
    let w = world(c);
    let man = rd32(c, w.wrapping_add(WORLD_INSTANCES_MAN));
    let id = read_rider(c, r, |x| x.ai_index) as u32;
    let obj = c.read_object::<GameModule, _>(man, |g| g.ai);
    let before = read_rider(c, r, |x| x.danger_level);
    let danger_man = c.read_object::<Ai, _>(obj, |a| a.danger_man);
    let danger = gcall64(c, GET_RIDER_DANGER, [danger_man, id])?;
    with_rider(c, r, |x| x.danger_level = danger as u32 as i32);
    if danger == 0
        && gcall64(c, IS_ON_GROUND_WRAPPER, [r])? != 0
        && gcall64(c, IS_SPINNING_FAST, [r])? != 0
    {
        with_rider(c, r, |x| x.danger_level = 1);
    }
    let (now, _listener) = read_rider(c, r, |x| (x.danger_level, x.metrix));
    if before != now {
        crate::ridermetrix_5::call_return_zero(c)?;
    }
    Ok(())
}

fn a_rider_update_danger_state(c: &mut Cpu) {
    adapt(c, e_rider_update_danger_state)
}

fn e_rider_update_danger_state(c: &mut Cpu, a: &Args) -> Done {
    rider_update_danger_state(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_ComputeLOD called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_compute_lod(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00121f30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_compute_lod)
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
        let r = rider_compute_lod(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateDangerState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_danger_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00122cf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_danger_state)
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
        let r = rider_update_danger_state(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateVisibility called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_visibility(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00122278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_visibility)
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
        let r = rider_update_visibility(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, hold_live};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::lighting::PlayerLights;
    use ssx3_game_base::view_man::{CURRENT_VIEW, GameViewMan};

    /// `cPlayerLights`' additive flags (`mPlayerIsAdditive`, `mBoardIsAdditive`).
    const LIGHTS_PLAYER_ADDITIVE: u32 = 0xa0;
    const LIGHTS_BOARD_ADDITIVE: u32 = 0xa4;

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
    /// The view manager (`m_uiCurrentView` gates the shadow flag): apart from the world object,
    /// whose `+0x84` word would lie inside it at `0x25480`.
    const SHADOW_MAN: u32 = DATA + 0x2a000;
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
    /// Scripted side effects of the methods behind the `FAKE` addresses: per method `k`, two
    /// `{ address, value }` word stores made when it is called (an address of 0: none).
    const ANS_POKE: u32 = DATA + 0x28500;
    /// A second method table (the box slots' offsets), for a builder that swaps the table.
    const VT_ALT: u32 = DATA + 0x29000;
    /// The words the direct fakes answer from.
    const FX_GROUND: u32 = DATA + 0x28400;
    const FX_WRAPPER: u32 = DATA + 0x28404;
    const FX_SPIN: u32 = DATA + 0x28408;
    const FX_DANGER: u32 = DATA + 0x2840c;
    const FX_MARKER: u32 = DATA + 0x28410;

    // The rider's fields the fixtures write raw.
    const SLEW_COUNT: u32 = 19;
    const R_SLEW_FIRST: u32 = 0x1f0;
    const SLEW_STRIDE: u32 = 0xc;
    const SLEW_RATE: u32 = 0x4;
    const SLEW_TARGET: u32 = 0x8;
    const R_UP: u32 = 0x370;
    const R_HEADING: u32 = 0x5b4;
    const R_DANGER: u32 = 0x5b0;
    const R_START_ID: u32 = 0x86c;
    const R_DANGER_LISTENER: u32 = 0x790;
    const R_SKELETON: u32 = 0x780;
    const R_MODEL: u32 = 0x77c;
    const R_LOD: u32 = 0x898;
    const R_PHASE: u32 = 0x2f4;
    const R_ON_SCREEN: u32 = 0xb18;
    const R_SHADOW: u32 = 0xb1c;
    const R_RENDER_FLAG: u32 = 0x884;
    const R_RENDER_KIND: u32 = 0x880;
    const R_VIS_BLOCK: u32 = 0xad0;
    const R_HANDLER: u32 = 0x150;
    const R_SPHERE: u32 = 0x420;

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// The methods behind the `FAKE` addresses: logged like every fake call, then answered
    /// from the script (`v0` and `f0`) and their stores made.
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
            for store in 0..2 {
                let at = ANS_POKE + 16 * k + 8 * store;
                let (to, v) = (c.bus.read32(at), c.bus.read32(at + 4));
                if to != 0 {
                    c.bus.write32(to, v);
                }
            }
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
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
            let y = f32::from_bits(c.f[12]).patan();
            c.f[0] = if y.is_finite() { y.to_bits() } else { 0 };
            0
        }
        // The sine and cosine of `f12` through the two pointers; pi/2 has an exact zero cosine.
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            let bits = c.f[12];
            let (mut s, mut co) = f32::from_bits(bits).psin_cos();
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
            for word in 0..4 {
                c.bus.write32(ANS_POKE + 16 * k + 4 * word, 0);
            }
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

    fn slewed_new(c: &mut Cpu) {
        a_rider_update_slewed_params(c);
    }

    /// By seed, each of the 19 values: far above, far below, inside the band, exactly on its
    /// two edges, or an edge float; rates positive, zero, or an edge float. Every branch of
    /// the slew both ways in each slot. Not reachable: none.
    #[test]
    fn rider_update_slewed_params_boundary() {
        fakes::boundary_mapped(
            slewed_new,
            500,
            &|c, seed| {
                c.pc = 0x0012_11f8;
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
            heading_new,
            800,
            &|c, seed| {
                c.pc = 0x0012_1950;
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

    /// Typed only: a tenth of a second turns the heading as far at any rate (upright ground, so
    /// the target is a quarter turn).
    #[test]
    fn rider_update_heading_and_audio_follows_the_rate() {
        let turned = |hz: u32| {
            let mut c = crate::difftest::fresh();
            machine(&mut c, 0, 0x0012_1950);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            c.bus.write32(FX_GROUND, 1);
            put_vec(&mut c, RIDER + R_UP, [1.0f32.to_bits(), 0, 0, 0]);
            c.bus.write32(RIDER + R_HEADING, 0);
            let (half, turn) = (std::f32::consts::PI, std::f32::consts::TAU);
            for (off, value) in [
                (LIT_HEADING_POS, half / 2.0),
                (LIT_WRAP_HIGH, half),
                (LIT_WRAP_HIGH_SHIFT, turn),
                (LIT_WRAP_LOW, -half),
                (LIT_WRAP_LOW_SHIFT, turn),
                (LIT_HEADING_SMOOTH, 0.15),
            ] {
                c.bus.write32(GAME_GP.wrapping_sub(off), value.to_bits());
            }
            for _ in 0..hz / 10 {
                rider_update_heading_and_audio(&mut c, RIDER).unwrap();
            }
            f32::from_bits(c.bus.read32(RIDER + R_HEADING))
        };
        let at_60 = turned(60);
        let expected = std::f32::consts::FRAC_PI_2 * (1.0 - 0.85f32.powi(6));
        assert!((at_60 - expected).abs() < 1e-4, "60 Hz: {at_60}");
        for hz in [120, 240] {
            assert!((turned(hz) - at_60).abs() < 1e-4, "{hz} Hz: {}", turned(hz));
        }
    }

    // --- Rider_ComputeLOD. -----------------------------------------------------------------

    fn lod_new(c: &mut Cpu) {
        a_rider_compute_lod(c);
    }

    /// By seed: the product's scale 1, 10, 100 or 1000 and the view angle zero, pi/2 (an exact
    /// zero cosine: the division by zero), a few fixed angles or random ones, so the scaled
    /// ratio falls below 6 (level 0), between 6 and 10 (level 1) and above (level 2), either
    /// sign; an edge float in the vector now and then; the position getter answering another
    /// vector or (1 in 3) the rider's own position, the rider typed in half of those. Not
    /// reachable: none.
    #[test]
    fn rider_compute_lod_boundary() {
        fakes::boundary_mapped(
            lod_new,
            800,
            &|c, seed| {
                c.pc = 0x0012_1f30;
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
                let own = seed % 3 == 2;
                let at = if own { RIDER + R_POS } else { VEC };
                c.bus.write32(ANS_V + 16, at);
                c.bus.write32(ANS_V + 20, at);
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
                put_vec(c, at, v);
                c.bus.write32(RIDER + R_LOD, r.next_u32());
                c.g[A0][0] = sx(RIDER);
                if own && (seed / 3) % 2 == 1 {
                    hold_live::<ssx3_game_base::race::Rider>(c, RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_RenderModel. ----------------------------------------------------------------

    fn render_new(c: &mut Cpu) {
        a_rider_render_model(c);
    }

    /// By seed: off screen (1 in 3: only the shadow flag), on screen with the model record
    /// null (the words read at 0xa0/0xa4) or set, each flag word zero or not, the animation
    /// phase below and above 11 (each switch both ways), the packet's flags random; the view
    /// manager's current view 0/1, the old shadow flag 0/1, the level of detail 0..3 (2 in one
    /// in four) (every branch of the shadow flag); the handler's lights and the view manager
    /// typed in half the seeds. Not reachable: none.
    #[test]
    fn rider_render_model_boundary() {
        fakes::boundary_mapped(
            render_new,
            800,
            &|c, seed| {
                c.pc = 0x0012_2448;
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
                c.bus.write32(MAN + 0x84, SHADOW_MAN);
                c.bus.write32(SHADOW_MAN + CURRENT_VIEW, r.next_u32() % 2);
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
                c.bus
                    .write32(MODEL + HANDLER_PLAYER_LIGHTS + LIGHTS_PLAYER_ADDITIVE, fa);
                c.bus
                    .write32(MODEL + HANDLER_PLAYER_LIGHTS + LIGHTS_BOARD_ADDITIVE, fb);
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
                // Half the seeds: the handler's lights and the view manager typed.
                if (seed / 2) % 2 == 1 {
                    hold_live::<PlayerLights>(c, MODEL + HANDLER_PLAYER_LIGHTS);
                    hold_live::<GameViewMan>(c, SHADOW_MAN);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_UpdateVisibility. -----------------------------------------------------------

    /// `OcclusionMan`: the number of active curtains, the mask and the table in view.
    const OCC_COUNT: u32 = 0x10c;
    const OCC_MASK: u32 = 0x110;
    const OCC_INSTANCES: u32 = 0x8;

    fn visibility_new(c: &mut Cpu) {
        store_v0(c, a_rider_update_visibility);
    }

    /// The old body's frustum walk runs the VU0 microprogram at 0x828: the machine's executor
    /// for it is the hand-written routine of `ssx3-vu` (no program is loaded in the test).
    fn use_vu0_routines(c: &mut Cpu) {
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_ps2::vu::vu0lib::run);
    }

    /// A sphere (centre, radius) for the frustum test: usually a moderate centre and a small
    /// radius (zero, minus zero, an edge float or positive), now and then four edge floats.
    fn sphere_words(r: &mut Rng) -> [u32; 4] {
        if r.next_u32() % 8 == 0 {
            return [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
        }
        let radius = match r.next_u32() % 5 {
            0 => 0,
            1 => 0x8000_0000,
            2 => r.edge_f32(),
            _ => r.f32(2.0) & 0x7fff_ffff,
        };
        [r.f32(10.0), r.f32(10.0), r.f32(10.0), radius]
    }

    fn signed_zero(r: &mut Rng) -> u32 {
        (r.next_u32() & 1) << 31
    }

    /// The five clip planes of an occluder for the sphere `s`, by kind (one in eight each): random
    /// words, edge floats, signed zeros (the `-0` distances), a surface that touches the sphere
    /// (offset exactly the radius minus the centre's distance: the sign of the rounding error),
    /// the sphere in front of all five (twice as likely), one plane (any of the five) behind
    /// it, or random offsets.
    fn plane_words(r: &mut Rng, s: [u32; 4]) -> [[u32; 4]; PLANES] {
        let [cx, cy, cz, radius] = s.map(f32::from_bits);
        let kind = r.next_u32() % 8;
        let behind = (r.next_u32() % PLANES as u32) as usize;
        std::array::from_fn(|q| {
            match kind {
                0 => return [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                1 => return [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                2 => {
                    return [
                        signed_zero(r),
                        signed_zero(r),
                        signed_zero(r),
                        signed_zero(r),
                    ];
                }
                _ => {}
            }
            let n = [r.f32(2.0), r.f32(2.0), r.f32(2.0)].map(f32::from_bits);
            let centre_distance = n[0] * cx + n[1] * cy + n[2] * cz;
            let margin = pick(r, &[0.001f32, 0.5, 20.0]);
            let gap = match kind {
                3 => 0.0,
                4 | 5 => margin,
                6 if q == behind => -margin,
                6 => margin,
                _ => f32::from_bits(r.f32(20.0)),
            };
            let offset = radius - centre_distance + gap;
            [
                n[0].to_bits(),
                n[1].to_bits(),
                n[2].to_bits(),
                ssx3_game_base::difftest::canon(offset),
            ]
        })
    }

    /// A quadword of words as the VU lanes.
    fn lanes(q: [u32; 4]) -> V4 {
        q.map(VuF32)
    }

    /// The frustum test on values against the hand-written routine of `ssx3-vu` for the
    /// microprogram 0x828 (the one the old body's `vcallmsr` runs; that routine is checked
    /// against the translated microcode in `ssx3-vu`): the same answer (`vi1 == 1`) on random
    /// planes and spheres with edge floats, signed zeros, touching surfaces and one plane
    /// behind, so each of the five planes decides the answer and both answers occur. Not
    /// reachable: none.
    #[test]
    fn sphere_inside_planes_matches_microprogram() {
        use ssx3_ps2::vu::{Vu, VuExit, vu0lib};
        let mut r = Rng(0x5e07_0828);
        let mut seen = [0u32; 2];
        // One unit for all seeds: the program writes `vf7`, `vi1`, `vi2` and the accumulator
        // before it reads them, and `vf0` stays the constant; the inputs are set per seed.
        let mut vu = Vu::new(0);
        for _ in 0..20000 {
            let s = sphere_words(&mut r);
            let planes = plane_words(&mut r, s);
            for (q, p) in planes.iter().enumerate() {
                vu.vf[1 + q] = *p;
            }
            vu.vf[6] = s;
            vu.start(0x828);
            let VuExit::End = vu0lib::run(&mut vu, 0x828, &mut |_| {}) else {
                panic!("the microprogram did not end");
            };
            let want = vu.vi[1] == 1;
            let got = sphere_inside_planes(&planes.map(lanes), lanes(s));
            assert_eq!(got, want, "planes {planes:x?} sphere {s:x?}");
            seen[want as usize] += 1;
        }
        assert!(seen.iter().all(|&n| n > 1000), "answers {seen:?}");
    }

    /// By seed: the render flag 0, the kind other than 7, the visibility-block word set (each an
    /// early off-screen return) or drawn; the box test answering 1 (outside), 0, 2 or a large
    /// value (inside), first and second; a handler flag set or not (with it: first test on
    /// screen, or off screen and the second test deciding; without: the frustum walk with no
    /// instances, masks with no bit set, the first bit, other bits, and the five planes of
    /// each instance hiding the sphere or not (the real microprogram's answers)), instance
    /// counts 0..4 and negative ones; the box builder leaving the table alone, rewriting the
    /// test's slot (a new delta and another method: the old body reads the delta before the
    /// builder runs and the method after it) or swapping the table pointer (the old body keeps
    /// the table it read). Not reachable: a count above 32 (the mask repeats; the loop is the
    /// same) and a handler flag that a callee clears between the two reads.
    #[test]
    fn rider_update_visibility_boundary() {
        fakes::boundary_mapped(
            visibility_new,
            1200,
            &|c, seed| {
                c.pc = 0x0012_2278;
                let mut r = machine(c, seed, 0x122278);
                use_vu0_routines(c);
                c.bus.write32(GAME_GP - GP_DRAWER, DRAWER);
                c.bus.write32(GAME_GP - GP_WORLD, WORLD_OBJ);
                c.bus.write32(DRAWER + DRAWER_VT, WTAB);
                let (build_delta, test_delta) = (delta(&mut r), delta(&mut r));
                c.bus.write16(WTAB + OFF_BOX_BUILD, build_delta);
                c.bus.write32(WTAB + OFF_BOX_BUILD + 4, fakes::FAKE + 0x10);
                c.bus.write16(WTAB + OFF_BOX_TEST, test_delta);
                c.bus.write32(WTAB + OFF_BOX_TEST + 4, fakes::FAKE + 0x20);
                c.bus.write32(ANS_FLAGS + 8, 1);
                let answer = |r: &mut Rng| pick(r, &[0u32, 1, 1, 2, 0x7fff_ffff]);
                let (a0, a1) = (answer(&mut r), answer(&mut r));
                c.bus.write32(ANS_V + 16, a0);
                c.bus.write32(ANS_V + 20, a1);
                // The builder is method 1; the test it may redirect to is method 4.
                c.bus.write32(ANS_FLAGS + 16, 1);
                let (a2, a3) = (answer(&mut r), answer(&mut r));
                c.bus.write32(ANS_V + 32, a2);
                c.bus.write32(ANS_V + 36, a3);
                let rewritten = test_delta.wrapping_add(4 * (1 + (r.next_u32() % 8) as u16));
                let builder_stores = ANS_POKE + 16;
                match r.next_u32() % 3 {
                    1 => {
                        let stores = [
                            (WTAB + OFF_BOX_TEST, rewritten as u32),
                            (WTAB + OFF_BOX_TEST + 4, fakes::FAKE + 0x40),
                        ];
                        for (i, (to, v)) in stores.into_iter().enumerate() {
                            c.bus.write32(builder_stores + 8 * i as u32, to);
                            c.bus.write32(builder_stores + 8 * i as u32 + 4, v);
                        }
                    }
                    2 => {
                        c.bus.write16(VT_ALT + OFF_BOX_BUILD, build_delta);
                        c.bus
                            .write32(VT_ALT + OFF_BOX_BUILD + 4, fakes::FAKE + 0x10);
                        c.bus.write16(VT_ALT + OFF_BOX_TEST, rewritten);
                        c.bus.write32(VT_ALT + OFF_BOX_TEST + 4, fakes::FAKE + 0x40);
                        c.bus.write32(builder_stores, DRAWER + DRAWER_VT);
                        c.bus.write32(builder_stores + 4, VT_ALT);
                    }
                    _ => {}
                }
                let early = r.next_u32() % 5;
                c.bus
                    .write32(RIDER + R_RENDER_FLAG, if early == 0 { 0 } else { 1 });
                c.bus.write32(
                    RIDER + R_RENDER_KIND,
                    if early == 1 {
                        3
                    } else {
                        RENDER_KIND_DRAWN as u32
                    },
                );
                c.bus
                    .write32(RIDER + R_VIS_BLOCK, if early == 2 { 5 } else { 0 });
                c.bus.write32(RIDER + R_ON_SCREEN, r.next_u32());
                let handler = r.next_u32() % 2;
                c.bus.write32(RIDER + R_HANDLER, handler);
                c.bus.write32(RIDER + R_MODEL, MODEL);
                let sphere = sphere_words(&mut r);
                put_vec(c, RIDER + R_SPHERE, sphere);
                c.bus.write32(WORLD_OBJ + WORLD_INSTANCES_MAN, MAN);
                c.bus.write32(MAN + 0x8c, LIST);
                let count = pick(&mut r, &[0i32, 1, 2, 3, 4, -1, -5]);
                c.bus.write32(LIST + OCC_COUNT, count as u32);
                let x = r.next_u32();
                let mask = pick(&mut r, &[0u32, 1, 2, 4, 6, x & 0xf, x | 1, 0xffff_ffff]);
                c.bus.write32(LIST + OCC_MASK, mask);
                for i in 0..4u32 {
                    let inst = INSTANCES + 0x100 * i;
                    c.bus.write32(LIST + OCC_INSTANCES + 8 * i, inst);
                    for (q, plane) in plane_words(&mut r, sphere).iter().enumerate() {
                        put_vec(c, inst + INST_CLIP + 0x10 * q as u32, *plane);
                    }
                }
                hold_live::<OcclusionMan>(c, LIST);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_GetStartMarkerPos. ----------------------------------------------------------

    fn marker_new(c: &mut Cpu) {
        store_v0(c, a_rider_get_start_marker_pos);
    }

    /// By seed: random marker words; the destination apart from the marker, or overlapping it
    /// (the marker's own position words, 4 bytes below, 4 above), so the order of the loads and
    /// stores shows. Not reachable: none.
    #[test]
    fn rider_get_start_marker_pos_boundary() {
        fakes::boundary_mapped(
            marker_new,
            400,
            &|c, seed| {
                c.pc = 0x0012_2c28;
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

    fn spinning_new(c: &mut Cpu) {
        store_v0(c, a_rider_is_spinning_fast);
    }

    /// By seed: the heading far inside, exactly at and just beside the limit and its negation,
    /// beyond them, and edge floats. Both outcomes of both compares. Not reachable: none.
    #[test]
    fn rider_is_spinning_fast_boundary() {
        fakes::boundary_mapped(
            spinning_new,
            400,
            &|c, seed| {
                c.pc = 0x0012_2c98;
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

    fn danger_new(c: &mut Cpu) {
        a_rider_update_danger_state(c);
    }

    /// By seed: the manager's answer zero (then the ground wrapper answering 0, 1 or 2 and the
    /// spin test answering 0 or 1: level 1 or not) or 1..3, the old stored level equal to the
    /// new one or not (the listener told or not). Not reachable: none.
    #[test]
    fn rider_update_danger_state_boundary() {
        fakes::boundary_mapped(
            danger_new,
            600,
            &|c, seed| {
                c.pc = 0x0012_2cf0;
                let mut r = machine(c, seed, 0x122cf0);
                c.bus.write32(GAME_GP - GP_WORLD, WORLD_OBJ);
                c.bus.write32(WORLD_OBJ + WORLD_INSTANCES_MAN, MAN);
                c.bus.write32(MAN + 0xc, DANGER_OBJ);
                c.bus.write32(DANGER_OBJ + 0xa8, DANGER_MAN);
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

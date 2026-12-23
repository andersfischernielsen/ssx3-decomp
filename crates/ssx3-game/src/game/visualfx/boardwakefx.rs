//! `src/visualfx/boardwakefx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;
use crate::call::VSlot;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;
use crate::ps2f::FpuF32;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x002e_2b00, lens_fx_project_source, "LensFX_ProjectSource"),
    (
        0x002e_3130,
        lens_fx_update_source_visibility,
        "LensFX_UpdateSourceVisibility",
    ),
    (0x002e_3338, lens_fx_prepare_view, "LensFX_PrepareView"),
];

// ---------------------------------------------------------------------------
// cSpeedBoostStreamerFX_Render.

/// `cSpeedBoostStreamerFX` fields.
pub(crate) mod boost {}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // Cross-shard direct calls the generator emitted as `call_indirect`.
}

// ---------------------------------------------------------------------------
// Snow box wrapping.

/// `SnowBox` fields used by the wrap.
pub(crate) mod snow_box {}

// ---------------------------------------------------------------------------
// Board wake strip rendering.

/// The renderer object (`cGfx`) at gp-0x854.
pub(crate) mod gfx {}

/// `sWake_DAB8`: the board wake trail.
pub(crate) mod wake_dab8 {}

// ---------------------------------------------------------------------------
// Spray emitters.

pub(crate) mod spray {}

// ---------------------------------------------------------------------------
// Snow box cell rendering.

/// `SnowBox` cell fields read by the renderer.
pub(crate) mod snow_cell {}

// ---------------------------------------------------------------------------
// Spray FX emitter update (the main spray, emitter slot 5).

/// `cDynamicSprayFX` fields used by the main emitter update.
pub(crate) mod spray5 {}

/// The spray's configuration object.
pub(crate) mod spray_cfg {}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {

    pub const VTABLE: u32 = 0x10d8;

    pub const TOP: u32 = 0xe84;

    pub const TEX_IDS: u32 = 0xf50;
}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {

    pub const AM_CTX: i32 = -0x854;

    pub const WORLD: i32 = -0x848;

    /// `D_0044B420`: billboard blend mode by emitter kind.
    pub const EMITTER_BLEND: u32 = 0x0044_b420;

    /// `D_004FF1A0`: the identity matrix flag groups start from.
    pub const IDENTITY_MAT: u32 = 0x004f_f1a0;

    /// `D_00501420`: the base flag render state.
    pub const FLAG_STATE: u32 = 0x0050_1420;

    /// The two global bone-matrix arrays the renderers build.
    pub const BONE_MATRICES: u32 = 0x004f_c420;

    pub const BONE_MATRICES_SHADOW: u32 = 0x004f_d420;

    /// `D_004A4244` (flag manager) and the flag/model table behind it.
    pub const FLAG_MANAGER: i32 = 0x1154;

    pub const FLAG_TABLE: i32 = 0x16c8;
}

/// `Rider` fields the renderer wrapper reads.
#[allow(dead_code)]
pub(crate) mod rider {

    pub const MODEL: u32 = 0x780;

    pub const ANIM: u32 = 0x784;

    pub const LOD: u32 = 0x898;

    pub const ON_SCREEN: u32 = 0xb18;

    pub const HIDDEN: u32 = 0xb1c;

    pub const HANDLER: u32 = 0x77c;

    pub const SUB_STATE: u32 = 0x2f4;

    pub const MATRIX: u32 = 0x7c0;

    pub const POSITION: u32 = 0x110;
}

/// The wake-trail object's fields (reference `sWakeDCF28` in
/// `src/visualfx/boardwakefx.cpp`).
#[allow(dead_code)]
pub(crate) mod wake {

    pub const EMITTER: u32 = 0x174;

    pub const LIVE: u32 = 0x1e0;

    /// The rider this trail belongs to.
    pub const OBJ: u32 = 0x00;

    /// Number of live sections (the outer loop bound).
    pub const LIVE_2: u32 = 0x04;

    /// Section cursor: `(first + i) % max` picks the section slot.
    pub const CURSOR: u32 = 0x08;

    /// `sWakeStrip[5]`: the cross-sections, 0x70 bytes each.
    pub const STRIPS: u32 = 0x0c;

    /// Five element rings, one per point of a section (`sWakeElemBW`).
    pub const ROWS: u32 = 0x10;

    /// Five per-ring weights (the points fade out down the section).
    pub const VALS: u32 = 0x24;

    /// Ring time (advanced by `cBoardWakeFX_AdvanceRing`).
    pub const RING: u32 = 0x38;

    /// Set once the current trail mesh has been built.
    pub const BUILT: u32 = 0x3c;

    /// Scratch float.
    pub const F40: u32 = 0x40;

    /// A 0x40-byte sub-object.
    pub const SUB: u32 = 0x60;

    /// Trail colour (four floats).
    pub const COL: u32 = 0xa0;

    /// Non-zero while a previous point exists.
    pub const HAS_PREV: u32 = 0xb0;

    /// Points per section (`count` in the reference struct).
    pub const SPAN: u32 = 0xb4;

    /// Slots in a cross-section ring (`fB8`).
    pub const MAX: u32 = 0xb8;

    /// Section lifetime in seconds (`fBC`).
    pub const LIFE: u32 = 0xbc;
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

pub(crate) mod spray_callee {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// Cross-shard calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Transition managers.

// ---------------------------------------------------------------------------
// Speed-boost streamer.

// ---------------------------------------------------------------------------
// The graphics manager and its GS state stack.

// ---------------------------------------------------------------------------
// Streamers (cAirStreamerFX, cSpeedBoostStreamerFX).

// ---------------------------------------------------------------------------
// cPlayerPulseFX_Render.

// ---------------------------------------------------------------------------
// Small helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Spray FX random velocity.

/// `lwc1 fN, a`.
#[inline(always)]
pub(crate) fn ldf_2(c: &mut Cpu, n: usize, a: u32) -> FpuF32 {
    let v = Addr(a).read_fpu(c);
    c.f[n] = v.0;
    v
}

/// FPU register `n`.
#[inline(always)]
pub(crate) fn fr_2(c: &Cpu, n: usize) -> FpuF32 {
    FpuF32(c.f[n])
}

/// `swc1 fN, a`.
#[inline(always)]
pub(crate) fn stf(c: &mut Cpu, n: usize, a: u32) {
    let v = fr_2(c, n);
    Addr(a).write_fpu(c, v);
}

/// `lw`.
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

/// `lh`.
#[inline(always)]
pub(crate) fn lh(c: &mut Cpu, a: u32) -> u64 {
    c.lh(a)
}

/// The 20-byte render-state copy the compiler emits as two unaligned 8-byte
/// loads/stores plus a word, leaving the loaded values in the given GPRs.
#[inline(always)]
pub(crate) fn copy_render_state(
    c: &mut Cpu,
    r0: usize,
    r1: usize,
    word: usize,
    src: u32,
    dst: u32,
) {
    c.ldl(r0, p(src, 7));
    c.ldr(r0, src);
    c.ldl(r1, p(src, 0xf));
    c.ldr(r1, p(src, 8));
    c.g[word][0] = lw(c, p(src, 0x10));
    c.sdl(r0, p(dst, 0x1b));
    c.sdr(r0, p(dst, 0x14));
    c.sdl(r1, p(dst, 0x23));
    c.sdr(r1, p(dst, 0x1c));
    let w = c.g[word][0];
    c.sw(p(dst, 0x24), w);
}

// ---------------------------------------------------------------------------
// cPlayerPulseFX_Update (0x2e39d8).

// ---------------------------------------------------------------------------
// cTransitionMan_Render (0x2e47e8).

// ---------------------------------------------------------------------------
// cTransitionMan_Update.

// ---------------------------------------------------------------------------
// cTransitionMan_StartCaptured.

// ---------------------------------------------------------------------------
// Script engine: object teardown and the script sound-bank list.

// ---------------------------------------------------------------------------
// Transitions and lights.

// ---------------------------------------------------------------------------
// Lens FX (graphics/lensfx.cpp).

// ---------------------------------------------------------------------------
// Transitions.

// ---------------------------------------------------------------------------
// Visual FX.

// ---------------------------------------------------------------------------
// 0x0034d778 Fence_Render
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x002e4d88 SnowBox_ctor
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cSpeedBoostStreamerFX_UpdatePoints.
//
// The original is a dispatcher (it has an `__entries` twin): most of its blocks
// are separate resume points. Per docs/investigation/phase2-overrides.md the
// override stub sends every entry other than the function start to the
// generated twin, so this replacement handles the start only (`pc` is left at_7
// the loop head when an event asks to unwind, and the stub resumes there).
// The VU0 work is issued as the original's own COP2 macro ops.

pub(crate) mod snow_update {}

pub(crate) mod spray_fx {}

pub(crate) mod spray_rider {}

pub(crate) mod spray7 {}

pub(crate) mod rctx {}

pub(crate) mod spray8 {}

pub(crate) mod snowfall {}

// ---------------------------------------------------------------------------
// LensFX_ProjectSource (0x2e2b00)
// ---------------------------------------------------------------------------

/// The camera / view object (`*(gp + 0x2a90)`).
pub(crate) const LENS_CAMERA_GP: u32 = 0x2a90;

/// The camera's embedded projector (vtable pointer at +0x10d8).
pub(crate) const CAM_PROJECTOR_VT: u32 = 0x10d8;

/// Projector slot: `IsOccluded(point)` (non-zero hides the flare).
pub(crate) const VT_OCCLUDED: u32 = 0x2d8;

/// Projector slot: `Project(out, point)` (screen x/y at +0/+4, depth +8).
pub(crate) const VT_PROJECT: u32 = 0x2e0;

/// Lens flare: the light source it follows.
pub(crate) const LENS_SOURCE: u32 = 0x20;

/// Lens flare: visible / on-screen flags (halfwords).
pub(crate) const LENS_VISIBLE: u32 = 0x2c;

pub(crate) const LENS_ON_SCREEN: u32 = 0x2e;

/// Light source: world position (x, y, z) and its kind bits (`& 0x70`).
pub(crate) const SRC_POS: u32 = 0x1c;

pub(crate) const SRC_KIND: u32 = 0xc;

/// `void LensFX_ProjectSource(LensFX* lens, View* view)` (0x2e2b00): project
/// the flare's light source onto the screen. Hidden (occluded) sources clear
/// both flags. Visible ones in front of the camera get a sample rectangle
/// sized from their depth (clamped to 16x8 pixels, at least 1x1) centred on
/// the projected point and clipped to the view, a projected flare radius
/// (100/80/200 world units by source kind) and a horizontal screen offset
/// normalised to -1..1.
pub fn lens_fx_project_source(c: &mut Cpu) {
    guest(c, |c| {
        // Prologue; the source position as a homogeneous point at sp+0.
        c.cycles += 27;
        let frame = Frame::open(c, 0xc0);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 2);
        frame.save(c, S0, 0xb0);
        frame.save(c, S1, 0xa0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x90);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x80);
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x70);
        let lens = r32(c, S0);
        let view = r32(c, S1);
        let point = sp(c);
        let gp = c.g[GP][0] as u32;
        c.g[S2][0] = Addr(gp).off(LENS_CAMERA_GP).lw(c);
        let cam = r32(c, S2);
        c.g[V0][0] = Addr(lens).off(LENS_SOURCE).lw(c);
        let src = r32(c, V0);
        c.lwc1(0, src + SRC_POS);
        c.swc1(0, point);
        c.lwc1(1, src + SRC_POS + 4);
        c.swc1(1, point + 4);
        c.lwc1(0, src + SRC_POS + 8);
        c.swc1(2, point + 0xc);
        c.swc1(0, point + 8);

        // Occluded?
        c.g[V1][0] = Addr(cam).off(CAM_PROJECTOR_VT).lw(c);
        let vt = c.g[V1][0];
        let slot = VSlot::read(c, vt, VT_OCCLUDED);
        c.g[A0][0] = slot.delta;
        c.g[V0][0] = slot.func;
        c.g[A0][0] = slot.this(c.g[S2][0]);
        call_ptr(c, slot.func as u32, 0x002e_2b64)?;
        c.g[S3][0] = 1;
        if c.g[V0][0] != 0 {
            c.cycles += 3;
            Addr(lens).off(LENS_ON_SCREEN).sh(c, 0);
            Addr(lens).off(LENS_VISIBLE).sh(c, 0);
            c.cycles += 1;
            return epilogue(c, frame);
        }

        // Project it (screen point at sp+0x10).
        c.cycles += 16;
        c.g[A0][0] = sx(point.wrapping_add(0x10));
        Addr(lens).off(LENS_VISIBLE).sh(c, 1);
        c.g[A2][0] = c.g[SP][0];
        c.g[V0][0] = Addr(cam).off(CAM_PROJECTOR_VT).lw(c);
        let vt = c.g[V0][0];
        let slot = VSlot::read(c, vt, VT_PROJECT);
        c.g[A1][0] = slot.delta;
        c.g[V1][0] = slot.func;
        c.g[A1][0] = slot.this(c.g[S2][0]);
        call_ptr(c, slot.func as u32, 0x002e_2b98)?;
        let point = sp(c);
        let gp = c.g[GP][0] as u32;
        c.lwc1(2, point + 0x18);
        c.lwc1(0, gp.wrapping_sub(0x3a40));
        c.lwc1(1, gp.wrapping_sub(0x3a3c));
        c.mul_s(2, 2, 0);
        c.c_le_s(2, 1);
        if c.fcc() {
            // Behind the near plane: visible but not on screen.
            return epilogue(c, frame);
        }

        // Sample rectangle size from the depth: w = clamp(800 d, 1, 16),
        // h = clamp(400 d, 1, 8).
        c.cycles += 13;
        c.g[AT][0] = 0x4448_0000;
        c.mtc1(AT, 1);
        c.g[V1][0] = 0x10;
        c.g[AT][0] = 0x43c8_0000;
        c.mtc1(AT, 0);
        c.mul_s(1, 2, 1);
        c.mul_s(0, 2, 0);
        c.cvt_w_s(2, 1);
        c.mfc1(V0, 2);
        c.cvt_w_s(1, 0);
        c.mfc1(A1, 1);
        Addr(lens).off(LENS_ON_SCREEN).sh(c, 1);
        if (c.g[V0][0] as i64) <= 0 {
            c.cycles += 1;
            c.g[A0][0] = 1;
        } else {
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
            if c.g[V0][0] != 0 {
                c.g[A0][0] = c.g[V1][0];
            }
        }
        c.cycles += 2;
        c.g[V0][0] = 8;
        if (c.g[A1][0] as i64) <= 0 {
            c.cycles += 1;
            c.g[V1][0] = 1;
        } else {
            c.cycles += 4;
            c.g[V1][0] = c.g[V0][0];
            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A1][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                c.g[V1][0] = c.g[A1][0];
            }
        }

        // The rectangle around the projected point, clipped to the view.
        c.cycles += 39;
        c.g[A1][0] = c.g[V1][0];
        c.g[V0][0] = sx(((c.g[A0][0] as u32) as i32 >> 1) as u32);
        c.g[V1][0] = sx(((c.g[A1][0] as u32) as i32 >> 1) as u32);
        c.lwc1(4, point + 0x14);
        c.mtc1(V1, 1);
        c.cvt_s_w(1, 1);
        c.lwc1(3, point + 0x10);
        c.mtc1(V0, 0);
        c.cvt_s_w(0, 0);
        c.g[AT][0] = 0x4080_0000;
        c.mtc1(AT, 2);
        c.g[AT][0] = 0x4100_0000;
        c.mtc1(AT, 7);
        c.mtc1(A0, 5);
        c.cvt_s_w(5, 5);
        c.sub_s(1, 4, 1);
        c.g[AT][0] = 0x4180_0000;
        c.mtc1(AT, 6);
        c.sub_s(0, 3, 0);
        c.swc1(7, lens + 0x1c);
        c.sub_s(4, 4, 2);
        c.swc1(5, lens + 0x8);
        c.sub_s(3, 3, 7);
        c.swc1(1, lens + 0x4);
        c.mtc1(A1, 2);
        c.cvt_s_w(2, 2);
        c.swc1(0, lens);
        c.swc1(4, lens + 0x14);
        c.swc1(3, lens + 0x10);
        c.swc1(2, lens + 0xc);
        c.swc1(6, lens + 0x18);
        c.mtc1(0, 2);
        c.lwc1(0, view);
        c.lwc1(1, view + 0x8);
        c.c_le_s(2, 3);
        c.mov_s(5, 2);
        c.add_s(0, 0, 1);
        c.sub_s(0, 0, 6);
        if c.fcc() {
            c.cycles += 1;
            c.min_s(5, 3, 0);
        }
        c.cycles += 8;
        c.swc1(5, lens + 0x10);
        c.c_le_s(2, 4);
        c.mov_s(3, 2);
        c.lwc1(0, view + 0x4);
        c.lwc1(1, view + 0xc);
        c.add_s(0, 0, 1);
        c.sub_s(0, 0, 7);
        if c.fcc() {
            c.cycles += 1;
            c.min_s(3, 4, 0);
        }

        // Flare radius by source kind (f2; 0 for the other kinds).
        c.cycles += 7;
        c.swc1(3, lens + 0x14);
        c.g[A0][0] = 0x20;
        c.g[V0][0] = Addr(lens).off(LENS_SOURCE).lw(c);
        let src = r32(c, V0);
        c.g[V1][0] = Addr(src).off(SRC_KIND).lw(c);
        c.g[V1][0] &= 0x70;
        let kind = c.g[V1][0];
        c.g[V0][0] = (kind < 0x21) as u64;
        let radius_bits = if kind == 0x20 {
            c.cycles += 4;
            Some(0x42a0_0000)
        } else if kind < 0x21 {
            c.cycles += 2;
            c.g[V0][0] = 0x10;
            c.cycles += 2;
            if kind == 0x10 {
                c.cycles += 4;
                Some(0x42c8_0000)
            } else {
                c.cycles += 2;
                None
            }
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0x10;
            c.cycles += 3;
            c.g[V0][0] = 0x40;
            c.cycles += 2;
            if kind == 0x40 {
                Some(0x4348_0000)
            } else {
                None
            }
        };
        if let Some(bits) = radius_bits {
            c.g[AT][0] = bits;
            c.mtc1(AT, 2);
        }
        c.lwc1(0, view + 0x18);
        if radius_bits.is_some() || kind < 0x21 {
            c.cycles += 1;
        }
        c.g[A0][0] = sx(point.wrapping_add(0x40));

        // Project the point offset by the radius (out at sp+0x40).
        c.cycles += 41;
        c.lwc1(1, view + 0x28);
        c.g[A2][0] = sx(point.wrapping_add(0x30));
        c.lwc1(3, view + 0x38);
        c.mul_s(4, 0, 2);
        c.mul_s(5, 1, 2);
        c.swc1(0, point + 0x20);
        c.mul_s(2, 3, 2);
        c.swc1(1, point + 0x24);
        c.swc1(4, point + 0x40);
        c.swc1(3, point + 0x28);
        c.swc1(2, point + 0x48);
        c.swc1(4, point + 0x50);
        c.swc1(2, point + 0x58);
        c.swc1(5, point + 0x44);
        c.swc1(5, point + 0x54);
        Addr(point).off(0x4c).sw(c, 0);
        c.lqc2(3, point);
        c.lqc2(4, point + 0x40);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, point + 0x60);
        c.lq(2, point + 0x60);
        c.sq(2, point + 0x30);
        c.g[V1][0] = Addr(cam).off(CAM_PROJECTOR_VT).lw(c);
        let vt = c.g[V1][0];
        let slot = VSlot::read(c, vt, VT_PROJECT);
        c.g[A1][0] = slot.delta;
        c.g[V0][0] = slot.func;
        c.g[A1][0] = slot.this(c.g[S2][0]);
        call_ptr(c, slot.func as u32, 0x002e_2dc0)?;
        let point = sp(c);
        let gp = c.g[GP][0] as u32;
        c.lwc1(0, point + 0x48);
        c.lwc1(3, point + 0x10);
        c.swc1(0, lens + 0x24);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 4);
        c.lwc1(0, view);
        c.lwc1(2, view + 0x8);
        c.sub_s(0, 3, 0);
        c.lwc1(1, gp.wrapping_sub(0x3a38));
        c.add_s(0, 0, 0);
        c.div_s(0, 0, 2);
        c.sub_s(0, 0, 4);
        c.mul_s(1, 0, 1);
        c.swc1(1, lens + 0x28);
        c.cycles += 1;
        epilogue(c, frame)
    });

    fn epilogue(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
        c.cycles += 6;
        frame.restore(c, S0, 0xb0);
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore_ra(c, 0x70);
        frame.close(c);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// VU0 macro sequences shared by the ports below (the original's exact ops)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cBoardWakeFX_BuildTrail (0x2ddd30)
// ---------------------------------------------------------------------------

// ------------------------------------------- LensFX_UpdateSourceVisibility

/// `void LensFX_UpdateSourceVisibility(LensFX* self)` (0x2e3130): refresh
/// how visible each lens-flare source is. Nothing while `+0x6494` is set.
/// When the occlusion test is on (`gp+0xa28`), each of the `+0x6490`
/// sources (0x210-byte records from `+0x6070`) whose flag at `+0x2e` is set
/// asks the occlusion query (virtual `+0x20` of `+0x649c`) and stores its
/// result, or the source's fallback (`+0x6694`), at `+0x6274`. Then for
/// each source the per-element visibility of its element list (count at
/// `+0x60 + 4 i`, 0x30-byte elements at `+0x6088 + 0x3000 i`): queried
/// elements (flag at +0xe) store the query result, or else copy the value
/// from the source's own element (at `+0x6068 + 0x3000 i`), into their
/// target's `+0x40`.
pub fn lens_fx_update_source_visibility(c: &mut Cpu) {
    /// LensFX fields.
    const BUSY: u32 = 0x6494;
    const SOURCE_COUNT: u32 = 0x6490;
    const OCCLUSION: u32 = 0x649c;
    const SOURCES: u32 = 0x6070;
    const SOURCE_SIZE: u32 = 0x210;
    const SOURCE_FALLBACK: u32 = 0x6694;
    const SOURCE_QUERIED: u32 = 0x609e;
    const SOURCE_VISIBILITY: u32 = 0x6274;
    const ELEMENT_COUNTS: u32 = 0x60;
    const ELEMENT_SIZE: u32 = 0x30;
    /// `gp+0xa28`: occlusion queries enabled.
    const OCCLUSION_ON_GP: u32 = 0xa28;
    /// Loop heads, for event delivery.
    const SOURCE_HEAD: u32 = 0x002e_3190;
    const LIST_HEAD: u32 = 0x002e_3228;
    const ELEMENT_HEAD: u32 = 0x002e_3280;

    /// `occlusion->Query(self, at, &out)` (virtual +0x20) with `out` at
    /// `sp+out_off` zeroed first; `a1` is already the query position.
    fn query(c: &mut Cpu, this: u32, out_off: u32, ret: u32) -> crate::call::Flow {
        c.g[V1][0] = c.lw(this.wrapping_add(OCCLUSION));
        c.sw(sp(c) + out_off, 0);
        c.g[A2][0] = if out_off == 0 {
            c.g[SP][0]
        } else {
            sx(sp(c) + out_off)
        };
        c.g[A0][0] = c.lh(r32(c, V1).wrapping_add(0x20));
        c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x24));
        let target = r32(c, V0);
        c.g[A0][0] = sx(this.wrapping_add(r32(c, A0)));
        call_ptr(c, target, ret)
    }

    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S2, 0x90);
        frame.save(c, S0, 0xb0);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0xa0);
        frame.save(c, S3, 0x80);
        frame.save(c, S4, 0x70);
        frame.save(c, S5, 0x60);
        frame.save(c, S6, 0x50);
        frame.save(c, S7, 0x40);
        frame.save(c, FP, 0x30);
        frame.save_ra(c, 0x20);
        let this = r32(c, S2);
        c.g[V0][0] = c.lw(this.wrapping_add(BUSY));
        frame.restore(c, S0, 0xb0);
        if c.g[V0][0] == 0 {
            // The sources' own visibility.
            c.cycles += 4;
            c.g[V0][0] = c.lw(r32(c, GP).wrapping_add(OCCLUSION_ON_GP));
            c.g[S5][0] = 0;
            c.g[V1][0] = c.lw(this.wrapping_add(SOURCE_COUNT));
            if c.g[V0][0] != 0 {
                c.cycles += 2;
                c.g[S4][0] = 0;
                if (c.g[V1][0] as i64) > 0 {
                    c.cycles += 3;
                    c.g[S3][0] = sx(this.wrapping_add(SOURCE_FALLBACK));
                    c.g[S1][0] = sx(this.wrapping_add(SOURCES));
                    c.g[S0][0] = c.g[S2][0];
                    loop {
                        c.cycles += 3;
                        let src = r32(c, S0);
                        c.g[V0][0] = c.lhu(src.wrapping_add(SOURCE_QUERIED));
                        c.g[A1][0] = c.g[S1][0];
                        if c.g[V0][0] != 0 {
                            c.cycles += 9;
                            query(c, this, 0, 0x002e_31b8)?;
                            c.lwc1(0, sp(c));
                            if c.g[V0][0] == 0 {
                                c.cycles += 1;
                                c.lwc1(0, r32(c, S3));
                            }
                            c.cycles += 1;
                            c.swc1(0, src.wrapping_add(SOURCE_VISIBILITY));
                        }
                        c.cycles += 8;
                        c.g[V0][0] = c.lw(this.wrapping_add(SOURCE_COUNT));
                        c.g[S4][0] = sx(r32(c, S4).wrapping_add(1));
                        c.g[S3][0] = sx(r32(c, S3).wrapping_add(SOURCE_SIZE));
                        c.g[S1][0] = sx(r32(c, S1).wrapping_add(SOURCE_SIZE));
                        c.g[V1][0] = c.g[V0][0];
                        let more = (c.g[S4][0] as i64) < (c.g[V0][0] as i64);
                        c.g[V0][0] = more as u64;
                        c.g[S0][0] = sx(src.wrapping_add(SOURCE_SIZE));
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, SOURCE_HEAD);
                        }
                    }
                }
            }

            // The element lists.
            c.cycles += 2;
            c.g[A0][0] = 0;
            if (c.g[V1][0] as i64) > 0 {
                c.cycles += 14;
                let sp0 = sp(c);
                c.g[V0][0] = 0x6000;
                c.g[V1][0] = sx(r32(c, S5) << 3);
                c.g[A1][0] = c.g[V0][0] | 0x88;
                c.sw(sp0 + 0x8, c.g[V1][0]);
                c.mult(0, V0, S5, V0);
                c.sw(sp0 + 0x10, c.g[A1][0]);
                c.g[V1][0] = sx(this.wrapping_add(ELEMENT_COUNTS));
                c.sw(sp0 + 0xc, c.g[V1][0]);
                c.g[A1][0] = sx(r32(c, V0).wrapping_add(0x88));
                c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x68));
                c.sw(sp0 + 0x14, c.g[A1][0]);
                c.g[V0][0] = sx(this.wrapping_add(r32(c, V0)));
                c.sw(sp0 + 0x18, c.g[V0][0]);
                c.g[V0][0] = sx(r32(c, A0) << 2);
                loop {
                    // List a0: its count, the element pointers.
                    c.cycles += 9;
                    let sp0 = sp(c);
                    c.g[V1][0] = c.lw(sp0 + 0x8);
                    c.g[S6][0] = c.g[V0][0];
                    c.g[A1][0] = c.lw(sp0 + 0xc);
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
                    c.g[S4][0] = 0;
                    c.g[V1][0] = sx(r32(c, A1).wrapping_add(r32(c, V0)));
                    c.g[V0][0] = c.lw(r32(c, V1));
                    c.g[FP][0] = sx(r32(c, A0).wrapping_add(1));
                    if (c.g[V0][0] as i64) > 0 {
                        c.cycles += 13;
                        c.g[V0][0] = 0x3000;
                        c.g[S7][0] = c.g[V1][0];
                        c.mult(0, A0, A0, V0);
                        c.g[V1][0] = c.lw(sp0 + 0x10);
                        c.g[A1][0] = c.lw(sp0 + 0x14);
                        c.g[S5][0] = c.g[S6][0];
                        c.g[V0][0] = sx(r32(c, A0).wrapping_add(r32(c, V1)));
                        c.g[S3][0] = sx(r32(c, V0).wrapping_add(this));
                        c.g[V1][0] = sx(r32(c, A0).wrapping_add(r32(c, A1)));
                        c.g[V0][0] = c.lw(sp0 + 0x18);
                        c.g[S0][0] = sx(r32(c, V1).wrapping_add(this));
                        c.g[S1][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                        loop {
                            c.cycles += 3;
                            let el = r32(c, S0);
                            c.g[V0][0] = c.lhu(el.wrapping_add(0xe));
                            c.g[A1][0] = c.g[S1][0];
                            if c.g[V0][0] != 0 {
                                c.cycles += 9;
                                query(c, this, 0x4, 0x002e_32a8)?;
                                c.lwc1(0, sp(c) + 0x4);
                                if c.g[V0][0] != 0 {
                                    // The query result.
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw(el);
                                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S6)));
                                    c.swc1(0, r32(c, V0).wrapping_add(0x40));
                                } else {
                                    // The source element's value.
                                    c.cycles += 6;
                                    c.g[V0][0] = c.lw(r32(c, S3));
                                    c.g[V1][0] = c.lw(el);
                                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S5)));
                                    c.lwc1(0, r32(c, V0).wrapping_add(0x40));
                                    c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, S5)));
                                    c.swc1(0, r32(c, V1).wrapping_add(0x40));
                                }
                            }
                            c.cycles += 7;
                            c.g[V0][0] = c.lw(r32(c, S7));
                            c.g[S4][0] = sx(r32(c, S4).wrapping_add(1));
                            c.g[S3][0] = sx(r32(c, S3).wrapping_add(ELEMENT_SIZE));
                            c.g[S0][0] = sx(el.wrapping_add(ELEMENT_SIZE));
                            let more = (c.g[S4][0] as i64) < (c.g[V0][0] as i64);
                            c.g[V0][0] = more as u64;
                            c.g[S1][0] = sx(r32(c, S1).wrapping_add(ELEMENT_SIZE));
                            if !more {
                                break;
                            }
                            if event_due(c) {
                                deliver_event_here(c, ELEMENT_HEAD);
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(this.wrapping_add(SOURCE_COUNT));
                    c.g[A0][0] = c.g[FP][0];
                    let more = (c.g[A0][0] as i64) < (c.g[V0][0] as i64);
                    c.g[V0][0] = sx(r32(c, A0) << 2);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, LIST_HEAD);
                    }
                }
            }
            c.cycles += 1;
            frame.restore(c, S0, 0xb0);
        }
        c.cycles += 11;
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore(c, S5, 0x60);
        frame.restore(c, S6, 0x50);
        frame.restore(c, S7, 0x40);
        frame.restore(c, FP, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    });
}

// ------------------------------------------------- LensFX_DrawFlareQuad

pub(crate) mod flare_set {}

pub(crate) mod spray9 {}

pub(crate) mod lens_prep {
    use super::*;

    /// The camera / graphics object (`*(gp + 0x2a90)`), its interface's
    /// vtable pointer at +0x10d8.
    pub const CAMERA_GP: u32 = 0x2a90;

    pub const CAM_VT: u32 = 0x10d8;

    /// Interface slots: `GetViewRect(out)` (16-byte struct returned through
    /// a hidden pointer), `GetViewMatrix()` (returns a 4x4 matrix pointer),
    /// `GetFov(&x, &y, &z)`.
    pub const VT_VIEW_RECT: u32 = 0xe0;

    pub const VT_VIEW_MATRIX: u32 = 0x118;

    pub const VT_FOV: u32 = 0xf0;

    /// LensFX: view rect copy at +0, view matrix copy at +0x10, the three
    /// FOV outputs at +0x50/+0x54/+0x58, per-view source counts at +0x60,
    /// per-view flare arrays (0x3000 bytes, 0x30 per flare) at +0x68, per-view
    /// sun state (0x210 bytes) at +0x6070.
    pub const MATRIX: u32 = 0x10;

    pub const FOV_X: u32 = 0x50;

    pub const FOV_Y: u32 = 0x54;

    pub const FOV_Z: u32 = 0x58;

    pub const COUNTS: u32 = 0x60;

    pub const FLARES: u32 = 0x68;

    pub const FLARE_VIEW_SIZE: u64 = 0x3000;

    pub const FLARE_SIZE: u32 = 0x30;

    pub const SUN: u32 = 0x6070;

    pub const SUN_SIZE: u64 = 0x210;

    pub const UPDATE_SUN_POSITION: Callee = Callee {
        addr: 0x002f_4db8,
        f: ee::s09::LensFX_UpdateSunPosition,
    };

    pub const PROJECT_SOURCE: Callee = Callee {
        addr: 0x002e_2b00,
        f: ee::s09::LensFX_ProjectSource,
    };
}

// ---------------------------------------------------------------------------
// cBoardWakeFX_AdvanceRing (0x2de058)

// -------------------------------------------------------- LensFX_DrawFlares

/// `void LensFX_PrepareView(LensFX* fx, int view)` (0x2e3338): per view,
/// before the flares are drawn: copy the camera's view rect, view matrix
/// (VU0 quadword copy) and FOV values into the lens FX, update the sun
/// position for this view, then project every flare source of the view.
pub fn lens_fx_prepare_view(c: &mut Cpu) {
    use crate::call::VSlot;
    use lens_prep::*;
    guest(c, |c| {
        c.cycles += 59;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        frame.save(c, S3, 0x20);
        c.g[S1][0] = c.g[A0][0]; // fx
        frame.save(c, S2, 0x30);
        c.g[S3][0] = c.g[A1][0]; // view
        frame.save_ra(c, 0x10);
        c.g[A0][0] = c.g[SP][0];
        let gp = r32(c, GP);
        c.g[S0][0] = Addr(gp.wrapping_add(CAMERA_GP)).lw(c);
        let cam = c.g[S0][0];

        // The view rect, returned into sp+0 and copied (unaligned) to fx+0.
        c.g[V0][0] = Addr((cam as u32).wrapping_add(CAM_VT)).lw(c);
        let vt = c.g[V0][0];
        let slot = VSlot::read(c, vt, VT_VIEW_RECT);
        c.g[V1][0] = slot.func;
        c.g[A1][0] = slot.this(cam);
        call_ptr(c, slot.func as u32, 0x002e_3374)?;
        let (stack, fx) = (sp(c), r32(c, S1));
        c.ldl(V0, stack.wrapping_add(0x7));
        c.ldr(V0, stack);
        c.ldl(V1, stack.wrapping_add(0xf));
        c.ldr(V1, stack.wrapping_add(0x8));
        c.sdl(V0, fx.wrapping_add(0x7));
        c.sdr(V0, fx);
        c.sdl(V1, fx.wrapping_add(0xf));
        c.sdr(V1, fx.wrapping_add(0x8));

        // The view matrix.
        c.g[V1][0] = Addr((cam as u32).wrapping_add(CAM_VT)).lw(c);
        let vt = c.g[V1][0];
        let slot = VSlot::read(c, vt, VT_VIEW_MATRIX);
        c.g[V0][0] = slot.func;
        c.g[A0][0] = slot.this(cam);
        call_ptr(c, slot.func as u32, 0x002e_33a8)?;
        let src = r32(c, V0);
        let dst = fx.wrapping_add(MATRIX);
        c.g[V1][0] = sx(dst);
        for row in 0..4u32 {
            c.lqc2(1 + row as usize, src.wrapping_add(0x10 * row));
        }
        for row in 0..4u32 {
            c.sqc2(1 + row as usize, dst.wrapping_add(0x10 * row));
        }

        // The FOV values.
        c.g[V1][0] = Addr((cam as u32).wrapping_add(CAM_VT)).lw(c);
        c.g[A3][0] = sx(fx.wrapping_add(FOV_Z));
        c.g[A1][0] = sx(fx.wrapping_add(FOV_X));
        c.g[A2][0] = sx(fx.wrapping_add(FOV_Y));
        let vt = c.g[V1][0];
        let slot = VSlot::read(c, vt, VT_FOV);
        c.g[S2][0] = 0;
        c.g[V0][0] = slot.func;
        c.g[A0][0] = slot.this(cam);
        call_ptr(c, slot.func as u32, 0x002e_33f0)?;

        // The sun of this view.
        c.g[A0][0] = SUN_SIZE;
        c.g[V0][0] = sx(fx.wrapping_add(SUN));
        c.mult(0, A0, S3, A0);
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S3][0];
        c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
        UPDATE_SUN_POSITION.call(c, 0x002e_340c)?;

        // Project the view's flare sources.
        c.g[A0][0] = sx(r32(c, S3) << 2);
        c.g[V0][0] = sx(fx.wrapping_add(COUNTS));
        c.g[A3][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
        c.g[V1][0] = Addr(r32(c, A3)).lw(c);
        c.g[V0][0] = FLARE_VIEW_SIZE;
        if (c.g[V1][0] as i64) > 0 {
            c.cycles += 5;
            c.g[V1][0] = sx(fx.wrapping_add(FLARES));
            c.mult(0, V0, S3, V0);
            c.g[S3][0] = c.g[A3][0]; // &counts[view]
            c.g[S0][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
            loop {
                c.cycles += 8;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                PROJECT_SOURCE.call(c, 0x002e_3444)?;
                c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
                c.g[V0][0] = Addr(r32(c, S3)).lw(c);
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[S0][0] = sx(r32(c, S0).wrapping_add(FLARE_SIZE));
                if c.g[V0][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002e_3438);
                }
            }
        }

        c.cycles += 7;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cDynamicSprayFX_QueueBurst (0x2e23e0)

// ---------------------------------------------------------------------------
// WorldPainter_GetWeather48 (0x2ee600)

// ---------------------------------------------------------------------------
// LensFX_Render (0x2e30d0)

// ---------------------------------------------------------------------------
// LensFX_AddSources (0x2e2ff8, boardwakefx.cpp)

// ---------------------------------------------------------------------------
// LensFX_UpdateCallback (0x2e3110)

// ---------------------------------------------------------------------------
// cDynamicSprayFX_UpdateEmitterEnables (0x2e2550)

pub(crate) mod spray_emitter1 {}

// ---------------------------------------------------------------------------
// cBoardWakeFX_Reset

// ---------------------------------------------------------------------------
// cDynamicSprayFX_ConfigureForRider (0x2e26b8)

// ---------------------------------------------------------------------------
// RiderBase_CtorCheatCode (0x2f6238) and cPlayerPulseFX_ctor (0x2e3680)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::elf_image;

    use crate::difftest::events::schedule;

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::put_words;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::SP as STACK_TOP;

    use ssx3_ee as ee;

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    pub(crate) const SEEDS_3: u32 = 160;

    /// Fixed fixture areas, above the range `fakes::ptr` hands out (which is
    /// `DATA..DATA+0x100000`) and clear of the fake call log at 0x900000.
    pub(crate) const CTX: u32 = DATA + 0x20_0000;

    pub(crate) const TOP: u32 = DATA + 0x22_0000;

    pub(crate) const TEX: u32 = DATA + 0x23_0000;

    pub(crate) const BASE: u32 = DATA + 0x30_0000;

    pub(crate) fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        f(lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo))
    }

    /// A render context object (vtable, render-state stack and a few random
    /// state words).
    pub(crate) fn ctx_at(c: &mut Cpu, r: &mut Rng, obj: u32, top: u32, slots: &[u32]) -> u32 {
        let vt = vtable(c, r, slots);
        c.bus.write32(obj + ctx::VTABLE, vt);
        c.bus.write32(obj + ctx::TOP, top);
        for i in 0..8 {
            c.bus.write32(top + 4 * i, r.next_u32());
        }
        vt
    }

    /// `gp+0x2a90` (the game's render context) with a texture table.
    pub(crate) fn put_ctx(c: &mut Cpu, r: &mut Rng, slots: &[u32]) -> u32 {
        c.bus.write32(GAME_GP + 0x2a90, CTX);
        c.bus.write32(CTX + ctx::TEX_IDS, TEX);
        ctx_at(c, r, CTX, TOP, slots)
    }

    // --------------------------------------------------- cTransitionMan_Update

    // -----------------------------------------------------------------------
    // cTransitionMan_StartCaptured.

    // ------------------------------------------------------------------
    // Transitions and lights.

    // ------------------------------------------------------------------
    // Lens FX.

    // ------------------------------------------------------------ transitions

    // ---------------------------------------------------------------- effects

    // ------------------------------------------------------------- VisualFX.

    // -- 0x002e4d88 SnowBox_ctor ----------------------------------------

    // Fixture layout (all inside RAM, away from the stack).

    pub(crate) use crate::game::ai::ai::rider_spin_sub_handle_input;

    // -- 0x00133308 RiderSpinSub_HandleInput -------------------------------

    pub(crate) mod spin_input {
        use super::*;
        use crate::difftest::fakes::{fake_call, machine, FAKE};
        use crate::difftest::{check, elf_image, put_vec, Rng, DATA, GAME_GP};

        /// The objects (zeroed RAM except the fields written below).
        const THIS: u32 = DATA + 0x5_0000;
        const PAD: u32 = DATA + 0x5_0100;
        const RIDER: u32 = DATA + 0x5_1000;
        const STATE: u32 = DATA + 0x5_2000;
        const CTRL: u32 = DATA + 0x5_3000;
        const CTRL_VT: u32 = DATA + 0x5_3100;
        const SEQ_LISTS: u32 = DATA + 0x5_3200;
        const SEQ: u32 = DATA + 0x5_3300;
        const ANIM_STATE: u32 = DATA + 0x5_4000;
        const METRIX: u32 = DATA + 0x5_5000;
        const OVERLAPS: u32 = DATA + 0x5_6000;
        const BE_LIBRARY: u32 = DATA + 0x5_7000;
        const BE_OBJ: u32 = DATA + 0x5_7100;
        const BE_VT: u32 = DATA + 0x5_7200;
        const WORLD: u32 = DATA + 0x5_8000;
        const WORLD_84: u32 = DATA + 0x5_8100;
        const WORLD_TABLE: u32 = DATA + 0x5_8200;
        /// The static animation table (28-byte entries; `+0` the entry kind
        /// `AnimController_GetLayerAnimEntry` returns).
        const ANIM_TABLE: u32 = 0x0044_6990;
        /// The behaviour library's interface objects (`BELibrary_GetInterface`).
        const BE_INTERFACES: u32 = 0x0053_08a8;
        /// Fake methods: the behaviour interface getter, and the controller's
        /// "current animation kind" (answers 0x207: `PlayAnim` and
        /// `GetCurrentAnimLength` stop there).
        const FAKE_BE: u32 = FAKE;
        const FAKE_ANIM_KIND: u32 = FAKE + 0x10;

        fn f(x: f32) -> u32 {
            x.to_bits()
        }

        /// The fake hook: the animation-kind method answers 0x207.
        fn miss(c: &mut Cpu, target: u32) {
            fake_call(c, target);
            if target == FAKE_ANIM_KIND {
                c.g[V0][0] = 0x207;
            }
        }

        /// A 6-bit signed stick field: centred half of the time.
        fn axis(r: &mut Rng) -> u32 {
            if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32() & 0x3f
            }
        }

        /// An angle-like float: 0, a half / whole turn, or random.
        fn angle(r: &mut Rng) -> u32 {
            match r.next_u32() % 6 {
                0 | 1 => 0,
                2 => f(std::f32::consts::PI),
                3 => f(-std::f32::consts::PI),
                4 => f(2.0 * std::f32::consts::PI),
                _ => r.f32(7.0),
            }
        }

        fn setup(c: &mut Cpu, seed: u32) {
            let mut r = machine(c, seed, 0x0013_3308, 6);
            let r = &mut r;
            c.hooks.miss = miss;
            elf_image(c);
            let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
            // Runtime-computed globals past the image (gp+0x1ba0..): half
            // turn, epsilon, lean limits, gains, full turns, clamp.
            for (off, v) in [
                (0x1ba0, std::f32::consts::PI),
                (0x1ba4, 0.01),
                (0x1ba8, 0.6),
                (0x1bac, 0.5),
                (0x1bb0, 0.3),
                (0x1bb4, 2.0 * std::f32::consts::PI),
                (0x1bb8, 2.0 * std::f32::consts::PI),
                (0x1bbc, 1.0),
            ] {
                w(c, GAME_GP + off, f(v));
            }
            // The behaviour library: the singleton exists, interface 0 is an
            // object whose getter is a fake; the character tables give a
            // divisor (character 0 of player 0).
            w(c, GAME_GP - 0x1f04, BE_LIBRARY);
            w(c, GAME_GP - 0x1efc, 0);
            w(c, BE_INTERFACES, BE_OBJ);
            w(c, BE_OBJ + 4, BE_VT);
            w(c, BE_VT + 0xc, FAKE_BE);
            c.bus.write8(0x0053_08e2, 10);
            c.bus.write8(0x0053_08e4, 10);
            // The world chain `Rider_TryAirReverse` reads (entry 0: zero).
            w(c, GAME_GP - 0x848, WORLD);
            w(c, WORLD + 0x84, WORLD_84);
            w(c, WORLD_84 + 0x44, WORLD_TABLE);

            // The pad: never the reset bit (12); the other buttons, the
            // trick byte and the axes at random, centred often. Every third
            // seed has no lean input at all (and no lean): the animation
            // choice at the end runs only then.
            let calm = seed % 3 == 0;
            let buttons = (r.next_u32() & !0x3f00_1000) | axis(r) << 24;
            let mut sticks = axis(r) | axis(r) << 6 | axis(r) << 12 | (r.next_u32() & 3) << 18;
            sticks |= r.next_u32() & 0xfff0_0000;
            if calm {
                sticks &= !0x000f_ffc0;
            }
            w(c, PAD, buttons);
            w(c, PAD + 4, sticks);

            // The spin sub-state.
            w(c, THIS + 0x0, r.next_u32() % 5); // MODE
            w(c, THIS + 0x4, 6); // trick state: `UpdateTrick` only reads the layer
            w(c, THIS + 0x8, r.next_u32());
            w(c, THIS + 0xc, r.next_u32() % 5); // PHASE
            let spin_target = angle(r);
            let flip_target = angle(r);
            w(c, THIS + 0x10, flip_target);
            w(c, THIS + 0x14, spin_target);
            w(
                c,
                THIS + 0x18,
                if r.next_u32() % 2 == 0 {
                    flip_target
                } else {
                    angle(r)
                },
            );
            w(
                c,
                THIS + 0x1c,
                if r.next_u32() % 2 == 0 {
                    spin_target
                } else {
                    angle(r)
                },
            );
            for off in [0x20, 0x24, 0x30, 0x34] {
                w(c, THIS + off, r.f32(10.0));
            }
            let (lean_x, lean_y) = if calm { (0, 0) } else { (angle(r), angle(r)) };
            w(c, THIS + 0x28, lean_x);
            w(c, THIS + 0x2c, lean_y);
            w(c, THIS + 0x38, r.f32(8.0));
            w(c, THIS + 0x3c, r.f32(8.0));
            w(c, THIS + 0x44, r.next_u32() % 2);
            for off in [0x48, 0x4c, 0x50, 0x54] {
                w(
                    c,
                    THIS + off,
                    if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
                );
            }
            w(c, THIS + 0x58, RIDER);

            // The rider: in the air (main state 2: no rail or handplant
            // search), no boost (`Rider_AddBoost` returns at once).
            w(c, RIDER + 0x77c, STATE);
            w(c, STATE + 0xde0, 2);
            w(c, RIDER + 0x784, CTRL);
            w(c, RIDER + 0x788, ANIM_STATE);
            w(c, RIDER + 0x790, METRIX);
            w(c, RIDER + 0x860, OVERLAPS);
            w(c, RIDER + 0x304, 3);
            w(c, RIDER + 0x2f4, r.next_u32() % 10);
            w(c, RIDER + 0x86c, 0);
            w(c, RIDER + 0xb34, 1 + r.next_u32() % 5);
            w(c, RIDER + 0x2dc, r.f32(5.0));
            w(c, RIDER + 0x2e0, r.f32(5.0));
            w(
                c,
                RIDER + 0x2ec,
                if r.next_u32() % 2 == 0 { 0 } else { r.f32(1.0) },
            );
            w(c, RIDER + 0x320, r.next_u32() % 2);
            w(c, RIDER + 0x324, r.next_u32() % 2);
            w(
                c,
                RIDER + 0x28c,
                if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
            );
            w(
                c,
                RIDER + 0x298,
                if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
            );
            // `Rider_TryAirReverse` (anim kinds 1 and 3) gives up: the
            // rider's up vector points against the reference.
            put_vec(c, RIDER + 0x180, [f(1.0), 0, 0, 0]);
            put_vec(c, ANIM_STATE + 0x20, [f(-1.0), 0, 0, 0]);
            w(c, ANIM_STATE + 0xac, r.next_u32() % 4);
            w(c, ANIM_STATE + 0x98, r.f32(2.0));
            w(c, ANIM_STATE + 0xa0, r.f32(2.0));
            // The metrix: zeroed (no trick to announce); the spin flag.
            w(c, METRIX + 0x14, r.f32(1.0));

            // The animation controller: layer 2 plays `id` (spin poses
            // 0x10d..0x128, 0x11f, 0x120, 0x131, tweaks, "none"), whose
            // table kind is a trick (0x12..0x14), 2, 9 or other.
            const IDS: [u32; 6] = [0x11f, 0x120, 0x131, 0x129, 0x1b6, 0x200];
            let id = if r.next_u32() % 2 == 0 {
                0x10d + r.next_u32() % 0x1c
            } else {
                IDS[(r.next_u32() % 6) as usize]
            };
            const KINDS: [u32; 7] = [0x12, 0x13, 0x14, 2, 2, 9, 0];
            w(
                c,
                ANIM_TABLE + id * 0x1c,
                KINDS[(r.next_u32() % 7) as usize],
            );
            w(c, CTRL + 8, id);
            w(c, CTRL + 0x1c, f(1.0));
            w(c, CTRL + 0x50, SEQ_LISTS);
            w(c, CTRL + 0x58, CTRL_VT);
            w(c, CTRL_VT + 0x24, FAKE_ANIM_KIND);
            w(c, SEQ_LISTS + 0x14, SEQ);
            w(c, SEQ + 0xc0, r.next_u32() % 2);

            // Rare paths made common (on top of the random state, all with
            // no lean and no trick on the layer):
            match seed % 9 {
                // The spin settles this tick (phase 1 → 2, stick centred,
                // rotation at its targets): the landing-blend jump table on
                // a spin pose (or the default).
                3 => {
                    w(c, THIS + 0xc, 1);
                    w(c, PAD, buttons & !0x3f00_0000);
                    w(c, PAD + 4, sticks & !0x3f);
                    w(c, THIS + 0x18, flip_target);
                    w(c, THIS + 0x1c, spin_target);
                    w(c, THIS + 0x54, f(10.0));
                    let id = if seed % 2 == 0 {
                        0x10d + r.next_u32() % 0x1c
                    } else {
                        0x200
                    };
                    w(c, CTRL + 8, id);
                    w(c, ANIM_TABLE + id * 0x1c, if seed % 4 == 1 { 0 } else { 2 });
                }
                // A further half turn queued in phase 1 with the layer on a
                // kind-2 entry: the flip-pose choice.
                6 => {
                    w(c, THIS + 0xc, 1);
                    w(c, THIS + 0x44, 1);
                    let id = 0x10d + r.next_u32() % 0x1c;
                    w(c, CTRL + 8, id);
                    w(c, ANIM_TABLE + id * 0x1c, 2);
                }
                _ => {}
            }

            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PAD);
            // The generated body (no override slot yet) dispatches on `pc`:
            // enter at the start.
            c.pc = 0x0013_3308;
        }

        /// `RiderSpinSub_HandleInput`: every hold mode and spin phase,
        /// centred and pushed stick axes, targets reached or not, with and
        /// without a trick on the layer, the animation choices (including
        /// the landing-blend jump table) and fake callees that unwind.
        #[test]
        fn rider_spin_sub_handle_input_matches() {
            check(
                ssx3_ee::s01::f_00133308__generated,
                rider_spin_sub_handle_input,
                300,
                &setup,
            );
        }
    }

    // -- 0x002e4f50 SnowBox_Update ------------------------------------------

    // ------------------------------------------- cDynamicSprayFX_Update

    use crate::difftest::events::Events;

    /// A real leaf returning 0 (`RiderIface_HasVisited`: `v0 = 0; jr ra`),
    /// for vtable slots whose zero answer the fakes never give.
    pub(crate) const RETURN_ZERO_2: u32 = 0x0014_06c0;

    /// Write vtable slot_2 `off` (`{delta, func}`) at `vt`.
    pub(crate) fn slot_d(c: &mut Cpu, vt: u32, off: u32, delta: i16, func: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, func);
    }

    /// Occluded and visible sources, behind and in front of the near plane,
    /// depths that clamp the sample rectangle both ways, every source kind,
    /// rectangles inside and outside the view; fake projector calls (some
    /// unwind).
    #[test]
    fn lens_fx_project_source_matches() {
        covered(
            ee::s09::f_002e2b00__generated,
            lens_fx_project_source,
            300,
            &|c, seed| {
                c.pc = 0x002e_2b00;
                let mut r = machine(c, seed, 0x2e2b00, 3);
                let gp = c.g[GP][0] as u32;
                let lens = DATA;
                let src = DATA + 0x200;
                let view = DATA + 0x400;
                let cam = DATA + 0x1000;
                let vt = DATA + 0x3000;
                c.bus.write32(gp + LENS_CAMERA_GP, cam);
                c.bus.write32(cam + CAM_PROJECTOR_VT, vt);
                let occluded = if seed % 5 == 0 { FAKE } else { RETURN_ZERO_2 };
                slot_d(c, vt, VT_OCCLUDED, (r.next_u32() as i16) & !3, occluded);
                slot_d(c, vt, VT_PROJECT, (r.next_u32() as i16) & !3, FAKE + 0x10);
                // Depth scale, near limit, x-offset scale.
                put_words(
                    c,
                    gp.wrapping_sub(0x3a40),
                    &[1.0f32.to_bits(), 0.001f32.to_bits(), r.f32(2.0)],
                );
                c.g[A0][0] = sx(lens);
                c.g[A1][0] = sx(view);
                c.bus.write32(lens + LENS_SOURCE, src);
                for i in 0..3 {
                    c.bus.write32(src + SRC_POS + 4 * i, r.f32(500.0));
                }
                let kind = [0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x70][(seed / 5 % 7) as usize];
                c.bus.write32(src + SRC_KIND, (r.next_u32() & !0x70) | kind);
                // The view rectangle (x, y, w, h), then +0x18/+0x28/+0x38.
                put_words(
                    c,
                    view,
                    &[r.f32(50.0), r.f32(50.0), r.f32(640.0), r.f32(480.0)],
                );
                for off in [0x18u32, 0x28, 0x38] {
                    c.bus.write32(
                        view + off,
                        if seed % 7 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(5.0)
                        },
                    );
                }
                // What the fake projector "returns" at sp+0x10: screen x, y, depth.
                let frame = STACK_TOP - 0xc0;
                let depth = match seed % 6 {
                    0 => r.f32(0.001),
                    1 => 0.0011f32.to_bits(),
                    2 => 0.05f32.to_bits(),
                    3 => 0.002f32.to_bits(),
                    4 => r.edge_f32(),
                    _ => r.f32(0.03),
                };
                put_words(c, frame + 0x10, &[r.f32(700.0), r.f32(500.0), depth]);
                c.bus.write32(frame + 0x18, depth);
                put_words(c, frame + 0x48, &[r.f32(300.0)]);
            },
        );
    }

    // ------------------------------------------- cDynamicSprayFX_UpdateEmitter8

    // ------------------------------------------- LensFX_UpdateSourceVisibility

    /// `LensFX_UpdateSourceVisibility`: busy or not, occlusion on or off,
    /// 0..2 sources with queried / unqueried flags, element lists of -1..3
    /// elements; the occlusion query is a fake (a pointer, maybe unwinding)
    /// or a real `return 0` (the fallback paths).
    #[test]
    fn lens_fx_update_source_visibility_matches() {
        use crate::difftest::fakes::{machine, FAKE};
        use crate::difftest::{check, fill, DATA, GAME_GP};
        const RETURN_ZERO: u32 = 0x003a_5ab0;
        check(
            ee::s09::f_002e3130__generated,
            lens_fx_update_source_visibility,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2e31, 8);
                c.pc = 0x002e_3130;
                let (this, vt, targets) = (DATA, DATA + 0x10000, DATA + 0x20000);
                let target = |r: &mut crate::difftest::Rng| targets + (r.next_u32() & 0xff0);
                fill(c, &mut r, targets, 0x420);
                c.bus.write32(this + 0x6494, (seed % 7 == 0) as u32);
                c.bus.write32(GAME_GP + 0xa28, (seed % 5 != 1) as u32);
                let count = match seed % 4 {
                    3 => (r.next_u32() % 3) as i32 - 1,
                    k => k as i32,
                };
                c.bus.write32(this + 0x6490, count as u32);
                c.bus.write32(this + 0x649c, vt);
                c.bus.write16(vt + 0x20, (r.next_u32() & 0x3c) as u16);
                c.bus
                    .write32(vt + 0x24, if seed % 3 == 0 { RETURN_ZERO } else { FAKE });
                for i in 0..3u32 {
                    let src = this + 0x210 * i;
                    c.bus.write16(src + 0x609e, (r.next_u32() % 3 != 0) as u16);
                    c.bus.write32(src + 0x6694, r.f32(1.0));
                    c.bus.write32(src + 0x6274, r.f32(1.0));
                    let n = (r.next_u32() % 5) as i32 - 1;
                    c.bus.write32(this + 0x60 + 4 * i, n as u32);
                    for k in 0..4u32 {
                        let el = this + 0x88 + 0x3000 * i + 0x30 * k;
                        let t = target(&mut r);
                        c.bus.write32(el, t);
                        c.bus.write16(el + 0xe, (r.next_u32() % 3 != 0) as u16);
                        let t = target(&mut r);
                        c.bus.write32(el + 0x6000, t);
                    }
                }
                c.g[A0][0] = sx(this);
            },
        );
    }

    // ---------------------------------------------------------- SnowFall_Update

    /// A uniform float in `lo..hi`.
    pub(crate) fn oc238_uf(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    // ------------------------------------------- cDynamicSprayFX_UpdateEmitter9

    // -------------------------------------------------------- LensFX_DrawFlares

    /// `LensFX_PrepareView` for views 0 and 1: the camera interface's view
    /// rect / matrix / FOV slots and the projector's occlusion slot are
    /// fakes (the matrix call returns a random matrix; occlusion is always
    /// reported, so the real `LensFX_ProjectSource` takes its short path);
    /// the painter's sun texture is -1 (the real `LensFX_UpdateSunPosition`
    /// hides the sun); zero, negative and 1-4 flare sources; unwinds in the
    /// first four calls.
    #[test]
    fn lens_fx_prepare_view_matches() {
        use super::lens_prep::*;
        use crate::difftest::fakes::{covered, machine, FAKE, LOG_RESULTS};
        use crate::difftest::GAME_GP;
        use crate::game::visualfx::lensfx::tests::painter_sun;
        covered(
            ee::s09::f_002e3338__generated,
            lens_fx_prepare_view,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002e_3338, 4);
                c.pc = 0x002e_3338;
                let fx = DATA + 0x4_0000;
                let cam = DATA + 0x5_0000;
                let vt = DATA + 0x5_1000;
                let no_sun = DATA + 0x5_4000;
                let src = DATA + 0x5_5000;
                let matrix = DATA + 0x5_6000;
                let view = seed % 2;
                c.g[A0][0] = sx(fx);
                c.g[A1][0] = view as u64;
                // The camera and its interface.
                c.bus.write32(GAME_GP + CAMERA_GP, cam);
                c.bus.write32(cam + CAM_VT, vt);
                for (i, off) in [VT_VIEW_RECT, VT_VIEW_MATRIX, VT_FOV, 0x2d8]
                    .into_iter()
                    .enumerate()
                {
                    let delta = (r.next_u32() as i16 as i32 % 64) & !3;
                    c.bus.write16(vt + off, delta as u16);
                    c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
                }
                fill(c, &mut r, matrix, 16);
                c.bus.write32(LOG_RESULTS + 4, matrix);
                // Painter views 6 and 7: sun texture -1.
                for v in [6, 7] {
                    painter_sun(c, &mut r, v, DATA + 0x5_2000, DATA + 0x5_3000, &[0x108]);
                }
                c.bus.write32(no_sun, u32::MAX);
                c.bus.write32(LOG_RESULTS + 12, no_sun);
                // The lens FX: header, counts, flares pointing at one source.
                fill(c, &mut r, fx, 0x18);
                fill(c, &mut r, src, 0x10);
                let count = match seed % 4 {
                    0 => 0,
                    1 => (r.next_u32() % 5 + 1).wrapping_neg(),
                    _ => 1 + r.next_u32() % 4,
                };
                c.bus.write32(fx + COUNTS + 4 * view, count);
                for k in 0..4 {
                    let flare = fx + FLARES + view * FLARE_VIEW_SIZE as u32 + k * FLARE_SIZE;
                    fill(c, &mut r, flare, 0xc);
                    c.bus.write32(flare + 0x20, src);
                }
            },
        );
    }

    // ------------------------------------------------ cDynamicSprayFX_QueueBurst

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) const OC1062_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC1062_OBJ: u32 = DATA + 0x2000;

    /// `cSpeedBoostStreamerFX_dtor(self, flags)`: resets the vtables of the
    /// owner, copies the base vtable block when `flags == 0`, releases the
    /// streamer when `+0x3ac` is set, and frees `self` for flag bit 0.
    pub(crate) fn oc1062_dtor_setup(c: &mut Cpu, seed: u32) -> Events {
        let mut r = machine(c, seed, 0x2e64c0, 4);
        elf_image(c);
        c.bus.write32(OC1062_SELF, OC1062_OBJ);
        c.bus.write32(
            OC1062_SELF + 0x3ac,
            if (seed / 4) % 2 == 0 { 0 } else { 0x1234 },
        );
        c.g[A0][0] = OC1062_SELF as u64;
        c.g[A1][0] = [0u64, 0, 1, 2, 3, 0][(seed % 6) as usize];
        let mode = schedule(c, &mut r, seed, 0x002e_64c0);
        if mode != Events::Off {
            c.next_event = c.cycles;
        }
        mode
    }

    #[test]
    fn c_speed_boost_streamer_fx_dtor_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..120 {
            let mut c = fresh();
            oc1062_dtor_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ssx3_ee::s09::f_002e64c0__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 4, "only {} distinct paths", totals.len());
    }

    /// `TexMan_EmitImageUpload(man, index, window, gif)`: emits the GIF upload
    /// packets (one 0xb0-byte block per mip level) for the image, whose
    /// format, size logs and bits per pixel pick the block shapes.
    pub(crate) fn oc1062_upload_setup(c: &mut Cpu, seed: u32) -> Events {
        let mut r = machine(c, seed, 0x368170, 4);
        elf_image(c);
        let man = DATA + 0x100;
        let img = DATA + 0x800;
        let idx = seed % 3;
        c.bus.write32(man + idx * 4 + 8, img);
        let fmt = [0xau32, 9, 0xc, 0xc, 1, 0xa][((seed / 3) % 6) as usize];
        let wlog = r.next_u32() % 8;
        let hlog = if seed % 5 < 2 { wlog } else { r.next_u32() % 8 };
        let bits = ((wlog as u64) << 30)
            | ((hlog as u64) << 26)
            | (((r.next_u32() % 64) as u64) << 20)
            | (r.next_u32() as u64 & 0xf_ffff)
            | (((r.next_u32() & 0xf) as u64) << 34);
        let bpp = [4u32, 8, 16, 24, 32, 5, 12, 20, 28, 0, 3, 40][(r.next_u32() % 12) as usize];
        c.bus.write32(img + 0xc, fmt);
        c.bus.write64(img + 0x38, bits);
        c.bus.write32(img + 0x18, bpp);
        c.bus.write32(img + 0x1c, r.next_u32());
        c.bus.write32(img + 0x28, r.next_u32());
        let mips = if seed % 7 == 6 {
            u32::MAX
        } else {
            r.next_u32() % 4
        };
        c.bus.write32(img + 0x24, mips);
        // The window cursor cell and the GIF cursor cell.
        c.bus.write32(DATA + 0x1000, DATA + 0x6000);
        c.bus.write32(DATA + 0x1008, DATA + 0x4000);
        c.g[A0][0] = man as u64;
        c.g[A1][0] = idx as u64;
        c.g[A2][0] = (DATA + 0x1000) as u64;
        c.g[A3][0] = (DATA + 0x1008) as u64;
        let mode = schedule(c, &mut r, seed, 0x0036_8170);
        if mode != Events::Off {
            c.next_event = c.cycles;
        }
        mode
    }

    #[test]
    fn tex_man_emit_image_upload_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = fresh();
            oc1062_upload_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ssx3_ee::s12::f_00368170__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 8, "only {} distinct paths", totals.len());
    }

    // LensFX_InitFlareSet: callees the flare constructor stub and SetDefaultFlares.
}

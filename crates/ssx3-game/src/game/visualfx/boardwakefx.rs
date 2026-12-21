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
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_fe88,
        dynamic_spray_update_emitter3,
        "cDynamicSprayFX_UpdateEmitter3",
    ),
    (
        0x002e_0ee8,
        dynamic_spray_fx_update_emitter0,
        "cDynamicSprayFX_UpdateEmitter0",
    ),
    (
        0x002e_1f70,
        dynamic_spray_fx_update_emitter8,
        "cDynamicSprayFX_UpdateEmitter8",
    ),
    (0x002e_2b00, lens_fx_project_source, "LensFX_ProjectSource"),
    (
        0x002e_3130,
        lens_fx_update_source_visibility,
        "LensFX_UpdateSourceVisibility",
    ),
    (0x002e_3338, lens_fx_prepare_view, "LensFX_PrepareView"),
    (
        0x002e_02b8,
        dynamic_spray_fx_update_emitter1,
        "cDynamicSprayFX_UpdateEmitter1",
    ),
];

// ---------------------------------------------------------------------------
// cSpeedBoostStreamerFX_Render.

/// `cSpeedBoostStreamerFX` fields.
pub(crate) mod boost {}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const ADD_RANDOM_VELOCITY: Callee = Callee {
        addr: 0x002d_e398,
        f: ee::s09::cDynamicSprayFX_AddRandomVelocity,
    };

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

pub(crate) mod spray {

    /// The dynamic emitter the spray feeds (`self->em`).
    pub const EMITTER: u32 = 0xb0;

    /// The emitter object pointer used for the position (`self->p28`).
    pub const EMITTER_PTR: u32 = 0x28;

    /// Curve table, +0xd8/+0xdc/+0xe0 are velocity scales.
    pub const CURVES: u32 = 0x2c;

    /// Spray direction.
    pub const DIR: u32 = 0x30;

    /// Colour (RGBA).
    pub const COL: u32 = 0x90;

    /// Position.
    pub const POS: u32 = 0xa0;

    /// Normalised speed (0..~2): gates and scales the spray.
    pub const SPEED: u32 = 0xbc;

    /// Configuration object, +0x58 enables the spray.
    pub const CFG: u32 = 0xd0;

    /// `cDynamicSprayFX+0x28`: the emitter (its particle block starts at
    /// `+0x630`), `+0xb0`: the spawn-interval timer.
    pub const EMITTER_2: u32 = 0x28;

    pub const INTERVAL: u32 = 0xb0;

    /// The random-number state (`gp+0xa0c`).
    pub const RANDOM_GP: i32 = 0xa0c;
}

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

pub(crate) mod spray_callee {
    use super::Callee;
    use ssx3_ee as ee;

    pub const ADD_RANDOM_VELOCITY: Callee = Callee {
        addr: 0x002d_e398,
        f: ee::s09::cDynamicSprayFX_AddRandomVelocity,
    };

    pub const SPAWN_AT: Callee = Callee {
        addr: 0x0037_17c0,
        f: ee::s12::DynamicEmitter_SpawnAt,
    };
}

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

/// `lui at, hi; mtc1 at, f`: a float constant through `at`.
#[inline(always)]
pub(crate) fn fconst(c: &mut Cpu, f: usize, bits: u32) -> FpuF32 {
    c.g[AT][0] = sx(bits);
    c.f[f] = bits;
    FpuF32(bits)
}

// ---------------------------------------------------------------------------
// Spray FX random velocity.

/// `void cDynamicSprayFX_UpdateEmitter0(SprayFX* fx)` (0x2e0ee8): when the
/// spray is enabled, fast enough and the rider is not in some special mode,
/// spawn a particle 15 units along the spray direction, with the rider's
/// trail point and up-vector velocity; otherwise just advance the emitter at
/// the spray position.
pub fn dynamic_spray_fx_update_emitter0(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0xb0);
        frame.save(c, S0, 0xa0);
        frame.save(c, S1, 0x90);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x80);
        let self_at = r32(c, S0);
        let sp0 = sp(c);
        c.g[V0][0] = c.lw(self_at);
        c.g[A0][0] = c.lw(p(self_at, spray::EMITTER));
        c.g[V1][0] = c.lw(p(r32(c, V0), 0x88c));
        c.g[S1][0] = c.lw(p(self_at, spray::EMITTER_PTR));
        let no_emitter = c.g[A0][0] == 0;
        c.g[A1][0] = c.lw(p(r32(c, V1), 0xa0));
        'out: {
            'on: {
                if no_emitter {
                    break 'on;
                }
                c.cycles += 5;
                c.lwc1(1, gp(c, -0x3afc)); // speed limit
                c.lwc1(0, p(self_at, spray::SPEED));
                c.c_lt_s(1, 0); // limit < speed ?
                let slow = !c.fcc();
                if slow {
                    break 'on;
                }
                c.cycles += 4;
                c.g[V0][0] = c.lw(p(self_at, spray::CFG));
                c.g[V1][0] = c.lw(p(r32(c, V0), 0x58));
                if c.g[V1][0] == 0 {
                    break 'on;
                }
                c.cycles += 2;
                let special = c.g[A1][0] != 0;
                c.g[A1][0] = sx(sp0);
                if special {
                    break 'on;
                }
                // pos = fx->pos + fx->dir * 15; then randomise the velocity.
                c.cycles += 82;
                fconst(c, 0, 0x4170_0000); // 15
                c.mfc1(2, 0);
                c.lqc2(4, p(self_at, spray::DIR));
                c.qmtc2(2, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, p(sp0, 0x20));
                c.g[A0][0] = c.g[S0][0];
                c.lq(2, p(sp0, 0x20));
                c.sq(2, p(sp0, 0x10));
                c.lqc2(3, p(self_at, spray::POS));
                c.lqc2(4, p(sp0, 0x10));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, p(sp0, 0x20));
                c.lq(2, p(sp0, 0x20));
                c.sq(2, sp0);
                callee::ADD_RANDOM_VELOCITY.call(c, 0x002e_0f84)?;
                // vt[2] of fx->obj + 0x6c0: the trail point the spray follows.
                c.g[A0][0] = c.lw(self_at);
                c.g[V1][0] = c.lw(p(r32(c, A0), 0x6c0));
                c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6c0));
                c.g[A1][0] = c.lh(p(r32(c, V1), 0x10));
                c.g[V0][0] = c.lw(p(r32(c, V1), 0x14));
                let target = r32(c, V0);
                c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, A1)));
                call_ptr(c, target, 0x002e_0fa0)?;
                // vel = *trail * curve(d8) + up * curve(dc)
                //     + (up * curve(e0)) * speed.
                c.g[V1][0] = c.lw(p(self_at, spray::CURVES));
                c.g[A0][0] = c.g[S1][0];
                c.lwc1(12, gp(c, -0x3af8)); // 1/60
                c.g[A3][0] = sx(r32(c, S0).wrapping_add(spray::COL));
                c.lwc1(0, p(r32(c, V1), 0xd8));
                c.g[A1][0] = sx(sp0);
                c.mfc1(3, 0);
                c.lqc2(4, r32(c, V0));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, p(sp0, 0x40));
                c.g[A2][0] = sx(p(sp0, 0x10));
                c.lq(2, p(sp0, 0x40));
                c.g[T0][0] = 1;
                c.g[T1][0] = c.lw(p(self_at, spray::CURVES));
                c.sq(2, p(sp0, 0x30));
                c.lwc1(0, p(r32(c, T1), 0xdc));
                c.g[V1][0] = c.lw(self_at);
                c.mfc1(10, 0);
                c.lqc2(4, p(r32(c, V1), 0x370));
                c.qmtc2(10, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, p(sp0, 0x50));
                c.lq(2, p(sp0, 0x50));
                c.sq(2, p(sp0, 0x40));
                c.lqc2(3, p(sp0, 0x30));
                c.lqc2(4, p(sp0, 0x40));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, p(sp0, 0x50));
                c.lq(2, p(sp0, 0x50));
                c.g[T1][0] = c.lw(p(self_at, spray::CURVES));
                c.sq(2, p(sp0, 0x20));
                c.lwc1(0, p(r32(c, T1), 0xe0));
                c.g[V1][0] = c.lw(self_at);
                c.mfc1(10, 0);
                c.lqc2(4, p(r32(c, V1), 0x370));
                c.qmtc2(10, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, p(sp0, 0x70));
                c.lq(2, p(sp0, 0x70));
                c.lwc1(0, p(self_at, spray::SPEED));
                c.sq(2, p(sp0, 0x60));
                c.mfc1(3, 0);
                c.lqc2(4, p(sp0, 0x60));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, p(sp0, 0x70));
                c.lq(2, p(sp0, 0x70));
                c.sq(2, p(sp0, 0x50));
                c.lqc2(3, p(sp0, 0x20));
                c.lqc2(4, p(sp0, 0x50));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, p(sp0, 0x70));
                c.lq(2, p(sp0, 0x70));
                c.sq(2, p(sp0, 0x10));
                call_ptr(c, 0x0037_17c0, 0x002e_1080)?;
                frame.restore(c, S0, 0xa0);
                break 'out;
            }
            // Spray off: keep the emitter alive at the spray position.
            c.cycles += 8;
            c.lwc1(12, gp(c, -0x3af4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = sx(p(self_at, spray::POS));
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, 0x0037_17c0, 0x002e_10a4)?;
            frame.restore(c, S0, 0xa0);
            break 'out;
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x90);
        frame.restore_ra(c, 0x80);
        frame.close(c);
        Ok(())
    });
}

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

/// `lw_2` (sign-extended).
#[inline(always)]
pub(crate) fn lw_2(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

/// `lh_2` (sign-extended).
#[inline(always)]
pub(crate) fn lh_2(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lh(c)
}

/// The low 32 bits of a GPR.
#[inline(always)]
pub(crate) fn r32_2(c: &Cpu, r: usize) -> u32 {
    c.g[r][0] as u32
}

/// `sw (gp + off), v`.
#[inline(always)]
pub(crate) fn sw_gp(c: &mut Cpu, off: i32, v: u64) {
    let a = gp(c, off);
    Addr(a).sw(c, v);
}

/// `sp + off`.
#[inline(always)]
pub(crate) fn at_3(c: &Cpu, off: u32) -> u32 {
    p(sp(c), off)
}

/// A `gp`-relative `.lit4` float moved into `fN` (`lwc1`).
#[inline(always)]
pub(crate) fn ldf_4(c: &mut Cpu, n: usize, off: i32) {
    let a = gp(c, off);
    c.lwc1(n, a);
}

/// The emitter epilogue: `s0` is already back; `s1`, `s2`, `ra`, `f20` and the
/// frame follow.
pub(crate) fn emitter_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 6;
    frame.restore(c, S1, 0xe0);
    frame.restore(c, S2, 0xd0);
    frame.restore_ra(c, 0xc0);
    frame.restore_fpr(c, 20, 0x100);
    frame.close(c);
}

/// `void cDynamicSprayFX_UpdateEmitter3(cDynamicSprayFX* fx)` (0x002dfe88):
/// advance the spawn timer; when it expires, scatter the spawn velocity,
/// shorten the interval (clamped), build the spawn volume and hand it to the
/// emitter's spawn call. Without a live emitter (or while the interval has not
/// expired) the emitter is told to spawn with the default volume instead.
pub fn dynamic_spray_update_emitter3(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x110);
        frame.save(c, S0, 0xf0);
        frame.save(c, S2, 0xd0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0xe0);
        frame.save_ra(c, 0xc0);
        frame.save_fpr(c, 20, 0x100);
        c.g[V0][0] = lw_2(c, p(r32_2(c, S0), spray::EMITTER_2));
        c.g[V1][0] = lw_2(c, p(r32_2(c, S0), spray::INTERVAL));
        let idle = c.g[V1][0] == 0;
        c.g[S2][0] = sx(p(r32_2(c, V0), 0x630));
        if !idle {
            // Random state advance and the shortened spawn interval.
            c.cycles += 23;
            c.g[V1][0] = lw_2(c, gp(c, spray::RANDOM_GP));
            c.g[V0][0] = 0x0001_0000;
            c.g[V0][0] = sx(r32_2(c, V0) | 0x8fcd);
            c.g[A0][0] = 0x00e9_0000;
            c.mult(0, 3, 3, 2);
            c.g[A0][0] = sx(r32_2(c, A0) | 0x507c);
            c.g[V0][0] = 0x007f_0000;
            c.g[A1][0] = lw_2(c, p(r32_2(c, S0), 0xd0));
            c.g[V0][0] = sx(r32_2(c, V0) | 0xffff);
            c.g[A2][0] = 0x3f80_0000;
            c.lwc1(1, p(r32_2(c, A1), 0x6c));
            {
                let (a, b) = (r32_2(c, V1), r32_2(c, A0));
                c.g[V1][0] = sx(a.wrapping_add(b));
            }
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 20);
            {
                let (a, b) = (c.g[V1][0], c.g[V0][0]);
                c.g[V1][0] = a & b;
            }
            {
                let (a, b) = (c.g[V1][0], c.g[A2][0]);
                c.g[V1][0] = a | b;
            }
            let seed = c.g[V1][0];
            sw_gp(c, spray::RANDOM_GP, seed);
            c.lwc1(0, gp(c, spray::RANDOM_GP));
            c.sub_s(0, 0, 20);
            c.c_lt_s(0, 1);
            let wait = !c.fcc();
            c.g[A0][0] = c.g[S0][0];
            if !wait {
                // Scatter the new particle's velocity and build its volume.
                c.cycles += 36;
                c.g[AT][0] = 0x4170_0000;
                c.mtc1(1, 0);
                c.mfc1(2, 0);
                c.lqc2(4, p(r32_2(c, S0), 0x30));
                c.qmtc2(2, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0x20));
                c.g[A1][0] = c.g[SP][0];
                c.lq(2, at_3(c, 0x20));
                c.sq(2, at_3(c, 0x10));
                c.lqc2(3, p(r32_2(c, S0), 0xa0));
                c.lqc2(4, at_3(c, 0x10));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, at_3(c, 0x20));
                c.lq(2, at_3(c, 0x20));
                c.sq(2, at_3(c, 0));
                spray_callee::ADD_RANDOM_VELOCITY.call(c, 0x002d_ff54)?;
                // How far the particle is from the emitter centre.
                c.g[V1][0] = lw_2(c, r32_2(c, S0));
                c.mov_s(6, 20);
                c.lqc2(3, p(r32_2(c, V1), 0x3b0));
                c.lqc2(5, p(r32_2(c, S0), 0xc0));
                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                c.qmfc2(2, 4);
                c.mtc1(2, 0);
                c.g[AT][0] = 0x3fc0_0000;
                c.mtc1(1, 1);
                c.abs_s(0, 0);
                c.mul_s(0, 0, 1);
                c.c_lt_s(0, 20);
                if c.fcc() {
                    c.mov_s(6, 0);
                }

                // Spawn interval: blend towards the minimum while close.
                c.cycles += 19;
                ldf_4(c, 2, -0x3b7c);
                c.mov_s(5, 20);
                c.lwc1(1, p(r32_2(c, V1), 0x214));
                c.abs_s(1, 1);
                ldf_4(c, 3, -0x3b78);
                c.sub_s(1, 1, 2);
                c.lwc1(0, p(r32_2(c, S0), 0xb4));
                c.g[AT][0] = 0x4040_0000;
                c.mtc1(1, 2);
                c.abs_s(0, 0);
                c.sub_s(0, 0, 3);
                ldf_4(c, 4, -0x3b74);
                c.mul_s(1, 1, 2);
                c.mtc1(0, 3);
                c.mul_s(0, 0, 4);
                c.c_le_s(3, 1);
                c.mov_s(4, 3);
                let t = !c.fcc();
                c.add_s(2, 0, 6);
                if !t {
                    c.cycles += 1;
                    c.min_s(4, 1, 5);
                }
                c.cycles += 5;
                ldf_4(c, 0, -0x3b70);
                c.c_le_s(3, 2);
                c.mov_s(1, 3);
                let t = !c.fcc();
                c.mul_s(0, 4, 0);
                if !t {
                    c.cycles += 1;
                    c.min_s(1, 2, 5);
                }
                c.cycles += 4;
                c.c_lt_s(0, 1);
                if !c.fcc() {
                    c.mov_s(3, 0);
                } else {
                    c.cycles += 4;
                    c.c_le_s(3, 2);
                    let t = !c.fcc();
                    c.mov_s(0, 3);
                    if !t {
                        c.cycles += 1;
                        c.min_s(0, 2, 20);
                    }
                    c.cycles += 1;
                    c.mov_s(3, 0);
                }
                c.cycles += 15;
                ldf_4(c, 1, -0x3b6c);
                c.lwc1(0, p(r32_2(c, S0), 0xb8));
                c.g[AT][0] = 0x41a0_0000;
                c.mtc1(1, 2);
                c.mul_s(0, 0, 1);
                ldf_4(c, 20, -0x3b68);
                c.mtc1(0, 4);
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(1, 1);
                c.sub_s(0, 0, 2);
                c.mul_s(0, 0, 20);
                c.c_le_s(4, 0);
                let t = !c.fcc();
                c.mov_s(2, 4);
                if !t {
                    c.cycles += 1;
                    c.min_s(2, 0, 1);
                }
                // The emitter's colour ramp random state.
                c.cycles += 20;
                c.g[V1][0] = lw_2(c, gp(c, spray::RANDOM_GP));
                c.g[V0][0] = 0x0001_0000;
                c.g[V0][0] = sx(r32_2(c, V0) | 0x8fcd);
                c.g[A0][0] = 0x00e9_0000;
                c.mult(0, 3, 3, 2);
                c.g[A0][0] = sx(r32_2(c, A0) | 0x507c);
                c.g[V0][0] = 0x007f_0000;
                c.g[A1][0] = 0x3f80_0000;
                c.g[V0][0] = sx(r32_2(c, V0) | 0xffff);
                c.mul_s(3, 3, 2);
                {
                    let (a, b) = (r32_2(c, V1), r32_2(c, A0));
                    c.g[V1][0] = sx(a.wrapping_add(b));
                }
                {
                    let (a, b) = (c.g[V1][0], c.g[V0][0]);
                    c.g[V1][0] = a & b;
                }
                {
                    let (a, b) = (c.g[V1][0], c.g[A1][0]);
                    c.g[V1][0] = a | b;
                }
                let seed = c.g[V1][0];
                sw_gp(c, spray::RANDOM_GP, seed);
                c.lwc1(0, gp(c, spray::RANDOM_GP));
                c.sub_s(0, 0, 1);
                c.c_lt_s(0, 3);
                let t = c.fcc();
                c.g[S1][0] = 1;
                if !t {
                    c.cycles += 1;
                    c.g[S1][0] = 0;
                }

                // Spawn volume: the emitter's axis and the size fields.
                c.cycles += 13;
                c.g[V0][0] = lw_2(c, r32_2(c, S0));
                c.lqc2(4, p(r32_2(c, S0), 0x50));
                c.lqc2(5, p(r32_2(c, V0), 0x370));
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                c.sqc2(6, at_3(c, 0x20));
                c.lwc1(0, p(r32_2(c, S0), 0xb4));
                c.lq(2, at_3(c, 0x20));
                c.c_lt_s(0, 4);
                let t = !c.fcc();
                c.sq(2, at_3(c, 0x10));
                if !t {
                    c.cycles += 10;
                    c.g[AT][0] = 0xffff_ffff_bf80_0000;
                    c.mtc1(1, 0);
                    c.mfc1(3, 0);
                    c.lqc2(4, at_3(c, 0x10));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, at_3(c, 0x30));
                    c.lq(2, at_3(c, 0x30));
                    c.sq(2, at_3(c, 0x10));
                    c.sq(2, at_3(c, 0x20));
                }

                // Hand the volume to the emitter.
                c.cycles += 88;
                c.g[A0][0] = lw_2(c, r32_2(c, S0));
                c.g[V1][0] = lw_2(c, p(r32_2(c, A0), 0x6c0));
                c.g[A0][0] = sx(p(r32_2(c, A0), 0x6c0));
                c.g[A1][0] = lh_2(c, p(r32_2(c, V1), 0x10));
                c.g[V0][0] = lw_2(c, p(r32_2(c, V1), 0x14));
                let target = r32_2(c, V0);
                c.g[A0][0] = sx(p(r32_2(c, A0), r32_2(c, A1)));
                call_ptr(c, target, 0x002e_013c)?;
                c.g[V1][0] = lw_2(c, p(r32_2(c, S0), 0x2c));
                c.g[A0][0] = c.g[S2][0];
                c.g[A3][0] = sx(p(r32_2(c, S0), 0x90));
                c.g[T0][0] = c.g[S1][0];
                c.lwc1(0, p(r32_2(c, V1), 0x390));
                c.mov_s(12, 20);
                c.mfc1(3, 0);
                c.lqc2(4, r32_2(c, V0));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0x60));
                c.g[A1][0] = c.g[SP][0];
                c.lq(2, at_3(c, 0x60));
                c.g[A2][0] = sx(p(r32_2(c, SP), 0x20));
                c.g[T1][0] = lw_2(c, p(r32_2(c, S0), 0x2c));
                c.sq(2, at_3(c, 0x50));
                c.lwc1(0, p(r32_2(c, T1), 0x394));
                c.g[V1][0] = lw_2(c, r32_2(c, S0));
                c.mfc1(10, 0);
                c.lqc2(4, p(r32_2(c, V1), 0x370));
                c.qmtc2(10, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0x70));
                c.lq(2, at_3(c, 0x70));
                c.sq(2, at_3(c, 0x60));
                c.lqc2(3, at_3(c, 0x50));
                c.lqc2(4, at_3(c, 0x60));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, at_3(c, 0x70));
                c.lq(2, at_3(c, 0x70));
                c.g[T1][0] = lw_2(c, p(r32_2(c, S0), 0x2c));
                c.sq(2, at_3(c, 0x40));
                c.lwc1(0, p(r32_2(c, T1), 0x398));
                c.g[V1][0] = lw_2(c, r32_2(c, S0));
                c.mfc1(10, 0);
                c.lqc2(4, p(r32_2(c, V1), 0x370));
                c.qmtc2(10, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0x90));
                c.lq(2, at_3(c, 0x90));
                c.lwc1(0, p(r32_2(c, S0), 0xbc));
                c.sq(2, at_3(c, 0x80));
                c.mfc1(3, 0);
                c.lqc2(4, at_3(c, 0x80));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0x90));
                c.lq(2, at_3(c, 0x90));
                c.sq(2, at_3(c, 0x70));
                c.lqc2(3, at_3(c, 0x40));
                c.lqc2(4, at_3(c, 0x70));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, at_3(c, 0x90));
                c.lq(2, at_3(c, 0x90));
                c.g[V1][0] = lw_2(c, p(r32_2(c, S0), 0x2c));
                c.sq(2, at_3(c, 0x30));
                c.lwc1(0, p(r32_2(c, V1), 0x39c));
                c.mfc1(9, 0);
                c.lqc2(4, at_3(c, 0x10));
                c.qmtc2(9, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0xb0));
                c.lq(2, at_3(c, 0xb0));
                c.lwc1(0, p(r32_2(c, S0), 0xbc));
                c.sq(2, at_3(c, 0xa0));
                c.mfc1(3, 0);
                c.lqc2(4, at_3(c, 0xa0));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at_3(c, 0xb0));
                c.lq(2, at_3(c, 0xb0));
                c.sq(2, at_3(c, 0x90));
                c.lqc2(3, at_3(c, 0x30));
                c.lqc2(4, at_3(c, 0x90));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, at_3(c, 0xb0));
                c.lq(2, at_3(c, 0xb0));
                c.sq(2, at_3(c, 0x20));
                spray_callee::SPAWN_AT.call(c, 0x002e_0278)?;
                frame.restore(c, S0, 0xf0);
                emitter_epilogue(c, frame);
                return Ok(());
            }
        }

        // No new interval: spawn with the default volume.
        c.cycles += 8;
        ldf_4(c, 12, -0x3b64);
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = sx(p(r32_2(c, S0), 0xa0));
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        spray_callee::SPAWN_AT.call(c, 0x002e_029c)?;
        frame.restore(c, S0, 0xf0);
        emitter_epilogue(c, frame);
        Ok(())
    })
}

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

pub(crate) mod spray8 {

    /// The rider (its `+0x6c0` sub-object's virtual slot `+0x10` returns
    /// the velocity vector).
    #[cfg(test)]
    pub const OBJ: u32 = 0x00;

    /// Spray level (fades in and out).
    pub const LEVEL: u32 = 0x10;

    /// Base of the dynamic emitter array (0x210 bytes per slot).
    pub const P28: u32 = 0x28;

    /// Curve table (`+0x818/0x81c/0x820`: velocity, direction and
    /// speed-scaled direction weights).
    pub const P2C: u32 = 0x2c;

    /// Throw direction.
    pub const DIR: u32 = 0x30;

    /// Spawn colour (its w becomes the alpha).
    pub const COL: u32 = 0x90;

    /// Spray position.
    pub const POS: u32 = 0xa0;

    /// Non-zero while the effect is driven.
    pub const ACTIVE: u32 = 0xb0;

    /// Speed (scales the direction term; below a limit the spray stops).
    pub const SPEED: u32 = 0xbc;

    /// Configuration (`+0x5c`: the level's target).
    pub const CFG: u32 = 0xd0;

    /// The emitter slot this update drives (8 * 0x210).
    pub const SLOT: u32 = 0x1080;
}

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

/// `cDynamicSprayFX_AddRandomVelocity(fx, vec)`.
pub(crate) const SPRAY_ADD_RANDOM_VELOCITY: Callee = Callee {
    addr: 0x002d_e398,
    f: ee::s09::cDynamicSprayFX_AddRandomVelocity,
};

/// `DynamicEmitter_SpawnAt(em, pos, vel, col, spawn, dt)`.
pub(crate) const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;

/// The rider sub-object's velocity getter (virtual slot `+0x10` of
/// `rider+0x6c0`), registers as at 0x2e2004 / 0x2e20a4 / 0x2e20d4.
pub(crate) fn spray8_velocity(c: &mut Cpu, fx: u32, ret: u32) -> crate::call::Flow {
    c.g[A0][0] = c.lw(fx);
    c.g[V1][0] = c.lw(r32(c, A0).wrapping_add(0x6c0));
    c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6c0));
    c.g[A1][0] = c.lh(r32(c, V1).wrapping_add(0x10));
    c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x14));
    let target = r32(c, V0);
    c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, A1)));
    call_ptr(c, target, ret)
}

/// `void cDynamicSprayFX_UpdateEmitter8(cDynamicSprayFX* fx)` (0x2e1f70):
/// a spray whose level fades in toward the configured target (`+0.01` per
/// tick) while the effect is driven and the target is at least 0.01, and
/// otherwise fades out (`-1/60` per tick, not below 0). The level drops to
/// 0 at once when, undriven, the rider falls faster than 3333 (velocity z),
/// or when the speed is below a limit. While fading out with a level left,
/// one particle spawns in slot 8 at the position (plus a random jitter),
/// alpha `min(1.25 level, 1)` (scaled down while falling), thrown along
/// the rider's velocity and the direction (weighted by the curve table and
/// the speed). Otherwise slot 8 is only kept alive at the position.
pub fn dynamic_spray_fx_update_emitter8(c: &mut Cpu) {
    use spray8::*;
    use ssx3_ee_rt::vu0::{Src, X};
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0xf0);
        frame.save(c, S0, 0xc0);
        frame.save(c, S1, 0xb0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0xa0);
        c.g[S1][0] = 0;
        frame.save_ra(c, 0x90);
        frame.save_fpr(c, 22, 0xe0);
        frame.save_fpr(c, 21, 0xd8);
        frame.save_fpr(c, 20, 0xd0);
        let fx = r32(c, S0);
        let gp = r32(c, GP);
        c.g[V0][0] = c.lw(fx + P28);
        c.g[V1][0] = c.lw(fx + ACTIVE);
        c.g[S2][0] = sx(r32(c, V0).wrapping_add(SLOT));
        let mut fade_in = false;
        if c.g[V1][0] != 0 {
            c.cycles += 7;
            c.g[V0][0] = c.lw(fx + CFG);
            c.lwc1(0, gp.wrapping_sub(0x3a6c)); // 0.01
            c.lwc1(2, r32(c, V0).wrapping_add(0x5c));
            c.c_lt_s(2, 0);
            fade_in = !c.fcc();
        }
        if fade_in {
            // level = min(level + 0.01, target); s1 = 1 (no spawn).
            c.lwc1(0, fx + LEVEL);
            c.cycles += 4;
            c.g[S1][0] = 1;
            c.lwc1(1, gp.wrapping_sub(0x3a64)); // 0.01
            c.add_s(0, 0, 1);
            c.min_s(0, 0, 2);
        } else {
            // level = max(level - 1/60, 0).
            c.cycles += 6;
            c.lwc1(0, fx + LEVEL);
            c.lwc1(2, gp.wrapping_sub(0x3a68)); // 1/60
            c.mtc1(0, 1);
            c.sub_s(0, 0, 2);
            c.max_s(0, 0, 1);
        }

        // Cut the level when falling fast (undriven) or too slow.
        c.cycles += 4;
        c.swc1(0, fx + LEVEL);
        c.g[V0][0] = c.lw(fx + ACTIVE);
        let mut cut = false;
        if c.g[V0][0] == 0 {
            c.cycles += 13;
            spray8_velocity(c, fx, 0x002e_2018)?;
            c.lwc1(1, r32(c, V0).wrapping_add(0x8));
            c.lwc1(0, gp.wrapping_sub(0x3a60)); // -3333.33
            c.c_lt_s(1, 0);
            if c.fcc() {
                c.sw(fx + LEVEL, 0);
                cut = true;
            }
        }
        if !cut {
            c.cycles += 6;
            c.lwc1(1, gp.wrapping_sub(0x3a5c)); // speed limit
            c.lwc1(0, fx + SPEED);
            c.c_lt_s(0, 1);
            if c.fcc() {
                c.cycles += 1;
                c.sw(fx + LEVEL, 0);
                cut = true;
            }
        }
        if cut {
            c.cycles += 1;
        }
        c.lq(2, fx + POS);

        // pos -> sp+0.
        c.cycles += 2;
        c.sq(2, sp(c));
        let mut spawn = false;
        if c.g[S1][0] == 0 {
            c.cycles += 5;
            c.lwc1(1, fx + LEVEL);
            c.mtc1(0, 21);
            c.c_lt_s(21, 1);
            spawn = c.fcc();
        }
        if spawn {
            // alpha = clamp(1.25 level, 0, 1).
            c.cycles += 9;
            c.g[AT][0] = 0x3fa0_0000;
            c.mtc1(AT, 0);
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 22);
            c.mul_s(0, 1, 0);
            c.c_le_s(21, 0);
            let pos = c.fcc();
            c.mov_s(2, 21);
            if pos {
                c.cycles += 1;
                c.min_s(2, 0, 22);
            }
            c.cycles += 13;
            c.mov_s(20, 2);
            spray8_velocity(c, fx, 0x002e_20b4)?;
            c.lwc1(0, r32(c, V0).wrapping_add(0x8));
            c.c_lt_s(0, 21);
            if c.fcc() {
                // Falling: alpha *= clamp((z + 3333.33) / 3333.33, 0, 1).
                c.cycles += 15;
                spray8_velocity(c, fx, 0x002e_20e4)?;
                c.lwc1(1, gp.wrapping_sub(0x3a58)); // 3333.33
                c.lwc1(0, r32(c, V0).wrapping_add(0x8));
                c.add_s(0, 0, 1);
                c.div_s(0, 0, 1);
                c.c_le_s(21, 0);
                let pos = c.fcc();
                c.mov_s(2, 21);
                if pos {
                    c.cycles += 1;
                    c.min_s(2, 0, 22);
                }
                c.cycles += 2;
                c.mul_s(20, 20, 2);
            }
            c.lq(2, fx + COL);

            // col (alpha in w) -> sp+0x10; velocity terms.
            c.cycles += 68;
            c.g[A0][0] = c.lw(fx);
            let sp0 = sp(c);
            c.sq(2, sp0 + 0x10);
            c.swc1(20, sp0 + 0x1c);
            c.g[A1][0] = sx(r32(c, A0).wrapping_add(0x6c0));
            c.g[V1][0] = c.lw(r32(c, A0).wrapping_add(0x6c0));
            c.g[A0][0] = c.lh(r32(c, V1).wrapping_add(0x10));
            c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x14));
            let target = r32(c, V0);
            c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
            call_ptr(c, target, 0x002e_2134)?;
            let sp0 = sp(c);
            // velocity * curve[0x818] -> sp+0x40.
            c.g[V1][0] = c.lw(fx + P2C);
            c.g[A0][0] = sx(fx);
            c.g[A1][0] = sx(sp0);
            c.lwc1(0, r32(c, V1).wrapping_add(0x818));
            c.mfc1(A2, 0);
            c.lqc2(4, r32(c, V0));
            c.qmtc2(A2, 3);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, sp0 + 0x50);
            c.lq(2, sp0 + 0x50);
            c.g[V1][0] = c.lw(fx + P2C);
            c.sq(2, sp0 + 0x40);
            // dir * curve[0x81c] -> sp+0x50; sum -> sp+0x30.
            c.lwc1(0, r32(c, V1).wrapping_add(0x81c));
            c.mfc1(A2, 0);
            c.lqc2(4, fx + DIR);
            c.qmtc2(A2, 3);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, sp0 + 0x60);
            c.lq(2, sp0 + 0x60);
            c.sq(2, sp0 + 0x50);
            c.lqc2(3, sp0 + 0x40);
            c.lqc2(4, sp0 + 0x50);
            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
            c.sqc2(5, sp0 + 0x60);
            c.lq(2, sp0 + 0x60);
            c.g[V1][0] = c.lw(fx + P2C);
            c.sq(2, sp0 + 0x30);
            // dir * curve[0x820] * speed -> sp+0x60; total -> sp+0x20.
            c.lwc1(0, r32(c, V1).wrapping_add(0x820));
            c.mfc1(A2, 0);
            c.lqc2(4, fx + DIR);
            c.qmtc2(A2, 3);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, sp0 + 0x80);
            c.lq(2, sp0 + 0x80);
            c.lwc1(0, fx + SPEED);
            c.sq(2, sp0 + 0x70);
            c.mfc1(V1, 0);
            c.lqc2(4, sp0 + 0x70);
            c.qmtc2(V1, 3);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, sp0 + 0x80);
            c.lq(2, sp0 + 0x80);
            c.sq(2, sp0 + 0x60);
            c.lqc2(3, sp0 + 0x30);
            c.lqc2(4, sp0 + 0x60);
            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
            c.sqc2(5, sp0 + 0x80);
            c.lq(2, sp0 + 0x80);
            c.sq(2, sp0 + 0x20);
            SPRAY_ADD_RANDOM_VELOCITY.call(c, 0x002e_21fc)?;
            // Spawn one particle.
            let sp0 = sp(c);
            c.lwc1(12, r32(c, GP).wrapping_sub(0x3a54)); // 1/60
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = sx(sp0);
            c.g[A2][0] = sx(sp0 + 0x20);
            c.g[A3][0] = sx(sp0 + 0x10);
            c.g[T0][0] = 1;
            call_ptr(c, DYNAMIC_EMITTER_SPAWN_AT, 0x002e_2218)?;
        } else {
            // Keep slot 8 alive at the position, no spawn.
            c.cycles += 8;
            c.lwc1(12, r32(c, GP).wrapping_sub(0x3a50)); // 1/60
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = sx(fx + POS);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, DYNAMIC_EMITTER_SPAWN_AT, 0x002e_223c)?;
        }
        frame.restore(c, S0, 0xc0);
        c.cycles += 8;
        frame.restore(c, S1, 0xb0);
        frame.restore(c, S2, 0xa0);
        frame.restore_ra(c, 0x90);
        frame.restore_fpr(c, 22, 0xe0);
        frame.restore_fpr(c, 21, 0xd8);
        frame.restore_fpr(c, 20, 0xd0);
        frame.close(c);
        Ok(())
    });
}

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

pub(crate) mod spray_emitter1 {

    /// The emitter array (0x210-byte emitters).
    pub const EMITTERS: u32 = 0x28;

    /// Per-emitter curve records (0xe8 bytes; +0xd8..+0xe4 velocity scales).
    pub const CURVES: u32 = 0x2c;

    /// Side direction (crossed with the up vector for the spray direction).
    pub const SIDE: u32 = 0x50;

    /// Spray colour.
    pub const COLOUR: u32 = 0x90;

    /// Spray position.
    pub const POS: u32 = 0xa0;

    /// Non-zero: the spray may run.
    pub const ENABLED: u32 = 0xb0;

    /// Signed lean (sign flips the spray direction).
    pub const LEAN: u32 = 0xb4;

    /// Speed-like value scaling the spray.
    pub const SPEED: u32 = 0xb8;

    /// Velocity scale for the curve's +0xe0 term.
    pub const VEL_SCALE: u32 = 0xbc;

    /// Forward direction (dotted with the owner's heading).
    pub const FORWARD: u32 = 0xc0;

    /// The rider configuration (+0x64, +0x70/+0x74, +0x78, +0x7c/+0x80).
    pub const CFG: u32 = 0xd0;

    /// 2: jitter the burst position.
    pub const MODE: u32 = 0xd4;

    /// The landing impact strength (a burst above 55.6).
    pub const IMPACT: u32 = 0xe0;

    /// Burst position.
    pub const BURST_POS: u32 = 0xf0;

    /// Burst direction.
    pub const BURST_DIR: u32 = 0x100;

    /// Non-zero: no burst.
    pub const NO_BURST: u32 = 0x114;
}

/// `off(sp)`.
#[inline(always)]
pub(crate) fn ue1_sp(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// `off(reg)`.
#[inline(always)]
pub(crate) fn ue1_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn ue1_gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `lui at, hi; mtc1 at, f`.
#[inline(always)]
pub(crate) fn ue1_fconst(c: &mut Cpu, f: usize, bits: u32) {
    c.g[AT][0] = sx(bits);
    c.mtc1(AT, f);
}

/// `d = a + b` (`addu`).
#[inline(always)]
pub(crate) fn ue1_addu(c: &mut Cpu, d: usize, a: usize, b: usize) {
    c.g[d][0] = sx(r32(c, a).wrapping_add(r32(c, b)));
}

/// The random step's tail: `d = ((a + s2) & s0) | or` (the LCG's add, then
/// the mantissa mask and the exponent of 1.0).
#[inline(always)]
pub(crate) fn ue1_lcg(c: &mut Cpu, d: usize, a: usize, or: usize) {
    ue1_addu(c, d, a, S2);
    c.g[d][0] &= c.g[S0][0];
    c.g[d][0] |= c.g[or][0];
}

/// `mfc1 gpr, f; lqc2 vf4, src; qmtc2 gpr, vf3; vmulx.xyzw vf5, vf4, vf3x;
/// sqc2 vf5, dst(sp)`: `*dst = *src * f`.
#[inline(always)]
pub(crate) fn ue1_scale(c: &mut Cpu, gpr: usize, f: usize, src: u32, dst: u32) {
    c.mfc1(gpr, f);
    c.lqc2(4, src);
    c.qmtc2(gpr, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    let dst = ue1_sp(c, dst);
    c.sqc2(5, dst);
}

/// [`ue1_scale`] with the source on the stack too.
#[inline(always)]
pub(crate) fn ue1_scale_sp(c: &mut Cpu, gpr: usize, f: usize, src: u32, dst: u32) {
    let src = ue1_sp(c, src);
    ue1_scale(c, gpr, f, src, dst);
}

/// `lqc2 vf3, a(sp); lqc2 vf4, b(sp); vadd.xyzw vf5, vf3, vf4;
/// sqc2 vf5, out(sp)`.
#[inline(always)]
pub(crate) fn ue1_vadd(c: &mut Cpu, a: u32, b: u32, out: u32) {
    let (a, b, out) = (ue1_sp(c, a), ue1_sp(c, b), ue1_sp(c, out));
    c.lqc2(3, a);
    c.lqc2(4, b);
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, out);
}

/// `lq gpr, from(sp); sq gpr, to(sp)`.
#[inline(always)]
pub(crate) fn ue1_copy(c: &mut Cpu, gpr: usize, from: u32, to: u32) {
    let (from, to) = (ue1_sp(c, from), ue1_sp(c, to));
    c.lq(gpr, from);
    c.sq(gpr, to);
}

/// The VU0 dot product into `vf4.w`: `vf4 = vf3 * vf<b>`, then the lanes
/// summed through the accumulator (`vf6.w = 2`).
#[inline(always)]
pub(crate) fn ue1_dot_w(c: &mut Cpu, b: u8) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(b));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `void cDynamicSprayFX_UpdateEmitter1(cDynamicSprayFX* fx)` (0x2e02b8): the
/// board's side spray. On a hard landing (`impact` above 55.6, no
/// `NO_BURST`) both emitters get a burst particle: the burst position
/// (jittered in mode 2) and the burst direction plus a random spread, scaled
/// by the squared speed and impact ratios, plus the owner's +0x1e0 velocity.
/// Otherwise, when the spray is enabled and the configuration's +0x70/+0x74
/// exceed 0.01, each emitter gets a particle along the side direction (up x
/// side, flipped with the lean) with a spawn chance from the turn and lean
/// strength, its velocity from the board trail (or the trail point object)
/// and the curve scales. Without spray both emitters idle at the spray
/// position.
pub fn dynamic_spray_fx_update_emitter1(c: &mut Cpu) {
    use spray_emitter1 as fx;
    guest(c, |c| {
        'epilogue: {
            'spray: {
                // Prologue.
                c.cycles += 43;
                let frame = Frame::open(c, 0x230);
                c.g[V0][0] = 0x004a_0000;
                frame.save(c, S1, 0x1b0);
                frame.save(c, S0, 0x1c0);
                c.g[S1][0] = c.g[A0][0];
                frame.save(c, S2, 0x1a0);
                frame.save(c, S3, 0x190);
                frame.save(c, S4, 0x180);
                frame.save(c, S5, 0x170);
                frame.save(c, S6, 0x160);
                frame.save(c, S7, 0x150);
                frame.save(c, FP, 0x140);
                frame.save_ra(c, 0x130);
                for (k, f) in (20..=30).rev().enumerate() {
                    frame.save_fpr(c, f, 0x220 - 8 * k as u32);
                }
                c.lwc1(2, ue1_gp(c, -0x3b60)); // 55.6: the burst threshold
                c.g[V1][0] = c.lw(ue1_at(c, S1, fx::CFG));
                // The emitter indices to the stack (sp+0), the config's
                // +0x70/+0x74 pair to sp+0x10 (via sp+0x20).
                c.g[A3][0] = sx(r32(c, V0).wrapping_add(0x3b10));
                c.ldl(4, ue1_at(c, A3, 7));
                c.ldr(4, ue1_at(c, A3, 0));
                c.sdl(4, ue1_sp(c, 7));
                c.sdr(4, ue1_sp(c, 0));
                c.lwc1(0, ue1_at(c, V1, 0x70));
                c.lwc1(1, ue1_at(c, S1, fx::IMPACT));
                c.swc1(0, ue1_sp(c, 0x20));
                c.c_lt_s(2, 1);
                c.lwc1(0, ue1_at(c, V1, 0x74));
                c.swc1(0, ue1_sp(c, 0x24));
                c.ldl(2, ue1_sp(c, 0x27));
                c.ldr(2, ue1_sp(c, 0x20));
                c.sdl(2, ue1_sp(c, 0x17));
                c.sdr(2, ue1_sp(c, 0x10));
                if !c.fcc() {
                    c.g[V0][0] = c.lw(ue1_at(c, S1, fx::CFG));
                    break 'spray;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw(ue1_at(c, S1, fx::NO_BURST));
                if c.g[V0][0] != 0 {
                    c.g[V0][0] = c.lw(ue1_at(c, S1, fx::CFG));
                    break 'spray;
                }
                // The landing burst: one particle per emitter.
                c.cycles += 32;
                c.g[A2][0] = sx(ue1_at(c, S1, fx::COLOUR));
                c.g[S3][0] = 0x0001_0000;
                c.g[S2][0] = 0x00e9_0000;
                c.g[S0][0] = 0x007f_0000;
                ue1_fconst(c, 26, 0xc25c_0000); // -55
                c.g[S7][0] = 0;
                ue1_fconst(c, 25, 0x42dc_0000); // 110
                c.g[FP][0] = sx(ue1_sp(c, 0x30));
                ue1_fconst(c, 20, 0x3f80_0000); // 1
                c.g[S6][0] = sx(ue1_sp(c, 0x40));
                c.lwc1(29, ue1_gp(c, -0x3b5c)); // 2.52: speed scale
                c.g[S3][0] |= 0x8fcd;
                c.lwc1(28, ue1_gp(c, -0x3b58)); // 833.3: impact scale
                c.g[S2][0] |= 0x507c;
                let colour = c.g[A2][0];
                c.sw(ue1_sp(c, 0x118), colour);
                c.g[S0][0] |= 0xffff;
                ue1_fconst(c, 24, 0x4496_0000); // 1200
                c.g[S4][0] = 0x3f80_0000;
                ue1_fconst(c, 23, 0xc3fa_0000); // -500
                c.g[S5][0] = c.g[SP][0];
                ue1_fconst(c, 22, 0x447a_0000); // 1000
                ue1_fconst(c, 21, 0x3f40_0000); // 0.75
                ue1_fconst(c, 27, 0x43fa_0000); // 500
                c.lq(2, ue1_at(c, S1, fx::BURST_POS));
                loop {
                    c.cycles += 5;
                    c.g[A0][0] = 2;
                    c.g[A1][0] = c.lw(r32(c, S5));
                    c.g[V1][0] = c.lw(ue1_at(c, S1, fx::MODE));
                    let jitter = c.g[V1][0] == c.g[A0][0];
                    c.sq(2, ue1_sp(c, 0x30));
                    if jitter {
                        // pos.xy += rand * 110 - 55.
                        c.cycles += 27;
                        c.g[V0][0] = c.lw(ue1_gp(c, 0xa0c));
                        c.sw(ue1_sp(c, 0x48), 0);
                        c.mult(0, 3, 2, 19);
                        c.sw(ue1_sp(c, 0x4c), 0);
                        ue1_lcg(c, V0, V1, S4);
                        c.mult(0, 4, 2, 19);
                        let v = c.g[V0][0];
                        c.sw(ue1_gp(c, 0xa0c), v);
                        c.lwc1(1, ue1_gp(c, 0xa0c));
                        ue1_lcg(c, V1, A0, S4);
                        c.sub_s(1, 1, 20);
                        let v = c.g[V1][0];
                        c.sw(ue1_gp(c, 0xa0c), v);
                        c.mul_s(1, 1, 25);
                        c.lwc1(0, ue1_gp(c, 0xa0c));
                        c.add_s(1, 1, 26);
                        c.sub_s(0, 0, 20);
                        c.swc1(1, ue1_sp(c, 0x40));
                        c.mul_s(0, 0, 25);
                        c.add_s(0, 0, 26);
                        c.swc1(0, ue1_sp(c, 0x44));
                        ue1_vadd(c, 0x30, 0x40, 0x30);
                    }
                    // f3 = min(speed / 2.52, 1)^2 (* 0.4 without cfg+0x64).
                    c.cycles += 8;
                    c.lwc1(0, ue1_at(c, S1, fx::SPEED));
                    ue1_fconst(c, 3, 0x3f80_0000);
                    c.div_s(0, 0, 29);
                    c.c_le_s(0, 20);
                    if c.fcc() {
                        c.mov_s(3, 0);
                    }
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(ue1_at(c, S1, fx::CFG));
                    c.g[V0][0] = c.lw(ue1_at(c, V1, 0x64));
                    let full = c.g[V0][0] != 0;
                    c.mul_s(3, 3, 3);
                    if !full {
                        c.cycles += 2;
                        c.lwc1(0, ue1_gp(c, -0x3b54));
                        c.mul_s(3, 3, 0);
                    }
                    // f1 = min(impact / 833.3, 1).
                    c.cycles += 8;
                    c.lwc1(0, ue1_at(c, S1, fx::IMPACT));
                    ue1_fconst(c, 1, 0x3f80_0000);
                    c.div_s(0, 0, 28);
                    c.c_le_s(0, 20);
                    if c.fcc() {
                        c.mov_s(1, 0);
                    }
                    // vel = (dir * 1200 + spread) * f3 * f1 + owner[0x1e0] * 0.75.
                    c.cycles += 77;
                    let dir = ue1_at(c, S1, fx::BURST_DIR);
                    ue1_scale(c, V0, 24, dir, 0x60);
                    c.mul_s(3, 3, 1);
                    c.g[V1][0] = c.lw(ue1_gp(c, 0xa0c));
                    c.g[T1][0] = 0x210;
                    c.lq(2, ue1_sp(c, 0x60));
                    c.mult(0, 9, 5, 9);
                    c.mult(0, 4, 3, 19);
                    c.swc1(20, ue1_sp(c, 0x6c));
                    c.sq(2, ue1_sp(c, 0x50));
                    c.g[A1][0] = c.g[FP][0];
                    c.g[A3][0] = c.lw(ue1_sp(c, 0x118));
                    c.g[A2][0] = c.g[S6][0];
                    c.lwc1(12, ue1_gp(c, -0x3b50)); // 1/60
                    c.g[T0][0] = 1;
                    ue1_addu(c, V1, A0, S2);
                    c.g[S7][0] = sx(r32(c, S7).wrapping_add(1));
                    c.g[V1][0] &= c.g[S0][0];
                    c.g[S5][0] = sx(r32(c, S5).wrapping_add(4));
                    c.g[V1][0] |= c.g[S4][0];
                    c.mult(0, 4, 3, 19);
                    let v = c.g[V1][0];
                    c.sw(ue1_gp(c, 0xa0c), v);
                    c.lwc1(2, ue1_gp(c, 0xa0c));
                    ue1_addu(c, V0, A0, S2);
                    c.sub_s(2, 2, 20);
                    c.g[V0][0] &= c.g[S0][0];
                    c.g[V0][0] |= c.g[S4][0];
                    c.mult(0, 4, 2, 19);
                    let v = c.g[V0][0];
                    c.sw(ue1_gp(c, 0xa0c), v);
                    c.mul_s(2, 2, 22);
                    c.lwc1(1, ue1_gp(c, 0xa0c));
                    ue1_addu(c, V1, A0, S2);
                    c.sub_s(1, 1, 20);
                    c.g[V1][0] &= c.g[S0][0];
                    c.add_s(2, 2, 23);
                    c.g[V1][0] |= c.g[S4][0];
                    let v = c.g[V1][0];
                    c.sw(ue1_gp(c, 0xa0c), v);
                    c.mul_s(1, 1, 22);
                    c.swc1(2, ue1_sp(c, 0x60));
                    c.lwc1(0, ue1_gp(c, 0xa0c));
                    c.add_s(1, 1, 23);
                    c.sub_s(0, 0, 20);
                    c.swc1(1, ue1_sp(c, 0x64));
                    c.mul_s(0, 0, 27);
                    c.swc1(0, ue1_sp(c, 0x68));
                    ue1_vadd(c, 0x50, 0x60, 0x70);
                    ue1_copy(c, 2, 0x70, 0x40);
                    ue1_scale_sp(c, A0, 3, 0x40, 0x40);
                    c.g[V1][0] = c.lw(r32(c, S1));
                    let src = ue1_at(c, V1, 0x1e0);
                    ue1_scale(c, A0, 21, src, 0x60);
                    ue1_copy(c, 2, 0x60, 0x50);
                    ue1_vadd(c, 0x40, 0x50, 0x40);
                    // DynamicEmitter_SpawnAt(&emitters[index], pos, vel, colour, 1).
                    c.g[A0][0] = c.lw(ue1_at(c, S1, fx::EMITTERS));
                    ue1_addu(c, A0, A0, T1);
                    call_ptr(c, 0x0037_17c0, 0x002e_05f0)?;
                    c.g[V0][0] = ((c.g[S7][0] as i64) < 2) as u64;
                    if c.g[V0][0] != 0 {
                        c.lq(2, ue1_at(c, S1, fx::BURST_POS));
                        if event_due(c) {
                            deliver_event_here(c, 0x002e_03f0);
                        }
                        continue;
                    }
                    c.cycles += 2;
                    frame.restore(c, S0, 0x1c0);
                    break 'epilogue;
                }
            }
            // v0 = fx->cfg: is the rider carving (cfg +0x70 or +0x74 > 0.01)?
            c.cycles += 6;
            c.lwc1(1, ue1_gp(c, -0x3b4c));
            c.lwc1(0, ue1_at(c, V0, 0x70));
            c.c_lt_s(1, 0);
            let carve_x = c.fcc();
            c.g[V1][0] = 0;
            let carving = if carve_x {
                true
            } else {
                c.cycles += 5;
                c.lwc1(0, ue1_at(c, V0, 0x74));
                c.c_lt_s(1, 0);
                c.fcc()
            };
            if carving {
                c.cycles += 2;
                c.g[V1][0] = 1;
            }
            c.g[V0][0] = c.lw(ue1_at(c, S1, fx::ENABLED));
            'idle: {
                c.cycles += 2;
                let disabled = c.g[V0][0] == 0;
                c.g[S5][0] = 0x0050_0000;
                if disabled {
                    c.cycles += 1;
                    c.g[S3][0] = sx(ue1_at(c, S1, fx::POS));
                    break 'idle;
                }
                c.cycles += 2;
                let still = c.g[V1][0] == 0;
                c.g[S3][0] = sx(ue1_at(c, S1, fx::POS));
                if still {
                    break 'idle;
                }
                spray_emitter1_carve(c, UE1_FRAME)?;
                break 'epilogue;
            }
            // Idle: both emitters spawn nothing at the spray position.
            c.cycles += 5;
            c.g[S4][0] = 0x210;
            c.g[S0][0] = c.g[SP][0];
            c.g[S2][0] = 1;
            c.g[A0][0] = c.lw(r32(c, S0));
            loop {
                c.cycles += 13;
                c.g[A1][0] = c.g[S3][0];
                c.g[V0][0] = c.lw(ue1_at(c, S1, fx::EMITTERS));
                c.g[A2][0] = sx(r32(c, S5).wrapping_sub(0xee0)); // ZERO_VEC
                c.mult(0, 4, 4, 20);
                c.lwc1(12, ue1_gp(c, -0x3b00)); // 1/60
                c.g[A3][0] = 0;
                c.g[T0][0] = 0;
                c.g[S0][0] = sx(r32(c, S0).wrapping_add(4));
                c.g[S2][0] = sx(r32(c, S2).wrapping_sub(1));
                ue1_addu(c, A0, V0, A0);
                call_ptr(c, 0x0037_17c0, 0x002e_0e84)?;
                if (c.g[S2][0] as i64) >= 0 {
                    c.g[A0][0] = c.lw(r32(c, S0));
                    if event_due(c) {
                        deliver_event_here(c, 0x002e_0e58);
                    }
                    continue;
                }
                c.cycles += 1;
                let a = ue1_sp(c, 0x1c0);
                c.lq(S0, a);
                break 'epilogue;
            }
        }
        // Epilogue (s0 is already back).
        c.cycles += 22;
        let frame = UE1_FRAME;
        frame.restore(c, S1, 0x1b0);
        frame.restore(c, S2, 0x1a0);
        frame.restore(c, S3, 0x190);
        frame.restore(c, S4, 0x180);
        frame.restore(c, S5, 0x170);
        frame.restore(c, S6, 0x160);
        frame.restore(c, S7, 0x150);
        frame.restore(c, FP, 0x140);
        frame.restore_ra(c, 0x130);
        for (k, f) in (20..=30).rev().enumerate() {
            frame.restore_fpr(c, f, 0x220 - 8 * k as u32);
        }
        frame.close(c);
        Ok(())
    });
}

/// The emitter update's frame.
pub(crate) const UE1_FRAME: Frame = Frame { size: 0x230 };

/// The carving spray of `cDynamicSprayFX_UpdateEmitter1` (from 0x2e0690,
/// `s3 = &fx->pos`): the turn strength `f28` (heading . forward and the
/// lean), the edge strength `f22` (the owner's +0x214/+0x274), a spawn
/// chance `f23`, then per emitter a random velocity, a spawn roll, and a
/// velocity from the board trail (when the turn wins and the trail has
/// points), from the trail point object (turn wins, no trail) or a random
/// spread along the up vector (edge wins). Returns at the epilogue with s0
/// restored.
pub(crate) fn spray_emitter1_carve(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    use spray_emitter1 as fx;
    // f5 = min(|heading . forward| * 1.5, 1).
    c.cycles += 20;
    c.g[V1][0] = c.lw(r32(c, S1));
    c.lqc2(3, ue1_at(c, V1, 0x3b0));
    c.lqc2(5, ue1_at(c, S1, fx::FORWARD));
    ue1_dot_w(c, 5);
    c.qmfc2(2, 4);
    c.mtc1(2, 0);
    ue1_fconst(c, 1, 0x3fc0_0000); // 1.5
    c.abs_s(0, 0);
    ue1_fconst(c, 3, 0x3f80_0000); // 1
    c.mul_s(0, 0, 1);
    c.c_lt_s(0, 3);
    let below = c.fcc();
    c.mov_s(5, 3);
    if below {
        c.cycles += 1;
        c.mov_s(5, 0);
    }
    // f28 = clamp((|lean| + 0.2) * 0.8 + f5, 0, 1): the turn strength.
    c.cycles += 12;
    c.lwc1(0, ue1_at(c, S1, fx::LEAN));
    c.lwc1(1, ue1_gp(c, -0x3b48));
    c.abs_s(0, 0);
    c.lwc1(2, ue1_gp(c, -0x3b44));
    c.sub_s(0, 0, 1);
    c.mtc1(0, 4); // f4 = 0
    c.mul_s(0, 0, 2);
    c.add_s(0, 0, 5);
    c.c_le_s(4, 0);
    let positive = c.fcc();
    c.mov_s(28, 4);
    if positive {
        c.cycles += 1;
        c.min_s(28, 0, 3);
    }
    // f22 = max((|owner[0x214]| - 0.2) * 3, |owner[0x274]| - 0.4): the edge.
    c.cycles += 15;
    c.lwc1(2, ue1_gp(c, -0x3b40));
    c.lwc1(0, ue1_at(c, V1, 0x214));
    c.abs_s(0, 0);
    c.lwc1(1, ue1_at(c, V1, 0x274));
    c.sub_s(0, 0, 2);
    ue1_fconst(c, 3, 0x4040_0000); // 3
    c.lwc1(2, ue1_gp(c, -0x3b3c));
    c.abs_s(1, 1);
    c.mul_s(0, 0, 3);
    c.sub_s(1, 1, 2);
    c.c_le_s(0, 1);
    let edge_y = c.fcc();
    c.mov_s(22, 0);
    if edge_y {
        c.cycles += 1;
        c.mov_s(22, 1);
    }
    // f23 = strength * clamp((speed - a) / b, 0, 1.2) (turn: 555.6 and
    // 1944.4, edge: 416.7 and 833.3): the spawn chance.
    c.cycles += 4;
    c.c_lt_s(22, 28);
    let turn = c.fcc();
    c.lwc1(1, ue1_at(c, S1, fx::SPEED));
    let (lo, span, top) = if turn {
        (-0x3b38, -0x3b34, -0x3b30)
    } else {
        (-0x3b2c, -0x3b28, -0x3b24)
    };
    c.cycles += 9;
    c.lwc1(0, ue1_gp(c, lo));
    c.lwc1(2, ue1_gp(c, span));
    c.sub_s(1, 1, 0);
    c.lwc1(0, ue1_gp(c, top));
    c.div_s(1, 1, 2);
    c.c_le_s(4, 1);
    let positive = c.fcc();
    c.mov_s(3, 4);
    if positive {
        c.cycles += 1;
        c.min_s(3, 1, 0);
    }
    if turn {
        c.cycles += 2;
        c.mul_s(23, 28, 3);
    } else {
        c.cycles += 1;
        c.mul_s(23, 22, 3);
    }
    // dir = up x side (flipped for a negative lean) at sp+0x30/0x40; the
    // default velocity (the zero vector) at sp+0x20, the cfg pair at sp+0x10.
    c.cycles += 18;
    c.g[V1][0] = 0x0050_0000;
    c.g[A0][0] = c.lw(r32(c, S1));
    c.g[V1][0] = sx(r32(c, V1).wrapping_sub(0xee0));
    c.mtc1(0, 1);
    c.lq(2, r32(c, V1));
    c.sq(2, ue1_sp(c, 0x20));
    c.lqc2(4, ue1_at(c, S1, fx::SIDE));
    c.lqc2(5, ue1_at(c, A0, 0x370));
    c.vu0().opmula(4, 5);
    c.vu0().opmsub(6, 5, 4);
    c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
    c.sqc2(6, ue1_sp(c, 0x40));
    c.lwc1(0, ue1_at(c, S1, fx::LEAN));
    c.lq(2, ue1_sp(c, 0x40));
    c.c_lt_s(0, 1);
    let flip = c.fcc();
    c.sq(2, ue1_sp(c, 0x30));
    if flip {
        c.cycles += 10;
        ue1_fconst(c, 0, 0xbf80_0000); // -1
        ue1_scale_sp(c, V1, 0, 0x30, 0x50);
        c.lq(2, ue1_sp(c, 0x50));
        c.sq(2, ue1_sp(c, 0x30));
        c.sq(2, ue1_sp(c, 0x40));
    }
    c.cycles += 31;
    c.g[A1][0] = sx(ue1_at(c, S1, fx::COLOUR));
    c.g[A2][0] = sx(ue1_sp(c, 0x10));
    c.g[A3][0] = sx(ue1_sp(c, 0x20));
    c.g[V0][0] = 1;
    c.g[S3][0] = 0x0001_0000;
    c.g[S2][0] = 0x00e9_0000;
    c.g[S0][0] = 0x007f_0000;
    ue1_fconst(c, 21, 0x3f80_0000); // 1
    c.lwc1(30, ue1_gp(c, -0x3b20));
    c.g[S6][0] = sx(ue1_sp(c, 0x40));
    c.lwc1(24, ue1_gp(c, -0x3b1c));
    c.g[S3][0] |= 0x8fcd;
    let v = c.g[A1][0];
    c.sw(ue1_sp(c, 0x118), v); // colour
    c.g[S2][0] |= 0x507c;
    c.lwc1(29, ue1_gp(c, -0x3b18));
    c.g[S0][0] |= 0xffff;
    let v = c.g[A2][0];
    c.sw(ue1_sp(c, 0x11c), v); // the chance table (the cfg pair)
    c.g[S5][0] = 0x3f80_0000;
    ue1_fconst(c, 27, 0xc348_0000); // -200
    c.g[S7][0] = 0xe8;
    let v = c.g[A3][0];
    c.sw(ue1_sp(c, 0x120), v); // the velocity
    c.g[S4][0] = c.g[SP][0];
    ue1_fconst(c, 26, 0x43c8_0000); // 400
    c.lwc1(25, ue1_gp(c, -0x3b14));
    c.sw(ue1_sp(c, 0x124), 0); // chance-table offset
    let v = c.g[V0][0];
    c.sw(ue1_sp(c, 0x110), v); // emitters left - 1
    c.lq(2, ue1_at(c, S1, fx::POS));
    loop {
        // pos = fx->pos + random velocity (sp+0x40); roll the spawn flag.
        c.cycles += 23;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S6][0];
        c.sw(ue1_sp(c, 0x114), 0);
        c.sq(2, ue1_sp(c, 0x40));
        crate::game::visualfx::boardwakefx::callee::ADD_RANDOM_VELOCITY.call(c, 0x002e_087c)?;
        c.g[A0][0] = c.lw(ue1_sp(c, 0x11c));
        c.g[A1][0] = c.lw(ue1_sp(c, 0x124));
        c.g[V0][0] = c.lw(ue1_gp(c, 0xa0c));
        ue1_addu(c, V1, A0, A1);
        c.g[FP][0] = c.lw(r32(c, S4));
        c.lwc1(1, r32(c, V1));
        c.mult(0, 3, 2, 19);
        c.mul_s(1, 23, 1);
        ue1_addu(c, V0, V1, S2);
        c.g[V0][0] &= c.g[S0][0];
        c.g[T0][0] = c.g[V0][0] | c.g[S5][0];
        let v = c.g[T0][0];
        c.sw(ue1_gp(c, 0xa0c), v);
        c.lwc1(0, ue1_gp(c, 0xa0c));
        c.sub_s(0, 0, 21);
        c.c_lt_s(0, 1);
        let spawn = c.fcc();
        c.g[A0][0] = 1;
        if spawn {
            c.cycles += 1;
            let v = c.g[A0][0];
            c.sw(ue1_sp(c, 0x114), v);
        }
        c.cycles += 4;
        c.c_lt_s(22, 28);
        let turn = c.fcc();
        c.mult(0, 2, 8, 19);
        let mut trail_done = false;
        if turn {
            c.cycles += 4;
            c.g[T1][0] = c.lw(ue1_at(c, S1, fx::CFG));
            c.g[V0][0] = c.lw(ue1_at(c, T1, 0x78));
            let no_trail = c.g[V0][0] == 0;
            c.g[A1][0] = c.lw(r32(c, S1));
            if !no_trail {
                c.cycles += 4;
                c.g[V1][0] = c.lw(ue1_at(c, A1, 0x77c));
                c.g[V0][0] = c.lw(ue1_at(c, V1, 0x3b4));
                let empty = (c.g[V0][0] as i64) <= 0;
                c.g[A3][0] = sx(ue1_at(c, V1, 0x3b0));
                if !empty {
                    spray_emitter1_trail_velocity(c);
                    trail_done = true;
                }
            }
            if !trail_done {
                spray_emitter1_point_velocity(c)?;
            }
        } else {
            spray_emitter1_edge_velocity(c)?;
        }
        if !trail_done {
            c.cycles += 1;
            c.g[A0][0] = 0x210;
        }
        // DynamicEmitter_SpawnAt(&emitters[index], pos, vel, colour, spawn).
        c.cycles += 19;
        c.g[V0][0] = c.lw(ue1_at(c, S1, fx::EMITTERS));
        c.mult(0, 4, 30, 4);
        c.g[V1][0] = c.lw(ue1_sp(c, 0x124));
        c.lwc1(12, ue1_gp(c, -0x3b04)); // 1/60
        c.g[A1][0] = c.g[S6][0];
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(4));
        c.g[T0][0] = c.lw(ue1_sp(c, 0x114));
        c.g[A2][0] = c.lw(ue1_sp(c, 0x120));
        c.g[S4][0] = sx(r32(c, S4).wrapping_add(4));
        ue1_addu(c, A0, V0, A0);
        c.g[A3][0] = c.lw(ue1_sp(c, 0x118));
        c.g[V0][0] = c.lw(ue1_sp(c, 0x110));
        let v = c.g[V1][0];
        c.sw(ue1_sp(c, 0x124), v);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
        let v = c.g[V0][0];
        c.sw(ue1_sp(c, 0x110), v);
        call_ptr(c, 0x0037_17c0, 0x002e_0e2c)?;
        c.g[V1][0] = c.lw(ue1_sp(c, 0x110));
        if (c.g[V1][0] as i64) >= 0 {
            c.lq(2, ue1_at(c, S1, fx::POS));
            if event_due(c) {
                deliver_event_here(c, 0x002e_0868);
            }
            continue;
        }
        c.cycles += 2;
        frame.restore(c, S0, 0x1c0);
        return Ok(());
    }
}

/// The trail velocity (0x2e0a10): the newest board-trail point scaled to a
/// random length between cfg+0x7c and cfg+0x80, plus the spray direction
/// scaled by the point's length and a random factor, plus the up vector
/// scaled by the length; added to the default velocity at sp+0x20.
/// Leaves `a0 = 0x210`.
pub(crate) fn spray_emitter1_trail_velocity(c: &mut Cpu) {
    use spray_emitter1 as fx;
    c.cycles += 127;
    c.mult(0, 3, 8, 19);
    c.g[V0][0] = c.lw(ue1_at(c, A3, 0x8));
    c.g[A0][0] = 0x70;
    c.g[A2][0] = c.lw(ue1_at(c, A3, 0xc));
    c.mult(0, 2, 2, 4);
    c.lwc1(5, ue1_gp(c, -0x3b10));
    c.lwc1(6, ue1_gp(c, -0x3b0c));
    ue1_addu(c, A1, V1, S2);
    c.g[V1][0] = c.lw(ue1_at(c, A3, 0xb4));
    c.g[A1][0] &= c.g[S0][0];
    ue1_addu(c, V0, V0, A2);
    c.g[A1][0] |= c.g[S5][0];
    c.g[V1][0] = sx(r32(c, V1) << 4);
    ue1_addu(c, V1, V1, V0);
    c.mult(0, 2, 5, 19);
    ue1_addu(c, A0, V0, S2);
    c.lq(2, r32(c, V1).wrapping_sub(0x10));
    c.g[A0][0] &= c.g[S0][0];
    c.g[A0][0] |= c.g[S5][0];
    c.sq(2, ue1_sp(c, 0x50));
    // f4 = |point|.
    c.lqc2(3, ue1_sp(c, 0x50));
    ue1_dot_w(c, 3);
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(2, 22);
    c.mtc1(2, 4);
    c.lwc1(2, ue1_at(c, T1, 0x7c));
    c.lwc1(3, ue1_at(c, T1, 0x80));
    let v = c.g[A1][0];
    c.sw(ue1_gp(c, 0xa0c), v);
    c.sub_s(3, 3, 2);
    c.lwc1(0, ue1_gp(c, 0xa0c));
    let v = c.g[A0][0];
    c.sw(ue1_gp(c, 0xa0c), v);
    c.sub_s(0, 0, 21);
    c.lwc1(1, ue1_gp(c, 0xa0c));
    c.mul_s(3, 3, 0);
    c.sub_s(1, 1, 21);
    c.add_s(2, 2, 3);
    ue1_scale_sp(c, V0, 2, 0x50, 0x90);
    c.mul_s(1, 1, 24);
    ue1_copy(c, 2, 0x90, 0x80);
    c.add_s(1, 1, 30);
    ue1_scale_sp(c, V1, 4, 0x30, 0xc0);
    ue1_copy(c, 2, 0xc0, 0xb0);
    ue1_scale_sp(c, V1, 2, 0xb0, 0xc0);
    ue1_copy(c, 2, 0xc0, 0xa0);
    ue1_scale_sp(c, V1, 1, 0xa0, 0xc0);
    ue1_copy(c, 2, 0xc0, 0x90);
    ue1_vadd(c, 0x80, 0x90, 0xc0);
    c.g[V0][0] = c.lw(ue1_gp(c, 0xa0c));
    c.lq(3, ue1_sp(c, 0xc0));
    c.mult(0, 4, 2, 19);
    c.sq(3, ue1_sp(c, 0x20));
    c.sq(3, ue1_sp(c, 0x60));
    ue1_lcg(c, V0, A0, S5);
    let v = c.g[V0][0];
    c.sw(ue1_gp(c, 0xa0c), v);
    c.lwc1(0, ue1_gp(c, 0xa0c));
    c.sub_s(0, 0, 21);
    c.mul_s(0, 0, 5);
    c.add_s(0, 0, 29);
    c.mul_s(0, 0, 4);
    let src = ue1_at(c, S1, fx::SIDE);
    ue1_scale(c, V1, 0, src, 0x80);
    c.lq(2, ue1_sp(c, 0x80));
    c.g[A0][0] = c.lw(r32(c, S1));
    c.sq(2, ue1_sp(c, 0x70));
    c.lqc2(3, ue1_sp(c, 0x50));
    ue1_dot_w(c, 3);
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(3, 22);
    c.mtc1(3, 0);
    c.mul_s(0, 0, 6);
    let src = ue1_at(c, A0, 0x370);
    ue1_scale(c, V1, 0, src, 0x90);
    ue1_copy(c, 2, 0x90, 0x80);
    ue1_vadd(c, 0x70, 0x80, 0x90);
    ue1_copy(c, 2, 0x90, 0x60);
    ue1_vadd(c, 0x20, 0x60, 0x20);
    c.g[A0][0] = 0x210;
}

/// The trail-point velocity (0x2e0af4): the owner's trail point (virtual
/// call on `owner + 0x6c0`) and up vector scaled by the curve record's
/// +0xd8/+0xdc/+0xe0 (the last also by `VEL_SCALE`), plus the spray
/// direction scaled by |lean| * curve +0xe4 * `VEL_SCALE`; stored as the
/// velocity at sp+0x20 (and sp+0x50).
pub(crate) fn spray_emitter1_point_velocity(c: &mut Cpu) -> crate::call::Flow {
    use spray_emitter1 as fx;
    c.cycles += 101;
    c.g[V1][0] = c.lw(ue1_at(c, A1, 0x6c0));
    c.g[A1][0] = sx(ue1_at(c, A1, 0x6c0));
    c.g[A0][0] = c.lh(ue1_at(c, V1, 0x10));
    c.g[V0][0] = c.lw(ue1_at(c, V1, 0x14));
    let target = r32(c, V0);
    ue1_addu(c, A0, A1, A0);
    call_ptr(c, target, 0x002e_0b0c)?;
    // The curve record: curves + index * 0xe8.
    c.g[V1][0] = c.lw(r32(c, S4));
    c.g[A0][0] = c.lw(ue1_at(c, S1, fx::CURVES));
    c.mult(0, 3, 3, 23);
    ue1_addu(c, V1, V1, A0);
    c.lwc1(0, ue1_at(c, V1, 0xd8));
    let src = r32(c, V0);
    ue1_scale(c, A0, 0, src, 0x90);
    c.lq(2, ue1_sp(c, 0x90));
    c.g[V1][0] = c.lw(ue1_at(c, S1, fx::CURVES));
    c.sq(2, ue1_sp(c, 0x80));
    c.g[V0][0] = c.lw(r32(c, S4));
    c.g[A0][0] = c.lw(r32(c, S1));
    c.mult(0, 2, 2, 23);
    ue1_addu(c, V0, V0, V1);
    c.lwc1(0, ue1_at(c, V0, 0xdc));
    let src = ue1_at(c, A0, 0x370);
    ue1_scale(c, V1, 0, src, 0xa0);
    ue1_copy(c, 2, 0xa0, 0x90);
    ue1_vadd(c, 0x80, 0x90, 0xa0);
    c.lq(2, ue1_sp(c, 0xa0));
    c.g[V1][0] = c.lw(ue1_at(c, S1, fx::CURVES));
    c.sq(2, ue1_sp(c, 0x70));
    c.g[V0][0] = c.lw(r32(c, S4));
    c.g[A0][0] = c.lw(r32(c, S1));
    c.mult(0, 2, 2, 23);
    ue1_addu(c, V0, V0, V1);
    c.lwc1(0, ue1_at(c, V0, 0xe0));
    let src = ue1_at(c, A0, 0x370);
    ue1_scale(c, V1, 0, src, 0xd0);
    ue1_copy(c, 2, 0xd0, 0xb0);
    c.lwc1(0, ue1_at(c, S1, fx::VEL_SCALE));
    ue1_scale_sp(c, V1, 0, 0xb0, 0xd0);
    ue1_copy(c, 2, 0xd0, 0xa0);
    ue1_vadd(c, 0x70, 0xa0, 0xd0);
    c.lq(2, ue1_sp(c, 0xd0));
    c.lwc1(0, ue1_at(c, S1, fx::LEAN));
    c.sq(2, ue1_sp(c, 0x60));
    c.abs_s(0, 0);
    ue1_scale_sp(c, V0, 0, 0x30, 0x100);
    c.lq(3, ue1_sp(c, 0x100));
    c.g[A0][0] = c.lw(ue1_at(c, S1, fx::CURVES));
    c.sq(3, ue1_sp(c, 0xf0));
    c.g[V0][0] = c.lw(r32(c, S4));
    c.mult(0, 2, 2, 23);
    ue1_addu(c, V0, V0, A0);
    c.lwc1(0, ue1_at(c, V0, 0xe4));
    ue1_scale_sp(c, V1, 0, 0xf0, 0x100);
    c.lq(2, ue1_sp(c, 0x100));
    c.lwc1(0, ue1_at(c, S1, fx::VEL_SCALE));
    c.sq(2, ue1_sp(c, 0xe0));
    ue1_scale_sp(c, V1, 0, 0xe0, 0x100);
    ue1_copy(c, 2, 0x100, 0xd0);
    ue1_vadd(c, 0x60, 0xd0, 0x100);
    c.lq(2, ue1_sp(c, 0x100));
    c.sq(2, ue1_sp(c, 0x20));
    c.sq(2, ue1_sp(c, 0x50));
    Ok(())
}

/// The edge velocity (0x2e0c88): a random spread `(rand*400 - 200,
/// rand*400 - 200, rand*200, 1)` at sp+0x50, the trail point scaled by
/// 1100 (`f24`) plus the up vector scaled by `f25` and by
/// `f20 = min(speed / 1250, 1)`, plus the spread times `f20`; stored as the
/// velocity at sp+0x20 (and sp+0x60). `v0` holds the next random product.
pub(crate) fn spray_emitter1_edge_velocity(c: &mut Cpu) -> crate::call::Flow {
    use spray_emitter1 as fx;
    c.cycles += 38;
    c.lwc1(0, ue1_at(c, S1, fx::SPEED));
    c.lwc1(1, ue1_gp(c, -0x3b08));
    ue1_fconst(c, 3, 0x4348_0000); // 200
    c.div_s(4, 0, 1);
    c.swc1(21, ue1_sp(c, 0x5c));
    ue1_addu(c, V1, V0, S2);
    ue1_fconst(c, 20, 0x3f80_0000); // 1
    c.g[V1][0] &= c.g[S0][0];
    c.g[V1][0] |= c.g[S5][0];
    c.mult(0, 4, 3, 19);
    let v = c.g[V1][0];
    c.sw(ue1_gp(c, 0xa0c), v);
    c.lwc1(2, ue1_gp(c, 0xa0c));
    c.c_le_s(4, 21);
    ue1_addu(c, V0, A0, S2);
    c.sub_s(2, 2, 21);
    c.g[V0][0] &= c.g[S0][0];
    c.g[V0][0] |= c.g[S5][0];
    c.mult(0, 4, 2, 19);
    let v = c.g[V0][0];
    c.sw(ue1_gp(c, 0xa0c), v);
    c.mul_s(2, 2, 26);
    c.lwc1(1, ue1_gp(c, 0xa0c));
    ue1_addu(c, V1, A0, S2);
    c.sub_s(1, 1, 21);
    c.g[V1][0] &= c.g[S0][0];
    c.add_s(2, 2, 27);
    c.g[V1][0] |= c.g[S5][0];
    let v = c.g[V1][0];
    c.sw(ue1_gp(c, 0xa0c), v);
    c.mul_s(1, 1, 26);
    c.swc1(2, ue1_sp(c, 0x50));
    c.lwc1(0, ue1_gp(c, 0xa0c));
    c.add_s(1, 1, 27);
    c.sub_s(0, 0, 21);
    c.swc1(1, ue1_sp(c, 0x54));
    c.mul_s(0, 0, 3);
    let slow = c.fcc();
    c.swc1(0, ue1_sp(c, 0x58));
    if slow {
        c.cycles += 1;
        c.mov_s(20, 4);
    }
    c.cycles += 49;
    c.g[A0][0] = c.lw(r32(c, S1));
    c.g[V1][0] = c.lw(ue1_at(c, A0, 0x6c0));
    c.g[A0][0] = sx(ue1_at(c, A0, 0x6c0));
    c.g[A1][0] = c.lh(ue1_at(c, V1, 0x10));
    c.g[V0][0] = c.lw(ue1_at(c, V1, 0x14));
    let target = r32(c, V0);
    ue1_addu(c, A0, A0, A1);
    call_ptr(c, target, 0x002e_0d40)?;
    let src = r32(c, V0);
    ue1_scale(c, V1, 24, src, 0x90);
    c.lq(2, ue1_sp(c, 0x90));
    c.g[V1][0] = c.lw(r32(c, S1));
    c.sq(2, ue1_sp(c, 0x80));
    let src = ue1_at(c, V1, 0x370);
    ue1_scale(c, A0, 25, src, 0xb0);
    ue1_copy(c, 2, 0xb0, 0xa0);
    ue1_scale_sp(c, V1, 20, 0xa0, 0xb0);
    ue1_copy(c, 2, 0xb0, 0x90);
    ue1_vadd(c, 0x80, 0x90, 0xb0);
    ue1_copy(c, 2, 0xb0, 0x70);
    ue1_scale_sp(c, V1, 20, 0x50, 0xc0);
    ue1_copy(c, 2, 0xc0, 0xb0);
    ue1_vadd(c, 0x70, 0xb0, 0xc0);
    c.lq(2, ue1_sp(c, 0xc0));
    c.sq(2, ue1_sp(c, 0x60));
    c.sq(2, ue1_sp(c, 0x20));
    Ok(())
}

// ---------------------------------------------------------------------------
// cBoardWakeFX_Reset

/// `base + off` (a 32-bit guest address).
#[inline(always)]
pub(crate) fn at759(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

// ---------------------------------------------------------------------------
// cDynamicSprayFX_ConfigureForRider (0x2e26b8)

// ---------------------------------------------------------------------------
// RiderBase_CtorCheatCode (0x2f6238) and cPlayerPulseFX_ctor (0x2e3680)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;

    use crate::difftest::events::schedule;
    use crate::difftest::fakes;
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

    pub(crate) const SEEDS_2: u32 = 250;

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    /// A dynamic emitter with four-slot rings and the timing fields.
    pub(crate) fn put_spray_emitter(c: &mut Cpu, r: &mut Rng, e: u32) {
        c.bus.write32(e + 0x174, 0);
        c.bus.write32(e + 0x178, 4);
        c.bus.write32(e + 0x17c, r.next_u32() % 4);
        c.bus.write32(e + 0x1a0, DATA + 0x6000);
        c.bus.write32(e + 0x1a4, DATA + 0x7000);
        c.bus.write32(e + 0x204, DATA + 0x7800);
        c.bus.write32(e + 0x0c, 1);
        c.bus.write32(e + 0x10, f(0.0));
        c.bus.write32(e + 0x14, f(1.0));
        c.bus.write32(e + 0x1e0, 0);
        for k in 0..4u32 {
            c.bus.write32(e + 0x1b0 + 4 * k, r.edge_f32());
            c.bus.write32(e + 0x1c0 + 4 * k, r.edge_f32());
            c.bus.write32(e + 0x1d0 + 4 * k, r.edge_f32());
        }
    }

    #[test]
    fn dynamic_spray_fx_update_emitter0_matches() {
        check(
            ee::s09::f_002e0ee8__generated,
            dynamic_spray_fx_update_emitter0,
            SEEDS_2,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2e0e, 1);
                let (fx, obj, vt, curves, cfg, em) = (
                    DATA,
                    DATA + 0x4000,
                    DATA + 0x4300,
                    DATA + 0x4400,
                    DATA + 0x4500,
                    DATA + 0x5000,
                );
                put_spray_emitter(c, &mut r, em);
                c.bus.write32(fx + 0x00, obj);
                c.bus.write32(fx + 0x28, em);
                c.bus.write32(fx + 0x2c, curves);
                for k in 0..4u32 {
                    c.bus.write32(fx + 0x30 + 4 * k, r.edge_f32());
                    c.bus.write32(fx + 0x90 + 4 * k, r.edge_f32());
                    c.bus.write32(fx + 0xa0 + 4 * k, r.edge_f32());
                    c.bus.write32(obj + 0x370 + 4 * k, r.edge_f32());
                }
                for k in 0..3u32 {
                    c.bus.write32(curves + 0xd8 + 4 * k, r.edge_f32());
                }
                c.bus
                    .write32(fx + 0xbc, f(0.2 + (r.next_u32() % 160) as f32 * 0.01));
                c.bus.write32(fx + 0xd0, cfg);
                c.bus.write32(cfg + 0x58, if seed % 3 == 0 { 0 } else { 1 });
                c.bus.write32(obj + 0x88c, obj + 0x4200);
                c.bus
                    .write32(obj + 0x4200 + 0xa0, if seed % 5 == 0 { 1 } else { 0 });
                c.bus.write32(obj + 0x6c0, vt);
                c.bus.write16(vt + 0x10, (r.next_u32() & 0x7c) as u16);
                c.bus.write32(vt + 0x14, FAKE);
                c.bus.write32(gp_at(-0x3afc), f(1.0));
                c.bus.write32(gp_at(-0x3af8), f(1.0 / 60.0));
                c.bus.write32(gp_at(-0x3af4), f(1.0 / 60.0));
                if seed % 7 == 0 {
                    c.bus.write32(fx + 0xb0, 0);
                }
                c.g[A0][0] = sx(fx);
            },
        );
    }

    /// A spray emitter slot at `e` (the fields `DynamicEmitter_SpawnAt`
    /// reads), with the particle ring disabled so it only writes the colour.
    pub(crate) fn put_spray_slot(c: &mut Cpu, r: &mut Rng, e: u32, colours: u32) {
        c.bus.write32(e + 0x174, 0);
        c.bus.write32(e + 0x178, 4);
        c.bus.write32(e + 0x17c, r.next_u32() % 4);
        c.bus.write32(e + 0x1a0, DATA + 0x7000);
        c.bus.write32(e + 0x1a4, DATA + 0x7400);
        c.bus.write32(e + 0x204, colours);
        c.bus.write32(e + 0x0c, 1);
        c.bus.write32(e + 0x10, f(0.0));
        c.bus.write32(e + 0x14, f(1.0));
        c.bus.write32(e + 0x1e0, 0);
        for k in 0..4u32 {
            c.bus.write32(e + 0x1b0 + 4 * k, r.edge_f32());
            c.bus.write32(e + 0x1c0 + 4 * k, r.edge_f32());
            c.bus.write32(e + 0x1d0 + 4 * k, r.edge_f32());
        }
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

    pub(crate) fn put_f32s(c: &mut Cpu, a: u32, v: [f32; 4]) {
        crate::difftest::put_vec(
            c,
            a,
            [
                v[0].to_bits(),
                v[1].to_bits(),
                v[2].to_bits(),
                v[3].to_bits(),
            ],
        );
    }

    pub(crate) fn put_spray_fx(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let fx = DATA;
        let owner = DATA + 0x2000;
        let vt = fakes::vtable(c, r, &[0x10]);
        c.bus.write32(fx, owner);
        c.bus.write32(fx + 0x28, DATA + 0x3000);
        c.bus.write32(owner + 0x6c0, vt);
        c.bus.write32(fx + 0xd0, DATA + 0x4000);
        c.bus.write32(fx + 0x2c, DATA + 0x5000);
        // Random geometry and scales (both emitters read the same fields).
        for off in [0x30, 0xa0, 0xc0] {
            put_f32s(
                c,
                fx + off,
                [
                    f32::from_bits(r.f32(10.0)),
                    f32::from_bits(r.f32(10.0)),
                    f32::from_bits(r.f32(10.0)),
                    f32::from_bits(r.f32(1.0)),
                ],
            );
        }
        for off in [0xb4, 0xb8, 0xbc] {
            c.bus.write32(fx + off, r.f32(2.0));
        }
        for off in [0x390, 0x394, 0x398, 0x39c] {
            c.bus.write32(DATA + 0x5000 + off, r.f32(5.0));
        }
        c.bus.write32(DATA + 0x5000 + 0x214, r.f32(5.0));
        c.bus.write32(owner + 0x214, r.f32(5.0));
        for off in [0x370, 0x3b0] {
            put_f32s(
                c,
                owner + off,
                [
                    f32::from_bits(r.f32(4.0)),
                    f32::from_bits(r.f32(4.0)),
                    f32::from_bits(r.f32(4.0)),
                    0.0,
                ],
            );
        }
        match seed % 6 {
            // No timer: the default spawn only.
            0 => c.bus.write32(fx + 0xb0, 0),
            // Timer still running: the default spawn only.
            1 => {
                c.bus.write32(fx + 0xb0, r.f32(1.0));
                c.bus.write32(DATA + 0x406c, (-2.0f32).to_bits());
            }
            // The elaborate spawn.
            2 => {
                c.bus.write32(fx + 0xb0, r.f32(1.0));
                c.bus.write32(DATA + 0x406c, 2.0f32.to_bits());
            }
            _ => {
                c.bus.write32(fx + 0xb0, r.f32(1.0));
                c.bus
                    .write32(DATA + 0x406c, (f32::from_bits(r.f32(1.0)) + 2.0).to_bits());
            }
        }
        fx
    }

    #[test]
    fn dynamic_spray_update_emitter3_matches() {
        covered(
            ssx3_ee::s09::f_002dfe88__generated,
            dynamic_spray_update_emitter3,
            200,
            &|c, seed| {
                elf_image(c);
                let mut r = machine(c, seed, 0x2dfe, 1);
                c.pc = 0x002d_fe88;
                let fx = put_spray_fx(c, &mut r, seed);
                c.g[A0][0] = fx as u64;
            },
        );
    }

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

    /// Emitter 8: driven or not, the target above or below 0.01, the
    /// fall-speed and speed cuts, the level's clamps and the falling alpha
    /// scale; the velocity getter is a fake returning a chosen vector, the
    /// random jitter and `DynamicEmitter_SpawnAt` on slot 8 are real.
    #[test]
    fn dynamic_spray_fx_update_emitter8_matches() {
        use crate::difftest::fakes::{machine, FAKE, LOG_RESULTS};
        use crate::difftest::{check, elf_image, DATA, GAME_GP};
        use crate::game::visualfx::boardwakefx::tests::put_spray_slot;
        use spray8::*;
        let f = |x: f32| x.to_bits();
        check(
            ee::s09::f_002e1f70__generated,
            dynamic_spray_fx_update_emitter8,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2e1f, 3);
                elf_image(c);
                c.pc = 0x002e_1f70;
                let (fx, obj, cfg, em, vt, curve, vel) = (
                    DATA,
                    DATA + 0x5000,
                    DATA + 0x5200,
                    DATA + 0x3000,
                    DATA + 0x5400,
                    DATA + 0x5600,
                    DATA + 0x5800,
                );
                let (world, g, players) = (DATA + 0x6000, DATA + 0x6200, DATA + 0x6400);
                c.bus.write32(fx + OBJ, obj);
                c.bus.write32(fx + P28, em);
                c.bus.write32(fx + P2C, curve);
                c.bus.write32(fx + CFG, cfg);
                for k in 0..4u32 {
                    c.bus.write32(fx + DIR + 4 * k, r.f32(1.0));
                    c.bus.write32(fx + POS + 4 * k, r.f32(10.0));
                    c.bus.write32(fx + COL + 4 * k, r.f32(10.0));
                    c.bus.write32(fx + 0x40 + 4 * k, r.f32(1.0));
                    c.bus.write32(fx + 0x50 + 4 * k, r.f32(1.0));
                    c.bus.write32(vel + 4 * k, r.f32(100.0));
                }
                c.bus.write32(
                    vel + 8,
                    f([-5000.0f32, -1000.0, 50.0, -3333.0][(seed % 4) as usize]),
                );
                c.bus.write32(fx + ACTIVE, (seed % 3 != 0) as u32);
                c.bus.write32(
                    cfg + 0x5c,
                    f([0.005f32, 0.5, 2.0][((seed / 3) % 3) as usize]),
                );
                c.bus.write32(
                    fx + LEVEL,
                    match (seed / 9) % 5 {
                        0 => 0,
                        1 => f(0.01),
                        2 => f(0.5),
                        3 => f(1.5),
                        _ => r.edge_f32(),
                    },
                );
                c.bus.write32(
                    fx + SPEED,
                    f([100.0f32, 300.0, 2000.0][((seed / 5) % 3) as usize]),
                );
                c.bus.write32(fx + 0x12c, r.f32(1.0));
                for off in [0x818u32, 0x81c, 0x820] {
                    c.bus.write32(curve + off, r.f32(3.0));
                }
                c.bus.write32(obj + 0x6c0, vt);
                c.bus.write16(vt + 0x10, (r.next_u32() & 0x7c) as u16);
                c.bus.write32(vt + 0x14, FAKE);
                for n in 0..4 {
                    c.bus.write32(LOG_RESULTS + 4 * n, vel);
                }
                put_spray_slot(c, &mut r, em + SLOT, DATA + 0x8000);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, g);
                c.bus.write32(g + 0x84, players);
                c.bus.write32(players + 0x10, 0);
                c.bus.write32(GAME_GP + 0xa0c, r.next_u32());
                c.g[A0][0] = sx(fx);
            },
        );
    }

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

    /// Random float bits in `lo..hi`.
    pub(crate) fn ue1_range(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        let u = r.next_u32() as f32 / u32::MAX as f32;
        (lo + (hi - lo) * u).to_bits()
    }

    #[test]
    fn dynamic_spray_fx_update_emitter1_matches() {
        covered(
            ee::s09::f_002e02b8__generated,
            dynamic_spray_fx_update_emitter1,
            240,
            &|c, seed| {
                elf_image(c);
                let mut r = machine(c, seed, 0x2e02b8, 2);
                c.pc = 0x002e_02b8;
                let (fx, owner, cfg, curves, em, trail, ring, vt) = (
                    DATA,
                    DATA + 0x2000,
                    DATA + 0x4000,
                    DATA + 0x5000,
                    DATA + 0x8000,
                    DATA + 0x9000,
                    DATA + 0xa000,
                    DATA + 0xc000,
                );
                // The emitters at the indices {2, 1} of the ELF's table.
                for k in 1..=2u32 {
                    crate::game::visualfx::boardwakefx::tests::put_spray_emitter(
                        c,
                        &mut r,
                        em + k * 0x210,
                    );
                }
                c.bus.write32(fx + 0x00, owner);
                c.bus.write32(fx + 0x28, em);
                c.bus.write32(fx + 0x2c, curves);
                for off in [0x40u32, 0x50, 0x90, 0xa0, 0xc0, 0xf0, 0x100] {
                    for k in 0..4u32 {
                        let v = ue1_range(&mut r, -2.0, 2.0);
                        c.bus.write32(fx + off + 4 * k, v);
                    }
                }
                for off in [0x1e0u32, 0x370, 0x3b0] {
                    for k in 0..4u32 {
                        let v = ue1_range(&mut r, -1.0, 1.0);
                        c.bus.write32(owner + off + 4 * k, v);
                    }
                }
                c.bus.write32(fx + 0x12c, ue1_range(&mut r, -1.0, 1.0));
                c.bus.write32(fx + 0xb4, ue1_range(&mut r, -1.5, 1.5));
                let speed_top = if r.next_u32() % 4 == 0 { 4.0 } else { 2500.0 };
                c.bus.write32(fx + 0xb8, ue1_range(&mut r, 0.0, speed_top));
                c.bus.write32(fx + 0xbc, ue1_range(&mut r, 0.0, 2.0));
                c.bus.write32(owner + 0x214, ue1_range(&mut r, -1.0, 1.0));
                c.bus.write32(owner + 0x274, ue1_range(&mut r, -1.0, 1.0));
                for k in 0..2u32 {
                    for off in [0xd8u32, 0xdc, 0xe0, 0xe4] {
                        let v = ue1_range(&mut r, -2.0, 2.0);
                        c.bus.write32(curves + 0xe8 * (k + 1) + off, v);
                    }
                }
                // The configuration.
                c.bus.write32(fx + 0xd0, cfg);
                c.bus.write32(cfg + 0x64, r.next_u32() & 1);
                let carve = |r: &mut Rng| {
                    if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        ue1_range(r, 0.0, 1.0)
                    }
                };
                let (cx, cy) = (carve(&mut r), carve(&mut r));
                c.bus.write32(cfg + 0x70, cx);
                c.bus.write32(cfg + 0x74, cy);
                c.bus.write32(cfg + 0x78, r.next_u32() & 1);
                c.bus.write32(cfg + 0x7c, ue1_range(&mut r, 0.0, 2.0));
                c.bus.write32(cfg + 0x80, ue1_range(&mut r, 0.0, 2.0));
                // The board trail: newest point at ring + idx*0x70 + n*0x10 - 0x10.
                c.bus.write32(owner + 0x77c, trail);
                let count = if seed % 4 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 3
                };
                c.bus.write32(trail + 0x3b4, count);
                c.bus.write32(trail + 0x3b8, r.next_u32() % 4);
                c.bus.write32(trail + 0x3bc, ring);
                c.bus.write32(trail + 0x464, 1 + r.next_u32() % 6);
                for k in 0..0x80u32 {
                    let v = ue1_range(&mut r, -3.0, 3.0);
                    c.bus.write32(ring + 4 * k, v);
                }
                // The trail-point object's virtual call (a fake).
                c.bus.write32(owner + 0x6c0, vt);
                c.bus.write16(vt + 0x10, (r.next_u32() & 0x7c) as u16);
                c.bus.write32(vt + 0x14, FAKE);
                // The burst or the spray.
                match seed % 5 {
                    0 | 1 => {
                        c.bus.write32(fx + 0xe0, ue1_range(&mut r, 56.0, 1200.0));
                        c.bus.write32(fx + 0x114, (seed % 10 == 1) as u32);
                        c.bus.write32(fx + 0xd4, 1 + r.next_u32() % 2);
                    }
                    _ => {
                        c.bus.write32(fx + 0xe0, ue1_range(&mut r, 0.0, 50.0));
                        c.bus.write32(fx + 0x114, 0);
                        c.bus.write32(fx + 0xd4, 2);
                    }
                }
                c.bus.write32(fx + 0xb0, (seed % 7 != 0) as u32);
                c.g[A0][0] = sx(fx);
            },
        );
    }

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate of this module's callee fakes: the magic word at `OC759_CTRL`
    /// (in the machine's own RAM, so other tests' machines are unaffected).
    pub(crate) const OC759_CTRL: u32 = DATA + 0xf_e000;

    pub(crate) const OC759_MAGIC: u32 = 0x7590_44c3;

    /// A gated fake call: logs and clobbers like `fakes::fake`; `zero`
    /// callees then return 0 in `v0`.
    pub(crate) fn oc759_fake_body(c: &mut Cpu, addr: u32, zero: bool) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        if zero && c.pc == ra {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc759_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path, $zero:literal;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC759_CTRL) != OC759_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc759_fake_body(c, $addr, $zero)
                }
            )*
            pub(crate) fn oc759_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc759_fakes! {
        oc759_fake_0011b698, OC759_PREV_0011B698, 0x0011_b698, ee::s00::OVERRIDE_0011B698, ee::s00::f_0011b698__generated, false;
        oc759_fake_00287968, OC759_PREV_00287968, 0x0028_7968, ee::s07::OVERRIDE_00287968, ee::s07::f_00287968__generated, false;
        oc759_fake_002906b8, OC759_PREV_002906B8, 0x0029_06b8, ee::s07::OVERRIDE_002906B8, ee::s07::f_002906b8__generated, false;
        oc759_fake_0029f160, OC759_PREV_0029F160, 0x0029_f160, ee::s08::OVERRIDE_0029F160, ee::s08::f_0029f160__generated, true;
        oc759_fake_002e3930, OC759_PREV_002E3930, 0x002e_3930, ee::s09::OVERRIDE_002E3930, ee::s09::f_002e3930__generated, false;
        oc759_fake_0039fb30, OC759_PREV_0039FB30, 0x0039_fb30, ee::s13::OVERRIDE_0039FB30, ee::s13::f_0039fb30__generated, false;
        oc759_fake_0041605c, OC759_PREV_0041605C, 0x0041_605c, ee::s15::OVERRIDE_0041605C, ee::s15::f_0041605c__generated, false;
        oc759_fake_00416210, OC759_PREV_00416210, 0x0041_6210, ee::s15::OVERRIDE_00416210, ee::s15::f_00416210__generated, false;
    }

    /// A scrambled machine with the gated fakes on, `pc` at the entry, and an
    /// unwind at one of `calls` fake calls.
    pub(crate) fn oc759_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc759_install_fakes();
        let r = fakes::machine(c, seed, salt, calls);
        c.pc = entry;
        c.bus.write32(OC759_CTRL, OC759_MAGIC);
        r
    }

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

//! `src/misc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::abi::ret;
use crate::call;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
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
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x003a_39dc, store_f1_tail_003a39e0, "f_003A39DC")];

// ---------------------------------------------------------------------------
// Misc newlib: allocator glue and the cache-range loops.

pub(crate) const MALLOC_R: Callee = Callee {
    addr: 0x0041_dbf8,
    f: ssx3_ee::s15::f_0041dbf8,
};

pub(crate) const MEMSET: Callee = Callee {
    addr: 0x0041_6210,
    f: ssx3_ee::s15::f_00416210,
};

/// `struct glue *_sfmoreglue(struct _reent *r, int n)` (0x41ff98): allocate
/// `n * 0x58 + 0xc` for a `FILE` glue record and zero its data area.
pub fn sfmoreglue(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 0x58;
        frame.save(c, S1, 0x20);
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A1][0];
        c.mult(0, S2, S1, V0); // s2 = n * 0x58, LO/HI
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0);
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xc));
        MALLOC_R.call(c, 0x0041_ffc0)?;
        c.g[S0][0] = c.g[V0][0];
        let null = c.g[S0][0] == 0;
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        if null {
            c.cycles += 1;
            c.g[V0][0] = 0;
        } else {
            c.cycles += 9;
            Addr(c.g[S0][0] as u32).off(0x4).sw(c, c.g[S1][0]);
            Addr(c.g[S0][0] as u32).sw(c, 0);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = c.g[S2][0];
            Addr(c.g[S0][0] as u32).off(0x8).sw(c, c.g[V0][0]);
            c.g[A1][0] = 0;
            MEMSET.call(c, 0x0041_ffe8)?;
            c.g[V0][0] = c.g[S0][0];
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod meter_bar {

    // 23.0
}

pub(crate) mod rail_rider {}

// ---------------------------------------------------------------------------
// Rider_FindRail (0x108a48, seg_1218.cpp).

// ---------------------------------------------------------------------------
// HUD_AlignX (0x21e750, ovstatehud.cpp).

pub(crate) mod rubber_band {}

pub(crate) mod target {}

// ---------------------------------------------------------------------------
// WPData_FindCellIndex (0x2baf90)

// -------------------------------------------------- RiderBase_RenderAttackFX

// ---------------------------------------------------------------------------
// ComputerActorRider_SelectTargetRider

pub(crate) mod rider_lights {}

pub(crate) mod renderer {}

pub(crate) mod lens_fx {}

pub(crate) mod sun_callee {}

pub(crate) mod path {}

pub(crate) mod track {}

pub(crate) mod speedo {

    // Callees (all called through the function table).
}

pub(crate) mod chunk {}

// ---------------------------------------------------------------------------
// HUD_AlignY (0x0021e7a8)

// ---------------------------------------------------------------------------
// DIntr (0x42c078).

// ---------------------------------------------------------------------------
// Rider_SetSlew0Target (0x113e80)

/// Rider: +0x1e0 velocity, slew 0 (lean) value +0x1f0, rate +0x1f4,
/// target +0x1f8, +0x438 the main state.
pub(crate) const RIDER_VELOCITY: u32 = 0x1e0;

pub(crate) const RIDER_SLEW0: u32 = 0x1f0;

pub(crate) const RIDER_SLEW0_RATE: u32 = 0x1f4;

pub(crate) const RIDER_SLEW0_TARGET: u32 = 0x1f8;

pub(crate) const RIDER_MAIN_STATE: u32 = 0x438;

/// gp-relative constants: full-lean speed (694.54), rate per unit of
/// distance (12.0), minimum and maximum rate (0.1, 14.0), the rate factor
/// in states 2, 3 and 13 (0.756), seconds per tick (1/60).
pub(crate) const GP_SLEW0_FULL_SPEED: u32 = 0x7c40;

pub(crate) const GP_SLEW0_RATE_SCALE: u32 = 0x7c3c;

pub(crate) const GP_SLEW0_RATE_MIN: u32 = 0x7c38;

pub(crate) const GP_SLEW0_RATE_MAX: u32 = 0x7c34;

pub(crate) const GP_SLEW0_STATE_FACTOR: u32 = 0x7c30;

pub(crate) const GP_SLEW0_DT: u32 = 0x7c2c;

/// `void Rider_SetSlew0Target(Rider* rider, float target)` (0x113e80): set
/// the lean slew target, scaled down below full-lean speed, and its rate:
/// the distance to the current value times 12, clamped to [0.1, 14] (the
/// lower bound wins when above it; reduced in states 2, 3 and 13), per tick.
pub fn rider_set_slew0_target(c: &mut Cpu) {
    let rider = Addr(abi::arg(c, 0));
    let gp = c.g[GP][0] as u32;
    let lit = |o: u32| Addr(gp.wrapping_sub(o));
    c.cycles += 18;
    let full = lit(GP_SLEW0_FULL_SPEED).read_fpu(c);
    abi::set_fpr(c, 1, full);
    // |velocity| (VU0 macro mode, as the original).
    c.lqc2(3, rider.off(RIDER_VELOCITY).0);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(V0, 22);
    let speed = FpuF32(c.g[V0][0] as u32);
    c.g[AT][0] = 0x3f80_0000; // 1.0
    let one = FpuF32(0x3f80_0000);
    abi::set_fpr(c, 2, one);
    let ratio = speed.div(full);
    abi::set_fpr(c, 0, ratio);
    let slow = ratio.lt(one);
    abi::set_fcc(c, slow);
    let mut target = abi::farg(c, 0);
    if slow {
        target = target * ratio;
        abi::set_fpr(c, 12, target);
    }
    c.cycles += 11;
    let cur = rider.off(RIDER_SLEW0).read_fpu(c);
    let scale = lit(GP_SLEW0_RATE_SCALE).read_fpu(c);
    let lo = lit(GP_SLEW0_RATE_MIN).read_fpu(c);
    let hi = lit(GP_SLEW0_RATE_MAX).read_fpu(c);
    abi::set_fpr(c, 3, hi);
    abi::set_fpr(c, 1, lo);
    let d = (target - cur).abs() * scale;
    abi::set_fpr(c, 0, d);
    let above = lo.le(d);
    abi::set_fcc(c, above);
    let mut rate = lo;
    if above {
        c.cycles += 1;
        rate = d.min(hi);
    }
    abi::set_fpr(c, 2, rate);
    c.cycles += 5;
    c.g[V1][0] = rider.off(RIDER_MAIN_STATE).lw(c);
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(2));
    c.g[V0][0] = (c.g[V0][0] < 2) as u64;
    let mut slowed = c.g[V0][0] != 0;
    if !slowed {
        c.cycles += 3;
        c.g[V0][0] = 0xd;
        slowed = c.g[V1][0] == c.g[V0][0];
    }
    if slowed {
        c.cycles += 2;
        let k = lit(GP_SLEW0_STATE_FACTOR).read_fpu(c);
        abi::set_fpr(c, 0, k);
        rate = rate * k;
    }
    abi::set_fpr(c, 1, rate);
    c.cycles += 5;
    let dt = lit(GP_SLEW0_DT).read_fpu(c);
    rider.off(RIDER_SLEW0_TARGET).write_fpu(c, target);
    let per_tick = rate * dt;
    abi::set_fpr(c, 0, per_tick);
    rider.off(RIDER_SLEW0_RATE).write_fpu(c, per_tick);
    abi::ret(c);
}

pub(crate) mod oc230_tanf {}

pub(crate) mod oc230_cpu_rider {}

pub(crate) mod turn_around {

    /// `+0x120` orientation quaternion.
    pub const ROT: u32 = 0x120;

    /// `+0x1c0` world matrix row z (the up axis).
    pub const WORLD_UP: u32 = 0x1c0;

    /// `+0x1e0` velocity.
    pub const VEL: u32 = 0x1e0;

    /// `+0x214` current brake slew value.
    pub const BRAKE: u32 = 0x214;

    /// `+0x3a0` ground forward direction.
    pub const GROUND_FORWARD: u32 = 0x3a0;

    /// `gp-0x7b98`: how far backward (velocity along the ground forward
    /// axis) the rider must move before turning.
    pub const GP_BACKWARD_LIMIT: u32 = 0x7b98;
}

pub(crate) mod prewind {}

// ---------------------------------------------------------------------------
// Render-state stack helpers (2D render context, `*(gp - 0x854)`)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cPS2FogParticleMan_Render (0x2dbf98)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// PS2VisualEffectsMan_Render (0x2f0cd0)
// ---------------------------------------------------------------------------

pub(crate) const RIDER_BUILD_WORLD_MATRIX: Callee = Callee {
    addr: 0x0011_e098,
    f: ee::s00::Rider_BuildWorldMatrix,
};

pub(crate) const RIDER_TOGGLE_STANCE: Callee = Callee {
    addr: 0x0011_5168,
    f: ee::s00::Rider_ToggleStance,
};

/// `bool Rider_TurnAroundIfBackward(Rider* rider)` (0x114cc0): when the
/// rider is not braking and moves backward along the ground
/// (`vel · groundForward < -limit`), turn half way round the up axis (the
/// orientation becomes `(up, 0) ⊗ rot`, a 180° rotation), rebuild the world
/// matrix and switch stance. Returns whether it turned.
pub fn rider_turn_around_if_backward(c: &mut Cpu) {
    use turn_around::*;
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x70);
        c.mtc1(0, 2);
        frame.save(c, S0, 0x60);
        frame.save_ra(c, 0x50);
        let rider = c.g[A0][0];
        c.g[S0][0] = rider;
        let r = rider as u32;
        c.lwc1(0, r.wrapping_add(BRAKE));
        c.c_eq_s(0, 2);
        let not_braking = c.fcc();
        c.g[V0][0] = 0;
        if not_braking {
            c.cycles += 15;
            // f1 = vel · groundForward (VU0 dot product, w lane).
            let gp = c.g[GP][0] as u32;
            c.lwc1(0, gp.wrapping_sub(GP_BACKWARD_LIMIT));
            c.lqc2(3, r.wrapping_add(VEL));
            c.lqc2(5, r.wrapping_add(GROUND_FORWARD));
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.qmfc2(V0, 4);
            c.mtc1(V0, 1);
            c.neg_s(0, 0);
            c.c_lt_s(0, 1);
            if c.fcc() {
                // Not backward enough.
                c.g[V0][0] = 0;
            } else {
                c.cycles += 32;
                // The up axis as a pure quaternion (w = 0 from f2), built
                // through the stack as the original does.
                c.lq(V0, r.wrapping_add(WORLD_UP));
                c.g[A0][0] = rider;
                let s = sp(c);
                c.swc1(2, s.wrapping_add(0x1c));
                c.sq(V0, s.wrapping_add(0x30));
                c.lwc1(0, s.wrapping_add(0x30));
                c.lwc1(1, s.wrapping_add(0x34));
                c.lwc1(2, s.wrapping_add(0x38));
                for base in [0x10u32, 0x20] {
                    c.swc1(0, s.wrapping_add(base));
                    c.swc1(1, s.wrapping_add(base + 4));
                    c.swc1(2, s.wrapping_add(base + 8));
                }
                // rot = up ⊗ rot (VU0 quaternion product).
                c.lqc2(4, s.wrapping_add(0x10));
                c.lqc2(5, r.wrapping_add(ROT));
                c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().mula(0b1110, 4, Src::Bc(5, W));
                c.vu0().madda(0b1110, 5, Src::Bc(4, W));
                c.vu0().suba(0b0001, 7, Src::Bc(7, X));
                c.vu0().msuba(0b0001, 0, Src::Bc(7, Y));
                c.vu0().msub(0b0001, 8, 0, Src::Bc(7, Z));
                c.vu0().madd(0b1110, 8, 6, Src::Bc(0, W));
                c.sqc2(8, s.wrapping_add(0x40));
                c.lq(V0, s.wrapping_add(0x40));
                c.sq(V0, r.wrapping_add(ROT));
                c.sq(V0, s);
                RIDER_BUILD_WORLD_MATRIX.call(c, 0x0011_4d98)?;
                c.g[A0][0] = rider;
                RIDER_TOGGLE_STANCE.call(c, 0x0011_4da0)?;
                c.g[V0][0] = 1;
            }
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------- PS2VisualEffectsMan_Update

// --------------------------------------- ComputerActorRider_UpdateSpinPlan

// ---------------------------------------------------------------------------
// __ieee754_logf (0x40e550, newlib e_logf.c).

// ---------------------------------------------------------------------------
// ComputerActorRider_ThinkPrewind (0x10aa70, src/seg/seg_1218.cpp).

// ------------------------------------------------------------ PATH_Update

// ------------------------------------------------ Rider_TryEnterBoardPress

// --------------------------------------------------------- SNDMIDI_Service

/// `sx(a + b)` on the low words (`addu`).
#[inline(always)]
pub(crate) fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

// ---------------------------------------------------------------------------
// libpad.

pub(crate) mod get_object_slot32 {}

pub(crate) mod libm_wrap {
    use super::*;

    pub const GETREENT: Callee = Callee {
        addr: 0x0041_5fb8,
        f: ee::s15::__getreent,
    };
}

pub(crate) mod libpad {}

pub(crate) mod cruise {}

// ---------------------------------------------------------------------------
// ComputerActorRider_FindBoardPressMarker (0x10bbf8)

// ---------------------------------------------------------------------------
// EATimer_Rcnt1Handler (0x3e4db8)

/// EE timer 1 registers.
pub(crate) const T1_COUNT: u32 = 0x1000_0800;

pub(crate) const T1_MODE: u32 = 0x1000_0810;

pub(crate) const T1_COMP: u32 = 0x1000_0820;

/// T1_MODE: clear the compare interrupt flag (write 1).
pub(crate) const T1_MODE_EQUF: u64 = 0x400;

/// EATimer state: the 8 tick callbacks, tick counters, period (halfword)
/// and the "in callback" flag.
pub(crate) const EATIMER_CALLBACKS: u32 = 0x0045_0da8;

pub(crate) const EATIMER_TICKS: u32 = 0x0045_0dcc;

pub(crate) const EATIMER_TICKS2: u32 = 0x0045_0dd0;

pub(crate) const EATIMER_PERIOD: u32 = 0x0045_0de0;

pub(crate) const EATIMER_IN_CALLBACK: u32 = 0x0045_0de4;

// ---------------------------------------------------------------------- logf

// -------------------------------------- ComputerActorRider_CruiseChaseRider

// ---------------------------------------------------------------------------
// memcmp (0x415fc8)

/// `int memcmp(const void* a, const void* b, size_t n)` (0x415fc8): when
/// `n >= 16` and both pointers are 16-byte aligned, compare quadwords
/// (`lq`, `pxor`, fold the halves) while they match; the rest (or the
/// first differing quadword) byte by byte. Returns the difference of the
/// first differing bytes (unsigned), or 0.
pub fn memcmp(c: &mut Cpu) {
    const QUAD_LOOP: u32 = 0x0041_5fe0;
    const BYTE_LOOP: u32 = 0x0041_6030;
    c.cycles += 3;
    let short = c.g[A2][0] < 0x10;
    c.g[V0][0] = c.g[A0][0] | c.g[A1][0];
    'bytes: {
        if short {
            break 'bytes;
        }
        c.cycles += 3;
        c.g[V0][0] &= 0xf;
        if c.g[V0][0] != 0 {
            break 'bytes;
        }
        loop {
            c.cycles += 11;
            let a = r32(c, A0);
            let b = r32(c, A1);
            c.lq(3, a);
            c.g[A3][0] = (c.g[A2][0] < 0x20) as u64;
            c.lq(2, b);
            c.g[A0][0] = sx(a.wrapping_add(0x10));
            c.pxor(T0, V0, V1);
            c.g[V0][0] = sx(b.wrapping_add(0x10));
            c.pcpyud(T2, T0, A3);
            c.g[T1][0] = c.g[T2][0] | c.g[T0][0];
            if c.g[T1][0] != 0 {
                // A difference in this quadword: find it byte by byte.
                c.g[A0][0] = sx(r32(c, A0).wrapping_sub(0x10));
                break 'bytes;
            }
            c.g[A1][0] = c.g[V0][0];
            c.cycles += 2;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(0x10));
            if c.g[A3][0] != 0 {
                break 'bytes;
            }
            if event_due(c) {
                deliver_event_here(c, QUAD_LOOP);
            }
        }
    }
    c.cycles += 5;
    c.g[V0][0] = u64::MAX;
    c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
    if c.g[A2][0] != u64::MAX {
        c.cycles += 2;
        c.g[A3][0] = u64::MAX;
        loop {
            c.cycles += 4;
            let a = r32(c, A0);
            let b = r32(c, A1);
            c.g[V1][0] = Addr(a).lbu(c);
            c.g[V0][0] = Addr(b).lbu(c);
            c.g[A0][0] = sx(a.wrapping_add(1));
            if c.g[V1][0] != c.g[V0][0] {
                c.cycles += 2;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                ret(c);
                return;
            }
            c.cycles += 3;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
            c.g[A1][0] = sx(b.wrapping_add(1));
            if c.g[A2][0] == c.g[A3][0] {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, BYTE_LOOP);
            }
        }
    }
    c.cycles += 2;
    c.g[V0][0] = 0;
    ret(c);
}

pub(crate) mod sfile {}

pub(crate) mod sfile_callee {}

pub(crate) mod hud_panel {

    // 36.0
}

pub(crate) mod path_track {}

// ---------------------------------------------------------------------------
// Rider_ProbeRail (0x1086b8)

// ---------------------------------------------------------------------------
// RaceStateRace_Update (0x113db0)

// ---------------------------------------------------------------------------
// StreamFile_ConsumeBytes (0x3dfc48)

// ---------------------------------------------------------------------------
// 0x2f5148 WorldLightMan_LightInstanceCB

// ---------------------------------------------------------------------------
// StreamFile_ClassifyChunk (0x3dfe88, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// EA_ShellSortPairs (0x3e6328, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// ComputerActorRider_CruiseApproachJump (0x1009e0)

// ---------------------------------------------------------------------------
// ComputerActorRider_ThinkNaturalAir (0x10b590)

// ---------------------------------------------------------------------------
// RefPack_Decode (0x003b49d0)

/// `sx(a + b)` on the low words (`addu`/`addiu`).
#[inline]
pub(crate) fn refpack_addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// One RefPack byte copy loop: `do { *dst++ (t1) = *src++; } while (--v1
/// != end)` with `end` holding -1, an event check at `head` per byte.
#[inline]
pub(crate) fn refpack_copy(c: &mut Cpu, src: usize, end: usize, head: u32) {
    loop {
        c.cycles += 7;
        let b = Addr(r32(c, src)).lbu(c);
        c.g[V0][0] = b;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
        c.g[src][0] = refpack_addu(c.g[src][0], 1);
        Addr(r32(c, T1)).sb(c, b);
        let more = c.g[V1][0] != c.g[end][0];
        c.g[T1][0] = refpack_addu(c.g[T1][0], 1);
        if !more {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `int RefPack_Decode(u8* dst, const u8* src, int* consumed)`
/// (0x003b49d0): EA RefPack (QFS) decompression. The header gives the
/// unpacked size (3 or 4 big-endian bytes, after an optional compressed
/// size when flag 0x100 is set); then control bytes: `0xxxxxxx` (2-byte
/// form: 0-3 literals, a 3-10 byte match up to 1 KiB back), `10xxxxxx`
/// (3-byte form: 4-67 bytes up to 16 KiB back), `110xxxxx` (4-byte form:
/// 5-1028 bytes up to 128 KiB back), `111xxxxx` below 0xfc (4-112
/// literals), and 0xfc-0xff (0-3 literals, end). Returns the unpacked size
/// (0 for a null `src`) and stores the bytes read to `*consumed` if given.
/// Registers as compiled: t1 = dst, a3 = src, t0 = control byte, t7 =
/// size, t6 = -1.
pub fn refpack_decode(c: &mut Cpu) {
    c.cycles += 4;
    c.g[T1][0] = c.g[A0][0];
    c.g[A3][0] = c.g[A1][0];
    c.g[T7][0] = 0;
    if c.g[A1][0] != 0 {
        refpack_decode_stream(c);
    }
    c.cycles += 2;
    c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_sub(c.g[A1][0] as u32));
    if c.g[A2][0] != 0 {
        c.cycles += 1;
        let consumed = c.g[V0][0];
        Addr(r32(c, A2)).sw(c, consumed);
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[T7][0];
    abi::ret(c);
}

/// The header and the control-byte loop of [`refpack_decode`].
pub(crate) fn refpack_decode_stream(c: &mut Cpu) {
    // Header: 16-bit flags, an optional packed size, the unpacked size.
    c.cycles += 7;
    let src = r32(c, A1);
    let h0 = Addr(src).lbu(c);
    c.g[V0][0] = Addr(src).off(1).lbu(c);
    let flags = refpack_addu(h0 << 8, c.g[V0][0]);
    c.g[V1][0] = flags;
    c.g[A0][0] = flags & 0x8000;
    c.g[A3][0] = sx(src.wrapping_add(2));
    let four = c.g[A0][0] != 0;
    c.cycles += if four { 18 } else { 13 };
    c.g[V1][0] = flags & 0x100;
    c.g[V0][0] = sx(src.wrapping_add(if four { 6 } else { 5 }));
    if c.g[V1][0] != 0 {
        c.g[A3][0] = c.g[V0][0];
    }
    // t7 = big-endian size (v1/a0 alternate as the byte registers).
    let mut p = r32(c, A3);
    let mut size = Addr(p).lbu(c);
    p = p.wrapping_add(1);
    for (i, reg) in [V1, A0, V1].into_iter().enumerate() {
        if i == 2 && !four {
            break;
        }
        let b = Addr(p).lbu(c);
        c.g[reg][0] = b;
        c.g[V0][0] = sx((size as u32) << 8);
        p = p.wrapping_add(1);
        size = refpack_addu(c.g[V0][0], b);
    }
    c.g[T7][0] = size;
    c.g[A3][0] = sx(p);

    c.cycles += 4;
    c.g[T6][0] = u64::MAX;
    c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
    'stream: loop {
        c.cycles += 1;
        c.g[T0][0] = Addr(r32(c, A3)).lbu(c);
        loop {
            // t0 = control byte at a3; t2 = a3 + 1.
            c.cycles += 3;
            let ctl = c.g[T0][0];
            c.g[V0][0] = ctl & 0x80;
            c.g[A3][0] = c.g[T2][0];
            if ctl & 0x80 == 0 {
                // 0ooccrrr oooooooo: r literals, then c+3 bytes from o+1 back.
                c.cycles += 7;
                c.g[A0][0] = Addr(r32(c, A3)).lbu(c);
                c.g[V1][0] = ctl & 0x3;
                c.g[T3][0] = ctl & 0x1c;
                c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                c.g[T2][0] = ctl & 0x60;
                if c.g[V1][0] != c.g[T6][0] {
                    c.cycles += 3;
                    c.g[T0][0] = u64::MAX;
                    refpack_copy(c, A3, T0, 0x003b_4ac0);
                }
                c.cycles += 9;
                c.g[V0][0] = sx((c.g[T2][0] as u32) << 3);
                c.g[V1][0] = sx((c.g[T3][0] as u32) >> 2);
                c.g[V0][0] = !(c.g[A0][0] | c.g[V0][0]);
                c.g[A0][0] = refpack_addu(c.g[V0][0], c.g[T1][0]);
                c.g[V1][0] = refpack_addu(c.g[V1][0], 2);
                c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                c.g[T0][0] = u64::MAX;
                refpack_copy(c, A0, T0, 0x003b_4b00);
            } else {
                c.cycles += 3;
                c.g[V0][0] = ctl & 0x20;
                if ctl & 0x40 == 0 {
                    // 10cccccc rroooooo oooooooo: r literals, c+4 bytes.
                    c.cycles += 8;
                    c.g[A0][0] = Addr(r32(c, A3)).lbu(c);
                    c.g[T2][0] = ctl & 0x3f;
                    c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                    c.g[T3][0] = Addr(r32(c, A3)).lbu(c);
                    c.g[V1][0] = sx((c.g[A0][0] as u32) >> 6);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                    let none = c.g[V1][0] == c.g[T6][0];
                    c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                    if !none {
                        c.cycles += 2;
                        c.g[T0][0] = u64::MAX;
                        refpack_copy(c, A3, T0, 0x003b_4b58);
                    }
                    c.cycles += 9;
                    c.g[V0][0] = c.g[A0][0] & 0x3f;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 8);
                    c.g[V1][0] = refpack_addu(c.g[T2][0], 3);
                    c.g[V0][0] = !(c.g[T3][0] | c.g[V0][0]);
                    c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                    c.g[A0][0] = refpack_addu(c.g[V0][0], c.g[T1][0]);
                    c.g[T0][0] = u64::MAX;
                    refpack_copy(c, A0, T0, 0x003b_4b98);
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = ctl & 0x1f;
                    if ctl & 0x20 == 0 {
                        // 110occrr oooooooo oooooooo cccccccc.
                        c.cycles += 11;
                        c.g[A0][0] = Addr(r32(c, A3)).lbu(c);
                        c.g[V1][0] = ctl & 0x3;
                        c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                        c.g[T5][0] = ctl & 0xc;
                        c.g[T3][0] = Addr(r32(c, A3)).lbu(c);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                        c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                        c.g[T2][0] = ctl & 0x10;
                        c.g[T4][0] = Addr(r32(c, A3)).lbu(c);
                        let none = c.g[V1][0] == c.g[T6][0];
                        c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                        if !none {
                            c.cycles += 2;
                            c.g[T0][0] = u64::MAX;
                            refpack_copy(c, A3, T0, 0x003b_4bf8);
                        }
                        c.cycles += 13;
                        c.g[V0][0] = (c.g[T2][0] != 0) as u64;
                        c.g[A0][0] = sx((c.g[A0][0] as u32) << 8);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                        c.g[V1][0] = sx((c.g[T5][0] as u32) << 6);
                        c.g[V0][0] = refpack_addu(c.g[V0][0], c.g[A0][0]);
                        c.g[V1][0] = refpack_addu(c.g[V1][0], c.g[T4][0]);
                        c.g[V0][0] = !(c.g[T3][0] | c.g[V0][0]);
                        c.g[A0][0] = refpack_addu(c.g[V0][0], c.g[T1][0]);
                        c.g[V1][0] = refpack_addu(c.g[V1][0], 4);
                        c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                        c.g[T0][0] = u64::MAX;
                        refpack_copy(c, A0, T0, 0x003b_4c48);
                    } else {
                        // 111rrrrr: (r+1)*4 literals, or the end code.
                        c.cycles += 5;
                        c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V1][0] = refpack_addu(c.g[A0][0], 4);
                        let literals = c.g[V1][0] < 0x71;
                        c.g[V0][0] = literals as u64;
                        c.g[V1][0] = refpack_addu(c.g[A0][0], 3);
                        if !literals {
                            break 'stream;
                        }
                        c.cycles += 2;
                        let none = c.g[V1][0] == c.g[T6][0];
                        c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                        if !none {
                            c.cycles += 2;
                            c.g[A0][0] = u64::MAX;
                            refpack_copy(c, A3, A0, 0x003b_4c90);
                            c.cycles += 2;
                            c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x003b_4a88);
                        }
                        continue 'stream;
                    }
                }
            }
            // After a match: the next control byte.
            c.cycles += 2;
            c.g[T0][0] = Addr(r32(c, A3)).lbu(c);
            if event_due(c) {
                deliver_event_here(c, 0x003b_4a8c);
            }
        }
    }
    // End code: 0-3 trailing literals.
    c.cycles += 4;
    c.g[V1][0] = c.g[T0][0] & 0x3;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
    if c.g[V1][0] != c.g[T6][0] {
        c.cycles += 3;
        c.g[A0][0] = u64::MAX;
        refpack_copy(c, A3, A0, 0x003b_4cd0);
    }
}

// ---------------------------------------------------------------------------
// WorldObjFactory_Object (0x2fc0d0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// StreamFile_ParseChunks (0x3dfed0, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// WScriptFn_AddUVScrollModifier (0x2fe2c0, seg_1FBE38.cpp)

// ---------------------------------------------------------------------------
// StreamFile_StartNextRequest (0x3e0270, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// libpad_SendActDma (0x3ff390)

// ---------------------------------------------------------------------------
// scePadSetActDirect (0x400190)

// ---------------------------------------------------------------------------
// Rider_ResetGrindOrientation (0x115640, seg/seg_14B10.cpp)

// ---------------------------------------------------------------------------
// StreamFile_OnRead (0x3e0170, ealib/seg_2DCAE8.c)

pub(crate) mod impact {

    /// Last impact normal and the accumulated impact strength.
    #[cfg(test)]
    pub const IMPULSE: u32 = 0x3e0;

    #[cfg(test)]
    pub const IMPACT_ACCUM: u32 = 0x3f0;

    #[cfg(test)]
    pub const INFO_NORMAL: u32 = 0x20;

    // 0.8

    // 416.532

    // 833.338

    // 0.2

    // 1.4

    // 1388.88

    // 2083.23
}

pub(crate) mod bow_rider {

    /// `+0x1e0 mVelocity`.
    #[cfg(test)]
    pub const VEL: u32 = 0x1e0;

    /// `+0x3f4 mImpactAccum2`: slow wall hits accumulate here.
    #[cfg(test)]
    pub const IMPACT_ACCUM: u32 = 0x3f4;

    /// `+0x784 mRiderAnim`, `+0x788 mAirPredictor`, `+0x790 mMetrix`.
    #[cfg(test)]
    pub const ANIM: u32 = 0x784;
}

pub(crate) mod bow_iface {}

pub(crate) mod bow_hit {

    #[cfg(test)]
    pub const NORMAL_Z: u32 = 0x18;
}

pub(crate) mod bow_obj {}

pub(crate) mod bow_lit {

    /// 833.3: below this speed a hit adds to the impact accumulator.
    #[cfg(test)]
    pub const SLOW_SPEED: u32 = 0x7f24;

    /// 0.2: the floor of the normal's z in the accumulator.
    #[cfg(test)]
    pub const MIN_NORMAL_Z: u32 = 0x7f20;
}

pub(crate) mod bow_callee {}

pub(crate) mod bow_table {}

/// `reg + off` (32-bit address).
#[inline(always)]
#[cfg(test)]
pub(crate) fn impact_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// The compiler's inline VU0 dot product: vf4.x = vf3 . vf(other) (x, y, z
/// and w; vf6.x = 1).
#[cfg(test)]
pub(crate) fn impact_dot(c: &mut Cpu, other: u8) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(other));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `impactAccum (+0x3f0) += 1 - max(info.normal . impulse, 0)` (21 cycles;
/// s1 = rider, s3 = info; leaves v1 = -1).
///
/// Tick rate: the wall-contact path calls `Rider_HandleImpact` on every tick
/// the rider pushes into a wall, and `Rider_UpdateImpacts` decays this
/// accumulator per tick (`tick::PER_TICK`, 0.956 converted as a decay) and
/// resets the rider to the path above 4.5: the reset is the "stuck against a
/// wall" detector. The gain is therefore a per-tick amount and is scaled by
/// `60 / rate` off 60 Hz (same time to the reset at every rate); at 60 the
/// original's `add.s` is kept bit for bit.
#[cfg(test)]
pub(crate) fn impact_accumulate(c: &mut Cpu) {
    use impact::*;
    c.cycles += 21;
    c.mtc1(0, 3);
    c.lqc2(3, impact_at(c, S3, INFO_NORMAL));
    c.lqc2(5, impact_at(c, S1, IMPULSE));
    impact_dot(c, 5);
    c.qmfc2(V0, 4);
    c.mtc1(V0, 1);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 2);
    c.g[V1][0] = u64::MAX;
    c.max_s(1, 1, 3);
    c.lwc1(0, impact_at(c, S1, IMPACT_ACCUM));
    c.sub_s(2, 2, 1);
    if crate::tick::rate(c) != 60 {
        crate::game::ai::rider::per_tick_60(c, 2);
    }
    c.add_s(0, 0, 2);
    c.swc1(0, impact_at(c, S1, IMPACT_ACCUM));
}

#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_f(c: &Cpu, n: usize) -> FpuF32 {
    FpuF32(c.f[n])
}

#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_set_f(c: &mut Cpu, n: usize, v: FpuF32) {
    abi::set_fpr(c, n, v)
}

/// A gp-relative `.lit4` constant.
#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_lit(c: &mut Cpu, neg_off: u32) -> FpuF32 {
    let gp = r32(c, GP);
    Addr(gp.wrapping_sub(neg_off)).read_fpu(c)
}

/// The original's dot macro: `vf4.x = vf[a] . vf[b]` over all four lanes
/// (`vf6.x = 1`, `ACC = x + y`, `+ z`, `+ w`).
#[cfg(test)]
pub(crate) fn bow_dot4(c: &mut Cpu, a: u8, b: u8) {
    let v = c.vu0();
    v.add(0b1000, 6, 0, Src::Bc(0, W));
    v.mul(0b1111, 4, a, Src::Vec(b));
    v.adda(0b1000, 4, Src::Bc(4, Y));
    v.madda(0b1000, 6, Src::Bc(4, Z));
    v.madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// The length of `vf3` into `v{reg}` (`sqrt` of the dot, read back as Q).
#[cfg(test)]
pub(crate) fn bow_length3(c: &mut Cpu, reg: usize) {
    bow_dot4(c, 3, 3);
    let v = c.vu0();
    v.sqrt(4, 0);
    v.waitq();
    c.cfc2(reg, 22);
}

/// Slow hits (main state 1, or 2 with the handler in mode 1) add
/// `(2.5 - facing) * max(n.z, 0.2)` to the impact accumulator when the
/// rider is slower than 833. Leaves a0 = the animation.
///
/// Tick rate: like [`impact_accumulate`], the gain is per wall-contact tick
/// (`Rider_UpdateImpacts` decays +0x3f4 per tick, 0.978 in
/// `tick::PER_TICK`, and resets the rider above 5), so off 60 Hz it is scaled
/// by `60 / rate`; at 60 it is the original sum.
#[cfg(test)]
pub(crate) fn bow_accumulate_impact(c: &mut Cpu) {
    c.cycles += 15;
    let limit = bow_lit(c, bow_lit::SLOW_SPEED);
    bow_set_f(c, 0, limit);
    let rider = r32(c, S2);
    c.lqc2(3, rider.wrapping_add(bow_rider::VEL));
    bow_length3(c, V0);
    c.mtc1(V0, 1);
    let speed = bow_f(c, 1);
    let slow = abi::c_lt_s(c, speed, limit);
    let accum = rider.wrapping_add(bow_rider::IMPACT_ACCUM);
    c.g[V0][0] = sx(accum);
    if slow {
        c.cycles += 8;
        let hit = r32(c, S1);
        let nz = Addr(hit.wrapping_add(bow_hit::NORMAL_Z)).read_fpu(c);
        bow_set_f(c, 2, nz);
        let floor = bow_lit(c, bow_lit::MIN_NORMAL_Z);
        bow_set_f(c, 3, floor);
        c.g[AT][0] = 0x4020_0000;
        let steep = floor.le(nz);
        abi::set_fcc(c, steep);
        let old = Addr(accum).read_fpu(c);
        bow_set_f(c, 1, old);
        let weight = FpuF32(0x4020_0000) - bow_f(c, 22);
        let add = if steep {
            c.cycles += 2;
            weight * nz
        } else {
            c.cycles += 1;
            weight * floor
        };
        c.cycles += 2;
        let add = if crate::tick::rate(c) != 60 {
            crate::game::ai::rider::rate_step_60(c, add)
        } else {
            add
        };
        let sum = old + add;
        bow_set_f(c, 0, sum);
        Addr(accum).write_fpu(c, sum);
    }
    c.cycles += 1;
    c.g[A0][0] = Addr(rider.wrapping_add(bow_rider::ANIM)).lw(c);
}

pub(crate) mod sample_part_xf {}

pub(crate) mod set_self_object {}

pub(crate) mod deflect_along_wall {}

pub(crate) mod sfqr {}

pub(crate) mod capat {}

// ---------------------------------------------------------------------------
// WorldObjFactory_AddDynamicParticleData (0x2fee98).

// ---------------------------------------------------------------------------
// RefPack_Unpack (0x3b4740).

// ---------------------------------------------------------------------------
// log (0x40d610), newlib's `w_log.c` wrapper (soft-float doubles in a0/v0).

// ---------------------------------------------------------------------------
// WorldObjFactory_AnimObject (0x2fbcb8)

// ---------------------------------------------------------------------------
// WScriptFn_PlayObjectSound (0x2fff00)

// ---------------------------------------------------------------------------
// WScriptFn_MakeDeadNode (0x2fc420)

// ---------------------------------------------------------------------------
// StreamFile_AllocRequest (0x3dfcd8)

// ---------------------------------------------------------------------------
// StreamFile_FreeRequest (0x3dfe18)

// ---------------------------------------------------------------------------
// ComputerActorRider_RollSkipTricks (0x10c1d0)

// ---------------------------------------------------------------------------
// WScriptFn_ParticleControl (0x302490)

// ---------------------------------------------------------------------------
// ComputerActorRider_RollFittedTrick (0x10c320)

// ComputerActorRider_RollRandomTrick (0x10c3b8)

// ---------------------------------------------------------------------------
// StreamFile_EnqueueRequest (0x3dfd58)

// ---------------------------------------------------------------------------
// WScriptFn_StartObjectLoop (0x3000a8)

// ---------------------------------------------------------------------------
// isnan (0x40f840)

/// `int isnan(double x)` (0x40f840): the libc test, `(hx & 0x7fffffff) |
/// (lx | -lx) >> 31 > 0x7ff00000`, with `hx`/`lx` the two halves of `a0`
/// (the double is passed in one 64-bit GPR).
pub fn isnan(c: &mut Cpu) {
    c.cycles += 14;
    c.g[V0][0] = c.g[A0][0] << 32;
    c.g[V0][0] = ((c.g[V0][0] as i64) >> 32) as u64; // lx
    c.g[A0][0] = ((c.g[A0][0] as i64) >> 32) as u64; // hx
    c.g[V1][0] = 0x7fff_0000;
    c.g[A1][0] = sx(0u32.wrapping_sub(c.g[V0][0] as u32));
    c.g[V1][0] |= 0xffff;
    c.g[V0][0] |= c.g[A1][0];
    c.g[A0][0] &= c.g[V1][0];
    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 31);
    c.g[V1][0] = 0x7ff0_0000;
    c.g[A0][0] |= c.g[V0][0];
    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
    c.g[V0][0] = sx((c.g[A0][0] as u32) >> 31);
    ret(c);
}

// --------------------------------------------------------------- frame_dummy

// ---------------------------------------------------------------------------
// qsort (0x418ef8)
// ---------------------------------------------------------------------------

// Frame slots of `qsort` (offsets from `sp`, frame 0xf0).

// ---------------------------------------------------------------------------
// HUFF_pack (0x002c9a48)

/// Entry and the ten loop heads of `HUFF_pack`: the resume addresses after an
/// unwind at a back edge.
mod pack {}

// ---------------------------------------------------------------------------
// HUFF_about (0x2c8348)

// ---------------------------------------------------------------------------
// HUFF_GetBigEndian (0x2c8468)

// ---------------------------------------------------------------------------
// HUFF_is (0x2c84a0)

// ---------------------------------------------------------------------------
// HUFF_size (0x2c8550)

// ---------------------------------------------------------------------------
// HUFF_decode (0x2c85a0)

// ---------------------------------------------------------------------------
// HUFF_DeltaEncode (0x2c85c0)

// ---------------------------------------------------------------------------
// HUFF_writebits (0x2c8600)

// ---------------------------------------------------------------------------
// HUFF_treechase (0x2c86f8)

// ---------------------------------------------------------------------------
// HUFF_maketree (0x2c8770)

// ---------------------------------------------------------------------------
// HUFF_minrep (0x2c8970)

// ---------------------------------------------------------------------------
// HUFF_writenum (0x2c8a78)

// ---------------------------------------------------------------------------
// HUFF_writeexp (0x2c8c30)

// ---------------------------------------------------------------------------
// HUFF_writecode (0x2c8ca8)

// ---------------------------------------------------------------------------
// HUFF_InitNumTables (0x2c8cf8)

// ---------------------------------------------------------------------------
// HUFF_EncodeBlock (0x2c9f60)

// ---------------------------------------------------------------------------
// HUFF_encode (0x2ca100)

// ---------------------------------------------------------------------------
// 0x003b49b0 RefPack_GetUnpackedSize

// ---------------------------------------------------------------------------
// 0x003b4d00 RefPack_GetSizes

/// `fseek` epilogue: restore the 0x100 frame and return.
pub(crate) fn finish_fseek(c: &mut Cpu) {
    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x80));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
    c.pc = ra;
}

/// `fseek` validation-fail tail (generated 0x417170 + epilogue): errno `v1`
/// already in place, `v0 = -1` already set. Stores errno and finishes.
pub(crate) fn fseek_fail(c: &mut Cpu) {
    c.cycles += 2;
    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
    c.cycles += 11;
    finish_fseek(c);
}

/// `fseek` flush-and-fail tail: flush, and fail unless the flush itself
/// failed (0x4173a4); otherwise retry the seek at the target position.
pub(crate) fn fail_flushed(c: &mut Cpu) -> call::Flow {
    c.cycles += 4;
    c.g[RA][0] = sx(0x0041_73ac);
    c.g[A0][0] = c.g[S0][0];
    callee::FFLUSH.call(c, 0x0041_73ac)?;
    let flush_failed = c.g[V0][0] != 0u64;
    c.g[V0][0] = 0xffffffffffffffff;
    if flush_failed {
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    c.cycles += 7;
    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
    c.g[A1][0] = c.g[S6][0];
    let seek = c.g[S5][0] as u32;
    c.g[RA][0] = sx(0x0041_73c4);
    c.g[A2][0] = c.g[S4][0];
    call::call_ptr(c, seek, 0x0041_73c4)?;
    c.g[V1][0] = 0xffffffffffffffff;
    let seek_failed = c.g[V0][0] == c.g[V1][0];
    c.g[V0][0] = 0u64;
    if seek_failed {
        // The retry seek failed: back to the pre-seek check (fails).
        if back_edge_unwinds(c, 0x0041_7100) {
            return Ok(());
        }
        c.cycles += 2;
        c.g[V0][0] = 0xffffffffffffffff;
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    c.cycles += 6;
    c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
    c.g[V1][0] &= 0xffdf;
    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
    c.sw(c.g[S0][0] as u32, c.g[A0][0]);
    c.cycles += 11;
    finish_fseek(c);
    Ok(())
}

/// `fseek` positioned tail (0x417178 on): with the target position in
/// `S6`/`S2` and `S7` saying whether it is known, settle buffering and
/// call the seek cookie. Shared by the `SEEK_CUR` path (which computes
/// the target above) and the 0/2 paths (which jump here directly).
pub(crate) fn fseek_positioned(c: &mut Cpu) -> call::Flow {
    c.cycles += 2;
    if c.g[A2][0] == 0 {
        c.cycles += 3;
        c.g[RA][0] = sx(0x0041_7188);
        c.g[A0][0] = c.g[S0][0];
        callee::SMAKEBUF.call(c, 0x0041_7188)?;
        c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    } else {
        c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    }
    c.cycles += 3;
    c.g[V0][0] = c.g[V1][0] & 0x81a;
    c.g[V0][0] = c.g[V1][0] & 0x400;
    if c.g[V1][0] & 0x81a != 0 {
        fail_flushed(c)?;
        return Ok(());
    }
    c.cycles += 2;
    let no_opt = c.g[V0][0] == 0u64;
    // Delay slot of the check: gen sets `V0` on both paths.
    c.g[V0][0] = 0x410000;
    if no_opt {
        c.cycles += 3;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7a30));
        // Set on the regular-file arm below: gen `0x4171ec`
        // continues at `0x4171fc`, past the flush tail.
        let mut regular = false;
        if c.g[S5][0] == c.g[V0][0] {
            c.cycles += 3;
            c.g[A1][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0xe));
            c.g[A0][0] = c.g[S1][0];
            if (c.g[A1][0] as i64) < 0 {
                c.cycles += 1;
                c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            } else {
                c.cycles += 4;
                c.g[RA][0] = sx(0x0041_71c0);
                c.g[A2][0] = c.g[SP][0];
                callee::FSTAT_R.call(c, 0x0041_71c0)?;
                if c.g[V0][0] == 0 {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = 0x8000;
                    c.g[V0][0] &= 0xf000;
                    if c.g[V0][0] != c.g[V1][0] {
                        c.cycles += 1;
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    } else {
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                        c.cycles += 4;
                        c.g[V1][0] = 0x400;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), c.g[V1][0]);
                        c.g[V0][0] |= 0x400;
                        c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                        regular = true;
                    }
                } else {
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                }
            }
            if !regular {
                c.cycles += 3;
                c.g[V0][0] |= 0x800;
                c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                fail_flushed(c)?;
                return Ok(());
            }
        }
        if !regular {
            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            c.cycles += 3;
            c.g[V0][0] |= 0x800;
            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            fail_flushed(c)?;
            return Ok(());
        }
    }
    c.cycles += 2;
    if c.g[S4][0] == 0 {
        c.cycles += 2;
        c.g[S3][0] = c.g[S6][0];
    } else {
        c.cycles += 5;
        c.g[A0][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x0041_7218);
        c.g[A2][0] = c.g[SP][0];
        // Gen `0x4171fc` sets the fd in the delay slot of its branch.
        c.g[A1][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0xe));
        callee::FSTAT_R.call(c, 0x0041_7218)?;
        // Gen tests the call result first; the `ld` is a delay slot.
        let fstat_failed = c.g[V0][0] != 0u64;
        c.g[V0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        if fstat_failed {
            fail_flushed(c)?;
            return Ok(());
        }
        c.cycles += 1;
        c.g[S3][0] = c.g[V0][0].wrapping_add(c.g[S6][0]);
    }
    // `0x417224`: a known (`S7 != 0`) or freshly computed seek target.
    // `refill_delta` selects the `0x417284` refill-delta block below over
    // the `0x4172b4` unget-word block; gen charges `+11`/`+7` there.
    c.cycles += 2;
    let mut refill_delta = false;
    if c.g[S7][0] == 0 {
        c.cycles += 4;
        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[V0][0] &= 0x1000;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            c.g[S2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
        } else {
            c.cycles += 7;
            c.g[A1][0] = 0u64;
            let seek = c.g[S5][0] as u32;
            c.g[RA][0] = sx(0x0041_7250);
            c.g[A2][0] = 0x1;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
            call::call_ptr(c, seek, 0x0041_7250)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[S2][0] == c.g[V0][0] {
                fail_flushed(c)?;
                return Ok(());
            }
        }
        c.cycles += 4;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
        c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
        if c.g[V1][0] == 0 {
            // No unget word: gen `0x4172b0` (+1) then `0x4172b4`.
            c.cycles += 1;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        } else {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
            c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
            // `0x41727c`.
            c.cycles += 2;
            if c.g[V0][0] != 0 {
                refill_delta = true;
            } else {
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            }
        }
    } else {
        // Known target: gen rejoins at `0x41727c` with no extra edge.
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
        c.cycles += 2;
        if c.g[V0][0] == 0 {
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        } else {
            refill_delta = true;
        }
    }
    if refill_delta {
        c.cycles += 11;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[A2][0] = c.g[V0][0];
        c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
        c.g[V0][0] = c.g[S1][0] << 32;
        c.g[S2][0] = c.g[S2][0].wrapping_add(c.g[A1][0]);
        c.g[V0][0] >>= 32;
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    } else {
        c.cycles += 7;
        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[A2][0] = c.g[V1][0];
        c.g[S1][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
        c.g[V0][0] = c.g[S1][0] << 32;
        c.g[V0][0] >>= 32;
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
    }
    c.cycles += 5;
    c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
    c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[V0][0] = c.g[V1][0] & 0x2000;
    if c.g[V0][0] == 0 {
        c.cycles += 3;
        if (c.g[S3][0] as i64) >= (c.g[S2][0] as i64) {
            c.cycles += 6;
            c.g[V0][0] = c.g[S1][0] << 32;
            c.g[V0][0] >>= 32;
            c.g[V0][0] = c.g[S2][0].wrapping_add(c.g[V0][0]);
            c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] != 0 {
                c.cycles += 8;
                c.g[V1][0] &= 0xffdf;
                c.g[V0][0] = c.g[S3][0].wrapping_sub(c.g[S2][0]);
                c.g[V0][0] = c.g[V0][0] << 32;
                c.g[V0][0] = ((c.g[V0][0] as i64) >> 32) as u64;
                c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[A0][0]);
                c.cycles += 1;
                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                c.cycles += 2;
                c.g[V0][0] = 0u64;
                c.cycles += 11;
                finish_fseek(c);
                return Ok(());
            }
            // `0x417328`: only the `S3 >= S2` way down charges `+1` here.
            c.cycles += 1;
        }
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4c));
    } else {
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4c));
    }
    c.cycles += 9;
    c.g[A2][0] = 0u64;
    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[V0][0] as u32));
    c.g[S2][0] = c.g[V0][0] & c.g[S3][0];
    let seek = c.g[S5][0] as u32;
    c.g[RA][0] = sx(0x0041_7344);
    c.g[A1][0] = c.g[S2][0];
    call::call_ptr(c, seek, 0x0041_7344)?;
    c.g[V1][0] = 0xffffffffffffffff;
    // Gen tests the cookie result first; the `S3 - S2` is a delay slot.
    let seek_failed = c.g[V0][0] == c.g[V1][0];
    c.g[V0][0] = c.g[S3][0].wrapping_sub(c.g[S2][0]);
    if seek_failed {
        fail_flushed(c)?;
        return Ok(());
    }
    c.cycles += 7;
    c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[S1][0] = c.g[V0][0] << 32;
    c.g[S1][0] = ((c.g[S1][0] as i64) >> 32) as u64;
    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
    c.g[V1][0] &= 0xffdf;
    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
    if c.g[S1][0] == 0 {
        c.cycles += 2;
        c.g[V0][0] = 0u64;
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    c.cycles += 4;
    c.g[RA][0] = sx(0x0041_7374);
    c.g[A0][0] = c.g[S0][0];
    callee::SREFILL.call(c, 0x0041_7374)?;
    if c.g[V0][0] != 0 {
        fail_flushed(c)?;
        return Ok(());
    }
    c.cycles += 4;
    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
    c.g[V0][0] = (c.g[V1][0] < c.g[S1][0]) as u64;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[S1][0] as u32));
    if c.g[V0][0] == 0 {
        c.cycles += 3;
        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S1][0] as u32));
        c.cycles += 1;
        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        c.cycles += 2;
        c.g[V0][0] = 0u64;
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    fail_flushed(c)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Kernel syscall stubs: each sets its code in `v1` and traps (return address
// `ret`, trap at `ret - 4`), then a due-event check and `jr ra`.

/// Native resume of `sce_fs_rcv_intr_handler` (converted from the `entries` body): any entry
/// other than 0x00427590, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// Native resume of `sce_mc_init` (converted from the `generated` body): any entry
/// other than 0x00409940, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// Small RPC reply callbacks and login steps.

// ---------------------------------------------------------------------------
// add_fdes

// ---------------------------------------------------------------------------
// extract_cie_info

// ---------------------------------------------------------------------------
// execute_cfa_insn

// ---------------------------------------------------------------------------
// matherr

/// `int matherr(struct exception *e)` (0x40f878): compare `e->arg1` against
/// 0 (the SVID hook, which never handles anything) and return 0.
pub fn matherr(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[A0][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x8));
        c.g[A1][0] = c.g[A0][0];
        callee::CMPDF2.call(c, 0x0040_f88c)?;
        frame.restore_ra(c, 0);
        c.g[V0][0] = 0;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// fmodf

// ---------------------------------------------------------------------------
// fmodf_domain

/// Floor's `+11` result-combine tail (break 'b_41eefc): fold the rounded
/// halves back into `a1`/`s3`.
pub(crate) fn floor_combine(c: &mut Cpu) {
    c.cycles += 11;
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    c.g[V1][0] >>= 32;
    c.g[A0][0] = c.g[S0][0] << 32;
    c.g[S3][0] &= c.g[V1][0];
    c.g[V0][0] = c.g[S2][0] << 32;
    c.g[S3][0] |= c.g[A0][0];
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    c.g[V1][0] <<= 32;
    c.g[V0][0] >>= 32;
    c.g[S3][0] &= c.g[V1][0];
    c.g[A1][0] = c.g[S3][0] | c.g[V0][0];
}

/// Floor's 'b_41ef28 exit: the masked fraction is zero, return `a1`.
pub(crate) fn floor_join_28(c: &mut Cpu) {
    c.cycles += 1;
    c.g[V0][0] = c.g[A1][0];
}

/// Floor's 'b_41ef2c exit: reload the saved high half.
pub(crate) fn floor_join_2c(c: &mut Cpu, frame: Frame) {
    c.cycles += 1;
    frame.restore(c, S0, 0x50);
}

/// Floor's small-exponent mask (`0 <= s1 < 20` and `20 <= s1 < 52`
/// share this shape with different constants): when the fraction bits
/// are all clear the value is integral; otherwise nudge across the
/// boundary and re-check.
pub(crate) fn floor_mask_small(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V0][0] |= 0xffff;
    c.g[S4][0] = sx(((c.g[V0][0] as u32) as i32 >> ((c.g[S1][0] as u32) & 31)) as u32);
    c.g[V1][0] = c.g[S0][0] & c.g[S4][0];
    c.g[V1][0] |= c.g[S2][0];
    c.g[A0][0] = c.g[A1][0];
    if c.g[V1][0] == 0 {
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 8;
    c.g[V0][0] = 0x4a0000;
    c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x5808));
    callee::ADDDF3.call(c, 0x0041_ee24)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0041_ee30)?;
    if (c.g[V0][0] as i64) <= 0 {
        floor_combine(c);
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 2;
    let s0_nonneg = (c.g[S0][0] as i64) >= 0;
    c.g[V0][0] = !(0u64 | c.g[S4][0]);
    if !s0_nonneg {
        c.cycles += 4;
        c.g[V0][0] = 0x100000;
        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> ((c.g[S1][0] as u32) & 31)) as u32);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[V0][0] = !(0u64 | c.g[S4][0]);
    }
    c.cycles += 3;
    c.g[S2][0] = 0;
    c.g[S0][0] &= c.g[V0][0];
    floor_combine(c);
    floor_join_28(c);
    floor_join_2c(c, frame);
    Ok(())
}

/// Floor's large-exponent mask (`52 > s1 >= 20`): same shape as
/// [`floor_mask_small`] with the wider mask.
pub(crate) fn floor_mask_large(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V0][0] = 0xffff_ffff_ffff_0000;
    c.g[V0][0] |= 0xffff;
    c.g[S4][0] = sx((c.g[V0][0] as u32) >> ((c.g[A0][0] as u32) & 31));
    c.g[V1][0] = c.g[S2][0] & c.g[S4][0];
    c.g[A0][0] = c.g[A1][0];
    if c.g[V1][0] == 0 {
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 8;
    c.g[V0][0] = 0x4a0000;
    c.g[RA][0] = sx(0x0041_eea8);
    c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x5808));
    callee::ADDDF3.call(c, 0x0041_eea8)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0041_eeb4)?;
    if (c.g[V0][0] as i64) <= 0 {
        floor_combine(c);
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 2;
    let s0_nonneg = (c.g[S0][0] as i64) >= 0;
    c.g[V0][0] = !(0u64 | c.g[S4][0]);
    if !s0_nonneg {
        c.cycles += 3;
        c.g[V0][0] = 0x14;
        let s1_not_20 = c.g[S1][0] != c.g[V0][0];
        c.g[V0][0] = 0x34;
        if s1_not_20 {
            c.cycles += 7;
            c.g[V1][0] = 1;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S1][0] as u32));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << ((c.g[V0][0] as u32) & 31));
            c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = (c.g[V1][0] < c.g[S2][0]) as u64;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[S2][0] = c.g[V1][0];
        } else {
            c.cycles += 2;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
        }
        c.cycles += 1;
        c.g[V0][0] = !(0u64 | c.g[S4][0]);
    }
    c.cycles += 1;
    c.g[S2][0] &= c.g[V0][0];
    floor_combine(c);
    floor_join_28(c);
    floor_join_2c(c, frame);
    Ok(())
}

// ---------------------------------------------------------------------------
// floor

/// `double floor(double x)` (0x41ed60): round toward negative infinity by
/// masking the fraction bits the unbiased exponent leaves, nudging across
/// the integer boundary with `__adddf3` when the masked fraction is
/// nonzero.
pub fn floor(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x60);
        c.g[A1][0] = c.g[A0][0];
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        frame.save(c, S3, 0x20);
        frame.save(c, S4, 0x10);
        c.g[V0][0] = c.g[A1][0];
        c.g[S2][0] = c.g[V0][0] << 32;
        c.g[S2][0] = ((c.g[S2][0] as i64) >> 32) as u64;
        c.g[S0][0] = ((c.g[V0][0] as i64) >> 32) as u64;
        c.g[V1][0] = sx(((c.g[S0][0] as u32) as i32 >> 20) as u32);
        c.g[V1][0] &= 0x7ff;
        c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x3ff));
        c.g[V0][0] = ((c.g[S1][0] as i64) < 20) as u64;
        let large = c.g[V0][0] == 0;
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if large {
            // Large exponent: integral unless the exponent is huge.
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S1][0] as i64) < 52) as u64;
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x413));
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[V0][0] = 0x400;
                let keep = c.g[S1][0] != c.g[V0][0];
                c.g[V0][0] = c.g[A1][0];
                if keep {
                    floor_join_2c(c, frame);
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0041_ee7c);
                    c.g[A0][0] = c.g[A1][0];
                    callee::ADDDF3.call(c, 0x0041_ee7c)?;
                    frame.restore(c, S0, 0x50);
                }
            } else {
                floor_mask_large(c, frame)?;
            }
        } else {
            c.cycles += 2;
            let s1_nonneg = (c.g[S1][0] as i64) >= 0;
            c.g[V0][0] = 0xf0000;
            if s1_nonneg {
                floor_mask_small(c, frame)?;
            } else {
                c.cycles += 8;
                c.g[V0][0] = 0x4a0000;
                c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x5808));
                callee::ADDDF3.call(c, 0x0041_edb8)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                callee::CMPDF2.call(c, 0x0041_edc4)?;
                if (c.g[V0][0] as i64) <= 0 {
                    floor_combine(c);
                    floor_join_28(c);
                    floor_join_2c(c, frame);
                } else if (c.g[S0][0] as i64) < 0 {
                    c.cycles += 2;
                    c.g[V0][0] = 0x7fff0000;
                    c.cycles += 5;
                    c.g[V0][0] |= 0xffff;
                    c.g[V0][0] = c.g[S0][0] & c.g[V0][0];
                    c.g[V0][0] |= c.g[S2][0];
                    if c.g[V0][0] == 0 {
                        floor_combine(c);
                        floor_join_28(c);
                        floor_join_2c(c, frame);
                    } else {
                        c.cycles += 3;
                        c.g[S0][0] = 0xffff_ffff_bff0_0000;
                        c.g[S2][0] = 0;
                        floor_combine(c);
                        floor_join_28(c);
                        floor_join_2c(c, frame);
                    }
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = 0x7fff0000;
                    c.cycles += 3;
                    c.g[S2][0] = 0;
                    c.g[S0][0] = 0;
                    floor_combine(c);
                    floor_join_28(c);
                    floor_join_2c(c, frame);
                }
            }
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// scalbnf

// ---------------------------------------------------------------------------
// scalbnf

/// `float scalbnf(float x, int n)` (0x40f9f8): `x * 2^n` by direct
/// exponent surgery (subnormal inputs normalized first; overflow and
/// underflow saturate through the wide-mul paths).
pub fn scalbnf(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        c.mfc1(5, 12);
        frame.save_ra(c, 0);
        c.g[A2][0] = c.g[A1][0];
        c.g[A3][0] = 0x7f80_0000;
        c.g[V0][0] = c.g[A2][0] & c.g[A3][0];
        c.g[V1][0] = sx(((c.g[V0][0] as u32) as i32 >> 23) as u32);
        let exp_nonzero = c.g[V1][0] != 0;
        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
        if !exp_nonzero {
            // Zero/subnormal exponent: scale a zero straight; otherwise
            // extract the fraction and normalize it.
            c.cycles += 5;
            c.g[V0][0] = 0x7fff_0000;
            c.g[V0][0] |= 0xffff;
            c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.mtc1(5, 0);
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
            } else {
                c.cycles += 13;
                c.g[AT][0] = 0x4c00_0000;
                c.mtc1(1, 0);
                c.mtc1(5, 1);
                c.mul_s(1, 1, 0);
                c.mfc1(5, 1);
                c.g[A2][0] = c.g[A1][0];
                c.g[V1][0] = c.g[A1][0] & c.g[A3][0];
                c.g[V0][0] = 0xffff_ffff_ffff_0000;
                c.g[V0][0] |= 0x3cb0;
                c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let underflow = c.g[V0][0] != 0;
                c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 23) as u32);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x19));
                if underflow {
                    // Very negative shift: multiply out directly.
                    c.cycles += 5;
                    c.g[AT][0] = 0x0da2_0000;
                    c.g[AT][0] |= 0x4260;
                    c.mtc1(1, 0);
                    c.mul_s(0, 1, 0);
                    scalbnf_join(c)?;
                } else {
                    // Shifted exponent needs the range check.
                    scalbnf_shifted(c)?;
                }
            }
        } else {
            // Normal exponent: shift it, testing inf/nan first.
            scalbnf_shifted(c)?;
        }
        c.cycles += 2;
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

/// Scale's join (break 'b_40fb48): reload the return address and the
/// saved input for the epilogue.
pub(crate) fn scalbnf_join(c: &mut Cpu) -> Flow {
    c.cycles += 2;
    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
    Ok(())
}

/// Scale's shifted-exponent dispatch (break 'b_40fa88): an inf/nan input
/// adds the shift directly; anything else goes through the range check.
pub(crate) fn scalbnf_shifted(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[V0][0] = 0xff;
    let finite = c.g[V1][0] != c.g[V0][0];
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    if finite {
        scalbnf_range(c)?;
    } else {
        c.cycles += 3;
        c.mtc1(5, 2);
        c.add_s(0, 2, 2);
        scalbnf_join(c)?;
    }
    Ok(())
}

/// Scale's exponent range check: a shifted exponent of `0xff` saturates
/// through the add path; below `-24` it multiplies out; a huge shift
/// saturates through `copysignf`; otherwise the wide multiply.
pub(crate) fn scalbnf_range(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[V0][0] = ((c.g[V1][0] as i64) < 255) as u64;
    if c.g[V0][0] == 0 {
        // Shifted exponent stays huge: saturate through `copysignf`.
        scalbnf_at_block(c);
        scalbnf_copysignf_path(c)?;
        return Ok(());
    } else {
        // Small shift: check for a direct build first.
        c.cycles += 2;
        let v1_nonpos = (c.g[V1][0] as i64) <= 0;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        if v1_nonpos {
            c.cycles += 3;
            c.g[V0][0] = ((c.g[V1][0] as i64) < -24) as u64;
            let in_range = c.g[V0][0] == 0;
            c.g[V0][0] = 0xc350;
            if in_range {
                // Near normal: widen and multiply.
                c.cycles += 11;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x19));
                c.g[V0][0] = 0xffff_ffff_807f_0000;
                c.g[V0][0] |= 0xffff;
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 23);
                c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
                c.g[A1][0] = c.g[V0][0] | c.g[V1][0];
                c.g[AT][0] = 0x3300_0000;
                c.mtc1(1, 0);
                c.mtc1(5, 1);
                c.mul_s(0, 1, 0);
                scalbnf_join(c)?;
                return Ok(());
            } else {
                c.cycles += 6;
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[AT][0] = 0x0da2_0000;
                c.g[AT][0] |= 0x4260;
                c.mtc1(1, 20);
                if c.g[V0][0] != 0 {
                    // Overflow: force inf through `copysignf`.
                    scalbnf_at_block(c);
                }
                scalbnf_copysignf_path(c)?;
                return Ok(());
            }
        } else {
            // Small positive shift: build the scaled value directly.
            c.cycles += 8;
            c.g[V0][0] = 0xffff_ffff_807f_0000;
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 23);
            c.g[V0][0] |= 0xffff;
            c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
            c.g[A1][0] = c.g[V0][0] | c.g[V1][0];
            c.mtc1(5, 0);
            c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
            return Ok(());
        }
    }
}

/// Scale's `0x7149f2ca` saturate block (break 'b_40fafc): load the inf
/// pattern for the `copysignf` multiply.
pub(crate) fn scalbnf_at_block(c: &mut Cpu) {
    c.cycles += 3;
    c.g[AT][0] = 0x7149_0000;
    c.g[AT][0] |= 0xf2ca;
    c.mtc1(1, 20);
}

/// Scale's `copysignf` tail: `copysignf(f20, f13) * f1`.
pub(crate) fn scalbnf_copysignf_path(c: &mut Cpu) -> Flow {
    c.cycles += 5;
    c.mtc1(5, 13);
    c.g[RA][0] = sx(0x0040_fb14);
    c.mov_s(12, 20);
    callee::COPYSIGNF.call(c, 0x0040_fb14)?;
    c.mul_s(0, 0, 20);
    scalbnf_join(c)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// eofread

pub(crate) mod decode {}

// ---------------------------------------------------------------------------
// HUFF_analysis (0x2c8e48)

// ---------------------------------------------------------------------------
// HUFF_DecodeStream (0x2c76c0)

// ---------------------------------------------------------------------------
// EAC_GetUnpackedSize.

// ---------------------------------------------------------------------------
// Small EA utilities.

/// The 4-byte stub at 0x3a39dc: stores `f1` at `t0 + 0x64`, then falls into
/// the code at 0x3a39e0 (a tail jump).
pub fn store_f1_tail_003a39e0(c: &mut Cpu) {
    c.cycles += 1;
    c.swc1(1, (c.g[T0][0] as u32).wrapping_add(0x64));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// Epilogue `return s0` of a function (0x421f08, resumable at 0x421f0c):
/// reload `ra` and `s0`, drop the 0x20-byte frame.
pub fn f_00421f08(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x0042_1f08 => {
                c.cycles += 1;
                c.g[V0][0] = c.g[S0][0];
                pc = 0x0042_1f0c;
                continue;
            }
            0x0042_1f0c => {
                c.cycles += 4;
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                c.pc = t;
                return;
            }
            _ => {
                c.jump_out(pc, 0x0042_1f08, 0x0042_1f1c);
                return;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::difftest::check;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    // ----------------------------------------------------------------- sun

    use super::*;

    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::difftest::{elf_image, put_vec};

    // ------------------------------------------------------------------
    // ChaseCameraAlgorithm_ApplyAirSwing (0x164878).

    /// The chase-camera state, its swing info, the camera target ("rig",
    /// first word its vtable), the vtable and the rider the target points at.
    /// All above the fake results (`DATA..DATA+0x40000`), the heap arena
    /// (`DATA+0x40000..+0x80000`) and the fake log / world (`DATA+0x10_0000`).
    pub(crate) const AS_ME: u32 = DATA + 0x20_0000;

    pub(crate) const AS_INFO: u32 = DATA + 0x20_1000;

    pub(crate) const AS_RIG: u32 = DATA + 0x20_2000;

    pub(crate) const AS_VT: u32 = DATA + 0x20_2800;

    pub(crate) const AS_RIDER: u32 = DATA + 0x20_3000;

    /// Fields of the state (`ChaseCameraAlgorithm`).
    pub(crate) const AS_EYE_TARGET: u32 = 0x20;

    pub(crate) const AS_EYE: u32 = 0x40;

    pub(crate) const AS_TARGET: u32 = 0x30;

    pub(crate) const AS_SWING_CLOCK: u32 = 0x22c;

    pub(crate) const AS_DURATION: u32 = 0x230;

    pub(crate) const AS_TIME: u32 = 0x234;

    pub(crate) const AS_BLEND_OUT: u32 = 0x23c;

    pub(crate) const AS_BLEND_A: u32 = 0x240;

    pub(crate) const AS_BLEND_B: u32 = 0x244;

    pub(crate) const AS_AIRBORNE: u32 = 0x2d0;

    pub(crate) const AS_SWINGING: u32 = 0x2d8;

    pub(crate) const AS_SPLINE: u32 = 0x334;

    /// A real leaf that returns 0 (`v0 = 0; jr ra`), for the "no swing" answer
    /// of vtable slot 0x98 (the fakes never return 0).
    pub(crate) const RETURN_ZERO: u32 = 0x0014_06c0;

    /// `cCSICubicSpline_InitWithStartSlope` / `cCSICubicSpline_AddPoint`.
    pub(crate) const SPLINE_INIT: u32 = 0x0031_d738;

    pub(crate) const SPLINE_ADD: u32 = 0x0031_d7e0;

    /// Call a real guest function from the setup with `f12`/`f13` set.
    pub(crate) fn setup_call(
        c: &mut Cpu,
        addr: u32,
        f: GuestFn,
        a0: u32,
        a1: u64,
        f12: f32,
        f13: f32,
    ) {
        c.f[12] = f12.to_bits();
        c.f[13] = f13.to_bits();
        crate::game::camera::camera::tests::run(c, addr, f, &[sx(a0), a1]);
    }

    /// One air-swing frame: airborne or not, swing running or about to start
    /// (rig says yes / no), the spline initialised in the call itself or
    /// built beforehand (a live 9-point spline on the test heap), blend-out
    /// and the final minimum-distance clamp; every rig query is a logging fake
    /// (some unwind), `CheckDistanceReset` and the spline/maths are real.
    #[test]
    fn chase_camera_algorithm_apply_air_swing_matches() {
        covered(
            ee::s01::f_00164878__generated,
            crate::game::camera::camera::chase_camera_apply_air_swing,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = crate::game::camera::camera::tests::alloc_base(c, seed, 0x0016_4878);
                // Fake calls: 0x98 (n=0), 0x60 (1, 2), 0x80 (3), reset slot 8.
                let unwind = if seed % 3 == 0 {
                    r.next_u32() % 5
                } else {
                    u32::MAX
                };
                c.bus.write32(LOG_UNWIND_AT, unwind);
                for i in 0..0x360 / 4 {
                    c.bus.write32(AS_ME + 4 * i, 0);
                }
                // The rig: vtable, rider pointer (CheckDistanceReset's reset).
                c.bus.write32(AS_RIG, AS_VT);
                c.bus.write32(AS_RIG + 4, AS_RIDER);
                for (i, slot) in [0x08u32, 0x60, 0x80, 0x98].into_iter().enumerate() {
                    let delta = (r.next_u32() % 0x40) & !3;
                    c.bus.write16(AS_VT + slot, delta as u16);
                    c.bus.write32(AS_VT + slot + 4, FAKE + 0x10 * i as u32);
                }
                if seed % 5 == 0 {
                    c.bus.write32(AS_VT + 0x98 + 4, RETURN_ZERO);
                }
                put_vec(c, AS_RIDER + 0x1b0, [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]);
                c.bus.write32(AS_ME + AS_TARGET, AS_RIG);
                // World up (D_004FF160) and random vectors where the fake
                // results point (below the pool allocator's tables at
                // DATA+0x20000; above them the fakes read allocator words).
                put_vec(c, 0x004f_f160, [0, 0, 1.0f32.to_bits(), 0]);
                for i in 0..0x2_0000 / 4 {
                    let v = if i % 4 == 3 { 0 } else { r.f32(1.0) };
                    c.bus.write32(DATA + 4 * i, v);
                }
                let big = if seed % 7 == 0 { 30.0 } else { 600.0 };
                put_vec(
                    c,
                    AS_ME + AS_EYE_TARGET,
                    [r.f32(big), r.f32(big), r.f32(big), 0],
                );
                put_vec(c, AS_ME + AS_EYE, [r.f32(big), r.f32(big), r.f32(big), 0]);
                for off in [0x110u32, 0x120, 0x130, 0x140, 0x150, 0x160, 0x170, 0x180] {
                    put_vec(
                        c,
                        AS_ME + off,
                        [r.f32(300.0), r.f32(300.0), r.f32(300.0), 0],
                    );
                }
                put_vec(
                    c,
                    AS_INFO + 0x10,
                    [r.f32(600.0), r.f32(600.0), r.f32(600.0), 0],
                );
                put_vec(c, AS_INFO + 0x20, [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]);
                let airborne = seed % 4 != 0;
                let swinging = seed % 3 == 1;
                c.bus.write32(AS_ME + AS_AIRBORNE, airborne as u32);
                c.bus.write32(AS_ME + AS_SWINGING, swinging as u32);
                c.bus.write32(AS_ME + AS_SWING_CLOCK, r.f32(1.0));
                c.bus.write32(
                    AS_ME + AS_DURATION,
                    (2.3 + (r.next_u32() % 100) as f32 / 50.0).to_bits(),
                );
                let time = (r.next_u32() % 400) as f32 / 100.0;
                c.bus.write32(AS_ME + AS_TIME, time.to_bits());
                c.bus.write32(AS_ME + 0x238, r.f32(1.5));
                let blend = |r: &mut Rng, zero: bool| {
                    if zero {
                        0
                    } else {
                        ((r.next_u32() % 100) as f32 / 100.0).to_bits()
                    }
                };
                let z = seed % 6 == 2;
                let v = blend(&mut r, z);
                c.bus.write32(AS_ME + AS_BLEND_OUT, v);
                let v = blend(&mut r, seed % 5 == 3);
                c.bus.write32(AS_ME + AS_BLEND_A, v);
                let v = blend(&mut r, seed % 7 == 4);
                c.bus.write32(AS_ME + AS_BLEND_B, v);
                if swinging {
                    // A live spline, as the start of the swing leaves it.
                    let spl = AS_ME + AS_SPLINE;
                    setup_call(c, SPLINE_INIT, ee::s10::f_0031d738, spl, 9, 0.0, 0.0);
                    let mut y = 0.0f32;
                    for i in 0..9 {
                        y += (r.next_u32() % 100) as f32 / 800.0;
                        setup_call(
                            c,
                            SPLINE_ADD,
                            ee::s10::f_0031d7e0,
                            spl,
                            0,
                            i as f32 / 8.0,
                            y,
                        );
                    }
                }
                // Arguments: (this, info, blend-out time).
                c.g[A0][0] = sx(AS_ME);
                c.g[A1][0] = sx(AS_INFO);
                c.f[12] = ((r.next_u32() % 100) as f32 / 100.0 + 0.1).to_bits();
                c.g[RA][0] = crate::difftest::RA as u64;
                c.pc = 0x0016_4878;
            },
        );
    }

    // ------------------------------------------------------------------
    // Rider_FindRail (0x108a48).

    // ------------------------------------------------------------------
    // HUD_AlignX (0x21e750).

    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::{fresh, put_words};

    // -- 0x002f1510 RiderBase_RenderAttackFX ----------------------------------

    // ------------------------------------------------------- LensFX_DrawSun

    /// Rider_SetSlew0Target: below and above full-lean speed, rate below,
    /// inside and above its bounds, states 2/3/13 and others.
    #[test]
    fn rider_set_slew0_target_matches() {
        check(
            ee::s00::f_00113e80__generated,
            rider_set_slew0_target,
            300,
            &|c, seed| {
                let mut r = Rng(0x113e_8000 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                let rider = DATA;
                c.g[A0][0] = sx(rider);
                let v = if seed % 3 == 0 { 900.0 } else { 300.0 };
                for k in 0..4 {
                    c.bus.write32(rider + RIDER_VELOCITY + 4 * k, r.f32(v));
                }
                c.f[12] = if seed % 7 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                c.bus.write32(rider + RIDER_SLEW0, r.f32(2.0));
                put_words(
                    c,
                    GAME_GP - GP_SLEW0_FULL_SPEED,
                    &[
                        694.538_8f32.to_bits(),
                        12.002_403f32.to_bits(),
                        0.1f32.to_bits(),
                        14.001_209f32.to_bits(),
                        0.756_134f32.to_bits(),
                        (1.0f32 / 60.0).to_bits(),
                    ],
                );
                let state = [2, 3, 13, 0, 1, 4, 12, 14][(r.next_u32() % 8) as usize];
                c.bus.write32(rider + RIDER_MAIN_STATE, state);
            },
        );
    }

    // --- PATH_UpdateTracks -------------------------------------------------

    use crate::difftest::require_paths;

    pub(crate) use crate::game::fe::ovstatehud::tests::obj;

    /// Rider_TurnAroundIfBackward: braking (no turn), moving forward (no
    /// turn) and moving backward (turn: rebuild the world matrix and toggle
    /// the stance through the real callees).
    #[test]
    fn rider_turn_around_if_backward_matches() {
        use super::turn_around::*;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x4cc0, 0);
            elf_image(c);
            c.pc = 0x0011_4cc0;
            let rider = obj(&mut r);
            c.g[A0][0] = rider as u64;
            // Whole rider area the callees touch: random floats.
            for off in (0..0x800).step_by(4) {
                c.bus.write32(rider + off, r.f32(1.5));
            }
            let brake = match seed % 4 {
                0 => r.f32(1.0),
                1 => 0x8000_0000,
                _ => 0,
            };
            c.bus.write32(rider + BRAKE, brake);
            let vel_scale = if seed % 3 == 0 { 1.0 } else { -1.0 };
            for i in 0..4 {
                let v = r.f32(1.0);
                let fwd = r.f32(1.0);
                c.bus.write32(rider + GROUND_FORWARD + 4 * i, fwd);
                // Velocity roughly along (or against) the ground forward.
                let vf = f32::from_bits(fwd) * 3000.0 * vel_scale + f32::from_bits(v);
                c.bus.write32(rider + VEL + 4 * i, vf.to_bits());
                c.bus.write32(rider + 0x110 + 4 * i, r.f32(1e5));
            }
            let owner = obj(&mut r);
            c.bus.write32(rider + 0x77c, owner);
            c.bus.write32(rider + 0x784, owner);
        };
        check(
            ee::s00::f_00114cc0__generated,
            rider_turn_around_if_backward,
            300,
            &setup,
        );
        // Braking (10+4), not backward (10+15+4), turned (and more).
        require_paths(ee::s00::f_00114cc0__generated, 300, &[14, 29], &setup);
        let mut turned = 0;
        for seed in 0..300 {
            let mut c = fresh();
            setup(&mut c, seed);
            ee::s00::f_00114cc0__generated(&mut c);
            turned += (c.g[V0][0] == 1) as u32;
        }
        assert!(turned > 20, "turned {turned}");
    }

    // ---------------------------------------------- PS2VisualEffectsMan_Update

    // --------------------------------------- ComputerActorRider_UpdateSpinPlan

    // ------------------------------------------------------------ HUD_DrawTime

    // ------------------------------------------- ComputerActorRider_ThinkPrewind

    // ------------------------------------------------------------------ expf

    // ---------------------------------------------------------------------- logf

    // -------------------------------------- ComputerActorRider_CruiseChaseRider

    /// `memcmp`: lengths 0..80, aligned or misaligned pointers, equal
    /// buffers or one differing byte anywhere (inside or past `n`).
    #[test]
    fn memcmp_matches() {
        const A: u32 = DATA + 0x100;
        const B: u32 = DATA + 0x400;
        check(ee::s15::f_00415fc8__generated, memcmp, 300, &|c, seed| {
            let mut r = machine(c, seed, 0x415fc8, 0);
            let (oa, ob) = match seed % 4 {
                0 | 1 => (0, 0),
                2 => (r.next_u32() % 16, 0),
                _ => (0x10 * (r.next_u32() % 2), r.next_u32() % 16),
            };
            let n = match seed % 5 {
                0 => r.next_u32() % 16,
                _ => r.next_u32() % 80,
            };
            for i in 0..0x60 {
                let v = r.next_u32();
                c.bus.write32(A + 4 * i, v);
                c.bus.write32(B + 4 * i, v);
            }
            // Shift B so that A+oa and B+ob hold the same bytes.
            for i in 0..0x100u32 {
                let v = c.bus.read8(A + oa + i);
                c.bus.write8(B + ob + i, v);
            }
            if seed % 3 != 0 {
                let at = r.next_u32() % (n + 4);
                let v = c.bus.read8(B + ob + at);
                c.bus
                    .write8(B + ob + at, v ^ (1 + r.next_u32() % 255) as u8);
            }
            c.g[A0][0] = sx(A + oa);
            c.g[A1][0] = sx(B + ob);
            c.g[A2][0] = n as u64;
        });
    }

    // (fakes imported above)

    // ----------------------------------------- CruiseApproachJump fixture

    // ------------------------------------------- ComputerActorRider_ThinkNaturalAir

    /// A random RefPack stream: header (3- or 4-byte sizes, with or without
    /// the packed-size field), then every command form with random
    /// literal counts, lengths and offsets, and an end code with 0-3
    /// trailing literals.
    pub(crate) fn refpack_stream(r: &mut Rng, seed: u32) -> Vec<u8> {
        let mut s = Vec::new();
        let four = seed % 2 == 1;
        let skip = seed % 4 >= 2;
        let flags: u16 = 0x10fb | (if four { 0x8000 } else { 0 }) | (if skip { 0x100 } else { 0 });
        s.extend_from_slice(&flags.to_be_bytes());
        let width = if four { 4 } else { 3 };
        for _ in 0..if skip { 2 } else { 1 } {
            let v = r.next_u32();
            s.extend_from_slice(&v.to_be_bytes()[4 - width..]);
        }
        let lit = |r: &mut Rng, s: &mut Vec<u8>, n: u32| {
            for _ in 0..n {
                s.push(r.next_u32() as u8);
            }
        };
        let n = r.next_u32() % 9;
        for _ in 0..n {
            let rl = r.next_u32() % 4;
            match r.next_u32() % 4 {
                0 => {
                    let len = 3 + r.next_u32() % 8;
                    let off = r.next_u32() % 1024;
                    s.push((((off >> 8) << 5) | ((len - 3) << 2) | rl) as u8);
                    s.push(off as u8);
                }
                1 => {
                    let len = 4 + r.next_u32() % 64;
                    let off = r.next_u32() % 0x4000;
                    s.push((0x80 | (len - 4)) as u8);
                    s.push(((rl << 6) | (off >> 8)) as u8);
                    s.push(off as u8);
                }
                2 => {
                    let len = 5 + r.next_u32() % 300;
                    let off = r.next_u32() % 0x2_0000;
                    s.push((0xc0 | ((off >> 16) << 4) | (((len - 5) >> 8) << 2) | rl) as u8);
                    s.push((off >> 8) as u8);
                    s.push(off as u8);
                    s.push((len - 5) as u8);
                }
                _ => {
                    let k = r.next_u32() % 28;
                    s.push((0xe0 | k) as u8);
                    lit(r, &mut s, (k + 1) * 4);
                    continue;
                }
            }
            lit(r, &mut s, rl);
        }
        let rl = r.next_u32() % 4;
        s.push((0xfc | rl) as u8);
        lit(r, &mut s, rl);
        s
    }

    /// RefPack_Decode: random streams through every command form, the
    /// header variants, a null source, and with or without `consumed`.
    #[test]
    fn refpack_decode_matches() {
        check(
            ee::s13::f_003b49d0__generated,
            refpack_decode,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3b49d0, 0);
                let src = DATA + 0x1000;
                for (i, b) in refpack_stream(&mut r, seed).into_iter().enumerate() {
                    c.bus.write8(src + i as u32, b);
                }
                c.g[A0][0] = sx(DATA + 0x4_0000);
                c.g[A1][0] = if seed % 13 == 0 { 0 } else { sx(src) };
                c.g[A2][0] = if seed % 5 == 0 { 0 } else { sx(DATA + 0x800) };
                c.pc = 0x003b_49d0;
            },
        );
    }

    /// Tick rate: the impact accumulator's gain is per contact tick. From the
    /// same rider and hit, two ticks at 120 Hz add what one tick adds at 60
    /// (and at 60 the gain is the original `1 - max(n . impulse, 0)`).
    #[test]
    fn rider_handle_impact_accumulator_follows_the_rate() {
        use crate::difftest::{put_vec, DATA};
        use impact::*;
        let run = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let rider = DATA + 0x20_0000;
            let info = rider + 0x1000;
            let f = |x: f32| x.to_bits();
            put_vec(&mut c, info + INFO_NORMAL, [f(0.6), f(0.0), f(0.8), 0]);
            put_vec(&mut c, rider + IMPULSE, [f(0.0), f(0.6), f(0.8), 0]);
            c.bus.write32(rider + IMPACT_ACCUM, f(1.25));
            c.g[S1][0] = sx(rider);
            c.g[S3][0] = sx(info);
            for _ in 0..ticks {
                impact_accumulate(&mut c);
            }
            f32::from_bits(c.bus.read32(rider + IMPACT_ACCUM))
        };
        let at_60 = run(60, 1);
        assert!((at_60 - (1.25 + 1.0 - 0.64)).abs() < 1e-5, "{at_60}");
        let at_120 = run(120, 2);
        assert!(
            (at_120 - at_60).abs() < 1e-5,
            "120 Hz {at_120} vs 60 Hz {at_60}"
        );
        let at_240 = run(240, 4);
        assert!(
            (at_240 - at_60).abs() < 1e-5,
            "240 Hz {at_240} vs 60 Hz {at_60}"
        );
    }

    /// Tick rate: Rider_BounceOffWall's slow-hit gain to the bounce
    /// accumulator (+0x3f4) is per contact tick: 2 calls at 120 Hz and 4 at
    /// 240 add what one adds at 60 (`(2.5 - facing) * max(n.z, 0.2)`).
    #[test]
    fn rider_bounce_off_wall_accumulator_follows_the_rate() {
        use crate::difftest::{put_vec, DATA, GAME_GP};
        let run = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let f = |x: f32| x.to_bits();
            c.g[GP][0] = sx(GAME_GP);
            c.bus
                .write32(GAME_GP.wrapping_sub(bow_lit::SLOW_SPEED), f(833.337_6));
            c.bus
                .write32(GAME_GP.wrapping_sub(bow_lit::MIN_NORMAL_Z), f(0.2));
            let rider = DATA + 0x20_0000;
            let hit = rider + 0x1000;
            put_vec(
                &mut c,
                rider + bow_rider::VEL,
                [f(100.0), f(0.0), f(0.0), 0],
            );
            c.bus.write32(rider + bow_rider::IMPACT_ACCUM, f(1.5));
            c.bus.write32(hit + bow_hit::NORMAL_Z, f(0.75));
            c.g[S2][0] = sx(rider);
            c.g[S1][0] = sx(hit);
            bow_set_f(&mut c, 22, FpuF32::from_f32(0.5));
            for _ in 0..ticks {
                bow_accumulate_impact(&mut c);
            }
            f32::from_bits(c.bus.read32(rider + bow_rider::IMPACT_ACCUM))
        };
        let at_60 = run(60, 1);
        assert!((at_60 - (1.5 + 2.0 * 0.75)).abs() < 1e-5, "{at_60}");
        let at_120 = run(120, 2);
        assert!(
            (at_120 - at_60).abs() < 1e-5,
            "120 Hz {at_120} vs 60 Hz {at_60}"
        );
        let at_240 = run(240, 4);
        assert!(
            (at_240 - at_60).abs() < 1e-5,
            "240 Hz {at_240} vs 60 Hz {at_60}"
        );
    }

    /// `isnan` on zeroes, normal doubles, floats bit patterns and the
    /// NaN/signalling-NaN encodings.
    #[test]
    fn isnan_matches() {
        use crate::difftest::{check, scramble, Rng};
        check(ee::s15::f_0040f840__generated, isnan, 200, &|c, seed| {
            let mut r = Rng(0x5eed_0bad ^ seed as u64);
            scramble(c, &mut r);
            let a0 = match seed % 6 {
                0 => 0,
                1 => 0x7ff0_0000_0000_0000, // +inf
                2 => 0xfff0_0000_0000_0001, // -inf, low word set
                3 => 0x7ff8_0000_0000_0000, // NaN
                4 => 0x7ff0_0000_7ff0_0000, // inf high, junk low
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            };
            c.g[A0][0] = a0;
            c.pc = 0x0040_f840;
        });
    }

    use crate::difftest::check_paths;

    use crate::difftest::events::driven;

    driven!(c_comm_system_ctor_generated, ee::s06::f_002558c0__generated);

    driven!(
        c_comm_system_create_channel_generated,
        ee::s06::f_00255bf8__generated
    );

    driven!(huff_pack_gen, ee::s09::f_002c9a48__generated);

    thread_local! {
        /// Loop heads at which the spied generated run took its events.
        static EVENT_HEADS: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// The event hook the spy hands each delivery on to.
        static EVENT_INNER: std::cell::Cell<Option<fn(&mut Cpu) -> bool>> =
            const { std::cell::Cell::new(None) };
    }

    driven!(gen_huff_about, ee::s09::f_002c8348__generated);

    driven!(gen_huff_get_big_endian, ee::s09::f_002c8468__generated);

    driven!(gen_huff_is, ee::s09::f_002c84a0__generated);

    driven!(gen_huff_size, ee::s09::f_002c8550__generated);

    driven!(gen_huff_decode, ee::s09::f_002c85a0__generated);

    driven!(gen_huff_delta_encode, ee::s09::f_002c85c0__generated);

    driven!(gen_huff_writebits, ee::s09::f_002c8600__generated);

    driven!(gen_huff_treechase, ee::s09::f_002c86f8__generated);

    driven!(gen_huff_maketree, ee::s09::f_002c8770__generated);

    driven!(gen_huff_minrep, ee::s09::f_002c8970__generated);

    driven!(gen_huff_writenum, ee::s09::f_002c8a78__generated);

    driven!(gen_huff_writeexp, ee::s09::f_002c8c30__generated);

    driven!(gen_huff_writecode, ee::s09::f_002c8ca8__generated);

    driven!(gen_huff_init_num_tables, ee::s09::f_002c8cf8__generated);

    driven!(gen_huff_encode_block, ee::s09::f_002c9f60__generated);

    driven!(gen_huff_encode, ee::s09::f_002ca100__generated);

    driven!(gen_refpack_get_sizes, ee::s13::f_003b4d00__generated);

    /// `fseek_positioned` arms the libc.rs `fseek` tests miss: `SEEK_SET`
    /// on a `__SRD|__SOPT|__SOFF` stream with a FAKE cookie and a 0x60-byte
    /// buffer at file position 0xfa0 (`_p` 0x20 past the base), without and
    /// with an unget buffer (gen `0x4172b4` vs `0x417284`). Targets: outside
    /// (seek, then `__srefill` whose read returns `_r` at, above and below
    /// the 0xc4 skip), inside before and after `_p`, the last byte, the end,
    /// the base, one below it.
    #[test]
    fn fseek_positioned_matches() {
        use crate::difftest::fakes::{fake_jump_out, fake_syscall};
        use crate::game::lib::libc::tests::file_fixture;
        const TARGETS: [u64; 7] = [0x10c4, 0xfb0, 0xfd0, 0xfff, 0x1000, 0xfa0, 0xf9f];
        check(
            ee::s15::f_00417008__generated,
            crate::game::lib::libc::fseek,
            84,
            &|c, seed| {
                let _ = file_fixture(c, seed, 0x7284, 3);
                c.pc = 0x0041_7008;
                c.hooks.miss = fake_call;
                c.hooks.jump_out = fake_jump_out;
                c.hooks.syscall = fake_syscall;
                c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                c.bus.write32(FILE + 0x1c, 3);
                c.bus.write32(FILE + 0x20, FAKE); // read
                c.bus.write32(FILE + 0x28, FAKE); // seek
                c.bus.write16(FILE + 0xc, 0x1404);
                c.bus.write32(FILE + 0x4c, 0x100); // _blksize
                c.bus.write32(FILE + 0x50, 0x1000); // _offset
                if seed % 2 == 0 {
                    c.bus.write32(FILE, OUT + 0x20); // _p
                    c.bus.write32(FILE + 0x4, 0x40); // _r
                } else {
                    // Unget buffer: `_up`/`_ur` hold the saved `_p`/`_r`.
                    c.bus.write32(FILE, FILE + 0x42);
                    c.bus.write32(FILE + 0x4, 1);
                    c.bus.write32(FILE + 0x30, FILE + 0x40);
                    c.bus.write32(FILE + 0x34, 3);
                    c.bus.write32(FILE + 0x38, OUT + 0x20);
                    c.bus.write32(FILE + 0x3c, 0x40);
                }
                // Fake call 1 is `__srefill`'s read on the plain arm.
                c.bus
                    .write32(LOG_RESULTS + 4, [0xc4, 0xd4, 0xc3][seed as usize / 14 % 3]);
                c.g[A0][0] = FILE as u64;
                c.g[A1][0] = TARGETS[seed as usize / 2 % 7];
                c.g[A2][0] = 0;
            },
        );
    }

    /// The regular-file arm (gen `0x4171ac`) with `_file` 3, 0 and -1: only
    /// a negative fd skips `_fstat_r` (gated fake: a regular file).
    #[test]
    fn fseek_positioned_regular_file_matches() {
        use crate::game::lib::libc::tests::{file_fixture, libc_arm_fakes};
        check(
            ee::s15::f_00417008__generated,
            crate::game::lib::libc::fseek,
            30,
            &|c, seed| {
                let fd = [3, 0, 0xffff][seed as usize % 3];
                let _ = file_fixture(c, seed, 0x71ac, fd);
                c.pc = 0x0041_7008;
                libc_arm_fakes(c, 3, 0x8000, 0x1000 + (seed / 3 % 2) as u64 * 0x100);
                c.bus.write32(FILE + 0x1c, 3);
                c.bus.write32(FILE + 0x28, 0x0041_7a30);
                c.bus.write16(FILE + 0xc, 0);
                c.g[A0][0] = FILE as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 2;
            },
        );
    }

    // ------------------------------------------------- `FILE` fixtures

    /// The scratch `FILE`.
    pub(crate) const FILE: u32 = DATA + 0x1000;

    /// Output buffer for the printf family.
    pub(crate) const OUT: u32 = DATA + 0x2000;

    driven!(alloc_fd_generated_driven, ee::s15::f_00427498__generated);

    driven!(patch_generated_driven, ee::s12::f_00372198__generated);

    driven!(split_generated_driven, ee::s12::f_00372348__generated);

    driven!(pad_generated_driven, ee::s15::f_003ff4a8__generated);

    driven!(mc_generated_driven, ee::s15::f_00409940__generated);

    // ------------------------------------------------------------------
    // `ProtoPing_RpcReplyCallback` (0x3e74e8). (`ProtoAries_RpcReplyCallback`
    // lives in `dirtysock/buddyapi.rs`.)

    driven!(gen_cipher_encrypt, ee::s15::f_003fb6a0__generated);

    driven!(gen_cipher_decrypt, ee::s15::f_003fb730__generated);

    /// Seeds for the unwinder fixtures.
    pub(crate) const SEEDS_UNWIND: u32 = 64;

    driven!(add_fdes_gen_driven, ee::s15::f_00413f80__generated);

    driven!(cfa_gen_driven, ee::s15::f_00414338__generated);

    /// Fixture base: scrambled machine, non-zero low bytes on pointers.
    pub(crate) fn libm_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = machine(c, seed, salt, 0);
        c.g[A0][0] = (DATA + 0x400 + (r.next_u32() % 0xf0) * 16) as u64;
        c.g[A1][0] = (r.next_u32() % 7) as u64;
        c.g[A2][0] = (r.next_u32() % 9) as u64;
        r
    }

    #[test]
    fn matherr_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            libm_machine(c, seed, 0x40f8);
            // Exception record: type, name, two double args.
            c.bus.write32(DATA + 0x400, seed);
            c.bus.write32(DATA + 0x404, 0x4a0000 - 0x9088 + seed % 8);
            c.bus
                .write64(DATA + 0x408, 0x3ff8000000000000 + seed as u64);
            c.bus
                .write64(DATA + 0x410, 0x4000000000000000 + seed as u64);
            c.g[A0][0] = (DATA + 0x400) as u64;
        };
        check_paths(
            ee::s15::f_0040f878__generated,
            matherr,
            SEEDS_UNWIND,
            &[106],
            &setup,
        );
    }

    #[test]
    fn floor_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = libm_machine(c, seed, 0x41ed);
            // The |x| < 1 arm adds the libm constant at 0x49a7f8
            // (1e300 in the game image; test RAM starts zeroed, which
            // would deaden the negative arm).
            c.bus.write64(0x49_A7F8, 0x7E37_E43C_8800_759C);
            // Double classes steering every exponent band and sign: the
            // mask_large band (20-51), its S1 == 20 edge, zero/low words
            // for the mask and combine boundaries, and S0 != 0 smalls so
            // the mask result is observable.
            let bits = match seed % 23 {
                0 => 0x0000000000000000,  // +0
                1 => 0x3fb999999999999a,  // 0.1
                2 => 0x4059c00000000000,  // 100.5
                3 => 0xc059c00000000000,  // -100.5
                4 => 0x4330000000000000,  // 2^52
                5 => 0x7ff0000000000000,  // inf (S1 == 0x400)
                6 => 0x7ff8000000000000,  // NaN (S1 == 0x400)
                7 => 0xbff0000000000000,  // -1
                8 => 0x0000000000000001,  // denormal
                9 => 0x4130000000000000,  // 2^20 (S1 == 20 edge)
                10 => 0x41d0000000000000, // 2^30 (mask_large)
                11 => 0x4270000000000000, // 2^40 (mask_large deep)
                12 => 0x41d0000000000001, // 2^30 + ulp (mask_large, S2 != 0)
                13 => 0xc1d0000000000001, // -(2^30 + ulp) (mask_large, neg)
                14 => 0xbfe0000000000000, // -0.5 (|x| < 1, S2 == 0)
                15 => 0xbf50000000000000, // -2^-10 (neg frac, S2 == 0)
                16 => 0xbfb999999999999a, // -0.1 (neg |x| < 1, S2 != 0)
                17 => 0x3fe0000000000000, // +0.5 (S0 == 0 small)
                18 => 0x400921fb54442d18, // pi (S0 != 0 small)
                19 => 0xc00921fb54442d18, // -pi (S0 != 0 small, neg)
                20 => 0x8000000000000000, // -0.0 (S0&mask == 0, S2 == 0)
                21 => 0xc130000080000000, // -1048576.5 (negative fraction, S1 == 20)
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.g[A0][0] = bits;
        };
        check_paths(
            ee::s15::f_0041ed60__generated,
            floor,
            SEEDS_UNWIND,
            &[31, 34, 35, 140, 143, 252, 293, 310],
            &setup,
        );
    }

    #[test]
    fn scalbnf_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = libm_machine(c, seed, 0x40f9);
            // Float classes and shifts: zero, normal, subnormal, inf,
            // NaN, max normal, largest denormal (exp 0, A2 != 0: the
            // normalize path with its underflow compare); n = 0, small,
            // large positive/negative, plus the range boundaries with a
            // 1.0 input (biased 127): n = -127 lands V1 on 0
            // (near-normal multiply), n = -151 on -24; max normal +
            // n = 1 lands V1 on 255 (saturate). The 32-bit patterns for
            // -1/-100 read large positive as i64 (deliberate extension
            // cases); genuine -1/-100 ride along. Digits cross all
            // 8 x 13 pairs over 104 seeds.
            let fbits = match seed % 8 {
                0 => 0x00000000,
                1 => 0x3f800000,
                2 => 0x00800000, // subnormal-ish
                3 => 0x7f800000, // inf
                4 => 0x7fc00000, // NaN
                5 => 0x7f000000, // max normal (biased 254)
                6 => 0x007fffff, // largest denormal (exp 0, A2 != 0)
                _ => r.next_u32(),
            };
            c.f[12] = fbits;
            c.g[A0][0] = match (seed / 8) % 13 {
                0 => 0,
                1 => 1,
                // 32-bit -1 pattern: large positive as i64 (deliberate
                // extension case, not the -1 arm).
                2 => 0xffff_ffff,
                3 => 10,
                4 => 200,
                5 => 0xffff_ffff_ffff_ff81, // -127, V1 == 0 with 1.0
                6 => 0xffff_ffff_fffe_7960, // -100000 (underflow)
                // 32-bit -100 pattern: large positive as i64 (deliberate
                // extension case, not the -100 arm).
                7 => 0xffff_ff9c,
                8 => 0xffff_ffff_ffff_ff69,  // -151, V1 == -24 with 1.0
                9 => 128,                    // V1 == 255 with max normal
                10 => 0xffff_ffff_ffff_3cb0, // -50000, A0 == underflow const
                11 => 0xffff_ffff_ffff_ffff, // genuine -1
                _ => 0xffff_ffff_ffff_ff9c,  // genuine -100
            };
        };
        check_paths(
            ee::s15::f_0040f9f8__generated,
            scalbnf,
            104,
            &[19, 27, 35, 39, 47],
            &setup,
        );
        // `SSX3_DIFF_STRICT=args` does not compare the scratch registers;
        // pin AT explicitly (a missed underflow-compare writeback hides
        // there while the float result stays equal).
        for seed in 0..104 {
            let mut a = crate::difftest::fresh();
            setup(&mut a, seed);
            crate::difftest::run_generated(&mut a, ee::s15::f_0040f9f8__generated);
            let mut b = crate::difftest::fresh();
            setup(&mut b, seed);
            crate::difftest::run_generated(&mut b, scalbnf);
            assert_eq!(
                a.g[AT], b.g[AT],
                "seed {seed}: AT differs {:x?} vs {:x?}",
                a.g[AT], b.g[AT]
            );
        }
    }

    driven!(gen_huff_decode_stream, ee::s08::f_002c76c0__generated);

    driven!(gen_huff_analysis, ee::s09::f_002c8e48__generated);

    // ------------------------------------------------- cBXString_FormatV.

    // ------------------------------------------------- EAC_GetUnpackedSize.

    // ------------------------------------------------- EA_IsValidPointer.

    // ------------------------------------------------- EA_MemMove.

    driven!(gen_mem_move, ee::s14::f_003e6188__generated);

    // ------------------------------------------------- EA_AddShutdownHandler.

    driven!(gen_add_shutdown_handler, ee::s14::f_003e4a30__generated);

    // ------------------------------------------------- EA_Crc16.

    driven!(gen_crc16, ee::s14::f_003e62d0__generated);

    // ------------------------------------------------- EA_RunFatalHandlers.

    driven!(gen_run_fatal_handlers, ee::s14::f_003e49b8__generated);

    // ------------------------------------------------- EA_FatalError.

    // ------------------------------------------------- EA_DebugMessage.

    // ------------------------------------------------- EA_AssertNotBusy.

    driven!(read3_gen, ee::s09::f_002d25a0__generated);

    driven!(read4_gen, ee::s09::f_002d2628__generated);

    driven!(readmat_gen, ee::s09::f_002d2690__generated);

    driven!(wdb_gen, ee::s09::f_002d2478__generated);

    driven!(wstr_gen, ee::s09::f_002d23e8__generated);

    driven!(rdb_gen, ee::s09::f_002d2868__generated);

    driven!(rst_gen, ee::s09::f_002d27b0__generated);

    driven!(rdb_edge_gen, ee::s09::f_002d2868__generated);

    driven!(vec_gen, ee::s09::f_002d2248__generated);

    driven!(vec4_gen, ee::s09::f_002d22a8__generated);

    driven!(mat_gen, ee::s09::f_002d2308__generated);

    // ---------------------------------------------- libmpeg live fixtures

    /// The 4-byte stub: the store of `f1` and the dispatcher's tail (the
    /// index test fails at once, so it returns to `ra`).
    #[test]
    fn store_f1_tail_003a39e0_matches() {
        check(
            ee::s13::f_003a39dc__generated,
            store_f1_tail_003a39e0,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003a_39dc, 0);
                c.g[T0][0] = (DATA + 0x100) as u64;
                c.f[1] = if seed % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.g[T2][0] = 5;
                c.g[A1][0] = 3;
            },
        );
    }

    /// 0x421f08 (`return s0` epilogue) from both entries.
    #[test]
    fn f_00421f08_matches() {
        check(
            ee::s15::f_00421f08__generated,
            f_00421f08,
            16,
            &|c, seed| {
                machine(c, seed, 0x0042_1f08, 0);
                let sp = c.g[SP][0] as u32;
                for i in 0..8 {
                    c.bus
                        .write32(sp + i * 4, seed.wrapping_mul(0x9e37_79b1) ^ i);
                }
                c.pc = if seed % 2 == 0 {
                    0x0042_1f08
                } else {
                    0x0042_1f0c
                };
            },
        );
    }
}

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `char *strcpy(char*, const char*)` (`a0`, `a1` in, `v0` out).
    pub const STRCPY: Callee = Callee {
        addr: 0x0041_66f4,
        f: ee::s15::strcpy,
    };

    /// First-use `stdio` setup.
    pub const SINIT: Callee = Callee {
        addr: 0x0042_00f0,
        f: ee::s15::__sinit,
    };

    /// `int _fstat_r(reent*, int, struct stat*)`.
    pub const FSTAT_R: Callee = Callee {
        addr: 0x0041_fbf0,
        f: ee::s15::_fstat_r,
    };

    /// Walks the `__sFILE` glue list (`_fwalk`, 0x417418).
    pub const FWALK: Callee = Callee {
        addr: 0x0041_7418,
        f: ee::s15::_fwalk,
    };

    /// Makes a `FILE` buffered (`__smakebuf`, 0x4174b0).
    pub const SMAKEBUF: Callee = Callee {
        addr: 0x0041_74b0,
        f: ee::s15::__smakebuf,
    };

    /// `int __srefill(FILE*)` (0x417648).
    pub const SREFILL: Callee = Callee {
        addr: 0x0041_7648,
        f: ee::s15::__srefill,
    };

    /// `int fflush(FILE*)` (0x41fe30).
    pub const FFLUSH: Callee = Callee {
        addr: 0x0041_fe30,
        f: ee::s15::fflush,
    };

    /// `void *_malloc_r(reent*, size_t)` (excluded big function; generated).
    pub const MALLOC_R: Callee = Callee {
        addr: 0x0041_dbf8,
        f: ee::s15::_malloc_r,
    };

    /// `int __cmpdf2(double, double)` (gcc soft-float; generated).
    pub const CMPDF2: Callee = Callee {
        addr: 0x0041_2500,
        f: ee::s15::__cmpdf2,
    };

    /// `void *memset(void*, int, size_t)` (0x416210).
    pub const MEMSET: Callee = Callee {
        addr: 0x0041_6210,
        f: ee::s15::memset,
    };

    /// `char *_dtoa_r(reent*, double, int, int, int*, int*, char**)`
    /// (generated, big).
    pub const DTOA_R: Callee = Callee {
        addr: 0x0042_2780,
        f: ee::s15::_dtoa_r,
    };

    /// `void *_realloc_r(reent*, void*, size_t)` (generated).
    pub const REALLOC_R: Callee = Callee {
        addr: 0x0042_1f20,
        f: ee::s15::_realloc_r,
    };

    /// `double __subdf3(double, double)` (generated).
    pub const SUBDF3: Callee = Callee {
        addr: 0x0041_1f70,
        f: ee::s15::__subdf3,
    };

    /// `int _mprec_log10(int)` (generated).
    pub const MPREC_LOG10: Callee = Callee {
        addr: 0x0042_14c0,
        f: ee::s15::_mprec_log10,
    };

    /// `char *print_e(double, int, int*, int*, char**, int)` (0x4216e8).
    pub const PRINT_E: Callee = Callee {
        addr: 0x0042_16e8,
        f: ee::s15::f_004216e8,
    };

    /// `double __adddf3(double, double)` (0x411f18).
    pub const ADDDF3: Callee = Callee {
        addr: 0x0041_1f18,
        f: ee::s15::__adddf3,
    };

    /// `float copysignf(float, float)` (0x40fb58): `|x|` with `y`'s sign.
    pub const COPYSIGNF: Callee = Callee {
        addr: 0x0040_fb58,
        f: ee::s15::copysignf,
    };
}

pub(crate) mod table_callee {}

pub(crate) mod lens {}

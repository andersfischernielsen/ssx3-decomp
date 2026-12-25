//! `src/camera/trigger/cameratriggerfactory.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `lw` (sign-extended).
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::Callee;
    use super::ee;

    pub const RESET_FOR_RIDER: Callee = Callee {
        addr: 0x0016_6c60,
        f: ee::s02::f_00166c60,
    };

    pub const INIT_FROM_RIDER: Callee = Callee {
        addr: 0x0016_6550,
        f: ee::s02::f_00166550,
    };
}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// VU0 matrix helpers, inlined in the two camera functions below. Every one of
// them issues the original's COP2 macro operations (same destination and
// source registers, same order), because the VU0 register file is still
// observable when the function returns.

// ---------------------------------------------------------------------------
// Camera sphere trigger.

// ---------------------------------------------------------------------------
// Camera algorithm.

// ---------------------------------------------------------------------------
// Camera object helpers.

// ---------------------------------------------------------------------------
// Chase-camera algorithms (camera/trigger/cameratriggerfactory.cpp).

// ---------------------------------------------------------------------------
// Camera algorithms.

// ---------------------------------------------------------------------------
// Address helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// `a + off` sign-extended (`addiu`).
#[inline(always)]
pub(crate) fn ofs(a: u32, off: i32) -> u32 {
    a.wrapping_add(off as u32)
}

/// A `gp`-relative global address.
#[inline(always)]
pub(crate) fn gpa(c: &Cpu, off: i32) -> u32 {
    ofs(c.g[GP][0] as u32, off)
}

/// The current stack pointer.
#[inline(always)]
pub(crate) fn spv(c: &Cpu) -> u32 {
    c.g[SP][0] as u32
}

/// `addiu sp, sp, -n`.
#[inline(always)]
pub(crate) fn open(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(n));
}

/// `lw` of `base + off`.
#[inline(always)]
pub(crate) fn lw_at(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr(at(base as u32, off)).lw(c)
}

/// `lh` of `base + off`.
#[inline(always)]
pub(crate) fn lh_at(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr(at(base as u32, off)).lh(c)
}

/// `lwc1 f, addr`.
#[inline(always)]
pub(crate) fn ldf(c: &mut Cpu, f: usize, addr: u32) -> FpuF32 {
    c.lwc1(f, addr);
    FpuF32(c.f[f])
}

// ---------------------------------------------------------------------------
// Chase-camera algorithm resets.

/// Where a `<X>ChaseCameraAlgorithm_ResetForRider` gets its two distance
/// constants.
#[derive(Clone, Copy)]
pub(crate) enum BackHeight {
    /// `back = *(gp + off)`, `down = 150.0`.
    Gp(i32),
    /// Post-race: `back = down = 100.0`.
    #[allow(dead_code)]
    Hundred,
}

/// Shared body of the seven `<X>ChaseCameraAlgorithm_ResetForRider` leaves
/// (0x168f60, 0x176ce0, 0x176fe0, 0x1772e0, 0x177588, 0x178e90): the camera
/// controller at `*(this+0x30)` owns the rider at `+4`; the rider's current
/// algorithm id is asked through the `+0x6c0` vtable slot, and when it is
/// still `rider`, the algorithm is reset for that rider and re-initialised
/// from it (back distance / height), then the target's current-algorithm
/// slot is notified.
pub(crate) fn chase_reset_for_rider(c: &mut Cpu, entry: u32, variant: BackHeight) -> Flow {
    c.cycles += 16;
    open(c, 0x30);
    let sp0 = spv(c);
    c.sq(16, at(sp0, 0x20));
    c.sq(17, at(sp0, 0x10));
    let this = c.g[A0][0];
    c.g[S0][0] = this;
    let rider = c.g[A1][0];
    c.g[S1][0] = rider;
    c.sd(sp0, c.g[RA][0]);

    let target = lw_at(c, this, 0x30);
    c.g[V0][0] = target;
    let obj = lw_at(c, target, 0x4);
    c.g[A0][0] = obj;
    let vt = lw_at(c, obj, 0x6c0);
    c.g[V1][0] = vt;
    c.g[A0][0] = sx(at(obj as u32, 0x6c0));
    c.g[A1][0] = lh_at(c, vt, 0x38);
    c.g[V0][0] = lw_at(c, vt, 0x3c);
    let func = c.g[V0][0] as u32;
    c.g[A0][0] = sx(at(c.g[A0][0] as u32, c.g[A1][0] as u32));
    call_ptr(c, func, entry + 0x38)?;
    if c.g[S1][0] != c.g[V0][0] {
        c.lq(16, at(sp0, 0x20));
    } else {
        c.cycles += 14;
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        callee::RESET_FOR_RIDER.call(c, entry + 0x4c)?;
        match variant {
            BackHeight::Gp(off) => {
                let a = gpa(c, off);
                ldf(c, 12, a);
                c.g[AT][0] = 0x4396_0000;
                c.mtc1(1, 13);
            }
            BackHeight::Hundred => {
                c.g[AT][0] = 0x42c8_0000;
                c.mtc1(1, 12);
                c.mov_s(13, 12);
            }
        }
        c.g[A0][0] = c.g[S0][0];
        callee::INIT_FROM_RIDER.call(c, entry + 0x60)?;
        let a0 = lw_at(c, c.g[S0][0], 0x10);
        c.g[V0][0] = a0;
        c.g[A0][0] = lh_at(c, a0, 0x28);
        c.g[V1][0] = lw_at(c, a0, 0x2c);
        let func = c.g[V1][0] as u32;
        c.g[A0][0] = sx(at(c.g[S0][0] as u32, c.g[A0][0] as u32));
        call_ptr(c, func, entry + 0x74)?;
        c.lq(16, at(sp0, 0x20));
    }
    c.cycles += 4;
    c.lq(17, at(sp0, 0x10));
    c.g[RA][0] = c.ld(sp0);
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(sp0, 0x30));
    c.pc = ra;
    Ok(())
}

// ---------------------------------------------------------------------------
// Debug menu.

// ---------------------------------------------------------------------------
// `BoundedCameraAlgorithmBase_ctor` (0x173208): run the rider-camera base
// constructor, install the vtable and the bounded-camera defaults, and return
// the object.

// ---------------------------------------------------------------------------
// `DebugMenu_FindPrevItem` (0x17a2c8): walk the menu ring backwards from
// `start + count - 1`, returning the first item the dispatch callback accepts
// (or -1).

// ---------------------------------------------------------------------------
// `SuperpipeChaseCameraAlgorithm_ResetForRider` (0x178938): if the rider's
// camera target id matches, recompute the desired eye and look-at, reset the
// chase camera for the rider and initialise it with the superpipe distances.

// ---------------------------------------------------------------------------
// Camera trigger bounds.

// ---------------------------------------------------------------------------
// Camera trigger action reader.

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p_8(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Frame slots. The first four words double as the child descriptor the
// recursion receives in `t1`, so they are written by the box tests.

// The twelve box/cell tests, in the order the original computes them:
// "the low/high half of the cell on this axis overlaps the box", then
// "the low/high half lies wholly inside the box".

// ---------------------------------------------------------------------------
// The function.

// ---------------------------------------------------------------------------
// Default_3ChaseCameraAlgorithm_Update (0x176e10)

// ---------------------------------------------------------------------------
// CameraTrigger_ReadAction (0x001712b0)

// ---------------------------------------------------------------------------
// CameraTrigger_ReadSphereTriggerData (0x172fe0)

/// `void Default_3ChaseCameraAlgorithm_dtor(self)` (0x176da8): sets the
/// vtable (0x45ca38) at `+0x10`, then runs the base destructor
/// (`ChaseCameraAlgorithm_dtor`, 0x162458).
pub fn default_3_chase_camera_algorithm_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x46_0000;
        frame.save_ra(c, 0);
        c.g[V1][0] = c.g[A0][0];
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x35c8));
        Addr(r32(c, V1).wrapping_add(0x10)).sw(c, c.g[V0][0]);
        call_ptr(c, 0x0016_2458, 0x0017_6dc4)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fakes::vtable;

    use crate::difftest::DATA;
    use crate::difftest::Rng;

    pub(crate) use crate::game::camera::camera::mid_left_chase_camera_reset_for_rider;

    use ssx3_ee as ee;

    // ------------------------------------------------------- camera objects

    // ------------------------------------------------------------------
    // Chase cameras.

    /// The shared camera-algorithm fixture: `this` at DATA, the rider target at
    /// DATA+0x100, the rider object at DATA+0x200 and the notify object at
    /// DATA+0x300, all slots pointing at the fake. `equal` picks the branch
    /// where the rider's current algorithm id still answers `rider`.
    pub(crate) fn camera_case(c: &mut Cpu, r: &mut Rng, equal: bool, rider: u64) {
        c.g[A0][0] = sx(DATA);
        c.g[A1][0] = rider;
        let vt_target = vtable(c, r, &[0x20]);
        let vt_rider = vtable(c, r, &[0x38]);
        c.bus.write32(DATA + 0x30, DATA + 0x100);
        c.bus.write32(DATA + 0x100, vt_target);
        c.bus.write32(DATA + 0x104, DATA + 0x200);
        c.bus.write32(DATA + 0x200 + 0x6c0, vt_rider);
        c.bus.write32(DATA + 0x10, DATA + 0x300);
        c.bus.write16(DATA + 0x300 + 0x28, 0);
        c.bus.write32(DATA + 0x300 + 0x2c, FAKE);
        c.bus.write32(
            LOG_RESULTS,
            if equal {
                rider as u32
            } else {
                rider as u32 ^ 1
            },
        );
        // ResetForRider's own current-id check answers a different id, so it
        // bails out before touching the rider.
        c.bus.write32(LOG_RESULTS + 4, 0x55);
    }

    macro_rules! camera_test {
        ($name:ident, $generated:path, $hand:path, $salt:expr) => {
            #[test]
            fn $name() {
                check($generated, $hand, 40, &|c, seed| {
                    let mut r = machine(c, seed, $salt, 4);
                    camera_case(c, &mut r, seed % 2 == 0, 3);
                });
            }
        };
    }

    camera_test!(
        mid_left_chase_camera_reset_for_rider_matches,
        ee::s02::f_00168f60__generated,
        mid_left_chase_camera_reset_for_rider,
        0x168f60
    );

    // ------------------------------------------------------------ debug menu

    // ----------------------------------------------------------- debug menu

    // --- ChaseCameraAlgorithm_GatherRiderState ----------------------------

    use ssx3_ee_rt::Cpu;

    // ----------------------------------------------------------------------
    // CameraTrigger_ReadSphereTriggerData

    // Fixture objects (clear of the fakes' log at DATA+0x100000, of the oc736
    // fixture objects at DATA+0x200000.. and of the pointers the fakes return).

    // ---- DebugMenu_ParseWorldListFile ------------------------------------
}

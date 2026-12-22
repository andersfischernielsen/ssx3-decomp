//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-13`): the superpipe chase-camera destructor and the
//! post-race chase-camera destructor.
//!
//! Both destructors install the derived class's method table at `this + 0x10` and tail-call the
//! shared base destructor `ChaseCameraAlgorithm_dtor(this, flags)` (0x162458), which remains a
//! `call_ptr` by address so the call logs match the old bodies'. The incoming `flags` lane is
//! forwarded in all 64 bits, and the callee's whole 64-bit `v0` is returned unchanged.
//!
//! Held (not installed; Rule 4, legacy callee-written scratch read back):
//! - `SpokeChaseCameraAlgorithm_ResetForRider` (0x1783e0): the target's virtual slots (`+0x20`,
//!   `+0x18`), `SpokeChaseCameraAlgorithm_ComputeDesiredEye` (0x177fc0) and
//!   `SpokeChaseCameraAlgorithm_GetFocusPoint` (0x177ef8) write hidden-return vec4s into the
//!   caller's frame at frame+0x00..0x0f and frame+0x10..0x1f, which are read back and passed on
//!   (the slot `+0x18` vector is handed to `ComputeDesiredEye` in `a2`). Frontier:
//!   frame+0x00..0x1f.
//! - `SuperpipeChaseCameraAlgorithm_ComputeDesiredEye` (0x1785f0): the target's virtual `GetPos`
//!   slot (`+0x8`/`+0xc`) writes its hidden-return vec4 into frame+0x20..0x2f, read back to form
//!   the relative direction. Frontier: frame+0x20..0x2f.
//! - `SuperpipeChaseCameraAlgorithm_ComputeLookAt` (0x178758): the same virtual `GetPos` slot
//!   writes its hidden-return vec4 into frame+0x00..0x0f, read back before the up-vector add.
//!   Frontier: frame+0x00..0x0f.
//! - `SuperpipeChaseCameraAlgorithm_Update` (0x1787e0): legacy
//!   `SuperpipeChaseCameraAlgorithm_ComputeDesiredEye` (0x1785f0) and
//!   `SuperpipeChaseCameraAlgorithm_ComputeLookAt` (0x178758) write hidden-return vec4s into
//!   frame+0x70..0x7f, read back into `this + 0x40` and `this + 0x20`. Frontier:
//!   frame+0x70..0x7f (legacy `GatherRiderState` also fills its `sCamInfo` at frame+0x00..0x67,
//!   though this body does not read it back).
//! - `Post_Race_1ChaseCameraAlgorithm_ctor` (0x1789e8): the rider's virtual slots (`+0x18`,
//!   `+0x20`) write hidden-return direction vectors into frame+0x10..0x1f, frame+0x00..0x0f
//!   (fallback) and frame+0x20..0x2f, all read back and normalised. Frontier:
//!   frame+0x00..0x2f.
//!
//! Not reproduced on purpose: cycle charges, stack frames, register leftovers (`v1`/`s0`), and
//! the stale argument registers the base destructor does not read. Kernel services: none.

use crate::abi::{arg, arg64, set_reg};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `ChaseCameraAlgorithm_dtor(this, flags)` (0x162458).
const CHASE_CAMERA_ALGORITHM_DTOR: u32 = 0x0016_2458;

// --- Guest data. -------------------------------------------------------------------------------

/// The image base the vtables are formed from (`0x460000 - offset`).
const TABLE_BASE: u32 = 0x0046_0000;
/// `SuperpipeChaseCameraAlgorithm`'s method table (`0x460000 - 0x33b0`).
const SUPERPIPE_CHASE_VTABLE: u32 = TABLE_BASE - 0x33b0;
/// `Post_Race_1ChaseCameraAlgorithm`'s method table (`0x460000 - 0x3428`).
const POST_RACE_CHASE_VTABLE: u32 = TABLE_BASE - 0x3428;

/// An algorithm's method-table pointer word.
const ALGORITHM_VTABLE: u32 = 0x10;

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Shared destructor body: install `vtable` at `this + 0x10` (leaving its sign-extended word in
/// `v0`, as the old body does) and call the base destructor with the whole 64-bit `flags` lane;
/// return the callee's full 64-bit `v0`.
fn chase_algorithm_deleting_dtor(c: &mut Cpu, this: u32, flags: u64, vtable: u32) -> R<u64> {
    set_reg(c, V0, sx(vtable));
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), vtable);
    c.g[A0][0] = sx(this);
    c.g[A1][0] = flags;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, CHASE_CAMERA_ALGORITHM_DTOR, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `void SuperpipeChaseCameraAlgorithm_dtor(SuperpipeChaseCameraAlgorithm* this, uint flags)`
/// (0x178588): vtable `D_0045CC50` at `+0x10`, then `ChaseCameraAlgorithm_dtor(this, flags)`.
pub fn superpipe_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_algorithm_deleting_dtor(c, this, flags, SUPERPIPE_CHASE_VTABLE)
}

/// `void Post_Race_1ChaseCameraAlgorithm_dtor(Post_Race_1ChaseCameraAlgorithm* this,
/// uint flags)` (0x178b70): vtable `D_0045CBD8` at `+0x10`, then
/// `ChaseCameraAlgorithm_dtor(this, flags)`.
pub fn post_race_1_chase_camera_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_algorithm_deleting_dtor(c, this, flags, POST_RACE_CHASE_VTABLE)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_superpipe_chase_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = superpipe_chase_camera_algorithm_dtor(c, this, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_post_race_1_chase_camera_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = post_race_1_chase_camera_dtor(c, this, arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name). The five camera methods listed in
/// the header are held (not installed).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_8588,
        a_superpipe_chase_camera_algorithm_dtor,
        "SuperpipeChaseCameraAlgorithm_dtor",
    ),
    (
        0x0017_8b70,
        a_post_race_1_chase_camera_dtor,
        "Post_Race_1ChaseCameraAlgorithm_dtor",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_13`).
    const GATE: u32 = DATA + 0x4810;
    const MAGIC: u32 = 0x5e32_0012;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const OBJ: u32 = FIX + 0x100;
    const RESULT: u32 = FIX + 0x300;

    /// Gated `ChaseCameraAlgorithm_dtor(this, flags)` fake: its answer uses both arguments and
    /// carries nonzero upper 32 bits, so a narrowed or dropped lane shows up in RAM.
    fn fake_chase_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_chase_dtor),
                ssx3_ee::s01::f_00162458__generated,
            );
        }
        let this = c.g[A0][0];
        let flags = c.g[A1][0];
        let v = 0x9e37_79b9_7f4a_7c15u64
            ^ this.wrapping_mul(0x0000_0001_0000_01b3)
            ^ flags.rotate_left(17);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162458),
            fake_chase_dtor,
            prev_cell(fake_chase_dtor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_superpipe_dtor(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s02::f_00178588__generated);
    }

    fn typed_superpipe_dtor(c: &mut Cpu) {
        store_v0(c, a_superpipe_chase_camera_algorithm_dtor);
    }

    fn old_post_race_dtor(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s02::f_00178b70__generated);
    }

    fn typed_post_race_dtor(c: &mut Cpu) {
        store_v0(c, a_post_race_1_chase_camera_dtor);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Fixture: random object bytes, and flags covering zero, odd/even, sign-bit and noncanonical
    /// 64-bit high words so the whole forwarded `a1` lane and the full `v0` answer are exercised.
    fn fixture_dtor(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        const FLAGS: [u64; 8] = [
            0,
            1,
            2,
            0xffff_ffff,
            0x8000_0000,
            0x1234_5678,
            0xdead_beef_0000_0001,
            0x0000_0001_ffff_fffe,
        ];
        fill(c, r, OBJ, 0x40 / 4);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = FLAGS[(r.next_u32() as usize) % FLAGS.len()];
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// Straight-line destructor (no branches): vtable `D_0045CC50` at `+0x10` and the base
    /// destructor called with `(this, flags)`; the whole 64-bit callee result is kept.
    #[test]
    fn superpipe_chase_camera_algorithm_dtor_boundary() {
        run(
            old_superpipe_dtor,
            typed_superpipe_dtor,
            0x0017_8588,
            &fixture_dtor,
        );
    }

    /// Straight-line destructor (no branches): vtable `D_0045CBD8` at `+0x10` and the base
    /// destructor called with `(this, flags)`; the whole 64-bit callee result is kept.
    #[test]
    fn post_race_1_chase_camera_dtor_boundary() {
        run(
            old_post_race_dtor,
            typed_post_race_dtor,
            0x0017_8b70,
            &fixture_dtor,
        );
    }
}

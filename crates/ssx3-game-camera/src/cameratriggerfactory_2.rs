//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-2`): `BoundedCameraAlgorithm_Reset` (0x1747a0).
//!
//! The algorithm stays in guest RAM where the register-level code reads it, through named
//! offsets: its method table at `+0x10` and its camera target at `+0x30`. The target's rider (its
//! owner, `+0x4`) is read through `camera_target::target_rider` (typed state, adopted in
//! `GameCamera_Init`). The owner's rider object at `+0x6c0` has its method table in its first word. Both
//! virtual methods (the rider's current algorithm, slot 7, and the algorithm's own notify, slot
//! 3) are still register-level, so they are called through `gcall` at the function pointers read
//! from those tables. The reads keep the old body's order: the algorithm's `this` delta and its
//! method table are read before the first call, and the notify function pointer after it.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and callee-saved spills, and
//! the stale `a1`/`a2` registers the old body left at the rider call. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;

type R<T> = Result<T, Unwound>;

// --- Objects and method-table slots. ---------------------------------------------------------

/// The algorithm's method table (`+0x10`) and camera target (`+0x30`).
const SELF_VTABLE: u32 = 0x10;
const SELF_TARGET: u32 = 0x30;
/// The camera target's owner (`+0x4`, `RiderCameraTarget::rider`; only fixtures write it raw).
#[cfg(test)]
const TARGET_OWNER: u32 = 0x4;
/// The rider object sits at `owner + 0x6c0` and its method table is its first word.
const RIDER_OBJECT: u32 = 0x6c0;
/// A v-table entry is `{ i16 delta; i16; fn }` (8 bytes, the function pointer at `+4`).
const SLOT_BYTES: u32 = 8;
const ENTRY_FN: u32 = 4;
/// The rider's current algorithm (`slot 7`, byte offset `0x38`) and the algorithm's notify
/// (`slot 3`, byte offset `0x18`).
const SLOT_CURRENT_ALGORITHM: u32 = 7;
const SLOT_NOTIFY: u32 = 3;

// --- BoundedCameraAlgorithm_Reset (0x1747a0). -------------------------------------------------

/// `void BoundedCameraAlgorithm_Reset(BoundedCameraAlgorithm* self)` (0x1747a0): ask the
/// target owner's rider object for its current algorithm (virtual slot 7) and pass it to the
/// algorithm's notify method (virtual slot 3) on `self + delta`.
fn bounded_camera_algorithm_reset(c: &mut Cpu, this: u32) -> R<()> {
    let self_vtable = c.lw(this.wrapping_add(SELF_VTABLE)) as u32;
    let target = c.lw(this.wrapping_add(SELF_TARGET)) as u32;
    let notify_slot = self_vtable.wrapping_add(SLOT_NOTIFY * SLOT_BYTES);
    let self_delta = c.lh(notify_slot) as u32;
    let owner = target_rider(c, target);
    let adjusted_self = this.wrapping_add(self_delta);
    let rider_object = owner.wrapping_add(RIDER_OBJECT);
    let rider_vtable = c.lw(rider_object) as u32;
    let current_slot = rider_vtable.wrapping_add(SLOT_CURRENT_ALGORITHM * SLOT_BYTES);
    let rider_delta = c.lh(current_slot) as u32;
    let current_fn = c.lw(current_slot.wrapping_add(ENTRY_FN)) as u32;
    let current = gcall(c, current_fn, [rider_object.wrapping_add(rider_delta)])?;
    let notify_fn = c.lw(notify_slot.wrapping_add(ENTRY_FN)) as u32;
    gcall(c, notify_fn, [adjusted_self, current])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Restore the caller's return address on success (a callee that unwound leaves its own
/// `pc`/`ra` untouched); `v0` keeps the last callee's answer.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bounded_camera_algorithm_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_reset(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0017_47a0,
    a_bounded_camera_algorithm_reset,
    "BoundedCameraAlgorithm_Reset",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, fill, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{A0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_2`).
    const GATE: u32 = DATA + 0x4760;
    const MAGIC: u32 = 0x5e32_0007;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    /// The algorithm, its method table, its camera target, the target's owner (with the rider
    /// object at `OWNER + RIDER_OBJECT`) and the rider's method table.
    const OBJ: u32 = FIX + 0x100;
    const OBJ_VT: u32 = FIX + 0x200;
    const TARGET: u32 = FIX + 0x300;
    const OWNER: u32 = FIX + 0x1000;
    const RIDER_VT: u32 = FIX + 0x2000;
    const ENTRY: u32 = 0x0017_47a0;
    /// Synthetic fixture targets for the two virtual slots (below the translated code, so the
    /// machine's `miss` hook logs and answers them).
    const NOTIFY_FAKE: u32 = fakes::FAKE;
    const CURRENT_FAKE: u32 = fakes::FAKE + 0x10;

    fn prepare(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, OBJ, 0x40 / 4);
        fill(c, &mut r, OBJ_VT, 0x80 / 4);
        fill(c, &mut r, TARGET, 0x40 / 4);
        fill(c, &mut r, OWNER, 0x700 / 4);
        fill(c, &mut r, RIDER_VT, 0x80 / 4);
        c.bus.write32(OBJ + SELF_VTABLE, OBJ_VT);
        c.bus.write32(OBJ + SELF_TARGET, TARGET);
        c.bus.write32(TARGET + TARGET_OWNER, OWNER);
        c.bus.write32(OWNER + RIDER_OBJECT, RIDER_VT);
        // Deltas: zero, positive, negative and sign-extended values.
        let deltas: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x40, -0x80, 0x100];
        let notify_delta = deltas[seed as usize % deltas.len()];
        let current_delta = deltas[(seed as usize / 2 + 3) % deltas.len()];
        let notify_slot = OBJ_VT + SLOT_NOTIFY * SLOT_BYTES;
        c.bus.write16(notify_slot, notify_delta as u16);
        c.bus.write32(notify_slot + ENTRY_FN, NOTIFY_FAKE);
        let current_slot = RIDER_VT + SLOT_CURRENT_ALGORITHM * SLOT_BYTES;
        c.bus.write16(current_slot, current_delta as u16);
        c.bus.write32(current_slot + ENTRY_FN, CURRENT_FAKE);
        c.g[A0][0] = sx(OBJ);
        // Half the seeds: the target is a live typed object with a wrong rider word behind it.
        maybe_stale::<RiderCameraTarget>(c, &mut r, TARGET);
    }

    fn old_reset(c: &mut Cpu) {
        ssx3_ee::s02::f_001747a0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_reset(c: &mut Cpu) {
        a_bounded_camera_algorithm_reset(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `BoundedCameraAlgorithm_Reset` against the generated body.
    ///
    /// Straight-line (no branches): every seed runs both virtual calls — the rider's current
    /// algorithm (slot 7 at `+0x38`/`+0x3c`) and the algorithm's notify (slot 3 at
    /// `+0x18`/`+0x1c`, its function pointer read after the first call) — with zero, positive
    /// and negative deltas. Other method-table slots hold random fixture words. Half the seeds read
    /// the target's rider from a live typed object.
    #[test]
    fn bounded_camera_algorithm_reset_boundary() {
        fakes::boundary(old_reset, new_reset, SEEDS, &|c, seed| {
            prepare(c, seed);
        });
    }
}

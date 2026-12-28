//! `cRiderCameraTarget` (tag "RiderCameraTarget", an 8-byte `MEM_Pool8Alloc` block), the chase
//! camera's target, as typed state (`docs/plans/typed-state.md`).
//!
//! `cRiderCameraTarget : cCameraTarget` (`include/camera/camera.h`): the vptr at `+0x0` (the
//! 26 virtual getters, vtable `0x45b7a8`) and the rider at `+0x4`. `GameCamera_Init` (0x15de60,
//! `cCamera::init`) allocates one per camera (`EA_MemAllocNamed(8, "RiderCameraTarget")`),
//! stores the vptr, then the rider, and hands it to the chase controller (`+0x20`) and the
//! rider camera algorithm. `GameCamera_SetTargetRider` (0x15edc8,
//! `switchChaseControllerTargetRider`) changes the rider. The getters (`RiderCameraTarget_*`),
//! the chase algorithms and `cAngerFX_Update` read it from crates camera and visualfx.
//!
//! The struct is partial: only the rider is typed; the vptr stays raw (the virtual calls read
//! it). Adopt the target in `GameCamera_Init` after its vptr store, then set the rider through
//! it. Readers are keyed by the target address: the typed object when one lives there, else the
//! guest word; they never adopt.

use ssx3_ee_rt::Cpu;

/// The class vtable `GameCamera_Init` stores at `+0x0`.
pub const RIDER_CAMERA_TARGET_VTABLE: u32 = 0x0045_b7a8;
/// The allocation tag ("RiderCameraTarget").
pub const RIDER_CAMERA_TARGET_TAG: u32 = 0x0045_b790;

ssx3_ee_rt::guest_struct! {
    /// `cRiderCameraTarget`.
    pub struct RiderCameraTarget: 0x8 {
        0x04 =>
            /// `Rider`: the `cRider` the camera follows.
            pub rider: u32,
    }
    partial: true
}

/// Adopt the target at `at`, just allocated (after its vptr store).
pub fn adopt_rider_camera_target(c: &mut Cpu, at: u32) -> &mut RiderCameraTarget {
    c.object::<RiderCameraTarget>(at)
}

/// Read the target at `at` (typed when live, else the guest word).
pub fn read_rider_camera_target<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&RiderCameraTarget) -> R,
) -> R {
    c.read_object(at, f)
}

/// Change the target at `at` (typed when live, else the guest word).
pub fn with_rider_camera_target<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&mut RiderCameraTarget) -> R,
) -> R {
    c.with_view(at, f)
}

/// The rider of the target at `at` (`*(target + 4)`).
pub fn target_rider(c: &mut Cpu, at: u32) -> u32 {
    read_rider_camera_target(c, at, |t| t.rider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::GuestObject;

    const TARGET: u32 = 0x0010_0000;

    #[test]
    fn layout() {
        RiderCameraTarget::check_layout();
        assert_eq!(RiderCameraTarget::SIZE, 8);
        assert!(RiderCameraTarget::PARTIAL);
    }

    /// The view stores the rider and nothing else.
    #[test]
    fn the_view_round_trips_the_rider_only() {
        let mut c = Cpu::detached();
        c.bus.write32(TARGET, 0x1111_1111);
        c.bus.write32(TARGET + 4, 0x2222_2222);
        let v = RiderCameraTarget::load(&mut c.bus, TARGET);
        assert_eq!(v.rider, 0x2222_2222);
        c.bus.write_bytes(TARGET, &[0; 8]);
        v.store(&mut c.bus, TARGET);
        assert_eq!(c.bus.read32(TARGET), 0);
        assert_eq!(c.bus.read32(TARGET + 4), 0x2222_2222);
    }

    /// A live target writes its rider back on free; the vptr stays as raw code has it.
    #[test]
    fn a_live_target_keeps_the_vptr_raw() {
        let mut c = Cpu::detached();
        c.note_block(TARGET, 8);
        c.bus.write32(TARGET, RIDER_CAMERA_TARGET_VTABLE);
        adopt_rider_camera_target(&mut c, TARGET).rider = 0x0060_0000;
        assert_eq!(target_rider(&mut c, TARGET), 0x0060_0000);
        with_rider_camera_target(&mut c, TARGET, |t| t.rider = 0x0060_1000);
        c.bus.write32(TARGET, 0x0045_0000);
        c.free_block(TARGET);
        assert_eq!(c.bus.read32(TARGET), 0x0045_0000);
        assert_eq!(c.bus.read32(TARGET + 4), 0x0060_1000);
        // Without a live object the reads and views use the guest word.
        assert_eq!(target_rider(&mut c, TARGET), 0x0060_1000);
        with_rider_camera_target(&mut c, TARGET, |t| t.rider = 7);
        assert_eq!(c.bus.read32(TARGET + 4), 7);
    }
}

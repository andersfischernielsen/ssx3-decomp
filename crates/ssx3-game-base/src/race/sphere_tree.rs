//! `cRiderSphereTree`, the rider's collision spheres (0x2b0 bytes, `Rider::sphere_tree`): up to
//! 20 spheres on the skeleton's bones and their bound.
//!
//! The declaration below is generated from the reference header (`tools/gen_guest_struct.py
//! tools/guest_specs/sphere_tree.json`; regenerate it, do not edit it by hand). It is `partial`: it
//! owns its named fields only; the bytes the reference does not name (`unk_*`) stay guest.
//!
//! Accessors go through [`read_sphere_tree`] and [`with_sphere_tree`]: the typed object when one lives at the
//! address, else a value loaded from the block for that access (and written straight back).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// `tSphereList`.
    pub struct SphereList: 0x20 {
        0x000 =>
            /// `cen` [O]
            pub cen: [f32; 4],
        0x010 =>
            /// `rad` [O]
            pub rad: f32,
        0x014 =>
            /// `bone` [O]
            pub bone: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cRiderSphereTree` (0x2b0 bytes): the rider's collision spheres (`Rider::sphere_tree`).
    pub struct RiderSphereTree: 0x2b0 {
        0x000 =>
            /// `bonePoses` [O]
            pub bone_poses: u32,
        0x010 =>
            /// `boundCen` [O]
            pub bound_cen: [f32; 4],
        0x020 =>
            /// `boundRad` [O]
            pub bound_rad: f32,
        0x024 =>
            /// `boundBone` [O]
            pub bound_bone: i32,
        0x028 =>
            /// `sphMask` [O]
            pub sph_mask: u32,
        0x02c =>
            /// `listLen` [O]
            pub list_len: i32,
        0x030 =>
            /// `sphList` [O] tSphereList[20] (0x280 bytes)
            pub sph_list: [SphereList; 20],
    }
    partial: true
}

/// Read the `RiderSphereTree` at `at`.
pub fn read_sphere_tree<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&RiderSphereTree) -> R) -> R {
    c.read_object::<RiderSphereTree, R>(at, f)
}

/// Change the `RiderSphereTree` at `at`.
pub fn with_sphere_tree<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut RiderSphereTree) -> R) -> R {
    c.with_view::<RiderSphereTree, R>(at, f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::RiderSphereTree::check_layout();
        assert_eq!(super::RiderSphereTree::SIZE, 0x2b0);
    }
}

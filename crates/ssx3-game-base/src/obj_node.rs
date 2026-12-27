//! The object nodes' own words as typed state (`docs/plans/typed-state.md`): one part per C++
//! base, each at the address where that base sits in the node's block.
//!
//! - [`NodePart`] at the node (`cObjNode`): type, flags, sort index and instance. The words
//!   before it (the list links and the vtable) stay guest: the links are walked over nodes of
//!   every class and over the bucket sentinels, and every virtual call reads the vtable.
//! - [`AnimNodePart`] at the `cAnimNode`, [`AnimObjectPart`] at the `cAnimObjectNode`.
//! - [`AnimFrame`] and [`FrameMatrix`] at each element of a node's frame array.
//!
//! Where the parts sit in the animated classes (block offsets):
//!
//! | class | `cAnimObjectNode` | `cAnimNode` | node |
//! | --- | --- | --- | --- |
//! | object, delta | +0x00 | +0x1c | +0x30 |
//! | combo | +0x18 | +0x34 | +0x48 |
//! | teeter | - | +0x30 | +0x44 |
//!
//! Only the node types in [`TYPED_NODE_TYPES`] are adopted; the readers here read the typed part
//! when one lives at the address, else the guest words, and never adopt.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// The words a `cObjNode` has after its links and vtable.
    pub struct NodePart: 0x1c {
        0x10 =>
            /// `tObjNodeType`.
            pub ty: i16,
        0x12 =>
            /// Bit 0: the root transform changed.
            pub flags: u16,
        0x14 =>
            /// The sort index (`SyncProcess` id).
            pub sort_index: u32,
        0x18 =>
            /// The instance record (`cInstanceNode::Instance`), whose `+0x0c` links back.
            pub instance: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// A `cAnimNode`'s own words; the move node at `+0x14..+0x40` is the node's parts.
    pub struct AnimNodePart: 0x50 {
        0x00 => pub curr_time: f32,
        0x04 => pub cache_time: f32,
        0x08 => pub frame_start: f32,
        0x0c => pub frame_end: f32,
        0x10 => pub mesh_velocity_dirty: u32,
        0x40 => pub num_anim_meshes: i32,
        0x44 =>
            /// The mesh matrices (`t4Matrix[num_anim_meshes]`, tag "AnimMats").
            pub anim_mats: u32,
        0x48 =>
            /// The frame array (`cMeshAnimFrame[]`, tag "IntersectInfo").
            pub anim_frames: u32,
        0x4c => pub mesh_velocity: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// A `cAnimObjectNode`'s own words.
    pub struct AnimObjectPart: 0x1c {
        0x00 => pub anim_type: i16,
        0x04 => pub active: u32,
        0x08 => pub complete: u32,
        0x0c => pub delay: i32,
        0x10 => pub speed: f32,
        0x14 => pub from_time: f32,
        0x18 => pub to_time: f32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// A `cAnimFrame`: the key cursor per channel, the action record and the evaluated values.
    /// Its vtable (`+0x84`) stays guest.
    pub struct AnimFrame: 0x84 {
        0x00 => pub seg: [u32; 16],
        0x40 => pub record: u32,
        0x44 => pub vals: [f32; 16],
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The matrix of a `cMeshAnimFrame` (its `cAnimFrame` is an [`AnimFrame`] at the same address).
    pub struct FrameMatrix: 0xd0 {
        0x90 => pub matrix: [f32; 16],
    }
    partial: true
}

/// The node types whose parts are typed: anim object, delta, combo and teeter, flag, particle,
/// hide, object and restore.
pub const TYPED_NODE_TYPES: [i16; 9] = [1, 2, 3, 4, 10, 13, 16, 17, 19];

/// Read the node at `node` (typed when its part lives, else the guest words).
pub fn read_node<R>(c: &mut Cpu, node: u32, f: impl FnOnce(&NodePart) -> R) -> R {
    c.read_object(node, f)
}

/// Change the node at `node` (typed when its part lives, else the guest words).
pub fn with_node<R>(c: &mut Cpu, node: u32, f: impl FnOnce(&mut NodePart) -> R) -> R {
    c.with_view(node, f)
}

/// The node's type.
pub fn node_type(c: &mut Cpu, node: u32) -> i16 {
    read_node(c, node, |n| n.ty)
}

/// The node's flags.
pub fn node_flags(c: &mut Cpu, node: u32) -> u16 {
    read_node(c, node, |n| n.flags)
}

/// Set the node's flags.
pub fn set_node_flags(c: &mut Cpu, node: u32, flags: u16) {
    with_node(c, node, |n| n.flags = flags);
}

/// The node's sort index.
pub fn node_sort_index(c: &mut Cpu, node: u32) -> u32 {
    read_node(c, node, |n| n.sort_index)
}

/// The node's instance record.
pub fn node_instance(c: &mut Cpu, node: u32) -> u32 {
    read_node(c, node, |n| n.instance)
}

/// Whether nodes of type `ty` have typed parts.
pub fn is_typed_node(ty: i16) -> bool {
    TYPED_NODE_TYPES.contains(&ty)
}

/// Adopt the node at `node` when its type (already written) is one of [`TYPED_NODE_TYPES`].
pub fn adopt_node(c: &mut Cpu, node: u32) -> bool {
    let typed = is_typed_node(node_type(c, node));
    if typed {
        c.object::<NodePart>(node);
    }
    typed
}

/// Read the anim node at `anim` (typed when live, else the guest words).
pub fn read_anim_node<R>(c: &mut Cpu, anim: u32, f: impl FnOnce(&AnimNodePart) -> R) -> R {
    c.read_object(anim, f)
}

/// Change the anim node at `anim` (typed when live, else the guest words).
pub fn with_anim_node<R>(c: &mut Cpu, anim: u32, f: impl FnOnce(&mut AnimNodePart) -> R) -> R {
    c.with_view(anim, f)
}

/// Read the anim object at `object` (typed when live, else the guest words).
pub fn read_anim_object<R>(c: &mut Cpu, object: u32, f: impl FnOnce(&AnimObjectPart) -> R) -> R {
    c.read_object(object, f)
}

/// Change the anim object at `object` (typed when live, else the guest words).
pub fn with_anim_object<R>(
    c: &mut Cpu,
    object: u32,
    f: impl FnOnce(&mut AnimObjectPart) -> R,
) -> R {
    c.with_view(object, f)
}

/// Read the frame at `frame` (typed when live, else the guest words).
pub fn read_frame<R>(c: &mut Cpu, frame: u32, f: impl FnOnce(&AnimFrame) -> R) -> R {
    c.read_object(frame, f)
}

/// Change the frame at `frame` (typed when live, else the guest words).
pub fn with_frame<R>(c: &mut Cpu, frame: u32, f: impl FnOnce(&mut AnimFrame) -> R) -> R {
    c.with_view(frame, f)
}

/// Read the matrix of the mesh frame at `frame` (typed when live, else the guest words).
pub fn read_frame_matrix<R>(c: &mut Cpu, frame: u32, f: impl FnOnce(&FrameMatrix) -> R) -> R {
    c.read_object(frame, f)
}

/// Change the matrix of the mesh frame at `frame` (typed when live, else the guest words).
pub fn with_frame_matrix<R>(c: &mut Cpu, frame: u32, f: impl FnOnce(&mut FrameMatrix) -> R) -> R {
    c.with_view(frame, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBJECT: u32 = 0x0010_0000;
    const SIZE: u32 = 0x100;

    fn pattern() -> Vec<u8> {
        (0..SIZE).map(|i| (i * 7 + 3) as u8).collect()
    }

    /// (`cAnimObjectNode`, `cAnimNode`, node) offsets per animated class.
    const ANIM_CLASSES: [(Option<u32>, u32, u32); 3] = [
        (Some(0), 0x1c, 0x30),
        (Some(0x18), 0x34, 0x48),
        (None, 0x30, 0x44),
    ];

    #[test]
    fn layouts() {
        NodePart::check_layout();
        AnimNodePart::check_layout();
        AnimObjectPart::check_layout();
        AnimFrame::check_layout();
        FrameMatrix::check_layout();
    }

    /// Every part of an animated class, written typed and released, changes its own words and
    /// leaves the rest of the block as it was.
    #[test]
    fn parts_inside_an_object_leave_their_neighbours_alone() {
        for (object, anim, node) in ANIM_CLASSES {
            let mut c = Cpu::detached();
            let bytes = pattern();
            c.bus.write_bytes(OBJECT, &bytes);
            let mut expect = bytes;
            let mut put = |at: u32, v: &[u8]| {
                expect[at as usize..at as usize + v.len()].copy_from_slice(v);
            };

            let n = c.object::<NodePart>(OBJECT + node);
            (n.ty, n.flags, n.sort_index, n.instance) = (3, 1, 0x55, 0x0040_0000);
            put(node + 0x10, &3i16.to_le_bytes());
            put(node + 0x12, &1u16.to_le_bytes());
            put(node + 0x14, &0x55u32.to_le_bytes());
            put(node + 0x18, &0x0040_0000u32.to_le_bytes());

            let a = c.object::<AnimNodePart>(OBJECT + anim);
            (a.curr_time, a.mesh_velocity_dirty, a.anim_frames) = (2.5, 1, 0x0041_0000);
            put(anim, &2.5f32.to_le_bytes());
            put(anim + 0x10, &1u32.to_le_bytes());
            put(anim + 0x48, &0x0041_0000u32.to_le_bytes());

            if let Some(object) = object {
                let o = c.object::<AnimObjectPart>(OBJECT + object);
                (o.anim_type, o.delay, o.to_time) = (-2, 9, 4.0);
                put(object, &(-2i16).to_le_bytes());
                put(object + 0x0c, &9i32.to_le_bytes());
                put(object + 0x18, &4.0f32.to_le_bytes());
                c.release_object(OBJECT + object);
            }
            assert_eq!(node_instance(&mut c, OBJECT + node), 0x0040_0000);
            assert_eq!(
                read_anim_node(&mut c, OBJECT + anim, |a| a.anim_frames),
                0x0041_0000
            );
            c.release_object(OBJECT + node);
            c.release_object(OBJECT + anim);
            assert_eq!(c.bus.read_bytes(OBJECT, expect.len()), expect);
        }
    }

    /// A frame's two parts share its address and keep to their own words.
    #[test]
    fn a_mesh_frame_holds_both_parts() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(OBJECT, &bytes);
        c.object::<AnimFrame>(OBJECT).record = 0x0042_0000;
        c.object::<FrameMatrix>(OBJECT).matrix[15] = 1.0;
        assert_eq!(read_frame(&mut c, OBJECT, |f| f.record), 0x0042_0000);
        assert_eq!(read_frame_matrix(&mut c, OBJECT, |f| f.matrix[15]), 1.0);
        c.release_object(OBJECT);
        let mut expect = bytes;
        expect[0x40..0x44].copy_from_slice(&0x0042_0000u32.to_le_bytes());
        expect[0xcc..0xd0].copy_from_slice(&1.0f32.to_le_bytes());
        assert_eq!(c.bus.read_bytes(OBJECT, expect.len()), expect);
    }

    /// The readers see the guest words when no part lives there, and adoption follows the type.
    #[test]
    fn readers_fall_back_and_adoption_follows_the_type() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(OBJECT, &pattern());
        c.bus.write16(OBJECT + 0x10, 6);
        c.bus.write32(OBJECT + 0x18, 0x0043_0000);
        assert_eq!(node_instance(&mut c, OBJECT), 0x0043_0000);
        assert!(!adopt_node(&mut c, OBJECT));
        assert!(c.live_object::<NodePart>(OBJECT).is_none());
        set_node_flags(&mut c, OBJECT, 1);
        assert_eq!(c.bus.read16(OBJECT + 0x12), 1);

        c.bus.write16(OBJECT + 0x10, 17);
        assert!(adopt_node(&mut c, OBJECT));
        set_node_flags(&mut c, OBJECT, 0);
        assert_eq!(node_flags(&mut c, OBJECT), 0);
        assert_eq!(node_sort_index(&mut c, OBJECT), c.bus.read32(OBJECT + 0x14));
    }

    /// A free of the block writes the parts back and drops them.
    #[test]
    fn parts_go_with_the_memory_around_them() {
        let mut c = Cpu::detached();
        c.note_block(OBJECT, SIZE);
        c.bus.write_bytes(OBJECT, &pattern());
        c.object::<NodePart>(OBJECT + 0x30).sort_index = 7;
        c.object::<AnimNodePart>(OBJECT + 0x1c).cache_time = 1.5;
        c.object::<AnimObjectPart>(OBJECT).active = 1;
        c.free_block(OBJECT);
        assert!(c.live_object::<NodePart>(OBJECT + 0x30).is_none());
        assert!(c.live_object::<AnimNodePart>(OBJECT + 0x1c).is_none());
        assert!(c.live_object::<AnimObjectPart>(OBJECT).is_none());
        assert_eq!(c.bus.read32(OBJECT + 0x44), 7);
        assert_eq!(c.bus.read32(OBJECT + 0x20), 1.5f32.to_bits());
        assert_eq!(c.bus.read32(OBJECT + 4), 1);
    }
}

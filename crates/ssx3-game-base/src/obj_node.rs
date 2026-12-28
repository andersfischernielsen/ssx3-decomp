//! The object nodes' own words as typed state (`docs/plans/typed-state.md`): one part per C++
//! base, each at the address where that base sits in the node's block.
//!
//! - [`NodePart`] at the node (`cObjNode`): type, flags, sort index and instance. The words
//!   before it (the list links and the vtable) stay guest: the links are walked over nodes of
//!   every class and over the bucket sentinels, and every virtual call reads the vtable.
//! - [`AnimNodePart`] at the `cAnimNode`, [`AnimObjectPart`] at the `cAnimObjectNode`.
//! - [`AnimFrame`] and [`FrameMatrix`] at each element of a node's frame array.
//! - [`NodeLinks`] at the node too: its bucket links (`+0x04`, `+0x08`). `unk_00` and the vtable
//!   still stay guest. [`Bucket`] and [`BucketMan`] are the bucket headers and the manager; the
//!   four sentinels of a bucket are `NodeLinks` at their own addresses.
//! - [`ModLink`] at every effect and rail modifier and at a modifier block's two list heads.
//! - [`BoundBox`] at the box a transform modifier or a multi node hands out by address.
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

// --- Bucket lists (`cObjNode` links, `tBucketHeader`, `cBucketMan`). ------------------------------

ssx3_ee_rt::guest_struct! {
    /// The links of a `cObjNode` in its bucket list. Keyed at the node (the same address as its
    /// [`NodePart`]); `unk_00` and the vtable at `+0x0c` stay guest.
    pub struct NodeLinks: 0x0c {
        0x04 =>
            /// `cObjNode::Next`: towards the bucket's `Tail` sentinel.
            pub next: u32,
        0x08 =>
            /// `cObjNode::Prev`: towards the `Head` sentinel.
            pub prev: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `tBucketHeader::Flags` (bit 0: the bucket sorts, new nodes go to the add list). The four
    /// sentinels after it (`Head` +0x04, `Tail` +0x14, `AddHead` +0x24, `AddTail` +0x34) are
    /// [`NodeLinks`] at their own addresses; their vtables stay guest.
    pub struct Bucket: 0x04 {
        0x00 => pub flags: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cBucketMan` (`gBucketMan`).
    pub struct BucketMan: 0x08 {
        0x00 => pub num_buckets: i32,
        0x04 =>
            /// `tBucketHeader[num_buckets]`.
            pub buckets: u32,
    }
}

/// `sizeof(tBucketHeader)`.
pub const BUCKET_SIZE: u32 = 0x44;
/// The `Head` sentinel of a bucket.
pub const BUCKET_HEAD: u32 = 0x04;
/// The `Tail` sentinel of a bucket.
pub const BUCKET_TAIL: u32 = 0x14;
/// The `AddHead` sentinel of a bucket.
pub const BUCKET_ADD_HEAD: u32 = 0x24;
/// The `AddTail` sentinel of a bucket.
pub const BUCKET_ADD_TAIL: u32 = 0x34;

/// The four sentinels of a bucket, as offsets from it.
pub const BUCKET_SENTINELS: [u32; 4] = [BUCKET_HEAD, BUCKET_TAIL, BUCKET_ADD_HEAD, BUCKET_ADD_TAIL];

/// The bucket `index` of the array at `buckets` (32-bit wrapping address arithmetic).
pub fn bucket_addr(buckets: u32, index: u32) -> u32 {
    buckets.wrapping_add(index.wrapping_mul(BUCKET_SIZE))
}

/// Read the links of the node at `node` (typed when live, else the guest words).
pub fn read_links<R>(c: &mut Cpu, node: u32, f: impl FnOnce(&NodeLinks) -> R) -> R {
    c.read_object(node, f)
}

/// Change the links of the node at `node` (typed when live, else the guest words).
pub fn with_links<R>(c: &mut Cpu, node: u32, f: impl FnOnce(&mut NodeLinks) -> R) -> R {
    c.with_view(node, f)
}

/// The node's `Next` link (`+0x04`).
pub fn node_next(c: &mut Cpu, node: u32) -> u32 {
    read_links(c, node, |l| l.next)
}

/// The node's `Prev` link (`+0x08`).
pub fn node_prev(c: &mut Cpu, node: u32) -> u32 {
    read_links(c, node, |l| l.prev)
}

/// Set the node's `Next` link.
pub fn set_node_next(c: &mut Cpu, node: u32, next: u32) {
    with_links(c, node, |l| l.next = next);
}

/// Set the node's `Prev` link.
pub fn set_node_prev(c: &mut Cpu, node: u32, prev: u32) {
    with_links(c, node, |l| l.prev = prev);
}

/// Adopt the links of the node (or sentinel) at `node`. Any node of any class joins a bucket:
/// the node types of [`TYPED_NODE_TYPES`] do not apply.
pub fn adopt_links(c: &mut Cpu, node: u32) {
    c.object::<NodeLinks>(node);
}

/// Write the links at `node` back and drop them (before a register-level body reads them).
pub fn release_links(c: &mut Cpu, node: u32) {
    c.release_object(node);
}

/// Read the bucket header at `bucket` (typed when live, else the guest words).
pub fn read_bucket<R>(c: &mut Cpu, bucket: u32, f: impl FnOnce(&Bucket) -> R) -> R {
    c.read_object(bucket, f)
}

/// Change the bucket header at `bucket` (typed when live, else the guest words).
pub fn with_bucket<R>(c: &mut Cpu, bucket: u32, f: impl FnOnce(&mut Bucket) -> R) -> R {
    c.with_view(bucket, f)
}

/// The bucket's flags.
pub fn bucket_flags(c: &mut Cpu, bucket: u32) -> u32 {
    read_bucket(c, bucket, |b| b.flags)
}

/// Set the bucket's flags.
pub fn set_bucket_flags(c: &mut Cpu, bucket: u32, flags: u32) {
    with_bucket(c, bucket, |b| b.flags = flags);
}

/// Adopt the bucket at `bucket`: its flags and the four sentinels' links.
pub fn adopt_bucket(c: &mut Cpu, bucket: u32) {
    c.object::<Bucket>(bucket);
    for sentinel in BUCKET_SENTINELS {
        adopt_links(c, bucket.wrapping_add(sentinel));
    }
}

/// Write the bucket's parts back and drop them.
pub fn release_bucket(c: &mut Cpu, bucket: u32) {
    c.release_object(bucket);
    for sentinel in BUCKET_SENTINELS {
        release_links(c, bucket.wrapping_add(sentinel));
    }
}

/// Read the bucket manager at `man` (typed when live, else the guest words).
pub fn read_bucket_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&BucketMan) -> R) -> R {
    c.read_object(man, f)
}

/// Change the bucket manager at `man` (typed when live, else the guest words).
pub fn with_bucket_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut BucketMan) -> R) -> R {
    c.with_view(man, f)
}

/// Adopt the bucket manager at `man`.
pub fn adopt_bucket_man(c: &mut Cpu, man: u32) {
    c.object::<BucketMan>(man);
}

/// Write the bucket manager back and drop it.
pub fn release_bucket_man(c: &mut Cpu, man: u32) {
    c.release_object(man);
}

// --- Modifier lists (`cEffectLink`, `cRailLink`). --------------------------------------------------

ssx3_ee_rt::guest_struct! {
    /// `cEffectLink` / `cRailLink`: the links of an effect or rail modifier (at the modifier's
    /// `+0x00`) and of a modifier block's two list heads ([`BLOCK_EFFECTS`], [`BLOCK_RAILS`]). The
    /// link vtable at `+0x08` stays guest.
    pub struct ModLink: 0x08 {
        0x00 => pub next: u32,
        0x04 => pub prev: u32,
    }
}

/// The effect list head of a modifier block (`tModifierBlock::Effect`).
pub const BLOCK_EFFECTS: u32 = 0x10;
/// The rail list head of a modifier block (`tModifierBlock::Rail`).
pub const BLOCK_RAILS: u32 = 0x1c;

/// Read the link at `link` (typed when live, else the guest words).
pub fn read_mod_link<R>(c: &mut Cpu, link: u32, f: impl FnOnce(&ModLink) -> R) -> R {
    c.read_object(link, f)
}

/// Change the link at `link` (typed when live, else the guest words).
pub fn with_mod_link<R>(c: &mut Cpu, link: u32, f: impl FnOnce(&mut ModLink) -> R) -> R {
    c.with_view(link, f)
}

/// The link's `next` word (`+0x00`).
pub fn mod_link_next(c: &mut Cpu, link: u32) -> u32 {
    read_mod_link(c, link, |l| l.next)
}

/// The link's `prev` word (`+0x04`).
pub fn mod_link_prev(c: &mut Cpu, link: u32) -> u32 {
    read_mod_link(c, link, |l| l.prev)
}

/// Set the link's `next` word.
pub fn set_mod_link_next(c: &mut Cpu, link: u32, next: u32) {
    with_mod_link(c, link, |l| l.next = next);
}

/// Set the link's `prev` word.
pub fn set_mod_link_prev(c: &mut Cpu, link: u32, prev: u32) {
    with_mod_link(c, link, |l| l.prev = prev);
}

/// Adopt the link at `link`.
pub fn adopt_mod_link(c: &mut Cpu, link: u32) {
    c.object::<ModLink>(link);
}

/// Write the link back and drop it.
pub fn release_mod_link(c: &mut Cpu, link: u32) {
    c.release_object(link);
}

// --- Bound boxes (`tBoundBox`). ----------------------------------------------------------------------

ssx3_ee_rt::guest_struct! {
    /// `tBoundBox`: the box a transform modifier or a multi node hands out by address
    /// (`getBoundBox`). Keyed at the box itself, so the pointer the game passes is the key.
    pub struct BoundBox: 0x20 {
        0x00 => pub min: [f32; 4],
        0x10 => pub max: [f32; 4],
    }
}

/// The box of a `cPositionModifier`, `cParentModifier`, `cSplineModifier` and
/// `cAvaSplineModifier` (checked against `avasplinemodifier.h`: `BoundBox` at `+0x10`).
pub const MODIFIER_BOX_AT: u32 = 0x10;
/// The box of a `cMagnetModifier`.
pub const MAGNET_BOX_AT: u32 = 0x20;
/// The box of a `tMultiNode`.
pub const NODE_BOX_AT: u32 = 0x30;

/// Read the box at `at` (typed when one lives there, else the guest bytes: stack, instance and
/// cell boxes fall back).
pub fn read_box<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&BoundBox) -> R) -> R {
    c.read_object(at, f)
}

/// Change the box at `at` (typed when one lives there, else the guest bytes).
pub fn with_box<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut BoundBox) -> R) -> R {
    c.with_view(at, f)
}

/// Adopt the box at `at`.
pub fn adopt_box(c: &mut Cpu, at: u32) {
    c.object::<BoundBox>(at);
}

/// Write the box back and drop it.
pub fn release_box(c: &mut Cpu, at: u32) {
    c.release_object(at);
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
        NodeLinks::check_layout();
        Bucket::check_layout();
        BucketMan::check_layout();
        ModLink::check_layout();
        BoundBox::check_layout();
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

    /// Bytes `[at, at + len)` as the pattern holds them.
    fn expected(bytes: &[u8], len: usize) -> Vec<u8> {
        bytes[..len].to_vec()
    }

    /// The helpers on bytes no part lives at (a view, written back at once), then on adopted parts.
    #[test]
    fn link_helpers_round_trip() {
        for adopt in [false, true] {
            let mut c = Cpu::detached();
            let bytes = pattern();
            c.bus.write_bytes(OBJECT, &bytes);
            let mut expect = expected(&bytes, SIZE as usize);
            let mut put = |at: usize, v: u32| expect[at..at + 4].copy_from_slice(&v.to_le_bytes());

            if adopt {
                adopt_links(&mut c, OBJECT);
                adopt_mod_link(&mut c, OBJECT + 0x40);
                adopt_box(&mut c, OBJECT + 0x80);
                adopt_bucket_man(&mut c, OBJECT + 0x60);
                c.object::<Bucket>(OBJECT + 0x70);
            }
            // Words the bytes held come back through the readers.
            assert_eq!(
                node_next(&mut c, OBJECT),
                u32::from_le_bytes(bytes[4..8].try_into().unwrap())
            );
            assert_eq!(
                node_prev(&mut c, OBJECT),
                u32::from_le_bytes(bytes[8..12].try_into().unwrap())
            );
            set_node_next(&mut c, OBJECT, 0x0011_0000);
            set_node_prev(&mut c, OBJECT, 0x0012_0000);
            put(4, 0x0011_0000);
            put(8, 0x0012_0000);
            assert_eq!(node_next(&mut c, OBJECT), 0x0011_0000);
            assert_eq!(node_prev(&mut c, OBJECT), 0x0012_0000);

            set_mod_link_next(&mut c, OBJECT + 0x40, 0x0013_0000);
            set_mod_link_prev(&mut c, OBJECT + 0x40, 0x0014_0000);
            put(0x40, 0x0013_0000);
            put(0x44, 0x0014_0000);
            assert_eq!(mod_link_next(&mut c, OBJECT + 0x40), 0x0013_0000);
            assert_eq!(mod_link_prev(&mut c, OBJECT + 0x40), 0x0014_0000);

            set_bucket_flags(&mut c, OBJECT + 0x70, 1);
            put(0x70, 1);
            assert_eq!(bucket_flags(&mut c, OBJECT + 0x70), 1);
            with_bucket_man(&mut c, OBJECT + 0x60, |m| {
                m.num_buckets = -3;
                m.buckets = 0x0015_0000;
            });
            put(0x60, -3i32 as u32);
            put(0x64, 0x0015_0000);
            assert_eq!(
                read_bucket_man(&mut c, OBJECT + 0x60, |m| m.num_buckets),
                -3
            );
            assert_eq!(
                read_bucket_man(&mut c, OBJECT + 0x60, |m| m.buckets),
                0x0015_0000
            );

            with_box(&mut c, OBJECT + 0x80, |b| {
                b.min = [1.0, 2.0, 3.0, 4.0];
                b.max = [5.0, 6.0, 7.0, 8.0];
            });
            for (i, v) in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]
                .iter()
                .enumerate()
            {
                put(0x80 + i * 4, v.to_bits());
            }
            assert_eq!(read_box(&mut c, OBJECT + 0x80, |b| b.max[2]), 7.0);
            assert_eq!(read_box(&mut c, OBJECT + 0x80, |b| b.min[0]), 1.0);

            release_links(&mut c, OBJECT);
            release_mod_link(&mut c, OBJECT + 0x40);
            release_box(&mut c, OBJECT + 0x80);
            release_bucket_man(&mut c, OBJECT + 0x60);
            c.release_object(OBJECT + 0x70);
            assert_eq!(c.bus.read_bytes(OBJECT, SIZE as usize), expect);
        }
    }

    /// A 0x44 bucket with the flags and four sentinels adopted: the typed writes change their own
    /// words only, the sentinels' `unk_00` and vtables (`+0x10/+0x20/+0x30/+0x40`) survive.
    #[test]
    fn a_bucket_holds_five_parts() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(OBJECT, &bytes);
        let mut expect = expected(&bytes, SIZE as usize);
        adopt_bucket(&mut c, OBJECT);
        set_bucket_flags(&mut c, OBJECT, 1);
        expect[0..4].copy_from_slice(&1u32.to_le_bytes());
        for (i, sentinel) in BUCKET_SENTINELS.into_iter().enumerate() {
            let at = OBJECT + sentinel;
            assert!(c.live_object::<NodeLinks>(at).is_some());
            set_node_next(&mut c, at, 0x0020_0000 + i as u32);
            set_node_prev(&mut c, at, 0x0030_0000 + i as u32);
            let s = sentinel as usize;
            expect[s + 4..s + 8].copy_from_slice(&(0x0020_0000 + i as u32).to_le_bytes());
            expect[s + 8..s + 12].copy_from_slice(&(0x0030_0000 + i as u32).to_le_bytes());
        }
        assert_eq!(bucket_flags(&mut c, OBJECT), 1);
        release_bucket(&mut c, OBJECT);
        for sentinel in BUCKET_SENTINELS {
            assert!(c.live_object::<NodeLinks>(OBJECT + sentinel).is_none());
        }
        assert!(c.live_object::<Bucket>(OBJECT).is_none());
        let after = c.bus.read_bytes(OBJECT, SIZE as usize);
        assert_eq!(after, expect);
        for vtable in [0x10usize, 0x20, 0x30, 0x40] {
            assert_eq!(after[vtable..vtable + 4], bytes[vtable..vtable + 4]);
        }
        assert_eq!(bucket_addr(OBJECT, 2), OBJECT + 2 * BUCKET_SIZE);
        assert_eq!(bucket_addr(u32::MAX, 1), BUCKET_SIZE - 1);
    }

    /// A node's links and its `NodePart` live at one address: `unk_00` (`+0x00`), the vtable
    /// (`+0x0c`) and the words between the parts keep their bytes.
    #[test]
    fn links_and_node_part_share_the_node() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(OBJECT, &bytes);
        let mut expect = expected(&bytes, SIZE as usize);
        c.bus.write16(OBJECT + 0x10, 17);
        expect[0x10..0x12].copy_from_slice(&17i16.to_le_bytes());
        adopt_links(&mut c, OBJECT);
        assert!(adopt_node(&mut c, OBJECT));
        set_node_next(&mut c, OBJECT, 0x0021_0000);
        set_node_prev(&mut c, OBJECT, 0x0022_0000);
        set_node_flags(&mut c, OBJECT, 1);
        expect[4..8].copy_from_slice(&0x0021_0000u32.to_le_bytes());
        expect[8..12].copy_from_slice(&0x0022_0000u32.to_le_bytes());
        expect[0x12..0x14].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(node_type(&mut c, OBJECT), 17);
        assert_eq!(node_next(&mut c, OBJECT), 0x0021_0000);
        c.release_object(OBJECT);
        assert!(c.live_object::<NodeLinks>(OBJECT).is_none());
        assert!(c.live_object::<NodePart>(OBJECT).is_none());
        let after = c.bus.read_bytes(OBJECT, SIZE as usize);
        assert_eq!(after, expect);
        assert_eq!(after[..4], bytes[..4]);
        assert_eq!(after[12..16], bytes[12..16]);
    }

    /// A 0x28 modifier block: two links at `+0x10` and `+0x1c`; the modifier words at
    /// `+0x00..+0x10` (raw here: intersect's `ModifierBlock` is not nameable in base) and the link
    /// vtables at `+0x18`/`+0x24` survive.
    #[test]
    fn a_modifier_block_holds_two_links() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(OBJECT, &bytes);
        let mut expect = expected(&bytes, SIZE as usize);
        adopt_mod_link(&mut c, OBJECT + BLOCK_EFFECTS);
        adopt_mod_link(&mut c, OBJECT + BLOCK_RAILS);
        // The old head zeroing, then a list of one.
        set_mod_link_next(&mut c, OBJECT + BLOCK_EFFECTS, 0x0023_0000);
        set_mod_link_prev(&mut c, OBJECT + BLOCK_EFFECTS, 0x0024_0000);
        set_mod_link_next(&mut c, OBJECT + BLOCK_RAILS, 0);
        set_mod_link_prev(&mut c, OBJECT + BLOCK_RAILS, 0x0025_0000);
        for (at, v) in [
            (0x10, 0x0023_0000u32),
            (0x14, 0x0024_0000),
            (0x1c, 0),
            (0x20, 0x0025_0000),
        ] {
            expect[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        release_mod_link(&mut c, OBJECT + BLOCK_EFFECTS);
        release_mod_link(&mut c, OBJECT + BLOCK_RAILS);
        let after = c.bus.read_bytes(OBJECT, SIZE as usize);
        assert_eq!(after, expect);
        assert_eq!(after[..0x10], bytes[..0x10]);
        for vtable in [0x18usize, 0x24] {
            assert_eq!(after[vtable..vtable + 4], bytes[vtable..vtable + 4]);
        }
    }

    /// A free of the block writes every new part back and drops it.
    #[test]
    fn the_new_parts_go_with_the_memory_around_them() {
        let mut c = Cpu::detached();
        c.note_block(OBJECT, SIZE);
        let bytes = pattern();
        c.bus.write_bytes(OBJECT, &bytes);
        adopt_bucket(&mut c, OBJECT);
        adopt_bucket_man(&mut c, OBJECT + 0x50);
        adopt_mod_link(&mut c, OBJECT + 0x60);
        adopt_box(&mut c, OBJECT + 0x80);
        set_bucket_flags(&mut c, OBJECT, 3);
        set_node_next(&mut c, OBJECT + BUCKET_TAIL, 9);
        with_bucket_man(&mut c, OBJECT + 0x50, |m| m.num_buckets = 9);
        set_mod_link_prev(&mut c, OBJECT + 0x60, 7);
        with_box(&mut c, OBJECT + 0x80, |b| b.max[3] = 2.0);
        c.free_block(OBJECT);
        assert!(c.live_object::<Bucket>(OBJECT).is_none());
        for sentinel in BUCKET_SENTINELS {
            assert!(c.live_object::<NodeLinks>(OBJECT + sentinel).is_none());
        }
        assert!(c.live_object::<BucketMan>(OBJECT + 0x50).is_none());
        assert!(c.live_object::<ModLink>(OBJECT + 0x60).is_none());
        assert!(c.live_object::<BoundBox>(OBJECT + 0x80).is_none());
        assert_eq!(c.bus.read32(OBJECT), 3);
        assert_eq!(c.bus.read32(OBJECT + BUCKET_TAIL + 4), 9);
        assert_eq!(c.bus.read32(OBJECT + 0x50), 9);
        assert_eq!(c.bus.read32(OBJECT + 0x64), 7);
        assert_eq!(c.bus.read32(OBJECT + 0x9c), 2.0f32.to_bits());
        // A vtable word of a sentinel is the pattern's.
        assert_eq!(
            c.bus.read_bytes(OBJECT + 0x10, 4),
            bytes[0x10..0x14].to_vec()
        );
    }
}

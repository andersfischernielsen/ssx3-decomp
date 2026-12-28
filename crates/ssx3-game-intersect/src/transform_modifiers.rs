//! Object transforms owned by a modifier block (`ModifierBlock::transform`).
//!
//! Only the fields the modifiers work with are typed. Their vtable word, the bounding box and the
//! matrix stay guest: the collision, culling, drawing and sound code get pointers to those.
//!
//! A `cParentModifier` is a `cPositionModifier` with two words more, and it uses its base's methods
//! for the radius and the changed flag. It has two parts: a [`PositionModifier`] at its own address
//! and a [`ParentPart`] behind the base. A part is loaded from all bytes from its start to its last
//! field, so parts that overlapped would read each other's words.
//!
//! The updates adopt. Constructors write through a view, since the allocation may have failed and
//! left them address zero. The save and the stream constructors release the modifier, whose fields
//! the stream moves as bytes.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// The position part of a position modifier and of a parent modifier.
    pub struct PositionModifier: 0x48 {
        0x30 =>
            /// The object's place; in a parent modifier the offset from the parent's node.
            pub position: [f32; 4],
        0x40 =>
            /// The radius of the object's bounds.
            pub radius: f32,
        0x44 =>
            /// Nonzero: the matrix is out of date.
            pub changed: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// What a parent modifier adds to its position part ([`ParentPart::of`] is its address).
    pub struct ParentPart: 0x14 {
        0x00 =>
            /// The node of the parent the object follows.
            pub node: u32,
        0x10 =>
            /// The parent's instance.
            pub instance: u32,
    }
    partial: true
}

impl ParentPart {
    /// The part of the parent modifier at `modifier`.
    pub fn of(modifier: u32) -> u32 {
        modifier.wrapping_add(0x90)
    }
}

ssx3_ee_rt::guest_struct! {
    /// The pull of an object towards a rider.
    pub struct MagnetModifier: 0xa4 {
        0x10 => pub position: [f32; 4],
        0x40 =>
            /// The radius of the object's bounds.
            pub radius: f32,
        0x44 =>
            /// The rider it moves to; negative: none yet.
            pub target: i32,
        0x48 => pub speed: f32,
        0x4c =>
            /// Seconds since it has a target.
            pub time: f32,
        0x50 =>
            /// Nonzero: the matrix is out of date.
            pub changed: u32,
        0x54 =>
            /// 1 when it has reached the rider.
            pub arrived: u32,
        0xa0 =>
            /// The object's instance.
            pub instance: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// An object that moves with the avalanche.
    pub struct AvaSplineModifier: 0x84 {
        0x30 =>
            /// The radius of the object's bounds.
            pub radius: f32,
        0x80 =>
            /// The object's instance.
            pub instance: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// Instances spaced along one path. Its debug colour is passed to the draw by address,
    /// and the path follower at +0x48 has its own lifetime.
    pub struct MultiSplineModifier: 0x48 {
        0x04 => pub count: i32,
        0x08 => pub mode: u32,
        0x0c => pub spin: f32,
        0x10 => pub distance: f32,
        0x14 => pub speed: f32,
        0x18 => pub radius: f32,
        0x1c => pub draw_path: u32,
        0x30 => pub dirty: u32,
        0x34 => pub focus_count: u32,
        0x38 => pub anim_mats: u32,
        0x3c => pub nodes: u32,
        0x40 => pub instance: u32,
        0x44 => pub node_instances: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The cached direction squares of a MultiNodes entry. Path evaluation writes the three
    /// vectors before the box, and collision and drawing take the box by address.
    pub struct NodeSquares: 0x08 {
        0x00 => pub x: f32,
        0x04 => pub y: f32,
    }
}

impl NodeSquares {
    /// After three path vectors and the two corners of the box.
    pub fn of(node: u32) -> u32 {
        node.wrapping_add(0x50)
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cSplineModifier`'s own words (a 0xf0 block). The vtable, the box (+0x10, a `BoundBox`),
    /// the matrix (+0x60, read by the native renderer) and the cursor (+0xd8, a [`SplineCursor`])
    /// are not in it.
    pub struct SplineModifier: 0xd8 {
        0x30 => pub sequence_type: i32,
        0x34 => pub orient_type: i32,
        0x38 => pub head_tweak: f32,
        0x3c => pub offset_distance: f32,
        0x40 => pub force: f32,
        0x44 => pub force_time: f32,
        0x48 => pub velocity: f32,
        0x4c => pub radius: f32,
        0x50 => pub complete: u32,
        0x54 => pub start: u32,
        0x58 => pub root_transform_dirty: u32,
        0xa0 => pub pos: [f32; 4],
        0xb0 => pub dir: [f32; 4],
        0xc0 => pub ddir: [f32; 4],
        0xd0 => pub x2: f32,
        0xd4 => pub y2: f32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cSpline`: a path cursor (spline modifier +0xd8, multi-spline modifier +0x48).
    pub struct SplineCursor: 0x10 {
        0x00 => pub spline_id: u32,
        0x04 => pub seg_index: i32,
        0x08 =>
            /// The `tSplineSegmentRecord` in the world data: stays guest.
            pub seg: u32,
        0x0c => pub length: f32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// A `tMultiNode`'s path vectors. The box at +0x30 is a `BoundBox`, X2/Y2 at +0x50 are
    /// [`NodeSquares`].
    pub struct MultiNodePath: 0x30 {
        0x00 => pub pos: [f32; 4],
        0x10 => pub dir: [f32; 4],
        0x20 => pub ddir: [f32; 4],
    }
}

/// The path evaluator's value: position, direction and its derivative.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SplinePoint {
    pub pos: [f32; 4],
    pub dir: [f32; 4],
    pub ddir: [f32; 4],
}

/// Where a spline modifier keeps its cursor.
pub const SPLINE_CURSOR_AT: u32 = 0xd8;
/// Where a multi-spline modifier keeps its cursor.
pub const MULTI_CURSOR_AT: u32 = 0x48;
/// The size of a `tMultiNode`.
pub const MULTI_NODE_SIZE: u32 = 0x60;
/// Where a `tMultiNode`'s bound box starts.
pub use ssx3_game_base::obj_node::NODE_BOX_AT;

/// Read the spline modifier at `at` (typed when one lives there, else the guest words).
pub fn read_spline_modifier<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&SplineModifier) -> R) -> R {
    c.read_object(at, f)
}

/// Change the spline modifier at `at` (typed when one lives there, else the guest words).
pub fn with_spline_modifier<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&mut SplineModifier) -> R,
) -> R {
    c.with_view(at, f)
}

/// Read the cursor at `at` (typed when one lives there, else the guest words).
pub fn read_cursor<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&SplineCursor) -> R) -> R {
    c.read_object(at, f)
}

/// Change the cursor at `at` (typed when one lives there, else the guest words).
pub fn with_cursor<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut SplineCursor) -> R) -> R {
    c.with_view(at, f)
}

/// Read the node path vectors at `at` (typed when live, else the guest words).
pub fn read_node_path<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&MultiNodePath) -> R) -> R {
    c.read_object(at, f)
}

/// Change the node path vectors at `at` (typed when live, else the guest words).
pub fn with_node_path<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut MultiNodePath) -> R) -> R {
    c.with_view(at, f)
}

/// Adopt the spline modifier at `at`: its own words and its cursor.
pub fn adopt_spline_modifier(c: &mut Cpu, at: u32) {
    c.object::<SplineModifier>(at);
    adopt_cursor(c, at.wrapping_add(SPLINE_CURSOR_AT));
}

/// Write back and drop the spline modifier at `at` and its cursor.
pub fn release_spline_modifier(c: &mut Cpu, at: u32) {
    c.release_object(at);
    release_cursor(c, at.wrapping_add(SPLINE_CURSOR_AT));
}

/// Adopt the cursor at `at`.
pub fn adopt_cursor(c: &mut Cpu, at: u32) {
    c.object::<SplineCursor>(at);
}

/// Write back and drop the cursor at `at`.
pub fn release_cursor(c: &mut Cpu, at: u32) {
    c.release_object(at);
}

/// Adopt the path vectors of the multi node at `node`.
pub fn adopt_node_path(c: &mut Cpu, node: u32) {
    c.object::<MultiNodePath>(node);
}

/// Write back and drop the path vectors of the multi node at `node`.
pub fn release_node_path(c: &mut Cpu, node: u32) {
    c.release_object(node);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::{Cpu, GuestObject};

    const AT: u32 = 0x0010_0000;
    const BLOCK: usize = 0xf0;

    /// Load a `T` from a block of distinct bytes, clear the block and store the `T`: only the bytes
    /// `T` owns come back.
    fn stores_only<T: GuestObject>(owned: &[std::ops::Range<usize>]) {
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..BLOCK).map(|i| (i + 1) as u8).collect();
        c.bus.write_bytes(AT, &bytes);
        let v = T::load(&mut c.bus, AT);
        c.bus.write_bytes(AT, &[0; BLOCK]);
        v.store(&mut c.bus, AT);
        let mut expect = vec![0; BLOCK];
        for r in owned {
            expect[r.clone()].copy_from_slice(&bytes[r.clone()]);
        }
        assert_eq!(c.bus.read_bytes(AT, BLOCK), expect);
    }

    #[test]
    fn each_part_stores_its_own_fields_only() {
        MultiSplineModifier::check_layout();
        stores_only::<MultiSplineModifier>(&[0x04..0x20, 0x30..0x48]);
        PositionModifier::check_layout();
        ParentPart::check_layout();
        MagnetModifier::check_layout();
        AvaSplineModifier::check_layout();
        stores_only::<PositionModifier>(&[0x30..0x48]);
        stores_only::<ParentPart>(&[0x00..0x04, 0x10..0x14]);
        stores_only::<MagnetModifier>(&[0x10..0x20, 0x40..0x58, 0xa0..0xa4]);
        stores_only::<AvaSplineModifier>(&[0x30..0x34, 0x80..0x84]);
    }

    #[test]
    fn the_spline_parts_store_their_own_ranges_only() {
        SplineModifier::check_layout();
        SplineCursor::check_layout();
        MultiNodePath::check_layout();
        // The box (0x10..0x30), the matrix (0x60..0xa0) and the cursor (0xd8..) are not in it.
        stores_only::<SplineModifier>(&[0x30..0x5c, 0xa0..0xd8]);
        assert_eq!(SplineModifier::SIZE, SPLINE_CURSOR_AT);
        stores_only::<SplineCursor>(&[0x00..0x10]);
        stores_only::<MultiNodePath>(&[0x00..0x30]);
        assert!(NODE_BOX_AT >= MultiNodePath::SIZE);
        assert!(MULTI_NODE_SIZE >= NodeSquares::of(0) + NodeSquares::SIZE);
        assert_eq!(MULTI_CURSOR_AT, MultiSplineModifier::SIZE);
    }

    /// The helpers see the typed object when one lives, the guest words otherwise, and adopt and
    /// release round-trip the block with the box and the matrix untouched.
    #[test]
    fn the_spline_helpers_follow_adoption() {
        let mut c = Cpu::detached();
        c.bus.write32(AT + 0x30, 5);
        c.bus.write32(AT + 0x10, 0xb0b0);
        c.bus.write32(AT + 0x60, 0xa0a0);
        c.bus.write32(AT + SPLINE_CURSOR_AT + 4, 7);
        assert_eq!(read_spline_modifier(&mut c, AT, |m| m.sequence_type), 5);
        with_spline_modifier(&mut c, AT, |m| m.pos = [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(c.bus.read32(AT + 0xa4), 2.0f32.to_bits());
        adopt_spline_modifier(&mut c, AT);
        assert!(c.live_object::<SplineModifier>(AT).is_some());
        assert!(
            c.live_object::<SplineCursor>(AT + SPLINE_CURSOR_AT)
                .is_some()
        );
        with_spline_modifier(&mut c, AT, |m| m.x2 = 9.0);
        with_cursor(&mut c, AT + SPLINE_CURSOR_AT, |k| k.length = 6.0);
        assert_eq!(
            read_cursor(&mut c, AT + SPLINE_CURSOR_AT, |k| k.seg_index),
            7
        );
        release_spline_modifier(&mut c, AT);
        assert!(c.live_object::<SplineModifier>(AT).is_none());
        assert!(
            c.live_object::<SplineCursor>(AT + SPLINE_CURSOR_AT)
                .is_none()
        );
        assert_eq!(c.bus.read32(AT + 0xd0), 9.0f32.to_bits());
        assert_eq!(c.bus.read32(AT + SPLINE_CURSOR_AT + 0xc), 6.0f32.to_bits());
        assert_eq!(c.bus.read32(AT + 0x10), 0xb0b0);
        assert_eq!(c.bus.read32(AT + 0x60), 0xa0a0);

        adopt_node_path(&mut c, AT + 0x100);
        with_node_path(&mut c, AT + 0x100, |n| n.dir = [1.0; 4]);
        assert_eq!(read_node_path(&mut c, AT + 0x100, |n| n.dir[0]), 1.0);
        release_node_path(&mut c, AT + 0x100);
        assert_eq!(c.bus.read32(AT + 0x110), 1.0f32.to_bits());
    }

    #[test]
    fn freeing_the_node_array_writes_back_both_entries() {
        const STRIDE: u32 = 0x60;
        NodeSquares::check_layout();
        let mut c = Cpu::detached();
        c.note_block(AT, STRIDE * 2);
        for (node, x) in [(AT, 1.0), (AT + STRIDE, 4.0)] {
            let squares = c.object::<NodeSquares>(NodeSquares::of(node));
            squares.x = x;
            squares.y = x + 1.0;
            c.bus.write32(node + 0x4c, 0x1234);
        }
        c.free_block(AT);
        for (node, x) in [(AT, 1.0f32), (AT + STRIDE, 4.0)] {
            assert!(c.live_object::<NodeSquares>(node + 0x50).is_none());
            assert_eq!(c.bus.read32(node + 0x4c), 0x1234);
            assert_eq!(c.bus.read32(node + 0x50), x.to_bits());
            assert_eq!(c.bus.read32(node + 0x54), (x + 1.0).to_bits());
        }
    }

    /// The two parts of a parent modifier are live side by side: neither is loaded from the other's
    /// words, and each is released at its own address.
    #[test]
    fn the_parts_of_a_parent_modifier_do_not_overlap() {
        assert!(AT + PositionModifier::SIZE <= ParentPart::of(AT));
        let mut c = Cpu::detached();
        c.object::<PositionModifier>(AT).position = [1.0, 2.0, 3.0, 4.0];
        c.object::<ParentPart>(ParentPart::of(AT)).node = 5;
        let p = c.object::<PositionModifier>(AT);
        (p.radius, p.changed) = (6.0, 7);
        c.object::<ParentPart>(ParentPart::of(AT)).instance = 8;
        c.release_object(AT);
        assert_eq!(c.object::<ParentPart>(ParentPart::of(AT)).instance, 8);
        c.release_object(ParentPart::of(AT));
        assert!(c.live_object::<PositionModifier>(AT).is_none());
        assert!(c.live_object::<ParentPart>(ParentPart::of(AT)).is_none());
        let word = |c: &mut Cpu, off| c.bus.read32(AT + off);
        assert_eq!(word(&mut c, 0x3c), 4.0f32.to_bits());
        assert_eq!(word(&mut c, 0x40), 6.0f32.to_bits());
        assert_eq!(word(&mut c, 0x44), 7);
        assert_eq!(word(&mut c, 0x90), 5);
        assert_eq!(word(&mut c, 0xa0), 8);
    }

    /// A free writes both parts of a parent modifier back and drops them: a magnet built in the same
    /// block then has the word at +0xa0 for itself.
    #[test]
    fn a_freed_parent_modifier_leaves_nothing_to_a_magnet() {
        let mut c = Cpu::detached();
        c.note_block(AT, BLOCK as u32);
        c.object::<PositionModifier>(AT).radius = 6.0;
        c.object::<ParentPart>(ParentPart::of(AT)).instance = 8;
        c.free_block(AT);
        assert!(c.live_object::<PositionModifier>(AT).is_none());
        assert!(c.live_object::<ParentPart>(ParentPart::of(AT)).is_none());
        assert_eq!(c.bus.read32(AT + 0x40), 6.0f32.to_bits());
        assert_eq!(c.bus.read32(AT + 0xa0), 8);

        c.note_block(AT, BLOCK as u32);
        c.object::<MagnetModifier>(AT).instance = 9;
        c.flush_objects();
        assert_eq!(c.bus.ram_u32(AT + 0xa0), 9);
    }
}

//! The intersect caches (`docs/plans/typed-state.md`): `tIntHint`, the patch cell a line or wall
//! test hit last, and `tPathIntersectInfo`, where a position met a path last.
//!
//! The rider owns two of each in their own blocks ("Line Intersect Hint", "Wall Intersect
//! Hint", "Track path intersect info", "AI path intersect info"), the camera one hint
//! (`GameCamera::HINT`), adopted by their constructors. The searches that take a cache by pointer
//! (the cell scan, `Path_GetClosestPointFrom`) also run on caches of other owners: a roller
//! modifier's hint, the copies on a caller's stack. They go through [`with_hint`] and
//! [`with_path_info`], which change the typed object when one lives at the pointer and the guest
//! bytes otherwise, and never adopt.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// The patch cell an intersect test hit last, tried first by the next one.
    pub struct IntHint: 0x10 {
        0x0 =>
            /// The patch record (0: no hint).
            pub patch: u32,
        0x4 =>
            /// The cell's row and column in the patch grid.
            pub u: u16,
        0x6 => pub v: u16,
        0x8 =>
            /// Nonzero: the cell's first triangle was hit.
            pub first_tri: u32,
        0xc =>
            /// The precision (the query volume's kind) the hint was made with.
            pub precision: u32,
    }
}

impl IntHint {
    /// `tIntHint::Clear`.
    pub fn clear(&mut self) {
        self.patch = 0;
        self.u = 0;
        self.v = 0;
        self.first_tri = 0;
        self.precision = 0;
    }
}

ssx3_ee_rt::guest_struct! {
    /// Where a position met a path: the point, the distance along the path and the node.
    pub struct PathIntersectInfo: 0x20 {
        0x00 =>
            /// The point on the path.
            pub pos: [u32; 4],
        0x10 =>
            /// The distance along the path (float bits).
            pub param: u32,
        0x14 =>
            /// The node (segment) index; -1 makes the next search start without a hint.
            pub node_id: i32,
    }
    partial: true
}

/// Change the hint at `addr`: the typed object when one lives there, else the guest bytes.
pub fn with_hint<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut IntHint) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the hint at `addr` (the typed object when one lives there, else the guest bytes).
pub fn read_hint<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&IntHint) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the path cache at `addr`: the typed object when one lives there, else the guest bytes.
pub fn with_path_info<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut PathIntersectInfo) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the path cache at `addr` (the typed object when one lives there, else the guest bytes).
pub fn read_path_info<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&PathIntersectInfo) -> R) -> R {
    c.read_object(addr, f)
}

#[cfg(test)]
mod tests {
    use super::{IntHint, PathIntersectInfo, with_hint, with_path_info};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn layouts() {
        IntHint::check_layout();
        PathIntersectInfo::check_layout();
        assert_eq!((IntHint::SIZE, PathIntersectInfo::SIZE), (0x10, 0x20));
    }

    #[test]
    fn a_view_changes_the_live_object_or_else_the_bytes() {
        const LIVE: u32 = 0x0010_0000;
        const RAW: u32 = 0x0010_0100;
        let mut c = Cpu::detached();
        c.bus.write32(RAW + 0x14, 7);
        c.bus.write32(RAW + 0x18, 0x55);
        c.object::<PathIntersectInfo>(LIVE);
        with_path_info(&mut c, LIVE, |p| p.node_id = -1);
        with_path_info(&mut c, RAW, |p| p.node_id += 1);
        assert_eq!(
            c.live_object::<PathIntersectInfo>(LIVE).unwrap().node_id,
            -1
        );
        assert!(c.live_object::<PathIntersectInfo>(RAW).is_none());
        assert_eq!(c.bus.read32(RAW + 0x14), 8);
        assert_eq!(c.bus.read32(RAW + 0x18), 0x55, "the pad stays");
        c.bus.write32(RAW + 4, 0x1234_5678);
        with_hint(&mut c, RAW, |h| h.clear());
        assert_eq!(c.bus.read32(RAW + 4), 0);
    }
}

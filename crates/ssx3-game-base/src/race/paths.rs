//! The paths of the path file (`docs/plans/typed-state.md`): `cAIPath` (0x40) and `cTrackPath`
//! (0x3c), the elements of `cPathSys::AIPaths` and `cPathSys::TrackPaths`, both a `cPath` (0x38)
//! and their own words.
//!
//! `PathData_ReadAIPaths` and `PathData_ReadTrackPaths` allocate the arrays ("AIPaths",
//! "TrackPaths") and adopt every element when they store its vtable; freeing the array drops
//! them. The events and nodes a path points to stay in the path file's data (a file image).
//!
//! Most path code takes a `cPath*` that may be either kind (`Path_GetPointAtDistance`,
//! `Path_GetClosestPointFrom`, ...): it goes through [`read_path`] and [`with_path`], which find
//! the kind living at the address and use its `cPath` part, and the guest bytes when none lives
//! there (a fixture's path). The kinds' own words go through [`read_ai_path`] /
//! [`with_ai_path`] and [`read_track_path`] / [`with_track_path`]. None of them adopts.

use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// `cPath`: a polyline of nodes from `start`, the events along it and its bounding box.
    pub struct PathCore: 0x38 {
        0x00 =>
            /// `NumEvents`.
            pub num_events: i32,
        0x04 =>
            /// `Events`: the `tPathEventNode`s (0x10 each) in the path file's data.
            pub events: u32,
        0x08 =>
            /// `NumNodes`.
            pub num_nodes: i32,
        0x0c =>
            /// `Start`: the first point.
            pub start: [f32; 3],
        0x18 =>
            /// `Nodes`: the `tPathNode`s (a direction and a length, 0x10 each) in the path
            /// file's data.
            pub nodes: u32,
        0x1c =>
            /// `MinBound`: the bounding box's minimum.
            pub min_bound: [f32; 3],
        0x28 =>
            /// `MaxBound`: the bounding box's maximum.
            pub max_bound: [f32; 3],
        0x34 =>
            /// The vtable (`cAIPath_vtbl` or `cTrackPath_vtbl`): `initPath` calls slots 3 and 4,
            /// the event queries slots 1 and 2.
            pub vtable: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// A `cPath` of either kind, as the guest bytes hold it: the view of a path no typed kind
    /// lives at (never adopted).
    pub struct Path: 0x38 {
        0x00 => pub core: PathCore,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cAIPath`: an AI path, its attribute bits and whether it is a reset path.
    pub struct AiPath: 0x40 {
        0x00 => pub core: PathCore,
        0x38 =>
            /// `PathAttributes`: the score (bits 10 and up, in tens), the speed limit (7-9), how
            /// it applies (4-6), easy, medium, hard (3-1) and shortcut (0).
            pub attributes: i32,
        0x3c =>
            /// `IsResetPath`.
            pub is_reset_path: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cTrackPath`: a track path (a race line) and the distance left at its start.
    pub struct TrackPath: 0x3c {
        0x00 => pub core: PathCore,
        0x38 =>
            /// `BaseDistanceLeft`.
            pub base_distance_left: f32,
    }
}

impl AiPath {
    /// The element stride of `cPathSys::AIPaths`.
    pub const STRIDE: u32 = 0x40;
}

impl TrackPath {
    /// The element stride of `cPathSys::TrackPaths`.
    pub const STRIDE: u32 = 0x3c;
}

/// Read the `cPath` at `addr`: the live path of either kind, else the guest bytes.
pub fn read_path<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&PathCore) -> R) -> R {
    if c.live_object::<AiPath>(addr).is_some() {
        c.read_object(addr, |p: &AiPath| f(&p.core))
    } else if c.live_object::<TrackPath>(addr).is_some() {
        c.read_object(addr, |p: &TrackPath| f(&p.core))
    } else {
        c.read_object(addr, |p: &Path| f(&p.core))
    }
}

/// Change the `cPath` at `addr`: the live path of either kind, else the guest bytes.
pub fn with_path<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut PathCore) -> R) -> R {
    if c.live_object::<AiPath>(addr).is_some() {
        c.with_view(addr, |p: &mut AiPath| f(&mut p.core))
    } else if c.live_object::<TrackPath>(addr).is_some() {
        c.with_view(addr, |p: &mut TrackPath| f(&mut p.core))
    } else {
        c.with_view(addr, |p: &mut Path| f(&mut p.core))
    }
}

/// Read the AI path at `addr` (the typed object when one lives there, else the guest bytes).
pub fn read_ai_path<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&AiPath) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the AI path at `addr` (the typed object when one lives there, else the guest bytes).
pub fn with_ai_path<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut AiPath) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the track path at `addr` (the typed object when one lives there, else the guest bytes).
pub fn read_track_path<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&TrackPath) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the track path at `addr` (the typed object when one lives there, else the guest
/// bytes).
pub fn with_track_path<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut TrackPath) -> R) -> R {
    c.with_view(addr, f)
}

/// Call virtual `slot` of the path at `path` (either kind) with `a` after `this`: the vtable from
/// the typed path, the slot's `{delta, fn}` from the vtable (`gvcall` with the vtable word read
/// typed). The callees (the event queries and field initialisers) are typed path code.
pub fn path_vcall(c: &mut Cpu, path: u32, slot: u32, a: &[u32]) -> Result<u32, Unwound> {
    let vt = read_path(c, path, |p| p.vtable);
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = c.lw(at.wrapping_add(4)) as u32;
    let mut args = vec![path.wrapping_add(delta)];
    args.extend_from_slice(a);
    gcall(c, f, args)
}

#[cfg(test)]
mod tests {
    use super::{AiPath, Path, TrackPath, read_path, with_path};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn layouts() {
        Path::check_layout();
        AiPath::check_layout();
        TrackPath::check_layout();
        assert_eq!(
            (Path::SIZE, AiPath::SIZE, TrackPath::SIZE),
            (0x38, AiPath::STRIDE, TrackPath::STRIDE)
        );
    }

    #[test]
    fn the_base_view_finds_either_kind_or_the_bytes() {
        const AI: u32 = 0x0010_0000;
        const TRACK: u32 = 0x0010_0100;
        const RAW: u32 = 0x0010_0200;
        let mut c = Cpu::detached();
        c.object::<AiPath>(AI).core.num_nodes = 3;
        c.object::<TrackPath>(TRACK).core.num_nodes = 4;
        c.bus.write32(RAW + 8, 5);
        let n = |c: &mut Cpu, a| read_path(c, a, |p| p.num_nodes);
        assert_eq!((n(&mut c, AI), n(&mut c, TRACK), n(&mut c, RAW)), (3, 4, 5));
        for a in [AI, TRACK, RAW] {
            with_path(&mut c, a, |p| p.num_events = 7);
        }
        assert_eq!(c.live_object::<AiPath>(AI).unwrap().core.num_events, 7);
        assert_eq!(
            c.live_object::<TrackPath>(TRACK).unwrap().core.num_events,
            7
        );
        assert_eq!(c.bus.read32(RAW), 7);
        assert!(
            c.live_object::<Path>(RAW).is_none(),
            "a view does not adopt"
        );
    }
}

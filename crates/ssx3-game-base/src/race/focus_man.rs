//! `cFocusMan`, the world streamer's focus (0x8e0 bytes, `cAI`'s): a box per human or mission
//! rider and script camera, and the instances in focus.
//!
//! The declaration below is generated from the reference header (`tools/gen_guest_struct.py
//! tools/guest_specs/focus_man.json`; regenerate it, do not edit it by hand). It is `partial`: it
//! owns its named fields only; the bytes the reference does not name (`unk_*`) stay guest.
//!
//! Accessors go through [`read_focus_man`] and [`with_focus_man`]: the typed object when one lives at the
//! address, else a value loaded from the block for that access (and written straight back).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// `cFocusBox`.
    pub struct FocusBox: 0x10 {
        0x000 =>
            /// `Position` [O]; [U] cFocusMan_addbox copies it (lq); cRiderHandler_readFromReplayFrame
            pub position: [f32; 4],
    }
}

ssx3_ee_rt::guest_record! {
    /// `FocusRecord`.
    pub struct FocusRecord: 0x20 {
        0x000 =>
            /// `Box` [O]; [U] cFocusMan_addbox stores the box; removebox looks it up; update reads
            pub box_: u32,
        0x010 =>
            /// `LastUpdatePos` [O]; [U] addbox copies the box's position into it (lq/sq); update compares the
            pub last_update_pos: [f32; 4],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cFocusMan` (0x8e0 bytes): the world streamer's focus boxes, one per human or mission rider.
    pub struct FocusMan: 0x8e0 {
        0x000 =>
            /// `NumBoxes` [O]; [R] 0; [U] addbox appends at it, removebox shifts the boxes down and
            pub num_boxes: i32,
        0x010 =>
            /// `Boxes` [O]; [R] six FocusRecord ctors (empty); [U] addbox / removebox / update;
            pub boxes: [FocusRecord; 6],
        0x0d0 =>
            /// `LastUpdateTick` [O]; [R] -1; [U] update stores the AI tick (negative = no pass yet); reset /
            pub last_update_tick: i32,
        0x0d4 =>
            /// `IsEven` [O] (bool; a word: sw 1 in the ctor); [U] update flips it (the 0x200 parity);
            pub is_even: i32,
        0x0d8 =>
            /// `NumFocusInstances` [O]; [R] 0; [U] addfocusinstance appends, purgesection compacts, reset zeroes it
            pub num_focus_instances: i32,
        0x0dc =>
            /// `FocusInstances` [O]; [U] update rebuilds it (MEM_copy of the new list); purgesection
            pub focus_instances: [u32; 512],
    }
    partial: true
}

/// Read the `FocusMan` at `at`.
pub fn read_focus_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&FocusMan) -> R) -> R {
    c.read_object::<FocusMan, R>(at, f)
}

/// Change the `FocusMan` at `at`.
pub fn with_focus_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut FocusMan) -> R) -> R {
    c.with_view::<FocusMan, R>(at, f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::FocusMan::check_layout();
        assert_eq!(super::FocusMan::SIZE, 0x8e0);
    }
}

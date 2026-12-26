//! `cUVScrollModifier` as typed state (`docs/plans/typed-state.md`): the texture scroll of a
//! modifier block (`+0x4`), which owns it alone. It has no vtable word.
//!
//! It is adopted by its first update. The stream moves the whole block, so the save and the
//! stream constructor release it first.

use crate::ps2f::FpuF32;

ssx3_ee_rt::guest_struct! {
    /// The texture scroll of one object: an offset that moves at a speed for a time, waits, and
    /// starts again, and a rotation of the texture. The times are in seconds.
    pub struct UvScrollModifier: 0x50 {
        0x00 =>
            /// 2 reverses the scroll after each cycle, 6 does too and ramps the speed up and down.
            pub mode: u32,
        0x04 =>
            /// The time in the current cycle or pause.
            pub time: FpuF32,
        0x08 =>
            /// How long a cycle scrolls (`TimeOn`), and how long the pause after it is (`TimeOff`).
            pub time_on: FpuF32,
        0x0c => pub time_off: FpuF32,
        0x10 =>
            /// The rotation of the texture and its step per tick.
            pub angle: FpuF32,
        0x14 => pub angle_step: FpuF32,
        0x20 =>
            /// The rotation's axis; the fourth word is zero.
            pub axis: [FpuF32; 4],
        0x30 =>
            /// The texture offset (`UV`), moved by one towards `[-1, 1]` in an update that leaves it
            /// outside, and its speed (`UVScroll`).
            pub u: FpuF32,
        0x34 => pub v: FpuF32,
        0x38 => pub scroll_u: FpuF32,
        0x3c => pub scroll_v: FpuF32,
        0x40 =>
            /// Zero during the pause.
            pub running: u32,
    }
    partial: true
}

#[cfg(test)]
mod tests {
    use super::UvScrollModifier;
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn the_view_round_trips_and_leaves_the_gaps_alone() {
        const BASE: u32 = 0x0010_0000;
        UvScrollModifier::check_layout();
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..UvScrollModifier::SIZE)
            .map(|i| (i * 7 + 3) as u8)
            .collect();
        c.bus.write_bytes(BASE, &bytes);
        let m = UvScrollModifier::load(&mut c.bus, BASE);
        c.bus
            .write_bytes(BASE, &[0; UvScrollModifier::SIZE as usize]);
        m.store(&mut c.bus, BASE);
        let mut expect = bytes;
        for gap in [0x18..0x20, 0x44..0x50] {
            expect[gap].fill(0);
        }
        assert_eq!(c.bus.read_bytes(BASE, expect.len()), expect);
    }
}

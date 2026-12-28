//! The lens manager's view count and busy word (`LensFX` block `+0x6490`,
//! `docs/plans/typed-state.md`), typed in base because the game module writes them and does not
//! depend on the effects crate. The head of the block is `ssx3_game_visualfx::lensfx_state::LensFx`.
//!
//! What stays guest: `+0x6498` (no reader), the vtable word `+0x649c` and the packets and pixels
//! from `+0x64a0`, which the DMA reads and writes.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// The two words of the lens manager behind the flare sets.
    pub struct LensViews: 0x8 {
        0x0 =>
            /// The number of views the effect draws for.
            pub view_count: i32,
        0x4 =>
            /// Set while the effect is busy (the constructor writes 1).
            pub busy: u32,
    }
    partial: true
}

impl LensViews {
    /// Where the words sit in the manager's block.
    pub const OFFSET: u32 = 0x6490;

    /// The address of the words of the manager at `lens`.
    pub fn at(lens: u32) -> u32 {
        lens.wrapping_add(Self::OFFSET)
    }
}

/// Read the words of the manager at `lens` (typed when live, else the guest words).
pub fn read_lens_views<R>(c: &mut Cpu, lens: u32, f: impl FnOnce(&LensViews) -> R) -> R {
    c.read_object(LensViews::at(lens), f)
}

/// Change the words of the manager at `lens` (typed when live, else the guest words).
pub fn with_lens_views<R>(c: &mut Cpu, lens: u32, f: impl FnOnce(&mut LensViews) -> R) -> R {
    c.with_view(LensViews::at(lens), f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENS: u32 = 0x0010_0000;

    #[test]
    fn layout() {
        LensViews::check_layout();
        assert_eq!(LensViews::at(LENS), LENS + 0x6490);
    }

    /// A view reads and writes the guest words; a live part owns them and leaves the words around
    /// alone when it is written back.
    #[test]
    fn round_trip_and_neighbours() {
        let mut c = Cpu::detached();
        for off in [0x648c, 0x6498, 0x649c, 0x64a0] {
            c.bus.write32(LENS + off, 0xdead_0000 + off);
        }
        with_lens_views(&mut c, LENS, |v| (v.view_count, v.busy) = (2, 1));
        assert_eq!(c.bus.read32(LENS + 0x6490), 2);
        assert_eq!(c.bus.read32(LENS + 0x6494), 1);

        c.object::<LensViews>(LensViews::at(LENS)).view_count = -3;
        assert_eq!(
            read_lens_views(&mut c, LENS, |v| (v.view_count, v.busy)),
            (-3, 1)
        );
        c.release_object(LensViews::at(LENS));
        assert_eq!(c.bus.read32(LENS + 0x6490), -3i32 as u32);
        assert_eq!(c.bus.read32(LENS + 0x6494), 1);
        for off in [0x648c, 0x6498, 0x649c, 0x64a0] {
            assert_eq!(c.bus.read32(LENS + off), 0xdead_0000 + off);
        }
    }
}

//! `OcclusionMan` (0x114 bytes, `GameModule::occlusion_man`): the occlusion curtains of the
//! loaded sections and, per frame, the ones in view.
//!
//! The curtains are records of the streamed sections and stay in guest RAM, their list links and
//! planes with them: the manager owns the head of the list, the count and the table in view.

ssx3_ee_rt::guest_record! {
    /// A curtain in view.
    pub struct CurtainInView: 0x8 {
        0x0 =>
            pub curtain: u32,
        0x4 =>
            /// Squared, from the eye.
            pub distance: f32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// The occlusion manager.
    pub struct OcclusionMan: 0x114 {
        0x000 =>
            /// The first registered curtain.
            pub head: u32,
        0x004 =>
            /// The number of registered curtains.
            pub curtains: u32,
        0x008 =>
            /// The curtains in view, nearest first.
            pub in_view: [CurtainInView; 32],
        0x108 =>
            pub in_view_count: u32,
        0x10c =>
            /// How many of the curtains in view hide things this frame: at most two, the nearest.
            pub active: i32,
        0x110 =>
            /// Bit `i`: the planes of `in_view[i]` are built.
            pub mask: u32,
    }
}

impl OcclusionMan {
    /// The curtains whose bit is set in `mask`, among the active ones, each with its bit. The
    /// iterator has its own copy of the table, so a reader can use guest memory while it runs.
    pub fn active_in(&self, mask: u32) -> impl Iterator<Item = (u32, u32)> + use<> {
        let active = self.active.max(0) as usize;
        self.in_view
            .into_iter()
            .take(active)
            .enumerate()
            .map(|(i, entry)| (1 << i, entry.curtain))
            .filter(move |(bit, _)| mask & bit != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::OcclusionMan;
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn layout() {
        OcclusionMan::check_layout();
        assert_eq!(OcclusionMan::SIZE, 0x114);
    }

    #[test]
    fn active_curtains_come_with_their_bits() {
        let mut c = Cpu::detached();
        let mut man = OcclusionMan::load(&mut c.bus, 0x0010_0000);
        for (i, entry) in man.in_view.iter_mut().enumerate() {
            entry.curtain = 100 + i as u32;
        }
        let of = |man: &OcclusionMan, mask| man.active_in(mask).collect::<Vec<_>>();
        man.active = 3;
        assert_eq!(of(&man, u32::MAX), [(1, 100), (2, 101), (4, 102)]);
        assert_eq!(of(&man, 0b1010), [(2, 101)]);
        man.active = -1;
        assert_eq!(of(&man, u32::MAX), []);
        man.active = 32;
        assert_eq!(of(&man, 1 << 31), [(1 << 31, 131)]);
    }
}

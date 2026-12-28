//! Typed state for the lens-effects manager (`LensFX`, one 0x6820-byte block per race) and the
//! records inside it (`docs/plans/typed-state.md`).
//!
//! The block holds, in order: the viewport rectangle (`+0x00`), the head ([`LensFx`]), two lists
//! of 256 flare elements (`+0x68`, [`FlareElement`]), a flare set per view (`+0x6070`,
//! [`FlareSet`]), the view count, the busy word and the vtable word (`+0x6490..+0x64a0`), and
//! the packets and pixel buffer of the Z readback (`+0x64a0`). Each record is an object of its
//! own, by its address: the projector and the draw functions get one record, not the manager.
//!
//! What stays guest: the vtable word and the packets and pixels (read and written by the DMA);
//! the view count and the busy word are `ssx3_game_base::lens::LensViews`.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// The lens-effects manager's head: the camera of the view being drawn and the lengths of the
    /// two element lists. It ends where the first element starts, so loading it leaves the
    /// records alone.
    pub struct LensFx: 0x68 {
        0x00 =>
            /// The viewport rectangle (x, y, w, h as float bits).
            pub viewport: [u32; 4],
        0x10 => pub matrix: [u32; 16],
        // As the camera's getter writes them; the last is the far distance.
        0x50 => pub fov: [u32; 3],
        0x60 => pub(crate) counts: [i32; 2],
    }
    partial: true
}

impl LensFx {
    /// The element lists: one per view.
    pub(crate) const LISTS: u32 = 2;
    /// The elements a list holds, as the constructor makes them.
    pub(crate) const LIST_LEN: u32 = 256;
    pub(crate) const LIST_SIZE: u32 = Self::LIST_LEN * FlareElement::SIZE;
    const COUNTS: u32 = 0x60;
    /// The first flare set, eight bytes behind the last element.
    const SETS: u32 = Self::SIZE + Self::LISTS * Self::LIST_SIZE + 8;

    /// The address of the length of list `list`.
    pub(crate) fn count_addr(base: u32, list: u32) -> u32 {
        base.wrapping_add(Self::COUNTS)
            .wrapping_add(list.wrapping_mul(4))
    }

    /// The address of element `index` of list `list`.
    pub(crate) fn element_at(base: u32, list: u32, index: u32) -> u32 {
        base.wrapping_add(Self::SIZE)
            .wrapping_add(list.wrapping_mul(Self::LIST_SIZE))
            .wrapping_add(index.wrapping_mul(FlareElement::SIZE))
    }

    /// The address of the flare set of view `view`.
    pub(crate) fn set_at(base: u32, view: u32) -> u32 {
        base.wrapping_add(Self::SETS)
            .wrapping_add(view.wrapping_mul(FlareSet::SIZE))
    }
}

/// [`LensFx::element_at`] for a caller that reads or writes the element. Behind the two lists lie
/// the flare sets: an element over a live one halts, its bytes there are stale.
pub(crate) fn element_addr(c: &mut Cpu, lens: u32, view: u32, index: u32) -> u32 {
    let at = LensFx::element_at(lens, view, index);
    for set in [0, 1].map(|v| LensFx::set_at(lens, v)) {
        let over =
            at.wrapping_sub(set) < FlareSet::SIZE || set.wrapping_sub(at) < FlareElement::SIZE;
        if over && c.live_object::<FlareSet>(set).is_some() {
            panic!("LensFX: element {index} of view {view} lies over a flare set");
        }
    }
    at
}

/// [`LensFx::set_at`] for a caller that uses the set. A third one would lie over the view count
/// and the packets, which the game module and the DMA use.
pub(crate) fn set_addr(c: &mut Cpu, lens: u32, view: u32) -> u32 {
    if view >= LensFx::LISTS && c.live_object::<FlareSet>(LensFx::set_at(lens, 0)).is_some() {
        panic!("LensFX: flare set {view} of {}", LensFx::LISTS);
    }
    LensFx::set_at(lens, view)
}

/// The length of element list `list`. A list past the two real ones has its count word inside
/// the first elements, as in the old layout.
pub(crate) fn list_count(c: &mut Cpu, lens: u32, list: u32) -> i32 {
    if list < LensFx::LISTS {
        return c.read_object::<LensFx, _>(lens, |f| f.counts[list as usize]);
    }
    let at = LensFx::count_addr(lens, list);
    c.peek_span(at, 4, |c| c.bus.read32(at)) as i32
}

ssx3_ee_rt::guest_struct! {
    /// One flare element of a list: the light source and where it is on the screen. The first
    /// 0x28 bytes are the record the visibility query reads.
    pub(crate) struct FlareElement: 0x30 {
        // The rectangle around the light (x, y, w, h), then the one to read back.
        0x00 => pub(crate) rect: [u32; 8],
        0x20 => pub(crate) source: u32,
        0x24 => pub(crate) depth: u32,
        0x28 => pub(crate) x_offset: u32,
        // Visible, on screen.
        0x2c => pub(crate) flags: [u16; 2],
    }
}

ssx3_ee_rt::guest_struct! {
    /// The sun of one view (`cSunHalo`): its place on the screen and its flares. The first 0x28
    /// bytes are the record the visibility query reads.
    pub struct FlareSet: 0x210 {
        0x00 => pub rect: [u32; 4],
        0x10 => pub clamped: [u32; 4],
        0x24 => pub depth: u32,
        // Visible, on screen.
        0x2c => pub flags: [u16; 2],
        // Per flare: type, distance along the ray from the sun, size, colour (four words).
        0x30 => pub(crate) entries: [[u32; 7]; 16],
        0x1f0 => pub sun: [u32; 4],
        0x200 => pub(crate) count: i32,
        0x204 => pub intensity: u32,
    }
    partial: true
}

/// Take the manager at `lens`, the first `elements` elements of each list and both flare sets into
/// typed objects with other bytes in RAM ([`crate::difftest::adopt_stale`]).
#[cfg(test)]
pub(crate) fn live_lens(c: &mut Cpu, lens: u32, elements: u32) {
    use crate::difftest::adopt_stale;
    adopt_stale::<LensFx>(c, lens);
    for list in 0..LensFx::LISTS {
        for i in 0..elements {
            adopt_stale::<FlareElement>(c, LensFx::element_at(lens, list, i));
        }
        adopt_stale::<FlareSet>(c, LensFx::set_at(lens, list));
    }
}

/// The message `f` halts with.
#[cfg(test)]
pub(crate) fn halt_message(f: impl FnOnce()) -> String {
    let halt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).expect_err("no halt");
    *halt.downcast::<String>().expect("a formatted message")
}

#[cfg(test)]
mod tests {
    use super::{FlareElement, FlareSet, LensFx, element_addr, halt_message, list_count, set_addr};
    use ssx3_ee_rt::Cpu;

    const LENS: u32 = 0x0010_0000;

    #[test]
    fn layouts() {
        LensFx::check_layout();
        FlareElement::check_layout();
        FlareSet::check_layout();
        assert_eq!(LensFx::element_at(LENS, 1, 255), LENS + 0x6038);
        assert_eq!(
            [0, 1].map(|v| LensFx::set_at(LENS, v)),
            [LENS + 0x6070, LENS + 0x6280]
        );
    }

    /// An element or a set past the two lists has an address only while no flare set is live.
    #[test]
    fn records_over_a_live_set_halt() {
        let mut c = Cpu::detached();
        // The first and the last element that touch the sets, by either list.
        let over = [(1, 256), (0, 512), (2, 0), (1, 278), (2, 22)];
        for (view, index) in over {
            let at = element_addr(&mut c, LENS, view, index);
            assert_eq!(at, LensFx::element_at(LENS, view, index));
        }
        assert_eq!(set_addr(&mut c, LENS, 2), LENS + 0x6490);
        for view in 0..2 {
            c.object::<FlareSet>(LensFx::set_at(LENS, view));
        }
        for (view, index) in over {
            let halt = halt_message(|| _ = element_addr(&mut c, LENS, view, index));
            assert_eq!(
                halt,
                format!("LensFX: element {index} of view {view} lies over a flare set")
            );
        }
        assert_eq!(
            halt_message(|| _ = set_addr(&mut c, LENS, 2)),
            "LensFX: flare set 2 of 2"
        );
        for (view, index) in [(0, 256), (1, 255), (1, 279), (2, 23), (0, u32::MAX)] {
            element_addr(&mut c, LENS, view, index);
        }
        assert_eq!(set_addr(&mut c, LENS, 1), LENS + 0x6280);
    }

    /// The manager's load and write-back leave the records in its block alone.
    #[test]
    fn head_and_records_are_apart() {
        let mut c = Cpu::detached();
        let (first, set) = (LENS + 0x68, LENS + 0x6070);
        c.object::<FlareElement>(first).source = 1;
        c.object::<FlareSet>(set).count = 2;
        c.object::<LensFx>(LENS).counts = [3, 4];
        // The words between the records are the game module's and the DMA's.
        c.bus.write32(LENS + 0x6490, 5);
        c.bus.write32(LENS + 0x64a0, 6);
        c.release_object(LENS);
        assert_eq!(c.bus.read32(LENS + 0x60), 3);
        assert_eq!(c.object::<FlareElement>(first).source, 1);
        c.flush_objects();
        assert_eq!(c.bus.read32(first + 0x20), 1);
        assert_eq!(c.bus.read32(set + 0x200), 2);
        assert_eq!(c.bus.read32(LENS + 0x6490), 5);
        assert_eq!(c.bus.read32(LENS + 0x64a0), 6);
    }

    /// The count of a list past the two is a word of an element, live or not.
    #[test]
    fn counts_past_the_lists_are_element_words() {
        let mut c = Cpu::detached();
        c.object::<LensFx>(LENS).counts = [3, 4];
        c.object::<FlareElement>(LENS + 0x68).rect[0] = 7;
        assert_eq!([0, 1, 2].map(|i| list_count(&mut c, LENS, i)), [3, 4, 7]);
    }
}

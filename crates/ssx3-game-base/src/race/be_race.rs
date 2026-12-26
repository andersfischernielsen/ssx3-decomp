//! The race back-end state singleton (`cBERaceState`, 8 bytes, allocation "BERace"): the
//! context word the state was created for. The vtable word stays guest: virtual dispatch
//! (`BELibrary_GetInterface` and the state callbacks) loads its target through it, and the
//! creator and destructor go on writing it to RAM. Only the creator writes the context; the
//! `onEnter`/`onExit` callbacks touch the interface singletons, not this block.

ssx3_ee_rt::guest_struct! {
    /// The race back-end state.
    pub struct BERace: 0x8 {
        0x00 => pub context: u32,
    }
    skip [(0x4, 0x4)]
}

#[cfg(test)]
mod tests {
    use super::BERace;
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn layout() {
        BERace::check_layout();
        assert_eq!(BERace::SIZE, 0x8);
    }

    #[test]
    fn view_round_trips_and_keeps_the_vtable_word() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        c.bus.write32(base, 0x1111_2222);
        c.bus.write32(base + 4, 0x0045_abe8);
        let mut state = BERace::load(&mut c.bus, base);
        assert_eq!(state.context, 0x1111_2222);
        state.context = 0x3333_4444;
        // Dispatch changed the vtable word in RAM meanwhile; the view must not restore the old one.
        c.bus.write32(base + 4, 0x5555_6666);
        state.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base), 0x3333_4444);
        assert_eq!(c.bus.read32(base + 4), 0x5555_6666);
    }
}

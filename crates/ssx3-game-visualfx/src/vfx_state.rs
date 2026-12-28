//! `cPS2VisualEffectsMan` (0x48, `docs/plans/typed-state.md`): the 17 effect pointers.
//!
//! What stays guest: the vtable word `+0x44` (`VfxProcess_Update`/`_Render`, the dtor and the
//! ctors read it) and the effect objects themselves.

use ssx3_ee_rt::Cpu;

/// The effect pointers (`m_RenderToggles` .. `m_PathArrow`).
pub const EFFECTS: usize = 17;

ssx3_ee_rt::guest_struct! {
    /// `cPS2VisualEffectsMan`.
    pub struct VfxMan: 0x48 {
        0x00 =>
            /// The effects; `+0x18` the DetailSystem, `+0x40` the PathArrow.
            pub effects: [u32; EFFECTS],
    }
    skip [(0x44, 4)]
}

/// Read the manager at `man` (typed when live, else the guest words).
pub fn read_vfx_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&VfxMan) -> R) -> R {
    c.read_object(man, f)
}

/// Change the manager at `man` (typed when live, else the guest words).
pub fn with_vfx_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut VfxMan) -> R) -> R {
    c.with_view(man, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAN: u32 = 0x0010_0000;

    #[test]
    fn layout() {
        VfxMan::check_layout();
        assert_eq!(EFFECTS * 4 + 4, VfxMan::SIZE as usize);
    }

    /// The effects change; the vtable word and the words around the block keep their bytes.
    #[test]
    fn a_part_leaves_the_vtable_word_alone() {
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..0x50u32).map(|i| (i * 9 + 2) as u8).collect();
        c.bus.write_bytes(MAN, &bytes);
        let mut expect = bytes;
        let m = c.object::<VfxMan>(MAN);
        m.effects[16] = 0x0040_0000;
        m.effects[0] = 7;
        expect[0x40..0x44].copy_from_slice(&0x0040_0000u32.to_le_bytes());
        expect[0..4].copy_from_slice(&7u32.to_le_bytes());
        c.bus.write32(MAN + 0x44, 0x0048_7da0);
        expect[0x44..0x48].copy_from_slice(&0x0048_7da0u32.to_le_bytes());
        c.release_object(MAN);
        assert_eq!(c.bus.read_bytes(MAN, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write32(MAN + 0x18, 0x1234);
        assert_eq!(read_vfx_man(&mut c, MAN, |m| m.effects[6]), 0x1234);
        with_vfx_man(&mut c, MAN, |m| m.effects[16] = 9);
        assert_eq!(c.bus.read32(MAN + 0x40), 9);
        assert_eq!(read_vfx_man(&mut c, MAN, |m| m.effects[16]), 9);
    }
}

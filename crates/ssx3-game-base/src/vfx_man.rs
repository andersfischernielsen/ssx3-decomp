//! The two visual-effects managers as typed state (`docs/plans/typed-state.md`):
//! `cPS2VisualEffectsMan` (0x48: the 17 effect pointers and the vtable word) and
//! `PS2AIVisualEffectsMan` (0x8: the avalanche and the vtable word).
//!
//! The vtable words are typed fields; virtual calls through them use
//! [`typed_vcall`](crate::call::typed_vcall). What stays guest: the effect objects themselves
//! (their own vtables are read by `gvcall`).

use ssx3_ee_rt::Cpu;

/// The effect pointers (`m_RenderToggles` .. `m_PathArrow`).
pub const EFFECTS: usize = 17;

ssx3_ee_rt::guest_struct! {
    /// `cPS2VisualEffectsMan`.
    pub struct VfxMan: 0x48 {
        0x00 =>
            /// The effects; `+0x18` the DetailSystem, `+0x40` the PathArrow.
            pub effects: [u32; EFFECTS],
        0x44 =>
            /// The vtable word (`VfxProcess_Update`/`_Render`, the dtor and the ctors).
            pub vptr: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `PS2AIVisualEffectsMan` (`include/visualfx/aivisualeffectsman.h`), allocated by
    /// `PS2AIVisualEffectsMan_Create` and published at `gp + 0xa90`.
    pub struct AiVfxMan: 0x8 {
        0x0 =>
            /// `m_Avalanche`: the avalanche effect (`Avalanche*`).
            pub avalanche: u32,
        0x4 =>
            /// The vtable word (`AIVfxProcess_Update`/`_Render`).
            pub vptr: u32,
    }
}

/// Read the manager at `man` (typed when live, else the guest words).
pub fn read_vfx_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&VfxMan) -> R) -> R {
    c.read_object(man, f)
}

/// Change the manager at `man` (typed when live, else the guest words).
pub fn with_vfx_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut VfxMan) -> R) -> R {
    c.with_view(man, f)
}

/// `PS2AIVisualEffectsMan_Create` allocated `man`: adopt it (after the alloc, before the ctor).
pub fn adopt_ai_vfx_man(c: &mut Cpu, man: u32) {
    c.object::<AiVfxMan>(man);
}

/// Read the AI manager at `man` (typed when live, else the guest words).
pub fn read_ai_vfx_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&AiVfxMan) -> R) -> R {
    c.read_object(man, f)
}

/// Change the AI manager at `man` (typed when live, else the guest words).
pub fn with_ai_vfx_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut AiVfxMan) -> R) -> R {
    c.with_view(man, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAN: u32 = 0x0010_0000;

    #[test]
    fn layout() {
        VfxMan::check_layout();
        AiVfxMan::check_layout();
        assert_eq!(EFFECTS * 4 + 4, VfxMan::SIZE as usize);
        let named: usize = AiVfxMan::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, AiVfxMan::SIZE as usize);
    }

    /// The effects and the vtable word change; the words around the block keep their bytes.
    #[test]
    fn a_part_leaves_its_surroundings_alone() {
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..0x60u32).map(|i| (i * 9 + 2) as u8).collect();
        c.bus.write_bytes(MAN, &bytes);
        let mut expect = bytes;
        let m = c.object::<VfxMan>(MAN);
        m.effects[16] = 0x0040_0000;
        m.effects[0] = 7;
        m.vptr = 0x0048_7da0;
        expect[0x40..0x44].copy_from_slice(&0x0040_0000u32.to_le_bytes());
        expect[0..4].copy_from_slice(&7u32.to_le_bytes());
        expect[0x44..0x48].copy_from_slice(&0x0048_7da0u32.to_le_bytes());
        let ai = MAN + 0x48;
        let a = c.object::<AiVfxMan>(ai);
        a.avalanche = 0x1234;
        a.vptr = 0x0048_7d78;
        expect[0x48..0x4c].copy_from_slice(&0x1234u32.to_le_bytes());
        expect[0x4c..0x50].copy_from_slice(&0x0048_7d78u32.to_le_bytes());
        c.release_object(MAN);
        c.release_object(ai);
        assert_eq!(c.bus.read_bytes(MAN, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write32(MAN + 0x18, 0x1234);
        c.bus.write32(MAN + 0x44, 0x5678);
        assert_eq!(read_vfx_man(&mut c, MAN, |m| m.effects[6]), 0x1234);
        assert_eq!(read_vfx_man(&mut c, MAN, |m| m.vptr), 0x5678);
        with_vfx_man(&mut c, MAN, |m| m.effects[16] = 9);
        assert_eq!(c.bus.read32(MAN + 0x40), 9);
        assert_eq!(read_vfx_man(&mut c, MAN, |m| m.effects[16]), 9);

        let ai = MAN + 0x100;
        c.bus.write32(ai + 4, 0x99);
        assert_eq!(read_ai_vfx_man(&mut c, ai, |m| m.vptr), 0x99);
        with_ai_vfx_man(&mut c, ai, |m| m.avalanche = 5);
        assert_eq!(c.bus.read32(ai), 5);
        assert_eq!(read_ai_vfx_man(&mut c, ai, |m| m.avalanche), 5);
    }

    /// Freeing the block writes the adopted manager back and drops it.
    #[test]
    fn freeing_the_block_writes_the_manager_back() {
        let mut c = Cpu::detached();
        c.note_block(MAN, 8);
        adopt_ai_vfx_man(&mut c, MAN);
        with_ai_vfx_man(&mut c, MAN, |m| m.avalanche = 0xabc);
        c.free_block(MAN);
        assert_eq!(c.bus.read32(MAN), 0xabc);
        assert!(c.live_object::<AiVfxMan>(MAN).is_none());
    }
}

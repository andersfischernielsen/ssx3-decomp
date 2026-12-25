//! What every moving object (`cMoveNode`, `ModObj`) has in common beside its `WorldObj` base, and
//! the modifier block it owns, as typed state (`docs/plans/typed-state.md`).
//!
//! A [`ModPart`] lives at the address of the `ModObj`, which is not always the start of its
//! memory block: animated objects hold theirs further in. The links, vtable, type, flags and
//! instance before it stay guest, and so do the two lists of a modifier block.
//!
//! The readers here return pointers as the game loads them, sign-extended.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;

ssx3_ee_rt::guest_struct! {
    /// The words `ModObj` adds to a world object.
    pub struct ModPart: 0x2c {
        0x1c =>
            /// The modifier block, which the object owns (0: none).
            pub block: u32,
        0x20 =>
            /// Updates left until a collision may run the object's script again.
            pub countdown: u32,
        0x24 => pub alpha: f32,
        0x28 =>
            /// Nonzero: not drawn.
            pub hidden: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The single modifiers of a block, each owned by it (0: none). The heads of its effect list
    /// (`+0x10`) and rail list (`+0x1c`) follow; they are list nodes themselves and stay guest.
    pub struct ModifierBlock: 0x10 {
        0x0 => pub transform: u32,
        0x4 => pub uv_scroll: u32,
        0x8 => pub tex_flip: u32,
        0xc =>
            /// The physics modifier: a boost.
            pub boost: u32,
    }
}

impl ModPart {
    /// A new object: no block, visible.
    pub fn reset(&mut self) {
        self.block = 0;
        self.countdown = 0;
        self.alpha = 1.0;
        self.hidden = 0;
    }
}

impl ModifierBlock {
    pub fn clear(&mut self) {
        self.transform = 0;
        self.uv_scroll = 0;
        self.tex_flip = 0;
        self.boost = 0;
    }
}

/// The modifier block of the `ModObj` at `object`.
pub fn block_of(c: &mut Cpu, object: u32) -> u64 {
    sx(c.read_object(object, |o: &ModPart| o.block))
}

/// The transform modifier of a block.
pub fn transform_of(c: &mut Cpu, block: u32) -> u64 {
    sx(c.read_object(block, |b: &ModifierBlock| b.transform))
}

/// The UV scroller of a block.
pub fn uv_scroll_of(c: &mut Cpu, block: u32) -> u64 {
    sx(c.read_object(block, |b: &ModifierBlock| b.uv_scroll))
}

/// The texture flipper of a block.
pub fn tex_flip_of(c: &mut Cpu, block: u32) -> u64 {
    sx(c.read_object(block, |b: &ModifierBlock| b.tex_flip))
}

/// The boost of a block.
pub fn boost_of(c: &mut Cpu, block: u32) -> u64 {
    sx(c.read_object(block, |b: &ModifierBlock| b.boost))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the part lies in a plain object, in `AnimObject` and `AnimDelta`, in `AnimTeeter` and
    /// in `AnimCombo`.
    const PARTS: [u32; 4] = [0, 0x30, 0x44, 0x48];

    #[test]
    fn a_part_inside_an_object_leaves_its_neighbours_alone() {
        const OBJECT: u32 = 0x0010_0000;
        ModPart::check_layout();
        ModifierBlock::check_layout();
        for base in PARTS {
            let mut c = Cpu::detached();
            let bytes: Vec<u8> = (0..0x100).map(|i| (i * 7 + 3) as u8).collect();
            c.bus.write_bytes(OBJECT, &bytes);
            let part = OBJECT + base;
            let live = c.object::<ModPart>(part);
            live.reset();
            (live.block, live.countdown, live.hidden) = (0x8123_4567, 2, 3);
            assert_eq!(block_of(&mut c, part), 0xffff_ffff_8123_4567);
            c.release_object(part);
            let mut expect = bytes;
            for (at, v) in [
                (0x1c, 0x8123_4567u32),
                (0x20, 2),
                (0x24, 0x3f80_0000),
                (0x28, 3),
            ] {
                let at = (base + at) as usize;
                expect[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            assert_eq!(c.bus.read_bytes(OBJECT, expect.len()), expect);
        }
    }

    /// A free of the outer object writes the part inside it back, and what is built there next
    /// has its own words. So it does when the allocator hands out memory that was not freed.
    #[test]
    fn a_part_goes_with_the_memory_around_it() {
        const OBJECT: u32 = 0x0010_0000;
        const SIZE: u32 = 0x100;
        for base in PARTS {
            let mut c = Cpu::detached();
            let (part, countdown) = (OBJECT + base, OBJECT + base + 0x20);
            c.note_block(OBJECT, SIZE);
            let bytes: Vec<u8> = (0..SIZE).map(|i| (i * 7 + 3) as u8).collect();
            c.bus.write_bytes(OBJECT, &bytes);
            c.object::<ModPart>(part).countdown = 2;
            c.free_block(OBJECT);
            assert!(c.live_object::<ModPart>(part).is_none());
            let mut expect = bytes;
            let at = (base + 0x20) as usize;
            expect[at..at + 4].copy_from_slice(&2u32.to_le_bytes());
            assert_eq!(c.bus.read_bytes(OBJECT, expect.len()), expect);

            c.note_block(OBJECT, SIZE);
            c.bus.write32(countdown, 7);
            let next = c.object::<ModPart>(part);
            assert_eq!(next.countdown, 7);
            next.countdown = 9;
            c.note_block(OBJECT, SIZE);
            assert!(c.live_object::<ModPart>(part).is_none());
            assert_eq!(c.bus.read32(countdown), 7);
        }
    }
}

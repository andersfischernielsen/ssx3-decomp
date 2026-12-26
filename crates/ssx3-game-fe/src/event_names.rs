//! For fixtures: the executable's tables of event name strings, which the synthetic test image
//! does not hold (`difftest::elf_image`). A fixture points every entry at a name of its own, as
//! the game's point at the game's names.

use ssx3_ee_rt::Cpu;

/// The tables: each word points at a NUL-terminated name.
pub const TABLES: std::ops::Range<u32> = 0x0044_1540..0x0044_1630;

/// Point every entry of [`TABLES`] at its own name (`name00`, `name01`, ...), 0x10 bytes each
/// from `text` on (0x3c0 bytes in all).
pub fn fill(c: &mut Cpu, text: u32) {
    for (i, entry) in TABLES.step_by(4).enumerate() {
        let at = text + 0x10 * i as u32;
        for (a, byte) in (at..).zip(format!("name{i:02}").bytes().chain([0])) {
            c.bus.write8(a, byte);
        }
        c.bus.write32(entry, at);
    }
}

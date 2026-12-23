//! Fixtures for the tests of the audio system: the paths of its files.

use crate::difftest::{self, elf_image, Rng};
use crate::driver_fakes::{pick, record, Script};
use ssx3_ee_rt::cpu::reg::A2;
use ssx3_ee_rt::Cpu;
use std::ops::Range;
use std::sync::OnceLock;

pub(crate) const BANK_LOAD: u32 = 0x0028_bd10;

/// The game's texts for the paths of the sound files, and the longest character of its C library,
/// without which `sprintf` makes no text: copying all of the game's image takes too long.
pub(crate) fn texts(c: &mut Cpu) {
    const RANGES: [Range<u32>; 3] = [
        0x0045_5140..0x0045_5144,
        0x0048_32f0..0x0048_3440,
        0x004a_3580..0x004a_37e8,
    ];
    static TEXTS: OnceLock<Vec<(u32, u8)>> = OnceLock::new();
    let texts = TEXTS.get_or_init(|| {
        let mut image = difftest::fresh();
        elf_image(&mut image);
        let bytes = RANGES.into_iter().flatten();
        bytes.map(|at| (at, image.bus.read8(at))).collect()
    });
    for &(at, byte) in texts {
        c.bus.write8(at, byte);
    }
}

/// Text of up to `longest` characters at `at`.
pub(crate) fn text(c: &mut Cpu, r: &mut Rng, at: u32, longest: u32) {
    let length = pick(r, &[0, 1, 9, longest]);
    for i in 0..length {
        let byte = pick(r, b"ab%\\.");
        c.bus.write8(at + i, byte);
    }
    c.bus.write8(at + length, 0);
}

/// Records the text at `at`, for a path on the caller's stack.
pub(crate) fn record_text(c: &mut Cpu, at: u32) {
    let bytes = (at..).map(|at| u32::from(c.bus.read8(at)));
    let text: Vec<u32> = bytes.take_while(|&byte| byte != 0).collect();
    record(text);
}

/// The load of a bank must get the right path.
pub(crate) fn record_path(s: &mut Script) {
    s.effect(BANK_LOAD, |c, _| record_text(c, c.g[A2][0] as u32));
}

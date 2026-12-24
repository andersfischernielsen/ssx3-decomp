//! `src/main/debugmenu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::guest::Addr;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Memory heap.

// ---------------------------------------------------------------------------
// Menu hooks and thunks.

// ---------------------------------------------------------------------------
// Destructors.

// ---------------------------------------------------------------------------
// Menu destructors.

// ---------------------------------------------------------------------------
// Front-end lifecycle.

// ---------------------------------------------------------------------------
// PlantsMenu_dtor (0x000024f860).

/// `int MPEG2_Get_Bits(int n)` — read `n` bits from the MPEG-2 bit reader.
pub(crate) const MPEG2_GET_BITS: u32 = 0x003b_1300;

/// The MPEG-2 decoder's bit reader state pointer (`0x510000 - 0x5f78`).
pub(crate) const MPEG2_BIT_STATE: u32 = 0x0050_a088;

// ---------------------------------------------------------------------------
// MPEG-2 picture coding extension.

/// `void MPEG2_picture_coding_extension(void)` (0x3b20b8): read the 21 fields
/// of the picture coding extension into the decoder state. The bit widths and
/// return addresses are the original's call schedule.
pub(crate) const PCE_FIRST: [(u32, u32); 16] = [
    (4, 0x003b_20d4),
    (4, 0x003b_20e8),
    (4, 0x003b_20f4),
    (4, 0x003b_2100),
    (2, 0x003b_210c),
    (2, 0x003b_211c),
    (1, 0x003b_212c),
    (1, 0x003b_213c),
    (1, 0x003b_214c),
    (1, 0x003b_215c),
    (1, 0x003b_216c),
    (1, 0x003b_217c),
    (1, 0x003b_218c),
    (1, 0x003b_219c),
    (1, 0x003b_21ac),
    (1, 0x003b_21bc),
];

pub(crate) const PCE_LAST: [(u32, u32); 5] = [
    (1, 0x003b_21d0),
    (3, 0x003b_21e0),
    (1, 0x003b_21f0),
    (7, 0x003b_2200),
    (8, 0x003b_2210),
];

pub fn mpeg2_picture_coding_extension(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 68;
        let frame = Frame::open(c, 0x30);
        c.g[A0][0] = 4;
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        frame.save_ra(c, 0);
        c.g[S1][0] = 0x0051_0000;
        // The state block starts at 0x510000-0x6a90 and grows by four bytes
        // per field; two fields live in the bit reader's sub-object.
        c.g[S0][0] = 0x0051_0000;
        c.g[S0][0] = sx(0x0051_0000u32.wrapping_sub(0x6a90));
        let base = r32(c, S0);

        // Store field `i` where the original does: fields 10 and 12 live in
        // the bit reader's sub-object, the rest walk the state block.
        fn store(c: &mut Cpu, base: u32, i: usize, v: u64) {
            let dst = match i {
                9 => (Addr(MPEG2_BIT_STATE).lw(c) as u32).wrapping_add(0x428),
                11 => (Addr(MPEG2_BIT_STATE).lw(c) as u32).wrapping_add(0x42c),
                _ => base.wrapping_add(4 * (i - usize::from(i > 9) - usize::from(i > 11)) as u32),
            };
            Addr(dst).sw(c, v);
        }

        for (i, &(width, ret)) in PCE_FIRST.iter().enumerate() {
            match i {
                4..=9 | 11 | 13..=15 => c.g[V1][0] = 0x0051_0000,
                10 | 12 => c.g[V1][0] = Addr(MPEG2_BIT_STATE).lw(c),
                _ => {}
            }
            c.g[A0][0] = width as u64;
            call_ptr(c, MPEG2_GET_BITS, ret)?;
            let v = c.g[V0][0];
            store(c, base, i, v);
        }

        // The sixteenth field gates the rest of the extension.
        if c.g[V0][0] == 0 {
            c.cycles += 5;
            frame.restore(c, S0, 0x20);
            frame.restore(c, S1, 0x10);
            frame.restore_ra(c, 0);
            frame.close(c);
            return Ok(());
        }

        c.cycles += 20;
        for (i, &(width, ret)) in PCE_LAST.iter().enumerate() {
            c.g[V1][0] = 0x0051_0000;
            c.g[A0][0] = width as u64;
            call_ptr(c, MPEG2_GET_BITS, ret)?;
            Addr(base.wrapping_add(0x38 + 4 * i as u32)).sw(c, c.g[V0][0]);
        }

        c.cycles += 5;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Options-menu page destructors.
//
// Every one of these destroys a fixed set of `MenuSysItem`s (with the
// non-deleting flag value 2) and then the page itself.

// Offsets of the shadow menu's items and vtable in the `cShadowMenu` object.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------

    // -------------------------------------------------------------- Menu dtor.

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    /// `init` (a0) zero: the dtor chain; non-zero: the ctor chain; `prio`
    /// (a1) 0xFFFF runs the body at all.
    pub(crate) fn setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0xe8d8, 0);
        c.g[A0][0] = (seed % 2) as u64;
        c.g[A1][0] = if seed % 5 == 0 { 0 } else { 0xFFFF };
        c.g[A2][0] = DATA as u64;
        c.pc = 0x0024_e8d8;
    }

    #[test]
    fn visual_effects_menus_static_init_destroy_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s06::f_0024e8d8__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 3, "paths: {seen:?}");
    }
}

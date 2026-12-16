//! `src/dirtysock/dnasauth.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// The address `off` bytes past the pointer in register `reg` (read after a
/// call: callee-saved registers may only be trusted from the register).
pub(crate) fn oc1545_field(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    use crate::difftest::elf_image;

    use crate::difftest::events::driven;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::GAME_GP;
    use std::ptr::addr_of_mut;

    /// Gate word of this module's callee fakes (own address and magic in the
    /// machine's RAM, so other tests' machines run the real bodies). The
    /// results the fakes return sit after it: word `16 + 4 * index` holds
    /// `1 + value` (0 = leave the fakes' default).
    pub(crate) const OC1527_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC1527_MAGIC: u32 = 0x1527_f00d;

    /// The logged call; the result comes from the target's mailbox word.
    pub(crate) fn oc1527_fake(c: &mut Cpu, target: u32, idx: u32) {
        fakes::fake_call(c, target);
        let w = c.bus.read32(OC1527_CTRL + 0x10 + 4 * idx);
        if w != 0 {
            c.g[V0][0] = (w - 1) as u64;
        }
    }

    /// Forces the result of the callee with fake index `idx`.
    pub(crate) fn oc1527_result(c: &mut Cpu, idx: u32, value: u32) {
        c.bus.write32(OC1527_CTRL + 0x10 + 4 * idx, value + 1);
    }

    /// Hooked fakes, scrambled registers, the game image, the gate on.
    pub(crate) fn oc1527_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
    ) -> crate::difftest::Rng {
        oc1527_hook();
        let r = machine(c, seed, salt, calls);
        elf_image(c);
        c.bus.write32(OC1527_CTRL, OC1527_MAGIC);
        r
    }

    pub(crate) fn oc1527_fake_00256460(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_00256460),
                ee::s06::f_00256460__generated,
            );
        }
        oc1527_fake(c, 0x00256460, 0);
    }

    pub(crate) fn oc1527_fake_00256510(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_00256510),
                ee::s06::f_00256510__generated,
            );
        }
        oc1527_fake(c, 0x00256510, 1);
    }

    pub(crate) fn oc1527_fake_002565e0(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_002565e0),
                ee::s06::f_002565e0__generated,
            );
        }
        oc1527_fake(c, 0x002565e0, 2);
    }

    pub(crate) fn oc1527_fake_0040baa8(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040baa8),
                ee::s15::f_0040baa8__generated,
            );
        }
        oc1527_fake(c, 0x0040baa8, 3);
    }

    pub(crate) fn oc1527_fake_0040b9e8(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040b9e8),
                ee::s15::f_0040b9e8__generated,
            );
        }
        oc1527_fake(c, 0x0040b9e8, 4);
    }

    pub(crate) fn oc1527_fake_0040bb38(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040bb38),
                ee::s15::f_0040bb38__generated,
            );
        }
        oc1527_fake(c, 0x0040bb38, 5);
    }

    pub(crate) fn oc1527_fake_0040bc08(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040bc08),
                ee::s15::f_0040bc08__generated,
            );
        }
        oc1527_fake(c, 0x0040bc08, 6);
    }

    pub(crate) fn oc1527_fake_00402520(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_00402520),
                ee::s15::f_00402520__generated,
            );
        }
        oc1527_fake(c, 0x00402520, 7);
    }

    pub(crate) fn oc1527_fake_0040bfe0(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040bfe0),
                ee::s15::f_0040bfe0__generated,
            );
        }
        oc1527_fake(c, 0x0040bfe0, 8);
    }

    /// Puts every fake in its override slot (once per process).
    pub(crate) fn oc1527_hook() {
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00256460),
            oc1527_fake_00256460,
            fakes::prev_cell(oc1527_fake_00256460),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00256510),
            oc1527_fake_00256510,
            fakes::prev_cell(oc1527_fake_00256510),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_002565E0),
            oc1527_fake_002565e0,
            fakes::prev_cell(oc1527_fake_002565e0),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BAA8),
            oc1527_fake_0040baa8,
            fakes::prev_cell(oc1527_fake_0040baa8),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040B9E8),
            oc1527_fake_0040b9e8,
            fakes::prev_cell(oc1527_fake_0040b9e8),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BB38),
            oc1527_fake_0040bb38,
            fakes::prev_cell(oc1527_fake_0040bb38),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BC08),
            oc1527_fake_0040bc08,
            fakes::prev_cell(oc1527_fake_0040bc08),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00402520),
            oc1527_fake_00402520,
            fakes::prev_cell(oc1527_fake_00402520),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BFE0),
            oc1527_fake_0040bfe0,
            fakes::prev_cell(oc1527_fake_0040bfe0),
        );
    }

    /// The paths of the state machine: the cycle totals differ per state.
    #[test]
    fn dnas_auth_update_fixture_covers_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..60 {
            let mut c = crate::difftest::fresh();
            let _ = oc1527_machine(&mut c, seed, 0x2563f8, 0);
            let obj = DATA + 0x1000;
            c.bus.write32(obj, seed % 9);
            c.g[A0][0] = obj as u64;
            c.pc = 0x0025_63f8;
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s06::f_002563f8__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 4,
            "fixture reaches too few paths: {}",
            seen.len()
        );
    }

    /// The world the constructor reads at the end.
    pub(crate) const OC1527_WORLD: u32 = DATA + 0x1800;

    /// Seeds the constructor fixture: `this` at DATA+0x1000, every callee's
    /// result chosen by mixed radices of the seed, resume starts for some seeds.
    pub(crate) fn oc1527_ctor_setup(c: &mut Cpu, seed: u32, calls: u32) {
        const RESUMES: [u32; 13] = [
            0x002c_74bc,
            0x002c_74c8,
            0x002c_74cc,
            0x002c_7500,
            0x002c_7508,
            0x002c_755c,
            0x002c_7560,
            0x002c_7578,
            0x002c_7590,
            0x002c_75b4,
            0x002c_75b8,
            0x002c_75c8,
            0x002c_768c,
        ];
        let mut r = oc1527_machine(c, seed, 0x2c7478, calls);
        let this = DATA + 0x1000;
        c.g[A0][0] = this as u64;
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC1527_WORLD);
        c.bus.write32(OC1527_WORLD + 0x18, r.next_u32());
        // 0x40baa8 (video flag), 0x40b9e8 (region 0..9), 0x40bb38 (language
        // 0..3), 0x40bc08 (aspect 0..2), 0x402520 (date query), 0x40bfe0.
        oc1527_result(c, 3, if seed % 3 == 0 { 0 } else { 5 });
        oc1527_result(c, 4, (seed / 3) % 10);
        oc1527_result(c, 5, (seed / 5) % 4);
        oc1527_result(c, 6, (seed / 7) % 3);
        oc1527_result(c, 7, (seed / 11) % 2);
        c.pc = 0x002c_7478;
        if seed % 7 == 6 {
            c.pc = RESUMES[(seed / 7) as usize % RESUMES.len()];
            c.g[S5][0] = this as u64;
            c.g[S0][0] = 1;
        }
    }

    /// The constructor fixture reaches many distinct paths.
    #[test]
    fn c_ps2_console_config_ctor_fixture_covers_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400 {
            if seed % 7 == 6 {
                continue;
            }
            let mut c = crate::difftest::fresh();
            oc1527_ctor_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s08::f_002c7478__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 12,
            "fixture reaches too few paths: {}",
            seen.len()
        );
    }

    pub(crate) const MAGIC: u32 = 0x1544_c0de;

    // One gate word per fake, each in its own machine's RAM.
    pub(crate) const G_DELETE: u32 = DATA + 0x21_0000;

    pub(crate) const G_STRCPY: u32 = DATA + 0x21_0040;

    pub(crate) const G_STRCPY_A: u32 = DATA + 0x21_0080;

    pub(crate) const G_LOAD_ELF: u32 = DATA + 0x21_00c0;

    pub(crate) const G_ALLOC: u32 = DATA + 0x21_0100;

    pub(crate) const G_PLAY_START: u32 = DATA + 0x21_0140;

    pub(crate) const G_PLAY_E5928: u32 = DATA + 0x21_0180;

    pub(crate) const G_PLAY_E5398: u32 = DATA + 0x21_01c0;

    pub(crate) const G_PLAY_780: u32 = DATA + 0x21_0200;

    pub(crate) const G_PLAY_860: u32 = DATA + 0x21_0240;

    pub(crate) const G_PLAY_6C8: u32 = DATA + 0x21_0280;

    /// Zero answers left for `0x3ae780` (decremented per call).
    pub(crate) const CTR_PLAY_780: u32 = DATA + 0x21_1000;

    /// Non-zero: `0x3ae6c8` answers zero.
    pub(crate) const ZERO_PLAY_6C8: u32 = DATA + 0x21_1004;

    pub(crate) const G_DNAS_NEW: u32 = DATA + 0x21_2000;

    pub(crate) const G_DNAS_INIT: u32 = DATA + 0x21_2040;

    pub(crate) const G_DNAS_START: u32 = DATA + 0x21_2080;

    pub(crate) const G_DNAS_UPDATE: u32 = DATA + 0x21_20c0;

    pub(crate) const G_DNAS_E5928: u32 = DATA + 0x21_2100;

    pub(crate) const G_DNAS_E52B0: u32 = DATA + 0x21_2140;

    pub(crate) const G_DNAS_BEGIN: u32 = DATA + 0x21_2180;

    pub(crate) const G_DNAS_FREE: u32 = DATA + 0x21_21c0;

    pub(crate) const G_DNAS_DTOR: u32 = DATA + 0x21_2200;

    /// Gated fakes: each logs its call when its gate word is `MAGIC` and runs
    /// the body it replaced otherwise.
    macro_rules! gated_fakes {
        ($( ($fake:ident, $gate:expr, $target:expr, $slot:path, $generated:path) ),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32($gate) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $target, ra);
                }
            )*

            /// Hooks the fakes above (once per process).
            fn install_fakes() {
                $(
                    fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
                )*
            }
        };
    }

    gated_fakes! {
        (oc1544_fake_delete, G_DELETE, 0x0031_7e50, ee::s10::OVERRIDE_00317E50, ee::s10::f_00317e50__generated),
        (oc1544_fake_strcpy, G_STRCPY, 0x002c_2508, ee::s08::OVERRIDE_002C2508, ee::s08::f_002c2508__generated),
        (oc1544_fake_strcpy_a, G_STRCPY_A, 0x002c_2540, ee::s08::OVERRIDE_002C2540, ee::s08::f_002c2540__generated),
        (oc1544_fake_load_elf, G_LOAD_ELF, 0x0031_b008, ee::s10::OVERRIDE_0031B008, ee::s10::f_0031b008__generated),
        (oc1544_fake_alloc, G_ALLOC, 0x0025_2f60, ee::s06::OVERRIDE_00252F60, ee::s06::f_00252f60__generated),
        (oc1544_fake_play_start, G_PLAY_START, 0x0025_36c8, ee::s06::OVERRIDE_002536C8, ee::s06::f_002536c8__generated),
        (oc1544_fake_play_e5928, G_PLAY_E5928, 0x003e_5928, ee::s14::OVERRIDE_003E5928, ee::s14::f_003e5928__generated),
        (oc1544_fake_play_e5398, G_PLAY_E5398, 0x003e_5398, ee::s14::OVERRIDE_003E5398, ee::s14::f_003e5398__generated),
        (oc1544_fake_play_860, G_PLAY_860, 0x003a_e860, ee::s13::OVERRIDE_003AE860, ee::s13::f_003ae860__generated),
        (oc1544_fake_dnas_new, G_DNAS_NEW, 0x0031_7d70, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated),
        (oc1544_fake_dnas_init, G_DNAS_INIT, 0x0025_6228, ee::s06::OVERRIDE_00256228, ee::s06::f_00256228__generated),
        (oc1544_fake_dnas_start, G_DNAS_START, 0x0025_6258, ee::s06::OVERRIDE_00256258, ee::s06::f_00256258__generated),
        (oc1544_fake_dnas_e5928, G_DNAS_E5928, 0x003e_5928, ee::s14::OVERRIDE_003E5928, ee::s14::f_003e5928__generated),
        (oc1544_fake_dnas_e52b0, G_DNAS_E52B0, 0x003e_52b0, ee::s14::OVERRIDE_003E52B0, ee::s14::f_003e52b0__generated),
        (oc1544_fake_dnas_begin, G_DNAS_BEGIN, 0x0025_62d0, ee::s06::OVERRIDE_002562D0, ee::s06::f_002562d0__generated),
        (oc1544_fake_dnas_free, G_DNAS_FREE, 0x0025_63a8, ee::s06::OVERRIDE_002563A8, ee::s06::f_002563a8__generated),
        (oc1544_fake_dnas_dtor, G_DNAS_DTOR, 0x0025_61e0, ee::s06::OVERRIDE_002561E0, ee::s06::f_002561e0__generated),
    }

    /// `0x3ae780` answers zero for the first `CTR_PLAY_780` calls.
    pub(crate) fn oc1544_fake_play_780(c: &mut Cpu) {
        if c.bus.read32(G_PLAY_780) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1544_fake_play_780),
                ee::s13::f_003ae780__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let left = c.bus.read32(CTR_PLAY_780);
        if left > 0 {
            c.bus.write32(CTR_PLAY_780, left - 1);
        }
        fakes::fake(c, 0x003a_e780, ra);
        if left > 0 {
            c.g[V0][0] = 0;
        }
    }

    /// `0x3ae6c8` answers zero when `ZERO_PLAY_6C8` is set.
    pub(crate) fn oc1544_fake_play_6c8(c: &mut Cpu) {
        if c.bus.read32(G_PLAY_6C8) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1544_fake_play_6c8),
                ee::s13::f_003ae6c8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let zero = c.bus.read32(ZERO_PLAY_6C8) != 0;
        fakes::fake(c, 0x003a_e6c8, ra);
        if zero {
            c.g[V0][0] = 0;
        }
    }

    /// `DNASAuth_Update(this)`: the state word at `this` advances by one.
    pub(crate) fn oc1544_fake_dnas_update(c: &mut Cpu) {
        if c.bus.read32(G_DNAS_UPDATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1544_fake_dnas_update),
                ee::s06::f_002563f8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let state = c.g[A0][0] as u32;
        fakes::fake(c, 0x0025_63f8, ra);
        let next = c.bus.read32(state).wrapping_add(1);
        c.bus.write32(state, next);
    }

    pub(crate) fn install_custom_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AE780),
            oc1544_fake_play_780,
            fakes::prev_cell(oc1544_fake_play_780),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AE6C8),
            oc1544_fake_play_6c8,
            fakes::prev_cell(oc1544_fake_play_6c8),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_002563F8),
            oc1544_fake_dnas_update,
            fakes::prev_cell(oc1544_fake_dnas_update),
        );
    }

    pub(crate) fn install_all() {
        install_fakes();
        install_custom_fakes();
    }

    pub(crate) fn open_gates(c: &mut Cpu, gates: &[u32]) {
        for g in gates {
            c.bus.write32(*g, MAGIC);
        }
    }

    driven!(dnas_run_generated, ee::s06::f_002560b0__generated);

    /// Gate word of this module's callee fakes (own address and magic in the
    /// machine's RAM, so other tests' machines run the real bodies). Mailbox
    /// `i` is a flag word at `+0x10 + 8i` and a value word at `+0x14 + 8i`:
    /// a set flag makes the fake return the value (sign-extended).
    pub(crate) const OC1545_CTRL: u32 = DATA + 0x2d_0000;

    pub(crate) const OC1545_MAGIC: u32 = 0x1545_f00d;

    pub(crate) const OC1545_OBJ: u32 = DATA + 0x1000;

    /// Mailbox indices of the callee fakes.
    pub(crate) const MB_NEW: u32 = 0;

    pub(crate) const MB_IS_DONE: u32 = 5;

    /// `AsyncFile_GetResult`: its value is written to the pointer in `a2`.
    pub(crate) const MB_RESULT: u32 = 6;

    pub(crate) const MB_CALL_UPDATE: u32 = 12;

    pub(crate) const MB_CALL_EXIT: u32 = 13;

    pub(crate) const MB_LOAD_DNAS: u32 = 14;

    /// The logged call; a set mailbox flag makes it return the mailbox value.
    pub(crate) fn oc1545_fake(c: &mut Cpu, target: u32, idx: u32) {
        fakes::fake_call(c, target);
        if c.bus.read32(OC1545_CTRL + 0x10 + 8 * idx) != 0 {
            c.g[V0][0] = sx(c.bus.read32(OC1545_CTRL + 0x14 + 8 * idx));
        }
    }

    pub(crate) fn oc1545_fake_317e30(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_317e30),
                ee::s10::f_00317e30__generated,
            );
        }
        oc1545_fake(c, 0x0031_7e30, MB_NEW);
    }

    pub(crate) fn oc1545_fake_317e50(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_317e50),
                ee::s10::f_00317e50__generated,
            );
        }
        oc1545_fake(c, 0x0031_7e50, 1);
    }

    pub(crate) fn oc1545_fake_317e98(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_317e98),
                ee::s10::f_00317e98__generated,
            );
        }
        oc1545_fake(c, 0x0031_7e98, 2);
    }

    pub(crate) fn oc1545_fake_318260(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_318260),
                ee::s10::f_00318260__generated,
            );
        }
        oc1545_fake(c, 0x0031_8260, 3);
    }

    pub(crate) fn oc1545_fake_3df748(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3df748),
                ee::s14::f_003df748__generated,
            );
        }
        oc1545_fake(c, 0x003d_f748, 4);
    }

    pub(crate) fn oc1545_fake_3df980(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3df980),
                ee::s14::f_003df980__generated,
            );
        }
        oc1545_fake(c, 0x003d_f980, MB_IS_DONE);
    }

    pub(crate) fn oc1545_fake_3df9d8(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3df9d8),
                ee::s14::f_003df9d8__generated,
            );
        }
        let out = c.g[A2][0] as u32;
        let value = c.bus.read32(OC1545_CTRL + 0x14 + 8 * MB_RESULT);
        oc1545_fake(c, 0x003d_f9d8, MB_RESULT);
        c.bus.write32(out, value);
    }

    pub(crate) fn oc1545_fake_3e6448(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3e6448),
                ee::s14::f_003e6448__generated,
            );
        }
        oc1545_fake(c, 0x003e_6448, 7);
    }

    pub(crate) fn oc1545_fake_3f3f78(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3f3f78),
                ee::s14::f_003f3f78__generated,
            );
        }
        oc1545_fake(c, 0x003f_3f78, 8);
    }

    pub(crate) fn oc1545_fake_3dbe20(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3dbe20),
                ee::s14::f_003dbe20__generated,
            );
        }
        oc1545_fake(c, 0x003d_be20, 9);
    }

    pub(crate) fn oc1545_fake_4166f4(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_4166f4),
                ee::s15::f_004166f4__generated,
            );
        }
        oc1545_fake(c, 0x0041_66f4, 10);
    }

    pub(crate) fn oc1545_fake_3fd0d8(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3fd0d8),
                ee::s15::f_003fd0d8__generated,
            );
        }
        oc1545_fake(c, 0x003f_d0d8, 11);
    }

    pub(crate) fn oc1545_fake_3fd100(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3fd100),
                ee::s15::f_003fd100__generated,
            );
        }
        oc1545_fake(c, 0x003f_d100, MB_CALL_UPDATE);
    }

    pub(crate) fn oc1545_fake_3fd128(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3fd128),
                ee::s15::f_003fd128__generated,
            );
        }
        oc1545_fake(c, 0x003f_d128, MB_CALL_EXIT);
    }

    pub(crate) fn oc1545_fake_3fcfd8(c: &mut Cpu) {
        if c.bus.read32(OC1545_CTRL) != OC1545_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1545_fake_3fcfd8),
                ee::s15::f_003fcfd8__generated,
            );
        }
        oc1545_fake(c, 0x003f_cfd8, MB_LOAD_DNAS);
    }

    /// Puts every fake in its override slot (once per process).
    pub(crate) fn oc1545_hook() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc1545_fake_317e30,
            fakes::prev_cell(oc1545_fake_317e30),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc1545_fake_317e50,
            fakes::prev_cell(oc1545_fake_317e50),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc1545_fake_317e98,
            fakes::prev_cell(oc1545_fake_317e98),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318260),
            oc1545_fake_318260,
            fakes::prev_cell(oc1545_fake_318260),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF748),
            oc1545_fake_3df748,
            fakes::prev_cell(oc1545_fake_3df748),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF980),
            oc1545_fake_3df980,
            fakes::prev_cell(oc1545_fake_3df980),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF9D8),
            oc1545_fake_3df9d8,
            fakes::prev_cell(oc1545_fake_3df9d8),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6448),
            oc1545_fake_3e6448,
            fakes::prev_cell(oc1545_fake_3e6448),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003F3F78),
            oc1545_fake_3f3f78,
            fakes::prev_cell(oc1545_fake_3f3f78),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DBE20),
            oc1545_fake_3dbe20,
            fakes::prev_cell(oc1545_fake_3dbe20),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004166F4),
            oc1545_fake_4166f4,
            fakes::prev_cell(oc1545_fake_4166f4),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_003FD0D8),
            oc1545_fake_3fd0d8,
            fakes::prev_cell(oc1545_fake_3fd0d8),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_003FD100),
            oc1545_fake_3fd100,
            fakes::prev_cell(oc1545_fake_3fd100),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_003FD128),
            oc1545_fake_3fd128,
            fakes::prev_cell(oc1545_fake_3fd128),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_003FCFD8),
            oc1545_fake_3fcfd8,
            fakes::prev_cell(oc1545_fake_3fcfd8),
        );
    }

    /// Hooked fakes, scrambled registers, the gate on.
    pub(crate) fn oc1545_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        oc1545_hook();
        let _ = machine(c, seed, salt, calls);
        c.bus.write32(OC1545_CTRL, OC1545_MAGIC);
    }
}

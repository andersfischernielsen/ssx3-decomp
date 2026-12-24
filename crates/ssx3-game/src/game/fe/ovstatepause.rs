//! `src/fe/ovstatepause.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Frame;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Memory card manager.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Overlay screens.

// ---------------------------------------------------------------------------
// FE overlay: rival pre-screen.

/// The static options block the screen copies (`cBEOptionInterface` options,
/// 0x288 bytes) every time it reads a field: `0x535610`, 8-byte aligned, so
/// the generated body always takes its doubleword copy loop (its `ldl`/`ldr`
/// loop for a misaligned source is dead code and is not ported).
#[allow(dead_code)]
pub(crate) const OVBO_OPTIONS_STATIC: u32 = 0x0053_5610;

// Stack slots of `OVScreenRewardList_GetEntryText` (frame 0x370; the first
// 0x28 bytes are the per-reward-type counters).

/// `OVScreenSaveRecords_v39` (0x1ff310): sets `this->+0x224` to `s0 = !a2`
/// after a lookup and two dispatches through found objects.
pub fn ov_screen_save_records_v39(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 40;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S1, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x30);
        c.g[A0][0] = 0x004a_0000;
        frame.save(c, S2, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A2][0];
        c.g[A0][0] = sx(abi::r32(c, A0).wrapping_add(0x2090));
        c.g[S0][0] = c.g[S0][0] ^ 0x1;
        call_ptr(c, 0x0031_7670, 0x001f_f33c)?;
        c.g[A0][0] = Addr(c.g[S1][0] as u32).off(0x40).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x001f_f348)?;
        c.g[A0][0] = 0x004a_0000;
        c.g[S2][0] = c.g[V0][0];
        c.g[A0][0] = sx(abi::r32(c, A0).wrapping_add(0x2568));
        call_ptr(c, 0x0031_7670, 0x001f_f358)?;
        c.g[A0][0] = Addr(c.g[S1][0] as u32).off(0x40).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x001f_f364)?;
        c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x8).lw(c);
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x48).lh(c);
        c.g[A2][0] = Addr(c.g[V1][0] as u32).off(0x4c).lw(c);
        let t = c.g[A2][0] as u32;
        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x001f_f37c)?;
        let flag = c.g[S0][0];
        Addr(c.g[S1][0] as u32).off(0x224).sw(c, flag);
        c.g[A1][0] = c.g[S0][0];
        c.g[V0][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
        c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x48).lh(c);
        c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x4c).lw(c);
        let t = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x001f_f398)?;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------ overlay screens

    use crate::difftest::fakes;

    use crate::difftest::fill;

    use std::sync::atomic::AtomicUsize;

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    macro_rules! oc778_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC778_CTRL) != OC778_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc778_fake_call(c, $addr);
                }
            )*
        };
    }

    oc778_fakes!();

    use std::ptr::addr_of_mut;

    // Fixture objects live in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    /// Gate word of this module's fakes, and its magic value.
    pub(crate) const OC975_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC975_MAGIC: u32 = 0x4f43_3937;

    /// The state object (`self`) and the engine it points to.
    pub(crate) const OC975_SELF: u32 = DATA + 0x21_0000;

    /// World (gp-0x848) and the camera/label object graph below it.
    pub(crate) const OC975_WORLD: u32 = DATA + 0x22_0000;

    pub(crate) const OC975_OBJ: u32 = DATA + 0x23_0000;

    /// Per-callee mailbox: bit n of the word makes the n-th call of that
    /// callee return 0 (lookups that find nothing, items not found, ...).
    pub(crate) fn oc975_mail(addr: u32) -> u32 {
        OC975_CTRL + 0x100 + (addr & 0xffc)
    }

    /// Per-callee call counter.
    pub(crate) fn oc975_count(addr: u32) -> u32 {
        OC975_CTRL + 0x1100 + (addr & 0xffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns 0
    /// if its mailbox asks for it on this call.
    pub(crate) fn oc975_fake_call(c: &mut Cpu, addr: u32) {
        let mail = c.bus.read32(oc975_mail(addr));
        let n = c.bus.read32(oc975_count(addr));
        c.bus.write32(oc975_count(addr), n + 1);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc == ra && (mail >> (n & 31)) & 1 == 1 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc975_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC975_CTRL) != OC975_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc975_fake_call(c, $addr);
                }
            )*
            fn oc975_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc975_fakes!(
        (
            oc975_fake_317670,
            OC975_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc975_fake_397cc0,
            OC975_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x00397cc0
        ),
        (
            oc975_fake_39c870,
            OC975_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039c870
        ),
        (
            oc975_fake_20a380,
            OC975_PREV_20A380,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020a380
        ),
        (
            oc975_fake_14dc80,
            OC975_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014dc80
        ),
        (
            oc975_fake_14dd58,
            OC975_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014dd58
        ),
        (
            oc975_fake_39d860,
            OC975_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039d860
        ),
        (
            oc975_fake_39a568,
            OC975_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039a568
        ),
        (
            oc975_fake_39a768,
            OC975_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039a768
        ),
        (
            oc975_fake_39a7a8,
            OC975_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039a7a8
        ),
        (
            oc975_fake_2c26d0,
            OC975_PREV_2C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c26d0
        ),
        (
            oc975_fake_3a0e90,
            OC975_PREV_3A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a0e90
        ),
        (
            oc975_fake_28b180,
            OC975_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028b180
        ),
        (
            oc975_fake_287410,
            OC975_PREV_287410,
            ee::s07::OVERRIDE_00287410,
            ee::s07::f_00287410__generated,
            0x00287410
        ),
        (
            oc975_fake_287488,
            OC975_PREV_287488,
            ee::s07::OVERRIDE_00287488,
            ee::s07::f_00287488__generated,
            0x00287488
        ),
        (
            oc975_fake_287520,
            OC975_PREV_287520,
            ee::s07::OVERRIDE_00287520,
            ee::s07::f_00287520__generated,
            0x00287520
        ),
        (
            oc975_fake_287558,
            OC975_PREV_287558,
            ee::s07::OVERRIDE_00287558,
            ee::s07::f_00287558__generated,
            0x00287558
        ),
        (
            oc975_fake_2875d0,
            OC975_PREV_2875D0,
            ee::s07::OVERRIDE_002875D0,
            ee::s07::f_002875d0__generated,
            0x002875d0
        ),
        (
            oc975_fake_266f90,
            OC975_PREV_266F90,
            ee::s07::OVERRIDE_00266F90,
            ee::s07::f_00266f90__generated,
            0x00266f90
        ),
        (
            oc975_fake_266e88,
            OC975_PREV_266E88,
            ee::s07::OVERRIDE_00266E88,
            ee::s07::f_00266e88__generated,
            0x00266e88
        ),
        (
            oc975_fake_266e30,
            OC975_PREV_266E30,
            ee::s07::OVERRIDE_00266E30,
            ee::s07::f_00266e30__generated,
            0x00266e30
        ),
    );

    pub(crate) fn oc975_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// One seed's machine: fakes gated on, the options block, the world with
    /// its camera graph, the label object, the network flag and mailboxes.
    pub(crate) fn oc975_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        oc975_install_fakes();
        let mut r = machine(c, seed, 0x1f_9188, calls);
        oc975_w(c, OC975_CTRL, OC975_MAGIC);
        // Lookups that find nothing (all found / none found / random).
        let missing = match seed % 5 {
            0 => 0,
            1 => u32::MAX,
            _ => r.next_u32() & r.next_u32(),
        };
        oc975_w(c, oc975_mail(0x0039_d860), missing);
        // List box value lookups that find nothing.
        let not_found = match seed % 3 {
            0 => 0,
            1 => u32::MAX,
            _ => r.next_u32(),
        };
        oc975_w(c, oc975_mail(0x0039_a768), not_found);
        // The screen could not be created.
        oc975_w(c, oc975_mail(0x0039_7cc0), (seed % 7 == 0) as u32);
        // self, engine.
        oc975_w(c, OC975_SELF + 0x10, OC975_OBJ + 0x8000);
        // The world and the camera graph: world+0x84 -> views -> +0x84 ->
        // man; man+4/+8 = cameras (+0xa8 -> controller, +0x18 = algorithm),
        // man+0x10 = number of views.
        let (man, cam0, cam1, cc0, cc1) = (
            OC975_OBJ + 0x100,
            OC975_OBJ + 0x200,
            OC975_OBJ + 0x300,
            OC975_OBJ + 0x400,
            OC975_OBJ + 0x500,
        );
        oc975_w(c, GAME_GP.wrapping_sub(0x848), OC975_WORLD);
        oc975_w(c, OC975_WORLD + 0x78, OC975_OBJ);
        oc975_w(c, OC975_WORLD + 0x84, OC975_OBJ + 0x1000);
        oc975_w(c, OC975_OBJ + 0x1000 + 0x84, man);
        oc975_w(c, man + 4, cam0);
        oc975_w(c, man + 8, cam1);
        oc975_w(c, man + 0x10, seed % 4);
        oc975_w(c, cam0 + 0xa8, cc0);
        oc975_w(c, cam1 + 0xa8, cc1);
        oc975_w(c, cc0 + 0x18, 0x3c + r.next_u32() % 4);
        oc975_w(c, cc1 + 0x18, 0x3c + r.next_u32() % 4);
        // The camera label object: world+0x8c -> label; label+4 -> vtable
        // (delta at +0x20, function at +0x24: a real leaf returning 0, or a
        // fake that returns a pointer).
        let (label, vt) = (OC975_OBJ + 0x600, OC975_OBJ + 0x700);
        oc975_w(c, OC975_WORLD + 0x8c, label);
        oc975_w(c, label + 4, vt);
        c.bus.write16(vt + 0x20, (r.next_u32() % 8 * 16) as u16);
        oc975_w(
            c,
            vt + 0x24,
            [0x0014_06c0, fakes::FAKE][((seed / 4) % 2) as usize],
        );
        oc975_w(c, GAME_GP.wrapping_add(0x304), OC975_OBJ + 0x900);
        // The options block, the network flag and the static colour.
        fill(c, &mut r, OVBO_OPTIONS_STATIC, 0x288 / 4);
        oc975_w(c, 0x0053_4b30, (seed / 2) % 2);
        fill(c, &mut r, 0x004c_66c8, 4);
        c.g[A0][0] = sx(OC975_SELF);
        r
    }

    /// The seeds make many different paths (distinct cycle totals).
    #[test]
    fn ov_screen_be_options_init_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc975_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s04::f_001f9188__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 40, "only {} distinct paths", seen.len());
    }

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    macro_rules! oc978_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC978_CTRL) != OC978_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc978_fake_call(c, $addr);
                }
            )*
        };
    }

    oc978_fakes!();

    // Forced results (index into the answer tables).
    // BELibrary_GetInterface
    // CountNewRewards
    // GetNewRewardCount
    // NewRewardsTestBit
    // Bolts_GetDB
    // Bolts_FindBoltIndex

    macro_rules! oc979_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $which:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC979_CTRL) != OC979_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc979_fake_call(c, $addr, $which);
                }
            )*
        };
    }

    oc979_fakes!();

    // -- 0x001fd320 OVScreenRivalPre_TransitionIn ----------------------------

    // The callees are replaced by gated fakes (live only on a machine whose
    // RAM holds `OC986_MAGIC` at `OC986_CTRL`). A fake logs its arguments
    // (RAM compare), returns the next scripted value for its target and may
    // unwind at a chosen call index.

    /// Gate of this module's fakes: a word in the test machine's RAM. Only the
    /// machines of these tests carry it, so other tests run the real bodies.
    pub(crate) const OC991_GATE: u32 = DATA + 0x21_0000;

    pub(crate) const OC991_MAGIC: u32 = 0x0991_c0de;

    /// Mailbox: the result of the gated fake with slot `k` is the word at `OC991_MB + 4k`.
    pub(crate) const OC991_MB: u32 = DATA + 0x21_0100;

    /// Result of every indirect call the `miss` hook answers (table targets outside the image).
    pub(crate) const OC991_MISS: u32 = DATA + 0x21_0200;

    /// The `this` object of the overlay functions.
    pub(crate) const OC991_THIS: u32 = DATA + 0x4000;

    macro_rules! oc991_fake {
        ($name:ident, $target:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC991_GATE) != OC991_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                fakes::fake_call(c, $target);
            }
        };
        ($name:ident, $target:expr, $gen:path, $slot:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC991_GATE) != OC991_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                fakes::fake_call(c, $target);
                c.g[V0][0] = c.bus.read32(OC991_MB + 4 * $slot) as u64;
            }
        };
    }

    oc991_fake!(
        oc991_fake_str_hash,
        0x0031_7670,
        ee::s10::f_00317670__generated
    );

    oc991_fake!(
        oc991_fake_find_object,
        0x0039_d860,
        ee::s13::f_0039d860__generated,
        0
    );

    oc991_fake!(
        oc991_fake_397cc0,
        0x0039_7cc0,
        ee::s13::f_00397cc0__generated,
        1
    );

    oc991_fake!(
        oc991_fake_c870,
        0x0039_c870,
        ee::s13::f_0039c870__generated,
        2
    );

    oc991_fake!(
        oc991_fake_b760,
        0x0039_b760,
        ee::s13::f_0039b760__generated,
        3
    );

    oc991_fake!(
        oc991_fake_e8b8,
        0x0039_e8b8,
        ee::s13::f_0039e8b8__generated,
        4
    );

    oc991_fake!(
        oc991_fake_f400,
        0x0039_f400,
        ee::s13::f_0039f400__generated,
        5
    );

    oc991_fake!(
        oc991_fake_overlay_init,
        0x0020_a380,
        ee::s05::f_0020a380__generated,
        6
    );

    oc991_fake!(
        oc991_fake_event_widget,
        0x0020_09d0,
        ee::s05::f_002009d0__generated
    );

    oc991_fake!(
        oc991_fake_event_transition,
        0x0020_0a70,
        ee::s05::f_00200a70__generated
    );

    oc991_fake!(
        oc991_fake_memcard,
        0x001d_58b8,
        ee::s04::f_001d58b8__generated
    );

    /// The entry text of the reward list: a fake that also stores its
    /// mailbox word at `this + 0x9c` (the list's flag, which Init tests next).
    pub(crate) fn oc991_fake_entry_text(c: &mut Cpu) {
        if c.bus.read32(OC991_GATE) != OC991_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc991_fake_entry_text),
                ee::s05::f_001ff7b8__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        fakes::fake_call(c, 0x001f_f7b8);
        let flag = c.bus.read32(OC991_MB + 4 * 7);
        c.bus.write32(this + 0x9c, flag);
    }

    /// The `miss` hook: an indirect call to a table target answers with the
    /// `OC991_MISS` word.
    pub(crate) fn oc991_miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        c.g[V0][0] = c.bus.read32(OC991_MISS) as u64;
    }

    /// Puts every fake in its override slot (once per process).
    pub(crate) fn oc991_install() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc991_fake_str_hash,
            fakes::prev_cell(oc991_fake_str_hash),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc991_fake_find_object,
            fakes::prev_cell(oc991_fake_find_object),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00397CC0),
            oc991_fake_397cc0,
            fakes::prev_cell(oc991_fake_397cc0),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc991_fake_c870,
            fakes::prev_cell(oc991_fake_c870),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039B760),
            oc991_fake_b760,
            fakes::prev_cell(oc991_fake_b760),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E8B8),
            oc991_fake_e8b8,
            fakes::prev_cell(oc991_fake_e8b8),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039F400),
            oc991_fake_f400,
            fakes::prev_cell(oc991_fake_f400),
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0020A380),
            oc991_fake_overlay_init,
            fakes::prev_cell(oc991_fake_overlay_init),
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_001FF7B8),
            oc991_fake_entry_text,
            fakes::prev_cell(oc991_fake_entry_text),
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_002009D0),
            oc991_fake_event_widget,
            fakes::prev_cell(oc991_fake_event_widget),
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00200A70),
            oc991_fake_event_transition,
            fakes::prev_cell(oc991_fake_event_transition),
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001D58B8),
            oc991_fake_memcard,
            fakes::prev_cell(oc991_fake_memcard),
        );
    }

    /// Scrambled registers and the gated fakes; the machine's miss hook
    /// answers table calls.
    pub(crate) fn oc991_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc991_install();
        let r = machine(c, seed, salt, calls);
        c.hooks.miss = oc991_miss;
        c.bus.write32(OC991_GATE, OC991_MAGIC);
        r
    }

    pub(crate) fn oc991_set(c: &mut Cpu, slot: u32, value: u32) {
        c.bus.write32(OC991_MB + 4 * slot, value);
    }

    /// A class table at `vt` with a random delta and a table target at each
    /// `slots` offset (the delta is the halfword before the target word).
    pub(crate) fn oc991_vtable(c: &mut Cpu, r: &mut Rng, vt: u32, slots: &[u32]) {
        for &off in slots {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, fakes::FAKE + off);
        }
    }

    /// The found object (mailbox slot 0) with its class at `obj + 8`.
    pub(crate) fn oc991_objects(c: &mut Cpu, r: &mut Rng) -> u32 {
        let vt = DATA + 0x2100;
        let obj = DATA + 0x2000;
        oc991_vtable(c, r, vt, &[0x48]);
        c.bus.write32(obj + 8, vt);
        oc991_set(c, 0, obj);
        obj
    }

    #[test]
    fn ov_screen_save_records_v39_matches() {
        check(
            ee::s05::f_001ff310__generated,
            ov_screen_save_records_v39,
            200,
            &|c, seed| {
                let mut r = oc991_machine(c, seed, 0x1ff3, 6);
                oc991_objects(c, &mut r);
                c.g[A0][0] = sx(OC991_THIS);
                c.g[A2][0] = (seed % 2) as u64;
            },
        );
    }

    macro_rules! oc1020_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1020_CTRL) != OC1020_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1020_fake_call(c, $addr);
                }
            )*
        };
    }

    oc1020_fakes!();

    // Gated fakes for every real callee of this module's ports: with the gate
    // word set in the machine's RAM a callee logs its call like the machine
    // fakes do (`fakes::fake`: registers, cycles, unwinds) and returns, with
    // the result the fixture forced for that call index (sign-extended,
    // zero and negative results included); with the gate off the slot runs
    // the body it held before.
}

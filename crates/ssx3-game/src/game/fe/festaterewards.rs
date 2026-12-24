//! `src/fe/festaterewards.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {
    use super::Callee;
    use super::ee;

    pub const SEQ_LISTENER_ON_START: Callee = Callee {
        addr: 0x0028_29d0,
        f: ee::s07::f_002829d0,
    };

    pub const GET_SEQ_PROCESS_ID: Callee = Callee {
        addr: 0x0028_2be0,
        f: ee::s07::f_00282be0,
    };

    pub const SCRIPT_LIST_ON_SEQ_START: Callee = Callee {
        addr: 0x0027_72c0,
        f: ee::s07::f_002772c0,
    };
}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {

    pub const BXSTRING_CTOR: u32 = 0x0031_82d8;

    pub const BXSTRING_DTOR: u32 = 0x0031_8260;

    pub const SECTION_TABLE_CTOR: u32 = 0x002b_b1d0;
}

// ---------------------------------------------------------------------------
// Reward gallery (fe/festaterewardgallery.cpp).

// ---------------------------------------------------------------------------
// Video player, AI riders and renderer misc.

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// Reward preview.

// ---------------------------------------------------------------------------
// FE state: reward gallery.

// ---------------------------------------------------------------------------
// FE state: child events.

// ---------------------------------------------------------------------------
// Reward gallery.

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_CheckRewardsReady (0x00001d0238).

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_ViewItem (0x1d03f8).

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_UpdateItemInfo (0x1d0d30).

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_UpdateSelection (0x1d0f30).

// ---------------------------------------------------------------------------
// The five page constructors (0x1d12c8, 0x1d1460, 0x1d15f8, 0x1d1790, 0x1d1928).

// Offsets of the preview-reward state (`self`): the bolt bank and handle of its
// texture, the texture id, the load state (0 equal, 1 b < a, 2 a < b, which
// also indexes the two per-state arrays at +0x48 and +0x54).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    pub(crate) use crate::game::movie::movieplayer::tests::W;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x1d11a8 .. 0x1d1808 reward gallery InitButtons.

    // ------------------------------------------------------------------
    // Reward gallery.

    // -------------------------------------------------------- video and misc

    // ---------------------------------------------------------------- gallery

    // ------------------------------------------------------- reward preview

    /// The zeroed BELibrary dummy and the world singleton.
    pub(crate) const BE_7: u32 = DATA + 0x1_0000;

    /// `{ target, v0, f0 }` overrides applied after a fake call; `f0` ==
    /// `KEEP_F0` leaves the fake's value alone.
    pub(crate) const HOOKS: u32 = DATA + 0x7_0000;

    pub(crate) const KEEP_F0: u32 = 0xdead_beef;

    /// The `miss` hook: the shared fake, then the queued per-target results.
    pub(crate) fn hook(c: &mut Cpu, target: u32) {
        let ret = c.g[RA][0] as u32;
        fakes::fake(c, target, ret);
        if c.pc != ret {
            return;
        }
        let mut p = HOOKS;
        loop {
            let t = c.bus.read32(p);
            if t == 0 {
                return;
            }
            if t == target {
                c.g[V0][0] = c.bus.read32(p + 4) as u64;
                let f0 = c.bus.read32(p + 8);
                if f0 != KEEP_F0 {
                    c.f[0] = f0;
                }
                return;
            }
            p += 0xc;
        }
    }

    /// Queue the results an indirect call to `target` returns.
    pub(crate) fn force(c: &mut Cpu, slot: u32, target: u32, v0: u32, f0: u32) {
        let p = HOOKS + 0xc * slot;
        w(c, p, target);
        w(c, p + 4, v0);
        w(c, p + 8, f0);
        w(c, p + 0xc, 0);
    }

    /// Scrambled registers, a game-like `gp_4`, the BE_7 singleton, a world with
    /// no riders and the result-queueing miss hook.
    pub(crate) fn base_9(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.hooks.miss = hook;
        w(c, GAME_GP.wrapping_sub(0x1f04), BE_7);
        w(c, GAME_GP.wrapping_sub(0x1efc), 0);
        w(c, GAME_GP.wrapping_sub(0x848), W);
        let game = W + 0x1000;
        w(c, W + 0x84, game);
        let race = W + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x78, 0);
        r
    }

    // -------------------------------------------------------- front-end FE

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of this module's callee fakes (the machine's RAM, never
    /// `DATA+0x100000`).
    pub(crate) const OC928_CTRL: u32 = DATA + 0x0020_0000;

    pub(crate) const OC928_MAGIC: u32 = 0x0928_c0de;

    // Fixture layout (the state `self` is DATA, 0xa00 bytes).
    pub(crate) const OC928_EV: u32 = DATA + 0x1000;

    pub(crate) const OC928_EV_VT: u32 = DATA + 0x1100;

    pub(crate) const OC928_HOLDER: u32 = DATA + 0x1200;

    pub(crate) const OC928_DEF_OBJ: u32 = DATA + 0x1300;

    pub(crate) const OC928_DEF_VT: u32 = DATA + 0x1400;

    pub(crate) const OC928_KID_VT: u32 = DATA + 0x1500;

    pub(crate) const OC928_CELL: u32 = DATA + 0x1600;

    pub(crate) const OC928_SCREEN: u32 = DATA + 0x1700;

    pub(crate) const OC928_SELF_VT: u32 = DATA + 0x2000;

    pub(crate) const OC928_KIDS: u32 = DATA + 0x3000;

    pub(crate) fn oc928_open(c: &mut Cpu) -> bool {
        c.bus.read32(OC928_CTRL) == OC928_MAGIC
    }

    /// `StrHash`, `UIScreen_LookupValue`, `UIScreen_StartThread` and
    /// `UIStateMgr_SwitchState` are faked while the gate word is set (they run
    /// real UI code on fixture data otherwise).
    pub(crate) fn oc928_fake_317670(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_317670),
                ee::s10::f_00317670__generated,
            );
        }
        fakes::fake_call(c, 0x0031_7670);
    }

    pub(crate) fn oc928_fake_39c778(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_39c778),
                ee::s13::f_0039c778__generated,
            );
        }
        fakes::fake_call(c, 0x0039_c778);
    }

    pub(crate) fn oc928_fake_39c870(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_39c870),
                ee::s13::f_0039c870__generated,
            );
        }
        fakes::fake_call(c, 0x0039_c870);
    }

    pub(crate) fn oc928_fake_39f400(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_39f400),
                ee::s13::f_0039f400__generated,
            );
        }
        fakes::fake_call(c, 0x0039_f400);
    }

    pub(crate) fn oc928_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc928_fake_317670,
            fakes::prev_cell(oc928_fake_317670),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039C778),
            oc928_fake_39c778,
            fakes::prev_cell(oc928_fake_39c778),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc928_fake_39c870,
            fakes::prev_cell(oc928_fake_39c870),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039F400),
            oc928_fake_39f400,
            fakes::prev_cell(oc928_fake_39f400),
        );
    }

    pub(crate) fn oc928_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A reward gallery with its event: `seed % 9` picks the pad event that is
    /// "pressed" (back, confirm, left, right, up, down, page up, page down,
    /// none); the grid, cursor and reward kind are random. `kids` fills the
    /// 4 x 8 cell table (the back path calls each cell), `calls` bounds the
    /// call index at which a fake unwinds.
    pub(crate) fn oc928_fix(c: &mut Cpu, seed: u32, calls: u32, kids: bool) {
        oc928_install();
        let mut r: Rng = base_9(c, seed, 0x1cf270, calls);
        oc928_w(c, OC928_CTRL, OC928_MAGIC);
        let me = DATA;
        c.g[A0][0] = me as u64;
        c.g[A1][0] = OC928_EV as u64;

        // The state, its vtable and the default object.
        oc928_w(c, me + 8, OC928_SELF_VT);
        oc928_w(c, me + 0x10, OC928_HOLDER);
        oc928_w(
            c,
            OC928_HOLDER + 0x14,
            if seed % 4 == 0 { 0 } else { OC928_DEF_OBJ },
        );
        oc928_w(c, OC928_DEF_OBJ, OC928_DEF_VT);
        oc928_w(c, GAME_GP + 0x2968, OC928_DEF_VT);
        c.bus.write16(OC928_DEF_VT + 0x10, 0);
        oc928_w(c, OC928_DEF_VT + 0x14, FAKE + 0x100);
        oc928_w(c, me + 0x40, OC928_SCREEN);

        let cols = 1 + r.next_u32() % 4;
        let rows = 1 + r.next_u32() % 3;
        oc928_w(c, me + 0x5c, cols);
        oc928_w(c, me + 0x58, rows);
        oc928_w(c, me + 0x60, 1 + r.next_u32() % 8);
        oc928_w(c, me + 0x64, r.next_u32() % 4);
        oc928_w(c, me + 0x68, r.next_u32() % 31);
        oc928_w(c, me + 0x54, r.next_u32() % 10);
        let k4c = r.next_u32();
        oc928_w(c, me + 0x4c, if k4c % 2 == 0 { 8 } else { k4c % 8 });
        let kind = if seed % 3 == 0 {
            (-5i32) as u32
        } else {
            r.next_u32() % 7
        };
        oc928_w(c, me + 0x8f0, kind);
        oc928_w(c, me + 0x8fc, if seed % 5 == 0 { 0 } else { OC928_CELL });
        oc928_w(c, OC928_CELL + 0x18, r.next_u32() % (cols * rows + 3));

        // The 4 x 8 cell table at +0x924 (row stride 0x20), each cell with a
        // vtable slot +0x4c.
        oc928_w(c, OC928_KID_VT + 0x48, 0);
        oc928_w(c, OC928_KID_VT + 0x4c, FAKE + 0x110);
        if kids {
            for row in 0..4u32 {
                for col in 0..8u32 {
                    let k = OC928_KIDS + 0x40 * (row * 8 + col);
                    let here = r.next_u32() % 3 != 0;
                    oc928_w(
                        c,
                        me + 0x924 + 0x20 * row + 4 * col,
                        if here { k } else { 0 },
                    );
                    oc928_w(c, k + 8, OC928_KID_VT);
                }
            }
        }

        // The event's vtable: pad queries (delta, function) at off, off+4.
        oc928_w(c, OC928_EV + 8, OC928_EV_VT);
        const EV_SLOTS: [u32; 8] = [0x30, 0x28, 0x98, 0xa0, 0x88, 0x90, 0xd8, 0xc8];
        let active = seed % 9;
        for (i, &off) in EV_SLOTS.iter().enumerate() {
            let target = FAKE + 0x10 * i as u32;
            oc928_w(c, OC928_EV_VT + off, 0);
            oc928_w(c, OC928_EV_VT + off + 4, target);
            let i = i as u32;
            let v = if i < active {
                0
            } else if i == active {
                1
            } else {
                r.next_u32() & 1
            };
            force(c, i, target, v, KEEP_F0);
        }

        // The state's vtable: the item queries and notifications.
        const SELF_SLOTS: [u32; 8] = [0x130, 0x110, 0x120, 0x118, 0xf8, 0x100, 0x140, 0x108];
        for (i, &off) in SELF_SLOTS.iter().enumerate() {
            let target = FAKE + 0x80 + 0x10 * i as u32;
            oc928_w(c, OC928_SELF_VT + off, 0);
            oc928_w(c, OC928_SELF_VT + off + 4, target);
        }
        let same_kind = r.next_u32() & 1 != 0;
        force(c, 8, FAKE + 0x80, r.next_u32() & 1, KEEP_F0);
        force(c, 9, FAKE + 0x90, r.next_u32() % 40, KEEP_F0);
        force(
            c,
            10,
            FAKE + 0xa0,
            if same_kind && (kind as i32) >= 0 {
                kind
            } else {
                r.next_u32() % 7
            },
            KEEP_F0,
        );
        force(c, 11, FAKE + 0xb0, r.next_u32() % 10, KEEP_F0);
    }

    /// The fixture reaches many distinct paths (total cycle costs of the
    /// generated body over the seeds: no unwinds, no cell table).
    #[test]
    fn c_fe_state_reward_gallery_handle_input_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400u32 {
            let mut c = fresh();
            oc928_fix(&mut c, seed, 0, false);
            let before = c.cycles;
            run_generated(&mut c, ee::s04::f_001cf270__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 16, "only {} paths: {seen:?}", seen.len());
    }

    pub(crate) const OC931_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC931_GATE: u32 = OC931_CTRL + 4;

    pub(crate) const OC931_FOUND: u32 = OC931_CTRL + 8;

    pub(crate) const OC931_SEEN: u32 = OC931_CTRL + 12;

    pub(crate) const OC931_MAGIC: u32 = 0x4f43_3933;

    pub(crate) const OC931_SELF: u32 = DATA + 0x1_0000;

    pub(crate) const OC931_SCREEN: u32 = DATA + 0x2_0000;

    pub(crate) const OC931_OBJ: u32 = DATA + 0x3_0000;

    pub(crate) const OC931_VT: u32 = DATA + 0x4_0000;

    pub(crate) const OC931_TEXT: u32 = DATA + 0x5_0000;

    pub(crate) const OC931_WIDGET: u32 = DATA + 0x6_0000;

    pub(crate) const OC931_WVT: u32 = DATA + 0x7_0000;

    /// The fake callee: logs like the plain fake; `getObjectByHashName`
    /// answers with a widget or none, as the fixture's `OC931_FOUND` bits say.
    pub(crate) fn oc931_hook(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ra || target != 0x0039_d860 {
            return;
        }
        let k = c.bus.read32(OC931_SEEN);
        c.bus.write32(OC931_SEEN, k + 1);
        let found = c.bus.read32(OC931_FOUND) >> (k & 31) & 1;
        c.g[V0][0] = if found == 1 { OC931_WIDGET as u64 } else { 0 };
    }

    macro_rules! oc931_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC931_GATE) != OC931_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc931_hook(c, $addr);
                }
            )*
            pub(crate) fn oc931_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc931_fakes!(
        (
            oc931_fk_00317670,
            OC931_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc931_fk_002c26d0,
            OC931_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002C26D0
        ),
        (
            oc931_fk_003a0e90,
            OC931_PREV_003A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003A0E90
        ),
        (
            oc931_fk_0039d860,
            OC931_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039D860
        ),
        (
            oc931_fk_003a0c50,
            OC931_PREV_003A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003A0C50
        ),
    );

    /// Fixture: seed picks the path (no text widget; no screen text object;
    /// format string method returning none; full path with both, one or no
    /// arrow widgets found), the page numbers (including per = 0, 1 page and
    /// many) and, through `machine`, the unwinds of the calls.
    pub(crate) fn oc931_fixture(c: &mut Cpu, seed: u32, unwind: bool) {
        let mut r = machine(c, seed, 0x0931_1d0b, 10);
        if !unwind {
            c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
        }
        oc931_install_fakes();
        c.bus.write32(OC931_GATE, OC931_MAGIC);
        c.pc = 0x001d_0bc8;
        c.g[A0][0] = sx(OC931_SELF);
        let class = seed % 9;
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
        w(
            c,
            OC931_SELF + 0x904,
            if class == 0 { 0 } else { OC931_TEXT },
        );
        w(c, OC931_SELF + 0x40, OC931_SCREEN);
        w(c, OC931_SCREEN + 0xd0, OC931_SCREEN + 0x100);
        w(c, OC931_SCREEN + 0x100 + 0x10, OC931_SCREEN + 0x200);
        w(
            c,
            OC931_SCREEN + 0x200 + 0x10,
            if class == 1 { 0 } else { OC931_OBJ },
        );
        w(c, OC931_OBJ + 4, OC931_VT);
        c.bus.write16(OC931_VT + 0x20, (r.next_u32() & 0x3c) as u16);
        // Format string method: a fake (non-zero result) or a real leaf that
        // returns 0.
        w(
            c,
            OC931_VT + 0x24,
            if class == 2 { 0x0014_06c0 } else { fakes::FAKE },
        );
        let (per, total, cur) = match seed / 9 % 6 {
            0 => (4, 10, 3),
            1 => (4, 3, 1),
            2 => (1, 7, 6),
            3 => (0, 5, 2),
            4 => (3, 0, 0),
            _ => (8, 9, 100),
        };
        w(c, OC931_SELF + 0x58, per);
        w(c, OC931_SELF + 0x60, total);
        w(c, OC931_SELF + 0x64, cur);
        w(c, OC931_FOUND, if class < 6 { 0 } else { (seed / 9) % 4 });
        w(c, OC931_SEEN, 0);
        // The arrow widget: vtable with the visibility method at slot 9.
        w(c, OC931_WIDGET + 8, OC931_WVT);
        c.bus.write16(OC931_WVT + 0x48, 0);
        w(c, OC931_WVT + 0x4c, fakes::FAKE + 0x10);
    }

    /// The fixture reaches every path of the generated body (distinct fake
    /// call counts without unwinds: 0, 1, 2 and the full path with 0, 1 or 2
    /// arrows found).
    #[test]
    fn c_fe_state_reward_gallery_update_page_text_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..108 {
            let mut c = fresh();
            oc931_fixture(&mut c, seed, false);
            ee::s04::f_001d0bc8__generated(&mut c);
            seen.insert(c.bus.read32(fakes::LOG_COUNT));
        }
        assert!(seen.len() >= 6, "fake call counts {seen:?}");
    }

    macro_rules! oc942_fakes {
        ($(($fake:ident, $prev:ident, $slot:path, $gen:path, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC942_GATE) != OC942_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc942_call(c, $addr, $idx);
                }
            )*
        };
    }

    oc942_fakes!();
}

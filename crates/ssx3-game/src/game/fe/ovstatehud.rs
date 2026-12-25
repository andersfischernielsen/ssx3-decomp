//! `src/fe/ovstatehud.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// HUD fields used by the position panel.
pub(crate) mod hud {}

// ---------------------------------------------------------------------------
// Loading indicator.

// ---------------------------------------------------------------------------
// HUD.

// ---------------------------------------------------------------------------
// HUD and pause screens.

pub(crate) mod hud1p_update {}

pub(crate) mod renderer {}

pub(crate) mod load_indicator {}

// ---------------------------------------------------------------------------
// Shared register-level helpers.

pub(crate) mod hud_text {}

pub(crate) mod hud_time {}

pub(crate) mod hud_time_elem {}

pub(crate) mod hud_seg {}

// ---------------------------------------------------------------------------
// 0x1f3188 LoadIndicator_Update

pub(crate) mod fading_text {}

// ---------------------------------------------------------------------------
// HUD_DrawPipMeter (0x21f338)

// ---------------------------------------------------------------------------
// HUD_DrawTextLerp (0x1f1e28)

// ---------------------------------------------------------------------------
// HUD_DrawControlHint (0x21d9a0)

// ---------------------------------------------------------------------------
// HUD_DrawWrappedText (0x1f2aa0)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fresh;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;

    use ssx3_ee as ee;

    // ----------------------------------------------------------------- HUD

    pub(crate) const ENTRY: u32 = 0x001e_c3f8;

    /// Dummy singletons the renderer dereferences (zeroed RAM).
    pub(crate) const BE_3: u32 = DATA + 0x4_0000;
    // BELibrary instance (gp-0x1f04)
    pub(crate) const WC: u32 = DATA + 0x4_1000;
    // renderer/world-cache singleton (gp-0x854)
    pub(crate) const W_2: u32 = DATA + 0x4_2000;
    // world (gp-0x848)
    pub(crate) const RM: u32 = DATA + 0x4_2100;
    // its race manager (world+0x84)
    pub(crate) const RACE: u32 = DATA + 0x4_2200;
    // the current race (race manager+0xc)
    pub(crate) const TXT: u32 = DATA + 0x4_3000;
    // the text/glyph objects the HUD draws through

    /// The `self+0x3c4` element kinds the renderer switches on (0x1f07f0).
    pub(crate) const ELEM_KINDS: [u32; 4] = [0x8, 0x50, 0x3a, 0x9];

    /// The 1P HUD state at `DATA` plus the globals the renderer dereferences:
    /// the BELibrary singleton (`gp-0x1f04`), the renderer (`gp-0x854`) and the
    /// world (`gp-0x848`) point at zeroed dummies, so all the real callees take
    /// their short paths and every element pointer resolves into RAM.  The
    /// flags, counters and timer values drive the branches; `machine` sets the
    /// fake-call hooks (an indirect target of 0 lands in the `miss` hook), a
    /// game-like `gp`, and an unwind at one of the fake calls for some seeds.
    pub(crate) fn setup_2(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = machine(c, seed, 0x001e_c3f8, 32);
        c.bus.write32(gp_at(-0x1f04), BE_3);
        c.bus.write32(gp_at(-0x854), WC);
        c.bus.write32(gp_at(-0x848), W_2);
        // HUD "visible" global: non-zero returns through the epilogue at once.
        c.bus
            .write32(gp_at(0x1450), if seed % 8 == 0 { 1 } else { 0 });
        // world -> race manager -> current race.  Every list the callees walk
        // is empty or one entry: the rider/entry counts are 0 or 1, and the
        // element records the renderer dereferences are all zero (a NULL record
        // pointer is what 0x1ecc40 turns into `s4 = 0`, i.e. a 0-length record
        // list at 0x1ed854/0x1ef6d8).
        c.bus.write32(W_2 + 0x84, RM);
        c.bus.write32(RM + 0x84, RM);
        c.bus.write32(RM + 0xc, RACE);
        c.bus.write32(RM + 0x10, seed % 2);
        c.bus.write32(RACE + 0x78, 0);
        c.bus.write32(RACE + 0x7c, seed % 2);
        c.bus.write32(RACE + 0x1c, seed % 2);
        c.bus.write32(RACE + 0x18, 0);
        // Element / text objects (`self+0x42c` is the glyph object every text
        // element is drawn with).
        for (i, off) in [
            0x428u32, 0x42c, 0x4b8, 0x4bc, 0x4c0, 0x4c4, 0x4c8, 0x4f4, 0x4f8, 0x538,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write32(DATA + off, TXT + 0x100 * i as u32);
        }
        // Per-frame state: the flag word and the element list.  Only the
        // fading-text bit (0x10000) is left set sometimes.  The wrapped-text
        // elements (flags 0x20000/0x40000, and the per-element 0x4000 bit that
        // 0x1ed8fc tests) are kept off: their `HUD_DrawWrappedText(W_2)` wrapper
        // loops until the layout helper (0x392680) reports the end of the
        // string, and for a zeroed text buffer that helper hands back the
        // buffer pointer instead of 0, so the wrapper spins forever.  The
        // element array at `self+0x48` stays zero (a 2-entry list of empty
        // records, bounded by the byte index at 0x1f07b4), and the counters
        // that scale the bars are zero.
        c.bus.write32(DATA + 0x3cc, ((seed & 1) as u32) << 16);
        c.bus.write32(DATA + 0x3c0, 0);
        c.bus.write32(
            DATA + 0x3c4,
            ELEM_KINDS[(seed >> 1) as usize % ELEM_KINDS.len()],
        );
        c.bus.write32(DATA + 0x3c8, 0);
        c.bus.write32(DATA + 0x3d8, (seed >> 2) & 1);
        // Timer / fade values, read as floats (0x180/0x184/0x188 are integer
        // time components used by HUD_DrawTime, so they stay 0).
        for off in [0x190u32, 0x194, 0x198, 0xc94] {
            c.bus.write32(DATA + off, r.edge_f32());
        }
        // The name/mission wide strings are empty (0-terminated, no line to
        // wrap).
        c.bus.write16(DATA + 0x944, 0);
        c.bus.write16(DATA + 0xa48, 0);
        c.g[A0][0] = DATA as u64;
        c.g[S6][0] = DATA as u64;
        c.pc = entry;
    }

    /// The same comparison entered at each loop head, with the frame already
    /// open and the callee-saved registers holding loop state, as the trampoline
    /// re-enters the function after an event.
    ///
    /// NOTE: this test is intentionally absent.  A synthetic fixture cannot
    /// supply the loop state a real resume would carry: 0x1ec8c4/0x1ec91c are
    /// the bodies of `while (a0 != v0) { copy 0x20 bytes; }`, 0x1ef758 and
    /// 0x1f0718 step a byte counter by a register (`s2`/`s3`) and 0x1f0630 by
    /// `s7`, so arbitrary registers make those loops run to the cycle budget.
    /// The whole `match` is still there, so the port accepts every one of the
    /// 13 heads; only the fixture for entering mid-loop is unbounded.

    /// The fixture must actually walk the element list (otherwise the
    /// comparison above proves nothing).
    #[test]
    fn c_ov_state_hud1p_render_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..32 {
            let mut c = fresh();
            setup_2(&mut c, seed, ENTRY);
            crate::difftest::run_generated(&mut c, ee::s04::f_001ec3f8__generated);
            costs.insert(c.cycles);
        }
        assert!(
            costs.len() >= 15,
            "fixture reaches only {} distinct paths: {costs:?}",
            costs.len()
        );
    }

    /// The dummy objects of the `cOVStateHUD1P_Update` fixture.
    mod hud1p_fx {}

    // ---------------------------------------------------- LoadIndicator_Draw

    use ssx3_ee_rt::Cpu;

    /// A 16-byte aligned object in the lower half of the test data area
    /// (clear of the fake-call log at 0x90_0000).
    pub(crate) fn obj(r: &mut Rng) -> u32 {
        DATA + (r.next_u32() & 0x7_fff0)
    }

    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes;

    use crate::difftest::elf_image;
    use crate::difftest::run_generated;

    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    /// Control words of the `cOVStateHUD1P_Init` fixture (per machine): the
    /// gate for the callee fakes, and the "return -1" flags of the two
    /// texture-size calls.
    pub(crate) const OC751_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC751_MAGIC: u32 = 0x0c75_1d0c;

    /// Values the layout fakes (`HUD_GetElemPos`/`Size`/`Scale`) write.
    pub(crate) const OC751_FLOATS: [f32; 12] = [
        0.0, 1.0, 20.0, 30.0, 54.0, 60.0, 77.0, 100.0, 240.0, 400.0, 640.0, 0.5,
    ];

    /// A fake callee: logs the call like `fakes::fake_call`; the three layout
    /// getters also write a pair of floats through `a1`, so the bar-size
    /// arithmetic of the caller sees varied sizes.
    pub(crate) fn oc751_fake_call(c: &mut Cpu, addr: u32) {
        let out = c.g[A1][0] as u32;
        let ra = c.g[RA][0] as u32;
        let h = fakes::mix(c.cycles ^ (addr as u64) << 20 ^ out as u64);
        fakes::fake_call(c, addr);
        if c.pc == ra && matches!(addr, 0x001e_91f8 | 0x001e_9220 | 0x001e_9290) {
            let x = OC751_FLOATS[(h % 12) as usize];
            let y = OC751_FLOATS[((h >> 8) % 12) as usize];
            c.bus.write32(out, x.to_bits());
            c.bus.write32(out + 4, y.to_bits());
        }
    }

    /// The `miss` hook of the fixture: the texture-size method pointers
    /// (`FAKE + 0x10` width, `FAKE + 0x20` height) return -1 when the flag
    /// word asks for it, to reach the unsigned-conversion paths.
    pub(crate) fn oc751_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        let flags = c.bus.read32(OC751_CTRL + 4);
        let neg =
            (target == FAKE + 0x10 && flags & 1 != 0) || (target == FAKE + 0x20 && flags & 2 != 0);
        if c.pc == ra && neg {
            c.g[V0][0] = sx(0xffff_fff0);
        }
    }

    macro_rules! oc751_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC751_CTRL) != OC751_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc751_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc751_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc751_fakes!(
        (
            oc751_fake_317670,
            OC751_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc751_fake_3177f0,
            OC751_PREV_3177F0,
            ee::s10::OVERRIDE_003177F0,
            ee::s10::f_003177f0__generated,
            0x0031_77f0
        ),
        (
            oc751_fake_398380,
            OC751_PREV_398380,
            ee::s13::OVERRIDE_00398380,
            ee::s13::f_00398380__generated,
            0x0039_8380
        ),
        (
            oc751_fake_3983f0,
            OC751_PREV_3983F0,
            ee::s13::OVERRIDE_003983F0,
            ee::s13::f_003983f0__generated,
            0x0039_83f0
        ),
        (
            oc751_fake_20eb50,
            OC751_PREV_20EB50,
            ee::s05::OVERRIDE_0020EB50,
            ee::s05::f_0020eb50__generated,
            0x0020_eb50
        ),
        (
            oc751_fake_14dc80,
            OC751_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc751_fake_14dd58,
            OC751_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc751_fake_391fb0,
            OC751_PREV_391FB0,
            ee::s12::OVERRIDE_00391FB0,
            ee::s12::f_00391fb0__generated,
            0x0039_1fb0
        ),
        (
            oc751_fake_3dca40,
            OC751_PREV_3DCA40,
            ee::s14::OVERRIDE_003DCA40,
            ee::s14::f_003dca40__generated,
            0x003d_ca40
        ),
        (
            oc751_fake_3dc9f8,
            OC751_PREV_3DC9F8,
            ee::s14::OVERRIDE_003DC9F8,
            ee::s14::f_003dc9f8__generated,
            0x003d_c9f8
        ),
        (
            oc751_fake_1e9220,
            OC751_PREV_1E9220,
            ee::s04::OVERRIDE_001E9220,
            ee::s04::f_001e9220__generated,
            0x001e_9220
        ),
        (
            oc751_fake_1e9290,
            OC751_PREV_1E9290,
            ee::s04::OVERRIDE_001E9290,
            ee::s04::f_001e9290__generated,
            0x001e_9290
        ),
        (
            oc751_fake_1e91f8,
            OC751_PREV_1E91F8,
            ee::s04::OVERRIDE_001E91F8,
            ee::s04::f_001e91f8__generated,
            0x001e_91f8
        ),
        (
            oc751_fake_1f10f8,
            OC751_PREV_1F10F8,
            ee::s04::OVERRIDE_001F10F8,
            ee::s04::f_001f10f8__generated,
            0x001f_10f8
        ),
        (
            oc751_fake_1e94e0,
            OC751_PREV_1E94E0,
            ee::s04::OVERRIDE_001E94E0,
            ee::s04::f_001e94e0__generated,
            0x001e_94e0
        ),
        (
            oc751_fake_1e9540,
            OC751_PREV_1E9540,
            ee::s04::OVERRIDE_001E9540,
            ee::s04::f_001e9540__generated,
            0x001e_9540
        ),
    );

    /// Fixture objects (all inside `DATA`, clear of the fakes' log).
    pub(crate) const OC751_HUD: u32 = DATA + 0x5_0000;

    pub(crate) const OC751_ENGINE: u32 = DATA + 0x5_2000;

    pub(crate) const OC751_WORLD: u32 = DATA + 0x6_0000;

    pub(crate) const OC751_RM: u32 = DATA + 0x6_1000;

    pub(crate) const OC751_RACE: u32 = DATA + 0x6_2000;

    pub(crate) const OC751_RIDER: u32 = DATA + 0x6_3000;

    pub(crate) const OC751_RIDER_CHAR: u32 = DATA + 0x6_4000;

    pub(crate) const OC751_BEING_VT: u32 = DATA + 0x6_8000;

    pub(crate) const OC751_LOCALE: u32 = DATA + 0x6_9000;

    pub(crate) const OC751_LOCALE_VT: u32 = DATA + 0x6_9100;

    pub(crate) const OC751_APP: u32 = DATA + 0x7_0000;

    pub(crate) const OC751_GFX: u32 = DATA + 0x7_2000;

    /// `gTextPictDB`: 0x24-byte entries, hash 0 ends the table.
    pub(crate) const OC751_PICT_DB: u32 = 0x004c_8980;

    /// The option word (language in bits 22..24).
    pub(crate) const OC751_OPTION: u32 = 0x0053_5610;

    /// The `cOVStateHUD1P_Init` fixture for `seed`: a HUD state with its
    /// engine, a texture table of 0..6 entries, a race of 0..3 riders (each
    /// local or not), the app's graphics object (texture sizes, sometimes
    /// negative), the locale object and a random language.
    pub(crate) fn oc751_fixture(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x001e_9ad0, 100);
        elf_image(c);
        oc751_install_fakes();
        c.bus.write32(OC751_CTRL, OC751_MAGIC);
        c.hooks.miss = oc751_miss;
        let pick = |r: &mut Rng, n: u32| r.next_u32() % n;
        let gp_at = |off: i32| (GAME_GP as i32 + off) as u32;
        c.bus.write32(OC751_CTRL + 4, pick(&mut r, 4));
        // Globals: the world, the app, the strings and the pointer table.
        c.bus.write32(gp_at(-0x848), OC751_WORLD);
        c.bus.write32(gp_at(-0x854), OC751_APP);
        for off in [-0xf04, -0xf0c, -0xf18, -0xf20, -0xf1c] {
            c.bus.write32(gp_at(off), r.next_u32());
        }
        // The texture table.
        let entries = pick(&mut r, 7);
        for i in 0..8u32 {
            let e = OC751_PICT_DB + 0x24 * i;
            let hash = if i < entries { r.next_u32() | 1 } else { 0 };
            c.bus.write32(e, hash);
            c.bus.write32(e + 4, r.next_u32());
        }
        // The HUD state and its engine.
        c.bus.write32(OC751_HUD + 0x10, OC751_ENGINE);
        c.bus.write32(OC751_ENGINE + 8, DATA + 0x5_3000);
        // World: race manager (+0x84) -> race (+0xc); the locale (+0x8c).
        c.bus.write32(OC751_WORLD + 0x84, OC751_RM);
        c.bus.write32(OC751_RM + 0xc, OC751_RACE);
        let riders = pick(&mut r, 4);
        c.bus.write32(OC751_RACE + 0x7c, riders);
        for i in 0..3u32 {
            let rider = OC751_RIDER + 0x100 * i;
            let chr = OC751_RIDER_CHAR + 0x1000 * i;
            c.bus.write32(OC751_RACE + 0x40 + 4 * i, rider);
            c.bus.write32(rider + 0x18, chr);
            c.bus.write32(chr + 0x87c, pick(&mut r, 2));
            c.bus.write32(chr + 0x6c0, OC751_BEING_VT);
        }
        c.bus.write16(OC751_BEING_VT + 0x38, 0);
        c.bus.write32(OC751_BEING_VT + 0x3c, FAKE + 0x40);
        c.bus.write32(OC751_WORLD + 0x8c, OC751_LOCALE);
        c.bus.write32(OC751_LOCALE + 4, OC751_LOCALE_VT);
        c.bus.write16(OC751_LOCALE_VT + 0x20, 0);
        c.bus.write32(OC751_LOCALE_VT + 0x24, FAKE + 0x50);
        // The app: the graphics object whose methods return the texture sizes.
        c.bus.write32(OC751_APP + 0xf50, r.next_u32());
        c.bus.write32(OC751_APP + 0x10d8, OC751_GFX);
        c.bus.write16(OC751_GFX + 0x1c0, 0);
        c.bus.write32(OC751_GFX + 0x1c4, FAKE + 0x10);
        c.bus.write16(OC751_GFX + 0x1c8, 0);
        c.bus.write32(OC751_GFX + 0x1cc, FAKE + 0x20);
        // The option word: a random language (0..5) in bits 22..24.
        let lang = pick(&mut r, 6);
        c.bus
            .write32(OC751_OPTION, (r.next_u32() & !(7 << 22)) | (lang << 22));
        c.g[A0][0] = sx(OC751_HUD);
        c.pc = 0x001e_9ad0;
    }

    /// The fixture must reach several distinct paths of the function.
    #[test]
    fn c_ov_state_hud1p_init_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..48 {
            let mut c = fresh();
            oc751_fixture(&mut c, seed);
            run_generated(&mut c, ee::s04::f_001e9ad0__generated);
            costs.insert(c.cycles);
        }
        assert!(costs.len() >= 6, "fixture reaches only {costs:?}");
    }
}

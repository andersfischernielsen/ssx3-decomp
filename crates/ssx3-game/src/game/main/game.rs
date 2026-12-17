//! `src/main/game.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// World streamer.

/// Streamer view records: 0x50 bytes each at `wc + 0x250`.
pub(crate) mod view {

    pub const STRIDE: u32 = 0x50;

    pub const EYE: u32 = 0x250;

    /// View box (min, max).
    pub const BOX: u32 = 0x260;

    /// Child-plane points for the two children.
    pub const LEFT_POINT: u32 = 0x260;

    pub const RIGHT_POINT: u32 = 0x270;

    pub const HULL_RANGE: u32 = 0x280;

    pub const HULL_DIST: u32 = 0x284;

    pub const NEAREST: u32 = 0x288;
}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Bezier patches.

// ---------------------------------------------------------------------------
// Game and section managers.

// ---------------------------------------------------------------------------
// Section manager.

// ---------------------------------------------------------------------------
// Section manager, replay playback and the memory-card manager.

pub(crate) mod bezier_pass {}

// ---------------------------------------------------------------------------
// GameModule_BeginBezierPass (0x22c1b0, src/main/game.cpp).

pub(crate) mod render_lens_flares {}

// ---------------------------------------------- GameModule_RenderFogParticles

pub(crate) mod section_man_update_layout {}

// ---------------------------------------------------------------------------
// SectionMan_RequestUnload (0x22d598)

// At install the orchestrator switches this to the generated twin.

/// cSectionMan's location tables: `cSectionMan_mLocationModeMap` (8 bytes
/// per location: the mode at +4) and `cSectionMan_mLocationMap_CEA8` (0x28
/// bytes per location).
#[allow(dead_code)]
pub(crate) const SM_LOCATION_MODE_MAP: u32 = 0x0044_2820;

#[allow(dead_code)]
pub(crate) const SM_LOCATION_MAP: u32 = 0x0044_2488;

#[cfg(test)]
pub(crate) mod tests {

    use super::*;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use crate::game::main::gameload::game_module_enter;

    use ssx3_ee as ee;

    // ------------------------------------------------ GameModule_BeginBezierPass

    // -- 0x0022c790 GameModule_RenderLensFlares --------------------------------

    use std::sync::atomic::AtomicUsize;

    // ----------------------------------------------------------------------
    // SectionMan_RequestUnload

    use crate::difftest::fakes;

    use std::ptr::addr_of_mut;

    pub(crate) use crate::game::ai::ai::ai_load_anim_data_sources;
    pub(crate) use crate::game::ai::ai::tests::oc432_fake;
    pub(crate) use crate::game::ai::ai::tests::OC432_CTRL;
    pub(crate) use crate::game::ai::ai::tests::OC432_MAGIC;
    pub(crate) use crate::game::be::bedbreward::rewards_file_load_2 as rewards_file_load;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::default_3_chase_camera_algorithm_dtor;
    pub(crate) use crate::game::fe::debugfe::fe_ui_input_dtor;

    pub(crate) use crate::game::object::modifierblock::sky_box_set_section_2 as sky_box_set_section;
    pub(crate) use crate::game::world::world::tests::w_2 as w_3;
    pub(crate) use crate::game::world::world::tests::BASE_2 as BASE;
    pub(crate) use crate::game::world::world::world_load_2 as world_load;
    use ssx3_ee_rt::funcs::register_functions;

    oc432_fake!(
        fake_get_be,
        PREV_GET_BE,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80
    );

    oc432_fake!(
        fake_be_get_interface,
        PREV_BE_GET_INTERFACE,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58
    );

    /// Stub controls of the parser test (`DATA + 0x200000` and up).
    pub(crate) const CTRL: u32 = DATA + 0x20_0000;

    /// Set in the child process of the tests whose callees are real guest
    /// code (`call_ptr` targets): there the function table is empty, so every
    /// such callee lands in the logging fake, and the direct callees' override
    /// slots hold logging fakes too. A table swap in the shared test process
    /// would race with the other tests' `fresh()`.
    pub(crate) const OC435_CHILD_ENV: &str = "SSX3_OC435_CHILD";

    /// Run test `name` of this module in a child process (the same test
    /// binary, `--exact`), where `body` runs against the stub table.
    pub(crate) fn in_child(name: &str, body: fn()) {
        if std::env::var_os(OC435_CHILD_ENV).is_some() {
            install_stubs();
            return body();
        }
        let path = format!(
            "{}::{name}",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([path.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC435_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    /// Per-seed machine of the child tests: scrambled registers, the fake
    /// hooks and an empty function table.
    pub(crate) fn child_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        register_functions(&[]);
        r
    }

    /// A logging stub for a direct callee (reached through its override slot).
    macro_rules! oc435_stub {
        ($fake:ident, $prev:ident, $addr:expr) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $fake(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra)
            }
        };
    }

    oc435_stub!(stub_request_unload, PREV_REQUEST_UNLOAD, 0x0022_d598);

    oc435_stub!(stub_sky_box_clear, PREV_SKY_BOX_CLEAR, 0x0035_3d98);

    oc435_stub!(stub_rewards_parse, PREV_REWARDS_PARSE, 0x0015_a818);

    oc435_stub!(stub_world_cache_reset, PREV_WORLD_CACHE_RESET, 0x003a_7f90);

    oc435_stub!(stub_world_cache_load, PREV_WORLD_CACHE_LOAD, 0x003a_7fc0);

    oc435_stub!(stub_section_count, PREV_SECTION_COUNT, 0x003a_9800);

    oc435_stub!(
        stub_script_cache_alloc,
        PREV_SCRIPT_CACHE_ALLOC,
        0x003a_c800
    );

    pub(crate) static PREV_NEXT_TOKEN: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_PARSE_STATEMENT: AtomicUsize = AtomicUsize::new(0);

    /// `InputParser_NextToken`: the token kind (`+0x98`) becomes the word at
    /// `CTRL`.
    pub(crate) fn stub_next_token(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        let p = c.g[A0][0] as u32;
        fakes::fake(c, 0x0032_1af0, ra);
        if c.pc == ra {
            let kind = c.bus.read32(CTRL);
            w_3(c, p.wrapping_add(0x98), kind);
        }
    }

    /// `InputParser_ParseStatement`: consumes one of the `CTRL + 4` rounds
    /// left; the last one ends the input (kind 0).
    pub(crate) fn stub_parse_statement(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        let p = c.g[A0][0] as u32;
        fakes::fake(c, 0x0032_30e0, ra);
        if c.pc == ra {
            let left = c.bus.read32(CTRL + 4);
            if left == 0 {
                w_3(c, p.wrapping_add(0x98), 0);
            } else {
                w_3(c, CTRL + 4, left - 1);
            }
        }
    }

    /// Child process only: put the logging stubs in the direct callees' slots.
    pub(crate) fn install_stubs() {
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D598),
            stub_request_unload,
            &PREV_REQUEST_UNLOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00353D98),
            stub_sky_box_clear,
            &PREV_SKY_BOX_CLEAR,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0015A818),
            stub_rewards_parse,
            &PREV_REWARDS_PARSE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A7F90),
            stub_world_cache_reset,
            &PREV_WORLD_CACHE_RESET,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A7FC0),
            stub_world_cache_load,
            &PREV_WORLD_CACHE_LOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A9800),
            stub_section_count,
            &PREV_SECTION_COUNT,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AC800),
            stub_script_cache_alloc,
            &PREV_SCRIPT_CACHE_ALLOC,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00321AF0),
            stub_next_token,
            &PREV_NEXT_TOKEN,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003230E0),
            stub_parse_statement,
            &PREV_PARSE_STATEMENT,
        );
    }

    // ---- tests whose callees are real guest code: run in a child process

    pub(crate) fn ai_load_anim_data_sources_checked() {
        covered(
            ee::s00::f_0012b280__generated,
            ai_load_anim_data_sources,
            100,
            &|c, seed| {
                let mut r = child_machine(c, seed, 0x12b280, 6);
                w_3(c, GAME_GP_TEST.wrapping_add(0xd08), BASE + 0x1000);
                w_3(c, GAME_GP_TEST.wrapping_add(0xd8c), r.next_u32());
            },
        );
    }

    /// `AI_LoadAnimDataSources`: the six guest calls (mount, data source
    /// allocation and construction, registration, post hook, unmount) with
    /// their arguments, the table store, unwinds at any call.
    #[test]
    fn ai_load_anim_data_sources_matches() {
        in_child(
            "ai_load_anim_data_sources_matches",
            ai_load_anim_data_sources_checked,
        );
    }

    pub(crate) const GAME_GP_TEST: u32 = crate::difftest::GAME_GP;

    pub(crate) fn rewards_file_load_checked() {
        covered(
            ee::s01::f_0015ad58__generated,
            rewards_file_load,
            100,
            &|c, seed| {
                let mut r = child_machine(c, seed, 0x15ad58, 5);
                let gp = GAME_GP_TEST;
                let (out, world) = (BASE + 0x100, BASE + 0x200);
                c.g[A0][0] = out as u64;
                c.g[A1][0] = [0u64, 0, 1, 0x77][seed as usize % 4];
                w_3(c, gp.wrapping_sub(0x848), world);
                w_3(c, world + 0x7c, r.next_u32());
                w_3(c, gp.wrapping_sub(0x1e80), r.next_u32());
            },
        );
    }

    /// `RewardsFile_Load`: the synchronous read-and-parse path (`a1 == 0`) and
    /// the asynchronous acquire (`a1 != 0`), the result stored in `*out`.
    #[test]
    fn rewards_file_load_matches() {
        in_child("rewards_file_load_matches", rewards_file_load_checked);
    }

    pub(crate) fn sky_box_set_section_checked() {
        covered(
            ee::s11::f_00353cf0__generated,
            sky_box_set_section,
            200,
            &|c, seed| {
                let mut r = child_machine(c, seed, 0x353cf0, 2);
                let this = BASE + 0x100;
                let (p, a, b, c_arr, table) = (
                    BASE + 0x400,
                    BASE + 0x500,
                    BASE + 0x600,
                    BASE + 0x1000,
                    BASE + 0x700,
                );
                c.g[A0][0] = this as u64;
                let section = [0xffff_ffffu32, 0xffff_fffb, 0, 1, 2, 3, 0x102][seed as usize % 7];
                c.g[A1][0] = section as u64;
                // The first fake call (0x2d1bd8) returns `p`.
                w_3(c, LOG_RESULTS, p);
                w_3(c, p, a);
                w_3(c, a, b);
                w_3(c, b + 0x14, c_arr);
                w_3(c, a + 8, table);
                for i in 0..4u32 {
                    // Mesh counts: some zero or negative.
                    c.bus.write16(
                        c_arr + 0x58 * i + 0x26,
                        [3u16, 0, 0xfffe, 1][((seed + i) % 4) as usize],
                    );
                    let entry = BASE + 0x800 + 0x20 * i;
                    w_3(
                        c,
                        table + 4 * i,
                        if (seed + i) % 5 == 1 { 0 } else { entry },
                    );
                    let words = BASE + 0xa00 + 0x10 * i;
                    w_3(c, entry + 0x1c, words);
                    w_3(
                        c,
                        words,
                        if (seed + i) % 3 == 0 {
                            0xff
                        } else {
                            r.next_u32()
                        },
                    );
                }
            },
        );
    }

    /// `SkyBox_SetSection`: a negative section clears the box; otherwise the
    /// mesh table lookup (no meshes, no table entry, a zero or non-zero
    /// size word) decides what is stored at `+0x14`.
    #[test]
    fn sky_box_set_section_matches() {
        in_child("sky_box_set_section_matches", sky_box_set_section_checked);
    }

    pub(crate) fn default_3_chase_camera_algorithm_dtor_checked() {
        covered(
            ee::s02::f_00176da8__generated,
            default_3_chase_camera_algorithm_dtor,
            100,
            &|c, seed| {
                child_machine(c, seed, 0x176da8, 1);
                c.g[A0][0] = (BASE + 0x100) as u64;
            },
        );
    }

    /// `Default_3ChaseCameraAlgorithm_dtor`: vtable store, base destructor.
    #[test]
    fn default_3_chase_camera_algorithm_dtor_matches() {
        in_child(
            "default_3_chase_camera_algorithm_dtor_matches",
            default_3_chase_camera_algorithm_dtor_checked,
        );
    }

    pub(crate) fn game_module_enter_checked() {
        covered(
            ee::s06::f_00230050__generated,
            game_module_enter,
            100,
            &|c, seed| {
                let mut r = child_machine(c, seed, 0x230050, 9);
                let gp = GAME_GP_TEST;
                let (this, world, obj, vt) =
                    (BASE + 0x100, BASE + 0x200, BASE + 0x300, BASE + 0x400);
                c.g[A0][0] = this as u64;
                for off in [0x10u32, 0x94] {
                    w_3(c, this + off, r.next_u32());
                }
                w_3(c, gp.wrapping_sub(0x848), world);
                w_3(c, world + 0x8c, r.next_u32());
                for off in [0x84cu32, 0x854] {
                    w_3(c, gp.wrapping_sub(off), r.next_u32());
                }
                for off in [0x21e4u32, 0x410] {
                    w_3(c, gp.wrapping_add(off), r.next_u32());
                }
                w_3(c, gp.wrapping_add(0x1158), obj);
                w_3(c, obj + 4, vt);
                c.bus.write16(vt + 0x88, (r.next_u32() & 0xfffc) as u16);
                w_3(c, vt + 0x8c, FAKE);
                c.bus.write16(vt + 0x20, (r.next_u32() & 0xfffc) as u16);
                w_3(c, vt + 0x24, FAKE + 0x10);
            },
        );
    }

    /// `GameModule_Enter`: the nine guest calls (two of them virtual) in order
    /// with their arguments, the three flags set, unwinds at any call.
    #[test]
    fn game_module_enter_matches() {
        in_child("game_module_enter_matches", game_module_enter_checked);
    }

    pub(crate) fn world_load_checked() {
        covered(
            ee::s13::f_003a6ae0__generated,
            world_load,
            100,
            &|c, seed| {
                let mut r = child_machine(c, seed, 0x3a6ae0, 8);
                let world = BASE + 0x100;
                c.g[A0][0] = world as u64;
                for off in [0u32, 4, 8] {
                    w_3(c, world + off, r.next_u32());
                }
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
            },
        );
    }

    /// `World_Load`: the eight guest calls (reset, load, two section counts,
    /// the two allocations, the stack-record pair) with their arguments.
    #[test]
    fn world_load_matches() {
        in_child("world_load_matches", world_load_checked);
    }

    pub(crate) fn fe_ui_input_dtor_checked() {
        covered(
            ee::s04::f_001dd530__generated,
            fe_ui_input_dtor,
            100,
            &|c, seed| {
                let mut r = child_machine(c, seed, 0x1dd530, 1);
                c.g[A0][0] = (BASE + 0x100) as u64;
                c.g[A1][0] = (r.next_u32() & !1 | (seed & 1)) as u64;
            },
        );
    }

    /// `FEUIInput_dtor`: vtable store; delete only with the flag bit set.
    #[test]
    fn fe_ui_input_dtor_matches() {
        in_child("fe_ui_input_dtor_matches", fe_ui_input_dtor_checked);
    }

    pub(crate) use crate::game::bx::bxstringctor::tests::OC804_CTRL;
    pub(crate) use crate::game::bx::bxstringctor::tests::OC804_MAGIC;

    pub(crate) use crate::game::fe::festateloadhint::tests::oc804_mail;

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (0 = the fake's pointer) unless it unwound.
    pub(crate) fn oc804_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc804_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                m => (m - 3) as u64,
            };
        }
    }

    macro_rules! oc804_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC804_CTRL) != OC804_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc804_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc804_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc804_fakes!(
        (
            oc804_fake_003e22f0,
            OC804_PREV_003E22F0,
            ee::s14::OVERRIDE_003E22F0,
            ee::s14::f_003e22f0__generated,
            0x003e22f0
        ),
        (
            oc804_fake_0026adf0,
            OC804_PREV_0026ADF0,
            ee::s07::OVERRIDE_0026ADF0,
            ee::s07::f_0026adf0__generated,
            0x0026adf0
        ),
        (
            oc804_fake_0012b180,
            OC804_PREV_0012B180,
            ee::s00::OVERRIDE_0012B180,
            ee::s00::f_0012b180__generated,
            0x0012b180
        ),
        (
            oc804_fake_00144df0,
            OC804_PREV_00144DF0,
            ee::s01::OVERRIDE_00144DF0,
            ee::s01::f_00144df0__generated,
            0x00144df0
        ),
        (
            oc804_fake_001451e8,
            OC804_PREV_001451E8,
            ee::s01::OVERRIDE_001451E8,
            ee::s01::f_001451e8__generated,
            0x001451e8
        ),
        (
            oc804_fake_0014dc80,
            OC804_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014dc80
        ),
        (
            oc804_fake_0014dd58,
            OC804_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014dd58
        ),
        (
            oc804_fake_0014de68,
            OC804_PREV_0014DE68,
            ee::s01::OVERRIDE_0014DE68,
            ee::s01::f_0014de68__generated,
            0x0014de68
        ),
        (
            oc804_fake_00231250,
            OC804_PREV_00231250,
            ee::s06::OVERRIDE_00231250,
            ee::s06::f_00231250__generated,
            0x00231250
        ),
        (
            oc804_fake_00238160,
            OC804_PREV_00238160,
            ee::s06::OVERRIDE_00238160,
            ee::s06::f_00238160__generated,
            0x00238160
        ),
        (
            oc804_fake_00146e98,
            OC804_PREV_00146E98,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            0x00146e98
        ),
        (
            oc804_fake_00148410,
            OC804_PREV_00148410,
            ee::s01::OVERRIDE_00148410,
            ee::s01::f_00148410__generated,
            0x00148410
        ),
        (
            oc804_fake_001484e0,
            OC804_PREV_001484E0,
            ee::s01::OVERRIDE_001484E0,
            ee::s01::f_001484e0__generated,
            0x001484e0
        ),
        (
            oc804_fake_001485b0,
            OC804_PREV_001485B0,
            ee::s01::OVERRIDE_001485B0,
            ee::s01::f_001485b0__generated,
            0x001485b0
        ),
        (
            oc804_fake_00148680,
            OC804_PREV_00148680,
            ee::s01::OVERRIDE_00148680,
            ee::s01::f_00148680__generated,
            0x00148680
        ),
        (
            oc804_fake_00148750,
            OC804_PREV_00148750,
            ee::s01::OVERRIDE_00148750,
            ee::s01::f_00148750__generated,
            0x00148750
        ),
        (
            oc804_fake_00148820,
            OC804_PREV_00148820,
            ee::s01::OVERRIDE_00148820,
            ee::s01::f_00148820__generated,
            0x00148820
        ),
        (
            oc804_fake_001488f0,
            OC804_PREV_001488F0,
            ee::s01::OVERRIDE_001488F0,
            ee::s01::f_001488f0__generated,
            0x001488f0
        ),
        (
            oc804_fake_00148950,
            OC804_PREV_00148950,
            ee::s01::OVERRIDE_00148950,
            ee::s01::f_00148950__generated,
            0x00148950
        ),
        (
            oc804_fake_002c26d0,
            OC804_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c26d0
        ),
        (
            oc804_fake_00317670,
            OC804_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc804_fake_0039c428,
            OC804_PREV_0039C428,
            ee::s13::OVERRIDE_0039C428,
            ee::s13::f_0039c428__generated,
            0x0039c428
        ),
        (
            oc804_fake_0039d860,
            OC804_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039d860
        ),
        (
            oc804_fake_003a0c50,
            OC804_PREV_003A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a0c50
        ),
        (
            oc804_fake_003a0e90,
            OC804_PREV_003A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a0e90
        ),
        (
            oc804_fake_00417828,
            OC804_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x00417828
        ),
        (
            oc804_fake_001e3c00,
            OC804_PREV_001E3C00,
            ee::s04::OVERRIDE_001E3C00,
            ee::s04::f_001e3c00__generated,
            0x001e3c00
        ),
        (
            oc804_fake_001f7548,
            OC804_PREV_001F7548,
            ee::s04::OVERRIDE_001F7548,
            ee::s04::f_001f7548__generated,
            0x001f7548
        ),
        (
            oc804_fake_001f7738,
            OC804_PREV_001F7738,
            ee::s04::OVERRIDE_001F7738,
            ee::s04::f_001f7738__generated,
            0x001f7738
        ),
        (
            oc804_fake_00317d70,
            OC804_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x00317d70
        ),
        (
            oc804_fake_0039e2a0,
            OC804_PREV_0039E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039e2a0
        ),
        (
            oc804_fake_0039f320,
            OC804_PREV_0039F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039f320
        ),
        (
            oc804_fake_001fdbf0,
            OC804_PREV_001FDBF0,
            ee::s05::OVERRIDE_001FDBF0,
            ee::s05::f_001fdbf0__generated,
            0x001fdbf0
        ),
        (
            oc804_fake_001fe968,
            OC804_PREV_001FE968,
            ee::s05::OVERRIDE_001FE968,
            ee::s05::f_001fe968__generated,
            0x001fe968
        ),
        (
            oc804_fake_002006b8,
            OC804_PREV_002006B8,
            ee::s05::OVERRIDE_002006B8,
            ee::s05::f_002006b8__generated,
            0x002006b8
        ),
        (
            oc804_fake_00212138,
            OC804_PREV_00212138,
            ee::s05::OVERRIDE_00212138,
            ee::s05::f_00212138__generated,
            0x00212138
        ),
    );
}

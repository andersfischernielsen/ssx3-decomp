//! `src/sound/asyncsys.cpp`: the replacements are typed functions in `ssx3-game-sound`
//! now. The fakes below are left for tests of other units.

#[cfg(test)]
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::Rng;

    use ssx3_ee as ee;

    use crate::difftest::fakes;

    use std::sync::atomic::AtomicUsize;

    // Fixture objects, all in DATA+0x200000 and up (clear of the fake log).
    pub(crate) const OC738_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC738_MAGIC: u32 = 0x4f43_3738;

    /// A fake for a callee's override slot, active only on machines that set
    /// the control word (the suite runs its tests in parallel).
    macro_rules! oc738_fake {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC738_CTRL) != OC738_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    oc738_fake!(
        oc738_fake_get_be,
        OC738_PREV_GET_BE,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80
    );

    oc738_fake!(
        oc738_fake_get_interface,
        OC738_PREV_GET_INTERFACE,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58
    );

    oc738_fake!(
        oc738_fake_get_char_id,
        OC738_PREV_GET_CHAR_ID,
        ee::s01::f_0014a080__generated,
        0x0014_a080
    );

    oc738_fake!(
        oc738_fake_event_locked,
        OC738_PREV_EVENT_LOCKED,
        ee::s01::f_00146a70__generated,
        0x0014_6a70
    );

    oc738_fake!(
        oc738_fake_elem_pos,
        OC738_PREV_ELEM_POS,
        ee::s04::f_001e91f8__generated,
        0x001e_91f8
    );

    oc738_fake!(
        oc738_fake_elem_scale,
        OC738_PREV_ELEM_SCALE,
        ee::s04::f_001e9290__generated,
        0x001e_9290
    );

    oc738_fake!(
        oc738_fake_elem_color,
        OC738_PREV_ELEM_COLOR,
        ee::s04::f_001e91a8__generated,
        0x001e_91a8
    );

    oc738_fake!(
        oc738_fake_replay_save_snapshot,
        OC738_PREV_REPLAY_SAVE_SNAPSHOT,
        ee::s07::f_0026f7f8__generated,
        0x0026_f7f8
    );

    oc738_fake!(
        oc738_fake_replay_set_state,
        OC738_PREV_REPLAY_SET_STATE,
        ee::s07::f_0026f4a0__generated,
        0x0026_f4a0
    );

    oc738_fake!(
        oc738_fake_replay_seek,
        OC738_PREV_REPLAY_SEEK,
        ee::s07::f_002702f8__generated,
        0x0027_02f8
    );

    oc738_fake!(
        oc738_fake_replay_step,
        OC738_PREV_REPLAY_STEP,
        ee::s07::f_002703f0__generated,
        0x0027_03f0
    );

    oc738_fake!(
        oc738_fake_replay_instant_cams,
        OC738_PREV_REPLAY_INSTANT_CAMS,
        ee::s07::f_0026ef30__generated,
        0x0026_ef30
    );

    oc738_fake!(
        oc738_fake_replay_cams,
        OC738_PREV_REPLAY_CAMS,
        ee::s07::f_0026ee68__generated,
        0x0026_ee68
    );

    oc738_fake!(
        oc738_fake_audio_instance,
        OC738_PREV_AUDIO_INSTANCE,
        ee::s07::f_0028b180__generated,
        0x0028_b180
    );

    oc738_fake!(
        oc738_fake_audio_replay_begin,
        OC738_PREV_AUDIO_REPLAY_BEGIN,
        ee::s07::f_0028f200__generated,
        0x0028_f200
    );

    oc738_fake!(
        oc738_fake_list_add_choice,
        OC738_PREV_LIST_ADD_CHOICE,
        ee::s07::f_00278e50__generated,
        0x0027_8e50
    );

    oc738_fake!(
        oc738_fake_list_prepare,
        OC738_PREV_LIST_PREPARE,
        ee::s07::f_00278f38__generated,
        0x0027_8f38
    );

    oc738_fake!(
        oc738_fake_list_start,
        OC738_PREV_LIST_START,
        ee::s07::f_00278f68__generated,
        0x0027_8f68
    );

    oc738_fake!(
        oc738_fake_async_load_at,
        OC738_PREV_ASYNC_LOAD_AT,
        ee::s14::f_003df748__generated,
        0x003d_f748
    );

    oc738_fake!(
        oc738_fake_async_load,
        OC738_PREV_ASYNC_LOAD,
        ee::s14::f_003df690__generated,
        0x003d_f690
    );

    /// A fake whose result becomes `$val` when the control word at
    /// `OC738_CTRL + $flag` is non-zero (a result the generic fake cannot
    /// produce: -1, or zero).
    macro_rules! oc738_fake_val {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr, $flag:expr, $val:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC738_CTRL) != OC738_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
                if c.pc == c.g[RA][0] as u32 && c.bus.read32(OC738_CTRL + $flag) != 0 {
                    c.g[V0][0] = $val;
                }
            }
        };
    }

    // `getTrackMedal` returns -1 (no medal).
    oc738_fake_val!(
        oc738_fake_medal,
        OC738_PREV_MEDAL,
        ee::s01::f_00158910__generated,
        0x0015_8910,
        4,
        u64::MAX
    );

    // `cSectionMan_isLoaded` returns 0.
    oc738_fake_val!(
        oc738_fake_is_loaded,
        OC738_PREV_IS_LOADED,
        ee::s05::f_0022d278__generated,
        0x0022_d278,
        8,
        0
    );

    // `IsActiveNISInTransition` returns 0.
    oc738_fake_val!(
        oc738_fake_nis_active,
        OC738_PREV_NIS_ACTIVE,
        ee::s07::f_00279298__generated,
        0x0027_9298,
        0xc,
        0
    );

    oc738_fake!(
        oc738_fake_nis_end_pos,
        OC738_PREV_NIS_END_POS,
        ee::s00::f_00123f38__generated,
        0x0012_3f38
    );

    oc738_fake!(
        oc738_fake_set_focus,
        OC738_PREV_SET_FOCUS,
        ee::s13::f_003a9658__generated,
        0x003a_9658
    );

    oc738_fake!(
        oc738_fake_get_test_focus,
        OC738_PREV_GET_TEST_FOCUS,
        ee::s13::f_003a9770__generated,
        0x003a_9770
    );

    oc738_fake!(
        oc738_fake_get_transition_man,
        OC738_PREV_GET_TRANSITION_MAN,
        ee::s06::f_00230698__generated,
        0x0023_0698
    );

    oc738_fake!(
        oc738_fake_end_transport,
        OC738_PREV_END_TRANSPORT,
        ee::s07::f_0027a9f0__generated,
        0x0027_a9f0
    );

    oc738_fake!(
        oc738_fake_section_activate,
        OC738_PREV_SECTION_ACTIVATE,
        ee::s05::f_0022d088__generated,
        0x0022_d088
    );

    pub(crate) fn oc738_install_fakes() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc738_fake_get_be,
            &OC738_PREV_GET_BE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc738_fake_get_interface,
            &OC738_PREV_GET_INTERFACE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014A080),
            oc738_fake_get_char_id,
            &OC738_PREV_GET_CHAR_ID,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00146A70),
            oc738_fake_event_locked,
            &OC738_PREV_EVENT_LOCKED,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E91F8),
            oc738_fake_elem_pos,
            &OC738_PREV_ELEM_POS,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E9290),
            oc738_fake_elem_scale,
            &OC738_PREV_ELEM_SCALE,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E91A8),
            oc738_fake_elem_color,
            &OC738_PREV_ELEM_COLOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D278),
            oc738_fake_is_loaded,
            &OC738_PREV_IS_LOADED,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00279298),
            oc738_fake_nis_active,
            &OC738_PREV_NIS_ACTIVE,
        );
        fakes::hook(
            addr_of_mut!(ee::s00::OVERRIDE_00123F38),
            oc738_fake_nis_end_pos,
            &OC738_PREV_NIS_END_POS,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A9658),
            oc738_fake_set_focus,
            &OC738_PREV_SET_FOCUS,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A9770),
            oc738_fake_get_test_focus,
            &OC738_PREV_GET_TEST_FOCUS,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00230698),
            oc738_fake_get_transition_man,
            &OC738_PREV_GET_TRANSITION_MAN,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0027A9F0),
            oc738_fake_end_transport,
            &OC738_PREV_END_TRANSPORT,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D088),
            oc738_fake_section_activate,
            &OC738_PREV_SECTION_ACTIVATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026F7F8),
            oc738_fake_replay_save_snapshot,
            &OC738_PREV_REPLAY_SAVE_SNAPSHOT,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026F4A0),
            oc738_fake_replay_set_state,
            &OC738_PREV_REPLAY_SET_STATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002702F8),
            oc738_fake_replay_seek,
            &OC738_PREV_REPLAY_SEEK,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002703F0),
            oc738_fake_replay_step,
            &OC738_PREV_REPLAY_STEP,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026EF30),
            oc738_fake_replay_instant_cams,
            &OC738_PREV_REPLAY_INSTANT_CAMS,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026EE68),
            oc738_fake_replay_cams,
            &OC738_PREV_REPLAY_CAMS,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            oc738_fake_audio_instance,
            &OC738_PREV_AUDIO_INSTANCE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028F200),
            oc738_fake_audio_replay_begin,
            &OC738_PREV_AUDIO_REPLAY_BEGIN,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00278E50),
            oc738_fake_list_add_choice,
            &OC738_PREV_LIST_ADD_CHOICE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00278F38),
            oc738_fake_list_prepare,
            &OC738_PREV_LIST_PREPARE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00278F68),
            oc738_fake_list_start,
            &OC738_PREV_LIST_START,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF748),
            oc738_fake_async_load_at,
            &OC738_PREV_ASYNC_LOAD_AT,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF690),
            oc738_fake_async_load,
            &OC738_PREV_ASYNC_LOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00158910),
            oc738_fake_medal,
            &OC738_PREV_MEDAL,
        );
    }

    /// A scrambled machine with the fakes on and the gp of the game.
    pub(crate) fn oc738_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC738_CTRL, OC738_MAGIC);
        r
    }
}

//! The callees of the buddy functions, for [`crate::row_fakes`].

use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
use crate::difftest::GAME_GP;
use crate::row_fakes::{self, active, answer, callees, heap, on_stack, stand_in, Look, INSIDE};
use crate::ssx3_ee;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::Cpu;
use Look::*;

pub(crate) use crate::row_fakes::*;

const OWN_NAME: u32 = LOBBY + 0x400;
const EVENTS: u32 = LOBBY + 0x500;
const EVENT_NODE: u32 = LOBBY + 0x600;

/// Targets for virtual calls: addresses without a function, which need a whole word.
pub(crate) const HOOK: u32 = 0x0100_0000 + fakes::FAKE;
pub(crate) const CALLBACK: u32 = HOOK + 0x10;

const CONNECT: u32 = 0x003f_08e8;

// Each fake with the number of argument registers that the real function reads and the memory it
// reads through them. Each stand-in with whether it stores a field. What the strings free stays: a
// run never fills their memory.
callees! {
    suite "buddy";
    fakes {
        fake_get_language s06 f_00259198__generated OVERRIDE_00259198 0x0025_9198 0 [];
        fake_mem_alloc s06 f_002591e8__generated OVERRIDE_002591E8 0x0025_91e8 1 [];
        fake_mem_free s06 f_00259210__generated OVERRIDE_00259210 0x0025_9210 1 [];
        fake_create_api s06 f_002614e8__generated OVERRIDE_002614E8 0x0026_14e8 2 [Text(1)];
        fake_add_message s06 f_00261cd0__generated OVERRIDE_00261CD0 0x0026_1cd0 4 [Text(1), Text(2), Text(3)];
        fake_count_permanent s07 f_00262280__generated OVERRIDE_00262280 0x0026_2280 1 [];
        fake_count_temporary s07 f_002622f0__generated OVERRIDE_002622F0 0x0026_22f0 1 [];
        fake_is_buddy s07 f_00262360__generated OVERRIDE_00262360 0x0026_2360 2 [Text(1)];
        fake_is_blocked s07 f_002623b0__generated OVERRIDE_002623B0 0x0026_23b0 2 [Text(1)];
        fake_is_blocked_at s07 f_002623e0__generated OVERRIDE_002623E0 0x0026_23e0 2 [];
        fake_is_temp_at s07 f_00262400__generated OVERRIDE_00262400 0x0026_2400 2 [];
        fake_is_temp s07 f_00262438__generated OVERRIDE_00262438 0x0026_2438 2 [Text(1)];
        fake_find_entry s07 f_00262468__generated OVERRIDE_00262468 0x0026_2468 2 [Text(1)];
        fake_roster_count s07 f_00262598__generated OVERRIDE_00262598 0x0026_2598 1 [];
        fake_roster_entry s07 f_002625c8__generated OVERRIDE_002625C8 0x0026_25c8 2 [];
        fake_map_state s07 f_002628c0__generated OVERRIDE_002628C0 0x0026_28c0 2 [];
        fake_count_messages s07 f_00262a08__generated OVERRIDE_00262A08 0x0026_2a08 2 [Text(1)];
        fake_remove_temp s07 f_00262ec0__generated OVERRIDE_00262EC0 0x0026_2ec0 2 [];
        fake_remove_challenger s07 f_00263018__generated OVERRIDE_00263018 0x0026_3018 2 [Text(1)];
        fake_has_challenger s07 f_00263128__generated OVERRIDE_00263128 0x0026_3128 2 [Text(1)];
        fake_delete_message s07 f_002635a8__generated OVERRIDE_002635A8 0x0026_35a8 2 [];
        fake_get_message s07 f_00263630__generated OVERRIDE_00263630 0x0026_3630 2 [];
        fake_insert_message s07 f_00267128__generated OVERRIDE_00267128 0x0026_7128 3 [Bytes(2, 4)];
        fake_insert_challenger s07 f_002672c8__generated OVERRIDE_002672C8 0x0026_72c8 3 [Bytes(2, 4)];
        fake_alloc s10 f_00317d70__generated OVERRIDE_00317D70 0x0031_7d70 4 [];
        fake_list_create s14 f_003ee1e8__generated OVERRIDE_003EE1E8 0x003e_e1e8 3 [];
        fake_list_add s14 f_003ee320__generated OVERRIDE_003EE320 0x003e_e320 2 [];
        fake_list_data s14 f_003ee468__generated OVERRIDE_003EE468 0x003e_e468 2 [];
        fake_list_remove s14 f_003ee480__generated OVERRIDE_003EE480 0x003e_e480 2 [];
        fake_list_dirty s14 f_003ee600__generated OVERRIDE_003EE600 0x003e_e600 2 [];
        fake_hash_create s14 f_003ee778__generated OVERRIDE_003EE778 0x003e_e778 2 [];
        fake_hash_add s14 f_003eeb30__generated OVERRIDE_003EEB30 0x003e_eb30 3 [Text(1)];
        fake_hash_find s14 f_003eec88__generated OVERRIDE_003EEC88 0x003e_ec88 2 [Text(1)];
        fake_hash_delete s14 f_003eed08__generated OVERRIDE_003EED08 0x003e_ed08 2 [Text(1)];
        fake_lookup_product s14 f_003efe20__generated OVERRIDE_003EFE20 0x003e_fe20 6 [Bytes(2, 2)];
        fake_get_date s14 f_003edb08__generated OVERRIDE_003EDB08 0x003e_db08 2 [];
        fake_send_packet s14 f_003f00d8__generated OVERRIDE_003F00D8 0x003f_00d8 3 [Text(2)];
        fake_set_state s14 f_003f0610__generated OVERRIDE_003F0610 0x003f_0610 2 [];
        fake_set_pending s14 f_003f0658__generated OVERRIDE_003F0658 0x003f_0658 5 [];
        fake_config s14 f_003f0818__generated OVERRIDE_003F0818 0x003f_0818 5 [Text(1)];
        fake_connect s14 f_003f08e8__generated OVERRIDE_003F08E8 0x003f_08e8 8 [Text(1), MovedText(4), MovedText(5)];
        fake_disconnect s14 f_003f0b50__generated OVERRIDE_003F0B50 0x003f_0b50 1 [];
        fake_add s14 f_003f0e38__generated OVERRIDE_003F0E38 0x003f_0e38 5 [Bytes(1, 0xb8)];
        fake_clear_presence s14 f_003f1538__generated OVERRIDE_003F1538 0x003f_1538 1 [];
        fake_presence_text s14 f_003f1548__generated OVERRIDE_003F1548 0x003f_1548 2 [Text(1)];
        fake_presence_field s14 f_003f1578__generated OVERRIDE_003F1578 0x003f_1578 3 [];
        fake_set_presence s14 f_003f15c8__generated OVERRIDE_003F15C8 0x003f_15c8 4 [Text(1)];
        fake_send s14 f_003f16d8__generated OVERRIDE_003F16D8 0x003f_16d8 5 [Text(1)];
        fake_socket_lookup s14 f_003f3a98__generated OVERRIDE_003F3A98 0x003f_3a98 2 [Text(0)];
        fake_tick s14 f_003f5d88__generated OVERRIDE_003F5D88 0x003f_5d88 1 [];
        fake_compare_names s15 f_0041aa88__generated OVERRIDE_0041AA88 0x0041_aa88 2 [Text(0), Text(1)];
    }
    stand_ins {
        real_find s14 f_003eb6d8__generated OVERRIDE_003EB6D8 0x003e_b6d8 false;
        real_delete s14 f_003eb918__generated OVERRIDE_003EB918 0x003e_b918 false;
        real_copy_field s14 f_003ebb60__generated OVERRIDE_003EBB60 0x003e_bb60 false;
        real_set_number s14 f_003ebe40__generated OVERRIDE_003EBE40 0x003e_be40 true;
        real_get_token s14 f_003ed070__generated OVERRIDE_003ED070 0x003e_d070 false;
        real_get_string s14 f_003ed378__generated OVERRIDE_003ED378 0x003e_d378 false;
        real_set_escaped s06 f_00259288__generated OVERRIDE_00259288 0x0025_9288 true;
        real_get_unescaped s06 f_00259310__generated OVERRIDE_00259310 0x0025_9310 false;
        real_calendar s14 f_003eaeb8__generated OVERRIDE_003EAEB8 0x003e_aeb8 false;
        real_string_append s10 f_00318910__generated OVERRIDE_00318910 0x0031_8910 false;
        real_string_drop s10 f_00318260__generated OVERRIDE_00318260 0x0031_8260 false;
        real_strcat s15 f_004162d0__generated OVERRIDE_004162D0 0x0041_62d0 false;
        real_strchr s15 f_00416404__generated OVERRIDE_00416404 0x0041_6404 false;
        real_strcmp s15 f_004165a8__generated OVERRIDE_004165A8 0x0041_65a8 false;
        real_strcpy s15 f_004166f4__generated OVERRIDE_004166F4 0x0041_66f4 false;
        real_strlen s15 f_00416810__generated OVERRIDE_00416810 0x0041_6810 false;
        real_strncpy s15 f_00416ce0__generated OVERRIDE_00416CE0 0x0041_6ce0 false;
        real_sprintf s15 f_00417828__generated OVERRIDE_00417828 0x0041_7828 false;
        real_vsprintf s15 f_004186c8__generated OVERRIDE_004186C8 0x0041_86c8 false;
    }
    frees {
        free_delete s10 f_00317e50__generated OVERRIDE_00317E50 0x0031_7e50;
        free_memory s10 f_00317e98__generated OVERRIDE_00317E98 0x0031_7e98;
    }
    either {
        either_set_token s14 f_003ec0f8__generated OVERRIDE_003EC0F8 0x003e_c0f8 4 [Text(2)];
        either_set_string s14 f_003ec180__generated OVERRIDE_003EC180 0x003e_c180 4 [Text(2), Text(3)];
        either_string_new s10 f_003182d8__generated OVERRIDE_003182D8 0x0031_82d8 2 [Text(1)];
        either_string_assign s10 f_003184e8__generated OVERRIDE_003184E8 0x0031_84e8 2 [Text(1)];
    }
    producers {
        value_add_entry s07 f_002620d8__generated OVERRIDE_002620D8 0x0026_20d8;
        value_get_date_fields s14 f_003edd70__generated OVERRIDE_003EDD70 0x003e_dd70;
    }
}

static SUITE: Suite = Suite {
    name: "buddy",
    arm,
    // The debug hook's text, and the message callback's record.
    virtuals: &[(HOOK, 2, &[Text(1)]), (CALLBACK, 3, &[TextAt(1, 0xc)])],
    always_answer: false,
    produces: |call| PRODUCERS.contains(&(call[0] as u32)),
    // The loops of the string, token and number writers, which the typed side also runs. It does
    // not run those of the raw store below them, so it makes no event checks there.
    silent: &[0x003e_be40..0x003e_c920],
    lent_below: &[CONNECT],
    prepare,
};

fn prepare(c: &mut Cpu, script: &mut Script) {
    c.bus.write32(GAME_GP - 0xc8, LOBBY);
    c.bus.write32(LOBBY + 0x80, OWN_NAME);
    put_text(c, OWN_NAME, b"me");
    // An event list with one event.
    c.bus.write32(LOBBY + 0xf0, EVENTS);
    c.bus.write32(EVENTS + 4, EVENTS + 0x10);
    script.always(ALLOC, sx(EVENT_NODE));
}

pub(crate) fn check(row: Row) {
    row_fakes::check(&SUITE, row);
}

pub(crate) fn alone(row: Row, seed: u32) -> (Outcome, Box<Cpu>) {
    row_fakes::alone(&SUITE, row, seed)
}

//! The callees of the updates of the lobby and the buddy client and of the functions that send for
//! the lobby, for [`crate::row_fakes`].

use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
use crate::row_fakes::{self, active, answer, callees, heap, stand_in, Look};
use crate::ssx3_ee;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::Cpu;
use Look::*;

pub(crate) use crate::buddyapi_4::tag;
pub(crate) use crate::row_fakes::*;

pub(crate) const MEM_ALLOC: u32 = 0x0025_91e8;
pub(crate) const MEM_FREE: u32 = 0x0025_9210;
pub(crate) const CLEAR: u32 = 0x0041_6210;
pub(crate) const COMPARE_NAMES: u32 = 0x0041_aa88;
pub(crate) const TICK: u32 = 0x003f_5d88;
pub(crate) const CONNECT: u32 = 0x003f_5638;
pub(crate) const UNCONNECT: u32 = 0x003f_5738;
pub(crate) const STATUS: u32 = 0x003f_57c8;
pub(crate) const NOP: u32 = 0x003f_5908;
pub(crate) const SEND: u32 = 0x003f_5910;
pub(crate) const PEEK: u32 = 0x003f_5a70;
pub(crate) const RECEIVE: u32 = 0x003f_5c38;
pub(crate) const PING_REQUEST: u32 = 0x003e_7450;
pub(crate) const PING_RESPONSE: u32 = 0x003e_7500;
pub(crate) const PRINT: u32 = 0x003e_76a8;
pub(crate) const ADD_REQUEST: u32 = 0x003e_7718;
pub(crate) const POP_REQUEST: u32 = 0x003e_77f0;
pub(crate) const POP_PING: u32 = 0x003e_7918;
pub(crate) const FLUSH: u32 = 0x003e_7ac0;
pub(crate) const SORT_LISTS: u32 = 0x003e_7ba0;
pub(crate) const PROCESS_PINGS: u32 = 0x003e_7c40;
pub(crate) const RESET_PING: u32 = 0x003e_7f58;
pub(crate) const TERMINATE: u32 = 0x003e_7f70;
pub(crate) const PING_SERVER: u32 = 0x003e_9590;
pub(crate) const LIST_ADD: u32 = 0x003e_e320;
pub(crate) const LIST_DATA: u32 = 0x003e_e468;
pub(crate) const LIST_REMOVE: u32 = 0x003e_e480;
pub(crate) const LIST_VISIBLE: u32 = 0x003e_e558;
pub(crate) const LIST_AT: u32 = 0x003e_e560;
pub(crate) const LIST_SORT: u32 = 0x003e_e620;
pub(crate) const HASH_POP: u32 = 0x003e_e9a0;
pub(crate) const HASH_ADD_NAME: u32 = 0x003e_eb30;
pub(crate) const HASH_FIND_NAME: u32 = 0x003e_ec88;
pub(crate) const HASH_DELETE_NAME: u32 = 0x003e_ed08;
pub(crate) const HASH_ADD: u32 = 0x003e_eda0;
pub(crate) const HASH_FIND: u32 = 0x003e_eee8;
pub(crate) const HASH_DELETE: u32 = 0x003e_ef40;
pub(crate) const BUDDY_PRINT: u32 = 0x003e_fed0;
pub(crate) const BUDDY_SEND: u32 = 0x003f_00d8;
pub(crate) const BUDDY_DISPATCH: u32 = 0x003f_0198;
pub(crate) const BUDDY_PRESENCE: u32 = 0x003f_02d0;
pub(crate) const BUDDY_SEND_PRESENCE: u32 = 0x003f_0568;
pub(crate) const BUDDY_SET_STATE: u32 = 0x003f_0610;

/// Targets for calls through pointers: addresses without a function.
const HOOKS: u32 = 0x0100_0000 + fakes::FAKE;
/// Callbacks that get an event. The first is for callers that go on without its result.
pub(crate) const CALLBACK: u32 = HOOKS;
pub(crate) const PACKET_CALLBACK: u32 = HOOKS + 0x10;
pub(crate) const TYPE_CALLBACK: u32 = HOOKS + 0x20;
pub(crate) const ROSTER_CALLBACK: u32 = HOOKS + 0x30;
/// One at an address whose lower half is 0.
pub(crate) const EVEN_CALLBACK: u32 = 0x0102_0000;
/// The functions of a lookup.
pub(crate) const LOOKUP_DONE: u32 = HOOKS + 0x40;
pub(crate) const LOOKUP_FREE: u32 = HOOKS + 0x50;

/// Where [`MEM_ALLOC`] puts what it gives out.
pub(crate) const NEW: u32 = OTHER;

const EVENT: &[Look] = &[Dropped, Bytes(1, 0x10), TextAt(1, 0xc)];

callees! {
    suite "lobby";
    fakes {
        fake_mem_alloc s06 f_002591e8__generated OVERRIDE_002591E8 0x0025_91e8 1 [Answers];
        fake_mem_free s06 f_00259210__generated OVERRIDE_00259210 0x0025_9210 1 [Dropped];
        fake_ping_request s14 f_003e7450__generated OVERRIDE_003E7450 0x003e_7450 4 [Dropped, Bytes(2, 0x100)];
        fake_ping_response s14 f_003e7500__generated OVERRIDE_003E7500 0x003e_7500 4 [Answers, Bytes(2, 4)];
        fake_print s14 f_003e76a8__generated OVERRIDE_003E76A8 0x003e_76a8 4 [Dropped, Text(1)];
        fake_add_request s14 f_003e7718__generated OVERRIDE_003E7718 0x003e_7718 4 [Answers];
        fake_pop_request s14 f_003e77f0__generated OVERRIDE_003E77F0 0x003e_77f0 3 [Dropped];
        fake_pop_ping s14 f_003e7918__generated OVERRIDE_003E7918 0x003e_7918 5 [Answers, Text(2)];
        fake_flush s14 f_003e7ac0__generated OVERRIDE_003E7AC0 0x003e_7ac0 1 [Dropped];
        fake_room_count s14 f_003e7b00__generated OVERRIDE_003E7B00 0x003e_7b00 3 [Dropped];
        fake_sort_lists s14 f_003e7ba0__generated OVERRIDE_003E7BA0 0x003e_7ba0 1 [Dropped];
        fake_process_pings s14 f_003e7c40__generated OVERRIDE_003E7C40 0x003e_7c40 1 [Dropped];
        fake_reset_ping s14 f_003e7f58__generated OVERRIDE_003E7F58 0x003e_7f58 1 [Dropped];
        fake_terminate s14 f_003e7f70__generated OVERRIDE_003E7F70 0x003e_7f70 3 [Dropped];
        fake_ping_server s14 f_003e9590__generated OVERRIDE_003E9590 0x003e_9590 1 [Dropped];
        fake_list_add s14 f_003ee320__generated OVERRIDE_003EE320 0x003e_e320 2 [Answers];
        fake_list_update s14 f_003ee3e0__generated OVERRIDE_003EE3E0 0x003e_e3e0 3 [Dropped, Bytes(2, 0x68)];
        fake_list_data s14 f_003ee468__generated OVERRIDE_003EE468 0x003e_e468 2 [Answers];
        fake_list_remove s14 f_003ee480__generated OVERRIDE_003EE480 0x003e_e480 2 [Answers];
        fake_list_visible s14 f_003ee558__generated OVERRIDE_003EE558 0x003e_e558 1 [Answers];
        fake_list_at s14 f_003ee560__generated OVERRIDE_003EE560 0x003e_e560 2 [Answers];
        fake_list_dirty s14 f_003ee600__generated OVERRIDE_003EE600 0x003e_e600 2 [Dropped];
        fake_list_sort s14 f_003ee620__generated OVERRIDE_003EE620 0x003e_e620 1 [Answers];
        fake_hash_pop s14 f_003ee9a0__generated OVERRIDE_003EE9A0 0x003e_e9a0 1 [Answers];
        fake_hash_add_name s14 f_003eeb30__generated OVERRIDE_003EEB30 0x003e_eb30 3 [Dropped, Text(1)];
        fake_hash_find_name s14 f_003eec88__generated OVERRIDE_003EEC88 0x003e_ec88 2 [Answers, Text(1)];
        fake_hash_delete_name s14 f_003eed08__generated OVERRIDE_003EED08 0x003e_ed08 2 [Answers, Text(1)];
        fake_hash_add s14 f_003eeda0__generated OVERRIDE_003EEDA0 0x003e_eda0 3 [Dropped];
        fake_hash_find s14 f_003eeee8__generated OVERRIDE_003EEEE8 0x003e_eee8 2 [Answers];
        fake_hash_delete s14 f_003eef40__generated OVERRIDE_003EEF40 0x003e_ef40 2 [Dropped];
        fake_buddy_print s14 f_003efed0__generated OVERRIDE_003EFED0 0x003e_fed0 7 [Dropped, Text(1)];
        fake_buddy_show_packet s14 f_003eff40__generated OVERRIDE_003EFF40 0x003e_ff40 3 [Dropped, Text(1), Bytes(2, 0x10)];
        fake_buddy_send s14 f_003f00d8__generated OVERRIDE_003F00D8 0x003f_00d8 3 [Dropped, Text(2)];
        fake_buddy_dispatch s14 f_003f0198__generated OVERRIDE_003F0198 0x003f_0198 2 [Dropped, Bytes(1, 0x10)];
        fake_buddy_presence s14 f_003f02d0__generated OVERRIDE_003F02D0 0x003f_02d0 3 [Dropped, Bytes(1, 0x10)];
        fake_buddy_send_presence s14 f_003f0568__generated OVERRIDE_003F0568 0x003f_0568 1 [Dropped];
        fake_buddy_set_state s14 f_003f0610__generated OVERRIDE_003F0610 0x003f_0610 2 [Dropped];
        fake_buddy_disconnect s14 f_003f0b50__generated OVERRIDE_003F0B50 0x003f_0b50 1 [Dropped];
        fake_connect s14 f_003f5638__generated OVERRIDE_003F5638 0x003f_5638 3 [Dropped];
        fake_unconnect s14 f_003f5738__generated OVERRIDE_003F5738 0x003f_5738 1 [Dropped];
        fake_status s14 f_003f57c8__generated OVERRIDE_003F57C8 0x003f_57c8 2 [Answers];
        fake_nop s14 f_003f5908__generated OVERRIDE_003F5908 0x003f_5908 1 [Dropped];
        fake_peek s14 f_003f5a70__generated OVERRIDE_003F5A70 0x003f_5a70 4 [Answers];
        fake_receive s14 f_003f5c38__generated OVERRIDE_003F5C38 0x003f_5c38 5 [Dropped];
        fake_tick s14 f_003f5d88__generated OVERRIDE_003F5D88 0x003f_5d88 1 [Answers];
        fake_clear s15 f_00416210__generated OVERRIDE_00416210 0x0041_6210 3 [Dropped];
        fake_compare_names s15 f_0041aa88__generated OVERRIDE_0041AA88 0x0041_aa88 2 [Answers, Text(0), Text(1)];
    }
    stand_ins {
        real_find s14 f_003eb6d8__generated OVERRIDE_003EB6D8 0x003e_b6d8 false;
        real_copy_text s14 f_003ebb60__generated OVERRIDE_003EBB60 0x003e_bb60 false;
        real_set_number s14 f_003ebe40__generated OVERRIDE_003EBE40 0x003e_be40 true;
        real_set_address s14 f_003ebfc8__generated OVERRIDE_003EBFC8 0x003e_bfc8 true;
        real_set_string s14 f_003ec180__generated OVERRIDE_003EC180 0x003e_c180 true;
        real_set_binary s14 f_003ec300__generated OVERRIDE_003EC300 0x003e_c300 true;
        real_set_encoded s14 f_003ec6d0__generated OVERRIDE_003EC6D0 0x003e_c6d0 true;
        real_merge s14 f_003ecb00__generated OVERRIDE_003ECB00 0x003e_cb00 false;
        real_get_number s14 f_003ecf30__generated OVERRIDE_003ECF30 0x003e_cf30 false;
        real_get_flags s14 f_003ecfb0__generated OVERRIDE_003ECFB0 0x003e_cfb0 false;
        real_get_address s14 f_003ecff8__generated OVERRIDE_003ECFF8 0x003e_cff8 false;
        real_get_string s14 f_003ed378__generated OVERRIDE_003ED378 0x003e_d378 false;
        real_decode_hex s14 f_003ed578__generated OVERRIDE_003ED578 0x003e_d578 false;
        real_get_date s14 f_003edb08__generated OVERRIDE_003EDB08 0x003e_db08 false;
        real_now s14 f_003ef088__generated OVERRIDE_003EF088 0x003e_f088 false;
        real_strip s14 f_003f0150__generated OVERRIDE_003F0150 0x003f_0150 false;
        real_cipher_init s14 f_003f33b0__generated OVERRIDE_003F33B0 0x003f_33b0 false;
        real_encrypt s14 f_003f35d0__generated OVERRIDE_003F35D0 0x003f_35d0 false;
        real_memcmp s15 f_00415fc8__generated OVERRIDE_00415FC8 0x0041_5fc8 false;
        real_strchr s15 f_00416404__generated OVERRIDE_00416404 0x0041_6404 false;
        real_strcpy s15 f_004166f4__generated OVERRIDE_004166F4 0x0041_66f4 false;
        real_strlen s15 f_00416810__generated OVERRIDE_00416810 0x0041_6810 false;
        real_strncpy s15 f_00416ce0__generated OVERRIDE_00416CE0 0x0041_6ce0 false;
        real_sprintf s15 f_00417828__generated OVERRIDE_00417828 0x0041_7828 false;
    }
    frees {}
    either {}
    producers {}
}

/// `ProtoAriesSend`: a text without a size ends at its NUL.
fn fake_send(c: &mut Cpu) {
    if !active("lobby") {
        return fall_back(c, prev_cell(fake_send), ssx3_ee::s14::f_003f5910__generated);
    }
    let size = c.g[T0][0];
    let text = if (size as i64) < 0 {
        Text(3)
    } else {
        Bytes(3, size as u32)
    };
    answer(c, SEND, 5, &[Dropped, text]);
}

fn arm_all() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    arm();
    ONCE.call_once(|| {
        let slot = std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5910);
        hook(slot, fake_send, prev_cell(fake_send));
    });
}

static SUITE: Suite = Suite {
    name: "lobby",
    arm: arm_all,
    virtuals: &[
        (CALLBACK, 3, EVENT),
        (PACKET_CALLBACK, 3, EVENT),
        (EVEN_CALLBACK, 3, EVENT),
        (TYPE_CALLBACK, 3, &[Bytes(1, 0x10)]),
        (ROSTER_CALLBACK, 3, &[Bytes(1, 0x10)]),
        (LOOKUP_DONE, 1, &[]),
        (LOOKUP_FREE, 1, &[]),
    ],
    always_answer: false,
    produces: |call| PRODUCERS.contains(&(call[0] as u32)),
    // The loops of the raw store, which the typed side does not have, and of the field writers.
    silent: &[0x003e_b1e0..0x003e_b6d8, 0x003e_be40..0x003e_c920],
    lent_below: &[],
    prepare,
};

fn prepare(_: &mut Cpu, script: &mut Script) {
    script.always(MEM_ALLOC, sx(NEW));
    script.effect(CLEAR, |c, _| {
        let [at, value, size] = [A0, A1, A2].map(|r| c.g[r][0] as u32);
        (at..at + size).for_each(|at| c.bus.write8(at, value as u8));
    });
}

pub(crate) fn check(row: Row) {
    row_fakes::check(&SUITE, row);
}

pub(crate) fn alone(row: Row, seed: u32) -> (Outcome, Box<Cpu>) {
    row_fakes::alone(&SUITE, row, seed)
}

// --- Fixtures. ---------------------------------------------------------------------------------

/// Words of an object, as offset and value.
pub(crate) fn put(c: &mut Cpu, object: u32, words: &[(u32, u32)]) {
    for (offset, word) in words {
        c.bus.write32(object + offset, *word);
    }
}

/// `text` with its fields apart: a space outside quotes becomes the tab that ends a field.
pub(crate) fn fields(text: &[u8]) -> Vec<u8> {
    let mut quoted = false;
    let mut field = |&byte: &u8| {
        quoted ^= byte == b'"';
        if byte == b' ' && !quoted {
            b'\t'
        } else {
            byte
        }
    };
    text.iter().map(&mut field).collect()
}

pub(crate) type Packet<'a> = (&'a [u8; 4], u32, &'a [u8]);

/// The kind and the code of a connection that stands.
pub(crate) const CONNECTED: &[u8; 4] = &[0xff; 4];

/// The connection has these packets, and then none.
pub(crate) fn packets(c: &mut Cpu, script: &mut Script, packets: &[Packet]) {
    let words: Vec<_> = (0..)
        .zip(packets)
        .map(|(slot, (kind, code, body))| [tag(kind), *code, text(c, slot, &fields(body))])
        .collect();
    let mut sizes: Vec<_> = packets
        .iter()
        .map(|packet| match packet.2.len() as u64 {
            0 => 0,
            text => text + 1,
        })
        .collect();
    sizes.push(u64::MAX);
    script.answers(PEEK, &sizes);
    script.effect(PEEK, move |c, time| {
        if let Some(words) = words.get(time as usize) {
            for (word, r) in words.iter().zip([A1, A2, A3]) {
                let at = c.g[r][0] as u32;
                c.bus.write32(at, *word);
            }
        }
    });
}

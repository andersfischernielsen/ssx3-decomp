//! The callees of the game link, the pinger, the connection and the lobby's helpers, for
//! [`crate::row_fakes`].

use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
use crate::row_fakes::{self, active, answer, callees, heap, stand_in, Look};
use crate::ssx3_ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use Look::*;

pub(crate) use crate::row_fakes::*;

pub(crate) const BLOCK_ALLOC: u32 = 0x0025_6bb0;
pub(crate) const BLOCK_FREE: u32 = 0x0025_6bd8;
pub(crate) const CLEAR: u32 = 0x0041_6210;
pub(crate) const SYNC: u32 = 0x003f_4e80;
pub(crate) const TICK: u32 = 0x003f_4de8;
pub(crate) const STATUS: u32 = 0x003f_3cc0;
pub(crate) const IS_STARTED: u32 = 0x003f_5470;
pub(crate) const STARTUP: u32 = 0x003f_5000;
pub(crate) const INIT_IOP: u32 = 0x003f_4d68;
pub(crate) const SEND: u32 = 0x003f_4c68;
pub(crate) const LIST_UPDATE: u32 = 0x003e_e3e0;
pub(crate) const ROOM_DATA: u32 = 0x003e_e468;
pub(crate) const ROOM_KEY: u32 = 0x003e_eee8;

/// Targets for calls through pointers: addresses without a function.
pub(crate) const HOOK: u32 = 0x0100_0000 + fakes::FAKE;
pub(crate) const COMPARE: u32 = HOOK + 0x10;

/// The table of clients that requests look their module and function up in.
const CLIENTS: u32 = LOBBY + 0x100;
const CLIENTS_BEGIN: u32 = 0x0051_f0c0 + 0x4d88;
const CLIENTS_END: u32 = CLIENTS_BEGIN + 4;

callees! {
    suite "net";
    fakes {
        fake_block_alloc s06 f_00256bb0__generated OVERRIDE_00256BB0 0x0025_6bb0 1 [Answers];
        fake_block_free s06 f_00256bd8__generated OVERRIDE_00256BD8 0x0025_6bd8 1 [];
        fake_list_update s14 f_003ee3e0__generated OVERRIDE_003EE3E0 0x003e_e3e0 3 [Dropped, Bytes(2, 0x20)];
        fake_list_data s14 f_003ee468__generated OVERRIDE_003EE468 0x003e_e468 2 [];
        fake_hash_find s14 f_003eeee8__generated OVERRIDE_003EEEE8 0x003e_eee8 2 [];
        fake_status s14 f_003f3cc0__generated OVERRIDE_003F3CC0 0x003f_3cc0 3 [Answers];
        fake_init_iop s14 f_003f4d68__generated OVERRIDE_003F4D68 0x003f_4d68 0 [Dropped];
        fake_tick s14 f_003f4de8__generated OVERRIDE_003F4DE8 0x003f_4de8 0 [Answers];
        fake_sync s14 f_003f4e80__generated OVERRIDE_003F4E80 0x003f_4e80 2 [Dropped];
        fake_startup s14 f_003f5000__generated OVERRIDE_003F5000 0x003f_5000 1 [Dropped];
        fake_is_started s14 f_003f5470__generated OVERRIDE_003F5470 0x003f_5470 0 [Answers];
        fake_clear s15 f_00416210__generated OVERRIDE_00416210 0x0041_6210 3 [Answers];
    }
    stand_ins {
        real_peek s14 f_003e6a70__generated OVERRIDE_003E6A70 0x003e_6a70 false;
        real_calendar s14 f_003eaeb8__generated OVERRIDE_003EAEB8 0x003e_aeb8 false;
        real_hex_range s14 f_003efcd8__generated OVERRIDE_003EFCD8 0x003e_fcd8 false;
        real_digest_init s14 f_003f30f0__generated OVERRIDE_003F30F0 0x003f_30f0 false;
        real_digest_update s14 f_003f3128__generated OVERRIDE_003F3128 0x003f_3128 false;
        real_digest_final s14 f_003f31f8__generated OVERRIDE_003F31F8 0x003f_31f8 false;
        real_cipher_init s14 f_003f33b0__generated OVERRIDE_003F33B0 0x003f_33b0 false;
        real_cipher_apply s14 f_003f3530__generated OVERRIDE_003F3530 0x003f_3530 false;
        real_find_client s14 f_003f4c98__generated OVERRIDE_003F4C98 0x003f_4c98 true;
        real_receive s14 f_003f4ea0__generated OVERRIDE_003F4EA0 0x003f_4ea0 false;
        real_memcpy s15 f_0041605c__generated OVERRIDE_0041605C 0x0041_605c false;
        real_sprintf s15 f_00417828__generated OVERRIDE_00417828 0x0041_7828 false;
        real_vsprintf s15 f_004186c8__generated OVERRIDE_004186C8 0x0041_86c8 false;
    }
    frees {}
    either {}
    producers {}
}

/// `DirtyRpc_Call`: it copies the record and the input before it returns or writes an answer.
fn fake_send(c: &mut Cpu) {
    if !active("net") {
        return fall_back(c, prev_cell(fake_send), ssx3_ee::s14::f_003f4c68__generated);
    }
    let size = c.g[T1][0];
    let input = if (size as i64) < 0 {
        Text(4)
    } else {
        Bytes(4, size as u32)
    };
    let looks = [Answers, Stack(0), Stack(8), Bytes(0, 0x10), input];
    answer(c, SEND, 8, &looks);
}

/// The allocations of a big sort. It writes up to 8 bytes past its list of runs.
fn sort_alloc(c: &mut Cpu) {
    if !active("net") {
        return fall_back(
            c,
            prev_cell(sort_alloc),
            ssx3_ee::s06::f_002591e8__generated,
        );
    }
    c.g[A0][0] += 8;
    let body: GuestFn = |c| assert!(heap(c));
    stand_in(c, body, true);
}

fn sort_free(c: &mut Cpu) {
    if !active("net") {
        return fall_back(c, prev_cell(sort_free), ssx3_ee::s06::f_00259210__generated);
    }
    stand_in(c, |c| c.pc = c.g[RA][0] as u32, true);
}

fn arm_all() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    arm();
    ONCE.call_once(|| {
        use std::ptr::addr_of_mut;
        let slot = addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C68);
        hook(slot, fake_send, prev_cell(fake_send));
        let slot = addr_of_mut!(ssx3_ee::s06::OVERRIDE_002591E8);
        hook(slot, sort_alloc, prev_cell(sort_alloc));
        let slot = addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259210);
        hook(slot, sort_free, prev_cell(sort_free));
    });
}

static SUITE: Suite = Suite {
    name: "net",
    arm: arm_all,
    // The debug hook, and the sort's comparator, which sees where the items are.
    virtuals: &[
        (HOOK, 2, &[Text(1)]),
        (COMPARE, 3, &[Answers, Bytes(1, 4), Bytes(2, 4)]),
    ],
    always_answer: false,
    produces: |call| PRODUCERS.contains(&(call[0] as u32)),
    silent: 0..0,
    lent_below: &[],
    prepare,
};

fn prepare(c: &mut Cpu, script: &mut Script) {
    let functions: [(&[u8; 4], &[&[u8; 4]]); 4] = [
        (b"gmlk", &[b"recv", b"crea"]),
        (
            b"gmut",
            &[b"loca", b"dest", b"conn", b"comp", b"advt", b"crea"],
        ),
        (b"ping", &[b"requ", b"dest", b"crea"]),
        (b"netw", &[b"stat", b"star", b"shut", b"list", b"crea"]),
    ];
    let mut at = CLIENTS;
    for (module, functions) in functions {
        for function in functions {
            let number = (at - CLIENTS) / 0x10;
            let tags = [module, *function].map(|tag| u32::from_be_bytes(*tag));
            let words = [number + 1, tags[0], tags[1], 0x0101_0101 * (number + 1)];
            for word in words {
                c.bus.write32(at, word);
                at += 4;
            }
        }
    }
    c.bus.write32(CLIENTS_BEGIN, CLIENTS);
    c.bus.write32(CLIENTS_END, at);
    script.effect(CLEAR, |c, _| {
        let [at, value, size] = [A0, A1, A2].map(|r| c.g[r][0] as u32);
        (at..at + size).for_each(|at| c.bus.write8(at, value as u8));
    });
}

/// A request finds no client then.
pub(crate) fn no_clients(c: &mut Cpu) {
    c.bus.write32(CLIENTS_END, CLIENTS);
}

/// Every request is answered with `word`, and fills the memory lent for its output.
pub(crate) fn answers(script: &mut Script, word: u32) {
    script.effect(SEND, move |c, _| {
        let at = c.bus.read32(c.g[SP][0] as u32 + 8);
        if at != 0 {
            c.bus.write32(at, word);
        }
        let [out, size] = [T2, T3].map(|r| c.g[r][0] as u32);
        for (byte, at) in (0xa1..=0xff).cycle().zip(out..out + size) {
            c.bus.write8(at, byte);
        }
    });
}

pub(crate) fn row(
    table: Table,
    (entry, old): (u32, GuestFn),
    seeds: u32,
    fixture: Fixture,
    exits: Exits,
) -> Row {
    Row {
        entry,
        old,
        table,
        seeds,
        fixture,
        exits,
    }
}

pub(crate) fn check(row: Row) {
    row_fakes::check(&SUITE, row);
}

pub(crate) fn check_answers(row: Row) {
    row_fakes::check_answers(&SUITE, row);
}

pub(crate) fn alone(row: Row, seed: u32) -> (Outcome, Box<Cpu>) {
    row_fakes::alone(&SUITE, row, seed)
}

//! The callees of the login functions and their card store, for [`crate::row_fakes`].

use crate::difftest::GAME_GP;
use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
use crate::row_fakes::{self, Look, active, answer, callees, heap, on_stack, stand_in};
use crate::ssx3_ee;
use Look::*;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;

pub(crate) use crate::row_fakes::*;

/// The shared objects: the card request, the card driver, the store, the login, the card object
/// and its table, and a checksum interface.
pub(crate) const REQUEST: u32 = OBJECT;
pub(crate) const DRIVER: u32 = OTHER;
pub(crate) const STORE: u32 = LOBBY;
pub(crate) const LOGIN: u32 = LOBBY + 0x200;
pub(crate) const CARD: u32 = LOBBY + 0x400;
const CARD_TABLE: u32 = LOBBY + 0x480;
pub(crate) const CHECKSUM: u32 = LOBBY + 0x580;
/// Free memory for a fixture.
pub(crate) const SPARE: u32 = LOBBY + 0x600;

/// Functions behind pointers: addresses without a function.
const POINTERS: u32 = 0x0100_0000 + fakes::FAKE;
/// The driver's function at each of its offsets.
pub(crate) const DRIVER_CALL: u32 = POINTERS + 0x100;
/// The login's function at each of its offsets.
pub(crate) const LOGIN_CALL: u32 = POINTERS + 0x200;
/// The card object's method at each offset in its table.
pub(crate) const CARD_CALL: u32 = POINTERS + 0x400;
pub(crate) const CHECKSUM_RESET: u32 = POINTERS + 0x500;
pub(crate) const CHECKSUM_UPDATE: u32 = POINTERS + 0x510;
pub(crate) const CHECKSUM_FINAL: u32 = POINTERS + 0x520;

pub(crate) const GET_ERROR: u32 = 0x003f_8710;
const FILE_PATHS: u32 = 0x003f_a818;
const HASH_DIRECTORY: u32 = 0x003f_bbe0;

// Each fake with the number of argument registers that the real function reads and the memory it
// reads through them.
callees! {
    suite "login";
    fakes {
        fake_load s07 f_00265d98__generated OVERRIDE_00265D98 0x0026_5d98 1 [];
        fake_update s07 f_00265e40__generated OVERRIDE_00265E40 0x0026_5e40 1 [];
        fake_create s07 f_00265e80__generated OVERRIDE_00265E80 0x0026_5e80 1 [];
        fake_delete s07 f_00265ec8__generated OVERRIDE_00265EC8 0x0026_5ec8 1 [];
        fake_finish s07 f_00265f00__generated OVERRIDE_00265F00 0x0026_5f00 1 [];
        fake_alloc s07 f_00266728__generated OVERRIDE_00266728 0x0026_6728 3 [];
        fake_request_delete s08 f_002c6ce0__generated OVERRIDE_002C6CE0 0x002c_6ce0 2 [Text(1)];
        fake_key_entry s14 f_003f65a0__generated OVERRIDE_003F65A0 0x003f_65a0 1 [];
        fake_clear_steps s14 f_003f7d98__generated OVERRIDE_003F7D98 0x003f_7d98 0 [];
        fake_login_poll s14 f_003f80e0__generated OVERRIDE_003F80E0 0x003f_80e0 1 [Bytes(0, 4)];
        fake_map_store_error s14 f_003f8178__generated OVERRIDE_003F8178 0x003f_8178 1 [];
        fake_next_device s14 f_003f85c0__generated OVERRIDE_003F85C0 0x003f_85c0 2 [];
        fake_set_error s14 f_003f86f0__generated OVERRIDE_003F86F0 0x003f_86f0 1 [];
        fake_get_error s14 f_003f8710__generated OVERRIDE_003F8710 0x003f_8710 0 [];
        fake_abort_at_flush s14 f_003f8720__generated OVERRIDE_003F8720 0x003f_8720 2 [];
        fake_abort_at_close s14 f_003f8768__generated OVERRIDE_003F8768 0x003f_8768 2 [];
        fake_abort_at_finish s14 f_003f87b0__generated OVERRIDE_003F87B0 0x003f_87b0 2 [];
        fake_file_state s14 f_003f95e8__generated OVERRIDE_003F95E8 0x003f_95e8 1 [];
        fake_seek s14 f_003f9c48__generated OVERRIDE_003F9C48 0x003f_9c48 3 [];
        fake_card_poll s14 f_003fa040__generated OVERRIDE_003FA040 0x003f_a040 2 [];
        fake_port_slot s14 f_003fa1d0__generated OVERRIDE_003FA1D0 0x003f_a1d0 2 [];
        fake_file_paths s14 f_003fa818__generated OVERRIDE_003FA818 0x003f_a818 4 [Text(3)];
        fake_checksum_iface s15 f_003fb5e8__generated OVERRIDE_003FB5E8 0x003f_b5e8 0 [];
        fake_map_card_error s15 f_003fb810__generated OVERRIDE_003FB810 0x003f_b810 1 [];
        fake_map_cipher_error s15 f_003fb828__generated OVERRIDE_003FB828 0x003f_b828 1 [];
        fake_map_hash_error s15 f_003fb840__generated OVERRIDE_003FB840 0x003f_b840 1 [];
        fake_alloc_size s15 f_003fb898__generated OVERRIDE_003FB898 0x003f_b898 2 [];
        fake_block_header s15 f_003fb910__generated OVERRIDE_003FB910 0x003f_b910 2 [];
        fake_write_sentinel s15 f_003fb9a0__generated OVERRIDE_003FB9A0 0x003f_b9a0 1 [];
        fake_find_record s15 f_003fba20__generated OVERRIDE_003FBA20 0x003f_ba20 2 [];
        fake_set_checksum s15 f_003fba78__generated OVERRIDE_003FBA78 0x003f_ba78 3 [Bytes(2, 4)];
        fake_add_record s15 f_003fbad0__generated OVERRIDE_003FBAD0 0x003f_bad0 3 [Bytes(2, 4)];
        fake_decrypt s15 f_003fbcd8__generated OVERRIDE_003FBCD8 0x003f_bcd8 2 [];
        fake_rewind s15 f_003fbdb8__generated OVERRIDE_003FBDB8 0x003f_bdb8 0 [];
        fake_read_header s15 f_003fbdf0__generated OVERRIDE_003FBDF0 0x003f_bdf0 0 [];
        fake_load_entry s15 f_003fbe40__generated OVERRIDE_003FBE40 0x003f_be40 0 [];
        fake_write_record s15 f_003fbed0__generated OVERRIDE_003FBED0 0x003f_bed0 0 [];
        fake_read_record s15 f_003fbf80__generated OVERRIDE_003FBF80 0x003f_bf80 0 [];
        fake_verify_record s15 f_003fbfe0__generated OVERRIDE_003FBFE0 0x003f_bfe0 0 [];
        fake_is_initialized s15 f_003fc0d8__generated OVERRIDE_003FC0D8 0x003f_c0d8 0 [];
        fake_store_poll s15 f_003fca40__generated OVERRIDE_003FCA40 0x003f_ca40 2 [Bytes(0, 4)];
        fake_set_icon_sys s15 f_003fcdc8__generated OVERRIDE_003FCDC8 0x003f_cdc8 1 [Bytes(0, 0x3d0)];
        fake_load_module s15 f_0042ba68__generated OVERRIDE_0042BA68 0x0042_ba68 3 [Text(0), Text(2)];
    }
    stand_ins {
        real_check_modifier s14 f_003f6700__generated OVERRIDE_003F6700 0x003f_6700 false;
        real_check_lock s14 f_003f67e0__generated OVERRIDE_003F67E0 0x003f_67e0 false;
        real_sjis s14 f_003fa380__generated OVERRIDE_003FA380 0x003f_a380 false;
        real_dir_path s14 f_003fa7a0__generated OVERRIDE_003FA7A0 0x003f_a7a0 false;
        real_checksum_final s15 f_003fb558__generated OVERRIDE_003FB558 0x003f_b558 false;
        real_alignment s15 f_003fb858__generated OVERRIDE_003FB858 0x003f_b858 false;
        real_record_header s15 f_003fb9d0__generated OVERRIDE_003FB9D0 0x003f_b9d0 false;
        real_strcat s15 f_004162d0__generated OVERRIDE_004162D0 0x0041_62d0 false;
        real_strcpy s15 f_004166f4__generated OVERRIDE_004166F4 0x0041_66f4 false;
        real_strlen s15 f_00416810__generated OVERRIDE_00416810 0x0041_6810 false;
    }
    frees {}
    either {
        either_memcmp s15 f_00415fc8__generated OVERRIDE_00415FC8 0x0041_5fc8 3 [Bytes(0, 4), Bytes(1, 4)];
        either_memset s15 f_00416210__generated OVERRIDE_00416210 0x0041_6210 3 [];
    }
    producers {
        value_key_char s14 f_003f65f8__generated OVERRIDE_003F65F8 0x003f_65f8;
        value_hash s15 f_003fbb50__generated OVERRIDE_003FBB50 0x003f_bb50;
    }
}

/// `SLoginStore_HashDirectory` with a result on the stack is a value form, any other a call.
fn hash_directory(c: &mut Cpu) {
    if active("login") && !on_stack(c.g[A0][0]) {
        return answer(c, HASH_DIRECTORY, 1, &[]);
    }
    fall_back(
        c,
        prev_cell(hash_directory),
        ssx3_ee::s15::f_003fbbe0__generated,
    );
}

// The installed key and hash producers are frameless. Use the original
// frames for the reference caller at the injected unwind sites.
fn key_char_frame(c: &mut Cpu) {
    let body = ssx3_ee::s14::f_003f65f8__generated;
    if active("login") && row_fakes::row().entry == 0x003f_6838 {
        body(c)
    } else {
        fall_back(c, prev_cell(key_char_frame), body)
    }
}

fn hash_frame(c: &mut Cpu) {
    let body = ssx3_ee::s15::f_003fbb50__generated;
    if active("login")
        && matches!(
            row_fakes::row().entry,
            0x003f_bbe0 | 0x003f_bfe0 | 0x003f_c548
        )
    {
        body(c)
    } else {
        fall_back(c, prev_cell(hash_frame), body)
    }
}

fn arm_all() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    arm();
    ONCE.call_once(|| {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FBB50),
            hash_frame,
            prev_cell(hash_frame),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F65F8),
            key_char_frame,
            prev_cell(key_char_frame),
        );
        let slot = std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FBBE0);
        hook(slot, hash_directory, prev_cell(hash_directory));
    });
}

fn produces(call: &[u64; 7]) -> bool {
    let target = call[0] as u32;
    PRODUCERS.contains(&target) || target == HASH_DIRECTORY && on_stack(call[1])
}

static SUITE: Suite = Suite {
    name: "login",
    arm: arm_all,
    virtuals: &[
        (DRIVER_CALL + 0x4, 2, &[Text(0), Dropped]),
        (DRIVER_CALL + 0x8, 1, &[Dropped]),
        (DRIVER_CALL + 0xc, 1, &[Dropped]),
        (DRIVER_CALL + 0x10, 1, &[Dropped]),
        (DRIVER_CALL + 0x14, 1, &[Dropped]),
        (DRIVER_CALL + 0x18, 4, &[Text(0), Text(1), Dropped]),
        (DRIVER_CALL + 0x1c, 1, &[Dropped]),
        (DRIVER_CALL + 0x20, 3, &[Text(0), Dropped]),
        (DRIVER_CALL + 0x24, 3, &[Text(0), Text(1), Dropped]),
        (DRIVER_CALL + 0x28, 2, &[Text(0), Dropped]),
        (DRIVER_CALL + 0x30, 3, &[Dropped]),
        (DRIVER_CALL + 0x38, 1, &[Dropped]),
        (DRIVER_CALL + 0x44, 1, &[Text(0), Dropped]),
        // The step's update, its callbacks for the end and for an error, the first step.
        (LOGIN_CALL + 0xdc, 1, &[]),
        (LOGIN_CALL + 0xe0, 2, &[Bytes(1, 4)]),
        (LOGIN_CALL + 0xe4, 2, &[Bytes(1, 4)]),
        (LOGIN_CALL + 0xe8, 2, &[Bytes(1, 4)]),
        // The step, its poll and what a failed step runs; then the commit and release callbacks.
        (LOGIN_CALL + 0xf0, 0, &[]),
        (LOGIN_CALL + 0xf4, 1, &[]),
        (LOGIN_CALL + 0xf8, 0, &[]),
        (LOGIN_CALL + 0xfc, 0, &[]),
        (LOGIN_CALL + 0x100, 0, &[]),
        (CARD_CALL + 0x18, 1, &[]),
        (CARD_CALL + 0x28, 2, &[]),
        (CARD_CALL + 0x40, 1, &[]),
        (CARD_CALL + 0x58, 1, &[]),
        (CHECKSUM_RESET, 0, &[]),
        (CHECKSUM_UPDATE, 2, &[]),
        (CHECKSUM_FINAL, 1, &[]),
    ],
    always_answer: true,
    produces,
    silent: &[],
    lent_below: &[],
    prepare,
};

fn prepare(c: &mut Cpu, script: &mut Script) {
    const STORE_CHECKSUM: u32 = 0x70;
    for (at, object) in [
        (0x2e8, CARD),
        (0x1ad4, LOGIN),
        (0x1ae8, REQUEST),
        (0x1aec, DRIVER),
        (0x2a30, STORE),
        (STORE + STORE_CHECKSUM - GAME_GP, CHECKSUM),
        (CARD - GAME_GP, CARD_TABLE),
        (CHECKSUM + 0xc - GAME_GP, CHECKSUM_RESET),
        (CHECKSUM + 0x10 - GAME_GP, CHECKSUM_UPDATE),
        (CHECKSUM + 0x14 - GAME_GP, CHECKSUM_FINAL),
    ] {
        c.bus.write32(GAME_GP.wrapping_add(at), object);
    }
    for (target, ..) in SUITE.virtuals {
        let at = match *target {
            DRIVER_CALL..LOGIN_CALL => DRIVER + (target - DRIVER_CALL),
            LOGIN_CALL..CARD_CALL => LOGIN + (target - LOGIN_CALL),
            CARD_CALL..CHECKSUM_RESET => CARD_TABLE + (target - CARD_CALL) + 4,
            _ => continue,
        };
        c.bus.write32(at, *target);
    }
    // The save's name, and the path that is made from it.
    put_text(c, REQUEST + 0x54, b"NETACCT");
    script.effect(FILE_PATHS, |c, _| {
        for path in [A0, A1].map(|r| c.g[r][0] as u32) {
            put_text(c, path, b"/BASLUS-20772NETACCT");
        }
    });
}

pub(crate) fn check(row: Row) {
    row_fakes::check(&SUITE, row);
}

pub(crate) fn alone(row: Row, seed: u32) -> (Outcome, Box<Cpu>) {
    row_fakes::alone(&SUITE, row, seed)
}

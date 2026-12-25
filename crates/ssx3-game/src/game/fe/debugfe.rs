//! `src/fe/debugfe.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;

use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::funcs::call_indirect;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_fe34,
        feui_input_direction_tail_73,
        "FEUIInput_IsDirection_tail73",
    ),
    (
        0x0017_fe3c,
        feui_input_direction_tail_74,
        "FEUIInput_IsDirection_tail74",
    ),
    (
        0x0017_fe44,
        feui_input_direction_tail_75,
        "FEUIInput_IsDirection_tail75",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Lobby menu.

// ---------------------------------------------------------------------------
// Front-end input (fe/feuiinput.cpp).

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// Menus.

// ---------------------------------------------------------------------------
// Lobby menu.

// ---------------------------------------------------------------------------
// Front-end menus and screens.

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// Lobby.

// --------------------------------------------------- FEUIInput_PollUsbKeyboard

/// `void FEUIInput_dtor(FEUIInput *self, int flags)` (0x1dd530): resets the
/// vtable (0x46dba8) at `+8`; with `flags & 1` deletes `self`
/// (`__builtin_delete`, 0x317e50).
pub fn fe_ui_input_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x47_0000;
        frame.save_ra(c, 0);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x2458));
        c.g[A1][0] &= 1;
        let keep = c.g[A1][0] == 0;
        Addr(r32(c, A0).wrapping_add(8)).sw(c, c.g[V0][0]);
        if !keep {
            c.cycles += 2;
            call_ptr(c, 0x0031_7e50, 0x001d_d554)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// Shared tail of the three `FEUIInput_IsDirection` labels (0x17fe34,
/// 0x17fe3c, 0x17fe44): each sets `a1` to its direction code and jumps to
/// the common exit at 0x17fe68 (a tail call, so no return address is set).
pub(crate) fn feui_input_direction_tail(c: &mut Cpu, direction: u64) {
    c.cycles += 2;
    c.g[A1][0] = direction;
    c.pc = 0x0017_fe68;
    call_indirect(c, 0x0017_fe68);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x73` (label 0x17fe34).
pub fn feui_input_direction_tail_73(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x73);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x74` (label 0x17fe3c).
pub fn feui_input_direction_tail_74(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x74);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x75` (label 0x17fe44).
pub fn feui_input_direction_tail_75(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x75);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x17fa60 DebugMenuModule_Enter.

    // ---------------------------------------------------------- lobby menu

    // ------------------------------------------------------------------
    // Front-end input.

    // ------------------------------------------------------------- keyboard

    // ------------------------------------------------------- menus / audio

    // ------------------------------------------------------------ lobby menu

    // ---------------------------------------------------------- lobby login

    // --------------------------------------------------------------- lobby

    use crate::difftest::elf_image;

    /// Gated fakes for the callees of `DebugMenu_Render`: with the gate word
    /// written they log the call like `fakes::fake_call`; otherwise they run
    /// the body they replaced.
    macro_rules! oc816_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC816_CTRL) != OC816_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
        };
    }

    oc816_fakes!();

    macro_rules! oc818_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC818_CTRL) != OC818_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc818_fake_call(c, $addr);
                }
            )*
        };
    }

    oc818_fakes!();

    // Fixture objects, in DATA+0x200000 and up (clear of the fakes' call log at
    // DATA+0x100000 and of the pointers the fakes return).

    /// Gated fake callees: logged like `fakes::fake_call` while the machine's
    /// gate word is set, the body they replaced otherwise.
    macro_rules! oc819_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC819_CTRL) != OC819_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
        };
    }

    oc819_fakes!();

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_21;

    driven!(lobby_menu_dtor_generated, ee::s02::f_0017d3b0__generated);

    driven!(
        lobby_menu_on_lobby_event_generated,
        ee::s02::f_0017d6f0__generated
    );

    // ---------------------------------------------------------- lobby login

    driven!(
        lobby_menu_update_state_generated,
        ee::s02::f_0017db18__generated
    );

    driven!(
        lobby_menu_start_net_race_generated,
        ee::s02::f_0017de70__generated
    );

    // --------------------------------------------------------------- lobby

    driven!(
        lobby_menu_init_delete_persona_page_generated,
        ee::s04::f_001dabd0__generated
    );

    driven!(
        lobby_menu_init_delete_persona_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_delete_persona_page_2
    );

    driven!(
        lobby_menu_init_select_persona_page_generated,
        ee::s04::f_001dacb8__generated
    );

    driven!(
        lobby_menu_init_select_persona_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_select_persona_page
    );

    driven!(
        lobby_menu_init_select_room_page_generated,
        ee::s04::f_001dae20__generated
    );

    driven!(
        lobby_menu_init_select_room_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_select_room_page_2
    );

    /// The delete/select pages run fixed-count drain loops (loop
    /// bounds are constants: 4 + 4 iterations); `check_events` drives
    /// real events through both heads. Same shared fixture.
    pub(crate) fn init_loop_fixture(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
    ) -> crate::difftest::events::Events {
        let mut r = base_machine_ctrl(c, seed, entry as u64);
        elf_image(c);
        install_fakes_3();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        clear_words(c, SELF, 0x710);
        let data = FIX + 0x3000;
        clear_words(c, data, 0x10);
        c.bus.write32(FAKE_CTRL, FAKE_MAGIC3);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = if seed / 2 % 2 == 0 { 0 } else { data } as u64;
        c.g[A2][0] = 0;
        c.g[RA][0] = SENTINEL_RA as u64;
        schedule(c, &mut r, seed, entry)
    }

    #[test]
    fn lobby_menu_init_delete_persona_page_events_match() {
        check_events(
            lobby_menu_init_delete_persona_page_generated,
            lobby_menu_init_delete_persona_page_hand,
            SEEDS_21,
            &|c, seed| init_loop_fixture(c, seed, 0x001d_abd0),
        );
    }

    #[test]
    fn lobby_menu_init_select_persona_page_events_match() {
        check_events(
            lobby_menu_init_select_persona_page_generated,
            lobby_menu_init_select_persona_page_hand,
            SEEDS_21,
            &|c, seed| init_loop_fixture(c, seed, 0x001d_acb8),
        );
    }

    #[test]
    fn lobby_menu_init_select_room_page_events_match() {
        check_events(
            lobby_menu_init_select_room_page_generated,
            lobby_menu_init_select_room_page_hand,
            SEEDS_21,
            &|c, seed| init_loop_fixture(c, seed, 0x001d_ae20),
        );
    }
    use crate::difftest::RA as SENTINEL_RA;
    use crate::difftest::events::Events;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    pub(crate) use crate::game::fe::feasyncfile::tests::base_machine_ctrl;

    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_CTRL;
    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_MAGIC3;

    pub(crate) const W_2: u32 = DATA + 0x5_0000;

    pub(crate) const RM: u32 = DATA + 0x5_1000;

    pub(crate) const RIDERS: u32 = DATA + 0x5_2000;

    pub(crate) const BE_2: u32 = DATA + 0x5_3000;

    pub(crate) const DB: u32 = DATA + 0x5_4000;

    pub(crate) const VTS: u32 = DATA + 0x5_5000;

    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    /// A dummy world (`gp-0x848`), its player/bolt manager, the script DB and
    /// the BELibrary singleton (`gp-0x1f04`).
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(gp_at(-0x1f04), BE_2);
        c.bus.write32(gp_at(-0x848), W_2);
        c.bus.write32(W_2 + 0x7c, RM);
        c.bus.write32(W_2 + 0x84, RM);
        c.bus.write32(RM + 0x84, RIDERS);
        c.bus.write32(RIDERS + 0x10, 0);
        c.bus.write32(W_2 + 0x8c, DB);
        c.bus.write32(DB + 4, VTS);
        r
    }

    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

    pub(crate) fn run(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA,
            "setup call {addr:#x} did not return"
        );
        c.g[V0][0]
    }

    /// [`base_3`] plus the size-class pool allocator and a dlmalloc arena.
    pub(crate) fn alloc_base_bx(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = base_3(c, seed, salt);
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),
            (0x2a60, 0x2000, 0x10),
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot_2, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            let block_base = nodes;
            for n in 0..16u32 {
                let node = block_base + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, block_base);
            c.bus.write32(GAME_GP + slot_2, pool);
            nodes += block * 16;
        }
        run(
            c,
            0x0031_ff60,
            ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
        r
    }

    /// The lazily built BELibrary singleton (`gp - 0x1f04`): a zeroed dummy so
    /// the file/allocator paths fail fast instead of waiting on the disc.
    pub(crate) fn be_library_bx(c: &mut Cpu) {
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
    }

    pub(crate) const FIX: u32 = DATA + 0x1010;

    pub(crate) const SELF: u32 = DATA + 0x8010;

    pub(crate) const COMMS_A: u32 = FIX;

    pub(crate) const COMMS_B: u32 = FIX + 0x400;

    pub(crate) const LOBBY: u32 = FIX + 0x800;

    pub(crate) fn comms(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), COMMS_A);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), COMMS_B);
        c.bus.write32(GAME_GP.wrapping_sub(0xc8), LOBBY);
    }

    pub(crate) fn clear_words(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    pub(crate) const SEEDS_8: u32 = 256;

    pub(crate) const FAKE_MAGIC3_2: u32 = 0x0c11_8501;

    pub(crate) const FAKE_COUNT: u32 = FIX + 0xC04;

    pub(crate) const FAKE_STR: u32 = FIX + 0xC08;

    pub(crate) const FAKE_DATA: u32 = FIX + 0x3000;

    /// Gate helper: fall back to the real body unless the fixture magic
    /// word is set, then log the call and return to the caller.
    pub(crate) fn gate(
        c: &mut Cpu,
        slot: u32,
        prev: &'static std::sync::atomic::AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC3_2 {
            fakes::fall_back(c, prev, generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, slot, ra);
        true
    }

    /// `LobbyMan_GetRoomCount` with a seed-steered count: the real body
    /// counts visible rooms in the lobby list, which the test leaves
    /// cleared (always 0). The count drives the fill loop directly.
    pub(crate) fn room_count_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f120,
            fakes::prev_cell(room_count_fake),
            ee::s06::f_0025f120__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_COUNT) as u64;
        }
    }

    /// `LobbyMan_GetRoomName` returning the fixture string: the real
    /// body walks the lobby list, which the test leaves cleared.
    pub(crate) fn room_name_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f150,
            fakes::prev_cell(room_name_fake),
            ee::s06::f_0025f150__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_STR) as u64;
        }
    }

    /// `LobbyMan_GetRoomUserCount` (0x25f1b0) with a seed-steered count:
    /// same shape as the room-count fake. (The fellow map misnamed this
    /// `IS_ROOM_FLAGGED`; the port uses the `functions.tsv` name.)
    pub(crate) fn room_user_count_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f1b0,
            fakes::prev_cell(room_user_count_fake),
            ee::s06::f_0025f1b0__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_COUNT) as u64;
        }
    }

    /// `LobbyMan_GetRoomUserName` returning the fixture string: same
    /// shape as the room-name fake.
    pub(crate) fn room_user_name_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f1e0,
            fakes::prev_cell(room_user_name_fake),
            ee::s06::f_0025f1e0__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_STR) as u64;
        }
    }

    /// Fellow `LobbyMenu_*` action callees: each runs a whole login /
    /// persona / room / challenge flow over UI state the test does not
    /// build, so every fixture logs the call and returns. One fake per
    /// address, all with the same shape.
    macro_rules! action_fake {
        ($name:ident, $slot:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                gate(c, $slot, fakes::prev_cell($name), $gen);
            }
        };
    }

    action_fake!(
        cancel_challenge_fake,
        0x0017_e558,
        ee::s02::f_0017e558__generated
    );

    action_fake!(
        accept_challenge_fake,
        0x0017_e490,
        ee::s02::f_0017e490__generated
    );

    action_fake!(
        decline_challenge_fake,
        0x0017_e4f0,
        ee::s02::f_0017e4f0__generated
    );

    action_fake!(send_chat_fake, 0x0017_e418, ee::s02::f_0017e418__generated);

    action_fake!(
        leave_occupants_fake,
        0x0017_e368,
        ee::s02::f_0017e368__generated
    );

    action_fake!(
        show_occupant_detail_fake,
        0x0017_e3b8,
        ee::s02::f_0017e3b8__generated
    );

    action_fake!(enter_room_fake, 0x0017_e2f8, ee::s02::f_0017e2f8__generated);

    action_fake!(
        delete_persona_fake,
        0x0017_e228,
        ee::s02::f_0017e228__generated
    );

    action_fake!(
        create_account_fake,
        0x0017_e030,
        ee::s02::f_0017e030__generated
    );

    action_fake!(login_fake, 0x0017_e118, ee::s02::f_0017e118__generated);

    action_fake!(
        select_persona_fake,
        0x0017_e290,
        ee::s02::f_0017e290__generated
    );

    action_fake!(
        create_persona_fake,
        0x0017_e1c0,
        ee::s02::f_0017e1c0__generated
    );

    pub(crate) fn install_fakes_3() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F120),
            room_count_fake,
            fakes::prev_cell(room_count_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F150),
            room_name_fake,
            fakes::prev_cell(room_name_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F1B0),
            room_user_count_fake,
            fakes::prev_cell(room_user_count_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F1E0),
            room_user_name_fake,
            fakes::prev_cell(room_user_name_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E558),
            cancel_challenge_fake,
            fakes::prev_cell(cancel_challenge_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E490),
            accept_challenge_fake,
            fakes::prev_cell(accept_challenge_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E4F0),
            decline_challenge_fake,
            fakes::prev_cell(decline_challenge_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E418),
            send_chat_fake,
            fakes::prev_cell(send_chat_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E368),
            leave_occupants_fake,
            fakes::prev_cell(leave_occupants_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E3B8),
            show_occupant_detail_fake,
            fakes::prev_cell(show_occupant_detail_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E2F8),
            enter_room_fake,
            fakes::prev_cell(enter_room_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E228),
            delete_persona_fake,
            fakes::prev_cell(delete_persona_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E030),
            create_account_fake,
            fakes::prev_cell(create_account_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E118),
            login_fake,
            fakes::prev_cell(login_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E290),
            select_persona_fake,
            fakes::prev_cell(select_persona_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E1C0),
            create_persona_fake,
            fakes::prev_cell(create_persona_fake),
        );
    }

    driven!(
        lobby_menu_init_room_occupants_page_generated,
        ee::s04::f_001daf08__generated
    );

    driven!(
        lobby_menu_init_room_occupants_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_room_occupants_page
    );

    driven!(
        lobby_menu_init_chat_page_generated,
        ee::s04::f_001db028__generated
    );

    driven!(
        lobby_menu_init_chat_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_chat_page
    );

    /// `InitRoomOccupantsPage` fixture: the cleared page, a data block
    /// whose words are stored onto the page, and the second-loop trip
    /// count in `A2` (`seed % 3`). Both loops run every seed (24 fixed
    /// iterations, then `A2 + 1`).
    pub(crate) fn init_occupants_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Events {
        let mut r = base_machine_cleared(c, seed, entry as u64);
        elf_image(c);
        install_fakes_3();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        clear_words(c, FAKE_DATA, 0x10);
        c.bus.write32(FAKE_DATA, 0x1111_0000 + seed);
        c.bus.write32(FAKE_DATA + 4, 0x2222_0000 + seed);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = FAKE_DATA as u64;
        c.g[A2][0] = (seed % 3) as u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        schedule(c, &mut r, seed, entry)
    }
    #[test]
    fn lobby_menu_init_room_occupants_page_events_match() {
        check_events(
            lobby_menu_init_room_occupants_page_generated,
            lobby_menu_init_room_occupants_page_hand,
            SEEDS_8,
            &|c, seed| init_occupants_fixture(c, seed, 0x001d_af08),
        );
    }

    /// `InitChatPage` fixture: same shape as the occupants page; both
    /// loops run a fixed 14 iterations every seed.
    pub(crate) fn init_chat_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Events {
        let mut r = base_machine_cleared(c, seed, entry as u64);
        elf_image(c);
        install_fakes_3();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        clear_words(c, FAKE_DATA, 0x10);
        c.bus.write32(FAKE_DATA, 0x3333_0000 + seed);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = FAKE_DATA as u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        schedule(c, &mut r, seed, entry)
    }

    #[test]
    fn lobby_menu_init_chat_page_events_match() {
        check_events(
            lobby_menu_init_chat_page_generated,
            lobby_menu_init_chat_page_hand,
            SEEDS_8,
            &|c, seed| init_chat_fixture(c, seed, 0x001d_b028),
        );
    }

    pub(crate) fn base_machine_cleared(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = alloc_base_bx(c, seed, salt);
        be_library_bx(c);
        fill(c, &mut r, SELF, 0x2000);
        fill(c, &mut r, FIX, 0x1000);
        clear_words(c, SELF, 0x710);
        clear_words(c, FAKE_CTRL, 0x10);
        r
    }

    #[test]
    fn feui_input_direction_tail_73_matches() {
        fakes::covered(
            ee::s02::f_0017fe34__generated,
            feui_input_direction_tail_73,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe34, 1);
            },
        );
    }

    #[test]
    fn feui_input_direction_tail_74_matches() {
        fakes::covered(
            ee::s02::f_0017fe3c__generated,
            feui_input_direction_tail_74,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe3c, 1);
            },
        );
    }

    #[test]
    fn feui_input_direction_tail_75_matches() {
        fakes::covered(
            ee::s02::f_0017fe44__generated,
            feui_input_direction_tail_75,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe44, 1);
            },
        );
    }
}

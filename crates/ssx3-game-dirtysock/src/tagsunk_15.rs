//! `tagsunk_15` (dirtysock): the `LobbyMan` lobby API and list creation, native
//! (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-tagsunk-15`).
//!
//! `LobbyMan` state stays in guest RAM at its real address and layout, reached through the
//! named field offsets below. Calls to every other function stay `call_full` calls by address
//! (same-unit functions included) so the call logs match the generated twins'. Whole 64-bit
//! lanes the old bodies forward (`self` in `a3` to `LobbyApi_createList`, the list pointers in
//! `a0` to `LobbyList_setSort`) are preserved.
//!
//! `LobbyMan_PostChatEvent` (0x0025ab40) holds its two `cBXString` temporaries as Rust text values
//! (`ssx3_game_bx::bxstring` cores), copies them into the new event and releases them.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and register saves,
//! event back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures
//! never make an event due), and the unreachable placement-new `node + 8 == 0` branch of
//! `LobbyMan_PostChatEvent`. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::tags::TagRecord;
use crate::tagsunk_2::call_wide;
use crate::tagsunk_17::{event_list, queue_event};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::bxstring as bx;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_API_CREATE_LIST: u32 = 0x003e_85b0;
const LOBBY_LIST_SET_SORT: u32 = 0x003e_e5a0;

// --- Guest data and offsets. -------------------------------------------------------------------

// `LobbyMan` fields used here.
const L_LOBBY_API: u32 = 0x54;
const L_USER_LIST: u32 = 0x5c;
const L_ROOM_LIST: u32 = 0x60;
const L_RANK_LIST: u32 = 0x64;

/// The 58 words cleared by `LobbyMan_CreateLists`: two adjacent 29-word runs starting at
/// `self+0x104` and `self+0x178` (`self+0x178` is `self+0x1ec`, the rank snapshot base, less
/// 0x74), cleared from `self+0x178` upwards with the matching word 0x74 below each.
const L_CLEAR_TOP: u32 = 0x178;
const L_CLEAR_GAP: u32 = 0x74;
const CLEAR_LAST_INDEX: i32 = 0x1c;

// List names and comparison callbacks passed to `LobbyApi_createList` / `LobbyList_setSort`.
const LOBBY_USER_NAME: u64 = 0x0026_8a90;
const LOBBY_ROOM_NAME: u64 = 0x0026_8ab8;
const LOBBY_RANK_NAME: u64 = 0x0026_8ae0;
const LOBBY_COMPARE_USER_NAMES: u64 = 0x0025_9398;
const LOBBY_COMPARE_ROOM_NAMES: u64 = 0x0025_93b8;

/// Back-edge head of the clear loop in `LobbyMan_CreateLists`.
const CREATE_LISTS_CLEAR_HEAD: u32 = 0x0025_a820;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- LobbyMan_CreateLists. ---------------------------------------------------------------------

/// `void LobbyMan_CreateLists(LobbyMan* self)` (0x25a778): create the user, room and rank lists
/// on the lobby API at `self+0x54` (stored at `self+0x5c`, `+0x60` and `+0x64`; the first two are
/// given the user/room name comparison callbacks), then set the 58 words at
/// `self+0x104..0x1ec` to -1. Returns the old body's `v0` (all ones).
pub fn lobby_man_create_lists(c: &mut Cpu, this: u64) -> R<u64> {
    let lo = this as u32;
    let api = c.lw(lo.wrapping_add(L_LOBBY_API));
    let user = call_full(
        c,
        LOBBY_API_CREATE_LIST,
        [api, 0, LOBBY_USER_NAME, this, 0, 0, 0, 0],
    )?;
    c.sw(lo.wrapping_add(L_USER_LIST), user);
    let _ = call_full(
        c,
        LOBBY_LIST_SET_SORT,
        [user, 0, 0, LOBBY_COMPARE_USER_NAMES, 0, 0, 0, 0],
    )?;
    let api = c.lw(lo.wrapping_add(L_LOBBY_API));
    let room = call_full(
        c,
        LOBBY_API_CREATE_LIST,
        [api, 1, LOBBY_ROOM_NAME, this, 0, 0, 0, 0],
    )?;
    c.sw(lo.wrapping_add(L_ROOM_LIST), room);
    let _ = call_full(
        c,
        LOBBY_LIST_SET_SORT,
        [room, 0, 0, LOBBY_COMPARE_ROOM_NAMES, 0, 0, 0, 0],
    )?;
    let api = c.lw(lo.wrapping_add(L_LOBBY_API));
    let rank = call_full(
        c,
        LOBBY_API_CREATE_LIST,
        [api, 2, LOBBY_RANK_NAME, this, 0, 0, 0, 0],
    )?;
    c.sw(lo.wrapping_add(L_RANK_LIST), rank);
    let mut p = lo.wrapping_add(L_CLEAR_TOP);
    let mut count = CLEAR_LAST_INDEX;
    loop {
        c.sw(p.wrapping_sub(L_CLEAR_GAP), u64::MAX);
        count = count.wrapping_sub(1);
        c.sw(p, u64::MAX);
        let more = count >= 0;
        p = p.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, CREATE_LISTS_CLEAR_HEAD);
            }
            continue;
        }
        break;
    }
    Ok(u64::MAX)
}

// --- LobbyMan_CreateLobbyApi. ------------------------------------------------------------------

/// `void LobbyMan_CreateLobbyApi(LobbyMan* self)` (0x25a948): open the lobby API with the
/// product, version, language and disc, hook up its four callbacks and create the lists.
/// Returns what `LobbyMan_CreateLists` leaves in `v0`.
pub fn lobby_man_create_lobby_api(c: &mut Cpu, this: u64) -> R<u64> {
    const FRAME: u32 = 0x180;
    const RECORD: u32 = 0x40;
    const LOBBY_API_CREATE: u32 = 0x003e_7ff0;
    const LOBBY_API_SET_CALLBACK: u32 = 0x003e_8248;
    const LOBBY_MAN_GET_LANGUAGE: u32 = 0x0025_9198;
    const LOBBY_MAN_CREATE_LISTS: u32 = 0x0025_a778;
    const NULL_CALLBACK: u64 = 0x0025_9390;
    // Slot in the lobby API, callback.
    const DEBUG: (u64, u64) = (0, 0x0026_8b08);
    const MESSAGE: (u64, u64) = (1, 0x0026_8b30);
    const DISCONNECT: (u64, u64) = (3, 0x0026_8b58);
    const GAME_START: (u64, u64) = (4, 0x0026_8b80);
    const KEY_PROD: u64 = 0x004a_2fc8;
    const KEY_VERS: u64 = 0x004a_2fd8;
    const KEY_LANG: u64 = 0x004a_2fe0;
    const KEY_SLUS: u64 = 0x004a_2fe8;
    const PRODUCT: u64 = 0x0048_13a0; // "SSX-PS2-2004"
    const DISC: u64 = 0x0048_1390; // "SLUS_20772"
    const VERSION_FORMAT: u32 = 0x0048_0818; // "%s/%s-%s"
    const PLATFORM: u32 = 0x004a_2fd0;
    const VERSION: u32 = 0x0048_13b0;
    const BUILD_DATE: u32 = 0x0048_0828;
    let api_field = (this as u32).wrapping_add(L_LOBBY_API);
    let mut record = TagRecord::new(0x100);
    record.set_string(c, KEY_PROD, PRODUCT)?;
    let parts = [PLATFORM, VERSION, BUILD_DATE].map(Arg::GuestStr);
    let version = sprintf_guest_format(c, VERSION_FORMAT, &parts);
    c.g[V0][0] = record.set_bytes(c, KEY_VERS, &version)?;
    let language = call_wide(c, LOBBY_MAN_GET_LANGUAGE, [])?;
    record.set_string(c, KEY_LANG, language)?;
    c.g[V0][0] = record.set_string(c, KEY_SLUS, DISC)?;
    // Only the create call reads the record (it copies it), lent at its old place in the frame.
    let mut api = lend(c, FRAME, |c, sp| {
        let at = sp.wrapping_add(RECORD);
        record.lend(c, at);
        call_wide(c, LOBBY_API_CREATE, [sx(at), 0, NULL_CALLBACK])
    })?;
    c.sw(api_field, api);
    for (i, (slot, callback)) in [DEBUG, MESSAGE, DISCONNECT, GAME_START]
        .into_iter()
        .enumerate()
    {
        if i != 0 {
            api = c.lw(api_field);
        }
        call_wide(c, LOBBY_API_SET_CALLBACK, [api, slot, callback, this])?;
    }
    call_wide(c, LOBBY_MAN_CREATE_LISTS, [this])
}

// --- LobbyMan_PostChatEvent. -------------------------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const CHAT_EVENT_TAG: u64 = 0x0048_0498;
const CHAT_EVENT_VTABLE: u32 = 0x0048_1230;
const CHAT_EVENT_TYPE: u32 = 0xde;

/// `void LobbyMan_PostChatEvent(LobbyMan* self, const char* name, const char* text)` (0x25ab40):
/// queue a chat event (code `0xde`, the chat vtable, a copy of each text at `+8` and `+0xc`).
pub fn lobby_man_post_chat_event(c: &mut Cpu, this: u64, name: u64, text: u64) -> R<()> {
    let lo = this as u32;
    let event = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x10, CHAT_EVENT_TAG, 0x2000_0000, 0, 0, 0, 0, 0],
    )? as u32;
    let first = bx::bx_string_ctor_cstr_value(c, name)?;
    let second = bx::bx_string_ctor_cstr_value(c, text)?;
    c.sw(event.wrapping_add(4), sx(CHAT_EVENT_VTABLE));
    c.sw(event, sx(CHAT_EVENT_TYPE));
    let copy = bx::bx_string_ctor_copy_value(c, first)?;
    c.sw(event.wrapping_add(8), sx(copy));
    let copy = bx::bx_string_ctor_copy_value(c, second)?;
    c.sw(event.wrapping_add(0xc), sx(copy));
    bx::bx_string_dtor_value(c, first)?;
    bx::bx_string_dtor_value(c, second)?;
    let head = event_list(c, lo);
    queue_event(c, head, event)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_create_lists(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_create_lists(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_create_lobby_api(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_create_lobby_api(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_post_chat_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_post_chat_event(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_ab40,
        a_lobby_man_post_chat_event,
        "LobbyMan_PostChatEvent",
    ),
    (
        0x0025_a778,
        a_lobby_man_create_lists,
        "LobbyMan_CreateLists",
    ),
    (
        0x0025_a948,
        a_lobby_man_create_lobby_api,
        "LobbyMan_CreateLobbyApi",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_15`).
    const GATE: u32 = DATA + 0x29c0;
    const MAGIC: u32 = 0x5e21_002d;

    // Journal and fixture words: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_CREATE_CALLS: u32 = 0x00;
    const CFG_SORT_CALLS: u32 = 0x04;
    const CFG_ALLOCS: u32 = 0x08;
    const OBJ: u32 = DATA + 0x20000;
    const API: u32 = DATA + 0x30000;
    const HEAP: u32 = DATA + 0x40000;
    const TEXTS: u32 = DATA + 0x21000;
    const EVENTS: u32 = DATA + 0x22000;

    fn set_v0(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_lobby_api_create_list s14 OVERRIDE_003E85B0 f_003e85b0__generated |c| {
            let n = c.bus.read32(CFG + CFG_CREATE_CALLS);
            c.bus.write32(CFG + CFG_CREATE_CALLS, n.wrapping_add(1));
            let h = fakes::mix(
                0x9e37_79b9_u64
                    ^ (n as u64).wrapping_mul(0x1000_0001)
                    ^ c.g[A0][0]
                    ^ c.g[A1][0].rotate_left(17)
                    ^ c.g[A2][0].rotate_left(29)
                    ^ c.g[A3][0].rotate_left(43),
            );
            set_v0(c, h)
        };
        fake_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOCS);
            c.bus.write32(CFG + CFG_ALLOCS, n.wrapping_add(1));
            set_v0(c, sx(HEAP + 0x100 * n))
        };
        fake_alloc_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOCS);
            c.bus.write32(CFG + CFG_ALLOCS, n.wrapping_add(1));
            set_v0(c, sx(HEAP + 0x100 * n))
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| set_v0(c, 0);
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| set_v0(c, 0);
        fake_lobby_list_set_sort s14 OVERRIDE_003EE5A0 f_003ee5a0__generated |c| {
            let n = c.bus.read32(CFG + CFG_SORT_CALLS);
            c.bus.write32(CFG + CFG_SORT_CALLS, n.wrapping_add(1));
            let h = fakes::mix(
                0x517c_c1b7_u64
                    ^ (n as u64).wrapping_mul(0x1000_0001)
                    ^ c.g[A0][0].rotate_left(7)
                    ^ (c.g[A1][0] as u32 as u64).wrapping_mul(3)
                    ^ (c.g[A2][0] as u32 as u64).wrapping_mul(5)
                    ^ c.g[A3][0],
            );
            set_v0(c, h)
        };
    }

    fn old_lists(c: &mut Cpu) {
        ssx3_ee::s06::f_0025a778__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_lists(c: &mut Cpu) {
        a_lobby_man_create_lists(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- LobbyMan_PostChatEvent. --------------------------------------------------------------
    // Branches (over the seeds): empty and non-empty names and texts, an empty or a one-node
    // event list, whole 64-bit lanes in `self`. The `cBXString` constructors and destructors run
    // for real on the old side (their entries are left out of the compared list) and as `bx`
    // cores on the typed side; the allocator, `new` and `delete` are fakes with a shared counter.

    fn chat_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            // Every `cBXString` function (0x317fe8..0x319100) runs real on the old side and as a
            // `bx` core on the typed side, with different internals (the shared-empty-string
            // copy builds into the event's slot on one side and a one-call cell on the other).
            // Their calls are left out of both logs; the allocator (below the range), `memcpy`
            // and the event's RAM stay compared.
            0x0031_7fe8..=0x0031_90ff => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn old_chat(c: &mut Cpu) {
        ssx3_ee::s06::f_0025ab40__generated(c);
    }

    fn new_chat(c: &mut Cpu) {
        a_lobby_man_post_chat_event(c);
    }

    #[test]
    fn lobby_man_post_chat_event_boundary() {
        fakes::boundary_mapped(
            old_chat,
            new_chat,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0025_ab40, 0);
                crate::difftest::elf_image(c);
                c.pc = 0x0025_ab40;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                for i in 0..(0x20 / 4) {
                    c.bus.write32(CFG + 4 * i, 0);
                }
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, EVENTS, 0x40 / 4);
                // The empty-string text that `cBXString` shares.
                c.bus.write32(crate::difftest::GAME_GP + 0xda0, 0x0048_dcd4);
                let list = EVENTS + 0x20;
                c.bus.write32(list, list);
                c.bus.write32(list + 4, list);
                if seed % 3 == 1 {
                    // One event already queued.
                    c.bus.write32(list, EVENTS);
                    c.bus.write32(list + 4, EVENTS);
                    c.bus.write32(EVENTS, list);
                    c.bus.write32(EVENTS + 4, list);
                }
                c.bus.write32(OBJ + 0xf0, list);
                let name: &[u8] =
                    [&b""[..], b"bob", b"a longer name than most"][(seed % 3) as usize];
                let text: &[u8] = [&b"hello"[..], b"", b"x"][((seed / 3) % 3) as usize];
                for (at, bytes) in [(TEXTS, name), (TEXTS + 0x100, text)] {
                    for (i, b) in bytes.iter().chain(&[0]).enumerate() {
                        c.bus.write8(at + i as u32, *b);
                    }
                }
                let hi = if seed % 2 == 1 {
                    0x5a5a_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = hi | TEXTS as u64;
                c.g[A2][0] = hi | (TEXTS + 0x100) as u64;
                arm(c);
            },
            chat_map,
            &[],
        );
    }

    // --- LobbyMan_CreateLists. ----------------------------------------------------------------
    // Branches: the straight path (three createList + two setSort calls, each with whole
    // pointer lanes; the returned list pointers may be sign-extended or full 64-bit), and the
    // 29-iteration clear loop (58 words from self+0x104 to self+0x1ec set to -1; the event
    // back-edge check is never due in the 60 Hz boundary machine). Fixture varies the API word
    // (positive, high-bit, -1, other) and the upper half of `self`.

    #[test]
    fn lobby_man_create_lists_boundary() {
        fakes::boundary(old_lists, new_lists, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0025_a778, 0);
            c.pc = 0x0025_a778;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write64(RESULT, 0);
            for i in 0..(0x20 / 4) {
                c.bus.write32(CFG + 4 * i, 0);
            }
            fill(c, &mut r, OBJ, 0x200 / 4);
            let api_word = match seed % 4 {
                0 => API,
                1 => 0x8000_0000 | (seed & 0xff),
                2 => 0xffff_ffff,
                _ => API.wrapping_add(4 * (seed % 8)),
            };
            c.bus.write32(OBJ + L_LOBBY_API, api_word);
            let hi = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0x8000_0000_0000_0000u64,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = hi | OBJ as u64;
            arm(c);
        });
    }
}

// The requests, with the shared fixture.
#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{LOBBY, answer, boundary, interrupt, poke, setup, text};

    // The API field changes at every callback, and each call is interrupted in turn. Long languages
    // then leave no room for the disc.
    #[test]
    fn lobby_man_create_lobby_api_boundary() {
        const NORMAL: u32 = 2;
        const CALLS: u32 = 7;
        const INTERRUPTED: u32 = NORMAL + 2 * CALLS;
        const LONG: u32 = 12;
        boundary(
            s06::f_0025a948__generated,
            a_lobby_man_create_lobby_api,
            INTERRUPTED + LONG,
            &|c, seed| {
                setup(c, seed, 0x0025_a948, 0x100);
                // Distinct version parts and four keys. Keep the record lengths so long
                // languages still cross the point where the last field stops fitting.
                for (at, text) in [
                    (0x0048_0818, "%s/%s-%s"),
                    (0x004a_2fd0, "box"),
                    (0x0048_13b0, "build1234"),
                    (0x0048_0828, "01 Feb 2003"),
                    (0x004a_2fc8, "GAME"),
                    (0x004a_2fd8, "BLST"),
                    (0x004a_2fe0, "TEXT"),
                    (0x004a_2fe8, "DISC"),
                    (0x0048_13a0, "test-product"),
                    (0x0048_1390, "test-disc1"),
                ] {
                    crate::difftest::put_c_str(c, at, text);
                }
                let language = match seed.checked_sub(INTERRUPTED) {
                    Some(n) => vec![b'e'; 0xa8 + 4 * n as usize],
                    None if seed == 1 => Vec::new(),
                    None => b"e n".to_vec(),
                };
                let language = text(c, 0, &language);
                answer(c, 0, sx(language));
                for i in 2..6 {
                    poke(c, i, LOBBY + L_LOBBY_API, 0x8000_0000 | 0x100 * i);
                }
                if (NORMAL..INTERRUPTED).contains(&seed) {
                    interrupt(c, seed - NORMAL, CALLS);
                }
            },
        );
    }
}

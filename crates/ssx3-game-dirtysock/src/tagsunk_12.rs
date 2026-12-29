//! `tagsunk_12` (dirtysock), native (cluster n21, list `list-n21-dirtysock-tagsunk-12`):
//! `LobbyMan_StaticInit` (0x267468), `NetEvent10D_Clone` (0x2687c0), and the two rank comparators
//! `LobbyMan_CompareRankDesc`/`LobbyMan_CompareRankAsc` (0x259400/0x259468).
//!
//! `LobbyMan_StaticInit` is the placement-constructor pass for two lobby static tables in guest
//! RAM: 56 `sColor` records at `0x4d2c38` (written from the `.lit4` float constants at
//! `gp-0x4b70..`, which are embedded below from the ELF image) and the handle/pair constants at
//! `0x4a50d8..0x4a5150` (one 4-byte word every 8 bytes; the padding words are left untouched, as
//! the old body's stores do). The early exits (`a1 != 0xffff` or `a0 == 0`, both compared as whole
//! 64-bit registers) touch nothing; the old `v0` is `0xffff` there and `0xd0d` after the full
//! initialisation.
//!
//! `NetEvent10D_Clone` allocates a `0x164`-byte `NetEventChatEvent` copy through
//! `EA_MemAllocNamed` (0x317d70) and copies the three tag strings with `strcpy` (0x4166f4), both
//! calls by address so the call logs match the generated body's. The returned `v0` keeps all
//! 64 bits of the allocator's answer (the object address is its low word). No stack scratch is
//! involved.
//!
//! The comparators decode the rank text of both entries into Rust values and call nothing.
//!
//! Floats: none (the colour table is raw 32-bit word copying; no FPU arithmetic). Not reproduced
//! on purpose: cycle charges, stack frames and saved registers, event delivery and stale argument
//! registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::tags_4::binary_words;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const STRCPY: u32 = 0x0041_66f4;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `LobbyMan_StaticInit`: the 56-entry `sColor` table and the `sHandle`/`sPair` constants (the
/// latter one 4-byte word every 8 bytes; the following word of each slot is untouched).
const LOBBY_COLOR_TABLE: u32 = 0x004d_2c38;
const LOBBY_HANDLES: u32 = 0x004a_50d8;
const LOBBY_HANDLE_FIRST: u32 = 0x004a_50e8;
const LOBBY_HANDLE_STRIDE: u32 = 8;
const LOBBY_HANDLE_COUNT: u32 = 14;

/// `NetEvent10D_Clone` layout and constants.
const NET_EVENT_CLONE_SIZE: u32 = 0x164;
const NET_EVENT_TAG: u32 = 0x0048_0488;
const NET_EVENT_CLONE_VTABLE: u32 = 0x0048_1110;
const NET_EVENT_CLONE_TYPE: u32 = 0x10d;
const CLONE_STRING_A: u32 = 0x8;
const CLONE_STRING_B: u32 = 0x28;
const CLONE_STRING_C: u32 = 0x48;
const CLONE_X: u32 = 0x148;
const CLONE_Y: u32 = 0x14c;
const CLONE_BLOB: u32 = 0x150;
const CLONE_BLOB_TAIL: u32 = 0x160;

/// The comparison tag format (`"l*"` string at `0x4a2f30`) and the `sEntry` rank field offset.
const LONG_LIST_FORMAT: u32 = 0x004a_2f30;
const RANK_FIELD: u32 = 0x28;

/// The 56 `sColor` records copied by `LobbyMan_StaticInit` (r, g, b, a raw IEEE-754 bits; the
/// old body loads them from the `.lit4` constants at `gp-0x4b70..` and stores them here).
pub(crate) const LOBBY_COLORS: [[u32; 4]; 56] = [
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000],
    [0x3effeeb3, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3e04a01b, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf],
    [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0x00000000],
    [0x3e36323c, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c],
    [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000],
    [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0x00000000],
    [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376],
    [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0x00000000],
    [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f4c3255, 0x00000000],
    [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0x00000000],
    [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666],
    [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000],
    [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3ea61cbd, 0x3f800000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f336178, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b],
    [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255],
    [0x3f800000, 0x3f800000, 0x3f4c386d, 0x00000000],
    [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309],
    [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77],
    [0x3f800000, 0x3f800000, 0x3f4cccab, 0x00000000],
    [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0x00000000],
    [0x3f800000, 0x3f6db329, 0x3eae1262, 0x00000000],
    [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd],
    [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978],
    [0x3f800000, 0x00000000, 0x3f800000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- LobbyMan_StaticInit (0x267468). -----------------------------------------------------------

/// `void LobbyMan_StaticInit(int, int)` (0x267468): when `a1 == 0xffff` and `a0 != 0` (both
/// checked as whole 64-bit values) fill the 56-entry colour table and the 16 lobby
/// handle/pair constants. No calls, no loops. Returns the old body's left-over `v0` (`0xffff`
/// on the early exits, `0xd0d` after the full initialisation).
pub fn lobby_man_static_init(c: &mut Cpu, a0: u64, a1: u64) -> u32 {
    if a1 != 0xffff || a0 == 0 {
        return 0xffff;
    }
    for (i, color) in LOBBY_COLORS.iter().enumerate() {
        let at = LOBBY_COLOR_TABLE.wrapping_add((i as u32).wrapping_mul(0x10));
        for (j, word) in color.iter().enumerate() {
            wr32(c, at.wrapping_add((j as u32).wrapping_mul(4)), *word);
        }
    }
    wr32(c, LOBBY_HANDLES, 0xffff_ffff);
    wr32(c, LOBBY_HANDLES.wrapping_add(8), 0);
    wr32(c, LOBBY_HANDLES.wrapping_add(0xc), 0);
    for i in 0..LOBBY_HANDLE_COUNT {
        let slot = LOBBY_HANDLE_FIRST.wrapping_add(i.wrapping_mul(LOBBY_HANDLE_STRIDE));
        wr32(c, slot, (i << 8) | i);
    }
    0xd0d
}

// --- NetEvent10D_Clone (0x2687c0). ------------------------------------------------------------

/// `void* NetEvent10D_Clone(NetEvent* self)` (0x2687c0): allocate a `0x164`-byte copy, stamp
/// type `0x10d` and vtable `0x481110`, copy the words at `+0x148`/`+0x14c`, the three strings
/// through `strcpy`, and the 20-byte blob at `+0x150` (two unaligned quadruple-word pairs and a
/// tail word, loaded before any store as the old `ldl`/`ldr`/`sdl`/`sdr` sequence does), then
/// return the whole `v0` allocator answer.
pub fn net_event10d_clone(c: &mut Cpu, self_: u32) -> R<u64> {
    gcall(
        c,
        EA_MEM_ALLOC_NAMED,
        [NET_EVENT_CLONE_SIZE, NET_EVENT_TAG, 0x2000_0000, 0],
    )?;
    let copy64 = c.g[V0][0];
    let copy = copy64 as u32;
    let x = rd32(c, self_.wrapping_add(CLONE_X));
    let y = rd32(c, self_.wrapping_add(CLONE_Y));
    wr32(c, copy.wrapping_add(4), NET_EVENT_CLONE_VTABLE);
    wr32(c, copy.wrapping_add(CLONE_X), x);
    wr32(c, copy.wrapping_add(CLONE_Y), y);
    wr32(c, copy, NET_EVENT_CLONE_TYPE);
    gcall(
        c,
        STRCPY,
        [
            copy.wrapping_add(CLONE_STRING_A),
            self_.wrapping_add(CLONE_STRING_A),
            x,
            y,
        ],
    )?;
    gcall(
        c,
        STRCPY,
        [
            copy.wrapping_add(CLONE_STRING_B),
            self_.wrapping_add(CLONE_STRING_B),
        ],
    )?;
    gcall(
        c,
        STRCPY,
        [
            copy.wrapping_add(CLONE_STRING_C),
            self_.wrapping_add(CLONE_STRING_C),
        ],
    )?;
    let q0 = Addr(self_.wrapping_add(CLONE_BLOB)).read_u64_unaligned(c);
    let q1 = Addr(self_.wrapping_add(CLONE_BLOB + 8)).read_u64_unaligned(c);
    let tail = rd32(c, self_.wrapping_add(CLONE_BLOB_TAIL));
    Addr(copy.wrapping_add(CLONE_BLOB)).write_u64_unaligned(c, q0);
    Addr(copy.wrapping_add(CLONE_BLOB + 8)).write_u64_unaligned(c, q1);
    wr32(c, copy.wrapping_add(CLONE_BLOB_TAIL), tail);
    Ok(copy64)
}

// --- LobbyMan_CompareRankDesc / Asc (0x259400 / 0x259468). -------------------------------------

/// The rank of a list entry, the first of the two words that are read from its record text.
fn entry_rank(c: &mut Cpu, entry: u32) -> u32 {
    let text = sx(entry.wrapping_add(RANK_FIELD));
    let [rank, _] =
        binary_words(c, text, LONG_LIST_FORMAT.into()).expect("the template fills every word");
    rank
}

/// `int LobbyMan_CompareRankDesc(_, _, a, b)` (0x259400): `b`'s rank minus `a`'s rank.
pub fn lobby_man_compare_rank_desc(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let [a, b] = [a, b].map(|entry| entry_rank(c, entry));
    b.wrapping_sub(a)
}

/// `int LobbyMan_CompareRankAsc(_, _, a, b)` (0x259468): `a`'s rank minus `b`'s rank.
pub fn lobby_man_compare_rank_asc(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let [a, b] = [a, b].map(|entry| entry_rank(c, entry));
    a.wrapping_sub(b)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_static_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_man_static_init(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, Ok(v));
}

fn a_net_event10d_clone(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_event10d_clone(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_compare_rank_desc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_man_compare_rank_desc(c, arg(c, 2), arg(c, 3));
    done_u32(c, ra, Ok(v));
}

fn a_lobby_man_compare_rank_asc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_man_compare_rank_asc(c, arg(c, 2), arg(c, 3));
    done_u32(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_7468, a_lobby_man_static_init, "LobbyMan_StaticInit"),
    (0x0026_87c0, a_net_event10d_clone, "NetEvent10D_Clone"),
    (
        0x0025_9400,
        a_lobby_man_compare_rank_desc,
        "LobbyMan_CompareRankDesc",
    ),
    (
        0x0025_9468,
        a_lobby_man_compare_rank_asc,
        "LobbyMan_CompareRankAsc",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_12`).
    const GATE: u32 = DATA + 0x2990;
    const MAGIC: u32 = 0x5e21_002a;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_ALLOC: u32 = 0x00;
    const CFG_COUNTER: u32 = 0x08;
    const CFG_UNWIND: u32 = 0x0c;
    const SELF: u32 = DATA + 0x11000;
    const COPY: u32 = DATA + 0x13000;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// Bump the fixture call counter and return this call's 1-based index (deterministic on both
    /// sides; used only to pick the fixture's unwind call).
    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG + CFG_COUNTER);
        c.bus.write32(CFG + CFG_COUNTER, n.wrapping_add(1));
        n.wrapping_add(1)
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let idx = next_call(c);
        if idx == c.bus.read32(CFG + CFG_UNWIND) {
            c.g[V0][0] = sx(0x1111_1111);
            c.pc = 0xdead_0000 | idx;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcpy),
                ssx3_ee::s15::f_004166f4__generated,
            );
        }
        let idx = next_call(c);
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let mut i = 0u32;
        loop {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 || i >= 0x40 {
                break;
            }
            i += 1;
        }
        // The fixture's strcpy contract clobbers the stale caller-saved a2/a3 lanes; the old
        // body does not use them after the call and the typed gcall zeroes them.
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        if idx == c.bus.read32(CFG + CFG_UNWIND) {
            c.g[V0][0] = sx(0x2222_2222);
            c.pc = 0xdead_0000 | idx;
            return;
        }
        answer(c, sx(dst));
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_alloc,
            prev_cell(fake_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
            fake_strcpy,
            prev_cell(fake_strcpy),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- LobbyMan_StaticInit. ------------------------------------------------------------------
    // Branches: a1 != 0xffff (zero and high-word-only nonzero low 0xffff), a1 == 0xffff with
    // a0 == 0 (early), a0 nonzero only in the high word (full), and full initialisation with the
    // source constants from the ELF `.lit4` and random pre-filled tables (so the untouched 4-byte
    // padding words after each handle stay random on both sides). `v0` is saved to RESULT.

    fn old_static_init(c: &mut Cpu) {
        ssx3_ee::s07::f_00267468__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_static_init(c: &mut Cpu) {
        a_lobby_man_static_init(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// The `.lit4` constants that `LobbyMan_StaticInit` loads its colours from (69 words from
    /// `gp - 0x4b70`): the colour and the component each one is, from [`LOBBY_COLORS`]. The
    /// colours of 1.0, 0.5 and 0 are immediates in the old body.
    const COLOR_CONSTANTS: [(usize, usize); 69] = [
        (1, 0),
        (2, 0),
        (3, 0),
        (3, 3),
        (4, 0),
        (5, 0),
        (6, 0),
        (6, 3),
        (7, 0),
        (8, 0),
        (3, 1),
        (3, 2),
        (4, 1),
        (4, 2),
        (6, 1),
        (6, 2),
        (7, 1),
        (8, 1),
        (9, 0),
        (9, 3),
        (12, 3),
        (8, 2),
        (9, 1),
        (9, 2),
        (12, 2),
        (21, 3),
        (23, 0),
        (21, 1),
        (21, 2),
        (22, 2),
        (23, 1),
        (23, 2),
        (27, 3),
        (29, 3),
        (29, 1),
        (32, 1),
        (32, 2),
        (28, 1),
        (25, 2),
        (26, 1),
        (26, 2),
        (27, 1),
        (27, 2),
        (28, 2),
        (37, 0),
        (38, 3),
        (39, 3),
        (41, 3),
        (34, 1),
        (38, 1),
        (38, 2),
        (39, 1),
        (40, 2),
        (41, 1),
        (47, 3),
        (48, 3),
        (47, 1),
        (48, 2),
        (49, 2),
        (50, 1),
        (50, 2),
        (52, 3),
        (53, 3),
        (51, 1),
        (51, 2),
        (52, 1),
        (52, 2),
        (53, 1),
        (53, 2),
    ];

    fn color_constants(c: &mut Cpu) {
        let first = crate::difftest::GAME_GP - 0x4b70;
        for (at, &(color, component)) in (first..).step_by(4).zip(&COLOR_CONSTANTS) {
            c.bus.write32(at, LOBBY_COLORS[color][component]);
        }
    }

    #[test]
    fn lobby_man_static_init_boundary() {
        fakes::boundary_mapped(
            old_static_init,
            new_static_init,
            24,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.pc = 0x0026_7468;
                elf_image(c);
                color_constants(c);
                fill(c, &mut r, LOBBY_COLOR_TABLE, 56 * 4);
                fill(c, &mut r, LOBBY_HANDLES, 0x80 / 4);
                c.bus.write64(RESULT, 0);
                let (a0, a1) = match seed % 8 {
                    0 => (1u64, 0u64),
                    1 => (0u64, 0xffff),
                    2 => (0x1_0000_0000u64, 0xffff),
                    3 => (1u64, 0x1_0000_ffff),
                    4 => (0x8000_0000_0000_0001u64, 0xffff),
                    _ => (1u64 + r.next_u32() as u64, 0xffff),
                };
                c.g[A0][0] = a0;
                c.g[A1][0] = a1;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- NetEvent10D_Clone. --------------------------------------------------------------------
    // Branches: straight-line allocator + three strcpy calls and the blob load/store; the
    // fixture reaches every call's unwind return (alloc call and each strcpy) plus normal
    // completion; allocation answers a pointer with zero, nonzero and all-ones upper word,
    // low pointer 4/8-byte aligned (the blob copy takes both ldl/ldr alignments), source strings
    // of varying length, and pre-filled copy memory. The old `v0` is saved whole to RESULT.

    fn old_clone(c: &mut Cpu) {
        ssx3_ee::s07::f_002687c0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_clone(c: &mut Cpu) {
        a_net_event10d_clone(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn net_event10d_clone_boundary() {
        fakes::boundary(old_clone, new_clone, 64, &|c, seed| {
            c.pc = 0x0026_87c0;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x687c0, 0);
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            fill(c, &mut r, SELF, 0x180 / 4);
            for (k, off) in [CLONE_STRING_A, CLONE_STRING_B, CLONE_STRING_C]
                .into_iter()
                .enumerate()
            {
                let len = 3 + ((seed as usize + k) % 12);
                for i in 0..len {
                    let ch = b'A' + ((seed as u8).wrapping_add(k as u8).wrapping_add(i as u8) % 26);
                    c.bus.write8(SELF + off + i as u32, ch);
                }
                c.bus.write8(SELF + off + len as u32, 0);
            }
            fill(c, &mut r, COPY, 0x200 / 4);
            let copy_ptr = COPY + 4 * (seed % 4);
            let hi: u64 = match seed % 4 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.bus.write64(CFG + CFG_ALLOC, hi | copy_ptr as u64);
            put32(c, CFG + CFG_COUNTER, 0);
            put32(
                c,
                CFG + CFG_UNWIND,
                match seed % 6 {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => 0,
                },
            );
            c.g[A0][0] = if seed % 3 == 0 {
                0xabcd_0000_0000_0000u64 | SELF as u64
            } else {
                sx(SELF)
            };
            arm(c);
        });
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{as_reply, boundary, setup, text};
    use ssx3_ee_rt::cpu::reg::{A2, A3};

    const RANKS: [&[u8]; 9] = [
        b"",
        b"1",
        b"2,ffff",
        b"-1",
        b"7FFFFFFF",
        b"80000000,5",
        b"123456789",
        b",9",
        b"\xb1\xb2",
    ];

    fn compare_boundary(old: GuestFn, typed: GuestFn, entry: u32) {
        let n = RANKS.len() as u32;
        boundary(old, typed, n * n, &|c, seed| {
            setup(c, seed, entry, 0x400);
            crate::tags::data::lobby_data(c);
            as_reply(c);
            for (r, rank) in [(A2, seed % n), (A3, seed / n)] {
                let padded = [&[b'9'; RANK_FIELD as usize][..], RANKS[rank as usize]].concat();
                c.g[r][0] = 0x5a5a_1234_0000_0000 | sx(text(c, r as u32 % 2, &padded));
            }
        });
    }

    // Every pair of rank texts: empty, short, negative, the ends of the range, and too long.
    #[test]
    fn lobby_man_compare_rank_boundary() {
        let desc = a_lobby_man_compare_rank_desc;
        compare_boundary(s06::f_00259400__generated, desc, 0x0025_9400);
        let asc = a_lobby_man_compare_rank_asc;
        compare_boundary(s06::f_00259468__generated, asc, 0x0025_9468);
    }
}

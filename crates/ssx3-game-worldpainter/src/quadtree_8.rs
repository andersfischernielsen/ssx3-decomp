//! `quadtree_8` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-8`): the memory-card current-port error/free-space wrappers,
//! the free-space text formatter, the save-name copy and the ASCII save-title conversion.
//!
//! The `cPS2MemCard` layout, the gp-relative game object/string table pointers and the vtables
//! stay in guest RAM at their real addresses and layouts, reached through named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies' (same-unit calls
//! included). The returning wrappers keep the whole 64-bit `v0` of their callee (the `v73`
//! zero test is an unsigned 64-bit compare).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! passed on across calls; the old register-level bodies stay in `ssx3-game`):
//!
//! - `cPS2MemCard_SetState` (0x002c48c0): its `0xa0`-byte frame holds the 64-byte path buffer
//!   at `frame+0x00..frame+0x40` written by legacy `sprintf` (0x00417828, returning to
//!   0x002c4b80) in states 0x28/0x2c/0x30 and then passed as `a0` to legacy `AsyncFile_Load`
//!   (0x003df690, returning to 0x002c4b8c). Exact frontier: the `sprintf`-written 64-byte path
//!   buffer at `frame+0x00..frame+0x40` (plus its state-7 scan-head resume at 0x002c4e60).
//! - `cPS2MemCard_GetStatusString` (0x002c6128): its `0xd0`-byte frame holds the 64-unit
//!   (`0x80`-byte) UTF-16 buffer at `frame+0x00..frame+0x80`, written by legacy `UStr_Copy`
//!   (0x002c2508, return 0x002c623c) or legacy `UStr_FromAscii_2` (0x002c2540, return
//!   0x002c6250), cut at `frame+0x40` by the body, then passed as `a1` to legacy `UStr_Copy`
//!   (return 0x002c6260). Exact frontier: the legacy-written UTF-16 buffer at
//!   `frame+0x00..frame+0x80`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them, and incidental scratch register leftovers.
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_PORT_ERROR: u32 = 0x002c_51d0;
const GET_FREE_SPACE_FOR_PORT: u32 = 0x002c_5320;
const USTR_FROM_ASCII_2: u32 = 0x002c_2540;
const USTR_SPRINTF: u32 = 0x002c_26d0;
const USTR_TO_ASCII: u32 = 0x002c_2580;
const STRCPY: u32 = 0x0041_66f4;
const STR_HASH: u32 = 0x0031_7670;

// --- Guest layouts and constants. ---------------------------------------------------------------

/// `cPS2MemCard`: current port index (`+0x0c`), per-port stride `0x14`.
const MC_PORT: u32 = 0x0c;
const MC_PORT_STRIDE: u32 = 0x14;
const MC_PORTS: u32 = 0x17c;
const MC_PORT_INFO_STATUS: u32 = 0x08;
const MC_PORT_INFO_FORMATTED: u32 = 0x0c;

/// Port status word of an unformatted card, sign-extended as `lw` leaves it.
const MC_STATUS_NO_FORMAT: u64 = 0xffff_ffff_ffff_fffe;

/// The game object pointer at `gp - 0x848`, its string table at `+0x8c`, and the table's
/// vtable slot 0x20 (`{ i16 delta; i16; u32 fn }`) that localizes a key hash.
const MC_GAME_GP_OFF: u32 = 0x848;
const MC_GAME_STRINGS: u32 = 0x8c;
const MC_STRINGS_FIND: u32 = 0x20;
const MC_KEY_FREE: u32 = 0x0048_61f8;
const MC_BLANK_TEXT: u32 = 0x004a_3968;

/// Save-slot entry stride and directory-name offset from the entry base `+0x1a4`.
const MC_SLOT_STRIDE: u32 = 0x78;
const MC_ENTRIES: u32 = 0x1a4;
const MC_ENTRY_NAME: u32 = 0x0c;

/// ASCII title buffer in `cPS2MemCard`.
const MC_NAME: u32 = 0x58;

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

/// Localized string for the free-space key, or its blank-text fallback is handled by the caller.
fn localize_free_space(c: &mut Cpu) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let game = c.lw(gp.wrapping_sub(MC_GAME_GP_OFF));
    let strings = c.lw((game as u32).wrapping_add(MC_GAME_STRINGS));
    let vtable = c.lw((strings as u32).wrapping_add(4));
    let delta = c.lh((vtable as u32).wrapping_add(MC_STRINGS_FIND));
    let adjusted = sx((strings as u32).wrapping_add(delta as u32));
    let hash = call_full(c, STR_HASH, [sx(MC_KEY_FREE), 0, 0, 0, 0, 0, 0, 0])?;
    let find = c.lw((vtable as u32).wrapping_add(MC_STRINGS_FIND + 4)) as u32;
    call_full(c, find, [adjusted, hash, 0, 0, 0, 0, 0, 0])
}

fn blank_text(c: &mut Cpu, dst_full: u64) -> R<()> {
    let _ = call_full(
        c,
        USTR_FROM_ASCII_2,
        [dst_full, MC_BLANK_TEXT as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cPS2MemCard_v73 (0x2c5230). ---------------------------------------------------------------

/// `bool cPS2MemCard_v73(cPS2MemCard* self)` (0x2c5230): `GetPortError(self, self->port)` is
/// non-zero (the whole 64-bit `v0` compared unsigned against 0).
pub fn c_ps2_mem_card_v73(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let port = c.lw(this.wrapping_add(MC_PORT));
    let answer = call_full(c, GET_PORT_ERROR, [this_full, port, 0, 0, 0, 0, 0, 0])?;
    Ok((0u64 < answer) as u64)
}

// --- cPS2MemCard_GetFreeSpace (0x2c5338). ------------------------------------------------------

/// `int cPS2MemCard_GetFreeSpace(cPS2MemCard* self)` (0x2c5338):
/// `GetFreeSpaceForPort(self, self->port)`, whole 64-bit answer returned.
pub fn c_ps2_mem_card_get_free_space(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let port = c.lw(this.wrapping_add(MC_PORT));
    call_full(
        c,
        GET_FREE_SPACE_FOR_PORT,
        [this_full, port, 0, 0, 0, 0, 0, 0],
    )
}

// --- cPS2MemCard_GetFreeSpaceString (0x2c53e0). ------------------------------------------------

/// `void cPS2MemCard_GetFreeSpaceString(cPS2MemCard* self, int port, u16* dst)` (0x2c53e0): a
/// blank text unless the port's card is formatted with status 0; then the localized
/// "kT_MEMFreePS2" text formatted with the port's free space (a free space not greater than -1
/// as a signed 64-bit word shows as 0).
pub fn c_ps2_mem_card_get_free_space_string(
    c: &mut Cpu,
    this_full: u64,
    port_full: u64,
    dst_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let offset = (port_full as u32).wrapping_mul(MC_PORT_STRIDE);
    let level = this.wrapping_add(offset);
    let formatted = c.lw(level.wrapping_add(MC_PORTS + MC_PORT_INFO_FORMATTED)) != 0;
    if !formatted {
        return blank_text(c, dst_full);
    }
    let status = c.lw(level.wrapping_add(MC_PORTS + MC_PORT_INFO_STATUS));
    if status == MC_STATUS_NO_FORMAT {
        return blank_text(c, dst_full);
    }
    if status != 0 {
        return blank_text(c, dst_full);
    }
    let free_answer = call_full(
        c,
        GET_FREE_SPACE_FOR_PORT,
        [this_full, port_full, 0, 0, 0, 0, 0, 0],
    )?;
    let free = if (-1i64) < (free_answer as i64) {
        free_answer
    } else {
        0
    };
    let localized = localize_free_space(c)?;
    let _ = call_full(c, USTR_SPRINTF, [dst_full, localized, free, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_GetSaveName (0x2c54d0). -------------------------------------------------------

/// `char* cPS2MemCard_GetSaveName(cPS2MemCard* self, int slot, char* dst)` (0x2c54d0): copy the
/// slot's ASCII directory name (`self + slot * 0x78 + 0x1b0`) to `dst`; returns `strcpy`'s whole
/// 64-bit answer.
pub fn c_ps2_mem_card_get_save_name(
    c: &mut Cpu,
    this_full: u64,
    slot_full: u64,
    dst_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let slot = slot_full as u32;
    let offset = slot.wrapping_mul(MC_SLOT_STRIDE);
    let name = sx(offset
        .wrapping_add(this)
        .wrapping_add(MC_ENTRIES + MC_ENTRY_NAME));
    call_full(c, STRCPY, [dst_full, name, 0, 0, 0, 0, 0, 0])
}

// --- cPS2MemCard_v45 (0x2c5500). ---------------------------------------------------------------

/// `char* cPS2MemCard::v45(const wchar_t* title)` (0x2c5500): convert the wide `title` to the
/// ASCII save title at `self + 0x58`; returns `UStr_ToAscii`'s whole 64-bit answer.
pub fn c_ps2_mem_card_v45(c: &mut Cpu, this_full: u64, title_full: u64) -> R<u64> {
    let dst = sx((this_full as u32).wrapping_add(MC_NAME));
    call_full(c, USTR_TO_ASCII, [dst, title_full, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_c_ps2_mem_card_v73(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v73(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_get_free_space(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_free_space(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_get_free_space_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_free_space_string(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_get_save_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_save_name(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v45(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v45(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_5230, a_c_ps2_mem_card_v73, "cPS2MemCard_v73"),
    (
        0x002c_5338,
        a_c_ps2_mem_card_get_free_space,
        "cPS2MemCard_GetFreeSpace",
    ),
    (
        0x002c_53e0,
        a_c_ps2_mem_card_get_free_space_string,
        "cPS2MemCard_GetFreeSpaceString",
    ),
    (
        0x002c_54d0,
        a_c_ps2_mem_card_get_save_name,
        "cPS2MemCard_GetSaveName",
    ),
    (0x002c_5500, a_c_ps2_mem_card_v45, "cPS2MemCard_v45"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_8`).
    const GATE: u32 = DATA + 0x3ba0;
    const MAGIC: u32 = 0x5e26_0008;

    /// Private fixture range: DATA+0x174_0000 .. DATA+0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const MAIL_PORT_ERROR: u32 = CFG;
    const MAIL_FREE_SPACE: u32 = CFG + 0x08;
    const MAIL_FROM_ASCII: u32 = CFG + 0x10;
    const MAIL_SPRINTF: u32 = CFG + 0x18;
    const MAIL_TO_ASCII: u32 = CFG + 0x20;
    const MAIL_STRCPY: u32 = CFG + 0x28;
    const MAIL_STR_HASH: u32 = CFG + 0x30;
    const CARD: u32 = F + 0x1000;
    const DST: u32 = F + 0x4000;
    const GAME: u32 = F + 0x5000;
    const STRINGS: u32 = F + 0x6000;
    const VTABLE: u32 = F + 0x7000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $mail:expr, $fallback:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $fallback);
                }
                c.g[V0][0] = c.bus.read64($mail);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_get_port_error,
        MAIL_PORT_ERROR,
        ssx3_ee::s08::f_002c51d0__generated
    );
    gated_fake!(
        fake_get_free_space_for_port,
        MAIL_FREE_SPACE,
        ssx3_ee::s08::f_002c5320__generated
    );
    gated_fake!(
        fake_ustr_from_ascii,
        MAIL_FROM_ASCII,
        ssx3_ee::s08::f_002c2540__generated
    );
    gated_fake!(
        fake_ustr_sprintf,
        MAIL_SPRINTF,
        ssx3_ee::s08::f_002c26d0__generated
    );
    gated_fake!(
        fake_ustr_to_ascii,
        MAIL_TO_ASCII,
        ssx3_ee::s08::f_002c2580__generated
    );
    gated_fake!(
        fake_strcpy,
        MAIL_STRCPY,
        ssx3_ee::s15::f_004166f4__generated
    );
    gated_fake!(
        fake_str_hash,
        MAIL_STR_HASH,
        ssx3_ee::s10::f_00317670__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C51D0),
                fake_get_port_error,
                prev_cell(fake_get_port_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5320),
                fake_get_free_space_for_port,
                prev_cell(fake_get_free_space_for_port),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2540),
                fake_ustr_from_ascii,
                prev_cell(fake_ustr_from_ascii),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C26D0),
                fake_ustr_sprintf,
                prev_cell(fake_ustr_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2580),
                fake_ustr_to_ascii,
                prev_cell(fake_ustr_to_ascii),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fake_str_hash,
                prev_cell(fake_str_hash),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $gen:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $gen;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $adapter;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $gen:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $gen;
                f(c);
            }
            fn $new(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $adapter;
                f(c);
            }
        };
    }

    // --- cPS2MemCard_v73. ----------------------------------------------------------------------
    // Branches: single call path; port word at +0xc zero, 1, 2, 0x7fffffff, 0x80000000 and random
    // (sign-extended a1); GetPortError answer 0 / 1 / sign-bit / -1 / noncanonical high / random
    // (unsigned 64-bit > 0 test); a0 forwarded with high bits.

    pair!(
        old_v73,
        new_v73,
        ssx3_ee::s08::f_002c5230__generated,
        a_c_ps2_mem_card_v73
    );

    #[test]
    fn c_ps2_mem_card_v73_boundary() {
        fakes::boundary(old_v73, new_v73, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_5230);
            fill(c, &mut r, CARD, 0x80 / 4);
            let port = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x7fff_ffff,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CARD + MC_PORT, port);
            let answer = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                5 => 0x0000_0001_0000_0000,
                6 => 0x0000_0000_8000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_PORT_ERROR, answer);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_GetFreeSpace. -------------------------------------------------------------
    // Branches: single call path; port word at +0xc zero, 1, 2, 0x7fffffff, 0x80000000 and random;
    // GetFreeSpaceForPort answer 0 / 1 / sign-bit / noncanonical / random whole 64-bit returned;
    // a0 forwarded with high bits.

    pair!(
        old_get_free_space,
        new_get_free_space,
        ssx3_ee::s08::f_002c5338__generated,
        a_c_ps2_mem_card_get_free_space
    );

    #[test]
    fn c_ps2_mem_card_get_free_space_boundary() {
        fakes::boundary(old_get_free_space, new_get_free_space, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_5338);
            fill(c, &mut r, CARD, 0x80 / 4);
            let port = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x7fff_ffff,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CARD + MC_PORT, port);
            let answer = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_FREE_SPACE, answer);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_GetFreeSpaceString. -------------------------------------------------------
    // Branches: unformatted port (blank at 0x2c5444), formatted with status -2 (blank at
    // 0x2c5444), formatted with status 0 (free-space text: GetFreeSpaceForPort with whole this/
    // port lanes, signed 64-bit > -1 clamp of 0/1/-1/-2/i64-min/i64-max/high-positive/random,
    // StrHash key and whole hash, vtable delta adjustment with fn pointer read after StrHash,
    // UStr_Sprintf with whole dst, localized pointer and clamped free space), formatted with
    // another status (blank at 0x2c54b4); ports 0 and 1; high bits on this/port/dst; unwind not
    // reached by this boundary fixture.

    pair_void!(
        old_get_free_space_string,
        new_get_free_space_string,
        ssx3_ee::s08::f_002c53e0__generated,
        a_c_ps2_mem_card_get_free_space_string
    );

    #[test]
    fn c_ps2_mem_card_get_free_space_string_boundary() {
        fakes::boundary(
            old_get_free_space_string,
            new_get_free_space_string,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_53e0);
                fill(c, &mut r, CARD, 0x300 / 4);
                fill(c, &mut r, DST, 0x100 / 4);
                fill(c, &mut r, GAME, 0x100 / 4);
                fill(c, &mut r, STRINGS, 0x100 / 4);
                fill(c, &mut r, VTABLE, 0x100 / 4);
                let arm = seed % 4;
                let port = seed / 4 % 2;
                let level = CARD + MC_PORTS + port * MC_PORT_STRIDE;
                let formatted = if arm == 0 { 0 } else { 1 + (r.next_u32() % 9) };
                put32(c, level + MC_PORT_INFO_FORMATTED, formatted);
                let status = match arm {
                    0 => r.next_u32(),
                    1 => 0xffff_fffe,
                    2 => 0,
                    _ => match (seed / 8) % 4 {
                        0 => 1,
                        1 => 0xffff_fff6,
                        2 => 0x8000_0000,
                        _ => r.next_u32() | 1,
                    },
                };
                put32(c, level + MC_PORT_INFO_STATUS, status);
                let free = match (seed / 16) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => u64::MAX - 1,
                    4 => 0x8000_0000_0000_0000,
                    5 => 0x7fff_ffff_ffff_ffff,
                    6 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                put64(c, MAIL_FREE_SPACE, free);
                put64(c, MAIL_FROM_ASCII, full64(&mut r));
                put64(c, MAIL_SPRINTF, full64(&mut r));
                let hash = match (seed / 32) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_0000_0001,
                    _ => full64(&mut r),
                };
                put64(c, MAIL_STR_HASH, hash);
                put32(c, GAME_GP.wrapping_sub(MC_GAME_GP_OFF), GAME);
                put32(c, GAME + MC_GAME_STRINGS, STRINGS);
                put32(c, STRINGS + 4, VTABLE);
                let delta: i16 = match (seed / 7) % 5 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, VTABLE + MC_STRINGS_FIND, delta as u16);
                put32(c, VTABLE + MC_STRINGS_FIND + 4, fakes::FAKE + 0x20);
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(port, high_bits(&mut r, seed / 3));
                c.g[A2][0] = ptr_hi(DST, high_bits(&mut r, seed / 2));
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_GetSaveName. --------------------------------------------------------------
    // Branches: single call path; slots 0, 1, 2, 5, 0x7fffffff, 0x80000000 and random with high
    // bits (slot*0x78 + self + 0x1b0 sign-extended); strcpy receives whole dst in a0 and whole
    // 64-bit answer returned (0 / 1 / sign-bit / -1 / noncanonical / random).

    pair!(
        old_get_save_name,
        new_get_save_name,
        ssx3_ee::s08::f_002c54d0__generated,
        a_c_ps2_mem_card_get_save_name
    );

    #[test]
    fn c_ps2_mem_card_get_save_name_boundary() {
        fakes::boundary(old_get_save_name, new_get_save_name, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_54d0);
            fill(c, &mut r, CARD, 0x1000 / 4);
            fill(c, &mut r, DST, 0x100 / 4);
            let slot = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => 0x7fff_ffff,
                5 => 0x8000_0000,
                _ => r.next_u32(),
            };
            let answer = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_STRCPY, answer);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(slot, high_bits(&mut r, seed / 2));
            c.g[A2][0] = ptr_hi(DST, high_bits(&mut r, seed / 3));
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_v45. ----------------------------------------------------------------------
    // Branches: single call path; UStr_ToAscii receives self + 0x58 sign-extended in a0 and the
    // whole title pointer lane in a1; whole 64-bit answer returned (0 / 1 / sign-bit / -1 /
    // noncanonical / random).

    pair!(
        old_v45,
        new_v45,
        ssx3_ee::s08::f_002c5500__generated,
        a_c_ps2_mem_card_v45
    );

    #[test]
    fn c_ps2_mem_card_v45_boundary() {
        fakes::boundary(old_v45, new_v45, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_5500);
            fill(c, &mut r, CARD, 0x100 / 4);
            fill(c, &mut r, DST, 0x100 / 4);
            let answer = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_TO_ASCII, answer);
            let title = DST + 4 * (seed % 8);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(title, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

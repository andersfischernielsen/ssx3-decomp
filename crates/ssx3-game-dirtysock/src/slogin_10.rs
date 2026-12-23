//! `slogin_10` (dirtysock): the memory-card sync-result translators for commands 0x03, 0x04 and
//! 0x17, the idle step, and the CRC-32 state interface (`Crc32_IsInitialized`, `Crc32_Init`,
//! `Crc32_Update`, `Crc32_Final`, `Crc32_GetDigestSize`).
//!
//! All nine are leaf functions: no guest calls, no kernel services, no stack frame. The card
//! phase lives in the card state block reached through `gp + 0x1ae8`; the CRC state lives at its
//! fixed global address `0x0045_1518` (table pointer `+0`, digest descriptor `+4` / `+8`, running
//! CRC `+0xc`) and the finished inverted CRC in `gp + 0x2a2c`, all accessed through named offsets.
//! The whole 64-bit incoming lanes are kept because the old bodies compare the arguments as
//! 64-bit values (`Crc32_Update` checks the null buffer and the byte count whole, `Crc32_Final`
//! and `Crc32_GetDigestSize` check the out pointer whole).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, saved registers and stale v1/v0
//! temporaries, and event delivery in `Crc32_Update`'s loop (the check remains, but native code
//! charges no cycles so the boundary fixtures never make an event due). Kernel services: none.

use crate::abi::arg64;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::tagsunk_2::call_through;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp` word: the card state block.
const CARD_STATE_GP: u32 = 0x1ae8;

/// Word at card state `+4`: the phase of the card sequence in progress.
const CARD_PHASE: u32 = 0x04;

/// Answers of the card sync-result translators.
const SYNC_WRONG_PHASE: u64 = 0x12;
const SYNC_BAD_RESULT: u64 = 0x10;

/// `Crc32_Final`, the third method of the CRC-32 interface.
pub(crate) const CRC32_FINAL: u32 = 0x003f_b558;

/// CRC state (`0x0045_1518`): table pointer (`+0`), digest descriptor size (`+4`) and address
/// (`+8`), running CRC (`+0xc`).
const CRC_STATE: u32 = 0x0045_1518;
const CRC_STATE_SIZE: u32 = 0x4;
const CRC_STATE_PTR: u32 = 0x8;
const CRC_STATE_CRC: u32 = 0xc;

/// `gp` word: the finished (inverted) CRC global (`D_004A5B1C`, `gp + 0x2a2c`).
const CRC_GLOBAL_GP: u32 = 0x2a2c;

/// The digest size word the CRC interface reports and the state's status answers.
const CRC_DIGEST_SIZE: u64 = 4;
const CRC_OK: u64 = 0;
const CRC_ERR_NO_TABLE: u64 = 6;
const CRC_ERR_NULL: u64 = 2;

/// The loop head reported to an event delivered at `Crc32_Update`'s back edge.
const CRC_UPDATE_LOOP_HEAD: u32 = 0x003f_b508;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_slot(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Read the card state's phase word whole (sign-extended, as `lw` leaves it).
#[inline]
fn card_phase(c: &mut Cpu) -> u64 {
    let card = c.lw(gp_slot(c, CARD_STATE_GP)) as u32;
    c.lw(card.wrapping_add(CARD_PHASE))
}

// --- Memory-card sync results. -----------------------------------------------------------------

/// `int SLoginMc_SyncResult_Cmd03(int result)` (0x003f8b78): the card phase must be 3 (else
/// 0x12); results 0, 3 and 0x11 echo back, anything else is 0x10.
pub fn slogin_mc_sync_result_cmd03(c: &mut Cpu, result: u64) -> u64 {
    let phase = card_phase(c);
    if phase != 3 {
        return SYNC_WRONG_PHASE;
    }
    if result == 0 {
        return result;
    }
    if result == phase {
        return result;
    }
    if result != 0x11 {
        return SYNC_BAD_RESULT;
    }
    result
}

/// `int SLoginMc_SyncResult_Cmd04(int result)` (0x003f8bb0): the card phase must be 4 (else
/// 0x12); results 0, 3 and 0x11 echo back, anything else is 0x10.
pub fn slogin_mc_sync_result_cmd04(c: &mut Cpu, result: u64) -> u64 {
    let phase = card_phase(c);
    if phase != 4 {
        return SYNC_WRONG_PHASE;
    }
    if result == 0 || result == 3 || result == 0x11 {
        return result;
    }
    SYNC_BAD_RESULT
}

/// `int SLoginMc_SyncResult_Cmd17(int result)` (0x003f8be8): the card phase must be 0x17 (else
/// 0x12); results 0, 3, 4, 9 and 0x11 echo back, anything else is 0x10.
pub fn slogin_mc_sync_result_cmd17(c: &mut Cpu, result: u64) -> u64 {
    let phase = card_phase(c);
    if phase != 0x17 {
        return SYNC_WRONG_PHASE;
    }
    if result == 0 || result == 3 || result == 4 || result == 9 || result == 0x11 {
        return result;
    }
    SYNC_BAD_RESULT
}

/// `int SLoginMc_IdleStep(int result)` (0x003f8c30): accept any result while the card layer
/// idles and echo the whole register back.
pub fn slogin_mc_idle_step(result: u64) -> u64 {
    result
}

// --- CRC-32 state interface. -------------------------------------------------------------------

/// `int Crc32_IsInitialized(void)` (0x003f_b480): nonzero when the CRC state at `0x451518` has a
/// table pointer. The old body tests the sign-extended load unsigned against zero, which is the
/// nonzero word test in 64 bits.
pub fn crc32_is_initialized(c: &mut Cpu) -> u64 {
    let table = c.lw(CRC_STATE);
    (0u64 < table) as u64
}

/// `int Crc32_Init(void)` (0x003f_b490): return 6 without a table; otherwise set the running CRC
/// at state `+0xc` to all ones and return 0.
pub fn crc32_init_state(c: &mut Cpu) -> u64 {
    let table = c.lw(CRC_STATE);
    if table == 0 {
        return CRC_ERR_NO_TABLE;
    }
    c.sw(CRC_STATE.wrapping_add(CRC_STATE_CRC), 0xffff_ffffu64);
    CRC_OK
}

/// `int Crc32_Update(const u8* buf, u32 n)` (0x003f_b4c0): fold `n` bytes into the running CRC
/// `crc = (crc >> 8) ^ table[(crc ^ buf[i]) & 0xff]`. Returns 6 without a table, 2 for a null
/// buffer, else 0. The count comparison is the old unsigned 64-bit compare of the sign-extended
/// index against the whole incoming `a1` lane.
pub fn crc32_update_buffer(c: &mut Cpu, buf: u64, n: u64) -> u64 {
    let table = c.lw(CRC_STATE);
    if table == 0 {
        return CRC_ERR_NO_TABLE;
    }
    if buf == 0 {
        return CRC_ERR_NULL;
    }
    let table_base = table as u32;
    let mut crc = c.lw(CRC_STATE.wrapping_add(CRC_STATE_CRC)) as u32;
    if n != 0 {
        let mut i: u32 = 0;
        loop {
            let at = (buf as u32).wrapping_add(i);
            let byte = c.lbu(at) as u32;
            let index = ((crc ^ byte) & 0xff) << 2;
            let entry = c.lw(table_base.wrapping_add(index)) as u32;
            crc = (crc >> 8) ^ entry;
            i = i.wrapping_add(1);
            let more = sx(i) < n;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CRC_UPDATE_LOOP_HEAD);
            }
        }
    }
    c.sw(CRC_STATE.wrapping_add(CRC_STATE_CRC), crc as u64);
    CRC_OK
}

/// `int Crc32_Final(u32** out)` (0x003f_b558): return 6 without a table, 2 for a null out;
/// otherwise store the descriptor's address from [`crc32_descriptor`] and return 0.
pub fn crc32_final_out(c: &mut Cpu, out: u64) -> u64 {
    if out == 0 && c.lw(CRC_STATE) != 0 {
        return CRC_ERR_NULL;
    }
    match crc32_descriptor(c) {
        Ok(at) => {
            c.sw(out as u32, at as u64);
            CRC_OK
        }
        Err(error) => error,
    }
}

/// Complete the state's digest descriptor (`+4` = 4, `+8` = the global) and store the inverted CRC
/// into `gp + 0x2a2c`, in the old order. Returns the descriptor's address, or the error.
fn crc32_descriptor(c: &mut Cpu) -> Result<u32, u64> {
    if c.lw(CRC_STATE) == 0 {
        return Err(CRC_ERR_NO_TABLE);
    }
    let crc = c.lw(CRC_STATE.wrapping_add(CRC_STATE_CRC)) as u32;
    let global = gp_slot(c, CRC_GLOBAL_GP);
    c.sw(CRC_STATE.wrapping_add(CRC_STATE_PTR), global as u64);
    c.sw(CRC_STATE.wrapping_add(CRC_STATE_SIZE), CRC_DIGEST_SIZE);
    c.sw(global, (!crc) as u64);
    Ok(CRC_STATE.wrapping_add(CRC_STATE_SIZE))
}

/// End a checksum through its interface's third method, `finish`: the address of the digest
/// descriptor `{ size, address }`, or the error. The game's only interface has [`crc32_final_out`]
/// there; any other method gets the word at `slot` to store the address in.
pub(crate) fn finish_checksum(
    c: &mut Cpu,
    finish: u64,
    slot: u32,
) -> Result<Result<u32, u64>, Unwound> {
    if finish as u32 == CRC32_FINAL {
        return Ok(crc32_descriptor(c));
    }
    let error = call_through(c, finish, [sx(slot)])?;
    if error != 0 {
        return Ok(Err(error));
    }
    Ok(Ok(c.lw(slot) as u32))
}

/// `int Crc32_GetDigestSize(u32* out)` (0x003f_b5b0): return 6 without a table, 2 for a null
/// out; otherwise write `*out = 4` and return 0.
pub fn crc32_digest_size(c: &mut Cpu, out: u64) -> u64 {
    let table = c.lw(CRC_STATE);
    if table == 0 {
        return CRC_ERR_NO_TABLE;
    }
    if out == 0 {
        return CRC_ERR_NULL;
    }
    c.sw(out as u32, CRC_DIGEST_SIZE);
    CRC_OK
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_slogin_mc_sync_result_cmd03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_mc_sync_result_cmd03(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_slogin_mc_sync_result_cmd04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_mc_sync_result_cmd04(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_slogin_mc_sync_result_cmd17(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_mc_sync_result_cmd17(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_slogin_mc_idle_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_mc_idle_step(arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_crc32_is_initialized_003fb480(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crc32_is_initialized(c);
    done_u64(c, ra, v);
}

fn a_crc32_init_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crc32_init_state(c);
    done_u64(c, ra, v);
}

fn a_crc32_update_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crc32_update_buffer(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, v);
}

fn a_crc32_final_out(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crc32_final_out(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_crc32_digest_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crc32_digest_size(c, arg64(c, 0));
    done_u64(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003f_8b78,
        a_slogin_mc_sync_result_cmd03,
        "SLoginMc_SyncResult_Cmd03",
    ),
    (
        0x003f_8bb0,
        a_slogin_mc_sync_result_cmd04,
        "SLoginMc_SyncResult_Cmd04",
    ),
    (
        0x003f_8be8,
        a_slogin_mc_sync_result_cmd17,
        "SLoginMc_SyncResult_Cmd17",
    ),
    (0x003f_8c30, a_slogin_mc_idle_step, "SLoginMc_IdleStep"),
    (
        0x003f_b480,
        a_crc32_is_initialized_003fb480,
        "Crc32_IsInitialized",
    ),
    (0x003f_b490, a_crc32_init_state, "Crc32_Init"),
    (0x003f_b4c0, a_crc32_update_buffer, "Crc32_Update"),
    (0x003f_b558, a_crc32_final_out, "Crc32_Final"),
    (0x003f_b5b0, a_crc32_digest_size, "Crc32_GetDigestSize"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x2890;
    const MAGIC: u32 = 0x5e21_001a;
    const RESULT: u32 = DATA + 0x10000;

    // Card fixture: the state block and the gp slot that points at it.
    const CARD_STATE: u32 = DATA + 0x12000;

    // CRC fixture regions (private table/buffer/out) and the real CRC state global.
    const CRC_TABLE: u32 = DATA + 0x14000;
    const CRC_BUF: u32 = DATA + 0x15000;
    const CRC_OUT: u32 = DATA + 0x16000;

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    fn run_leaf(
        old: fn(&mut Cpu),
        new: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            new,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                c.bus.write32(GATE, MAGIC);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_SyncResult_Cmd03. ------------------------------------------------------------
    // Branches: phase != 3 (0x12; wrong phase 4, 0x17, 0 and sign-extended negative words),
    // phase == 3 with result 0, 3, 0x11 (echo), other low words (0x10) and a high-word-only
    // difference (0x1_0000_0003, 0x10).

    result_pair!(
        old_sync_cmd03,
        new_sync_cmd03,
        ssx3_ee::s14::f_003f8b78__generated,
        a_slogin_mc_sync_result_cmd03
    );

    #[test]
    fn slogin_mc_sync_result_cmd03_boundary() {
        run_leaf(
            old_sync_cmd03,
            new_sync_cmd03,
            0x003f_8b78,
            120,
            &|c, r, seed| {
                let phase: u32 = if seed % 7 == 0 {
                    [4u32, 0xffff_ffff, 0x17, 0, 2, 0xffff_fffe][(seed % 6) as usize]
                } else {
                    3
                };
                let result: u64 = match seed % 10 {
                    0 => 0,
                    1 => 3,
                    2 => 0x11,
                    3 => 1,
                    4 => 0x10,
                    5 => 0x1_0000_0003,
                    6 => 0x12,
                    7 => 0xffff_ffff,
                    8 => (r.next_u32() as u64) | (1u64 << 32),
                    _ => r.next_u32() as u64,
                };
                c.bus.write32(GAME_GP + CARD_STATE_GP, CARD_STATE);
                c.bus.write32(CARD_STATE.wrapping_add(CARD_PHASE), phase);
                c.g[A0][0] = result;
            },
        );
    }

    // --- SLoginMc_SyncResult_Cmd04. ------------------------------------------------------------
    // Branches: phase != 4 (0x12; phases 3, 0x17, 0 and negative words), phase == 4 with result
    // 0, 3, 0x11 (echo), other low words (0x10) and a high-word-only difference (0x1_0000_0003).

    result_pair!(
        old_sync_cmd04,
        new_sync_cmd04,
        ssx3_ee::s14::f_003f8bb0__generated,
        a_slogin_mc_sync_result_cmd04
    );

    #[test]
    fn slogin_mc_sync_result_cmd04_boundary() {
        run_leaf(
            old_sync_cmd04,
            new_sync_cmd04,
            0x003f_8bb0,
            120,
            &|c, r, seed| {
                let phase: u32 = if seed % 7 == 0 {
                    [3u32, 0xffff_ffff, 0x17, 0, 2, 0xffff_fffe][(seed % 6) as usize]
                } else {
                    4
                };
                let result: u64 = match seed % 10 {
                    0 => 0,
                    1 => 3,
                    2 => 0x11,
                    3 => 1,
                    4 => 0x10,
                    5 => 0x1_0000_0003,
                    6 => 0x12,
                    7 => 0xffff_ffff,
                    8 => (r.next_u32() as u64) | (1u64 << 32),
                    _ => r.next_u32() as u64,
                };
                c.bus.write32(GAME_GP + CARD_STATE_GP, CARD_STATE);
                c.bus.write32(CARD_STATE.wrapping_add(CARD_PHASE), phase);
                c.g[A0][0] = result;
            },
        );
    }

    // --- SLoginMc_SyncResult_Cmd17. ------------------------------------------------------------
    // Branches: phase != 0x17 (0x12; phases 4, 3, 0 and negative words), phase == 0x17 with
    // result 0, 3, 4, 9, 0x11 (echo), other low words (0x10) and a high-word-only difference
    // (0x1_0000_0009, 0x10).

    result_pair!(
        old_sync_cmd17,
        new_sync_cmd17,
        ssx3_ee::s14::f_003f8be8__generated,
        a_slogin_mc_sync_result_cmd17
    );

    #[test]
    fn slogin_mc_sync_result_cmd17_boundary() {
        run_leaf(
            old_sync_cmd17,
            new_sync_cmd17,
            0x003f_8be8,
            120,
            &|c, r, seed| {
                let phase: u32 = if seed % 7 == 0 {
                    [4u32, 0xffff_ffff, 3, 0, 2, 0xffff_fffe][(seed % 6) as usize]
                } else {
                    0x17
                };
                let result: u64 = match seed % 12 {
                    0 => 0,
                    1 => 3,
                    2 => 4,
                    3 => 9,
                    4 => 0x11,
                    5 => 1,
                    6 => 0x10,
                    7 => 0x1_0000_0009,
                    8 => 0x12,
                    9 => 0xffff_ffff,
                    10 => (r.next_u32() as u64) | (1u64 << 32),
                    _ => r.next_u32() as u64,
                };
                c.bus.write32(GAME_GP + CARD_STATE_GP, CARD_STATE);
                c.bus.write32(CARD_STATE.wrapping_add(CARD_PHASE), phase);
                c.g[A0][0] = result;
            },
        );
    }

    // --- SLoginMc_IdleStep. --------------------------------------------------------------------
    // The single straight-line identity path over full 64-bit arguments (small, negative,
    // high-word-only and random values).

    result_pair!(
        old_idle_step,
        new_idle_step,
        ssx3_ee::s14::f_003f8c30__generated,
        a_slogin_mc_idle_step
    );

    #[test]
    fn slogin_mc_idle_step_boundary() {
        run_leaf(
            old_idle_step,
            new_idle_step,
            0x003f_8c30,
            64,
            &|c, r, seed| {
                let result: u64 = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x1_0000_0000,
                    4 => sx(r.next_u32()),
                    _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                };
                c.g[A0][0] = result;
            },
        );
    }

    // --- Crc32_IsInitialized. ------------------------------------------------------------------
    // Branches: zero table pointer (returns 0), an ordinary table pointer (returns 1) and a
    // negative sign-extended word (returns 1 under the unsigned 64-bit test).

    result_pair!(
        old_crc_is_initialized,
        new_crc_is_initialized,
        ssx3_ee::s15::f_003fb480__generated,
        a_crc32_is_initialized_003fb480
    );

    #[test]
    fn crc32_is_initialized_boundary() {
        run_leaf(
            old_crc_is_initialized,
            new_crc_is_initialized,
            0x003f_b480,
            48,
            &|c, r, seed| {
                let table: u32 = match seed % 4 {
                    0 => 0,
                    1 => CRC_TABLE,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 4,
                };
                c.bus.write32(CRC_STATE, table);
            },
        );
    }

    // --- Crc32_Init. ---------------------------------------------------------------------------
    // Branches: null table pointer (returns 6, leaves the running CRC untouched) and a table
    // pointer (sets the running CRC at `+0xc` to all ones and returns 0).

    result_pair!(
        old_crc_init,
        new_crc_init,
        ssx3_ee::s15::f_003fb490__generated,
        a_crc32_init_state
    );

    #[test]
    fn crc32_init_state_boundary() {
        run_leaf(
            old_crc_init,
            new_crc_init,
            0x003f_b490,
            48,
            &|c, r, seed| {
                c.bus
                    .write32(CRC_STATE, if seed % 3 == 0 { 0 } else { CRC_TABLE });
                c.bus
                    .write32(CRC_STATE.wrapping_add(CRC_STATE_CRC), r.next_u32());
            },
        );
    }

    // --- Crc32_Update. -------------------------------------------------------------------------
    // Branches: null table (returns 6), null buffer on the whole 64-bit lane (returns 2),
    // n == 0 (store only; the running CRC reloads and rewrites), and loops of 1..8 bytes over a
    // random table (each index masked to 8 bits, sign-extended table entries XORed). A
    // high-word-only buffer pointer (low word 0) exercises the full 64-bit null-buffer compare
    // and reads address 0..n. Event delivery is not reached (no cycle charges).

    result_pair!(
        old_crc_update,
        new_crc_update,
        ssx3_ee::s15::f_003fb4c0__generated,
        a_crc32_update_buffer
    );

    #[test]
    fn crc32_update_buffer_boundary() {
        run_leaf(
            old_crc_update,
            new_crc_update,
            0x003f_b4c0,
            120,
            &|c, r, seed| {
                c.bus
                    .write32(CRC_STATE, if seed % 9 == 0 { 0 } else { CRC_TABLE });
                c.bus
                    .write32(CRC_STATE.wrapping_add(CRC_STATE_CRC), r.next_u32());
                fill(c, r, CRC_TABLE, 256);
                fill(c, r, CRC_BUF, 8);
                let buf: u64 = match seed % 11 {
                    0 => 0,
                    1 => (1u64 << 32) | CRC_BUF as u64,
                    2 => 1u64 << 32,
                    _ => CRC_BUF as u64,
                };
                let n: u64 = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 7,
                    6 => 8,
                    7 => 16,
                    8 => 5,
                    _ => (seed % 8) as u64,
                };
                c.g[A0][0] = buf;
                c.g[A1][0] = n;
            },
        );
    }

    // --- Crc32_Final. --------------------------------------------------------------------------
    // Branches: null table (returns 6), null out on the whole 64-bit lane (returns 2), and a
    // normal completion with the table pointer, descriptor stores, inverted global store and
    // out pointer in the old order; out with a high word set, aliasing the state's pointer word
    // (`state+8`), aliasing the global `gp+0x2a2c` and a plain out word.

    result_pair!(
        old_crc_final,
        new_crc_final,
        ssx3_ee::s15::f_003fb558__generated,
        a_crc32_final_out
    );

    #[test]
    fn crc32_final_out_boundary() {
        run_leaf(
            old_crc_final,
            new_crc_final,
            0x003f_b558,
            120,
            &|c, r, seed| {
                c.bus
                    .write32(CRC_STATE, if seed % 5 == 0 { 0 } else { CRC_TABLE });
                c.bus
                    .write32(CRC_STATE.wrapping_add(CRC_STATE_CRC), r.next_u32());
                c.bus.write32(GAME_GP + CRC_GLOBAL_GP, r.next_u32());
                let out: u64 = match seed % 7 {
                    0 => 0,
                    1 => (1u64 << 32) | CRC_OUT as u64,
                    2 => CRC_STATE.wrapping_add(CRC_STATE_PTR) as u64,
                    3 => (GAME_GP + CRC_GLOBAL_GP) as u64,
                    _ => CRC_OUT as u64,
                };
                c.g[A0][0] = out;
            },
        );
    }

    // --- Crc32_GetDigestSize. ------------------------------------------------------------------
    // Branches: null table (returns 6), null out on the whole 64-bit lane (returns 2), and a
    // normal completion storing 4 at the out pointer (plain, high word set, and aliasing the
    // CRC state's table word, which was read before the store).

    result_pair!(
        old_crc_digest,
        new_crc_digest,
        ssx3_ee::s15::f_003fb5b0__generated,
        a_crc32_digest_size
    );

    #[test]
    fn crc32_digest_size_boundary() {
        run_leaf(
            old_crc_digest,
            new_crc_digest,
            0x003f_b5b0,
            96,
            &|c, _r, seed| {
                c.bus
                    .write32(CRC_STATE, if seed % 4 == 0 { 0 } else { CRC_TABLE });
                let out: u64 = match seed % 6 {
                    0 => 0,
                    1 => (1u64 << 32) | CRC_OUT as u64,
                    2 => CRC_STATE as u64,
                    3 => (1u64 << 32) | CRC_STATE as u64,
                    _ => CRC_OUT as u64,
                };
                c.g[A0][0] = out;
            },
        );
    }
}

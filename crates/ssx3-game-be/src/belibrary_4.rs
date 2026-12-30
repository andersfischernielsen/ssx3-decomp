//! `belibrary_4` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-belibrary-4`): the bolt-DB refresh and character-table count helpers, the
//! equip-flag restore, the global-DB wrappers, the save deserializer, the rider bolt-map
//! initializer, the bolt-state address getter and the available-bolt counter.
//!
//! The bolt profile records (`0x4a6ca8`, profile stride `0x9b50`, character stride `0xf88`),
//! their lookup pointer at `+0x288` and 4-byte flag entries at `+0x290` (flags halfword at `+2`),
//! the save destination blocks (`0x5305b0`, `0x535b20`, `0x4b07f8`, `0x4ba348`, `0x5308b8`) and
//! the bolt DB header at `0x4a6750` stay in guest RAM at their real layouts through the named
//! offsets below. Calls into code that is still register-level stay `call_full` calls by
//! address with whole 64-bit argument lanes (same-unit calls included, so the call logs match
//! the generated bodies'). The lookup itself (`mpBoltsMap`, "Profile Bolts Map") is typed state,
//! read through `ssx3_game_base::profile_bolts`; `Bolts_PrepareForGame`'s loops have no event
//! back-edges. The deserializer keeps the old `ld`/`sd` and
//! `ldl`/`ldr`/`sdl`/`sdr`/`lwl`/`lwr` copy grouping, including preserving bytes outside an
//! unaligned range in both touched aligned words.
//!
//! `BEBoltInt_GetRiderBoltState` (0x0014add8) and `BEBoltInt_CharRecordCall52368` (0x0014b1b0)
//! take the rider's profile and character from the owned core
//! `belibrary::rider_profile_and_char_value` (no stack word lent to a register-level callee).
//! `BEBoltInt_SetBoltEquipped` (0x0014afb0) snapshots the character's bolt table in a Rust array
//! (restored word by word on refusal, instead of the two `memcpy` calls) and gets the validation
//! result and its `changed` word from the owned core
//! `beintecon_2::validate_exclusive_bolts_value`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them (including the old
//! singleton getters' and virtual slot-2 discard sites' stale lanes), `mult` LO/HI leftovers,
//! and the private stack buffers of the held entries. Kernel services: none.

use crate::abi::set_ret;
use crate::beintecon_2::{be_test_char_profile_bolt_flags, validate_exclusive_bolts_value};
use crate::belibrary::rider_profile_and_char_value;
use crate::call::{Unwound, VSlot};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::profile_bolts::{bolt_slot, bolt_slot_at};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLTS_GET_CHAR_TABLE3: u32 = 0x0014_dc10;
const BOLTS_GET_CHAR_TABLE3_COUNT: u32 = 0x0014_dc00;
const BOLTS_BUILD_GAME_BOLTS: u32 = 0x0014_c7a0;
const BOLTS_INDEX_BOLTS_BY_CHAR: u32 = 0x0014_c2b0;
const BOLTS_INDEX_TABLE2_BY_CHAR: u32 = 0x0014_c320;
const BOLTS_INDEX_TABLE3_BY_CHAR: u32 = 0x0014_c3c8;
const BOLTS_INDEX_TABLE4_BY_CHAR: u32 = 0x0014_c488;
const BOLTS_LOAD_DB: u32 = 0x0014_c6a0;
const BOLTS_PREPARE_FOR_GAME: u32 = 0x0014_d068;
const BE_GET_CHAR_PROFILE_DATA: u32 = 0x0014_ad28;
const BE_SET_CHAR_PROFILE_BOLT_EQUIPPED: u32 = 0x0015_1c90;
const BE_ENSURE_DEFAULT_BOLTS_EQUIPPED: u32 = 0x0015_21f0;
const BE_INIT_CHAR_PROFILE_BOLT_MAP: u32 = 0x0015_1a88;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;
const BENEW_RACE_GET_INSTANCE: u32 = 0x0014_48d8;
const BENEW_PLAYER_GET_INSTANCE: u32 = 0x0014_5970;
const BEBAGT_GET_INSTANCE: u32 = 0x0014_f900;
const BEMISSION_GET_INSTANCE: u32 = 0x0015_32a0;
const BESCORE_GET_INSTANCE: u32 = 0x0015_4948;
const BECHAR_GET_INSTANCE: u32 = 0x0014_7f78;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004A6CA8`: the three profile records.
const BOLT_PROFILE_LIB: u32 = 0x004a_6ca8;
const BOLT_PROFILE_STRIDE: u32 = 0x9b50;
const BOLT_CHARACTER_STRIDE: u32 = 0x0f88;
/// Character bolt record fields.
const RECORD_LOOKUP: u32 = 0x288;
const RECORD_COUNT: u32 = 0x28c;
const RECORD_ENTRIES: u32 = 0x290;
const ENTRY_FLAGS: u32 = 0x02;
const ENTRY_STRIDE: u32 = 4;
const FLAG_UNLOCKED: u32 = 0x04;
const FLAG_EQUIPPED: u32 = 0x10;
/// The forced bolt slot whose entry is always marked equipped.
const FORCED_SLOT_LOOKUP_OFF: u32 = 8;

/// The flag entries are `0x20d` words (`0x834` bytes) from `RECORD_ENTRIES`; the record's bolt id
/// lookup pointer is at `RECORD_LOOKUP`.
const RECORD_ENTRY_WORDS: u32 = 0x20d;

/// `Bolts_GetCharTable3` / `4` row count tables.
const CHAR_TABLE3_COUNTS: u32 = 0x2fc;
const CHAR_TABLE4_COUNTS: u32 = 0x3ec;

/// `D_004A6750`: the global bolt database.
const BOLT_DB_BASE: u32 = 0x004a_6750;
/// Available-bolt record stride and its variant byte at `+1`.
const BOLT_STRIDE: u32 = 0x38;
const BOLT_VARIANT: u32 = 0x01;

/// Save destination blocks and the two character ids in `cBELibrary_playerDB`.
const DESER_RACE_DB: u32 = 0x0053_05b0;
const DESER_PLAYER_DB: u32 = 0x0053_5b20;
const DESER_PROFILE_SECOND: u32 = 0x004b_07f8;
const DESER_RULES_BLOCK: u32 = 0x004b_a348;
const DESER_RULES_OPTIONS: u32 = 0x0053_08b8;
const DESER_PLAYER_ID0: u32 = 0x11;
const DESER_PLAYER_ID1: u32 = 0x2d;

/// Save block sizes and source offsets.
const RACE_BYTES: u32 = 0x4c;
const RACE_LOOP_BYTES: u32 = RACE_BYTES - 12;
const PLAYER_BYTES: u32 = 0xa8;
const PLAYER_LOOP_BYTES: u32 = PLAYER_BYTES - 8;
const PLAYER_SRC: u32 = RACE_BYTES;
const PROFILE_BYTES: u32 = 0x0f88;
const PROFILE_LOOP_BYTES: u32 = PROFILE_BYTES - 8;
const PROFILE0_SRC: u32 = PLAYER_SRC + PLAYER_BYTES;
const PROFILE1_SRC: u32 = PROFILE0_SRC + PROFILE_BYTES;
const RULES_BYTES: u32 = 0x9b50;
const RULES_LOOP_BYTES: u32 = RULES_BYTES - 16;
const RULES_SRC: u32 = PROFILE1_SRC;
const RULES_SRC_WITH_SECOND: u32 = PROFILE1_SRC + PROFILE_BYTES;
const OPTIONS_SRC_OFF: u32 = RULES_BYTES;

/// Interface object vtable pointer and slot-2 (`discard`) entry at `vt+0x10`.
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_DISCARD_SLOT_OFFSET: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The 8 bytes at unaligned `a` (the old `ldl a+7` / `ldr a` pair).
#[inline]
fn load64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    let lo = c.bus.read64(aligned);
    if k == 0 {
        lo
    } else {
        let hi = c.bus.read64(aligned.wrapping_add(8));
        (lo >> k) | (hi << (64 - k))
    }
}

/// Store the 8 bytes at unaligned `a` (the old `sdl a+7` / `sdr a` pair), preserving the
/// bytes outside the range in both touched aligned words.
#[inline]
fn store64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    if k == 0 {
        c.bus.write64(aligned, v);
    } else {
        let lo = c.bus.read64(aligned);
        let hi = c.bus.read64(aligned.wrapping_add(8));
        let mask = (1u64 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (64 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write64(aligned.wrapping_add(8), new_hi);
        c.bus.write64(aligned, new_lo);
    }
}

/// The 4 bytes at unaligned `a` (the old `lwl a+3` / `lwr a` pair).
#[inline]
fn load32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let k = (a & 3) * 8;
    let aligned = a & !3;
    let lo = c.bus.read32(aligned);
    if k == 0 {
        lo
    } else {
        let hi = c.bus.read32(aligned.wrapping_add(4));
        (lo >> k) | (hi << (32 - k))
    }
}

/// Store the 4 bytes at unaligned `a` (the old `swl a+3` / `swr a` pair), preserving the
/// bytes outside the range in both touched aligned words.
#[inline]
fn store32_unaligned(c: &mut Cpu, a: u32, v: u32) {
    let k = (a & 3) * 8;
    let aligned = a & !3;
    if k == 0 {
        c.bus.write32(aligned, v);
    } else {
        let lo = c.bus.read32(aligned);
        let hi = c.bus.read32(aligned.wrapping_add(4));
        let mask = (1u32 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (32 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write32(aligned.wrapping_add(4), new_hi);
        c.bus.write32(aligned, new_lo);
    }
}

/// Copy `bytes` (a multiple of 0x20) from `src` to `dst` with the old aligned or unaligned
/// loop shape, checking events at `unaligned_head`/`aligned_head` on the back edge.
fn copy_block(
    c: &mut Cpu,
    mut src: u32,
    mut dst: u32,
    bytes: u32,
    unaligned_head: u32,
    aligned_head: u32,
) {
    let aligned = (src | dst) & 7 == 0;
    let end = src.wrapping_add(bytes);
    if aligned {
        loop {
            let w0 = c.bus.read64(src);
            let w1 = c.bus.read64(src.wrapping_add(0x08));
            let w2 = c.bus.read64(src.wrapping_add(0x10));
            let w3 = c.bus.read64(src.wrapping_add(0x18));
            c.bus.write64(dst, w0);
            c.bus.write64(dst.wrapping_add(0x08), w1);
            c.bus.write64(dst.wrapping_add(0x10), w2);
            c.bus.write64(dst.wrapping_add(0x18), w3);
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, aligned_head);
            }
        }
    } else {
        loop {
            let w0 = load64_unaligned(c, src);
            let w1 = load64_unaligned(c, src.wrapping_add(0x08));
            let w2 = load64_unaligned(c, src.wrapping_add(0x10));
            let w3 = load64_unaligned(c, src.wrapping_add(0x18));
            store64_unaligned(c, dst, w0);
            store64_unaligned(c, dst.wrapping_add(0x08), w1);
            store64_unaligned(c, dst.wrapping_add(0x10), w2);
            store64_unaligned(c, dst.wrapping_add(0x18), w3);
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, unaligned_head);
            }
        }
    }
}

/// `getter()` then the interface object's virtual slot 2 (`vt+0x10`) with `this = obj + delta`.
fn discard_interface(c: &mut Cpu, getter: u32) -> R<()> {
    let obj = call_full(c, getter, [0; 8])?;
    let vt = c.lw((obj as u32).wrapping_add(IFACE_VTABLE)) as u32;
    let slot = VSlot::read(c, vt as u64, IFACE_DISCARD_SLOT_OFFSET);
    let _ = call_full(c, slot.func as u32, [slot.this(obj), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Bolts_PrepareForGame (0x0014d068). -------------------------------------------------------

/// `void Bolts_PrepareForGame(BoltsLib* self)` (0x0014d068): for each of the three profiles
/// and ten characters mark the profile's flag entries with bit `0x10` when the entry already
/// has bit `0x4` (each entry is re-read and only written when unlocked), mark the lookup entries
/// required by the character's table-3 rule rows (row `a` must be unlocked and valid; its `b`
/// entry, when `b >= 0` and valid, gains `0x10`), and force lookup slot 4 equipped. Then rebuild
/// the DB and its four character indexes.
pub fn bolts_prepare_for_game(c: &mut Cpu, this: u64) -> R<()> {
    for profile in 0..3u32 {
        for character in 0..10u32 {
            let table = call_full(
                c,
                BOLTS_GET_CHAR_TABLE3,
                [this, character as u64, 0, 0, 0, 0, 0, 0],
            )? as u32;
            let count = call_full(
                c,
                BOLTS_GET_CHAR_TABLE3_COUNT,
                [this, character as u64, 0, 0, 0, 0, 0, 0],
            )?;
            let record = BOLT_PROFILE_LIB
                .wrapping_add(profile.wrapping_mul(BOLT_PROFILE_STRIDE))
                .wrapping_add(character.wrapping_mul(BOLT_CHARACTER_STRIDE));

            let mut remaining = c.lw(record.wrapping_add(RECORD_COUNT)) as i64;
            let mut entry = record.wrapping_add(RECORD_ENTRIES);
            if remaining > 0 {
                loop {
                    let flags = c.lhu(entry.wrapping_add(ENTRY_FLAGS)) as u32;
                    if (flags & FLAG_UNLOCKED) != 0 {
                        c.sh(
                            entry.wrapping_add(ENTRY_FLAGS),
                            (flags | FLAG_EQUIPPED) as u64,
                        );
                    }
                    remaining -= 1;
                    entry = entry.wrapping_add(ENTRY_STRIDE);
                    if remaining == 0 {
                        break;
                    }
                }
            }

            if (count as i64) > 0 {
                let mut rows_remaining = count;
                let mut row = table;
                loop {
                    let lookup = c.lw(record.wrapping_add(RECORD_LOOKUP)) as u32;
                    let a = c.lh(row.wrapping_add(4)) as u32;
                    let a_index = bolt_slot(c, lookup, a);
                    let a_entry = if a_index < 0 {
                        0
                    } else {
                        record
                            .wrapping_add(RECORD_ENTRIES)
                            .wrapping_add((a_index as u32).wrapping_shl(2))
                    };
                    let a_flags = c.lhu(a_entry.wrapping_add(ENTRY_FLAGS)) as u32;
                    if (a_flags & FLAG_UNLOCKED) != 0 {
                        let b_full = c.lh(row.wrapping_add(6));
                        if (b_full as i64) >= 0 {
                            let lookup = c.lw(record.wrapping_add(RECORD_LOOKUP)) as u32;
                            let b_index = bolt_slot(c, lookup, b_full as u32);
                            let b_entry = if b_index < 0 {
                                0
                            } else {
                                record
                                    .wrapping_add(RECORD_ENTRIES)
                                    .wrapping_add((b_index as u32).wrapping_shl(2))
                            };
                            let b_flags = c.lhu(b_entry.wrapping_add(ENTRY_FLAGS)) as u32;
                            c.sh(
                                b_entry.wrapping_add(ENTRY_FLAGS),
                                (b_flags | FLAG_EQUIPPED) as u64,
                            );
                        }
                    }
                    rows_remaining = sx((rows_remaining as u32).wrapping_sub(1)) as u64;
                    row = row.wrapping_add(8);
                    if rows_remaining == 0 {
                        break;
                    }
                }
            }

            let lookup = c.lw(record.wrapping_add(RECORD_LOOKUP)) as u32;
            let index = bolt_slot_at(c, lookup.wrapping_add(FORCED_SLOT_LOOKUP_OFF));
            let forced = if index < 0 {
                0
            } else {
                record
                    .wrapping_add(RECORD_ENTRIES)
                    .wrapping_add((index as u32).wrapping_shl(2))
            };
            let flags = c.lhu(forced.wrapping_add(ENTRY_FLAGS)) as u32;
            c.sh(
                forced.wrapping_add(ENTRY_FLAGS),
                (flags | FLAG_EQUIPPED) as u64,
            );
        }
    }
    let _ = call_full(c, BOLTS_BUILD_GAME_BOLTS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_BOLTS_BY_CHAR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_TABLE2_BY_CHAR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_TABLE3_BY_CHAR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_TABLE4_BY_CHAR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Bolts_GetCharTable3Count / Bolts_GetCharTable4Count (0x0014dc00 / 0x0014dc40). -----------

/// `int Bolts_GetCharTable3Count(BoltsLib* self, int character)` (0x0014dc00): the word at
/// `self + character * 4 + 0x2fc`, sign-extended.
pub fn bolts_get_char_table3_count(c: &mut Cpu, this: u32, character: u32) -> u32 {
    let at = this.wrapping_add(character.wrapping_shl(2));
    c.lw(at.wrapping_add(CHAR_TABLE3_COUNTS)) as u32
}

/// `int Bolts_GetCharTable4Count(BoltsLib* self, int character)` (0x0014dc40): the word at
/// `self + character * 4 + 0x3ec`, sign-extended.
pub fn bolts_get_char_table4_count(c: &mut Cpu, this: u32, character: u32) -> u32 {
    let at = this.wrapping_add(character.wrapping_shl(2));
    c.lw(at.wrapping_add(CHAR_TABLE4_COUNTS)) as u32
}

// --- BEBoltInt_RestoreAllEquipFlags (0x0014af10). ----------------------------------------------

/// `void BEBoltInt_RestoreAllEquipFlags(void)` (0x0014af10): for each of the three profiles
/// and ten characters, every flag entry (count at `+0x28c`, 4-byte entries from `+0x290`, flags
/// halfword at `+2`) has bit `0x10` set when bit `0x4` is set and cleared otherwise. Returns
/// the final loop comparison word (`0`) the old epilogue left in `v0`.
pub fn be_bolt_int_restore_all_equip_flags_2(c: &mut Cpu) -> u32 {
    for profile in 0..3u32 {
        for character in 0..10u32 {
            let record = BOLT_PROFILE_LIB
                .wrapping_add(profile.wrapping_mul(BOLT_PROFILE_STRIDE))
                .wrapping_add(character.wrapping_mul(BOLT_CHARACTER_STRIDE));
            let mut remaining = c.lw(record.wrapping_add(RECORD_COUNT)) as i64;
            let mut entry = record.wrapping_add(RECORD_ENTRIES);
            if remaining > 0 {
                loop {
                    let flags = c.lhu(entry.wrapping_add(ENTRY_FLAGS)) as u32;
                    let next = if (flags & FLAG_UNLOCKED) != 0 {
                        flags | FLAG_EQUIPPED
                    } else {
                        flags & !FLAG_EQUIPPED
                    };
                    c.sh(entry.wrapping_add(ENTRY_FLAGS), next as u64);
                    remaining -= 1;
                    entry = entry.wrapping_add(ENTRY_STRIDE);
                    if remaining == 0 {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0014_af58);
                    }
                }
            }
            if character + 1 < 10 && event_due(c) {
                deliver_event_here(c, 0x0014_af38);
            }
        }
        if profile + 1 < 3 && event_due(c) {
            deliver_event_here(c, 0x0014_af28);
        }
    }
    0
}

// --- Bolts_LoadGlobalDB / Bolts_PrepareGameDB (0x0014bd78 / 0x0014bd98). ------------------------

/// `void Bolts_LoadGlobalDB(void)` (0x0014bd78): `Bolts_LoadDB(0x4a6750)`.
pub fn bolts_load_global_db(c: &mut Cpu) -> R<()> {
    let _ = call_full(c, BOLTS_LOAD_DB, [BOLT_DB_BASE as u64, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void Bolts_PrepareGameDB(void)` (0x0014bd98): `Bolts_PrepareForGame(0x4a6750)`.
pub fn bolts_prepare_game_db(c: &mut Cpu) -> R<()> {
    let _ = call_full(
        c,
        BOLTS_PREPARE_FOR_GAME,
        [BOLT_DB_BASE as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- BELibrary_DeserializeSave (0x0014a5e0). ---------------------------------------------------

/// `BELibrary_DeserializeSave` / `cBELibrary_readFromData` (0x0014a5e0): copy the race block
/// (`0x4c`), discard the race interface; the player block (`0xa8`), discard the player
/// interface; the first player's profile block (`0xf88`) into
/// `profileLib[playerDB[0].cCharacterID]`; the second player's profile block into
/// `D_004B07F8[playerDB[1].cCharacterID]` when that id is not negative; the rules block
/// (`0x9b50`) into `D_004BA348` and its `0x20` rule options into `cBERules_mRules`; then discard
/// the BAGT, mission, score and character interfaces. Every block is copied by the old aligned
/// or unaligned loop with its tail handled at the same point.
pub fn be_library_deserialize_save(c: &mut Cpu, data: u64) -> R<()> {
    let data = data as u32;

    // Race block (0x40 loop + 12-byte tail), then the race interface's slot 2.
    copy_block(
        c,
        data,
        DESER_RACE_DB,
        RACE_LOOP_BYTES,
        0x0014_a630,
        0x0014_a69c,
    );
    let race_src = data.wrapping_add(RACE_LOOP_BYTES);
    let race_dst = DESER_RACE_DB.wrapping_add(RACE_LOOP_BYTES);
    let race_w = load64_unaligned(c, race_src);
    let race_t = load32_unaligned(c, race_src.wrapping_add(8));
    store64_unaligned(c, race_dst, race_w);
    store32_unaligned(c, race_dst.wrapping_add(8), race_t);
    discard_interface(c, BENEW_RACE_GET_INSTANCE)?;

    // Player block (0xa0 loop + 8-byte tail), then the player interface's slot 2.
    let player_src = data.wrapping_add(PLAYER_SRC);
    copy_block(
        c,
        player_src,
        DESER_PLAYER_DB,
        PLAYER_LOOP_BYTES,
        0x0014_a720,
        0x0014_a77c,
    );
    let player_tail = load64_unaligned(c, player_src.wrapping_add(PLAYER_LOOP_BYTES));
    store64_unaligned(
        c,
        DESER_PLAYER_DB.wrapping_add(PLAYER_LOOP_BYTES),
        player_tail,
    );
    discard_interface(c, BENEW_PLAYER_GET_INSTANCE)?;

    // First player profile block, indexed by the signed character id.
    let id0 = c.lb(DESER_PLAYER_DB.wrapping_add(DESER_PLAYER_ID0)) as i8;
    let dst0 =
        BOLT_PROFILE_LIB.wrapping_add((id0 as i32 as u32).wrapping_mul(BOLT_CHARACTER_STRIDE));
    let profile0_src = data.wrapping_add(PROFILE0_SRC);
    copy_block(
        c,
        profile0_src,
        dst0,
        PROFILE_LOOP_BYTES,
        0x0014_a804,
        0x0014_a860,
    );
    let id1 = c.lb(DESER_PLAYER_DB.wrapping_add(DESER_PLAYER_ID1)) as i8;
    let profile0_tail = load64_unaligned(c, profile0_src.wrapping_add(PROFILE_LOOP_BYTES));
    store64_unaligned(c, dst0.wrapping_add(PROFILE_LOOP_BYTES), profile0_tail);

    // Second player profile block (only when its character id is >= 0).
    let rules_src = if id1 >= 0 {
        let dst1 = DESER_PROFILE_SECOND
            .wrapping_add((id1 as i32 as u32).wrapping_mul(BOLT_CHARACTER_STRIDE));
        let profile1_src = data.wrapping_add(PROFILE1_SRC);
        copy_block(
            c,
            profile1_src,
            dst1,
            PROFILE_LOOP_BYTES,
            0x0014_a8d8,
            0x0014_a934,
        );
        let profile1_tail = load64_unaligned(c, profile1_src.wrapping_add(PROFILE_LOOP_BYTES));
        store64_unaligned(c, dst1.wrapping_add(PROFILE_LOOP_BYTES), profile1_tail);
        data.wrapping_add(RULES_SRC_WITH_SECOND)
    } else {
        data.wrapping_add(RULES_SRC)
    };

    // Rules block (0x9b40 loop + 16-byte tail) and 0x20 bytes of rule options.
    copy_block(
        c,
        rules_src,
        DESER_RULES_BLOCK,
        RULES_LOOP_BYTES,
        0x0014_a98c,
        0x0014_a9e8,
    );
    let rules_tail_src = rules_src.wrapping_add(RULES_LOOP_BYTES);
    let rules_tail_dst = DESER_RULES_BLOCK.wrapping_add(RULES_LOOP_BYTES);
    let rules_t0 = load64_unaligned(c, rules_tail_src);
    let rules_t1 = load64_unaligned(c, rules_tail_src.wrapping_add(8));
    store64_unaligned(c, rules_tail_dst, rules_t0);
    store64_unaligned(c, rules_tail_dst.wrapping_add(8), rules_t1);

    let options_src = rules_src.wrapping_add(OPTIONS_SRC_OFF);
    let options0 = load64_unaligned(c, options_src);
    let options1 = load64_unaligned(c, options_src.wrapping_add(8));
    let options2 = load64_unaligned(c, options_src.wrapping_add(0x10));
    store64_unaligned(c, DESER_RULES_OPTIONS, options0);
    store64_unaligned(c, DESER_RULES_OPTIONS.wrapping_add(8), options1);
    store64_unaligned(c, DESER_RULES_OPTIONS.wrapping_add(0x10), options2);
    let options3 = load64_unaligned(c, options_src.wrapping_add(0x18));
    store64_unaligned(c, DESER_RULES_OPTIONS.wrapping_add(0x18), options3);

    discard_interface(c, BEBAGT_GET_INSTANCE)?;
    discard_interface(c, BEMISSION_GET_INSTANCE)?;
    discard_interface(c, BESCORE_GET_INSTANCE)?;
    discard_interface(c, BECHAR_GET_INSTANCE)?;
    Ok(())
}

// --- BE_InitRiderCharProfileBoltMap (0x0014acf8). ---------------------------------------------

/// `void BE_InitRiderCharProfileBoltMap(self, a1, int char)` (0x0014acf8): get the character's
/// profile data with the caller's `self`, `a1` and `char` (all passed whole), then initialise
/// its bolt map with the character in `a1`.
pub fn be_init_rider_char_profile_bolt_map(c: &mut Cpu, this: u64, arg1: u64, arg2: u64) -> R<()> {
    let profile_data = call_full(
        c,
        BE_GET_CHAR_PROFILE_DATA,
        [this, arg1, arg2, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        BE_INIT_CHAR_PROFILE_BOLT_MAP,
        [profile_data, arg2, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- BEBoltInt_GetBoltState (0x0014ada8). -----------------------------------------------------

/// `void* BEBoltInt_GetBoltState(self, profile, character, slot)` (0x0014ada8): the address
/// `0x4a6ca8 + profile * 0x9b50 + character * 0xf88 + slot * 4 + 0x290`, sign-extended from the
/// low 32 bits; `self` is unused.
pub fn bolt_int_get_bolt_state(_c: &mut Cpu, profile: u32, character: u32, slot: u32) -> u32 {
    BOLT_PROFILE_LIB
        .wrapping_add(profile.wrapping_mul(BOLT_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(BOLT_CHARACTER_STRIDE))
        .wrapping_add(slot.wrapping_shl(2))
        .wrapping_add(RECORD_ENTRIES)
}

// --- BEBoltInt_GetRiderBoltState (0x0014add8). ------------------------------------------------

/// `void* BEBoltInt_GetRiderBoltState(self, rider, slot)` (0x0014add8): the bolt state address
/// of the rider's profile and character (`BEBoltInt_GetBoltState`); the character is a Rust
/// value, not a stack word.
pub fn bolt_int_get_rider_bolt_state(c: &mut Cpu, rider: u64, slot: u32) -> R<u32> {
    let (profile, character) = rider_profile_and_char_value(c, rider)?;
    Ok(bolt_int_get_bolt_state(c, profile as u32, character, slot))
}

// --- BEBoltInt_CharRecordCall52368 (0x0014b1b0). ----------------------------------------------

/// `int BEBoltInt_CharRecordCall52368(self, rider, id, mask)` (0x0014b1b0):
/// `BE_TestCharProfileBoltFlags` on the rider's character record.
pub fn bolt_int_char_record_call_52368(c: &mut Cpu, rider: u64, id: u32, mask: u64) -> R<u32> {
    let (profile, character) = rider_profile_and_char_value(c, rider)?;
    let record = BOLT_PROFILE_LIB
        .wrapping_add(character.wrapping_mul(BOLT_CHARACTER_STRIDE))
        .wrapping_add((profile as u32).wrapping_mul(BOLT_PROFILE_STRIDE));
    Ok(be_test_char_profile_bolt_flags(c, record, id, mask))
}

// --- BEBoltInt_SetBoltEquipped (0x0014afb0). --------------------------------------------------

/// `int BEBoltInt_SetBoltEquipped(self, profile, character, slot, on)` (0x0014afb0): set or clear
/// the equipped flag (`0x10`) of a bolt in a character record, then validate the bolt set; a
/// refused change restores the saved bolt table. The change is refused when
/// `BE_SetCharProfileBoltEquipped` fails, `BE_EnsureDefaultBoltsEquipped` fails, the exclusive
/// validation fails or (when it changed something) the second ensure fails. A bolt without an
/// item (lookup -1) updates the flags at address 2, as the old body did. Returns 1 when the
/// change stuck, else 0.
pub fn bolt_int_set_bolt_equipped(
    c: &mut Cpu,
    profile: u32,
    character: u32,
    slot: u64,
    on: u64,
) -> R<u32> {
    let record = BOLT_PROFILE_LIB
        .wrapping_add(profile.wrapping_mul(BOLT_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(BOLT_CHARACTER_STRIDE));
    let table = record.wrapping_add(RECORD_ENTRIES);
    let mut saved = [0u32; RECORD_ENTRY_WORDS as usize];
    for (i, word) in saved.iter_mut().enumerate() {
        *word = c.lw(table.wrapping_add(4 * i as u32)) as u32;
    }
    let applied = 'applied: {
        let set_ok = call_full(
            c,
            BE_SET_CHAR_PROFILE_BOLT_EQUIPPED,
            [sx(record), slot, on, 0, 0, 0, 0, 0],
        )?;
        if set_ok == 0 {
            break 'applied false;
        }
        let lookup = c.lw(record.wrapping_add(RECORD_LOOKUP)) as u32;
        let index = bolt_slot(c, lookup, slot as u32);
        let entry = if index < 0 {
            0
        } else {
            record
                .wrapping_add((index as u32).wrapping_shl(2))
                .wrapping_add(RECORD_ENTRIES)
        };
        let flags = c.lhu(entry.wrapping_add(ENTRY_FLAGS));
        let flags = if on == 0 {
            flags & 0xffef
        } else {
            flags | FLAG_EQUIPPED as u64
        };
        c.sh(entry.wrapping_add(ENTRY_FLAGS), flags);
        let ensured = call_full(
            c,
            BE_ENSURE_DEFAULT_BOLTS_EQUIPPED,
            [sx(record), 0, 0, 0, 0, 0, 0, 0],
        )?;
        if ensured == 0 {
            break 'applied false;
        }
        let (validated, changed) = validate_exclusive_bolts_value(c, sx(record))?;
        if validated == 0 {
            break 'applied false;
        }
        if changed == 0 {
            break 'applied true;
        }
        let ensured = call_full(
            c,
            BE_ENSURE_DEFAULT_BOLTS_EQUIPPED,
            [sx(record), 0, 0, 0, 0, 0, 0, 0],
        )?;
        ensured != 0
    };
    if applied {
        return Ok(1);
    }
    for (i, word) in saved.iter().enumerate() {
        c.sw(table.wrapping_add(4 * i as u32), *word as u64);
    }
    Ok(0)
}

// --- BEBoltInt_CountAvailableBolts (0x0014b2f8). ----------------------------------------------

/// `int BEBoltInt_CountAvailableBolts(characterId)` (0x0014b2f8; the character id is in `a1`):
/// call `Bolts_GetCharBoltCount(0x4a6750, character)` and `Bolts_GetCharBolts(...)`; when the
/// whole-64 count is positive, count the entries whose variant byte (`+1`) is zero, advancing
/// 0x38 bytes per entry and mirroring the old low-word loop counter.
pub fn bolt_int_count_available_bolts(c: &mut Cpu, character: u64) -> R<u32> {
    let count_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [BOLT_DB_BASE as u64, character, 0, 0, 0, 0, 0, 0],
    )?;
    let bolts_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [BOLT_DB_BASE as u64, character, 0, 0, 0, 0, 0, 0],
    )?;
    let mut available: u32 = 0;
    let mut entry = bolts_full as u32;
    if (count_full as i64) > 0 {
        let mut remaining = count_full;
        loop {
            if c.lb(entry.wrapping_add(BOLT_VARIANT)) == 0 {
                available = sx(available.wrapping_add(1)) as u32;
            }
            remaining = sx((remaining as u32).wrapping_sub(1)) as u64;
            entry = entry.wrapping_add(BOLT_STRIDE);
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0014_b340);
            }
        }
    }
    Ok(available)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_bolts_prepare_for_game(c: &mut Cpu) {
    adapt(c, e_bolts_prepare_for_game)
}

fn e_bolts_prepare_for_game(c: &mut Cpu, a: &Args) -> Done {
    bolts_prepare_for_game(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_bolts_get_char_table3_count(c: &mut Cpu) {
    adapt(c, e_bolts_get_char_table3_count)
}

fn e_bolts_get_char_table3_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolts_get_char_table3_count(c, a.w(0), a.w(1))))
}

fn a_bolts_get_char_table4_count(c: &mut Cpu) {
    adapt(c, e_bolts_get_char_table4_count)
}

fn e_bolts_get_char_table4_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolts_get_char_table4_count(c, a.w(0), a.w(1))))
}

fn a_be_bolt_int_restore_all_equip_flags_2(c: &mut Cpu) {
    adapt(c, e_be_bolt_int_restore_all_equip_flags_2)
}

fn e_be_bolt_int_restore_all_equip_flags_2(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_bolt_int_restore_all_equip_flags_2(c)))
}

fn a_bolts_load_global_db(c: &mut Cpu) {
    adapt(c, e_bolts_load_global_db)
}

fn e_bolts_load_global_db(c: &mut Cpu, _: &Args) -> Done {
    bolts_load_global_db(c)?;
    Ok(Out::VOID)
}

fn a_bolts_prepare_game_db(c: &mut Cpu) {
    adapt(c, e_bolts_prepare_game_db)
}

fn e_bolts_prepare_game_db(c: &mut Cpu, _: &Args) -> Done {
    bolts_prepare_game_db(c)?;
    Ok(Out::VOID)
}

fn a_be_library_deserialize_save(c: &mut Cpu) {
    adapt(c, e_be_library_deserialize_save)
}

fn e_be_library_deserialize_save(c: &mut Cpu, a: &Args) -> Done {
    be_library_deserialize_save(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_be_init_rider_char_profile_bolt_map(c: &mut Cpu) {
    adapt(c, e_be_init_rider_char_profile_bolt_map)
}

fn e_be_init_rider_char_profile_bolt_map(c: &mut Cpu, a: &Args) -> Done {
    be_init_rider_char_profile_bolt_map(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_bolt_int_get_bolt_state(c: &mut Cpu) {
    adapt(c, e_bolt_int_get_bolt_state)
}

fn e_bolt_int_get_bolt_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolt_int_get_bolt_state(
        c,
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_bolt_int_get_rider_bolt_state(c: &mut Cpu) {
    adapt(c, e_bolt_int_get_rider_bolt_state)
}

fn e_bolt_int_get_rider_bolt_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolt_int_get_rider_bolt_state(c, a.d(1), a.w(2))?))
}

fn a_bolt_int_char_record_call_52368(c: &mut Cpu) {
    adapt(c, e_bolt_int_char_record_call_52368)
}

fn e_bolt_int_char_record_call_52368(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolt_int_char_record_call_52368(
        c,
        a.d(1),
        a.w(2),
        a.d(3),
    )?))
}

fn a_bolt_int_set_bolt_equipped(c: &mut Cpu) {
    adapt(c, e_bolt_int_set_bolt_equipped)
}

fn e_bolt_int_set_bolt_equipped(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolt_int_set_bolt_equipped(
        c,
        a.w(1),
        a.w(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_bolt_int_count_available_bolts(c: &mut Cpu) {
    adapt(c, e_bolt_int_count_available_bolts)
}

fn e_bolt_int_count_available_bolts(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolt_int_count_available_bolts(c, a.d(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// BEBoltInt_RestoreAllEquipFlags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_bolt_int_restore_all_equip_flags_2(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014af10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_bolt_int_restore_all_equip_flags_2)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_bolt_int_restore_all_equip_flags_2(c);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Bolts_LoadGlobalDB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_load_global_db(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014bd78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_load_global_db)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bolts_load_global_db(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Bolts_PrepareGameDB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_prepare_game_db(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014bd98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_prepare_game_db)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bolts_prepare_game_db(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_d068,
        a_bolts_prepare_for_game,
        "Bolts_PrepareForGame",
    ),
    (
        0x0014_dc00,
        a_bolts_get_char_table3_count,
        "Bolts_GetCharTable3Count",
    ),
    (
        0x0014_dc40,
        a_bolts_get_char_table4_count,
        "Bolts_GetCharTable4Count",
    ),
    (
        0x0014_af10,
        a_be_bolt_int_restore_all_equip_flags_2,
        "BEBoltInt_RestoreAllEquipFlags",
    ),
    (0x0014_bd78, a_bolts_load_global_db, "Bolts_LoadGlobalDB"),
    (0x0014_bd98, a_bolts_prepare_game_db, "Bolts_PrepareGameDB"),
    (
        0x0014_a5e0,
        a_be_library_deserialize_save,
        "BELibrary_DeserializeSave",
    ),
    (
        0x0014_acf8,
        a_be_init_rider_char_profile_bolt_map,
        "BE_InitRiderCharProfileBoltMap",
    ),
    (
        0x0014_ada8,
        a_bolt_int_get_bolt_state,
        "BEBoltInt_GetBoltState",
    ),
    (
        0x0014_add8,
        a_bolt_int_get_rider_bolt_state,
        "BEBoltInt_GetRiderBoltState",
    ),
    (
        0x0014_afb0,
        a_bolt_int_set_bolt_equipped,
        "BEBoltInt_SetBoltEquipped",
    ),
    (
        0x0014_b1b0,
        a_bolt_int_char_record_call_52368,
        "BEBoltInt_CharRecordCall52368",
    ),
    (
        0x0014_b2f8,
        a_bolt_int_count_available_bolts,
        "BEBoltInt_CountAvailableBolts",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `belibrary_4`).
    const GATE: u32 = DATA + 0x3240;
    const MAGIC: u32 = 0x5e23_0025;

    /// Private fixture range: DATA + 0x100_0000 .. DATA + 0x104_0000.
    const F: u32 = DATA + 0x100_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_ANSWER: u32 = 0x00;
    const CFG_PROFILE_DATA: u32 = 0x08;
    const CFG_BOLT_COUNT: u32 = 0x10;
    const CFG_BOLTS: u32 = 0x18;
    const CFG_CALLS: u32 = 0x20;
    const CFG_UNWIND: u32 = 0x24;
    const CFG_TABLE3: u32 = 0x30;
    const CFG_COUNTS: u32 = 0x60;
    const CFG_OBJ_RACE: u32 = 0x90;
    const CFG_OBJ_PLAYER: u32 = 0x98;
    const CFG_OBJ_BAGT: u32 = 0xa0;
    const CFG_OBJ_MISSION: u32 = 0xa8;
    const CFG_OBJ_SCORE: u32 = 0xb0;
    const CFG_OBJ_CHAR: u32 = 0xb8;
    const CFG_RIDER_CHAR: u32 = 0xc0;
    const CFG_RIDER_PROFILE: u32 = 0xc8;
    const CFG_DB: u32 = 0xd0;
    const CFG_APPLY: u32 = 0xd8;
    const CFG_SET_EQUIPPED: u32 = 0xe0;
    const CFG_ENSURE1: u32 = 0xe8;
    const CFG_ENSURE2: u32 = 0xf0;
    const CFG_ENSURE_N: u32 = 0xf8;
    /// Fixture arrays of the rider-bolt tests (the bolt id lookup shorts and bolt definitions).
    const SB_LOOKUP: u32 = F + 0x3_0000;
    const SB_DEFS: u32 = F + 0x3_1000;
    const SB_FLAGS_LOOKUP: u32 = F + 0x3_2000;

    const RULE_TABLES: u32 = F + 0x1000;
    const LOOKUP_ARRAYS: u32 = F + 0x3000;
    const BOLT_ENTRIES: u32 = F + 0x4000;
    const SAVE_IMAGE: u32 = F + 0x1_0000;
    const OBJ_BASE: u32 = F + 0x2_0000;
    const VT_BASE: u32 = F + 0x2_2000;
    const OBJ_STRIDE: u32 = 0x100;
    const VT_STRIDE: u32 = 0x40;

    const RETURN: u32 = 0x0040_0000;
    const NEVER: u32 = 0xffff_ffff;

    /// The real base `cBEInterface::discard` (vtable slot 2), used as every fixture's virtual
    /// slot-2 target and hooked by a gated fake.
    const BE_INTERFACE_DISCARD: u32 = 0x0015_bb08;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write32(a, v as u32);
        c.bus.write32(a + 4, (v >> 32) as u32);
    }

    fn cfg32(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read32(CFG + off) as u64 | (c.bus.read32(CFG + off + 4) as u64) << 32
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

    fn next_call_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG + CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    /// Common answer: unwind when configured, otherwise return the whole 64-bit `CFG_ANSWER`.
    fn answer(c: &mut Cpu) {
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_ANSWER);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_from(c: &mut Cpu, off: u32) {
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, off);
        c.pc = c.g[RA][0] as u32;
    }

    /// This module's gated fake callees: each answers only while the machine's gate word is
    /// this module's magic, otherwise falls back to the previous override.
    macro_rules! gated_fakes {
        ($($name:ident $c:ident $shard:ident $slot:ident $gen:ident $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*
        };
    }

    gated_fakes! {
        fake_load_db c s01 OVERRIDE_0014C6A0 f_0014c6a0__generated {
            answer(c);
        }
        fake_prepare_for_game c s01 OVERRIDE_0014D068 f_0014d068__generated {
            answer(c);
        }
        fake_table3 c s01 OVERRIDE_0014DC10 f_0014dc10__generated {
            if next_call_unwind(c) { return; }
            let ch = (c.g[A1][0] as u32) % 10;
            c.g[V0][0] = sx(cfg32(c, CFG_TABLE3 + 4 * ch));
            c.pc = c.g[RA][0] as u32;
        }
        fake_table3_count c s01 OVERRIDE_0014DC00 f_0014dc00__generated {
            if next_call_unwind(c) { return; }
            let ch = (c.g[A1][0] as u32) % 10;
            c.g[V0][0] = sx(cfg32(c, CFG_COUNTS + 4 * ch));
            c.pc = c.g[RA][0] as u32;
        }
        fake_build_game_bolts c s01 OVERRIDE_0014C7A0 f_0014c7a0__generated {
            answer(c);
        }
        fake_index_bolts c s01 OVERRIDE_0014C2B0 f_0014c2b0__generated {
            answer(c);
        }
        fake_index_table2 c s01 OVERRIDE_0014C320 f_0014c320__generated {
            answer(c);
        }
        fake_index_table3 c s01 OVERRIDE_0014C3C8 f_0014c3c8__generated {
            answer(c);
        }
        fake_index_table4 c s01 OVERRIDE_0014C488 f_0014c488__generated {
            answer(c);
        }
        fake_profile_data c s01 OVERRIDE_0014AD28 f_0014ad28__generated {
            answer_from(c, CFG_PROFILE_DATA);
        }
        fake_init_bolt_map c s01 OVERRIDE_00151A88 f_00151a88__generated {
            answer(c);
        }
        fake_char_bolt_count c s01 OVERRIDE_0014D988 f_0014d988__generated {
            answer_from(c, CFG_BOLT_COUNT);
        }
        fake_char_bolts c s01 OVERRIDE_0014D998 f_0014d998__generated {
            answer_from(c, CFG_BOLTS);
        }
        fake_get_race c s01 OVERRIDE_001448D8 f_001448d8__generated {
            answer_from(c, CFG_OBJ_RACE);
        }
        fake_get_player c s01 OVERRIDE_00145970 f_00145970__generated {
            answer_from(c, CFG_OBJ_PLAYER);
        }
        fake_get_bagt c s01 OVERRIDE_0014F900 f_0014f900__generated {
            answer_from(c, CFG_OBJ_BAGT);
        }
        fake_get_mission c s01 OVERRIDE_001532A0 f_001532a0__generated {
            answer_from(c, CFG_OBJ_MISSION);
        }
        fake_get_score c s01 OVERRIDE_00154948 f_00154948__generated {
            answer_from(c, CFG_OBJ_SCORE);
        }
        fake_get_char c s01 OVERRIDE_00147F78 f_00147f78__generated {
            answer_from(c, CFG_OBJ_CHAR);
        }
        fake_rider_char c s01 OVERRIDE_0014A080 f_0014a080__generated {
            answer_from(c, CFG_RIDER_CHAR);
        }
        fake_rider_profile c s01 OVERRIDE_0014A0E0 f_0014a0e0__generated {
            answer_from(c, CFG_RIDER_PROFILE);
        }
        fake_get_db c s01 OVERRIDE_0014BDB8 f_0014bdb8__generated {
            answer_from(c, CFG_DB);
        }
        fake_apply_deps c s01 OVERRIDE_00151EF0 f_00151ef0__generated {
            answer_from(c, CFG_APPLY);
        }
        fake_set_equipped c s01 OVERRIDE_00151C90 f_00151c90__generated {
            answer_from(c, CFG_SET_EQUIPPED);
        }
        fake_ensure c s01 OVERRIDE_001521F0 f_001521f0__generated {
            if next_call_unwind(c) { return; }
            let n = c.bus.read32(CFG + CFG_ENSURE_N);
            c.bus.write32(CFG + CFG_ENSURE_N, n.wrapping_add(1));
            c.g[V0][0] = cfg64(c, if n == 0 { CFG_ENSURE1 } else { CFG_ENSURE2 });
            c.pc = c.g[RA][0] as u32;
        }
        fake_discard c s01 OVERRIDE_0015BB08 f_0015bb08__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_fake {
                ($slot:ident, $fake:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::s01::$slot)),
                        $fake,
                    );
                };
            }
            hook_fake!(OVERRIDE_0014C6A0, fake_load_db);
            hook_fake!(OVERRIDE_0014D068, fake_prepare_for_game);
            hook_fake!(OVERRIDE_0014DC10, fake_table3);
            hook_fake!(OVERRIDE_0014DC00, fake_table3_count);
            hook_fake!(OVERRIDE_0014C7A0, fake_build_game_bolts);
            hook_fake!(OVERRIDE_0014C2B0, fake_index_bolts);
            hook_fake!(OVERRIDE_0014C320, fake_index_table2);
            hook_fake!(OVERRIDE_0014C3C8, fake_index_table3);
            hook_fake!(OVERRIDE_0014C488, fake_index_table4);
            hook_fake!(OVERRIDE_0014AD28, fake_profile_data);
            hook_fake!(OVERRIDE_00151A88, fake_init_bolt_map);
            hook_fake!(OVERRIDE_0014D988, fake_char_bolt_count);
            hook_fake!(OVERRIDE_0014D998, fake_char_bolts);
            hook_fake!(OVERRIDE_001448D8, fake_get_race);
            hook_fake!(OVERRIDE_00145970, fake_get_player);
            hook_fake!(OVERRIDE_0014F900, fake_get_bagt);
            hook_fake!(OVERRIDE_001532A0, fake_get_mission);
            hook_fake!(OVERRIDE_00154948, fake_get_score);
            hook_fake!(OVERRIDE_00147F78, fake_get_char);
            hook_fake!(OVERRIDE_0014A080, fake_rider_char);
            hook_fake!(OVERRIDE_0014A0E0, fake_rider_profile);
            hook_fake!(OVERRIDE_0014BDB8, fake_get_db);
            hook_fake!(OVERRIDE_00151EF0, fake_apply_deps);
            hook_fake!(OVERRIDE_00151C90, fake_set_equipped);
            hook_fake!(OVERRIDE_001521F0, fake_ensure);
            hook_fake!(OVERRIDE_0015BB08, fake_discard);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(RETURN);
        put64(c, RESULT, 0);
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG + CFG_UNWIND, NEVER);
        arm(c);
        r
    }

    /// Write the return value (`v0`) into `RESULT`, or 0 when a callee unwound.
    fn finish_result(c: &mut Cpu, ra: u64) {
        let v = if c.pc == ra as u32 { c.g[V0][0] } else { 0 };
        c.bus.write64(RESULT, v);
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0];
                $adm(c);
                finish_result(c, ra);
            }
        };
    }

    pair!(new_prepare_for_game, a_bolts_prepare_for_game);
    pair!(new_table3_count, a_bolts_get_char_table3_count);
    pair!(new_table4_count, a_bolts_get_char_table4_count);
    pair!(new_restore_flags, a_be_bolt_int_restore_all_equip_flags_2);
    pair!(new_load_global_db, a_bolts_load_global_db);
    pair!(new_prepare_game_db, a_bolts_prepare_game_db);
    pair!(new_deserialize_save, a_be_library_deserialize_save);
    pair!(new_init_bolt_map, a_be_init_rider_char_profile_bolt_map);
    pair!(new_get_bolt_state, a_bolt_int_get_bolt_state);
    pair!(new_get_rider_bolt_state, a_bolt_int_get_rider_bolt_state);
    pair!(new_set_bolt_equipped, a_bolt_int_set_bolt_equipped);
    pair!(new_char_record_call, a_bolt_int_char_record_call_52368);
    pair!(new_count_available, a_bolt_int_count_available_bolts);

    // --- Bolts_PrepareForGame. ----------------------------------------------------------------
    // Branches reached across the seeds: count <= 0 (skip) and positive (entry loop), unlocked
    // bit clear (no store) and set (store), table-3 row count <= 0 and positive, row `a` lookup
    // negative (entry 0 -> address 2 flags), row `a` flags unlocked clear and set, row `b`
    // negative, row `b` lookup negative and valid, forced slot 4 lookup negative (address 2) and
    // valid, all 3 profiles x 10 characters, the five final rebuild calls, and an unwind at every
    // one of the 65 call positions; the lookups typed (half of the seeds) or guest halfwords. Not
    // reached: none.

    #[test]
    fn bolts_prepare_for_game_boundary() {
        fakes::boundary(new_prepare_for_game, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_d068);
            let lib = F + 0x8000;
            let counts: [u32; 10] = [0, 0xffff_ffff, 1, 2, 3, 1, 2, 3, 4, 2];
            for ch in 0..10u32 {
                let table = RULE_TABLES + ch * 0x40;
                put32(c, CFG + CFG_TABLE3 + 4 * ch, table);
                put32(c, CFG + CFG_COUNTS + 4 * ch, counts[ch as usize]);
                for row in 0..4u32 {
                    let a = ((seed + ch + row * 3) % 8) as u16;
                    let b = if (seed + ch + row) % 4 == 0 {
                        0xffffu16
                    } else {
                        ((seed * 3 + ch + row) % 8) as u16
                    };
                    put16(c, table + 8 * row + 4, a);
                    put16(c, table + 8 * row + 6, b);
                }
            }
            for p in 0..3u32 {
                for ch in 0..10u32 {
                    let rec =
                        BOLT_PROFILE_LIB + p * BOLT_PROFILE_STRIDE + ch * BOLT_CHARACTER_STRIDE;
                    let idx = p * 10 + ch;
                    let lookup = LOOKUP_ARRAYS + idx * 0x20;
                    put32(c, rec + RECORD_COUNT, counts[((idx + seed) % 10) as usize]);
                    put32(c, rec + RECORD_LOOKUP, lookup);
                    for e in 0..8u32 {
                        put32(c, rec + RECORD_ENTRIES + 4 * e, r.next_u32());
                    }
                    for k in 0..16u32 {
                        let v = if (seed.wrapping_add(idx).wrapping_add(k)) % 5 == 0 {
                            0xffffu16
                        } else {
                            (r.next_u32() % 8) as u16
                        };
                        put16(c, lookup + 2 * k, v);
                    }
                    if idx % 4 == 0 {
                        put16(c, lookup + FORCED_SLOT_LOOKUP_OFF, 0xffff);
                    }
                }
            }
            put64(c, CFG + CFG_ANSWER, full64(&mut r));
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 2 == 1 {
                    (seed / 2) % 65
                } else {
                    NEVER
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | lib as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // Half of the seeds read the thirty lookups from live typed maps (16 slots each).
            if (seed / 4) % 2 == 1 {
                for idx in 0..30u32 {
                    let lookup = LOOKUP_ARRAYS + idx * 0x20;
                    c.note_block(lookup, 0x20);
                    adopt_profile_bolts_map(c, lookup);
                }
            }
        });
    }

    // --- Bolts_GetCharTable3Count / Bolts_GetCharTable4Count. ---------------------------------
    // Leaf (no calls; boundary_mapped with kernel map). Character 0..9, high bits in self and
    // character, and count words with high bit, zero, -1 and random values; sign-extended word
    // returned.

    #[test]
    fn bolts_get_char_table3_count_boundary() {
        fakes::boundary_mapped(
            new_table3_count,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_dc00);
                let lib = F + 0x8000;
                let ch = seed % 10;
                put32(
                    c,
                    lib + CHAR_TABLE3_COUNTS + 4 * ch,
                    match seed % 5 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        2 => 0x8000_0000,
                        3 => seed,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | lib as u64;
                c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | ch as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn bolts_get_char_table4_count_boundary() {
        fakes::boundary_mapped(
            new_table4_count,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_dc40);
                let lib = F + 0x8000;
                let ch = seed % 10;
                put32(
                    c,
                    lib + CHAR_TABLE4_COUNTS + 4 * ch,
                    match seed % 5 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        2 => 0x8000_0000,
                        3 => seed,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | lib as u64;
                c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | ch as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_RestoreAllEquipFlags. ------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel map). Every profile x character record has a
    // count of 0 or negative (skip) or 1..4 (loop), and eight flag entries with every combination
    // of unlocked bit 0x4 and equipped bit 0x10 set/clear; the returned epilogue word is 0.

    #[test]
    fn be_bolt_int_restore_all_equip_flags_2_boundary() {
        fakes::boundary_mapped(
            new_restore_flags,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_af10);
                for p in 0..3u32 {
                    for ch in 0..10u32 {
                        let rec =
                            BOLT_PROFILE_LIB + p * BOLT_PROFILE_STRIDE + ch * BOLT_CHARACTER_STRIDE;
                        let count = match (seed + p * 10 + ch) % 6 {
                            0 => 0u32,
                            1 => 0xffff_ffff,
                            n => n,
                        };
                        put32(c, rec + RECORD_COUNT, count);
                        for e in 0..8u32 {
                            let flags = (r.next_u32() & 0x0000_0033) as u32;
                            put32(c, rec + RECORD_ENTRIES + 4 * e, flags << 16);
                        }
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_LoadGlobalDB / Bolts_PrepareGameDB. --------------------------------------------
    // Single call to Bolts_LoadDB / Bolts_PrepareForGame with the constant DB address, whole
    // returned `v0` forwarded, and an unwind out of the call.

    #[test]
    fn bolts_load_global_db_boundary() {
        fakes::boundary(new_load_global_db, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_bd78);
            put64(c, CFG + CFG_ANSWER, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 4 == 1 { 0 } else { NEVER });
            c.g[A0][0] = full64(&mut r);
        });
    }

    #[test]
    fn bolts_prepare_game_db_boundary() {
        fakes::boundary(new_prepare_game_db, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_bd98);
            put64(c, CFG + CFG_ANSWER, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 4 == 1 { 0 } else { NEVER });
            c.g[A0][0] = full64(&mut r);
        });
    }

    // --- BELibrary_DeserializeSave. -----------------------------------------------------------
    // Branches reached across the seeds: data alignment 0/4 (each of the five copy loops takes
    // both aligned and unaligned paths across the two) and 1/7 (arbitrary unaligned); first
    // profile index 0..3; second profile id positive (0..3) and negative (-1/-128/-2) skipping
    // the second profile block and choosing the rules source; all six getter + slot-2 pairs with
    // delta 0/4/-4/0x7ffc/random and whole pointer high bits; unwind at each of the 12 call
    // positions. Not reached: event back-edge delivery (the 60 Hz fixture never makes an event
    // due).

    #[test]
    fn be_library_deserialize_save_boundary() {
        const OBJECTS: [u32; 6] = [
            CFG_OBJ_RACE,
            CFG_OBJ_PLAYER,
            CFG_OBJ_BAGT,
            CFG_OBJ_MISSION,
            CFG_OBJ_SCORE,
            CFG_OBJ_CHAR,
        ];
        fakes::boundary(new_deserialize_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_a5e0);
            fill(c, &mut r, SAVE_IMAGE, 0xbc00 / 4);
            let off = match seed % 4 {
                0 => 0u32,
                1 => 4,
                2 => 1,
                _ => 7,
            };
            let data = SAVE_IMAGE + off;
            let id0 = ((seed / 4) % 4) as u8;
            let id1 = match (seed / 16) % 7 {
                0 => 0u8,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xff,
                5 => 0x80,
                _ => 0xfe,
            };
            c.bus.write8(data.wrapping_add(0x5d), id0);
            c.bus.write8(data.wrapping_add(0x79), id1);
            for (k, slot) in OBJECTS.into_iter().enumerate() {
                let k = k as u32;
                let obj = OBJ_BASE + OBJ_STRIDE * k;
                let vt = VT_BASE + VT_STRIDE * k;
                put64(
                    c,
                    CFG + slot,
                    high_bits(&mut r, seed.wrapping_add(k)) | obj as u64,
                );
                put32(c, obj + IFACE_VTABLE, vt);
                let delta = match ((seed as usize) + k as usize) % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, vt + IFACE_DISCARD_SLOT_OFFSET, delta as u16);
                put32(c, vt + IFACE_DISCARD_SLOT_OFFSET + 4, BE_INTERFACE_DISCARD);
            }
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 2 == 1 {
                    (seed / 2) % 12
                } else {
                    NEVER
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(7)) | data as u64;
        });
    }

    // --- BE_InitRiderCharProfileBoltMap. ------------------------------------------------------
    // Both calls with whole 64-bit self/a1/a2 lanes forwarded (first call all three, second call
    // the returned profile data whole and the character), and unwind at each call.

    #[test]
    fn be_init_rider_char_profile_bolt_map_boundary() {
        fakes::boundary(new_init_bolt_map, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_acf8);
            put64(c, CFG + CFG_PROFILE_DATA, full64(&mut r));
            put64(c, CFG + CFG_ANSWER, full64(&mut r));
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 4 == 3 { (seed / 4) % 2 } else { NEVER },
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_GetBoltState. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel map). Profile/character/slot low words with
    // high 64-bit garbage and values whose products wrap 32 bits; sign-extended address returned.

    #[test]
    fn bolt_int_get_bolt_state_boundary() {
        fakes::boundary_mapped(
            new_get_bolt_state,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ada8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = match seed % 4 {
                    0 => (seed % 4) as u64,
                    1 => 0x8000_0000 | (seed % 5) as u64,
                    _ => full64(&mut r),
                };
                c.g[A2][0] = match seed % 5 {
                    0 => (seed % 10) as u64,
                    1 => 0xffff_ffff_0000_0000 | (seed % 7) as u64,
                    _ => full64(&mut r),
                };
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_CountAvailableBolts. -------------------------------------------------------
    // Branches reached: whole-64 count <= 0 (0, -1) and positive (1..3 and a noncanonical high
    // word with low 2), variant bytes zero and nonzero over the 0x38-byte stride, both calls with
    // the whole character lane in `a1`, and unwind at each call.

    #[test]
    fn bolt_int_count_available_bolts_boundary() {
        fakes::boundary(new_count_available, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_b2f8);
            for i in 0..8u32 {
                put32(c, BOLT_ENTRIES + BOLT_STRIDE * i, r.next_u32());
                c.bus.write8(
                    BOLT_ENTRIES + BOLT_STRIDE * i + BOLT_VARIANT,
                    ((seed + i) & 1) as u8,
                );
            }
            let count = match seed % 6 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => 0x0000_0001_0000_0002,
            };
            put64(c, CFG + CFG_BOLT_COUNT, count);
            put64(
                c,
                CFG + CFG_BOLTS,
                high_bits(&mut r, seed.wrapping_add(3)) | BOLT_ENTRIES as u64,
            );
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 4 == 3 { (seed / 4) % 2 } else { NEVER },
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (seed % 10) as u64;
        });
    }

    /// The register-level producers the typed side folds into Rust (or calls directly): the
    /// real bodies run on the old side and their own entries are not compared.
    fn map_drop_folded(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0014_ac70 | 0x0014_ada8 | 0x0015_2368 | 0x003e_6574 | 0x0015_20e8 => {
                fakes::Map::Drop(0)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    // --- BEBoltInt_GetRiderBoltState. ---------------------------------------------------------
    // Branches: none besides the two rider calls (unwound at call 0 and 1); noncanonical whole
    // profile/character answers (low words used), rider and slot lanes with high garbage. The
    // old body's `GetRiderProfileAndChar` and `GetBoltState` run for real and are dropped from
    // the comparison.

    #[test]
    fn bolt_int_get_rider_bolt_state_boundary() {
        fakes::boundary_mapped(
            new_get_rider_bolt_state,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_add8);
                put64(
                    c,
                    CFG + CFG_RIDER_PROFILE,
                    high_bits(&mut r, seed / 2) | (seed % 3) as u64,
                );
                put64(
                    c,
                    CFG + CFG_RIDER_CHAR,
                    high_bits(&mut r, seed / 3) | (seed % 10) as u64,
                );
                put32(
                    c,
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 { (seed / 7) % 2 } else { NEVER },
                );
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 5) | (seed % 16) as u64;
                c.g[A3][0] = full64(&mut r);
            },
            map_drop_folded,
            &[],
        );
    }

    // --- BEBoltInt_CharRecordCall52368. -------------------------------------------------------
    // Branches: the flag test with every bit of the whole mask set / clear in the record item's
    // flags (mask 0, one bit, bits absent), lookup index random shorts; rider calls unwound at 0
    // and 1; the lookup typed (half of the seeds) or guest halfwords. `BE_TestCharProfileBoltFlags`
    // runs for real on the old side (entry dropped).

    #[test]
    fn bolt_int_char_record_call_52368_boundary() {
        fakes::boundary_mapped(
            new_char_record_call,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_b1b0);
                let profile = (seed % 3) as u32;
                let character = ((seed / 3) % 4) as u32;
                let record = BOLT_PROFILE_LIB
                    .wrapping_add(profile * BOLT_PROFILE_STRIDE)
                    .wrapping_add(character * BOLT_CHARACTER_STRIDE);
                fill(c, &mut r, record + RECORD_ENTRIES, 64);
                put32(c, record + RECORD_LOOKUP, SB_FLAGS_LOOKUP);
                for i in 0..8u32 {
                    c.bus.write16(
                        SB_FLAGS_LOOKUP + 2 * i,
                        [0u16, 1, 2, 3, 0xffff, 5, 6, 7][i as usize],
                    );
                }
                put64(
                    c,
                    CFG + CFG_RIDER_PROFILE,
                    high_bits(&mut r, seed / 2) | profile as u64,
                );
                put64(
                    c,
                    CFG + CFG_RIDER_CHAR,
                    high_bits(&mut r, seed / 3) | character as u64,
                );
                put32(
                    c,
                    CFG + CFG_UNWIND,
                    if seed % 9 == 8 { (seed / 9) % 2 } else { NEVER },
                );
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 5) | (seed % 8) as u64;
                c.g[A3][0] = match seed % 5 {
                    0 => 0,
                    1 => 0x10,
                    2 => 0x2,
                    3 => 1u64 << 40,
                    _ => full64(&mut r),
                };
                // Half of the seeds read the lookup from a live typed map (8 slots).
                if (seed / 18) % 2 == 1 {
                    c.note_block(SB_FLAGS_LOOKUP, 0x10);
                    adopt_profile_bolts_map(c, SB_FLAGS_LOOKUP);
                }
            },
            map_drop_folded,
            &[],
        );
    }

    // --- BEBoltInt_SetBoltEquipped. -----------------------------------------------------------
    // Branches: `BE_SetCharProfileBoltEquipped` answer zero (refuse, table restored) / nonzero;
    // lookup index valid / -1 (flags at address 2); `on` zero (clear) / nonzero / high-only
    // (set); first ensure zero / nonzero; the exclusive validation result zero / nonzero and its
    // `changed` word zero / one (second ensure zero / nonzero); every fake call unwound; the
    // lookup typed (half of the seeds) or guest halfwords. The
    // old body's `memcpy` calls and the real `BE_ValidateExclusiveBolts` entry are not
    // compared (its GetDB/count/bolts/apply calls are).

    #[test]
    fn bolt_int_set_bolt_equipped_boundary() {
        fakes::boundary_mapped(
            new_set_bolt_equipped,
            400,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_afb0);
                let profile = (seed % 3) as u32;
                let character = ((seed / 3) % 4) as u32;
                let record = BOLT_PROFILE_LIB
                    .wrapping_add(profile * BOLT_PROFILE_STRIDE)
                    .wrapping_add(character * BOLT_CHARACTER_STRIDE);
                fill(c, &mut r, record + RECORD_ENTRIES, RECORD_ENTRY_WORDS);
                put32(c, record + RECORD_LOOKUP, SB_LOOKUP);
                for i in 0..8u32 {
                    let idx: u16 = if (seed / 12 + i) % 4 == 0 {
                        0xffff
                    } else {
                        (i % 4) as u16
                    };
                    c.bus.write16(SB_LOOKUP + 2 * i, idx);
                }
                // Validation definitions: `id` selects the item through the same lookup.
                for i in 0..2u32 {
                    let d = SB_DEFS + 0x38 * i;
                    for k in 0..0x38 / 4 {
                        put32(c, d + 4 * k, r.next_u32());
                    }
                    c.bus.write16(d + 4, (r.next_u32() % 8) as u16);
                    let exclusive = (seed / 5 + i) % 2 == 0;
                    put32(c, d + 0x34, if exclusive { 0x1000 } else { 0 });
                }
                c.bus.write8(record + 0xbc0, (seed % 3) as u8);
                put64(
                    c,
                    CFG + CFG_DB,
                    high_bits(&mut r, seed / 2) | (F + 0x3_3000) as u64,
                );
                put64(
                    c,
                    CFG + CFG_BOLT_COUNT,
                    [0u64, 1, 2, u64::MAX][((seed / 7) % 4) as usize],
                );
                put64(
                    c,
                    CFG + CFG_BOLTS,
                    SB_DEFS as u64 | high_bits(&mut r, seed / 3),
                );
                put64(
                    c,
                    CFG + CFG_APPLY,
                    [1u64, 0, 1u64 << 32][((seed / 11) % 3) as usize],
                );
                put64(
                    c,
                    CFG + CFG_SET_EQUIPPED,
                    [1u64, 1, 1u64 << 32, 0][((seed / 13) % 4) as usize],
                );
                put64(
                    c,
                    CFG + CFG_ENSURE1,
                    [1u64, 1, 1u64 << 32, 0][((seed / 17) % 4) as usize],
                );
                put64(
                    c,
                    CFG + CFG_ENSURE2,
                    [1u64, 0, 1][((seed / 19) % 3) as usize],
                );
                put32(
                    c,
                    CFG + CFG_UNWIND,
                    if seed % 11 == 10 {
                        (seed / 11) % 8
                    } else {
                        NEVER
                    },
                );
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed / 23) | profile as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 29) | character as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 31) | (seed % 8) as u64;
                c.g[T0][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => full64(&mut r) | 1,
                };
                // Half of the seeds read the lookup from a live typed map (8 slots).
                if (seed / 37) % 2 == 1 {
                    c.note_block(SB_LOOKUP, 0x10);
                    adopt_profile_bolts_map(c, SB_LOOKUP);
                }
            },
            map_drop_folded,
            &[],
        );
    }
}

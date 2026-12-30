//! The SND library's speech system (`SPCH_*`, the C++ reference's `SPCHI_*`), native
//! (`docs/plans/single-loop.md`, cluster n5, list `list-n5-speech-1`).
//!
//! The speech state keeps its address and layout in guest RAM (register-level code still reads
//! it): the request queue (`REQ`: per-channel counters and request words, 16 records of 0x60
//! bytes), the bank slots (`BANKS`: 8 `{data, key}` pairs), the channel lines, the history ring
//! and the random generator, the sentence (play list) state, and the speech tables that
//! `gp + 0x1734` points at. Everything is read and written through named offsets.
//!
//! Calls into code that is still register-level (and into the neighbours of this unit, whose old
//! bodies are still installed) stay `gcall`s by address, so the call logs match the old bodies.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage. Buffers handed to register-level callees (the `{count, ids}` list of
//! `SelectRequestForChannel`, the decode record and the play message of
//! `NotifyPlayCallback`, ...) live below the guest `sp` for the call. Where the old body
//! passed an uninitialised stack word to a callee (an output the callee did not write because
//! no bank matched), the typed body passes 0.
//!
//! Quirks kept: `RandomNoRepeat` returns its last draw, not the draw it recorded;
//! `PickWeighted` halts where the old body read stack garbage and went on (a draw that is not
//! below the total never happens); `ResolveEventParts` keeps the bank usage pointer in a local
//! (the old body re-read it from a stack slot that a decode of five or more extra bytes would
//! clobber).

#[cfg(test)]
const SEED_RANDOM: u32 = 0x003d_b790;
#[cfg(test)]
const SET_TIME_OFFSET: u32 = 0x003d_a3c0;
use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::speech_bank::{
    adopt, adopt_slots, bank, byte as tbyte, first_not, set_byte as tset, set_slot, slot,
    word as tword,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const RAND_NEXT: u32 = 0x003d_b4d0;
const GET_TIME: u32 = 0x003d_b9a0;

// --- Guest data. -------------------------------------------------------------------------------

/// The request state: 8 per-channel counters at +0, 8 request words at +0x20 and +0x40 (a
/// request index or -1), the "newer request waits" flag at +0x60, then 16 records.
const REQ: u32 = 0x0044_fff8;
const REQ_WORD_A: u32 = 0x20;
const REQ_WORD_B: u32 = 0x40;
const REQ_PENDING: u32 = 0x60;
const REQ_RECS: u32 = 0x64;
/// A request record (0x60 bytes): when it was queued, its sequence number, the used flag, the
/// channel, the continuation flag (a record chained after a head), the next record of the chain,
/// the request's event entry.
const REC_SIZE: u32 = 0x60;
const REC_TIME: u32 = 0x0;
const REC_SEQ: u32 = 0x4;
const REC_USED: u32 = 0x6;
const REC_CHAN: u32 = 0x7;
const REC_CONT: u32 = 0x8;
const REC_NEXT: u32 = 0xa;
const REC_EVENT: u32 = 0xc;
/// The request's event entry: lifetime (u16), priority (u16), status byte (100: held), flags
/// byte (bit 2: do not drop; bit 3 and 4 also describe the entry's layout).
const EV_LIFETIME: u32 = 0x2;
const EV_PRIORITY: u32 = 0x4;
const EV_STATUS: u32 = 0x9;
const EV_FLAGS: u32 = 0xa;

/// The eight speech bank slots: `{ data pointer, registration key }`.
const BANKS: u32 = 0x0044_ffb8;
/// A bank's data: ids at +8 and +9, the event count at +0x10, the event offsets at +0x18.
const BANK_ID_A: u32 = 0x8;
const BANK_ID_B: u32 = 0x9;
const BANK_EVENT_COUNT: u32 = 0x10;
const BANK_EVENT_OFFSETS: u32 = 0x18;

/// The channel lines (8 of 8 bytes: the entry id u16, 0xffff for none, then the bank ids).
const CHANNEL_LINES: u32 = 0x0045_0660;

/// The speech random generator: six words.
const RNG: u32 = 0x0045_0b70;
/// The random history ring: 32 `{ value u16, key u16 }`; its position is the word at `gp + 0x1768`.
const HISTORY: u32 = 0x0045_0b88;
const GP_HISTORY_POS: u32 = 0x1768;
/// The weight scales of an option's top three bits.
const WEIGHT_TABLE: u32 = 0x0045_06e0;

/// The hooks: the play callback at +0 (`void (*)(msg*)`), the tag condition callback at +4.
const HOOKS: u32 = 0x0044_ff90;
const HOOK_CONDITION: u32 = 0x4;

/// The sentence (play list) state: channel, phrase count, line count, 0x30 line records of 8
/// bytes at +0xc, then 8 phrase records of 0x5c bytes at +0x18c.
const SENT: u32 = 0x0045_0700;
const SENT_PHRASES: u32 = 0x4;
const SENT_LINES: u32 = 0x8;
const SENT_LINE_LIST: u32 = 0xc;
const SENT_RECS: u32 = 0x18c;
const SENT_REC_SIZE: u32 = 0x5c;
/// The sentence slots `NotifyPlayCallback` walks: 8-byte `{ i16 table, i16 variation, u16 row, u16 }`.
const SENT_SLOTS: u32 = 0x0045_070c;

/// `gp` offsets: the speech table pointer table, the "drop played rows" flag, the buffer size
/// the length percentage is taken of.
const GP_TABLES: u32 = 0x1734;
const GP_DROP_PLAYED: u32 = 0x1740;
const GP_BUFFER_SIZE: u32 = 0x1748;

/// A selection set: 12 entries of 8 bytes (`i16 table`, `i16`, `u8 start`, `u8 len`, `u8 cur`,
/// `u8 flag`), then the candidate row list at +0x62.
const SEL_ENT_SIZE: u32 = 8;
const SEL_ENT_START: u32 = 4;
const SEL_ENT_LEN: u32 = 5;
const SEL_ENT_CUR: u32 = 6;
const SEL_ROWS: u32 = 0x62;

/// A phrase template: kind and slot count (`>> 2`) at +4, "has variables" at +5, the slot list
/// (word offsets of the slot conditions) at +8.
const LAYER_CNT: u32 = 4;
const LAYER_VARS: u32 = 5;
const LAYER_LIST: u32 = 8;
/// A slot condition: count at +4, kinds at +8, column bytes at +0x10, masks at +0x14.
const COND_COUNT: u32 = 0x4;
const COND_KIND: u32 = 0x8;
const COND_OFFSET: u32 = 0x10;
const COND_MASKS: u32 = 0x14;

// --- Helpers. ----------------------------------------------------------------------------------

fn rb(c: &mut Cpu, p: u32) -> u32 {
    c.lbu(p) as u32
}

fn rh(c: &mut Cpu, p: u32) -> u32 {
    c.lhu(p) as u32
}

fn rhs(c: &mut Cpu, p: u32) -> i32 {
    c.lh(p) as u16 as i16 as i32
}

fn rw(c: &mut Cpu, p: u32) -> u32 {
    c.lw(p) as u32
}

fn wb(c: &mut Cpu, p: u32, v: u32) {
    c.sb(p, (v & 0xff) as u64);
}

fn wh(c: &mut Cpu, p: u32, v: u32) {
    c.sh(p, (v & 0xffff) as u64);
}

fn ww(c: &mut Cpu, p: u32, v: u32) {
    c.sw(p, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Address of request record `i`.
fn rec(i: u32) -> u32 {
    REQ.wrapping_add(REQ_RECS)
        .wrapping_add(i.wrapping_mul(REC_SIZE))
}

/// Run a typed body as the register-level function it replaces: `ra` survives the calls the body
/// makes, the result (if any) goes to `v0`, and the function returns. A body that was unwound (a
/// callee that did not come back) leaves the machine as it is.
fn guest_ret(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<Option<u32>>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Result and return for a body that makes no calls.
fn leaf(c: &mut Cpu, v: u32) {
    set_ret(c, v);
    ret(c);
}

/// Stop the machine with a message.
fn halt(c: &mut Cpu, what: &str) {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
}

// --- Random numbers. ---------------------------------------------------------------------------

/// `u32 SPCH_RandNext(void)` (0x3db4d0): the speech generator. Word 5 is added into word 4 and
/// the sum rippled with carries up through words 3..0 (each word becomes the running sum), word
/// 5 is incremented, and when it wraps to 0 words 4..0 are incremented in turn until one does
/// not wrap. Returns the new word 0.
pub fn rand_next(c: &mut Cpu) -> u32 {
    let w = |i: u32| RNG + 4 * i;
    let w5 = rw(c, w(5));
    let w4 = rw(c, w(4));
    let mut sum = w5.wrapping_add(w4);
    let mut carry = (sum < w5 || sum < w4) as u32;
    let w0 = rw(c, w(0));
    let w3 = rw(c, w(3));
    let w2 = rw(c, w(2));
    ww(c, w(4), sum);
    sum = sum.wrapping_add(w3).wrapping_add(carry);
    let w1 = rw(c, w(1));
    carry = (sum < w3) as u32;
    ww(c, w(3), sum);
    sum = sum.wrapping_add(w2).wrapping_add(carry);
    let counter = rw(c, w(5)).wrapping_add(1);
    carry = (sum < w2) as u32;
    ww(c, w(2), sum);
    sum = sum.wrapping_add(w1).wrapping_add(carry);
    ww(c, w(5), counter);
    ww(c, w(1), sum);
    let a0 = sum.wrapping_add(w0);
    carry = (sum < w1) as u32;
    sum = a0.wrapping_add(carry);
    ww(c, w(0), sum);
    if counter == 0 {
        let mut wrapped = true;
        for i in [4u32, 3, 2, 1] {
            let v = rw(c, w(i)).wrapping_add(1);
            ww(c, w(i), v);
            if v != 0 {
                wrapped = false;
                break;
            }
        }
        if wrapped {
            sum = sum.wrapping_add(1);
            ww(c, w(0), sum);
        }
    }
    sum
}

/// One draw below `range`: the generator's top half times the range, top half again.
fn draw(c: &mut Cpu, range: u32) -> R<u32> {
    let r = gcall(c, RAND_NEXT, NO_ARGS)?;
    Ok((r >> 16).wrapping_mul(range) >> 16)
}

/// `int SPCH_RandomNoRepeat(int range, int key)` (0x3db5c0): a random number below `range`;
/// with a key it tries to avoid the key's recent results. Without a key (`None`: the register
/// held -1) one draw is returned. Otherwise up to 32 draws are made until one is not among the
/// last `min(range / 2, 10)` results the 32-entry history ring holds for that key, keeping the
/// draw whose repeat is oldest; the kept value is recorded under the key. Quirk: it returns the
/// last draw rather than the kept value.
pub fn random_no_repeat(c: &mut Cpu, range: u32, key: Option<u16>) -> R<u32> {
    let mut half = (range as i32) / 2;
    if half >= 11 {
        half = 10;
    }
    let first = draw(c, range)?;
    let Some(key) = key else {
        return Ok(first);
    };
    let key = key as u32;
    let pos_at = gp(c).wrapping_add(GP_HISTORY_POS);
    let mut kept = first;
    let mut best: i32 = -1;
    let mut tries = 0;
    let mut last;
    loop {
        last = draw(c, range)?;
        let n = half.min(32);
        let mut idx = rw(c, pos_at) as i32;
        let mut found: i32 = -1;
        let mut matches = 0;
        let mut k = 0;
        loop {
            let mut stop = false;
            if matches < n {
                let at = HISTORY.wrapping_add((idx as u32) << 2);
                if rh(c, at.wrapping_add(2)) == key {
                    matches += 1;
                    if rh(c, at) == last {
                        stop = true;
                        found = matches - 1;
                    }
                }
            } else {
                stop = true;
            }
            idx -= 1;
            k += 1;
            if idx < 0 {
                idx += 32;
            }
            if k >= 33 {
                stop = true;
            }
            if stop {
                break;
            }
        }
        tries += 1;
        let mut done = false;
        if found == -1 {
            kept = last;
            done = true;
        } else if best < found {
            best = found;
            kept = last;
        }
        if tries >= 32 {
            done = true;
        }
        if done {
            break;
        }
    }
    let mut pos = rw(c, pos_at).wrapping_add(1);
    if (pos as i32) >= 32 {
        pos = 0;
    }
    ww(c, pos_at, pos);
    let at = HISTORY.wrapping_add(pos << 2);
    wh(c, at, kept);
    wh(c, at.wrapping_add(2), key);
    Ok(last)
}

// --- Speech tables. ----------------------------------------------------------------------------

/// `int SPCH_HistoryFind(table, key)` (0x3d6e30): how recently the table picked `key`: 1 for the
/// latest entry of its history ring, 2 the one before, ...; 0 when it is not in the history or
/// the table keeps none (byte +6). The ring follows the row area (and the subset bit map of a
/// random-subset table): a write position byte, then the entries.
pub fn history_find(c: &mut Cpu, table: u32, key: u32) -> u32 {
    let head = bank(c, table);
    let count = head.history as i32;
    if count <= 0 {
        return 0;
    }
    let ring = head.ring();
    let mut j = tbyte(c, table, ring) as i32 - 1;
    let entries = ring.wrapping_add(1);
    for i in 0..count {
        if j <= -1 {
            j = count - 1;
        }
        if tbyte(c, table, entries.wrapping_add(j as u32)) == key {
            return i as u32 + 1;
        }
        j -= 1;
    }
    0
}

/// `bool SPCH_IsSampleAllowed(state, table, row)` (0x3d8780): whether `row` of a speech table may
/// be picked, given the previous pick (the halfword at `state + 2`, -1 for none). Rows past the
/// row count (+5) fail. With a previous row below the table's entry count (+0xa) the transition
/// bit (`previous * rows + row`) of the matrix after the row area, subset map and history must
/// be set; a random-subset table (flags bit 7) also needs `row`'s bit in its current subset. The
/// result is the masked byte (nonzero when allowed), as the old body left it.
pub fn is_sample_allowed(c: &mut Cpu, state: u32, table: u32, row: i32) -> u32 {
    let head = bank(c, table);
    let w = head.rows as i32;
    if w < row {
        return 0;
    }
    let flags = head.flags;
    let rows_end = head.area_end();
    let mut result = 1u32;
    let previous = rhs(c, state + 2);
    if previous != -1 {
        result = 0;
        if previous < head.entries as i32 {
            let mut matrix = head.ring();
            let history = head.history;
            if history != 0 {
                matrix = matrix.wrapping_add(history + 1);
            }
            let bit = w.wrapping_mul(previous).wrapping_add(row);
            let k = bit / 8;
            let mask = (1u32 << ((bit - k * 8) as u32 & 31)) & 0xff;
            result = tbyte(c, table, matrix.wrapping_add(k as u32)) & mask;
        }
        if result == 0 {
            return 0;
        }
    }
    if flags & 0x80 != 0 {
        let k = row / 8;
        let mask = (1u32 << ((row - k * 8) as u32 & 31)) & 0xff;
        result = tbyte(c, table, rows_end.wrapping_add(k as u32).wrapping_add(1)) & mask;
    }
    result
}

/// `bool SPCH_DecodeSampleEntry(table, row, out)` (0x3db838): row `row`'s sample start, length
/// and column tags. `out` is reset first (length 0, start -1, tag count 0, four tags 0xff); a
/// row past the row count (+5) leaves it so and answers false. A row is two start bytes (big
/// endian) then one tag per column (flags' low nibble); an alias row (bit 7 of its first byte)
/// takes its start from the row its second byte names. Starts are scaled by `(table[7] + 1) <<
/// 8`; the length runs to the next row that is not an alias, or to the table's total (u16 at
/// +8) after the last row. The tags (up to 15 bytes) are copied from the row asked for.
pub fn decode_sample_entry(c: &mut Cpu, table: u32, row: i32, out: u32) -> bool {
    wb(c, out + 0xf, 0xff);
    ww(c, out + 4, u32::MAX);
    ww(c, out, 0);
    ww(c, out + 8, 0);
    for i in 0..3 {
        wb(c, out + 0xc + i, 0xff);
    }
    let head = bank(c, table);
    let count = head.rows as i32;
    if row >= count {
        return false;
    }
    let n = head.cols();
    let stride = n + 2;
    let base = crate::speech_bank::Bank::ROWS;
    ww(c, out + 8, n);
    let mut entry = base.wrapping_add((row as u32).wrapping_mul(stride));
    for i in 0..n {
        let b = tbyte(c, table, entry.wrapping_add(2 + i));
        wb(c, out + 0xc + i, b);
    }
    let mut index = row;
    if tbyte(c, table, entry) & 0x80 != 0 {
        index = tbyte(c, table, entry + 1) as i32;
        entry = base.wrapping_add((index as u32).wrapping_mul(stride));
    }
    let hi = tbyte(c, table, entry);
    let lo = tbyte(c, table, entry + 1);
    let mut next = entry.wrapping_add(stride);
    let scale = (head.scale + 1) << 8;
    let start = ((hi << 8) + lo).wrapping_mul(scale);
    index += 1;
    ww(c, out + 4, start);
    let end;
    loop {
        if index >= count {
            end = head.total.wrapping_mul(scale);
            break;
        }
        if tbyte(c, table, next) & 0x80 != 0 {
            next = next.wrapping_add(stride);
            index += 1;
        } else {
            end = ((tbyte(c, table, next) << 8) + tbyte(c, table, next + 1)).wrapping_mul(scale);
            break;
        }
    }
    ww(c, out, end.wrapping_sub(start));
    true
}

// --- Banks and events. -------------------------------------------------------------------------

/// The first of the eight bank slots whose data has the ids the key names (key bytes 2 and 3
/// against data bytes 9 and 8): the slot's address.
fn find_bank_slot(c: &mut Cpu, key: u32) -> Option<u32> {
    for i in 0..8 {
        let slot = BANKS + 8 * i;
        let data = rw(c, slot);
        if data == 0 {
            continue;
        }
        if rb(c, data + BANK_ID_B) == rb(c, key + 2) && rb(c, data + BANK_ID_A) == rb(c, key + 3) {
            return Some(slot);
        }
    }
    None
}

/// The sub id (data byte 9) of the bank that `key` names, if it is there.
pub fn bank_type(c: &mut Cpu, key: u32) -> Option<u32> {
    let slot = find_bank_slot(c, key)?;
    let data = rw(c, slot);
    Some(rb(c, data + BANK_ID_B))
}

/// `bool SPCH_FindBankType(key, &type)` (0x3d8330): stores the [`bank_type`] at `out` if the bank is
/// there.
pub fn find_bank_type(c: &mut Cpu, key: u32, out: u32) -> bool {
    let found = bank_type(c, key);
    if let Some(v) = found {
        ww(c, out, v);
    }
    found.is_some()
}

/// `bool SPCH_FindBankUserData(key, &user)` (0x3d81f0): the matching bank's registration key
/// (the slot's second word).
pub fn find_bank_user_data(c: &mut Cpu, key: u32, out: u32) -> bool {
    let Some(slot) = find_bank_slot(c, key) else {
        return false;
    };
    let v = rw(c, slot + 4);
    ww(c, out, v);
    true
}

/// `u16 *SPCH_FindEvent(key)` (0x3d7110): the event entry the 4-byte key names: the bank by the
/// key's ids, then the bank's first event whose first halfword is the key's entry id. 0 when the
/// bank or the event is missing.
pub fn find_event(c: &mut Cpu, key: u32) -> u32 {
    let Some(slot) = find_bank_slot(c, key) else {
        return 0;
    };
    let data = rw(c, slot);
    let count = rh(c, data + BANK_EVENT_COUNT);
    let id = rh(c, key);
    for j in 0..count {
        let off = rh(c, data + BANK_EVENT_OFFSETS + 2 * j);
        let event = data.wrapping_add(off << 2);
        if rh(c, event) == id {
            return event;
        }
    }
    0
}

/// `bool SPCH_CheckEventMasks(event, phrase, masks)` (0x3d9ed0): whether every constraint of a
/// bank event holds. The event's constraints are 3-byte records `{id, argument index, type}`
/// (count: the signed high nibble of byte 7) after its variant offsets and tag records; the
/// phrase's variable word `i` (after its slot list) must share a bit with the request's word
/// `masks[argument index]`, unless it is 0. The first failure stops.
pub fn check_event_masks(c: &mut Cpu, event: u32, phrase: u32, masks: u32) -> u32 {
    let b7 = rb(c, event + 7);
    let count = ((b7 << 24) as i32) >> 28;
    if count <= 0 {
        return 1;
    }
    let tags = b7 & 0xf;
    let b6 = rb(c, event + 6);
    let b4 = rb(c, phrase + 4);
    let table_end = event.wrapping_add(((b6 << 1) + 3) & !3).wrapping_add(0xc);
    let mut record = table_end.wrapping_add((tags * 3 + 3) & 0x7c);
    let mut word = phrase.wrapping_add((((b4 >> 2) + 3) & !3) + 8);
    for _ in 0..count {
        let mask = rw(c, word);
        let slot = rb(c, record + 1);
        if mask != 0 && rw(c, masks.wrapping_add(slot << 2)) & mask == 0 {
            return 0;
        }
        word = word.wrapping_add(4);
        record = record.wrapping_add(3);
    }
    1
}

// --- The request queue. ------------------------------------------------------------------------

/// `int SPCH_AllocQueueSlot(priority, channel, keep_latest)` (0x3d72a0): a record for a new
/// request, or -1. A free record first. Otherwise a chain head whose lifetime (event entry +2,
/// when not 0) has passed is freed and taken, then any chain head on `channel` whose priority
/// (+4) is not above `priority` is taken (and its channel counter dropped). With `keep_latest`
/// the channel's request word at +0x40 is never taken.
pub fn alloc_queue_slot(c: &mut Cpu, priority: u32, channel: u32, keep_latest: bool) -> R<i32> {
    for i in 0..16u32 {
        if rb(c, rec(i) + REC_USED) == 0 {
            return Ok(i as i32);
        }
    }
    let skip = if keep_latest {
        rw(c, REQ + REQ_WORD_B + (channel << 2)) as i32
    } else {
        -1
    };
    let now = gcall(c, GET_TIME, NO_ARGS)?;
    for i in 0..16u32 {
        let r = rec(i);
        if rhs(c, r + REC_CONT) != 0 {
            continue;
        }
        let event = rw(c, r + REC_EVENT);
        let lifetime = rh(c, event + EV_LIFETIME);
        if lifetime == 0 {
            continue;
        }
        let age = now.wrapping_sub(rw(c, r + REC_TIME));
        if lifetime >= age || skip == i as i32 {
            continue;
        }
        call_free_queue_slot(c, i)?;
        return Ok(i as i32);
    }
    for i in 0..16u32 {
        let r = rec(i);
        if rhs(c, r + REC_CONT) != 0 {
            continue;
        }
        let event = rw(c, r + REC_EVENT);
        if priority < rh(c, event + EV_PRIORITY) {
            continue;
        }
        let chan = rb(c, r + REC_CHAN);
        if chan != channel || skip == i as i32 {
            continue;
        }
        wb(c, r + REC_USED, 0);
        let counter = REQ + (chan << 2);
        let n = rw(c, counter).wrapping_sub(1);
        ww(c, counter, n);
        return Ok(i as i32);
    }
    Ok(-1)
}

/// `void SPCH_FreeQueueSlot(slot)` (0x3d7c38): free request `slot` and the continuation records
/// chained after it. Only a chain head below 16 is freed. The channel's request words that name
/// it become -1 (the second one also when it names a continuation), and the channel's counter
/// drops by one (not below 0).
pub fn free_queue_slot(c: &mut Cpu, slot: u32) {
    if slot >= 16 {
        return;
    }
    let r = rec(slot);
    if rhs(c, r + REC_CONT) != 0 {
        return;
    }
    let chan = rb(c, r + REC_CHAN);
    wb(c, r + REC_USED, 0);
    let word_b = REQ + REQ_WORD_B + (chan << 2);
    if rw(c, word_b) == slot {
        ww(c, word_b, u32::MAX);
    }
    let word_a = REQ + REQ_WORD_A + (chan << 2);
    if rw(c, word_a) == slot {
        ww(c, word_a, u32::MAX);
    }
    let mut j = rhs(c, r + REC_NEXT);
    if j != -1 && (j as u32) < 16 {
        loop {
            let rj = rec(j as u32);
            if rhs(c, rj + REC_CONT) == 0 || rb(c, rj + REC_USED) == 0 {
                j = -1;
            } else {
                if rw(c, word_a) as i32 == j {
                    ww(c, word_a, u32::MAX);
                }
                j = rhs(c, rj + REC_NEXT);
                wb(c, rj + REC_USED, 0);
            }
            if j == -1 || (j as u32) >= 16 {
                break;
            }
        }
    }
    let counter = REQ + (chan << 2);
    if rhs(c, r + REC_CONT) == 0 {
        let n = rw(c, counter).wrapping_sub(1);
        ww(c, counter, n);
    }
    if (rw(c, counter) as i32) < 0 {
        ww(c, counter, 0);
    }
}

/// `void SPCH_PurgeChannelRequests(idx)` (0x3d7d58): clear the "newer request waits" flag, then
/// look at the other chain heads in use on `idx`'s channel. Older ones (earlier time, or the
/// same time and a lower sequence number) are freed unless their event has flag 4; a newer one
/// whose event status is 100 sets the flag.
pub fn purge_channel_requests(c: &mut Cpu, idx: i32) -> R<()> {
    let r = rec(idx as u32);
    let chan = rb(c, r + REC_CHAN);
    let time = rw(c, r + REC_TIME);
    let seq = rh(c, r + REC_SEQ);
    ww(c, REQ + REQ_PENDING, 0);
    for i in 0..16u32 {
        if i as i32 == idx {
            continue;
        }
        let ri = rec(i);
        if rb(c, ri + REC_USED) == 0 || rb(c, ri + REC_CHAN) != chan || rhs(c, ri + REC_CONT) != 0 {
            continue;
        }
        let t = rw(c, ri + REC_TIME);
        let s = rh(c, ri + REC_SEQ);
        let event = rw(c, ri + REC_EVENT);
        if t < time || (t == time && s < seq) {
            if (rb(c, event + EV_FLAGS) >> 2) & 1 == 0 {
                call_free_queue_slot(c, i)?;
            }
        } else if rb(c, event + EV_STATUS) == 100 {
            ww(c, REQ + REQ_PENDING, 1);
        }
    }
    Ok(())
}

/// `int SPCH_SelectRequestForChannel(channel)` (0x3d7a50): the request to play next on a channel,
/// preferring the follow-ups its current line allows. When the channel's line is set and its
/// event (`FindEvent`) has flag 0x10 at +0xa, the event carries a `{count, ids}` follow-up list
/// after its tables; `SelectRequest` is asked with that list first and, when it gives nothing
/// (negative), with none.
pub fn select_request_for_channel(c: &mut Cpu, channel: u32) -> R<u32> {
    let line = CHANNEL_LINES.wrapping_add(channel << 3);
    let mut list = None;
    if rh(c, line) != 0xffff {
        let event = call_find_event(c, line)?;
        if event != 0 {
            let flags = rb(c, event + EV_FLAGS);
            if (flags >> 4) & 1 != 0 {
                let b7 = rb(c, event + 7);
                let b6 = rb(c, event + 6);
                let tags = b7 & 0xf;
                let constraints = (((b7 << 24) as i32) >> 28) as u32;
                let mut p = event
                    .wrapping_add(((b6 << 1) + 3) & !3)
                    .wrapping_add(0xc)
                    .wrapping_add((tags * 3 + 3) & !3)
                    .wrapping_add(constraints.wrapping_mul(3).wrapping_add(3) & !3);
                if (flags >> 3) & 1 != 0 {
                    p = p.wrapping_add(((b6 << 1) + 7) & !3);
                }
                list = Some((rb(c, p), p.wrapping_add(2)));
            }
        }
    }
    lend(c, 0x10, |c, sp| {
        let r = match list {
            Some((count, ids)) => {
                ww(c, sp, count);
                ww(c, sp + 4, ids);
                call_select_request(c, sp, channel)?
            }
            None => call_select_request(c, 0, channel)?,
        };
        if list.is_some() && (r as i32) < 0 {
            return call_select_request(c, 0, channel);
        }
        Ok(r)
    })
}

// --- Choosing and playing. ---------------------------------------------------------------------

/// `bool SPCH_MatchConditions(ctx, cond, values, actual)` (0x3d85c8): whether every condition
/// `i < count` accepts its actual value `actual[i]`. A count of 5 or more fails; a value of 32 or
/// more fails; the value's bit must be in the condition's mask word (`cond[0x14 + 4i]`). The
/// kind byte then decides: 0 or 0xfe pass; any other than 0xff needs the bit in `values[kind]`;
/// 0xff compares through the column byte, either (bit 7) with the bit in a variable word of
/// `ctx` (after its slot list), or with that byte of the usage area of the bank the key at
/// `values` names (`FindBankDataPtr`; no bank fails).
pub fn match_conditions(c: &mut Cpu, ctx: u32, cond: u32, values: u32, actual: u32) -> R<bool> {
    let count = rb(c, cond + COND_COUNT) as i8 as i32;
    if count >= 5 {
        return Ok(false);
    }
    for i in 0..count.max(0) as u32 {
        let value = rb(c, actual.wrapping_add(i));
        if value >= 0x20 {
            return Ok(false);
        }
        let bit = 1u32 << value;
        if bit & rw(c, cond + COND_MASKS + 4 * i) == 0 {
            return Ok(false);
        }
        let kind = rb(c, cond + COND_KIND + i);
        let ok = match kind {
            0 | 0xfe => true,
            0xff => {
                let column = rb(c, cond + COND_OFFSET + i);
                if column & 0x80 == 0 {
                    lend(c, 0x20, |c, sp| -> R<bool> {
                        for k in 0..4 {
                            let b = rb(c, values.wrapping_add(k));
                            wb(c, sp + k, b);
                        }
                        if call_find_bank_data_ptr(c, sp, sp + 0x10)? == 0 {
                            return Ok(false);
                        }
                        let usage = rw(c, sp + 0x10);
                        Ok(value == rb(c, usage.wrapping_add(column)))
                    })?
                } else {
                    let size_a = rb(c, ctx + 4);
                    let size_b = rb(c, ctx + 6);
                    let a = ((size_a >> 2) + 3) & !3;
                    let b = ((size_b << 2) + 3) & !3;
                    let words = ctx.wrapping_add(a).wrapping_add(8).wrapping_add(b);
                    bit & rw(c, words.wrapping_add((column & 0x7f) << 2)) != 0
                }
            }
            k => bit & rw(c, values.wrapping_add(k << 2)) != 0,
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The weight of option `i` of a speech option set: its first byte's low 5 bits times the scale
/// of its top 3 bits. The set has the options' word offsets as halfwords at +0xc.
fn option_weight(c: &mut Cpu, set: u32, i: u32) -> i32 {
    let off = rh(c, set + 0xc + 2 * i);
    let byte = rb(c, set.wrapping_add(off << 2));
    let scale = rw(c, WEIGHT_TABLE + 4 * (byte >> 5));
    (byte & 0x1f).wrapping_mul(scale) as i32
}

/// `void SPCH_PickWeighted(set, out)` (0x3d8cb0): the option indices of a set (count at +6) in
/// weighted random order into `out`, without repeats: options are drawn with
/// `RandomNoRepeat(total, -1)` against the running weights and removed from the pool; the
/// zero-weight options follow at the end. A draw that is not below the total (never happens)
/// halts.
pub fn pick_weighted(c: &mut Cpu, set: u32, out: u32) -> R<()> {
    let n = rb(c, set + 6);
    let mut weights = Vec::with_capacity(n as usize);
    let mut total: i32 = 0;
    for i in 0..n {
        let w = option_weight(c, set, i);
        weights.push(w);
        total = total.wrapping_add(w);
    }
    let mut k = 0;
    while total > 0 {
        let mut v = call_random_no_repeat(c, total as u32, u32::MAX)? as i32;
        let mut picked = None;
        for (i, w) in weights.iter().enumerate() {
            v = v.wrapping_sub(*w);
            if v < 0 {
                picked = Some(i);
                break;
            }
        }
        let Some(i) = picked else {
            halt(c, "SPCH_PickWeighted: draw beyond the option weights");
            return Ok(());
        };
        wb(c, out.wrapping_add(k), i as u32);
        k += 1;
        total = total.wrapping_sub(weights[i]);
        weights[i] = 0;
    }
    for i in 0..n {
        if option_weight(c, set, i) == 0 {
            wb(c, out.wrapping_add(k), i);
            k += 1;
        }
    }
    Ok(())
}

/// `bool SPCH_ResolveEventParts(request, sel, layer, mode, threshold)` (0x3d95b8): choose the
/// rows a phrase plays from its slots' candidates; the result is 1 on success. In mode 1, or for
/// a template with variables, each slot's candidate list is shuffled (`RandomNoRepeat(j, -1)`
/// Fisher-Yates) and the combinations searched (`AssignVariations`, with no length limit in mode
/// 2). Otherwise each slot takes a random candidate (`RandomNoRepeat(len, table)`, so recent
/// picks repeat less) and an empty slot fails at once. Bind columns without a variable (kind
/// 0xfe, column byte bit 7 clear) then store the chosen tags in the usage area of the request's
/// bank (`FindBankDataPtr`; no bank leaves them).
pub fn resolve_event_parts(
    c: &mut Cpu,
    request: u32,
    sel: u32,
    layer: u32,
    mode: u32,
    threshold: u32,
) -> R<u32> {
    let slots = rb(c, layer + LAYER_CNT) >> 2;
    let ok;
    if mode == 1 || rb(c, layer + LAYER_VARS) != 0 {
        for i in 0..slots {
            let e = sel + i * SEL_ENT_SIZE;
            let start = rb(c, e + SEL_ENT_START);
            let len = rb(c, e + SEL_ENT_LEN);
            if len >= 2 {
                let p = sel.wrapping_add(SEL_ROWS).wrapping_add(start);
                let mut j = len;
                loop {
                    let r = call_random_no_repeat(c, j, u32::MAX)?;
                    j -= 1;
                    let q = p.wrapping_add(r);
                    let last = p.wrapping_add(j);
                    let a = rb(c, last);
                    let b = rb(c, q);
                    wb(c, last, b);
                    wb(c, q, a);
                    if j < 2 {
                        break;
                    }
                }
            }
        }
        let limit = if mode != 2 { threshold } else { 0 };
        ok = call_assign_variations(c, layer, sel, limit)?;
    } else {
        ok = 1;
        for i in 0..slots {
            let e = sel + i * SEL_ENT_SIZE;
            let len = rb(c, e + SEL_ENT_LEN);
            if len == 0 {
                return Ok(0);
            }
            let table = rhs(c, e) as u32;
            let r = call_random_no_repeat(c, len, table)?;
            let start = rb(c, e + SEL_ENT_START);
            wb(c, e + SEL_ENT_CUR, start.wrapping_add(r));
        }
    }
    lend(c, 0x40, |c, sp| -> R<()> {
        let usage_at = sp + 0x30;
        if call_find_bank_data_ptr(c, request, usage_at)? == 0 {
            return Ok(());
        }
        let usage = rw(c, usage_at);
        for i in 0..slots {
            let cond = layer.wrapping_add(rb(c, layer + LAYER_LIST + i) << 2);
            let n = rb(c, cond + COND_COUNT) as i8 as i32;
            for j in 0..n.max(0) as u32 {
                if rb(c, cond + COND_KIND + j) != 0xfe {
                    continue;
                }
                let column = rb(c, cond + COND_OFFSET + j);
                if column & 0x80 != 0 {
                    continue;
                }
                let e = sel + i * SEL_ENT_SIZE;
                let table = rhs(c, e) as u32;
                let tables_at = gp(c).wrapping_add(GP_TABLES);
                let tables = rw(c, tables_at);
                let bank = slot(c, tables, table);
                let cur = rb(c, e + SEL_ENT_CUR);
                let row = rb(c, sel.wrapping_add(SEL_ROWS).wrapping_add(cur));
                if call_decode_sample_entry(c, bank, row, sp)? != 0 {
                    let tag = rb(c, sp + 0xc + j);
                    wb(c, usage.wrapping_add(column), tag);
                }
            }
        }
        Ok(())
    })?;
    Ok(ok)
}

/// `int SPCH_EvalPartChoice(key, event, args, &negmask)` (0x3db208): ask the condition hook
/// (`HOOKS + 4`) about each tag of a bank event; the result has the bits of the tags that hold.
/// The tags are 3-byte records `{id, argument index, type}` after the event's variant offsets
/// (count: the low nibble of byte 7). They are taken by argument index 1 to 19 (the hook gets
/// `args[index]`), then those with index 0 (value 0), in that order. Tag `j` answers in bit
/// `7 - j`: a positive answer sets it in the result, 0 sets nothing, a negative one (or no
/// hook) sets it in `*negmask`. The hook is `hook(key, id, value, sub_id)` with the bank's sub
/// id (`FindBankType`; 0 when no bank matches).
pub fn eval_part_choice(c: &mut Cpu, key: u32, event: u32, args: u32, negmask: u32) -> R<u32> {
    let sub_id = lend(c, 0x10, |c, sp| -> R<u32> {
        ww(c, sp, 0);
        call_find_bank_type(c, key, sp)?;
        Ok(rw(c, sp))
    })?;
    let b6 = rb(c, event + 6);
    let n = rb(c, event + 7) & 0xf;
    let tags = event.wrapping_add((((b6 << 1) + 3) & 0x3fc) + 0xc);
    let mut res = 0;
    let mut neg = 0;
    for k in 1..=20u32 {
        for j in 0..n {
            let tag = tags.wrapping_add(3 * j);
            let id = rb(c, tag);
            let index = rb(c, tag + 1);

            let value = if k == 20 {
                if index != 0 {
                    continue;
                }
                0
            } else {
                if index != k {
                    continue;
                }
                rw(c, args.wrapping_add(k << 2))
            };
            let mask = (1u32 << (7u32.wrapping_sub(j) & 31)) & 0xff;
            let hook = rw(c, HOOKS + HOOK_CONDITION);
            let answer = if hook == 0 {
                -1
            } else {
                gcall(c, hook, [key, id, value, sub_id])? as i32
            };
            if answer > 0 {
                res |= mask;
            } else if answer < 0 {
                neg |= mask;
            }
        }
    }
    wb(c, negmask, neg);
    Ok(res)
}

/// `int SPCH_NotifyPlayCallback(phrase, key, first)` (0x3d9830): report a phrase's lines to the
/// play callback (`HOOKS + 0`) and return their total length in percent of the buffer size
/// (`gp + 0x1748`; 0 without one). Nothing happens without a callback. For each of the phrase's
/// slots (count: `phrase[4] >> 2`) from play list entry `first` (`SENT_SLOTS`): the entry's
/// table drops the row from its subset when the table keeps one (flags bit 7) and the "drop
/// played rows" flag is set; the row is decoded (`DecodeSampleEntry`) and, when it decodes, the
/// callback gets `{table slot, start (+ variation * table length when set), length, key, bank
/// registration key, table sub id, bank sub id}`, and the row goes into the table's history
/// (`HistoryPush`).
pub fn notify_play_callback(c: &mut Cpu, phrase: u32, key: u32, first: u32) -> R<u32> {
    if rw(c, HOOKS) == 0 {
        return Ok(0);
    }
    lend(c, 0x50, |c, sp| {
        let decoded = sp;
        let msg = sp + 0x20;
        let kind_at = sp + 0x40;
        let user_at = sp + 0x44;
        ww(c, kind_at, 0);
        ww(c, user_at, 0);
        call_find_bank_type(c, key, kind_at)?;
        call_find_bank_user_data(c, key, user_at)?;
        let slots = rb(c, phrase + 4) >> 2;
        let mut sum: u32 = 0;
        let mut entry = SENT_SLOTS.wrapping_add(first << 3);
        for _ in 0..slots {
            let table = rhs(c, entry) as u32;
            let tables_at = gp(c).wrapping_add(GP_TABLES);
            let tables = rw(c, tables_at);
            let bank = slot(c, tables, table);
            let head = crate::speech_bank::bank(c, bank);
            let flags = head.flags;
            let row = rh(c, entry + 4);
            let drop_at = gp(c).wrapping_add(GP_DROP_PLAYED);
            if flags & 0x80 != 0 && rw(c, drop_at) != 0 {
                let k = row / 8;
                let at = head.area_end().wrapping_add(k + 1);
                let byte = tbyte(c, bank, at) & !(1u32 << (row - k * 8));
                tset(c, bank, at, byte);
            }
            if call_decode_sample_entry(c, bank, row, decoded)? != 0 {
                let block = head.total.wrapping_mul((head.scale + 1) << 8);
                let variation = rhs(c, entry + 2);
                let mut start = rw(c, decoded + 4);
                if variation != -1 {
                    start = start.wrapping_add((variation as u32).wrapping_mul(block));
                }
                let len = rw(c, decoded);
                sum = sum.wrapping_add(len);
                ww(c, msg, table);
                ww(c, msg + 4, start);
                ww(c, msg + 8, len);
                for k in 0..4 {
                    let b = rb(c, key.wrapping_add(k));
                    wb(c, msg + 0xc + k, b);
                }
                let user = rw(c, user_at);
                ww(c, msg + 0x10, user);
                let id = head.sub_id;
                ww(c, msg + 0x14, id);
                let kind = rw(c, kind_at);
                ww(c, msg + 0x18, kind);
                let callback = rw(c, HOOKS);
                gcall(c, callback, [msg])?;
                call_history_push(c, bank, row)?;
            }
            entry = entry.wrapping_add(8);
        }
        let size_at = gp(c).wrapping_add(GP_BUFFER_SIZE);
        let total = rw(c, size_at) as i32;
        Ok(if total != 0 {
            (sum.wrapping_mul(100) as i32).wrapping_div(total) as u32
        } else {
            0
        })
    })
}

// --- The sentence (play list). -----------------------------------------------------------------

/// `void SPCH_ResetSentence(void)` (0x3d9a40): channel -1, both counts 0, the eight phrase
/// records cleared (event entry, template, variant index, used flag and byte +0xb; byte +0xa is
/// left) and the 0x30 line records set to `(-1, -1, 0, 0)`.
pub fn reset_sentence(c: &mut Cpu) {
    ww(c, SENT, u32::MAX);
    ww(c, SENT + SENT_PHRASES, 0);
    ww(c, SENT + SENT_LINES, 0);
    for i in 0..8 {
        let r = SENT + SENT_RECS + i * SENT_REC_SIZE;
        ww(c, r, 0);
        ww(c, r + 4, 0);
        wb(c, r + 8, 0);
        wb(c, r + 9, 0);
        wb(c, r + 0xb, 0);
    }
    for i in 0..0x30 {
        let q = SENT + SENT_LINE_LIST + 8 * i;
        wh(c, q, 0xffff);
        wh(c, q + 2, 0xffff);
        wh(c, q + 4, 0);
        wh(c, q + 6, 0);
    }
}

/// `void SPCH_SentenceAppend(sel, id, event, phrase, variant, args)` (0x3d9ac8): append a built
/// phrase to the play list for channel `id`, when the list is free (-1) or already `id`'s. The
/// phrase count is incremented; below 8, phrase record `n` takes the event entry, the template,
/// the variant index and the request's 20 argument words and is marked used, and each template
/// slot (count: `phrase[4] >> 2`) appends a line record (table, row list start, the candidate
/// row chosen) after the existing ones.
pub fn sentence_append(
    c: &mut Cpu,
    sel: u32,
    id: u32,
    event: u32,
    phrase: u32,
    variant: u32,
    args: u32,
) {
    let current = rw(c, SENT) as i32;
    if !(current < 0 || current as u32 == id) {
        return;
    }
    let n = rw(c, SENT + SENT_PHRASES) as i32;
    ww(c, SENT + SENT_PHRASES, (n + 1) as u32);
    if n >= 8 {
        return;
    }
    let r = SENT + SENT_RECS + (n as u32).wrapping_mul(SENT_REC_SIZE);
    ww(c, SENT, id);
    ww(c, r, event);
    ww(c, r + 4, phrase);
    wb(c, r + 8, variant);
    for i in 0..20 {
        let v = rw(c, args.wrapping_add(4 * i));
        ww(c, r + 0xc + 4 * i, v);
    }
    wb(c, r + 9, 1);
    let slots = rb(c, phrase + 4) >> 2;
    let lines = rw(c, SENT + SENT_LINES);
    for i in 0..slots {
        let e = sel.wrapping_add(i * SEL_ENT_SIZE);
        let q = SENT + SENT_LINE_LIST + 8 * lines.wrapping_add(i);
        let table = rh(c, e);
        let b = rh(c, e + 2);
        let cur = rb(c, e + SEL_ENT_CUR);
        let row = rb(c, sel.wrapping_add(SEL_ROWS).wrapping_add(cur));
        wh(c, q, table);
        wh(c, q + 2, b);
        wh(c, q + 4, row);
    }
    ww(c, SENT + SENT_LINES, lines.wrapping_add(slots));
}

// --- List n5-speech-2: banks, the request queue, choosing, building and playing. -----------------

const RESET_SENTENCE: u32 = 0x003d_9a40;
const SENTENCE_APPEND: u32 = 0x003d_9ac8;
const CHOOSE_SAMPLE: u32 = 0x003d_88c8;
const NOTIFY_PART_CALLBACK: u32 = 0x003d_b040;
const CHOOSE_EVENT_SAMPLES: u32 = 0x003d_9088;
const RESOLVE_EVENT_PARTS: u32 = 0x003d_95b8;

/// A request record's argument words (the first is the 4-byte event key): 20 words.
const REC_ARGS: u32 = 0x10;
/// The channel mode words (one per channel): 1 makes an event with flag bit 0 yield to a bank's
/// minimum priority; the mode also selects how `ResolveEventParts` searches.
const CHANNEL_MODES: u32 = 0x0045_06a0;
/// The channel line's repeat count (after the entry id and the bank ids).
const LINE_REPEATS: u32 = 0x4;
/// The hooks: the request accept callback (+0xc), the sample play callback (+8), the sentence
/// fallback callback (+0x10) and the clock (+0x20).
const HOOK_ACCEPT: u32 = 0xc;
const HOOK_PLAY: u32 = 0x8;
const HOOK_FALLBACK: u32 = 0x10;
const HOOK_TIME: u32 = 0x20;
/// More `gp` offsets: the number of bank table slots, the random seed of the subset tables, the
/// clock offset, the last request time and its sequence number, the "queueing" flag and the
/// "servicing" flag.
const GP_TABLE_COUNT: u32 = 0x1738;
const GP_SEED: u32 = 0x1744;
const GP_TIME_OFFSET: u32 = 0x174c;
const GP_LAST_TIME: u32 = 0x1750;
const GP_SEQ: u32 = 0x1754;
const GP_QUEUE_BUSY: u32 = 0x1758;
const GP_SERVICE_BUSY: u32 = 0x175c;
/// A selection set: the slot count at +0x60, the number of chosen samples at +0x61 and the
/// chosen row list at +0x62 (200 at most); slot flags are byte 7 of the 8-byte slots.
const SET_NSLOTS: u32 = 0x60;
const SET_COUNT: u32 = 0x61;
const SET_LIST: u32 = 0x62;
const SET_MAX: u32 = 200;
/// A sentence part record (`SENT_RECS + i * SENT_REC_SIZE`): the event entry, the phrase
/// template, the variant byte at +8 and the request's argument words (the key first) at +0xc.
const PART_VARIANT: u32 = 0x8;
const PART_ARGS: u32 = 0xc;
/// A phrase slot condition: the 4 tag types at +0xc.
const COND_TYPES: u32 = 0xc;
/// A table slot (8 bytes) in a selection set: bank (i16), sample (u16), start, length, current,
/// done flag (byte 7).
const SLOT_START: u32 = 4;
const SLOT_LEN: u32 = 5;
const SLOT_DONE: u32 = 7;

/// A call with 5 or 6 register arguments: `gcall` sets `a0..a3`, the rest go to `t0`, `t1`.
fn gcall6(c: &mut Cpu, f: u32, a: [u32; 6]) -> R<u32> {
    c.g[T0][0] = ssx3_ee_rt::cpu::sx(a[4]);
    c.g[T1][0] = ssx3_ee_rt::cpu::sx(a[5]);
    gcall(c, f, &a[..4])
}

/// Copy a 4-byte event key.
fn copy_key(c: &mut Cpu, from: u32, to: u32) {
    for k in 0..4 {
        let b = rb(c, from.wrapping_add(k));
        wb(c, to.wrapping_add(k), b);
    }
}

/// `int SPCH_FindBankById(id)` (0x3d6d50): the index of the first table slot (`gp + 0x1734`, a
/// pointer array of `gp + 0x1738` entries) whose table starts with the halfword `id`; -1 when
/// there is no array, no slot or no match. The index is a halfword counter, as the old body
/// kept it.
pub fn find_bank_by_id(c: &mut Cpu, id: u32) -> i32 {
    let base = gp(c);
    let slots = rw(c, base.wrapping_add(GP_TABLES));
    if slots == 0 {
        return -1;
    }
    let count = rw(c, base.wrapping_add(GP_TABLE_COUNT)) as i32;
    if count <= 0 {
        return -1;
    }
    let id = id & 0xffff;
    let mut i: i16 = 0;
    loop {
        let data = slot(c, slots, i as u16 as u32);
        if data != 0 && bank(c, data).id == id {
            return i as i32;
        }
        i = i.wrapping_add(1);
        if (i as i32) >= count {
            return -1;
        }
    }
}

/// `void SPCH_HistoryPush(table, key)` (0x3d6ee8): record `key` in the table's history ring (the
/// write position byte, then `table[6]` entries; see `history_find`) when the table keeps one:
/// the entry at the write position (when it is inside the ring), then the position moves on and
/// wraps.
pub fn history_push(c: &mut Cpu, table: u32, key: u32) {
    let head = bank(c, table);
    let len = head.history;
    if len == 0 {
        return;
    }
    let ring = head.ring();
    let pos = tbyte(c, table, ring);
    if pos < len {
        tset(c, table, ring.wrapping_add(pos).wrapping_add(1), key);
    }
    let mut next = (pos + 1) & 0xff;
    if next >= len {
        next = 0;
    }
    tset(c, table, ring, next);
}

/// `int SPCH_GetTime(void)` (0x3db9a0): the clock hook's answer (`HOOKS + 0x20`), 0 without one.
pub fn get_time(c: &mut Cpu) -> R<u32> {
    let hook = rw(c, HOOKS + HOOK_TIME);
    if hook == 0 {
        return Ok(0);
    }
    gcall(c, hook, NO_ARGS)
}

/// `bool SPCH_HasPendingSentence(channel)` (0x3da3f0): the play list is `channel`'s and has
/// phrases.
pub fn has_pending_sentence(c: &mut Cpu, channel: u32) -> bool {
    rw(c, SENT) == channel && (rw(c, SENT + SENT_PHRASES) as i32) > 0
}

/// `bool SPCH_MatchFlags(flags, ignore, node)` (0x3db3b8): the node's value byte (+3) agrees with
/// `flags` in every bit of its care mask (+2) that `ignore` does not clear.
pub fn match_flags(c: &mut Cpu, flags: u32, ignore: u32, node: u32) -> bool {
    let care = rb(c, node + 2) & !(ignore & 0xff);
    let value = rb(c, node + 3);
    (value ^ (flags & 0xff)) & care == 0
}

/// `bool SPCH_FindBankDataPtr(key, &usage)` (0x3d83b8): the usage area of the bank the key names
/// (the bytes after its event offsets: `data + 0x18 + ((events * 2 + 3) & ~3)`). `out` is kept
/// when no bank matches.
pub fn find_bank_data_ptr(c: &mut Cpu, key: u32, out: u32) -> bool {
    let Some(slot) = find_bank_slot(c, key) else {
        return false;
    };
    let data = rw(c, slot);
    let n = rh(c, data + BANK_EVENT_COUNT);
    let usage = data
        .wrapping_add((n << 1).wrapping_add(3) & !3)
        .wrapping_add(0x18);
    ww(c, out, usage);
    true
}

/// `void SPCH_QueueEvent(key, n, ...)` (0x3d76f0): `SPCH_QueueEventArgs` with the event key and
/// the `n` argument words that follow it (the others zero; at most 19). The old body left the
/// stale stack words of its 20-word buffer after them.
pub fn queue_event(c: &mut Cpu, key: u32, extra: &[u32]) -> R<u32> {
    lend(c, 0x60, |c, sp| {
        ww(c, sp, key);
        for i in 0..19u32 {
            let v = extra.get(i as usize).copied().unwrap_or(0);
            ww(c, sp + 4 + 4 * i, v);
        }
        call_queue_event_args(c, sp)
    })
}

/// `bool SPCH_QueueEventArgs(args)` (0x3d7418): queue the speech event `args[0]` (a 4-byte key
/// and 19 argument words), 1 when queued. Not re-entrant: `gp + 0x1758` is set while it works (a
/// call that finds it set returns 0 and clears it, as the old body did). The event is
/// `FindEvent(key)` and its bank the first slot of the key's ids; the bank's registration key is
/// the channel. A chained event (flag bit 5 of its entry) follows the channel's newest requests
/// (both request words below 16) and takes the priority of the newest plain one; it frees that
/// one when no slot comes. A plain event must pass its chance roll (`RandomNoRepeat(100)`
/// against its signed chance byte at +9) and takes its own priority. The record gets the time,
/// a sequence number within one clock value (`gp + 0x1750`, `gp + 0x1754`), the event, the
/// channel and the argument words, and the channel's request words.
pub fn queue_event_args(c: &mut Cpu, args: u32) -> R<u32> {
    let busy = gp(c).wrapping_add(GP_QUEUE_BUSY);
    let mut result = 0;
    if rw(c, busy) == 0 {
        ww(c, busy, 1);
        result = enqueue(c, args)?;
    }
    ww(c, busy, 0);
    Ok(result)
}

fn enqueue(c: &mut Cpu, args: u32) -> R<u32> {
    let event = lend(c, 0x10, |c, sp| -> R<u32> {
        copy_key(c, args, sp);
        call_find_event(c, sp)
    })?;
    if event == 0 {
        return Ok(0);
    }
    let Some(bank_slot) = find_bank_slot(c, args) else {
        return Ok(0);
    };
    let channel = rw(c, bank_slot + 4);
    let flags = rb(c, event + EV_FLAGS);
    let chained = (flags >> 5) & 1 != 0;
    let words = channel << 2;
    let (priority, newest, plain);
    if chained {
        let b = rw(c, REQ.wrapping_add(REQ_WORD_B).wrapping_add(words));
        let a = rw(c, REQ.wrapping_add(REQ_WORD_A).wrapping_add(words));
        if b >= 0x10 || a >= 0x10 {
            return Ok(0);
        }
        let head_event = rw(c, rec(b) + REC_EVENT);
        priority = rh(c, head_event + EV_PRIORITY);
        newest = a;
        plain = b;
    } else {
        let chance = rb(c, event + 9) as i8 as i32;
        let roll = call_random_no_repeat(c, 100, u32::MAX)? as i32;
        if chance < roll {
            return Ok(0);
        }
        priority = rh(c, event + EV_PRIORITY);
        newest = 0;
        plain = 0;
    }
    let slot = call_alloc_queue_slot(c, priority, channel, chained as u32)? as i32;
    if slot < 0 {
        if chained {
            call_free_queue_slot(c, plain)?;
        }
        return Ok(0);
    }
    let now = gcall(c, GET_TIME, NO_ARGS)?;
    let base = gp(c);
    let last_at = base.wrapping_add(GP_LAST_TIME);
    let seq_at = base.wrapping_add(GP_SEQ);
    if now != rw(c, last_at) {
        wh(c, seq_at, 0);
    } else {
        let n = rh(c, seq_at) + 1;
        wh(c, seq_at, n);
    }
    let seq = rh(c, seq_at);
    ww(c, last_at, now);
    let r = rec(slot as u32);
    ww(c, r + REC_EVENT, event);
    wb(c, r + REC_CHAN, channel);
    wh(c, r + REC_SEQ, seq);
    ww(c, r + REC_TIME, now);
    wh(c, r + REC_NEXT, 0xffff);
    wh(c, r + REC_CONT, chained as u32);
    if chained {
        wh(c, rec(newest) + REC_NEXT, slot as u32);
    }
    for i in 0..20u32 {
        let v = rw(c, args.wrapping_add(4 * i));
        ww(c, r + REC_ARGS + 4 * i, v);
    }
    if !chained {
        let counter = REQ.wrapping_add(words);
        let n = rw(c, counter).wrapping_add(1);
        ww(c, counter, n);
    }
    wb(c, r + REC_USED, 1);
    ww(
        c,
        REQ.wrapping_add(REQ_WORD_A).wrapping_add(words),
        slot as u32,
    );
    if !chained {
        ww(
            c,
            REQ.wrapping_add(REQ_WORD_B).wrapping_add(words),
            slot as u32,
        );
    }
    Ok(1)
}

/// `int SPCH_SelectRequest(list, channel)` (0x3d7760): the request to play next on `channel`, or
/// -1. Candidates are the chain heads in use on the channel (not continuations) whose event id
/// is in `list` (a `{count, ids}` record, when given). An expired one (lifetime passed, the
/// clock being `GetTime() + gp[0x174c]`) is freed; so is none otherwise: in channel mode 1 an
/// event with flag bit 0 yields when its priority is below the minimum priority (+0x16) of the
/// bank its key names. The highest priority wins, then the youngest, then the larger sequence
/// number.
pub fn select_request(c: &mut Cpu, list: u32, channel: u32) -> R<i32> {
    let mut best: i32 = -1;
    let mut best_age: u64 = u64::MAX;
    let mut max_priority: i32 = 0;
    let mut best_seq: u32 = 0;
    let clock = gcall(c, GET_TIME, NO_ARGS)?;
    let base = gp(c);
    let offset = rw(c, base.wrapping_add(GP_TIME_OFFSET));
    let now = clock.wrapping_add(offset);
    for i in 0..16u32 {
        let r = rec(i);
        if rb(c, r + REC_USED) == 0 {
            continue;
        }
        if rb(c, r + REC_CHAN) != channel {
            continue;
        }
        if rhs(c, r + REC_CONT) != 0 {
            continue;
        }
        let event = rw(c, r + REC_EVENT);
        let mut in_list = true;
        if list != 0 {
            let id = rh(c, event);
            let count = rw(c, list) as i32;
            in_list = false;
            if count > 0 {
                let ids = rw(c, list + 4);
                for j in 0..count as u32 {
                    if rh(c, ids.wrapping_add(2 * j)) == id {
                        in_list = true;
                        break;
                    }
                }
            }
        }
        let queued = rw(c, r + REC_TIME);
        let age = ssx3_ee_rt::cpu::sx(now.wrapping_sub(queued));
        let lifetime = rh(c, event + EV_LIFETIME) as u64;
        let expired = lifetime != 0 && lifetime < age;
        let mut blocked = false;
        let mode = rw(c, CHANNEL_MODES.wrapping_add(channel << 2));
        if mode == 1
            && rb(c, event + EV_FLAGS) & 1 != 0
            && let Some(slot) = find_bank_slot(c, r + REC_ARGS)
        {
            let data = rw(c, slot);
            let minimum = rh(c, data + 0x16);
            blocked = rh(c, event + EV_PRIORITY) < minimum;
        }
        if expired {
            call_free_queue_slot(c, i)?;
            continue;
        }
        if !in_list || blocked {
            continue;
        }
        let priority = rh(c, event + EV_PRIORITY) as i32;
        let seq = rh(c, r + REC_SEQ);
        let better = if max_priority < priority {
            true
        } else {
            priority == max_priority && (age < best_age || (age == best_age && best_seq < seq))
        };
        if better {
            best = i as i32;
            best_age = age;
            max_priority = max_priority.max(priority);
            best_seq = seq;
        }
    }
    Ok(best)
}

/// `int SPCH_DequeueChannel(channel)` (0x3d7ec8): take the next request of a channel with queued
/// requests and build its sentence; the build result (0 when nothing was built). A request is
/// chosen with `SelectRequestForChannel` until the accept hook (`HOOKS + 0xc`, called with a
/// copy of the request's key) agrees (1) or there is none (then 0); a refused one is freed. The
/// channel's older requests are purged, the play list reset and the chain of requests built
/// (`BuildSentenceWithFallback`) until one fails or the chain ends; the chosen head is freed.
pub fn dequeue_channel(c: &mut Cpu, channel: u32) -> R<u32> {
    if rw(c, REQ.wrapping_add(channel << 2)) == 0 {
        return Ok(0);
    }
    let head = loop {
        let i = call_select_request_for_channel(c, channel)? as i32;
        if i < 0 {
            return Ok(0);
        }
        let key_at = rec(i as u32).wrapping_add(REC_ARGS);
        let hook = rw(c, HOOKS + HOOK_ACCEPT);
        let approved = if hook != 0 {
            lend(c, 0x10, |c, sp| -> R<u32> {
                copy_key(c, key_at, sp);
                gcall(c, hook, [sp])
            })?
        } else {
            1
        };
        if approved == 1 {
            break i as u32;
        }
        call_free_queue_slot(c, i as u32)?;
    };
    call_purge_channel_requests(c, head)?;
    gcall(c, RESET_SENTENCE, NO_ARGS)?;
    let mut current = head;
    let mut built;
    loop {
        built = call_build_sentence_with_fallback(c, current)?;
        let next = rhs(c, rec(current).wrapping_add(REC_NEXT));
        current = next as u32;
        if next == -1 || built == 0 {
            break;
        }
    }
    call_free_queue_slot(c, head)?;
    Ok(built)
}

/// `int SPCH_ServiceChannel(channel)` (0x3d8040): not re-entrant (`gp + 0x175c`; a call that
/// finds it set returns 0 and clears it). When the play list is the channel's and has phrases,
/// or a request could be dequeued, play the sentence; its result.
pub fn service_channel(c: &mut Cpu, channel: u32) -> R<u32> {
    let busy = gp(c).wrapping_add(GP_SERVICE_BUSY);
    let mut result = 0;
    if rw(c, busy) == 0 {
        ww(c, busy, 1);
        let pending = call_has_pending_sentence(c, channel)? != 0;
        let play = pending || call_dequeue_channel(c, channel)? != 0;
        if play {
            result = call_play_sentence(c, channel)?;
        }
    }
    ww(c, busy, 0);
    Ok(result)
}

/// `int SPCH_BuildSentenceWithFallback(request)` (0x3da418): build the sentence of a request
/// (`BuildSentence` of its argument words); when that gives 0 and the fallback hook
/// (`HOOKS + 0x10`) is set, ask it (`hook(i, args)`, i from 0) and build again as long as it
/// answers 0 or more, going on while it answers more than 0 and nothing was built. A negative
/// result is 0.
pub fn build_sentence_with_fallback(c: &mut Cpu, request: u32) -> R<u32> {
    let args = rec(request).wrapping_add(REC_ARGS);
    let mut built = call_build_sentence(c, args)?;
    if built == 0 && rw(c, HOOKS + HOOK_FALLBACK) != 0 {
        let mut i = 0;
        loop {
            let hook = rw(c, HOOKS + HOOK_FALLBACK);
            if hook == 0 {
                halt(
                    c,
                    "SPCH_BuildSentenceWithFallback: the fallback hook went away",
                );
                return Ok(0);
            }
            let answer = gcall(c, hook, [i, args])? as i32;
            if answer >= 0 {
                built = call_build_sentence(c, args)?;
            }
            i += 1;
            if !(built == 0 && answer > 0) {
                break;
            }
        }
    }
    Ok(if (built as i32) >= 0 { built } else { 0 })
}

/// `int SPCH_CalcBufferSize(rate, bits, mode)` (0x3d6778): `rate * bits / 8` bytes, a tenth of it
/// in mode 1 and two sevenths in mode 2 (signed 32-bit arithmetic).
pub fn calc_buffer_size(rate: i32, bits: i32, mode: u64) -> i32 {
    let product = rate.wrapping_mul(bits);
    let bytes = (if product > -1 {
        product
    } else {
        product.wrapping_add(7)
    }) >> 3;
    match mode {
        1 => bytes / 10,
        2 => bytes.wrapping_shl(1) / 7,
        _ => bytes,
    }
}

/// `int SPCH_AddEventTable(data, key)` (0x3d66c0): `RegisterEventTable` for keys below 8, else 0.
pub fn add_event_table(c: &mut Cpu, data: u32, key: u32) -> R<u32> {
    if key < 8 {
        call_register_event_table(c, data, key)
    } else {
        Ok(0)
    }
}

/// `int SPCH_RegisterEventTable(data, key)` (0x3d6498): register a speech bank (header halfword
/// 0xc03) in the first free bank slot with its key; 1 when it was stored, 0 when the bank (the
/// ids `GetBankIdBytes` reads, against data bytes 9 and 8) is already registered, the table is
/// full or the header is wrong. Unless it was already registered, the usage bytes (one per
/// event table entry, byte +0x12 of them) of every bank slot with this key are then set to 0xff.
pub fn register_event_table(c: &mut Cpu, data: u32, key: u32) -> R<u32> {
    if rh(c, data) != 0xc03 {
        return Ok(0);
    }
    let (bank_id, sub_id) = lend(c, 0x10, |c, sp| -> R<(u32, u32)> {
        ww(c, sp, 0);
        ww(c, sp + 4, 0);
        call_get_bank_id_bytes(c, data, sp, sp + 4)?;
        let bank_id = rw(c, sp);
        let sub_id = rw(c, sp + 4);
        Ok((bank_id, sub_id))
    })?;
    for i in 0..8u32 {
        let slot = rw(c, BANKS + 8 * i);
        if slot != 0 && rb(c, slot + BANK_ID_B) == sub_id && rb(c, slot + BANK_ID_A) == bank_id {
            return Ok(0);
        }
    }
    let mut stored = 0;
    for i in 0..8u32 {
        let at = BANKS + 8 * i;
        if rw(c, at) == 0 {
            ww(c, at, data);
            ww(c, at + 4, key);
            stored = 1;
            break;
        }
    }
    for i in 0..8u32 {
        let at = BANKS + 8 * i;
        let bank = rw(c, at);
        if bank == 0 || rw(c, at + 4) != key {
            continue;
        }
        let events = rh(c, bank + BANK_EVENT_COUNT);
        let n = rb(c, bank + 0x12);
        let usage = bank
            .wrapping_add((events << 1).wrapping_add(3) & !3)
            .wrapping_add(0x18);
        for k in 0..n {
            wb(c, usage.wrapping_add(k), 0xff);
        }
    }
    Ok(stored)
}

/// `int SPCH_AddBank(table)` (0x3d69f0): put a speech table into the first free slot of the
/// table array (`gp + 0x1734`, `gp + 0x1738` slots); the slot, or -1 (no array, a table whose
/// history ring is not fresh, no free slot). A table with a history (+6) must have write
/// position 0 and all entries 0xff. A random-subset table (flags bit 7) has the subset map
/// (after the row area; its first byte is the subset count) prepared: the bits of the rows
/// `index * rows / count` up to `(index + 1) * rows / count` are set, the index being the seed
/// (`gp + 0x1744`) modulo the count.
pub fn add_bank(c: &mut Cpu, table: u32) -> i32 {
    let base = gp(c);
    let slots = rw(c, base.wrapping_add(GP_TABLES));
    if slots == 0 {
        return -1;
    }
    adopt(c, table);
    let head = bank(c, table);
    let w = head.rows;
    let history = head.history;
    let rows_end = head.area_end();
    let subset = head.subset();
    if history != 0 {
        let ring = head.ring();
        if tbyte(c, table, ring) != 0 {
            return -1;
        }
        if first_not(c, table, ring.wrapping_add(1), history, 0xff).is_some() {
            return -1;
        }
    }
    let count = rw(c, base.wrapping_add(GP_TABLE_COUNT)) as i32;
    let mut free = -1;
    for i in 0..count.max(0) {
        if slot(c, slots, i as u32) == 0 {
            free = i;
            break;
        }
    }
    if free < 0 {
        return -1;
    }
    if subset {
        let n = tbyte(c, table, rows_end);
        if n > 0 {
            let seed = rw(c, base.wrapping_add(GP_SEED));
            let index = seed % n;
            let first = index.wrapping_mul(w);
            let start = first / n;
            let end = first.wrapping_add(w) / n;
            let mut bit = start & 7;
            let mut at = rows_end.wrapping_add((start >> 3) + 1);
            let mut left = end.wrapping_sub(start) as i32;
            while left > 0 {
                let byte = tbyte(c, table, at) | (1 << bit);
                tset(c, table, at, byte);
                bit += 1;
                if bit == 8 {
                    bit = 0;
                    at = at.wrapping_add(1);
                }
                left -= 1;
            }
        }
    }
    set_slot(c, slots, free as u32, table);
    free
}

/// The part of an event after its variant offsets, tag records and constraint records: the
/// argument mask word, then one 16-bit mask per part.
fn event_tail(c: &mut Cpu, event: u32) -> u32 {
    let b6 = rb(c, event + 6);
    let b7 = rb(c, event + 7);
    let tags = b7 & 0xf;
    let constraints = (((b7 << 24) as i32) >> 28) as u32;
    event
        .wrapping_add(((b6 << 1) + 3) & 0x3fc)
        .wrapping_add(0xc)
        .wrapping_add((tags * 3).wrapping_add(3) & !3)
        .wrapping_add(constraints.wrapping_mul(3).wrapping_add(3) & !3)
}

/// The argument mask of a request: test `i` (two bits of the event's mask word) passes when its
/// code is 1 and `args[i + 1] != 0`, or 2 and `args[i + 1] != -1`; bit `i` (below 16) is set
/// for each that passes.
fn arg_mask(c: &mut Cpu, event: u32, args: u32) -> u32 {
    let tail = event_tail(c, event);
    let word = rw(c, tail);
    let mut mask = 0;
    for i in 0..20u32 {
        let code = (word >> ((2 * i) & 31)) & 3;
        let value = rw(c, args.wrapping_add(4 + 4 * i));
        let pass = match code {
            1 => value != 0,
            2 => value != u32::MAX,
            _ => false,
        };
        if pass && i < 16 {
            mask |= 1 << i;
        }
    }
    mask
}

/// `int SPCH_BuildSentence(args)` (0x3d9fb0): build the sentence of the speech request `args`
/// (`args[0]` the event key, `args[1..]` its arguments), the result of the part that resolved
/// (1), 0 when none did, -1 when the event has no parts. The event is `FindEvent(key)`, its bank
/// `FindBankUserData(key)` (the channel). The event is skipped when it is the channel's last one
/// and has been repeated up to its limit (signed byte +8, when above 0). The channel mode is
/// kept (1 only for events with flag bit 0); a mode other than 0 asks `FindBankField14` for a
/// threshold. `EvalPartChoice` asks the condition hook about the event's tags (a result and a
/// negative mask), `PickWeighted` orders the parts, and an event with flag bit 3 gets an
/// argument mask (`arg_mask`) its parts' masks must equal. In that order each part that passes
/// its chance roll (`RandomNoRepeat(100) < part[1]`) and `CheckEventMasks` gets a fresh
/// selection set; `ChooseEventSamples` and `ResolveEventParts` must succeed, and the sentence
/// is then appended (`SentenceAppend(set, channel, event, part, index, args)`).
pub fn build_sentence(c: &mut Cpu, args: u32) -> R<u32> {
    lend(c, 0x280, |c, sp| {
        let order = sp;
        let set = sp + 0x100;
        let key = sp + 0x240;
        let negmask = sp + 0x250;
        let user_at = sp + 0x254;
        for i in 0..0x260 / 4 {
            ww(c, sp + 4 * i, 0);
        }
        copy_key(c, args, key);
        let event = call_find_event(c, key)?;
        if event == 0 {
            return Ok(0);
        }
        if call_find_bank_user_data(c, key, user_at)? == 0 {
            return Ok(0);
        }
        let user = rw(c, user_at);
        let line = CHANNEL_LINES.wrapping_add(user << 3);
        if rh(c, event) == rh(c, line) {
            let limit = rb(c, event + 8) as i8 as i32;
            if limit > 0 && !((rw(c, line + LINE_REPEATS) as i32) < limit) {
                return Ok(0);
            }
        }
        let mut mode = rw(c, CHANNEL_MODES.wrapping_add(user << 2));
        if rb(c, event + EV_FLAGS) & 1 == 0 && mode == 1 {
            mode = 0;
        }
        let mut threshold = 0;
        if mode != 0 {
            threshold = call_find_bank_field14(c, key)?;
        }
        let eval = call_eval_part_choice(c, key, event, args, negmask)?;
        call_pick_weighted(c, event, order)?;
        let parts = rb(c, event + 6);
        if parts == 0 {
            return Ok(u32::MAX);
        }
        let has_masks = (rb(c, event + EV_FLAGS) >> 3) & 1 != 0;
        let mut wanted = 0;
        if has_masks {
            wanted = arg_mask(c, event, args);
        }
        let tail = event_tail(c, event);
        let mut pos = 0;
        loop {
            let index = rb(c, order + pos);
            if index >= parts {
                return Ok(0);
            }
            let offset = rh(c, event + 0xc + 2 * index);
            let part = event.wrapping_add(offset << 2);
            let roll = call_random_no_repeat(c, 100, u32::MAX)? as i32;
            let mut ok = roll < rb(c, part + 1) as i32;
            if ok {
                ok = call_check_event_masks(c, event, part, args)? != 0;
            }
            if ok && has_masks {
                ok = rh(c, tail + 4 + 2 * index) == wanted;
            }
            if ok {
                wb(c, set + SET_COUNT, 0);
                wb(c, set + SET_NSLOTS, 0);
                for q in 0..12u32 {
                    wb(c, set + 7 + 8 * q, 0);
                }
                let negative = rb(c, negmask);
                let chosen = gcall6(
                    c,
                    CHOOSE_EVENT_SAMPLES,
                    [set, part, args, eval, negative, mode],
                )? as i32;
                if chosen > 0 {
                    let resolved =
                        gcall6(c, RESOLVE_EVENT_PARTS, [key, set, part, mode, threshold, 0])?;
                    if resolved != 0 {
                        gcall6(c, SENTENCE_APPEND, [set, user, event, part, index, args])?;
                        return Ok(resolved);
                    }
                }
            }
            pos += 1;
            if pos >= parts {
                return Ok(0);
            }
        }
    })
}

/// Append row `row` to a selection set (the count at +0x61, the rows from +0x62; 200 at most):
/// 1 when it fitted.
fn set_append(c: &mut Cpu, set: u32, row: u32) -> u32 {
    let n = rb(c, set + SET_COUNT);
    if n < SET_MAX {
        wb(c, set + SET_LIST + n, row);
        wb(c, set + SET_COUNT, n + 1);
        1
    } else {
        0
    }
}

/// For every mark condition (kind 0xfe) of `cond` whose column byte has bit 7, set bit
/// `tags[k]` in the selection's variable word `column & 0x7f` (the words after the selection's
/// slot list).
fn mark_tags(c: &mut Cpu, sel: u32, cond: u32, tags: u32) {
    let count = rb(c, cond + COND_COUNT) as i8 as i32;
    let a = ((rb(c, sel + 4) >> 2) + 3) & !3;
    let b = ((rb(c, sel + 6) << 2) + 3) & !3;
    let words = sel.wrapping_add(a).wrapping_add(8).wrapping_add(b);
    for k in 0..count.max(0) as u32 {
        if rb(c, cond + COND_KIND + k) != 0xfe {
            continue;
        }
        let column = rb(c, cond + COND_OFFSET + k);
        if column & 0x80 == 0 {
            continue;
        }
        let value = rb(c, tags.wrapping_add(k));
        let at = words.wrapping_add((column & 0x7f) << 2);
        let word = rw(c, at) | (1u32 << (value & 31));
        ww(c, at, word);
    }
}

/// `int SPCH_ChooseSample(set, sel, event, cond, tbl)` (0x3d88c8): append to `set` the rows of
/// the speech table the slot `event` names (halfword at +0) that suit the condition `cond`;
/// the number appended. The table's per-column mask words must overlap the condition's values
/// (`tbl[id]`, for ids other than 0, 0xfe and 0xff). Then for every row: its tags must match
/// (`MatchConditions(sel, cond, tbl, tags)`) and the row be allowed (`IsSampleAllowed`); a row
/// that is not in the table's history is appended (and its tags marked in `sel` when `cond` has
/// a mark condition); when none was new, the allowed row played longest ago (the largest
/// `HistoryFind`) is appended instead.
pub fn choose_sample(c: &mut Cpu, set: u32, sel: u32, event: u32, cond: u32, tbl: u32) -> R<u32> {
    let cond_count = rb(c, cond + COND_COUNT) as i8 as i32;
    let mut has_mark = false;
    for i in 0..cond_count.max(0) as u32 {
        if rb(c, cond + COND_KIND + i) == 0xfe {
            has_mark = true;
            break;
        }
    }
    let base = gp(c);
    let tables = rw(c, base.wrapping_add(GP_TABLES));
    let which = rhs(c, event) as u32;
    let speech = slot(c, tables, which);
    let head = bank(c, speech);
    let rows = head.rows;
    let cols = head.cols();
    let masks = (rows.wrapping_mul(cols + 2).wrapping_add(0xf)) & 0x3ffc;
    let mut holds = true;
    for i in 0..cols {
        let id = rb(c, cond + COND_KIND + i);
        if id != 0 && id != 0xff && id != 0xfe {
            let mask = tword(c, speech, masks.wrapping_add(4 * i));
            let value = rw(c, tbl.wrapping_add(id << 2));
            if mask & value == 0 {
                holds = false;
                break;
            }
        }
    }
    let mut appended = 0u32;
    if !holds {
        return Ok(appended);
    }
    let stride = cols + 2;
    let first = speech + 0xc;
    let mut tags = speech + 0xe;
    let mut oldest_age = 0i32;
    let mut oldest: i32 = -1;
    if rows != 0 {
        let mut i = 0u32;
        loop {
            let matches = call_match_conditions(c, sel, cond, tbl, tags)?;
            let next = tags.wrapping_add(stride);
            if matches != 0 && call_is_sample_allowed(c, event, speech, i)? != 0 {
                let age = call_history_find(c, speech, i)? as i32;
                if age > 0 {
                    if oldest_age < age {
                        oldest_age = age;
                        oldest = i as i32;
                    }
                } else {
                    appended = appended.wrapping_add(set_append(c, set, i));
                    if has_mark {
                        mark_tags(c, sel, cond, tags);
                    }
                }
            }
            i += 1;
            tags = next;
            if i >= rows {
                break;
            }
        }
    }
    if appended != 0 || oldest == -1 {
        return Ok(appended);
    }
    appended = set_append(c, set, oldest as u32);
    if has_mark {
        let entry = first.wrapping_add((oldest as u32).wrapping_mul(stride));
        mark_tags(c, sel, cond, entry.wrapping_add(2));
    }
    Ok(appended)
}

/// `int SPCH_ChooseEventSamples(set, part, args, flags, ignore, mode)` (0x3d9088): choose the
/// samples of every slot of a phrase part. 0 for a part of 13 or more slots, a part whose kind
/// (`part[4] & 3`: 0 any mode, 1 mode 2 only, 2 not mode 2, 3 none) does not suit `mode`, or
/// flags that do not match (`MatchFlags`). The part's variable words are cleared and the set's
/// slot count (+0x60) set. Then up to 200 rounds each go over the slots: one whose mark
/// conditions (id 0xff, column byte with bit 7: a variable word that must be nonzero) hold and
/// that is not done yet gets its bank (condition kind 0: `FindBankById`, 1: `FindBank` of the
/// argument `cond[2]` below 20, 2: `FindBankById` holding the argument sample
/// `BankHasSample`), its start (the set's count) and its rows (`ChooseSample`, whose count is
/// the length); a slot without a bank or rows fails the whole call. The result is 1 when all
/// slots finished before the rounds ran out.
pub fn choose_event_samples(
    c: &mut Cpu,
    set: u32,
    part: u32,
    args: u32,
    flags: u32,
    ignore: u32,
    mode: u32,
) -> R<u32> {
    let n = rb(c, part + 4) >> 2;
    if n >= 13 {
        return Ok(0);
    }
    let kind = rb(c, part + 4) & 3;
    let mode_ok = match kind {
        0 => true,
        1 => mode == 2,
        2 => mode != 2,
        _ => false,
    };
    if !mode_ok {
        return Ok(0);
    }
    if call_match_flags(c, flags & 0xff, ignore & 0xff, part)? == 0 {
        return Ok(0);
    }
    let cleared = part
        .wrapping_add(((n + 3) & 0x7c) + 8)
        .wrapping_add(rb(c, part + 6) << 2);
    for k in 0..rb(c, part + 5) {
        ww(c, cleared.wrapping_add(4 * k), 0);
    }
    wb(c, set + SET_NSLOTS, n);
    let mut tries = 200;
    loop {
        let mut all = true;
        tries -= 1;
        for i in 0..n {
            let slot = set + 8 * i;
            let list = rb(c, part + 8 + i);
            let cond = part.wrapping_add(list << 2);
            let cond_count = rb(c, cond + COND_COUNT) as i8 as i32;
            let mut holds = true;
            for k in 0..cond_count.max(0) as u32 {
                if rb(c, cond + COND_KIND + k) != 0xff {
                    continue;
                }
                let column = rb(c, cond + COND_OFFSET + k);
                if column == 0xff || column & 0x80 == 0 {
                    continue;
                }
                let a = ((rb(c, part + 4) >> 2) + 3) & !3;
                let b = ((rb(c, part + 6) << 2) + 3) & !3;
                let words = part.wrapping_add(a).wrapping_add(8).wrapping_add(b);
                if words != 0 && rw(c, words.wrapping_add((column & 0x7f) << 2)) == 0 {
                    holds = false;
                    break;
                }
            }
            if !holds {
                all = false;
                continue;
            }
            if rb(c, slot + SLOT_DONE) != 0 {
                continue;
            }
            let started = rb(c, set + SET_COUNT);
            wb(c, slot + SLOT_START, started);
            let bank_id = rh(c, cond);
            let how = rb(c, cond + 3);
            let arg_index = rb(c, cond + 2);
            wh(c, slot + 2, 0xffff);
            wh(c, slot, 0xffff);
            match how {
                1 => {
                    if arg_index < 20 {
                        let sample = rh(c, args.wrapping_add(arg_index << 2));
                        let found = call_find_bank(c, bank_id, sample)?;
                        wh(c, slot, found);
                    }
                }
                0 => {
                    let found = call_find_bank_by_id(c, bank_id)?;
                    wh(c, slot, found);
                }
                2 => {
                    let mut found = call_find_bank_by_id(c, bank_id)?;
                    let at = args.wrapping_add(arg_index << 2);
                    let sample = rw(c, at);
                    if call_bank_has_sample(c, found, sample)? == 0 {
                        found = u32::MAX;
                    } else {
                        let low = rh(c, at);
                        wh(c, slot + 2, low);
                    }
                    wh(c, slot, found);
                }
                _ => {}
            }
            if rhs(c, slot) < 0 {
                return Ok(0);
            }
            c.g[T0][0] = ssx3_ee_rt::cpu::sx(args);
            let rows = gcall(c, CHOOSE_SAMPLE, [set, part, slot, cond])?;
            if rows == 0 {
                return Ok(0);
            }
            wb(c, slot + SLOT_LEN, rows);
            wb(c, slot + SLOT_DONE, 1);
        }
        if all || tries <= 0 {
            break;
        }
    }
    Ok(if tries == 0 { 0 } else { 1 })
}

/// `int SPCH_PlaySentence(channel)` (0x3d9bd8): when the play list is `channel`'s and has
/// phrases, play its parts in order and answer the number of slots played; then reset the list.
/// Each part is reported to `NotifyPartCallback(key, event, variant, key address)`; with a play
/// callback (`HOOKS + 8`) every slot's tags (up to 4 per slot, the types at +0xc of its
/// condition, 0xff for none) are decoded and handed to it as `callback(key, parameter, 1 <<
/// tag, bank type)`, and the part is reported to `NotifyPlayCallback`. The first part also
/// records the channel's last event (`CHANNEL_LINES`): the key and a repeat count of 1, or one
/// more repeat when it is the same event. The bank type word handed to the callback is 0 where
/// the old body passed a stack word `FindBankType` did not write (no bank).
pub fn play_sentence(c: &mut Cpu, channel: u32) -> R<u32> {
    let mut played = 0u32;
    let phrases = rw(c, SENT + SENT_PHRASES) as i32;
    if rw(c, SENT) == channel && phrases > 0 {
        lend(c, 0x40, |c, sp| -> R<()> {
            let mut i = 0u32;
            loop {
                play_part(c, sp, channel, i, &mut played)?;
                i += 1;
                if (i as i32) >= phrases {
                    return Ok(());
                }
            }
        })?;
    }
    gcall(c, RESET_SENTENCE, NO_ARGS)?;
    Ok(played)
}

/// Part `i` of the play list. `sp` holds the key copy (0), the decode record (+0x10) and the
/// bank type word (+0x20).
fn play_part(c: &mut Cpu, sp: u32, channel: u32, i: u32, played: &mut u32) -> R<()> {
    let record = SENT + SENT_RECS + i * SENT_REC_SIZE;
    let key_at = record + PART_ARGS;
    copy_key(c, key_at, sp);
    let event = rw(c, record);
    let variant = rb(c, record + PART_VARIANT);
    gcall(c, NOTIFY_PART_CALLBACK, [sp, event, variant, key_at])?;
    let event = rw(c, record);
    let phrase = rw(c, record + 4);
    if rw(c, HOOKS + HOOK_PLAY) != 0 {
        ww(c, sp + 0x20, 0);
        call_find_bank_type(c, sp, sp + 0x20)?;
        let slots = rb(c, phrase + LAYER_CNT) >> 2;
        for j in 0..slots {
            let line = SENT + SENT_LINE_LIST + 8 * played.wrapping_add(j);
            let list = rb(c, phrase + LAYER_LIST + j);
            let types = phrase.wrapping_add(list << 2).wrapping_add(COND_TYPES);
            for k in 0..4u32 {
                let tag_type = rb(c, types + k);
                if tag_type == 0xff {
                    continue;
                }
                let parameter = call_get_event_param(c, event, tag_type)?;
                let base = gp(c);
                let tables = rw(c, base.wrapping_add(GP_TABLES));
                let which = rhs(c, line) as u32;
                let bank = slot(c, tables, which);
                let row = rh(c, line + 4);
                if call_decode_sample_entry(c, bank, row, sp + 0x10)? != 0 {
                    let tag = rb(c, sp + 0x1c + k);
                    let callback = rw(c, HOOKS + HOOK_PLAY);
                    let kind = rw(c, sp + 0x20);
                    gcall(c, callback, [sp, parameter, 1u32 << (tag & 31), kind])?;
                }
            }
        }
    }
    let phrase = rw(c, record + 4);
    call_notify_play_callback(c, phrase, sp, *played)?;
    let phrase = rw(c, record + 4);
    let slots = rb(c, phrase + LAYER_CNT) >> 2;
    *played = played.wrapping_add(slots);
    if i == 0 {
        let line = CHANNEL_LINES.wrapping_add(channel << 3);
        let entry = rh(c, sp);
        if entry == rh(c, line) {
            let n = rw(c, line + LINE_REPEATS).wrapping_add(1);
            ww(c, line + LINE_REPEATS, n);
        } else {
            copy_key(c, sp, line);
            ww(c, line + LINE_REPEATS, 1);
        }
    }
    Ok(())
}

// --- The third list: state, banks and table slots. --------------------------------------------

const CLEAR_EVENT_TABLES: u32 = 0x003d_8278;
const RESET_BANK_TABLE: u32 = 0x003d_6d40;
const RESET_QUEUE: u32 = 0x003d_71d8;
const CLEAR_BANK_TABLE: u32 = 0x003d_6d30;

/// The queue entry point `InitState` stores at `gp + 0x173c` (`SPCH_QueueEvent`).
const QUEUE_EVENT_FN: u32 = 0x003d_76f0;
/// `gp` offsets: the queue entry point, the driver-up marker (`SPCH_UP` while it is up).
const GP_QUEUE_FN: u32 = 0x173c;
const GP_INIT: u32 = 0x1730;
const SPCH_UP: u32 = 0x0178_9a34;
/// The configuration block `SPCH_GetConfig` returns: three words, zeroed by `InitState`.
const CONFIG: u32 = 0x0044_ffa8;
/// The per-channel mode words (8) `InitState` clears.
const MODE_WORDS: u32 = 0x0045_06a0;

/// `int SPCH_InitState(hook, seed, bufferSize)` (0x3d6840): store the hook and the buffer size,
/// clear the config block and the play and condition hooks, publish the queue entry point and
/// the seed, then seed the generator, reset the sentence, the time offset, the mode words, the
/// event tables, the channel lines, the bank table and the queue, and mark the driver up.
/// Returns 1.
pub fn init_state(c: &mut Cpu, hook: u32, seed: u32, size: u32) -> R<u32> {
    let base = gp(c);
    ww(c, HOOKS, hook);
    ww(c, base.wrapping_add(GP_BUFFER_SIZE), size);
    ww(c, HOOKS + HOOK_PLAY, 0);
    ww(c, CONFIG, 0);
    ww(c, CONFIG + 4, 0);
    ww(c, CONFIG + 8, 0);
    ww(c, base.wrapping_add(GP_QUEUE_FN), QUEUE_EVENT_FN);
    ww(c, HOOKS + HOOK_CONDITION, 0);
    ww(c, base.wrapping_add(GP_SEED), seed);
    call_seed_random(c, seed)?;
    gcall(c, RESET_SENTENCE, NO_ARGS)?;
    call_set_time_offset(c, 0)?;
    for i in 0..8 {
        ww(c, MODE_WORDS + 4 * i, 0);
    }
    gcall(c, CLEAR_EVENT_TABLES, NO_ARGS)?;
    for i in 0..8 {
        let line = CHANNEL_LINES + 8 * i;
        wh(c, line, 0xffff);
        ww(c, line + 4, 0);
    }
    gcall(c, RESET_BANK_TABLE, NO_ARGS)?;
    gcall(c, RESET_QUEUE, NO_ARGS)?;
    ww(c, base.wrapping_add(GP_INIT), SPCH_UP);
    Ok(1)
}

/// `void SPCH_SetBankTable(count, table)` (0x3d6c60): remember the table array and its slot
/// count, and clear the slots when there is an array.
pub fn set_bank_table(c: &mut Cpu, count: u32, table: u32) {
    let base = gp(c);
    ww(c, base.wrapping_add(GP_TABLE_COUNT), count);
    ww(c, base.wrapping_add(GP_TABLES), table);
    if table == 0 || (count as i32) <= 0 {
        return;
    }
    adopt_slots(c, table);
    for i in 0..count {
        set_slot(c, table, i, 0);
    }
}

/// `void SPCH_ResetQueue(void)` (0x3d71d8): the eight channels get counter 0 and request words
/// -1, the "newer request waits" flag is cleared, each of the 16 records loses its queue time,
/// sequence number, used flag, event entry and 20 argument words and gets channel 0xff (the
/// chain fields +8 and +0xa are left), and the last-time word and sequence number reset.
pub fn reset_queue(c: &mut Cpu) {
    for i in 0..8 {
        ww(c, REQ + 4 * i, 0);
        ww(c, REQ + REQ_WORD_A + 4 * i, u32::MAX);
        ww(c, REQ + REQ_WORD_B + 4 * i, u32::MAX);
    }
    ww(c, REQ + REQ_PENDING, 0);
    for i in 0..16 {
        let r = rec(i);
        ww(c, r + REC_TIME, 0);
        wh(c, r + REC_SEQ, 0);
        wb(c, r + REC_USED, 0);
        wb(c, r + REC_CHAN, 0xff);
        ww(c, r + REC_EVENT, 0);
        for k in 0..20 {
            ww(c, r + REC_ARGS + 4 * k, 0);
        }
    }
    let base = gp(c);
    ww(c, base.wrapping_add(GP_LAST_TIME), 0);
    wh(c, base.wrapping_add(GP_SEQ), 0);
}

/// `void SPCH_ClearEventTables(void)` (0x3d8278): empty the eight bank slots.
pub fn clear_event_tables(c: &mut Cpu) {
    for i in 0..8 {
        ww(c, BANKS + 8 * i, 0);
        ww(c, BANKS + 8 * i + 4, 0);
    }
}

/// `void SPCH_SeedRandom(seed)` (0x3db790): the history ring is filled with 0xffff and its
/// position reset, and the six generator words become a running sum of fixed constants on
/// `seed + (seed << 16)` (the last, the counter, is the sum's final word).
pub fn seed_random(c: &mut Cpu, seed: u32) {
    for i in 0..32 {
        wh(c, HISTORY + 4 * i, 0xffff);
        wh(c, HISTORY + 4 * i + 2, 0xffff);
    }
    const STEPS: [u32; 6] = [
        0xf22d_0e56,
        0x9604_1893,
        0x3df3_b646,
        0x40dd_e76d,
        0x9732_7ae1,
        0xd1a9_fbe7,
    ];
    let mut sum = seed.wrapping_add(seed << 16);
    for (i, step) in STEPS.iter().enumerate() {
        sum = sum.wrapping_add(*step);
        ww(c, RNG + 4 * i as u32, sum);
    }
    let base = gp(c);
    ww(c, base.wrapping_add(GP_HISTORY_POS), 0);
}

/// `void* SPCH_GetConfig(void)` (0x3d6768): the config block.
pub fn get_config() -> u32 {
    CONFIG
}

/// `int SPCH_CalcBankTableSize(count)` (0x3d6c58): four bytes per slot.
pub fn calc_bank_table_size(count: u32) -> u32 {
    count << 2
}

/// `void SPCH_ResetBankTable(void)` (0x3d6d40) and `SPCH_ClearBankTable` (0x3d6d30): forget the
/// table array and its slot count.
pub fn reset_bank_table(c: &mut Cpu) {
    let base = gp(c);
    ww(c, base.wrapping_add(GP_TABLES), 0);
    ww(c, base.wrapping_add(GP_TABLE_COUNT), 0);
}

/// `void SPCH_GetBankIdBytes(data, &a, &b)` (0x3da3a8): the bank's two id bytes (+8, +9) as
/// words.
pub fn get_bank_id_bytes(c: &mut Cpu, data: u32, out_a: u32, out_b: u32) {
    let a = rb(c, data.wrapping_add(BANK_ID_A));
    ww(c, out_a, a);
    let b = rb(c, data.wrapping_add(BANK_ID_B));
    ww(c, out_b, b);
}

/// `void SPCH_SetTimeOffset(offset)` (0x3da3c0).
pub fn set_time_offset(c: &mut Cpu, offset: u32) {
    let base = gp(c);
    ww(c, base.wrapping_add(GP_TIME_OFFSET), offset);
}

/// `void SPCH_AddEventTableDefault(data)` (0x3d6748): register the bank with key 0.
pub fn add_event_table_default(c: &mut Cpu, data: u32) -> R<()> {
    call_register_event_table(c, data, 0)?;
    Ok(())
}

/// `void SPCH_Shutdown(void)` (0x3d67f8): when the driver is up, clear the marker and the hook
/// block, then forget the table array and empty the bank slots.
pub fn shutdown(c: &mut Cpu) -> R<()> {
    let base = gp(c);
    if rw(c, base.wrapping_add(GP_INIT)) != SPCH_UP {
        return Ok(());
    }
    ww(c, base.wrapping_add(GP_INIT), 0);
    ww(c, HOOKS, 0);
    ww(c, HOOKS + HOOK_PLAY, 0);
    ww(c, HOOKS + HOOK_CONDITION, 0);
    gcall(c, CLEAR_BANK_TABLE, NO_ARGS)?;
    gcall(c, CLEAR_EVENT_TABLES, NO_ARGS)?;
    Ok(())
}

/// `void SPCH_ResetChannelEvents(void)` (0x3d69a8): every channel line gets entry id 0xffff and
/// a zero word (the bank id bytes at +2 are left).
pub fn reset_channel_events(c: &mut Cpu) {
    for i in 0..8 {
        let line = CHANNEL_LINES + 8 * i;
        wh(c, line, 0xffff);
        ww(c, line + 4, 0);
    }
}

/// `void SPCH_SetVariation(seed)` (0x3d6bc0): when the driver is up, store the seed and, for
/// every table of the array with flag 0x80 (random subset), clear its usage bits and mark the
/// subset the new seed picks.
pub fn set_variation(c: &mut Cpu, seed: u32) -> R<()> {
    let base = gp(c);
    if rw(c, base.wrapping_add(GP_INIT)) == 0 {
        return Ok(());
    }
    let tables = rw(c, base.wrapping_add(GP_TABLES));
    ww(c, base.wrapping_add(GP_SEED), seed);
    if tables == 0 {
        return Ok(());
    }
    let mut i = 0u32;
    if (rw(c, base.wrapping_add(GP_TABLE_COUNT)) as i32) <= 0 {
        return Ok(());
    }
    loop {
        let tables = rw(c, base.wrapping_add(GP_TABLES));
        let table = slot(c, tables, i);
        if table != 0 && bank(c, table).subset() {
            call_bank_clear_usage_bits(c, table)?;
            call_bank_mark_variation_bits(c, table)?;
        }
        i = i.wrapping_add(1);
        if (i as i32) >= rw(c, base.wrapping_add(GP_TABLE_COUNT)) as i32 {
            return Ok(());
        }
    }
}

/// `void SPCH_RemoveBank(slot)` (0x3d6ca0): empty slot `slot` of the table array (no range
/// check); nothing without an array.
pub fn remove_bank(c: &mut Cpu, slot_index: u32) {
    let base = gp(c);
    let tables = rw(c, base.wrapping_add(GP_TABLES));
    if tables != 0 {
        set_slot(c, tables, slot_index, 0);
    }
}

/// `bool SPCH_BankHasSample(slot, entry)` (0x3d6cf8): `entry` is below the entry count (half-word
/// +0xa) of the table in `slot`; false for a negative slot, no array or a count of 0xffff.
pub fn bank_has_sample(c: &mut Cpu, slot_index: i32, entry: u32) -> bool {
    let base = gp(c);
    let tables = rw(c, base.wrapping_add(GP_TABLES));
    if tables == 0 || slot_index < 0 {
        return false;
    }
    let table = slot(c, tables, slot_index as u32);
    let count = bank(c, table).entries;
    count != 0xffff && entry < count
}

/// `int SPCH_FindBank(id, sub)` (0x3d6db8): the slot of the first table whose first two
/// half-words are `id` and `sub`; -1 for none or no array. The slot counter is a half-word, as
/// the old body kept it.
pub fn find_bank(c: &mut Cpu, id: u32, sub: u32) -> i32 {
    let (id, sub) = (id & 0xffff, sub & 0xffff);
    let base = gp(c);
    let tables = rw(c, base.wrapping_add(GP_TABLES));
    if tables == 0 {
        return -1;
    }
    let count = rw(c, base.wrapping_add(GP_TABLE_COUNT)) as i32;
    if count <= 0 {
        return -1;
    }
    let mut i: i16 = 0;
    loop {
        let table = slot(c, tables, i as u16 as u32);
        if table != 0 && {
            let head = bank(c, table);
            head.id == id && head.sub_id == sub
        } {
            return i as i32;
        }
        i = i.wrapping_add(1);
        if (i as i32) >= count {
            return -1;
        }
    }
}

/// The offset where a random-subset table's subset map starts (the byte after its rows and column words;
/// its first byte is the subset count), and the table's row count.
fn subset_map(c: &mut Cpu, table: u32) -> (u32, u32) {
    let head = bank(c, table);
    (head.area_end(), head.rows)
}

/// `void SPCH_BankMarkVariationBits(table)` (0x3d6f80): set the bits of the rows the seed's
/// subset covers in the table's subset map: with `n` the subset count and `w` the row count,
/// subset `seed % n` is rows `r*w/n` up to `(r+1)*w/n`. Nothing when `n` is 0.
pub fn bank_mark_variation_bits(c: &mut Cpu, table: u32) {
    let (map, rows) = subset_map(c, table);
    let n = tbyte(c, table, map);
    if n == 0 {
        return;
    }
    let base = gp(c);
    let seed = rw(c, base.wrapping_add(GP_SEED));
    let first = (seed % n).wrapping_mul(rows);
    let start = first / n;
    let end = first.wrapping_add(rows) / n;
    let mut left = end.wrapping_sub(start) as i32;
    let mut bit = start & 7;
    let mut at = map.wrapping_add((start >> 3) + 1);
    while left > 0 {
        let byte = tbyte(c, table, at) | (1 << bit);
        tset(c, table, at, byte);
        bit += 1;
        if bit == 8 {
            bit = 0;
            at = at.wrapping_add(1);
        }
        left -= 1;
    }
}

/// `void SPCH_BankClearUsageBits(table)` (0x3d7038): when the first byte of the subset map is
/// set, zero the `(rows + 7) / 8` bytes after it.
pub fn bank_clear_usage_bits(c: &mut Cpu, table: u32) {
    let (map, rows) = subset_map(c, table);
    if tbyte(c, table, map) == 0 {
        return;
    }
    for k in 1..=(rows + 7) >> 3 {
        tset(c, table, map.wrapping_add(k), 0);
    }
}

fn a_init_state(c: &mut Cpu) {
    guest_ret(c, |c| {
        Ok(Some(init_state(c, arg(c, 0), arg(c, 1), arg(c, 2))?))
    });
}

fn a_set_bank_table(c: &mut Cpu) {
    adapt(c, e_set_bank_table)
}

fn e_set_bank_table(c: &mut Cpu, a: &Args) -> Done {
    set_bank_table(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_reset_queue(c: &mut Cpu) {
    adapt(c, e_reset_queue)
}

fn e_reset_queue(c: &mut Cpu, _: &Args) -> Done {
    reset_queue(c);
    Ok(Out::VOID)
}

fn a_clear_event_tables(c: &mut Cpu) {
    adapt(c, e_clear_event_tables)
}

fn e_clear_event_tables(c: &mut Cpu, _: &Args) -> Done {
    clear_event_tables(c);
    Ok(Out::VOID)
}

fn a_seed_random(c: &mut Cpu) {
    adapt(c, e_seed_random)
}

fn e_seed_random(c: &mut Cpu, a: &Args) -> Done {
    seed_random(c, a.w(0));
    Ok(Out::VOID)
}

fn a_get_config(c: &mut Cpu) {
    leaf(c, get_config());
}

fn a_calc_bank_table_size(c: &mut Cpu) {
    leaf(c, calc_bank_table_size(arg(c, 0)));
}

fn a_reset_bank_table(c: &mut Cpu) {
    adapt(c, e_reset_bank_table)
}

fn e_reset_bank_table(c: &mut Cpu, _: &Args) -> Done {
    reset_bank_table(c);
    Ok(Out::VOID)
}

fn a_get_bank_id_bytes(c: &mut Cpu) {
    adapt(c, e_get_bank_id_bytes)
}

fn e_get_bank_id_bytes(c: &mut Cpu, a: &Args) -> Done {
    get_bank_id_bytes(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_set_time_offset(c: &mut Cpu) {
    adapt(c, e_set_time_offset)
}

fn e_set_time_offset(c: &mut Cpu, a: &Args) -> Done {
    set_time_offset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_add_event_table_default(c: &mut Cpu) {
    guest_ret(c, |c| {
        add_event_table_default(c, arg(c, 0))?;
        Ok(None)
    });
}

fn a_shutdown(c: &mut Cpu) {
    guest_ret(c, |c| {
        shutdown(c)?;
        Ok(None)
    });
}

fn a_reset_channel_events(c: &mut Cpu) {
    adapt(c, e_reset_channel_events)
}

fn e_reset_channel_events(c: &mut Cpu, _: &Args) -> Done {
    reset_channel_events(c);
    Ok(Out::VOID)
}

fn a_set_variation(c: &mut Cpu) {
    guest_ret(c, |c| {
        set_variation(c, arg(c, 0))?;
        Ok(None)
    });
}

fn a_remove_bank(c: &mut Cpu) {
    adapt(c, e_remove_bank)
}

fn e_remove_bank(c: &mut Cpu, a: &Args) -> Done {
    remove_bank(c, a.w(0));
    Ok(Out::VOID)
}

fn a_bank_has_sample(c: &mut Cpu) {
    let v = bank_has_sample(c, arg(c, 0) as i32, arg(c, 1));
    leaf(c, v as u32);
}

fn a_find_bank(c: &mut Cpu) {
    let v = find_bank(c, arg(c, 0), arg(c, 1));
    leaf(c, v as u32);
}

fn a_bank_mark_variation_bits(c: &mut Cpu) {
    adapt(c, e_bank_mark_variation_bits)
}

fn e_bank_mark_variation_bits(c: &mut Cpu, a: &Args) -> Done {
    bank_mark_variation_bits(c, a.w(0));
    Ok(Out::VOID)
}

fn a_bank_clear_usage_bits(c: &mut Cpu) {
    adapt(c, e_bank_clear_usage_bits)
}

fn e_bank_clear_usage_bits(c: &mut Cpu, a: &Args) -> Done {
    bank_clear_usage_bits(c, a.w(0));
    Ok(Out::VOID)
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_match_conditions(c: &mut Cpu) {
    guest_ret(c, |c| {
        let r = match_conditions(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3))?;
        Ok(Some(r as u32))
    });
}

fn a_is_sample_allowed(c: &mut Cpu) {
    adapt(c, e_is_sample_allowed)
}

fn e_is_sample_allowed(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_sample_allowed(
        c,
        a.w(0),
        a.w(1),
        a.w(2) as i32,
    )))
}

fn a_rand_next(c: &mut Cpu) {
    adapt(c, e_rand_next)
}

fn e_rand_next(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(rand_next(c)))
}

fn a_random_no_repeat(c: &mut Cpu) {
    let key = arg64(c, 1);
    let key = if key == u64::MAX {
        None
    } else {
        Some(key as u16)
    };
    guest_ret(c, |c| Ok(Some(random_no_repeat(c, arg(c, 0), key)?)));
}

fn a_history_find(c: &mut Cpu) {
    adapt(c, e_history_find)
}

fn e_history_find(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(history_find(c, a.w(0), a.w(1))))
}

fn a_check_event_masks(c: &mut Cpu) {
    adapt(c, e_check_event_masks)
}

fn e_check_event_masks(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(check_event_masks(c, a.w(0), a.w(1), a.w(2))))
}

fn a_notify_play_callback(c: &mut Cpu) {
    guest_ret(c, |c| {
        Ok(Some(notify_play_callback(
            c,
            arg(c, 0),
            arg(c, 1),
            arg(c, 2),
        )?))
    });
}

fn a_decode_sample_entry(c: &mut Cpu) {
    let v = decode_sample_entry(c, arg(c, 0), arg(c, 1) as i32, arg(c, 2));
    leaf(c, v as u32);
}

fn a_find_event(c: &mut Cpu) {
    adapt(c, e_find_event)
}

fn e_find_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(find_event(c, a.w(0))))
}

fn a_alloc_queue_slot(c: &mut Cpu) {
    let keep = arg64(c, 2) != 0;
    guest_ret(c, |c| {
        let r = alloc_queue_slot(c, arg(c, 0), arg(c, 1), keep)?;
        Ok(Some(r as u32))
    });
}

fn a_select_request_for_channel(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(select_request_for_channel(c, arg(c, 0))?)));
}

fn a_free_queue_slot(c: &mut Cpu) {
    adapt(c, e_free_queue_slot)
}

fn e_free_queue_slot(c: &mut Cpu, a: &Args) -> Done {
    free_queue_slot(c, a.w(0));
    Ok(Out::VOID)
}

fn a_purge_channel_requests(c: &mut Cpu) {
    guest_ret(c, |c| {
        purge_channel_requests(c, arg(c, 0) as i32)?;
        Ok(None)
    });
}

fn a_find_bank_user_data(c: &mut Cpu) {
    let v = find_bank_user_data(c, arg(c, 0), arg(c, 1));
    leaf(c, v as u32);
}

fn a_find_bank_type(c: &mut Cpu) {
    let v = find_bank_type(c, arg(c, 0), arg(c, 1));
    leaf(c, v as u32);
}

fn a_pick_weighted(c: &mut Cpu) {
    guest_ret(c, |c| {
        pick_weighted(c, arg(c, 0), arg(c, 1))?;
        Ok(None)
    });
}

fn a_resolve_event_parts(c: &mut Cpu) {
    guest_ret(c, |c| {
        let r = resolve_event_parts(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4))?;
        Ok(Some(r))
    });
}

fn a_reset_sentence(c: &mut Cpu) {
    adapt(c, e_reset_sentence)
}

fn e_reset_sentence(c: &mut Cpu, _: &Args) -> Done {
    reset_sentence(c);
    Ok(Out::VOID)
}

fn a_sentence_append(c: &mut Cpu) {
    adapt(c, e_sentence_append)
}

fn e_sentence_append(c: &mut Cpu, a: &Args) -> Done {
    sentence_append(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5));
    Ok(Out::VOID)
}

fn a_eval_part_choice(c: &mut Cpu) {
    guest_ret(c, |c| {
        Ok(Some(eval_part_choice(
            c,
            arg(c, 0),
            arg(c, 1),
            arg(c, 2),
            arg(c, 3),
        )?))
    });
}

fn a_find_bank_by_id(c: &mut Cpu) {
    let v = find_bank_by_id(c, arg(c, 0));
    leaf(c, v as u32);
}

fn a_history_push(c: &mut Cpu) {
    adapt(c, e_history_push)
}

fn e_history_push(c: &mut Cpu, a: &Args) -> Done {
    history_push(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_get_time(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(get_time(c)?)));
}

fn a_has_pending_sentence(c: &mut Cpu) {
    let v = has_pending_sentence(c, arg(c, 0));
    leaf(c, v as u32);
}

fn a_match_flags(c: &mut Cpu) {
    let v = match_flags(c, arg(c, 0), arg(c, 1), arg(c, 2));
    leaf(c, v as u32);
}

fn a_find_bank_data_ptr(c: &mut Cpu) {
    let v = find_bank_data_ptr(c, arg(c, 0), arg(c, 1));
    leaf(c, v as u32);
}

/// The variadic `SPCH_QueueEvent(key, n, ...)`: the arguments after `n` are `a2`, `a3`, `t0`..`t3`
/// and then the caller's stack (8-byte slots from its `sp`).
fn a_queue_event(c: &mut Cpu) {
    let n = (arg(c, 1) as i32).clamp(0, 19) as usize;
    let caller_sp = c.g[SP][0] as u32;
    let regs = [A2, A3, T0, T1, T2, T3];
    let mut extra = Vec::with_capacity(n);
    for i in 0..n {
        let v = if i < 6 {
            c.g[regs[i]][0] as u32
        } else {
            rw(c, caller_sp.wrapping_add(8 * (i as u32 - 6)))
        };
        extra.push(v);
    }
    guest_ret(c, |c| Ok(Some(queue_event(c, arg(c, 0), &extra)?)));
}

fn a_queue_event_args(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(queue_event_args(c, arg(c, 0))?)));
}

fn a_select_request(c: &mut Cpu) {
    guest_ret(c, |c| {
        let r = select_request(c, arg(c, 0), arg(c, 1))?;
        Ok(Some(r as u32))
    });
}

fn a_dequeue_channel(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(dequeue_channel(c, arg(c, 0))?)));
}

fn a_service_channel(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(service_channel(c, arg(c, 0))?)));
}

fn a_build_sentence_with_fallback(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(build_sentence_with_fallback(c, arg(c, 0))?)));
}

fn a_calc_buffer_size(c: &mut Cpu) {
    let v = calc_buffer_size(arg(c, 0) as i32, arg(c, 1) as i32, arg64(c, 2));
    leaf(c, v as u32);
}

fn a_add_event_table(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(add_event_table(c, arg(c, 0), arg(c, 1))?)));
}

fn a_register_event_table(c: &mut Cpu) {
    guest_ret(c, |c| {
        Ok(Some(register_event_table(c, arg(c, 0), arg(c, 1))?))
    });
}

fn a_add_bank(c: &mut Cpu) {
    let v = add_bank(c, arg(c, 0));
    leaf(c, v as u32);
}

fn a_choose_sample(c: &mut Cpu) {
    guest_ret(c, |c| {
        let r = choose_sample(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4))?;
        Ok(Some(r))
    });
}

fn a_choose_event_samples(c: &mut Cpu) {
    guest_ret(c, |c| {
        let r = choose_event_samples(
            c,
            arg(c, 0),
            arg(c, 1),
            arg(c, 2),
            arg(c, 3),
            arg(c, 4),
            arg(c, 5),
        )?;
        Ok(Some(r))
    });
}

fn a_play_sentence(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(play_sentence(c, arg(c, 0))?)));
}

fn a_build_sentence(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(build_sentence(c, arg(c, 0))?)));
}

// --- The fourth list: queue service, variations, load, shuffles and notifications. -------------

const RESET_CHANNEL_EVENTS: u32 = 0x003d_69a8;

/// A phrase template's variable word offset (in words, after the slot list) at +6.
const LAYER_VAR_OFFSET: u32 = 6;
/// A bank's halfword at +0x14 (what `FindBankField14` answers).
const BANK_FIELD14: u32 = 0x14;
/// A selection entry's table index (halfword at +0) and done flag (byte at +7).
const SEL_ENT_TABLE: u32 = 0;
const SEL_ENT_DONE: u32 = 7;
/// `BuildSentencePart` clears the done flags of the twelve selection entries.
const SEL_ENTRIES: u32 = 12;

/// Decode the row the selection entry `i` of `sel` currently names into `out` (the sample entry
/// record: length at +0, start at +4, tags from +0xc): whether the row decoded. The entry's table
/// is the element of the array at `gp + 0x1734` its halfword names, the row the byte at
/// `sel[0x62 + cur]`.
fn decode_slot(c: &mut Cpu, sel: u32, i: u32, out: u32) -> R<bool> {
    let ent = sel.wrapping_add(i << 3);
    let which = rhs(c, ent + SEL_ENT_TABLE) as u32;
    let cur = rb(c, ent + SEL_ENT_CUR);
    let base = gp(c);
    let tables = rw(c, base.wrapping_add(GP_TABLES));
    let bank = slot(c, tables, which);
    let row = rb(c, sel.wrapping_add(cur).wrapping_add(SEL_ROWS));
    Ok(call_decode_sample_entry(c, bank, row, out)? != 0)
}

/// `void SPCH_FlushQueue(void)` (0x3d7b98): every used request record is released (its used flag
/// cleared, its channel's counter lowered), then each channel's two request words are set to -1
/// and its counter word, when nonzero, to 0, and the channel lines are reset
/// (`ResetChannelEvents`).
pub fn flush_queue(c: &mut Cpu) -> R<()> {
    for i in 0..16 {
        let r = rec(i);
        if rb(c, r + REC_USED) != 0 {
            wb(c, r + REC_USED, 0);
            let channel = rb(c, r + REC_CHAN);
            let at = REQ.wrapping_add(channel << 2);
            let n = rw(c, at).wrapping_sub(1);
            ww(c, at, n);
        }
    }
    for k in 0..8 {
        let w = REQ + 4 * k;
        let count = rw(c, w);
        ww(c, w + REQ_WORD_B, u32::MAX);
        ww(c, w + REQ_WORD_A, u32::MAX);
        if count != 0 {
            ww(c, w, 0);
        }
    }
    gcall(c, RESET_CHANNEL_EVENTS, NO_ARGS)?;
    Ok(())
}

/// `void SPCH_ServiceChannelDirect(x)` (0x3d80b0): service the request the channel's two words
/// (`REQ + 0x20 + 4x` and `REQ + 0x40 + 4x`, both below 16) name: unless the scheduler is busy
/// (`gp + 0x175c`; the flag is set for the work), reset the play list, build the sentence of the
/// second word's request (`BuildSentenceWithFallback`), free that request and, when something
/// was built, play it. The flag is cleared on the way out (also when it was found set).
pub fn service_channel_direct(c: &mut Cpu, x: u32) -> R<()> {
    let busy = gp(c).wrapping_add(GP_SERVICE_BUSY);
    if rw(c, busy) == 0 {
        let at = REQ.wrapping_add(x << 2);
        let first = rw(c, at + REQ_WORD_A);
        let request = rw(c, at + REQ_WORD_B);
        ww(c, busy, 1);
        if first < 0x10 && request < 0x10 {
            gcall(c, RESET_SENTENCE, NO_ARGS)?;
            let built = call_build_sentence_with_fallback(c, request)?;
            call_free_queue_slot(c, request)?;
            if built != 0 {
                call_play_sentence(c, x)?;
            }
        }
    }
    ww(c, busy, 0);
    Ok(())
}

/// `int SPCH_DequeueChannel0(void)` (0x3d8170): `SPCH_DequeueChannel(0)`.
pub fn dequeue_channel0(c: &mut Cpu) -> R<u32> {
    call_dequeue_channel(c, 0)
}

/// `void SPCH_ServiceChannel0(void)` (0x3d8190): the channel-0 pass of `ServiceChannel`; the old
/// body leaves no result.
pub fn service_channel0(c: &mut Cpu) -> R<()> {
    service_channel(c, 0)?;
    Ok(())
}

/// `u16 SPCH_FindBankField14(key)` (0x3d82b0): the halfword at +0x14 of the data of the first
/// bank slot the key names (as `FindBankType`), 0 when no slot matches.
pub fn find_bank_field14(c: &mut Cpu, key: u32) -> u32 {
    match find_bank_slot(c, key) {
        Some(slot) => {
            let data = rw(c, slot);
            rh(c, data + BANK_FIELD14)
        }
        None => 0,
    }
}

/// `int SPCH_CallReadyCallback(void)` (0x3d8598): the accept hook (`HOOKS + 0xc`) called with no
/// arguments (the old body left its caller's registers in them), its result; 1 when none is set.
pub fn call_ready_callback(c: &mut Cpu) -> R<u32> {
    let hook = rw(c, HOOKS + HOOK_ACCEPT);
    if hook == 0 {
        Ok(1)
    } else {
        gcall(c, hook, NO_ARGS)
    }
}

/// `int SPCH_BuildSentencePart(sel, phrase)` (0x3d8e58, the C++ `SPCHI_checkVariables`): whether
/// the combination the selection's current choices make is consistent. The phrase's variable
/// words (`phrase[5]` of them, after the slot list and `phrase[6]` words) are cleared and the
/// done flags of the 12 entries cleared; then passes go over the slots until none is left
/// waiting. A slot that is not done is marked done and its row decoded (a row that does not
/// decode fails the whole check); each condition column with a variable (column byte bit 7, not
/// 0xff): kind 0xfe sets the variable word to the bit of the row's tag, kind 0xff needs it set
/// (an unset variable makes the slot wait for another pass: its done flag is cleared) and the
/// row's tag bit in it. The old body loops for ever when a variable no slot sets; here a pass
/// that changed neither the done flags nor the variable words halts. 1 when consistent.
pub fn build_sentence_part(c: &mut Cpu, sel: u32, phrase: u32) -> R<u32> {
    let slots = rb(c, phrase + LAYER_CNT) >> 2;
    let offset = rb(c, phrase + LAYER_VAR_OFFSET);
    let vars = rb(c, phrase + LAYER_VARS);
    let words = phrase
        .wrapping_add(((slots + 3) & 0x7c) + 8)
        .wrapping_add(offset << 2);
    for k in 0..vars {
        ww(c, words.wrapping_add(k << 2), 0);
    }
    for i in 0..SEL_ENTRIES {
        wb(c, sel.wrapping_add(8 * i + SEL_ENT_DONE), 0);
    }
    lend(c, 0xd0, |c, sp| {
        let state = |c: &mut Cpu| -> Vec<u32> {
            let mut v = Vec::new();
            for i in 0..slots {
                v.push(rb(c, sel.wrapping_add(8 * i + SEL_ENT_DONE)));
            }
            for k in 0..vars {
                v.push(rw(c, words.wrapping_add(k << 2)));
            }
            v
        };
        loop {
            let before = state(c);
            let mut settled = true;
            for i in 0..slots {
                let ent = sel.wrapping_add(8 * i);
                if rb(c, ent + SEL_ENT_DONE) != 0 {
                    continue;
                }
                wb(c, ent + SEL_ENT_DONE, 1);
                let list = rb(c, phrase + LAYER_LIST + i);
                let cond = phrase.wrapping_add(list << 2);
                let count = rb(c, cond + COND_COUNT) as i8 as i32;
                if !decode_slot(c, sel, i, sp)? {
                    return Ok(0);
                }
                for j in 0..count.max(0) as u32 {
                    let column = rb(c, cond + COND_OFFSET + j);
                    if column == 0xff || (column & 0x80) == 0 {
                        continue;
                    }
                    let var = column & 0x7f;
                    let kind = rb(c, cond + COND_KIND + j);
                    let tag = rb(c, sp + 0xc + j);
                    let at = words.wrapping_add(var << 2);
                    if kind == 0xff {
                        let bits = rw(c, at);
                        if bits == 0 {
                            wb(c, ent + SEL_ENT_DONE, 0);
                            settled = false;
                        } else if (((bits as i32) >> (tag & 31)) & 1) == 0 {
                            return Ok(0);
                        }
                    } else if kind == 0xfe {
                        ww(c, at, 1u32 << (tag & 31));
                    }
                }
            }
            if settled {
                return Ok(1);
            }
            if state(c) == before {
                halt(c, "SPCH_BuildSentencePart: a variable no slot sets");
                return Ok(0);
            }
        }
    })
}

/// `int SPCH_AssignVariations(phrase, sel, thr)` (0x3d93c0, the C++ `SPCHI_findFittingCombination`):
/// search the combinations of the slots' candidates for one that fits. Every entry's current
/// choice (+6) starts at its first (+4). A combination fits when its total sample length is at
/// most `thr` percent of the buffer size (`gp + 0x1748`; unchecked for `thr` 0; the old body's
/// 64-bit compare of the signed argument) and, for a phrase with variables (`phrase[5]`),
/// `BuildSentencePart` accepts it. Otherwise the choices step like an odometer (the last entry
/// fastest, each wrapping back to its first choice, byte arithmetic); 1 when one fits, 0 once
/// the odometer wrapped.
pub fn assign_variations(c: &mut Cpu, phrase: u32, sel: u32, thr: u64) -> R<u32> {
    let slots = rb(c, phrase + LAYER_CNT) >> 2;
    for i in 0..slots {
        let ent = sel.wrapping_add(8 * i);
        let first = rb(c, ent + SEL_ENT_START);
        wb(c, ent + SEL_ENT_CUR, first);
    }
    lend(c, 0xb0, |c, sp| {
        loop {
            let mut fits = true;
            if thr != 0 {
                let slots = rb(c, phrase + LAYER_CNT) >> 2;
                let mut total = 0u32;
                for i in 0..slots {
                    let found = decode_slot(c, sel, i, sp)?;
                    let len = rw(c, sp);
                    if found {
                        total = total.wrapping_add(len);
                    }
                }
                let size = rw(c, gp(c).wrapping_add(GP_BUFFER_SIZE));
                let percent = if size != 0 {
                    (total as i32).wrapping_mul(100).wrapping_div(size as i32) as i64
                } else {
                    0
                };
                if (thr as i64) < percent {
                    fits = false;
                }
            }
            if fits
                && rb(c, phrase + LAYER_VARS) != 0
                && call_build_sentence_part(c, sel, phrase)? == 0
            {
                fits = false;
            }
            if fits {
                return Ok(1);
            }
            let slots = rb(c, phrase + LAYER_CNT) >> 2;
            let mut i = slots as i32 - 1;
            let mut ent = sel.wrapping_add((i as u32) << 3);
            let mut limit = rb(c, ent + SEL_ENT_START) + rb(c, ent + SEL_ENT_LEN);
            let mut cur = rb(c, ent + SEL_ENT_CUR);
            let wrapped = loop {
                let next = cur.wrapping_add(1);
                wb(c, ent + SEL_ENT_CUR, next);
                if (next & 0xff) < limit {
                    break false;
                }
                let first = rb(c, ent + SEL_ENT_START);
                wb(c, ent + SEL_ENT_CUR, first);
                i -= 1;
                ent = ent.wrapping_sub(8);
                if i < 0 {
                    break true;
                }
                limit = rb(c, ent + SEL_ENT_START) + rb(c, ent + SEL_ENT_LEN);
                cur = rb(c, ent + SEL_ENT_CUR);
            };
            if wrapped {
                return Ok(0);
            }
        }
    })
}

/// `bool SPCH_ResolveBankRef(ref, table, out)` (0x3da5c8): resolve a sentence reference to a
/// bank. `ref` holds the id (halfword), the table index (byte 2) and the kind (byte 3). Both
/// halfwords of `out` start at -1. Kind 0: `out[0] = FindBankById(id)`; kind 1: for an index
/// below 20, `out[0] = FindBank(id, table[index].a)` (the table's 4-byte entries start with
/// a halfword); kind 2: the bank `FindBankById(id)` when it has the sample `table[index]` names
/// (`BankHasSample`; then `out[1]` is the entry's halfword), -1 when not. Whether the bank
/// (`out[0]`, signed) is found (not negative).
pub fn resolve_bank_ref(c: &mut Cpu, reference: u32, table: u32, out: u32) -> R<bool> {
    let id = rh(c, reference);
    let index = rb(c, reference + 2);
    let kind = rb(c, reference + 3);
    wh(c, out + 2, 0xffff);
    wh(c, out, 0xffff);
    match kind {
        0 => {
            let bank = call_find_bank_by_id(c, id)?;
            wh(c, out, bank);
        }
        1 => {
            if index < 20 {
                let sub = rh(c, table.wrapping_add(index << 2));
                let bank = call_find_bank(c, id, sub)?;
                wh(c, out, bank);
            }
        }
        2 => {
            let mut bank = call_find_bank_by_id(c, id)?;
            let entry = table.wrapping_add(index << 2);
            let sample = rw(c, entry);
            if call_bank_has_sample(c, bank, sample)? == 0 {
                bank = u32::MAX;
            } else {
                let half = rh(c, entry);
                wh(c, out + 2, half);
            }
            wh(c, out, bank);
        }
        _ => {}
    }
    Ok(rhs(c, out) >= 0)
}

/// `int SPCH_CalcLoadPercent(phrase, sel)` (0x3da910): the share of the buffer size
/// (`gp + 0x1748`) the phrase's current choices take, in percent: the decoded lengths of its
/// `phrase[4] >> 2` slots (rows that do not decode count nothing), times 100 over the size
/// (signed 32-bit); 0 when the size is 0.
pub fn calc_load_percent(c: &mut Cpu, phrase: u32, sel: u32) -> R<u32> {
    lend(c, 0x60, |c, sp| {
        let slots = rb(c, phrase + LAYER_CNT) >> 2;
        let mut total = 0u32;
        for i in 0..slots {
            let found = decode_slot(c, sel, i, sp)?;
            let len = rw(c, sp);
            if found {
                total = total.wrapping_add(len);
            }
        }
        let size = rw(c, gp(c).wrapping_add(GP_BUFFER_SIZE));
        Ok(if size != 0 {
            (total as i32).wrapping_mul(100).wrapping_div(size as i32) as u32
        } else {
            0
        })
    })
}

/// `void SPCH_ShuffleChoices(phrase, sel)` (0x3dab58): shuffle each slot's candidate rows (`len`
/// bytes at `sel[0x62 + start]`) with a Fisher-Yates pass: for j from `len` down to 2 draw
/// `RandomNoRepeat(j, -1)` and swap the item at j-1 with the item it names.
pub fn shuffle_choices(c: &mut Cpu, phrase: u32, sel: u32) -> R<()> {
    let slots = rb(c, phrase + LAYER_CNT) >> 2;
    for i in 0..slots {
        let ent = sel.wrapping_add(8 * i);
        let start = rb(c, ent + SEL_ENT_START);
        let len = rb(c, ent + SEL_ENT_LEN);
        let items = sel.wrapping_add(start).wrapping_add(SEL_ROWS);
        let mut j = len;
        while j >= 2 {
            let pick = call_random_no_repeat(c, j, u32::MAX)?;
            j -= 1;
            let last = items.wrapping_add(j);
            let chosen = items.wrapping_add(pick);
            let kept = rb(c, last);
            let moved = rb(c, chosen);
            wb(c, last, moved);
            wb(c, chosen, kept);
        }
    }
    Ok(())
}

/// `int SPCH_RollVariation(slot)` (0x3daca8): `slot[6] = slot[4] + RandomNoRepeat(slot[5], key)`
/// with the signed halfword key at `slot[0]`; 1.
pub fn roll_variation(c: &mut Cpu, slot: u32) -> R<u32> {
    let range = rb(c, slot + 5);
    let key = rhs(c, slot) as u32;
    let roll = call_random_no_repeat(c, range, key)?;
    let base = rb(c, slot + 4);
    wb(c, slot + 6, base.wrapping_add(roll));
    Ok(1)
}

/// `void SPCH_PrepareEventSamples(key, sel, phrase)` (0x3dace8): when the key's bank has a usage
/// area (`FindBankDataPtr`), every condition column of the phrase's slots with kind 0xfe and a
/// column byte without bit 7 stores the decoded row's tag of that column into the usage area at
/// the column byte.
pub fn prepare_event_samples(c: &mut Cpu, key: u32, sel: u32, phrase: u32) -> R<()> {
    lend(c, 0xd0, |c, sp| {
        ww(c, sp + 0x10, 0);
        if call_find_bank_data_ptr(c, key, sp + 0x10)? == 0 {
            return Ok(());
        }
        let slots = rb(c, phrase + LAYER_CNT) >> 2;
        for i in 0..slots {
            let list = rb(c, phrase + LAYER_LIST + i);
            let cond = phrase.wrapping_add(list << 2);
            let count = rb(c, cond + COND_COUNT) as i8 as i32;
            for j in 0..count.max(0) as u32 {
                let kind = rb(c, cond + COND_KIND + j);
                let column = rb(c, cond + COND_OFFSET + j);
                if kind == 0xfe && (column & 0x80) == 0 && decode_slot(c, sel, i, sp)? {
                    let usage = rw(c, sp + 0x10);
                    let tag = rb(c, sp + 0xc + j);
                    wb(c, usage.wrapping_add(column), tag);
                }
            }
        }
        Ok(())
    })
}

/// `void SPCH_NotifyEventCallback(key, event, phrase, first)` (0x3dae48): when the play callback
/// (`HOOKS + 8`) is set, ask for the bank's type (`FindBankType`, 0 when the key has no bank),
/// then for every tag type of every slot of the phrase (tag types at +0xc of the slot's
/// condition, 0xff for none) whose play list entry (`SENT_SLOTS`, entry `first + slot`) row
/// decodes, call `callback(key, GetEventParam(event, tag type), 1 << column tag, bank type)`.
pub fn notify_event_callback(c: &mut Cpu, key: u32, event: u32, phrase: u32, first: u32) -> R<()> {
    if rw(c, HOOKS + HOOK_PLAY) == 0 {
        return Ok(());
    }
    lend(c, 0xd0, |c, sp| {
        ww(c, sp + 0x10, 0);
        call_find_bank_type(c, key, sp + 0x10)?;
        let kind = rw(c, sp + 0x10);
        let slots = rb(c, phrase + LAYER_CNT) >> 2;
        for i in 0..slots {
            let line = SENT_SLOTS.wrapping_add(first.wrapping_add(i) << 3);
            let list = rb(c, phrase + LAYER_LIST + i);
            let types = phrase.wrapping_add(list << 2).wrapping_add(COND_TYPES);
            for k in 0..4u32 {
                let tag_type = rb(c, types + k);
                if tag_type == 0xff {
                    continue;
                }
                let parameter = call_get_event_param(c, event, tag_type)?;
                let base = gp(c);
                let tables = rw(c, base.wrapping_add(GP_TABLES));
                let which = rhs(c, line) as u32;
                let bank = slot(c, tables, which);
                let row = rh(c, line + 4);
                if call_decode_sample_entry(c, bank, row, sp)? != 0 {
                    let tag = rb(c, sp + 0xc + k);
                    let callback = rw(c, HOOKS + HOOK_PLAY);
                    gcall(c, callback, [key, parameter, 1u32 << (tag & 31), kind])?;
                }
            }
        }
        Ok(())
    })
}

/// `bool SPCH_RollChance(chance)` (0x3db008): a fresh `RandomNoRepeat(100, -1)` is below the
/// byte at `chance[1]`.
pub fn roll_chance(c: &mut Cpu, chance: u32) -> R<bool> {
    let roll = call_random_no_repeat(c, 100, u32::MAX)? as i32;
    let limit = rb(c, chance + 1) as i32;
    Ok(roll < limit)
}

/// `int SPCH_GetEventParam(header, idx)` (0x3db3e0): the first byte of the `idx`-th of the
/// header's three-byte entries (they start at `((header[6] * 2 + 3) & 0x3fc) + 0xc`); -1 for an
/// index of 8 or more (unsigned, the whole register). The old body also left the entry's three
/// bytes on its stack.
pub fn get_event_param(c: &mut Cpu, header: u32, idx: u64) -> u32 {
    if idx >= 8 {
        return u32::MAX;
    }
    let n = rb(c, header + 6);
    let stride = (((n << 1).wrapping_add(3)) & 0x3fc).wrapping_add(0xc);
    let idx = idx as u32;
    let entry = header
        .wrapping_add(stride)
        .wrapping_add(idx << 1)
        .wrapping_add(idx);
    rb(c, entry)
}

fn a_flush_queue(c: &mut Cpu) {
    guest_ret(c, |c| {
        flush_queue(c)?;
        Ok(None)
    });
}

fn a_service_channel_direct(c: &mut Cpu) {
    guest_ret(c, |c| {
        service_channel_direct(c, arg(c, 0))?;
        Ok(None)
    });
}

fn a_dequeue_channel0(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(dequeue_channel0(c)?)));
}

fn a_service_channel0(c: &mut Cpu) {
    guest_ret(c, |c| {
        service_channel0(c)?;
        Ok(None)
    });
}

fn a_find_bank_field14(c: &mut Cpu) {
    adapt(c, e_find_bank_field14)
}

fn e_find_bank_field14(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(find_bank_field14(c, a.w(0))))
}

fn a_call_ready_callback(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(call_ready_callback(c)?)));
}

fn a_build_sentence_part(c: &mut Cpu) {
    guest_ret(c, |c| {
        Ok(Some(build_sentence_part(c, arg(c, 0), arg(c, 1))?))
    });
}

fn a_assign_variations(c: &mut Cpu) {
    let thr = arg64(c, 2);
    guest_ret(c, |c| {
        Ok(Some(assign_variations(c, arg(c, 0), arg(c, 1), thr)?))
    });
}

fn a_resolve_bank_ref(c: &mut Cpu) {
    guest_ret(c, |c| {
        let found = resolve_bank_ref(c, arg(c, 0), arg(c, 1), arg(c, 2))?;
        Ok(Some(found as u32))
    });
}

fn a_calc_load_percent(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(calc_load_percent(c, arg(c, 0), arg(c, 1))?)));
}

fn a_shuffle_choices(c: &mut Cpu) {
    guest_ret(c, |c| {
        shuffle_choices(c, arg(c, 0), arg(c, 1))?;
        Ok(None)
    });
}

fn a_roll_variation(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(roll_variation(c, arg(c, 0))?)));
}

fn a_prepare_event_samples(c: &mut Cpu) {
    guest_ret(c, |c| {
        prepare_event_samples(c, arg(c, 0), arg(c, 1), arg(c, 2))?;
        Ok(None)
    });
}

fn a_notify_event_callback(c: &mut Cpu) {
    guest_ret(c, |c| {
        notify_event_callback(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3))?;
        Ok(None)
    });
}

fn a_roll_chance(c: &mut Cpu) {
    guest_ret(c, |c| Ok(Some(roll_chance(c, arg(c, 0))? as u32)));
}

fn a_get_event_param(c: &mut Cpu) {
    adapt(c, e_get_event_param)
}

fn e_get_event_param(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_event_param(c, a.w(0), a.d(1))))
}

/// The replacements of this unit: (address, register adapter, name).
/// SPCH_RegisterEventTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_event_table(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_event_table)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(register_event_table(c, x0, x1)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_BankHasSample called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_has_sample(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6cf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_has_sample)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = bank_has_sample(c, x0 as i32, x1);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindBankById called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank_by_id(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6d50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank_by_id)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_bank_by_id(c, x0);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6db8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_bank(c, x0, x1);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_HistoryFind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_history_find(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6e30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_history_find)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = history_find(c, x0, x1);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_HistoryPush called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_history_push(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6ee8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_history_push)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        history_push(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_BankMarkVariationBits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_mark_variation_bits(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6f80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_mark_variation_bits)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        bank_mark_variation_bits(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_BankClearUsageBits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_clear_usage_bits(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_clear_usage_bits)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        bank_clear_usage_bits(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_event(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7110;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_event(c, x0);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_AllocQueueSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_queue_slot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d72a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_queue_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let keep = ssx3_ee_rt::cpu::sx(x2) != 0;
        guest_ret(c, |c| {
            let r = alloc_queue_slot(c, x0, x1, keep)?;
            Ok(Some(r as u32))
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_QueueEventArgs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_event_args(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_event_args)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(queue_event_args(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_SelectRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_select_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_select_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| {
            let r = select_request(c, x0, x1)?;
            Ok(Some(r as u32))
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_SelectRequestForChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_select_request_for_channel(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_select_request_for_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(select_request_for_channel(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FreeQueueSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_queue_slot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_queue_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        free_queue_slot(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_PurgeChannelRequests called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_purge_channel_requests(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7d58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_purge_channel_requests)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| {
            purge_channel_requests(c, x0 as i32)?;
            Ok(None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_DequeueChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dequeue_channel(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d7ec8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dequeue_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(dequeue_channel(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindBankUserData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank_user_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d81f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank_user_data)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_bank_user_data(c, x0, x1);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindBankField14 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank_field14(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d82b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank_field14)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_bank_field14(c, x0);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindBankType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank_type(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d8330;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank_type)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_bank_type(c, x0, x1);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_FindBankDataPtr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank_data_ptr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d83b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank_data_ptr)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = find_bank_data_ptr(c, x0, x1);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_MatchConditions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_match_conditions(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d85c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_match_conditions)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| {
            let r = match_conditions(c, x0, x1, x2, x3)?;
            Ok(Some(r as u32))
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_IsSampleAllowed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_sample_allowed(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d8780;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_sample_allowed)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = is_sample_allowed(c, x0, x1, x2 as i32);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_PickWeighted called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pick_weighted(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d8cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pick_weighted)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| {
            pick_weighted(c, x0, x1)?;
            Ok(None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_BuildSentencePart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_sentence_part(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d8e58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_sentence_part)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(build_sentence_part(c, x0, x1)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_AssignVariations called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_assign_variations(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d93c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_assign_variations)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let thr = ssx3_ee_rt::cpu::sx(x2);
        guest_ret(c, |c| Ok(Some(assign_variations(c, x0, x1, thr)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_NotifyPlayCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_notify_play_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d9830;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_notify_play_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(notify_play_callback(c, x0, x1, x2)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_PlaySentence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_play_sentence(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d9bd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_play_sentence)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(play_sentence(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_CheckEventMasks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_check_event_masks(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d9ed0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_check_event_masks)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = check_event_masks(c, x0, x1, x2);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_BuildSentence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_sentence(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d9fb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_sentence)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(build_sentence(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_GetBankIdBytes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_bank_id_bytes(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003da3a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_bank_id_bytes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        get_bank_id_bytes(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_SetTimeOffset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_time_offset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003da3c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_time_offset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_time_offset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_HasPendingSentence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_has_pending_sentence(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003da3f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_has_pending_sentence)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = has_pending_sentence(c, x0);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_BuildSentenceWithFallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_sentence_with_fallback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003da418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_sentence_with_fallback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(build_sentence_with_fallback(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_EvalPartChoice called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eval_part_choice(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003db208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eval_part_choice)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(eval_part_choice(c, x0, x1, x2, x3)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_MatchFlags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_match_flags(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003db3b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_match_flags)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = match_flags(c, x0, x1, x2);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_GetEventParam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_event_param(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003db3e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_event_param)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = get_event_param(c, x0, ssx3_ee_rt::cpu::sx(x1));
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_RandomNoRepeat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_random_no_repeat(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003db5c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_random_no_repeat)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let key = ssx3_ee_rt::cpu::sx(x1);
        let key = if key == u64::MAX {
            None
        } else {
            Some(key as u16)
        };
        guest_ret(c, |c| Ok(Some(random_no_repeat(c, x0, key)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_SeedRandom called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_seed_random(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003db790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_seed_random)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        seed_random(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_DecodeSampleEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_decode_sample_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003db838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_decode_sample_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = decode_sample_entry(c, x0, x1 as i32, x2);
        leaf(c, v as u32);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_Shutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_shutdown(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d67f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_shutdown)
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
        guest_ret(c, |c| {
            shutdown(c)?;
            Ok(None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_RemoveBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_bank(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6ca0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        remove_bank(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_ServiceChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_service_channel(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d8040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_service_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| Ok(Some(service_channel(c, x0)?)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_ChooseSample called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_choose_sample(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d88c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_choose_sample)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| {
            let r = choose_sample(c, x0, x1, x2, x3, x4)?;
            Ok(Some(r))
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_85c8, a_match_conditions, "SPCH_MatchConditions"),
    (0x003d_8780, a_is_sample_allowed, "SPCH_IsSampleAllowed"),
    (0x003d_b4d0, a_rand_next, "SPCH_RandNext"),
    (0x003d_b5c0, a_random_no_repeat, "SPCH_RandomNoRepeat"),
    (0x003d_6e30, a_history_find, "SPCH_HistoryFind"),
    (0x003d_9ed0, a_check_event_masks, "SPCH_CheckEventMasks"),
    (
        0x003d_9830,
        a_notify_play_callback,
        "SPCH_NotifyPlayCallback",
    ),
    (0x003d_b838, a_decode_sample_entry, "SPCH_DecodeSampleEntry"),
    (0x003d_7110, a_find_event, "SPCH_FindEvent"),
    (0x003d_72a0, a_alloc_queue_slot, "SPCH_AllocQueueSlot"),
    (
        0x003d_7a50,
        a_select_request_for_channel,
        "SPCH_SelectRequestForChannel",
    ),
    (0x003d_7c38, a_free_queue_slot, "SPCH_FreeQueueSlot"),
    (
        0x003d_7d58,
        a_purge_channel_requests,
        "SPCH_PurgeChannelRequests",
    ),
    (0x003d_81f0, a_find_bank_user_data, "SPCH_FindBankUserData"),
    (0x003d_8330, a_find_bank_type, "SPCH_FindBankType"),
    (0x003d_8cb0, a_pick_weighted, "SPCH_PickWeighted"),
    (0x003d_95b8, a_resolve_event_parts, "SPCH_ResolveEventParts"),
    (0x003d_9a40, a_reset_sentence, "SPCH_ResetSentence"),
    (0x003d_9ac8, a_sentence_append, "SPCH_SentenceAppend"),
    (0x003d_b208, a_eval_part_choice, "SPCH_EvalPartChoice"),
    (0x003d_6d50, a_find_bank_by_id, "SPCH_FindBankById"),
    (0x003d_6ee8, a_history_push, "SPCH_HistoryPush"),
    (0x003d_76f0, a_queue_event, "SPCH_QueueEvent"),
    (0x003d_8040, a_service_channel, "SPCH_ServiceChannel"),
    (0x003d_83b8, a_find_bank_data_ptr, "SPCH_FindBankDataPtr"),
    (
        0x003d_a418,
        a_build_sentence_with_fallback,
        "SPCH_BuildSentenceWithFallback",
    ),
    (0x003d_b9a0, a_get_time, "SPCH_GetTime"),
    (
        0x003d_a3f0,
        a_has_pending_sentence,
        "SPCH_HasPendingSentence",
    ),
    (0x003d_b3b8, a_match_flags, "SPCH_MatchFlags"),
    (0x003d_7418, a_queue_event_args, "SPCH_QueueEventArgs"),
    (0x003d_7760, a_select_request, "SPCH_SelectRequest"),
    (0x003d_7ec8, a_dequeue_channel, "SPCH_DequeueChannel"),
    (0x003d_88c8, a_choose_sample, "SPCH_ChooseSample"),
    (
        0x003d_9088,
        a_choose_event_samples,
        "SPCH_ChooseEventSamples",
    ),
    (0x003d_9bd8, a_play_sentence, "SPCH_PlaySentence"),
    (0x003d_9fb0, a_build_sentence, "SPCH_BuildSentence"),
    (0x003d_69f0, a_add_bank, "SPCH_AddBank"),
    (
        0x003d_6498,
        a_register_event_table,
        "SPCH_RegisterEventTable",
    ),
    (0x003d_66c0, a_add_event_table, "SPCH_AddEventTable"),
    (0x003d_6778, a_calc_buffer_size, "SPCH_CalcBufferSize"),
    (0x003d_6840, a_init_state, "SPCH_InitState"),
    (0x003d_6c60, a_set_bank_table, "SPCH_SetBankTable"),
    (0x003d_71d8, a_reset_queue, "SPCH_ResetQueue"),
    (0x003d_8278, a_clear_event_tables, "SPCH_ClearEventTables"),
    (0x003d_b790, a_seed_random, "SPCH_SeedRandom"),
    (0x003d_6768, a_get_config, "SPCH_GetConfig"),
    (
        0x003d_6c58,
        a_calc_bank_table_size,
        "SPCH_CalcBankTableSize",
    ),
    (0x003d_6d40, a_reset_bank_table, "SPCH_ResetBankTable"),
    (0x003d_a3a8, a_get_bank_id_bytes, "SPCH_GetBankIdBytes"),
    (0x003d_a3c0, a_set_time_offset, "SPCH_SetTimeOffset"),
    (
        0x003d_6748,
        a_add_event_table_default,
        "SPCH_AddEventTableDefault",
    ),
    (0x003d_67f8, a_shutdown, "SPCH_Shutdown"),
    (
        0x003d_69a8,
        a_reset_channel_events,
        "SPCH_ResetChannelEvents",
    ),
    (0x003d_6bc0, a_set_variation, "SPCH_SetVariation"),
    (0x003d_6ca0, a_remove_bank, "SPCH_RemoveBank"),
    (0x003d_6cf8, a_bank_has_sample, "SPCH_BankHasSample"),
    (0x003d_6d30, a_reset_bank_table, "SPCH_ClearBankTable"),
    (0x003d_6db8, a_find_bank, "SPCH_FindBank"),
    (
        0x003d_6f80,
        a_bank_mark_variation_bits,
        "SPCH_BankMarkVariationBits",
    ),
    (
        0x003d_7038,
        a_bank_clear_usage_bits,
        "SPCH_BankClearUsageBits",
    ),
    (0x003d_7b98, a_flush_queue, "SPCH_FlushQueue"),
    (
        0x003d_80b0,
        a_service_channel_direct,
        "SPCH_ServiceChannelDirect",
    ),
    (0x003d_8170, a_dequeue_channel0, "SPCH_DequeueChannel0"),
    (0x003d_8190, a_service_channel0, "SPCH_ServiceChannel0"),
    (0x003d_82b0, a_find_bank_field14, "SPCH_FindBankField14"),
    (0x003d_8598, a_call_ready_callback, "SPCH_CallReadyCallback"),
    (0x003d_8e58, a_build_sentence_part, "SPCH_BuildSentencePart"),
    (0x003d_93c0, a_assign_variations, "SPCH_AssignVariations"),
    (0x003d_a5c8, a_resolve_bank_ref, "SPCH_ResolveBankRef"),
    (0x003d_a910, a_calc_load_percent, "SPCH_CalcLoadPercent"),
    (0x003d_ab58, a_shuffle_choices, "SPCH_ShuffleChoices"),
    (0x003d_aca8, a_roll_variation, "SPCH_RollVariation"),
    (
        0x003d_ace8,
        a_prepare_event_samples,
        "SPCH_PrepareEventSamples",
    ),
    (
        0x003d_ae48,
        a_notify_event_callback,
        "SPCH_NotifyEventCallback",
    ),
    (0x003d_b008, a_roll_chance, "SPCH_RollChance"),
    (0x003d_b3e0, a_get_event_param, "SPCH_GetEventParam"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// Where the wrappers store the low word of `v0`.
    const RES: u32 = DATA + 0x3000;
    /// Gate word and forced answer of the fakes below.
    const GATE: u32 = DATA + 0x5000;
    const FORCED: u32 = DATA + 0x5004;
    const MAGIC: u32 = 0x5bc4_0001;
    /// Addresses with no function behind them: calls to them are faked by the harness
    /// (the tag condition hook and the play callback; `map` answers and records them).
    const NOWHERE: u32 = 0x0068_0000;
    const HOOK_FN: u32 = NOWHERE + 0x10;
    const PLAY_FN: u32 = NOWHERE + 0x20;
    /// The key / bank data areas of the fixtures.
    const BANK_DATA: u32 = DATA + 0x6000;
    const EVS: u32 = DATA + 0x2000;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run_with(
        typed: fn(&mut Cpu),
        entry: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5bc4_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_with(typed, entry, fakes::kernel_map, fix);
    }

    /// The answers of the faked callees: the condition hook answers 0, 1 or -1 by its value
    /// argument; the play callback's message (not its stack address) is what gets compared.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            HOOK_FN => {
                let v = match r[3] as u32 % 3 {
                    0 => 0,
                    1 => 1,
                    _ => u64::MAX,
                };
                Map::AsWith(*r, v)
            }
            PLAY_FN => {
                let m = r[1] as u32;
                let mut w = [0u64; 7];
                for (i, x) in w.iter_mut().enumerate() {
                    *x = c.bus.read32(m + 4 * i as u32) as u64;
                }
                Map::As([r[0], w[0], w[1], w[2], w[3], w[4] | w[5] << 32, w[6]])
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = *v as u64;
        }
    }

    /// A signed argument, sign-extended as the callers leave it.
    fn argi(c: &mut Cpu, i: usize, v: i32) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = v as i64 as u64;
    }

    fn rnd(r: &mut Rng, n: u32) -> u32 {
        r.next_u32() % n
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn w8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn w16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn w32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, len: u32) {
        for i in 0..len {
            let v = r.next_u32();
            w8(c, at + i, v);
        }
    }

    /// Zero the stack words a typed body leaves defined and the old body leaves as garbage.
    fn zero_stack(c: &mut Cpu) {
        for i in 0..0x40 {
            w32(c, SP - 0x100 + 4 * i, 0);
        }
    }

    /// Where a speech table's history ring (a write position byte, then the entries) starts.
    fn ring(c: &mut Cpu, t: u32) -> u32 {
        let flags = rb(c, t + 4);
        let w = rb(c, t + 5);
        let cols = flags & 0xf;
        let rows_end = t + ((w * (cols + 2) + 0xf) & 0x3ffc) + cols * 4;
        rows_end
            + if flags & 0x80 != 0 {
                (w + 7) / 8 + 1
            } else {
                0
            }
    }

    /// A speech table at `at`: random bytes, then the header (`cols` columns, `rows` rows, a
    /// history ring of `hist` entries, a random-subset table when `subset`) and rows whose
    /// aliases name rows of the table.
    fn table(c: &mut Cpu, r: &mut Rng, at: u32, cols: u32, rows: u32, hist: u32, subset: bool) {
        fill(c, r, at, 0x300);
        w8(c, at + 4, cols | if subset { 0x80 } else { 0 });
        w8(c, at + 5, rows);
        w8(c, at + 6, hist);
        let scale = rnd(r, 3);
        w8(c, at + 7, scale);
        let total = 200 + rnd(r, 100);
        w16(c, at + 8, total);
        let entries = rows + rnd(r, 3);
        w16(c, at + 0xa, entries);
        for e in 0..rows {
            let row = at + 0xc + e * (cols + 2);
            let alias = rnd(r, 4) == 0;
            let hi = rnd(r, 4);
            let idx = rnd(r, rows.max(1));
            let lo = rnd(r, 256);
            if alias {
                w8(c, row, 0x80 | hi);
                w8(c, row + 1, idx);
            } else {
                w8(c, row, hi);
                w8(c, row + 1, lo);
            }
        }
        let start = ring(c, at);
        let pos = rnd(r, hist.max(1));
        w8(c, start, pos);
    }

    /// Bank slot `slot`: data at `data`, ids (`a` at +8, `b` at +9), `n` events (entry ids 1..=n
    /// at `data + 0x100 + 0x40 j`), random bytes elsewhere.
    fn bank(c: &mut Cpu, r: &mut Rng, slot: u32, data: u32, a: u32, b: u32, n: u32) {
        w32(c, BANKS + 8 * slot, data);
        w32(c, BANKS + 8 * slot + 4, 0x1000 + slot);
        fill(c, r, data, 0x400);
        w8(c, data + BANK_ID_A, a);
        w8(c, data + BANK_ID_B, b);
        w16(c, data + BANK_EVENT_COUNT, n);
        for j in 0..n {
            w16(c, data + BANK_EVENT_OFFSETS + 2 * j, (0x100 + 0x40 * j) / 4);
            let ev = data + 0x100 + 0x40 * j;
            w16(c, ev, 1 + j);
            let b6 = rnd(r, 8);
            w8(c, ev + 6, b6);
        }
    }

    /// The request queue: 16 records (small times so ties happen), their events at `EVS`,
    /// counters and request words.
    fn queue(c: &mut Cpu, r: &mut Rng, dense: bool, chans: u32) {
        for i in 0..16 {
            let b = rec(i);
            let time = pick(r, &[0, 3, 3, 9]);
            w32(c, b + REC_TIME, time);
            let seq = rnd(r, 3);
            w16(c, b + REC_SEQ, seq);
            let used = dense || rnd(r, 4) != 0;
            w8(c, b + REC_USED, used as u32);
            let chan = rnd(r, chans);
            w8(c, b + REC_CHAN, chan);
            let cont = (rnd(r, 4) == 0) as u32;
            w16(c, b + REC_CONT, cont);
            let j = rnd(r, 16);
            let next = pick(r, &[0xffff, j, 20]);
            w16(c, b + REC_NEXT, next);
            let ev = EVS + 0x10 * i;
            w32(c, b + REC_EVENT, ev);
            let life = pick(r, &[0, 0, 5, 100]);
            w16(c, ev + EV_LIFETIME, life);
            let prio = rnd(r, 5);
            w16(c, ev + EV_PRIORITY, prio);
            let status = pick(r, &[100, 100, 7]);
            w8(c, ev + EV_STATUS, status);
            let flags = rnd(r, 256);
            w8(c, ev + EV_FLAGS, flags);
        }
        for ch in 0..8 {
            let n = rnd(r, 3);
            w32(c, REQ + 4 * ch, n);
            let a = rnd(r, 16);
            let word_a = pick(r, &[u32::MAX, a]);
            w32(c, REQ + REQ_WORD_A + 4 * ch, word_a);
            let b = rnd(r, 16);
            let word_b = pick(r, &[u32::MAX, b]);
            w32(c, REQ + REQ_WORD_B + 4 * ch, word_b);
        }
        let pending = rnd(r, 2);
        w32(c, REQ + REQ_PENDING, pending);
    }

    /// A fake `SPCH_RandNext` (gated): the forced word, so a draw can repeat for ever.
    fn fake_rand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = sx(c.bus.read32(FORCED));
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake `SPCH_AssignVariations` (gated): the forced answer.
    fn fake_assign(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = sx(c.bus.read32(FORCED));
        c.pc = c.g[RA][0] as u32;
    }

    // --- Random numbers. -----------------------------------------------------------------------

    /// Random states; the counter wrapping (word 5 all ones) and every word wrapping (all ones)
    /// are reached by construction, the carries by the all-ones words.
    #[test]
    fn rand_next_boundary() {
        store_v0!(t, a_rand_next);
        run(t, 0x003d_b4d0, &|c, r, seed| {
            for i in 0..6 {
                let special = pick(r, &[0xffff_ffffu32, 0, 1, 0x8000_0000]);
                let v = if seed % 5 == 0 { special } else { r.next_u32() };
                w32(c, RNG + 4 * i, v);
            }
            if seed % 7 == 0 {
                w32(c, RNG + 20, u32::MAX);
            }
            if seed % 11 == 0 {
                for i in 1..6 {
                    w32(c, RNG + 4 * i, u32::MAX);
                }
            }
        });
    }

    /// Without a key (one draw); with a key and an unseen draw; a seen draw retried (older
    /// repeats kept); 32 tries all seen (forced draw 0, every history entry 0 for the key).
    #[test]
    fn random_no_repeat_boundary() {
        store_v0!(t, a_random_no_repeat);
        hook(0x003d_b4d0, fake_rand);
        run(t, 0x003d_b5c0, &|c, r, seed| {
            let range = pick(r, &[1u32, 2, 3, 4, 6, 22, 50, 100, 0x1_0000]);
            let key = if seed % 4 == 0 {
                u64::MAX
            } else {
                rnd(r, 3) as u64
            };
            args(c, &[range]);
            c.g[A1][0] = key;
            for i in 0..32 {
                let v = rnd(r, range.min(8));
                w16(c, HISTORY + 4 * i, v);
                let k = rnd(r, 3);
                w16(c, HISTORY + 4 * i + 2, k);
            }
            let pos = rnd(r, 32);
            w32(c, GAME_GP + GP_HISTORY_POS, pos);
            for i in 0..6 {
                let v = r.next_u32();
                w32(c, RNG + 4 * i, v);
            }
            if seed % 5 == 1 && key != u64::MAX {
                w32(c, GATE, MAGIC);
                w32(c, FORCED, 0);
                for i in 0..32 {
                    w16(c, HISTORY + 4 * i, 0);
                    w16(c, HISTORY + 4 * i + 2, key as u32);
                }
            }
        });
    }

    // --- Speech tables. ------------------------------------------------------------------------

    /// Tables with and without a history, with and without the subset map; keys present at
    /// various ages, absent, and the write position past the ring (the wrap).
    #[test]
    fn history_find_boundary() {
        store_v0!(t, a_history_find);
        run(t, 0x003d_6e30, &|c, r, seed| {
            let tb = DATA + 0x400;
            let cols = rnd(r, 4);
            let rows = 1 + rnd(r, 8);
            let hist = pick(r, &[0, 1, 2, 5, 8]);
            table(c, r, tb, cols, rows, hist, seed % 2 == 0);
            let rg = ring(c, tb);
            for i in 0..9 {
                let v = rnd(r, 4);
                w8(c, rg + 1 + i, v);
            }
            let pos = pick(r, &[0, 1, hist, hist + 2]);
            w8(c, rg, pos);
            let key = rnd(r, 5);
            args(c, &[tb, key]);
        });
    }

    /// Rows past the count; no previous row; a previous row past the entry count (refused),
    /// -1 and -2; matrix bits random (set and clear); with and without a history ring and the
    /// random-subset table (its subset bit set and clear); negative rows.
    #[test]
    fn is_sample_allowed_boundary() {
        store_v0!(t, a_is_sample_allowed);
        run(t, 0x003d_8780, &|c, r, seed| {
            let st = DATA + 0x100;
            let tb = DATA + 0x400;
            let rows = 1 + rnd(r, 8);
            let cols = rnd(r, 4);
            let hist = pick(r, &[0, 0, 2]);
            table(c, r, tb, cols, rows, hist, seed % 2 == 0);
            let p = rnd(r, rows + 2);
            let previous = pick(r, &[0xffffu32, 0xfffe, p, p]);
            w16(c, st + 2, previous);
            let row = rnd(r, rows + 2) as i32 - (seed % 9 == 0) as i32;
            args(c, &[st, tb]);
            argi(c, 2, row);
        });
    }

    /// Rows past the count; plain, aliased and extra-tag rows; the last row (the table total);
    /// rows -1 and one past.
    #[test]
    fn decode_sample_entry_boundary() {
        store_v0!(t, a_decode_sample_entry);
        run(t, 0x003d_b838, &|c, r, _seed| {
            let tb = DATA + 0x400;
            let out = DATA + 0x1000;
            let cols = rnd(r, 6);
            let rows = rnd(r, 8);
            table(c, r, tb, cols, rows, 0, false);
            fill(c, r, out, 0x20);
            let row = rnd(r, rows + 3) as i32 - 1;
            args(c, &[tb, 0, out]);
            argi(c, 1, row);
        });
    }

    // --- Banks and events. ---------------------------------------------------------------------

    fn banks_and_key(c: &mut Cpu, r: &mut Rng) -> u32 {
        let key = DATA + 0x4000;
        for s in 0..8 {
            if rnd(r, 3) == 0 {
                continue;
            }
            let (a, b, n) = (rnd(r, 3), rnd(r, 3), rnd(r, 5));
            bank(c, r, s, BANK_DATA + 0x400 * s, a, b, n);
        }
        let id = rnd(r, 6);
        w16(c, key, id);
        let (b, a) = (rnd(r, 3), rnd(r, 3));
        w8(c, key + 2, b);
        w8(c, key + 3, a);
        key
    }

    /// Empty slots, slots of other ids, the first matching slot; an event found at some
    /// position, absent, and a bank without events.
    #[test]
    fn find_event_boundary() {
        store_v0!(t, a_find_event);
        run(t, 0x003d_7110, &|c, r, _seed| {
            let key = banks_and_key(c, r);
            args(c, &[key]);
        });
    }

    /// As `find_event_boundary`; the output is kept when no bank matches.
    #[test]
    fn find_bank_type_boundary() {
        store_v0!(t, a_find_bank_type);
        run(t, 0x003d_8330, &|c, r, _seed| {
            let key = banks_and_key(c, r);
            w32(c, DATA + 0x4100, 0xdead_beef);
            args(c, &[key, DATA + 0x4100]);
        });
    }

    #[test]
    fn bank_type_matches_pointer() {
        const OUT: u32 = DATA + 0x4100;
        let mut seen = [false; 2];
        for seed in 1..200 {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(seed);
            let key = banks_and_key(&mut c, &mut r);
            w32(&mut c, OUT, 0xdead_beef);
            let value = bank_type(&mut c, key);
            assert_eq!(find_bank_type(&mut c, key, OUT), value.is_some());
            assert_eq!(c.bus.read32(OUT), value.unwrap_or(0xdead_beef));
            seen[usize::from(value.is_some())] = true;
        }
        assert_eq!(seen, [true; 2], "a miss and a hit");
    }

    #[test]
    fn find_bank_user_data_boundary() {
        store_v0!(t, a_find_bank_user_data);
        run(t, 0x003d_81f0, &|c, r, _seed| {
            let key = banks_and_key(c, r);
            w32(c, DATA + 0x4100, 0xdead_beef);
            args(c, &[key, DATA + 0x4100]);
        });
    }

    /// Counts of 0 and negative (the signed nibble: always holds), all constraints held
    /// (masks all ones), the first failing (masks zero, some phrase words 0), partial passes
    /// (sparse masks).
    #[test]
    fn check_event_masks_boundary() {
        store_v0!(t, a_check_event_masks);
        run(t, 0x003d_9ed0, &|c, r, seed| {
            let ev = DATA + 0x100;
            let ph = DATA + 0x500;
            let mk = DATA + 0x900;
            fill(c, r, ev, 0x300);
            fill(c, r, ph, 0x300);
            let tags = rnd(r, 5);
            let cons = rnd(r, 16);
            w8(c, ev + 7, cons << 4 | tags);
            let b6 = rnd(r, 6);
            w8(c, ev + 6, b6);
            let b4 = rnd(r, 64) * 4 + rnd(r, 4);
            w8(c, ph + 4, b4);
            let words = ph + (((b4 >> 2) + 3) & !3) + 8;
            let mode = seed % 3;
            for i in 0..16 {
                let bit = 1u32 << rnd(r, 32);
                let v = match mode {
                    1 => pick(r, &[0, bit]),
                    _ => bit,
                };
                w32(c, words + 4 * i, v);
            }
            for i in 0..256 {
                let bit = 1u32 << rnd(r, 32);
                let v = match mode {
                    0 => u32::MAX,
                    1 => 0,
                    _ => bit,
                };
                w32(c, mk + 4 * i, v);
            }
            args(c, &[ev, ph, mk]);
        });
    }

    // --- The request queue. --------------------------------------------------------------------

    /// A free record (sparse queues); all records used: an expired chain head stolen (times
    /// nonzero against a time of 0, lifetimes set), none expired and a channel's record taken
    /// (priority not below), the skipped record, nothing found (-1).
    #[test]
    fn alloc_queue_slot_boundary() {
        store_v0!(t, a_alloc_queue_slot);
        run(t, 0x003d_72a0, &|c, r, seed| {
            queue(c, r, seed % 3 != 0, 2);
            let prio = rnd(r, 6);
            let chan = rnd(r, 2);
            args(c, &[prio, chan, (seed % 2) as u32]);
        });
    }

    /// Slots past 16; continuation heads (nothing happens); heads whose request words name
    /// them; chains through continuation records (used and cleared, the first word following
    /// them); the counter dropping to and clamped at 0.
    #[test]
    fn free_queue_slot_boundary() {
        run(a_free_queue_slot, 0x003d_7c38, &|c, r, _seed| {
            queue(c, r, true, 3);
            let s = rnd(r, 18);
            if s < 16 {
                let chan = rb(c, rec(s) + REC_CHAN);
                let word_b = pick(r, &[s, u32::MAX]);
                w32(c, REQ + REQ_WORD_B + 4 * chan, word_b);
                let word_a = pick(r, &[s, u32::MAX]);
                w32(c, REQ + REQ_WORD_A + 4 * chan, word_a);
                let j = rnd(r, 16);
                let j2 = rnd(r, 16);
                w16(c, rec(s) + REC_NEXT, j);
                w16(c, rec(j) + REC_CONT, 1);
                w8(c, rec(j) + REC_USED, 1);
                let next = pick(r, &[0xffff, j2]);
                w16(c, rec(j) + REC_NEXT, next);
                let hit = pick(r, &[u32::MAX, j]);
                w32(c, REQ + REQ_WORD_A + 4 * chan, hit);
                let head_cont = pick(r, &[0, 0, 0, 1]);
                w16(c, rec(s) + REC_CONT, head_cont);
            }
            args(c, &[s]);
        });
    }

    /// Older records freed (earlier time, tie by sequence number) unless flag 4; newer ones with
    /// status 100 setting the pending flag; other channels, free records and continuations skipped.
    #[test]
    fn purge_channel_requests_boundary() {
        run(a_purge_channel_requests, 0x003d_7d58, &|c, r, _seed| {
            queue(c, r, true, 2);
            let idx = rnd(r, 16);
            args(c, &[idx]);
        });
    }

    /// An unbound channel line; a line whose event is missing or has no follow-up list; the
    /// list with and without the extra stride (flag 8); a selection that fails over the list and
    /// is retried with none.
    #[test]
    fn select_request_for_channel_boundary() {
        store_v0!(t, a_select_request_for_channel);
        run(t, 0x003d_7a50, &|c, r, _seed| {
            queue(c, r, false, 8);
            bank(c, r, 0, BANK_DATA, 1, 2, 4);
            for ch in 0..8 {
                let line = CHANNEL_LINES + 8 * ch;
                let id = pick(r, &[0xffff, 1, 2, 3, 4, 5]);
                w16(c, line, id);
                let b = pick(r, &[2, 2, 2, 7]);
                w8(c, line + 2, b);
                w8(c, line + 3, 1);
            }
            let ch = rnd(r, 8);
            args(c, &[ch]);
        });
    }

    // --- Choosing and playing. -----------------------------------------------------------------

    /// Counts 0, 1..4, 5 and a negative one; values over 31; masks clear (fail); kinds 0, 0xfe
    /// (pass), a values word, a variable word of the context (bit 7), and the bank usage byte
    /// (hit, miss, no bank).
    #[test]
    fn match_conditions_boundary() {
        store_v0!(t, a_match_conditions);
        run(t, 0x003d_85c8, &|c, r, seed| {
            let cx = DATA + 0x100;
            let cd = DATA + 0x300;
            let vl = DATA + 0x500;
            let ac = DATA + 0x700;
            fill(c, r, cx, 0x100);
            fill(c, r, vl, 0x100);
            let size_a = rnd(r, 32);
            w8(c, cx + 4, size_a);
            let size_b = rnd(r, 8);
            w8(c, cx + 6, size_b);
            let count = pick(r, &[0, 1, 2, 3, 4, 4, 5, 0xfe]);
            w8(c, cd + COND_COUNT, count);
            for i in 0..4 {
                let kind = pick(r, &[0, 0xfe, 0xff, 0xff, 0xff, 1, 2, 3]);
                w8(c, cd + COND_KIND + i, kind);
                let a = rnd(r, 4);
                let column = pick(r, &[a, 0x80 | a]);
                w8(c, cd + COND_OFFSET + i, column);
                let word = r.next_u32();
                let mask = pick(r, &[u32::MAX, 0xf, 0xffff_0000, 0xff, word]);
                w32(c, cd + COND_MASKS + 4 * i, mask);
                let small = rnd(r, 4);
                let value = pick(r, &[small, small, small, 0x20 + small]);
                w8(c, ac + i, value);
            }
            for k in 1..8 {
                let word = r.next_u32();
                let v = pick(r, &[u32::MAX, 0xf, 0, word]);
                w32(c, vl + 4 * k, v);
            }
            // The key at values[0] names bank 0 (ids a = 1, b = 2), or another, or no bank.
            if seed % 7 != 0 {
                bank(c, r, 0, BANK_DATA, 1, 2, 2);
                let usage = BANK_DATA + 0x1c;
                for i in 0..0x80 {
                    let v = rnd(r, 4);
                    w8(c, usage + i, v);
                }
            }
            let kb = pick(r, &[2, 2, 2, 5]);
            w8(c, vl + 2, kb);
            w8(c, vl + 3, 1);
            args(c, &[cx, cd, vl, ac]);
        });
    }

    /// No options, one, several; zero-weight options (appended last); the draws are real.
    #[test]
    fn pick_weighted_boundary() {
        run(a_pick_weighted, 0x003d_8cb0, &|c, r, _seed| {
            let st = DATA + 0x100;
            let out = DATA + 0x1000;
            let n = pick(r, &[0, 1, 2, 4, 7]);
            w8(c, st + 6, n);
            for i in 0..n {
                w16(c, st + 0xc + 2 * i, 0x10 + i);
                let class = rnd(r, 8);
                let weight = rnd(r, 32);
                let weight = pick(r, &[0, weight, weight]);
                w8(c, st + 0x40 + 4 * i, class << 5 | weight);
            }
            for k in 0..8 {
                let v = pick(r, &[0, 1, 2, 3]);
                w32(c, WEIGHT_TABLE + 4 * k, v);
            }
            for i in 0..16 {
                w8(c, out + i, 0xee);
            }
            args(c, &[st, out]);
        });
    }

    /// Mode 1, a template with variables (shuffled, `AssignVariations` forced to 0 or 1; mode 2
    /// passes no limit) and the plain draw (an empty slot fails at once); no bank, a bank
    /// without a match, and bind columns (kind 0xfe, bit 7 clear) stored into the usage area.
    #[test]
    fn resolve_event_parts_boundary() {
        store_v0!(t, a_resolve_event_parts);
        hook(0x003d_93c0, fake_assign);
        run(t, 0x003d_95b8, &|c, r, seed| {
            let ly = DATA + 0x100;
            let sl = DATA + 0x500;
            let rq = DATA + 0x800;
            let tp = DATA + 0x900;
            let tbl = |k: u32| DATA + 0xa00 + 0x400 * k;
            w32(c, GAME_GP + GP_TABLES, tp);
            for k in 0..3 {
                w32(c, tp + 4 * k, tbl(k));
                let cols = 1 + rnd(r, 4);
                table(c, r, tbl(k), cols, 6, 0, false);
            }
            if seed % 6 != 0 {
                bank(c, r, 0, BANK_DATA, 1, 2, 2);
            }
            let kb = pick(r, &[2, 2, 2, 5]);
            w8(c, rq + 2, kb);
            w8(c, rq + 3, 1);
            let slots = rnd(r, 5);
            let kind = rnd(r, 4);
            w8(c, ly + LAYER_CNT, slots << 2 | kind);
            let vars = rnd(r, 2);
            w8(c, ly + LAYER_VARS, vars);
            for i in 0..slots {
                w8(c, ly + LAYER_LIST + i, (0x40 + 0x20 * i) / 4);
                let cd = ly + 0x40 + 0x20 * i;
                let n = rnd(r, 5);
                w8(c, cd + COND_COUNT, n);
                for j in 0..4 {
                    let k = pick(r, &[0xfe, 0xfe, 3]);
                    w8(c, cd + COND_KIND + j, k);
                    let a = rnd(r, 4);
                    let column = pick(r, &[a, a, 0x80 | a]);
                    w8(c, cd + COND_OFFSET + j, column);
                }
            }
            for i in 0..12 {
                let e = sl + 8 * i;
                let x = rnd(r, 3);
                w16(c, e, x);
                let start = rnd(r, 3);
                w8(c, e + SEL_ENT_START, start);
                let len = pick(r, &[1, 2, 3, 4, 0]);
                w8(c, e + SEL_ENT_LEN, len);
                let cur = rnd(r, 5);
                w8(c, e + SEL_ENT_CUR, cur);
            }
            for i in 0..0x20 {
                let v = rnd(r, 5);
                w8(c, sl + SEL_ROWS + i, v);
            }
            w32(c, GATE, MAGIC);
            let forced = rnd(r, 2);
            w32(c, FORCED, forced);
            let mode = rnd(r, 4);
            let limit = rnd(r, 100);
            args(c, &[rq, sl, ly, mode, limit]);
        });
    }

    /// The hook absent and present (answers 0, positive, negative by the value); tags with
    /// argument indexes 0, 1..3 and 19; a bank matching (its sub id passed) and no bank.
    #[test]
    fn eval_part_choice_boundary() {
        store_v0!(t, a_eval_part_choice);
        run_with(t, 0x003d_b208, map, &|c, r, seed| {
            let ev = DATA + 0x100;
            let ar = DATA + 0x500;
            let nm = DATA + 0x700;
            let ky = DATA + 0x300;
            fill(c, r, ev, 0x100);
            let b6 = rnd(r, 4);
            w8(c, ev + 6, b6);
            let n = rnd(r, 6);
            let hi = rnd(r, 16);
            w8(c, ev + 7, hi << 4 | n);
            let tags = ev + (((b6 << 1) + 3) & 0x3fc) + 0xc;
            for j in 0..n {
                let id = rnd(r, 256);
                w8(c, tags + 3 * j, id);
                let index = pick(r, &[0, 1, 2, 2, 3, 19]);
                w8(c, tags + 3 * j + 1, index);
            }
            for k in 0..22 {
                let v = r.next_u32();
                w32(c, ar + 4 * k, v);
            }
            let hook_fn = if seed % 6 == 0 { 0 } else { HOOK_FN };
            w32(c, HOOKS + HOOK_CONDITION, hook_fn);
            if seed % 4 != 0 {
                bank(c, r, 0, BANK_DATA, 1, 2, 1);
            }
            w8(c, ky + 2, 2);
            w8(c, ky + 3, 1);
            w32(c, nm, 0x7777_7777);
            zero_stack(c);
            args(c, &[ky, ev, ar, nm]);
        });
    }

    /// No callback (0); phrases of 0 to 3 slots; tables with and without subsets (the row's bit
    /// dropped when the flag is set), rows that decode and rows that do not, variations
    /// (-1 and set), the history push; the buffer size 0 or set (the percentage).
    #[test]
    fn notify_play_callback_boundary() {
        store_v0!(t, a_notify_play_callback);
        run_with(t, 0x003d_9830, map, &|c, r, seed| {
            let ph = DATA + 0x100;
            let ky = DATA + 0x200;
            let tp = DATA + 0x300;
            let tbl = |k: u32| DATA + 0x1000 + 0x400 * k;
            w32(c, GAME_GP + GP_TABLES, tp);
            for k in 0..3 {
                w32(c, tp + 4 * k, tbl(k));
                let cols = rnd(r, 4);
                let rows = 1 + rnd(r, 5);
                let hist = rnd(r, 3);
                let subset = rnd(r, 2) == 0;
                table(c, r, tbl(k), cols, rows, hist, subset);
            }
            for e in 0..8 {
                let at = SENT_SLOTS + 8 * e;
                let x = rnd(r, 3);
                w16(c, at, x);
                let variation = pick(r, &[0xffff, 0xffff, 0, 1, 2]);
                w16(c, at + 2, variation);
                let row = rnd(r, 6);
                w16(c, at + 4, row);
            }
            let slots = rnd(r, 4);
            let kind = rnd(r, 4);
            w8(c, ph + 4, slots << 2 | kind);
            if seed % 5 != 0 {
                bank(c, r, 0, BANK_DATA, 1, 2, 1);
            }
            w8(c, ky + 2, 2);
            w8(c, ky + 3, 1);
            let callback = if seed % 7 == 0 { 0 } else { PLAY_FN };
            w32(c, HOOKS, callback);
            let drop = rnd(r, 2);
            w32(c, GAME_GP + GP_DROP_PLAYED, drop);
            let size = pick(r, &[0, 1000, 3000]);
            w32(c, GAME_GP + GP_BUFFER_SIZE, size);
            zero_stack(c);
            let first = rnd(r, 4);
            args(c, &[ph, ky, first]);
        });
    }

    // --- The sentence (play list). -------------------------------------------------------------

    #[test]
    fn reset_sentence_boundary() {
        run(a_reset_sentence, 0x003d_9a40, &|c, r, _seed| {
            fill(c, r, SENT, 0x500);
        });
    }

    /// A free list (-1), the same channel, another channel (nothing); the phrase count below
    /// and at 8; phrases of 0 to 4 slots appending line records.
    #[test]
    fn sentence_append_boundary() {
        run(a_sentence_append, 0x003d_9ac8, &|c, r, _seed| {
            let sl = DATA + 0x100;
            let ph = DATA + 0x500;
            let ar = DATA + 0x600;
            fill(c, r, SENT, 0x500);
            fill(c, r, sl, 0x100);
            fill(c, r, ar, 0x80);
            let id = rnd(r, 3);
            let other = rnd(r, 3);
            let channel = pick(r, &[u32::MAX, id, other]);
            w32(c, SENT, channel);
            let phrases = rnd(r, 10);
            w32(c, SENT + SENT_PHRASES, phrases);
            let lines = rnd(r, 0x2c);
            w32(c, SENT + SENT_LINES, lines);
            let slots = rnd(r, 5);
            let kind = rnd(r, 4);
            w8(c, ph + 4, slots << 2 | kind);
            let event = r.next_u32();
            let variant = rnd(r, 256);
            args(c, &[sl, id, event, ph, variant, ar]);
        });
    }

    // --- The second list. ----------------------------------------------------------------------

    /// The second gate: while it is open (`MAGIC2`) the scripted fakes below answer from `SCRIPT`
    /// (per callee `k`: a call counter and 10 answers, the last one repeated). Gate 1 (`GATE`)
    /// belongs to the fakes of the first list and stays shut here, so the fakes of both lists
    /// can be hooked at once.
    const GATE2: u32 = DATA + 0x5800;
    const MAGIC2: u32 = 0x5bc4_0002;
    const SCRIPT: u32 = DATA + 0x5810;
    /// The words `fake_queue_args` copies out of its buffer.
    const OUT: u32 = DATA + 0x5400;
    /// The accept hook's answers (and the count of its calls), the fallback hook's answers by
    /// index, the ids `fake_ids` writes, the negative mask `fake_eval` writes, the part order
    /// `fake_pick` writes.
    const ACC_ANS: u32 = DATA + 0x5700;
    const IDS: u32 = DATA + 0x5780;
    const NEG: u32 = DATA + 0x5790;
    const ORDER: u32 = DATA + 0x57a0;
    const FB_ANS: u32 = DATA + 0x57c0;
    const ACC_CNT: u32 = DATA + 0x57f0;
    /// Fixture memory of this list.
    const AREA: u32 = DATA + 0x9000;
    const TIME_FN: u32 = NOWHERE + 0x30;
    const PLAY_HOOK_FN: u32 = NOWHERE + 0x40;
    const FALLBACK_FN: u32 = NOWHERE + 0x50;
    const ACCEPT_FN: u32 = NOWHERE + 0x60;

    /// The next answer of scripted callee `k`.
    fn answer(c: &mut Cpu, k: u32) -> u32 {
        let base = SCRIPT + 0x30 * k;
        let n = c.bus.read32(base);
        c.bus.write32(base, n + 1);
        c.bus.read32(base + 4 + 4 * n.min(9))
    }

    /// Open gate 2 and script callee `k`: `answers`, then `rest` for every call after them.
    fn script_rest(c: &mut Cpu, k: u32, answers: &[u32], rest: u32) {
        w32(c, GATE2, MAGIC2);
        let base = SCRIPT + 0x30 * k;
        w32(c, base, 0);
        for i in 0..10u32 {
            let v = answers.get(i as usize).copied().unwrap_or(rest);
            w32(c, base + 4 + 4 * i, v);
        }
    }

    fn script(c: &mut Cpu, k: u32, answers: &[u32]) {
        script_rest(c, k, answers, 0);
    }

    /// Zero the `bytes` below the stack pointer: typed bodies define their buffers, the old ones
    /// leave what was there.
    fn zero_stack_n(c: &mut Cpu, bytes: u32) {
        for i in 0..bytes / 4 {
            w32(c, SP - bytes + 4 * i, 0);
        }
    }

    macro_rules! scripted {
        ($($name:ident, $k:expr, $gen:ident, $slot:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE2) != MAGIC2 {
                        return fall_back(c);
                    }
                    let v = answer(c, $k);
                    c.g[V0][0] = sx(v);
                    c.pc = c.g[RA][0] as u32;
                }
            )*

            fn install_scripted() {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::s14::$slot)),
                        $name);
                )*
            }
        };
    }

    scripted! {
        fake_has_pending, 0, f_003da3f0__generated, OVERRIDE_003DA3F0;
        fake_dequeue, 1, f_003d7ec8__generated, OVERRIDE_003D7EC8;
        fake_play, 2, f_003d9bd8__generated, OVERRIDE_003D9BD8;
        fake_build_fallback, 3, f_003da418__generated, OVERRIDE_003DA418;
        fake_build, 4, f_003d9fb0__generated, OVERRIDE_003D9FB0;
        fake_select_channel, 5, f_003d7a50__generated, OVERRIDE_003D7A50;
        fake_find_event, 7, f_003d7110__generated, OVERRIDE_003D7110;
        fake_field14, 8, f_003d82b0__generated, OVERRIDE_003D82B0;
        fake_rnr, 9, f_003db5c0__generated, OVERRIDE_003DB5C0;
        fake_check_masks, 10, f_003d9ed0__generated, OVERRIDE_003D9ED0;
        fake_choose_events, 11, f_003d9088__generated, OVERRIDE_003D9088;
        fake_resolve, 12, f_003d95b8__generated, OVERRIDE_003D95B8;
        fake_append, 13, f_003d9ac8__generated, OVERRIDE_003D9AC8;
        fake_find_bank, 14, f_003d6db8__generated, OVERRIDE_003D6DB8;
        fake_find_bank_id, 15, f_003d6d50__generated, OVERRIDE_003D6D50;
        fake_has_sample, 16, f_003d6cf8__generated, OVERRIDE_003D6CF8;
        fake_choose_sample, 17, f_003d88c8__generated, OVERRIDE_003D88C8;
        fake_match_cond, 18, f_003d85c8__generated, OVERRIDE_003D85C8;
        fake_allowed, 19, f_003d8780__generated, OVERRIDE_003D8780;
        fake_hist_find, 20, f_003d6e30__generated, OVERRIDE_003D6E30;
        fake_notify_part, 21, f_003db040__generated, OVERRIDE_003DB040;
        fake_event_param, 22, f_003db3e0__generated, OVERRIDE_003DB3E0;
        fake_notify_play, 23, f_003d9830__generated, OVERRIDE_003D9830;
        fake_register, 24, f_003d6498__generated, OVERRIDE_003D6498;
    }

    /// `SPCH_QueueEventArgs` (gated): the 20 words it was given go to `OUT`; answers script 6.
    fn fake_queue_args(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        let buf = c.g[A0][0] as u32;
        for i in 0..20 {
            let v = c.bus.read32(buf + 4 * i);
            c.bus.write32(OUT + 4 * i, v);
        }
        let v = answer(c, 6);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `SPCH_EvalPartChoice` (gated): writes the byte at `NEG` through its fourth argument;
    /// answers script 25.
    fn fake_eval(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        let out = c.g[A3][0] as u32;
        let v = c.bus.read32(NEG);
        c.bus.write8(out, v as u8);
        let v = answer(c, 25);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `SPCH_PickWeighted` (gated): the first `event[6]` bytes of `ORDER` go to its output.
    fn fake_pick(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        let event = c.g[A0][0] as u32;
        let out = c.g[A1][0] as u32;
        let n = rb(c, event + 6);
        for i in 0..n {
            let b = rb(c, ORDER + i);
            wb(c, out + i, b);
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SPCH_GetBankIdBytes` (gated): the two words at `IDS` go to its two outputs.
    fn fake_ids(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        let (a, b) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let (x, y) = (c.bus.read32(IDS), c.bus.read32(IDS + 4));
        c.bus.write32(a, x);
        c.bus.write32(b, y);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        install_scripted();
        hook(0x003d_7418, fake_queue_args);
        hook(0x003d_b208, fake_eval);
        hook(0x003d_8cb0, fake_pick);
        hook(0x003d_a3a8, fake_ids);
    }

    /// `map` plus the hooks of this list: the fallback hook answers `FB_ANS[a0]`, the accept
    /// hook the next of `ACC_ANS`.
    fn map_b(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            FALLBACK_FN => {
                let i = (r[1] as u32).min(7);
                let v = c.bus.read32(FB_ANS + 4 * i);
                Map::AsWith(*r, sx(v))
            }
            ACCEPT_FN => {
                let n = c.bus.read32(ACC_CNT);
                c.bus.write32(ACC_CNT, n + 1);
                let v = c.bus.read32(ACC_ANS + 4 * n.min(7));
                Map::AsWith(*r, sx(v))
            }
            _ => map(c, r),
        }
    }

    // --- Lookups. ------------------------------------------------------------------------------

    /// No array, no slots (0, negative), empty slots, other ids, the first match.
    #[test]
    fn find_bank_by_id_boundary() {
        store_v0!(t, a_find_bank_by_id);
        run(t, 0x003d_6d50, &|c, r, seed| {
            let array = if seed % 6 == 0 { 0 } else { AREA };
            w32(c, GAME_GP + GP_TABLES, array);
            let count = pick(r, &[0, u32::MAX, 1, 3, 6]);
            w32(c, GAME_GP + GP_TABLE_COUNT, count);
            for k in 0..8 {
                let data = AREA + 0x100 + 0x20 * k;
                let slot = pick(r, &[0, data, data]);
                w32(c, AREA + 4 * k, slot);
                let id = rnd(r, 3);
                w16(c, data, id);
            }
            let id = rnd(r, 4);
            args(c, &[id]);
        });
    }

    /// Tables without a history (nothing happens), with one (ring position inside, at and past
    /// its end: the entry is stored or not, the position wraps), with and without a subset map.
    #[test]
    fn history_push_boundary() {
        run(a_history_push, 0x003d_6ee8, &|c, r, _seed| {
            let cols = rnd(r, 4);
            let rows = 1 + rnd(r, 12);
            let hist = pick(r, &[0, 1, 3, 5]);
            let subset = rnd(r, 2) == 0;
            table(c, r, AREA, cols, rows, hist, subset);
            let start = ring(c, AREA);
            let pos = pick(r, &[0, 1, hist, hist + 2, 4]);
            w8(c, start, pos);
            let key = r.next_u32();
            args(c, &[AREA, key]);
        });
    }

    /// With and without the clock hook (the fake answers).
    #[test]
    fn get_time_boundary() {
        store_v0!(t, a_get_time);
        run(t, 0x003d_b9a0, &|c, _r, seed| {
            let hook_fn = if seed % 3 == 0 { 0 } else { TIME_FN };
            w32(c, HOOKS + HOOK_TIME, hook_fn);
        });
    }

    /// The play list of the channel or another one, with phrases (positive) or none (0, negative).
    #[test]
    fn has_pending_sentence_boundary() {
        store_v0!(t, a_has_pending_sentence);
        run(t, 0x003d_a3f0, &|c, r, _seed| {
            let channel = pick(r, &[0, 1, 2, u32::MAX]);
            w32(c, SENT, channel);
            let phrases = pick(r, &[u32::MAX, 0, 1, 5]);
            w32(c, SENT + SENT_PHRASES, phrases);
            let asked = pick(r, &[0, 1, 2, u32::MAX]);
            argi(c, 0, asked as i32);
        });
    }

    /// Care masks and values against flags with and without ignored bits (all outcomes).
    #[test]
    fn match_flags_boundary() {
        store_v0!(t, a_match_flags);
        run(t, 0x003d_b3b8, &|c, r, seed| {
            let node = AREA;
            let care = if seed % 4 == 0 { 0 } else { rnd(r, 256) };
            w8(c, node + 2, care);
            let value = rnd(r, 256);
            w8(c, node + 3, value);
            let flags = if seed % 2 == 0 {
                value | (r.next_u32() & !0xff)
            } else {
                r.next_u32()
            };
            let ignore = pick(r, &[0, 0xff, 0x0f, 0x80, 0x1_0000]);
            args(c, &[flags, ignore, node]);
        });
    }

    /// Slots of other banks, empty slots, a match (the usage area after the event offsets); the
    /// output is kept when none matches.
    #[test]
    fn find_bank_data_ptr_boundary() {
        store_v0!(t, a_find_bank_data_ptr);
        run(t, 0x003d_83b8, &|c, r, _seed| {
            let key = banks_and_key(c, r);
            w32(c, DATA + 0x4100, 0xdead_beef);
            args(c, &[key, DATA + 0x4100]);
        });
    }

    // --- The request queue. --------------------------------------------------------------------

    /// 0 to 19 arguments (the first six in registers, the others on the caller's stack); the
    /// words after them are zero on both sides (the stack below is zeroed).
    #[test]
    fn queue_event_boundary() {
        install_fakes();
        store_v0!(t, a_queue_event);
        run(t, 0x003d_76f0, &|c, r, _seed| {
            zero_stack_n(c, 0x400);
            script(c, 6, &[1, 0, 7]);
            for k in 0..16 {
                let v = r.next_u32();
                w32(c, SP + 8 * k, v);
                w32(c, SP + 8 * k + 4, 0);
            }
            let n = pick(r, &[0, 1, 2, 5, 6, 7, 9, 19]);
            let key = r.next_u32();
            let mut regs = [0u32; 6];
            for v in regs.iter_mut() {
                *v = r.next_u32();
            }
            args(
                c,
                &[key, n, regs[0], regs[1], regs[2], regs[3], regs[4], regs[5]],
            );
        });
    }

    /// Busy (returns 0 and clears the flag), no event, a plain event (chance roll passed and
    /// failed, no slot), a chained event (both request words valid or not, no slot: the plain
    /// request is freed), the same and a new clock value (the sequence number), the 20 argument
    /// words copied. The callees are the real ones.
    #[test]
    fn queue_event_args_boundary() {
        store_v0!(t, a_queue_event_args);
        run(t, 0x003d_7418, &|c, r, seed| {
            queue(c, r, seed % 3 != 0, 3);
            bank(c, r, 0, BANK_DATA, 1, 2, 3);
            let channel = rnd(r, 3);
            w32(c, BANKS + 4, channel);
            fill(c, r, RNG, 24);
            fill(c, r, AREA, 0x80);
            let id = 1 + rnd(r, 4);
            w16(c, AREA, id);
            w8(c, AREA + 2, 2);
            w8(c, AREA + 3, 1);
            let busy = pick(r, &[0, 0, 0, 1]);
            w32(c, GAME_GP + GP_QUEUE_BUSY, busy);
            let last = pick(r, &[0, 7]);
            w32(c, GAME_GP + GP_LAST_TIME, last);
            let seq = rnd(r, 5);
            w16(c, GAME_GP + GP_SEQ, seq);
            w32(c, HOOKS + HOOK_TIME, 0);
            args(c, &[AREA]);
        });
    }

    /// Requests in use or not, of the channel or another, continuations; with and without a list
    /// of ids (empty, negative count, hits and misses); expired requests (freed), mode 1 with
    /// an event of flag bit 0 whose priority is below the bank's minimum or not; the priority,
    /// age and sequence ties. The callees are the real ones.
    #[test]
    fn select_request_boundary() {
        store_v0!(t, a_select_request);
        run(t, 0x003d_7760, &|c, r, seed| {
            queue(c, r, false, 2);
            bank(c, r, 0, BANK_DATA, 1, 2, 0);
            let minimum = rnd(r, 5);
            w16(c, BANK_DATA + 0x16, minimum);
            for ch in 0..2 {
                let mode = pick(r, &[0, 1, 1, 2]);
                w32(c, CHANNEL_MODES + 4 * ch, mode);
            }
            for i in 0..16 {
                let at = rec(i) + REC_ARGS;
                let b2 = pick(r, &[2, 2, 5]);
                w8(c, at + 2, b2);
                w8(c, at + 3, 1);
                let id = rnd(r, 6);
                w16(c, EVS + 0x10 * i, id);
            }
            let offset = pick(r, &[0, 2, 4, 10, 50, 200]);
            w32(c, GAME_GP + GP_TIME_OFFSET, offset);
            let clock = if seed % 7 == 0 { TIME_FN } else { 0 };
            w32(c, HOOKS + HOOK_TIME, clock);
            let list = if seed % 3 == 0 { 0 } else { AREA };
            if list != 0 {
                let count = pick(r, &[0, 1, 2, 4, u32::MAX]);
                w32(c, list, count);
                w32(c, list + 4, AREA + 0x40);
                for j in 0..6 {
                    let id = rnd(r, 8);
                    w16(c, AREA + 0x40 + 2 * j, id);
                }
            }
            let channel = rnd(r, 2);
            args(c, &[list, channel]);
        });
    }

    /// No requests queued (0); a request chosen at once or after refusals (the accept hook
    /// answering 1, 0 or 2; none left: 0); no accept hook; the chain built until a build fails
    /// or the chain ends. Selection and building are scripted; freeing, purging and resetting
    /// are the real ones.
    #[test]
    fn dequeue_channel_boundary() {
        install_fakes();
        store_v0!(t, a_dequeue_channel);
        run_with(t, 0x003d_7ec8, map_b, &|c, r, _seed| {
            queue(c, r, true, 3);
            let mut picks = [0u32; 3];
            for v in picks.iter_mut() {
                *v = pick(r, &[0, 3, 5, 9, 15, u32::MAX]);
            }
            script_rest(c, 5, &picks, u32::MAX);
            let mut builds = [0u32; 3];
            for v in builds.iter_mut() {
                *v = pick(r, &[0, 1, 1, 6, u32::MAX]);
            }
            script(c, 3, &builds);
            let hook_fn = pick(r, &[0, ACCEPT_FN, ACCEPT_FN]);
            w32(c, HOOKS + HOOK_ACCEPT, hook_fn);
            for i in 0..8 {
                let v = pick(r, &[0, 1, 1, 2]);
                w32(c, ACC_ANS + 4 * i, v);
            }
            w32(c, ACC_CNT, 0);
            zero_stack_n(c, 0x100);
            let channel = rnd(r, 3);
            args(c, &[channel]);
        });
    }

    /// Busy (0, flag cleared); the list pending (plays at once); dequeueing nothing (no play) or
    /// something (plays). The three callees are scripted.
    #[test]
    fn service_channel_boundary() {
        install_fakes();
        store_v0!(t, a_service_channel);
        run(t, 0x003d_8040, &|c, r, _seed| {
            let busy = pick(r, &[0, 0, 1]);
            w32(c, GAME_GP + GP_SERVICE_BUSY, busy);
            let pending = pick(r, &[0, 1]);
            script(c, 0, &[pending]);
            let dequeued = pick(r, &[0, 1, 2]);
            script(c, 1, &[dequeued]);
            let played = pick(r, &[0, 5, 0x77]);
            script(c, 2, &[played]);
            let channel = rnd(r, 8);
            args(c, &[channel]);
        });
    }

    /// A build that succeeds at once; one that fails with no fallback hook, with a hook that
    /// answers negative (no new build), 0 (a new build, stop on failure) or positive (a new
    /// build, go on while it fails); results negative or positive. `BuildSentence` and the hook
    /// are scripted.
    #[test]
    fn build_sentence_with_fallback_boundary() {
        install_fakes();
        store_v0!(t, a_build_sentence_with_fallback);
        run_with(t, 0x003d_a418, map_b, &|c, r, _seed| {
            let mut builds = [0u32; 4];
            for v in builds.iter_mut() {
                *v = pick(r, &[0, 0, 3, u32::MAX]);
            }
            script(c, 4, &builds);
            let hook_fn = pick(r, &[0, FALLBACK_FN, FALLBACK_FN]);
            w32(c, HOOKS + HOOK_FALLBACK, hook_fn);
            for i in 0..8 {
                let v = pick(r, &[u32::MAX, 0, 1, 2]);
                w32(c, FB_ANS + 4 * i, v);
            }
            let request = rnd(r, 16);
            args(c, &[request]);
        });
    }

    // --- Sizes and registration. ---------------------------------------------------------------

    /// Modes 0, 1, 2 and others; rates and bit counts that make the product negative.
    #[test]
    fn calc_buffer_size_boundary() {
        store_v0!(t, a_calc_buffer_size);
        run(t, 0x003d_6778, &|c, r, _seed| {
            let rate = pick(
                r,
                &[0, 8000, 22050, 48000, u32::MAX, 0x8000_0000, 123_456_789],
            );
            let bits = pick(r, &[0, 4, 8, 16, 24, u32::MAX, 3]);
            let mode = pick(r, &[0, 1, 2, 3, 7]);
            args(c, &[rate, bits, mode]);
            argi(c, 0, rate as i32);
            argi(c, 1, bits as i32);
        });
    }

    /// Keys below 8 (the registration is scripted: 0, 1, 9) and above (0).
    #[test]
    fn add_event_table_boundary() {
        install_fakes();
        store_v0!(t, a_add_event_table);
        run(t, 0x003d_66c0, &|c, r, _seed| {
            let answer = pick(r, &[0, 1, 9]);
            script(c, 24, &[answer]);
            let key = pick(r, &[0, 3, 7, 8, 9, u32::MAX]);
            args(c, &[AREA + 0x40, key]);
        });
    }

    /// A wrong header; a bank already registered (the ids from the scripted `GetBankIdBytes`);
    /// a free slot (stored) or a full table; the usage bytes of the slots with the key set to
    /// 0xff (none to set, some).
    #[test]
    fn register_event_table_boundary() {
        install_fakes();
        store_v0!(t, a_register_event_table);
        run(t, 0x003d_6498, &|c, r, seed| {
            zero_stack_n(c, 0x100);
            let data = AREA + 0x4000;
            fill(c, r, data, 0x40);
            let header = if seed % 6 == 0 { 0 } else { 0xc03 };
            w16(c, data, header);
            let (x, y) = (rnd(r, 3), rnd(r, 3));
            w32(c, IDS, x);
            w32(c, IDS + 4, y);
            w32(c, GATE2, MAGIC2);
            for s in 0..8 {
                if rnd(r, 4) == 0 {
                    w32(c, BANKS + 8 * s, 0);
                } else {
                    let (a, b, n) = (rnd(r, 3), rnd(r, 3), rnd(r, 3));
                    bank(c, r, s, BANK_DATA + 0x400 * s, a, b, n);
                    let used = rnd(r, 6);
                    w8(c, BANK_DATA + 0x400 * s + 0x12, used);
                }
                let key = rnd(r, 3);
                w32(c, BANKS + 8 * s + 4, key);
            }
            let key = rnd(r, 3);
            args(c, &[data, key]);
        });
    }

    /// No array; a table with a history that is fresh (position 0, entries 0xff) or not; no free
    /// slot (full array or count 0); a subset table with a subset count of 0 or more (the bits
    /// of the seed's share set).
    #[test]
    fn add_bank_boundary() {
        store_v0!(t, a_add_bank);
        run(t, 0x003d_69f0, &|c, r, seed| {
            let array = if seed % 8 == 0 { 0 } else { AREA };
            w32(c, GAME_GP + GP_TABLES, array);
            let count = pick(r, &[0, 2, 4, 8]);
            w32(c, GAME_GP + GP_TABLE_COUNT, count);
            for k in 0..8 {
                let v = pick(r, &[0, 0, 0xabcd]);
                w32(c, AREA + 4 * k, v);
            }
            let tb = AREA + 0x100;
            let cols = rnd(r, 4);
            let rows = 1 + rnd(r, 20);
            let hist = pick(r, &[0, 1, 3, 5]);
            let subset = rnd(r, 2) == 0;
            table(c, r, tb, cols, rows, hist, subset);
            let start = ring(c, tb);
            let pos = pick(r, &[0, 0, 0, 1]);
            w8(c, start, pos);
            for i in 0..hist {
                let v = pick(r, &[0xff, 0xff, 0xff, 3]);
                w8(c, start + 1 + i, v);
            }
            if subset {
                let rows_end = tb + ((rows * (cols + 2) + 0xf) & 0x3ffc) + cols * 4;
                let n = pick(r, &[0, 1, 2, 3, 5]);
                w8(c, rows_end, n);
                for k in 0..(rows + 7) / 8 {
                    w8(c, rows_end + 1 + k, 0);
                }
            }
            let seed_word = r.next_u32();
            w32(c, GAME_GP + GP_SEED, seed_word);
            args(c, &[tb]);
        });
    }

    // --- Choosing. -----------------------------------------------------------------------------

    /// Conditions that fail on the column masks; matching and non-matching rows, rows not
    /// allowed, rows new to the history (appended: the set full or not; the mark bits set or
    /// not) and rows in it (ages 1 to 3: none new appends the oldest one). The callees are
    /// scripted.
    #[test]
    fn choose_sample_boundary() {
        install_fakes();
        store_v0!(t, a_choose_sample);
        run(t, 0x003d_88c8, &|c, r, _seed| {
            let set = AREA;
            let sel = AREA + 0x200;
            let event = AREA + 0x400;
            let cond = AREA + 0x440;
            let tbl = AREA + 0x500;
            let tp = AREA + 0x5c0;
            fill(c, r, set, 0x130);
            fill(c, r, sel, 0x80);
            let count = pick(r, &[0, 3, 199, 200]);
            w8(c, set + SET_COUNT, count);
            w32(c, GAME_GP + GP_TABLES, tp);
            for k in 0..2 {
                let at = AREA + 0x1000 + 0x400 * k;
                w32(c, tp + 4 * k, at);
                let cols = rnd(r, 5);
                let rows = 1 + rnd(r, 6);
                table(c, r, at, cols, rows, 0, false);
            }
            let s4 = rnd(r, 24);
            w8(c, sel + 4, s4);
            let s6 = rnd(r, 4);
            w8(c, sel + 6, s6);
            let which = rnd(r, 2);
            w16(c, event, which);
            let n = pick(r, &[0xff, 0, 1, 2, 3, 4]);
            w8(c, cond + COND_COUNT, n);
            for k in 0..4 {
                let id = pick(r, &[0xfe, 0xff, 0, 3, 5]);
                w8(c, cond + COND_KIND + k, id);
                let column = pick(r, &[0x80 | k, k, 0xff]);
                w8(c, cond + COND_OFFSET + k, column);
            }
            for k in 0..32 {
                let word = r.next_u32();
                let v = pick(r, &[0, word]);
                w32(c, tbl + 4 * k, v);
            }
            let mut answers = [0u32; 10];
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 1]);
            }
            script(c, 18, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 1]);
            }
            script(c, 19, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 0, 1, 3, 2]);
            }
            script(c, 20, &answers);
            args(c, &[set, sel, event, cond, tbl]);
        });
    }

    /// Parts of 13 slots or more, kinds not suiting the mode, flags that do not match; slots
    /// whose mark conditions fail (rounds until the tries run out), done slots, banks found by
    /// the three condition kinds (found, not found, sample missing), no bank (0), no rows (0),
    /// all slots done (1). The callees are scripted, `MatchFlags` is the real one.
    #[test]
    fn choose_event_samples_boundary() {
        install_fakes();
        store_v0!(t, a_choose_event_samples);
        run(t, 0x003d_9088, &|c, r, seed| {
            let set = AREA;
            let part = AREA + 0x200;
            let ar = AREA + 0x500;
            fill(c, r, set, 0x130);
            fill(c, r, part, 0x200);
            fill(c, r, ar, 0x80);
            let n = pick(r, &[0, 1, 2, 3, 12, 13]);
            let kind = rnd(r, 4);
            w8(c, part + 4, n << 2 | kind);
            let words = rnd(r, 5);
            w8(c, part + 5, words);
            let b6 = rnd(r, 3);
            w8(c, part + 6, b6);
            let a = rnd(r, 256);
            let value = if seed % 2 == 0 { a } else { rnd(r, 256) };
            w8(c, part + 3, value);
            for i in 0..12 {
                w8(c, part + 8 + i, (0x40 + 0x20 * i) / 4);
                let cd = part + 0x40 + 0x20 * i;
                let bank_id = rnd(r, 4);
                w16(c, cd, bank_id);
                let arg_index = pick(r, &[0, 5, 19, 20, 30]);
                w8(c, cd + 2, arg_index);
                let how = rnd(r, 4);
                w8(c, cd + 3, how);
                let count = pick(r, &[0xff, 0, 1, 2, 3]);
                w8(c, cd + COND_COUNT, count);
                for k in 0..4 {
                    let id = pick(r, &[0xff, 0xfe, 0, 7]);
                    w8(c, cd + COND_KIND + k, id);
                    let column = pick(r, &[0xff, 0x80 | k, k, 0x83]);
                    w8(c, cd + COND_OFFSET + k, column);
                }
                let done = pick(r, &[0, 0, 1]);
                w8(c, set + 8 * i + SLOT_DONE, done);
            }
            let mut answers = [0u32; 10];
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 3, 0xffff, 0x1_0005]);
            }
            script(c, 14, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 3, 0xffff, 0x1_0005]);
            }
            script(c, 15, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1]);
            }
            script(c, 16, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 4]);
            }
            script(c, 17, &answers);
            let ignore = rnd(r, 256);
            let mode = rnd(r, 4);
            args(c, &[set, part, ar, a, ignore, mode]);
        });
    }

    // --- Playing and building. -----------------------------------------------------------------

    /// A play list of another channel or none (nothing played); 1 to 3 parts; with and without
    /// the play callback (tags of 0xff, set; rows that decode and rows that do not; the bank
    /// type from a found bank or none); the first part recording the channel's last event (the
    /// same event: one more repeat; another: its key and a repeat count of 1). Notifications and
    /// event parameters are scripted; the sentence is reset by the real function.
    #[test]
    fn play_sentence_boundary() {
        install_fakes();
        store_v0!(t, a_play_sentence);
        run_with(t, 0x003d_9bd8, map_b, &|c, r, seed| {
            zero_stack_n(c, 0x400);
            fill(c, r, SENT, 0x480);
            let bank_id = rnd(r, 3);
            let other = rnd(r, 3);
            let channel = pick(r, &[bank_id, bank_id, other]);
            w32(c, SENT, channel);
            let parts = pick(r, &[u32::MAX, 0, 1, 2, 3]);
            w32(c, SENT + SENT_PHRASES, parts);
            let tp = AREA;
            w32(c, GAME_GP + GP_TABLES, tp);
            for k in 0..3 {
                let at = AREA + 0x1000 + 0x400 * k;
                w32(c, tp + 4 * k, at);
                let cols = rnd(r, 4);
                let rows = 1 + rnd(r, 5);
                let hist = rnd(r, 3);
                table(c, r, at, cols, rows, hist, false);
            }
            for m in 0..12 {
                let q = SENT + SENT_LINE_LIST + 8 * m;
                let which = rnd(r, 3);
                w16(c, q, which);
                let row = rnd(r, 6);
                w16(c, q + 4, row);
            }
            for i in 0..3 {
                let record = SENT + SENT_RECS + SENT_REC_SIZE * i;
                let phrase = AREA + 0x4000 + 0x200 * i;
                let event = AREA + 0x8000 + 0x10 * i;
                w32(c, record, event);
                w32(c, record + 4, phrase);
                let variant = rnd(r, 256);
                w8(c, record + PART_VARIANT, variant);
                let id = rnd(r, 6);
                w16(c, record + PART_ARGS, id);
                w8(c, record + PART_ARGS + 2, 2);
                w8(c, record + PART_ARGS + 3, 1);
                fill(c, r, phrase, 0x200);
                let slots = pick(r, &[0, 1, 2, 3, 4]);
                let kind = rnd(r, 4);
                w8(c, phrase + LAYER_CNT, slots << 2 | kind);
                for j in 0..4 {
                    w8(c, phrase + LAYER_LIST + j, (0x40 + 0x20 * j) / 4);
                    let cd = phrase + 0x40 + 0x20 * j;
                    for k in 0..4 {
                        let tag = pick(r, &[0xff, 0xff, 1, 3, 0]);
                        w8(c, cd + COND_TYPES + k, tag);
                    }
                }
            }
            if seed % 4 != 0 {
                bank(c, r, 0, BANK_DATA, 1, 2, 0);
            }
            let line = CHANNEL_LINES + 8 * bank_id;
            let last = rnd(r, 6);
            w16(c, line, last);
            let repeats = rnd(r, 4);
            w32(c, line + LINE_REPEATS, repeats);
            let callback = if seed % 5 == 0 { 0 } else { PLAY_HOOK_FN };
            w32(c, HOOKS + HOOK_PLAY, callback);
            script(c, 21, &[1]);
            script(c, 22, &[5, 6, 7, 8]);
            script(c, 23, &[0]);
            args(c, &[bank_id]);
        });
    }

    /// No event; a bank that is not found; repeats at or below the limit and past it; modes 0, 1
    /// and 2 (with the event's flag bit 0 or not; the threshold); events with no parts (-1);
    /// argument masks (flag bit 3: parts whose masks equal ours or not); parts whose chance roll
    /// fails, whose masks fail, whose samples are not chosen or not resolved, one that resolves
    /// (the sentence appended). Everything below `BuildSentence` is scripted; the bank lookup
    /// is the real one.
    #[test]
    fn build_sentence_boundary() {
        install_fakes();
        store_v0!(t, a_build_sentence);
        run(t, 0x003d_9fb0, &|c, r, seed| {
            zero_stack_n(c, 0x400);
            let ar = AREA;
            let ev = AREA + 0x400;
            fill(c, r, ar, 0x100);
            let id = rnd(r, 3);
            w16(c, ar, id);
            w8(c, ar + 2, 2);
            w8(c, ar + 3, 1);
            for i in 1..21 {
                let word = r.next_u32();
                let v = pick(r, &[0, u32::MAX, word]);
                w32(c, ar + 4 * i, v);
            }
            bank(c, r, 0, BANK_DATA, 1, 2, 0);
            let user = rnd(r, 8);
            w32(c, BANKS + 4, user);
            fill(c, r, ev, 0x100);
            w16(c, ev, id);
            let parts = pick(r, &[0, 1, 2, 3, 4]);
            w8(c, ev + 6, parts);
            let hi = pick(r, &[0, 1, 2, 0xf]);
            let tags = rnd(r, 3);
            w8(c, ev + 7, hi << 4 | tags);
            let limit = pick(r, &[0, 1, 3, 0xff]);
            w8(c, ev + 8, limit);
            let flags = rnd(r, 256);
            w8(c, ev + EV_FLAGS, flags);
            for p in 0..4 {
                w16(c, ev + 0xc + 2 * p, (0x80 + 0x20 * p) / 4);
                let chance = rnd(r, 101);
                w8(c, ev + 0x80 + 0x20 * p + 1, chance);
            }
            let wanted = arg_mask(c, ev, ar);
            let tail = event_tail(c, ev);
            for p in 0..4 {
                let v = pick(r, &[wanted, wanted, wanted ^ 1]);
                w16(c, tail + 4 + 2 * p, v);
            }
            for i in 0..8 {
                let v = rnd(r, parts + 2);
                w8(c, ORDER + i, v);
            }
            let line = CHANNEL_LINES + 8 * user;
            let last = pick(r, &[id, id, id + 1]);
            w16(c, line, last);
            let repeats = rnd(r, 4);
            w32(c, line + LINE_REPEATS, repeats);
            let mode = pick(r, &[0, 1, 2]);
            w32(c, CHANNEL_MODES + 4 * user, mode);
            let neg = rnd(r, 256);
            w32(c, NEG, neg);
            let found = if seed % 9 == 0 { 0 } else { ev };
            script(c, 7, &[found]);
            let threshold = rnd(r, 50);
            script(c, 8, &[threshold]);
            let mut answers = [0u32; 10];
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 20, 60, 100]);
            }
            script(c, 9, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 1]);
            }
            script(c, 10, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 3, u32::MAX]);
            }
            script(c, 11, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 2]);
            }
            script(c, 12, &answers);
            script(c, 13, &[0]);
            let eval = rnd(r, 0x100);
            script(c, 25, &[eval]);
            args(c, &[ar]);
        });
    }

    // --- The third list. -----------------------------------------------------------------------

    /// Random bytes over the `gp` words of the speech driver, so a missed or extra write shows.
    fn fill_gp(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, GAME_GP + 0x1700, 0x80);
    }

    /// The register garbage the old `InitState` hands its void callees (its own `a1`..`a3`
    /// leftovers) is not what the typed body passes: compare those calls by their real arguments.
    fn map_init(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let clean = |keep: usize| {
            let mut x = *r;
            for (i, v) in x.iter_mut().enumerate().take(5).skip(1) {
                if i > keep {
                    *v = 0;
                }
            }
            Map::As(x)
        };
        match r[0] as u32 {
            SEED_RANDOM | SET_TIME_OFFSET => clean(1),
            RESET_SENTENCE | CLEAR_EVENT_TABLES | RESET_BANK_TABLE | RESET_QUEUE => clean(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Hooks, config block, channel lines, mode words, queue, generator and sentence all start
    /// as random bytes (every write shows); the callees are the generated oracle's calls, their
    /// real arguments compared.
    #[test]
    fn init_state_boundary() {
        store_v0!(t, a_init_state);
        run_with(t, 0x003d_6840, map_init, &|c, r, seed| {
            fill(c, r, HOOKS, 0xd80);
            fill(c, r, SENT, 0x500);
            fill_gp(c, r);
            let (x, y) = (r.next_u32(), r.next_u32());
            let hook = pick(r, &[0, x, 0x1234]);
            let s = pick(r, &[0, 1, 0xffff, 0x1_0000, u32::MAX, y]);
            let size = if seed % 3 == 0 { 0 } else { r.next_u32() };
            args(c, &[hook, s, size]);
        });
    }

    /// No array, count 0 or negative (stored, nothing cleared), counts 1..8 over random words.
    #[test]
    fn set_bank_table_boundary() {
        run(a_set_bank_table, 0x003d_6c60, &|c, r, seed| {
            fill(c, r, AREA, 0x80);
            fill_gp(c, r);
            let count = pick(r, &[-3i32, 0, 1, 2, 5, 8]);
            let table = if seed % 5 == 0 { 0 } else { AREA };
            argi(c, 0, count);
            c.g[A1][0] = table as u64;
        });
    }

    #[test]
    fn reset_queue_boundary() {
        run(a_reset_queue, 0x003d_71d8, &|c, r, _seed| {
            fill(c, r, REQ, 0x680);
            fill_gp(c, r);
        });
    }

    #[test]
    fn clear_event_tables_boundary() {
        run(a_clear_event_tables, 0x003d_8278, &|c, r, _seed| {
            fill(c, r, BANKS, 0x80);
        });
    }

    /// Seeds 0, 1, all ones and random (the sums wrap); the ring and generator start random.
    #[test]
    fn seed_random_boundary() {
        run(a_seed_random, 0x003d_b790, &|c, r, _seed| {
            fill(c, r, HISTORY, 0x80);
            fill(c, r, RNG, 0x20);
            fill_gp(c, r);
            let x = r.next_u32();
            let s = pick(r, &[0, 1, u32::MAX, 0x8000, x]);
            args(c, &[s]);
        });
    }

    #[test]
    fn get_config_boundary() {
        store_v0!(t, a_get_config);
        run(t, 0x003d_6768, &|_c, _r, _seed| {});
    }

    /// Positive and negative counts (the shift wraps).
    #[test]
    fn calc_bank_table_size_boundary() {
        store_v0!(t, a_calc_bank_table_size);
        run(t, 0x003d_6c58, &|c, r, _seed| {
            let x = r.next_u32();
            let n = pick(r, &[0, 1, 8, u32::MAX, 0x4000_0000, x]);
            args(c, &[n]);
        });
    }

    #[test]
    fn reset_bank_table_boundary() {
        run(a_reset_bank_table, 0x003d_6d40, &|c, r, _seed| {
            fill_gp(c, r)
        });
    }

    /// `ClearBankTable` has the same typed body as `ResetBankTable`.
    #[test]
    fn clear_bank_table_boundary() {
        run(a_reset_bank_table, 0x003d_6d30, &|c, r, _seed| {
            fill_gp(c, r)
        });
    }

    /// Distinct outputs, and both outputs the same word (the second store wins).
    #[test]
    fn get_bank_id_bytes_boundary() {
        run(a_get_bank_id_bytes, 0x003d_a3a8, &|c, r, seed| {
            fill(c, r, AREA, 0x200);
            let b = if seed % 4 == 0 {
                AREA + 0x100
            } else {
                AREA + 0x104
            };
            args(c, &[AREA, AREA + 0x100, b]);
        });
    }

    #[test]
    fn set_time_offset_boundary() {
        run(a_set_time_offset, 0x003d_a3c0, &|c, r, _seed| {
            fill_gp(c, r);
            let x = r.next_u32();
            let v = pick(r, &[0, u32::MAX, x]);
            args(c, &[v]);
        });
    }

    /// The registration is scripted (0, 1, 9); the old body's `a1` is 0 and its `a2`, `a3` are
    /// the zeros the fixture gives it.
    #[test]
    fn add_event_table_default_boundary() {
        install_fakes();
        run(a_add_event_table_default, 0x003d_6748, &|c, r, _seed| {
            let answer = pick(r, &[0, 1, 9]);
            script(c, 24, &[answer]);
            args(c, &[AREA + 0x40, 0, 0, 0]);
        });
    }

    /// The driver down (marker 0, random) and up (nothing but the marker and the hooks change;
    /// the two clearing callees are called with no arguments).
    #[test]
    fn shutdown_boundary() {
        run(a_shutdown, 0x003d_67f8, &|c, r, seed| {
            fill(c, r, HOOKS, 0x40);
            fill_gp(c, r);
            let marker = match seed % 3 {
                0 => SPCH_UP,
                1 => 0,
                _ => r.next_u32(),
            };
            w32(c, GAME_GP + GP_INIT, marker);
            args(c, &[0, 0, 0, 0]);
        });
    }

    #[test]
    fn reset_channel_events_boundary() {
        run(a_reset_channel_events, 0x003d_69a8, &|c, r, _seed| {
            fill(c, r, CHANNEL_LINES, 0x80);
        });
    }

    /// The driver down (nothing, the seed is not stored); up with no array, with count 0 or
    /// negative (the seed stored only), and with 1..5 slots holding empty slots, plain tables
    /// and random-subset tables (both callees called with the table; their real effect compared).
    #[test]
    fn set_variation_boundary() {
        run(a_set_variation, 0x003d_6bc0, &|c, r, seed| {
            fill_gp(c, r);
            fill(c, r, AREA, 0x80);
            let up = if seed % 6 == 0 { 0 } else { SPCH_UP };
            w32(c, GAME_GP + GP_INIT, up);
            let array = if seed % 7 == 1 { 0 } else { AREA };
            w32(c, GAME_GP + GP_TABLES, array);
            let count = pick(r, &[-1i32, 0, 1, 3, 5, 5]);
            w32(c, GAME_GP + GP_TABLE_COUNT, count as u32);
            for k in 0..5 {
                let t = AREA + 0x200 + 0x400 * k;
                let cols = rnd(r, 4);
                let rows = rnd(r, 20);
                let subset = rnd(r, 2) == 0;
                table(c, r, t, cols, rows, 0, subset);
                let n = pick(r, &[0, 1, 3, 5]);
                let (map, _) = subset_map(c, t);
                w8(c, t + map, n);
                let ptr = if rnd(r, 5) == 0 { 0 } else { t };
                w32(c, AREA + 4 * k, ptr);
            }
            let x = r.next_u32();
            let s = pick(r, &[0, 7, x]);
            args(c, &[s, 0, 0, 0]);
        });
    }

    /// No array; a slot in range; slot 0 and 5 (past the fixture's words, still valid memory).
    #[test]
    fn remove_bank_boundary() {
        run(a_remove_bank, 0x003d_6ca0, &|c, r, seed| {
            fill(c, r, AREA - 0x10, 0x80);
            fill_gp(c, r);
            let array = if seed % 5 == 0 { 0 } else { AREA };
            w32(c, GAME_GP + GP_TABLES, array);
            let slot = pick(r, &[0i32, 1, 3, 5, -1]);
            argi(c, 0, slot);
        });
    }

    /// No array; negative slot; a count of 0xffff; entries below, at and above the count; a
    /// slot whose table pointer is empty.
    #[test]
    fn bank_has_sample_boundary() {
        store_v0!(t, a_bank_has_sample);
        run(t, 0x003d_6cf8, &|c, r, seed| {
            fill_gp(c, r);
            let array = if seed % 6 == 0 { 0 } else { AREA };
            w32(c, GAME_GP + GP_TABLES, array);
            for k in 0..4 {
                let tb = AREA + 0x100 + 0x40 * k;
                let count = pick(r, &[0, 1, 3, 4, 0xffff]);
                w16(c, tb + 0xa, count);
                let ptr = if rnd(r, 6) == 0 { 0 } else { tb };
                w32(c, AREA + 4 * k, ptr);
            }
            let slot = pick(r, &[-2i32, 0, 1, 2, 3]);
            let entry = pick(r, &[0, 1, 2, 3, 4, 5, u32::MAX]);
            argi(c, 0, slot);
            c.g[A1][0] = entry as u64;
        });
    }

    /// No array, a count of 0 or negative (-1); empty slots; a table matching the id only, both
    /// ids, the second slot; high bits in the arguments (masked); no match (-1).
    #[test]
    fn find_bank_boundary() {
        store_v0!(t, a_find_bank);
        run(t, 0x003d_6db8, &|c, r, seed| {
            fill_gp(c, r);
            let array = if seed % 7 == 0 { 0 } else { AREA };
            w32(c, GAME_GP + GP_TABLES, array);
            let count = pick(r, &[-1i32, 0, 2, 4, 6, 6]);
            w32(c, GAME_GP + GP_TABLE_COUNT, count as u32);
            for k in 0..6 {
                let tb = AREA + 0x100 + 0x10 * k;
                let (a, b) = (1 + rnd(r, 2), 1 + rnd(r, 2));
                w16(c, tb, a);
                w16(c, tb + 2, b);
                let ptr = if rnd(r, 5) == 0 { 0 } else { tb };
                w32(c, AREA + 4 * k, ptr);
            }
            let id = pick(r, &[1, 2, 3, 0x1_0001, 0x2_0002]);
            let sub = pick(r, &[1, 2, 3, 0x1_0001, 0x3_0002]);
            args(c, &[id, sub]);
        });
    }

    /// A random-subset table with subset counts 0 (nothing), 1, 2, 3, 5, 7 and 255 over 0 to
    /// 40 rows (the bits start at any bit of any byte; the empty and the odd ranges), seeds
    /// random.
    fn subset_fixture(c: &mut Cpu, r: &mut Rng, counts: &[u32]) {
        fill_gp(c, r);
        let t = AREA;
        let cols = rnd(r, 4);
        let rows = rnd(r, 41);
        table(c, r, t, cols, rows, 0, true);
        let (map, _) = subset_map(c, t);
        let n = pick(r, counts);
        w8(c, t + map, n);
        args(c, &[t]);
    }

    #[test]
    fn bank_mark_variation_bits_boundary() {
        run(a_bank_mark_variation_bits, 0x003d_6f80, &|c, r, _seed| {
            subset_fixture(c, r, &[0, 1, 2, 3, 5, 7, 255])
        });
    }

    /// The first map byte zero (nothing) or set (the following `(rows + 7) / 8` bytes cleared);
    /// rows 0 (nothing to clear) included.
    #[test]
    fn bank_clear_usage_bits_boundary() {
        run(a_bank_clear_usage_bits, 0x003d_7038, &|c, r, _seed| {
            subset_fixture(c, r, &[0, 1, 5])
        });
    }

    // --- The fourth list. ----------------------------------------------------------------------

    /// Three speech tables behind `gp + 0x1734` (up to four columns), a selection set at `AREA +
    /// 0x200` (12 entries `{table, start, len, cur}`, the row bytes at +0x62) and a phrase
    /// template at `AREA + 0x600` with up to four slots whose conditions (at +0x80 + 0x20 i) mix
    /// kinds 0xff/0xfe/0/3 and column bytes with and without variables. Every variable
    /// a slot reads is set by one binder slot (first or last; kind 0xfe on all four columns), so
    /// `BuildSentencePart` always ends. Returns `(sel, phrase)`.
    fn phrase_fixture(c: &mut Cpu, r: &mut Rng) -> (u32, u32) {
        let tp = AREA;
        w32(c, GAME_GP + GP_TABLES, tp);
        for k in 0..3 {
            let at = AREA + 0x1000 + 0x400 * k;
            w32(c, tp + 4 * k, at);
            let cols = rnd(r, 5);
            let rows = 1 + rnd(r, 5);
            table(c, r, at, cols, rows, 0, false);
        }
        let sel = AREA + 0x200;
        let phrase = AREA + 0x600;
        fill(c, r, sel, 0x100);
        fill(c, r, phrase, 0x200);
        let count = pick(r, &[0, 1, 2, 2, 3, 4]);
        let kind = rnd(r, 4);
        w8(c, phrase + LAYER_CNT, count << 2 | kind);
        let vars = pick(r, &[0, 0, 1, 2, 3]);
        w8(c, phrase + LAYER_VARS, vars);
        let offset = rnd(r, 3);
        w8(c, phrase + LAYER_VAR_OFFSET, offset);
        for i in 0..12 {
            w8(c, phrase + LAYER_LIST + i, (0x80 + 0x20 * i) / 4);
            let ent = sel + 8 * i;
            let x = rnd(r, 3);
            w16(c, ent + SEL_ENT_TABLE, x);
            let start = rnd(r, 3);
            w8(c, ent + SEL_ENT_START, start);
            let len = rnd(r, 4);
            w8(c, ent + SEL_ENT_LEN, len);
            let cur = rnd(r, 4);
            w8(c, ent + SEL_ENT_CUR, cur);
        }
        for k in 0..16 {
            let row = rnd(r, 7);
            w8(c, sel + SEL_ROWS + k, row);
        }
        let last = count.saturating_sub(1);
        let binder_at = pick(r, &[0, last]);
        for i in 0..12 {
            let cond = phrase + 0x80 + 0x20 * i;
            let binder = i == binder_at && vars > 0;
            let n = if binder {
                4
            } else {
                pick(r, &[0xff, 0, 1, 2, 3, 4, 4])
            };
            w8(c, cond + COND_COUNT, n);
            for k in 0..8 {
                let kinds = pick(r, &[0xff, 0xfe, 0, 3]);
                let a = if binder && k < 4 { 0xfe } else { kinds };
                w8(c, cond + COND_KIND + k, a);
                let b = if binder && k < 4 {
                    0x80 | (k % vars)
                } else if vars > 0 {
                    let v1 = 0x80 | rnd(r, vars);
                    let v2 = 0x80 | rnd(r, vars);
                    let small = rnd(r, 0x7f);
                    pick(r, &[0xff, v1, v2, small])
                } else {
                    pick(r, &[0xff, 0, 3, 5])
                };
                w8(c, cond + COND_OFFSET + k, b);
            }
        }
        (sel, phrase)
    }

    /// Used and unused records (the counters of their channels lowered, also for channels past
    /// eight), channel words zero and not; the channel lines reset by the real callee.
    #[test]
    fn flush_queue_boundary() {
        run(a_flush_queue, 0x003d_7b98, &|c, r, _seed| {
            let chans = pick(r, &[8, 8, 40]);
            queue(c, r, false, chans);
            fill(c, r, CHANNEL_LINES, 0x40);
        });
    }

    /// Busy (flag cleared, nothing else); the channel's words valid or not (16, -1); a build that
    /// gives 0 (no play) or something (played). The build and the play are scripted, the reset
    /// and the release are the real functions.
    #[test]
    fn service_channel_direct_boundary() {
        install_fakes();
        run(a_service_channel_direct, 0x003d_80b0, &|c, r, _seed| {
            queue(c, r, true, 8);
            let busy = pick(r, &[0, 0, 1]);
            w32(c, GAME_GP + GP_SERVICE_BUSY, busy);
            let x = rnd(r, 10);
            let first = pick(r, &[0, 3, 15, 16, u32::MAX]);
            w32(c, REQ + REQ_WORD_A + 4 * x, first);
            let request = pick(r, &[0, 5, 15, 16, u32::MAX]);
            w32(c, REQ + REQ_WORD_B + 4 * x, request);
            let built = pick(r, &[0, 1, 4]);
            script(c, 3, &[built]);
            let played = pick(r, &[0, 6]);
            script(c, 2, &[played]);
            args(c, &[x]);
        });
    }

    /// The dequeue (scripted) answers 0, 1, 7 and -1; the result passes through.
    #[test]
    fn dequeue_channel0_boundary() {
        install_fakes();
        store_v0!(t, a_dequeue_channel0);
        run(t, 0x003d_8170, &|c, r, _seed| {
            let v = pick(r, &[0, 1, 7, u32::MAX]);
            script(c, 1, &[v]);
        });
    }

    /// Busy; the list pending (plays at once); dequeueing nothing or something. The three
    /// callees are scripted.
    #[test]
    fn service_channel0_boundary() {
        install_fakes();
        run(a_service_channel0, 0x003d_8190, &|c, r, _seed| {
            let busy = pick(r, &[0, 0, 1]);
            w32(c, GAME_GP + GP_SERVICE_BUSY, busy);
            let pending = pick(r, &[0, 1]);
            script(c, 0, &[pending]);
            let dequeued = pick(r, &[0, 1, 2]);
            script(c, 1, &[dequeued]);
            let played = pick(r, &[0, 5]);
            script(c, 2, &[played]);
        });
    }

    /// Empty slots, slots of other ids, the first match (its halfword at +0x14 is random).
    #[test]
    fn find_bank_field14_boundary() {
        store_v0!(t, a_find_bank_field14);
        run(t, 0x003d_82b0, &|c, r, _seed| {
            let key = banks_and_key(c, r);
            args(c, &[key]);
        });
    }

    /// No hook (1); a hook answering 0, 1, 2 or -1 (the accept hook's scripted answers).
    #[test]
    fn call_ready_callback_boundary() {
        install_fakes();
        store_v0!(t, a_call_ready_callback);
        run_with(t, 0x003d_8598, map_b, &|c, r, _seed| {
            let hook_fn = pick(r, &[0, ACCEPT_FN, ACCEPT_FN]);
            w32(c, HOOKS + HOOK_ACCEPT, hook_fn);
            for i in 0..8 {
                let v = pick(r, &[0, 1, 2, u32::MAX]);
                w32(c, ACC_ANS + 4 * i, v);
            }
            w32(c, ACC_CNT, 0);
        });
    }

    /// Phrases with 0 to 4 slots and 0 to 3 variables (the binder slot first or last, so slots
    /// that read a variable before it is set wait for a second pass), rows that decode and rows
    /// that do not (fail), columns of kind 0xfe (set), 0xff (needs the bit: fail or pass), none
    /// and ignored ones. The real decode runs on both sides.
    #[test]
    fn build_sentence_part_boundary() {
        store_v0!(t, a_build_sentence_part);
        run(t, 0x003d_8e58, &|c, r, _seed| {
            let (sel, phrase) = phrase_fixture(c, r);
            args(c, &[sel, phrase]);
        });
    }

    /// The old body never ends when a variable no slot sets; the typed one halts: one slot that
    /// reads variable 0, nobody sets it.
    #[test]
    fn build_sentence_part_halts_on_an_unset_variable() {
        fn recorder(c: &mut Cpu, _pc: u32, _what: &str) {
            c.bus.write32(RES, 0xdead);
        }
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 3, 0x77, 0);
        let (sel, phrase) = phrase_fixture(&mut c, &mut r);
        // One slot, one variable, a table whose first row decodes, one condition column: kind
        // 0xff on variable 0.
        let table0 = AREA + 0x1000;
        w8(&mut c, table0 + 5, 3);
        w8(&mut c, phrase + LAYER_CNT, 1 << 2);
        w8(&mut c, phrase + LAYER_VARS, 1);
        w8(&mut c, phrase + LAYER_VAR_OFFSET, 0);
        w8(&mut c, phrase + LAYER_LIST, 0x80 / 4);
        w16(&mut c, sel + SEL_ENT_TABLE, 0);
        w8(&mut c, sel + SEL_ENT_CUR, 0);
        w8(&mut c, sel + SEL_ROWS, 0);
        let cond = phrase + 0x80;
        w8(&mut c, cond + COND_COUNT, 1);
        w8(&mut c, cond + COND_KIND, 0xff);
        w8(&mut c, cond + COND_OFFSET, 0x80);
        c.bus.write32(RES, 0);
        c.hooks.fatal = recorder;
        args(&mut c, &[sel, phrase]);
        a_build_sentence_part(&mut c);
        assert_eq!(c.bus.read32(RES), 0xdead);
        assert_eq!(c.g[V0][0] as u32, 0);
    }

    /// Phrases with and without variables, limits 0 (none), small, large and negative against a
    /// buffer size that is 0 or not (percent from the decoded lengths), combinations that fit
    /// at once, after some odometer steps and never (0 after the wrap), 0 to 4 slots.
    /// `BuildSentencePart` and the decode are the real functions.
    #[test]
    fn assign_variations_boundary() {
        store_v0!(t, a_assign_variations);
        run(t, 0x003d_93c0, &|c, r, seed| {
            let (sel, phrase) = phrase_fixture(c, r);
            let size = pick(r, &[0, 1000, 3000, 7]);
            w32(c, GAME_GP + GP_BUFFER_SIZE, size);
            let thr = pick(r, &[0, 0, 5, 40, 100, 1000]);
            args(c, &[phrase, sel, thr]);
            if seed % 9 == 0 {
                argi(c, 2, -5);
            }
        });
    }

    /// References of kinds 0, 1 (an index below and not below 20), 2 (a bank with and without the
    /// sample) and 3 (nothing); the three lookups scripted with ids that are found, not found
    /// (negative halfwords) and large.
    #[test]
    fn resolve_bank_ref_boundary() {
        install_fakes();
        store_v0!(t, a_resolve_bank_ref);
        run(t, 0x003d_a5c8, &|c, r, _seed| {
            let rf = AREA;
            let tb = AREA + 0x100;
            let out = AREA + 0x300;
            fill(c, r, rf, 0x10);
            fill(c, r, tb, 0x100);
            fill(c, r, out, 0x10);
            let id = pick(r, &[0, 3, 0xffff]);
            w16(c, rf, id);
            let index = pick(r, &[0, 5, 19, 20, 30]);
            w8(c, rf + 2, index);
            let kind = rnd(r, 4);
            w8(c, rf + 3, kind);
            let mut answers = [0u32; 10];
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 3, 0xffff, 0x1_0005, u32::MAX]);
            }
            script(c, 14, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 3, 0xffff, 0x1_0005, u32::MAX]);
            }
            script(c, 15, &answers);
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1]);
            }
            script(c, 16, &answers);
            args(c, &[rf, tb, out]);
        });
    }

    /// Phrases of 0 to 4 slots, rows that decode or not, a buffer size of 0 (0), small, large and
    /// negative (the signed division); the real decode.
    #[test]
    fn calc_load_percent_boundary() {
        store_v0!(t, a_calc_load_percent);
        run(t, 0x003d_a910, &|c, r, _seed| {
            let (sel, phrase) = phrase_fixture(c, r);
            let size = pick(r, &[0, 1000, 3000, 7, 0x8000_0000, u32::MAX]);
            w32(c, GAME_GP + GP_BUFFER_SIZE, size);
            args(c, &[phrase, sel]);
        });
    }

    /// Entries of 0 to 6 candidates (none shuffled below 2), draws (scripted) inside the
    /// candidates, swaps with the last one included.
    #[test]
    fn shuffle_choices_boundary() {
        install_fakes();
        run(a_shuffle_choices, 0x003d_ab58, &|c, r, _seed| {
            let (sel, phrase) = phrase_fixture(c, r);
            for i in 0..12 {
                let len = rnd(r, 7);
                w8(c, sel + 8 * i + SEL_ENT_LEN, len);
            }
            let mut answers = [0u32; 10];
            for v in answers.iter_mut() {
                *v = pick(r, &[0, 1, 2, 3, 4, 5]);
            }
            script(c, 9, &answers);
            args(c, &[phrase, sel]);
        });
    }

    /// Keys -1 (no history), 0, 5 and negative halfwords; draws (scripted) small and large;
    /// the byte sum wraps.
    #[test]
    fn roll_variation_boundary() {
        install_fakes();
        store_v0!(t, a_roll_variation);
        run(t, 0x003d_aca8, &|c, r, _seed| {
            let slot = AREA;
            fill(c, r, slot, 0x10);
            let key = pick(r, &[0xffff, 0, 5, 0x8000]);
            w16(c, slot, key);
            let draw = pick(r, &[0, 3, 0xff, 0x1_0005, u32::MAX]);
            script(c, 9, &[draw]);
            args(c, &[slot]);
        });
    }

    /// Keys with and without a bank (the usage area found or not), slots whose columns are kind
    /// 0xfe with a column byte without bit 7 (stored when the row decodes), others ignored;
    /// 0 to 4 slots. The bank lookup and the decode are the real functions.
    #[test]
    fn prepare_event_samples_boundary() {
        run(a_prepare_event_samples, 0x003d_ace8, &|c, r, _seed| {
            let key = banks_and_key(c, r);
            let (sel, phrase) = phrase_fixture(c, r);
            args(c, &[key, sel, phrase]);
        });
    }

    /// No callback (nothing); keys with and without a bank (type 0 when none); 0 to 4 slots, tag
    /// types 0xff (skipped) and others, rows that decode or not, the entries of the play list
    /// from `first`. The event parameters are scripted, the bank lookup and the decode real, the
    /// callback a faked hook.
    #[test]
    fn notify_event_callback_boundary() {
        install_fakes();
        run_with(
            a_notify_event_callback,
            0x003d_ae48,
            map_b,
            &|c, r, _seed| {
                zero_stack_n(c, 0x100);
                let key = banks_and_key(c, r);
                let (sel, phrase) = phrase_fixture(c, r);
                let _ = sel;
                for e in 0..16 {
                    let at = SENT_SLOTS + 8 * e;
                    let x = rnd(r, 3);
                    w16(c, at, x);
                    let variation = rnd(r, 3);
                    w16(c, at + 2, variation);
                    let row = rnd(r, 7);
                    w16(c, at + 4, row);
                }
                let callback = pick(r, &[0, HOOK_FN, HOOK_FN, HOOK_FN]);
                w32(c, HOOKS + HOOK_PLAY, callback);
                let mut answers = [0u32; 10];
                for v in answers.iter_mut() {
                    *v = pick(r, &[0, 3, 0xffff, u32::MAX]);
                }
                script(c, 22, &answers);
                let event = r.next_u32();
                let first = rnd(r, 6);
                args(c, &[key, event, phrase, first]);
            },
        );
    }

    /// Chances 0, 1, 50, 100 and 255 against draws (scripted) below, at and above them, and
    /// negative ones.
    #[test]
    fn roll_chance_boundary() {
        install_fakes();
        store_v0!(t, a_roll_chance);
        run(t, 0x003d_b008, &|c, r, _seed| {
            let chance = AREA;
            fill(c, r, chance, 0x10);
            let limit = pick(r, &[0, 1, 50, 100, 255]);
            w8(c, chance + 1, limit);
            let draw = pick(r, &[0, 5, 50, 99, 100, u32::MAX, 0x8000_0000]);
            script(c, 9, &[draw]);
            args(c, &[chance]);
        });
    }

    /// Indexes 0 to 9 (8 and 9, and a negative one, give -1), headers with 0 to 255 variant
    /// words (the entry table moves).
    #[test]
    fn get_event_param_boundary() {
        store_v0!(t, a_get_event_param);
        run(t, 0x003d_b3e0, &|c, r, seed| {
            let header = AREA;
            fill(c, r, header, 0x200);
            let n = pick(r, &[0, 1, 5, 0x40, 0xff]);
            w8(c, header + 6, n);
            let idx = rnd(r, 10);
            args(c, &[header, idx]);
            if seed % 7 == 0 {
                argi(c, 1, -3);
            }
        });
    }
}

//! `beintoption` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintoption-1`): the backend option interface defaults, the option-block
//! commit/reset copies, the quick-message accessors/reset loop, the rules handicap queries and
//! swap, and the option interface singleton teardown.
//!
//! The option interface singleton pointer (`gp - 0x1ee4`), the two option words
//! (`0x535610`/`0x535614`), the committed option block (`0x535898`) and the rules block
//! (`0x5308b8`) stay in guest RAM at their real addresses and layouts, reached through the named
//! offsets below. Calls into code that is still register-level stay `call_full` calls by address
//! with whole 64-bit argument lanes (same-unit calls included, so the call logs match the
//! generated bodies'). The profile notify path reads the singleton, its `+0xc` object, the
//! signed `+8` delta and the `+0xc` function slot, then calls with `this = singleton + delta`.
//! Floats: none.
//!
//! `BEOptionInt_GetQuickMessageKey` (0x0014f678) formats the key text (`"kT_206QuickMessage%d"`,
//! the string at `0x0045a6c0`) as a Rust string and hashes it with the game's string hash (the
//! owned `str_hash` below, the body of `StrHash` 0x00317670): no stack buffer, no `sprintf`/`StrHash`
//! calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult`
//! LO/HI leftovers, stale argument registers for callees that ignore them, and event back-edge
//! delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due). The `Commit`/`Reset` block copies keep the old `0x280`-byte aligned loop plus the
//! 8-byte tail, and return the tail word the old `ldl`/`ldr` into `$v0` left behind; the
//! `SwapPlayerSettings` swap returns the original first record's first eight bytes that the old
//! stack-temp reload left in `$v0`. Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BEO_RESET_SINGLETON: u32 = 0x0014_f648;
const BEO_SET_HUD_DEFAULTS: u32 = 0x0014_f600;
const BEO_SET_GAME_DEFAULTS: u32 = 0x0014_f4f8;
const BEO_SET_SOUND_DEFAULTS: u32 = 0x0014_f458;
const BEO_GET_QUICK_MESSAGE_KEY: u32 = 0x0014_f678;
const BEO_RESET_QUICK_MESSAGE: u32 = 0x0014_f6e8;
const BEO_GET_MAX_HANDICAP: u32 = 0x0014_f870;
const STRLEN: u32 = 0x0041_6810;
const BEO_SET_QUICK_MESSAGE: u32 = 0x003d_cb20;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// The option-interface singleton pointer global (`gp - 0x1ee4`).
const OPTION_GP: u32 = 0x1ee4;
/// The world singleton pointer global (`gp - 0x848`).
const WORLD_GP: u32 = 0x848;

/// The option interface flags words (`0x535610` and `0x535614`).
const OPTION_FLAGS: u32 = 0x0053_5610;
const OPTION_FLAGS2: u32 = 0x0053_5614;

/// The live and committed option blocks copied by Commit/Reset (`0x280` loop body plus an 8-byte
/// tail; `0x535610..0x535898` and `0x535898..0x535b20`).
const OPTION_LIVE: u32 = 0x0053_5610;
const OPTION_COMMITTED: u32 = 0x0053_5898;
const OPTION_COPY_CHUNK: u32 = 0x20;
const OPTION_COPY_BODY: u32 = 0x280;
const OPTION_COPY_COMMIT_LOOP: u32 = 0x0014_f2c8;
const OPTION_COPY_RESET_LOOP: u32 = 0x0014_f380;

/// The profile notify path: `opt = *(gp - 0x1ee4)`, `obj = *(opt + 0xc)`, signed delta at
/// `obj + 8`, function at `obj + 0xc`, called with `this = opt + delta`.
const OPT_OBJ_OFFSET: u32 = 0x0c;
const APPLY_DELTA: u32 = 0x08;
const APPLY_FN: u32 = 0x0c;

/// The world's option object (`world + 0x8c`), its table (`obj + 4`), and the quick-message
/// virtual slot (`delta` at `+0x20`, function at `+0x24`).
const WORLD_OPTION_OBJ: u32 = 0x8c;
const OPTION_OBJECT_TABLE: u32 = 0x04;
const TABLE_QUICK_DELTA: u32 = 0x20;
const TABLE_QUICK_FN: u32 = 0x24;

/// The ten quick-message strings (`0x535617 + i * 0x40`).
const QUICK_MESSAGES: u32 = 0x0053_5617;
const QUICK_MESSAGE_SHIFT: u32 = 6;
const QUICK_MESSAGE_COUNT: u32 = 10;
const RESET_QUICK_LOOP: u32 = 0x0014_f778;

/// The rules block (`0x5308b8`): two 12-byte bragging-rights records (`+0`, `+0xc`) and the
/// "my rules" words at `+0x18`/`+0x1c`; `0x5308d4` is `0x5308b8 + 0x1c`.
const RULES_BASE: u32 = 0x0053_08b8;
const RULES_RECORD_STRIDE: u32 = 12;
const RULES_BRAGGING0_HEADSTART: u32 = 0x08;
const RULES_BRAGGING1_HEADSTART: u32 = 0x14;
const RULES_MY_FLAGS: u32 = 0x18;
const RULES_MY_AI_HEADSTART: u32 = 0x1c;
const RULES_AI_START_DELAY_WORD: u32 = RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART);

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

/// The option-block struct copy: `0x280` bytes in aligned `0x20`-byte chunks, then the old
/// overlapping 8-byte `ldl`/`ldr` tail. Returns the tail word left in `$v0`.
fn copy_option_block(c: &mut Cpu, dst: u32, src: u32, loop_head: u32) -> u64 {
    let end = src.wrapping_add(OPTION_COPY_BODY);
    let mut s = src;
    let mut d = dst;
    loop {
        let w0 = c.bus.read64(s);
        let w1 = c.bus.read64(s.wrapping_add(0x08));
        let w2 = c.bus.read64(s.wrapping_add(0x10));
        let w3 = c.bus.read64(s.wrapping_add(0x18));
        c.bus.write64(d, w0);
        c.bus.write64(d.wrapping_add(0x08), w1);
        c.bus.write64(d.wrapping_add(0x10), w2);
        c.bus.write64(d.wrapping_add(0x18), w3);
        s = s.wrapping_add(OPTION_COPY_CHUNK);
        d = d.wrapping_add(OPTION_COPY_CHUNK);
        if s == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
    let tail = c.bus.read64(s);
    c.bus.write64(d, tail);
    tail
}

/// Run the profile notify virtual call (`opt+0xc` object's signed `+8` delta and `+0xc`
/// function, called with `this = opt + delta`) and return its whole `v0`.
fn notify_profile(c: &mut Cpu) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let opt = c.lw(gp.wrapping_sub(OPTION_GP)) as u32;
    let obj = c.lw(opt.wrapping_add(OPT_OBJ_OFFSET)) as u32;
    let delta = c.lh(obj.wrapping_add(APPLY_DELTA)) as u32;
    let target = c.lw(obj.wrapping_add(APPLY_FN)) as u32;
    let this = sx(opt.wrapping_add(delta));
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- BEOptionInt_Commit (0x14f2a8). ------------------------------------------------------------

/// `void* BEOptionInt_Commit()` (0x14f2a8): copy the live option block at `0x535610` over the
/// committed one at `0x535898` (`0x280` bytes plus the 8-byte tail). Leaves the loaded tail
/// word in `v0`.
pub fn be_option_int_commit(c: &mut Cpu) -> u64 {
    copy_option_block(c, OPTION_COMMITTED, OPTION_LIVE, OPTION_COPY_COMMIT_LOOP)
}

// --- BEOptionInt_Reset (0x14f360). -------------------------------------------------------------

/// `void* BEOptionInt_Reset()` (0x14f360): copy the committed option block at `0x535898` back
/// over the live one at `0x535610` (`0x280` bytes plus the 8-byte tail). Leaves the loaded tail
/// word in `v0`.
pub fn be_option_int_reset(c: &mut Cpu) -> u64 {
    copy_option_block(c, OPTION_LIVE, OPTION_COMMITTED, OPTION_COPY_RESET_LOOP)
}

// --- BEOptionInt_ctor (0x14f418). --------------------------------------------------------------

/// `BEOptionInt_ctor(self)` (0x14f418): run ResetSingleton, SetHUDDefaults, SetGameDefaults and
/// SetSoundDefaults in that order with the whole incoming `self`, returning the last callee's
/// whole `v0`.
pub fn be_option_int_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let _ = call_full(c, BEO_RESET_SINGLETON, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BEO_SET_HUD_DEFAULTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BEO_SET_GAME_DEFAULTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, BEO_SET_SOUND_DEFAULTS, [self_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- BEOptionInt_SetSoundDefaults (0x14f458). -------------------------------------------------

/// `BEOptionInt_SetSoundDefaults(self)` (0x14f458): clear/set the sound bits of
/// `0x535610` and bit 0 of `0x535614`, then notify the profile. Leaves the notify call's `v0`.
pub fn be_option_int_set_sound_defaults(c: &mut Cpu) -> R<()> {
    let mut flags = c.lw(OPTION_FLAGS);
    flags &= 0xffff_ffff_ffff_fff0;
    flags |= 0x0a;
    flags &= 0xffff_ffff_ffff_ff0f;
    flags |= 0xa0;
    flags &= 0xffff_ffff_ffff_f0ff;
    flags |= 0xa00;
    flags &= 0xffff_ffff_ffff_cfff;
    flags &= 0xffff_ffff_ffff_3fff;
    flags |= 0x1_0000;
    flags |= 0x2_0000;
    flags |= 0x4_0000;
    let mut word2 = c.lw(OPTION_FLAGS2);
    word2 &= 0xffff_ffff_ffff_fffc;
    word2 |= 1;
    c.sw(OPTION_FLAGS2, word2);
    c.sw(OPTION_FLAGS, flags);
    let _ = notify_profile(c)?;
    Ok(())
}

// --- BEOptionInt_SetGameDefaults (0x14f4f8). ---------------------------------------------------

/// `BEOptionInt_SetGameDefaults(self)` (0x14f4f8): choose the game-mode bits from
/// `world->+0x9c->+0x24` (1 sets bit 21, 2 sets bit 20, anything else clears bits 20/21), apply
/// the fixed mask and `0x1200_0000`, clear the two bytes at `0x535615`/`0x535616`, then notify
/// the profile. Leaves the notify call's `v0`.
pub fn be_option_int_set_game_defaults(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(WORLD_GP)) as u32;
    let sub = c.lw(world.wrapping_add(0x9c)) as u32;
    let mode = c.lw(sub.wrapping_add(0x24)) as i64;
    let mask = 0xffff_ffff_ffcf_ffffu64;
    let flags = match mode {
        1 => (c.lw(OPTION_FLAGS) & mask) | 0x20_0000,
        2 => (c.lw(OPTION_FLAGS) & mask) | 0x10_0000,
        _ => c.lw(OPTION_FLAGS) & mask,
    };
    c.sw(OPTION_FLAGS, flags);

    let mut v = c.lw(OPTION_FLAGS);
    v &= 0xffff_ffff_fe3f_ffff;
    v &= 0xffff_ffff_fff7_ffff;
    v &= 0xffff_ffff_dfff_ffff;
    v &= 0xffff_ffff_e1ff_ffff;
    v |= 0x1200_0000;
    c.sw(OPTION_FLAGS, v);
    c.sb(OPTION_FLAGS.wrapping_add(6), 0);
    c.sb(OPTION_FLAGS.wrapping_add(5), 0);
    let _ = notify_profile(c)?;
    Ok(())
}

// --- BEOptionInt_SetHUDDefaults (0x14f600). ---------------------------------------------------

/// `BEOptionInt_SetHUDDefaults(self)` (0x14f600): clear bits 30/31 of `0x535610`, then notify
/// the profile. Leaves the notify call's `v0`.
pub fn be_option_int_set_hud_defaults(c: &mut Cpu) -> R<()> {
    let flags = c.lw(OPTION_FLAGS) & 0x3fff_ffff;
    c.sw(OPTION_FLAGS, flags);
    let _ = notify_profile(c)?;
    Ok(())
}

// --- BEOptionInt_ResetSingleton (0x14f648). ----------------------------------------------------

/// `BEOptionInt_ResetSingleton()` (0x14f648): run the profile notify virtual call through
/// `gp - 0x1ee4`. Leaves its whole `v0`.
pub fn beoption_int_reset_singleton(c: &mut Cpu) -> R<()> {
    let _ = notify_profile(c)?;
    Ok(())
}

// --- BEOptionInt_GetQuickMessage (0x14f6a8). ---------------------------------------------------

/// `char* BEOptionInt_GetQuickMessage(self, index)` (0x14f6a8): the quick-message string at
/// `0x535617 + (index << 6)` when `strlen` is nonzero, otherwise null. The index uses the low
/// 32 bits of the whole incoming lane.
pub fn be_option_int_get_quick_message(c: &mut Cpu, index: u64) -> R<u64> {
    let ptr = QUICK_MESSAGES.wrapping_add((index as u32) << QUICK_MESSAGE_SHIFT);
    let len = call_full(c, STRLEN, [sx(ptr), 0, 0, 0, 0, 0, 0, 0])?;
    if len == 0 {
        Ok(0)
    } else {
        Ok(sx(ptr))
    }
}

// --- BEOptionInt_GetQuickMessageKey (0x14f678). -----------------------------------------------

/// The game's string hash (`StrHash` 0x00317670, `GetHashValue32`): an ELF hash over signed
/// chars that folds the top nibble back in at bit 5 (`>> 23`, where the textbook hash uses
/// `>> 24`), over `s` up to its first NUL.
pub(crate) fn str_hash(s: &[u8]) -> u32 {
    s.iter().take_while(|&&b| b != 0).fold(0u32, |h, &b| {
        let h = (h << 4).wrapping_add(b as i8 as i32 as u32);
        let top = h & 0xf000_0000;
        if top != 0 {
            h ^ (top >> 23) ^ top
        } else {
            h
        }
    })
}

/// `"kT_206QuickMessage%d"`: the format at `0x0045a6c0` (read-only data).
const QUICK_KEY_PREFIX: &str = "kT_206QuickMessage";

/// `int BEOptionInt_GetQuickMessageKey(self, index)` (0x14f678): the string hash of
/// `"kT_206QuickMessage<index>"` (`index` is the low word of the incoming lane, as `%d`).
pub fn be_option_int_get_quick_message_key(index: u64) -> u32 {
    str_hash(format!("{QUICK_KEY_PREFIX}{}", index as u32 as i32).as_bytes())
}

// --- BEOptionInt_ResetQuickMessage (0x14f6e8). ------------------------------------------------

/// `BEOptionInt_ResetQuickMessage(self, index)` (0x14f6e8): look up the quick-message hash for
/// `(self, index)` through `BEOptionInt_GetQuickMessageKey`, let the option object's table slot
/// (`delta` at `+0x20`, function at `+0x24`, `this = object + delta`) produce the text for the
/// hash, then copy it into `0x535617 + (index << 6)` through `0x3dcb20`. Leaves the final call's
/// whole `v0`.
pub fn be_option_int_reset_quick_message(c: &mut Cpu, self_full: u64, index_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(WORLD_GP)) as u32;
    let obj = c.lw(world.wrapping_add(WORLD_OPTION_OBJ)) as u32;
    let table = c.lw(obj.wrapping_add(OPTION_OBJECT_TABLE)) as u32;
    let delta = c.lh(table.wrapping_add(TABLE_QUICK_DELTA)) as u32;
    let this = sx(obj.wrapping_add(delta));

    let hash = call_full(
        c,
        BEO_GET_QUICK_MESSAGE_KEY,
        [self_full, index_full, 0, 0, 0, 0, 0, 0],
    )?;
    let target = c.lw(table.wrapping_add(TABLE_QUICK_FN)) as u32;
    let text = call_full(c, target, [this, hash, 0, 0, 0, 0, 0, 0])?;
    let dest = sx(QUICK_MESSAGES.wrapping_add((index_full as u32) << QUICK_MESSAGE_SHIFT));
    let _ = call_full(c, BEO_SET_QUICK_MESSAGE, [dest, text, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- BEOptionInt_ResetQuickMessages (0x14f758). ------------------------------------------------

/// `BEOptionInt_ResetQuickMessages(self)` (0x14f758): reset quick messages 0 through 9.
/// Returns the old loop's final false comparison (`0`).
pub fn be_option_int_reset_quick_messages(c: &mut Cpu, self_full: u64) -> R<u32> {
    let mut i: u32 = 0;
    loop {
        let _ = call_full(
            c,
            BEO_RESET_QUICK_MESSAGE,
            [self_full, sx(i), 0, 0, 0, 0, 0, 0],
        )?;
        i = i.wrapping_add(1);
        let more = (sx(i) as i64) < (QUICK_MESSAGE_COUNT as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, RESET_QUICK_LOOP);
        }
    }
    Ok(0)
}

// --- BEOptionInt_GetPlayerHandicap (0x14f7a8). -------------------------------------------------

/// `int BEOptionInt_GetPlayerHandicap(int i)` (0x14f7a8): the maximum handicap minus the
/// `HeadStartSecs` word at `0x5308b8 + (i * 12) + 8`. The index is the low 32 bits of the
/// incoming lane; the subtraction is 32-bit and sign-extended by the adapter.
pub fn be_option_int_get_player_handicap(c: &mut Cpu, index: u64) -> R<u32> {
    let offset = (index as u32).wrapping_mul(RULES_RECORD_STRIDE);
    let entry = RULES_BASE.wrapping_add(offset);
    let handicap = c.lw(entry.wrapping_add(RULES_BRAGGING0_HEADSTART));
    let max = call_full(c, BEO_GET_MAX_HANDICAP, [0; 8])?;
    Ok((max as u32).wrapping_sub(handicap as u32))
}

// --- BEOptionInt_GetComputerHandicap (0x14f7e8). -----------------------------------------------

/// `int BEOptionInt_GetComputerHandicap(void)` (0x14f7e8): the maximum handicap minus the AI
/// head-start word at `0x5308d4`.
pub fn be_option_int_get_computer_handicap(c: &mut Cpu) -> R<u32> {
    let max = call_full(c, BEO_GET_MAX_HANDICAP, [0; 8])?;
    let configured = c.lw(RULES_AI_START_DELAY_WORD);
    Ok((max as u32).wrapping_sub(configured as u32))
}

// --- BEOptionInt_IsAnyHandicapSet (0x14f810). --------------------------------------------------

/// `bool BEOptionInt_IsAnyHandicapSet(int i)` (0x14f810): true when any of the three words in
/// the rules record `0x5308b8 + i * 12` or either shared word at `0x5308b8 + 0x18`/`+0x1c` is
/// nonzero.
pub fn be_option_int_is_any_handicap_set(c: &mut Cpu, index: u64) -> u32 {
    let offset = (index as u32).wrapping_mul(RULES_RECORD_STRIDE);
    let entry = RULES_BASE.wrapping_add(offset);
    if c.lw(entry) != 0 {
        return 1;
    }
    if c.lw(entry.wrapping_add(4)) != 0 {
        return 1;
    }
    if c.lw(entry.wrapping_add(8)) != 0 {
        return 1;
    }
    if c.lw(RULES_BASE.wrapping_add(RULES_MY_FLAGS)) != 0 {
        return 1;
    }
    if c.lw(RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART)) != 0 {
        return 1;
    }
    0
}

// --- BEOptionInt_GetMaxHandicap (0x14f870). ----------------------------------------------------

/// `int BEOptionInt_GetMaxHandicap(void)` (0x14f870): the signed maximum of the two records'
/// `HeadStartSecs` words (`+8`, `+0x14`) and the AI head-start word (`+0x1c`).
pub fn be_option_int_get_max_handicap(c: &mut Cpu) -> u32 {
    let mut max = c.lw(RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART)) as i64;
    let b0 = c.lw(RULES_BASE.wrapping_add(RULES_BRAGGING0_HEADSTART)) as i64;
    let b1 = c.lw(RULES_BASE.wrapping_add(RULES_BRAGGING1_HEADSTART)) as i64;
    if max < b0 {
        max = b0;
    }
    if max < b1 {
        max = b1;
    }
    max as u32
}

// --- BEOptionInt_SwapPlayerSettings (0x14f898). -----------------------------------------------

/// `void BEOptionInt_SwapPlayerSettings()` (0x14f898): swap the two 12-byte records at
/// `0x5308b8` and `0x5308c4`. Returns the original first record's first eight bytes (little
/// endian), which the old stack-temp `ldl`/`ldr` into `$v0` left behind.
pub fn be_option_int_swap_player_settings(c: &mut Cpu) -> u64 {
    let a0 = c.bus.read32(RULES_BASE);
    let a1 = c.bus.read32(RULES_BASE.wrapping_add(4));
    let a2 = c.bus.read32(RULES_BASE.wrapping_add(8));
    let b0 = c.bus.read32(RULES_BASE.wrapping_add(0x0c));
    let b1 = c.bus.read32(RULES_BASE.wrapping_add(0x10));
    let b2 = c.bus.read32(RULES_BASE.wrapping_add(0x14));
    c.bus.write32(RULES_BASE, b0);
    c.bus.write32(RULES_BASE.wrapping_add(4), b1);
    c.bus.write32(RULES_BASE.wrapping_add(8), b2);
    c.bus.write32(RULES_BASE.wrapping_add(0x0c), a0);
    c.bus.write32(RULES_BASE.wrapping_add(0x10), a1);
    c.bus.write32(RULES_BASE.wrapping_add(0x14), a2);
    (a0 as u64) | ((a1 as u64) << 32)
}

// --- BEOptionInt_DestroyInstance (0x15bd30). ---------------------------------------------------

/// `void BEOptionInt_DestroyInstance(void)` (0x15bd30): delete the option interface singleton at
/// `gp - 0x1ee4` and clear the global. Leaves the delete call's whole `v0`.
pub fn be_option_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(OPTION_GP);
    let instance = c.lw(slot);
    let _ = call_full(c, BUILTIN_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = (c.g[GP][0] as u32).wrapping_sub(OPTION_GP);
    c.sw(slot, 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn finish(c: &mut Cpu, ra: u64) {
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        finish(c, ra);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        finish(c, ra);
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        finish(c, ra);
    }
}

fn a_be_option_int_commit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_commit(c);
    c.g[V0][0] = v;
    finish(c, ra);
}

fn a_be_option_int_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_reset(c);
    c.g[V0][0] = v;
    finish(c, ra);
}

fn a_be_option_int_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let v = be_option_int_ctor(c, self_full);
    done_u64(c, ra, v);
}

fn a_be_option_int_set_sound_defaults(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_set_sound_defaults(c);
    done_void(c, ra, v);
}

fn a_be_option_int_set_game_defaults(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_set_game_defaults(c);
    done_void(c, ra, v);
}

fn a_be_option_int_set_hud_defaults(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_set_hud_defaults(c);
    done_void(c, ra, v);
}

fn a_beoption_int_reset_singleton(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = beoption_int_reset_singleton(c);
    done_void(c, ra, v);
}

fn a_be_option_int_get_quick_message_key(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_get_quick_message_key(arg64(c, 1));
    set_ret(c, v);
    finish(c, ra);
}

fn a_be_option_int_get_quick_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg64(c, 1);
    let v = be_option_int_get_quick_message(c, index);
    done_u64(c, ra, v);
}

fn a_be_option_int_reset_quick_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let index_full = arg64(c, 1);
    let v = be_option_int_reset_quick_message(c, self_full, index_full);
    done_void(c, ra, v);
}

fn a_be_option_int_reset_quick_messages(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let v = be_option_int_reset_quick_messages(c, self_full);
    done_u32(c, ra, v);
}

fn a_be_option_int_get_player_handicap(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg64(c, 0);
    let v = be_option_int_get_player_handicap(c, index);
    done_u32(c, ra, v);
}

fn a_be_option_int_get_computer_handicap(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_get_computer_handicap(c);
    done_u32(c, ra, v);
}

fn a_be_option_int_is_any_handicap_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg64(c, 0);
    let v = be_option_int_is_any_handicap_set(c, index);
    set_ret(c, v);
    finish(c, ra);
}

fn a_be_option_int_get_max_handicap(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_get_max_handicap(c);
    set_ret(c, v);
    finish(c, ra);
}

fn a_be_option_int_swap_player_settings(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_swap_player_settings(c);
    c.g[V0][0] = v;
    finish(c, ra);
}

fn a_be_option_int_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_option_int_destroy_instance(c);
    done_void(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_f2a8, a_be_option_int_commit, "BEOptionInt_Commit"),
    (0x0014_f360, a_be_option_int_reset, "BEOptionInt_Reset"),
    (0x0014_f418, a_be_option_int_ctor, "BEOptionInt_ctor"),
    (
        0x0014_f458,
        a_be_option_int_set_sound_defaults,
        "BEOptionInt_SetSoundDefaults",
    ),
    (
        0x0014_f4f8,
        a_be_option_int_set_game_defaults,
        "BEOptionInt_SetGameDefaults",
    ),
    (
        0x0014_f600,
        a_be_option_int_set_hud_defaults,
        "BEOptionInt_SetHUDDefaults",
    ),
    (
        0x0014_f648,
        a_beoption_int_reset_singleton,
        "BEOptionInt_ResetSingleton",
    ),
    (
        0x0014_f678,
        a_be_option_int_get_quick_message_key,
        "BEOptionInt_GetQuickMessageKey",
    ),
    (
        0x0014_f6a8,
        a_be_option_int_get_quick_message,
        "BEOptionInt_GetQuickMessage",
    ),
    (
        0x0014_f6e8,
        a_be_option_int_reset_quick_message,
        "BEOptionInt_ResetQuickMessage",
    ),
    (
        0x0014_f758,
        a_be_option_int_reset_quick_messages,
        "BEOptionInt_ResetQuickMessages",
    ),
    (
        0x0014_f7a8,
        a_be_option_int_get_player_handicap,
        "BEOptionInt_GetPlayerHandicap",
    ),
    (
        0x0014_f7e8,
        a_be_option_int_get_computer_handicap,
        "BEOptionInt_GetComputerHandicap",
    ),
    (
        0x0014_f810,
        a_be_option_int_is_any_handicap_set,
        "BEOptionInt_IsAnyHandicapSet",
    ),
    (
        0x0014_f870,
        a_be_option_int_get_max_handicap,
        "BEOptionInt_GetMaxHandicap",
    ),
    (
        0x0014_f898,
        a_be_option_int_swap_player_settings,
        "BEOptionInt_SwapPlayerSettings",
    ),
    (
        0x0015_bd30,
        a_be_option_int_destroy_instance,
        "BEOptionInt_DestroyInstance",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintoption`).
    const GATE: u32 = DATA + 0x3120;
    const MAGIC: u32 = 0x5e23_0013;

    /// Private fixture range: DATA + 0xb80000 .. DATA + 0xbc0000.
    const F: u32 = DATA + 0xb8_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_648: u32 = CFG + 0x00;
    const CFG_600: u32 = CFG + 0x08;
    const CFG_4F8: u32 = CFG + 0x10;
    const CFG_458: u32 = CFG + 0x18;
    const CFG_QKEY: u32 = CFG + 0x20;
    const CFG_6E8: u32 = CFG + 0x28;
    const CFG_STRLEN: u32 = CFG + 0x30;
    const CFG_DCB: u32 = CFG + 0x38;
    const CFG_MAX: u32 = CFG + 0x40;
    const CFG_DELETE: u32 = CFG + 0x48;
    const CFG_UNWIND: u32 = CFG + 0x50;

    const OPT: u32 = F + 0x2000;
    const APPLY_OBJ: u32 = F + 0x2100;
    const WORLD: u32 = F + 0x2300;
    const SUB: u32 = F + 0x2400;
    const OBJ: u32 = F + 0x2500;
    const TABLE: u32 = F + 0x2600;

    /// Real address whose fake stands in for the profile notify/apply virtual slot.
    const APPLY_ADDR: u32 = 0x0014_f648;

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

    fn fake_answer(c: &mut Cpu, bit: u32, cfg: u32) {
        if c.bus.read32(CFG_UNWIND) & (1 << bit) != 0 {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000 | (bit << 4);
            return;
        }
        c.g[V0][0] = c.bus.read64(cfg);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_648(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_648), ssx3_ee::s01::f_0014f648__generated);
        }
        fake_answer(c, 0, CFG_648);
    }

    fn fake_600(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_600), ssx3_ee::s01::f_0014f600__generated);
        }
        fake_answer(c, 1, CFG_600);
    }

    fn fake_4f8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_4f8), ssx3_ee::s01::f_0014f4f8__generated);
        }
        fake_answer(c, 2, CFG_4F8);
    }

    fn fake_458(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_458), ssx3_ee::s01::f_0014f458__generated);
        }
        fake_answer(c, 3, CFG_458);
    }

    fn fake_678(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_678), ssx3_ee::s01::f_0014f678__generated);
        }
        fake_answer(c, 4, CFG_QKEY);
    }

    fn fake_6e8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_6e8), ssx3_ee::s01::f_0014f6e8__generated);
        }
        fake_answer(c, 5, CFG_6E8);
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        fake_answer(c, 6, CFG_STRLEN);
    }

    fn fake_dcb(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_dcb), ssx3_ee::s14::f_003dcb20__generated);
        }
        fake_answer(c, 7, CFG_DCB);
    }

    fn fake_870(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_870), ssx3_ee::s01::f_0014f870__generated);
        }
        fake_answer(c, 8, CFG_MAX);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        fake_answer(c, 9, CFG_DELETE);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F648),
                fake_648,
                prev_cell(fake_648),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F600),
                fake_600,
                prev_cell(fake_600),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F4F8),
                fake_4f8,
                prev_cell(fake_4f8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F458),
                fake_458,
                prev_cell(fake_458),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F678),
                fake_678,
                prev_cell(fake_678),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F6E8),
                fake_6e8,
                prev_cell(fake_6e8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DCB20),
                fake_dcb,
                prev_cell(fake_dcb),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F870),
                fake_870,
                prev_cell(fake_870),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
    }

    /// `sprintf` and `StrHash` of the old `GetQuickMessageKey`, folded: their real bodies run
    /// unrecorded (the typed side formats and hashes in Rust). Active only while `GATE + 4`
    /// holds the magic.
    fn fold_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated);
    }

    fn fold_str_hash(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_str_hash),
                ssx3_ee::s10::f_00317670__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s10::f_00317670__generated);
    }

    fn install_folds() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fold_sprintf,
                prev_cell(fold_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fold_str_hash,
                prev_cell(fold_str_hash),
            );
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, with_fakes: bool) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        if with_fakes {
            arm(c);
        } else {
            put32(c, GATE, 0);
        }
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn setup_option(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP.wrapping_sub(OPTION_GP), OPT);
        put32(c, OPT.wrapping_add(OPT_OBJ_OFFSET), APPLY_OBJ);
        let delta: i16 = match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        };
        put16(c, APPLY_OBJ.wrapping_add(APPLY_DELTA), delta as u16);
        put32(c, APPLY_OBJ.wrapping_add(APPLY_FN), APPLY_ADDR);
    }

    // --- BEOptionInt_Commit. -------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: the
    // fixed 20-iteration aligned copy loop plus the 8-byte tail; the old tail load leaves the
    // source+0x280 qword in v0 (checked through RESULT). Source and destination are both seeded
    // well past the 0x288 bytes copied.

    pair!(
        old_commit,
        new_commit,
        ssx3_ee::s01::f_0014f2a8__generated,
        a_be_option_int_commit
    );

    #[test]
    fn be_option_int_commit_boundary() {
        fakes::boundary_mapped(
            old_commit,
            new_commit,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f2a8, false);
                for i in 0..0x51u32 {
                    put64(c, OPTION_LIVE.wrapping_add(8 * i), full64(&mut r));
                    put64(c, OPTION_COMMITTED.wrapping_add(8 * i), full64(&mut r));
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEOptionInt_Reset. --------------------------------------------------------------------
    // Leaf. Branches: the fixed aligned copy loop plus the 8-byte tail; the committed block is
    // copied over the live block and the loaded tail qword is left in v0.

    pair!(
        old_reset,
        new_reset,
        ssx3_ee::s01::f_0014f360__generated,
        a_be_option_int_reset
    );

    #[test]
    fn be_option_int_reset_boundary() {
        fakes::boundary_mapped(
            old_reset,
            new_reset,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f360, false);
                for i in 0..0x51u32 {
                    put64(c, OPTION_LIVE.wrapping_add(8 * i), full64(&mut r));
                    put64(c, OPTION_COMMITTED.wrapping_add(8 * i), full64(&mut r));
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEOptionInt_ctor. ---------------------------------------------------------------------
    // Branches: four sequential calls in order ResetSingleton, SetHUDDefaults, SetGameDefaults,
    // SetSoundDefaults with the whole incoming self forwarded to each (including high half
    // garbage) and the last call's whole v0 returned; callee-unwind early return at each stage
    // (the selected fake sets pc away from the caller's return address).

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s01::f_0014f418__generated,
        a_be_option_int_ctor
    );

    #[test]
    fn be_option_int_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f418, true);
            put64(c, CFG_648, full64(&mut r) | 1);
            put64(c, CFG_600, full64(&mut r) | 1);
            put64(c, CFG_4F8, full64(&mut r) | 1);
            put64(c, CFG_458, full64(&mut r) | 1);
            if seed % 4 == 3 {
                let stage = (seed / 4) % 4;
                put32(c, CFG_UNWIND, 1 << stage);
            }
            let self_full = (OPT as u64)
                | if seed % 2 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
            c.g[A0][0] = self_full;
        });
    }

    // --- BEOptionInt_SetSoundDefaults. ---------------------------------------------------------
    // Branches: the fixed sound-bit clear/set masks on both 0x535610 and 0x535614 (seeded random,
    // including negative top-bit words), the virtual profile notify call with signed deltas
    // (0, +-, 0x7ffc, i16::MIN, random) and its whole v0, and an unwind early return.

    pair!(
        old_sound,
        new_sound,
        ssx3_ee::s01::f_0014f458__generated,
        a_be_option_int_set_sound_defaults
    );

    #[test]
    fn be_option_int_set_sound_defaults_boundary() {
        fakes::boundary(old_sound, new_sound, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f458, true);
            put64(c, CFG_648, full64(&mut r) | 1);
            setup_option(c, &mut r, seed);
            put32(c, OPTION_FLAGS, r.next_u32());
            put32(c, OPTION_FLAGS2, r.next_u32());
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, 1);
            }
        });
    }

    // --- BEOptionInt_SetGameDefaults. ---------------------------------------------------------
    // Branches: mode value 1 (bit 21 set), 2 (bit 20 set), < 2 (0, -1, 0x80000000: clear), > 2
    // (3, 0x7fffffff: clear); the fixed tail mask and 0x12000000 store; the zero bytes at
    // 0x535615/0x535616 with the neighbouring bytes preserved; the profile notify v0; unwind.

    pair!(
        old_game,
        new_game,
        ssx3_ee::s01::f_0014f4f8__generated,
        a_be_option_int_set_game_defaults
    );

    #[test]
    fn be_option_int_set_game_defaults_boundary() {
        fakes::boundary(old_game, new_game, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f4f8, true);
            put64(c, CFG_648, full64(&mut r) | 1);
            setup_option(c, &mut r, seed);
            put32(c, GAME_GP.wrapping_sub(WORLD_GP), WORLD);
            put32(c, WORLD.wrapping_add(0x9c), SUB);
            let modes = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 4];
            put32(
                c,
                SUB.wrapping_add(0x24),
                modes[(seed as usize) % modes.len()],
            );
            put32(c, OPTION_FLAGS, r.next_u32());
            put32(c, OPTION_FLAGS2, r.next_u32() | 0x00ff_ff00);
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, 1);
            }
        });
    }

    // --- BEOptionInt_SetHUDDefaults. ----------------------------------------------------------
    // Branches: clear bits 30/31 of the seeded 0x535610 word, the profile notify virtual call
    // with signed deltas and whole v0, and an unwind early return.

    pair!(
        old_hud,
        new_hud,
        ssx3_ee::s01::f_0014f600__generated,
        a_be_option_int_set_hud_defaults
    );

    #[test]
    fn be_option_int_set_hud_defaults_boundary() {
        fakes::boundary(old_hud, new_hud, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f600, true);
            put64(c, CFG_648, full64(&mut r) | 1);
            setup_option(c, &mut r, seed);
            put32(c, OPTION_FLAGS, r.next_u32());
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, 1);
            }
        });
    }

    // --- BEOptionInt_ResetSingleton. ----------------------------------------------------------
    // Branches: the profile notify virtual call through gp-0x1ee4 with signed deltas (0, +-,
    // 0x7ffc, i16::MIN, random), whole v0 return, and an unwind early return.

    pair!(
        old_reset_singleton,
        new_reset_singleton,
        ssx3_ee::s01::f_0014f648__generated,
        a_beoption_int_reset_singleton
    );

    #[test]
    fn beoption_int_reset_singleton_boundary() {
        fakes::boundary(old_reset_singleton, new_reset_singleton, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f648, true);
            put64(c, CFG_648, full64(&mut r) | 1);
            setup_option(c, &mut r, seed);
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, 1);
            }
        });
    }

    // --- BEOptionInt_GetQuickMessageKey. ------------------------------------------------------
    // The old body's `sprintf` and `StrHash` run for real, folded (unrecorded); the typed side
    // formats and hashes in Rust, so no guest call is compared. Branches: the index low word
    // zero, one, multi-digit, negative (`%d` of the low word, `-` sign), the INT_MIN and INT_MAX
    // extremes and random words, high-half garbage on the incoming lane.

    pair!(
        old_get_quick_message_key,
        new_get_quick_message_key,
        ssx3_ee::s01::f_0014f678__generated,
        a_be_option_int_get_quick_message_key
    );

    #[test]
    fn be_option_int_get_quick_message_key_boundary() {
        fakes::boundary_mapped(
            old_get_quick_message_key,
            new_get_quick_message_key,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f678, false);
                // The real `sprintf` (folded on the old side) reads libc state: the reent
                // behind `_impure_ptr`, its locale name and `MB_CUR_MAX`. The typed side's
                // owned printf reads the same words.
                crate::difftest::elf_image(c);
                install_folds();
                c.bus.write32(GATE + 4, MAGIC);
                for (i, b) in b"kT_206QuickMessage%d\0".iter().enumerate() {
                    c.bus.write8(0x0045_a6c0 + i as u32, *b);
                }
                let idx = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    5 => 12345,
                    _ => r.next_u32(),
                };
                let lane = (idx as u64)
                    | if seed % 3 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // --- BEOptionInt_GetQuickMessage. ---------------------------------------------------------
    // Branches: strlen returns zero (null result) versus nonzero (including a high-half-only
    // nonzero value so the whole 64-bit compare matters); index low-word shift and high-half
    // garbage on the incoming index lane; pointer sign-extension when the computed pointer has
    // bit 31 set; strlen-unwind early return.

    pair!(
        old_get_quick_message,
        new_get_quick_message,
        ssx3_ee::s01::f_0014f6a8__generated,
        a_be_option_int_get_quick_message
    );

    #[test]
    fn be_option_int_get_quick_message_boundary() {
        fakes::boundary(
            old_get_quick_message,
            new_get_quick_message,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f6a8, true);
                let len = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => full64(&mut r) | 1,
                };
                put64(c, CFG_STRLEN, len);
                let idx = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 3,
                    3 => 0x0200_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let idx_full = (idx as u64)
                    | if seed % 2 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        full64(&mut r) & 0xffff_ffff_0000_0000
                    };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = idx_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                if seed % 8 == 7 {
                    put32(c, CFG_UNWIND, 1 << 6);
                }
            },
        );
    }

    // --- BEOptionInt_ResetQuickMessage. -------------------------------------------------------
    // Branches: the three sequential calls (GetQuickMessageKey with whole self/index lanes, the
    // table virtual slot with whole hash, 0x3dcb20 with sign-extended destination and whole text)
    // with signed deltas (0, +-, 0x7ffc, i16::MIN, random); high-half index/self; destination
    // sign-extension; unwind early return at each of the three call sites.

    pair!(
        old_reset_quick_message,
        new_reset_quick_message,
        ssx3_ee::s01::f_0014f6e8__generated,
        a_be_option_int_reset_quick_message
    );

    #[test]
    fn be_option_int_reset_quick_message_boundary() {
        fakes::boundary(
            old_reset_quick_message,
            new_reset_quick_message,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f6e8, true);
                put64(c, CFG_QKEY, full64(&mut r) | 1);
                put64(c, CFG_648, full64(&mut r) | 1);
                put64(c, CFG_DCB, full64(&mut r) | 1);
                put32(c, GAME_GP.wrapping_sub(WORLD_GP), WORLD);
                put32(c, WORLD.wrapping_add(WORLD_OPTION_OBJ), OBJ);
                put32(c, OBJ.wrapping_add(OPTION_OBJECT_TABLE), TABLE);
                let delta: i16 = match seed % 6 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, TABLE.wrapping_add(TABLE_QUICK_DELTA), delta as u16);
                put32(c, TABLE.wrapping_add(TABLE_QUICK_FN), APPLY_ADDR);
                let index_full = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 9,
                    3 => 0x0200_0000,
                    4 => 0xdead_beef_0000_0000,
                    _ => full64(&mut r),
                };
                let self_full = (OPT as u64)
                    | if seed % 3 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
                c.g[A0][0] = self_full;
                c.g[A1][0] = index_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                match seed % 11 {
                    8 => put32(c, CFG_UNWIND, 1 << 7),
                    9 => put32(c, CFG_UNWIND, 1 << 0),
                    10 => put32(c, CFG_UNWIND, 1 << 4),
                    _ => {}
                }
            },
        );
    }

    // --- BEOptionInt_ResetQuickMessages. ------------------------------------------------------
    // Branches: the fixed ten-iteration loop with indices 0..9 sign-extended in a1 and the whole
    // incoming self forwarded in a0; final v0 is 0; unwind early return from a loop call.

    pair!(
        old_reset_quick_messages,
        new_reset_quick_messages,
        ssx3_ee::s01::f_0014f758__generated,
        a_be_option_int_reset_quick_messages
    );

    #[test]
    fn be_option_int_reset_quick_messages_boundary() {
        fakes::boundary(
            old_reset_quick_messages,
            new_reset_quick_messages,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f758, true);
                put64(c, CFG_6E8, full64(&mut r) | 1);
                let self_full = (OPT as u64)
                    | if seed % 2 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
                c.g[A0][0] = self_full;
                if seed % 13 == 12 {
                    put32(c, CFG_UNWIND, 1 << 5);
                }
            },
        );
    }

    // --- BEOptionInt_GetPlayerHandicap. -------------------------------------------------------
    // Branches: index low-word * 12 address arithmetic (0..3, negative wrap, random) with
    // high-half index garbage; seeded record `+8` words; the GetMaxHandicap call answer with
    // nonzero high half; 32-bit subtraction sign-extension; unwind early return.

    pair!(
        old_get_player_handicap,
        new_get_player_handicap,
        ssx3_ee::s01::f_0014f7a8__generated,
        a_be_option_int_get_player_handicap
    );

    #[test]
    fn be_option_int_get_player_handicap_boundary() {
        fakes::boundary(
            old_get_player_handicap,
            new_get_player_handicap,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f7a8, true);
                put64(c, CFG_MAX, full64(&mut r) | 1);
                for k in 0..4u32 {
                    let e = RULES_BASE.wrapping_add(k * RULES_RECORD_STRIDE);
                    put32(c, e, r.next_u32());
                    put32(c, e.wrapping_add(4), r.next_u32());
                    put32(c, e.wrapping_add(8), r.next_u32());
                }
                let idx = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_fff8,
                    _ => r.next_u32(),
                };
                let idx_full = (idx as u64)
                    | if seed % 3 == 0 {
                        full64(&mut r) & 0xffff_ffff_0000_0000
                    } else {
                        0
                    };
                c.g[A0][0] = idx_full;
                if seed % 9 == 8 {
                    put32(c, CFG_UNWIND, 1 << 8);
                }
            },
        );
    }

    // --- BEOptionInt_GetComputerHandicap. -----------------------------------------------------
    // Branches: the GetMaxHandicap answer (nonzero high half) minus the seeded configured word at
    // 0x5308d4 with 32-bit sign-extended result; unwind early return.

    pair!(
        old_get_computer_handicap,
        new_get_computer_handicap,
        ssx3_ee::s01::f_0014f7e8__generated,
        a_be_option_int_get_computer_handicap
    );

    #[test]
    fn be_option_int_get_computer_handicap_boundary() {
        fakes::boundary(
            old_get_computer_handicap,
            new_get_computer_handicap,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f7e8, true);
                put64(c, CFG_MAX, full64(&mut r) | 1);
                put32(c, RULES_AI_START_DELAY_WORD, r.next_u32());
                if seed % 7 == 6 {
                    put32(c, CFG_UNWIND, 1 << 8);
                }
            },
        );
    }

    // --- BEOptionInt_IsAnyHandicapSet. --------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skipped ranges). Branches: each of the three entry
    // words set first (other entries stay nonzero to catch a wrong record), and each of the two
    // shared words at 0x5308d0/0x5308d4 set, plus all-zero returning 0; index low-word * 12 with
    // high-half index garbage.

    pair!(
        old_is_any_handicap_set,
        new_is_any_handicap_set,
        ssx3_ee::s01::f_0014f810__generated,
        a_be_option_int_is_any_handicap_set
    );

    #[test]
    fn be_option_int_is_any_handicap_set_boundary() {
        fakes::boundary_mapped(
            old_is_any_handicap_set,
            new_is_any_handicap_set,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f810, false);
                let branch = seed % 6;
                for k in 0..4u32 {
                    let e = RULES_BASE.wrapping_add(k * RULES_RECORD_STRIDE);
                    put32(c, e, r.next_u32() | 1);
                    put32(c, e.wrapping_add(4), r.next_u32() | 1);
                    put32(c, e.wrapping_add(8), r.next_u32() | 1);
                }
                let idx = (seed / 6) % 4;
                let e = RULES_BASE.wrapping_add(idx * RULES_RECORD_STRIDE);
                match branch {
                    0 => {
                        put32(c, e, r.next_u32() | 1);
                    }
                    1 => {
                        put32(c, e, 0);
                        put32(c, e.wrapping_add(4), r.next_u32() | 1);
                    }
                    2 => {
                        put32(c, e, 0);
                        put32(c, e.wrapping_add(4), 0);
                        put32(c, e.wrapping_add(8), r.next_u32() | 1);
                    }
                    3 => {
                        put32(c, e, 0);
                        put32(c, e.wrapping_add(4), 0);
                        put32(c, e.wrapping_add(8), 0);
                        put32(c, RULES_BASE.wrapping_add(RULES_MY_FLAGS), r.next_u32() | 1);
                        put32(c, RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART), 0);
                    }
                    4 => {
                        put32(c, e, 0);
                        put32(c, e.wrapping_add(4), 0);
                        put32(c, e.wrapping_add(8), 0);
                        put32(c, RULES_BASE.wrapping_add(RULES_MY_FLAGS), 0);
                        put32(
                            c,
                            RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART),
                            r.next_u32() | 1,
                        );
                    }
                    _ => {
                        put32(c, e, 0);
                        put32(c, e.wrapping_add(4), 0);
                        put32(c, e.wrapping_add(8), 0);
                        put32(c, RULES_BASE.wrapping_add(RULES_MY_FLAGS), 0);
                        put32(c, RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART), 0);
                    }
                }
                let idx_full = (idx as u64)
                    | if seed % 2 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
                c.g[A0][0] = idx_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEOptionInt_GetMaxHandicap. ----------------------------------------------------------
    // Leaf. Branches: both max comparisons false, first true/second false, first false/second
    // true, both true, equal values, and signed extremes; sign-extended 32-bit results.

    pair!(
        old_get_max_handicap,
        new_get_max_handicap,
        ssx3_ee::s01::f_0014f870__generated,
        a_be_option_int_get_max_handicap
    );

    #[test]
    fn be_option_int_get_max_handicap_boundary() {
        fakes::boundary_mapped(
            old_get_max_handicap,
            new_get_max_handicap,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f870, false);
                let (ai, b0, b1): (i32, i32, i32) = match seed % 8 {
                    0 => (0, 0, 0),
                    1 => (-3, 2, 1),
                    2 => (2, -3, 4),
                    3 => (-5, -1, -2),
                    4 => (5, 4, 3),
                    5 => (1, 1, 1),
                    6 => (i32::MIN, 1, i32::MAX),
                    _ => (
                        r.next_u32() as i32,
                        r.next_u32() as i32,
                        r.next_u32() as i32,
                    ),
                };
                put32(c, RULES_BASE.wrapping_add(RULES_MY_AI_HEADSTART), ai as u32);
                put32(
                    c,
                    RULES_BASE.wrapping_add(RULES_BRAGGING0_HEADSTART),
                    b0 as u32,
                );
                put32(
                    c,
                    RULES_BASE.wrapping_add(RULES_BRAGGING1_HEADSTART),
                    b1 as u32,
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEOptionInt_SwapPlayerSettings. -----------------------------------------------------
    // Leaf. No branches: swaps the two 12-byte records at 0x5308b8/0x5308c4 through six word loads
    // and six word stores, preserving the two neighbouring words and leaving the original first
    // record's first eight bytes in v0.

    pair!(
        old_swap,
        new_swap,
        ssx3_ee::s01::f_0014f898__generated,
        a_be_option_int_swap_player_settings
    );

    #[test]
    fn be_option_int_swap_player_settings_boundary() {
        fakes::boundary_mapped(
            old_swap,
            new_swap,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_f898, false);
                for i in 0..8u32 {
                    put32(c, RULES_BASE.wrapping_add(4 * i), r.next_u32());
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEOptionInt_DestroyInstance. --------------------------------------------------------
    // Branches: singleton pointer zero, a fixture pointer, a negative sign-extended word, -1 and
    // random (whole 64-bit lane forwarded to delete); global cleared after a normal delete; the
    // delete answer left in v0; unwind early return leaving the global intact.

    pair!(
        old_destroy_instance,
        new_destroy_instance,
        ssx3_ee::s01::f_0015bd30__generated,
        a_be_option_int_destroy_instance
    );

    #[test]
    fn be_option_int_destroy_instance_boundary() {
        fakes::boundary(
            old_destroy_instance,
            new_destroy_instance,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_bd30, true);
                put64(c, CFG_DELETE, full64(&mut r) | 1);
                let word = match seed % 5 {
                    0 => 0u32,
                    1 => OPT,
                    2 => 0x8000_1234,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP.wrapping_sub(OPTION_GP), word);
                if seed % 7 == 6 {
                    put32(c, CFG_UNWIND, 1 << 9);
                }
            },
        );
    }
}

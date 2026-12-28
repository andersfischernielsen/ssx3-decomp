//! `gamemode_4` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamemode-4`): the race handler's line-up build and apply, the race-finish
//! callback, `cGameModeMan::restorePreviousHeat` and the manager's replay-frame write/read.
//!
//! The game-mode manager and the race handler are typed objects (`ssx3_game_base::gamemode`,
//! `docs/plans/typed-state.md`), read and changed through their address-keyed helpers; the
//! handler table (`0x536668`), the standings and rank tables (`0x536640`/`0x536708`/`0x536730`)
//! and the handler, stream and world objects stay in guest RAM at their original layouts and are
//! reached through the named offsets below. The replay-frame passes hand pointers into the
//! manager to the frame's virtual write/read (escape G-a): each transfer runs with those bytes
//! written back (`peek_span`) or lent (`lend_span`). Calls into code that is still register-level
//! go through `call_full` by address with whole 64-bit argument lanes (same-unit calls included,
//! so the call logs match the generated bodies').
//!
//! This unit also holds the manager's per-rider word store by computed offset
//! ([`set_gm_rider_word`]) and the raw-word fallbacks ([`raw_word`],
//! [`set_raw_word`]) that `gamemode_5`..`gamemode_7` share: an index inside the table is the
//! typed field, one past it (a state the game never reaches) is the old raw access, with any
//! typed object at those bytes written back or lent for it.
//!
//! `GMHandler1_PickOpponents` (0x0023a4f0) keeps its ten-word `arr` in a `with_stack` scratch
//! frame of the old frame's size lent to the installed native `GameRand_Shuffle` and read back
//! (the same shape as the other handlers' opponent picks in `gamemode_7`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and the incidental `v0` of void paths
//! (the adapters leave the last callee result untouched, except
//! `OVScreenYNDialog_CopyDefaultChoice`, whose loaded word stays live in `v0` and is returned by
//! its adapter). Floats: none. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{
    RIDERS, read_game_mode_man, read_race_handler, with_game_mode_man, with_race_handler,
};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::replay::replay_state;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET: u32 = 0x0014_dc80;
const BE_IFACE: u32 = 0x0014_dd58;
const HUMAN_RIDER: u32 = 0x0014_6e98;
const RIDER_CHAR: u32 = 0x0014_7398;
const RIDER_ALT_CHAR: u32 = 0x0014_7410;
const MODE_LEVEL: u32 = 0x0014_4bc0;
const SCORE_SUBMIT: u32 = 0x0015_4ab8;
const PROFILE_INDEX: u32 = 0x0014_a0e0;
const CHAR_ID: u32 = 0x0014_a080;
const PROFILE_CHAR: u32 = 0x0015_77e0;
const PROFILE_USE: u32 = 0x0015_a2e0;
const PROFILE_SET: u32 = 0x0015_9cd0;
const RACE_TIME_SUBMIT: u32 = 0x0015_4ee8;
const RACE_RIVAL: u32 = 0x0014_5750;
const GAME_RAND_NEXT: u32 = 0x0023_7cd8;
const GAME_RAND_SHUFFLE: u32 = 0x0023_c770;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x480`: the `cGameModeMan*` singleton pointer.
const GP_MODE_MAN: i32 = -0x480;
/// `gp - 0x848`: the world singleton pointer.
const GP_WORLD: i32 = -0x848;
/// The game-mode manager handler table `D_00536668` (ten pointers).
const HANDLER_TABLE: u32 = 0x0053_6668;
/// The standings table `D_00536640`, the char-rank table `D_00536708` and the rank/time table
/// `D_00536730` (each 0x28 bytes).
const STANDINGS_TABLE: u32 = 0x0053_6640;
const CHAR_RANK_TABLE: u32 = 0x0053_6708;
const RANKING_TABLE: u32 = 0x0053_6730;

/// `cGameModeMan` fields (`D_004A2C70`).
#[cfg(test)]
const GM_MODE: u32 = 0x00;
const GM_HANDLER: u32 = 0x04;
const GM_TYPE: u32 = 0x08;
const GM_COUNT: u32 = 0x10;
const GM_F14: u32 = 0x14;
const GM_AI_CHARS: u32 = 0x18;
const GM_CHEAT_CHARS: u32 = 0x40;
const GM_F68: u32 = 0x68;
const GM_F6C: u32 = 0x6c;
const GM_ROUND: u32 = 0x70;
const GM_DEADLINE: u32 = 0x78;
const GM_F7C: u32 = 0x7c;
const GM_F80: u32 = 0x80;
const GM_F84: u32 = 0x84;
const GM_F88: u32 = 0x88;
const GM_F8C: u32 = 0x8c;
const GM_F90: u32 = 0x90;
const GM_F94: u32 = 0x94;
const GM_F98: u32 = 0x98;
const GM_F9C: u32 = 0x9c;

/// The world -> game chain.
const WORLD_GAME: u32 = 0x84;

/// The handler finish callback slot (`void(void*, int)`): signed halfword delta at `+0x40`,
/// method at `+0x44`.
const VT_FINISH_SLOT: u32 = 0x40;

/// Stream and handler state-pass v-table slots (`{ i16 delta; i16; u32 fn }`).
const STREAM_SAVE_DELTA: u32 = 0x08;
const STREAM_SAVE_FN: u32 = 0x0c;
const STREAM_LOAD_DELTA: u32 = 0x10;
const STREAM_LOAD_FN: u32 = 0x14;
const HANDLER_SAVE_DELTA: u32 = 0x50;
const HANDLER_SAVE_FN: u32 = 0x54;
const HANDLER_LOAD_DELTA: u32 = 0x58;
const HANDLER_LOAD_FN: u32 = 0x5c;

/// The race handler's line-up table (`mLineup`, `+0x10`): three rows of six words.
const RACE_LINEUP: u32 = 0x10;
const LINEUP_ROW: u32 = 0x18;
const LINEUP_ROWS: u32 = 3;

/// The character and rank table byte sizes.
const CHARS_BYTES: u64 = 0x28;
const RANK_BYTES: u64 = 0x28;

// --- Helpers. ----------------------------------------------------------------------------------

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn read_gp32(c: &mut Cpu, off: i32) -> u32 {
    let a = gp_at(c, off);
    rd32(c, a)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Words by computed offset (shared with `gamemode_5`..`gamemode_7`). -------------------------

/// The old raw `lw` of a word the game keeps inside a typed table but a computed index can carry
/// past it (a state the game never reaches): the typed object holding those bytes, if any, is
/// written back for the read.
pub(crate) fn raw_word(c: &mut Cpu, at: u32) -> u64 {
    c.peek_span(at, 4, |c| c.lw(at))
}

/// The old raw `sw` of [`raw_word`]'s kind of word: the typed object holding those bytes, if any,
/// is lent to the store and takes it.
pub(crate) fn set_raw_word(c: &mut Cpu, at: u32, v: u64) {
    c.lend_span(at, 4, |c| c.sw(at, v));
}

/// The two per-rider tables of `cGameModeMan`.
#[derive(Clone, Copy)]
pub(crate) enum RiderTable {
    /// `iCharacters` (`+0x18`).
    Characters,
    /// `iCheatCharacters` (`+0x40`).
    CheatCharacters,
}

impl RiderTable {
    /// The table's offset in the manager.
    const fn offset(self) -> u32 {
        match self {
            Self::Characters => GM_AI_CHARS,
            Self::CheatCharacters => GM_CHEAT_CHARS,
        }
    }
}

/// The rider index of byte offset `off` into a per-rider table, when it is inside the table.
fn rider_slot(off: u32) -> Option<usize> {
    (off.is_multiple_of(4) && off < 4 * RIDERS as u32).then_some((off / 4) as usize)
}

/// Store the low word of `v` at byte `off` of `table` of the manager at `gm`. An offset past the
/// ten riders is the old raw access ([`set_raw_word`]).
pub(crate) fn set_gm_rider_word(c: &mut Cpu, gm: u32, table: RiderTable, off: u32, v: u64) {
    match rider_slot(off) {
        Some(k) => with_game_mode_man(c, gm, |m| {
            let slot = match table {
                RiderTable::Characters => &mut m.characters[k],
                RiderTable::CheatCharacters => &mut m.cheat_characters[k],
            };
            *slot = v as u32 as i32;
        }),
        None => set_raw_word(c, gm.wrapping_add(table.offset()).wrapping_add(off), v),
    }
}

// --- GMHandler1_PickOpponents (0x0023a4f0). ----------------------------------------------------

/// `void GMHandler1_PickOpponents(GMHandler1* self)` (0x23a4f0, `cGMRaceHandler::
/// buildHeatLineups`): picks the opponents of a single-player event. `arr[0] = GMrand() % 7 +
/// 10`, `arr[1] = GMrand() % 6 + 10` (+1 when not below `arr[0]`), `arr[2..]` = the characters
/// 0..9 except the human's and the peak rival's (while there is room); the array is shuffled
/// (`GameRand_Shuffle(arr, 10)`) and the human's character and the ten words fill the handler's
/// line-up: all of heat 1, the last three seats of heat 2 and the last two of the final.
pub fn gm_handler1_pick_opponents(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    with_stack(c, 0x70, |c, arr| {
        let be = call_full(c, BE_GET, [0; 8])?;
        let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let be = call_full(c, BE_GET, [0; 8])?;
        let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let human = call_full(c, HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let char_a = call_full(c, RIDER_CHAR, [player, human, 0, 0, 0, 0, 0, 0])?;
        let char_b = call_full(c, RACE_RIVAL, [race, 0, 0, 0, 0, 0, 0, 0])?;

        let r0 = call_full(c, GAME_RAND_NEXT, [0; 8])? as u32;
        let first = (r0 % 7).wrapping_add(10);
        c.sw(arr, first as u64);
        let r1 = call_full(c, GAME_RAND_NEXT, [0; 8])? as u32;
        let rem = r1 % 6;
        let mut second = rem.wrapping_add(10);
        if !((second as i32) < (first as i32)) {
            second = rem.wrapping_add(11);
        }
        c.sw(arr.wrapping_add(4), second as u64);

        // arr[n + 2] = i for every character i in 0..10 other than the two, while n + 2 < 10.
        let mut n: u32 = 0;
        for i in 0..10u32 {
            let id = i as u64;
            if id != char_a && id != char_b {
                c.sw(arr.wrapping_add(8).wrapping_add(4 * n), id);
                n += 1;
            }
            if n + 2 >= 10 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_a5b8);
            }
        }

        call_full(c, GAME_RAND_SHUFFLE, [arr as u64, 10, 0, 0, 0, 0, 0, 0])?;
        let mut w = [0u64; 10];
        for (k, slot) in w.iter_mut().enumerate() {
            *slot = c.lw(arr.wrapping_add(4 * k as u32));
        }
        let word = |v: u64| v as u32 as i32;
        with_race_handler(c, this, |h| {
            h.lineup[0] = [
                word(char_a),
                word(w[0]),
                word(w[1]),
                word(w[2]),
                word(w[3]),
                word(w[4]),
            ];
            h.lineup[1][3..].copy_from_slice(&[word(w[5]), word(w[6]), word(w[7])]);
            h.lineup[2][4..].copy_from_slice(&[word(w[8]), word(w[9])]);
        });
        Ok(())
    })
}

// --- GMHandler1_SetupRiderSlots (0x0023a668). --------------------------------------------------

/// The line-up word at row `k`, seat `i` of the race handler at `this`, as the old `lw` gave it.
/// A row past the final (a heat the game never reaches) is the old raw access ([`raw_word`]).
fn lineup_word(c: &mut Cpu, this: u32, k: u32, i: u32) -> u64 {
    if k < LINEUP_ROWS {
        let v = read_race_handler(c, this, |h| h.lineup[k as usize][i as usize]);
        sx(v as u32)
    } else {
        let at = this
            .wrapping_add(RACE_LINEUP)
            .wrapping_add(k.wrapping_mul(LINEUP_ROW))
            .wrapping_add(4 * i);
        raw_word(c, at)
    }
}

/// `void GMHandler1_SetupRiderSlots(GMHandler1* self)` (0x23a668, `cGMRaceHandler::
/// applyHeatLineup`): fills the game-mode manager's first six `characters` and
/// `cheat_characters` from line-up row `max(heat_num - 1, 0)` of the handler. Ids below 10 go to
/// the character slot and clear the cheat slot; ids of 10 or more go to the cheat slot and are
/// replaced by the human rider's character id. The human's own slot (`i == rider`) always gets
/// the alternate character id in its cheat slot. The cheat slots are written through the manager
/// pointer read before the loop, the character slots through the one read in each pass, as the
/// old body did.
pub fn gm_handler1_setup_rider_slots(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let iface = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let rider_full = call_full(c, HUMAN_RIDER, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let ch_full = call_full(c, RIDER_CHAR, [iface, rider_full, 0, 0, 0, 0, 0, 0])?;
    let alt_full = call_full(c, RIDER_ALT_CHAR, [iface, rider_full, 0, 0, 0, 0, 0, 0])?;

    let manager0 = read_gp32(c, GP_MODE_MAN);
    let heat = read_game_mode_man(c, manager0, |m| m.heat_num);
    let k = heat.wrapping_sub(1).max(0) as u32;
    let ch = ch_full as u32 as i32;
    let alt = alt_full as u32 as i32;

    for i in 0..6u32 {
        let v_full = lineup_word(c, self_low, k, i);
        let old = v_full as u32 as i32;
        let slot = i as usize;
        let out = if (v_full as i64) < 10 {
            with_game_mode_man(c, manager0, |m| m.cheat_characters[slot] = 0);
            old
        } else {
            with_game_mode_man(c, manager0, |m| m.cheat_characters[slot] = old);
            ch
        };
        let manager = read_gp32(c, GP_MODE_MAN);
        let human = (i as u64) == rider_full;
        with_game_mode_man(c, manager, |m| {
            m.characters[slot] = out;
            if human {
                m.cheat_characters[slot] = alt;
            }
        });
        if i + 1 == 6 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0023_a700);
        }
    }
    Ok(())
}

// --- GameModeMan_OnRiderFinished (0x00238358). ------------------------------------------------

/// `void GameModeMan_OnRiderFinished(self, int rider, void* stats)` (0x238358): tell the
/// current mode handler's finish callback (`vt + 0x40`) that `rider` finished, then — unless
/// the race is not a normal race on a known course (`*modeLevel < 17` and the replay's state
/// is zero or >= 10) — submit the standings value, and for rider 0 the profile/character
/// result and, when `are_results_locked` is set, the rank/time value to the score interfaces.
pub fn game_mode_man_on_rider_finished(
    c: &mut Cpu,
    self_full: u64,
    rider_full: u64,
    stats_full: u64,
) -> R<()> {
    let self_low = self_full as u32;
    let mode = read_game_mode_man(c, self_low, |m| m.curr_mode_handler) as u32;
    let obj = rd32(c, HANDLER_TABLE.wrapping_add(mode.wrapping_shl(2)));
    let vt = rd32(c, obj);
    let at = vt.wrapping_add(VT_FINISH_SLOT);
    let delta = c.lh(at) as u32;
    let method = c.lw(at.wrapping_add(4)) as u32;
    call_full(
        c,
        method,
        [sx(obj.wrapping_add(delta)), rider_full, 0, 0, 0, 0, 0, 0],
    )?;

    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let level_ptr = call_full(c, MODE_LEVEL, [race, 0, 0, 0, 0, 0, 0, 0])? as u32;
    if (c.lw(level_ptr) as i64) >= 17 {
        return Ok(());
    }

    let world = read_gp32(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let state = replay_state(c, replay) as i32 as i64;
    let normal = state != 0 && state < 10;
    if normal {
        return Ok(());
    }

    let be2 = call_full(c, BE_GET, [0; 8])?;
    let score = call_full(c, BE_IFACE, [be2, 8, 0, 0, 0, 0, 0, 0])?;
    let rider_low = rider_full as u32;
    let rider_off = rider_low.wrapping_shl(2);
    let standings = c.lw(STANDINGS_TABLE.wrapping_add(rider_off));
    call_full(
        c,
        SCORE_SUBMIT,
        [score, rider_full, stats_full, standings, 0, 0, 0, 0],
    )?;

    if rider_full == 0 {
        let profile = call_full(c, PROFILE_INDEX, [0; 8])?;
        let character = call_full(c, CHAR_ID, [0; 8])?;
        let be3 = call_full(c, BE_GET, [0; 8])?;
        let p = call_full(c, BE_IFACE, [be3, 0xd, 0, 0, 0, 0, 0, 0])?;
        let found = call_full(c, PROFILE_CHAR, [p, profile, character, 0, 0, 0, 0, 0])?;
        if found != 0 {
            let used = call_full(c, PROFILE_USE, [p, profile, profile, 0, 0, 0, 0, 0])?;
            if used == 0 {
                call_full(c, PROFILE_SET, [p, profile, character, 0, 0, 0, 0, 0])?;
            }
        }
    }

    if read_game_mode_man(c, self_low, |m| m.are_results_locked) != 0 {
        let rank = c.lw(RANKING_TABLE.wrapping_add(rider_off));
        call_full(
            c,
            RACE_TIME_SUBMIT,
            [score, rider_full, rank, standings, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- OVScreenYNDialog_CopyDefaultChoice (0x00238348). -----------------------------------------

/// `void OVScreenYNDialog_CopyDefaultChoice(self)` (0x238348), really `cGameModeMan::
/// restorePreviousHeat`: `next_heat = restore_heat` of the manager at `self`. The loaded word
/// stays in `v0` (returned to the adapter).
pub fn ov_screen_yn_dialog_copy_default_choice(c: &mut Cpu, self_full: u64) -> u32 {
    with_game_mode_man(c, self_full as u32, |m| {
        m.next_heat = m.restore_heat;
        m.restore_heat as u32
    })
}

// --- GameModeMan_SaveState / LoadState (0x002385d0 / 0x002388a0). -----------------------------

/// Which way a replay-frame pass moves the manager's bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// `writeToReplayFrame`: the frame reads them.
    Write,
    /// `readFromReplayFrame`: the frame writes them.
    Read,
}

/// One stream transfer: read the stream's v-table fresh (`lw(stream)`), its slot
/// (`delta` at `delta_off`, method at `fn_off`) and call it with `(this + delta, ptr, n)`. The
/// frame reads or writes the `n` bytes at `ptr` (the manager's fields among them) through the
/// pointer: a write pass runs with them written back from the typed objects, a read pass lends
/// them, so the objects take what the frame stored.
fn stream_transfer(
    c: &mut Cpu,
    pass: Pass,
    stream_full: u64,
    ptr: u64,
    n: u64,
    delta_off: u32,
    fn_off: u32,
) -> R<()> {
    let call = |c: &mut Cpu| {
        let stream = stream_full as u32;
        let vt = rd32(c, stream);
        let delta = c.lh(vt.wrapping_add(delta_off)) as u32;
        let target = c.lw(vt.wrapping_add(fn_off)) as u32;
        call_full(
            c,
            target,
            [sx(stream.wrapping_add(delta)), ptr, n, 0, 0, 0, 0, 0],
        )
        .map(|_| ())
    };
    let (at, len) = (ptr as u32, n as u32);
    match pass {
        Pass::Write => c.peek_span(at, len, call),
        Pass::Read => c.lend_span(at, len, call),
    }
}

/// The shared state pass: 22 manager/table transfers in order (handler index, heat, event, AI
/// counts, characters, three manager words, rank table, char-rank table, three manager words,
/// standings, seven manager words), then the current mode handler's stream save/load slot with
/// `(handler + delta, stream)`.
fn game_mode_man_state_io(
    c: &mut Cpu,
    pass: Pass,
    manager_full: u64,
    stream_full: u64,
    slots: [u32; 4],
) -> R<()> {
    let [delta_off, fn_off, handler_delta_off, handler_fn_off] = slots;
    let manager = manager_full as u32;
    let transfers: [(u64, u64); 22] = [
        (sx(manager.wrapping_add(GM_HANDLER)), 4),
        (manager_full, 4),
        (sx(manager.wrapping_add(GM_TYPE)), 4),
        (sx(manager.wrapping_add(GM_COUNT)), 4),
        (sx(manager.wrapping_add(GM_F14)), 4),
        (sx(manager.wrapping_add(GM_AI_CHARS)), CHARS_BYTES),
        (sx(manager.wrapping_add(GM_F68)), 4),
        (sx(manager.wrapping_add(GM_F6C)), 4),
        (sx(manager.wrapping_add(GM_ROUND)), 4),
        (RANKING_TABLE as u64, RANK_BYTES),
        (CHAR_RANK_TABLE as u64, RANK_BYTES),
        (sx(manager.wrapping_add(GM_DEADLINE)), 4),
        (sx(manager.wrapping_add(GM_F7C)), 4),
        (sx(manager.wrapping_add(GM_F80)), 4),
        (STANDINGS_TABLE as u64, RANK_BYTES),
        (sx(manager.wrapping_add(GM_F84)), 4),
        (sx(manager.wrapping_add(GM_F88)), 4),
        (sx(manager.wrapping_add(GM_F8C)), 4),
        (sx(manager.wrapping_add(GM_F90)), 4),
        (sx(manager.wrapping_add(GM_F94)), 4),
        (sx(manager.wrapping_add(GM_F98)), 4),
        (sx(manager.wrapping_add(GM_F9C)), 4),
    ];
    for (ptr, n) in transfers {
        stream_transfer(c, pass, stream_full, ptr, n, delta_off, fn_off)?;
    }

    let mode = read_game_mode_man(c, manager, |m| m.curr_mode_handler) as u32;
    let handler = rd32(c, HANDLER_TABLE.wrapping_add(mode.wrapping_shl(2)));
    let vt = rd32(c, handler);
    let delta = c.lh(vt.wrapping_add(handler_delta_off)) as u32;
    let target = c.lw(vt.wrapping_add(handler_fn_off)) as u32;
    call_full(
        c,
        target,
        [
            sx(handler.wrapping_add(delta)),
            stream_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

/// `void GameModeMan_SaveState(GameModeMan* self, cGmStream* stream)` (0x2385d0,
/// `writeToReplayFrame`): write the
/// manager state to `stream` (slot `+0xc`, `this` delta at `+0x8`), then let the current mode
/// handler save itself (slot `+0x54`, delta at `+0x50`).
pub fn game_mode_man_save_state(c: &mut Cpu, manager_full: u64, stream_full: u64) -> R<()> {
    game_mode_man_state_io(
        c,
        Pass::Write,
        manager_full,
        stream_full,
        [
            STREAM_SAVE_DELTA,
            STREAM_SAVE_FN,
            HANDLER_SAVE_DELTA,
            HANDLER_SAVE_FN,
        ],
    )
}

/// `void GameModeMan_LoadState(GameModeMan* self, cGmStream* stream)` (0x2388a0,
/// `readFromReplayFrame`): read the
/// manager state from `stream` (slot `+0x14`, `this` delta at `+0x10`), then let the current
/// mode handler load itself (slot `+0x5c`, delta at `+0x58`).
pub fn game_mode_man_load_state(c: &mut Cpu, manager_full: u64, stream_full: u64) -> R<()> {
    game_mode_man_state_io(
        c,
        Pass::Read,
        manager_full,
        stream_full,
        [
            STREAM_LOAD_DELTA,
            STREAM_LOAD_FN,
            HANDLER_LOAD_DELTA,
            HANDLER_LOAD_FN,
        ],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gm_handler1_setup_rider_slots(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler1_setup_rider_slots(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler1_pick_opponents(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler1_pick_opponents(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_mode_man_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_on_rider_finished(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ov_screen_yn_dialog_copy_default_choice(c: &mut Cpu) {
    let v = ov_screen_yn_dialog_copy_default_choice(c, arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_game_mode_man_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_mode_man_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_a4f0,
        a_gm_handler1_pick_opponents,
        "GMHandler1_PickOpponents",
    ),
    (
        0x0023_a668,
        a_gm_handler1_setup_rider_slots,
        "GMHandler1_SetupRiderSlots",
    ),
    (
        0x0023_8358,
        a_game_mode_man_on_rider_finished,
        "GameModeMan_OnRiderFinished",
    ),
    (
        0x0023_8348,
        a_ov_screen_yn_dialog_copy_default_choice,
        "OVScreenYNDialog_CopyDefaultChoice",
    ),
    (
        0x0023_85d0,
        a_game_mode_man_save_state,
        "GameModeMan_SaveState",
    ),
    (
        0x0023_88a0,
        a_game_mode_man_load_state,
        "GameModeMan_LoadState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, hold_live};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, GP, RA};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{GameModeMan, RaceHandler};

    const GAME_F28: u32 = 0x28;

    /// `cGameModeMan::iNextHeat` and `iRestoreHeat`, the words `restorePreviousHeat` copies.
    const YN_DEFAULT_CHOICE: u32 = 0x70;
    const YN_DEFAULT_SOURCE: u32 = 0x74;

    /// This module's gate word and magic (prompt for `list-n24-main-gamemode-4`).
    const GATE: u32 = DATA + 0x34a0;
    const MAGIC: u32 = 0x5e24_001b;

    /// This module's private fixture range: `DATA + 0xd8_0000 .. DATA + 0xdc_0000`.
    const F: u32 = DATA + 0xd8_0000;
    const SELF: u32 = F + 0x1000;
    const MANAGER: u32 = F + 0x2000;
    const WORLD: u32 = F + 0x3000;
    const GAME: u32 = F + 0x3100;
    const HANDLER: u32 = F + 0x4000;
    const HANDLER_VT: u32 = F + 0x4100;
    const STREAM: u32 = F + 0x5000;
    const STREAM_VT: u32 = F + 0x5100;
    const PROBE: u32 = F + 0x6000;
    const REPLAY: u32 = F + 0x8000;
    const CTRL: u32 = F + 0x7000;
    const CTRL_ID: u32 = 0x00;
    const CTRL_CH: u32 = 0x08;
    const CTRL_R: u32 = 0x0c;
    const CTRL_1577: u32 = 0x10;
    const CTRL_15A2: u32 = 0x14;
    const CTRL_RIVAL: u32 = 0x18;
    const CTRL_CHAR64: u32 = 0x20;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn delta(r: &mut Rng, seed: u32, salt: u32) -> i16 {
        match seed.wrapping_add(salt) % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(fake_be_get, 0x0014_dc80, s01, f_0014dc80__generated);
    gated_fake!(fake_be_iface, 0x0014_dd58, s01, f_0014dd58__generated);
    gated_fake!(fake_human_rider, 0x0014_6e98, s01, f_00146e98__generated);
    gated_fake!(fake_rider_char, 0x0014_7398, s01, f_00147398__generated);
    gated_fake!(fake_rider_alt_char, 0x0014_7410, s01, f_00147410__generated);
    gated_fake!(fake_race_rival, 0x0014_5750, s01, f_00145750__generated);
    gated_fake!(fake_game_rand, 0x0023_7cd8, s06, f_00237cd8__generated);
    gated_fake!(fake_game_shuffle, 0x0023_c770, s06, f_0023c770__generated);
    gated_fake!(fake_mode_level, 0x0014_4bc0, s01, f_00144bc0__generated);
    gated_fake!(fake_score_submit, 0x0015_4ab8, s01, f_00154ab8__generated);
    gated_fake!(fake_profile_index, 0x0014_a0e0, s01, f_0014a0e0__generated);
    gated_fake!(fake_char_id, 0x0014_a080, s01, f_0014a080__generated);
    gated_fake!(fake_profile_char, 0x0015_77e0, s01, f_001577e0__generated);
    gated_fake!(fake_profile_use, 0x0015_a2e0, s01, f_0015a2e0__generated);
    gated_fake!(fake_profile_set, 0x0015_9cd0, s01, f_00159cd0__generated);
    gated_fake!(
        fake_race_time_submit,
        0x0015_4ee8,
        s01,
        f_00154ee8__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get,
                prev_cell(fake_be_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_iface,
                prev_cell(fake_be_iface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00146E98),
                fake_human_rider,
                prev_cell(fake_human_rider),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147398),
                fake_rider_char,
                prev_cell(fake_rider_char),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147410),
                fake_rider_alt_char,
                prev_cell(fake_rider_alt_char),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145750),
                fake_race_rival,
                prev_cell(fake_race_rival),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00237CD8),
                fake_game_rand,
                prev_cell(fake_game_rand),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023C770),
                fake_game_shuffle,
                prev_cell(fake_game_shuffle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BC0),
                fake_mode_level,
                prev_cell(fake_mode_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00154AB8),
                fake_score_submit,
                prev_cell(fake_score_submit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0E0),
                fake_profile_index,
                prev_cell(fake_profile_index),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
                fake_char_id,
                prev_cell(fake_char_id),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001577E0),
                fake_profile_char,
                prev_cell(fake_profile_char),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A2E0),
                fake_profile_use,
                prev_cell(fake_profile_use),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159CD0),
                fake_profile_set,
                prev_cell(fake_profile_set),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00154EE8),
                fake_race_time_submit,
                prev_cell(fake_race_time_submit),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    /// Deterministic fixture answers for the branch-selecting callees; everything else is the
    /// boundary oracle's fake (call-index/target derived).
    fn boundary_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            HUMAN_RIDER => Map::AsWith(*r, c.bus.read64(CTRL + CTRL_ID)),
            RIDER_CHAR => Map::AsWith(*r, c.bus.read32(CTRL + CTRL_CH) as u64),
            RIDER_ALT_CHAR => Map::AsWith(*r, c.bus.read32(CTRL + CTRL_R) as u64),
            MODE_LEVEL => Map::AsWith(*r, PROBE as u64),
            PROFILE_CHAR => Map::AsWith(*r, c.bus.read32(CTRL + CTRL_1577) as u64),
            PROFILE_USE => Map::AsWith(*r, c.bus.read32(CTRL + CTRL_15A2) as u64),
            _ => Map::Keep,
        }
    }

    // --- GMHandler1_PickOpponents. ------------------------------------------------------------
    // Branches: human/rival characters distinct, equal, out of 0..9 and with nonzero high words
    // (list length 8, 9, 10 so the `n + 2 >= 10` exit and the loop end); `arr[1] >= arr[0]` or
    // not from the varied GMrand answers; GMrand and GameRand_Shuffle are logging fakes (the
    // shuffle does not permute). Event delivery is not reached.

    #[test]
    fn gm_handler1_pick_opponents_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_0023a4f0__generated,
            a_gm_handler1_pick_opponents,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_a4f0);
                let (a, b) = match seed % 8 {
                    0 => (2u64, 5u64),
                    1 => (2, 2),
                    2 => (12, 13),
                    3 => (0, 9),
                    4 => (9, 0),
                    5 => ((0xdead_beefu64 << 32) | 4, 6),
                    6 => (4, 0x1_0000_0006),
                    _ => (7, 1),
                };
                put64(c, CTRL + CTRL_ID, 3);
                put64(c, CTRL + CTRL_CHAR64, a);
                put64(c, CTRL + CTRL_RIVAL, b);
                fill(c, &mut r, SELF, 0x60 / 4);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                // Half the seeds: the race handler is typed (its block stale).
                if (seed / 8) % 2 == 1 {
                    hold_live::<RaceHandler>(c, SELF);
                }
            },
            pick_map,
            &[],
        );
    }

    /// The pick's own answers: whole 64-bit character ids for the human and the peak rival.
    fn pick_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            RIDER_CHAR => Map::AsWith(*r, c.bus.read64(CTRL + CTRL_CHAR64)),
            RACE_RIVAL => Map::AsWith(*r, c.bus.read64(CTRL + CTRL_RIVAL)),
            _ => boundary_map(c, r),
        }
    }

    // --- GMHandler1_SetupRiderSlots. ----------------------------------------------------------
    // Branches: heat 0 / 1 / 4 / -1 (k = max(heat - 1, 0): 0, 0, 3, 0); row ids below 10 (clear
    // cheat slot) and >= 10 (copy to cheat slot, replace character with ch); rider index 0, 1,
    // 2, 5 (slot gets alt) and outside the six slots (0x0000_0001_0000_0001, 0xffff_ffff_0000_0000,
    // 6: no slot gets alt, proving the low-word/whole compare). The loop back edge is taken
    // five times; event delivery is not reached (60 Hz fixture, no event due).

    #[test]
    fn gm_handler1_setup_rider_slots_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_0023a668__generated,
            a_gm_handler1_setup_rider_slots,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_a668);
                put32(c, GAME_GP.wrapping_sub(0x480), MANAGER);
                let heat = [0u32, 1, 2, 4, 0xffff_ffff, 0][seed as usize % 6];
                put32(c, MANAGER + GM_MODE, heat);
                for i in 0..36u32 {
                    let v = (i.wrapping_mul(7).wrapping_add(seed.wrapping_mul(3))) % 15;
                    put32(c, SELF + 0x10 + 4 * i, v);
                }
                let id_full = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 5,
                    3 => 0x0000_0001_0000_0001,
                    4 => 0xffff_ffff_0000_0000,
                    _ => 6,
                };
                put64(c, CTRL + CTRL_ID, id_full);
                put32(c, CTRL + CTRL_CH, 20 + seed % 5);
                put32(c, CTRL + CTRL_R, 100 + seed % 7);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                // Half the seeds: the manager and the race handler are typed (blocks stale; heat
                // 4 reads row 3, past the line-up, through the raw fallback).
                if (seed / 6) % 2 == 1 {
                    hold_live::<GameModeMan>(c, MANAGER);
                    hold_live::<RaceHandler>(c, SELF);
                }
            },
            boundary_map,
            &[],
        );
    }

    // --- GameModeMan_OnRiderFinished. ---------------------------------------------------------
    // Branches: mode level >= 17 (early return), < 17 (including -1); AI count n = 1/9 (normal
    // race -> return) and 0/10/-1 (not normal: 0, >= 10, and negative passes n != 0 && n < 10);
    // rider 0 vs rider 1/2 and whole-register riders with nonzero high words
    // (0x0000_0001_0000_0000 skips the profile chain with low index 0, 0xdead_beef_0000_0002
    // indexes slot 2); profile lookup returning 0 vs nonzero, profile-use returning nonzero vs
    // zero (profile-set call), and self->f9C zero vs nonzero on each path (rank/time submit).
    // The handler slot delta is varied (0, negative, 0x7ffc, random). All calls are faked; no
    // event/unwind path is reached. Seeds 24..47 run the same cases with a typed manager.

    #[test]
    fn game_mode_man_on_rider_finished_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_00238358__generated,
            a_game_mode_man_on_rider_finished,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_8358);
                let m = seed % 24;
                let (level, n, rider_mode, c1577, c15a2, f9c) = match m {
                    0 => (17u32, 0u32, 0u32, 0u32, 0u32, 0u32),
                    1 => (0x7fff, 9, 1, 0, 0, 1),
                    2 => (16, 0, 0, 0, 0, 0),
                    3 => (16, 0, 0, 0, 0, 1),
                    4 => (0xffff_ffff, 0, 0, 1, 1, 0),
                    5 => (16, 0, 0, 1, 0, 1),
                    6 => (16, 1, 0, 0, 0, 1),
                    7 => (16, 9, 1, 0, 0, 0),
                    8 => (16, 10, 1, 0, 0, 0),
                    9 => (16, 0xffff_ffff, 1, 0, 0, 1),
                    10 => (16, 10, 3, 0, 0, 1),
                    11 => (16, 10, 4, 0, 0, 0),
                    12 => (16, 0, 0, 1, 1, 1),
                    13 => (16, 0, 0, 1, 0, 0),
                    14 => (0, 10, 2, 0, 0, 1),
                    15 => (16, 0, 2, 1, 1, 0),
                    16 => (16, 0, 3, 1, 0, 1),
                    17 => (16, 10, 4, 0, 0, 1),
                    18 => (16, 1, 0, 0, 0, 0),
                    19 => (16, 10, 0, 0, 0, 0),
                    20 => (16, 0, 1, 0, 0, 1),
                    21 => (16, 10, 2, 0, 0, 0),
                    22 => (16, 0, 4, 1, 0, 0),
                    _ => (16, 10, 0, 1, 1, 1),
                };
                for i in 0..10u32 {
                    put32(c, HANDLER_TABLE + 4 * i, HANDLER);
                }
                put32(c, HANDLER, HANDLER_VT);
                let d = delta(&mut r, seed, 1);
                put16(c, HANDLER_VT + VT_FINISH_SLOT, d as u16);
                put32(c, HANDLER_VT + VT_FINISH_SLOT + 4, fakes::FAKE);
                put32(c, SELF + GM_HANDLER, seed % 10);
                put32(c, SELF + GM_F9C, f9c);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_GAME, GAME);
                put32(c, GAME + GAME_F28, REPLAY);
                put32(c, PROBE, level);
                put32(c, REPLAY, n);
                if seed % 2 == 0 {
                    ssx3_game_base::replay::adopt_replay(c, REPLAY);
                }
                for i in 0..5u32 {
                    put32(c, STANDINGS_TABLE + 4 * i, r.next_u32());
                    put32(c, RANKING_TABLE + 4 * i, r.next_u32());
                }
                put32(c, CTRL + CTRL_1577, c1577);
                put32(c, CTRL + CTRL_15A2, c15a2);
                let rider_full = match rider_mode {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0x0000_0001_0000_0000,
                    _ => 0xdead_beef_0000_0002,
                };
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                c.g[A1][0] = rider_full;
                c.g[A2][0] = ptr_hi(PROBE + 0x20, high_bits(&mut r, seed / 2));
                // Seeds 24..47 repeat the cases with the manager typed (its block stale).
                if seed >= 24 {
                    hold_live::<GameModeMan>(c, SELF);
                }
            },
            boundary_map,
            &[],
        );
    }

    // --- OVScreenYNDialog_CopyDefaultChoice. -------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: none. The source word at +0x74 is
    // seeded with varied patterns (including high-bit sign values) and copied to +0x70; the
    // whole incoming pointer lane carries varied high bits (ignored by the old body).

    #[test]
    fn ov_screen_yn_dialog_copy_default_choice_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_00238348__generated,
            a_ov_screen_yn_dialog_copy_default_choice,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_8348);
                let d = F + 0x8000;
                put32(c, d + YN_DEFAULT_SOURCE, seed.wrapping_mul(0x9e37_79b9));
                put32(c, d + YN_DEFAULT_CHOICE, seed ^ 0x55);
                c.g[A0][0] = ptr_hi(d, high_bits(&mut r, seed));
                // Half the seeds: the manager is typed (its block stale).
                if seed % 2 == 1 {
                    hold_live::<GameModeMan>(c, d);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModeMan_SaveState / LoadState. ---------------------------------------------------
    // Branches: none (22 stream transfers in order with 4 / 0x28 byte sizes and a final v-table
    // call per stream; positive and negative `this` deltas including 0, +-4, 0x7ffc, i16::MIN;
    // manager index 0..9 selecting the handler; whole incoming manager/stream lanes varied
    // including nonzero high words, with the base manager transfer and the handler call
    // forwarding the whole 64-bit stream pointer). No event/unwind path is reached.

    fn state_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, MANAGER, 0x100);
        for i in 0..10u32 {
            put32(c, HANDLER_TABLE + 4 * i, HANDLER);
        }
        put32(c, MANAGER + GM_HANDLER, seed % 10);
        put32(c, HANDLER, HANDLER_VT);
        put32(c, STREAM, STREAM_VT);
        put16(
            c,
            STREAM_VT + STREAM_SAVE_DELTA,
            delta(&mut r, seed, 10) as u16,
        );
        put32(c, STREAM_VT + STREAM_SAVE_FN, fakes::FAKE);
        put16(
            c,
            STREAM_VT + STREAM_LOAD_DELTA,
            delta(&mut r, seed, 11) as u16,
        );
        put32(c, STREAM_VT + STREAM_LOAD_FN, fakes::FAKE);
        put16(
            c,
            HANDLER_VT + HANDLER_SAVE_DELTA,
            delta(&mut r, seed, 12) as u16,
        );
        put32(c, HANDLER_VT + HANDLER_SAVE_FN, fakes::FAKE);
        put16(
            c,
            HANDLER_VT + HANDLER_LOAD_DELTA,
            delta(&mut r, seed, 13) as u16,
        );
        put32(c, HANDLER_VT + HANDLER_LOAD_FN, fakes::FAKE);
        c.g[A0][0] = ptr_hi(MANAGER, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(STREAM, high_bits(&mut r, seed / 2));
        // Half the seeds: the manager is typed (its block stale): the transfers see its words
        // written back (save) or lent (load).
        if (seed / 2) % 2 == 1 {
            hold_live::<GameModeMan>(c, MANAGER);
        }
    }

    #[test]
    fn game_mode_man_save_state_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002385d0__generated,
            a_game_mode_man_save_state,
            24,
            &|c, seed| state_setup(c, seed, 0x0023_85d0),
        );
    }

    #[test]
    fn game_mode_man_load_state_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002388a0__generated,
            a_game_mode_man_load_state,
            24,
            &|c, seed| state_setup(c, seed, 0x0023_88a0),
        );
    }
}

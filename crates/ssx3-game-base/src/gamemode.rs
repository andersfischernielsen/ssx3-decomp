//! `cGameModeMan` (0xa0, tag "GameModeMan", the word at `gp-0x484`) and the game-mode handlers
//! (tag "GM Handler", one per event kind, allocated by `GameModeMan_GetInstance`), as typed
//! state (`docs/plans/typed-state.md`).
//!
//! The manager is a singleton that is never freed. Its readers sit in main, fe, sound and ai
//! (`GameModeMan_*`, `GMHandler*`, the HUD and audio updates), keyed by the manager address
//! ([`game_mode_man`] reads it from `gp`). Old names in `ssx3-game-main/src/gamemode*.rs`:
//! `GM_MODE` = `heat_num` (0x0), `GM_F04` = `curr_mode_handler`, `GM_TYPE` = `current_game_event`
//! (0x8), `GM_COUNT` = `number_ai`, `GM_F14` = `sim_ai`, `GM_AI_CHARS` = `characters`,
//! `GM_NAMES` = `cheat_characters`, `GM_F68` = `location`, `GM_F6C` = `next_location`,
//! `GM_ROUND` = `next_heat`, `GM_F74` = `restore_heat`, `GM_DEADLINE` = `time_limit`,
//! `GM_F7C` = `point_target`, `GM_F80` = `unk_80`, `GM_F84` = `is_event_done`, `GM_F88` =
//! `is_timed_event`, `GM_F8C` = `has_point_target`, `GM_F90`/`GM_F94` = `unk_90`/`unk_94`,
//! `GM_F98` = `is_last_heat`, `GM_F9C` = `are_results_locked`. `GM_HANDLER*` names the vtables
//! (`ssxappdtor.rs`), not a field.
//!
//! The handlers are the classes of `gamemodehandler.h`; the Rust `GMHandlerN_*` numbering is the
//! slot of the handler table (`0x536668`), confirmed from the allocation ladder in
//! `GameModeMan_GetInstance` (size and vtable per slot):
//!
//! | slot | `kHANDLER_*` | class | size |
//! |---|---|---|---|
//! | 0 | `BIGAIR` | [`BigAirHandler`] | 0x7c |
//! | 1 | `RACE` | [`RaceHandler`] | 0xd0 |
//! | 2 | `FREERIDE` | `cGMFreerideHandler` (vptr only) | 4 |
//! | 4 | `TIME` | [`TimeHandler`] | 0xc |
//! | 5 | `RIVALTIME` | `cGMRivalTimeHandler` (vptr only) | 4 |
//! | 6 | `RIVALPOINT` | `cGMRivalPointHandler` (vptr only) | 4 |
//! | 7 | `POINT` | [`PointHandler`] | 0xc |
//! | 8 | `MPRACE` | [`MpRaceHandler`] | 0x2c |
//! | 9 | `MPSLOPE` | [`MpSlopeHandler`] | 8 |
//!
//! What stays guest: the vptr (+0x0) of every handler (virtual calls read it; each struct skips
//! it), the handler table at `0x536668` and the standings statics (`0x536640`, `0x5366a8`,
//! `0x536708`, `0x536730`: executable statics, not blocks).
//!
//! Adopt the manager right after its allocation, before the first store (`GameModeMan_GetInstance`),
//! each handler after its vtable store (`getGM`'s creation). They are freed through
//! `GameModeMan_Destroy`/the handler free (`free_block` writes the view back and drops it).
//! Readers are keyed by address: the typed object when one lives there, else the guest words;
//! they never adopt.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;

/// The offset from `gp` of the word that holds the manager (`GP_EXTRA_MAN`).
pub const GP_GAME_MODE_MAN: i32 = -0x484;

/// The riders a heat has (`iCharacters`, the score and time tables).
pub const RIDERS: usize = 10;

ssx3_ee_rt::guest_struct! {
    /// `cGameModeMan`.
    pub struct GameModeMan: 0xa0 {
        0x00 =>
            /// `iHeatNum`: the current heat.
            pub heat_num: i32,
        0x04 =>
            /// `iCurrModeHandler`: the index into the handler table.
            pub curr_mode_handler: i32,
        0x08 =>
            /// `iCurrentGameEvent`: `eBEGameEvent`, -1 for none.
            pub current_game_event: i32,
        0x0c =>
            /// `iCurrentGamePath`: `eBEGamePath`.
            pub current_game_path: i32,
        0x10 =>
            /// `iNumberAI`: the riders beside the players.
            pub number_ai: i32,
        0x14 =>
            /// `iSimAI`: how many of them only get a rolled result.
            pub sim_ai: i32,
        0x18 =>
            /// `iCharacters`: every rider's character, -1 for none.
            pub characters: [i32; RIDERS],
        0x40 =>
            /// `iCheatCharacters`: the cheat character it looks like, 0 for none.
            pub cheat_characters: [i32; RIDERS],
        0x68 =>
            /// `iLocation`: `eBELocationID` of a peak challenge, -1 for none.
            pub location: i32,
        0x6c =>
            /// `iNextLocation`.
            pub next_location: i32,
        0x70 =>
            /// `iNextHeat`: the heat `restartHeat` will start.
            pub next_heat: i32,
        0x74 =>
            /// `iRestoreHeat`: `next_heat` before the last finish changed it.
            pub restore_heat: i32,
        0x78 =>
            /// `uiTimeLimit`, in ticks.
            pub time_limit: u32,
        0x7c =>
            /// `uiPointTarget`.
            pub point_target: u32,
        0x80 =>
            pub unk_80: i32,
        0x84 =>
            /// `bIsEventDone`.
            pub is_event_done: i32,
        0x88 =>
            /// `bIsTimedEvent`.
            pub is_timed_event: i32,
        0x8c =>
            /// `bHasPointTarget`.
            pub has_point_target: i32,
        0x90 =>
            pub unk_90: i32,
        0x94 =>
            pub unk_94: i32,
        0x98 =>
            /// `bIsLastHeat`.
            pub is_last_heat: i32,
        0x9c =>
            /// `bAreResultsLocked`.
            pub are_results_locked: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cGMBigAirHandler` (slot 0): two heats and a final, by points.
    pub struct BigAirHandler: 0x7c {
        0x04 =>
            /// `uiScore`: by heat and rider.
            pub score: [[u32; RIDERS]; 3],
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cGMRaceHandler` (slot 1): a race without friends, two heats and a final.
    pub struct RaceHandler: 0xd0 {
        0x04 =>
            pub unk_04: i32,
        0x08 =>
            /// `mHeat2Ready`: the second heat's line-up is known.
            pub heat2_ready: i32,
        0x0c =>
            /// `mHeat3Ready`: the final's.
            pub heat3_ready: i32,
        0x10 =>
            /// `mLineup`: by heat, the riders' characters, the player's first.
            pub lineup: [[i32; 6]; 3],
        0x58 =>
            /// `uiTime`: by heat and rider, in ticks.
            pub time: [[u32; RIDERS]; 3],
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cGMMPRaceHandler` (slot 8): a race with friends, one heat.
    pub struct MpRaceHandler: 0x2c {
        0x04 =>
            /// `uiTime`: by rider, in ticks.
            pub time: [u32; RIDERS],
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cGMMPSlopeHandler` (slot 9): a freestyle event with friends.
    pub struct MpSlopeHandler: 0x8 {
        0x04 =>
            /// `LastCheckpointHit`: how many each of the two has passed.
            pub last_checkpoint_hit: [i16; 2],
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cGMTimeHandler` (slot 4): a peak's time challenge.
    pub struct TimeHandler: 0xc {
        0x04 =>
            /// `uiTimeToBeat`, in ticks.
            pub time_to_beat: u32,
        0x08 =>
            /// `uiTrackProgress`: the stations passed.
            pub track_progress: u16,
        0x0a =>
            /// `mCurrentDifficulty`: 0 to 2.
            pub current_difficulty: i16,
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cGMPointHandler` (slot 7): a peak's points challenge.
    pub struct PointHandler: 0xc {
        0x04 =>
            /// `uiScoreToBeat`.
            pub score_to_beat: i32,
        0x08 =>
            /// `uiTrackProgress`: the stations passed.
            pub track_progress: u16,
        0x0a =>
            /// `mCurrentDifficulty`: 0 to 2.
            pub current_difficulty: i16,
    }
    skip [(0x0, 4)]
}

/// The manager's address: the word at `gp-0x484` (0 before `GameModeMan_GetInstance` made it).
pub fn game_mode_man(c: &mut Cpu) -> u32 {
    let at = (c.g[GP][0] as u32).wrapping_add(GP_GAME_MODE_MAN as u32);
    c.lw(at) as u32
}

/// Adopt the manager at `at`, just allocated (before the first store).
pub fn adopt_game_mode_man(c: &mut Cpu, at: u32) -> &mut GameModeMan {
    c.object::<GameModeMan>(at)
}

/// Read the manager at `at` (typed when live, else the guest words).
pub fn read_game_mode_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&GameModeMan) -> R) -> R {
    c.read_object(at, f)
}

/// Change the manager at `at` (typed when live, else the guest words).
pub fn with_game_mode_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut GameModeMan) -> R) -> R {
    c.with_view(at, f)
}

/// `adopt_*`, `read_*` and `with_*` of one handler class.
macro_rules! handler_access {
    ($ty:ident, $adopt:ident, $read:ident, $with:ident, $what:literal) => {
        #[doc = concat!("Adopt the ", $what, " at `at`, after its vtable store.")]
        pub fn $adopt(c: &mut Cpu, at: u32) -> &mut $ty {
            c.object::<$ty>(at)
        }

        #[doc = concat!("Read the ", $what, " at `at` (typed when live, else the guest words).")]
        pub fn $read<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&$ty) -> R) -> R {
            c.read_object(at, f)
        }

        #[doc = concat!("Change the ", $what, " at `at` (typed when live, else the guest words).")]
        pub fn $with<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut $ty) -> R) -> R {
            c.with_view(at, f)
        }
    };
}

handler_access!(
    BigAirHandler,
    adopt_big_air_handler,
    read_big_air_handler,
    with_big_air_handler,
    "Big Air handler"
);
handler_access!(
    RaceHandler,
    adopt_race_handler,
    read_race_handler,
    with_race_handler,
    "race handler"
);
handler_access!(
    MpRaceHandler,
    adopt_mp_race_handler,
    read_mp_race_handler,
    with_mp_race_handler,
    "multiplayer race handler"
);
handler_access!(
    MpSlopeHandler,
    adopt_mp_slope_handler,
    read_mp_slope_handler,
    with_mp_slope_handler,
    "multiplayer slope handler"
);
handler_access!(
    TimeHandler,
    adopt_time_handler,
    read_time_handler,
    with_time_handler,
    "time handler"
);
handler_access!(
    PointHandler,
    adopt_point_handler,
    read_point_handler,
    with_point_handler,
    "point handler"
);

#[cfg(test)]
mod tests {
    use super::*;

    const MAN: u32 = 0x0010_0000;
    const HANDLER: u32 = 0x0010_1000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn layout() {
        GameModeMan::check_layout();
        BigAirHandler::check_layout();
        RaceHandler::check_layout();
        MpRaceHandler::check_layout();
        MpSlopeHandler::check_layout();
        TimeHandler::check_layout();
        PointHandler::check_layout();
        assert_eq!(GameModeMan::SIZE, 0xa0);
        assert_eq!(BigAirHandler::SIZE, 0x7c);
        assert_eq!(RaceHandler::SIZE, 0xd0);
        assert_eq!(MpRaceHandler::SIZE, 0x2c);
        assert_eq!(MpSlopeHandler::SIZE, 8);
        assert_eq!(TimeHandler::SIZE, 0xc);
        assert_eq!(PointHandler::SIZE, 0xc);
        // The last field of each ends at the C++ size.
        assert_eq!(0x04 + 4 * RIDERS * 3, 0x7c);
        assert_eq!(0x58 + 4 * RIDERS * 3, 0xd0);
        assert_eq!(0x04 + 4 * RIDERS, 0x2c);
    }

    #[test]
    fn the_manager_reads_its_words_at_the_old_offsets() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(MAN, &pattern(0xa0));
        let w = |c: &mut Cpu, off: u32| c.bus.read32(MAN + off);
        let words: Vec<u32> = (0..0x28).map(|i| w(&mut c, 4 * i)).collect();
        read_game_mode_man(&mut c, MAN, |m| {
            assert_eq!(m.heat_num as u32, words[0]);
            assert_eq!(m.curr_mode_handler as u32, words[1]);
            assert_eq!(m.current_game_event as u32, words[2]);
            assert_eq!(m.number_ai as u32, words[4]);
            assert_eq!(m.characters[9] as u32, words[6 + 9]);
            assert_eq!(m.cheat_characters[0] as u32, words[0x10]);
            assert_eq!(m.location as u32, words[0x1a]);
            assert_eq!(m.time_limit, words[0x1e]);
            assert_eq!(m.point_target, words[0x1f]);
            assert_eq!(m.is_event_done as u32, words[0x21]);
            assert_eq!(m.are_results_locked as u32, words[0x27]);
        });
    }

    #[test]
    fn a_live_manager_writes_back_on_free_and_views_write_through() {
        let mut c = Cpu::detached();
        let bytes = pattern(0xa0);
        c.note_block(MAN, 0xa0);
        c.bus.write_bytes(MAN, &bytes);
        let mut expect = bytes;
        adopt_game_mode_man(&mut c, MAN).heat_num = 3;
        with_game_mode_man(&mut c, MAN, |m| m.characters[2] = -1);
        expect[0..4].copy_from_slice(&3i32.to_le_bytes());
        expect[0x20..0x24].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(read_game_mode_man(&mut c, MAN, |m| m.heat_num), 3);
        c.free_block(MAN);
        assert_eq!(c.bus.read_bytes(MAN, 0xa0), expect);
        // Without a live object a view writes through at once.
        with_game_mode_man(&mut c, MAN, |m| m.is_last_heat = 1);
        assert_eq!(c.bus.read32(MAN + 0x98), 1);
    }

    #[test]
    fn the_gp_word_holds_the_manager() {
        let mut c = Cpu::detached();
        c.g[GP][0] = 0x0050_0000;
        assert_eq!(game_mode_man(&mut c), 0);
        c.bus.write32(0x0050_0000 - 0x484, MAN);
        assert_eq!(game_mode_man(&mut c), MAN);
    }

    /// The vptr is never typed: adoption, edits and the write-back leave it as raw code has it.
    #[test]
    fn a_handler_leaves_its_vptr_alone() {
        let mut c = Cpu::detached();
        c.note_block(HANDLER, 0xd0);
        c.bus.write_bytes(HANDLER, &pattern(0xd0));
        let mut expect = pattern(0xd0);
        adopt_race_handler(&mut c, HANDLER).lineup[2][5] = 7;
        with_race_handler(&mut c, HANDLER, |h| h.time[1][3] = 99);
        // Raw code (a virtual call, the allocator) writes the vptr meanwhile.
        c.bus.write32(HANDLER, 0x0047_d008);
        expect[..4].copy_from_slice(&0x0047_d008u32.to_le_bytes());
        expect[0x10 + 4 * (6 * 2 + 5)..][..4].copy_from_slice(&7i32.to_le_bytes());
        expect[0x58 + 4 * (10 + 3)..][..4].copy_from_slice(&99u32.to_le_bytes());
        c.free_block(HANDLER);
        assert_eq!(c.bus.read_bytes(HANDLER, 0xd0), expect);
    }

    #[test]
    fn handlers_read_their_fields_from_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(HANDLER, &pattern(0x80));
        let word = |c: &mut Cpu, off: u32| c.bus.read32(HANDLER + off);
        let w4 = word(&mut c, 4);
        let w8 = word(&mut c, 8);
        let wlast = word(&mut c, 0x78);
        assert_eq!(read_big_air_handler(&mut c, HANDLER, |h| h.score[0][0]), w4);
        assert_eq!(
            read_big_air_handler(&mut c, HANDLER, |h| h.score[2][9]),
            wlast
        );
        assert_eq!(read_mp_race_handler(&mut c, HANDLER, |h| h.time[1]), w8);
        assert_eq!(
            read_point_handler(&mut c, HANDLER, |h| h.score_to_beat as u32),
            w4
        );
        let (progress, difficulty) = (c.bus.read16(HANDLER + 8), c.bus.read16(HANDLER + 0xa));
        assert_eq!(
            read_time_handler(&mut c, HANDLER, |h| (
                h.track_progress,
                h.current_difficulty as u16
            )),
            (progress, difficulty)
        );
        assert_eq!(
            read_mp_slope_handler(&mut c, HANDLER, |h| h.last_checkpoint_hit[1] as u16),
            c.bus.read16(HANDLER + 6)
        );
        assert_eq!(
            read_race_handler(&mut c, HANDLER, |h| h.heat2_ready as u32),
            w8
        );
    }

    #[test]
    fn handler_views_fall_back_and_write_through() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(HANDLER, &pattern(0x2c));
        with_time_handler(&mut c, HANDLER, |h| {
            h.time_to_beat = 1234;
            h.current_difficulty = 2;
        });
        assert_eq!(c.bus.read32(HANDLER + 4), 1234);
        assert_eq!(c.bus.read16(HANDLER + 0xa), 2);
        assert_eq!(
            c.bus.read32(HANDLER),
            u32::from_le_bytes([3, 10, 17, 24]),
            "vptr kept"
        );
        with_mp_slope_handler(&mut c, HANDLER, |h| h.last_checkpoint_hit = [5, -1]);
        assert_eq!(c.bus.read16(HANDLER + 4), 5);
        assert_eq!(c.bus.read16(HANDLER + 6), 0xffff);
    }
}

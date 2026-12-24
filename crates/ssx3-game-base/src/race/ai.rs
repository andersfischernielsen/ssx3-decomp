//! `cAI`, the race manager (0xd0 bytes, allocation "AI", `GameModule+0x0c`): the race state, the
//! rider tables and the seven embedded state handlers (`target/gate/native/n46/fields-AI.md`).
//!
//! The handlers are vptr-only objects inside the block; `CurrentAIStateHandler` (`+0x98`) and
//! `PreviousAIStateHandler` (`+0x9c`) hold their addresses (`ai + 0xac` ...), and a handler method
//! gets `this` = that address. The pre-race handler's one data word (`mState`) is
//! [`Ai::pre_race_state`]; [`Ai::of_handler`] maps a handler address back to its AI block.
//!
//! The vtable words (the handlers' `+0xac..+0xb8`, `+0xbc..+0xcc` and the AI's own at `+0xcc`)
//! stay guest words: every virtual call loads its target through them.

use ssx3_ee_rt::Cpu;

/// `Ai::riders`.
const RIDERS: u32 = 0x28;

ssx3_ee_rt::guest_struct! {
    /// The race manager.
    pub struct Ai: 0xd0 {
        0x00 => pub state: i32,
        0x04 => pub previous_state: i32,
        0x08 => pub tick: i32,
        0x0c => pub event_timer_tick: i32,
        0x10 => pub ready_to_race: i32,
        0x14 => pub computers_active: i32,
        0x18 => pub end_of_race_timer: i32,
        0x1c => pub countdown_ticks_left: i32,
        0x20 => pub podium_actors: [u32; 2],
        0x28 => pub riders: [u32; 6],
        0x40 => pub players: [u32; 2],
        0x48 => pub computers: [u32; 5],
        0x5c => pub actors: [u32; 5],
        0x70 => pub mission_rider: u32,
        0x74 => pub race_rank_type: i32,
        0x78 => pub riders_allocated: i32,
        0x7c => pub players_allocated: i32,
        0x80 => pub computers_allocated: i32,
        0x84 => pub actors_allocated: i32,
        0x88 => pub mission_riders_loaded: i32,
        0x8c => pub computer_actors_active: i32,
        0x90 => pub mission_riders_active: i32,
        0x94 => pub actors_required: i32,
        0x98 => pub handler: u32,
        0x9c => pub previous_handler: u32,
        0xa0 => pub state_name: u32,
        0xa4 => pub focus_man: u32,
        0xa8 => pub danger_man: u32,
        0xb8 => pub pre_race_state: i32,
    }
    skip [(0xac, 0xc), (0xbc, 0x14)]
}

impl Ai {
    /// Offsets of the embedded handlers, in the order `AI_SelectRaceState` picks them.
    pub const GAME_INIT_HANDLER: u32 = 0xac;
    pub const FREERIDE_HANDLER: u32 = 0xb0;
    pub const PRE_RACE_HANDLER: u32 = 0xb4;
    pub const COUNTDOWN_HANDLER: u32 = 0xbc;
    pub const RACE_HANDLER: u32 = 0xc0;
    pub const END_RACE_HANDLER: u32 = 0xc4;
    pub const SHUTDOWN_HANDLER: u32 = 0xc8;
    /// The vtable word (`this` for its slots is `ai + delta`).
    pub const VTABLE: u32 = 0xcc;

    /// The AI block that embeds the handler at `handler` (`handler - offset`).
    pub fn of_handler(handler: u32, offset: u32) -> u32 {
        handler.wrapping_sub(offset)
    }

    /// The word at `+off` among the five pointer tables (`+0x20..+0x70`: the podium actors, the
    /// riders, the players, the computers, the actors), as the typed fields hold it. The game
    /// indexes one table past its ends into the next (rider -1 is `podium_actors[1]`, rider 6
    /// `players[0]`); `None` outside the tables or off a word.
    pub fn table_word(&self, off: u32) -> Option<u32> {
        let at = |base: u32| ((off - base) / 4) as usize;
        if !off.is_multiple_of(4) {
            return None;
        }
        match off {
            0x20..=0x27 => Some(self.podium_actors[at(0x20)]),
            0x28..=0x3f => Some(self.riders[at(0x28)]),
            0x40..=0x47 => Some(self.players[at(0x40)]),
            0x48..=0x5b => Some(self.computers[at(0x48)]),
            0x5c..=0x6f => Some(self.actors[at(0x5c)]),
            _ => None,
        }
    }
}

/// `riders[index]` of the AI at `ai`, for an index the game works out at run time: the word at
/// `+0x28 + 4 * index`, which past the riders is one of the other tables ([`Ai::table_word`]).
/// Outside the tables too the game reads whatever word is there: the AI is written back first.
pub fn ai_table_word(c: &mut Cpu, ai: u32, index: u32) -> u32 {
    let off = RIDERS.wrapping_add(index.wrapping_mul(4));
    match c.read_object::<Ai, _>(ai, |a| a.table_word(off)) {
        Some(word) => word,
        None => {
            c.release_object(ai);
            c.lw(ai.wrapping_add(off)) as u32
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::Ai::check_layout();
        assert_eq!(super::Ai::SIZE, 0xd0);
    }

    #[test]
    fn table_word_follows_the_layout() {
        use ssx3_ee_rt::GuestObject;
        let mut c = ssx3_ee_rt::Cpu::detached();
        let base = 0x0010_0000;
        for i in 0..super::Ai::SIZE / 4 {
            c.bus.write32(base + 4 * i, i);
        }
        let ai = super::Ai::load(&mut c.bus, base);
        for off in (0x20..0x70).step_by(4) {
            assert_eq!(ai.table_word(off), Some(off / 4), "{off:#x}");
        }
        for off in [0x1c, 0x70, 0x22] {
            assert_eq!(ai.table_word(off), None, "{off:#x}");
        }
    }

    /// Rider indices inside the tables and one past each end, of an AI that is only a block and
    /// of a live one whose block holds other words.
    #[test]
    fn ai_table_word_reads_the_word_at_any_index() {
        let base = 0x0010_0000;
        let word = |off: u32| 0x0100_0000 + off;
        for live in [false, true] {
            for index in [-3i32, -2, -1, 0, 5, 6, 17, 18] {
                let mut c = ssx3_ee_rt::Cpu::detached();
                for off in (0..super::Ai::SIZE).step_by(4) {
                    c.bus.write32(base + off, word(off));
                }
                if live {
                    c.object::<super::Ai>(base);
                    for off in (0..super::Ai::SIZE).step_by(4) {
                        c.bus.write32(base + off, !word(off));
                    }
                }
                assert_eq!(
                    super::ai_table_word(&mut c, base, index as u32),
                    word((0x28 + 4 * index) as u32),
                    "index {index}, live {live}"
                );
            }
        }
    }
}

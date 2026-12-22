//! Which sections a view needs streamed in.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::Flow;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::object_calls::{back_edge, call, enter};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_9800,
        a_section_count,
        "cWorldCache_StreamerGetSectionCount",
    ),
    (0x003a_9d60, a_update_view, "cWorldCache_StreamerUpdateView"),
];

const UPDATE_VIEW_NODE: u32 = 0x003a_a028;

/// The game clock, from `gp`, and its frame counter.
const CLOCK: u32 = 0x2a74;
const CLOCK_FRAME: u32 = 0x18;

/// Streamer fields. The section database holds the section count.
const DATABASE: u32 = 4;
const SECTION_COUNT: u32 = 8;
const SECTIONS: u32 = 8;
const SECTION_SIZE: u32 = 0x58;
const SECTION_ROOT: u32 = 0x1c;
/// Each section's streaming state, in an array of `(state, _)` pairs.
const STATES: u32 = 0x14;
const STATE_SIZE: u32 = 8;
const LOADED: u32 = 5;
const LOADED_AND_USED: u32 = 6;

/// A streamer's views and their fields.
const VIEW_SIZE: u32 = 0x50;
const VIEW_ACTIVE: u32 = 0x240;
const VIEW_244: u32 = 0x244;
const VIEW_FRAME: u32 = 0x248;
const VIEW_280: u32 = 0x280;
const VIEW_284: u32 = 0x284;
const VIEW_288: u32 = 0x288;

/// The number of sections, or 0 without a database.
fn section_count(c: &mut Cpu, streamer: u32) -> u32 {
    match c.bus.read32(streamer.wrapping_add(DATABASE)) {
        0 => 0,
        database => c.bus.read32(database.wrapping_add(SECTION_COUNT)),
    }
}

/// Walk the tree of every loaded section for an active view, then stamp the view with the
/// frame the walk began in. A walk can load or drop sections, so the database, the count and
/// the section table are read again for each section.
fn update_view(c: &mut Cpu, streamer: u64, view: u64) -> Flow {
    let at = streamer as u32;
    let fields = (view as u32).wrapping_mul(VIEW_SIZE).wrapping_add(at);
    if c.bus.read32(fields.wrapping_add(VIEW_ACTIVE)) == 0 {
        return Ok(());
    }
    let clock = c.bus.read32((c.g[GP][0] as u32).wrapping_add(CLOCK));
    let start = c.lw(fields.wrapping_add(VIEW_280));
    let frame = c.lw(clock.wrapping_add(CLOCK_FRAME));
    c.sw(fields.wrapping_add(VIEW_288), start);
    c.sw(fields.wrapping_add(VIEW_284), start);

    let database = c.bus.read32(at.wrapping_add(DATABASE));
    let mut more = c.bus.read32(database.wrapping_add(SECTION_COUNT)) != 0;
    let mut section = 0u32;
    while more {
        let state_at = at.wrapping_add(STATES + STATE_SIZE * section);
        let state = c.bus.read32(state_at);
        if matches!(state, LOADED | LOADED_AND_USED) {
            let sections = c.bus.read32(at.wrapping_add(SECTIONS));
            let record = sections.wrapping_add(section * SECTION_SIZE);
            let root = c.lw(record.wrapping_add(SECTION_ROOT));
            let used = (state == LOADED_AND_USED) as u64;
            call(c, UPDATE_VIEW_NODE, &[streamer, root, view, used])?;
        }
        let database = c.bus.read32(at.wrapping_add(DATABASE));
        section += 1;
        more = section < c.bus.read32(database.wrapping_add(SECTION_COUNT));
        if more {
            back_edge(c, 0x003a_9dc8);
        }
    }
    c.sw(fields.wrapping_add(VIEW_FRAME), frame);
    c.sw(fields.wrapping_add(VIEW_244), 0);
    Ok(())
}

fn a_section_count(c: &mut Cpu) {
    let count = section_count(c, arg(c, 0));
    set_ret(c, count);
    ret(c);
}

fn a_update_view(c: &mut Cpu) {
    let (streamer, view) = (arg64(c, 0), arg64(c, 1));
    enter(c, 0x70, |c| update_view(c, streamer, view));
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{fall_back, hook, prev_cell};
    use crate::difftest::GAME_GP;
    use ssx3_game_base::journaled;
    use ssx3_game_base::object_calls::testing::*;

    const GATE: u32 = gate(module_path!());
    const STREAMER: u32 = BASE + 0x1000;
    const TIME: u32 = BASE + 0x2000;
    const RECORDS: u32 = BASE + 0x3000;
    const OTHER_RECORDS: u32 = BASE + 0x3800;
    const DATA_BASE: u32 = BASE + 0x4000;
    const OTHER_DATA_BASE: u32 = BASE + 0x4100;
    /// How many trees were walked, then the last two arguments of each walk.
    const WALKS: u32 = BASE + 0x4200;

    /// The oracle skips trailing arguments the typed side passes as zero, and the upper words
    /// of small ones, so the view and its flag are kept in memory.
    fn node(c: &mut Cpu) {
        if !gated(c, GATE) {
            return fall_back(c, prev_cell(node), ssx3_ee::s13::f_003aa028__generated);
        }
        let n = c.bus.read32(WALKS);
        put(c, WALKS, n + 1);
        for (i, r) in (1..).zip([A2, A3]) {
            let lane = c.g[r][0];
            c.bus.write64(WALKS + 16 * n + 8 * i, lane);
        }
        let target = c.pc;
        faked(c, target);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let slot = std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AA028);
            hook(slot, node, prev_cell(node));
        });
    }

    journaled!(
        old_count,
        new_count,
        s13::f_003a9800__generated,
        a_section_count,
        V0
    );
    journaled!(
        old_view,
        new_view,
        s13::f_003a9d60__generated,
        a_update_view,
        Nothing
    );

    #[test]
    fn section_count_boundary() {
        compare(old_count, new_count, 24, (0, 0), &[], &|c, seed| {
            machine(c, GATE, seed, 0x003a_9800, 0);
            put(
                c,
                STREAMER + DATABASE,
                if seed % 3 == 0 { 0 } else { DATA_BASE },
            );
            put(
                c,
                DATA_BASE + SECTION_COUNT,
                [7, 0x8000_0003][seed as usize % 2],
            );
            // What a missing null check would answer.
            put(c, SECTION_COUNT, 0x55);
            c.g[A0][0] = STREAMER as u64;
        });
    }

    #[test]
    fn update_view_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            arm();
            let mut r = machine(c, GATE, seed, 0x003a_9d60, 5);
            let view = r.next_u32() % 3;
            for i in 0..0x100 {
                let v = r.next_u32();
                put(c, STREAMER + 4 * i, v);
            }
            put(c, STREAMER + DATABASE, DATA_BASE);
            put(c, STREAMER + SECTIONS, RECORDS);
            put(
                c,
                STREAMER + VIEW_SIZE * view + VIEW_ACTIVE,
                (seed % 8 != 0) as u32,
            );
            for i in 0..8 {
                let state = if seed % 4 == 3 {
                    5 + i % 2
                } else {
                    [0, 4, 5, 6, 7, 5, 6, 0x8000_0005][r.next_u32() as usize % 8]
                };
                put(c, STREAMER + STATES + STATE_SIZE * i, state);
                for table in [RECORDS, OTHER_RECORDS] {
                    let root = r.next_u32();
                    put(c, table + SECTION_SIZE * i + SECTION_ROOT, root);
                }
            }
            put(c, GAME_GP + CLOCK, TIME);
            let frame = r.next_u32();
            put(c, TIME + CLOCK_FRAME, frame);
            let count = if seed % 4 == 3 { 5 } else { r.next_u32() % 6 };
            put(c, DATA_BASE + SECTION_COUNT, count);
            put(c, OTHER_DATA_BASE + SECTION_COUNT, 2);
            let next_state = STREAMER + STATES + STATE_SIZE;
            match r.next_u32() % 10 {
                0 => store_in_call(c, 0, TIME + CLOCK_FRAME, 0x1234),
                1 => store_in_call(c, 0, STREAMER + SECTIONS, OTHER_RECORDS),
                2 => store_in_event(c, 0, STREAMER + SECTIONS, OTHER_RECORDS),
                3 => store_in_call(c, 0, STREAMER + DATABASE, OTHER_DATA_BASE),
                4 => store_in_event(c, 0, STREAMER + DATABASE, OTHER_DATA_BASE),
                5 => store_in_call(c, 1, DATA_BASE + SECTION_COUNT, 7),
                // The count is unsigned; the changed answer ends the walk again.
                6 if seed / 4 % 2 == 0 => {
                    store_in_call(c, 0, DATA_BASE + SECTION_COUNT, 0x8000_0000);
                    store_in_event(c, 1, DATA_BASE + SECTION_COUNT, 3);
                    put(c, STREAMER + STATES, 5);
                }
                7 => store_in_event(c, 0, next_state, 6),
                8 => store_in_call(c, 0, STREAMER + VIEW_SIZE * view + VIEW_280, 5),
                _ => (),
            }
            c.g[A0][0] = STREAMER as u64 | (seed as u64) << 32;
            c.g[A1][0] = view as u64 | (r.next_u32() as u64) << 32;
        };
        compare(old_view, new_view, 700, (5, 0), &[0x003a_9dc8], &setup);
    }
}

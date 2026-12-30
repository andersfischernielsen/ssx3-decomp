//! Which sections a view needs streamed in.

use crate::abi::{arg64, ret, set_ret};
use crate::call::Flow;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::object_calls::{call, enter};
use ssx3_game_base::section_cache::{
    FILE_SECTION_SIZE, MAX_SECTIONS, Streamer, section_state, section_state_address, streamer_mut,
};

/// cWorldCache_StreamerGetSectionCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_count(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a9800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_count)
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
        let count = section_count(c, x0);
        set_ret(c, count);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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

/// Where the streamer lies in its cache.
const STREAMER_IN_CACHE: u32 = 0x10;

/// In the section file.
const SECTION_COUNT: u32 = 8;
const SECTION_ROOT: u32 = 0x1c;
/// The section states.
const LOADED: u32 = 5;
const LOADED_AND_USED: u32 = 6;

/// The number of sections, or 0 without a section file.
fn section_count(c: &mut Cpu, streamer: u32) -> u32 {
    match c.read_object::<Streamer, _>(streamer, |s| s.file) {
        0 => 0,
        file => c.bus.read32(file.wrapping_add(SECTION_COUNT)),
    }
}

/// Walk the tree of every loaded section for an active view, then stamp the view with the
/// frame the walk began in. A walk can load or drop sections, so the file, the count and the
/// section table are read again after each.
fn update_view(c: &mut Cpu, streamer: u64, view: u64) -> Flow {
    let at = streamer as u32;
    let index = view as u32 as usize;
    if c.read_object::<Streamer, _>(at, |s| s.views[index].in_use) == 0 {
        return Ok(());
    }
    let clock = c.bus.read32((c.g[GP][0] as u32).wrapping_add(CLOCK));
    let frame = c.bus.read32(clock.wrapping_add(CLOCK_FRAME));
    let s = streamer_mut(c, at);
    let this_view = &mut s.views[index];
    this_view.clearance_all = this_view.radius;
    this_view.clearance = this_view.radius;

    let (mut file, mut sections) = (s.file, s.sections);
    let mut more = c.bus.read32(file.wrapping_add(SECTION_COUNT)) != 0;
    let mut section = 0u32;
    while more {
        let cache = at.wrapping_sub(STREAMER_IN_CACHE);
        let state = if section < MAX_SECTIONS {
            section_state(c, cache, section).state
        } else {
            let state_at = section_state_address(cache, section);
            c.peek_span(state_at, 4, |c| c.bus.read32(state_at))
        };
        if matches!(state, LOADED | LOADED_AND_USED) {
            let record = sections.wrapping_add(section * FILE_SECTION_SIZE);
            let root = c.lw(record.wrapping_add(SECTION_ROOT));
            let used = (state == LOADED_AND_USED) as u64;
            call(c, UPDATE_VIEW_NODE, &[streamer, root, view, used])?;
            (file, sections) = c.read_object::<Streamer, _>(at, |s| (s.file, s.sections));
        }
        section += 1;
        more = section < c.bus.read32(file.wrapping_add(SECTION_COUNT));
        if more && event_due(c) {
            deliver_event_here(c, 0x003a_9dc8);
            (file, sections) = c.read_object::<Streamer, _>(at, |s| (s.file, s.sections));
        }
    }
    let this_view = &mut streamer_mut(c, at).views[index];
    this_view.frame = frame;
    this_view.stale = 0;
    Ok(())
}

fn a_section_count(c: &mut Cpu) {
    adapt(c, e_section_count)
}

fn e_section_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_count(c, a.w(0))))
}

fn a_update_view(c: &mut Cpu) {
    let (streamer, view) = (arg64(c, 0), arg64(c, 1));
    enter(c, |c| update_view(c, streamer, view));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::difftest::fakes::{fall_back, hook};
    use crate::difftest::{adopt_stale, maybe_stale};
    use ssx3_game_base::journaled;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::section_cache::{SECTION_STATE_SIZE, SECTION_STATES};

    const GATE: u32 = gate(module_path!());
    const STREAMER: u32 = BASE + 0x1000;
    // Its fields.
    const DATABASE: u32 = 4;
    const SECTIONS: u32 = 8;
    const VIEW_SIZE: u32 = 0x50;
    const VIEW_ACTIVE: u32 = 0x240;
    const VIEW_280: u32 = 0x280;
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
            return fall_back(c);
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
            let slot = 0x003a_a028;
            hook(slot, node);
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
        compare(new_count, 24, (0, 0), &[], &|c, seed| {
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
            if seed / 6 % 2 == 0 {
                adopt_stale::<Streamer>(c, STREAMER);
            }
        });
    }

    #[test]
    fn update_view_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            arm();
            let mut r = machine(c, GATE, seed, 0x003a_9d60, 5);
            let view = r.next_u32() % 2;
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
                put(c, STREAMER + SECTION_STATES + SECTION_STATE_SIZE * i, state);
                for table in [RECORDS, OTHER_RECORDS] {
                    let root = r.next_u32();
                    put(c, table + FILE_SECTION_SIZE * i + SECTION_ROOT, root);
                }
            }
            put(c, GAME_GP + CLOCK, TIME);
            let frame = r.next_u32();
            put(c, TIME + CLOCK_FRAME, frame);
            let count = if seed % 4 == 3 { 5 } else { r.next_u32() % 6 };
            put(c, DATA_BASE + SECTION_COUNT, count);
            put(c, OTHER_DATA_BASE + SECTION_COUNT, 2);
            let next_state = STREAMER + SECTION_STATES + SECTION_STATE_SIZE;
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
                    put(c, STREAMER + SECTION_STATES, 5);
                }
                7 => store_in_event(c, 0, next_state, 6),
                8 => store_in_call(c, 0, STREAMER + VIEW_SIZE * view + VIEW_280, 5),
                _ => (),
            }
            c.g[A0][0] = STREAMER as u64 | (seed as u64) << 32;
            c.g[A1][0] = view as u64 | (r.next_u32() as u64) << 32;
            maybe_stale::<Streamer>(c, &mut r, STREAMER);
        };
        compare(new_view, 700, (5, 0), &[0x003a_9dc8], &setup);
    }
}

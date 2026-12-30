//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-1`): the AI manager's set-up, reset, tear-down and per-frame rider loops.
//!
//! The AI manager (`cAI`) is typed and the riders are read through the typed `Rider`; the
//! vtable words and lists stay in guest RAM where register-level code still reads them. Calls into code that is still register-level
//! (the rider methods, the focus/danger managers, the score statistics, the allocator, the
//! animation library, the rider vtable slots) are `gcall`/`gvcall`s by address, so the call logs
//! match the old bodies'. Same-unit callees (the destroy/reset/remove functions call each other)
//! are `gcall`s by address too.
//!
//! No floats reach RAM or a branch here; the one float is the `1.0f` in `f12` that
//! `AI_UpdateRiderPoses` leaves for its three rider calls.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the stale argument registers the old bodies leave behind for callees that do
//! not read them (a stale `a2` after a vtable call, the target address), `v0` leftovers of void
//! functions, and the `AI_SelectRaceState` jump table (read from the image: its seven entries are
//! the seven arms below; the old body jumps to the table entry, the typed one stores what that
//! arm stores).

use crate::abi::{arg, ret};
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_database, with_database};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_metrix, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const RIDER_UPDATE_SKELETON: u32 = 0x0011_eb98;
/// `SectionMan_FindLogicalSection(section)` and `PathData_EmptyHook(path_data)`.
const FIND_LOGICAL_SECTION: u32 = 0x0022_e0e0;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
pub const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the app (its `+0x84` is the game module, whose `section_man` is what the logical
/// section lookup gets).
const G_WORLD: i32 = -0x848;
/// `gp - 0x854`: the graphics manager (its `+0x10d8` is the vtable pointer of the render slot
/// interface).
const G_GFX_MANAGER: i32 = -0x854;
/// `gp + 0xd08`: the table of animation data source pointers; `gp + 0xd8c`: the animation map.
const G_ANIM_SOURCES: i32 = 0xd08;
const G_ANIM_MAP: i32 = 0xd8c;
/// The byte the game keeps for "computer players off" (`0x530000 + 0x5c11`).
const COMPUTER_PLAYERS_FLAG: u32 = 0x0053_5c11;
/// The vtable word the AI destructor stores (`0x460000 - 0x7b78`).
const AI_VTABLE: u32 = 0x0046_0000 - 0x7b78;

/// The AI manager (`cAI`) is the typed [`Ai`] (`ssx3_game_base::race`); only its vtable word
/// (`+0xcc`) stays a raw guest word.
const AI_VTABLE_WORD: u32 = 0xcc;
// Fixture-only offsets: the lists, counts and managers the boundary fixtures fill as guest
// bytes (the code reads them through the typed `Ai`).
#[cfg(test)]
const AI_ROSTER: u32 = 0x28;
#[cfg(test)]
const AI_ROSTER_COUNT: u32 = 0x78;
#[cfg(test)]
const AI_LIST2: u32 = 0x40;
#[cfg(test)]
const AI_LIST2_COUNT: u32 = 0x7c;
#[cfg(test)]
const AI_COMPUTERS: u32 = 0x48;
#[cfg(test)]
const AI_COMPUTER_COUNT: u32 = 0x80;
#[cfg(test)]
const AI_ACTORS: u32 = 0x5c;
#[cfg(test)]
const AI_ACTOR_COUNT: u32 = 0x84;
#[cfg(test)]
const AI_MISSIONS: u32 = 0x70;
#[cfg(test)]
const AI_MISSION_COUNT: u32 = 0x88;
#[cfg(test)]
const AI_FOCUS_MAN: u32 = 0xa4;
#[cfg(test)]
const AI_DANGER_MAN: u32 = 0xa8;

/// A rider object (`cPlayer`/`cComputer`/`MissionRider`, the rider handler): its ground motion's
/// `_vb$6cRider` (`+0x18`), the virtual base `cRider`, read with `vbase` (typed once the handler
/// adopts its 31 words). The roster (`+0x28`) holds riders directly; every other list (`+0x40`,
/// `+0x48`, `+0x5c`, `+0x70`) holds rider objects.
const CTRL_RIDER: u32 = 0x18;

/// A rider: the sub-object whose vtable pointer is at `+0x6c0` (destroy: slot 1, `{ delta; fn }`
/// at vtable `+8`/`+0xc`, called with flags 3; query: slot 9 at `+0x48`/`+0x4c`), the model
/// (`anim_model`) and the metrics (its statistics block starts at `+0xfc`), read through the
/// typed rider.
const RIDER_SUB: u32 = 0x6c0;
/// The vtable slots of the rider sub-object.
const SUB_SLOT_DESTROY: u32 = 1;
const SUB_SLOT_QUERY: u32 = 9;
/// The statistics block of the metrics (`RiderMetrix::totals`).
const METRIX_STATS: u32 = 0xfc;
const METRIX_STATS_SIZE: u32 = 0xac;
/// The render slot interface of the graphics manager: the vtable pointer (`+0x10d8`) and the
/// free slot method (`+0x390`/`+0x394` of the vtable: slot 0x72).
const GFX_SLOT_VTABLE: u32 = 0x10d8;
const GFX_SLOT_FREE: u32 = 0x390 / 8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

// --- The typed AI. -----------------------------------------------------------------------------

/// One of the AI's rider lists. The roster holds riders directly, every other list holds
/// controllers. The lists are the arrays of the typed [`Ai`]; an index past one is a state the
/// game never reaches and halts. The mission list is the one word `mission_rider`.
#[derive(Clone, Copy)]
pub(crate) enum RiderList {
    Roster,
    Players,
    Computers,
    Actors,
    Missions,
}

impl RiderList {
    fn count(self, a: &Ai) -> i32 {
        match self {
            RiderList::Roster => a.riders_allocated,
            RiderList::Players => a.players_allocated,
            RiderList::Computers => a.computers_allocated,
            RiderList::Actors => a.actors_allocated,
            RiderList::Missions => a.mission_riders_loaded,
        }
    }

    fn count_mut(self, a: &mut Ai) -> &mut i32 {
        match self {
            RiderList::Roster => &mut a.riders_allocated,
            RiderList::Players => &mut a.players_allocated,
            RiderList::Computers => &mut a.computers_allocated,
            RiderList::Actors => &mut a.actors_allocated,
            RiderList::Missions => &mut a.mission_riders_loaded,
        }
    }

    /// The list's "slot taken" word (the lists that have one).
    fn active_mut(self, a: &mut Ai) -> Option<&mut i32> {
        match self {
            RiderList::Computers => Some(&mut a.computers_active),
            RiderList::Actors => Some(&mut a.computer_actors_active),
            RiderList::Missions => Some(&mut a.mission_riders_active),
            RiderList::Roster | RiderList::Players => None,
        }
    }

    fn get(self, a: &Ai, i: u32) -> Option<u32> {
        let i = i as usize;
        match self {
            RiderList::Roster => a.riders.get(i).copied(),
            RiderList::Players => a.players.get(i).copied(),
            RiderList::Computers => a.computers.get(i).copied(),
            RiderList::Actors => a.actors.get(i).copied(),
            RiderList::Missions => (i == 0).then_some(a.mission_rider),
        }
    }

    fn slot_mut(self, a: &mut Ai, i: u32) -> Option<&mut u32> {
        let i = i as usize;
        match self {
            RiderList::Roster => a.riders.get_mut(i),
            RiderList::Players => a.players.get_mut(i),
            RiderList::Computers => a.computers.get_mut(i),
            RiderList::Actors => a.actors.get_mut(i),
            RiderList::Missions => (i == 0).then_some(&mut a.mission_rider),
        }
    }
}

/// The signed count of a list.
pub(crate) fn list_count(c: &mut Cpu, ai: u32, list: RiderList) -> i32 {
    c.read_object::<Ai, _>(ai, |a| list.count(a))
}

/// Entry `i` of a list; an index past the list halts (and answers 0).
pub(crate) fn list_get(c: &mut Cpu, ai: u32, list: RiderList, i: u32) -> u32 {
    match c.read_object::<Ai, _>(ai, |a| list.get(a, i)) {
        Some(v) => v,
        None => {
            c.fatal(c.pc, "AI rider list index past its array");
            0
        }
    }
}

/// Store entry `i` of a list; an index past the list halts.
pub(crate) fn list_set(c: &mut Cpu, ai: u32, list: RiderList, i: u32, v: u32) {
    let ok = match list.slot_mut(c.object::<Ai>(ai), i) {
        Some(slot) => {
            *slot = v;
            true
        }
        None => false,
    };
    if !ok {
        c.fatal(c.pc, "AI rider list index past its array");
    }
}

// --- AI_SelectRaceState. -----------------------------------------------------------------------

/// What the arm of state `n` (1..=7) stores: the handler address (`state_name`) and the offset of
/// the label inside the AI object (`handler` holds `ai + label`).
const RACE_STATES: [(u32, u32); 7] = [
    (0x0045_6c58, 0xac),
    (0x0045_6c68, 0xb0),
    (0x004a_0e90, 0xb4),
    (0x0045_6c78, 0xbc),
    (0x004a_0e98, 0xc0),
    (0x004a_0ea0, 0xc4),
    (0x0045_6c88, 0xc8),
];

/// `void AI_SelectRaceState(AI *ai, int state)` (0x113b48): for a state of 1 to 7 store the mode
/// (`state`), the label pointer (`handler`) and the handler (`state_name`) of that state; any other
/// state zeroes the three.
pub fn ai_select_race_state(c: &mut Cpu, ai: u32, state: u32) {
    let idx = state.wrapping_sub(1);
    let a = c.object::<Ai>(ai);
    if idx >= 7 {
        a.state = 0;
        a.handler = 0;
        a.state_name = 0;
        return;
    }
    let (handler, label) = RACE_STATES[idx as usize];
    a.handler = ai.wrapping_add(label);
    a.state = state as i32;
    a.state_name = handler;
}

// --- Rider metrics, set-up. --------------------------------------------------------------------

/// `void RiderMetrix_ResetStats(RiderMetrix *m)` (0x1175b8): clear the statistics block, mark
/// the last trick as none (-1) and carry the source word into the copy.
pub fn rider_metrix_reset_stats(c: &mut Cpu, this: u32) -> R<()> {
    let stats = this + METRIX_STATS;
    c.lend_span(stats, METRIX_STATS_SIZE, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, stats, 0, METRIX_STATS_SIZE)
    })?;
    with_metrix(c, this, |x| {
        x.totals.best_trick_points = -1;
        x.totals.total_points = x.points_total_initial;
    });
    Ok(())
}

/// `void AI_SetupComputerRiders(cAI *ai)` (0x128958): forget the setup count, destroy the
/// previous mission riders when there were any, create the computer riders.
pub fn ai_setup_computer_riders(c: &mut Cpu, ai: u32) -> R<()> {
    c.object::<Ai>(ai).actors_required = 0;
    if list_count(c, ai, RiderList::Missions) > 0 {
        call_ai_destroy_mission_riders(c, ai)?;
    }
    crate::ai_15::call_ai_create_computer_riders(c, ai)?;
    Ok(())
}

/// `void AI_SetupActorRiders(cAI *ai, int n)` (0x128998): look up the BE library interface, and
/// unless the "computer players off" byte is set, store `n` and create the actor riders. (The
/// instance lookup gets the caller's `a0`/`a1` left in the registers.)
pub fn ai_setup_actor_riders(c: &mut Cpu, ai: u32, n: u32) -> R<()> {
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if c.lb(COMPUTER_PLAYERS_FLAG) == 0 {
        c.object::<Ai>(ai).actors_required = n as i32;
        crate::ai_19::call_ai_create_actor_riders(c, ai)?;
    }
    Ok(())
}

/// `void AI_ResetRidersAndOrder(AI *ai)` (0x128a10): reset every rider (without clearing), then
/// put the order mode back to 0.
pub fn ai_reset_riders_and_order(c: &mut Cpu, ai: u32) -> R<()> {
    call_ai_reset_riders(c, ai, 0)?;
    ssx3_game_fe::festateloadscreen::call_ai_set_rider_order_mode_adapter(c, ai, 0)?;
    Ok(())
}

/// `void AI_PathDataInitIfEarlySection(void *p, uchar id)` (0x12a490): when the logical section
/// the world's section record names (`+0x84` of the world, `+0x78` of that) is one of the first
/// 22, run the path data hook.
/// `a1` is the caller's `id`, passed on untouched to the section lookup, which reads it.
pub fn ai_path_data_init_if_early_section(c: &mut Cpu, a1: u32) -> R<()> {
    let world = gp_word(c, G_WORLD);
    let record = rd32(c, world + 0x84);
    let id = c.read_object::<GameModule, _>(record, |g| g.section_man);
    let section = gcall(c, FIND_LOGICAL_SECTION, [id, a1])?;
    if (section as i32) < 22 {
        ssx3_game_bx::bxstringctor_4::call_path_data_empty_hook(c)?;
    }
    Ok(())
}

/// `void AI_LoadNextRider(cAI *ai)` (0x1296f8): find the first roster rider that is not loaded
/// and run its next load step.
pub fn ai_load_next_rider(c: &mut Cpu, ai: u32) -> R<()> {
    let mut i = 0u32;
    while (i as i32) < list_count(c, ai, RiderList::Roster) {
        let rider = list_get(c, ai, RiderList::Roster, i);
        if crate::rider_accessors::call_is_loaded(c, rider)? == 0 {
            let rider = list_get(c, ai, RiderList::Roster, i);
            crate::rider_22::call_rider_load_step(c, rider)?;
            return Ok(());
        }
        i += 1;
    }
    Ok(())
}

// --- Reset, restart. ---------------------------------------------------------------------------

/// `void AI_Restart(cAI *ai, int state)` (0x129768): reset the focus and danger managers, clear
/// the mode and the label, select the race state and reset every rider (clearing).
pub fn ai_restart(c: &mut Cpu, ai: u32, state: u32) -> R<()> {
    let focus = c.read_object::<Ai, _>(ai, |a| a.focus_man);
    ssx3_game_ui::focusman::call_focus_man_reset(c, focus)?;
    let danger = c.read_object::<Ai, _>(ai, |a| a.danger_man);
    crate::dangerman::call_danger_man_reset(c, danger)?;
    let a = c.object::<Ai>(ai);
    a.handler = 0;
    a.state = 0;
    crate::race_state::call_ai_set_race_state(c, ai, state)?;
    call_ai_reset_riders(c, ai, 1)?;
    Ok(())
}

/// `void AI_ResetRiders(cAI *ai, int clear)` (0x1297c8): reset the relations and counters, then
/// every roster rider that answers its sub-object's query (or all of them when `clear`), then
/// every mission rider.
pub fn ai_reset_riders(c: &mut Cpu, ai: u32, clear: u32) -> R<()> {
    crate::computer_3::call_ai_reset_rider_relations_2(c, ai)?;
    {
        let a = c.object::<Ai>(ai);
        a.tick = 0;
        if clear != 0 {
            a.event_timer_tick = 0;
        }
        a.end_of_race_timer = -1;
        a.countdown_ticks_left = 0;
    }
    if list_count(c, ai, RiderList::Roster) > 0 {
        let mut i = 0u32;
        loop {
            let rider = list_get(c, ai, RiderList::Roster, i);
            let answer = gvcall(c, rider + RIDER_SUB, 0, SUB_SLOT_QUERY, &[])?;
            if answer != 0 || clear != 0 {
                let rider = list_get(c, ai, RiderList::Roster, i);
                let stats = read_rider(c, rider, |r| r.metrix).wrapping_add(METRIX_STATS);
                c.peek_span(stats, METRIX_STATS_SIZE, |c| {
                    ssx3_game_be::beintscore::call_be_score_int_update_best_stats(c, i, stats)
                })?;
                let rider = list_get(c, ai, RiderList::Roster, i);
                crate::rider_23::call_rider_reset(c, rider)?;
            }
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Roster) {
                break;
            }
        }
    }
    if list_count(c, ai, RiderList::Missions) > 0 {
        let mut i = 0u32;
        loop {
            let controller = list_get(c, ai, RiderList::Missions, i);
            let rider = vbase(c, controller + CTRL_RIDER);
            crate::rider_23::call_rider_reset(c, rider)?;
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Missions) {
                break;
            }
        }
    }
    Ok(())
}

/// `void AI_ResetRiderStats(AI *ai)` (0x12b180): fold every roster rider's statistics into the
/// best statistics, then reset its metrics.
pub fn ai_reset_rider_stats(c: &mut Cpu, ai: u32) -> R<()> {
    if list_count(c, ai, RiderList::Roster) > 0 {
        let mut i = 0u32;
        loop {
            let rider = list_get(c, ai, RiderList::Roster, i);
            let stats = read_rider(c, rider, |r| r.metrix).wrapping_add(METRIX_STATS);
            c.peek_span(stats, METRIX_STATS_SIZE, |c| {
                ssx3_game_be::beintscore::call_be_score_int_update_best_stats(c, i, stats)
            })?;
            let rider = list_get(c, ai, RiderList::Roster, i);
            let metrix = read_rider(c, rider, |r| r.metrix);
            call_rider_metrix_reset_stats(c, metrix)?;
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Roster) {
                break;
            }
        }
    }
    Ok(())
}

/// `void AI_UpdateRiderPoses(AI *ai)` (0x129160): for every roster rider tick its animation (with
/// `f12` = 1.0), update its skeleton and rebuild the bone matrices of its model.
pub fn ai_update_rider_poses(c: &mut Cpu, ai: u32) -> R<()> {
    if list_count(c, ai, RiderList::Roster) > 0 {
        let mut i = 0u32;
        loop {
            let rider = list_get(c, ai, RiderList::Roster, i);
            crate::rider_motion::call_tick_animation(c, rider, 0x3f80_0000)?;
            let rider = list_get(c, ai, RiderList::Roster, i);
            gcall(c, RIDER_UPDATE_SKELETON, [rider])?;
            let rider = list_get(c, ai, RiderList::Roster, i);
            let model = read_rider(c, rider, |r| r.anim_model);
            ssx3_game_animation::skeleton::call_build_matrices(c, model)?;
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Roster) {
                break;
            }
        }
    }
    Ok(())
}

// --- Render slots. -----------------------------------------------------------------------------

/// `AI_Reset{Computer,Actor}RenderSlots`: clear the "slot taken" word of the AI, then for every
/// rider of the list (controllers) that holds a slot: mark the slot id -1, clear the flag, free
/// the slot through the graphics manager's render slot interface and store the id it answers
/// plus 4.
fn reset_render_slots(c: &mut Cpu, ai: u32, list: RiderList) -> R<()> {
    if let Some(w) = list.active_mut(c.object::<Ai>(ai)) {
        *w = 0;
    }
    if list_count(c, ai, list) > 0 {
        let mut i = 0u32;
        loop {
            let controller = list_get(c, ai, list, i);
            let rider = vbase(c, controller + CTRL_RIDER);
            if read_rider(c, rider, |r| r.render_flag) != 0 {
                with_rider(c, rider, |r| {
                    r.safe_render_tick = -1;
                    r.render_flag = 0;
                });
                let manager = gp_word(c, G_GFX_MANAGER);
                let controller = list_get(c, ai, list, i);
                let id = gvcall(c, manager, GFX_SLOT_VTABLE, GFX_SLOT_FREE, &[manager])?;
                let rider = vbase(c, controller + CTRL_RIDER);
                with_rider(c, rider, |r| r.safe_render_tick = id.wrapping_add(4) as i32);
            }
            i += 1;
            if (i as i32) >= list_count(c, ai, list) {
                break;
            }
        }
    }
    Ok(())
}

/// `void AI_ResetComputerRenderSlots(cAI *ai)` (0x12ab20).
pub fn ai_reset_computer_render_slots(c: &mut Cpu, ai: u32) -> R<()> {
    reset_render_slots(c, ai, RiderList::Computers)
}

/// `void AI_ResetActorRenderSlots(cAI *ai)` (0x12ac48).
pub fn ai_reset_actor_render_slots(c: &mut Cpu, ai: u32) -> R<()> {
    reset_render_slots(c, ai, RiderList::Actors)
}

/// `AI_{Computer,Actor}RidersHaveRenderSlots`: 1 when every rider of the list has a render slot
/// (all of them are asked).
fn riders_have_render_slots(c: &mut Cpu, ai: u32, list: RiderList) -> R<u32> {
    let mut all = 1;
    if list_count(c, ai, list) > 0 {
        let mut i = 0u32;
        loop {
            let controller = list_get(c, ai, list, i);
            let rider = vbase(c, controller + CTRL_RIDER);
            if crate::rider_5::call_rider_has_render_slot(c, rider)? == 0 {
                all = 0;
            }
            i += 1;
            if (i as i32) >= list_count(c, ai, list) {
                break;
            }
        }
    }
    Ok(all)
}

/// `bool AI_ComputerRidersHaveRenderSlots(cAI *ai)` (0x12abd0).
pub fn ai_computer_riders_have_render_slots(c: &mut Cpu, ai: u32) -> R<u32> {
    riders_have_render_slots(c, ai, RiderList::Computers)
}

/// `bool AI_ActorRidersHaveRenderSlots(cAI *ai)` (0x12acf8).
pub fn ai_actor_riders_have_render_slots(c: &mut Cpu, ai: u32) -> R<u32> {
    riders_have_render_slots(c, ai, RiderList::Actors)
}

// --- Tear-down. --------------------------------------------------------------------------------

/// Call the destroy method (vtable slot 1, flags 3) of the rider sub-object of a controller.
fn destroy_rider_of(c: &mut Cpu, controller: u32) -> R<()> {
    let rider = vbase(c, controller + CTRL_RIDER);
    gvcall(c, rider + RIDER_SUB, 0, SUB_SLOT_DESTROY, &[3])?;
    Ok(())
}

/// `AI_Destroy{Computer,Actor,Mission}Riders`: destroy every rider of the list (controllers),
/// clear the slots, take the count off the total, clear the count and the list's "slot taken"
/// word.
fn destroy_riders(c: &mut Cpu, ai: u32, list: RiderList) -> R<()> {
    if list_count(c, ai, list) > 0 {
        let mut i = 0u32;
        loop {
            let controller = list_get(c, ai, list, i);
            if controller != 0 {
                destroy_rider_of(c, controller)?;
            }
            list_set(c, ai, list, i, 0);
            i += 1;
            if (i as i32) >= list_count(c, ai, list) {
                break;
            }
        }
    }
    let a = c.object::<Ai>(ai);
    let total = a.riders_allocated;
    let n = list.count(a);
    if let Some(w) = list.active_mut(a) {
        *w = 0;
    }
    *list.count_mut(a) = 0;
    a.riders_allocated = total.wrapping_sub(n);
    Ok(())
}

/// `void AI_DestroyComputerRiders(cAI *ai)` (0x12ae38).
pub fn ai_destroy_computer_riders(c: &mut Cpu, ai: u32) -> R<()> {
    destroy_riders(c, ai, RiderList::Computers)
}

/// `void AI_DestroyActorRiders(cAI *ai)` (0x12aed0).
pub fn ai_destroy_actor_riders(c: &mut Cpu, ai: u32) -> R<()> {
    destroy_riders(c, ai, RiderList::Actors)
}

/// `void AI_DestroyMissionRiders(cAI *ai)` (0x12af68).
pub fn ai_destroy_mission_riders(c: &mut Cpu, ai: u32) -> R<()> {
    destroy_riders(c, ai, RiderList::Missions)
}

/// `void AI_RemoveActorRiders(cAI *ai)` (0x12b000): destroy the actor riders, refresh relations.
pub fn ai_remove_actor_riders(c: &mut Cpu, ai: u32) -> R<()> {
    call_ai_destroy_actor_riders(c, ai)?;
    crate::computer_13::call_ai_reset_rider_relations(c, ai)?;
    Ok(())
}

/// `void AI_RemoveComputerRiders(cAI *ai)` (0x12b030): destroy the computer riders, refresh
/// relations, clear the actor state.
pub fn ai_remove_computer_riders(c: &mut Cpu, ai: u32) -> R<()> {
    call_ai_destroy_computer_riders(c, ai)?;
    crate::computer_13::call_ai_reset_rider_relations(c, ai)?;
    c.object::<Ai>(ai).ready_to_race = 0;
    Ok(())
}

/// `void AI_RemoveMissionRiders(cAI *ai)` (0x12b060): destroy the mission riders, refresh
/// relations, clear the actor state.
pub fn ai_remove_mission_riders(c: &mut Cpu, ai: u32) -> R<()> {
    call_ai_destroy_mission_riders(c, ai)?;
    crate::computer_13::call_ai_reset_rider_relations(c, ai)?;
    c.object::<Ai>(ai).ready_to_race = 0;
    Ok(())
}

/// `void AI_FreeAnimDataSources(cAI *ai)` (0x12b200): free the first animation data source (the
/// old loop is a one-pass loop over index 0 of the table at `gp + 0xd08`; `ai` is not used).
pub fn ai_free_anim_sources(c: &mut Cpu) -> R<()> {
    let table = gp_word(c, G_ANIM_SOURCES);
    let source = read_database(c, table, |d| d.data_sources[0]);
    if source != 0 {
        let map = gp_word(c, G_ANIM_MAP);
        ssx3_game_animation::mdfarchive::call_unregister_bank(c, map, source)?;
        let table = gp_word(c, G_ANIM_SOURCES);
        with_database(c, table, |d| d.data_sources[0] = 0);
        ssx3_game_animation::animmodel::call_free_chan_caches(c, table, 0)?;
        ssx3_game_animation::animmodel::call_adf_dtor(c, source, 3)?;
    }
    Ok(())
}

/// `void AI_DestroyAllRiders(cAI *ai)` (0x12b090): fold every roster rider's statistics into the
/// best statistics, destroy the second list's riders (and clear its slots), then the mission,
/// computer and actor riders, free the animation data sources and clear the counts.
pub fn ai_destroy_all_riders(c: &mut Cpu, ai: u32) -> R<()> {
    if list_count(c, ai, RiderList::Roster) > 0 {
        let mut i = 0u32;
        loop {
            let rider = list_get(c, ai, RiderList::Roster, i);
            let stats = read_rider(c, rider, |r| r.metrix).wrapping_add(METRIX_STATS);
            c.peek_span(stats, METRIX_STATS_SIZE, |c| {
                ssx3_game_be::beintscore::call_be_score_int_update_best_stats(c, i, stats)
            })?;
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Roster) {
                break;
            }
        }
    }
    if list_count(c, ai, RiderList::Players) > 0 {
        let mut i = 0u32;
        loop {
            let controller = list_get(c, ai, RiderList::Players, i);
            if controller != 0 {
                destroy_rider_of(c, controller)?;
            }
            list_set(c, ai, RiderList::Players, i, 0);
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Players) {
                break;
            }
        }
    }
    call_ai_destroy_mission_riders(c, ai)?;
    call_ai_destroy_computer_riders(c, ai)?;
    call_ai_destroy_actor_riders(c, ai)?;
    {
        let a = c.object::<Ai>(ai);
        a.players_allocated = 0;
        a.riders_allocated = 0;
    }
    call_ai_free_anim_sources(c)?;
    c.object::<Ai>(ai).race_rank_type = 0;
    Ok(())
}

/// `void AI_dtor(cAI *ai, int flags)` (0x1287b8): store the vtable, destroy all riders, delete
/// the focus and danger managers, and the AI itself when bit 0 of `flags` is set. The vtable
/// word stays a guest word (virtual calls load their targets through it).
pub fn ai_dtor(c: &mut Cpu, ai: u32, flags: u32) -> R<()> {
    wr32(c, ai + AI_VTABLE_WORD, AI_VTABLE);
    call_ai_destroy_all_riders(c, ai)?;
    let focus = c.read_object::<Ai, _>(ai, |a| a.focus_man);
    ssx3_game_mem::delete::call_builtin_delete_a(c, focus)?;
    let danger = c.read_object::<Ai, _>(ai, |a| a.danger_man);
    ssx3_game_mem::delete::call_builtin_delete_a(c, danger)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, ai)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_select_race_state(c: &mut Cpu) {
    let (ai, state) = (arg(c, 0), arg(c, 1));
    ai_select_race_state(c, ai, state);
    ret(c);
}

fn a_rider_metrix_reset_stats(c: &mut Cpu) {
    adapt(c, e_rider_metrix_reset_stats)
}

fn e_rider_metrix_reset_stats(c: &mut Cpu, a: &Args) -> Done {
    rider_metrix_reset_stats(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_dtor(c: &mut Cpu) {
    adapt(c, e_ai_dtor)
}

fn e_ai_dtor(c: &mut Cpu, a: &Args) -> Done {
    ai_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_setup_computer_riders(c: &mut Cpu) {
    adapt(c, e_ai_setup_computer_riders)
}

fn e_ai_setup_computer_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_setup_computer_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_setup_actor_riders(c: &mut Cpu) {
    adapt(c, e_ai_setup_actor_riders)
}

fn e_ai_setup_actor_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_setup_actor_riders(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_reset_riders_and_order(c: &mut Cpu) {
    adapt(c, e_ai_reset_riders_and_order)
}

fn e_ai_reset_riders_and_order(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_riders_and_order(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_update_rider_poses(c: &mut Cpu) {
    adapt(c, e_ai_update_rider_poses)
}

fn e_ai_update_rider_poses(c: &mut Cpu, a: &Args) -> Done {
    ai_update_rider_poses(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_load_next_rider(c: &mut Cpu) {
    adapt(c, e_ai_load_next_rider)
}

fn e_ai_load_next_rider(c: &mut Cpu, a: &Args) -> Done {
    ai_load_next_rider(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_restart(c: &mut Cpu) {
    adapt(c, e_ai_restart)
}

fn e_ai_restart(c: &mut Cpu, a: &Args) -> Done {
    ai_restart(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_reset_riders(c: &mut Cpu) {
    adapt(c, e_ai_reset_riders)
}

fn e_ai_reset_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_riders(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_reset_computer_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_reset_computer_render_slots)
}

fn e_ai_reset_computer_render_slots(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_computer_render_slots(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_reset_actor_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_reset_actor_render_slots)
}

fn e_ai_reset_actor_render_slots(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_actor_render_slots(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_computer_riders_have_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_computer_riders_have_render_slots)
}

fn e_ai_computer_riders_have_render_slots(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_computer_riders_have_render_slots(c, a.w(0))?))
}

fn a_ai_actor_riders_have_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_actor_riders_have_render_slots)
}

fn e_ai_actor_riders_have_render_slots(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_actor_riders_have_render_slots(c, a.w(0))?))
}

fn a_ai_destroy_computer_riders(c: &mut Cpu) {
    adapt(c, e_ai_destroy_computer_riders)
}

fn e_ai_destroy_computer_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_destroy_computer_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_destroy_actor_riders(c: &mut Cpu) {
    adapt(c, e_ai_destroy_actor_riders)
}

fn e_ai_destroy_actor_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_destroy_actor_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_destroy_mission_riders(c: &mut Cpu) {
    adapt(c, e_ai_destroy_mission_riders)
}

fn e_ai_destroy_mission_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_destroy_mission_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_remove_actor_riders(c: &mut Cpu) {
    adapt(c, e_ai_remove_actor_riders)
}

fn e_ai_remove_actor_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_remove_actor_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_remove_computer_riders(c: &mut Cpu) {
    adapt(c, e_ai_remove_computer_riders)
}

fn e_ai_remove_computer_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_remove_computer_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_remove_mission_riders(c: &mut Cpu) {
    adapt(c, e_ai_remove_mission_riders)
}

fn e_ai_remove_mission_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_remove_mission_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_destroy_all_riders(c: &mut Cpu) {
    adapt(c, e_ai_destroy_all_riders)
}

fn e_ai_destroy_all_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_destroy_all_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_reset_rider_stats(c: &mut Cpu) {
    adapt(c, e_ai_reset_rider_stats)
}

fn e_ai_reset_rider_stats(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_rider_stats(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_path_data_init_if_early_section(c: &mut Cpu) {
    adapt(c, e_ai_path_data_init_if_early_section)
}

fn e_ai_path_data_init_if_early_section(c: &mut Cpu, a: &Args) -> Done {
    ai_path_data_init_if_early_section(c, a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_free_anim_sources(c: &mut Cpu) {
    adapt(c, e_ai_free_anim_sources)
}

fn e_ai_free_anim_sources(c: &mut Cpu, _: &Args) -> Done {
    ai_free_anim_sources(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AI_SelectRaceState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_select_race_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113b48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_select_race_state)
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
        let (ai, state) = (x0, x1);
        ai_select_race_state(c, ai, state);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ResetStats called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_metrix_reset_stats(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001175b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_metrix_reset_stats)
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
        let ra = c.g[RA][0];
        let r = rider_metrix_reset_stats(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_SetupComputerRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_setup_computer_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00128958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_setup_computer_riders)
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
        let ra = c.g[RA][0];
        let r = ai_setup_computer_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_SetupActorRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_setup_actor_riders(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00128998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_setup_actor_riders)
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
        let ra = c.g[RA][0];
        let r = ai_setup_actor_riders(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_LoadNextRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_load_next_rider(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001296f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_load_next_rider)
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
        let ra = c.g[RA][0];
        let r = ai_load_next_rider(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_ResetRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_reset_riders(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001297c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_reset_riders)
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
        let ra = c.g[RA][0];
        let r = ai_reset_riders(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_DestroyComputerRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_destroy_computer_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012ae38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_destroy_computer_riders)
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
        let ra = c.g[RA][0];
        let r = ai_destroy_computer_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_DestroyActorRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_destroy_actor_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012aed0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_destroy_actor_riders)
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
        let ra = c.g[RA][0];
        let r = ai_destroy_actor_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_DestroyMissionRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_destroy_mission_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012af68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_destroy_mission_riders)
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
        let ra = c.g[RA][0];
        let r = ai_destroy_mission_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_DestroyAllRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_destroy_all_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012b090;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_destroy_all_riders)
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
        let ra = c.g[RA][0];
        let r = ai_destroy_all_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_FreeAnimDataSources called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_free_anim_sources(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012b200;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_free_anim_sources)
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
        let r = ai_free_anim_sources(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_3b48, a_ai_select_race_state, "AI_SelectRaceState"),
    (
        0x0011_75b8,
        a_rider_metrix_reset_stats,
        "RiderMetrix_ResetStats",
    ),
    (0x0012_87b8, a_ai_dtor, "AI_dtor"),
    (
        0x0012_8958,
        a_ai_setup_computer_riders,
        "AI_SetupComputerRiders",
    ),
    (0x0012_8998, a_ai_setup_actor_riders, "AI_SetupActorRiders"),
    (
        0x0012_8a10,
        a_ai_reset_riders_and_order,
        "AI_ResetRidersAndOrder",
    ),
    (0x0012_9160, a_ai_update_rider_poses, "AI_UpdateRiderPoses"),
    (0x0012_96f8, a_ai_load_next_rider, "AI_LoadNextRider"),
    (0x0012_9768, a_ai_restart, "AI_Restart"),
    (0x0012_97c8, a_ai_reset_riders, "AI_ResetRiders"),
    (
        0x0012_a490,
        a_ai_path_data_init_if_early_section,
        "AI_PathDataInitIfEarlySection",
    ),
    (
        0x0012_ab20,
        a_ai_reset_computer_render_slots,
        "AI_ResetComputerRenderSlots",
    ),
    (
        0x0012_abd0,
        a_ai_computer_riders_have_render_slots,
        "AI_ComputerRidersHaveRenderSlots",
    ),
    (
        0x0012_ac48,
        a_ai_reset_actor_render_slots,
        "AI_ResetActorRenderSlots",
    ),
    (
        0x0012_acf8,
        a_ai_actor_riders_have_render_slots,
        "AI_ActorRidersHaveRenderSlots",
    ),
    (
        0x0012_ae38,
        a_ai_destroy_computer_riders,
        "AI_DestroyComputerRiders",
    ),
    (
        0x0012_aed0,
        a_ai_destroy_actor_riders,
        "AI_DestroyActorRiders",
    ),
    (
        0x0012_af68,
        a_ai_destroy_mission_riders,
        "AI_DestroyMissionRiders",
    ),
    (
        0x0012_b000,
        a_ai_remove_actor_riders,
        "AI_RemoveActorRiders",
    ),
    (
        0x0012_b030,
        a_ai_remove_computer_riders,
        "AI_RemoveComputerRiders",
    ),
    (
        0x0012_b060,
        a_ai_remove_mission_riders,
        "AI_RemoveMissionRiders",
    ),
    (0x0012_b090, a_ai_destroy_all_riders, "AI_DestroyAllRiders"),
    (0x0012_b180, a_ai_reset_rider_stats, "AI_ResetRiderStats"),
    (
        0x0012_b200,
        a_ai_free_anim_sources,
        "AI_FreeAnimDataSources",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 150;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6000;
    const MAGIC: u32 = 0x5e07_0000;
    /// The call counter and the script of results the faked callees answer from.
    const COUNTER: u32 = DATA + 0x6010;
    const SCRIPT: u32 = DATA + 0x6040;
    /// Where the wrappers store `v0`.
    const RESULT: u32 = DATA + 0x6020;
    /// Fixture data: the AI object, the controller records, the riders, the vtables.
    const AI: u32 = DATA + 0x10000;
    const CTRLS: u32 = DATA + 0x11000;
    const RIDERS: u32 = DATA + 0x12000;
    const RIDER_STRIDE: u32 = 0x1000;
    const VT_RIDER: u32 = DATA + 0x20000;
    const VT_GFX: u32 = DATA + 0x21000;
    const MGR: u32 = DATA + 0x22000;
    const ANIM_TABLE: u32 = DATA + 0x23000;
    const WORLD: u32 = DATA + 0x24000;
    const RECORD: u32 = DATA + 0x24200;
    /// A guest function with an override slot, used as the vtable methods.
    const VMETH: u32 = 0x0011_d660;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn ctrl(k: u32) -> u32 {
        CTRLS + 0x40 * (k % 6)
    }

    fn rider(k: u32) -> u32 {
        RIDERS + RIDER_STRIDE * (k % 6)
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Every faked callee answers the next word of the script.
    fn scripted(c: &mut Cpu) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let v = c.bus.read32(SCRIPT + 4 * (n % 16));
        answer(c, v)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    scripted(c)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_set_race_state s00 OVERRIDE_00113B10 f_00113b10__generated;
        fake_set_order_mode s00 OVERRIDE_00128A48 f_00128a48__generated;
        fake_create_computer s00 OVERRIDE_00129E20 f_00129e20__generated;
        fake_create_actor s00 OVERRIDE_00129FF8 f_00129ff8__generated;
        fake_reset_riders s00 OVERRIDE_001297C8 f_001297c8__generated;
        fake_destroy_computer s00 OVERRIDE_0012AE38 f_0012ae38__generated;
        fake_destroy_actor s00 OVERRIDE_0012AED0 f_0012aed0__generated;
        fake_destroy_mission s00 OVERRIDE_0012AF68 f_0012af68__generated;
        fake_destroy_all s00 OVERRIDE_0012B090 f_0012b090__generated;
        fake_relations s00 OVERRIDE_0010F3B8 f_0010f3b8__generated;
        fake_relations_2 s00 OVERRIDE_0010F398 f_0010f398__generated;
        fake_free_anim s00 OVERRIDE_0012B200 f_0012b200__generated;
        fake_focus_reset s00 OVERRIDE_00103358 f_00103358__generated;
        fake_danger_reset s00 OVERRIDE_00101688 f_00101688__generated;
        fake_rider_reset s00 OVERRIDE_0011D390 f_0011d390__generated;
        fake_is_loaded s00 OVERRIDE_0011D640 f_0011d640__generated;
        fake_load_step s00 OVERRIDE_0011C298 f_0011c298__generated;
        fake_has_slot s00 OVERRIDE_0011C0E0 f_0011c0e0__generated;
        fake_tick s00 OVERRIDE_0011EB60 f_0011eb60__generated;
        fake_skeleton s00 OVERRIDE_0011EB98 f_0011eb98__generated;
        fake_metrix_reset s00 OVERRIDE_001175B8 f_001175b8__generated;
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated;
        fake_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated;
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated;
        fake_best_stats s01 OVERRIDE_00154A58 f_00154a58__generated;
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated;
        fake_bones s10 OVERRIDE_003103F0 f_003103f0__generated;
        fake_free_chan s10 OVERRIDE_00311110 f_00311110__generated;
        fake_adf_dtor s10 OVERRIDE_003112C8 f_003112c8__generated;
        fake_unregister s10 OVERRIDE_00314FE8 f_00314fe8__generated;
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated;
        fake_find_section s05 OVERRIDE_0022E0E0 f_0022e0e0__generated;
        fake_path_hook s07 OVERRIDE_0026ADA0 f_0026ada0__generated;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with a script of results, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                script(c, &mut r);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The results the faked callees answer: about half zero, the rest small, -1, a sign bit or
    /// a value past the early-section limit of the path data check.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 2 == 0 {
                0
            } else {
                pick(r, &[1, 2, 0xffff_ffff, 3, 0x8000_0000, 7, 22, 100, 21])
            };
            put32(c, SCRIPT + 4 * i, v);
        }
    }

    /// A random multiple of 4 that fits an `i16` (a vtable `this` delta).
    fn delta(r: &mut Rng) -> u32 {
        (r.next_u32() as i16 as i32 & !3) as u32
    }

    /// The whole world of the AI fixtures: the AI object with random fields, counts that fit
    /// their lists (sometimes -1), lists of controllers/riders (sometimes a null entry), the
    /// riders with the vtable of their sub-object, the graphics manager, the anim source table
    /// and the world chain of the path data check.
    fn world(c: &mut Cpu, r: &mut Rng) {
        const RIDER_SLOT_TAKEN: u32 = 0x884;
        fill(c, r, AI, 0x60);
        for k in 0..6 {
            fill(c, r, rider(k), 0x240);
            put32(c, rider(k) + RIDER_SUB, VT_RIDER);
            put32(c, rider(k) + RIDER_SLOT_TAKEN, pick(r, &[0, 1, 5]));
            put32(c, ctrl(k) + CTRL_RIDER, rider(k));
        }
        let cnt = |r: &mut Rng, max: u32| {
            if r.next_u32() % 9 == 0 {
                0xffff_ffffu32
            } else {
                r.next_u32() % (max + 1)
            }
        };
        let total = cnt(r, 3);
        put32(c, AI + AI_ROSTER_COUNT, total);
        put32(c, AI + AI_LIST2_COUNT, cnt(r, 2));
        put32(c, AI + AI_COMPUTER_COUNT, cnt(r, 3));
        put32(c, AI + AI_ACTOR_COUNT, cnt(r, 3));
        // The mission list is one word (`Ai::mission_rider`): at most one entry.
        put32(c, AI + AI_MISSION_COUNT, cnt(r, 1));
        for i in 0..3 {
            put32(c, AI + AI_ROSTER + 4 * i, rider(i + r.next_u32() % 3));
        }
        for (base, n) in [
            (AI_LIST2, 2u32),
            (AI_COMPUTERS, 3),
            (AI_ACTORS, 3),
            (AI_MISSIONS, 2),
        ] {
            for i in 0..n {
                let e = if r.next_u32() % 5 == 0 {
                    0
                } else {
                    ctrl(i + r.next_u32() % 3)
                };
                put32(c, AI + base + 4 * i, e);
            }
        }
        put32(c, AI + AI_FOCUS_MAN, DATA + 0x25000);
        put32(c, AI + AI_DANGER_MAN, DATA + 0x25100);
        // The rider sub-object vtable: destroy (slot 1) and query (slot 9).
        for off in [8u32, 0x48] {
            let d = delta(r);
            c.bus.write16(VT_RIDER + off, d as u16);
            put32(c, VT_RIDER + off + 4, VMETH);
        }
        // The graphics manager and its render slot interface.
        put32(c, GAME_GP.wrapping_sub(0x854), MGR);
        put32(c, MGR + GFX_SLOT_VTABLE, VT_GFX);
        let d = delta(r);
        c.bus.write16(VT_GFX + 0x390, d as u16);
        put32(c, VT_GFX + 0x394, VMETH);
        // The animation data sources.
        put32(c, GAME_GP + 0xd08, ANIM_TABLE);
        put32(c, GAME_GP + 0xd8c, DATA + 0x26000);
        let source = pick(r, &[0, DATA + 0x26100]);
        put32(c, ANIM_TABLE, source);
        // The world chain of the path data check.
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        put32(c, WORLD + 0x84, RECORD);
        put32(c, RECORD + 0x78, DATA + 0x27000);
        let flag = pick(r, &[0, 1, 0x80]);
        c.bus.write8(COMPUTER_PLAYERS_FLAG, flag as u8);
        // Half the seeds: the rider objects' `_vb$6cRider` words are live typed words with wrong
        // bytes behind them (after every raw write of the world), so a raw read of one fails.
        if r.next_u32() % 2 == 1 {
            for k in 0..6 {
                adopt_stale::<VbPtr>(c, ctrl(k) + CTRL_RIDER);
            }
        }
    }

    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! boundary_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident, |$c:ident, $r:ident| $fix:expr) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|$c, $r| $fix);
            }
        };
    }

    /// Fixtures that take the AI object alone.
    macro_rules! ai_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            boundary_test!($test, $addr, $gen, $adapter, |c, r| {
                world(c, r);
                args(c, &[AI]);
            });
        };
    }

    // --- AI_SelectRaceState. ---------------------------------------------------------------------
    // Branches: the seven table arms (states 1..7), the out-of-range zeroing (0, 8, -1).

    #[test]
    fn ai_select_race_state_boundary() {
        const TABLE: [u32; 7] = [
            0x0011_3b74,
            0x0011_3b94,
            0x0011_3ba8,
            0x0011_3bbc,
            0x0011_3bd0,
            0x0011_3be4,
            0x0011_3bf8,
        ];
        run(a_ai_select_race_state, 0x0011_3b48, SEEDS, &|c, r| {
            world(c, r);
            for (i, t) in TABLE.iter().enumerate() {
                put32(c, 0x0045_6ca0 + 4 * i as u32, *t);
            }
            let state = pick(
                r,
                &[1, 2, 3, 4, 5, 6, 7, 0, 8, 0xffff_ffff, 0x8000_0001, 3, 5],
            );
            args(c, &[AI, state]);
        });
    }

    // --- Rider metrics, set-up. -----------------------------------------------------------------

    boundary_test!(
        rider_metrix_reset_stats_boundary,
        0x0011_75b8,
        f_001175b8__generated,
        a_rider_metrix_reset_stats,
        |c, r| {
            world(c, r);
            args(c, &[rider(r.next_u32() % 6)]);
        }
    );

    // Branches: free flag set or not (bit 0 of the flags, also with other bits).
    boundary_test!(
        ai_dtor_boundary,
        0x0012_87b8,
        f_001287b8__generated,
        a_ai_dtor,
        |c, r| {
            world(c, r);
            let flags = pick(r, &[0, 1, 2, 3, 0x1_0001, 0xffff_ffff, 0xffff_fffe]);
            args(c, &[AI, flags]);
        }
    );

    // Branches: mission count positive (destroy) or not, then the create call.
    ai_test!(
        ai_setup_computer_riders_boundary,
        0x0012_8958,
        f_00128958__generated,
        a_ai_setup_computer_riders
    );

    // Branches: the "computer players off" byte zero (store and create) or set.
    boundary_test!(
        ai_setup_actor_riders_boundary,
        0x0012_8998,
        f_00128998__generated,
        a_ai_setup_actor_riders,
        |c, r| {
            world(c, r);
            args(c, &[AI, pick(r, &[0, 1, 4, 6])]);
        }
    );

    ai_test!(
        ai_reset_riders_and_order_boundary,
        0x0012_8a10,
        f_00128a10__generated,
        a_ai_reset_riders_and_order
    );

    // Branches: the section below 22 (hook call) or not, from the faked search's answer.
    boundary_test!(
        ai_path_data_init_if_early_section_boundary,
        0x0012_a490,
        f_0012a490__generated,
        a_ai_path_data_init_if_early_section,
        |c, r| {
            world(c, r);
            args(c, &[DATA + 0x28000, pick(r, &[0, 5, 0xff])]);
        }
    );

    // Branches: no roster (or a negative count) / one or more riders, the rider calls in order.
    ai_test!(
        ai_update_rider_poses_boundary,
        0x0012_9160,
        f_00129160__generated,
        a_ai_update_rider_poses
    );

    // Branches: a rider that is loaded (next one) or not (load step and stop), no roster, all
    // loaded (the script's zero/nonzero answers reach each case).
    ai_test!(
        ai_load_next_rider_boundary,
        0x0012_96f8,
        f_001296f8__generated,
        a_ai_load_next_rider
    );

    boundary_test!(
        ai_restart_boundary,
        0x0012_9768,
        f_00129768__generated,
        a_ai_restart,
        |c, r| {
            world(c, r);
            args(c, &[AI, pick(r, &[0, 1, 3, 7, 0xffff_ffff])]);
        }
    );

    // Branches: clear set or not, the query answer zero/nonzero per rider, no roster, no
    // missions, mission loop.
    boundary_test!(
        ai_reset_riders_boundary,
        0x0012_97c8,
        f_001297c8__generated,
        a_ai_reset_riders,
        |c, r| {
            world(c, r);
            args(c, &[AI, pick(r, &[0, 1, 1, 0, 2, 0xffff_ffff])]);
        }
    );

    // --- Render slots. -----------------------------------------------------------------------------

    // Branches: no riders, riders with and without a slot, both lists.
    ai_test!(
        ai_reset_computer_render_slots_boundary,
        0x0012_ab20,
        f_0012ab20__generated,
        a_ai_reset_computer_render_slots
    );
    ai_test!(
        ai_reset_actor_render_slots_boundary,
        0x0012_ac48,
        f_0012ac48__generated,
        a_ai_reset_actor_render_slots
    );

    wrapped_v0!(
        new_computer_have_slots,
        a_ai_computer_riders_have_render_slots
    );
    wrapped_v0!(new_actor_have_slots, a_ai_actor_riders_have_render_slots);

    // Branches: the result 1 (empty list, all riders have one) and 0 (some answer zero); the
    // result goes to RAM for comparison.
    #[test]
    fn ai_computer_riders_have_render_slots_boundary() {
        run(new_computer_have_slots, 0x0012_abd0, SEEDS, &|c, r| {
            world(c, r);
            args(c, &[AI]);
        });
    }

    #[test]
    fn ai_actor_riders_have_render_slots_boundary() {
        run(new_actor_have_slots, 0x0012_acf8, SEEDS, &|c, r| {
            world(c, r);
            args(c, &[AI]);
        });
    }

    // --- Tear-down. -------------------------------------------------------------------------------

    // Branches: no riders / negative count, null entries (skipped), riders destroyed.
    ai_test!(
        ai_destroy_computer_riders_boundary,
        0x0012_ae38,
        f_0012ae38__generated,
        a_ai_destroy_computer_riders
    );
    ai_test!(
        ai_destroy_actor_riders_boundary,
        0x0012_aed0,
        f_0012aed0__generated,
        a_ai_destroy_actor_riders
    );
    ai_test!(
        ai_destroy_mission_riders_boundary,
        0x0012_af68,
        f_0012af68__generated,
        a_ai_destroy_mission_riders
    );
    ai_test!(
        ai_remove_actor_riders_boundary,
        0x0012_b000,
        f_0012b000__generated,
        a_ai_remove_actor_riders
    );
    ai_test!(
        ai_remove_computer_riders_boundary,
        0x0012_b030,
        f_0012b030__generated,
        a_ai_remove_computer_riders
    );
    ai_test!(
        ai_remove_mission_riders_boundary,
        0x0012_b060,
        f_0012b060__generated,
        a_ai_remove_mission_riders
    );

    // Branches: roster loop (none / some), list-2 loop with null entries, then the fixed tail.
    ai_test!(
        ai_destroy_all_riders_boundary,
        0x0012_b090,
        f_0012b090__generated,
        a_ai_destroy_all_riders
    );
    ai_test!(
        ai_reset_rider_stats_boundary,
        0x0012_b180,
        f_0012b180__generated,
        a_ai_reset_rider_stats
    );

    // Branches: the first source null (nothing) or set (unregister, clear, free, destroy).
    ai_test!(
        ai_free_anim_sources_boundary,
        0x0012_b200,
        f_0012b200__generated,
        a_ai_free_anim_sources
    );
}

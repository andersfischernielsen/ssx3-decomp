//! Walks over the UI states: draw and update them, find one, close them all.
//!
//! The manager has two lists: the background states, and the stack on top of them. A state's
//! own method can close it or any other state, so the links stay in guest RAM and are read where
//! the original reads them.

use crate::abi::{arg, arg64, ret};
use crate::call::{Flow, Frame, Unwound};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{Held, back_edge, call, enter, method};
use std::ops::ControlFlow::{self, Break, Continue};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (UPDATE_SCREENS, a_update_screens, "UIState_UpdateScreens"),
    (
        0x0039_ea90,
        a_restart_state_in_phase,
        "UIStateMgr_RestartStateInPhase",
    ),
    (
        0x0039_eb60,
        a_has_state_in_phase,
        "UIStateMgr_HasStateInPhase",
    ),
    (0x0039_ebe0, a_render, "UIStateMgr_Render"),
    (0x0039_f100, a_update, "UIStateMgr_Update"),
    (
        0x0039_f7b8,
        a_set_parent_chain_visible,
        "UIStateMgr_SetParentChainVisible",
    ),
    (CLOSE_ALL.entry, a_close_all, "UIStateMgr_CloseAll"),
    (FIND_STATE.entry, a_find_state, "UIStateMgr_FindState"),
    (
        ACTIVE_STATE.entry,
        a_get_active_state,
        "UIStateMgr_GetActiveState",
    ),
];

const LIST_FIRST: u32 = 0x0039_7840;
const NODE_IS_SENTINEL: u32 = 0x0039_7718;
const UPDATE_SCREEN: u32 = 0x0039_d778;
const UPDATE_SCREENS: u32 = 0x0039_e868;
const PROCESS_STATES: u32 = 0x0039_ecb0;

/// The manager's second list; the first is at its start.
const STACK: u32 = 0x1c;

/// Fields of a state. A screen has the same link.
const NEXT: u32 = 4;
const TABLE: u32 = 8;
const ID: u32 = 0xc;
const FLAGS: u32 = 0x1c;
const PARENT: u32 = 0x20;
const SCREENS: u32 = 0x24;

/// Method table offsets.
const UPDATE: u32 = 0x60;
const RENDER: u32 = 0x78;

/// Bits of a state's flags. `SetParentChainVisible` switches the first, which makes the state
/// draw; `ACTIVE` makes it update.
const VISIBLE: u32 = 1 << 3;
const FIRST_TIME: u32 = 1 << 4;
const ACTIVE: u32 = 1 << 5;
const BIT_6: u32 = 1 << 6;
const PENDING_DELETE: u32 = 1 << 7;
/// The phase of the state's life.
const PHASE_SHIFT: u32 = 8;
const PHASE_MASK: u32 = 0x3f << PHASE_SHIFT;
const RESTARTED: u32 = 2;
/// From here on a state is on its way out and keeps its visibility.
const LEAVING: u32 = 6;
const CLOSING: u32 = 7;

fn field(c: &mut Cpu, state: u64, offset: u32) -> u32 {
    c.bus.read32((state as u32).wrapping_add(offset))
}

fn set_flags(c: &mut Cpu, state: u64, flags: u32) {
    c.sw((state as u32).wrapping_add(FLAGS), flags as u64);
}

fn next(c: &mut Cpu, node: u64) -> u64 {
    c.lw((node as u32).wrapping_add(NEXT))
}

fn phase(flags: u32) -> u32 {
    (flags & PHASE_MASK) >> PHASE_SHIFT
}

fn in_phase(flags: u32, phase: u32) -> u32 {
    flags & !PHASE_MASK | phase << PHASE_SHIFT
}

fn is_sentinel(c: &mut Cpu, node: u64) -> Result<bool, Unwound> {
    Ok(call(c, NODE_IS_SENTINEL, &[node])? != 0)
}

fn update_screens(c: &mut Cpu, state: u64) -> Flow {
    let screens = sx((state as u32).wrapping_add(SCREENS));
    let mut screen = call(c, LIST_FIRST, &[screens])?;
    if screen == 0 {
        return Ok(());
    }
    loop {
        call(c, UPDATE_SCREEN, &[screen])?;
        screen = next(c, screen);
        if is_sentinel(c, screen)? {
            return Ok(());
        }
        back_edge(c, 0x0039_e888);
    }
}

/// The first state of `list` in `phase` with bit 6 clear, and its flags.
fn state_in_phase(
    c: &mut Cpu,
    list: u64,
    wanted: i8,
    head: u32,
) -> Result<Option<(u64, u32)>, Unwound> {
    let mut state = call(c, LIST_FIRST, &[list])?;
    if state == 0 {
        return Ok(None);
    }
    let mut flags = field(c, state, FLAGS);
    loop {
        if phase(flags) as i32 == wanted as i32 && flags & BIT_6 == 0 {
            return Ok(Some((state, flags)));
        }
        state = next(c, state);
        if is_sentinel(c, state)? {
            return Ok(None);
        }
        flags = field(c, state, FLAGS);
        back_edge(c, head);
    }
}

/// Take the first state in `phase` back to the start of its life.
fn restart_state_in_phase(c: &mut Cpu, list: u64, phase: i8) -> Result<bool, Unwound> {
    let Some((state, flags)) = state_in_phase(c, list, phase, 0x0039_ead8)? else {
        return Ok(false);
    };
    let flags = in_phase(flags, RESTARTED) | VISIBLE | FIRST_TIME | ACTIVE;
    set_flags(c, state, flags);
    Ok(true)
}

fn render_list(c: &mut Cpu, list: u64, head: u32) -> Flow {
    let mut state = call(c, LIST_FIRST, &[list])?;
    if state == 0 {
        return Ok(());
    }
    let mut flags = field(c, state, FLAGS);
    loop {
        if flags & VISIBLE != 0 {
            let table = field(c, state, TABLE);
            method(c, state as u32, table, RENDER, Held::Table, &[])?;
        }
        state = next(c, state);
        if is_sentinel(c, state)? {
            return Ok(());
        }
        flags = field(c, state, FLAGS);
        back_edge(c, head);
    }
}

fn stack_of(manager: u64) -> u64 {
    sx((manager as u32).wrapping_add(STACK))
}

fn render(c: &mut Cpu, manager: u64) -> Flow {
    render_list(c, manager, 0x0039_ec08)?;
    render_list(c, stack_of(manager), 0x0039_ec58)
}

/// Move the states through their phases, again if anything changed, then update the stack.
fn update(c: &mut Cpu, manager: u64) -> Flow {
    if call(c, PROCESS_STATES, &[manager])? != 0 {
        call(c, PROCESS_STATES, &[manager])?;
    }
    let mut state = call(c, LIST_FIRST, &[stack_of(manager)])?;
    if state == 0 {
        return Ok(());
    }
    let mut flags = field(c, state, FLAGS);
    loop {
        if flags & ACTIVE != 0 {
            let table = field(c, state, TABLE);
            method(c, state as u32, table, UPDATE, Held::Table, &[])?;
        } else {
            // The original's test of the bit.
            c.g[V0][0] = 0;
        }
        call(c, UPDATE_SCREENS, &[state])?;
        state = next(c, state);
        if is_sentinel(c, state)? {
            return Ok(());
        }
        flags = field(c, state, FLAGS);
        back_edge(c, 0x0039_f140);
    }
}

fn set_visible(c: &mut Cpu, state: u64, flags: u32, visible: bool) {
    if phase(flags) < LEAVING {
        let bit = if visible { VISIBLE } else { 0 };
        set_flags(c, state, flags & !VISIBLE | bit);
    }
}

/// Show or hide `state` and those after it as long as they have a parent. The one that has none
/// is included on request.
fn set_parent_chain_visible(c: &mut Cpu, mut state: u64, visible: bool, with_last: bool) {
    if state == 0 {
        return;
    }
    if field(c, state, PARENT) != 0 {
        let mut flags = field(c, state, FLAGS);
        loop {
            set_visible(c, state, flags, visible);
            state = next(c, state);
            if field(c, state, PARENT) == 0 {
                break;
            }
            flags = field(c, state, FLAGS);
            back_edge(c, 0x0039_f7d8);
        }
    }
    if with_last {
        let flags = field(c, state, FLAGS);
        set_visible(c, state, flags, visible);
    }
}

/// A search that an event can stop at a loop head, to be entered again there later. So its state
/// is in the saved registers at that point, and its caller's registers are in its guest frame.
struct Search {
    entry: u32,
    end: u32,
    heads: &'static [u32],
    frame: u32,
    /// The saved registers and their places in the frame; `ra` is at 0.
    saved: &'static [(usize, u32)],
}

const CLOSE_HEAD: u32 = 0x0039_f878;
const BACKGROUND_HEAD: u32 = 0x0039_fa10;
const STACK_HEAD: u32 = 0x0039_fa48;
const ACTIVE_HEAD: u32 = 0x0039_fab0;

const CLOSE_ALL: Search = Search {
    entry: 0x0039_f840,
    end: 0x0039_f8c8,
    heads: &[CLOSE_HEAD],
    frame: 0x50,
    saved: &[(S0, 0x40), (S1, 0x30), (S2, 0x20), (S3, 0x10)],
};
const FIND_STATE: Search = Search {
    entry: 0x0039_f9d8,
    end: 0x0039_fa84,
    heads: &[BACKGROUND_HEAD, STACK_HEAD],
    frame: 0x40,
    saved: &[(S2, 0x10), (S1, 0x20), (S0, 0x30)],
};
const ACTIVE_STATE: Search = Search {
    entry: 0x0039_fa88,
    end: 0x0039_fae8,
    heads: &[ACTIVE_HEAD],
    frame: 0x20,
    saved: &[(S0, 0x10)],
};

/// Run a search from its entry, or on from the head given to `body`.
fn run(c: &mut Cpu, search: &Search, body: impl FnOnce(&mut Cpu, Option<u32>) -> Flow) {
    let frame = Frame { size: search.frame };
    let head = c.pc;
    let resumed = if head == search.entry {
        Frame::open(c, search.frame);
        for &(register, at) in search.saved {
            frame.save(c, register, at);
        }
        frame.save_ra(c, 0);
        None
    } else if search.heads.contains(&head) {
        Some(head)
    } else {
        return c.jump_out(head, search.entry, search.end);
    };
    if body(c, resumed).is_ok() {
        for &(register, at) in search.saved {
            frame.restore(c, register, at);
        }
        frame.restore_ra(c, 0);
        frame.close(c);
    }
}

/// One loop of a search.
struct Walk<'a> {
    head: u32,
    /// The field that is loaded before the event check; the others are read after it.
    loads: Option<u32>,
    /// What the loop needs besides the state, in the registers the original has it in.
    keeps: &'a [(usize, u64)],
}

/// Go through `list`, or on from the state in `s0` without one, until `step` breaks with a
/// state. It gets each state and the field loaded for it, and continues with the next.
fn walk(
    c: &mut Cpu,
    list: Option<u64>,
    walk: Walk,
    mut step: impl FnMut(&mut Cpu, u64, u64) -> ControlFlow<u64, u64>,
) -> Result<Option<u64>, Unwound> {
    let mut resumed = list.is_none();
    let mut state = match list {
        Some(list) => call(c, LIST_FIRST, &[list])?,
        None => c.g[S0][0],
    };
    if state == 0 && !resumed {
        return Ok(None);
    }
    loop {
        if !resumed {
            if is_sentinel(c, state)? {
                return Ok(None);
            }
            c.g[V0][0] = match walk.loads {
                Some(field) => c.lw((state as u32).wrapping_add(field)),
                None => 0,
            };
            c.g[S0][0] = state;
            for &(register, v) in walk.keeps {
                c.g[register][0] = v;
            }
            if back_edge_unwinds(c, walk.head) {
                return Err(Unwound);
            }
        }
        resumed = false;
        let loaded = c.g[V0][0];
        match step(c, state, loaded) {
            Break(found) => return Ok(Some(found)),
            Continue(next) => state = next,
        }
    }
}

/// Every state in `list` starts to close, and is deleted when it is done.
fn close_all(c: &mut Cpu, list: Option<u64>) -> Flow {
    let closes = Walk {
        head: CLOSE_HEAD,
        loads: Some(FLAGS),
        keeps: &[
            (S1, sx(!ACTIVE)),
            (S2, sx(!PENDING_DELETE)),
            (S3, sx(!PHASE_MASK)),
        ],
    };
    walk(c, list, closes, |c, state, flags| {
        let after = next(c, state);
        let flags = in_phase(flags as u32, CLOSING) | PENDING_DELETE | ACTIVE;
        set_flags(c, state, flags);
        Continue(after)
    })?;
    Ok(())
}

/// The state with `id`, from the background or from the stack, or null. The two loops are not
/// the same: an event that changes an ID is too late for the first and in time for the second.
fn find_state(c: &mut Cpu, manager: u64, id: u64, resumed: Option<u32>) -> Result<u64, Unwound> {
    let keeps = &[(S1, id), (S2, manager)];
    if resumed != Some(STACK_HEAD) {
        let background = Walk {
            head: BACKGROUND_HEAD,
            loads: Some(ID),
            keeps,
        };
        let list = resumed.is_none().then_some(manager);
        let found = walk(c, list, background, |c, state, this| {
            if this == id {
                return Break(state);
            }
            Continue(next(c, state))
        })?;
        if let Some(state) = found {
            return Ok(state);
        }
    }
    let stack = Walk {
        head: STACK_HEAD,
        loads: None,
        keeps,
    };
    let list = (resumed != Some(STACK_HEAD)).then_some(stack_of(manager));
    let found = walk(c, list, stack, |c, state, _| {
        if c.lw((state as u32).wrapping_add(ID)) == id {
            return Break(state);
        }
        Continue(next(c, state))
    })?;
    Ok(found.unwrap_or(0))
}

/// The first active state, or null.
fn active_state(c: &mut Cpu, list: Option<u64>) -> Result<u64, Unwound> {
    let active = Walk {
        head: ACTIVE_HEAD,
        loads: None,
        keeps: &[],
    };
    let found = walk(c, list, active, |c, state, _| {
        if field(c, state, FLAGS) & ACTIVE != 0 {
            return Break(state);
        }
        Continue(next(c, state))
    })?;
    Ok(found.unwrap_or(0))
}

fn pass(c: &mut Cpu, frame: u32, body: impl FnOnce(&mut Cpu, u64) -> Flow) {
    let object = arg64(c, 0);
    enter(c, frame, |c| body(c, object));
}

fn search(c: &mut Cpu, frame: u32, body: impl FnOnce(&mut Cpu, u64) -> Result<u64, Unwound>) {
    pass(c, frame, |c, list| {
        c.g[V0][0] = body(c, list)?;
        Ok(())
    });
}

fn a_update_screens(c: &mut Cpu) {
    pass(c, 0x20, update_screens);
}

fn a_restart_state_in_phase(c: &mut Cpu) {
    let phase = arg(c, 1) as i8;
    search(c, 0x70, |c, list| {
        Ok(restart_state_in_phase(c, list, phase)? as u64)
    });
}

fn a_has_state_in_phase(c: &mut Cpu) {
    let phase = arg(c, 1) as i8;
    search(c, 0x30, |c, list| {
        Ok(state_in_phase(c, list, phase, 0x0039_eb90)?.is_some() as u64)
    });
}

fn a_render(c: &mut Cpu) {
    pass(c, 0x30, render);
}

fn a_update(c: &mut Cpu) {
    pass(c, 0x20, update);
}

fn a_set_parent_chain_visible(c: &mut Cpu) {
    let (state, visible, with_last) = (arg64(c, 1), arg(c, 2) & 1 != 0, arg64(c, 3) != 0);
    set_parent_chain_visible(c, state, visible, with_last);
    ret(c);
}

fn a_close_all(c: &mut Cpu) {
    let list = arg64(c, 0);
    run(c, &CLOSE_ALL, |c, resumed| {
        close_all(c, resumed.is_none().then_some(list))
    });
}

fn a_find_state(c: &mut Cpu) {
    let (manager, id) = (arg64(c, 0), arg64(c, 1));
    run(c, &FIND_STATE, |c, resumed| {
        let (manager, id) = match resumed {
            Some(_) => (c.g[S2][0], c.g[S1][0]),
            None => (manager, id),
        };
        c.g[V0][0] = find_state(c, manager, id, resumed)?;
        Ok(())
    });
}

fn a_get_active_state(c: &mut Cpu) {
    let list = arg64(c, 0);
    run(c, &ACTIVE_STATE, |c, resumed| {
        c.g[V0][0] = active_state(c, resumed.is_none().then_some(list))?;
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::difftest::events::UNWIND;
    use crate::difftest::fakes::{FAKE, Map, boundary, boundary_mapped};
    use ssx3_ee::s13;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        real list_first = s13::OVERRIDE_00397840, f_00397840__generated;
        real node_is_sentinel = s13::OVERRIDE_00397718, f_00397718__generated;
        quiet update_screen = s13::OVERRIDE_0039D778, f_0039d778__generated;
        quiet process_states = s13::OVERRIDE_0039ECB0, f_0039ecb0__generated;
        quiet screens_of_state = s13::OVERRIDE_0039E868, f_0039e868__generated;
    }

    const MANAGER: u32 = BASE + 0x1000;
    const TABLES: u32 = BASE + 0x4000;
    /// Which states a method closes, see [`closing`].
    const CLOSES: u32 = BASE + 0x1800;
    const METHOD_LANES: u32 = BASE + 0x1a00;
    const PREV: u32 = 0;

    /// States 0 to 3 are for the background, 4 to 7 for the stack; 8 and 9 end the lists.
    fn state(i: u32) -> u32 {
        BASE + 0x2000 + 0x80 * i
    }

    fn chain(c: &mut Cpu, list: u32, nodes: &[u32], end: u32) {
        let mut last = list;
        for &node in nodes.iter().chain([&end]) {
            put(c, last + NEXT, node);
            put(c, node + PREV, last);
            last = node;
        }
        put(c, end + NEXT, end);
    }

    /// `background` and `stacked` states with random flags, each with its own method table.
    fn lists(c: &mut Cpu, r: &mut Rng, background: u32, stacked: u32) {
        arm();
        tables(c, TABLES, 8, 0x80 / 8);
        for i in 0..8 {
            put(c, state(i) + TABLE, TABLES + 0x200 * i);
            let flags = r.next_u32();
            put(c, state(i) + FLAGS, flags);
        }
        let nodes: Vec<u32> = (0..background).map(state).collect();
        chain(c, MANAGER, &nodes, state(8));
        let nodes: Vec<u32> = (4..4 + stacked).map(state).collect();
        chain(c, MANAGER + STACK, &nodes, state(9));
        c.g[A0][0] = (r.next_u32() as u64) << 32 | MANAGER as u64;
    }

    /// Take a state out of its list, and have it lead back to itself if asked.
    fn close(c: &mut Cpu, node: u32, ends: bool) {
        if !(0..8).any(|i| state(i) == node) {
            return;
        }
        let (before, after) = (c.bus.read32(node + PREV), c.bus.read32(node + NEXT));
        put(c, before + NEXT, after);
        put(c, after + PREV, before);
        if ends {
            put(c, node + NEXT, node);
        }
    }

    /// `a1` to `a3` at each method: the oracle leaves out the last ones a typed body passes as 0.
    fn logs_lanes(c: &mut Cpu) {
        let at = METHOD_LANES + 0x18 * (calls_made(c) % SLOTS);
        for (i, lane) in [A1, A2, A3].into_iter().enumerate() {
            let v = c.g[lane][0];
            c.bus.write64(at + 8 * i as u32, v);
        }
    }

    /// A state's method that closes the state itself (bit 0), the one before it (bit 1) and the
    /// one after it (bit 2) while it runs. With bit 3 a closed state leads back to itself.
    fn closing(c: &mut Cpu, target: u32) {
        let node = state((target - FAKE) / 0x400);
        let closes = c.bus.read32(CLOSES);
        logs_lanes(c);
        quiet(c, target);
        let (before, after) = (c.bus.read32(node + PREV), c.bus.read32(node + NEXT));
        for (bit, node) in [(1, node), (2, before), (4, after)] {
            if closes & bit != 0 {
                close(c, node, closes & 8 != 0);
            }
        }
    }

    /// Lists for a pass that calls methods: at most `calls` of them unwind.
    fn pass_fixture(c: &mut Cpu, seed: u32, entry: u32, calls: u32, reals: u32) {
        let mut r = machine(c, GATE, seed, entry, calls);
        let (background, stacked) = match r.next_u32() % 6 {
            0 => (0, 0),
            1 => (3, 0),
            2 => (0, 3),
            _ => (r.next_u32() % 5, 1 + r.next_u32() % 4),
        };
        lists(c, &mut r, background, stacked);
        c.hooks.miss = closing;
        if r.next_u32() % 2 == 0 {
            // Most states drawing and updating, so that the later calls are reached.
            for i in 0..8 {
                let flags = c.bus.read32(state(i) + FLAGS) | VISIBLE | ACTIVE;
                put(c, state(i) + FLAGS, flags);
            }
        }
        if r.next_u32() % 2 == 0 {
            let closes = r.next_u32() % 16;
            put(c, CLOSES, closes);
        }
        let victim = state(r.next_u32() % 8);
        let flags = r.next_u32();
        match r.next_u32() % 6 {
            0 => store_in_call(c, seed / 3 % 4, victim + FLAGS, flags),
            1 => store_in_event(c, seed / 3 % 2, victim + FLAGS, flags),
            2 => store_in_event(c, 0, victim + TABLE, TABLES + 0x200 * (flags % 8)),
            3 => store_in_event(c, 0, victim + NEXT, state(9)),
            _ => (),
        }
        if seed % 8 == 1 {
            unwind_after_real(c, seed / 8 % reals);
        }
    }

    journaled!(
        old_screens,
        new_screens,
        s13::f_0039e868__generated,
        a_update_screens,
        V0
    );
    journaled!(
        old_restart,
        new_restart,
        s13::f_0039ea90__generated,
        a_restart_state_in_phase,
        V0
    );
    journaled!(
        old_has,
        new_has,
        s13::f_0039eb60__generated,
        a_has_state_in_phase,
        V0
    );
    journaled!(
        old_render,
        new_render,
        s13::f_0039ebe0__generated,
        a_render,
        V0
    );
    journaled!(
        old_update,
        new_update,
        s13::f_0039f100__generated,
        a_update,
        V0
    );
    journaled!(
        old_visible,
        new_visible,
        s13::f_0039f7b8__generated,
        a_set_parent_chain_visible,
        Nothing
    );
    journaled!(
        old_close,
        new_close,
        s13::f_0039f840__generated,
        a_close_all,
        V0
    );
    journaled!(
        old_find,
        new_find,
        s13::f_0039f9d8__generated,
        a_find_state,
        V0
    );
    journaled!(
        old_active,
        new_active,
        s13::f_0039fa88__generated,
        a_get_active_state,
        V0
    );

    #[test]
    fn render_boundary() {
        let heads = [0x0039_ec08, 0x0039_ec58];
        compare(old_render, new_render, 512, (5, 6), &heads, &|c, seed| {
            pass_fixture(c, seed, 0x0039_ebe0, 5, 6);
        });
    }

    /// Three states, where the first closes its parent, the third. The one between them is still
    /// visited and the parent is not.
    fn check_parent_that_closes(old: GuestFn, new: GuestFn, entry: u32, slot: u32) {
        fn closes_parent(c: &mut Cpu, target: u32) {
            let node = state((target - FAKE) / 0x400);
            logs_lanes(c);
            quiet(c, target);
            let parent = c.bus.read32(node + PARENT);
            if parent != 0 {
                close(c, parent, false);
            }
        }
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, GATE, seed, entry, 0);
            lists(c, &mut r, 0, 3);
            c.hooks.miss = closes_parent;
            for i in 4..7 {
                put(c, state(i) + FLAGS, VISIBLE | ACTIVE);
                put(c, state(i) + PARENT, 0);
            }
            put(c, state(4) + PARENT, state(6));
        };
        boundary(old, new, 64, &setup);
        let check = |body: GuestFn| {
            let mut c = crate::difftest::fresh();
            setup(&mut c, 0);
            body(&mut c);
            let methods: Vec<u32> = (0..calls_made(&mut c))
                .map(|call| entered(&mut c, call).0)
                .filter(|target| (FAKE..FAKE + 0x2000).contains(target))
                .collect();
            let method = |i: u32| FAKE + 0x400 * i + 2 * slot;
            assert_eq!(methods, [method(4), method(5)]);
        };
        if !crate::difftest::vectors::replay() {
            check(old);
        }
        check(new);
    }

    #[test]
    fn a_parent_that_closes_is_not_drawn() {
        check_parent_that_closes(old_render, new_render, 0x0039_ebe0, RENDER);
    }

    #[test]
    fn a_parent_that_closes_is_not_updated() {
        check_parent_that_closes(old_update, new_update, 0x0039_f100, UPDATE);
    }

    /// The first two calls move the states through their phases; the second depends on the
    /// answer of the first.
    #[test]
    fn update_boundary() {
        compare(
            old_update,
            new_update,
            512,
            (6, 4),
            &[0x0039_f140],
            &|c, seed| {
                pass_fixture(c, seed, 0x0039_f100, 6, 4);
                if seed / 16 % 3 == 0 {
                    answer(c, 0, [0, 1 << 32][seed as usize / 48 % 2]);
                }
            },
        );
    }

    /// Screens that leave their list while they are updated.
    #[test]
    fn update_screens_boundary() {
        compare(
            old_screens,
            new_screens,
            256,
            (4, 4),
            &[0x0039_e888],
            &|c, seed| {
                let mut r = machine(c, GATE, seed, UPDATE_SCREENS, 4);
                lists(c, &mut r, 0, 0);
                let owner = state(8) + 0x200;
                let screens: Vec<u32> = (0..r.next_u32() % 5).map(state).collect();
                chain(c, owner + SCREENS, &screens, state(9));
                match r.next_u32() % 4 {
                    0 => store_in_call(c, 0, state(0) + NEXT, state(2)),
                    1 => store_in_call(c, 1, state(1) + NEXT, state(9)),
                    2 => store_in_event(c, 0, state(1) + NEXT, state(3)),
                    _ => (),
                }
                if seed % 8 == 1 {
                    unwind_after_real(c, seed / 8 % 4);
                }
                c.g[A0][0] = (r.next_u32() as u64) << 32 | owner as u64;
            },
        );
    }

    /// Lists for a search. `flags` and `id` are what each state has.
    fn search_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = machine(c, GATE, seed, entry, 0);
        let (background, stacked) = (r.next_u32() % 5, r.next_u32() % 5);
        lists(c, &mut r, background, stacked);
        for i in 0..8 {
            let phase = [0, 2, 3, 0x3d][r.next_u32() as usize % 4];
            let flags = in_phase(r.next_u32(), phase);
            put(c, state(i) + FLAGS, flags);
            let id = [0, 5, 7, 0x8000_0003][r.next_u32() as usize % 4];
            put(c, state(i) + ID, id);
        }
        if seed % 8 == 1 {
            unwind_after_real(c, seed / 8 % 4);
        }
        // An event between the end of one step and the start of the next.
        let victim = state(r.next_u32() % 8);
        let word = r.next_u32();
        match r.next_u32() % 6 {
            0 => store_in_event(c, 0, victim + FLAGS, word),
            1 => store_in_event(c, 0, victim + ID, 5),
            2 => store_in_event(c, 0, victim + NEXT, state(9)),
            _ => (),
        }
        r
    }

    /// The wanted phase is a signed byte, so none matches from 0x80 on.
    fn phase_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = search_fixture(c, seed, entry);
        let wanted = [0, 2, 3, 0x3d, 0xfd, 0x7d][r.next_u32() as usize % 6];
        c.g[A1][0] = (r.next_u32() as u64) << 32 | (r.next_u32() & !0xff | wanted) as u64;
        if seed % 2 == 0 {
            c.g[A0][0] = (MANAGER + STACK) as u64;
        }
    }

    /// The original still has the phase, shifted, in `a1` when it calls the two list functions,
    /// which take one argument.
    fn list_calls_take_one_argument(_: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] as u32 {
            LIST_FIRST | NODE_IS_SENTINEL => Map::As([call[0], call[1], 0, 0, 0, 0, 0]),
            _ => Map::Keep,
        }
    }

    fn check_phase(old: GuestFn, new: GuestFn, entry: u32, head: u32) {
        let setup = |c: &mut Cpu, seed| phase_fixture(c, seed, entry);
        let map = list_calls_take_one_argument;
        compare_mapped(old, new, 320, (0, 4), &[head], &setup, map);
    }

    #[test]
    fn restart_state_in_phase_boundary() {
        check_phase(old_restart, new_restart, 0x0039_ea90, 0x0039_ead8);
    }

    #[test]
    fn has_state_in_phase_boundary() {
        check_phase(old_has, new_has, 0x0039_eb60, 0x0039_eb90);
    }

    #[test]
    fn close_all_boundary() {
        compare(
            old_close,
            new_close,
            256,
            (0, 4),
            CLOSE_ALL.heads,
            &|c, seed| {
                search_fixture(c, seed, CLOSE_ALL.entry);
            },
        );
    }

    /// All 64 bits of the ID count.
    fn find_fixture(c: &mut Cpu, seed: u32) {
        let mut r = search_fixture(c, seed, FIND_STATE.entry);
        let ids = [
            0,
            5,
            7,
            0xffff_ffff_8000_0003,
            0x8000_0003,
            0x1_0000_0005,
            9,
        ];
        c.g[A1][0] = ids[r.next_u32() as usize % 7];
    }

    #[test]
    fn find_state_boundary() {
        let heads = FIND_STATE.heads;
        compare(old_find, new_find, 512, (0, 4), heads, &find_fixture);
    }

    #[test]
    fn get_active_state_boundary() {
        compare(
            old_active,
            new_active,
            256,
            (0, 4),
            ACTIVE_STATE.heads,
            &|c, seed| {
                search_fixture(c, seed, ACTIVE_STATE.entry);
            },
        );
    }

    /// The event that stops the search, and how many there were.
    const STOPS_AT: u32 = BASE + 0x1c00;
    const EVENTS_SEEN: u32 = BASE + 0x1c04;
    /// The word that event stores, as address and value.
    const STOP_STORE: u32 = BASE + 0x1c08;
    /// Where it stopped, then the registers there and those at the end.
    const STOPPED_AT: u32 = BASE + 0x1c10;
    const REGISTERS: u32 = BASE + 0x1c18;

    /// The kernel's event for a thread that has to stop: it marks `pc`.
    fn stopping(c: &mut Cpu) -> bool {
        let n = c.bus.read32(EVENTS_SEEN);
        put(c, EVENTS_SEEN, n + 1);
        if n != c.bus.read32(STOPS_AT) {
            return false;
        }
        let (at, v) = (c.bus.read32(STOP_STORE), c.bus.read32(STOP_STORE + 4));
        if at != 0 {
            put(c, at, v);
        }
        c.pc |= UNWIND;
        true
    }

    /// Run `body`. If it stops, note the place and the registers, take away what it may not rely
    /// on, and let `rest` go on.
    fn stop_and_go_on(c: &mut Cpu, body: GuestFn, rest: GuestFn) {
        fn note(c: &mut Cpu, at: u32) {
            for (i, register) in [SP, V0, S0, S1, S2, S3].into_iter().enumerate() {
                let v = c.g[register][0];
                c.bus.write64(at + 8 * i as u32, v);
            }
        }
        body(c);
        if c.pc & UNWIND != 0 {
            c.pc &= !UNWIND;
            let head = c.pc;
            put(c, STOPPED_AT, head);
            note(c, REGISTERS);
            for register in [V1, A0, A1, A2, A3, T0, T1, T2, T3, RA] {
                c.g[register][0] = 0x5a5a_5a5a;
            }
            rest(c);
        }
        journal(c, Answer::V0);
        if !unwound(c.pc) {
            note(c, REGISTERS + 0x30);
        }
    }

    /// Stop at each of `heads` with equal memory and registers, and return alike afterwards.
    /// Either body can go on where the other stopped. `bodies` are the original alone, the typed
    /// one alone, and each of the two going on after the other.
    fn check_stops(bodies: [GuestFn; 4], heads: &[u32], fixture: &dyn Fn(&mut Cpu, u32)) {
        const SEEDS: u32 = 512;
        let setup = |c: &mut Cpu, seed: u32| {
            fixture(c, seed);
            c.next_event = 0;
            c.hooks.event = stopping;
            let mut r = Rng(0x51ab_0000 ^ (seed as u64) << 20);
            let stop = r.next_u32() % 5;
            put(c, STOPS_AT, stop);
            // The original has already loaded the word, or not yet.
            let (field, v) = match r.next_u32() % 4 {
                0 => (FLAGS, r.next_u32()),
                1 => (ID, [0, 5, 7][r.next_u32() as usize % 3]),
                2 => (NEXT, state(9)),
                _ => return,
            };
            let at = state(r.next_u32() % 8) + field;
            put(c, STOP_STORE, at);
            put(c, STOP_STORE + 4, v);
        };
        for body in &bodies[1..] {
            boundary_mapped(bodies[0], *body, SEEDS, &setup, |_, _| Map::Keep, &[]);
        }
        let mut stops = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            bodies[1](&mut c);
            stops.insert(c.bus.read32(STOPPED_AT));
        }
        stops.remove(&0);
        assert_eq!(stops, heads.iter().copied().collect(), "heads with stops");
    }

    macro_rules! stops {
        ($generated:path, $typed:path) => {{
            const BODIES: [GuestFn; 4] = [
                |c| stop_and_go_on(c, $generated, $generated),
                |c| stop_and_go_on(c, $typed, $typed),
                |c| stop_and_go_on(c, $generated, $typed),
                |c| stop_and_go_on(c, $typed, $generated),
            ];
            BODIES
        }};
    }

    #[test]
    fn close_all_stops_and_goes_on() {
        let bodies = stops!(s13::f_0039f840__generated, a_close_all);
        check_stops(bodies, CLOSE_ALL.heads, &|c, seed| {
            search_fixture(c, seed, CLOSE_ALL.entry);
        });
    }

    #[test]
    fn find_state_stops_and_goes_on() {
        let bodies = stops!(s13::f_0039f9d8__generated, a_find_state);
        check_stops(bodies, FIND_STATE.heads, &find_fixture);
    }

    #[test]
    fn get_active_state_stops_and_goes_on() {
        let bodies = stops!(s13::f_0039fa88__generated, a_get_active_state);
        check_stops(bodies, ACTIVE_STATE.heads, &|c, seed| {
            search_fixture(c, seed, ACTIVE_STATE.entry);
        });
    }

    /// Chains of zero to five states with a parent, in every phase.
    #[test]
    fn set_parent_chain_visible_boundary() {
        compare(
            old_visible,
            new_visible,
            512,
            (0, 0),
            &[0x0039_f7d8],
            &|c, seed| {
                let mut r = machine(c, GATE, seed, 0x0039_f7b8, 0);
                let parents = r.next_u32() % 6;
                for i in 0..8 {
                    let flags = in_phase(r.next_u32(), r.next_u32() % 9);
                    put(c, state(i) + FLAGS, flags);
                    put(c, state(i) + NEXT, state(i + 1));
                    let parent = r.next_u32() | 0x100;
                    put(c, state(i) + PARENT, if i < parents { parent } else { 0 });
                }
                let victim = state(r.next_u32() % 6);
                let word = r.next_u32();
                match r.next_u32() % 4 {
                    0 => store_in_event(c, 0, victim + FLAGS, word),
                    1 => store_in_event(c, 0, victim + PARENT, 0),
                    _ => (),
                }
                c.g[A1][0] = if seed % 16 == 9 { 0 } else { state(0) as u64 };
                let last = [0, 1, 1 << 32][r.next_u32() as usize % 3];
                c.g[A3][0] = last;
            },
        );
    }
}

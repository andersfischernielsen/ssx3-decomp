//! `game_2` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-game-2`): the SectionMan update loop, section request
//! transitions, event-loaded query, event load and manager init.
//!
//! The `SectionMan` fields (`+0x19c` queue head, `+0x1a0` count, `+0x1a4`
//! sky enabled, `+0x1a8` sky pending, `+0x1ac` current sky, `+0x1b0` owning
//! GameModule, `+0x1b4` event-switch state, `+0x1b8` event-switch arg,
//! `+0x1bc` current event, `+0x1c0` event loaded, `+0x1c4` stream rate class,
//! `+0x1c8/+0x1cc` event flags, `+0x1d0` idle) and the global section and
//! location tables stay in guest RAM at their real layouts, reached through
//! the named offsets below because register-level code still reads them.
//! Calls into code that is still register-level stay `call_full` calls by
//! address with whole 64-bit argument lanes (same-unit calls included), so the
//! call logs match the generated bodies'.
//!
//! Jump tables stay read at their real addresses (the state table
//! `0x47b490`, switch table `0x47b4c0`, unload table `0x47b400`, activate
//! table `0x47b3d0`) so a table target the port does not know leaves through
//! `jump_out` with the old argument lanes.
//!
//! Floats: the section request priority is only loaded raw (`lwc1 f12`) from
//! `0x44c208[sky]` before the request call; there is no float arithmetic. Not
//! reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stack scratch words the old body read back only as its own
//! locals (the update loop's iface/forceOff/pending/prefix words and the
//! sprintf buffer are ordinary Rust locals or a one-call scratch buffer),
//! stale argument lanes for callees that ignore them, and event timing in
//! the structured loops (native code charges no cycles; the 60 Hz boundary
//! fixtures never make an event due). `SectionMan_Init` keeps the dispatcher
//! shape of its loop back edges and stores its resumable loop state in
//! `Cpu::state`. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::section_cache::{stream_reader, streamer, view_in_use};
use ssx3_game_base::world::world_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const SECTION_ENTRY: u32 = 0x0014_4d38;
const SECTION_FIELD10: u32 = 0x0014_4d50;
const REQUEST_UNLOAD: u32 = 0x0022_d598;
const REQUEST_ACTIVATE: u32 = 0x0022_d478;
const QUEUE_SECTION: u32 = 0x0022_e298;
const NEXT_QUEUED: u32 = 0x0022_e348;
const DEQUEUE_SECTION: u32 = 0x0022_e360;
const APPLY_SKY: u32 = 0x0022_de98;
const REQUEST_SKY: u32 = 0x0022_de58;
const BEGIN_EVENT_SWITCH: u32 = 0x0022_df50;
const OVERLAY_DONE: u32 = 0x0022_dfd0;
const FINISH_EVENT_SWITCH: u32 = 0x0022_dff0;
const SELECT_PEAK_LIGHTING: u32 = 0x0022_e180;
const INIT_NODE_POOL: u32 = 0x0022_e228;
const ADVANCE_EVENT_SWITCH_SYNC: u32 = 0x0022_d668;
const IS_SECTION_LOADED: u32 = 0x0022_e078;
const ON_SECTION_UNLOAD: u32 = 0x0023_0360;
const INVALIDATE_FOCUS: u32 = 0x0023_0338;
const SECTION_UNLOADED: u32 = 0x003a_9890;
const RELEASE_SECTION: u32 = 0x003a_9958;
const SECTION_RESIDENT: u32 = 0x003a_9858;
const ACTIVATE_SECTION: u32 = 0x003a_99d8;
const SECTION_COUNT: u32 = 0x003a_9800;
const REQUEST_SECTION: u32 = 0x003a_98c8;
const STREAMER_GET_SECTION: u32 = 0x003a_9820;
const SET_RATE: u32 = 0x003a_7058;
const SPRINTF: u32 = 0x0041_7828;
const STRCMP: u32 = 0x0041_65a8;

// --- SectionMan, game view and global tables. -------------------------------------------------

#[cfg(test)]
const SELF_QUEUE_HEAD: u32 = 0x19c;
#[cfg(test)]
const SELF_QUEUE_COUNT: u32 = 0x1a0;
const SELF_SKY_ENABLED: u32 = 0x1a4;
const SELF_SKY_PENDING: u32 = 0x1a8;
const SELF_SKY_CURRENT: u32 = 0x1ac;
const SELF_GAME: u32 = 0x1b0;
const SELF_SWITCH: u32 = 0x1b4;
const SELF_SWITCH_AUX: u32 = 0x1b8;
const SELF_EVENT: u32 = 0x1bc;
const SELF_EVENT_LOADED: u32 = 0x1c0;
const SELF_STREAM_ON: u32 = 0x1c0;
const SELF_RATE: u32 = 0x1c4;
const SELF_FADE_PENDING: u32 = 0x1c8;
const SELF_RESTART: u32 = 0x1cc;
const SELF_IDLE: u32 = 0x1d0;

#[cfg(test)]
const GAME_HOLDER: u32 = 0x10;
#[cfg(test)]
const VIEW_ACTIVE: u32 = 0x250;
#[cfg(test)]
const VIEW_VISIBLE: u32 = 0x2a0;

/// Section record fields in the 50-entry table at `0x442168`.
const SECTION_TABLE: u32 = 0x0044_2168;
const SECTION_STRIDE: u32 = 0x10;
const SECTION_WORLD: u32 = 0x04;
const SECTION_STATE: u32 = 0x08;
const SECTION_SKY: u32 = 0x0c;

/// Location/event records at `0x442488` and their own mode table at `0x442820`.
const LOCATION_TABLE: u32 = 0x0044_2488;
const LOCATION_STRIDE: u32 = 0x28;
const LOCATION_COUNT: u32 = 0x04;
const LOCATION_EXTRA: u32 = 0x08;
const LOCATION_SECOND: u32 = 0x0c;
const LOCATION_IDS: u32 = 0x10;
const LOCATION_MODES: u32 = 0x0044_2820;
const LOCATION_MODE_STRIDE: u32 = 0x08;
const LOCATION_MODE: u32 = 0x04;
const NO_SECTION: u64 = 0x31;

const SKY_PRIORITY: u32 = 0x0044_c208;
const RATES: u32 = 0x0044_2150;
const PREFIX_MULTI: u32 = 0x0047_b470;
const PREFIX_SINGLE: u32 = 0x0047_b480;
const PATH_FORMAT: u32 = 0x004a_2a18;

/// Jump tables the old bodies dispatch through.
const UNLOAD_TABLE: u32 = 0x0047_b400;
const ACTIVATE_TABLE: u32 = 0x0047_b3d0;
const STATE_TABLE: u32 = 0x0047_b490;
const SWITCH_TABLE: u32 = 0x0047_b4c0;

const UNLOAD_TO_ZERO: u32 = 0x0022_d5f0;
const UNLOAD_TO_FIVE: u32 = 0x0022_d608;
const UNLOAD_KEEP: u32 = 0x0022_d620;

const ACTIVATE_TO_FOUR_A: u32 = 0x0022_d4dc;
const ACTIVATE_TO_FOUR_B: u32 = 0x0022_d4f4;
const ACTIVATE_TO_FOUR_C: u32 = 0x0022_d50c;
const ACTIVATE_TO_EIGHT: u32 = 0x0022_d524;
const ACTIVATE_TO_TWO: u32 = 0x0022_d53c;
const ACTIVATE_KEEP: u32 = 0x0022_d570;

const STATE_ZERO: u32 = 0x0022_db64;
const STATE_ONE: u32 = 0x0022_db00;
const STATE_TWO: u32 = 0x0022_db2c;
const STATE_THREE: u32 = 0x0022_dae4;
const STATE_FOUR: u32 = 0x0022_daf0;
const STATE_FIVE: u32 = 0x0022_d9e8;
const STATE_SIX: u32 = 0x0022_da2c;
const STATE_SEVEN: u32 = 0x0022_d9b8;
const STATE_EIGHT: u32 = 0x0022_da78;

const SWITCH_NOOP: u32 = 0x0022_ddd8;
const SWITCH_ONE: u32 = 0x0022_dd80;
const SWITCH_THREE: u32 = 0x0022_dd94;
const SWITCH_FOUR: u32 = 0x0022_ddac;

const UPDATE_ENTRY: u32 = 0x0022_d8d8;
const UPDATE_END: u32 = 0x0022_de58;
const REQUEST_UNLOAD_ENTRY: u32 = 0x0022_d598;
const REQUEST_UNLOAD_END: u32 = 0x0022_d63c;
const REQUEST_ACTIVATE_ENTRY: u32 = 0x0022_d478;
const REQUEST_ACTIVATE_END: u32 = 0x0022_d594;
const INIT_ENTRY: u32 = 0x0022_cd40;
const INIT_END: u32 = 0x0022_cea8;
const INIT_CLEAR_MAP: u32 = 0x0022_cd90;
const INIT_NEXT_ENTRY: u32 = 0x0022_cdc0;
const INIT_COMPARE: u32 = 0x0022_cdc8;

/// The sprintf path buffer `SectionMan_Update` lends (`char buf[0x100]`).
const PATH_BUFFER: u32 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// The section streamer of the game's world.
fn world_streamer(c: &mut Cpu, this: u32) -> u32 {
    let game = rd32(c, this.wrapping_add(SELF_GAME));
    let holder = c.read_object::<GameModule, _>(game, |g| g.world);
    streamer(world_cache(c, holder))
}

// --- SectionMan_Update (0x0022d8d8). -----------------------------------------------------------

/// `void SectionMan_Update(SectionMan* self)` (0x22d8d8): apply a pending sky swap, walk the
/// queued section transitions (7 unloaded, 5 released, 6/8 resident, 3/4 pending, 0/1/2 retired),
/// issue pending section requests with their path/priority, pick the stream-rate class, advance
/// the event-switch state machine and set the stream manager's rate.
pub fn section_man_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    if c.lw(this.wrapping_add(SELF_SKY_PENDING)) != 0 {
        call_full(c, APPLY_SKY, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let mut node_full = call_full(c, NEXT_QUEUED, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mut prev_full: u64 = 0;
    if node_full == 0 && c.lw(this.wrapping_add(SELF_SWITCH)) == 0 {
        return Ok(());
    }
    let be_full = call_full(c, GET_BE, [0; 8])?;
    let iface_full = call_full(c, GET_INTERFACE, [be_full, 0, 0, 0, 0, 0, 0, 0])?;
    let iface = iface_full as u32;
    let mut busy = false;
    let mut changed = false;
    let mut force_off = false;
    let mut pending = false;

    while node_full != 0 {
        let idx_raw = c.lw(node_full as u32);
        let idx = idx_raw as u32;
        let rec = SECTION_TABLE.wrapping_add(idx.wrapping_mul(SECTION_STRIDE));
        let section_full = c.lw(rec.wrapping_add(SECTION_WORLD));
        let state_raw = c.lw(rec.wrapping_add(SECTION_STATE));
        let mut remove = false;
        if state_raw < 9 {
            let state = state_raw as u32;
            let target = rd32(c, STATE_TABLE.wrapping_add(state.wrapping_mul(4)));
            match target {
                STATE_ZERO => {
                    remove = true;
                }
                STATE_ONE => {
                    let field =
                        call_full(c, SECTION_FIELD10, [sx(iface), idx_raw, 0, 0, 0, 0, 0, 0])?;
                    remove = true;
                    if field == 4 {
                        call_full(c, REQUEST_SKY, [self_full, idx_raw, 0, 0, 0, 0, 0, 0])?;
                    }
                }
                STATE_TWO => {
                    let field =
                        call_full(c, SECTION_FIELD10, [sx(iface), idx_raw, 0, 0, 0, 0, 0, 0])?;
                    if field == 4 {
                        call_full(c, REQUEST_SKY, [self_full, idx_raw, 0, 0, 0, 0, 0, 0])?;
                    }
                    let sky_pending = c.lw(this.wrapping_add(SELF_SKY_PENDING));
                    remove = true;
                    if sky_pending != 0 {
                        call_full(c, APPLY_SKY, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                    }
                }
                STATE_THREE => {
                    pending = true;
                }
                STATE_FOUR => {
                    pending = true;
                    force_off = true;
                }
                STATE_FIVE => {
                    let cache = world_streamer(c, this);
                    let released = call_full(
                        c,
                        RELEASE_SECTION,
                        [sx(cache), section_full, 0, 0, 0, 0, 0, 0],
                    )?;
                    if released != 0 {
                        wr32(c, rec.wrapping_add(SECTION_STATE), 7);
                        let game = c.lw(this.wrapping_add(SELF_GAME));
                        call_full(c, ON_SECTION_UNLOAD, [game, section_full, 0, 0, 0, 0, 0, 0])?;
                    }
                    busy = true;
                }
                STATE_SIX => {
                    let cache = world_streamer(c, this);
                    let resident = call_full(
                        c,
                        SECTION_RESIDENT,
                        [sx(cache), section_full, 0, 0, 0, 0, 0, 0],
                    )?;
                    if resident != 0 {
                        wr32(c, rec.wrapping_add(SECTION_STATE), 1);
                        let game = c.lw(this.wrapping_add(SELF_GAME));
                        call_full(c, INVALIDATE_FOCUS, [game, section_full, 0, 0, 0, 0, 0, 0])?;
                    } else {
                        changed = true;
                    }
                }
                STATE_SEVEN => {
                    let cache = world_streamer(c, this);
                    let unloaded = call_full(
                        c,
                        SECTION_UNLOADED,
                        [sx(cache), section_full, 0, 0, 0, 0, 0, 0],
                    )?;
                    if unloaded != 0 {
                        wr32(c, rec.wrapping_add(SECTION_STATE), 0);
                    } else {
                        busy = true;
                    }
                }
                STATE_EIGHT => {
                    let cache = world_streamer(c, this);
                    let resident = call_full(
                        c,
                        SECTION_RESIDENT,
                        [sx(cache), section_full, 0, 0, 0, 0, 0, 0],
                    )?;
                    if resident != 0 {
                        wr32(c, rec.wrapping_add(SECTION_STATE), 2);
                        let game = c.lw(this.wrapping_add(SELF_GAME));
                        call_full(c, INVALIDATE_FOCUS, [game, section_full, 0, 0, 0, 0, 0, 0])?;
                        let cache2 = world_streamer(c, this);
                        call_full(
                            c,
                            ACTIVATE_SECTION,
                            [sx(cache2), section_full, 0, 0, 0, 0, 0, 0],
                        )?;
                    } else {
                        changed = true;
                        force_off = true;
                    }
                }
                _ => {
                    c.g[A0][0] = sx(target);
                    c.jump_out(target, UPDATE_ENTRY, UPDATE_END);
                    return Err(Unwound);
                }
            }
        }
        if remove {
            let node = node_full;
            let prev = prev_full;
            node_full = prev;
            call_full(c, DEQUEUE_SECTION, [self_full, prev, node, 0, 0, 0, 0, 0])?;
        }
        prev_full = node_full;
        node_full = call_full(c, NEXT_QUEUED, [self_full, prev_full, 0, 0, 0, 0, 0, 0])?;
        if node_full != 0 && event_due(c) {
            deliver_event_here(c, 0x0022_d970);
        }
    }

    if !busy && pending {
        let mut n_full = call_full(c, NEXT_QUEUED, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        let cache = world_streamer(c, this);
        let count_full = call_full(c, SECTION_COUNT, [sx(cache), 0, 0, 0, 0, 0, 0, 0])?;
        let prefix = if count_full < 2 {
            PREFIX_SINGLE
        } else {
            PREFIX_MULTI
        };
        if n_full != 0 {
            let mut idx_raw = c.lw(n_full as u32);
            while n_full != 0 {
                let idx = idx_raw as u32;
                let rec = SECTION_TABLE.wrapping_add(idx.wrapping_mul(SECTION_STRIDE));
                let section_full = c.lw(rec.wrapping_add(SECTION_WORLD));
                let name_full =
                    call_full(c, SECTION_ENTRY, [sx(iface), idx_raw, 0, 0, 0, 0, 0, 0])?;
                lend(c, PATH_BUFFER, |c, base| -> R<()> {
                    call_full(
                        c,
                        SPRINTF,
                        [sx(base), sx(PATH_FORMAT), sx(prefix), name_full, 0, 0, 0, 0],
                    )?;
                    Ok(())
                })?;
                let state_addr = rec.wrapping_add(SECTION_STATE);
                let state_raw = c.lw(state_addr);
                if state_raw == 3 || state_raw == 4 {
                    let sky_raw = c.lw(rec.wrapping_add(SECTION_SKY));
                    let prio_at = SKY_PRIORITY.wrapping_add((sky_raw as u32).wrapping_mul(4));
                    c.lwc1(12, prio_at);
                    let cache = world_streamer(c, this);
                    let requested = call_full(
                        c,
                        REQUEST_SECTION,
                        [sx(cache), section_full, 0, 0, 0, 0, 0, 0],
                    )?;
                    if state_raw == 3 {
                        if requested != 0 {
                            changed = true;
                            wr32(c, state_addr, 6);
                        }
                    } else if requested != 0 {
                        wr32(c, state_addr, 8);
                        changed = true;
                        force_off = true;
                    }
                }
                let cur = n_full;
                n_full = call_full(c, NEXT_QUEUED, [self_full, cur, 0, 0, 0, 0, 0, 0])?;
                if n_full != 0 {
                    idx_raw = c.lw(n_full as u32);
                    if event_due(c) {
                        deliver_event_here(c, 0x0022_dc10);
                    }
                }
            }
        }
    }

    // Stream-rate class: changed (2), stream off (3), fewer than two views (0) or two (1).
    if changed {
        wr32(c, this.wrapping_add(SELF_RATE), 2);
    } else if c.lw(this.wrapping_add(SELF_STREAM_ON)) == 0 {
        wr32(c, this.wrapping_add(SELF_RATE), 3);
    } else {
        let game = c.lw(this.wrapping_add(SELF_GAME));
        let holder = c.read_object::<GameModule, _>(game as u32, |g| g.world);
        let cache = world_cache(c, holder);
        let both = view_in_use(c, cache, 0) && view_in_use(c, cache, 1);
        wr32(c, this.wrapping_add(SELF_RATE), u32::from(both));
    }

    let sw = c.lw(this.wrapping_add(SELF_SWITCH));
    let mut hold = false;
    if sw < 5 {
        let state = sw as u32;
        let target = rd32(c, SWITCH_TABLE.wrapping_add(state.wrapping_mul(4)));
        match target {
            SWITCH_NOOP => {}
            SWITCH_ONE => {
                call_full(c, BEGIN_EVENT_SWITCH, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                wr32(c, this.wrapping_add(SELF_SWITCH), 2);
            }
            SWITCH_THREE => {
                hold = true;
                call_full(c, BEGIN_EVENT_SWITCH, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                wr32(c, this.wrapping_add(SELF_SWITCH), 4);
            }
            SWITCH_FOUR => {
                if force_off {
                    hold = true;
                } else {
                    let done = call_full(c, OVERLAY_DONE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                    if done == 0 {
                        hold = true;
                    } else {
                        call_full(c, FINISH_EVENT_SWITCH, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                        wr32(c, this.wrapping_add(SELF_SWITCH), 0);
                        wr32(c, this.wrapping_add(SELF_SWITCH_AUX), 0);
                    }
                }
            }
            _ => {
                c.g[A0][0] = sx(target);
                c.jump_out(target, UPDATE_ENTRY, UPDATE_END);
                return Err(Unwound);
            }
        }
    }
    if force_off || hold {
        wr32(c, this.wrapping_add(SELF_IDLE), 0);
        wr32(c, this.wrapping_add(SELF_RATE), 4);
    } else {
        wr32(c, this.wrapping_add(SELF_IDLE), 1);
    }

    let game = c.lw(this.wrapping_add(SELF_GAME));
    let holder = c.read_object::<GameModule, _>(game as u32, |g| g.world);
    let cache = world_cache(c, holder);
    let rate = c.lw(this.wrapping_add(SELF_RATE)) as u32;
    let rate_value = c.lw(RATES.wrapping_add(rate.wrapping_mul(4)));
    let stream = sx(stream_reader(cache));
    call_full(c, SET_RATE, [stream, rate_value, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SectionMan_RequestUnload (0x0022d598). ----------------------------------------------------

/// `void SectionMan_RequestUnload(SectionMan* self, int idx)` (0x22d598): when the section's
/// world id (`+4`) is not negative, state 3 becomes 0 and states 1, 2 and 6 become 5; a changed
/// section is queued.
pub fn section_man_request_unload(c: &mut Cpu, self_full: u64, idx_full: u64) -> R<()> {
    let idx = idx_full as u32;
    let rec = SECTION_TABLE.wrapping_add(idx.wrapping_mul(SECTION_STRIDE));
    if (c.lw(rec.wrapping_add(SECTION_WORLD)) as i64) < 0 {
        return Ok(());
    }
    let state_raw = c.lw(rec.wrapping_add(SECTION_STATE));
    if state_raw < 9 {
        let state = state_raw as u32;
        let target = rd32(c, UNLOAD_TABLE.wrapping_add(state.wrapping_mul(4)));
        let mut changed = false;
        match target {
            UNLOAD_TO_ZERO => {
                wr32(c, rec.wrapping_add(SECTION_STATE), 0);
                changed = true;
            }
            UNLOAD_TO_FIVE => {
                wr32(c, rec.wrapping_add(SECTION_STATE), 5);
                changed = true;
            }
            UNLOAD_KEEP => {}
            _ => {
                c.g[A0][0] = sx(target);
                c.g[A1][0] = idx_full;
                c.g[A2][0] = 0;
                c.g[A3][0] = sx(SECTION_TABLE);
                c.jump_out(target, REQUEST_UNLOAD_ENTRY, REQUEST_UNLOAD_END);
                return Err(Unwound);
            }
        }
        if changed {
            call_full(c, QUEUE_SECTION, [self_full, idx_full, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

// --- SectionMan_IsEventLoaded (0x0022d278). ----------------------------------------------------

/// `int SectionMan_IsEventLoaded(SectionMan* self, int event)` (0x22d278): all of the event's
/// own sections (up to `count` ids) and its two optional extra section-map entries must be
/// loaded.
pub fn section_man_is_event_loaded(c: &mut Cpu, self_full: u64, event: u32) -> R<u32> {
    let rec = LOCATION_TABLE.wrapping_add(event.wrapping_mul(LOCATION_STRIDE));
    let mut ok = true;
    let mut i: u64 = 0;
    loop {
        let count = c.lw(rec.wrapping_add(LOCATION_COUNT)) as i64;
        if !((i as i64) < count) {
            break;
        }
        let id_at = rec
            .wrapping_add(LOCATION_IDS)
            .wrapping_add((i as u32).wrapping_mul(4));
        let id = c.lw(id_at);
        let loaded = call_full(c, IS_SECTION_LOADED, [self_full, id, 0, 0, 0, 0, 0, 0])?;
        if loaded != 0 {
            i = sx((i as u32).wrapping_add(1)) as u64;
            if event_due(c) {
                deliver_event_here(c, 0x0022_d2b0);
            }
        } else {
            ok = false;
            break;
        }
    }
    let a = c.lw(rec.wrapping_add(LOCATION_EXTRA));
    if (a as i64) >= 0 {
        let entry = SECTION_TABLE.wrapping_add((a as u32).wrapping_mul(SECTION_STRIDE));
        if (c.lw(entry.wrapping_add(SECTION_WORLD)) as i64) >= 0 {
            let loaded = call_full(c, IS_SECTION_LOADED, [self_full, a, 0, 0, 0, 0, 0, 0])?;
            if loaded == 0 {
                ok = false;
            }
        }
    }
    let b = c.lw(rec.wrapping_add(LOCATION_SECOND));
    if (b as i64) >= 0 {
        let entry = SECTION_TABLE.wrapping_add((b as u32).wrapping_mul(SECTION_STRIDE));
        if (c.lw(entry.wrapping_add(SECTION_WORLD)) as i64) >= 0 {
            let loaded = call_full(c, IS_SECTION_LOADED, [self_full, b, 0, 0, 0, 0, 0, 0])?;
            if loaded == 0 {
                ok = false;
            }
        }
    }
    Ok(ok as u32)
}

// --- SectionMan_RequestActivate (0x0022d478). --------------------------------------------------

/// `void SectionMan_RequestActivate(SectionMan* self, int idx)` (0x22d478): advance the load
/// state of section `idx` from the jump-table target (0/3/7 -> 4, 6 -> 8, 1/5 -> 2 and activate,
/// others unchanged) and queue a changed section.
pub fn section_man_request_activate(c: &mut Cpu, self_full: u64, idx_full: u64) -> R<()> {
    let idx = idx_full as u32;
    let rec = SECTION_TABLE.wrapping_add(idx.wrapping_mul(SECTION_STRIDE));
    if (c.lw(rec.wrapping_add(SECTION_WORLD)) as i64) < 0 {
        return Ok(());
    }
    let state_raw = c.lw(rec.wrapping_add(SECTION_STATE));
    if state_raw < 9 {
        let state = state_raw as u32;
        let target = rd32(c, ACTIVATE_TABLE.wrapping_add(state.wrapping_mul(4)));
        let mut changed = false;
        match target {
            ACTIVATE_TO_FOUR_A | ACTIVATE_TO_FOUR_B | ACTIVATE_TO_FOUR_C => {
                wr32(c, rec.wrapping_add(SECTION_STATE), 4);
                changed = true;
            }
            ACTIVATE_TO_EIGHT => {
                wr32(c, rec.wrapping_add(SECTION_STATE), 8);
                changed = true;
            }
            ACTIVATE_TO_TWO => {
                wr32(c, rec.wrapping_add(SECTION_STATE), 2);
                let cache = sx(world_streamer(c, self_full as u32));
                let world = c.lw(rec.wrapping_add(SECTION_WORLD));
                call_full(c, ACTIVATE_SECTION, [cache, world, 0, 0, 0, 0, 0, 0])?;
                changed = true;
            }
            ACTIVATE_KEEP => {}
            _ => {
                c.g[A0][0] = sx(target);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0x0044_0000;
                c.g[A3][0] = sx(SECTION_TABLE);
                c.jump_out(target, REQUEST_ACTIVATE_ENTRY, REQUEST_ACTIVATE_END);
                return Err(Unwound);
            }
        }
        if changed {
            call_full(c, QUEUE_SECTION, [self_full, idx_full, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

// --- SectionMan_LoadEvent (0x0022d088). --------------------------------------------------------

/// `void SectionMan_LoadEvent(SectionMan* self, int idx, int mode)` (0x22d088): unload every
/// section not kept by location `idx` and not protected (43..=48), mark the event loaded,
/// activate its sections, select its lighting, activate the optional extra and second section,
/// and pass the location mode (or the location's own mode when `mode == 7`) to the switch sync.
pub fn section_man_load_event(c: &mut Cpu, self_full: u64, idx_full: u64, mode_full: u64) -> R<()> {
    let this = self_full as u32;
    let idx = idx_full as u32;
    let rec = LOCATION_TABLE.wrapping_add(idx.wrapping_mul(LOCATION_STRIDE));
    let v = if mode_full == 7 {
        c.lw(LOCATION_MODES
            .wrapping_add(idx.wrapping_mul(LOCATION_MODE_STRIDE))
            .wrapping_add(LOCATION_MODE))
    } else {
        mode_full
    };
    let extra_field = c.lw(rec.wrapping_add(LOCATION_EXTRA));
    let extra = if (extra_field as i64) < 0 {
        NO_SECTION
    } else {
        extra_field
    };

    let mut i: u32 = 0;
    loop {
        let mut hit = false;
        let mut j: u32 = 0;
        loop {
            let count = c.lw(rec.wrapping_add(LOCATION_COUNT)) as i64;
            if !((j as i64) < count) {
                break;
            }
            let id_at = rec
                .wrapping_add(LOCATION_IDS)
                .wrapping_add(j.wrapping_mul(4));
            let id = c.lw(id_at);
            if sx(i) != id {
                j = j.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, 0x0022_d130);
                }
            } else {
                hit = true;
                break;
            }
        }
        let keep = hit || (43..=48).contains(&i) || i == 0x2b;
        if !keep {
            call_full(c, REQUEST_UNLOAD, [self_full, sx(i), 0, 0, 0, 0, 0, 0])?;
        }
        let next = i.wrapping_add(1);
        if (sx(next) as i64) < 50 {
            if event_due(c) {
                deliver_event_here(c, 0x0022_d120);
            }
            i = next;
        } else {
            break;
        }
    }

    wr32(c, this.wrapping_add(SELF_EVENT_LOADED), 1);
    wr32(c, this.wrapping_add(SELF_EVENT), idx);
    let count = c.lw(rec.wrapping_add(LOCATION_COUNT)) as i64;
    if count > 0 {
        let mut ptr = rec.wrapping_add(LOCATION_IDS);
        let mut id = c.lw(ptr);
        let mut k: u32 = 0;
        loop {
            k = k.wrapping_add(1);
            ptr = ptr.wrapping_add(4);
            call_full(c, REQUEST_ACTIVATE, [self_full, id, 0, 0, 0, 0, 0, 0])?;
            let count2 = c.lw(rec.wrapping_add(LOCATION_COUNT)) as i64;
            if (k as i64) < count2 {
                id = c.lw(ptr);
                if event_due(c) {
                    deliver_event_here(c, 0x0022_d1d0);
                }
            } else {
                break;
            }
        }
    }
    call_full(
        c,
        SELECT_PEAK_LIGHTING,
        [self_full, idx_full, 0, 0, 0, 0, 0, 0],
    )?;
    if extra != NO_SECTION {
        call_full(c, REQUEST_ACTIVATE, [self_full, extra, 0, 0, 0, 0, 0, 0])?;
    }
    let b = c.lw(rec.wrapping_add(LOCATION_SECOND));
    if (b as i64) >= 0 {
        call_full(c, REQUEST_ACTIVATE, [self_full, b, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(
        c,
        ADVANCE_EVENT_SWITCH_SYNC,
        [self_full, v, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- SectionMan_Init (0x0022cd40). -------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct InitState {
    ra: u32,
    self_full: u64,
    iface_full: u64,
    map_ptr: u32,
    map_left: i32,
    i_full: u64,
    next_i: u64,
    j_full: u64,
}

#[derive(Clone, Copy)]
enum InitStage {
    ClearMap,
    StartScan,
    NextEntry,
    SectionLoop,
    Compare,
    StoreMatch,
    NextFile,
    Finish,
}

/// `void SectionMan_Init(SectionMan* self)` (0x22cd40): clear the 50-entry section table,
/// match each logical section name against the streamer's sections, reset the manager fields,
/// initialise the node pool and clear the sky/rate fields. Returns `Some(ra)` when complete
/// and `None` when a loop back edge delivered an unwinding event (the caller resumes at `pc`).
pub fn section_man_init(c: &mut Cpu) -> R<Option<u32>> {
    let head = c.pc;
    let mut st: InitState;
    let mut stage: InitStage;
    match head {
        INIT_ENTRY => {
            let ra = c.g[RA][0] as u32;
            let self_full = arg64(c, 0);
            let be_full = call_full(c, GET_BE, [0; 8])?;
            let iface_full = call_full(c, GET_INTERFACE, [be_full, 0, 0, 0, 0, 0, 0, 0])?;
            st = InitState {
                ra,
                self_full,
                iface_full,
                map_ptr: SECTION_TABLE.wrapping_add(SECTION_STATE),
                map_left: 0x31,
                i_full: 0,
                next_i: 0,
                j_full: 0,
            };
            stage = InitStage::ClearMap;
        }
        INIT_CLEAR_MAP => {
            st = *c.state::<InitState>();
            stage = InitStage::ClearMap;
        }
        INIT_NEXT_ENTRY => {
            st = *c.state::<InitState>();
            stage = InitStage::NextEntry;
        }
        INIT_COMPARE => {
            st = *c.state::<InitState>();
            stage = InitStage::Compare;
        }
        _ => {
            c.jump_out(head, INIT_ENTRY, INIT_END);
            return Err(Unwound);
        }
    }

    loop {
        match stage {
            InitStage::ClearMap => {
                let world_at = st.map_ptr.wrapping_sub(4);
                c.sw(world_at, u64::MAX);
                let state_at = st.map_ptr;
                st.map_left = st.map_left.wrapping_sub(1);
                c.sw(state_at, 0);
                let more = st.map_left >= 0;
                st.map_ptr = st.map_ptr.wrapping_add(SECTION_STRIDE);
                if more {
                    if back_edge_unwinds(c, INIT_CLEAR_MAP) {
                        *c.state::<InitState>() = st;
                        return Ok(None);
                    }
                    continue;
                }
                stage = InitStage::StartScan;
            }
            InitStage::StartScan => {
                wr32(c, SECTION_TABLE.wrapping_add(0x314), 0);
                st.i_full = 0;
                st.j_full = 0;
                stage = InitStage::NextEntry;
            }
            InitStage::NextEntry => {
                st.next_i = sx((st.i_full as u32).wrapping_add(1)) as u64;
                stage = InitStage::SectionLoop;
            }
            InitStage::SectionLoop => {
                let cache = world_streamer(c, st.self_full as u32);
                let count_full = call_full(c, SECTION_COUNT, [sx(cache), 0, 0, 0, 0, 0, 0, 0])?;
                if st.j_full < count_full {
                    if back_edge_unwinds(c, INIT_COMPARE) {
                        *c.state::<InitState>() = st;
                        return Ok(None);
                    }
                    stage = InitStage::Compare;
                } else {
                    stage = InitStage::NextFile;
                }
            }
            InitStage::Compare => {
                let name_full = call_full(
                    c,
                    SECTION_ENTRY,
                    [st.iface_full, st.i_full, 0, 0, 0, 0, 0, 0],
                )?;
                let cache = world_streamer(c, st.self_full as u32);
                let world_name_full = call_full(
                    c,
                    STREAMER_GET_SECTION,
                    [sx(cache), st.j_full, 0, 0, 0, 0, 0, 0],
                )?;
                let cmp = call_full(c, STRCMP, [name_full, world_name_full, 0, 0, 0, 0, 0, 0])?;
                if cmp != 0 {
                    st.j_full = sx((st.j_full as u32).wrapping_add(1)) as u64;
                    stage = InitStage::SectionLoop;
                } else {
                    stage = InitStage::StoreMatch;
                }
            }
            InitStage::StoreMatch => {
                let addr = ((st.i_full as u32) << 4)
                    .wrapping_add(SECTION_TABLE.wrapping_add(SECTION_WORLD));
                c.sw(addr, st.j_full);
                st.j_full = sx((st.j_full as u32).wrapping_add(1)) as u64;
                stage = InitStage::SectionLoop;
            }
            InitStage::NextFile => {
                st.i_full = st.next_i;
                let more = (st.i_full as i64) < 50;
                st.j_full = 0;
                if more {
                    if back_edge_unwinds(c, INIT_NEXT_ENTRY) {
                        *c.state::<InitState>() = st;
                        return Ok(None);
                    }
                    stage = InitStage::NextEntry;
                } else {
                    stage = InitStage::Finish;
                }
            }
            InitStage::Finish => {
                let this = st.self_full as u32;
                wr32(c, this.wrapping_add(SELF_SWITCH_AUX), 0);
                wr32(c, this.wrapping_add(SELF_SWITCH), 0);
                wr32(c, this.wrapping_add(SELF_EVENT_LOADED), 0);
                wr32(c, this.wrapping_add(SELF_FADE_PENDING), 0);
                wr32(c, this.wrapping_add(SELF_RESTART), 0);
                wr32(c, this.wrapping_add(SELF_EVENT), 0x16);
                wr32(c, this.wrapping_add(SELF_IDLE), 1);
                call_full(c, INIT_NODE_POOL, [st.self_full, 0, 0, 0, 0, 0, 0, 0])?;
                wr32(c, this.wrapping_add(SELF_RATE), 0);
                wr32(c, this.wrapping_add(SELF_SKY_CURRENT), u32::MAX);
                wr32(c, this.wrapping_add(SELF_SKY_ENABLED), 0);
                wr32(c, this.wrapping_add(SELF_SKY_PENDING), 0);
                return Ok(Some(st.ra));
            }
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_section_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_section_man_request_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_request_unload(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_section_man_is_event_loaded(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_is_event_loaded(c, arg64(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_section_man_request_activate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_request_activate(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_section_man_load_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_load_event(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_section_man_init(c: &mut Cpu) {
    if let Ok(Some(ra)) = section_man_init(c) {
        c.g[V0][0] = u64::MAX;
        c.g[RA][0] = sx(ra);
        c.pc = ra;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// SectionMan_LoadEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_load_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022d088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_load_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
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
        let ra = c.g[RA][0];
        let r = section_man_load_event(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionMan_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022d8d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_update)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = section_man_update(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_d8d8, a_section_man_update, "SectionMan_Update"),
    (
        0x0022_d598,
        a_section_man_request_unload,
        "SectionMan_RequestUnload",
    ),
    (
        0x0022_d278,
        a_section_man_is_event_loaded,
        "SectionMan_IsEventLoaded",
    ),
    (
        0x0022_d478,
        a_section_man_request_activate,
        "SectionMan_RequestActivate",
    ),
    (
        0x0022_d088,
        a_section_man_load_event,
        "SectionMan_LoadEvent",
    ),
    (0x0022_cd40, a_section_man_init, "SectionMan_Init"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `game_2`).
    const GATE: u32 = DATA + 0x3410;
    const MAGIC: u32 = 0x5e24_0012;

    /// This module's private fixture range: `DATA + 0xb4_0000 .. DATA + 0xb8_0000`.
    const FIX: u32 = DATA + 0xb4_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x0100;
    const FIX_NAMES: u32 = FIX + 0x1000;
    const BE: u32 = FIX + 0x2000;
    const IFACE: u32 = FIX + 0x2100;
    const SELF: u32 = FIX + 0x3000;

    const CFG_SEQ: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_COUNT: u32 = CFG + 0x08;
    const CFG_UNLOADED_CTR: u32 = CFG + 0x10;
    const CFG_UNLOADED_PAT: u32 = CFG + 0x14;
    const CFG_RELEASE_CTR: u32 = CFG + 0x18;
    const CFG_RELEASE_PAT: u32 = CFG + 0x1c;
    const CFG_RESIDENT_CTR: u32 = CFG + 0x20;
    const CFG_RESIDENT_PAT: u32 = CFG + 0x24;
    const CFG_FIELD_CTR: u32 = CFG + 0x28;
    const CFG_FIELD_PAT: u32 = CFG + 0x2c;
    const CFG_OVERLAY_CTR: u32 = CFG + 0x30;
    const CFG_OVERLAY_PAT: u32 = CFG + 0x34;
    const CFG_REQ_CTR: u32 = CFG + 0x38;
    const CFG_REQ_PAT: u32 = CFG + 0x3c;
    const CFG_ISLOADED_CTR: u32 = CFG + 0x40;
    const CFG_ISLOADED_PAT: u32 = CFG + 0x44;

    const UNWOUND: u32 = 0xdead_0000;

    const ENTRY_UPDATE: u32 = 0x0022_d8d8;
    const ENTRY_REQUEST_UNLOAD: u32 = 0x0022_d598;
    const ENTRY_IS_EVENT_LOADED: u32 = 0x0022_d278;
    const ENTRY_REQUEST_ACTIVATE: u32 = 0x0022_d478;
    const ENTRY_LOAD_EVENT: u32 = 0x0022_d088;
    const ENTRY_INIT: u32 = 0x0022_cd40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn pattern(seed: u32, salt: u32) -> u32 {
        match (seed / 3 + salt) % 5 {
            0 => 0,
            1 => u32::MAX,
            2 => 0x5555_5555,
            3 => 0xaaaa_aaaa,
            _ => fakes::mix(((seed as u64) << 32) ^ salt as u64) as u32,
        }
    }

    fn reset_cfg(c: &mut Cpu) {
        for i in 0..0x50u32 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn set_patterns(c: &mut Cpu, seed: u32) {
        put32(c, CFG_UNLOADED_PAT, pattern(seed, 1));
        put32(c, CFG_RELEASE_PAT, pattern(seed, 2));
        put32(c, CFG_RESIDENT_PAT, pattern(seed, 3));
        put32(c, CFG_FIELD_PAT, pattern(seed, 4));
        put32(c, CFG_OVERLAY_PAT, pattern(seed, 5));
        put32(c, CFG_REQ_PAT, pattern(seed, 6));
        put32(c, CFG_ISLOADED_PAT, pattern(seed, 7));
    }

    fn next_bit(c: &mut Cpu, ctr: u32, pat: u32) -> bool {
        let n = c.bus.read32(ctr);
        c.bus.write32(ctr, n.wrapping_add(1));
        ((c.bus.read32(pat) >> (n & 31)) & 1) != 0
    }

    fn fake_ret(c: &mut Cpu, value: u64) {
        let seq = c.bus.read32(CFG_SEQ);
        c.bus.write32(CFG_SEQ, seq.wrapping_add(1));
        c.g[V0][0] = value;
        let unwind = c.bus.read32(CFG_UNWIND);
        c.pc = if seq == unwind {
            UNWOUND
        } else {
            c.g[RA][0] as u32
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            fake_ret(c, BE as u64);
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            fake_ret(c, IFACE as u64);
        };
        fake_section_entry_name s01 OVERRIDE_00144D38 f_00144d38__generated |c| {
            let id = c.g[A1][0] as u32 & 0x3f;
            fake_ret(c, (FIX_NAMES + (id << 3)) as u64);
        };
        fake_section_field10 s01 OVERRIDE_00144D50 f_00144d50__generated |c| {
            let bit = next_bit(c, CFG_FIELD_CTR, CFG_FIELD_PAT);
            fake_ret(c, if bit { 4 } else { 0 });
        };
        fake_request_unload s05 OVERRIDE_0022D598 f_0022d598__generated |c| {
            fake_ret(c, 0);
        };
        fake_request_activate s05 OVERRIDE_0022D478 f_0022d478__generated |c| {
            fake_ret(c, 0);
        };
        fake_queue_section s05 OVERRIDE_0022E298 f_0022e298__generated |c| {
            fake_ret(c, 0);
        };
        fake_next_queued s05 OVERRIDE_0022E348 f_0022e348__generated |c| {
            let this = c.g[A0][0] as u32;
            let node = c.g[A1][0] as u32;
            let next = if node == 0 {
                c.lw(this.wrapping_add(SELF_QUEUE_HEAD))
            } else {
                c.lw(node.wrapping_add(4))
            };
            fake_ret(c, next);
        };
        fake_dequeue_section s05 OVERRIDE_0022E360 f_0022e360__generated |c| {
            let this = c.g[A0][0] as u32;
            let prev = c.g[A1][0] as u32;
            let node = c.g[A2][0] as u32;
            let next = c.lw(node.wrapping_add(4));
            if prev != 0 {
                c.sw(prev.wrapping_add(4), next);
            } else {
                c.sw(this.wrapping_add(SELF_QUEUE_HEAD), next);
            }
            let count = c.lw(this.wrapping_add(SELF_QUEUE_COUNT)) as u32;
            c.sw(this.wrapping_add(SELF_QUEUE_COUNT), sx(count.wrapping_sub(1)));
            fake_ret(c, 0);
        };
        fake_apply_sky s05 OVERRIDE_0022DE98 f_0022de98__generated |c| {
            fake_ret(c, 0);
        };
        fake_request_sky s05 OVERRIDE_0022DE58 f_0022de58__generated |c| {
            fake_ret(c, 0);
        };
        fake_begin_switch s05 OVERRIDE_0022DF50 f_0022df50__generated |c| {
            fake_ret(c, 0);
        };
        fake_overlay_done s05 OVERRIDE_0022DFD0 f_0022dfd0__generated |c| {
            let bit = next_bit(c, CFG_OVERLAY_CTR, CFG_OVERLAY_PAT);
            fake_ret(c, bit as u64);
        };
        fake_finish_switch s05 OVERRIDE_0022DFF0 f_0022dff0__generated |c| {
            fake_ret(c, 0);
        };
        fake_select_peak_lighting s05 OVERRIDE_0022E180 f_0022e180__generated |c| {
            fake_ret(c, 0);
        };
        fake_init_node_pool s05 OVERRIDE_0022E228 f_0022e228__generated |c| {
            fake_ret(c, 0);
        };
        fake_advance_switch_sync s05 OVERRIDE_0022D668 f_0022d668__generated |c| {
            fake_ret(c, 0);
        };
        fake_is_section_loaded s05 OVERRIDE_0022E078 f_0022e078__generated |c| {
            let bit = next_bit(c, CFG_ISLOADED_CTR, CFG_ISLOADED_PAT);
            fake_ret(c, bit as u64);
        };
        fake_section_unloaded s13 OVERRIDE_003A9890 f_003a9890__generated |c| {
            let bit = next_bit(c, CFG_UNLOADED_CTR, CFG_UNLOADED_PAT);
            fake_ret(c, bit as u64);
        };
        fake_release_section s13 OVERRIDE_003A9958 f_003a9958__generated |c| {
            let bit = next_bit(c, CFG_RELEASE_CTR, CFG_RELEASE_PAT);
            fake_ret(c, bit as u64);
        };
        fake_section_resident s13 OVERRIDE_003A9858 f_003a9858__generated |c| {
            let bit = next_bit(c, CFG_RESIDENT_CTR, CFG_RESIDENT_PAT);
            fake_ret(c, bit as u64);
        };
        fake_activate_section s13 OVERRIDE_003A99D8 f_003a99d8__generated |c| {
            fake_ret(c, 0);
        };
        fake_section_count s13 OVERRIDE_003A9800 f_003a9800__generated |c| {
            let count = c.bus.read32(CFG_COUNT) as u64;
            fake_ret(c, count);
        };
        fake_request_section s13 OVERRIDE_003A98C8 f_003a98c8__generated |c| {
            let bit = next_bit(c, CFG_REQ_CTR, CFG_REQ_PAT);
            fake_ret(c, bit as u64);
        };
        fake_streamer_get_section s13 OVERRIDE_003A9820 f_003a9820__generated |c| {
            let id = c.g[A1][0] as u32 & 0x3f;
            fake_ret(c, (FIX_NAMES + (id << 3)) as u64);
        };
        fake_set_rate s13 OVERRIDE_003A7058 f_003a7058__generated |c| {
            fake_ret(c, 0);
        };
        fake_on_section_unload s06 OVERRIDE_00230360 f_00230360__generated |c| {
            fake_ret(c, 0);
        };
        fake_invalidate_focus s06 OVERRIDE_00230338 f_00230338__generated |c| {
            fake_ret(c, 0);
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            fake_ret(c, 0);
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let equal = c.g[A0][0] == c.g[A1][0];
            fake_ret(c, if equal { 0 } else { 1 });
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_result {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn base_machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        reset_cfg(c);
        set_patterns(c, seed);
        put32(
            c,
            CFG_UNWIND,
            if seed % 7 == 6 {
                (seed / 7) % 24
            } else {
                u32::MAX
            },
        );
        c.pc = entry;
        put64(c, RESULT, 0);
        r
    }

    // --- SectionMan_Update. --------------------------------------------------------------------
    // Branches: pending sky applied or not; empty queue with switch 0 (early return) or non-zero;
    // every section state 0..=8, out-of-range states (9, negative), and forged state-table target
    // (jump_out); state 1/2 field10 ==4 or not and sky pending; state 5 release true/false;
    // state 6/8 resident true/false; state 7 unloaded true/false; dequeue on remove and plain
    // next; pending request block with busy/pending combinations, section count <2 / >=2 (prefix
    // multi/single), state 3/4 request accepted or not; rate class changed / stream off / view
    // inactive / visible false/true; switch states 0..=4, out-of-range, state 1/3 BeginSwitch,
    // state 4 force-off / overlay not done / finish, and forged switch-table target (jump_out);
    // idle/ready stores and SetRate; fakes unwind at varied call indices.

    pair_void!(new_update, a_section_man_update);

    #[test]
    fn section_man_update_boundary() {
        fakes::boundary(new_update, 300, &|c, seed| {
            let mut r = base_machine(c, seed, ENTRY_UPDATE);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;

            put32(c, CFG_COUNT, seed % 4);
            let states = [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xffff_ffff, 12];
            let state_table = [
                STATE_ZERO,
                STATE_ONE,
                STATE_TWO,
                STATE_THREE,
                STATE_FOUR,
                STATE_FIVE,
                STATE_SIX,
                STATE_SEVEN,
                STATE_EIGHT,
            ];
            for (i, v) in state_table.iter().enumerate() {
                put32(c, STATE_TABLE + 4 * i as u32, *v);
            }
            let switch_table = [
                SWITCH_NOOP,
                SWITCH_ONE,
                SWITCH_NOOP,
                SWITCH_THREE,
                SWITCH_FOUR,
            ];
            for (i, v) in switch_table.iter().enumerate() {
                put32(c, SWITCH_TABLE + 4 * i as u32, *v);
            }
            for i in 0..8u32 {
                put32(c, SKY_PRIORITY + 4 * i, r.next_u32());
            }
            for i in 0..5u32 {
                put32(c, RATES + 4 * i, r.next_u32() % 16);
            }

            let this = SELF;
            let game = FIX + 0x4000;
            let holder = FIX + 0x4100;
            let view = FIX + 0x4200;
            fill(c, &mut r, this, 0x1d4 / 4);
            put32(c, this + SELF_GAME, game);
            put32(c, game + GAME_HOLDER, holder);
            put32(c, holder, view);
            hold_live::<World>(c, holder);
            put32(c, view + VIEW_ACTIVE, r.next_u32() & 1);
            put32(c, view + VIEW_VISIBLE, r.next_u32() & 1);
            put32(c, this + SELF_SKY_PENDING, (r.next_u32() % 3 == 0) as u32);

            let forged_state = seed % 53 == 52;
            let forged_switch = seed % 71 == 70;
            let force_state4 = seed % 41 == 40;
            if forged_state || forged_switch {
                fakes::may_not_return();
            }
            if forged_state {
                for k in 0..9u32 {
                    put32(c, STATE_TABLE + 4 * k, 0x0022_d640);
                }
            }
            if forged_switch {
                for k in 0..5u32 {
                    put32(c, SWITCH_TABLE + 4 * k, 0x0022_d640);
                }
            }
            let switch_vals = [0u32, 1, 2, 3, 4, 5, 6, 0xffff_ffff, 4, 3, 1, 2, 0, 4];
            let switch = if forged_switch {
                1
            } else if force_state4 {
                4
            } else {
                switch_vals[(seed as usize + 1) % switch_vals.len()]
            };
            put32(c, this + SELF_SWITCH, switch);
            put32(c, this + SELF_SWITCH_AUX, r.next_u32());
            put32(c, this + SELF_EVENT_LOADED, (r.next_u32() % 3 != 0) as u32);
            put32(c, this + SELF_RATE, r.next_u32());
            put32(c, this + SELF_IDLE, r.next_u32());

            let n = if forged_state {
                1
            } else if forged_switch {
                0
            } else if force_state4 {
                1
            } else if seed % 6 == 0 {
                0
            } else {
                1 + (seed as usize / 6) % 6
            };
            let mut used: Vec<u32> = Vec::new();
            let mut prev = 0u32;
            for k in 0..n as u32 {
                let mut idx = seed.wrapping_add(13 * k) % 50;
                while used.contains(&idx) {
                    idx = (idx + 1) % 50;
                }
                used.push(idx);
                let node = FIX + 0x5000 + 0x10 * k;
                put32(c, node, idx);
                put32(c, node + 4, 0);
                if k == 0 {
                    put32(c, this + SELF_QUEUE_HEAD, node);
                } else {
                    put32(c, prev + 4, node);
                }
                prev = node;
                let rec = SECTION_TABLE + SECTION_STRIDE * idx;
                put32(c, rec + SECTION_WORLD, r.next_u32() % 16);
                let state = if forged_state {
                    0
                } else if force_state4 && k == 0 {
                    4
                } else {
                    states[(seed as usize + k as usize * 5) % states.len()]
                };
                put32(c, rec + SECTION_STATE, state);
                put32(c, rec + SECTION_SKY, r.next_u32() % 8);
            }
            if n == 0 {
                put32(c, this + SELF_QUEUE_HEAD, 0);
            }
            put32(c, this + SELF_QUEUE_COUNT, n as u32);
            c.g[A0][0] = SELF as u64;
        });
    }

    // --- SectionMan_RequestUnload. -------------------------------------------------------------
    // Branches: slot negative (skip), every state 0..=8 (0/4/5/7/8 unchanged, 3 -> 0,
    // 1/2/6 -> 5), out-of-range state 9, forged table target (jump_out), queued self arg with
    // high bits, and fake unwind.

    pair_void!(new_request_unload, a_section_man_request_unload);

    #[test]
    fn section_man_request_unload_boundary() {
        fakes::boundary(new_request_unload, 320, &|c, seed| {
            let mut r = base_machine(c, seed, ENTRY_REQUEST_UNLOAD);
            for state in 0..9u32 {
                let label = match state {
                    3 => UNLOAD_TO_ZERO,
                    1 | 2 | 6 => UNLOAD_TO_FIVE,
                    _ => UNLOAD_KEEP,
                };
                put32(c, UNLOAD_TABLE + 4 * state, label);
            }
            let idx = seed % 4;
            let states = [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xffff_ffff];
            let mut state = states[((seed / 4) as usize) % states.len()];
            if seed % 40 == 39 {
                state = 4;
                put32(c, UNLOAD_TABLE + 16, 0x0022_d640);
            }
            let section = SECTION_TABLE + SECTION_STRIDE * idx;
            let slot = if seed % 40 == 39 {
                0
            } else if (seed / 4) % 5 == 0 {
                0xffff_ffff
            } else {
                r.next_u32() % 3
            };
            put32(c, section + SECTION_WORLD, slot);
            put32(c, section + SECTION_STATE, state);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | idx as u64;
        });
    }

    // --- SectionMan_IsEventLoaded. -------------------------------------------------------------
    // Branches: count 0..=4 with all own sections loaded (loop completes), a miss in the first
    // loop (break, ok=0), both extra section kinds absent (negative), mapped but negative world
    // id, present and loaded/not loaded; the returned ok word is stored and compared; fake
    // unwind.

    pair_result!(new_is_event_loaded, a_section_man_is_event_loaded);

    #[test]
    fn section_man_is_event_loaded_boundary() {
        fakes::boundary(new_is_event_loaded, 200, &|c, seed| {
            let mut r = base_machine(c, seed, ENTRY_IS_EVENT_LOADED);
            let event = seed % 3;
            let rec = LOCATION_TABLE + LOCATION_STRIDE * event;
            let count = [0u32, 1, 2, 3, 4][(seed / 3) as usize % 5];
            put32(c, rec + LOCATION_COUNT, count);
            for i in 0..4u32 {
                put32(c, rec + LOCATION_IDS + 4 * i, r.next_u32() % 8);
            }
            let extra = |k: u32| match k % 4 {
                0 => u32::MAX,
                1 => 5,
                2 => 1,
                _ => 2,
            };
            put32(c, rec + LOCATION_EXTRA, extra(seed / 15));
            put32(c, rec + LOCATION_SECOND, extra(seed / 60));
            for i in 0..3u32 {
                let entry = SECTION_TABLE + SECTION_STRIDE * i;
                put32(
                    c,
                    entry + SECTION_WORLD,
                    if (seed / 7 + i) % 2 == 0 {
                        0xffff_ffff
                    } else {
                        i
                    },
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | event as u64;
        });
    }

    // --- SectionMan_RequestActivate. -----------------------------------------------------------
    // Branches: negative world id (skip), state 0/3/7 -> 4, 6 -> 8, 1/5 -> 2 + activation call
    // (state stored before the call), 2/4/8 unchanged, out-of-range 9/12/negative, forged table
    // target (jump_out), queued self/idx lanes with high bits, fake unwind.

    pair_void!(new_request_activate, a_section_man_request_activate);

    #[test]
    fn section_man_request_activate_boundary() {
        fakes::boundary(new_request_activate, 200, &|c, seed| {
            let mut r = base_machine(c, seed, ENTRY_REQUEST_ACTIVATE);
            let table = [
                ACTIVATE_TO_FOUR_A,
                ACTIVATE_TO_TWO,
                ACTIVATE_KEEP,
                ACTIVATE_TO_FOUR_C,
                ACTIVATE_KEEP,
                ACTIVATE_TO_TWO,
                ACTIVATE_TO_EIGHT,
                ACTIVATE_TO_FOUR_B,
                ACTIVATE_KEEP,
            ];
            for (i, v) in table.iter().enumerate() {
                put32(c, ACTIVATE_TABLE + 4 * i as u32, *v);
            }
            let idx = seed % 3;
            let states = [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 0xffff_ffff];
            let state = states[(seed as usize) % states.len()];
            if seed % 17 == 16 && state < 9 {
                put32(c, ACTIVATE_TABLE + 4 * state, 0x0022_d5a0);
            }
            let section = SECTION_TABLE + SECTION_STRIDE * idx;
            let world = if seed % 5 == 4 {
                0xffff_ffff
            } else {
                r.next_u32() % 40
            };
            put32(c, section + SECTION_WORLD, world);
            put32(c, section + SECTION_STATE, state);
            let this = SELF;
            let game = FIX + 0x4000;
            let holder = FIX + 0x4100;
            let view = FIX + 0x4200;
            put32(c, this + SELF_GAME, game);
            put32(c, game + GAME_HOLDER, holder);
            put32(c, holder, view);
            hold_live::<World>(c, holder);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | idx as u64;
        });
    }

    // --- SectionMan_LoadEvent. -----------------------------------------------------------------
    // Branches: mode == 7 (table mode) vs caller mode (including high-bit non-7 forms); extra
    // field negative (keep 0x31) or non-negative (including 0x31); inner search hit (early break)
    // and miss; protected sections 43..=48 and the 0x2b special; unload call for kept/unkept
    // sections; activation loop count 0 / 1..4 (count re-read), extras/second sections negative,
    // 0x31 and present; SelectPeakLighting/AdvanceEventSwitchSync args with self/idx/mode whole
    // lanes; fake unwind.

    pair_void!(new_load_event, a_section_man_load_event);

    #[test]
    fn section_man_load_event_boundary() {
        fakes::boundary(new_load_event, 120, &|c, seed| {
            let mut r = base_machine(c, seed, ENTRY_LOAD_EVENT);
            let this = SELF;
            put32(c, this + SELF_EVENT, r.next_u32());
            put32(c, this + SELF_EVENT_LOADED, r.next_u32());
            let idx = seed % 3;
            for i in 0..3u32 {
                let rec = LOCATION_TABLE + LOCATION_STRIDE * i;
                put32(c, rec + LOCATION_COUNT, r.next_u32() % 5);
                let extra = [u32::MAX, 5, 49, 44, 0x31, 0, 1, 2][(r.next_u32() % 8) as usize];
                put32(c, rec + LOCATION_EXTRA, extra);
                let second = [u32::MAX, 9, 20, 0, 3][(r.next_u32() % 5) as usize];
                put32(c, rec + LOCATION_SECOND, second);
                for k in 0..6u32 {
                    let id = [3u32, 43, 46, 12, 49, 0, 1, 2, 47, 48][(r.next_u32() % 10) as usize];
                    put32(c, rec + LOCATION_IDS + 4 * k, id);
                }
                put32(
                    c,
                    LOCATION_MODES + LOCATION_MODE_STRIDE * i + LOCATION_MODE,
                    r.next_u32() % 6,
                );
            }
            let modes = [
                7u64,
                0,
                3,
                7,
                0xdead_beef_0000_0007,
                5,
                0xffff_ffff_0000_0007,
            ];
            let mode = modes[(r.next_u32() as usize) % modes.len()];
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | idx as u64;
            c.g[A2][0] = mode;
        });
    }

    // --- SectionMan_Init. ----------------------------------------------------------------------
    // Branches: entry BE/interface getters; 50-entry clear loop with resumable back edge;
    // section table entry 49 world reset; streamer section count 0..3 (inner loop skipped,
    // matched early and mismatched to the end), map world id store at STORE_MATCH, next-entry
    // and section-loop resumable edges; all final field stores; InitNodePool call and unwind;
    // fake unwind at varied calls.

    pair_void!(new_init, a_section_man_init);

    #[test]
    fn section_man_init_boundary() {
        fakes::boundary(new_init, 60, &|c, seed| {
            let mut r = base_machine(c, seed, ENTRY_INIT);
            put32(c, CFG_COUNT, seed % 4);
            let this = SELF;
            let game = FIX + 0x4000;
            let holder = FIX + 0x4100;
            let view = FIX + 0x4200;
            fill(c, &mut r, this, 0x1d4 / 4);
            put32(c, this + SELF_GAME, game);
            put32(c, game + GAME_HOLDER, holder);
            put32(c, holder, view);
            hold_live::<World>(c, holder);
            for k in 0..50u32 {
                let rec = SECTION_TABLE + SECTION_STRIDE * k;
                put32(c, rec, r.next_u32());
                put32(c, rec + SECTION_WORLD, r.next_u32());
                put32(c, rec + SECTION_STATE, r.next_u32());
                put32(c, rec + SECTION_SKY, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        });
    }
}

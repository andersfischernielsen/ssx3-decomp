//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-19`): the creation of the mission rider and of the computer actor riders, the
//! loading of the track paths, and the two placements of the riders on the first track path
//! that has a finish-line marker (all at the path start, or staggered by 1000 units each).
//!
//! The AI manager, the riders and the track path data stay in guest RAM where the register-level
//! code still reads them, through the named offsets below. Calls into code that is still register
//! level (the best-effort interfaces, the allocator, the rider constructors and methods, the path
//! data) are `gcall`/`gvcall`s by address, so the call logs match the old bodies'.
//!
//! The placements do their float work as the old bodies do: the marker distance, the clamp at
//! zero and the staggering offset on the FPU (`FpuF32`), the direction `a - b` with its length
//! (`vu0Length`: `vmul`, then the sum through `adda`/`madda`/`madd` with `vf6.x = 1`, then `sqrt`)
//! and its normalisation (`div` of 1 by the length into Q, `vmul` by Q) on the VU0 lane functions
//! (`VuF32`). The vector buffers the register-level callees fill and read (`Path_GetPointAtDistance`
//! writes two points, `Rider_Place` reads the second point and the direction) are lent guest
//! memory (`scratch::lend`, 0x30 bytes) for the placement.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (except the buffers above), the stale argument registers the old bodies leave
//! behind for callees that do not read them (`Rider_ctor` gets `a1`..`a3` from the allocator call,
//! the other callees' trailing registers), `HI`/`LO` left by the `mult` of the staggered offset,
//! the VU0 registers (`vf3`..`vf6`, ACC, Q) and the scratch quadword the old bodies leave in
//! their frame, and the old bodies' 64-bit compare of the `which`/count argument (the
//! typed side compares the 32-bit value; callers pass sign-extended words).

use crate::ai::{RiderList, list_count, list_get, list_set};
use crate::call::{Unwound, gvcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, with_player_fields};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// `gp - 0x848`: the game module (`+0x84` the world, whose `+0x34` is the mission setup object
/// whose `+0x6c` word goes to the mission rider's input).
const G_GAME: i32 = -0x848;
const APP_GAME_MODULE: u32 = 0x84;
#[cfg(test)]
const GAME_PLAYBACK_MAN: u32 = 0x34;
const MISSION_SETUP_WORD: u32 = 0x6c;
/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;

/// The track path data (`D_004D33A0`): its address, and the path count at `+0x10`.
const PATH_DATA: u32 = 0x004d_33a0;
const PATH_COUNT: u32 = 0x004d_33b0;

/// The AI manager (`cAI`) is a typed object (`ssx3_game_base::race::Ai`). The character ids of
/// the computer actors are the words from `+0x20`, indexed by the allocated actor count (they
/// run on over the rider slots, as in the old body); the offsets below are the fixtures' places.
const AI_CHAR_IDS: u32 = 0x20;
#[cfg(test)]
const AI_RIDERS: u32 = 0x28;
#[cfg(test)]
const AI_FIRST_FREE: u32 = 0x78;
#[cfg(test)]
const AI_ACTOR_COUNT: u32 = 0x84;
#[cfg(test)]
const AI_MISSION_COUNT: u32 = 0x88;
#[cfg(test)]
const AI_ACTORS_REQUIRED: u32 = 0x94;

/// The word of the AI block at `+0x20 + 4 * n` (`n` the allocated actor count) as the typed
/// fields hold it: the podium actors, the rider slots, the players, the computers, the actors.
/// A word past those (the game allocates at most five actors) halts.
fn char_id(c: &mut Cpu, ai: u32, n: u32) -> u32 {
    let off = AI_CHAR_IDS.wrapping_add(n << 2);
    let w = c.read_object::<Ai, _>(ai, |a| match off {
        0x20..=0x27 => Some(a.podium_actors[((off - 0x20) / 4) as usize]),
        0x28..=0x3f => Some(a.riders[((off - 0x28) / 4) as usize]),
        0x40..=0x47 => Some(a.players[((off - 0x40) / 4) as usize]),
        0x48..=0x5b => Some(a.computers[((off - 0x48) / 4) as usize]),
        0x5c..=0x6f => Some(a.actors[((off - 0x5c) / 4) as usize]),
        _ => None,
    });
    match w {
        Some(v) => v,
        None => {
            c.fatal(c.pc, "AI actor character id index past the AI table");
            0
        }
    }
}

/// The first free rider slot (`riders_allocated`).
fn first_free(c: &mut Cpu, ai: u32) -> u32 {
    list_count(c, ai, RiderList::Roster) as u32
}

/// A player (or actor) object: the rider (`+0x18`, the ground-motion part's virtual-base
/// pointer, read through `vbase`).
const PLAYER_RIDER: u32 = 0x18;
/// The mission rider player object (`0x1950` bytes): the rider base lives at `+0xe10`; the
/// object holds the virtual-base pointer to it at 31 places (gcc 2.9x, the rider handler's
/// `_vb$6cRider` words, `vbase::RIDER_HANDLER_VBASES`, typed once the constructor adopts them),
/// the first of which is the player's rider pointer (`+0x18`); then the word `+0xde8`.
const MISSION_SIZE: u32 = 0x1950;
const MISSION_RIDER_AT: u32 = 0xe10;
const MISSION_BASE_LINKS: [u32; 31] = [
    0xd20, 0xc70, 0xb40, 0xb00, 0xaf0, 0xad0, 0x9c0, 0x610, 0x520, 0x470, 0x3b0, 0x3a0, 0x398,
    0x384, 0x364, 0x358, 0x340, 0x2b8, 0x2a4, 0x288, 0x224, 0x200, 0x1f0, 0x1e4, 0x1c0, 0x1b0,
    0x100, 0xa0, 0x70, 0x24, 0x18,
];
const MISSION_WORD_DE8: u32 = 0xde8;
/// The vtable words and the model pointer the mission rider's base gets: the rider base's
/// `+0x6e8`, `+0x6d0`, `+0x6c0` words, the word `+0xde8` of the object and the model (`+0x780`).
const VT_6E8: u32 = 0x0045_8240;
const VT_6D0: u32 = 0x0045_9b90;
const VT_6C0: u32 = 0x0045_8288;
const WORD_DE8: u32 = 0x0045_8338;
const RB_VT_6E8: u32 = 0x6e8;
const RB_VT_6D0: u32 = 0x6d0;
const RB_VT_6C0: u32 = 0x6c0;

/// The names the allocations are tagged with.
const NAME_MISSION: u32 = 0x0045_7f20;
const NAME_ACTOR: u32 = 0x0045_7f40;
const ACTOR_SIZE: u32 = 0x1a90;

/// Float words.
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
const THOUSAND: FpuF32 = FpuF32(0x447a_0000);
const HALF_BITS: u32 = 0x3f00_0000;
/// The penalty time of a staggered rider: 3600 ticks per rider position.
const PENALTY_STEP: u32 = 0xe10;
/// The ninth argument of `Rider_Place`: the place flags.
const PLACE_FLAGS: u32 = 5;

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

/// A quadword (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The guest memory a placement lends its callees: the two path points (`buf`, `buf + 0x10`:
/// filled by the path, the second read by `Rider_Place`) and the direction (`buf + 0x20`: read by
/// `Rider_Place`, which gets both addresses).
const PLACE_LEND: u32 = 0x30;

/// The direction a rider is placed with, written to the lent buffer at `buf + 0x20` for
/// `Rider_Place`: `d = a - b` (the two points at `buf` and `buf + 0x10`), normalised
/// (`d * (1 / |d|)` through Q) when its length is above 1.0, else the rider's own facing quadword
/// (`+0x1b0` of the rider in slot `j` of the AI's riders).
fn place_direction(c: &mut Cpu, buf: u32, ai: u32, j: u32) {
    let a = rdq(c, buf);
    let b = rdq(c, buf + 0x10);
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
    let len = VuF32::sqrt(vdot(d, d));
    if FpuF32::ONE.lt(FpuF32(len.0)) {
        let q = VuF32::div(VuF32::ONE, len);
        wrq(c, buf + 0x20, [d[0] * q, d[1] * q, d[2] * q, d[3] * q]);
    } else {
        let rider = list_get(c, ai, RiderList::Roster, j);
        let facing = read_rider(c, rider, |r| r.matrix[1]);
        wrq(c, buf + 0x20, facing.map(|lane| VuF32(lane.to_bits())));
    }
}

// --- AI_CreateMissionRider. --------------------------------------------------------------------

/// `void AI_CreateMissionRider(AI *ai)` (0x129c00): unless a mission rider is loaded, create the
/// mission rider's `Player` (0x1950 bytes, its rider base at `+0xe10`, the base pointers set
/// before the constructors, the vtable words after), give it the mission input (the word of the
/// world's mission setup object, pad 0), set the model's colour scale (0.5), let the character
/// interface set the slot's attributes, put the rider in the first free slot (index and
/// controller 0), create its focus box and metrics, load it, assign the race slot and record the
/// player in the mission table.
pub fn ai_create_mission_rider(c: &mut Cpu, ai: u32) -> R<()> {
    if list_count(c, ai, RiderList::Missions) > 0 {
        return Ok(());
    }
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _rm = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let module = gp_word(c, G_GAME);
    let game = rd32(c, module.wrapping_add(APP_GAME_MODULE));
    let index = first_free(c, ai);
    let setup = c.read_object::<GameModule, _>(game, |g| g.playback_man);
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        MISSION_SIZE,
        NAME_MISSION,
        0x8000_0000,
        0,
    )?;
    let base = mem.wrapping_add(MISSION_RIDER_AT);
    for off in MISSION_BASE_LINKS {
        set_vbase(c, mem.wrapping_add(off), base);
    }
    crate::rider_24::call_rider_ctor(c, base)?;
    crate::rider_25::call_player_ctor(c, mem, 0)?;
    let rider = vbase(c, mem.wrapping_add(PLAYER_RIDER));
    wr32(c, rider.wrapping_add(RB_VT_6E8), VT_6E8);
    wr32(c, rider.wrapping_add(RB_VT_6D0), VT_6D0);
    wr32(c, rider.wrapping_add(RB_VT_6C0), VT_6C0);
    wr32(c, mem.wrapping_add(MISSION_WORD_DE8), WORD_DE8);
    let input = rd32(c, setup.wrapping_add(MISSION_SETUP_WORD));
    with_player_fields(c, mem.wrapping_add(OWN_FIELDS), |p| {
        p.input = input;
        p.pad = 0;
    });
    // From here on every callee sees the colour scale in f12 and f13.
    c.f[12] = HALF_BITS;
    c.f[13] = HALF_BITS;
    let model = read_rider(c, rider, |r| r.anim_model);
    ssx3_game_animation::animmodel::call_set_color_scale(c, model, c.f[12], c.f[13])?;
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let chars = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
    ssx3_game_be::beintplayer_2::call_be_char_int_set_all_attribs(c, chars, index, 5)?;
    let rider = if mem == 0 {
        0
    } else {
        vbase(c, mem.wrapping_add(PLAYER_RIDER))
    };
    list_set(c, ai, RiderList::Roster, index, rider);
    with_rider(c, rider, |r| r.ai_index = index as i32);
    let rider = list_get(c, ai, RiderList::Roster, index);
    with_rider(c, rider, |r| r.view_index = 0);
    // The rider's creation and load (register-level) look at the slot table in guest RAM.
    c.release_object(ai);
    let rider = vbase(c, mem.wrapping_add(PLAYER_RIDER));
    crate::rider_5::call_rider_create_focus_box(c, rider)?;
    let rider = vbase(c, mem.wrapping_add(PLAYER_RIDER));
    crate::rider_25::call_rider_create_rider_metrix(c, rider)?;
    let rider = list_get(c, ai, RiderList::Roster, index);
    crate::rider_25::call_rider_load(c, rider, 0)?;
    ssx3_game_be::beintnewrace::call_be_new_race_int_set_rider_slot(c, index, index)?;
    let n = list_count(c, ai, RiderList::Missions) as u32;
    list_set(c, ai, RiderList::Missions, n, mem);
    c.object::<Ai>(ai).riders_allocated = index.wrapping_add(1) as i32;
    c.object::<Ai>(ai).mission_riders_loaded = (n as i32).wrapping_add(1);
    Ok(())
}

// --- AI_CreateActorRiders. ---------------------------------------------------------------------

/// `void AI_CreateActorRiders(AI *ai)` (0x129ff8): create the computer actor riders still
/// required (`required - allocated`, from the first free slot): for each take the character id
/// of its actor index, build a `ComputerActorRider` (0x1a90 bytes) and put its rider in the slot
/// with its index and controller -1, move the pad (-1), character and alternative character (0)
/// to the interface, create its metrics and record the actor. Finally the interface updates and
/// the first free slot moves on.
pub fn ai_create_actor_riders(c: &mut Cpu, ai: u32) -> R<()> {
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
    let (required, allocated) =
        c.read_object::<Ai, _>(ai, |a| (a.actors_required, a.actors_allocated));
    let mut left = required.wrapping_sub(allocated);
    let mut idx = first_free(c, ai);
    if left > 0 {
        let mut slot = idx;
        loop {
            let n = list_count(c, ai, RiderList::Actors) as u32;
            let character = char_id(c, ai, n);
            let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                ACTOR_SIZE,
                NAME_ACTOR,
                0x8000_0000,
                0,
            )?;
            let actor = crate::computer_8::call_computer_actor_rider_ctor(c, mem, 1, 1)?;
            let rider = if actor == 0 {
                0
            } else {
                vbase(c, actor.wrapping_add(PLAYER_RIDER))
            };
            list_set(c, ai, RiderList::Roster, slot, rider);
            with_rider(c, rider, |r| r.ai_index = idx as i32);
            left -= 1;
            // The interface calls (register-level) may look at the slot table in guest RAM.
            c.release_object(ai);
            ssx3_game_be::beintplayer::call_be_new_player_int_set_pad_index(c, idx, 0xffff_ffff)?;
            ssx3_game_be::beintplayer::call_be_new_player_int_set_character(c, idx, character)?;
            ssx3_game_be::beintplayer::call_benew_player_int_set_alt_character(c, idx, 0)?;
            gvcall(c, iface, 0xc, 1, &[])?;
            let rider = list_get(c, ai, RiderList::Roster, slot);
            slot = slot.wrapping_add(1);
            with_rider(c, rider, |r| r.view_index = -1);
            let rider = vbase(c, actor.wrapping_add(PLAYER_RIDER));
            crate::rider_25::call_rider_create_rider_metrix(c, rider)?;
            idx = idx.wrapping_add(1);
            let n = list_count(c, ai, RiderList::Actors) as u32;
            list_set(c, ai, RiderList::Actors, n, actor);
            c.object::<Ai>(ai).actors_allocated = (n as i32).wrapping_add(1);
            // The next actor's constructor (register-level) reads the tables from guest RAM.
            c.release_object(ai);
            if left == 0 {
                break;
            }
        }
    }
    gvcall(c, iface, 0xc, 1, &[])?;
    c.object::<Ai>(ai).riders_allocated = idx as i32;
    Ok(())
}

// --- AI_LoadTrackPaths. ------------------------------------------------------------------------

/// `void AI_LoadTrackPaths(AI *ai, const char *file)` (0x12a2b0): free the track path data, load
/// the path file, and let every rider initialise its track paths.
pub fn ai_load_track_paths(c: &mut Cpu, ai: u32, file: u32) -> R<()> {
    ssx3_game_bx::bxstringctor_3::call_path_data_free(c, PATH_DATA)?;
    ssx3_game_bx::bxstringctor_3::call_path_data_load_file(c, PATH_DATA, file)?;
    if list_count(c, ai, RiderList::Roster) <= 0 {
        return Ok(());
    }
    let mut rider = list_get(c, ai, RiderList::Roster, 0);
    let mut i = 0i32;
    loop {
        crate::computer_13::call_rider_init_track_paths(c, rider, 0)?;
        i += 1;
        if i >= list_count(c, ai, RiderList::Roster) {
            break;
        }
        rider = list_get(c, ai, RiderList::Roster, i as u32);
    }
    Ok(())
}

// --- The placements. ---------------------------------------------------------------------------

/// `void AI_PlaceRidersAtPathStart(AI *ai, int which)` (0x12a560): on the first track path with a
/// finish-line marker (the marker distance is not -1) place the rider `which` (all riders if
/// -1): both riders' states are reset, the rider is put at the point 1000 units before the
/// marker (not before the path start: the distance is clamped at 0), facing along the path
/// (the unit vector from that point to the marker, or the rider's own facing when the two are
/// less than a unit apart). Only the first such path is used.
pub fn ai_place_riders_at_path_start(c: &mut Cpu, ai: u32, which: u32) -> R<()> {
    let paths = rd32(c, PATH_COUNT) as i32;
    if paths <= 0 {
        return Ok(());
    }
    ssx3_game_base::scratch::lend(c, PLACE_LEND, |c, buf| -> R<()> {
        let mut i = 0i32;
        loop {
            let path = ssx3_game_bx::bxstringctor_3::call_path_data_get_track_path(
                c, PATH_DATA, i as u32,
            )?;
            ssx3_game_path::path_data::call_path_first_event(c, path)?;
            let marker = FpuF32(c.f[0]);
            c.f[12] = marker.0;
            if marker.eq_s(MINUS_ONE) {
                i += 1;
                if i < paths {
                    continue;
                }
                return Ok(());
            }
            let mut before = marker - THOUSAND;
            if before.lt(FpuF32::ZERO) {
                before = FpuF32::ZERO;
            }
            ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
                c, buf, path, 0, c.f[12],
            )?;
            ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
                c,
                buf + 0x10,
                path,
                0,
                before.0,
            )?;
            if list_count(c, ai, RiderList::Roster) <= 0 {
                return Ok(());
            }
            let mut j = 0u32;
            loop {
                if which == 0xffff_ffff || which == j {
                    let rider = list_get(c, ai, RiderList::Roster, j);
                    crate::rider_main_state::call_rider_set_sub_state(c, rider, 0)?;
                    let rider = list_get(c, ai, RiderList::Roster, j);
                    crate::rider_main_state::call_rider_set_main_state(c, rider, 0)?;
                    place_direction(c, buf, ai, j);
                    c.f[12] = 0;
                    let rider = list_get(c, ai, RiderList::Roster, j);
                    crate::rider_23::call_rider_place(
                        c,
                        rider,
                        buf + 0x10,
                        buf + 0x20,
                        PLACE_FLAGS,
                        c.f[12],
                    )?;
                }
                j += 1;
                if (j as i32) >= list_count(c, ai, RiderList::Roster) {
                    return Ok(());
                }
            }
        }
    })
}

/// `void AI_PlaceRidersStaggered(AI *ai, int n)` (0x12a768): like `AI_PlaceRidersAtPathStart` for
/// the first `n` riders, but each is put another 1000 units back (`n` counts down: the first
/// rider is `n * 1000` before the marker, the last 1000) and gets the penalty time `n * 3600 +
/// 3600` (with the decremented `n`) at `+0x47c`. Stops when `n` reaches 0 or the riders run out.
pub fn ai_place_riders_staggered(c: &mut Cpu, ai: u32, count: u32) -> R<()> {
    let paths = rd32(c, PATH_COUNT) as i32;
    if paths <= 0 {
        return Ok(());
    }
    ssx3_game_base::scratch::lend(c, PLACE_LEND, |c, buf| -> R<()> {
        let mut count = count;
        let mut i = 0i32;
        loop {
            let path = ssx3_game_bx::bxstringctor_3::call_path_data_get_track_path(
                c, PATH_DATA, i as u32,
            )?;
            ssx3_game_path::path_data::call_path_first_event(c, path)?;
            let marker = FpuF32(c.f[0]);
            if marker.eq_s(MINUS_ONE) {
                i += 1;
                if i < paths {
                    continue;
                }
                return Ok(());
            }
            if list_count(c, ai, RiderList::Roster) <= 0 {
                return Ok(());
            }
            let mut j = 0u32;
            loop {
                if count == 0 {
                    return Ok(());
                }
                let back = FpuF32::from_i32(count as i32) * THOUSAND;
                let mut before = marker - back;
                count = count.wrapping_sub(1);
                if before.lt(FpuF32::ZERO) {
                    before = FpuF32::ZERO;
                }
                ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
                    c, buf, path, 0, marker.0,
                )?;
                ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
                    c,
                    buf + 0x10,
                    path,
                    0,
                    before.0,
                )?;
                let rider = list_get(c, ai, RiderList::Roster, j);
                crate::rider_main_state::call_rider_set_sub_state(c, rider, 0)?;
                let rider = list_get(c, ai, RiderList::Roster, j);
                crate::rider_main_state::call_rider_set_main_state(c, rider, 0)?;
                let rider = list_get(c, ai, RiderList::Roster, j);
                let penalty = count.wrapping_mul(PENALTY_STEP).wrapping_add(PENALTY_STEP);
                with_rider(c, rider, |r| r.penalty_ticks = penalty as i32);
                place_direction(c, buf, ai, j);
                c.f[12] = 0;
                let rider = list_get(c, ai, RiderList::Roster, j);
                j += 1;
                crate::rider_23::call_rider_place(
                    c,
                    rider,
                    buf + 0x10,
                    buf + 0x20,
                    PLACE_FLAGS,
                    c.f[12],
                )?;
                if (j as i32) >= list_count(c, ai, RiderList::Roster) {
                    return Ok(());
                }
            }
        }
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_create_mission_rider(c: &mut Cpu) {
    adapt(c, e_ai_create_mission_rider)
}

fn e_ai_create_mission_rider(c: &mut Cpu, a: &Args) -> Done {
    ai_create_mission_rider(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_create_actor_riders(c: &mut Cpu) {
    adapt(c, e_ai_create_actor_riders)
}

fn e_ai_create_actor_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_create_actor_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_load_track_paths(c: &mut Cpu) {
    adapt(c, e_ai_load_track_paths)
}

fn e_ai_load_track_paths(c: &mut Cpu, a: &Args) -> Done {
    ai_load_track_paths(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_place_riders_at_path_start(c: &mut Cpu) {
    adapt(c, e_ai_place_riders_at_path_start)
}

fn e_ai_place_riders_at_path_start(c: &mut Cpu, a: &Args) -> Done {
    ai_place_riders_at_path_start(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_place_riders_staggered(c: &mut Cpu) {
    adapt(c, e_ai_place_riders_staggered)
}

fn e_ai_place_riders_staggered(c: &mut Cpu, a: &Args) -> Done {
    ai_place_riders_staggered(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AI_CreateActorRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_create_actor_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00129ff8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_create_actor_riders)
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
        let r = ai_create_actor_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_CreateMissionRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_create_mission_rider(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00129c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_create_mission_rider)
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
        let r = ai_create_mission_rider(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_9c00,
        a_ai_create_mission_rider,
        "AI_CreateMissionRider",
    ),
    (
        0x0012_9ff8,
        a_ai_create_actor_riders,
        "AI_CreateActorRiders",
    ),
    (0x0012_a2b0, a_ai_load_track_paths, "AI_LoadTrackPaths"),
    (
        0x0012_a560,
        a_ai_place_riders_at_path_start,
        "AI_PlaceRidersAtPathStart",
    ),
    (
        0x0012_a768,
        a_ai_place_riders_staggered,
        "AI_PlaceRidersStaggered",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, hold_live, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::race::rider_owner::PlayerFields;
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6190;
    const MAGIC: u32 = 0x5e07_0019;
    /// The call counters (the shared one for the scripted answers, one per special fake), the
    /// scripts (integer answers, marker distances, the points the path fake writes).
    const COUNTER: u32 = DATA + 0x10000;
    const CNT_ALLOC: u32 = DATA + 0x10004;
    const CNT_ACTOR: u32 = DATA + 0x10008;
    const CNT_MARKER: u32 = DATA + 0x1000c;
    const CNT_POINT: u32 = DATA + 0x10010;
    const CNT_PLACE: u32 = DATA + 0x10014;
    const SCRIPT: u32 = DATA + 0x10040;
    const MARKERS: u32 = DATA + 0x10100;
    const POINTS: u32 = DATA + 0x10200;
    const PLACED: u32 = DATA + 0x10300;
    /// Fixture data.
    const AI: u32 = DATA + 0x11000;
    const RIDERS: u32 = DATA + 0x12000;
    const RIDER_STRIDE: u32 = 0x1000;
    const ACTORS: u32 = DATA + 0x16000;
    const ACTOR_STRIDE: u32 = 0x100;
    const ALLOCS: u32 = DATA + 0x20000;
    const ALLOC_STRIDE: u32 = 0x2000;
    const MODULE: u32 = DATA + 0x30000;
    const WORLD: u32 = DATA + 0x30400;
    const SETUP: u32 = DATA + 0x30500;
    const BE: u32 = DATA + 0x30600;
    const RM: u32 = DATA + 0x35000;
    const IFACE: u32 = DATA + 0x35100;
    const VT_IFACE: u32 = DATA + 0x35300;
    const CHARS: u32 = DATA + 0x35400;
    /// A guest function with an override slot, used as the vtable method.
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

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn next(c: &mut Cpu, cell: u32) -> u32 {
        let n = c.bus.read32(cell);
        c.bus.write32(cell, n + 1);
        n
    }

    /// Every faked callee without a special result answers the next word of the script.
    fn scripted(c: &mut Cpu) {
        let n = next(c, COUNTER);
        let v = c.bus.read32(SCRIPT + 4 * (n % 16));
        answer(c, v)
    }

    /// The allocator answers blocks of the pool.
    fn alloc(c: &mut Cpu) {
        let n = next(c, CNT_ALLOC);
        answer(c, ALLOCS + ALLOC_STRIDE * (n % 8))
    }

    fn get_instance(c: &mut Cpu) {
        answer(c, BE)
    }

    /// `BELibrary_GetInterface(be, kind)`: kinds 0 and 1 are the two interface objects (with
    /// vtables), 3 the character interface, any other an object nobody dereferences.
    fn get_interface(c: &mut Cpu) {
        let kind = c.g[A1][0] as u32;
        let v = match kind {
            0 => RM,
            1 => IFACE,
            3 => CHARS,
            _ => WORLD,
        };
        answer(c, v)
    }

    /// `ComputerActorRider_ctor` answers the next actor of the pool (its rider at `+0x18`).
    fn actor_ctor(c: &mut Cpu) {
        let n = next(c, CNT_ACTOR);
        answer(c, ACTORS + ACTOR_STRIDE * (n % 6))
    }

    /// `Path_GetFirstEventType1Start` answers the next marker distance in `f0` (and a word in
    /// `v0`).
    fn marker(c: &mut Cpu) {
        let n = next(c, CNT_MARKER);
        c.f[0] = c.bus.read32(MARKERS + 4 * (n % 16));
        scripted(c)
    }

    /// `Path_GetPointAtDistance(out, ..)` writes the next point (four words) to `out`.
    fn point(c: &mut Cpu) {
        let n = next(c, CNT_POINT);
        let out = c.g[A0][0] as u32;
        for k in 0..4 {
            let v = c.bus.read32(POINTS + 4 * ((4 * n + k) % 64));
            c.bus.write32(out + 4 * k, v);
        }
        scripted(c)
    }

    /// `Rider_Place(rider, at, direction, ..)`: record the direction it is given.
    fn place(c: &mut Cpu) {
        let n = next(c, CNT_PLACE);
        let direction = c.g[A2][0] as u32;
        for k in 0..4 {
            let v = c.bus.read32(direction + 4 * k);
            c.bus.write32(PLACED + 4 * ((4 * n + k) % 64), v);
        }
        scripted(c)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    $body(c)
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
        fake_alloc alloc s10 OVERRIDE_00317D70 f_00317d70__generated;
        fake_color_scale scripted s10 OVERRIDE_0030DBA0 f_0030dba0__generated;
        fake_rider_ctor scripted s00 OVERRIDE_0011B698 f_0011b698__generated;
        fake_player_ctor scripted s00 OVERRIDE_00125C70 f_00125c70__generated;
        fake_actor_ctor actor_ctor s00 OVERRIDE_00108C80 f_00108c80__generated;
        fake_focus_box scripted s00 OVERRIDE_0011BB40 f_0011bb40__generated;
        fake_metrix scripted s00 OVERRIDE_0011BB98 f_0011bb98__generated;
        fake_rider_load scripted s00 OVERRIDE_0011C230 f_0011c230__generated;
        fake_init_paths scripted s00 OVERRIDE_00112180 f_00112180__generated;
        fake_sub_state scripted s00 OVERRIDE_0011FEC8 f_0011fec8__generated;
        fake_main_state scripted s00 OVERRIDE_0011FE78 f_0011fe78__generated;
        fake_place place s00 OVERRIDE_0011D660 f_0011d660__generated;
        fake_be_instance get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated;
        fake_be_interface get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated;
        fake_rider_slot scripted s01 OVERRIDE_00144D70 f_00144d70__generated;
        fake_set_pad scripted s01 OVERRIDE_00147220 f_00147220__generated;
        fake_set_character scripted s01 OVERRIDE_00147338 f_00147338__generated;
        fake_set_alt scripted s01 OVERRIDE_001473D0 f_001473d0__generated;
        fake_set_all_attribs scripted s01 OVERRIDE_00148AA8 f_00148aa8__generated;
        fake_path_free scripted s07 OVERRIDE_0026AF00 f_0026af00__generated;
        fake_path_load scripted s07 OVERRIDE_0026ADA8 f_0026ada8__generated;
        fake_get_path scripted s07 OVERRIDE_0026AF70 f_0026af70__generated;
        fake_marker marker s07 OVERRIDE_0026A138 f_0026a138__generated;
        fake_point point s07 OVERRIDE_0026AB20 f_0026ab20__generated;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with the scripts, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0019 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                script(c, &mut r);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The scripts: the integer answers (about a third zero, the rest small values and words
    /// with a sign bit), the marker distances (-1.0 often, so the path loops skip, and values
    /// above and below 1000), and the points (lanes that make direction lengths above and below
    /// 1.0, zero, huge and denormal).
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 3 == 0 {
                0
            } else {
                pick(r, &[1, 2, 3, 0x15, 0xffff_ffff, 0x8000_0000, 1, 2, 3])
            };
            put32(c, SCRIPT + 4 * i, v);
        }
        for i in 0..16 {
            let v = pick(
                r,
                &[
                    0xbf80_0000,
                    0xbf80_0000,
                    0x437a_0000,
                    0x44bb_8000,
                    0x459c_4000,
                    0x0000_0000,
                    0x3f80_0000,
                    0x447a_0000,
                    0x4479_0000,
                    0x8000_0000,
                ],
            );
            put32(c, MARKERS + 4 * i, v);
        }
        for i in 0..64 {
            let v = pick(
                r,
                &[
                    0x0000_0000,
                    0x3f80_0000,
                    0x4040_0000,
                    0xc0a0_0000,
                    0x3e80_0000,
                    0x42c8_0000,
                    0x3f00_0000,
                    0x0000_0001,
                    0x7f7f_ffff,
                    0x4479_0000,
                ],
            );
            put32(c, POINTS + 4 * i, v);
        }
    }

    /// The AI object with its rider slots (three live riders, random contents including the facing
    /// quadword), the first free slot count and the path count.
    fn riders_world(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        fill(c, r, AI, 0x100);
        put32(c, AI + AI_FIRST_FREE, seed % 4);
        for j in 0..3u32 {
            let rider = RIDERS + RIDER_STRIDE * j;
            fill(c, r, rider, 0x520);
            put32(c, AI + AI_RIDERS + 4 * j, rider);
            hold_live::<Rider>(c, rider);
        }
        put32(c, PATH_COUNT, (seed / 4) % 4);
        AI
    }

    macro_rules! boundary_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident, |$c:ident, $r:ident, $seed:ident| $fix:expr) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|$c, $r| {
                    let $seed = $r.next_u32();
                    $fix
                });
            }
        };
    }

    // --- AI_CreateMissionRider. ----------------------------------------------------------------

    // Branches: a loaded mission rider (count above 0: nothing happens), none (0);
    // count; the first free slot 0 to 3. The allocator
    // answers blocks of the pool (never null).
    boundary_test!(
        ai_create_mission_rider_boundary,
        0x0012_9c00,
        f_00129c00__generated,
        a_ai_create_mission_rider,
        |c, r, seed| {
            fill(c, r, AI, 0x100);
            let loaded = pick(r, &[0, 1, 0, 0, 2, 0]);
            put32(c, AI + AI_MISSION_COUNT, loaded);
            put32(c, AI + AI_FIRST_FREE, seed % 4);
            for k in 0..8 {
                let a = ALLOCS + ALLOC_STRIDE * k;
                fill(c, r, a, 0x1950);
                put32(c, a + PLAYER_RIDER, RIDERS);
            }
            put32(c, GAME_GP.wrapping_sub(0x848), MODULE);
            fill(c, r, MODULE, 0x100);
            put32(c, MODULE + APP_GAME_MODULE, WORLD);
            fill(c, r, WORLD, 0x80);
            put32(c, WORLD + GAME_PLAYBACK_MAN, SETUP);
            fill(c, r, SETUP, 0x100);
            fill(c, r, RIDERS, 0x520);
            // The rider the links lead to lies in the allocated player.
            for k in 0..8 {
                let player = ALLOCS + ALLOC_STRIDE * k;
                hold_live::<PlayerFields>(c, player + OWN_FIELDS);
                hold_live::<Rider>(c, player + MISSION_RIDER_AT);
            }
            // Half the seeds: the 31 virtual-base words of every allocated player are live typed
            // words (stale in the block), so the links go into them and the rider reads come out.
            if r.next_u32() % 2 == 0 {
                for k in 0..8 {
                    let player = ALLOCS + ALLOC_STRIDE * k;
                    for off in MISSION_BASE_LINKS {
                        adopt_stale::<VbPtr>(c, player + off);
                    }
                }
            }
            args(c, &[AI]);
        }
    );

    // --- AI_CreateActorRiders. -----------------------------------------------------------------

    // Branches: nothing required (required at most the allocated count, including a negative
    // difference), one to four actors created from the first free slot (0 to 2), the character
    // ids read through the allocated count.
    boundary_test!(
        ai_create_actor_riders_boundary,
        0x0012_9ff8,
        f_00129ff8__generated,
        a_ai_create_actor_riders,
        |c, r, seed| {
            fill(c, r, AI, 0x100);
            let have = seed % 3;
            let need = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 4]);
            // The game has five actor slots: never create past them.
            let need = if need < 0x8000_0000 {
                need.min(5 - have)
            } else {
                need
            };
            put32(c, AI + AI_ACTOR_COUNT, have);
            put32(c, AI + AI_ACTORS_REQUIRED, have.wrapping_add(need));
            put32(c, AI + AI_FIRST_FREE, seed / 3 % 3);
            for k in 0..6 {
                let a = ACTORS + ACTOR_STRIDE * k;
                fill(c, r, a, 0x40);
                let rider = RIDERS + RIDER_STRIDE * (k % 3);
                fill(c, r, rider, 0x520);
                put32(c, a + PLAYER_RIDER, rider);
            }
            for k in 0..3 {
                hold_live::<Rider>(c, RIDERS + RIDER_STRIDE * k);
            }
            // Half the seeds per actor: its rider word is a live typed virtual-base pointer.
            for k in 0..6 {
                maybe_stale::<VbPtr>(c, r, ACTORS + ACTOR_STRIDE * k + PLAYER_RIDER);
            }
            fill(c, r, IFACE, 0x20);
            fill(c, r, VT_IFACE, 0x20);
            put32(c, IFACE + 0xc, VT_IFACE);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT_IFACE + 8, delta as u16);
            put32(c, VT_IFACE + 0xc, VMETH);
            args(c, &[AI]);
        }
    );

    // --- AI_LoadTrackPaths. --------------------------------------------------------------------

    // Branches: no riders (a count of 0 or negative: only the free and the load), one to
    // three riders; the file pointer is random.
    boundary_test!(
        ai_load_track_paths_boundary,
        0x0012_a2b0,
        f_0012a2b0__generated,
        a_ai_load_track_paths,
        |c, r, seed| {
            fill(c, r, AI, 0x100);
            let n = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 3]);
            put32(c, AI + AI_FIRST_FREE, n);
            for j in 0..3u32 {
                let v = RIDERS + RIDER_STRIDE * j;
                put32(c, AI + AI_RIDERS + 4 * j, v);
            }
            let _ = seed;
            let file = r.next_u32();
            args(c, &[AI, file]);
        }
    );

    // --- AI_PlaceRidersAtPathStart. ------------------------------------------------------------

    // Branches: no paths; paths whose marker is -1.0 (skipped to the next, or the end of the
    // list); the first path with a marker above and below 1000 (the clamp at 0) and a marker of
    // 0; no riders; `which` of -1 (all), 0, 1 and 5 (none); a direction longer than 1 (the
    // normalisation), shorter (the rider's own facing), zero and with huge lanes.
    boundary_test!(
        ai_place_riders_at_path_start_boundary,
        0x0012_a560,
        f_0012a560__generated,
        a_ai_place_riders_at_path_start,
        |c, r, seed| {
            let ai = riders_world(c, r, seed);
            let which = pick(r, &[0xffff_ffff, 0, 1, 5, 0xffff_ffff, 2]);
            args(c, &[ai, which]);
        }
    );

    // --- AI_PlaceRidersStaggered. --------------------------------------------------------------

    // Branches: as above, and the rider count `n` of 0 (leaves at once), 1 to 3, 5 and -1 (more
    // than the riders: ends with the riders; the offset runs into the clamp at 0 when it is
    // larger than the marker).
    boundary_test!(
        ai_place_riders_staggered_boundary,
        0x0012_a768,
        f_0012a768__generated,
        a_ai_place_riders_staggered,
        |c, r, seed| {
            let ai = riders_world(c, r, seed);
            let n = pick(r, &[0, 1, 2, 3, 5, 0xffff_ffff, 2, 3]);
            args(c, &[ai, n]);
        }
    );
}

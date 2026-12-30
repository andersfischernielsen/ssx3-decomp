//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-15`): the AI manager's constructor, the creation of the human and computer
//! riders, the player rider settings, the anim data sources, the wipeout state constructor and
//! the two wipeout sub-state animation switches.
//!
//! The AI manager, the player and rider objects stay in guest RAM where the register-level code
//! still reads them, through the named offsets below; the parts' `_vb$6cRider` words (a player's
//! `+0x18`, the wipeout sub-state's `+0x80`, the wipeout state's link `+0x40`) go through
//! `vbase`/`set_vbase` (typed once the handler adopts them), each read once per object. Calls into code that is still register
//! level (the best-effort interface getters, the constructors, the input sync, the animation
//! controller, the rider methods, the allocator, the EA file layer) are `gcall`/`gvcall`s by
//! address, so the call logs match the old bodies'.
//!
//! No floats are computed here: the two float stores of `AI_ApplyPlayerRiderSettings` (1.0 and
//! 0.5) are plain words, and the blend `-1.0` passed to `AnimController_PlayAnim` is put in `f12`
//! where the old bodies put it.
//!
//! The wipeout state constructor, when it runs as a base sub-object (`inChrg == 0`), copies two
//! vtables to its own stack frame and stores the frame addresses in the rider base (a gcc 2.9x
//! quirk; the pointers dangle after the return). The copies are lent guest memory
//! (`scratch::lend`, the old frame's 0x130 bytes), so the stored addresses are the old body's.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (the vtable copies above and the big-file mount's out-parameter are lent
//! guest memory), the stale argument registers the old bodies leave behind for callees that do not read
//! them, `HI`/`LO` left by the `mult`s that index the option block, and the empty loop that
//! "constructs" the six option entries of the AI state block.

use crate::abi::set_ret;
use crate::ai::{RiderList, list_get, list_set};
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_database;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::input::with_input;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, with_player_fields};
use ssx3_game_base::race::{Ai, FocusMan, GameModule, read_rider, with_metrix, with_rider};
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `InputSync_AddLocalPad(sync, input)`, `InputSync_AddRemotePad(sync, map)`.
const INPUT_SYNC_ADD_LOCAL_PAD: u32 = 0x0023_7140;
const INPUT_SYNC_ADD_REMOTE_PAD: u32 = 0x0023_7280;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp - 0x848`: the app (`+0x78` the owner of the best-effort interfaces, `+0x84` the game
/// module whose `input_sync` is read, `+0xb0` the table of input objects, `+0xb8` the table of
/// input maps); `gp - 0x850` the device table (`+0x2eec`, one word per pad).
const G_GAME: i32 = -0x848;
const G_DEVICES: i32 = -0x850;
/// `gp + 0xd08`: the table of anim data sources; `gp + 0xd8c`: the game anim map; `gp - 0x1ff0`:
/// the table of the source names.
const G_ANIM_TABLE: i32 = 0xd08;
const G_ANIM_MAP: i32 = 0xd8c;
const G_ANIM_NAMES: i32 = -0x1ff0;
/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;

const MODULE_OWNER: u32 = 0x78;
const MODULE_WORLD: u32 = 0x84;
const MODULE_INPUTS: u32 = 0xb0;
const MODULE_INPUT_MAPS: u32 = 0xb8;
#[cfg(test)]
const WORLD_INPUT_SYNC: u32 = 0x7c;
const DEVICE_TABLE: u32 = 0x2eec;

/// The option block (`D_005308B8`): entries of 12 bytes (`+0` the option bits, `+4` the base
/// score); the word at `+0x18` holds the global bits.
const OPTIONS: u32 = 0x0053_08b8;
const OPT_GLOBAL_BITS: u32 = 0x18;
const OPT_ENTRY_SIZE: u32 = 12;
const OPT_SCORE: u32 = 4;
/// The race setup: `D_00534B30` words (`+0` split-screen, `+4` the second rider flag, `+8` the
/// player order), the race's human rider count (`0x535bfc`) and the race's rider count
/// (`0x535c04`).
const SPLIT: u32 = 0x0053_4b30;
const SPLIT_SECOND: u32 = 0x4;
const SPLIT_ORDER: u32 = 0x8;
const RACE_HUMAN_COUNT: u32 = 0x0053_5bfc;
const RACE_RIDER_COUNT: u32 = 0x0053_5c04;

/// The AI manager (`cAI`) is the typed `Ai` (ready flag, rider slots, human player objects,
/// computer actors, next slot, first free computer slot, human and computer counts, focus man and
/// danger man); the constructor still sets its vtable words as raw guest words.
#[cfg(test)]
const AI_FIRST_FREE: u32 = 0x78;
#[cfg(test)]
const AI_COMPUTER_COUNT: u32 = 0x80;
const AI_VT_WORDS: [(u32, u32); 8] = [
    (0xb0, 0x0045_85a0),
    (0xb4, 0x0045_8550),
    (0xac, 0x0045_85c8),
    (0xbc, 0x0045_8578),
    (0xcc, 0x0045_8488),
    (0xc0, 0x0045_8528),
    (0xc4, 0x0045_8500),
    (0xc8, 0x0045_84d8),
];

/// A player object (and a computer actor): its rider handler's `_vb$6cRider` word at `+0x18`
/// (the ground motion's, `OBJ_VBASE`), read once per object with `vbase`.
const PLAYER_RIDER: u32 = 0x18;

/// A wipeout sub-state: its `_vb$6cRider` word (`+0x80`), read once per call with `vbase`.
const WIPEOUT_RIDER: u32 = 0x80;

/// The wipeout state: the rider base link (`+0x40`, the wipeout motion's `_vb$6cRider` word:
/// `set_vbase`/`vbase`), the cleared word (`+0x44`) and the rider
/// base sub-object (`+0x70`); the rider base's three vtable words (`+0x6e8`, `+0x6d0`,
/// `+0x6c0`) and the class' own vtables (the script object's 0x48 bytes, the rider's 0xb0).
const WS_RIDER_LINK: u32 = 0x40;
const WS_CLEARED: u32 = 0x44;
const WS_RIDER_AT: u32 = 0x70;
const RB_VT_SCRIPT: u32 = 0x6e8;
const RB_VT_SCRIPT_RIDER: u32 = 0x6d0;
const RB_VT_RIDER: u32 = 0x6c0;
const VT_SCRIPT: u32 = 0x0045_97b0;
const VT_SCRIPT_RIDER: u32 = 0x0045_9b90;
const VT_RIDER: u32 = 0x0045_97f8;
const VT_SCRIPT_BYTES: u32 = 0x48;
const VT_RIDER_BYTES: u32 = 0xb0;
const VT_DELTA: u32 = 0x8;
const WS_RIDER_VT_COPY: u32 = 0x50;
/// The two vtable copies (the script object's at 0, the rider's at `WS_RIDER_VT_COPY`), lent as
/// large as the old frame (0x130): the rider keeps their addresses, so they sit where the old
/// frame put them.
const WS_VT_COPIES: u32 = 0x130;

const BLEND_MINUS_ONE: u32 = 0xbf80_0000;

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

/// The address of option entry `i`.
fn option_entry(i: u32) -> u32 {
    OPTIONS.wrapping_add(i.wrapping_mul(OPT_ENTRY_SIZE))
}

/// Copy `bytes` bytes (a multiple of 4) from `src` to `dst`.
fn copy_words(c: &mut Cpu, dst: u32, src: u32, bytes: u32) {
    let mut o = 0;
    while o < bytes {
        let v = rd32(c, src.wrapping_add(o));
        wr32(c, dst.wrapping_add(o), v);
        o += 4;
    }
}

// --- The AI manager. ---------------------------------------------------------------------------

/// `AI* AI_ctor(AI *self)` (0x1286a0): the vtable words, the state block (0x8e0 bytes, `+0xd0..`
/// set to -1, 1, 0) and the danger man (0xb60 bytes); `self + 0x74` cleared; returns `self`.
pub fn ai_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    for (off, word) in AI_VT_WORDS {
        wr32(c, this.wrapping_add(off), word);
    }
    let state = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x8e0, 0x0045_7f00, 0, 0)?;
    // The focus is a typed object from here on.
    let f = c.object::<FocusMan>(state);
    {
        f.num_boxes = 0;
        f.last_update_tick = -1;
        f.is_even = 1;
        f.num_focus_instances = 0;
    }
    c.object::<Ai>(this).focus_man = state;
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0xb60, 0x0045_7f10, 0, 0)?;
    let danger = crate::dangerman::call_danger_man_ctor(c, mem, this)?;
    let a = c.object::<Ai>(this);
    a.danger_man = danger;
    a.race_rank_type = 0;
    Ok(this)
}

/// `void AI_LoadAnimDataSources(void)` (0x12b280): mount the anim big file, create the one anim
/// data source (named by the first entry of the name table), store it in the anim table and
/// register it in the game anim map (as bank 0), run the post hook and unmount.
pub fn ai_load_anim_data_sources(c: &mut Cpu) -> R<()> {
    // The mount's out-parameter (the archive handle) is lent; it is read right after the mount.
    let handle = ssx3_game_base::scratch::lend(c, 4, |c, out| -> R<u32> {
        ssx3_game_sys::eafile::call_adapt_mount_big(c, 0x0045_7f58, 0, 100, out)?;
        Ok(rd32(c, out))
    })?;
    // The loop runs once: bank 0.
    // `gp - 0x1ff0` is the name table itself (its first word is the name).
    let name = gp_word(c, G_ANIM_NAMES);
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x18, 0x0045_7f70, 0, 0)?;
    let bank = ssx3_game_animation::animmodel::call_adf_ctor(c, mem, name)?;
    let table = gp_word(c, G_ANIM_TABLE);
    let map = gp_word(c, G_ANIM_MAP);
    with_database(c, table, |d| d.data_sources[0] = bank);
    ssx3_game_animation::mdfarchive::call_register_bank(c, map, 0, bank)?;
    let _map = gp_word(c, G_ANIM_MAP);
    ssx3_game_animation::gameanimmap::call_empty_hook(c)?;
    ssx3_game_sys::eafile::call_adapt_unmount_big(c, handle, 100)?;
    Ok(())
}

/// Give the player at `player` its input and its pad.
fn set_input(c: &mut Cpu, player: u32, input: u32, pad: u32) {
    with_player_fields(c, player.wrapping_add(OWN_FIELDS), |p| {
        p.input = input;
        p.pad = pad;
    });
}

/// `void AI_CreatePlayers(AI *ai)` (0x1298e0): create the human riders of the race setup: for
/// each, its pad, a `Player` (0x1950 bytes) and its rider in the AI's slots (index and
/// controller set), the input from the module (a local pad, a remote pad, or the plain input
/// with its map), the focus box and metrics, the settings, the load, and the race slot. The
/// split-screen setup then tags the two players' controllers (0 and -2, in the order of the
/// setup), and the best-effort interface is told to update.
pub fn ai_create_players(c: &mut Cpu, ai: u32) -> R<()> {
    list_set(c, ai, RiderList::Players, 1, 0);
    list_set(c, ai, RiderList::Players, 0, 0);
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let rm = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
    let module = gp_word(c, G_GAME);
    let _owner = rd32(c, module.wrapping_add(MODULE_OWNER));
    ssx3_game_be::library::call_be_library_get_interface(c, 7)?;
    let humans = rd32(c, RACE_HUMAN_COUNT) as i32;
    let mut i = 0u32;
    if humans > 0 {
        loop {
            let ch = ssx3_game_be::player_queries::call_pad_index(c, i)?;
            let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                0x1950,
                0x004a_1108,
                0x8000_0000,
                0,
            )?;
            let player = crate::rider_25::call_player_ctor(c, mem, 1)?;
            // The player's rider; a null player reads the word at `0 + 0x18` later, as the old
            // body does.
            let player_rider = vbase(c, player.wrapping_add(PLAYER_RIDER));
            let rider = if player == 0 { 0 } else { player_rider };
            list_set(c, ai, RiderList::Roster, i, rider);
            with_rider(c, rider, |x| x.ai_index = i as i32);
            let rider = list_get(c, ai, RiderList::Roster, i);
            with_rider(c, rider, |x| x.view_index = i as i32);
            let map_index =
                ssx3_game_be::beintplayer::call_be_new_player_int_get_control_map(c, i)?;
            if rd32(c, SPLIT) != 0 {
                // Split-screen setup: the local pad of one player, the remote pad of the other.
                let local = if rd32(c, SPLIT + SPLIT_ORDER) != 0 {
                    i != 1
                } else {
                    i != 0
                };
                if local {
                    let module = gp_word(c, G_GAME);
                    let inputs = module.wrapping_add(MODULE_INPUTS).wrapping_add(ch << 2);
                    let map = rd32(
                        c,
                        module
                            .wrapping_add(map_index << 2)
                            .wrapping_add(MODULE_INPUT_MAPS),
                    );
                    let input = rd32(c, inputs);
                    with_input(c, input, |i| i.map = map);
                    let world = rd32(c, module.wrapping_add(MODULE_WORLD));
                    let input = rd32(c, inputs);
                    let sync = c.read_object::<GameModule, _>(world, |g| g.input_sync);
                    let sink = gcall(c, INPUT_SYNC_ADD_LOCAL_PAD, [sync, input])?;
                    let devices = gp_word(c, G_DEVICES);
                    let pad = rd32(c, devices.wrapping_add(ch << 2).wrapping_add(DEVICE_TABLE));
                    set_input(c, player, sink, pad);
                } else {
                    with_rider(c, player_rider, |x| x.is_local = 0);
                    let module = gp_word(c, G_GAME);
                    let map = rd32(
                        c,
                        module
                            .wrapping_add(map_index << 2)
                            .wrapping_add(MODULE_INPUT_MAPS),
                    );
                    let world = rd32(c, module.wrapping_add(MODULE_WORLD));
                    let sync = c.read_object::<GameModule, _>(world, |g| g.input_sync);
                    let sink = gcall(c, INPUT_SYNC_ADD_REMOTE_PAD, [sync, map])?;
                    set_input(c, player, sink, 0);
                }
            } else {
                // The plain input: its map, the input itself and the pad.
                let module = gp_word(c, G_GAME);
                let inputs = module.wrapping_add(MODULE_INPUTS).wrapping_add(ch << 2);
                let devices = gp_word(c, G_DEVICES);
                let map = rd32(
                    c,
                    module
                        .wrapping_add(map_index << 2)
                        .wrapping_add(MODULE_INPUT_MAPS),
                );
                let input = rd32(c, inputs);
                with_input(c, input, |i| i.map = map);
                let input = rd32(c, inputs);
                let pad = rd32(c, devices.wrapping_add(ch << 2).wrapping_add(DEVICE_TABLE));
                set_input(c, player, input, pad);
                let rider = list_get(c, ai, RiderList::Roster, i);
                with_rider(c, rider, |x| x.view_index = i as i32);
            }
            crate::rider_5::call_rider_create_focus_box(c, player_rider)?;
            crate::rider_25::call_rider_create_rider_metrix(c, player_rider)?;
            call_ai_apply_player_rider_settings(c, ai, player, i)?;
            with_rider(c, player_rider, |x| x.boost_power_bar = 0.0);
            let rider = list_get(c, ai, RiderList::Roster, i);
            crate::rider_25::call_rider_load(c, rider, 0)?;
            ssx3_game_be::beintnewrace::call_be_new_race_int_set_rider_slot(c, i, i)?;
            list_set(c, ai, RiderList::Players, i, player);
            i += 1;
            if (i as i32) >= humans {
                break;
            }
        }
    }
    if rd32(c, SPLIT) != 0 {
        // The two players' controllers: (0, -2) when the setup's order word is set, else
        // (-2, 0).
        let (first, second) = if rd32(c, SPLIT + SPLIT_ORDER) != 0 {
            (0, -2)
        } else {
            (-2, 0)
        };
        let player = list_get(c, ai, RiderList::Players, 0);
        let rider = vbase(c, player.wrapping_add(PLAYER_RIDER));
        with_rider(c, rider, |x| x.view_index = first);
        let player = list_get(c, ai, RiderList::Players, 1);
        let rider = vbase(c, player.wrapping_add(PLAYER_RIDER));
        with_rider(c, rider, |x| x.view_index = second);
    }
    gvcall(c, rm, 0xc, 1, &[rm])?;
    let a = c.object::<Ai>(ai);
    a.players_allocated = i as i32;
    a.riders_allocated = i as i32;
    Ok(())
}

/// `void AI_CreateComputerRiders(AI *ai)` (0x129e20): create the computer riders up to the race's
/// rider count: for each missing one (from the first free slot) take its character, build a
/// `ComputerActorRider` (0x1a90 bytes) and put its rider in the slot with its index and
/// controller -1, move the character and pad to the interface, create its metrics, set its
/// attributes and difficulty, apply the AI rules, assign the race slot and record the actor.
/// Finally both interfaces update, the first free slot moves on and the ready flag is set.
pub fn ai_create_computer_riders(c: &mut Cpu, ai: u32) -> R<()> {
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let rm = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
    let have = c.read_object::<Ai, _>(ai, |a| a.computers_allocated) as u32;
    let want = rd32(c, RACE_RIDER_COUNT);
    let mut left = want.wrapping_sub(have) as i32;
    let mut idx = c.read_object::<Ai, _>(ai, |a| a.riders_allocated) as u32;
    if left > 0 {
        // The roster slot index advances with `idx` (one slot per rider created).
        let mut slot = idx;
        loop {
            let character = ssx3_game_be::player_queries::call_character(c, idx)?;
            let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                0x1a90,
                0x0045_7f30,
                0x8000_0000,
                0,
            )?;
            let actor = crate::computer_8::call_computer_actor_rider_ctor(c, mem, 1, 0)?;
            // The actor's rider; a null actor reads the word at `0 + 0x18` later, as the old
            // body does.
            let actor_rider = vbase(c, actor.wrapping_add(PLAYER_RIDER));
            let rider = if actor == 0 { 0 } else { actor_rider };
            list_set(c, ai, RiderList::Roster, slot, rider);
            with_rider(c, rider, |x| x.ai_index = idx as i32);
            left -= 1;
            ssx3_game_be::beintplayer::call_be_new_player_int_set_pad_index(c, idx, 0xffff_ffff)?;
            ssx3_game_be::beintplayer::call_be_new_player_int_set_character(c, idx, character)?;
            gvcall(c, iface, 0xc, 1, &[])?;
            let rider = list_get(c, ai, RiderList::Roster, slot);
            slot = slot.wrapping_add(1);
            with_rider(c, rider, |x| x.view_index = -1);
            crate::rider_25::call_rider_create_rider_metrix(c, actor_rider)?;
            crate::computer_10::call_computer_actor_rider_set_attribs_for_peak(c, actor)?;
            crate::computer_10::call_computer_actor_rider_init_difficulty(c, actor)?;
            crate::ai_2::call_ai_apply_computer_rider_settings(c, ai, actor)?;
            ssx3_game_be::beintnewrace::call_be_new_race_int_set_rider_slot(c, idx, idx)?;
            idx = idx.wrapping_add(1);
            let n = c.read_object::<Ai, _>(ai, |a| a.computers_allocated) as u32;
            list_set(c, ai, RiderList::Computers, n, actor);
            let a = c.object::<Ai>(ai);
            a.computers_allocated = a.computers_allocated.wrapping_add(1);
            if left == 0 {
                break;
            }
        }
    }
    gvcall(c, rm, 0xc, 1, &[])?;
    gvcall(c, iface, 0xc, 1, &[])?;
    let a = c.object::<Ai>(ai);
    a.riders_allocated = idx as i32;
    a.ready_to_race = 1;
    Ok(())
}

/// `void AI_ApplyPlayerRiderSettings(AI *ai, Player *obj, int i)` (0x12b498): the boost setting
/// from the option bits (global bit 3: 3; else global bit 0: 0; else the player's bit 5: 2; else 1)
/// and the boost meter reset, then the player's own bits: the full meter (3), the boost mode
/// (global bit 4), the boost enable (the player's bit 4: off; else global bit 1: on), the flag
/// word (bit 0), the handicap, the second flag word (split-screen: 8 when the second flag is
/// set; else the player's bit 1: 1) and the metrics (bit 2: scale 0.5, the base score last).
pub fn ai_apply_player_rider_settings(c: &mut Cpu, _ai: u32, obj: u32, i: u32) -> R<()> {
    let entry = option_entry(i);
    let global = rd32(c, OPTIONS + OPT_GLOBAL_BITS);
    let mut setting = 1u32;
    if (global as i32 >> 3) & 1 != 0 {
        setting = 3;
    } else if global & 1 != 0 {
        setting = 0;
    } else if (rd32(c, entry) >> 5) & 1 != 0 {
        setting = 2;
    }
    let rider = vbase(c, obj.wrapping_add(PLAYER_RIDER));
    with_rider(c, rider, |x| x.boost_mode = setting as i32);
    crate::rider_accessors::call_reset_boost_meter(c, rider)?;
    if (rd32(c, entry) >> 3) & 1 != 0 {
        with_rider(c, rider, |x| x.boost_meter_start = 1.0);
    }
    if (rd32(c, OPTIONS + OPT_GLOBAL_BITS) as i32 >> 4) & 1 != 0 {
        with_rider(c, rider, |x| x.boost_source_mask = 2);
    }
    if (rd32(c, entry) >> 4) & 1 != 0 {
        crate::rider_12::call_rider_set_boost_enabled(c, rider, 0)?;
    } else if (rd32(c, OPTIONS + OPT_GLOBAL_BITS) as i32 >> 1) & 1 != 0 {
        crate::rider_12::call_rider_set_boost_enabled(c, rider, 1)?;
    }
    if rd32(c, entry) & 1 != 0 {
        with_rider(c, rider, |x| x.wipeout_recovery_mode = 2);
    }
    let handicap = ssx3_game_be::beintoption::call_be_option_int_get_player_handicap(c, i)?;
    with_rider(c, rider, |x| x.start_handicap = handicap as i32);
    let module = gp_word(c, G_GAME);
    let _owner = rd32(c, module.wrapping_add(MODULE_OWNER));
    ssx3_game_be::library::call_be_library_get_interface(c, 7)?;
    if rd32(c, SPLIT) != 0 {
        if rd32(c, SPLIT + SPLIT_SECOND) != 0 {
            with_rider(c, rider, |x| x.stats_index = 8);
        }
    } else if (rd32(c, entry) >> 1) & 1 != 0 {
        with_rider(c, rider, |x| x.stats_index = 1);
    }
    let metrix = read_rider(c, rider, |x| x.metrix);
    if (rd32(c, entry) >> 2) & 1 != 0 {
        with_metrix(c, metrix, |m| {
            m.points_multiplier = f32::from_bits(0x3f00_0000)
        });
    }
    let score = rd32(c, entry.wrapping_add(OPT_SCORE));
    crate::ridermetrix::call_set_base_score(c, metrix, score)?;
    Ok(())
}

// --- The wipeout state and sub-states. ---------------------------------------------------------

/// `RiderWipeoutState* RiderWipeoutState_ctor(this, bool inChrg)` (0x136980,
/// `cWipeoutMotion::cWipeoutMotion`): the rider base (`this + 0x70`, linked at `this + 0x40`)
/// when `inChrg`, its three vtable words, and, as a base sub-object, the copies of the script
/// object's vtable (0x48 bytes at the frame) and the rider's (0xb0 bytes at the frame `+ 0x50`)
/// with their `this` deltas moved by the sub-object offset; `this + 0x44` cleared; returns `this`.
pub fn rider_wipeout_state_ctor(c: &mut Cpu, this: u32, in_chrg: u32) -> R<u32> {
    let link = this.wrapping_add(WS_RIDER_LINK);
    if in_chrg != 0 {
        let base = this.wrapping_add(WS_RIDER_AT);
        set_vbase(c, link, base);
        crate::rider_24::call_rider_ctor(c, base)?;
    }
    let rider = vbase(c, link);
    wr32(c, rider.wrapping_add(RB_VT_SCRIPT), VT_SCRIPT);
    wr32(c, rider.wrapping_add(RB_VT_SCRIPT_RIDER), VT_SCRIPT_RIDER);
    wr32(c, rider.wrapping_add(RB_VT_RIDER), VT_RIDER);
    if in_chrg == 0 {
        // The vtable copies the rider base points into are guest memory (lent, as the old body
        // kept them in its frame; the pointers outlive the call as they did).
        ssx3_game_base::scratch::lend(c, WS_VT_COPIES, |c, frame| {
            // The script object's vtable to the copy; the rider base points at it.
            copy_words(c, frame, VT_SCRIPT, VT_SCRIPT_BYTES);
            wr32(c, rider.wrapping_add(RB_VT_SCRIPT), frame);
            // The sub-object delta: this - (rider base - 0x70).
            let delta = this.wrapping_sub(rider.wrapping_sub(WS_RIDER_AT));
            let half = c.lhu(VT_SCRIPT.wrapping_add(VT_DELTA)) as u32;
            c.sh(
                frame.wrapping_add(VT_DELTA),
                half.wrapping_add(delta) as u64,
            );
            // The rider's vtable to the copy + 0x50, its delta moved the same way.
            let copy = frame.wrapping_add(WS_RIDER_VT_COPY);
            copy_words(c, copy, VT_RIDER, VT_RIDER_BYTES);
            let half = c.lhu(VT_RIDER.wrapping_add(VT_DELTA)) as u32;
            c.sh(copy.wrapping_add(VT_DELTA), half.wrapping_add(delta) as u64);
            wr32(c, rider.wrapping_add(RB_VT_RIDER), copy);
        });
    }
    wr32(c, this.wrapping_add(WS_CLEARED), 0);
    Ok(this)
}

/// `void RiderWipeoutSub_SwitchToAnimSetB(sub)` (0x12dcb0): the wipeout animation currently on
/// layer 2 moves to its second set: ids 0x16a..=0x173 to 0x175..=0x17e, 0x180..=0x183 to
/// 0x17b..=0x17e, the rest of the 26 stay; a rider with the wipeout flag (`+0x150`) equal to 1
/// always gets 0x17f. A changed animation is played with blend -1.0 and the speed is updated.
pub fn rider_wipeout_sub_switch_to_anim_set_b(c: &mut Cpu, sub: u32) -> R<()> {
    let rider = vbase(c, sub.wrapping_add(WIPEOUT_RIDER));
    let ctrl = read_rider(c, rider, |x| x.rider_anim);
    let current = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, ctrl, 2)?;
    let target = if read_rider(c, rider, |x| x.use_root_pose_override) == 1 {
        0x17f
    } else {
        let idx = current.wrapping_sub(0x16a);
        match idx {
            0..=9 => 0x175 + idx,
            22..=25 => 0x17b + (idx - 22),
            _ => current,
        }
    };
    if target != current {
        let ctrl = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            ctrl,
            target,
            0,
            BLEND_MINUS_ONE,
        )?;
        crate::ai_10::call_rider_wipeout_sub_update_anim_speed(c, sub)?;
    }
    Ok(())
}

/// `void RiderWipeoutSub_PlayFinalAnim(sub)` (0x12e468): the wipeout animation on layer 2, when
/// it is one of 0x17b..=0x17f, is replaced by the matching final one (0x180..=0x184), played with
/// blend -1.0.
pub fn rider_wipeout_sub_play_final_anim(c: &mut Cpu, sub: u32) -> R<()> {
    let rider = vbase(c, sub.wrapping_add(WIPEOUT_RIDER));
    let ctrl = read_rider(c, rider, |x| x.rider_anim);
    let current = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, ctrl, 2)?;
    let idx = current.wrapping_sub(0x17b);
    if idx < 5 {
        let ctrl = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            ctrl,
            0x180 + idx,
            0,
            BLEND_MINUS_ONE,
        )?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_ctor(c: &mut Cpu) {
    adapt(c, e_ai_ctor)
}

fn e_ai_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_ctor(c, a.w(0))?))
}

fn a_ai_create_players(c: &mut Cpu) {
    adapt(c, e_ai_create_players)
}

fn e_ai_create_players(c: &mut Cpu, a: &Args) -> Done {
    ai_create_players(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_create_computer_riders(c: &mut Cpu) {
    adapt(c, e_ai_create_computer_riders)
}

fn e_ai_create_computer_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_create_computer_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_apply_player_rider_settings(c: &mut Cpu) {
    adapt(c, e_ai_apply_player_rider_settings)
}

fn e_ai_apply_player_rider_settings(c: &mut Cpu, a: &Args) -> Done {
    ai_apply_player_rider_settings(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_state_ctor(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_state_ctor)
}

fn e_rider_wipeout_state_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_wipeout_state_ctor(c, a.w(0), a.w(1))?))
}

fn a_rider_wipeout_sub_switch_to_anim_set_b(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_switch_to_anim_set_b)
}

fn e_rider_wipeout_sub_switch_to_anim_set_b(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_switch_to_anim_set_b(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_play_final_anim(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_play_final_anim)
}

fn e_rider_wipeout_sub_play_final_anim(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_play_final_anim(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_load_anim_data_sources(c: &mut Cpu) {
    adapt(c, e_ai_load_anim_data_sources)
}

fn e_ai_load_anim_data_sources(c: &mut Cpu, _: &Args) -> Done {
    ai_load_anim_data_sources(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AI_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001286a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_ctor)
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
        let r = ai_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_CreateComputerRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_create_computer_riders(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00129e20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_create_computer_riders)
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
        let r = ai_create_computer_riders(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_ApplyPlayerRiderSettings called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_apply_player_rider_settings(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012b498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_apply_player_rider_settings)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let r = ai_apply_player_rider_settings(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderWipeoutSub_SwitchToAnimSetB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_sub_switch_to_anim_set_b(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012dcb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_sub_switch_to_anim_set_b)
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
        let r = rider_wipeout_sub_switch_to_anim_set_b(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_LoadAnimDataSources called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_load_anim_data_sources(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012b280;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_load_anim_data_sources)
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
        let r = ai_load_anim_data_sources(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_6980,
        a_rider_wipeout_state_ctor,
        "RiderWipeoutState_ctor",
    ),
    (0x0012_98e0, a_ai_create_players, "AI_CreatePlayers"),
    (
        0x0012_9e20,
        a_ai_create_computer_riders,
        "AI_CreateComputerRiders",
    ),
    (
        0x0012_b498,
        a_ai_apply_player_rider_settings,
        "AI_ApplyPlayerRiderSettings",
    ),
    (0x0012_86a0, a_ai_ctor, "AI_ctor"),
    (
        0x0012_b280,
        a_ai_load_anim_data_sources,
        "AI_LoadAnimDataSources",
    ),
    (
        0x0012_dcb0,
        a_rider_wipeout_sub_switch_to_anim_set_b,
        "RiderWipeoutSub_SwitchToAnimSetB",
    ),
    (
        0x0012_e468,
        a_rider_wipeout_sub_play_final_anim,
        "RiderWipeoutSub_PlayFinalAnim",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::input::Input;

    const RIDER_WIPEOUT_FLAG: u32 = 0x150;

    const RIDER_ANIM: u32 = 0x784;

    const RIDER_METRIX: u32 = 0x790;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, elf_image, fill, hold_live};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::rider_owner::PlayerFields;
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 150;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6150;
    const MAGIC: u32 = 0x5e07_0015;
    /// The call counters (the shared one for the scripted answers, one per pointer-returning
    /// fake), the script of integer results the faked callees answer from, and where the
    /// wrappers store `v0`.
    const COUNTER: u32 = DATA + 0x10000;
    const CNT_ALLOC: u32 = DATA + 0x10004;
    const CNT_PLAYER: u32 = DATA + 0x10008;
    const CNT_COMP: u32 = DATA + 0x1000c;
    const RESULT: u32 = DATA + 0x10010;
    const SCRIPT: u32 = DATA + 0x10040;
    /// Fixture data.
    const AI: u32 = DATA + 0x11000;
    const PLAYERS: u32 = DATA + 0x12000;
    const PLAYER_STRIDE: u32 = 0x1000;
    const COMPS: u32 = DATA + 0x16000;
    const COMP_STRIDE: u32 = 0x100;
    const RIDERS: u32 = DATA + 0x20000;
    const RIDER_STRIDE: u32 = 0x1000;
    const METRIX: u32 = DATA + 0x27000;
    const ALLOCS: u32 = DATA + 0x28000;
    const ALLOC_STRIDE: u32 = 0x1000;
    const MODULE: u32 = DATA + 0x30000;
    const WORLD: u32 = DATA + 0x30400;
    const SYNC: u32 = DATA + 0x30500;
    const INPUTS: u32 = DATA + 0x31000;
    const DEVS: u32 = DATA + 0x32000;
    const RM: u32 = DATA + 0x35000;
    const IFACE: u32 = DATA + 0x35100;
    const VT_RM: u32 = DATA + 0x35200;
    const VT_IFACE: u32 = DATA + 0x35300;
    const BE: u32 = DATA + 0x35400;
    const SUB: u32 = DATA + 0x36000;
    const ANIMS: u32 = DATA + 0x37000;
    const STATE: u32 = DATA + 0x38000;
    const RBASE: u32 = DATA + 0x3a000;
    const ANIM_TABLE: u32 = DATA + 0x3b000;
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

    fn rider(k: u32) -> u32 {
        RIDERS + RIDER_STRIDE * (k % 6)
    }

    /// Half the seeds: the `_vb$6cRider` word at `at` is a live typed word with wrong bytes
    /// behind it (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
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

    /// Every faked callee without a pointer result answers the next word of the script.
    fn scripted(c: &mut Cpu) {
        let n = next(c, COUNTER);
        let v = c.bus.read32(SCRIPT + 4 * (n % 16));
        answer(c, v)
    }

    /// The pad and control-map getters answer a small index (they index the module's tables).
    fn small_index(c: &mut Cpu) {
        let n = next(c, COUNTER);
        let v = c.bus.read32(SCRIPT + 4 * (n % 16));
        answer(c, v & 3)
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
    /// vtables), any other an object nobody dereferences.
    fn get_interface(c: &mut Cpu) {
        let kind = c.g[A1][0] as u32;
        let v = match kind {
            0 => RM,
            1 => IFACE,
            _ => WORLD,
        };
        answer(c, v)
    }

    /// The `Player` and `ComputerActorRider` constructors answer the next object of their pool.
    fn player_ctor(c: &mut Cpu) {
        let n = next(c, CNT_PLAYER);
        answer(c, PLAYERS + PLAYER_STRIDE * (n % 4))
    }

    fn comp_ctor(c: &mut Cpu) {
        let n = next(c, CNT_COMP);
        answer(c, COMPS + COMP_STRIDE * (n % 6))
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
        fake_get_layer_id scripted s10 OVERRIDE_00312AA0 f_00312aa0__generated;
        fake_play_anim scripted s10 OVERRIDE_003128E8 f_003128e8__generated;
        fake_adf_ctor scripted s10 OVERRIDE_00311250 f_00311250__generated;
        fake_register_bank scripted s10 OVERRIDE_00314F30 f_00314f30__generated;
        fake_empty_hook scripted s10 OVERRIDE_003150B0 f_003150b0__generated;
        fake_mount scripted s14 OVERRIDE_003DED50 f_003ded50__generated;
        fake_unmount scripted s14 OVERRIDE_003DEDC0 f_003dedc0__generated;
        fake_danger_ctor scripted s00 OVERRIDE_00101310 f_00101310__generated;
        fake_rider_ctor scripted s00 OVERRIDE_0011B698 f_0011b698__generated;
        fake_speed scripted s00 OVERRIDE_0012E528 f_0012e528__generated;
        fake_player_ctor player_ctor s00 OVERRIDE_00125C70 f_00125c70__generated;
        fake_focus_box scripted s00 OVERRIDE_0011BB40 f_0011bb40__generated;
        fake_metrix scripted s00 OVERRIDE_0011BB98 f_0011bb98__generated;
        fake_apply_player scripted s00 OVERRIDE_0012B498 f_0012b498__generated;
        fake_rider_load scripted s00 OVERRIDE_0011C230 f_0011c230__generated;
        fake_comp_ctor comp_ctor s00 OVERRIDE_00108C80 f_00108c80__generated;
        fake_attribs scripted s00 OVERRIDE_0010C9A8 f_0010c9a8__generated;
        fake_difficulty scripted s00 OVERRIDE_0010C758 f_0010c758__generated;
        fake_apply_comp scripted s00 OVERRIDE_0012B698 f_0012b698__generated;
        fake_reset_boost scripted s00 OVERRIDE_00120D58 f_00120d58__generated;
        fake_boost_enabled scripted s00 OVERRIDE_00125958 f_00125958__generated;
        fake_base_score scripted s00 OVERRIDE_00117520 f_00117520__generated;
        fake_vmeth scripted s00 OVERRIDE_0011D660 f_0011d660__generated;
        fake_be_instance get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated;
        fake_be_interface get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated;
        fake_pad_index small_index s01 OVERRIDE_00147290 f_00147290__generated;
        fake_control_map small_index s01 OVERRIDE_00147618 f_00147618__generated;
        fake_get_character scripted s01 OVERRIDE_00147398 f_00147398__generated;
        fake_set_pad scripted s01 OVERRIDE_00147220 f_00147220__generated;
        fake_set_character scripted s01 OVERRIDE_00147338 f_00147338__generated;
        fake_rider_slot scripted s01 OVERRIDE_00144D70 f_00144d70__generated;
        fake_handicap scripted s01 OVERRIDE_0014F7A8 f_0014f7a8__generated;
        fake_add_local scripted s06 OVERRIDE_00237140 f_00237140__generated;
        fake_add_remote scripted s06 OVERRIDE_00237280 f_00237280__generated;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with a script of results, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0015 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                script(c, &mut r);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The results the faked callees answer: about a third zero, the rest small values and
    /// words with a sign bit.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 3 == 0 {
                0
            } else {
                pick(r, &[1, 2, 3, 0x15, 0xffff_ffff, 0x8000_0000, 1, 2, 3])
            };
            put32(c, SCRIPT + 4 * i, v);
        }
    }

    /// A random multiple of 4 that fits an `i16` (a vtable `this` delta).
    fn delta(r: &mut Rng) -> u32 {
        (r.next_u32() as i16 as i32 & !3) as u32
    }

    /// The world of the creation fixtures: the AI object, the players and the computer actors
    /// with their riders, the module chain (input tables, device table), the two interface
    /// objects with their vtables, the option block and the race setup words.
    fn world(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, AI, 0x80);
        let v = pick(r, &[0, 1, 2]);
        put32(c, AI + AI_FIRST_FREE, v);
        let v = pick(r, &[0, 1, 2]);
        put32(c, AI + AI_COMPUTER_COUNT, v);
        for k in 0..6 {
            let p = rider(k);
            fill(c, r, p, 0x300);
            put32(c, p + RIDER_METRIX, METRIX);
            put32(c, p + RIDER_ANIM, ANIMS + 0x100 * k);
        }
        fill(c, r, METRIX, 0x80);
        for k in 0..4 {
            let p = PLAYERS + PLAYER_STRIDE * k;
            fill(c, r, p, 0x400);
            put32(c, p + PLAYER_RIDER, rider(k));
        }
        for k in 0..6 {
            let p = COMPS + COMP_STRIDE * k;
            fill(c, r, p, 0x40);
            put32(c, p + PLAYER_RIDER, rider(k));
        }
        // The module chain.
        fill(c, r, MODULE, 0x100);
        put32(c, GAME_GP.wrapping_sub(0x848), MODULE);
        put32(c, MODULE + MODULE_OWNER, BE);
        put32(c, MODULE + MODULE_WORLD, WORLD);
        put32(c, WORLD + WORLD_INPUT_SYNC, SYNC);
        for k in 0..8 {
            let v = INPUTS + 0x100 * (r.next_u32() % 8);
            put32(c, MODULE + MODULE_INPUTS + 4 * k, v);
        }
        put32(c, GAME_GP.wrapping_sub(0x850), DEVS);
        fill(c, r, DEVS + 0x2e00, 0x80);
        // The interface objects: `+0xc` a vtable whose slot 1 (`+8`) is `{ delta; fn }`.
        for (obj, vt) in [(RM, VT_RM), (IFACE, VT_IFACE)] {
            put32(c, obj + 0xc, vt);
            let d = delta(r);
            c.bus.write16(vt + 8, d as u16);
            put32(c, vt + 0xc, VMETH);
        }
        // The option block and the race setup (flags 0 or 1, counts around the loop bounds; a
        // split-screen setup has at least two human riders).
        fill(c, r, OPTIONS, 12);
        for k in 0..3 {
            let v = r.next_u32() % 2;
            put32(c, SPLIT + 4 * k, v);
        }
        let mut humans = pick(r, &[0, 1, 2, 2, 0xffff_ffff]);
        if c.bus.read32(SPLIT) != 0 && (humans as i32) < 2 {
            humans = 2;
        }
        put32(c, RACE_HUMAN_COUNT, humans);
        let v = pick(r, &[0, 1, 2, 3, 4, 4]);
        put32(c, RACE_RIDER_COUNT, v);
        // The players' and actors' `_vb$6cRider` words, after every raw write.
        for k in 0..4 {
            stale_vbase(c, r, PLAYERS + PLAYER_STRIDE * k + PLAYER_RIDER);
        }
        for k in 0..6 {
            stale_vbase(c, r, COMPS + COMP_STRIDE * k + PLAYER_RIDER);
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
        ($test:ident, $addr:expr, $shard:ident, $gen:ident, $adapter:ident, |$c:ident, $r:ident| $fix:expr) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|$c, $r| $fix);
            }
        };
    }

    // --- AI_ctor. ------------------------------------------------------------------------------

    wrapped_v0!(new_ai_ctor, a_ai_ctor);

    // Straight-line: the vtable words, the two allocations, the danger man and the cleared word;
    // the result (`this`) is compared through RAM.
    #[test]
    fn ai_ctor_boundary() {
        run(new_ai_ctor, 0x0012_86a0, SEEDS, &|c, r| {
            fill(c, r, AI, 0x80);
            args(c, &[AI]);
        });
    }

    // --- AI_LoadAnimDataSources. ---------------------------------------------------------------

    /// The mount fakes do not write the handle: the old body reads it from its frame
    /// (`sp - 0x50`), the typed side from the word it lends (`lend(c, 4, ..)`: `sp - 0x10`). Both
    /// get the word at `sp - 0x50`.
    fn same_handle_slot(c: &mut Cpu) {
        let sp = c.g[SP][0] as u32;
        let v = c.bus.read32(sp.wrapping_sub(0x50));
        put32(c, sp.wrapping_sub(4) & !0xf, v);
    }

    // Straight-line (the loop runs once): the mount handle is read from the stack, which the
    // fixture sets to a word or leaves as the machine's random stack.
    boundary_test!(
        ai_load_anim_data_sources_boundary,
        0x0012_b280,
        s00,
        f_0012b280__generated,
        a_ai_load_anim_data_sources,
        |c, r| {
            put32(c, GAME_GP.wrapping_add(G_ANIM_TABLE as u32), ANIM_TABLE);
            let v = pick(r, &[0, 0x1234_5678, 0xffff_ffff]);
            put32(c, GAME_GP.wrapping_add(G_ANIM_MAP as u32), v);
            let v = r.next_u32();
            put32(c, GAME_GP.wrapping_add(G_ANIM_NAMES as u32), v);
            fill(c, r, ANIM_TABLE, 4);
            let sp = c.g[SP][0] as u32;
            if r.next_u32() % 2 == 0 {
                put32(c, sp.wrapping_sub(0x50), 0x00ab_cdef);
            }
            same_handle_slot(c);
        }
    );

    // --- AI_CreatePlayers. ---------------------------------------------------------------------

    // Branches: no humans or a negative count (just the interface update), one or two players (the players array holds two);
    // each of the three input setups (the local pad and the remote pad of the split-screen setup
    // in both orders of the order word, the plain input); the final controller tags in both
    // orders; the pad and control-map indices 0..3. Not reached: the null player (the old body
    // would store through address 0).
    boundary_test!(
        ai_create_players_boundary,
        0x0012_98e0,
        s00,
        f_001298e0__generated,
        a_ai_create_players,
        |c, r| {
            world(c, r);
            for k in 0..2 {
                hold_live::<PlayerFields>(c, PLAYERS + PLAYER_STRIDE * k + OWN_FIELDS);
            }
            args(c, &[AI]);
        }
    );

    /// Set in the child process of the moved fixtures: they hook the
    /// override slots (create-players) or empty the function table (load),
    /// both process-wide, so they run alone in a child of this test binary.
    const OC428_CHILD_ENV: &str = "SSX3_OC428_AI_CHILD";

    /// Run test `name` of this module in a child process (the same test
    /// binary, `--exact`); in the child, run `body` directly.
    fn in_child(name: &str, body: fn()) {
        if std::env::var_os(OC428_CHILD_ENV).is_some() {
            return body();
        }
        let path = format!(
            "{}::{name}",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([path.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC428_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {path}:\n{text}"
        );
    }

    /// Moved fixture: the old `game.rs` load test whole — an empty
    /// function table (every callee misses to the fake), the anim table
    /// pointer and the anim map — with the typed adapter in place of the dead
    /// register body. Same 100 seeds and unwind schedule (`machine` call 6).
    #[test]
    fn ai_load_anim_data_sources_moved_fixture() {
        in_child(
            "ai_load_anim_data_sources_moved_fixture",
            ai_load_anim_data_sources_checked,
        );
    }

    fn ai_load_anim_data_sources_checked() {
        fakes::boundary_unwinding(a_ai_load_anim_data_sources, 100, &|c, seed| {
            c.pc = 0x0012_b280;
            let mut r = fakes::machine(c, seed, 0x12b280, 6);
            ssx3_ee_rt::funcs::register_functions(&[]);
            put32(
                c,
                GAME_GP.wrapping_add(G_ANIM_TABLE as u32),
                DATA + 0x4_1000,
            );
            let v = r.next_u32();
            put32(c, GAME_GP.wrapping_add(G_ANIM_MAP as u32), v);
            same_handle_slot(c);
        });
    }

    // OC428 fixture, moved whole from the deleted `ai.rs` test
    // (via `aijobs.rs`, where the job version of this test keeps its own copy).

    use crate::difftest::fakes::{FAKE, machine};

    /// Fixture controls (above the fakes' log, `DATA + 0x200000`).
    pub(crate) const OC428_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC428_MAGIC: u32 = 0x0c42_8c42;

    /// Forced results of fake callees, keyed by callee address.
    pub(crate) const OC428_FORCE: u32 = OC428_CTRL + 0x100;

    /// Scratch words the fakes' side effects read (`ReadFields` results...).
    pub(crate) const OC428_AUX: u32 = OC428_CTRL + 0x8000;

    /// Switch the gated fakes on for this machine.
    pub(crate) fn oc428_gate(c: &mut Cpu) {
        c.bus.write32(OC428_CTRL, OC428_MAGIC);
    }

    /// A fake callee: log (`fakes::fake`), then the forced result, then
    /// the callee-specific side effects.
    pub(crate) fn oc428_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let slot = OC428_FORCE + ((addr >> 2) % 0x7ff) * 8;
        if c.bus.read32(slot) != 0 {
            c.g[V0][0] = c.bus.read32(slot + 4) as u64;
        }
        match addr {
            // ScriptView_ReadFields(view, info): info = { count, first node }.
            0x0027_c8e0 => {
                let count = c.bus.read32(OC428_AUX);
                let first = c.bus.read32(OC428_AUX + 4);
                c.bus.write32(a1, count);
                c.bus.write32(a1 + 4, first);
            }
            // BELibrary_GetInterface(lib, n): the fixture's interface objects.
            0x0014_dd58 => {
                let w = if a1 == 0 {
                    OC428_AUX + 0x10
                } else {
                    OC428_AUX + 0x14
                };
                c.g[V0][0] = c.bus.read32(w) as u64;
            }
            // ComputerActorRider_ctor: a new object whose +0x18 is its rider.
            0x0010_8c80 => {
                let obj = c.g[V0][0] as u32;
                if obj != 0 {
                    c.bus.write32(obj + 0x18, OC428_AUX + 0x8000);
                }
            }
            // Rider_LoadStep(rider): the rider is loaded (state 7).
            // The load step: the rider loaded (the typed rider when it is held live).
            0x0011_c298 => ssx3_game_base::race::with_rider(c, a0, |r| r.load_step = 7),
            _ => {}
        }
    }

    macro_rules! oc428_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC428_CTRL) != OC428_MAGIC {
                        return fakes::fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc428_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once
            /// per process; with the gate off they run what the slots held).
            pub(crate) fn oc428_install_fakes() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name); )*
            }
        };
    }

    oc428_fakes! {
        (oc428_fake_00224da0, 0x0022_4da0, s05, OVERRIDE_00224DA0, f_00224da0__generated),
        (oc428_fake_00224df0, 0x0022_4df0, s05, OVERRIDE_00224DF0, f_00224df0__generated),
        (oc428_fake_00317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc428_fake_003660a8, 0x0036_60a8, s12, OVERRIDE_003660A8, f_003660a8__generated),
        (oc428_fake_00362cc8, 0x0036_2cc8, s12, OVERRIDE_00362CC8, f_00362cc8__generated),
        (oc428_fake_00230698, 0x0023_0698, s06, OVERRIDE_00230698, f_00230698__generated),
        (oc428_fake_002e4578, 0x002e_4578, s09, OVERRIDE_002E4578, f_002e4578__generated),
        (oc428_fake_002ea820, 0x002e_a820, s09, OVERRIDE_002EA820, f_002ea820__generated),
        (oc428_fake_00317670, 0x0031_7670, s10, OVERRIDE_00317670, f_00317670__generated),
        (oc428_fake_0039f9d8, 0x0039_f9d8, s13, OVERRIDE_0039F9D8, f_0039f9d8__generated),
        (oc428_fake_00277598, 0x0027_7598, s07, OVERRIDE_00277598, f_00277598__generated),
        (oc428_fake_002e4ce8, 0x002e_4ce8, s09, OVERRIDE_002E4CE8, f_002e4ce8__generated),
        (oc428_fake_002e4d70, 0x002e_4d70, s09, OVERRIDE_002E4D70, f_002e4d70__generated),
        (oc428_fake_002ebba8, 0x002e_bba8, s09, OVERRIDE_002EBBA8, f_002ebba8__generated),
        (oc428_fake_002ebe20, 0x002e_be20, s09, OVERRIDE_002EBE20, f_002ebe20__generated),
        (oc428_fake_0027c8e0, 0x0027_c8e0, s07, OVERRIDE_0027C8E0, f_0027c8e0__generated),
        (oc428_fake_00281ac8, 0x0028_1ac8, s07, OVERRIDE_00281AC8, f_00281ac8__generated),
        (oc428_fake_00281c68, 0x0028_1c68, s07, OVERRIDE_00281C68, f_00281c68__generated),
        (oc428_fake_003177f0, 0x0031_77f0, s10, OVERRIDE_003177F0, f_003177f0__generated),
        (oc428_fake_00317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc428_fake_00317e98, 0x0031_7e98, s10, OVERRIDE_00317E98, f_00317e98__generated),
        (oc428_fake_0030bac8, 0x0030_bac8, s10, OVERRIDE_0030BAC8, f_0030bac8__generated),
        (oc428_fake_002224a8, 0x0022_24a8, s05, OVERRIDE_002224A8, f_002224a8__generated),
        (oc428_fake_002224b8, 0x0022_24b8, s05, OVERRIDE_002224B8, f_002224b8__generated),
        (oc428_fake_00225b90, 0x0022_5b90, s05, OVERRIDE_00225B90, f_00225b90__generated),
        (oc428_fake_00226600, 0x0022_6600, s05, OVERRIDE_00226600, f_00226600__generated),
        (oc428_fake_003a6c68, 0x003a_6c68, s13, OVERRIDE_003A6C68, f_003a6c68__generated),
        (oc428_fake_003a6c98, 0x003a_6c98, s13, OVERRIDE_003A6C98, f_003a6c98__generated),
        (oc428_fake_003a9800, 0x003a_9800, s13, OVERRIDE_003A9800, f_003a9800__generated),
        (oc428_fake_00309b70, 0x0030_9b70, s10, OVERRIDE_00309B70, f_00309b70__generated),
        (oc428_fake_00144d70, 0x0014_4d70, s01, OVERRIDE_00144D70, f_00144d70__generated),
        (oc428_fake_00147220, 0x0014_7220, s01, OVERRIDE_00147220, f_00147220__generated),
        (oc428_fake_00147338, 0x0014_7338, s01, OVERRIDE_00147338, f_00147338__generated),
        (oc428_fake_00147398, 0x0014_7398, s01, OVERRIDE_00147398, f_00147398__generated),
        (oc428_fake_0014dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc428_fake_0014dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc428_fake_00108c80, 0x0010_8c80, s00, OVERRIDE_00108C80, f_00108c80__generated),
        (oc428_fake_0010c758, 0x0010_c758, s00, OVERRIDE_0010C758, f_0010c758__generated),
        (oc428_fake_0010c9a8, 0x0010_c9a8, s00, OVERRIDE_0010C9A8, f_0010c9a8__generated),
        (oc428_fake_0012b698, 0x0012_b698, s00, OVERRIDE_0012B698, f_0012b698__generated),
        (oc428_fake_00147290, 0x0014_7290, s01, OVERRIDE_00147290, f_00147290__generated),
        (oc428_fake_00147618, 0x0014_7618, s01, OVERRIDE_00147618, f_00147618__generated),
        (oc428_fake_0011bb40, 0x0011_bb40, s00, OVERRIDE_0011BB40, f_0011bb40__generated),
        (oc428_fake_00144bc0, 0x0014_4bc0, s01, OVERRIDE_00144BC0, f_00144bc0__generated),
        (oc428_fake_0022cce8, 0x0022_cce8, s05, OVERRIDE_0022CCE8, f_0022cce8__generated),
        (oc428_fake_0022d278, 0x0022_d278, s05, OVERRIDE_0022D278, f_0022d278__generated),
        (oc428_fake_0022d8d8, 0x0022_d8d8, s05, OVERRIDE_0022D8D8, f_0022d8d8__generated),
        (oc428_fake_002b6aa0, 0x002b_6aa0, s08, OVERRIDE_002B6AA0, f_002b6aa0__generated),
        (oc428_fake_002dbf80, 0x002d_bf80, s09, OVERRIDE_002DBF80, f_002dbf80__generated),
        (oc428_fake_00318260, 0x0031_8260, s10, OVERRIDE_00318260, f_00318260__generated),
        (oc428_fake_003182d8, 0x0031_82d8, s10, OVERRIDE_003182D8, f_003182d8__generated),
        (oc428_fake_00318448, 0x0031_8448, s10, OVERRIDE_00318448, f_00318448__generated),
        (oc428_fake_00318630, 0x0031_8630, s10, OVERRIDE_00318630, f_00318630__generated),
        (oc428_fake_003186d0, 0x0031_86d0, s10, OVERRIDE_003186D0, f_003186d0__generated),
        (oc428_fake_00334800, 0x0033_4800, s11, OVERRIDE_00334800, f_00334800__generated),
        (oc428_fake_00353ac0, 0x0035_3ac0, s11, OVERRIDE_00353AC0, f_00353ac0__generated),
        (oc428_fake_003a6928, 0x003a_6928, s13, OVERRIDE_003A6928, f_003a6928__generated),
        (oc428_fake_003e5398, 0x003e_5398, s14, OVERRIDE_003E5398, f_003e5398__generated),
        (oc428_fake_00117540, 0x0011_7540, s00, OVERRIDE_00117540, f_00117540__generated),
        (oc428_fake_001172e0, 0x0011_72e0, s00, OVERRIDE_001172E0, f_001172e0__generated),
        (oc428_fake_0011b698, 0x0011_b698, s00, OVERRIDE_0011B698, f_0011b698__generated),
        (oc428_fake_0010fcd8, 0x0010_fcd8, s00, OVERRIDE_0010FCD8, f_0010fcd8__generated),
        (oc428_fake_00270070, 0x0027_0070, s07, OVERRIDE_00270070, f_00270070__generated),
        (oc428_fake_0014f7a8, 0x0014_f7a8, s01, OVERRIDE_0014F7A8, f_0014f7a8__generated),
        (oc428_fake_00117520, 0x0011_7520, s00, OVERRIDE_00117520, f_00117520__generated),
        (oc428_fake_00120d58, 0x0012_0d58, s00, OVERRIDE_00120D58, f_00120d58__generated),
        (oc428_fake_00125958, 0x0012_5958, s00, OVERRIDE_00125958, f_00125958__generated),
        (oc428_fake_0011c298, 0x0011_c298, s00, OVERRIDE_0011C298, f_0011c298__generated),
    }

    pub(crate) fn oc428_force(c: &mut Cpu, addr: u32, v: u32) {
        let slot = OC428_FORCE + ((addr >> 2) % 0x7ff) * 8;
        c.bus.write32(slot, 1);
        c.bus.write32(slot + 4, v);
    }

    /// The race-setup interfaces the AI creators use: `BELibrary_GetInterface`
    /// (fake) returns these two objects, each with an `update` method (a
    /// vtable slot at `+8`, delta and a fake target).
    pub(crate) fn oc428_interfaces(c: &mut Cpu, r: &mut Rng) -> (u32, u32) {
        let (rm, iface, vt) = (DATA + 0x5_1000, DATA + 0x5_1100, DATA + 0x5_1200);
        c.bus.write32(OC428_AUX + 0x10, rm);
        c.bus.write32(OC428_AUX + 0x14, iface);
        for o in [rm, iface] {
            c.bus.write32(o + 0xc, vt);
        }
        c.bus.write16(vt + 8, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(vt + 0xc, FAKE + 0x10);
        (rm, iface)
    }

    fn oc428_create_players_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1298e0, 24);
        c.pc = 0x0012_98e0;
        oc428_gate(c);
        let this = DATA + 0x5_0000;
        let (app, game, sync, pad) = (
            DATA + 0x5_2000,
            DATA + 0x5_2200,
            DATA + 0x5_8000,
            DATA + 0x5_2800,
        );
        fill(c, &mut r, this, 0x40);
        fill(c, &mut r, app, 0x80);
        fill(c, &mut r, pad + 0x2ee0, 0x20);
        oc428_interfaces(c, &mut r);
        let network = (seed / 4) % 2 == 1;
        let host = (seed / 8) % 2 == 1;
        let players = if network { 2 } else { (seed / 16) % 3 };
        let (ch, ctrl) = (seed % 2, (seed / 2) % 2);
        c.bus.write32(0x0053_4b30, network as u32);
        c.bus.write32(0x0053_4b38, host as u32);
        c.bus.write32(0x0053_5bfc, players);
        c.bus.write32(GAME_GP - 0x848, app);
        c.bus.write32(GAME_GP - 0x850, pad);
        // The timer's rates, which its set-up writes in the game: the 60 Hz hsyncs per second
        // and 60 ticks a second (`Rider_Load`'s tick is a frame).
        c.bus.write32(0x0045_0da0, 0x3d86);
        c.bus.write32(0x0045_0dc8, 60);
        c.bus.write32(app + 0x84, game);
        c.bus.write32(game + 0x7c, sync);
        c.bus.write32(sync + 4, 1 + r.next_u32() % 3);
        c.bus.write32(sync, r.next_u32() & 0xffff);
        c.bus.write32(sync + 0x10, r.next_u32() & 3);
        for k in 0..2u32 {
            c.bus
                .write32(app + 0xb0 + 4 * k, DATA + 0x5_2400 + 0x100 * k);
            fill(c, &mut r, DATA + 0x5_2400 + 0x100 * k, 4);
            if seed >= 48 {
                // The module's inputs are live typed objects.
                c.object::<Input>(DATA + 0x5_2400 + 0x100 * k);
            }
        }
        oc428_force(c, 0x0014_7290, ch);
        oc428_force(c, 0x0014_7618, ctrl);
        c.g[A0][0] = sx(this);
    }

    /// Moved fixture: the old `ai.rs` sync test whole — same OC428
    /// fakes, same setup, same 96 cases — with the typed synchronous adapter
    /// in place of the dead register body.
    #[test]
    fn ai_create_players_moved_fixture() {
        in_child("ai_create_players_moved_fixture", ai_create_players_checked);
    }

    fn ai_create_players_checked() {
        // The reference caller writes the new player by address after the
        // installed constructor has adopted it. Publish the fields first.
        fn publish(c: &mut Cpu) {
            let raw = c.bus.read32(OC428_CTRL) == OC428_MAGIC && c.g[RA][0] == 0x0012_99d4;
            fall_back(c);
            if raw && c.pc == 0x0012_99d4 && c.g[V0][0] != 0 {
                let player = c.g[V0][0] as u32;
                c.release_object(player + OWN_FIELDS);
                let rider = ssx3_game_base::vbase::vbase(c, player + PLAYER_RIDER);
                c.release_object(rider);
            }
        }
        hook(0x0012_5c70, publish);
        oc428_install_fakes();
        fakes::boundary_unwinding(a_ai_create_players, 96, &oc428_create_players_setup);
    }

    // --- AI_CreateComputerRiders. --------------------------------------------------------------

    // Branches: nothing missing (the race's count is not above the current one), one to five
    // computers created from the first free slot, then both interface updates and the flag.
    boundary_test!(
        ai_create_computer_riders_boundary,
        0x0012_9e20,
        s00,
        f_00129e20__generated,
        a_ai_create_computer_riders,
        |c, r| {
            world(c, r);
            args(c, &[AI]);
        }
    );

    // --- AI_ApplyPlayerRiderSettings. ----------------------------------------------------------

    // Branches: every option word is random, so the global bits 3, 0, 4, 1 and the entry's bits
    // 5, 3, 4, 0, 1, 2 are each set and clear in some seeds; the split-screen flag with the
    // second flag set and clear; the entry index 0..3 (entry 2 overlaps the global word).
    boundary_test!(
        ai_apply_player_rider_settings_boundary,
        0x0012_b498,
        s00,
        f_0012b498__generated,
        a_ai_apply_player_rider_settings,
        |c, r| {
            world(c, r);
            let k = r.next_u32() % 4;
            let i = r.next_u32() % 4;
            args(c, &[AI, PLAYERS + PLAYER_STRIDE * k, i]);
        }
    );

    // --- RiderWipeoutState_ctor. ---------------------------------------------------------------

    wrapped_v0!(new_wipeout_ctor, a_rider_wipeout_state_ctor);

    // Branches: `inChrg` set (the rider base is built and linked) and clear (the link is the
    // fixture's rider base; the two vtable copies and the pointers into the frame). The copies
    // land in the stack window, which the oracle skips; the pointers stored in the rider base
    // (the frame addresses) and the result are compared.
    #[test]
    fn rider_wipeout_state_ctor_boundary() {
        run(new_wipeout_ctor, 0x0013_6980, SEEDS, &|c, r| {
            fill(c, r, STATE, 0x800);
            fill(c, r, RBASE, 0x400);
            let link = RBASE + 0x100 * (r.next_u32() % 4) + 0x70;
            put32(c, STATE + WS_RIDER_LINK, link);
            let in_chrg = pick(r, &[0, 1, 1, 0]);
            stale_vbase(c, r, STATE + WS_RIDER_LINK);
            args(c, &[STATE, in_chrg]);
        });
    }

    // --- The wipeout sub-states. ---------------------------------------------------------------

    /// A sub-state with a rider (wipeout flag 0, 1 or other, an animation controller) and the
    /// first scripted answer (the layer animation id) from `pool`.
    fn sub_world(c: &mut Cpu, r: &mut Rng, pool: &[u32]) {
        // The old bodies dispatch through jump tables in the image.
        elf_image(c);
        fill(c, r, SUB, 0x40);
        let k = r.next_u32() % 6;
        put32(c, SUB + WIPEOUT_RIDER, rider(k));
        fill(c, r, rider(k), 0x300);
        let flag = pick(r, &[0, 1, 1, 2, 3, 0x101, 0xffff_ffff]);
        put32(c, rider(k) + RIDER_WIPEOUT_FLAG, flag);
        put32(c, rider(k) + RIDER_ANIM, ANIMS + 0x100 * k);
        let id = if r.next_u32() % 6 == 0 {
            pick(r, &[0, 1, 2, 0xffff_ffff, 0x8000_0000, 0x17f])
        } else {
            pool[r.next_u32() as usize % pool.len()]
        };
        put32(c, SCRIPT, id);
        stale_vbase(c, r, SUB + WIPEOUT_RIDER);
        args(c, &[SUB]);
    }

    // Branches: the id in and out of 0x16a..=0x183 (both ends and both neighbours), the three
    // kinds of mapping (+0xb, unchanged, to 0x17b..), the wipeout flag equal to 1 and not, an
    // unchanged animation (no play) and a changed one (play with blend -1.0 and the speed update).
    boundary_test!(
        rider_wipeout_sub_switch_to_anim_set_b_boundary,
        0x0012_dcb0,
        s00,
        f_0012dcb0__generated,
        a_rider_wipeout_sub_switch_to_anim_set_b,
        |c, r| {
            let pool: Vec<u32> = (0x169..=0x185).collect();
            sub_world(c, r, &pool);
        }
    );

    // Branches: the id in 0x17b..=0x17f (each of the five) and outside it (both neighbours and
    // extremes: no play).
    boundary_test!(
        rider_wipeout_sub_play_final_anim_boundary,
        0x0012_e468,
        s00,
        f_0012e468__generated,
        a_rider_wipeout_sub_play_final_anim,
        |c, r| {
            let pool: Vec<u32> = (0x178..=0x182).collect();
            sub_world(c, r, &pool);
        }
    );
}

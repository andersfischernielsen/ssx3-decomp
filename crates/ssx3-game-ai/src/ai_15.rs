//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-15`): the AI manager's constructor, the creation of the human and computer
//! riders, the player rider settings, the anim data sources, the wipeout state constructor and
//! the two wipeout sub-state animation switches.
//!
//! The AI manager, the player and rider objects stay in guest RAM where the register-level code
//! still reads them, through the named offsets below. Calls into code that is still register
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
//! quirk; the pointers dangle after the return). The copy is reproduced in a scratch frame of the
//! same size (0x130) so the stored addresses are the old body's.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (except the vtable frame above and the out-parameter buffer of the big-file
//! mount), the stale argument registers the old bodies leave behind for callees that do not read
//! them, `HI`/`LO` left by the `mult`s that index the option block, and the empty loop that
//! "constructs" the six option entries of the AI state block.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, gvcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemAllocNamed(size, name, flags, 0)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `BELibrary_GetInstance()` and `BELibrary_GetInterface(be, kind)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BENewPlayerInt_GetPadIndex(iface, i)`, `_GetControlMap(iface, i)`, `_GetCharacter(iface, i)`,
/// `_SetPadIndex(iface, i, pad)`, `_SetCharacter(iface, i, character)`.
const BE_PLAYER_GET_PAD_INDEX: u32 = 0x0014_7290;
const BE_PLAYER_GET_CONTROL_MAP: u32 = 0x0014_7618;
const BE_PLAYER_GET_CHARACTER: u32 = 0x0014_7398;
const BE_PLAYER_SET_PAD_INDEX: u32 = 0x0014_7220;
const BE_PLAYER_SET_CHARACTER: u32 = 0x0014_7338;
/// `BENewRaceInt_SetRiderSlot(race, slot, rider)`.
const BE_RACE_SET_RIDER_SLOT: u32 = 0x0014_4d70;
/// `BEOptionInt_GetPlayerHandicap(i)`.
const BE_OPTION_GET_PLAYER_HANDICAP: u32 = 0x0014_f7a8;
/// `Player_ctor(mem, inChrg)`, `ComputerActorRider_ctor(mem, inChrg, 0)`, `DangerMan_ctor(mem,
/// ai)`, `Rider_ctor(this, inChrg)`.
const PLAYER_CTOR: u32 = 0x0012_5c70;
const COMPUTER_ACTOR_RIDER_CTOR: u32 = 0x0010_8c80;
const DANGERMAN_CTOR: u32 = 0x0010_1310;
const RIDER_CTOR: u32 = 0x0011_b698;
/// `InputSync_AddLocalPad(sync, input)`, `InputSync_AddRemotePad(sync, map)`.
const INPUT_SYNC_ADD_LOCAL_PAD: u32 = 0x0023_7140;
const INPUT_SYNC_ADD_REMOTE_PAD: u32 = 0x0023_7280;
/// `Rider_CreateFocusBox(rider)`, `Rider_CreateRiderMetrix(rider)`, `Rider_Load(rider, 0)`.
const RIDER_CREATE_FOCUS_BOX: u32 = 0x0011_bb40;
const RIDER_CREATE_RIDER_METRIX: u32 = 0x0011_bb98;
const RIDER_LOAD: u32 = 0x0011_c230;
/// `ComputerActorRider_SetAttribsForPeak(actor)`, `_InitDifficulty(actor)`,
/// `AI_ApplyComputerRiderSettings(ai, actor)`.
const COMPUTER_SET_ATTRIBS_FOR_PEAK: u32 = 0x0010_c9a8;
const COMPUTER_INIT_DIFFICULTY: u32 = 0x0010_c758;
const AI_APPLY_COMPUTER_RIDER_SETTINGS: u32 = 0x0012_b698;
/// `AI_ApplyPlayerRiderSettings(ai, player, i)`.
const AI_APPLY_PLAYER_RIDER_SETTINGS: u32 = 0x0012_b498;
/// `Rider_ResetBoostMeter(rider, setting)`, `Rider_SetBoostEnabled(rider, on)`,
/// `RiderMetrix_SetBaseScore(metrix, score)`.
const RIDER_RESET_BOOST_METER: u32 = 0x0012_0d58;
const RIDER_SET_BOOST_ENABLED: u32 = 0x0012_5958;
const RIDER_METRIX_SET_BASE_SCORE: u32 = 0x0011_7520;
/// The EA file layer: `EAFile_MountBig(name, 0, 100, &handle)`, `EAFile_UnmountBig(handle, 100)`.
const EAFILE_MOUNT_BIG: u32 = 0x003d_ed50;
const EAFILE_UNMOUNT_BIG: u32 = 0x003d_edc0;
/// The anim data sources: `AdfDataSource_ctor(mem, name)`, `GameAnimMap_RegisterBank(map, i,
/// bank)`, `AnimData_EmptyHook(map)`.
const ADF_DATA_SOURCE_CTOR: u32 = 0x0031_1250;
const GAME_ANIM_MAP_REGISTER_BANK: u32 = 0x0031_4f30;
const ANIM_DATA_EMPTY_HOOK: u32 = 0x0031_50b0;
/// The animation controller: `GetLayerAnimId(ctrl, layer)`, `PlayAnim(ctrl, anim, flag, f12 =
/// blend)`.
const ANIM_GET_LAYER_ANIM_ID: u32 = 0x0031_2aa0;
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `RiderWipeoutSub_UpdateAnimSpeed(sub)`.
const WIPEOUT_SUB_UPDATE_ANIM_SPEED: u32 = 0x0012_e528;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp - 0x848`: the game module (`+0x78` the owner of the best-effort interfaces, `+0x84` the
/// world whose `+0x7c` is the input sync, `+0xb0` the table of input objects, `+0xb8` the table of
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
const WORLD_INPUT_SYNC: u32 = 0x7c;
const DEVICE_TABLE: u32 = 0x2eec;
const INPUT_MAP: u32 = 0x4;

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

/// The AI manager (`cAI`): the "ready" flag (`+0x10`), the rider slots (`+0x28`), the human
/// player objects (`+0x40`, two), the computer actors (`+0x48`), the next slot (`+0x74`), the
/// first free computer slot (`+0x78`), the human count (`+0x7c`) and the computer count
/// (`+0x80`), the state block (`+0xa4`), the danger man (`+0xa8`) and the vtable words the
/// constructor sets.
const AI_READY: u32 = 0x10;
const AI_RIDERS: u32 = 0x28;
const AI_PLAYERS: u32 = 0x40;
const AI_COMPUTERS: u32 = 0x48;
const AI_NEXT_SLOT: u32 = 0x74;
const AI_FIRST_FREE: u32 = 0x78;
const AI_HUMAN_COUNT: u32 = 0x7c;
const AI_COMPUTER_COUNT: u32 = 0x80;
const AI_STATE_BLOCK: u32 = 0xa4;
const AI_DANGER_MAN: u32 = 0xa8;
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
/// The AI state block: the sub-state (`+0`) and three words (`+0xd0..`).
const STATE_WORD0: u32 = 0x00;
const STATE_D0: u32 = 0xd0;
const STATE_D4: u32 = 0xd4;
const STATE_D8: u32 = 0xd8;

/// A player object (and a computer actor): the rider (`+0x18`); a player's input (`+0xdf0`) and
/// pad (`+0xdf4`).
const PLAYER_RIDER: u32 = 0x18;
const PLAYER_INPUT: u32 = 0xdf0;
const PLAYER_PAD: u32 = 0xdf4;

/// The rider: the index and the controller (`+0x86c`, `+0x870`), the "remote" flag (`+0x87c`),
/// the boost setting (`+0x304`), the boost meter (`+0xb24`), the boost mode (`+0xb28`), the
/// handicap (`+0xb30`), the rider flags (`+0xb20`, `+0xb34`), the load word (`+0x2f8`), the
/// metrics (`+0x790`), the animation controller (`+0x784`) and the wipeout flag (`+0x150`).
const RIDER_INDEX: u32 = 0x86c;
const RIDER_CONTROLLER: u32 = 0x870;
const RIDER_REMOTE: u32 = 0x87c;
const RIDER_BOOST_SETTING: u32 = 0x304;
const RIDER_BOOST_METER: u32 = 0xb24;
const RIDER_BOOST_MODE: u32 = 0xb28;
const RIDER_HANDICAP: u32 = 0xb30;
const RIDER_FLAGS_B20: u32 = 0xb20;
const RIDER_FLAGS_B34: u32 = 0xb34;
const RIDER_LOAD_WORD: u32 = 0x2f8;
const RIDER_METRIX: u32 = 0x790;
const RIDER_ANIM: u32 = 0x784;
const RIDER_WIPEOUT_FLAG: u32 = 0x150;
/// The rider metrics: the score scale (`+0x1c4`).
const METRIX_SCALE: u32 = 0x1c4;

/// A wipeout sub-state: the rider (`+0x80`).
const WIPEOUT_RIDER: u32 = 0x80;

/// The wipeout state: the rider base link (`+0x40`), the cleared word (`+0x44`) and the rider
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
const WS_FRAME: u32 = 0x130;
const WS_RIDER_VT_COPY: u32 = 0x50;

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

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills, or the old body's own frame); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = ssx3_ee_rt::cpu::sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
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
    let state = gcall(c, EA_MEM_ALLOC_NAMED, [0x8e0, 0x0045_7f00, 0, 0])?;
    wr32(c, state.wrapping_add(STATE_WORD0), 0);
    wr32(c, this.wrapping_add(AI_STATE_BLOCK), state);
    wr32(c, state.wrapping_add(STATE_D0), 0xffff_ffff);
    wr32(c, state.wrapping_add(STATE_D4), 1);
    wr32(c, state.wrapping_add(STATE_D8), 0);
    let mem = gcall(c, EA_MEM_ALLOC_NAMED, [0xb60, 0x0045_7f10, 0, 0])?;
    let danger = gcall(c, DANGERMAN_CTOR, [mem, this])?;
    wr32(c, this.wrapping_add(AI_DANGER_MAN), danger);
    wr32(c, this.wrapping_add(AI_NEXT_SLOT), 0);
    Ok(this)
}

/// `void AI_LoadAnimDataSources(void)` (0x12b280): mount the anim big file, create the one anim
/// data source (named by the first entry of the name table), store it in the anim table and
/// register it in the game anim map (as bank 0), run the post hook and unmount.
pub fn ai_load_anim_data_sources(c: &mut Cpu) -> R<()> {
    // The out-parameter of the mount (the archive handle) lives in the old frame (0x50 bytes).
    framed(c, 0x50, |c, handle| {
        gcall(c, EAFILE_MOUNT_BIG, [0x0045_7f58, 0, 100, handle])?;
        // The loop runs once: bank 0.
        // `gp - 0x1ff0` is the name table itself (its first word is the name).
        let name = gp_word(c, G_ANIM_NAMES);
        let mem = gcall(c, EA_MEM_ALLOC_NAMED, [0x18, 0x0045_7f70, 0, 0])?;
        let bank = gcall(c, ADF_DATA_SOURCE_CTOR, [mem, name])?;
        let table = gp_word(c, G_ANIM_TABLE);
        let map = gp_word(c, G_ANIM_MAP);
        wr32(c, table, bank);
        gcall(c, GAME_ANIM_MAP_REGISTER_BANK, [map, 0, bank])?;
        let map = gp_word(c, G_ANIM_MAP);
        gcall(c, ANIM_DATA_EMPTY_HOOK, [map])?;
        let handle_value = rd32(c, handle);
        gcall(c, EAFILE_UNMOUNT_BIG, [handle_value, 100])?;
        Ok(())
    })
}

/// `void AI_CreatePlayers(AI *ai)` (0x1298e0): create the human riders of the race setup: for
/// each, its pad, a `Player` (0x1950 bytes) and its rider in the AI's slots (index and
/// controller set), the input from the module (a local pad, a remote pad, or the plain input
/// with its map), the focus box and metrics, the settings, the load, and the race slot. The
/// split-screen setup then tags the two players' controllers (0 and -2, in the order of the
/// setup), and the best-effort interface is told to update.
pub fn ai_create_players(c: &mut Cpu, ai: u32) -> R<()> {
    wr32(c, ai.wrapping_add(AI_PLAYERS + 4), 0);
    wr32(c, ai.wrapping_add(AI_PLAYERS), 0);
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    let rm = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    let iface = gcall(c, BE_GET_INTERFACE, [be, 1])?;
    let module = gp_word(c, G_GAME);
    let owner = rd32(c, module.wrapping_add(MODULE_OWNER));
    gcall(c, BE_GET_INTERFACE, [owner, 7])?;
    let humans = rd32(c, RACE_HUMAN_COUNT) as i32;
    let mut i = 0u32;
    if humans > 0 {
        loop {
            let slot = ai.wrapping_add(AI_RIDERS).wrapping_add(i.wrapping_mul(4));
            let ch = gcall(c, BE_PLAYER_GET_PAD_INDEX, [iface, i])?;
            let mem = gcall(c, EA_MEM_ALLOC_NAMED, [0x1950, 0x004a_1108, 0x8000_0000, 0])?;
            let player = gcall(c, PLAYER_CTOR, [mem, 1])?;
            let rider = if player == 0 {
                0
            } else {
                rd32(c, player.wrapping_add(PLAYER_RIDER))
            };
            wr32(c, slot, rider);
            wr32(c, rider.wrapping_add(RIDER_INDEX), i);
            let rider = rd32(c, slot);
            wr32(c, rider.wrapping_add(RIDER_CONTROLLER), i);
            let map_index = gcall(c, BE_PLAYER_GET_CONTROL_MAP, [iface, i])?;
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
                    wr32(c, input.wrapping_add(INPUT_MAP), map);
                    let world = rd32(c, module.wrapping_add(MODULE_WORLD));
                    let input = rd32(c, inputs);
                    let sync = rd32(c, world.wrapping_add(WORLD_INPUT_SYNC));
                    let sink = gcall(c, INPUT_SYNC_ADD_LOCAL_PAD, [sync, input])?;
                    let devices = gp_word(c, G_DEVICES);
                    let pad = rd32(c, devices.wrapping_add(ch << 2).wrapping_add(DEVICE_TABLE));
                    wr32(c, player.wrapping_add(PLAYER_INPUT), sink);
                    wr32(c, player.wrapping_add(PLAYER_PAD), pad);
                } else {
                    let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
                    wr32(c, rider.wrapping_add(RIDER_REMOTE), 0);
                    let module = gp_word(c, G_GAME);
                    let map = rd32(
                        c,
                        module
                            .wrapping_add(map_index << 2)
                            .wrapping_add(MODULE_INPUT_MAPS),
                    );
                    let world = rd32(c, module.wrapping_add(MODULE_WORLD));
                    let sync = rd32(c, world.wrapping_add(WORLD_INPUT_SYNC));
                    let sink = gcall(c, INPUT_SYNC_ADD_REMOTE_PAD, [sync, map])?;
                    wr32(c, player.wrapping_add(PLAYER_INPUT), sink);
                    wr32(c, player.wrapping_add(PLAYER_PAD), 0);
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
                wr32(c, input.wrapping_add(INPUT_MAP), map);
                let input = rd32(c, inputs);
                let pad = rd32(c, devices.wrapping_add(ch << 2).wrapping_add(DEVICE_TABLE));
                wr32(c, player.wrapping_add(PLAYER_INPUT), input);
                wr32(c, player.wrapping_add(PLAYER_PAD), pad);
                let rider = rd32(c, slot);
                wr32(c, rider.wrapping_add(RIDER_CONTROLLER), i);
            }
            let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
            gcall(c, RIDER_CREATE_FOCUS_BOX, [rider])?;
            let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
            gcall(c, RIDER_CREATE_RIDER_METRIX, [rider])?;
            gcall(c, AI_APPLY_PLAYER_RIDER_SETTINGS, [ai, player, i])?;
            let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
            wr32(c, rider.wrapping_add(RIDER_LOAD_WORD), 0);
            let rider = rd32(c, slot);
            gcall(c, RIDER_LOAD, [rider, 0])?;
            gcall(c, BE_RACE_SET_RIDER_SLOT, [rm, i, i])?;
            wr32(
                c,
                ai.wrapping_add(AI_PLAYERS).wrapping_add(i.wrapping_mul(4)),
                player,
            );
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
            (0, 0xffff_fffe)
        } else {
            (0xffff_fffe, 0)
        };
        let player = rd32(c, ai.wrapping_add(AI_PLAYERS));
        let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
        wr32(c, rider.wrapping_add(RIDER_CONTROLLER), first);
        let player = rd32(c, ai.wrapping_add(AI_PLAYERS + 4));
        let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
        wr32(c, rider.wrapping_add(RIDER_CONTROLLER), second);
    }
    gvcall(c, rm, 0xc, 1, &[rm])?;
    wr32(c, ai.wrapping_add(AI_HUMAN_COUNT), i);
    wr32(c, ai.wrapping_add(AI_FIRST_FREE), i);
    Ok(())
}

/// `void AI_CreateComputerRiders(AI *ai)` (0x129e20): create the computer riders up to the race's
/// rider count: for each missing one (from the first free slot) take its character, build a
/// `ComputerActorRider` (0x1a90 bytes) and put its rider in the slot with its index and
/// controller -1, move the character and pad to the interface, create its metrics, set its
/// attributes and difficulty, apply the AI rules, assign the race slot and record the actor.
/// Finally both interfaces update, the first free slot moves on and the ready flag is set.
pub fn ai_create_computer_riders(c: &mut Cpu, ai: u32) -> R<()> {
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    let rm = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    let iface = gcall(c, BE_GET_INTERFACE, [be, 1])?;
    let have = rd32(c, ai.wrapping_add(AI_COMPUTER_COUNT));
    let want = rd32(c, RACE_RIDER_COUNT);
    let mut left = want.wrapping_sub(have) as i32;
    let mut idx = rd32(c, ai.wrapping_add(AI_FIRST_FREE));
    if left > 0 {
        let mut slot = ai.wrapping_add(idx << 2).wrapping_add(AI_RIDERS);
        loop {
            let character = gcall(c, BE_PLAYER_GET_CHARACTER, [iface, idx])?;
            let mem = gcall(c, EA_MEM_ALLOC_NAMED, [0x1a90, 0x0045_7f30, 0x8000_0000, 0])?;
            let actor = gcall(c, COMPUTER_ACTOR_RIDER_CTOR, [mem, 1, 0])?;
            let rider = if actor == 0 {
                0
            } else {
                rd32(c, actor.wrapping_add(PLAYER_RIDER))
            };
            wr32(c, slot, rider);
            wr32(c, rider.wrapping_add(RIDER_INDEX), idx);
            left -= 1;
            gcall(c, BE_PLAYER_SET_PAD_INDEX, [iface, idx, 0xffff_ffff])?;
            gcall(c, BE_PLAYER_SET_CHARACTER, [iface, idx, character])?;
            gvcall(c, iface, 0xc, 1, &[])?;
            let rider = rd32(c, slot);
            slot = slot.wrapping_add(4);
            wr32(c, rider.wrapping_add(RIDER_CONTROLLER), 0xffff_ffff);
            let rider = rd32(c, actor.wrapping_add(PLAYER_RIDER));
            gcall(c, RIDER_CREATE_RIDER_METRIX, [rider])?;
            gcall(c, COMPUTER_SET_ATTRIBS_FOR_PEAK, [actor])?;
            gcall(c, COMPUTER_INIT_DIFFICULTY, [actor])?;
            gcall(c, AI_APPLY_COMPUTER_RIDER_SETTINGS, [ai, actor])?;
            gcall(c, BE_RACE_SET_RIDER_SLOT, [rm, idx, idx])?;
            idx = idx.wrapping_add(1);
            let n = rd32(c, ai.wrapping_add(AI_COMPUTER_COUNT));
            wr32(c, ai.wrapping_add(n << 2).wrapping_add(AI_COMPUTERS), actor);
            let n = rd32(c, ai.wrapping_add(AI_COMPUTER_COUNT));
            wr32(c, ai.wrapping_add(AI_COMPUTER_COUNT), n.wrapping_add(1));
            if left == 0 {
                break;
            }
        }
    }
    gvcall(c, rm, 0xc, 1, &[])?;
    gvcall(c, iface, 0xc, 1, &[])?;
    wr32(c, ai.wrapping_add(AI_FIRST_FREE), idx);
    wr32(c, ai.wrapping_add(AI_READY), 1);
    Ok(())
}

/// `void AI_ApplyPlayerRiderSettings(AI *ai, Player *obj, int i)` (0x12b498): the boost setting
/// from the option bits (global bit 3: 3; else global bit 0: 0; else the player's bit 5: 2; else
/// 1) and the boost meter reset, then the player's own bits: the full meter (3), the boost mode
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
    let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
    wr32(c, rider.wrapping_add(RIDER_BOOST_SETTING), setting);
    gcall(c, RIDER_RESET_BOOST_METER, [rider, setting])?;
    if (rd32(c, entry) >> 3) & 1 != 0 {
        let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
        wr32(c, rider.wrapping_add(RIDER_BOOST_METER), 0x3f80_0000);
    }
    if (rd32(c, OPTIONS + OPT_GLOBAL_BITS) as i32 >> 4) & 1 != 0 {
        let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
        wr32(c, rider.wrapping_add(RIDER_BOOST_MODE), 2);
    }
    if (rd32(c, entry) >> 4) & 1 != 0 {
        let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
        gcall(c, RIDER_SET_BOOST_ENABLED, [rider, 0])?;
    } else if (rd32(c, OPTIONS + OPT_GLOBAL_BITS) as i32 >> 1) & 1 != 0 {
        let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
        gcall(c, RIDER_SET_BOOST_ENABLED, [rider, 1])?;
    }
    if rd32(c, entry) & 1 != 0 {
        let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
        wr32(c, rider.wrapping_add(RIDER_FLAGS_B20), 2);
    }
    let handicap = gcall(c, BE_OPTION_GET_PLAYER_HANDICAP, [i])?;
    let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
    wr32(c, rider.wrapping_add(RIDER_HANDICAP), handicap);
    let module = gp_word(c, G_GAME);
    let owner = rd32(c, module.wrapping_add(MODULE_OWNER));
    gcall(c, BE_GET_INTERFACE, [owner, 7])?;
    if rd32(c, SPLIT) != 0 {
        if rd32(c, SPLIT + SPLIT_SECOND) != 0 {
            let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
            wr32(c, rider.wrapping_add(RIDER_FLAGS_B34), 8);
        }
    } else if (rd32(c, entry) >> 1) & 1 != 0 {
        let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
        wr32(c, rider.wrapping_add(RIDER_FLAGS_B34), 1);
    }
    let rider = rd32(c, obj.wrapping_add(PLAYER_RIDER));
    let metrix = rd32(c, rider.wrapping_add(RIDER_METRIX));
    if (rd32(c, entry) >> 2) & 1 != 0 {
        wr32(c, metrix.wrapping_add(METRIX_SCALE), 0x3f00_0000);
    }
    let score = rd32(c, entry.wrapping_add(OPT_SCORE));
    gcall(c, RIDER_METRIX_SET_BASE_SCORE, [metrix, score])?;
    Ok(())
}

// --- The wipeout state and sub-states. ---------------------------------------------------------

/// `RiderWipeoutState* RiderWipeoutState_ctor(this, bool inChrg)` (0x136980,
/// `cWipeoutMotion::cWipeoutMotion`): the rider base (`this + 0x70`, linked at `this + 0x40`)
/// when `inChrg`, its three vtable words, and, as a base sub-object, the copies of the script
/// object's vtable (0x48 bytes at the frame) and the rider's (0xb0 bytes at the frame `+ 0x50`)
/// with their `this` deltas moved by the sub-object offset; `this + 0x44` cleared; returns `this`.
pub fn rider_wipeout_state_ctor(c: &mut Cpu, this: u32, in_chrg: u32) -> R<u32> {
    // The old body's frame holds the vtable copies the rider base then points into.
    framed(c, WS_FRAME, |c, frame| {
        let link = this.wrapping_add(WS_RIDER_LINK);
        if in_chrg != 0 {
            let base = this.wrapping_add(WS_RIDER_AT);
            wr32(c, link, base);
            gcall(c, RIDER_CTOR, [base, in_chrg])?;
        }
        let rider = rd32(c, link);
        wr32(c, rider.wrapping_add(RB_VT_SCRIPT), VT_SCRIPT);
        let rider = rd32(c, link);
        wr32(c, rider.wrapping_add(RB_VT_SCRIPT_RIDER), VT_SCRIPT_RIDER);
        let rider = rd32(c, link);
        wr32(c, rider.wrapping_add(RB_VT_RIDER), VT_RIDER);
        if in_chrg == 0 {
            // The script object's vtable to the frame; the rider base points at it.
            copy_words(c, frame, VT_SCRIPT, VT_SCRIPT_BYTES);
            let rider = rd32(c, link);
            wr32(c, rider.wrapping_add(RB_VT_SCRIPT), frame);
            // The sub-object delta: this - (rider base - 0x70).
            let rider = rd32(c, link);
            let delta = this.wrapping_sub(rider.wrapping_sub(WS_RIDER_AT));
            let half = c.lhu(VT_SCRIPT.wrapping_add(VT_DELTA)) as u32;
            c.sh(
                frame.wrapping_add(VT_DELTA),
                half.wrapping_add(delta) as u64,
            );
            // The rider's vtable to the frame + 0x50, its delta moved the same way.
            let copy = frame.wrapping_add(WS_RIDER_VT_COPY);
            copy_words(c, copy, VT_RIDER, VT_RIDER_BYTES);
            let half = c.lhu(VT_RIDER.wrapping_add(VT_DELTA)) as u32;
            c.sh(copy.wrapping_add(VT_DELTA), half.wrapping_add(delta) as u64);
            let rider = rd32(c, link);
            wr32(c, rider.wrapping_add(RB_VT_RIDER), copy);
        }
        wr32(c, this.wrapping_add(WS_CLEARED), 0);
        Ok(this)
    })
}

/// `void RiderWipeoutSub_SwitchToAnimSetB(sub)` (0x12dcb0): the wipeout animation currently on
/// layer 2 moves to its second set: ids 0x16a..=0x173 to 0x175..=0x17e, 0x180..=0x183 to
/// 0x17b..=0x17e, the rest of the 26 stay; a rider with the wipeout flag (`+0x150`) equal to 1
/// always gets 0x17f. A changed animation is played with blend -1.0 and the speed is updated.
pub fn rider_wipeout_sub_switch_to_anim_set_b(c: &mut Cpu, sub: u32) -> R<()> {
    let rider = rd32(c, sub.wrapping_add(WIPEOUT_RIDER));
    let ctrl = rd32(c, rider.wrapping_add(RIDER_ANIM));
    let current = gcall(c, ANIM_GET_LAYER_ANIM_ID, [ctrl, 2])?;
    let rider = rd32(c, sub.wrapping_add(WIPEOUT_RIDER));
    let target = if rd32(c, rider.wrapping_add(RIDER_WIPEOUT_FLAG)) == 1 {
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
        let rider = rd32(c, sub.wrapping_add(WIPEOUT_RIDER));
        let ctrl = rd32(c, rider.wrapping_add(RIDER_ANIM));
        c.f[12] = BLEND_MINUS_ONE;
        gcall(c, ANIM_PLAY_ANIM, [ctrl, target, 0])?;
        gcall(c, WIPEOUT_SUB_UPDATE_ANIM_SPEED, [sub])?;
    }
    Ok(())
}

/// `void RiderWipeoutSub_PlayFinalAnim(sub)` (0x12e468): the wipeout animation on layer 2, when
/// it is one of 0x17b..=0x17f, is replaced by the matching final one (0x180..=0x184), played with
/// blend -1.0.
pub fn rider_wipeout_sub_play_final_anim(c: &mut Cpu, sub: u32) -> R<()> {
    let rider = rd32(c, sub.wrapping_add(WIPEOUT_RIDER));
    let ctrl = rd32(c, rider.wrapping_add(RIDER_ANIM));
    let current = gcall(c, ANIM_GET_LAYER_ANIM_ID, [ctrl, 2])?;
    let idx = current.wrapping_sub(0x17b);
    if idx < 5 {
        let rider = rd32(c, sub.wrapping_add(WIPEOUT_RIDER));
        let ctrl = rd32(c, rider.wrapping_add(RIDER_ANIM));
        c.f[12] = BLEND_MINUS_ONE;
        gcall(c, ANIM_PLAY_ANIM, [ctrl, 0x180 + idx, 0])?;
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

macro_rules! void_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_void(c, ra, r);
        }
    };
}

macro_rules! value_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done(c, ra, r);
        }
    };
}

value_adapter!(a_ai_ctor, ai_ctor, 0);
void_adapter!(a_ai_create_players, ai_create_players, 0);
void_adapter!(a_ai_create_computer_riders, ai_create_computer_riders, 0);
void_adapter!(
    a_ai_apply_player_rider_settings,
    ai_apply_player_rider_settings,
    0,
    1,
    2
);
value_adapter!(a_rider_wipeout_state_ctor, rider_wipeout_state_ctor, 0, 1);
void_adapter!(
    a_rider_wipeout_sub_switch_to_anim_set_b,
    rider_wipeout_sub_switch_to_anim_set_b,
    0
);
void_adapter!(
    a_rider_wipeout_sub_play_final_anim,
    rider_wipeout_sub_play_final_anim,
    0
);

fn a_ai_load_anim_data_sources(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ai_load_anim_data_sources(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use ssx3_ee_rt::cpu::sx;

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
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body(c)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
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
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            old,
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
        let mut humans = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
        if c.bus.read32(SPLIT) != 0 && (humans as i32) < 2 {
            humans = 2;
        }
        put32(c, RACE_HUMAN_COUNT, humans);
        let v = pick(r, &[0, 1, 2, 3, 4, 5]);
        put32(c, RACE_RIDER_COUNT, v);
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
                run(ssx3_ee::$shard::$gen, $adapter, $addr, SEEDS, &|$c, $r| {
                    $fix
                });
            }
        };
    }

    // --- AI_ctor. ------------------------------------------------------------------------------

    wrapped_v0!(old_ai_ctor, ssx3_ee::s00::f_001286a0__generated);
    wrapped_v0!(new_ai_ctor, a_ai_ctor);

    // Straight-line: the vtable words, the two allocations, the danger man and the cleared word;
    // the result (`this`) is compared through RAM.
    #[test]
    fn ai_ctor_boundary() {
        run(old_ai_ctor, new_ai_ctor, 0x0012_86a0, SEEDS, &|c, r| {
            fill(c, r, AI, 0x80);
            args(c, &[AI]);
        });
    }

    // --- AI_LoadAnimDataSources. ---------------------------------------------------------------

    // Straight-line (the loop runs once): the mount handle is read from the frame, which the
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
        }
    );

    // --- AI_CreatePlayers. ---------------------------------------------------------------------

    // Branches: no humans or a negative count (just the interface update), one to three players;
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
            args(c, &[AI]);
        }
    );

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

    wrapped_v0!(old_wipeout_ctor, ssx3_ee::s01::f_00136980__generated);
    wrapped_v0!(new_wipeout_ctor, a_rider_wipeout_state_ctor);

    // Branches: `inChrg` set (the rider base is built and linked) and clear (the link is the
    // fixture's rider base; the two vtable copies and the pointers into the frame). The copies
    // land in the stack window, which the oracle skips; the pointers stored in the rider base
    // (the frame addresses) and the result are compared.
    #[test]
    fn rider_wipeout_state_ctor_boundary() {
        run(
            old_wipeout_ctor,
            new_wipeout_ctor,
            0x0013_6980,
            SEEDS,
            &|c, r| {
                fill(c, r, STATE, 0x800);
                fill(c, r, RBASE, 0x400);
                let link = RBASE + 0x100 * (r.next_u32() % 4) + 0x70;
                put32(c, STATE + WS_RIDER_LINK, link);
                let in_chrg = pick(r, &[0, 1, 1, 0]);
                args(c, &[STATE, in_chrg]);
            },
        );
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

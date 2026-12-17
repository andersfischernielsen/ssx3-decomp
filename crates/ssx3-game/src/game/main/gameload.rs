//! `src/main/gameload.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::Unwound;
use crate::call::VSlot;
use crate::events::back_edge_unwinds;

pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw;

pub(crate) use crate::game::render::lightman::gp_2 as gp;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x0022_f6b0, game_module_load_world, "GameModule_LoadWorld")];

// ---------------------------------------------------------------------------
// GameModule_CheckPauseRequest (0x231840).

/// `gp` globals of the pause check.
pub(crate) mod pause {}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Game module.

/// `void *GameModule_GetTransitionMan(GameModule *self, int index)` (0x230698):
/// `self->transitions[index]` (word at `self + index*4 + 0x5c`).
pub fn game_module_get_transition_man(c: &mut Cpu) {
    const TRANSITIONS: u32 = 0x5c;
    c.cycles += 4;
    c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
    let slot = (c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32);
    c.g[A0][0] = sx(slot);
    c.g[V0][0] = Addr(slot).off(TRANSITIONS).lw(c);
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// App module.

// ---------------------------------------------------------------------------
// Simple screen/state constructors: install a vtable and zero some fields.

// ---------------------------------------------------------------------------
// GameModule_InvalidateFocus / GameStateResults_Exit / GameRand_Seed.

// ---------------------------------------------------------------------------
// Game states.

// ---------------------------------------------------------------------------
// Game loading and results.

// ---------------------------------------------------------------------------
// Game module reset.

// ---------------------------------------------------------------------------
// Game module and FE state entry points.

/// `void GameModule_Enter(self)` (0x230050): tear down the front-end, reset
/// the managers and set the game-entered flags.
pub fn game_module_enter(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 40;
        let frame = Frame::open(c, 0x20);
        c.g[V0][0] = Addr(gp(c, -0x848)).lw(c);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        let this = abi::arg(c, 0);
        c.g[S0][0] = sx(this);
        c.g[A0][0] = lw(c, V0, 0x8c);
        call_ptr(c, 0x0019_5d50, 0x0023_006c)?;
        c.g[A0][0] = lw(c, S0, 0x94);
        Addr(gp(c, -0x9e4)).sw(c, 0);
        call_ptr(c, 0x001f_30d8, 0x0023_0078)?;
        c.g[A0][0] = Addr(gp(c, -0x84c)).lw(c);
        call_ptr(c, 0x0027_8710, 0x0023_0080)?;
        c.g[A1][0] = Addr(gp(c, 0x1158)).lw(c);
        c.g[V0][0] = Addr(c.g[A1][0] as u32).off(4).lw(c);
        c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x88).lh(c);
        c.g[V1][0] = lw(c, V0, 0x8c);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0023_0098)?;
        c.g[A1][0] = Addr(gp(c, 0x1158)).lw(c);
        c.g[V0][0] = Addr(c.g[A1][0] as u32).off(4).lw(c);
        c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x20).lh(c);
        c.g[V1][0] = lw(c, V0, 0x24);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0023_00b0)?;
        c.g[A0][0] = Addr(gp(c, -0x854)).lw(c);
        call_ptr(c, 0x0036_9ff8, 0x0023_00b8)?;
        c.g[A0][0] = lw(c, S0, 0x10);
        call_ptr(c, 0x003a_67e0, 0x0023_00c0)?;
        c.g[A0][0] = Addr(gp(c, 0x21e4)).lw(c);
        call_ptr(c, 0x002b_68d0, 0x0023_00c8)?;
        c.g[A0][0] = Addr(gp(c, 0x410)).lw(c);
        call_ptr(c, 0x0028_67e8, 0x0023_00d0)?;
        c.g[V0][0] = 1;
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        Addr(gp(c, 0x12d8)).sw(c, c.g[V0][0]);
        Addr(gp(c, 0x1234)).sw(c, c.g[V0][0]);
        Addr(gp(c, 0x14e8)).sw(c, c.g[V0][0]);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// ModifierBlock_Save (0x353448)
// ---------------------------------------------------------------------------

/// `this = obj + vt[off].delta; v[func_reg] = vt[off].func; call` (the
/// game's virtual-call sequence: `lh a0`, `lw func`, `addu a0`, `jalr`).
pub(crate) fn vcall(
    c: &mut Cpu,
    obj: u64,
    vt: u64,
    off: u32,
    func_reg: usize,
    ret: u32,
) -> crate::call::Flow {
    let slot = VSlot::read(c, vt, off);
    c.g[func_reg][0] = slot.func;
    c.g[A0][0] = slot.this(obj);
    call_ptr(c, slot.func as u32, ret)
}

// ---------------------------------------------------------------------------
// AppModule_RenderFade (0x231d60)
// ---------------------------------------------------------------------------

/// The 2D render context (`*(gp - 0x854)`): its render-state stack pointer
/// (0x14-byte entries) and its vtable (+0x10d8).
pub(crate) const R2D_CTX_GP: u32 = 0x854;

pub(crate) const R2D_STATE_TOP: u32 = 0xe84;

// ---------------------------------------------------------------------------
// 0x00231348 GameModule_SaveState

pub(crate) mod game_module {}

// ---------------------------------------------------------------------------
// GameModule_Update (0x2306b8): the game module's per-frame update.

// D_004A5B64

// 0.9f

// D_004A2EEC

// D_004A28A4

// D_004A28A8

// D_004A289C

// D_004A28A0

// D_004A2EB8

// D_004A2A54

// D_004A2A50

// D_004A20CC

// D_004A5988

// D_004A3DD8

// ---------------------------------------------------------------------------
// LoadIndicator_Render (0x00231fc0)

// ---- GameModule_Load (0x22ebc8) --------------------------------------------

/// Entry address of `cGame_load`.
pub(crate) const GAME_LOAD_ENTRY: u32 = 0x0022_ebc8;

// Callees (all reached through the function table unless noted).
pub(crate) const LOAD_PROGRESS_BEGIN: u32 = 0x0031_7530;

pub(crate) const LOAD_PROGRESS_SET: u32 = 0x0031_7550;

pub(crate) const OPERATOR_NEW: u32 = 0x0031_7d70;

pub(crate) const BE_GET_BE: u32 = 0x0014_dc80;

pub(crate) const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// `cGame` fields (the object is `s1` throughout).
pub(crate) const GAME_WORLD: u32 = 0x10;

pub(crate) const GAME_AI: u32 = 0x0c;

pub(crate) const GAME_BX_NASH: u32 = 0x20;

pub(crate) const GAME_DEBUG_FONT: u32 = 0x24;

pub(crate) const GAME_REPLAY: u32 = 0x28;

pub(crate) const GAME_FX_LOADER: u32 = 0x2c;

pub(crate) const GAME_WSCRIPT_MAN: u32 = 0x30;

pub(crate) const GAME_PLAYBACK_MAN: u32 = 0x34;

pub(crate) const GAME_CROWD_MAN_2D: u32 = 0x38;

pub(crate) const GAME_CROWD_MAN_3D: u32 = 0x3c;

pub(crate) const GAME_MULTI_PARTICLE_MAN: u32 = 0x40;

pub(crate) const GAME_UI: u32 = 0x48;

pub(crate) const GAME_AI_VFX_MAN: u32 = 0x50;

pub(crate) const GAME_VFX_MAN: u32 = 0x54;

pub(crate) const GAME_STATS_MAN: u32 = 0x58;

pub(crate) const GAME_TRANSITION_MAN: u32 = 0x5c;

pub(crate) const GAME_CUTSCENE_TRANSITION_MAN: u32 = 0x64;

pub(crate) const GAME_SPLASH_MAN: u32 = 0x68;

pub(crate) const GAME_FLAG_MANAGER: u32 = 0x70;

pub(crate) const GAME_SNOW_FALL: u32 = 0x74;

pub(crate) const GAME_INPUT_SYNC: u32 = 0x7c;

pub(crate) const GAME_VIEW_MAN: u32 = 0x84;

pub(crate) const GAME_INSTANCE_MAN: u32 = 0x88;

pub(crate) const GAME_WORLD_LIGHT_MAN: u32 = 0x90;

pub(crate) const GAME_OCCLUSION_MAN: u32 = 0x8c;

pub(crate) const GAME_LOAD_INDICATOR: u32 = 0x94;

pub(crate) const GAME_STREAM_PAUSE: u32 = 0x98;

pub(crate) const GAME_IS_STREAM_PAUSED: u32 = 0x9c;

pub(crate) const GAME_FLUSH_STREAMER: u32 = 0xa0;

pub(crate) const GAME_MENU_SYS: u32 = 0xa4;

pub(crate) const GAME_TRACK_BIG_FILE: u32 = 0xa8;

pub(crate) const GAME_UPDATE_TICK: u32 = 0xac;

pub(crate) const GAME_BOX_TEXTURE_ID: u32 = 0x220;

/// `r` as the 32-bit address it holds.
#[inline(always)]
pub(crate) fn gml_r(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

/// `gp + off`.
#[inline(always)]
pub(crate) fn gml_gp(c: &Cpu, off: u32) -> u32 {
    gml_r(c, GP).wrapping_add(off)
}

/// `gp - off`.
#[inline(always)]
pub(crate) fn gml_gp_sub(c: &Cpu, off: u32) -> u32 {
    gml_r(c, GP).wrapping_sub(off)
}

/// `reg = sign_extend(value)`.
#[inline(always)]
pub(crate) fn gml_set(c: &mut Cpu, reg: usize, value: u32) {
    c.g[reg][0] = sx(value);
}

/// `operator new(size, name, flags, 0)` (`cMemMan_alloc`): result in `v0`.
pub(crate) fn gml_new(c: &mut Cpu, size: u32, name: u32, flags: u32, ret: u32) -> Flow {
    c.g[A0][0] = size as u64;
    gml_set(c, A1, name);
    c.g[A2][0] = flags as u64;
    c.g[A3][0] = 0;
    call_ptr(c, OPERATOR_NEW, ret)
}

/// `void cGame_load(cGame* self)` (0x22ebc8, "GameModule_Load"): builds every
/// manager of a race (stream pause, occlusion, world, lights, script, crowds,
/// particles, instances, the track and replay, the AI and playback, the view
/// manager, menus, transitions, flags, snow, audio, the UI engine with its HUD
/// state), then plays the replay set-up or loads the first state (10) and
/// waits for it. The progress bar is advanced after each group (13.2, 43.5,
/// 55, 93, 99). Returns nothing; `s1` is the game object throughout.
///
/// Entered at any other `pc` (a resume after a thread unwind), it runs the
/// generated body, which dispatches on `pc` itself.
pub fn game_module_load(c: &mut Cpu) {
    if c.pc != GAME_LOAD_ENTRY {
        return game_module_load_resume(c);
    }
    guest(c, game_module_load_body);
}

/// Native resume of `game_module_load` (converted from the `generated` body): any entry
/// other than 0x0022ebc8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn game_module_load_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0022ebc8 => {
                    c.cycles += 52;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S1][0] = c.g[A0][0];
                    c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x51c0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x38));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S2][0] = sx((c.g[GP][0] as u32).wrapping_add(0x2898));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S3][0] = 0x530000;
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S5][0] = sx((c.g[S1][0] as u32).wrapping_add(0x5c));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S6][0] = sx((c.g[S1][0] as u32).wrapping_add(0x68));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S7][0] = 0x480000;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[RA][0] = sx(0x0022ec24);
                    c.g[FP][0] = 0x480000;
                    call_ptr(c, 0x00317530, 0x0022ec24)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                    c.g[AT][0] = 0x422e0000;
                    c.mtc1(1, 12);
                    c.g[RA][0] = sx(0x0022ec38);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x38));
                    call_ptr(c, 0x00317550, 0x0022ec38)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x0022ec44);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    call_ptr(c, 0x00195de0, 0x0022ec44)?;
                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                    c.g[A1][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x10d8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x160));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x164));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0022ec60);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0022ec60)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x9c), 0u64);
                    c.g[RA][0] = sx(0x0022ec70);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xa0), 0u64);
                    call_ptr(c, 0x00278358, 0x0022ec70)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0xa8;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a58));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022ec88);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022ec88)?;
                    c.g[T1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[A0][0] = 0x1;
                    pc = 0x0022ec98;
                    continue;
                }
                0x0022ec98 => {
                    c.cycles += 4;
                    c.g[T0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = 0x1;
                    pc = 0x0022eca8;
                    continue;
                }
                0x0022eca8 => {
                    c.cycles += 4;
                    c.g[A2][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[A0][0] = 0x1;
                    pc = 0x0022ecb8;
                    continue;
                }
                0x0022ecb8 => {
                    c.cycles += 7;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                    let t = c.g[A0][0] != c.g[T1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x14));
                    if t {
                        if back_edge_unwinds(c, 0x0022ecb8) {
                            return Ok(());
                        }
                        pc = 0x0022ecb8;
                        continue;
                    }
                    pc = 0x0022ecd4;
                    continue;
                }
                0x0022ecd4 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[A2][0];
                    let t = c.g[A0][0] != c.g[T1][0];
                    c.g[V1][0] = c.g[A1][0];
                    if t {
                        if back_edge_unwinds(c, 0x0022eca8) {
                            return Ok(());
                        }
                        pc = 0x0022eca8;
                        continue;
                    }
                    pc = 0x0022ece0;
                    continue;
                }
                0x0022ece0 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[T0][0];
                    let t = c.g[A0][0] != c.g[T1][0];
                    c.g[V1][0] = c.g[A3][0];
                    if t {
                        if back_edge_unwinds(c, 0x0022ec98) {
                            return Ok(());
                        }
                        pc = 0x0022ec98;
                        continue;
                    }
                    pc = 0x0022ecec;
                    continue;
                }
                0x0022ecec => {
                    c.cycles += 21;
                    c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xa0), 0u64);
                    c.g[RA][0] = sx(0x0022ecfc);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xa4), 0u64);
                    call_ptr(c, 0x0014dc80, 0x0022ecfc)?;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0022ed08);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x0022ed08)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x84;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4ab8));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022ed20);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022ed20)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4aa8));
                    c.g[RA][0] = sx(0x0022ed34);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x003915e8, 0x0022ed34)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
                    let t = c.g[A0][0] == 0u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x24), c.g[V0][0]);
                    if t {
                        pc = 0x0022ed48;
                        continue;
                    }
                    pc = 0x0022ed40;
                    continue;
                }
                0x0022ed40 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0022ed48);
                    call_ptr(c, 0x00258448, 0x0022ed48)?;
                    pc = 0x0022ed48;
                    continue;
                }
                0x0022ed48 => {
                    c.cycles += 143;
                    c.g[RA][0] = sx(0x0022ed50);
                    call_ptr(c, 0x0014dc80, 0x0022ed50)?;
                    c.g[A1][0] = 0x9;
                    c.g[RA][0] = sx(0x0022ed5c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x0022ed5c)?;
                    c.g[RA][0] = sx(0x0022ed64);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014bd98, 0x0022ed64)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0022ed70);
                    c.g[A1][0] = 0x9;
                    call_ptr(c, 0x003549e0, 0x0022ed70)?;
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x0022ed7c);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x00355260, 0x0022ed7c)?;
                    c.g[A0][0] = 0x4c0000;
                    c.g[RA][0] = sx(0x0022ed88);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5830));
                    call_ptr(c, 0x0016c918, 0x0022ed88)?;
                    c.g[RA][0] = sx(0x0022ed90);
                    call_ptr(c, 0x00242d10, 0x0022ed90)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a90));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x114;
                    c.g[RA][0] = sx(0x0022edac);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x98), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022edac)?;
                    c.g[RA][0] = sx(0x0022edb4);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00242500, 0x0022edb4)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a60));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x18;
                    c.g[RA][0] = sx(0x0022edd0);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8c), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022edd0)?;
                    c.g[RA][0] = sx(0x0022edd8);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x003a6688, 0x0022edd8)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a80));
                    c.g[A0][0] = 0x32a0;
                    c.g[RA][0] = sx(0x0022edf4);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022edf4)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0022ee00);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x002f5180, 0x0022ee00)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a70));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x498;
                    c.g[RA][0] = sx(0x0022ee1c);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x90), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022ee1c)?;
                    c.g[RA][0] = sx(0x0022ee24);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x003087d0, 0x0022ee24)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a60));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x2720;
                    c.g[RA][0] = sx(0x0022ee40);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022ee40)?;
                    c.g[RA][0] = sx(0x0022ee48);
                    c.g[A0][0] = c.g[V0][0];
                    Callee {
                        addr: 0x00229180,
                        f: ee::s05::CrowdMan2d_ctor,
                    }
                    .call(c, 0x0022ee48)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a50));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x9c4;
                    c.g[RA][0] = sx(0x0022ee64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x38), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022ee64)?;
                    c.g[RA][0] = sx(0x0022ee6c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00343a68, 0x0022ee6c)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a40));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x10;
                    c.g[RA][0] = sx(0x0022ee88);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x3c), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022ee88)?;
                    c.g[RA][0] = sx(0x0022ee90);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x003579c8, 0x0022ee90)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a28));
                    c.g[A0][0] = 0x10;
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0022eeac);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022eeac)?;
                    c.g[A1][0] = 0x80;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0022eebc);
                    c.g[A2][0] = 0x40;
                    call_ptr(c, 0x00351030, 0x0022eebc)?;
                    c.g[A0][0] = 0x500000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x88), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0022eecc);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x47f8));
                    call_ptr(c, 0x0038acd0, 0x0022eecc)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x6580));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0022eee4);
                    c.g[A0][0] = 0x10;
                    call_ptr(c, 0x00317d70, 0x0022eee4)?;
                    c.g[RA][0] = sx(0x0022eeec);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x001f30c0, 0x0022eeec)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a68));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x8;
                    c.g[RA][0] = sx(0x0022ef08);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x94), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022ef08)?;
                    c.g[RA][0] = sx(0x0022ef10);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00316898, 0x0022ef10)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xa8), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0022ef1c);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x0022f6b0, 0x0022ef1c)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a70));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0022ef34);
                    c.g[A0][0] = 0x688;
                    call_ptr(c, 0x00317d70, 0x0022ef34)?;
                    c.g[RA][0] = sx(0x0022ef3c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0026efb8, 0x0022ef3c)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a18));
                    c.g[A0][0] = 0x1;
                    c.g[RA][0] = sx(0x0022ef58);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x28), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022ef58)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0022ef64);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x002dbd10, 0x0022ef64)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x2c), c.g[V0][0]);
                    c.g[A1][0] = 0x7;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x0022ef78);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0022ef78)?;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4b30));
                    if t {
                        pc = 0x0022efe8;
                        continue;
                    }
                    pc = 0x0022ef84;
                    continue;
                }
                0x0022ef84 => {
                    c.cycles += 25;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
                    c.g[A1][0] = 0x480000;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4a08));
                    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x120));
                    c.cvt_s_w(1, 1);
                    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x14));
                    c.g[A0][0] = 0x44;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.mul_s(1, 1, 2);
                    c.add_s(0, 0, 1);
                    c.div_s(0, 0, 2);
                    c.cvt_w_s(1, 0);
                    c.mfc1(16, 1);
                    c.g[RA][0] = sx(0x0022efcc);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2));
                    call_ptr(c, 0x00317d70, 0x0022efcc)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0022efe0);
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x120));
                    call_ptr(c, 0x00237060, 0x0022efe0)?;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x7c), c.g[V0][0]);
                    if t {
                        pc = 0x0022eff8;
                        continue;
                    }
                    pc = 0x0022efe8;
                    continue;
                }
                0x0022efe8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0022eff0);
                    call_ptr(c, 0x003177f0, 0x0022eff0)?;
                    c.g[RA][0] = sx(0x0022eff8);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00237cb0, 0x0022eff8)?;
                    pc = 0x0022eff8;
                    continue;
                }
                0x0022eff8 => {
                    c.cycles += 14;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a78));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f010);
                    c.g[A0][0] = 0xd0;
                    call_ptr(c, 0x00317d70, 0x0022f010)?;
                    c.g[RA][0] = sx(0x0022f018);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x001286a0, 0x0022f018)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[A1][0] as u32;
                    c.g[RA][0] = sx(0x0022f030);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0022f030)?;
                    pc = 0x0022f030;
                    continue;
                }
                0x0022f030 => {
                    c.cycles += 24;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                    c.g[AT][0] = 0x425c0000;
                    c.mtc1(1, 12);
                    c.g[RA][0] = sx(0x0022f044);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x38));
                    call_ptr(c, 0x00317550, 0x0022f044)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x20000000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x49f8));
                    c.g[RA][0] = sx(0x0022f05c);
                    c.g[A0][0] = 0x7c;
                    call_ptr(c, 0x00317d70, 0x0022f05c)?;
                    c.g[A1][0] = 0x28;
                    c.g[RA][0] = sx(0x0022f068);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0026c458, 0x0022f068)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                    c.g[RA][0] = sx(0x0022f074);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x34), c.g[V0][0]);
                    call_ptr(c, 0x0026f180, 0x0022f074)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0x5;
                    c.g[RA][0] = sx(0x0022f084);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0022f084)?;
                    c.g[S4][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1ec8));
                    let t = c.g[S4][0] == 0u64;
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x0022f184;
                        continue;
                    }
                    pc = 0x0022f090;
                    continue;
                }
                0x0022f090 => {
                    c.cycles += 17;
                    c.g[RA][0] = sx(0x0022f098);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x00128958, 0x0022f098)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[S0][0] = 0x530000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5bc8));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                    c.g[RA][0] = sx(0x0022f0b0);
                    c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x4a));
                    call_ptr(c, 0x00238160, 0x0022f0b0)?;
                    c.g[RA][0] = sx(0x0022f0b8);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x001526d0, 0x0022f0b8)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[RA][0] = sx(0x0022f0c4);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x0012bac0, 0x0022f0c4)?;
                    c.g[V1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = 0x4;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[A0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x4a));
                    if t {
                        pc = 0x0022f148;
                        continue;
                    }
                    pc = 0x0022f0d4;
                    continue;
                }
                0x0022f0d4 => {
                    c.cycles += 3;
                    c.g[A1][0] = 0x5;

                    if c.g[V1][0] != c.g[A1][0] {
                        c.g[V0][0] = 0x6;
                        pc = 0x0022f0e8;
                        continue;
                    }
                    pc = 0x0022f0e0;
                    continue;
                }
                0x0022f0e0 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x0022f148;
                        continue;
                    }
                    pc = 0x0022f0e8;
                    continue;
                }
                0x0022f0e8 => {
                    c.cycles += 2;

                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0022f0fc;
                        continue;
                    }
                    pc = 0x0022f0f0;
                    continue;
                }
                0x0022f0f0 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[A1][0];

                    if t {
                        pc = 0x0022f148;
                        continue;
                    }
                    pc = 0x0022f0f8;
                    continue;
                }
                0x0022f0f8 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0022f0fc;
                    continue;
                }
                0x0022f0fc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x80));
                    let t = c.g[V0][0] != 0u64;

                    if t {
                        pc = 0x0022f148;
                        continue;
                    }
                    pc = 0x0022f108;
                    continue;
                }
                0x0022f108 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != 0u64;

                    if t {
                        pc = 0x0022f120;
                        continue;
                    }
                    pc = 0x0022f110;
                    continue;
                }
                0x0022f110 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0022f118);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00128998, 0x0022f118)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    if t {
                        pc = 0x0022f12c;
                        continue;
                    }
                    pc = 0x0022f120;
                    continue;
                }
                0x0022f120 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0022f128);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00128998, 0x0022f128)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0022f12c;
                    continue;
                }
                0x0022f12c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8c), 0u64);
                    if t {
                        pc = 0x0022f148;
                        continue;
                    }
                    pc = 0x0022f134;
                    continue;
                }
                0x0022f134 => {
                    c.cycles += 1;
                    pc = 0x0022f138;
                    continue;
                }
                0x0022f138 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0022f140);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x001296f8, 0x0022f140)?;
                    c.g[RA][0] = sx(0x0022f148);
                    c.g[A0][0] = 0x1;
                    call_ptr(c, 0x003e52b0, 0x0022f148)?;
                    pc = 0x0022f148;
                    continue;
                }
                0x0022f148 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0022f150);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012a180, 0x0022f150)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x0022f138) {
                            return Ok(());
                        }
                        pc = 0x0022f138;
                        continue;
                    }
                    pc = 0x0022f158;
                    continue;
                }
                0x0022f158 => {
                    c.cycles += 11;
                    c.g[RA][0] = sx(0x0022f160);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x00270ef8, 0x0022f160)?;
                    c.g[RA][0] = sx(0x0022f168);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x001526d0, 0x0022f168)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                    c.g[RA][0] = sx(0x0022f174);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x00271758, 0x0022f174)?;
                    c.g[RA][0] = sx(0x0022f17c);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x00270f18, 0x0022f17c)?;
                    c.g[RA][0] = sx(0x0022f184);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x00152728, 0x0022f184)?;
                    pc = 0x0022f184;
                    continue;
                }
                0x0022f184 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x49e8));
                    if t {
                        pc = 0x0022f1ac;
                        continue;
                    }
                    pc = 0x0022f190;
                    continue;
                }
                0x0022f190 => {
                    c.cycles += 7;
                    c.g[A0][0] = 0x38;
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0022f1a0);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022f1a0)?;
                    c.g[A0][0] = c.g[V0][0];
                    let t = true;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x0022f1c8;
                        continue;
                    }
                    pc = 0x0022f1ac;
                    continue;
                }
                0x0022f1ac => {
                    c.cycles += 7;
                    c.g[A0][0] = 0x38;
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0022f1bc);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022f1bc)?;
                    c.g[V1][0] = 0x530000;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5bfc));
                    pc = 0x0022f1c8;
                    continue;
                }
                0x0022f1c8 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0022f1d0);
                    Callee {
                        addr: 0x0022e3b8,
                        f: ee::s05::GameViewMan_ctor,
                    }
                    .call(c, 0x0022f1d0)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x84), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4b30));
                    if t {
                        pc = 0x0022f20c;
                        continue;
                    }
                    pc = 0x0022f1e0;
                    continue;
                }
                0x0022f1e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = 0x4a0000;
                    if t {
                        pc = 0x0022f210;
                        continue;
                    }
                    pc = 0x0022f1ec;
                    continue;
                }
                0x0022f1ec => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x0022f200;
                        continue;
                    }
                    pc = 0x0022f1fc;
                    continue;
                }
                0x0022f1fc => {
                    c.cycles += 1;
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                    pc = 0x0022f200;
                    continue;
                }
                0x0022f200 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x0022f20c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    call_ptr(c, 0x0015edc8, 0x0022f20c)?;
                    pc = 0x0022f20c;
                    continue;
                }
                0x0022f20c => {
                    c.cycles += 1;
                    c.g[A1][0] = 0x4a0000;
                    pc = 0x0022f210;
                    continue;
                }
                0x0022f210 => {
                    c.cycles += 36;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a80));
                    c.g[RA][0] = sx(0x0022f224);
                    c.g[A0][0] = 0x68;
                    call_ptr(c, 0x00317d70, 0x0022f224)?;
                    c.g[RA][0] = sx(0x0022f22c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x002cc018, 0x0022f22c)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = 0x480000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xa4), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x49d8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x58), c.g[V1][0]);
                    c.g[A1][0] = 0x100;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xa4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xb0));
                    c.g[RA][0] = sx(0x0022f258);
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x5c), c.g[V0][0]);
                    call_ptr(c, 0x003e18c8, 0x0022f258)?;
                    c.g[T2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                    c.g[A2][0] = 0x4a0000;
                    c.g[V1][0] = c.lw((c.g[T2][0] as u32).wrapping_add(0x10d8));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2a88));
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x170));
                    c.g[T0][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x174));
                    c.g[T1][0] = 0xffffffffffffffff;
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0022f290);
                    c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0022f290)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xa4));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x220), c.g[V0][0]);
                    let t = c.g[S0][0] == 0u64;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x60), c.g[V0][0]);
                    if t {
                        pc = 0x0022f2a8;
                        continue;
                    }
                    pc = 0x0022f2a0;
                    continue;
                }
                0x0022f2a0 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0022f2a8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317e98, 0x0022f2a8)?;
                    pc = 0x0022f2a8;
                    continue;
                }
                0x0022f2a8 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                    c.g[S3][0] = c.g[S6][0];
                    c.g[AT][0] = 0x42ba0000;
                    c.mtc1(1, 12);
                    c.g[S2][0] = c.g[S5][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[RA][0] = sx(0x0022f2c8);
                    c.g[S0][0] = 0u64;
                    call_ptr(c, 0x00317550, 0x0022f2c8)?;
                    pc = 0x0022f2c8;
                    continue;
                }
                0x0022f2c8 => {
                    c.cycles += 26;
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x84;
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x49c0));
                    c.g[RA][0] = sx(0x0022f2dc);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022f2dc)?;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0022f2ec);
                    c.g[A1][0] = 0x3;
                    call_ptr(c, 0x002e4228, 0x0022f2ec)?;
                    c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = 0x1030;
                    c.g[V0][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x49b0));
                    c.g[RA][0] = sx(0x0022f308);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022f308)?;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x0022f320);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002f3550, 0x0022f320)?;
                    c.sw(c.g[S3][0] as u32, c.g[V0][0]);
                    c.g[V0][0] = (c.g[S0][0] < 0x2u64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0022f2c8) {
                            return Ok(());
                        }
                        pc = 0x0022f2c8;
                        continue;
                    }
                    pc = 0x0022f330;
                    continue;
                }
                0x0022f330 => {
                    c.cycles += 126;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x49a0));
                    c.g[RA][0] = sx(0x0022f348);
                    c.g[A0][0] = 0x48;
                    call_ptr(c, 0x00317d70, 0x0022f348)?;
                    c.g[A1][0] = 0x3;
                    c.g[RA][0] = sx(0x0022f354);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x002ea670, 0x0022f354)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4988));
                    c.g[A0][0] = 0x1718;
                    c.g[RA][0] = sx(0x0022f370);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x64), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022f370)?;
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x0022f37c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0034c428, 0x0022f37c)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4978));
                    c.g[A0][0] = 0x60;
                    c.g[RA][0] = sx(0x0022f398);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x70), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022f398)?;
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x0022f3a4);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x002e5920, 0x0022f3a4)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x410));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xac), 0u64);
                    c.g[RA][0] = sx(0x0022f3b4);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x74), c.g[V0][0]);
                    call_ptr(c, 0x002862a8, 0x0022f3b4)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                    c.g[AT][0] = 0x42c60000;
                    c.mtc1(1, 12);
                    c.g[RA][0] = sx(0x0022f3c8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x38));
                    call_ptr(c, 0x00317550, 0x0022f3c8)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4968));
                    c.g[RA][0] = sx(0x0022f3e0);
                    c.g[A0][0] = 0x70;
                    call_ptr(c, 0x00317d70, 0x0022f3e0)?;
                    c.g[RA][0] = sx(0x0022f3e8);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00397b08, 0x0022f3e8)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = 0x480000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x48), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x4958));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8c));
                    c.g[A0][0] = 0x480000;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x4958));
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(6, c.g[V1][0] as u32);
                    c.g[A3][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x9));
                    c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(6, c.g[SP][0] as u32);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x9), c.g[V0][0]);
                    c.g[A2][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0xa));
                    c.sb((c.g[SP][0] as u32).wrapping_add(0xa), c.g[A2][0]);
                    c.g[RA][0] = sx(0x0022f438);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));
                    call_ptr(c, 0x00397c40, 0x0022f438)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x1c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4948));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f450);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022f450)?;
                    c.g[V1][0] = 0x470000;
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2e30));
                    c.sb((c.g[V0][0] as u32).wrapping_add(0x4), 0u64);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    c.g[A1][0] = 0x480000;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x18), 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4938));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xc), 0u64);
                    c.g[A2][0] = 0u64;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[A3][0] = 0u64;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), 0u64);
                    c.g[A0][0] = 0x8;
                    c.g[RA][0] = sx(0x0022f490);
                    c.sw((c.g[T0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022f490)?;
                    c.g[RA][0] = sx(0x0022f498);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x001a2f38, 0x0022f498)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A3][0] = 0u64;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4928));
                    c.g[A0][0] = 0xc98;
                    c.g[A2][0] = 0u64;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x88));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0022f4c8);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    call_ptr(c, 0x00317d70, 0x0022f4c8)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0022f4d8);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x001e9a30, 0x0022f4d8)?;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                    c.g[A0][0] = 0xffffffffffffc0ff;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] | 0x500;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0022f4fc);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f238, 0x0022f4fc)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x204), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x1fc), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x200), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x20c), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x208), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x218), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x214), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x210), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x21c), 0u64);
                    let t = c.g[S4][0] == 0u64;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x488), c.g[S1][0]);
                    if t {
                        pc = 0x0022f540;
                        continue;
                    }
                    pc = 0x0022f528;
                    continue;
                }
                0x0022f528 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                    c.g[RA][0] = sx(0x0022f534);
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x394));
                    call_ptr(c, 0x0026f898, 0x0022f534)?;
                    c.g[A0][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = 0x10;
                    if t {
                        pc = 0x0022f598;
                        continue;
                    }
                    pc = 0x0022f540;
                    continue;
                }
                0x0022f540 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0022f54c);
                    c.g[A1][0] = 0xa;
                    call_ptr(c, 0x00231278, 0x0022f54c)?;
                    pc = 0x0022f550;
                    continue;
                }
                0x0022f550 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0022f558);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00230f40, 0x0022f558)?;
                    c.g[RA][0] = sx(0x0022f560);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5398, 0x0022f560)?;
                    c.g[RA][0] = sx(0x0022f568);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x002312d8, 0x0022f568)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
                    if t {
                        if back_edge_unwinds(c, 0x0022f550) {
                            return Ok(());
                        }
                        pc = 0x0022f550;
                        continue;
                    }
                    pc = 0x0022f570;
                    continue;
                }
                0x0022f570 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] == 0u64;
                    c.g[V0][0] = 0x530000;
                    if t {
                        pc = 0x0022f584;
                        continue;
                    }
                    pc = 0x0022f578;
                    continue;
                }
                0x0022f578 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0022f580);
                    call_ptr(c, 0x002586b0, 0x0022f580)?;
                    c.g[V0][0] = 0x530000;
                    pc = 0x0022f584;
                    continue;
                }
                0x0022f584 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    let t = c.g[V1][0] != 0u64;
                    c.g[A0][0] = c.g[S1][0];
                    if t {
                        pc = 0x0022f5ac;
                        continue;
                    }
                    pc = 0x0022f594;
                    continue;
                }
                0x0022f594 => {
                    c.cycles += 1;
                    c.g[A1][0] = 0xa;
                    pc = 0x0022f598;
                    continue;
                }
                0x0022f598 => {
                    c.cycles += 5;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f5a4);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00231250, 0x0022f5a4)?;
                    let t = true;
                    c.g[A1][0] = 0x480000;
                    if t {
                        pc = 0x0022f5c0;
                        continue;
                    }
                    pc = 0x0022f5ac;
                    continue;
                }
                0x0022f5ac => {
                    c.cycles += 5;
                    c.g[A1][0] = 0xa;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f5bc);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00231250, 0x0022f5bc)?;
                    c.g[A1][0] = 0x480000;
                    pc = 0x0022f5c0;
                    continue;
                }
                0x0022f5c0 => {
                    c.cycles += 59;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4918));
                    c.g[RA][0] = sx(0x0022f5d4);
                    c.g[A0][0] = 0x14;
                    call_ptr(c, 0x00317d70, 0x0022f5d4)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x6;
                    c.g[RA][0] = sx(0x0022f5e4);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00354648, 0x0022f5e4)?;
                    c.g[V1][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x34a0));
                    c.g[RA][0] = sx(0x0022f5f4);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    call_ptr(c, 0x002f0390, 0x0022f5f4)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x50), c.g[S0][0]);
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4900));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0022f614);
                    c.g[A0][0] = 0x14;
                    call_ptr(c, 0x00317d70, 0x0022f614)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x3;
                    c.g[RA][0] = sx(0x0022f624);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00354648, 0x0022f624)?;
                    c.g[V1][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2f90));
                    c.g[RA][0] = sx(0x0022f634);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    call_ptr(c, 0x002f0510, 0x0022f634)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[S0][0]);
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48e8));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0022f654);
                    c.g[A0][0] = 0x14;
                    call_ptr(c, 0x00317d70, 0x0022f654)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x4;
                    c.g[RA][0] = sx(0x0022f664);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00354648, 0x0022f664)?;
                    c.g[V1][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x3518));
                    c.g[RA][0] = sx(0x0022f674);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    call_ptr(c, 0x002d2100, 0x0022f674)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x58), c.g[S0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0022ebc8, 0x0022f6ac);
                    return Ok(());
                }
            }
        }
    });
}

pub(crate) fn game_module_load_body(c: &mut Cpu) -> Flow {
    // 0x22ebc8: frame, saves, first progress steps, locale, script engine.
    c.cycles += 52;
    let frame = Frame::open(c, 0xb0);
    c.g[V0][0] = c.lw(gml_gp(c, 0x2a74));
    frame.save(c, S1, 0x90);
    c.g[S1][0] = c.g[A0][0];
    c.lwc1(12, gml_gp_sub(c, 0x51c0));
    frame.save(c, S0, 0xa0);
    gml_set(c, A0, gml_r(c, V0).wrapping_add(0x38));
    frame.save(c, S2, 0x80);
    gml_set(c, S0, gml_r(c, S1).wrapping_add(GAME_BX_NASH));
    frame.save(c, S3, 0x70);
    gml_set(c, S2, gml_gp(c, 0x2898));
    frame.save(c, S5, 0x50);
    c.g[S3][0] = 0x530000;
    frame.save(c, S6, 0x40);
    gml_set(c, S5, gml_r(c, S1).wrapping_add(GAME_TRANSITION_MAN));
    frame.save(c, S7, 0x30);
    gml_set(c, S6, gml_r(c, S1).wrapping_add(GAME_SPLASH_MAN));
    frame.save(c, FP, 0x20);
    c.g[S7][0] = 0x480000;
    frame.save(c, S4, 0x60);
    frame.save_ra(c, 0x10);
    c.g[FP][0] = 0x480000;
    call_ptr(c, LOAD_PROGRESS_BEGIN, 0x0022_ec24)?; // (appman + 0x38, 13.2)
    c.g[A0][0] = c.lw(gml_gp(c, 0x2a74));
    c.g[AT][0] = 0x422e_0000;
    c.mtc1(1, 12);
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x38));
    call_ptr(c, LOAD_PROGRESS_SET, 0x0022_ec38)?; // 43.5
    c.g[V0][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[A0][0] = c.lw(gml_r(c, V0).wrapping_add(0x8c));
    call_ptr(c, 0x0019_5de0, 0x0022_ec44)?; // locale
                                            // Graphics manager virtual (slot at +0x160/+0x164 of its vtable).
    c.g[A2][0] = c.lw(gml_gp_sub(c, 0x854));
    c.g[A1][0] = 0;
    c.g[V0][0] = c.lw(gml_r(c, A2).wrapping_add(0x10d8));
    c.g[A0][0] = c.lh(gml_r(c, V0).wrapping_add(0x160));
    c.g[V1][0] = c.lw(gml_r(c, V0).wrapping_add(0x164));
    let method = gml_r(c, V1);
    gml_set(c, A0, gml_r(c, A2).wrapping_add(gml_r(c, A0)));
    call_ptr(c, method, 0x0022_ec60)?;
    c.g[A0][0] = c.lw(gml_gp_sub(c, 0x84c));
    c.sw(gml_r(c, S1).wrapping_add(GAME_IS_STREAM_PAUSED), 0);
    c.sw(gml_r(c, S1).wrapping_add(GAME_FLUSH_STREAMER), 0);
    call_ptr(c, 0x0027_8358, 0x0022_ec70)?; // cSSXScriptEngine_Load
                                            // The 168-byte grid ("Nash"): `new` result in v0.
    gml_new(c, 0xa8, 0x4a_0000u32.wrapping_add(0x2a58), 0, 0x0022_ec88)?;
    c.g[T1][0] = u64::MAX;
    c.g[V1][0] = c.g[V0][0];
    c.g[A0][0] = 1;

    // The grid constructor (inlined): three nested one-pass loops that clear
    // 0x14-byte entries. The state lives in registers; every back edge checks
    // for events (an unwind resumes at the loop head).
    let mut head = 0x0022_ec98u32;
    loop {
        match head {
            0x0022_ec98 => {
                c.cycles += 4;
                gml_set(c, T0, gml_r(c, A0).wrapping_sub(1));
                gml_set(c, A3, gml_r(c, V1).wrapping_add(0x50));
                c.g[A0][0] = 1;
                head = 0x0022_eca8;
            }
            0x0022_eca8 => {
                c.cycles += 4;
                gml_set(c, A2, gml_r(c, A0).wrapping_sub(1));
                gml_set(c, A1, gml_r(c, V1).wrapping_add(0x28));
                c.g[A0][0] = 1;
                head = 0x0022_ecb8;
            }
            0x0022_ecb8 => {
                c.cycles += 7;
                c.sw(gml_r(c, V1).wrapping_add(0x10), 0);
                gml_set(c, A0, gml_r(c, A0).wrapping_sub(1));
                let again = c.g[A0][0] != c.g[T1][0];
                gml_set(c, V1, gml_r(c, V1).wrapping_add(0x14));
                if again {
                    if back_edge_unwinds(c, 0x0022_ecb8) {
                        return Ok(());
                    }
                    head = 0x0022_ecb8;
                } else {
                    head = 0x0022_ecd4;
                }
            }
            0x0022_ecd4 => {
                c.cycles += 3;
                c.g[A0][0] = c.g[A2][0];
                let again = c.g[A0][0] != c.g[T1][0];
                c.g[V1][0] = c.g[A1][0];
                if again {
                    if back_edge_unwinds(c, 0x0022_eca8) {
                        return Ok(());
                    }
                    head = 0x0022_eca8;
                } else {
                    head = 0x0022_ece0;
                }
            }
            0x0022_ece0 => {
                c.cycles += 3;
                c.g[A0][0] = c.g[T0][0];
                let again = c.g[A0][0] != c.g[T1][0];
                c.g[V1][0] = c.g[A3][0];
                if again {
                    if back_edge_unwinds(c, 0x0022_ec98) {
                        return Ok(());
                    }
                    head = 0x0022_ec98;
                } else {
                    break;
                }
            }
            _ => unreachable!(),
        }
    }

    // 0x22ecec: register the grid, debug font, game comm.
    c.cycles += 21;
    c.sw(gml_r(c, S0), c.g[V0][0]); // self->BXNash = grid
    c.sw(gml_r(c, V0).wrapping_add(0xa0), 0);
    c.sw(gml_r(c, V0).wrapping_add(0xa4), 0);
    call_ptr(c, BE_GET_BE, 0x0022_ecfc)?;
    c.g[A1][0] = 0;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, BE_GET_INTERFACE, 0x0022_ed08)?; // interface 0
    gml_new(c, 0x84, 0x48_0000u32.wrapping_sub(0x4ab8), 0, 0x0022_ed20)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A0][0] = c.g[V0][0];
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4aa8));
    c.g[A2][0] = 0;
    call_ptr(c, 0x0039_15e8, 0x0022_ed34)?; // cFont_cFont (debug font)
    c.g[A0][0] = c.lw(gml_gp_sub(c, 0x204)); // cGameComm_mGameComm
    let no_game_comm = c.g[A0][0] == 0;
    c.sw(gml_r(c, S1).wrapping_add(GAME_DEBUG_FONT), c.g[V0][0]);
    if !no_game_comm {
        c.cycles += 2; // 0x22ed40
        call_ptr(c, 0x0025_8448, 0x0022_ed48)?; // cGameComm_syncGame
    }

    // 0x22ed48: stream, occlusion, world, lights, scripts, crowds, particles.
    c.cycles += 143;
    call_ptr(c, BE_GET_BE, 0x0022_ed50)?;
    c.g[A1][0] = 9;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, BE_GET_INTERFACE, 0x0022_ed5c)?;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0014_bd98, 0x0022_ed64)?;
    c.g[A0][0] = c.g[S2][0]; // the bucket manager (gp + 0x2898)
    c.g[A1][0] = 9;
    call_ptr(c, 0x0035_49e0, 0x0022_ed70)?; // cBucketMan_init
    c.g[A1][0] = 1;
    c.g[A0][0] = c.g[S2][0];
    call_ptr(c, 0x0035_5260, 0x0022_ed7c)?; // cBucketMan_setsortflag
    c.g[A0][0] = 0x4c_0000;
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x5830));
    call_ptr(c, 0x0016_c918, 0x0022_ed88)?; // cCameraTriggerMan_init
    call_ptr(c, 0x0024_2d10, 0x0022_ed90)?; // cStreamPause_construct
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a90));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x114;
    c.sw(gml_r(c, S1).wrapping_add(GAME_STREAM_PAUSE), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_edac)?; // OcclusionMan
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0024_2500, 0x0022_edb4)?;
    c.g[A1][0] = 0x4a_0000;
    c.g[A2][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_add(0x2a60));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x18;
    c.sw(gml_r(c, S1).wrapping_add(GAME_OCCLUSION_MAN), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_edd0)?; // World
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x003a_6688, 0x0022_edd8)?; // cWorld_cWorld
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a80));
    c.g[A0][0] = 0x32a0;
    c.sw(gml_r(c, S1).wrapping_add(GAME_WORLD), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_edf4)?; // WorldLightMan
    c.g[A1][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_BX_NASH));
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x002f_5180, 0x0022_ee00)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a70));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x498;
    c.sw(gml_r(c, S1).wrapping_add(GAME_WORLD_LIGHT_MAN), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_ee1c)?; // WScriptMan
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0030_87d0, 0x0022_ee24)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a60));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x2720;
    c.sw(gml_r(c, S1).wrapping_add(GAME_WSCRIPT_MAN), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_ee40)?; // CrowdMan2d
    c.g[A0][0] = c.g[V0][0];
    CROWD_MAN_2D_CTOR.call(c, 0x0022_ee48)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a50));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x9c4;
    c.sw(gml_r(c, S1).wrapping_add(GAME_CROWD_MAN_2D), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_ee64)?; // CrowdMan3d
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0034_3a68, 0x0022_ee6c)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a40));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x10;
    c.sw(gml_r(c, S1).wrapping_add(GAME_CROWD_MAN_3D), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_ee88)?; // MultiParticleMan
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0035_79c8, 0x0022_ee90)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a28));
    c.g[A0][0] = 0x10;
    c.g[A2][0] = 0x2000_0000;
    c.sw(
        gml_r(c, S1).wrapping_add(GAME_MULTI_PARTICLE_MAN),
        c.g[V0][0],
    );
    call_ptr(c, OPERATOR_NEW, 0x0022_eeac)?; // InstancesMan
    c.g[A1][0] = 0x80;
    c.g[A0][0] = c.g[V0][0];
    c.g[A2][0] = 0x40;
    call_ptr(c, 0x0035_1030, 0x0022_eebc)?; // cWScriptCompile_parseKeywords
    c.g[A0][0] = 0x50_0000;
    c.sw(gml_r(c, S1).wrapping_add(GAME_INSTANCE_MAN), c.g[V0][0]);
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x47f8));
    call_ptr(c, 0x0038_acd0, 0x0022_eecc)?; // cIrradianceDataBase_Load
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x6580));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x10;
    call_ptr(c, OPERATOR_NEW, 0x0022_eee4)?; // LoadIndicator
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x001f_30c0, 0x0022_eeec)?;
    c.g[A1][0] = 0x4a_0000;
    c.g[A2][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_add(0x2a68));
    c.g[A3][0] = 0;
    c.g[A0][0] = 8;
    c.sw(gml_r(c, S1).wrapping_add(GAME_LOAD_INDICATOR), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_ef08)?; // BigFile
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0031_6898, 0x0022_ef10)?;
    c.sw(gml_r(c, S1).wrapping_add(GAME_TRACK_BIG_FILE), c.g[V0][0]);
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x0022_f6b0, 0x0022_ef1c)?; // cGame_loadTrack
    c.g[A1][0] = 0x4a_0000;
    c.g[A2][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_add(0x2a70));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x688;
    call_ptr(c, OPERATOR_NEW, 0x0022_ef34)?; // Replay
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0026_efb8, 0x0022_ef3c)?;
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a18));
    c.g[A0][0] = 1;
    c.sw(gml_r(c, S1).wrapping_add(GAME_REPLAY), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_ef58)?; // FXLoader
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    call_ptr(c, 0x002d_bd10, 0x0022_ef64)?;
    c.sw(gml_r(c, S1).wrapping_add(GAME_FX_LOADER), c.g[V0][0]);
    c.g[A1][0] = 7;
    c.g[V0][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[A0][0] = c.lw(gml_r(c, V0).wrapping_add(0x78));
    call_ptr(c, BE_GET_INTERFACE, 0x0022_ef78)?; // network interface
    c.g[V0][0] = c.lw(gml_r(c, S3).wrapping_add(0x4b30)); // bIsNetworkGame
    let is_network = c.g[V0][0] != 0;
    gml_set(c, A0, gml_r(c, S3).wrapping_add(0x4b30));
    if is_network {
        // 0x22ef84: the input-sync queue length from the latency.
        c.cycles += 25;
        c.g[V0][0] = c.lw(gml_gp_sub(c, 0x204));
        c.g[A1][0] = 0x48_0000;
        c.g[V1][0] = c.lw(gml_gp_sub(c, 0x848));
        gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4a08));
        c.lwc1(1, gml_r(c, V0).wrapping_add(0x120));
        c.cvt_s_w(1, 1);
        c.lwc1(0, gml_r(c, A0).wrapping_add(0x10));
        c.lwc1(2, gml_r(c, V1).wrapping_add(0x14));
        c.g[A0][0] = 0x44;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.mul_s(1, 1, 2);
        c.add_s(0, 0, 1);
        c.div_s(0, 0, 2);
        c.cvt_w_s(1, 0);
        c.mfc1(16, 1);
        gml_set(c, S0, gml_r(c, S0).wrapping_add(2));
        call_ptr(c, OPERATOR_NEW, 0x0022_efcc)?; // InputSync
        c.g[V1][0] = c.lw(gml_gp_sub(c, 0x204));
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.lw(gml_r(c, V1).wrapping_add(0x120));
        call_ptr(c, 0x0023_7060, 0x0022_efe0)?; // cInputSync_cInputSync
        c.sw(gml_r(c, S1).wrapping_add(GAME_INPUT_SYNC), c.g[V0][0]);
    } else {
        c.cycles += 4; // 0x22efe8
        call_ptr(c, 0x0031_77f0, 0x0022_eff0)?; // BXrand
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0023_7cb0, 0x0022_eff8)?; // GMsrand
    }

    // 0x22eff8: the AI, playback manager, replay init.
    c.cycles += 14;
    c.g[A1][0] = 0x4a_0000;
    c.g[A2][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_add(0x2a78));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0xd0;
    call_ptr(c, OPERATOR_NEW, 0x0022_f010)?; // AI
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0012_86a0, 0x0022_f018)?; // cAI_cAI
    c.sw(gml_r(c, S1).wrapping_add(GAME_AI), c.g[V0][0]);
    c.g[V1][0] = c.lw(gml_r(c, V0).wrapping_add(0xcc));
    c.g[A0][0] = c.lh(gml_r(c, V1).wrapping_add(0x10));
    c.g[A1][0] = c.lw(gml_r(c, V1).wrapping_add(0x14));
    let ai_method = gml_r(c, A1);
    gml_set(c, A0, gml_r(c, V0).wrapping_add(gml_r(c, A0)));
    call_ptr(c, ai_method, 0x0022_f030)?; // AI vtable slot 2
    c.cycles += 24; // 0x22f030
    c.g[A0][0] = c.lw(gml_gp(c, 0x2a74));
    c.g[AT][0] = 0x425c_0000;
    c.mtc1(1, 12);
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x38));
    call_ptr(c, LOAD_PROGRESS_SET, 0x0022_f044)?; // 55
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0x2000_0000;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x49f8));
    c.g[A0][0] = 0x7c;
    call_ptr(c, OPERATOR_NEW, 0x0022_f05c)?; // PlaybackMan
    c.g[A1][0] = 0x28;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0026_c458, 0x0022_f068)?;
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_REPLAY));
    c.sw(gml_r(c, S1).wrapping_add(GAME_PLAYBACK_MAN), c.g[V0][0]);
    call_ptr(c, 0x0026_f180, 0x0022_f074)?; // cReplay_init
    c.g[V0][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[A1][0] = 5;
    c.g[A0][0] = c.lw(gml_r(c, V0).wrapping_add(0x78));
    call_ptr(c, BE_GET_INTERFACE, 0x0022_f084)?; // save interface
    c.g[S4][0] = c.lw(gml_gp_sub(c, 0x1ec8)); // cBESaveInterface_bDoReplay
    let replay = c.g[S4][0] != 0;
    c.g[S2][0] = c.g[V0][0];
    if replay {
        game_module_load_replay_setup(c)?;
    }

    // 0x22f184: the view manager (the player count, or 1 for network games).
    c.cycles += 3;
    c.g[V0][0] = c.lw(gml_r(c, S3).wrapping_add(0x4b30));
    let is_network = c.g[V0][0] != 0;
    gml_set(c, A1, gml_r(c, S7).wrapping_sub(0x49e8));
    if is_network {
        c.cycles += 7; // 0x22f190
        c.g[A0][0] = 0x38;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        call_ptr(c, OPERATOR_NEW, 0x0022_f1a0)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
    } else {
        c.cycles += 7; // 0x22f1ac
        c.g[A0][0] = 0x38;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        call_ptr(c, OPERATOR_NEW, 0x0022_f1bc)?;
        c.g[V1][0] = 0x53_0000;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.lw(gml_r(c, V1).wrapping_add(0x5bfc)); // player count
    }
    c.cycles += 6; // 0x22f1c8
    GAME_VIEW_MAN_CTOR.call(c, 0x0022_f1d0)?;
    c.sw(gml_r(c, S1).wrapping_add(GAME_VIEW_MAN), c.g[V0][0]);
    c.g[V0][0] = c.lw(gml_r(c, S3).wrapping_add(0x4b30));
    let is_network = c.g[V0][0] != 0;
    gml_set(c, V1, gml_r(c, S3).wrapping_add(0x4b30));
    let mut chase_camera = false;
    if !is_network {
        c.cycles += 1; // 0x22f20c
        c.g[A1][0] = 0x4a_0000;
    } else {
        c.cycles += 3; // 0x22f1e0
        c.g[V0][0] = c.lw(gml_r(c, V1).wrapping_add(8)); // bIsHost
        let is_host = c.g[V0][0] != 0;
        c.g[A1][0] = 0x4a_0000;
        if !is_host {
            chase_camera = true;
        }
    }
    if chase_camera {
        // Joined client: aim the chase camera at the second player's rider.
        c.cycles += 4; // 0x22f1ec
        c.g[V0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
        c.g[V0][0] = c.lw(gml_r(c, V0).wrapping_add(0x44));
        let no_second_player = c.g[V0][0] == 0;
        c.g[A1][0] = 0;
        if !no_second_player {
            c.cycles += 1; // 0x22f1fc
            c.g[A1][0] = c.lw(gml_r(c, V0).wrapping_add(0x18));
        }
        c.cycles += 3; // 0x22f200
        c.g[V0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_VIEW_MAN));
        c.g[A0][0] = c.lw(gml_r(c, V0).wrapping_add(4));
        call_ptr(c, 0x0015_edc8, 0x0022_f20c)?;
        c.cycles += 1; // 0x22f20c
        c.g[A1][0] = 0x4a_0000;
    }

    // 0x22f210: menu system, menu graphics, tables.
    c.cycles += 36;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_add(0x2a80));
    c.g[A0][0] = 0x68;
    call_ptr(c, OPERATOR_NEW, 0x0022_f224)?; // MenuSys
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x002c_c018, 0x0022_f22c)?; // cMenuSys_cMenuSys
    c.g[V1][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_DEBUG_FONT));
    c.g[A0][0] = 0x48_0000;
    c.sw(gml_r(c, S1).wrapping_add(GAME_MENU_SYS), c.g[V0][0]);
    gml_set(c, A0, gml_r(c, A0).wrapping_sub(0x49d8));
    c.sw(gml_r(c, V0).wrapping_add(0x58), c.g[V1][0]);
    c.g[A1][0] = 0x100;
    c.g[V1][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[A2][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_MENU_SYS));
    c.g[V0][0] = c.lw(gml_r(c, V1).wrapping_add(0xb0));
    c.sw(gml_r(c, A2).wrapping_add(0x5c), c.g[V0][0]);
    call_ptr(c, 0x003e_18c8, 0x0022_f258)?; // FILE_load("menu.ssh")
    c.g[T2][0] = c.lw(gml_gp_sub(c, 0x854));
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = c.lw(gml_r(c, S0).wrapping_add(0x14));
    c.g[A2][0] = 0x4a_0000;
    c.g[V1][0] = c.lw(gml_r(c, T2).wrapping_add(0x10d8));
    gml_set(c, A2, gml_r(c, A2).wrapping_add(0x2a88));
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, S0).wrapping_add(gml_r(c, A1)));
    c.g[A0][0] = c.lh(gml_r(c, V1).wrapping_add(0x170));
    c.g[T0][0] = 1;
    c.g[V0][0] = c.lw(gml_r(c, V1).wrapping_add(0x174));
    c.g[T1][0] = u64::MAX;
    let load_texture = gml_r(c, V0);
    gml_set(c, A0, gml_r(c, T2).wrapping_add(gml_r(c, A0)));
    call_ptr(c, load_texture, 0x0022_f290)?; // graphics vslot: texture from .ssh
    c.g[V1][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_MENU_SYS));
    c.sw(gml_r(c, S1).wrapping_add(GAME_BOX_TEXTURE_ID), c.g[V0][0]);
    let no_file = c.g[S0][0] == 0;
    c.sw(gml_r(c, V1).wrapping_add(0x60), c.g[V0][0]);
    if !no_file {
        c.cycles += 2; // 0x22f2a0
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0031_7e98, 0x0022_f2a8)?; // cMemMan_free
    }
    c.cycles += 8; // 0x22f2a8
    c.g[A0][0] = c.lw(gml_gp(c, 0x2a74));
    c.g[S3][0] = c.g[S6][0];
    c.g[AT][0] = 0x42ba_0000;
    c.mtc1(1, 12);
    c.g[S2][0] = c.g[S5][0];
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x38));
    c.g[S0][0] = 0;
    call_ptr(c, LOAD_PROGRESS_SET, 0x0022_f2c8)?; // 93

    // 0x22f2c8: two transition managers and two splash managers.
    loop {
        c.cycles += 26;
        c.g[A3][0] = 0;
        c.g[A0][0] = 0x84;
        gml_set(c, A1, gml_r(c, FP).wrapping_sub(0x49c0));
        c.g[A2][0] = 0;
        call_ptr(c, OPERATOR_NEW, 0x0022_f2dc)?;
        c.g[A2][0] = c.g[S0][0];
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 3;
        call_ptr(c, 0x002e_4228, 0x0022_f2ec)?; // cTransitionMan(3, i)
        c.sw(gml_r(c, S2), c.g[V0][0]);
        c.g[A0][0] = 0x1030;
        c.g[V0][0] = 0x48_0000;
        c.g[A2][0] = 0;
        gml_set(c, A1, gml_r(c, V0).wrapping_sub(0x49b0));
        c.g[A3][0] = 0;
        call_ptr(c, OPERATOR_NEW, 0x0022_f308)?;
        gml_set(c, S2, gml_r(c, S2).wrapping_add(4));
        c.g[A2][0] = c.g[S0][0];
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 2;
        gml_set(c, S0, gml_r(c, S0).wrapping_add(1));
        call_ptr(c, 0x002f_3550, 0x0022_f320)?; // cSplashManager(2, i)
        c.sw(gml_r(c, S3), c.g[V0][0]);
        c.g[V0][0] = (c.g[S0][0] < 2) as u64;
        let again = c.g[V0][0] != 0;
        gml_set(c, S3, gml_r(c, S3).wrapping_add(4));
        if !again {
            break;
        }
        if back_edge_unwinds(c, 0x0022_f2c8) {
            return Ok(());
        }
    }

    // 0x22f330: cut-scene transitions, flags, snow, audio, the UI engine.
    c.cycles += 126;
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x49a0));
    c.g[A0][0] = 0x48;
    call_ptr(c, OPERATOR_NEW, 0x0022_f348)?;
    c.g[A1][0] = 3;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x002e_a670, 0x0022_f354)?; // cCutSceneTransitionMan
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4988));
    c.g[A0][0] = 0x1718;
    c.sw(
        gml_r(c, S1).wrapping_add(GAME_CUTSCENE_TRANSITION_MAN),
        c.g[V0][0],
    );
    call_ptr(c, OPERATOR_NEW, 0x0022_f370)?;
    c.g[A1][0] = 2;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0034_c428, 0x0022_f37c)?; // cFlagManager
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4978));
    c.g[A0][0] = 0x60;
    c.sw(gml_r(c, S1).wrapping_add(GAME_FLAG_MANAGER), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_f398)?;
    c.g[A1][0] = 2;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x002e_5920, 0x0022_f3a4)?; // cSnowFall
    c.g[A0][0] = c.lw(gml_gp(c, 0x410)); // gSSXAudio
    c.sw(gml_r(c, S1).wrapping_add(GAME_UPDATE_TICK), 0);
    c.sw(gml_r(c, S1).wrapping_add(GAME_SNOW_FALL), c.g[V0][0]);
    call_ptr(c, 0x0028_62a8, 0x0022_f3b4)?; // cSSXAudio_InGameLoad
    c.g[A0][0] = c.lw(gml_gp(c, 0x2a74));
    c.g[AT][0] = 0x42c6_0000;
    c.mtc1(1, 12);
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x38));
    call_ptr(c, LOAD_PROGRESS_SET, 0x0022_f3c8)?; // 99
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4968));
    c.g[A0][0] = 0x70;
    call_ptr(c, OPERATOR_NEW, 0x0022_f3e0)?; // UIEngine
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0039_7b08, 0x0022_f3e8)?;
    c.g[A0][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[V1][0] = 0x48_0000;
    c.sw(gml_r(c, S1).wrapping_add(GAME_UI), c.g[V0][0]);
    gml_set(c, A1, gml_r(c, V1).wrapping_sub(0x4958));
    c.g[V1][0] = c.lw(gml_r(c, A0).wrapping_add(0x8c)); // FELocale
    c.g[A0][0] = 0x48_0000;
    c.sw(gml_r(c, V0).wrapping_add(0x10), c.g[V1][0]);
    gml_set(c, V1, gml_r(c, A0).wrapping_sub(0x4958));
    // The 11-byte name D_0047B6A8 is copied to the stack (unaligned 8 + 3).
    c.ldl(6, gml_r(c, V1).wrapping_add(7));
    c.ldr(6, gml_r(c, V1));
    c.g[A3][0] = c.lb(gml_r(c, V1).wrapping_add(8));
    c.g[V0][0] = c.lb(gml_r(c, V1).wrapping_add(9));
    c.sdl(6, sp(c).wrapping_add(7));
    c.sdr(6, sp(c));
    c.sb(sp(c).wrapping_add(8), c.g[A3][0]);
    c.sb(sp(c).wrapping_add(9), c.g[V0][0]);
    c.g[A2][0] = c.lb(gml_r(c, V1).wrapping_add(0xa));
    c.sb(sp(c).wrapping_add(0xa), c.g[A2][0]);
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_UI));
    call_ptr(c, 0x0039_7c40, 0x0022_f438)?; // cUIEngine_loadFile
    c.g[A1][0] = 0x48_0000;
    c.g[A0][0] = 0x1c;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4948));
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, OPERATOR_NEW, 0x0022_f450)?; // OVUIInput (data)
    c.g[V1][0] = 0x47_0000;
    c.g[T0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_UI));
    gml_set(c, V1, gml_r(c, V1).wrapping_sub(0x2e30));
    c.sb(gml_r(c, V0).wrapping_add(4), 0);
    c.sw(gml_r(c, V0).wrapping_add(8), c.g[V1][0]); // cFEInput vtable
    c.g[A1][0] = 0x48_0000;
    c.sw(gml_r(c, V0).wrapping_add(0x18), 0);
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4938));
    c.sw(gml_r(c, V0).wrapping_add(0xc), 0);
    c.g[A2][0] = 0;
    c.sw(gml_r(c, V0).wrapping_add(0x10), 0);
    c.g[A3][0] = 0;
    c.sw(gml_r(c, V0).wrapping_add(0x14), 0);
    c.g[A0][0] = 8;
    c.sw(gml_r(c, T0).wrapping_add(0xc), c.g[V0][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_f490)?; // OVUISound
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x001a_2f38, 0x0022_f498)?;
    c.g[V1][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_UI));
    c.g[A1][0] = 0x48_0000;
    c.g[T0][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[A3][0] = 0;
    c.sw(gml_r(c, V1).wrapping_add(0x14), c.g[V0][0]);
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4928));
    c.g[A0][0] = 0xc98;
    c.g[A2][0] = 0;
    c.g[V1][0] = c.lw(gml_r(c, T0).wrapping_add(0x88)); // Fonts
    c.g[V0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_UI));
    c.sw(gml_r(c, V0).wrapping_add(8), c.g[V1][0]);
    call_ptr(c, OPERATOR_NEW, 0x0022_f4c8)?; // cOVStateHUD1P
    c.g[A1][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_UI));
    c.g[A0][0] = c.g[V0][0];
    c.g[A2][0] = 0;
    call_ptr(c, 0x001e_9a30, 0x0022_f4d8)?;
    c.g[V1][0] = c.lw(gml_r(c, V0).wrapping_add(0x1c));
    c.g[A0][0] = 0xffff_ffff_ffff_c0ff;
    c.g[A1][0] = c.g[V0][0];
    c.g[V1][0] &= c.g[A0][0];
    c.g[V1][0] |= 0x500; // mode 5
    c.sw(gml_r(c, V0).wrapping_add(0x1c), c.g[V1][0]);
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_UI));
    gml_set(c, A0, gml_r(c, A0).wrapping_add(0x18));
    call_ptr(c, 0x0039_f238, 0x0022_f4fc)?; // cUIStateStack_pushExplicit
                                            // The state machine fields start cleared; `cGameState_mpGame = self`.
    for off in [
        0x204, 0x1fc, 0x200, 0x20c, 0x208, 0x218, 0x214, 0x210, 0x21c,
    ] {
        c.sw(gml_r(c, S1).wrapping_add(off), 0);
    }
    let no_replay = c.g[S4][0] == 0;
    c.sw(gml_gp_sub(c, 0x488), c.g[S1][0]);
    // 1: `cGame_setState(self, a1, 0, 0)` (0x22f598); 2: with a1 = 10 (0x22f5ac).
    let set_state: u32;
    if no_replay {
        c.cycles += 4; // 0x22f540: preload state 10 and wait for it
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = 0xa;
        call_ptr(c, 0x0023_1278, 0x0022_f54c)?; // cGame_setPreloadState
        loop {
            c.cycles += 8; // 0x22f550
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x0023_0f40, 0x0022_f558)?; // cGame_updateState
            c.g[A0][0] = 0;
            call_ptr(c, 0x003e_5398, 0x0022_f560)?;
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x0023_12d8, 0x0022_f568)?; // cGame_isPreloadedStateReady
            let not_ready = c.g[V0][0] == 0;
            c.g[A0][0] = c.lw(gml_gp_sub(c, 0x204));
            if !not_ready {
                break;
            }
            if back_edge_unwinds(c, 0x0022_f550) {
                return Ok(());
            }
        }
        c.cycles += 2; // 0x22f570
        let no_game_comm = c.g[A0][0] == 0;
        c.g[V0][0] = 0x53_0000;
        if !no_game_comm {
            c.cycles += 3; // 0x22f578
            call_ptr(c, 0x0025_86b0, 0x0022_f580)?; // cGameComm_syncWait
            c.g[V0][0] = 0x53_0000;
        }
        c.cycles += 4; // 0x22f584
        gml_set(c, V0, gml_r(c, V0).wrapping_add(0x5bc8));
        c.g[V1][0] = c.lb(gml_r(c, V0).wrapping_add(0x49));
        let flag = c.g[V1][0] != 0;
        c.g[A0][0] = c.g[S1][0];
        if !flag {
            c.cycles += 1; // 0x22f594
            c.g[A1][0] = 0xa;
            set_state = 1;
        } else {
            set_state = 2;
        }
    } else {
        c.cycles += 6; // 0x22f528: replay: hand the replay its seed, start state 0x10
        c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_REPLAY));
        c.g[A1][0] = c.lw(gml_gp(c, 0x394));
        call_ptr(c, 0x0026_f898, 0x0022_f534)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = 0x10;
        set_state = 1;
    }
    if set_state == 1 {
        c.cycles += 5; // 0x22f598
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        call_ptr(c, 0x0023_1250, 0x0022_f5a4)?; // cGame_setState
        c.g[A1][0] = 0x48_0000;
    } else {
        c.cycles += 5; // 0x22f5ac
        c.g[A1][0] = 0xa;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        call_ptr(c, 0x0023_1250, 0x0022_f5bc)?;
        c.g[A1][0] = 0x48_0000;
    }

    // 0x22f5c0: the three object nodes with their managers.
    c.cycles += 59;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4918));
    c.g[A0][0] = 0x14;
    call_ptr(c, OPERATOR_NEW, 0x0022_f5d4)?; // AIVisualEffectsMan node
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = 6;
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0035_4648, 0x0022_f5e4)?; // cObjNode_cObjNode1
    c.g[V1][0] = 0x48_0000;
    gml_set(c, V1, gml_r(c, V1).wrapping_sub(0x34a0));
    c.sw(gml_r(c, S0).wrapping_add(0xc), c.g[V1][0]);
    call_ptr(c, 0x002f_0390, 0x0022_f5f4)?; // cAIVisualEffectsMan_construct
    c.sw(gml_r(c, S1).wrapping_add(GAME_AI_VFX_MAN), c.g[S0][0]);
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x4900));
    c.sw(gml_r(c, S0).wrapping_add(0x10), c.g[V0][0]);
    c.g[A0][0] = 0x14;
    call_ptr(c, OPERATOR_NEW, 0x0022_f614)?; // VisualEffectsMan node
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = 3;
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0035_4648, 0x0022_f624)?;
    c.g[V1][0] = 0x48_0000;
    gml_set(c, V1, gml_r(c, V1).wrapping_sub(0x2f90));
    c.sw(gml_r(c, S0).wrapping_add(0xc), c.g[V1][0]);
    call_ptr(c, 0x002f_0510, 0x0022_f634)?; // cVisualEffectsMan_construct
    c.sw(gml_r(c, S1).wrapping_add(GAME_VFX_MAN), c.g[S0][0]);
    c.g[A1][0] = 0x48_0000;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    gml_set(c, A1, gml_r(c, A1).wrapping_sub(0x48e8));
    c.sw(gml_r(c, S0).wrapping_add(0x10), c.g[V0][0]);
    c.g[A0][0] = 0x14;
    call_ptr(c, OPERATOR_NEW, 0x0022_f654)?; // SSXStatsMan node
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = 4;
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0035_4648, 0x0022_f664)?;
    c.g[V1][0] = 0x48_0000;
    gml_set(c, V1, gml_r(c, V1).wrapping_sub(0x3518));
    c.sw(gml_r(c, S0).wrapping_add(0xc), c.g[V1][0]);
    call_ptr(c, 0x002d_2100, 0x0022_f674)?; // SSXStatsMan construct
    c.sw(gml_r(c, S1).wrapping_add(GAME_STATS_MAN), c.g[S0][0]);
    c.sw(gml_r(c, S0).wrapping_add(0x10), c.g[V0][0]);
    frame.restore(c, S0, 0xa0);
    frame.restore(c, S1, 0x90);
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore(c, S4, 0x60);
    frame.restore(c, S5, 0x50);
    frame.restore(c, S6, 0x40);
    frame.restore(c, S7, 0x30);
    frame.restore(c, FP, 0x20);
    frame.restore_ra(c, 0x10);
    frame.close(c);
    Ok(())
}

/// `cGame_load` as a registered job (`NATIVE_JOBS`).
pub fn game_module_load_native(
    mut cx: ssx3_ee_rt::exec::Ctx,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
    Box::pin(async move {
        let this = cx.cpu().g[A0][0] as u32;
        if crate::game::main::gameloadjob::game_module_load(&mut cx, this)
            .await
            .is_err()
        {
            let c = cx.cpu();
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "GameModule_Load job unwound");
        }
    })
}

/// The `cCrowdMan2d` and `cGameViewMan` constructors: the two
/// direct (same-shard) calls of `cGame_load`.
pub(crate) const CROWD_MAN_2D_CTOR: Callee = Callee {
    addr: 0x0022_9180,
    f: ee::s05::CrowdMan2d_ctor,
};

pub(crate) const GAME_VIEW_MAN_CTOR: Callee = Callee {
    addr: 0x0022_e3b8,
    f: ee::s05::GameViewMan_ctor,
};

/// The replay branch of `cGame_load` (0x22f090..0x22f184): initialise the AI
/// riders and the game mode, hand the AI the podium actor list from the
/// replay buffer, start the AI actors unless the mode/sub-mode pair says
/// otherwise, wait until the AI is loaded, then load the replay from the
/// buffer and release it.
pub(crate) fn game_module_load_replay_setup(c: &mut Cpu) -> Flow {
    c.cycles += 17; // 0x22f090
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
    call_ptr(c, 0x0012_8958, 0x0022_f098)?; // cAI_initAIRiders
    c.g[V0][0] = c.lw(gml_gp_sub(c, 0x848));
    c.g[S0][0] = 0x53_0000;
    gml_set(c, S0, gml_r(c, S0).wrapping_add(0x5bc8)); // cBENewRaceInterface_newRace
    c.g[A0][0] = c.lw(gml_r(c, V0).wrapping_add(0xc0));
    c.g[A1][0] = c.lb(gml_r(c, S0).wrapping_add(0x4a)); // sub mode
    call_ptr(c, 0x0023_8160, 0x0022_f0b0)?; // cGameModeMan_initGameMode
    c.g[A0][0] = c.g[S2][0];
    call_ptr(c, 0x0015_26d0, 0x0022_f0b8)?; // getGameReplayBuffer
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
    gml_set(c, A1, gml_r(c, V0).wrapping_add(0x20));
    call_ptr(c, 0x0012_bac0, 0x0022_f0c4)?; // cAI_setPodiumActorList
    c.g[V1][0] = c.lb(gml_r(c, S0).wrapping_add(0x48)); // mode
    c.g[V0][0] = 4;
    let mode_is_4 = c.g[V1][0] == c.g[V0][0];
    c.g[A0][0] = c.lb(gml_r(c, S0).wrapping_add(0x4a));
    'chain: {
        if mode_is_4 {
            break 'chain;
        }
        c.cycles += 3; // 0x22f0d4
        c.g[A1][0] = 5;
        if c.g[V1][0] != c.g[A1][0] {
            // (branch-likely: the delay slot only runs when taken)
            c.g[V0][0] = 6;
        } else {
            c.cycles += 2; // 0x22f0e0: mode 5 needs sub mode 4
            let skip = c.g[A0][0] != c.g[V0][0];
            c.g[V0][0] = 6;
            if skip {
                break 'chain;
            }
        }
        c.cycles += 2; // 0x22f0e8
        if c.g[V1][0] != c.g[V0][0] {
            c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
        } else {
            c.cycles += 2; // 0x22f0f0: mode 6 needs sub mode 5
            let skip = c.g[A0][0] != c.g[A1][0];
            if skip {
                break 'chain;
            }
            c.cycles += 1; // 0x22f0f8
            c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
        }
        c.cycles += 3; // 0x22f0fc
        c.g[V0][0] = c.lw(gml_r(c, A0).wrapping_add(0x80)); // AI already has actors
        if c.g[V0][0] != 0 {
            break 'chain;
        }
        c.cycles += 2; // 0x22f108
        if c.g[V1][0] != 0 {
            c.cycles += 3; // 0x22f120
            c.g[A1][0] = 2;
            call_ptr(c, 0x0012_8998, 0x0022_f128)?; // cAI_initAIActors(ai, 2)
        } else {
            c.cycles += 4; // 0x22f110
            c.g[A1][0] = 0;
            call_ptr(c, 0x0012_8998, 0x0022_f118)?; // cAI_initAIActors(ai, 0)
        }
        c.g[V0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
        c.cycles += 2; // 0x22f12c
        c.sw(gml_r(c, V0).wrapping_add(0x8c), 0);
    }
    // 0x22f148: wait until the AI is loaded and ready, yielding a tick each time.
    loop {
        c.cycles += 4;
        c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
        call_ptr(c, 0x0012_a180, 0x0022_f150)?; // cAI_isAILoadedAndReady
        if c.g[V0][0] != 0 {
            break;
        }
        if back_edge_unwinds(c, 0x0022_f138) {
            return Err(Unwound);
        }
        c.cycles += 4; // 0x22f138
        c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_AI));
        call_ptr(c, 0x0012_96f8, 0x0022_f140)?; // cAI_loadRiders
        c.g[A0][0] = 1;
        call_ptr(c, 0x003e_52b0, 0x0022_f148)?; // THREAD_yieldticks(1)
    }
    c.cycles += 11; // 0x22f158
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_REPLAY));
    call_ptr(c, 0x0027_0ef8, 0x0022_f160)?; // cReplay_initLoad
    c.g[A0][0] = c.g[S2][0];
    call_ptr(c, 0x0015_26d0, 0x0022_f168)?;
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_REPLAY));
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, 0x0027_1758, 0x0022_f174)?; // cReplay_load
    c.g[A0][0] = c.lw(gml_r(c, S1).wrapping_add(GAME_REPLAY));
    call_ptr(c, 0x0027_0f18, 0x0022_f17c)?; // cReplay_purgeLoad
    c.g[A0][0] = c.g[S2][0];
    call_ptr(c, 0x0015_2728, 0x0022_f184)?; // releaseReplayBuffer
    Ok(())
}

/// `void cGame_loadTrack(Game* self)` (0x22f6b0): load the race track's
/// world. Builds the world path `data/worlds/<location>` (the location name
/// from the race interface: `+0x44` of its record, or `+0x34` when
/// gp[-0x1f38] is zero), opens `<path>.big` in the game's big file, loads the
/// world (`World_Load`), then creates the sky box (0x18 bytes, +0x14), the
/// section manager (0x1d4, +0x78), the surface-property cache
/// (`SurfPropCache_InitDefaults`), the world sound (0x250, +0x4c) and the
/// forward-diff cache, loads the world's current section (event) and spins
/// `SectionMan_Update` / `World_Update` / `EAThread_Yield(0)` until it is
/// loaded, loads the camera triggers (`<path>/cam`), creates the fog
/// particle manager (0x3010 bytes) with its lens effect (+0x1c) and the view
/// queries.
///
/// The generated body is a `pc` dispatcher whose loop heads (0x22f890,
/// 0x22f978) are resume points: entered anywhere else, this runs the
/// generated body.
#[allow(unreachable_code)]
pub fn game_module_load_world(c: &mut Cpu) {
    if c.pc != 0x0022_f6b0 {
        return game_module_load_world_resume(c);
    }
    guest(c, |c| {
        c.cycles += 21;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
        c.g[S4][0] = c.g[A0][0];
        call_ptr(c, 0x0014dc80, 0x0022f6e4)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0u64;
        call_ptr(c, 0x0014dd58, 0x0022f6f0)?;
        c.g[S5][0] = c.g[V0][0];
        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f38));
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda0));
        let t = c.g[V1][0] == 0u64;
        c.sw(c.g[SP][0] as u32, c.g[V0][0]);
        if t {
            c.cycles += 25;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = c.g[S5][0];
            c.g[S3][0] = 0x480000;
            call_ptr(c, 0x00144bc0, 0x0022f780)?;
            c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x4b80));
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, 0x003182d8, 0x0022f790)?;
            c.g[A2][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[S6][0] = c.g[S0][0];
            call_ptr(c, 0x003186d0, 0x0022f7a4)?;
            c.g[FP][0] = c.g[S3][0];
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x00318448, 0x0022f7b4)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x00318260, 0x0022f7c0)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x00318260, 0x0022f7cc)?;
            c.g[A2][0] = 0x4a0000;
        } else {
            c.cycles += 26;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A0][0] = c.g[S5][0];
            c.g[S3][0] = 0x480000;
            call_ptr(c, 0x00144bc0, 0x0022f718)?;
            c.g[S2][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x4b80));
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x44));
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x003182d8, 0x0022f728)?;
            c.g[S6][0] = c.g[S0][0];
            c.g[A2][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[FP][0] = c.g[S3][0];
            call_ptr(c, 0x003186d0, 0x0022f740)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x00318448, 0x0022f74c)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x00318260, 0x0022f758)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x00318260, 0x0022f764)?;
            c.g[A2][0] = 0x4a0000;
        }
        c.cycles += 48;
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2a90));
        c.g[A0][0] = c.g[S6][0];
        call_ptr(c, 0x00318630, 0x0022f7e0)?;
        c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x44));
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A2][0] = 0u64;
        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xa8));
        c.g[S7][0] = sx((c.g[S4][0] as u32).wrapping_add(0x18));
        call_ptr(c, 0x00316978, 0x0022f7f8)?;
        c.g[A0][0] = c.g[S6][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0022f804)?;
        c.g[A1][0] = c.lw(c.g[SP][0] as u32);
        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
        c.g[A2][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
        call_ptr(c, 0x003a6ae0, 0x0022f814)?;
        c.g[A1][0] = 0x4a0000;
        c.g[A2][0] = 0u64;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a98));
        c.g[A3][0] = 0u64;
        c.g[A0][0] = 0x18;
        call_ptr(c, 0x00317d70, 0x0022f82c)?;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x00353ac0, 0x0022f834)?;
        c.g[A1][0] = 0x480000;
        c.g[A2][0] = 0u64;
        c.g[A3][0] = 0u64;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48d8));
        c.g[A0][0] = 0x1d4;
        c.sw((c.g[S4][0] as u32).wrapping_add(0x14), c.g[V0][0]);
        call_ptr(c, 0x00317d70, 0x0022f850)?;
        c.g[A1][0] = c.g[S4][0];
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0022cce8, 0x0022f85c)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S4][0] as u32).wrapping_add(0x78), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48c8));
        c.g[A0][0] = 0xd10;
        c.g[A2][0] = 0u64;
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317d70, 0x0022f878)?;
        c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[A1][0] = 0xffffffffffffffff;
        c.g[V1][0] = 0x12;
        // 19 passes of an empty counting loop (the compiler kept the loop).
        loop {
            c.cycles += 7;
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
            c.g[V1][0] = 0x3;
            c.g[V1][0] = c.g[A0][0];
            let t = c.g[V1][0] != c.g[A1][0];
            if t {
                if back_edge_unwinds(c, 0x0022_f890) {
                    return Ok(());
                }
                continue;
            }
            break;
        }
        c.cycles += 50;
        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        c.g[S0][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x4b80));
        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x44));
        call_ptr(c, 0x002c2f18, 0x0022f8bc)?;
        c.g[A1][0] = 0x480000;
        c.g[A3][0] = 0u64;
        c.g[A2][0] = 0u64;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48b8));
        c.g[A0][0] = 0x250;
        call_ptr(c, 0x00317d70, 0x0022f8d4)?;
        c.g[A1][0] = 0u64;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x002b6aa0, 0x0022f8e0)?;
        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
        c.sw((c.g[S4][0] as u32).wrapping_add(0x4c), c.g[V0][0]);
        call_ptr(c, 0x00334800, 0x0022f8ec)?;
        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda0));
        c.g[A0][0] = c.g[S5][0];
        c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A1][0]);
        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
        c.sw((c.g[V0][0] as u32).wrapping_add(0x3d4), 0u64);
        call_ptr(c, 0x00144bc0, 0x0022f908)?;
        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x003182d8, 0x0022f914)?;
        c.g[A2][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[S2][0];
        call_ptr(c, 0x003186d0, 0x0022f924)?;
        c.g[A0][0] = c.g[S6][0];
        c.g[A1][0] = c.g[S2][0];
        call_ptr(c, 0x00318448, 0x0022f930)?;
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0022f93c)?;
        c.g[A1][0] = 0x2;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x00318260, 0x0022f948)?;
        c.g[A0][0] = c.g[S5][0];
        call_ptr(c, 0x00144bc0, 0x0022f950)?;
        c.g[S0][0] = c.lw(c.g[V0][0] as u32);
        c.g[A2][0] = 0u64;
        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, 0x0022d088, 0x0022f964)?;
        c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
        c.g[V0][0] = 0x1;
        c.sw((c.g[V1][0] as u32).wrapping_add(0x1a4), c.g[V0][0]);
        // Wait for the section to load (the first pass skips the update).
        loop {
            c.cycles += 5;
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x0022d278, 0x0022f99c)?;
            let t = c.g[V0][0] == 0u64;
            c.g[A3][0] = 0x1;
            if t {
                if back_edge_unwinds(c, 0x0022_f978) {
                    return Ok(());
                }
                c.cycles += 6;
                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
                call_ptr(c, 0x0022d8d8, 0x0022f980)?;
                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
                call_ptr(c, 0x003a6928, 0x0022f988)?;
                c.g[A0][0] = 0u64;
                call_ptr(c, 0x003e5398, 0x0022f990)?;
                continue;
            }
            break;
        }
        c.cycles += 61;
        c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = 0x4a0000;
        c.g[A2][0] = c.g[S6][0];
        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2aa0));
        c.g[A0][0] = c.g[S3][0];
        c.g[S0][0] = 0x4c0000;
        c.sw((c.g[V0][0] as u32).wrapping_add(0x3d4), c.g[A3][0]);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5830));
        call_ptr(c, 0x003186d0, 0x0022f9cc)?;
        c.g[A2][0] = 0x4a0000;
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2aa8));
        c.g[A1][0] = c.g[S3][0];
        call_ptr(c, 0x00318630, 0x0022f9e0)?;
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0016ca10, 0x0022f9ec)?;
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0022f9f8)?;
        c.g[A1][0] = 0x2;
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, 0x00318260, 0x0022fa04)?;
        c.g[A1][0] = 0x480000;
        c.g[A0][0] = 0x3010;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48a8));
        c.g[A2][0] = 0u64;
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317d70, 0x0022fa1c)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x002dbf80, 0x0022fa28)?;
        c.g[V0][0] = 0x490000;
        c.g[V1][0] = 0xffffffffffffffff;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7d20));
        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
        c.g[V0][0] = 0xff;
        c.sw(c.g[S7][0] as u32, c.g[S0][0]);
        call_ptr(c, 0x002ec3e0, 0x0022fa48)?;
        c.sw((c.g[S4][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
        call_ptr(c, 0x002ed048, 0x0022fa50)?;
        c.g[A0][0] = c.g[S6][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0022fa5c)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0022fa68)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
        c.pc = t;
        Ok(())
    })
}

/// Native resume of `game_module_load_world` (converted from the `generated` body): any entry
/// other than 0x0022f6b0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn game_module_load_world_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0022f6b0 => {
                    c.cycles += 21;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
                    c.g[RA][0] = sx(0x0022f6e4);
                    c.g[S4][0] = c.g[A0][0];
                    call_ptr(c, 0x0014dc80, 0x0022f6e4)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0022f6f0);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x0022f6f0)?;
                    c.g[S5][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f38));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda0));
                    let t = c.g[V1][0] == 0u64;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x0022f76c;
                        continue;
                    }
                    pc = 0x0022f704;
                    continue;
                }
                0x0022f704 => {
                    c.cycles += 26;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x0022f718);
                    c.g[S3][0] = 0x480000;
                    call_ptr(c, 0x00144bc0, 0x0022f718)?;
                    c.g[S2][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x4b80));
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x44));
                    c.g[RA][0] = sx(0x0022f728);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003182d8, 0x0022f728)?;
                    c.g[S6][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0022f740);
                    c.g[FP][0] = c.g[S3][0];
                    call_ptr(c, 0x003186d0, 0x0022f740)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0022f74c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x00318448, 0x0022f74c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0022f758);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f758)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0022f764);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f764)?;
                    let t = true;
                    c.g[A2][0] = 0x4a0000;
                    if t {
                        pc = 0x0022f7d0;
                        continue;
                    }
                    pc = 0x0022f76c;
                    continue;
                }
                0x0022f76c => {
                    c.cycles += 25;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x0022f780);
                    c.g[S3][0] = 0x480000;
                    call_ptr(c, 0x00144bc0, 0x0022f780)?;
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x4b80));
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[RA][0] = sx(0x0022f790);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x003182d8, 0x0022f790)?;
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0022f7a4);
                    c.g[S6][0] = c.g[S0][0];
                    call_ptr(c, 0x003186d0, 0x0022f7a4)?;
                    c.g[FP][0] = c.g[S3][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0022f7b4);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x00318448, 0x0022f7b4)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0022f7c0);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f7c0)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0022f7cc);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f7cc)?;
                    c.g[A2][0] = 0x4a0000;
                    pc = 0x0022f7d0;
                    continue;
                }
                0x0022f7d0 => {
                    c.cycles += 48;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2a90));
                    c.g[RA][0] = sx(0x0022f7e0);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x00318630, 0x0022f7e0)?;
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x44));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xa8));
                    c.g[RA][0] = sx(0x0022f7f8);
                    c.g[S7][0] = sx((c.g[S4][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x00316978, 0x0022f7f8)?;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0022f804);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f804)?;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0022f814);
                    c.g[A2][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x003a6ae0, 0x0022f814)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2a98));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f82c);
                    c.g[A0][0] = 0x18;
                    call_ptr(c, 0x00317d70, 0x0022f82c)?;
                    c.g[RA][0] = sx(0x0022f834);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00353ac0, 0x0022f834)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48d8));
                    c.g[A0][0] = 0x1d4;
                    c.g[RA][0] = sx(0x0022f850);
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x0022f850)?;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0022f85c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0022cce8, 0x0022f85c)?;
                    c.g[A1][0] = 0x480000;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48c8));
                    c.g[A0][0] = 0xd10;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f878);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022f878)?;
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[A1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = 0x12;
                    pc = 0x0022f890;
                    continue;
                }
                0x0022f890 => {
                    c.cycles += 7;
                    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    c.g[V1][0] = 0x3;
                    c.g[V1][0] = c.g[A0][0];
                    let t = c.g[V1][0] != c.g[A1][0];

                    if t {
                        if back_edge_unwinds(c, 0x0022f890) {
                            return Ok(());
                        }
                        pc = 0x0022f890;
                        continue;
                    }
                    pc = 0x0022f8ac;
                    continue;
                }
                0x0022f8ac => {
                    c.cycles += 50;
                    c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[S0][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x4b80));
                    c.g[RA][0] = sx(0x0022f8bc);
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x44));
                    call_ptr(c, 0x002c2f18, 0x0022f8bc)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A3][0] = 0u64;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48b8));
                    c.g[RA][0] = sx(0x0022f8d4);
                    c.g[A0][0] = 0x250;
                    call_ptr(c, 0x00317d70, 0x0022f8d4)?;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0022f8e0);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x002b6aa0, 0x0022f8e0)?;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0022f8ec);
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x4c), c.g[V0][0]);
                    call_ptr(c, 0x00334800, 0x0022f8ec)?;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda0));
                    c.g[A0][0] = c.g[S5][0];
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A1][0]);
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[RA][0] = sx(0x0022f908);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x3d4), 0u64);
                    call_ptr(c, 0x00144bc0, 0x0022f908)?;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[RA][0] = sx(0x0022f914);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003182d8, 0x0022f914)?;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0022f924);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x003186d0, 0x0022f924)?;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0022f930);
                    c.g[A1][0] = c.g[S2][0];
                    call_ptr(c, 0x00318448, 0x0022f930)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0022f93c);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f93c)?;
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x0022f948);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00318260, 0x0022f948)?;
                    c.g[RA][0] = sx(0x0022f950);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x00144bc0, 0x0022f950)?;
                    c.g[S0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
                    c.g[RA][0] = sx(0x0022f964);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0022d088, 0x0022f964)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x1a4), c.g[V0][0]);
                    if t {
                        pc = 0x0022f990;
                        continue;
                    }
                    pc = 0x0022f974;
                    continue;
                }
                0x0022f974 => {
                    c.cycles += 1;
                    pc = 0x0022f978;
                    continue;
                }
                0x0022f978 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0022f980);
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0022d8d8, 0x0022f980)?;
                    c.g[RA][0] = sx(0x0022f988);
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x003a6928, 0x0022f988)?;
                    c.g[RA][0] = sx(0x0022f990);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5398, 0x0022f990)?;
                    pc = 0x0022f990;
                    continue;
                }
                0x0022f990 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x78));
                    c.g[RA][0] = sx(0x0022f99c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0022d278, 0x0022f99c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A3][0] = 0x1;
                    if t {
                        if back_edge_unwinds(c, 0x0022f978) {
                            return Ok(());
                        }
                        pc = 0x0022f978;
                        continue;
                    }
                    pc = 0x0022f9a4;
                    continue;
                }
                0x0022f9a4 => {
                    c.cycles += 61;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = c.g[S6][0];
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2aa0));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[S0][0] = 0x4c0000;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x3d4), c.g[A3][0]);
                    c.g[RA][0] = sx(0x0022f9cc);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5830));
                    call_ptr(c, 0x003186d0, 0x0022f9cc)?;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2aa8));
                    c.g[RA][0] = sx(0x0022f9e0);
                    c.g[A1][0] = c.g[S3][0];
                    call_ptr(c, 0x00318630, 0x0022f9e0)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0022f9ec);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0016ca10, 0x0022f9ec)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0022f9f8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022f9f8)?;
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x0022fa04);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x00318260, 0x0022fa04)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x3010;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x48a8));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0022fa1c);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0022fa1c)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0022fa28);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002dbf80, 0x0022fa28)?;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7d20));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V0][0] = 0xff;
                    c.g[RA][0] = sx(0x0022fa48);
                    c.sw(c.g[S7][0] as u32, c.g[S0][0]);
                    call_ptr(c, 0x002ec3e0, 0x0022fa48)?;
                    c.g[RA][0] = sx(0x0022fa50);
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    call_ptr(c, 0x002ed048, 0x0022fa50)?;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0022fa5c);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022fa5c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0022fa68);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0022fa68)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0022f6b0, 0x0022fa98);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    #[test]
    fn game_module_get_transition_man_matches() {
        check(
            ssx3_ee::s06::f_00230698,
            game_module_get_transition_man,
            100,
            &|c, seed| {
                let mut r = Rng(0x0c11_0006 ^ seed as u64);
                scramble(c, &mut r);
                let idx = (seed % 16) as u32;
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = idx as u64;
                c.bus.write32(DATA + idx * 4 + 0x5c, r.next_u32());
            },
        );
    }

    // ------------------------------------------------------------ game state

    pub(crate) fn fb(x: f32) -> u32 {
        x.to_bits()
    }

    // ------------------------------------------------------- game and results

    // ------------------------------------------------------ reward database

    // --------------------------------------------------------- game module

    // Indices 1..=14 get chosen results; the rest return the fake's pointer.

    // + 0x800 per rider

    use crate::difftest::fakes::fake;
    use ssx3_ee_rt::funcs::register_functions;
    use ssx3_ee_rt::funcs::FnEntry;

    /// `cGame_load` calls about 90 guest functions, half of them unported and
    /// all of them real code that would run on test data. The test therefore
    /// runs in a child process (the same test binary, this one test, `--exact`)
    /// whose function table holds only the stubs below: every other callee
    /// misses the table and lands in the logging fake (`fakes::fake_call`).
    /// A table swap in the shared test process would race with the other
    /// tests' `fresh()`.
    pub(crate) const GML_CHILD_ENV: &str = "SSX3_OC421_CHILD";

    /// Fixture layout (all in `DATA..DATA+0xfffff`, above the fakes' pointer
    /// range `0x800000..0x840000`).
    pub(crate) const GAME: u32 = DATA + 0x8_0000;

    pub(crate) const APP: u32 = DATA + 0x8_0800;

    pub(crate) const GRMAN: u32 = DATA + 0x8_4000;

    pub(crate) const GRMAN_VT: u32 = DATA + 0x8_6000;

    pub(crate) const AI_OBJ: u32 = DATA + 0x8_8000;

    pub(crate) const AI_VT: u32 = DATA + 0x8_9000;

    pub(crate) const SECOND_PLAYER: u32 = DATA + 0x8_9400;

    pub(crate) const GAME_COMM: u32 = DATA + 0x8_a000;

    /// Stub controls (`DATA + 0x200000` and up).
    pub(crate) const CTRL: u32 = DATA + 0x20_0000;

    /// `cBENetworkInterface_networkOpt` and `cBENewRaceInterface_newRace`.
    pub(crate) const NETWORK_OPT: u32 = 0x0053_4b30;

    pub(crate) const NEW_RACE: u32 = 0x0053_5bc8;

    /// A stub for a "ready?" query: returns 0 for the first `n` calls
    /// (`n` at `zeros_at`), then the fake's non-zero pointer.
    pub(crate) fn stub_ready(c: &mut Cpu, target: u32, zeros_at: u32, count_at: u32) {
        let ret = c.g[RA][0] as u32;
        let n = c.bus.read32(count_at);
        c.bus.write32(count_at, n + 1);
        fake(c, target, ret);
        if c.pc == ret && n < c.bus.read32(zeros_at) {
            c.g[V0][0] = 0;
        }
    }

    pub(crate) fn stub_ai_ready(c: &mut Cpu) {
        stub_ready(c, 0x0012_a180, CTRL, CTRL + 4)
    }

    pub(crate) fn stub_preload_ready(c: &mut Cpu) {
        stub_ready(c, 0x0023_12d8, CTRL + 8, CTRL + 0xc)
    }

    /// `cAI_cAI`: returns the fixture's AI object.
    pub(crate) fn stub_ai_new(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        fake(c, 0x0012_86a0, ret);
        if c.pc == ret {
            c.g[V0][0] = AI_OBJ as u64;
        }
    }

    /// `FILE_load`: a file pointer, or 0 (load failed).
    pub(crate) fn stub_file_load(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        fake(c, 0x003e_18c8, ret);
        if c.pc == ret {
            c.g[V0][0] = if c.bus.read32(CTRL + 0x10) != 0 {
                0
            } else {
                (DATA + 0x8_c000) as u64
            };
        }
    }

    pub(crate) static STUBS: [FnEntry; 4] = [
        FnEntry {
            start: 0x0012_86a0,
            end: 0x0012_86a4,
            f: stub_ai_new,
        },
        FnEntry {
            start: 0x0012_a180,
            end: 0x0012_a184,
            f: stub_ai_ready,
        },
        FnEntry {
            start: 0x0023_12d8,
            end: 0x0023_12dc,
            f: stub_preload_ready,
        },
        FnEntry {
            start: 0x003e_18c8,
            end: 0x003e_18cc,
            f: stub_file_load,
        },
    ];

    /// In the child process only: replace the function table by the stubs.
    pub(crate) fn gml_install_stub_table() {
        if std::env::var_os(GML_CHILD_ENV).is_some() {
            register_functions(&STUBS);
        }
    }

    /// The fixture for one seed: the game object in `a0`, the globals the
    /// function reads (network/replay flags, mode bytes, vtables), the stub
    /// controls; the branch picks come from the seed's random bits.
    pub(crate) fn gml_setup(c: &mut Cpu, seed: u32) {
        gml_install_stub_table();
        let mut r: Rng = machine(c, seed, 0x22_ebc8, 100);
        let bits = r.next_u32();
        let gp = crate::difftest::GAME_GP;
        c.pc = GAME_LOAD_ENTRY;
        c.g[A0][0] = GAME as u64;
        // The application object (gp - 0x848): clock step, back end, fonts, ...
        c.bus.write32(gp.wrapping_sub(0x848), APP);
        c.bus.write32(APP + 0x14, 0x3c88_8889); // 1/60
        for off in [0x78u32, 0x88, 0x8c, 0xb0, 0xc0] {
            c.bus.write32(APP + off, r.next_u32());
        }
        // Graphics manager (gp - 0x854) and its vtable slots (delta, method).
        c.bus.write32(gp.wrapping_sub(0x854), GRMAN);
        c.bus.write32(GRMAN + 0x10d8, GRMAN_VT);
        for off in [0x160u32, 0x170] {
            c.bus.write16(GRMAN_VT + off, (r.next_u32() & 0xfc) as u16);
            c.bus
                .write32(GRMAN_VT + off + 4, if bits & 1 == 0 { 0x4000 } else { 0 });
        }
        // Game comm (gp - 0x204), network options, replay flag.
        let comm = bits & 2 != 0;
        c.bus
            .write32(gp.wrapping_sub(0x204), if comm { GAME_COMM } else { 0 });
        c.bus.write32(GAME_COMM + 0x120, 2 + (bits >> 8) % 6);
        let network = bits & 4 != 0;
        c.bus.write32(NETWORK_OPT, network as u32);
        c.bus.write32(NETWORK_OPT + 8, (bits & 8 != 0) as u32); // bIsHost
        c.bus
            .write32(NETWORK_OPT + 0x10, 0x4220_0000 + (r.next_u32() & 0xffff)); // latency
        let replay = bits & 0x10 != 0;
        c.bus.write32(gp.wrapping_sub(0x1ec8), replay as u32);
        c.bus.write32(gp + 0x394, r.next_u32());
        // Race set-up bytes: mode, flag, sub mode.
        let modes: [(u8, u8); 8] = [
            (4, 0),
            (5, 4),
            (5, 1),
            (6, 5),
            (6, 2),
            (0, 0),
            (3, 1),
            (5, 5),
        ];
        let (mode, sub) = modes[((bits >> 5) & 7) as usize];
        c.bus.write8(NEW_RACE + 0x48, mode);
        c.bus.write8(NEW_RACE + 0x49, (bits >> 9 & 1) as u8);
        c.bus.write8(NEW_RACE + 0x4a, sub);
        c.bus.write32(0x0053_5bfc, 1 + (bits >> 10) % 4); // player count
                                                          // AI object: vtable slot 2, "already has actors", second player.
        c.bus.write32(AI_OBJ + 0xcc, AI_VT);
        c.bus.write16(AI_VT + 0x10, 0);
        c.bus.write32(AI_VT + 0x14, 0x4000);
        c.bus.write32(AI_OBJ + 0x80, (bits >> 12 & 1) as u32);
        c.bus.write32(
            AI_OBJ + 0x44,
            if bits >> 13 & 1 != 0 {
                SECOND_PLAYER
            } else {
                0
            },
        );
        c.bus.write32(SECOND_PLAYER + 0x18, r.next_u32());
        // Stub controls: loops that go round 0..2 times, file load failing.
        c.bus.write32(CTRL, (bits >> 14) % 3);
        c.bus.write32(CTRL + 8, (bits >> 16) % 3);
        c.bus.write32(
            CTRL + 0x10,
            (bits >> 18 & 1 != 0 && bits >> 19 & 1 != 0) as u32,
        );
    }

    pub(crate) fn gml_run_checked() {
        covered(
            ssx3_ee::s05::f_0022ebc8__generated,
            game_module_load,
            160,
            &gml_setup,
        );
    }

    /// `cGame_load` against the generated body: registers (strict: scratch
    /// registers and the arguments of all ~90 calls), cycles and memory, over
    /// network/local games, replay/non-replay (every mode and sub-mode pair,
    /// both AI-actor starts), the wait loops (0-2 rounds), a failing menu file
    /// load and unwinds at random call indices.
    #[test]
    fn game_module_load_matches() {
        if std::env::var_os(GML_CHILD_ENV).is_some() {
            return gml_run_checked();
        }
        let name = format!(
            "{}::game_module_load_matches",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(GML_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    use ssx3_ee_rt::Cpu;
}

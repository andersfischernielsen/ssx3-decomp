//! `src/scripter/videngine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-videngine-1`): the script engine's video player (`cVidEngine`, here
//! `ScriptMovie`: ready, play, update, pause and render a movie) and the circular buffer of
//! script commands (`cCircularBuffer`, here `ScriptCmdQueue`).
//!
//! - The movie is the engine's `cVidEngine` (engine + 0x500), a typed
//!   `ssx3_game_base::script_engine::VidEngine` adopted by `ScriptMovie_ctor` (`scsndmgr.rs`): the
//!   movie player object (null before `Open`), the playing flag, the frame-updated flag, the
//!   pause count, the TV display format saved at start and whether the cut scene mode is to be
//!   restored; its vtable (`+0x18`) stays guest. The movie player object (`cMoviePlayer`, guest)
//!   keeps its end status at `+0x0` and its paused flag at `+0x8`.
//! - The queue stays in guest RAM, through named offsets: five 0x1c-byte command entries from
//!   `+0x0`, the head index (`+0x8c`), the tail index (`+0x90`) and the full flag (`+0x94`).
//!
//! Calls into code that is still register-level (the movie player, the allocator, the pause
//! state, the graphics manager's virtual methods, the cut scene manager, the audio system) and the
//! functions of this file that call each other are `gcall`s by address, so the call logs match
//! the old bodies'. An argument register is passed on only where the old body leaves it set
//! straight from its own entry or sets it for the call (a callee in between may clobber the
//! others, and the callees here ignore them).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the scratch values
//! the old bodies left in registers, and the variable-argument spill of `DebugPrintf` into its
//! caller's frame (it goes into the old body's own frame; nothing reads it).

/// `EA_MemAllocNamed(size, tag, flags, 0)`.
#[cfg(test)]
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `VidEnginePlayer_ctor(mem)`: the movie player object.
#[cfg(test)]
const PLAYER_CTOR: u32 = 0x0025_33c8;
/// `VidEnginePlayer_InitOpenParams(params)`.
#[cfg(test)]
const PLAYER_INIT_OPEN_PARAMS: u32 = 0x0025_3390;
/// `VidEnginePlayer_Open(player, params)`: whether it opened.
#[cfg(test)]
const PLAYER_OPEN: u32 = 0x0025_34a8;
/// `VidEnginePlayer_dtor(player, 3)`.
#[cfg(test)]
const PLAYER_DTOR: u32 = 0x0025_3418;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{read_vid_engine, with_vid_engine};

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Guest functions still called by address. ------------------------------------------------

/// `VidEnginePlayer_Play(player)`.
#[cfg(test)]
const PLAYER_PLAY: u32 = 0x0025_3860;
/// `VidEnginePlayer_Render(player, skip)`.
#[cfg(test)]
const PLAYER_RENDER: u32 = 0x0025_3890;
/// `VidEnginePlayer_Update(player)`.
#[cfg(test)]
const PLAYER_UPDATE: u32 = 0x0025_3938;
/// `VidEnginePlayer_Pause(player)`.
#[cfg(test)]
const PLAYER_PAUSE: u32 = 0x0025_39e0;
/// `VidEnginePlayer_Resume(player)`.
#[cfg(test)]
const PLAYER_RESUME: u32 = 0x0025_3a40;
/// `cCutSceneTransitionMan_ForceOff(manager)`.
#[cfg(test)]
const CUT_SCENE_FORCE_OFF: u32 = 0x002e_a820;
/// `SSXAudioSystem_GetInstance()`.
#[cfg(test)]
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_PauseSfx(audio)`.
#[cfg(test)]
const AUDIO_PAUSE_SFX: u32 = 0x0029_ce28;

// --- Guest data. -------------------------------------------------------------------------------

/// The allocation tag `VidEnginePlayer`.
const STR_VID_ENGINE_PLAYER: u32 = 0x0048_1fc8;
/// The size of the movie player object and the memory flags of its allocation.
const PLAYER_SIZE: u32 = 0x44;
const PLAYER_FLAGS: u32 = 0x100;
/// The pause state stack (`cPauseState_Stack`, words) and the flags table
/// (`cPauseState_FlagsTable`, words); pause state 10 is the video's.
const PAUSE_STACK: u32 = 0x0053_66e8;
const PAUSE_FLAGS_TABLE: u32 = 0x0044_28f0;
const PAUSE_STATE_VIDEO: u32 = 10;
/// `gp - 0x69c`: `cPauseState_StackIdx`; `gp - 0x6a0`: `cPauseState_Flags`.
const GP_PAUSE_STACK_IDX: u32 = 0x69c;
const GP_PAUSE_FLAGS: u32 = 0x6a0;
/// `gp - 0x848`: the application (`SSXApp`); `gp - 0x854`: the graphics manager (`GrMan`).
const GP_APP: u32 = 0x848;
const GP_GR_MAN: u32 = 0x854;

// The application, its game (`+0x84`) and the game's cut scene manager (`+0x64`, state `+0x10`:
// 0 regular mode, 2 transition to regular mode).
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_CUT_SCENE_MAN: u32 = 0x64;
const CUT_SCENE_STATE: u32 = 0x10;
const CUT_SCENE_REGULAR: u32 = 0;
const CUT_SCENE_TO_REGULAR: u32 = 2;

// The graphics manager's vtable pointer (`+0x10d8`) and the slots used (`{ i16 delta; i16; u32
// fn }`): 42 gets the TV display format (a pointer to it), 40 sets it.
const GR_VTABLE: u32 = 0x10d8;
const GR_GET_TV_FORMAT: u32 = 0x150;
const GR_SET_TV_FORMAT: u32 = 0x140;

/// The movie player object's end status and paused flag.
const PLAYER_END_STATUS: u32 = 0x0;
const PLAYER_PAUSED: u32 = 0x8;

// The open parameters (on the stack, set up by `InitOpenParams`, then partly overwritten).
const PARAMS_SIZE: u32 = 0x30;
const PARAM_FILE_NAME: u32 = 0x0;
const PARAM_SOUND_ON: u32 = 0x8;
const PARAM_FULL_SCREEN: u32 = 0xc;
const PARAM_PRELOAD: u32 = 0x10;
const PARAM_MEM_TYPE: u32 = 0x18;
const PARAM_DRAW_LAYER: u32 = 0x1c;
const DRAW_LAYER: u32 = 9;

// The queue.
const ENTRY_SIZE: u32 = 0x1c;
const ENTRY_COUNT: u32 = 5;
const Q_HEAD: u32 = 0x8c;
const Q_TAIL: u32 = 0x90;
const Q_FULL: u32 = 0x94;

/// Copy a command entry (0x1c bytes, any alignment, read whole before it is written).
fn copy_entry(c: &mut Cpu, from: u32, to: u32) {
    let mut bytes = [0u8; ENTRY_SIZE as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.lbu(from.wrapping_add(i as u32)) as u8;
    }
    for (i, b) in bytes.iter().enumerate() {
        c.sb(to.wrapping_add(i as u32), *b as u64);
    }
}

// --- The movie. --------------------------------------------------------------------------------

/// `bool ScriptMovie_Open(ScriptMovie* self, const char* file)` (0x2838e8, `cVidEngine::
/// ReadyVideo`): create the movie player and open `file` on draw layer 9 with sound; false (and
/// 0 stored again) when a player exists already, or when opening fails (the player is destroyed).
pub fn script_movie_open(c: &mut Cpu, this: u32, file: u32) -> R<u32> {
    if read_vid_engine(c, this, |v| v.player) != 0 {
        return Ok(0);
    }
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        PLAYER_SIZE,
        STR_VID_ENGINE_PLAYER,
        PLAYER_FLAGS,
        0,
    )?;
    let player = ssx3_game_mem::memstd::call_vid_engine_player_ctor(c, mem)?;
    with_vid_engine(c, this, |v| v.player = player);
    lend(c, PARAMS_SIZE, |c, params| -> R<u32> {
        ssx3_game_mem::memstd::call_vid_engine_player_init_open_params(c, params)?;
        let player = read_vid_engine(c, this, |v| v.player);
        wr32(c, params.wrapping_add(PARAM_FILE_NAME), file);
        wr32(c, params.wrapping_add(PARAM_SOUND_ON), 1);
        wr32(c, params.wrapping_add(PARAM_MEM_TYPE), PLAYER_FLAGS);
        wr32(c, params.wrapping_add(PARAM_DRAW_LAYER), DRAW_LAYER);
        wr32(c, params.wrapping_add(PARAM_FULL_SCREEN), 0);
        wr32(c, params.wrapping_add(PARAM_PRELOAD), 0);
        let opened =
            ssx3_game_mem::memstd::call_vid_engine_player_open(c, player, params, DRAW_LAYER, 0)?;
        if opened != 0 {
            return Ok(1);
        }
        let player = read_vid_engine(c, this, |v| v.player);
        if player != 0 {
            ssx3_game_mem::memstd::call_vid_engine_player_dtor(c, player, 3)?;
        }
        with_vid_engine(c, this, |v| v.player = 0);
        Ok(0)
    })
}

/// `bool ScriptMovie_Start(ScriptMovie* self)` (0x2839a8, `cVidEngine::PlayVideo`): false without
/// a player, true when it plays already. Otherwise start it, push the video's pause state, note
/// whether the cut scene mode is to be restored (the cut scene manager is in neither regular nor
/// transition-to-regular mode), force it off, save the TV display format and set it to 0, and
/// pause the sound effects.
pub fn script_movie_start(c: &mut Cpu, this: u32) -> R<u32> {
    let (player, playing) = read_vid_engine(c, this, |v| (v.player, v.is_playing));
    if player == 0 {
        return Ok(0);
    }
    if playing != 0 {
        return Ok(1);
    }
    ssx3_game_mem::memstd::call_vid_engine_player_play(c, player)?;
    let gp = c.g[GP][0] as u32;
    let idx_at = gp.wrapping_sub(GP_PAUSE_STACK_IDX);
    let n = rd32(c, idx_at).wrapping_add(1);
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    wr32(c, PAUSE_STACK.wrapping_add(n << 2), PAUSE_STATE_VIDEO);
    let flags = rd32(c, PAUSE_FLAGS_TABLE.wrapping_add(PAUSE_STATE_VIDEO << 2));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    wr32(c, gp.wrapping_sub(GP_PAUSE_FLAGS), flags);
    let cut_scene = c.read_object::<GameModule, _>(game, |g| g.cut_scene_transition_man);
    wr32(c, idx_at, n);
    let state = rd32(c, cut_scene.wrapping_add(CUT_SCENE_STATE));
    let restore = (state != CUT_SCENE_REGULAR && state != CUT_SCENE_TO_REGULAR) as i32;
    with_vid_engine(c, this, |v| {
        v.is_playing = 1;
        v.restore_cut_scene_mode = restore;
    });
    ssx3_game_fe::ui_runtime_support::call_force_off_a(c, cut_scene)?;
    // The graphics manager's virtual methods: this adjusted by the slot's delta, then the
    // manager, the application and 1 (the registers the calls above left).
    let gr = rd32(c, gp.wrapping_sub(GP_GR_MAN));
    let vt = rd32(c, gr.wrapping_add(GR_VTABLE));
    let delta = c.lh(vt.wrapping_add(GR_GET_TV_FORMAT)) as u32;
    let f = rd32(c, vt.wrapping_add(GR_GET_TV_FORMAT + 4));
    let format_ptr = gcall(c, f, [gr.wrapping_add(delta), gr, app, 1])?;
    let format = rd32(c, format_ptr) as i32;
    with_vid_engine(c, this, |v| v.saved_display_format = format);
    let gr = rd32(c, gp.wrapping_sub(GP_GR_MAN));
    let vt = rd32(c, gr.wrapping_add(GR_VTABLE));
    let delta = c.lh(vt.wrapping_add(GR_SET_TV_FORMAT)) as u32;
    let f = rd32(c, vt.wrapping_add(GR_SET_TV_FORMAT + 4));
    let this_adjusted = gr.wrapping_add(delta);
    gcall(c, f, [this_adjusted, 0, gr, 1])?;
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    ssx3_game_fe::menu_audio_control_support::call_pause_sfx_adapter(c, audio)?;
    Ok(1)
}

/// `void ScriptMovie_Update(ScriptMovie* self)` (0x283aa0, `cVidEngine::UpdateVideo`): with a
/// player that is playing and no pause count, update it and note that the frame was updated.
pub fn script_movie_update(c: &mut Cpu, this: u32) -> R<()> {
    let (player, playing, num_pause) =
        read_vid_engine(c, this, |v| (v.player, v.is_playing, v.num_pause));
    if player == 0 || playing == 0 || num_pause != 0 {
        return Ok(());
    }
    ssx3_game_mem::memstd::call_vid_engine_player_update(c, player)?;
    with_vid_engine(c, this, |v| v.frame_updated = 1);
    Ok(())
}

/// `void ScriptMovie_TogglePause(ScriptMovie* self)` (0x283af8, `cVidEngine::RenderVideo`): with a
/// player that is playing, resume it when the frame was updated and it is paused, pause it when
/// the frame was not and it runs; then render (skipping when the frame was not updated) and clear
/// the frame-updated flag.
pub fn script_movie_toggle_pause(c: &mut Cpu, this: u32) -> R<()> {
    let (player, playing, updated) =
        read_vid_engine(c, this, |v| (v.player, v.is_playing, v.frame_updated));
    if player == 0 || playing == 0 {
        return Ok(());
    }
    let paused = rd32(c, player.wrapping_add(PLAYER_PAUSED));
    // The player pointer is read again after a call (and not when nothing was called).
    let mut reload = true;
    if updated != 0 {
        if paused == 0 {
            reload = false;
        } else {
            ssx3_game_mem::memstd::call_vid_engine_player_resume(c, player)?;
        }
    } else if paused == 0 {
        ssx3_game_mem::memstd::call_vid_engine_player_pause(c, player)?;
    }
    let (updated, reloaded) = if reload {
        read_vid_engine(c, this, |v| (v.frame_updated, v.player))
    } else {
        (updated, player)
    };
    ssx3_game_mem::memstd::call_vid_engine_player_render(c, reloaded, updated as u32 ^ 1)?;
    with_vid_engine(c, this, |v| v.frame_updated = 0);
    Ok(())
}

/// `void ScriptMovie_SetPaused(ScriptMovie* self, int pause)` (0x283b78, `cVidEngine::
/// PauseVideo`): with a player that is playing, count the pause count up (`pause` set) or down
/// (not below 0).
pub fn script_movie_set_paused(c: &mut Cpu, this: u32, pause: u32) {
    let (player, playing, count) =
        read_vid_engine(c, this, |v| (v.player, v.is_playing, v.num_pause));
    if player == 0 || playing == 0 {
        return;
    }
    if pause != 0 {
        with_vid_engine(c, this, |v| v.num_pause = count.wrapping_add(1));
    } else if count != 0 {
        with_vid_engine(c, this, |v| v.num_pause = count.wrapping_sub(1));
    }
}

/// `int ScriptMovie_GetId(ScriptMovie* self)` (0x283bb8, `cVidEngine::IsVideoOnLastFrame`): the
/// movie player's end status while it plays, 0 without a player or when not playing.
pub fn script_movie_get_id(c: &mut Cpu, this: u32) -> u32 {
    let (player, playing) = read_vid_engine(c, this, |v| (v.player, v.is_playing));
    if player == 0 || playing == 0 {
        return 0;
    }
    rd32(c, player.wrapping_add(PLAYER_END_STATUS))
}

/// `void* ScriptMovie_DebugPrintf(void* self, ...)` (0x283be0): gives its first argument; the
/// old body only spilled the variable arguments to its caller's frame.
pub fn script_movie_debug_printf(this: u32) -> u32 {
    this
}

// --- The command queue. ------------------------------------------------------------------------

/// `void ScriptCmdQueue_Clear(ScriptCmdQueue* q)` (0x283c20): head, tail and full flag cleared.
pub fn script_cmd_queue_clear(c: &mut Cpu, this: u32) {
    wr32(c, this.wrapping_add(Q_FULL), 0);
    wr32(c, this.wrapping_add(Q_HEAD), 0);
    wr32(c, this.wrapping_add(Q_TAIL), 0);
}

/// `ScriptCmdQueue* ScriptCmdQueue_ctor(ScriptCmdQueue* q)` (0x283c30): cleared; gives `q`.
pub fn script_cmd_queue_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_queue_clear(c, this)?;
    Ok(this)
}

/// `int ScriptCmdQueue_NextIndex(ScriptCmdQueue* q, int index)` (0x283c60): the index after
/// `index`, the last (4) wrapping to 0.
pub fn script_cmd_queue_next_index(_this: u32, index: u32) -> u32 {
    if index != ENTRY_COUNT - 1 {
        index.wrapping_add(1)
    } else {
        0
    }
}

/// `bool ScriptCmdQueue_IsFull(ScriptCmdQueue* q)` (0x283c58): the full flag.
pub fn script_cmd_queue_is_full(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(Q_FULL))
}

/// `int ScriptCmdQueue_Count(ScriptCmdQueue* q)` (0x283d28): 5 when full, else tail minus head
/// (plus 5 when negative).
pub fn script_cmd_queue_count(c: &mut Cpu, this: u32) -> R<u32> {
    let full = call_queue_is_full(c, this)?;
    if full != 0 {
        return Ok(ENTRY_COUNT);
    }
    let head = rd32(c, this.wrapping_add(Q_HEAD));
    let tail = rd32(c, this.wrapping_add(Q_TAIL));
    let n = tail.wrapping_sub(head);
    Ok(if (n as i32) < 0 {
        n.wrapping_add(ENTRY_COUNT)
    } else {
        n
    })
}

/// `Entry* ScriptCmdQueue_At(ScriptCmdQueue* q, int index)` (0x283d70): the entry `index` from
/// the head, `(head + index) % 5` (signed remainder, no range check).
pub fn script_cmd_queue_at(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let head = rd32(c, this.wrapping_add(Q_HEAD));
    let slot = (head.wrapping_add(index) as i32) % ENTRY_COUNT as i32;
    this.wrapping_add((slot as u32).wrapping_mul(ENTRY_SIZE))
}

/// `bool ScriptCmdQueue_IsEmpty(ScriptCmdQueue* q)` (0x283da0): head equals tail and the full
/// flag is clear.
pub fn script_cmd_queue_is_empty(c: &mut Cpu, this: u32) -> u32 {
    let tail = rd32(c, this.wrapping_add(Q_TAIL));
    let head = rd32(c, this.wrapping_add(Q_HEAD));
    if tail != head {
        return 0;
    }
    (rd32(c, this.wrapping_add(Q_FULL)) == 0) as u32
}

/// `bool ScriptCmdQueue_Pop(ScriptCmdQueue* q, Entry* out)` (0x283dc0): false when empty;
/// otherwise the head entry is copied to `out` (when set), the full flag cleared and the head
/// advanced.
pub fn script_cmd_queue_pop(c: &mut Cpu, this: u32, out: u32) -> R<u32> {
    let empty = call_queue_is_empty(c, this)?;
    if empty != 0 {
        return Ok(0);
    }
    wr32(c, this.wrapping_add(Q_FULL), 0);
    if out != 0 {
        let head = rd32(c, this.wrapping_add(Q_HEAD));
        let from = this.wrapping_add(head.wrapping_mul(ENTRY_SIZE));
        copy_entry(c, from, out);
    }
    let head = rd32(c, this.wrapping_add(Q_HEAD));
    let next = call_queue_next_index(c, this, head)?;
    wr32(c, this.wrapping_add(Q_HEAD), next);
    Ok(1)
}

/// `bool ScriptCmdQueue_Push(ScriptCmdQueue* q, const Entry* cmd)` (0x283c80): false when full;
/// otherwise `cmd` is copied to the tail entry, the tail advanced, and the queue marked full when
/// the tail reached the head.
pub fn script_cmd_queue_push(c: &mut Cpu, this: u32, cmd: u32) -> R<u32> {
    let full = call_queue_is_full(c, this)?;
    if full != 0 {
        return Ok(0);
    }
    let tail = rd32(c, this.wrapping_add(Q_TAIL));
    let to = this.wrapping_add(tail.wrapping_mul(ENTRY_SIZE));
    copy_entry(c, cmd, to);
    let tail = rd32(c, this.wrapping_add(Q_TAIL));
    let next = call_queue_next_index(c, this, tail)?;
    let head = rd32(c, this.wrapping_add(Q_HEAD));
    wr32(c, this.wrapping_add(Q_TAIL), next);
    if next == head {
        wr32(c, this.wrapping_add(Q_FULL), 1);
    }
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_open(c: &mut Cpu) {
    adapt(c, e_open)
}

fn e_open(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_movie_open(c, a.w(0), a.w(1))?))
}

fn a_start(c: &mut Cpu) {
    adapt(c, e_start)
}

fn e_start(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_movie_start(c, a.w(0))?))
}

fn a_update(c: &mut Cpu) {
    adapt(c, e_update)
}

fn e_update(c: &mut Cpu, a: &Args) -> Done {
    script_movie_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_toggle_pause(c: &mut Cpu) {
    adapt(c, e_toggle_pause)
}

fn e_toggle_pause(c: &mut Cpu, a: &Args) -> Done {
    script_movie_toggle_pause(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_paused(c: &mut Cpu) {
    adapt(c, e_set_paused)
}

fn e_set_paused(c: &mut Cpu, a: &Args) -> Done {
    script_movie_set_paused(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_get_id(c: &mut Cpu) {
    adapt(c, e_get_id)
}

fn e_get_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_movie_get_id(c, a.w(0))))
}

fn a_debug_printf(c: &mut Cpu) {
    adapt(c, e_debug_printf)
}

fn e_debug_printf(c: &mut Cpu, a: &Args) -> Done {
    let v = script_movie_debug_printf(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_queue_clear(c: &mut Cpu) {
    adapt(c, e_queue_clear)
}

fn e_queue_clear(c: &mut Cpu, a: &Args) -> Done {
    script_cmd_queue_clear(c, a.w(0));
    Ok(Out::VOID)
}

fn a_queue_ctor(c: &mut Cpu) {
    adapt(c, e_queue_ctor)
}

fn e_queue_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_ctor(c, a.w(0))?))
}

fn a_queue_next_index(c: &mut Cpu) {
    adapt(c, e_queue_next_index)
}

fn e_queue_next_index(c: &mut Cpu, a: &Args) -> Done {
    let v = script_cmd_queue_next_index(a.w(0), a.w(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_queue_is_full(c: &mut Cpu) {
    adapt(c, e_queue_is_full)
}

fn e_queue_is_full(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_is_full(c, a.w(0))))
}

fn a_queue_count(c: &mut Cpu) {
    adapt(c, e_queue_count)
}

fn e_queue_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_count(c, a.w(0))?))
}

fn a_queue_at(c: &mut Cpu) {
    adapt(c, e_queue_at)
}

fn e_queue_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_at(c, a.w(0), a.w(1))))
}

fn a_queue_is_empty(c: &mut Cpu) {
    adapt(c, e_queue_is_empty)
}

fn e_queue_is_empty(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_is_empty(c, a.w(0))))
}

fn a_queue_pop(c: &mut Cpu) {
    adapt(c, e_queue_pop)
}

fn e_queue_pop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_pop(c, a.w(0), a.w(1))?))
}

fn a_queue_push(c: &mut Cpu) {
    adapt(c, e_queue_push)
}

fn e_queue_push(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cmd_queue_push(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptMovie_TogglePause called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_toggle_pause(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283af8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_toggle_pause)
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
        let r = script_movie_toggle_pause(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_clear(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283c20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_clear)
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
        script_cmd_queue_clear(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283c30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_ctor)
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
        let r = script_cmd_queue_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_IsFull called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_is_full(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283c58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_is_full)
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
        let v = script_cmd_queue_is_full(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_NextIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_next_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283c60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_next_index)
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
        let v = script_cmd_queue_next_index(x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_At called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_at(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_at)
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
        let v = script_cmd_queue_at(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_Open called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_open(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002838e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_open)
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
        let r = script_movie_open(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_Start called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002839a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start)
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
        let r = script_movie_start(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update)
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
        let r = script_movie_update(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_SetPaused called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_paused(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283b78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_paused)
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
        script_movie_set_paused(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_GetId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_id(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283bb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_id)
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
        let v = script_movie_get_id(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_Push called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_push(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283c80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_push)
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
        let r = script_cmd_queue_push(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_Count called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_count(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283d28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_count)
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
        let r = script_cmd_queue_count(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_IsEmpty called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_is_empty(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283da0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_is_empty)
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
        let v = script_cmd_queue_is_empty(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCmdQueue_Pop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue_pop(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283dc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue_pop)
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
        let r = script_cmd_queue_pop(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_3b78, a_set_paused, "ScriptMovie_SetPaused"),
    (0x0028_3bb8, a_get_id, "ScriptMovie_GetId"),
    (0x0028_3c20, a_queue_clear, "ScriptCmdQueue_Clear"),
    (0x0028_3c30, a_queue_ctor, "ScriptCmdQueue_ctor"),
    (0x0028_3c60, a_queue_next_index, "ScriptCmdQueue_NextIndex"),
    (0x0028_3d28, a_queue_count, "ScriptCmdQueue_Count"),
    (0x0028_3d70, a_queue_at, "ScriptCmdQueue_At"),
    (0x0028_3da0, a_queue_is_empty, "ScriptCmdQueue_IsEmpty"),
    (0x0028_3dc0, a_queue_pop, "ScriptCmdQueue_Pop"),
    (0x0028_3af8, a_toggle_pause, "ScriptMovie_TogglePause"),
    (0x0028_3aa0, a_update, "ScriptMovie_Update"),
    (0x0028_3c58, a_queue_is_full, "ScriptCmdQueue_IsFull"),
    (0x0028_3c80, a_queue_push, "ScriptCmdQueue_Push"),
    (0x0028_39a8, a_start, "ScriptMovie_Start"),
    (0x0028_38e8, a_open, "ScriptMovie_Open"),
    (0x0028_3be0, a_debug_printf, "ScriptMovie_DebugPrintf"),
];

#[cfg(test)]
mod tests {
    const BUILTIN_DELETE: u32 = 0x0031_7e50;
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::VidEngine;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    const MAGIC: u32 = 0x5d00_00c7;

    // The movie's fields (the fixtures write the block raw).
    const MOVIE_PLAYER: u32 = 0x0;
    const MOVIE_PLAYING: u32 = 0x4;
    const MOVIE_FRAME_UPDATED: u32 = 0x8;
    const MOVIE_NUM_PAUSE: u32 = 0xc;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn keep(_c: &mut Cpu, _r: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run_skip(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        skip: &[std::ops::Range<u32>],
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_c700 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            keep,
            skip,
        );
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_skip(typed, entry, seeds, &[], fix)
    }

    /// Fill `words` words at `at` with random data.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    /// The gate of the fake callees (the real bodies run when it is off), their call counter and
    /// the answers the fixture scripts: the allocator's block, the movie player object the
    /// constructor gives and what `Open` answers. Every other fake answers a hash of the call
    /// index and target.
    const GATE: u32 = DATA + 0x5b00;
    const COUNTER: u32 = GATE + 4;
    const ANS_ALLOC: u32 = GATE + 8;
    const ANS_PLAYER: u32 = GATE + 0xc;
    const ANS_OPEN: u32 = GATE + 0x10;
    /// The queue, a command to push, a buffer to pop into, the movie and its player, the
    /// application with its game and cut scene manager, the graphics manager (its vtable pointer
    /// is at +0x10d8) and its vtable, the block the allocator hands out.
    const Q: u32 = DATA + 0x1000;
    const CMD: u32 = DATA + 0x1100;
    const OUT: u32 = DATA + 0x1200;
    const MOVIE: u32 = DATA + 0x1400;
    const PLAYER: u32 = DATA + 0x1500;
    const APP: u32 = DATA + 0x1600;
    const GAME: u32 = DATA + 0x1700;
    const CUT: u32 = DATA + 0x1800;
    const GR_VT: u32 = DATA + 0x2000;
    const BLOCK: u32 = DATA + 0x3000;
    const GR_MAN: u32 = DATA + 0x8000;

    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            EA_MEM_ALLOC_NAMED => c.bus.read32(ANS_ALLOC),
            PLAYER_CTOR => c.bus.read32(ANS_PLAYER),
            PLAYER_OPEN => c.bus.read32(ANS_OPEN),
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    gate_fakes! {
        (fk_alloc, PV_ALLOC, EA_MEM_ALLOC_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_ctor, PV_CTOR, PLAYER_CTOR, ssx3_ee::s06::OVERRIDE_002533C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_init, PV_INIT, PLAYER_INIT_OPEN_PARAMS, ssx3_ee::s06::OVERRIDE_00253390, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_open, PV_OPEN, PLAYER_OPEN, ssx3_ee::s06::OVERRIDE_002534A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_dtor, PV_DTOR, PLAYER_DTOR, ssx3_ee::s06::OVERRIDE_00253418, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_play, PV_PLAY, PLAYER_PLAY, ssx3_ee::s06::OVERRIDE_00253860, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_render, PV_RENDER, PLAYER_RENDER, ssx3_ee::s06::OVERRIDE_00253890, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_update, PV_UPDATE, PLAYER_UPDATE, ssx3_ee::s06::OVERRIDE_00253938, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pause, PV_PAUSE, PLAYER_PAUSE, ssx3_ee::s06::OVERRIDE_002539E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_resume, PV_RESUME, PLAYER_RESUME, ssx3_ee::s06::OVERRIDE_00253A40, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_force_off, PV_FORCE_OFF, CUT_SCENE_FORCE_OFF, ssx3_ee::s09::OVERRIDE_002EA820, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio, PV_AUDIO, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pause_sfx, PV_PAUSE_SFX, AUDIO_PAUSE_SFX, ssx3_ee::s08::OVERRIDE_0029CE28, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The fakes armed, the movie (player set or not, flags and pause count from small sets,
    /// random junk elsewhere), the player (end status and paused flag) and the scripted answers.
    /// Odd seeds: the video engine adopted after these writes, its block wrong.
    fn movie(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        noise(c, r, MOVIE, 8);
        noise(c, r, PLAYER, 0x11);
        let player = pick(r, &[0, PLAYER, PLAYER, PLAYER]);
        put32(c, MOVIE + MOVIE_PLAYER, player);
        let playing = pick(r, &[0, 1, 1, 1]);
        put32(c, MOVIE + MOVIE_PLAYING, playing);
        let updated = pick(r, &[0, 1, 2]);
        put32(c, MOVIE + MOVIE_FRAME_UPDATED, updated);
        let pause = pick(r, &[0, 0, 1, 5]);
        put32(c, MOVIE + MOVIE_NUM_PAUSE, pause);
        let paused = pick(r, &[0, 1, 3]);
        put32(c, PLAYER + PLAYER_PAUSED, paused);
        put32(c, ANS_ALLOC, BLOCK);
        let ans = pick(r, &[0, PLAYER]);
        put32(c, ANS_PLAYER, ans);
        let ans = pick(r, &[0, 1, 1]);
        put32(c, ANS_OPEN, ans);
        if seed % 2 == 1 {
            adopt_stale::<VidEngine>(c, MOVIE);
        }
    }

    /// The queue at `Q`: random junk, head and tail in range (now and then not), the full flag
    /// 0, 1 or junk.
    fn queue(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        noise(c, r, Q, 0x26);
        let head = pick(r, &[0, 1, 2, 3, 4]);
        put32(c, Q + Q_HEAD, head);
        let any = r.next_u32();
        let tail = pick(r, &[0, 1, 2, 3, 4, any]);
        put32(c, Q + Q_TAIL, tail);
        let any = r.next_u32();
        let full = pick(r, &[0, 0, 1, any]);
        put32(c, Q + Q_FULL, full);
        noise(c, r, CMD, 8);
        noise(c, r, OUT, 8);
    }

    // --- The movie. -------------------------------------------------------------------------

    /// A player present (0 stored) or not; opening fails (the player destroyed, or none to
    /// destroy when the constructor gave null) or succeeds.
    #[test]
    fn open_boundary() {
        store_v0!(t, a_open);
        run(t, 0x0028_38e8, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            let file = r.next_u32() | 1;
            args(c, &[MOVIE, file]);
        });
    }

    /// No player (0); playing already (1); a new start with the cut scene manager in each state
    /// (0 and 2 leave the restore flag clear), a pause stack index of 0, 1, 7 or 100, any flags
    /// table word.
    #[test]
    fn start_boundary() {
        store_v0!(t, a_start);
        run(t, 0x0028_39a8, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            let gp = crate::difftest::GAME_GP;
            put32(c, gp - GP_APP, APP);
            put32(c, gp - GP_GR_MAN, GR_MAN);
            let idx = pick(r, &[0, 1, 7, 100]);
            put32(c, gp - GP_PAUSE_STACK_IDX, idx);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_CUT_SCENE_MAN, CUT);
            let state = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, CUT + CUT_SCENE_STATE, state);
            put32(c, GR_MAN + GR_VTABLE, GR_VT);
            for off in [GR_GET_TV_FORMAT, GR_SET_TV_FORMAT] {
                let delta = pick(r, &[0, 8, 0x10, 0xfff8]);
                c.bus.write16(GR_VT + off, delta as u16);
                put32(c, GR_VT + off + 4, fakes::FAKE);
            }
            let flags = r.next_u32();
            put32(c, PAUSE_FLAGS_TABLE + 4 * PAUSE_STATE_VIDEO, flags);
            args(c, &[MOVIE]);
        });
    }

    /// No player; not playing; a pause count; otherwise the player is updated.
    #[test]
    fn update_boundary() {
        run(a_update, 0x0028_3aa0, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            args(c, &[MOVIE]);
        });
    }

    /// No player; not playing; the frame updated and the player paused (resumed) or running;
    /// the frame not updated and the player paused or running (paused); always rendered.
    #[test]
    fn toggle_pause_boundary() {
        run(a_toggle_pause, 0x0028_3af8, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            args(c, &[MOVIE]);
        });
    }

    /// No player; not playing; the count up (pause set), down, and held at 0.
    #[test]
    fn set_paused_boundary() {
        run(a_set_paused, 0x0028_3b78, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            let inc = pick(r, &[0, 0, 1, 7]);
            args(c, &[MOVIE, inc]);
        });
    }

    /// No player; not playing; the player's end status answered.
    #[test]
    fn get_id_boundary() {
        store_v0!(t, a_get_id);
        run(t, 0x0028_3bb8, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            args(c, &[MOVIE]);
        });
    }

    /// The first argument given back (the old body's spill of the variable arguments goes into
    /// its own frame, below `sp`, outside the comparison).
    #[test]
    fn debug_printf_boundary() {
        store_v0!(t, a_debug_printf);
        run(t, 0x0028_3be0, SEEDS, &|c, r, seed| {
            movie(c, r, seed);
            let this = r.next_u32();
            let b = r.next_u32();
            let d = r.next_u32();
            args(c, &[this, b, d, 7, 8, 9, 10, 11]);
        });
    }

    // --- The queue. -------------------------------------------------------------------------

    /// Random contents: head, tail and full flag cleared.
    #[test]
    fn queue_clear_boundary() {
        run(a_queue_clear, 0x0028_3c20, SEEDS, &|c, r, _| {
            queue(c, r);
            args(c, &[Q]);
        });
    }

    /// As `Clear`, and `q` given back.
    #[test]
    fn queue_ctor_boundary() {
        store_v0!(t, a_queue_ctor);
        run(t, 0x0028_3c30, SEEDS, &|c, r, _| {
            queue(c, r);
            args(c, &[Q]);
        });
    }

    /// Indices 0..4 (4 wraps to 0), one past the end and -1.
    #[test]
    fn queue_next_index_boundary() {
        store_v0!(t, a_queue_next_index);
        run(t, 0x0028_3c60, SEEDS, &|c, r, _| {
            queue(c, r);
            let index = pick(r, &[0, 1, 2, 3, 4, 5, 0xffff_ffff]);
            args(c, &[Q, index]);
        });
    }

    /// The full flag (0, 1 or junk).
    #[test]
    fn queue_is_full_boundary() {
        store_v0!(t, a_queue_is_full);
        run(t, 0x0028_3c58, SEEDS, &|c, r, _| {
            queue(c, r);
            args(c, &[Q]);
        });
    }

    /// Full (5); not full with the tail ahead of, level with and behind the head (plus 5).
    #[test]
    fn queue_count_boundary() {
        store_v0!(t, a_queue_count);
        run(t, 0x0028_3d28, SEEDS, &|c, r, _| {
            queue(c, r);
            args(c, &[Q]);
        });
    }

    /// Heads 0..4 and indices 0, 1, 4, 7 and -1 (a negative remainder).
    #[test]
    fn queue_at_boundary() {
        store_v0!(t, a_queue_at);
        run(t, 0x0028_3d70, SEEDS, &|c, r, _| {
            queue(c, r);
            let index = pick(r, &[0, 1, 4, 7, 0xffff_ffff]);
            args(c, &[Q, index]);
        });
    }

    /// Head and tail apart and level, the full flag clear, set and junk.
    #[test]
    fn queue_is_empty_boundary() {
        store_v0!(t, a_queue_is_empty);
        run(t, 0x0028_3da0, SEEDS, &|c, r, _| {
            queue(c, r);
            let tail = pick(r, &[0, 1, 2, 3, 4]);
            put32(c, Q + Q_TAIL, tail);
            args(c, &[Q]);
        });
    }

    /// Empty (false); a head entry copied out or not (a null buffer); the head wrapping.
    #[test]
    fn queue_pop_boundary() {
        store_v0!(t, a_queue_pop);
        run(t, 0x0028_3dc0, SEEDS, &|c, r, _| {
            queue(c, r);
            let tail = pick(r, &[0, 1, 2, 3, 4]);
            put32(c, Q + Q_TAIL, tail);
            let out = pick(r, &[0, OUT, OUT + 4, OUT + 0x20]);
            args(c, &[Q, out]);
        });
    }

    /// Full (false); the entry copied to the tail, the tail wrapping, and the full flag set when
    /// the tail reaches the head.
    #[test]
    fn queue_push_boundary() {
        store_v0!(t, a_queue_push);
        run(t, 0x0028_3c80, SEEDS, &|c, r, _| {
            queue(c, r);
            let tail = pick(r, &[0, 1, 2, 3, 4]);
            put32(c, Q + Q_TAIL, tail);
            let cmd = pick(r, &[CMD, CMD + 4, CMD + 0x20]);
            args(c, &[Q, cmd]);
        });
    }
}

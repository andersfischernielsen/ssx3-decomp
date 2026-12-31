//! `src/replay/playbackman.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-playbackman-1`): the playback manager's start/stop and file polling, the replay
//! cache (a run-length ring of recorded input frames), the input-frame reader/recorder and the
//! world-state writers.
//!
//! State stays in guest RAM where the register-level code still reads it, through named offsets.
//! The playback manager (`PlaybackMan`) has its input stream block (`+0x4`: capacity `+0x4`,
//! position `+0x8`, length `+0xc`, bytes `+0x10`), the embedded world-state frame (`+0x14`), the
//! game (`+0x5c`: its replay at `+0x28`, its race at `+0x84`), the level (`+0x60`), the live and
//! output pads (`+0x64`, `+0x68`), the mode (`+0x70`), the file entries (`+0x58`, 12 bytes each),
//! the current entry (`+0x74`) and the pending async file (`+0x78`). The replay cache has its
//! chunk count at `+0x0`, the read index and repeat offset at `+0x4` and `+0x8` and the 8-byte
//! chunks from `+0xc` (the low 12 bits of the first word are the repeat count).
//!
//! Calls into code that is still register-level (the replay and AI functions, the allocator, the
//! process list, the stream's virtual `Write`, the pad update, the async file layer) and the same
//! unit's functions called by the old bodies are `gcall`s / `gvcall`s by address, so the call logs
//! match the old bodies'. The values the old bodies leave in argument registers that a callee
//! reads (the `a2` of `Replay_SetState`, the `a2` of `WorldState_Write`, the `flags` of the
//! `ReplayCache_Free` call) are passed on.
//!
//! Floats go through [`FpuF32`] in the old operation order (the byte-to-button scale and the
//! `value * 255` quantisation), since the results reach guest memory.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames (the
//! buffers a callee reads or fills are lent guest memory, `scratch::lend`, for the calls; the float
//! buffer of the input frame holds the 255 channels a byte count allows where the old frame held
//! 24), register garbage.

#[cfg(test)]
const SNAPSHOT_HOOK_A: u32 = 0x0026_ed88;
#[cfg(test)]
const SNAPSHOT_HOOK_B: u32 = 0x0026_ed90;
/// `Replay_AllocSnapshot(replay)` and the two empty snapshot hooks `(snapshot, flag)`.
#[cfg(test)]
const ALLOC_SNAPSHOT: u32 = 0x0027_0130;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::{Input, read_input};
use ssx3_game_base::obj_node::node_instance;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_player_fields};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::replay::{read_replay, replay_state, with_frame, with_replay};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `PlaybackMan_Stop(this)`: stops whatever mode the manager is in.
const PLAYBACK_MAN_STOP: u32 = 0x0026_cdf8;
/// `EA_MemSet(dst, value, n)`.
#[cfg(test)]
const EA_MEM_SET: u32 = 0x003e_6448;
/// `WorldState_Save(replay, out, desc)`.
#[cfg(test)]
const WORLD_STATE_SAVE: u32 = 0x0026_d7d0;
/// `WorldState_Restore(replay, frame)`.
#[cfg(test)]
const WORLD_STATE_RESTORE: u32 = 0x0026_dbd0;
/// `PlaybackMan_SaveWorldState(this)` and `PlaybackMan_RestoreWorldState(this)`.
#[cfg(test)]
const PLAYBACK_SAVE_WORLD: u32 = 0x0026_cbb8;
#[cfg(test)]
const PLAYBACK_RESTORE_WORLD: u32 = 0x0026_cc18;
/// `AI_DestroyMissionRiders(level)` and `AI_SetupMissionRider(level)`.
const AI_DESTROY_MISSION_RIDERS: u32 = 0x0012_af68;
const AI_SETUP_MISSION_RIDER: u32 = 0x0012_8ac0;
/// `Replay_SetState(replay, state)`.
#[cfg(test)]
const REPLAY_SET_STATE: u32 = 0x0026_f4a0;
/// `Rand_RestoreGameState(state)`.
#[cfg(test)]
const RAND_RESTORE_GAME_STATE: u32 = 0x0031_7908;
/// `GameCamera_SetTargetRider(camera, rider)`.
const CAMERA_SET_TARGET_RIDER: u32 = 0x0015_edc8;
/// `operator new(size, tag, flags, 0)`, `__builtin_delete(p)`, `EA_MemFree(p)`, `MEM_Free(p)`.
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;
#[cfg(test)]
const MEM_FREE: u32 = 0x0025_23a8;
/// `ReplayCache_Free(cache)` and `ReplayCache_Reset(cache)`.
#[cfg(test)]
const REPLAY_CACHE_FREE: u32 = 0x0026_d130;
#[cfg(test)]
const REPLAY_CACHE_RESET: u32 = 0x0026_d168;
/// `ReplayCache_PushFrame`, `RecordFrame` and `ReadFrame`.
#[cfg(test)]
const REPLAY_CACHE_PUSH_FRAME: u32 = 0x0026_d228;
#[cfg(test)]
const REPLAY_CACHE_RECORD_FRAME: u32 = 0x0026_d2b0;
#[cfg(test)]
const REPLAY_CACHE_READ_FRAME: u32 = 0x0026_d420;
/// `WorldState_Write(replay, out)`.
#[cfg(test)]
const WORLD_STATE_WRITE: u32 = 0x0026_d818;
/// `InputPad_Update(pad, n, values)`.
#[cfg(test)]
const INPUT_PAD_UPDATE: u32 = 0x0032_1298;
/// `AsyncFile_IsDone(handle)` and `AsyncFile_GetResult(handle, &data, &size)`.
#[cfg(test)]
const ASYNC_FILE_IS_DONE: u32 = 0x003d_f980;
#[cfg(test)]
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
/// `EA_MemCopy(dst, src, n)` and `memcmp(a, b, n)`.
#[cfg(test)]
const EA_MEM_COPY: u32 = 0x003e_6574;
const MEMCMP: u32 = 0x0041_5fc8;
/// `ProcessList_First(manager, list)` and `ProcessList_Next(manager, node, list)`.
const PROCESS_LIST_FIRST: u32 = 0x0035_4ea8;
const PROCESS_LIST_NEXT: u32 = 0x0035_4ef8;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXApp` pointer (`gp - 0x848`): its `Game` at `+0x84`, the game's replay at `+0x28` of that.
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_REPLAY: u32 = 0x28;
/// The process manager (`gp + 0x2898`).
const PROCESS_MANAGER: u32 = 0x004a_5988;
/// The byte-to-button scales (`gp - 0x4920`, `gp - 0x491c`: both 1/255).
const PLAY_SCALE: u32 = 0x0049_e7d0;
const RECORD_SCALE: u32 = 0x0049_e7d4;
/// `255.0`.
const F255: u32 = 0x437f_0000;
/// The allocation tags of the file entries' buffers and of the cache buffer.
const PLAYBACK_ALLOC_NAME: u32 = 0x0048_1560;
const CACHE_ALLOC_NAME: u32 = 0x0048_15a0;

// A `PlaybackMan`.
const PBM_STREAM: u32 = 0x4;
const PBM_WORLD_STATE: u32 = 0x10;
const PBM_FRAME: u32 = 0x14;
const PBM_ENTRIES: u32 = 0x58;
const PBM_GAME: u32 = 0x5c;
const PBM_LEVEL: u32 = 0x60;
const PBM_LIVE_PAD: u32 = 0x64;
const PBM_OUT_PAD: u32 = 0x68;
const PBM_MODE: u32 = 0x70;
const PBM_CURRENT: u32 = 0x74;
const PBM_HANDLE: u32 = 0x78;
const MODE_PLAY: u32 = 1;
const MODE_RECORD: u32 = 3;

// The input stream block.
const STREAM_CAPACITY: u32 = 0x4;
const STREAM_POS: u32 = 0x8;
const STREAM_LEN: u32 = 0xc;
const STREAM_BYTES: u32 = 0x10;
/// The recorded random frame (`+0x1c210`) and random state (`+0x1c214`) behind the bytes.
const STREAM_RANDOM_FRAME: u32 = 0x1_c210;
const STREAM_RANDOM_STATE: u32 = 0x1_c214;
/// The block's size and header (the magic, the payload size).
const STREAM_BLOCK: u32 = 0x1_c22c;
const STREAM_MAGIC: u32 = 0xdbac_0101;
const STREAM_PAYLOAD: u32 = 0x1_c200;

// The level: `+0x8`, `+0x28` and the mission rider's controller `+0x70` (its rider link `+0x18`).
#[cfg(test)]
const LEVEL_FIELD8: u32 = 0x8;
#[cfg(test)]
const LEVEL_FIELD28: u32 = 0x28;
#[cfg(test)]
const LEVEL_RIDER: u32 = 0x70;
const CONTROLLER_RIDER: u32 = 0x18;

// The words of a `Replay` the fixtures lay (the code reads them through the typed `Replay`):
// `State`, `Loaded`, `EndReplay`, `ReplayError`, `ShowError` and `RecordTick`.
#[cfg(test)]
const R_STATE: u32 = 0x0;
#[cfg(test)]
const R_LOADED: u32 = 0x608;
#[cfg(test)]
const R_END_REPLAY: u32 = 0x60c;
#[cfg(test)]
const R_REPLAY_ERROR: u32 = 0x610;
#[cfg(test)]
const R_SHOW_ERROR: u32 = 0x614;
#[cfg(test)]
const R_RECORD_TICK: u32 = 0x3c8;
/// `cReplayFrame::Ranking` (`+0x20`), for the slot `setRanking` is never given.
const FRAME_RANKING: u32 = 0x20;
/// The state `Replay_SetState` is given when playback starts, and what the full cache flags.
const STATE_PLAYBACK: u32 = 14;
const BUSY_VALUE: u32 = 0xb4;

// A file entry (`+0x4`: buffer, `+0x8`: size).
const ENTRY_SIZE: u32 = 12;
const ENTRY_BUFFER: u32 = 0x4;
const ENTRY_BYTES: u32 = 0x8;

// A `ReplayCache`.
const RC_COUNT: u32 = 0x0;
const RC_INDEX: u32 = 0x4;
const RC_OFFSET: u32 = 0x8;
const RC_CHUNKS: u32 = 0xc;
const RC_CAPACITY: i32 = 4096;
const RC_BUFFER_SIZE: u32 = 0x8000;
const REPEAT_MASK: u32 = 0xfff;

// The pad's guest layout, for the fixtures (`ssx3_game_input::pad`): the count at `+0x0`, the
// buttons (`0x1c` bytes, the value at `+0x4` from the button before).
#[cfg(test)]
const PAD_CHANNEL_SIZE: u32 = 0x1c;
#[cfg(test)]
const PAD_VALUE: u32 = 0x4;

// The process list: a node's object (`+0x18`, the id at `+0x78` of it), its vtable (`+0xc`, the
// save at slot 12). The stream's `Write` is slot 1 of the vtable at `+0x0`.
#[cfg(test)]
const NODE_OBJECT: u32 = 0x18;
const OBJECT_ID: u32 = 0x78;
const NODE_VTABLE: u32 = 0xc;
const VT_STREAM_WRITE: u32 = 1;
const VT_NODE_SAVE: u32 = 12;
const DEAD_LIST: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The game's replay (`SSXApp->Game->replay`), for the functions that read the world through the
/// global.
fn game_replay(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    c.read_object::<GameModule, _>(game, |g| g.replay)
}

/// The replay of a manager: `this->game->replay`.
fn pbm_replay(c: &mut Cpu, this: u32) -> u32 {
    let game = rd32(c, this + PBM_GAME);
    c.read_object::<GameModule, _>(game, |g| g.replay)
}

// --- Playback manager. -------------------------------------------------------------------------

/// `void PlaybackMan_Reset(this)` (0x26ca90): stop, clear the state words and re-arm the header
/// of the stream block (zeroed, magic and payload size).
pub fn playback_man_reset(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, PLAYBACK_MAN_STOP, [this])?;
    let block = rd32(c, this + PBM_STREAM);
    wr32(c, this + PBM_MODE, 0);
    wr32(c, this + PBM_WORLD_STATE, 0);
    if block != 0 {
        ssx3_game_libc::mem::call_ea_mem_set(c, block, 0, STREAM_BLOCK)?;
        wr32(c, block + 4, STREAM_PAYLOAD);
        wr32(c, block, STREAM_MAGIC);
    }
    Ok(())
}

/// `void PlaybackMan_SaveWorldState(this)` (0x26cbb8): save one world-state snapshot (once: the
/// `+0x10` latch) of the replay into the embedded frame, with the frame descriptor `{ 1, 0, 0 }`.
pub fn playback_man_save_world_state(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + PBM_WORLD_STATE) == 0 {
        let replay = pbm_replay(c, this);
        // The descriptor `WorldState_Save` reads: guest memory.
        lend(c, 0x10, |c, desc| -> R<()> {
            // `short type = 1; char a = 0; char b = 0`.
            wr32(c, desc, 1);
            call_world_state_save(c, replay, this + PBM_FRAME, desc)?;
            Ok(())
        })?;
        wr32(c, this + PBM_WORLD_STATE, 1);
    }
    Ok(())
}

/// `void PlaybackMan_RestoreWorldState(this)` (0x26cc18): restore the saved world state when one
/// is pending.
pub fn playback_man_restore_world_state(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + PBM_WORLD_STATE) != 0 {
        let replay = pbm_replay(c, this);
        call_world_state_restore(c, replay, this + PBM_FRAME, 0, 0)?;
    }
    Ok(())
}

/// `void PlaybackMan_StartPlayback(this)` (0x26cc48): if not already running and the stream has
/// data, purge the mission riders, put the replay in the playback state, save the world state,
/// restore the random state of the recording, enter playback mode and point the camera at the
/// level's rider.
pub fn playbackman_start_playback(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + PBM_MODE) != 0 {
        return Ok(());
    }
    let block = rd32(c, this + PBM_STREAM);
    if (rd32(c, block + STREAM_LEN) as i32) <= 0 {
        return Ok(());
    }
    let level = rd32(c, this + PBM_LEVEL);
    c.release_object(level);
    gcall(c, AI_DESTROY_MISSION_RIDERS, [level])?;
    let level = rd32(c, this + PBM_LEVEL);
    c.release_object(level);
    gcall(c, AI_SETUP_MISSION_RIDER, [level])?;
    let replay = pbm_replay(c, this);
    // `replay->saved = replay->state`, and the state word stays in `a2` for the callee.
    let _state = with_replay(c, replay, |r| {
        r.save_state = r.state;
        r.state
    });
    crate::replay_stream::call_set_state(c, replay, STATE_PLAYBACK)?;
    call_save_world_state(c, this)?;
    let block = rd32(c, this + PBM_STREAM);
    wr32(c, block + STREAM_POS, 0);
    let block = rd32(c, this + PBM_STREAM);
    ssx3_game_bx::bxrandom::call_rand_restore_game_state(c, block + STREAM_RANDOM_STATE)?;
    let block = rd32(c, this + PBM_STREAM);
    let level = rd32(c, this + PBM_LEVEL);
    let frame = rd32(c, block + STREAM_RANDOM_FRAME);
    c.object::<Ai>(level).tick = frame as i32;
    wr32(c, this + PBM_MODE, MODE_PLAY);
    let level = rd32(c, this + PBM_LEVEL);
    let controller = c.read_object::<Ai, _>(level, |a| a.mission_rider);
    let target = if controller != 0 {
        vbase(c, controller + CONTROLLER_RIDER)
    } else {
        0
    };
    let game = rd32(c, this + PBM_GAME);
    let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let camera = view_camera(c, view_man, 0);
    gcall(c, CAMERA_SET_TARGET_RIDER, [camera, target])?;
    Ok(())
}

/// `void PlaybackMan_StopPlayback(this)` (0x26cd20): when playing, purge the mission riders,
/// restore the replay's saved state and the world, leave playback mode and point the camera at
/// the level's saved target.
pub fn playback_man_stop_playback(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + PBM_MODE) != MODE_PLAY {
        return Ok(());
    }
    let level = rd32(c, this + PBM_LEVEL);
    c.release_object(level);
    gcall(c, AI_DESTROY_MISSION_RIDERS, [level])?;
    let level = rd32(c, this + PBM_LEVEL);
    c.release_object(level);
    gcall(c, AI_SETUP_MISSION_RIDER, [level])?;
    let replay = pbm_replay(c, this);
    let saved = read_replay(c, replay, |r| r.save_state);
    crate::replay_stream::call_set_state(c, replay, saved)?;
    call_restore_world_state(c, this)?;
    wr32(c, this + PBM_MODE, 0);
    let game = rd32(c, this + PBM_GAME);
    let level = rd32(c, this + PBM_LEVEL);
    let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let target = c.read_object::<Ai, _>(level, |a| a.riders[0]);
    let camera = view_camera(c, view_man, 0);
    gcall(c, CAMERA_SET_TARGET_RIDER, [camera, target])?;
    Ok(())
}

/// `bool PlaybackMan_ReadInputFrame(this)` (0x26ce50): one replay frame of input. Playing back:
/// read `n` and `n` button bytes from the stream, scale them to floats and feed them to the
/// output pad. Recording: write the live pad's `n` channel values as bytes (`value * 255`,
/// truncated), feed the quantised values back the same way and grow the stream. Returns 1 when
/// the stream is exhausted (playing) or full (recording), else 0 (any other mode: 0).
pub fn playback_man_read_input_frame(c: &mut Cpu, this: u32) -> R<u32> {
    let mode = rd32(c, this + PBM_MODE);
    if mode == MODE_PLAY {
        let block = rd32(c, this + PBM_STREAM);
        let pos = rd32(c, block + STREAM_POS);
        let len = rd32(c, block + STREAM_LEN);
        if (pos as i32) >= (len as i32) {
            return Ok(1);
        }
        let at = block.wrapping_add(pos).wrapping_add(STREAM_BYTES);
        let n = c.lbu(at) as u32;
        let mut values = Vec::new();
        if n != 0 {
            let scale = FpuF32(rd32(c, PLAY_SCALE));
            for i in 0..n {
                let byte = c.lbu(at.wrapping_add(1 + i)) as i32;
                values.push((FpuF32::from_i32(byte) * scale).0);
            }
        }
        let block = rd32(c, this + PBM_STREAM);
        let pos = rd32(c, block + STREAM_POS);
        wr32(c, block + STREAM_POS, pos.wrapping_add(1).wrapping_add(n));
        let pad = rd32(c, this + PBM_OUT_PAD);
        update_pad(c, pad, n, &values)?;
        Ok(0)
    } else if mode == MODE_RECORD {
        let block = rd32(c, this + PBM_STREAM);
        let capacity = rd32(c, block + STREAM_CAPACITY);
        let pos = rd32(c, block + STREAM_POS);
        if (pos as i32) >= (capacity.wrapping_sub(0x18) as i32) {
            return Ok(1);
        }
        // The live pad's count and button values.
        let pad = rd32(c, this + PBM_LIVE_PAD);
        let (n, live) = ssx3_game_input::pad::read(c, pad, |p| {
            let values: Vec<FpuF32> = (0..p.count.max(0))
                .map(|i| p.button(i).map_or(FpuF32(0), |b| b.value))
                .collect();
            (p.count as u32, values)
        });
        let mut at = block.wrapping_add(pos).wrapping_add(STREAM_BYTES);
        c.sb(at, n as u64);
        at = at.wrapping_add(1);
        let mut values = Vec::new();
        if (n as i32) > 0 {
            let scale = FpuF32(rd32(c, RECORD_SCALE));
            for value in live {
                let byte = (value * FpuF32(F255)).to_i32();
                c.sb(at, byte as u64);
                at = at.wrapping_add(1);
                values.push((FpuF32::from_i32(byte & 0xff) * scale).0);
            }
        }
        let block = rd32(c, this + PBM_STREAM);
        let pos = rd32(c, block + STREAM_POS);
        wr32(c, block + STREAM_POS, pos.wrapping_add(1).wrapping_add(n));
        let block = rd32(c, this + PBM_STREAM);
        let len = rd32(c, block + STREAM_LEN);
        wr32(c, block + STREAM_LEN, len.wrapping_add(1).wrapping_add(n));
        let pad = rd32(c, this + PBM_OUT_PAD);
        update_pad(c, pad, n, &values)?;
        Ok(0)
    } else {
        Ok(0)
    }
}

/// `InputPad_Update(pad, n, values)` with the `n` channel values (float bits) in guest memory,
/// where the callee reads them (the old frame's 0x400 bytes).
fn update_pad(c: &mut Cpu, pad: u32, n: u32, values: &[u32]) -> R<u32> {
    lend(c, 0x400, |c, at| {
        for (i, &v) in (0u32..).zip(values) {
            wr32(c, at.wrapping_add(4 * i), v);
        }
        ssx3_game_input::inputmap::call_pad_update(c, pad, n, at)
    })
}

/// `void PlaybackMan_PollFileLoad(this)` (0x26c5f8): when the pending async load (`+0x78`) has
/// finished, take its result; if it holds data, copy it into a new buffer of the current entry
/// (`entries[cur]`: buffer, size) and free the loaded block. The handle is then cleared (-1),
/// also when the file held nothing (the block is then not freed, as before).
pub fn playback_man_poll_file_load(c: &mut Cpu, this: u32) -> R<()> {
    let handle = rd32(c, this + PBM_HANDLE);
    if (handle as i32) < 0 {
        return Ok(());
    }
    if ssx3_game_sys::ea_stream_file::call_is_done(c, handle)? != 1 {
        return Ok(());
    }
    let entry_at = |c: &mut Cpu| {
        let cur = rd32(c, this + PBM_CURRENT);
        let entries = rd32(c, this + PBM_ENTRIES);
        cur.wrapping_mul(ENTRY_SIZE).wrapping_add(entries)
    };
    // The two result words `AsyncFile_GetResult` fills: guest memory, read once after the call.
    let handle = rd32(c, this + PBM_HANDLE);
    let (data, size) = lend(c, 0x10, |c, out| -> R<(u32, u32)> {
        wr32(c, out, 0);
        wr32(c, out + 4, 0);
        ssx3_game_sys::ea_stream_file::call_get_result(c, handle, out, out + 4)?;
        Ok((rd32(c, out), rd32(c, out + 4)))
    })?;
    if data != 0 && (size as i32) > 0 {
        let entry = entry_at(c);
        let buffer = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            size,
            PLAYBACK_ALLOC_NAME,
            0x2000_0000,
            0,
        )?;
        wr32(c, entry + ENTRY_BUFFER, buffer);
        let entry = entry_at(c);
        wr32(c, entry + ENTRY_BYTES, size);
        let entry = entry_at(c);
        let buffer = rd32(c, entry + ENTRY_BUFFER);
        ssx3_game_libc::mem::call_ea_mem_copy(c, buffer, data, size)?;
        ssx3_game_mem::block_alloc::call_free(c, data)?;
    }
    wr32(c, this + PBM_HANDLE, u32::MAX);
    Ok(())
}

// --- Replay cache. -----------------------------------------------------------------------------

/// `ReplayCache* ReplayCache_ctor(this)` (0x26d0a0): allocate the 32 KiB chunk buffer, store it
/// at `+0xc` and reset the cache. Returns `this`.
pub fn replay_cache_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    let buffer = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        RC_BUFFER_SIZE,
        CACHE_ALLOC_NAME,
        0,
        0,
    )?;
    wr32(c, this + RC_CHUNKS, buffer);
    call_cache_reset(c, this)?;
    Ok(this)
}

/// `void ReplayCache_dtor(this, flags)` (0x26d0e8): free the buffer, then `operator delete` the
/// cache when `flags & 1`.
pub fn replay_cache_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    call_cache_free(c, this)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void ReplayCache_Free(this)` (0x26d130): release the chunk buffer (if any) and clear it.
pub fn replay_cache_free(c: &mut Cpu, this: u32) -> R<()> {
    let buffer = rd32(c, this + RC_CHUNKS);
    if buffer != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
        wr32(c, this + RC_CHUNKS, 0);
    }
    Ok(())
}

/// `void ReplayCache_Reset(this)` (0x26d168): zero the count, the read index and the repeat
/// offset.
pub fn replay_cache_reset(c: &mut Cpu, this: u32) {
    wr32(c, this + RC_OFFSET, 0);
    wr32(c, this + RC_COUNT, 0);
    wr32(c, this + RC_INDEX, 0);
}

/// `void ReplayCache_PushFrame(this, frame)` (0x26d228): append an 8-byte frame as a new chunk
/// (repeat count 1), or, when the cache holds 4096 chunks, flag the game's replay as busy
/// (`+0x610 = 1`, `+0x614 = 0xb4`).
pub fn replay_cache_push_frame(c: &mut Cpu, this: u32, frame: u32) {
    let count = rd32(c, this + RC_COUNT) as i32;
    if count < RC_CAPACITY {
        let base = rd32(c, this + RC_CHUNKS);
        let slot = Addr(base.wrapping_add((count as u32) << 3));
        let data = Addr(frame).read_u64_unaligned(c);
        slot.write_u64_unaligned(c, data);
        // The slot is looked up again, as the old body did.
        let count = rd32(c, this + RC_COUNT);
        let base = rd32(c, this + RC_CHUNKS);
        let slot = base.wrapping_add(count << 3);
        let header = rd32(c, slot);
        wr32(c, slot, (header & !REPEAT_MASK) | 1);
        let count = rd32(c, this + RC_COUNT);
        wr32(c, this + RC_COUNT, count.wrapping_add(1));
    } else {
        let replay = game_replay(c);
        with_replay(c, replay, |r| {
            r.show_error = BUSY_VALUE as i32;
            r.replay_error = 1;
        });
    }
}

/// `bool ReplayCache_ReadFrame(this, out)` (0x26d420): pop one recorded 8-byte frame (clear
/// `out` first); the repeat offset is loaded from the chunk when it ran out, and the read index
/// moves on when the chunk's repeats are used up. Returns 0 when the cache is empty.
pub fn replay_cache_read_frame(c: &mut Cpu, this: u32, out: u32) -> R<u32> {
    ssx3_game_libc::mem::call_ea_mem_set(c, out, 0, 8)?;
    let index = rd32(c, this + RC_INDEX);
    let count = rd32(c, this + RC_COUNT);
    if (index as i32) >= (count as i32) {
        return Ok(0);
    }
    if (rd32(c, this + RC_OFFSET) as i32) <= 0 {
        let base = rd32(c, this + RC_CHUNKS);
        let header = rd32(c, base.wrapping_add(index << 3));
        wr32(c, this + RC_OFFSET, header & REPEAT_MASK);
    }
    let index = rd32(c, this + RC_INDEX);
    let base = rd32(c, this + RC_CHUNKS);
    let data = Addr(base.wrapping_add(index << 3)).read_u64_unaligned(c);
    Addr(out).write_u64_unaligned(c, data);
    let offset = rd32(c, this + RC_OFFSET).wrapping_sub(1);
    wr32(c, this + RC_OFFSET, offset);
    if (offset as i32) <= 0 {
        let index = rd32(c, this + RC_INDEX);
        wr32(c, this + RC_INDEX, index.wrapping_add(1));
    }
    Ok(1)
}

/// `bool RunList_Seek(this, pos)` (0x26d4d8): find the chunk holding position `pos` (the sum of
/// the repeat counts) and set the read index to it and the repeat offset to what is left of it.
/// Returns false when `pos` is past the end (nothing is written).
pub fn run_list_seek(c: &mut Cpu, this: u32, pos: u32) -> bool {
    let count = rd32(c, this + RC_COUNT) as i32;
    if count <= 0 {
        return false;
    }
    let chunks = rd32(c, this + RC_CHUNKS);
    let mut total = rd32(c, chunks) & REPEAT_MASK;
    let mut index = 0i32;
    let mut at = chunks.wrapping_add(8);
    while pos >= total {
        index += 1;
        if index >= count {
            return false;
        }
        total = total.wrapping_add(rd32(c, at) & REPEAT_MASK);
        at = at.wrapping_add(8);
    }
    wr32(c, this + RC_INDEX, index as u32);
    wr32(c, this + RC_OFFSET, total.wrapping_sub(pos));
    true
}

/// `int ReplayCache_RecordFrame(this, frame)` (0x26d2b0): run-length record one 8-byte frame.
/// When the last chunk (repeat count masked out) equals the frame and its count is below 0xfff,
/// the count goes up; otherwise the frame is pushed as a new chunk. Returns 1.
pub fn replay_cache_record_frame(c: &mut Cpu, this: u32, frame: u32) -> R<u32> {
    let count = rd32(c, this + RC_COUNT) as i32;
    if count <= 0 {
        call_cache_push_frame(c, this, frame)?;
        return Ok(1);
    }
    let chunks = rd32(c, this + RC_CHUNKS);
    let offset = ((count as u32).wrapping_sub(1)) << 3;
    // The last chunk with its repeat count cleared, in guest memory for `memcmp`.
    let chunk = Addr(offset.wrapping_add(chunks)).read_u64_unaligned(c);
    let differs = lend(c, 0x10, |c, key| {
        c.sd(key, chunk & !(REPEAT_MASK as u64));
        gcall(c, MEMCMP, [key, frame, 8])
    })?;
    if differs == 0 {
        let chunks = rd32(c, this + RC_CHUNKS);
        let at = offset.wrapping_add(chunks);
        let word = rd32(c, at);
        let repeat = word & REPEAT_MASK;
        if repeat < REPEAT_MASK {
            wr32(c, at, (word & !REPEAT_MASK) | ((repeat + 1) & REPEAT_MASK));
            return Ok(1);
        }
    }
    call_cache_push_frame(c, this, frame)?;
    Ok(1)
}

/// `int ReplayCache_Update(this, frame)` (0x26d178): once per tick, by the replay's mode
/// (`replay->state`): mode 0 records `frame` unless one of the replay's busy flags is set (then
/// 1), modes 10 to 12 and 14 return 0, modes 1, 2 and 4 read the next recorded frame into `frame`
/// (its result), the rest return 1. A cache without a chunk buffer returns 0.
pub fn replay_cache_update(c: &mut Cpu, this: u32, frame: u32) -> R<u32> {
    if rd32(c, this + RC_CHUNKS) == 0 {
        return Ok(0);
    }
    let replay = game_replay(c);
    let mode = replay_state(c, replay);
    match mode {
        0 => {
            let busy = read_replay(c, replay, |r| {
                r.end_replay != 0 || r.loaded != 0 || r.replay_error != 0
            });
            if busy {
                return Ok(1);
            }
            call_cache_record_frame(c, this, frame)?;
            Ok(0)
        }
        1 | 2 | 4 => call_cache_read_frame(c, this, frame),
        10..=12 | 14 => Ok(0),
        _ => Ok(1),
    }
}

/// `void cReplayFrame::setRanking(frame, slot, value)` (0x26d730, `Replay_SnapshotSetHighlightValue`):
/// `frame->ranking[slot] = value`.
pub fn replay_snapshot_set_highlight_value(c: &mut Cpu, frame: u32, slot: u32, value: u32) {
    if slot < 2 {
        with_frame(c, frame, |f| f.ranking[slot as usize] = value as i32);
    } else {
        // A player index the game never gives: the raw word, as the old body wrote it.
        wr32(
            c,
            frame.wrapping_add(slot << 2).wrapping_add(FRAME_RANKING),
            value,
        );
    }
}

// --- World state. ------------------------------------------------------------------------------

/// `void WorldState_Save(replay, out, desc)` (0x26d7d0): copy the 4-byte frame descriptor
/// (unaligned) into `out + 0x1c`, write the world state into `out` and stamp it with the replay's
/// frame counter (`out + 0x30`).
pub fn world_state_save(c: &mut Cpu, replay: u32, out: u32, desc: u32) -> R<()> {
    let word = word_unaligned(c, desc);
    with_frame(c, out, |f| f.set_frame_type_word(word));
    call_world_state_write(c, replay, out)?;
    let counter = read_replay(c, replay, |r| r.record_tick);
    with_frame(c, out, |f| f.frame_start_tick = counter);
    Ok(())
}

/// Count the nodes of list `list` of the process manager.
fn count_nodes(c: &mut Cpu, list: u32) -> R<u32> {
    let mut count = 0u32;
    let mut node = gcall(c, PROCESS_LIST_FIRST, [PROCESS_MANAGER, list])?;
    while node != 0 {
        count = count.wrapping_add(1);
        node = gcall(c, PROCESS_LIST_NEXT, [PROCESS_MANAGER, node, list])?;
    }
    Ok(count)
}

/// `void WorldState_WriteDeadObjects(this, s)` (0x26da88): count the nodes of list 8 of the
/// process manager, write the count as an 8-byte record (`s->Write(&rec, 8)`) and then, for each
/// node, the id (`+0x78`) of its object (`+0x18`) (`s->Write(&id, 4)`).
pub fn world_state_write_dead_objects(c: &mut Cpu, _this: u32, s: u32) -> R<()> {
    let count = count_nodes(c, DEAD_LIST)?;
    // The record and the id the stream's `Write` reads: guest memory.
    lend(c, 0x20, |c, buf| -> R<()> {
        wr32(c, buf, count);
        wr32(c, buf + 4, 0);
        gvcall(c, s, 0, VT_STREAM_WRITE, &[buf, 8])?;
        if (count as i32) > 0 {
            let mut node = gcall(c, PROCESS_LIST_FIRST, [PROCESS_MANAGER, DEAD_LIST])?;
            while node != 0 {
                let object = node_instance(c, node);
                let id = rd32(c, object + OBJECT_ID);
                wr32(c, buf + 0x10, id);
                gvcall(c, s, 0, VT_STREAM_WRITE, &[buf + 0x10, 4])?;
                node = gcall(c, PROCESS_LIST_NEXT, [PROCESS_MANAGER, node, DEAD_LIST])?;
            }
        }
        Ok(())
    })
}

/// `void WorldState_WriteObjects(this, s, list)` (0x26d988): count the nodes of list `list` of
/// the process manager, write the count as an 8-byte record (`s->Write(&rec, 8)`) and then let
/// each node save itself into the stream (`node->Save(s)`, slot 12 of its vtable at `+0xc`).
pub fn world_state_write_objects(c: &mut Cpu, _this: u32, s: u32, list: u32) -> R<()> {
    let count = count_nodes(c, list)?;
    // The count record the stream's `Write` reads: guest memory.
    lend(c, 0x20, |c, buf| {
        wr32(c, buf, count);
        wr32(c, buf + 4, 0);
        gvcall(c, s, 0, VT_STREAM_WRITE, &[buf, 8])
    })?;
    if (count as i32) > 0 {
        let mut node = gcall(c, PROCESS_LIST_FIRST, [PROCESS_MANAGER, list])?;
        while node != 0 {
            gvcall(c, node, NODE_VTABLE, VT_NODE_SAVE, &[s])?;
            node = gcall(c, PROCESS_LIST_NEXT, [PROCESS_MANAGER, node, list])?;
        }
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

macro_rules! adapter {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<u32> = $call;
            done($c, ra, r);
        }
    };
}

adapter!(a_reset, |c| {
    let a = arg(c, 0);
    playback_man_reset(c, a).map(|_| 0)
});
adapter!(a_save_world_state, |c| {
    let a = arg(c, 0);
    playback_man_save_world_state(c, a).map(|_| 0)
});
adapter!(a_restore_world_state, |c| {
    let a = arg(c, 0);
    playback_man_restore_world_state(c, a).map(|_| 0)
});
adapter!(a_start_playback, |c| {
    let a = arg(c, 0);
    playbackman_start_playback(c, a).map(|_| 0)
});
adapter!(a_stop_playback, |c| {
    let a = arg(c, 0);
    playback_man_stop_playback(c, a).map(|_| 0)
});
adapter!(a_read_input_frame, |c| {
    let a = arg(c, 0);
    playback_man_read_input_frame(c, a)
});
adapter!(a_poll_file_load, |c| {
    let a = arg(c, 0);
    playback_man_poll_file_load(c, a).map(|_| 0)
});
adapter!(a_cache_ctor, |c| {
    let a = arg(c, 0);
    replay_cache_ctor(c, a)
});
adapter!(a_cache_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cache_dtor(c, a, b).map(|_| 0)
});
adapter!(a_cache_free, |c| {
    let a = arg(c, 0);
    replay_cache_free(c, a).map(|_| 0)
});
adapter!(a_cache_read_frame, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cache_read_frame(c, a, b)
});
adapter!(a_cache_record_frame, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cache_record_frame(c, a, b)
});
adapter!(a_cache_update, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cache_update(c, a, b)
});
adapter!(a_world_state_save, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    world_state_save(c, a, b, d).map(|_| 0)
});
adapter!(a_write_dead_objects, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    world_state_write_dead_objects(c, a, b).map(|_| 0)
});
adapter!(a_write_objects, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    world_state_write_objects(c, a, b, d).map(|_| 0)
});

fn a_cache_reset(c: &mut Cpu) {
    let a = arg(c, 0);
    replay_cache_reset(c, a);
    ret(c);
}

fn a_cache_push_frame(c: &mut Cpu) {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cache_push_frame(c, a, b);
    ret(c);
}

fn a_run_list_seek(c: &mut Cpu) {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let r = run_list_seek(c, a, b);
    set_ret(c, r as u32);
    ret(c);
}

fn a_set_highlight_value(c: &mut Cpu) {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_snapshot_set_highlight_value(c, a, b, d);
    ret(c);
}

// --- Second list (`list-n6-replay-playbackman-2`): the snapshot writers, the manager's life
// cycle and file table. --------------------------------------------------------------------------
//
// Same rules as above. The values the old bodies leave in argument registers that a callee reads
// are passed on (the `a3` and `t0` of `ReplayStream_Decompress`, the four argument registers of
// `WorldState_Read` behind the `WorldState_Restore` forwarder, the `t0`/`t1` of `sprintf`). The
// loop that waits for the playback file (`PlaybackMan_LoadPlayback`) no longer delivers events at
// its back edge: its pump calls (`EATimer_ServiceCallbacks`, `THREAD_yieldticks`) let time pass
// natively. The resume entries of the old dispatcher bodies are gone with the unwinding.

/// `gp` of the game: the globals below are `gp`-relative.
const GAME_GP: u32 = 0x004a_30f0;
/// The two frame counters `WorldState_Write` stores behind the time, and the manager words whose
/// objects save into the stream (`gp + 0xce8`, `gp - 0x6f0`, `gp + 0xf00`, `gp + 0xf38`).
const GP_COUNTER_A: u32 = GAME_GP + 0x2a88;
const GP_COUNTER_B: u32 = GAME_GP + 0x2a8c;
const GP_OBJECT_HOLDER: u32 = GAME_GP + 0xce8;
const GP_CAMERA_MAN: u32 = GAME_GP.wrapping_sub(0x6f0);
const GP_EFFECT_MAN: u32 = GAME_GP + 0xf00;
const GP_PARTICLE_MAN: u32 = GAME_GP + 0xf38;
/// The format words of the file-name `sprintf` (`gp + 0x320`, `+ 0x324`, `+ 0x328`).
const GP_FORMAT_A: u32 = GAME_GP + 0x320;
const GP_FORMAT_B: u32 = GAME_GP + 0x324;
const GP_FORMAT_C: u32 = GAME_GP + 0x328;

/// `ReplayStream_RewindWrite(stream)` and `Rand_SaveGameState(&time)`.
#[cfg(test)]
const REPLAY_STREAM_REWIND_WRITE: u32 = 0x0026_e9c0;
#[cfg(test)]
const RAND_SAVE_GAME_STATE: u32 = 0x0031_78e0;
/// `BELibrary_GetInstance()`, `BELibrary_SaveState(be, stream)`, `BELibrary_GetInterface(be, 10)`,
/// `BEMissionInt_CountMissionsOnCurrentTrack(interface)` and `..._GetNthMission...(interface, n)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
#[cfg(test)]
const BE_SAVE_STATE: u32 = 0x0014_df08;
#[cfg(test)]
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
#[cfg(test)]
const BE_COUNT_MISSIONS: u32 = 0x0015_4278;
#[cfg(test)]
const BE_NTH_MISSION: u32 = 0x0015_4588;
/// The managers' savers: `(manager, stream)`; `FocusMan_SaveState(riders)` alone.
const AVALANCHE_SAVE_STATE: u32 = 0x002d_9cb0;
const WSCRIPT_SAVE_STATE: u32 = 0x0030_bb10;
const CROWD_2D_SAVE_STATE: u32 = 0x0022_9e20;
const CROWD_3D_SAVE_STATE: u32 = 0x0034_41a8;
const PARTICLE_SAVE: u32 = 0x0035_7ca8;
#[cfg(test)]
const FOCUS_SAVE_STATE: u32 = 0x0010_3480;
/// `WorldState_WriteObjects(this, stream, list)` and `WorldState_WriteDeadObjects(this, stream)`.
#[cfg(test)]
const WORLD_STATE_WRITE_OBJECTS: u32 = 0x0026_d988;
#[cfg(test)]
const WORLD_STATE_WRITE_DEAD_OBJECTS: u32 = 0x0026_da88;
/// `AsyncFile_Cancel(handle)`, `BigFile_dtor(file, 3)`, `PlaybackMan_FreeData(this)`.
const ASYNC_FILE_CANCEL: u32 = 0x003d_faf0;
#[cfg(test)]
const BIGFILE_DTOR: u32 = 0x0031_68e8;
#[cfg(test)]
const PLAYBACK_FREE_DATA: u32 = 0x0026_c898;
/// `strcpy`, `WorldStateStream_Reset`, `ReplayStream_SetBuffer`, `EA_MemAllocNamed`,
/// `WorldStateStream_ctor`, `ValuePair_SetFirst/SetSecond`, `sprintf`, `BigFile_ctor`,
/// `BigFile_Mount`.
#[cfg(test)]
const STRCPY: u32 = 0x0041_66f4;
#[cfg(test)]
const WORLD_STREAM_RESET: u32 = 0x0026_d628;
#[cfg(test)]
const REPLAY_STREAM_SET_BUFFER: u32 = 0x0026_e950;
#[cfg(test)]
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
#[cfg(test)]
const WORLD_STREAM_CTOR: u32 = 0x0026_d5e8;
const VALUE_PAIR_SET_FIRST: u32 = 0x0024_4400;
const VALUE_PAIR_SET_SECOND: u32 = 0x0024_4408;
const SPRINTF: u32 = 0x0041_7828;
#[cfg(test)]
const BIGFILE_CTOR: u32 = 0x0031_6898;
#[cfg(test)]
const BIGFILE_MOUNT: u32 = 0x0031_6978;
/// The file table's functions (this unit).
#[cfg(test)]
const PLAYBACK_FIND_FILE: u32 = 0x0026_cfe8;
#[cfg(test)]
const PLAYBACK_START_FILE_LOAD: u32 = 0x0026_c9f0;
#[cfg(test)]
const PLAYBACK_IS_FILE_LOADED: u32 = 0x0026_c998;
#[cfg(test)]
const PLAYBACK_POLL_FILE_LOAD: u32 = 0x0026_c5f8;
#[cfg(test)]
const PLAYBACK_APPLY_FILE: u32 = 0x0026_d020;
/// `EATimer_ServiceCallbacks(0)`, `THREAD_yieldticks(1)`.
#[cfg(test)]
const EA_TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
#[cfg(test)]
const THREAD_YIELD_TICKS: u32 = 0x003e_52b0;
/// `ReplayStream_Decompress(replay, pp, src, size, flags)`, `WorldState_Read` (the body behind
/// `WorldState_Restore`), `HUFF_decode(src, 0, dst)`, `AsyncFile_Load(name, 0x100)`.
#[cfg(test)]
const REPLAY_STREAM_DECOMPRESS: u32 = 0x0026_eab8;
#[cfg(test)]
const WORLD_STATE_READ: u32 = 0x0026_dbf0;
const HUFF_DECODE: u32 = 0x002c_85a0;
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;

// More `PlaybackMan` words: the location name (`+0x8`), the save data (`+0x4c`), the entry count
// (`+0x50`), the file-table capacity (`+0x54`), the pair at `+0x6c`.
const PBM_LOCATION: u32 = 0x8;
const PBM_SAVE_DATA: u32 = 0x4c;
const PBM_ENTRY_COUNT: u32 = 0x50;
const PBM_MAX_FILES: u32 = 0x54;
const PBM_PAIR: u32 = 0x6c;
/// The `Game`'s level (`+0xc`, the playback world).
#[cfg(test)]
const GAME_LEVEL: u32 = 0xc;
/// The allocation tags of the save data, the stream block, the file table, the pad words, the
/// value pair and the big file.
const SAVE_DATA_NAME: u32 = 0x0048_1570;
const BLOCK_NAME: u32 = 0x0048_1580;
const TABLE_NAME: u32 = 0x0048_1590;
const PAD_NAME: u32 = 0x0048_1550;
const PAIR_NAME: u32 = 0x004a_3420;
const BIGFILE_NAME: u32 = 0x004a_3428;
/// The vtable word a destroyed manager's stream frame gets.
const FRAME_VTABLE: u32 = 0x0048_1898;
/// The format word of the file name (`0x4a3430`).
const FILE_NAME_FORMAT: u32 = 0x004a_3430;
/// The file entry's key word, its bytes' keys: `-1` marks a free slot.
const ENTRY_KEY: u32 = 0x0;
const NODE_ENTRY_FREE: u32 = u32::MAX;
/// The world state of `PlaybackMan_ctor`'s level: its pad table (`+0x40`, then `+0xdf0`).
#[cfg(test)]
const LEVEL_PADS: u32 = 0x40;
#[cfg(test)]
const PADS_TABLE: u32 = OWN_FIELDS;
/// The game's vtable slot of the object save (`+0x40`) and the playback world's (`+0xcc`, slot
/// at `+0x38`); the playback world's riders (`+0xa4`).
const VT_GAME_SAVE: u32 = 8;
const WORLD_VTABLE: u32 = 0xcc;
const VT_WORLD_SAVE: u32 = 7;
#[cfg(test)]
const WORLD_RIDERS: u32 = 0xa4;
/// The save data's size, the stream block's `ReplayStream` payload size and the file table's
/// entry size.
const SAVE_DATA_SIZE: u32 = 0x1_4000;
const MISSION_INTERFACE: u32 = 10;
const PAIR_SIZE: u32 = 8;
const PAD_WORDS_SIZE: u32 = 0x2a4;

/// The four bytes at `at` as one little-endian word (the old bodies' unaligned `lwl`/`lwr`).
fn word_unaligned(c: &mut Cpu, at: u32) -> u32 {
    let mut bytes = [0u8; 4];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.lbu(at.wrapping_add(i as u32)) as u8;
    }
    u32::from_le_bytes(bytes)
}

/// The playback world of the game: `SSXApp->Game->level`.
fn game_level(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    c.read_object::<GameModule, _>(game, |g| g.ai)
}

/// `Snapshot* Replay_RecordSnapshot(replay, desc)` (0x26d760): take a free snapshot, copy the
/// 4-byte frame descriptor into it, write the world state into it, stamp it with the replay's
/// frame counter and run the (empty) snapshot hook; returns the snapshot.
pub fn replay_record_snapshot(c: &mut Cpu, this: u32, desc: u32) -> R<u32> {
    let snap = crate::replaycache::call_alloc_snapshot(c, this)?;
    let word = word_unaligned(c, desc);
    with_frame(c, snap, |f| f.set_frame_type_word(word));
    call_world_state_write(c, this, snap)?;
    let counter = read_replay(c, this, |r| r.record_tick);
    with_frame(c, snap, |f| f.frame_start_tick = counter);
    crate::frameptr::call_snapshot_empty_hook_a(c)?;
    Ok(snap)
}

/// `void WorldState_Write(this, stream)` (0x26d818, `cReplay::saveFrame`): rewind the stream and
/// write the time (0x18 bytes) and the two frame counters, then let the BE, the object manager,
/// the playback world and the other managers save into it, the live and dead objects and the
/// riders last.
pub fn world_state_write(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    crate::replay_stream::call_rewind_write(c, stream)?;
    // The time record `Rand_SaveGameState` fills and the counter word, both read by the stream's
    // `Write`: guest memory (the old frame's size and offsets).
    lend(c, 0x70, |c, buf| -> R<u32> {
        ssx3_game_bx::bxrandom::call_rand_save_game_state(c, buf)?;
        gvcall(c, stream, 0, VT_STREAM_WRITE, &[buf, 0x18])?;
        let counter = rd32(c, GP_COUNTER_A);
        wr32(c, buf.wrapping_add(0x20), counter);
        gvcall(c, stream, 0, VT_STREAM_WRITE, &[buf.wrapping_add(0x20), 4])?;
        let counter = rd32(c, GP_COUNTER_B);
        wr32(c, buf.wrapping_add(0x20), counter);
        gvcall(c, stream, 0, VT_STREAM_WRITE, &[buf.wrapping_add(0x20), 4])
    })?;
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    ssx3_game_be::be::call_be_library_save_state(c, be, stream)?;
    // `game->Save(stream)` and `playbackWorld->Save(stream)`.
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    c.release_object(game);
    gvcall(c, game, 0, VT_GAME_SAVE, &[stream])?;
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let world = c.read_object::<GameModule, _>(game, |g| g.ai);
    c.release_object(world);
    gvcall(c, world, WORLD_VTABLE, VT_WORLD_SAVE, &[stream])?;
    gcall(c, AVALANCHE_SAVE_STATE, [stream])?;
    for (global, saver) in [
        (GP_OBJECT_HOLDER, WSCRIPT_SAVE_STATE),
        (GP_CAMERA_MAN, CROWD_2D_SAVE_STATE),
        (GP_EFFECT_MAN, CROWD_3D_SAVE_STATE),
        (GP_PARTICLE_MAN, PARTICLE_SAVE),
    ] {
        let manager = rd32(c, global);
        gcall(c, saver, [manager, stream])?;
    }
    call_write_objects(c, this, stream, 1)?;
    call_write_dead_objects(c, this, stream)?;
    let level = game_level(c);
    let riders = c.read_object::<Ai, _>(level, |a| a.focus_man);
    // `a1` still holds the stream from the load above: the saver takes `(riders, stream)`.
    ssx3_game_ui::focusman::call_focus_man_save_state(c, riders, stream)?;
    Ok(())
}

/// `void PlaybackMan_FreeData(this)` (0x26c898): cancel the pending async read (`+0x78`, -1 =
/// none), free the per-entry buffers (`+0x58`, `+0x50` entries of 12 bytes: the buffer at `+4`
/// freed and cleared, the size at `+8` cleared), the entry table, the save data (`+0x4c`) and the
/// data block at `+4` (`delete`); clear the latch (`+0x10`) and the mode.
pub fn playback_man_free_data(c: &mut Cpu, this: u32) -> R<()> {
    let handle = rd32(c, this.wrapping_add(PBM_HANDLE));
    if handle as i32 != -1 {
        gcall(c, ASYNC_FILE_CANCEL, [handle])?;
        wr32(c, this.wrapping_add(PBM_HANDLE), u32::MAX);
    }
    if rd32(c, this.wrapping_add(PBM_ENTRIES)) != 0 {
        if (rd32(c, this.wrapping_add(PBM_ENTRY_COUNT)) as i32) > 0 {
            let mut i = 0i32;
            let mut off = 0u32;
            loop {
                let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
                let entry = table.wrapping_add(off);
                let buffer = rd32(c, entry.wrapping_add(ENTRY_BUFFER));
                if buffer != 0 {
                    ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
                    let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
                    wr32(c, table.wrapping_add(off).wrapping_add(ENTRY_BUFFER), 0);
                }
                let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
                wr32(c, table.wrapping_add(off).wrapping_add(ENTRY_BYTES), 0);
                i = i.wrapping_add(1);
                let count = rd32(c, this.wrapping_add(PBM_ENTRY_COUNT)) as i32;
                off = off.wrapping_add(ENTRY_SIZE);
                if i >= count {
                    break;
                }
            }
        }
        let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
        if table != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, table)?;
        }
        wr32(c, this.wrapping_add(PBM_ENTRIES), 0);
    }
    let save = rd32(c, this.wrapping_add(PBM_SAVE_DATA));
    if save != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, save)?;
        wr32(c, this.wrapping_add(PBM_SAVE_DATA), 0);
    }
    let data = rd32(c, this.wrapping_add(PBM_STREAM));
    wr32(c, this.wrapping_add(PBM_WORLD_STATE), 0);
    if data != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, data)?;
        wr32(c, this.wrapping_add(PBM_STREAM), 0);
    }
    wr32(c, this.wrapping_add(PBM_MODE), 0);
    Ok(())
}

/// `PlaybackMan::~PlaybackMan(this, flags)` (0x26c588): destroy the big file (`*this`, size
/// class 3), delete the pair and the pad words (`+0x6c`, `+0x68`), free the data, reset the stream
/// frame's vtable word (`+0x14`) and, with bit 0 of `flags`, delete `this`.
pub fn playback_man_dtor_2(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let file = rd32(c, this);
    if file != 0 {
        ssx3_game_bx::bigfile::call_big_file_dtor(c, file, 3)?;
    }
    let pair = rd32(c, this.wrapping_add(PBM_PAIR));
    ssx3_game_mem::delete::call_builtin_delete_a(c, pair)?;
    let pads = rd32(c, this.wrapping_add(PBM_OUT_PAD));
    ssx3_game_mem::delete::call_builtin_delete_a(c, pads)?;
    call_free_data(c, this)?;
    wr32(c, this.wrapping_add(PBM_FRAME), FRAME_VTABLE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void PlaybackMan_Init(this, location)` (0x26c6e8): copy the location name, clear the save
/// frame, allocate the save data (0x14000 bytes) and the stream block (zeroed, magic and payload
/// size), then build the file table: one free entry (id -1, no data) per slot of the capacity at
/// `+0x54`, then one id per mission of the current track.
pub fn playback_man_init(c: &mut Cpu, this: u32, location: u32) -> R<()> {
    let frame_stream = this.wrapping_add(PBM_FRAME);
    ssx3_game_libc::mem::call_strcpy(c, this.wrapping_add(PBM_LOCATION), location)?;
    wr32(c, this.wrapping_add(PBM_WORLD_STATE), 0);
    wr32(c, this.wrapping_add(PBM_HANDLE), u32::MAX);
    wr32(c, this.wrapping_add(PBM_CURRENT), u32::MAX);
    let save = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        SAVE_DATA_SIZE,
        SAVE_DATA_NAME,
        0,
        0,
    )?;
    wr32(c, this.wrapping_add(PBM_SAVE_DATA), save);
    crate::replaycache::call_world_state_stream_reset(c, frame_stream)?;
    let save = rd32(c, this.wrapping_add(PBM_SAVE_DATA));
    crate::frameptr::call_set_buffer(c, frame_stream, save, 0)?;
    let block =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, STREAM_BLOCK, BLOCK_NAME, 0, 0)?;
    wr32(c, this.wrapping_add(PBM_STREAM), block);
    ssx3_game_libc::mem::call_ea_mem_set(c, block, 0, STREAM_BLOCK)?;
    let max = rd32(c, this.wrapping_add(PBM_MAX_FILES));
    wr32(c, block, STREAM_MAGIC);
    wr32(c, block.wrapping_add(4), STREAM_PAYLOAD);
    let table = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        max.wrapping_mul(ENTRY_SIZE),
        TABLE_NAME,
        0x2000_0000,
        0,
    )?;
    wr32(c, this.wrapping_add(PBM_ENTRIES), table);
    if (rd32(c, this.wrapping_add(PBM_MAX_FILES)) as i32) > 0 {
        let mut i = 0i32;
        let mut off = 0u32;
        loop {
            let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
            wr32(
                c,
                table.wrapping_add(off).wrapping_add(ENTRY_KEY),
                NODE_ENTRY_FREE,
            );
            let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
            wr32(c, table.wrapping_add(off).wrapping_add(ENTRY_BUFFER), 0);
            let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
            wr32(c, table.wrapping_add(off).wrapping_add(ENTRY_BYTES), 0);
            i = i.wrapping_add(1);
            let max = rd32(c, this.wrapping_add(PBM_MAX_FILES)) as i32;
            off = off.wrapping_add(ENTRY_SIZE);
            if i >= max {
                break;
            }
        }
    }
    let _be = gcall(c, BE_GET_INSTANCE, [])?;
    let interface = ssx3_game_be::library::call_be_library_get_interface(c, MISSION_INTERFACE)?;
    let missions = ssx3_game_be::beintmission::call_be_mission_int_count_missions_on_current_track(
        c, interface,
    )?;
    wr32(c, this.wrapping_add(PBM_ENTRY_COUNT), missions);
    if (missions as i32) > 0 {
        let mut n = 0u32;
        let mut off = 0u32;
        loop {
            let id =
                ssx3_game_be::beintmission_2::call_be_mission_int_get_nth_mission_on_current_track(
                    c, interface, n,
                )?;
            n = n.wrapping_add(1);
            let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
            wr32(c, table.wrapping_add(off), id);
            let count = rd32(c, this.wrapping_add(PBM_ENTRY_COUNT)) as i32;
            off = off.wrapping_add(ENTRY_SIZE);
            if (n as i32) >= count {
                break;
            }
        }
    }
    Ok(())
}

/// `bool PlaybackMan_LoadPlayback(this, file)` (0x26caf8): when idle, find the file's entry,
/// start its load and wait for it (polling the async load and pumping the timer callbacks), apply
/// it, and say whether the stream then holds data.
pub fn playback_man_load_playback(c: &mut Cpu, this: u32, file: u32) -> R<u32> {
    if rd32(c, this.wrapping_add(PBM_MODE)) != 0 {
        return Ok(0);
    }
    let index = call_find_file(c, this, file)?;
    if (index as i32) < 0 {
        return Ok(0);
    }
    if call_start_file_load(c, this, file)? == 0 {
        return Ok(0);
    }
    while call_is_file_loaded(c, this, file)? == 0 {
        call_poll_file_load(c, this)?;
        ssx3_game_sys::ealib::call_adapt_timer_service_callbacks(c, 0)?;
        ssx3_game_sys::eafile::call_adapt_yieldticks(c, 1)?;
    }
    if call_apply_file(c, this, index)? == 0 {
        return Ok(0);
    }
    let block = rd32(c, this.wrapping_add(PBM_STREAM));
    let len = rd32(c, block.wrapping_add(STREAM_LEN));
    Ok(((len as i32) > 0) as u32)
}

/// `void PlaybackMan_ClearWorldStateSaved(this)` (0x26cbb0): clear the saved-world-state latch.
pub fn playback_man_clear_world_state_saved(c: &mut Cpu, this: u32) {
    wr32(c, this.wrapping_add(PBM_WORLD_STATE), 0);
}

/// `void PlaybackMan_StartRecording(this)` (0x26cd98): save the world state, clear the stream's
/// position and enter recording mode (2).
pub fn playback_man_start_recording(c: &mut Cpu, this: u32) -> R<()> {
    call_save_world_state(c, this)?;
    let block = rd32(c, this.wrapping_add(PBM_STREAM));
    wr32(c, block.wrapping_add(STREAM_POS), 0);
    wr32(c, this.wrapping_add(PBM_MODE), 2);
    Ok(())
}

/// `void PlaybackMan_StopRecording(this)` (0x26cdd0): restore the world state, leave the mode.
pub fn playback_man_stop_recording(c: &mut Cpu, this: u32) -> R<()> {
    call_restore_world_state(c, this)?;
    wr32(c, this.wrapping_add(PBM_MODE), 0);
    Ok(())
}

/// `int PlaybackMan_FindFile(this, key)` (0x26cfe8): the index of the first file entry (count at
/// `+0x50`, 12-byte entries at `+0x58`, the key in the first word) with this key, or -1.
pub fn playback_man_find_file(c: &mut Cpu, this: u32, key: u32) -> i32 {
    let count = rd32(c, this.wrapping_add(PBM_ENTRY_COUNT)) as i32;
    if count > 0 {
        let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
        for i in 0..count {
            let entry = table.wrapping_add((i as u32).wrapping_mul(ENTRY_SIZE));
            if rd32(c, entry.wrapping_add(ENTRY_KEY)) == key {
                return i;
            }
        }
    }
    -1
}

/// `bool PlaybackMan_ApplyFile(this, index)` (0x26d020): an entry whose data is loaded is decoded
/// into the stream block (`HUFF_decode(buffer, 0, block)`, returns 1); otherwise the block is
/// cleared and re-armed with its header (returns 0).
pub fn playback_man_apply_file(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
    let entry = table.wrapping_add(index.wrapping_mul(ENTRY_SIZE));
    let buffer = rd32(c, entry.wrapping_add(ENTRY_BUFFER));
    if buffer != 0 {
        let block = rd32(c, this.wrapping_add(PBM_STREAM));
        gcall(c, HUFF_DECODE, [buffer, 0, block])?;
        Ok(1)
    } else {
        let block = rd32(c, this.wrapping_add(PBM_STREAM));
        ssx3_game_libc::mem::call_ea_mem_set(c, block, 0, STREAM_BLOCK)?;
        wr32(c, block.wrapping_add(4), STREAM_PAYLOAD);
        wr32(c, block, STREAM_MAGIC);
        Ok(0)
    }
}

/// `bool ReplayCache_Deserialize(cache, stream)` (0x26d558): read the 8-byte header at the
/// stream's position (the count word becomes `cache[0]`), then the 4-byte size, decode the record
/// behind them into the cache's buffer (`+0xc`) and advance the position by the size; returns 1.
pub fn replay_cache_deserialize_2(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    // The header and the size `EA_MemCopy` fills: guest memory (the old frame's offsets), each
    // read once after its copy.
    let size = lend(c, 0x50, |c, buf| -> R<u32> {
        let at = rd32(c, stream);
        ssx3_game_libc::mem::call_ea_mem_copy(c, buf, at, 8)?;
        let at = rd32(c, stream);
        let count = rd32(c, buf.wrapping_add(4));
        wr32(c, stream, at.wrapping_add(8));
        wr32(c, this, count);
        let at = rd32(c, stream);
        ssx3_game_libc::mem::call_ea_mem_copy(c, buf.wrapping_add(0x10), at, 4)?;
        Ok(rd32(c, buf.wrapping_add(0x10)))
    })?;
    let at = rd32(c, stream).wrapping_add(4);
    wr32(c, stream, at);
    let out = rd32(c, this.wrapping_add(0xc));
    gcall(c, HUFF_DECODE, [at, 0, out])?;
    let at = rd32(c, stream);
    wr32(c, stream, at.wrapping_add(size));
    Ok(1)
}

/// `PlaybackMan* PlaybackMan_ctor(this, max_files)` (0x26c458): build the manager: the embedded
/// world-state stream (`+0x14`), the game and its level, the live pad words copied from the
/// level's pad table, the output pad words and a value pair (set with `ValuePair_SetFirst/Second`)
/// and a big file mounted from a formatted name; returns `this`.
pub fn playback_man_ctor_2(c: &mut Cpu, this: u32, max_files: u32) -> R<u32> {
    crate::frameptr::call_world_state_stream_ctor(c, this.wrapping_add(PBM_FRAME))?;
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    wr32(c, this.wrapping_add(PBM_GAME), game);
    let level = c.read_object::<GameModule, _>(game, |g| g.ai);
    wr32(c, this.wrapping_add(PBM_HANDLE), u32::MAX);
    wr32(c, this.wrapping_add(PBM_CURRENT), u32::MAX);
    wr32(c, this.wrapping_add(PBM_MAX_FILES), max_files);
    wr32(c, this.wrapping_add(PBM_LEVEL), level);
    wr32(c, this.wrapping_add(PBM_WORLD_STATE), 0);
    wr32(c, this.wrapping_add(PBM_SAVE_DATA), 0);
    wr32(c, this.wrapping_add(PBM_STREAM), 0);
    wr32(c, this.wrapping_add(PBM_ENTRY_COUNT), 0);
    wr32(c, this.wrapping_add(PBM_ENTRIES), 0);
    wr32(c, this.wrapping_add(PBM_MODE), 0);
    let pads = c.read_object::<Ai, _>(level, |a| a.players[0]);
    let table = read_player_fields(c, pads.wrapping_add(OWN_FIELDS), |p| p.input);
    let (live, second) = read_input(c, table, |i| (i.pad, i.map));
    wr32(c, this.wrapping_add(PBM_LIVE_PAD), live);
    let out = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        PAD_WORDS_SIZE,
        PAD_NAME,
        0x2000_0000,
        0,
    )?;
    wr32(c, this.wrapping_add(PBM_OUT_PAD), out);
    ssx3_game_input::pad::pad(c, out).count = 0;
    let pair = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        PAIR_SIZE,
        PAIR_NAME,
        0x2000_0000,
        0,
    )?;
    if pair != 0 {
        c.object::<Input>(pair);
    }
    let first = rd32(c, this.wrapping_add(PBM_OUT_PAD));
    gcall(c, VALUE_PAIR_SET_FIRST, [pair, first])?;
    gcall(c, VALUE_PAIR_SET_SECOND, [pair, second])?;
    wr32(c, this.wrapping_add(PBM_PAIR), pair);
    // The formatted name `sprintf` fills and `BigFile_Mount` reads: guest memory.
    lend(c, 0x140, |c, name| -> R<()> {
        let format_c = rd32(c, GP_FORMAT_C);
        let format_a = rd32(c, GP_FORMAT_A);
        gcall(c, SPRINTF, [name, format_c, format_a])?;
        let space =
            ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, PAIR_SIZE, BIGFILE_NAME, 0, 0)?;
        let file = ssx3_game_bx::bigfile::call_big_file_ctor(c, space)?;
        wr32(c, this, file);
        ssx3_game_bx::bigfile::call_big_file_mount(c, file, name, 0)?;
        Ok(())
    })?;
    Ok(this)
}

/// `bool cReplayFrame::loadFrame(frame, pp)` (0x26d678, `Replay_DeserializeSnapshot`): copy the
/// 0x28-byte snapshot header at `*pp` (advancing `*pp` past it) to a scratch buffer, store its
/// fields into the frame (size, start and end tick, the type word, both rankings and highlight
/// end ticks), decompress the payload and run the (empty) snapshot hook; returns 1.
pub fn replay_deserialize_snapshot_2(c: &mut Cpu, this: u32, pp: u32) -> R<u32> {
    let at = rd32(c, pp);
    wr32(c, pp, at.wrapping_add(0x28));
    // The header `EA_MemCopy` fills: guest memory (the old frame's offset), read once after it.
    let h = lend(c, 0x70, |c, hdr| -> R<[u32; 9]> {
        ssx3_game_libc::mem::call_ea_mem_copy(c, hdr, at, 0x28)?;
        let mut h = [0u32; 9];
        for (i, w) in (0u32..).zip(h.iter_mut()) {
            *w = rd32(c, hdr.wrapping_add(4 * i));
        }
        Ok(h)
    })?;
    let [_, h4, h8, hc, h10, h14, h18, h1c, h20] = h;
    // `loadFrame`: the frame's size, ticks, type word, rankings and highlight end ticks.
    with_frame(c, this, |f| {
        f.size = h4 as i32;
        f.frame_start_tick = h8 as i32;
        f.frame_end_tick = hc as i32;
        f.set_frame_type_word(h10);
        f.ranking = [h14 as i32, h18 as i32];
        f.highlight_end_tick = [h1c as i32, h20 as i32];
    });
    c.g[T0][0] = sx(h20);
    crate::frameptr::call_decompress(c, this, pp, at.wrapping_add(0x24))?;
    crate::frameptr::call_snapshot_empty_hook_a(c)?;
    Ok(1)
}

/// `void Replay_RestoreSnapshot(replay, frame)` (0x26db88): mark the frame used, then restore the
/// world state from it.
pub fn replay_restore_snapshot_2(c: &mut Cpu, this: u32, frame: u32) -> R<()> {
    crate::frameptr::call_snapshot_empty_hook_b(c)?;
    call_world_state_restore(c, this, frame, 0, 0)?;
    Ok(())
}

/// `WorldState_Restore(...)` (0x26dbd0): a forwarder to `WorldState_Read`, with the argument
/// registers as they are.
pub fn world_state_restore_2(c: &mut Cpu, a0: u32, a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::replay::call_world_state_read(c, a0, a1)
}

/// `bool PlaybackMan_IsFileLoaded(this, file)` (0x26c998): a missing entry is not loaded; an
/// entry with data is; an entry without data is "loaded" only when no async load is pending
/// (`+0x78` negative).
pub fn playbackman_is_file_loaded(c: &mut Cpu, this: u32, file: u32) -> R<u32> {
    let index = call_find_file(c, this, file)?;
    if (index as i32) < 0 {
        return Ok(0);
    }
    let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
    let entry = table.wrapping_add(index.wrapping_mul(ENTRY_SIZE));
    if rd32(c, entry.wrapping_add(ENTRY_BUFFER)) != 0 {
        return Ok(1);
    }
    Ok(((rd32(c, this.wrapping_add(PBM_HANDLE)) as i32) < 0) as u32)
}

/// `bool PlaybackMan_StartFileLoad(this, file)` (0x26c9f0): a missing entry gives 0, an entry
/// with data 1. Otherwise remember the entry (`+0x74`), mark no load pending (`+0x78` = -1),
/// format the file name from the location and the entry's key and start the async load; a
/// negative handle leaves -1 and gives 0, else the handle is kept and 1 returned.
pub fn playbackman_start_file_load(c: &mut Cpu, this: u32, file: u32) -> R<u32> {
    let index = call_find_file(c, this, file)?;
    if (index as i32) < 0 {
        return Ok(0);
    }
    let table = rd32(c, this.wrapping_add(PBM_ENTRIES));
    let entry = table.wrapping_add(index.wrapping_mul(ENTRY_SIZE));
    if rd32(c, entry.wrapping_add(ENTRY_BUFFER)) != 0 {
        return Ok(1);
    }
    wr32(c, this.wrapping_add(PBM_CURRENT), index);
    wr32(c, this.wrapping_add(PBM_HANDLE), u32::MAX);
    let key = rd32(c, entry.wrapping_add(ENTRY_KEY));
    let format_b = rd32(c, GP_FORMAT_B);
    let format_a = rd32(c, GP_FORMAT_A);
    // The name `sprintf` fills and the async load reads: guest memory.
    let handle = lend(c, 0x130, |c, name| -> R<u32> {
        // `sprintf(name, format, "...", location, key)`: the fifth and sixth arguments.
        c.g[T0][0] = sx(this.wrapping_add(PBM_LOCATION));
        c.g[T1][0] = sx(key);
        gcall(c, SPRINTF, [name, format_b, FILE_NAME_FORMAT, format_a])?;
        gcall(c, ASYNC_FILE_LOAD, [name, 0x100])
    })?;
    wr32(c, this.wrapping_add(PBM_HANDLE), handle);
    if (handle as i32) < 0 {
        wr32(c, this.wrapping_add(PBM_HANDLE), u32::MAX);
        Ok(0)
    } else {
        Ok(1)
    }
}

adapter!(a_record_snapshot, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_record_snapshot(c, a, b)
});
adapter!(a_world_state_write, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    world_state_write(c, a, b).map(|_| 0)
});
adapter!(a_free_data, |c| {
    let a = arg(c, 0);
    playback_man_free_data(c, a).map(|_| 0)
});
adapter!(a_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playback_man_dtor_2(c, a, b).map(|_| 0)
});
adapter!(a_init, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playback_man_init(c, a, b).map(|_| 0)
});
adapter!(a_load_playback, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playback_man_load_playback(c, a, b)
});
adapter!(a_start_recording, |c| {
    let a = arg(c, 0);
    playback_man_start_recording(c, a).map(|_| 0)
});
adapter!(a_stop_recording, |c| {
    let a = arg(c, 0);
    playback_man_stop_recording(c, a).map(|_| 0)
});
adapter!(a_apply_file, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playback_man_apply_file(c, a, b)
});
adapter!(a_cache_deserialize, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cache_deserialize_2(c, a, b)
});
adapter!(a_ctor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playback_man_ctor_2(c, a, b)
});
adapter!(a_deserialize_snapshot, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_deserialize_snapshot_2(c, a, b)
});
adapter!(a_restore_snapshot, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_restore_snapshot_2(c, a, b).map(|_| 0)
});
adapter!(a_world_state_restore, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    world_state_restore_2(c, a, b, d, e)
});
adapter!(a_is_file_loaded, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playbackman_is_file_loaded(c, a, b)
});
adapter!(a_start_file_load, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    playbackman_start_file_load(c, a, b)
});

fn a_clear_ws_saved(c: &mut Cpu) {
    let a = arg(c, 0);
    playback_man_clear_world_state_saved(c, a);
    ret(c);
}

fn a_find_file(c: &mut Cpu) {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let r = playback_man_find_file(c, a, b);
    set_ret(c, r as u32);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// PlaybackMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c458;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playback_man_ctor_2(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dtor)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playback_man_dtor_2(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_PollFileLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_poll_file_load(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c5f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_poll_file_load)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_poll_file_load(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_FreeData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_data(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_data)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_free_data(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_IsFileLoaded called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_file_loaded(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_file_loaded)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playbackman_is_file_loaded(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ca90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_reset(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_LoadPlayback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_playback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026caf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_playback)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playback_man_load_playback(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_ClearWorldStateSaved called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clear_ws_saved(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cbb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clear_ws_saved)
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
        let a = x0;
        playback_man_clear_world_state_saved(c, a);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_SaveWorldState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_save_world_state(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cbb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_save_world_state)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_save_world_state(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_RestoreWorldState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_restore_world_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cc18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_restore_world_state)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_restore_world_state(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_StartPlayback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_playback(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cc48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_playback)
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
        let r: R<u32> = {
            let a = x0;
            playbackman_start_playback(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_StopPlayback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_playback(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cd20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_playback)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_stop_playback(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_StopRecording called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_recording(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cdd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_recording)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_stop_recording(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_ReadInputFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_input_frame(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ce50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_input_frame)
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
        let r: R<u32> = {
            let a = x0;
            playback_man_read_input_frame(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_FindFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_file(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cfe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_file)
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
        let (a, b) = (x0, x1);
        let r = playback_man_find_file(c, a, b);
        set_ret(c, r as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_ApplyFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_file)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playback_man_apply_file(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d0a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_ctor)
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
        let r: R<u32> = {
            let a = x0;
            replay_cache_ctor(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d0e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_dtor)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_cache_dtor(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_reset)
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
        let a = x0;
        replay_cache_reset(c, a);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_update(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d178;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_update)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_cache_update(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_PushFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_push_frame(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_push_frame)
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
        let (a, b) = (x0, x1);
        replay_cache_push_frame(c, a, b);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_RecordFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_record_frame(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d2b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_record_frame)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_cache_record_frame(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_ReadFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_read_frame(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d420;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_read_frame)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_cache_read_frame(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RunList_Seek called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_run_list_seek(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d4d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_run_list_seek)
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
        let (a, b) = (x0, x1);
        let r = run_list_seek(c, a, b);
        set_ret(c, r as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_Deserialize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_deserialize(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d558;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_deserialize)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_cache_deserialize_2(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SnapshotSetHighlightValue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_highlight_value(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d730;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_highlight_value)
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
        let (a, b, d) = (x0, x1, x2);
        replay_snapshot_set_highlight_value(c, a, b, d);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_RecordSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_record_snapshot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_record_snapshot)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_record_snapshot(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldState_Save called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_state_save(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d7d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_state_save)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            world_state_save(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldState_Write called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_state_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d818;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_state_write)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            world_state_write(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldState_WriteObjects called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_write_objects(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_write_objects)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            world_state_write_objects(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldState_WriteDeadObjects called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_write_dead_objects(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026da88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_write_dead_objects)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            world_state_write_dead_objects(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_RestoreSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_restore_snapshot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026db88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_restore_snapshot)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_restore_snapshot_2(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldState_Restore called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_state_restore(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026dbd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_state_restore)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (a, b, d, e) = (x0, x1, x2, x3);
            world_state_restore_2(c, a, b, d, e)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_StartFileLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_file_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c9f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_file_load)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playbackman_start_file_load(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_DeserializeSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deserialize_snapshot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_deserialize_snapshot)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            replay_deserialize_snapshot_2(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026c6e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            playback_man_init(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayCache_Free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d130;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cache_free)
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
        let r: R<u32> = {
            let a = x0;
            replay_cache_free(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_ca90, a_reset, "PlaybackMan_Reset"),
    (
        0x0026_cbb8,
        a_save_world_state,
        "PlaybackMan_SaveWorldState",
    ),
    (
        0x0026_cc18,
        a_restore_world_state,
        "PlaybackMan_RestoreWorldState",
    ),
    (0x0026_cc48, a_start_playback, "PlaybackMan_StartPlayback"),
    (0x0026_cd20, a_stop_playback, "PlaybackMan_StopPlayback"),
    (0x0026_d0a0, a_cache_ctor, "ReplayCache_ctor"),
    (0x0026_d0e8, a_cache_dtor, "ReplayCache_dtor"),
    (0x0026_d130, a_cache_free, "ReplayCache_Free"),
    (0x0026_d168, a_cache_reset, "ReplayCache_Reset"),
    (0x0026_d228, a_cache_push_frame, "ReplayCache_PushFrame"),
    (0x0026_d420, a_cache_read_frame, "ReplayCache_ReadFrame"),
    (0x0026_d4d8, a_run_list_seek, "RunList_Seek"),
    (
        0x0026_d730,
        a_set_highlight_value,
        "Replay_SnapshotSetHighlightValue",
    ),
    (0x0026_d7d0, a_world_state_save, "WorldState_Save"),
    (
        0x0026_ce50,
        a_read_input_frame,
        "PlaybackMan_ReadInputFrame",
    ),
    (0x0026_c5f8, a_poll_file_load, "PlaybackMan_PollFileLoad"),
    (0x0026_d2b0, a_cache_record_frame, "ReplayCache_RecordFrame"),
    (0x0026_d178, a_cache_update, "ReplayCache_Update"),
    (
        0x0026_da88,
        a_write_dead_objects,
        "WorldState_WriteDeadObjects",
    ),
    (0x0026_d988, a_write_objects, "WorldState_WriteObjects"),
    (0x0026_d760, a_record_snapshot, "Replay_RecordSnapshot"),
    (0x0026_d818, a_world_state_write, "WorldState_Write"),
    (0x0026_c898, a_free_data, "PlaybackMan_FreeData"),
    (0x0026_c588, a_dtor, "PlaybackMan_dtor"),
    (0x0026_c6e8, a_init, "PlaybackMan_Init"),
    (0x0026_caf8, a_load_playback, "PlaybackMan_LoadPlayback"),
    (
        0x0026_cbb0,
        a_clear_ws_saved,
        "PlaybackMan_ClearWorldStateSaved",
    ),
    (0x0026_cd98, a_start_recording, "PlaybackMan_StartRecording"),
    (0x0026_cdd0, a_stop_recording, "PlaybackMan_StopRecording"),
    (0x0026_cfe8, a_find_file, "PlaybackMan_FindFile"),
    (0x0026_d020, a_apply_file, "PlaybackMan_ApplyFile"),
    (0x0026_d558, a_cache_deserialize, "ReplayCache_Deserialize"),
    (0x0026_c458, a_ctor, "PlaybackMan_ctor"),
    (
        0x0026_d678,
        a_deserialize_snapshot,
        "Replay_DeserializeSnapshot",
    ),
    (0x0026_db88, a_restore_snapshot, "Replay_RestoreSnapshot"),
    (0x0026_dbd0, a_world_state_restore, "WorldState_Restore"),
    (0x0026_c998, a_is_file_loaded, "PlaybackMan_IsFileLoaded"),
    (0x0026_c9f0, a_start_file_load, "PlaybackMan_StartFileLoad"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{self, DATA, Rng, adopt_stale, maybe_stale};
    use ssx3_game_base::replay::{adopt_replay, adopt_replay_frame};
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::view_man::GameViewMan;

    const SEEDS: u32 = 200;
    /// Gate (this unit's own word, not the frame pointer unit's), call counter, the words
    /// `AsyncFile_GetResult` stores, where the wrappers store `v0`, and the scripted answers
    /// (`(address, v0)` pairs).
    const GATE: u32 = DATA + 0x7800;
    const MAGIC: u32 = 0x5d00_b1a7;
    const COUNTER: u32 = DATA + 0x7804;
    const RES: u32 = DATA + 0x7808;
    const FILE_DATA: u32 = DATA + 0x780c;
    const FILE_SIZE: u32 = DATA + 0x7810;
    const ANSWERS: u32 = DATA + 0x7900;
    const ANSWER_SLOTS: u32 = 16;
    // Fixture areas (above the data area the fakes' pointer answers fall into, which no fixture
    // dereferences).
    const PBM: u32 = DATA + 0x9000;
    const GAME: u32 = DATA + 0x9200;
    const REPLAY: u32 = DATA + 0x9400;
    const LEVEL: u32 = DATA + 0x9c00;
    const RIDER: u32 = DATA + 0x9e00;
    const RACE: u32 = DATA + 0xa000;
    /// The game's view manager and its first camera.
    const GAME_RACE: u32 = 0x84;
    const RACE_CAMERA: u32 = 0x4;
    const APP: u32 = DATA + 0xa200;
    const PAD_LIVE: u32 = DATA + 0xa400;
    const CACHE: u32 = DATA + 0xa800;
    const FRAME: u32 = DATA + 0xa900;
    const OUT: u32 = DATA + 0xaa00;
    const ENTRIES: u32 = DATA + 0xac00;
    const NODES: u32 = DATA + 0xb000;
    const STREAM_OBJ: u32 = DATA + 0xb800;
    const VTABLE: u32 = DATA + 0xb900;
    const NODE_VT: u32 = DATA + 0xba00;
    const RING: u32 = DATA + 0x2_0000;
    const BLOCK: u32 = DATA + 0x5_0000;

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

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn below(r: &mut Rng, n: u32) -> u32 {
        r.next_u32() % n
    }

    /// Script `v0` for the call of `addr` (slot `i`).
    fn answer(c: &mut Cpu, i: u32, addr: u32, v0: u32) {
        put32(c, ANSWERS + 8 * i, addr);
        put32(c, ANSWERS + 8 * i + 4, v0);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                // The stack window is zero, so stale words the old frame reads agree.
                for w in 0..0x400 {
                    c.bus.write32(crate::difftest::SP - 4 * w - 4, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Half of the seeds hold the replay and `frames` as the typed objects they are in a game.
    fn maybe_adopt(c: &mut Cpu, seed: u32, frames: &[u32]) {
        if seed % 2 == 0 {
            adopt_replay(c, REPLAY);
            for &frame in frames {
                adopt_replay_frame(c, frame);
            }
        }
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a callee answers: `v0` from the call index and target (or a scripted answer), the
    /// results `AsyncFile_GetResult` stores and the next node of the process list.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let mut v0 = 0x0080_0000 + (h as u32 & 0x3fff0);
        for i in 0..ANSWER_SLOTS {
            if c.bus.read32(ANSWERS + 8 * i) == addr {
                v0 = c.bus.read32(ANSWERS + 8 * i + 4);
            }
        }
        if addr == PROCESS_LIST_NEXT {
            let node = c.g[A1][0] as u32;
            v0 = c.bus.read32(node + 0x40);
        }
        if addr == ASYNC_FILE_GET_RESULT {
            let (data, size) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let (dv, sv) = (c.bus.read32(FILE_DATA), c.bus.read32(FILE_SIZE));
            c.bus.write32(data, dv);
            c.bus.write32(size, sv);
        }
        c.g[V0][0] = sx(v0);
        c.f[0] = h as u32;
        c.pc = c.g[RA][0] as u32;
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

    gate_fakes! {
        (fk_stop, PV_STOP, PLAYBACK_MAN_STOP, ssx3_ee::s07::OVERRIDE_0026CDF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_memset, PV_MEMSET, EA_MEM_SET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_state_save, PV_STATE_SAVE, WORLD_STATE_SAVE, ssx3_ee::s07::OVERRIDE_0026D7D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_state_restore, PV_STATE_RESTORE, WORLD_STATE_RESTORE, ssx3_ee::s07::OVERRIDE_0026DBD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_save_world, PV_SAVE_WORLD, PLAYBACK_SAVE_WORLD, ssx3_ee::s07::OVERRIDE_0026CBB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_restore_world, PV_RESTORE_WORLD, PLAYBACK_RESTORE_WORLD, ssx3_ee::s07::OVERRIDE_0026CC18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_destroy, PV_DESTROY, AI_DESTROY_MISSION_RIDERS, ssx3_ee::s00::OVERRIDE_0012AF68, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_setup, PV_SETUP, AI_SETUP_MISSION_RIDER, ssx3_ee::s00::OVERRIDE_00128AC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_state, PV_SET_STATE, REPLAY_SET_STATE, ssx3_ee::s07::OVERRIDE_0026F4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rand, PV_RAND, RAND_RESTORE_GAME_STATE, ssx3_ee::s10::OVERRIDE_00317908, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_target, PV_TARGET, CAMERA_SET_TARGET_RIDER, ssx3_ee::s01::OVERRIDE_0015EDC8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_new, PV_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free2, PV_MEM_FREE2, MEM_FREE, ssx3_ee::s06::OVERRIDE_002523A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cache_free, PV_CACHE_FREE, REPLAY_CACHE_FREE, ssx3_ee::s07::OVERRIDE_0026D130, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cache_reset, PV_CACHE_RESET, REPLAY_CACHE_RESET, ssx3_ee::s07::OVERRIDE_0026D168, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_push, PV_PUSH, REPLAY_CACHE_PUSH_FRAME, ssx3_ee::s07::OVERRIDE_0026D228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_record, PV_RECORD, REPLAY_CACHE_RECORD_FRAME, ssx3_ee::s07::OVERRIDE_0026D2B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_read, PV_READ, REPLAY_CACHE_READ_FRAME, ssx3_ee::s07::OVERRIDE_0026D420, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_state_write, PV_STATE_WRITE, WORLD_STATE_WRITE, ssx3_ee::s07::OVERRIDE_0026D818, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pad, PV_PAD, INPUT_PAD_UPDATE, ssx3_ee::s10::OVERRIDE_00321298, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_done, PV_IS_DONE, ASYNC_FILE_IS_DONE, ssx3_ee::s14::OVERRIDE_003DF980, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_result, PV_GET_RESULT, ASYNC_FILE_GET_RESULT, ssx3_ee::s14::OVERRIDE_003DF9D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_copy, PV_COPY, EA_MEM_COPY, ssx3_ee::s14::OVERRIDE_003E6574, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_memcmp, PV_MEMCMP, MEMCMP, ssx3_ee::s15::OVERRIDE_00415FC8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_first, PV_FIRST, PROCESS_LIST_FIRST, ssx3_ee::s11::OVERRIDE_00354EA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_next, PV_NEXT, PROCESS_LIST_NEXT, ssx3_ee::s11::OVERRIDE_00354EF8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// `SSXApp` -> game -> replay (state word `mode`, random busy flags when `flags`), the game's
    /// race and the level with its rider (or none).
    fn world(c: &mut Cpu, r: &mut Rng, mode: u32, flags: bool) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_REPLAY, REPLAY);
        put32(c, GAME + GAME_RACE, RACE);
        let camera = r.next_u32();
        put32(c, RACE + RACE_CAMERA, camera);
        for w in 0..8 {
            let v = r.next_u32();
            put32(c, REPLAY + 4 * w, v);
        }
        put32(c, REPLAY + R_STATE, mode);
        let counter = r.next_u32();
        put32(c, REPLAY + R_RECORD_TICK, counter);
        for flag in [R_END_REPLAY, R_LOADED, R_REPLAY_ERROR, R_SHOW_ERROR] {
            let rnd = r.next_u32();
            let v = if flags { pick(r, &[0, 0, 1, rnd]) } else { 0 };
            put32(c, REPLAY + flag, v);
        }
        let (f28, f8, target) = (r.next_u32(), r.next_u32(), r.next_u32());
        put32(c, LEVEL + LEVEL_FIELD28, f28);
        put32(c, LEVEL + LEVEL_FIELD8, f8);
        let rider = pick(r, &[0, RIDER]);
        put32(c, LEVEL + LEVEL_RIDER, rider);
        put32(c, RIDER + CONTROLLER_RIDER, target);
    }

    /// A playback manager: its stream block (random header words), game and level, pads and
    /// file entries; the stream length is positive unless `empty`.
    fn manager(c: &mut Cpu, r: &mut Rng, mode: u32, empty: bool) {
        let rnd = r.next_u32();
        put32(c, PBM, rnd);
        put32(c, PBM + PBM_STREAM, BLOCK);
        let (latch, junk) = (pick(r, &[0, 1]), r.next_u32());
        put32(
            c,
            PBM + PBM_WORLD_STATE,
            if latch == 1 { 1 } else { junk & 1 },
        );
        put32(c, PBM + PBM_ENTRIES, ENTRIES);
        put32(c, PBM + PBM_GAME, GAME);
        put32(c, PBM + PBM_LEVEL, LEVEL);
        put32(c, PBM + PBM_LIVE_PAD, PAD_LIVE);
        put32(c, PBM + PBM_OUT_PAD, OUT);
        put32(c, PBM + PBM_MODE, mode);
        let cur = below(r, 4);
        put32(c, PBM + PBM_CURRENT, cur);
        let handle = pick(r, &[0, 1, 5, u32::MAX, 0x8000_0000]);
        put32(c, PBM + PBM_HANDLE, handle);
        for w in 0..4 {
            let v = r.next_u32();
            put32(c, BLOCK + 4 * w, v);
        }
        let len = if empty {
            pick(r, &[0, 0xffff_fff0, 0x8000_0000])
        } else {
            1 + below(r, 40)
        };
        put32(c, BLOCK + STREAM_LEN, len);
        let (frame, state) = (r.next_u32(), r.next_u32());
        put32(c, BLOCK + STREAM_RANDOM_FRAME, frame);
        put32(c, BLOCK + STREAM_RANDOM_STATE, state);
    }

    // `PlaybackMan_Reset`: the block present or not (both branches).
    #[test]
    fn playback_man_reset_boundary() {
        run(a_reset, 0x0026_ca90, SEEDS, &|c, r, seed| {
            arm(c);
            world(c, r, 0, false);
            let mode = pick(r, &[0, 1, 2, 3]);
            manager(c, r, mode, false);
            if seed % 3 == 0 {
                put32(c, PBM + PBM_STREAM, 0);
            }
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_SaveWorldState`: the latch set (nothing) and clear (the save, the latch).
    #[test]
    fn playback_man_save_world_state_boundary() {
        run(a_save_world_state, 0x0026_cbb8, SEEDS, &|c, r, _| {
            arm(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_RestoreWorldState`: pending or not.
    #[test]
    fn playback_man_restore_world_state_boundary() {
        run(a_restore_world_state, 0x0026_cc18, SEEDS, &|c, r, _| {
            arm(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_StartPlayback`: running already, empty stream (zero, negative), and the full
    // start with and without a current rider.
    #[test]
    fn playbackman_start_playback_boundary() {
        run(a_start_playback, 0x0026_cc48, SEEDS, &|c, r, seed| {
            arm(c);
            let junk = r.next_u32();
            let state = pick(r, &[0, 3, 14, junk]);
            world(c, r, state, false);
            let mode = if seed % 5 == 0 { 1 } else { 0 };
            manager(c, r, mode, seed % 4 == 1);
            maybe_adopt(c, seed, &[]);
            args(c, &[PBM]);
            maybe_stale::<GameViewMan>(c, r, RACE);
            maybe_stale::<VbPtr>(c, r, RIDER + CONTROLLER_RIDER);
        });
    }

    // `PlaybackMan_StopPlayback`: mode 1 (the full stop) and others.
    #[test]
    fn playback_man_stop_playback_boundary() {
        run(a_stop_playback, 0x0026_cd20, SEEDS, &|c, r, seed| {
            arm(c);
            world(c, r, 0, false);
            let other = pick(r, &[0, 2, 3]);
            let mode = if seed % 4 == 0 { other } else { 1 };
            manager(c, r, mode, false);
            maybe_adopt(c, seed, &[]);
            args(c, &[PBM]);
            maybe_stale::<GameViewMan>(c, r, RACE);
        });
    }

    // Both ends of a playback aim the camera of the live game. The game is at an address of its
    // own: at `GAME` its typed span reaches into the replay record.
    #[test]
    fn playback_aims_the_live_games_camera() {
        const LIVE_GAME: u32 = DATA + 0xc000;
        let ends: [(fn(&mut Cpu, u32) -> R<()>, u32); 2] = [
            (playbackman_start_playback, 0),
            (playback_man_stop_playback, MODE_PLAY),
        ];
        for (end, mode) in ends {
            let mut c = difftest::fresh();
            let c = &mut c;
            arm(c);
            let mut r = Rng(1);
            world(c, &mut r, 0, false);
            manager(c, &mut r, mode, false);
            put32(c, PBM + PBM_GAME, LIVE_GAME);
            put32(c, LIVE_GAME + GAME_REPLAY, REPLAY);
            put32(c, LIVE_GAME + GAME_RACE, RACE);
            let camera = c.bus.read32(RACE + RACE_CAMERA);
            adopt_stale::<GameModule>(c, LIVE_GAME);
            adopt_stale::<GameViewMan>(c, RACE);
            assert!(end(c, PBM).is_ok());
            assert_eq!(c.g[A0][0] as u32, camera, "mode {mode}");
        }
    }

    // `ReplayCache_ctor`.
    #[test]
    fn replay_cache_ctor_boundary() {
        store_v0!(t, a_cache_ctor);
        run(t, 0x0026_d0a0, 40, &|c, r, _| {
            arm(c);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, CACHE + 4 * w, v);
            }
            args(c, &[CACHE]);
        });
    }

    // `ReplayCache_dtor`: flags with and without bit 0.
    #[test]
    fn replay_cache_dtor_boundary() {
        run(a_cache_dtor, 0x0026_d0e8, SEEDS, &|c, r, _| {
            arm(c);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, CACHE + 4 * w, v);
            }
            let junk = r.next_u32();
            let flags = pick(r, &[0, 1, 2, 3, junk]);
            args(c, &[CACHE, flags]);
        });
    }

    // `ReplayCache_Free`: a buffer or none.
    #[test]
    fn replay_cache_free_boundary() {
        run(a_cache_free, 0x0026_d130, SEEDS, &|c, r, seed| {
            arm(c);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, CACHE + 4 * w, v);
            }
            if seed % 3 == 0 {
                put32(c, CACHE + RC_CHUNKS, 0);
            }
            args(c, &[CACHE]);
        });
    }

    // `ReplayCache_Reset`.
    #[test]
    fn replay_cache_reset_boundary() {
        run(a_cache_reset, 0x0026_d168, 40, &|c, r, _| {
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, CACHE + 4 * w, v);
            }
            args(c, &[CACHE]);
        });
    }

    // `ReplayCache_PushFrame`: room (counts including 4095 and 0), full (4096, above, negative),
    // frames at every alignment.
    #[test]
    fn replay_cache_push_frame_boundary() {
        run(a_cache_push_frame, 0x0026_d228, SEEDS, &|c, r, seed| {
            world(c, r, 0, false);
            maybe_adopt(c, seed, &[]);
            let some = below(r, 4096);
            let count = pick(r, &[0, 1, 4095, 4096, 5000, 0xffff_fff0, some]);
            put32(c, CACHE + RC_COUNT, count);
            let (index, offset) = (r.next_u32(), r.next_u32());
            put32(c, CACHE + RC_INDEX, index);
            put32(c, CACHE + RC_OFFSET, offset);
            put32(c, CACHE + RC_CHUNKS, RING);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, FRAME + 4 * w, v);
            }
            // Ring contents the tag is merged into.
            for w in 0..8 {
                let v = r.next_u32();
                put32(c, RING + 4 * w, v);
            }
            if count < 4096 {
                let v = r.next_u32();
                put32(c, RING + 8 * count, v);
            }
            let frame = FRAME + below(r, 8);
            args(c, &[CACHE, frame]);
        });
    }

    // `ReplayCache_ReadFrame`: empty (index at or past the count), the offset loaded from the
    // chunk (offset <= 0), the offset running out (index moves on) and not.
    #[test]
    fn replay_cache_read_frame_boundary() {
        store_v0!(t, a_cache_read_frame);
        run(t, 0x0026_d420, SEEDS, &|c, r, _| {
            arm(c);
            let count = below(r, 5);
            put32(c, CACHE + RC_COUNT, count);
            let index = pick(r, &[0, 1, 2, count, 0xffff_ffff]);
            put32(c, CACHE + RC_INDEX, index);
            let offset = pick(r, &[0, 1, 2, 3, 0xffff_fffe]);
            put32(c, CACHE + RC_OFFSET, offset);
            put32(c, CACHE + RC_CHUNKS, RING);
            for w in 0..16 {
                let v = r.next_u32();
                let v = if w % 2 == 0 {
                    below(r, 4) | (v & !0xfff)
                } else {
                    v
                };
                put32(c, RING + 4 * w, v);
            }
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, OUT + 4 * w, v);
            }
            let out = OUT + below(r, 8);
            args(c, &[CACHE, out]);
        });
    }

    // `RunList_Seek`: no chunks, found in the first and a later chunk, past the end.
    #[test]
    fn run_list_seek_boundary() {
        store_v0!(t, a_run_list_seek);
        run(t, 0x0026_d4d8, SEEDS, &|c, r, _| {
            let count = pick(r, &[0, 1, 2, 3, 6, 0xffff_ffff]);
            put32(c, CACHE + RC_COUNT, count);
            let (index, offset) = (r.next_u32(), r.next_u32());
            put32(c, CACHE + RC_INDEX, index);
            put32(c, CACHE + RC_OFFSET, offset);
            put32(c, CACHE + RC_CHUNKS, RING);
            for w in 0..16 {
                let v = r.next_u32();
                let v = if w % 2 == 0 {
                    below(r, 6) | (v & !0xfff)
                } else {
                    v
                };
                put32(c, RING + 4 * w, v);
            }
            let some = below(r, 24);
            let pos = pick(r, &[0, 1, 2, 5, 9, 14, 20, 30, 0x8000_0000, some]);
            args(c, &[CACHE, pos]);
        });
    }

    // `ReplayCache_RecordFrame`: empty cache, the same frame (count goes up, or is at the limit
    // and pushes), a different frame.
    #[test]
    fn replay_cache_record_frame_boundary() {
        store_v0!(t, a_cache_record_frame);
        run(t, 0x0026_d2b0, SEEDS, &|c, r, _| {
            arm(c);
            let count = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            put32(c, CACHE + RC_COUNT, count);
            put32(c, CACHE + RC_CHUNKS, RING);
            for w in 0..16 {
                let junk = r.next_u32();
                let v = if w % 2 == 0 {
                    pick(r, &[0xffe, 0xfff, 0, 1, junk])
                } else {
                    junk
                };
                put32(c, RING + 4 * w, v);
            }
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, FRAME + 4 * w, v);
            }
            let same = pick(r, &[0, 0, 1]);
            let other = r.next_u32() | 1;
            answer(c, 0, MEMCMP, if same == 0 { 0 } else { other });
            let frame = FRAME + below(r, 8);
            args(c, &[CACHE, frame]);
        });
    }

    // `ReplayCache_Update`: every mode 0..16 (the old body reads its jump table from `.rodata`:
    // written here), the busy flags, a cache without a buffer.
    #[test]
    fn replay_cache_update_boundary() {
        const TABLE: u32 = 0x0048_15b0;
        const WORDS: [u32; 15] = [
            0x26d1d0, 0x26d20c, 0x26d20c, 0x26d218, 0x26d20c, 0x26d218, 0x26d218, 0x26d218,
            0x26d218, 0x26d218, 0x26d204, 0x26d204, 0x26d204, 0x26d218, 0x26d204,
        ];
        store_v0!(t, a_cache_update);
        run(t, 0x0026_d178, 400, &|c, r, seed| {
            arm(c);
            crate::difftest::put_words(c, TABLE, &WORDS);
            world(c, r, seed % 17, true);
            maybe_adopt(c, seed, &[]);
            let chunks = pick(r, &[RING, RING, 0]);
            put32(c, CACHE + RC_CHUNKS, chunks);
            put32(c, CACHE + RC_COUNT, 0);
            args(c, &[CACHE, FRAME]);
        });
    }

    // `Replay_SnapshotSetHighlightValue`.
    #[test]
    fn replay_snapshot_set_highlight_value_boundary() {
        run(a_set_highlight_value, 0x0026_d730, 40, &|c, r, seed| {
            for w in 0..16 {
                let v = r.next_u32();
                put32(c, REPLAY + 4 * w, v);
            }
            // The adopted frame is given the players a game has (0 and 1); the others are
            // the raw words, as before.
            let adopted = seed % 2 == 0;
            let (slot, value) = (below(r, if adopted { 2 } else { 8 }), r.next_u32());
            if adopted {
                adopt_replay_frame(c, REPLAY);
            }
            args(c, &[REPLAY, slot, value]);
        });
    }

    // `WorldState_Save`: descriptors at every alignment (the unaligned copy).
    #[test]
    fn world_state_save_boundary() {
        run(a_world_state_save, 0x0026_d7d0, SEEDS, &|c, r, seed| {
            arm(c);
            world(c, r, 0, false);
            for w in 0..16 {
                let (a, b) = (r.next_u32(), r.next_u32());
                put32(c, OUT + 4 * w, a);
                put32(c, FRAME + 4 * w, b);
            }
            maybe_adopt(c, seed, &[OUT]);
            let desc = FRAME + below(r, 8);
            args(c, &[REPLAY, OUT, desc]);
        });
    }

    /// The stream's vtable (slot 1: a write the generic fake logs, with a random delta).
    fn stream(c: &mut Cpu, r: &mut Rng) {
        put32(c, STREAM_OBJ, VTABLE);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VTABLE + 8, delta as u16);
        put32(c, VTABLE + 0xc, fakes::FAKE);
    }

    /// A process list of `n` nodes (each with an object and a vtable whose slot 12 is a fake
    /// with a random delta); `ProcessList_First` answers the first, `Next` the `+0x40` link.
    fn nodes(c: &mut Cpu, r: &mut Rng, n: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(NODE_VT + 0x60, delta as u16);
        put32(c, NODE_VT + 0x64, fakes::FAKE + 0x10);
        for i in 0..n {
            let node = NODES + 0x100 * i;
            put32(c, node + NODE_VTABLE, NODE_VT);
            put32(c, node + NODE_OBJECT, NODES + 0x1000 + 0x100 * i);
            let id = r.next_u32();
            put32(c, NODES + 0x1000 + 0x100 * i + OBJECT_ID, id);
            let next = if i + 1 < n {
                NODES + 0x100 * (i + 1)
            } else {
                0
            };
            put32(c, node + 0x40, next);
        }
        answer(c, 1, PROCESS_LIST_FIRST, if n == 0 { 0 } else { NODES });
    }

    // `WorldState_WriteDeadObjects`: no nodes and several (the count record, one id per node).
    #[test]
    fn world_state_write_dead_objects_boundary() {
        run(a_write_dead_objects, 0x0026_da88, SEEDS, &|c, r, _| {
            arm(c);
            stream(c, r);
            let n = pick(r, &[0, 1, 2, 3, 5]);
            nodes(c, r, n);
            let this = r.next_u32();
            args(c, &[this, STREAM_OBJ]);
        });
    }

    // `WorldState_WriteObjects`: no nodes and several (the count record, one save per node), on
    // any list.
    #[test]
    fn world_state_write_objects_boundary() {
        run(a_write_objects, 0x0026_d988, SEEDS, &|c, r, _| {
            arm(c);
            stream(c, r);
            let n = pick(r, &[0, 1, 2, 3, 5]);
            nodes(c, r, n);
            let (this, list) = (r.next_u32(), below(r, 12));
            args(c, &[this, STREAM_OBJ, list]);
        });
    }

    /// The 1/255 scales (the game's literal pool), a live pad of `channels` channels with edge
    /// values, a stream with random bytes.
    fn input_fixture(c: &mut Cpu, r: &mut Rng, mode: u32) {
        put32(c, PLAY_SCALE, 0x3b80_8081);
        put32(c, RECORD_SCALE, 0x3b80_8081);
        world(c, r, 0, false);
        manager(c, r, mode, false);
        let capacity = pick(r, &[0x40, 0x100, 0x1_c200]);
        put32(c, BLOCK + STREAM_CAPACITY, capacity);
        let pos = pick(r, &[0, 1, 5, 30, 0x20, 0x30, 0x1_c100]);
        put32(c, BLOCK + STREAM_POS, pos);
        let len = pick(r, &[0, 10, 31, 40, 0x1_c200, pos + 1, pos]);
        put32(c, BLOCK + STREAM_LEN, len);
        let channels = pick(r, &[0, 1, 2, 5, 12, 0xffff_ffff]);
        put32(c, PAD_LIVE, channels);
        for i in 0..14u32 {
            let rnd = r.f32(1.5);
            let v = pick(
                r,
                &[
                    0,
                    0x3f80_0000,
                    0x3f00_0000,
                    0xbf80_0000,
                    0x4000_0000,
                    0x3b80_8081,
                    rnd,
                    0x8000_0000,
                ],
            );
            put32(c, PAD_LIVE + PAD_CHANNEL_SIZE * i + PAD_VALUE, v);
        }
        // Stream bytes: random values, the count byte at the position at most 12 (the old frame
        // holds 24 floats).
        for w in 0..0x40 {
            let v = r.next_u32();
            put32(c, BLOCK + STREAM_BYTES + 4 * w, v);
        }
        let n = below(r, 13) as u8;
        c.bus.write8(BLOCK + STREAM_BYTES + pos, n);
    }

    // `PlaybackMan_ReadInputFrame`: playing (exhausted, zero channels, several channels) and
    // recording (full, zero or negative channel count, channels beyond the live pad's count,
    // truncation and saturation of `value * 255`), and the other modes.
    #[test]
    fn playback_man_read_input_frame_boundary() {
        store_v0!(t, a_read_input_frame);
        run(t, 0x0026_ce50, 600, &|c, r, seed| {
            arm(c);
            let other = pick(r, &[0, 2, 4]);
            let mode = match seed % 6 {
                0 | 1 => 1,
                2..=4 => 3,
                _ => other,
            };
            input_fixture(c, r, mode);
            args(c, &[PBM]);
        });
    }

    /// A playback manager in play, record or another mode (`sel % 6`), its stream (exhausted or
    /// full, or not; 0 to 12 buttons) and an output pad.
    fn read_input_frame_events_fixture(c: &mut Cpu, r: &mut Rng, sel: u32) {
        let (this, stream, live, out) = (DATA, DATA + 0x100, DATA + 0x800, DATA + 0x1000);
        let mode = [MODE_PLAY, MODE_RECORD, MODE_PLAY, MODE_RECORD, 0, 2][(sel % 6) as usize];
        put32(c, this + PBM_MODE, mode);
        put32(c, this + PBM_STREAM, stream);
        put32(c, this + PBM_LIVE_PAD, live);
        put32(c, this + PBM_OUT_PAD, out);
        put32(c, PLAY_SCALE, 0x3b80_8081);
        put32(c, RECORD_SCALE, 0x3b80_8081);
        let n = r.next_u32() % 13;
        let pos = r.next_u32() % 0x40;
        put32(c, stream + STREAM_POS, pos);
        let full = r.next_u32() % 6 == 0;
        let len = if full {
            pos
        } else {
            pos + 1 + n + r.next_u32() % 8
        };
        put32(c, stream + STREAM_LEN, len);
        let capacity = if full { pos + 0x18 } else { pos + 0x40 };
        put32(c, stream + STREAM_CAPACITY, capacity);
        let bytes = stream + STREAM_BYTES + pos;
        c.bus.write8(bytes, n as u8);
        for k in 0..n {
            c.bus.write8(bytes + 1 + k, r.next_u32() as u8);
        }
        put32(c, live, n);
        for k in 0..n {
            let v = match r.next_u32() % 4 {
                0 => 0,
                1 => 0x3f80_0000,
                _ => r.f32(1.0) & 0x7fff_ffff,
            };
            put32(c, live + PAD_VALUE + PAD_CHANNEL_SIZE * k, v);
        }
        put32(c, out, r.next_u32() % (n + 1));
        c.g[A0][0] = sx(this);
        c.pc = 0x0026_ce50;
    }

    // `PlaybackMan_ReadInputFrame` with events at the generated body's back edges, delivered, or
    // unwinding and re-entering at the loop heads (the typed function has no event checks).
    #[test]
    fn playback_man_read_input_frame_events() {
        use crate::difftest::events::{driven, schedule, take_resumes};
        driven!(generated, ssx3_game_base::difftest::fakes::deleted_body);
        take_resumes();
        fakes::boundary(a_read_input_frame, 96, &|c, seed| {
            let mut r = Rng(0x26_ce50 ^ (seed as u64) << 20);
            crate::difftest::scramble(c, &mut r);
            c.g[GP][0] = GAME_GP as u64;
            // Play and record only (the loops).
            read_input_frame_events_fixture(c, &mut r, (seed / 3) % 4);
            // The output pad already holds every button, so `InputPad_Update` skips its memset
            // (whose own event checks would take the event outside this function's loops).
            put32(c, DATA + 0x1000, 0x10);
            schedule(c, &mut r, seed, 0x0026_ce50);
            c.g[GP][0] = GAME_GP as u64;
            c.next_event = c.cycles + 4 + (r.next_u32() % 40) as u64;
        });
    }

    // `PlaybackMan_PollFileLoad`: no handle (negative), not done, done with data and size, with
    // no data, with size <= 0.
    #[test]
    fn playback_man_poll_file_load_boundary() {
        run(a_poll_file_load, 0x0026_c5f8, SEEDS, &|c, r, seed| {
            arm(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            let handle = pick(r, &[0, 1, 5, u32::MAX, 0x8000_0000]);
            put32(c, PBM + PBM_HANDLE, handle);
            let done = pick(r, &[1, 1, 1, 0, 2]);
            answer(c, 0, ASYNC_FILE_IS_DONE, done);
            let data = if seed % 5 == 0 { 0 } else { DATA + 0xe000 };
            put32(c, FILE_DATA, data);
            let size = pick(r, &[0x40, 0x100, 1, 0, 0xffff_fff0, 0x8000_0000]);
            put32(c, FILE_SIZE, size);
            args(c, &[PBM]);
        });
    }

    // --- Second list (`list-n6-replay-playbackman-2`). --------------------------------------------

    /// Fixture areas of the second list (above the stream block at `BLOCK`).
    const SCRATCH: u32 = DATA + 0x8_0000;
    /// The words `PlaybackMan_IsFileLoaded` answers 0 for before it answers 1 (a call counter).
    const SEQ: u32 = DATA + 0x7814;

    fn no_post(_: &mut Cpu) {}

    /// `IsFileLoaded` answers "not yet" `SEQ` times, then "loaded".
    fn is_loaded_post(c: &mut Cpu) {
        let left = c.bus.read32(SEQ);
        if left > 0 {
            c.bus.write32(SEQ, left - 1);
            c.g[V0][0] = 0;
        } else {
            c.g[V0][0] = 1;
        }
    }

    /// A log of the arguments `WorldState_Write` hands its callees, in RAM (so the oracle's RAM
    /// comparison sees a missing or wrong argument the call comparison ignores).
    const WLOG_N: u32 = SCRATCH + 0x2ff0;
    const WLOG: u32 = SCRATCH + 0x2800;

    fn log_append(c: &mut Cpu, w: [u32; 4]) {
        let n = c.bus.read32(WLOG_N);
        for (i, v) in w.into_iter().enumerate() {
            c.bus.write32(WLOG + 0x20 * n + 4 * i as u32, v);
        }
        c.bus.write32(WLOG_N, n + 1);
    }

    fn log_a0(c: &mut Cpu) {
        let (t, a0) = (c.bus.read32(COUNTER), c.g[A0][0] as u32);
        log_append(c, [t, a0, 0, 0]);
    }

    fn log_a01(c: &mut Cpu) {
        let (t, a0, a1) = (c.bus.read32(COUNTER), c.g[A0][0] as u32, c.g[A1][0] as u32);
        log_append(c, [t, a0, a1, 0]);
    }

    fn log_a012(c: &mut Cpu) {
        let (t, a0, a1) = (c.bus.read32(COUNTER), c.g[A0][0] as u32, c.g[A1][0] as u32);
        let a2 = c.g[A2][0] as u32;
        log_append(c, [t, a0, a1, a2]);
    }

    macro_rules! gate_fakes_b {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path, $post:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                    let post: fn(&mut Cpu) = $post;
                    post(c);
                }
            )*
            /// `arm` and the fakes of the second list's callees.
            fn arm_b(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                arm(c);
            }
        };
    }

    gate_fakes_b! {
        (fb_alloc_snapshot, PB_ALLOC_SNAPSHOT, ALLOC_SNAPSHOT, ssx3_ee::s07::OVERRIDE_00270130, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_hook_a, PB_HOOK_A, SNAPSHOT_HOOK_A, ssx3_ee::s07::OVERRIDE_0026ED88, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_hook_b, PB_HOOK_B, SNAPSHOT_HOOK_B, ssx3_ee::s07::OVERRIDE_0026ED90, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_rewind, PB_REWIND, REPLAY_STREAM_REWIND_WRITE, ssx3_ee::s07::OVERRIDE_0026E9C0, ssx3_game_base::difftest::fakes::deleted_body, log_a0),
        (fb_write_objects, PB_WRITE_OBJECTS, WORLD_STATE_WRITE_OBJECTS, ssx3_ee::s07::OVERRIDE_0026D988, ssx3_game_base::difftest::fakes::deleted_body, log_a012),
        (fb_write_dead, PB_WRITE_DEAD, WORLD_STATE_WRITE_DEAD_OBJECTS, ssx3_ee::s07::OVERRIDE_0026DA88, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_free_data, PB_FREE_DATA, PLAYBACK_FREE_DATA, ssx3_ee::s07::OVERRIDE_0026C898, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_stream_reset, PB_STREAM_RESET, WORLD_STREAM_RESET, ssx3_ee::s07::OVERRIDE_0026D628, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_set_buffer, PB_SET_BUFFER, REPLAY_STREAM_SET_BUFFER, ssx3_ee::s07::OVERRIDE_0026E950, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_stream_ctor, PB_STREAM_CTOR, WORLD_STREAM_CTOR, ssx3_ee::s07::OVERRIDE_0026D5E8, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_find_file, PB_FIND_FILE, PLAYBACK_FIND_FILE, ssx3_ee::s07::OVERRIDE_0026CFE8, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_start_load, PB_START_LOAD, PLAYBACK_START_FILE_LOAD, ssx3_ee::s07::OVERRIDE_0026C9F0, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_is_loaded, PB_IS_LOADED, PLAYBACK_IS_FILE_LOADED, ssx3_ee::s07::OVERRIDE_0026C998, ssx3_game_base::difftest::fakes::deleted_body, is_loaded_post),
        (fb_poll, PB_POLL, PLAYBACK_POLL_FILE_LOAD, ssx3_ee::s07::OVERRIDE_0026C5F8, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_apply, PB_APPLY, PLAYBACK_APPLY_FILE, ssx3_ee::s07::OVERRIDE_0026D020, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_decompress, PB_DECOMPRESS, REPLAY_STREAM_DECOMPRESS, ssx3_ee::s07::OVERRIDE_0026EAB8, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_state_read, PB_STATE_READ, WORLD_STATE_READ, ssx3_ee::s07::OVERRIDE_0026DBF0, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_time, PB_TIME, RAND_SAVE_GAME_STATE, ssx3_ee::s10::OVERRIDE_003178E0, ssx3_game_base::difftest::fakes::deleted_body, log_a0),
        (fb_wscript_save, PB_WSCRIPT_SAVE, WSCRIPT_SAVE_STATE, ssx3_ee::s10::OVERRIDE_0030BB10, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_bigfile_dtor, PB_BIGFILE_DTOR, BIGFILE_DTOR, ssx3_ee::s10::OVERRIDE_003168E8, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_mem_alloc, PB_MEM_ALLOC, MEM_ALLOC_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_bigfile_ctor, PB_BIGFILE_CTOR, BIGFILE_CTOR, ssx3_ee::s10::OVERRIDE_00316898, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_bigfile_mount, PB_BIGFILE_MOUNT, BIGFILE_MOUNT, ssx3_ee::s10::OVERRIDE_00316978, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_be_instance, PB_BE_INSTANCE, BE_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_be_save, PB_BE_SAVE, BE_SAVE_STATE, ssx3_ee::s01::OVERRIDE_0014DF08, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_be_interface, PB_BE_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_be_count, PB_BE_COUNT, BE_COUNT_MISSIONS, ssx3_ee::s01::OVERRIDE_00154278, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_be_nth, PB_BE_NTH, BE_NTH_MISSION, ssx3_ee::s01::OVERRIDE_00154588, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_avalanche, PB_AVALANCHE, AVALANCHE_SAVE_STATE, ssx3_ee::s09::OVERRIDE_002D9CB0, ssx3_game_base::difftest::fakes::deleted_body, log_a0),
        (fb_huff, PB_HUFF, HUFF_DECODE, ssx3_ee::s09::OVERRIDE_002C85A0, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_crowd2d, PB_CROWD2D, CROWD_2D_SAVE_STATE, ssx3_ee::s05::OVERRIDE_00229E20, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_crowd3d, PB_CROWD3D, CROWD_3D_SAVE_STATE, ssx3_ee::s11::OVERRIDE_003441A8, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_particles, PB_PARTICLES, PARTICLE_SAVE, ssx3_ee::s11::OVERRIDE_00357CA8, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_focus, PB_FOCUS, FOCUS_SAVE_STATE, ssx3_ee::s00::OVERRIDE_00103480, ssx3_game_base::difftest::fakes::deleted_body, log_a01),
        (fb_cancel, PB_CANCEL, ASYNC_FILE_CANCEL, ssx3_ee::s14::OVERRIDE_003DFAF0, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_service, PB_SERVICE, EA_TIMER_SERVICE_CALLBACKS, ssx3_ee::s14::OVERRIDE_003E5928, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_yield, PB_YIELD, THREAD_YIELD_TICKS, ssx3_ee::s14::OVERRIDE_003E52B0, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_load, PB_LOAD, ASYNC_FILE_LOAD, ssx3_ee::s14::OVERRIDE_003DF690, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_strcpy, PB_STRCPY, STRCPY, ssx3_ee::s15::OVERRIDE_004166F4, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_sprintf, PB_SPRINTF, SPRINTF, ssx3_ee::s15::OVERRIDE_00417828, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_pair_first, PB_PAIR_FIRST, VALUE_PAIR_SET_FIRST, ssx3_ee::s06::OVERRIDE_00244400, ssx3_game_base::difftest::fakes::deleted_body, no_post),
        (fb_pair_second, PB_PAIR_SECOND, VALUE_PAIR_SET_SECOND, ssx3_ee::s06::OVERRIDE_00244408, ssx3_game_base::difftest::fakes::deleted_body, no_post),
    }

    /// Virtual-call targets of `WorldState_Write`'s test: three translated functions no other
    /// call of the fixture reaches, answered by loggers. The stream write logs `(this, buffer,
    /// length)` and the first two words of the buffer, the two save calls `(this, stream)` and
    /// the stream's first words.
    const SW_STREAM: u32 = 0x0026_ee68;
    const SW_GAME: u32 = 0x0026_ef30;
    const SW_WORLD: u32 = 0x0027_02f8;

    fn sw_log(c: &mut Cpu, tag: u32, with_len: bool) {
        let (a0, a1, a2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let (first, second) = (c.bus.read32(a1), c.bus.read32(a1 + 4));
        log_append(c, [tag, a0, a1, if with_len { a2 } else { 0 }]);
        log_append(c, [tag, first, second, 0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn sw_stream(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        sw_log(c, 1, true);
    }

    fn sw_game(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        sw_log(c, 2, false);
    }

    fn sw_world(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        sw_log(c, 3, false);
    }

    fn arm_w(c: &mut Cpu) {
        hook(0x0026_ee68, sw_stream);
        hook(0x0026_ef30, sw_game);
        hook(0x0027_02f8, sw_world);
        arm_b(c);
    }

    /// `rnd` random words from `at`.
    fn words(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for w in 0..n {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// Four file entries at `ENTRIES`: random keys (from a small set) and buffer words (null or
    /// not), the table pointer and count in the manager.
    fn entries(c: &mut Cpu, r: &mut Rng, count: u32) {
        for i in 0..4 {
            let rnd = r.next_u32();
            let key = pick(r, &[1, 2, 3, 0xffff_ffff, rnd]);
            let rnd = r.next_u32();
            let buffer = pick(r, &[0, 0, rnd]);
            let rnd = r.next_u32();
            put32(c, ENTRIES + 12 * i, key);
            put32(c, ENTRIES + 12 * i + 4, buffer);
            put32(c, ENTRIES + 12 * i + 8, rnd);
        }
        put32(c, PBM + PBM_ENTRIES, ENTRIES);
        put32(c, PBM + PBM_ENTRY_COUNT, count);
    }

    // `Replay_RecordSnapshot`: descriptors at every alignment, any frame counter.
    #[test]
    fn replay_record_snapshot_boundary() {
        store_v0!(t, a_record_snapshot);
        run(t, 0x0026_d760, SEEDS, &|c, r, seed| {
            arm_b(c);
            world(c, r, 0, false);
            words(c, r, OUT, 16);
            words(c, r, FRAME, 16);
            maybe_adopt(c, seed, &[OUT]);
            answer(c, 0, ALLOC_SNAPSHOT, OUT);
            let desc = FRAME + below(r, 8);
            args(c, &[REPLAY, desc]);
        });
    }

    // `WorldState_Write`: the whole chain of saves with random counters, vtable deltas and
    // manager words (every call is unconditional; the loops of the callees are faked).
    #[test]
    fn world_state_write_boundary() {
        const GAME_VT: u32 = SCRATCH + 0x100;
        const PB_WORLD: u32 = SCRATCH + 0x1000;
        const WORLD_VT: u32 = SCRATCH + 0x2000;
        run(a_world_state_write, 0x0026_d818, SEEDS, &|c, r, _| {
            arm_w(c);
            world(c, r, 0, false);
            stream(c, r);
            put32(c, VTABLE + 0xc, SW_STREAM);
            put32(c, GAME, GAME_VT);
            put32(c, GAME + GAME_LEVEL, PB_WORLD);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(GAME_VT + 0x40, delta as u16);
            put32(c, GAME_VT + 0x44, SW_GAME);
            put32(c, PB_WORLD + WORLD_VTABLE, WORLD_VT);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(WORLD_VT + 0x38, delta as u16);
            put32(c, WORLD_VT + 0x3c, SW_WORLD);
            for at in [
                GP_COUNTER_A,
                GP_COUNTER_B,
                GP_OBJECT_HOLDER,
                GP_CAMERA_MAN,
                GP_EFFECT_MAN,
                GP_PARTICLE_MAN,
                PB_WORLD + WORLD_RIDERS,
            ] {
                let v = r.next_u32();
                put32(c, at, v);
            }
            let this = r.next_u32();
            args(c, &[this, STREAM_OBJ]);
        });
    }

    // `PlaybackMan_FreeData`: a pending load or none, a table or none, no/some/negative entries,
    // entry buffers set and clear, save data and data block present or not.
    #[test]
    fn playback_man_free_data_boundary() {
        run(a_free_data, 0x0026_c898, SEEDS, &|c, r, seed| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            let handle = pick(r, &[u32::MAX, u32::MAX, 0, 5]);
            put32(c, PBM + PBM_HANDLE, handle);
            let count = pick(r, &[0, 1, 3, 4, 0xffff_fffe]);
            entries(c, r, count);
            if seed % 4 == 0 {
                put32(c, PBM + PBM_ENTRIES, 0);
            }
            let (save, junk, mode) = (r.next_u32(), r.next_u32(), r.next_u32());
            let save = pick(r, &[0, save]);
            put32(c, PBM + PBM_SAVE_DATA, save);
            let data = pick(r, &[0, BLOCK, BLOCK]);
            put32(c, PBM + PBM_STREAM, data);
            put32(c, PBM + PBM_WORLD_STATE, junk);
            put32(c, PBM + PBM_MODE, mode);
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_dtor`: a big file or none, with and without bit 0 of the flags.
    #[test]
    fn playback_man_dtor_boundary() {
        run(a_dtor, 0x0026_c588, SEEDS, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            let file = r.next_u32();
            let file = pick(r, &[0, file]);
            put32(c, PBM, file);
            let pair = r.next_u32();
            put32(c, PBM + PBM_PAIR, pair);
            let junk = r.next_u32();
            let flags = pick(r, &[0, 1, 2, 3, junk]);
            args(c, &[PBM, flags]);
        });
    }

    // `PlaybackMan_Init`: a capacity of none, negative and several; no missions, several, and
    // a negative count.
    #[test]
    fn playback_man_init_boundary() {
        run(a_init, 0x0026_c6e8, SEEDS, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            let max = pick(r, &[0, 0xffff_ffff, 1, 3, 4]);
            put32(c, PBM + PBM_MAX_FILES, max);
            // The first `operator new` answers the table too (the save data is only stored).
            answer(c, 0, OPERATOR_NEW_NAMED, SCRATCH + 0x4000);
            answer(c, 1, MEM_ALLOC_NAMED, BLOCK);
            let missions = pick(r, &[0, 1, 3, 0xffff_fffe, 5]);
            answer(c, 2, BE_COUNT_MISSIONS, missions);
            words(c, r, SCRATCH + 0x4000, 24);
            let location = r.next_u32();
            args(c, &[PBM, location]);
        });
    }

    // `PlaybackMan_LoadPlayback`: busy, no entry, a load that does not start, one to poll for
    // 0..3 rounds, an apply that fails, and the stream with and without data.
    #[test]
    fn playback_man_load_playback_boundary() {
        store_v0!(t, a_load_playback);
        run(t, 0x0026_caf8, 400, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            let mode = pick(r, &[0, 0, 0, 0, 1, 3]);
            manager(c, r, mode, false);
            let len = pick(r, &[5, 0, 0xffff_fff0]);
            put32(c, BLOCK + STREAM_LEN, len);
            let index = pick(r, &[0, 2, 3, 0xffff_ffff]);
            answer(c, 0, PLAYBACK_FIND_FILE, index);
            let started = pick(r, &[0, 1, 1, 1]);
            answer(c, 1, PLAYBACK_START_FILE_LOAD, started);
            let applied = pick(r, &[0, 1, 1]);
            answer(c, 2, PLAYBACK_APPLY_FILE, applied);
            let rounds = pick(r, &[0, 1, 3]);
            put32(c, SEQ, rounds);
            let file = r.next_u32();
            args(c, &[PBM, file]);
        });
    }

    // `PlaybackMan_ClearWorldStateSaved`.
    #[test]
    fn playback_man_clear_world_state_saved_boundary() {
        run(a_clear_ws_saved, 0x0026_cbb0, 40, &|c, r, _| {
            words(c, r, PBM, 8);
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_StartRecording`.
    #[test]
    fn playback_man_start_recording_boundary() {
        run(a_start_recording, 0x0026_cd98, SEEDS, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            let pos = r.next_u32();
            put32(c, BLOCK + STREAM_POS, pos);
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_StopRecording`.
    #[test]
    fn playback_man_stop_recording_boundary() {
        run(a_stop_recording, 0x0026_cdd0, SEEDS, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            let mode = r.next_u32();
            manager(c, r, mode, false);
            args(c, &[PBM]);
        });
    }

    // `PlaybackMan_FindFile`: no entries (zero, negative), a key at each position, a key that is
    // not there.
    #[test]
    fn playback_man_find_file_boundary() {
        store_v0!(t, a_find_file);
        run(t, 0x0026_cfe8, 400, &|c, r, _| {
            manager(c, r, 0, false);
            let count = pick(r, &[0, 1, 3, 4, 0xffff_ffff]);
            entries(c, r, count);
            let which = below(r, 4);
            let other = r.next_u32();
            let key = pick(r, &[c.bus.read32(ENTRIES + 12 * which), other, 1, 2]);
            args(c, &[PBM, key]);
        });
    }

    // `PlaybackMan_ApplyFile`: an entry with data (the decode) and without (the re-armed block).
    #[test]
    fn playback_man_apply_file_boundary() {
        store_v0!(t, a_apply_file);
        run(t, 0x0026_d020, SEEDS, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            entries(c, r, 4);
            words(c, r, BLOCK, 8);
            let index = below(r, 4);
            args(c, &[PBM, index]);
        });
    }

    // `ReplayCache_Deserialize`: random header words in the scratch frame (the faked copies leave
    // them as seeded).
    #[test]
    fn replay_cache_deserialize_boundary() {
        const STREAM_WORD: u32 = SCRATCH + 0x100;
        store_v0!(t, a_cache_deserialize);
        run(t, 0x0026_d558, SEEDS, &|c, r, _| {
            arm_b(c);
            words(c, r, CACHE, 8);
            let at = SCRATCH + 0x400 + 4 * below(r, 8);
            put32(c, STREAM_WORD, at);
            words(c, r, SCRATCH + 0x400, 16);
            words(c, r, crate::difftest::SP - 0x50, 8);
            args(c, &[CACHE, STREAM_WORD]);
        });
    }

    // `PlaybackMan_ctor`: any capacity and level tables.
    #[test]
    fn playback_man_ctor_boundary() {
        const PADS: u32 = SCRATCH + 0x1000;
        const TABLE: u32 = SCRATCH + 0x2000;
        store_v0!(t, a_ctor);
        run(t, 0x0026_c458, SEEDS, &|c, r, seed| {
            arm_b(c);
            world(c, r, 0, false);
            put32(c, GAME + GAME_LEVEL, LEVEL);
            put32(c, LEVEL + LEVEL_PADS, PADS);
            put32(c, PADS + PADS_TABLE, TABLE);
            words(c, r, TABLE, 4);
            if seed % 2 == 1 {
                // The player's input is a live typed object over stale words in RAM.
                let (pad, map) = (c.bus.read32(TABLE), c.bus.read32(TABLE + 4));
                put32(c, TABLE, !pad);
                put32(c, TABLE + 4, !map);
                let i = c.object::<Input>(TABLE);
                i.pad = pad;
                i.map = map;
            }
            words(c, r, PBM, 32);
            for at in [GP_FORMAT_A, GP_FORMAT_B, GP_FORMAT_C] {
                let v = r.next_u32();
                put32(c, at, v);
            }
            // Every allocation answers its own address (the pad words and the new input must
            // not overlap).
            let max = r.next_u32();
            args(c, &[PBM, max]);
        });
    }

    // `Replay_DeserializeSnapshot`: random header words in the scratch frame.
    #[test]
    fn replay_deserialize_snapshot_boundary() {
        const PP: u32 = SCRATCH + 0x100;
        store_v0!(t, a_deserialize_snapshot);
        run(t, 0x0026_d678, SEEDS, &|c, r, seed| {
            arm_b(c);
            words(c, r, REPLAY, 24);
            if seed % 2 == 0 {
                adopt_replay_frame(c, REPLAY);
            }
            let at = SCRATCH + 0x400 + 4 * below(r, 8);
            put32(c, PP, at);
            words(c, r, crate::difftest::SP - 0x70, 12);
            args(c, &[REPLAY, PP]);
        });
    }

    // `Replay_RestoreSnapshot`.
    #[test]
    fn replay_restore_snapshot_boundary() {
        run(a_restore_snapshot, 0x0026_db88, SEEDS, &|c, r, _| {
            arm_b(c);
            let (replay, frame) = (r.next_u32(), r.next_u32());
            args(c, &[replay, frame]);
        });
    }

    // `WorldState_Restore`: the forwarder passes four argument words.
    #[test]
    fn world_state_restore_boundary() {
        store_v0!(t, a_world_state_restore);
        run(t, 0x0026_dbd0, SEEDS, &|c, r, _| {
            arm_b(c);
            let v = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &v);
        });
    }

    // `PlaybackMan_IsFileLoaded`: no entry, an entry with data, without data with a pending
    // load (non-negative handle) and without one.
    #[test]
    fn playbackman_is_file_loaded_boundary() {
        store_v0!(t, a_is_file_loaded);
        run(t, 0x0026_c998, 400, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            entries(c, r, 4);
            let handle = pick(r, &[u32::MAX, 0, 5, 0x8000_0000]);
            put32(c, PBM + PBM_HANDLE, handle);
            let index = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            answer(c, 0, PLAYBACK_FIND_FILE, index);
            let file = r.next_u32();
            args(c, &[PBM, file]);
        });
    }

    // `PlaybackMan_StartFileLoad`: no entry, an entry with data, the load starting (handle >= 0)
    // and failing (negative).
    #[test]
    fn playbackman_start_file_load_boundary() {
        store_v0!(t, a_start_file_load);
        run(t, 0x0026_c9f0, 400, &|c, r, _| {
            arm_b(c);
            world(c, r, 0, false);
            manager(c, r, 0, false);
            entries(c, r, 4);
            for at in [GP_FORMAT_A, GP_FORMAT_B] {
                let v = r.next_u32();
                put32(c, at, v);
            }
            let index = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            answer(c, 0, PLAYBACK_FIND_FILE, index);
            let handle = pick(r, &[0xffff_ffff, 0, 7, 0x8000_0000]);
            answer(c, 1, ASYNC_FILE_LOAD, handle);
            let file = r.next_u32();
            args(c, &[PBM, file]);
        });
    }
}

//! `src/replay/frameptr.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-frameptr-1`): the replay stream's buffer and cursor, its object and node
//! references, and the replay camera helpers.
//!
//! State stays in guest RAM where the register-level code still reads it, through named offsets.
//! A replay stream (`ReplayStream`, vtable at `+0x0`) has its buffer begin at `+0x4`, end at
//! `+0x8`, cursor at `+0xc` and size / write cursor at `+0x10`; the replay (`Replay`) has its
//! stream count at `+0x8`, the stream size at `+0x14`, the streams (0x38 bytes each) from
//! `+0x2c`, the snapshot lists at `+0x3b0` and `+0x3bc`, the camera indices at `+0x630` and
//! `+0x634`. The riders come from `SSXApp->Game->World`: a count and an inline array of rider
//! pointers.
//!
//! Calls into code that is still register-level (the stream methods of other units, the camera
//! triggers, `operator new`, `EA_MemFree`, the handle resolver) and the stream's virtual calls are
//! `gcall`s / `gvcall`s by address, so the call logs match the old bodies'. The same unit's own
//! functions called by the old bodies (`ReplayStream_AllocBuffer`, `Replay_ApplyCamera`, ...) are
//! `gcall`s too, until the old bodies are deleted.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames, and
//! the stale argument registers the old bodies pass on to callees that take fewer arguments (the
//! callees take what is passed here).

#[cfg(test)]
const SNAPSHOT_LIST_PUSH_BACK: u32 = 0x0026_e5d0;
#[cfg(test)]
const REPLAY_STREAM_ALLOC_BUFFER: u32 = 0x0026_e908;
#[cfg(test)]
const WORLD_STATE_STREAM_CTOR: u32 = 0x0026_d5e8;
#[cfg(test)]
const SNAPSHOT_LIST_CTOR: u32 = 0x0026_e5a8;
#[cfg(test)]
const REPLAY_STREAM_CTOR: u32 = 0x0026_e8e0;
#[cfg(test)]
const WORLD_STATE_STREAM_RESET: u32 = 0x0026_d628;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::obj_node::node_instance;
use ssx3_game_base::race::metrix::RiderStats;
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::replay::{
    FRAME_LIST_AT, FRAME_STRIDE, FRAMES, FREE_FRAME_LIST_AT, adopt_replay, adopt_replay_frame,
    frame_addr, highlight_addr, is_playback, read_frame, read_replay, replay_state, with_frame,
    with_highlight, with_replay,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_base::view_man::{read_view_man, view_camera};
use ssx3_game_base::world::find_instance;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const REPLAY_STREAM_FREE_BUFFER: u32 = 0x0026_e968;
#[cfg(test)]
const REPLAY_SET_STATE: u32 = 0x0026_f4a0;
#[cfg(test)]
const REPLAY_RESET: u32 = 0x0026_f228;
#[cfg(test)]
const SNAPSHOT_LIST_CLEAR: u32 = 0x0026_e5c0;
#[cfg(test)]
const REPLAY_APPLY_CAMERA: u32 = 0x0026_edd8;
/// `operator new(size, tag, 0, 0)`.
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `EA_MemCopy(dst, src, n)` (the stream write).
#[cfg(test)]
const REPLAY_STREAM_WRITE: u32 = 0x003e_6574;
/// `InstancesMan_ResolveHandle(manager, id)`.
const RESOLVE_HANDLE: u32 = 0x0035_12c0;
const CAMERA_TRIGGER_MAN_UPDATE_MASK1: u32 = 0x0016_d1d8;
const CAMERA_TRIGGER_MAN_SET_IN_GAME_TRIGGERS: u32 = 0x0016_d1b8;
/// `ChaseCamController_BeginScriptCamera(camera_owner, camera)`.
const CAMERA_BEGIN_SCRIPT: u32 = 0x0016_1fa0;
const CAMERA_SET_OWNER: u32 = 0x0016_1f50;
/// `GameCamera_SetController(rider, 2)`.
const RIDER_SET_INPUT_ENABLED: u32 = 0x0015_dfd8;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXApp` pointer (`gp - 0x848`): its `Game` at `+0x84`, the game's rider list at `+0x84` of
/// that (`{ int count; Rider* riders[]; }`, the pointers inline from `+4`) and the instance
/// manager at `+0x88` of the game.
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_RIDERS: u32 = 0x84;
#[cfg(test)]
const GAME_INSTANCES: u32 = 0x88;
/// `cGameViewMan::m_uiNumPlayers` and `PlayerCamera[0]` (the code reads them through
/// `read_view_man`/`view_camera`).
#[cfg(test)]
const RIDERS_COUNT: u32 = 0x0;
#[cfg(test)]
const RIDERS_ARRAY: u32 = 0x4;
/// The camera trigger manager (`0x4c5830`).
const CAMERA_TRIGGER_MAN: u32 = 0x004c_5830;
/// The nine replay cameras (`kReplayCameras`).
const REPLAY_CAMERAS: u32 = 0x0044_5438;
const CAMERA_COUNT: i32 = 9;
/// The vtable of `WorldStateStream`, and the allocation tag of the stream buffer.
const WORLD_STATE_STREAM_VTABLE: u32 = 0x0048_1850;
const STREAM_BUFFER_TAG: u32 = 0x0048_1730;

// A `ReplayFrame` (`cReplayFramePtr` base): `Block` +0x4, `WriteData` +0x8, `ReadData` +0xc.
#[cfg(test)]
const RS_BEGIN: u32 = 0x4;
#[cfg(test)]
const RS_END: u32 = 0x8;
#[cfg(test)]
const RS_CURSOR: u32 = 0xc;
/// The vtable slots (`{ i16 delta; i16; u32 fn }`): the read at `+0x10` (slot 2), the write at
/// `+0x8` (slot 1).
const VT_READ: u32 = 2;
const VT_WRITE: u32 = 1;

// A `Replay`.
#[cfg(test)]
const R_STATE: u32 = 0x0;
#[cfg(test)]
const R_STREAM_COUNT: u32 = 0x8;
#[cfg(test)]
const R_STREAM_SIZE: u32 = 0x14;
#[cfg(test)]
const R_STREAMS: u32 = 0x2c;
#[cfg(test)]
const R_STREAM_STRIDE: u32 = 0x38;
#[cfg(test)]
const R_CAMERA: u32 = 0x630;
#[cfg(test)]
const R_INSTANT_CAMERA: u32 = 0x634;

/// An object (`+0x78`: its id, `+0x8`: its type).
const OBJ_ID: u32 = 0x78;
const OBJ_TYPE: u32 = 0x8;
/// A node reference (`+0x18`: the object it points at), only the test fixture writes it raw.
#[cfg(test)]
const NODE_OBJECT: u32 = 0x18;

/// `Replay_Init`: the streams' size (`0x14000`), the number of streams, and the state they start in.
const STREAM_SIZE: u32 = 0x1_4000;
const STREAM_TOTAL: u32 = 0xc_9800;
const STATE_RESETTING: u32 = 10;
const STATE_AFTER_10: u32 = 11;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The view manager (`SSXApp->Game->view_man`).
fn view_man(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    c.read_object::<GameModule, _>(game, |g| g.view_man)
}

// --- Functions. --------------------------------------------------------------------------------

/// `WorldStateStream* WorldStateStream_ctor(this)` (0x26d5e8): the replay stream's constructor,
/// the `WorldStateStream` vtable, an empty stream. Returns `this`.
pub fn world_state_stream_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    adopt_replay_frame(c, this);
    crate::replay::call_replay_stream_ctor(c, this)?;
    wr32(c, this, WORLD_STATE_STREAM_VTABLE);
    crate::replaycache::call_world_state_stream_reset(c, this)?;
    Ok(this)
}

/// `void ReplayStream_AllocBuffer(this, size)` (0x26e908): allocate the buffer and point the
/// begin, end and cursor at it; the write cursor is cleared.
pub fn replay_stream_alloc_buffer(c: &mut Cpu, this: u32, size: u32) -> R<()> {
    let buf = ssx3_game_mem::allocate::call_operator_new_named_a(c, size, STREAM_BUFFER_TAG, 0, 0)?;
    with_frame(c, this, |f| {
        f.size = 0;
        f.read_data = buf;
        f.block = buf;
        f.write_data = buf;
    });
    Ok(())
}

/// `u32 ReplayStream_SetBuffer(this, buf, len)` (0x26e950): the begin, cursor and size, the end
/// at `buf + len`. Returns the end.
pub fn replay_stream_set_buffer(c: &mut Cpu, this: u32, buf: u32, len: u32) -> u32 {
    let end = buf.wrapping_add(len);
    with_frame(c, this, |f| {
        f.size = len as i32;
        f.write_data = end;
        f.read_data = buf;
        f.block = buf;
    });
    end
}

/// `void ReplayStream_FreeBuffer(this)` (0x26e968): free the buffer (if there is one) and clear
/// the block fields.
pub fn replay_stream_free_buffer(c: &mut Cpu, this: u32) -> R<()> {
    let buf = read_frame(c, this, |f| f.block);
    if buf != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buf)?;
    }
    with_frame(c, this, |f| {
        f.size = 0;
        f.block = 0;
        f.write_data = 0;
        f.read_data = 0;
    });
    Ok(())
}

/// `u32 ReplayStream_RewindRead(this)` (0x26e9b0): the cursor back to the begin. Returns the begin.
pub fn replay_stream_rewind_read(c: &mut Cpu, this: u32) -> u32 {
    with_frame(c, this, |f| {
        f.read_data = f.block;
        f.block
    })
}

/// `u32 ReplayStream_Read(this, dst, n)` (0x26ea20): copy `n` bytes from the cursor to `dst` and
/// advance the cursor. Returns the new cursor.
pub fn replay_stream_read(c: &mut Cpu, this: u32, dst: u32, n: u32) -> R<u32> {
    let cursor = read_frame(c, this, |f| f.read_data);
    ssx3_game_libc::mem::call_ea_mem_copy(c, dst, cursor, n)?;
    // The copy may have written into the stream itself: the cursor is read again.
    let cursor = with_frame(c, this, |f| {
        f.read_data = f.read_data.wrapping_add(n);
        f.read_data
    });
    Ok(cursor)
}

/// `int ReplayStream_PeekInt(this)` (0x26ea68): read the next four bytes through the stream's
/// virtual read, restore the cursor, and return the (signed) 16-bit id of the header.
pub fn replay_stream_peek_int(c: &mut Cpu, this: u32) -> R<u32> {
    let cursor = read_frame(c, this, |f| f.read_data);
    // The virtual read fills the header through the pointer it is lent.
    let id = lend(c, 0x10, |c, hdr| -> R<u32> {
        gvcall(c, this, 0, VT_READ, &[hdr, 4])?;
        Ok(c.lh(hdr) as u32)
    })?;
    with_frame(c, this, |f| f.read_data = cursor);
    Ok(id)
}

/// `void* ReplayStream_ReadObjectRef(this)` (0x26eb48): read a 32-bit reference and resolve it:
/// -1 is none; else the instance manager's resolver, else the instance the world has for it.
pub fn replay_stream_read_object_ref(c: &mut Cpu, this: u32) -> R<u32> {
    // The virtual read fills the id (preset to -1) through the pointer it is lent.
    let id = lend(c, 0x10, |c, buf| -> R<u32> {
        wr32(c, buf, 0xffff_ffff);
        gvcall(c, this, 0, VT_READ, &[buf, 4])?;
        Ok(rd32(c, buf))
    })?;
    if id == 0xffff_ffff {
        return Ok(0);
    }
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let manager = c.read_object::<GameModule, _>(game, |g| g.instance_man);
    let found = gcall(c, RESOLVE_HANDLE, [manager, id])?;
    if found != 0 {
        return Ok(found);
    }
    Ok(find_instance(c, id))
}

/// `void ReplayStream_WriteObjectRef(out, obj)` (0x26ecd8): write the object's id (or -1) as four
/// bytes through the stream's virtual write.
pub fn replay_stream_write_object_ref(c: &mut Cpu, out: u32, obj: u32) -> R<()> {
    let id = if obj == 0 {
        0xffff_ffff
    } else {
        rd32(c, obj + OBJ_ID)
    };
    // The virtual write reads the id through the pointer it is lent.
    lend(c, 0x10, |c, buf| -> R<()> {
        wr32(c, buf, id);
        gvcall(c, out, 0, VT_WRITE, &[buf, 4])?;
        Ok(())
    })
}

/// `void ReplayStream_WriteNodeRef(out, node)` (0x26ed28): write `{ u32 id; u16 type; }` (the
/// object's id and type, or -1 and 0 for a node that points at none) through the virtual write.
pub fn replay_stream_write_node_ref(c: &mut Cpu, out: u32, node: u32) -> R<()> {
    let obj = node_instance(c, node);
    let (id, ty) = if obj == 0 {
        (0xffff_ffff, 0)
    } else {
        (rd32(c, obj + OBJ_ID), c.lhu(obj + OBJ_TYPE))
    };
    // The virtual write reads the record through the pointer it is lent (its last two bytes are
    // padding, unwritten as in the old body).
    lend(c, 0x10, |c, rec| -> R<()> {
        wr32(c, rec, id);
        c.sh(rec + 4, ty);
        gvcall(c, out, 0, VT_WRITE, &[rec, 8])?;
        Ok(())
    })
}

/// `Replay_SnapshotEmptyHookA` (0x26ed88): empty.
fn snapshot_empty_hook_a() {}

/// `void Replay_NextCamera(this)` (0x26ed98): step the camera index through the nine cameras and
/// apply it.
pub fn replay_next_camera(c: &mut Cpu, this: u32) -> R<()> {
    with_replay(c, this, |r| {
        r.current_replay_cam_index = r.current_replay_cam_index.wrapping_add(1) % CAMERA_COUNT;
    });
    call_apply_camera(c, this)?;
    Ok(())
}

/// `void Replay_ApplyCamera(this)` (0x26edd8): give every player camera of the view manager
/// (`m_uiNumPlayers` of them) the replay camera of the current index.
pub fn replay_apply_camera(c: &mut Cpu, this: u32) -> R<()> {
    let vm = view_man(c);
    let count = read_view_man(c, vm, |v| v.num_players) as i32;
    if count <= 0 {
        return Ok(());
    }
    for i in 0..count as u32 {
        let player_camera = view_camera(c, vm, i);
        let index = read_replay(c, this, |r| r.current_replay_cam_index) as u32;
        let camera = rd32(c, REPLAY_CAMERAS.wrapping_add(index << 2));
        let owner = c.read_object::<GameCamera, _>(player_camera, |g| g.chase_controller);
        gcall(c, CAMERA_BEGIN_SCRIPT, [owner, camera])?;
    }
    Ok(())
}

/// `void Replay_EnableReplayCameras(this)` (0x26ee68): refresh the camera triggers, apply the
/// replay camera.
pub fn replay_enable_replay_cameras(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, CAMERA_TRIGGER_MAN_UPDATE_MASK1, [CAMERA_TRIGGER_MAN])?;
    call_apply_camera(c, this)?;
    Ok(())
}

/// `void Replay_RestoreGameCameras(this)` (0x26eea0): the in-game camera triggers again, every
/// rider's camera back to the game, the replay's camera index cleared.
pub fn replay_restore_game_cameras(c: &mut Cpu, this: u32) -> R<()> {
    gcall(
        c,
        CAMERA_TRIGGER_MAN_SET_IN_GAME_TRIGGERS,
        [CAMERA_TRIGGER_MAN],
    )?;
    let vm = view_man(c);
    let count = read_view_man(c, vm, |v| v.num_players) as i32;
    if count > 0 {
        for i in 0..count as u32 {
            let player_camera = view_camera(c, vm, i);
            let controller = c.read_object::<GameCamera, _>(player_camera, |g| g.chase_controller);
            gcall(c, RIDER_SET_INPUT_ENABLED, [player_camera, 2])?;
            gcall(c, CAMERA_SET_OWNER, [controller])?;
        }
    }
    with_replay(c, this, |r| r.current_replay_cam_index = 0);
    Ok(())
}

/// `void Replay_EnableInstantReplayCameras(this)` (0x26ef30): refresh the camera triggers and
/// step the instant-replay camera index through the nine cameras.
pub fn replay_enable_instant_replay_cameras(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, CAMERA_TRIGGER_MAN_UPDATE_MASK1, [CAMERA_TRIGGER_MAN])?;
    with_replay(c, this, |r| {
        r.current_instant_replay_cam_index =
            r.current_instant_replay_cam_index.wrapping_add(1) % CAMERA_COUNT;
    });
    Ok(())
}

/// `void Replay_RestoreInstantReplayCameras(void)` (0x26ef80): the in-game camera triggers again,
/// the first rider's camera controller restored.
pub fn replay_restore_instant_replay_cameras(c: &mut Cpu) -> R<()> {
    gcall(
        c,
        CAMERA_TRIGGER_MAN_SET_IN_GAME_TRIGGERS,
        [CAMERA_TRIGGER_MAN],
    )?;
    let vm = view_man(c);
    let first = view_camera(c, vm, 0);
    gcall(c, RIDER_SET_INPUT_ENABLED, [first, 2])?;
    Ok(())
}

/// `void Replay_Init(this)` (0x26f180): size the streams, allocate each one's buffer, then reset
/// the replay (state 10).
pub fn replay_init(c: &mut Cpu, this: u32) -> R<()> {
    let count = STREAM_TOTAL as i32 / STREAM_SIZE as i32;
    let mut size = with_replay(c, this, |r| {
        r.frame_block_size = STREAM_SIZE;
        r.save_frame_ticks = 0;
        r.max_frames = count;
        r.frame_block_size
    });
    let mut i: i32 = 0;
    loop {
        call_alloc_buffer(c, frame_addr(this, i as u32), size)?;
        i = i.wrapping_add(1);
        let (max_frames, next_size) = read_replay(c, this, |r| (r.max_frames, r.frame_block_size));
        size = next_size;
        if i >= max_frames {
            break;
        }
    }
    crate::replay_stream::call_set_state(c, this, STATE_RESETTING)?;
    call_reset(c, this)?;
    Ok(())
}

/// `void Replay_FreeBuffers(this)` (0x26f428): free every stream's buffer and clear both
/// snapshot lists.
pub fn replay_free_buffers(c: &mut Cpu, this: u32) -> R<()> {
    let count = read_replay(c, this, |r| r.max_frames);
    if count > 0 {
        let mut i: i32 = 0;
        loop {
            call_free_buffer(c, frame_addr(this, i as u32))?;
            i = i.wrapping_add(1);
            if i >= read_replay(c, this, |r| r.max_frames) {
                break;
            }
        }
    }
    crate::replay::call_snapshot_list_clear(c, this + FRAME_LIST_AT)?;
    crate::replay::call_snapshot_list_clear(c, this + FREE_FRAME_LIST_AT)?;
    Ok(())
}

/// `void Replay_AdvanceFromState10(this)` (0x26f7b8): a replay in state 10 moves on to 11.
pub fn replay_advance_from_state10(c: &mut Cpu, this: u32) -> R<()> {
    if replay_state(c, this) == STATE_RESETTING {
        crate::replay_stream::call_set_state(c, this, STATE_AFTER_10)?;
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

adapter!(a_world_state_stream_ctor, |c| {
    let a = arg(c, 0);
    world_state_stream_ctor(c, a)
});
adapter!(a_alloc_buffer, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_stream_alloc_buffer(c, a, b).map(|_| 0)
});
adapter!(a_free_buffer, |c| {
    let a = arg(c, 0);
    replay_stream_free_buffer(c, a).map(|_| 0)
});
adapter!(a_read, |c| {
    let (a, b, n) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_stream_read(c, a, b, n)
});
adapter!(a_peek_int, |c| {
    let a = arg(c, 0);
    replay_stream_peek_int(c, a)
});
adapter!(a_read_object_ref, |c| {
    let a = arg(c, 0);
    replay_stream_read_object_ref(c, a)
});
adapter!(a_write_object_ref, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_stream_write_object_ref(c, a, b).map(|_| 0)
});
adapter!(a_write_node_ref, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_stream_write_node_ref(c, a, b).map(|_| 0)
});
adapter!(a_next_camera, |c| {
    let a = arg(c, 0);
    replay_next_camera(c, a).map(|_| 0)
});
adapter!(a_apply_camera, |c| {
    let a = arg(c, 0);
    replay_apply_camera(c, a).map(|_| 0)
});
adapter!(a_enable_replay_cameras, |c| {
    let a = arg(c, 0);
    replay_enable_replay_cameras(c, a).map(|_| 0)
});
adapter!(a_restore_game_cameras, |c| {
    let a = arg(c, 0);
    replay_restore_game_cameras(c, a).map(|_| 0)
});
adapter!(a_enable_instant_replay_cameras, |c| {
    let a = arg(c, 0);
    replay_enable_instant_replay_cameras(c, a).map(|_| 0)
});
adapter!(a_restore_instant_replay_cameras, |c| {
    replay_restore_instant_replay_cameras(c).map(|_| 0)
});
adapter!(a_init, |c| {
    let a = arg(c, 0);
    replay_init(c, a).map(|_| 0)
});
adapter!(a_free_buffers, |c| {
    let a = arg(c, 0);
    replay_free_buffers(c, a).map(|_| 0)
});
adapter!(a_advance_from_state10, |c| {
    let a = arg(c, 0);
    replay_advance_from_state10(c, a).map(|_| 0)
});

fn a_set_buffer(c: &mut Cpu) {
    adapt(c, e_set_buffer)
}

fn e_set_buffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(replay_stream_set_buffer(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_rewind_read(c: &mut Cpu) {
    adapt(c, e_rewind_read)
}

fn e_rewind_read(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(replay_stream_rewind_read(c, a.w(0))))
}

fn a_snapshot_empty_hook_a(c: &mut Cpu) {
    snapshot_empty_hook_a();
    ret(c);
}

// --- List `list-n6-replay-frameptr-2`: the replay manager (`Replay`, `cReplay` of the reference). ---
//
// The manager's fields (C++ names, `include/replay/replay.h`): `State` +0x0, `SaveState` +0x4,
// `MaxFrames` +0x8, `MaxPlayerHighlights` +0xc, `MaxChapters` +0x10, `SaveFrameTicks` +0x18,
// `SkipFrameTicks` +0x1c, `SkipFrame` +0x20, `PadNum` +0x28, the frames (`ReplayStream`, 0x38 bytes)
// from +0x2c, `FrameList` +0x3b0, `FreeFrameList` +0x3bc, `RecordTick` +0x3c8, `EndRecordTick`
// +0x3cc, `SaveFrame` +0x3d0, `InstantReplayFrame` +0x3d4, `PlaybackTick` +0x484, `PlaybackFrame`
// +0x488, `InputCache[2]` +0x48c, `Highlight[2]` +0x494 (0xb4 each), `NextFrame` +0x604, `Loaded`
// +0x608, `EndReplay` +0x60c, `ReplayError` +0x610, `ShowError` +0x614, `Cmd` +0x618,
// `AutoReplay` +0x61c, `InstantReplay` +0x620, `StartInstantReplay` +0x624, the camera indices at
// +0x630 / +0x634.
//
// Every callee of the old bodies stays a `gcall` / `gvcall` by address (the typed functions of this
// unit included, until the old bodies are deleted). Only the arguments the callee takes are passed:
// the stale argument registers the old bodies hand on are not reproduced.

#[cfg(test)]
const HIGHLIGHT_SLOT_INIT: u32 = 0x0027_2288;
#[cfg(test)]
const REPLAY_EMPTY_RESET_HOOK: u32 = 0x0026_f498;
const REPLAY_END_PLAYBACK: u32 = 0x0026_f980;
#[cfg(test)]
const REPLAY_FREE_BUFFERS: u32 = 0x0026_f428;
#[cfg(test)]
const REPLAY_SAVE_RESUME_SNAPSHOT: u32 = 0x0026_f7f8;
#[cfg(test)]
const REPLAY_BEGIN_PLAYBACK: u32 = 0x0026_f8a0;
#[cfg(test)]
const REPLAY_HANDLE_INPUT: u32 = 0x0026_fb88;
#[cfg(test)]
const REPLAY_PROCESS_COMMAND: u32 = 0x0026_fe50;
#[cfg(test)]
const REPLAY_NEXT_CAMERA: u32 = 0x0026_ed98;
#[cfg(test)]
const REPLAY_ENABLE_REPLAY_CAMERAS: u32 = 0x0026_ee68;
#[cfg(test)]
const REPLAY_ENABLE_INSTANT_REPLAY_CAMERAS: u32 = 0x0026_ef30;
#[cfg(test)]
const REPLAY_RECORD_SNAPSHOT: u32 = 0x0026_d760;
const REPLAY_ADD_SNAPSHOT: u32 = 0x0026_d740;
#[cfg(test)]
const REPLAY_RESTORE_SNAPSHOT: u32 = 0x0026_db88;
#[cfg(test)]
const REPLAY_FREE_SNAPSHOT: u32 = 0x0027_0238;
#[cfg(test)]
const REPLAY_PRUNE_SNAPSHOTS: u32 = 0x0027_0538;
#[cfg(test)]
const REPLAY_CANCEL_INSTANT_REPLAY: u32 = 0x0027_0628;
#[cfg(test)]
const REPLAY_END_INSTANT_REPLAY: u32 = 0x0027_0670;
#[cfg(test)]
const REPLAY_CLEAR_ALL_HIGHLIGHTS: u32 = 0x0027_0e18;
#[cfg(test)]
const REPLAY_SEEK_TO_SNAPSHOT: u32 = 0x0027_02f8;
#[cfg(test)]
const REPLAY_SEEK_TO_END: u32 = 0x0027_0378;
#[cfg(test)]
const REPLAY_STEP_FRAME: u32 = 0x0027_03f0;
const REPLAY_FIND_SNAPSHOT: u32 = 0x0026_e448;
#[cfg(test)]
const REPLAY_SEEK_NEXT_SNAPSHOT: u32 = 0x0026_e528;
#[cfg(test)]
const REPLAY_SEEK_PREV_SNAPSHOT: u32 = 0x0026_e568;
#[cfg(test)]
const REPLAY_CACHE_RESET: u32 = 0x0026_d168;
#[cfg(test)]
const REPLAY_STREAM_REWIND_READ: u32 = 0x0026_e9b0;
/// `HUFF_decode(src, 0, dst)`: returns the decoded size.
const HUFF_DECODE: u32 = 0x002c_85a0;
/// `EA_MemSet(dst, value, n)`.
#[cfg(test)]
const EA_MEM_SET: u32 = 0x003e_6448;
#[cfg(test)]
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `InputBinding_EvalBool(input, id)` and `InputBinding_EvalFloat(input, axis)`.
const INPUT_EVAL_BOOL: u32 = 0x0032_0c48;
const INPUT_EVAL_FLOAT: u32 = 0x0032_0bf0;
/// `GameModule_EndReplayPlayback(game)`.
const GAME_END_REPLAY_PLAYBACK: u32 = 0x0023_05c8;
/// `GameViewMan_UpdateCameras(views)`.
const GAME_VIEWS_UPDATE: u32 = 0x0022_e840;
/// `ChaseCamController_ClearOverride(camera)`.
const CHASE_CLEAR_OVERRIDE: u32 = 0x0016_20d0;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_ON_REPLAY_BEGIN: u32 = 0x0028_f200;

/// `SSXApp +0xb0`: the input of each player (pointer array).
const APP_INPUTS: u32 = 0xb0;
/// `Game +0x48 -> +0x14`: the replay speed controller (else the one at `gp + 0x2968`).
#[cfg(test)]
const GAME_SPEED_HOLDER: u32 = 0x48;
const SPEED_HOLDER_CONTROLLER: u32 = 0x14;
const SPEED_CONTROLLER_DEFAULT: u32 = 0x004a_5a58;
/// `Game +0xc -> +0x7c`: the AI's number of players allocated.
#[cfg(test)]
const GAME_AI: u32 = 0xc;
#[cfg(test)]
const AI_PLAYERS_ALLOCATED: u32 = 0x7c;
/// Vtable slots (`{ i16 delta; i16; u32 fn }`): the speed controller's set (`+0x10`), a frame's
/// destructor (`+0x38`), a chase controller's `snapCurrent` (`+0x20`, its vtable at `+0x14`).
const VT_SPEED_SET: u32 = 2;
const VT_FRAME_DTOR: u32 = 7;
const VT_SNAP_CURRENT: u32 = 4;
const CHASE_VTABLE: u32 = 0x14;
/// `camSubset[]` value of the manual chase camera.
const CHASE_CAMERA_MANUAL: u32 = 11;

#[cfg(test)]
const R_SAVE_FRAME_TICKS: u32 = 0x18;
#[cfg(test)]
const R_SKIP_FRAME_TICKS: u32 = 0x1c;
const R_SKIP_FRAME: u32 = 0x20;
#[cfg(test)]
const R_PAD_NUM: u32 = 0x28;
#[cfg(test)]
const R_RECORD_TICK: u32 = 0x3c8;
#[cfg(test)]
const R_END_RECORD_TICK: u32 = 0x3cc;
#[cfg(test)]
const R_SAVE_FRAME: u32 = 0x3d0;
#[cfg(test)]
const R_INSTANT_FRAME: u32 = 0x3d4;
#[cfg(test)]
const R_PLAYBACK_TICK: u32 = 0x484;
#[cfg(test)]
const R_PLAYBACK_FRAME: u32 = 0x488;
#[cfg(test)]
const R_INPUT_CACHE: u32 = 0x48c;
#[cfg(test)]
const R_LOADED: u32 = 0x608;
#[cfg(test)]
const R_END_REPLAY: u32 = 0x60c;
#[cfg(test)]
const R_REPLAY_ERROR: u32 = 0x610;
#[cfg(test)]
const R_SHOW_ERROR: u32 = 0x614;
#[cfg(test)]
const R_CMD: u32 = 0x618;
#[cfg(test)]
const R_AUTO_REPLAY: u32 = 0x61c;
#[cfg(test)]
const R_INSTANT_REPLAY: u32 = 0x620;
#[cfg(test)]
const R_START_INSTANT: u32 = 0x624;
/// A highlight slot's `Stats` (`tRiderStats`).
const HIGHLIGHT_STATS_SIZE: u32 = 0xac;
/// A recorded frame (`ReplayFrame`): `Next` +0x14, `FrameStartTick` +0x30.
#[cfg(test)]
const FRAME_NEXT: u32 = 0x14;
#[cfg(test)]
const FRAME_START_TICK: u32 = 0x30;

/// The replay states and commands (`replay.h`).
const S_RECORDING: u32 = 0;
const S_GAME_PLAYBACK: u32 = 1;
const S_INSTANT_PLAYBACK: u32 = 2;
const S_PLAYBACK_INPUT: u32 = 3;
const S_PLAYBACK_STEP: u32 = 4;
const S_PLAYBACK_UPDATE: u32 = 5;
const S_PLAYBACK_STEP_UPDATE: u32 = 6;
const S_PLAYBACK_START: u32 = 7;
const S_PLAYBACK_LOAD: u32 = 8;
const S_START_AUTO_REPLAY: u32 = 9;
const S_PRE_RACE: u32 = 10;
const S_START_RACE: u32 = 11;
const S_START_RACE_1: u32 = 12;
const S_REPLAY_END: u32 = 13;
const S_PAUSED: u32 = 14;
const CMD_REWIND: u32 = 1;
const CMD_LAST_FRAME: u32 = 2;
const CMD_PREV_FRAME: u32 = 3;
const CMD_NEXT_FRAME: u32 = 4;
const CMD_STEP: u32 = 5;
const CMD_TOGGLE_PAUSE: u32 = 6;
const CMD_PAUSE: u32 = 7;
const CMD_STOP: u32 = 8;

/// A state of 14 or 15 (paused / not set up): the replay does nothing.
fn idle_state(state: u32) -> bool {
    state.wrapping_sub(S_PAUSED) < 2
}

/// `SSXApp->Inputs[replay->PadNum]`.
fn pad_input(c: &mut Cpu, this: u32) -> u32 {
    let player = read_replay(c, this, |r| r.pad_num);
    let app = rd32(c, SSX_APP);
    rd32(c, app.wrapping_add(APP_INPUTS).wrapping_add(player << 2))
}

/// `InputBinding_EvalBool(input, id)`.
fn eval_bool(c: &mut Cpu, input: u32, id: u32) -> R<bool> {
    gcall(c, INPUT_EVAL_BOOL, [input, id])?;
    Ok(c.g[V0][0] != 0)
}

/// `Replay_SetState(this, state)`.
fn set_state(c: &mut Cpu, this: u32, state: u32) -> R<()> {
    crate::replay_stream::call_set_state(c, this, state)?;
    Ok(())
}

/// `void Replay_SaveResumeSnapshot(this)` (0x26f7f8, `cReplay::pushReplaySaveFrame`): when no
/// resume snapshot is held (`SaveFrame`), record a full (type 1) snapshot, keep it and add it.
pub fn replay_save_resume_snapshot(c: &mut Cpu, this: u32) -> R<()> {
    if read_replay(c, this, |r| r.save_frame) != 0 {
        return Ok(());
    }
    let snapshot = record_snapshot(c, this, 1)?;
    with_replay(c, this, |r| r.save_frame = snapshot);
    gcall(c, REPLAY_ADD_SNAPSHOT, [this, snapshot])?;
    Ok(())
}

/// `Replay_RecordSnapshot(this, &{key, 0, 0})`: the descriptor is lent to the call.
fn record_snapshot(c: &mut Cpu, this: u32, key: u32) -> R<u32> {
    lend(c, 0x10, |c, desc| {
        c.sh(desc, key as u64);
        c.sb(desc + 2, 0);
        c.sb(desc + 3, 0);
        crate::playbackman::call_record_snapshot(c, this, desc)
    })
}

/// `Replay_RecordSnapshot(this, {key, 0, 0})` then `Replay_AddSnapshot(this, result)`.
fn push_snapshot(c: &mut Cpu, this: u32, key: u32) -> R<()> {
    let snapshot = record_snapshot(c, this, key)?;
    gcall(c, REPLAY_ADD_SNAPSHOT, [this, snapshot])?;
    Ok(())
}

/// The step command (`0x6a` / `0x6b`, `0x67`, `0x66`'s unpause): the command to queue given the
/// replay state: 7 (pause first) when not in playback input (3); in it, `result` unless the
/// playback cursor sits on the last recorded tick (then none).
fn paused_gate(c: &mut Cpu, this: u32, result: u32) -> u32 {
    if replay_state(c, this) != S_PLAYBACK_INPUT {
        return CMD_PAUSE;
    }
    if read_replay(c, this, |r| r.playback_tick == r.end_record_tick) {
        0
    } else {
        result
    }
}

/// Queue `command` (0 none) and answer whether there is one.
fn queue_command(c: &mut Cpu, this: u32, command: u32) -> u32 {
    with_replay(c, this, |r| r.cmd = command);
    (command != 0) as u32
}

/// The two speed commands (`0x68` slower to `4`, `0x69` to `3`): not in playback input, pause
/// first; else set the speed through the controller unless the cursor is at the end (the last
/// tick; the start for `0x69`), where the command is dropped.
fn speed_command(c: &mut Cpu, this: u32, speed: u32, at_start_only: bool, command: u32) -> R<u32> {
    if replay_state(c, this) != S_PLAYBACK_INPUT {
        return Ok(queue_command(c, this, CMD_PAUSE));
    }
    let (tick, end) = read_replay(c, this, |r| (r.playback_tick, r.end_record_tick));
    let at_end = if at_start_only {
        tick == 0
    } else {
        tick == end
    };
    let (mode, queued) = if at_end { (4, 0) } else { (2, command) };
    gvcall(c, speed, 0, VT_SPEED_SET, &[mode])?;
    Ok(queue_command(c, this, queued))
}

/// `int Replay_HandleInput(Replay* this, int canExit)` (0x26fb88, `cReplay::updateInput`): read
/// the replay controls of the watching player and queue one command in `Cmd`; true when one was
/// queued. Nothing happens while a command is pending; none is read during an auto or instant
/// replay. Bindings, in order: `0x6a` step (arms the hold delay), `0x6b` step held, `0x67`
/// toggle pause, `0x66` leave (`canExit` ends the playback), `0x68` / `0x69` speed, `0x6c` next
/// camera.
///
/// Tick rate: the hold delay and the every-other-frame toggle count 60 Hz frames, so the hold
/// logic runs on its own 60 Hz frames (`tick::frame60_due` keyed by `SkipFrame`, restarted by a
/// new press with `frame60_ran`); nothing changes at 60.
pub fn replay_handle_input(c: &mut Cpu, this: u32, can_exit: u32) -> R<u32> {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let holder = c.read_object::<GameModule, _>(game, |g| g.ui_engine);
    let held = rd32(c, holder.wrapping_add(SPEED_HOLDER_CONTROLLER));
    let speed = if held != 0 {
        held
    } else {
        SPEED_CONTROLLER_DEFAULT
    };
    let (cmd, player, auto_replay, instant_replay) = read_replay(c, this, |r| {
        (r.cmd, r.pad_num, r.auto_replay, r.instant_replay)
    });
    if cmd != 0 {
        return Ok(0);
    }
    let input = rd32(c, app.wrapping_add(APP_INPUTS).wrapping_add(player << 2));
    if auto_replay != 0 || instant_replay != 0 {
        return Ok(queue_command(c, this, 0));
    }

    // Step: pressed (0x6a) steps at once and arms a 10 frame delay.
    if eval_bool(c, input, 0x6a)? {
        with_replay(c, this, |r| {
            r.skip_frame_ticks = 10;
            r.skip_frame = 0;
        });
        tick::frame60_ran(c, this + R_SKIP_FRAME, u32::MAX);
        let command = paused_gate(c, this, CMD_STEP);
        return Ok(queue_command(c, this, command));
    }
    // Step held (0x6b): after the delay, every other 60 Hz frame.
    if eval_bool(c, input, 0x6b)? {
        if !tick::frame60_due(c, this + R_SKIP_FRAME, 0) {
            return Ok(queue_command(c, this, 0));
        }
        let (delay, toggle) = with_replay(c, this, |r| {
            if r.skip_frame_ticks > 0 {
                r.skip_frame_ticks -= 1;
            }
            r.skip_frame ^= 1;
            (r.skip_frame_ticks, r.skip_frame)
        });
        if delay > 0 || toggle != 0 {
            return Ok(queue_command(c, this, 0));
        }
        let command = paused_gate(c, this, CMD_STEP);
        return Ok(queue_command(c, this, command));
    }
    // Toggle pause (0x67).
    if eval_bool(c, input, 0x67)? {
        let command = paused_gate(c, this, CMD_TOGGLE_PAUSE);
        return Ok(queue_command(c, this, command));
    }
    // Leave (0x66): end the playback, or pause it first.
    if eval_bool(c, input, 0x66)? {
        if can_exit != 0 {
            let app = rd32(c, SSX_APP);
            let game = rd32(c, app.wrapping_add(APP_GAME));
            c.release_object(game);
            gcall(c, GAME_END_REPLAY_PLAYBACK, [game])?;
            with_replay(c, this, |r| r.cmd = CMD_STOP);
        } else if replay_state(c, this) != S_PLAYBACK_INPUT {
            with_replay(c, this, |r| r.cmd = CMD_PAUSE);
        }
        return Ok(0);
    }
    if eval_bool(c, input, 0x68)? {
        return speed_command(c, this, speed, false, CMD_NEXT_FRAME);
    }
    if eval_bool(c, input, 0x69)? {
        return speed_command(c, this, speed, true, CMD_PREV_FRAME);
    }
    // Next camera (0x6c).
    if eval_bool(c, input, 0x6c)? {
        gvcall(c, speed, 0, VT_SPEED_SET, &[2])?;
        call_next_camera(c, this)?;
    }
    Ok(queue_command(c, this, 0))
}

/// States 0 / 12 of `Replay_Update` (recording).
fn update_record(c: &mut Cpu, this: u32) -> R<()> {
    set_state(c, this, S_RECORDING)?;
    let (ending, loaded) = with_replay(c, this, |r| {
        let ending = r.end_replay;
        r.save_frame = 0;
        (ending, r.loaded)
    });
    if ending != 0 {
        // A loaded replay keeps its end; else close the recording with a full snapshot.
        if loaded != 0 {
            return Ok(());
        }
        crate::snapshot_control::call_cancel_instant_replay(c, this)?;
        crate::replaycache::call_clear_all_highlights(c, this)?;
        crate::replaycache::call_prune_snapshots(c, this)?;
        push_snapshot(c, this, 1)?;
        return set_state(c, this, S_REPLAY_END);
    }
    let (start_instant, frame, error) = read_replay(c, this, |r| {
        (
            r.start_instant_replay,
            r.instant_replay_frame,
            r.replay_error,
        )
    });
    if start_instant != 0 {
        call_begin_playback(c, this, frame, 1, 0)?;
        set_state(c, this, S_INSTANT_PLAYBACK)?;
        with_replay(c, this, |r| {
            r.start_instant_replay = 0;
            r.instant_replay = 1;
        });
        return Ok(());
    }
    if error == 0 {
        // Every 60 ticks: prune, and push a snapshot (a full one at tick 0 and every
        // `SaveFrameTicks` ticks).
        let tick = read_replay(c, this, |r| r.record_tick);
        if tick.wrapping_rem(60) == 0 {
            crate::replaycache::call_prune_snapshots(c, this)?;
            let (tick, every) = read_replay(c, this, |r| (r.record_tick, r.save_frame_ticks));
            let full = tick == 0 || (every != 0 && tick.wrapping_rem(every) == 0);
            push_snapshot(c, this, full as u32)?;
        }
        with_replay(c, this, |r| {
            if r.replay_error == 0 {
                r.end_record_tick = r.end_record_tick.wrapping_add(1);
            }
        });
    }
    with_replay(c, this, |r| r.record_tick = r.record_tick.wrapping_add(1));
    Ok(())
}

/// `void Replay_Update(Replay* this)` (0x26f4a8, `cReplay::update`): the replay manager's
/// per-tick step. Counts `ShowError` down, clears `NextFrame`, turns a pending unpause command
/// (7) into playback input (3), clears `SkipFrame` outside states 3 and 4, then by state:
/// recording (0 / 12), instant replay (2: input and commands until the cursor reaches the last
/// recorded tick, then end it and record), playback (3: the skip binding `0x6b`, then the
/// command), 4 to 7 back to playback input, 8 / 9 start a replay, 11 on to 12, 10 / 13 nothing,
/// 1 (and anything else) processes the command. The state switch is a native `match` (the old
/// body read the jump table at 0x481750).
pub fn replay_update(c: &mut Cpu, this: u32) -> R<()> {
    let cmd = with_replay(c, this, |r| {
        if idle_state(r.state) {
            return None;
        }
        if r.show_error > 0 {
            r.show_error -= 1;
        }
        let cmd = r.cmd;
        r.next_frame = 0;
        Some(cmd)
    });
    let Some(cmd) = cmd else {
        return Ok(());
    };
    if cmd == CMD_PAUSE {
        set_state(c, this, S_PLAYBACK_INPUT)?;
    }
    let state = with_replay(c, this, |r| {
        if r.state.wrapping_sub(S_PLAYBACK_INPUT) >= 2 {
            r.skip_frame = 0;
        }
        r.state
    });
    match state {
        S_START_RACE => set_state(c, this, S_START_RACE_1),
        S_RECORDING | S_START_RACE_1 => update_record(c, this),
        S_INSTANT_PLAYBACK => {
            let (record, cursor) = read_replay(c, this, |r| (r.record_tick, r.playback_tick));
            let tick = record.wrapping_sub(1);
            if cursor < tick {
                call_handle_input(c, this, 0)?;
                call_process_command(c, this)?;
                Ok(())
            } else {
                crate::replaycache::call_end_instant_replay(c, this)?;
                update_record(c, this)
            }
        }
        S_PLAYBACK_INPUT => {
            let input = pad_input(c, this);
            if input != 0 && eval_bool(c, input, 0x6b)? {
                call_handle_input(c, this, 0)?;
            }
            call_process_command(c, this)?;
            Ok(())
        }
        S_START_AUTO_REPLAY => {
            call_begin_playback(c, this, 0, 0, 1)?;
            set_state(c, this, S_GAME_PLAYBACK)?;
            with_replay(c, this, |r| r.auto_replay = 1);
            Ok(())
        }
        S_PLAYBACK_LOAD => {
            call_begin_playback(c, this, 0, 0, 0)?;
            set_state(c, this, S_PLAYBACK_INPUT)
        }
        S_PLAYBACK_STEP..=S_PLAYBACK_START => set_state(c, this, S_PLAYBACK_INPUT),
        S_PRE_RACE | S_REPLAY_END => Ok(()),
        _ => {
            call_process_command(c, this)?;
            Ok(())
        }
    }
}

/// The state after a seek: the cursor at tick 0 -> 6, else 5.
fn seeked_state(c: &mut Cpu, this: u32) -> R<()> {
    let state = if read_replay(c, this, |r| r.playback_tick) == 0 {
        S_PLAYBACK_STEP_UPDATE
    } else {
        S_PLAYBACK_UPDATE
    };
    set_state(c, this, state)
}

/// `void Replay_ProcessCommand(Replay* this)` (0x26fe50, `cReplay::processInput`): apply the
/// pending command and clear it. Rewind / last frame / previous key frame / next key frame
/// seek and step once (state 5, or 6 at tick 0), step steps one frame (state 4), toggle pause
/// switches 3 and 1, pause enters 3, stop does nothing; no command steps one frame unless in
/// playback input. The seeks (commands 1 to 4) also redraw: the first view's chase controller
/// is reset and snapped, then the views update.
pub fn replay_process_command(c: &mut Cpu, this: u32) -> R<()> {
    let mut redraw = false;
    match read_replay(c, this, |r| r.cmd) {
        CMD_REWIND => {
            crate::snapshot_control::call_seek_to_snapshot(c, this, 0)?;
            redraw = true;
            crate::replaycache_8::call_step_frame(c, this, 1)?;
            seeked_state(c, this)?;
        }
        CMD_LAST_FRAME => {
            crate::replaycache::call_seek_to_end(c, this)?;
            redraw = true;
            crate::replaycache_8::call_step_frame(c, this, 1)?;
            seeked_state(c, this)?;
        }
        CMD_PREV_FRAME => {
            redraw = true;
            let tick = read_replay(c, this, |r| r.playback_tick);
            let frame = gcall(c, REPLAY_FIND_SNAPSHOT, [this, tick as u32])?;
            let tick = with_replay(c, this, |r| {
                r.playback_frame = frame;
                r.playback_tick
            });
            // At the start of its frame (or of the next one): to the frame before.
            let (start, next) = read_frame(c, frame, |f| (f.frame_start_tick, f.next));
            let back = if tick == start {
                true
            } else {
                next != 0 && read_frame(c, next, |f| f.frame_start_tick) == tick
            };
            if back {
                crate::replay::call_seek_prev_snapshot(c, this)?;
            }
            crate::replaycache_8::call_step_frame(c, this, 1)?;
            seeked_state(c, this)?;
        }
        CMD_NEXT_FRAME => {
            redraw = true;
            let frame = read_replay(c, this, |r| r.playback_frame);
            if read_frame(c, frame, |f| f.next) != 0 {
                crate::replay::call_seek_next_snapshot(c, this)?;
                crate::replaycache_8::call_step_frame(c, this, 1)?;
                set_state(c, this, S_PLAYBACK_UPDATE)?;
            }
        }
        CMD_STEP => {
            crate::replaycache_8::call_step_frame(c, this, 0)?;
            set_state(c, this, S_PLAYBACK_STEP)?;
        }
        CMD_TOGGLE_PAUSE => {
            let state = if replay_state(c, this) == S_PLAYBACK_INPUT {
                S_GAME_PLAYBACK
            } else {
                S_PLAYBACK_INPUT
            };
            set_state(c, this, state)?;
        }
        CMD_PAUSE => set_state(c, this, S_PLAYBACK_INPUT)?,
        CMD_STOP => {}
        _ => {
            if replay_state(c, this) != S_PLAYBACK_INPUT {
                with_replay(c, this, |r| r.next_frame = 1);
                crate::replaycache_8::call_step_frame(c, this, 0)?;
            }
        }
    }
    with_replay(c, this, |r| r.cmd = 0);
    if redraw {
        let views = view_man(c);
        let first = view_camera(c, views, 0);
        let controller = c.read_object::<GameCamera, _>(first, |g| g.chase_controller);
        gcall(c, CHASE_CLEAR_OVERRIDE, [controller])?;
        gvcall(c, controller, CHASE_VTABLE, VT_SNAP_CURRENT, &[])?;
        gcall(c, GAME_VIEWS_UPDATE, [views])?;
    }
    Ok(())
}

/// `void Replay_UpdateCameraInput(Replay* this)` (0x26fa78, `cReplay::updateCameraSelect`): in
/// playback input (3), the camera binding `0x6c` refreshes the views; while the current replay
/// camera is the manual chase camera (11), so does any movement on the axes `0x31`, `0x30`,
/// `0x32`, `0x33` (compared with 0.0 the way the FPU does).
pub fn replay_update_camera_input(c: &mut Cpu, this: u32) -> R<()> {
    if replay_state(c, this) != S_PLAYBACK_INPUT {
        return Ok(());
    }
    let input = pad_input(c, this);
    if eval_bool(c, input, 0x6c)? {
        let views = view_man(c);
        gcall(c, GAME_VIEWS_UPDATE, [views])?;
    }
    let camera = read_replay(c, this, |r| r.current_replay_cam_index) as u32;
    if rd32(c, REPLAY_CAMERAS.wrapping_add(camera << 2)) != CHASE_CAMERA_MANUAL {
        return Ok(());
    }
    for axis in [0x31, 0x30, 0x32, 0x33] {
        gcall(c, INPUT_EVAL_FLOAT, [input, axis])?;
        if !FpuF32(c.f[0]).eq_s(FpuF32::ZERO) {
            let views = view_man(c);
            gcall(c, GAME_VIEWS_UPDATE, [views])?;
            break;
        }
    }
    Ok(())
}

/// `void Replay_Reset(Replay* this)` (0x26f228, `cReplay::reset`): unless paused or not set up
/// (14, 15): empty hook, `SaveState` 15, state 10, clear the playback, record and write
/// bookkeeping, release the two input caches and clear the two highlight slots (player ids 0 and
/// 1), empty the frame list and the free list and put all `MaxFrames` frames on the free list,
/// reset the camera indices, and size the highlight / chapter limits by the AI's player count.
pub fn replay_reset(c: &mut Cpu, this: u32) -> R<()> {
    if idle_state(replay_state(c, this)) {
        return Ok(());
    }
    call_empty_reset_hook(c)?;
    with_replay(c, this, |r| r.save_state = 15);
    set_state(c, this, S_PRE_RACE)?;
    with_replay(c, this, |r| {
        r.end_replay = 0;
        r.replay_error = 0;
        r.show_error = 0;
        r.pause_record = 0;
        r.pause_record_tick = 0;
        r.pad_num = 0;
        r.loaded = 0;
        r.playback_tick = 0;
        r.record_tick = 0;
        r.end_record_tick = 0;
        r.playback_frame = 0;
        r.instant_replay_frame = 0;
        r.next_candidate = 0;
        r.save_frame = 0;
        r.skip_frame_ticks = 0;
        r.skip_frame = 0;
        r.cmd = 0;
        r.auto_replay = 0;
        r.instant_replay = 0;
        r.start_instant_replay = 0;
        r.write_block = 0;
        r.write_data = 0;
        r.write_tmp = 0;
        r.write_src = 0;
        r.write_src_size = 0;
        r.write_state = 0;
        r.write_size = 0;
        r.write_index = 0;
        r.write_index_max = 0;
        r.write_frame = 0;
        r.write_block_data = 0;
        r.write_block_data_size = 0;
        r.write_cmd_frame = 0;
        r.write_cache_save = 0;
        r.write_save_size = 0;
        r.write_remaining = 0;
        r.write_frame_count = 0;
    });
    for i in 0..2 {
        let cache = read_replay(c, this, |r| r.input_cache[i as usize]);
        if cache != 0 {
            crate::playbackman::call_cache_reset(c, cache)?;
        }
        // `EA_MemSet(&Highlight[i].Stats, 0, sizeof(tRiderStats))`, as a typed clear.
        with_highlight(c, highlight_addr(this, i), |h| {
            h.frame = 0;
            h.stats = RiderStats::from_le(&[0; HIGHLIGHT_STATS_SIZE as usize]);
            h.player_id = i as i32;
        });
    }
    crate::replay::call_snapshot_list_clear(c, this + FRAME_LIST_AT)?;
    crate::replay::call_snapshot_list_clear(c, this + FREE_FRAME_LIST_AT)?;
    if read_replay(c, this, |r| r.max_frames) > 0 {
        let mut i: i32 = 0;
        loop {
            crate::replay_stream::call_push_snapshot(
                c,
                this + FREE_FRAME_LIST_AT,
                frame_addr(this, i as u32),
            )?;
            i = i.wrapping_add(1);
            if i >= read_replay(c, this, |r| r.max_frames) {
                break;
            }
        }
    }
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let single = c.read_object::<Ai, _>(ai, |a| a.players_allocated) == 1;
    with_replay(c, this, |r| {
        r.current_replay_cam_index = 0;
        r.current_instant_replay_cam_index = 0;
        (r.max_player_highlights, r.max_chapters) = if single { (3, 3) } else { (1, 0) };
    });
    Ok(())
}

/// `Replay* Replay_ctor(Replay* this)` (0x26efb8, `cReplay::cReplay`): construct the 16 frames,
/// the two snapshot lists and the two highlight slots, enter state 15 and clear the two input
/// caches. Returns `this`.
pub fn replay_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    adopt_replay(c, this);
    for i in 0..FRAMES {
        call_world_state_stream_ctor(c, frame_addr(this, i))?;
    }
    crate::replay::call_snapshot_list_ctor(c, this + FRAME_LIST_AT)?;
    crate::replay::call_snapshot_list_ctor(c, this + FREE_FRAME_LIST_AT)?;
    for i in 0..2 {
        crate::replaycache::call_highlight_slot_init(c, highlight_addr(this, i))?;
    }
    set_state(c, this, 15)?;
    with_replay(c, this, |r| r.input_cache = [0, 0]);
    Ok(this)
}

/// `Replay_EmptyResetHook` (0x26f498): empty.
fn replay_empty_reset_hook() {}

/// `Replay_SnapshotEmptyHookB` (0x26ed90): empty.
fn replay_snapshot_empty_hook_b() {}

/// `void Replay_SetControllerIndex(Replay* this, int index)` (0x26f898, `setReplayPadNum`).
pub fn replay_set_controller_index(c: &mut Cpu, this: u32, index: u32) {
    with_replay(c, this, |r| r.pad_num = index);
}

/// `void* ReplayStream_ReadNodeRef(stream, owner)` (0x26ec08): read an 8 byte `{ u32 id; u16
/// type; }` record through the stream's virtual read; an id of -1 is no node (0). Else the node is
/// the instance the world has for the id, and it is updated: `owner` at `+0xc`, flags at `+0x8`
/// (keep `0xffff0300`, take `type & 0xfcff`). As the old body does, a missing node is written
/// through address 0 (the stores at 0x8 and 0xc).
pub fn replay_stream_read_node_ref(c: &mut Cpu, stream: u32, owner: u32) -> R<u32> {
    // The virtual read fills the record (id preset to -1) through the pointer it is lent.
    let (id, kind) = lend(c, 0x10, |c, rec| -> R<(u32, u32)> {
        wr32(c, rec, 0xffff_ffff);
        gvcall(c, stream, 0, VT_READ, &[rec, 8])?;
        Ok((rd32(c, rec), c.lhu(rec + 4) as u32))
    })?;
    if id == 0xffff_ffff {
        return Ok(0);
    }
    let node = find_instance(c, id);
    wr32(c, node.wrapping_add(0xc), owner);
    let flags = rd32(c, node.wrapping_add(8));
    wr32(
        c,
        node.wrapping_add(8),
        (flags & 0xffff_0300) | (kind & 0xfcff),
    );
    Ok(node)
}

/// `void Replay_dtor(Replay* this, int flags)` (0x26f088, `cReplay::~cReplay`): stop a running
/// replay (state 1 to 9, or negative), run the empty reset hook, free the stream buffers, destroy
/// the 16 frames last to first through their virtual destructor (slot 7, flags 0; the highlight
/// slots' destructors are empty) and free `this` when `flags & 1`.
pub fn replay_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if is_playback(replay_state(c, this)) {
        gcall(c, REPLAY_END_PLAYBACK, [this])?;
    }
    call_empty_reset_hook(c)?;
    call_free_buffers(c, this)?;
    let first = frame_addr(this, 0);
    if first != 0 {
        let end = frame_addr(this, FRAMES);
        let mut stream = end.wrapping_sub(FRAME_STRIDE);
        if first != end {
            loop {
                gvcall(c, stream, 0, VT_FRAME_DTOR, &[0])?;
                let more = first != stream;
                stream = stream.wrapping_sub(FRAME_STRIDE);
                if !more {
                    break;
                }
            }
        }
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `int ReplayStream_Decompress(stream, u8** pp, src)` (0x26eab8, `loadBlock`): read the block's
/// tag from `src` and its size from `*pp`, step over the size, Huffman-decode what follows into
/// the stream's buffer, step `*pp` past the packed bytes, set the end after the decoded bytes and
/// rewind the read cursor. Returns 1.
pub fn replay_stream_decompress(c: &mut Cpu, stream: u32, pp: u32, src: u32) -> R<u32> {
    // The tag and the packed size are copied into a lent 8-byte header; the size is read back
    // once.
    let packed_size = lend(c, 8, |c, header| -> R<u32> {
        ssx3_game_libc::mem::call_ea_mem_copy(c, header, src, 4)?;
        let packed = rd32(c, pp);
        ssx3_game_libc::mem::call_ea_mem_copy(c, header + 4, packed, 4)?;
        Ok(rd32(c, header + 4))
    })?;
    let packed = rd32(c, pp).wrapping_add(4);
    wr32(c, pp, packed);
    let buffer = read_frame(c, stream, |f| f.block);
    let size = gcall(c, HUFF_DECODE, [packed, 0, buffer])?;
    let after = rd32(c, pp).wrapping_add(packed_size);
    wr32(c, pp, after);
    with_frame(c, stream, |f| f.write_data = f.block.wrapping_add(size));
    call_rewind_read(c, stream)?;
    Ok(1)
}

/// `void Replay_RestoreResumeSnapshot(Replay* this)` (0x26f850, `popReplaySaveFrame`): restore the
/// resume snapshot, free it and clear the slot, when there is one.
pub fn replay_restore_resume_snapshot(c: &mut Cpu, this: u32) -> R<()> {
    let snapshot = read_replay(c, this, |r| r.save_frame);
    if snapshot != 0 {
        crate::playbackman::call_restore_snapshot(c, this, snapshot)?;
        let snapshot = read_replay(c, this, |r| r.save_frame);
        crate::snapshot_control::call_free_snapshot(c, this, snapshot)?;
        with_replay(c, this, |r| r.save_frame = 0);
    }
    Ok(())
}

/// `void Replay_BeginPlayback(Replay* this, int frame, int instant, int auto)` (0x26f8a0,
/// `cReplay::startReplay`): unless paused or not set up (14, 15): save the resume snapshot when no
/// replay is loaded, state 7, clear the command and auto-replay words, store `instant`, seek to
/// `frame` and step once, then the instant-replay cameras or the replay cameras; a replay that is
/// neither instant nor automatic also tells the audio system the replay begins.
pub fn replay_begin_playback(c: &mut Cpu, this: u32, frame: u32, instant: u32, auto: u32) -> R<()> {
    if idle_state(replay_state(c, this)) {
        return Ok(());
    }
    if read_replay(c, this, |r| r.loaded) == 0 {
        call_save_resume_snapshot(c, this)?;
    }
    set_state(c, this, S_PLAYBACK_START)?;
    with_replay(c, this, |r| {
        r.cmd = 0;
        r.auto_replay = 0;
        r.instant_replay = instant;
    });
    crate::snapshot_control::call_seek_to_snapshot(c, this, frame)?;
    crate::replaycache_8::call_step_frame(c, this, 1)?;
    if instant != 0 {
        call_enable_instant_replay_cameras(c, this)?;
    } else {
        call_enable_replay_cameras(c, this)?;
        if auto == 0 {
            let audio = gcall(c, AUDIO_GET_INSTANCE, [this])?;
            gcall(c, AUDIO_ON_REPLAY_BEGIN, [audio])?;
        }
    }
    Ok(())
}

// --- Adapters (list 2). ------------------------------------------------------------------------

adapter!(a_save_resume_snapshot, |c| {
    let a = arg(c, 0);
    replay_save_resume_snapshot(c, a).map(|_| 0)
});
adapter!(a_handle_input, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_handle_input(c, a, b)
});
adapter!(a_update, |c| {
    let a = arg(c, 0);
    replay_update(c, a).map(|_| 0)
});
adapter!(a_reset, |c| {
    let a = arg(c, 0);
    replay_reset(c, a).map(|_| 0)
});
adapter!(a_ctor, |c| {
    let a = arg(c, 0);
    replay_ctor(c, a)
});
adapter!(a_read_node_ref, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_stream_read_node_ref(c, a, b)
});
adapter!(a_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_dtor(c, a, b).map(|_| 0)
});
adapter!(a_process_command, |c| {
    let a = arg(c, 0);
    replay_process_command(c, a).map(|_| 0)
});
adapter!(a_update_camera_input, |c| {
    let a = arg(c, 0);
    replay_update_camera_input(c, a).map(|_| 0)
});
adapter!(a_decompress, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_stream_decompress(c, a, b, d)
});
adapter!(a_restore_resume_snapshot, |c| {
    let a = arg(c, 0);
    replay_restore_resume_snapshot(c, a).map(|_| 0)
});
adapter!(a_begin_playback, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    replay_begin_playback(c, a, b, d, e).map(|_| 0)
});

fn a_empty_reset_hook(c: &mut Cpu) {
    replay_empty_reset_hook();
    ret(c);
}

fn a_snapshot_empty_hook_b(c: &mut Cpu) {
    replay_snapshot_empty_hook_b();
    ret(c);
}

fn a_set_controller_index(c: &mut Cpu) {
    adapt(c, e_set_controller_index)
}

fn e_set_controller_index(c: &mut Cpu, a: &Args) -> Done {
    replay_set_controller_index(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// WorldStateStream_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_state_stream_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d5e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_state_stream_ctor)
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
            world_state_stream_ctor(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_SetBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_buffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e950;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_buffer)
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
        let r = replay_stream_set_buffer(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_FreeBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_buffer(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e968;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_buffer)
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
            replay_stream_free_buffer(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_RewindRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rewind_read(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e9b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rewind_read)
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
        let r = replay_stream_rewind_read(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_PeekInt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_peek_int(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ea68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_peek_int)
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
            replay_stream_peek_int(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_NextCamera called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_camera(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ed98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_next_camera)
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
            replay_next_camera(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_ApplyCamera called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_camera(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026edd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_camera)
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
            replay_apply_camera(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EnableReplayCameras called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_enable_replay_cameras(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ee68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_enable_replay_cameras)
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
            replay_enable_replay_cameras(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EnableInstantReplayCameras called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_enable_instant_replay_cameras(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ef30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_enable_instant_replay_cameras)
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
            replay_enable_instant_replay_cameras(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026efb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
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
            replay_ctor(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f088;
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
            replay_dtor(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init)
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
            replay_init(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f228;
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
            replay_reset(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_FreeBuffers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_buffers(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_buffers)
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
            replay_free_buffers(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f4a8;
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
        let r: R<u32> = {
            let a = x0;
            replay_update(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_AdvanceFromState10 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_advance_from_state10(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f7b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_advance_from_state10)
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
            replay_advance_from_state10(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SaveResumeSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_save_resume_snapshot(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f7f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_save_resume_snapshot)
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
            replay_save_resume_snapshot(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SetControllerIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_controller_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_controller_index)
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
        replay_set_controller_index(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_BeginPlayback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_begin_playback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f8a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_begin_playback)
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
            replay_begin_playback(c, a, b, d, e).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_HandleInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_handle_input(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026fb88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_handle_input)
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
            replay_handle_input(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_ProcessCommand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_command(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026fe50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_command)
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
            replay_process_command(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_AllocBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_buffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_buffer)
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
            replay_stream_alloc_buffer(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_Decompress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_decompress(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026eab8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_decompress)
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
            replay_stream_decompress(c, a, b, d)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SnapshotEmptyHookA called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snapshot_empty_hook_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ed88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snapshot_empty_hook_a)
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
        snapshot_empty_hook_a();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SnapshotEmptyHookB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snapshot_empty_hook_b(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ed90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snapshot_empty_hook_b)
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
        replay_snapshot_empty_hook_b();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EmptyResetHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_empty_reset_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_empty_reset_hook)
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
        replay_empty_reset_hook();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_d5e8,
        a_world_state_stream_ctor,
        "WorldStateStream_ctor",
    ),
    (0x0026_e908, a_alloc_buffer, "ReplayStream_AllocBuffer"),
    (0x0026_e950, a_set_buffer, "ReplayStream_SetBuffer"),
    (0x0026_e968, a_free_buffer, "ReplayStream_FreeBuffer"),
    (0x0026_e9b0, a_rewind_read, "ReplayStream_RewindRead"),
    (0x0026_ea20, a_read, "ReplayStream_Read"),
    (0x0026_ea68, a_peek_int, "ReplayStream_PeekInt"),
    (0x0026_eb48, a_read_object_ref, "ReplayStream_ReadObjectRef"),
    (
        0x0026_ecd8,
        a_write_object_ref,
        "ReplayStream_WriteObjectRef",
    ),
    (0x0026_ed28, a_write_node_ref, "ReplayStream_WriteNodeRef"),
    (
        0x0026_ed88,
        a_snapshot_empty_hook_a,
        "Replay_SnapshotEmptyHookA",
    ),
    (0x0026_ed98, a_next_camera, "Replay_NextCamera"),
    (0x0026_edd8, a_apply_camera, "Replay_ApplyCamera"),
    (
        0x0026_ee68,
        a_enable_replay_cameras,
        "Replay_EnableReplayCameras",
    ),
    (
        0x0026_eea0,
        a_restore_game_cameras,
        "Replay_RestoreGameCameras",
    ),
    (
        0x0026_ef30,
        a_enable_instant_replay_cameras,
        "Replay_EnableInstantReplayCameras",
    ),
    (
        0x0026_ef80,
        a_restore_instant_replay_cameras,
        "Replay_RestoreInstantReplayCameras",
    ),
    (0x0026_f180, a_init, "Replay_Init"),
    (0x0026_f428, a_free_buffers, "Replay_FreeBuffers"),
    (
        0x0026_f7b8,
        a_advance_from_state10,
        "Replay_AdvanceFromState10",
    ),
    (
        0x0026_f7f8,
        a_save_resume_snapshot,
        "Replay_SaveResumeSnapshot",
    ),
    (0x0026_fb88, a_handle_input, "Replay_HandleInput"),
    (0x0026_f4a8, a_update, "Replay_Update"),
    (0x0026_f228, a_reset, "Replay_Reset"),
    (0x0026_efb8, a_ctor, "Replay_ctor"),
    (0x0026_f498, a_empty_reset_hook, "Replay_EmptyResetHook"),
    (0x0026_ec08, a_read_node_ref, "ReplayStream_ReadNodeRef"),
    (
        0x0026_ed90,
        a_snapshot_empty_hook_b,
        "Replay_SnapshotEmptyHookB",
    ),
    (0x0026_f088, a_dtor, "Replay_dtor"),
    (
        0x0026_f898,
        a_set_controller_index,
        "Replay_SetControllerIndex",
    ),
    (0x0026_fe50, a_process_command, "Replay_ProcessCommand"),
    (
        0x0026_fa78,
        a_update_camera_input,
        "Replay_UpdateCameraInput",
    ),
    (0x0026_eab8, a_decompress, "ReplayStream_Decompress"),
    (
        0x0026_f850,
        a_restore_resume_snapshot,
        "Replay_RestoreResumeSnapshot",
    ),
    (0x0026_f8a0, a_begin_playback, "Replay_BeginPlayback"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, elf_image, store32};
    use crate::sections;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::replay::{
        HIGHLIGHTS, Replay, ReplayFrame, ReplayFrameList, ReplayHighlight,
    };

    const THE_WORLD: u32 = 0x004a_47b8;

    /// A rider (`+0xa8`: its camera).
    const RIDER_CAMERA: u32 = 0xa8;

    const SEEDS: u32 = 200;
    /// Gate, call counter, the handle resolver's answer, the id the faked stream read writes,
    /// and where the wrappers store `v0`.
    const GATE: u32 = DATA + 0x7000;
    const MAGIC: u32 = 0x5d00_f7a1;
    const COUNTER: u32 = DATA + 0x7004;
    const ANSWER: u32 = DATA + 0x7008;
    const READ_ID: u32 = DATA + 0x700c;
    const RES: u32 = DATA + 0x7010;
    /// The stream's virtual read target: a fake that writes `READ_ID` into the buffer in `a1`.
    const READER: u32 = 0x0000_4800;
    const SELF: u32 = DATA + 0x100;
    const VTABLE: u32 = DATA + 0x80;
    const TARGET: u32 = DATA + 0x2000;
    const APP: u32 = DATA + 0x3000;
    const GAME: u32 = DATA + 0x3100;
    const LIST: u32 = DATA + 0x3200;
    const RIDERS: u32 = DATA + 0x3400;
    const WORLD: u32 = DATA + 0x4000;
    const MGR_CHAIN: u32 = DATA + 0x4800;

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

    /// Half of the seeds: the frame at `at` is a live typed object (its block stale).
    fn maybe_adopt_frame(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 0 {
            adopt_stale::<ReplayFrame>(c, at);
        }
    }

    /// Half of the seeds: the replay at `at` (header, lists, highlights and the 16 frames) is live
    /// typed objects (their blocks stale).
    fn maybe_adopt_replay(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 0 {
            adopt_stale::<Replay>(c, at);
            adopt_stale::<ReplayFrameList>(c, at + FRAME_LIST_AT);
            adopt_stale::<ReplayFrameList>(c, at + FREE_FRAME_LIST_AT);
            for i in 0..HIGHLIGHTS {
                adopt_stale::<ReplayHighlight>(c, highlight_addr(at, i));
            }
            for k in 0..FRAMES {
                adopt_stale::<ReplayFrame>(c, frame_addr(at, k));
            }
        }
    }

    /// Half of the seeds: the view manager at `LIST` is a live typed object (its block stale).
    /// Called after the fixture's last raw write.
    fn maybe_adopt_views(c: &mut Cpu, r: &mut Rng) {
        if r.next_u32() % 2 == 0 {
            adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, LIST);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// The stream read's fake: writes the id of the script into the buffer, then logs as a fake.
    fn miss(c: &mut Cpu, target: u32) {
        if target == READER {
            let buf = c.g[A1][0] as u32;
            let id = c.bus.read32(READ_ID);
            c.bus.write32(buf, id);
        }
        fakes::fake_call(c, target);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.hooks.miss = miss;
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h =
            fakes::mix(((n as u64) << 32) ^ addr as u64 ^ c.g[A0][0] ^ c.g[A1][0].rotate_left(9));
        let v0 = if addr == RESOLVE_HANDLE {
            c.bus.read32(ANSWER)
        } else {
            0x0080_0000 + (h as u32 & 0x3fff0)
        };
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
        (fk_stream_ctor, PV_STREAM_CTOR, REPLAY_STREAM_CTOR, ssx3_ee::s07::OVERRIDE_0026E8E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_world_reset, PV_WORLD_RESET, WORLD_STATE_STREAM_RESET, ssx3_ee::s07::OVERRIDE_0026D628, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_alloc_buffer, PV_ALLOC_BUFFER, REPLAY_STREAM_ALLOC_BUFFER, ssx3_ee::s07::OVERRIDE_0026E908, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_free_buffer, PV_FREE_BUFFER, REPLAY_STREAM_FREE_BUFFER, ssx3_ee::s07::OVERRIDE_0026E968, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_state, PV_SET_STATE, REPLAY_SET_STATE, ssx3_ee::s07::OVERRIDE_0026F4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_reset, PV_RESET, REPLAY_RESET, ssx3_ee::s07::OVERRIDE_0026F228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_clear, PV_LIST_CLEAR, SNAPSHOT_LIST_CLEAR, ssx3_ee::s07::OVERRIDE_0026E5C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_apply_camera, PV_APPLY_CAMERA, REPLAY_APPLY_CAMERA, ssx3_ee::s07::OVERRIDE_0026EDD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_new, PV_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_copy, PV_COPY, REPLAY_STREAM_WRITE, ssx3_ee::s14::OVERRIDE_003E6574, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_resolve, PV_RESOLVE, RESOLVE_HANDLE, ssx3_ee::s11::OVERRIDE_003512C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mask1, PV_MASK1, CAMERA_TRIGGER_MAN_UPDATE_MASK1, ssx3_ee::s02::OVERRIDE_0016D1D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_in_game, PV_IN_GAME, CAMERA_TRIGGER_MAN_SET_IN_GAME_TRIGGERS, ssx3_ee::s02::OVERRIDE_0016D1B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_begin_script, PV_BEGIN_SCRIPT, CAMERA_BEGIN_SCRIPT, ssx3_ee::s01::OVERRIDE_00161FA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_owner, PV_SET_OWNER, CAMERA_SET_OWNER, ssx3_ee::s01::OVERRIDE_00161F50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_input, PV_INPUT, RIDER_SET_INPUT_ENABLED, ssx3_ee::s01::OVERRIDE_0015DFD8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// A stream vtable at `VTABLE`: the read (`+0x10`) and the write (`+0x8`) slots with a random
    /// delta; the read points at `READER`, the write at the generic fake.
    fn vtable(c: &mut Cpu, r: &mut Rng, stream: u32) {
        put32(c, stream, VTABLE);
        let d1 = (r.next_u32() as i16 as i32 & !3) as u32;
        let d2 = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VTABLE + 8, d1 as u16);
        put32(c, VTABLE + 0xc, fakes::FAKE);
        c.bus.write16(VTABLE + 0x10, d2 as u16);
        put32(c, VTABLE + 0x14, READER);
    }

    /// `SSXApp` -> game -> rider list of `count` (maybe 0 or -1) riders, each with a camera;
    /// the instance manager.
    fn world(c: &mut Cpu, r: &mut Rng, count: u32) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_RIDERS, LIST);
        put32(c, GAME + GAME_INSTANCES, MGR_CHAIN);
        put32(c, LIST + RIDERS_COUNT, count);
        for i in 0..4 {
            let rider = RIDERS + 0x100 * i;
            put32(c, LIST + RIDERS_ARRAY + 4 * i, rider);
            let cam = r.next_u32();
            put32(c, rider + RIDER_CAMERA, cam);
        }
    }

    /// Several streams, their buffers set or not.
    #[test]
    fn world_state_stream_ctor_boundary() {
        store_v0!(t, a_world_state_stream_ctor);
        run(t, 0x0026_d5e8, 40, &|c, r, _| {
            arm(c);
            put32(c, SELF, r.next_u32());
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_stream_alloc_buffer_boundary() {
        run(a_alloc_buffer, 0x0026_e908, SEEDS, &|c, r, _| {
            arm(c);
            for w in 0..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let size = r.next_u32();
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF, size]);
        });
    }

    #[test]
    fn replay_stream_set_buffer_boundary() {
        store_v0!(t, a_set_buffer);
        run(t, 0x0026_e950, SEEDS, &|c, r, _| {
            for w in 0..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let (x, y) = (r.next_u32() & !3, r.next_u32());
            let buf = pick(r, &[DATA + 0x1000, 0, x]);
            let len = pick(r, &[0, 0x14000, 0xffff_fff0, y]);
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF, buf, len]);
        });
    }

    /// A buffer (freed, then cleared) and none (cleared only).
    #[test]
    fn replay_stream_free_buffer_boundary() {
        run(a_free_buffer, 0x0026_e968, SEEDS, &|c, r, _| {
            arm(c);
            for w in 0..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let buf = pick(r, &[0, DATA + 0x1000, 0xffff_0000]);
            put32(c, SELF + RS_BEGIN, buf);
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_stream_rewind_read_boundary() {
        store_v0!(t, a_rewind_read);
        run(t, 0x0026_e9b0, SEEDS, &|c, r, _| {
            for w in 0..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_stream_read_boundary() {
        store_v0!(t, a_read);
        run(t, 0x0026_ea20, SEEDS, &|c, r, _| {
            arm(c);
            for w in 0..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let (x, y) = (r.next_u32(), r.next_u32());
            let cursor = pick(r, &[DATA + 0x1000, 0, 0xffff_fff0, x]);
            put32(c, SELF + RS_CURSOR, cursor);
            let n = pick(r, &[0, 4, 8, 0x100, y]);
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF, TARGET, n]);
        });
    }

    /// Header ids positive and negative (the sign extension of the 16-bit load); the cursor is
    /// put back.
    #[test]
    fn replay_stream_peek_int_boundary() {
        store_v0!(t, a_peek_int);
        run(t, 0x0026_ea68, SEEDS, &|c, r, _| {
            vtable(c, r, SELF);
            for w in 1..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let x = r.next_u32();
            let id = pick(r, &[0, 1, 0x7fff, 0x8000, 0xffff, 0x1234_8765, x]);
            put32(c, READ_ID, id);
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// Branches: id -1 (none); the instance manager resolves it; no row for `id & 0xff`; the
    /// column entry's high bits zero (none) or not (`(entry >> 8) << 2`).
    #[test]
    fn replay_stream_read_object_ref_boundary() {
        store_v0!(t, a_read_object_ref);
        run(t, 0x0026_eb48, 400, &|c, r, seed| {
            arm(c);
            vtable(c, r, SELF);
            world(c, r, 0);
            put32(c, THE_WORLD, WORLD);
            sections::install(c, r, seed, WORLD, |r, _, _| {
                let x = r.next_u32() | 4;
                pick(r, &[4, 0x03ff_fffc, x])
            });
            let id = if r.next_u32() % 5 == 0 {
                0xffff_ffff
            } else {
                sections::handle(seed)
            };
            put32(c, READ_ID, id);
            let answer = pick(r, &[0, 0, 0x0080_1230]);
            put32(c, ANSWER, answer);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_stream_write_object_ref_boundary() {
        run(a_write_object_ref, 0x0026_ecd8, SEEDS, &|c, r, _| {
            vtable(c, r, SELF);
            let obj = pick(r, &[0, TARGET]);
            put32(c, TARGET + OBJ_ID, r.next_u32());
            args(c, &[SELF, obj]);
        });
    }

    /// A node with no object, and with one.
    #[test]
    fn replay_stream_write_node_ref_boundary() {
        run(a_write_node_ref, 0x0026_ed28, SEEDS, &|c, r, _| {
            vtable(c, r, SELF);
            let obj = pick(r, &[0, TARGET]);
            put32(c, TARGET + 0x400 + NODE_OBJECT, obj);
            put32(c, TARGET + OBJ_ID, r.next_u32());
            put32(c, TARGET + OBJ_TYPE, r.next_u32());
            args(c, &[SELF, TARGET + 0x400]);
        });
    }

    #[test]
    fn snapshot_empty_hook_a_boundary() {
        run(a_snapshot_empty_hook_a, 0x0026_ed88, 20, &|_, _, _| {});
    }

    /// Camera indices across the wrap (8 -> 0), a negative one and the extremes.
    #[test]
    fn replay_next_camera_boundary() {
        run(a_next_camera, 0x0026_ed98, SEEDS, &|c, r, _| {
            arm(c);
            let i = pick(r, &[0, 1, 7, 8, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000, 100]);
            put32(c, SELF + R_CAMERA, i);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// No, one, several and a negative number of riders; every camera index of the table.
    /// The cameras are live and their blocks name other controllers (the generated body gets them
    /// written back).
    #[test]
    fn replay_apply_camera_boundary() {
        run(a_apply_camera, 0x0026_edd8, SEEDS, &|c, r, _| {
            elf_image(c);
            arm(c);
            let n = pick(r, &[0, 1, 3, 4, 0xffff_ffff]);
            world(c, r, n);
            for i in 0..4 {
                c.object::<GameCamera>(RIDERS + 0x100 * i);
            }
            for i in 0..4 {
                put32(c, RIDERS + 0x100 * i + RIDER_CAMERA, r.next_u32());
            }
            let i = r.next_u32() % 9;
            put32(c, SELF + R_CAMERA, i);
            maybe_adopt_replay(c, r, SELF);
            maybe_adopt_views(c, r);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_enable_replay_cameras_boundary() {
        run(a_enable_replay_cameras, 0x0026_ee68, 40, &|c, _, _| {
            arm(c);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_restore_game_cameras_boundary() {
        run(a_restore_game_cameras, 0x0026_eea0, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1, 3, 4, 0xffff_ffff]);
            world(c, r, n);
            put32(c, SELF + R_CAMERA, r.next_u32());
            maybe_adopt_replay(c, r, SELF);
            maybe_adopt_views(c, r);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_enable_instant_replay_cameras_boundary() {
        run(
            a_enable_instant_replay_cameras,
            0x0026_ef30,
            SEEDS,
            &|c, r, _| {
                arm(c);
                let i = pick(r, &[0, 1, 7, 8, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000, 100]);
                put32(c, SELF + R_INSTANT_CAMERA, i);
                maybe_adopt_replay(c, r, SELF);
                args(c, &[SELF]);
            },
        );
    }

    #[test]
    fn replay_restore_instant_replay_cameras_boundary() {
        run(
            a_restore_instant_replay_cameras,
            0x0026_ef80,
            40,
            &|c, r, _| {
                arm(c);
                world(c, r, 2);
                maybe_adopt_views(c, r);
                args(c, &[]);
            },
        );
    }

    /// The fixed number of streams (ten): the loop runs ten times, then the reset.
    #[test]
    fn replay_init_boundary() {
        run(a_init, 0x0026_f180, 40, &|c, r, _| {
            arm(c);
            for w in 0..8 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// No, one, several, a negative count of streams.
    #[test]
    fn replay_free_buffers_boundary() {
        run(a_free_buffers, 0x0026_f428, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1, 3, 10, 0xffff_ffff]);
            put32(c, SELF + R_STREAM_COUNT, n);
            put32(c, SELF + R_STREAM_SIZE, r.next_u32());
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// States 10 (moves on), 14 and 15 (ignored by the old body, no effect either way), others.
    #[test]
    fn replay_advance_from_state10_boundary() {
        run(a_advance_from_state10, 0x0026_f7b8, SEEDS, &|c, r, _| {
            arm(c);
            let x = r.next_u32();
            let s = pick(r, &[10, 10, 11, 14, 15, 0, 13, 16, 0xffff_ffff, x]);
            put32(c, SELF + R_STATE, s);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    // =============================================================================================
    // List `list-n6-replay-frameptr-2`: the replay manager.
    //
    // A second gate (`GATE2`, `arm2`) with its own fakes: every callee of these functions answers
    // from the call index and its target alone (not from stack addresses), `Replay_SetState`
    // stores the state, `InputBinding_EvalBool` answers from `BIND_MASK`, `InputBinding_EvalFloat`
    // from `AXIS_BITS`, `Replay_FindSnapshot` answers `SNAP_C` and the memory copy really copies.
    // Jump tables the old bodies read (0x481750, 0x481790) come from `elf_image`.
    // =============================================================================================

    const GATE2: u32 = DATA + 0x7020;
    const MAGIC2: u32 = 0x5d00_f7a2;
    const COUNTER2: u32 = DATA + 0x7024;
    /// Bit `id - 0x60` is the answer of `InputBinding_EvalBool(_, id)`.
    const BIND_MASK: u32 = DATA + 0x7028;
    /// The bits `InputBinding_EvalFloat(_, 0x30 + n)` leaves in `f0` (four words).
    const AXIS_BITS: u32 = DATA + 0x7030;
    /// The record the faked stream read writes after the id.
    const READ_TYPE: u32 = DATA + 0x7040;
    const SNAP_A: u32 = DATA + 0x5000;
    const SNAP_B: u32 = DATA + 0x5100;
    const SNAP_C: u32 = DATA + 0x5200;
    const CHASE: u32 = DATA + 0x5300;
    const CHASE_VT: u32 = DATA + 0x5400;
    const SPEED_VT: u32 = DATA + 0x5500;
    const SPEED_OBJ: u32 = DATA + 0x5600;
    const HOLDER: u32 = DATA + 0x5700;
    const FRAME_VT: u32 = DATA + 0x5800;
    const INPUT_OBJ: u32 = DATA + 0x5900;
    const PP: u32 = DATA + 0x5a00;
    const BLOCKS: u32 = DATA + 0x5b00;
    const SRC: u32 = DATA + 0x5c00;
    const AI_OBJ: u32 = DATA + 0x5d00;
    const NODES: u32 = DATA + 0x6000;

    fn answer2(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER2);
        // The old body's stats clear is not counted: the typed side clears them itself.
        if addr != EA_MEM_SET {
            c.bus.write32(COUNTER2, n + 1);
        }
        let (a0, a1, a2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ a0 as u64);
        let mut v0 = 0x0080_0000 + (h as u32 & 0x3fff0);
        c.f[0] = h as u32;
        match addr {
            INPUT_EVAL_BOOL => {
                v0 = (c.bus.read32(BIND_MASK) >> (a1.wrapping_sub(0x60) & 31)) & 1;
            }
            INPUT_EVAL_FLOAT => {
                c.f[0] = c.bus.read32(AXIS_BITS + 4 * (a1.wrapping_sub(0x30) & 3));
            }
            REPLAY_SET_STATE => store32(c, a0, a1),
            // The old body's clear of a highlight's stats (the typed side clears them itself).
            EA_MEM_SET => {
                if a2 <= 0x100 {
                    for i in 0..a2 {
                        c.bus.write8(a0 + i, a1 as u8);
                    }
                }
            }
            REPLAY_FIND_SNAPSHOT => v0 = SNAP_C,
            REPLAY_STREAM_WRITE => {
                if a2 <= 16 {
                    for i in 0..a2 {
                        let b = c.bus.read8(a1 + i);
                        c.bus.write8(a0 + i, b);
                    }
                }
            }
            _ => {}
        }
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate2_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE2) != MAGIC2 {
                        return fall_back(c);
                    }
                    answer2(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm2(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE2, MAGIC2);
            }
        };
    }

    gate2_fakes! {
        (fk2_world_state_stream_ctor, PV2_WORLD_STATE_STREAM_CTOR, WORLD_STATE_STREAM_CTOR, ssx3_ee::s07::OVERRIDE_0026D5E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_snapshot_list_ctor, PV2_SNAPSHOT_LIST_CTOR, SNAPSHOT_LIST_CTOR, ssx3_ee::s07::OVERRIDE_0026E5A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_snapshot_list_push_back, PV2_SNAPSHOT_LIST_PUSH_BACK, SNAPSHOT_LIST_PUSH_BACK, ssx3_ee::s07::OVERRIDE_0026E5D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_snapshot_list_clear, PV2_SNAPSHOT_LIST_CLEAR, SNAPSHOT_LIST_CLEAR, ssx3_ee::s07::OVERRIDE_0026E5C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_highlight_slot_init, PV2_HIGHLIGHT_SLOT_INIT, HIGHLIGHT_SLOT_INIT, ssx3_ee::s07::OVERRIDE_00272288, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_empty_reset_hook, PV2_REPLAY_EMPTY_RESET_HOOK, REPLAY_EMPTY_RESET_HOOK, ssx3_ee::s07::OVERRIDE_0026F498, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_set_state, PV2_REPLAY_SET_STATE, REPLAY_SET_STATE, ssx3_ee::s07::OVERRIDE_0026F4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_end_playback, PV2_REPLAY_END_PLAYBACK, REPLAY_END_PLAYBACK, ssx3_ee::s07::OVERRIDE_0026F980, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_free_buffers, PV2_REPLAY_FREE_BUFFERS, REPLAY_FREE_BUFFERS, ssx3_ee::s07::OVERRIDE_0026F428, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_save_resume_snapshot, PV2_REPLAY_SAVE_RESUME_SNAPSHOT, REPLAY_SAVE_RESUME_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026F7F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_begin_playback, PV2_REPLAY_BEGIN_PLAYBACK, REPLAY_BEGIN_PLAYBACK, ssx3_ee::s07::OVERRIDE_0026F8A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_handle_input, PV2_REPLAY_HANDLE_INPUT, REPLAY_HANDLE_INPUT, ssx3_ee::s07::OVERRIDE_0026FB88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_process_command, PV2_REPLAY_PROCESS_COMMAND, REPLAY_PROCESS_COMMAND, ssx3_ee::s07::OVERRIDE_0026FE50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_next_camera, PV2_REPLAY_NEXT_CAMERA, REPLAY_NEXT_CAMERA, ssx3_ee::s07::OVERRIDE_0026ED98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_enable_replay_cameras, PV2_REPLAY_ENABLE_REPLAY_CAMERAS, REPLAY_ENABLE_REPLAY_CAMERAS, ssx3_ee::s07::OVERRIDE_0026EE68, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_enable_instant_replay_cameras, PV2_REPLAY_ENABLE_INSTANT_REPLAY_CAMERAS, REPLAY_ENABLE_INSTANT_REPLAY_CAMERAS, ssx3_ee::s07::OVERRIDE_0026EF30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_record_snapshot, PV2_REPLAY_RECORD_SNAPSHOT, REPLAY_RECORD_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026D760, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_add_snapshot, PV2_REPLAY_ADD_SNAPSHOT, REPLAY_ADD_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026D740, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_restore_snapshot, PV2_REPLAY_RESTORE_SNAPSHOT, REPLAY_RESTORE_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026DB88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_free_snapshot, PV2_REPLAY_FREE_SNAPSHOT, REPLAY_FREE_SNAPSHOT, ssx3_ee::s07::OVERRIDE_00270238, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_prune_snapshots, PV2_REPLAY_PRUNE_SNAPSHOTS, REPLAY_PRUNE_SNAPSHOTS, ssx3_ee::s07::OVERRIDE_00270538, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_cancel_instant_replay, PV2_REPLAY_CANCEL_INSTANT_REPLAY, REPLAY_CANCEL_INSTANT_REPLAY, ssx3_ee::s07::OVERRIDE_00270628, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_end_instant_replay, PV2_REPLAY_END_INSTANT_REPLAY, REPLAY_END_INSTANT_REPLAY, ssx3_ee::s07::OVERRIDE_00270670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_clear_all_highlights, PV2_REPLAY_CLEAR_ALL_HIGHLIGHTS, REPLAY_CLEAR_ALL_HIGHLIGHTS, ssx3_ee::s07::OVERRIDE_00270E18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_seek_to_snapshot, PV2_REPLAY_SEEK_TO_SNAPSHOT, REPLAY_SEEK_TO_SNAPSHOT, ssx3_ee::s07::OVERRIDE_002702F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_seek_to_end, PV2_REPLAY_SEEK_TO_END, REPLAY_SEEK_TO_END, ssx3_ee::s07::OVERRIDE_00270378, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_step_frame, PV2_REPLAY_STEP_FRAME, REPLAY_STEP_FRAME, ssx3_ee::s07::OVERRIDE_002703F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_find_snapshot, PV2_REPLAY_FIND_SNAPSHOT, REPLAY_FIND_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026E448, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_seek_next_snapshot, PV2_REPLAY_SEEK_NEXT_SNAPSHOT, REPLAY_SEEK_NEXT_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026E528, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_seek_prev_snapshot, PV2_REPLAY_SEEK_PREV_SNAPSHOT, REPLAY_SEEK_PREV_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026E568, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_cache_reset, PV2_REPLAY_CACHE_RESET, REPLAY_CACHE_RESET, ssx3_ee::s07::OVERRIDE_0026D168, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_stream_rewind_read, PV2_REPLAY_STREAM_REWIND_READ, REPLAY_STREAM_REWIND_READ, ssx3_ee::s07::OVERRIDE_0026E9B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_huff_decode, PV2_HUFF_DECODE, HUFF_DECODE, ssx3_ee::s09::OVERRIDE_002C85A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_ea_mem_set, PV2_EA_MEM_SET, EA_MEM_SET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_replay_stream_write, PV2_REPLAY_STREAM_WRITE, REPLAY_STREAM_WRITE, ssx3_ee::s14::OVERRIDE_003E6574, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_operator_delete, PV2_OPERATOR_DELETE, OPERATOR_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_input_eval_bool, PV2_INPUT_EVAL_BOOL, INPUT_EVAL_BOOL, ssx3_ee::s10::OVERRIDE_00320C48, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_input_eval_float, PV2_INPUT_EVAL_FLOAT, INPUT_EVAL_FLOAT, ssx3_ee::s10::OVERRIDE_00320BF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_game_end_replay_playback, PV2_GAME_END_REPLAY_PLAYBACK, GAME_END_REPLAY_PLAYBACK, ssx3_ee::s06::OVERRIDE_002305C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_game_views_update, PV2_GAME_VIEWS_UPDATE, GAME_VIEWS_UPDATE, ssx3_ee::s05::OVERRIDE_0022E840, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_chase_clear_override, PV2_CHASE_CLEAR_OVERRIDE, CHASE_CLEAR_OVERRIDE, ssx3_ee::s01::OVERRIDE_001620D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_audio_get_instance, PV2_AUDIO_GET_INSTANCE, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_audio_on_replay_begin, PV2_AUDIO_ON_REPLAY_BEGIN, AUDIO_ON_REPLAY_BEGIN, ssx3_ee::s07::OVERRIDE_0028F200, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The stream read's fake writes the id and (for an 8 byte record) the type words.
    fn miss2(c: &mut Cpu, target: u32) {
        if target == READER {
            let (buf, n) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let id = c.bus.read32(READ_ID);
            c.bus.write32(buf, id);
            if n >= 8 {
                let kind = c.bus.read32(READ_TYPE);
                c.bus.write32(buf + 4, kind);
            }
        }
        fakes::fake_call(c, target);
    }

    fn run2(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run2_mapped(typed, entry, seeds, fakes::kernel_map, fix);
    }

    /// `Replay_Reset`: the old body's `EA_MemSet` of the highlight stats is a typed clear in the
    /// typed side.
    fn reset_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == EA_MEM_SET {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn run2_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.hooks.miss = miss2;
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// The speed controllers (the game's holder entry or the default one at `gp + 0x2968`) with a
    /// vtable whose set slot (`+0x10`) calls the generic fake through a random delta.
    fn controllers(c: &mut Cpu, r: &mut Rng) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(SPEED_VT + 0x10, delta as u16);
        put32(c, SPEED_VT + 0x14, fakes::FAKE);
        put32(c, SPEED_OBJ, SPEED_VT);
        put32(c, SPEED_CONTROLLER_DEFAULT, SPEED_VT);
        put32(c, GAME + GAME_SPEED_HOLDER, HOLDER);
        let held = pick(r, &[0, SPEED_OBJ, SPEED_OBJ]);
        put32(c, HOLDER + SPEED_HOLDER_CONTROLLER, held);
    }

    /// The input of each player: one object, or none for some players.
    fn inputs(c: &mut Cpu, r: &mut Rng) {
        for i in 0..4 {
            let input = pick(r, &[INPUT_OBJ, INPUT_OBJ, INPUT_OBJ, 0]);
            put32(c, APP + APP_INPUTS + 4 * i, input);
        }
    }

    /// The first rider's camera controller: a vtable whose `snapCurrent` slot (`+0x20`) calls the
    /// generic fake.
    fn chase(c: &mut Cpu, r: &mut Rng) {
        put32(c, RIDERS + RIDER_CAMERA, CHASE);
        put32(c, CHASE + CHASE_VTABLE, CHASE_VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(CHASE_VT + 0x20, delta as u16);
        put32(c, CHASE_VT + 0x24, fakes::FAKE);
    }

    #[test]
    fn replay_save_resume_snapshot_boundary() {
        run2(a_save_resume_snapshot, 0x0026_f7f8, SEEDS, &|c, r, _| {
            arm2(c);
            let x = r.next_u32();
            let held = pick(r, &[0, 0, x]);
            put32(c, SELF + R_SAVE_FRAME, held);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// Branches: a pending command; locked by auto / instant replay; each binding alone (0x6a,
    /// 0x6b held with delay left or run out and the toggle either way, 0x67, 0x66 with and without
    /// `canExit`, 0x68 / 0x69 at the end or not, 0x6c) in and out of state 3; none; random masks;
    /// the held speed controller or the default one.
    #[test]
    fn replay_handle_input_boundary() {
        store_v0!(t, a_handle_input);
        run2(t, 0x0026_fb88, 600, &|c, r, _| {
            arm2(c);
            world(c, r, 0);
            controllers(c, r);
            inputs(c, r);
            let x = r.next_u32();
            let state = pick(r, &[3, 3, 3, 3, 0, 1, 2, 5, 10, x]);
            put32(c, SELF + R_STATE, state);
            let cmd = pick(r, &[0, 0, 0, 0, 7, 3]);
            put32(c, SELF + R_CMD, cmd);
            let pad = r.next_u32() % 4;
            put32(c, SELF + R_PAD_NUM, pad);
            let auto = pick(r, &[0, 0, 0, 0, 0, 1]);
            put32(c, SELF + R_AUTO_REPLAY, auto);
            let instant = pick(r, &[0, 0, 0, 0, 0, 1]);
            put32(c, SELF + R_INSTANT_REPLAY, instant);
            let tick = pick(r, &[0, 5, x]);
            let end = if r.next_u32() % 2 == 0 {
                tick
            } else {
                pick(r, &[0, 5, 9])
            };
            put32(c, SELF + R_PLAYBACK_TICK, tick);
            put32(c, SELF + R_END_RECORD_TICK, end);
            let delay = pick(r, &[0, 1, 5, 10, 0xffff_fffd]);
            put32(c, SELF + R_SKIP_FRAME_TICKS, delay);
            let toggle = pick(r, &[0, 1]);
            put32(c, SELF + R_SKIP_FRAME, toggle);
            let bit = r.next_u32() % 9;
            let mask = match bit {
                0..=6 => 1 << (0x66 - 0x60 + bit),
                7 => 0,
                _ => r.next_u32(),
            };
            put32(c, BIND_MASK, mask);
            let can_exit = pick(r, &[0, 1]);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF, can_exit]);
        });
    }

    /// At 120 Hz the hold logic runs every other tick: eight ticks leave the hold state (delay
    /// run out, toggle, the queued step) as four at 60 Hz.
    #[test]
    fn replay_handle_input_rate_120() {
        let held = |hz: u32, ticks: u32| -> (u32, u32, u32) {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 7, 0x5d00_0000 ^ 0x26fb88, 0);
            c.hooks.miss = miss2;
            arm2(&mut c);
            world(&mut c, &mut r, 0);
            controllers(&mut c, &mut r);
            inputs(&mut c, &mut r);
            tick::set_for_test(&mut c, hz);
            for (off, v) in [
                (R_STATE, 3),
                (R_CMD, 0),
                (R_PAD_NUM, 0),
                (R_AUTO_REPLAY, 0),
                (R_INSTANT_REPLAY, 0),
                (R_PLAYBACK_TICK, 1),
                (R_END_RECORD_TICK, 2),
                (R_SKIP_FRAME_TICKS, 3),
                (R_SKIP_FRAME, 0),
            ] {
                put32(&mut c, SELF + off, v);
            }
            put32(&mut c, BIND_MASK, 1 << (0x6b - 0x60));
            for _ in 0..ticks {
                replay_handle_input(&mut c, SELF, 0).unwrap();
            }
            (
                c.bus.read32(SELF + R_SKIP_FRAME_TICKS),
                c.bus.read32(SELF + R_SKIP_FRAME),
                c.bus.read32(SELF + R_CMD),
            )
        };
        let at_60 = held(60, 4);
        assert_eq!(at_60.2, CMD_STEP);
        assert_eq!(held(120, 8), at_60);
    }

    /// Every state (idle 14 / 15, recording, instant replay, playback, the transitions, the
    /// others) with a pending unpause (7), error counts, an ended / loaded / starting recording,
    /// ticks at and off the 60 boundary and the save interval, the skip binding held or not, the
    /// player's input missing or not.
    #[test]
    fn replay_update_boundary() {
        run2(a_update, 0x0026_f4a8, 800, &|c, r, _| {
            elf_image(c);
            arm2(c);
            world(c, r, 0);
            inputs(c, r);
            let x = r.next_u32();
            let state = pick(
                r,
                &[
                    0,
                    0,
                    1,
                    2,
                    2,
                    2,
                    3,
                    3,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    12,
                    13,
                    14,
                    15,
                    0xffff_ffff,
                    16,
                    x,
                ],
            );
            put32(c, SELF + R_STATE, state);
            let errors = pick(r, &[0, 1, 5, 0xffff_ffff]);
            put32(c, SELF + R_SHOW_ERROR, errors);
            let cmd = pick(r, &[0, 0, 7, 7, 1, 5]);
            put32(c, SELF + R_CMD, cmd);
            let end = pick(r, &[0, 0, 1]);
            put32(c, SELF + R_END_REPLAY, end);
            let loaded = pick(r, &[0, 1]);
            put32(c, SELF + R_LOADED, loaded);
            let start = pick(r, &[0, 0, 1]);
            put32(c, SELF + R_START_INSTANT, start);
            put32(c, SELF + R_INSTANT_FRAME, x ^ 0x1234);
            let error = pick(r, &[0, 0, 1]);
            put32(c, SELF + R_REPLAY_ERROR, error);
            let record = pick(
                r,
                &[0, 1, 59, 60, 61, 120, 180, 0xffff_ffc4, 0x8000_0000, x],
            );
            put32(c, SELF + R_RECORD_TICK, record);
            put32(c, SELF + R_END_RECORD_TICK, x.rotate_left(7));
            let every = pick(r, &[0, 1, 3, 60, 120, 0xffff_ffff, 7, x]);
            put32(c, SELF + R_SAVE_FRAME_TICKS, every);
            let last = record.wrapping_sub(1);
            let cursor = pick(r, &[last, last.wrapping_sub(1), last.wrapping_sub(5), 0, x]);
            put32(c, SELF + R_PLAYBACK_TICK, cursor);
            let pad = r.next_u32() % 4;
            put32(c, SELF + R_PAD_NUM, pad);
            let mask = pick(r, &[0, 1 << (0x6b - 0x60), 1 << (0x6b - 0x60), x]);
            put32(c, BIND_MASK, mask);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// Commands 0 (none) to 9 and out of range; the playback frame with and without a next one;
    /// the found frame at the playback tick or not, its next frame at it or not; both in and out
    /// of playback input.
    #[test]
    fn replay_process_command_boundary() {
        run2(a_process_command, 0x0026_fe50, 800, &|c, r, _| {
            elf_image(c);
            arm2(c);
            world(c, r, 0);
            chase(c, r);
            let cmd = pick(r, &[0, 1, 2, 3, 3, 3, 4, 4, 5, 6, 6, 7, 8, 9, 0xffff_ffff]);
            put32(c, SELF + R_CMD, cmd);
            let state = pick(r, &[3, 3, 1, 0, 5]);
            put32(c, SELF + R_STATE, state);
            let x = r.next_u32();
            let tick = pick(r, &[0, 0, 10, x]);
            put32(c, SELF + R_PLAYBACK_TICK, tick);
            put32(c, SELF + R_PLAYBACK_FRAME, SNAP_A);
            let next = pick(r, &[0, SNAP_B]);
            put32(c, SNAP_A + FRAME_NEXT, next);
            let start = pick(r, &[tick, tick ^ 1]);
            put32(c, SNAP_C + FRAME_START_TICK, start);
            let next = pick(r, &[0, SNAP_B]);
            put32(c, SNAP_C + FRAME_NEXT, next);
            let start = pick(r, &[tick, tick.wrapping_add(5)]);
            put32(c, SNAP_B + FRAME_START_TICK, start);
            for at in [SNAP_A, SNAP_B, SNAP_C] {
                maybe_adopt_frame(c, r, at);
            }
            maybe_adopt_replay(c, r, SELF);
            maybe_adopt_views(c, r);
            args(c, &[SELF]);
        });
    }

    /// In and out of playback input; the binding pressed or not; the camera table entry the manual
    /// chase camera (11) or not; each axis alone non-zero, all zero (+0 and -0), NaN.
    #[test]
    fn replay_update_camera_input_boundary() {
        run2(a_update_camera_input, 0x0026_fa78, 600, &|c, r, _| {
            arm2(c);
            world(c, r, 0);
            inputs(c, r);
            let state = pick(r, &[3, 3, 3, 3, 0, 1]);
            put32(c, SELF + R_STATE, state);
            let pad = r.next_u32() % 4;
            put32(c, SELF + R_PAD_NUM, pad);
            let x = r.next_u32();
            let mask = pick(r, &[0, 1 << (0x6c - 0x60), x]);
            put32(c, BIND_MASK, mask);
            for i in 0..9 {
                let algo = pick(r, &[11, 11, 2, 0]);
                put32(c, REPLAY_CAMERAS + 4 * i, algo);
            }
            put32(c, SELF + R_CAMERA, r.next_u32() % 9);
            for i in 0..4 {
                let bits = pick(r, &[0, 0, 0, 0x8000_0000, 0x3f80_0000, 0x7fc0_0000, x]);
                put32(c, AXIS_BITS + 4 * i, bits);
            }
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// Idle states (14, 15) and others; no caches, one or both; no, one, several and a
    /// negative number of frames; the AI's player count 1 or not.
    #[test]
    fn replay_reset_boundary() {
        run2_mapped(a_reset, 0x0026_f228, SEEDS, reset_map, &|c, r, _| {
            arm2(c);
            world(c, r, 0);
            put32(c, GAME + GAME_AI, AI_OBJ);
            let players = pick(r, &[1, 1, 2, 0]);
            put32(c, AI_OBJ + AI_PLAYERS_ALLOCATED, players);
            for w in 0..0x1a0 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let state = pick(r, &[14, 15, 0, 10, 3, 13, 0xffff_ffff]);
            put32(c, SELF + R_STATE, state);
            let frames = pick(r, &[0, 1, 3, 10, 0xffff_ffff]);
            put32(c, SELF + R_STREAM_COUNT, frames);
            for i in 0..2 {
                let cache = pick(r, &[0, DATA + 0x5e00]);
                put32(c, SELF + R_INPUT_CACHE + 4 * i, cache);
            }
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_ctor_boundary() {
        store_v0!(t, a_ctor);
        run2(t, 0x0026_efb8, 40, &|c, r, _| {
            arm2(c);
            for w in 0..0x1a0 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            args(c, &[SELF]);
        });
    }

    #[test]
    fn replay_empty_reset_hook_boundary() {
        run2(a_empty_reset_hook, 0x0026_f498, 20, &|_, _, _| {});
    }

    #[test]
    fn replay_snapshot_empty_hook_b_boundary() {
        run2(a_snapshot_empty_hook_b, 0x0026_ed90, 20, &|_, _, _| {});
    }

    /// An id of -1 (no node), a row that is missing, a column entry with no node (the old body
    /// then stores through address 0) and with one; random owners, flags and record types.
    #[test]
    fn replay_stream_read_node_ref_boundary() {
        store_v0!(t, a_read_node_ref);
        run2(t, 0x0026_ec08, 400, &|c, r, seed| {
            vtable(c, r, SELF);
            put32(c, THE_WORLD, WORLD);
            for word in 0..0x40 {
                put32(c, NODES + 4 * word, r.next_u32());
            }
            sections::install(c, r, seed, WORLD, |_, section, index| {
                NODES + 0x10 * (4 * section + index)
            });
            put32(c, 8, r.next_u32());
            put32(c, 0xc, r.next_u32());
            let id = if r.next_u32() % 5 == 0 {
                0xffff_ffff
            } else {
                sections::handle(seed)
            };
            put32(c, READ_ID, id);
            let kind = r.next_u32();
            put32(c, READ_TYPE, kind);
            let owner = r.next_u32();
            args(c, &[SELF, owner]);
        });
    }

    /// Replay states stopping the playback (1 to 9, negative) or not (0, 10 and up); all sixteen
    /// frames destroyed last to first through the virtual destructor; `flags` with and without
    /// the delete bit.
    #[test]
    fn replay_dtor_boundary() {
        run2(a_dtor, 0x0026_f088, SEEDS, &|c, r, _| {
            arm2(c);
            for w in 0..0x1a0 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let state = pick(r, &[0, 1, 5, 9, 10, 13, 0xffff_ffff, 0x7fff_ffff]);
            put32(c, SELF + R_STATE, state);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(FRAME_VT + 0x38, delta as u16);
            put32(c, FRAME_VT + 0x3c, fakes::FAKE);
            for i in 0..16 {
                put32(c, SELF + R_STREAMS + R_STREAM_STRIDE * i, FRAME_VT);
            }
            let flags = pick(r, &[0, 1, 2, 3]);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF, flags]);
        });
    }

    #[test]
    fn replay_set_controller_index_boundary() {
        run2(a_set_controller_index, 0x0026_f898, 40, &|c, r, _| {
            for w in 0..0x20 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            let index = r.next_u32();
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF, index]);
        });
    }

    /// The block header copied by the (real) memory copy: random sizes and tags; the decoder's
    /// answer; the packed pointer advanced past the size and the packed bytes.
    #[test]
    fn replay_stream_decompress_boundary() {
        store_v0!(t, a_decompress);
        run2(t, 0x0026_eab8, SEEDS, &|c, r, _| {
            arm2(c);
            for w in 0..6 {
                put32(c, SELF + 4 * w, r.next_u32());
            }
            put32(c, PP, BLOCKS);
            for w in 0..4 {
                put32(c, BLOCKS + 4 * w, r.next_u32());
                put32(c, SRC + 4 * w, r.next_u32());
            }
            maybe_adopt_frame(c, r, SELF);
            args(c, &[SELF, PP, SRC]);
        });
    }

    /// A held resume snapshot (restored, freed, cleared) and none.
    #[test]
    fn replay_restore_resume_snapshot_boundary() {
        run2(a_restore_resume_snapshot, 0x0026_f850, SEEDS, &|c, r, _| {
            arm2(c);
            let x = r.next_u32() | 1;
            let held = pick(r, &[0, x]);
            put32(c, SELF + R_SAVE_FRAME, held);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF]);
        });
    }

    /// Idle states (14, 15) and others; a loaded replay or not; instant, automatic or neither.
    #[test]
    fn replay_begin_playback_boundary() {
        run2(a_begin_playback, 0x0026_f8a0, SEEDS, &|c, r, _| {
            arm2(c);
            let state = pick(r, &[14, 15, 0, 3, 10, 13, 0xffff_ffff]);
            put32(c, SELF + R_STATE, state);
            let loaded = pick(r, &[0, 1]);
            put32(c, SELF + R_LOADED, loaded);
            let frame = r.next_u32();
            let instant = pick(r, &[0, 0, 1, 7]);
            let auto = pick(r, &[0, 1, 3]);
            maybe_adopt_replay(c, r, SELF);
            args(c, &[SELF, frame, instant, auto]);
        });
    }

    /// Calls that do not come back: a scheduled fake call unwinds, on both sides, and the function
    /// stops there.
    mod unwinding {
        use super::*;
        use crate::difftest::GAME_GP;

        fakes::child_callees! {
            install:
            (0x0026_d4d8, s07, OVERRIDE_0026D4D8, f_0026d4d8),
            (0x0026_ddc0, s07, OVERRIDE_0026DDC0, f_0026ddc0),
            (0x0026_de58, s07, OVERRIDE_0026DE58, f_0026de58),
            (0x0026_e340, s07, OVERRIDE_0026E340, f_0026e340),
            (0x0026_e448, s07, OVERRIDE_0026E448, f_0026e448),
            (0x0026_e9b0, s07, OVERRIDE_0026E9B0, f_0026e9b0),
            // `ReplayStream_Read`: fills the buffer, each word another one.
            (0x0026_ea20, s07, OVERRIDE_0026EA20, f_0026ea20 => |c| {
                let (buffer, size) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
                assert!(size <= 0x20, "read of {size:#x} bytes");
                for at in (0..size).step_by(4) {
                    let word = c.bus.read32(READ_WORD);
                    put32(c, READ_WORD, word.wrapping_mul(0x0101_0101).wrapping_add(at + 1));
                    put32(c, buffer + at, word);
                }
                fakes::fake_call(c, 0x0026_ea20);
            }),
            (0x0026_ed88, s07, OVERRIDE_0026ED88, f_0026ed88),
            (0x0026_ed90, s07, OVERRIDE_0026ED90, f_0026ed90),
            (0x0026_ee68, s07, OVERRIDE_0026EE68, f_0026ee68),
            (0x0026_ef30, s07, OVERRIDE_0026EF30, f_0026ef30),
            (0x0026_f4a0, s07, OVERRIDE_0026F4A0, f_0026f4a0),
            (0x0026_f7f8, s07, OVERRIDE_0026F7F8, f_0026f7f8),
            (0x0027_0238, s07, OVERRIDE_00270238, f_00270238),
            (0x0027_02f8, s07, OVERRIDE_002702F8, f_002702f8),
            (0x0027_03f0, s07, OVERRIDE_002703F0, f_002703f0),
            (0x0028_b180, s07, OVERRIDE_0028B180, f_0028b180),
            (0x0028_f200, s07, OVERRIDE_0028F200, f_0028f200),
            // `EA_MemCopy(dst, src, n)`: copies the bytes, so what a caller reads back from
            // `dst` is the source's, not whatever the stack held.
            (0x003e_6574, s14, OVERRIDE_003E6574, f_003e6574 => |c| {
                let [dst, src, n] = [A0, A1, A2].map(|r| c.g[r][0] as u32);
                assert!(n <= 0x20, "copy of {n:#x} bytes");
                for i in 0..n {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(dst.wrapping_add(i), b);
                }
                fakes::fake_call(c, 0x003e_6574);
            }),
            real: (0x0026_db88, s07, f_0026db88)
        }

        /// Scrambled registers and the logging fakes; one of the first `calls` may unwind.
        fn machine(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
            let r = fakes::machine(c, seed, entry as u64, calls);
            install();
            c.pc = entry;
            r
        }

        // The stream, the `u8**` cursor, the source tag, the stream's block and the packed bytes.
        const STREAM: u32 = DATA + 0x20_8000;
        const CURSOR: u32 = DATA + 0x20_8100;
        const TAG: u32 = DATA + 0x20_8200;
        const BLOCK: u32 = DATA + 0x20_9000;
        const PACKED: u32 = DATA + 0x20_9800;

        /// Both copies (which copy the tag and the packed size), the decoder and the rewind are
        /// fakes; each of the four unwinds.
        #[test]
        fn replay_stream_decompress_unwinds() {
            fakes::in_child(module_path!(), "replay_stream_decompress_unwinds", || {
                store_v0!(t, a_decompress);
                fakes::boundary_unwinding(t, 100, &|c, seed| {
                    let mut r = machine(c, seed, 0x0026_eab8, 4);
                    put32(c, STREAM + RS_BEGIN, BLOCK);
                    put32(c, STREAM + RS_END, r.next_u32());
                    put32(c, CURSOR, PACKED);
                    put32(c, TAG, r.next_u32());
                    put32(c, PACKED, 4 + seed % 8);
                    for i in 0..16 {
                        put32(c, PACKED + 4 + 4 * i, r.next_u32());
                    }
                    args(c, &[STREAM, CURSOR, TAG]);
                });
            });
        }

        // The world the restored snapshot is read into: the app's game, the game's vtable and
        // sub-object, the stream; every virtual target is a fake.
        const W_APP: u32 = DATA + 0x20_0100;
        const W_GAME: u32 = DATA + 0x20_0200;
        const W_GAME_VT: u32 = DATA + 0x20_0300;
        const W_SUB: u32 = DATA + 0x20_0400;
        const W_SUB_VT: u32 = DATA + 0x20_0500;
        const SNAPSHOT: u32 = DATA + 0x20_0600;
        const SNAPSHOT_VT: u32 = DATA + 0x20_0700;
        const REPLAY: u32 = DATA + 0x20_7000;
        /// The next word the fake stream read writes.
        const READ_WORD: u32 = DATA + 0x20_0800;

        /// A `{ i16 delta; fn }` vtable entry at `vt + off`.
        fn slot(c: &mut Cpu, vt: u32, off: u32, delta: u16, target: u32) {
            c.bus.write16(vt + off, delta);
            put32(c, vt + off + 4, target);
        }

        /// With a resume snapshot it is restored (`Replay_RestoreSnapshot` itself, on fake
        /// callees), freed and cleared; without one nothing is called.
        #[test]
        fn replay_restore_resume_snapshot_unwinds() {
            fakes::in_child(
                module_path!(),
                "replay_restore_resume_snapshot_unwinds",
                || {
                    // Each call stops in turn, the free of the snapshot (the last) among them.
                    fakes::boundary_mapped_unwinding(
                        a_restore_resume_snapshot,
                        192,
                        64,
                        &|c, seed| {
                            let mut r = machine(c, seed, 0x0026_f850, 0);
                            put32(c, READ_WORD, r.next_u32());
                            put32(c, GAME_GP - 0x848, W_APP);
                            put32(c, W_APP + APP_GAME, W_GAME);
                            put32(c, W_GAME, W_GAME_VT);
                            put32(c, W_GAME + 0xc, W_SUB);
                            put32(c, W_SUB + 0xcc, W_SUB_VT);
                            put32(c, SNAPSHOT, SNAPSHOT_VT);
                            slot(c, W_GAME_VT, 0x48, 0x20, fakes::FAKE + 0x50);
                            slot(c, W_SUB_VT, 0x40, 0x30, fakes::FAKE + 0x40);
                            slot(c, SNAPSHOT_VT, 0x10, 0x10, 0x0026_ea20);
                            let held = if seed % 3 == 0 { 0 } else { SNAPSHOT };
                            put32(c, REPLAY + R_SAVE_FRAME, held);
                            args(c, &[REPLAY]);
                        },
                        |_, _| fakes::Map::Keep,
                        &[],
                    );
                },
            );
        }

        /// Already playing (14, 15) or not, a loaded snapshot or not, instant or full replay,
        /// automatic or not.
        #[test]
        fn replay_begin_playback_unwinds() {
            fakes::in_child(module_path!(), "replay_begin_playback_unwinds", || {
                fakes::boundary_unwinding(a_begin_playback, 400, &|c, seed| {
                    let mut r = machine(c, seed, 0x0026_f8a0, 8);
                    let this = DATA + 0x1000;
                    let state = [14u32, 15, 0, 7, 13, 16, 3][(seed % 7) as usize];
                    put32(c, this + R_STATE, state);
                    put32(c, this + R_LOADED, (seed / 7) % 2);
                    c.g[A0][0] = sx(this);
                    c.g[A1][0] = r.next_u32() as u64;
                    c.g[A2][0] = ((seed / 14) % 2) as u64 * (1 + r.next_u32() as u64 % 5);
                    c.g[A3][0] = ((seed / 28) % 2) as u64;
                });
            });
        }
    }
}

//! The memory manager unit (`src/mem/memstd.cpp`), first list (`list-n6-mem-1`): the heap
//! block checks and the locked resize and named 128-aligned allocation, the movie player
//! (`VidEnginePlayer`, the C++ `cMoviePlayer`) and its texture sink (`VD_TextureSink`, the C++
//! `SSX_VD_PS2_SINGLE_BUFFERD`).
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The player and the sink keep their layout in guest RAM
//! (register-level code still reads them), through named offsets with the C++ field names.
//!
//! Calls into code that is still register-level stay `gcall`/`gvcall`s by address (the decoder
//! (`AV_Player_*`), the render device's virtual methods, the allocator hooks, the mutex, the
//! functions of this unit that call each other), so the call logs match the old bodies'.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register garbage (the values the
//! old bodies left in scratch registers and in `v0` of the `void` functions). The one wait in
//! this list ([`vd_texture_sink_flush`]) lets a scanline of time pass per round instead of the
//! old body's event checks at its back edge.

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use crate::waits::{At, pass_to_event};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ----------------------------------------------

/// `vsprintf(char* buf, const char* fmt, va_list ap)`.
const VSPRINTF: u32 = 0x0041_86c8;
/// `Debug_Printf(channel, text)` (the C++ `PRINT_string`).
const PRINT_STRING: u32 = 0x003e_5d30;
/// `EA_IsValidPointer(p, size, flags)` (the C++ `MEMSYS_validaddress`).
const IS_VALID_POINTER: u32 = 0x003e_6240;
/// `EAMutex_Lock(mutex)` / `EAMutex_Unlock(mutex)`.
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
/// `MEM_ResizeBlock(block, size)` (the C++ `cMemMan_internalResizeBlock`).
const RESIZE_BLOCK: u32 = 0x0031_9bd8;
/// `MEM_AllocNamedAligned(name, size, align, hdr, flags, abort)`.
const ALLOC_NAMED_ALIGNED: u32 = 0x0025_2980;
/// `AV_Player_*`: the movie decoder.
const AV_PLAYER_START: u32 = 0x003a_e450;
const AV_PLAYER_PAUSE: u32 = 0x003a_e938;
const AV_PLAYER_RESUME: u32 = 0x003a_e958;
const AV_PLAYER_SHUTDOWN: u32 = 0x003a_e300;
const AV_PLAYER_IS_FRAME_DUE: u32 = 0x003a_e780;
const AV_PLAYER_DECODE_FRAME: u32 = 0x003a_e6c8;
const AV_PLAYER_IS_AUDIO_DONE: u32 = 0x003a_e860;
/// `RCMP_DECODER_Reset(decoder, frame)`: hands a decoded frame back.
const DECODER_RELEASE_FRAME: u32 = 0x003b_0680;
/// `VD_TextureSink_ctor(sink, a, b, c, d)`.
const TEXTURE_SINK_CTOR: u32 = 0x0025_4410;
#[cfg(test)]
const PLAYER_CLOSE: u32 = 0x0025_35f8;
/// The movie allocator hooks `VidEngine_InstallMemHooks` installs.
const HOOK_ALLOC_FN: u32 = 0x0025_3ad0;
const HOOK_FREE_FN: u32 = 0x0025_3af8;

// --- Guest data. ---------------------------------------------------------------------------

/// `MEM_errorCode` (`gp - 0x27c`): set to 1 when a block check fails.
const MEM_ERROR_CODE: u32 = 0x004a_2e74;
/// The allocator lock `MEM_ResizeBlockLocked` holds (`cMemMan_m_mutex`).
const MEM_MUTEX: u32 = 0x0053_8b00;
/// `RCMP_rcmp_sys` (`0x510000 - 0x6bd0`): the decoder's allocator table
/// `{ alloc; free; default memory type }`.
const RCMP_SYS: u32 = 0x0050_9430;
const RCMP_ALLOC: u32 = 0;
const RCMP_FREE: u32 = 4;
const RCMP_MEM_DIR: u32 = 8;
/// The default memory type the hooks install.
const RCMP_DEFAULT_MEM_DIR: u32 = 0x400;
/// `cGraphicsMan_TheGraphicsMan` (`gp + 0x2a90`): the render device the sinks draw through.
const GRAPHICS_MAN: u32 = 0x004a_5b80;
/// `cMoviePlayer_m_isPlaying` (`gp - 0x254`): the number of live sinks.
const PLAYING_COUNT: u32 = 0x004a_2e9c;
/// The class name `VD_CreateTextureSink` passes to the allocator.
const SINK_NAME: u32 = 0x004a_2ea0;
/// The sink's class size.
const SINK_SIZE: u32 = 0x54;
/// The vtable pointers the sink destructor installs (the derived, then the base class).
const VTABLE_SINK: u32 = 0x0048_0270;
const VTABLE_SINK_BASE: u32 = 0x0048_02b0;

// Block header (`MEMBLOCK`, before the data pointer).
/// `u16` type word, at `data - 0xe`; bit 0x800: the block has a tag.
const BLOCK_TYPE: u32 = 0xe;
const BLOCK_TAGGED: u32 = 0x800;
/// `s32`: the offset from the data to the tag record, at `data - 0xc`.
const BLOCK_TAG_OFFSET: u32 = 0xc;
/// The tag word sits at `+4` of that record.
const TAG_WORD: u32 = 4;
/// The free-list block magics (`"BF"`, `"BS"`).
const MAGIC_FREE: u32 = 0x4246;
const MAGIC_SENTINEL: u32 = 0x4253;
/// What `MEM_IsValidBlockLink` asks the pointer check to cover.
const LINK_SIZE: u32 = 0x18;

// `VidEnginePlayer` (the C++ `cMoviePlayer`).
/// The movie finished.
const P_FINISHED: u32 = 0x0;
/// A redraw is wanted.
const P_REDRAW: u32 = 0x4;
/// Paused.
const P_PAUSED: u32 = 0x8;
/// The current frame (`RCMP_FRAME*`).
const P_FRAME: u32 = 0xc;
/// A float option (the constructor copies the open parameters' scale into it).
const P_VOLUME: u32 = 0x10;
/// The open parameters (`tMoviePlayOptions`), reset by `InitOpenParams`.
const P_OPEN_PARAMS: u32 = 0x14;
const P_DRAW_LAYER: u32 = 0x30;
/// The open parameters' scale (`P_OPEN_PARAMS + O_SCALE`).
const P_OPTION_34: u32 = 0x34;
/// The AV player (decoder) object.
const P_AV_PLAYER: u32 = 0x38;
/// The video driver (a `VD_TextureSink`).
const P_SINK: u32 = 0x3c;
/// A new frame is waiting.
const P_NEW_FRAME: u32 = 0x40;
/// The decoder inside the AV player.
const AV_DECODER: u32 = 0x64;
/// The AV player's playback position (a float).
const AV_TIME: u32 = 0x48;

// `tMoviePlayOptions` as `InitOpenParams` resets it.
const O_SOUND_ON: u32 = 0x18;
const O_FLAGS: u32 = 0x1c;
const O_SCALE: u32 = 0x20;
/// `1.0f`.
const ONE: u32 = 0x3f80_0000;
/// The open-parameter flags default.
const OPEN_FLAGS_DEFAULT: u32 = 0x1f;

// Virtual slots (`{ i16 delta; i16; u32 fn }`, 8 bytes a slot).
/// The sink's vtable pointer.
const SINK_VTABLE: u32 = 0x4;
/// Sink slot 1 (`+0x8`): the deleting destructor (called with 3).
const SINK_SLOT_DTOR: u32 = 1;
/// Sink slot 6 (`+0x30`): the per-frame update.
const SINK_SLOT_UPDATE: u32 = 6;
/// The render device's vtable pointer.
const DEVICE_VTABLE: u32 = 0x10d8;
/// Device slot 19 (`+0x98`): called when a player closes with a sink.
const DEVICE_SLOT_CLOSE: u32 = 19;
/// Device slot 18 (`+0x90`): "is the sink's drawing complete?".
const DEVICE_SLOT_COMPLETE: u32 = 18;
/// Device slot 50 (`+0x190`): releases a sink's buffer.
const DEVICE_SLOT_RELEASE: u32 = 50;

// `VD_TextureSink`.
/// The decoder the pending frame goes back to.
const S_DECODER: u32 = 0x0;
/// The sink's vtable pointer.
const S_VTABLE: u32 = 0x4;
/// The device (`cPS2GraphicsMan*`).
const S_DEVICE: u32 = 0x8;
/// The pending frame, handed back to the decoder.
const S_FRAME: u32 = 0xc;
/// The buffer array and its count.
const S_BUFFERS: u32 = 0x14;
const S_BUFFER_COUNT: u32 = 0x18;
/// The frame size (three floats).
const S_SIZE_A: u32 = 0x40;
const S_SIZE_B: u32 = 0x44;
const S_SIZE_C: u32 = 0x48;

/// The four 48-byte vertices the quad call (device slot 71) reads.
const QUAD_VERTS: u32 = 4 * 0x30;

/// Rounds of the flush wait before the machine stops (about 6 seconds of scanlines).
const WAIT_ROUNDS: u32 = 100_000;

// --- Helpers. ------------------------------------------------------------------------------

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Let a scanline of time pass between two polls of the machine, delivering what falls due
/// (never more than the next event away); halts after [`WAIT_ROUNDS`].
fn wait_round(c: &mut Cpu, rounds: &mut u32, what: &str) -> R<()> {
    *rounds += 1;
    if *rounds >= WAIT_ROUNDS {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, what);
        return Err(Unwound);
    }
    pass_to_event(c, At::Here);
    Ok(())
}

// --- Debug output and the heap block checks. -------------------------------------------------

/// `void MEM_DebugPrintf(const char* fmt, ...)` (0x251f68, the C++ `DEBUG_trace`): format the
/// varargs into a 0x200-byte buffer with `vsprintf` and print it on channel 2. `va` are the
/// argument registers after the format (`a1`..`a3`, `t0`..`t3`, whole), `fp` the float argument
/// registers (`f12`, `f14`, `f16`, `f18`); they are spilled behind the buffer as the compiled
/// function does, where the `va_list` reads them.
pub fn mem_debug_printf(c: &mut Cpu, fmt: u32, va: [u64; 7], fp: [u32; 4]) -> R<()> {
    lend(c, 0x290, |c, buf| {
        for (i, v) in va.iter().enumerate() {
            c.sd(buf.wrapping_add(0x258 + 8 * i as u32), *v);
        }
        for (i, v) in fp.iter().enumerate() {
            c.sw(buf.wrapping_add(0x248 + 4 * i as u32), *v as u64);
        }
        gcall(c, VSPRINTF, [buf, fmt, buf.wrapping_add(0x258)])?;
        gcall(c, PRINT_STRING, [2, buf])?;
        Ok(())
    })
}

/// `int MEM_IsValidBlockLink(void* p)` (0x252248, the C++ `checkfree`): `p` must be a pointer
/// the EA pointer check accepts for `0x18` bytes and carry the block magic `"BF"` or `"BS"`;
/// otherwise `MEM_errorCode` is set to 1 and the answer is false.
pub fn mem_is_valid_block_link(c: &mut Cpu, p: u32) -> R<bool> {
    let readable = gcall(c, IS_VALID_POINTER, [p, LINK_SIZE, 0])?;
    if readable == 0 {
        wr32(c, MEM_ERROR_CODE, 1);
        return Ok(false);
    }
    let magic = rd16(c, p);
    if magic == MAGIC_FREE || magic == MAGIC_SENTINEL {
        Ok(true)
    } else {
        wr32(c, MEM_ERROR_CODE, 1);
        Ok(false)
    }
}

/// `uint MEM_GetBlockTag(void* block)` (0x252660, the C++ `MEM_comment`): the tag word of a
/// tagged block (type bit `0x800`), found `+4` into the record its `-0xc` word points at (an
/// unaligned word: `lwl`/`lwr`), else 0.
pub fn mem_get_block_tag(c: &mut Cpu, block: u32) -> u32 {
    if rd16(c, block.wrapping_sub(BLOCK_TYPE)) & BLOCK_TAGGED == 0 {
        return 0;
    }
    let record = block.wrapping_add(rd32(c, block.wrapping_sub(BLOCK_TAG_OFFSET)));
    let at = record.wrapping_add(TAG_WORD);
    let mut word = 0u32;
    for i in 0..4 {
        word |= (c.lbu(at.wrapping_add(i)) as u32) << (8 * i);
    }
    word
}

/// `void* MEM_ResizeBlockLocked(void* block, size_t size)` (0x2526b8, the C++ `resizeBlock`):
/// `MEM_ResizeBlock` under the allocator lock.
pub fn mem_resize_block_locked(c: &mut Cpu, block: u32, size: u32) -> R<u32> {
    gcall(c, MUTEX_LOCK, [MEM_MUTEX])?;
    let resized = gcall(c, RESIZE_BLOCK, [block, size])?;
    gcall(c, MUTEX_UNLOCK, [MEM_MUTEX])?;
    Ok(resized)
}

/// `void* MEM_AllocNamed128(const char* name, size_t size, uint32_t flags)` (0x252fa0, the C++
/// `MEM_alloc`): `MEM_AllocNamedAligned(name, size, 0x80, 0, flags, 1)`.
pub fn mem_alloc_named128(c: &mut Cpu, name: u32, size: u32, flags: u32) -> R<u32> {
    // The fifth and sixth arguments go in t0 and t1.
    c.g[T0][0] = sx(flags);
    c.g[T1][0] = 1;
    gcall(c, ALLOC_NAMED_ALIGNED, [name, size, 0x80, 0])
}

// --- The movie player. -----------------------------------------------------------------------

/// Owned `tMoviePlayOptions`, including the scale word after the copied options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VidEngineOpenParams {
    pub words: [u32; 9],
}

/// The fully initialized options shared with the guest-pointer initializer.
pub fn vid_engine_player_default_open_params() -> VidEngineOpenParams {
    VidEngineOpenParams {
        words: [0, 0, 0, 0, 0, 0, 0, OPEN_FLAGS_DEFAULT, ONE],
    }
}

/// `void VidEnginePlayer_InitOpenParams(tMoviePlayOptions* o)` (0x253390, the C++
/// `tMoviePlayOptions_SetDefaults`): reset the open parameters (scale 1.0, flags 0x1f, the rest
/// zero).
pub fn vid_engine_player_init_open_params(c: &mut Cpu, o: u32) {
    let params = vid_engine_player_default_open_params();
    for off in [O_SOUND_ON, O_SCALE, O_FLAGS, 0x0, 0x4, 0xc, 0x8, 0x10, 0x14] {
        wr32(c, o.wrapping_add(off), params.words[off as usize / 4]);
    }
}

/// `VidEnginePlayer* VidEnginePlayer_ctor(VidEnginePlayer* self)` (0x2533c8, the C++
/// `cMoviePlayer::cMoviePlayer`): install the movie allocator hooks, reset the open parameters
/// (at `+0x14`), copy the `+0x34` option to `+0x10` and clear the playback fields.
pub fn vid_engine_player_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_vid_engine_install_mem_hooks(c)?;
    call_vid_engine_player_init_open_params(c, this.wrapping_add(P_OPEN_PARAMS))?;
    let option = rd32(c, this.wrapping_add(P_OPTION_34));
    wr32(c, this.wrapping_add(P_AV_PLAYER), 0);
    wr32(c, this.wrapping_add(P_VOLUME), option);
    wr32(c, this.wrapping_add(P_SINK), 0);
    wr32(c, this.wrapping_add(P_FRAME), 0);
    wr32(c, this.wrapping_add(P_NEW_FRAME), 0);
    wr32(c, this.wrapping_add(P_PAUSED), 0);
    Ok(this)
}

/// `void VidEnginePlayer_dtor(VidEnginePlayer* self, int flags)` (0x253418, the C++
/// `cMoviePlayer::~cMoviePlayer`): close the player, then `operator delete` it when
/// `flags & 1`.
pub fn vid_engine_player_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    call_vid_engine_player_close(c, this)?;
    if flags & 1 != 0 {
        crate::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void VidEnginePlayer_Close(VidEnginePlayer* self)` (0x2535f8, the C++
/// `cMoviePlayer::purge`): tell the render device the sink is going (when there is a decoder
/// and a sink), hand a pending frame back to the decoder (when a new frame is flagged), destroy
/// the sink (virtual slot 1 with 3, one live sink fewer), shut the decoder down, and clear the
/// state words.
pub fn vid_engine_player_close(c: &mut Cpu, this: u32) -> R<()> {
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    if av != 0 {
        let sink = rd32(c, this.wrapping_add(P_SINK));
        let device = rd32(c, GRAPHICS_MAN);
        if sink != 0 {
            gvcall(c, device, DEVICE_VTABLE, DEVICE_SLOT_CLOSE, &[device])?;
        }
    }
    if rd32(c, this.wrapping_add(P_NEW_FRAME)) != 0 {
        let frame = rd32(c, this.wrapping_add(P_FRAME));
        if frame != 0 {
            let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
            let decoder = rd32(c, av.wrapping_add(AV_DECODER));
            gcall(c, DECODER_RELEASE_FRAME, [decoder, frame])?;
        }
    }
    let sink = rd32(c, this.wrapping_add(P_SINK));
    if sink != 0 {
        gvcall(c, sink, SINK_VTABLE, SINK_SLOT_DTOR, &[3])?;
        let live = rd32(c, PLAYING_COUNT);
        wr32(c, this.wrapping_add(P_SINK), 0);
        wr32(c, PLAYING_COUNT, live.wrapping_sub(1));
    }
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    if av != 0 {
        gcall(c, AV_PLAYER_SHUTDOWN, [av, 3])?;
        wr32(c, this.wrapping_add(P_AV_PLAYER), 0);
    }
    wr32(c, this.wrapping_add(P_NEW_FRAME), 0);
    for off in [P_FINISHED, P_REDRAW, P_PAUSED, P_FRAME] {
        wr32(c, this.wrapping_add(off), 0);
    }
    Ok(())
}

/// `void VidEnginePlayer_StartPlayback(VidEnginePlayer* p)` (0x2536c8, the C++
/// `cMoviePlayer::startPlay`): clear the finished and redraw words, fetch the first frame
/// (`AV_Player_Start(player, 1, 0x21)`), flag it new, pause the decoder, create the video
/// driver for the frame, resume the decoder and count one more live sink.
pub fn vid_engine_player_start_playback(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this.wrapping_add(P_FINISHED), 0);
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    wr32(c, this.wrapping_add(P_REDRAW), 0);
    wr32(c, this.wrapping_add(P_FRAME), 0);
    let frame = gcall(c, AV_PLAYER_START, [av, 1, 0x21])?;
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    wr32(c, this.wrapping_add(P_NEW_FRAME), 1);
    wr32(c, this.wrapping_add(P_FRAME), frame);
    gcall(c, AV_PLAYER_PAUSE, [av])?;
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    let layer = rd32(c, this.wrapping_add(P_DRAW_LAYER));
    let frame = rd32(c, this.wrapping_add(P_FRAME));
    let device = rd32(c, GRAPHICS_MAN);
    let decoder = rd32(c, av.wrapping_add(AV_DECODER));
    let sink = call_vd_create_texture_sink(c, decoder, frame, device, layer)?;
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    wr32(c, this.wrapping_add(P_SINK), sink);
    gcall(c, AV_PLAYER_RESUME, [av])?;
    let live = rd32(c, PLAYING_COUNT);
    wr32(c, PLAYING_COUNT, live.wrapping_add(1));
    Ok(())
}

/// `int VidEnginePlayer_Play(VidEnginePlayer* self)` (0x253860, the C++
/// `cMoviePlayer::asyncPlay`): start playback when a movie is open; whether it started.
pub fn vid_engine_player_play(c: &mut Cpu, this: u32) -> R<bool> {
    if rd32(c, this.wrapping_add(P_AV_PLAYER)) == 0 {
        return Ok(false);
    }
    call_vid_engine_player_start_playback(c, this)?;
    Ok(true)
}

/// `void VidEnginePlayer_Update(VidEnginePlayer* self)` (0x253938, the C++
/// `cMoviePlayer::asyncUpdate`): while no frame is waiting, ask the decoder whether the next
/// frame is due and, if so, update the sink (virtual slot 6) and decode it into the frame word
/// (`AV_Player_DecodeFrame(player, time)`); a frame that is not due only raises the redraw
/// word. When neither a frame nor the finished word is set, ask the decoder whether the audio
/// is done.
pub fn vid_engine_player_update(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(P_NEW_FRAME)) != 0 {
        wr32(c, this.wrapping_add(P_REDRAW), 1);
    } else {
        let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
        if gcall(c, AV_PLAYER_IS_FRAME_DUE, [av])? == 0 {
            wr32(c, this.wrapping_add(P_REDRAW), 1);
        } else {
            let sink = rd32(c, this.wrapping_add(P_SINK));
            gvcall(c, sink, SINK_VTABLE, SINK_SLOT_UPDATE, &[sink])?;
            let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
            // The playback time is the float argument.
            c.f[12] = rd32(c, av.wrapping_add(AV_TIME));
            let frame = gcall(c, AV_PLAYER_DECODE_FRAME, [av])?;
            wr32(c, this.wrapping_add(P_FRAME), frame);
            wr32(c, this.wrapping_add(P_NEW_FRAME), 1);
            wr32(c, this.wrapping_add(P_REDRAW), 0);
        }
    }
    if rd32(c, this.wrapping_add(P_FRAME)) != 0 {
        return Ok(());
    }
    if rd32(c, this.wrapping_add(P_FINISHED)) != 0 {
        return Ok(());
    }
    wr32(c, this.wrapping_add(P_NEW_FRAME), 0);
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    wr32(c, this.wrapping_add(P_REDRAW), 1);
    let done = gcall(c, AV_PLAYER_IS_AUDIO_DONE, [av])?;
    wr32(c, this.wrapping_add(P_FINISHED), done);
    Ok(())
}

/// `void VidEnginePlayer_Pause(VidEnginePlayer* self)` (0x2539e0, the C++
/// `cMoviePlayer::asyncPause`): pause the decoder when there is one with a sink, the movie is
/// not finished and the player is not paused already.
pub fn vid_engine_player_pause(c: &mut Cpu, this: u32) -> R<()> {
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    if av == 0
        || rd32(c, this.wrapping_add(P_SINK)) == 0
        || rd32(c, this.wrapping_add(P_FINISHED)) != 0
        || rd32(c, this.wrapping_add(P_PAUSED)) != 0
    {
        return Ok(());
    }
    gcall(c, AV_PLAYER_PAUSE, [av])?;
    wr32(c, this.wrapping_add(P_PAUSED), 1);
    Ok(())
}

/// `void VidEnginePlayer_Resume(VidEnginePlayer* self)` (0x253a40, the C++
/// `cMoviePlayer::asyncResume`): resume the decoder when there is one with a sink, the movie is
/// not finished and the player is paused.
pub fn vid_engine_player_resume(c: &mut Cpu, this: u32) -> R<()> {
    let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
    if av == 0
        || rd32(c, this.wrapping_add(P_SINK)) == 0
        || rd32(c, this.wrapping_add(P_FINISHED)) != 0
        || rd32(c, this.wrapping_add(P_PAUSED)) == 0
    {
        return Ok(());
    }
    gcall(c, AV_PLAYER_RESUME, [av])?;
    wr32(c, this.wrapping_add(P_PAUSED), 0);
    Ok(())
}

/// `void VidEngine_InstallMemHooks(void)` (0x253aa0, the C++
/// `cMoviePlayer_SetSSXREALDefaults`): the decoder's allocator table gets the movie allocate
/// and free hooks and the default memory type 0x400.
pub fn vid_engine_install_mem_hooks(c: &mut Cpu) {
    wr32(c, RCMP_SYS.wrapping_add(RCMP_ALLOC), HOOK_ALLOC_FN);
    wr32(c, RCMP_SYS.wrapping_add(RCMP_MEM_DIR), RCMP_DEFAULT_MEM_DIR);
    wr32(c, RCMP_SYS.wrapping_add(RCMP_FREE), HOOK_FREE_FN);
}

// --- The texture sink. ---------------------------------------------------------------------------

/// `int VD_FloorLog2(int x)` (0x254350, the C++ `SSX_VD_floorLog2`): the exponent of `x` converted
/// to a float, unbiased (`cvt.s.w` rounds, so values above 2^24 can round up).
pub fn vd_floor_log2(x: i32) -> i32 {
    let bits = FpuF32::from_i32(x).0 as i32;
    (bits >> 23).wrapping_sub(0x7f)
}

/// `VD_TextureSink* VD_CreateTextureSink(decoder, frame, device, layer)` (0x254368, the C++
/// `SSX_VD_create`): allocate the 0x54 bytes of a sink through the decoder's allocator hook
/// (`alloc(name, 0x54, 0, 0, default memory type)`) and construct it.
pub fn vd_create_texture_sink(
    c: &mut Cpu,
    decoder: u32,
    frame: u32,
    device: u32,
    layer: u32,
) -> R<u32> {
    let mem_dir = rd32(c, RCMP_SYS.wrapping_add(RCMP_MEM_DIR));
    let alloc = rd32(c, RCMP_SYS.wrapping_add(RCMP_ALLOC));
    // The fifth argument goes in t0.
    c.g[T0][0] = sx(mem_dir);
    let sink = gcall(c, alloc, [SINK_NAME, SINK_SIZE, 0, 0])?;
    c.g[T0][0] = sx(layer);
    gcall(c, TEXTURE_SINK_CTOR, [sink, decoder, frame, device])
}

/// `void VD_TextureSink_SetFrameSize(VD_TextureSink* s, float a, float b, float c)` (0x2543f0,
/// the C++ `SSX_VD_PS2_SINGLE_BUFFERD::SetPosition`): store the three floats (raw bits).
pub fn vd_texture_sink_set_frame_size(c: &mut Cpu, sink: u32, a: u32, b: u32, d: u32) {
    wr32(c, sink.wrapping_add(S_SIZE_C), d);
    wr32(c, sink.wrapping_add(S_SIZE_A), a);
    wr32(c, sink.wrapping_add(S_SIZE_B), b);
}

/// `void VD_TextureSink_dtor(VD_TextureSink* self, int flags)` (0x2547b8, the C++
/// `~SSX_VD_PS2_SINGLE_BUFFERD`): install the derived vtable, release every buffer of the array
/// (device virtual slot 50 with the buffer's first word, mark it `-1`, free it through the
/// decoder's free hook), free the array and give a pending frame back to the decoder, install
/// the base vtable, and free the sink itself through the hook when `flags & 1`.
pub fn vd_texture_sink_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(S_VTABLE), VTABLE_SINK);
    let mut count = rd32(c, this.wrapping_add(S_BUFFER_COUNT)) as i32;
    if count > 0 {
        let mut i: i32 = 0;
        loop {
            let buffers = rd32(c, this.wrapping_add(S_BUFFERS));
            let buffer = rd32(c, buffers.wrapping_add((i as u32) << 2));
            if buffer != 0 {
                let device = rd32(c, GRAPHICS_MAN);
                let first = rd32(c, buffer);
                gvcall(c, device, DEVICE_VTABLE, DEVICE_SLOT_RELEASE, &[first])?;
                wr32(c, buffer, 0xffff_ffff);
                let free = rd32(c, RCMP_SYS.wrapping_add(RCMP_FREE));
                gcall(c, free, [buffer])?;
            }
            count = rd32(c, this.wrapping_add(S_BUFFER_COUNT)) as i32;
            i = i.wrapping_add(1);
            if i >= count {
                break;
            }
        }
    }
    let buffers = rd32(c, this.wrapping_add(S_BUFFERS));
    if buffers != 0 {
        crate::delete::call_ea_mem_free_a(c, buffers)?;
    }
    let frame = rd32(c, this.wrapping_add(S_FRAME));
    wr32(c, this.wrapping_add(S_BUFFERS), 0);
    if frame != 0 {
        let decoder = rd32(c, this.wrapping_add(S_DECODER));
        gcall(c, DECODER_RELEASE_FRAME, [decoder, frame])?;
        wr32(c, this.wrapping_add(S_FRAME), 0);
    }
    wr32(c, this.wrapping_add(S_VTABLE), VTABLE_SINK_BASE);
    if flags & 1 != 0 {
        let free = rd32(c, RCMP_SYS.wrapping_add(RCMP_FREE));
        gcall(c, free, [this])?;
    }
    Ok(())
}

/// `void VD_TextureSink_Flush(VD_TextureSink* self)` (0x254dc0, the C++
/// `SSX_VD_PS2_SINGLE_BUFFERD::CompleteDraw`): wait until the device's virtual slot 18 says the
/// drawing is complete (a scanline of time passes between polls; halts after
/// [`WAIT_ROUNDS`]), then hand a pending frame back to the decoder.
pub fn vd_texture_sink_flush(c: &mut Cpu, this: u32) -> R<()> {
    let mut rounds = 0;
    loop {
        let device = rd32(c, this.wrapping_add(S_DEVICE));
        let complete = gvcall(c, device, DEVICE_VTABLE, DEVICE_SLOT_COMPLETE, &[device])?;
        if complete != 0 {
            break;
        }
        wait_round(
            c,
            &mut rounds,
            "VD_TextureSink_Flush: the drawing never completes",
        )?;
    }
    let frame = rd32(c, this.wrapping_add(S_FRAME));
    if frame != 0 {
        let decoder = rd32(c, this.wrapping_add(S_DECODER));
        gcall(c, DECODER_RELEASE_FRAME, [decoder, frame])?;
        wr32(c, this.wrapping_add(S_FRAME), 0);
    }
    Ok(())
}

// --- Register adapters. --------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_mem_debug_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fmt = arg(c, 0);
    let va = [
        c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
    ];
    let fp = [c.f[12], c.f[14], c.f[16], c.f[18]];
    let r = mem_debug_printf(c, fmt, va, fp);
    done_void(c, ra, r);
}

fn a_mem_is_valid_block_link(c: &mut Cpu) {
    adapt(c, e_mem_is_valid_block_link)
}

fn e_mem_is_valid_block_link(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        mem_is_valid_block_link(c, a.w(0)).map(|ok| ok as u32)?,
    ))
}

fn a_mem_get_block_tag(c: &mut Cpu) {
    adapt(c, e_mem_get_block_tag)
}

fn e_mem_get_block_tag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mem_get_block_tag(c, a.w(0))))
}

fn a_mem_resize_block_locked(c: &mut Cpu) {
    adapt(c, e_mem_resize_block_locked)
}

fn e_mem_resize_block_locked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mem_resize_block_locked(c, a.w(0), a.w(1))?))
}

fn a_mem_alloc_named128(c: &mut Cpu) {
    adapt(c, e_mem_alloc_named128)
}

fn e_mem_alloc_named128(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mem_alloc_named128(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_vid_engine_player_init_open_params(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_init_open_params)
}

fn e_vid_engine_player_init_open_params(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_init_open_params(c, a.w(0));
    Ok(Out::VOID)
}

fn a_vid_engine_player_ctor(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_ctor)
}

fn e_vid_engine_player_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vid_engine_player_ctor(c, a.w(0))?))
}

fn a_vid_engine_player_dtor(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_dtor)
}

fn e_vid_engine_player_dtor(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_vid_engine_player_close(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_close)
}

fn e_vid_engine_player_close(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_close(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vid_engine_player_start_playback(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_start_playback)
}

fn e_vid_engine_player_start_playback(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_start_playback(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vid_engine_player_play(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_play)
}

fn e_vid_engine_player_play(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        vid_engine_player_play(c, a.w(0)).map(|started| started as u32)?,
    ))
}

fn a_vid_engine_player_update(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_update)
}

fn e_vid_engine_player_update(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vid_engine_player_pause(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_pause)
}

fn e_vid_engine_player_pause(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_pause(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vid_engine_player_resume(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_resume)
}

fn e_vid_engine_player_resume(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_resume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vid_engine_install_mem_hooks(c: &mut Cpu) {
    adapt(c, e_vid_engine_install_mem_hooks)
}

fn e_vid_engine_install_mem_hooks(c: &mut Cpu, _: &Args) -> Done {
    vid_engine_install_mem_hooks(c);
    Ok(Out::VOID)
}

fn a_vd_floor_log2(c: &mut Cpu) {
    adapt(c, e_vd_floor_log2)
}

fn e_vd_floor_log2(c: &mut Cpu, a: &Args) -> Done {
    let v = vd_floor_log2(a.w(0) as i32);
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_vd_create_texture_sink(c: &mut Cpu) {
    adapt(c, e_vd_create_texture_sink)
}

fn e_vd_create_texture_sink(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vd_create_texture_sink(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_vd_texture_sink_set_frame_size(c: &mut Cpu) {
    let (a, b, d) = (farg(c, 0).0, farg(c, 1).0, farg(c, 2).0);
    vd_texture_sink_set_frame_size(c, arg(c, 0), a, b, d);
    ret(c);
}

fn a_vd_texture_sink_dtor(c: &mut Cpu) {
    adapt(c, e_vd_texture_sink_dtor)
}

fn e_vd_texture_sink_dtor(c: &mut Cpu, a: &Args) -> Done {
    vd_texture_sink_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_vd_texture_sink_flush(c: &mut Cpu) {
    adapt(c, e_vd_texture_sink_flush)
}

fn e_vd_texture_sink_flush(c: &mut Cpu, a: &Args) -> Done {
    vd_texture_sink_flush(c, a.w(0))?;
    Ok(Out::VOID)
}

// ===========================================================================================
// Second list (`list-n6-mem-2`): the player's open/reopen/render, the texture sink's
// constructor, frame upload and draw, the small wrappers and stubs, and the channel base class.
// ===========================================================================================

// --- Guest functions and data of the second list. --------------------------------------------

/// `AV_Player_ctor_2(mem, buffer, 0x60000, name, 0x20000, a, b)` (opens a file) and
/// `AV_Player_ctor(mem, buffer, 0x80000, a, b)` (opens from memory): the decoder objects.
const AV_PLAYER_OPEN_FILE: u32 = 0x003a_de08;
const AV_PLAYER_OPEN_MEM: u32 = 0x003a_ddc0;
/// `VidEnginePlayer_Open(player, params)`.
#[cfg(test)]
const PLAYER_OPEN: u32 = 0x0025_34a8;
const DRAW_FRAME: u32 = 0x0025_48d0;
/// `PS2GraphicsMan_SetTextureFilter(device, texture, ...)`.
const SET_TEXTURE_FILTER: u32 = 0x0037_d090;
/// `MEM_Free(p)` (the memory manager's own, not `EA_MemFree`).
const MEMMAN_FREE: u32 = 0x0025_23a8;

/// The class name `VidEnginePlayer_Open` passes to the allocator for the decoder object.
const AV_NAME: u32 = 0x004a_2e98;
/// The name the sink's cell-pointer array is allocated under.
const CELLS_NAME: u32 = 0x0048_0258;
/// The name the texture creation call takes (`+0x2ea8`).
const TEXTURE_NAME: u32 = 0x004a_2ea8;
/// The sink's frame depth (a float word the constructor passes to `SetFrameSize`).
const SINK_DEPTH: u32 = 0x004a_2eb0;
/// The render state the sink sets before drawing (passed to device slot 34).
const RENDER_STATE: u32 = 0x004f_f1a0;
/// The channel base class's vtable.
const VTABLE_CHANNEL_BASE: u32 = 0x0048_1320;

// The open parameters inside the player (`P_OPEN_PARAMS` on).
const P_PARAM_BUFFER: u32 = 0x14;
const P_PARAM_NAME: u32 = 0x18;
const P_PARAM_F1C: u32 = 0x1c;
const P_PARAM_F24: u32 = 0x24;
/// Bytes of the caller's parameters copied into the player's.
const P_PARAM_COPY: u32 = 0x20;

// Device virtual slots (8 bytes each) the sink uses.
const DEVICE_SLOT_WIDTH: u32 = 10;
const DEVICE_SLOT_HEIGHT: u32 = 11;
const DEVICE_SLOT_IDLE: u32 = 17;
const DEVICE_SLOT_VIEWPORT: u32 = 26;
const DEVICE_SLOT_STATE: u32 = 34;
const DEVICE_SLOT_TEXTURE: u32 = 47;
const DEVICE_SLOT_UPLOAD: u32 = 49;
const DEVICE_SLOT_QUAD: u32 = 71;
/// The device's current render state pointer.
const DEVICE_RENDER_STATE: u32 = 0xe84;
/// The render state's word with the layer bits (5..9) and the texture id half word.
const RS_FLAGS: u32 = 0x8;
const RS_TEXTURE: u32 = 0x10;
/// Player slots 4 and 5 of the sink's vtable (`+0x20`, `+0x28`).
const SINK_SLOT_FRAME: u32 = 4;
const SINK_SLOT_REDRAW: u32 = 5;

// `VD_TextureSink` fields of the second list.
/// The image header (`frame + 4`).
const S_IMAGE: u32 = 0x10;
/// Columns of 16 pixels, strips per column, and the strip heights.
const S_COLUMNS: u32 = 0x1c;
const S_STRIPS: u32 = 0x20;
const S_STRIP_HEIGHTS: u32 = 0x24;
/// The layer bits of the render state.
const S_LAYER: u32 = 0x3c;
/// Cell width scale and row height scale (`SetFrameRate`).
const S_CELL_SCALE: u32 = 0x4c;
const S_ROW_SCALE: u32 = 0x50;
/// One texture cell record `{ texture; width; height }`.
const CELL_TEXTURE: u32 = 0;
const CELL_WIDTH: u32 = 4;
const CELL_HEIGHT: u32 = 8;
const CELL_SIZE: u32 = 12;
/// More strips than this is a runaway (a frame height of at most 16 bits).
const MAX_STRIPS: u32 = 32;

/// `0.5f` and `16.0f`.
const HALF: u32 = 0x3f00_0000;
const SIXTEEN: u32 = 0x4180_0000;

/// gcc's `(float)(unsigned)w`: a word with bit 31 set converts `(w >> 1) | (w & 1)` and doubles.
fn word_to_float(w: u32) -> FpuF32 {
    if (w as i32) < 0 {
        let half = FpuF32::from_i32(((w >> 1) | (w & 1)) as i32);
        half + half
    } else {
        FpuF32::from_i32(w as i32)
    }
}

/// Halt the machine with a message.
fn stop<T>(c: &mut Cpu, what: &str) -> R<T> {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Err(Unwound)
}

// --- The channel base class and the sink base class. -------------------------------------------

/// `cDSockChannel* cDSockChannel_BaseCtor(cDSockChannel* self)` (0x2557e0): clear the state
/// and error words and install the base vtable at `+8`; the result is `self`.
pub fn c_dsock_channel_base_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(8), VTABLE_CHANNEL_BASE);
    wr32(c, this.wrapping_add(4), 0);
    this
}

/// The deleting destructors of the two base classes: the vtable word at `this + at`, then
/// `operator delete` (flag word `1`; `a2`, `a3` pass through) when `flags & 1`.
fn base_dtor(c: &mut Cpu, a: [u32; 4], vtable: u32, at: u32) -> R<()> {
    let [this, flags, _a2, _a3] = a;
    wr32(c, this.wrapping_add(at), vtable);
    if flags & 1 != 0 {
        crate::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void VD_SinkBase_dtor(VD_SinkBase* self, int flags)` (0x255638): the base vtable at `+4`,
/// delete on bit 0.
pub fn vd_sink_base_dtor(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    base_dtor(c, a, VTABLE_SINK_BASE, 4)
}

/// `void cDSockChannel_BaseDtor(cDSockChannel* self, int flags)` (0x255800): the base vtable
/// at `+8`, delete on bit 0.
pub fn c_d_sock_channel_base_dtor(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    base_dtor(c, a, VTABLE_CHANNEL_BASE, 8)
}

/// `void cDSockChannel_SetOpen(cDSockChannel* self, int open)` (0x255830): the error word
/// cleared, the state word 1 (only 1 is ever passed).
pub fn c_dsock_channel_set_open(c: &mut Cpu, this: u32) {
    wr32(c, this.wrapping_add(4), 0);
    wr32(c, this, 1);
}

/// `void cDSockChannel_ResetState(cDSockChannel* self)` (0x255840): clear both words when the
/// channel is open.
pub fn c_dsock_channel_reset_state(c: &mut Cpu, this: u32) {
    if rd32(c, this) != 0 {
        wr32(c, this.wrapping_add(4), 0);
        wr32(c, this, 0);
    }
}

// --- The player. -------------------------------------------------------------------------------

/// `int VidEnginePlayer_Reopen(VidEnginePlayer* self, tMoviePlayOptions* p)` (0x253460,
/// the C++ `cMoviePlayer::init1`): close the player, reset a fresh set of open parameters on the
/// stack, put `p` in their first word and open again on them; the result is the open's.
/// `a2`, `a3` pass through to the close.
pub fn vid_engine_player_reopen(c: &mut Cpu, this: u32, p: u32, _a2: u32, _a3: u32) -> R<u32> {
    call_vid_engine_player_close(c, this)?;
    lend(c, 0x40, |c, buf| {
        call_vid_engine_player_init_open_params(c, buf)?;
        wr32(c, buf, p);
        call_vid_engine_player_open(c, this, buf, 0, 0)
    })
}

/// `int VidEnginePlayer_Open(VidEnginePlayer* self, tMoviePlayOptions* p)` (0x2534a8, the C++
/// `cMoviePlayer::init`): close the player, copy the 32 bytes of options into the player's open
/// parameters (and the scale to `+0x34` and, as the volume, to `+0x10`), allocate the decoder
/// object (`alloc(name, 0x78, 0, 0, mem dir)`) and open it, from the file name when the
/// parameters carry a non-empty one, else from the buffer; the decoder lands at `+0x38`.
/// The result is always 1. `a2`, `a3` pass through to the close.
pub fn vid_engine_player_open(c: &mut Cpu, this: u32, p: u32, _a2: u32, _a3: u32) -> R<u32> {
    call_vid_engine_player_close(c, this)?;
    // Four doublewords loaded, then four stored (the two ranges may overlap).
    let mut bytes = [0u8; P_PARAM_COPY as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.lbu(p.wrapping_add(i as u32)) as u8;
    }
    vid_engine_player_copy_open_params(c, this, bytes);
    // The copy can overwrite this input word when the parameter block aliases the player.
    let scale = rd32(c, p.wrapping_add(O_SCALE));
    vid_engine_player_open_copied(c, this, scale)
}

/// Open from owned options, without a guest parameter buffer.
pub fn vid_engine_player_open_value(
    c: &mut Cpu,
    this: u32,
    params: VidEngineOpenParams,
) -> Result<u32, Unwound> {
    call_vid_engine_player_close(c, this)?;
    let bytes = std::array::from_fn(|i| params.words[i / 4].to_le_bytes()[i % 4]);
    vid_engine_player_copy_open_params(c, this, bytes);
    vid_engine_player_open_copied(c, this, params.words[O_SCALE as usize / 4])
}

fn vid_engine_player_copy_open_params(c: &mut Cpu, this: u32, bytes: [u8; P_PARAM_COPY as usize]) {
    for (i, b) in bytes.iter().enumerate() {
        c.sb(this.wrapping_add(P_OPEN_PARAMS + i as u32), *b as u64);
    }
}

fn vid_engine_player_open_copied(c: &mut Cpu, this: u32, scale: u32) -> R<u32> {
    wr32(c, this.wrapping_add(P_OPTION_34), scale);
    let flag_a = (rd32(c, this.wrapping_add(P_PARAM_F24)) != 0) as u32;
    let flag_b = (rd32(c, this.wrapping_add(P_PARAM_F1C)) == 0) as u32;
    let volume = rd32(c, this.wrapping_add(P_OPTION_34));
    let name = rd32(c, this.wrapping_add(P_PARAM_NAME));
    wr32(c, this.wrapping_add(P_VOLUME), volume);
    let named = name != 0 && c.lb(name) != 0;
    let mem_dir = rd32(c, RCMP_SYS.wrapping_add(RCMP_MEM_DIR));
    let alloc = rd32(c, RCMP_SYS.wrapping_add(RCMP_ALLOC));
    // The fifth argument goes in t0.
    c.g[T0][0] = sx(mem_dir);
    let av = gcall(c, alloc, [AV_NAME, 0x78, 0, 0])?;
    let buffer = rd32(c, this.wrapping_add(P_PARAM_BUFFER));
    let player = if named {
        let name = rd32(c, this.wrapping_add(P_PARAM_NAME));
        c.g[T0][0] = 0x2_0000;
        c.g[T1][0] = sx(flag_a);
        c.g[T2][0] = sx(flag_b);
        gcall(c, AV_PLAYER_OPEN_FILE, [av, buffer, 0x6_0000, name])?
    } else {
        c.g[T0][0] = sx(flag_b);
        gcall(c, AV_PLAYER_OPEN_MEM, [av, buffer, 0x8_0000, flag_a])?
    };
    wr32(c, this.wrapping_add(P_AV_PLAYER), player);
    Ok(1)
}

/// `void VidEnginePlayer_Render(VidEnginePlayer* self, int force)` (0x253890, the C++
/// `cMoviePlayer::asyncRender`): with a decoder and a sink, call the sink's slot 5 (redraw) when
/// `force` is set, the player is paused, a frame is not waiting but a redraw is wanted, or the
/// movie is finished; otherwise call its slot 4 with the current frame and clear the new-frame
/// word.
pub fn vid_engine_player_render(c: &mut Cpu, this: u32, force: u32) -> R<()> {
    if rd32(c, this.wrapping_add(P_AV_PLAYER)) == 0 {
        return Ok(());
    }
    let sink = rd32(c, this.wrapping_add(P_SINK));
    if sink == 0 {
        return Ok(());
    }
    let redraw = force != 0
        || rd32(c, this.wrapping_add(P_PAUSED)) != 0
        || (rd32(c, this.wrapping_add(P_NEW_FRAME)) == 0
            && rd32(c, this.wrapping_add(P_REDRAW)) != 0);
    if redraw || rd32(c, this.wrapping_add(P_FINISHED)) != 0 {
        gvcall(c, sink, SINK_VTABLE, SINK_SLOT_REDRAW, &[force, sink, sink])?;
    } else {
        let frame = rd32(c, this.wrapping_add(P_FRAME));
        gvcall(c, sink, SINK_VTABLE, SINK_SLOT_FRAME, &[frame, sink, sink])?;
        wr32(c, this.wrapping_add(P_NEW_FRAME), 0);
    }
    Ok(())
}

/// `void VidEngine_MemFree(void* p)` (0x253af8): `MEM_Free(p)`; the other argument registers
/// pass through.
pub fn vid_engine_mem_free(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, MEMMAN_FREE, a)
}

/// `void VidEngine_DebugPrintfStub(const char* fmt, ...)` (0x253b18) and `VD_DebugPrintfStub`
/// (0x254e20): the compiled stub only spills its argument registers to its frame; `v0` is
/// `fmt`.
pub fn debug_printf_stub(fmt: u32) -> u32 {
    fmt
}

/// `void VidEnginePlayer_GlobalCtors(void)` (0x254330): the player's static initializer with
/// `(1, 0xffff)`.
pub fn vid_engine_player_global_ctors(c: &mut Cpu) -> R<()> {
    call_vid_engine_player_static_init(c, 1, 0xffff)?;
    Ok(())
}

// --- The texture sink. -------------------------------------------------------------------------

/// `void VD_TextureSink_SetFrameRate(VD_TextureSink* s, float a, float b)` (0x254400): the
/// cell width scale and the row height scale (raw bits).
pub fn vd_texture_sink_set_frame_rate(c: &mut Cpu, sink: u32, a: u32, b: u32) {
    wr32(c, sink.wrapping_add(S_CELL_SCALE), a);
    wr32(c, sink.wrapping_add(S_ROW_SCALE), b);
}

/// The sink's pixels: right after the 16-byte image header, or at the offset its `+0x10` word
/// gives when flag `0x1000` is set.
fn image_pixels(c: &mut Cpu, img: u32) -> u32 {
    if rd32(c, img.wrapping_add(0xc)) & 0x1000 == 0 {
        img.wrapping_add(0x10)
    } else {
        let off = rd32(c, img.wrapping_add(0x10));
        img.wrapping_add(off)
    }
}

/// `VD_TextureSink* VD_TextureSink_ctor(VD_TextureSink* self, decoder, frame, device, layer)`
/// (0x254410, the C++ `SSX_VD_PS2_SINGLE_BUFFERD::SSX_VD_PS2_SINGLE_BUFFERD`): remember the
/// decoder and device, take the image of `frame` (`+4`), split its height into power-of-two
/// strips (count at `+0x20`, heights from `+0x24`, `VD_FloorLog2` by address) and its width
/// into 16-pixel columns (`+0x1c`), allocate the cell-pointer array (columns * strips cells)
/// and for every cell, column by column, a 12-byte record `{ texture, 16, strip height }`
/// whose texture the device creates (slot 47, over the cell's pixels) and whose filter is set;
/// then centre the frame on the screen (`SetFrameSize`) at unit scale (`SetFrameRate`) and keep
/// `layer`. The result is `self`.
///
/// The old body halts forever on a frame height of 0 or less (the strip loop never ends); here
/// that halts with a message.
pub fn vd_texture_sink_ctor(
    c: &mut Cpu,
    this: u32,
    decoder: u32,
    frame: u32,
    device: u32,
    layer: u32,
) -> R<u32> {
    wr32(c, this.wrapping_add(S_DECODER), decoder);
    wr32(c, this.wrapping_add(S_VTABLE), VTABLE_SINK);
    wr32(c, this.wrapping_add(S_DEVICE), device);
    let img = rd32(c, frame.wrapping_add(4));
    wr32(c, this.wrapping_add(S_IMAGE), img);
    let pixels = image_pixels(c, img);
    let img = rd32(c, this.wrapping_add(S_IMAGE));
    let height = c.lh(img.wrapping_add(6)) as i32;
    let width = c.lh(img.wrapping_add(4)) as i32;
    wr32(c, this.wrapping_add(S_STRIPS), 0);
    // `width / 16`, rounded towards zero.
    let columns = (if width >= 0 {
        width
    } else {
        width.wrapping_add(15)
    }) >> 4;
    wr32(c, this.wrapping_add(S_COLUMNS), columns as u32);
    // The height as a sum of powers of two, the largest first.
    let mut rest = height;
    loop {
        let log = call_vd_floor_log2(c, rest as u32)?;
        let strip = 1u32 << (log & 31);
        let count = rd32(c, this.wrapping_add(S_STRIPS));
        if count >= MAX_STRIPS {
            return stop(
                c,
                "VD_TextureSink_ctor: the frame height never splits into strips",
            );
        }
        let at = this.wrapping_add(S_STRIP_HEIGHTS + 4 * count);
        if rest as u32 != strip {
            wr32(c, at, strip);
            wr32(c, this.wrapping_add(S_STRIPS), count.wrapping_add(1));
            rest = rest.wrapping_sub(strip as i32);
        } else {
            wr32(c, at, rest as u32);
            wr32(c, this.wrapping_add(S_STRIPS), count.wrapping_add(1));
            break;
        }
    }
    let strips = rd32(c, this.wrapping_add(S_STRIPS));
    let cells = (rd32(c, this.wrapping_add(S_COLUMNS)) as i32).wrapping_mul(strips as i32) as u32;
    let frame_h = FpuF32::from_i32(height);
    let frame_w = FpuF32::from_i32(width);
    wr32(c, this.wrapping_add(S_BUFFER_COUNT), cells);
    let mem_dir = rd32(c, RCMP_SYS.wrapping_add(RCMP_MEM_DIR));
    let alloc = rd32(c, RCMP_SYS.wrapping_add(RCMP_ALLOC));
    c.g[T0][0] = sx(mem_dir);
    let array = gcall(
        c,
        alloc,
        [
            CELLS_NAME,
            (cells as i32).wrapping_mul(CELL_SIZE as i32) as u32,
            0,
            0,
        ],
    )?;
    wr32(c, this.wrapping_add(S_BUFFERS), array);
    let mut cell = 0u32;
    let mut col = 0i32;
    while col < rd32(c, this.wrapping_add(S_COLUMNS)) as i32 {
        let strips = rd32(c, this.wrapping_add(S_STRIPS)) as i32;
        let next = col.wrapping_add(1);
        let mut row = 0u32;
        if strips > 0 {
            let column_base = height.wrapping_mul(col << 6) as u32;
            let mut heights = this.wrapping_add(S_STRIP_HEIGHTS);
            let mut nth = 0i32;
            loop {
                let slot = rd32(c, this.wrapping_add(S_BUFFERS)).wrapping_add(cell << 2);
                let mem_dir = rd32(c, RCMP_SYS.wrapping_add(RCMP_MEM_DIR));
                let alloc = rd32(c, RCMP_SYS.wrapping_add(RCMP_ALLOC));
                c.g[T0][0] = sx(mem_dir);
                let rec = gcall(c, alloc, [SINK_NAME, CELL_SIZE, 0, 0])?;
                nth += 1;
                cell = cell.wrapping_add(1);
                let strip_h = rd32(c, heights);
                wr32(c, rec.wrapping_add(CELL_WIDTH), 16);
                wr32(c, rec.wrapping_add(CELL_HEIGHT), strip_h);
                let device = rd32(c, GRAPHICS_MAN);
                let data = pixels.wrapping_add((row << 6).wrapping_add(column_base));
                let cell_w = rd32(c, rec.wrapping_add(CELL_WIDTH));
                let cell_h = rd32(c, rec.wrapping_add(CELL_HEIGHT));
                // The texture call takes the eight register arguments and four stack words.
                c.g[T0][0] = sx(cell_h);
                c.g[T1][0] = 0;
                c.g[T2][0] = 0;
                c.g[T3][0] = 0;
                let texture = lend(c, 0x20, |c, buf| {
                    wr32(c, buf, 0);
                    wr32(c, buf.wrapping_add(8), 0);
                    wr32(c, buf.wrapping_add(0x10), 0);
                    wr32(c, buf.wrapping_add(0x18), 0xffff_ffff);
                    gvcall(
                        c,
                        device,
                        DEVICE_VTABLE,
                        DEVICE_SLOT_TEXTURE,
                        &[data, TEXTURE_NAME, cell_w],
                    )
                })?;
                wr32(c, rec.wrapping_add(CELL_TEXTURE), texture);
                c.g[T0][0] = 0;
                c.g[T1][0] = 0;
                gcall(c, SET_TEXTURE_FILTER, [device, texture, 0, 0])?;
                wr32(c, slot, rec);
                let strip_h = rd32(c, heights);
                let count = rd32(c, this.wrapping_add(S_STRIPS)) as i32;
                heights = heights.wrapping_add(4);
                row = row.wrapping_add(strip_h);
                if nth >= count {
                    break;
                }
            }
        }
        col = next;
    }
    wr32(c, this.wrapping_add(S_FRAME), 0);
    let dev = rd32(c, this.wrapping_add(S_DEVICE));
    let w = gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_WIDTH, &[dev])?;
    let screen_w = word_to_float(w);
    let dev = rd32(c, this.wrapping_add(S_DEVICE));
    let h = gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_HEIGHT, &[dev])?;
    let screen_h = word_to_float(h);
    let half = FpuF32(HALF);
    let y = (screen_h - frame_h) * half;
    let x = (screen_w - frame_w) * half;
    let depth = rd32(c, SINK_DEPTH);
    call_vd_texture_sink_set_frame_size(c, this, x.0, y.0, depth)?;
    call_vd_texture_sink_set_frame_rate(c, this, ONE, ONE)?;
    wr32(c, this.wrapping_add(S_LAYER), layer);
    Ok(this)
}

/// `void VD_TextureSink_DrawFrame(VD_TextureSink* self)` (0x2548d0, the C++
/// `SSX_VD_PS2_SINGLE_BUFFERD::drawTiles`): wait until the device is idle (slot 17; time passes
/// between polls, halts after [`WAIT_ROUNDS`]), set a full-screen viewport (slot 26, the screen
/// size from slots 10 and 11) and the render state (slot 34), put the layer into the device's
/// render state word, then draw one textured quad per cell (slot 71: four vertices of 48 bytes
/// laid out in a stack buffer, the cell's texture stored in the render state) column strip by
/// column strip from `(x, y, z)` at `+0x40`: columns `16 * cell scale` wide, strips
/// `height * row scale` high, offset by half a pixel.
pub fn vd_texture_sink_draw_frame(c: &mut Cpu, this: u32) -> R<()> {
    // The quad call reads the four vertices from guest memory (lent for the whole body, so the
    // device callees' frames stay below it, as with the old frame).
    lend(c, QUAD_VERTS, |c, buf| {
        let mut rounds = 0;
        loop {
            let dev = rd32(c, this.wrapping_add(S_DEVICE));
            let idle = gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_IDLE, &[dev])?;
            if idle != 0 {
                break;
            }
            wait_round(
                c,
                &mut rounds,
                "VD_TextureSink_DrawFrame: the renderer never goes idle",
            )?;
        }
        let dev = rd32(c, this.wrapping_add(S_DEVICE));
        let w = gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_WIDTH, &[dev])?;
        let screen_w = word_to_float(w);
        let dev = rd32(c, this.wrapping_add(S_DEVICE));
        let h = gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_HEIGHT, &[dev])?;
        let screen_h = word_to_float(h);
        // Viewport (0, 0, 0.0, 0.0, width, height, 0.0, 1.0).
        let dev = rd32(c, this.wrapping_add(S_DEVICE));
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = screen_w.0;
        c.f[15] = screen_h.0;
        c.f[16] = 0;
        c.f[17] = ONE;
        gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_VIEWPORT, &[0, 0, dev])?;
        let dev = rd32(c, this.wrapping_add(S_DEVICE));
        gvcall(
            c,
            dev,
            DEVICE_VTABLE,
            DEVICE_SLOT_STATE,
            &[RENDER_STATE, dev],
        )?;
        // The layer bits of the device's render state.
        let dev = rd32(c, this.wrapping_add(S_DEVICE));
        let layer = rd32(c, this.wrapping_add(S_LAYER));
        let state = rd32(c, dev.wrapping_add(DEVICE_RENDER_STATE));
        let flags = (rd32(c, state.wrapping_add(RS_FLAGS)) & 0xffff_fc1f) | ((layer << 5) & 0x3e0);
        wr32(c, state.wrapping_add(RS_FLAGS), flags);
        // The four vertices: colour 0x80, q 1.0 and the texture corners are fixed.
        for k in 0..4 {
            let v = buf.wrapping_add(0x30 * k);
            for off in [0x10, 0x14, 0x18, 0x1c] {
                wr32(c, v.wrapping_add(off), 0x80);
            }
            wr32(c, v.wrapping_add(8), ONE);
        }
        for (off, v) in [
            (0x00, 0),
            (0x04, 0),
            (0x30, ONE),
            (0x34, 0),
            (0x60, 0),
            (0x64, ONE),
            (0x90, ONE),
            (0x94, ONE),
        ] {
            wr32(c, buf.wrapping_add(off), v);
        }
        let step = FpuF32(rd32(c, this.wrapping_add(S_CELL_SCALE))) * FpuF32(SIXTEEN);
        let half = FpuF32(HALF);
        let mut x0 = FpuF32(rd32(c, this.wrapping_add(S_SIZE_A))) + half;
        let mut x1 = x0 + step;
        let mut cell = 0u32;
        let mut col = 0i32;
        while col < rd32(c, this.wrapping_add(S_COLUMNS)) as i32 {
            let strips = rd32(c, this.wrapping_add(S_STRIPS)) as i32;
            let next = col.wrapping_add(1);
            let mut y_sum = FpuF32(0);
            let next_x0 = x0 + step;
            let next_x1 = x1 + step;
            if strips > 0 {
                let mut heights = this.wrapping_add(S_STRIP_HEIGHTS);
                let mut nth = 0i32;
                loop {
                    let device = rd32(c, GRAPHICS_MAN);
                    let strip_h = FpuF32::from_i32(rd32(c, heights) as i32);
                    let y = FpuF32(rd32(c, this.wrapping_add(S_SIZE_B)));
                    let bufs = rd32(c, this.wrapping_add(S_BUFFERS));
                    let rec = rd32(c, bufs.wrapping_add(cell << 2));
                    let state = rd32(c, device.wrapping_add(DEVICE_RENDER_STATE));
                    let texture = rd32(c, rec.wrapping_add(CELL_TEXTURE));
                    c.sh(state.wrapping_add(RS_TEXTURE), texture as u64);
                    let y0 = (y + half) + y_sum;
                    let h = strip_h * FpuF32(rd32(c, this.wrapping_add(S_ROW_SCALE)));
                    let z = rd32(c, this.wrapping_add(S_SIZE_C));
                    let y1 = y0 + h;
                    y_sum = y_sum + h;
                    nth += 1;
                    cell = cell.wrapping_add(1);
                    heights = heights.wrapping_add(4);
                    // The corners (x0, y0), (x1, y0), (x0, y1), (x1, y1) at +0x20 of each vertex.
                    for (v, (x, y)) in [
                        (0x20, (x0, y0)),
                        (0x50, (x1, y0)),
                        (0x80, (x0, y1)),
                        (0xb0, (x1, y1)),
                    ] {
                        let at = buf.wrapping_add(v);
                        wr32(c, at, x.0);
                        wr32(c, at.wrapping_add(4), y.0);
                        wr32(c, at.wrapping_add(8), z);
                        wr32(c, at.wrapping_add(12), ONE);
                    }
                    let dev = rd32(c, this.wrapping_add(S_DEVICE));
                    gvcall(c, dev, DEVICE_VTABLE, DEVICE_SLOT_QUAD, &[4, buf, 0])?;
                    let count = rd32(c, this.wrapping_add(S_STRIPS)) as i32;
                    if nth >= count {
                        break;
                    }
                }
            }
            x0 = next_x0;
            x1 = next_x1;
            col = next;
        }
        Ok(())
    })
}

/// `void VD_TextureSink_UploadFrame(VD_TextureSink* self, RCMP_FRAME* frame)` (0x254c48, the
/// C++ `SSX_VD_PS2_SINGLE_BUFFERD::Draw`): keep `frame` when given, take its image, and upload
/// the pixels of every cell (device slot 49 over the cell's texture, with two zero stack words)
/// column by column, then draw (`VD_TextureSink_DrawFrame`).
pub fn vd_texture_sink_upload_frame(c: &mut Cpu, this: u32, frame: u32) -> R<()> {
    if frame != 0 {
        wr32(c, this.wrapping_add(S_FRAME), frame);
    }
    // The old body reads the image through the argument even when it is 0.
    let img = rd32(c, frame.wrapping_add(4));
    wr32(c, this.wrapping_add(S_IMAGE), img);
    let pixels = image_pixels(c, img);
    let img = rd32(c, this.wrapping_add(S_IMAGE));
    let height = c.lh(img.wrapping_add(6)) as i32;
    let mut cell = 0u32;
    let mut col = 0i32;
    while col < rd32(c, this.wrapping_add(S_COLUMNS)) as i32 {
        let strips = rd32(c, this.wrapping_add(S_STRIPS)) as i32;
        let next = col.wrapping_add(1);
        if strips > 0 {
            let column_base = height.wrapping_mul(col << 6) as u32;
            let mut heights = this.wrapping_add(S_STRIP_HEIGHTS);
            let mut row = 0u32;
            let mut nth = 0i32;
            loop {
                let device = rd32(c, GRAPHICS_MAN);
                let bufs = rd32(c, this.wrapping_add(S_BUFFERS));
                let rec = rd32(c, bufs.wrapping_add(cell << 2));
                let data = pixels.wrapping_add((row << 6).wrapping_add(column_base));
                let texture = rd32(c, rec.wrapping_add(CELL_TEXTURE));
                let cell_w = rd32(c, rec.wrapping_add(CELL_WIDTH));
                let cell_h = rd32(c, rec.wrapping_add(CELL_HEIGHT));
                c.g[T0][0] = sx(cell_h);
                c.g[T1][0] = 0;
                c.g[T2][0] = 0;
                c.g[T3][0] = 0;
                nth += 1;
                cell = cell.wrapping_add(1);
                lend(c, 0x10, |c, buf| {
                    wr32(c, buf, 0);
                    wr32(c, buf.wrapping_add(8), 0);
                    gvcall(
                        c,
                        device,
                        DEVICE_VTABLE,
                        DEVICE_SLOT_UPLOAD,
                        &[texture, data, cell_w],
                    )
                })?;
                let strip_h = rd32(c, heights);
                let count = rd32(c, this.wrapping_add(S_STRIPS)) as i32;
                heights = heights.wrapping_add(4);
                row = row.wrapping_add(strip_h);
                if nth >= count {
                    break;
                }
            }
        }
        col = next;
    }
    call_vd_texture_sink_draw_frame(c, this)?;
    Ok(())
}

/// `void VD_TextureSink_Redraw(VD_TextureSink* self)` (0x254da0, the C++ `ReDraw`):
/// `VD_TextureSink_DrawFrame`, the argument registers passing through.
pub fn vd_texture_sink_redraw(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, DRAW_FRAME, a)
}

/// `void* VD_Alloc(size_t size)` (0x255670) and `VD_Alloc_2` (0x2556b0, the C++ `operator
/// new`/`new[]`): the decoder's allocator hook with the sink class name, the size, and the
/// table's memory type.
pub fn vd_alloc(c: &mut Cpu, size: u32) -> R<u32> {
    let mem_dir = rd32(c, RCMP_SYS.wrapping_add(RCMP_MEM_DIR));
    let alloc = rd32(c, RCMP_SYS.wrapping_add(RCMP_ALLOC));
    c.g[T0][0] = sx(mem_dir);
    gcall(c, alloc, [SINK_NAME, size, 0, 0])
}

/// `void VD_Free(void* p)` (0x255750, the C++ `operator delete`): the decoder's free hook; the
/// argument registers pass through.
pub fn vd_free(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    let free = rd32(c, RCMP_SYS.wrapping_add(RCMP_FREE));
    gcall(c, free, a)
}

// --- Register adapters of the second list. -------------------------------------------------------

fn args4(c: &Cpu) -> [u32; 4] {
    [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)]
}

fn a_c_dsock_channel_base_ctor(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_ctor)
}

fn e_c_dsock_channel_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_dsock_channel_base_ctor(c, a.w(0))))
}

fn a_vd_sink_base_dtor(c: &mut Cpu) {
    adapt(c, e_vd_sink_base_dtor)
}

fn e_vd_sink_base_dtor(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    vd_sink_base_dtor(c, a)?;
    Ok(Out::VOID)
}

fn a_c_d_sock_channel_base_dtor(c: &mut Cpu) {
    adapt(c, e_c_d_sock_channel_base_dtor)
}

fn e_c_d_sock_channel_base_dtor(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_d_sock_channel_base_dtor(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_set_open(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_set_open)
}

fn e_c_dsock_channel_set_open(c: &mut Cpu, a: &Args) -> Done {
    c_dsock_channel_set_open(c, a.w(0));
    Ok(Out::VOID)
}

fn a_c_dsock_channel_reset_state(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_reset_state)
}

fn e_c_dsock_channel_reset_state(c: &mut Cpu, a: &Args) -> Done {
    c_dsock_channel_reset_state(c, a.w(0));
    Ok(Out::VOID)
}

fn a_vid_engine_player_reopen(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, p, a2, a3] = args4(c);
    let r = vid_engine_player_reopen(c, this, p, a2, a3);
    done(c, ra, r);
}

fn a_vid_engine_player_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, p, a2, a3] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    let r = vid_engine_player_open(c, this, p, a2, a3);
    done(c, ra, r);
}

fn a_vid_engine_player_render(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_render)
}

fn e_vid_engine_player_render(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_render(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_vid_engine_mem_free(c: &mut Cpu) {
    adapt(c, e_vid_engine_mem_free)
}

fn e_vid_engine_mem_free(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(vid_engine_mem_free(c, a)?))
}

fn a_debug_printf_stub(c: &mut Cpu) {
    adapt(c, e_debug_printf_stub)
}

fn e_debug_printf_stub(c: &mut Cpu, a: &Args) -> Done {
    let v = debug_printf_stub(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_vid_engine_player_global_ctors(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_global_ctors)
}

fn e_vid_engine_player_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    vid_engine_player_global_ctors(c)?;
    Ok(Out::VOID)
}

fn a_vd_texture_sink_set_frame_rate(c: &mut Cpu) {
    let (a, b) = (farg(c, 0).0, farg(c, 1).0);
    vd_texture_sink_set_frame_rate(c, arg(c, 0), a, b);
    ret(c);
}

fn a_vd_texture_sink_ctor(c: &mut Cpu) {
    adapt(c, e_vd_texture_sink_ctor)
}

fn e_vd_texture_sink_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vd_texture_sink_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_vd_texture_sink_draw_frame(c: &mut Cpu) {
    adapt(c, e_vd_texture_sink_draw_frame)
}

fn e_vd_texture_sink_draw_frame(c: &mut Cpu, a: &Args) -> Done {
    vd_texture_sink_draw_frame(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vd_texture_sink_upload_frame(c: &mut Cpu) {
    adapt(c, e_vd_texture_sink_upload_frame)
}

fn e_vd_texture_sink_upload_frame(c: &mut Cpu, a: &Args) -> Done {
    vd_texture_sink_upload_frame(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_vd_texture_sink_redraw(c: &mut Cpu) {
    adapt(c, e_vd_texture_sink_redraw)
}

fn e_vd_texture_sink_redraw(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(vd_texture_sink_redraw(c, a)?))
}

fn a_vd_alloc(c: &mut Cpu) {
    adapt(c, e_vd_alloc)
}

fn e_vd_alloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vd_alloc(c, a.w(0))?))
}

fn a_vd_free(c: &mut Cpu) {
    adapt(c, e_vd_free)
}

fn e_vd_free(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(vd_free(c, a)?))
}

// --- Third list: the DirtySock channel, the video free hook and the blocking play loop. ----------

/// `sprintf(buf, fmt, ...)`.
const SPRINTF: u32 = 0x0041_7828;
/// `EA_MemCopy(dst, src, n)`.
const EA_MEM_COPY: u32 = 0x003e_6574;
/// `NetGameLinkRecv(link, buf, n)`, `NetGameLinkSend(link, buf, n)`, `NetGameLinkCreate(conn,
/// 0, port)`, `NetGameLinkDestroy(link)`, `NetGameLinkStatus(link)`.
const NET_GAME_LINK_RECV: u32 = 0x003e_6b10;
const NET_GAME_LINK_SEND: u32 = 0x003e_6c80;
const NET_GAME_LINK_CREATE: u32 = 0x003e_66f0;
const NET_GAME_LINK_DESTROY: u32 = 0x003e_67f8;
const NET_GAME_LINK_STATUS: u32 = 0x003e_6958;
/// `NetGameUtilCreate()`, `NetGameUtilConnect(util, mode, addr)`, `NetGameUtilDestroy(util)`,
/// `NetGameUtilComplete(util)`.
const NET_GAME_UTIL_CREATE: u32 = 0x003e_6e08;
const NET_GAME_UTIL_CONNECT: u32 = 0x003e_6f40;
const NET_GAME_UTIL_DESTROY: u32 = 0x003e_6e70;
const NET_GAME_UTIL_COMPLETE: u32 = 0x003e_6fc8;
/// `EATimer_ServiceCallbacks(0)` and `EAThread_Yield(0)` (the C++ `SYNCTASK_run`, `func_003E5398`).
const TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
const THREAD_YIELD: u32 = 0x003e_5398;
/// The channel's own functions, called by address.
const DSOCK_BASE_CTOR: u32 = 0x0025_57e0;
const DSOCK_BASE_DTOR: u32 = 0x0025_5800;
const DSOCK_SET_OPEN: u32 = 0x0025_5830;
const DSOCK_RESET_STATE: u32 = 0x0025_5840;
const DSOCK_DISCONNECT: u32 = 0x0025_6998;
const DSOCK_UPDATE_CONNECTING: u32 = 0x0025_6a58;
const DSOCK_UPDATE_CONNECTED: u32 = 0x0025_6aa8;

/// `cDSockChannel_vtbl` (the derived class' vtable).
const VTABLE_DSOCK_CHANNEL: u32 = 0x0048_12d0;
/// The `connect`/`listen` address format string.
const DSOCK_ADDRESS_FORMAT: u32 = 0x0048_0448;
/// Small-data floats (`gp - 0x4b84`, `gp - 0x4b80`, `gp - 0x4b7c`): `0.1f`, the millisecond
/// scale `0.001f` and the smoothing factor `0.2f`.
const DSOCK_LATENCY_INIT: u32 = 0x0049_e56c;
const DSOCK_MS_TO_S: u32 = 0x0049_e570;
const DSOCK_LATENCY_KEEP: u32 = 0x0049_e574;
const FOUR: u32 = 0x4080_0000;

/// The channel's fields (`cDSockChannel`, the C++ names): the open flag at `+0` and the error
/// word at `+4` belong to the base class; `+8` is the vtable.
const CH_ERROR: u32 = 0x4;
const CH_VTABLE: u32 = 0x8;
const CH_STATE: u32 = 0xc;
const CH_LATENCY: u32 = 0x10;
const CH_PACKET_ERROR: u32 = 0x14;
const CH_GAME_UTIL: u32 = 0x18;
const CH_GAME_LINK: u32 = 0x1c;
/// Vtable slot 2: `disconnect`.
const CH_SLOT_DISCONNECT: u32 = 2;
/// The states (`cDSockChannel::mState`).
const CH_CLOSED: u32 = 0;
const CH_CONNECTING: u32 = 1;
const CH_CONNECTED: u32 = 2;
const CH_TIMED_OUT: u32 = 3;
const CH_PACKET_ERROR_STATE: u32 = 4;
/// `NetGameLinkStatus` result: the tick, the late time, the last receive, the open byte.
const LS_TICK: u32 = 0x0;
const LS_LATE: u32 = 0xc;
const LS_RCVD_LAST: u32 = 0x20;
const LS_IS_OPEN: u32 = 0x45;
/// The tick gap after which the link counts as lost.
const LINK_TIMEOUT: i32 = 30000;
/// A game packet's kind byte (`+2`), its length byte (`+3`) and its payload (`+4`).
const PACKET_KIND: u32 = 0x2;
const PACKET_LEN: u32 = 0x3;
const PACKET_PAYLOAD: u32 = 0x4;
const PACKET_GAME: u32 = 5;
/// `NetGameLinkCreate`'s buffer size argument.
const LINK_BUFFER: u32 = 0x237c;
/// `NetGameUtilConnect`'s modes: listen, connect.
const UTIL_LISTEN: u32 = 0x101;
const UTIL_CONNECT: u32 = 0x102;
/// The render device's slot 20, called once per turn of the blocking play loop.
const DEVICE_SLOT_SERVICE: u32 = 20;

/// `void VD_Free_2(void* p)` (0x255778): as [`vd_free`] (a second copy of the function).
pub fn vd_free_2(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    vd_free(c, a)
}

/// `void VD_GlobalCtors(void)` (0x2557c0): the video static initializer with `(1, 0xffff)`
/// (`a2`, `a3` pass through).
pub fn vd_global_ctors(c: &mut Cpu, _a: [u32; 4]) -> R<()> {
    call_vd_static_init(c, 1, 0xffff)?;
    Ok(())
}

/// `cDSockChannel* cDSockChannel_ctor(cDSockChannel* self)` (0x256698): base-construct, the
/// derived vtable, the initial latency (0.1 s) and the state, utility, link and packet-error
/// words cleared; the result is `self`.
pub fn c_dsock_channel_ctor(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    let this = a[0];
    gcall(c, DSOCK_BASE_CTOR, a)?;
    let latency = rd32(c, DSOCK_LATENCY_INIT);
    wr32(c, this.wrapping_add(CH_VTABLE), VTABLE_DSOCK_CHANNEL);
    wr32(c, this.wrapping_add(CH_LATENCY), latency);
    wr32(c, this.wrapping_add(CH_STATE), 0);
    wr32(c, this.wrapping_add(CH_GAME_UTIL), 0);
    wr32(c, this.wrapping_add(CH_GAME_LINK), 0);
    wr32(c, this.wrapping_add(CH_PACKET_ERROR), 0);
    Ok(this)
}

/// `void cDSockChannel_dtor(cDSockChannel* self, int flags)` (0x2566e8): the derived vtable,
/// `disconnect`, then the base destructor (which frees the block on bit 0 of `flags`). The
/// argument registers pass through.
pub fn c_dsock_channel_dtor(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    wr32(c, a[0].wrapping_add(CH_VTABLE), VTABLE_DSOCK_CHANNEL);
    gcall(c, DSOCK_DISCONNECT, a)?;
    gcall(c, DSOCK_BASE_DTOR, a)?;
    Ok(())
}

/// `int cDSockChannel_Recv(cDSockChannel* self, void* dst, int maxlen)` (0x256730, the C++
/// `readPacket`): only while connected, pull packets off the link one at a time: a game packet
/// (kind 5) with a nonzero length that fits is copied to `dst` and its length returned; one
/// that is empty or too long is dropped; a packet of another kind sets the packet-error word
/// and ends with 0, and so does an empty link.
pub fn c_dsock_channel_recv(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    let [this, dst, maxlen, a3] = a;
    if rd32(c, this.wrapping_add(CH_STATE)) != CH_CONNECTED {
        return Ok(0);
    }
    lend(c, 0x170, |c, buf| {
        loop {
            let link = rd32(c, this.wrapping_add(CH_GAME_LINK));
            let n = gcall(c, NET_GAME_LINK_RECV, [link, buf, 1, a3])?;
            if (n as i32) <= 0 {
                return Ok(0);
            }
            if c.lbu(buf.wrapping_add(PACKET_KIND)) as u32 != PACKET_GAME {
                wr32(c, this.wrapping_add(CH_PACKET_ERROR), 1);
                return Ok(0);
            }
            let len = c.lbu(buf.wrapping_add(PACKET_LEN)) as u32;
            if len == 0 || (maxlen as i32) < len as i32 {
                continue;
            }
            gcall(
                c,
                EA_MEM_COPY,
                [dst, buf.wrapping_add(PACKET_PAYLOAD), len, a3],
            )?;
            return Ok(len);
        }
    })
}

/// `int cDSockChannel_Send(cDSockChannel* self, void* src, int len)` (0x2567e0, the C++
/// `writePacket`): only while connected with no error word set and `len > 0`, wrap `len` bytes
/// in a game packet and hand it to the link; nonzero when the link took it.
pub fn c_dsock_channel_send(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    let [this, src, len, _] = a;
    if rd32(c, this.wrapping_add(CH_STATE)) != CH_CONNECTED {
        return Ok(0);
    }
    if rd32(c, this.wrapping_add(CH_ERROR)) != 0 {
        return Ok(0);
    }
    if (len as i32) <= 0 {
        return Ok(0);
    }
    lend(c, 0x140, |c, buf| {
        c.sb(buf.wrapping_add(PACKET_KIND), PACKET_GAME as u64);
        c.sb(buf.wrapping_add(PACKET_LEN), len as u64);
        gcall(
            c,
            EA_MEM_COPY,
            [buf.wrapping_add(PACKET_PAYLOAD), src, len, len],
        )?;
        let link = rd32(c, this.wrapping_add(CH_GAME_LINK));
        let sent = gcall(c, NET_GAME_LINK_SEND, [link, buf, 1, len])?;
        Ok((0 < sent as i32) as u32)
    })
}

/// The shared body of `listen` and `connect`: the virtual `disconnect`, `SetOpen`, a fresh
/// utility object and, when there is one, the address text `addr:port:port` handed to
/// `NetGameUtilConnect` with `mode`; the state becomes connecting.
fn open_channel(c: &mut Cpu, a: [u32; 4], mode: u32) -> R<()> {
    let [this, addr, port, a3] = a;
    let n = port & 0xffff;
    gvcall(c, this, CH_VTABLE, CH_SLOT_DISCONNECT, &[addr, port, a3])?;
    gcall(c, DSOCK_SET_OPEN, a)?;
    let util = gcall(c, NET_GAME_UTIL_CREATE, a)?;
    wr32(c, this.wrapping_add(CH_GAME_UTIL), util);
    if util != 0 {
        lend(c, 0x140, |c, buf| -> R<()> {
            // The fifth argument.
            c.g[T0][0] = sx(n);
            gcall(c, SPRINTF, [buf, DSOCK_ADDRESS_FORMAT, addr, n])?;
            gcall(c, NET_GAME_UTIL_CONNECT, [util, mode, buf, n])?;
            Ok(())
        })?;
        wr32(c, this.wrapping_add(CH_STATE), CH_CONNECTING);
    }
    Ok(())
}

/// `void cDSockChannel_Listen(cDSockChannel* self, int addr, int port)` (0x256860).
pub fn c_dsock_channel_listen(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    open_channel(c, a, UTIL_LISTEN)
}

/// `void cDSockChannel_Connect(cDSockChannel* self, int addr, int port)` (0x2568f8): the error
/// word cleared, then as `listen` with the connect mode.
pub fn c_dsock_channel_connect(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    wr32(c, a[0].wrapping_add(CH_ERROR), 0);
    open_channel(c, a, UTIL_CONNECT)
}

/// `void cDSockChannel_Disconnect(cDSockChannel* self)` (0x256998): for an open channel,
/// reset the base state, destroy the link and the utility object (clearing their words) and
/// close it. The argument registers pass through to the callees.
pub fn c_dsock_channel_disconnect(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    let [this, a1, a2, a3] = a;
    if rd32(c, this.wrapping_add(CH_STATE)) == CH_CLOSED {
        return Ok(());
    }
    gcall(c, DSOCK_RESET_STATE, a)?;
    let link = rd32(c, this.wrapping_add(CH_GAME_LINK));
    if link != 0 {
        gcall(c, NET_GAME_LINK_DESTROY, [link, a1, a2, a3])?;
        wr32(c, this.wrapping_add(CH_GAME_LINK), 0);
    }
    let util = rd32(c, this.wrapping_add(CH_GAME_UTIL));
    if util != 0 {
        gcall(c, NET_GAME_UTIL_DESTROY, [util, a1, a2, a3])?;
        wr32(c, this.wrapping_add(CH_GAME_UTIL), 0);
    }
    wr32(c, this.wrapping_add(CH_STATE), CH_CLOSED);
    Ok(())
}

/// `void cDSockChannel_Update(cDSockChannel* self)` (0x256a00): connecting runs
/// `UpdateConnecting`, connected runs `UpdateConnected`; the other states do nothing.
pub fn c_dsock_channel_update(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    let this = a[0];
    let call = [this, this, a[2], a[3]];
    match rd32(c, this.wrapping_add(CH_STATE)) {
        CH_CONNECTING => gcall(c, DSOCK_UPDATE_CONNECTING, call)?,
        CH_CONNECTED => gcall(c, DSOCK_UPDATE_CONNECTED, call)?,
        _ => 0,
    };
    Ok(())
}

/// `void cDSockChannel_UpdateConnecting(cDSockChannel* self)` (0x256a58): when the utility
/// object has completed a connection, make the game link on it; a link makes the channel
/// connected.
pub fn c_dsock_channel_update_connecting(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    let [this, a1, a2, a3] = a;
    let util = rd32(c, this.wrapping_add(CH_GAME_UTIL));
    let conn = gcall(c, NET_GAME_UTIL_COMPLETE, [util, a1, a2, a3])?;
    if conn != 0 {
        let link = gcall(c, NET_GAME_LINK_CREATE, [conn, 0, LINK_BUFFER, a3])?;
        wr32(c, this.wrapping_add(CH_GAME_LINK), link);
        if link != 0 {
            wr32(c, this.wrapping_add(CH_STATE), CH_CONNECTED);
        }
    }
    Ok(())
}

/// `void cDSockChannel_UpdateConnected(cDSockChannel* self)` (0x256aa8): from the link's
/// status: a tick more than 30000 past the last receive times the channel out (state 3), a
/// closed link disconnects (virtual slot 2), both with the error word set; otherwise the
/// latency becomes `(4 * latency + min(late * 0.001, 1)) * 0.2` (PS2 float rules). A pending
/// packet error then sets state 4 and the error word.
pub fn c_dsock_channel_update_connected(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    let [this, a1, a2, a3] = a;
    let link = rd32(c, this.wrapping_add(CH_GAME_LINK));
    let status = gcall(c, NET_GAME_LINK_STATUS, [link, a1, a2, a3])?;
    if status != 0 {
        let tick = rd32(c, status.wrapping_add(LS_TICK));
        let last = rd32(c, status.wrapping_add(LS_RCVD_LAST));
        if tick.wrapping_sub(last) as i32 > LINK_TIMEOUT {
            wr32(c, this.wrapping_add(CH_ERROR), 1);
            wr32(c, this.wrapping_add(CH_STATE), CH_TIMED_OUT);
            return Ok(());
        }
        if c.lbu(status.wrapping_add(LS_IS_OPEN)) == 0 {
            gvcall(c, this, CH_VTABLE, CH_SLOT_DISCONNECT, &[a1, a2, a3])?;
            wr32(c, this.wrapping_add(CH_ERROR), 1);
            return Ok(());
        }
        let late = word_to_float(rd32(c, status.wrapping_add(LS_LATE)));
        let mut seconds = late * FpuF32(rd32(c, DSOCK_MS_TO_S));
        let one = FpuF32(ONE);
        if one.lt(seconds) {
            seconds = one;
        }
        let latency = FpuF32(rd32(c, this.wrapping_add(CH_LATENCY)));
        let smoothed = (latency * FpuF32(FOUR) + seconds) * FpuF32(rd32(c, DSOCK_LATENCY_KEEP));
        wr32(c, this.wrapping_add(CH_LATENCY), smoothed.0);
    }
    if rd32(c, this.wrapping_add(CH_PACKET_ERROR)) != 0 {
        wr32(c, this.wrapping_add(CH_ERROR), 1);
        wr32(c, this.wrapping_add(CH_STATE), CH_PACKET_ERROR_STATE);
    }
    Ok(())
}

/// `float cDSockChannel_v05(cDSockChannel* self)` (0x256ba8, the C++ `getLatency`): the
/// smoothed latency, as float bits.
pub fn dsock_channel_v05(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(CH_LATENCY))
}

/// `void cDSockChannel_BaseUpdate(self)` (0x267dc8): the base class' `update` does nothing.
pub fn c_dsock_channel_base_update(_c: &mut Cpu, _this: u32) {}

/// `int cDSockChannel_BaseIsConnected(self)` (0x267dd0): 0.
pub fn c_dsock_channel_base_is_connected(_c: &mut Cpu, _this: u32) -> u32 {
    0
}

/// `int cDSockChannel_Base_v06(self)` (0x267de8): 0.
pub fn c_dsock_channel_base_v06(_c: &mut Cpu, _this: u32) -> u32 {
    0
}

/// `int cDSockChannel_BaseRecv(self, dst, maxlen)` (0x267df0): nothing to read, 0.
pub fn c_dsock_channel_base_recv(_c: &mut Cpu, _a: [u32; 4]) -> u32 {
    0
}

/// `int cDSockChannel_BaseSend(self, src, len)` (0x267df8): nothing sent, 0.
pub fn c_dsock_channel_base_send(_c: &mut Cpu, _a: [u32; 4]) -> u32 {
    0
}

/// `int cDSockChannel_v06(self)` (0x267e10): 1 (a connected-type query).
pub fn c_dsock_channel_v06(_c: &mut Cpu, _this: u32) -> u32 {
    1
}

/// `void VidEnginePlayer_PlayBlocking(VidEnginePlayer* self)` (0x253748, the C++
/// `cMoviePlayer::syncPlay`): with a decoder, start playback, then turn until the movie is
/// finished: the sink's redraw (slot 5, when a redraw is wanted) or frame call (slot 4, with
/// the current frame), the device's service slot, the timer callbacks and a thread yield, then
/// the frame check (a due frame calls the sink's slot 6 and decodes the next frame at the
/// playback time) or, with no frame left, the decoder's audio-done word. At the end the
/// new-frame word is cleared.
///
/// Each turn lets machine time pass (the audio finishes over time) and halts after the usual
/// bound. The argument registers the old body left set (`a1`) pass to the callees.
pub fn vid_engine_player_play_blocking(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(P_AV_PLAYER)) == 0 {
        return Ok(());
    }
    call_vid_engine_player_start_playback(c, this)?;
    let mut rounds = 0;
    loop {
        let sink = rd32(c, this.wrapping_add(P_SINK));
        if rd32(c, this.wrapping_add(P_REDRAW)) != 0 {
            gvcall(c, sink, SINK_VTABLE, SINK_SLOT_REDRAW, &[sink])?;
        } else {
            let frame = rd32(c, this.wrapping_add(P_FRAME));
            gvcall(c, sink, SINK_VTABLE, SINK_SLOT_FRAME, &[frame, sink])?;
        }
        let device = rd32(c, GRAPHICS_MAN);
        gvcall(c, device, DEVICE_VTABLE, DEVICE_SLOT_SERVICE, &[device])?;
        gcall(c, TIMER_SERVICE_CALLBACKS, [0, device])?;
        gcall(c, THREAD_YIELD, [0, device])?;
        let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
        let mut a1 = device;
        if gcall(c, AV_PLAYER_IS_FRAME_DUE, [av, device])? == 0 {
            wr32(c, this.wrapping_add(P_REDRAW), 1);
        } else {
            let sink = rd32(c, this.wrapping_add(P_SINK));
            gvcall(c, sink, SINK_VTABLE, SINK_SLOT_UPDATE, &[sink])?;
            a1 = sink;
            let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
            // The playback time is the float argument.
            c.f[12] = rd32(c, av.wrapping_add(AV_TIME));
            let frame = gcall(c, AV_PLAYER_DECODE_FRAME, [av, sink])?;
            wr32(c, this.wrapping_add(P_FRAME), frame);
            wr32(c, this.wrapping_add(P_REDRAW), 0);
        }
        let finished = if rd32(c, this.wrapping_add(P_FRAME)) != 0 {
            rd32(c, this.wrapping_add(P_FINISHED))
        } else {
            wr32(c, this.wrapping_add(P_REDRAW), 1);
            let av = rd32(c, this.wrapping_add(P_AV_PLAYER));
            let done = gcall(c, AV_PLAYER_IS_AUDIO_DONE, [av, a1])?;
            wr32(c, this.wrapping_add(P_FINISHED), done);
            rd32(c, this.wrapping_add(P_FINISHED))
        };
        if finished != 0 {
            wr32(c, this.wrapping_add(P_NEW_FRAME), 0);
            return Ok(());
        }
        wait_round(
            c,
            &mut rounds,
            "VidEnginePlayer_PlayBlocking: the movie never finished",
        )?;
    }
}

// --- Register adapters of the third list. ----------------------------------------------------------

fn a_vd_free_2(c: &mut Cpu) {
    adapt(c, e_vd_free_2)
}

fn e_vd_free_2(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(vd_free_2(c, a)?))
}

fn a_vd_global_ctors(c: &mut Cpu) {
    adapt(c, e_vd_global_ctors)
}

fn e_vd_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    vd_global_ctors(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_ctor(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_ctor)
}

fn e_c_dsock_channel_ctor(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(c_dsock_channel_ctor(c, a)?))
}

fn a_c_dsock_channel_dtor(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_dtor)
}

fn e_c_dsock_channel_dtor(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_dtor(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_recv(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_recv)
}

fn e_c_dsock_channel_recv(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(c_dsock_channel_recv(c, a)?))
}

fn a_c_dsock_channel_send(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_send)
}

fn e_c_dsock_channel_send(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(c_dsock_channel_send(c, a)?))
}

fn a_c_dsock_channel_listen(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_listen)
}

fn e_c_dsock_channel_listen(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_listen(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_connect(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_connect)
}

fn e_c_dsock_channel_connect(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_connect(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_disconnect(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_disconnect)
}

fn e_c_dsock_channel_disconnect(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_disconnect(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_update(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_update)
}

fn e_c_dsock_channel_update(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_update(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_update_connecting(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_update_connecting)
}

fn e_c_dsock_channel_update_connecting(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_update_connecting(c, a)?;
    Ok(Out::VOID)
}

fn a_c_dsock_channel_update_connected(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_update_connected)
}

fn e_c_dsock_channel_update_connected(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    c_dsock_channel_update_connected(c, a)?;
    Ok(Out::VOID)
}

fn a_dsock_channel_v05(c: &mut Cpu) {
    let bits = dsock_channel_v05(c, arg(c, 0));
    c.f[0] = bits;
    ret(c);
}

fn a_c_dsock_channel_base_update(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_update)
}

fn e_c_dsock_channel_base_update(c: &mut Cpu, a: &Args) -> Done {
    c_dsock_channel_base_update(c, a.w(0));
    Ok(Out::VOID)
}

fn a_c_dsock_channel_base_is_connected(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_is_connected)
}

fn e_c_dsock_channel_base_is_connected(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_dsock_channel_base_is_connected(c, a.w(0))))
}

fn a_c_dsock_channel_base_v06(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_v06)
}

fn e_c_dsock_channel_base_v06(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_dsock_channel_base_v06(c, a.w(0))))
}

fn a_c_dsock_channel_base_recv(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_recv)
}

fn e_c_dsock_channel_base_recv(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(c_dsock_channel_base_recv(c, a)))
}

fn a_c_dsock_channel_base_send(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_send)
}

fn e_c_dsock_channel_base_send(c: &mut Cpu, _: &Args) -> Done {
    let a = args4(c);
    Ok(Out::word(c_dsock_channel_base_send(c, a)))
}

fn a_c_dsock_channel_v06(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_v06)
}

fn e_c_dsock_channel_v06(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_dsock_channel_v06(c, a.w(0))))
}

fn a_vid_engine_player_play_blocking(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_play_blocking)
}

fn e_vid_engine_player_play_blocking(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_play_blocking(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- The video colour tables (list 4). -----------------------------------------------------

/// `MEM_AllocNamedAlignedHook(name, size, align, hdr, flags, abort)`.
const ALLOC_NAMED_ALIGNED_HOOK: u32 = 0x0025_2f60;
/// The minimum alignment of the movie allocator.
const MOVIE_ALIGN: u32 = 0x40;

/// The priority the static constructors run at (`INIT_PRIORITY_DEFAULT`).
const STATIC_INIT_PRIORITY: u32 = 0xffff;

/// Where a colour-table word comes from: a word of the float literal pool (`gp - offset`), or a
/// constant (`1.0f`, `0.5f`, `0.0f`).
#[derive(Clone, Copy)]
enum Src {
    Pool(u32),
    Word(u32),
}

/// The stores of `VidEnginePlayer_StaticInit`: (address, source), in the compiled order.
const PLAYER_COLOURS: [(u32, Src); 224] = [
    (0x4d2548, Src::Pool(0x4dac)),
    (0x4d2558, Src::Pool(0x4da8)),
    (0x4d2568, Src::Pool(0x4da4)),
    (0x4d2574, Src::Pool(0x4da0)),
    (0x4d2578, Src::Pool(0x4d9c)),
    (0x4d2588, Src::Pool(0x4d98)),
    (0x4d2598, Src::Pool(0x4d94)),
    (0x4d25a4, Src::Pool(0x4d90)),
    (0x4d25a8, Src::Pool(0x4d8c)),
    (0x4d25b8, Src::Pool(0x4d88)),
    (0x4d2538, Src::Word(0x3f800000)),
    (0x4d2544, Src::Word(0x3f000000)),
    (0x4d2554, Src::Word(0x0)),
    (0x4d2564, Src::Word(0x0)),
    (0x4d256c, Src::Pool(0x4d84)),
    (0x4d2570, Src::Pool(0x4d80)),
    (0x4d257c, Src::Pool(0x4d7c)),
    (0x4d2580, Src::Pool(0x4d78)),
    (0x4d2584, Src::Word(0x0)),
    (0x4d2594, Src::Word(0x0)),
    (0x4d259c, Src::Pool(0x4d74)),
    (0x4d25a0, Src::Pool(0x4d70)),
    (0x4d25ac, Src::Pool(0x4d6c)),
    (0x4d25b4, Src::Word(0x3f800000)),
    (0x4d253c, Src::Word(0x3f800000)),
    (0x4d2540, Src::Word(0x3f800000)),
    (0x4d254c, Src::Word(0x3f800000)),
    (0x4d2550, Src::Word(0x3f800000)),
    (0x4d255c, Src::Word(0x3f800000)),
    (0x4d2560, Src::Word(0x3f800000)),
    (0x4d258c, Src::Word(0x3f800000)),
    (0x4d2590, Src::Word(0x3f800000)),
    (0x4d25b0, Src::Word(0x3f800000)),
    (0x4d25bc, Src::Pool(0x4d68)),
    (0x4d25c8, Src::Pool(0x4d64)),
    (0x4d25d4, Src::Pool(0x4d60)),
    (0x4d2604, Src::Pool(0x4d5c)),
    (0x4d25c0, Src::Pool(0x4d58)),
    (0x4d25c4, Src::Word(0x0)),
    (0x4d25cc, Src::Pool(0x4d54)),
    (0x4d25d0, Src::Pool(0x4d50)),
    (0x4d25d8, Src::Word(0x3f800000)),
    (0x4d25e4, Src::Word(0x3f800000)),
    (0x4d25e8, Src::Word(0x3f800000)),
    (0x4d25f4, Src::Word(0x0)),
    (0x4d25f8, Src::Word(0x3f800000)),
    (0x4d2600, Src::Pool(0x4d4c)),
    (0x4d2608, Src::Word(0x3f800000)),
    (0x4d2614, Src::Word(0x3f800000)),
    (0x4d2618, Src::Word(0x3f800000)),
    (0x4d2624, Src::Word(0x3f800000)),
    (0x4d2628, Src::Word(0x3f800000)),
    (0x4d2634, Src::Word(0x0)),
    (0x4d2638, Src::Word(0x3f800000)),
    (0x4d25dc, Src::Word(0x3f800000)),
    (0x4d25e0, Src::Word(0x3f800000)),
    (0x4d25ec, Src::Word(0x0)),
    (0x4d25f0, Src::Word(0x0)),
    (0x4d25fc, Src::Pool(0x4d5c)),
    (0x4d260c, Src::Word(0x3f800000)),
    (0x4d2610, Src::Word(0x3f800000)),
    (0x4d261c, Src::Word(0x3f800000)),
    (0x4d2620, Src::Word(0x3f800000)),
    (0x4d262c, Src::Word(0x0)),
    (0x4d2630, Src::Word(0x0)),
    (0x4d263c, Src::Word(0x0)),
    (0x4d2640, Src::Word(0x0)),
    (0x4d2644, Src::Word(0x0)),
    (0x4d2684, Src::Word(0x3f000000)),
    (0x4d2694, Src::Pool(0x4d48)),
    (0x4d26a8, Src::Pool(0x4d44)),
    (0x4d2648, Src::Word(0x3f800000)),
    (0x4d2654, Src::Word(0x3f800000)),
    (0x4d2658, Src::Word(0x3f800000)),
    (0x4d2664, Src::Word(0x3f000000)),
    (0x4d2668, Src::Word(0x3f800000)),
    (0x4d2674, Src::Word(0x3f000000)),
    (0x4d2678, Src::Word(0x3f800000)),
    (0x4d2688, Src::Word(0x3f800000)),
    (0x4d268c, Src::Pool(0x4d38)),
    (0x4d2690, Src::Pool(0x4d40)),
    (0x4d2698, Src::Word(0x3f800000)),
    (0x4d26a0, Src::Pool(0x4d3c)),
    (0x4d26a4, Src::Word(0x0)),
    (0x4d26ac, Src::Pool(0x4d34)),
    (0x4d26b0, Src::Pool(0x4d30)),
    (0x4d26b4, Src::Word(0x0)),
    (0x4d26b8, Src::Word(0x3f800000)),
    (0x4d26c4, Src::Word(0x3f800000)),
    (0x4d26c8, Src::Word(0x3f800000)),
    (0x4d264c, Src::Word(0x3f800000)),
    (0x4d2650, Src::Word(0x3f800000)),
    (0x4d265c, Src::Word(0x3f000000)),
    (0x4d2660, Src::Word(0x3f800000)),
    (0x4d266c, Src::Word(0x3f000000)),
    (0x4d2670, Src::Word(0x3f800000)),
    (0x4d267c, Src::Word(0x3f000000)),
    (0x4d2680, Src::Word(0x3f800000)),
    (0x4d269c, Src::Word(0x3f800000)),
    (0x4d26bc, Src::Word(0x3f800000)),
    (0x4d26c0, Src::Word(0x3f800000)),
    (0x4d26cc, Src::Word(0x3f800000)),
    (0x4d26f4, Src::Pool(0x4d2c)),
    (0x4d2714, Src::Pool(0x4d28)),
    (0x4d26d0, Src::Pool(0x4d14)),
    (0x4d26d4, Src::Word(0x0)),
    (0x4d26d8, Src::Word(0x3f800000)),
    (0x4d26e0, Src::Pool(0x4d0c)),
    (0x4d26dc, Src::Pool(0x4d10)),
    (0x4d26e4, Src::Word(0x0)),
    (0x4d26e8, Src::Word(0x3f800000)),
    (0x4d26ec, Src::Pool(0x4d08)),
    (0x4d26f0, Src::Pool(0x4d18)),
    (0x4d26f8, Src::Word(0x3f800000)),
    (0x4d2700, Src::Pool(0x4d04)),
    (0x4d2704, Src::Word(0x3f800000)),
    (0x4d2708, Src::Word(0x3f800000)),
    (0x4d270c, Src::Pool(0x4d24)),
    (0x4d2718, Src::Word(0x3f800000)),
    (0x4d2724, Src::Word(0x3f800000)),
    (0x4d2728, Src::Word(0x3f800000)),
    (0x4d2734, Src::Word(0x3f800000)),
    (0x4d2738, Src::Word(0x3f800000)),
    (0x4d273c, Src::Pool(0x4d20)),
    (0x4d2740, Src::Pool(0x4d1c)),
    (0x4d2744, Src::Word(0x0)),
    (0x4d2748, Src::Word(0x3f800000)),
    (0x4d26fc, Src::Pool(0x4d00)),
    (0x4d2710, Src::Word(0x3f800000)),
    (0x4d271c, Src::Word(0x3f800000)),
    (0x4d2720, Src::Word(0x3f800000)),
    (0x4d272c, Src::Word(0x3f800000)),
    (0x4d2730, Src::Word(0x3f800000)),
    (0x4d274c, Src::Word(0x3f800000)),
    (0x4d2750, Src::Word(0x3f800000)),
    (0x4d2754, Src::Word(0x3f800000)),
    (0x4d2788, Src::Pool(0x4cfc)),
    (0x4d27a4, Src::Pool(0x4cf8)),
    (0x4d27b4, Src::Pool(0x4cf4)),
    (0x4d27d4, Src::Pool(0x4cf0)),
    (0x4d2758, Src::Word(0x3f800000)),
    (0x4d275c, Src::Pool(0x4cec)),
    (0x4d2764, Src::Word(0x0)),
    (0x4d2768, Src::Word(0x3f800000)),
    (0x4d2774, Src::Word(0x3f800000)),
    (0x4d2778, Src::Word(0x3f800000)),
    (0x4d2784, Src::Word(0x0)),
    (0x4d2794, Src::Word(0x0)),
    (0x4d2798, Src::Word(0x3f800000)),
    (0x4d279c, Src::Pool(0x4ce8)),
    (0x4d27a0, Src::Pool(0x4ce4)),
    (0x4d27a8, Src::Word(0x3f800000)),
    (0x4d27ac, Src::Pool(0x4ce0)),
    (0x4d27b8, Src::Word(0x3f800000)),
    (0x4d27c0, Src::Pool(0x4cdc)),
    (0x4d27c4, Src::Word(0x0)),
    (0x4d27c8, Src::Word(0x3f800000)),
    (0x4d27cc, Src::Pool(0x4cd8)),
    (0x4d27d8, Src::Word(0x3f800000)),
    (0x4d2760, Src::Word(0x3f800000)),
    (0x4d276c, Src::Word(0x3f800000)),
    (0x4d2770, Src::Word(0x3f800000)),
    (0x4d277c, Src::Word(0x3f800000)),
    (0x4d2780, Src::Word(0x0)),
    (0x4d278c, Src::Word(0x0)),
    (0x4d2790, Src::Word(0x0)),
    (0x4d27b0, Src::Word(0x3f800000)),
    (0x4d27bc, Src::Word(0x3f800000)),
    (0x4d27d0, Src::Word(0x3f800000)),
    (0x4d27dc, Src::Word(0x3f800000)),
    (0x4d27f4, Src::Pool(0x4d00)),
    (0x4d2834, Src::Pool(0x4cd4)),
    (0x4d2844, Src::Pool(0x4cd0)),
    (0x4d27e4, Src::Word(0x3f800000)),
    (0x4d27e8, Src::Word(0x3f800000)),
    (0x4d27f8, Src::Word(0x3f800000)),
    (0x4d2804, Src::Word(0x0)),
    (0x4d2808, Src::Word(0x3f800000)),
    (0x4d2814, Src::Word(0x0)),
    (0x4d2818, Src::Word(0x3f800000)),
    (0x4d2824, Src::Word(0x0)),
    (0x4d2828, Src::Word(0x3f800000)),
    (0x4d282c, Src::Pool(0x4ccc)),
    (0x4d2838, Src::Word(0x3f800000)),
    (0x4d2840, Src::Pool(0x4cc8)),
    (0x4d2848, Src::Word(0x3f800000)),
    (0x4d2850, Src::Pool(0x4cc4)),
    (0x4d2854, Src::Word(0x0)),
    (0x4d2858, Src::Word(0x3f800000)),
    (0x4d285c, Src::Pool(0x4cc0)),
    (0x4d2860, Src::Pool(0x4cbc)),
    (0x4d27e0, Src::Word(0x3f800000)),
    (0x4d27ec, Src::Pool(0x4d00)),
    (0x4d27f0, Src::Word(0x3f800000)),
    (0x4d27fc, Src::Word(0x3f800000)),
    (0x4d2800, Src::Word(0x0)),
    (0x4d280c, Src::Word(0x3f800000)),
    (0x4d2810, Src::Word(0x0)),
    (0x4d281c, Src::Word(0x3f800000)),
    (0x4d2820, Src::Word(0x0)),
    (0x4d2830, Src::Word(0x3f800000)),
    (0x4d283c, Src::Word(0x3f800000)),
    (0x4d284c, Src::Word(0x3f800000)),
    (0x4d2864, Src::Word(0x0)),
    (0x4d2884, Src::Pool(0x4cb8)),
    (0x4d2894, Src::Pool(0x4cb4)),
    (0x4d2868, Src::Word(0x3f800000)),
    (0x4d286c, Src::Pool(0x4cb0)),
    (0x4d2870, Src::Pool(0x4cac)),
    (0x4d2874, Src::Word(0x0)),
    (0x4d2878, Src::Word(0x3f800000)),
    (0x4d287c, Src::Pool(0x4ca8)),
    (0x4d2880, Src::Pool(0x4ca4)),
    (0x4d2888, Src::Word(0x3f800000)),
    (0x4d288c, Src::Pool(0x4ca0)),
    (0x4d2890, Src::Pool(0x4c9c)),
    (0x4d2898, Src::Word(0x3f800000)),
    (0x4d28a4, Src::Word(0x0)),
    (0x4d28a8, Src::Word(0x3f800000)),
    (0x4d28ac, Src::Word(0x3f800000)),
    (0x4d28b4, Src::Word(0x0)),
    (0x4d289c, Src::Word(0x0)),
    (0x4d28a0, Src::Word(0x3f800000)),
    (0x4d28b0, Src::Word(0x0)),
];

/// The stores of `VD_StaticInit`: (address, source), in the compiled order.
const SINK_COLOURS: [(u32, Src); 224] = [
    (0x4d28c8, Src::Pool(0x4c98)),
    (0x4d28d8, Src::Pool(0x4c94)),
    (0x4d28e8, Src::Pool(0x4c90)),
    (0x4d28f4, Src::Pool(0x4c8c)),
    (0x4d28f8, Src::Pool(0x4c88)),
    (0x4d2908, Src::Pool(0x4c84)),
    (0x4d2918, Src::Pool(0x4c80)),
    (0x4d2924, Src::Pool(0x4c7c)),
    (0x4d2928, Src::Pool(0x4c78)),
    (0x4d2938, Src::Pool(0x4c74)),
    (0x4d28b8, Src::Word(0x3f800000)),
    (0x4d28c4, Src::Word(0x3f000000)),
    (0x4d28d4, Src::Word(0x0)),
    (0x4d28e4, Src::Word(0x0)),
    (0x4d28ec, Src::Pool(0x4c70)),
    (0x4d28f0, Src::Pool(0x4c6c)),
    (0x4d28fc, Src::Pool(0x4c68)),
    (0x4d2900, Src::Pool(0x4c64)),
    (0x4d2904, Src::Word(0x0)),
    (0x4d2914, Src::Word(0x0)),
    (0x4d291c, Src::Pool(0x4c60)),
    (0x4d2920, Src::Pool(0x4c5c)),
    (0x4d292c, Src::Pool(0x4c58)),
    (0x4d2934, Src::Word(0x3f800000)),
    (0x4d28bc, Src::Word(0x3f800000)),
    (0x4d28c0, Src::Word(0x3f800000)),
    (0x4d28cc, Src::Word(0x3f800000)),
    (0x4d28d0, Src::Word(0x3f800000)),
    (0x4d28dc, Src::Word(0x3f800000)),
    (0x4d28e0, Src::Word(0x3f800000)),
    (0x4d290c, Src::Word(0x3f800000)),
    (0x4d2910, Src::Word(0x3f800000)),
    (0x4d2930, Src::Word(0x3f800000)),
    (0x4d293c, Src::Pool(0x4c54)),
    (0x4d2948, Src::Pool(0x4c50)),
    (0x4d2954, Src::Pool(0x4c4c)),
    (0x4d2984, Src::Pool(0x4c48)),
    (0x4d2940, Src::Pool(0x4c44)),
    (0x4d2944, Src::Word(0x0)),
    (0x4d294c, Src::Pool(0x4c40)),
    (0x4d2950, Src::Pool(0x4c3c)),
    (0x4d2958, Src::Word(0x3f800000)),
    (0x4d2964, Src::Word(0x3f800000)),
    (0x4d2968, Src::Word(0x3f800000)),
    (0x4d2974, Src::Word(0x0)),
    (0x4d2978, Src::Word(0x3f800000)),
    (0x4d2980, Src::Pool(0x4c38)),
    (0x4d2988, Src::Word(0x3f800000)),
    (0x4d2994, Src::Word(0x3f800000)),
    (0x4d2998, Src::Word(0x3f800000)),
    (0x4d29a4, Src::Word(0x3f800000)),
    (0x4d29a8, Src::Word(0x3f800000)),
    (0x4d29b4, Src::Word(0x0)),
    (0x4d29b8, Src::Word(0x3f800000)),
    (0x4d295c, Src::Word(0x3f800000)),
    (0x4d2960, Src::Word(0x3f800000)),
    (0x4d296c, Src::Word(0x0)),
    (0x4d2970, Src::Word(0x0)),
    (0x4d297c, Src::Pool(0x4c48)),
    (0x4d298c, Src::Word(0x3f800000)),
    (0x4d2990, Src::Word(0x3f800000)),
    (0x4d299c, Src::Word(0x3f800000)),
    (0x4d29a0, Src::Word(0x3f800000)),
    (0x4d29ac, Src::Word(0x0)),
    (0x4d29b0, Src::Word(0x0)),
    (0x4d29bc, Src::Word(0x0)),
    (0x4d29c0, Src::Word(0x0)),
    (0x4d29c4, Src::Word(0x0)),
    (0x4d2a04, Src::Word(0x3f000000)),
    (0x4d2a14, Src::Pool(0x4c34)),
    (0x4d2a28, Src::Pool(0x4c30)),
    (0x4d29c8, Src::Word(0x3f800000)),
    (0x4d29d4, Src::Word(0x3f800000)),
    (0x4d29d8, Src::Word(0x3f800000)),
    (0x4d29e4, Src::Word(0x3f000000)),
    (0x4d29e8, Src::Word(0x3f800000)),
    (0x4d29f4, Src::Word(0x3f000000)),
    (0x4d29f8, Src::Word(0x3f800000)),
    (0x4d2a08, Src::Word(0x3f800000)),
    (0x4d2a0c, Src::Pool(0x4c24)),
    (0x4d2a10, Src::Pool(0x4c2c)),
    (0x4d2a18, Src::Word(0x3f800000)),
    (0x4d2a20, Src::Pool(0x4c28)),
    (0x4d2a24, Src::Word(0x0)),
    (0x4d2a2c, Src::Pool(0x4c20)),
    (0x4d2a30, Src::Pool(0x4c1c)),
    (0x4d2a34, Src::Word(0x0)),
    (0x4d2a38, Src::Word(0x3f800000)),
    (0x4d2a44, Src::Word(0x3f800000)),
    (0x4d2a48, Src::Word(0x3f800000)),
    (0x4d29cc, Src::Word(0x3f800000)),
    (0x4d29d0, Src::Word(0x3f800000)),
    (0x4d29dc, Src::Word(0x3f000000)),
    (0x4d29e0, Src::Word(0x3f800000)),
    (0x4d29ec, Src::Word(0x3f000000)),
    (0x4d29f0, Src::Word(0x3f800000)),
    (0x4d29fc, Src::Word(0x3f000000)),
    (0x4d2a00, Src::Word(0x3f800000)),
    (0x4d2a1c, Src::Word(0x3f800000)),
    (0x4d2a3c, Src::Word(0x3f800000)),
    (0x4d2a40, Src::Word(0x3f800000)),
    (0x4d2a4c, Src::Word(0x3f800000)),
    (0x4d2a74, Src::Pool(0x4c18)),
    (0x4d2a94, Src::Pool(0x4c14)),
    (0x4d2a50, Src::Pool(0x4c00)),
    (0x4d2a54, Src::Word(0x0)),
    (0x4d2a58, Src::Word(0x3f800000)),
    (0x4d2a60, Src::Pool(0x4bf8)),
    (0x4d2a5c, Src::Pool(0x4bfc)),
    (0x4d2a64, Src::Word(0x0)),
    (0x4d2a68, Src::Word(0x3f800000)),
    (0x4d2a6c, Src::Pool(0x4bf4)),
    (0x4d2a70, Src::Pool(0x4c04)),
    (0x4d2a78, Src::Word(0x3f800000)),
    (0x4d2a80, Src::Pool(0x4bf0)),
    (0x4d2a84, Src::Word(0x3f800000)),
    (0x4d2a88, Src::Word(0x3f800000)),
    (0x4d2a8c, Src::Pool(0x4c10)),
    (0x4d2a98, Src::Word(0x3f800000)),
    (0x4d2aa4, Src::Word(0x3f800000)),
    (0x4d2aa8, Src::Word(0x3f800000)),
    (0x4d2ab4, Src::Word(0x3f800000)),
    (0x4d2ab8, Src::Word(0x3f800000)),
    (0x4d2abc, Src::Pool(0x4c0c)),
    (0x4d2ac0, Src::Pool(0x4c08)),
    (0x4d2ac4, Src::Word(0x0)),
    (0x4d2ac8, Src::Word(0x3f800000)),
    (0x4d2a7c, Src::Pool(0x4bec)),
    (0x4d2a90, Src::Word(0x3f800000)),
    (0x4d2a9c, Src::Word(0x3f800000)),
    (0x4d2aa0, Src::Word(0x3f800000)),
    (0x4d2aac, Src::Word(0x3f800000)),
    (0x4d2ab0, Src::Word(0x3f800000)),
    (0x4d2acc, Src::Word(0x3f800000)),
    (0x4d2ad0, Src::Word(0x3f800000)),
    (0x4d2ad4, Src::Word(0x3f800000)),
    (0x4d2b08, Src::Pool(0x4be8)),
    (0x4d2b24, Src::Pool(0x4be4)),
    (0x4d2b34, Src::Pool(0x4be0)),
    (0x4d2b54, Src::Pool(0x4bdc)),
    (0x4d2ad8, Src::Word(0x3f800000)),
    (0x4d2adc, Src::Pool(0x4bd8)),
    (0x4d2ae4, Src::Word(0x0)),
    (0x4d2ae8, Src::Word(0x3f800000)),
    (0x4d2af4, Src::Word(0x3f800000)),
    (0x4d2af8, Src::Word(0x3f800000)),
    (0x4d2b04, Src::Word(0x0)),
    (0x4d2b14, Src::Word(0x0)),
    (0x4d2b18, Src::Word(0x3f800000)),
    (0x4d2b1c, Src::Pool(0x4bd4)),
    (0x4d2b20, Src::Pool(0x4bd0)),
    (0x4d2b28, Src::Word(0x3f800000)),
    (0x4d2b2c, Src::Pool(0x4bcc)),
    (0x4d2b38, Src::Word(0x3f800000)),
    (0x4d2b40, Src::Pool(0x4bc8)),
    (0x4d2b44, Src::Word(0x0)),
    (0x4d2b48, Src::Word(0x3f800000)),
    (0x4d2b4c, Src::Pool(0x4bc4)),
    (0x4d2b58, Src::Word(0x3f800000)),
    (0x4d2ae0, Src::Word(0x3f800000)),
    (0x4d2aec, Src::Word(0x3f800000)),
    (0x4d2af0, Src::Word(0x3f800000)),
    (0x4d2afc, Src::Word(0x3f800000)),
    (0x4d2b00, Src::Word(0x0)),
    (0x4d2b0c, Src::Word(0x0)),
    (0x4d2b10, Src::Word(0x0)),
    (0x4d2b30, Src::Word(0x3f800000)),
    (0x4d2b3c, Src::Word(0x3f800000)),
    (0x4d2b50, Src::Word(0x3f800000)),
    (0x4d2b5c, Src::Word(0x3f800000)),
    (0x4d2b74, Src::Pool(0x4bec)),
    (0x4d2bb4, Src::Pool(0x4bc0)),
    (0x4d2bc4, Src::Pool(0x4bbc)),
    (0x4d2b64, Src::Word(0x3f800000)),
    (0x4d2b68, Src::Word(0x3f800000)),
    (0x4d2b78, Src::Word(0x3f800000)),
    (0x4d2b84, Src::Word(0x0)),
    (0x4d2b88, Src::Word(0x3f800000)),
    (0x4d2b94, Src::Word(0x0)),
    (0x4d2b98, Src::Word(0x3f800000)),
    (0x4d2ba4, Src::Word(0x0)),
    (0x4d2ba8, Src::Word(0x3f800000)),
    (0x4d2bac, Src::Pool(0x4bb8)),
    (0x4d2bb8, Src::Word(0x3f800000)),
    (0x4d2bc0, Src::Pool(0x4bb4)),
    (0x4d2bc8, Src::Word(0x3f800000)),
    (0x4d2bd0, Src::Pool(0x4bb0)),
    (0x4d2bd4, Src::Word(0x0)),
    (0x4d2bd8, Src::Word(0x3f800000)),
    (0x4d2bdc, Src::Pool(0x4bac)),
    (0x4d2be0, Src::Pool(0x4ba8)),
    (0x4d2b60, Src::Word(0x3f800000)),
    (0x4d2b6c, Src::Pool(0x4bec)),
    (0x4d2b70, Src::Word(0x3f800000)),
    (0x4d2b7c, Src::Word(0x3f800000)),
    (0x4d2b80, Src::Word(0x0)),
    (0x4d2b8c, Src::Word(0x3f800000)),
    (0x4d2b90, Src::Word(0x0)),
    (0x4d2b9c, Src::Word(0x3f800000)),
    (0x4d2ba0, Src::Word(0x0)),
    (0x4d2bb0, Src::Word(0x3f800000)),
    (0x4d2bbc, Src::Word(0x3f800000)),
    (0x4d2bcc, Src::Word(0x3f800000)),
    (0x4d2be4, Src::Word(0x0)),
    (0x4d2c04, Src::Pool(0x4ba4)),
    (0x4d2c14, Src::Pool(0x4ba0)),
    (0x4d2be8, Src::Word(0x3f800000)),
    (0x4d2bec, Src::Pool(0x4b9c)),
    (0x4d2bf0, Src::Pool(0x4b98)),
    (0x4d2bf4, Src::Word(0x0)),
    (0x4d2bf8, Src::Word(0x3f800000)),
    (0x4d2bfc, Src::Pool(0x4b94)),
    (0x4d2c00, Src::Pool(0x4b90)),
    (0x4d2c08, Src::Word(0x3f800000)),
    (0x4d2c0c, Src::Pool(0x4b8c)),
    (0x4d2c10, Src::Pool(0x4b88)),
    (0x4d2c18, Src::Word(0x3f800000)),
    (0x4d2c24, Src::Word(0x0)),
    (0x4d2c28, Src::Word(0x3f800000)),
    (0x4d2c2c, Src::Word(0x3f800000)),
    (0x4d2c34, Src::Word(0x0)),
    (0x4d2c1c, Src::Word(0x0)),
    (0x4d2c20, Src::Word(0x3f800000)),
    (0x4d2c30, Src::Word(0x0)),
];

/// Fill a colour table (floats copied as raw words, as the FPU load and store do).
fn fill_colours(c: &mut Cpu, table: &[(u32, Src)]) {
    let gp = c.g[GP][0] as u32;
    for &(dst, src) in table {
        let v = match src {
            Src::Pool(off) => rd32(c, gp.wrapping_sub(off)),
            Src::Word(w) => w,
        };
        wr32(c, dst, v);
    }
}

/// `void VidEnginePlayer_StaticInit(int initialize, int priority)` (0x253b58): the static
/// constructor of the video player's colour table. At the default priority and with `initialize`
/// set it fills the 4-float colour vectors at `0x4d2538..0x4d28a8` (stride 0x10) from the
/// literal pool and 1.0/0.5/0.0; the words it does not store stay as the image has them.
pub fn vid_engine_player_static_init(c: &mut Cpu, initialize: u32, priority: u32) {
    if priority != STATIC_INIT_PRIORITY || initialize == 0 {
        return;
    }
    fill_colours(c, &PLAYER_COLOURS);
}

/// `void VD_StaticInit(int initialize, int priority)` (0x254e60): as above for the 53 `sV4`
/// colour constants at `0x4d28b8..0x4d2c28`.
pub fn vd_static_init(c: &mut Cpu, initialize: u32, priority: u32) {
    if priority != STATIC_INIT_PRIORITY || initialize == 0 {
        return;
    }
    fill_colours(c, &SINK_COLOURS);
}

/// `VD_SinkBase_Flush` (0x255668): an empty virtual method.
pub fn vd_sink_base_flush_00255668(_c: &mut Cpu) {}

/// `void* cMoviePlayer_SSXAllocMemFunc(name, size, align, ...)` (0x253ad0) raises the alignment (`a2`, a signed compare) to 0x40 when it is at most 0x3f and
/// calls `MEM_AllocNamedAlignedHook` (0x252f60). The fifth to eighth arguments (`t0`..`t3`) go through
/// untouched.
pub fn movie_player_ssx_alloc_mem(
    c: &mut Cpu,
    name: u32,
    size: u32,
    align: u32,
    a3: u32,
) -> R<u32> {
    let align = if (align as i32) > 0x3f {
        align
    } else {
        MOVIE_ALIGN
    };
    gcall(c, ALLOC_NAMED_ALIGNED_HOOK, [name, size, align, a3])
}

fn a_movie_player_ssx_alloc_mem(c: &mut Cpu) {
    adapt(c, e_movie_player_ssx_alloc_mem)
}

fn e_movie_player_ssx_alloc_mem(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(movie_player_ssx_alloc_mem(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_vid_engine_player_static_init(c: &mut Cpu) {
    adapt(c, e_vid_engine_player_static_init)
}

fn e_vid_engine_player_static_init(c: &mut Cpu, a: &Args) -> Done {
    vid_engine_player_static_init(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_vd_static_init(c: &mut Cpu) {
    adapt(c, e_vd_static_init)
}

fn e_vd_static_init(c: &mut Cpu, a: &Args) -> Done {
    vd_static_init(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_vd_sink_base_flush_00255668(c: &mut Cpu) {
    adapt(c, e_vd_sink_base_flush_00255668)
}

fn e_vd_sink_base_flush_00255668(c: &mut Cpu, _: &Args) -> Done {
    vd_sink_base_flush_00255668(c);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// VidEnginePlayer_InitOpenParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_init_open_params(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_init_open_params)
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
        vid_engine_player_init_open_params(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Close called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_close(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002535f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_close)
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
        let r = vid_engine_player_close(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_StartPlayback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_start_playback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002536c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_start_playback)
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
        let r = vid_engine_player_start_playback(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253b58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_static_init)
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
        vid_engine_player_static_init(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_FloorLog2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_floor_log2(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00254350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_floor_log2)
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
        let v = vd_floor_log2(x0 as i32);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Play called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_play(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_play)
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
        let r = vid_engine_player_play(c, x0);
        done(c, ra, r.map(|started| started as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Render called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_render(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253890;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_render)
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
        let r = vid_engine_player_render(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Pause called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_pause(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002539e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_pause)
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
        let r = vid_engine_player_pause(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Resume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_resume(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253a40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_resume)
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
        let r = vid_engine_player_resume(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cDSockChannel_ResetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_dsock_channel_reset_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00255840;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_dsock_channel_reset_state)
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
        c_dsock_channel_reset_state(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MEM_AllocNamed128 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_alloc_named128(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00252fa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_alloc_named128)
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
        let r = mem_alloc_named128(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_update(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_update)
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
        let r = vid_engine_player_update(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_CreateTextureSink called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_create_texture_sink(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00254368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_create_texture_sink)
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
        let r = vd_create_texture_sink(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_TextureSink_DrawFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_texture_sink_draw_frame(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002548d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_texture_sink_draw_frame)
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
        let r = vd_texture_sink_draw_frame(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002533c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_ctor)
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
        let r = vid_engine_player_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_dtor)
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
        let r = vid_engine_player_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEngine_InstallMemHooks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_install_mem_hooks(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00253aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_install_mem_hooks)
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
        vid_engine_install_mem_hooks(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_TextureSink_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_texture_sink_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00254410;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_texture_sink_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = vd_texture_sink_ctor(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00254e60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_static_init)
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
        vd_static_init(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VidEnginePlayer_Open called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vid_engine_player_open(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002534a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vid_engine_player_open)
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
        let [this, p, a2, a3] = [x0, x1, x2, x3];
        let r = vid_engine_player_open(c, this, p, a2, a3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_TextureSink_SetFrameSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_texture_sink_set_frame_size(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
    f2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002543f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_texture_sink_set_frame_size)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (a, b, d) = (
            ssx3_game_base::ps2f::FpuF32(f0).0,
            ssx3_game_base::ps2f::FpuF32(f1).0,
            ssx3_game_base::ps2f::FpuF32(f2).0,
        );
        vd_texture_sink_set_frame_size(c, x0, a, b, d);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VD_TextureSink_SetFrameRate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vd_texture_sink_set_frame_rate(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00254400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vd_texture_sink_set_frame_rate)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (a, b) = (
            ssx3_game_base::ps2f::FpuF32(f0).0,
            ssx3_game_base::ps2f::FpuF32(f1).0,
        );
        vd_texture_sink_set_frame_rate(c, x0, a, b);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_1f68, a_mem_debug_printf, "MEM_DebugPrintf"),
    (
        0x0025_2248,
        a_mem_is_valid_block_link,
        "MEM_IsValidBlockLink",
    ),
    (0x0025_2660, a_mem_get_block_tag, "MEM_GetBlockTag"),
    (
        0x0025_26b8,
        a_mem_resize_block_locked,
        "MEM_ResizeBlockLocked",
    ),
    (0x0025_2fa0, a_mem_alloc_named128, "MEM_AllocNamed128"),
    (
        0x0025_3390,
        a_vid_engine_player_init_open_params,
        "VidEnginePlayer_InitOpenParams",
    ),
    (
        0x0025_33c8,
        a_vid_engine_player_ctor,
        "VidEnginePlayer_ctor",
    ),
    (
        0x0025_3418,
        a_vid_engine_player_dtor,
        "VidEnginePlayer_dtor",
    ),
    (
        0x0025_35f8,
        a_vid_engine_player_close,
        "VidEnginePlayer_Close",
    ),
    (
        0x0025_36c8,
        a_vid_engine_player_start_playback,
        "VidEnginePlayer_StartPlayback",
    ),
    (
        0x0025_3860,
        a_vid_engine_player_play,
        "VidEnginePlayer_Play",
    ),
    (
        0x0025_3938,
        a_vid_engine_player_update,
        "VidEnginePlayer_Update",
    ),
    (
        0x0025_39e0,
        a_vid_engine_player_pause,
        "VidEnginePlayer_Pause",
    ),
    (
        0x0025_3a40,
        a_vid_engine_player_resume,
        "VidEnginePlayer_Resume",
    ),
    (
        0x0025_3aa0,
        a_vid_engine_install_mem_hooks,
        "VidEngine_InstallMemHooks",
    ),
    (0x0025_4350, a_vd_floor_log2, "VD_FloorLog2"),
    (
        0x0025_4368,
        a_vd_create_texture_sink,
        "VD_CreateTextureSink",
    ),
    (
        0x0025_43f0,
        a_vd_texture_sink_set_frame_size,
        "VD_TextureSink_SetFrameSize",
    ),
    (0x0025_47b8, a_vd_texture_sink_dtor, "VD_TextureSink_dtor"),
    (0x0025_4dc0, a_vd_texture_sink_flush, "VD_TextureSink_Flush"),
    (0x0025_5638, a_vd_sink_base_dtor, "VD_SinkBase_dtor"),
    (
        0x0025_57e0,
        a_c_dsock_channel_base_ctor,
        "cDSockChannel_BaseCtor",
    ),
    (
        0x0025_5800,
        a_c_d_sock_channel_base_dtor,
        "cDSockChannel_BaseDtor",
    ),
    (
        0x0025_5830,
        a_c_dsock_channel_set_open,
        "cDSockChannel_SetOpen",
    ),
    (
        0x0025_5840,
        a_c_dsock_channel_reset_state,
        "cDSockChannel_ResetState",
    ),
    (
        0x0025_3460,
        a_vid_engine_player_reopen,
        "VidEnginePlayer_Reopen",
    ),
    (
        0x0025_34a8,
        a_vid_engine_player_open,
        "VidEnginePlayer_Open",
    ),
    (
        0x0025_3890,
        a_vid_engine_player_render,
        "VidEnginePlayer_Render",
    ),
    (0x0025_3af8, a_vid_engine_mem_free, "VidEngine_MemFree"),
    (
        0x0025_3b18,
        a_debug_printf_stub,
        "VidEngine_DebugPrintfStub",
    ),
    (
        0x0025_4330,
        a_vid_engine_player_global_ctors,
        "VidEnginePlayer_GlobalCtors",
    ),
    (
        0x0025_4400,
        a_vd_texture_sink_set_frame_rate,
        "VD_TextureSink_SetFrameRate",
    ),
    (0x0025_4410, a_vd_texture_sink_ctor, "VD_TextureSink_ctor"),
    (
        0x0025_48d0,
        a_vd_texture_sink_draw_frame,
        "VD_TextureSink_DrawFrame",
    ),
    (
        0x0025_4c48,
        a_vd_texture_sink_upload_frame,
        "VD_TextureSink_UploadFrame",
    ),
    (
        0x0025_4da0,
        a_vd_texture_sink_redraw,
        "VD_TextureSink_Redraw",
    ),
    (0x0025_4e20, a_debug_printf_stub, "VD_DebugPrintfStub"),
    (0x0025_5670, a_vd_alloc, "VD_Alloc"),
    (0x0025_56b0, a_vd_alloc, "VD_Alloc_2"),
    (0x0025_5750, a_vd_free, "VD_Free"),
    (0x0025_5778, a_vd_free_2, "VD_Free_2"),
    (0x0025_57c0, a_vd_global_ctors, "VD_GlobalCtors"),
    (0x0025_6698, a_c_dsock_channel_ctor, "cDSockChannel_ctor"),
    (0x0025_66e8, a_c_dsock_channel_dtor, "cDSockChannel_dtor"),
    (0x0025_6730, a_c_dsock_channel_recv, "cDSockChannel_Recv"),
    (0x0025_67e0, a_c_dsock_channel_send, "cDSockChannel_Send"),
    (
        0x0025_6860,
        a_c_dsock_channel_listen,
        "cDSockChannel_Listen",
    ),
    (
        0x0025_68f8,
        a_c_dsock_channel_connect,
        "cDSockChannel_Connect",
    ),
    (
        0x0025_6998,
        a_c_dsock_channel_disconnect,
        "cDSockChannel_Disconnect",
    ),
    (
        0x0025_6a00,
        a_c_dsock_channel_update,
        "cDSockChannel_Update",
    ),
    (
        0x0025_6a58,
        a_c_dsock_channel_update_connecting,
        "cDSockChannel_UpdateConnecting",
    ),
    (
        0x0025_6aa8,
        a_c_dsock_channel_update_connected,
        "cDSockChannel_UpdateConnected",
    ),
    (0x0025_6ba8, a_dsock_channel_v05, "cDSockChannel_v05"),
    (
        0x0026_7dc8,
        a_c_dsock_channel_base_update,
        "cDSockChannel_BaseUpdate",
    ),
    (
        0x0026_7dd0,
        a_c_dsock_channel_base_is_connected,
        "cDSockChannel_BaseIsConnected",
    ),
    (
        0x0026_7de8,
        a_c_dsock_channel_base_v06,
        "cDSockChannel_Base_v06",
    ),
    (
        0x0026_7df0,
        a_c_dsock_channel_base_recv,
        "cDSockChannel_BaseRecv",
    ),
    (
        0x0026_7df8,
        a_c_dsock_channel_base_send,
        "cDSockChannel_BaseSend",
    ),
    (0x0026_7e10, a_c_dsock_channel_v06, "cDSockChannel_v06"),
    (
        0x0025_3748,
        a_vid_engine_player_play_blocking,
        "VidEnginePlayer_PlayBlocking",
    ),
    (
        0x0025_3ad0,
        a_movie_player_ssx_alloc_mem,
        "cMoviePlayer_SSXAllocMemFunc",
    ),
    (
        0x0025_3b58,
        a_vid_engine_player_static_init,
        "VidEnginePlayer_StaticInit",
    ),
    (0x0025_4e60, a_vd_static_init, "VD_StaticInit"),
    (
        0x0025_5668,
        a_vd_sink_base_flush_00255668,
        "VD_SinkBase_Flush",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x5300;
    /// Gate, per-callee answers and the poll script of the fake callees.
    const GATE: u32 = DATA + 0x5000;
    const ANSWER: u32 = DATA + 0x5100;
    const POLL_N: u32 = DATA + 0x5200;
    const POLL_K: u32 = DATA + 0x5204;
    const MAGIC: u32 = 0x6d00_0001;
    /// Addresses with no function behind them: calls to them are faked by the harness.
    const NO1: u32 = 0x0068_0000;
    const NO2: u32 = 0x0068_1000;
    /// The player, the AV player behind it, a sink object with its vtable, the render device
    /// with its vtable, and the sink's buffer array and buffers.
    const PLAYER: u32 = DATA + 0x1000;
    const AV: u32 = DATA + 0x1200;
    const SINK: u32 = DATA + 0x1400;
    const VT_SINK: u32 = DATA + 0x1600;
    const DEV: u32 = DATA + 0x1800;
    const VT_DEV: u32 = DATA + 0x3000;
    const ARR: u32 = DATA + 0x4000;
    const BUFS: u32 = DATA + 0x4100;
    /// Answer slots.
    const A_VSPRINTF: u32 = 0;
    const A_PRINT: u32 = 1;
    const A_VALID: u32 = 2;
    const A_LOCK: u32 = 3;
    const A_UNLOCK: u32 = 4;
    const A_RESIZE: u32 = 5;
    const A_ALLOC: u32 = 6;
    const A_RESUME: u32 = 7;
    const A_PAUSE: u32 = 8;
    const A_START: u32 = 9;
    const A_SHUTDOWN: u32 = 10;
    const A_FRAME_DUE: u32 = 11;
    const A_DECODE: u32 = 12;
    const A_AUDIO_DONE: u32 = 13;
    const A_RELEASE: u32 = 14;
    const A_DELETE: u32 = 15;
    const A_MEM_FREE: u32 = 16;
    const A_CREATE: u32 = 17;
    const A_CTOR: u32 = 18;
    const A_HOOKS: u32 = 19;
    const A_INIT: u32 = 20;
    const A_CLOSE: u32 = 21;
    const A_START_PLAYBACK: u32 = 22;
    const ANSWERS: u32 = 23;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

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
        of[r.next_u32() as usize % of.len()]
    }

    /// Random words over `len` bytes at `at`, so that a store of zero is visible.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, len: u32) {
        for i in 0..len / 4 {
            put32(c, at + 4 * i, r.next_u32());
        }
    }

    /// A virtual slot `{ i16 delta; i16; u32 fn }` at `vt + off`.
    fn slot(c: &mut Cpu, vt: u32, off: u32, delta: u32, f: u32) {
        put16(c, vt + off, delta);
        put32(c, vt + off + 4, f);
    }

    /// A slot delta: none, small positive, negative.
    fn delta(r: &mut Rng) -> u32 {
        pick(r, &[0, 8, 0xfff8, 0x20])
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    macro_rules! fake_callee {
        ($name:ident, $idx:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER + 4 * $idx));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(
        fake_vsprintf,
        A_VSPRINTF,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_print,
        A_PRINT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_valid,
        A_VALID,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_lock,
        A_LOCK,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_unlock,
        A_UNLOCK,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_resize,
        A_RESIZE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_alloc,
        A_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_resume,
        A_RESUME,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_pause,
        A_PAUSE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_start,
        A_START,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_shutdown,
        A_SHUTDOWN,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_frame_due,
        A_FRAME_DUE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_decode,
        A_DECODE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_release,
        A_RELEASE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_delete,
        A_DELETE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mem_free,
        A_MEM_FREE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_create,
        A_CREATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_ctor,
        A_CTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_hooks,
        A_HOOKS,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_init,
        A_INIT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_close,
        A_CLOSE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_start_playback,
        A_START_PLAYBACK,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// `AV_Player_IsAudioDone(player)`: the first `POLL_K` calls answer 0, then the slot's
    /// answer (the poll of the flush wait, and the audio check of the update).
    fn fake_audio_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(POLL_N);
        c.bus.write32(POLL_N, n + 1);
        let v = if n >= c.bus.read32(POLL_K) {
            c.bus.read32(ANSWER + 4 * A_AUDIO_DONE)
        } else {
            0
        };
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine, each answering 0, 1, 5 or a random word.
    fn arm(c: &mut Cpu, r: &mut Rng) {
        macro_rules! slots {
            ($(($sh:ident, $name:ident, $fake:ident)),* $(,)?) => {
                [$((ssx3_game_base::ports::named(stringify!(ssx3_ee::$sh::$name)), $fake as fn(&mut Cpu))),*]
            };
        }
        let table: [(u32, fn(&mut Cpu)); 23] = slots![
            (s15, OVERRIDE_004186C8, fake_vsprintf),
            (s14, OVERRIDE_003E5D30, fake_print),
            (s14, OVERRIDE_003E6240, fake_valid),
            (s14, OVERRIDE_003E5700, fake_lock),
            (s14, OVERRIDE_003E5760, fake_unlock),
            (s10, OVERRIDE_00319BD8, fake_resize),
            (s06, OVERRIDE_00252980, fake_alloc),
            (s13, OVERRIDE_003AE958, fake_resume),
            (s13, OVERRIDE_003AE938, fake_pause),
            (s13, OVERRIDE_003AE450, fake_start),
            (s13, OVERRIDE_003AE300, fake_shutdown),
            (s13, OVERRIDE_003AE780, fake_frame_due),
            (s13, OVERRIDE_003AE6C8, fake_decode),
            (s13, OVERRIDE_003AE860, fake_audio_done),
            (s13, OVERRIDE_003B0680, fake_release),
            (s10, OVERRIDE_00317E50, fake_delete),
            (s10, OVERRIDE_00317E98, fake_mem_free),
            (s06, OVERRIDE_00254368, fake_create),
            (s06, OVERRIDE_00254410, fake_ctor),
            (s06, OVERRIDE_00253AA0, fake_hooks),
            (s06, OVERRIDE_00253390, fake_init),
            (s06, OVERRIDE_002535F8, fake_close),
            (s06, OVERRIDE_002536C8, fake_start_playback),
        ];
        for (slot, f) in table {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(POLL_N, 0);
        c.bus.write32(POLL_K, 0);
        for i in 0..ANSWERS {
            let random = r.next_u32();
            let v = pick(r, &[0, 1, 5, random]);
            c.bus.write32(ANSWER + 4 * i, v);
        }
    }

    // --- Debug output and the heap block checks. --------------------------------------------------

    /// The format and all seven spilled argument registers random, the float registers too: the
    /// two calls (`vsprintf(buf, fmt, va)`, `print(2, buf)`) carry the same arguments.
    #[test]
    fn mem_debug_printf_boundary() {
        run(a_mem_debug_printf, 0x0025_1f68, SEEDS, &|c, r, _| {
            arm(c, r);
            let fmt = DATA + 0x7000 + 4 * (r.next_u32() % 64);
            args(c, &[fmt]);
        });
    }

    /// The pointer check answers 0 (error), then nonzero with `"BF"`, `"BS"`, another magic
    /// and zero (error).
    #[test]
    fn mem_is_valid_block_link_boundary() {
        store_v0!(t, a_mem_is_valid_block_link);
        run(t, 0x0025_2248, SEEDS, &|c, r, _| {
            arm(c, r);
            let p = DATA + 0x1000 + 2 * (r.next_u32() % 32);
            let magic = pick(r, &[0x4246, 0x4253, 0x1234, 0, 0x4254]);
            put16(c, p, magic);
            put32(c, 0x004a_2e74, 0);
            let v = pick(r, &[0, 1, 0x800000]);
            put32(c, ANSWER + 4 * A_VALID, v);
            args(c, &[p]);
        });
    }

    /// Tagged (bit 0x800) and untagged blocks; the record offset aligned and not, so the tag
    /// word is read unaligned.
    #[test]
    fn mem_get_block_tag_boundary() {
        store_v0!(t, a_mem_get_block_tag);
        run(t, 0x0025_2660, SEEDS, &|c, r, _| {
            let p = DATA + 0x1100 + 4 * (r.next_u32() % 16);
            noise(c, r, DATA + 0x1000, 0x400);
            let ty = pick(r, &[0x800, 0, 0x7ff, 0xffff, 0x1800]);
            put16(c, p - 0xe, ty);
            let off = 0x20 + r.next_u32() % 0x80;
            put32(c, p - 0xc, off);
            args(c, &[p]);
        });
    }

    /// The lock, the resize and the unlock, on the allocator mutex, answering the resize's
    /// result.
    #[test]
    fn mem_resize_block_locked_boundary() {
        store_v0!(t, a_mem_resize_block_locked);
        run(t, 0x0025_26b8, SEEDS, &|c, r, _| {
            arm(c, r);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    /// The call to `MEM_AllocNamedAligned(name, size, 0x80, 0)` and its result.
    #[test]
    fn mem_alloc_named128_boundary() {
        store_v0!(t, a_mem_alloc_named128);
        run(t, 0x0025_2fa0, SEEDS, &|c, r, _| {
            arm(c, r);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    // --- The movie player. ---------------------------------------------------------------------

    /// The open parameters over random contents.
    #[test]
    fn vid_engine_player_init_open_params_boundary() {
        run(
            a_vid_engine_player_init_open_params,
            0x0025_3390,
            SEEDS,
            &|c, r, _| {
                noise(c, r, PLAYER, 0x40);
                args(c, &[PLAYER + 4 * (r.next_u32() % 4)]);
            },
        );
    }

    /// The two calls (hooks, open parameters at `+0x14`), the copy of `+0x34` to `+0x10`, the
    /// cleared words; the result is the player.
    #[test]
    fn vid_engine_player_ctor_boundary() {
        store_v0!(t, a_vid_engine_player_ctor);
        run(t, 0x0025_33c8, SEEDS, &|c, r, _| {
            arm(c, r);
            noise(c, r, PLAYER, 0x60);
            args(c, &[PLAYER]);
        });
    }

    /// `flags` with bit 0 clear and set (the delete).
    #[test]
    fn vid_engine_player_dtor_boundary() {
        run(a_vid_engine_player_dtor, 0x0025_3418, SEEDS, &|c, r, _| {
            arm(c, r);
            noise(c, r, PLAYER, 0x60);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[PLAYER, flags]);
        });
    }

    /// With and without a decoder, a sink and a new-frame flag; a pending frame or none; the
    /// device and sink slots with their deltas; the live count wrapping.
    #[test]
    fn vid_engine_player_close_boundary() {
        run(
            a_vid_engine_player_close,
            0x0025_35f8,
            SEEDS,
            &|c, r, seed| {
                arm(c, r);
                noise(c, r, PLAYER, 0x60);
                let av = if seed % 4 == 0 { 0 } else { AV };
                let sink = if seed / 4 % 3 == 0 { 0 } else { SINK };
                put32(c, PLAYER + P_AV_PLAYER, av);
                put32(c, PLAYER + P_SINK, sink);
                let new_frame = pick(r, &[0, 1, 5]);
                put32(c, PLAYER + P_NEW_FRAME, new_frame);
                let frame = pick(r, &[0, 0x1234_0000]);
                put32(c, PLAYER + P_FRAME, frame);
                put32(c, AV + AV_DECODER, 0x1111_0000);
                put32(c, GRAPHICS_MAN, DEV);
                put32(c, DEV + DEVICE_VTABLE, VT_DEV);
                let d = delta(r);
                slot(c, VT_DEV, 8 * DEVICE_SLOT_CLOSE, d, NO1);
                put32(c, SINK + SINK_VTABLE, VT_SINK);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_DTOR, d, NO2);
                let random = r.next_u32();
                let live = pick(r, &[0, 1, 7, random]);
                put32(c, PLAYING_COUNT, live);
                args(c, &[PLAYER]);
            },
        );
    }

    /// The whole sequence over random decoder answers; the live count wrapping.
    #[test]
    fn vid_engine_player_start_playback_boundary() {
        run(
            a_vid_engine_player_start_playback,
            0x0025_36c8,
            SEEDS,
            &|c, r, _| {
                arm(c, r);
                noise(c, r, PLAYER, 0x60);
                put32(c, PLAYER + P_AV_PLAYER, AV);
                let decoder = r.next_u32();
                put32(c, AV + AV_DECODER, decoder);
                let device = r.next_u32();
                put32(c, GRAPHICS_MAN, device);
                let random = r.next_u32();
                let live = pick(r, &[0, 1, 7, random]);
                put32(c, PLAYING_COUNT, live);
                args(c, &[PLAYER]);
            },
        );
    }

    /// A movie open (starts, 1) and none (0).
    #[test]
    fn vid_engine_player_play_boundary() {
        store_v0!(t, a_vid_engine_player_play);
        run(t, 0x0025_3860, SEEDS, &|c, r, _| {
            arm(c, r);
            noise(c, r, PLAYER, 0x60);
            let av = pick(r, &[0, AV, 0x1234]);
            put32(c, PLAYER + P_AV_PLAYER, av);
            args(c, &[PLAYER]);
        });
    }

    /// A frame waiting (skips the decoder), a frame not due, a frame due (sink slot 6, decode
    /// with the time as `f12`); then the audio check, reached with the frame word and the
    /// finished word zero (the new-frame branch leaves the frame word to the fixture).
    #[test]
    fn vid_engine_player_update_boundary() {
        run(
            a_vid_engine_player_update,
            0x0025_3938,
            SEEDS,
            &|c, r, _| {
                arm(c, r);
                noise(c, r, PLAYER, 0x60);
                put32(c, PLAYER + P_AV_PLAYER, AV);
                put32(c, PLAYER + P_SINK, SINK);
                let new_frame = pick(r, &[0, 0, 1]);
                put32(c, PLAYER + P_NEW_FRAME, new_frame);
                let frame = pick(r, &[0, 0, 0x1234_0000]);
                put32(c, PLAYER + P_FRAME, frame);
                let finished = pick(r, &[0, 0, 1]);
                put32(c, PLAYER + P_FINISHED, finished);
                let time = r.next_u32();
                put32(c, AV + AV_TIME, time);
                put32(c, SINK + SINK_VTABLE, VT_SINK);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_UPDATE, d, NO1);
                // The audio answer from the first call on, now and then from the second.
                let k = pick(r, &[0, 0, 1]);
                put32(c, POLL_K, k);
                args(c, &[PLAYER]);
            },
        );
    }

    /// Every combination of the four conditions, over random fields.
    #[test]
    fn vid_engine_player_pause_boundary() {
        run(
            a_vid_engine_player_pause,
            0x0025_39e0,
            SEEDS,
            &|c, r, seed| {
                arm(c, r);
                noise(c, r, PLAYER, 0x60);
                put32(c, PLAYER + P_AV_PLAYER, if seed & 1 == 0 { 0 } else { AV });
                put32(c, PLAYER + P_SINK, if seed & 2 == 0 { 0 } else { SINK });
                put32(c, PLAYER + P_FINISHED, (seed >> 2) & 1);
                put32(c, PLAYER + P_PAUSED, (seed >> 3) & 1);
                args(c, &[PLAYER]);
            },
        );
    }

    /// As the pause.
    #[test]
    fn vid_engine_player_resume_boundary() {
        run(
            a_vid_engine_player_resume,
            0x0025_3a40,
            SEEDS,
            &|c, r, seed| {
                arm(c, r);
                noise(c, r, PLAYER, 0x60);
                put32(c, PLAYER + P_AV_PLAYER, if seed & 1 == 0 { 0 } else { AV });
                put32(c, PLAYER + P_SINK, if seed & 2 == 0 { 0 } else { SINK });
                put32(c, PLAYER + P_FINISHED, (seed >> 2) & 1);
                put32(c, PLAYER + P_PAUSED, (seed >> 3) & 1);
                args(c, &[PLAYER]);
            },
        );
    }

    /// The table over random contents.
    #[test]
    fn vid_engine_install_mem_hooks_boundary() {
        run(
            a_vid_engine_install_mem_hooks,
            0x0025_3aa0,
            SEEDS,
            &|c, r, _| {
                noise(c, r, RCMP_SYS, 0x10);
            },
        );
    }

    // --- The texture sink. -------------------------------------------------------------------------

    /// Powers of two, their neighbours, zero, negatives and values above 2^24 (the float
    /// rounds up).
    #[test]
    fn vd_floor_log2_boundary() {
        store_v0!(t, a_vd_floor_log2);
        run(t, 0x0025_4350, 600, &|c, r, seed| {
            let x = match seed % 6 {
                0 => 1u32 << (r.next_u32() % 31),
                1 => (1u32 << (r.next_u32() % 31)).wrapping_sub(1),
                2 => (1u32 << (r.next_u32() % 31)).wrapping_add(1),
                3 => (0x0100_0000 + (r.next_u32() & 0x00ff_ffff)) | 0x00ff_ff80,
                4 => r.next_u32(),
                _ => pick(r, &[0, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 3]),
            };
            args(c, &[x]);
        });
    }

    /// The allocator hook (a function nowhere) with the table's memory type, then the
    /// constructor with the layer in `t0`; the result is the constructor's.
    #[test]
    fn vd_create_texture_sink_boundary() {
        store_v0!(t, a_vd_create_texture_sink);
        run(t, 0x0025_4368, SEEDS, &|c, r, _| {
            arm(c, r);
            put32(c, RCMP_SYS + RCMP_ALLOC, NO1);
            let random = r.next_u32();
            let mem_dir = pick(r, &[0x400, 0, random]);
            put32(c, RCMP_SYS + RCMP_MEM_DIR, mem_dir);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Random float bits, the three stored.
    #[test]
    fn vd_texture_sink_set_frame_size_boundary() {
        run(
            a_vd_texture_sink_set_frame_size,
            0x0025_43f0,
            SEEDS,
            &|c, r, _| {
                noise(c, r, SINK, 0x80);
                args(c, &[SINK]);
            },
        );
    }

    /// Zero, negative and several buffers (some of them null); a buffer array or none; a
    /// pending frame or none; the base-class flag set and clear; the release hook at a function
    /// nowhere.
    #[test]
    fn vd_texture_sink_dtor_boundary() {
        run(a_vd_texture_sink_dtor, 0x0025_47b8, SEEDS, &|c, r, seed| {
            arm(c, r);
            noise(c, r, SINK, 0x60);
            noise(c, r, BUFS, 0x80);
            let count = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000]);
            put32(c, SINK + S_BUFFER_COUNT, count);
            put32(c, SINK + S_BUFFERS, if seed % 5 == 0 { 0 } else { ARR });
            let frame = pick(r, &[0, 0x1234_0000]);
            put32(c, SINK + S_FRAME, frame);
            for i in 0..4 {
                let b = if r.next_u32() % 4 == 0 {
                    0
                } else {
                    BUFS + 0x20 * i
                };
                put32(c, ARR + 4 * i, b);
            }
            put32(c, GRAPHICS_MAN, DEV);
            put32(c, DEV + DEVICE_VTABLE, VT_DEV);
            let d = delta(r);
            slot(c, VT_DEV, 8 * DEVICE_SLOT_RELEASE, d, NO1);
            put32(c, RCMP_SYS + RCMP_FREE, NO2);
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[SINK, flags]);
        });
    }

    /// The device's completion poll (`AV_Player_IsAudioDone`, scripted) answers after 0 to 3
    /// rounds; a pending frame or none.
    #[test]
    fn vd_texture_sink_flush_boundary() {
        run(a_vd_texture_sink_flush, 0x0025_4dc0, SEEDS, &|c, r, _| {
            arm(c, r);
            noise(c, r, SINK, 0x60);
            put32(c, SINK + S_DEVICE, DEV);
            put32(c, DEV + DEVICE_VTABLE, VT_DEV);
            let d = delta(r);
            slot(
                c,
                VT_DEV,
                8 * DEVICE_SLOT_COMPLETE,
                d,
                AV_PLAYER_IS_AUDIO_DONE,
            );
            put32(c, ANSWER + 4 * A_AUDIO_DONE, 1);
            let k = r.next_u32() % 4;
            put32(c, POLL_K, k);
            let frame = pick(r, &[0, 0x1234_0000]);
            put32(c, SINK + S_FRAME, frame);
            args(c, &[SINK]);
        });
    }

    // ===========================================================================================
    // Second list. New fakes have their own gate word (`GATE2`) and answer slots.
    // ===========================================================================================

    const GATE2: u32 = DATA + 0x5400;
    const ANSWER2: u32 = DATA + 0x5410;
    const MAGIC2: u32 = 0x6d00_0002;
    const A2_AV_FILE: u32 = 0;
    const A2_AV_MEM: u32 = 1;
    const A2_FILTER: u32 = 2;
    const A2_OPEN: u32 = 3;
    const A2_DRAW: u32 = 4;
    const A2_STATIC: u32 = 5;
    const A2_MEM_FREE: u32 = 6;
    const ANSWERS2: u32 = 7;

    macro_rules! fake_callee2 {
        ($name:ident, $idx:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE2) != MAGIC2 {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER2 + 4 * $idx));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee2!(
        fake_av_file,
        A2_AV_FILE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee2!(
        fake_av_mem,
        A2_AV_MEM,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee2!(
        fake_filter,
        A2_FILTER,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee2!(
        fake_open,
        A2_OPEN,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee2!(
        fake_draw,
        A2_DRAW,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee2!(
        fake_static,
        A2_STATIC,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee2!(
        fake_memman_free,
        A2_MEM_FREE,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// Hook the second list's fakes and gate them on for this machine.
    fn arm2(c: &mut Cpu, r: &mut Rng) {
        macro_rules! slots {
            ($(($sh:ident, $name:ident, $fake:ident)),* $(,)?) => {
                [$((ssx3_game_base::ports::named(stringify!(ssx3_ee::$sh::$name)), $fake as fn(&mut Cpu))),*]
            };
        }
        let table: [(u32, fn(&mut Cpu)); 7] = slots![
            (s13, OVERRIDE_003ADE08, fake_av_file),
            (s13, OVERRIDE_003ADDC0, fake_av_mem),
            (s12, OVERRIDE_0037D090, fake_filter),
            (s06, OVERRIDE_002534A8, fake_open),
            (s06, OVERRIDE_002548D0, fake_draw),
            (s06, OVERRIDE_00253B58, fake_static),
            (s06, OVERRIDE_002523A8, fake_memman_free),
        ];
        for (slot, f) in table {
            hook(slot, f);
        }
        c.bus.write32(GATE2, MAGIC2);
        for i in 0..ANSWERS2 {
            let random = r.next_u32();
            let v = pick(r, &[0, 1, 5, random]);
            c.bus.write32(ANSWER2 + 4 * i, v);
        }
    }

    /// Layout of the sink fixtures.
    const SINK2: u32 = DATA + 0x8000;
    const FRAME2: u32 = DATA + 0x8200;
    const IMG: u32 = DATA + 0x8300;
    const RS: u32 = DATA + 0x8400;
    const ARR2: u32 = DATA + 0x8600;
    const RECS: u32 = DATA + 0x8800;
    const PARAMS: u32 = DATA + 0x8d00;
    const NAME_BYTES: u32 = DATA + 0x8e00;
    /// Scripted answers of the miss targets: the screen size words, the idle poll, the dump
    /// counter of the quad calls.
    const SCRIPT: u32 = DATA + 0x8f00;
    const DUMP: u32 = DATA + 0x9000;
    const NO_W: u32 = 0x0068_2000;
    const NO_H: u32 = 0x0068_3000;
    const NO_QUAD: u32 = 0x0068_4000;
    const NO_IDLE: u32 = 0x0068_5000;

    /// The harness's answer for a call to a place with no function, plus: the screen width and
    /// height from the script words, an idle poll that answers 1 after `SCRIPT+0x14` calls, and
    /// a copy of the quad buffer (`a2`, 0xc0 bytes) into `DUMP` before the call.
    fn miss2(c: &mut Cpu, target: u32) {
        if target == NO_QUAD {
            let n = c.bus.read32(SCRIPT + 0x20);
            c.bus.write32(SCRIPT + 0x20, n + 1);
            let a = c.g[A2][0] as u32;
            for i in 0..0x30 {
                let w = c.bus.read32(a + 4 * i);
                c.bus.write32(DUMP + 0xc0 * (n % 16) + 4 * i, w);
            }
        }
        fakes::fake_call(c, target);
        match target {
            NO_W => c.g[V0][0] = sx(c.bus.read32(SCRIPT)),
            NO_H => c.g[V0][0] = sx(c.bus.read32(SCRIPT + 4)),
            NO_IDLE => {
                let n = c.bus.read32(SCRIPT + 0x10);
                c.bus.write32(SCRIPT + 0x10, n + 1);
                let idle = n >= c.bus.read32(SCRIPT + 0x14);
                c.g[V0][0] = idle as u64;
            }
            _ => {}
        }
    }

    /// Zero the stack window, so words the old frame never writes read the same on both sides.
    fn zero_stack(c: &mut Cpu) {
        let sp = crate::difftest::SP;
        for i in 0..0x100 {
            c.bus.write32(sp - 4 * (i + 1), 0);
        }
    }

    /// Screen size words: ordinary, large, with bit 31 (the unsigned conversion), zero.
    fn screen_word(r: &mut Rng) -> u32 {
        let random = r.next_u32();
        pick(r, &[640, 480, 0x8000_0001, 0xffff_ff00, 0, 7, random])
    }

    /// The idle script and the screen words.
    fn script(c: &mut Cpu, r: &mut Rng) {
        let w = screen_word(r);
        let h = screen_word(r);
        put32(c, SCRIPT, w);
        put32(c, SCRIPT + 4, h);
        put32(c, SCRIPT + 0x10, 0);
        let k = r.next_u32() % 4;
        put32(c, SCRIPT + 0x14, k);
        put32(c, SCRIPT + 0x20, 0);
    }

    /// The render device: its vtable word, the slots the sink uses (functions nowhere, with
    /// deltas) and the render state it points at.
    fn device(c: &mut Cpu, r: &mut Rng) {
        put32(c, GRAPHICS_MAN, DEV);
        put32(c, DEV + DEVICE_VTABLE, VT_DEV);
        put32(c, DEV + DEVICE_RENDER_STATE, RS);
        noise(c, r, RS, 0x20);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_WIDTH, d, NO_W);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_HEIGHT, d, NO_H);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_IDLE, d, NO_IDLE);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_VIEWPORT, d, NO1);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_STATE, d, NO2);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_TEXTURE, d, NO1);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_UPLOAD, d, NO2);
        let d = delta(r);
        slot(c, VT_DEV, 8 * DEVICE_SLOT_QUAD, d, NO_QUAD);
    }

    /// Like [`run`], with the miss hook of [`miss2`] and a clean stack window.
    fn run2(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run(typed, entry, seeds, &|c, r, seed| {
            c.hooks.miss = miss2;
            zero_stack(c);
            fix(c, r, seed);
        });
    }

    /// A frame/image/pixel header: width and height (a half word each), the flag word with
    /// `0x1000` set or clear and the pixel offset.
    fn image(c: &mut Cpu, r: &mut Rng, width: u32, height: u32) {
        noise(c, r, IMG, 0x20);
        c.bus.write16(IMG + 4, width as u16);
        c.bus.write16(IMG + 6, height as u16);
        let flags = pick(r, &[0, 0x1000, 0x1001, 0xefff]);
        put32(c, IMG + 0xc, flags);
        put32(c, IMG + 0x10, 0x40);
        put32(c, FRAME2 + 4, IMG);
    }

    /// The cell-pointer array of `n` records.
    fn cells(c: &mut Cpu, r: &mut Rng, n: u32) {
        put32(c, SINK2 + S_BUFFERS, ARR2);
        for i in 0..n {
            put32(c, ARR2 + 4 * i, RECS + 0x10 * i);
            noise(c, r, RECS + 0x10 * i, 0x10);
        }
    }

    // --- The channel base class and the sink base class. ----------------------------------------

    /// The words over random contents; the result is `self`.
    #[test]
    fn c_dsock_channel_base_ctor_boundary() {
        store_v0!(t, a_c_dsock_channel_base_ctor);
        run(t, 0x0025_57e0, SEEDS, &|c, r, _| {
            noise(c, r, SINK, 0x20);
            args(c, &[SINK]);
        });
    }

    /// `flags` with bit 0 clear and set; `a2`, `a3` stay scrambled and pass through.
    #[test]
    fn vd_sink_base_dtor_boundary() {
        run(a_vd_sink_base_dtor, 0x0025_5638, SEEDS, &|c, r, _| {
            arm(c, r);
            noise(c, r, SINK, 0x20);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[SINK, flags]);
        });
    }

    #[test]
    fn c_d_sock_channel_base_dtor_boundary() {
        run(
            a_c_d_sock_channel_base_dtor,
            0x0025_5800,
            SEEDS,
            &|c, r, _| {
                arm(c, r);
                noise(c, r, SINK, 0x20);
                let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                args(c, &[SINK, flags]);
            },
        );
    }

    /// Random contents: the error word cleared, the state word 1.
    #[test]
    fn c_dsock_channel_set_open_boundary() {
        run(
            a_c_dsock_channel_set_open,
            0x0025_5830,
            SEEDS,
            &|c, r, _| {
                noise(c, r, SINK, 0x20);
                args(c, &[SINK, 1]);
            },
        );
    }

    /// An open (nonzero) and a closed (zero) channel.
    #[test]
    fn c_dsock_channel_reset_state_boundary() {
        run(
            a_c_dsock_channel_reset_state,
            0x0025_5840,
            SEEDS,
            &|c, r, seed| {
                noise(c, r, SINK, 0x20);
                if seed % 2 == 0 {
                    put32(c, SINK, 0);
                }
                args(c, &[SINK]);
            },
        );
    }

    // --- The player. ---------------------------------------------------------------------------

    /// The close, the fresh parameters on the stack (the first word `p`), the open on them;
    /// the result is the open's.
    #[test]
    fn vid_engine_player_reopen_boundary() {
        store_v0!(t, a_vid_engine_player_reopen);
        run(t, 0x0025_3460, SEEDS, &|c, r, _| {
            arm(c, r);
            arm2(c, r);
            zero_stack(c);
            noise(c, r, PLAYER, 0x60);
            args(c, &[PLAYER, r.next_u32()]);
        });
    }

    /// The decoder opened from a file (a non-empty name) and from the buffer (no name, an empty
    /// one); both flags of the parameters set and clear; the parameter block copied over the
    /// player's (the two ranges disjoint).
    #[test]
    fn vid_engine_player_open_boundary() {
        store_v0!(t, a_vid_engine_player_open);
        run(t, 0x0025_34a8, SEEDS, &|c, r, seed| {
            arm(c, r);
            arm2(c, r);
            zero_stack(c);
            noise(c, r, PLAYER, 0x60);
            noise(c, r, PARAMS, 0x30);
            c.bus.write8(NAME_BYTES, 0);
            c.bus.write8(NAME_BYTES + 0x10, b'm');
            let name = [0, NAME_BYTES, NAME_BYTES + 0x10][seed as usize % 3];
            put32(c, PARAMS + 4, name);
            let f_a = pick(r, &[0, 1, 0x20]);
            put32(c, PARAMS + 0x10, f_a);
            let f_b = pick(r, &[0, 1, 0x20]);
            put32(c, PARAMS + 8, f_b);
            put32(c, RCMP_SYS + RCMP_ALLOC, NO1);
            let random = r.next_u32();
            let mem_dir = pick(r, &[0x400, 0, random]);
            put32(c, RCMP_SYS + RCMP_MEM_DIR, mem_dir);
            args(c, &[PLAYER, PARAMS]);
        });
    }

    const OPEN_GATE: u32 = DATA + 0x5700;
    const OPEN_MAGIC: u32 = 0x6d00_0005;
    const OPEN_UNWIND: u32 = OPEN_GATE + 4;
    const OPEN_MUTATE_INPUT: u32 = OPEN_GATE + 8;
    const OPEN_MUTATE_PLAYER: u32 = OPEN_GATE + 0xc;
    const OPEN_NEXT_NAME: u32 = OPEN_GATE + 0x10;
    const OPEN_CALLS: u32 = OPEN_GATE + 0x14;
    const OPEN_CLOSE_WORDS: u32 = DATA + 0x18000;
    const OPEN_LOG: u32 = DATA + 0x18100;
    const OPEN_LOG_STRIDE: u32 = 0x50;
    const OPEN_BUFFER: u32 = 0xfedc_ba98;
    const OPEN_ALLOCATED: u32 = 0xf234_5678;
    const OPEN_PLAYER: u32 = 0x8765_4321;

    fn open_params_call(c: &mut Cpu, target: u32, argc: usize) {
        let n = c.bus.read32(OPEN_CALLS);
        assert!(n < 3);
        let at = OPEN_LOG + n * OPEN_LOG_STRIDE;
        put32(c, OPEN_CALLS, n + 1);
        put32(c, at, target);
        put32(c, at + 4, argc as u32);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2].iter().take(argc).enumerate() {
            c.bus.write64(at + 8 + 8 * i as u32, c.g[*reg][0]);
        }
        let answer = match target {
            PLAYER_CLOSE => {
                let p = c.bus.read32(OPEN_MUTATE_INPUT);
                if p != 0 {
                    for i in 0..9 {
                        let word = c.bus.read32(OPEN_CLOSE_WORDS + 4 * i);
                        put32(c, p + 4 * i, word);
                    }
                }
                0
            }
            HOOK_ALLOC_FN => {
                if c.bus.read32(OPEN_MUTATE_PLAYER) != 0 {
                    put32(c, PLAYER + P_PARAM_BUFFER, OPEN_BUFFER);
                    let name = c.bus.read32(OPEN_NEXT_NAME);
                    put32(c, PLAYER + P_PARAM_NAME, name);
                    for off in [P_PARAM_F1C, P_PARAM_F24] {
                        let word = c.bus.read32(PLAYER + off);
                        put32(c, PLAYER + off, (word == 0) as u32);
                    }
                }
                OPEN_ALLOCATED
            }
            AV_PLAYER_OPEN_FILE | AV_PLAYER_OPEN_MEM => OPEN_PLAYER,
            _ => unreachable!(),
        };
        c.g[V0][0] = sx(answer);
        c.pc = if c.bus.read32(OPEN_UNWIND) == n {
            0xdead_0500 + 0x10 * n
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! fake_open_params {
        ($name:ident, $target:expr, $argc:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OPEN_GATE) != OPEN_MAGIC {
                    return fall_back(c);
                }
                open_params_call(c, $target, $argc);
            }
        };
    }

    fake_open_params!(
        fake_open_params_close,
        PLAYER_CLOSE,
        1,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_open_params!(
        fake_open_params_alloc,
        HOOK_ALLOC_FN,
        5,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_open_params!(
        fake_open_params_file,
        AV_PLAYER_OPEN_FILE,
        7,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_open_params!(
        fake_open_params_mem,
        AV_PLAYER_OPEN_MEM,
        5,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    fn open_params_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, p: u32) {
        for (slot, f) in [
            (0x0025_35f8, fake_open_params_close as fn(&mut Cpu)),
            (0x0025_3ad0, fake_open_params_alloc as fn(&mut Cpu)),
            (0x003a_de08, fake_open_params_file as fn(&mut Cpu)),
            (0x003a_ddc0, fake_open_params_mem as fn(&mut Cpu)),
        ] {
            hook(slot, f);
        }
        put32(c, OPEN_GATE, OPEN_MAGIC);
        put32(c, OPEN_UNWIND, (seed % 4).wrapping_sub(1));
        put32(c, OPEN_MUTATE_INPUT, 0);
        put32(c, OPEN_MUTATE_PLAYER, (seed / 4) % 2);
        put32(
            c,
            OPEN_NEXT_NAME,
            [0, NAME_BYTES + 0x20][(seed / 8) as usize % 2],
        );
        put32(c, OPEN_CALLS, 0);
        noise(c, r, OPEN_LOG, 3 * OPEN_LOG_STRIDE);
        noise(c, r, PLAYER - 0x40, 0xc0);
        c.bus.write8(NAME_BYTES, 0);
        c.bus.write8(NAME_BYTES + 0x10, b'm');
        c.bus.write8(NAME_BYTES + 0x20, b'n');
        for at in [p, OPEN_CLOSE_WORDS] {
            let mut params = vid_engine_player_default_open_params();
            if seed & 1 != 0 {
                params.words = std::array::from_fn(|_| r.next_u32());
            }
            params.words[0] = r.next_u32();
            params.words[1] = [0, NAME_BYTES, NAME_BYTES + 0x10][(seed / 4) as usize % 3];
            params.words[2] = pick(r, &[0, 1, 0xffff_ffff]);
            params.words[4] = pick(r, &[0, 1, 0x8000_0000]);
            for (i, word) in params.words.iter().enumerate() {
                put32(c, at + 4 * i as u32, *word);
            }
        }
        put32(c, RCMP_SYS + RCMP_ALLOC, HOOK_ALLOC_FN);
        let mem_dir = r.next_u32();
        put32(c, RCMP_SYS + RCMP_MEM_DIR, mem_dir);
        args(c, &[PLAYER, p, r.next_u32(), r.next_u32()]);
    }

    /// Both overlap directions, exact self-copy and scale overwritten by the copy; Close can
    /// replace the input, allocation changes live fields, and each of the three calls unwinds.
    #[test]
    fn vid_engine_player_open_alias_boundary() {
        store_v0!(t, a_vid_engine_player_open);
        run(t, PLAYER_OPEN, SEEDS, &|c, r, seed| {
            let p = [
                PARAMS,
                PLAYER - 0x10,
                PLAYER - 4,
                PLAYER,
                PLAYER + 4,
                PLAYER + 0x10,
                PLAYER + P_OPEN_PARAMS,
                PLAYER + P_OPEN_PARAMS + 4,
            ][(seed / 4) as usize % 8];
            open_params_fixture(c, r, seed, p);
            if seed / 16 % 2 != 0 {
                put32(c, OPEN_MUTATE_INPUT, p);
            }
        });
    }

    /// Close consumes only `this`; its old pointer/a2/a3 are not inputs to the owned API.
    fn open_value_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == PLAYER_CLOSE {
            let mut call = *call;
            call[2..5].fill(0);
            fakes::Map::As(call)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    /// Defaults and arbitrary word bits, null/empty/nonempty names, both flags, live fields
    /// changed by allocation, and all three unwind points, against the real pointer consumer.
    #[test]
    fn vid_engine_player_open_value_boundary() {
        fn t(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let this = arg(c, 0);
            let params = VidEngineOpenParams {
                words: std::array::from_fn(|i| c.bus.read32(PARAMS + 4 * i as u32)),
            };
            let result = vid_engine_player_open_value(c, this, params);
            done(c, ra, result);
            let result = c.g[V0][0] as u32;
            put32(c, RES, result);
        }
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d00_0005, 0);
                c.pc = PLAYER_OPEN;
                open_params_fixture(c, &mut r, seed, PARAMS);
            },
            open_value_map,
            &[],
        );
    }

    #[test]
    fn vid_engine_player_open_value_keeps_owned_params() {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, 0x6d00_0005, 0);
        open_params_fixture(&mut c, &mut r, 0, PARAMS);
        put32(&mut c, OPEN_MUTATE_INPUT, PARAMS);
        let mut params = vid_engine_player_default_open_params();
        params.words[0] = OPEN_BUFFER;
        params.words[6] = 1;
        params.words[8] = 0xffc1_2345;
        assert_eq!(
            vid_engine_player_open_value(&mut c, PLAYER, params).unwrap(),
            1
        );
        for (i, word) in params.words[..8].iter().enumerate() {
            assert_eq!(c.bus.read32(PLAYER + P_OPEN_PARAMS + 4 * i as u32), *word);
        }
        assert_eq!(c.bus.read32(PLAYER + P_OPTION_34), params.words[8]);
        assert_eq!(c.bus.read32(PLAYER + P_VOLUME), params.words[8]);
        assert_eq!(c.bus.read32(PLAYER + P_AV_PLAYER), OPEN_PLAYER);
        assert_eq!(c.bus.read32(OPEN_CALLS), 3);
        let at = OPEN_LOG + 2 * OPEN_LOG_STRIDE;
        assert_eq!(c.bus.read32(at), AV_PLAYER_OPEN_MEM);
        assert_eq!(c.bus.read64(at + 8), sx(OPEN_ALLOCATED));
        assert_eq!(c.bus.read64(at + 16), sx(OPEN_BUFFER));
        assert_eq!(c.bus.read64(at + 32), 0);
        assert_eq!(c.bus.read64(at + 40), 1);
    }

    /// Every combination of the seven conditions (a decoder, a sink, the force argument, paused,
    /// a waiting frame, a wanted redraw, finished): slot 5 with the argument, or slot 4 with the
    /// current frame and the cleared flag.
    #[test]
    fn vid_engine_player_render_boundary() {
        run(
            a_vid_engine_player_render,
            0x0025_3890,
            256,
            &|c, r, seed| {
                noise(c, r, PLAYER, 0x60);
                put32(c, PLAYER + P_AV_PLAYER, if seed & 1 == 0 { 0 } else { AV });
                put32(c, PLAYER + P_SINK, if seed & 2 == 0 { 0 } else { SINK });
                put32(c, PLAYER + P_PAUSED, (seed >> 3) & 1);
                put32(c, PLAYER + P_NEW_FRAME, (seed >> 4) & 1);
                put32(c, PLAYER + P_REDRAW, (seed >> 5) & 1);
                put32(c, PLAYER + P_FINISHED, (seed >> 6) & 1);
                put32(c, SINK + SINK_VTABLE, VT_SINK);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_FRAME, d, NO1);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_REDRAW, d, NO2);
                let force = if (seed >> 2) & 1 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                args(c, &[PLAYER, force]);
            },
        );
    }

    /// `MEM_Free(p)` with the other argument registers passing through.
    #[test]
    fn vid_engine_mem_free_boundary() {
        store_v0!(t, a_vid_engine_mem_free);
        run(t, 0x0025_3af8, SEEDS, &|c, r, _| {
            arm2(c, r);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Random arguments: the result is `fmt`, nothing else observable.
    #[test]
    fn vid_engine_debug_printf_stub_boundary() {
        store_v0!(t, a_debug_printf_stub);
        run(t, 0x0025_3b18, SEEDS, &|c, r, _| {
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn vd_debug_printf_stub_boundary() {
        store_v0!(t, a_debug_printf_stub);
        run(t, 0x0025_4e20, SEEDS, &|c, r, _| {
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// The static initializer called with `(1, 0xffff)`.
    #[test]
    fn vid_engine_player_global_ctors_boundary() {
        run(
            a_vid_engine_player_global_ctors,
            0x0025_4330,
            SEEDS,
            &|c, r, _| {
                arm2(c, r);
            },
        );
    }

    // --- The texture sink. -----------------------------------------------------------------------

    /// Random float bits, the two stored.
    #[test]
    fn vd_texture_sink_set_frame_rate_boundary() {
        run(
            a_vd_texture_sink_set_frame_rate,
            0x0025_4400,
            SEEDS,
            &|c, r, _| {
                noise(c, r, SINK, 0x80);
                args(c, &[SINK]);
            },
        );
    }

    /// Frames of several heights (powers of two and sums of them: one to five strips) and widths
    /// (zero, below 16, exact and ragged columns, negative); the pixels after the header or at
    /// the offset; the screen size words ordinary and with bit 31 set; the alloc hook and the
    /// texture slot at functions nowhere; the real `VD_FloorLog2` and `SetFrameSize` run. The
    /// result is the sink; height 0 halts only the typed side (not tested).
    #[test]
    fn vd_texture_sink_ctor_boundary() {
        store_v0!(t, a_vd_texture_sink_ctor);
        run2(t, 0x0025_4410, SEEDS, &|c, r, seed| {
            arm2(c, r);
            script(c, r);
            device(c, r);
            noise(c, r, SINK2, 0x60);
            let width = pick(r, &[16, 32, 40, 48, 5, 15, 17, 0, 0xfff0, 0xfffb, 80, 33]);
            let height = pick(r, &[1, 2, 3, 7, 8, 12, 33, 100, 256, 65, 480, 0x40, 31]);
            image(c, r, width, height);
            put32(c, RCMP_SYS + RCMP_ALLOC, NO1);
            let random = r.next_u32();
            let mem_dir = pick(r, &[0x400, 0, random]);
            put32(c, RCMP_SYS + RCMP_MEM_DIR, mem_dir);
            let depth = r.next_u32();
            put32(c, SINK_DEPTH, depth);
            args(c, &[SINK2, r.next_u32(), FRAME2, DEV, r.next_u32() % 40]);
            let _ = seed;
        });
    }

    /// One to three columns of one to three strips: the wait (0 to 3 polls), the viewport and
    /// state calls, the layer bits in the render state, the cell texture ids stored, the quad
    /// vertices (compared through the dump of the buffer at every quad call: positions, colours,
    /// texture corners). Floats random (the PS2 rules), the strip heights small integers.
    #[test]
    fn vd_texture_sink_draw_frame_boundary() {
        run2(
            a_vd_texture_sink_draw_frame,
            0x0025_48d0,
            SEEDS,
            &|c, r, seed| {
                script(c, r);
                device(c, r);
                noise(c, r, SINK2, 0x60);
                put32(c, SINK2 + S_DEVICE, DEV);
                let columns = 1 + seed % 3;
                let strips = 1 + (seed / 3) % 3;
                put32(
                    c,
                    SINK2 + S_COLUMNS,
                    if seed % 17 == 0 { 0 } else { columns },
                );
                put32(c, SINK2 + S_STRIPS, if seed % 19 == 0 { 0 } else { strips });
                for i in 0..3 {
                    let h = pick(r, &[1, 8, 16, 32, 64, 100]);
                    put32(c, SINK2 + S_STRIP_HEIGHTS + 4 * i, h);
                }
                let layer = pick(r, &[0, 1, 5, 31, 32, 0xffff_ffff]);
                put32(c, SINK2 + S_LAYER, layer);
                for off in [S_SIZE_A, S_SIZE_B, S_SIZE_C, S_CELL_SCALE, S_ROW_SCALE] {
                    let random = r.next_u32();
                    let v = pick(
                        r,
                        &[0x3f80_0000, 0x4000_0000, 0x3f00_0000, 0x4120_0000, random],
                    );
                    put32(c, SINK2 + off, v);
                }
                cells(c, r, 9);
                args(c, &[SINK2]);
            },
        );
    }

    /// One to three columns of one to three strips; a frame given (stored) or 0 (the image read
    /// through address 4); the pixels after the header or at the offset; the texture upload
    /// calls over the cells, then the draw.
    #[test]
    fn vd_texture_sink_upload_frame_boundary() {
        run2(
            a_vd_texture_sink_upload_frame,
            0x0025_4c48,
            SEEDS,
            &|c, r, seed| {
                arm2(c, r);
                device(c, r);
                noise(c, r, SINK2, 0x60);
                let columns = 1 + seed % 3;
                let strips = 1 + (seed / 3) % 3;
                put32(
                    c,
                    SINK2 + S_COLUMNS,
                    if seed % 17 == 0 { 0 } else { columns },
                );
                put32(c, SINK2 + S_STRIPS, if seed % 19 == 0 { 0 } else { strips });
                for i in 0..3 {
                    let h = pick(r, &[1, 8, 16, 32, 64, 100]);
                    put32(c, SINK2 + S_STRIP_HEIGHTS + 4 * i, h);
                }
                cells(c, r, 9);
                let width = pick(r, &[16, 32, 48]);
                let height = pick(r, &[8, 16, 100, 0xfff0]);
                image(c, r, width, height);
                let frame = if seed % 6 == 5 { 0 } else { FRAME2 };
                args(c, &[SINK2, frame]);
            },
        );
    }

    /// The draw call with the four argument registers passing through.
    #[test]
    fn vd_texture_sink_redraw_boundary() {
        store_v0!(t, a_vd_texture_sink_redraw);
        run(t, 0x0025_4da0, SEEDS, &|c, r, _| {
            arm2(c, r);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// The allocator hook (a function nowhere) with the size, the sink class name and the
    /// table's memory type.
    #[test]
    fn vd_alloc_boundary() {
        store_v0!(t, a_vd_alloc);
        run(t, 0x0025_5670, SEEDS, &|c, r, _| {
            put32(c, RCMP_SYS + RCMP_ALLOC, NO1);
            let random = r.next_u32();
            let mem_dir = pick(r, &[0x400, 0, random]);
            put32(c, RCMP_SYS + RCMP_MEM_DIR, mem_dir);
            args(c, &[r.next_u32()]);
        });
    }

    #[test]
    fn vd_alloc_2_boundary() {
        store_v0!(t, a_vd_alloc);
        run(t, 0x0025_56b0, SEEDS, &|c, r, _| {
            put32(c, RCMP_SYS + RCMP_ALLOC, NO1);
            let random = r.next_u32();
            let mem_dir = pick(r, &[0x400, 0, random]);
            put32(c, RCMP_SYS + RCMP_MEM_DIR, mem_dir);
            args(c, &[r.next_u32()]);
        });
    }

    /// The free hook (a function nowhere) with all four argument registers passing through.
    #[test]
    fn vd_free_boundary() {
        store_v0!(t, a_vd_free);
        run(t, 0x0025_5750, SEEDS, &|c, r, _| {
            put32(c, RCMP_SYS + RCMP_FREE, NO2);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    // ===========================================================================================
    // Third list. New fakes have their own gate word (`GATE3`) and answer slots.
    // ===========================================================================================

    const GATE3: u32 = DATA + 0x5500;
    const ANSWER3: u32 = DATA + 0x5510;
    const MAGIC3: u32 = 0x6d00_0003;
    const A3_SEND: u32 = 0;
    const A3_UTIL_CREATE: u32 = 1;
    const A3_UTIL_CONNECT: u32 = 2;
    const A3_LINK_DESTROY: u32 = 3;
    const A3_UTIL_DESTROY: u32 = 4;
    const A3_UTIL_COMPLETE: u32 = 5;
    const A3_LINK_CREATE: u32 = 6;
    const A3_LINK_STATUS: u32 = 7;
    const A3_SPRINTF: u32 = 8;
    const A3_VD_STATIC: u32 = 9;
    const A3_YIELD: u32 = 10;
    const A3_SERVICE: u32 = 11;
    const ANSWERS3: u32 = 12;

    macro_rules! fake_callee3 {
        ($name:ident, $idx:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE3) != MAGIC3 {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER3 + 4 * $idx));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee3!(
        fake_link_send,
        A3_SEND,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_util_create,
        A3_UTIL_CREATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_util_connect,
        A3_UTIL_CONNECT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_link_destroy,
        A3_LINK_DESTROY,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_util_destroy,
        A3_UTIL_DESTROY,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_util_complete,
        A3_UTIL_COMPLETE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_link_create,
        A3_LINK_CREATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_link_status,
        A3_LINK_STATUS,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_sprintf,
        A3_SPRINTF,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_vd_static,
        A3_VD_STATIC,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_yield,
        A3_YIELD,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee3!(
        fake_service,
        A3_SERVICE,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// The packet script of `NetGameLinkRecv`: call `n` reads the 16-byte entry `n` at `PKT`
    /// (`result`, `kind`, `len`, `fill`); a positive result writes the kind and length bytes and
    /// 0x40 payload bytes `fill + j` into the buffer (`a1`). Entries not written answer 0.
    const PKT_N: u32 = DATA + 0xa700;
    const PKT: u32 = DATA + 0xa710;

    fn fake_link_recv(c: &mut Cpu) {
        if c.bus.read32(GATE3) != MAGIC3 {
            return fall_back(c);
        }
        let n = c.bus.read32(PKT_N);
        c.bus.write32(PKT_N, n + 1);
        let e = PKT + 16 * (n % 16);
        let result = c.bus.read32(e);
        if result != 0 {
            let buf = c.g[A1][0] as u32;
            let (kind, len, fill) = (
                c.bus.read32(e + 4),
                c.bus.read32(e + 8),
                c.bus.read32(e + 12),
            );
            c.bus.write8(buf + 2, kind as u8);
            c.bus.write8(buf + 3, len as u8);
            for j in 0..0x40 {
                c.bus.write8(buf + 4 + j, fill.wrapping_add(j) as u8);
            }
        }
        c.g[V0][0] = sx(result);
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the third list's fakes and gate them on for this machine.
    fn arm3(c: &mut Cpu, r: &mut Rng) {
        macro_rules! slots {
            ($(($sh:ident, $name:ident, $fake:ident)),* $(,)?) => {
                [$((ssx3_game_base::ports::named(stringify!(ssx3_ee::$sh::$name)), $fake as fn(&mut Cpu))),*]
            };
        }
        let table: [(u32, fn(&mut Cpu)); 13] = slots![
            (s14, OVERRIDE_003E6B10, fake_link_recv),
            (s14, OVERRIDE_003E6C80, fake_link_send),
            (s14, OVERRIDE_003E6E08, fake_util_create),
            (s14, OVERRIDE_003E6F40, fake_util_connect),
            (s14, OVERRIDE_003E67F8, fake_link_destroy),
            (s14, OVERRIDE_003E6E70, fake_util_destroy),
            (s14, OVERRIDE_003E6FC8, fake_util_complete),
            (s14, OVERRIDE_003E66F0, fake_link_create),
            (s14, OVERRIDE_003E6958, fake_link_status),
            (s15, OVERRIDE_00417828, fake_sprintf),
            (s06, OVERRIDE_00254E60, fake_vd_static),
            (s14, OVERRIDE_003E5398, fake_yield),
            (s14, OVERRIDE_003E5928, fake_service),
        ];
        for (slot, f) in table {
            hook(slot, f);
        }
        c.bus.write32(GATE3, MAGIC3);
        for i in 0..ANSWERS3 {
            let random = r.next_u32();
            let v = pick(r, &[0, 1, 5, random]);
            c.bus.write32(ANSWER3 + 4 * i, v);
        }
        c.bus.write32(PKT_N, 0);
        for i in 0..16 * 4 {
            c.bus.write32(PKT + 4 * i, 0);
        }
    }

    /// The channel, its vtable, the link status record, the packet buffers and a nonzero place
    /// for the link and utility handles.
    const CHAN: u32 = DATA + 0xa000;
    const LSTAT: u32 = DATA + 0xa100;
    const VT_CHAN: u32 = DATA + 0xa400;
    const SRC3: u32 = DATA + 0xa500;
    const DST3: u32 = DATA + 0xa600;
    const HANDLE: u32 = DATA + 0xa800;

    /// A channel in `state` over random contents, with its vtable (slot 2 at a function
    /// nowhere, a delta) and a word at `+0` (the base class' open flag).
    fn channel(c: &mut Cpu, r: &mut Rng, state: u32) {
        noise(c, r, CHAN, 0x40);
        put32(c, CHAN + CH_STATE, state);
        put32(c, CHAN + CH_VTABLE, VT_CHAN);
        let d = delta(r);
        slot(c, VT_CHAN, 8 * CH_SLOT_DISCONNECT, d, NO1);
    }

    /// The small-data floats the channel reads.
    fn dsock_floats(c: &mut Cpu) {
        put32(c, DSOCK_LATENCY_INIT, 0x3dcc_cccd);
        put32(c, DSOCK_MS_TO_S, 0x3a83_126f);
        put32(c, DSOCK_LATENCY_KEEP, 0x3e4c_cccd);
    }

    /// The link status: a tick gap around the timeout, the open byte, the late time (also with
    /// bit 31 set), the channel's latency (also inf, NaN) and the packet-error word.
    fn link_status(c: &mut Cpu, r: &mut Rng) {
        noise(c, r, LSTAT, 0x80);
        let diff = pick(r, &[0, 30000, 30001, 0xffff_fffb, 1, 0x7fff_ffff]);
        let last = r.next_u32();
        put32(c, LSTAT + LS_RCVD_LAST, last);
        put32(c, LSTAT + LS_TICK, last.wrapping_add(diff));
        let open = pick(r, &[0, 1, 1, 0x80]);
        c.bus.write8(LSTAT + LS_IS_OPEN, open as u8);
        let random = r.next_u32();
        let late = pick(
            r,
            &[
                0,
                1,
                500,
                1000,
                1500,
                30000,
                0x8000_0001,
                0xffff_ffff,
                random,
            ],
        );
        put32(c, LSTAT + LS_LATE, late);
        let random = r.next_u32();
        let latency = pick(
            r,
            &[
                0x3dcc_cccd,
                0,
                0x3f80_0000,
                0x7f80_0000,
                0x7fc0_0000,
                random,
            ],
        );
        put32(c, CHAN + CH_LATENCY, latency);
        let pe = pick(r, &[0, 1, 7]);
        put32(c, CHAN + CH_PACKET_ERROR, pe);
        dsock_floats(c);
    }

    /// The packet script: `(result, kind, len)` per call.
    fn packets(c: &mut Cpu, list: &[(u32, u32, u32)]) {
        for (i, (result, kind, len)) in list.iter().enumerate() {
            let e = PKT + 16 * i as u32;
            put32(c, e, *result);
            put32(c, e + 4, *kind);
            put32(c, e + 8, *len);
            put32(c, e + 12, 0x10 * (i as u32 + 1));
        }
    }

    /// The video static initializer called with `(1, 0xffff)`, `a2`, `a3` random.
    #[test]
    fn vd_global_ctors_boundary() {
        run(a_vd_global_ctors, 0x0025_57c0, SEEDS, &|c, r, _| {
            arm3(c, r);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// The free hook (a function nowhere) with all four argument registers passing through.
    #[test]
    fn vd_free_2_boundary() {
        store_v0!(t, a_vd_free_2);
        run(t, 0x0025_5778, SEEDS, &|c, r, _| {
            put32(c, RCMP_SYS + RCMP_FREE, NO2);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Random contents: the vtable, the 0.1 latency, four words cleared; the base constructor
    /// runs for real; the result is `self`.
    #[test]
    fn c_dsock_channel_ctor_boundary() {
        store_v0!(t, a_c_dsock_channel_ctor);
        run(t, 0x0025_6698, SEEDS, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            dsock_floats(c);
            args(c, &[CHAN, r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Closed, connecting and connected channels (the real disconnect destroys the fake link
    /// and utility handles), `flags` with bit 0 clear and set (the delete hook).
    #[test]
    fn c_dsock_channel_dtor_boundary() {
        run(a_c_dsock_channel_dtor, 0x0025_66e8, SEEDS, &|c, r, _| {
            arm(c, r);
            arm3(c, r);
            zero_stack(c);
            let state = pick(r, &[0, 1, 2, 3]);
            channel(c, r, state);
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[CHAN, flags, r.next_u32(), r.next_u32()]);
        });
    }

    /// Connected and not; scripts of one to three packets: results 1, 5, 0 (empty link), -1,
    /// kinds 5 and 4 (the error word), lengths 0 (dropped), 3, 5, 0x20, 0x40 against capacities
    /// 0, 4, 0x10, 0x40, 0x100, -1 (too long: dropped, next packet).
    #[test]
    fn c_dsock_channel_recv_boundary() {
        store_v0!(t, a_c_dsock_channel_recv);
        run(t, 0x0025_6730, 300, &|c, r, seed| {
            arm3(c, r);
            zero_stack(c);
            let state = if seed % 11 == 0 {
                pick(r, &[0, 1, 3])
            } else {
                2
            };
            channel(c, r, state);
            noise(c, r, DST3, 0x100);
            let mut list = Vec::new();
            for _ in 0..1 + seed % 3 {
                let result = pick(r, &[1, 1, 1, 5, 0, 0xffff_ffff]);
                let kind = pick(r, &[5, 5, 5, 4]);
                let len = pick(r, &[0, 3, 5, 0x20, 0x40]);
                list.push((result, kind, len));
            }
            packets(c, &list);
            let maxlen = pick(r, &[0, 4, 0x10, 0x40, 0x100, 0xffff_ffff]);
            args(c, &[CHAN, DST3, maxlen, r.next_u32()]);
        });
    }

    /// Connected and not; the error word set or clear; lengths 0, 1, 3, 0x20, 0x40, -1; the
    /// link's answer 0, 1, 5, -1, random (the result is "greater than 0"); the real copy.
    #[test]
    fn c_dsock_channel_send_boundary() {
        store_v0!(t, a_c_dsock_channel_send);
        run(t, 0x0025_67e0, 300, &|c, r, seed| {
            arm3(c, r);
            zero_stack(c);
            let state = if seed % 7 == 0 { pick(r, &[0, 1]) } else { 2 };
            channel(c, r, state);
            let err = if seed % 5 == 0 { r.next_u32() | 1 } else { 0 };
            put32(c, CHAN + CH_ERROR, err);
            noise(c, r, SRC3, 0x100);
            let len = pick(r, &[0, 1, 3, 0x20, 0x40, 0xffff_ffff]);
            let random = r.next_u32();
            let sent = pick(r, &[0, 1, 5, 0xffff_ffff, random]);
            put32(c, ANSWER3 + 4 * A3_SEND, sent);
            args(c, &[CHAN, SRC3, len, r.next_u32()]);
        });
    }

    /// The utility object created (a handle) or not; ports below and above 16 bits; the virtual
    /// disconnect at a function nowhere with a delta; the real `SetOpen`.
    fn open_fixture(c: &mut Cpu, r: &mut Rng) {
        arm3(c, r);
        zero_stack(c);
        let state = pick(r, &[0, 1, 2]);
        channel(c, r, state);
        let util = pick(r, &[0, HANDLE, 5]);
        put32(c, ANSWER3 + 4 * A3_UTIL_CREATE, util);
        let random = r.next_u32();
        let port = pick(r, &[80, 0x1_2345, 0xffff, 0, random]);
        args(c, &[CHAN, r.next_u32(), port, r.next_u32()]);
    }

    #[test]
    fn c_dsock_channel_listen_boundary() {
        run(a_c_dsock_channel_listen, 0x0025_6860, SEEDS, &|c, r, _| {
            open_fixture(c, r)
        });
    }

    /// As `listen`; the error word (random contents) is cleared first.
    #[test]
    fn c_dsock_channel_connect_boundary() {
        run(a_c_dsock_channel_connect, 0x0025_68f8, SEEDS, &|c, r, _| {
            open_fixture(c, r)
        });
    }

    /// Closed channels (nothing happens) and open ones with and without link and utility
    /// handles (the real `ResetState`); the argument registers pass through.
    #[test]
    fn c_dsock_channel_disconnect_boundary() {
        run(
            a_c_dsock_channel_disconnect,
            0x0025_6998,
            SEEDS,
            &|c, r, _| {
                arm3(c, r);
                zero_stack(c);
                let state = pick(r, &[0, 1, 2, 3]);
                channel(c, r, state);
                let link = pick(r, &[0, HANDLE]);
                put32(c, CHAN + CH_GAME_LINK, link);
                let util = pick(r, &[0, HANDLE]);
                put32(c, CHAN + CH_GAME_UTIL, util);
                let open = pick(r, &[0, 1]);
                put32(c, CHAN, open);
                args(c, &[CHAN, r.next_u32(), r.next_u32(), r.next_u32()]);
            },
        );
    }

    /// States 0 to 5 and a huge one: connecting and connected run the real callees over the
    /// fake utility, link and status.
    #[test]
    fn c_dsock_channel_update_boundary() {
        run(a_c_dsock_channel_update, 0x0025_6a00, 400, &|c, r, _| {
            arm3(c, r);
            zero_stack(c);
            // The switch's jump table (`.rodata` is zero in the test machine).
            for (i, w) in [
                0x0025_6a4cu32,
                0x0025_6a34,
                0x0025_6a44,
                0x0025_6a4c,
                0x0025_6a4c,
            ]
            .into_iter()
            .enumerate()
            {
                put32(c, 0x0048_0460 + 4 * i as u32, w);
            }
            let state = pick(r, &[0, 1, 2, 3, 4, 5, 0xffff_ffff, 1, 2]);
            channel(c, r, state);
            link_status(c, r);
            let complete = pick(r, &[0, 0x1234]);
            put32(c, ANSWER3 + 4 * A3_UTIL_COMPLETE, complete);
            let create = pick(r, &[0, 0x5678]);
            put32(c, ANSWER3 + 4 * A3_LINK_CREATE, create);
            let status = pick(r, &[0, LSTAT, LSTAT]);
            put32(c, ANSWER3 + 4 * A3_LINK_STATUS, status);
            args(c, &[CHAN, r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// No connection yet, a connection and no link, a connection and a link (state 2).
    #[test]
    fn c_dsock_channel_update_connecting_boundary() {
        run(
            a_c_dsock_channel_update_connecting,
            0x0025_6a58,
            SEEDS,
            &|c, r, _| {
                arm3(c, r);
                channel(c, r, 1);
                let complete = pick(r, &[0, 0x1234, 0x1234]);
                put32(c, ANSWER3 + 4 * A3_UTIL_COMPLETE, complete);
                let create = pick(r, &[0, 0x5678]);
                put32(c, ANSWER3 + 4 * A3_LINK_CREATE, create);
                args(c, &[CHAN, r.next_u32(), r.next_u32(), r.next_u32()]);
            },
        );
    }

    /// No status record; the tick gap 0, 30000 (kept), 30001 (timed out: state 3), negative;
    /// the link closed (the virtual disconnect, error word) or open (the latency smoothed:
    /// late times 0 to 30000 and with bit 31 set, latencies including inf and NaN, the cap at
    /// 1); the packet-error word clear or set (state 4).
    #[test]
    fn c_dsock_channel_update_connected_boundary() {
        run(
            a_c_dsock_channel_update_connected,
            0x0025_6aa8,
            600,
            &|c, r, _| {
                arm3(c, r);
                zero_stack(c);
                channel(c, r, 2);
                link_status(c, r);
                let status = pick(r, &[0, LSTAT, LSTAT, LSTAT]);
                put32(c, ANSWER3 + 4 * A3_LINK_STATUS, status);
                args(c, &[CHAN, r.next_u32(), r.next_u32(), r.next_u32()]);
            },
        );
    }

    /// The latency word, returned as float bits in `f0`.
    #[test]
    fn dsock_channel_v05_boundary() {
        fn t(c: &mut Cpu) {
            a_dsock_channel_v05(c);
            let v = c.f[0];
            c.bus.write32(RES, v);
        }
        run(t, 0x0025_6ba8, SEEDS, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN]);
        });
    }

    /// The base class' slots: nothing, 0, 0, 0, 0 and the derived class' 1.
    #[test]
    fn c_dsock_channel_base_update_boundary() {
        store_v0!(t, a_c_dsock_channel_base_update);
        run(t, 0x0026_7dc8, 20, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN]);
        });
    }

    #[test]
    fn c_dsock_channel_base_is_connected_boundary() {
        store_v0!(t, a_c_dsock_channel_base_is_connected);
        run(t, 0x0026_7dd0, 20, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN]);
        });
    }

    #[test]
    fn c_dsock_channel_base_v06_boundary() {
        store_v0!(t, a_c_dsock_channel_base_v06);
        run(t, 0x0026_7de8, 20, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN]);
        });
    }

    #[test]
    fn c_dsock_channel_base_recv_boundary() {
        store_v0!(t, a_c_dsock_channel_base_recv);
        run(t, 0x0026_7df0, 20, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN, DST3, 8]);
        });
    }

    #[test]
    fn c_dsock_channel_base_send_boundary() {
        store_v0!(t, a_c_dsock_channel_base_send);
        run(t, 0x0026_7df8, 20, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN, SRC3, 8]);
        });
    }

    #[test]
    fn c_dsock_channel_v06_boundary() {
        store_v0!(t, a_c_dsock_channel_v06);
        run(t, 0x0026_7e10, 20, &|c, r, _| {
            noise(c, r, CHAN, 0x40);
            args(c, &[CHAN]);
        });
    }

    /// No decoder (returns at once); with one: a redraw wanted or not (slot 5 or slot 4 with the
    /// frame), the next frame due or not (slot 6 and the decode, or the redraw flag), a frame
    /// or none (the finished word is kept or the audio-done poll answers it after 0 to 2 more
    /// rounds); ends with the new-frame word cleared. Combinations that never finish are not
    /// generated (a frame in hand needs a finished word).
    #[test]
    fn vid_engine_player_play_blocking_boundary() {
        run(
            a_vid_engine_player_play_blocking,
            0x0025_3748,
            256,
            &|c, r, seed| {
                arm(c, r);
                arm3(c, r);
                zero_stack(c);
                noise(c, r, PLAYER, 0x60);
                noise(c, r, AV, 0x80);
                put32(c, PLAYER + P_AV_PLAYER, if seed % 7 == 0 { 0 } else { AV });
                put32(c, PLAYER + P_SINK, SINK);
                put32(c, SINK + SINK_VTABLE, VT_SINK);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_FRAME, d, NO1);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_REDRAW, d, NO2);
                let d = delta(r);
                slot(c, VT_SINK, 8 * SINK_SLOT_UPDATE, d, NO1);
                put32(c, GRAPHICS_MAN, DEV);
                put32(c, DEV + DEVICE_VTABLE, VT_DEV);
                let d = delta(r);
                slot(c, VT_DEV, 8 * DEVICE_SLOT_SERVICE, d, NO2);
                let due = seed & 1;
                let decode = if seed & 2 != 0 { 5 } else { 0 };
                let frame0 = if seed & 4 != 0 { 0x1234 } else { 0 };
                let frame_after = if due != 0 { decode } else { frame0 };
                let finished0 = if seed & 8 != 0 || frame_after != 0 {
                    0x55
                } else {
                    0
                };
                put32(c, ANSWER + 4 * A_FRAME_DUE, due);
                put32(c, ANSWER + 4 * A_DECODE, decode);
                put32(c, ANSWER + 4 * A_AUDIO_DONE, 1);
                put32(c, POLL_K, (seed >> 4) % 3);
                put32(c, PLAYER + P_FRAME, frame0);
                put32(c, PLAYER + P_FINISHED, finished0);
                put32(c, PLAYER + P_REDRAW, (seed >> 5) & 1);
                args(c, &[PLAYER]);
            },
        );
    }

    // ===========================================================================================
    // Fourth list. The one new fake has its own gate word (`GATE4`).
    // ===========================================================================================

    const GATE4: u32 = DATA + 0x5600;
    const ANSWER4: u32 = DATA + 0x5604;
    const LOG4: u32 = DATA + 0x5610;
    const MAGIC4: u32 = 0x6d00_0004;

    /// `MEM_AllocNamedAlignedHook`: records the eight argument registers (whole) and answers.
    fn fake_alloc_hook(c: &mut Cpu) {
        if c.bus.read32(GATE4) != MAGIC4 {
            return fall_back(c);
        }
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(LOG4 + 8 * i as u32, c.g[r][0]);
        }
        c.g[V0][0] = sx(c.bus.read32(ANSWER4));
        c.pc = c.g[RA][0] as u32;
    }

    fn arm4(c: &mut Cpu, r: &mut Rng) {
        hook(0x0025_2f60, fake_alloc_hook);
        c.bus.write32(GATE4, MAGIC4);
        let v = r.next_u32();
        c.bus.write32(ANSWER4, v);
        for i in 0..16 {
            c.bus.write32(LOG4 + 4 * i, 0);
        }
    }

    /// Alignments below, at and above 0x3f (and negative ones); the answer and `t0`..`t3` pass
    /// through. The fake records the arguments it received, so the alignment is compared.
    #[test]
    fn movie_player_ssx_alloc_mem_boundary() {
        store_v0!(t, a_movie_player_ssx_alloc_mem);
        run(t, 0x0025_3ad0, SEEDS, &|c, r, seed| {
            arm4(c, r);
            let align = match seed % 6 {
                0 => 0x3f,
                1 => 0x40,
                2 => 0xffff_fff0,
                3 => 0,
                4 => 0x80 + 4 * (r.next_u32() % 64),
                _ => r.next_u32() % 0x80,
            };
            args(c, &[r.next_u32(), r.next_u32(), align, r.next_u32()]);
        });
    }

    /// The pool words (for both tables) and the destination words random; three paths by seed:
    /// priority mismatch, `initialize == 0`, and the full fill.
    fn colours_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, dst: u32) {
        let gp = c.g[GP][0] as u32;
        noise(c, r, gp - 0x4dc0, 0x260);
        noise(c, r, dst, 0x3a0);
        let (init, prio) = match seed % 3 {
            0 => (1 + seed % 7, r.next_u32() & 0xfff),
            1 => (0, 0xffff),
            _ => (r.next_u32() | 1, 0xffff),
        };
        args(c, &[init, prio]);
    }

    #[test]
    fn vid_engine_player_static_init_boundary() {
        run(
            a_vid_engine_player_static_init,
            0x0025_3b58,
            90,
            &|c, r, seed| colours_fixture(c, r, seed, 0x4d_2538),
        );
    }

    #[test]
    fn vd_static_init_boundary() {
        run(a_vd_static_init, 0x0025_4e60, 90, &|c, r, seed| {
            colours_fixture(c, r, seed, 0x4d_28b8)
        });
    }

    #[test]
    fn vd_sink_base_flush_boundary() {
        run(
            a_vd_sink_base_flush_00255668,
            0x0025_5668,
            20,
            &|c, r, _| noise(c, r, DATA + 0x100, 0x40),
        );
    }

    /// To the event or a scanline a round, `pc` put back after an event, the halt after 99,999
    /// rounds.
    #[test]
    fn wait_round_stops_at_each_event() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_round(c, &mut rounds, "stuck").is_ok());
                }
            },
        );
        assert_eq!(w.events, [(40_000, 0x1234), (80_000, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_round(c, &mut rounds, "stuck").is_ok() {}
            },
        );
        assert_eq!(w.halts, [(99_999 * LINE, 0x1234, "stuck".into())]);
        assert_eq!(w.end, (99_999 * LINE, 0x1234));
    }
}

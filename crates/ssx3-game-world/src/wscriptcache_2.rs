//! `wscriptcache_2` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-2`): the RCMP decoder wrappers, the Sony MPEG codec object
//! helpers and the MPEG-2 bit reader / extension-header parsers.
//!
//! The decoder/codec objects, the MPEG-2 globals, the reader `layer_data` and its bitstream
//! buffer stay in guest RAM at their original addresses and layouts, reached through the named
//! offsets below. Calls into code that is still register-level stay `call_full` calls by address
//! with whole 64-bit argument lanes (same-unit callees included), so the call logs match the
//! generated bodies'. The virtual calls (`RCMP_DECODER_*` and the codec slots) read the gcc
//! 2.9x slot `{ i16 delta; i16; u32 fn }`, add the signed delta to `this` and pass the same whole
//! lanes as the generated bodies.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by the old body):
//!
//! - `RCMP_DECODER_GetChunk` (0x003b06b0): its `0x20`-byte frame passes the private 4-byte word
//!   at `sp+0` as the result pointer (`a2 = sp`) to the decoder's function at `self+8` with
//!   `(self, self+4)` (return address 0x003b06d8) and returns the word the callee wrote there.
//!   Frontier: the callee-written 4-byte out word at the old frame's `sp+0`.
//!
//! Floats: `mpeg2_sequence_extension` performs the frame-rate and width/height arithmetic
//! (`cvt.s.w`, `div.s`, `mul.s`) through [`FpuF32`] in the old instruction order;
//! `rcmp_decoder_get_frame_rate` returns the `f0` the codec method left; `ps2_sony_codec_internal_v06`
//! returns the raw float bits loaded from the global. All other functions only move raw float
//! bits. Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing in loops (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), stale argument registers for callees that ignore them, and
//! incidental `v0`/FPU leftovers of void functions (except where the old body leaves a returned
//! value, as in `ps2_sony_codec_internal_free_frame` and `rcmp_static_init_destroy`). Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RCMP_DECODER_RELEASE_CODEC: u32 = 0x003b_0538;
const RCMP_SYSTEM_CTOR: u32 = 0x003b_0410;
const SHP_FREE: u32 = 0x003b_2b68;
const FEED_BITSTREAM: u32 = 0x003b_0b40;
const POP_FREE_FRAME: u32 = 0x003b_10d0;
const GET_PICTURE: u32 = 0x003b_0fb8;
const PS2_SONY_CODEC_INTERNAL_CTOR: u32 = 0x003b_0948;
const SCE_MPEG_GET_PICTURE: u32 = 0x0040_2a10;
const SCE_MPEG_IS_END: u32 = 0x0040_2b38;
const MPEG2_GET_BITS: u32 = 0x003b_1300;
const MPEG2_GET_BITS1: u32 = 0x003b_1270;
const MPEG2_SHOW_BITS: u32 = 0x003b_1258;
const MPEG2_FLUSH_BUFFER: u32 = 0x003b_1290;
const MPEG2_FLUSH_BUFFER32: u32 = 0x003b_1340;
const MPEG2_MARKER_BIT: u32 = 0x003b_2360;
const MPEG2_ERROR: u32 = 0x003b_11e8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The current MPEG `layer_data*` (`ld`, `D_0050A088`).
const LD_PTR: u32 = 0x0050_a088;

/// `layer_data` fields.
#[cfg(all(test, feature = "ee-reference"))]
const LAYER_RDPTR: u32 = 0x00;
const LAYER_BFR: u32 = 0x04;
const LAYER_INCNT: u32 = 0x08;
const LAYER_MPEG2_FLAG: u32 = 0x420;
const LAYER_SCALABLE_MODE: u32 = 0x424;
const LAYER_PICT_SCAL: u32 = 0x430;

/// `RCMP_DECODER` / `func_003B0600_sObj` fields.
const DECODER_CODEC: u32 = 0x14;
const DECODER_DTOR_VTABLE: u32 = 0x18;
const DECODER_LOADED: u32 = 0x00;
const DECODER_ARG: u32 = 0x04;
const DECODER_LOAD: u32 = 0x08;

/// `PS2_SONY_CODEC_INTERNAL` fields.
const CODEC_WIDTH: u32 = 0x08;
const CODEC_HEIGHT: u32 = 0x0c;
const CODEC_FRAME_NUMBER: u32 = 0x10;
const CODEC_USED_LIST: u32 = 0x18;
const CODEC_FREE_LIST: u32 = 0x20;
const CODEC_WORK_BUFFER: u32 = 0x2c;
const CODEC_MPEG: u32 = 0x30;
const CODEC_CHUNK_BUFFER: u32 = 0x78;

/// `PS2_SONY_FRAME` and its embedded `RCON_DLNode` fields.
const FRAME_SHAPE: u32 = 0x04;
const FRAME_NEXT: u32 = 0x08;
const FRAME_PREV: u32 = 0x0c;
const FRAME_REFS: u32 = 0x10;
const NODE_NEXT: u32 = 0x00;
const NODE_PREV: u32 = 0x04;
const NODE_UNLINKED: u64 = 0x0b;
const FRAME_REFS_ONE: u64 = 1;
const FRAME_NODE_DELTA: u32 = 0x08;

/// `SHAPE` header fields.
const SHAPE_FLAGS: u32 = 0x0c;
const SHAPE_DATA_OFFSET: u32 = 0x10;
const SHAPE_DATA: u32 = 0x10;
const SHAPE_FLAG_EXTERNAL: u32 = 0x1000;

/// The RCMP allocator/system object (`D_00509430`) and its function slots.
const RCMP_SYSTEM_ADDR: u32 = 0x0050_9430;
const ALLOCATOR_FN: u32 = 0x0050_9430;
const ALLOCATOR_FREE: u32 = 0x0050_9434;
const ALLOCATOR_FLAGS: u32 = 0x0050_9438;
const RCMP_SYSTEM_VTABLE_SLOT: u32 = 0x0050_943c;

/// The three RCMP vtables stored at object `+0`.
const RCMP_DECODER_DTOR_VTABLE_VALUE: u32 = 0x0045_68a8;
const PS2_SONY_CODEC_VTABLE_VALUE: u32 = 0x0045_6850;
const RCMP_SYSTEM_VTABLE_VALUE: u32 = 0x0045_6890;

/// Allocator tag argument for `PS2_SONY_CODEC_INTERNAL_Create`.
const ALLOC_TAG: u64 = 0x0049_53e8;
const ALLOC_SIZE: u64 = 0x80;

/// The MPEG-2 chunk-tag table and frame-rate table.
const MPEG2_CHUNK_TAGS: u32 = 0x0049_5448;
const FRAME_RATE_TABLE: u32 = 0x0044_c388;

/// MPEG-2 marker-bit strings.
const MARKER_SEQUENCE_EXTENSION: u32 = 0x0049_54b8;
const MARKER_PICTURE_DISPLAY_FIRST: u32 = 0x0049_5538;
const MARKER_PICTURE_DISPLAY_SECOND: u32 = 0x0049_5568;
const MARKER_PICTURE_SPATIAL_FIRST: u32 = 0x0049_5598;
const MARKER_PICTURE_SPATIAL_SECOND: u32 = 0x0049_55d0;
const STR_TEMPORAL_SCALABILITY: u32 = 0x0049_5608;

/// MPEG-2 header globals.
const D_5095DC: u32 = 0x0050_95dc;
const D_509520: u32 = 0x0050_9520;
const MPEG2_PROGRESSIVE_SEQUENCE: u32 = 0x0050_9524;
const D_509528: u32 = 0x0050_9528;
const D_50952C: u32 = 0x0050_952c;
const D_509530: u32 = 0x0050_9530;
const D_509534: u32 = 0x0050_9534;
const D_5094EC: u32 = 0x0050_94ec;
const D_5094F0: u32 = 0x0050_94f0;
const D_5094F4: u32 = 0x0050_94f4;
const D_5094F8: u32 = 0x0050_94f8;
const D_509504: u32 = 0x0050_9504;
const FRAME_RATE: u32 = 0x0050_9508;
const D_509510: u32 = 0x0050_9510;
const D_509514: u32 = 0x0050_9514;
const D_509518: u32 = 0x0050_9518;
const MPEG2_PICTURE_STRUCTURE: u32 = 0x0050_9584;
const MPEG2_TOP_FIELD_FIRST: u32 = 0x0050_9588;
const D_509598: u32 = 0x0050_9598;
const D_5095C0: u32 = 0x0050_95c0;
const D_5095D0: u32 = 0x0050_95d0;
const D_5095F8: u32 = 0x0050_95f8;
const D_5095FC: u32 = 0x0050_95fc;
const D_509600: u32 = 0x0050_9600;
const D_509604: u32 = 0x0050_9604;
const D_509608: u32 = 0x0050_9608;
const D_50960C: u32 = 0x0050_960c;

/// Loop back-edge heads (event delivery points).
const FLUSH_BUFFER_LOOP_HEAD: u32 = 0x003b_12c0;
const FLUSH_BUFFER32_LOOP_HEAD: u32 = 0x003b_1368;
const PICTURE_DISPLAY_LOOP_HEAD: u32 = 0x003b_2060;

/// `MPEG2_extra_bit_information` dispatcher entry points.
const EXTRA_BITS_ENTRY: u32 = 0x003b_2318;
const EXTRA_BITS_PRE_CHECK: u32 = 0x003b_232c;
const EXTRA_BITS_CHECK: u32 = 0x003b_2330;
const EXTRA_BITS_PEEK: u32 = 0x003b_2338;
const EXTRA_BITS_DONE: u32 = 0x003b_2348;
const EXTRA_BITS_END: u32 = 0x003b_235c;
const EXTRA_BITS_GET1_RETURN: u32 = 0x003b_2340;

/// The float constant `400.0f` (`0x43c80000`) used by `sequence_extension`.
const FLOAT_400: FpuF32 = FpuF32(0x43c8_0000);

/// State the native `MPEG2_extra_bit_information` keeps across a back-edge unwind.
#[derive(Default)]
struct ExtraBitsState {
    count: u32,
    saved_ra: u64,
    saved_s0: u64,
}

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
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

/// Read the virtual slot `{ i16 delta; i16; u32 fn }` at `vt + off`: `(delta, fn)`.
#[inline]
fn vslot(c: &mut Cpu, vt: u32, off: u32) -> (u64, u32) {
    let delta = c.lh(vt.wrapping_add(off));
    let func = rd32(c, vt.wrapping_add(off + 4));
    (delta, func)
}

/// The adjusted receiver `this + delta` (32-bit add, sign-extended into the whole lane).
#[inline]
fn virtual_this(obj: u32, delta: u64) -> u64 {
    sx(obj.wrapping_add(delta as u32))
}

/// Signed division by 16 truncated toward zero, as the compiler emits for `x / 16`.
#[inline]
fn div16_trunc(x: i32) -> i32 {
    x.wrapping_add(if x < 0 { 0x0f } else { 0 }) >> 4
}

/// The `Flush_Buffer` / `Flush_Buffer32` byte-fill loop shared by both bit readers.
fn flush_fill(c: &mut Cpu, ld: u32, mut bit_count: u64, head: u32) -> u64 {
    let ptr = ld;
    loop {
        let rdptr = c.lw(ptr);
        let shift = 0x18u32.wrapping_sub(bit_count as u32);
        let old_bfr = c.lw(ptr.wrapping_add(LAYER_BFR)) as u32;
        bit_count = sx((bit_count as u32).wrapping_add(8));
        let byte = c.lbu(rdptr as u32) as u32;
        let more = (bit_count as i64) < 25;
        let next = sx((rdptr as u32).wrapping_add(1));
        let shifted = byte.wrapping_shl(shift & 31);
        wr32(c, ptr, next as u32);
        let bfr = old_bfr | shifted;
        wr32(c, ptr.wrapping_add(LAYER_BFR), bfr);
        if !more {
            break;
        }
        if crate::events::event_due(c) {
            crate::events::deliver_event_here(c, head);
        }
    }
    bit_count
}

// --- RCMP_DECODER_dtor / SetCodec / ReleaseCodec. ---------------------------------------------

/// `void RCMP_DECODER_dtor(RCMP_DECODER* self, int flags)` (0x3b04a0): install the decoder
/// vtable at `+0x18`, release the codec, and free the decoder when bit 0 of the whole `flags`
/// register is set. The `ReleaseCodec` call forwards the incoming `a1`..`a3` lanes, as the old
/// body leaves them set.
pub fn rcmp_decoder_dtor(c: &mut Cpu, self_full: u64, flags_full: u64, a2: u64, a3: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(DECODER_DTOR_VTABLE),
        RCMP_DECODER_DTOR_VTABLE_VALUE as u64,
    );
    call_full(
        c,
        RCMP_DECODER_RELEASE_CODEC,
        [self_full, flags_full, a2, a3, 0, 0, 0, 0],
    )?;
    if flags_full & 1 != 0 {
        let free = rd32(c, ALLOCATOR_FREE);
        call_full(c, free, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `int RCMP_DECODER_SetCodec(RCMP_DECODER* self, Codec* codec, int a2)` (0x3b04f8): store the
/// codec at `+0x14` and `a2` at `+0`, then call `codec->v02(self, a2)`. The `a3` lane carries the
/// slot delta, as the old body's `lh` leaves it.
pub fn rcmp_decoder_set_codec(
    c: &mut Cpu,
    decoder_full: u64,
    codec_full: u64,
    a2_full: u64,
) -> R<u64> {
    let decoder = decoder_full as u32;
    let codec = codec_full as u32;
    wr32(c, decoder.wrapping_add(DECODER_CODEC), codec);
    wr32(c, decoder, a2_full as u32);
    let vt = rd32(c, codec);
    let (delta, func) = vslot(c, vt, 0x10);
    let this = virtual_this(codec, delta);
    call_full(c, func, [this, decoder_full, a2_full, delta, 0, 0, 0, 0])
}

/// `void RCMP_DECODER_ReleaseCodec(RCMP_DECODER* self)` (0x3b0538): if a codec is set at `+0x14`,
/// call its destructor slot with flags 3, then clear the field. The old body leaves `a2 = obj`
/// and the incoming `a3` set for the call.
pub fn rcmp_decoder_release_codec(c: &mut Cpu, self_full: u64, a3: u64) -> R<()> {
    let this = self_full as u32;
    let obj_full = c.lw(this.wrapping_add(DECODER_CODEC));
    if obj_full != 0 {
        let obj = obj_full as u32;
        let vt = rd32(c, obj);
        let (delta, func) = vslot(c, vt, 0x08);
        let target_this = virtual_this(obj, delta);
        call_full(c, func, [target_this, 3, obj_full, a3, 0, 0, 0, 0])?;
        wr32(c, this.wrapping_add(DECODER_CODEC), 0);
    }
    Ok(())
}

// --- RCMP_DECODER_GetFrameNumber / GetFrameRate. -----------------------------------------------

/// `int RCMP_DECODER_GetFrameNumber(RCMP_DECODER* self)` (0x3b0580): return `codec->v04()` or 0
/// when no codec is set. The incoming `a2`/`a3` lanes are forwarded with `a1 = codec`.
pub fn rcmp_decoder_get_frame_number(c: &mut Cpu, decoder_full: u64, a2: u64, a3: u64) -> R<u64> {
    let obj_full = c.lw((decoder_full as u32).wrapping_add(DECODER_CODEC));
    if obj_full == 0 {
        return Ok(0);
    }
    let obj = obj_full as u32;
    let vt = rd32(c, obj);
    let (delta, func) = vslot(c, vt, 0x20);
    let this = virtual_this(obj, delta);
    call_full(c, func, [this, obj_full, a2, a3, 0, 0, 0, 0])
}

/// `float RCMP_DECODER_GetFrameRate(RCMP_DECODER* self)` (0x3b05c0): return `codec->v05()` or
/// 0.0 when no codec is set. The codec method's result is the `f0` it leaves.
pub fn rcmp_decoder_get_frame_rate(c: &mut Cpu, decoder_full: u64, a2: u64, a3: u64) -> R<FpuF32> {
    let obj_full = c.lw((decoder_full as u32).wrapping_add(DECODER_CODEC));
    if obj_full == 0 {
        return Ok(FpuF32::ZERO);
    }
    let obj = obj_full as u32;
    let vt = rd32(c, obj);
    let (delta, func) = vslot(c, vt, 0x28);
    let this = virtual_this(obj, delta);
    call_full(c, func, [this, obj_full, a2, a3, 0, 0, 0, 0])?;
    Ok(FpuF32(c.f[0]))
}

// --- RCMP_DECODER_DecodeFrame. -----------------------------------------------------------------

/// `int RCMP_DECODER_DecodeFrame(sObj* self, int a1)` (0x3b0600): load the codec when needed
/// through `self->load(self, self->arg, self)` and call `codec->v03(a1)`, or return 0 when none
/// is present. The load and virtual calls forward the incoming `a3` lane.
pub fn rcmp_decoder_decode_frame(c: &mut Cpu, self_full: u64, a1_full: u64, a3: u64) -> R<u64> {
    let this = self_full as u32;
    let mut codec_full = c.lw(this.wrapping_add(DECODER_CODEC));
    if codec_full == 0 {
        if c.lw(this.wrapping_add(DECODER_LOADED)) == 0 {
            let load = rd32(c, this.wrapping_add(DECODER_LOAD));
            let arg = c.lw(this.wrapping_add(DECODER_ARG));
            call_full(c, load, [self_full, arg, self_full, a3, 0, 0, 0, 0])?;
        }
        codec_full = c.lw(this.wrapping_add(DECODER_CODEC));
    }
    if codec_full == 0 {
        return Ok(0);
    }
    let codec = codec_full as u32;
    let vt = rd32(c, codec);
    let (delta, func) = vslot(c, vt, 0x18);
    let this2 = virtual_this(codec, delta);
    call_full(c, func, [this2, a1_full, codec_full, a3, 0, 0, 0, 0])
}

// --- AV_ChunkInit / RCMP_DECODER_InitCallbacks / RCMP_MakeCallbacks. ---------------------------

/// `AV_Chunk* AV_ChunkInit(AV_Chunk* self)` (0x3b0720): clear the three state words and return
/// the whole incoming `self`.
pub fn av_chunk_init(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    wr32(c, this.wrapping_add(4), 0);
    wr32(c, this.wrapping_add(8), 0);
    wr32(c, this, 0);
    Ok(self_full)
}

/// `void* RCMP_DECODER_InitCallbacks(RCMP_DECODER* self)` (0x3b0738): clear the callback words,
/// set the state word to 2, and return the whole incoming `self`.
pub fn rcmp_decoder_init_callbacks(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(0x0c), 2);
    wr32(c, this.wrapping_add(4), 0);
    wr32(c, this.wrapping_add(8), 0);
    Ok(self_full)
}

/// `RCMP_CALLBACKS* RCMP_MakeCallbacks(self, open, close, read, arg)` (0x3b0758): store the four
/// callback words (the fourth arrives in `t0`) and return the whole incoming `self`.
pub fn rcmp_make_callbacks(
    c: &mut Cpu,
    self_full: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
) -> R<u64> {
    let this = self_full as u32;
    wr32(c, this.wrapping_add(0x0c), t0 as u32);
    wr32(c, this, a1 as u32);
    wr32(c, this.wrapping_add(4), a2 as u32);
    wr32(c, this.wrapping_add(8), a3 as u32);
    Ok(self_full)
}

// --- RCMP_StaticInitDestroy. -------------------------------------------------------------------

/// `void* RCMP_StaticInitDestroy(int init, int prio)` (0x3b0770): when the whole 64-bit `prio`
/// equals `0xffff`, construct the global RCMP system if the whole `init` is nonzero, otherwise
/// install its vtable in the system slot. Returns the old `v0` (0xffff on the non-static path,
/// the vtable on the no-init path, the constructor's result otherwise).
pub fn rcmp_static_init_destroy(
    c: &mut Cpu,
    init_full: u64,
    prio_full: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    if prio_full != 0xffff {
        return Ok(0xffff);
    }
    if init_full == 0 {
        wr32(c, RCMP_SYSTEM_VTABLE_SLOT, RCMP_SYSTEM_VTABLE_VALUE);
        return Ok(RCMP_SYSTEM_VTABLE_VALUE as u64);
    }
    call_full(
        c,
        RCMP_SYSTEM_CTOR,
        [sx(RCMP_SYSTEM_ADDR), prio_full, a2, a3, 0, 0, 0, 0],
    )
}

// --- PS2_SONY_CODEC_INTERNAL_FreeFrame / ctor / NodataCallback / v06. --------------------------

/// `void PS2_SONY_FRAME::~PS2_SONY_FRAME(Frame* self, int flags)` (0x3b08e0): free the shape
/// when present, mark both links 7, and free the frame when bit 0 of the whole `flags` is set.
/// Returns the old `v0` (7 when not freed, the free function's result when freed).
pub fn ps2_sony_codec_internal_free_frame(
    c: &mut Cpu,
    self_full: u64,
    flags_full: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let this = self_full as u32;
    let shape_full = c.lw(this.wrapping_add(FRAME_SHAPE));
    if shape_full != 0 {
        call_full(c, SHP_FREE, [shape_full, flags_full, a2, a3, 0, 0, 0, 0])?;
        wr32(c, this.wrapping_add(FRAME_SHAPE), 0);
    }
    wr32(c, this.wrapping_add(FRAME_PREV), 7);
    let no_delete = flags_full & 1 == 0;
    wr32(c, this.wrapping_add(FRAME_NEXT), 7);
    if no_delete {
        Ok(7)
    } else {
        let free = rd32(c, ALLOCATOR_FREE);
        call_full(c, free, [self_full, 0, 0, 0, 0, 0, 0, 0])
    }
}

/// `PS2_SONY_CODEC_INTERNAL* PS2_SONY_CODEC_INTERNAL_ctor(self)` (0x3b0948): install the codec
/// vtable, initialise both embedded frame lists as self-referential heads, and clear the work and
/// chunk buffer pointers. Returns the whole incoming `self`.
pub fn ps2_sony_codec_internal_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    let head1 = sx(this.wrapping_add(CODEC_USED_LIST));
    let head2 = sx(this.wrapping_add(CODEC_FREE_LIST));
    wr32(c, this.wrapping_add(CODEC_USED_LIST), 3);
    wr32(c, this, PS2_SONY_CODEC_VTABLE_VALUE);
    wr32(c, this.wrapping_add(CODEC_USED_LIST + 4), 3);
    wr32(c, this.wrapping_add(CODEC_USED_LIST), head1 as u32);
    wr32(c, this.wrapping_add(CODEC_USED_LIST + 4), head1 as u32);
    wr32(c, this.wrapping_add(CODEC_USED_LIST), head1 as u32);
    wr32(c, this.wrapping_add(CODEC_USED_LIST + 4), head1 as u32);
    wr32(c, this.wrapping_add(CODEC_FREE_LIST), 3);
    wr32(c, this.wrapping_add(CODEC_FREE_LIST + 4), 3);
    wr32(c, this.wrapping_add(CODEC_FREE_LIST), head2 as u32);
    wr32(c, this.wrapping_add(CODEC_FREE_LIST + 4), head2 as u32);
    wr32(c, this.wrapping_add(CODEC_FREE_LIST), head2 as u32);
    wr32(c, this.wrapping_add(CODEC_FREE_LIST + 4), head2 as u32);
    wr32(c, this.wrapping_add(CODEC_WORK_BUFFER), 0);
    wr32(c, this.wrapping_add(CODEC_CHUNK_BUFFER), 0);
    Ok(self_full)
}

/// `int RCMP_mpegNoDataCallback(self, arg, source)` (0x3b0b10): call
/// `feedChunk(a0=source, a1=self, a2=arg, a3=incoming)` and return 1.
pub fn ps2_sony_codec_internal_nodata_callback(
    c: &mut Cpu,
    self_full: u64,
    arg_full: u64,
    source_full: u64,
    a3: u64,
) -> R<u64> {
    call_full(
        c,
        FEED_BITSTREAM,
        [source_full, self_full, arg_full, a3, 0, 0, 0, 0],
    )?;
    Ok(1)
}

/// `float PS2_SONY_CODEC_INTERNAL_v06()` (0x3b0fa8): return the raw float bits in the global
/// frame-rate word.
pub fn ps2_sony_codec_internal_v06(c: &mut Cpu) -> R<FpuF32> {
    Ok(FpuF32(rd32(c, FRAME_RATE)))
}

// --- PS2_SONY_CODEC_INTERNAL_GetPicture / DecodeFrame / PopFreeFrame / Create. ----------------

/// `Frame* PS2_SONY_CODEC_INTERNAL_GetPicture(self)` (0x3b0fb8): take a free frame, locate its
/// shape pixel data, call `sceMpegGetPicture` with the old signed macroblock count, increment
/// the frame number, and return the frame. The `PopFreeFrame` call forwards the incoming `a1`..
/// `a3` lanes, which the old body leaves untouched.
pub fn ps2_sony_codec_internal_get_picture(
    c: &mut Cpu,
    self_full: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let this = self_full as u32;
    let item_full = call_full(c, POP_FREE_FRAME, [self_full, a1, a2, a3, 0, 0, 0, 0])?;
    let item = item_full as u32;
    let shape_full = c.lw(item.wrapping_add(FRAME_SHAPE));
    let shape = shape_full as u32;
    let flags = c.lw(shape.wrapping_add(SHAPE_FLAGS)) as u32;
    let data = if flags & SHAPE_FLAG_EXTERNAL == 0 {
        sx(shape.wrapping_add(SHAPE_DATA))
    } else {
        let offset = c.lw(shape.wrapping_add(SHAPE_DATA_OFFSET)) as u32;
        sx(shape.wrapping_add(offset))
    };
    let width = c.lw(this.wrapping_add(CODEC_WIDTH)) as u32 as i32;
    let height = c.lw(this.wrapping_add(CODEC_HEIGHT)) as u32 as i32;
    let product = div16_trunc(width).wrapping_mul(height);
    let macroblocks = div16_trunc(product);
    let a3_bool = (product >= 0) as u64;
    let mpeg = sx(this.wrapping_add(CODEC_MPEG));
    call_full(
        c,
        SCE_MPEG_GET_PICTURE,
        [mpeg, data, sx(macroblocks as u32), a3_bool, 0, 0, 0, 0],
    )?;
    let old_number = c.lw(this.wrapping_add(CODEC_FRAME_NUMBER)) as u32;
    wr32(
        c,
        this.wrapping_add(CODEC_FRAME_NUMBER),
        old_number.wrapping_add(1),
    );
    Ok(item_full)
}

/// `Frame* PS2_SONY_CODEC_INTERNAL_DecodeFrame(self, int limit)` (0x3b1050): while the MPEG
/// stream is not at its end, decode another picture; call the release slot on the previous frame
/// when nonzero, and stop when the frame number is not less than the whole 64-bit `limit`.
pub fn ps2_sony_codec_internal_decode_frame(
    c: &mut Cpu,
    self_full: u64,
    limit_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let mut item: u64 = 0;
    loop {
        if item != 0 {
            let vt = rd32(c, this);
            let (delta, func) = vslot(c, vt, 0x30);
            let target_this = virtual_this(this, delta);
            call_full(c, func, [target_this, item, 0, 0, 0, 0, 0, 0])?;
        }
        let ended = call_full(
            c,
            SCE_MPEG_IS_END,
            [sx(this.wrapping_add(CODEC_MPEG)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        if ended != 0 {
            return Ok(0);
        }
        item = call_full(c, GET_PICTURE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        let number = c.lw(this.wrapping_add(CODEC_FRAME_NUMBER));
        if number >= limit_full {
            return Ok(item);
        }
    }
}

/// `Frame* PS2_SONY_CODEC_INTERNAL_PopFreeFrame(self)` (0x3b10d0): unlink the first node of the
/// free list (`self+0x20`), append it to the used list (`self+0x18`), set its reference count to
/// 1 and return the frame (`node - 8`), or 0 when the list is empty.
pub fn ps2_sony_codec_internal_pop_free_frame(c: &mut Cpu, self_full: u64) -> R<u64> {
    let base = self_full as u32;
    let head = sx(base.wrapping_add(CODEC_FREE_LIST));
    let node_full = c.lw(base.wrapping_add(CODEC_FREE_LIST));
    if node_full == head {
        return Ok(0);
    }
    let node = node_full as u32;
    let next = c.lw(node.wrapping_add(NODE_NEXT));
    let prev = c.lw(node.wrapping_add(NODE_PREV));
    let item_full = if node_full == 0 {
        0
    } else {
        sx(node.wrapping_sub(FRAME_NODE_DELTA))
    };
    let item = item_full as u32;
    let used_head = sx(base.wrapping_add(CODEC_USED_LIST));
    c.sw(prev as u32, next);
    let mut node_ptr = sx(item.wrapping_add(FRAME_NODE_DELTA));
    if item_full == 0 {
        node_ptr = 0;
    }
    c.sw((next as u32).wrapping_add(NODE_PREV), prev);
    c.sw(node.wrapping_add(NODE_PREV), NODE_UNLINKED);
    let one = FRAME_REFS_ONE;
    c.sw(node, NODE_UNLINKED);
    let old_prev = c.lw((used_head as u32).wrapping_add(NODE_PREV));
    c.sw(old_prev as u32, node_ptr);
    c.sw((used_head as u32).wrapping_add(NODE_PREV), node_ptr);
    c.sw(node_ptr as u32, used_head);
    c.sw((node_ptr as u32).wrapping_add(NODE_PREV), old_prev);
    c.sw(item.wrapping_add(FRAME_REFS), one);
    Ok(item_full)
}

/// `PS2_SONY_CODEC_INTERNAL* PS2_SONY_CODEC_INTERNAL_Create()` (0x3b11a0): allocate 0x80 bytes
/// through the global allocator (with the `t0` flags lane) and construct the codec.
pub fn ps2_sony_codec_internal_create(c: &mut Cpu) -> R<u64> {
    let alloc = rd32(c, ALLOCATOR_FN);
    let flags = c.lw(ALLOCATOR_FLAGS);
    let ptr = call_full(c, alloc, [ALLOC_TAG, ALLOC_SIZE, 0, 0, flags, 0, 0, 0])?;
    call_full(c, PS2_SONY_CODEC_INTERNAL_CTOR, [ptr, 0, 0, 0, 0, 0, 0, 0])
}

// --- RCMP_IsMpegChunkTag. ----------------------------------------------------------------------

/// `bool RCMP_IsMpegChunkTag(int tag)` (0x3b11f0): whether the whole 64-bit `tag` equals either
/// sign-extended word of the chunk-tag table.
pub fn rcmp_is_mpeg_chunk_tag(c: &mut Cpu, tag_full: u64) -> R<u64> {
    let mut at = MPEG2_CHUNK_TAGS;
    let mut index: u64 = 0;
    loop {
        let word = c.lw(at);
        index = sx((index as u32).wrapping_add(1));
        if word == tag_full {
            return Ok(1);
        }
        let more = index < 2;
        at = sx(at.wrapping_add(4)) as u32;
        if !more {
            return Ok(0);
        }
    }
}

// --- MPEG-2 bit reader. ------------------------------------------------------------------------

/// `void MPEG2_Initialize_Buffer(void* data)` (0x3b1228): reset the bit reader's pointer,
/// accumulator and bit count, then call `Flush_Buffer(0)` (forwarding `a1`..`a3`, which the old
/// body leaves set).
pub fn mpeg2_initialize_buffer(c: &mut Cpu, data_full: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    let ld = c.lw(LD_PTR) as u32;
    c.sw(ld, data_full);
    c.sw(ld.wrapping_add(LAYER_BFR), 0);
    c.sw(ld.wrapping_add(LAYER_INCNT), 0);
    call_full(c, MPEG2_FLUSH_BUFFER, [0, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

/// `unsigned MPEG2_Show_Bits(int n)` (0x3b1258): peek the top `n` bits of the bit accumulator
/// (`Bfr >> (-n & 31)`), sign-extended like the generated `srl`/`sx`.
pub fn mpeg2_show_bits(c: &mut Cpu, n_full: u64) -> R<u64> {
    let n = n_full as u32;
    let ld = c.lw(LD_PTR) as u32;
    let bfr = c.lw(ld.wrapping_add(LAYER_BFR)) as u32;
    let shift = 0u32.wrapping_sub(n) & 31;
    Ok(sx(bfr >> shift))
}

/// `void MPEG2_Flush_Buffer(int n)` (0x3b1290): shift `n` bits out of the accumulator and refill
/// bytes while the bit count is below 25.
pub fn mpeg2_flush_buffer(c: &mut Cpu, n_full: u64) -> R<()> {
    let n = n_full as u32;
    let ld = c.lw(LD_PTR) as u32;
    let old_bfr = c.lw(ld.wrapping_add(LAYER_BFR)) as u32;
    let old_count = c.lw(ld.wrapping_add(LAYER_INCNT)) as u32;
    let bfr = old_bfr.wrapping_shl(n & 31);
    let mut bit_count = sx(old_count.wrapping_sub(n));
    wr32(c, ld.wrapping_add(LAYER_BFR), bfr);
    if (bit_count as i64) < 25 {
        bit_count = flush_fill(c, ld, bit_count, FLUSH_BUFFER_LOOP_HEAD);
    }
    let ld2 = c.lw(LD_PTR) as u32;
    wr32(c, ld2.wrapping_add(LAYER_INCNT), bit_count as u32);
    Ok(())
}

/// `unsigned MPEG2_Get_Bits(int n)` (0x3b1300): peek `n` bits (`Show_Bits`), consume them
/// (`Flush_Buffer`), and return the peeked value. Both calls forward the incoming `a1`..`a3`
/// lanes the old body leaves set.
pub fn mpeg2_get_bits(c: &mut Cpu, n_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let bits = call_full(c, MPEG2_SHOW_BITS, [n_full, a1, a2, a3, 0, 0, 0, 0])?;
    call_full(c, MPEG2_FLUSH_BUFFER, [n_full, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(bits)
}

/// `void MPEG2_Flush_Buffer32(void)` (0x3b1340): clear the accumulator and refill bytes while
/// the bit count (32 less than stored) is below 25.
pub fn mpeg2_flush_buffer32(c: &mut Cpu) -> R<()> {
    let ld = c.lw(LD_PTR) as u32;
    let old_count = c.lw(ld.wrapping_add(LAYER_INCNT)) as u32;
    let mut bit_count = sx(old_count.wrapping_sub(0x20));
    wr32(c, ld.wrapping_add(LAYER_BFR), 0);
    if (bit_count as i64) < 25 {
        bit_count = flush_fill(c, ld, bit_count, FLUSH_BUFFER32_LOOP_HEAD);
    }
    let ld2 = c.lw(LD_PTR) as u32;
    wr32(c, ld2.wrapping_add(LAYER_INCNT), bit_count as u32);
    Ok(())
}

/// `unsigned MPEG2_Get_Bits32(void)` (0x3b13a8): peek 32 bits, flush them, return the peeked
/// value. The `Flush_Buffer32` call receives the live `a0` left by `Show_Bits` and the incoming
/// `a1`..`a3` lanes, as the old body leaves them.
pub fn mpeg2_get_bits32(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let bits = call_full(c, MPEG2_SHOW_BITS, [0x20, a1, a2, a3, 0, 0, 0, 0])?;
    let live_a0 = c.g[A0][0];
    call_full(c, MPEG2_FLUSH_BUFFER32, [live_a0, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(bits)
}

// --- MPEG-2 extension headers. -----------------------------------------------------------------

/// `void MPEG2_sequence_extension(void)` (0x3b1ab0): parse the sequence-extension header. The
/// frame-rate ratio and the width/height scale arithmetic go through [`FpuF32`] in the old
/// instruction order; globals are re-read after calls where the generated body reloads them.
pub fn mpeg2_sequence_extension(c: &mut Cpu) -> R<()> {
    let ld = c.lw(LD_PTR) as u32;
    wr32(c, ld.wrapping_add(LAYER_MPEG2_FLAG), 1);
    wr32(c, ld.wrapping_add(LAYER_SCALABLE_MODE), 0);
    wr32(c, D_5095DC, 0);
    let v1 = call_full(c, MPEG2_GET_BITS, [8, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_509520, v1);
    let v2 = call_full(c, MPEG2_GET_BITS, [1, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, MPEG2_PROGRESSIVE_SEQUENCE, v2);
    let v3 = call_full(c, MPEG2_GET_BITS, [2, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_509528, v3);
    let hext = call_full(c, MPEG2_GET_BITS, [2, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let vext = call_full(c, MPEG2_GET_BITS, [2, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let brext = call_full(c, MPEG2_GET_BITS, [0xc, 0, 0, 0, 0, 0, 0, 0])? as u32;
    call_full(
        c,
        MPEG2_MARKER_BIT,
        [MARKER_SEQUENCE_EXTENSION as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let vbvext = call_full(c, MPEG2_GET_BITS, [8, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let v8 = call_full(c, MPEG2_GET_BITS, [1, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_50952C, v8);
    let v9 = call_full(c, MPEG2_GET_BITS, [2, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_509530, v9);
    let v10 = call_full(c, MPEG2_GET_BITS, [5, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let d530 = c.lw(D_509530) as u32;
    let numerator = FpuF32::from_i32(d530.wrapping_add(1) as i32);
    let denominator = FpuF32::from_i32(v10.wrapping_add(1) as i32);
    let index = c.lw(D_509510) as u32;
    let table_addr = FRAME_RATE_TABLE.wrapping_add(index.wrapping_shl(2));
    let d520 = c.lw(D_509520) as u32;
    let ratio = numerator.div(denominator);
    let base = FpuF32(rd32(c, table_addr));
    wr32(c, D_509534, v10);
    let rate = base * ratio;
    wr32(c, FRAME_RATE, rate.0);
    if (d520 >> 7) & 1 == 0 {
        wr32(c, D_5094EC, ((d520 as i32) >> 4) as u32);
        wr32(c, D_5094F0, d520 & 0xf);
    } else if d520 & 0xf == 5 {
        wr32(c, D_5094EC, 133);
        wr32(c, D_5094F0, 8);
    }
    let d514 = c.lw(D_509514) as u32;
    let d4f8 = c.lw(D_5094F8) as u32;
    let d4f4 = c.lw(D_5094F4) as u32;
    let d518 = c.lw(D_509518) as u32;
    let new514 = d514.wrapping_add(brext.wrapping_shl(18));
    let f0 = FpuF32::from_i32(new514 as i32) * FLOAT_400;
    let new4f8 = vext.wrapping_shl(12) | (d4f8 & 0xfff);
    let new4f4 = hext.wrapping_shl(12) | (d4f4 & 0xfff);
    let new518 = d518.wrapping_add(vbvext.wrapping_shl(10));
    wr32(c, D_5094F4, new4f4);
    wr32(c, D_5094F8, new4f8);
    wr32(c, D_509504, f0.0);
    wr32(c, D_509518, new518);
    wr32(c, D_509514, new514);
    Ok(())
}

/// `void MPEG2_picture_display_extension(void)` (0x3b1fc8): pick the number of display
/// extension entries (1..3) from the sequence/picture globals and read/consume the two 16-bit
/// values per entry with their marker bits.
pub fn mpeg2_picture_display_extension(c: &mut Cpu) -> R<()> {
    let progressive = c.lw(MPEG2_PROGRESSIVE_SEQUENCE);
    let n: i64 = if progressive != 0 {
        if c.lw(D_509598) == 0 {
            1
        } else if c.lw(MPEG2_TOP_FIELD_FIRST) != 0 {
            3
        } else {
            2
        }
    } else if c.lw(MPEG2_PICTURE_STRUCTURE) != 3 {
        1
    } else if c.lw(D_509598) != 0 {
        3
    } else {
        2
    };
    if n > 0 {
        let mut c0 = D_5095C0;
        let mut d0 = D_5095D0;
        let mut remaining = n;
        loop {
            let first = call_full(c, MPEG2_GET_BITS, [0x10, 0, 0, 0, 0, 0, 0, 0])?;
            wr32(c, c0, first as u32);
            call_full(
                c,
                MPEG2_MARKER_BIT,
                [MARKER_PICTURE_DISPLAY_FIRST as u64, 0, 0, 0, 0, 0, 0, 0],
            )?;
            c0 = c0.wrapping_add(4);
            let second = call_full(c, MPEG2_GET_BITS, [0x10, 0, 0, 0, 0, 0, 0, 0])?;
            wr32(c, d0, second as u32);
            call_full(
                c,
                MPEG2_MARKER_BIT,
                [MARKER_PICTURE_DISPLAY_SECOND as u64, 0, 0, 0, 0, 0, 0, 0],
            )?;
            remaining -= 1;
            d0 = d0.wrapping_add(4);
            if remaining == 0 {
                break;
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, PICTURE_DISPLAY_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

/// `void MPEG2_picture_spatial_scalable_extension(void)` (0x3b2230): parse the spatial scalable
/// extension, subtracting 0x8000 from each 15-bit signed offset when it is not below 0x4000.
pub fn mpeg2_picture_spatial_scalable_extension(c: &mut Cpu) -> R<()> {
    let ld = c.lw(LD_PTR) as u32;
    wr32(c, ld.wrapping_add(LAYER_PICT_SCAL), 1);
    let b1 = call_full(c, MPEG2_GET_BITS, [0xa, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_5095F8, b1);
    call_full(
        c,
        MPEG2_MARKER_BIT,
        [MARKER_PICTURE_SPATIAL_FIRST as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let b2_raw = call_full(c, MPEG2_GET_BITS, [0xf, 0, 0, 0, 0, 0, 0, 0])?;
    let b2 = b2_raw as u32;
    wr32(c, D_5095FC, b2);
    if (b2_raw as i64) >= 16384 {
        wr32(c, D_5095FC, b2.wrapping_sub(0x8000));
    }
    call_full(
        c,
        MPEG2_MARKER_BIT,
        [MARKER_PICTURE_SPATIAL_SECOND as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let b3_raw = call_full(c, MPEG2_GET_BITS, [0xf, 0, 0, 0, 0, 0, 0, 0])?;
    let b3 = b3_raw as u32;
    wr32(c, D_509600, b3);
    if (b3_raw as i64) >= 16384 {
        wr32(c, D_509600, b3.wrapping_sub(0x8000));
    }
    let b4 = call_full(c, MPEG2_GET_BITS, [2, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_509604, b4);
    let b5 = call_full(c, MPEG2_GET_BITS, [1, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_509608, b5);
    let b6 = call_full(c, MPEG2_GET_BITS, [1, 0, 0, 0, 0, 0, 0, 0])? as u32;
    wr32(c, D_50960C, b6);
    Ok(())
}

/// `void MPEG2_picture_temporal_scalable_extension(void)` (0x3b22f8): report the unsupported
/// temporal scalability extension through `MPEG2_Error` (an empty stub).
pub fn mpeg2_picture_temporal_scalable_extension(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        MPEG2_ERROR,
        [STR_TEMPORAL_SCALABILITY as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `int MPEG2_extra_bit_information(void)` (0x3b2318): count the leading one bits, consuming
/// eight bits after each, until a zero bit. `start_check` resumes at the CHECK stage after an
/// event unwind at the PEEK back edge; the count lives in the machine's Rust state.
pub fn mpeg2_extra_bit_information(c: &mut Cpu, start_check: bool) -> R<u64> {
    let mut check_first = start_check;
    loop {
        if check_first {
            let count = {
                let st = c.state::<ExtraBitsState>();
                st.count = st.count.wrapping_add(1);
                st.count
            };
            c.g[S0][0] = sx(count);
            call_full(c, MPEG2_FLUSH_BUFFER, [8, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let res = call_full(c, MPEG2_GET_BITS1, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let more = res != 0;
        let count = c.state::<ExtraBitsState>().count;
        c.g[A0][0] = 8;
        c.g[V0][0] = res;
        c.g[S0][0] = sx(count);
        if more {
            c.g[RA][0] = sx(EXTRA_BITS_GET1_RETURN);
            if crate::events::back_edge_unwinds(c, EXTRA_BITS_CHECK) {
                return Err(Unwound);
            }
            check_first = true;
        } else {
            return Ok(sx(count));
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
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

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rcmp_decoder_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_dtor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_rcmp_decoder_set_codec(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_set_codec(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_rcmp_decoder_release_codec(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_release_codec(c, arg64(c, 0), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_rcmp_decoder_get_frame_number(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_get_frame_number(c, arg64(c, 0), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_rcmp_decoder_get_frame_rate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_get_frame_rate(c, arg64(c, 0), arg64(c, 2), arg64(c, 3));
    done_f0(c, ra, r);
}

fn a_rcmp_decoder_decode_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_decode_frame(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_av_chunk_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_chunk_init(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_rcmp_decoder_init_callbacks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_init_callbacks(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_rcmp_make_callbacks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_make_callbacks(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_rcmp_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_static_init_destroy(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_free_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ps2_sony_codec_internal_free_frame(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_nodata_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_nodata_callback(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_v06(c);
    done_f0(c, ra, r);
}

fn a_ps2_sony_codec_internal_get_picture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ps2_sony_codec_internal_get_picture(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_decode_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_decode_frame(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_pop_free_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_pop_free_frame(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_create(c);
    done_u64(c, ra, r);
}

fn a_rcmp_is_mpeg_chunk_tag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_is_mpeg_chunk_tag(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_mpeg2_initialize_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_initialize_buffer(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_mpeg2_show_bits(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_show_bits(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_mpeg2_flush_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_flush_buffer(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_mpeg2_get_bits(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_get_bits(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_mpeg2_flush_buffer32(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_flush_buffer32(c);
    done_void(c, ra, r);
}

fn a_mpeg2_get_bits32(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_get_bits32(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_mpeg2_sequence_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_sequence_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_picture_display_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_picture_display_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_picture_spatial_scalable_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_picture_spatial_scalable_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_picture_temporal_scalable_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_picture_temporal_scalable_extension(c);
    done_void(c, ra, r);
}

fn finish_extra_bits(c: &mut Cpu, count: u64) {
    let (ra, s0) = {
        let st = c.state::<ExtraBitsState>();
        (st.saved_ra, st.saved_s0)
    };
    c.g[V0][0] = count;
    c.g[S0][0] = s0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_mpeg2_extra_bit_information(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        EXTRA_BITS_ENTRY => {
            let ra = c.g[RA][0];
            let s0 = c.g[S0][0];
            {
                let st = c.state::<ExtraBitsState>();
                st.count = 0;
                st.saved_ra = ra;
                st.saved_s0 = s0;
            }
            if let Ok(v) = mpeg2_extra_bit_information(c, false) {
                finish_extra_bits(c, v);
            }
        }
        EXTRA_BITS_PRE_CHECK | EXTRA_BITS_CHECK => {
            if let Ok(v) = mpeg2_extra_bit_information(c, true) {
                finish_extra_bits(c, v);
            }
        }
        EXTRA_BITS_PEEK => {
            if let Ok(v) = mpeg2_extra_bit_information(c, false) {
                finish_extra_bits(c, v);
            }
        }
        EXTRA_BITS_DONE => {
            let count = c.state::<ExtraBitsState>().count;
            finish_extra_bits(c, sx(count));
        }
        _ => c.jump_out(pc, EXTRA_BITS_ENTRY, EXTRA_BITS_END),
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_04a0, a_rcmp_decoder_dtor, "RCMP_DECODER_dtor"),
    (
        0x003b_04f8,
        a_rcmp_decoder_set_codec,
        "RCMP_DECODER_SetCodec",
    ),
    (
        0x003b_0538,
        a_rcmp_decoder_release_codec,
        "RCMP_DECODER_ReleaseCodec",
    ),
    (
        0x003b_0580,
        a_rcmp_decoder_get_frame_number,
        "RCMP_DECODER_GetFrameNumber",
    ),
    (
        0x003b_05c0,
        a_rcmp_decoder_get_frame_rate,
        "RCMP_DECODER_GetFrameRate",
    ),
    (
        0x003b_0600,
        a_rcmp_decoder_decode_frame,
        "RCMP_DECODER_DecodeFrame",
    ),
    // 0x003b_06b0 RCMP_DECODER_GetChunk is held (private stack out word, Rule 4).
    (0x003b_0720, a_av_chunk_init, "AV_ChunkInit"),
    (
        0x003b_0738,
        a_rcmp_decoder_init_callbacks,
        "RCMP_DECODER_InitCallbacks",
    ),
    (0x003b_0758, a_rcmp_make_callbacks, "RCMP_MakeCallbacks"),
    (
        0x003b_0770,
        a_rcmp_static_init_destroy,
        "RCMP_StaticInitDestroy",
    ),
    (
        0x003b_08e0,
        a_ps2_sony_codec_internal_free_frame,
        "PS2_SONY_CODEC_INTERNAL_FreeFrame",
    ),
    (
        0x003b_0948,
        a_ps2_sony_codec_internal_ctor,
        "PS2_SONY_CODEC_INTERNAL_ctor",
    ),
    (
        0x003b_0b10,
        a_ps2_sony_codec_internal_nodata_callback,
        "PS2_SONY_CODEC_INTERNAL_NodataCallback",
    ),
    (
        0x003b_0fa8,
        a_ps2_sony_codec_internal_v06,
        "PS2_SONY_CODEC_INTERNAL_v06",
    ),
    (
        0x003b_0fb8,
        a_ps2_sony_codec_internal_get_picture,
        "PS2_SONY_CODEC_INTERNAL_GetPicture",
    ),
    (
        0x003b_1050,
        a_ps2_sony_codec_internal_decode_frame,
        "PS2_SONY_CODEC_INTERNAL_DecodeFrame",
    ),
    (
        0x003b_10d0,
        a_ps2_sony_codec_internal_pop_free_frame,
        "PS2_SONY_CODEC_INTERNAL_PopFreeFrame",
    ),
    (
        0x003b_11a0,
        a_ps2_sony_codec_internal_create,
        "PS2_SONY_CODEC_INTERNAL_Create",
    ),
    (0x003b_11f0, a_rcmp_is_mpeg_chunk_tag, "RCMP_IsMpegChunkTag"),
    (
        0x003b_1228,
        a_mpeg2_initialize_buffer,
        "MPEG2_Initialize_Buffer",
    ),
    (0x003b_1258, a_mpeg2_show_bits, "MPEG2_Show_Bits"),
    (0x003b_1290, a_mpeg2_flush_buffer, "MPEG2_Flush_Buffer"),
    (0x003b_1300, a_mpeg2_get_bits, "MPEG2_Get_Bits"),
    (0x003b_1340, a_mpeg2_flush_buffer32, "MPEG2_Flush_Buffer32"),
    (0x003b_13a8, a_mpeg2_get_bits32, "MPEG2_Get_Bits32"),
    (
        0x003b_1ab0,
        a_mpeg2_sequence_extension,
        "MPEG2_sequence_extension",
    ),
    (
        0x003b_1fc8,
        a_mpeg2_picture_display_extension,
        "MPEG2_picture_display_extension",
    ),
    (
        0x003b_2230,
        a_mpeg2_picture_spatial_scalable_extension,
        "MPEG2_picture_spatial_scalable_extension",
    ),
    (
        0x003b_22f8,
        a_mpeg2_picture_temporal_scalable_extension,
        "MPEG2_picture_temporal_scalable_extension",
    ),
    (
        0x003b_2318,
        a_mpeg2_extra_bit_information,
        "MPEG2_extra_bit_information",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache_2`).
    const GATE: u32 = DATA + 0x4370;
    const MAGIC: u32 = 0x5e30_000c;

    /// This module's private fixture range (`DATA + 0x174_0000 .. DATA + 0x178_0000`).
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG_ITEM: u32 = F + 0x10;
    const CFG_END: u32 = F + 0x18;
    const CFG_DECODE: u32 = F + 0x1c;
    const CFG_CODEC: u32 = F + 0x20;
    const GB_TABLE: u32 = F + 0x100;
    const BIT_TABLE: u32 = F + 0x400;
    const LD: u32 = F + 0x800;
    const BUF: u32 = F + 0x2000;
    const ALLOC_JOURNAL: u32 = F + 0x3000;
    const ALLOC_PTR: u32 = F + 0x3800;
    const OBJ: u32 = F + 0x4000;
    const CODEC: u32 = F + 0x4200;
    const SHAPE: u32 = F + 0x4400;
    const VT: u32 = F + 0x4600;
    const ITEM: u32 = F + 0x4800;
    const NODE: u32 = F + 0x5200;
    const NEXT: u32 = F + 0x5300;
    const PREV: u32 = F + 0x5400;
    const OLDPREV: u32 = F + 0x5500;
    const LIST_SELF: u32 = F + 0x5600;

    #[derive(Default)]
    struct GetBitsCalls(u32);
    #[derive(Default)]
    struct GetBits1Calls(u32);
    #[derive(Default)]
    struct IsEndCalls(u32);

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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

    fn gate_on(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_av_player_get_chunk_callback(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_av_player_get_chunk_callback),
                ssx3_ee::s13::f_003aecb8__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        if c.bus.read32(CFG_DECODE) & 1 != 0 {
            let codec = c.bus.read32(CFG_CODEC);
            c.bus.write32(this.wrapping_add(DECODER_CODEC), codec);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_allocator(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_allocator),
                ssx3_ee::s13::f_003b0720__generated,
            );
        }
        put64(c, ALLOC_JOURNAL, c.g[A0][0]);
        put64(c, ALLOC_JOURNAL + 8, c.g[A1][0]);
        put64(c, ALLOC_JOURNAL + 16, c.g[A2][0]);
        put64(c, ALLOC_JOURNAL + 24, c.g[A3][0]);
        put64(c, ALLOC_JOURNAL + 32, c.g[T0][0]);
        c.g[V0][0] = sx(ALLOC_PTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_feed_bitstream(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_feed_bitstream),
                ssx3_ee::s13::f_003b0b40__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_shp_free(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_shp_free),
                ssx3_ee::s13::f_003b2b68__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_pop_free_frame(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_pop_free_frame),
                ssx3_ee::s13::f_003b10d0__generated,
            );
        }
        let item = c.bus.read32(CFG_ITEM);
        c.g[V0][0] = sx(item);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sce_mpeg_get_picture(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_sce_mpeg_get_picture),
                ssx3_ee::s15::f_00402a10__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_picture(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_get_picture),
                ssx3_ee::s13::f_003b0fb8__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let item = c.bus.read64(CFG_ITEM);
        let number = c.bus.read32(this.wrapping_add(CODEC_FRAME_NUMBER));
        c.bus.write32(
            this.wrapping_add(CODEC_FRAME_NUMBER),
            number.wrapping_add(1),
        );
        c.g[V0][0] = item;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sce_mpeg_is_end(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_sce_mpeg_is_end),
                ssx3_ee::s15::f_00402b38__generated,
            );
        }
        let n = {
            let s = c.state::<IsEndCalls>();
            s.0 = s.0.wrapping_add(1);
            s.0
        };
        let zeros = c.bus.read32(CFG_END);
        c.g[V0][0] = (n > zeros) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_codec_get_frame_rate_impl(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_codec_get_frame_rate_impl),
                ssx3_ee::s13::f_003b0fa8__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        c.f[0] = 0x3f00_0000u32 ^ (this & 0x7fff);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_bits(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_get_bits),
                ssx3_ee::s13::f_003b1300__generated,
            );
        }
        let n = {
            let s = c.state::<GetBitsCalls>();
            s.0 = s.0.wrapping_add(1);
            s.0
        };
        let idx = (n.wrapping_sub(1)).min(63);
        let v = c.bus.read32(GB_TABLE + 4 * idx);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_marker_bit(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_marker_bit),
                ssx3_ee::s13::f_003b2360__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_show_bits(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_show_bits),
                ssx3_ee::s13::f_003b1258__generated,
            );
        }
        let n = c.g[A0][0] as u32;
        let value = 0x8000_0001u32 ^ n;
        c.g[V0][0] = sx(value);
        c.g[A0][0] = sx(0u32.wrapping_sub(n));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flush_buffer(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_flush_buffer),
                ssx3_ee::s13::f_003b1290__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flush_buffer32(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_flush_buffer32),
                ssx3_ee::s13::f_003b1340__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_bits1(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_get_bits1),
                ssx3_ee::s13::f_003b1270__generated,
            );
        }
        let n = {
            let s = c.state::<GetBits1Calls>();
            s.0 = s.0.wrapping_add(1);
            s.0
        };
        let idx = (n.wrapping_sub(1)).min(63);
        let bit = (c.bus.read32(BIT_TABLE + 4 * idx) & 1) as u64;
        c.g[V0][0] = bit;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AECB8),
                fake_av_player_get_chunk_callback,
                prev_cell(fake_av_player_get_chunk_callback),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0720),
                fake_allocator,
                prev_cell(fake_allocator),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0B40),
                fake_feed_bitstream,
                prev_cell(fake_feed_bitstream),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2B68),
                fake_shp_free,
                prev_cell(fake_shp_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B10D0),
                fake_pop_free_frame,
                prev_cell(fake_pop_free_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402A10),
                fake_sce_mpeg_get_picture,
                prev_cell(fake_sce_mpeg_get_picture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0FB8),
                fake_get_picture,
                prev_cell(fake_get_picture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402B38),
                fake_sce_mpeg_is_end,
                prev_cell(fake_sce_mpeg_is_end),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0FA8),
                fake_codec_get_frame_rate_impl,
                prev_cell(fake_codec_get_frame_rate_impl),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1300),
                fake_get_bits,
                prev_cell(fake_get_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2360),
                fake_marker_bit,
                prev_cell(fake_marker_bit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1258),
                fake_show_bits,
                prev_cell(fake_show_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1290),
                fake_flush_buffer,
                prev_cell(fake_flush_buffer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1340),
                fake_flush_buffer32,
                prev_cell(fake_flush_buffer32),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1270),
                fake_get_bits1,
                prev_cell(fake_get_bits1),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    // --- RCMP_DECODER_dtor. -------------------------------------------------------------------
    // Branches: flags bit 0 clear (no free call) and set with high junk (indirect free through
    // the allocator slot 0x00509434 = FAKE); ReleaseCodec runs with no codec and forwards the
    // incoming a1..a3 lanes.  The real generated ReleaseCodec is called on both sides.

    pair_void!(
        old_rcmp_decoder_dtor,
        new_rcmp_decoder_dtor,
        ssx3_ee::s13::f_003b04a0__generated,
        a_rcmp_decoder_dtor
    );

    #[test]
    fn rcmp_decoder_dtor_boundary() {
        fakes::boundary(
            old_rcmp_decoder_dtor,
            new_rcmp_decoder_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_04a0);
                fill(c, &mut r, OBJ, 0x40 / 4);
                put32(c, OBJ + DECODER_CODEC, 0);
                put32(c, 0x0050_9434, fakes::FAKE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed % 3 != 0) as u64);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RCMP_DECODER_SetCodec. ---------------------------------------------------------------
    // Straight line (no branches): stores the codec at +0x14 and a2 at +0, then calls the signed
    // vtable slot at +0x10 with (this + delta, decoder, a2, delta); the return value is the
    // virtual method's v0.

    pair_u64!(
        old_rcmp_decoder_set_codec,
        new_rcmp_decoder_set_codec,
        ssx3_ee::s13::f_003b04f8__generated,
        a_rcmp_decoder_set_codec
    );

    #[test]
    fn rcmp_decoder_set_codec_boundary() {
        fakes::boundary(
            old_rcmp_decoder_set_codec,
            new_rcmp_decoder_set_codec,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_04f8);
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, CODEC, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                let delta = match seed % 6 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, VT + 0x10, delta as u16);
                put32(c, VT + 0x14, fakes::FAKE);
                put32(c, CODEC, VT);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | CODEC as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RCMP_DECODER_ReleaseCodec. -----------------------------------------------------------
    // Branches: no codec at +0x14 (returns without calling), and present codec calling the
    // destructor slot at +8 with flags 3 (and `a2 = codec`, incoming `a3`), then clearing +0x14.

    pair_void!(
        old_rcmp_decoder_release_codec,
        new_rcmp_decoder_release_codec,
        ssx3_ee::s13::f_003b0538__generated,
        a_rcmp_decoder_release_codec
    );

    #[test]
    fn rcmp_decoder_release_codec_boundary() {
        fakes::boundary(
            old_rcmp_decoder_release_codec,
            new_rcmp_decoder_release_codec,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0538);
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, CODEC, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                if seed % 4 == 0 {
                    put32(c, OBJ + DECODER_CODEC, 0);
                } else {
                    put32(c, OBJ + DECODER_CODEC, CODEC);
                    put32(c, CODEC, VT);
                    let delta = match seed % 6 {
                        0 => 0i16,
                        1 => 4,
                        2 => -4,
                        3 => 0x7ffc,
                        4 => i16::MIN,
                        _ => (r.next_u32() as i16) & !3,
                    };
                    put16(c, VT + 0x08, delta as u16);
                    put32(c, VT + 0x0c, fakes::FAKE);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RCMP_DECODER_GetFrameNumber. ---------------------------------------------------------
    // Branches: no codec returns 0; present codec calls slot +0x20 with (this + delta, codec,
    // incoming a2, a3) and returns its v0.

    pair_u64!(
        old_rcmp_decoder_get_frame_number,
        new_rcmp_decoder_get_frame_number,
        ssx3_ee::s13::f_003b0580__generated,
        a_rcmp_decoder_get_frame_number
    );

    #[test]
    fn rcmp_decoder_get_frame_number_boundary() {
        fakes::boundary(
            old_rcmp_decoder_get_frame_number,
            new_rcmp_decoder_get_frame_number,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0580);
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, CODEC, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                if seed % 4 == 0 {
                    put32(c, OBJ + DECODER_CODEC, 0);
                } else {
                    put32(c, OBJ + DECODER_CODEC, CODEC);
                    put32(c, CODEC, VT);
                    let delta = match seed % 6 {
                        0 => 0i16,
                        1 => 4,
                        2 => -4,
                        3 => 0x7ffc,
                        4 => i16::MIN,
                        _ => (r.next_u32() as i16) & !3,
                    };
                    put16(c, VT + 0x20, delta as u16);
                    put32(c, VT + 0x24, fakes::FAKE);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RCMP_DECODER_GetFrameRate. -----------------------------------------------------------
    // Branches: no codec returns +0.0f; present codec calls slot +0x28 (the actual
    // PS2_SONY_CODEC_INTERNAL_GetFrameRate implementation at 0x003b0fa8, faked to leave a
    // deterministic f0 from `this`) with (this + delta, codec, incoming a2, a3).

    pair_f0!(
        old_rcmp_decoder_get_frame_rate,
        new_rcmp_decoder_get_frame_rate,
        ssx3_ee::s13::f_003b05c0__generated,
        a_rcmp_decoder_get_frame_rate
    );

    #[test]
    fn rcmp_decoder_get_frame_rate_boundary() {
        fakes::boundary(
            old_rcmp_decoder_get_frame_rate,
            new_rcmp_decoder_get_frame_rate,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_05c0);
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, CODEC, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                if seed % 4 == 0 {
                    put32(c, OBJ + DECODER_CODEC, 0);
                } else {
                    put32(c, OBJ + DECODER_CODEC, CODEC);
                    put32(c, CODEC, VT);
                    let delta = match seed % 6 {
                        0 => 0i16,
                        1 => 4,
                        2 => -4,
                        3 => 0x7ffc,
                        4 => i16::MIN,
                        _ => (r.next_u32() as i16) & !3,
                    };
                    put16(c, VT + 0x28, delta as u16);
                    put32(c, VT + 0x2c, 0x003b_0fa8);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RCMP_DECODER_DecodeFrame. ------------------------------------------------------------
    // Branches: codec already present (slot +0x18), codec absent + loaded flag nonzero (returns
    // 0), codec absent + loaded zero calling the load callback (0x003aecb8 faked to either leave
    // the codec null or install it), followed by the v03 call or 0. The load and v03 calls
    // forward a3.

    pair_u64!(
        old_rcmp_decoder_decode_frame,
        new_rcmp_decoder_decode_frame,
        ssx3_ee::s13::f_003b0600__generated,
        a_rcmp_decoder_decode_frame
    );

    #[test]
    fn rcmp_decoder_decode_frame_boundary() {
        fakes::boundary(
            old_rcmp_decoder_decode_frame,
            new_rcmp_decoder_decode_frame,
            100,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0600);
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, CODEC, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                put16(c, VT + 0x18, (((seed % 6) as i16 - 2) * 4) as u16);
                put32(c, VT + 0x1c, fakes::FAKE);
                put32(c, CODEC, VT);
                match seed % 6 {
                    0 | 1 | 5 => {
                        put32(c, OBJ + DECODER_CODEC, CODEC);
                    }
                    2 => {
                        put32(c, OBJ + DECODER_LOADED, 3);
                        put32(c, OBJ + DECODER_ARG, r.next_u32());
                        put32(c, OBJ + DECODER_LOAD, 0x003a_ecb8);
                        put32(c, OBJ + DECODER_CODEC, 0);
                    }
                    3 => {
                        put32(c, OBJ + DECODER_LOADED, 0);
                        put32(c, OBJ + DECODER_ARG, r.next_u32());
                        put32(c, OBJ + DECODER_LOAD, 0x003a_ecb8);
                        put32(c, OBJ + DECODER_CODEC, 0);
                        put32(c, CFG_DECODE, 0);
                    }
                    _ => {
                        put32(c, OBJ + DECODER_LOADED, 0);
                        put32(c, OBJ + DECODER_ARG, r.next_u32());
                        put32(c, OBJ + DECODER_LOAD, 0x003a_ecb8);
                        put32(c, OBJ + DECODER_CODEC, 0);
                        put32(c, CFG_DECODE, 1);
                        put32(c, CFG_CODEC, CODEC);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- AV_ChunkInit. ------------------------------------------------------------------------
    // Leaf: clears +0, +4, +8 and returns the whole incoming self.

    pair_u64!(
        old_av_chunk_init,
        new_av_chunk_init,
        ssx3_ee::s13::f_003b0720__generated,
        a_av_chunk_init
    );

    #[test]
    fn av_chunk_init_boundary() {
        fakes::boundary_mapped(
            old_av_chunk_init,
            new_av_chunk_init,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0720);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RCMP_DECODER_InitCallbacks. ----------------------------------------------------------
    // Leaf: clears +0/+4/+8, writes 2 at +0xc and returns the whole incoming self.

    pair_u64!(
        old_rcmp_decoder_init_callbacks,
        new_rcmp_decoder_init_callbacks,
        ssx3_ee::s13::f_003b0738__generated,
        a_rcmp_decoder_init_callbacks
    );

    #[test]
    fn rcmp_decoder_init_callbacks_boundary() {
        fakes::boundary_mapped(
            old_rcmp_decoder_init_callbacks,
            new_rcmp_decoder_init_callbacks,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0738);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RCMP_MakeCallbacks. ------------------------------------------------------------------
    // Leaf: stores the four callback lanes including t0 at +0xc, and returns the whole self.

    pair_u64!(
        old_rcmp_make_callbacks,
        new_rcmp_make_callbacks,
        ssx3_ee::s13::f_003b0758__generated,
        a_rcmp_make_callbacks
    );

    #[test]
    fn rcmp_make_callbacks_boundary() {
        fakes::boundary_mapped(
            old_rcmp_make_callbacks,
            new_rcmp_make_callbacks,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0758);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RCMP_StaticInitDestroy. --------------------------------------------------------------
    // Branches: prio != 0xffff (whole compare, returns 0xffff), prio == 0xffff with whole
    // init == 0 (writes the system vtable slot and returns the vtable value), and whole init
    // nonzero (including high half only) calling RCMP_SYSTEM_ctor(0x00509430, prio, a2, a3).

    pair_u64!(
        old_rcmp_static_init_destroy,
        new_rcmp_static_init_destroy,
        ssx3_ee::s13::f_003b0770__generated,
        a_rcmp_static_init_destroy
    );

    #[test]
    fn rcmp_static_init_destroy_boundary() {
        fakes::boundary(
            old_rcmp_static_init_destroy,
            new_rcmp_static_init_destroy,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0770);
                fill(c, &mut r, RCMP_SYSTEM_ADDR, 0x10 / 4);
                let (init, prio) = match seed % 4 {
                    0 => (full64(&mut r), 0xfffeu64),
                    1 => (0u64, 0xffffu64),
                    2 => (full64(&mut r) | 1, 0xffffu64),
                    _ => (1u64 << 32, 0xffffu64),
                };
                c.g[A0][0] = init;
                c.g[A1][0] = prio;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_FreeFrame. ---------------------------------------------------
    // Branches: shape absent/present (SHP_Free at 0x003b2b68 faked), flags bit 0 clear/set (free
    // through allocator slot 0x00509434 = FAKE); returns 7 on the keep path and the free call's
    // v0 on the delete path.

    pair_u64!(
        old_ps2_sony_codec_internal_free_frame,
        new_ps2_sony_codec_internal_free_frame,
        ssx3_ee::s13::f_003b08e0__generated,
        a_ps2_sony_codec_internal_free_frame
    );

    #[test]
    fn ps2_sony_codec_internal_free_frame_boundary() {
        fakes::boundary(
            old_ps2_sony_codec_internal_free_frame,
            new_ps2_sony_codec_internal_free_frame,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_08e0);
                fill(c, &mut r, OBJ, 0x100 / 4);
                if seed % 2 == 0 {
                    put32(c, OBJ + FRAME_SHAPE, SHAPE);
                } else {
                    put32(c, OBJ + FRAME_SHAPE, 0);
                }
                put32(c, 0x0050_9434, fakes::FAKE);
                let flags = high_bits(&mut r, seed) | (((seed / 2) % 2) as u64);
                c.g[A0][0] = high_bits(&mut r, seed / 2) | OBJ as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_ctor. --------------------------------------------------------
    // Leaf: vtable at +0, both lists self-referential at +0x18/+0x20, clears +0x2c/+0x78, returns
    // the whole incoming self.

    pair_u64!(
        old_ps2_sony_codec_internal_ctor,
        new_ps2_sony_codec_internal_ctor,
        ssx3_ee::s13::f_003b0948__generated,
        a_ps2_sony_codec_internal_ctor
    );

    #[test]
    fn ps2_sony_codec_internal_ctor_boundary() {
        fakes::boundary_mapped(
            old_ps2_sony_codec_internal_ctor,
            new_ps2_sony_codec_internal_ctor,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0948);
                fill(c, &mut r, OBJ, 0x80 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_NodataCallback. ----------------------------------------------
    // Straight line: calls feedBitstream(a0=source, a1=self, a2=arg, a3=incoming) and returns 1.

    pair_u64!(
        old_ps2_sony_codec_internal_nodata_callback,
        new_ps2_sony_codec_internal_nodata_callback,
        ssx3_ee::s13::f_003b0b10__generated,
        a_ps2_sony_codec_internal_nodata_callback
    );

    #[test]
    fn ps2_sony_codec_internal_nodata_callback_boundary() {
        fakes::boundary(
            old_ps2_sony_codec_internal_nodata_callback,
            new_ps2_sony_codec_internal_nodata_callback,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0b10);
                c.g[A0][0] = high_bits(&mut r, seed) | (seed as u64 & 0xff00);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 2) | (seed as u64 & 0xff);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_v06. ---------------------------------------------------------
    // Leaf: loads raw float bits from the global frame-rate word into f0.

    pair_f0!(
        old_ps2_sony_codec_internal_v06,
        new_ps2_sony_codec_internal_v06,
        ssx3_ee::s13::f_003b0fa8__generated,
        a_ps2_sony_codec_internal_v06
    );

    #[test]
    fn ps2_sony_codec_internal_v06_boundary() {
        fakes::boundary_mapped(
            old_ps2_sony_codec_internal_v06,
            new_ps2_sony_codec_internal_v06,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0fa8);
                let bits = match seed % 4 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0x7fff_ffff,
                    _ => r.edge_f32(),
                };
                put32(c, FRAME_RATE, bits);
                c.g[A0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_GetPicture. --------------------------------------------------
    // Branches: shape flag 0x1000 clear (data = shape + 0x10) and set (shape + dataoffset);
    // signed width/height division-by-16 and product order across negative and overflow values;
    // the PopFreeFrame and sceMpegGetPicture calls forward the computed whole lanes.

    pair_u64!(
        old_ps2_sony_codec_internal_get_picture,
        new_ps2_sony_codec_internal_get_picture,
        ssx3_ee::s13::f_003b0fb8__generated,
        a_ps2_sony_codec_internal_get_picture
    );

    #[test]
    fn ps2_sony_codec_internal_get_picture_boundary() {
        fakes::boundary(
            old_ps2_sony_codec_internal_get_picture,
            new_ps2_sony_codec_internal_get_picture,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0fb8);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, ITEM, 0x20 / 4);
                fill(c, &mut r, SHAPE, 0x40 / 4);
                put32(c, CFG_ITEM, ITEM);
                put32(c, ITEM + FRAME_SHAPE, SHAPE);
                let flags = if seed % 2 == 0 {
                    r.next_u32() | SHAPE_FLAG_EXTERNAL
                } else {
                    r.next_u32() & !SHAPE_FLAG_EXTERNAL
                };
                put32(c, SHAPE + SHAPE_FLAGS, flags);
                let offset = match seed % 4 {
                    0 => 0x20,
                    1 => r.next_u32() & 0xffff,
                    2 => 0xffff_fff0,
                    _ => r.next_u32(),
                };
                put32(c, SHAPE + SHAPE_DATA_OFFSET, offset);
                let (w, h) = match seed % 9 {
                    0 => (320u32, 240u32),
                    1 => (17, 31),
                    2 => (32, 31),
                    3 => (16, 16),
                    4 => (1, 1),
                    5 => (0, 240),
                    6 => ((-16i32) as u32, 32),
                    7 => ((-1i32) as u32, (-17i32) as u32),
                    _ => (r.next_u32(), r.next_u32()),
                };
                put32(c, OBJ + CODEC_WIDTH, w);
                put32(c, OBJ + CODEC_HEIGHT, h);
                put32(c, OBJ + CODEC_FRAME_NUMBER, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_DecodeFrame. -------------------------------------------------
    // Branches: stream ended on the first check (returns 0), count exit after one decode with
    // item 0 and with a high-half-only item, loop release call (v06) with item high bits,
    // count-driven exit after several iterations, whole 64-bit `number < limit` compare, and a
    // sign-extended negative frame number. Fixture bounds every loop to <= 3 decodes.

    pair_u64!(
        old_ps2_sony_codec_internal_decode_frame,
        new_ps2_sony_codec_internal_decode_frame,
        ssx3_ee::s13::f_003b1050__generated,
        a_ps2_sony_codec_internal_decode_frame
    );

    #[test]
    fn ps2_sony_codec_internal_decode_frame_boundary() {
        fakes::boundary(
            old_ps2_sony_codec_internal_decode_frame,
            new_ps2_sony_codec_internal_decode_frame,
            140,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1050);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                put32(c, OBJ, VT);
                put32(c, OBJ + CODEC_FRAME_NUMBER, 0);
                let (mode, item, limit, zeros) = match seed % 7 {
                    0 => (0, 0u64, 0u64, 0u32),
                    1 => (1, 0u64, 1u64, u32::MAX),
                    2 => (2, 0xdead_beef_0000_0000u64, 1u64, u32::MAX),
                    3 => (3, 0xdead_beef_0000_0000u64, 10u64, 2u32),
                    4 => (4, ITEM as u64, 3u64, u32::MAX),
                    5 => (5, ITEM as u64, 0x1_0000_0000u64, 1u32),
                    _ => (6, ITEM as u64, 0x1_0000_0000u64, 1u32),
                };
                put64(c, CFG_ITEM, item);
                put32(c, CFG_END, zeros);
                if mode == 6 {
                    put32(c, OBJ + CODEC_FRAME_NUMBER, 0x7fff_ffff);
                }
                put16(c, VT + 0x30, (((seed % 5) as i16 - 2) * 4) as u16);
                put32(c, VT + 0x34, fakes::FAKE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = limit;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_PopFreeFrame. ------------------------------------------------
    // Branches: empty list (returns 0), normal node unlink/append (marks the node 0xB, appends
    // it to the used list and sets refs=1), and a null free-list head (callee's null-node guard
    // paths with item 0).

    pair_u64!(
        old_ps2_sony_codec_internal_pop_free_frame,
        new_ps2_sony_codec_internal_pop_free_frame,
        ssx3_ee::s13::f_003b10d0__generated,
        a_ps2_sony_codec_internal_pop_free_frame
    );

    #[test]
    fn ps2_sony_codec_internal_pop_free_frame_boundary() {
        fakes::boundary_mapped(
            old_ps2_sony_codec_internal_pop_free_frame,
            new_ps2_sony_codec_internal_pop_free_frame,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_10d0);
                fill(c, &mut r, LIST_SELF, 0x40 / 4);
                fill(c, &mut r, NODE, 0x20 / 4);
                fill(c, &mut r, NEXT, 0x20 / 4);
                fill(c, &mut r, PREV, 0x20 / 4);
                fill(c, &mut r, OLDPREV, 0x20 / 4);
                match seed % 3 {
                    0 => {
                        put32(c, LIST_SELF + CODEC_FREE_LIST, LIST_SELF + CODEC_FREE_LIST);
                    }
                    1 => {
                        put32(c, LIST_SELF + CODEC_FREE_LIST, NODE);
                        put32(c, NODE + NODE_NEXT, NEXT);
                        put32(c, NODE + NODE_PREV, PREV);
                        put32(c, LIST_SELF + CODEC_USED_LIST + NODE_PREV, OLDPREV);
                        put32(c, OLDPREV, r.next_u32());
                        put32(c, PREV, r.next_u32());
                        put32(c, NEXT + NODE_PREV, r.next_u32());
                    }
                    _ => {
                        put32(c, LIST_SELF + CODEC_FREE_LIST, 0);
                        put32(c, LIST_SELF + CODEC_USED_LIST + NODE_PREV, OLDPREV);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | LIST_SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_Create. ------------------------------------------------------
    // Straight line: allocator via slot 0x00509430 (pointed at 0x003b0720, faked to journal all
    // five argument lanes including t0 and return ALLOC_PTR) then ctor at 0x003b0948.

    pair_u64!(
        old_ps2_sony_codec_internal_create,
        new_ps2_sony_codec_internal_create,
        ssx3_ee::s13::f_003b11a0__generated,
        a_ps2_sony_codec_internal_create
    );

    #[test]
    fn ps2_sony_codec_internal_create_boundary() {
        fakes::boundary(
            old_ps2_sony_codec_internal_create,
            new_ps2_sony_codec_internal_create,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_11a0);
                fill(c, &mut r, ALLOC_PTR, 0x100 / 4);
                fill(c, &mut r, ALLOC_JOURNAL, 0x40 / 4);
                put32(c, ALLOCATOR_FN, 0x003b_0720);
                put32(
                    c,
                    ALLOCATOR_FLAGS,
                    if seed % 3 == 0 {
                        0x2000_0000
                    } else {
                        r.next_u32()
                    },
                );
                c.g[A0][0] = full64(&mut r);
            },
        );
    }

    // --- RCMP_IsMpegChunkTag. -----------------------------------------------------------------
    // Leaf: match first table word, match second, no match, and a tag whose low word matches but
    // whose high half differs from the sign-extended table word (whole 64-bit compare).

    pair_u64!(
        old_rcmp_is_mpeg_chunk_tag,
        new_rcmp_is_mpeg_chunk_tag,
        ssx3_ee::s13::f_003b11f0__generated,
        a_rcmp_is_mpeg_chunk_tag
    );

    #[test]
    fn rcmp_is_mpeg_chunk_tag_boundary() {
        fakes::boundary_mapped(
            old_rcmp_is_mpeg_chunk_tag,
            new_rcmp_is_mpeg_chunk_tag,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_11f0);
                let w0 = r.next_u32();
                let mut w1 = r.next_u32();
                if w1 == w0 {
                    w1 ^= 1;
                }
                put32(c, MPEG2_CHUNK_TAGS, w0);
                put32(c, MPEG2_CHUNK_TAGS + 4, w1);
                let tag = match seed % 4 {
                    0 => sx(w0),
                    1 => sx(w1),
                    2 => (0x1234_5678u64 << 32) | w0 as u64,
                    _ => (1u64 << 32) | w0 as u64,
                };
                c.g[A0][0] = tag;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MPEG2_Initialize_Buffer. -------------------------------------------------------------
    // Straight line: writes data/0/0 to the current layer_data and calls Flush_Buffer(0) with
    // the incoming a1..a3 lanes.

    pair_void!(
        old_mpeg2_initialize_buffer,
        new_mpeg2_initialize_buffer,
        ssx3_ee::s13::f_003b1228__generated,
        a_mpeg2_initialize_buffer
    );

    #[test]
    fn mpeg2_initialize_buffer_boundary() {
        fakes::boundary(
            old_mpeg2_initialize_buffer,
            new_mpeg2_initialize_buffer,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1228);
                fill(c, &mut r, LD, 0x100 / 4);
                put32(c, LD_PTR, LD);
                c.g[A0][0] = high_bits(&mut r, seed) | (seed as u64);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MPEG2_Show_Bits. ---------------------------------------------------------------------
    // Leaf: Bfr >> ((-n) & 31), sign-extended; varies n including high junk and all bit positions.

    pair_u64!(
        old_mpeg2_show_bits,
        new_mpeg2_show_bits,
        ssx3_ee::s13::f_003b1258__generated,
        a_mpeg2_show_bits
    );

    #[test]
    fn mpeg2_show_bits_boundary() {
        fakes::boundary_mapped(
            old_mpeg2_show_bits,
            new_mpeg2_show_bits,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1258);
                fill(c, &mut r, LD, 0x40 / 4);
                put32(c, LD_PTR, LD);
                put32(c, LD + LAYER_BFR, r.next_u32());
                let n_low = match seed % 10 {
                    0 => 0u32,
                    1 => 1,
                    2 => 5,
                    3 => 8,
                    4 => 15,
                    5 => 16,
                    6 => 24,
                    7 => 31,
                    8 => 32,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | n_low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MPEG2_Flush_Buffer. ------------------------------------------------------------------
    // Leaf loop: bitCount >= 25 skips the fill loop; smaller bounded counts run 1..6 fill rounds,
    // reading bytes through Rdptr.  Covers n values across the shift mask and full subtraction.

    pair_void!(
        old_mpeg2_flush_buffer,
        new_mpeg2_flush_buffer,
        ssx3_ee::s13::f_003b1290__generated,
        a_mpeg2_flush_buffer
    );

    #[test]
    fn mpeg2_flush_buffer_boundary() {
        fakes::boundary_mapped(
            old_mpeg2_flush_buffer,
            new_mpeg2_flush_buffer,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1290);
                fill(c, &mut r, LD, 0x40 / 4);
                fill(c, &mut r, BUF, 0x100 / 4);
                put32(c, LD_PTR, LD);
                put32(c, LD + LAYER_RDPTR, BUF);
                put32(c, LD + LAYER_BFR, r.next_u32());
                let n_low = match seed % 10 {
                    0 => 0u32,
                    1 => 1,
                    2 => 5,
                    3 => 8,
                    4 => 15,
                    5 => 16,
                    6 => 24,
                    7 => 31,
                    8 => 32,
                    _ => r.next_u32() & 0x3f,
                };
                let delta = match seed % 8 {
                    0 => -16i32,
                    1 => -8,
                    2 => 0,
                    3 => 8,
                    4 => 17,
                    5 => 24,
                    6 => 25,
                    _ => 40,
                };
                put32(c, LD + LAYER_INCNT, n_low.wrapping_add(delta as u32));
                c.g[A0][0] = high_bits(&mut r, seed) | n_low as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MPEG2_Get_Bits. ----------------------------------------------------------------------
    // Straight line: Show_Bits(n) then Flush_Buffer(n), both calls forwarding the incoming
    // a1..a3 lanes; returns the peeked value.

    pair_u64!(
        old_mpeg2_get_bits,
        new_mpeg2_get_bits,
        ssx3_ee::s13::f_003b1300__generated,
        a_mpeg2_get_bits
    );

    #[test]
    fn mpeg2_get_bits_boundary() {
        fakes::boundary(old_mpeg2_get_bits, new_mpeg2_get_bits, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x003b_1300);
            let n_low = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 5,
                3 => 8,
                4 => 16,
                5 => 24,
                6 => 31,
                _ => r.next_u32() as u64,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | n_low;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MPEG2_Flush_Buffer32. ----------------------------------------------------------------
    // Leaf loop: Bfr cleared, bitCount = Incnt - 32; skips or runs bounded fill rounds.

    pair_void!(
        old_mpeg2_flush_buffer32,
        new_mpeg2_flush_buffer32,
        ssx3_ee::s13::f_003b1340__generated,
        a_mpeg2_flush_buffer32
    );

    #[test]
    fn mpeg2_flush_buffer32_boundary() {
        fakes::boundary_mapped(
            old_mpeg2_flush_buffer32,
            new_mpeg2_flush_buffer32,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1340);
                fill(c, &mut r, LD, 0x40 / 4);
                fill(c, &mut r, BUF, 0x100 / 4);
                put32(c, LD_PTR, LD);
                put32(c, LD + LAYER_RDPTR, BUF);
                put32(c, LD + LAYER_BFR, r.next_u32());
                let delta = match seed % 8 {
                    0 => -16i32,
                    1 => -8,
                    2 => 0,
                    3 => 8,
                    4 => 17,
                    5 => 24,
                    6 => 25,
                    _ => 40,
                };
                put32(c, LD + LAYER_INCNT, 0x20u32.wrapping_add(delta as u32));
                c.g[A0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MPEG2_Get_Bits32. --------------------------------------------------------------------
    // Straight line: Show_Bits(0x20), then Flush_Buffer32 with the live a0 left by Show_Bits and
    // the incoming a1..a3 lanes; returns the peeked 32-bit value.

    pair_u64!(
        old_mpeg2_get_bits32,
        new_mpeg2_get_bits32,
        ssx3_ee::s13::f_003b13a8__generated,
        a_mpeg2_get_bits32
    );

    #[test]
    fn mpeg2_get_bits32_boundary() {
        fakes::boundary(
            old_mpeg2_get_bits32,
            new_mpeg2_get_bits32,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_13a8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MPEG2_sequence_extension. ------------------------------------------------------------
    // Branches: header byte bit 7 clear (aspect fields from >>4 / &0xf), bit 7 set with low
    // nibble 5 (133/8), bit 7 set with another nibble (no aspect stores); ten Get_Bits calls, one
    // marker bit, and the float frame-rate / 400.0 scale arithmetic.

    pair_void!(
        old_mpeg2_sequence_extension,
        new_mpeg2_sequence_extension,
        ssx3_ee::s13::f_003b1ab0__generated,
        a_mpeg2_sequence_extension
    );

    #[test]
    fn mpeg2_sequence_extension_boundary() {
        fakes::boundary(
            old_mpeg2_sequence_extension,
            new_mpeg2_sequence_extension,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1ab0);
                fill(c, &mut r, LD, 0x500 / 4);
                put32(c, LD_PTR, LD);
                for addr in [
                    D_5095DC,
                    D_509520,
                    MPEG2_PROGRESSIVE_SEQUENCE,
                    D_509528,
                    D_50952C,
                    D_509530,
                    D_509534,
                    D_5094EC,
                    D_5094F0,
                    D_5094F4,
                    D_5094F8,
                    D_509504,
                    FRAME_RATE,
                    D_509510,
                    D_509514,
                    D_509518,
                ] {
                    put32(c, addr, r.next_u32());
                }
                let idx = (seed % 8) as u32;
                put32(c, D_509510, idx);
                for k in 0..16u32 {
                    let bits = if k == 0 { r.edge_f32() } else { r.next_u32() };
                    put32(c, FRAME_RATE_TABLE + 4 * k, bits);
                }
                for i in 0..64u32 {
                    put32(c, GB_TABLE + 4 * i, r.next_u32());
                }
                let header = match seed % 3 {
                    0 => {
                        let mid = r.next_u32() & 0x07;
                        (mid << 4) | (r.next_u32() & 0x0f)
                    }
                    1 => {
                        let mid = r.next_u32() & 0x07;
                        0x80 | (mid << 4) | 5
                    }
                    _ => {
                        let mid = r.next_u32() & 0x07;
                        let mut low = r.next_u32() & 0x0f;
                        if low == 5 {
                            low = 0;
                        }
                        0x80 | (mid << 4) | low
                    }
                };
                put32(c, GB_TABLE, header);
                put32(c, GB_TABLE + 4 * 9, r.next_u32() & 0x1f);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MPEG2_picture_display_extension. -----------------------------------------------------
    // Branches: all six combinations of progressive_sequence (nonzero/zero), picture_structure
    // (==3/!=3), D_509598 (zero/nonzero) and top_field_first (nonzero/zero), giving n = 1,2,3.
    // The n <= 0 loop guard is unreachable (n is always 1..3).

    pair_void!(
        old_mpeg2_picture_display_extension,
        new_mpeg2_picture_display_extension,
        ssx3_ee::s13::f_003b1fc8__generated,
        a_mpeg2_picture_display_extension
    );

    #[test]
    fn mpeg2_picture_display_extension_boundary() {
        fakes::boundary(
            old_mpeg2_picture_display_extension,
            new_mpeg2_picture_display_extension,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_1fc8);
                let (progressive, structure, top_first, d598) = match seed % 6 {
                    0 => (1u32, 1u32, 0u32, 0u32),
                    1 => (1, 1, 1, 1),
                    2 => (1, 1, 0, 1),
                    3 => (0, 1, 1, 1),
                    4 => (0, 3, 1, 0),
                    _ => (0, 3, 0, 1),
                };
                put32(c, MPEG2_PROGRESSIVE_SEQUENCE, progressive);
                put32(c, MPEG2_PICTURE_STRUCTURE, structure);
                put32(c, MPEG2_TOP_FIELD_FIRST, top_first);
                put32(c, D_509598, d598);
                fill(c, &mut r, D_5095C0, 0x20 / 4);
                fill(c, &mut r, D_5095D0, 0x20 / 4);
                for i in 0..64u32 {
                    put32(c, GB_TABLE + 4 * i, r.next_u32());
                }
            },
        );
    }

    // --- MPEG2_picture_spatial_scalable_extension. --------------------------------------------
    // Branches: each of the two 15-bit offsets below 0x4000 (stored as is) and at/above 0x4000
    // (stored minus 0x8000), all four combinations; six Get_Bits calls and two marker bits.

    pair_void!(
        old_mpeg2_picture_spatial_scalable_extension,
        new_mpeg2_picture_spatial_scalable_extension,
        ssx3_ee::s13::f_003b2230__generated,
        a_mpeg2_picture_spatial_scalable_extension
    );

    #[test]
    fn mpeg2_picture_spatial_scalable_extension_boundary() {
        fakes::boundary(
            old_mpeg2_picture_spatial_scalable_extension,
            new_mpeg2_picture_spatial_scalable_extension,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2230);
                fill(c, &mut r, LD, 0x440 / 4);
                put32(c, LD_PTR, LD);
                for addr in [D_5095F8, D_5095FC, D_509600, D_509604, D_509608, D_50960C] {
                    put32(c, addr, r.next_u32());
                }
                for i in 0..64u32 {
                    put32(c, GB_TABLE + 4 * i, r.next_u32());
                }
                let b2_large = seed & 1 != 0;
                let b3_large = seed & 2 != 0;
                let v2 = if b2_large {
                    0x4000 + r.next_u32() % 0x4000
                } else {
                    r.next_u32() % 0x4000
                };
                let v3 = if b3_large {
                    0x4000 + r.next_u32() % 0x4000
                } else {
                    r.next_u32() % 0x4000
                };
                put32(c, GB_TABLE + 4, v2);
                put32(c, GB_TABLE + 8, v3);
            },
        );
    }

    // --- MPEG2_picture_temporal_scalable_extension. -------------------------------------------
    // Straight line: calls MPEG2_Error(0x00495608) (the empty stub) and returns.

    pair_void!(
        old_mpeg2_picture_temporal_scalable_extension,
        new_mpeg2_picture_temporal_scalable_extension,
        ssx3_ee::s13::f_003b22f8__generated,
        a_mpeg2_picture_temporal_scalable_extension
    );

    #[test]
    fn mpeg2_picture_temporal_scalable_extension_boundary() {
        fakes::boundary(
            old_mpeg2_picture_temporal_scalable_extension,
            new_mpeg2_picture_temporal_scalable_extension,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_22f8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MPEG2_extra_bit_information. ---------------------------------------------------------
    // Branches: zero bit immediately (returns 0) and 1..4 leading one bits, each consuming
    // Flush_Buffer(8) before the next peek (returns the count). The event unwind / resume entries
    // are not reached in the 60 Hz fixtures.

    pair_u64!(
        old_mpeg2_extra_bit_information,
        new_mpeg2_extra_bit_information,
        ssx3_ee::s13::f_003b2318__generated,
        a_mpeg2_extra_bit_information
    );

    #[test]
    fn mpeg2_extra_bit_information_boundary() {
        fakes::boundary(
            old_mpeg2_extra_bit_information,
            new_mpeg2_extra_bit_information,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2318);
                let leading = seed % 5;
                for i in 0..64u32 {
                    put32(c, BIT_TABLE + 4 * i, if i < leading { 1 } else { 0 });
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}

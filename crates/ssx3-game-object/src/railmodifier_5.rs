//! `railmodifier_5` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-5`): the deferred-item radix sort, the rail modifier bounds
//! update/v03/build helpers, texture-use-table reset, VRAM node scratchpad transfers, stream
//! saves, the sync-node id equality test, modifier-block free helpers and the small object /
//! spline destructors.
//!
//! Guest memory stays at its original layout and is reached through the named offsets below:
//! `DeferMan`'s item count/array (`+0x67ca4`/`+0x67ca8`), its global second buffer
//! (`0x00505b70`) and the scratchpad stream slot (`gp+0x1384`), the texture usage table
//! (`0x0053ab80`, 2000 8-byte entries), the `VramHeap` node block (`0x1ff0` bytes plus its
//! trailing link at `+0x1ff0`), the rail modifier's owner/instance/node/xform fields and the
//! object/modifier v-tables. Calls into code that is still register-level stay `call_full`
//! calls by address with whole 64-bit argument lanes (same-unit calls included), so the call
//! logs match the generated bodies'. Virtual slots are read as `{ i16 delta; i16; u32 fn }` and
//! called with `call_full` (the slot's delta added to the receiver's low 32 bits).
//!
//! Floats: `RailModifier_UpdateBounds` subtracts and adds the 100-unit box margin on VU0
//! [`VuF32`] lanes; `RailModifier_BuildRailNodes` scales translation rows with scalar FPU
//! [`FpuF32`] `mul_s` and runs every VU0 matrix/vector combination with [`row_combine`] in the
//! old `mula`/`madda`/`madda`/`madd` order (first product then three `madd`s). The identity
//! matrix at `0x004ff1a0` is read from guest RAM.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except
//! the `0x20`-byte old-box scratch passed once to `SpatialHash_Update` in `RailModifier_v03`,
//! and the stack-pattern/scratch values that never leave the frame), VU0/FPU register leftovers,
//! event back-edge delivery timing (native code charges no cycles), the stack-pointer/scratch
//! `v0` leftovers where a void body's epilogue leaves a callee result, and stale argument
//! registers for callees that ignore them. Kernel services: none called directly; the
//! `InvalidDCache`/`SyncDCache` calls are forwarded by address to the installed kernel wrappers.

use crate::abi::{arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::node_sort_index;
use ssx3_game_intersect::mod_state::{ModifierBlock, tex_flip_of, uv_scroll_of};
use ssx3_game_intersect::uv_scroll::UvScrollModifier;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
const EA_MEMSET: u32 = 0x003e_6448;
const SPR_STREAM_NEXT_INDEX: u32 = 0x0038_f6a8;
const INVALID_DCACHE: u32 = 0x0042_47d8;
const SYNC_DCACHE: u32 = 0x0042_4698;
const SPR_STREAM_DOWNLOAD: u32 = 0x0038_f738;
const SPR_STREAM_UPLOAD: u32 = 0x0038_f708;
const RAIL_MODIFIER_UPDATE_BOUNDS: u32 = 0x0035_c040;
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const EA_MEM_ALLOC: u32 = 0x0031_7d70;
const MOD_OBJ_DTOR: u32 = 0x0035_53c0;
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `DeferMan` deferred-item count and 8-byte items (`key`, `value`), the global second buffer
/// and the scratchpad-stream global pointer.
const DEFER_COUNT: u32 = 0x6_7ca4;
const DEFER_ITEMS: u32 = 0x6_7ca8;
const DEFER_SCRATCH: u32 = 0x0050_5b70;
const GP_SPR_STREAM: u32 = 0x1384;

/// Scratchpad stream free pointer (`gp+0x2a94`), end of scratchpad, and the pattern quadword
/// the old body builds from `0x0000_0000_ffff_ffff` in both 64-bit halves.
const GP_SPR_FREE: u32 = 0x2a94;
const SPR_END: u32 = 0x7000_4000;
const FILL_PATTERN: u128 = 0x0000_0000_ffff_ffffu128 | (0x0000_0000_ffff_ffffu128 << 64);

/// Texture usage table (`0x0053ab80`, 2000 8-byte entries) and its last byte.
const TEX_USAGE_TABLE: u32 = 0x0053_ab80;
const TEX_USAGE_TABLE_LAST: u32 = 0x0053_e9ff;
const TEX_USAGE_ENTRIES: i64 = 2000;

/// `VramHeap` node block and trailing link word.
const VRAM_NODES_SIZE: u32 = 0x1ff0;

/// `RailModifier` fields.
const RAIL_OWNER: u32 = 0x40;
const RAIL_BOX_MIN: u32 = 0x10;
const RAIL_BOX_MAX: u32 = 0x20;
const RAIL_ID: u32 = 0x44;
const RAIL_NODE: u32 = 0x34;
const RAIL_XFORM: u32 = 0x50;
/// Owner object and its v-table slots (`{ delta: i16; i16; fn: u32 }`).
const OBJ_OBJECT: u32 = 0xc;
const OBJ_VTABLE: u32 = 0xc;
const OWNER_HAS_BOUNDS: u32 = 0x160;
const OWNER_GET_BOUNDS: u32 = 0x168;
/// The box margin, 100.0.
const MARGIN: u32 = 0x42c8_0000;

/// Rail-model fields used by `RailModifier_BuildRailNodes`.
const MODEL_MATRIX: u32 = 0x10;
const MODEL_TABLE: u32 = 0x80;
const MODEL_SCALE: u32 = 0x84;
const TABLE_LINKS: u32 = 0x8;
const LINK_NEXT: u32 = 0x0;
const LINK_MATRIX: u32 = 0xc;
const LINK_KIND: u32 = 0x8;
/// `EA_MemAllocNamed`'s allocator tag (`0x490000 - 0x15a0`).
const ALLOC_TAG: u32 = 0x0048_ea60;

/// Stream v-table slots (byte offset into the table).
const STREAM_WRITE_BYTES_SLOT: u32 = 0x8;
const STREAM_WRITE_PTR_SLOT: u32 = 0x28;

/// The object's "get id" v-table slot.
const OBJ_GET_ID_SLOT: u32 = 0x40;

/// V-table constants installed by the destructors (`+0xc` on object nodes, `+0` on spline
/// modifiers).
const OBJECT_V01_VTABLE: u32 = 0x0049_0e80;
const PARTICLE_V01_VTABLE: u32 = 0x0048_ee60;
const DEBOUNCE_VTABLE: u32 = 0x0049_06f0;
const RESTORE_NODE_VTABLE: u32 = 0x0049_1680;
const SPLINE_MODIFIER_V01_VTABLE: u32 = 0x0049_13f8;

/// The identity matrix copied into every `IntersectInfo` (`D_004FF1A0`).
const INTERSECT_IDENTITY: u32 = 0x004f_f1a0;
const INTERSECT_MATRIX: u32 = 0x90;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn rd_mat(c: &mut Cpu, a: u32) -> Mat4 {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

fn wr_mat(c: &mut Cpu, a: u32, m: &Mat4) {
    for (i, row) in m.iter().enumerate() {
        wrq(c, a.wrapping_add(0x10 * i as u32), *row);
    }
}

/// The old VU0 row combination: `v` times the four matrix rows, with a first `mula` product and
/// three `madda`/`madd` accumulations.
#[inline]
fn row_combine(rows: &Mat4, v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// The compiled `rm_build_mul_matrix` / `rm_build_concat` order: output row `r` is the
/// combination of `a`'s rows weighted by row `r` of `b`.
fn concat(a: &Mat4, b: &Mat4) -> Mat4 {
    [
        row_combine(a, b[0]),
        row_combine(a, b[1]),
        row_combine(a, b[2]),
        row_combine(a, b[3]),
    ]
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered on unwind, as the old prologue/epilogue does.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0] as u32;
    let base = stack.wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = sx(stack);
    }
    r
}

/// A v-table slot `{ i16 delta; i16; u32 fn }` at `vt + off`.
fn vtable_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(off));
    let func = c.lw(vt.wrapping_add(off + 4));
    (delta as u32, func as u32)
}

// --- DeferMan_SortBuckets (0x00364050). --------------------------------------------------------

/// `void DeferMan_SortBuckets(DeferMan* m)` (0x364050): LSD radix sort of the deferred draw
/// items (`self+0x67ca8`, count at `+0x67ca4`, 8 bytes per item, sorted by the 32-bit key) in
/// four byte passes, ping-ponging between the items and the global second buffer and ending
/// back in the items; the scratchpad stream block holds four 257-word histograms.
pub fn defer_man_sort_buckets(c: &mut Cpu, this_full: u64) -> R<()> {
    let man = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let items = man.wrapping_add(DEFER_ITEMS);
    let n = c.lw(man.wrapping_add(DEFER_COUNT)) as i64;
    let stream = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let hist = call_full(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream, 0, u64::MAX, 0, 0, 0, 0, 0],
    )?;
    let hist32 = hist as u32;
    let _ = call_full(c, EA_MEMSET, [hist, 0, 0x1010, 0, 0, 0, 0, 0])?;

    if n > 0 {
        let mut item = items;
        let mut remaining = n;
        while remaining != 0 {
            let key = rd32(c, item);
            let bytes = [key & 0xff, (key >> 8) & 0xff, (key >> 16) & 0xff, key >> 24];
            let bases = [4u32, 0x408, 0x80c, 0xc10];
            for (base, byte) in bases.into_iter().zip(bytes) {
                let at = hist32.wrapping_add(base).wrapping_add(byte.wrapping_mul(4));
                let v = rd32(c, at).wrapping_add(1);
                c.sw(at, v as u64);
            }
            remaining = remaining.wrapping_sub(1);
            item = item.wrapping_add(8);
        }
    }

    // Prefix sums of the 256 byte buckets in each of the four 257-word histograms.
    for i in 1..=255u32 {
        let at = hist32.wrapping_add(4 * i);
        for k in 0..4u32 {
            let pos = at.wrapping_add(k * 0x404);
            let v = rd32(c, pos).wrapping_add(rd32(c, pos.wrapping_sub(4)));
            c.sw(pos, v as u64);
        }
    }

    let mut src = items;
    let mut dst = DEFER_SCRATCH;
    for pass in 0..4u32 {
        let shift = pass * 8;
        let h = hist32.wrapping_add(pass * 0x404);
        if n > 0 {
            let mut item = src;
            let mut remaining = n;
            while remaining != 0 {
                let key = rd32(c, item);
                let slot = h.wrapping_add(((key >> shift) & 0xff).wrapping_mul(4));
                let index = rd32(c, slot);
                c.sw(slot, index.wrapping_add(1) as u64);
                let out = dst.wrapping_add(index.wrapping_shl(3));
                c.ldl(2, item.wrapping_add(7));
                c.ldr(2, item);
                c.sdl(2, out.wrapping_add(7));
                c.sdr(2, out);
                remaining = remaining.wrapping_sub(1);
                item = item.wrapping_add(8);
            }
        }
        core::mem::swap(&mut src, &mut dst);
    }
    let _ = call_full(c, SPR_STREAM_NEXT_INDEX, [stream, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- RailModifier_UpdateBounds (0x0035c040). ---------------------------------------------------

fn rail_owner_call(c: &mut Cpu, this: u32, slot: u32) -> R<u64> {
    let owner = c.lw(this.wrapping_add(RAIL_OWNER));
    let object = c.lw((owner as u32).wrapping_add(OBJ_OBJECT));
    let vt = c.lw((object as u32).wrapping_add(OBJ_VTABLE));
    let (delta, method) = vtable_slot(c, vt as u32, slot);
    let this_arg = sx((object as u32).wrapping_add(delta));
    call_full(c, method, [this_arg, object, 0, 0, 0, 0, 0, 0])
}

/// `void RailModifier_UpdateBounds(RailModifier* self)` (0x35c040): if the owner's object says
/// it has bounds (v-table `+0x160`), copy its bounding box (v-table `+0x168`: min, max) into
/// `self+0x10` / `+0x20`, grown by 100 units on x, y and z. Both owner/object/v-table words are
/// re-read for each virtual call.
pub fn rail_modifier_update_bounds(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let has_bounds = rail_owner_call(c, this, OWNER_HAS_BOUNDS)?;
    if has_bounds != 0 {
        let bounds = rail_owner_call(c, this, OWNER_GET_BOUNDS)?;
        let bounds_at = bounds as u32;
        let min = rdq(c, bounds_at);
        wrq(c, this.wrapping_add(RAIL_BOX_MIN), min);
        let max = rdq(c, bounds_at.wrapping_add(0x10));
        wrq(c, this.wrapping_add(RAIL_BOX_MAX), max);
        let pad = [VuF32(MARGIN), VuF32(MARGIN), VuF32(MARGIN), VuF32::ZERO];
        let min = rdq(c, this.wrapping_add(RAIL_BOX_MIN));
        wrq(
            c,
            this.wrapping_add(RAIL_BOX_MIN),
            [
                min[0] - pad[0],
                min[1] - pad[1],
                min[2] - pad[2],
                min[3] - pad[3],
            ],
        );
        let max = rdq(c, this.wrapping_add(RAIL_BOX_MAX));
        wrq(
            c,
            this.wrapping_add(RAIL_BOX_MAX),
            [
                max[0] + pad[0],
                max[1] + pad[1],
                max[2] + pad[2],
                max[3] + pad[3],
            ],
        );
    }
    Ok(())
}

// --- TexMan_ResetUsageTable (0x003666f8). ------------------------------------------------------

/// `void TexMan_ResetUsageTable(void)` (0x3666f8): invalidate the texture usage table's data
/// cache lines, fill the free scratchpad from the stream's free pointer (`gp+0x2a94`) to the end
/// with the pattern quadword, and DMA that block over the 2000-entry table in `free >> 3`-entry
/// chunks (clamping the last chunk to the entries left). Returns the loop's final compare (0).
pub fn tex_man_reset_usage_table(c: &mut Cpu) -> R<u64> {
    let _ = call_full(
        c,
        INVALID_DCACHE,
        [
            sx(TEX_USAGE_TABLE),
            sx(TEX_USAGE_TABLE_LAST),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let gp = c.g[GP][0] as u32;
    let free = c.lw(gp.wrapping_add(GP_SPR_FREE));
    let size = if free == 0 {
        0
    } else {
        SPR_END.wrapping_sub(free as u32)
    };
    let quads = size >> 4;
    if quads != 0 {
        let cursor = free as u32;
        for i in 0..quads {
            c.bus
                .write128(cursor.wrapping_add(i.wrapping_shl(4)), FILL_PATTERN);
        }
    }

    let free = c.lw(gp.wrapping_add(GP_SPR_FREE));
    let bytes = if free == 0 {
        0
    } else {
        SPR_END.wrapping_sub(free as u32)
    };
    let chunk = bytes >> 3;
    let table = TEX_USAGE_TABLE;
    let mut done: u32 = 0;
    loop {
        let remaining = TEX_USAGE_ENTRIES - done as i64;
        let mut this_chunk = chunk;
        if remaining < this_chunk as i64 {
            this_chunk = remaining as u32;
        }
        let a0 = table.wrapping_add(done.wrapping_shl(3));
        let a1 = this_chunk.wrapping_shl(3);
        done = done.wrapping_add(this_chunk);
        let _ = call_full(c, SPR_STREAM_DOWNLOAD, [sx(a0), sx(a1), 2, 0, 0, 0, 0, 0])?;
        if !((done as i64) < TEX_USAGE_ENTRIES) {
            break;
        }
    }
    Ok(0)
}

// --- RailModifier_v03 (0x0035c4e0). ------------------------------------------------------------

/// `void RailModifier_v03(RailModifier* self)` (0x35c4e0): copy the old box (`+0x10`/`+0x20`)
/// to a scratch buffer, recompute the box with `RailModifier_UpdateBounds`, then move the
/// modifier's spatial-hash entry with `SpatialHash_Update(World_GetNash(), 2, id, box, old)`.
pub fn rail_modifier_v03(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let box_ptr = this.wrapping_add(RAIL_BOX_MIN);
    let old_min = rdq(c, box_ptr);
    let old_max = rdq(c, box_ptr.wrapping_add(0x10));
    with_frame(c, 0x50, |c, old| {
        wrq(c, old, old_min);
        wrq(c, old.wrapping_add(0x10), old_max);
        let _ = call_full(
            c,
            RAIL_MODIFIER_UPDATE_BOUNDS,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let nash = call_full(c, WORLD_GET_NASH, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let id = c.lw(this.wrapping_add(RAIL_ID));
        let box_full = sx(box_ptr);
        let _ = call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [nash, 2, id, box_full, sx(old), 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- VramHeap_NodesToScratchpad (0x00365f68). --------------------------------------------------

/// `void VramHeap_NodesToScratchpad(VramHeap* self)` (0x365f68): write the node table back
/// from the data cache (`SyncDCache`) and DMA its `0x1ff0` bytes to the scratchpad stream
/// (flags 2: wait); store the upload's whole `v0` in the block's trailing word (`+0x1ff0`).
pub fn vram_heap_nodes_to_scratchpad(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let _ = call_full(
        c,
        SYNC_DCACHE,
        [
            this_full,
            sx(this.wrapping_add(VRAM_NODES_SIZE - 1)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let nodes = call_full(
        c,
        SPR_STREAM_UPLOAD,
        [this_full, VRAM_NODES_SIZE as u64, 2, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(VRAM_NODES_SIZE), nodes);
    Ok(())
}

// --- VramHeap_NodesFromScratchpad (0x00365fa8). ------------------------------------------------

/// `void VramHeap_NodesFromScratchpad(VramHeap* self)` (0x365fa8): invalidate the data cache
/// over the node block, DMA `0x1ff0` bytes from the scratchpad stream back to `self`, then set
/// the trailing link word (`+0x1ff0`) to `self`.
pub fn vram_heap_nodes_from_scratchpad(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let _ = call_full(
        c,
        INVALID_DCACHE,
        [
            this_full,
            sx(this.wrapping_add(VRAM_NODES_SIZE - 1)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let _ = call_full(
        c,
        SPR_STREAM_DOWNLOAD,
        [this_full, VRAM_NODES_SIZE as u64, 2, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(VRAM_NODES_SIZE), this_full);
    Ok(())
}

// --- UVScrollModifier_Save (0x0035fd98). -------------------------------------------------------

/// `void UVScrollModifier_Save(UVScrollModifier* self, Stream* out)` (0x35fd98): call the
/// stream's `write(data, size)` slot (`+0x8`/`+0xc`) with the modifier and `0x50` bytes, which the
/// stream copies out of the block: the scroller is released first.
pub fn uv_scroll_modifier_save(c: &mut Cpu, self_full: u64, out_full: u64) -> R<()> {
    c.release_object(self_full as u32);
    let out = out_full as u32;
    let vt = c.lw(out) as u32;
    let (delta, target) = vtable_slot(c, vt, STREAM_WRITE_BYTES_SLOT);
    let this_arg = sx(out.wrapping_add(delta));
    let _ = call_full(
        c,
        target,
        [
            this_arg,
            self_full,
            UvScrollModifier::SIZE as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- SyncProcess_IdEquals (0x00360840). --------------------------------------------------------

/// `bool SyncProcess_IdEquals(SyncProcess* self, Object* obj)` (0x360840): whether the
/// process's sync id (`self+0x14`, loaded as a sign-extended word) equals the whole 64-bit
/// `v0` of `obj`'s virtual "get id" method (v-table slot `+0x40`).
pub fn sync_process_id_equals(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<bool> {
    let this = this_full as u32;
    let obj = obj_full as u32;
    let vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
    let (delta, target) = vtable_slot(c, vt, OBJ_GET_ID_SLOT);
    let this_arg = sx(obj.wrapping_add(delta));
    let reported = call_full(c, target, [this_arg, obj_full, 0, 0, 0, 0, 0, 0])?;
    let id = node_sort_index(c, this) as i32 as i64 as u64;
    Ok((id ^ reported) == 0)
}

// --- ModifierBlock_FreeUVScroll (0x00353118). --------------------------------------------------

/// `void ModifierBlock_FreeUVScroll(ModifierBlock* self)` (0x353118): when the block owns a
/// UV-scroll modifier (`+0x4`), delete it and clear the slot.
pub fn modifier_block_free_uv_scroll(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let owned = uv_scroll_of(c, this);
    if owned != 0 {
        let _ = call_full(c, OPERATOR_DELETE, [owned, 0, 0, 0, 0, 0, 0, 0])?;
        c.with_view(this, |b: &mut ModifierBlock| b.uv_scroll = 0);
    }
    Ok(())
}

// --- ModifierBlock_FreeTexFlip (0x00353150). ---------------------------------------------------

/// `void ModifierBlock_FreeTexFlip(ModifierBlock* self)` (0x353150): when the block owns a
/// texture-flip modifier (`+0x8`), delete it and clear the slot.
pub fn modifier_block_free_tex_flip(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let owned = tex_flip_of(c, this);
    if owned != 0 {
        let _ = call_full(c, OPERATOR_DELETE, [owned, 0, 0, 0, 0, 0, 0, 0])?;
        c.with_view(this, |b: &mut ModifierBlock| b.tex_flip = 0);
    }
    Ok(())
}

// --- RailModifier_v02 (0x0035c540). ------------------------------------------------------------

/// `void RailModifier_v02(RailModifier* self, cStream* stream)` (0x35c540): save the
/// modifier's `0x30`-byte block at `+0x10` through the stream's `write bytes` slot
/// (`+0x8`/`+0xc`), then its instance pointer (`+0x40`) through `write pointer`
/// (`+0x28`/`+0x2c`). The slot is re-read from the stream and the instance re-read from the
/// modifier after the first call.
pub fn rail_modifier_v02(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let vt = c.lw(stream) as u32;
    let (delta, target) = vtable_slot(c, vt, STREAM_WRITE_BYTES_SLOT);
    let this_arg = sx(stream.wrapping_add(delta));
    let data_arg = sx(this.wrapping_add(RAIL_BOX_MIN));
    let _ = call_full(c, target, [this_arg, data_arg, 0x30, 0, 0, 0, 0, 0])?;
    let vt = c.lw(stream) as u32;
    let instance = c.lw(this.wrapping_add(RAIL_OWNER));
    let (delta, target) = vtable_slot(c, vt, STREAM_WRITE_PTR_SLOT);
    let this_arg = sx(stream.wrapping_add(delta));
    let _ = call_full(c, target, [this_arg, instance, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- RailModifier_BuildRailNodes (0x0035c0e8). -------------------------------------------------

/// `void RailModifier_BuildRailNodes(RailModifier* self)` (0x35c0e8): build the modifier's
/// transform at `+0x50`. Without a start node it is the rail's own matrix; otherwise the start
/// node's matrix (row 3 translation multiplied by the rail's scale), concatenated with each
/// following node's matrix (same scaling) down the node chain (`next == -1` ends it), then
/// with the rail's matrix. The 3x3 part is transposed, the translation replaced by
/// `[-(x,y,z), 1]` through the transposed rows, and a `0x10`-byte link `{next, .., 2, self}` is
/// allocated at `+0x44`.
pub fn rail_modifier_build_rail_nodes(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let model = c.lw(this.wrapping_add(RAIL_OWNER));
    let idx = c.lw(this.wrapping_add(RAIL_NODE));
    let table = c.lw((model as u32).wrapping_add(MODEL_TABLE));
    let links = c.lw((table as u32).wrapping_add(TABLE_LINKS));
    let xform = this.wrapping_add(RAIL_XFORM);

    if (idx as i64) < 0 {
        let rail_matrix = rd_mat(c, (model as u32).wrapping_add(MODEL_MATRIX));
        wr_mat(c, xform, &rail_matrix);
    } else {
        let scale = FpuF32(rd32(c, (model as u32).wrapping_add(MODEL_SCALE)));
        let link_ptr = (links as u32).wrapping_add((idx as u32).wrapping_shl(4));
        let matrix = c.lw(link_ptr.wrapping_add(LINK_MATRIX)) as u32;
        let start = rd_mat(c, matrix);
        wr_mat(c, xform, &start);
        // Row 3 (translation) *= scale; the w lane is multiplied by 1.0.
        let row3 = rdq(c, this.wrapping_add(RAIL_XFORM + 0x30));
        let scaled = [
            FpuF32(row3[0].0) * scale,
            FpuF32(row3[1].0) * scale,
            FpuF32(row3[2].0) * scale,
            FpuF32(row3[3].0) * FpuF32::ONE,
        ];
        wrq(
            c,
            this.wrapping_add(RAIL_XFORM + 0x30),
            [
                VuF32(scaled[0].0),
                VuF32(scaled[1].0),
                VuF32(scaled[2].0),
                VuF32(scaled[3].0),
            ],
        );

        let next = c.lw(link_ptr.wrapping_add(LINK_NEXT));
        if (next as i64) != -1 {
            let mut current = next;
            loop {
                let link = (links as u32).wrapping_add((current as u32).wrapping_shl(4));
                let matrix = c.lw(link.wrapping_add(LINK_MATRIX)) as u32;
                let mut node = rd_mat(c, matrix);
                let row3 = node[3];
                let scaled = [
                    FpuF32(row3[0].0) * scale,
                    FpuF32(row3[1].0) * scale,
                    FpuF32(row3[2].0) * scale,
                    FpuF32(row3[3].0) * FpuF32::ONE,
                ];
                node[3] = [
                    VuF32(scaled[0].0),
                    VuF32(scaled[1].0),
                    VuF32(scaled[2].0),
                    VuF32(scaled[3].0),
                ];
                let current_xform = rd_mat(c, xform);
                let result = concat(&node, &current_xform);
                wr_mat(c, xform, &result);
                let next = c.lw(link.wrapping_add(LINK_NEXT));
                if (next as i64) == -1 {
                    break;
                }
                current = next;
            }
        }

        let model = c.lw(this.wrapping_add(RAIL_OWNER));
        let rail_matrix = rd_mat(c, (model as u32).wrapping_add(MODEL_MATRIX));
        let current_xform = rd_mat(c, xform);
        let result = concat(&rail_matrix, &current_xform);
        wr_mat(c, xform, &result);
    }

    // Transpose the 3x3 part: swap (0,1)/(1,0), (0,2)/(2,0), (1,2)/(2,1).
    let a01 = rd32(c, this.wrapping_add(RAIL_XFORM + 0x04));
    let a10 = rd32(c, this.wrapping_add(RAIL_XFORM + 0x10));
    c.sw(this.wrapping_add(RAIL_XFORM + 0x10), a01 as u64);
    let a02 = rd32(c, this.wrapping_add(RAIL_XFORM + 0x08));
    let a20 = rd32(c, this.wrapping_add(RAIL_XFORM + 0x20));
    c.sw(this.wrapping_add(RAIL_XFORM + 0x20), a02 as u64);
    let row3 = rdq(c, this.wrapping_add(RAIL_XFORM + 0x30));
    c.sw(this.wrapping_add(RAIL_XFORM + 0x04), a10 as u64);
    let a12 = rd32(c, this.wrapping_add(RAIL_XFORM + 0x18));
    let a21 = rd32(c, this.wrapping_add(RAIL_XFORM + 0x24));
    c.sw(this.wrapping_add(RAIL_XFORM + 0x18), a21 as u64);
    c.sw(this.wrapping_add(RAIL_XFORM + 0x08), a20 as u64);
    c.sw(this.wrapping_add(RAIL_XFORM + 0x24), a12 as u64);

    // Translation: -(x,y,z) through the transposed rows, w = 1.0.
    let neg = [
        row3[0] * VuF32(0xbf80_0000),
        row3[1] * VuF32(0xbf80_0000),
        row3[2] * VuF32(0xbf80_0000),
        row3[3] * VuF32(0xbf80_0000),
    ];
    let transposed = rd_mat(c, xform);
    let mut new_row3 = row_combine(&transposed, [neg[0], neg[1], neg[2], VuF32::ZERO]);
    new_row3[3] = VuF32(0x3f80_0000);
    wrq(c, this.wrapping_add(RAIL_XFORM + 0x30), new_row3);

    let link = call_full(
        c,
        EA_MEM_ALLOC,
        [0x10, sx(ALLOC_TAG), 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let link_at = link as u32;
    c.sw(link_at.wrapping_add(LINK_MATRIX), this as u64);
    c.sw(link_at.wrapping_add(LINK_KIND), 2);
    c.sw(this.wrapping_add(RAIL_ID), link);
    Ok(())
}

// --- Object_v01 (0x00361038). ------------------------------------------------------------------

/// `Object* Object_v01(Object* self, int flags)` (0x361038): reinstall the rail modifier
/// object's v-table (`0x490e80`) at `+0xc` and chain to `ModObj_dtor(self, flags)` with both
/// incoming whole lanes forwarded.
pub fn object_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    c.sw(
        (this_full as u32).wrapping_add(OBJ_VTABLE),
        OBJECT_V01_VTABLE as u64,
    );
    let _ = call_full(c, MOD_OBJ_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- IntersectInfo_ResetMatrix (0x003612c0). ---------------------------------------------------

/// `void IntersectInfo_ResetMatrix(IntersectInfo* self)` (0x3612c0): copy the four identity
/// quadwords at `0x004ff1a0` into `self->matrix` (`+0x90`). All four source quads are loaded
/// before any destination store. Returns the source pointer left in `v0`.
pub fn intersect_info_reset_matrix(c: &mut Cpu, this_full: u64) -> u32 {
    let src = INTERSECT_IDENTITY;
    let dst = (this_full as u32).wrapping_add(INTERSECT_MATRIX);
    let quads = [
        c.bus.read128(src),
        c.bus.read128(src.wrapping_add(0x10)),
        c.bus.read128(src.wrapping_add(0x20)),
        c.bus.read128(src.wrapping_add(0x30)),
    ];
    for (i, quad) in quads.into_iter().enumerate() {
        c.bus.write128(dst.wrapping_add(0x10 * i as u32), quad);
    }
    src
}

// --- Particle_v01 (0x361d50). ------------------------------------------------------------------

/// `cParticleNode::~cParticleNode(this)` (0x361d50): install the `cParticleNode` v-table
/// (`0x48ee60`) at `+0xc` and run the base destructor with both incoming whole lanes.
pub fn particle_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    c.sw(
        (this_full as u32).wrapping_add(OBJ_VTABLE),
        PARTICLE_V01_VTABLE as u64,
    );
    let _ = call_full(c, MOD_OBJ_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- RestoreNode_dtor (0x360ab8). --------------------------------------------------------------

/// `RestoreNode::~RestoreNode(RestoreNode* self, int flags)` (0x360ab8): restore the
/// `RestoreNode` v-table (`0x491680`) at `+0xc`, then run `WorldObj_dtor(self, flags)`.
pub fn restore_node_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    c.sw(
        (this_full as u32).wrapping_add(OBJ_VTABLE),
        RESTORE_NODE_VTABLE as u64,
    );
    let _ = call_full(c, WORLD_OBJ_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Debounce_v01 (0x3614d0). ------------------------------------------------------------------

/// `Debounce::~Debounce(Debounce* self, int flags)` (0x3614d0): restore the `Debounce`
/// v-table (`0x4906f0`) at `+0xc`, then run `ModObj_dtor(self, flags)` with both incoming
/// whole lanes.
pub fn debounce_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    c.sw(
        (this_full as u32).wrapping_add(OBJ_VTABLE),
        DEBOUNCE_VTABLE as u64,
    );
    let _ = call_full(c, MOD_OBJ_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SplineModifier_v01 (0x361b18). ------------------------------------------------------------

/// `void SplineModifier_v01(cSplineModifier* m, int flags)` (0x361b18): store the base
/// `cSplineModifier` v-table (`0x4913f8`) at `+0` and, when bit 0 of `flags` is set, call
/// `operator delete(self)` with the whole incoming self lane. Returns the final whole `v0`
/// (the v-table constant when not deleting, otherwise the delete result).
pub fn spline_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let vtable = sx(SPLINE_MODIFIER_V01_VTABLE);
    c.sw(this_full as u32, vtable);
    if (flags_full & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 1, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(vtable)
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_defer_man_sort_buckets(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = defer_man_sort_buckets(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_rail_modifier_update_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_update_bounds(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_tex_man_reset_usage_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_reset_usage_table(c);
    done_u64(c, ra, r);
}

fn a_rail_modifier_v03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_v03(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_vram_heap_nodes_to_scratchpad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_nodes_to_scratchpad(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_vram_heap_nodes_from_scratchpad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_nodes_from_scratchpad(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_uv_scroll_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uv_scroll_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_sync_process_id_equals(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = sync_process_id_equals(c, arg64(c, 0), arg64(c, 1)) {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_modifier_block_free_uv_scroll(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_free_uv_scroll(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_modifier_block_free_tex_flip(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_free_tex_flip(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_rail_modifier_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_v02(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rail_modifier_build_rail_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_build_rail_nodes(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_object_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = object_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_intersect_info_reset_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = intersect_info_reset_matrix(c, arg64(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_particle_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_restore_node_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = restore_node_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_debounce_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spline_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_4050,
        a_defer_man_sort_buckets,
        "DeferMan_SortBuckets",
    ),
    (
        0x0035_c040,
        a_rail_modifier_update_bounds,
        "RailModifier_UpdateBounds",
    ),
    (
        0x0036_66f8,
        a_tex_man_reset_usage_table,
        "TexMan_ResetUsageTable",
    ),
    (0x0035_c4e0, a_rail_modifier_v03, "RailModifier_v03"),
    (
        0x0036_5f68,
        a_vram_heap_nodes_to_scratchpad,
        "VramHeap_NodesToScratchpad",
    ),
    (
        0x0036_5fa8,
        a_vram_heap_nodes_from_scratchpad,
        "VramHeap_NodesFromScratchpad",
    ),
    (
        0x0035_fd98,
        a_uv_scroll_modifier_save,
        "UVScrollModifier_Save",
    ),
    (
        0x0036_0840,
        a_sync_process_id_equals,
        "SyncProcess_IdEquals",
    ),
    (
        0x0035_3118,
        a_modifier_block_free_uv_scroll,
        "ModifierBlock_FreeUVScroll",
    ),
    (
        0x0035_3150,
        a_modifier_block_free_tex_flip,
        "ModifierBlock_FreeTexFlip",
    ),
    (0x0035_c540, a_rail_modifier_v02, "RailModifier_v02"),
    (
        0x0035_c0e8,
        a_rail_modifier_build_rail_nodes,
        "RailModifier_BuildRailNodes",
    ),
    (0x0036_1038, a_object_v01, "Object_v01"),
    (
        0x0036_12c0,
        a_intersect_info_reset_matrix,
        "IntersectInfo_ResetMatrix",
    ),
    (0x0036_1d50, a_particle_v01, "Particle_v01"),
    (0x0036_0ab8, a_restore_node_dtor, "RestoreNode_dtor"),
    (0x0036_14d0, a_debounce_v01, "Debounce_v01"),
    (0x0036_1b18, a_spline_modifier_v01, "SplineModifier_v01"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::maybe_stale;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// The typed words as the guest lays them out.
    const BLOCK_UV_SCROLL: u32 = 0x4;
    const BLOCK_TEX_FLIP: u32 = 0x8;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_5`).
    const GATE: u32 = DATA + 0x2d70;
    const MAGIC: u32 = 0x5e22_0028;

    /// This module's fixture range: `DATA + 0x4a_0000 .. DATA + 0x53_0000`.
    const F: u32 = DATA + 0x4a_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_DELETE_RET: u32 = CFG + 0x00;
    const CFG_ALLOC_RET: u32 = CFG + 0x08;
    const CFG_DTOR_RET: u32 = CFG + 0x10;
    const CFG_UPLOAD_RET: u32 = CFG + 0x18;
    const CFG_NASH: u32 = CFG + 0x20;
    const CFG_JOURNAL: u32 = CFG + 0x28;
    const CFG_NEWBOX: u32 = CFG + 0x30;
    const CFG_SYNC_RET: u32 = CFG + 0x50;
    const CFG_HAS_RET: u32 = CFG + 0x58;
    const CFG_BOUNDS: u32 = CFG + 0x60;
    /// An offset in the cleared words at `CFG`.
    const CFG_DELETE_UNWINDS: u32 = 0x68;
    /// Where the unwinding delete stops.
    const UNWOUND_PC: u32 = 0xdead_0000;

    const DEFER_MAN: u32 = F + 0x1000;
    const DEFER_STREAM: u32 = F + 0x7_0000;
    const DEFER_HIST: u32 = F + 0x7_2000;

    const V02_SELF: u32 = F + 0x5_0000;
    const V02_STREAM: u32 = F + 0x5_1000;
    const V02_VT1: u32 = F + 0x5_2000;
    const V02_VT2: u32 = F + 0x5_3000;
    const V02_NEW_INST: u32 = F + 0x5_4000;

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

    fn record_v0(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `v0`, and whether the body stopped where its callee did instead of returning.
    fn record_v0_and_stop(c: &mut Cpu) {
        record_v0(c);
        let stopped = c.pc == UNWOUND_PC;
        c.bus.write32(RESULT + 8, stopped as u32);
    }

    fn rand_vec(r: &mut Rng, edge: bool) -> [u32; 4] {
        let mut v = [0u32; 4];
        for x in v.iter_mut() {
            *x = if edge { r.edge_f32() } else { r.f32(50.0) };
        }
        v
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_spr_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        c.g[V0][0] = DEFER_HIST as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spr_next_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_next_index),
                ssx3_ee::s12::f_0038f6a8__generated,
            );
        }
        c.g[V0][0] = 0xdead_beef_1234_5678;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        for i in 0..(0x1010u32 / 4) {
            c.bus.write32(dst.wrapping_add(4 * i), 0);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_invalid_dcache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_invalid_dcache),
                ssx3_ee::s15::f_004247d8__generated,
            );
        }
        c.g[V0][0] = 0x5555;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sync_dcache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sync_dcache),
                ssx3_ee::s15::f_00424698__generated,
            );
        }
        c.g[V0][0] = 0x6666;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spr_download(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_download),
                ssx3_ee::s12::f_0038f738__generated,
            );
        }
        let bytes = c.g[A1][0] as u32;
        let base = c.bus.read32(GAME_GP.wrapping_add(GP_SPR_FREE));
        let words = (bytes.min(64) >> 2) as u32;
        let mut h = 0u32;
        for i in 0..words {
            h = h.rotate_left(5) ^ c.bus.read32(base.wrapping_add(4 * i));
        }
        c.bus.write32(CFG + CFG_JOURNAL, h);
        c.g[V0][0] = 0x1234_5678_9abc_def0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spr_upload(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_upload),
                ssx3_ee::s12::f_0038f708__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_UPLOAD_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_bounds(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_bounds),
                ssx3_ee::s11::f_0035c040__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        for i in 0..8u32 {
            let v = c.bus.read32(CFG + CFG_NEWBOX + 4 * i);
            c.bus.write32(this.wrapping_add(RAIL_BOX_MIN + 4 * i), v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_get_nash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_nash),
                ssx3_ee::s09::f_002d1be0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_NASH);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spatial_hash_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spatial_hash_update),
                ssx3_ee::s10::f_003291e0__generated,
            );
        }
        let old = c.g[T0][0] as u32;
        let mut sum = 0u32;
        for i in 0..8u32 {
            sum = sum
                .wrapping_mul(31)
                .wrapping_add(c.bus.read32(old.wrapping_add(4 * i)));
        }
        c.bus.write32(CFG + CFG_JOURNAL, sum);
        c.g[V0][0] = 0x7777;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_DELETE_RET);
        c.pc = if c.bus.read32(CFG + CFG_DELETE_UNWINDS) != 0 {
            UNWOUND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_obj_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_dtor),
                ssx3_ee::s11::f_003553c0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_DTOR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_dtor),
                ssx3_ee::s11::f_0034fbf0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_DTOR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_spr_begin_block,
                prev_cell(fake_spr_begin_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F6A8),
                fake_spr_next_index,
                prev_cell(fake_spr_next_index),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004247D8),
                fake_invalid_dcache,
                prev_cell(fake_invalid_dcache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424698),
                fake_sync_dcache,
                prev_cell(fake_sync_dcache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F738),
                fake_spr_download,
                prev_cell(fake_spr_download),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F708),
                fake_spr_upload,
                prev_cell(fake_spr_upload),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035C040),
                fake_update_bounds,
                prev_cell(fake_update_bounds),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BE0),
                fake_world_get_nash,
                prev_cell(fake_world_get_nash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003291E0),
                fake_spatial_hash_update,
                prev_cell(fake_spatial_hash_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003553C0),
                fake_mod_obj_dtor,
                prev_cell(fake_mod_obj_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FBF0),
                fake_world_obj_dtor,
                prev_cell(fake_world_obj_dtor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(0x100u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Custom miss hooks for synthetic virtual targets. -------------------------------------

    fn miss_bounds(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == fakes::FAKE {
            c.g[V0][0] = c.bus.read64(CFG + CFG_HAS_RET);
        } else if target == fakes::FAKE + 0x10 {
            c.g[V0][0] = c.bus.read64(CFG + CFG_BOUNDS);
        }
    }

    fn miss_sync(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == fakes::FAKE {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SYNC_RET);
        }
    }

    fn miss_v02(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == fakes::FAKE {
            c.bus.write32(V02_STREAM, V02_VT2);
            c.bus
                .write32(V02_SELF.wrapping_add(RAIL_OWNER), V02_NEW_INST);
        }
    }

    // --- Old/new wrappers. ---------------------------------------------------------------------

    fn old_defer(c: &mut Cpu) {
        ssx3_ee::s12::f_00364050__generated(c);
        record_v0(c);
    }
    fn new_defer(c: &mut Cpu) {
        a_defer_man_sort_buckets(c);
        record_v0(c);
    }

    fn old_update_bounds(c: &mut Cpu) {
        ssx3_ee::s11::f_0035c040__generated(c);
        record_v0(c);
    }
    fn new_update_bounds(c: &mut Cpu) {
        a_rail_modifier_update_bounds(c);
        record_v0(c);
    }

    fn old_tex_reset(c: &mut Cpu) {
        ssx3_ee::s12::f_003666f8__generated(c);
        record_v0(c);
    }
    fn new_tex_reset(c: &mut Cpu) {
        a_tex_man_reset_usage_table(c);
        record_v0(c);
    }

    fn old_v03(c: &mut Cpu) {
        ssx3_ee::s11::f_0035c4e0__generated(c);
        record_v0(c);
    }
    fn new_v03(c: &mut Cpu) {
        a_rail_modifier_v03(c);
        record_v0(c);
    }

    fn old_vram_to(c: &mut Cpu) {
        ssx3_ee::s12::f_00365f68__generated(c);
        record_v0(c);
    }
    fn new_vram_to(c: &mut Cpu) {
        a_vram_heap_nodes_to_scratchpad(c);
        record_v0(c);
    }

    fn old_vram_from(c: &mut Cpu) {
        ssx3_ee::s12::f_00365fa8__generated(c);
        record_v0(c);
    }
    fn new_vram_from(c: &mut Cpu) {
        a_vram_heap_nodes_from_scratchpad(c);
        record_v0(c);
    }

    fn old_uv_save(c: &mut Cpu) {
        c.release_object(c.g[A0][0] as u32);
        ssx3_ee::s12::f_0035fd98__generated(c);
        record_v0(c);
    }
    fn new_uv_save(c: &mut Cpu) {
        a_uv_scroll_modifier_save(c);
        record_v0(c);
    }

    fn old_sync(c: &mut Cpu) {
        ssx3_ee::s12::f_00360840__generated(c);
        record_v0(c);
    }
    fn new_sync(c: &mut Cpu) {
        a_sync_process_id_equals(c);
        record_v0(c);
    }

    fn old_free_uv(c: &mut Cpu) {
        ssx3_ee::s11::f_00353118__generated(c);
        record_v0_and_stop(c);
    }
    fn new_free_uv(c: &mut Cpu) {
        a_modifier_block_free_uv_scroll(c);
        record_v0_and_stop(c);
    }

    fn old_free_tex(c: &mut Cpu) {
        ssx3_ee::s11::f_00353150__generated(c);
        record_v0_and_stop(c);
    }
    fn new_free_tex(c: &mut Cpu) {
        a_modifier_block_free_tex_flip(c);
        record_v0_and_stop(c);
    }

    fn old_v02(c: &mut Cpu) {
        ssx3_ee::s11::f_0035c540__generated(c);
        record_v0(c);
    }
    fn new_v02(c: &mut Cpu) {
        a_rail_modifier_v02(c);
        record_v0(c);
    }

    fn old_build(c: &mut Cpu) {
        ssx3_ee::s11::f_0035c0e8__generated(c);
        record_v0(c);
    }
    fn new_build(c: &mut Cpu) {
        a_rail_modifier_build_rail_nodes(c);
        record_v0(c);
    }

    fn old_object(c: &mut Cpu) {
        ssx3_ee::s12::f_00361038__generated(c);
        record_v0(c);
    }
    fn new_object(c: &mut Cpu) {
        a_object_v01(c);
        record_v0(c);
    }

    fn old_intersect(c: &mut Cpu) {
        ssx3_ee::s12::f_003612c0__generated(c);
        record_v0(c);
    }
    fn new_intersect(c: &mut Cpu) {
        a_intersect_info_reset_matrix(c);
        record_v0(c);
    }

    fn old_particle(c: &mut Cpu) {
        ssx3_ee::s12::f_00361d50__generated(c);
        record_v0(c);
    }
    fn new_particle(c: &mut Cpu) {
        a_particle_v01(c);
        record_v0(c);
    }

    fn old_restore(c: &mut Cpu) {
        ssx3_ee::s12::f_00360ab8__generated(c);
        record_v0(c);
    }
    fn new_restore(c: &mut Cpu) {
        a_restore_node_dtor(c);
        record_v0(c);
    }

    fn old_debounce(c: &mut Cpu) {
        ssx3_ee::s12::f_003614d0__generated(c);
        record_v0(c);
    }
    fn new_debounce(c: &mut Cpu) {
        a_debounce_v01(c);
        record_v0(c);
    }

    fn old_spline(c: &mut Cpu) {
        ssx3_ee::s12::f_00361b18__generated(c);
        record_v0(c);
    }
    fn new_spline(c: &mut Cpu) {
        a_spline_modifier_v01(c);
        record_v0(c);
    }

    // --- DeferMan_SortBuckets. -----------------------------------------------------------------
    // Branches: n <= 0 (no count/scatter inner loops), n == 1, n in 2..64; keys all-random,
    // sparse bytes and small; all four byte histogram counts, all 255 prefix-sum iterations,
    // all four scatter passes, empty inner loops for n == 0, and the trailing stream
    // NextIndex call. The fake memset zeroes the 0x1010-byte histogram block so its contents are
    // compared too; the scratchpad fill is hashed by the fake download in the tex reset test.

    #[test]
    fn defer_man_sort_buckets_boundary() {
        fakes::boundary(old_defer, new_defer, 100, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_4050);
            put32(c, GAME_GP.wrapping_add(GP_SPR_STREAM), DEFER_STREAM);
            fill(c, &mut r, DEFER_SCRATCH, 128);
            fill(c, &mut r, DEFER_HIST, 0x1010 / 4);
            let n = match seed % 5 {
                0 => 0,
                1 => 1,
                _ => r.next_u32() % 65,
            };
            put32(c, DEFER_MAN.wrapping_add(DEFER_COUNT), n);
            let items = DEFER_MAN.wrapping_add(DEFER_ITEMS);
            for i in 0..n {
                let key = match seed % 3 {
                    0 => r.next_u32(),
                    1 => r.next_u32() & 0x0103_0107,
                    _ => r.next_u32() % 300,
                };
                let val = r.next_u32();
                put32(c, items.wrapping_add(8 * i), key);
                put32(c, items.wrapping_add(8 * i + 4), val);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DEFER_MAN as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RailModifier_UpdateBounds. ------------------------------------------------------------
    // Branches: has-bounds false (real 0x1406c0 leaf returns 0, box untouched) and true (synthetic
    // miss target returns CFG_HAS_RET); get-bounds returns a high-word-bearing box pointer; box
    // copy then VU0 margin subtract/add on min/max with edge float lanes. Both owner chains are
    // re-read. Whole bounds pointer is returned and compared through RESULT.

    #[test]
    fn rail_modifier_update_bounds_boundary() {
        fakes::boundary(old_update_bounds, new_update_bounds, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_c040);
            c.hooks.miss = miss_bounds;
            let this = F + 0x1_0000;
            let owner = F + 0x1_0100;
            let object = F + 0x1_0200;
            let vt = F + 0x1_0300;
            let bounds = F + 0x1_0400;
            fill(c, &mut r, this, 0x60 / 4);
            fill(c, &mut r, owner, 0x20 / 4);
            fill(c, &mut r, object, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, this.wrapping_add(RAIL_OWNER), owner);
            put32(c, owner.wrapping_add(OBJ_OBJECT), object);
            put32(c, object.wrapping_add(OBJ_VTABLE), vt);
            let delta1 = (r.next_u32() as i16 as i32 & !3) as u16;
            let delta2 = (r.next_u32() as i16 as i32 & !3) as u16;
            put16(c, vt.wrapping_add(OWNER_HAS_BOUNDS), delta1);
            put16(c, vt.wrapping_add(OWNER_GET_BOUNDS), delta2);
            let real = seed % 4 == 0;
            put32(
                c,
                vt.wrapping_add(OWNER_HAS_BOUNDS + 4),
                if real { 0x0014_06c0 } else { fakes::FAKE },
            );
            put32(c, vt.wrapping_add(OWNER_GET_BOUNDS + 4), fakes::FAKE + 0x10);
            put64(c, CFG + CFG_HAS_RET, 1);
            put64(c, CFG + CFG_BOUNDS, high_bits(&mut r, seed) | bounds as u64);
            for k in 0..2u32 {
                put_vec(
                    c,
                    bounds.wrapping_add(0x10 * k),
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.next_u32()],
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexMan_ResetUsageTable. ---------------------------------------------------------------
    // Branches: free pointer non-null with 0x400..0x4000 free bytes (16..1024 quads); chunk larger
    // than 2000 (clamped single call) and smaller (multiple calls, last chunk shorter); the fill
    // loop writes the pattern quadword from the free pointer to SPR_END. The fake download hashes
    // the first 64 bytes of scratchpad into CFG_JOURNAL, comparing the fill pattern. The null
    // free-pointer branch is not reached: the old body then calls Download with a zero chunk and
    // loops forever.

    #[test]
    fn tex_man_reset_usage_table_boundary() {
        fakes::boundary(old_tex_reset, new_tex_reset, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_66f8);
            let free = 0x400 + (r.next_u32() % 0x3c1) * 0x10;
            put32(c, GAME_GP.wrapping_add(GP_SPR_FREE), SPR_END - free);
            for i in 0..0x1000usize {
                let v = r.next_u32();
                c.bus.spr[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            put32(c, CFG + CFG_JOURNAL, 0);
        });
    }

    // --- RailModifier_v03. ---------------------------------------------------------------------
    // Straight-line: old box copied to the scratch buffer before UpdateBounds; the fake
    // UpdateBounds overwrites the modifier's box with CFG_NEWBOX; SpatialHash_Update's fake reads
    // the old-box pointer in t0 and hashes its contents into CFG_JOURNAL (proving the copy was
    // made before UpdateBounds); whole World_GetNash pointer, id and box pointer are forwarded.

    #[test]
    fn rail_modifier_v03_boundary() {
        fakes::boundary(old_v03, new_v03, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_c4e0);
            let this = F + 0x1_1000;
            fill(c, &mut r, this, 0x80 / 4);
            for i in 0..8u32 {
                put32(c, CFG + CFG_NEWBOX + 4 * i, r.next_u32());
            }
            put64(
                c,
                CFG + CFG_NASH,
                high_bits(&mut r, seed) | (F + 0x1_2000) as u64,
            );
            put32(c, CFG + CFG_JOURNAL, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- VramHeap_NodesToScratchpad. -----------------------------------------------------------
    // Straight-line: whole incoming self lane forwarded to SyncDCache and SprStream_Upload,
    // sign-extended end pointer (self+0x1fef), size/flags, and the upload's whole result stored
    // (low word) in the trailing link and returned in v0.

    #[test]
    fn vram_heap_nodes_to_scratchpad_boundary() {
        fakes::boundary(old_vram_to, new_vram_to, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_5f68);
            let heap = F + 0x1_3000;
            fill(c, &mut r, heap, VRAM_NODES_SIZE / 4 + 4);
            put64(
                c,
                CFG + CFG_UPLOAD_RET,
                high_bits(&mut r, seed) | (F + 0x1_4000) as u64,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | heap as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- VramHeap_NodesFromScratchpad. ---------------------------------------------------------
    // Straight-line: InvalidDCache and SprStream_Download with whole self lane and sign-extended
    // end pointer; the trailing link receives self's low word, while whole v0 preserves the
    // download result.

    #[test]
    fn vram_heap_nodes_from_scratchpad_boundary() {
        fakes::boundary(old_vram_from, new_vram_from, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_5fa8);
            let heap = F + 0x1_6000;
            fill(c, &mut r, heap, VRAM_NODES_SIZE / 4 + 4);
            put32(c, GAME_GP.wrapping_add(GP_SPR_FREE), 0x7000_0000);
            put32(c, CFG + CFG_JOURNAL, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | heap as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UVScrollModifier_Save. ----------------------------------------------------------------
    // Straight-line: stream slot +0x8/+0xc with signed deltas; args `(out + delta, whole self
    // lane, 0x50)`; synthetic miss target.

    /// The stream of `UVScrollModifier_Save`: it copies `a2` bytes out of `a1`.
    fn miss_stream_copies(c: &mut Cpu, target: u32) {
        let (from, len) = (c.g[A1][0] as u32, c.g[A2][0] as usize);
        assert!(
            c.live_object::<UvScrollModifier>(from).is_none(),
            "the block belongs to the stream now"
        );
        let bytes = c.bus.read_bytes(from, len);
        c.bus.write_bytes(F + 0x1_b800, &bytes);
        fakes::fake_call(c, target);
    }

    #[test]
    fn uv_scroll_modifier_save_boundary() {
        fakes::boundary(old_uv_save, new_uv_save, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_fd98);
            let this = F + 0x1_9000;
            let out = F + 0x1_a000;
            let vt = F + 0x1_b000;
            fill(c, &mut r, this, 0x50 / 4);
            if r.next_u32() % 2 == 0 {
                c.object::<UvScrollModifier>(this);
                fill(c, &mut r, this, UvScrollModifier::SIZE / 4);
            }
            c.hooks.miss = miss_stream_copies;
            fill(c, &mut r, out, 0x10 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, out, vt);
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            put16(c, vt.wrapping_add(STREAM_WRITE_BYTES_SLOT), delta);
            put32(c, vt.wrapping_add(STREAM_WRITE_BYTES_SLOT + 4), fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SyncProcess_IdEquals. -----------------------------------------------------------------
    // Branches: ids equal (true) for random ids including high-bit sign-extended ids and zero;
    // ids unequal (false) for low-word differences, and for a high-bit id whose low 32 bits equal
    // a zero-extended return value (full 64-bit xor check). The miss hook returns the configured
    // whole 64-bit get-id v0; the whole object lane is forwarded in a1.

    #[test]
    fn sync_process_id_equals_boundary() {
        fakes::boundary(old_sync, new_sync, 100, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_0840);
            c.hooks.miss = miss_sync;
            let this = F + 0x1_c000;
            let obj = F + 0x1_d000;
            let vt = F + 0x1_e000;
            fill(c, &mut r, this, 0x20 / 4);
            fill(c, &mut r, obj, 0x20 / 4);
            fill(c, &mut r, vt, 0x60 / 4);
            put32(c, obj.wrapping_add(OBJ_VTABLE), vt);
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            put16(c, vt.wrapping_add(OBJ_GET_ID_SLOT), delta);
            put32(c, vt.wrapping_add(OBJ_GET_ID_SLOT + 4), fakes::FAKE);
            let id = match seed % 5 {
                0 => r.next_u32(),
                1 => r.next_u32() & 0x7fff_ffff,
                2 => r.next_u32() | 0x8000_0000,
                3 => 0,
                _ => r.next_u32(),
            };
            put32(c, this.wrapping_add(0x14), id);
            let reported = match seed % 5 {
                0 => sx(id),
                1 => sx(id ^ 1),
                2 => id as u64,
                3 => 0,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_SYNC_RET, reported);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- ModifierBlock_FreeUVScroll. -----------------------------------------------------------
    // Branches: field +0x4 null (skip, field stays 0, v0 untouched) and non-null (delete called
    // with the sign-extended owned pointer, field cleared, v0 becomes the delete result); a delete
    // that unwinds leaves the field.

    #[test]
    fn modifier_block_free_uv_scroll_boundary() {
        fakes::boundary(old_free_uv, new_free_uv, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3118);
            let this = F + 0x1_f000;
            fill(c, &mut r, this, 0x10 / 4);
            let owned = if seed % 3 == 0 {
                0
            } else {
                F + 0x2_0000 + (r.next_u32() & 0xff0)
            };
            put32(c, this.wrapping_add(BLOCK_UV_SCROLL), owned);
            put64(c, CFG + CFG_DELETE_RET, full64(&mut r));
            put32(c, CFG + CFG_DELETE_UNWINDS, (seed % 5 == 1) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModifierBlock>(c, &mut r, this);
        });
    }

    // --- ModifierBlock_FreeTexFlip. ------------------------------------------------------------
    // Branches: field +0x8 null (skip) and non-null (delete, clear, v0 from delete); a delete that
    // unwinds leaves the field.

    #[test]
    fn modifier_block_free_tex_flip_boundary() {
        fakes::boundary(old_free_tex, new_free_tex, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3150);
            let this = F + 0x2_1000;
            fill(c, &mut r, this, 0x10 / 4);
            let owned = if seed % 3 == 0 {
                0
            } else {
                F + 0x2_2000 + (r.next_u32() & 0xff0)
            };
            put32(c, this.wrapping_add(BLOCK_TEX_FLIP), owned);
            put64(c, CFG + CFG_DELETE_RET, full64(&mut r));
            put32(c, CFG + CFG_DELETE_UNWINDS, (seed % 5 == 1) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModifierBlock>(c, &mut r, this);
        });
    }

    // --- RailModifier_v02. ---------------------------------------------------------------------
    // Straight-line + alias mutation: the first virtual write-bytes call (+0x8/+0xc) targets the
    // synthetic FAKE; the miss hook swaps the stream's v-table to V02_VT2 and self+0x40 to a new
    // instance after that call, so the second write-pointer call (+0x28/+0x2c) must reload both
    // (stale v-table would target FAKE+0x20). Signed deltas; whole self lane in first call a1.

    #[test]
    fn rail_modifier_v02_boundary() {
        fakes::boundary(old_v02, new_v02, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_c540);
            c.hooks.miss = miss_v02;
            fill(c, &mut r, V02_SELF, 0x60 / 4);
            fill(c, &mut r, V02_STREAM, 0x10 / 4);
            fill(c, &mut r, V02_VT1, 0x40 / 4);
            fill(c, &mut r, V02_VT2, 0x40 / 4);
            put32(c, V02_STREAM, V02_VT1);
            let delta1 = (r.next_u32() as i16 as i32 & !3) as u16;
            let stale_delta = (r.next_u32() as i16 as i32 & !3) as u16;
            let delta2 = (r.next_u32() as i16 as i32 & !3) as u16;
            put16(c, V02_VT1.wrapping_add(STREAM_WRITE_BYTES_SLOT), delta1);
            put32(
                c,
                V02_VT1.wrapping_add(STREAM_WRITE_BYTES_SLOT + 4),
                fakes::FAKE,
            );
            put16(c, V02_VT1.wrapping_add(STREAM_WRITE_PTR_SLOT), stale_delta);
            put32(
                c,
                V02_VT1.wrapping_add(STREAM_WRITE_PTR_SLOT + 4),
                fakes::FAKE + 0x20,
            );
            put16(c, V02_VT2.wrapping_add(STREAM_WRITE_PTR_SLOT), delta2);
            put32(
                c,
                V02_VT2.wrapping_add(STREAM_WRITE_PTR_SLOT + 4),
                fakes::FAKE + 0x10,
            );
            put32(c, V02_SELF.wrapping_add(RAIL_OWNER), r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | V02_SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | V02_STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RailModifier_BuildRailNodes. ----------------------------------------------------------
    // Branches: start node negative (copy rail matrix directly, no concatenation) vs valid
    // index; single node (next == -1) and chains of up to four further nodes; translation row 3
    // scalar scaling by the rail scale; loop and final rail-matrix concatenation order; 3x3
    // transpose and inverse-translation row; allocator call with whole 64-bit parameters and
    // high-word return stored as link pointer and returned in v0. Matrices include edge floats.

    #[test]
    fn rail_modifier_build_rail_nodes_boundary() {
        fakes::boundary(old_build, new_build, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_c0e8);
            let this = F + 0x4_0000;
            let rail = F + 0x4_1000;
            let table = F + 0x4_2000;
            let nodes = F + 0x4_3000;
            let mats = F + 0x4_4000;
            let link_out = F + 0x5_0000;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, rail, 0x100 / 4);
            fill(c, &mut r, table, 0x100 / 4);
            fill(c, &mut r, nodes, 0x400 / 4);
            fill(c, &mut r, mats, 0x400 / 4);
            fill(c, &mut r, link_out, 0x10 / 4);
            let edge = seed % 9 == 8;
            for i in 0..4u32 {
                put_vec(
                    c,
                    rail.wrapping_add(MODEL_MATRIX).wrapping_add(0x10 * i),
                    rand_vec(&mut r, edge),
                );
                put_vec(
                    c,
                    this.wrapping_add(RAIL_XFORM).wrapping_add(0x10 * i),
                    rand_vec(&mut r, false),
                );
            }
            put32(c, this.wrapping_add(RAIL_OWNER), rail);
            put32(c, rail.wrapping_add(MODEL_TABLE), table);
            put32(c, table.wrapping_add(TABLE_LINKS), nodes);
            put32(c, rail.wrapping_add(MODEL_SCALE), r.f32(4.0));
            let len = seed % 5;
            let mut idx = 1 + r.next_u32() % 3;
            let start = idx;
            for k in 0..=len {
                let next = if k == len {
                    u32::MAX
                } else {
                    idx + 1 + r.next_u32() % 2
                };
                let node = nodes.wrapping_add(idx.wrapping_shl(4));
                put32(c, node, next);
                let mat = mats.wrapping_add(0x40 * k);
                put32(c, node.wrapping_add(LINK_MATRIX), mat);
                for i in 0..4u32 {
                    put_vec(c, mat.wrapping_add(0x10 * i), rand_vec(&mut r, edge));
                }
                idx = next;
            }
            let first = if seed % 4 == 0 {
                u32::MAX - (r.next_u32() % 4)
            } else {
                start
            };
            put32(c, this.wrapping_add(RAIL_NODE), first);
            put64(
                c,
                CFG + CFG_ALLOC_RET,
                high_bits(&mut r, seed) | link_out as u64,
            );
            c.g[A0][0] = high_bits(&mut r, seed / 3) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Object_v01. ---------------------------------------------------------------------------
    // Straight-line: v-table 0x490e80 stored at self+0xc, then ModObj_dtor(self, flags) with both
    // incoming whole lanes forwarded; whole dtor v0 returned.

    #[test]
    fn object_v01_boundary() {
        fakes::boundary(old_object, new_object, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1038);
            let this = F + 0x6_1000;
            fill(c, &mut r, this, 0x20 / 4);
            put64(c, CFG + CFG_DTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- IntersectInfo_ResetMatrix. ------------------------------------------------------------
    // Leaf (boundary_mapped with the kernel map): four source quads at 0x004ff1a0 copied over a
    // random matrix at self+0x90 with all loads before stores; v0 returns the source pointer.

    #[test]
    fn intersect_info_reset_matrix_boundary() {
        fakes::boundary_mapped(
            old_intersect,
            new_intersect,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_12c0);
                for k in 0..4u32 {
                    put_vec(
                        c,
                        INTERSECT_IDENTITY.wrapping_add(0x10 * k),
                        [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                    );
                }
                let this = F + 0x6_0000;
                fill(c, &mut r, this, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Particle_v01. ------------------------------------------------------------------------
    // Straight-line: v-table 0x48ee60 stored at self+0xc, then ModObj_dtor(self, flags) with both
    // incoming whole lanes forwarded; whole dtor v0 returned.

    #[test]
    fn particle_v01_boundary() {
        fakes::boundary(old_particle, new_particle, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1d50);
            let this = F + 0x6_2000;
            fill(c, &mut r, this, 0x20 / 4);
            put64(c, CFG + CFG_DTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RestoreNode_dtor. ---------------------------------------------------------------------
    // Straight-line: v-table 0x491680 stored at self+0xc, then WorldObj_dtor(self, flags) with
    // both incoming whole lanes forwarded; whole dtor v0 returned.

    #[test]
    fn restore_node_dtor_boundary() {
        fakes::boundary(old_restore, new_restore, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_0ab8);
            let this = F + 0x6_3000;
            fill(c, &mut r, this, 0x20 / 4);
            put64(c, CFG + CFG_DTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Debounce_v01. -------------------------------------------------------------------------
    // Straight-line: v-table 0x4906f0 stored at self+0xc, then ModObj_dtor(self, flags) with both
    // incoming whole lanes forwarded; whole dtor v0 returned.

    #[test]
    fn debounce_v01_boundary() {
        fakes::boundary(old_debounce, new_debounce, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_14d0);
            let this = F + 0x6_4000;
            fill(c, &mut r, this, 0x20 / 4);
            put64(c, CFG + CFG_DTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SplineModifier_v01. -------------------------------------------------------------------
    // Branches: flags bit 0 clear (v-table 0x4913f8 stored at self, no delete, v0 = v-table) and
    // set (operator delete called with the whole incoming self lane and a1 = 1, v0 = delete's
    // whole result). High junk bits above bit 0 are masked off.

    #[test]
    fn spline_modifier_v01_boundary() {
        fakes::boundary(old_spline, new_spline, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1b18);
            let this = F + 0x6_5000;
            fill(c, &mut r, this, 0x10 / 4);
            put64(c, CFG + CFG_DELETE_RET, full64(&mut r));
            let flags = if seed % 2 == 0 {
                ((r.next_u32() as u64) << 32) | (r.next_u32() & !1) as u64
            } else {
                ((r.next_u32() as u64) << 32) | ((r.next_u32() | 1) as u64)
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

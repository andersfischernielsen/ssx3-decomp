//! `bezierman_2` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-bezierman-2`): the uniform and mixed patch emitters
//! (`PS2BezierMan_EmitPatchType1`, `PS2BezierMan_EmitPatchType2`), the shine pass packet builder
//! (`PS2BezierMan_EmitPatchMatrixPass`) and the empty cache-free stub
//! (`PS2BezierMan_FreeCachesStub`).
//!
//! The Bezier manager, the graphics manager, the draw-state stack, DeferMan (`gm + 0x18f0`) and
//! the patch entries stay in guest RAM where the remaining register-level code reads them, through
//! the named offsets below. The two emitters call the scratchpad upload (`SprStream_Upload`), the
//! bounds test (`PS2BezierMan_TestPatchBounds`), the shine pass (`PS2BezierMan_EmitPatchMatrixPass`,
//! still called by address from these bodies so the call logs match) and the projector passes
//! (`PS2BezierMan_EmitPatchProjectorPasses`) through `gcall`; the three calls in the first two
//! bodies leave their whole register arguments (including `t0`..`t2`) as the old bodies did.
//!
//! The draw-state copies, the ring record copies and the packet stores use the old bodies' byte
//! layout; the 4x4 shine-matrix copy is a plain qword copy that leaves the rows in VU0
//! `VF1`..`VF4` as the old `lqc2`/`sqc2` transfer did. The integer products (`sub * 12`,
//! `idx * stride`, `n * n`, `3 * nn`) are plain wrapping 32-bit arithmetic: no floats are
//! involved.
//!
//! Not reproduced on purpose: cycle charges, stack frames and callee-saved saves, the `LO`/`HI`
//! leftovers of the `mult` instructions, the scratch GPRs and the stale argument registers the
//! old bodies leave for callees that do not read them, the packet pointers' upper halves and the
//! `v0` leftovers of these void functions.

/// `SprStream_Upload(obj, 0x1b0, 2)` (0x38f708): uploads the patch record to the scratchpad and
/// answers its pointer.
const SPR_STREAM_UPLOAD: u32 = 0x0038_f708;
/// `PS2BezierMan_TestPatchBounds(self, patchCopy)` (0x38ca08).
const TEST_PATCH_BOUNDS: u32 = 0x0038_ca08;
/// `PS2BezierMan_EmitPatchMatrixPass(self, cacheEntry, patchCopy, kind, progs, patch, handle)`
/// (0x38d168).
const EMIT_PATCH_MATRIX_PASS: u32 = 0x0038_d168;
/// `PS2BezierMan_EmitPatchProjectorPasses(self, kind, tbl, patch, mask, handle)` (0x38d448).
const EMIT_PATCH_PROJECTOR_PASSES: u32 = 0x0038_d448;
use crate::abi::ret;
use crate::call::Unwound;
use crate::call::gcall;
use crate::ps2f::{Vec4, vu0_scratch};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;
/// `gp + 0x2a90`: `cGraphicsMan_TheGraphicsMan`.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `gp + 0x13e8` / `+ 0x13ec`: `m_DisablePatchReflection` / `m_DisablePatchShadow`.
const GP_DISABLE_PATCH_REFLECTION: u32 = 0x13e8;
const GP_DISABLE_PATCH_SHADOW: u32 = 0x13ec;
/// The uniform-LOD program table (`str_at_HP[]`, a pointer per LOD list).
const STR_AT_HP: u32 = 0x0044_b9d0;
/// The mixed-LOD program table.
const MIXED_PATCH_PROGRAM_TABLE: u32 = 0x0050_4960;

/// `cPS2BezierMan` fields.
const MAN_BASE28: u32 = 0x28;
const MAN_CACHE_BASE_30: u32 = 0x30;
const MAN_VEC_DATA_4X4: u32 = 0x1c4;
const MAN_VEC_DATA_6X6: u32 = 0x1c8;
const MAN_VEC_DATA_8X8: u32 = 0x1cc;
const MAN_SHINE_MATRIX: u32 = 0x360;
const MAN_BASE44C: u32 = 0x44c;
const MAN_VIF_POS_8X8: u32 = 0x454;
const MAN_DEFER_COUNT: u32 = 0x5364;
const MAN_DEFER_LIST: u32 = 0x5368;

/// A deferred patch entry (`+0` textures, `+4` kind, `+8` VIF cache address, `+0xc` patch entry).
const DEFER_TEX0: u32 = 0;
const DEFER_TEX1: u32 = 2;
const DEFER_KIND: u32 = 4;
const DEFER_ADDR: u32 = 8;
const DEFER_PATCH: u32 = 0xc;
const DEFER_SIZE: u32 = 0x10;
/// `sBezierCacheRecord` stride in the cache arrays and the vector index inside a record.
const CACHE_RECORD_SIZE: u32 = 12;
const CACHE_ENTRY_IDX: u32 = 8;
/// A patch program table entry is `{ int addr; int size; }`.
const PROG_STRIDE: u32 = 8;
/// The uniform body's packet program word sits at `tbl + extra * 8 + 0x10`.
const PROG_UNIFORM_OFFSET: u32 = 0x10;
/// The shine pass reads `progs[extra + 8].addr` (`+ 0x40`).
const PROG_MATRIX_OFFSET: u32 = 0x40;
/// The mixed body reads `mixedTable[extra + 2].addr`.
const PROG_MIXED_BASE_INDEX: u32 = 2;

/// A patch entry (`{ void* obj; int extra; }`) and the patch record's fields.
const PATCH_OBJ: u32 = 0;
const PATCH_EXTRA: u32 = 4;
const PATCH_FLAGS: u32 = 0xc;
const PATCH_TEX0: u32 = 0x1a0;
const PATCH_TEX1: u32 = 0x1a2;
const PATCH_SPEC_TEX: u32 = 0x1a4;

/// `cGraphicsMan` fields.
const GM_TOP_STATE: u32 = 0xe84;
const GM_SPEC_TEX_ID: u32 = 0x10a8;
const GM_RING: u32 = 0x18f0;

/// A `RenderState` (0x14 bytes): `w0`/`w1`/`w2` words and the two texture ids.
const RS_W0: u32 = 0;
const RS_W1: u32 = 4;
const RS_W2: u32 = 8;
const RS_TEX: u32 = 0x10;
const RS_SIZE: u32 = 0x14;

/// DeferMan: the record count, the record array at `+0x80` (0x80-byte entries, at most 2600), the
/// current matrix index and scissor index words.
const RING_COUNT: u32 = 0;
const RING_ENTRIES: u32 = 0x80;
const RING_ENTRY_STRIDE: u32 = 0x80;
const RING_CAPACITY: i32 = 2600;
const RING_MATRIX_INDEX: u32 = 0x69cc0;
const RING_SCISSOR_INDEX: u32 = 0x69cc4;
const RING_ENTRY_BUF: u32 = 0x14;
const RING_ENTRY_NEXT: u32 = 0x18;
const RING_ENTRY_KEY: u32 = 0x1c;
const RING_ENTRY_FLAG: u32 = 0x1e;

/// The packet buffer is addressed through the uncached accelerated alias; a handle word carries
/// the low 28 bits of the next write position and is advanced by 0x10 after each record.
const UNCACHED_ACCEL: u32 = 0x3000_0000;
const HANDLE_MASK: u32 = 0x0fff_ffff;
const HANDLE_ADVANCE: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd16u(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

#[inline]
fn wr64(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

/// Copy a 0x14-byte `RenderState` (the old bodies' `ldl`/`ldr` pairs and word load, all read
/// before the stores).
fn copy_state(c: &mut Cpu, dst: u32, src: u32) {
    let mut bytes = [0u8; RS_SIZE as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), *b);
    }
}

/// Copy the 4x4 matrix at `src` to `dst` (four qwords, all read before the stores, as the old
/// body's `lqc2`/`sqc2` pairs did). The old body moved the rows through VU0 `VF1`..`VF4`; they
/// are left there (all lanes) as its residue.
fn copy_matrix(c: &mut Cpu, dst: u32, src: u32) {
    let rows: [u128; 4] = std::array::from_fn(|i| c.bus.read128(src.wrapping_add(i as u32 * 0x10)));
    for (i, row) in rows.iter().enumerate() {
        c.bus.write128(dst.wrapping_add(i as u32 * 0x10), *row);
    }
    for (i, row) in rows.iter().enumerate() {
        vu0_scratch::set_vf(c, i + 1, 0b1111, Vec4::from_bits(*row));
    }
}

/// Queue one draw record in DeferMan when the ring still has room: patch the scissor index into
/// the current state's `w2`, increment the count, copy the state into the entry and fill the
/// packet bounds, matrix index and continuation flag.
fn queue_draw_record(c: &mut Cpu, gm: u32, buf: u32, next: u32, flag: u16) {
    let ring = rd32(c, gm.wrapping_add(GM_RING));
    let count = rd32(c, ring.wrapping_add(RING_COUNT)) as i32;
    let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    if count < RING_CAPACITY {
        let layer = rd32(c, ring.wrapping_add(RING_SCISSOR_INDEX)) & 0x1f;
        let w2 = (rd32(c, top.wrapping_add(RS_W2)) & !0x1f) | layer;
        wr32(c, top.wrapping_add(RS_W2), w2);
        let key = rd32(c, ring.wrapping_add(RING_MATRIX_INDEX));
        let entry = (ring.wrapping_add(RING_ENTRIES) | UNCACHED_ACCEL)
            .wrapping_add((count as u32).wrapping_mul(RING_ENTRY_STRIDE));
        wr32(
            c,
            ring.wrapping_add(RING_COUNT),
            (count as u32).wrapping_add(1),
        );
        let state_tex = rd32(c, top.wrapping_add(RS_TEX));
        copy_state(c, entry, top);
        wr32(c, entry.wrapping_add(RING_ENTRY_BUF), buf);
        wr32(c, entry.wrapping_add(RING_ENTRY_NEXT), next);
        wr32(c, entry.wrapping_add(RS_TEX), state_tex);
        wr16(c, entry.wrapping_add(RING_ENTRY_KEY), key as u16);
        wr16(c, entry.wrapping_add(RING_ENTRY_FLAG), flag);
    }
}

// --- PS2BezierMan_EmitPatchType1. ---------------------------------------------------------------

/// `void PS2BezierMan_EmitPatchType1(PS2BezierMan* self, int kind, int sub, Patch* patch,
/// uint* handle)` (0x38ca70, `cPS2BezierMan_emitUniformPatch`): uploads the patch record to the
/// scratchpad, decides the reflection/shadow passes from its flags and the render toggles, sets
/// the current state's mode bits and either writes the patch packet and queues it in DeferMan
/// (with the shine and projector passes) or appends the patch to the manager's defer list.
pub fn ps2_bezier_man_emit_patch_type1(
    c: &mut Cpu,
    self_: u32,
    kind: u32,
    sub: u32,
    patch: u32,
    handle: u32,
) -> R<()> {
    let kind_off = kind.wrapping_shl(2);
    let cache_entry = rd32(c, self_.wrapping_add(kind_off).wrapping_add(MAN_BASE28))
        .wrapping_add(sub.wrapping_mul(CACHE_RECORD_SIZE));
    let obj = rd32(c, patch.wrapping_add(PATCH_OBJ));
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let patch_copy = gcall(c, SPR_STREAM_UPLOAD, [obj, 0x1b0, 2])?;
    let base44c = rd32(c, self_.wrapping_add(kind_off).wrapping_add(MAN_BASE44C));
    let addr = base44c.wrapping_add(sub.wrapping_shl(8));
    let gm = rd32(c, GP_BASE.wrapping_add(GP_GRAPHICS_MAN));
    let flags = rd32(c, patch_copy.wrapping_add(PATCH_FLAGS));
    let n = kind.wrapping_shl(1).wrapping_add(4);
    let mut do_a = flags & 0x0060_0000 != 0 && n != 0;
    let mut draw = false;
    if do_a {
        if rd32(c, GP_BASE.wrapping_add(GP_DISABLE_PATCH_REFLECTION)) == 0 {
            draw = true;
        } else {
            do_a = false;
        }
    }
    let res = if kind == 2 {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, TEST_PATCH_BOUNDS, [self_, patch_copy])?
    } else {
        0
    };
    let mut do_b = res != 0;
    if do_b {
        if rd32(c, GP_BASE.wrapping_add(GP_DISABLE_PATCH_SHADOW)) == 0 {
            draw = true;
        } else {
            do_b = false;
        }
    }
    let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    let mode = flags & 0x0018_0000;
    let w0 = rd32(c, top.wrapping_add(RS_W0));
    let w0 = match mode {
        0x0008_0000 => {
            draw = true;
            (w0 & !0xc) | 8
        }
        0x0010_0000 => {
            draw = true;
            (w0 & !0xc) | 4
        }
        0x0018_0000 => {
            draw = true;
            w0 | 0xc
        }
        _ => w0 & !0xc,
    };
    wr32(c, top.wrapping_add(RS_W0), w0);
    let tbl: u32;
    if draw {
        let tex0 = rd16u(c, patch_copy.wrapping_add(PATCH_TEX0));
        let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
        wr16(c, top.wrapping_add(RS_TEX), tex0);
        let tex1 = rd16u(c, patch_copy.wrapping_add(PATCH_TEX1));
        let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
        wr16(c, top.wrapping_add(RS_TEX + 2), tex1);
        tbl = rd32(c, STR_AT_HP.wrapping_add(kind_off));
        let extra = rd32(c, patch.wrapping_add(PATCH_EXTRA));
        let prog = rd32(
            c,
            tbl.wrapping_add(extra.wrapping_mul(PROG_STRIDE))
                .wrapping_add(PROG_UNIFORM_OFFSET),
        ) | 0x1400_0000;
        let buf = rd32(c, handle);
        let p = buf | UNCACHED_ACCEL;
        wr64(c, p, ((addr as u64) << 32) | 0x5000_0000);
        wr64(c, p.wrapping_add(0x10), 0x1000_0001);
        wr64(c, p.wrapping_add(0x8), 0);
        wr64(c, p.wrapping_add(0x18), 0);
        wr64(c, p.wrapping_add(0x20), 0);
        wr64(c, p.wrapping_add(0x28), (prog as u64) << 32);
        let next = p.wrapping_add(0x30) & HANDLE_MASK;
        wr32(c, handle, next);
        queue_draw_record(c, gm, buf, next, 0);
        let h = rd32(c, handle);
        wr32(c, handle, h.wrapping_add(HANDLE_ADVANCE));
        if do_a {
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            gcall(
                c,
                EMIT_PATCH_MATRIX_PASS,
                [self_, cache_entry, patch_copy, kind, tbl, patch, handle],
            )?;
        }
        if do_b {
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            gcall(
                c,
                EMIT_PATCH_PROJECTOR_PASSES,
                [self_, kind, tbl, patch, res, handle],
            )?;
        }
    } else {
        let count = rd32(c, self_.wrapping_add(MAN_DEFER_COUNT));
        let entry = self_
            .wrapping_add(count.wrapping_mul(DEFER_SIZE))
            .wrapping_add(MAN_DEFER_LIST);
        let tex0 = rd16u(c, patch_copy.wrapping_add(PATCH_TEX0));
        wr16(c, entry.wrapping_add(DEFER_TEX0), tex0);
        let tex1 = rd16u(c, patch_copy.wrapping_add(PATCH_TEX1));
        wr16(c, entry.wrapping_add(DEFER_TEX1), tex1);
        wr32(c, entry.wrapping_add(DEFER_KIND), kind);
        wr32(c, entry.wrapping_add(DEFER_ADDR), addr);
        wr32(c, entry.wrapping_add(DEFER_PATCH), patch);
        wr32(
            c,
            self_.wrapping_add(MAN_DEFER_COUNT),
            count.wrapping_add(1),
        );
    }
    Ok(())
}

// --- PS2BezierMan_EmitPatchType2. ---------------------------------------------------------------

/// `void PS2BezierMan_EmitPatchType2(PS2BezierMan* self, int sub, Patch* patch, int* ext,
/// uint* handle)` (0x38ce20, `cPS2BezierMan_emitMixedPatch`): uploads the patch record to the
/// scratchpad, writes the optional edge-LOD tag and the mixed patch packet (with the mixed
/// program table), queues the record in DeferMan and runs the shine and projector passes.
pub fn ps2_bezier_man_emit_patch_type2(
    c: &mut Cpu,
    self_: u32,
    sub: u32,
    patch: u32,
    ext: u32,
    handle: u32,
) -> R<()> {
    let base = rd32(c, self_.wrapping_add(MAN_CACHE_BASE_30))
        .wrapping_add(sub.wrapping_mul(CACHE_RECORD_SIZE));
    let obj = rd32(c, patch.wrapping_add(PATCH_OBJ));
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let patch_copy = gcall(c, SPR_STREAM_UPLOAD, [obj, 0x1b0, 2])?;
    let gm = rd32(c, GP_BASE.wrapping_add(GP_GRAPHICS_MAN));
    let addr = rd32(c, self_.wrapping_add(MAN_VIF_POS_8X8)).wrapping_add(sub.wrapping_shl(8));
    let flags = rd32(c, patch_copy.wrapping_add(PATCH_FLAGS));
    let mut do_a = flags & 0x0060_0000 != 0;
    if do_a && rd32(c, GP_BASE.wrapping_add(GP_DISABLE_PATCH_REFLECTION)) != 0 {
        do_a = false;
    }
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let res = gcall(c, TEST_PATCH_BOUNDS, [self_, patch_copy])?;
    let mut do_b = res != 0;
    let tex0 = rd16u(c, patch_copy.wrapping_add(PATCH_TEX0));
    let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    if rd32(c, GP_BASE.wrapping_add(GP_DISABLE_PATCH_SHADOW)) != 0 {
        do_b = false;
    }
    wr16(c, top.wrapping_add(RS_TEX), tex0);
    let tex1 = rd16u(c, patch_copy.wrapping_add(PATCH_TEX1));
    let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    wr16(c, top.wrapping_add(RS_TEX + 2), tex1);
    let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    let mode = flags & 0x0018_0000;
    let w0 = rd32(c, top.wrapping_add(RS_W0));
    let w0 = match mode {
        0x0008_0000 => (w0 & !0xc) | 8,
        0x0010_0000 => (w0 & !0xc) | 4,
        0x0018_0000 => w0 | 0xc,
        _ => w0 & !0xc,
    };
    wr32(c, top.wrapping_add(RS_W0), w0);
    let buf = rd32(c, handle);
    let mut p = buf | UNCACHED_ACCEL;
    if ext != 0 {
        let edge = rd32(c, ext);
        wr64(c, p, 0x1000_0002);
        wr64(c, p.wrapping_add(0x8), 0);
        wr64(c, p.wrapping_add(0x10), ((edge as u64) << 32) | 0x6e01_80d0);
        wr64(c, p.wrapping_add(0x18), 0);
        wr64(c, p.wrapping_add(0x20), 0);
        wr64(c, p.wrapping_add(0x28), 0x6c10_80c0u64 << 32);
        let patch_obj = rd32(c, patch.wrapping_add(PATCH_OBJ));
        wr64(
            c,
            p.wrapping_add(0x30),
            ((patch_obj.wrapping_add(0x40) as u64) << 32) | 0x3000_0010,
        );
        wr64(c, p.wrapping_add(0x38), 0);
        p = p.wrapping_add(0x40);
    }
    let tbl = MIXED_PATCH_PROGRAM_TABLE;
    let extra = rd32(c, patch.wrapping_add(PATCH_EXTRA));
    let prog = rd32(
        c,
        tbl.wrapping_add(
            extra
                .wrapping_add(PROG_MIXED_BASE_INDEX)
                .wrapping_mul(PROG_STRIDE),
        ),
    ) | 0x1400_0000;
    wr64(c, p, ((addr as u64) << 32) | 0x5000_0000);
    wr64(c, p.wrapping_add(0x8), 0);
    wr64(c, p.wrapping_add(0x10), 0x1000_0001);
    wr64(c, p.wrapping_add(0x18), 0);
    wr64(c, p.wrapping_add(0x20), 0);
    wr64(c, p.wrapping_add(0x28), (prog as u64) << 32);
    let next = p.wrapping_add(0x30) & HANDLE_MASK;
    wr32(c, handle, next);
    queue_draw_record(c, gm, buf, next, 0);
    let h = rd32(c, handle);
    wr32(c, handle, h.wrapping_add(HANDLE_ADVANCE));
    if do_a {
        call_ps2_bezier_man_emit_patch_matrix_pass(
            c, self_, base, patch_copy, 2, tbl, patch, handle,
        )?;
    }
    if do_b {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(
            c,
            EMIT_PATCH_PROJECTOR_PASSES,
            [self_, 2, tbl, patch, res, handle],
        )?;
    }
    Ok(())
}

// --- PS2BezierMan_EmitPatchMatrixPass. ---------------------------------------------------------

/// `void PS2BezierMan_EmitPatchMatrixPass(void* self, void* cacheEntry, Patch* obj, int kind,
/// void* progs, Patch* prog, uint* handle)` (0x38d168, `cPS2BezierMan_addShinePass`): pushes a copy
/// of the current draw state, picks the vector data address from the manager's tables by kind,
/// sets texture 0 to none and texture 1 from the record's specular texture (or the graphics
/// manager's fallback), sets the state's mode bits, writes the vector unpack / shine matrix /
/// program-call packet, queues the record with flag 1 and pops the state again. A leaf: no guest
/// calls.
pub fn ps2_bezier_man_emit_patch_matrix_pass(
    c: &mut Cpu,
    self_: u32,
    cache_entry: u32,
    obj: u32,
    kind: u32,
    progs: u32,
    prog: u32,
    handle: u32,
) {
    let gm = rd32(c, GP_BASE.wrapping_add(GP_GRAPHICS_MAN));
    let old_top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    copy_state(c, old_top.wrapping_add(RS_SIZE), old_top);
    let new_top = rd32(c, gm.wrapping_add(GM_TOP_STATE)).wrapping_add(RS_SIZE);
    wr32(c, gm.wrapping_add(GM_TOP_STATE), new_top);
    let idx = rd32(c, cache_entry.wrapping_add(CACHE_ENTRY_IDX));
    let vec_data = match kind {
        0 => rd32(c, self_.wrapping_add(MAN_VEC_DATA_4X4)).wrapping_add(idx.wrapping_mul(0xc0)),
        1 => rd32(c, self_.wrapping_add(MAN_VEC_DATA_6X6)).wrapping_add(idx.wrapping_mul(432)),
        2 => rd32(c, self_.wrapping_add(MAN_VEC_DATA_8X8)).wrapping_add(idx.wrapping_mul(0x300)),
        _ => 0,
    };
    let top = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    wr16(c, top.wrapping_add(RS_TEX), 0xffff);
    let spec = c.lh(obj.wrapping_add(PATCH_SPEC_TEX)) as i16 as i32;
    let tex = if spec < 0 {
        rd32(c, gm.wrapping_add(GM_SPEC_TEX_ID))
    } else {
        spec as u32
    };
    wr16(c, top.wrapping_add(RS_TEX + 2), tex as u16);
    let w0 = rd32(c, top.wrapping_add(RS_W0)) | 0x30;
    wr32(c, top.wrapping_add(RS_W0), w0);
    let flags = rd32(c, obj.wrapping_add(PATCH_FLAGS));
    let w1 = if flags & 0x0040_0000 != 0 {
        (rd32(c, top.wrapping_add(RS_W1)) & !0xf80) | 0x880
    } else {
        (rd32(c, top.wrapping_add(RS_W1)) & !0xf80) | 0x100
    };
    wr32(c, top.wrapping_add(RS_W1), w1);
    let n = kind.wrapping_shl(1).wrapping_add(4);
    let nn = n.wrapping_mul(n);
    let buf = rd32(c, handle);
    let p = buf | UNCACHED_ACCEL;
    let chunk = (((nn.wrapping_mul(3) as i32) >> 2) as u32) | UNCACHED_ACCEL;
    let chunk_hi = if chunk & 0x8000_0000 != 0 {
        u32::MAX
    } else {
        vec_data
    };
    wr64(c, p, 0x1000_0001);
    wr64(c, p.wrapping_add(0x8), 0);
    wr64(c, p.wrapping_add(0x10), 0x4040_4040_2000_0000);
    wr64(
        c,
        p.wrapping_add(0x18),
        ((nn.wrapping_shl(16) | 0x7800_8040) as u64) << 32,
    );
    wr64(
        c,
        p.wrapping_add(0x20),
        ((chunk_hi as u64) << 32) | chunk as u64,
    );
    wr64(c, p.wrapping_add(0x28), 0);
    wr64(c, p.wrapping_add(0x30), 0x1000_0006);
    wr64(c, p.wrapping_add(0x38), 0);
    wr64(c, p.wrapping_add(0x40), 0x2000_0000);
    wr64(c, p.wrapping_add(0x48), 0x6c04_8080u64 << 32);
    copy_matrix(
        c,
        p.wrapping_add(0x50),
        self_.wrapping_add(MAN_SHINE_MATRIX),
    );
    let extra = rd32(c, prog.wrapping_add(PATCH_EXTRA));
    let prog_addr = rd32(
        c,
        progs
            .wrapping_add(extra.wrapping_mul(PROG_STRIDE))
            .wrapping_add(PROG_MATRIX_OFFSET),
    ) | 0x1400_0000;
    wr64(c, p.wrapping_add(0x90), 0);
    wr64(c, p.wrapping_add(0x98), (prog_addr as u64) << 32);
    let next = p.wrapping_add(0xa0) & HANDLE_MASK;
    wr32(c, handle, next);
    queue_draw_record(c, gm, buf, next, 1);
    let h = rd32(c, handle);
    wr32(c, handle, h.wrapping_add(HANDLE_ADVANCE));
    let top_after = rd32(c, gm.wrapping_add(GM_TOP_STATE));
    wr32(
        c,
        gm.wrapping_add(GM_TOP_STATE),
        top_after.wrapping_sub(RS_SIZE),
    );
}

// --- PS2BezierMan_FreeCachesStub. ---------------------------------------------------------------

/// `void PS2BezierMan_FreeCachesStub(void)` (0x38d660, `func_0038D660__FPv`): the empty stub
/// `cPS2BezierMan_Purge` calls first; it only returns.
pub fn ps2_bezier_man_free_caches_stub(_c: &mut Cpu) {}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2_bezier_man_emit_patch_type1(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_emit_patch_type1)
}

fn e_ps2_bezier_man_emit_patch_type1(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_emit_patch_type1(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_emit_patch_type2(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_emit_patch_type2)
}

fn e_ps2_bezier_man_emit_patch_type2(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_emit_patch_type2(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_emit_patch_matrix_pass(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_emit_patch_matrix_pass)
}

fn e_ps2_bezier_man_emit_patch_matrix_pass(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_emit_patch_matrix_pass(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
    );
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_free_caches_stub(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_free_caches_stub)
}

fn e_ps2_bezier_man_free_caches_stub(c: &mut Cpu, _: &Args) -> Done {
    ps2_bezier_man_free_caches_stub(c);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// PS2BezierMan_EmitPatchMatrixPass called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_bezier_man_emit_patch_matrix_pass(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038d168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_bezier_man_emit_patch_matrix_pass)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        ps2_bezier_man_emit_patch_matrix_pass(c, x0, x1, x2, x3, x4, x5, x6);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_ca70,
        a_ps2_bezier_man_emit_patch_type1,
        "PS2BezierMan_EmitPatchType1",
    ),
    (
        0x0038_ce20,
        a_ps2_bezier_man_emit_patch_type2,
        "PS2BezierMan_EmitPatchType2",
    ),
    (
        0x0038_d168,
        a_ps2_bezier_man_emit_patch_matrix_pass,
        "PS2BezierMan_EmitPatchMatrixPass",
    ),
    (
        0x0038_d660,
        a_ps2_bezier_man_free_caches_stub,
        "PS2BezierMan_FreeCachesStub",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 240;
    /// This module's fake gate word and its magic.
    const GATE: u32 = DATA + 0x3710;
    const MAGIC: u32 = 0x5e25_0002;
    /// This module's private fixture block, inside `DATA+0x74_0000..DATA+0x78_0000`.
    const BASE: u32 = DATA + 0x74_0000;
    const RING: u32 = BASE;
    const GM: u32 = BASE + 0x2000;
    const TOP: u32 = BASE + 0x4000;
    const SELF: u32 = BASE + 0x6000;
    const PATCH: u32 = BASE + 0x10_000;
    const COPY: u32 = BASE + 0x10_100;
    const CACHE_ENTRY: u32 = BASE + 0x10_300;
    const OBJ: u32 = BASE + 0x10_800;
    const HANDLE: u32 = BASE + 0x10_400;
    const PROGS: u32 = BASE + 0x11_000;
    const TABLE: u32 = BASE + 0x12_000;
    const EXT: u32 = BASE + 0x18_000;
    const PKT: u32 = BASE + 0x20_000;
    const CTRL: u32 = BASE + 0x30_000;
    const CTRL_UPLOAD: u32 = CTRL;
    const CTRL_BOUNDS: u32 = CTRL + 4;
    const CTRL_CALLS: u32 = CTRL + 8;
    const CTRL_UNWIND_AT: u32 = CTRL + 12;
    const CTRL_UNWIND_PC: u32 = CTRL + 16;
    const JOURNAL: u32 = CTRL + 0x100;
    const UNWIND_PC: u32 = 0xdead_ff00;

    fn args(c: &mut Cpu, a: &[u32]) {
        const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, v) in a.iter().enumerate() {
            c.g[REGS[i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[(r.next_u32() as usize) % of.len()]
    }

    /// Journal the register lanes the faked callee takes (the trace oracle records only a0-a3),
    /// answer with `v`, or unwind to the fixture's address when the call index says so.
    fn finish(c: &mut Cpu, target: u32, v: u32) {
        let n = c.bus.read32(CTRL_CALLS);
        c.bus.write32(CTRL_CALLS, n.wrapping_add(1));
        let regs: &[usize] = match target {
            SPR_STREAM_UPLOAD => &[A0, A1, A2],
            TEST_PATCH_BOUNDS => &[A0, A1],
            EMIT_PATCH_MATRIX_PASS => &[A0, A1, A2, A3, T0, T1, T2],
            _ => &[A0, A1, A2, A3, T0, T1],
        };
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0] as u32;
            c.bus.write32(JOURNAL + 0x40 * (n & 7) + 4 * i as u32, v);
        }
        c.g[V0][0] = sx(v);
        let unwind_at = c.bus.read32(CTRL_UNWIND_AT);
        c.pc = if unwind_at == n {
            c.bus.read32(CTRL_UNWIND_PC)
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $gen:ident $addr:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    finish($c, $addr, v);
                }
            )*
            fn install_fakes() {
                $( hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s12::$slot)), $name); )*
            }
        };
    }

    gated_fakes! {
        fake_upload OVERRIDE_0038F708 f_0038f708__generated SPR_STREAM_UPLOAD
            |c| c.bus.read32(CTRL_UPLOAD);
        fake_bounds OVERRIDE_0038CA08 f_0038ca08__generated TEST_PATCH_BOUNDS
            |c| c.bus.read32(CTRL_BOUNDS);
        fake_matrix OVERRIDE_0038D168 f_0038d168__generated EMIT_PATCH_MATRIX_PASS
            |_c| 0;
        fake_projector OVERRIDE_0038D448 f_0038d448__generated EMIT_PATCH_PROJECTOR_PASSES
            |_c| 0;
    }

    /// Scrambled machine, the fake gate open, the upload answer pointing at `COPY`, the bounds
    /// answer, and one of the four call positions (or none) set to unwind.
    fn setup_common(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CTRL_UPLOAD, COPY);
        c.bus.write32(CTRL_CALLS, 0);
        c.bus.write32(CTRL_UNWIND_PC, UNWIND_PC);
        let unwind_at = match seed % 17 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => u32::MAX,
        };
        c.bus.write32(CTRL_UNWIND_AT, unwind_at);
        r
    }

    /// Shared graphics manager / draw state / ring wiring; the key words sit at DeferMan's real
    /// offsets from the ring header.
    fn world(c: &mut Cpu, r: &mut Rng, self_words: u32) {
        fill(c, r, SELF, self_words);
        fill(c, r, GM, 0x1900 / 4);
        fill(c, r, TOP, RS_SIZE / 4);
        fill(c, r, COPY, 0x200 / 4);
        fill(c, r, PATCH, 4);
        fill(c, r, RING, 0x400 / 4);
        c.bus.write32(RING + RING_MATRIX_INDEX, r.next_u32());
        c.bus.write32(RING + RING_SCISSOR_INDEX, r.next_u32());
        c.bus.write32(GM + GM_TOP_STATE, TOP);
        c.bus.write32(GM + GM_RING, RING);
        c.bus.write32(GP_BASE + GP_GRAPHICS_MAN, GM);
    }

    // Branches reached: kind 0, 1, 2 (with the bounds test answering zero and nonzero, including
    // -1) and 3, plus kind -2 where `n = kind * 2 + 4` is zero (disables the reflection pass);
    // flags bits 0x600000 clear, 0x200000, 0x400000, 0x600000; all four 0x180000 mode cases; both
    // render-disable toggles zero and nonzero; the defer append and the draw path; ring counts
    // 0..3, 2600, 2601, -2^31 and -1 (entries taken and skipped); upload, bounds, matrix and
    // projector calls, each also unwinding (call 0..3) on chosen seeds. No branch is knowingly
    // left out.
    #[test]
    fn ps2_bezier_man_emit_patch_type1_boundary() {
        install_fakes();
        fakes::boundary(a_ps2_bezier_man_emit_patch_type1, SEEDS, &|c, seed| {
            c.pc = 0x0038_ca70;
            let mut r = setup_common(c, seed, 0x3710_0001);
            c.bus
                .write32(CTRL_BOUNDS, pick(&mut r, &[0, 0, 1, 2, 0xffff_ffff]));
            world(c, &mut r, 0x5400 / 4);
            fill(c, &mut r, PROGS, 0x100 / 4);
            fill(c, &mut r, TABLE, 0x400 / 4);
            for k in 0..4u32 {
                c.bus.write32(SELF + MAN_BASE28 + 4 * k, r.next_u32());
                c.bus.write32(SELF + MAN_BASE44C + 4 * k, r.next_u32());
                c.bus.write32(STR_AT_HP + 4 * k, TABLE + 0x100 * k);
            }
            c.bus.write32(SELF + MAN_DEFER_COUNT, r.next_u32() % 4);
            let counts = [0u32, 1, 2, 3, 2600, 2601, 0x8000_0000, 0xffff_ffff];
            c.bus
                .write32(RING, counts[(seed % counts.len() as u32) as usize]);
            c.bus.write32(
                GP_BASE + GP_DISABLE_PATCH_REFLECTION,
                pick(&mut r, &[0, 0, 1, 0xffff_ffff]),
            );
            c.bus.write32(
                GP_BASE + GP_DISABLE_PATCH_SHADOW,
                pick(&mut r, &[0, 0, 1, 0xffff_ffff]),
            );
            let kind: u32 = match seed % 11 {
                0 | 1 | 2 => 2,
                3 => 0xffff_fffe,
                _ => (seed / 2) % 4,
            };
            let sub = r.next_u32() & 7;
            let mode = [0u32, 0x8_0000, 0x10_0000, 0x18_0000][((seed / 7) % 4) as usize];
            let high = [0u32, 0x20_0000, 0x40_0000, 0x60_0000][((seed / 3) % 4) as usize];
            let flags = if kind == 0xffff_fffe {
                (r.next_u32() & !0x0078_0000) | 0x0060_0000
            } else {
                (r.next_u32() & !0x0078_0000) | mode | high
            };
            c.bus.write32(COPY + PATCH_FLAGS, flags);
            c.bus.write32(PATCH + PATCH_OBJ, OBJ);
            c.bus.write32(PATCH + PATCH_EXTRA, r.next_u32() % 8);
            c.bus.write32(HANDLE, PKT + (seed % 16) * 0x10);
            args(c, &[SELF, kind, sub, PATCH]);
            c.g[T0][0] = sx(HANDLE);
        });
    }

    // Branches reached: mode 0x180000 all four cases, flags 0x600000 clear and nonzero, reflection
    // and shadow toggles zero and nonzero, bounds test zero and nonzero (including -1), optional
    // edge-LOD tag present (extract from `EXT`) and absent, ring counts 0..3, 2600, 2601, -2^31
    // and -1, and every call (upload, bounds, matrix, projector) plus unwinding at call 0..3. No
    // branch is knowingly left out.
    #[test]
    fn ps2_bezier_man_emit_patch_type2_boundary() {
        install_fakes();
        fakes::boundary(a_ps2_bezier_man_emit_patch_type2, SEEDS, &|c, seed| {
            c.pc = 0x0038_ce20;
            let mut r = setup_common(c, seed, 0x3710_0002);
            c.bus
                .write32(CTRL_BOUNDS, pick(&mut r, &[0, 0, 1, 2, 0xffff_ffff]));
            world(c, &mut r, 0x600 / 4);
            fill(c, &mut r, PROGS, 0x100 / 4);
            fill(c, &mut r, EXT, 1);
            for extra in 0..8u32 {
                let entry = MIXED_PATCH_PROGRAM_TABLE + (extra + 2) * PROG_STRIDE;
                c.bus.write32(entry, r.next_u32());
            }
            let counts = [0u32, 1, 2, 3, 2600, 2601, 0x8000_0000, 0xffff_ffff];
            c.bus
                .write32(RING, counts[(seed % counts.len() as u32) as usize]);
            c.bus.write32(
                GP_BASE + GP_DISABLE_PATCH_REFLECTION,
                pick(&mut r, &[0, 0, 1, 0xffff_ffff]),
            );
            c.bus.write32(
                GP_BASE + GP_DISABLE_PATCH_SHADOW,
                pick(&mut r, &[0, 0, 1, 0xffff_ffff]),
            );
            let mode = [0u32, 0x8_0000, 0x10_0000, 0x18_0000][((seed / 2) % 4) as usize];
            let high = [0u32, 0x20_0000, 0x40_0000, 0x60_0000][((seed / 3) % 4) as usize];
            let flags = (r.next_u32() & !0x0078_0000) | mode | high;
            c.bus.write32(COPY + PATCH_FLAGS, flags);
            c.bus.write32(PATCH + PATCH_OBJ, OBJ);
            c.bus.write32(PATCH + PATCH_EXTRA, r.next_u32() % 8);
            c.bus.write32(HANDLE, PKT + (seed % 16) * 0x10);
            let sub = r.next_u32() & 7;
            let ext = if seed % 2 == 0 { 0 } else { EXT };
            args(c, &[SELF, sub, PATCH, ext]);
            c.g[T0][0] = sx(HANDLE);
        });
    }

    // Branches reached: kind 0, 1, 2 and the default cases 3, -1, 5; positive and negative
    // record texture id (the graphics manager's fallback); flags bit 0x400000 set and clear (both
    // bit-group words); ring counts 0, 1, 2, 2599, 2600, 2601, -1 and -2^31. No guest calls.
    #[test]
    fn ps2_bezier_man_emit_patch_matrix_pass_boundary() {
        fakes::boundary_mapped(
            a_ps2_bezier_man_emit_patch_matrix_pass,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0038_d168;
                let mut r = fakes::machine(c, seed, 0x3710_0003, 0);
                world(c, &mut r, 0x5400 / 4);
                fill(c, &mut r, CACHE_ENTRY, 1);
                fill(c, &mut r, PROGS, 0x100 / 4);
                c.bus.write32(GM + GM_SPEC_TEX_ID, r.next_u32() & 0x7fff);
                for off in [MAN_VEC_DATA_4X4, MAN_VEC_DATA_6X6, MAN_VEC_DATA_8X8] {
                    c.bus.write32(SELF + off, BASE + 0x33_000);
                }
                c.bus
                    .write32(CACHE_ENTRY + CACHE_ENTRY_IDX, (seed % 8) as u32);
                let tex: u16 = if seed % 4 == 0 {
                    [0x8000u16, 0xffff, 0xfffe][((seed / 4) as usize) % 3]
                } else {
                    (r.next_u32() & 0x7fff) as u16
                };
                c.bus.write16(COPY + PATCH_SPEC_TEX, tex);
                let flags =
                    (r.next_u32() & !0x0040_0000) | if (seed / 3) % 2 == 0 { 0x40_0000 } else { 0 };
                c.bus.write32(COPY + PATCH_FLAGS, flags);
                c.bus.write32(PATCH + PATCH_EXTRA, r.next_u32() % 8);
                c.bus.write32(HANDLE, PKT + (seed % 16) * 0x10);
                let counts = [0u32, 1, 2, 2599, 2600, 2601, 0xffff_ffff, 0x8000_0000];
                c.bus
                    .write32(RING, counts[(seed % counts.len() as u32) as usize]);
                let kind = [0u32, 1, 2, 3, 0xffff_ffff, 5][((seed / 8) % 6) as usize];
                args(c, &[SELF, CACHE_ENTRY, COPY, kind, PROGS, PATCH, HANDLE]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The stub only returns to `ra`; no branch beyond its return.
    #[test]
    fn ps2_bezier_man_free_caches_stub_boundary() {
        fakes::boundary_mapped(
            a_ps2_bezier_man_free_caches_stub,
            40,
            &|c, seed| {
                c.pc = 0x0038_d660;
                let _ = fakes::machine(c, seed, 0x3710_0004, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

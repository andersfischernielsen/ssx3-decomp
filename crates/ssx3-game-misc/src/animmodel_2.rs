//! `animmodel_2` (misc), native (cluster n32, list `list-n32-misc-animmodel-2`):
//! `RiderModel_Setup` (0x0030dbd0, DevvyDont: `cAnimModel_compile`), the rider model
//! post-load compile.
//!
//! The model, its parts array, the per-part bone tables and the shared graphics object stay in
//! guest RAM at their real layouts (named offsets below). Every call into code that is still
//! register-level goes through `gcall` by address with whole 64-bit lanes (the graphics manager's
//! two vtable slots are read as gcc 2.9x `{ short delta; short; u32 fn }` entries and the adjusted
//! `this` is passed). The stack scratch the old frame handed to callees (the name word at
//! `sp+0`, the `0x3000`-byte blended-matrix buffer at `sp+0x10`, and the count word at
//! `sp+0x30f0`) is a scratch frame below `sp` of the old `0x31c0` bytes; other matrices and
//! counters are Rust values.
//!
//! Floats: the VU0 macro code (quaternion -> matrix, local * parent, the inverse-affine
//! normalisation) goes through [`VuF32`] in the old instruction order (including the broadcast
//! operand order and the intermediate `ACC` writes); only bit moves and the PS2 helpers' results
//! reach guest memory. `.data` template matrices at `0x4ff1a0` and `0x4ff230` are read from RAM
//! as the old body does.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixture never
//! makes an event due), VU0/FPU register leftovers, stale argument registers for callees that
//! ignore them, and the old dead decrement loops after the local-pos/local-rot allocations (no
//! observable effect). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{gcall, Unwound};
use crate::ps2f::VuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_animation::animmodel::BoneChannelIndex;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_FREE: u32 = 0x0031_7e98;
const QSORT: u32 = 0x0041_8ef8;
const MEM_SET: u32 = 0x003e_6448;
const MEM_COPY: u32 = 0x003e_6574;
const SET_SHAPE_BANKS: u32 = 0x0036_9890;
const GET_TEXTURE_BY_NAME: u32 = 0x0036_96c8;
const FREE_BLENDED_MATRIX_HISTORY: u32 = 0x0036_98a0;
const SHPS_GET_ENTRY_NAME: u32 = 0x003b_3d00;
const RIDER_MODEL_COMPARE_INT: u32 = 0x0030_db90;

// --- Guest data, templates and named offsets. --------------------------------------------------

/// `gp + 0x2a90`: the current graphics manager pointer.
const GP_GFX: u32 = 0x2a90;
/// `PS2GraphicsMan`: vptr at `+0x10d8`, texture-ref table at `+0x280`, ref count at `+0xe80`.
const GFX_VTABLE: u32 = 0x10d8;
const GFX_TEXTURE_REFS: u32 = 0x280;
const GFX_NUM_TEXTURE_REFS: u32 = 0xe80;
/// Graphics-manager vtable slots 109 (`ResolveCharModel`) and 110 (`InitCharModelPart`).
const VT_RESOLVE_CHAR_MODEL: u32 = 0x368;
const VT_INIT_CHAR_MODEL_PART: u32 = 0x370;

/// Constant quads the setup copies: identity matrices and the identity bones.
const MATRIX_SRC: u32 = 0x004f_f1a0;
const BONE_SRC: u32 = 0x004f_f230;

/// Allocator tags (EA's names).
const TAG_MODEL_REFS: u32 = 0x0048_9c70;
const TAG_PART_BONE_OFFSET: u32 = 0x0048_9c90;
const TAG_PART_MODEL_OFFSET: u32 = 0x0048_9ca0;
const TAG_SKEL_MATRICES: u32 = 0x0048_9cb0;
const TAG_SKEL_POSES: u32 = 0x0048_9cc0;
const TAG_BONE_OFFSET: u32 = 0x0048_9cd0;
const TAG_BONE_QUATERNION: u32 = 0x0048_9ce0;
const TAG_BONE_CHANNEL_OFFSET: u32 = 0x0048_9cf0;
const TAG_MORPH_CHANNELS: u32 = 0x0048_9d08;
const TAG_BLENDED_MATRIX_TABLE: u32 = 0x0048_9d18;
const TAG_INV_DEFAULT_MATS: u32 = 0x0048_9d30;
const TAG_TEXTURE_REFS: u32 = 0x0048_9d40;
const ALLOC_FLAGS_BLENDED: u32 = 0x2000_0000;
const ALLOC_FLAGS_PART_BONE_OFFSET: u32 = 0x100;

/// `cAnimModel` fields.
const MODEL_MAX_PARTS: u32 = 0x00;
const MODEL_NUM_LOD_REFS: u32 = 0x04;
const MODEL_NUM_PARTS: u32 = 0x08;
const MODEL_PARTS: u32 = 0x0c;
const MODEL_NUM_BONES: u32 = 0x10;
const MODEL_MAX_PART_INDEX: u32 = 0x14;
const MODEL_ALLOW_VARIANCE: u32 = 0x18;
const MODEL_PART_INDEX: u32 = 0x1c;
const MODEL_BONE_CHANNEL_INDEX: u32 = 0x20;
const MODEL_LOCAL_POS: u32 = 0x24;
const MODEL_LOCAL_ROT: u32 = 0x28;
const MODEL_BONES: u32 = 0x2c;
const MODEL_SKEL_MATRICES: u32 = 0x30;
const MODEL_SKEL_MATRICES_SCALED: u32 = 0x34;
const MODEL_INV_DEFAULT: u32 = 0x38;
const MODEL_MORPH_CHANNELS: u32 = 0x3c;
const MODEL_LOD_INFO: u32 = 0x40;
const MODEL_NUM_TEXTURE_FILES: u32 = 0x60;
const MODEL_TEXTURE_FILES: u32 = 0x64;
const MODEL_NUM_TEXTURE_REFS: u32 = 0x12c;
const MODEL_TEXTURE_REFS: u32 = 0x130;
const MODEL_MASK: u32 = 0x150;
const MODEL_ANIM_MIN_MASK: u32 = 0x158;

/// `sAnimModelPart` (0x58 bytes).
const PART_ID: u32 = 0x00;
const PART_FIRST_BONE: u32 = 0x04;
const PART_MORPH_OFFSET: u32 = 0x08;
const PART_MORPH_INDEX: u32 = 0x0c;
const PART_MASK: u32 = 0x10;
const PART_LOD_REFS: u32 = 0x1c;
const PART_BONE_NAMES: u32 = 0x38;
const PART_NUM_BONES: u32 = 0x44;
const PART_NUM_MORPH_TARGS: u32 = 0x4c;
const PART_STRIDE: u32 = 0x58;

/// `sAnimModelLodRef` (0x10) / `sAnimModelLodInfo` (8).
const REF_PART: u32 = 0x0;
const REF_DATA: u32 = 0x4;
const REF_BLEND_COUNT: u32 = 0x8;
const REF_BLEND_TABLE: u32 = 0xc;
const LOD_INFO_TABLE: u32 = 0x4;

/// `tMdfBone` (0x50): parent id at +0x12, channel flags at +0x14, offset/rotation quads.
const NODE_PARENT: u32 = 0x12;
const NODE_FLAGS: u32 = 0x14;
const NODE_OFFSET: u32 = 0x20;
const NODE_QUAT: u32 = 0x30;
const NODE_STRIDE: u32 = 0x50;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, leaving it lowered on unwind like
/// the old prologue/epilogue.
fn framed<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn read_vec(c: &mut Cpu, addr: u32) -> V4 {
    let q = c.bus.read128(addr);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn write_vec(c: &mut Cpu, addr: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(addr, q);
}

/// The old VU0 quaternion-to-matrix sequence (rows 0-2 from `q`, row 3 = `pos`).
fn quat_pos_to_matrix(pos: V4, q: V4) -> [V4; 4] {
    let z = VuF32::ZERO;
    let one = VuF32::ONE;
    let vf0 = [z, z, z, one];
    // vf1.xyz = vf0 + vf0.w
    let vf1 = [vf0[0] + vf0[3], vf0[1] + vf0[3], vf0[2] + vf0[3], z];
    // vf5.xyz = vf4 + vf4 (q + q)
    let vf5 = [q[0] + q[0], q[1] + q[1], q[2] + q[2], z];
    // vf10/11/12.w = self - self = +0
    // vf6.xyz = vf5 * vf4
    let vf6 = [vf5[0] * q[0], vf5[1] * q[1], vf5[2] * q[2], z];
    // vf7.xyz = vf5 * vf4.w
    let vf7 = [vf5[0] * q[3], vf5[1] * q[3], vf5[2] * q[3], z];
    // opmula(5, 4)
    let acc = [vf5[1] * q[2], vf5[2] * q[0], vf5[0] * q[1]];
    // vmadd.xyz vf8, vf0, vf0
    let vf8 = [
        VuF32::madd(acc[0], vf0[0], vf0[0]),
        VuF32::madd(acc[1], vf0[1], vf0[1]),
        VuF32::madd(acc[2], vf0[2], vf0[2]),
        z,
    ];
    let acc_x = vf1[0] - vf6[1];
    let v10x = VuF32::msub(acc_x, vf1[0], vf6[2]);
    let acc_y = vf1[1] - vf6[2];
    let v11y = VuF32::msub(acc_y, vf1[1], vf6[0]);
    let acc_z = vf1[2] - vf6[0];
    let v12z = VuF32::msub(acc_z, vf1[2], vf6[1]);
    let acc_y = vf0[1] + vf8[2];
    let v10y = VuF32::madd(acc_y, vf1[1], vf7[2]);
    let acc_z = vf0[2] + vf8[0];
    let v11z = VuF32::madd(acc_z, vf1[2], vf7[0]);
    let acc_y = vf0[1] + vf8[0];
    let v12y = VuF32::msub(acc_y, vf1[1], vf7[0]);
    let acc_z = vf0[2] + vf8[1];
    let v10z = VuF32::msub(acc_z, vf1[2], vf7[1]);
    let acc_x = vf0[0] + vf8[2];
    let v11x = VuF32::msub(acc_x, vf1[0], vf7[2]);
    let acc_x = vf0[0] + vf8[1];
    let v12x = VuF32::madd(acc_x, vf1[0], vf7[1]);
    [
        [v10x, v10y, v10z, z],
        [v11x, v11y, v11z, z],
        [v12x, v12y, v12z, z],
        pos,
    ]
}

/// The VU0 combine `local * parent` (rows as row vectors; `mula` / `madda` / `madd` order).
fn combine_matrix(local: [V4; 4], parent: [V4; 4]) -> [V4; 4] {
    let mut out = [[VuF32::ZERO; 4]; 4];
    for r in 0..4 {
        for l in 0..4 {
            let acc = parent[0][l] * local[r][0];
            let acc = VuF32::madd(acc, parent[1][l], local[r][1]);
            let acc = VuF32::madd(acc, parent[2][l], local[r][2]);
            let acc = VuF32::madd(acc, parent[3][l], local[r][3]);
            out[r][l] = acc;
        }
    }
    out
}

/// Transpose the upper 3x3 and rebuild row 3 as the inverse-affine translation (w = 1).
fn normalize_inv_matrix(c: &mut Cpu, m: u32) {
    let mut w = [0u32; 16];
    for i in 0..16 {
        w[i] = c.bus.read32(m.wrapping_add(4 * i as u32));
    }
    let mut tr = w;
    tr[1] = w[4];
    tr[4] = w[1];
    tr[2] = w[8];
    tr[8] = w[2];
    tr[6] = w[9];
    tr[9] = w[6];
    let rows = [
        [VuF32(tr[0]), VuF32(tr[1]), VuF32(tr[2]), VuF32(tr[3])],
        [VuF32(tr[4]), VuF32(tr[5]), VuF32(tr[6]), VuF32(tr[7])],
        [VuF32(tr[8]), VuF32(tr[9]), VuF32(tr[10]), VuF32(tr[11])],
        [VuF32(w[12]), VuF32(w[13]), VuF32(w[14]), VuF32(w[15])],
    ];
    let neg_one = VuF32(0xbf80_0000);
    let neg_t = [
        rows[3][0] * neg_one,
        rows[3][1] * neg_one,
        rows[3][2] * neg_one,
    ];
    let vf8 = [neg_t[0], neg_t[1], neg_t[2], VuF32::ZERO];
    let mut row3 = [VuF32::ZERO; 4];
    for l in 0..4 {
        let acc = rows[0][l] * vf8[0];
        let acc = VuF32::madd(acc, rows[1][l], vf8[1]);
        let acc = VuF32::madd(acc, rows[2][l], vf8[2]);
        row3[l] = VuF32::madd(acc, rows[3][l], vf8[3]);
    }
    row3[3] = VuF32::ONE;
    for i in 0..12 {
        c.bus.write32(m.wrapping_add(4 * i as u32), tr[i]);
    }
    for i in 0..4 {
        c.bus
            .write32(m.wrapping_add(0x30 + 4 * i as u32), row3[i].0);
    }
}

fn morph_weights(c: &mut Cpu, this: u32, part: u32) -> u32 {
    let mi = c.lw(part.wrapping_add(PART_MORPH_INDEX)) as i64;
    if mi < 0 {
        0
    } else {
        let off = c.lw(part.wrapping_add(PART_MORPH_OFFSET)) as u32;
        let channels = rd32(c, this.wrapping_add(MODEL_MORPH_CHANNELS));
        channels.wrapping_add(off.wrapping_shl(2))
    }
}

// --- RiderModel_Setup (0x0030dbd0). ------------------------------------------------------------

/// `void RiderModel_Setup(cAnimModel* self, int allowVariance)` (0x30dbd0): finish a rider
/// model after its parts were loaded. See the module comment for the exact native mapping.
pub fn rider_model_setup(c: &mut Cpu, this_full: u64, allow_variance: u32) -> R<()> {
    let this = this_full as u32;
    framed(c, 0x31c0, |c, frame| {
        c.sw(
            this.wrapping_add(MODEL_ALLOW_VARIANCE),
            allow_variance as u64,
        );
        let out_count = frame.wrapping_add(0x30f0);
        let slots = frame.wrapping_add(0x10);

        // --- Shrink the part array to its count when count < capacity. -----------------------
        {
            let count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
            let cap = c.lw(this.wrapping_add(MODEL_MAX_PARTS)) as i64;
            if count < cap {
                let old_parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                let size = (count as i32).wrapping_mul(PART_STRIDE as i32) as u32;
                let new_parts = gcall(c, OPERATOR_NEW_NAMED, [size, TAG_MODEL_REFS, 0, 0])?;
                let cnt = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                c.sw(this.wrapping_add(MODEL_PARTS), new_parts as u64);
                if cnt > 0 {
                    let mut i: u32 = 0;
                    let mut offset: u32 = 0;
                    loop {
                        let nparts = rd32(c, this.wrapping_add(MODEL_PARTS));
                        let next_i = i.wrapping_add(1);
                        let mut src = old_parts.wrapping_add(offset);
                        let mut dst = nparts.wrapping_add(offset);
                        let end = src.wrapping_add(0x40);
                        loop {
                            let a = c.bus.read64(src);
                            let b = c.bus.read64(src.wrapping_add(8));
                            let d = c.bus.read64(src.wrapping_add(0x10));
                            let e = c.bus.read64(src.wrapping_add(0x18));
                            c.bus.write64(dst, a);
                            c.bus.write64(dst.wrapping_add(8), b);
                            c.bus.write64(dst.wrapping_add(0x10), d);
                            c.bus.write64(dst.wrapping_add(0x18), e);
                            src = src.wrapping_add(0x20);
                            dst = dst.wrapping_add(0x20);
                            if src == end {
                                break;
                            }
                        }
                        let a = c.bus.read64(src);
                        let b = c.bus.read64(src.wrapping_add(8));
                        let d = c.bus.read64(src.wrapping_add(0x10));
                        c.bus.write64(dst, a);
                        c.bus.write64(dst.wrapping_add(8), b);
                        c.bus.write64(dst.wrapping_add(0x10), d);
                        let new_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                        let more = (sx(next_i) as i64) < new_count;
                        if more {
                            i = next_i;
                            offset = i.wrapping_mul(PART_STRIDE);
                        } else {
                            break;
                        }
                    }
                }
                let final_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as u32;
                c.sw(this.wrapping_add(MODEL_MAX_PARTS), final_count as u64);
                if old_parts != 0 {
                    gcall(c, MEM_FREE, [old_parts])?;
                }
            }
        }

        // --- Sort parts, size the index tables, assign bone/morph ranges. ---------------------
        c.sw(frame.wrapping_add(0x30f4), 0);
        let mut morph_sum: u64 = 0;
        let qsort_parts = rd32(c, this.wrapping_add(MODEL_PARTS));
        let qsort_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as u32;
        gcall(
            c,
            QSORT,
            [
                qsort_parts,
                qsort_count,
                PART_STRIDE,
                RIDER_MODEL_COMPARE_INT,
            ],
        )?;
        let count_after_sort = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
        let parts_after_sort = rd32(c, this.wrapping_add(MODEL_PARTS));
        let last_ptr = parts_after_sort
            .wrapping_add((count_after_sort as i32).wrapping_mul(PART_STRIDE as i32) as u32)
            .wrapping_sub(PART_STRIDE);
        let max_part_index = rd32(c, last_ptr);
        c.sw(
            this.wrapping_add(MODEL_MAX_PART_INDEX),
            max_part_index as u64,
        );
        let first_size = max_part_index.wrapping_add(1).wrapping_shl(2);
        let tbl = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [
                first_size,
                TAG_PART_BONE_OFFSET,
                ALLOC_FLAGS_PART_BONE_OFFSET,
                0,
            ],
        )?;
        let first_set_size = rd32(c, this.wrapping_add(MODEL_MAX_PART_INDEX))
            .wrapping_add(1)
            .wrapping_shl(2);
        gcall(c, MEM_SET, [tbl, u32::MAX, first_set_size, 0])?;
        let second_max = rd32(c, this.wrapping_add(MODEL_MAX_PART_INDEX));
        let second_size = second_max.wrapping_add(1).wrapping_shl(2);
        let part_index = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [second_size, TAG_PART_MODEL_OFFSET, 0, 0],
        )?;
        c.sw(this.wrapping_add(MODEL_PART_INDEX), part_index as u64);
        let third_size = rd32(c, this.wrapping_add(MODEL_MAX_PART_INDEX))
            .wrapping_add(1)
            .wrapping_shl(2);
        gcall(c, MEM_SET, [part_index, u32::MAX, third_size, 0])?;

        let part_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
        if part_count > 0 {
            let mut sorted_index: u32 = 0;
            let mut part_off: u32 = 0;
            let mut morph_index: u32 = 0;
            loop {
                let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                let part = parts.wrapping_add(part_off);
                let bit_off = c.lw(frame.wrapping_add(0x30f4));
                let t4 = c.lw(frame.wrapping_add(0x30f4));
                let num_bones = c.lw(part.wrapping_add(PART_NUM_BONES));
                let v1 =
                    sx(((0x40u32).wrapping_sub(bit_off as u32)).wrapping_sub(num_bones as u32));
                let v0 = sx((0x40u32).wrapping_sub(num_bones as u32));
                let mut mask = u64::MAX << ((v1 as u32) & 63);
                mask >>= (v0 as u32) & 63;
                mask <<= (t4 as u32) & 63;
                c.sd(part.wrapping_add(PART_MASK), mask);
                c.sw(part.wrapping_add(PART_FIRST_BONE), t4);
                c.sw(part.wrapping_add(PART_MORPH_OFFSET), morph_sum);
                let part_id = rd32(c, part.wrapping_add(PART_ID));
                let off_now = c.lw(frame.wrapping_add(0x30f4));
                c.sw(tbl.wrapping_add(part_id.wrapping_shl(2)), off_now as u64);
                let next_off = sx((off_now as u32).wrapping_add(num_bones as u32));
                c.sw(frame.wrapping_add(0x30f4), next_off as u64);
                let parts_now = rd32(c, this.wrapping_add(MODEL_PARTS));
                let part_now = parts_now.wrapping_add(part_off);
                let id_now = rd32(c, part_now.wrapping_add(PART_ID));
                c.sw(
                    part_index.wrapping_add(id_now.wrapping_shl(2)),
                    sorted_index as u64,
                );
                let nm = c.lw(part_now.wrapping_add(PART_NUM_MORPH_TARGS));
                let no_morph = (nm as i64) <= 0;
                morph_sum = sx((morph_sum as u32).wrapping_add(nm as u32));
                if no_morph {
                    c.sw(part_now.wrapping_add(PART_MORPH_INDEX), 0xffff_ffff);
                } else {
                    c.sw(part_now.wrapping_add(PART_MORPH_INDEX), morph_index as u64);
                    morph_index = morph_index.wrapping_add(1);
                }
                sorted_index = sorted_index.wrapping_add(1);
                part_off = part_off.wrapping_add(PART_STRIDE);
                let cnt = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                if (sx(sorted_index) as i64) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Total mask at +0x150 (and the morphology bit in each part mask). ----------------
        c.sd(this.wrapping_add(MODEL_MASK), 0);
        let total_bits_lw = c.lw(frame.wrapping_add(0x30f4));
        let shifted6 = sx((total_bits_lw as u32).wrapping_shl(6));
        let minus1 = sx((total_bits_lw as u32).wrapping_sub(1));
        c.sw(frame.wrapping_add(0x3118), shifted6 as u64);
        c.sw(frame.wrapping_add(0x310c), minus1 as u64);
        let s2 = ((total_bits_lw as u32).wrapping_shl(5)) as u32;
        let s3 = ((total_bits_lw as u32).wrapping_shl(4)) as u32;
        let s4 = ((total_bits_lw as u32).wrapping_shl(2)) as u32;
        let mask_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
        if mask_count > 0 {
            let mut a3: u32 = 0;
            let mut part_off: u32 = 0;
            loop {
                let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                let part = parts.wrapping_add(part_off);
                let nm = c.lw(part.wrapping_add(PART_NUM_MORPH_TARGS));
                if nm != 0 {
                    let mi = c.lw(part.wrapping_add(PART_MORPH_INDEX));
                    let old_mask = c.ld(part.wrapping_add(PART_MASK));
                    let total = c.lw(frame.wrapping_add(0x30f4)) as u32;
                    let shift = total.wrapping_add(mi as u32) & 63;
                    c.sd(part.wrapping_add(PART_MASK), old_mask | (1u64 << shift));
                }
                let common_parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                let part_common = common_parts.wrapping_add(part_off);
                a3 = a3.wrapping_add(1);
                let acc =
                    c.ld(this.wrapping_add(MODEL_MASK)) | c.ld(part_common.wrapping_add(PART_MASK));
                let cnt = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                part_off = part_off.wrapping_add(PART_STRIDE);
                c.sd(this.wrapping_add(MODEL_MASK), acc);
                if (sx(a3) as i64) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Allocate and initialise the matrix/bone arrays. ---------------------------------
        c.sd(this.wrapping_add(MODEL_ANIM_MIN_MASK), 0);
        c.sw(this.wrapping_add(MODEL_NUM_BONES), total_bits_lw);
        let size_matrices = c.lw(frame.wrapping_add(0x3118));
        let skel = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [size_matrices as u32, TAG_SKEL_MATRICES, 0, 0],
        )?;
        c.sw(this.wrapping_add(MODEL_SKEL_MATRICES), skel as u64);
        let skel_scaled = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [size_matrices as u32, TAG_SKEL_MATRICES, 0, 0],
        )?;
        c.sw(
            this.wrapping_add(MODEL_SKEL_MATRICES_SCALED),
            skel_scaled as u64,
        );
        let bones = gcall(c, OPERATOR_NEW_NAMED, [s2, TAG_SKEL_POSES, 0, 0])?;
        c.sw(this.wrapping_add(MODEL_BONES), bones as u64);
        let total_bits_loop = c.lw(frame.wrapping_add(0x30f4)) as i64;
        if total_bits_loop > 0 {
            let mut i: u32 = 0;
            loop {
                let skel_ptr = rd32(c, this.wrapping_add(MODEL_SKEL_MATRICES));
                let dst = skel_ptr.wrapping_add(i.wrapping_shl(6));
                let src0 = [
                    read_vec(c, MATRIX_SRC),
                    read_vec(c, MATRIX_SRC.wrapping_add(0x10)),
                    read_vec(c, MATRIX_SRC.wrapping_add(0x20)),
                    read_vec(c, MATRIX_SRC.wrapping_add(0x30)),
                ];
                write_vec(c, dst, src0[0]);
                write_vec(c, dst.wrapping_add(0x10), src0[1]);
                write_vec(c, dst.wrapping_add(0x20), src0[2]);
                write_vec(c, dst.wrapping_add(0x30), src0[3]);
                let scaled_ptr = rd32(c, this.wrapping_add(MODEL_SKEL_MATRICES_SCALED));
                let dst2 = scaled_ptr.wrapping_add(i.wrapping_shl(6));
                let src1 = [
                    read_vec(c, MATRIX_SRC),
                    read_vec(c, MATRIX_SRC.wrapping_add(0x10)),
                    read_vec(c, MATRIX_SRC.wrapping_add(0x20)),
                    read_vec(c, MATRIX_SRC.wrapping_add(0x30)),
                ];
                write_vec(c, dst2, src1[0]);
                write_vec(c, dst2.wrapping_add(0x10), src1[1]);
                write_vec(c, dst2.wrapping_add(0x20), src1[2]);
                write_vec(c, dst2.wrapping_add(0x30), src1[3]);
                let bones_ptr = rd32(c, this.wrapping_add(MODEL_BONES));
                let bdst = bones_ptr.wrapping_add(i.wrapping_shl(5));
                let b0 = read_vec(c, BONE_SRC);
                write_vec(c, bdst, b0);
                let b1 = read_vec(c, BONE_SRC.wrapping_add(0x10));
                write_vec(c, bdst.wrapping_add(0x10), b1);
                i = i.wrapping_add(1);
                let tb = c.lw(frame.wrapping_add(0x30f4)) as i64;
                if (sx(i) as i64) < tb {
                    continue;
                } else {
                    break;
                }
            }
        }

        let local_pos = gcall(c, OPERATOR_NEW_NAMED, [s3, TAG_BONE_OFFSET, 0, 0])?;
        c.sw(this.wrapping_add(MODEL_LOCAL_POS), local_pos as u64);
        let local_rot = gcall(c, OPERATOR_NEW_NAMED, [s3, TAG_BONE_QUATERNION, 0, 0])?;
        c.sw(this.wrapping_add(MODEL_LOCAL_ROT), local_rot as u64);
        let bone_channel = gcall(c, OPERATOR_NEW_NAMED, [s4, TAG_BONE_CHANNEL_OFFSET, 0, 0])?;
        c.sw(
            this.wrapping_add(MODEL_BONE_CHANNEL_INDEX),
            bone_channel as u64,
        );

        // --- Per-bone channel offsets from the bone records' flag bits. ----------------------
        let channel_part_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
        if channel_part_count > 0 {
            let mut part_idx: u32 = 0;
            let mut part_off: u32 = 0;
            let mut t1: u32 = 0;
            loop {
                let next_idx = part_idx.wrapping_add(1);
                let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                let part = parts.wrapping_add(part_off);
                let num_bones = c.lw(part.wrapping_add(PART_NUM_BONES)) as i64;
                let bone_names = rd32(c, part.wrapping_add(PART_BONE_NAMES));
                if num_bones > 0 {
                    let part_idx_off = part_idx.wrapping_mul(PART_STRIDE);
                    let mut flags_ptr = bone_names.wrapping_add(NODE_FLAGS);
                    let mut j: u32 = 0;
                    loop {
                        let parts2 = rd32(c, this.wrapping_add(MODEL_PARTS));
                        let a2 = t1.wrapping_add(3);
                        let part2 = parts2.wrapping_add(part_idx_off);
                        let first_bone = rd32(c, part2.wrapping_add(PART_FIRST_BONE));
                        let idx = first_bone.wrapping_add(j);
                        j = j.wrapping_add(1);
                        let more_bone = (sx(j) as i64) < num_bones;
                        let stored = c
                            .array::<BoneChannelIndex>(bone_channel)
                            .map(|a| a.set(idx, t1));
                        if stored != Some(true) {
                            (c.hooks.fatal)(
                                c,
                                0x0030_dbd0,
                                "RiderModel_Setup: bone channel offset past its block",
                            );
                            return Ok(());
                        }
                        let flags = c.lhu(flags_ptr) as u32;
                        flags_ptr = flags_ptr.wrapping_add(NODE_STRIDE);
                        if (flags & 1) != 0 {
                            t1 = a2;
                        }
                        let v0 = t1.wrapping_add(3);
                        if (flags & 2) != 0 {
                            t1 = v0;
                        }
                        if more_bone {
                            continue;
                        } else {
                            break;
                        }
                    }
                }
                part_idx = next_idx;
                part_off = part_idx.wrapping_mul(PART_STRIDE);
                let cnt = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                if (sx(part_idx) as i64) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        if morph_sum != 0 {
            let size = (morph_sum as u32).wrapping_shl(2);
            let morph = gcall(c, OPERATOR_NEW_NAMED, [size, TAG_MORPH_CHANNELS, 0, 0])?;
            c.sw(this.wrapping_add(MODEL_MORPH_CHANNELS), morph as u64);
        }

        // --- Register shape banks and look up their texture names. --------------------------
        let gp = c.g[GP][0] as u32;
        let gfx = rd32(c, gp.wrapping_add(GP_GFX));
        let num_tex_files_lw = c.lw(this.wrapping_add(MODEL_NUM_TEXTURE_FILES));
        if (num_tex_files_lw as i64) > 0 {
            let files_ptr = this.wrapping_add(MODEL_TEXTURE_FILES);
            gcall(
                c,
                SET_SHAPE_BANKS,
                [gfx, num_tex_files_lw as u32, files_ptr],
            )?;
            let allow_now = c.lw(this.wrapping_add(MODEL_ALLOW_VARIANCE));
            if allow_now != 0 {
                let tex_files = c.lw(this.wrapping_add(MODEL_NUM_TEXTURE_FILES));
                if (tex_files as i64) > 0 {
                    let mut bank_idx: u32 = 0;
                    let mut bank_off: u32 = 0;
                    loop {
                        let next_bank = bank_idx.wrapping_add(1);
                        let slot_addr = files_ptr.wrapping_add(bank_off);
                        let bank_ptr = rd32(c, slot_addr);
                        let entry_count = c.lw(bank_ptr.wrapping_add(8)) as i64;
                        let mut j: u32 = 0;
                        if entry_count > 0 {
                            let s3 = slot_addr;
                            let mut bank = rd32(c, s3);
                            loop {
                                let idx = j;
                                j = j.wrapping_add(1);
                                gcall(c, SHPS_GET_ENTRY_NAME, [bank, idx, frame])?;
                                gcall(c, GET_TEXTURE_BY_NAME, [gfx, frame])?;
                                if (sx(j) as i64) < entry_count {
                                    bank = rd32(c, s3);
                                    continue;
                                } else {
                                    break;
                                }
                            }
                        }
                        let files_now = c.lw(this.wrapping_add(MODEL_NUM_TEXTURE_FILES)) as i64;
                        let more_bank = (sx(next_bank) as i64) < files_now;
                        bank_off = next_bank.wrapping_shl(2);
                        if more_bank {
                            bank_idx = next_bank;
                            continue;
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        c.sw(out_count, 0);
        c.sw(frame.wrapping_add(0x30fc), 0);

        // --- Compile every part mesh for the four LOD channels. ------------------------------
        let mut lod: u32 = 0;
        loop {
            gcall(c, FREE_BLENDED_MATRIX_HISTORY, [gfx])?;
            let channel = lod.wrapping_add(1);
            let pcount = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
            if pcount > 0 {
                let lod8 = lod.wrapping_shl(3);
                let mut s0: u32 = 0;
                let mut allow = c.lw(this.wrapping_add(MODEL_ALLOW_VARIANCE));
                loop {
                    let next_part = s0.wrapping_add(1);
                    let mut count_after: i64 = 0;
                    let _ = count_after;
                    if allow == 0 {
                        let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                        let part_base = parts.wrapping_add(s0.wrapping_mul(PART_STRIDE));
                        let refs =
                            rd32(c, part_base.wrapping_add(lod8).wrapping_add(PART_LOD_REFS));
                        let part_ptr = rd32(c, refs.wrapping_add(REF_PART));
                        let data_ptr = rd32(c, refs.wrapping_add(REF_DATA));
                        if part_ptr != 0 {
                            let weights = morph_weights(c, this, part_base);
                            let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
                            let delta = c.lh(vt.wrapping_add(VT_RESOLVE_CHAR_MODEL)) as i32 as u32;
                            let func = rd32(c, vt.wrapping_add(VT_RESOLVE_CHAR_MODEL + 4));
                            let this_arg = gfx.wrapping_add(delta);
                            gcall(
                                c,
                                func,
                                [this_arg, part_ptr, data_ptr, tbl, out_count, slots, weights],
                            )?;
                        }
                        count_after = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                    } else {
                        let refs_count = c.lw(this.wrapping_add(MODEL_NUM_LOD_REFS)) as i64;
                        if refs_count <= 0 {
                            count_after = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                        } else {
                            let part_off = s0.wrapping_mul(PART_STRIDE);
                            let mut variant: u32 = 0;
                            loop {
                                let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                                let part_base = parts.wrapping_add(part_off);
                                let refs = rd32(
                                    c,
                                    part_base.wrapping_add(lod8).wrapping_add(PART_LOD_REFS),
                                );
                                let ref_ptr = refs.wrapping_add(variant.wrapping_shl(4));
                                let part_ptr = rd32(c, ref_ptr.wrapping_add(REF_PART));
                                let data_ptr = rd32(c, ref_ptr.wrapping_add(REF_DATA));
                                if part_ptr != 0 {
                                    let weights = morph_weights(c, this, part_base);
                                    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
                                    let delta =
                                        c.lh(vt.wrapping_add(VT_RESOLVE_CHAR_MODEL)) as i32 as u32;
                                    let func = rd32(c, vt.wrapping_add(VT_RESOLVE_CHAR_MODEL + 4));
                                    let this_arg = gfx.wrapping_add(delta);
                                    gcall(
                                        c,
                                        func,
                                        [
                                            this_arg, part_ptr, data_ptr, tbl, out_count, slots,
                                            weights,
                                        ],
                                    )?;
                                    let n = c.lw(out_count) as u32;
                                    c.sw(ref_ptr.wrapping_add(REF_BLEND_COUNT), n as u64);
                                    if n != 0 {
                                        let size = n.wrapping_mul(0xc);
                                        let table = gcall(
                                            c,
                                            OPERATOR_NEW_NAMED,
                                            [
                                                size,
                                                TAG_BLENDED_MATRIX_TABLE,
                                                ALLOC_FLAGS_BLENDED,
                                                0,
                                            ],
                                        )?;
                                        c.sw(ref_ptr.wrapping_add(REF_BLEND_TABLE), table as u64);
                                        let size2 = n.wrapping_mul(0xc);
                                        gcall(c, MEM_COPY, [table, slots, size2, 0])?;
                                        c.sw(out_count, 0);
                                    }
                                }
                                variant = variant.wrapping_add(1);
                                let rc = c.lw(this.wrapping_add(MODEL_NUM_LOD_REFS)) as i64;
                                if (sx(variant) as i64) < rc {
                                    continue;
                                } else {
                                    count_after = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                                    break;
                                }
                            }
                        }
                    }
                    if (sx(next_part) as i64) < count_after {
                        s0 = next_part;
                        allow = c.lw(this.wrapping_add(MODEL_ALLOW_VARIANCE));
                        continue;
                    } else {
                        break;
                    }
                }
            }
            let allow_end = c.lw(this.wrapping_add(MODEL_ALLOW_VARIANCE));
            if allow_end == 0 {
                let n = c.lw(out_count) as u32;
                let lod8 = lod.wrapping_shl(3);
                c.sw(
                    this.wrapping_add(MODEL_LOD_INFO).wrapping_add(lod8),
                    n as u64,
                );
                if n != 0 {
                    let size = n.wrapping_mul(0xc);
                    let table = gcall(
                        c,
                        OPERATOR_NEW_NAMED,
                        [size, TAG_BLENDED_MATRIX_TABLE, ALLOC_FLAGS_BLENDED, 0],
                    )?;
                    c.sw(
                        this.wrapping_add(MODEL_LOD_INFO + LOD_INFO_TABLE)
                            .wrapping_add(lod8),
                        table as u64,
                    );
                    let size2 = n.wrapping_mul(0xc);
                    gcall(c, MEM_COPY, [table, slots, size2, 0])?;
                    c.sw(out_count, 0);
                }
            }
            gcall(c, FREE_BLENDED_MATRIX_HISTORY, [gfx])?;
            lod = channel;
            if lod < 4 {
                continue;
            } else {
                break;
            }
        }

        // --- Free the temporary bone-offset table and allocate the inverse defaults. ---------
        if tbl != 0 {
            gcall(c, MEM_FREE, [tbl])?;
        }
        let inv_size = rd32(c, frame.wrapping_add(0x3118));
        let inv_default = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [inv_size, TAG_INV_DEFAULT_MATS, 0, 0],
        )?;
        c.sw(this.wrapping_add(MODEL_INV_DEFAULT), inv_default as u64);

        // --- Compose the rest-pose matrices. -------------------------------------------------
        let rest_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
        if rest_count > 0 {
            let mut part_idx: u32 = 0;
            let mut part_off: u32 = 0;
            loop {
                let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                let part = parts.wrapping_add(part_off);
                let num_bones = c.lw(part.wrapping_add(PART_NUM_BONES)) as i64;
                let next_part = part_idx.wrapping_add(1);
                if num_bones > 0 {
                    let bone_names = rd32(c, part.wrapping_add(PART_BONE_NAMES));
                    let part_idx_off = part_idx.wrapping_mul(PART_STRIDE);
                    let mut j: u32 = 0;
                    let mut node = bone_names;
                    loop {
                        let pos = read_vec(c, node.wrapping_add(NODE_OFFSET));
                        let quat = read_vec(c, node.wrapping_add(NODE_QUAT));
                        let local = quat_pos_to_matrix(pos, quat);
                        let parent_id = c.lh(node.wrapping_add(NODE_PARENT)) as i64;
                        let parts_now = rd32(c, this.wrapping_add(MODEL_PARTS));
                        let first_bone = rd32(
                            c,
                            parts_now
                                .wrapping_add(part_idx_off)
                                .wrapping_add(PART_FIRST_BONE),
                        );
                        let k = first_bone.wrapping_add(j);
                        let inv_ptr = rd32(c, this.wrapping_add(MODEL_INV_DEFAULT));
                        if parent_id < 0 {
                            let dst = inv_ptr.wrapping_add(k.wrapping_shl(6));
                            write_vec(c, dst, local[0]);
                            write_vec(c, dst.wrapping_add(0x10), local[1]);
                            write_vec(c, dst.wrapping_add(0x20), local[2]);
                            write_vec(c, dst.wrapping_add(0x30), local[3]);
                        } else {
                            let parent_ptr =
                                inv_ptr.wrapping_add((parent_id as u32).wrapping_shl(6));
                            let parent = [
                                read_vec(c, parent_ptr),
                                read_vec(c, parent_ptr.wrapping_add(0x10)),
                                read_vec(c, parent_ptr.wrapping_add(0x20)),
                                read_vec(c, parent_ptr.wrapping_add(0x30)),
                            ];
                            let out = combine_matrix(local, parent);
                            let dst = inv_ptr.wrapping_add(k.wrapping_shl(6));
                            write_vec(c, dst, out[0]);
                            write_vec(c, dst.wrapping_add(0x10), out[1]);
                            write_vec(c, dst.wrapping_add(0x20), out[2]);
                            write_vec(c, dst.wrapping_add(0x30), out[3]);
                        }
                        j = j.wrapping_add(1);
                        node = node.wrapping_add(NODE_STRIDE);
                        let parts_after = rd32(c, this.wrapping_add(MODEL_PARTS));
                        let cnt_bones = c.lw(parts_after
                            .wrapping_add(part_idx_off)
                            .wrapping_add(PART_NUM_BONES))
                            as i64;
                        if (sx(j) as i64) < cnt_bones {
                            continue;
                        } else {
                            break;
                        }
                    }
                }
                part_idx = next_part;
                part_off = part_idx.wrapping_mul(PART_STRIDE);
                let cnt = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                if (sx(part_idx) as i64) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Normalise the part matrices (transpose rotation, inverse translation). ----------
        let norm_count = c.lw(frame.wrapping_add(0x30f4)) as i64;
        if norm_count > 0 {
            let mut i: u32 = 0;
            loop {
                let inv_ptr = rd32(c, this.wrapping_add(MODEL_INV_DEFAULT));
                normalize_inv_matrix(c, inv_ptr.wrapping_add(i.wrapping_shl(6)));
                i = i.wrapping_add(1);
                let tb = c.lw(frame.wrapping_add(0x30f4)) as i64;
                if (sx(i) as i64) < tb {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Per-bank shadow/vertex compile through the graphics vtable. --------------------
        let mut a1_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
        let mut allow_banks = c.lw(this.wrapping_add(MODEL_ALLOW_VARIANCE));
        let mut bank: u32 = 0;
        loop {
            let next_bank = bank.wrapping_add(1);
            if a1_count > 0 {
                let mut part_idx: u32 = 0;
                loop {
                    let next_part = part_idx.wrapping_add(1);
                    if allow_banks == 0 {
                        let part_off = part_idx.wrapping_mul(PART_STRIDE);
                        let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                        let part_base = parts.wrapping_add(part_off);
                        let bank_off = bank.wrapping_shl(3);
                        let refs = rd32(
                            c,
                            part_base.wrapping_add(bank_off).wrapping_add(PART_LOD_REFS),
                        );
                        let part_ptr = rd32(c, refs.wrapping_add(REF_PART));
                        if part_ptr != 0 {
                            let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
                            let delta =
                                c.lh(vt.wrapping_add(VT_INIT_CHAR_MODEL_PART)) as i32 as u32;
                            let func = rd32(c, vt.wrapping_add(VT_INIT_CHAR_MODEL_PART + 4));
                            let this_arg = gfx.wrapping_add(delta);
                            let info = this.wrapping_add(MODEL_LOD_INFO).wrapping_add(bank_off);
                            let num = rd32(c, info);
                            let table = rd32(c, info.wrapping_add(LOD_INFO_TABLE));
                            gcall(c, func, [this_arg, part_ptr, num, table, 0])?;
                        }
                        a1_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                    } else {
                        let refs_count = c.lw(this.wrapping_add(MODEL_NUM_LOD_REFS)) as i64;
                        if refs_count <= 0 {
                            a1_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                        } else {
                            let part_off = part_idx.wrapping_mul(PART_STRIDE);
                            let bank_off = bank.wrapping_shl(3);
                            let mut variant: u32 = 0;
                            loop {
                                let parts = rd32(c, this.wrapping_add(MODEL_PARTS));
                                let part_base = parts.wrapping_add(part_off);
                                let refs = rd32(
                                    c,
                                    part_base.wrapping_add(bank_off).wrapping_add(PART_LOD_REFS),
                                );
                                let ref_ptr = refs.wrapping_add(variant.wrapping_shl(4));
                                let part_ptr = rd32(c, ref_ptr.wrapping_add(REF_PART));
                                if part_ptr != 0 {
                                    let table = rd32(c, ref_ptr.wrapping_add(REF_BLEND_TABLE));
                                    let num = rd32(c, ref_ptr.wrapping_add(REF_BLEND_COUNT));
                                    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
                                    let delta = c.lh(vt.wrapping_add(VT_INIT_CHAR_MODEL_PART))
                                        as i32
                                        as u32;
                                    let func =
                                        rd32(c, vt.wrapping_add(VT_INIT_CHAR_MODEL_PART + 4));
                                    let this_arg = gfx.wrapping_add(delta);
                                    gcall(c, func, [this_arg, part_ptr, num, table, 0])?;
                                }
                                variant = variant.wrapping_add(1);
                                let rc = c.lw(this.wrapping_add(MODEL_NUM_LOD_REFS)) as i64;
                                if (sx(variant) as i64) < rc {
                                    continue;
                                } else {
                                    a1_count = c.lw(this.wrapping_add(MODEL_NUM_PARTS)) as i64;
                                    break;
                                }
                            }
                        }
                    }
                    allow_banks = c.lw(this.wrapping_add(MODEL_ALLOW_VARIANCE));
                    if (sx(next_part) as i64) < a1_count {
                        part_idx = next_part;
                        continue;
                    } else {
                        break;
                    }
                }
            }
            bank = next_bank;
            if bank < 4 {
                continue;
            } else {
                break;
            }
        }

        // --- Copy the texture-ref table when variance is off. --------------------------------
        if allow_banks == 0 {
            let count_lw = c.lw(gfx.wrapping_add(GFX_NUM_TEXTURE_REFS));
            wr32(
                c,
                this.wrapping_add(MODEL_NUM_TEXTURE_REFS),
                count_lw as u32,
            );
            let size = (count_lw as i32).wrapping_mul(0xc) as u32;
            let refs = gcall(c, OPERATOR_NEW_NAMED, [size, TAG_TEXTURE_REFS, 0, 0])?;
            c.sw(this.wrapping_add(MODEL_TEXTURE_REFS), refs as u64);
            let n = c.lw(this.wrapping_add(MODEL_NUM_TEXTURE_REFS)) as i64;
            if n > 0 {
                let mut src = gfx.wrapping_add(GFX_TEXTURE_REFS);
                let mut off: u32 = 0;
                let mut idx: u32 = 0;
                loop {
                    let dst_base = rd32(c, this.wrapping_add(MODEL_TEXTURE_REFS));
                    let dst = dst_base.wrapping_add(off);
                    idx = idx.wrapping_add(1);
                    let v = crate::guest::Addr(src).read_u64_unaligned(c);
                    let third = c.lw(src.wrapping_add(8));
                    crate::guest::Addr(dst).write_u64_unaligned(c, v);
                    off = off.wrapping_add(0xc);
                    c.sw(dst.wrapping_add(8), third);
                    let count_now = c.lw(this.wrapping_add(MODEL_NUM_TEXTURE_REFS)) as i64;
                    src = src.wrapping_add(0xc);
                    if (sx(idx) as i64) < count_now {
                        continue;
                    } else {
                        break;
                    }
                }
            }
        }
        Ok(())
    })
}

fn a_rider_model_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_model_setup(c, arg64(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0030_dbd0, a_rider_model_setup, "RiderModel_Setup")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, boundary_mapped, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{put_vec, Rng, DATA, GAME_GP, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `animmodel_2`).
    const GATE: u32 = DATA + 0x4a80;
    const MAGIC: u32 = 0x5e32_0039;

    /// Private fixture range (`DATA + 0x174_0000 .. DATA + 0x178_0000`).
    const FX: u32 = DATA + 0x174_0000;
    const MODEL: u32 = FX;
    const CTRL: u32 = FX + 0x200;
    const PARTS: u32 = FX + 0x2000;
    const NODES: u32 = FX + 0x4000;
    const LOD_TABLES: u32 = FX + 0x6000;
    const BANK_OBJS: u32 = FX + 0x7000;
    const GFX: u32 = FX + 0x8000;
    const VTABLE: u32 = FX + 0xa000;
    const MESH_PART: u32 = FX + 0xb000;
    const MESH_DATA: u32 = FX + 0xb100;
    const HEAP: u32 = FX + 0x1_0000;
    const JOURNAL: u32 = FX + 0x3_0000;

    const CTRL_HEAP: u32 = CTRL;
    const CTRL_ZERO_TBL: u32 = CTRL + 4;
    const CTRL_V109: u32 = CTRL + 8;
    const CTRL_JOURNAL: u32 = CTRL + 12;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn jpush(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(CTRL_JOURNAL);
        for &w in words {
            c.bus.write32(p, w);
            p = p.wrapping_add(4);
        }
        c.bus.write32(CTRL_JOURNAL, p);
    }

    fn compile_miss(c: &mut Cpu, target: u32) {
        if target == FAKE || target == FAKE + 0x10 {
            let t0 = c.g[T0][0] as u32;
            if target == FAKE {
                let t1 = c.g[T1][0] as u32;
                let t2 = c.g[T2][0] as u32;
                jpush(c, &[target, t0, t1, t2]);
                let k = c.bus.read32(CTRL_V109);
                c.bus.write32(CTRL_V109, k.wrapping_add(1));
                let n = match k % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0,
                    4 => 3,
                    _ => 1,
                };
                c.bus.write32(t0, n);
            } else {
                jpush(c, &[target, t0]);
            }
            fakes::fake_call(c, target);
            return;
        }
        fakes::fake_call(c, target);
    }

    fn fake_body(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match addr {
            OPERATOR_NEW_NAMED => {
                let zero_tbl = c.bus.read32(CTRL_ZERO_TBL) != 0;
                if zero_tbl && a1 == TAG_PART_BONE_OFFSET {
                    c.g[V0][0] = 0;
                } else {
                    let hp = c.bus.read32(CTRL_HEAP);
                    let p = hp.wrapping_add(15) & !15;
                    let step = if a0 == 0 {
                        16
                    } else {
                        a0.wrapping_add(15) & !15
                    };
                    let next = p.wrapping_add(step);
                    assert!(next < JOURNAL, "fake heap overflow {next:#x}");
                    c.bus.write32(CTRL_HEAP, next);
                    if a1 == TAG_BONE_CHANNEL_OFFSET {
                        c.note_block(p, step);
                    }
                    c.g[V0][0] = sx(p);
                }
            }
            MEM_SET => {
                if a0 != 0 {
                    for i in 0..a2 {
                        c.bus.write8(a0.wrapping_add(i), a1 as u8);
                    }
                }
            }
            MEM_COPY => {
                for i in 0..a2 {
                    let b = c.bus.read8(a1.wrapping_add(i));
                    c.bus.write8(a0.wrapping_add(i), b);
                }
            }
            QSORT => {
                if a1 > 1 && a2 > 0 {
                    let count = a1;
                    let stride = a2;
                    for i in 1..count {
                        let src_i = a0.wrapping_add(i.wrapping_mul(stride));
                        let mut rec = vec![0u8; stride as usize];
                        for k in 0..stride {
                            rec[k as usize] = c.bus.read8(src_i.wrapping_add(k));
                        }
                        let key_i = i32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
                        let mut j = i;
                        while j > 0 {
                            let prev = a0.wrapping_add(j.wrapping_sub(1).wrapping_mul(stride));
                            let mut pbytes = [0u8; 4];
                            for k in 0..4 {
                                pbytes[k as usize] = c.bus.read8(prev.wrapping_add(k as u32));
                            }
                            let key_prev = i32::from_le_bytes(pbytes);
                            if key_prev <= key_i {
                                break;
                            }
                            let dst_j = a0.wrapping_add(j.wrapping_mul(stride));
                            for k in 0..stride {
                                let b = c.bus.read8(prev.wrapping_add(k));
                                c.bus.write8(dst_j.wrapping_add(k), b);
                            }
                            j -= 1;
                        }
                        let dst_j = a0.wrapping_add(j.wrapping_mul(stride));
                        for k in 0..stride {
                            c.bus.write8(dst_j.wrapping_add(k), rec[k as usize]);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    macro_rules! gated {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    fake_body(c, $addr);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated! {
        fk_alloc s10 OVERRIDE_00317E30 f_00317e30__generated 0x0031_7e30;
        fk_free s10 OVERRIDE_00317E98 f_00317e98__generated 0x0031_7e98;
        fk_qsort s15 OVERRIDE_00418EF8 f_00418ef8__generated 0x0041_8ef8;
        fk_memset s14 OVERRIDE_003E6448 f_003e6448__generated 0x003e_6448;
        fk_memcpy s14 OVERRIDE_003E6574 f_003e6574__generated 0x003e_6574;
        fk_set_banks s12 OVERRIDE_00369890 f_00369890__generated 0x0036_9890;
        fk_entry_name s13 OVERRIDE_003B3D00 f_003b3d00__generated 0x003b_3d00;
        fk_get_tex s12 OVERRIDE_003696C8 f_003696c8__generated 0x0036_96c8;
        fk_free_blend s12 OVERRIDE_003698A0 f_003698a0__generated 0x0036_98a0;
    }

    fn old_setup(c: &mut Cpu) {
        ssx3_ee::s10::f_0030dbd0__generated(c);
    }

    fn new_setup(c: &mut Cpu) {
        a_rider_model_setup(c);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x5e32_0039_0000, 0);
        arm(c);
        c.hooks.miss = compile_miss;
        c.pc = 0x0030_dbd0;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));

        for a in (FX..FX + 0x200).step_by(4) {
            put32(c, a, 0);
        }
        for a in (FX + 0x1f00..FX + 0xb200).step_by(4) {
            put32(c, a, 0);
        }

        let count: u32 = match (seed / 4) % 5 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 4,
        };
        let delta = (seed / 20) % 3;
        let cap = count + delta;
        let shrink = cap > count;
        let parts_is_null = count == 0 && shrink && ((seed / 60) % 2 == 0);
        let zero_tbl = count == 0 && ((seed / 60) % 4 == 3);
        let allow: u32 = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 0,
            _ => 5,
        };
        let num_lod_refs: u32 = match (seed / 12) % 4 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3,
        };
        let num_tex_files: u32 = match (seed / 8) % 4 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3,
        };
        let num_tex_refs: u32 = match (seed / 16) % 4 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3,
        };

        let mut ids = [0u32; 4];
        for i in 0..count {
            loop {
                let cand = r.next_u32() % 7;
                if !ids[..i as usize].contains(&cand) {
                    ids[i as usize] = cand;
                    break;
                }
            }
        }
        let mut order = [0u32; 4];
        for i in 0..count {
            order[i as usize] = i;
        }
        order[..count as usize].sort_by_key(|&i| ids[i as usize]);

        let mut nbs = [0u32; 4];
        let mut nms = [0u32; 4];
        for i in 0..count {
            let nb = if (seed / 48) % 5 == 0 {
                0
            } else {
                r.next_u32() % 4
            };
            let nm = if (seed / 96) % 3 == 0 {
                0
            } else {
                r.next_u32() % 3
            };
            nbs[i as usize] = nb;
            nms[i as usize] = nm;
        }
        let mut first_bones = [0u32; 4];
        let mut acc = 0u32;
        for &pi in &order[..count as usize] {
            first_bones[pi as usize] = acc;
            acc += nbs[pi as usize];
        }

        let parts_ptr = if parts_is_null { 0 } else { PARTS };
        put32(c, MODEL + MODEL_MAX_PARTS, cap);
        put32(c, MODEL + MODEL_NUM_LOD_REFS, num_lod_refs);
        put32(c, MODEL + MODEL_NUM_PARTS, count);
        put32(c, MODEL + MODEL_PARTS, parts_ptr);
        put32(c, MODEL + MODEL_NUM_TEXTURE_FILES, num_tex_files);

        for i in 0..count {
            let e = PARTS + PART_STRIDE * i;
            put32(c, e + PART_ID, ids[i as usize]);
            put32(c, e + PART_NUM_BONES, nbs[i as usize]);
            put32(c, e + PART_NUM_MORPH_TARGS, nms[i as usize]);
            let node_base = NODES + 0x200 * i;
            put32(c, e + PART_BONE_NAMES, node_base);
            for j in 0..nbs[i as usize] {
                let n = node_base + NODE_STRIDE * j;
                for k in (0..NODE_STRIDE).step_by(4) {
                    put32(c, n + k, r.f32(2.0));
                }
                let global_k = first_bones[i as usize] + j;
                let parent: i32 = if global_k == 0 {
                    -1
                } else if r.next_u32() % 4 == 0 {
                    -1
                } else {
                    (r.next_u32() % global_k) as i32
                };
                put16(c, n + NODE_PARENT, parent as u16);
                let flags = (r.next_u32() & 3) as u16;
                put16(c, n + NODE_FLAGS, flags);
            }
            for lod in 0..4u32 {
                let table = LOD_TABLES + (i * 4 + lod) * 0x40;
                put32(c, e + PART_LOD_REFS + 8 * lod, table);
                let cap_refs = num_lod_refs.max(1);
                for j in 0..cap_refs {
                    let part_field = if r.next_u32() % 3 == 0 { 0 } else { MESH_PART };
                    put32(c, table + 0x10 * j + REF_PART, part_field);
                    put32(c, table + 0x10 * j + REF_DATA, MESH_DATA);
                }
            }
        }

        for k in 0..num_tex_files {
            let bank = BANK_OBJS + 0x100 * k;
            put32(c, MODEL + MODEL_TEXTURE_FILES + 4 * k, bank);
            let entries = match ((seed / 32) + k) % 3 {
                0 => 0,
                1 => 1,
                _ => 2,
            };
            put32(c, bank + 8, entries);
        }

        for i in 0..4u32 {
            let mut v = [0u32; 4];
            v[i as usize] = 0x3f80_0000;
            put_vec(c, 0x004f_f1a0 + 0x10 * i, v);
        }
        for i in 0..2u32 {
            put_vec(
                c,
                0x004f_f230 + 0x10 * i,
                [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
            );
        }

        put32(c, GAME_GP + GP_GFX, GFX);
        put32(c, GFX + GFX_VTABLE, VTABLE);
        put32(c, GFX + GFX_NUM_TEXTURE_REFS, num_tex_refs);
        for k in 0..12u32 {
            put32(c, GFX + GFX_TEXTURE_REFS + 4 * k, r.next_u32());
        }
        for off in [VT_RESOLVE_CHAR_MODEL, VT_INIT_CHAR_MODEL_PART] {
            let delta = ((r.next_u32() % 0x40) & !3) as u16;
            put16(c, VTABLE + off, delta);
        }
        put32(c, VTABLE + VT_RESOLVE_CHAR_MODEL + 4, FAKE);
        put32(c, VTABLE + VT_INIT_CHAR_MODEL_PART + 4, FAKE + 0x10);

        put32(c, CTRL_HEAP, HEAP);
        put32(c, CTRL_ZERO_TBL, zero_tbl as u32);
        put32(c, CTRL_V109, 0);
        put32(c, CTRL_JOURNAL, JOURNAL);

        c.g[A0][0] = sx(MODEL);
        c.g[A1][0] = allow as u64;
        r
    }

    /// `RiderModel_Setup`. Branches reached: shrink path (count < capacity, positive and zero
    /// count, old parts null/non-null, chunk copy 0x58) and no-shrink (count >= capacity);
    /// qsort over empty/small arrays; part mask shifts for 0..3 bones, morph offsets/counters
    /// (zero and non-zero NumMorphTargs, morphology bit in part and total masks); all array
    /// allocations (including zero-size and the null PartBoneOffset table); bone-channel
    /// flags 0..3, parent/root matrices in the quaternion VU sequence; shape banks with zero
    /// and one/two names, texture files zero and positive, texture lookup loop; four LOD
    /// channels with AllowVariance zero/non-zero, zero refs, empty/non-empty variants,
    /// ResolveCharModel count zero and positive, blended-table allocate/copy, lodInfo store,
    /// bank compile via both slot paths; free of the temporary table (null/non-null);
    /// rest-matrix combine and inverse normalisation; final TextureRefs (count 0 and >0,
    /// unaligned 0xc copies, AllowVariance on skips it). Not reached: event back-edge checks
    /// (no cycles due at 60 Hz), non-returning callee unwinds (the boundary fakes return),
    /// and VU0/FPU register leftovers are not compared.
    #[test]
    fn rider_model_setup_boundary() {
        boundary_mapped(
            old_setup,
            new_setup,
            200,
            &|c, seed| {
                let _ = prepare(c, seed);
            },
            fakes::kernel_map,
            &[(SP - 0x31c0)..(SP - 0x1000)],
        );
    }
}

//! `animmodel_2` (misc), native (cluster n32, list `list-n32-misc-animmodel-2`):
//! `RiderModel_Setup` (0x0030dbd0, DevvyDont: `cAnimModel_compile`), the rider model
//! post-load compile.
//!
//! The model (`cAnimModel`), its parts, each part's LOD refs and the part index are the typed
//! values of `ssx3_game_base::anim_model` (read and changed through `read_model`/`with_model`,
//! `read_record`/`with_record`, `set_part_slot`); the per-bone arrays are the typed arrays of
//! `ssx3_game_animation::animmodel`. The parts array is released before the raw record copy of
//! the shrink and before `qsort`; the model's texture file words are lent to `SetShapeBanks`.
//! A part, ref or part-index slot past its array halts with a message. The per-part bone
//! tables and the shared graphics object stay in guest RAM at their real layouts (named
//! offsets below). Every call into code that is still
//! register-level goes through `gcall` by address with whole 64-bit lanes (the graphics manager's
//! two vtable slots are read as gcc 2.9x `{ short delta; short; u32 fn }` entries and the adjusted
//! `this` is passed). The stack scratch the old frame handed to callees (the name word at
//! `sp+0`, the `0x3000`-byte blended-matrix buffer at `sp+0x10`, and the count word at
//! `sp+0x30f0`) is lent (`scratch::lend`) at the old `0x31c0` bytes and offsets; other matrices
//! and counters (the bone total, the matrix array size) are Rust values.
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

#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
#[cfg(test)]
const QSORT: u32 = 0x0041_8ef8;
use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::ps2f::VuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{
    BoneChannelIndex, BoneMatrix, set_skel_bone, set_skel_matrix,
};
use ssx3_game_base::anim_model::{
    LodRef, ModelPart, read_model, read_record, set_part_slot, with_model, with_record,
};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

/// Read a field of part `i` of the parts array (halts when the array or the part is missing).
macro_rules! part {
    ($c:expr, $parts:expr, $i:expr, $f:expr) => {
        match read_record::<ModelPart, _>($c, $parts, $i, $f) {
            Some(v) => v,
            None => return halt($c, "RiderModel_Setup: part past the parts array"),
        }
    };
}

/// Change part `i` of the parts array (halts when the array or the part is missing).
macro_rules! part_mut {
    ($c:expr, $parts:expr, $i:expr, $f:expr) => {
        match with_record::<ModelPart, _>($c, $parts, $i, $f) {
            Some(v) => v,
            None => return halt($c, "RiderModel_Setup: part past the parts array"),
        }
    };
}

/// Read a field of LOD ref `i` of a slot's refs array (halts when it is missing).
macro_rules! lref {
    ($c:expr, $refs:expr, $i:expr, $f:expr) => {
        match read_record::<LodRef, _>($c, $refs, $i, $f) {
            Some(v) => v,
            None => return halt($c, "RiderModel_Setup: LOD ref past its array"),
        }
    };
}

/// Change LOD ref `i` of a slot's refs array (halts when it is missing).
macro_rules! lref_mut {
    ($c:expr, $refs:expr, $i:expr, $f:expr) => {
        match with_record::<LodRef, _>($c, $refs, $i, $f) {
            Some(v) => v,
            None => return halt($c, "RiderModel_Setup: LOD ref past its array"),
        }
    };
}

// --- Guest functions still called by address. --------------------------------------------------

#[cfg(test)]
const MEM_SET: u32 = 0x003e_6448;
#[cfg(test)]
const MEM_COPY: u32 = 0x003e_6574;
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

/// `cAnimModel` fields the code hands to a callee or reads through the typed arrays' helpers.
const MODEL_SKEL_MATRICES: u32 = 0x30;
const MODEL_SKEL_MATRICES_SCALED: u32 = 0x34;
const MODEL_TEXTURE_FILES: u32 = 0x64;

/// `sAnimModelPart` size.
const PART_STRIDE: u32 = 0x58;

/// `tMdfBone` (0x50): parent id at +0x12, channel flags at +0x14, offset/rotation quads.
const NODE_PARENT: u32 = 0x12;
const NODE_FLAGS: u32 = 0x14;
const NODE_OFFSET: u32 = 0x20;
/// The old frame: the callees' name word at `+0`, blended-matrix slots at `+0x10`, count word at
/// `+0x30f0`.
const FRAME_SIZE: u32 = 0x31c0;
const NODE_QUAT: u32 = 0x30;
const NODE_STRIDE: u32 = 0x50;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

/// The part's morph weights pointer: none (0) below a morph index of 0.
fn morph_weights(c: &mut Cpu, this: u32, morph_index: i32, morph_offset: i32) -> u32 {
    if morph_index < 0 {
        0
    } else {
        let channels = read_model(c, this, |m| m.morph_channels);
        channels.wrapping_add((morph_offset as u32).wrapping_shl(2))
    }
}

/// The model's texture file `i` (`None` past its list).
fn texture_file(c: &mut Cpu, this: u32, i: u32) -> Option<u32> {
    read_model(c, this, |m| m.texture_files.get(i as usize).copied())
}

/// The identity matrix source (`MATRIX_SRC`, 16 words).
fn matrix_words(c: &mut Cpu) -> BoneMatrix {
    std::array::from_fn(|k| c.bus.read32(MATRIX_SRC.wrapping_add(4 * k as u32)))
}

/// Halt with `msg`: a typed array of the model is missing or too short.
fn halt(c: &mut Cpu, msg: &str) -> R<()> {
    (c.hooks.fatal)(c, 0x0030_dbd0, msg);
    Ok(())
}

/// A bone matrix or skeleton array is missing or too short: halt.
fn skeleton_missing(c: &mut Cpu) -> R<()> {
    halt(
        c,
        "RiderModel_Setup: skeleton array missing or bone past its block",
    )
}

// --- RiderModel_Setup (0x0030dbd0). ------------------------------------------------------------

/// `void RiderModel_Setup(cAnimModel* self, int allowVariance)` (0x30dbd0): finish a rider
/// model after its parts were loaded. See the module comment for the exact native mapping.
pub fn rider_model_setup(c: &mut Cpu, this_full: u64, allow_variance: u32) -> R<()> {
    let this = this_full as u32;
    // The callees' buffers keep the old frame's size and offsets: the blended-matrix copy reads
    // slot bytes the compile callee never wrote, at their old addresses.
    lend(c, FRAME_SIZE, |c, frame| {
        with_model(c, this, |m| m.allow_variance = allow_variance as i32);
        let out_count = frame.wrapping_add(0x30f0);
        let slots = frame.wrapping_add(0x10);

        // --- Shrink the part array to its count when count < capacity. -----------------------
        {
            let (count, cap, old_parts) =
                read_model(c, this, |m| (m.num_parts, m.max_parts, m.parts));
            if count < cap {
                let size = count.wrapping_mul(PART_STRIDE as i32) as u32;
                let new_parts = ssx3_game_mem::allocate::call_operator_new_named_a(
                    c,
                    size,
                    TAG_MODEL_REFS,
                    0,
                    0,
                )?;
                let cnt = read_model(c, this, |m| m.num_parts);
                with_model(c, this, |m| m.parts = new_parts);
                if cnt > 0 {
                    // The records move as raw bytes: the old array is written back and dropped.
                    if old_parts != 0 {
                        c.release_object(old_parts);
                    }
                    let mut i: u32 = 0;
                    let mut offset: u32 = 0;
                    loop {
                        let next_i = i.wrapping_add(1);
                        let mut src = old_parts.wrapping_add(offset);
                        let mut dst = new_parts.wrapping_add(offset);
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
                        let new_count = read_model(c, this, |m| m.num_parts);
                        if (next_i as i32) < new_count {
                            i = next_i;
                            offset = i.wrapping_mul(PART_STRIDE);
                        } else {
                            break;
                        }
                    }
                }
                with_model(c, this, |m| m.max_parts = m.num_parts);
                if old_parts != 0 {
                    ssx3_game_mem::delete::call_ea_mem_free_a(c, old_parts)?;
                }
            }
        }

        // --- Sort parts, size the index tables, assign bone/morph ranges. ---------------------
        let mut total_bits: u32 = 0;
        let mut morph_sum: u64 = 0;
        let (qsort_parts, qsort_count) = read_model(c, this, |m| (m.parts, m.num_parts));
        // The sort moves whole records through the pointer.
        c.release_object(qsort_parts);
        crate::misc_14::call_libc_qsort(
            c,
            qsort_parts,
            qsort_count as u32,
            PART_STRIDE,
            RIDER_MODEL_COMPARE_INT,
        )?;
        let (count_after_sort, parts_after_sort) = read_model(c, this, |m| (m.num_parts, m.parts));
        let last = (count_after_sort as u32).wrapping_sub(1);
        let max_part_index = part!(c, parts_after_sort, last, |p| p.id);
        with_model(c, this, |m| m.max_part_index = max_part_index);
        let first_size = (max_part_index as u32).wrapping_add(1).wrapping_shl(2);
        let tbl = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            first_size,
            TAG_PART_BONE_OFFSET,
            ALLOC_FLAGS_PART_BONE_OFFSET,
            0,
        )?;
        let first_set_size = (read_model(c, this, |m| m.max_part_index) as u32)
            .wrapping_add(1)
            .wrapping_shl(2);
        ssx3_game_libc::mem::call_ea_mem_set(c, tbl, u32::MAX, first_set_size)?;
        let second_max = read_model(c, this, |m| m.max_part_index) as u32;
        let second_size = second_max.wrapping_add(1).wrapping_shl(2);
        let part_index = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            second_size,
            TAG_PART_MODEL_OFFSET,
            0,
            0,
        )?;
        with_model(c, this, |m| m.part_index = part_index);
        let third_size = (read_model(c, this, |m| m.max_part_index) as u32)
            .wrapping_add(1)
            .wrapping_shl(2);
        ssx3_game_libc::mem::call_ea_mem_set(c, part_index, u32::MAX, third_size)?;

        let part_count = read_model(c, this, |m| m.num_parts);
        if part_count > 0 {
            let mut sorted_index: u32 = 0;
            let mut morph_index: u32 = 0;
            loop {
                let parts = read_model(c, this, |m| m.parts);
                let bit_off = total_bits;
                let t4 = total_bits;
                let (part_id, num_bones, nm) = part!(c, parts, sorted_index, |p| (
                    p.id,
                    p.num_bones,
                    p.num_morph_targs
                ));
                let v1 = sx((0x40u32)
                    .wrapping_sub(bit_off)
                    .wrapping_sub(num_bones as u32));
                let v0 = sx((0x40u32).wrapping_sub(num_bones as u32));
                let mut mask = u64::MAX << ((v1 as u32) & 63);
                mask >>= (v0 as u32) & 63;
                mask <<= t4 & 63;
                let morph_offset = morph_sum as u32 as i32;
                let new_morph_index = if nm <= 0 { -1 } else { morph_index as i32 };
                part_mut!(c, parts, sorted_index, |p| {
                    p.mask = mask;
                    p.first_bone = t4 as i32;
                    p.morph_offset = morph_offset;
                    p.morph_index = new_morph_index;
                });
                let off_now = total_bits;
                c.sw(
                    tbl.wrapping_add((part_id as u32).wrapping_shl(2)),
                    off_now as u64,
                );
                total_bits = off_now.wrapping_add(num_bones as u32);
                if !set_part_slot(c, part_index, part_id as u32, sorted_index as i32) {
                    return halt(c, "RiderModel_Setup: part number past the part index");
                }
                morph_sum = sx((morph_sum as u32).wrapping_add(nm as u32));
                if nm > 0 {
                    morph_index = morph_index.wrapping_add(1);
                }
                sorted_index = sorted_index.wrapping_add(1);
                let cnt = read_model(c, this, |m| m.num_parts);
                if (sorted_index as i32) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Total mask at +0x150 (and the morphology bit in each part mask). ----------------
        with_model(c, this, |m| m.mask = 0);
        let size_matrices = total_bits.wrapping_shl(6);
        let s2 = total_bits.wrapping_shl(5);
        let s3 = total_bits.wrapping_shl(4);
        let s4 = total_bits.wrapping_shl(2);
        let mask_count = read_model(c, this, |m| m.num_parts);
        if mask_count > 0 {
            let mut a3: u32 = 0;
            loop {
                let parts = read_model(c, this, |m| m.parts);
                let total = total_bits;
                let part_mask = part_mut!(c, parts, a3, |p| {
                    if p.num_morph_targs != 0 {
                        let shift = total.wrapping_add(p.morph_index as u32) & 63;
                        p.mask |= 1u64 << shift;
                    }
                    p.mask
                });
                a3 = a3.wrapping_add(1);
                let cnt = with_model(c, this, |m| {
                    m.mask |= part_mask;
                    m.num_parts
                });
                if (a3 as i32) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Allocate and initialise the matrix/bone arrays. ---------------------------------
        with_model(c, this, |m| {
            m.anim_min_parts_mask = 0;
            m.num_bones = total_bits as i32;
        });
        let skel = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            size_matrices,
            TAG_SKEL_MATRICES,
            0,
            0,
        )?;
        with_model(c, this, |m| m.skel_matrices = skel);
        let skel_scaled = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            size_matrices,
            TAG_SKEL_MATRICES,
            0,
            0,
        )?;
        with_model(c, this, |m| m.skel_matrices_scaled = skel_scaled);
        let bones =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, s2, TAG_SKEL_POSES, 0, 0)?;
        with_model(c, this, |m| m.bones = bones);
        let total_bits_loop = total_bits as i32 as i64;
        if total_bits_loop > 0 {
            let mut i: u32 = 0;
            loop {
                // The identity matrix into both bone matrix arrays, the identity bone into the
                // skeleton (the typed arrays; a writer adopts them).
                let identity = matrix_words(c);
                let mut bone_rec = [0u32; 8];
                for (k, w) in bone_rec.iter_mut().enumerate() {
                    *w = c.bus.read32(BONE_SRC.wrapping_add(4 * k as u32));
                }
                if !set_skel_matrix(c, this, MODEL_SKEL_MATRICES, i, identity) {
                    return skeleton_missing(c);
                }
                let identity = matrix_words(c);
                if !set_skel_matrix(c, this, MODEL_SKEL_MATRICES_SCALED, i, identity) {
                    return skeleton_missing(c);
                }
                if !set_skel_bone(c, this, i, bone_rec) {
                    return skeleton_missing(c);
                }
                i = i.wrapping_add(1);
                let tb = total_bits as i32 as i64;
                if (sx(i) as i64) < tb {
                    continue;
                } else {
                    break;
                }
            }
        }

        let local_pos =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, s3, TAG_BONE_OFFSET, 0, 0)?;
        with_model(c, this, |m| m.local_pos = local_pos);
        let local_rot =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, s3, TAG_BONE_QUATERNION, 0, 0)?;
        with_model(c, this, |m| m.local_rot = local_rot);
        let bone_channel = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            s4,
            TAG_BONE_CHANNEL_OFFSET,
            0,
            0,
        )?;
        with_model(c, this, |m| m.bone_channel_index = bone_channel);

        // --- Per-bone channel offsets from the bone records' flag bits. ----------------------
        let channel_part_count = read_model(c, this, |m| m.num_parts);
        if channel_part_count > 0 {
            let mut part_idx: u32 = 0;
            let mut t1: u32 = 0;
            loop {
                let next_idx = part_idx.wrapping_add(1);
                let parts = read_model(c, this, |m| m.parts);
                let (num_bones, bone_names, first_bone) = part!(c, parts, part_idx, |p| (
                    p.num_bones,
                    p.bone_names,
                    p.first_bone as u32
                ));
                if num_bones > 0 {
                    let mut flags_ptr = bone_names.wrapping_add(NODE_FLAGS);
                    let mut j: u32 = 0;
                    loop {
                        let a2 = t1.wrapping_add(3);
                        let idx = first_bone.wrapping_add(j);
                        j = j.wrapping_add(1);
                        let more_bone = (j as i32) < num_bones;
                        let stored = c
                            .array::<BoneChannelIndex>(bone_channel)
                            .map(|a| a.set(idx, t1));
                        if stored != Some(true) {
                            return halt(c, "RiderModel_Setup: bone channel offset past its block");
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
                let cnt = read_model(c, this, |m| m.num_parts);
                if (part_idx as i32) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        if morph_sum != 0 {
            let size = (morph_sum as u32).wrapping_shl(2);
            let morph = ssx3_game_mem::allocate::call_operator_new_named_a(
                c,
                size,
                TAG_MORPH_CHANNELS,
                0,
                0,
            )?;
            with_model(c, this, |m| m.morph_channels = morph);
        }

        // --- Register shape banks and look up their texture names. --------------------------
        // Loading a texture copies its palette in 0x400-byte steps, past the end of the block it
        // lies in: the old body's parts array (with the masks above) can be the next block, so
        // its bytes are current from here on, as they were for the old body.
        let parts = read_model(c, this, |m| m.parts);
        c.sync_object(parts);
        let gp = c.g[GP][0] as u32;
        let gfx = rd32(c, gp.wrapping_add(GP_GFX));
        let num_tex_files = read_model(c, this, |m| m.num_texture_files);
        if num_tex_files > 0 {
            let files_ptr = this.wrapping_add(MODEL_TEXTURE_FILES);
            // The callee reads the model's texture file words through the pointer.
            c.lend_span(files_ptr, 4 * 50, |c| {
                ssx3_game_render::ps2graphicsman::call_ps2_graphics_man_set_shape_banks(
                    c,
                    gfx,
                    num_tex_files as u32,
                    files_ptr,
                )
            })?;
            let allow_now = read_model(c, this, |m| m.allow_variance);
            if allow_now != 0 {
                let tex_files = read_model(c, this, |m| m.num_texture_files);
                if tex_files > 0 {
                    let mut bank_idx: u32 = 0;
                    loop {
                        let next_bank = bank_idx.wrapping_add(1);
                        let Some(bank_ptr) = texture_file(c, this, bank_idx) else {
                            return halt(c, "RiderModel_Setup: texture file past the model's list");
                        };
                        let entry_count = c.lw(bank_ptr.wrapping_add(8)) as i64;
                        let mut j: u32 = 0;
                        if entry_count > 0 {
                            loop {
                                let idx = j;
                                j = j.wrapping_add(1);
                                let Some(bank) = texture_file(c, this, bank_idx) else {
                                    return halt(
                                        c,
                                        "RiderModel_Setup: texture file past the model's list",
                                    );
                                };
                                ssx3_game_fe::module_boundaries::call_shps_get_entry_name_a(
                                    c, bank, idx, frame,
                                )?;
                                ssx3_game_render::ps2graphicsman_2::call_ps2_graphics_man_get_texture_by_name(c, gfx, frame)?;
                                if (sx(j) as i64) < entry_count {
                                    continue;
                                } else {
                                    break;
                                }
                            }
                        }
                        let files_now = read_model(c, this, |m| m.num_texture_files);
                        if (next_bank as i32) < files_now {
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

        // --- Compile every part mesh for the four LOD channels. ------------------------------
        let mut lod: u32 = 0;
        loop {
            ssx3_game_render::ps2graphicsman::call_ps2_graphics_man_free_blended_matrix_history(
                c, gfx,
            )?;
            let channel = lod.wrapping_add(1);
            let li = lod as usize;
            let pcount = read_model(c, this, |m| m.num_parts);
            if pcount > 0 {
                let mut s0: u32 = 0;
                let mut allow = read_model(c, this, |m| m.allow_variance);
                loop {
                    let next_part = s0.wrapping_add(1);
                    let count_after: i32;
                    if allow == 0 {
                        let parts = read_model(c, this, |m| m.parts);
                        let (refs, mi, mo) = part!(c, parts, s0, |p| (
                            p.lods[li].refs,
                            p.morph_index,
                            p.morph_offset
                        ));
                        let (part_ptr, data_ptr) = lref!(c, refs, 0, |r| (r.part, r.data));
                        if part_ptr != 0 {
                            let weights = morph_weights(c, this, mi, mo);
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
                        count_after = read_model(c, this, |m| m.num_parts);
                    } else {
                        let refs_count = read_model(c, this, |m| m.num_lod_refs);
                        if refs_count <= 0 {
                            count_after = read_model(c, this, |m| m.num_parts);
                        } else {
                            let mut variant: u32 = 0;
                            loop {
                                let parts = read_model(c, this, |m| m.parts);
                                let (refs, mi, mo) = part!(c, parts, s0, |p| (
                                    p.lods[li].refs,
                                    p.morph_index,
                                    p.morph_offset
                                ));
                                let (part_ptr, data_ptr) =
                                    lref!(c, refs, variant, |r| (r.part, r.data));
                                if part_ptr != 0 {
                                    let weights = morph_weights(c, this, mi, mo);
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
                                    lref_mut!(c, refs, variant, |r| r.blend_entries = n as i32);
                                    if n != 0 {
                                        let size = n.wrapping_mul(0xc);
                                        let table =
                                            ssx3_game_mem::allocate::call_operator_new_named_a(
                                                c,
                                                size,
                                                TAG_BLENDED_MATRIX_TABLE,
                                                ALLOC_FLAGS_BLENDED,
                                                0,
                                            )?;
                                        lref_mut!(c, refs, variant, |r| r.blend_table = table);
                                        let size2 = n.wrapping_mul(0xc);
                                        ssx3_game_libc::mem::call_ea_mem_copy(
                                            c, table, slots, size2,
                                        )?;
                                        c.sw(out_count, 0);
                                    }
                                }
                                variant = variant.wrapping_add(1);
                                let rc = read_model(c, this, |m| m.num_lod_refs);
                                if (variant as i32) < rc {
                                    continue;
                                } else {
                                    count_after = read_model(c, this, |m| m.num_parts);
                                    break;
                                }
                            }
                        }
                    }
                    if (next_part as i32) < count_after {
                        s0 = next_part;
                        allow = read_model(c, this, |m| m.allow_variance);
                        continue;
                    } else {
                        break;
                    }
                }
            }
            let allow_end = read_model(c, this, |m| m.allow_variance);
            if allow_end == 0 {
                let n = c.lw(out_count) as u32;
                with_model(c, this, |m| m.lod_info[li][0] = n);
                if n != 0 {
                    let size = n.wrapping_mul(0xc);
                    let table = ssx3_game_mem::allocate::call_operator_new_named_a(
                        c,
                        size,
                        TAG_BLENDED_MATRIX_TABLE,
                        ALLOC_FLAGS_BLENDED,
                        0,
                    )?;
                    with_model(c, this, |m| m.lod_info[li][1] = table);
                    let size2 = n.wrapping_mul(0xc);
                    ssx3_game_libc::mem::call_ea_mem_copy(c, table, slots, size2)?;
                    c.sw(out_count, 0);
                }
            }
            ssx3_game_render::ps2graphicsman::call_ps2_graphics_man_free_blended_matrix_history(
                c, gfx,
            )?;
            lod = channel;
            if lod < 4 {
                continue;
            } else {
                break;
            }
        }

        // --- Free the temporary bone-offset table and allocate the inverse defaults. ---------
        if tbl != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, tbl)?;
        }
        let inv_size = size_matrices;
        let inv_default = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            inv_size,
            TAG_INV_DEFAULT_MATS,
            0,
            0,
        )?;
        with_model(c, this, |m| m.inv_default_matrices = inv_default);

        // --- Compose the rest-pose matrices. -------------------------------------------------
        let rest_count = read_model(c, this, |m| m.num_parts);
        if rest_count > 0 {
            let mut part_idx: u32 = 0;
            loop {
                let parts = read_model(c, this, |m| m.parts);
                let (num_bones, bone_names) =
                    part!(c, parts, part_idx, |p| (p.num_bones, p.bone_names));
                let next_part = part_idx.wrapping_add(1);
                if num_bones > 0 {
                    let mut j: u32 = 0;
                    let mut node = bone_names;
                    loop {
                        let pos = read_vec(c, node.wrapping_add(NODE_OFFSET));
                        let quat = read_vec(c, node.wrapping_add(NODE_QUAT));
                        let local = quat_pos_to_matrix(pos, quat);
                        let parent_id = c.lh(node.wrapping_add(NODE_PARENT)) as i64;
                        let parts_now = read_model(c, this, |m| m.parts);
                        let first_bone = part!(c, parts_now, part_idx, |p| p.first_bone as u32);
                        let k = first_bone.wrapping_add(j);
                        let inv_ptr = read_model(c, this, |m| m.inv_default_matrices);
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
                        let parts_after = read_model(c, this, |m| m.parts);
                        let cnt_bones = part!(c, parts_after, part_idx, |p| p.num_bones);
                        if (j as i32) < cnt_bones {
                            continue;
                        } else {
                            break;
                        }
                    }
                }
                part_idx = next_part;
                let cnt = read_model(c, this, |m| m.num_parts);
                if (part_idx as i32) < cnt {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Normalise the part matrices (transpose rotation, inverse translation). ----------
        let norm_count = total_bits as i32 as i64;
        if norm_count > 0 {
            let mut i: u32 = 0;
            loop {
                let inv_ptr = read_model(c, this, |m| m.inv_default_matrices);
                normalize_inv_matrix(c, inv_ptr.wrapping_add(i.wrapping_shl(6)));
                i = i.wrapping_add(1);
                let tb = total_bits as i32 as i64;
                if (sx(i) as i64) < tb {
                    continue;
                } else {
                    break;
                }
            }
        }

        // --- Per-bank shadow/vertex compile through the graphics vtable. --------------------
        let mut a1_count = read_model(c, this, |m| m.num_parts);
        let mut allow_banks = read_model(c, this, |m| m.allow_variance);
        let mut bank: u32 = 0;
        loop {
            let next_bank = bank.wrapping_add(1);
            let bi = bank as usize;
            if a1_count > 0 {
                let mut part_idx: u32 = 0;
                loop {
                    let next_part = part_idx.wrapping_add(1);
                    if allow_banks == 0 {
                        let parts = read_model(c, this, |m| m.parts);
                        let refs = part!(c, parts, part_idx, |p| p.lods[bi].refs);
                        let part_ptr = lref!(c, refs, 0, |r| r.part);
                        if part_ptr != 0 {
                            let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
                            let delta =
                                c.lh(vt.wrapping_add(VT_INIT_CHAR_MODEL_PART)) as i32 as u32;
                            let func = rd32(c, vt.wrapping_add(VT_INIT_CHAR_MODEL_PART + 4));
                            let this_arg = gfx.wrapping_add(delta);
                            let (num, table) =
                                read_model(c, this, |m| (m.lod_info[bi][0], m.lod_info[bi][1]));
                            gcall(c, func, [this_arg, part_ptr, num, table, 0])?;
                        }
                        a1_count = read_model(c, this, |m| m.num_parts);
                    } else {
                        let refs_count = read_model(c, this, |m| m.num_lod_refs);
                        if refs_count <= 0 {
                            a1_count = read_model(c, this, |m| m.num_parts);
                        } else {
                            let mut variant: u32 = 0;
                            loop {
                                let parts = read_model(c, this, |m| m.parts);
                                let refs = part!(c, parts, part_idx, |p| p.lods[bi].refs);
                                let (part_ptr, num, table) = lref!(c, refs, variant, |r| (
                                    r.part,
                                    r.blend_entries as u32,
                                    r.blend_table
                                ));
                                if part_ptr != 0 {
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
                                let rc = read_model(c, this, |m| m.num_lod_refs);
                                if (variant as i32) < rc {
                                    continue;
                                } else {
                                    a1_count = read_model(c, this, |m| m.num_parts);
                                    break;
                                }
                            }
                        }
                    }
                    allow_banks = read_model(c, this, |m| m.allow_variance);
                    if (next_part as i32) < a1_count {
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
            with_model(c, this, |m| m.num_texture_refs = count_lw as u32 as i32);
            let size = (count_lw as i32).wrapping_mul(0xc) as u32;
            let refs = ssx3_game_mem::allocate::call_operator_new_named_a(
                c,
                size,
                TAG_TEXTURE_REFS,
                0,
                0,
            )?;
            let n = with_model(c, this, |m| {
                m.texture_refs = refs;
                m.num_texture_refs
            });
            if n > 0 {
                let mut src = gfx.wrapping_add(GFX_TEXTURE_REFS);
                let mut off: u32 = 0;
                let mut idx: u32 = 0;
                loop {
                    let (dst_base, count_now) =
                        read_model(c, this, |m| (m.texture_refs, m.num_texture_refs));
                    let dst = dst_base.wrapping_add(off);
                    idx = idx.wrapping_add(1);
                    let v = crate::guest::Addr(src).read_u64_unaligned(c);
                    let third = c.lw(src.wrapping_add(8));
                    crate::guest::Addr(dst).write_u64_unaligned(c, v);
                    off = off.wrapping_add(0xc);
                    c.sw(dst.wrapping_add(8), third);
                    src = src.wrapping_add(0xc);
                    if (idx as i32) < count_now {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, boundary_mapped, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, put_vec};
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

    /// The model and part offsets the fixture writes raw.
    const MODEL_MAX_PARTS: u32 = 0x00;
    const MODEL_NUM_LOD_REFS: u32 = 0x04;
    const MODEL_NUM_PARTS: u32 = 0x08;
    const MODEL_PARTS: u32 = 0x0c;
    const MODEL_NUM_TEXTURE_FILES: u32 = 0x60;
    const PART_ID: u32 = 0x00;
    const PART_LOD_REFS: u32 = 0x1c;
    const PART_BONE_NAMES: u32 = 0x38;
    const PART_NUM_BONES: u32 = 0x44;
    const PART_NUM_MORPH_TARGS: u32 = 0x4c;
    const REF_PART: u32 = 0x0;
    const REF_DATA: u32 = 0x4;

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
                    if matches!(
                        a1,
                        TAG_BONE_CHANNEL_OFFSET
                            | TAG_SKEL_MATRICES
                            | TAG_SKEL_POSES
                            | TAG_MODEL_REFS
                            | TAG_PART_MODEL_OFFSET
                    ) {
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
                        return fall_back(c);
                    }
                    fake_body(c, $addr);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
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

        // The part count is at least one: the old body reads the last part's id for the
        // highest part number, which no model without parts has.
        let count: u32 = 1 + (seed / 4) % 4;
        let delta = (seed / 20) % 3;
        let cap = count + delta;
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

        let parts_ptr = PARTS;
        c.note_block(PARTS, cap * PART_STRIDE);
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
                c.note_block(table, 0x40);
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
        put32(c, CTRL_ZERO_TBL, 0);
        put32(c, CTRL_V109, 0);
        put32(c, CTRL_JOURNAL, JOURNAL);

        c.g[A0][0] = sx(MODEL);
        c.g[A1][0] = allow as u64;
        r
    }

    /// `RiderModel_Setup`. Branches reached: shrink path (count < capacity, chunk copy 0x58) and no-shrink (count >= capacity);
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

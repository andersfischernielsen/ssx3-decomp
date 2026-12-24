//! `railmodifier_10` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-10`): `cRollerModifier::updateMOI` (the world-space inverse
//! inertia update) and `cTexFlipModifier::setupTexFlip` (the texture-flip material setup).
//!
//! The roller body keeps its guest object layout: the pose quaternion at `+0x40`, the body inverse
//! inertia block at `+0x280` and the world inverse inertia block at `+0x80`. The
//! quaternion-to-matrix step runs on [`VuF32`] in the old VU0 macro instruction order and leaves
//! the old VF/ACC scratch state in the shared VU0 through `ps2f::vu0_scratch`; the 3x3 products
//! run on [`FpuF32`] with the old multiply/add order.
//!
//! The texture-flip setup keeps its selector/material layout (`index +0x14`, `owner +0x18`,
//! `count +0x1c`, `numTexFlipMaterials +0x20`, `blockNumMaterials +0x24`, `src +0x28`, `out +0x48`
//! with 0x14-byte records). Calls into code that is still register-level stay `call_full` calls by
//! address with whole 64-bit argument lanes (same-unit calls included, so the call logs match the
//! generated bodies): `TexFlipModifier_SetFrame` (0x35f378) and `MEM_fill` (0x3e6448). The
//! original -1 fill of record 0's slots 1..3 for every flipping material is kept, as are the
//! reads of the selector fields after the calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them, VU0 MAC/clip flags, FPU scratch leftovers, and
//! event back-edge delivery timing (native code charges no cycles; the 60 Hz fixtures never
//! make an event due). Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const TEX_FLIP_SET_FRAME: u32 = 0x0035_f378;
const MEM_FILL: u32 = 0x003e_6448;

// --- Guest data and object field offsets. ------------------------------------------------------

/// `cRollerModifier` body fields.
const ROLLER_QUAT: u32 = 0x40;
const ROLLER_INV_I_WORLD: u32 = 0x80;
const ROLLER_INV_I_BODY: u32 = 0x280;

/// `sRailSelF218` / `sRailItemF218` / `sRailOutF218` fields.
const SEL_INDEX: u32 = 0x14;
const SEL_OWNER: u32 = 0x18;
const SEL_COUNT: u32 = 0x1c;
const SEL_NUM_TEX_FLIP_MATERIALS: u32 = 0x20;
const SEL_BLOCK_NUM_MATERIALS: u32 = 0x24;
const SEL_SRC: u32 = 0x28;
const SEL_OUT: u32 = 0x48;
const SEL_OUT_STRIDE: u32 = 0x14;
const SEL_OUT_FIELD_C: u32 = 0x0c;
const ITEM_FIELD_C: u32 = 0x0c;
const ITEM_DATA: u32 = 0x10;
const OWNER_LIST: u32 = 0x94;
const LIST_COUNT: u32 = 0x00;
const LIST_ITEMS: u32 = 0x04;
const BLOCK_BYTES: u64 = 0xc4;

/// Loop back-edge heads of `TexFlipModifier_Init` (the generated event resume points).
const TEX_FLIP_FIRST_LOOP_HEAD: u32 = 0x0035_f250;
const TEX_FLIP_SLOT_LOOP_HEAD: u32 = 0x0035_f308;
const TEX_FLIP_MATERIAL_LOOP_HEAD: u32 = 0x0035_f2c0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn leave_vf(c: &mut Cpu, reg: usize, dest: u8, v: V4) {
    vu0_scratch::set_vf(c, reg, dest, as_vec4(v));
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

// --- RollerModifier_UpdateInertia (0x0035e248). -----------------------------------------------

/// Small VU0 macro-mode register state for the quaternion-to-matrix sequence: lane masks use the
/// VU destination order (x = 8, y = 4, z = 2, w = 1), and writes touch only the masked lanes.
struct VuRegs {
    vf: [V4; 13],
    acc: V4,
}

impl VuRegs {
    fn new(c: &mut Cpu) -> VuRegs {
        let mut vf = [[VuF32::ZERO; 4]; 13];
        for (r, slot) in vf.iter_mut().enumerate() {
            let raw = c.bus.plat.vf(r);
            *slot = [VuF32(raw[0]), VuF32(raw[1]), VuF32(raw[2]), VuF32(raw[3])];
        }
        let raw = c.bus.plat.acc();
        VuRegs {
            vf,
            acc: [VuF32(raw[0]), VuF32(raw[1]), VuF32(raw[2]), VuF32(raw[3])],
        }
    }

    fn vec(&self, reg: usize) -> V4 {
        self.vf[reg]
    }

    fn bc(&self, reg: usize, lane: usize) -> V4 {
        [self.vf[reg][lane]; 4]
    }

    fn write_vf(&mut self, reg: usize, dest: u8, v: V4) {
        for l in 0..4 {
            if dest & (8 >> l) != 0 {
                self.vf[reg][l] = v[l];
            }
        }
    }

    fn write_acc(&mut self, dest: u8, v: V4) {
        for l in 0..4 {
            if dest & (8 >> l) != 0 {
                self.acc[l] = v[l];
            }
        }
    }

    fn add(&mut self, dest: u8, fd: usize, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| self.vf[fs][l] + src[l]);
        self.write_vf(fd, dest, r);
    }

    fn sub(&mut self, dest: u8, fd: usize, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| self.vf[fs][l] - src[l]);
        self.write_vf(fd, dest, r);
    }

    fn mul(&mut self, dest: u8, fd: usize, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| self.vf[fs][l] * src[l]);
        self.write_vf(fd, dest, r);
    }

    fn opmula(&mut self, fs: usize, ft: usize) {
        let s = self.vf[fs];
        let t = self.vf[ft];
        let r = [s[1] * t[2], s[2] * t[0], s[0] * t[1], VuF32::ZERO];
        self.write_acc(0b1110, r);
    }

    fn madd(&mut self, dest: u8, fd: usize, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| VuF32::madd(self.acc[l], self.vf[fs][l], src[l]));
        self.write_vf(fd, dest, r);
    }

    fn msub(&mut self, dest: u8, fd: usize, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| VuF32::msub(self.acc[l], self.vf[fs][l], src[l]));
        self.write_vf(fd, dest, r);
    }

    fn adda(&mut self, dest: u8, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| self.vf[fs][l] + src[l]);
        self.write_acc(dest, r);
    }

    fn suba(&mut self, dest: u8, fs: usize, src: V4) {
        let r: V4 = std::array::from_fn(|l| self.vf[fs][l] - src[l]);
        self.write_acc(dest, r);
    }
}

/// `void cRollerModifier_updateMOI(cRollerModifier* self)` (0x35e248): turn the pose quaternion
/// (`+0x40`) into the rotation matrix `M` and store `M^T * (InvBodyMOI * M)` as the rigid body's
/// world-space inverse inertia (`+0x80`); `InvBodyMOI` is the 3x3 block at `+0x280`.
pub fn roller_modifier_update_inertia(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;

    // Quaternion-to-matrix on VU0 (the old `lqc2` + 27 macro ops, in order).
    let mut vu = VuRegs::new(c);
    vu.vf[4] = rdq(c, this.wrapping_add(ROLLER_QUAT));

    let src = vu.bc(0, 3);
    vu.add(0b1110, 1, 0, src);
    let src = vu.vec(4);
    vu.add(0b1110, 5, 4, src);
    let src = vu.vec(10);
    vu.sub(0b0001, 10, 10, src);
    let src = vu.vec(11);
    vu.sub(0b0001, 11, 11, src);
    let src = vu.vec(12);
    vu.sub(0b0001, 12, 12, src);
    let src = vu.vec(4);
    vu.mul(0b1110, 6, 5, src);
    let src = vu.bc(4, 3);
    vu.mul(0b1110, 7, 5, src);
    vu.opmula(5, 4);
    let src = vu.vec(0);
    vu.madd(0b1110, 8, 0, src);
    let src = vu.bc(6, 1);
    vu.suba(0b1000, 1, src);
    let src = vu.bc(6, 2);
    vu.msub(0b1000, 10, 1, src);
    let src = vu.bc(6, 2);
    vu.suba(0b0100, 1, src);
    let src = vu.bc(6, 0);
    vu.msub(0b0100, 11, 1, src);
    let src = vu.bc(6, 0);
    vu.suba(0b0010, 1, src);
    let src = vu.bc(6, 1);
    vu.msub(0b0010, 12, 1, src);
    let src = vu.bc(8, 2);
    vu.adda(0b0100, 0, src);
    let src = vu.bc(7, 2);
    vu.madd(0b0100, 10, 1, src);
    let src = vu.bc(8, 0);
    vu.adda(0b0010, 0, src);
    let src = vu.bc(7, 0);
    vu.madd(0b0010, 11, 1, src);
    let src = vu.bc(8, 0);
    vu.adda(0b0100, 0, src);
    let src = vu.bc(7, 0);
    vu.msub(0b0100, 12, 1, src);
    let src = vu.bc(8, 1);
    vu.adda(0b0010, 0, src);
    let src = vu.bc(7, 1);
    vu.msub(0b0010, 10, 1, src);
    let src = vu.bc(8, 2);
    vu.adda(0b1000, 0, src);
    let src = vu.bc(7, 2);
    vu.msub(0b1000, 11, 1, src);
    let src = vu.bc(8, 1);
    vu.adda(0b1000, 0, src);
    let src = vu.bc(7, 1);
    vu.madd(0b1000, 12, 1, src);

    // Publish the old VU0 scratch state (the lanes each instruction wrote).
    leave_vf(c, 1, 0b1110, vu.vf[1]);
    leave_vf(c, 4, 0b1111, vu.vf[4]);
    leave_vf(c, 5, 0b1110, vu.vf[5]);
    leave_vf(c, 6, 0b1110, vu.vf[6]);
    leave_vf(c, 7, 0b1110, vu.vf[7]);
    leave_vf(c, 8, 0b1110, vu.vf[8]);
    leave_vf(c, 10, 0b1111, vu.vf[10]);
    leave_vf(c, 11, 0b1111, vu.vf[11]);
    leave_vf(c, 12, 0b1111, vu.vf[12]);
    vu0_scratch::set_acc(c, 0b1110, as_vec4(vu.acc));

    // The rotation matrix M (vf10/vf11/vf12 rows) and its transpose T = M^T.
    let m00 = FpuF32(vu.vf[10][0].0);
    let m01 = FpuF32(vu.vf[10][1].0);
    let m02 = FpuF32(vu.vf[10][2].0);
    let m10 = FpuF32(vu.vf[11][0].0);
    let m11 = FpuF32(vu.vf[11][1].0);
    let m12 = FpuF32(vu.vf[11][2].0);
    let m20 = FpuF32(vu.vf[12][0].0);
    let m21 = FpuF32(vu.vf[12][1].0);
    let m22 = FpuF32(vu.vf[12][2].0);

    let t00 = m00;
    let t01 = m10;
    let t02 = m20;
    let t10 = m01;
    let t11 = m11;
    let t12 = m21;
    let t20 = m02;
    let t21 = m12;
    let t22 = m22;

    // InvBodyMOI (`self + 0x280`, row-major).
    let i00 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY));
    let i01 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x04));
    let i02 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x08));
    let i10 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x0c));
    let i11 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x10));
    let i12 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x14));
    let i20 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x18));
    let i21 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x1c));
    let i22 = rd_f32(c, this.wrapping_add(ROLLER_INV_I_BODY + 0x20));

    // R = InvBodyMOI * M, in the old FPU multiply/add order per element.
    let r00 = (m00 * i00 + m10 * i01) + m20 * i02;
    let r01 = (m01 * i00 + m11 * i01) + m21 * i02;
    let r02 = (m02 * i00 + m12 * i01) + m22 * i02;
    let r10 = (m00 * i10 + m10 * i11) + m20 * i12;
    let r11 = (m01 * i10 + m11 * i11) + m21 * i12;
    let r12 = (m02 * i10 + m12 * i11) + m22 * i12;
    let r20 = (m00 * i20 + m10 * i21) + m20 * i22;
    let r21 = (m01 * i20 + m11 * i21) + m21 * i22;
    let r22 = (m02 * i20 + m12 * i21) + m22 * i22;

    // InvIWorld = T * R = M^T * (InvBodyMOI * M), in the old FPU order per element.
    let o00 = (r00 * t00 + r10 * t01) + r20 * t02;
    let o01 = (r01 * t00 + r11 * t01) + r21 * t02;
    let o02 = (r02 * t00 + r12 * t01) + r22 * t02;
    let o10 = (r00 * t10 + r10 * t11) + r20 * t12;
    let o11 = (r01 * t10 + r11 * t11) + r21 * t12;
    let o12 = (r02 * t10 + r12 * t11) + r22 * t12;
    let o20 = (r00 * t20 + r10 * t21) + r20 * t22;
    let o21 = (r01 * t20 + r11 * t21) + r21 * t22;
    let o22 = (r02 * t20 + r12 * t21) + r22 * t22;

    let out = [o00, o01, o02, o10, o11, o12, o20, o21, o22];
    for (k, v) in out.into_iter().enumerate() {
        wr_f32(c, this.wrapping_add(ROLLER_INV_I_WORLD + 4 * k as u32), v);
    }
}

// --- TexFlipModifier_Init (0x0035f218). --------------------------------------------------------

/// `void TexFlipModifier_Init(cTexFlipModifier* self)` (0x35f218): read the instance's material
/// list, take `numTexFlipMaterials` from the first material with a flip table, select the current
/// frame, clear the 0xc4-byte material block, then fill the source pointers and 0x14-byte output
/// records for each material that has a flip table (and point the rest straight at the material).
pub fn tex_flip_modifier_init(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(SEL_NUM_TEX_FLIP_MATERIALS), 0);

    let owner = c.lw(this.wrapping_add(SEL_OWNER)) as u32;
    let list = c.lw(owner.wrapping_add(OWNER_LIST)) as u32;
    let count = c.lw(list.wrapping_add(LIST_COUNT));
    c.sw(this.wrapping_add(SEL_COUNT), count);
    if (count as i64) > 0 {
        let mut i: u32 = 0;
        let mut slot = c.lw(owner.wrapping_add(OWNER_LIST)) as u32;
        loop {
            let item = c.lw(slot.wrapping_add(LIST_ITEMS)) as u32;
            let data = c.lw(item.wrapping_add(ITEM_DATA));
            if data != 0 {
                let table = c.lw(data as u32);
                c.sw(this.wrapping_add(SEL_NUM_TEX_FLIP_MATERIALS), table);
                break;
            }
            let count_now = c.lw(this.wrapping_add(SEL_COUNT)) as i64;
            if event_due(c) {
                deliver_event_here(c, TEX_FLIP_FIRST_LOOP_HEAD);
            }
            i = i.wrapping_add(1);
            let more = (i as i32 as i64) < count_now;
            if !more {
                break;
            }
            let owner_now = c.lw(this.wrapping_add(SEL_OWNER)) as u32;
            slot =
                (c.lw(owner_now.wrapping_add(OWNER_LIST)) as u32).wrapping_add(i.wrapping_shl(2));
        }
    }

    let index = c.lw(this.wrapping_add(SEL_INDEX));
    call_full(c, TEX_FLIP_SET_FRAME, [self_full, index, 0, 0, 0, 0, 0, 0])?;

    let block = sx(this.wrapping_add(SEL_BLOCK_NUM_MATERIALS));
    call_full(c, MEM_FILL, [block, 0, BLOCK_BYTES, 0, 0, 0, 0, 0])?;

    let count = c.lw(this.wrapping_add(SEL_COUNT));
    c.sw(this.wrapping_add(SEL_BLOCK_NUM_MATERIALS), count);
    if (count as i64) <= 0 {
        return Ok(());
    }

    let mut i: u32 = 0;
    let mut owner = c.lw(this.wrapping_add(SEL_OWNER)) as u32;
    loop {
        let slot = (c.lw(owner.wrapping_add(OWNER_LIST)) as u32).wrapping_add(i.wrapping_shl(2));
        let item = c.lw(slot.wrapping_add(LIST_ITEMS));
        let item_addr = item as u32;
        let data = c.lw(item_addr.wrapping_add(ITEM_DATA));
        let next = i.wrapping_add(1);
        if data != 0 {
            let src_addr = this.wrapping_add(SEL_SRC).wrapping_add(i.wrapping_mul(4));
            let out_addr = this
                .wrapping_add(SEL_OUT)
                .wrapping_add(i.wrapping_mul(SEL_OUT_STRIDE));
            c.sw(src_addr, sx(out_addr));
            let f_c = c.lw(item_addr.wrapping_add(ITEM_FIELD_C));
            c.sw(out_addr.wrapping_add(SEL_OUT_FIELD_C), f_c);

            // The original fills slots 1..3 of record 0 for every flipping material.
            let mut slot_ptr = this.wrapping_add(SEL_OUT).wrapping_add(2);
            let mut left: i32 = 2;
            loop {
                c.sh(slot_ptr, u64::MAX);
                left = left.wrapping_sub(1);
                let again = left >= 0;
                slot_ptr = slot_ptr.wrapping_add(2);
                if !again {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, TEX_FLIP_SLOT_LOOP_HEAD);
                }
            }

            let index = c.lw(this.wrapping_add(SEL_INDEX)) as u32;
            let value_addr = (data as u32)
                .wrapping_add(index.wrapping_shl(2))
                .wrapping_add(4);
            let value = c.lhu(value_addr);
            c.sh(out_addr, value);
        } else {
            let src_addr = this.wrapping_add(SEL_SRC).wrapping_add(i.wrapping_mul(4));
            c.sw(src_addr, item);
        }

        let count_now = c.lw(this.wrapping_add(SEL_COUNT)) as i64;
        let more = (next as i32 as i64) < count_now;
        if !more {
            break;
        }
        owner = c.lw(this.wrapping_add(SEL_OWNER)) as u32;
        if event_due(c) {
            deliver_event_here(c, TEX_FLIP_MATERIAL_LOOP_HEAD);
        }
        i = next;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_roller_modifier_update_inertia(c: &mut Cpu) {
    let ra = c.g[RA][0];
    roller_modifier_update_inertia(c, arg64(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_tex_flip_modifier_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_e248,
        a_roller_modifier_update_inertia,
        "RollerModifier_UpdateInertia",
    ),
    (
        0x0035_f218,
        a_tex_flip_modifier_init,
        "TexFlipModifier_Init",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_10`).
    const GATE: u32 = DATA + 0x2dc0;
    const MAGIC: u32 = 0x5e22_002d;

    /// Fixture base for this module (objects, lists, items and flip tables).
    const F: u32 = DATA + 0x6_0000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    // --- Gated fake callee. -------------------------------------------------------------------

    fn fake_set_frame(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_frame),
                ssx3_ee::s12::f_0035f378__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TEX_FLIP_SET_FRAME, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0035F378),
                fake_set_frame,
                prev_cell(fake_set_frame),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- RollerModifier_UpdateInertia (0x35e248). ---------------------------------------------
    // Straight-line body (one path; no branches, no calls): quaternion at +0x40, InvBodyMOI at
    // +0x280 and the stored InvIWorld at +0x80 are random (edge floats every fifth seed, raw bits
    // every seventh), and `self` high bits are scrambled.

    fn old_roller(c: &mut Cpu) {
        ssx3_ee::s11::f_0035e248__generated(c);
    }

    fn new_roller(c: &mut Cpu) {
        a_roller_modifier_update_inertia(c);
    }

    #[test]
    fn roller_modifier_update_inertia_boundary() {
        const ENTRY: u32 = 0x0035_e248;
        fakes::boundary_mapped(
            old_roller,
            new_roller,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F;
                fill(c, &mut r, this, 0x2c0 / 4);
                for k in 0..4u32 {
                    let w = if seed % 5 == 0 {
                        r.edge_f32()
                    } else if seed % 7 == 0 {
                        r.next_u32()
                    } else {
                        r.f32(2.0)
                    };
                    c.bus.write32(this + ROLLER_QUAT + 4 * k, w);
                }
                for k in 0..9u32 {
                    let w = if seed % 5 == 0 {
                        r.edge_f32()
                    } else if seed % 7 == 0 {
                        r.next_u32()
                    } else {
                        r.f32(2.0)
                    };
                    c.bus.write32(this + ROLLER_INV_I_BODY + 4 * k, w);
                }
                fill(c, &mut r, this + ROLLER_INV_I_WORLD, 9);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexFlipModifier_Init (0x35f218). -----------------------------------------------------
    // Branches: count <= 0, count == -1, count == 1/2/3/4; first loop finds a flip table at the
    // first item, after skipped zero-data items, and exhausts the list with no flip table; second
    // loop is skipped for non-positive counts, takes the flipping branch for one and several
    // materials (record stride, item->fC, the fixed -1 fill of record 0's slots 1..3 and the
    // lhu value at data + index*4 + 4) and the non-flipping branch (`src[i] = item`); index values
    // 0, 1, 2, 3, -1 and 5; high bits in `self`; random table/item/list values. Event back edges are
    // not reached in the 60 Hz fixtures.

    fn old_tex_flip(c: &mut Cpu) {
        ssx3_ee::s12::f_0035f218__generated(c);
    }

    fn new_tex_flip(c: &mut Cpu) {
        a_tex_flip_modifier_init(c);
    }

    #[test]
    fn tex_flip_modifier_init_boundary() {
        const ENTRY: u32 = 0x0035_f218;
        fakes::boundary(old_tex_flip, new_tex_flip, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F;
            let owner = F + 0x100;
            let list = F + 0x300;
            let items = F + 0x400;
            let data_base = F + 0x800;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, owner, 0x100 / 4);
            fill(c, &mut r, list, 0x40 / 4);
            fill(c, &mut r, items, 0x100 / 4);
            fill(c, &mut r, data_base, 0x100 / 4);

            let (count, mask) = match seed % 12 {
                0 => (0i32, 0u32),
                1 => (-1i32, 0u32),
                2 => (1i32, 0b1u32),
                3 => (2i32, 0b10u32),
                4 => (3i32, 0u32),
                5 => (2i32, 0b11u32),
                6 => (3i32, 0b101u32),
                7 => (4i32, 0b0100u32),
                8 => (1i32, 0u32),
                9 => (2i32, 0b01u32),
                10 => (3i32, 0b011u32),
                _ => (4i32, 0b1010u32),
            };
            let index = match (seed / 12) % 6 {
                0 => 0i32,
                1 => 1i32,
                2 => 2i32,
                3 => 3i32,
                4 => -1i32,
                _ => 5i32,
            };
            c.bus.write32(owner + OWNER_LIST, list);
            c.bus.write32(list + LIST_COUNT, count as u32);
            let n = if count > 0 { count as u32 } else { 0 };
            for i in 0..n {
                let item = items + 0x20 * i;
                let data = data_base + 0x40 * i;
                c.bus.write32(owner + OWNER_LIST, list);
                c.bus.write32(list + LIST_ITEMS + 4 * i, item);
                c.bus.write32(item + ITEM_FIELD_C, r.next_u32());
                if mask & (1 << i) != 0 {
                    c.bus.write32(item + ITEM_DATA, data);
                    c.bus.write32(data, r.next_u32());
                    let value_at = data
                        .wrapping_add(4)
                        .wrapping_add((index as u32).wrapping_mul(4));
                    c.bus
                        .write16(value_at, (0x1000 + 0x111 * i + (seed as u32)) as u16);
                } else {
                    c.bus.write32(item + ITEM_DATA, 0);
                }
            }
            c.bus.write32(this + SEL_OWNER, owner);
            c.bus.write32(this + SEL_INDEX, index as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

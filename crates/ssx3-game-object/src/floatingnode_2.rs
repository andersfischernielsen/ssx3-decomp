//! `floatingnode_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-floatingnode-2`): the floating node's per-frame overlap-system update.
//!
//! The floating node, its info block (bound box + radius), instance pointer and v-table stay in
//! guest RAM at their real layout and are reached through the named offsets below. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included), so the call logs match the generated bodies'. The two
//! `getRootTransform` slot calls are read fresh from the v-table each time, the info pointer is
//! re-read after both calls, and the instance pointer is read only after the new box is stored:
//! all three can be changed by the callees or by aliasing box writes.
//!
//! Floats: the box extent and the VU0 `vsub`/`vadd` of the two root translations happen on
//! [`VuF32`] (the PS2 VU float model, bit-exact including truncated lanes).
//!
//! Accepted Rule 4 bridge: the old `0xa0`-byte frame is replaced by a scratch frame of the same
//! size carrying the new box at `+0` and the old box snapshot at `+0x20`, filled by typed code
//! and lent to the single `SpatialHash_Update` call.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the box scratch pair), VU0/FPU register leftovers, and stale argument registers for callees
//! that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::ps2f::VuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `ModObj_v50(self)` (0x3568b0).
const MOD_OBJ_V50: u32 = 0x0035_68b0;
/// `World_GetNash()` (0x2d1be0).
const WORLD_GET_NASH: u32 = 0x002d_1be0;
/// `SpatialHash_Update(key, 0, id, box, old)` (0x3291e0).
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cFloatingNode` fields.
const NODE_VTABLE: u32 = 0x0c;
const NODE_INSTANCE: u32 = 0x18;
const NODE_INFO: u32 = 0x78;

/// `tFloatBoundBoxInfo`: `tBoundBox` min/max (0x20 bytes) and radius at +0x20.
const INFO_BOX_MAX: u32 = 0x10;
const INFO_RADIUS: u32 = 0x20;

/// The v-table slot 24 (`getRootTransform()`): signed halfword delta, then method.
const VT_GET_ROOT_TRANSFORM: u32 = 24 * 8;
const MATRIX_ROW: u32 = 0x10;
const TRANSLATION_ROW: u32 = 3 * MATRIX_ROW;

/// The old frame size and the old-box snapshot offset inside it (`SpatialHash_Update` takes the
/// new box at `sp` and the old box at `sp + 0x20`).
const FRAME_BYTES: u32 = 0xa0;
const FRAME_OLD_BOX: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

/// A quadword (`lq`/`lqc2`, low four address bits ignored).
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

/// A quadword store (`sq`/`sqc2`, low four address bits ignored).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `nodePos(self)`: read the v-table at `self + 0xc`, call its slot-24 `getRootTransform()` with
/// the signed delta applied to `self`, and return the translation-row address (`result + 0x30`).
fn node_pos(c: &mut Cpu, this_full: u64) -> R<u32> {
    let this = this_full as u32;
    let vt = c.lw(this.wrapping_add(NODE_VTABLE));
    let slot = VSlot::read(c, vt, VT_GET_ROOT_TRANSFORM);
    let matrix = call_full(
        c,
        slot.func as u32,
        [slot.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok((matrix as u32).wrapping_add(TRANSLATION_ROW))
}

// --- cFloatingNode::updateOverlapSystem (0x34ef40), `Floating_v50`. ---------------------------

/// `void cFloatingNode::updateOverlapSystem()` (0x34ef40): rebuild the node's bound box as the
/// root-translation row plus/minus its radius, store it into the info block, and update the
/// spatial hash with the new box and the old snapshot; without an info block run `ModObj_v50`.
pub fn floating_v50(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, FRAME_BYTES, |c, frame| -> R<()> {
        let info_full = c.lw(this.wrapping_add(NODE_INFO));
        if info_full == 0 {
            call_full(c, MOD_OBJ_V50, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
        let info = info_full as u32;
        let old_min = rdq(c, info);
        let old_max = rdq(c, info.wrapping_add(INFO_BOX_MAX));
        wrq(c, frame.wrapping_add(FRAME_OLD_BOX), old_min);
        wrq(c, frame.wrapping_add(FRAME_OLD_BOX + INFO_BOX_MAX), old_max);
        let radius = c.bus.read32(info.wrapping_add(INFO_RADIUS));
        let ext: V4 = [VuF32(radius), VuF32(radius), VuF32(radius), VuF32::ZERO];

        let np1 = node_pos(c, this_full)?;
        let pos1 = rdq(c, np1);
        let min = vsub(pos1, ext);
        wrq(c, frame, min);

        let np2 = node_pos(c, this_full)?;
        let pos2 = rdq(c, np2);
        let max = vadd(pos2, ext);
        let info2 = c.lw(this.wrapping_add(NODE_INFO)) as u32;
        wrq(c, frame.wrapping_add(INFO_BOX_MAX), max);
        wrq(c, info2, min);
        wrq(c, info2.wrapping_add(INFO_BOX_MAX), max);

        // The instance pointer is read after the box stores: the info block may alias the node.
        let instance_full = c.lw(this.wrapping_add(NODE_INSTANCE));
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [
                nash,
                0,
                instance_full,
                sx(frame),
                sx(frame.wrapping_add(FRAME_OLD_BOX)),
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_floating_v50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_v50(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0034_ef40, a_floating_v50, "Floating_v50")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `floatingnode_2`).
    const GATE: u32 = DATA + 0x2c60;
    const MAGIC: u32 = 0x5e22_0017;

    // This module's fixture range: DATA + 0x50000 ...
    const NODE: u32 = DATA + 0x50000;
    const INFO1: u32 = DATA + 0x50400;
    const INFO2: u32 = DATA + 0x50500;
    const INFO3: u32 = DATA + 0x50600;
    const VT1: u32 = DATA + 0x50800;
    const VT2: u32 = DATA + 0x50900;
    const INST1: u32 = DATA + 0x50a00;
    const INST2: u32 = DATA + 0x50b00;
    const INST3: u32 = DATA + 0x50c00;
    const MAT1: u32 = DATA + 0x51000;
    const MAT2: u32 = DATA + 0x51100;
    const CFG: u32 = DATA + 0x52000;
    const JOURNAL: u32 = DATA + 0x52400;

    const CFG_CALLS: u32 = 0x00;
    const CFG_MAT1: u32 = 0x08;
    const CFG_MAT2: u32 = 0x10;
    const CFG_NEW_VT1: u32 = 0x18;
    const CFG_NEW_INFO1: u32 = 0x1c;
    const CFG_NEW_INFO2: u32 = 0x20;
    const CFG_NEW_INST1: u32 = 0x24;
    const CFG_NEW_INST2: u32 = 0x28;
    const CFG_NASH_RET: u32 = 0x30;
    const CFG_MODV50_RET: u32 = 0x38;
    const CFG_SHUPDATE_RET: u32 = 0x40;

    /// The real slot-24 method faked in the fixtures (`cMoveNode::getMatrix`, reads `a0` only).
    const GET_ROOT_TRANSFORM: u32 = 0x0035_6078;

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

    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, mode: u32) {
        for i in 0..words {
            let v = match mode {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            };
            c.bus.write32(at.wrapping_add(4 * i), v);
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x80 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x100 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_mod_obj_v50(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_v50),
                ssx3_ee::s11::f_003568b0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_MODV50_RET);
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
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
        c.g[V0][0] = c.bus.read64(CFG + CFG_NASH_RET);
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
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
        let nash = c.g[A0][0];
        let id = c.g[A2][0];
        let bbox = c.g[A3][0] as u32;
        let old = c.g[T0][0] as u32;
        put64(c, JOURNAL, nash);
        put64(c, JOURNAL + 8, id);
        for i in 0..8u32 {
            let bv = c.bus.read32(bbox.wrapping_add(4 * i));
            put32(c, JOURNAL + 0x20 + 4 * i, bv);
            let ov = c.bus.read32(old.wrapping_add(4 * i));
            put32(c, JOURNAL + 0x40 + 4 * i, ov);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SHUPDATE_RET);
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Returns the configured matrix pointer and, on the first/second call, rewrites the node's
    /// v-table, info or instance pointer so the caller must re-read them at the original points.
    fn fake_get_root_transform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_root_transform),
                ssx3_ee::s11::f_00356078__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_CALLS);
        put32(c, CFG + CFG_CALLS, n.wrapping_add(1));
        let (mat_off, vt_off, info_off, inst_off) = if n == 0 {
            (CFG_MAT1, CFG_NEW_VT1, CFG_NEW_INFO1, CFG_NEW_INST1)
        } else {
            (CFG_MAT2, 0, CFG_NEW_INFO2, CFG_NEW_INST2)
        };
        let matrix = c.bus.read64(CFG + mat_off);
        if vt_off != 0 {
            let v = c.bus.read32(CFG + vt_off);
            if v != 0 {
                put32(c, NODE + NODE_VTABLE, v);
            }
        }
        if info_off != 0 {
            let v = c.bus.read32(CFG + info_off);
            if v != 0 {
                put32(c, NODE + NODE_INFO, v);
            }
        }
        if inst_off != 0 {
            let v = c.bus.read32(CFG + inst_off);
            if v != 0 {
                put32(c, NODE + NODE_INSTANCE, v);
            }
        }
        c.g[V0][0] = matrix;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_003568B0),
            fake_mod_obj_v50,
            prev_cell(fake_mod_obj_v50),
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
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_00356078),
            fake_get_root_transform,
            prev_cell(fake_get_root_transform),
        );
        put32(c, GATE, MAGIC);
    }

    fn old_floating_v50(c: &mut Cpu) {
        ssx3_ee::s11::f_0034ef40__generated(c);
    }

    fn new_floating_v50(c: &mut Cpu) {
        a_floating_v50(c);
    }

    // --- Floating_v50. -----------------------------------------------------------------------
    // Branches: no info block (`ModObj_v50` fallback) and info block present (two fresh slot-24
    // calls, VU0 sub/add box, old snapshot, World_GetNash, SpatialHash_Update). The fake slot-24
    // method mutates the node's v-table, info pointer and instance pointer between/after calls
    // (including a final info pointer differing from the one after the first call); one seed
    // class aliases the info block into the node at +0x10 so the min box store overwrites the
    // instance pointer before it is read. Edge/random float lanes cover the VU arithmetic,
    // high bits in the incoming `this` (whole to `ModObj_v50`, truncated for `this + delta`),
    // signed slot deltas, and high words on the returned matrix and nash values; the spatial
    // fake journals both boxes and the nash/instance arguments.

    #[test]
    fn floating_v50_boundary() {
        fakes::boundary(old_floating_v50, new_floating_v50, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_ef40);
            fill(c, &mut r, NODE, 0x100 / 4);
            for info in [INFO1, INFO2, INFO3] {
                fill_floats(c, &mut r, info, 0x30 / 4, (seed / 3) % 3);
            }
            fill(c, &mut r, VT1, 0x20 / 4);
            fill(c, &mut r, VT2, 0x20 / 4);
            fill_floats(c, &mut r, MAT1, 0x40 / 4, seed % 3);
            fill_floats(c, &mut r, MAT2, 0x40 / 4, (seed / 2) % 3);
            fill(c, &mut r, INST1, 0x10 / 4);
            fill(c, &mut r, INST2, 0x10 / 4);
            fill(c, &mut r, INST3, 0x10 / 4);

            let d1 = delta_for(seed, &mut r);
            let mut d2 = delta_for(seed / 3, &mut r);
            if d2 == d1 {
                d2 = d1.wrapping_add(4);
            }
            c.bus.write16(VT1 + VT_GET_ROOT_TRANSFORM, d1 as u16);
            put32(c, VT1 + VT_GET_ROOT_TRANSFORM + 4, GET_ROOT_TRANSFORM);
            c.bus.write16(VT2 + VT_GET_ROOT_TRANSFORM, d2 as u16);
            put32(c, VT2 + VT_GET_ROOT_TRANSFORM + 4, GET_ROOT_TRANSFORM);

            let has_info = seed % 5 != 0;
            let alias = has_info && seed % 11 == 1;
            let info_ptr = if !has_info {
                0
            } else if alias {
                NODE + 0x10
            } else {
                INFO1
            };
            put32(c, NODE + NODE_VTABLE, VT1);
            put32(c, NODE + NODE_INFO, info_ptr);
            put32(c, NODE + NODE_INSTANCE, INST1);

            let (new_vt1, new_info1, new_info2, new_inst1, new_inst2) = if alias {
                (0, 0, 0, 0, 0)
            } else {
                match seed % 4 {
                    0 => (0, 0, 0, 0, 0),
                    1 => (VT2, INFO2, 0, 0, 0),
                    2 => (VT2, INFO2, INFO3, 0, 0),
                    _ => (VT2, INFO2, INFO3, INST2, INST3),
                }
            };
            put32(c, CFG + CFG_NEW_VT1, new_vt1);
            put32(c, CFG + CFG_NEW_INFO1, new_info1);
            put32(c, CFG + CFG_NEW_INFO2, new_info2);
            put32(c, CFG + CFG_NEW_INST1, new_inst1);
            put32(c, CFG + CFG_NEW_INST2, new_inst2);

            let mat1 = match seed % 4 {
                0 => MAT1 as u64,
                1 => 0x0000_0001_0000_0000u64 | MAT1 as u64,
                2 => 0x8000_0000_0000_0000u64 | MAT1 as u64,
                _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | MAT1 as u64,
            };
            let mat2 = match (seed / 2) % 4 {
                0 => MAT2 as u64,
                1 => 0x0000_0001_0000_0000u64 | MAT2 as u64,
                2 => 0x8000_0000_0000_0000u64 | MAT2 as u64,
                _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | MAT2 as u64,
            };
            put64(c, CFG + CFG_MAT1, mat1);
            put64(c, CFG + CFG_MAT2, mat2);
            let nash = match seed % 3 {
                0 => 0,
                1 => full64(&mut r) & 0xffff_ffff_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_NASH_RET, nash);
            put64(c, CFG + CFG_MODV50_RET, full64(&mut r));
            put64(c, CFG + CFG_SHUPDATE_RET, full64(&mut r));

            c.g[A0][0] = high_bits(&mut r, seed) | NODE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

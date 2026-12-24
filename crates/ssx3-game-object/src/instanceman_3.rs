//! `instanceman_3` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-instanceman-3`): the mesh-animation node's replay-frame constructor and its
//! `loseFocus` deletion/expiry hook.
//!
//! The mesh-animation node, its instance record and the replay-stream v-table stay in guest RAM
//! at their real addresses and layouts, reached through the named offsets below. Calls into code
//! that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included so the call logs match the generated bodies').
//!
//! `MeshAnim_ctor` forwards all four incoming lanes to `WorldObj_ctor_2`, installs the
//! `MeshAnim` v-table at `+0xc`, reads the stream's v-table fresh from the incoming stream
//! pointer, calls its slot at `vt+0x10`/`0x14` with `(stream+delta, self+0x1c, 0x0c)`, writes the
//! `-1.0f` `Life` word at `+0x1c` and returns the whole incoming `self`. The constructor's
//! 24-step array-constructor countdown loop only decremented its counter and checked for events
//! at the loop back edge; native code charges no cycles, so it is dropped.
//!
//! `MeshAnim_Kill` (`loseFocus`) reads the node kind at `+0x6b0`. For kind zero it replaces the
//! node with a dead node (forwarding the whole incoming `self`); for nonzero kinds it rewrites
//! the instance's `m_iFlags` word at `+0x8` (keep bits 8-9 and the upper half, OR in the
//! arithmetic upper half shifted down, then set bit 1), re-reading `self+0x18` before each step
//! because the stores can alias it, and then notifies through v-table slot 1 with argument 3
//! when the whole `self` word is non-null.
//!
//! Floats: none computed; the constructor only stores the `-1.0f` bit pattern `0xbf80_0000`.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! constructor's no-op countdown loop, register leftovers (including the void `v0` leftover),
//! and stale argument lanes for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cInstanceNode::cInstanceNode(self, bucket, stream)` (0x34fb90, `WorldObj_ctor_2`).
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;
/// `cInstanceNode::makeThisDead(this)` (0x34fe28, `WorldObj_ReplaceWithDeadNode`).
const WORLD_OBJ_REPLACE_WITH_DEAD_NODE: u32 = 0x0034_fe28;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cMeshAnimNode` v-table (`D_0048F6D8`, stored at `+0xc`).
const MESH_ANIM_VTABLE: u32 = 0x0048_f6d8;
/// `cMeshAnimNode` fields: v-table, instance, the `Life` word of the 0x0c-byte state block, and
/// the end/delete mode `Type`.
const NODE_VTABLE: u32 = 0x0c;
const NODE_INSTANCE: u32 = 0x18;
const NODE_LIFE: u32 = 0x1c;
const NODE_TYPE: u32 = 0x6b0;

/// Replay-stream v-table slot 1 (`{ i16 delta; i16; u32 fn }` at `vt+0x10`/`0x14`) and the
/// 0x0c-byte block it reads into `self+0x1c`.
const STREAM_READ_SLOT: u32 = 0x10;
const STREAM_READ_LEN: u64 = 0x0c;

/// Instance record `m_iFlags` and the mask `loseFocus` keeps before ORing its shifted copy.
const INSTANCE_FLAGS: u32 = 0x08;
const FLAGS_KEEP_MASK: u32 = 0xffff_0300;

/// `loseFocus` notification v-table slot (`vt+0x8`/`0xc`) and its argument.
const NODE_NOTIFY_SLOT: u32 = 0x08;
const NODE_NOTIFY_ARG: u64 = 3;

/// `-1.0f`.
const NEG_ONE_BITS: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

// --- MeshAnim_ctor (0x00352168). ---------------------------------------------------------------

/// `MeshAnim* MeshAnim_ctor(MeshAnim* self, int bucket, Stream* stream, a3)` (0x352168): run the
/// replay-frame base constructor with all four whole incoming lanes, install the `MeshAnim`
/// v-table, call the stream's virtual slot 1 to read 0x0c bytes into `self+0x1c`, overwrite the
/// first word there with `-1.0f`, and return the whole incoming `self`.
pub fn mesh_anim_ctor(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    stream_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let stream = stream_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR_2,
        [self_full, a1_full, stream_full, a3_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(NODE_VTABLE), MESH_ANIM_VTABLE);
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_READ_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_READ_SLOT + 4));
    let a0 = sx(stream.wrapping_add(delta));
    let a1 = sx(this.wrapping_add(NODE_LIFE));
    call_full(c, target, [a0, a1, STREAM_READ_LEN, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(NODE_LIFE), NEG_ONE_BITS);
    Ok(self_full)
}

// --- MeshAnim_Kill (0x00352780), `loseFocus`. --------------------------------------------------

/// `void MeshAnim_Kill(MeshAnim* self)` (0x352780): if the node kind at `+0x6b0` is zero,
/// replace the node with a dead node; otherwise rewrite the instance's `m_iFlags` word (keeping
/// bits 8-9 and the upper half, ORing in the arithmetic upper-half shift, setting bit 1) and,
/// when the whole `self` word is non-null, notify through v-table slot 1 with argument 3.
pub fn mesh_anim_kill_2(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    if rd32(c, this.wrapping_add(NODE_TYPE)) != 0 {
        let inst = rd32(c, this.wrapping_add(NODE_INSTANCE));
        let flags = rd32(c, inst.wrapping_add(INSTANCE_FLAGS));
        wr32(
            c,
            inst.wrapping_add(INSTANCE_FLAGS),
            flags & FLAGS_KEEP_MASK,
        );
        // Re-read the instance pointer: the store above can alias self+0x18.
        let inst = rd32(c, this.wrapping_add(NODE_INSTANCE));
        let flags = rd32(c, inst.wrapping_add(INSTANCE_FLAGS));
        let shifted = ((flags as i32) >> 16) as u32;
        wr32(c, inst.wrapping_add(INSTANCE_FLAGS), flags | shifted);
        // Re-read again for the final bit set.
        let inst = rd32(c, this.wrapping_add(NODE_INSTANCE));
        let flags = rd32(c, inst.wrapping_add(INSTANCE_FLAGS));
        wr32(c, inst.wrapping_add(INSTANCE_FLAGS), flags | 2);
        if this_full != 0 {
            let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
            let delta = c.lh(vt.wrapping_add(NODE_NOTIFY_SLOT)) as u32;
            let target = rd32(c, vt.wrapping_add(NODE_NOTIFY_SLOT + 4));
            let a0 = sx(this.wrapping_add(delta));
            call_full(c, target, [a0, NODE_NOTIFY_ARG, 0, 0, 0, 0, 0, 0])?;
        }
    } else {
        call_full(
            c,
            WORLD_OBJ_REPLACE_WITH_DEAD_NODE,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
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

fn a_mesh_anim_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_mesh_anim_kill_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_kill_2(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_2168, a_mesh_anim_ctor, "MeshAnim_ctor"),
    (0x0035_2780, a_mesh_anim_kill_2, "MeshAnim_Kill"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `instanceman_3`).
    const GATE: u32 = DATA + 0x2c90;
    const MAGIC: u32 = 0x5e22_001a;

    /// Fixture range for this module: `DATA + 0xc0000 .. 0xc3000`.
    const RESULT: u32 = DATA + 0xc_2000;
    const STREAM: u32 = DATA + 0xc_0000;
    const VT: u32 = DATA + 0xc_0100;
    const INST: u32 = DATA + 0xc_0200;
    const SELF: u32 = DATA + 0xc_1000;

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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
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

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated {
        ($fake:ident, $target:expr, $generated:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated!(
        fake_world_obj_ctor_2,
        0x0034_fb90,
        ssx3_ee::s11::f_0034fb90__generated
    );
    gated!(
        fake_replace_dead,
        0x0034_fe28,
        ssx3_ee::s11::f_0034fe28__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FB90),
                fake_world_obj_ctor_2,
                prev_cell(fake_world_obj_ctor_2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE28),
                fake_replace_dead,
                prev_cell(fake_replace_dead),
            );
        });
        put32(c, GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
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

    // --- MeshAnim_ctor. -----------------------------------------------------------------------
    // Straight line (no branches): all four incoming lanes forwarded whole to WorldObj_ctor_2,
    // v-table stored at +0xc, stream v-table read fresh from the whole stream pointer, slot-1
    // delta extremes (`0`, `+4`, `-4`, `0x7ffc`, `i16::MIN`, random aligned) and target at
    // `vt+0x10`/`0x14`, read call `(stream+delta, self+0x1c, 0xc)`, the `-1.0f` word at +0x1c,
    // and the whole incoming self returned. The dropped 24-step countdown loop's back-edge event
    // branch is not reached at 60 Hz.

    pair_u64!(
        old_mesh_anim_ctor,
        new_mesh_anim_ctor,
        ssx3_ee::s11::f_00352168__generated,
        a_mesh_anim_ctor
    );

    #[test]
    fn mesh_anim_ctor_boundary() {
        const ENTRY: u32 = 0x0035_2168;
        fakes::boundary(old_mesh_anim_ctor, new_mesh_anim_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, STREAM, 0x40 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            put32(c, STREAM, VT);
            set_slot(
                c,
                VT,
                STREAM_READ_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = ptr_hi(STREAM, high_bits(&mut r, seed / 2));
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- MeshAnim_Kill (`loseFocus`). ---------------------------------------------------------
    // Branches: kind zero (replace with dead node, whole self forwarded: zero, normal with high
    // bits, high-only nonzero with low zero, plain); kind nonzero with a separate instance
    // (mask, arithmetic shift OR, set bit 2; three stores) and with an aliased instance pointer
    // at `self+0x10` whose first mask store rewrites `self+0x18` so the next two steps hit the
    // stream block (instance pointer re-read ordering); whole-self null (no notify call) versus
    // non-null (slot-1 notify with signed deltas and argument 3) including a high-only nonzero
    // self whose low word is zero; high bits on the incoming self ignored by addressing; `a1`
    //..`a3` random.

    pair_void!(
        old_mesh_anim_kill,
        new_mesh_anim_kill,
        ssx3_ee::s11::f_00352780__generated,
        a_mesh_anim_kill_2
    );

    #[test]
    fn mesh_anim_kill_boundary() {
        const ENTRY: u32 = 0x0035_2780;
        fakes::boundary(old_mesh_anim_kill, new_mesh_anim_kill, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x700 / 4);
            fill(c, &mut r, INST, 0x40 / 4);
            fill(c, &mut r, STREAM, 0x40 / 4);
            fill(c, &mut r, VT, 0x20 / 4);
            set_slot(
                c,
                VT,
                NODE_NOTIFY_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );

            let mode = seed % 6;
            let kind = match (seed / 6) % 4 {
                0 => 1u32,
                1 => 2,
                2 => 0xffff_ffff,
                _ => r.next_u32() | 1,
            };
            let mut this_full = ptr_hi(SELF, high_bits(&mut r, seed));
            match mode {
                0 => {
                    // Kind zero -> replace with a dead node. Exercise the whole self word.
                    put32(c, SELF + NODE_TYPE, 0);
                    this_full = match (seed / 6) % 4 {
                        0 => 0,
                        1 => this_full,
                        2 => 0x0000_0001_0000_0000,
                        _ => SELF as u64,
                    };
                    if this_full as u32 == 0 {
                        put32(c, 0x6b0, 0);
                    }
                }
                1 | 2 => {
                    // Kind nonzero, separate instance pointer.
                    put32(c, SELF + NODE_TYPE, kind);
                    put32(c, SELF + NODE_VTABLE, VT);
                    put32(c, SELF + NODE_INSTANCE, INST);
                }
                3 => {
                    // Kind nonzero, aliased instance pointer (`self + 0x10`); the first mask
                    // store rewrites `self + 0x18` so the following two steps use the new one.
                    put32(c, SELF + NODE_TYPE, kind);
                    put32(c, SELF + NODE_VTABLE, VT);
                    put32(c, SELF + NODE_INSTANCE, SELF + 0x10);
                }
                4 => {
                    // Kind nonzero, self exactly zero (low address 0): no notify call.
                    put32(c, SELF + NODE_TYPE, kind);
                    put32(c, 0x6b0, kind);
                    put32(c, 0x18, INST);
                    this_full = 0;
                }
                _ => {
                    // Kind nonzero, high-only nonzero self with low word zero: the whole 64-bit
                    // non-null test takes the notify path and addresses low memory.
                    put32(c, SELF + NODE_TYPE, kind);
                    this_full = match (seed / 6) % 4 {
                        0 => 0x0000_0001_0000_0000,
                        1 => 0x8000_0000_0000_0000,
                        2 => 0xdead_beef_0000_0000,
                        _ => 0xffff_ffff_0000_0000,
                    };
                    put32(c, 0x6b0, kind);
                    put32(c, 0x18, INST);
                    put32(c, 0xc, VT);
                }
            }
            c.g[A0][0] = this_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }
}

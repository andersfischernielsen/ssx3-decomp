//! `effectlink_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-effectlink-2`): the replay-frame flex-bridge constructor and the dynamic
//! particle modifier's transfer hook.
//!
//! Held out of `TYPED` under Rule 4:
//!
//! - `FlexBridge_ctor` (0x00346350): the virtual `world->GetMeshQuad` call (slot 97,
//!   `vt+0x308`/`0x30c`) writes the stack arrays `pts[4]` (`0x30` bytes at `frame+0`), `uv[4]`
//!   (`0x20` bytes at `frame+0x30`) and `col[4]` (`0x40` bytes at `frame+0x50`, `0x90` bytes in
//!   total); the constructor reads `pts[0]` (`frame+0..8`) and `pts[1]` (`frame+0xc..0x14`) back
//!   to compute the spring length passed as `f12` to `FlexBridge_SpringsInit`. Frontier: the
//!   `0x90`-byte callee-written arrays at `frame+0..frame+0x90`. The old register-level body
//!   stays in `ssx3-game`.
//!
//! `FlexBridge_ctor_2` (0x003464e0) constructs the instance-node base with all four incoming
//! lanes, republishes the flex-bridge v-table at `+0xc`, loads the springs from the stream at
//! `+0x50`, builds the mesh, lets stream slot 2 (`vt+0x10`/`0x14`) read `0x30` bytes into the
//! node at `+0x20`, and updates the vertices. `DynamicParticleModifier_OnTransfer` (0x00346060)
//! stores the constant 1 at `+0x14` and leaves 1 in `v0`.
//!
//! Floats: none. Calls into code that is still register-level go by address with whole 64-bit
//! argument lanes; the stream v-table is read after `FlexBridge_BuildMesh` and the signed slot
//! delta is added to the whole stream pointer. Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers, stale argument lanes for callees that ignore them (all
//! direct callees here take at most two arguments), and the incidental `v0` of void paths (apart
//! from `OnTransfer`, whose `v0 = 1` is preserved). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cInstanceNode::cInstanceNode(self, bucket, stream)` (0x34fb90).
const BASE_CTOR: u32 = 0x0034_fb90;
/// `FlexBridge_SpringsLoad(self + 0x50, stream)` (0x353e80).
const SPRINGS_LOAD: u32 = 0x0035_3e80;
/// `FlexBridge_BuildMesh(self)` (0x3466a0).
const BUILD_MESH: u32 = 0x0034_66a0;
/// `FlexBridge_UpdateVerts(self)` (0x3475d8).
const UPDATE_VERTS: u32 = 0x0034_75d8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `FlexBridge` v-table (`D_00490270`).
const FLEX_BRIDGE_VTABLE: u32 = 0x0049_0270;

/// `FlexBridge` fields: object v-table at `+0xc`, springs at `+0x50`, replay block at `+0x20`.
const NODE_VTABLE: u32 = 0x0c;
const NODE_SPRINGS: u32 = 0x50;
const NODE_BLOCK_20: u32 = 0x20;

/// Stream v-table slot 2 (`{ i16 delta; i16; u32 fn }` at `vt+0x10`/`0x14`).
const STREAM_SLOT2: u32 = 0x10;
const STREAM_READ_LEN: u64 = 0x30;

/// `DynamicParticleModifier` transfer word.
const DPM_ON_TRANSFER: u32 = 0x14;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- FlexBridge_ctor_2. ------------------------------------------------------------------------

/// `FlexBridge* FlexBridge_ctor_2(FlexBridge* self, int bucket, Stream* stream)` (0x3464e0):
/// construct the instance-node base with the whole incoming lanes, republish the flex-bridge
/// v-table, load the springs from the stream, build the mesh, read the 0x30-byte block through
/// stream slot 2 into `self + 0x20`, and update the vertices. Returns the whole incoming `self`.
pub fn flex_bridge_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    bucket: u64,
    stream_full: u64,
    a3: u64,
) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    call_full(
        c,
        BASE_CTOR,
        [this_full, bucket, stream_full, a3, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(NODE_VTABLE), sx(FLEX_BRIDGE_VTABLE));
    let springs = sx(this.wrapping_add(NODE_SPRINGS));
    call_full(c, SPRINGS_LOAD, [springs, stream_full, 0, 0, 0, 0, 0, 0])?;
    call_full(c, BUILD_MESH, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT2)) as u32;
    let target = c.lw(vt.wrapping_add(STREAM_SLOT2 + 4)) as u32;
    let block = sx(this.wrapping_add(NODE_BLOCK_20));
    call_full(
        c,
        target,
        [
            sx(stream.wrapping_add(delta)),
            block,
            STREAM_READ_LEN,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, UPDATE_VERTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- DynamicParticleModifier_OnTransfer. ------------------------------------------------------

/// `void DynamicParticleModifier::fadeEffect(void)` (0x346060): store 1 at `self + 0x14`.
/// Returns the constant the old body leaves in `v0`.
pub fn dynamic_particle_modifier_on_transfer(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(DPM_ON_TRANSFER), 1);
    1
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_bridge_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_dynamic_particle_modifier_on_transfer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = dynamic_particle_modifier_on_transfer(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_64e0, a_flex_bridge_ctor_2, "FlexBridge_ctor_2"),
    (
        0x0034_6060,
        a_dynamic_particle_modifier_on_transfer,
        "DynamicParticleModifier_OnTransfer",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `effectlink_2`).
    const GATE: u32 = DATA + 0x2b80;
    const MAGIC: u32 = 0x5e22_0009;

    /// Fixture range for this module: `DATA + 0x74000 .. 0x78000`.
    const RESULT: u32 = DATA + 0x7_4000;
    const SELF: u32 = DATA + 0x7_5000;
    const STREAM: u32 = DATA + 0x7_5100;
    const VT: u32 = DATA + 0x7_5200;
    const NODE: u32 = DATA + 0x7_5300;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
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
        c.bus.write16(vt.wrapping_add(off), delta as u16);
        c.bus.write32(vt.wrapping_add(off + 4), target);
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

    // --- Gated fake callees. -------------------------------------------------------------------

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
        fake_base_ctor,
        0x0034_fb90,
        ssx3_ee::s11::f_0034fb90__generated
    );
    gated!(
        fake_springs_load,
        0x0035_3e80,
        ssx3_ee::s11::f_00353e80__generated
    );
    gated!(
        fake_build_mesh,
        0x0034_66a0,
        ssx3_ee::s11::f_003466a0__generated
    );
    gated!(
        fake_update_verts,
        0x0034_75d8,
        ssx3_ee::s11::f_003475d8__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FB90),
                fake_base_ctor,
                prev_cell(fake_base_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353E80),
                fake_springs_load,
                prev_cell(fake_springs_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003466A0),
                fake_build_mesh,
                prev_cell(fake_build_mesh),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003475D8),
                fake_update_verts,
                prev_cell(fake_update_verts),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- FlexBridge_ctor_2 (0x3464e0). ---------------------------------------------------------
    // Straight line (no branches): base constructor with all four whole incoming lanes
    // (including high halves), v-table store, springs load at self+0x50, mesh build, stream
    // slot-2 read at self+0x20 with signed delta extremes and whole stream pointer, vertex
    // update, whole incoming self returned.

    pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s11::f_003464e0__generated,
        a_flex_bridge_ctor_2
    );

    #[test]
    fn flex_bridge_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_64e0;
        fakes::boundary(old_ctor_2, new_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, STREAM, 0x40 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            set_slot(c, VT, STREAM_SLOT2, delta_for(seed, &mut r), fakes::FAKE);
            c.bus.write32(STREAM, VT);
            c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = ptr_hi(STREAM, high_bits(&mut r, seed / 2));
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- DynamicParticleModifier_OnTransfer (0x346060). ---------------------------------------
    // Leaf, straight line (no branches, no calls): stores 1 at self+0x14 (a plain 32-bit store;
    // the fixture pointer is aligned) and leaves 1 in v0.

    pair!(
        old_on_transfer,
        new_on_transfer,
        ssx3_ee::s11::f_00346060__generated,
        a_dynamic_particle_modifier_on_transfer
    );

    #[test]
    fn dynamic_particle_modifier_on_transfer_boundary() {
        const ENTRY: u32 = 0x0034_6060;
        fakes::boundary_mapped(
            old_on_transfer,
            new_on_transfer,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, NODE, 0x80 / 4);
                c.g[A0][0] = ptr_hi(NODE, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }
}

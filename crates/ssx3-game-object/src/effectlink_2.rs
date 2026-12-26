//! `effectlink_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-effectlink-2`): the replay-frame flex-bridge constructor and the dynamic
//! particle modifier's transfer hook.
//!
//! `FlexBridge_ctor` (0x00346350) is typed here: the virtual `world->GetMeshQuad` call (slot 97,
//! `vt+0x308`/`0x30c`) fills the stack arrays `pts[4]` (`0x30` bytes at `frame+0`), `uv[4]`
//! (`0x20` bytes at `frame+0x30`) and `col[4]` (`0x40` bytes at `frame+0x50`) of a `with_frame`
//! buffer sized as the old `0xe0`-byte frame, lent to that one virtual call (accepted bridge: the
//! target is not known statically); the constructor reads `pts[0]` and `pts[1]` back as Rust
//! values to compute the spring length passed as `f12` to `FlexBridge_SpringsInit`.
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
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::effectlink::DynamicParticleModifier;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cInstanceNode::cInstanceNode(self, bucket, stream)` (0x34fb90).
const BASE_CTOR: u32 = 0x0034_fb90;
/// `FlexBridge_SpringsLoad(self + 0x50, stream)` (0x353e80).
const SPRINGS_LOAD: u32 = 0x0035_3e80;
/// `cFlexBridgeNode::cFlexBridgeNode` world-object constructor (0x34fb00), the springs
/// constructor `(self + 0x50)` (0x353da8), `FlexBridge_SpringsInit(self + 0x50, a3, f12)`
/// (0x353e08) and `FlexBridge_InitSegmentMidpoints(self)` (0x346d38).
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const SPRINGS_CTOR: u32 = 0x0035_3da8;
const SPRINGS_INIT: u32 = 0x0035_3e08;
const INIT_SEGMENT_MIDPOINTS: u32 = 0x0034_6d38;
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

/// `gp + 0x2a90`: the graphics manager; its render-context v-table at `+0x10d8` has `GetMeshQuad`
/// as slot 97 (`{ i16 delta; i16; fn }` at `+0x308`).
const GP_GFX_MANAGER: u32 = 0x2a90;
const GFX_WORLD: u32 = 0x10d8;
const WORLD_GET_QUAD: u32 = 0x308;
/// `FlexBridge` fields: the instance record at `+0x18`, the rail height at `+0x40` (100.0), the
/// texture id at `+0x44` (12). The instance record's flags word at `+8`.
const NODE_INSTANCE: u32 = 0x18;
const NODE_HEIGHT: u32 = 0x40;
const NODE_TEXTURE: u32 = 0x44;
const HEIGHT_BITS: u32 = 0x42c8_0000;
const TEXTURE_ID: u32 = 12;
const INSTANCE_FLAGS: u32 = 0x08;
const NODE_KIND: u64 = 5;

/// Stream v-table slot 2 (`{ i16 delta; i16; u32 fn }` at `vt+0x10`/`0x14`).
const STREAM_SLOT2: u32 = 0x10;
const STREAM_READ_LEN: u64 = 0x30;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- FlexBridge_ctor. --------------------------------------------------------------------------

/// `FlexBridge* FlexBridge_ctor(FlexBridge* self, int bucket, int a2, int a3)` (0x346350), the
/// level-data constructor: the world-object base (the incoming lanes and kind 5), the
/// flex-bridge v-table, the springs, texture id 12 and rail height 100; the instance's end quad
/// (`GetMeshQuad`, filling `pts`/`uv`/`col` in the lent 0xe0-byte frame) gives the spring length
/// (the distance from `pts[0]` to `pts[1]`, in `f12`) for `SpringsInit(self + 0x50, a3)`; then the
/// mesh is built, the midpoints and vertices updated, and the instance's flags get bit 1 cleared
/// and bit 2 set, bit 5 cleared and bit 6 set. Returns the whole incoming `self`.
pub fn flex_bridge_ctor(c: &mut Cpu, this_full: u64, bucket: u64, a2: u64, a3: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, 0xe0, |c, frame| {
        call_full(
            c,
            WORLD_OBJ_CTOR,
            [this_full, bucket, NODE_KIND, a2, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(NODE_VTABLE), sx(FLEX_BRIDGE_VTABLE));
        let springs = sx(this.wrapping_add(NODE_SPRINGS));
        call_full(c, SPRINGS_CTOR, [springs, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(NODE_TEXTURE), TEXTURE_ID as u64);
        c.sw(this.wrapping_add(NODE_HEIGHT), HEIGHT_BITS as u64);

        // `pts[4]` (3 floats each) at frame+0, `uv[4]` at +0x30, `col[4]` at +0x50.
        let gp = c.g[GP][0] as u32;
        let gfx = c.lw(gp.wrapping_add(GP_GFX_MANAGER)) as u32;
        let world = c.lw(gfx.wrapping_add(GFX_WORLD)) as u32;
        let instance = c.lw(this.wrapping_add(NODE_INSTANCE));
        let delta = c.lh(world.wrapping_add(WORLD_GET_QUAD)) as u32;
        let quad_fn = c.lw(world.wrapping_add(WORLD_GET_QUAD + 4)) as u32;
        call_full(
            c,
            quad_fn,
            [
                sx(gfx.wrapping_add(delta)),
                instance,
                0,
                sx(frame),
                sx(frame.wrapping_add(0x30)),
                sx(frame.wrapping_add(0x50)),
                0,
                0,
            ],
        )?;
        let pt = |c: &mut Cpu, at: u32| FpuF32(c.bus.read32(frame.wrapping_add(at)));
        let (x0, y0, z0) = (pt(c, 0), pt(c, 4), pt(c, 8));
        let (x1, y1, z1) = (pt(c, 0xc), pt(c, 0x10), pt(c, 0x14));
        let (dx, dy, dz) = (x1 - x0, y1 - y0, z1 - z0);
        let length = (dx * dx + dy * dy + dz * dz).sqrt();
        c.f[12] = length.0;
        call_full(c, SPRINGS_INIT, [springs, a3, 0, 0, 0, 0, 0, 0])?;

        call_full(c, BUILD_MESH, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, INIT_SEGMENT_MIDPOINTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, UPDATE_VERTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

        // The instance flags: bit 1 cleared and bit 2 set, then (a fresh load) bit 5 cleared
        // and bit 6 set.
        let flags_at = (c.lw(this.wrapping_add(NODE_INSTANCE)) as u32).wrapping_add(INSTANCE_FLAGS);
        let flags = c.lw(flags_at) as u32;
        c.sw(flags_at, ((flags & !2) | 4) as u64);
        let flags_at = (c.lw(this.wrapping_add(NODE_INSTANCE)) as u32).wrapping_add(INSTANCE_FLAGS);
        let flags = c.lw(flags_at) as u32;
        c.sw(flags_at, ((flags & !0x20) | 0x40) as u64);
        Ok(this_full)
    })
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
    c.with_view(
        DynamicParticleModifier::of(this),
        |p: &mut DynamicParticleModifier| p.fade = 1,
    );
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

fn a_flex_bridge_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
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
    (0x0034_6350, a_flex_bridge_ctor, "FlexBridge_ctor"),
    (0x0034_64e0, a_flex_bridge_ctor_2, "FlexBridge_ctor_2"),
    (
        0x0034_6060,
        a_dynamic_particle_modifier_on_transfer,
        "DynamicParticleModifier_OnTransfer",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};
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
    gated!(
        fake_world_obj_ctor,
        0x0034_fb00,
        ssx3_ee::s11::f_0034fb00__generated
    );
    gated!(
        fake_springs_ctor,
        0x0035_3da8,
        ssx3_ee::s11::f_00353da8__generated
    );
    gated!(
        fake_springs_init,
        0x0035_3e08,
        ssx3_ee::s11::f_00353e08__generated
    );
    gated!(
        fake_midpoints,
        0x0034_6d38,
        ssx3_ee::s11::f_00346d38__generated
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
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FB00),
                fake_world_obj_ctor,
                prev_cell(fake_world_obj_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353DA8),
                fake_springs_ctor,
                prev_cell(fake_springs_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353E08),
                fake_springs_init,
                prev_cell(fake_springs_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00346D38),
                fake_midpoints,
                prev_cell(fake_midpoints),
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
                crate::difftest::adopt_stale::<DynamicParticleModifier>(c, NODE + 0x10);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FlexBridge_ctor (0x346350). -----------------------------------------------------------
    // Straight line (no branches): world-object base with the whole incoming `self`/`bucket`/`a2`
    // lanes and kind 5, v-table and springs constructor, texture id and rail height, the
    // `GetMeshQuad` virtual call (signed delta extremes; the render-context fake writes nothing,
    // so the end quad is the fixture's stack words, random or edge-case floats, read by both
    // sides at the same addresses), the spring length (`f12`, compared with the call) for
    // `SpringsInit(self + 0x50, a3)` with the whole `a3` lane, mesh build, midpoints, vertex
    // update, and the instance flags (every bit pattern of the fixture's flags word). Not
    // reached: an unwind in any of the calls (the boundary fakes cannot unwind).

    const GFX: u32 = DATA + 0x7_6000;
    const WVT: u32 = DATA + 0x7_7200;
    const INST: u32 = DATA + 0x7_7600;
    const T_QUAD: u32 = fakes::FAKE + 0x160;

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s11::f_00346350__generated,
        a_flex_bridge_ctor
    );

    #[test]
    fn flex_bridge_ctor_boundary() {
        const ENTRY: u32 = 0x0034_6350;
        fakes::boundary(old_ctor, new_ctor, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, GFX, 0x1100 / 4);
            fill(c, &mut r, WVT, 0x400 / 4);
            fill(c, &mut r, INST, 0x40 / 4);
            c.bus.write32(GAME_GP + GP_GFX_MANAGER, GFX);
            c.bus.write32(GFX + GFX_WORLD, WVT);
            set_slot(c, WVT, WORLD_GET_QUAD, delta_for(seed, &mut r), T_QUAD);
            c.bus.write32(SELF + NODE_INSTANCE, INST);
            let frame = SP - 0xe0;
            for k in 0..(0x90 / 4) {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.bus.write32(frame + 4 * k, v);
            }
            c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

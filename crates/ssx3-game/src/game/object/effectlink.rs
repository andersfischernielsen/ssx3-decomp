//! `src/object/effectlink.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::ret;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0034_6350, flex_bridge_ctor, "FlexBridge_ctor"),
    (0x0034_64e0, flex_bridge_ctor_2_2, "FlexBridge_ctor_2"),
    (
        0x0034_6060,
        dynamic_particle_modifier_on_transfer_00346060,
        "DynamicParticleModifier_OnTransfer",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Modifier lists.

// ---------------------------------------------------------------------------
// ParticleModifier_Update.

// ---------------------------------------------------------------------------
// ParticleModifier_Render.

// ---------------------------------------------------------------------------
// Effects / modifiers.

// ---------------------------------------------------------------------------
// Flex bridges.

pub(crate) mod particle_mod {}

// ---------------------------------------------------------------------------
// DynamicParticleModifier_Render (0x346070)

// ---------------------------------------------------------------------------
// DynamicParticleModifier_TransformPoints (0x345ef8)

// -------------------------------------------------------- HaloModifier_Render

// ---------------------------------------------------------------------------
// ParticleModifier_Save (0x345bf0).

// ---------------------------------------------------------------------------
// ParticleModifier_BaseSave.

pub(crate) mod particle_modifier_ctor_callee {}

// ---------------------------------------------------------------------------
// DynamicParticleModifier_ctor (0x345c90).

// ---------------------------------------------------------------------------
// HaloModifier_ctor (0x346120).

// ---------------------------------------------------------------------------
// ModifierList_PushBack (0x345720).

// gp-relative graphics manager and its world pointer.
pub(crate) const GFX_MANAGER_GP: u32 = 0x2a90;

pub(crate) const GFX_WORLD: u32 = 0x10d8;

// Callees, as the generated bodies reach them.

pub(crate) const FLEX_WORLD_CTOR: Callee = Callee {
    addr: 0x0034_fb00,
    f: ee::s11::f_0034fb00,
};

pub(crate) const FLEX_WORLD_CTOR_2: Callee = Callee {
    addr: 0x0034_fb90,
    f: ee::s11::f_0034fb90,
};

pub(crate) const FLEX_SPRINGS_CTOR: Callee = Callee {
    addr: 0x0035_3da8,
    f: ee::s11::f_00353da8,
};

pub(crate) const FLEX_SPRINGS_LOAD: Callee = Callee {
    addr: 0x0035_3e80,
    f: ee::s11::f_00353e80,
};

pub(crate) const FLEX_SPRINGS_INIT: Callee = Callee {
    addr: 0x0035_3e08,
    f: ee::s11::f_00353e08,
};

pub(crate) const FLEX_BUILD_MESH: Callee = Callee {
    addr: 0x0034_66a0,
    f: ee::s11::f_003466a0,
};

pub(crate) const FLEX_INIT_SEGMENT_MIDPOINTS: Callee = Callee {
    addr: 0x0034_6d38,
    f: ee::s11::f_00346d38,
};

pub(crate) const FLEX_UPDATE_VERTS: Callee = Callee {
    addr: 0x0034_75d8,
    f: ee::s11::f_003475d8,
};

/// `cFlexBridgeNode::cFlexBridgeNode` (0x346350), the level-data constructor:
/// the instance-node base (bucket, kind 5, the instance), the flex-bridge
/// vtable, the springs; `TextureId` 12 and `RailHeight` 100; the quad
/// of the instance's mesh gives the spring length (its first edge); the grid
/// is set up, the springs are initialised, the mesh built, the midpoints
/// and the vertices updated; the instance's flags get `|= 4` and `|= 0x40`
/// (cleared of bit 1 and bit 5 first). Returns `self`.
pub fn flex_bridge_ctor(c: &mut Cpu) {
    guest(c, flex_bridge_ctor_body);
}

pub(crate) fn flex_bridge_ctor_body(c: &mut Cpu) -> Flow {
    c.cycles += 24;
    let frame = Frame::open(c, 0xe0);
    let stk = sp(c);
    let slot = |off: u32| stk.wrapping_add(off);
    frame.save(c, S2, 0xb0);
    frame.save(c, S0, 0xd0);
    c.g[S2][0] = c.g[A3][0];
    c.g[S0][0] = c.g[A0][0];
    c.g[A3][0] = c.g[A2][0];
    frame.save(c, S1, 0xc0);
    frame.save_ra(c, 0xa0);
    c.g[A2][0] = 5;
    FLEX_WORLD_CTOR.call(c, 0x0034_6378)?;

    c.g[V1][0] = 0x490000;
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x270));
    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
    FLEX_SPRINGS_CTOR.call(c, 0x0034_638c)?;

    c.g[AT][0] = 0x42c8_0000;
    c.mtc1(1, 0);
    c.g[V0][0] = 0xc;
    c.sw((c.g[S0][0] as u32).wrapping_add(0x44), c.g[V0][0]);
    c.g[T0][0] = sx(slot(0x30));
    c.swc1(0, (c.g[S0][0] as u32).wrapping_add(0x40));
    c.g[T1][0] = sx(slot(0x50));
    c.g[A0][0] = 0xffff_ffff_ffff_ffff;
    c.g[V1][0] = 3;
    // The first counted loop (four iterations: the local array's initialiser).
    loop {
        c.cycles += 7;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
        let again = c.g[V1][0] != c.g[A0][0];
        c.g[T2][0] = Addr((c.g[GP][0] as u32).wrapping_add(GFX_MANAGER_GP)).lw(c);
        if !again {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0034_63b0);
        }
    }
    c.cycles += 5;
    c.g[V0][0] = 3;
    c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    c.g[V0][0] = 3;
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    // The second counted loop.
    loop {
        c.cycles += 7;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
        let again = c.g[V0][0] != c.g[V1][0];
        c.g[A2][0] = 0;
        if !again {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0034_63e0);
        }
    }

    // The grid quad: GetMeshQuad of the graphics manager's world.
    c.cycles += 56;
    c.g[V1][0] = Addr((c.g[T2][0] as u32).wrapping_add(GFX_WORLD)).lw(c);
    c.g[A1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x18)).lw(c);
    c.g[A3][0] = c.g[SP][0];
    c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x308)).lh(c);
    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x30c)).lw(c);
    let get_quad = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, get_quad, 0x0034_6418)?;

    c.lwc1(4, slot(0));
    c.g[A1][0] = c.g[S2][0];
    c.lwc1(3, slot(4));
    c.g[A0][0] = c.g[S1][0];
    c.lwc1(2, slot(0xc));
    c.lwc1(1, slot(0x10));
    c.sub_s(2, 2, 4);
    c.lwc1(0, slot(0x14));
    c.sub_s(1, 1, 3);
    c.lwc1(4, slot(8));
    c.mul_s(12, 2, 2);
    c.swc1(2, slot(0x90));
    c.sub_s(0, 0, 4);
    c.swc1(1, slot(0x94));
    c.mul_s(3, 1, 1);
    c.mul_s(2, 0, 0);
    c.swc1(0, slot(0x98));
    c.add_s(12, 12, 3);
    c.add_s(12, 12, 2);
    c.sqrt_s(12, 12);
    FLEX_SPRINGS_INIT.call(c, 0x0034_6470)?;

    c.g[A0][0] = c.g[S0][0];
    FLEX_BUILD_MESH.call(c, 0x0034_6478)?;
    c.g[A0][0] = c.g[S0][0];
    FLEX_INIT_SEGMENT_MIDPOINTS.call(c, 0x0034_6480)?;
    c.g[A0][0] = c.g[S0][0];
    FLEX_UPDATE_VERTS.call(c, 0x0034_6488)?;

    // The instance flags: bit 1 cleared and bit 2 set, bit 5 cleared and bit 6 set.
    c.g[A2][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x18)).lw(c);
    c.g[A0][0] = 0xffff_ffff_ffff_0000;
    c.g[A0][0] |= 0xfffd;
    c.g[A1][0] = 0xffff_ffff_ffff_0000;
    c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(8)).lw(c);
    c.g[A1][0] |= 0xffdf;
    c.g[V0][0] = c.g[S0][0];
    frame.restore(c, S1, 0xc0);
    c.g[V1][0] &= c.g[A0][0];
    frame.restore(c, S2, 0xb0);
    c.g[V1][0] |= 4;
    frame.restore_ra(c, 0xa0);
    c.sw((c.g[A2][0] as u32).wrapping_add(8), c.g[V1][0]);
    c.g[A0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x18)).lw(c);
    frame.restore(c, S0, 0xd0);
    c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(8)).lw(c);
    c.g[V1][0] &= c.g[A1][0];
    c.g[V1][0] |= 0x40;
    c.sw((c.g[A0][0] as u32).wrapping_add(8), c.g[V1][0]);
    frame.close(c);
    Ok(())
}

/// `cFlexBridgeNode::cFlexBridgeNode` (0x3464e0), the replay-frame
/// constructor: the instance-node base, the springs loaded from the frame
/// (`s1`'s vtable slot 2 reads 0x30 bytes into the node), the mesh built, the
/// vertices updated. Returns `self`.
pub fn flex_bridge_ctor_2_2(c: &mut Cpu) {
    guest(c, flex_bridge_ctor_2_body);
}

pub(crate) fn flex_bridge_ctor_2_body(c: &mut Cpu) -> Flow {
    c.cycles += 33;
    let frame = Frame::open(c, 0x40);
    frame.save(c, S0, 0x30);
    frame.save(c, S1, 0x20);
    c.g[S0][0] = c.g[A0][0];
    c.g[S1][0] = c.g[A2][0];
    frame.save(c, S2, 0x10);
    frame.save_ra(c, 0);
    c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x20));
    FLEX_WORLD_CTOR_2.call(c, 0x0034_6504)?;

    c.g[V1][0] = 0x490000;
    c.g[A1][0] = c.g[S1][0];
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x270));
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
    FLEX_SPRINGS_LOAD.call(c, 0x0034_651c)?;

    c.g[A0][0] = c.g[S0][0];
    FLEX_BUILD_MESH.call(c, 0x0034_6524)?;

    c.g[V1][0] = Addr(c.g[S1][0] as u32).lw(c);
    c.g[A1][0] = c.g[S2][0];
    c.g[A2][0] = 0x30;
    c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x10)).lh(c);
    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x14)).lw(c);
    let read = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, read, 0x0034_6540)?;

    c.g[A0][0] = c.g[S0][0];
    FLEX_UPDATE_VERTS.call(c, 0x0034_6548)?;

    c.g[V0][0] = c.g[S0][0];
    frame.restore(c, S1, 0x20);
    frame.restore(c, S0, 0x30);
    frame.restore(c, S2, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// `DynamicParticleModifier_OnTransfer` (0x0034_6060): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn dynamic_particle_modifier_on_transfer_00346060(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = 0x1;
    c.sw((c.g[A0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
    ret(c);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::run_4 as run;

    use ssx3_ee as ee;

    // ------------------------------------------------------- effects / modifiers

    /// A real heap block of `size` bytes.
    pub(crate) fn alloc(c: &mut Cpu, size: u32) -> u32 {
        run(
            c,
            0x0031_7d70,
            ee::s10::f_00317d70,
            &[size as u64, 0x0048_0000, 0, 0],
        ) as u32
    }

    pub(crate) fn rng_word(seed: u32) -> u32 {
        0x9e37_79b9u32.wrapping_mul(seed.wrapping_add(1))
    }

    use ssx3_ee_rt::Cpu;

    // ------------------------------------------ DynamicParticleModifier_Render

    /// An emitter at `emitter` and its definition at `def` that the real
    /// `Emitter_InitDescriptor`/`Emitter_BuildDescriptor` handle quickly:
    /// random fields, start time negative, zero or positive, small grid
    /// sizes, rates; the default GS state, the random generator state and
    /// the gp-relative table `Emitter_BuildDescriptor` reads.
    pub(crate) fn emitter_def_setup(c: &mut Cpu, r: &mut Rng, seed: u32, emitter: u32, def: u32) {
        use crate::difftest::fill;
        const RAND_STATE: u32 = 0x0050_0000 - 0xfe8;
        for i in 0..0x190 / 4 {
            c.bus.write32(emitter + 4 * i, r.f32(50.0));
        }
        for i in 0..0xd8 / 4 {
            c.bus.write32(def + 4 * i, r.f32(20.0));
        }
        fill(c, r, 0x004f_f120, 4); // default GS state
                                    // Grid sizes.
        c.bus.write32(def, r.next_u32() % 8 + 1);
        c.bus.write32(def + 0x4, r.next_u32() % 8 + 1);
        let start = match seed % 4 {
            0 => 0.0f32.to_bits(),
            1 => r.f32(5.0) | 0x8000_0000,
            _ => r.f32(5.0) & 0x7fff_ffff,
        };
        c.bus.write32(def + 0x8, start);
        if seed % 5 != 0 {
            c.bus.write32(def + 0xc, 1.5f32.to_bits());
            c.bus.write32(emitter + 0x10 + 0x4c, 0.25f32.to_bits());
        }
        for i in 0..6 {
            c.bus.write32(RAND_STATE + 4 * i, r.next_u32());
        }
        let base = (GAME_GP as i32 - 0x2868) as u32;
        for i in 0..24 {
            c.bus.write32(base + 4 * i, r.f32(10.0));
        }
    }

    // -- 0x00345c90 DynamicParticleModifier_ctor ------------------------------

    use crate::difftest::events::driven;

    // -- HaloModifier_ctor --------------------------------------------------

    // -- ModifierList_PushBack ----------------------------------------------

    driven!(oc337_gen_push_back, ee::s11::f_00345720__generated);

    use crate::difftest::fakes;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    pub(crate) const NODE: u32 = DATA + 0x3_0000;

    pub(crate) const DEF: u32 = DATA + 0x3_0400;

    pub(crate) const MESH: u32 = DATA + 0x3_0800;

    pub(crate) const MESH_VT: u32 = DATA + 0x3_0900;

    pub(crate) const WORLD: u32 = DATA + 0x3_0c00;

    pub(crate) const GFX: u32 = DATA + 0x3_2000;

    pub(crate) const P_INST: u32 = DATA + 0x3_4000;

    pub(crate) const T_DATA: u32 = DATA + 0x3_4800;

    pub(crate) const FRAME: u32 = DATA + 0x3_5000;

    pub(crate) const FRAME_VT: u32 = DATA + 0x3_5100;

    /// Gate word and the bump pointer of the gated allocator fakes.
    pub(crate) const OC601_CTRL: u32 = DATA + 0xf_f000;

    pub(crate) const OC601_MAGIC: u32 = 0x4f43_3630;

    /// Bump-allocated blocks for the fake allocators.
    pub(crate) const OC601_HEAP: u32 = DATA + 0x20_0000;

    // Field offsets the tests write (the node, the instance record, the world).
    pub(crate) const NODE_INST: u32 = 0x18;

    pub(crate) const NODE_COUNT: u32 = 0x50;

    pub(crate) const DEF_MIN: u32 = 0x60;

    pub(crate) const WORLD_GRID_DELTA: u32 = 0x260;

    pub(crate) const WORLD_GRID_FN: u32 = 0x264;

    pub(crate) const WORLD_DEL_DELTA: u32 = 0x268;

    pub(crate) const WORLD_DEL_FN: u32 = 0x26c;

    pub(crate) const WORLD_QUAD_DELTA: u32 = 0x308;

    pub(crate) const WORLD_QUAD_FN: u32 = 0x30c;

    pub(crate) const MESH_VT_DELTA: u32 = 0x30;

    pub(crate) const MESH_VT_FN: u32 = 0x34;

    /// Gated fake: logs the call (`fakes::fake`) and returns to `ra`, or runs
    /// the body it replaced when the gate is off (the other tests' machines).
    macro_rules! gated {
        ($fake:ident, $prev:ident, $target:expr, $generated:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC601_CTRL) != OC601_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    /// Gated allocator fake: logged, and returns a bump block of the machine.
    macro_rules! gated_alloc {
        ($fake:ident, $prev:ident, $target:expr, $generated:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC601_CTRL) != OC601_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
                if c.pc == ra {
                    let bump = c.bus.read32(OC601_CTRL + 4);
                    c.bus.write32(OC601_CTRL + 4, bump + 0x400);
                    c.g[V0][0] = (OC601_HEAP + bump) as u64;
                }
            }
        };
    }

    gated!(
        oc601_fake_base_ctor,
        OC601_PREV_BASE_CTOR,
        0x0034_57c8,
        ee::s11::f_003457c8__generated
    );

    gated!(
        oc601_fake_emitter_ctor,
        OC601_PREV_EMITTER_CTOR,
        0x0037_0b60,
        ee::s12::f_00370b60__generated
    );

    gated!(
        oc601_fake_emitter_setup,
        OC601_PREV_EMITTER_SETUP,
        0x0037_0dc8,
        ee::s12::f_00370dc8__generated
    );

    gated!(
        oc601_fake_emitter_read,
        OC601_PREV_EMITTER_READ,
        0x0037_1318,
        ee::s12::f_00371318__generated
    );

    gated!(
        oc601_fake_emitter_update,
        OC601_PREV_EMITTER_UPDATE,
        0x0037_10d0,
        ee::s12::f_003710d0__generated
    );

    gated_alloc!(
        oc601_fake_alloc_named,
        OC601_PREV_ALLOC_NAMED,
        0x0031_7d70,
        ee::s10::f_00317d70__generated
    );

    gated_alloc!(
        oc601_fake_new,
        OC601_PREV_NEW,
        0x0031_7e30,
        ee::s10::f_00317e30__generated
    );

    gated!(
        oc601_fake_delete,
        OC601_PREV_DELETE,
        0x0031_7e98,
        ee::s10::f_00317e98__generated
    );

    gated!(
        oc601_fake_spatial,
        OC601_PREV_SPATIAL,
        0x0032_91e0,
        ee::s10::f_003291e0__generated
    );

    gated!(
        oc601_fake_get_nash,
        OC601_PREV_GET_NASH,
        0x002d_1be0,
        ee::s09::f_002d1be0__generated
    );

    gated!(
        oc601_fake_world_ctor,
        OC601_PREV_WORLD_CTOR,
        0x0034_fb00,
        ee::s11::f_0034fb00__generated
    );

    gated!(
        oc601_fake_world_ctor_2,
        OC601_PREV_WORLD_CTOR_2,
        0x0034_fb90,
        ee::s11::f_0034fb90__generated
    );

    gated!(
        oc601_fake_world_dtor,
        OC601_PREV_WORLD_DTOR,
        0x0034_fbf0,
        ee::s11::f_0034fbf0__generated
    );

    gated!(
        oc601_fake_springs_ctor,
        OC601_PREV_SPRINGS_CTOR,
        0x0035_3da8,
        ee::s11::f_00353da8__generated
    );

    gated!(
        oc601_fake_springs_dtor,
        OC601_PREV_SPRINGS_DTOR,
        0x0035_3db8,
        ee::s11::f_00353db8__generated
    );

    gated!(
        oc601_fake_springs_load,
        OC601_PREV_SPRINGS_LOAD,
        0x0035_3e80,
        ee::s11::f_00353e80__generated
    );

    gated!(
        oc601_fake_springs_init,
        OC601_PREV_SPRINGS_INIT,
        0x0035_3e08,
        ee::s11::f_00353e08__generated
    );

    gated!(
        oc601_fake_init_segments,
        OC601_PREV_INIT_SEGMENTS,
        0x0034_6d38,
        ee::s11::f_00346d38__generated
    );

    pub(crate) fn oc601_install() {
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_003457C8),
            oc601_fake_base_ctor,
            &OC601_PREV_BASE_CTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00370B60),
            oc601_fake_emitter_ctor,
            &OC601_PREV_EMITTER_CTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00370DC8),
            oc601_fake_emitter_setup,
            &OC601_PREV_EMITTER_SETUP,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00371318),
            oc601_fake_emitter_read,
            &OC601_PREV_EMITTER_READ,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003710D0),
            oc601_fake_emitter_update,
            &OC601_PREV_EMITTER_UPDATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc601_fake_alloc_named,
            &OC601_PREV_ALLOC_NAMED,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc601_fake_new,
            &OC601_PREV_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc601_fake_delete,
            &OC601_PREV_DELETE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003291E0),
            oc601_fake_spatial,
            &OC601_PREV_SPATIAL,
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D1BE0),
            oc601_fake_get_nash,
            &OC601_PREV_GET_NASH,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FB00),
            oc601_fake_world_ctor,
            &OC601_PREV_WORLD_CTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FB90),
            oc601_fake_world_ctor_2,
            &OC601_PREV_WORLD_CTOR_2,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FBF0),
            oc601_fake_world_dtor,
            &OC601_PREV_WORLD_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00353DA8),
            oc601_fake_springs_ctor,
            &OC601_PREV_SPRINGS_CTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00353DB8),
            oc601_fake_springs_dtor,
            &OC601_PREV_SPRINGS_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00353E80),
            oc601_fake_springs_load,
            &OC601_PREV_SPRINGS_LOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00353E08),
            oc601_fake_springs_init,
            &OC601_PREV_SPRINGS_INIT,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00346D38),
            oc601_fake_init_segments,
            &OC601_PREV_INIT_SEGMENTS,
        );
    }

    /// A fresh machine with the gated fakes armed and the bump heap reset.
    pub(crate) fn oc601_base(c: &mut Cpu, seed: u32, salt: u64) {
        oc601_install();
        let _ = fakes::machine(c, seed, 0x0601_0000 ^ salt, 10);
        c.bus.write32(OC601_CTRL, OC601_MAGIC);
        c.bus.write32(OC601_CTRL + 4, 0);
    }

    /// The graphics manager, its world with the grid, quad and delete slots
    /// (fakes), the mesh the grid returns, and a mesh vertex fill (a fake).
    pub(crate) fn oc601_world(c: &mut Cpu) {
        c.bus.write32(GAME_GP + GFX_MANAGER_GP, GFX);
        c.bus.write32(GFX + GFX_WORLD, WORLD);
        c.bus.write16(WORLD + WORLD_GRID_DELTA, 0);
        c.bus.write32(WORLD + WORLD_GRID_FN, fakes::FAKE + 0x40);
        c.bus.write16(WORLD + WORLD_QUAD_DELTA, 0);
        c.bus.write32(WORLD + WORLD_QUAD_FN, fakes::FAKE + 0x80);
        c.bus.write16(WORLD + WORLD_DEL_DELTA, 0);
        c.bus.write32(WORLD + WORLD_DEL_FN, fakes::FAKE + 0xc0);
        // Early fake calls return the mesh (CreateGridMesh is one of them).
        for i in 0..8 {
            c.bus.write32(LOG_RESULTS + 4 * i, MESH);
        }
        c.bus.write32(MESH + 4, MESH_VT);
        c.bus.write16(MESH_VT + MESH_VT_DELTA, 0);
        c.bus.write32(MESH_VT + MESH_VT_FN, fakes::FAKE + 0x100);
    }

    /// The bridge node with an empty grid (count 0, so the real build and
    /// update bodies take their short path), its instance record, the
    /// graphics manager, and the spring/mesh callees as fakes.
    pub(crate) fn ctor_setup(c: &mut Cpu, seed: u32) {
        oc601_base(c, seed, 0x3450);
        oc601_world(c);
        let mut r = Rng(0x3450 ^ seed as u64);
        c.bus.write32(NODE + NODE_INST, DEF);
        c.bus.write32(NODE + NODE_COUNT, 0);
        for k in 0..6u32 {
            c.bus.write32(DEF + DEF_MIN + 4 * k, r.f32(50.0));
        }
        c.g[A0][0] = NODE as u64;
        c.g[A1][0] = (seed % 4) as u64;
        c.g[A2][0] = P_INST as u64;
        c.g[A3][0] = T_DATA as u64;
        c.pc = 0x0034_6350;
    }

    #[test]
    fn flex_bridge_ctor_matches() {
        fakes::covered(
            ee::s11::f_00346350__generated,
            flex_bridge_ctor,
            120,
            &|c, seed| ctor_setup(c, seed),
        );
    }

    /// The replay-frame constructor: its vtable slot 0x14 reads the
    /// 0x30-byte block the node keeps.
    pub(crate) fn ctor_2_setup(c: &mut Cpu, seed: u32) {
        oc601_base(c, seed, 0x3464);
        oc601_world(c);
        c.bus.write32(NODE + NODE_INST, DEF);
        c.bus.write32(NODE + NODE_COUNT, 0);
        c.bus.write32(FRAME, FRAME_VT);
        c.bus.write16(FRAME_VT + 0x10, 0x20);
        c.bus.write32(FRAME_VT + 0x14, fakes::FAKE + 0x140);
        c.g[A0][0] = NODE as u64;
        c.g[A1][0] = (seed % 4) as u64;
        c.g[A2][0] = FRAME as u64;
        c.pc = 0x0034_64e0;
    }

    #[test]
    fn flex_bridge_ctor_2_matches() {
        fakes::covered(
            ee::s11::f_003464e0__generated,
            flex_bridge_ctor_2_2,
            120,
            &|c, seed| ctor_2_setup(c, seed),
        );
    }

    pub(crate) use crate::game::object::railmodifier::tests::leaf_fill;

    /// `DynamicParticleModifier_OnTransfer` (0x0034_6060) against the generated body.
    #[test]
    fn dynamic_particle_modifier_on_transfer_00346060_matches() {
        check(
            ee::s11::f_00346060__generated,
            dynamic_particle_modifier_on_transfer_00346060,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x346060, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }
}

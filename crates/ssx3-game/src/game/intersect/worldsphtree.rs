//! `src/intersect/worldsphtree.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::VSlot;
use crate::events;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const WORLD_PAINTER_LOOKUP_CELL: Callee = Callee {
        addr: 0x002c_0a10,
        f: ee::s08::WorldPainterQuery_LookupCell,
    };

    pub const WORLD_SOUND_QUERY_TREE_NODE: Callee = Callee {
        addr: 0x002b_83f8,
        f: ee::s08::cWorldSound_QueryTreeNode,
    };

    pub const WP_DATA_FIND_CELL_INDEX: Callee = Callee {
        addr: 0x002b_af90,
        f: ee::s08::WPData_FindCellIndex,
    };

    pub const ANIM_OBJECT_GET_NODE_INTERSECT_MATRIX: Callee = Callee {
        addr: 0x0034_e320,
        f: ee::s11::AnimObject_GetNodeIntersectMatrix,
    };

    pub const RAIL_MODIFIER_FIND_CLOSEST_POINT: Callee = Callee {
        addr: 0x0035_c698,
        f: ee::s11::RailModifier_FindClosestPoint,
    };

    pub const FLEX_RAIL_FIND_CLOSEST_POINT: Callee = Callee {
        addr: 0x0034_8290,
        f: ee::s11::FlexRail_FindClosestPoint,
    };

    pub const RAIL_FIND_NEAREST_POINT: Callee = Callee {
        addr: 0x0033_5128,
        f: ee::s11::Rail_FindNearestPoint,
    };

    pub const MEMCARD_SJIS_CHAR_TO_ASCII: Callee = Callee {
        addr: 0x002c_2430,
        f: ee::s08::f_002c2430,
    };

    pub const PS2_MEMCARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::f_002c48c0,
    };

    pub const POSITION_MODIFIER_CTOR: Callee = Callee {
        addr: 0x0035_6eb8,
        f: ee::s11::f_00356eb8,
    };

    pub const MOD_OBJ_SET_TRANSFORM_MODIFIER: Callee = Callee {
        addr: 0x0035_54b0,
        f: ee::s11::f_003554b0,
    };

    pub const SSX_AUDIO_SYSTEM_RESTART_PEAK_MUSIC: Callee = Callee {
        addr: 0x0028_ef90,
        f: ee::s07::f_0028ef90,
    };

    pub const SONG_INSTANCE_GET_BEAT_MS: Callee = Callee {
        addr: 0x002b_2690,
        f: ee::s08::f_002b2690,
    };

    pub const SONG_INSTANCE_GET_POSITION_MS: Callee = Callee {
        addr: 0x002b_2600,
        f: ee::s08::f_002b2600,
    };

    pub const SSX_AUDIO_SYSTEM_IS_TRACK_ID_GROUP2: Callee = Callee {
        addr: 0x002a_41c8,
        f: ee::s08::f_002a41c8,
    };

    pub const SSX_AUDIO_SYSTEM_IS_TRACK_ID_GROUP3: Callee = Callee {
        addr: 0x002a_4238,
        f: ee::s08::f_002a4238,
    };
}

/// Contact record (0x80 bytes) fields written here.
pub(crate) mod contact {}

// ---------------------------------------------------------------------------
// Cells.

/// `WorldObject` fields.
pub(crate) mod obj {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

pub(crate) mod addr {}

/// The other gathers this function calls (through their generated aliases).
pub(crate) mod gather_callee {}

// ---------------------------------------------------------------------------
// Anim objects: advance a parameter toward its loop bounds.

// ---------------------------------------------------------------------------
// Boost modifier.

// ---------------------------------------------------------------------------
// Small register helpers.

/// `lw` through the CPU load path (sign-extended).
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

/// The address `reg + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// `lwc1`.
#[inline(always)]
pub(crate) fn fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    Addr(a).read_fpu(c)
}

/// `swc1` of FPU register `f`.
#[inline(always)]
pub(crate) fn store_fpr(c: &mut Cpu, f: usize, a: u32) {
    let v = FpuF32(c.f[f]);
    Addr(a).write_fpu(c, v);
}

/// `sw` of a register.
#[inline(always)]
pub(crate) fn sw_reg(c: &mut Cpu, a: u32, reg: usize) {
    let v = c.g[reg][0];
    c.sw(a, v);
}

/// `p + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A gcc 2.9x virtual call `vt[slot](obj + delta)`: reads the slot (`lh`
/// delta, `lw` function), leaves the function in `func_reg` and the
/// adjusted `this` in a0, and calls through the function table.
#[inline]
pub(crate) fn virtual_call(
    c: &mut Cpu,
    obj: u64,
    vt: u64,
    slot: u32,
    func_reg: usize,
    ret: u32,
) -> Flow {
    let m = VSlot::read(c, vt, slot);
    c.g[func_reg][0] = m.func;
    c.g[A0][0] = m.this(obj);
    call_ptr(c, m.func as u32, ret)
}

// ---------------------------------------------------------------------------
// Overlap lists.

/// The current stack pointer (the frame moves it, so read it afresh).
#[inline(always)]
pub(crate) fn sp_2(c: &Cpu) -> u32 {
    c.g[SP][0] as u32
}

// ---------------------------------------------------------------------------
// Overlap list: collide objects.

// ---------------------------------------------------------------------------
// Overlap list: nearest rail.

/// `int OverlapList_FindNearestRail(sOverlapList* self, const sVec4* pos,
/// void* a2, int mask, float r)` (0x00334680): for every rail object of the
/// list whose type passes the mask, find the point closest to `pos` (rails
/// via `RailModifier_FindClosestPoint`/`FlexRail_FindClosestPoint`, plain
/// rails via `Rail_FindNearestPoint`) and keep the nearest contact; returns
/// the number of contacts found. The sphere `r` around `pos` is the query
/// volume (`box.min = pos - r`, `box.max = pos + r`).
pub fn overlap_list_find_nearest_rail(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0xe0);
        c.mtc1(0, 0); // f0 = 0
        frame.save(c, S0, 0xd0);
        frame.save(c, S2, 0xb0);
        c.g[S0][0] = c.g[A1][0]; // pos
        frame.save(c, S3, 0xa0);
        c.g[S2][0] = 0; // i
        frame.save(c, S4, 0x90);
        c.g[S3][0] = c.g[A3][0]; // mask
        frame.save(c, S5, 0x80);
        c.g[S4][0] = c.g[A2][0]; // a2
        frame.save(c, S6, 0x70);
        c.g[S5][0] = c.g[A0][0]; // self
        frame.save(c, S7, 0x60);
        frame.save(c, S1, 0xc0);
        frame.save(c, FP, 0x50);
        frame.save_ra(c, 0x40);
        c.lq(2, c.g[S0][0] as u32);
        c.swc1(12, p(sp_2(c), 0x28));
        c.sq(2, p(sp_2(c), 0x10));
        c.swc1(0, p(sp_2(c), 0x2c));
        c.sw(p(sp_2(c), 0x30), 0); // cnt
        c.swc1(0, p(sp_2(c), 0x34)); // dist
        c.sq(2, sp_2(c));
        c.swc1(12, p(sp_2(c), 0x20));
        c.swc1(12, p(sp_2(c), 0x24));
        c.lqc2(3, sp_2(c));
        c.lqc2(4, p(sp_2(c), 0x20));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, sp_2(c));
        c.lqc2(3, p(sp_2(c), 0x10));
        c.lqc2(4, p(sp_2(c), 0x20));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, p(sp_2(c), 0x10));
        c.g[V0][0] = Addr(p(c.g[S5][0] as u32, 0x210)).lw(c); // count
        let empty = c.g[V0][0] == 0;
        c.g[FP][0] = 0x2; // FP holds the "rail modifier" type
        if !empty {
            c.cycles += 3;
            c.g[S7][0] = 0x3; // "flex rail" type
            c.g[S6][0] = 0x1; // "rail" type
            c.g[S1][0] = sx(p(c.g[S5][0] as u32, 0x214)); // &items[0]
            loop {
                c.cycles += 4;
                c.g[A0][0] = Addr(p(c.g[S1][0] as u32, 0)).lw(c); // object
                c.g[V0][0] = Addr(p(c.g[A0][0] as u32, 8)).lw(c); // type
                let is_modifier = c.g[V0][0] == c.g[FP][0];
                c.g[A1][0] = c.g[SP][0];
                let mut finished = false;
                if is_modifier {
                    c.cycles += 10;
                    c.g[A0][0] = Addr(p(c.g[A0][0] as u32, 0xc)).lw(c);
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = c.g[S0][0];
                    c.g[T0][0] = c.g[S3][0];
                    c.g[T1][0] = sx(p(sp_2(c), 0x30));
                    c.g[T2][0] = sx(p(sp_2(c), 0x34));
                    c.g[T3][0] = c.g[S4][0];
                    callee::RAIL_MODIFIER_FIND_CLOSEST_POINT.call(c, 0x0033_4750)?;
                    c.g[V0][0] = Addr(p(c.g[S5][0] as u32, 0x210)).lw(c);
                    finished = true;
                }
                if !finished {
                    c.cycles += 2;
                    let is_flex = c.g[V0][0] == c.g[S7][0];
                    c.g[A2][0] = c.g[SP][0];
                    if is_flex {
                        c.cycles += 9;
                        c.g[A0][0] = Addr(p(c.g[A0][0] as u32, 0xc)).lw(c);
                        c.g[A3][0] = c.g[S0][0];
                        c.g[T0][0] = c.g[S3][0];
                        c.g[T1][0] = sx(p(sp_2(c), 0x30));
                        c.g[T2][0] = sx(p(sp_2(c), 0x34));
                        c.g[T3][0] = c.g[S4][0];
                        callee::FLEX_RAIL_FIND_CLOSEST_POINT.call(c, 0x0033_477c)?;
                        c.g[V0][0] = Addr(p(c.g[S5][0] as u32, 0x210)).lw(c);
                        finished = true;
                    }
                }
                if !finished {
                    c.cycles += 2;
                    if c.g[V0][0] != c.g[S6][0] {
                        c.g[V0][0] = Addr(p(c.g[S5][0] as u32, 0x210)).lw(c);
                    } else {
                        // A plain rail: only when the object's flags pass.
                        c.cycles += 5;
                        c.g[V1][0] = Addr(p(c.g[A0][0] as u32, 0x68)).lw(c);
                        c.g[V0][0] = Addr(p(c.g[V1][0] as u32, 0x1c)).lw(c);
                        c.g[V0][0] = c.g[V0][0] & c.g[S3][0];
                        let masked_out = c.g[V0][0] == 0;
                        c.g[A1][0] = c.g[SP][0];
                        if !masked_out {
                            c.cycles += 5;
                            c.g[A2][0] = c.g[S0][0];
                            c.g[A3][0] = sx(p(sp_2(c), 0x30));
                            c.g[T0][0] = sx(p(sp_2(c), 0x34));
                            c.g[T1][0] = c.g[S4][0];
                            callee::RAIL_FIND_NEAREST_POINT.call(c, 0x0033_47b4)?;
                        }
                        c.cycles += 1;
                        c.g[V0][0] = Addr(p(c.g[S5][0] as u32, 0x210)).lw(c);
                    }
                }
                c.cycles += 4;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(1));
                c.g[V0][0] = (c.g[S2][0] < c.g[V0][0]) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(4));
                if more {
                    if events::event_due(c) {
                        events::deliver_event_here(c, 0x0033_4720);
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 13;
        c.g[V0][0] = Addr(p(sp_2(c), 0x30)).lw(c); // contacts found
        frame.restore(c, 16, 0xd0);
        frame.restore(c, 17, 0xc0);
        frame.restore(c, 18, 0xb0);
        frame.restore(c, 19, 0xa0);
        frame.restore(c, 20, 0x90);
        frame.restore(c, 21, 0x80);
        frame.restore(c, 22, 0x70);
        frame.restore(c, 23, 0x60);
        frame.restore(c, FP, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// AnimObject_KillRestorable / MultiParticle_Update.

// ---------------------------------------------------------------------------
// Vtable forwarders: `obj->slot(a1, a2)` where the vtable pointer is the
// first word of the argument object.

/// Forward to slot `slot` of the vtable found at the first word of `a1`.
/// `a1_off` selects `a1 = self + off` (else `a1 = self`).
pub(crate) fn forward_to_arg_vtable(
    c: &mut Cpu,
    ret: u32,
    slot: u32,
    a2: u32,
    a1_off: Option<u32>,
) -> Flow {
    c.cycles += 13;
    let frame = Frame::open(c, 0x10);
    let target = c.g[A1][0];
    c.g[A3][0] = target;
    frame.save_ra(c, 0);
    c.g[A1][0] = match a1_off {
        Some(off) => sx(r32(c, A0).wrapping_add(off)),
        None => c.g[A0][0],
    };
    c.g[A2][0] = sx(a2);
    let vt = Addr(target as u32).lw(c);
    c.g[V1][0] = vt;
    let m = VSlot::read(c, vt, slot);
    c.g[V0][0] = m.func;
    c.g[A0][0] = m.this(target);
    call_ptr(c, m.func as u32, ret)?;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// World object save family.

/// The shared save tail: run the type's `save` prelude, then call the stream's
/// serialiser slot (`vt[1]`) on `obj + off` for `size` bytes.
pub(crate) fn save_field_block(
    c: &mut Cpu,
    pre: Callee,
    off: u32,
    size: u32,
    r1: u32,
    r2: u32,
) -> Flow {
    c.cycles += 19;
    let frame = Frame::open(c, 0x30);
    frame.save(c, S0, 0x20);
    frame.save(c, S1, 0x10);
    c.g[S0][0] = c.g[A1][0];
    frame.save_ra(c, 0);
    let obj = r32(c, A0);
    c.g[S1][0] = c.g[A0][0];
    pre.call(c, r1)?;
    c.g[V1][0] = Addr(r32(c, S0)).lw(c);
    c.g[A1][0] = sx(obj.wrapping_add(off));
    c.g[A2][0] = size as u64;
    c.g[A0][0] = Addr(r32(c, V1)).off(8).lh(c);
    c.g[V0][0] = Addr(r32(c, V1)).off(0xc).lw(c);
    let target = r32(c, V0);
    c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
    call_ptr(c, target, r2)?;
    frame.restore(c, S0, 0x20);
    frame.restore(c, S1, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Objects and world.

// ---------------------------------------------------------------------------
// Collision primitives (intersect/riderspheretree.cpp).

// ---------------------------------------------------------------------------
// Rail_FindNearestPoint: the rail's bounding box test, then two VU0 passes
// (five control points, then 24 samples along the segment) tracking the
// closest point on the rail and its normal/tangent frame.

// ---------------------------------------------------------------------------
// Object constructors / destructors and small managers.

// ---------------------------------------------------------------------------
// Modifiers.

// ---------------------------------------------------------------------------
// 0x00330540 CollSphereTree_OverlapsAABB
// ---------------------------------------------------------------------------

pub(crate) mod gather_all_list {}

pub(crate) mod gather_all_node {}

pub(crate) mod dist {}

pub(crate) mod nash {}

pub(crate) mod tree_node {}

pub(crate) mod nash_frame {}

// ---------------------------------------------------------------------------
// OverlapList_FindNearestRail (0x334680, worldsphtree.cpp)

// ---------------------------------------------------------------------------
// Nash_CollideVolume

pub(crate) mod oc230_nash {}

pub(crate) mod teeter {}

pub(crate) mod gather_type2_list {}

pub(crate) mod anim_ctor_callee {}

// ---------------------------------------------------------------------------
// Debounce_ctor_2 (0x342c08)

// ---------------------------------------------------------------------------
// AnimTeeter_ctor (0x3421a0)

// ------------------------------------------- Cell_CollideColumnRecursive

// ---------------------------------------------------------------------------
// AIFwdDiffCacheEntry_ctor.

// Stack frame of the cell walk: the child's key `{ level, x, y, z }` at sp+0,
// then one flag word per overlap test (1 when the sub-cell's expanded range
// overlaps the box; `cx`/`cy`/`cz` when the sub-cell is fully inside it).

// ---------------------------------------------------------------------------
// Small helpers: frame words, the flags, and the FPU (COP1) registers.

// ---------------------------------------------------------------------------
// The overlap tests of the cell's eight children, in the original's order.
// Each block returns the flags it stores in the frame; `false` from
// `overlap_flags` is the original's early `return` (the cell is not in the box).

// ---------------------------------------------------------------------------
// The children.

// ---------------------------------------------------------------------------
// The body and the entry.

// The cBoostNode constructor's callees and globals.

// cBoostNode_applyBoost callees.

#[cfg(test)]
pub(crate) mod tests {

    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::SEEDS_4;

    pub(crate) use crate::game::worldpainter::quadtree::tests::put_vtable;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    pub(crate) const SEEDS: u32 = 250;

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    /// A float in [lo, hi).
    pub(crate) fn uf(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    /// Sub-object vtable: 0x130/0x138 (`Collide_VolumeObject` delegate),
    /// 0x160 (active), 0x168 (box); volume vtable: 0x20 (triangle test);
    /// painter vtable: 0x210, 0x220, 0x228.
    pub(crate) const VT_SUB: u32 = DATA + 0x3_0000;

    pub(crate) const VT_VOL: u32 = DATA + 0x3_0400;

    pub(crate) const VT_PAINTER: u32 = DATA + 0x3_0600;

    /// The box the fake 0x168 returns.
    pub(crate) const BOX2: u32 = DATA + 0x3_0800;

    pub(crate) fn put_vtables(c: &mut Cpu, r: &mut Rng) {
        for (i, off) in [0x130u32, 0x138, 0x160, 0x168].into_iter().enumerate() {
            c.bus.write16(VT_SUB + off, 0);
            c.bus.write32(VT_SUB + off + 4, FAKE + 0x10 * i as u32);
        }
        c.bus.write16(VT_VOL + 0x20, 0);
        c.bus.write32(VT_VOL + 0x24, FAKE + 0x40);
        for (i, off) in [0x210u32, 0x220, 0x228].into_iter().enumerate() {
            c.bus.write16(VT_PAINTER + off, 0);
            c.bus
                .write32(VT_PAINTER + off + 4, FAKE + 0x50 + 0x10 * i as u32);
        }
        // BOX2: min at +0, max at +0x10.
        for k in 0..3 {
            let lo = uf(r, -5.0, 5.0);
            c.bus.write32(BOX2 + 4 * k, f(lo));
            c.bus.write32(BOX2 + 0x10 + 4 * k, f(lo + uf(r, 0.0, 3.0)));
        }
    }

    /// `fakes::fake_call`, then a result that depends on the method.
    pub(crate) fn fake_varied(c: &mut Cpu, target: u32) {
        fake_call(c, target);
        let h = c.g[V1][0];
        match target.wrapping_sub(FAKE) {
            0x00 => {}                                              // delegate (non-null)
            0x10 => c.g[V0][0] = h & 3,                             // contacts added
            0x20 => c.g[V0][0] = ((h >> 8) & 3 != 0) as u64,        // active
            0x30 => c.g[V0][0] = BOX2 as u64,                       // box
            0x40 | 0x60 => c.g[V0][0] = ((h >> 4) & 3 != 0) as u64, // hit / entered
            _ => {}
        }
    }

    pub(crate) fn setup_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.hooks.miss = fake_varied;
        put_vtables(c, &mut r);
        r
    }

    pub(crate) const SEEDS_2: u32 = 200;

    pub(crate) fn put_v(c: &mut Cpu, at: u32, v: [f32; 4]) {
        for (k, x) in v.iter().enumerate() {
            c.bus.write32(at + 4 * k as u32, f(*x));
        }
    }

    /// Not listed in `OVERRIDES`: the rail finders it calls
    /// (`RailModifier_FindClosestPoint`, `FlexRail_FindClosestPoint`,
    /// `Rail_FindNearestPoint`) are dispatchers that need real rail data, so
    /// the test only reaches the loop and the masked-out rail object. The
    /// port stays here for the call paths to be tested on real data.
    #[test]
    fn overlap_list_find_nearest_rail_matches() {
        const LIST: u32 = DATA + 0x1000;
        const POS: u32 = DATA + 0x2000;
        const POS2: u32 = DATA + 0x2100;
        const NODES: u32 = DATA + 0x4000;
        check(
            ssx3_ee::s11::f_00334680,
            overlap_list_find_nearest_rail,
            SEEDS_2,
            &|c, seed| {
                let _r = machine(c, seed, 0x4007, 0);
                let count = if seed % 5 == 0 { 0 } else { 1 + seed % 3 };
                c.bus.write32(LIST + 0x210, count);
                for i in 0..count {
                    let node = NODES + 0x100 * i;
                    // Plain rails (type 1) whose flags fail the mask, and
                    // objects of no rail type at all.
                    c.bus.write32(node + 8, if seed % 3 == 0 { 1 } else { 0 });
                    c.bus.write32(node + 0x68, node + 0x90);
                    c.bus.write32(node + 0x90 + 0x1c, 0);
                    c.bus.write32(LIST + 0x214 + 4 * i, node);
                }
                put_v(c, POS, [4.0, 3.0, 2.0, 0.0]);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = sx(POS);
                c.g[A2][0] = sx(POS2);
                c.g[A3][0] = sx(0xffff_ffff);
                c.f[12] = f(1.0);
            },
        );
    }

    // -------------------------------------------------- vtable forwarders

    /// The wrappers whose vtable comes from the argument object.
    pub(crate) fn forward_setup(c: &mut Cpu, seed: u32, salt: u64, slot: u32) {
        let mut r = machine(c, seed, salt, 0);
        let obj = DATA + 0x100;
        let arg = DATA + 0x300;
        let vt = put_vtable(c, &mut r, DATA + 0x800, &[slot]);
        c.bus.write32(arg, vt);
        c.g[A0][0] = sx(obj);
        c.g[A1][0] = sx(arg);
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
        fill(c, &mut r, obj, 8);
    }

    /// A stream whose first word is a vtable with slot `off` pointing at the
    /// fake callee.
    pub(crate) fn fake_stream(c: &mut Cpu, r: &mut Rng, stream: u32, off: u32) {
        clear(c, stream, 0x40);
        let vt = vtable(c, r, &[off]);
        c.bus.write32(stream, vt);
    }

    // ------------------------------------------------------------------
    // World object save family.

    /// A save-function test: a dummy object, a stream whose vtable slot 8 is a
    /// fake serialiser, and the type's `save` prelude reading the stream.
    pub(crate) fn save_test(generated: GuestFn, hand: GuestFn, salt: u64, off: u32) {
        check(generated, hand, SEEDS_4, &move |c, seed| {
            let mut r = machine(c, seed, salt, 0);
            let this = DATA + 0x100;
            let stream = DATA + 0x400;
            clear(c, this, 0x300);
            fake_stream(c, &mut r, stream, 8);
            c.bus
                .write32(this + off, if seed % 3 == 0 { 0 } else { DATA + 0x800 });
            clear(c, DATA + 0x800, 0x40);
            c.g[A0][0] = sx(this);
            c.g[A1][0] = sx(stream);
        });
    }

    // ------------------------------------------------------------------
    // Objects and world.

    // ------------------------------------------------------------------
    // Collision.

    // ------------------------------------------------------ transform/boost/sphere

    // -- 0x00330540 CollSphereTree_OverlapsAABB -------------------------

    // ---- Collide_VolumeObject (0x334888) ----

    pub(crate) mod volume {}

    use ssx3_ee_rt::Cpu;

    // -- AnimTeeter_ctor -----------------------------------------------------

    // ------------------------------------ Cell_CollideColumnRecursive

    // ------------------------------------------------ AIFwdDiffCacheEntry_ctor

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) const CTX_2: u32 = DATA + 0x1000;

    pub(crate) const CTX2_3: u32 = DATA + 0x1100;

    pub(crate) const BOX_3: u32 = DATA + 0x1200;

    pub(crate) const NODE_2: u32 = DATA + 0x2000;

    pub(crate) const CELL_2: u32 = DATA + 0x1300;

    pub(crate) const LEAF: u32 = DATA + 0x3000;

    pub(crate) const ITEMS: u32 = DATA + 0x8000;

    pub(crate) fn f32bits(v: f32) -> u32 {
        v.to_bits()
    }

    /// A level-12 cell whose eight children are null or leaves (level 11),
    /// an object list of rail / flex-rail / other items on the node, and a
    /// box that overlaps some child cells and contains others.
    pub(crate) fn setup_4(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0xed60, 0);
        c.bus.write32(GAME_GP_02CC4, f32bits(0.2));
        for i in 0..0x40u32 {
            c.bus.write32(CTX_2 + 4 * i, r.next_u32() & 0x3f);
            c.bus.write32(CTX2_3 + 4 * i, r.next_u32() & 0x3f);
        }
        c.bus.write32(CELL_2, if seed % 7 == 0 { 11 } else { 12 });
        for k in 1..4u32 {
            c.bus.write32(CELL_2 + 4 * k, r.next_u32() % 3);
        }
        let lo = |r: &mut crate::difftest::Rng| f32bits((r.next_u32() % 9000) as f32 - 1000.0);
        let mut mins = [0f32; 3];
        for k in 0..3u32 {
            mins[k as usize] = (r.next_u32() % 9000) as f32 - 1000.0;
            c.bus.write32(BOX_3 + 4 * k, f32bits(mins[k as usize]));
        }
        let _ = lo;
        for k in 0..3u32 {
            let span = if seed % 3 == 0 {
                20000.0
            } else {
                (r.next_u32() % 7000) as f32
            };
            c.bus
                .write32(BOX_3 + 0x10 + 4 * k, f32bits(mins[k as usize] + span));
        }
        for k in 0..8u32 {
            let leaf = LEAF + 0x100 * k;
            let present = r.next_u32() % 4 != 0;
            c.bus
                .write32(NODE_2 + 4 * k, if present { leaf } else { 0 });
        }
        // Object list: 0..3 items.
        let n = r.next_u32() % 4;
        let mut head = 0;
        for k in 0..n {
            let it = ITEMS + 0x40 * k;
            c.bus.write32(it, head);
            c.bus.write32(it + 8, 1 + r.next_u32() % 3);
            c.bus.write32(it + 0xc, ITEMS + 0x1000 + 0x100 * k);
            head = it;
        }
        c.bus.write32(NODE_2 + 0x28, head);
        c.g[A0][0] = (seed % 2) as u64;
        c.g[A1][0] = CTX_2 as u64;
        c.g[A2][0] = CTX2_3 as u64;
        c.g[A3][0] = BOX_3 as u64;
        c.g[T0][0] = NODE_2 as u64;
        c.g[T1][0] = CELL_2 as u64;
        c.pc = 0x0033_ed60;
    }

    pub(crate) const GAME_GP_02CC4: u32 = crate::difftest::GAME_GP - 0x2cc4;

    #[test]
    fn cell_find_rail_recursive_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup_4(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s11::f_0033ed60__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 20, "paths: {} {seen:?}", seen.len());
    }

    pub(crate) const SELF: u32 = DATA;

    pub(crate) const GRID: u32 = DATA + 0x4000;

    pub(crate) const BOX_4: u32 = DATA + 0x1200;

    pub(crate) const TREES: u32 = DATA + 0x6000;

    pub(crate) const LEAVES: u32 = DATA + 0x10000;

    /// The eight grid cells (key at `+0`, tree at `+0x10`, stride 0x14),
    /// trees with null or leaf children, and a box that classifies
    /// differently against each cell.
    pub(crate) fn setup_5(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1e90, 0);
        for k in 0..6u32 {
            c.bus
                .write32(crate::difftest::GAME_GP - 0x2d44 - 4 * k, f32bits(0.2));
        }
        c.bus.write32(SELF, GRID);
        c.bus.write32(GRID + 0xa0, r.next_u32() & 0xff);
        for i in 0..8u32 {
            let cell = GRID + 0x14 * i;
            c.bus.write32(cell, 12);
            c.bus.write32(cell + 4, i & 1);
            c.bus.write32(cell + 8, (i >> 1) & 1);
            c.bus.write32(cell + 0xc, (i >> 2) & 1);
            let tree = TREES + 0x400 * i;
            c.bus
                .write32(cell + 0x10, if r.next_u32() % 5 == 0 { 0 } else { tree });
            for k in 0..8u32 {
                let present = r.next_u32() % 3 != 0;
                c.bus.write32(
                    tree + 4 * k,
                    if present {
                        LEAVES + 0x100 * (8 * i + k)
                    } else {
                        0
                    },
                );
            }
        }
        let mut mins = [0f32; 3];
        for k in 0..3u32 {
            mins[k as usize] = (r.next_u32() % 10000) as f32 - 2000.0;
            c.bus.write32(BOX_4 + 4 * k, f32bits(mins[k as usize]));
        }
        for k in 0..3u32 {
            let span = if seed % 3 == 0 {
                30000.0
            } else {
                (r.next_u32() % 6000) as f32
            };
            c.bus
                .write32(BOX_4 + 0x10 + 4 * k, f32bits(mins[k as usize] + span));
        }
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = BOX_4 as u64;
        c.pc = 0x0033_1e90;
    }

    #[test]
    fn overlap_list_gather_objects_and_instances_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup_5(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s11::f_00331e90__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 20, "paths: {} {seen:?}", seen.len());
    }

    pub(crate) const CELL_3: u32 = DATA + 0x4000;

    pub(crate) const POINT: u32 = DATA + 0x1200;

    pub(crate) const OUT_A: u32 = DATA + 0x1300;

    pub(crate) const OUT_B: u32 = DATA + 0x1400;

    pub(crate) const TREE: u32 = DATA + 0x6000;

    /// A cell (key at `+0`, tree at `+0x10`) holding a tree with an object
    /// list of rails / flex rails and null or leaf children; a query point
    /// and radius around it.
    pub(crate) fn setup_6(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x7a48, 0);
        for k in 0..6u32 {
            c.bus
                .write32(crate::difftest::GAME_GP - 0x2d44 - 4 * k, f32bits(0.2));
        }
        c.bus.write32(CELL_3, 12);
        c.bus.write32(CELL_3 + 4, r.next_u32() % 2);
        c.bus.write32(CELL_3 + 8, r.next_u32() % 2);
        c.bus.write32(CELL_3 + 0xc, r.next_u32() % 2);
        c.bus
            .write32(CELL_3 + 0x10, if seed % 9 == 0 { 0 } else { TREE });
        for k in 0..8u32 {
            let present = r.next_u32() % 3 != 0;
            c.bus
                .write32(TREE + 4 * k, if present { LEAVES + 0x100 * k } else { 0 });
        }
        let n = r.next_u32() % 4;
        let mut head = 0;
        for k in 0..n {
            let it = ITEMS + 0x40 * k;
            c.bus.write32(it, head);
            c.bus.write32(it + 8, 1 + r.next_u32() % 3);
            c.bus.write32(it + 0xc, ITEMS + 0x1000 + 0x100 * k);
            head = it;
        }
        c.bus.write32(TREE + 0x28, head);
        for k in 0..3u32 {
            c.bus
                .write32(POINT + 4 * k, f32bits((r.next_u32() % 9000) as f32 - 500.0));
        }
        c.bus.write32(POINT + 12, f32bits(1.0));
        c.g[T0][0] = f32bits((r.next_u32() % 3000) as f32 + 50.0) as u64;
        c.mtc1(T0, 12);
        c.g[A0][0] = CELL_3 as u64;
        c.g[A1][0] = POINT as u64;
        c.g[A2][0] = OUT_A as u64;
        c.g[A3][0] = OUT_B as u64;
        c.pc = 0x0033_7a48;
    }

    #[test]
    fn nash_find_nearest_rail_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup_6(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s11::f_00337a48__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 10, "paths: {} {seen:?}", seen.len());
    }

    pub(crate) const CTX_3: u32 = DATA + 0x1000;

    pub(crate) const CTX2_4: u32 = DATA + 0x1100;

    pub(crate) const BOX_5: u32 = DATA + 0x1200;

    pub(crate) const NODE_3: u32 = DATA + 0x2000;

    pub(crate) const CELL_4: u32 = DATA + 0x1300;

    /// A level-12 cell whose eight children are null or leaves (level 11),
    /// an object list of rail / flex-rail / other items on the node, and a
    /// box that overlaps some child cells and contains others.
    pub(crate) fn setup_7(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x8920, 0);
        for k in 0..6u32 {
            c.bus
                .write32(crate::difftest::GAME_GP - 0x2d44 - 4 * k, f32bits(0.2));
        }
        for i in 0..0x40u32 {
            c.bus.write32(CTX_3 + 4 * i, r.next_u32() & 0x3f);
            c.bus.write32(CTX2_4 + 4 * i, r.next_u32() & 0x3f);
        }
        c.bus.write32(CELL_4, if seed % 7 == 0 { 11 } else { 12 });
        for k in 1..4u32 {
            c.bus.write32(CELL_4 + 4 * k, r.next_u32() % 3);
        }
        let lo = |r: &mut crate::difftest::Rng| f32bits((r.next_u32() % 9000) as f32 - 1000.0);
        let mut mins = [0f32; 3];
        for k in 0..3u32 {
            mins[k as usize] = (r.next_u32() % 9000) as f32 - 1000.0;
            c.bus.write32(BOX_5 + 4 * k, f32bits(mins[k as usize]));
        }
        let _ = lo;
        for k in 0..3u32 {
            let span = if seed % 3 == 0 {
                20000.0
            } else {
                (r.next_u32() % 7000) as f32
            };
            c.bus
                .write32(BOX_5 + 0x10 + 4 * k, f32bits(mins[k as usize] + span));
        }
        for k in 0..8u32 {
            let leaf = LEAF + 0x100 * k;
            let present = r.next_u32() % 4 != 0;
            c.bus
                .write32(NODE_3 + 4 * k, if present { leaf } else { 0 });
        }
        // Object list: 0..3 items.
        let n = r.next_u32() % 4;
        let mut head = 0;
        for k in 0..n {
            let it = ITEMS + 0x40 * k;
            c.bus.write32(it, head);
            c.bus.write32(it + 8, 1 + r.next_u32() % 3);
            c.bus.write32(it + 0xc, ITEMS + 0x1000 + 0x100 * k);
            head = it;
        }
        c.bus.write32(NODE_3 + 0x28, head);
        c.g[A0][0] = (seed % 2) as u64;
        c.g[A1][0] = CTX_3 as u64;
        c.g[A2][0] = CTX2_4 as u64;
        c.g[A3][0] = BOX_5 as u64;
        c.g[T0][0] = NODE_3 as u64;
        c.g[T1][0] = CELL_4 as u64;
        c.pc = 0x0033_8920;
    }

    #[test]
    fn cell_gather_objects_recursive_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup_7(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s11::f_00338920__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 20, "paths: {} {seen:?}", seen.len());
    }

    // Gather fixtures.

    /// Sixteen random floats at `addr` (a 4x4 matrix or four vectors).
    pub(crate) fn oc686_put_floats(c: &mut Cpu, r: &mut Rng, addr: u32, n: u32, range: f32) {
        for i in 0..n {
            let v = r.f32(range);
            c.bus.write32(addr + 4 * i, v);
        }
    }
}

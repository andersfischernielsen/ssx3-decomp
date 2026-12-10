//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-16`): the empty rider interface slots (`Rider_v11_Empty`,
//! `RiderIface_PlaceAtMatrix`, `RiderIface_AddPowerUpBoost`, `RiderIface_AddPowerUpTrick`,
//! `RiderIface_AddTrickMultiplier`, the four rumble stubs, `RaceStateRace_Exit`), the rider field
//! getters (`Rider_GetPosition`, `Rider_GetVelocity`, `Rider_GetIndex`, `Rider_IsHuman`,
//! `RiderScriptObj_GetSelf`), `Player_ScorePathBranch` (a float zero) and
//! `FocusMan_CollectOctreeNode`.
//!
//! `FocusMan_CollectOctreeNode(scan, node, key)` finds the first focus box (`scan+4` array of
//! 32-byte boxes, `scan+8` of them: min xyz at +0/+4/+8, max xyz at +0x10/+0x14/+0x18) that
//! overlaps the octree cell `key` (`level, x, y, z` words; the cell edge is `2^level` as the float
//! with exponent `level + 127`, the cell grown by 0.2 of an edge), hands the node to
//! `FocusMan_CollectNodeObjects(scan->f0, node, level < 14)`, and for level >= 14 visits the eight
//! children with the doubled key (`level - 1`; order of the children: 0, 4, 6, 2, 3, 7, 5, 1).
//! The children get their key through memory (the callee reads it from `a2`), in the old 0x60
//! frame, so the key lives at the same stack address. Floats go through `FpuF32` in the old
//! operation order (the integer converted, the 0.2 taken from `gp - 0x6e1c`).
//!
//! Guest state stays in guest RAM at its address and layout; callees (and the recursion, which
//! is the override-table entry) are `gcall`s by address.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0..s3`/`ra`, the stale
//! registers the callees do not read (`a3` of both calls), the leftover temporaries, and event
//! delivery inside the box scan loop. Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// `FocusMan_CollectNodeObjects(void* f0, OctreeNode* node, int leaf)` and this function.
const COLLECT_NODE_OBJECTS: u32 = 0x0010_1a28;
const COLLECT_OCTREE_NODE: u32 = 0x0014_4368;

/// The scan: `f0`, the box array and the box count.
const SCAN_F0: u32 = 0x0;
const SCAN_BOXES: u32 = 0x4;
const SCAN_COUNT: u32 = 0x8;
/// A box: min xyz and max xyz as floats.
const BOX_SIZE: u32 = 0x20;
const BOX_MIN: [u32; 3] = [0x0, 0x4, 0x8];
const BOX_MAX: [u32; 3] = [0x10, 0x14, 0x18];
/// The key: level and the cell's xyz.
const KEY_LEVEL: u32 = 0x0;
const KEY_XYZ: [u32; 3] = [0x4, 0x8, 0xc];
/// The old frame (the key sits at its bottom).
const FRAME: u32 = 0x60;
/// The 0.2 of a cell the boxes are grown by: a `.lit4` word at `gp - 0x6e1c`.
const GROW_AT: u32 = 0x6e1c;
/// Cells below this level are leaves; at or above it the children are visited.
const LEAF_LEVEL: i32 = 14;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A slot with nothing to do (the empty interface slots, rumble stubs, `RaceStateRace_Exit`).
pub fn empty() {}

/// `Rider_GetPosition`: the address of the position vector in the rider.
pub fn rider_get_position(rider: u32) -> u32 {
    rider.wrapping_add(0x110)
}

/// `Rider_GetVelocity`: the address of the velocity vector in the rider.
pub fn rider_get_velocity(rider: u32) -> u32 {
    rider.wrapping_add(0x1e0)
}

/// `Rider_GetIndex`: the rider's index word.
pub fn rider_get_index(c: &mut Cpu, rider: u32) -> u32 {
    rd32(c, rider.wrapping_add(0x86c))
}

/// `Rider_IsHuman`: the rider's human flag word.
pub fn rider_is_human(c: &mut Cpu, rider: u32) -> u32 {
    rd32(c, rider.wrapping_add(0x874))
}

/// `RiderScriptObj_GetSelf`: `this`.
pub fn rider_script_obj_get_self(this: u32) -> u32 {
    this
}

/// `float Player_ScorePathBranch(...)`: always 0.
pub fn player_score_path_branch() -> FpuF32 {
    FpuF32::ZERO
}

/// Does the box at `b` overlap the cell (`level`, `k`)? Per axis: the cell's low edge
/// `(k - 0.2) * s` is at most the box max, and the box min at most the high edge
/// `(k + 1 + 0.2) * s` (`s` the float with exponent `level + 127`).
fn overlaps(c: &mut Cpu, b: u32, level: i32, k: [i32; 3], grow: FpuF32) -> bool {
    let s = FpuF32((level as u32).wrapping_add(0x7f) << 23);
    for axis in 0..3 {
        let max = FpuF32(rd32(c, b.wrapping_add(BOX_MAX[axis])));
        if !((FpuF32::from_i32(k[axis]) - grow) * s).le(max) {
            return false;
        }
    }
    for axis in 0..3 {
        let min = FpuF32(rd32(c, b.wrapping_add(BOX_MIN[axis])));
        if !min.le((FpuF32::from_i32(k[axis].wrapping_add(1)) + grow) * s) {
            return false;
        }
    }
    true
}

/// `void FocusMan_CollectOctreeNode(FocusMan* scan, OctreeNode* node, CellKey* key)`.
pub fn focus_man_collect_octree_node(c: &mut Cpu, scan: u32, node: u32, key: u32) -> R<()> {
    let sp0 = c.g[SP][0];
    let frame = (sp0 as u32).wrapping_sub(FRAME);
    c.g[SP][0] = sx(frame);
    collect(c, scan, node, key, frame)?;
    c.g[SP][0] = sp0;
    Ok(())
}

fn collect(c: &mut Cpu, scan: u32, node: u32, key: u32, frame: u32) -> R<()> {
    let count = rd32(c, scan.wrapping_add(SCAN_COUNT));
    let gp = c.g[GP][0] as u32;
    let grow = FpuF32(rd32(c, gp.wrapping_sub(GROW_AT)));
    let level = rd32(c, key.wrapping_add(KEY_LEVEL)) as i32;
    let k = KEY_XYZ.map(|o| rd32(c, key.wrapping_add(o)) as i32);
    // The first box that overlaps the cell.
    let mut i = 0u32;
    loop {
        if i == count {
            return Ok(());
        }
        let boxes = rd32(c, scan.wrapping_add(SCAN_BOXES));
        if overlaps(
            c,
            boxes.wrapping_add(i.wrapping_mul(BOX_SIZE)),
            level,
            k,
            grow,
        ) {
            break;
        }
        i = i.wrapping_add(1);
    }
    let leaf = level < LEAF_LEVEL;
    let f0 = rd32(c, scan.wrapping_add(SCAN_F0));
    gcall(
        c,
        COLLECT_NODE_OBJECTS,
        [f0, node, leaf as u32, i.wrapping_add(1)],
    )?;
    if leaf || level == 11 {
        return Ok(());
    }
    // The children's key: one level down, the cell doubled; then one step in x, y or z per child,
    // in the original's order.
    let below = rd32(c, key.wrapping_add(KEY_LEVEL)).wrapping_sub(1);
    c.sw(frame.wrapping_add(KEY_LEVEL), below as u64);
    for o in KEY_XYZ {
        let v = rd32(c, key.wrapping_add(o)) << 1;
        c.sw(frame.wrapping_add(o), v as u64);
    }
    // (child offset in the node, key word stepped first, step)
    const VISITS: [(u32, Option<usize>, u32); 8] = [
        (0x00, None, 0),
        (0x10, Some(0), 1),
        (0x18, Some(1), 1),
        (0x08, Some(0), !0),
        (0x0c, Some(2), 1),
        (0x1c, Some(0), 1),
        (0x14, Some(1), !0),
        (0x04, Some(0), !0),
    ];
    for (child, word, step) in VISITS {
        if let Some(w) = word {
            let at = frame.wrapping_add(KEY_XYZ[w]);
            let v = rd32(c, at).wrapping_add(step);
            c.sw(at, v as u64);
        }
        let n = rd32(c, node.wrapping_add(child));
        if n != 0 {
            gcall(c, COLLECT_OCTREE_NODE, [scan, n, frame])?;
        }
    }
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_empty(c: &mut Cpu) {
    empty();
    ret(c);
}

fn a_get_position(c: &mut Cpu) {
    set_ret(c, rider_get_position(arg(c, 0)));
    ret(c);
}

fn a_get_velocity(c: &mut Cpu) {
    set_ret(c, rider_get_velocity(arg(c, 0)));
    ret(c);
}

fn a_get_index(c: &mut Cpu) {
    let r = rider_get_index(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_is_human(c: &mut Cpu) {
    let r = rider_is_human(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_get_self(c: &mut Cpu) {
    set_ret(c, rider_script_obj_get_self(arg(c, 0)));
    ret(c);
}

fn a_score_path_branch(c: &mut Cpu) {
    c.f[0] = player_score_path_branch().0;
    ret(c);
}

fn a_collect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = focus_man_collect_octree_node(c, arg(c, 0), arg(c, 1), arg(c, 2));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_0710, a_empty, "Rider_v11_Empty"),
    (0x0014_0718, a_empty, "RiderIface_PlaceAtMatrix"),
    (0x0014_0720, a_empty, "RiderIface_AddPowerUpBoost"),
    (0x0014_0728, a_empty, "RiderIface_AddPowerUpTrick"),
    (0x0014_0730, a_empty, "RiderIface_AddTrickMultiplier"),
    (0x0014_08f0, a_get_position, "Rider_GetPosition"),
    (0x0014_0910, a_get_velocity, "Rider_GetVelocity"),
    (0x0014_0b80, a_get_index, "Rider_GetIndex"),
    (0x0014_0bc0, a_is_human, "Rider_IsHuman"),
    (0x0014_0c68, a_empty, "Rider_ResetRumble"),
    (0x0014_0c70, a_empty, "Rider_PulseRumble"),
    (0x0014_0c78, a_empty, "Rider_SetRumbleLevel"),
    (0x0014_0c80, a_empty, "Rider_UpdateRumble"),
    (0x0014_0ce0, a_get_self, "RiderScriptObj_GetSelf"),
    (0x0014_4068, a_empty, "RaceStateRace_Exit"),
    (0x0014_4368, a_collect, "FocusMan_CollectOctreeNode"),
    (0x0014_46e8, a_score_path_branch, "Player_ScorePathBranch"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};

    /// This module's gate word and magic (other modules of the crate hook the same slots), where
    /// the wrappers store `v0`/`f0`, and its fixture data in `DATA+0x10000..0x40000`.
    const GATE_WORD: u32 = DATA + 0x6360;
    const MAGIC: u32 = 0x5e07_0036;
    const RES: u32 = DATA + 0x6368;

    const SCAN: u32 = DATA + 0x2_0000;
    const BOXES: u32 = DATA + 0x2_1000;
    const NODE: u32 = DATA + 0x2_2000;
    const KEY: u32 = DATA + 0x2_3000;
    const OBJ: u32 = DATA + 0x2_5000;
    /// The call log of the fakes: the count, then 0x30 bytes per call (target, a0, a1, a2, the
    /// four words at `a2` for the octree callee).
    const LOGN: u32 = DATA + 0x2_4000;
    const LOG: u32 = DATA + 0x3_0000;

    const SEEDS: u32 = 600;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Record a call of a fake: its target and the arguments the callee reads (`a0..a2`) and, for
    /// the octree callee, the key words it finds at `a2` (the frame is outside the compared RAM).
    fn record(c: &mut Cpu, target: u32, key: bool) {
        let (a0, a1, a2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let n = c.bus.read32(LOGN);
        c.bus.write32(LOGN, n + 1);
        let at = LOG + 0x30 * (n % 0x100);
        c.bus.write32(at, target);
        c.bus.write32(at + 4, a0);
        c.bus.write32(at + 8, a1);
        c.bus.write32(at + 12, a2);
        for i in 0..4 {
            let w = if key { c.bus.read32(a2 + 4 * i) } else { 0 };
            c.bus.write32(at + 16 + 4 * i, w);
        }
        let h = fakes::mix(a0 as u64 ^ (a1 as u64).rotate_left(9) ^ (a2 as u64).rotate_left(21));
        answer(c, h as u32)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE_WORD) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE_WORD, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_collect_objects s00 OVERRIDE_00101A28 f_00101a28__generated |c| {
            record(c, COLLECT_NODE_OBJECTS, false)
        };
        fake_collect_octree s01 OVERRIDE_00144368 f_00144368__generated |c| {
            record(c, COLLECT_OCTREE_NODE, true)
        };
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    /// Run `f`, then store `v0` and `f0` where the oracle sees them.
    fn store_ret(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
        let f0 = c.f[0];
        c.bus.write32(RES + 8, f0);
    }

    /// A leaf fixture: random registers and a random rider at `a0`, the result cells cleared.
    fn leaf_setup(c: &mut Cpu, seed: u32, pc: u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        arm(c);
        c.pc = pc;
        fill(c, &mut r, OBJ, 0x1000);
        c.bus.write64(RES, 0);
        c.bus.write32(RES + 8, 0);
        c.g[A0][0] = sx(OBJ + 4 * (seed % 16));
    }

    macro_rules! leaf_tests {
        ($($test:ident $adapter:ident $pc:literal $gen:ident;)*) => {
            $(
                #[test]
                fn $test() {
                    fn old(c: &mut Cpu) {
                        store_ret(c, ssx3_ee::s01::$gen);
                    }
                    fn typed(c: &mut Cpu) {
                        store_ret(c, $adapter);
                    }
                    fakes::boundary_mapped(
                        old,
                        typed,
                        64,
                        &|c, seed| leaf_setup(c, seed, $pc),
                        fakes::kernel_map,
                        &[],
                    );
                }
            )*
        };
    }

    // Each leaf against its generated twin: the empty slots (nothing written, `v0` and `f0`
    // untouched), the address and field getters (`v0` from a random rider), `this`, and the float
    // zero (`f0`).
    leaf_tests! {
        rider_v11_empty_boundary a_empty 0x0014_0710 f_00140710__generated;
        rider_iface_place_at_matrix_boundary a_empty 0x0014_0718 f_00140718__generated;
        rider_iface_add_power_up_boost_boundary a_empty 0x0014_0720 f_00140720__generated;
        rider_iface_add_power_up_trick_boundary a_empty 0x0014_0728 f_00140728__generated;
        rider_iface_add_trick_multiplier_boundary a_empty 0x0014_0730 f_00140730__generated;
        rider_get_position_boundary a_get_position 0x0014_08f0 f_001408f0__generated;
        rider_get_velocity_boundary a_get_velocity 0x0014_0910 f_00140910__generated;
        rider_get_index_boundary a_get_index 0x0014_0b80 f_00140b80__generated;
        rider_is_human_boundary a_is_human 0x0014_0bc0 f_00140bc0__generated;
        rider_reset_rumble_boundary a_empty 0x0014_0c68 f_00140c68__generated;
        rider_pulse_rumble_boundary a_empty 0x0014_0c70 f_00140c70__generated;
        rider_set_rumble_level_boundary a_empty 0x0014_0c78 f_00140c78__generated;
        rider_update_rumble_boundary a_empty 0x0014_0c80 f_00140c80__generated;
        rider_script_obj_get_self_boundary a_get_self 0x0014_0ce0 f_00140ce0__generated;
        race_state_race_exit_boundary a_empty 0x0014_4068 f_00144068__generated;
        player_score_path_branch_boundary a_score_path_branch 0x0014_46e8 f_001446e8__generated;
    }

    /// The cell's edge as the generated body builds it: the float with exponent `level + 127`.
    fn edge(level: i32) -> FpuF32 {
        FpuF32((level as u32).wrapping_add(0x7f) << 23)
    }

    /// The (min, max) of one box axis for the cell coordinate `k`: `mode` 0 contains the cell
    /// with room, 1 touches it exactly at the compared edges, 2 misses by one ulp (either edge),
    /// 3 random bits.
    fn box_axis(r: &mut Rng, mode: u32, k: i32, s: FpuF32, grow: FpuF32) -> (u32, u32) {
        let kf = FpuF32::from_i32(k);
        let k1 = FpuF32::from_i32(k.wrapping_add(1));
        let half = FpuF32(0x3f00_0000);
        match mode {
            0 => (((kf - half) * s).0, ((k1 + half) * s).0),
            1 => (((k1 + grow) * s).0, ((kf - grow) * s).0),
            2 => {
                let lo = ((k1 + grow) * s).0;
                let hi = ((kf - grow) * s).0;
                if r.next_u32() % 2 == 0 {
                    (lo.wrapping_add(1), hi)
                } else {
                    (lo, hi.wrapping_sub(1))
                }
            }
            _ => (r.next_u32(), r.next_u32()),
        }
    }

    /// The fixture: a scan with 0..5 boxes (some containing the cell, some touching its grown
    /// edges, some missing it by one ulp, some random bits), a node with random zero and nonzero
    /// children, a key whose level is in both the leaf and the recursing range (and some that
    /// overflow the exponent), cell numbers small and huge (the integer-to-float conversion, the
    /// wrapping `x + 1`), and sometimes a random growth constant.
    fn collect_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x144368, 0);
        arm(c);
        c.pc = 0x0014_4368;
        c.bus.write32(LOGN, 0);
        const LEVELS: [i32; 14] = [-3, 8, 11, 13, 14, 14, 15, 15, 16, 17, 20, 30, 0x80, -200];
        let level = LEVELS[(r.next_u32() % LEVELS.len() as u32) as usize];
        let small = |r: &mut Rng| (r.next_u32() % 9) as i32 - 3;
        let k = if seed % 9 == 0 {
            [
                0x7fff_ff00u32 as i32 + (r.next_u32() % 0x100) as i32,
                r.next_u32() as i32,
                -(r.next_u32() as i32 & 0x00ff_ffff),
            ]
        } else {
            [small(&mut r), small(&mut r), small(&mut r)]
        };
        let grow = if seed % 7 == 0 {
            FpuF32(r.next_u32())
        } else {
            FpuF32(0x3e4c_cccd)
        };
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_sub(GROW_AT), grow.0);
        c.bus.write32(KEY, level as u32);
        for i in 0..3 {
            c.bus.write32(KEY + KEY_XYZ[i], k[i] as u32);
        }
        let count = match seed % 11 {
            0 => 0,
            n => 1 + n % 5,
        };
        c.bus.write32(SCAN + SCAN_F0, r.next_u32());
        c.bus.write32(SCAN + SCAN_BOXES, BOXES);
        c.bus.write32(SCAN + SCAN_COUNT, count);
        let s = edge(level);
        for i in 0..count {
            let at = BOXES + BOX_SIZE * i;
            let good = r.next_u32() % 2 == 0;
            for axis in 0..3 {
                let mode = if good {
                    r.next_u32() % 2
                } else {
                    r.next_u32() % 4
                };
                let (min, max) = box_axis(&mut r, mode, k[axis], s, grow);
                c.bus.write32(at + BOX_MIN[axis], min);
                c.bus.write32(at + BOX_MAX[axis], max);
            }
            c.bus.write32(at + 0xc, r.next_u32());
            c.bus.write32(at + 0x1c, r.next_u32());
        }
        for child in 0..8 {
            let n = if r.next_u32() % 3 == 0 {
                0
            } else {
                NODE + 0x40 * (1 + child)
            };
            c.bus.write32(NODE + 4 * child, n);
        }
        c.g[A0][0] = sx(SCAN);
        c.g[A1][0] = sx(NODE);
        c.g[A2][0] = sx(KEY);
    }

    /// The scan, the callback, the leaf flag, and the recursion with the key in memory (the fakes
    /// record the key words they find at `a2`).
    #[test]
    fn focus_man_collect_octree_node_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00144368__generated,
            a_collect,
            SEEDS,
            &collect_setup,
            fakes::kernel_map,
            &[],
        );
    }

    /// The fixtures reach every arm: no overlap (no call), a leaf (the callback only, flag 1) and
    /// a non-leaf (flag 0, then the recursions, up to eight).
    #[test]
    fn focus_man_collect_octree_node_fixture_coverage() {
        let (mut none, mut leaf, mut inner, mut deep) = (0, 0, 0, 0);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            collect_setup(&mut c, seed);
            ssx3_ee::s01::f_00144368__generated(&mut c);
            let n = c.bus.read32(LOGN);
            if n == 0 {
                none += 1;
                continue;
            }
            assert_eq!(c.bus.read32(LOG), COLLECT_NODE_OBJECTS);
            if c.bus.read32(LOG + 12) == 1 {
                leaf += 1;
            } else {
                inner += 1;
                if n >= 6 {
                    deep += 1;
                }
            }
        }
        assert!(
            none > 10 && leaf > 10 && inner > 10 && deep > 10,
            "{none} {leaf} {inner} {deep}"
        );
    }
}

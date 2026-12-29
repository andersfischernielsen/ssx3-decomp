//! `avalanche_6` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-avalanche-6`): the avalanche node insertion and emitter-data copy, the
//! history bake driver, avalanche start, the history-data writer, and the query for the avalanches
//! near a point.
//!
//! Guest objects, the active-avalanche slots, the 64 active nodes and the gp-relative globals
//! stay in guest RAM at their real addresses and layouts, reached through named offsets. Calls
//! into code that is still register-level (`EA_MemAllocNamed`, `operator_new_named`,
//! `EA_MemFree`, the avalanche/history helpers, the emitter setup and weather colour getters,
//! the audio interface and `FILESYS_writesync`) stay whole-64-bit `call_full`/`gcall` calls by
//! address (same-unit calls included), so the call logs match the generated bodies'. The
//! `Avalanche_AddNode` bounding-extent arithmetic and the 30 Hz field scalings use [`FpuF32`] in
//! the old FPU operation order; the identity-matrix copies read and write the rows as the old
//! `lqc2`/`sqc2` pairs did and leave them in VF1..VF4 as VU0 residue, and the quad copies use the
//! old aligned `lq`/`sq` (read then write) effects. Whole 64-bit argument and return lanes that the
//! old bodies compare or forward (node ids, the script kind, `direct`, handles, offsets, source and
//! allocation pointers, rows, the audio pointer, and `Avalanche_Start`'s return) are kept whole;
//! pointers and indices that the old body only reads with `lw` or uses as 32-bit addresses are
//! carried as `u32`.
//!
//! `Avalanche_LoadState` and `Avalanche_UpdateInstance` call the owned core
//! `avalanche_3::sample_history_value` and keep the sampled record in Rust. The only lent
//! scratch is the 0x80-byte stream record the virtual `Read` slot fills (an accepted boundary
//! view): it is copied out into Rust words right after the call.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), incidental `v0`/FPU/FPU-saved scratch of void bodies, and stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, farg, ret};
use crate::avalanche_3::{sample_history_value, words_quad};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_DYNAMIC, with_colour_emitter, with_particle_emitter};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_NEW_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_TAG: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const FILESYS_WRITESYNC: u32 = 0x003d_ec80;
const AVALANCHE_APPLY_HISTORY: u32 = 0x002d_a028;
const AVALANCHE_BUILD_ACTIVE_ARRAY: u32 = 0x002d_7e60;
const AVALANCHE_COMPUTE_FADE: u32 = 0x002d_7c00;
const AVALANCHE_FREE_HISTORIES: u32 = 0x002d_9a80;
const AVALANCHE_BAKE_GROUP: u32 = 0x002d_9660;
const AVALANCHE_EXPORT_HISTORY_FILES: u32 = 0x002d_8258;
const AVALANCHE_LOAD_HISTORY_FILE: u32 = 0x002d_87d0;
const DYNAMIC_COLOUR_EMITTER_RESET: u32 = 0x0037_1600;
const DYNAMIC_EMITTER_SETUP: u32 = 0x0037_0dc8;
const WEATHER_COLOUR_R: u32 = 0x002e_e7c8;
const WEATHER_COLOUR_G: u32 = 0x002e_e810;
const WEATHER_COLOUR_B: u32 = 0x002e_e858;
const AVALANCHE_STOP: u32 = 0x002d_81b0;
const AVALANCHE_RELEASE_INSTANCE: u32 = 0x002d_7dd8;
const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_AVALANCHE: u32 = 0x0029_def0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp`-relative avalanche manager words.
const GP_AVALANCHE_LIST: u32 = 0x9c0;
const GP_AVALANCHE_DIRTY: u32 = 0x9cc;
const GP_AVALANCHE_RECORD_COUNT: u32 = 0x9d0;

/// The node table, allocation names and extent scale constants.
const AVALANCHE_NODE_TABLE: u32 = 0x0053_8450;
const AVALANCHE_GROUP_NAME: u32 = 0x0048_7568;
const AVALANCHE_NODE_NAME: u32 = 0x0048_7578;
const GP_EXTENT_X: u32 = 0x3cc8;
const GP_EXTENT_Y: u32 = 0x3cc4;
const GP_EXTENT_Z: u32 = 0x3cc0;

/// `tAvalanche` fields (0x120 bytes).
const GROUP_NODE_LIST: u32 = 0x04;
const GROUP_NEXT: u32 = 0x08;
const GROUP_NUM_COLLISIONS: u32 = 0x0c;
const GROUP_NUM_GROUND_COLLISIONS: u32 = 0x0e;

/// `tAvalancheNode` fields (0x120 bytes).
const NODE_BASE_TYPE: u32 = 0xf0;
const NODE_HAS_EMITTER: u32 = 0xf2;
const NODE_HISTORY_DELETEABLE: u32 = 0xf3;
const NODE_NEXT: u32 = 0xf4;
const NODE_INSTANCE: u32 = 0xf8;
const NODE_HISTORY: u32 = 0xfc;
const NODE_LIFE: u32 = 0x100;
const NODE_FADE_IN: u32 = 0x104;
const NODE_FADE_OUT: u32 = 0x108;
const NODE_SPEED: u32 = 0x10c;
const NODE_RADIUS: u32 = 0x110;
const NODE_ACTIVE: u32 = 0x114;
const NODE_START: u32 = 0xe0;

/// `tInstanceRecord` bounding-box and render-flag fields.
const INSTANCE_MIN: u32 = 0x60;
const INSTANCE_MAX: u32 = 0x6c;
const INSTANCE_TRANSLATION: u32 = 0x40;
const INSTANCE_RENDER_FLAGS: u32 = 0x92;

/// The 16 active-avalanche slots (`cAvalanche_m_activeAvalanches`, 0x1c bytes each).
const AVALANCHE_SLOTS: u32 = 0x0053_8938;
const AVALANCHE_SLOTS_END: u32 = AVALANCHE_SLOTS + 0x1c0;
const AVALANCHE_SLOT_SIZE: u32 = 0x1c;
const SLOT_AVALANCHE: u32 = 0x00;
const SLOT_ACTIVE_LIST: u32 = 0x04;
const SLOT_NEXT_COLLISION: u32 = 0x10;
const SLOT_NEXT_GROUND: u32 = 0x14;
const SLOT_TIME: u32 = 0x18;

/// The 64 active nodes (`cAvalanche_m_activeNodes`, 0x2f0 bytes each).
const ACTIVE_NODES: u32 = 0x004e_e770;
const ACTIVE_NODE_SIZE: u32 = 0x2f0;
const ACTIVE_SCALE: u32 = 0xb0;
const ACTIVE_DATA: u32 = 0x2e0;
const ACTIVE_NEXT: u32 = 0x2e4;
const ACTIVE_STARTED: u32 = 0x00;
const ACTIVE_LAST_POS: u32 = 0x10;
const ACTIVE_LAST_MATRIX: u32 = 0x20;
const ACTIVE_POSITION: u32 = 0x60;
const ACTIVE_ROTATION: u32 = 0x70;
const ACTIVE_COLOUR: u32 = 0xc0;
const ACTIVE_EMITTER: u32 = 0xd0;
const ACTIVE_UPDATE_EMITTERS: u32 = 0x2ec;

/// Active-node fields of the instance update, and the data block's (`tAvalancheNode`) length,
/// rate, base type and emitter flag.
const ACTIVE_FADE: u32 = 0xb4;
const DATA_LENGTH: u32 = 0x100;
const DATA_RATE: u32 = 0x10c;
const DATA_TYPE: u32 = 0xf0;
const DATA_EMITS: u32 = 0xf2;
const DATA_TYPE_KEEP_ALIVE: u16 = 2;
const THIRTY_BITS: u32 = 0x41f0_0000;
const GP_EMITTER_UPDATE_DT: u32 = 0x3cd4;
/// `t4vect_Zero`.
const T4VECT_ZERO: u32 = 0x004f_f120;
/// Group records: collision (8 bytes, time first) and ground collision (4 bytes) tables.
const GROUP_COLLISIONS: u32 = 0x10;
const GROUP_GROUND: u32 = 0x110;

/// `t4mat_Identity` (`0x0050_0000 - 0xe60`).
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// The proximity query: the quadword its position sum starts from, its largest distance and the
/// distance it answers without a node (both `gp`-relative).
const PROXIMITY_SUM_START: u32 = 0x004f_f120;
const GP_PROXIMITY_LIMIT: u32 = 0x3cb8;
const GP_PROXIMITY_FAR: u32 = 0x3cbc;
/// The node type that the proximity query reports.
const NODE_TYPE_DENSE: u64 = 2;

/// The white colour quad (`t4VectorCtor(1.0f, 1.0f, 1.0f, 1.0f)`).
const WHITE_QUAD: u128 = 0x3f80_0000_3f80_0000_3f80_0000_3f80_0000;

/// The "no slot" sign-extended return value of `Avalanche_Start`.
const AVS_NONE: u64 = 0xffff_ffff_8000_0000;

/// The history writer's allocation tag and timeout word.
const WRITE_TAG: u32 = 0x004a_3ae8;
const WRITE_TIMEOUT: u32 = 0x64;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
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

/// Copy the 4x4 matrix at `from` to `to` as the old `lqc2`/`sqc2` pairs did: the four rows read
/// (quadword reads, the low four address bits ignored), then written. The rows stay behind in
/// VF1..VF4 as the old moves left them (VU0 residue, `ps2f::vu0_scratch`).
fn copy_matrix(c: &mut Cpu, from: u32, to: u32) {
    let rows: [Vec4; 4] = [0u32, 1, 2, 3].map(|i| Addr(from.wrapping_add(0x10 * i)).read_vec4(c));
    for (i, row) in (0u32..).zip(rows) {
        Addr(to.wrapping_add(0x10 * i)).write_vec4(c, row);
    }
    for (i, row) in rows.into_iter().enumerate() {
        vu0_scratch::set_vf(c, 1 + i, 0b1111, row);
    }
}

/// A quadword copy as the old `lq`/`sq` pair.
fn copy_quad(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
}

fn load_x_extent(c: &mut Cpu, inst: u32, gp: u32) -> (FpuF32, u32) {
    let min_x = rdf(c, inst.wrapping_add(INSTANCE_MIN));
    let max_x = rdf(c, inst.wrapping_add(INSTANCE_MAX));
    let min_y = rdf(c, inst.wrapping_add(INSTANCE_MIN + 4));
    let max_y = rdf(c, inst.wrapping_add(INSTANCE_MAX + 4));
    let ex = (max_x - min_x).abs();
    let ey = (max_y - min_y).abs();
    if ex.lt(ey) {
        (ex, gp.wrapping_sub(GP_EXTENT_X))
    } else {
        (ey, gp.wrapping_sub(GP_EXTENT_Y))
    }
}

/// Copy one `0x20`-byte chunk with the old aligned `ld`/`sd` sequence (all four loads, then all
/// four stores).
fn copy_chunk_aligned(c: &mut Cpu, src: u32, dst: u32) {
    let words = [
        c.bus.read64(src),
        c.bus.read64(src.wrapping_add(8)),
        c.bus.read64(src.wrapping_add(16)),
        c.bus.read64(src.wrapping_add(24)),
    ];
    for (i, w) in words.into_iter().enumerate() {
        c.bus.write64(dst.wrapping_add(8 * i as u32), w);
    }
}

/// Copy one `0x20`-byte chunk with the old `ldl`/`ldr` then `sdl`/`sdr` pairs (all four
/// unaligned loads before the four unaligned stores).
fn copy_chunk_unaligned(c: &mut Cpu, src: u32, dst: u32) {
    let words = [
        Addr(src).read_u64_unaligned(c),
        Addr(src.wrapping_add(8)).read_u64_unaligned(c),
        Addr(src.wrapping_add(16)).read_u64_unaligned(c),
        Addr(src.wrapping_add(24)).read_u64_unaligned(c),
    ];
    for (i, w) in words.into_iter().enumerate() {
        Addr(dst.wrapping_add(8 * i as u32)).write_u64_unaligned(c, w);
    }
}

fn vec_at(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(a))
}

/// `a` and `b` combined lane by lane.
fn lanes(a: Vec4, b: Vec4, f: impl Fn(VuF32, VuF32) -> VuF32) -> Vec4 {
    Vec4 {
        x: f(a.x, b.x),
        y: f(a.y, b.y),
        z: f(a.z, b.z),
        w: f(a.w, b.w),
    }
}

/// The length over all four lanes, added in VU0's order.
fn length(v: Vec4) -> FpuF32 {
    let xy = v.x * v.x + v.y * v.y;
    let xyz = VuF32::madd(xy, VuF32::ONE, v.z * v.z);
    FpuF32(VuF32::sqrt(VuF32::madd(xyz, VuF32::ONE, v.w * v.w)).0)
}

// --- Avalanche_AddNode (0x002d_92d0). ----------------------------------------------------------

/// `void Avalanche_AddNode(int id, tInstanceRecord* inst, int kind, float life, float fadeIn,
/// float fadeOut, float speed)` (0x2d92d0): find (or allocate and link at the head of the
/// `gp+0x9c0` list) the avalanche group for `id`, allocate a 0x120-byte node and link it at the
/// front of the group's node list; fill the four floats (`life`/`fadeIn`/`fadeOut` times 30,
/// `speed` raw), the owner `inst`, a base type from `kind` (2 -> 0, 5 -> 2, else 1), the
/// smallest-extent radius times the matching gp-relative constant, clear the history/flag
/// fields, record the node in the 0x538450 table and patch the instance's render flags halfword.
pub fn avalanche_add_node(
    c: &mut Cpu,
    id: u64,
    inst: u32,
    kind: u64,
    life: FpuF32,
    fade_in: FpuF32,
    fade_out: FpuF32,
    speed: FpuF32,
) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let mut group = rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST));
    let mut found = false;
    while group != 0 {
        if c.lw(group) == id {
            found = true;
            break;
        }
        group = rd32(c, group.wrapping_add(GROUP_NEXT));
    }
    if !found {
        let group_full = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [0x210u64, AVALANCHE_GROUP_NAME as u64, 0, 0, 0, 0, 0, 0],
        )?;
        let node = group_full as u32;
        let old_head = rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST));
        c.sw(node, id);
        c.sw(node.wrapping_add(GROUP_NEXT), old_head as u64);
        c.sh(node.wrapping_add(GROUP_NUM_COLLISIONS), 0);
        c.sh(node.wrapping_add(GROUP_NUM_GROUND_COLLISIONS), 0);
        c.sw(node.wrapping_add(GROUP_NODE_LIST), 0);
        c.sw(gp.wrapping_add(GP_AVALANCHE_LIST), node as u64);
        group = node;
    }

    let rec_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [0x120u64, AVALANCHE_NODE_NAME as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let rec = rec_full as u32;
    let thirty = FpuF32::from_f32(30.0);
    let old_node_head = rd32(c, group.wrapping_add(GROUP_NODE_LIST));
    let fade_out_scaled = fade_out * thirty;
    c.sw(rec.wrapping_add(NODE_NEXT), old_node_head as u64);
    let life_scaled = life * thirty;
    c.sw(group.wrapping_add(GROUP_NODE_LIST), rec as u64);
    let fade_in_scaled = fade_in * thirty;
    c.bus.write32(rec.wrapping_add(NODE_SPEED), speed.0);

    // Bounding-box extents, read in the old order.
    let min_x = rdf(c, inst.wrapping_add(INSTANCE_MIN));
    let max_x = rdf(c, inst.wrapping_add(INSTANCE_MAX));
    let max_y = rdf(c, inst.wrapping_add(INSTANCE_MAX + 4));
    let min_y = rdf(c, inst.wrapping_add(INSTANCE_MIN + 4));
    let ex = (max_x - min_x).abs();
    let max_z = rdf(c, inst.wrapping_add(INSTANCE_MAX + 8));
    let ey = (max_y - min_y).abs();
    let min_z = rdf(c, inst.wrapping_add(INSTANCE_MIN + 8));
    c.bus.write32(rec.wrapping_add(NODE_LIFE), life_scaled.0);
    let ex_lt_ey = ex.lt(ey);
    c.bus
        .write32(rec.wrapping_add(NODE_FADE_IN), fade_in_scaled.0);
    let ez = (max_z - min_z).abs();
    c.bus
        .write32(rec.wrapping_add(NODE_FADE_OUT), fade_out_scaled.0);
    c.sw(rec.wrapping_add(NODE_INSTANCE), inst as u64);
    let (extent, const_addr) = if !ex_lt_ey {
        if !ey.lt(ez) {
            (ez, gp.wrapping_sub(GP_EXTENT_Z))
        } else {
            load_x_extent(c, inst, gp)
        }
    } else if ex.lt(ez) {
        load_x_extent(c, inst, gp)
    } else {
        (ez, gp.wrapping_sub(GP_EXTENT_Z))
    };
    let radius = extent * rdf(c, const_addr);
    c.bus.write32(rec.wrapping_add(NODE_RADIUS), radius.0);

    c.sw(rec.wrapping_add(NODE_HISTORY), 0);
    let mode: u16 = if kind == 2 {
        0
    } else if kind == 5 {
        2
    } else {
        1
    };
    c.sb(rec.wrapping_add(NODE_HISTORY_DELETEABLE), 0);
    c.sh(rec.wrapping_add(NODE_BASE_TYPE), mode as u64);

    let count = rd32(c, gp.wrapping_add(GP_AVALANCHE_RECORD_COUNT));
    let table_addr = AVALANCHE_NODE_TABLE.wrapping_add(count.wrapping_mul(4));
    c.sb(rec.wrapping_add(NODE_HAS_EMITTER), 0);
    c.sw(rec.wrapping_add(NODE_ACTIVE), 0);
    let inst_ptr = rd32(c, rec.wrapping_add(NODE_INSTANCE));
    c.sw(table_addr, rec as u64);
    let render_bits = count.wrapping_shl(8) | 2;
    let low_byte = c.bus.read8(inst_ptr.wrapping_add(INSTANCE_RENDER_FLAGS)) as u64;
    c.sh(inst_ptr.wrapping_add(INSTANCE_RENDER_FLAGS), low_byte);
    let inst_ptr2 = rd32(c, rec.wrapping_add(NODE_INSTANCE));
    let old_flags = c.bus.read16(inst_ptr2.wrapping_add(INSTANCE_RENDER_FLAGS)) as u32;
    c.sh(
        inst_ptr2.wrapping_add(INSTANCE_RENDER_FLAGS),
        (old_flags | render_bits) as u64,
    );
    c.sw(
        gp.wrapping_add(GP_AVALANCHE_RECORD_COUNT),
        count.wrapping_add(1) as u64,
    );
    c.sw(gp.wrapping_add(GP_AVALANCHE_DIRTY), 0);
    Ok(())
}

// --- Avalanche_SetNodeEmitter (0x002d_9538). ---------------------------------------------------

/// Copy the 0xd8-byte emitter parameter block `*params` over the matched node start: aligned
/// `ld`/`sd` or unaligned `ldl`/`ldr` `sdl`/`sdr` 0x20-byte chunks for the first 0xc0 bytes,
/// then the always-unaligned 0x18-byte tail.
fn copy_emitter_data(c: &mut Cpu, node: u32, params: u32) {
    let aligned = ((params | node) & 7) == 0;
    let end = params.wrapping_add(0xc0);
    let mut src = params;
    let mut dst = node;
    while src != end {
        if aligned {
            copy_chunk_aligned(c, src, dst);
        } else {
            copy_chunk_unaligned(c, src, dst);
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
    }
    let tail_src = params.wrapping_add(0xc0);
    let tail_dst = node.wrapping_add(0xc0);
    let words = [
        Addr(tail_src).read_u64_unaligned(c),
        Addr(tail_src.wrapping_add(8)).read_u64_unaligned(c),
        Addr(tail_src.wrapping_add(0x10)).read_u64_unaligned(c),
    ];
    for (i, w) in words.into_iter().enumerate() {
        Addr(tail_dst.wrapping_add(8 * i as u32)).write_u64_unaligned(c, w);
    }
}

/// `void Avalanche_SetNodeEmitter(id, params)` (0x2d9538): walk the `gp+0x9c0` avalanche list
/// and each group's `+4` node chain for the node whose `+0xf8` instance is `id` (whole 64-bit
/// compare). A permanent node (base type 2 at `+0xf0`, `lhu`) is left alone; any other gets
/// `+0xf2 = 1` and the 0xd8-byte copy of `*params` over its start. Nothing found: no change.
/// No calls and no stack frame.
pub fn avalanche_set_node_emitter(c: &mut Cpu, id: u64, params: u32) {
    let gp = c.g[GP][0] as u32;
    let mut group = rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST));
    if group == 0 {
        ret(c);
        return;
    }
    let mut node = rd32(c, group.wrapping_add(GROUP_NODE_LIST));
    loop {
        while node != 0 {
            if c.lw(node.wrapping_add(NODE_INSTANCE)) == id {
                let base = c.lhu(node.wrapping_add(NODE_BASE_TYPE));
                if base == 2 {
                    ret(c);
                    return;
                }
                c.sb(node.wrapping_add(NODE_HAS_EMITTER), 1);
                copy_emitter_data(c, node, params);
                ret(c);
                return;
            }
            node = rd32(c, node.wrapping_add(NODE_NEXT));
        }
        group = rd32(c, group.wrapping_add(GROUP_NEXT));
        if group == 0 {
            ret(c);
            return;
        }
        node = rd32(c, group.wrapping_add(GROUP_NODE_LIST));
    }
}

// --- Avalanche_BakeAll (0x002d_96e0). ----------------------------------------------------------

/// `void Avalanche_BakeAll(void)` (0x2d96e0): free the histories, bake every group of the
/// `gp+0x9c0` list through `Avalanche_BakeGroup` (`+0x8` next links, re-read after each call),
/// then export and reload the history files.
pub fn avalanche_bake_all(c: &mut Cpu) -> R<()> {
    let _ = gcall(c, AVALANCHE_FREE_HISTORIES, [0u32; 0])?;
    let gp = c.g[GP][0] as u32;
    let mut group = rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST));
    while group != 0 {
        let _ = gcall(c, AVALANCHE_BAKE_GROUP, [group])?;
        group = rd32(c, group.wrapping_add(GROUP_NEXT));
    }
    let _ = gcall(c, AVALANCHE_EXPORT_HISTORY_FILES, [0u32; 0])?;
    let _ = gcall(c, AVALANCHE_LOAD_HISTORY_FILE, [0u32; 0])?;
    Ok(())
}

// --- Avalanche_Start (0x002d_97a8). ------------------------------------------------------------

/// The emitter part of a freshly claimed active node: copy the node's start quad, identity
/// last/current matrices, the instance translation, white colour, fade call, and for emitter
/// nodes reset/setup the dynamic emitter and store the weather snow-flake colour plus flag.
fn avalanche_start_init_node(c: &mut Cpu, slot: u32, avnode: u32, act: u32) -> R<()> {
    c.sw(act.wrapping_add(ACTIVE_DATA), avnode as u64);
    c.sw(avnode.wrapping_add(NODE_ACTIVE), act as u64);
    let head = rd32(c, slot.wrapping_add(SLOT_ACTIVE_LIST));
    c.sw(act.wrapping_add(ACTIVE_NEXT), head as u64);
    c.sw(slot.wrapping_add(SLOT_ACTIVE_LIST), act as u64);
    c.sw(act.wrapping_add(ACTIVE_STARTED), 0);
    copy_quad(
        c,
        avnode.wrapping_add(NODE_START),
        act.wrapping_add(ACTIVE_LAST_POS),
    );
    copy_matrix(c, IDENTITY_MATRIX, act.wrapping_add(ACTIVE_LAST_MATRIX));
    c.sw(act.wrapping_add(ACTIVE_UPDATE_EMITTERS), 0);
    let inst = rd32(c, avnode.wrapping_add(NODE_INSTANCE));
    copy_quad(
        c,
        inst.wrapping_add(INSTANCE_TRANSLATION),
        act.wrapping_add(ACTIVE_POSITION),
    );
    copy_matrix(c, IDENTITY_MATRIX, act.wrapping_add(ACTIVE_ROTATION));
    c.bus.write128(act.wrapping_add(ACTIVE_COLOUR), WHITE_QUAD);
    c.f[12] = 0;
    let _ = gcall(c, AVALANCHE_COMPUTE_FADE, [act])?;
    let has_emitter = c.lbu(avnode.wrapping_add(NODE_HAS_EMITTER)) != 0;
    let emitter = act.wrapping_add(ACTIVE_EMITTER);
    if has_emitter {
        let _ = gcall(c, DYNAMIC_COLOUR_EMITTER_RESET, [emitter])?;
        c.f[12] = 0x4000_0000;
        let _ = gcall(c, DYNAMIC_EMITTER_SETUP, [emitter, avnode])?;
        with_colour_emitter(c, emitter, |k| k.is_avalanche = 1);
        let _ = gcall(c, WEATHER_COLOUR_R, [0u32])?;
        let r = c.f[0];
        let _ = gcall(c, WEATHER_COLOUR_G, [0u32])?;
        let g = c.f[0];
        let _ = gcall(c, WEATHER_COLOUR_B, [0u32])?;
        let b = c.f[0];
        // The old body stored the three lanes as one u128, so the fourth lane is zero bits.
        let colour = [f32::from_bits(r), f32::from_bits(g), f32::from_bits(b), 0.0];
        with_particle_emitter(c, emitter.wrapping_add(PARTICLE_IN_DYNAMIC), |p| {
            p.c0 = colour
        });
    }
    Ok(())
}

/// `int Avalanche_Start(int id)` (0x2d97a8): resolve history data, find the `gp+0x9c0` group
/// with this id (whole 64-bit compare), return `0xffffffff_80000000` when absent or when a slot
/// already holds it, otherwise claim the first free of 16 slots and give every avalanche node
/// a free active node (64 in all). If the active nodes run out, release the slot's claimed
/// nodes and return `0xffffffff_80000000`. On success build the active array, start the
/// avalanche sound through the audio interface (whole 64-bit pointer), increment the danger
/// manager's active-avalanche counter and return the slot index (old magic-multiply quotient,
/// sign-extended in `v0`).
pub fn avalanche_start(c: &mut Cpu, id: u64) -> R<u64> {
    let _ = gcall(c, AVALANCHE_APPLY_HISTORY, [0u32; 0])?;
    let gp = c.g[GP][0] as u32;
    let mut av = rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST));
    loop {
        if av == 0 {
            return Ok(AVS_NONE);
        }
        if c.lw(av) != id {
            av = rd32(c, av.wrapping_add(GROUP_NEXT));
            continue;
        }
        // Already running in any of the 16 slots?
        let mut slot = AVALANCHE_SLOTS;
        loop {
            if (c.lw(slot) as u32) == av {
                return Ok(AVS_NONE);
            }
            slot = slot.wrapping_add(AVALANCHE_SLOT_SIZE);
            if (slot as i32) >= (AVALANCHE_SLOTS_END as i32) {
                break;
            }
        }
        // First free slot.
        let mut slot = AVALANCHE_SLOTS;
        let mut idx: u32 = 0;
        let mut free = false;
        loop {
            if rd32(c, slot) == 0 {
                free = true;
                break;
            }
            idx = idx.wrapping_add(1);
            let more = (sx(idx) as i64) < 16;
            slot = slot.wrapping_add(AVALANCHE_SLOT_SIZE);
            if !more {
                break;
            }
        }
        if free {
            return avalanche_start_in_slot(c, slot, av);
        }
        // All slots busy: continue with the next group of the list.
        av = rd32(c, av.wrapping_add(GROUP_NEXT));
    }
}

fn avalanche_start_in_slot(c: &mut Cpu, slot: u32, av: u32) -> R<u64> {
    c.sw(slot.wrapping_add(SLOT_AVALANCHE), av as u64);
    c.sw(slot.wrapping_add(SLOT_ACTIVE_LIST), 0);
    let mut active = ACTIVE_NODES;
    c.sw(slot.wrapping_add(SLOT_TIME), 0);
    c.sw(slot.wrapping_add(SLOT_NEXT_COLLISION), 0);
    c.sw(slot.wrapping_add(SLOT_NEXT_GROUND), 0);
    let mut avnode = rd32(c, av.wrapping_add(GROUP_NODE_LIST));
    let mut occupied: u32 = 0;
    if avnode != 0 {
        loop {
            if (occupied as i64) < 64 {
                c.f[0] = 0x3f80_0000;
                loop {
                    if rd32(c, active.wrapping_add(ACTIVE_DATA)) == 0 {
                        avalanche_start_init_node(c, slot, avnode, active)?;
                        break;
                    }
                    occupied = occupied.wrapping_add(1);
                    let more = (sx(occupied) as i64) < 64;
                    active = active.wrapping_add(ACTIVE_NODE_SIZE);
                    if !more {
                        break;
                    }
                }
            }
            if occupied != 0x40 {
                avnode = rd32(c, avnode.wrapping_add(NODE_NEXT));
            } else {
                let mut act = rd32(c, slot.wrapping_add(SLOT_ACTIVE_LIST));
                c.sw(slot.wrapping_add(SLOT_AVALANCHE), 0);
                if act == 0 {
                    return Ok(AVS_NONE);
                }
                let mut data = rd32(c, act.wrapping_add(ACTIVE_DATA));
                loop {
                    if data != 0 {
                        c.sw(data.wrapping_add(NODE_ACTIVE), 0);
                    }
                    c.sw(act.wrapping_add(ACTIVE_DATA), 0);
                    act = rd32(c, act.wrapping_add(ACTIVE_NEXT));
                    if act == 0 {
                        break;
                    }
                    data = rd32(c, act.wrapping_add(ACTIVE_DATA));
                }
                return Ok(AVS_NONE);
            }
            if avnode == 0 {
                break;
            }
        }
    }
    let _ = gcall(c, AVALANCHE_BUILD_ACTIVE_ARRAY, [slot])?;
    let audio = call_full(c, AUDIO_GET_INSTANCE, [0u64; 8])?;
    call_full(c, SSX_AUDIO_AVALANCHE, [audio, 1, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(0x848));
    let game = rd32(c, world.wrapping_add(0x84));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let danger = c.read_object::<Ai, _>(ai, |a| a.danger_man);
    let count = rd32(c, danger.wrapping_add(0x708));
    c.sw(danger.wrapping_add(0x708), count.wrapping_add(1) as u64);
    let diff = slot.wrapping_sub(AVALANCHE_SLOTS);
    let prod = diff.wrapping_mul(0xb6db_6db7);
    let index = ((prod as i32) >> 2) as u32;
    Ok(sx(index))
}

// --- Avalanche_WriteData (0x002d_82a0). --------------------------------------------------------

/// `int Avalanche_WriteData(int direct, int handle, int offset, char* src, int stride, int rows)`
/// (0x2d82a0): write `rows` rows of `stride` bytes at `src` through `FILESYS_writesync` with a
/// 100-tick timeout. A direct write sends `src` as it is; otherwise each row is byte-reversed
/// into an `operator_new_named` buffer (`tag 0x4a3ae8`), written and freed when non-null.
/// `stride * rows` is computed in 32-bit lanes and returned sign-extended; the whole 64-bit
/// `handle`, `offset` and `src`/buffer lanes are forwarded; the row loop and `rows <= 0` test
/// are whole 64-bit signed compares.
pub fn avalanche_write_data(
    c: &mut Cpu,
    direct: u64,
    handle: u64,
    offset: u64,
    src: u64,
    stride: u32,
    rows: u64,
) -> R<u32> {
    let size_lo = stride.wrapping_mul(rows as u32);
    let size_full = sx(size_lo);
    let result_is_direct = direct != 0;
    if result_is_direct {
        call_full(
            c,
            FILESYS_WRITESYNC,
            [
                handle,
                offset,
                src,
                size_full,
                WRITE_TIMEOUT as u64,
                0,
                0,
                0,
            ],
        )?;
        return Ok(size_lo);
    }
    let buf_full = call_full(
        c,
        OPERATOR_NEW_TAG,
        [size_full, WRITE_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let mut dst = buf_full as u32;
    let mut cur_src = src;
    let mut row_counter: u64 = 0;
    if (rows as i64) > 0 {
        loop {
            let end = sx((cur_src as u32).wrapping_add(stride));
            let next_row = sx((row_counter as u32).wrapping_add(1));
            let empty_row = cur_src == end;
            if !empty_row {
                let mut p = end;
                loop {
                    p = sx((p as u32).wrapping_sub(1));
                    let byte = c.bus.read8(p as u32);
                    c.bus.write8(dst, byte);
                    dst = dst.wrapping_add(1);
                    if cur_src == p {
                        break;
                    }
                }
            }
            row_counter = next_row;
            let more = (row_counter as i64) < (rows as i64);
            cur_src = end;
            if !more {
                break;
            }
        }
    }
    call_full(
        c,
        FILESYS_WRITESYNC,
        [
            handle,
            offset,
            buf_full,
            size_full,
            WRITE_TIMEOUT as u64,
            0,
            0,
            0,
        ],
    )?;
    if buf_full != 0 {
        call_full(c, EA_MEM_FREE, [buf_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(size_lo)
}

// --- Avalanche_GetProximityInfo (0x002d_a1c0). -------------------------------------------------

/// What [`proximity`] finds near a point: the mean position and scale of the avalanche nodes there
/// (zeros divided by zero without any), the nearest one's distance, their count, and whether one
/// of them is of type 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proximity {
    pub position: Vec4,
    pub scale: FpuF32,
    pub nearest: FpuF32,
    pub count: u32,
    pub dense: bool,
}

impl Proximity {
    /// The record as the game lays it out: the position, then the other fields as words.
    pub fn to_bits(self) -> [u128; 2] {
        let words = [
            self.scale.0,
            self.nearest.0,
            self.count,
            u32::from(self.dense),
        ];
        let rest = (words.iter().rev()).fold(0, |bits, word| bits << 32 | u128::from(*word));
        [self.position.to_bits(), rest]
    }
}

/// The nodes with data of the active avalanches that are closer to the point at `pos` than the
/// query's limit.
pub fn proximity(c: &mut Cpu, pos: u32) -> Proximity {
    let gp = c.g[GP][0] as u32;
    // `pos` may point into a rider's position.
    let at = c.peek_at(&[pos], |c| Vec4 {
        x: VuF32(rd32(c, pos)),
        y: VuF32(rd32(c, pos.wrapping_add(4))),
        z: VuF32(rd32(c, pos.wrapping_add(8))),
        w: VuF32::ONE,
    });
    let mut sum = vec_at(c, PROXIMITY_SUM_START);
    let mut scale = FpuF32::ZERO;
    let mut nearest = rdf(c, gp.wrapping_sub(GP_PROXIMITY_FAR));
    let mut count = 0u32;
    let mut dense = false;
    for slot in (AVALANCHE_SLOTS..AVALANCHE_SLOTS_END).step_by(AVALANCHE_SLOT_SIZE as usize) {
        if rd32(c, slot + SLOT_AVALANCHE) == 0 {
            continue;
        }
        let mut node = rd32(c, slot + SLOT_ACTIVE_LIST);
        let limit = rdf(c, gp.wrapping_sub(GP_PROXIMITY_LIMIT));
        while node != 0 {
            let data = rd32(c, node.wrapping_add(ACTIVE_DATA));
            if data != 0 {
                let position = vec_at(c, node.wrapping_add(ACTIVE_POSITION));
                let distance = length(lanes(at, position, |a, b| a - b));
                if distance.lt(limit) {
                    sum = lanes(sum, position, |a, b| a + b);
                    scale = scale + rdf(c, node.wrapping_add(ACTIVE_SCALE));
                    nearest = nearest.min(distance);
                    count = count.wrapping_add(1);
                    dense |= c.lhu(data.wrapping_add(NODE_BASE_TYPE)) == NODE_TYPE_DENSE;
                }
            }
            node = rd32(c, node.wrapping_add(ACTIVE_NEXT));
        }
    }
    let n = FpuF32::from_i32(count as i32);
    let share = VuF32::div(VuF32::ONE, VuF32(n.0));
    Proximity {
        position: Vec4 {
            x: sum.x * share,
            y: sum.y * share,
            z: sum.z * share,
            w: sum.w * share,
        },
        scale: scale.div(n),
        nearest,
        count,
        dense,
    }
}

/// `float4* Avalanche_GetProximityInfo(out, pos)` (0x2da1c0): stores what [`proximity`] finds
/// near `pos` in the two quadwords at `out`, and answers `out`.
pub fn avalanche_get_proximity_info(c: &mut Cpu, out: u32, pos: u32) -> u32 {
    let [position, rest] = proximity(c, pos).to_bits();
    c.bus.write128(out, position);
    c.bus.write128(out.wrapping_add(0x10), rest);
    out
}

// --- Avalanche_UpdateInstance (0x002d_7ca8). ---------------------------------------------------

/// `bool Avalanche_UpdateInstance(tActiveAvalancheNode* node, float t)` (0x2d7ca8): a node
/// without a data block is dead (0). Otherwise samples the history at `t * rate`; a position
/// (`* 30`) past the data's length ends the node (released, 0) unless the data is of type 2
/// (which stays alive); inside, the sampled position, matrix and colour become the node's
/// current ones and a node of another type that emits spawns particles at it through
/// `DynamicEmitter_SpawnAt`. Returns 1 for a node that lives on.
pub fn avalanche_update_instance(c: &mut Cpu, node: u32, t: FpuF32) -> R<u32> {
    let data = rd32(c, node.wrapping_add(ACTIVE_DATA));
    if data == 0 {
        return Ok(0);
    }
    let scaled = t * rdf(c, data.wrapping_add(DATA_RATE));
    let frame = sample_history_value(c, sx(node), scaled)?;
    let data = rd32(c, node.wrapping_add(ACTIVE_DATA));
    let length = rdf(c, data.wrapping_add(DATA_LENGTH));
    if !(scaled * FpuF32(THIRTY_BITS)).lt(length) {
        if c.lhu(data.wrapping_add(DATA_TYPE)) as u16 == DATA_TYPE_KEEP_ALIVE {
            return Ok(1);
        }
        let _ = gcall(c, AVALANCHE_RELEASE_INSTANCE, [node, 0])?;
        return Ok(0);
    }
    c.bus
        .write128(node.wrapping_add(ACTIVE_POSITION), words_quad(frame.pos));
    for (i, row) in frame.mat.iter().enumerate() {
        c.bus.write128(
            node.wrapping_add(ACTIVE_ROTATION)
                .wrapping_add(0x10 * i as u32),
            words_quad(*row),
        );
    }
    c.bus
        .write128(node.wrapping_add(ACTIVE_COLOUR), words_quad(frame.col));
    let data = rd32(c, node.wrapping_add(ACTIVE_DATA));
    if c.lhu(data.wrapping_add(DATA_TYPE)) as u16 == DATA_TYPE_KEEP_ALIVE
        || c.lbu(data.wrapping_add(DATA_EMITS)) == 0
    {
        return Ok(1);
    }
    let fade = rd32(c, node.wrapping_add(ACTIVE_FADE));
    // `+0x1fc` is the emitter's `Cr0.w` (the colour range's alpha lane).
    with_particle_emitter(c, node + ACTIVE_EMITTER + PARTICLE_IN_DYNAMIC, |p| {
        p.cr0[3] = f32::from_bits(fade)
    });
    let before_end = scaled.lt(rdf(c, data.wrapping_add(DATA_LENGTH)));
    let gp = c.g[GP][0] as u32;
    c.f[12] = rd32(c, gp.wrapping_sub(GP_EMITTER_UPDATE_DT));
    let _ = gcall(
        c,
        DYNAMIC_EMITTER_SPAWN_AT,
        [
            node.wrapping_add(ACTIVE_EMITTER),
            node.wrapping_add(ACTIVE_POSITION),
            T4VECT_ZERO,
            node.wrapping_add(ACTIVE_COLOUR),
            before_end as u32,
        ],
    )?;
    Ok(1)
}

// --- Avalanche_LoadState (0x002d_9d68). --------------------------------------------------------

/// `void Avalanche_LoadState(ReplayStream* s)` (0x2d9d68): restore the active avalanches from a
/// replay frame. Stops every slot in use, reads the 0x80-byte record (16 ids, 16 times) through
/// the stream's virtual slot 2, then restarts each avalanche with a valid id and winds the new
/// slot to its saved time: the time is stored in the slot, each active node recomputes its fade
/// and history sample (emitter nodes are flagged to re-emit), and the slot's collision and
/// ground-collision cursors skip every event up to that time.
pub fn avalanche_load_state(c: &mut Cpu, stream: u32) -> R<()> {
    for i in 0..16u32 {
        let slot = AVALANCHE_SLOTS.wrapping_add(i * AVALANCHE_SLOT_SIZE);
        if rd32(c, slot) != 0 {
            let _ = gcall(c, AVALANCHE_STOP, [slot])?;
        }
    }
    // The stream's `Read(buf, 0x80)` fills a lent stack buffer (a virtual slot is a real
    // boundary: an accepted ABI view); the record is copied out at once.
    let record = lend(c, 0x80, |c, buf| {
        let _ = gvcall(c, stream, 0, 2, &[buf, 0x80])?;
        let mut words = [0u32; 32];
        for (i, w) in words.iter_mut().enumerate() {
            *w = rd32(c, buf.wrapping_add(4 * i as u32));
        }
        Ok(words)
    })?;
    for i in 0..16 {
        let id = record[i];
        if (id as i32) < 0 {
            continue;
        }
        let n = avalanche_start(c, sx(id))?;
        if (n as i64) < 0 {
            continue;
        }
        let time_bits = record[16 + i];
        let slot = AVALANCHE_SLOTS
            .wrapping_add((n as u32 as i32).wrapping_mul(AVALANCHE_SLOT_SIZE as i32) as u32);
        c.sw(slot.wrapping_add(SLOT_TIME), time_bits as u64);
        let time = FpuF32(time_bits);
        if time.eq_s(FpuF32::ZERO) {
            continue;
        }
        let mut act = rd32(c, slot.wrapping_add(SLOT_ACTIVE_LIST));
        while act != 0 {
            let data = rd32(c, act.wrapping_add(ACTIVE_DATA));
            if c.lbu(data.wrapping_add(NODE_HAS_EMITTER)) != 0 {
                c.sw(act.wrapping_add(ACTIVE_UPDATE_EMITTERS), 1);
            }
            c.f[12] = time_bits;
            let _ = gcall(c, AVALANCHE_COMPUTE_FADE, [act])?;
            let _ = sample_history_value(c, sx(act), time)?;
            act = rd32(c, act.wrapping_add(ACTIVE_NEXT));
        }
        let group = rd32(c, slot.wrapping_add(SLOT_AVALANCHE));
        // Skip the collisions (8-byte records, time first) up to the time.
        let mut cur = rd32(c, slot.wrapping_add(SLOT_NEXT_COLLISION)) as i32;
        let count = c.lhu(group.wrapping_add(GROUP_NUM_COLLISIONS)) as i32;
        while cur < count {
            let at = group
                .wrapping_add(GROUP_COLLISIONS)
                .wrapping_add((cur as u32) << 3);
            if !rdf(c, at).le(time) {
                break;
            }
            cur = cur.wrapping_add(1);
            c.sw(slot.wrapping_add(SLOT_NEXT_COLLISION), cur as u32 as u64);
        }
        // Ground collisions (4-byte records: the old body reads the first halfword as the time).
        let mut cur = rd32(c, slot.wrapping_add(SLOT_NEXT_GROUND)) as i32;
        let count = c.lhu(group.wrapping_add(GROUP_NUM_GROUND_COLLISIONS)) as i32;
        while cur < count {
            let at = group
                .wrapping_add(GROUP_GROUND)
                .wrapping_add((cur as u32) << 2);
            let t = FpuF32::from_i32(c.lhu(at) as i32);
            if !t.le(time) {
                break;
            }
            cur = cur.wrapping_add(1);
            c.sw(slot.wrapping_add(SLOT_NEXT_GROUND), cur as u32 as u64);
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_avalanche_add_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_add_node(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg64(c, 2),
        farg(c, 0),
        farg(c, 1),
        farg(c, 2),
        farg(c, 3),
    );
    done_void(c, ra, r);
}

fn a_avalanche_set_node_emitter(c: &mut Cpu) {
    avalanche_set_node_emitter(c, arg64(c, 0), arg(c, 1));
}

fn a_avalanche_bake_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_bake_all(c);
    done_void(c, ra, r);
}

fn a_avalanche_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_start(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_avalanche_write_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_write_data(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg64(c, 5),
    );
    done_u32(c, ra, r);
}

fn a_avalanche_get_proximity_info(c: &mut Cpu) {
    let out = avalanche_get_proximity_info(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = sx(out);
    ret(c);
}

fn a_avalanche_update_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_update_instance(c, arg(c, 0), farg(c, 0));
    done_u32(c, ra, r);
}

fn a_avalanche_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_load_state(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_a1c0,
        a_avalanche_get_proximity_info,
        "Avalanche_GetProximityInfo",
    ),
    (0x002d_92d0, a_avalanche_add_node, "Avalanche_AddNode"),
    (
        0x002d_9538,
        a_avalanche_set_node_emitter,
        "Avalanche_SetNodeEmitter",
    ),
    (0x002d_96e0, a_avalanche_bake_all, "Avalanche_BakeAll"),
    (0x002d_97a8, a_avalanche_start, "Avalanche_Start"),
    (0x002d_82a0, a_avalanche_write_data, "Avalanche_WriteData"),
    (0x002d_9d68, a_avalanche_load_state, "Avalanche_LoadState"),
    (
        0x002d_7ca8,
        a_avalanche_update_instance,
        "Avalanche_UpdateInstance",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avalanche_3::{GP_PATCH_COLOUR_SCALE2, GP_UPDATE_TIME_STEP, T4VECT_ORIGIN};
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `avalanche_6`).
    const GATE: u32 = DATA + 0x3d00;
    const MAGIC: u32 = 0x5e27_0008;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x177_f000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    /// Allocator fixture control and arena.
    const ALLOC_CTRL: u32 = F + 0x3e000;
    const ALLOC_ARENA: u32 = F + 0x10000;
    /// Audio getter result word for the Start fixture.
    const AUDIO_RET: u32 = F + 0x12000;
    /// The 0x80-byte record the stream fake hands out, and the stand-in `Read` address.
    const READ_SRC: u32 = F + 0x3d000;
    const STREAM_READ: u32 = 0x0031_7e50;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! log_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*
        };
    }

    log_fakes! {
        fake_002d9a80, 0x002d_9a80, ssx3_ee::s09::OVERRIDE_002D9A80, ssx3_ee::s09::f_002d9a80__generated;
        fake_002d9660, 0x002d_9660, ssx3_ee::s09::OVERRIDE_002D9660, ssx3_ee::s09::f_002d9660__generated;
        fake_002d8258, 0x002d_8258, ssx3_ee::s09::OVERRIDE_002D8258, ssx3_ee::s09::f_002d8258__generated;
        fake_002d87d0, 0x002d_87d0, ssx3_ee::s09::OVERRIDE_002D87D0, ssx3_ee::s09::f_002d87d0__generated;
        fake_002da028, 0x002d_a028, ssx3_ee::s09::OVERRIDE_002DA028, ssx3_ee::s09::f_002da028__generated;
        fake_002d7e60, 0x002d_7e60, ssx3_ee::s09::OVERRIDE_002D7E60, ssx3_ee::s09::f_002d7e60__generated;
        fake_002d7c00, 0x002d_7c00, ssx3_ee::s09::OVERRIDE_002D7C00, ssx3_ee::s09::f_002d7c00__generated;
        fake_00371600, 0x0037_1600, ssx3_ee::s12::OVERRIDE_00371600, ssx3_ee::s12::f_00371600__generated;
        fake_00370dc8, 0x0037_0dc8, ssx3_ee::s12::OVERRIDE_00370DC8, ssx3_ee::s12::f_00370dc8__generated;
        fake_0029def0, 0x0029_def0, ssx3_ee::s08::OVERRIDE_0029DEF0, ssx3_ee::s08::f_0029def0__generated;
        fake_003dec80, 0x003d_ec80, ssx3_ee::s14::OVERRIDE_003DEC80, ssx3_ee::s14::f_003dec80__generated;
        fake_00317e98, 0x0031_7e98, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_ee::s10::f_00317e98__generated;
        fake_003717c0, 0x0037_17c0, ssx3_ee::s12::OVERRIDE_003717C0, ssx3_ee::s12::f_003717c0__generated;
        fake_002d81b0, 0x002d_81b0, ssx3_ee::s09::OVERRIDE_002D81B0, ssx3_ee::s09::f_002d81b0__generated;
        fake_002d7dd8, 0x002d_7dd8, ssx3_ee::s09::OVERRIDE_002D7DD8, ssx3_ee::s09::f_002d7dd8__generated;
    }

    /// The stream's `Read` (a stand-in at `0x317e50`): copies the fixture's 0x80-byte record
    /// from `READ_SRC` into the lent buffer in `a1`, then logs the call.
    fn fake_00317e50(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00317e50),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let buf = c.g[A1][0] as u32;
        for i in 0..32u32 {
            let w = c.bus.read32(READ_SRC + 4 * i);
            c.bus.write32(buf.wrapping_add(4 * i), w);
        }
        fakes::fake(c, STREAM_READ, ra);
    }

    fn fake_00317d70(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00317d70),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW_NAMED, ra);
        let n = c.bus.read32(ALLOC_CTRL);
        c.bus.write32(ALLOC_CTRL, n.wrapping_add(1));
        c.g[V0][0] = ALLOC_ARENA.wrapping_add(n.wrapping_mul(0x400)) as u64;
    }

    fn fake_00317e30(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00317e30),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let size = c.g[A0][0] as u32;
        fakes::fake(c, OPERATOR_NEW_TAG, ra);
        if size == 0 {
            c.g[V0][0] = 0;
            return;
        }
        let n = c.bus.read32(ALLOC_CTRL);
        c.bus.write32(ALLOC_CTRL, n.wrapping_add(1));
        let low = ALLOC_ARENA.wrapping_add(n.wrapping_mul(0x100));
        c.g[V0][0] = low as u64 | 0xdead_beef_0000_0000;
    }

    fn fake_002ee7c8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002ee7c8),
                ssx3_ee::s09::f_002ee7c8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, WEATHER_COLOUR_R, ra);
        c.f[0] = 0x3e80_0000;
    }

    fn fake_002ee810(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002ee810),
                ssx3_ee::s09::f_002ee810__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, WEATHER_COLOUR_G, ra);
        c.f[0] = 0x3f00_0000;
    }

    fn fake_002ee858(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002ee858),
                ssx3_ee::s09::f_002ee858__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, WEATHER_COLOUR_B, ra);
        c.f[0] = 0x3f40_0000;
    }

    fn fake_0028b180(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_0028b180),
                ssx3_ee::s07::f_0028b180__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AUDIO_GET_INSTANCE, ra);
        c.g[V0][0] = c.bus.read64(AUDIO_RET);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D9A80),
                fake_002d9a80,
                prev_cell(fake_002d9a80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D9660),
                fake_002d9660,
                prev_cell(fake_002d9660),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D8258),
                fake_002d8258,
                prev_cell(fake_002d8258),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D87D0),
                fake_002d87d0,
                prev_cell(fake_002d87d0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DA028),
                fake_002da028,
                prev_cell(fake_002da028),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D7E60),
                fake_002d7e60,
                prev_cell(fake_002d7e60),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D7C00),
                fake_002d7c00,
                prev_cell(fake_002d7c00),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371600),
                fake_00371600,
                prev_cell(fake_00371600),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370DC8),
                fake_00370dc8,
                prev_cell(fake_00370dc8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029DEF0),
                fake_0029def0,
                prev_cell(fake_0029def0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEC80),
                fake_003dec80,
                prev_cell(fake_003dec80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_00317e98,
                prev_cell(fake_00317e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_00317d70,
                prev_cell(fake_00317d70),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_00317e30,
                prev_cell(fake_00317e30),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE7C8),
                fake_002ee7c8,
                prev_cell(fake_002ee7c8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE810),
                fake_002ee810,
                prev_cell(fake_002ee810),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE858),
                fake_002ee858,
                prev_cell(fake_002ee858),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_0028b180,
                prev_cell(fake_0028b180),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
                fake_003717c0,
                prev_cell(fake_003717c0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D81B0),
                fake_002d81b0,
                prev_cell(fake_002d81b0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D7DD8),
                fake_002d7dd8,
                prev_cell(fake_002d7dd8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_00317e50,
                prev_cell(fake_00317e50),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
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

    pair_u64!(
        old_avalanche_start,
        new_avalanche_start,
        ssx3_ee::s09::f_002d97a8__generated,
        a_avalanche_start
    );
    pair_u64!(
        old_avalanche_write_data,
        new_avalanche_write_data,
        ssx3_ee::s09::f_002d82a0__generated,
        a_avalanche_write_data
    );

    // --- Avalanche_AddNode (0x2d92d0). ---------------------------------------------------------
    // Branches reached: empty list -> allocate group; first node matches; second node matches;
    // no match -> allocate group; noncanonical whole-64-bit id (no match); kinds 2/5/other and
    // high-bit whole kind values; minimum extent x/y/z chosen (both compare orders and recompute);
    // record table count/flag and instance render-flag writes. Allocator fake returns fixture
    // arena pointers; both calls are compared.
    #[test]
    fn avalanche_add_node_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002d92d0__generated,
            a_avalanche_add_node,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_92d0);
                c.g[GP][0] = GAME_GP as u64;
                let gp = GAME_GP;
                let inst = F + 0x1000;
                let n1 = F + 0x2000;
                let n2 = F + 0x2100;
                let old_rec = F + 0x2200;
                fill(c, &mut r, F + 0x1000, 0x2000 / 4);
                fill(c, &mut r, ALLOC_ARENA, 0x3000 / 4);
                c.bus.write32(ALLOC_CTRL, 0);
                for i in 0..8u32 {
                    let bits = if i % 2 == 0 {
                        r.edge_f32()
                    } else {
                        r.next_u32()
                    };
                    c.bus.write32(inst + 0x60 + 4 * i, bits);
                }
                c.bus.write32(inst + 0x90, r.next_u32());
                let id = 0x40u32 + seed % 5;
                let id_arg: u64 = match seed % 17 {
                    0 => 0xdead_beef_0000_0000 | id as u64,
                    1 => 0xffff_ffff_0000_0000 | id as u64,
                    _ => id as u64,
                };
                let kind: u64 = match (seed / 3) % 7 {
                    0 => 2,
                    1 => 5,
                    2 => 1,
                    3 => 3,
                    4 => 0xdead_beef_0000_0002,
                    5 => 0xffff_ffff_0000_0005,
                    _ => 0,
                };
                for i in 0..4u32 {
                    c.f[(12 + i) as usize] = if (seed >> (i + 2)) & 1 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(50.0)
                    };
                }
                let list_head = match seed % 4 {
                    0 => 0,
                    1 => {
                        c.bus.write32(n1, id);
                        c.bus.write32(n1 + 8, n2);
                        c.bus.write32(n1 + 4, old_rec);
                        n1
                    }
                    2 => {
                        c.bus.write32(n1, id + 1);
                        c.bus.write32(n1 + 8, n2);
                        c.bus.write32(n2, id);
                        c.bus.write32(n2 + 8, 0);
                        c.bus.write32(n2 + 4, old_rec);
                        n2
                    }
                    _ => {
                        c.bus.write32(n1, id + 1);
                        c.bus.write32(n1 + 8, 0);
                        c.bus.write32(n1 + 4, old_rec);
                        n1
                    }
                };
                c.bus.write32(gp.wrapping_add(GP_AVALANCHE_LIST), list_head);
                c.bus
                    .write32(gp.wrapping_add(GP_AVALANCHE_RECORD_COUNT), seed % 40);
                c.bus
                    .write32(gp.wrapping_add(GP_AVALANCHE_DIRTY), r.next_u32());
                for off in [GP_EXTENT_X, GP_EXTENT_Y, GP_EXTENT_Z] {
                    c.bus.write32(gp.wrapping_sub(off), r.edge_f32());
                }
                c.g[A0][0] = id_arg;
                c.g[A1][0] = (inst as u64)
                    | (if seed % 5 == 0 {
                        0xffff_ffff_0000_0000
                    } else {
                        0
                    });
                c.g[A2][0] = kind;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_SetNodeEmitter (0x2d9538). --------------------------------------------------
    // Branch coverage: no groups/empty list; group node-list empty; groups and node chains of
    // length 0..3; target in first/second/third/later node; absent id; noncanonical whole id;
    // permanent base type 2 (no change); non-permanent matched node with aligned and unaligned
    // node/param pairs (both 0x20-byte chunk loops and the always-unaligned 0x18-byte tail).
    #[test]
    fn avalanche_set_node_emitter_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002d9538__generated,
            a_avalanche_set_node_emitter,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_9538);
                c.g[GP][0] = GAME_GP as u64;
                fill(c, &mut r, F + 0x100, 0x6000 / 4);
                let groups = seed % 4;
                let mut head = 0u32;
                for g in (0..groups).rev() {
                    let group = F + 0x100 + g * 0x40;
                    let count = ((seed / (g + 1)) % 4) as u32;
                    let skew = if (seed / 4) % 2 == 1 { 4 } else { 0 };
                    let mut first = 0u32;
                    for k in (0..count).rev() {
                        let node = F + 0x1000 + (g * 4 + k) * 0x100 + skew;
                        let base = if (seed + k) % 4 == 0 {
                            2
                        } else {
                            ((g + k) % 2) as u16
                        };
                        let idv = if seed % 11 == 0 && g == 0 && k == 0 {
                            0x8000_0000u32
                        } else {
                            1 + g * 4 + k
                        };
                        c.bus.write32(node + 0xf8, idv);
                        c.bus.write32(node + 0xf4, first);
                        c.bus.write16(node + 0xf0, base);
                        c.bus.write8(node + 0xf2, 0);
                        first = node;
                    }
                    c.bus.write32(group + 4, first);
                    c.bus.write32(group + 8, head);
                    head = group;
                }
                c.bus.write32(GAME_GP.wrapping_add(0x9c0), head);
                let target_id: u32 = if seed % 5 == 4 {
                    99
                } else if seed % 11 == 0 {
                    0x8000_0000
                } else {
                    1 + r.next_u32() % 12
                };
                let id_arg: u64 = if seed % 13 == 0 {
                    0xdead_beef_0000_0000 | target_id as u64
                } else {
                    sx(target_id)
                };
                c.g[A0][0] = id_arg;
                let params = F + 0x5000 + (seed % 8);
                c.g[A1][0] = (params as u64)
                    | (if seed % 7 == 0 {
                        0x1234_5678_0000_0000
                    } else {
                        0
                    });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_BakeAll (0x2d96e0). ---------------------------------------------------------
    // Branch coverage: list head empty vs 1..3 groups; the group chain walked through +8; the
    // four logged callees (FreeHistories, BakeGroup per group, ExportHistoryFiles,
    // LoadHistoryFile) all reached in order with the group argument on each BakeGroup call.
    #[test]
    fn avalanche_bake_all_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002d96e0__generated,
            a_avalanche_bake_all,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_96e0);
                c.g[GP][0] = GAME_GP as u64;
                let ng = seed % 4;
                let mut head = 0u32;
                for g in (0..ng).rev() {
                    let group = F + 0x1000 + g * 0x40;
                    fill(c, &mut r, group, 0x40 / 4);
                    c.bus.write32(group + 8, head);
                    head = group;
                }
                c.bus.write32(GAME_GP.wrapping_add(GP_AVALANCHE_LIST), head);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- copy_matrix (the identity-matrix copies of Avalanche_Start). --------------------------
    // Against the old `lqc2`/`sqc2` pairs on the VU0 model, typed side only: random rows,
    // scrambled registers, aligned and unaligned (low four bits ignored) source and destination,
    // and a destination overlapping the source.

    #[test]
    fn copy_matrix_matches_vu0_model() {
        let mut a = crate::difftest::fresh();
        let mut b = crate::difftest::fresh();
        let mut r = Rng(0x2d97_a841_0e47_0006);
        for case in 0..4_000u32 {
            let from = F + 0x20000 + (r.next_u32() % 4) * 0x10 + (r.next_u32() % 4) * 4;
            let to = match r.next_u32() % 3 {
                0 => F + 0x21000 + (r.next_u32() % 4) * 4,
                1 => from + 0x10,
                _ => from.wrapping_sub(0x20),
            };
            let state = r.next_u32() as u64;
            for c in [&mut a, &mut b] {
                crate::difftest::scramble(c, &mut Rng(state | 1));
                fill(c, &mut Rng(state), F + 0x1ff00, 0x1300 / 4);
            }
            for i in 0..4u32 {
                a.lqc2(1 + i as usize, from + 0x10 * i);
            }
            for i in 0..4u32 {
                a.sqc2(1 + i as usize, to + 0x10 * i);
            }
            copy_matrix(&mut b, from, to);
            let ram = |c: &mut Cpu| -> Vec<u32> {
                (0..0x1300 / 4)
                    .map(|i| c.bus.read32(F + 0x1ff00 + 4 * i))
                    .collect()
            };
            assert_eq!(
                ram(&mut *a),
                ram(&mut *b),
                "case {case}: {from:#x} -> {to:#x}"
            );
            for reg in 0..32 {
                assert_eq!(
                    a.bus.plat.vf(reg),
                    b.bus.plat.vf(reg),
                    "case {case}: vf{reg}"
                );
            }
            assert_eq!(a.bus.plat.acc(), b.bus.plat.acc(), "case {case}: acc");
        }
    }

    // --- Avalanche_Start (0x2d97a8). -----------------------------------------------------------
    // Branches reached: 0..3 groups (and no matching id); matching first/later group; unknown id;
    // noncanonical whole-64-bit id; already running in a slot -> AVS_NONE; all 16 slots busy ->
    // next group/AVS_NONE; free slots at all positions; avalanche with 0 nodes; active nodes all
    // free, partly occupied, all-but-one/two free (run out with claimed list nonempty), and all
    // 64 occupied (run out with empty claimed list); emitter and non-emitter nodes; weather
    // colour f0 results stored into the emitter C0 quad; whole audio pointer forwarded; danger
    // count increment and slot index return.
    #[test]
    fn avalanche_start_boundary() {
        const IDS: [u32; 3] = [10, 20, 30];
        const DUMMY: u32 = F + 0xc00;
        fakes::boundary_mapped(
            old_avalanche_start,
            new_avalanche_start,
            512,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_97a8);
                c.g[GP][0] = GAME_GP as u64;
                let gp = GAME_GP;
                let n_av = seed % 4;
                let target_idx = (seed / 4) % 4;
                let slots_mode = (seed / 16) % 6;
                let nodes_mode = (seed / 96) % 4;
                let emitters = seed % 3 != 0;
                let target_id = if target_idx < n_av {
                    IDS[target_idx as usize]
                } else {
                    99
                };
                let id_arg: u64 = if seed % 13 == 0 {
                    99
                } else if seed % 17 == 0 {
                    0xdead_beef_0000_0000 | target_id as u64
                } else {
                    sx(target_id)
                };
                fill(c, &mut r, IDENTITY_MATRIX, 16);
                fill(c, &mut r, AVALANCHE_SLOTS, 0x1c0 / 4);
                let audio_full: u64 = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000 | (F + 0x800) as u64,
                    2 => 0x0000_0001_1234_5678,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(AUDIO_RET, audio_full);
                c.bus.write32(gp.wrapping_add(0x410), F + 0x800);
                let mut head = 0u32;
                for a in (0..n_av).rev() {
                    let av = F + 0x100 + 0x400 * a;
                    fill(c, &mut r, av, 0x400 / 4);
                    c.bus.write32(av, IDS[a as usize]);
                    let n_nodes = r.next_u32() % 4;
                    let mut first = 0u32;
                    for k in (0..n_nodes).rev() {
                        let node = F + 0x1000 + 0x1000 * a + 0x200 * k;
                        fill(c, &mut r, node, 0x120 / 4);
                        let base = (r.next_u32() % 4) as u16;
                        let emitter = emitters && r.next_u32() % 2 == 0;
                        let next = if k + 1 < n_nodes { node + 0x200 } else { 0 };
                        let inst = F + 0x5000 + 0x100 * (4 * a + k);
                        c.bus.write16(node + NODE_BASE_TYPE, base);
                        c.bus.write8(node + NODE_HAS_EMITTER, emitter as u8);
                        c.bus.write32(node + NODE_NEXT, next);
                        c.bus.write32(node + NODE_INSTANCE, inst);
                        c.bus.write32(node + NODE_ACTIVE, 0);
                        fill(c, &mut r, inst, 0x80 / 4);
                        first = node;
                    }
                    c.bus.write32(av + GROUP_NODE_LIST, first);
                    c.bus.write32(av + GROUP_NEXT, head);
                    head = av;
                }
                c.bus.write32(gp.wrapping_add(GP_AVALANCHE_LIST), head);
                let which = ((seed / 16) / 6) % 16;
                for i in 0..16u32 {
                    let used = match slots_mode {
                        0 => false,
                        1 => r.next_u32() % 2 == 0,
                        2 => i == which,
                        3 => true,
                        4 => i % 2 == 0 || r.next_u32() % 2 == 0,
                        _ => i != which,
                    };
                    let value = if used {
                        if slots_mode == 2 && target_idx < n_av {
                            F + 0x100 + 0x400 * target_idx
                        } else {
                            DUMMY + 0x40 * i
                        }
                    } else {
                        0
                    };
                    c.bus
                        .write32(AVALANCHE_SLOTS + i * AVALANCHE_SLOT_SIZE, value);
                }
                let free0 = ((seed * 7) % 64) as u32;
                let free1 = ((seed * 7 + 17) % 64) as u32;
                let free_count = 1 + r.next_u32() % 2;
                let n_occ = r.next_u32() % 6;
                for i in 0..64u32 {
                    let occupied = match nodes_mode {
                        0 => false,
                        1 => i < n_occ,
                        2 => !((free_count >= 1 && i == free0) || (free_count >= 2 && i == free1)),
                        _ => true,
                    };
                    if occupied {
                        c.bus
                            .write32(ACTIVE_NODES + i * ACTIVE_NODE_SIZE + ACTIVE_DATA, DUMMY);
                    }
                }
                let w = F + 0x7000;
                fill(c, &mut r, w, 0xa40 / 4);
                c.bus.write32(gp.wrapping_sub(0x848), w);
                c.bus.write32(w + 0x84, w + 0x100);
                c.bus.write32(w + 0x10c, w + 0x200);
                c.bus.write32(w + 0x2a8, w + 0x300);
                c.bus.write32(w + 0xa08, r.next_u32());
                c.g[A0][0] = id_arg;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_WriteData (0x2d82a0). -------------------------------------------------------
    // Branches reached: direct write (low nonzero and high-only nonzero / noncanonical direct);
    // buffered path with negative whole rows (low nonzero) skipping the copy loop, zero rows,
    // and positive rows 1..4 with stride 0/1/3/5/8 and high-bit stride; row reversal and
    // byte copy into the fixture buffer (captured by RAM diff); zero-size allocation returns 0
    // and skips the free; nonzero allocation pointer with noncanonical high bits forwarded whole
    // to writesync and EA_MemFree; sign-extended stride*rows result.
    #[test]
    fn avalanche_write_data_boundary() {
        fakes::boundary_mapped(
            old_avalanche_write_data,
            new_avalanche_write_data,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_82a0);
                let src = F + 0x1000;
                fill(c, &mut r, src, 0x100 / 4);
                fill(c, &mut r, ALLOC_ARENA, 0x2000 / 4);
                c.bus.write32(ALLOC_CTRL, 0);
                let direct: u64 = if seed % 2 == 0 {
                    0
                } else {
                    match (seed / 2) % 5 {
                        0 => 0xdead_beef_0000_0000,
                        1 => 1,
                        2 => 0x0000_0001_0000_0001,
                        3 => 0xffff_ffff_0000_0000,
                        _ => (seed as u64) | 0x0000_0002_0000_0000,
                    }
                };
                let handle: u64 = match (seed / 3) % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000 | (F + 0x2000) as u64,
                    2 => 0x0000_0001_0000_0000 | 7,
                    _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
                };
                let offset: u64 = match (seed / 5) % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0040,
                    2 => 0x0000_0001_0000_0080,
                    _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
                };
                let stride: u64 = match (seed / 7) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 5,
                    4 => 8,
                    _ => 0xdead_beef_0000_0003,
                };
                let rows: u64 = match (seed / 11) % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 0xffff_ffff_0000_0001,
                    5 => 0xffff_ffff_2000_0000,
                    6 => 3,
                    7 => 0x8000_0000_0000_0000,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                c.g[A0][0] = direct;
                c.g[A1][0] = handle;
                c.g[A2][0] = offset;
                c.g[A3][0] = src as u64;
                c.g[T0][0] = stride;
                c.g[T1][0] = rows;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_GetProximityInfo (0x2da1c0). ------------------------------------------------

    pair_u64!(
        old_avalanche_get_proximity_info,
        new_avalanche_get_proximity_info,
        ssx3_ee::s09::f_002da1c0__generated,
        a_avalanche_get_proximity_info
    );

    const OUT: u32 = F + 0x100;
    const POS: u32 = F + 0x200;
    const NODES: u32 = F + 0x1000;
    const NODE_STRIDE: u32 = 0x300;
    const DATAS: u32 = F + 0x4000;

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// Up to eight nodes in chains that the 16 slots share, near to and far from the point, with
    /// and without data, of several types; also random limits and starting sums.
    fn proximity_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const SPOTS: [f32; 9] = [-100.0, -1.0, 0.0, 0.5, 1.0, 3.0, 25.0, 100.0, 1000.0];
        const SCALES: [f32; 10] = [
            0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 1500.0, 1e-3, 3.0e38, -3.0e38,
        ];
        fill(c, r, OUT, 0x10);
        for i in 0..3 {
            let v = pick(r, &SPOTS);
            c.bus.write32(POS + 4 * i, v.to_bits());
        }
        for (i, v) in (0..).zip([0.0f32, 1.0, -2.0, 0.5]) {
            c.bus.write32(0x004f_f120 + 4 * i, v.to_bits());
        }
        let far = pick(r, &[50.0f32, 1000.0, 1.0e6, 1.0e30]);
        c.bus.write32(GAME_GP - 0x3cbc, far.to_bits());
        let limit = pick(r, &[10.0f32, 100.0, 1.0e4, 1.0e12, 0.0]);
        c.bus.write32(GAME_GP - 0x3cb8, limit.to_bits());
        for k in 0..8 {
            let (node, data) = (NODES + NODE_STRIDE * k, DATAS + 0x100 * k);
            fill(c, r, node, 0xc0);
            for i in 0..4 {
                let v = pick(r, &SPOTS);
                c.bus.write32(node + 0x60 + 4 * i, v.to_bits());
            }
            let scale = pick(r, &SCALES);
            c.bus.write32(node + 0xb0, scale.to_bits());
            let has_data = r.next_u32() % 4 != 0;
            c.bus.write32(node + 0x2e0, if has_data { data } else { 0 });
            let last = k == 7 || r.next_u32() % 2 == 0;
            c.bus
                .write32(node + 0x2e4, if last { 0 } else { node + NODE_STRIDE });
            fill(c, r, data, 0x40);
            let kind = pick(r, &[2, 0, 1, 3, 2]);
            c.bus.write16(data + 0xf0, kind);
        }
        for slot in 0..16 {
            let record = 0x0053_8938 + 0x1c * slot;
            fill(c, r, record, 7);
            let live = seed % 7 != 0 && r.next_u32() % 4 != 0;
            let avalanche = r.next_u32() | 1;
            c.bus.write32(record, if live { avalanche } else { 0 });
            let head = NODES + NODE_STRIDE * (r.next_u32() % 8);
            let empty = r.next_u32() % 3 == 0;
            c.bus.write32(record + 4, if empty { 0 } else { head });
        }
        if seed % 7 == 0 {
            // No avalanche, but a node at the point in the words after the last slot.
            const END: u32 = 0x0053_8af8;
            for i in 0..3 {
                let lane = c.bus.read32(POS + 4 * i);
                c.bus.write32(NODES + 0x60 + 4 * i, lane);
            }
            c.bus.write32(NODES + 0x2e0, DATAS);
            c.bus.write32(GAME_GP - 0x3cb8, 100.0f32.to_bits());
            c.bus.write32(END, 1);
            c.bus.write32(END + 4, NODES);
        }
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = sx(POS);
    }

    #[test]
    fn avalanche_get_proximity_info_boundary() {
        fakes::boundary_mapped(
            old_avalanche_get_proximity_info,
            new_avalanche_get_proximity_info,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_a1c0);
                proximity_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The value form answers what the generated body stores.
    #[test]
    fn proximity_matches_pointer() {
        for seed in 0..200 {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, seed, 0x002d_a1c0);
            proximity_fixture(&mut c, &mut r, seed);
            let value = proximity(&mut c, POS).to_bits();
            // Without the oracle (replay, record) the value form alone: its bits are the outcome
            // the live run certified against what the generated body stores.
            if crate::difftest::vectors::replay() {
                let mut d = crate::difftest::vectors::Digest::default();
                for v in value {
                    d.u64(v as u64);
                    d.u64((v >> 64) as u64);
                }
                crate::difftest::vectors::check_outcome(seed, &d);
                continue;
            }
            ssx3_ee::s09::f_002da1c0__generated(&mut c);
            let stored = [OUT, OUT + 0x10].map(|at| c.bus.read128(at));
            assert_eq!(value, stored, "seed {seed}");
        }
    }
    // --- Avalanche_LoadState (0x2d9d68) and Avalanche_UpdateInstance (0x2d7ca8). --------------
    // `Avalanche_SampleHistory` (and the `Math_SinCos` and `Avalanche_Start` bodies the old side
    // reaches through its call table) run for real on both sides: the typed side calls the
    // owned cores directly, so those entries are dropped from the call log; everything they
    // call (fade, emitter spawn, allocator, audio) is a logged fake on both sides.

    const SAMPLE_HISTORY: u32 = 0x002d_5778;
    const MATH_SIN_COS: u32 = 0x0031_be50;

    fn drop_folded(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            SAMPLE_HISTORY | MATH_SIN_COS | 0x002d_97a8 => fakes::Map::Drop(0),
            // The callees that take a float argument: `ComputeFade` (time), `DynamicEmitter_Setup`
            // and `DynamicEmitter_SpawnAt` (all `f12`).
            AVALANCHE_COMPUTE_FADE | DYNAMIC_EMITTER_SETUP | DYNAMIC_EMITTER_SPAWN_AT => {
                fakes::Map::Keep
            }
            // Every other callee (`ApplyHistoryData`, `ReleaseInstance`, `Stop`, the stream
            // `Read`, ...) takes integers only: the old body leaves a stale `f12`/`f13` from its
            // vector code that the typed side does not reproduce (an argument-audit matter).
            _ => fakes::Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0]),
        }
    }

    /// The globals `Avalanche_SampleHistory` reads: identity matrix, origin, gp scalars.
    fn sample_globals(c: &mut Cpu) {
        elf_image(c);
        let ident: [u32; 16] = [
            0x3f80_0000,
            0,
            0,
            0,
            0,
            0x3f80_0000,
            0,
            0,
            0,
            0,
            0x3f80_0000,
            0,
            0,
            0,
            0,
            0x3f80_0000,
        ];
        for (i, w) in ident.into_iter().enumerate() {
            c.bus.write32(IDENTITY_MATRIX + 4 * i as u32, w);
        }
        for (i, w) in [0, 0, 0, 0x3f80_0000u32].into_iter().enumerate() {
            c.bus.write32(T4VECT_ORIGIN + 4 * i as u32, w);
        }
        c.bus.write32(GAME_GP + GP_UPDATE_TIME_STEP, 0x3c88_8889);
        c.bus.write32(GAME_GP + GP_PATCH_COLOUR_SCALE2, 0x3f80_0000);
    }

    /// A history data block (`tAvalancheNode`, 0x120 bytes) at `data` whose frames are at
    /// `frames`: `len` frames, rate, type and emitter flag.
    #[allow(clippy::too_many_arguments)]
    fn history_data(
        c: &mut Cpu,
        r: &mut Rng,
        data: u32,
        frames: u32,
        len: u32,
        rate: f32,
        ty: u16,
        emits: bool,
        zero_axes: bool,
    ) {
        fill(c, r, data, 0x120 / 4);
        c.bus.write32(data + DATA_LENGTH, (len as f32).to_bits());
        c.bus.write32(data + DATA_RATE, rate.to_bits());
        c.bus.write16(data + DATA_TYPE, ty);
        c.bus.write8(data + DATA_EMITS, emits as u8);
        c.bus.write32(data + NODE_HISTORY, frames);
        fill(c, r, frames, 0x200 / 4);
        for i in 0..(len + 3) {
            if zero_axes {
                for k in 6..9 {
                    c.bus.write8(frames + 10 * i + k, 0);
                }
            }
        }
    }

    fn old_load_state(c: &mut Cpu) {
        ssx3_ee::s09::f_002d9d68__generated(c);
    }

    fn new_load_state(c: &mut Cpu) {
        a_avalanche_load_state(c);
    }

    pair_u64!(
        old_update_instance,
        new_update_instance,
        ssx3_ee::s09::f_002d7ca8__generated,
        a_avalanche_update_instance
    );

    // Branches reached: stop of used/free slots; ids negative, unknown, repeated (already
    // running) and valid; a free slot found or all 16 busy, and active nodes running out; zero
    // and nonzero times; avalanches with 1..3 nodes (emitter and plain, zero and nonzero
    // rotation axes, rates 0.5/1/2, histories of 3..8 frames) so the sampled frame is reached
    // before, at and past the end; replay emission through the fake spawn; the collision and
    // ground cursors stopping at the first later record, skipping some and all. Not reached:
    // unwinding callees (no fixture unwinds) and loop back-edge event delivery (no cycles).
    #[test]
    fn avalanche_load_state_boundary() {
        const IDS: [u32; 3] = [10, 20, 30];
        const LS: u32 = F + 0x20000;
        const STREAM: u32 = LS;
        const VT: u32 = LS + 0x100;
        const GROUPS: u32 = LS + 0x1000;
        const NODES: u32 = LS + 0x2000;
        const INST: u32 = LS + 0x4000;
        const FRAMES: u32 = LS + 0x6000;
        const WORLD: u32 = LS + 0x8000;
        const DUMMY: u32 = LS + 0x9000;
        fakes::boundary_mapped(
            old_load_state,
            new_load_state,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_9d68);
                sample_globals(c);
                let gp = GAME_GP;
                let n_av = 1 + seed % 3;
                for i in 0..16u32 {
                    for w in 0..7u32 {
                        c.bus
                            .write32(AVALANCHE_SLOTS + i * AVALANCHE_SLOT_SIZE + 4 * w, 0);
                    }
                }
                let mut head = 0u32;
                for a in (0..n_av).rev() {
                    let av = GROUPS + 0x400 * a;
                    fill(c, &mut r, av, 0x400 / 4);
                    c.bus.write32(av, IDS[a as usize]);
                    let n_nodes = 1 + r.next_u32() % 3;
                    for k in (0..n_nodes).rev() {
                        let idx = 3 * a + k;
                        let node = NODES + 0x200 * idx;
                        let len = 3 + (seed + idx) % 6;
                        let rate = [0.5f32, 1.0, 2.0][(r.next_u32() % 3) as usize];
                        let ty = (r.next_u32() % 3) as u16;
                        let emits = r.next_u32() % 2 == 0;
                        history_data(
                            c,
                            &mut r,
                            node,
                            FRAMES + 0x200 * idx,
                            len,
                            rate,
                            ty,
                            emits,
                            seed % 4 == 0,
                        );
                        let next = if k + 1 < n_nodes { node + 0x200 } else { 0 };
                        let inst = INST + 0x100 * idx;
                        fill(c, &mut r, inst, 0x80 / 4);
                        c.bus.write32(node + NODE_NEXT, next);
                        c.bus.write32(node + NODE_INSTANCE, inst);
                        c.bus.write32(node + NODE_ACTIVE, 0);
                        if k == 0 {
                            c.bus.write32(av + GROUP_NODE_LIST, node);
                        }
                    }
                    c.bus.write32(av + GROUP_NEXT, head);
                    head = av;
                    let n_coll = r.next_u32() % 5;
                    let n_gr = r.next_u32() % 5;
                    c.bus.write16(av + GROUP_NUM_COLLISIONS, n_coll as u16);
                    c.bus.write16(av + GROUP_NUM_GROUND_COLLISIONS, n_gr as u16);
                    let mut t = 0.0f32;
                    for i in 0..n_coll {
                        t += (r.next_u32() % 8) as f32 * 0.02;
                        c.bus.write32(av + GROUP_COLLISIONS + 8 * i, t.to_bits());
                    }
                    let mut g = 0u32;
                    for i in 0..n_gr {
                        g += r.next_u32() % 3;
                        c.bus.write16(av + GROUP_GROUND + 4 * i, g as u16);
                    }
                }
                c.bus.write32(gp.wrapping_add(GP_AVALANCHE_LIST), head);
                match seed % 3 {
                    0 => {}
                    1 => {
                        for i in 0..(r.next_u32() % 10) {
                            c.bus.write32(
                                AVALANCHE_SLOTS + i * AVALANCHE_SLOT_SIZE,
                                DUMMY + 0x40 * i,
                            );
                        }
                    }
                    _ => {
                        for i in 0..16u32 {
                            if r.next_u32() % 2 == 0 {
                                c.bus.write32(
                                    AVALANCHE_SLOTS + i * AVALANCHE_SLOT_SIZE,
                                    DUMMY + 0x40 * i,
                                );
                            }
                        }
                    }
                }
                let occupied = if seed % 9 == 0 {
                    62
                } else if seed % 5 == 0 {
                    r.next_u32() % 5
                } else {
                    0
                };
                for i in 0..64u32 {
                    let act = ACTIVE_NODES + i * ACTIVE_NODE_SIZE;
                    c.bus.write32(act + ACTIVE_FADE, r.f32(1.0));
                    c.bus
                        .write32(act + ACTIVE_DATA, if i < occupied { DUMMY } else { 0 });
                }
                c.bus
                    .write64(AUDIO_RET, 0x0000_0001_1234_5678 + seed as u64);
                c.bus.write32(gp.wrapping_sub(0x848), WORLD);
                c.bus.write32(WORLD + 0x84, WORLD + 0x100);
                c.bus.write32(WORLD + 0x10c, WORLD + 0x200);
                c.bus.write32(WORLD + 0x2a8, WORLD + 0x300);
                c.bus.write32(WORLD + 0xa08, r.next_u32());
                // The stream and its record.
                c.bus.write32(STREAM, VT);
                c.bus.write16(VT + 0x10, (4 * (r.next_u32() % 4)) as u16);
                c.bus.write32(VT + 0x14, STREAM_READ);
                for i in 0..16u32 {
                    let id = match r.next_u32() % 6 {
                        0 => 0xffff_ffff,
                        1 => 77,
                        _ => IDS[(r.next_u32() % 3) as usize],
                    };
                    c.bus.write32(READ_SRC + 4 * i, id);
                    let time = match r.next_u32() % 4 {
                        0 => 0.0f32,
                        _ => {
                            let frac = [0.0f32, 0.25, 0.75][(r.next_u32() % 3) as usize];
                            ((r.next_u32() % 10) as f32 + frac) / 30.0
                        }
                    };
                    c.bus.write32(READ_SRC + 0x40 + 4 * i, time.to_bits());
                }
                let high = if seed % 4 == 1 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
                c.g[A0][0] = high | STREAM as u64;
            },
            drop_folded,
            &[],
        );
    }

    // Branches reached: a node without data (dead); positions inside the history (copy of the
    // sampled position, matrix and colour; type 2 and non-emitting nodes stay alive; emitting
    // nodes call the spawn with the before-end flag set and clear) and past its end (type 2
    // stays alive, other types are released); rates 0.5/1/2; replay from frame 0, forwards and
    // backwards. Not reached: unwinding callees.
    #[test]
    fn avalanche_update_instance_boundary() {
        const NODE: u32 = F + 0x20000;
        const DATA_REC: u32 = F + 0x21000;
        const FRAMES: u32 = F + 0x22000;
        fakes::boundary_mapped(
            old_update_instance,
            new_update_instance,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_7ca8);
                sample_globals(c);
                let len = 3 + seed % 6;
                let rate = [0.5f32, 1.0, 2.0][(seed / 6 % 3) as usize];
                let ty = [0u16, 1, 2][(seed / 18 % 3) as usize];
                history_data(
                    c,
                    &mut r,
                    DATA_REC,
                    FRAMES,
                    len,
                    rate,
                    ty,
                    (seed / 54) % 2 == 0,
                    seed % 4 == 0,
                );
                fill(c, &mut r, NODE, 0x300 / 4);
                c.bus.write32(NODE, r.next_u32() % (len + 1));
                c.bus.write32(NODE + ACTIVE_UPDATE_EMITTERS, (seed / 5) % 2);
                c.bus
                    .write32(NODE + ACTIVE_DATA, if seed % 7 == 0 { 0 } else { DATA_REC });
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_EMITTER_UPDATE_DT), r.f32(1.0));
                let target = (seed / 2) % (len + 4);
                let frac = [0.0f32, 0.25, 0.75][(seed % 3) as usize];
                let t = (target as f32 + frac) / 30.0 / rate;
                c.f[12] = t.to_bits();
                let high = if seed % 4 == 2 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
                c.g[A0][0] = high | NODE as u64;
            },
            drop_folded,
            &[],
        );
    }
}

//! `flagset_3` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-3`): the flag-manager group vertex computation, update, render,
//! save and remove-flag methods, the manager save, the animation-object base constructor and
//! the group mesh release.
//!
//! `cFlagManager`, its fifteen `0x188`-byte flag groups, the flag-group fields, the stream and
//! mesh-manager vtables, the animation-object object/node/definition layouts and the `gp`
//! constants stay in guest RAM at their real addresses, reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit calls included), so the call logs match the
//! generated twins'.
//!
//! `cFlagManager_GroupComputeVerts` keeps the cloth flag arithmetic on [`FpuF32`] in the old
//! FPU operation order; its phase/amplitude/column-offset arrays are typed Rust values, and it
//! reads the 512-entry wave table at `0x0050_4fb8` and the `gp`-relative `.lit4` constants from
//! guest memory. Loop back edges deliver due events at the generated loop heads.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, volatile FPU register leftovers, and the
//! incidental `v0` of void paths. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_FLAG_MANAGER: u32 = 0x002d_1cb0;
const WORLD_GET_PEAK_NUMBER: u32 = 0x002d_1ba0;
const BX_RAND: u32 = 0x0031_77f0;
const FLAG_MANAGER_GROUP_UPDATE: u32 = 0x0034_b818;
const FLAG_MANAGER_GROUP_RENDER: u32 = 0x0034_b9b0;
const FLAG_MANAGER_GROUP_SAVE: u32 = 0x0034_c2e0;
const FLAG_MANAGER_GROUP_REMOVE_FLAG: u32 = 0x0034_b168;
const MOD_OBJ_CTOR: u32 = 0x0035_5280;
const ANIM_OBJECT_ALLOC_NODE_INFO: u32 = 0x0034_e448;
const INTERSECT_INFO_GET_DURATION: u32 = 0x0035_1508;
const ANIM_OBJECT_V52: u32 = 0x0034_e348;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// The cloth wave table (`0x50_4fb8`, 0x280 entries; index + 0x80 is a quarter turn later).
const WAVE_TABLE: u32 = 0x0050_4fb8;
/// The cloth wave/ripple `gp`-relative constants (`gp - offset`).
const GP_PHASE_SCALE: u32 = 0x2afc; // -2*pi
const GP_WAVE_OMEGA: u32 = 0x2af8; // +2*pi
const GP_WAVE_INDEX: u32 = 0x2af4; // 81.4873
const GP_RIPPLE_PHASE: u32 = 0x2af0; // 0.01
const GP_RIPPLE_OMEGA: u32 = 0x2aec; // +2*pi
const GP_RIPPLE_PHASE_SCALE: u32 = 0x2ae8; // 81.4873

/// Flag-group layout (a `0x188`-byte group inside `cFlagManager`, embedded from `+0x20`).
const GROUP_PINNED: u32 = 0x00;
const GROUP_MIRROR: u32 = 0x01;
const GROUP_EDGE_ONLY: u32 = 0x02;
const GROUP_AMP: u32 = 0x14;
const GROUP_FREQ_0: u32 = 0x24;
const GROUP_FREQ_1: u32 = 0x28;
const GROUP_RIPPLE_FREQ_0: u32 = 0x2c;
const GROUP_RIPPLE_FREQ_1: u32 = 0x30;
const GROUP_SHAPE_CALM: u32 = 0x34;
const GROUP_SHAPE_CALM_1: u32 = 0x38;
const GROUP_SHAPE_CALM_2: u32 = 0x3c;
const GROUP_SHAPE_WIND: u32 = 0x40;
const GROUP_SHAPE_WIND_1: u32 = 0x44;
const GROUP_SHAPE_WIND_2: u32 = 0x48;
const GROUP_WIND_BLEND: u32 = 0x4c;
const GROUP_ACTIVE: u32 = 0x5c;
const GROUP_MESH: u32 = 0x60;
const GROUP_COLUMNS: u32 = 0x64;
const GROUP_ROWS: u32 = 0x68;
const GROUP_COLUMN_SPAN: u32 = 0x6c;
const GROUP_ROW_SPAN: u32 = 0x70;
const GROUP_MEM: u32 = 0x74;
const GROUP_REST_VERTS: u32 = 0x74;
const GROUP_PHASES: u32 = 0x78;
const GROUP_ITEMS: u32 = 0x94;

/// `cFlagManager` layout.
const MANAGER_WIND: u32 = 0x10;
const MANAGER_BASE: u32 = 0x14;
const MANAGER_OFFSET: u32 = 0x18;
const MANAGER_PHASE: u32 = 0x1c;
const MANAGER_GROUPS: u32 = 0x20;
const MANAGER_GROUP_STRIDE: u32 = 0x188;
const MANAGER_MESH_MANAGER_VTABLE: u32 = 0x10d8;
const MANAGER_GLOBAL_GP: u32 = 0x2a90;
const TIMING_GP: u32 = 0x2a74;
const TIMING_RATE: u32 = 0x10;

/// `gp`-relative gust amplitudes.
const GP_AMP_DEFAULT: u32 = 0x2ae4;
const GP_AMP_PEAK2: u32 = 0x2ae0;
const GP_AMP_PEAK3: u32 = 0x2adc;

/// Stream vtable slots `{ i16 delta; i16; u32 fn }`: `Write` at `+8` and `WriteObject` at `+0x28`.
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_WRITE_OBJECT_SLOT: u32 = 0x28;

/// Mesh-manager vtable slot at `+0x268` (`delta`), `+0x26c` (function).
const MESH_FREE_SLOT: u32 = 0x268;

/// Loop heads for back-edge event delivery.
const STYLE_PHASE_LOOP_HEAD: u32 = 0x0034_bd18;
const COLUMN_OFFSETS_LOOP_HEAD: u32 = 0x0034_bd78;
const VERTEX_ROWS_LOOP_HEAD: u32 = 0x0034_bfe8;
const VERTEX_COLUMNS_LOOP_HEAD: u32 = 0x0034_c030;
const UPDATE_GROUPS_LOOP_HEAD: u32 = 0x0034_c7b0;
const RENDER_GROUPS_LOOP_HEAD: u32 = 0x0034_c810;
const SAVE_GROUPS_LOOP_HEAD: u32 = 0x0034_c868;
const REMOVE_FLAG_LOOP_HEAD: u32 = 0x0034_c620;
const GROUP_SAVE_ITEMS_LOOP_HEAD: u32 = 0x0034_c330;

/// Animation-object layout and constants.
const ANIM_MOD_OBJ: u32 = 0x14;
const ANIM_VTABLE_FIELD: u32 = 0x20;
const ANIM_TIME: u32 = 0x00;
const ANIM_END: u32 = 0x04;
const ANIM_WINDOW_START: u32 = 0x08;
const ANIM_WINDOW_END: u32 = 0x0c;
const ANIM_ACTIVE: u32 = 0x10;
const ANIM_SLOTS: u32 = 0x44;
const ANIM_MESHES: u32 = 0x48;
const ANIM_VTABLE: u32 = 0x0049_0cc8;
const ANIM_SLOT_NAME: u64 = 0x0048_e758;
const ANIM_SLOT_FLAGS: u64 = 0x2000_0000;
const MOD_OBJ_NODE: u32 = 0x18;
const NODE_DEFS: u32 = 0x80;
const NODE_FLAGS: u32 = 0x08;
const DEFS_COUNT: u32 = 0x04;
const NEVER_GP: u32 = 0x2aa8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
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

fn copy12(c: &mut Cpu, dst: u32, src: u32) {
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

fn write_vertex(c: &mut Cpu, at: u32, v: [FpuF32; 3]) {
    c.sw(at, v[0].0 as u64);
    c.sw(at.wrapping_add(4), v[1].0 as u64);
    c.sw(at.wrapping_add(8), v[2].0 as u64);
}

/// One column of the cloth flag's offset table: the wave weights, travelling-wave
/// accumulators and wind-blended static shape at `slot_index`.
#[allow(clippy::too_many_arguments)]
fn compute_column_offsets(
    c: &mut Cpu,
    group: u32,
    wind_blend: FpuF32,
    not_animated: bool,
    folded: bool,
    col_float: FpuF32,
    col_index: u32,
    phases: &[FpuF32; 4],
    amps: &[FpuF32; 4],
    f15: &mut FpuF32,
    f16: &mut FpuF32,
    offsets: &mut [[FpuF32; 3]],
) {
    let gp = c.g[GP][0] as u32;
    let half = FpuF32(0x3f00_0000);
    let span = rdf(c, group.wrapping_add(GROUP_COLUMN_SPAN));
    let mut slot_index = col_index;
    let f4 = col_float.div(span);
    let mut f3 = f4;
    if not_animated {
        f3 = FpuF32::ONE;
    } else if folded {
        if half.lt(f3) {
            f3 = FpuF32::ONE - f3;
        }
    } else if c.lb(group.wrapping_add(GROUP_MIRROR)) == 1 {
        let columns = c.lw(group.wrapping_add(GROUP_COLUMNS)) as u32;
        slot_index = columns.wrapping_sub(col_index).wrapping_sub(1);
    }

    // First wave: `f5 = ratio * omega`; the index scale and sin/cos table.
    let omega = rdf(c, gp.wrapping_sub(GP_WAVE_OMEGA));
    let f5 = f4 * omega;
    let phase0 = phases[0];
    let index_scale = rdf(c, gp.wrapping_sub(GP_WAVE_INDEX));
    let amp0 = amps[0];
    let f1 = f5 * rdf(c, group.wrapping_add(GROUP_FREQ_0));
    let f0 = (phase0 + f1) * index_scale;
    let idx1 = (f0.to_i32() as u32) & 0x1ff;
    let sin1 = rdf(c, WAVE_TABLE.wrapping_add(idx1.wrapping_mul(4)));
    let cos1 = rdf(
        c,
        WAVE_TABLE.wrapping_add(idx1.wrapping_add(0x80).wrapping_mul(4)),
    );
    if !folded {
        let t = (amp0 * f3) * cos1;
        *f16 = *f16 + t;
    }
    let base_x = (amp0 * f3) * sin1;

    // Second wave.
    let phase1 = phases[1];
    let amp1 = amps[1];
    let f1 = f5 * rdf(c, group.wrapping_add(GROUP_FREQ_1));
    let f0 = (phase1 + f1) * index_scale;
    let idx2 = (f0.to_i32() as u32) & 0x1ff;
    let sin2 = rdf(c, WAVE_TABLE.wrapping_add(idx2.wrapping_mul(4)));
    let cos2 = rdf(
        c,
        WAVE_TABLE.wrapping_add(idx2.wrapping_add(0x80).wrapping_mul(4)),
    );
    if !folded {
        let t = (amp1 * f3) * cos2;
        *f15 = *f15 + t;
    }
    let second_x = (amp1 * f3) * sin2;

    // Wind-blended static shape terms.
    let one_minus_wind = FpuF32::ONE - wind_blend;
    let static_x_wind = (rdf(c, group.wrapping_add(GROUP_SHAPE_WIND)) * f3) * wind_blend;
    let static_x_calm = (rdf(c, group.wrapping_add(GROUP_SHAPE_CALM)) * f3) * one_minus_wind;
    let static_y_wind = (rdf(c, group.wrapping_add(GROUP_SHAPE_WIND_1)) * f3) * wind_blend;
    let static_y_calm = (rdf(c, group.wrapping_add(GROUP_SHAPE_CALM_1)) * f3) * one_minus_wind;
    let static_z_wind = (rdf(c, group.wrapping_add(GROUP_SHAPE_WIND_2)) * f3) * wind_blend;
    let static_z_calm = (rdf(c, group.wrapping_add(GROUP_SHAPE_CALM_2)) * f3) * one_minus_wind;
    let static_x = static_x_wind + static_x_calm;
    let static_y = static_y_wind + static_y_calm;
    let static_z = static_z_wind + static_z_calm;

    let old_y = *f16;
    let old_z = FpuF32::ZERO;
    let new_x = (base_x + second_x) + static_x;
    let new_y = (old_y + *f15) + static_y;
    let new_z = (old_z + FpuF32::ZERO) + static_z;
    offsets[slot_index as usize] = [new_x, new_y, new_z];
}

/// One grid vertex of the cloth flag. Returns whether the caller advances the output/rest
/// offsets (the edge-only first-row fast path returns without advancing).
#[allow(clippy::too_many_arguments)]
fn grid_vertex(
    c: &mut Cpu,
    group: u32,
    out: u32,
    rest_off: u32,
    slot: [FpuF32; 3],
    not_animated: bool,
    folded: bool,
    f13: FpuF32,
    f18: FpuF32,
    phases: &[FpuF32; 4],
    amps: &[FpuF32; 4],
    ripple_threshold: FpuF32,
    two_pi: FpuF32,
    phase_scale: FpuF32,
) -> bool {
    let half = FpuF32(0x3f00_0000);
    let col_span = rdf(c, group.wrapping_add(GROUP_COLUMN_SPAN));
    let row_span = rdf(c, group.wrapping_add(GROUP_ROW_SPAN));
    let mut f8 = f13.div(col_span);
    let f9 = f18.div(row_span);
    let mut f10 = f8;
    if folded {
        if half.lt(f8) {
            f8 = FpuF32::ONE - f8;
        }
    } else if c.lb(group.wrapping_add(GROUP_MIRROR)) == 1 {
        f8 = FpuF32::ONE - f8;
        f10 = f8;
    } else if not_animated {
        f8 = FpuF32::ONE;
    }
    let edge_only = c.lb(group.wrapping_add(GROUP_EDGE_ONLY)) != 0;
    let rest_base = c.lw(group.wrapping_add(GROUP_REST_VERTS)) as u32;
    if edge_only && f9.eq_s(FpuF32::ZERO) {
        copy12(c, out, rest_off.wrapping_add(rest_base));
        return false;
    }

    let ripple_enabled = FpuF32::ZERO.lt(f10);
    let rest = rest_off.wrapping_add(rest_base);
    let rest_x = rdf(c, rest);
    let rest_y = rdf(c, rest.wrapping_add(4));
    let rest_z = rdf(c, rest.wrapping_add(8));
    let x = rest_x + slot[0];
    let y = rest_y + slot[1];
    let z = rest_z + slot[2];
    write_vertex(c, out, [x, y, z]);

    if ripple_enabled {
        let amp2 = amps[2];
        if ripple_threshold.lt(amp2) {
            let mut f0 = f10 + f9;
            let g2c = rdf(c, group.wrapping_add(GROUP_RIPPLE_FREQ_0));
            let mut f3 = f8 + f9;
            let f2 = g2c * two_pi;
            let mut f5 = rdf(c, out);
            f0 = f0 * half;
            f3 = f3 * half;
            let mut f4 = amp2 * f9;
            f0 = f0 * f2;
            f3 = amp2 * f3;
            let f2x = amp2 * f8;
            let mut f1 = phases[2] + f0;
            f1 = f1 * phase_scale;
            let idx = (f1.to_i32() as u32) & 0x1ff;
            let sin = rdf(c, WAVE_TABLE.wrapping_add(idx.wrapping_mul(4)));
            let cos = rdf(
                c,
                WAVE_TABLE.wrapping_add(idx.wrapping_add(0x80).wrapping_mul(4)),
            );
            f4 = f4 * sin;
            f3 = f3 * cos;
            let f2x = f2x * sin;
            f5 = f5 + f2x;
            let old_y = rdf(c, out.wrapping_add(4));
            let old_z = rdf(c, out.wrapping_add(8));
            let new_y = old_y + f3;
            c.sw(out, f5.0 as u64);
            let new_z = old_z + f4;
            c.sw(out.wrapping_add(4), new_y.0 as u64);
            c.sw(out.wrapping_add(8), new_z.0 as u64);
        }
    }

    if ripple_enabled {
        let amp3 = amps[3];
        if ripple_threshold.lt(amp3) {
            let mut f0 = f10 + f9;
            let g30 = rdf(c, group.wrapping_add(GROUP_RIPPLE_FREQ_1));
            let mut f4 = f8 + f9;
            let f2 = g30 * two_pi;
            let mut f6 = rdf(c, out);
            f0 = f0 * half;
            f4 = f4 * half;
            let mut f3 = FpuF32::ONE - f9;
            f0 = f0 * f2;
            let mut f5 = amp3 * f8;
            f3 = amp3 * f3;
            let f1 = (phases[3] + f0) * phase_scale;
            f4 = amp3 * f4;
            let idx = (f1.to_i32() as u32) & 0x1ff;
            let sin = rdf(c, WAVE_TABLE.wrapping_add(idx.wrapping_mul(4)));
            let cos = rdf(
                c,
                WAVE_TABLE.wrapping_add(idx.wrapping_add(0x80).wrapping_mul(4)),
            );
            f5 = f5 * sin;
            f4 = f4 * cos;
            f3 = f3 * sin;
            f6 = f6 + f5;
            c.sw(out, f6.0 as u64);
            let old_y = rdf(c, out.wrapping_add(4));
            let old_z = rdf(c, out.wrapping_add(8));
            let new_y = old_y + f4;
            c.sw(out.wrapping_add(4), new_y.0 as u64);
            let new_z = old_z + f3;
            c.sw(out.wrapping_add(8), new_z.0 as u64);
        }
    }
    true
}

// --- cFlagManager_GroupComputeVerts (0x0034bca0). -----------------------------------------------

/// `void cFlagManager_GroupComputeVerts(cFlagGroup* group, Vec3* verts)` (0x34bca0): animate a
/// cloth flag. Four phases and amplitudes drive a per-column offset table and a grid of rest
/// vertices plus two travelling ripples whose row weights are folded/mirrored for pinned and
/// edge-only styles.
pub fn group_compute_verts(c: &mut Cpu, group: u32, verts: u32) -> R<()> {
    let pinned = c.lb(group.wrapping_add(GROUP_PINNED)) != 0;
    let folded = pinned && c.lb(group.wrapping_add(GROUP_MIRROR)) != 0;
    let flags16 = c.lhu(group) as u32;
    let not_animated = flags16 == 0;

    let manager_full = call_full(c, WORLD_GET_FLAG_MANAGER, [0; 8])?;
    let manager = manager_full as u32;
    let blend = rdf(c, group.wrapping_add(GROUP_WIND_BLEND));
    let wind = rdf(c, manager.wrapping_add(MANAGER_WIND));
    let wind_blend = blend + wind * (FpuF32::ONE - blend);
    let gp = c.g[GP][0] as u32;
    let phase_scale = rdf(c, gp.wrapping_sub(GP_PHASE_SCALE));

    let mut phases = [FpuF32::ZERO; 4];
    let mut amps = [FpuF32::ZERO; 4];
    for i in 0..4u32 {
        let ph = rdf(c, group.wrapping_add(GROUP_PHASES).wrapping_add(4 * i));
        let am = rdf(c, group.wrapping_add(GROUP_AMP).wrapping_add(4 * i));
        phases[i as usize] = ph * phase_scale;
        amps[i as usize] = am * wind_blend;
        if i < 3 && event_due(c) {
            deliver_event_here(c, STYLE_PHASE_LOOP_HEAD);
        }
    }

    let columns_signed = c.lw(group.wrapping_add(GROUP_COLUMNS)) as i64;
    let mut offsets: Vec<[FpuF32; 3]> = Vec::new();
    let mut f15 = FpuF32::ZERO;
    let mut f16 = FpuF32::ZERO;
    if columns_signed > 0 {
        offsets.resize(columns_signed as usize, [FpuF32::ZERO; 3]);
        let mut col_index: u32 = 0;
        let mut col_float = FpuF32::ZERO;
        loop {
            compute_column_offsets(
                c,
                group,
                wind_blend,
                not_animated,
                folded,
                col_float,
                col_index,
                &phases,
                &amps,
                &mut f15,
                &mut f16,
                &mut offsets,
            );
            col_index = col_index.wrapping_add(1);
            col_float = col_float + FpuF32::ONE;
            let columns_now = c.lw(group.wrapping_add(GROUP_COLUMNS)) as i64;
            if !((col_index as i32 as i64) < columns_now) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, COLUMN_OFFSETS_LOOP_HEAD);
            }
        }
    }

    let mut rows_now = c.lw(group.wrapping_add(GROUP_ROWS)) as i64;
    let mut t2: i32 = 0;
    let mut t1: i32 = 0;
    let mut row_seen: i32 = 0;
    let mut row_float = FpuF32::ZERO;
    if rows_now > 0 {
        loop {
            let columns_now = c.lw(group.wrapping_add(GROUP_COLUMNS)) as i64;
            let t3 = row_seen.wrapping_add(1);
            let mut col_float = FpuF32::ZERO;
            let mut a3: i32 = 0;
            if columns_now > 0 {
                let mut rest_off: i32 = t2.wrapping_mul(12);
                let gp_now = c.g[GP][0] as u32;
                let ripple_threshold = rdf(c, gp_now.wrapping_sub(GP_RIPPLE_PHASE));
                let two_pi = rdf(c, gp_now.wrapping_sub(GP_RIPPLE_OMEGA));
                let phase_scale_now = rdf(c, gp_now.wrapping_sub(GP_RIPPLE_PHASE_SCALE));
                let mut out: i32 = (verts.wrapping_add(t1 as u32)) as i32;
                let mut slot_index: usize = 0;
                loop {
                    let slot = offsets[slot_index];
                    let advanced = grid_vertex(
                        c,
                        group,
                        out as u32,
                        rest_off as u32,
                        slot,
                        not_animated,
                        folded,
                        col_float,
                        row_float,
                        &phases,
                        &amps,
                        ripple_threshold,
                        two_pi,
                        phase_scale_now,
                    );
                    if advanced {
                        out = out.wrapping_add(0xc);
                        rest_off = rest_off.wrapping_add(0xc);
                        t1 = t1.wrapping_add(0xc);
                        t2 = t2.wrapping_add(1);
                    }
                    let columns_after = c.lw(group.wrapping_add(GROUP_COLUMNS)) as i64;
                    a3 = a3.wrapping_add(1);
                    slot_index += 1;
                    col_float = col_float + FpuF32::ONE;
                    if !((a3 as i64) < columns_after) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, VERTEX_COLUMNS_LOOP_HEAD);
                    }
                }
            }
            row_seen = t3;
            rows_now = c.lw(group.wrapping_add(GROUP_ROWS)) as i64;
            let more = (row_seen as i64) < rows_now;
            row_float = row_float + FpuF32::ONE;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, VERTEX_ROWS_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- cFlagManager_Update (0x0034c668). ----------------------------------------------------------

/// `void cFlagManager_Update(cFlagManager* self)` (0x34c668): advance the shared wind gust and
/// update each active flag group.
pub fn cflag_manager_update(c: &mut Cpu, this: u32) -> R<()> {
    let peak = call_full(c, WORLD_GET_PEAK_NUMBER, [0; 8])?;
    let gp = c.g[GP][0] as u32;
    let mut amp = rdf(c, gp.wrapping_sub(GP_AMP_DEFAULT));
    if peak == 2 {
        amp = rdf(c, gp.wrapping_sub(GP_AMP_PEAK2));
    } else if !((peak as i64) < 3) && peak == 3 {
        amp = rdf(c, gp.wrapping_sub(GP_AMP_PEAK3));
    }

    let timing = c.lw(gp.wrapping_add(TIMING_GP)) as u32;
    let rate_bits = c.lw(timing.wrapping_add(TIMING_RATE)) as u32;
    let rate = FpuF32::from_i32(rate_bits as i32);
    let phase = rdf(c, this.wrapping_add(MANAGER_PHASE));
    let inv_rate = FpuF32::ONE.div(rate);
    let t = phase + inv_rate;
    let wrapped = FpuF32::ONE.le(t);
    wrf(c, this.wrapping_add(MANAGER_PHASE), t);
    let offset;
    if wrapped {
        let phase_wrap = t - FpuF32::ONE;
        let base = rdf(c, this.wrapping_add(MANAGER_BASE));
        let old_offset = rdf(c, this.wrapping_add(MANAGER_OFFSET));
        let neg_amp = -amp;
        let base_plus_offset = base + old_offset;
        wrf(c, this.wrapping_add(MANAGER_PHASE), phase_wrap);
        wrf(c, this.wrapping_add(MANAGER_BASE), base_plus_offset);
        let raw = call_full(c, BX_RAND, [0; 8])?;
        let rand_float = FpuF32((raw as u32 & 0x7f_ffff) | 0x3f80_0000);
        let two_amp = amp - neg_amp;
        let delta = rand_float - FpuF32::ONE;
        let scaled = two_amp * delta;
        let new_offset = neg_amp + scaled;
        let base_again = rdf(c, this.wrapping_add(MANAGER_BASE));
        let sum = base_again + new_offset;
        let below = sum.lt(FpuF32::ZERO);
        wrf(c, this.wrapping_add(MANAGER_OFFSET), new_offset);
        if below {
            let neg_base = -base_again;
            wrf(c, this.wrapping_add(MANAGER_OFFSET), neg_base);
        }
        let base_final = rdf(c, this.wrapping_add(MANAGER_BASE));
        let off_final = rdf(c, this.wrapping_add(MANAGER_OFFSET));
        let total = base_final + off_final;
        if FpuF32::ONE.lt(total) {
            let clamped = FpuF32::ONE - base_final;
            wrf(c, this.wrapping_add(MANAGER_OFFSET), clamped);
            offset = clamped;
        } else {
            offset = off_final;
        }
    } else {
        offset = rdf(c, this.wrapping_add(MANAGER_OFFSET));
    }

    let phase_now = rdf(c, this.wrapping_add(MANAGER_PHASE));
    let base_now = rdf(c, this.wrapping_add(MANAGER_BASE));
    let wind = base_now + offset * phase_now;
    wrf(c, this.wrapping_add(MANAGER_WIND), wind);

    let mut group = sx(this.wrapping_add(MANAGER_GROUPS)) as u64;
    let mut remaining: i32 = 0xe;
    loop {
        if c.lw((group as u32).wrapping_add(GROUP_ACTIVE)) != 0 {
            call_full(c, FLAG_MANAGER_GROUP_UPDATE, [group, 0, 0, 0, 0, 0, 0, 0])?;
        }
        remaining -= 1;
        let more = remaining >= 0;
        group = sx((group as u32).wrapping_add(MANAGER_GROUP_STRIDE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, UPDATE_GROUPS_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- cFlagManager_Render (0x0034c7f8). ----------------------------------------------------------

/// `void cFlagManager_Render(cFlagManager* self)` (0x34c7f8): render each of the fifteen flag
/// groups that has models (`group + 0x5c` non-zero).
pub fn flag_manager_render(c: &mut Cpu, this: u32) -> R<()> {
    let mut group = sx(this.wrapping_add(MANAGER_GROUPS)) as u64;
    let mut remaining: i32 = 0xe;
    loop {
        if c.lw((group as u32).wrapping_add(GROUP_ACTIVE)) != 0 {
            call_full(c, FLAG_MANAGER_GROUP_RENDER, [group, 0, 0, 0, 0, 0, 0, 0])?;
        }
        remaining -= 1;
        let more = remaining >= 0;
        group = sx((group as u32).wrapping_add(MANAGER_GROUP_STRIDE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, RENDER_GROUPS_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- cFlagManager_GroupSave (0x0034c2e0). -------------------------------------------------------

/// `void cFlagManager_GroupSave(cFlagGroup* group, Stream* stream)` (0x34c2e0): write the
/// group's 0x60-byte header through the stream's `Write` slot, then each item through
/// `WriteObject`.
pub fn cflag_manager_group_save(c: &mut Cpu, group_full: u64, stream: u32) -> R<()> {
    let group = group_full as u32;
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(STREAM_WRITE_SLOT + 4)) as u32;
    let a0 = sx(stream.wrapping_add(delta));
    call_full(c, target, [a0 as u64, group_full, 0x60, 0, 0, 0, 0, 0])?;

    let count = c.lw(group.wrapping_add(GROUP_ACTIVE)) as i64;
    let mut items = sx(group.wrapping_add(GROUP_ITEMS)) as u64;
    if count > 0 {
        let mut vt = c.lw(stream) as u32;
        let mut done: i32 = 0;
        loop {
            done = done.wrapping_add(1);
            let item = c.lw(items as u32);
            items = sx((items as u32).wrapping_add(4)) as u64;
            let delta = c.lh(vt.wrapping_add(STREAM_WRITE_OBJECT_SLOT)) as u32;
            let target = c.lw(vt.wrapping_add(STREAM_WRITE_OBJECT_SLOT + 4)) as u32;
            let a0 = sx(stream.wrapping_add(delta));
            call_full(c, target, [a0 as u64, item, 0, 0, 0, 0, 0, 0])?;
            let count_now = c.lw(group.wrapping_add(GROUP_ACTIVE)) as i64;
            let more = (sx(done as u32) as i64) < count_now;
            if !more {
                break;
            }
            vt = c.lw(stream) as u32;
            if event_due(c) {
                deliver_event_here(c, GROUP_SAVE_ITEMS_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- cFlagManager_RemoveFlag (0x0034c600). ------------------------------------------------------

/// `void cFlagManager_RemoveFlag(cFlagManager* self, Flag* flag)` (0x34c600): offer the flag
/// to each used group in turn until one removes it.
pub fn c_flag_manager_remove_flag(c: &mut Cpu, this: u32, flag_full: u64) -> R<()> {
    let mut group = sx(this.wrapping_add(MANAGER_GROUPS)) as u64;
    let mut done: i32 = 0;
    loop {
        if c.lw((group as u32).wrapping_add(GROUP_ACTIVE)) != 0 {
            let removed = call_full(
                c,
                FLAG_MANAGER_GROUP_REMOVE_FLAG,
                [group, flag_full, 0, 0, 0, 0, 0, 0],
            )?;
            if removed != 0 {
                break;
            }
        }
        done = done.wrapping_add(1);
        let more = (sx(done as u32) as i64) < 15;
        group = sx((group as u32).wrapping_add(MANAGER_GROUP_STRIDE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, REMOVE_FLAG_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- cFlagManager_Save (0x0034c848). ------------------------------------------------------------

/// `void cFlagManager_Save(cFlagManager* self, Stream* stream)` (0x34c848): save all fifteen
/// embedded flag groups.
pub fn c_flag_manager_save(c: &mut Cpu, this: u32, stream_full: u64) -> R<()> {
    let mut group = sx(this.wrapping_add(MANAGER_GROUPS)) as u64;
    let mut remaining: i32 = 0xe;
    loop {
        call_full(
            c,
            FLAG_MANAGER_GROUP_SAVE,
            [group, stream_full, 0, 0, 0, 0, 0, 0],
        )?;
        remaining -= 1;
        let more = remaining >= 0;
        group = sx((group as u32).wrapping_add(MANAGER_GROUP_STRIDE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SAVE_GROUPS_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- AnimObject_BaseCtor (0x0034d9b0). -----------------------------------------------------------

/// `AnimObject* AnimObject_BaseCtor(AnimObject* self, int list, int kind, Node* node, int force)`
/// (0x34d9b0): construct the embedded ModObj, install the AnimObject vtable, allocate the
/// node-slot array, build mesh instances, set time/window/active fields, apply the node-flag
/// update on `force` or node flag bit 0, and evaluate the meshes.
pub fn anim_object_base_ctor(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
    force_full: u64,
) -> R<u64> {
    let self_low = self_full as u32;
    let mod_obj = sx(self_low.wrapping_add(ANIM_MOD_OBJ));
    call_full(
        c,
        MOD_OBJ_CTOR,
        [
            mod_obj as u64,
            a1_full,
            a2_full,
            a3_full,
            force_full,
            0,
            0,
            0,
        ],
    )?;
    c.sw(self_low.wrapping_add(ANIM_VTABLE_FIELD), ANIM_VTABLE as u64);
    let node = c.lw((mod_obj as u32).wrapping_add(MOD_OBJ_NODE));
    let defs = c.lw((node as u32).wrapping_add(NODE_DEFS));
    let count = c.lw((defs as u32).wrapping_add(DEFS_COUNT));
    let size = sx((count as u32) << 6);
    let slots = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, ANIM_SLOT_NAME, ANIM_SLOT_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.sw(self_low.wrapping_add(ANIM_SLOTS), slots);
    call_full(
        c,
        ANIM_OBJECT_ALLOC_NODE_INFO,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let mesh = c.lw(self_low.wrapping_add(ANIM_MESHES));
    let mut start = FpuF32::ZERO;
    if mesh != 0 {
        call_full(c, INTERSECT_INFO_GET_DURATION, [mesh, 0, 0, 0, 0, 0, 0, 0])?;
        start = FpuF32(c.f[0]);
    }
    let gp = c.g[GP][0] as u32;
    let never = rdf(c, gp.wrapping_sub(NEVER_GP));
    c.sw(self_low.wrapping_add(ANIM_END), start.0 as u64);
    c.sw(self_low.wrapping_add(ANIM_ACTIVE), 1);
    c.sw(self_low.wrapping_add(ANIM_WINDOW_END), never.0 as u64);
    c.sw(self_low.wrapping_add(ANIM_TIME), start.0 as u64);
    c.sw(self_low.wrapping_add(ANIM_WINDOW_START), never.0 as u64);

    let set_flags = if force_full != 0 {
        true
    } else {
        let m = sx(self_low.wrapping_add(ANIM_MOD_OBJ));
        let n = c.lw((m as u32).wrapping_add(MOD_OBJ_NODE));
        (c.lw((n as u32).wrapping_add(NODE_FLAGS)) & 1) != 0
    };
    if set_flags {
        let m = sx(self_low.wrapping_add(ANIM_MOD_OBJ));
        let n = c.lw((m as u32).wrapping_add(MOD_OBJ_NODE));
        let flags = c.lw((n as u32).wrapping_add(NODE_FLAGS)) as u32;
        let flags = (flags & !2) | 4;
        c.sw((n as u32).wrapping_add(NODE_FLAGS), flags as u64);
    }
    call_full(c, ANIM_OBJECT_V52, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(self_full)
}

// --- cFlagManager_GroupFreeMesh (0x0034b7b8). ---------------------------------------------------

/// `void cFlagManager_GroupFreeMesh(cFlagGroup* self)` (0x34b7b8): release the group's mesh
/// through the manager's mesh-manager slot and free its memory block, clearing both pointers.
pub fn c_flag_manager_group_free_mesh(c: &mut Cpu, this: u32) -> R<()> {
    let mesh = c.lw(this.wrapping_add(GROUP_MESH));
    let manager = c.lw((c.g[GP][0] as u32).wrapping_add(MANAGER_GLOBAL_GP));
    if mesh != 0 {
        let mgr = manager as u32;
        let vt = c.lw(mgr.wrapping_add(MANAGER_MESH_MANAGER_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(MESH_FREE_SLOT)) as u32;
        let target = c.lw(vt.wrapping_add(MESH_FREE_SLOT + 4)) as u32;
        let a0 = sx(mgr.wrapping_add(delta));
        call_full(c, target, [a0 as u64, mesh, manager, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(GROUP_MESH), 0);
    }
    let mem = c.lw(this.wrapping_add(GROUP_MEM));
    if mem != 0 {
        call_full(c, EA_MEM_FREE, [mem, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(GROUP_MEM), 0);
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

fn a_group_compute_verts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = group_compute_verts(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_cflag_manager_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cflag_manager_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_flag_manager_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flag_manager_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_cflag_manager_group_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cflag_manager_group_save(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_c_flag_manager_remove_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_remove_flag(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_flag_manager_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_save(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_object_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_base_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_c_flag_manager_group_free_mesh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_free_mesh(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_bca0,
        a_group_compute_verts,
        "cFlagManager_GroupComputeVerts",
    ),
    (0x0034_c668, a_cflag_manager_update, "cFlagManager_Update"),
    (0x0034_c7f8, a_flag_manager_render, "cFlagManager_Render"),
    (
        0x0034_c2e0,
        a_cflag_manager_group_save,
        "cFlagManager_GroupSave",
    ),
    (
        0x0034_c600,
        a_c_flag_manager_remove_flag,
        "cFlagManager_RemoveFlag",
    ),
    (0x0034_c848, a_c_flag_manager_save, "cFlagManager_Save"),
    (0x0034_d9b0, a_anim_object_base_ctor, "AnimObject_BaseCtor"),
    (
        0x0034_b7b8,
        a_c_flag_manager_group_free_mesh,
        "cFlagManager_GroupFreeMesh",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset_3`).
    const GATE: u32 = DATA + 0x2bb0;
    const MAGIC: u32 = 0x5e22_000c;

    const RESULT: u32 = DATA + 0x50000;
    const CFG: u32 = DATA + 0x50100;
    const JOURNAL: u32 = DATA + 0x50200;

    const CFG_WGFM: u32 = 0x00;
    const CFG_PEAK: u32 = 0x08;
    const CFG_RAND: u32 = 0x10;
    const CFG_FOUND: u32 = 0x18;
    const CFG_NEW_RET: u32 = 0x20;
    const CFG_ALLOC_MESH: u32 = 0x28;
    const CFG_DURATION: u32 = 0x30;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, 0);
        }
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

    fn journal(c: &mut Cpu, off: u32, vals: &[u64]) {
        for (i, &v) in vals.iter().enumerate() {
            c.bus.write64(JOURNAL + off + 8 * i as u32, v);
        }
    }

    fn zero_args(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body;
            }
        };
    }

    gated!(fake_world_get_flag_manager s09 OVERRIDE_002D1CB0 f_002d1cb0__generated |c| {
        let v = c.bus.read64(CFG + CFG_WGFM);
        zero_args(c);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_world_get_peak_number s09 OVERRIDE_002D1BA0 f_002d1ba0__generated |c| {
        let v = c.bus.read64(CFG + CFG_PEAK);
        zero_args(c);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_bx_rand s10 OVERRIDE_003177F0 f_003177f0__generated |c| {
        let v = c.bus.read64(CFG + CFG_RAND);
        zero_args(c);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
        journal(c, 0x40, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let v = c.bus.read64(CFG + CFG_NEW_RET);
        zero_args(c);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
        journal(c, 0x90, &[c.g[A0][0]]);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_group_update s11 OVERRIDE_0034B818 f_0034b818__generated |c| {
        journal(c, 0xa0, &[c.g[A0][0]]);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_group_render s11 OVERRIDE_0034B9B0 f_0034b9b0__generated |c| {
        journal(c, 0xa0, &[c.g[A0][0]]);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_group_remove_flag s11 OVERRIDE_0034B168 f_0034b168__generated |c| {
        let a0 = c.g[A0][0];
        journal(c, 0x00, &[a0, c.g[A1][0]]);
        let found = c.bus.read64(CFG + CFG_FOUND);
        zero_args(c);
        c.g[V0][0] = if found != 0 && a0 == found { 1 } else { 0 };
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_group_save s11 OVERRIDE_0034C2E0 f_0034c2e0__generated |c| {
        journal(c, 0x00, &[c.g[A0][0], c.g[A1][0]]);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_mod_obj_ctor s11 OVERRIDE_00355280 f_00355280__generated |c| {
        journal(c, 0x00, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_alloc_node_info s11 OVERRIDE_0034E448 f_0034e448__generated |c| {
        let self_low = c.g[A0][0] as u32;
        journal(c, 0x80, &[c.g[A0][0]]);
        let mesh = c.bus.read32(CFG + CFG_ALLOC_MESH);
        c.bus.write32(self_low.wrapping_add(ANIM_MESHES), mesh);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_get_duration s11 OVERRIDE_00351508 f_00351508__generated |c| {
        journal(c, 0xb0, &[c.g[A0][0]]);
        let d = c.bus.read32(CFG + CFG_DURATION);
        zero_args(c);
        c.f[0] = d;
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated!(fake_anim_v52 s11 OVERRIDE_0034E348 f_0034e348__generated |c| {
        journal(c, 0xc0, &[c.g[A0][0]]);
        zero_args(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1CB0),
                fake_world_get_flag_manager,
                prev_cell(fake_world_get_flag_manager),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BA0),
                fake_world_get_peak_number,
                prev_cell(fake_world_get_peak_number),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                fake_bx_rand,
                prev_cell(fake_bx_rand),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B818),
                fake_group_update,
                prev_cell(fake_group_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B9B0),
                fake_group_render,
                prev_cell(fake_group_render),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B168),
                fake_group_remove_flag,
                prev_cell(fake_group_remove_flag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C2E0),
                fake_group_save,
                prev_cell(fake_group_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355280),
                fake_mod_obj_ctor,
                prev_cell(fake_mod_obj_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034E448),
                fake_alloc_node_info,
                prev_cell(fake_alloc_node_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351508),
                fake_get_duration,
                prev_cell(fake_get_duration),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034E348),
                fake_anim_v52,
                prev_cell(fake_anim_v52),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x40);
        clear(c, JOURNAL, 0x100);
        // Clear the gate before arming (elf_image in one fixture may zero it).
        c.bus.write32(GATE, 0);
        arm(c);
        r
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

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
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

    // --- cFlagManager_GroupComputeVerts. ------------------------------------------------------
    // Branches: all six (pinned, mirror) styles with edge-only off/on; columns zero/non-zero,
    // rows zero/non-zero; not-animated full weight, folded 0.5 mid-fold below/above 0.5, mirrored
    // slot/weight reverse; edge-only first row early copy (without advance) vs normal rest copy;
    // both ripples enabled with amplitude above/below the 0.01 `.lit4` threshold; wave-table
    // indices and .lit4 constants from the ELF image; signed deltas from the world getter.

    pair_void!(
        old_group_compute_verts,
        new_group_compute_verts,
        ssx3_ee::s11::f_0034bca0__generated,
        a_group_compute_verts
    );

    #[test]
    fn group_compute_verts_boundary() {
        const ENTRY: u32 = 0x0034_bca0;
        fakes::boundary(
            old_group_compute_verts,
            new_group_compute_verts,
            120,
            &|c, seed| {
                elf_image(c);
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..0x280u32 {
                    let v = (i as f32 * std::f32::consts::TAU / 512.0).sin();
                    c.bus.write32(WAVE_TABLE + 4 * i, v.to_bits());
                }
                let g = DATA;
                let style: [(u8, u8); 6] = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)];
                let (pinned, mirror) = style[(seed as usize) % 6];
                c.bus.write8(g + GROUP_PINNED, pinned);
                c.bus.write8(g + GROUP_MIRROR, mirror);
                c.bus.write8(g + GROUP_EDGE_ONLY, ((seed / 6) % 2) as u8);
                for off in (0x14..0x4c).step_by(4) {
                    c.bus.write32(g + off, r.f32(3.0));
                }
                c.bus.write32(g + GROUP_WIND_BLEND, r.f32(1.0));
                let cols = if seed % 41 == 0 {
                    0
                } else {
                    1 + (seed / 12) % 6
                };
                let rows = if seed % 37 == 0 {
                    0
                } else {
                    1 + (seed / 3) % 4
                };
                c.bus.write32(g + GROUP_COLUMNS, cols);
                c.bus.write32(g + GROUP_ROWS, rows);
                c.bus
                    .write32(g + GROUP_COLUMN_SPAN, ((cols.max(2) - 1) as f32).to_bits());
                c.bus
                    .write32(g + GROUP_ROW_SPAN, ((rows.max(2) - 1) as f32).to_bits());
                let rest = DATA + 0x3000;
                c.bus.write32(g + GROUP_REST_VERTS, rest);
                for i in 0..(6 * 4 * 3) {
                    c.bus.write32(rest + 4 * i, r.f32(50.0));
                }
                for off in (0x78..0x88).step_by(4) {
                    c.bus.write32(g + off, r.f32(6.0));
                }
                let verts = DATA + 0x1000;
                fill(c, &mut r, verts, 0x80);
                let mgr = DATA + 0x4000;
                fill(c, &mut r, mgr, 0x20 / 4);
                c.bus.write32(mgr + MANAGER_WIND, r.f32(1.0));
                put64(c, CFG + CFG_WGFM, high_bits(&mut r, seed) | mgr as u64);
                c.g[A0][0] = high_bits(&mut r, seed) | g as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | verts as u64;
            },
        );
    }

    // --- cFlagManager_Update. -----------------------------------------------------------------
    // Branches: peak <2 default, 2 (0.3), 3 (0.45), >3 default, high-half-junk equal to 2/3;
    // gust phase not wrapping and wrapping with BXrand offset clamped below 0, in range and
    // above 1; no active groups, one active group and all active groups.

    pair_void!(
        old_cflag_manager_update,
        new_cflag_manager_update,
        ssx3_ee::s11::f_0034c668__generated,
        a_cflag_manager_update
    );

    #[test]
    fn cflag_manager_update_boundary() {
        const ENTRY: u32 = 0x0034_c668;
        fakes::boundary(
            old_cflag_manager_update,
            new_cflag_manager_update,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let f = |x: f32| x.to_bits();
                for (off, v) in [(0x2ae4u32, 0.15f32), (0x2ae0, 0.3), (0x2adc, 0.45)] {
                    put32(c, GAME_GP.wrapping_sub(off), f(v));
                }
                let timing = DATA + 0x9000;
                put32(c, GAME_GP + TIMING_GP, timing);
                put32(
                    c,
                    timing + TIMING_RATE,
                    [60u32, 30, 1, 2][((seed / 4) % 4) as usize],
                );
                let this = DATA + 0x10000;
                fill(c, &mut r, this, 0x1740 / 4);
                let peak = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => (1u64 << 32) | 2,
                    6 => (1u64 << 32) | 3,
                    _ => full64(&mut r),
                };
                put64(c, CFG + CFG_PEAK, peak);
                put64(c, CFG + CFG_RAND, full64(&mut r));
                put32(
                    c,
                    this + MANAGER_PHASE,
                    f([0.5f32, 0.99, 0.0, 0.7][((seed / 16) % 4) as usize]),
                );
                put32(
                    c,
                    this + MANAGER_BASE,
                    f([0.0f32, 0.5, 1.0, 0.95][((seed / 2) % 4) as usize]),
                );
                put32(c, this + MANAGER_OFFSET, r.f32(0.5));
                put32(c, this + MANAGER_WIND, r.f32(1.0));
                for i in 0..15u32 {
                    put32(
                        c,
                        this + MANAGER_GROUPS + MANAGER_GROUP_STRIDE * i + GROUP_ACTIVE,
                        0,
                    );
                }
                if seed % 3 != 0 {
                    let active = if seed % 11 == 0 {
                        for i in 0..15u32 {
                            put32(
                                c,
                                this + MANAGER_GROUPS + MANAGER_GROUP_STRIDE * i + GROUP_ACTIVE,
                                1 + (r.next_u32() % 4),
                            );
                        }
                        None
                    } else {
                        Some((r.next_u32() % 15) as u32)
                    };
                    if let Some(i) = active {
                        put32(
                            c,
                            this + MANAGER_GROUPS + MANAGER_GROUP_STRIDE * i + GROUP_ACTIVE,
                            1 + (r.next_u32() % 4),
                        );
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cFlagManager_Render. -----------------------------------------------------------------
    // Branches: each of the fifteen groups has models or not; active groups are rendered in
    // order (the first/last and mixed layouts); loop back-edge event heads.

    pair_void!(
        old_flag_manager_render,
        new_flag_manager_render,
        ssx3_ee::s11::f_0034c7f8__generated,
        a_flag_manager_render
    );

    #[test]
    fn flag_manager_render_boundary() {
        const ENTRY: u32 = 0x0034_c7f8;
        fakes::boundary(
            old_flag_manager_render,
            new_flag_manager_render,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x10000;
                fill(c, &mut r, this, 0x1740 / 4);
                for i in 0..15u32 {
                    let models = if seed % 7 == 0 || r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    put32(
                        c,
                        this + MANAGER_GROUPS + MANAGER_GROUP_STRIDE * i + GROUP_ACTIVE,
                        models,
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cFlagManager_GroupSave. --------------------------------------------------------------
    // Branches: item count negative, zero and 1..5; header `Write` slot and per-item
    // `WriteObject` slot with signed deltas; stream vtable reloaded between item calls;
    // whole incoming group pointer forwarded in a1; non-advancing item pointer; events.

    pair_void!(
        old_cflag_manager_group_save,
        new_cflag_manager_group_save,
        ssx3_ee::s11::f_0034c2e0__generated,
        a_cflag_manager_group_save
    );

    #[test]
    fn cflag_manager_group_save_boundary() {
        const ENTRY: u32 = 0x0034_c2e0;
        fakes::boundary(
            old_cflag_manager_group_save,
            new_cflag_manager_group_save,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let group = DATA + 0x10000;
                let stream = DATA + 0x11000;
                let vt = DATA + 0x12000;
                fill(c, &mut r, group, 0x100 / 4);
                fill(c, &mut r, stream, 0x10 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => (-(1 + (r.next_u32() % 4) as i32)) as u32,
                    _ => 1 + r.next_u32() % 5,
                };
                put32(c, group + GROUP_ACTIVE, count);
                for i in 0..6u32 {
                    put32(c, group + GROUP_ITEMS + 4 * i, r.next_u32());
                }
                put32(c, stream, vt);
                put16(c, vt + STREAM_WRITE_SLOT, delta_for(seed, &mut r) as u16);
                put32(c, vt + STREAM_WRITE_SLOT + 4, fakes::FAKE);
                put16(
                    c,
                    vt + STREAM_WRITE_OBJECT_SLOT,
                    delta_for(seed / 3, &mut r) as u16,
                );
                put32(c, vt + STREAM_WRITE_OBJECT_SLOT + 4, fakes::FAKE + 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | group as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cFlagManager_RemoveFlag. --------------------------------------------------------------
    // Branches: fifteen groups; unused groups skip the call; used groups call
    // GroupRemoveFlag (nonzero breaks early, zero continues); flag whole 64-bit forwarded and
    // journaled; all-unused vs found and not-found.

    pair_void!(
        old_c_flag_manager_remove_flag,
        new_c_flag_manager_remove_flag,
        ssx3_ee::s11::f_0034c600__generated,
        a_c_flag_manager_remove_flag
    );

    #[test]
    fn c_flag_manager_remove_flag_boundary() {
        const ENTRY: u32 = 0x0034_c600;
        fakes::boundary(
            old_c_flag_manager_remove_flag,
            new_c_flag_manager_remove_flag,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x10000;
                fill(c, &mut r, this, 0x1740 / 4);
                let flag = DATA + 0x30000;
                let found_idx = if seed % 4 == 0 {
                    None
                } else {
                    Some((r.next_u32() % 15) as u32)
                };
                for i in 0..15u32 {
                    let mut members = if r.next_u32() % 3 == 0 {
                        1 + (r.next_u32() % 4)
                    } else {
                        0
                    };
                    if Some(i) == found_idx && members == 0 {
                        members = 1;
                    }
                    put32(
                        c,
                        this + MANAGER_GROUPS + MANAGER_GROUP_STRIDE * i + GROUP_ACTIVE,
                        members,
                    );
                }
                let found = found_idx
                    .map(|i| {
                        sx(this.wrapping_add(MANAGER_GROUPS + MANAGER_GROUP_STRIDE * i)) as u64
                    })
                    .unwrap_or(0);
                put64(c, CFG + CFG_FOUND, found);
                let flag_full = high_bits(&mut r, seed) | flag as u64;
                c.g[A0][0] = high_bits(&mut r, seed / 2) | this as u64;
                c.g[A1][0] = flag_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cFlagManager_Save. --------------------------------------------------------------------
    // Branches: all fifteen groups are saved in order; whole incoming stream pointer forwarded
    // in a1; group pointer advances by 0x188; loop back-edge events.

    pair_void!(
        old_c_flag_manager_save,
        new_c_flag_manager_save,
        ssx3_ee::s11::f_0034c848__generated,
        a_c_flag_manager_save
    );

    #[test]
    fn c_flag_manager_save_boundary() {
        const ENTRY: u32 = 0x0034_c848;
        fakes::boundary(
            old_c_flag_manager_save,
            new_c_flag_manager_save,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x10000;
                let stream = DATA + 0x30000;
                fill(c, &mut r, this, 0x1740 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- AnimObject_BaseCtor. ------------------------------------------------------------------
    // Branches: definition count 0..4; first mesh absent (start 0) and present (f0 from
    // GetDuration); force zero/nonzero (including high-half-only nonzero); node flag bit 0
    // clear/set choosing the node flags update; whole forwarded a1..a3 and ModObj pointer;
    // whole returned self (with high-half bits); f12/f13 untouched.

    pair_u64!(
        old_anim_object_base_ctor,
        new_anim_object_base_ctor,
        ssx3_ee::s11::f_0034d9b0__generated,
        a_anim_object_base_ctor
    );

    #[test]
    fn anim_object_base_ctor_boundary() {
        const ENTRY: u32 = 0x0034_d9b0;
        fakes::boundary(
            old_anim_object_base_ctor,
            new_anim_object_base_ctor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, GAME_GP.wrapping_sub(NEVER_GP), 0x5015_02f9);
                let self_low = DATA + 0x20000;
                let node = DATA + 0x20400;
                let defs = DATA + 0x20800;
                let mesh = DATA + 0x21000;
                fill(c, &mut r, self_low, 0x100 / 4);
                fill(c, &mut r, node, 0x100 / 4);
                fill(c, &mut r, defs, 0x20 / 4);
                let flags = r.next_u32();
                let flags = (flags & !1) | if seed % 8 == 0 { 1 } else { 0 };
                put32(c, node + NODE_FLAGS, flags);
                put32(c, node + NODE_DEFS, defs);
                put32(c, self_low + ANIM_MOD_OBJ + MOD_OBJ_NODE, node);
                put32(c, defs + DEFS_COUNT, seed % 5);
                put64(
                    c,
                    CFG + CFG_NEW_RET,
                    match seed % 4 {
                        0 => 0,
                        1 => 0x0000_0001_9000_1234,
                        2 => 0xffff_ffff_8000_5678,
                        _ => full64(&mut r),
                    },
                );
                put32(
                    c,
                    CFG + CFG_ALLOC_MESH,
                    if seed % 3 == 0 { 0 } else { mesh },
                );
                put32(c, CFG + CFG_DURATION, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | self_low as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
            },
        );
    }

    // --- cFlagManager_GroupFreeMesh. -----------------------------------------------------------
    // Branches: mesh handle present (mesh-manager vtable slot with signed delta, then pointer
    // cleared) or absent; memory block present (EA_MemFree, then pointer cleared) or absent;
    // the virtual target is the miss-fake address.

    pair_void!(
        old_c_flag_manager_group_free_mesh,
        new_c_flag_manager_group_free_mesh,
        ssx3_ee::s11::f_0034b7b8__generated,
        a_c_flag_manager_group_free_mesh
    );

    #[test]
    fn c_flag_manager_group_free_mesh_boundary() {
        const ENTRY: u32 = 0x0034_b7b8;
        fakes::boundary(
            old_c_flag_manager_group_free_mesh,
            new_c_flag_manager_group_free_mesh,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x10000;
                let mgr = DATA + 0x11000;
                let mesh = DATA + 0x12000;
                let mem = DATA + 0x13000;
                let vt = DATA + 0x14000;
                c.g[GP][0] = GAME_GP as u64;
                put32(c, GAME_GP + MANAGER_GLOBAL_GP, mgr);
                let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                put16(c, vt + MESH_FREE_SLOT, delta);
                put32(c, vt + MESH_FREE_SLOT + 4, fakes::FAKE);
                put32(c, mgr + MANAGER_MESH_MANAGER_VTABLE, vt);
                let has_mesh = seed % 2 == 0;
                put32(c, this + GROUP_MESH, if has_mesh { mesh } else { 0 });
                let has_mem = seed % 4 >= 2;
                put32(c, this + GROUP_MEM, if has_mem { mem } else { 0 });
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}

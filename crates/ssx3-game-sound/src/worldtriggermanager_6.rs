//! `worldtriggermanager_6` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-6`): the
//! cWorldSound emitter-grid insertion and bounding-box functions, the trigger-manager
//! create/load/name/reset/destructor/stop/unload queries, the emitter relocation pass and the
//! advanced-trigger stub.
//!
//! The trigger manager (`0x344` bytes), its 40 `0x70`-byte instances, the trigger file/table,
//! world sound file records, volume records, Nash octree roots and instance transforms stay in
//! guest RAM at their game addresses and layouts through the named offsets below. Every other
//! function stays a call by address (`call_words64`) so the call logs match the generated
//! bodies, including the same-unit calls until their old bodies are deleted.
//!
//! **Native since n45.** `cWorldSound_ComputeRegionBounds` (`0x002b6cf8`) merges the volume
//! boxes through the owned-result core `calc_audio_volume_box_value`; its own core
//! `region_bounds_value` returns the corners as Rust values (the adapter stores them into the
//! caller's vectors), so no stack `recMin`/`recMax` is lent to `CalcAudioVolumeBox` any more.
//!
//! `cWorldSound_InsertEmitter` (`0x002b7318`) is native too: the region corners are the Rust
//! value of `region_bounds_value`, the cell key is the owned result of
//! `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value` (the core of
//! `SpatialKey_FromAABB`, which stays installed in its own unit), and only the key lent to the
//! register-level `nash_Octant_addnode` is a one-call `with_stack` cell this body fills.
//! `WorldTriggerManager_IsType3` (`0x002b6918`) reads the bank word of
//! `worldtriggermanager::trigger_to_patch_value`'s `TriggerPatch`, no stack out-record.
//!
//! Floats: `cWorldSound_CalcAudioVolumeBox` and `cWorldSound_ComputeRegionBounds` use
//! `FpuF32` in the exact PS2 operation order for every multiply/add/sub/sqrt/div and the total
//! order `lt` for the min/max comparisons; the initial corners are read from the GP-relative
//! constants at `gp-0x4544`/`gp-0x4540` as the old body does. `cWorldSound_InsertEmitter` hands the
//! corners' bits on to the key core. Not reproduced on purpose: cycle charges, guest stack frames
//! and register saves (apart from the one-call key cell above), stale argument registers for
//! callees that ignore them, and loop event deliveries beyond the old `event_due` checks. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use crate::sound_state::WorldTriggerInstance;
use crate::worldtriggermanager::trigger_to_patch_value;
use ssx3_ee_rt::Cpu;

type Wtm = crate::sound_state::WorldTriggerManager;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_TRIGGER_MANAGER_CTOR: u32 = 0x002b_58d0;
const WORLD_TRIGGER_MANAGER_STOP_ALL: u32 = 0x002b_5e68;
const WORLD_TRIGGER_MANAGER_RESET_PLAYED: u32 = 0x002b_6900;
const WORLD_TRIGGER_MANAGER_GET_SPECIAL_TRIGGER_NAME: u32 = 0x002b_6628;
const WORLD_TRIGGER_INSTANCE_DTOR: u32 = 0x002b_4be0;
const WORLD_TRIGGER_INSTANCE_STOP: u32 = 0x002b_5758;
const WORLD_SOUND_INSERT_EMITTERS: u32 = 0x002b_6c90;
const AUDIO_GET_GAME: u32 = 0x0028_b1c8;
const NASH_OCTANT_ADDNODE: u32 = 0x0032_8c20;
const CMEM_ALLOC: u32 = 0x0031_7d70;
const BXFILE_EXISTS: u32 = 0x0031_7f38;
const FILE_LOADPACK: u32 = 0x003e_22f0;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const STRCPY: u32 = 0x0041_66f4;
const MEM_FREE: u32 = 0x0025_23a8;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cWorldTriggerManager` (`0x344` bytes) fields used here.
#[cfg(test)]
const WTM_INSTANCES: u32 = 0x000;
#[cfg(test)]
const WTM_TRIGGER_INFO_FILE: u32 = 0x338;
#[cfg(test)]
const WTM_TRIGGER_TABLE: u32 = 0x33c;
#[cfg(test)]
const WTM_NUM_TRIGGERS: u32 = 0x340;
/// `tTriggerTypePointer` (`8` bytes): type and data pointer.
const TTP_DATA: u32 = 0x4;
/// `cWorldTriggerInstance` (`0x70` bytes): in-use word and audio trigger number.
#[cfg(test)]
const WTI_AUDIO_TRIGGER: u32 = 0xc;
const WTI_SIZE: u32 = 0x70;
const WTI_ARRAY_COOKIE_COUNT: u32 = 0x10;

/// GP-relative globals: the trigger manager, `str_p5H`, the world instance pointer and the
/// initial bounding-box corners.
const GP_WORLD_TRIGGER_MANAGER: u32 = 0x21e4;
const GP_STR_P5H: u32 = 0x768;
const GP_WORLD: u32 = 0x16c8;
const GP_BOX_INIT_LO: u32 = 0x4544;
const GP_BOX_INIT_HI: u32 = 0x4540;

/// `tAudioData` (`8` bytes) and the volume records that follow its collision-trigger words.
const AUDIO_DATA_COLLISIONS: u32 = 0x0;
const AUDIO_DATA_VOLUMES: u32 = 0x4;
const AUDIO_DATA_RECORDS: u32 = 0x8;
const VOL_POS: u32 = 0x8;
const VOL_RADIUS0: u32 = 0x14;
const VOL_RADIUS1: u32 = 0x18;
const VOL_RADIUS2: u32 = 0x1c;
const VOL_DIR0: u32 = 0x20;
const VOL_DIR1: u32 = 0x24;
const VOL_DIR2: u32 = 0x28;
const VOL_SIZE_SPHERE: u32 = 0x1c;
const VOL_SIZE_ELLIPSE: u32 = 0x30;
const VOL_SIZE_CONE: u32 = 0x30;
const VOL_SIZE_AMBIENT: u32 = 0x18;
const VOL_TYPE_SPHERE: i64 = 0;
const VOL_TYPE_ELLIPSE: i64 = 1;
const VOL_TYPE_CONE: i64 = 2;
const VOL_TYPE_AMBIENT: i64 = 3;

/// `tInstanceAudio` (`0x18` bytes) and the instance-record fields it points at.
const IA_INSTANCE: u32 = 0xc;
const IA_AUDIO_DATA: u32 = 0x10;
const IA_SIZE: u32 = 0x18;
const INSTANCE_AUDIO_LINK: u32 = 0x8c;
const INSTANCE_TRANSFORM: u32 = 0x40;

/// `cWorldSound` cGame field holding the Nash root.
#[cfg(test)]
const GAME_NASH: u32 = 0x20;

/// Tag strings passed to the memory allocators.
const TAG_WORLD_TRIGGER_MANAGER: u32 = 0x0048_3588;
const TAG_TRIGGER_INFO_INSTANCES: u32 = 0x0048_35c0;
const WORLD_TRIGGER_MANAGER_SIZE: u32 = 0x344;

/// The volume-box math constants read from the GP-relative `.sdata` words.
const ELLIPSE_ONE: FpuF32 = FpuF32::ONE;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp_at(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

fn read_f(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn write_f(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// Call a guest function by address with all eight argument lanes (a0..a3, t0..t3) supplied as
/// whole 64-bit register values; returns the full `v0`.
fn call_words64(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    const R8: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, v) in a.into_iter().enumerate() {
        c.g[R8[i]][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

// --- cWorldSound bounding boxes. ---------------------------------------------------------------

/// `void cWorldSound::CalcAudioVolumeBox(tAudioVolume* pAVol, t3Vector& t3min,
/// t3Vector& t3max)` (0x002b6f40): the local box of one volume record. Spheres, cones and
/// ambient volumes use centre +- radius; the ellipse builds the orthonormal axis/side/up basis
/// and extends the centre by the three half-extents along it. The operations and guest
/// load/store order follow the generated body (aliasing between the volume and its outputs is
/// observable).
pub fn cworld_sound_calc_audio_volume_box(c: &mut Cpu, vol: u32, out_min: u32, out_max: u32) {
    let typ = c.lw(vol) as i64;
    if typ == VOL_TYPE_ELLIPSE {
        let axis_x = read_f(c, vol.wrapping_add(VOL_DIR0));
        let axis_y = read_f(c, vol.wrapping_add(VOL_DIR1));
        let axis_z = read_f(c, vol.wrapping_add(VOL_DIR2));
        let axis = [axis_x, axis_y, axis_z];
        // sideDir = Cross((0, 0, 1), axisDir), in the old body's operation order.
        let zx = FpuF32::ZERO;
        let zy = FpuF32::ZERO;
        let zz = ELLIPSE_ONE;
        let p_zz_ay = zz * axis[1];
        let p_zy_az = zy * axis[2];
        let p_zx_ay = zx * axis[1];
        let p_zy_ax = zy * axis[0];
        let p_zx_az = zx * axis[2];
        let p_zz_ax = zz * axis[0];
        let side_x = p_zy_az - p_zz_ay;
        let side_z = p_zx_ay - p_zy_ax;
        let side_y = p_zz_ax - p_zx_az;
        // sideDir *= 1 / sqrt(dot(sideDir, sideDir))
        let len2 = ((side_x * side_x) + (side_y * side_y)) + (side_z * side_z);
        let inv = ELLIPSE_ONE.div(len2.sqrt());
        let norm_z = side_z * inv;
        let norm_x = side_x * inv;
        let norm_y = side_y * inv;
        let side = [norm_x, norm_y, norm_z];
        // upDir = Cross(axisDir, sideDir)
        let p1 = axis[2] * side[1];
        let p2 = axis[1] * side[2];
        let p3 = axis[0] * side[1];
        let p4 = axis[1] * side[0];
        let p5 = axis[0] * side[2];
        let p6 = axis[2] * side[0];
        let up_x = p2 - p1;
        let up_z = p3 - p4;
        let up_y = p6 - p5;
        let up = [up_x, up_y, up_z];
        // min = max = volume centre. The min snapshot is read before the min store; the
        // max snapshot is re-read after it (aliasing between pAVol and the outputs).
        let pos_z = read_f(c, vol.wrapping_add(VOL_POS + 8));
        let pos_x = read_f(c, vol.wrapping_add(VOL_POS));
        let pos_y = read_f(c, vol.wrapping_add(VOL_POS + 4));
        write_f(c, out_min, pos_x);
        write_f(c, out_min.wrapping_add(4), pos_y);
        write_f(c, out_min.wrapping_add(8), pos_z);
        let pos_x2 = read_f(c, vol.wrapping_add(VOL_POS));
        let pos_y2 = read_f(c, vol.wrapping_add(VOL_POS + 4));
        let pos_z2 = read_f(c, vol.wrapping_add(VOL_POS + 8));
        write_f(c, out_max, pos_x2);
        write_f(c, out_max.wrapping_add(4), pos_y2);
        write_f(c, out_max.wrapping_add(8), pos_z2);
        // min -= axis * r0 + side * r1 + up * r2 (first reading the radii in the generated
        // body's order r1, r0, r2).
        let r1 = read_f(c, vol.wrapping_add(VOL_RADIUS1));
        let r0 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
        let r2 = read_f(c, vol.wrapping_add(VOL_RADIUS2));
        let sx1 = side[0] * r1;
        let sy1 = side[1] * r1;
        let sz1 = side[2] * r1;
        let az0 = axis[2] * r0;
        let ax0 = axis[0] * r0;
        let ay0 = axis[1] * r0;
        let uz2 = up[2] * r2;
        let ux2 = up[0] * r2;
        let uy2 = up[1] * r2;
        let wx1 = (ax0 + sx1) + ux2;
        let wy1 = (ay0 + sy1) + uy2;
        let wz1 = (az0 + sz1) + uz2;
        let min_y_old = read_f(c, out_min.wrapping_add(4));
        let min_z_old = read_f(c, out_min.wrapping_add(8));
        let min_x_old = read_f(c, out_min);
        let min_z = min_z_old - wz1;
        let min_x = min_x_old - wx1;
        let min_y = min_y_old - wy1;
        write_f(c, out_min.wrapping_add(8), min_z);
        write_f(c, out_min, min_x);
        write_f(c, out_min.wrapping_add(4), min_y);
        // max += axis * r0 + side * r1 + up * r2, re-reading the radii after the min stores.
        let r0b = read_f(c, vol.wrapping_add(VOL_RADIUS0));
        let r1b = read_f(c, vol.wrapping_add(VOL_RADIUS1));
        let r2b = read_f(c, vol.wrapping_add(VOL_RADIUS2));
        let max_y_old = read_f(c, out_max.wrapping_add(4));
        let max_z_old = read_f(c, out_max.wrapping_add(8));
        let max_x_old = read_f(c, out_max);
        let x0b = axis[0] * r0b;
        let y0b = axis[1] * r0b;
        let z0b = axis[2] * r0b;
        let sx1b = side[0] * r1b;
        let sy1b = side[1] * r1b;
        let sz1b = side[2] * r1b;
        let wz2 = (z0b + sz1b) + up[2] * r2b;
        let wx2 = (x0b + sx1b) + up[0] * r2b;
        let wy2 = (y0b + sy1b) + up[1] * r2b;
        let max_z = max_z_old + wz2;
        let max_x = max_x_old + wx2;
        let max_y = max_y_old + wy2;
        write_f(c, out_max.wrapping_add(8), max_z);
        write_f(c, out_max, max_x);
        write_f(c, out_max.wrapping_add(4), max_y);
        return;
    }
    // Sphere, cone and ambient: centre +- radius. Other types leave the outputs untouched.
    if typ != VOL_TYPE_SPHERE && typ != VOL_TYPE_CONE && typ != VOL_TYPE_AMBIENT {
        return;
    }
    // The old body loads the radius into f1 before entering the shared centre +- radius path.
    let radius = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    let mut f0 = read_f(c, vol.wrapping_add(VOL_POS));
    f0 = f0 - radius;
    write_f(c, out_min, f0);
    f0 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    let mut f1 = read_f(c, vol.wrapping_add(VOL_POS + 4));
    f1 = f1 - f0;
    write_f(c, out_min.wrapping_add(4), f1);
    f1 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    f0 = read_f(c, vol.wrapping_add(VOL_POS + 8));
    f0 = f0 - f1;
    write_f(c, out_min.wrapping_add(8), f0);
    f0 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    f1 = read_f(c, vol.wrapping_add(VOL_POS));
    f1 = f1 + f0;
    write_f(c, out_max, f1);
    f1 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    f0 = read_f(c, vol.wrapping_add(VOL_POS + 4));
    f0 = f0 + f1;
    write_f(c, out_max.wrapping_add(4), f0);
    f1 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    f0 = read_f(c, vol.wrapping_add(VOL_POS + 8));
    f0 = f0 + f1;
    write_f(c, out_max.wrapping_add(8), f0);
}

/// The owned-result core of `cWorldSound::CalcAudioVolumeBox`: the local min/max corners of one
/// volume record as Rust values, for typed callers (`region_bounds_value`) whose `recMin` and
/// `recMax` were private stack vectors. The same reads and the same operation order as the
/// pointer form, without its output stores (so without its output/volume aliasing). `None` for
/// an unknown volume type, where the pointer form leaves its outputs untouched.
pub fn calc_audio_volume_box_value(c: &mut Cpu, vol: u32) -> Option<([FpuF32; 3], [FpuF32; 3])> {
    let typ = c.lw(vol) as i64;
    if typ == VOL_TYPE_ELLIPSE {
        let axis = [
            read_f(c, vol.wrapping_add(VOL_DIR0)),
            read_f(c, vol.wrapping_add(VOL_DIR1)),
            read_f(c, vol.wrapping_add(VOL_DIR2)),
        ];
        // sideDir = Cross((0, 0, 1), axisDir), then normalised.
        let zx = FpuF32::ZERO;
        let zy = FpuF32::ZERO;
        let zz = ELLIPSE_ONE;
        let side_x = (zy * axis[2]) - (zz * axis[1]);
        let side_z = (zx * axis[1]) - (zy * axis[0]);
        let side_y = (zz * axis[0]) - (zx * axis[2]);
        let len2 = ((side_x * side_x) + (side_y * side_y)) + (side_z * side_z);
        let inv = ELLIPSE_ONE.div(len2.sqrt());
        let side = [side_x * inv, side_y * inv, side_z * inv];
        // upDir = Cross(axisDir, sideDir)
        let up_x = (axis[1] * side[2]) - (axis[2] * side[1]);
        let up_z = (axis[0] * side[1]) - (axis[1] * side[0]);
        let up_y = (axis[2] * side[0]) - (axis[0] * side[2]);
        let up = [up_x, up_y, up_z];
        let pos = [
            read_f(c, vol.wrapping_add(VOL_POS)),
            read_f(c, vol.wrapping_add(VOL_POS + 4)),
            read_f(c, vol.wrapping_add(VOL_POS + 8)),
        ];
        let r1 = read_f(c, vol.wrapping_add(VOL_RADIUS1));
        let r0 = read_f(c, vol.wrapping_add(VOL_RADIUS0));
        let r2 = read_f(c, vol.wrapping_add(VOL_RADIUS2));
        // axis * r0 + side * r1 + up * r2, per component (the old body computes it twice, for
        // the min and the max, with the same operands).
        let w = [
            ((axis[0] * r0) + (side[0] * r1)) + (up[0] * r2),
            ((axis[1] * r0) + (side[1] * r1)) + (up[1] * r2),
            ((axis[2] * r0) + (side[2] * r1)) + (up[2] * r2),
        ];
        let min = [pos[0] - w[0], pos[1] - w[1], pos[2] - w[2]];
        let max = [pos[0] + w[0], pos[1] + w[1], pos[2] + w[2]];
        return Some((min, max));
    }
    if typ != VOL_TYPE_SPHERE && typ != VOL_TYPE_CONE && typ != VOL_TYPE_AMBIENT {
        return None;
    }
    let radius = read_f(c, vol.wrapping_add(VOL_RADIUS0));
    let pos = [
        read_f(c, vol.wrapping_add(VOL_POS)),
        read_f(c, vol.wrapping_add(VOL_POS + 4)),
        read_f(c, vol.wrapping_add(VOL_POS + 8)),
    ];
    Some((
        [pos[0] - radius, pos[1] - radius, pos[2] - radius],
        [pos[0] + radius, pos[1] + radius, pos[2] + radius],
    ))
}

/// The owned result of `cWorldSound_ComputeRegionBounds`: the world-space corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionBounds {
    pub lo: [FpuF32; 3],
    pub hi: [FpuF32; 3],
}

/// The owned-result core of `cWorldSound::CalcInstAudioBoundingBox` (0x002b6cf8): merge the
/// local boxes of the entry's volume records (stride by type) into the initial corners from the
/// GP constants, then add the instance's world translation to both corners. For a volume of an
/// unknown type `CalcAudioVolumeBox` writes nothing, so the old body merges its stack record
/// again: the box of the volume before it. The core does the same; with no volume before it
/// (stack bytes nobody wrote) it merges nothing.
pub fn region_bounds_value(c: &mut Cpu, entry: u32) -> RegionBounds {
    let data = rd32(c, entry.wrapping_add(IA_AUDIO_DATA));
    let num_coll = rd32(c, data.wrapping_add(AUDIO_DATA_COLLISIONS));
    let mut cursor = sx(data
        .wrapping_add(AUDIO_DATA_RECORDS)
        .wrapping_add(num_coll.wrapping_shl(2))) as u32;
    let num_vol = c.lw(data.wrapping_add(AUDIO_DATA_VOLUMES));
    let init_lo = FpuF32(c.lw(gp_minus(c, GP_BOX_INIT_LO)) as u32);
    let init_hi = FpuF32(c.lw(gp_minus(c, GP_BOX_INIT_HI)) as u32);
    let mut lo = [init_lo; 3];
    let mut hi = [init_hi; 3];
    if (num_vol as i64) > 0 {
        let mut index: i64 = 0;
        let mut last: Option<([FpuF32; 3], [FpuF32; 3])> = None;
        loop {
            if let Some(b) = calc_audio_volume_box_value(c, cursor) {
                last = Some(b);
            }
            if let Some((min, max)) = last {
                for i in 0..3 {
                    if min[i].lt(lo[i]) {
                        lo[i] = min[i];
                    }
                }
                for i in 0..3 {
                    if hi[i].lt(max[i]) {
                        hi[i] = max[i];
                    }
                }
            }
            let typ = c.lw(cursor) as i64;
            cursor = match typ {
                VOL_TYPE_SPHERE => sx(cursor.wrapping_add(VOL_SIZE_SPHERE)) as u32,
                VOL_TYPE_ELLIPSE => sx(cursor.wrapping_add(VOL_SIZE_ELLIPSE)) as u32,
                VOL_TYPE_CONE => sx(cursor.wrapping_add(VOL_SIZE_CONE)) as u32,
                VOL_TYPE_AMBIENT => sx(cursor.wrapping_add(VOL_SIZE_AMBIENT)) as u32,
                _ => cursor,
            };
            let num_now = c.lw(data.wrapping_add(AUDIO_DATA_VOLUMES));
            index = sx((index as u32).wrapping_add(1)) as i64;
            if index >= (num_now as i64) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002b_6db0);
            }
        }
    }
    let obj = rd32(c, entry.wrapping_add(IA_INSTANCE));
    for i in 0..3u32 {
        let t = read_f(c, obj.wrapping_add(INSTANCE_TRANSFORM + 4 * i));
        lo[i as usize] = lo[i as usize] + t;
        hi[i as usize] = hi[i as usize] + t;
    }
    RegionBounds { lo, hi }
}

/// `void cWorldSound::CalcInstAudioBoundingBox(tInstanceAudio* entry, t3Vector* lo,
/// t3Vector* hi)` (0x002b6cf8): `region_bounds_value`, stored into the caller's vectors. The
/// stores come last (the vectors are the caller's own and never alias the entry's records).
pub fn cworld_sound_compute_region_bounds(
    c: &mut Cpu,
    this: u64,
    entry: u32,
    lo: u32,
    hi: u32,
) -> R<()> {
    let _ = this;
    let b = region_bounds_value(c, entry);
    for i in 0..3u32 {
        write_f(c, lo.wrapping_add(4 * i), b.lo[i as usize]);
    }
    for i in 0..3u32 {
        write_f(c, hi.wrapping_add(4 * i), b.hi[i as usize]);
    }
    Ok(())
}

/// `void cWorldSound::AddInstanceToGrid(cWorldSound* self, tInstanceAudio* entry)`
/// (0x002b7318, list name `cWorldSound_InsertEmitter`). The region corners are Rust values
/// (`region_bounds_value`), the cell key of the box is an owned result
/// (`spatial_key_from_aabb_value`, the core of `SpatialKey_FromAABB`), so there is no private
/// stack scratch a register-level callee writes. Only the key lent to the register-level
/// `nash_Octant_addnode` is a one-call `with_stack` copy that this body fills (the accepted
/// bridge).
pub fn c_world_sound_insert_emitter(c: &mut Cpu, this: u64, entry: u64) -> R<()> {
    let _ = this;
    if entry == 0 {
        return Ok(());
    }
    let entry32 = entry as u32;
    if c.lw(entry32.wrapping_add(IA_INSTANCE)) == 0 {
        return Ok(());
    }
    let audio = rd32(c, entry32.wrapping_add(IA_AUDIO_DATA));
    if c.lw(audio.wrapping_add(AUDIO_DATA_VOLUMES)) == 0 {
        return Ok(());
    }
    let bounds = region_bounds_value(c, entry32);
    let game = call_words64(c, AUDIO_GET_GAME, [0; 8])?;
    let nash = sx(c.read_object::<GameModule, _>(game as u32, |g| g.nash)) as u64;
    wr32(c, entry32.wrapping_add(0x8), 5);
    let key = spatial_key_from_aabb_value(c, bounds.lo.map(|v| v.0), bounds.hi.map(|v| v.0))?;
    let nash_low = nash as u32;
    let mut v1 = sx(nash_low.wrapping_add(0x50)) as u64;
    if key.x >= 0 {
        v1 = nash;
    }
    let a0_y = sx((v1 as u32).wrapping_add(0x28)) as u64;
    let a0 = if key.y >= 0 { v1 } else { a0_y };
    let a0_z = sx((a0 as u32).wrapping_add(0x14)) as u64;
    let octant = if key.z >= 0 { a0 } else { a0_z };
    with_stack(c, 0x10, |c, cell| -> R<()> {
        wr32(c, cell, key.level as u32);
        wr32(c, cell.wrapping_add(4), key.x as u32);
        wr32(c, cell.wrapping_add(8), key.y as u32);
        wr32(c, cell.wrapping_add(0xc), key.z as u32);
        call_words64(
            c,
            NASH_OCTANT_ADDNODE,
            [octant, 2, entry, sx(cell) as u64, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- WorldTriggerManager instance/trigger-info management. -------------------------------------

/// `void WORLDTRIGGERMANAGER_Init()` (0x002b4b08): create the global trigger manager when
/// absent (`cMemMan_alloc(0x344, "WorldTriggerManager")` then its constructor); returns the
/// manager pointer in `v0` as the old body leaves it.
pub fn world_trigger_manager_create_instance(c: &mut Cpu) -> R<u64> {
    let existing = c.lw(gp_at(c, GP_WORLD_TRIGGER_MANAGER));
    if existing != 0 {
        return Ok(existing);
    }
    let mem = call_words64(
        c,
        CMEM_ALLOC,
        [
            sx(WORLD_TRIGGER_MANAGER_SIZE) as u64,
            sx(TAG_WORLD_TRIGGER_MANAGER) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let mgr = call_words64(c, WORLD_TRIGGER_MANAGER_CTOR, [mem, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(gp_at(c, GP_WORLD_TRIGGER_MANAGER), mgr);
    Ok(mgr)
}

/// `bool cWorldTriggerManager::LoadTriggerInfo()` (0x002b5a18): load and index the trigger
/// definitions from `str_p5H`; false for a rejected format flag, true for a missing file or a
/// loaded table.
pub fn world_trigger_manager_load_trigger_info(c: &mut Cpu, this: u64) -> R<u32> {
    let mgr = this as u32;
    let path = c.lw(gp_at(c, GP_STR_P5H));
    let exists = call_words64(c, BXFILE_EXISTS, [path, 0, 0, 0, 0, 0, 0, 0])?;
    let path2 = c.lw(gp_at(c, GP_STR_P5H));
    if exists == 0 {
        c.object::<Wtm>(mgr).trigger_table = 0;
        c.object::<Wtm>(mgr).trigger_info_file = 0;
        c.object::<Wtm>(mgr).num_triggers = 0;
        return Ok(1);
    }
    let data = call_words64(c, FILE_LOADPACK, [path2, 0, 0, 0, 0, 0, 0, 0])?;
    let data32 = data as u32;
    c.object::<Wtm>(mgr).trigger_info_file = data32;
    if c.lb(data32) != 0 {
        return Ok(0);
    }
    let count = rd32(c, data32.wrapping_add(0x8));
    let num_triggers = sx(count.wrapping_add(2)) as u32;
    let size_arg = sx(num_triggers.wrapping_shl(3)) as u64;
    c.object::<Wtm>(mgr).num_triggers = num_triggers;
    let table = call_words64(
        c,
        OPERATOR_NEW_NAMED,
        [
            size_arg,
            sx(TAG_TRIGGER_INFO_INSTANCES) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let table32 = table as u32;
    c.object::<Wtm>(mgr).trigger_table = table32;
    let count_now = sx(c.read_object::<Wtm, _>(mgr, |m| m.num_triggers)) as i64;
    let mut cursor = sx(data32.wrapping_add(0xc)) as u32;
    if !(2i64 < count_now) {
        return Ok(1);
    }
    let mut index: i64 = 2;
    loop {
        let entry_off = (index as u32).wrapping_shl(3);
        let table1 = c.read_object::<Wtm, _>(mgr, |m| m.trigger_table);
        let typ_word = c.lw(cursor);
        wr32(c, table1.wrapping_add(entry_off), typ_word as u32);
        let table2 = c.read_object::<Wtm, _>(mgr, |m| m.trigger_table);
        wr32(c, table2.wrapping_add(entry_off).wrapping_add(4), cursor);
        let typ = c.lw(cursor);
        if typ == 1 {
            cursor = sx(cursor.wrapping_add(0x18)) as u32;
        } else if typ == 2 {
            cursor = sx(cursor.wrapping_add(0x38)) as u32;
        } else if typ == 3 {
            cursor = sx(cursor.wrapping_add(0x30)) as u32;
        } else if (typ ^ 4) == 0 {
            cursor = sx(cursor.wrapping_add(0x10)) as u32;
        }
        let count_loop = sx(c.read_object::<Wtm, _>(mgr, |m| m.num_triggers)) as i64;
        index = sx((index as u32).wrapping_add(1)) as i64;
        let more = index < count_loop;
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_5aa8);
            }
        } else {
            return Ok(1);
        }
    }
}

/// `int cWorldTriggerManager::SwapTriggerToString(int idx, char* out)` (0x002b65b0): copy a
/// swap trigger's string with `strcpy`, delegate type-4 entries to the advanced stub, and
/// return 0 for other or out-of-range entries.
pub fn world_trigger_manager_get_trigger_name(
    c: &mut Cpu,
    this: u64,
    idx: u64,
    out: u64,
) -> R<u64> {
    let mgr = this as u32;
    let count = sx(c.read_object::<Wtm, _>(mgr, |m| m.num_triggers)) as i64;
    if !((idx as i64) < count) {
        return Ok(0);
    }
    let table = c.read_object::<Wtm, _>(mgr, |m| m.trigger_table);
    let entry = sx(((idx as u32).wrapping_shl(3)).wrapping_add(table)) as u32;
    let typ = c.lw(entry);
    if typ == 3 {
        let data = rd32(c, entry.wrapping_add(TTP_DATA));
        let src = sx(data.wrapping_add(0x10)) as u64;
        // The one caller passes the 32 name bytes of a trigger instance.
        crate::sound_state::check_name(c, src as u32, 32)?;
        call_words64(c, STRCPY, [out, src, out, typ, 0, 0, 0, 0])?;
        return Ok(1);
    }
    if typ == 4 {
        return call_words64(
            c,
            WORLD_TRIGGER_MANAGER_GET_SPECIAL_TRIGGER_NAME,
            [this, idx, out, typ, 0, 0, 0, 0],
        );
    }
    Ok(0)
}

/// `void cWorldTriggerManager::Reset()` (0x002b68d0): stop all triggers then clear the
/// hit-object state.
pub fn world_trigger_manager_reset(c: &mut Cpu, this: u64) -> R<()> {
    call_words64(
        c,
        WORLD_TRIGGER_MANAGER_STOP_ALL,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_words64(
        c,
        WORLD_TRIGGER_MANAGER_RESET_PLAYED,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void func_002B6B50(cWorldSound* self, char* icePickData)` (0x002b6b50, list name
/// `cWorldSound_RelocateEmitters`): relocate each audio-instance record's data offset and
/// resolve its instance id through the world registry, link each resolved instance back, then
/// create the audio grid for the file.
pub fn c_world_sound_relocate_emitters(c: &mut Cpu, this: u64, blob: u64) -> R<u64> {
    let blob32 = blob as u32;
    if blob == 0 {
        return Ok(0);
    }
    if c.lb(blob32) != 0 {
        return Ok(0);
    }
    let records = sx(blob32.wrapping_add(IA_AUDIO_DATA)) as u64;
    let count = c.lw(blob32.wrapping_add(IA_INSTANCE));
    let call_args = [this, blob, records, count, 0, 0, 0, 0];
    if (count as i64) <= 0 {
        return call_words64(c, WORLD_SOUND_INSERT_EMITTERS, call_args);
    }
    let world = rd32(c, gp_at(c, GP_WORLD));
    let mut remaining = count as u32 as i32;
    let mut rec = records as u32;
    loop {
        let data_off = rd32(c, rec.wrapping_add(IA_AUDIO_DATA));
        let old_id = c.lw(rec.wrapping_add(IA_INSTANCE));
        let new_data = sx(blob32.wrapping_add(data_off)) as u32;
        wr32(c, rec.wrapping_add(IA_AUDIO_DATA), new_data);
        let new_instance = if old_id == u64::MAX {
            0
        } else {
            let registry = rd32(c, world);
            let entry_index = (old_id as u32 & 0xff).wrapping_shl(2);
            let table = rd32(c, registry.wrapping_add(8));
            let entry = rd32(c, sx(entry_index.wrapping_add(table)) as u32);
            if entry == 0 {
                0
            } else {
                let slot = sx((old_id as u32) >> 8) as u32;
                let inner = rd32(c, entry.wrapping_add(0x1c));
                let addr = sx(slot.wrapping_shl(2).wrapping_add(inner)) as u32;
                let word = c.lw(addr);
                let resolved = sx((word as u32) >> 8) as u32;
                if resolved != 0 {
                    sx(resolved.wrapping_shl(2)) as u32
                } else {
                    0
                }
            }
        };
        wr32(c, rec.wrapping_add(IA_INSTANCE), new_instance);
        let linked = rd32(c, rec.wrapping_add(IA_INSTANCE));
        if linked != 0 {
            wr32(c, linked.wrapping_add(INSTANCE_AUDIO_LINK), rec);
        }
        remaining = remaining.wrapping_sub(1);
        let more = remaining != 0;
        rec = sx(rec.wrapping_add(IA_SIZE)) as u32;
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_6b90);
            }
        } else {
            break;
        }
    }
    call_words64(c, WORLD_SOUND_INSERT_EMITTERS, call_args)
}

/// `cWorldTriggerManager::~cWorldTriggerManager()` (0x002b5988): destroy the instance array
/// from the last element down, free the array cookie, then delete the manager when `flags & 1`.
pub fn world_trigger_manager_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let mgr = this as u32;
    let instances = sx(c.read_object::<Wtm, _>(mgr, |m| m.instances));
    if instances != 0 {
        let base = instances as u32;
        let count = rd32(c, base.wrapping_sub(WTI_ARRAY_COOKIE_COUNT));
        let total = sx(count.wrapping_mul(WTI_SIZE).wrapping_add(base)) as u64;
        if instances != total {
            let mut s0 = sx((total as u32).wrapping_sub(WTI_SIZE)) as u64;
            loop {
                let entry = sx(s0 as u32) as u64;
                call_words64(c, WORLD_TRIGGER_INSTANCE_DTOR, [entry, 0, 0, 0, 0, 0, 0, 0])?;
                let base_now = sx(c.read_object::<Wtm, _>(mgr, |m| m.instances));
                let more = base_now != s0;
                s0 = sx((s0 as u32).wrapping_sub(WTI_SIZE)) as u64;
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_59c8);
                    }
                } else {
                    break;
                }
            }
        }
        let base_now = c.read_object::<Wtm, _>(mgr, |m| m.instances);
        call_words64(
            c,
            EA_MEM_FREE,
            [
                sx(base_now.wrapping_sub(WTI_ARRAY_COOKIE_COUNT)) as u64,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    if (flags & 1) != 0 {
        call_words64(c, BUILTIN_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void cWorldTriggerManager::UnloadTriggerInfo()` (0x002b5b40): `MEM_free` the loaded file,
/// clear its pointer, free the trigger table when present, and clear the trigger count.
pub fn world_trigger_manager_free_trigger_info(c: &mut Cpu, this: u64) -> R<()> {
    let mgr = this as u32;
    let file = sx(c.read_object::<Wtm, _>(mgr, |m| m.trigger_info_file));
    if file == 0 {
        return Ok(());
    }
    call_words64(c, MEM_FREE, [file, 0, 0, 0, 0, 0, 0, 0])?;
    let table = sx(c.read_object::<Wtm, _>(mgr, |m| m.trigger_table));
    let empty = table == 0;
    c.object::<Wtm>(mgr).trigger_info_file = 0;
    if !empty {
        call_words64(c, EA_MEM_FREE, [table, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.object::<Wtm>(mgr).num_triggers = 0;
    Ok(())
}

/// `void cWorldTriggerManager::StopTrigger(int id)` (0x002b5ed8, list name
/// `WorldTriggerManager_StopAllWithOwner`): clear and stop each active instance whose
/// audio-trigger word equals the whole 64-bit owner argument.
pub fn world_trigger_manager_stop_all_with_owner(c: &mut Cpu, mgr: u32, owner: u64) -> R<()> {
    let mut offset: u32 = 0;
    let mut remaining: i32 = 0x27;
    loop {
        let base = c.read_object::<Wtm, _>(mgr, |m| m.instances);
        let slot = sx(offset.wrapping_add(base)) as u32;
        let (active, trigger) =
            c.read_object::<WorldTriggerInstance, _>(slot, |i| (i.in_use, i.audio_trigger));
        let skip = active != 1;
        remaining = remaining.wrapping_sub(1);
        if !skip && sx(trigger) == owner {
            c.object::<WorldTriggerInstance>(slot).in_use = 0;
            let base2 = c.read_object::<Wtm, _>(mgr, |m| m.instances);
            let slot2 = sx(offset.wrapping_add(base2)) as u32;
            call_words64(
                c,
                WORLD_TRIGGER_INSTANCE_STOP,
                [sx(slot2) as u64, owner, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let more = (remaining as i64) >= 0;
        offset = sx(offset.wrapping_add(WTI_SIZE)) as u32;
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_5f08);
            }
        } else {
            return Ok(());
        }
    }
}

/// `int cWorldTriggerManager::AdvancedTriggerToString()` (0x002b6628, list name
/// `WorldTriggerManager_GetSpecialTriggerName`): the stub always returns 0.
pub fn world_trigger_manager_get_special_trigger_name() -> u64 {
    0
}

/// `bool cWorldTriggerManager::SwapTrigger(int trigger)` (0x002b6918, list name
/// `WorldTriggerManager_IsType3`): whether the trigger's bank word, as `GetTriggerInfo` resolves
/// it (`check` set, so no special lookup), is 3. The bank is the owned `TriggerPatch` of
/// `trigger_to_patch_value`; a trigger type the lookup leaves unresolved leaves the bank word
/// untouched, and the old body read stale stack there: that is bank 0 here (not 3).
pub fn world_trigger_manager_is_type3(c: &mut Cpu, this: u64, trigger: u64) -> R<u64> {
    let info = trigger_to_patch_value(c, this as u32, trigger, 0, 2)?;
    Ok((info.bank.unwrap_or(0) == 3) as u64)
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

fn a_cworld_sound_calc_audio_volume_box(c: &mut Cpu) {
    cworld_sound_calc_audio_volume_box(c, arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_world_trigger_manager_create_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_create_instance(c);
    done_u64(c, ra, r);
}

fn a_world_trigger_manager_load_trigger_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_load_trigger_info(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_world_trigger_manager_get_trigger_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_get_trigger_name(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_world_trigger_manager_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_world_sound_relocate_emitters(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_world_sound_relocate_emitters(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_trigger_manager_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_world_trigger_manager_free_trigger_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_free_trigger_info(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_world_trigger_manager_stop_all_with_owner(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_stop_all_with_owner(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_world_trigger_manager_get_special_trigger_name(c: &mut Cpu) {
    c.g[V0][0] = world_trigger_manager_get_special_trigger_name();
    ret(c);
}

fn a_c_world_sound_insert_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_world_sound_insert_emitter(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cworld_sound_compute_region_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cworld_sound_compute_region_bounds(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_world_trigger_manager_is_type3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_is_type3(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_6f40,
        a_cworld_sound_calc_audio_volume_box,
        "cWorldSound_CalcAudioVolumeBox",
    ),
    (
        0x002b_6cf8,
        a_cworld_sound_compute_region_bounds,
        "cWorldSound_ComputeRegionBounds",
    ),
    (
        0x002b_4b08,
        a_world_trigger_manager_create_instance,
        "WorldTriggerManager_CreateInstance",
    ),
    (
        0x002b_5a18,
        a_world_trigger_manager_load_trigger_info,
        "WorldTriggerManager_LoadTriggerInfo",
    ),
    (
        0x002b_65b0,
        a_world_trigger_manager_get_trigger_name,
        "WorldTriggerManager_GetTriggerName",
    ),
    (
        0x002b_68d0,
        a_world_trigger_manager_reset,
        "WorldTriggerManager_Reset",
    ),
    (
        0x002b_6b50,
        a_c_world_sound_relocate_emitters,
        "cWorldSound_RelocateEmitters",
    ),
    (
        0x002b_5988,
        a_world_trigger_manager_dtor,
        "WorldTriggerManager_dtor",
    ),
    (
        0x002b_5b40,
        a_world_trigger_manager_free_trigger_info,
        "WorldTriggerManager_FreeTriggerInfo",
    ),
    (
        0x002b_5ed8,
        a_world_trigger_manager_stop_all_with_owner,
        "WorldTriggerManager_StopAllWithOwner",
    ),
    (
        0x002b_6628,
        a_world_trigger_manager_get_special_trigger_name,
        "WorldTriggerManager_GetSpecialTriggerName",
    ),
    (
        0x002b_7318,
        a_c_world_sound_insert_emitter,
        "cWorldSound_InsertEmitter",
    ),
    (
        0x002b_6918,
        a_world_trigger_manager_is_type3,
        "WorldTriggerManager_IsType3",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row
    /// `worldtriggermanager_6`).
    const GATE: u32 = DATA + 0x2630;
    const MAGIC: u32 = 0x5e20_0054;

    // Fixture data stays in DATA+0x10000..DATA+0x40000.
    const FIX: u32 = DATA + 0x1_0000;
    const RES: u32 = FIX;

    // Control words read by the gated fakes.
    const C_GAME: u32 = FIX + 0x120;
    const C_COUNTER: u32 = FIX + 0x124;
    const C_ALLOC: u32 = FIX + 0x160;
    const C_CTOR: u32 = FIX + 0x168;
    const C_EXISTS: u32 = FIX + 0x170;
    const C_FILEPTR: u32 = FIX + 0x174;
    const C_TABLEPTR: u32 = FIX + 0x178;
    const C_SPECIAL: u32 = FIX + 0x180;
    const C_RELOC: u32 = FIX + 0x188;
    const C_BOXES: u32 = FIX + 0x200;

    // cWorldSound_CalcAudioVolumeBox fixture.
    const VOL: u32 = FIX + 0x1000;
    const OUT_MIN: u32 = FIX + 0x1100;
    const OUT_MAX: u32 = FIX + 0x1120;

    // cWorldSound_InsertEmitter fixture.
    const IE_GAME: u32 = FIX + 0x2000;
    const IE_NASH: u32 = FIX + 0x2040;
    const IE_ENTRY: u32 = FIX + 0x2200;
    const IE_AUDIO: u32 = FIX + 0x2300;
    const IE_OBJ: u32 = FIX + 0x2400;
    const GP_KEY_SCALE: u32 = 0x2df8;
    const GP_KEY_MARGIN: u32 = 0x2df4;

    // cWorldSound_ComputeRegionBounds fixture.
    const RB_ENTRY: u32 = FIX + 0x3000;
    const RB_DATA: u32 = FIX + 0x3100;
    const RB_OBJ: u32 = FIX + 0x4000;
    const RB_LO: u32 = FIX + 0x4100;
    const RB_HI: u32 = FIX + 0x4120;

    // WorldTriggerManager_LoadTriggerInfo fixture.
    const LTI_MGR: u32 = FIX + 0x4a00;
    const LTI_FILE: u32 = FIX + 0x5000;
    const LTI_PATH: u32 = FIX + 0x5500;
    const LTI_TABLE: u32 = FIX + 0x6000;

    // WorldTriggerManager_GetTriggerName fixture.
    const GTN_MGR: u32 = FIX + 0x7000;
    const GTN_TABLE: u32 = FIX + 0x7100;
    const GTN_DATA: u32 = FIX + 0x7600;
    const GTN_OUT: u32 = FIX + 0x7700;

    // WorldTriggerManager_Reset fixture.
    const RST_MGR: u32 = FIX + 0x8000;

    // cWorldSound_RelocateEmitters fixture.
    const REL_THIS: u32 = FIX + 0x9000;
    const REL_BLOB: u32 = FIX + 0x9100;
    const REL_ROOT: u32 = FIX + 0x9800;
    const REL_OBJ: u32 = FIX + 0x9900;
    const REL_TABLE: u32 = FIX + 0xa000;
    const REL_ENTRY: u32 = FIX + 0xa100;
    const REL_INNER: u32 = FIX + 0xa200;

    // WorldTriggerManager_dtor fixture.
    const DTOR_MGR: u32 = FIX + 0xb000;
    const DTOR_ARRAY: u32 = FIX + 0xb100;

    // WorldTriggerManager_FreeTriggerInfo fixture.
    const FTI_MGR: u32 = FIX + 0xc000;

    // WorldTriggerManager_StopAllWithOwner fixture.
    const STOP_MGR: u32 = FIX + 0xd000;
    const STOP_ARRAY: u32 = FIX + 0xd100;

    // WorldTriggerManager_IsType3 fixture.
    const IT3_MGR: u32 = FIX + 0xe800;

    fn zero_words(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    fn random_words(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn zero_stack(c: &mut Cpu) {
        for a in (SP - 0x400..SP).step_by(4) {
            c.bus.write32(a, 0);
        }
    }

    fn mach(c: &mut Cpu, seed: u32, salt: u32) -> Rng {
        let r = fakes::machine(c, seed, salt as u64, 0);
        arm(c);
        zero_stack(c);
        r
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        const R8: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, reg) in R8.iter().enumerate() {
            c.g[*reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn set_args64(c: &mut Cpu, a: &[u64]) {
        const R8: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, reg) in R8.iter().enumerate() {
            c.g[*reg][0] = a.get(i).copied().unwrap_or(0);
        }
    }

    fn zero_args(c: &mut Cpu) {
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                let v: u64 = $body;
                $c.g[V0][0] = v;
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    /// The region corners of the old body's call come from the same core the typed
    /// `InsertEmitter` uses (`cworld_sound_compute_region_bounds`, proven against the generated
    /// body by its own boundary test), folded: the typed side computes them in Rust.
    fn fold_region_bounds(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (this, entry, lo, hi) = (arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
        assert!(cworld_sound_compute_region_bounds(c, this, entry, lo, hi).is_ok());
        c.g[V0][0] = 0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }

    fn fake_002b6cf8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002b6cf8),
                ssx3_ee::s08::f_002b6cf8__generated,
            );
        }
        fakes::fold(c, fold_region_bounds);
    }

    gated_fake!(fake_0028b1c8, s07, f_0028b1c8__generated, |c| {
        let v = c.bus.read32(C_GAME);
        zero_args(c);
        sx(v)
    });

    /// `SpatialKey_FromAABB` runs for real, folded: the typed `InsertEmitter` takes the key from
    /// `spatial_key_from_aabb_value` (proven against this body in the intersect crate).
    fn fake_00328f28(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00328f28),
                ssx3_ee::s10::f_00328f28__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s10::f_00328f28__generated);
    }

    gated_fake!(fake_00328c20, s10, f_00328c20__generated, |c| {
        zero_args(c);
        0u64
    });

    /// `CalcAudioVolumeBox` runs for real, folded: the typed `ComputeRegionBounds` computes the
    /// boxes in Rust (`calc_audio_volume_box_value`), so the old body's call is not compared.
    fn fake_002b6f40(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002b6f40),
                ssx3_ee::s08::f_002b6f40__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s08::f_002b6f40__generated);
    }

    gated_fake!(fake_00317d70, s10, f_00317d70__generated, |c| {
        let v = c.bus.read64(C_ALLOC);
        zero_args(c);
        // The full 64-bit answer is passed through by the old body.
        v
    });

    gated_fake!(fake_002b58d0, s08, f_002b58d0__generated, |c| {
        let v = c.bus.read64(C_CTOR);
        zero_args(c);
        v
    });

    gated_fake!(fake_00317f38, s10, f_00317f38__generated, |c| {
        let v = c.bus.read32(C_EXISTS);
        zero_args(c);
        sx(v)
    });

    gated_fake!(fake_003e22f0, s14, f_003e22f0__generated, |c| {
        let v = c.bus.read32(C_FILEPTR);
        zero_args(c);
        sx(v)
    });

    gated_fake!(fake_00317e30, s10, f_00317e30__generated, |c| {
        let v = c.bus.read32(C_TABLEPTR);
        zero_args(c);
        sx(v)
    });

    gated_fake!(fake_004166f4, s15, f_004166f4__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_002b6628, s08, f_002b6628__generated, |c| {
        let v = c.bus.read64(C_SPECIAL);
        zero_args(c);
        v
    });

    gated_fake!(fake_002b5e68, s08, f_002b5e68__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_002b6900, s08, f_002b6900__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_002b6c90, s08, f_002b6c90__generated, |c| {
        let v = c.bus.read64(C_RELOC);
        zero_args(c);
        v
    });

    gated_fake!(fake_002b4be0, s08, f_002b4be0__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_00317e98, s10, f_00317e98__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_00317e50, s10, f_00317e50__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_002523a8, s06, f_002523a8__generated, |c| {
        zero_args(c);
        0u64
    });

    gated_fake!(fake_002b5758, s08, f_002b5758__generated, |_c| { 0u64 });

    /// `GetTriggerInfo` runs for real, folded: the typed `IsType3` reads the bank from
    /// `trigger_to_patch_value` (the fixtures keep to the types that call nothing).
    fn fake_002b63d0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002b63d0),
                ssx3_ee::s08::f_002b63d0__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s08::f_002b63d0__generated);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B6CF8),
                fake_002b6cf8,
                prev_cell(fake_002b6cf8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1C8),
                fake_0028b1c8,
                prev_cell(fake_0028b1c8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328F28),
                fake_00328f28,
                prev_cell(fake_00328f28),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328C20),
                fake_00328c20,
                prev_cell(fake_00328c20),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B6F40),
                fake_002b6f40,
                prev_cell(fake_002b6f40),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_00317d70,
                prev_cell(fake_00317d70),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B58D0),
                fake_002b58d0,
                prev_cell(fake_002b58d0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317F38),
                fake_00317f38,
                prev_cell(fake_00317f38),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E22F0),
                fake_003e22f0,
                prev_cell(fake_003e22f0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_00317e30,
                prev_cell(fake_00317e30),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_004166f4,
                prev_cell(fake_004166f4),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B6628),
                fake_002b6628,
                prev_cell(fake_002b6628),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B5E68),
                fake_002b5e68,
                prev_cell(fake_002b5e68),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B6900),
                fake_002b6900,
                prev_cell(fake_002b6900),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B6C90),
                fake_002b6c90,
                prev_cell(fake_002b6c90),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4BE0),
                fake_002b4be0,
                prev_cell(fake_002b4be0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_00317e98,
                prev_cell(fake_00317e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_00317e50,
                prev_cell(fake_00317e50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_002523a8,
                prev_cell(fake_002523a8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B5758),
                fake_002b5758,
                prev_cell(fake_002b5758),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B63D0),
                fake_002b63d0,
                prev_cell(fake_002b63d0),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- cWorldSound_CalcAudioVolumeBox. -------------------------------------------------------
    // Branches: all four volume types (0 sphere, 1 ellipse with several axis directions, 2 cone,
    // 3 ambient), unknown type 4, negative type; ellipse min/max merges and aliased outputs.
    // 120 seeds also cover the float edge patterns of the bounds.

    #[test]
    fn cworld_sound_calc_audio_volume_box_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002b6f40__generated,
            a_cworld_sound_calc_audio_volume_box,
            120,
            &|c, seed| {
                c.pc = 0x002b_6f40;
                let mut r = mach(c, seed, 0x002b_6f40);
                let typ = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0xffff_ffff,
                    6 => 1,
                    _ => 3,
                };
                for i in 0..12u32 {
                    c.bus.write32(VOL.wrapping_add(4 * i), r.edge_f32());
                }
                c.bus.write32(VOL, typ);
                if typ == 1 {
                    match seed % 4 {
                        0 => {
                            c.bus.write32(VOL + 0x20, 0.0f32.to_bits());
                            c.bus.write32(VOL + 0x24, 0.0f32.to_bits());
                            c.bus.write32(VOL + 0x28, 1.0f32.to_bits());
                        }
                        1 => {
                            c.bus.write32(VOL + 0x20, 1.0f32.to_bits());
                            c.bus.write32(VOL + 0x24, 0.0f32.to_bits());
                            c.bus.write32(VOL + 0x28, 0.0f32.to_bits());
                        }
                        _ => {}
                    }
                }
                for i in 0..3u32 {
                    c.bus.write32(OUT_MIN.wrapping_add(4 * i), r.edge_f32());
                    c.bus.write32(OUT_MAX.wrapping_add(4 * i), r.edge_f32());
                }
                let (omin, omax) = match seed % 16 {
                    14 => (VOL.wrapping_add(0x8), OUT_MAX),
                    15 => (OUT_MIN, VOL.wrapping_add(0x8)),
                    _ => (OUT_MIN, OUT_MAX),
                };
                set_args(c, &[0, VOL, omin, omax]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldSound_ComputeRegionBounds. -----------------------------------------------------
    // Branches: no volumes / negative volume count; volume types 0, 1 (degenerate and generic
    // axis), 2, 3, and an unknown type after a known one (the box before it merges again; an
    // unknown first volume merges stack bytes nobody wrote, so the fixtures have none); min/max
    // updates both taken and not; GP initial corners constant and very large; translation
    // application. The old body's `CalcAudioVolumeBox` calls run real code (folded). 160 seeds.

    #[test]
    fn cworld_sound_compute_region_bounds_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002b6cf8__generated,
            a_cworld_sound_compute_region_bounds,
            160,
            &|c, seed| {
                c.pc = 0x002b_6cf8;
                let mut r = mach(c, seed, 0x002b_6cf8);
                let lo_const = if seed % 5 == 0 {
                    1.0e30f32.to_bits()
                } else {
                    10000.0f32.to_bits()
                };
                let hi_const = if seed % 5 == 0 {
                    (-1.0e30f32).to_bits()
                } else {
                    (-10000.0f32).to_bits()
                };
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_BOX_INIT_LO), lo_const);
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_BOX_INIT_HI), hi_const);
                random_words(c, &mut r, RB_ENTRY, 8);
                random_words(c, &mut r, RB_OBJ, 0x18);
                c.bus.write32(RB_ENTRY + IA_INSTANCE, RB_OBJ);
                c.bus.write32(RB_ENTRY + IA_AUDIO_DATA, RB_DATA);
                for i in 0..3u32 {
                    c.bus.write32(RB_LO.wrapping_add(4 * i), r.edge_f32());
                    c.bus.write32(RB_HI.wrapping_add(4 * i), r.edge_f32());
                }
                let num_coll = seed % 4;
                let num_vol = match seed % 10 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    _ => 1 + seed % 6,
                };
                c.bus.write32(RB_DATA, num_coll);
                c.bus.write32(RB_DATA + AUDIO_DATA_VOLUMES, num_vol);
                let mut cur = RB_DATA.wrapping_add(8 + num_coll * 4);
                let n = if num_vol == 0 || num_vol == 0xffff_ffff {
                    0
                } else {
                    num_vol.min(6)
                };
                let types = [0u32, 1, 2, 3, 0];
                for i in 0..n {
                    let typ = if seed % 7 == 3 && i >= 1 {
                        4
                    } else {
                        types[((seed as usize) + i as usize * 2) % 5]
                    };
                    c.bus.write32(cur, typ);
                    let words = match typ {
                        0 => 7,
                        1 | 2 => 12,
                        3 => 6,
                        _ => 4,
                    };
                    for w in 1..words {
                        c.bus.write32(cur.wrapping_add(4 * w), r.edge_f32());
                    }
                    if typ == 1 && seed % 3 == 0 && words > 11 {
                        c.bus.write32(cur + 0x20, 1.0f32.to_bits());
                        c.bus.write32(cur + 0x24, 0.0f32.to_bits());
                        c.bus.write32(cur + 0x28, 0.0f32.to_bits());
                    }
                    cur = cur.wrapping_add(match typ {
                        0 => VOL_SIZE_SPHERE,
                        1 => VOL_SIZE_ELLIPSE,
                        2 => VOL_SIZE_CONE,
                        3 => VOL_SIZE_AMBIENT,
                        _ => 0,
                    });
                }
                c.bus.write32(C_COUNTER, 0);
                for i in 0..64u32 {
                    c.bus.write32(C_BOXES.wrapping_add(4 * i), r.edge_f32());
                }
                set_args(c, &[0x1234, RB_ENTRY, RB_LO, RB_HI]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldSound_InsertEmitter. -------------------------------------------------------
    // Branches: null entry; null instance; zero volumes; valid entry with one to three sphere,
    // cone and ambient volumes (the old body's region bounds and `SpatialKey_FromAABB` run real
    // code, folded; the typed side computes both in Rust); all eight octant sign combinations of
    // the cell centre; boxes under several size factors, margins and spans (some straddle a cell
    // border, so the key is grown). The old body's key cell is `findkey`'s own output; the typed
    // body fills a one-call cell for `Octant_addnode`, whose pointer counts as equal (stack).
    // 120 seeds. Not reached: an ellipse volume (its box core has its own boundary test).

    #[test]
    fn c_world_sound_insert_emitter_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b7318__generated,
            a_c_world_sound_insert_emitter,
            120,
            &|c, seed| {
                c.pc = 0x002b_7318;
                let mut r = mach(c, seed, 0x002b_7318);
                let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
                let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
                let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
                c.bus.write32(GAME_GP - GP_KEY_SCALE, factor.to_bits());
                c.bus.write32(GAME_GP - GP_KEY_MARGIN, margin.to_bits());
                c.bus
                    .write32(GAME_GP - GP_BOX_INIT_LO, 10000.0f32.to_bits());
                c.bus
                    .write32(GAME_GP - GP_BOX_INIT_HI, (-10000.0f32).to_bits());
                c.bus.write32(C_GAME, IE_GAME);
                c.bus.write32(IE_GAME + GAME_NASH, IE_NASH);
                random_words(c, &mut r, IE_ENTRY, 0x10);
                random_words(c, &mut r, IE_NASH, 0x40);
                let case = seed % 12;
                let entry = if case == 0 { 0u64 } else { IE_ENTRY as u64 };
                c.bus
                    .write32(IE_ENTRY + IA_INSTANCE, if case == 1 { 0 } else { IE_OBJ });
                c.bus.write32(IE_ENTRY + IA_AUDIO_DATA, IE_AUDIO);
                // The instance's world translation.
                for i in 0..3u32 {
                    c.bus
                        .write32(IE_OBJ + INSTANCE_TRANSFORM + 4 * i, r.f32(span * 0.05));
                }
                let num_vol = if case == 2 { 0 } else { 1 + seed % 3 };
                let num_coll = seed % 3;
                c.bus.write32(IE_AUDIO + AUDIO_DATA_COLLISIONS, num_coll);
                c.bus.write32(IE_AUDIO + AUDIO_DATA_VOLUMES, num_vol);
                let mut cur = IE_AUDIO + AUDIO_DATA_RECORDS + 4 * num_coll;
                for i in 0..num_vol {
                    let typ = [0u32, 3, 2][((seed + i) % 3) as usize];
                    random_words(c, &mut r, cur, 12);
                    c.bus.write32(cur, typ);
                    for k in 0..3u32 {
                        // The centre's sign follows the seed (all eight octants).
                        let sign = if (seed >> k) & 1 == 0 { 1.0f32 } else { -1.0 };
                        let m = f32::from_bits(r.f32(span * 0.25)).abs();
                        c.bus
                            .write32(cur + VOL_POS + 4 * k, (sign * (span * 0.25 + m)).to_bits());
                    }
                    let radius = 1.0 + f32::from_bits(r.f32(span * 0.1)).abs();
                    c.bus.write32(cur + VOL_RADIUS0, radius.to_bits());
                    cur += match typ {
                        0 => VOL_SIZE_SPHERE,
                        2 => VOL_SIZE_CONE,
                        _ => VOL_SIZE_AMBIENT,
                    };
                }
                let this = 0x0000_0001_0000_1234u64;
                set_args64(c, &[this, entry]);
            },
        );
    }

    // --- WorldTriggerManager_CreateInstance. --------------------------------------------------
    // Branches: existing global (no calls) and absent global (alloc + ctor + store); full
    // 64-bit allocator/constructor answers pass through to the call and result. 80 seeds.

    v0_pair!(
        old_create_instance,
        new_create_instance,
        ssx3_ee::s08::f_002b4b08__generated,
        a_world_trigger_manager_create_instance
    );

    #[test]
    fn world_trigger_manager_create_instance_boundary() {
        fakes::boundary(old_create_instance, new_create_instance, 80, &|c, seed| {
            c.pc = 0x002b_4b08;
            let _r = mach(c, seed, 0x002b_4b08);
            let exists = if seed % 2 == 0 {
                0u32
            } else if seed % 4 == 1 {
                FIX + 0x2500
            } else {
                0xffff_ffff
            };
            c.bus
                .write32(GAME_GP.wrapping_add(GP_WORLD_TRIGGER_MANAGER), exists);
            let alloc = if seed % 4 == 0 {
                0x0000_0002_0081_2000u64
            } else {
                (FIX + 0x2400) as u64
            };
            let ctor = if seed % 5 == 0 {
                0x0000_0003_0081_3000u64
            } else {
                (FIX + 0x2500) as u64
            };
            c.bus.write64(C_ALLOC, alloc);
            c.bus.write64(C_CTOR, ctor);
            set_args(c, &[]);
        });
    }

    // --- WorldTriggerManager_LoadTriggerInfo. -------------------------------------------------
    // Branches: missing file (clears the three fields); rejected format flag (stores file and
    // returns 0); empty/negative/huge trigger counts (allocates the table, skips the loop, keeps
    // the file/table fields); records of types 1, 2, 3, 4 and an unknown last type, exercising
    // the cursor strides and table stores. 160 seeds.

    v0_pair!(
        old_load_trigger_info,
        new_load_trigger_info,
        ssx3_ee::s08::f_002b5a18__generated,
        a_world_trigger_manager_load_trigger_info
    );

    #[test]
    fn world_trigger_manager_load_trigger_info_boundary() {
        fakes::boundary(
            old_load_trigger_info,
            new_load_trigger_info,
            160,
            &|c, seed| {
                c.pc = 0x002b_5a18;
                let mut r = mach(c, seed, 0x002b_5a18);
                random_words(c, &mut r, LTI_MGR, 0xd1);
                random_words(c, &mut r, LTI_FILE, 0x100);
                random_words(c, &mut r, LTI_TABLE, 0x80);
                c.bus.write32(GAME_GP.wrapping_add(GP_STR_P5H), LTI_PATH);
                c.bus.write32(C_FILEPTR, LTI_FILE);
                c.bus.write32(C_TABLEPTR, LTI_TABLE);
                let case = seed % 12;
                if case == 0 {
                    c.bus.write32(C_EXISTS, 0);
                } else {
                    c.bus.write32(C_EXISTS, 1);
                    let flag = if case == 1 {
                        match (seed / 12) % 4 {
                            0 => 1u8,
                            1 => 0x7fu8,
                            2 => 0x80u8,
                            _ => 0xffu8,
                        }
                    } else {
                        0u8
                    };
                    c.bus.write8(LTI_FILE, flag);
                    let count: u32 = match case {
                        2 => 0,
                        3 => 0xffff_ffff,
                        4 => 0x7fff_ffff,
                        5 => 1,
                        6 => 2,
                        7 => 3,
                        8 => 4,
                        9 => 5,
                        10 => 1,
                        _ => 2 + seed % 3,
                    };
                    c.bus.write32(LTI_FILE + 8, count);
                    let n = if case == 2 || case == 3 || case == 4 {
                        0
                    } else {
                        count.min(5)
                    };
                    let mut cur = LTI_FILE + 0xc;
                    for i in 0..n {
                        let typ = if i + 1 == n && seed % 3 == 0 {
                            5u32
                        } else {
                            [1u32, 2, 3, 4][((seed as usize) + i as usize) % 4]
                        };
                        c.bus.write32(cur, typ);
                        let words = match typ {
                            1 => 6u32,
                            2 => 14,
                            3 => 12,
                            4 => 4,
                            _ => 1,
                        };
                        for w in 1..words {
                            c.bus.write32(cur.wrapping_add(4 * w), r.next_u32());
                        }
                        cur = cur.wrapping_add(4 * words);
                    }
                }
                set_args(c, &[LTI_MGR]);
            },
        );
    }

    // --- WorldTriggerManager_GetTriggerName. --------------------------------------------------
    // Branches: out-of-range (index == count, positive noncanonical, negative), type 3
    // (`strcpy(out, data + 0x10)` and return 1), type 4 (through the advanced stub returning a
    // full 64-bit answer), other types (return 0). 160 seeds.

    v0_pair!(
        old_get_trigger_name,
        new_get_trigger_name,
        ssx3_ee::s08::f_002b65b0__generated,
        a_world_trigger_manager_get_trigger_name
    );

    #[test]
    fn world_trigger_manager_get_trigger_name_boundary() {
        fakes::boundary(
            old_get_trigger_name,
            new_get_trigger_name,
            160,
            &|c, seed| {
                c.pc = 0x002b_65b0;
                let mut r = mach(c, seed, 0x002b_65b0);
                zero_words(c, GTN_MGR, 0x30);
                zero_words(c, GTN_TABLE, 0x20);
                zero_words(c, GTN_DATA, 0x100);
                let count = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 3,
                    _ => 5,
                };
                c.bus.write32(GTN_MGR + WTM_NUM_TRIGGERS, count);
                c.bus.write32(GTN_MGR + WTM_TRIGGER_TABLE, GTN_TABLE);
                for i in 0..count {
                    let typ = if i == 0 {
                        if seed % 11 == 0 {
                            0u32
                        } else if seed % 2 == 0 {
                            3
                        } else {
                            4
                        }
                    } else {
                        match ((seed as usize) + i as usize) % 10 {
                            7 => 2u32,
                            8 => 0,
                            9 => 1,
                            n if n % 2 == 0 => 3,
                            _ => 4,
                        }
                    };
                    let data = GTN_DATA + i * 0x30;
                    c.bus.write32(GTN_TABLE + i * 8, typ);
                    c.bus.write32(GTN_TABLE + i * 8 + 4, data);
                    for w in 0..12u32 {
                        c.bus.write32(data + 4 * w, r.next_u32() | 0x0101_0101);
                    }
                    // 31 characters fill the name; some are shorter.
                    let end = if seed % 4 == 0 { r.next_u32() % 31 } else { 31 };
                    c.bus.write8(data + 0x10 + end, 0);
                }
                let idx: u64 = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => count as u64,
                    4 => 0xffff_ffff_ffff_ffffu64,
                    5 => 0x0000_0001_0000_0000u64,
                    6 => 0x0000_0000_0000_0002u64,
                    7 => 0,
                    8 => 0x0000_0000_0000_0001u64,
                    _ => (seed % 5) as u64,
                };
                c.bus.write64(
                    C_SPECIAL,
                    if seed % 3 == 0 {
                        0x0000_0005_1234_5678u64
                    } else {
                        seed as u64 & 0xffff
                    },
                );
                set_args64(c, &[GTN_MGR as u64, idx, GTN_OUT as u64]);
            },
        );
    }

    #[test]
    #[should_panic(expected = "overruns its 32 bytes")]
    fn world_trigger_manager_get_trigger_name_halts_on_32_characters() {
        let get_name = a_world_trigger_manager_get_trigger_name;
        crate::driver_fakes::run_typed(0x002b_65b0, get_name, |c, _, _| {
            c.bus.write32(GTN_MGR + WTM_NUM_TRIGGERS, 1);
            c.bus.write32(GTN_MGR + WTM_TRIGGER_TABLE, GTN_TABLE);
            c.bus.write32(GTN_TABLE, 3);
            c.bus.write32(GTN_TABLE + 4, GTN_DATA);
            for k in 0..32 {
                c.bus.write8(GTN_DATA + 0x10 + k, b'a');
            }
            set_args64(c, &[GTN_MGR as u64, 0, GTN_OUT as u64]);
        });
    }

    // --- WorldTriggerManager_Reset. -----------------------------------------------------------
    // Two calls in order (`StopAll`, `ResetPlayedList`) with the manager argument. 40 seeds.

    #[test]
    fn world_trigger_manager_reset_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b68d0__generated,
            a_world_trigger_manager_reset,
            40,
            &|c, seed| {
                c.pc = 0x002b_68d0;
                let mut r = mach(c, seed, 0x002b_68d0);
                let this = match seed % 4 {
                    0 => 0u32,
                    1 => 0x1234,
                    2 => RST_MGR,
                    _ => r.next_u32(),
                };
                set_args(c, &[this]);
            },
        );
    }

    // --- cWorldSound_RelocateEmitters. --------------------------------------------------------
    // Branches: null blob and already-relocated flag (early return 0); non-positive count
    // (CreateAudioGrid only); records with -1 sentinel, null bank slot, unresolved bank word,
    // resolved instance (link at +0x8c); full 64-bit CreateAudioGrid result. 120 seeds.

    v0_pair!(
        old_relocate_emitters,
        new_relocate_emitters,
        ssx3_ee::s08::f_002b6b50__generated,
        a_c_world_sound_relocate_emitters
    );

    #[test]
    fn c_world_sound_relocate_emitters_boundary() {
        fakes::boundary(
            old_relocate_emitters,
            new_relocate_emitters,
            120,
            &|c, seed| {
                c.pc = 0x002b_6b50;
                let mut r = mach(c, seed, 0x002b_6b50);
                random_words(c, &mut r, REL_BLOB, 0x80);
                let case = seed % 12;
                let (this, blob) = match case {
                    0 => (REL_THIS as u64, 0u64),
                    1 => (REL_THIS as u64, REL_BLOB as u64),
                    _ => (REL_THIS as u64, REL_BLOB as u64),
                };
                c.bus.write8(REL_BLOB, if case == 1 { 1 } else { 0 });
                let count: i32 = match seed % 5 {
                    0 => 0,
                    1 => -1,
                    _ => 1 + (seed % 4) as i32,
                };
                c.bus.write32(REL_BLOB + 0xc, count as u32);
                c.bus.write32(GAME_GP.wrapping_add(GP_WORLD), REL_ROOT);
                c.bus.write32(REL_ROOT, REL_OBJ);
                c.bus.write32(REL_OBJ + 8, REL_TABLE);
                zero_words(c, REL_TABLE, 0x100);
                c.bus.write32(REL_ENTRY + 0x1c, REL_INNER);
                zero_words(c, REL_INNER, 0x80);
                let n = if count > 0 { count as u32 } else { 0 };
                for i in 0..n {
                    let rec = REL_BLOB + 0x10 + i * 0x18;
                    for w in 0..6u32 {
                        c.bus.write32(rec + 4 * w, r.next_u32());
                    }
                    let kind = (seed + i) % 5;
                    let id: u32 = match kind {
                        0 => 0xffff_ffff,
                        1 => 0x0000_0105,
                        2 => 0x0000_0207,
                        3 => 0x0000_0309,
                        _ => 0x0000_040b,
                    };
                    if kind == 2 {
                        let low = id & 0xff;
                        c.bus.write32(REL_TABLE + 4 * low, REL_ENTRY);
                    } else if kind >= 3 {
                        let low = id & 0xff;
                        c.bus.write32(REL_TABLE + 4 * low, REL_ENTRY);
                        let slot = id >> 8;
                        let target = FIX + 0x28000 + 0x100 * slot;
                        let resolved = target >> 2;
                        let word = (resolved << 8) | (r.next_u32() & 0xff);
                        c.bus.write32(REL_INNER + 4 * slot, word);
                    }
                    c.bus.write32(rec + 0xc, id);
                    c.bus.write32(rec + 0x10, r.next_u32() & 0x3ff8);
                }
                c.bus.write64(
                    C_RELOC,
                    if seed % 3 == 0 {
                        0x0000_0007_0000_0000u64
                    } else {
                        1u64
                    },
                );
                set_args64(c, &[this, blob]);
            },
        );
    }

    // --- WorldTriggerManager_dtor. ------------------------------------------------------------
    // Branches: null instance array; count 0 (free only); counts 1..3 (instance destructors in
    // reverse order plus free); flags without and with the delete bit. 80 seeds.

    #[test]
    fn world_trigger_manager_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b5988__generated,
            a_world_trigger_manager_dtor,
            80,
            &|c, seed| {
                c.pc = 0x002b_5988;
                let mut r = mach(c, seed, 0x002b_5988);
                random_words(c, &mut r, DTOR_MGR, 0x10);
                random_words(c, &mut r, DTOR_ARRAY.wrapping_sub(0x20), 0x100);
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    _ => 0x0000_0003_0000_0001u64,
                };
                let case = seed % 6;
                let instances = if case == 0 { 0u32 } else { DTOR_ARRAY };
                c.bus.write32(DTOR_MGR, instances);
                let count = match case {
                    0 | 1 => 0u32,
                    _ => 1 + seed % 3,
                };
                c.bus.write32(DTOR_ARRAY - 0x10, count);
                set_args64(c, &[DTOR_MGR as u64, flags]);
            },
        );
    }

    // --- WorldTriggerManager_FreeTriggerInfo. -------------------------------------------------
    // Branches: null file (return, no calls/writes); file with null table (MEM_free, clear file
    // and count); file and table (MEM_free then EA_MemFree). 60 seeds.

    #[test]
    fn world_trigger_manager_free_trigger_info_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b5b40__generated,
            a_world_trigger_manager_free_trigger_info,
            60,
            &|c, seed| {
                c.pc = 0x002b_5b40;
                let mut r = mach(c, seed, 0x002b_5b40);
                random_words(c, &mut r, FTI_MGR, 0xd1);
                let case = seed % 3;
                let file = if case == 0 { 0u32 } else { FIX + 0x2800 };
                let table = if case == 2 { FIX + 0x2900 } else { 0u32 };
                c.bus.write32(FTI_MGR + WTM_TRIGGER_INFO_FILE, file);
                c.bus.write32(FTI_MGR + WTM_TRIGGER_TABLE, table);
                c.bus.write32(FTI_MGR + WTM_NUM_TRIGGERS, r.next_u32());
                set_args(c, &[FTI_MGR]);
            },
        );
    }

    // --- WorldTriggerManager_StopAllWithOwner. ------------------------------------------------
    // Branches: active values 0/1/2/-1; matching and non-matching audio trigger; canonical and
    // noncanonical owner values (whole 64-bit equality). 80 seeds across 40 slots.

    #[test]
    fn world_trigger_manager_stop_all_with_owner_boundary() {
        fn old_stop_all(c: &mut Cpu) {
            for i in 0..40u32 {
                c.release_object(STOP_ARRAY + i * WTI_SIZE);
            }
            ssx3_ee::s08::f_002b5ed8__generated(c);
        }
        fakes::boundary(
            old_stop_all,
            a_world_trigger_manager_stop_all_with_owner,
            80,
            &|c, seed| {
                c.pc = 0x002b_5ed8;
                let mut r = mach(c, seed, 0x002b_5ed8);
                c.bus.write32(STOP_MGR + WTM_INSTANCES, STOP_ARRAY);
                random_words(c, &mut r, STOP_ARRAY, 40 * 0x70 / 4);
                let owner: u64 = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0002_0000_0001u64,
                    3 => 0xffff_ffff_ffff_ffffu64,
                    _ => (r.next_u32() & 0xffff) as u64,
                };
                let matchable = owner == sx(owner as u32);
                for i in 0..40u32 {
                    let slot = STOP_ARRAY + i * WTI_SIZE;
                    let active = match (seed + i) % 5 {
                        0 | 1 => 1u32,
                        2 => 0,
                        3 => 2,
                        _ => 0xffff_ffff,
                    };
                    c.bus.write32(slot, active);
                    let trig = match (seed + i * 3) % 4 {
                        0 if matchable => owner as u32,
                        1 => 0,
                        2 => 1,
                        _ => (owner as u32) ^ 0x1000_0000,
                    };
                    c.bus.write32(slot + WTI_AUDIO_TRIGGER, trig);
                    // Live, the slot disagrees with RAM on both words: only the
                    // typed values may decide the match.
                    let inst = c.object::<WorldTriggerInstance>(slot);
                    inst.in_use = if active == 1 { 0 } else { 1 };
                    inst.audio_trigger = trig ^ 0x1000_0000;
                }
                set_args64(c, &[STOP_MGR as u64, owner]);
            },
        );
    }

    // --- WorldTriggerManager_GetSpecialTriggerName. -------------------------------------------
    // Leaf: returns 0; no calls.

    v0_pair!(
        old_special_trigger_name,
        new_special_trigger_name,
        ssx3_ee::s08::f_002b6628__generated,
        a_world_trigger_manager_get_special_trigger_name
    );

    #[test]
    fn world_trigger_manager_get_special_trigger_name_boundary() {
        fakes::boundary_mapped(
            old_special_trigger_name,
            new_special_trigger_name,
            32,
            &|c, seed| {
                c.pc = 0x002b_6628;
                let _r = mach(c, seed, 0x002b_6628);
                set_args(c, &[seed, seed.wrapping_mul(3), 0, 0]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldTriggerManager_IsType3. ---------------------------------------------------------
    // The old body's `GetTriggerInfo` runs real code (folded). Branches: a swap trigger (bank 3,
    // true), a banked trigger with bank 3 and with other banks (including 0x8000_0003), a trigger
    // type the lookup leaves unresolved with `check` set (the bank word stays untouched: zero
    // stack, so false), indices past the count (bank 0) including a 64-bit index whose low word
    // is in range. Not reached: the random type (calls the audio system). 84 seeds.

    v0_pair!(
        old_is_type3,
        new_is_type3,
        ssx3_ee::s08::f_002b6918__generated,
        a_world_trigger_manager_is_type3
    );

    #[test]
    fn world_trigger_manager_is_type3_boundary() {
        fakes::boundary_mapped(
            old_is_type3,
            new_is_type3,
            84,
            &|c, seed| {
                c.pc = 0x002b_6918;
                let mut r = mach(c, seed, 0x002b_6918);
                const TABLE: u32 = IT3_MGR + 0x100;
                const OBJ: u32 = IT3_MGR + 0x200;
                c.bus.write32(IT3_MGR + 0x33c, TABLE);
                c.bus.write32(IT3_MGR + 0x340, 5);
                let types = [3u32, 1, 1, 0, 4];
                for k in 0..5u32 {
                    let obj = OBJ + 0x40 * k;
                    random_words(c, &mut r, obj, 0x10);
                    let bank = match (seed + k) % 5 {
                        0 | 1 => 3u32,
                        2 => 0x8000_0003,
                        3 => 1,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(obj + 0x10, bank);
                    c.bus.write32(TABLE + 8 * k, types[k as usize]);
                    c.bus.write32(TABLE + 8 * k + 4, obj);
                }
                let trig: u64 = match seed % 7 {
                    5 => 5 + (seed as u64 % 3),
                    6 => 0x0000_0001_0000_0002,
                    k => k as u64,
                };
                set_args64(c, &[IT3_MGR as u64, trig]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

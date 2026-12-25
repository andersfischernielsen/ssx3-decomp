//! `multiparticle` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-multiparticle-1`): the multi-particle instance list / render / save
//! helpers, the `cRailManNode` manager and save/ctor/dtor methods, the `cAnimCombo` node
//! methods and the animation delta node.
//!
//! The game objects stay in guest RAM at their real addresses and layouts; all fields are
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'. Whole incoming argument lanes the old bodies
//! forward unchanged are passed on; virtual slots are read fresh at each call (streams may
//! change their vtable between calls).
//!
//! Floats: `AnimDelta_v36` (the `v * (gp - 0x2a68)` add into `+0x6c`) uses `FpuF32` mul/add in the
//! old order; `MultiParticle_EmitAtInstances` builds its stack box with `VuF32` lane additions in
//! the old VU0 `vadd` order and publishes the final VF3/VF4/VF5 values it leaves in VU0.
//! `AnimCombo_SnapshotMatrices` copies quads as the old `lqc2`/`sqc2` pair (all four loaded before
//! the four stores) and publishes the final VF1..VF4 values. `AnimDelta_v36` and
//! `MultiParticle_Update` only copy float bits otherwise.
//!
//! Accepted Rule 4 bridge: `MultiParticle_EmitAtInstances` builds its `0x50`-byte box/position
//! scratch at the old frame (`frame+0..frame+0x4f`) and lends it to its single
//! `Emitter_RenderAt` call.
//!
//! `RailMan_EnableRail` (0x0035_8998) is native since n45: the spatial key of each particle
//! node's box is the owned result of `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value`
//! (the core of `SpatialKey_FromAABB`, which stays installed in its own unit), so the 16-byte
//! key record the legacy callee wrote at `frame+0x20` is a Rust value. Only the key lent to the
//! one register-level `SpatialHash_Insert` (0x00328c20) / `SpatialHash_Remove` (0x003284b8) call
//! is a one-call `with_frame` cell that typed code fills (the accepted bridge). The shared pieces
//! (`rail_ref_part`, `rail_node_box`, `bump_cell_counter`, `remove_from_cell`) are
//! `pub(crate)` for `RailMan_DisableRail` (`multiparticle_2`) and
//! `FlexRail_UnregisterSpaceNode` (`flexrailnode_3`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted box scratch), event back-edge delivery timing (native code charges no cycles;
//! the 60 Hz boundary fixtures never make an event due), stale argument registers for callees
//! that ignore them, the dead `count == 0` allocation-size scratch in `AnimCombo_ctor_2`, and
//! incidental GPR quad/return scratch. Kernel services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::multiparticle_state::MultiParticle;
use crate::ps2f::{FpuF32, Vec4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_intersect::aifwddiff::{Key, spatial_key_from_aabb_value};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EMITTER_UPDATE: u32 = 0x0037_0788;
const EMITTER_RENDER_AT: u32 = 0x0037_0888;
const EMITTER_SAVE: u32 = 0x0037_0aa8;
const WORLD_GET: u32 = 0x002d_1bd8;
const SYNC_PROCESS_CTOR: u32 = 0x0035_4850;
const SYNC_PROCESS_CTOR_2: u32 = 0x0035_48c0;
const SYNC_PROCESS_DTOR: u32 = 0x0035_4920;
const SYNC_PROCESS_SAVE: u32 = 0x0035_4980;
const RAIL_MAN_ENABLE_RAIL: u32 = 0x0035_8998;
const RAIL_MAN_DISABLE_RAIL: u32 = 0x0035_8780;
const ANIM_OBJECT_CTOR: u32 = 0x0034_1aa0;
const ANIM_OBJECT_CTOR_2: u32 = 0x0034_1c80;
const ANIM_OBJECT_DTOR: u32 = 0x0034_1cf0;
const ANIM_OBJECT_V36: u32 = 0x0034_1fe8;
const ANIM_OBJECT_SAVE: u32 = 0x0034_2150;
const WORLD_OBJ_KILL: u32 = 0x0034_fd90;
const MOD_OBJ_V42: u32 = 0x0035_6ae0;
const ANIM_COMBO_SNAPSHOT: u32 = 0x0035_9030;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const WORLD_CELL_GET: u32 = 0x002d_1be0;
const SPATIAL_HASH_INSERT: u32 = 0x0032_8c20;
const SPATIAL_HASH_REMOVE: u32 = 0x0032_84b8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp`-relative active rail manager (`gp+0xf50`) and the two `.lit4` deltas.
const GP_ACTIVE_RAIL_MAN: u32 = 0xf50;
const GP_FRAME_STEP: u32 = 0x2a80;
const GP_DELTA_STEP: u32 = 0x2a68;

/// Object vtables.
const RAIL_MAN_VTABLE: u32 = 0x0048_ede0;
const ANIM_COMBO_VTABLE: u32 = 0x0048_ec28;
const ANIM_DELTA_VTABLE: u32 = 0x0048_ea70;
/// Allocation name/flags for the `cAnimComboNode` snapshot matrix array.
const SNAPSHOT_ALLOC_TAG: u64 = 0x0048_ea20;
const SNAPSHOT_ALLOC_FLAGS: u64 = 0x2000_0000;
/// The constant `sMpQuad` copied to both `AnimCombo_v42` output slots.
const DEFAULT_QUAD: u32 = 0x004f_f120;

/// `MultiParticle` fields.
const MP_COUNT: u32 = 0x04;
const MP_BOX_MIN: u32 = 0x20;
const MP_CENTER: u32 = 0x40;
/// World handle-table / instance offsets used by `MultiParticle_EmitAtInstances`.
const WORLD_TABLES: u32 = 0x00;
const TABLES_SLOTS: u32 = 0x08;
const ENTRY_SLOTS: u32 = 0x1c;
const INSTANCE_POS: u32 = 0x40;

/// `cRailManNode` fields.
const RAIL_VTABLE: u32 = 0x0c;
const RAIL_TABLE: u32 = 0x18;
const RAIL_SLOTS: usize = 128;

/// The rail's particle part (`{.. count at +0x20, first node at +0x24}`) and a particle node
/// (the box at `+0x6c`: minimum then maximum corner, next node at `+0x64`).
const RAIL_PART_COUNT: u32 = 0x20;
const RAIL_PART_FIRST: u32 = 0x24;
const RAIL_NODE_NEXT: u32 = 0x64;
const RAIL_NODE_BOX_MIN: u32 = 0x6c;
const RAIL_NODE_BOX_MAX: u32 = 0x78;
/// The world's reference tables (`mgr+8`: a table pointer per low byte of the id; the table's
/// entries pointer at `+0x44`).
const WORLD_REF_TABLES: u32 = 0x8;
const REF_TABLE_ENTRIES: u32 = 0x44;
/// The spatial cell (`func_002D1BE0`): eight octant roots (`+0x50`, `+0x28`, `+0x14` for a
/// negative x, y, z), each with its table pointer at `+0x10`, and a visit counter at `+0xa0`.
const CELL_ROOT_STRIDE: [u32; 3] = [0x50, 0x28, 0x14];
const ROOT_TABLE: u32 = 0x10;
const CELL_COUNTER: u32 = 0xa0;
/// The words of a root table the empty test reads (eight child links, three lists).
const ROOT_TABLE_WORDS: u32 = 11;

/// `cAnimComboNode` fields and the snapshot matrix layout.
const AC_VTABLE: u32 = 0x54;
const AC_ANIM_OBJECT: u32 = 0x18;
const AC_FLAG: u32 = 0x14;
const AC_F38: u32 = 0x38;
const AC_F10: u32 = 0x10;
const AC_F8: u32 = 0x08;
const AC_F4: u32 = 0x04;
const AC_INSTANCE: u32 = 0x60;
const AC_BONE_COUNT: u32 = 0x74;
const AC_SRC_BASE: u32 = 0x7c;
const AC_SNAPSHOT: u32 = 0x84;
const INST_MODEL: u32 = 0x80;
const MODEL_PART_COUNT: u32 = 0x04;
const MODEL_PARTS: u32 = 0x08;
const PART_INFO: u32 = 0x08;
const PART_STRIDE: u32 = 0x10;
const SRC_MAT_OFFSET: u32 = 0x90;
const SRC_BONE_STRIDE: u32 = 0xd0;

/// `cAnimDeltaNode` fields.
const DELTA_VALUE: u32 = 0x6c;
const DELTA_VTABLE: u32 = 0x3c;
const DELTA_FIELD4: u32 = 0x04;

/// Serializer stream vtable slots: slot 1 (`Write`) at `+8`, slot 2 (`Read`) at `+0x10`.
const WRITE_SLOT: u32 = 0x08;
const READ_SLOT: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Four typed words as the quad `rdq` would read.
#[inline]
fn quad_words(words: [u32; 4]) -> u128 {
    (words[0] as u128)
        | ((words[1] as u128) << 32)
        | ((words[2] as u128) << 64)
        | ((words[3] as u128) << 96)
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, q: u128) {
    c.bus.write128(a, q);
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

/// Read a vtable slot `{ i16 delta; i16; u32 fn }` at `vt + off` (sign-extended `delta` and
/// sign-extended function word, matching `lh` then `lw`).
fn read_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u64) {
    let delta = c.lh(vt.wrapping_add(off));
    let func = c.lw(vt.wrapping_add(off + 4));
    (delta as u32, func)
}

/// The serializer `Write(this, src, size)` call at slot 1, re-reading the stream's vtable each
/// time (the first write may replace it).
fn stream_write_slot(c: &mut Cpu, stream: u64, src: u64, size: u64) -> R<()> {
    let stream_lo = stream as u32;
    let vt = c.lw(stream_lo);
    let (delta, func) = read_slot(c, vt as u32, WRITE_SLOT);
    let this = sx(stream_lo.wrapping_add(delta));
    call_full(c, func as u32, [this, src, size, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The VU0 `vadd` with `dest=0b1111, fd=5, fs=3, ft=4`, publishing the final VF3/VF4/VF5 lanes.
fn vu_add_3_4_5(c: &mut Cpu, a_bits: u128, b_bits: u128) -> u128 {
    let a = Vec4::from_bits(a_bits);
    let b = Vec4::from_bits(b_bits);
    let r = Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    };
    vu0_scratch::set_vf(c, 3, 0b1111, a);
    vu0_scratch::set_vf(c, 4, 0b1111, b);
    vu0_scratch::set_vf(c, 5, 0b1111, r);
    r.to_bits()
}

/// Four VU lanes loaded/stored by `lqc2`/`sqc2` for one matrix copy, publishing VF1..VF4.
fn copy_matrix_quads(c: &mut Cpu, src: u32, dst: u32) {
    let q = [
        rdq(c, src),
        rdq(c, src.wrapping_add(0x10)),
        rdq(c, src.wrapping_add(0x20)),
        rdq(c, src.wrapping_add(0x30)),
    ];
    for (i, &v) in q.iter().enumerate() {
        vu0_scratch::set_vf(c, i + 1, 0b1111, Vec4::from_bits(v));
    }
    for (i, &v) in q.iter().enumerate() {
        wrq(c, dst.wrapping_add(0x10 * i as u32), v);
    }
}

// --- MultiParticle_Update. --------------------------------------------------------------------

/// `void MultiParticle_Update(MultiParticle* self)` (0x00358120): update the particle system
/// at `self + 0x10` with the frame step loaded from `gp - 0x2a80` into `f12`.
pub fn multi_particle_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    let system = sx(c.read_object::<MultiParticle, _>(this_lo, |p| p.desc));
    let gp_lo = c.g[GP][0] as u32;
    c.f[12] = c.bus.read32(gp_lo.wrapping_sub(GP_FRAME_STEP));
    call_full(c, EMITTER_UPDATE, [system, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- MultiParticle_RemoveSectionInstances. ----------------------------------------------------

/// `void MultiParticle_RemoveSectionInstances(MultiParticle* self, u8 section)` (0x00358140):
/// remove every instance whose low byte equals the whole 64-bit incoming `section`, swapping
/// with the last live entry (or writing `0xffffffff` at the tail).
pub fn multi_particle_remove_section_instances(
    c: &mut Cpu,
    this_full: u64,
    key_full: u64,
) -> R<()> {
    let this_lo = this_full as u32;
    // The count and table, taken once: this loop writes only the pointed
    // table and the typed count (kept in a local and stored as it changes).
    let (mut t0, t1) = {
        let (count, items) = c.read_object::<MultiParticle, _>(this_lo, |p| (p.count, p.items));
        (sx(count as u32), sx(items))
    };
    if (t0 as i64) <= 0 {
        return Ok(());
    }
    let mut i: u64 = 0;
    loop {
        let idx = sx((i as u32) << 2);
        let entry = sx((idx as u32).wrapping_add(t1 as u32));
        let v1 = c.lbu(entry as u32);
        if v1 == key_full {
            let new_count = sx((t0 as u32).wrapping_sub(1));
            let less = (i as i64) < (new_count as i64);
            c.object::<MultiParticle>(this_lo).count = new_count as i32;
            if !less {
                c.sw(entry as u32, u64::MAX);
            } else {
                let v0 = sx((new_count as u32) << 2);
                i = sx((i as u32).wrapping_sub(1));
                let v0 = sx((v0 as u32).wrapping_add(t1 as u32));
                let v1b = c.lw(v0 as u32);
                c.sw(entry as u32, v1b);
            }
            t0 = new_count;
        }
        i = sx((i as u32).wrapping_add(1));
        let more = (i as i64) < (t0 as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_8158);
        }
    }
    Ok(())
}

// --- MultiParticle_AddInstance. ---------------------------------------------------------------

/// `void MultiParticle_AddInstance(MultiParticle* self, void* item)` (0x003581b8): append the
/// item at `items[count]` and increment the count when `count < capacity`.
pub fn multi_particle_add_instance(c: &mut Cpu, this_full: u64, item_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    let (count, cap, items) =
        c.read_object::<MultiParticle, _>(this_lo, |p| (p.count, p.capacity, p.items));
    if count < cap as i32 {
        let at = items.wrapping_add((count as u32) << 2);
        c.sw(at, item_full);
        c.object::<MultiParticle>(this_lo).count = count + 1;
    }
    Ok(())
}

// --- MultiParticle_RemoveInstance. ------------------------------------------------------------

/// `void MultiParticle_RemoveInstance(MultiParticle* self, int key)` (0x003581f0): find the
/// first entry equal to the whole 64-bit incoming `key` and remove it (swap with last or mark
/// `0xffffffff`).
pub fn multi_particle_remove_instance(c: &mut Cpu, this_full: u64, key_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    // The count and table, taken once: the search writes only the pointed
    // table and the typed count.
    let (t0, t1) = {
        let (count, items) = c.read_object::<MultiParticle, _>(this_lo, |p| (p.count, p.items));
        (sx(count as u32), sx(items))
    };
    if (t0 as i64) <= 0 {
        return Ok(());
    }
    let mut i: u64 = 0;
    loop {
        let idx = sx((i as u32) << 2);
        let entry = sx((idx as u32).wrapping_add(t1 as u32));
        let v1 = c.lw(entry as u32);
        if v1 != key_full {
            i = sx((i as u32).wrapping_add(1));
            let more = (i as i64) < (t0 as i64);
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x0035_8208);
                }
                continue;
            }
            break;
        } else {
            let new_count = sx((t0 as u32).wrapping_sub(1));
            let less = (i as i64) < (new_count as i64);
            c.object::<MultiParticle>(this_lo).count = new_count as i32;
            if !less {
                c.sw(entry as u32, u64::MAX);
            } else {
                let v0 = sx((new_count as u32) << 2);
                let v0 = sx((v0 as u32).wrapping_add(t1 as u32));
                let v1b = c.lw(v0 as u32);
                c.sw(entry as u32, v1b);
            }
            break;
        }
    }
    Ok(())
}

// --- RailMan_ctor. ----------------------------------------------------------------------------

/// `RailMan* RailMan_ctor(RailMan* self, int a1)` (0x003584f0): construct the sync process
/// (type 0x12), install the rail-manager vtable, clear both 128-entry tables, remember the
/// manager in `gp+0xf50`, and return whole `self`.
pub fn rail_man_ctor(c: &mut Cpu, this_full: u64, a1: u64, a3: u64) -> R<u64> {
    call_full(c, SYNC_PROCESS_CTOR, [this_full, a1, 0x12, a3, 0, 0, 0, 0])?;
    let this_lo = this_full as u32;
    c.sw(
        this_lo.wrapping_add(RAIL_VTABLE),
        sx(RAIL_MAN_VTABLE) as u64,
    );
    let mut addr = this_lo.wrapping_add(RAIL_TABLE);
    let mut v1: u32 = 0x7f;
    loop {
        c.sw(addr, u64::MAX);
        v1 = sx(v1.wrapping_sub(1)) as u32;
        let more = sx(v1) != u64::MAX;
        addr = addr.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0035_8528);
            }
        } else {
            break;
        }
    }
    let gp_lo = c.g[GP][0] as u32;
    c.sw(gp_lo.wrapping_add(GP_ACTIVE_RAIL_MAN), this_full);
    let mut addr = this_lo.wrapping_add(0x214);
    let mut v1: u32 = 0x7f;
    loop {
        c.sw(addr, u64::MAX);
        v1 = sx(v1.wrapping_sub(1)) as u32;
        let more = (sx(v1) as i64) >= 0;
        addr = addr.wrapping_sub(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0035_8558);
            }
        } else {
            break;
        }
    }
    Ok(this_full)
}

// --- RailMan_ctor_2. --------------------------------------------------------------------------

/// `RailMan* RailMan_ctor_2(RailMan* self, int bucket, Stream* data)` (0x00358588): construct
/// the sort-object base, install the vtable, clear the rail table, store `gp+0xf50`, read the
/// table through the stream's slot 2, and disable every live rail handle; returns whole `self`.
pub fn railman_ctor_2(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call_full(c, SYNC_PROCESS_CTOR_2, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    let this_lo = this_full as u32;
    c.sw(
        this_lo.wrapping_add(RAIL_VTABLE),
        sx(RAIL_MAN_VTABLE) as u64,
    );
    let mut addr = this_lo.wrapping_add(RAIL_TABLE);
    let mut v1: u32 = 0x7f;
    loop {
        c.sw(addr, u64::MAX);
        v1 = sx(v1.wrapping_sub(1)) as u32;
        let more = sx(v1) != u64::MAX;
        addr = addr.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0035_85d0);
            }
        } else {
            break;
        }
    }

    let stream_lo = a2 as u32;
    let vt = c.lw(stream_lo);
    let (delta, func) = read_slot(c, vt as u32, READ_SLOT);
    let adjusted = sx(stream_lo.wrapping_add(delta));
    let table_ptr = sx(this_lo.wrapping_add(RAIL_TABLE));
    let gp_lo = c.g[GP][0] as u32;
    c.sw(gp_lo.wrapping_add(GP_ACTIVE_RAIL_MAN), this_full);
    call_full(
        c,
        func as u32,
        [adjusted, table_ptr, 0x200, table_ptr, 0, 0, 0, 0],
    )?;

    let mut i: u64 = 0;
    let mut p: u64 = table_ptr;
    loop {
        let handle = c.lw(p as u32);
        if handle != u64::MAX {
            call_full(c, RAIL_MAN_DISABLE_RAIL, [this_full, i, 0, 0, 0, 0, 0, 0])?;
        }
        i = sx((i as u32).wrapping_add(1));
        let more = (i as i64) < RAIL_SLOTS as i64;
        p = sx((p as u32).wrapping_add(4));
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0035_8620);
            }
        } else {
            break;
        }
    }
    Ok(this_full)
}

// --- RailMan_dtor. ----------------------------------------------------------------------------

/// `void RailMan_dtor(RailMan* self, int flags)` (0x00358668): install the vtable, re-enable
/// every live rail slot, clear `gp+0xf50`, and call the sync-process destructor.
pub fn rail_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    c.sw(
        this_lo.wrapping_add(RAIL_VTABLE),
        sx(RAIL_MAN_VTABLE) as u64,
    );
    let mut i: u64 = 0;
    let mut p: u64 = sx(this_lo.wrapping_add(RAIL_TABLE));
    loop {
        let handle = c.lw(p as u32);
        if handle != u64::MAX {
            call_full(
                c,
                RAIL_MAN_ENABLE_RAIL,
                [this_full, sx(i as u32), 0, 0, 0, 0, 0, 0],
            )?;
        }
        i = sx((i as u32).wrapping_add(1));
        p = sx((p as u32).wrapping_add(4));
        let more = (i as i64) < RAIL_SLOTS as i64;
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0035_86a8);
            }
        } else {
            break;
        }
    }
    let gp_lo = c.g[GP][0] as u32;
    c.sw(gp_lo.wrapping_add(GP_ACTIVE_RAIL_MAN), 0);
    call_full(
        c,
        SYNC_PROCESS_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- RailMan_OnSectionUnload. -----------------------------------------------------------------

/// `void RailMan_OnSectionUnload(int kind)` (0x00358700): walk the active rail manager's
/// 128 slots and re-enable every live entry whose low kind byte equals the whole incoming
/// `kind`. The manager pointer is re-read from `gp+0xf50` at each back edge.
pub fn railman_on_section_unload(c: &mut Cpu, kind_full: u64) -> R<()> {
    let gp_lo = c.g[GP][0] as u32;
    let mut manager = c.lw(gp_lo.wrapping_add(GP_ACTIVE_RAIL_MAN));
    if manager != 0 {
        let mut i: u64 = 0;
        loop {
            let idx4 = sx((i as u32) << 2);
            let at = sx((idx4 as u32).wrapping_add(manager as u32));
            let id = c.lw((at as u32).wrapping_add(RAIL_TABLE));
            let dead = id == u64::MAX;
            let at2 = sx((manager as u32).wrapping_add(idx4 as u32));
            if !dead {
                let kind = c.lbu((at2 as u32).wrapping_add(RAIL_TABLE));
                if kind != kind_full {
                    i = sx((i as u32).wrapping_add(1));
                } else {
                    call_full(
                        c,
                        RAIL_MAN_ENABLE_RAIL,
                        [manager, sx(i as u32), 0, 0, 0, 0, 0, 0],
                    )?;
                    i = sx((i as u32).wrapping_add(1));
                }
            } else {
                i = sx((i as u32).wrapping_add(1));
            }
            let more = (i as i64) < RAIL_SLOTS as i64;
            manager = c.lw(gp_lo.wrapping_add(GP_ACTIVE_RAIL_MAN));
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x0035_8730);
                }
            } else {
                break;
            }
        }
    }
    Ok(())
}

// --- Shared by the rail spatial-hash functions. -------------------------------------------------

/// Call `target` with `a0..a3` (whole registers) and optionally `t0`; the other argument
/// registers are left as they are (the old bodies never set them for these callees).
fn call_args(c: &mut Cpu, target: u32, a: [u64; 4], t0: Option<u64>) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(a) {
        c.g[r][0] = v;
    }
    if let Some(t0) = t0 {
        c.g[T0][0] = t0;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The particle part a rail slot's reference id resolves to through the world's reference
/// tables (`func_002D1BD8`'s manager): null when the table or the entry is absent. The reads
/// are those of the old body, in order; a null part is read through as it is.
pub(crate) fn rail_ref_part(c: &mut Cpu, id: u32) -> R<u32> {
    let holder = call_full(c, WORLD_GET, [0; 8])? as u32;
    let manager = rd32(c, holder);
    let tables = rd32(c, manager.wrapping_add(WORLD_REF_TABLES));
    let table = rd32(c, tables.wrapping_add((id & 0xff) << 2));
    if table == 0 {
        return Ok(0);
    }
    let entries = rd32(c, table.wrapping_add(REF_TABLE_ENTRIES));
    let entry = rd32(c, entries.wrapping_add((id >> 8) << 2));
    let index = entry >> 8;
    Ok(if index != 0 { index << 2 } else { 0 })
}

/// The box (minimum and maximum corner, as float bits) of a particle node.
pub(crate) fn rail_node_box(c: &mut Cpu, node: u32) -> ([u32; 3], [u32; 3]) {
    let min = [0, 4, 8].map(|o| rd32(c, node.wrapping_add(RAIL_NODE_BOX_MIN + o)));
    let max = [0, 4, 8].map(|o| rd32(c, node.wrapping_add(RAIL_NODE_BOX_MAX + o)));
    (min, max)
}

/// The octant root of the spatial cell for the signs of the key's cell.
fn octant_root(cell: u32, key: Key) -> u32 {
    let mut root = cell;
    for (negative, stride) in [key.x < 0, key.y < 0, key.z < 0]
        .into_iter()
        .zip(CELL_ROOT_STRIDE)
    {
        if negative {
            root = root.wrapping_add(stride);
        }
    }
    root
}

/// Lend the key to one register-level call: a `with_frame` cell that this code fills.
fn lend_key(c: &mut Cpu, key: Key, f: impl FnOnce(&mut Cpu, u32) -> R<u64>) -> R<u64> {
    with_frame(c, 0x10, |c, cell| {
        c.sw(cell, key.level as u32 as u64);
        c.sw(cell.wrapping_add(4), key.x as u32 as u64);
        c.sw(cell.wrapping_add(8), key.y as u32 as u64);
        c.sw(cell.wrapping_add(0xc), key.z as u32 as u64);
        f(c, cell)
    })
}

/// Whether a root table holds nothing: its eight child links and three lists are all zero.
fn oct_table_empty(c: &mut Cpu, table: u32) -> bool {
    (0..ROOT_TABLE_WORDS).all(|i| rd32(c, table.wrapping_add(4 * i)) == 0)
}

/// The counter the old body bumps in the spatial cell before each key (`cell+0xa0`).
pub(crate) fn bump_cell_counter(c: &mut Cpu, cell: u32) {
    let at = cell.wrapping_add(CELL_COUNTER);
    let n = rd32(c, at);
    c.sw(at, n.wrapping_add(1) as u64);
}

const fn root_table_at(root: u32) -> u32 {
    root.wrapping_add(ROOT_TABLE)
}

/// `SpatialHash_Remove(root table, 2, node, key, root)` for the octant root the key picks in
/// the cell, then free the root's table when it is left empty (and clear the pointer). The
/// table pointer is read before the call and again after it, as the old body does.
pub(crate) fn remove_from_cell(c: &mut Cpu, cell: u32, node: u32, key: Key) -> R<()> {
    let root = octant_root(cell, key);
    let table = rd32(c, root_table_at(root));
    lend_key(c, key, |c, cell_key| {
        call_args(
            c,
            SPATIAL_HASH_REMOVE,
            [sx(table), 2, sx(node), sx(cell_key)],
            Some(sx(root)),
        )
    })?;
    let table = rd32(c, root_table_at(root));
    if oct_table_empty(c, table) {
        call_args(c, BUILTIN_DELETE, [sx(table), 0, 0, 0], None)?;
        c.sw(root_table_at(root), 0);
    }
    Ok(())
}

// --- RailMan_EnableRail. -----------------------------------------------------------------------

/// `void cRailManNode::enableRail(int idx)` (0x00358998): put every particle node of the rail
/// slot's part into the world's spatial hash (the key of the node's box, in the octant root the
/// key's signs pick), then free the slot (`-1`). The keys are Rust values
/// (`spatial_key_from_aabb_value`); the key lent to `SpatialHash_Insert` is a one-call cell.
/// The count word is re-read after every insertion, as the old loop does. Not reproduced: the
/// stale `v0` (all ones) the old body leaves.
pub fn rail_man_enable_rail(c: &mut Cpu, this_full: u64, idx_full: u64) -> R<()> {
    let this = this_full as u32;
    let slot = this
        .wrapping_add((idx_full as u32).wrapping_shl(2))
        .wrapping_add(RAIL_TABLE);
    let id = rd32(c, slot);
    let part = rail_ref_part(c, id)?;
    let count = c.lw(part.wrapping_add(RAIL_PART_COUNT)) as i64;
    let mut node = rd32(c, part.wrapping_add(RAIL_PART_FIRST));
    if count > 0 {
        let mut done: u32 = 0;
        loop {
            done = done.wrapping_add(1);
            let (min, max) = rail_node_box(c, node);
            let cell = call_full(c, WORLD_CELL_GET, [0; 8])? as u32;
            let key = spatial_key_from_aabb_value(c, min, max)?;
            let root = octant_root(cell, key);
            lend_key(c, key, |c, cell_key| {
                call_args(
                    c,
                    SPATIAL_HASH_INSERT,
                    [sx(root), 2, sx(node), sx(cell_key)],
                    None,
                )
            })?;
            let count = c.lw(part.wrapping_add(RAIL_PART_COUNT)) as i64;
            node = rd32(c, node.wrapping_add(RAIL_NODE_NEXT));
            if !((sx(done) as i64) < count) {
                break;
            }
        }
    }
    c.sw(slot, 0xffff_ffff);
    Ok(())
}

// --- RailMan_Save. ----------------------------------------------------------------------------

/// `void RailMan_Save(RailMan* self, Stream* stream)` (0x00358c30): save the sync process and
/// write the 0x200-byte rail table at `self + 0x18` through the stream's slot 1.
pub fn rail_man_save(c: &mut Cpu, this_full: u64, stream_full: u64, a2: u64, a3: u64) -> R<()> {
    let this_lo = this_full as u32;
    call_full(
        c,
        SYNC_PROCESS_SAVE,
        [this_full, stream_full, a2, a3, 0, 0, 0, 0],
    )?;
    let src = sx(this_lo.wrapping_add(RAIL_TABLE)) as u64;
    stream_write_slot(c, stream_full, src, 0x200)?;
    Ok(())
}

// --- AnimCombo_ctor_2. ------------------------------------------------------------------------

/// `AnimCombo* AnimCombo_ctor_2(AnimCombo* self, void* a1, Stream* data)` (0x00358db0):
/// construct the embedded anim object, install the combo vtable, run the stream's slot-2
/// read into `self` (`a1 = self`, `a2 = 0x18`), allocate the snapshot array from the bone
/// count at `self + 0x74` (0x40 bytes per bone), store it at `self + 0x84`, snapshot the
/// matrices, and return whole `self`.
pub fn anim_combo_ctor_2(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let this_lo = this_full as u32;
    call_full(
        c,
        ANIM_OBJECT_CTOR_2,
        [
            sx(this_lo.wrapping_add(AC_ANIM_OBJECT)),
            a1,
            a2,
            a3,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(
        this_lo.wrapping_add(AC_VTABLE),
        sx(ANIM_COMBO_VTABLE) as u64,
    );
    let stream_lo = a2 as u32;
    let vt = c.lw(stream_lo);
    let (delta, func) = read_slot(c, vt as u32, READ_SLOT);
    let adjusted = sx(stream_lo.wrapping_add(delta));
    call_full(c, func as u32, [adjusted, this_full, 0x18, 0, 0, 0, 0, 0])?;
    let count = c.lw(this_lo.wrapping_add(AC_BONE_COUNT));
    let size = sx((count as u32) << 6) as u64;
    let alloc = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            SNAPSHOT_ALLOC_TAG,
            SNAPSHOT_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this_lo.wrapping_add(AC_SNAPSHOT), alloc);
    call_full(c, ANIM_COMBO_SNAPSHOT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- AnimCombo_dtor. --------------------------------------------------------------------------

/// `void AnimCombo_dtor(AnimCombo* self, int flags)` (0x00358e50): install the combo vtable,
/// free the snapshot array when present, destruct the embedded anim object, and delete `self`
/// when bit 0 of the whole incoming `flags` is set.
pub fn anim_combo_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    c.sw(
        this_lo.wrapping_add(AC_VTABLE),
        sx(ANIM_COMBO_VTABLE) as u64,
    );
    let buf = c.lw(this_lo.wrapping_add(AC_SNAPSHOT));
    if buf != 0 {
        call_full(c, EA_MEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(
        c,
        ANIM_OBJECT_DTOR,
        [
            sx(this_lo.wrapping_add(AC_ANIM_OBJECT)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- AnimCombo_v42. ---------------------------------------------------------------------------

/// `void AnimCombo_v42(SubObj* sub, void* out)` (0x00358f90): call `ModObj_v42(sub + 0x48,
/// out)` (forwarding the whole incoming `a2`/`a3`) and copy the constant quad at `0x4ff120` to
/// `out + 0x20` and `out + 0x30`, re-reading the source for the second copy.
pub fn anim_combo_v42(c: &mut Cpu, this_full: u64, out_full: u64, a2: u64, a3: u64) -> R<()> {
    let this_lo = this_full as u32;
    call_full(
        c,
        MOD_OBJ_V42,
        [sx(this_lo.wrapping_add(0x48)), out_full, a2, a3, 0, 0, 0, 0],
    )?;
    let out_lo = out_full as u32;
    let q = rdq(c, DEFAULT_QUAD);
    wrq(c, out_lo.wrapping_add(0x20), q);
    let q = rdq(c, DEFAULT_QUAD);
    wrq(c, out_lo.wrapping_add(0x30), q);
    Ok(())
}

// --- AnimCombo_v36. ---------------------------------------------------------------------------

/// `void AnimCombo_v36(AnimCombo* self, int msg)` (0x00358fd0): on the whole-64-bit message
/// `0x82`, when the flag at `+0x14` is clear copy `+0x38 -> +0x10`, snapshot matrices, set the
/// flag and copy `+0x08 -> +0x04`; otherwise forward to the embedded anim object.
pub fn anim_combo_v36(c: &mut Cpu, this_full: u64, msg_full: u64, a2: u64, a3: u64) -> R<()> {
    let this_lo = this_full as u32;
    if msg_full != 0x82 {
        call_full(
            c,
            ANIM_OBJECT_V36,
            [
                sx(this_lo.wrapping_add(AC_ANIM_OBJECT)),
                msg_full,
                a2,
                a3,
                0,
                0,
                0,
                0,
            ],
        )?;
        return Ok(());
    }
    let flag = c.lhu(this_lo.wrapping_add(AC_FLAG));
    if flag != 0 {
        return Ok(());
    }
    let f = rd32(c, this_lo.wrapping_add(AC_F38));
    c.sw(this_lo.wrapping_add(AC_F10), f as u64);
    call_full(c, ANIM_COMBO_SNAPSHOT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let f = rd32(c, this_lo.wrapping_add(AC_F8));
    c.sb(this_lo.wrapping_add(AC_FLAG), 1);
    c.sw(this_lo.wrapping_add(AC_F4), f as u64);
    Ok(())
}

// --- AnimCombo_SnapshotMatrices. --------------------------------------------------------------

/// `void AnimCombo_SnapshotMatrices(AnimCombo* self)` (0x00359030): for each part of the
/// instance's model that has info, copy the 0x40-byte bone matrix at `src_base + n*0xd0 +
/// 0x90` into `self->snap + copy_index*0x40`. Publishes the final VF1..VF4 quad state.
pub fn anim_combo_snapshot_matrices(c: &mut Cpu, this_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    if (c.lw(this_lo.wrapping_add(AC_BONE_COUNT)) as i64) <= 0 {
        return Ok(());
    }
    let inst = c.lw(this_lo.wrapping_add(AC_INSTANCE));
    let model = c.lw((inst as u32).wrapping_add(INST_MODEL));
    let part_count = c.lw((model as u32).wrapping_add(MODEL_PART_COUNT));
    let mut parts = c.lw((model as u32).wrapping_add(MODEL_PARTS));
    if (part_count as i64) <= 0 {
        return Ok(());
    }
    let mut src_off: u64 = 0;
    let mut copied: u64 = 0;
    let mut i: u64 = 0;
    loop {
        let info = c.lw((parts as u32).wrapping_add(PART_INFO));
        let v1 = sx((copied as u32) << 6);
        if info != 0 {
            let base = c.lw(this_lo.wrapping_add(AC_SRC_BASE));
            let snap = c.lw(this_lo.wrapping_add(AC_SNAPSHOT));
            let src = sx((src_off as u32).wrapping_add(base as u32));
            let dst = sx((v1 as u32).wrapping_add(snap as u32));
            let src = sx((src as u32).wrapping_add(SRC_MAT_OFFSET));
            copy_matrix_quads(c, src as u32, dst as u32);
            src_off = sx((src_off as u32).wrapping_add(SRC_BONE_STRIDE));
            copied = sx((copied as u32).wrapping_add(1));
        }
        let count = c.lw((model as u32).wrapping_add(MODEL_PART_COUNT));
        i = sx((i as u32).wrapping_add(1));
        let more = (i as i64) < (count as i64);
        parts = sx((parts as u32).wrapping_add(PART_STRIDE));
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0035_9060);
            }
        } else {
            break;
        }
    }
    Ok(())
}

// --- AnimCombo_Kill. --------------------------------------------------------------------------

/// `void AnimCombo_Kill(AnimCombo* self)` (0x003590c8): kill the `WorldObj` at `self + 0x48`
/// unless the alive byte at `self + 0x15` is nonzero.
pub fn anim_combo_kill(c: &mut Cpu, this_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    if c.lb(this_lo.wrapping_add(0x15)) != 0 {
        return Ok(());
    }
    call_full(
        c,
        WORLD_OBJ_KILL,
        [sx(this_lo.wrapping_add(0x48)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- AnimCombo_Save. --------------------------------------------------------------------------

/// `void AnimCombo_Save(AnimCombo* self, Stream* stream)` (0x003590f0): save the embedded
/// anim object at `self + 0x18`, then write `self` (0x18 bytes) through the stream's slot 1.
pub fn anim_combo_save(c: &mut Cpu, this_full: u64, stream_full: u64, a2: u64, a3: u64) -> R<()> {
    let this_lo = this_full as u32;
    call_full(
        c,
        ANIM_OBJECT_SAVE,
        [
            sx(this_lo.wrapping_add(AC_ANIM_OBJECT)),
            stream_full,
            a2,
            a3,
            0,
            0,
            0,
            0,
        ],
    )?;
    stream_write_slot(c, stream_full, this_full, 0x18)?;
    Ok(())
}

// --- AnimDelta_ctor. --------------------------------------------------------------------------

/// `AnimDelta* AnimDelta_ctor(AnimDelta* self, int a, int b, int c)` (0x00359228): construct
/// the anim object as `(self, a, 2, b, c)` (fifth argument in `t0`), install the delta vtable,
/// clear the delta value and `+4`, and return whole `self`.
pub fn anim_delta_ctor(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call_full(c, ANIM_OBJECT_CTOR, [this_full, a1, 2, a2, a3, 0, 0, 0])?;
    let this_lo = this_full as u32;
    c.sw(this_lo.wrapping_add(DELTA_VALUE), 0);
    c.sw(
        this_lo.wrapping_add(DELTA_VTABLE),
        sx(ANIM_DELTA_VTABLE) as u64,
    );
    c.sw(this_lo.wrapping_add(DELTA_FIELD4), 0);
    Ok(this_full)
}

// --- AnimDelta_v36. ---------------------------------------------------------------------------

/// `void AnimDelta_v36(AnimDelta* self, int id, float v)` (0x003593d0): for whole-64-bit id
/// `0x8c`, add `v * *(gp-0x2a68)` to `self + 0x6c`; otherwise forward to the anim object.
pub fn anim_delta_v36(
    c: &mut Cpu,
    this_full: u64,
    id_full: u64,
    v: FpuF32,
    a2: u64,
    a3: u64,
) -> R<()> {
    if id_full != 0x8c {
        c.f[12] = v.0;
        call_full(c, ANIM_OBJECT_V36, [this_full, id_full, a2, a3, 0, 0, 0, 0])?;
        return Ok(());
    }
    let this_lo = this_full as u32;
    let gp_lo = c.g[GP][0] as u32;
    let delta = FpuF32(rd32(c, gp_lo.wrapping_sub(GP_DELTA_STEP)));
    let cur = FpuF32(rd32(c, this_lo.wrapping_add(DELTA_VALUE)));
    let prod = v * delta;
    let res = cur + prod;
    c.sw(this_lo.wrapping_add(DELTA_VALUE), res.0 as u64);
    Ok(())
}

// --- AnimDelta_Save. --------------------------------------------------------------------------

/// `void AnimDelta_Save(AnimDelta* self, Stream* stream)` (0x00359410): save the anim object,
/// then write the 4-byte delta value at `self + 0x6c` through the stream's slot 1.
pub fn anim_delta_save(c: &mut Cpu, this_full: u64, stream_full: u64, a2: u64, a3: u64) -> R<()> {
    let this_lo = this_full as u32;
    call_full(
        c,
        ANIM_OBJECT_SAVE,
        [this_full, stream_full, a2, a3, 0, 0, 0, 0],
    )?;
    let src = sx(this_lo.wrapping_add(DELTA_VALUE)) as u64;
    stream_write_slot(c, stream_full, src, 4)?;
    Ok(())
}

// --- MultiParticle_EmitAtInstances. -----------------------------------------------------------

/// Resolve one world handle from `refs[i]` to the instance pointer the old body computes.
fn resolve_instance(c: &mut Cpu, world: u32, refs: u32, i: u32) -> u32 {
    let tables = c.lw(world.wrapping_add(WORLD_TABLES)) as u32;
    let handle = c.lw(refs.wrapping_add(i.wrapping_mul(4)));
    let slot = (handle as u32) >> 8;
    let table = c.lw(tables.wrapping_add(TABLES_SLOTS)) as u32;
    let entry_at = ((handle as u32 & 0xff) << 2).wrapping_add(table);
    let entry = c.lw(entry_at);
    if entry == 0 {
        return 0;
    }
    let entry = entry as u32;
    let slots = c.lw(entry.wrapping_add(ENTRY_SLOTS)) as u32;
    let word = c.lw(slots.wrapping_add(slot << 2));
    let index = (word as u32) >> 8;
    if index == 0 { 0 } else { sx(index << 2) as u32 }
}

/// `void MultiParticle_EmitAtInstances(MultiParticle* self)` (0x00358260): for each world
/// instance reference, resolve the live instance, offset the emit box by its position, build
/// `position + center`, and call `Emitter_RenderAt(desc, &box, &pos_plus_center)`.
pub fn multi_particle_emit_at_instances(c: &mut Cpu, this_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    // The header fields, taken once: the box/centre do not change while
    // emitting; only the count is re-read, because the render call can
    // change the instance list.
    let (items, box_min, box_max, center, desc) = c.read_object::<MultiParticle, _>(this_lo, |p| {
        (p.items, p.box_min, p.box_max, p.center, p.desc)
    });
    let count = c.read_object::<MultiParticle, _>(this_lo, |p| p.count);
    if count <= 0 {
        return Ok(());
    }
    with_frame(c, 0x80, |c, frame| {
        let mut i: u64 = 0;
        loop {
            let world = call_full(c, WORLD_GET, [0; 8])?;
            let refs = items;
            let instance = resolve_instance(c, world as u32, refs, i as u32);
            if instance != 0 {
                let min_q = quad_words(box_min);
                let max_q = quad_words(box_max);
                wrq(c, frame, min_q);
                wrq(c, frame.wrapping_add(0x10), max_q);
                let a2 = sx(frame.wrapping_add(0x20)) as u64;

                let pos1 = rdq(c, instance.wrapping_add(INSTANCE_POS));
                wrq(c, frame.wrapping_add(0x20), pos1);
                let min_q = rdq(c, frame);
                let pos_q = rdq(c, frame.wrapping_add(0x20));
                let min_sum = vu_add_3_4_5(c, min_q, pos_q);
                wrq(c, frame, min_sum);

                let pos2 = rdq(c, instance.wrapping_add(INSTANCE_POS));
                wrq(c, frame.wrapping_add(0x20), pos2);
                let max_q = rdq(c, frame.wrapping_add(0x10));
                let pos_q = rdq(c, frame.wrapping_add(0x20));
                let max_sum = vu_add_3_4_5(c, max_q, pos_q);
                wrq(c, frame.wrapping_add(0x10), max_sum);

                let pos3 = rdq(c, instance.wrapping_add(INSTANCE_POS));
                wrq(c, frame.wrapping_add(0x30), pos3);
                let center = quad_words(center);
                let pos_q = rdq(c, frame.wrapping_add(0x30));
                let center_sum = vu_add_3_4_5(c, pos_q, center);
                wrq(c, frame.wrapping_add(0x40), center_sum);

                let result_q = rdq(c, frame.wrapping_add(0x40));
                wrq(c, frame.wrapping_add(0x20), result_q);
                call_full(
                    c,
                    EMITTER_RENDER_AT,
                    [sx(desc), sx(frame) as u64, a2, 0, 0, 0, 0, 0],
                )?;
            }
            let count = sx(c.read_object::<MultiParticle, _>(this_lo, |p| p.count) as u32);
            i = sx((i as u32).wrapping_add(1));
            let more = (i as i64) < (count as i64);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_8280);
            }
        }
        Ok(())
    })
}

// --- MultiParticle_Save. ----------------------------------------------------------------------

/// `void MultiParticle_Save(MultiParticle* self, Stream* stream)` (0x00358380): write the
/// object header word, item count, template (0xd8), emitter save, origin (0x10), bounds (0x20)
/// and, for a positive count, the item array (`count << 2` bytes) through the stream's slot 1.
pub fn multi_particle_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    // The stream reads this block's bytes (header, count, origin, bounds)
    // by address: release the typed object first so they are in RAM.
    c.release_object(this_lo);
    stream_write_slot(c, stream_full, this_full, 4)?;
    stream_write_slot(c, stream_full, sx(this_lo.wrapping_add(MP_COUNT)) as u64, 4)?;
    let template = c.read_object::<MultiParticle, _>(this_lo, |p| p.data);
    stream_write_slot(c, stream_full, sx(template), 0xd8)?;
    let emitter = c.read_object::<MultiParticle, _>(this_lo, |p| p.desc);
    call_full(
        c,
        EMITTER_SAVE,
        [sx(emitter), stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    stream_write_slot(
        c,
        stream_full,
        sx(this_lo.wrapping_add(MP_CENTER)) as u64,
        0x10,
    )?;
    stream_write_slot(
        c,
        stream_full,
        sx(this_lo.wrapping_add(MP_BOX_MIN)) as u64,
        0x20,
    )?;
    let (count, items) = c.read_object::<MultiParticle, _>(this_lo, |p| (p.count, p.items));
    let size = sx((count as u32) << 2) as u64;
    if count > 0 {
        stream_write_slot(c, stream_full, sx(items), size)?;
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

fn a_multi_particle_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_multi_particle_remove_section_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_remove_section_instances(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_particle_add_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_add_instance(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_particle_remove_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_remove_instance(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rail_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_man_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_railman_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = railman_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_rail_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_railman_on_section_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = railman_on_section_unload(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_rail_man_enable_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_man_enable_rail(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rail_man_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_man_save(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_anim_combo_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_anim_combo_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_combo_v42(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_v42(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_anim_combo_v36(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_v36(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_anim_combo_snapshot_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_snapshot_matrices(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_anim_combo_kill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_kill(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_anim_combo_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_save(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_anim_delta_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_delta_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_anim_delta_v36(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_delta_v36(
        c,
        arg64(c, 0),
        arg64(c, 1),
        farg(c, 0),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_void(c, ra, r);
}

fn a_anim_delta_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_delta_save(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_multi_particle_emit_at_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_emit_at_instances(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_multi_particle_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_8120, a_multi_particle_update, "MultiParticle_Update"),
    (
        0x0035_8140,
        a_multi_particle_remove_section_instances,
        "MultiParticle_RemoveSectionInstances",
    ),
    (
        0x0035_81b8,
        a_multi_particle_add_instance,
        "MultiParticle_AddInstance",
    ),
    (
        0x0035_81f0,
        a_multi_particle_remove_instance,
        "MultiParticle_RemoveInstance",
    ),
    (0x0035_84f0, a_rail_man_ctor, "RailMan_ctor"),
    (0x0035_8588, a_railman_ctor_2, "RailMan_ctor_2"),
    (0x0035_8668, a_rail_man_dtor, "RailMan_dtor"),
    (
        0x0035_8700,
        a_railman_on_section_unload,
        "RailMan_OnSectionUnload",
    ),
    (0x0035_8998, a_rail_man_enable_rail, "RailMan_EnableRail"),
    (0x0035_8c30, a_rail_man_save, "RailMan_Save"),
    (0x0035_8db0, a_anim_combo_ctor_2, "AnimCombo_ctor_2"),
    (0x0035_8e50, a_anim_combo_dtor, "AnimCombo_dtor"),
    (0x0035_8f90, a_anim_combo_v42, "AnimCombo_v42"),
    (0x0035_8fd0, a_anim_combo_v36, "AnimCombo_v36"),
    (
        0x0035_9030,
        a_anim_combo_snapshot_matrices,
        "AnimCombo_SnapshotMatrices",
    ),
    (0x0035_90c8, a_anim_combo_kill, "AnimCombo_Kill"),
    (0x0035_90f0, a_anim_combo_save, "AnimCombo_Save"),
    (0x0035_9228, a_anim_delta_ctor, "AnimDelta_ctor"),
    (0x0035_93d0, a_anim_delta_v36, "AnimDelta_v36"),
    (0x0035_9410, a_anim_delta_save, "AnimDelta_Save"),
    (
        0x0035_8260,
        a_multi_particle_emit_at_instances,
        "MultiParticle_EmitAtInstances",
    ),
    (0x0035_8380, a_multi_particle_save, "MultiParticle_Save"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2d00;
    const MAGIC: u32 = 0x5e22_0021;

    // Private fixture range for this module.
    const FIX: u32 = DATA + 0x6_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x400;
    const READ_SRC: u32 = FIX + 0x8000;

    // `MultiParticle` fields.
    const MP_CAPACITY: u32 = 0x00;
    const MP_TEMPLATE: u32 = 0x08;
    const MP_ITEMS: u32 = 0x0c;
    const MP_DESC: u32 = 0x10;
    const MP_BOX_MAX: u32 = 0x30;

    const CFG_WORLD_RET: u32 = 0x00;
    const CFG_ALLOC_RET: u32 = 0x08;
    const CFG_WRITE_RET: u32 = 0x10;
    const CFG_RENDER_RET: u32 = 0x18;
    const CFG_RENDER_COUNT: u32 = 0x20;
    const CFG_MUT_ADDR: u32 = 0x28;
    const CFG_MUT_VAL: u32 = 0x2c;
    const CFG_MUT_STREAM: u32 = 0x30;
    const CFG_MUT_VT: u32 = 0x34;
    const CFG_ACTIVE_NEXT: u32 = 0x38;
    const CFG_READ_CURSOR: u32 = 0x40;
    const CFG_CELL_RET: u32 = 0x48;
    /// Where the stream's `Write` keeps its next payload (0: nowhere).
    const CFG_SAVED: u32 = 0x50;

    /// The payloads of a save, and the particle it saves.
    const SAVED: u32 = FIX + 0x9000;
    const SAVED_PARTICLE: u32 = FIX + 0x1000;

    const REPLAY_WRITE: u32 = 0x0026_e9d0;
    const REPLAY_READ: u32 = 0x0026_ea20;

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
        put64(c, RESULT, 0);
        for i in 0..0x80u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x100u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn mutate_stream(c: &mut Cpu) {
        let new_vt = put_get(c, CFG + CFG_MUT_VT);
        if new_vt != 0 {
            let stream = put_get(c, CFG + CFG_MUT_STREAM);
            if stream != 0 {
                put32(c, stream, new_vt);
            }
            put32(c, CFG + CFG_MUT_VT, 0);
        }
    }

    fn mutate_word(c: &mut Cpu) {
        let addr = put_get(c, CFG + CFG_MUT_ADDR);
        if addr != 0 {
            let val = put_get(c, CFG + CFG_MUT_VAL);
            // The count of a live particle changes there alone: its block stays stale.
            match c.live_object::<MultiParticle>(addr.wrapping_sub(MP_COUNT)) {
                Some(particle) => particle.count = val as i32,
                None => put32(c, addr, val),
            }
            put32(c, CFG + CFG_MUT_ADDR, 0);
        }
    }

    fn put_get(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_emitter_update s12 OVERRIDE_00370788 f_00370788__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_WORLD_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_replay_write s07 OVERRIDE_0026E9D0 f_0026e9d0__generated |c| {
            let at = c.bus.read32(CFG + CFG_SAVED);
            if at != 0 {
                let live = c.live_object::<MultiParticle>(SAVED_PARTICLE).is_some();
                assert!(!live, "the stream reads the bytes of a live particle");
                let len = c.g[A2][0] as u32;
                let payload = c.bus.read_bytes(c.g[A1][0] as u32, len as usize);
                c.bus.write_bytes(at, &payload);
                c.bus.write32(CFG + CFG_SAVED, at + len);
                // Each write moves the template and the emitter: the save reads them when it uses
                // them.
                c.with_view::<MultiParticle, _>(SAVED_PARTICLE, |p| {
                    p.data += 0x10;
                    p.desc += 0x10;
                });
            }
            mutate_stream(c);
            c.g[V0][0] = c.bus.read64(CFG + CFG_WRITE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_replay_read s07 OVERRIDE_0026EA20 f_0026ea20__generated |c| {
            let dst = c.g[A1][0] as u32;
            let len = c.g[A2][0] as u32;
            let at = c.bus.read32(CFG + CFG_READ_CURSOR);
            for i in 0..len {
                let b = c.bus.read8(READ_SRC.wrapping_add(at).wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
            c.bus.write32(CFG + CFG_READ_CURSOR, at.wrapping_add(len));
            c.g[V0][0] = sx(at.wrapping_add(len)) as u64;
            c.pc = c.g[RA][0] as u32;
        };
        fake_emitter_render_at s12 OVERRIDE_00370888 f_00370888__generated |c| {
            let box_ptr = c.g[A1][0] as u32;
            let center = c.g[A2][0] as u32;
            let idx = c.bus.read32(CFG + CFG_RENDER_COUNT);
            if idx < 16 {
                let base = JOURNAL + idx * 0x40;
                for i in 0..8u32 {
                    let w = c.bus.read32(box_ptr.wrapping_add(4 * i));
                    c.bus.write32(base.wrapping_add(4 * i), w);
                }
                for i in 0..4u32 {
                    let w = c.bus.read32(center.wrapping_add(4 * i));
                    c.bus.write32(base.wrapping_add(0x20 + 4 * i), w);
                }
            }
            c.bus.write32(CFG + CFG_RENDER_COUNT, idx.wrapping_add(1));
            mutate_word(c);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RENDER_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_emitter_save s12 OVERRIDE_00370AA8 f_00370aa8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sync_process_ctor s11 OVERRIDE_00354850 f_00354850__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sync_process_ctor_2 s11 OVERRIDE_003548C0 f_003548c0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sync_process_dtor s11 OVERRIDE_00354920 f_00354920__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sync_process_save s11 OVERRIDE_00354980 f_00354980__generated |c| {
            mutate_stream(c);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_enable s11 OVERRIDE_00358998 f_00358998__generated |c| {
            let next = c.bus.read32(CFG + CFG_ACTIVE_NEXT);
            if next != 0 {
                c.bus.write32(GAME_GP.wrapping_add(GP_ACTIVE_RAIL_MAN), next);
                c.bus.write32(CFG + CFG_ACTIVE_NEXT, 0);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_disable s11 OVERRIDE_00358780 f_00358780__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_ctor s11 OVERRIDE_00341AA0 f_00341aa0__generated |c| {
            let this = c.g[A0][0] as u32;
            c.bus.write64(JOURNAL + 0x300, c.g[T0][0]);
            c.bus.write32(this.wrapping_add(DELTA_VALUE), 0xdead_0001);
            c.bus.write32(this.wrapping_add(DELTA_VTABLE), 0xdead_0002);
            c.bus.write32(this.wrapping_add(DELTA_FIELD4), 0xdead_0003);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_ctor_2 s11 OVERRIDE_00341C80 f_00341c80__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_dtor s11 OVERRIDE_00341CF0 f_00341cf0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_v36 s11 OVERRIDE_00341FE8 f_00341fe8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_save s11 OVERRIDE_00342150 f_00342150__generated |c| {
            mutate_stream(c);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_obj_kill s11 OVERRIDE_0034FD90 f_0034fd90__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mod_obj_v42 s11 OVERRIDE_00356AE0 f_00356ae0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_combo_snapshot s11 OVERRIDE_00359030 f_00359030__generated |c| {
            mutate_word(c);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_operator_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_cell_get s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
            c.g[V0][0] = sx(c.bus.read32(CFG + CFG_CELL_RET));
            c.pc = c.g[RA][0] as u32;
        };
        fake_findkey s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            // The real `SpatialKey_FromAABB`, folded: the typed side takes the key from its
            // owned-result core (proven against the generated body in the intersect crate).
            fakes::fold(c, ssx3_ee::s10::f_00328f28__generated)
        };
        fake_hash_insert s10 OVERRIDE_00328C20 f_00328c20__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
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

    // --- MultiParticle_Update. ----------------------------------------------------------------
    // Straight line: one call to 0x370788 with the sign-extended system pointer at `self+0x10`
    // and f12 loaded from `gp-0x2a80` (edge float bits).

    pair_void!(
        old_mp_update,
        new_mp_update,
        |c: &mut Cpu| {
            c.release_object(FIX + 0x1000);
            ssx3_ee::s11::f_00358120__generated(c)
        },
        a_multi_particle_update
    );

    #[test]
    fn multi_particle_update_boundary() {
        fakes::boundary(old_mp_update, new_mp_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8120);
            let this = FIX + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            let system = match seed % 4 {
                0 => 0u32,
                1 => 0x8000_2000,
                2 => FIX + 0x1200,
                _ => r.next_u32() & !3,
            };
            put32(c, this + MP_DESC, system);
            adopt_stale::<MultiParticle>(c, this);
            put32(c, GAME_GP.wrapping_sub(GP_FRAME_STEP), r.edge_f32());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MultiParticle_RemoveSectionInstances. ------------------------------------------------
    // Branches: count <= 0 (skip), positive count; key with high junk (whole compare never
    // matches a byte); match at even/odd positions with swap-to-last and tail `0xffffffff`
    // stores; no match full walk.

    pair_void!(
        old_mp_remove_section,
        new_mp_remove_section,
        |c: &mut Cpu| {
            c.release_object(FIX + 0x2000);
            ssx3_ee::s11::f_00358140__generated(c)
        },
        a_multi_particle_remove_section_instances
    );

    #[test]
    fn multi_particle_remove_section_instances_boundary() {
        fakes::boundary_mapped(
            old_mp_remove_section,
            new_mp_remove_section,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_8140);
                let this = FIX + 0x2000;
                let entries = FIX + 0x2400;
                fill(c, &mut r, this, 0x20 / 4);
                fill(c, &mut r, entries, 0x80 / 4);
                let count = match seed % 6 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 4,
                    _ => (seed % 7) as i32,
                };
                let n = count.max(0).min(8) as u32;
                let target = (seed % 3) as u8;
                let key = if seed % 5 == 0 {
                    (target as u64) | 0x0000_0001_0000_0000
                } else {
                    target as u64
                };
                let mode = (seed / 6) % 3;
                for i in 0..n {
                    let b = match mode {
                        0 => {
                            if i % 2 == 0 {
                                target
                            } else {
                                target.wrapping_add(1)
                            }
                        }
                        1 => target.wrapping_add(1),
                        _ => target,
                    };
                    c.bus.write8(entries + i, b);
                }
                put32(c, this + MP_COUNT, count as u32);
                put32(c, this + MP_ITEMS, entries);
                adopt_stale::<MultiParticle>(c, this);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = key;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MultiParticle_AddInstance. -----------------------------------------------------------
    // Branches: signed 64-bit count < capacity (store item at items + count*4 and bump count)
    // and count >= capacity (no write), including equal, negative and wrap-adjacent words.

    pair_void!(
        old_mp_add_instance,
        new_mp_add_instance,
        |c: &mut Cpu| {
            c.release_object(FIX + 0x2000);
            ssx3_ee::s11::f_003581b8__generated(c)
        },
        a_multi_particle_add_instance
    );

    #[test]
    fn multi_particle_add_instance_boundary() {
        fakes::boundary_mapped(
            old_mp_add_instance,
            new_mp_add_instance,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_81b8);
                let this = FIX + 0x2000;
                let items = FIX + 0x2400;
                fill(c, &mut r, this, 0x20 / 4);
                fill(c, &mut r, items, 0x80 / 4);
                let cases: [(i32, i32); 10] = [
                    (4, 0),
                    (4, 3),
                    (4, 4),
                    (4, 5),
                    (0, 0),
                    (0, 1),
                    (-1, -2),
                    (-1, 0),
                    (0, -1),
                    (3, -1),
                ];
                let (cap, count) = cases[(seed % cases.len() as u32) as usize];
                put32(c, this + MP_CAPACITY, cap as u32);
                put32(c, this + MP_COUNT, count as u32);
                put32(c, this + MP_ITEMS, items);
                adopt_stale::<MultiParticle>(c, this);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MultiParticle_RemoveInstance. --------------------------------------------------------
    // Branches: count <= 0, no match, match at first/middle/last (swap with last vs tail -1),
    // whole 64-bit key mismatch with high junk and negative sign-extended entries.

    pair_void!(
        old_mp_remove_instance,
        new_mp_remove_instance,
        |c: &mut Cpu| {
            c.release_object(FIX + 0x2000);
            ssx3_ee::s11::f_003581f0__generated(c)
        },
        a_multi_particle_remove_instance
    );

    #[test]
    fn multi_particle_remove_instance_boundary() {
        fakes::boundary_mapped(
            old_mp_remove_instance,
            new_mp_remove_instance,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_81f0);
                let this = FIX + 0x2000;
                let entries = FIX + 0x2400;
                fill(c, &mut r, this, 0x20 / 4);
                fill(c, &mut r, entries, 0x80 / 4);
                let count = match seed % 6 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (seed % 5) as i32,
                };
                let n = count.max(0).min(4) as u32;
                let mut words = [0u32; 4];
                for i in 0..n {
                    words[i as usize] = match (seed / 4 + i) % 3 {
                        0 => 0x100 + i,
                        1 => 0xffff_fffe,
                        _ => r.next_u32(),
                    };
                    put32(c, entries + 4 * i, words[i as usize]);
                }
                let key_full = match seed % 5 {
                    0 if n > 0 => sx(words[0]),
                    1 if n > 0 => sx(words[(n - 1) as usize]),
                    2 if n > 0 => sx(words[0]) | (1u64 << 40),
                    3 => 0x0000_0001_0000_0000u64,
                    _ if n > 0 => sx(words[((seed / 5) % n) as usize]),
                    _ => 0x1234u64,
                };
                put32(c, this + MP_COUNT, count as u32);
                put32(c, this + MP_ITEMS, entries);
                adopt_stale::<MultiParticle>(c, this);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = key_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RailMan_ctor. ------------------------------------------------------------------------
    // Straight fixed 128+128 clear loops; one SyncProcess_ctor call with a1/a3 whole lanes and
    // a2=0x12; vtable store, gp+0xf50 store, whole-64 return. Event back edges not due at 60 Hz.

    pair_u64!(
        old_rail_man_ctor,
        new_rail_man_ctor,
        ssx3_ee::s11::f_003584f0__generated,
        a_rail_man_ctor
    );

    #[test]
    fn rail_man_ctor_boundary() {
        fakes::boundary(old_rail_man_ctor, new_rail_man_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_84f0);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x260 / 4);
            put32(c, GAME_GP + GP_ACTIVE_RAIL_MAN, 0xdead_beef);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RailMan_ctor_2. ----------------------------------------------------------------------
    // Branches: SyncProcess_ctor_2 call forwarding all lanes; rail-table clear; virtual Read
    // slot (+0x10 delta/fresh vtable) filling the table from fixture bytes; DisableRail called
    // for every non -1 entry (including sparse/last slots); whole return.

    pair_u64!(
        old_railman_ctor_2,
        new_railman_ctor_2,
        ssx3_ee::s11::f_00358588__generated,
        a_railman_ctor_2
    );

    #[test]
    fn railman_ctor_2_boundary() {
        fakes::boundary(old_railman_ctor_2, new_railman_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8588);
            let this = FIX + 0x3000;
            let stream = FIX + 0x4000;
            let vt = FIX + 0x4100;
            fill(c, &mut r, this, 0x300 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, stream, vt);
            c.bus
                .write16(vt.wrapping_add(READ_SLOT), delta_for(seed, &mut r) as u16);
            put32(c, vt.wrapping_add(READ_SLOT + 4), REPLAY_READ);
            for i in 0..0x80u32 {
                let w = match (i + seed) % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0x0000_0100 + i,
                    2 => 0x8000_0000 | i,
                    _ => r.next_u32(),
                };
                put32(c, READ_SRC + 4 * i, w);
            }
            put32(c, CFG + CFG_READ_CURSOR, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RailMan_dtor. ------------------------------------------------------------------------
    // Branches: table all -1 (no EnableRail), live entries at first/last/sparse; vtable store;
    // gp+0xf50 clear; SyncProcess_dtor with whole this/flags lanes.

    pair_void!(
        old_rail_man_dtor,
        new_rail_man_dtor,
        ssx3_ee::s11::f_00358668__generated,
        a_rail_man_dtor
    );

    #[test]
    fn rail_man_dtor_boundary() {
        fakes::boundary(old_rail_man_dtor, new_rail_man_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8668);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x260 / 4);
            for i in 0..RAIL_SLOTS as u32 {
                let live = match seed % 4 {
                    0 => false,
                    1 => i == 0,
                    2 => i == 127,
                    _ => i % 7 == 0,
                };
                put32(
                    c,
                    this + RAIL_TABLE + 4 * i,
                    if live { 0x0000_0100 + i } else { 0xffff_ffff },
                );
            }
            put32(c, GAME_GP + GP_ACTIVE_RAIL_MAN, this);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 3);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RailMan_OnSectionUnload. -------------------------------------------------------------
    // Branches: active manager null (skip); manager non-null with dead entries, live entries
    // with mismatching kind, live entries matching kind (EnableRail call), whole kind compare
    // with high junk, and the EnableRail fake moving gp+0xf50 mid-loop (manager reloaded).

    pair_void!(
        old_railman_on_unload,
        new_railman_on_unload,
        ssx3_ee::s11::f_00358700__generated,
        a_railman_on_section_unload
    );

    #[test]
    fn railman_on_section_unload_boundary() {
        fakes::boundary(
            old_railman_on_unload,
            new_railman_on_unload,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_8700);
                let manager = FIX + 0x3000;
                let manager2 = FIX + 0x3400;
                fill(c, &mut r, manager, 0x260 / 4);
                fill(c, &mut r, manager2, 0x260 / 4);
                for m in [manager, manager2] {
                    for i in 0..RAIL_SLOTS as u32 {
                        let dead = (i + seed + (m - manager)) % 6 == 0;
                        let low = ((i / 8 + seed) % 4) as u32;
                        let w = if dead {
                            0xffff_ffff
                        } else {
                            0x0001_0000 | ((i / 4) << 8) | low
                        };
                        put32(c, m + RAIL_TABLE + 4 * i, w);
                    }
                }
                let kind = (seed % 4) as u64;
                let kind_full = if seed % 3 == 0 {
                    kind | 0x0000_0001_0000_0000
                } else {
                    kind
                };
                if seed % 7 == 0 {
                    put32(c, GAME_GP + GP_ACTIVE_RAIL_MAN, 0);
                } else {
                    put32(c, GAME_GP + GP_ACTIVE_RAIL_MAN, manager);
                    if seed % 5 == 0 {
                        put32(c, CFG + CFG_ACTIVE_NEXT, manager2);
                    }
                }
                c.g[A0][0] = kind_full;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RailMan_Save. ------------------------------------------------------------------------
    // Straight line: SyncProcess_Save gets all four whole incoming lanes; the 0x200-byte table
    // write uses the stream vtable read after that call (the pre-call fake may replace it).

    pair_void!(
        old_rail_man_save,
        new_rail_man_save,
        ssx3_ee::s11::f_00358c30__generated,
        a_rail_man_save
    );

    #[test]
    fn rail_man_save_boundary() {
        fakes::boundary(old_rail_man_save, new_rail_man_save, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8c30);
            let this = FIX + 0x1000;
            let stream = FIX + 0x2000;
            let vt1 = FIX + 0x2100;
            let vt2 = FIX + 0x2200;
            fill(c, &mut r, this, 0x260 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            c.bus
                .write16(vt1.wrapping_add(WRITE_SLOT), delta_for(seed, &mut r) as u16);
            put32(c, vt1.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            c.bus.write16(
                vt2.wrapping_add(WRITE_SLOT),
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, vt2.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            if seed % 2 == 0 {
                put32(c, CFG + CFG_MUT_STREAM, stream);
                put32(c, CFG + CFG_MUT_VT, vt2);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimCombo_ctor_2. --------------------------------------------------------------------
    // Branches: bone count 0/positive/negative size; stream Read slot into self; allocation
    // result stored low word at +0x84; snapshot call with whole self; whole return.

    pair_u64!(
        old_anim_combo_ctor_2,
        new_anim_combo_ctor_2,
        ssx3_ee::s11::f_00358db0__generated,
        a_anim_combo_ctor_2
    );

    #[test]
    fn anim_combo_ctor_2_boundary() {
        fakes::boundary(
            old_anim_combo_ctor_2,
            new_anim_combo_ctor_2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_8db0);
                let this = FIX + 0x3000;
                let stream = FIX + 0x4000;
                let vt = FIX + 0x4100;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, stream, 0x40 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                for i in 0..0x20u32 {
                    put32(c, READ_SRC + 4 * i, r.next_u32());
                }
                put32(c, stream, vt);
                c.bus
                    .write16(vt.wrapping_add(READ_SLOT), delta_for(seed, &mut r) as u16);
                put32(c, vt.wrapping_add(READ_SLOT + 4), REPLAY_READ);
                put32(c, CFG + CFG_READ_CURSOR, 0);
                let count = match seed % 5 {
                    0 => 0i32,
                    1 => 1,
                    2 => 3,
                    3 => -1,
                    _ => (seed % 5) as i32,
                };
                put32(c, this + AC_BONE_COUNT, count as u32);
                put32(c, this + AC_SNAPSHOT, 0xdead_beef);
                let alloc = match seed % 3 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_5000,
                    _ => 0xffff_ffff_8000_6000,
                };
                put64(c, CFG + CFG_ALLOC_RET, alloc);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- AnimCombo_dtor. ----------------------------------------------------------------------
    // Branches: snapshot pointer null vs non-null (EA_MemFree), delete flag bit 0 clear vs set
    // (whole flags); vtable store, anim-object destructor at +0x18 with a1=0.

    pair_void!(
        old_anim_combo_dtor,
        new_anim_combo_dtor,
        ssx3_ee::s11::f_00358e50__generated,
        a_anim_combo_dtor
    );

    #[test]
    fn anim_combo_dtor_boundary() {
        fakes::boundary(old_anim_combo_dtor, new_anim_combo_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8e50);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x100 / 4);
            let buf = match seed % 4 {
                0 => 0u32,
                1 => 0x8000_2000,
                2 => FIX + 0x3100,
                _ => r.next_u32(),
            };
            put32(c, this + AC_SNAPSHOT, buf);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 3);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimCombo_v42. -----------------------------------------------------------------------
    // Straight line: ModObj_v42 gets `sub+0x48` and all other whole incoming lanes; the
    // 0x4ff120 quad is copied to out+0x20 then re-read and copied to out+0x30 (alias fixtures).

    pair_void!(
        old_anim_combo_v42,
        new_anim_combo_v42,
        ssx3_ee::s11::f_00358f90__generated,
        a_anim_combo_v42
    );

    #[test]
    fn anim_combo_v42_boundary() {
        fakes::boundary(old_anim_combo_v42, new_anim_combo_v42, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8f90);
            let this = FIX + 0x3000;
            let out = if seed % 5 == 0 {
                0x004f_f100
            } else {
                FIX + 0x4000
            };
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, out, 0x80 / 4);
            let q0 = full64(&mut r);
            let q1 = full64(&mut r);
            put64(c, DEFAULT_QUAD, q0);
            put64(c, DEFAULT_QUAD + 8, q1);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimCombo_v36. -----------------------------------------------------------------------
    // Branches: msg != 0x82 (including high-junk 0x82 -> AnimObject_v36 with whole msg and
    // a2/a3); msg == 0x82 with flag nonzero (skip); flag zero (copy +0x38->+0x10, snapshot,
    // set flag byte, copy +0x08->+0x04, reading +0x08 after the snapshot call).

    pair_void!(
        old_anim_combo_v36,
        new_anim_combo_v36,
        ssx3_ee::s11::f_00358fd0__generated,
        a_anim_combo_v36
    );

    #[test]
    fn anim_combo_v36_boundary() {
        fakes::boundary(old_anim_combo_v36, new_anim_combo_v36, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8fd0);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x80 / 4);
            let flag = match seed % 3 {
                0 => 0u16,
                1 => 1,
                _ => 0xffff,
            };
            c.bus.write16(this + AC_FLAG, flag);
            put32(c, this + AC_F38, r.edge_f32());
            put32(c, this + AC_F8, r.edge_f32());
            put32(c, this + AC_F10, r.next_u32());
            put32(c, this + AC_F4, r.next_u32());
            if seed % 2 == 0 {
                put32(c, CFG + CFG_MUT_ADDR, this + AC_F8);
                put32(c, CFG + CFG_MUT_VAL, r.next_u32());
            }
            let msg = match seed % 6 {
                0 => 0x82u64,
                1 => 0x82 | (1u64 << 32),
                2 => 0x64,
                3 => 0,
                4 => 0x82,
                _ => 0xff,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = msg;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimCombo_SnapshotMatrices. ----------------------------------------------------------
    // Branches: bone count <= 0; part count <= 0; part info zero (skip) vs nonzero (copy 4
    // quads, advance source/copy counters), with several parts; VF1..VF4 published.

    pair_void!(
        old_anim_snapshot,
        new_anim_snapshot,
        ssx3_ee::s11::f_00359030__generated,
        a_anim_combo_snapshot_matrices
    );

    #[test]
    fn anim_combo_snapshot_matrices_boundary() {
        fakes::boundary_mapped(
            old_anim_snapshot,
            new_anim_snapshot,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_9030);
                let this = FIX + 0x3000;
                let inst = FIX + 0x3100;
                let model = FIX + 0x3200;
                let parts = FIX + 0x3300;
                let src = FIX + 0x4000;
                let dst = FIX + 0x6000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, inst, 0x100 / 4);
                fill(c, &mut r, model, 0x40 / 4);
                fill(c, &mut r, parts, 0x80 / 4);
                fill(c, &mut r, src, 0x1000 / 4);
                fill(c, &mut r, dst, 0x400 / 4);
                let bones = match seed % 5 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    _ => 3,
                };
                put32(c, this + AC_BONE_COUNT, bones as u32);
                put32(c, this + AC_INSTANCE, inst);
                put32(c, inst + INST_MODEL, model);
                let nparts = match (seed / 5) % 5 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 3,
                    _ => 5,
                };
                put32(c, model + MODEL_PART_COUNT, nparts as u32);
                put32(c, model + MODEL_PARTS, parts);
                let pn = nparts.max(0).min(5) as u32;
                for i in 0..pn {
                    let info = if (seed / 2 + i) % 3 == 0 { 0 } else { 1 };
                    put32(c, parts + PART_STRIDE * i + PART_INFO, info);
                }
                put32(c, this + AC_SRC_BASE, src);
                put32(c, this + AC_SNAPSHOT, dst);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AnimCombo_Kill. ----------------------------------------------------------------------
    // Branches: alive byte zero (WorldObj_Kill at self+0x48) vs nonzero (1, 0x80, 0xff).

    pair_void!(
        old_anim_combo_kill,
        new_anim_combo_kill,
        ssx3_ee::s11::f_003590c8__generated,
        a_anim_combo_kill
    );

    #[test]
    fn anim_combo_kill_boundary() {
        fakes::boundary(old_anim_combo_kill, new_anim_combo_kill, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_90c8);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x100 / 4);
            let alive = [0u8, 1, 0x80, 0xff][(seed % 4) as usize];
            c.bus.write8(this + 0x15, alive);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimCombo_Save. ----------------------------------------------------------------------
    // Straight line: AnimObject_Save gets self+0x18, stream and whole a2/a3; the stream's slot
    // 1 is re-read after the pre-call (the fake may replace the vtable) and receives whole self
    // in a1 with size 0x18.

    pair_void!(
        old_anim_combo_save,
        new_anim_combo_save,
        ssx3_ee::s11::f_003590f0__generated,
        a_anim_combo_save
    );

    #[test]
    fn anim_combo_save_boundary() {
        fakes::boundary(old_anim_combo_save, new_anim_combo_save, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_90f0);
            let this = FIX + 0x3000;
            let stream = FIX + 0x4000;
            let vt1 = FIX + 0x4100;
            let vt2 = FIX + 0x4200;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            c.bus
                .write16(vt1.wrapping_add(WRITE_SLOT), delta_for(seed, &mut r) as u16);
            put32(c, vt1.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            c.bus.write16(
                vt2.wrapping_add(WRITE_SLOT),
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, vt2.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            if seed % 2 == 0 {
                put32(c, CFG + CFG_MUT_STREAM, stream);
                put32(c, CFG + CFG_MUT_VT, vt2);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimDelta_ctor. ----------------------------------------------------------------------
    // Straight line: AnimObject_ctor receives self, a1, 2, a2 and the fifth incoming a3 in t0
    // (journaled into RAM by the fake), then the three fields are cleared/installed; returns
    // whole self.

    pair_u64!(
        old_anim_delta_ctor,
        new_anim_delta_ctor,
        ssx3_ee::s11::f_00359228__generated,
        a_anim_delta_ctor
    );

    #[test]
    fn anim_delta_ctor_boundary() {
        fakes::boundary(old_anim_delta_ctor, new_anim_delta_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_9228);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x80 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimDelta_v36. -----------------------------------------------------------------------
    // Branches: id != 0x8c (including high-junk low 0x8c -> AnimObject_v36 forwarding whole
    // lanes and f12); id == 0x8c (PS2 float mul/add into +0x6c with edge floats).

    pair_void!(
        old_anim_delta_v36,
        new_anim_delta_v36,
        ssx3_ee::s11::f_003593d0__generated,
        a_anim_delta_v36
    );

    #[test]
    fn anim_delta_v36_boundary() {
        fakes::boundary(old_anim_delta_v36, new_anim_delta_v36, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_93d0);
            let this = FIX + 0x3000;
            fill(c, &mut r, this, 0x80 / 4);
            put32(c, this + DELTA_VALUE, r.edge_f32());
            put32(c, GAME_GP.wrapping_sub(GP_DELTA_STEP), r.edge_f32());
            let id = match seed % 4 {
                0 => 0x8cu64,
                1 => 0x8c | (1u64 << 40),
                2 => 0x10,
                _ => 0,
            };
            c.f[12] = r.edge_f32();
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = id;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimDelta_Save. ----------------------------------------------------------------------
    // Straight line: AnimObject_Save gets self, stream and whole a2/a3; the stream's slot 1 is
    // re-read after the pre-call and receives self+0x6c in a1 with size 4.

    pair_void!(
        old_anim_delta_save,
        new_anim_delta_save,
        ssx3_ee::s11::f_00359410__generated,
        a_anim_delta_save
    );

    #[test]
    fn anim_delta_save_boundary() {
        fakes::boundary(old_anim_delta_save, new_anim_delta_save, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_9410);
            let this = FIX + 0x3000;
            let stream = FIX + 0x4000;
            let vt1 = FIX + 0x4100;
            let vt2 = FIX + 0x4200;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            c.bus
                .write16(vt1.wrapping_add(WRITE_SLOT), delta_for(seed, &mut r) as u16);
            put32(c, vt1.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            c.bus.write16(
                vt2.wrapping_add(WRITE_SLOT),
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, vt2.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            if seed % 2 == 0 {
                put32(c, CFG + CFG_MUT_STREAM, stream);
                put32(c, CFG + CFG_MUT_VT, vt2);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MultiParticle_EmitAtInstances. -------------------------------------------------------
    // Branches: count <= 0; count > 0 with each handle resolving to no table entry, no slot
    // word, or a live instance (render path with VU adds, stack box/position, Emitter_RenderAt
    // call); live render fake may lower the count for the loop reload; box/pos contents are
    // journaled into RAM for comparison.

    pair_void!(
        old_mp_emit,
        new_mp_emit,
        |c: &mut Cpu| {
            c.release_object(FIX + 0x1000);
            ssx3_ee::s11::f_00358260__generated(c)
        },
        a_multi_particle_emit_at_instances
    );

    #[test]
    fn multi_particle_emit_at_instances_boundary() {
        fakes::boundary(old_mp_emit, new_mp_emit, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8260);
            let this = FIX + 0x1000;
            let refs = FIX + 0x1100;
            let desc = FIX + 0x1200;
            let world = FIX + 0x1300;
            let tables = FIX + 0x1400;
            let table = FIX + 0x1500;
            let entry_base = FIX + 0x2000;
            let inst_base = FIX + 0x3000;
            fill(c, &mut r, desc, 0x40 / 4);
            put32(c, world + WORLD_TABLES, tables);
            put32(c, tables + TABLES_SLOTS, table);
            put64(
                c,
                CFG + CFG_WORLD_RET,
                high_bits(&mut r, seed) | world as u64,
            );
            put64(c, CFG + CFG_RENDER_RET, full64(&mut r));
            let count = match seed % 7 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 4,
                _ => (seed % 5) as i32,
            };
            put32(c, this + MP_COUNT, count as u32);
            put32(c, this + MP_ITEMS, refs);
            put32(c, this + MP_DESC, desc);
            for off in [MP_BOX_MIN, MP_BOX_MAX, MP_CENTER] {
                let q0 = full64(&mut r);
                let q1 = full64(&mut r);
                put64(c, this + off, q0);
                put64(c, this + off + 8, q1);
            }
            adopt_stale::<MultiParticle>(c, this);
            let n = count.max(0).min(4) as u32;
            for i in 0..n {
                let index = (r.next_u32() % 4) as u32;
                let slot = (r.next_u32() % 4) as u32;
                let handle = ((r.next_u32() & 0xffff) << 16) | (slot << 8) | index;
                put32(c, refs + 4 * i, handle);
                let entry = entry_base + 0x80 * i;
                let slots = entry + 0x40;
                let kind = (seed + i) % 5;
                match kind {
                    0 => put32(c, table + 4 * index, 0),
                    1 => {
                        put32(c, table + 4 * index, entry);
                        put32(c, entry + ENTRY_SLOTS, slots);
                        put32(c, slots + 4 * slot, (r.next_u32() & 0xff) as u32);
                    }
                    _ => {
                        put32(c, table + 4 * index, entry);
                        put32(c, entry + ENTRY_SLOTS, slots);
                        let inst = inst_base + 0x80 * i;
                        let word = ((inst >> 2) << 8) | (r.next_u32() & 0xff);
                        put32(c, slots + 4 * slot, word);
                        let q0 = full64(&mut r);
                        let q1 = full64(&mut r);
                        put64(c, inst + INSTANCE_POS, q0);
                        put64(c, inst + INSTANCE_POS + 8, q1);
                    }
                }
            }
            if seed % 5 == 0 {
                put32(c, CFG + CFG_MUT_ADDR, this + MP_COUNT);
                put32(c, CFG + CFG_MUT_VAL, 1);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MultiParticle_Save. ------------------------------------------------------------------
    // Branches: count <= 0 (skip item write) vs > 0 (items pointer, `count << 2` size); six
    // stream slot-1 writes with the vtable re-read each time (the first write fake may replace
    // it) around Emitter_Save; template/origin/bounds pointers and item count/size checked. The
    // particle is live and its block stale: each write keeps its payload as the stream sees it.

    pair_void!(
        old_mp_save,
        new_mp_save,
        |c: &mut Cpu| {
            c.release_object(SAVED_PARTICLE);
            ssx3_ee::s11::f_00358380__generated(c)
        },
        a_multi_particle_save
    );

    #[test]
    fn multi_particle_save_boundary() {
        fakes::boundary(old_mp_save, new_mp_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8380);
            let this = SAVED_PARTICLE;
            let stream = FIX + 0x2000;
            let vt1 = FIX + 0x2100;
            let vt2 = FIX + 0x2200;
            let template = FIX + 0x3000;
            let emitter = FIX + 0x4000;
            let items = FIX + 0x5000;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            fill(c, &mut r, template, 0xd8 / 4);
            fill(c, &mut r, emitter, 0x20 / 4);
            fill(c, &mut r, items, 0x40 / 4);
            put32(c, stream, vt1);
            c.bus
                .write16(vt1.wrapping_add(WRITE_SLOT), delta_for(seed, &mut r) as u16);
            put32(c, vt1.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            c.bus.write16(
                vt2.wrapping_add(WRITE_SLOT),
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, vt2.wrapping_add(WRITE_SLOT + 4), REPLAY_WRITE);
            if seed % 2 == 0 {
                put32(c, CFG + CFG_MUT_STREAM, stream);
                put32(c, CFG + CFG_MUT_VT, vt2);
            }
            put32(c, this + MP_TEMPLATE, template);
            put32(c, this + MP_DESC, emitter);
            put32(c, this + MP_ITEMS, items);
            let count = match seed % 5 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 3,
                _ => (seed % 4) as i32,
            };
            put32(c, this + MP_COUNT, count as u32);
            adopt_stale::<MultiParticle>(c, this);
            put32(c, CFG + CFG_SAVED, SAVED);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RailMan_EnableRail. -------------------------------------------------------------------
    // The rail fixture: a rail manager whose slot `idx` holds a reference id, resolved through the
    // world's tables (`func_002D1BD8`'s fake answers the holder) to a particle part with a chain
    // of one to four nodes (a box each, centre signs from the seed: all eight octants, some boxes
    // straddle a cell border so the key grows), and the spatial cell (`func_002D1BE0`'s fake) with
    // eight roots whose tables are empty or hold one word. The old body's `SpatialKey_FromAABB`
    // runs real code, folded; `SpatialHash_Insert` is a recording fake.
    // Branches: count 0 / negative / 1..4; the reference's table absent or its entry absent (a
    // null part: count read at address 0x20, zero); idx 0..3 with whole-register junk in the high
    // lanes. Not reached: a key no cell holds (the old body would not end either).

    const RAIL_THIS: u32 = FIX + 0x1_0000;
    const RAIL_HOLDER: u32 = FIX + 0x1_0400;
    const RAIL_MGR: u32 = FIX + 0x1_0500;
    const RAIL_TABLES: u32 = FIX + 0x1_0600;
    const RAIL_REFTAB: u32 = FIX + 0x1_0700;
    const RAIL_ENTRIES: u32 = FIX + 0x1_0800;
    const RAIL_PART: u32 = FIX + 0x1_0900;
    const RAIL_NODES: u32 = FIX + 0x1_0a00;
    const RAIL_CELL: u32 = FIX + 0x1_2000;
    const RAIL_OCTS: u32 = FIX + 0x1_3000;
    const GP_KEY_SCALE: u32 = 0x2df8;
    const GP_KEY_MARGIN: u32 = 0x2df4;

    fn rail_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
        let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
        let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
        put32(c, GAME_GP - GP_KEY_SCALE, factor.to_bits());
        put32(c, GAME_GP - GP_KEY_MARGIN, margin.to_bits());
        put64(c, CFG + CFG_WORLD_RET, RAIL_HOLDER as u64);
        put32(c, CFG + CFG_CELL_RET, RAIL_CELL);
        put32(c, RAIL_HOLDER, RAIL_MGR);
        put32(c, RAIL_MGR + 8, RAIL_TABLES);
        // Reference id: table selector 0 or 1 (the low byte), entry index 1..3.
        let sel = seed % 2;
        let index = 1 + seed % 3;
        let idx = (seed / 2) % 4;
        put32(
            c,
            RAIL_TABLES + 4 * sel,
            if seed % 11 == 0 { 0 } else { RAIL_REFTAB },
        );
        put32(c, RAIL_REFTAB + 0x44, RAIL_ENTRIES);
        let entry = if seed % 7 == 6 {
            0
        } else {
            ((RAIL_PART >> 2) << 8) | (r.next_u32() & 0xff)
        };
        put32(c, RAIL_ENTRIES + 4 * index, entry);
        put32(c, RAIL_THIS + RAIL_TABLE + 4 * idx, (index << 8) | sel);
        let count: u32 = match seed % 13 {
            0 => 0xffff_fffe,
            1 => 0,
            k => 1 + k % 4,
        };
        put32(c, RAIL_PART + 0x20, count);
        put32(c, RAIL_PART + 0x24, RAIL_NODES);
        for k in 0..4u32 {
            let node = RAIL_NODES + 0x100 * k;
            fill(c, r, node, 0x88 / 4);
            put32(
                c,
                node + 0x64,
                if k < 3 {
                    RAIL_NODES + 0x100 * (k + 1)
                } else {
                    RAIL_NODES
                },
            );
            for ax in 0..3u32 {
                let sign = if (seed >> (ax + k)) & 1 == 0 {
                    1.0f32
                } else {
                    -1.0
                };
                let centre = sign * (span * 0.25 + f32::from_bits(r.f32(span * 0.25)).abs());
                let half = 0.5 + f32::from_bits(r.f32(span * 0.1)).abs();
                put32(c, node + 0x6c + 4 * ax, (centre - half).to_bits());
                put32(c, node + 0x78 + 4 * ax, (centre + half).to_bits());
            }
        }
        // The null part reads address 0x20 / 0x24.
        put32(c, 0x20, 0);
        put32(c, 0x24, 0);
        // The spatial cell: the counter and eight roots (tables empty or with one live word).
        put32(c, RAIL_CELL + 0xa0, r.next_u32());
        for root in 0..8u32 {
            let at = RAIL_CELL
                + if root & 1 != 0 { 0x50 } else { 0 }
                + if root & 2 != 0 { 0x28 } else { 0 }
                + if root & 4 != 0 { 0x14 } else { 0 };
            let table = RAIL_OCTS + 0x100 * root;
            put32(c, at + 0x10, table);
            for w in 0..12u32 {
                put32(c, table + 4 * w, 0);
            }
            if (seed + root) % 3 == 0 {
                put32(c, table + 4 * ((seed + root) % 11), 0x1234_5678);
            }
        }
        c.g[A0][0] = high_bits(r, seed) | RAIL_THIS as u64;
        c.g[A1][0] = high_bits(r, seed / 3) | idx as u64;
    }

    pair_void!(
        old_enable_rail,
        new_enable_rail,
        ssx3_ee::s11::f_00358998__generated,
        a_rail_man_enable_rail
    );

    #[test]
    fn rail_man_enable_rail_boundary() {
        fakes::boundary(old_enable_rail, new_enable_rail, 156, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8998);
            rail_fixture(c, &mut r, seed);
        });
    }
}

//! `debouncenode` (object system), native (`docs/plans/single-loop.md`, cluster n22,
//! list `list-n22-object-debouncenode-1`): debounce, conveyor and counter nodes, and the 3D
//! crowd manager blocks.
//!
//! The nodes, their counters, the crowd blocks and the world-cache lookup structures stay in
//! guest RAM at their original layout (named offsets below) because register-level code still
//! reads them. Calls into code that is still register-level go through `call_full` by address
//! with whole 64-bit argument lanes (same-unit calls included), so the call logs match the
//! generated bodies'.
//!
//! Floats: `Conveyor_Update`, `CrowdMan3d_GroupInit` and `CrowdMan3d_GroupUpdate` perform the
//! PS2 scalar float operations (`add.s`, `sub.s`, `div.s`, `cvt.s.w`, `c.lt.s`) through
//! [`FpuF32`]; `Counter_HandleEvent` compares the incoming level with the ten exact level
//! constants through [`FpuF32::eq_s`]. All other functions only move raw float bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! hand-written `Debounce_ctor` stack copy of the two floats (the two words are written
//! directly), stale registers a callee does not read, incidental `v0` leftovers of void
//! functions (`CrowdMan3d_GroupReset` leaves `-1`, the leaf void wrappers leave the incoming
//! value), and event delivery timing in loops (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due). `Debounce_v15` keeps the 60 Hz frame-clock
//! behaviour through `ssx3_game_base::tick::frame60_due`/`frame60_ran` (a no-op at 60 Hz).
//! Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MOVE_NODE_CTOR: u32 = 0x0035_52d8;
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
const CROWD_MAN3D_RESET: u32 = 0x0034_3bc0;
const CROWD_GROUP_RESET: u32 = 0x0034_42e0;
const CROWD_GROUP_FREE: u32 = 0x0034_4348;
const CROWD_GROUP_CREATE_MESHES: u32 = 0x0034_43a8;
const CROWD_GROUP_FREE_MESHES: u32 = 0x0034_4800;
const CROWD_GROUP_REMOVE_SECTION: u32 = 0x0034_4898;
const CROWD_GROUP_BUILD_MATRICES: u32 = 0x0034_4aa0;
const CROWD_GROUP_LOAD: u32 = 0x0034_4ff8;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const DEAD_NODE_CTOR: u32 = 0x0035_06d8;

// --- Node, stream and global layouts. ---------------------------------------------------------

const NODE_VTABLE: u32 = 0x0c;
const NODE_INSTANCE: u32 = 0x18;
const DEBOUNCE_LIFE: u32 = 0x2c;
const DEBOUNCE_TYPE: u32 = 0x30;

const CONVEYOR_VEL: u32 = 0x1c;
const CONVEYOR_ROTATE: u32 = 0x20;
const CONVEYOR_UVSCROLL_X: u32 = 0x38;
const CONVEYOR_UVSCROLL_Y: u32 = 0x3c;
const CONVEYOR_UV_X: u32 = 0x40;
const CONVEYOR_UV_Y: u32 = 0x44;

const COUNTER_COUNT: u32 = 0x1c;
const COUNTER_SEEN: u32 = 0x20;

const DEBOUNCE_VTABLE_VALUE: u32 = 0x0049_06f0;
const COUNTER_VTABLE_VALUE: u32 = 0x0049_03f0;
const CONVEYOR_VTABLE_VALUE: u32 = 0x0049_0570;

/// A gcc 2.9x vtable slot has its signed `this` delta at `slot` and its function pointer at
/// `slot + 4`.
const SLOT_FN: u32 = 4;
const SLOT_DESTRUCTOR: u32 = 0x08;
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_READ_SLOT: u32 = 0x10;
const EXPIRE_SLOT: u32 = 0x110;
const ANIM_UPDATE_SLOT: u32 = 0x10;

/// A dead node allocated when a debounce node expires (`0x1c` bytes, tag `"DeadNode"`).
const DEAD_NODE_SIZE: u64 = 0x1c;
const DEAD_NODE_TAG: u64 = 0x0048_e738;
const DEAD_NODE_FLAGS: u64 = 0x2000_0000;
/// The delete-this flag a destructor virtual receives in `a1`.
const DELETE_FLAGS: u64 = 3;

/// Sizes passed to the replay stream's write/read slots.
const CONVEYOR_SAVE_SIZE: u64 = 0x2c;
const COUNTER_SAVE_SIZE: u64 = 8;
const CROWD_GROUP_REPLAY_SIZE: u64 = 0x10c;

/// Global `TheCrowdMan3d` lives at `gp + 0xf00`.
const GP_CROWD_MANAGER: u32 = 0xf00;
/// `cAppMan` pointer at `gp + 0x2a74` and its timer frequency at `+0x10`.
const GP_APP_MAN: u32 = 0x2a74;
const APP_MAN_TIMER_HZ: u32 = 0x10;

// --- 3D crowd layout. -------------------------------------------------------------------------

const CROWD_BLOCK_SIZE: u32 = 0x1f4;
const CROWD_BLOCK_END: u32 = 5 * CROWD_BLOCK_SIZE; // 0x9c4
const CROWD_BLOCK_COUNT: u32 = 5;
#[cfg(test)]
const CROWD_MODEL_ID: u32 = 0x04;
const CROWD_KEY: u32 = 0x08;
const CROWD_MEMBER_COUNT: u32 = 32;
#[cfg(test)]
const CROWD_ANIM_COUNT: u32 = 0x10c;
#[cfg(test)]
const CROWD_COUNT: u32 = 0x110;
const CROWD_SLOTS: u32 = 0x13c;
const CROWD_SLOT_STRIDE: u32 = 0x14;
#[cfg(test)]
const CROWD_TIME: u32 = 0x1dc;
#[cfg(test)]
const CROWD_PERIOD: u32 = 0x1e0;
#[cfg(test)]
const CROWD_STEP: u32 = 0x1e4;
#[cfg(test)]
const CROWD_ANIM_ITEMS: u32 = 0x1ec;
/// An animated-mesh item in the array at `CROWD_ANIM_ITEMS` (`0xd0` bytes each); its vtable
/// pointer is at `+0x84`.
const CROWD_ANIM_STRIDE: u32 = 0xd0;
const CROWD_ITEM_VTABLE: u32 = 0x84;

/// The crowd model's material block list at `model + 0x94`; each item has its data pointer at
/// `+0x10` and the member's u16 variant value at `data + 4 + index * 4`.
const CROWD_MODEL_MATERIALS: u32 = 0x94;
const CROWD_ITEM_DATA: u32 = 0x10;
const CROWD_LIST_ITEMS: u32 = 4;
const CROWD_VARIANT_OFFSET: u32 = 4;
const CROWD_VARIANT_SHIFT: u32 = 2;
/// Eight 0x14-byte material records fit before the typed animation clock at `+0x1dc`.
const CROWD_MATERIAL_CAPACITY: i32 = 8;

/// World cache lookup: `cell -> [0] world -> [+8] sets[] -> [+0x1c] refs[]`.
const WORLD_SETS: u32 = 0x08;
const SET_REFS: u32 = 0x1c;
const TAG_LOC_SHIFT: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

/// Read a gcc 2.9x vtable slot `{i16 delta; i16; u32 fn}` at `vt + off` and return the adjusted
/// `this = sx(obj + delta)` and the function pointer.
fn vtable_call(c: &mut Cpu, vt: u32, off: u32, obj: u32) -> (u64, u32) {
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let target = rd32(c, vt.wrapping_add(off + SLOT_FN));
    (sx(obj.wrapping_add(delta)), target)
}

/// Call a node's `expire(int)` virtual (slot 34) with argument 1.
fn call_expire(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
    let (a0, target) = vtable_call(c, vt, EXPIRE_SLOT, this);
    call_full(c, target, [a0, 1, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Debounce node. ---------------------------------------------------------------------------

/// `void* Debounce_ctor(self, unused, stream)` (0x342d10): base move-node constructor, install
/// the debounce vtable and read the two 4-byte debounce fields through the stream's read slot.
pub fn debounce_ctor(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = a2 as u32;
    call_full(c, MOVE_NODE_CTOR, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(NODE_VTABLE), DEBOUNCE_VTABLE_VALUE as u64);
    let life = sx(this.wrapping_add(DEBOUNCE_LIFE));
    let ty = sx(this.wrapping_add(DEBOUNCE_TYPE));
    let vt = rd32(c, stream);
    let (a0, target) = vtable_call(c, vt, STREAM_READ_SLOT, stream);
    call_full(c, target, [a0, life, 4, 0, 0, 0, 0, 0])?;
    let vt = rd32(c, stream);
    let (a0, target) = vtable_call(c, vt, STREAM_READ_SLOT, stream);
    call_full(c, target, [a0, ty, 4, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

/// `bool Debounce_v15(DebounceNode* self)` (0x342d88): count the node's timer down and expire
/// it on reaching zero. Keeps the 60 Hz frame clock for delays above 60 Hz.
pub fn debounce_v15(c: &mut Cpu, this: u32) -> R<u32> {
    let raw = c.lw(this.wrapping_add(DEBOUNCE_LIFE));
    let n = raw as u32;
    if (raw as i64) <= 0 {
        return Ok(1);
    }
    let key = this.wrapping_add(DEBOUNCE_LIFE);
    if ssx3_game_base::tick::frame60_due(c, key, n) {
        let next = sx(n.wrapping_sub(1));
        c.sw(this.wrapping_add(DEBOUNCE_LIFE), next);
        ssx3_game_base::tick::frame60_ran(c, key, n.wrapping_sub(1));
        if next == 0 {
            call_expire(c, this)?;
            return Ok(0);
        }
    }
    Ok(1)
}

/// `void Debounce_Kill(DebounceNode* self)` (0x342dd8): destroy a non-negative debounce node
/// and, when its expire mode is zero, allocate and construct a dead node for its instance.
pub fn debounce_kill(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let life = c.lw(this.wrapping_add(DEBOUNCE_LIFE));
    if (life as i64) < 0 {
        return Ok(());
    }
    let mode = c.lw(this.wrapping_add(DEBOUNCE_TYPE));
    if mode != 0 {
        if this_full != 0 {
            let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
            let (a0, target) = vtable_call(c, vt, SLOT_DESTRUCTOR, this);
            call_full(c, target, [a0, DELETE_FLAGS, 0, 0, 0, 0, 0, 0])?;
        }
        return Ok(());
    }
    let instance = c.lw(this.wrapping_add(NODE_INSTANCE));
    if this_full != 0 {
        let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
        let (a0, target) = vtable_call(c, vt, SLOT_DESTRUCTOR, this);
        call_full(c, target, [a0, DELETE_FLAGS, 0, 0, 0, 0, 0, 0])?;
    }
    let node = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            DEAD_NODE_SIZE,
            DEAD_NODE_TAG,
            DEAD_NODE_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, DEAD_NODE_CTOR, [node, instance, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Conveyor node. ---------------------------------------------------------------------------

/// `void* Conveyor_ctor(self, a1, params, desc)` (0x343010): construct the world object,
/// copy Vel/UVScroll and the first eight rotate bytes from `desc`, clear UV and tag the
/// instance flags.
pub fn conveyor_ctor(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let dir = a3_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [this_full, a1_full, 0xf, a2_full, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(NODE_VTABLE), CONVEYOR_VTABLE_VALUE as u64);
    let vel = rd32(c, dir.wrapping_add(0x04));
    c.sw(this.wrapping_add(CONVEYOR_VEL), vel as u64);
    let scroll_x = rd32(c, dir.wrapping_add(0x08));
    let scroll_y = rd32(c, dir.wrapping_add(0x0c));
    c.sw(this.wrapping_add(CONVEYOR_UVSCROLL_X), scroll_x as u64);
    c.sw(this.wrapping_add(CONVEYOR_UVSCROLL_Y), scroll_y as u64);
    c.sw(this.wrapping_add(CONVEYOR_UV_X), 0);
    c.sw(this.wrapping_add(CONVEYOR_UV_Y), 0);
    for i in 0..8u32 {
        let b = c.lbu(dir.wrapping_add(0x10).wrapping_add(4 * i));
        c.sb(this.wrapping_add(CONVEYOR_ROTATE + i), b);
        if i < 7 && event_due(c) {
            deliver_event_here(c, 0x0034_3080);
        }
    }
    let inst = c.lw(this.wrapping_add(NODE_INSTANCE)) as u32;
    let flags = c.lw(inst.wrapping_add(0x08));
    c.sw(inst.wrapping_add(0x08), (flags & !2u64) | 4);
    Ok(this_full)
}

/// `void Conveyor_Update(Conveyor* self)` (0x3434e8): advance the UV offsets and wrap each
/// back into (-1, 1].
pub fn conveyor_update(c: &mut Cpu, this: u32) {
    let mut u = FpuF32(rd32(c, this.wrapping_add(CONVEYOR_UV_X)));
    let du = FpuF32(rd32(c, this.wrapping_add(CONVEYOR_UVSCROLL_X)));
    let mut v = FpuF32(rd32(c, this.wrapping_add(CONVEYOR_UV_Y)));
    u = u + du;
    let dv = FpuF32(rd32(c, this.wrapping_add(CONVEYOR_UVSCROLL_Y)));
    v = v + dv;
    let one = FpuF32::ONE;
    let neg_one = FpuF32(0xbf80_0000);
    let over_u = one.lt(u);
    c.sw(this.wrapping_add(CONVEYOR_UV_X), u.0 as u64);
    c.sw(this.wrapping_add(CONVEYOR_UV_Y), v.0 as u64);
    if over_u {
        u = u - one;
        c.sw(this.wrapping_add(CONVEYOR_UV_X), u.0 as u64);
    } else if u.lt(neg_one) {
        u = u + one;
        c.sw(this.wrapping_add(CONVEYOR_UV_X), u.0 as u64);
    }
    let v = FpuF32(rd32(c, this.wrapping_add(CONVEYOR_UV_Y)));
    if one.lt(v) {
        let wrapped = v - one;
        c.sw(this.wrapping_add(CONVEYOR_UV_Y), wrapped.0 as u64);
    } else if v.lt(neg_one) {
        let wrapped = v + one;
        c.sw(this.wrapping_add(CONVEYOR_UV_Y), wrapped.0 as u64);
    }
}

/// `void Conveyor_Save(Conveyor* self, Stream* stream)` (0x343718): save the world-object
/// base, then the 0x2c-byte conveyor block at `+0x1c` through the stream's write slot.
pub fn conveyor_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    save_field_block(c, this_full, stream_full, CONVEYOR_VEL, CONVEYOR_SAVE_SIZE)
}

fn save_field_block(c: &mut Cpu, this_full: u64, stream_full: u64, off: u32, size: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [this_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let (a0, target) = vtable_call(c, vt, STREAM_WRITE_SLOT, stream);
    let buf = sx((this_full as u32).wrapping_add(off));
    call_full(c, target, [a0, buf, size, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Counter node. ---------------------------------------------------------------------------

/// `void* Counter_ctor(self, a1, inst, data)` (0x343768): construct the world object, install
/// the counter vtable and seed the count from `data + 4` (sign-extended `lh`).
pub fn counter_ctor(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let cfg = a3_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [this_full, a1_full, 7, a2_full, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(NODE_VTABLE), COUNTER_VTABLE_VALUE as u64);
    let start = c.lh(cfg.wrapping_add(0x04));
    c.sw(this.wrapping_add(COUNTER_SEEN), 0);
    c.sw(this.wrapping_add(COUNTER_COUNT), start);
    Ok(this_full)
}

/// `void* Counter_ctor_2(self, a1, stream, a3)` (0x3437c0): base replay constructor, install
/// the counter vtable and read 8 bytes at `+0x1c` through the stream's read slot.
pub fn counter_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let stream = a2_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR_2,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(NODE_VTABLE), COUNTER_VTABLE_VALUE as u64);
    let buf = sx(this.wrapping_add(COUNTER_COUNT));
    let vt = rd32(c, stream);
    let (a0, target) = vtable_call(c, vt, STREAM_READ_SLOT, stream);
    call_full(c, target, [a0, buf, 8, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

/// `void Counter_Update(Counter* self)` (0x343820): when the count is zero, set it to -1
/// (once) and call the node's expire virtual with 1.
pub fn counter_update(c: &mut Cpu, this: u32) -> R<()> {
    if c.lw(this.wrapping_add(COUNTER_COUNT)) != 0 {
        return Ok(());
    }
    let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
    c.sw(this.wrapping_add(COUNTER_COUNT), u64::MAX);
    let (a0, target) = vtable_call(c, vt, EXPIRE_SLOT, this);
    call_full(c, target, [a0, 1, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void Counter_HandleEvent(Counter* self, int msg, float level)` (0x343868): map the level
/// 1..10 to a latch bit, latch it according to the message, and decrement a positive count
/// when the message fires.
pub fn counter_handle_event(c: &mut Cpu, this: u32, msg: u64) {
    const LEVELS: [(u32, u64); 10] = [
        (0x3f80_0000, 0x001), // 1.0f
        (0x4000_0000, 0x002), // 2.0f
        (0x4040_0000, 0x004), // 3.0f
        (0x4080_0000, 0x008), // 4.0f
        (0x40a0_0000, 0x010), // 5.0f
        (0x40c0_0000, 0x020), // 6.0f
        (0x40e0_0000, 0x040), // 7.0f
        (0x4100_0000, 0x080), // 8.0f
        (0x4110_0000, 0x100), // 9.0f
        (0x4120_0000, 0x200), // 10.0f
    ];
    let level = FpuF32(c.f[12]);
    let mut bit = 0u64;
    for &(bits, mask) in &LEVELS {
        if level.eq_s(FpuF32(bits)) {
            bit = mask;
            break;
        }
    }
    let mut store: Option<u64> = None;
    let mut fire = false;
    if msg == 0x1f4 {
        let flags = c.lw(this.wrapping_add(COUNTER_SEEN));
        if (flags & bit) == 0 {
            fire = true;
            store = Some(flags | bit);
        }
    } else if msg == 0x1f5 {
        let flags = c.lw(this.wrapping_add(COUNTER_SEEN));
        if (flags & bit) == 0 {
            if level.eq_s(FpuF32::ONE) {
                fire = true;
                store = Some(flags | 1);
            } else {
                let lower = (bit as u32) >> 1;
                let next = flags | bit;
                if (flags & lower as u64) != 0 {
                    fire = true;
                    store = Some(next);
                }
            }
        }
    } else {
        fire = (msg ^ 0x1f6) < 1;
    }
    if let Some(v) = store {
        c.sw(this.wrapping_add(COUNTER_SEEN), v);
    }
    if fire {
        let count = c.lw(this.wrapping_add(COUNTER_COUNT));
        if (count as i64) > 0 {
            let next = sx((count as u32).wrapping_sub(1));
            c.sw(this.wrapping_add(COUNTER_COUNT), next);
        }
    }
}

/// `void Counter_Save(Counter* self, Stream* stream)` (0x343a18): save the world-object base,
/// then the 8-byte counter block at `+0x1c` through the stream's write slot.
pub fn counter_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    save_field_block(c, this_full, stream_full, COUNTER_COUNT, COUNTER_SAVE_SIZE)
}

// --- 3D crowd manager. ------------------------------------------------------------------------

ssx3_ee_rt::guest_struct! {
    /// One 3D crowd group (`0x1f4` bytes; the manager is five of these at stride `0x1f4`,
    /// each adopted on its own). The material state at `+0x118` is handed to the renderer
    /// as a raw block and stays guest (`skip`); the mesh-record and matrix blocks behind
    /// `matrices`/`mesh_records` stay guest too, only their pointer words move.
    pub(crate) struct CrowdGroup3d: 0x1f4 {
        0x00 => pub count: i32,
        0x04 => pub model_id: i32,
        0x08 => pub key: i32,
        0x0c => pub slots: [[u32; 2]; 32],
        0x10c => pub anim_count: i32,
        0x110 => pub material_count: i32,
        0x114 => /// Mode, first material word and AddInstance divisor share this word by phase.
        pub mode: u32,
        0x1dc => pub time: u32,
        0x1e0 => pub period: u32,
        0x1e4 => pub step: u32,
        0x1e8 => pub matrices: u32,
        0x1ec => pub mesh_records: u32,
        0x1f0 => pub model: u32,
    }
    skip [(0x118, 0xc4)]
}

/// Keep a material list inside the eight guest records before the typed animation clock.
pub(crate) fn check_material_count(c: &mut Cpu, count: i32, pc: u32) -> bool {
    if count <= CROWD_MATERIAL_CAPACITY {
        return true;
    }
    c.fatal(pc, &format!("crowd material count {count} exceeds eight"));
    false
}

/// A group's key word, sign-extended as the generated code loads it.
pub(crate) fn group_key(c: &mut Cpu, group: u32) -> u64 {
    sx(c.read_object::<CrowdGroup3d, _>(group, |g| g.key) as u32)
}

/// A group's membership slots, taken once.
pub(crate) fn group_slots(c: &mut Cpu, group: u32) -> [[u32; 2]; 32] {
    c.read_object::<CrowdGroup3d, _>(group, |g| g.slots)
}

/// A group's active slot count.
pub(crate) fn group_count(c: &mut Cpu, group: u32) -> i32 {
    c.read_object::<CrowdGroup3d, _>(group, |g| g.count)
}

/// A group's aliased mode/divisor word.
pub(crate) fn group_mode(c: &mut Cpu, group: u32) -> u32 {
    c.read_object::<CrowdGroup3d, _>(group, |g| g.mode)
}

impl CrowdGroup3d {
    /// Store a slot's id and value and increment the group count.
    pub(crate) fn set_slot_and_count(&mut self, slot: u32, id: u32, value: u32) {
        self.slots[slot as usize] = [id, value];
        self.count = self.count.wrapping_add(1);
    }

    /// Clear a slot's id and decrement the group count, returning it.
    pub(crate) fn clear_slot_and_count(&mut self, slot: u32) -> i32 {
        self.slots[slot as usize][0] = u32::MAX;
        self.count = self.count.wrapping_sub(1);
        self.count
    }
}

#[cfg(test)]
mod crowd_group3d_view_tests {
    use super::{CrowdGroup3d, check_material_count};
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn view_round_trips_with_other_bytes_in_the_block() {
        CrowdGroup3d::check_layout();
        assert_eq!(CrowdGroup3d::SIZE, 0x1f4);
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        for i in 0..CrowdGroup3d::SIZE {
            c.bus.write8(base + i, (i * 3 + 2) as u8);
        }
        let mut g = CrowdGroup3d::load(&mut c.bus, base);
        g.count = 2;
        g.slots[1] = [7, 9];
        g.time = 0x3f80_0000;
        g.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base), 2);
        assert_eq!(c.bus.read32(base + 0x0c + 8), 7);
        assert_eq!(c.bus.read32(base + 0x1dc), 0x3f80_0000);
        // The material block survives the view untouched.
        assert_eq!(c.bus.read8(base + 0x150), (0x150 * 3 + 2) as u8);
    }

    #[test]
    fn material_count_stops_before_the_typed_clock() {
        let mut c = Cpu::detached();
        assert!(check_material_count(&mut c, 8, 0x0034_4730));
        // A count past eight halts, naming the function and the count.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check_material_count(&mut c, 9, 0x0034_4730)
        }));
        assert!(r.is_err());
    }
}

/// `void* CrowdMan3d_ctor(CrowdMan3d* self)` (0x343a68): initialise five 0x1f4-byte blocks
/// (model id -1, 32 member ids -1, reset), publish the manager in `gp + 0xf00` and reset all
/// five blocks again.
pub fn crowd_man3d_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let mut block = this;
    let mut count: u32 = 4;
    loop {
        let s2 = count.wrapping_sub(1);
        c.object::<CrowdGroup3d>(block).model_id = -1;
        for j in 0..CROWD_MEMBER_COUNT {
            c.object::<CrowdGroup3d>(block).slots[j as usize][0] = u32::MAX;
            if j < CROWD_MEMBER_COUNT - 1 && event_due(c) {
                deliver_event_here(c, 0x0034_3ab0);
            }
        }
        let next_block = sx(block.wrapping_add(CROWD_BLOCK_SIZE)) as u32;
        // GroupReset is called by address and may write the group in RAM.
        c.release_object(block);
        call_full(c, CROWD_GROUP_RESET, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
        if (s2 as i32) as i64 == -1 {
            break;
        }
        block = next_block;
        count = s2;
        if event_due(c) {
            deliver_event_here(c, 0x0034_3a98);
        }
    }
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_CROWD_MANAGER), this_full);
    let mut block = this;
    let end = sx(this.wrapping_add(CROWD_BLOCK_END));
    for i in 0..CROWD_BLOCK_COUNT {
        call_full(c, CROWD_GROUP_RESET, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
        block = block.wrapping_add(CROWD_BLOCK_SIZE);
        let more = (sx(block) as i64) < (end as i64);
        if !more {
            break;
        }
        if i < CROWD_BLOCK_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0034_3af0);
        }
    }
    Ok(this_full)
}

/// `void CrowdMan3d_dtor(CrowdMan3d* self, int flags)` (0x343b28): free each block's animation
/// data, clear the global, run the block destructor over the blocks in reverse and delete
/// when `flags & 1`.
pub fn crowd_man3d_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let end = sx(this.wrapping_add(CROWD_BLOCK_END));
    let mut block = this;
    for i in 0..CROWD_BLOCK_COUNT {
        call_full(c, CROWD_GROUP_FREE, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
        block = block.wrapping_add(CROWD_BLOCK_SIZE);
        let more = (sx(block) as i64) < (end as i64);
        if !more {
            break;
        }
        if i < CROWD_BLOCK_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0034_3b50);
        }
    }
    let gp = c.g[GP][0] as u32;
    let delete = (flags_full & 1) != 0;
    c.sw(gp.wrapping_add(GP_CROWD_MANAGER), 0);
    if this_full != 0 {
        let end_plus = sx(this.wrapping_add(CROWD_BLOCK_END));
        if this_full != end_plus {
            let mut block = this.wrapping_add(CROWD_BLOCK_END - CROWD_BLOCK_SIZE);
            loop {
                call_full(c, CROWD_GROUP_FREE, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
                let more = this_full != sx(block);
                block = block.wrapping_sub(CROWD_BLOCK_SIZE);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_3b80);
                }
            }
        }
    }
    if delete {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void CrowdMan3d_Reset(CrowdMan3d* self)` (0x343bc0): free and reset each of the five
/// blocks.
pub fn crowd_man3d_reset(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let end = sx(this.wrapping_add(CROWD_BLOCK_END));
    let mut block = this;
    for i in 0..CROWD_BLOCK_COUNT {
        call_full(c, CROWD_GROUP_FREE, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, CROWD_GROUP_RESET, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
        block = block.wrapping_add(CROWD_BLOCK_SIZE);
        let more = (sx(block) as i64) < (end as i64);
        if !more {
            break;
        }
        if i < CROWD_BLOCK_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0034_3bd8);
        }
    }
    Ok(())
}

/// `void CrowdMan3d_RemoveSection(CrowdMan3d* self, int section)` (0x343c08): remove a world
/// section from each of the five blocks.
pub fn crowd_man3d_remove_section(c: &mut Cpu, this_full: u64, section_full: u64) -> R<()> {
    let this = this_full as u32;
    let end = sx(this.wrapping_add(CROWD_BLOCK_END));
    let mut block = this;
    for i in 0..CROWD_BLOCK_COUNT {
        call_full(
            c,
            CROWD_GROUP_REMOVE_SECTION,
            [sx(block), section_full, 0, 0, 0, 0, 0, 0],
        )?;
        block = block.wrapping_add(CROWD_BLOCK_SIZE);
        let more = (sx(block) as i64) < (end as i64);
        if !more {
            break;
        }
        if i < CROWD_BLOCK_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0034_3c30);
        }
    }
    Ok(())
}

/// `void CrowdMan3d_LoadState(CrowdMan3d* self, Stream* stream)` (0x344240): reset all
/// blocks, then for each read its 4-byte key through the stream's read slot and load the
/// block when the key is not -1.
pub fn crowd_man3d_load_state(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    call_full(c, CROWD_MAN3D_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let end = sx(this.wrapping_add(CROWD_BLOCK_END));
    let mut block = this;
    let mut key_ptr = this.wrapping_add(CROWD_KEY);
    for i in 0..CROWD_BLOCK_COUNT {
        // The stream reads the key word into guest RAM.
        c.release_object(block);
        let vt = rd32(c, stream);
        let (a0, target) = vtable_call(c, vt, STREAM_READ_SLOT, stream);
        call_full(c, target, [a0, sx(key_ptr), 4, 0, 0, 0, 0, 0])?;
        if c.read_object::<CrowdGroup3d, _>(block, |g| g.key) != -1 {
            call_full(
                c,
                CROWD_GROUP_LOAD,
                [sx(block), stream_full, 0, 0, 0, 0, 0, 0],
            )?;
        }
        block = block.wrapping_add(CROWD_BLOCK_SIZE);
        key_ptr = key_ptr.wrapping_add(CROWD_BLOCK_SIZE);
        let more = (sx(block) as i64) < (end as i64);
        if !more {
            break;
        }
        if i < CROWD_BLOCK_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0034_4280);
        }
    }
    Ok(())
}

/// `void CrowdMan3d_GroupReset(CrowdBlock3d* self)` (0x3442e0): clear the block's counters and
/// reset its 32 member entries to `{id = -1, value = 0}`.
pub fn crowd_man3d_group_reset(c: &mut Cpu, this: u32) {
    // The anim count and the period/step words are left stale, as the game does.
    {
        let g = c.object::<CrowdGroup3d>(this);
        g.time = 0;
        g.count = 0;
        g.model_id = -1;
        g.matrices = 0;
        g.key = -1;
        g.mesh_records = 0;
        g.model = 0;
        g.mode = 0;
        g.material_count = 0;
    }
    for i in 0..CROWD_MEMBER_COUNT {
        c.object::<CrowdGroup3d>(this).slots[i as usize] = [u32::MAX, 0];
        if i < CROWD_MEMBER_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0034_4320);
        }
    }
}

/// `void CrowdMan3d_GroupInit(CrowdBlock3d* self, int modelId)` (0x344368): store the model
/// id, clear the time, set the step to `1.0f / TimerHz` and build the block's meshes.
pub fn crowd_man3d_group_init(c: &mut Cpu, this_full: u64, model_id_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let app_man = rd32(c, gp.wrapping_add(GP_APP_MAN));
    {
        let g = c.object::<CrowdGroup3d>(this);
        g.model_id = model_id_full as i32;
        g.time = 0;
    }
    let hz = c.lw(app_man.wrapping_add(APP_MAN_TIMER_HZ)) as u32;
    let step = FpuF32::ONE.div(FpuF32::from_i32(hz as i32));
    c.object::<CrowdGroup3d>(this).step = step.0;
    call_full(
        c,
        CROWD_GROUP_CREATE_MESHES,
        [this_full, model_id_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void CrowdMan3d_GroupSetMeshFrame(CrowdBlock3d* self, int index)` (0x344730): select
/// `index`'s variant value for every item of the block's crowd model that has data.
pub fn crowd_man3d_group_set_mesh_frame(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let world = rd32(c, cell as u32);
    let model_id = c.read_object::<CrowdGroup3d, _>(this, |g| g.model_id) as u32;
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set_addr = sets.wrapping_add((model_id & 0xff) << 2);
    let set_ptr = rd32(c, set_addr);
    let model_ptr = if set_ptr == 0 {
        0
    } else {
        let refs = rd32(c, set_ptr.wrapping_add(SET_REFS));
        let ref_idx = (model_id >> 8) << 2;
        let ref_word = rd32(c, refs.wrapping_add(ref_idx));
        let p = ref_word >> TAG_LOC_SHIFT;
        if p != 0 { sx(p << 2) as u32 } else { 0 }
    };
    let mut count = i64::from(c.read_object::<CrowdGroup3d, _>(this, |g| g.material_count));
    if count <= 0 {
        return Ok(());
    }
    if !check_material_count(c, count as i32, 0x0034_4730) {
        return Ok(());
    }
    let offset = index.wrapping_shl(CROWD_VARIANT_SHIFT);
    let mut slot = this.wrapping_add(CROWD_SLOTS);
    let mut i: u32 = 0;
    loop {
        let list = rd32(c, model_ptr.wrapping_add(CROWD_MODEL_MATERIALS));
        let item_addr = list
            .wrapping_add(i.wrapping_shl(2))
            .wrapping_add(CROWD_LIST_ITEMS);
        let item = rd32(c, item_addr);
        let data = rd32(c, item.wrapping_add(CROWD_ITEM_DATA));
        if data != 0 {
            let value = c.lhu(data.wrapping_add(offset).wrapping_add(CROWD_VARIANT_OFFSET));
            c.sh(slot, value);
        }
        count = i64::from(c.read_object::<CrowdGroup3d, _>(this, |g| g.material_count));
        i = i.wrapping_add(1);
        let more = (sx(i) as i64) < count;
        slot = slot.wrapping_add(CROWD_SLOT_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0034_47b0);
        }
    }
    Ok(())
}

/// `void CrowdMan3d_GroupUpdate(CrowdBlock3d* self)` (0x3449f0): advance the block's clock
/// (wrapping at the period), update every animated mesh with the new time and rebuild the
/// part matrices.
pub fn crowd_man3d_group_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let (time, step, period) =
        c.read_object::<CrowdGroup3d, _>(this, |g| (g.time, g.step, g.period));
    let time = FpuF32(time);
    let step = FpuF32(step);
    let period = FpuF32(period);
    let new_time = time + step;
    let wrap = period.lt(new_time);
    c.object::<CrowdGroup3d>(this).time = new_time.0;
    if wrap {
        let wrapped = new_time - period;
        c.object::<CrowdGroup3d>(this).time = wrapped.0;
    }
    let count = i64::from(c.read_object::<CrowdGroup3d, _>(this, |g| g.anim_count));
    if count > 0 {
        let mut iteration: u32 = 0;
        let mut offset: u32 = 0;
        let mut items = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records));
        loop {
            iteration = iteration.wrapping_add(1);
            c.f[12] = c.read_object::<CrowdGroup3d, _>(this, |g| g.time);
            let item = sx(offset.wrapping_add(items as u32));
            let item_u = item as u32;
            let vt = rd32(c, item_u.wrapping_add(CROWD_ITEM_VTABLE));
            offset = sx(offset.wrapping_add(CROWD_ANIM_STRIDE)) as u32;
            let delta = c.lh(vt.wrapping_add(ANIM_UPDATE_SLOT)) as u32;
            let target = rd32(c, vt.wrapping_add(ANIM_UPDATE_SLOT + SLOT_FN));
            let a0 = sx(item_u.wrapping_add(delta));
            call_full(c, target, [a0, item, 0, 0, 0, 0, 0, 0])?;
            let (count_now, items_now) =
                c.read_object::<CrowdGroup3d, _>(this, |g| (g.anim_count, g.mesh_records));
            let more = (sx(iteration) as i64) < i64::from(count_now);
            if !more {
                break;
            }
            items = sx(items_now);
            if event_due(c) {
                deliver_event_here(c, 0x0034_4a48);
            }
        }
    }
    call_full(
        c,
        CROWD_GROUP_BUILD_MATRICES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void CrowdMan3d_GroupSave(CrowdBlock3d* self, Stream* stream)` (0x344fc0): write the
/// block's first 0x10c bytes through the stream's write slot.
pub fn crowd_man3d_group_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    // The stream writes the group's first 0x10c bytes from guest RAM: release the group to it.
    c.release_object(this_full as u32);
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let (a0, target) = vtable_call(c, vt, STREAM_WRITE_SLOT, stream);
    call_full(
        c,
        target,
        [a0, this_full, CROWD_GROUP_REPLAY_SIZE, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void CrowdMan3d_GroupLoad(CrowdBlock3d* self, Stream* stream)` (0x344ff8): read the
/// block's first 0x10c bytes through the stream's read slot, then rebuild its meshes.
pub fn crowd_man3d_group_load(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    // The stream reads into the group's first 0x10c bytes in guest RAM.
    c.release_object(this_full as u32);
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let (a0, target) = vtable_call(c, vt, STREAM_READ_SLOT, stream);
    call_full(
        c,
        target,
        [a0, this_full, CROWD_GROUP_REPLAY_SIZE, 0, 0, 0, 0, 0],
    )?;
    call_full(c, CROWD_GROUP_FREE_MESHES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        CROWD_GROUP_CREATE_MESHES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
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

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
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

fn a_debounce_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_debounce_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_v15(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_debounce_kill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_kill(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_conveyor_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = conveyor_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_conveyor_update(c: &mut Cpu) {
    conveyor_update(c, arg(c, 0));
    ret(c);
}

fn a_conveyor_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = conveyor_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_counter_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = counter_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_counter_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = counter_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_counter_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = counter_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_counter_handle_event(c: &mut Cpu) {
    counter_handle_event(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

fn a_counter_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = counter_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_crowd_man3d_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_man3d_remove_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_remove_section(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_reset(c: &mut Cpu) {
    crowd_man3d_group_reset(c, arg(c, 0));
    ret(c);
}

fn a_crowd_man3d_group_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_init(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_set_mesh_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_set_mesh_frame(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_2d10, a_debounce_ctor, "Debounce_ctor"),
    (0x0034_2d88, a_debounce_v15, "Debounce_v15"),
    (0x0034_2dd8, a_debounce_kill, "Debounce_Kill"),
    (0x0034_3010, a_conveyor_ctor, "Conveyor_ctor"),
    (0x0034_34e8, a_conveyor_update, "Conveyor_Update"),
    (0x0034_3718, a_conveyor_save, "Conveyor_Save"),
    (0x0034_3768, a_counter_ctor, "Counter_ctor"),
    (0x0034_37c0, a_counter_ctor_2, "Counter_ctor_2"),
    (0x0034_3820, a_counter_update, "Counter_Update"),
    (0x0034_3868, a_counter_handle_event, "Counter_HandleEvent"),
    (0x0034_3a18, a_counter_save, "Counter_Save"),
    (0x0034_3a68, a_crowd_man3d_ctor, "CrowdMan3d_ctor"),
    (0x0034_3b28, a_crowd_man3d_dtor, "CrowdMan3d_dtor"),
    (0x0034_3bc0, a_crowd_man3d_reset, "CrowdMan3d_Reset"),
    (
        0x0034_3c08,
        a_crowd_man3d_remove_section,
        "CrowdMan3d_RemoveSection",
    ),
    (
        0x0034_4240,
        a_crowd_man3d_load_state,
        "CrowdMan3d_LoadState",
    ),
    (
        0x0034_42e0,
        a_crowd_man3d_group_reset,
        "CrowdMan3d_GroupReset",
    ),
    (
        0x0034_4368,
        a_crowd_man3d_group_init,
        "CrowdMan3d_GroupInit",
    ),
    (
        0x0034_4730,
        a_crowd_man3d_group_set_mesh_frame,
        "CrowdMan3d_GroupSetMeshFrame",
    ),
    (
        0x0034_49f0,
        a_crowd_man3d_group_update,
        "CrowdMan3d_GroupUpdate",
    ),
    (
        0x0034_4fc0,
        a_crowd_man3d_group_save,
        "CrowdMan3d_GroupSave",
    ),
    (
        0x0034_4ff8,
        a_crowd_man3d_group_load,
        "CrowdMan3d_GroupLoad",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `debouncenode`).
    const GATE: u32 = DATA + 0x2b30;
    const MAGIC: u32 = 0x5e22_0004;

    const RESULT: u32 = DATA + 0x12000;
    const CFG: u32 = DATA + 0x12100;
    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_WORLD_RET: u32 = 0x08;
    const CFG_CM_HEAD: u32 = 0x10;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn fbits(x: f32) -> u32 {
        x.to_bits()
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

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x40 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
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
        fake_move_node_ctor s11 OVERRIDE_003552D8 f_003552d8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_world_obj_ctor s11 OVERRIDE_0034FB00 f_0034fb00__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_world_obj_ctor_2 s11 OVERRIDE_0034FB90 f_0034fb90__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_world_obj_save s11 OVERRIDE_0034FE90 f_0034fe90__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_alloc_node s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        };
        fake_dead_node_ctor s11 OVERRIDE_003506D8 f_003506d8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_reset s11 OVERRIDE_00343BC0 f_00343bc0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_group_reset s11 OVERRIDE_003442E0 f_003442e0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_group_free s11 OVERRIDE_00344348 f_00344348__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_group_create_meshes s11 OVERRIDE_003443A8 f_003443a8__generated |c| {
            // What the rebuild sees at entry: the head the load's stream read put there,
            // or the stale head if a load ran its mesh calls before its read.
            let this = c.g[A0][0] as u32;
            let (count, model, first) = c.read_object::<CrowdGroup3d, _>(this, |g| {
                (g.count as u32, g.model_id as u32, g.slots[0][0])
            });
            put32(c, CFG + CFG_CM_HEAD, count);
            put32(c, CFG + CFG_CM_HEAD + 4, model);
            put32(c, CFG + CFG_CM_HEAD + 8, first);
            c.g[V0][0] = 0;
        };
        fake_crowd_group_free_meshes s11 OVERRIDE_00344800 f_00344800__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_group_remove_section s11 OVERRIDE_00344898 f_00344898__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_group_build_matrices s11 OVERRIDE_00344AA0 f_00344aa0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_crowd_group_load s11 OVERRIDE_00344FF8 f_00344ff8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_world_get_instance s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_WORLD_RET);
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

    // --- Debounce_ctor. ------------------------------------------------------------------------
    // Straight line (no branches): whole incoming lanes reach ModObj_ctor_2; vtable store; two
    // stream read virtuals with signed delta extremes and full high bits in `this`/`stream`;
    // returns the whole incoming `self`.

    pair_u64!(
        old_debounce_ctor,
        new_debounce_ctor,
        ssx3_ee::s11::f_00342d10__generated,
        a_debounce_ctor
    );

    #[test]
    fn debounce_ctor_boundary() {
        const ENTRY: u32 = 0x0034_2d10;
        fakes::boundary(old_debounce_ctor, new_debounce_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let stream = DATA + 0x21000;
            let vt = DATA + 0x22000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, stream, vt);
            set_slot(
                c,
                vt,
                STREAM_READ_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Debounce_v15. ------------------------------------------------------------------------
    // Branches: delay <= 0 (0 and negative words), delay > 1 (decrement, no fire), delay == 1
    // (store 0 and call expire slot 34 with a1 = 1); signed vtable delta extremes; whole `self`
    // return 0/1. Event delivery is never due in the 60 Hz fixture.

    pair_u64!(
        old_debounce_v15,
        new_debounce_v15,
        ssx3_ee::s11::f_00342d88__generated,
        a_debounce_v15
    );

    #[test]
    fn debounce_v15_boundary() {
        const ENTRY: u32 = 0x0034_2d88;
        fakes::boundary(old_debounce_v15, new_debounce_v15, 60, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let vt = DATA + 0x21000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, vt, 0x120 / 4);
            put32(c, this + NODE_VTABLE, vt);
            set_slot(c, vt, EXPIRE_SLOT, delta_for(seed, &mut r), fakes::FAKE);
            let n = match seed % 3 {
                0 => 0u32,
                1 => 1,
                _ => match (seed / 3) % 4 {
                    0 => 2,
                    1 => 10,
                    2 => 0xffff_ffff,
                    _ => 0x8000_0000,
                },
            };
            put32(c, this + DEBOUNCE_LIFE, n);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Typed-only rate check: above 60 Hz the delay counts 60 Hz frames of its own clock.
    #[test]
    fn debounce_v15_follows_the_rate() {
        fn ticks(hz: u32) -> u32 {
            let mut c = crate::difftest::fresh();
            let c = &mut *c;
            let _r = fakes::machine(c, 1, 0x342d89, 0);
            let app = DATA + 0x30000;
            put32(c, 0x004a_5b64, app);
            put32(c, app + 0x10, hz);
            let this = DATA + 0x31000 + hz * 0x10;
            put32(c, this + DEBOUNCE_LIFE, 10);
            let vt = this + 0x100;
            put32(c, this + NODE_VTABLE, vt);
            set_slot(c, vt, EXPIRE_SLOT, 0, fakes::FAKE);
            let mut n = 0;
            loop {
                n += 1;
                c.g[A0][0] = this as u64;
                c.g[RA][0] = sx(0x0012_3450);
                a_debounce_v15(c);
                if c.g[V0][0] == 0 {
                    return n;
                }
                assert!(n < 10_000);
            }
        }
        assert_eq!(ticks(60), 10);
        assert_eq!(ticks(120), 19);
        assert_eq!(ticks(240), 37);
    }

    // --- Debounce_Kill. -----------------------------------------------------------------------
    // Branches: life negative (return), life >= 0 with type != 0 (delete virtual only), type == 0
    // (delete virtual, alloc through CFG, dead-node ctor with the whole allocation result and
    // sign-extended instance), each with `self` null and non-null; slot-8 destructor virtual with
    // signed delta; whole `self` null test. `self == 0` uses low RAM words at 0x18/0x2c/0x30.

    pair_void!(
        old_debounce_kill,
        new_debounce_kill,
        ssx3_ee::s11::f_00342dd8__generated,
        a_debounce_kill
    );

    #[test]
    fn debounce_kill_boundary() {
        const ENTRY: u32 = 0x0034_2dd8;
        fakes::boundary(old_debounce_kill, new_debounce_kill, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let vt = DATA + 0x21000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            set_slot(c, vt, SLOT_DESTRUCTOR, delta_for(seed, &mut r), fakes::FAKE);
            put32(c, this + NODE_VTABLE, vt);
            let instance_word = if seed % 2 == 0 {
                0x8000_0000 | (DATA + 0x23000)
            } else {
                DATA + 0x23000
            };
            put32(c, this + NODE_INSTANCE, instance_word);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            let (this_full, life, mode) = match seed % 8 {
                0 => (this as u64, 0xffff_ffffu32, 0u32),
                1 => (high_bits(&mut r, seed) | this as u64, 0, 1),
                2 => (high_bits(&mut r, seed) | this as u64, 5, 0),
                3 => (0u64, 0, 0),
                4 => (0u64, 5, 1),
                5 => (high_bits(&mut r, seed) | this as u64, 1, 0xffff_ffff),
                6 => (this as u64, 0xffff_ffff, 0),
                _ => (high_bits(&mut r, seed) | this as u64, 3, 0),
            };
            if this_full == 0 {
                put32(c, NODE_INSTANCE, instance_word);
                put32(c, DEBOUNCE_LIFE, life);
                put32(c, DEBOUNCE_TYPE, mode);
            } else {
                put32(c, this + DEBOUNCE_LIFE, life);
                put32(c, this + DEBOUNCE_TYPE, mode);
            }
            c.g[A0][0] = this_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Conveyor_ctor. -----------------------------------------------------------------------
    // Fixed eight-byte rotate loop (event delivery not due at 60 Hz): WorldObj_ctor with
    // `(self, a1, 0xf, params)`, vtable store, Vel/UVScroll raw word copies, cleared UV, eight
    // rotate bytes from stride-4 desc bytes, instance flags `(flags & ~2) | 4`; whole `self`
    // return with high bits.

    pair_u64!(
        old_conveyor_ctor,
        new_conveyor_ctor,
        ssx3_ee::s11::f_00343010__generated,
        a_conveyor_ctor
    );

    #[test]
    fn conveyor_ctor_boundary() {
        const ENTRY: u32 = 0x0034_3010;
        fakes::boundary(old_conveyor_ctor, new_conveyor_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let params = DATA + 0x21000;
            let dir = DATA + 0x22000;
            let inst = DATA + 0x23000;
            fill(c, &mut r, this, 0x60 / 4);
            fill(c, &mut r, params, 0x20 / 4);
            fill(c, &mut r, dir, 0x40 / 4);
            fill(c, &mut r, inst, 0x40 / 4);
            put32(c, this + NODE_INSTANCE, inst);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | params as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | dir as u64;
        });
    }

    // --- Conveyor_Update. ---------------------------------------------------------------------
    // Leaf (no calls): u > 1, -1 < u < 1 and u < -1, and the same three branches for v, with
    // boundary values 1.0 and -1.0; 100 combinations cover all three outcomes on each axis.

    pair_void!(
        old_conveyor_update,
        new_conveyor_update,
        ssx3_ee::s11::f_003434e8__generated,
        a_conveyor_update
    );

    #[test]
    fn conveyor_update_boundary() {
        fakes::boundary_mapped(
            old_conveyor_update,
            new_conveyor_update,
            100,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_34e8);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x60 / 4);
                let u_cases: [(f32, f32); 10] = [
                    (1.5, 0.0),
                    (0.5, 0.25),
                    (-0.5, -1.0),
                    (1.0, 0.0),
                    (-1.0, 0.0),
                    (0.9, 0.1),
                    (-0.9, -0.1),
                    (0.8, 0.4),
                    (-0.8, -0.4),
                    (0.0, 0.0),
                ];
                let v_cases: [(f32, f32); 10] = [
                    (1.5, 0.0),
                    (0.5, 0.25),
                    (-0.5, -1.0),
                    (1.0, 0.0),
                    (-1.0, 0.0),
                    (0.9, 0.1),
                    (-0.9, -0.1),
                    (0.8, 0.4),
                    (-0.8, -0.4),
                    (0.0, 0.0),
                ];
                let (u, du) = u_cases[(seed % 10) as usize];
                let (v, dv) = v_cases[((seed / 10) % 10) as usize];
                put32(c, this + CONVEYOR_UV_X, fbits(u));
                put32(c, this + CONVEYOR_UVSCROLL_X, fbits(du));
                put32(c, this + CONVEYOR_UV_Y, fbits(v));
                put32(c, this + CONVEYOR_UVSCROLL_Y, fbits(dv));
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Conveyor_Save. -----------------------------------------------------------------------
    // Straight line (no branches): WorldObj_Save with whole `(self, stream)`, then the stream
    // write slot (offset 8) with `(adjusted stream, self + 0x1c, 0x2c)` and a signed delta.

    pair_void!(
        old_conveyor_save,
        new_conveyor_save,
        ssx3_ee::s11::f_00343718__generated,
        a_conveyor_save
    );

    #[test]
    fn conveyor_save_boundary() {
        const ENTRY: u32 = 0x0034_3718;
        fakes::boundary(old_conveyor_save, new_conveyor_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let stream = DATA + 0x21000;
            let vt = DATA + 0x22000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, stream, vt);
            set_slot(
                c,
                vt,
                STREAM_WRITE_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Counter_ctor. ------------------------------------------------------------------------
    // Straight line (no branches): WorldObj_ctor(self, a1, 7, a2), counter vtable store,
    // sign-extended `lh` from cfg + 4 into +0x1c, +0x20 cleared; whole `self` return.

    pair_u64!(
        old_counter_ctor,
        new_counter_ctor,
        ssx3_ee::s11::f_00343768__generated,
        a_counter_ctor
    );

    #[test]
    fn counter_ctor_boundary() {
        const ENTRY: u32 = 0x0034_3768;
        fakes::boundary(old_counter_ctor, new_counter_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let host = DATA + 0x21000;
            let cfg = DATA + 0x22000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, host, 0x20 / 4);
            fill(c, &mut r, cfg, 0x20 / 4);
            let start = if seed % 2 == 0 {
                0x8000 | (seed & 0x7fff)
            } else {
                r.next_u32() & 0xffff
            };
            put32(c, cfg + 4, start);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | host as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | cfg as u64;
        });
    }

    // --- Counter_ctor_2. ----------------------------------------------------------------------
    // Straight line (no branches): all four incoming lanes reach WorldObj_ctor_2, counter
    // vtable store, then stream read slot (offset 0x10) with `(adjusted stream, self + 0x1c, 8)`;
    // whole `self` return.

    pair_u64!(
        old_counter_ctor_2,
        new_counter_ctor_2,
        ssx3_ee::s11::f_003437c0__generated,
        a_counter_ctor_2
    );

    #[test]
    fn counter_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_37c0;
        fakes::boundary(old_counter_ctor_2, new_counter_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let stream = DATA + 0x21000;
            let vt = DATA + 0x22000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, stream, vt);
            set_slot(
                c,
                vt,
                STREAM_READ_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Counter_Update. ----------------------------------------------------------------------
    // Branches: count zero (store -1 and call expire slot 34 with a1 = 1) and count nonzero
    // (positive, -1, 0x80000000; no store and no call).

    pair_void!(
        old_counter_update,
        new_counter_update,
        ssx3_ee::s11::f_00343820__generated,
        a_counter_update
    );

    #[test]
    fn counter_update_boundary() {
        const ENTRY: u32 = 0x0034_3820;
        fakes::boundary(old_counter_update, new_counter_update, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let vt = DATA + 0x21000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, vt, 0x120 / 4);
            put32(c, this + NODE_VTABLE, vt);
            set_slot(c, vt, EXPIRE_SLOT, delta_for(seed, &mut r), fakes::FAKE);
            let count = if seed % 2 == 0 {
                0
            } else {
                match (seed / 2) % 4 {
                    0 => 1,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                }
            };
            put32(c, this + COUNTER_COUNT, count);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Counter_HandleEvent. -----------------------------------------------------------------
    // Leaf (no calls): all ten exact level constants plus non-level values; message classes
    // Level (0x1f4), LevelInOrder (0x1f5), Count (0x1f6), other and high-bit variants of the
    // messages; latch already set / unset, level-1 and predecessor-set order, and positive /
    // zero / negative counts. RAM diffs check the latch and count stores.

    pair_void!(
        old_counter_handle_event,
        new_counter_handle_event,
        ssx3_ee::s11::f_00343868__generated,
        a_counter_handle_event
    );

    #[test]
    fn counter_handle_event_boundary() {
        fakes::boundary_mapped(
            old_counter_handle_event,
            new_counter_handle_event,
            280,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_3868);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x40 / 4);
                let levels: [f32; 14] = [
                    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 0.5, 11.0, -2.0, 0.0,
                ];
                let level = levels[((seed / 4) as usize) % levels.len()];
                let bit: u64 = match fbits(level) {
                    0x3f80_0000 => 0x001,
                    0x4000_0000 => 0x002,
                    0x4040_0000 => 0x004,
                    0x4080_0000 => 0x008,
                    0x40a0_0000 => 0x010,
                    0x40c0_0000 => 0x020,
                    0x40e0_0000 => 0x040,
                    0x4100_0000 => 0x080,
                    0x4110_0000 => 0x100,
                    0x4120_0000 => 0x200,
                    _ => 0,
                };
                let msg: u64 = match seed % 4 {
                    0 => 0x1f4,
                    1 => 0x1f5,
                    2 => 0x1f6,
                    _ => [
                        0x100,
                        0x1f7,
                        0x0000_0001_0000_01f4,
                        0x0000_0001_0000_01f6,
                        0xffff_ffff_ffff_01f4,
                    ][((seed / 4) % 5) as usize],
                };
                let flags = match (seed / 4) % 4 {
                    0 => 0,
                    1 => bit,
                    2 => bit >> 1,
                    _ => r.next_u32() as u64,
                };
                put32(c, this + COUNTER_SEEN, flags as u32);
                let count = match (seed / 8) % 5 {
                    0 => 0,
                    1 => 3,
                    2 => 0xffff_ffff,
                    3 => r.next_u32() & 0xff,
                    _ => 0x8000_0000,
                };
                put32(c, this + COUNTER_COUNT, count);
                c.f[12] = fbits(level);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = msg;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Counter_Save. -----------------------------------------------------------------------
    // Straight line (no branches): WorldObj_Save with whole `(self, stream)`, then the stream
    // write slot (offset 8) with `(adjusted stream, self + 0x1c, 8)`.

    pair_void!(
        old_counter_save,
        new_counter_save,
        ssx3_ee::s11::f_00343a18__generated,
        a_counter_save
    );

    #[test]
    fn counter_save_boundary() {
        const ENTRY: u32 = 0x0034_3a18;
        fakes::boundary(old_counter_save, new_counter_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let stream = DATA + 0x21000;
            let vt = DATA + 0x22000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, stream, vt);
            set_slot(
                c,
                vt,
                STREAM_WRITE_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_ctor. ---------------------------------------------------------------------
    // Fixed loops (five blocks, 32 member ids each, then five resets; event delivery not due
    // at 60 Hz): model id + member ids written to -1, GroupReset called per block, global
    // `gp + 0xf00` set to the low word of `self`, and the whole incoming `self` returned.

    pair_u64!(
        old_crowd_man3d_ctor,
        new_crowd_man3d_ctor,
        ssx3_ee::s11::f_00343a68__generated,
        a_crowd_man3d_ctor
    );

    #[test]
    fn crowd_man3d_ctor_boundary() {
        const ENTRY: u32 = 0x0034_3a68;
        fakes::boundary(
            old_crowd_man3d_ctor,
            new_crowd_man3d_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, CROWD_BLOCK_END / 4);
                put32(c, GAME_GP + GP_CROWD_MANAGER, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_dtor. ---------------------------------------------------------------------
    // Branches: self null (first five GroupFree calls, clear global, skip reverse pass) vs
    // non-null (reverse pass over blocks 4..0), delete flag clear vs set (bit 0 of whole flags,
    // high bits ignored), signed vtable deltas in GroupFree calls. The skip-reverse guard
    // `self == self + 0x9c4` is always false for every 64-bit `self`, so it is not reached.

    pair_void!(
        old_crowd_man3d_dtor,
        new_crowd_man3d_dtor,
        ssx3_ee::s11::f_00343b28__generated,
        a_crowd_man3d_dtor
    );

    #[test]
    fn crowd_man3d_dtor_boundary() {
        const ENTRY: u32 = 0x0034_3b28;
        fakes::boundary(
            old_crowd_man3d_dtor,
            new_crowd_man3d_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let this_full = if seed % 6 == 0 { 0u64 } else { this as u64 };
                fill(c, &mut r, this, 0x40 / 4);
                put32(c, GAME_GP + GP_CROWD_MANAGER, r.next_u32());
                let flags_low = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    _ => 3,
                };
                let flags = high_bits(&mut r, seed) | flags_low;
                c.g[A0][0] = this_full;
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_Reset. --------------------------------------------------------------------
    // Fixed five-block loop (event delivery not due at 60 Hz): GroupFree then GroupReset on
    // each block, `self` only used as the block cursor.

    pair_void!(
        old_crowd_man3d_reset,
        new_crowd_man3d_reset,
        ssx3_ee::s11::f_00343bc0__generated,
        a_crowd_man3d_reset
    );

    #[test]
    fn crowd_man3d_reset_boundary() {
        const ENTRY: u32 = 0x0034_3bc0;
        fakes::boundary(
            old_crowd_man3d_reset,
            new_crowd_man3d_reset,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_RemoveSection. ------------------------------------------------------------
    // Fixed five-block loop: GroupRemoveSection(block, whole section) on every block.

    pair_void!(
        old_crowd_man3d_remove_section,
        new_crowd_man3d_remove_section,
        ssx3_ee::s11::f_00343c08__generated,
        a_crowd_man3d_remove_section
    );

    #[test]
    fn crowd_man3d_remove_section_boundary() {
        const ENTRY: u32 = 0x0034_3c08;
        fakes::boundary(
            old_crowd_man3d_remove_section,
            new_crowd_man3d_remove_section,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x40 / 4);
                let section = if seed % 2 == 0 {
                    full64(&mut r)
                } else {
                    high_bits(&mut r, seed) | (seed as u64)
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = section;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_LoadState. ----------------------------------------------------------------
    // Branches: per block key == -1 (skip GroupLoad) and key != -1 (call GroupLoad with the
    // whole stream), reset call first, five stream read virtuals with signed delta and
    // freshly re-read stream vtable; keys alternate -1/non--1 every three blocks.

    /// The generated side gets the live groups released first, as the typed side does.
    fn old_crowd_man3d_load_state(c: &mut Cpu) {
        let this = c.g[A0][0] as u32;
        for i in 0..CROWD_BLOCK_COUNT {
            c.release_object(this + i * CROWD_BLOCK_SIZE);
        }
        ssx3_ee::s11::f_00344240__generated(c);
    }

    fn new_crowd_man3d_load_state(c: &mut Cpu) {
        a_crowd_man3d_load_state(c);
    }

    #[test]
    fn crowd_man3d_load_state_boundary() {
        const ENTRY: u32 = 0x0034_4240;
        fakes::boundary(
            old_crowd_man3d_load_state,
            new_crowd_man3d_load_state,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let stream = DATA + 0x22000;
                let vt = DATA + 0x23000;
                fill(c, &mut r, this, CROWD_BLOCK_END / 4);
                fill(c, &mut r, stream, 0x20 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                put32(c, stream, vt);
                set_slot(
                    c,
                    vt,
                    STREAM_READ_SLOT,
                    delta_for(seed, &mut r),
                    fakes::FAKE,
                );
                for i in 0..CROWD_BLOCK_COUNT {
                    let key = if (seed + i) % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() & 0xffff_fffe
                    };
                    put32(c, this + i * CROWD_BLOCK_SIZE + CROWD_KEY, key);
                }
                c.hooks.miss = miss_stream_keys;
                if seed % 2 == 0 {
                    // Live groups whose typed keys disagree with the RAM fill.
                    for i in 0..CROWD_BLOCK_COUNT {
                        c.object::<CrowdGroup3d>(this + i * CROWD_BLOCK_SIZE).key =
                            if i % 2 == 0 { 0x2b } else { -1 };
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_GroupReset. ---------------------------------------------------------------
    // Leaf (no calls): clears counters/pointers and resets 32 member entries to
    // {id = -1, value = 0}; fixed loop, event delivery not due at 60 Hz.

    pair_void!(
        old_crowd_man3d_group_reset,
        new_crowd_man3d_group_reset,
        ssx3_ee::s11::f_003442e0__generated,
        a_crowd_man3d_group_reset
    );

    #[test]
    fn crowd_man3d_group_reset_boundary() {
        fakes::boundary_mapped(
            old_crowd_man3d_group_reset,
            new_crowd_man3d_group_reset,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_42e0);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdMan3d_GroupInit. ----------------------------------------------------------------
    // Straight line (no branches): model id stored, time cleared, step = 1.0f / TimerHz via
    // PS2 cvt.s.w + div.s at gp + 0x2a74 -> +0x10, then GroupCreateMeshes with whole lanes.

    pair_void!(
        old_crowd_man3d_group_init,
        new_crowd_man3d_group_init,
        ssx3_ee::s11::f_00344368__generated,
        a_crowd_man3d_group_init
    );

    #[test]
    fn crowd_man3d_group_init_boundary() {
        const ENTRY: u32 = 0x0034_4368;
        fakes::boundary(
            old_crowd_man3d_group_init,
            new_crowd_man3d_group_init,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let app_man = DATA + 0x21000;
                fill(c, &mut r, this, 0x200 / 4);
                fill(c, &mut r, app_man, 0x20 / 4);
                put32(c, GAME_GP + GP_APP_MAN, app_man);
                let hz = match seed % 5 {
                    0 => 1,
                    1 => 30,
                    2 => 60,
                    3 => 120,
                    _ => 1 + (r.next_u32() % 240),
                };
                put32(c, app_man + APP_MAN_TIMER_HZ, hz);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | (1 + (seed as u64 & 0xff));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_GroupSetMeshFrame. --------------------------------------------------------
    // Branches: sets entry null (model + 4 = 0) vs non-null; refs entry tag location zero vs
    // non-zero; item count zero / negative (skip) vs positive loop; loop reloading item data,
    // item data null vs non-null, multiple iterations; frame index 0..3; whole high bits in
    // the World_GetInstance answer and in `self`/index. Event delivery is not due at 60 Hz.

    pair_void!(
        old_crowd_man3d_group_set_mesh_frame,
        new_crowd_man3d_group_set_mesh_frame,
        ssx3_ee::s11::f_00344730__generated,
        a_crowd_man3d_group_set_mesh_frame
    );

    #[test]
    fn crowd_man3d_group_set_mesh_frame_boundary() {
        const ENTRY: u32 = 0x0034_4730;
        fakes::boundary(
            old_crowd_man3d_group_set_mesh_frame,
            new_crowd_man3d_group_set_mesh_frame,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let cell = DATA + 0x21000;
                let world = DATA + 0x21100;
                let sets = DATA + 0x21200;
                let set = DATA + 0x21300;
                let refs = DATA + 0x21400;
                let model = DATA + 0x22000;
                let list = DATA + 0x23000;
                let items = DATA + 0x24000;
                let data = DATA + 0x25000;
                fill(c, &mut r, this, 0x400 / 4);
                fill(c, &mut r, world, 0x20 / 4);
                fill(c, &mut r, sets, 0x20 / 4);
                fill(c, &mut r, set, 0x40 / 4);
                fill(c, &mut r, refs, 0x20 / 4);
                fill(c, &mut r, model, 0x100 / 4);
                fill(c, &mut r, list, 0x40 / 4);
                fill(c, &mut r, items, 0x100 / 4);
                fill(c, &mut r, data, 0x200 / 4);
                put32(c, cell, world);
                put32(c, world + WORLD_SETS, sets);
                put32(c, sets + 0, 0);
                put32(c, sets + 4, set);
                put32(c, sets + 8, set);
                put32(c, sets + 12, 0);
                put32(c, set + SET_REFS, refs);
                put32(c, refs + 0, 0x0000_00ff);
                let target_word = ((model >> 2) << TAG_LOC_SHIFT) | 0x5a;
                put32(c, refs + 4, target_word);
                put32(c, refs + 8, target_word);
                put32(c, refs + 12, target_word);
                put32(c, model + CROWD_MODEL_MATERIALS, list);
                for i in 0..4u32 {
                    let item = items + 0x20 * i;
                    put32(c, list + CROWD_LIST_ITEMS + 4 * i, item);
                    let has_data = match (seed % 8, i) {
                        (4, 0) => false,
                        (5, 0) | (6, 1) | (7, 2) => false,
                        _ => true,
                    };
                    put32(
                        c,
                        item + CROWD_ITEM_DATA,
                        if has_data { data + 0x40 * i } else { 0 },
                    );
                }
                let (set_index, ref_index, count) = match seed % 8 {
                    0 => (0u32, 0u32, 0u32),
                    1 => (3, 0, 0),
                    2 => (1, 0, 0),
                    3 => {
                        let count: u32 = if (seed / 8) % 2 == 0 { 0 } else { 0xffff_ffff };
                        (2, 1, count)
                    }
                    4 => (1, 1, 1),
                    5 => (2, 2, 2),
                    6 => (1, 1, 3),
                    _ => (2, 2, 4),
                };
                let model_id = (ref_index << 8) | set_index;
                put32(c, this + CROWD_MODEL_ID, model_id);
                put32(c, this + CROWD_COUNT, count);
                put64(
                    c,
                    CFG + CFG_WORLD_RET,
                    high_bits(&mut r, seed) | cell as u64,
                );
                let index = (seed / 8) % 4;
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_GroupUpdate. --------------------------------------------------------------
    // Branches: clock period < time + step (wrap) vs not (including equality), count <= 0
    // (skip item loop) vs positive (1..4 virtual item updates with signed delta), event
    // delivery at the back edge not due at 60 Hz, then GroupBuildMatrices with whole `self`.

    pair_void!(
        old_crowd_man3d_group_update,
        new_crowd_man3d_group_update,
        ssx3_ee::s11::f_003449f0__generated,
        a_crowd_man3d_group_update
    );

    #[test]
    fn crowd_man3d_group_update_boundary() {
        const ENTRY: u32 = 0x0034_49f0;
        fakes::boundary(
            old_crowd_man3d_group_update,
            new_crowd_man3d_group_update,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let items = DATA + 0x22000;
                let vts = DATA + 0x23000;
                fill(c, &mut r, this, 0x200 / 4);
                fill(c, &mut r, items, 0x400 / 4);
                fill(c, &mut r, vts, 0x100 / 4);
                put32(c, this + CROWD_ANIM_ITEMS, items);
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 0,
                    _ => 0x8000_0000,
                };
                put32(c, this + CROWD_ANIM_COUNT, count);
                let (time, step, period) = match (seed / 8) % 6 {
                    0 => (1.0f32, 0.5, 10.0),
                    1 => (9.5, 1.0, 10.0),
                    2 => (10.0, 0.0, 10.0),
                    3 => (5.0, 5.0, 10.0),
                    4 => (
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                    ),
                    _ => (-1.0, 0.5, 10.0),
                };
                put32(c, this + CROWD_TIME, fbits(time));
                put32(c, this + CROWD_STEP, fbits(step));
                put32(c, this + CROWD_PERIOD, fbits(period));
                for i in 0..4u32 {
                    let item = items + i * CROWD_ANIM_STRIDE;
                    let vt = vts + 0x20 * i;
                    put32(c, item + CROWD_ITEM_VTABLE, vt);
                    set_slot(
                        c,
                        vt,
                        ANIM_UPDATE_SLOT,
                        delta_for(seed + i, &mut r),
                        fakes::FAKE,
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_GroupSave. ----------------------------------------------------------------
    // Straight line (no branches): stream write slot (offset 8) with `(adjusted stream, whole
    // self, 0x10c)` and a signed delta.

    /// Where the stream fake's payload copy lands, so the RAM comparison sees the transfer.
    const STREAM_CAPTURE: u32 = 0x0098_0000;

    /// The fake stream for a save: copy the 0x10c payload out at the call and record
    /// whether the group still has an owner then.
    fn miss_stream_save(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE && c.g[A2][0] as u32 == 0x10c {
            let dst = c.g[A1][0] as u32;
            let bytes = c.bus.read_bytes(dst, 0x10c);
            c.bus.write_bytes(STREAM_CAPTURE, &bytes);
            let gone = c.live_object::<CrowdGroup3d>(dst).is_none() as u32;
            c.bus.write32(STREAM_CAPTURE + 0x300, gone);
        }
        fakes::fake_call(c, target);
    }

    /// The fake stream for a load: write a different head (count, model id, first slot)
    /// into the group, so what CreateMeshes sees comes from the stream, not the live object.
    fn miss_stream_load(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE && c.g[A2][0] as u32 == 0x10c {
            let dst = c.g[A1][0] as u32;
            c.bus.write32(dst, 5);
            c.bus.write32(dst + 4, 0x4711);
            c.bus.write32(dst + 0x0c, 0x99);
            c.bus.write32(dst + 0x10, 0x88);
        }
        fakes::fake_call(c, target);
    }

    /// The fake stream for the manager key load: deliver used and unused keys in turn,
    /// opposite the live values, and record how many keys were read.
    fn miss_stream_keys(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE && c.g[A2][0] as u32 == 4 {
            let dst = c.g[A1][0] as u32;
            let n = c.bus.read32(STREAM_CAPTURE + 0x304);
            c.bus.write32(dst, if n % 2 == 0 { u32::MAX } else { 0x2b });
            c.bus.write32(STREAM_CAPTURE + 0x304, n + 1);
        }
        fakes::fake_call(c, target);
    }

    /// The generated side gets the live group released first, as the typed side does.
    fn old_crowd_man3d_group_save(c: &mut Cpu) {
        c.release_object(c.g[A0][0] as u32);
        ssx3_ee::s11::f_00344fc0__generated(c);
    }

    fn new_crowd_man3d_group_save(c: &mut Cpu) {
        a_crowd_man3d_group_save(c);
    }

    #[test]
    fn crowd_man3d_group_save_boundary() {
        const ENTRY: u32 = 0x0034_4fc0;
        fakes::boundary(
            old_crowd_man3d_group_save,
            new_crowd_man3d_group_save,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let stream = DATA + 0x21000;
                let vt = DATA + 0x22000;
                fill(c, &mut r, this, CROWD_GROUP_REPLAY_SIZE as u32 / 4);
                fill(c, &mut r, stream, 0x20 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                put32(c, stream, vt);
                set_slot(
                    c,
                    vt,
                    STREAM_WRITE_SLOT,
                    delta_for(seed, &mut r),
                    fakes::FAKE,
                );
                c.hooks.miss = miss_stream_save;
                if seed % 2 == 0 {
                    // A live group whose typed head disagrees with the RAM fill.
                    let g = c.object::<CrowdGroup3d>(this);
                    g.count = 2;
                    g.key = 0x1234;
                    g.slots[0] = [0x77, 0x88];
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_GroupLoad. ----------------------------------------------------------------
    // Straight line (no branches): stream read slot (offset 0x10) with `(adjusted stream,
    // whole self, 0x10c)` and a signed delta, then GroupFreeMeshes(self) and
    // GroupCreateMeshes(self).

    /// The generated side gets the live group released first, as the typed side does.
    fn old_crowd_man3d_group_load(c: &mut Cpu) {
        c.release_object(c.g[A0][0] as u32);
        ssx3_ee::s11::f_00344ff8__generated(c);
    }

    fn new_crowd_man3d_group_load(c: &mut Cpu) {
        a_crowd_man3d_group_load(c);
    }

    #[test]
    fn crowd_man3d_group_load_boundary() {
        const ENTRY: u32 = 0x0034_4ff8;
        fakes::boundary(
            old_crowd_man3d_group_load,
            new_crowd_man3d_group_load,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let stream = DATA + 0x21000;
                let vt = DATA + 0x22000;
                fill(c, &mut r, this, CROWD_GROUP_REPLAY_SIZE as u32 / 4);
                fill(c, &mut r, stream, 0x20 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                put32(c, stream, vt);
                set_slot(
                    c,
                    vt,
                    STREAM_READ_SLOT,
                    delta_for(seed, &mut r),
                    fakes::FAKE,
                );
                c.hooks.miss = miss_stream_load;
                if seed % 2 == 0 {
                    // A live group whose typed head disagrees with the RAM fill.
                    let g = c.object::<CrowdGroup3d>(this);
                    g.count = 3;
                    g.model_id = 0x5151;
                    g.slots[1] = [0x66, 0x55];
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}

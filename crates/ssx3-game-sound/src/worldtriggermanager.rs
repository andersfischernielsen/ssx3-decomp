//! `worldtriggermanager` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-1`): the
//! world trigger instance/manager leaves, the world-trigger manager's trigger table queries and
//! the `cWorldSound` constructor/destructor/section hooks.
//!
//! The `cWorldTriggerManager` (`0x344` bytes), its 40 `cWorldTriggerInstance` slots (0x70 bytes
//! each) and the `cWorldSound` object stay in guest RAM at their addresses and layout because
//! other areas are still register-level; fields are accessed through named offsets below.
//! Calls to every other function stay calls by address (`call_words64`) so the call logs match
//! the generated bodies, including the same-unit calls.
//!
//! `WorldTrigger_IsType5` and `WorldTriggerManager_AnyTriggerFlagged` read the out-records of
//! `WorldTriggerManager_GetTriggerInfo` (`int* type`) and `cWorldSound_GetTriggerIds` (four ids)
//! through owned-result cores (`trigger_to_patch_value`, `world_sound_trigger_ids_value`): the
//! records are Rust values, not private guest-stack scratch. A trigger type that leaves the
//! `bank` word unwritten (unknown type with `check` set) reads as 0 ("not type 5"); the old body
//! read stale stack there.
//!
//! Floats: `WorldTriggerManager_AddTrigger` only snapshots the raw bits of `f12` (the radius) and
//! `WorldTriggerManager_CheckCrossing` compares the virtual callee's `f0` with the threshold at
//! `state + 0x68` through `FpuF32::lt` (`c.lt.s` total order). No float arithmetic is performed.
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, event delivery
//! beyond the old back-edge checks, and the stale FPU register residue of the constructors.
//! Kernel services: none (all callees are guest functions).

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use crate::sound_state::{WorldSoundList, WorldTriggerInstance};
use ssx3_ee_rt::Cpu;
use ssx3_game_base::audio::{SsxAudio, audio_vbase};
use ssx3_game_base::vbase::vbase;

type Wtm = crate::sound_state::WorldTriggerManager;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
#[cfg(test)]
use ssx3_game_base::abi::arg64;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUILTIN_DELETE: u32 = 0x0031_7e50;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const AUDIO_SYSTEM_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SYSTEM_GET_GAME_MODULE: u32 = 0x0028_b1c8;
const WORLD_TRIGGER_MANAGER_IS_FLAG4: u32 = 0x002b_67d8;
const AUDIO_RAND: u32 = 0x002a_df60;
const AUDIO_SYSTEM_PA_SAY: u32 = 0x002a_34d0;
const WORLD_TRIGGER_GET_INFO: u32 = 0x002b_63d0;
const WORLD_TRIGGER_GET_NAME: u32 = 0x002b_65b0;
const WORLD_TRIGGER_GET_SPECIAL_INFO: u32 = 0x002b_6550;
const WORLD_TRIGGER_INSTANCE_CTOR: u32 = 0x002b_4b70;
const WORLD_TRIGGER_INSTANCE_MATCHES: u32 = 0x002b_4c08;
const WORLD_TRIGGER_INSTANCE_STOP: u32 = 0x002b_5758;
const WORLD_TRIGGER_MANAGER_LOAD_INFO: u32 = 0x002b_5a18;
const WORLD_TRIGGER_MANAGER_FIND_FREE: u32 = 0x002b_5b90;
const WORLD_TRIGGER_MANAGER_FIND_INSTANCE: u32 = 0x002b_5bc0;
const WORLD_TRIGGER_MANAGER_WAS_PLAYED: u32 = 0x002b_6808;
const WORLD_SOUND_RELOCATE_EMITTERS: u32 = 0x002b_6b50;
const WORLD_SOUND_UNLINK_EMITTERS: u32 = 0x002b_6c20;
const WORLD_SOUND_ADD_INSTANCE_TO_GRID: u32 = 0x002b_7318;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cWorldTriggerInstance` (`0x70` bytes) fields used here: in-use flag, object ref, volume number,
/// audio trigger, volume, positional flag, position, audio handle, touch flag, viewport, swap
/// string, bank/patch references and last animation frame.
#[cfg(test)]
const WTI_OBJECT_REF: u32 = 0x04;
#[cfg(test)]
const WTI_VOL_NUM: u32 = 0x08;
#[cfg(test)]
const WTI_AUDIO_TRIGGER: u32 = 0x0c;
#[cfg(test)]
const WTI_VIEWPORT: u32 = 0x3c;
#[cfg(test)]
const WTI_SWAP_STRING: u32 = 0x40;
const WTI_SIZE: u32 = 0x70;

/// `cWorldTriggerManager` (`0x344` bytes) fields: the instance array pointer, the 200 hit-object
/// list, its count, last-object cache, monitor flag, trigger info file, trigger table pointer and
/// trigger count.
const WTM_HIT_OBJECTS: u32 = 0x004;
#[cfg(test)]
const WTM_NUM_HIT_OBJECTS: u32 = 0x324;
#[cfg(test)]
const WTM_LAST_HIT_CHECKED: u32 = 0x32c;
#[cfg(test)]
const WTM_LAST_HIT_RESULT: u32 = 0x330;
#[cfg(test)]
const WTM_MONITOR_TRIGGERS: u32 = 0x334;
#[cfg(test)]
const WTM_TRIGGER_TABLE: u32 = 0x33c;
#[cfg(test)]
const WTM_NUM_TRIGGERS: u32 = 0x340;
const WTM_HIT_OBJECTS_MAX: i64 = 200;

/// `tTriggerTypePointer` (`0x8` bytes): the trigger type and its data pointer.
const TTP_TYPE: u32 = 0x0;
const TTP_DATA: u32 = 0x4;

/// `tRandomTrigger` (`0x38` bytes): bank/patch/weight fields used by `TriggerToPatch`.
const RANDOM_BANK: u32 = 0x10;
const RANDOM_PATCH0: u32 = 0x14;
const RANDOM_PATCH1: u32 = 0x18;
const RANDOM_PATCH2: u32 = 0x1c;
const RANDOM_PATCH3: u32 = 0x20;
const RANDOM_WEIGHT0: u32 = 0x24;
const RANDOM_WEIGHT1: u32 = 0x28;
const RANDOM_WEIGHT2: u32 = 0x2c;
const RANDOM_TOTAL_WEIGHT: u32 = 0x34;
const TRIGGER_TYPE_BANKED: u32 = 1;
const TRIGGER_TYPE_RANDOM: u32 = 2;
const TRIGGER_TYPE_SWAP: u32 = 3;

/// `cWorldSound`: two 0x120-byte overlap lists, each a count word followed by ids; the two
/// 16-byte shared trigger-data copies are taken from `0x4ff120`.
const WORLD_SOUND_LIST_SIZE: u32 = 0x120;
const WORLD_SOUND_TRIGGER_DATA: u32 = 0x004f_f120;
const EMPTY_TRIGGER_NAME: u32 = 0x004a_35a8;
const AUDIO_TRIGGER_PA: u64 = 0x4d;
#[cfg(test)]
const HAS_AFTER_COLLISION_STATE_OFFSET: u32 = 0x68;
#[cfg(test)]
const AFTER_COLLISION_STATE_LAST: u32 = 0x6c;

// --- Helpers. ----------------------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call a guest function by address with all eight register arguments supplied (a0..a3, t0..t3)
/// as whole 64-bit register values, returning the callee's full `v0`.
fn call_words64(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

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

// --- World trigger instance leaves. ------------------------------------------------------------

/// `WorldTriggerInstance* WorldTriggerInstance_ctor(WorldTriggerInstance* this)` (0x002b4b70):
/// clear the instance, arm it from the global empty-name byte and set its timer to -1.0f; returns
/// `this`.
pub fn world_trigger_instance_ctor(c: &mut Cpu, this: u64) -> u64 {
    let t = this as u32;
    let armed = c.lbu(EMPTY_TRIGGER_NAME) as u8;
    // The position and the name are lent by address and stay on the bus.
    c.bus.write128(t.wrapping_add(0x20), 0x3f80_0000u128 << 96);
    c.bus.write8(t.wrapping_add(0x40), armed);
    let inst = c.object::<WorldTriggerInstance>(t);
    inst.audio_handle = 0xffff_ffff;
    inst.in_use = 0;
    inst.object_ref = 0;
    inst.vol_num = 0;
    inst.audio_trigger = 0;
    inst.volume = 0;
    inst.positional = 0;
    inst.touch = 0;
    inst.crowd = 0;
    inst.last_frame = 0xbf80_0000;
    inst.bank_ref = 0;
    inst.patch_ref = 0;
    inst.decrease = 0;
    this
}

/// `void WorldTriggerInstance_dtor(WorldTriggerInstance* this, int flags)` (0x002b4be0): delete
/// the instance when `flags & 1`.
pub fn world_trigger_instance_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    if flags & 1 != 0 {
        call_words64(c, BUILTIN_DELETE, [this, flags & 1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `bool WorldTriggerInstance_Matches(WorldTriggerInstance* t, int a, int b, int c)`
/// (0x002b4c08): the three 64-bit register arguments equal the instance's `+4`, `+8` and `+0x3c`
/// fields (loaded sign-extended).
pub fn world_trigger_instance_matches(c: &mut Cpu, t: u32, a: u64, b: u64, c_arg: u64) -> u32 {
    let (object_ref, vol_num, viewport) =
        c.read_object::<WorldTriggerInstance, _>(t, |i| (i.object_ref, i.vol_num, i.viewport));
    if a != sx(object_ref) {
        return 0;
    }
    if b != sx(vol_num) {
        return 0;
    }
    (c_arg == sx(viewport)) as u32
}

/// `void WorldTriggerInstance_Reset(WorldTriggerInstance* this)` (0x002b5898): reset the instance
/// and return the armed flag byte.
pub fn world_trigger_instance_reset(c: &mut Cpu, this: u64) -> u32 {
    let t = this as u32;
    let armed = c.lbu(EMPTY_TRIGGER_NAME) as u8;
    c.bus.write8(t.wrapping_add(0x40), armed);
    let inst = c.object::<WorldTriggerInstance>(t);
    inst.in_use = 0;
    inst.audio_handle = 0xffff_ffff;
    inst.touch = 0;
    inst.last_frame = 0xbf80_0000;
    inst.decrease = 0;
    inst.bank_ref = 0;
    inst.patch_ref = 0;
    armed as u32
}

// --- World trigger instance wrappers. ----------------------------------------------------------

/// `bool WorldTriggerInstance_TriggerToPatch(this, trigger, bank, patch, noaudio, viewport, check)`
/// (0x002b5818): forward the manager's query with all eight register lanes.
pub fn world_trigger_get_info(
    c: &mut Cpu,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    let mgr = c.lw(gp(c, 0x21e4));
    call_words64(c, WORLD_TRIGGER_GET_INFO, [mgr, a1, a2, a3, t0, t1, t2, t3])
}

/// `bool WorldTriggerInstance_SwapTriggerToString(this, trigger, string)` (0x002b5878): forward
/// to the manager's name query with all eight register lanes.
pub fn world_trigger_get_name(
    c: &mut Cpu,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    let mgr = c.lw(gp(c, 0x21e4));
    call_words64(c, WORLD_TRIGGER_GET_NAME, [mgr, a1, a2, a3, t0, t1, t2, t3])
}

// --- World trigger manager. --------------------------------------------------------------------

/// `cWorldTriggerManager* WorldTriggerManager_ctor(cWorldTriggerManager* m)` (0x002b58d0):
/// initialise the manager, allocate and construct the 40-instance array (0x1190 bytes with a
/// header word) and load the trigger definitions; returns `m`.
pub fn world_trigger_manager_ctor(c: &mut Cpu, mgr: u64) -> R<u64> {
    let this = mgr as u32;
    c.object::<Wtm>(this).num_hit_objects = 0;
    c.object::<Wtm>(this).last_hit_result = 0;
    c.object::<Wtm>(this).last_hit_checked = 0xffff_ffff;
    c.object::<Wtm>(this).last_hit_object = 0xffff_ffff;
    c.object::<Wtm>(this).monitor_triggers = 1;
    let block = call_words64(
        c,
        OPERATOR_NEW_NAMED,
        [0x1190, 0x0048_35a0, 0, 0, 0, 0, 0, 0],
    )?;
    let block = block as u32;
    let array = sx(block.wrapping_add(0x10)) as u32;
    wr32(c, block, 0x28);
    let mut p = array;
    let mut rem: i64 = 0x27;
    loop {
        call_words64(
            c,
            WORLD_TRIGGER_INSTANCE_CTOR,
            [sx(p) as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        rem -= 1;
        let more = rem != -1;
        p = sx(p.wrapping_add(WTI_SIZE)) as u32;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002b_5940);
        }
    }
    c.object::<Wtm>(this).instances = array;
    c.object::<Wtm>(this).trigger_info_file = 0;
    call_words64(
        c,
        WORLD_TRIGGER_MANAGER_LOAD_INFO,
        [mgr, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(mgr)
}

/// `cWorldTriggerInstance* WorldTriggerManager_FindFreeInstance(this)` (0x002b5b90): the first of
/// the 40 instances whose in-use word is zero, or null.
pub fn world_trigger_manager_find_free_instance(c: &mut Cpu, mgr: u32) -> u32 {
    let mut p = c.read_object::<Wtm, _>(mgr, |m| m.instances);
    let mut index: i32 = 0;
    loop {
        let active = c.read_object::<WorldTriggerInstance, _>(p, |i| i.in_use);
        index = index.wrapping_add(1);
        if active != 0 {
            let more = (index as i64) < 40;
            p = p.wrapping_add(WTI_SIZE);
            if !more {
                return 0;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002b_5b98);
            }
        } else {
            return p;
        }
    }
}

/// `cWorldTriggerInstance* WorldTriggerManager_FindInstance(this, a, b, c)` (0x002b5bc0): the
/// first in-use instance matching the three values, or null after the 40 slots.
pub fn world_trigger_manager_find_instance(
    c: &mut Cpu,
    mgr: u32,
    a: u64,
    b: u64,
    c_arg: u64,
) -> R<u32> {
    let mut off: u32 = 0;
    let mut count: i32 = 0;
    loop {
        let array = c.read_object::<Wtm, _>(mgr, |m| m.instances);
        let inst = off.wrapping_add(array);
        let active = c.read_object::<WorldTriggerInstance, _>(inst, |i| i.in_use);
        if active != 0 {
            let m = call_words64(
                c,
                WORLD_TRIGGER_INSTANCE_MATCHES,
                [sx(inst) as u64, a, b, c_arg, 0, 0, 0, 0],
            )?;
            count = count.wrapping_add(1);
            if m != 0 {
                let array2 = c.read_object::<Wtm, _>(mgr, |m| m.instances);
                return Ok(off.wrapping_add(array2));
            }
        } else {
            count = count.wrapping_add(1);
        }
        let more = (count as i64) < 40;
        off = off.wrapping_add(WTI_SIZE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_5bf8);
            }
        } else {
            return Ok(0);
        }
    }
}

/// `void WorldTriggerManager_HandleTrigger(mgr, a1, a2, a3, t0, t1, t2)` (0x002b5c68): update
/// the matching instance's radius and touch flag or fill a free instance from the arguments; the
/// 12-byte position is snapshotted before any calls and stored with w = 1.0f.
pub fn world_trigger_manager_add_trigger(
    c: &mut Cpu,
    mgr: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u32,
    t1: u32,
    pos: u32,
    radius: FpuF32,
) -> R<u32> {
    let this = mgr as u32;
    let pos0 = c.bus.read32(pos);
    let pos1 = c.bus.read32(pos.wrapping_add(4));
    let pos2 = c.bus.read32(pos.wrapping_add(8));
    let radius = radius.0;
    if c.read_object::<Wtm, _>(this, |m| m.monitor_triggers) == 0 {
        return Ok(0);
    }
    let found = call_words64(
        c,
        WORLD_TRIGGER_MANAGER_FIND_INSTANCE,
        [mgr, a1, a2, a3, 0, 0, 0, 0],
    )?;
    let inst = if found != 0 {
        let i = found as u32;
        c.object::<WorldTriggerInstance>(i).volume = radius;
        i
    } else {
        let free = call_words64(
            c,
            WORLD_TRIGGER_MANAGER_FIND_FREE,
            [mgr, a1, a2, a3, 0, 0, 0, 0],
        )?;
        let i = free as u32;
        if i == 0 {
            // The pool is full: the old body stored at null without adopting it.
            c.bus.write32(0x04, a1 as u32);
            c.bus.write32(0x00, 1);
            c.bus.write32(0x08, a2 as u32);
            c.bus.write32(0x3c, a3 as u32);
            c.bus.write32(0x0c, t0);
            c.bus.write32(0x10, radius);
            c.bus.write32(0x14, t1);
            c.bus.write32(0x20, pos0);
            c.bus.write32(0x24, pos1);
            c.bus.write32(0x28, pos2);
            c.bus.write32(0x2c, 0x3f80_0000);
            c.bus.write32(0x34, 1);
            return Ok(1);
        }
        let inst = c.object::<WorldTriggerInstance>(i);
        inst.object_ref = a1 as u32;
        inst.in_use = 1;
        inst.vol_num = a2 as u32;
        inst.viewport = a3 as u32;
        inst.audio_trigger = t0;
        inst.volume = radius;
        inst.positional = t1;
        c.bus.write32(i.wrapping_add(0x20), pos0);
        c.bus.write32(i.wrapping_add(0x24), pos1);
        c.bus.write32(i.wrapping_add(0x28), pos2);
        c.bus.write32(i.wrapping_add(0x2c), 0x3f80_0000);
        i
    };
    c.object::<WorldTriggerInstance>(inst).touch = 1;
    Ok(1)
}

/// `void WorldTriggerManager_StopAllTriggers(mgr)` (0x002b5e68): clear and stop every active
/// (word == 1) trigger instance in the 40 slots.
pub fn world_trigger_manager_stop_all(c: &mut Cpu, mgr: u32) -> R<()> {
    let mut off: u32 = 0;
    let mut rem: i32 = 0x27;
    loop {
        let array = c.read_object::<Wtm, _>(mgr, |m| m.instances);
        let slot = array.wrapping_add(off);
        let active = c.read_object::<WorldTriggerInstance, _>(slot, |i| i.in_use);
        rem = rem.wrapping_sub(1);
        if active == 1 {
            c.object::<WorldTriggerInstance>(slot).in_use = 0;
            let array2 = c.read_object::<Wtm, _>(mgr, |m| m.instances);
            let inst = sx(array2.wrapping_add(off)) as u32;
            call_words64(
                c,
                WORLD_TRIGGER_INSTANCE_STOP,
                [sx(inst) as u64, 0, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let more = (rem as i64) >= 0;
        off = off.wrapping_add(WTI_SIZE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_5e90);
            }
        } else {
            return Ok(());
        }
    }
}

/// `bool WorldTriggerManager_TriggerToPatch(this, trigger, bank, patch, noaudio, viewport, check)`
/// (0x002b63d0): clear `noaudio`, bounds-check the trigger, resolve banked/random/swap triggers,
/// and delegate unresolved types to `AdvancedTriggerToPatch` unless `check` is set.
pub fn world_trigger_manager_trigger_to_patch(
    c: &mut Cpu,
    mgr: u64,
    idx: u64,
    bank_out: u64,
    patch_out: u64,
    no_audio_out: u64,
    viewport: u64,
    check: u64,
) -> R<u64> {
    let this = mgr as u32;
    let bank_p = bank_out as u32;
    let patch_p = patch_out as u32;
    let noaudio_p = no_audio_out as u32;
    wr32(c, noaudio_p, 0);
    let count = sx(c.read_object::<Wtm, _>(this, |m| m.num_triggers));
    if !((idx as i64) < (count as i64)) {
        wr32(c, bank_p, 0);
        wr32(c, patch_p, 0);
        return Ok(0);
    }
    let table = sx(c.read_object::<Wtm, _>(this, |m| m.trigger_table));
    let s2 = (idx as u32).wrapping_shl(3);
    let entry = s2.wrapping_add(table as u32);
    let typ = c.lw(entry.wrapping_add(TTP_TYPE));
    if typ == TRIGGER_TYPE_SWAP as u64 {
        wr32(c, bank_p, typ as u32);
        wr32(c, patch_p, 0);
        return Ok(1);
    }
    if typ == TRIGGER_TYPE_BANKED as u64 {
        let obj = c.lw(entry.wrapping_add(TTP_DATA)) as u32;
        let bank = c.lw(obj.wrapping_add(RANDOM_BANK));
        wr32(c, bank_p, bank as u32);
        let table2 = sx(c.read_object::<Wtm, _>(this, |m| m.trigger_table));
        let entry2 = s2.wrapping_add(table2 as u32);
        let obj2 = c.lw(entry2.wrapping_add(TTP_DATA)) as u32;
        let patch = c.lw(obj2.wrapping_add(RANDOM_PATCH0));
        wr32(c, patch_p, patch as u32);
        return Ok(1);
    }
    if typ == TRIGGER_TYPE_RANDOM as u64 {
        let obj = c.lw(entry.wrapping_add(TTP_DATA)) as u32;
        let bank = c.lw(obj.wrapping_add(RANDOM_BANK));
        wr32(c, bank_p, bank as u32);
        let app = call_words64(
            c,
            AUDIO_SYSTEM_GET_INSTANCE,
            [sx(entry) as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        // The music system's bank manager's options (`_vb$` words: typed while live).
        let v1 = audio_vbase(c, app as u32, SsxAudio::MUSIC_SYS_VBASE);
        let v0 = vbase(c, v1);
        let rand_obj = sx(vbase(c, v0.wrapping_add(0x1d8)));
        let rnd = call_words64(c, AUDIO_RAND, [rand_obj, 0, 0, 0, 0, 0, 0, 0])?;
        let table3 = sx(c.read_object::<Wtm, _>(this, |m| m.trigger_table));
        let entry3 = s2.wrapping_add(table3 as u32);
        let obj3 = c.lw(entry3.wrapping_add(TTP_DATA)) as u32;
        let weight0 = c.lw(obj3.wrapping_add(RANDOM_WEIGHT0));
        let weight3 = c.lw(obj3.wrapping_add(RANDOM_TOTAL_WEIGHT));
        let rand15 = rnd & 0x7fff;
        let prod = (rand15 as i32).wrapping_mul(weight3 as i32) as u32;
        let q = (prod / 0x7fff) as i32 as i64;
        if q < weight0 as i64 {
            let patch = c.lw(obj3.wrapping_add(RANDOM_PATCH0));
            wr32(c, patch_p, patch as u32);
            return Ok(1);
        }
        let weight1 = c.lw(obj3.wrapping_add(RANDOM_WEIGHT1));
        let sum1 = sx((weight1 as u32).wrapping_add(weight0 as u32));
        if q < sum1 as i64 {
            let patch = c.lw(obj3.wrapping_add(RANDOM_PATCH1));
            wr32(c, patch_p, patch as u32);
            return Ok(1);
        }
        let weight2 = c.lw(obj3.wrapping_add(RANDOM_WEIGHT2));
        let sum2a = sx((weight2 as u32).wrapping_add(weight1 as u32));
        let sum2 = sx((sum2a as u32).wrapping_add(weight0 as u32));
        if q < sum2 as i64 {
            let patch = c.lw(obj3.wrapping_add(RANDOM_PATCH2));
            wr32(c, patch_p, patch as u32);
            return Ok(1);
        }
        let patch = c.lw(obj3.wrapping_add(RANDOM_PATCH3));
        wr32(c, patch_p, patch as u32);
        return Ok(1);
    }
    if check != 0 {
        return Ok(1);
    }
    call_words64(
        c,
        WORLD_TRIGGER_GET_SPECIAL_INFO,
        [mgr, idx, bank_out, patch_out, no_audio_out, viewport, 0, 0],
    )
}

/// `bool WorldTriggerManager_AdvancedTriggerToPatch(this, trigger, bank, patch, noaudio, viewport)`
/// (0x002b6550): clear the three output words and, for trigger 77, ask the PA to speak its place
/// announcement; returns the callee's full `v0` (0 for any other trigger).
pub fn world_trigger_manager_get_special_trigger_info(
    c: &mut Cpu,
    mgr: u64,
    trigger: u64,
    bank_out: u64,
    patch_out: u64,
    no_audio_out: u64,
    viewport: u64,
) -> R<u64> {
    let bank_p = bank_out as u32;
    let patch_p = patch_out as u32;
    let noaudio_p = no_audio_out as u32;
    wr32(c, bank_p, 0);
    wr32(c, patch_p, 0);
    wr32(c, noaudio_p, 0);
    if trigger != AUDIO_TRIGGER_PA {
        return Ok(0);
    }
    wr32(c, noaudio_p, 1);
    let app = call_words64(
        c,
        AUDIO_SYSTEM_GET_INSTANCE,
        [mgr, trigger, bank_out, patch_out, 0, 0, 0, 0],
    )?;
    call_words64(c, AUDIO_SYSTEM_PA_SAY, [app, 0, 1, viewport, 0, 0, 0, 0])
}

/// Owned result of `WorldTriggerManager_GetTriggerInfo`/`GetSpecialTriggerInfo`: the three
/// out-words and the answer. `None` means the callee leaves that word untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerPatch {
    /// The callee's full `v0`.
    pub found: u64,
    pub bank: Option<u32>,
    pub patch: Option<u32>,
    /// The "no audio" word; the callee always clears it first.
    pub no_audio: u32,
}

/// The owned-result core of `WorldTriggerManager_GetTriggerInfo` (0x002b63d0) for typed callers
/// whose out-record is a Rust value: the same table reads and the same guest calls as
/// `world_trigger_manager_trigger_to_patch`, with the three out-words returned instead of
/// stored. `idx` and `check` are whole 64-bit register values, `viewport` the `t1` lane that
/// only the PA announcement uses.
pub fn trigger_to_patch_value(
    c: &mut Cpu,
    mgr: u32,
    idx: u64,
    viewport: u64,
    check: u64,
) -> R<TriggerPatch> {
    let count = sx(c.read_object::<Wtm, _>(mgr, |m| m.num_triggers));
    if !((idx as i64) < (count as i64)) {
        return Ok(TriggerPatch {
            found: 0,
            bank: Some(0),
            patch: Some(0),
            no_audio: 0,
        });
    }
    let table = sx(c.read_object::<Wtm, _>(mgr, |m| m.trigger_table));
    let s2 = (idx as u32).wrapping_shl(3);
    let entry = s2.wrapping_add(table as u32);
    let typ = c.lw(entry.wrapping_add(TTP_TYPE));
    let done = |found: u64, bank: u32, patch: u32| TriggerPatch {
        found,
        bank: Some(bank),
        patch: Some(patch),
        no_audio: 0,
    };
    if typ == TRIGGER_TYPE_SWAP as u64 {
        return Ok(done(1, typ as u32, 0));
    }
    if typ == TRIGGER_TYPE_BANKED as u64 {
        let obj = c.lw(entry.wrapping_add(TTP_DATA)) as u32;
        let bank = c.lw(obj.wrapping_add(RANDOM_BANK));
        let table2 = sx(c.read_object::<Wtm, _>(mgr, |m| m.trigger_table));
        let entry2 = s2.wrapping_add(table2 as u32);
        let obj2 = c.lw(entry2.wrapping_add(TTP_DATA)) as u32;
        let patch = c.lw(obj2.wrapping_add(RANDOM_PATCH0));
        return Ok(done(1, bank as u32, patch as u32));
    }
    if typ == TRIGGER_TYPE_RANDOM as u64 {
        let obj = c.lw(entry.wrapping_add(TTP_DATA)) as u32;
        let bank = c.lw(obj.wrapping_add(RANDOM_BANK)) as u32;
        let app = call_words64(
            c,
            AUDIO_SYSTEM_GET_INSTANCE,
            [sx(entry) as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        // The music system's bank manager's options (`_vb$` words: typed while live).
        let v1 = audio_vbase(c, app as u32, SsxAudio::MUSIC_SYS_VBASE);
        let v0 = vbase(c, v1);
        let rand_obj = sx(vbase(c, v0.wrapping_add(0x1d8)));
        let rnd = call_words64(c, AUDIO_RAND, [rand_obj, 0, 0, 0, 0, 0, 0, 0])?;
        let table3 = sx(c.read_object::<Wtm, _>(mgr, |m| m.trigger_table));
        let entry3 = s2.wrapping_add(table3 as u32);
        let obj3 = c.lw(entry3.wrapping_add(TTP_DATA)) as u32;
        let weight0 = c.lw(obj3.wrapping_add(RANDOM_WEIGHT0));
        let weight3 = c.lw(obj3.wrapping_add(RANDOM_TOTAL_WEIGHT));
        let rand15 = rnd & 0x7fff;
        let prod = (rand15 as i32).wrapping_mul(weight3 as i32) as u32;
        let q = (prod / 0x7fff) as i32 as i64;
        let pick = if q < weight0 as i64 {
            RANDOM_PATCH0
        } else {
            let weight1 = c.lw(obj3.wrapping_add(RANDOM_WEIGHT1));
            let sum1 = sx((weight1 as u32).wrapping_add(weight0 as u32));
            if q < sum1 as i64 {
                RANDOM_PATCH1
            } else {
                let weight2 = c.lw(obj3.wrapping_add(RANDOM_WEIGHT2));
                let sum2a = sx((weight2 as u32).wrapping_add(weight1 as u32));
                let sum2 = sx((sum2a as u32).wrapping_add(weight0 as u32));
                if q < sum2 as i64 {
                    RANDOM_PATCH2
                } else {
                    RANDOM_PATCH3
                }
            }
        };
        let patch = c.lw(obj3.wrapping_add(pick));
        return Ok(done(1, bank, patch as u32));
    }
    if check != 0 {
        return Ok(TriggerPatch {
            found: 1,
            bank: None,
            patch: None,
            no_audio: 0,
        });
    }
    special_trigger_info_value(c, mgr as u64, idx, viewport)
}

/// The owned-result core of `WorldTriggerManager_GetSpecialTriggerInfo` (0x002b6550): all three
/// words are cleared; trigger 0x4d (the PA announcement) sets `no_audio` and asks the PA to
/// speak. The leaf `GetInstance` call takes no argument, so none of the old out-pointer residue
/// is passed.
pub fn special_trigger_info_value(
    c: &mut Cpu,
    mgr: u64,
    trigger: u64,
    viewport: u64,
) -> R<TriggerPatch> {
    let _ = mgr;
    if trigger != AUDIO_TRIGGER_PA {
        return Ok(TriggerPatch {
            found: 0,
            bank: Some(0),
            patch: Some(0),
            no_audio: 0,
        });
    }
    let app = call_words64(c, AUDIO_SYSTEM_GET_INSTANCE, [0; 8])?;
    let found = call_words64(c, AUDIO_SYSTEM_PA_SAY, [app, 0, 1, viewport, 0, 0, 0, 0])?;
    Ok(TriggerPatch {
        found,
        bank: Some(0),
        patch: Some(0),
        no_audio: 1,
    })
}

/// `int WorldTrigger_IsType5(int index)` (0x002b5838): whether the trigger's bank word, as
/// `GetTriggerInfo` resolves it (check set, so no special lookup), is 5. The `a0` the old body
/// overwrites with the manager is not an input.
pub fn world_trigger_is_type5(c: &mut Cpu, idx: u64) -> R<u32> {
    let mgr = c.lw(gp(c, 0x21e4)) as u32;
    let info = trigger_to_patch_value(c, mgr, idx, 0, 1)?;
    Ok((info.bank.unwrap_or(0) == 5) as u32)
}

/// `WorldTriggerManager_AnyTriggerFlagged(this, obj)` (0x002b6740): whether any of the first
/// four trigger ids of the world sound `obj` has flag 4 set (`IsTriggerFlag4`, stopping at the
/// first). The four ids are a Rust value (`world_sound_trigger_ids_value`).
pub fn world_trigger_manager_any_trigger_flagged(c: &mut Cpu, this: u32, obj: u32) -> R<u32> {
    call_words64(c, AUDIO_SYSTEM_GET_GAME_MODULE, [0; 8])?;
    let ids = crate::worldtriggermanager_4::world_sound_trigger_ids_value(c, obj);
    for id in ids {
        let flagged = call_words64(
            c,
            WORLD_TRIGGER_MANAGER_IS_FLAG4,
            [sx(this) as u64, sx(id) as u64, 0, 0, 0, 0, 0, 0],
        )?;
        if flagged != 0 {
            return Ok(1);
        }
    }
    Ok(0)
}

/// `int WorldTriggerManager_SwapTriggerPlaying(this, other)` (0x002b6630): count active trigger
/// instances whose audio trigger differs from `other` (a whole 64-bit register value) and whose
/// swap string is not the empty string.
pub fn world_trigger_manager_count_active_others(c: &mut Cpu, mgr: u32, other: u64) -> R<u32> {
    let mut off: u32 = 0;
    let mut count: u32 = 0;
    let mut rem: i32 = 0x27;
    loop {
        let array = c.read_object::<Wtm, _>(mgr, |m| m.instances);
        let inst = off.wrapping_add(array);
        let active = c.read_object::<WorldTriggerInstance, _>(inst, |i| i.in_use);
        rem = rem.wrapping_sub(1);
        if active == 1 {
            // `strcmp` of the swap name against the empty name, in Rust.
            let cmp = crate::sound_state::world_trigger_name_cmp(c, inst, EMPTY_TRIGGER_NAME);
            let next = count.wrapping_add(1);
            if cmp != 0 {
                let array2 = c.read_object::<Wtm, _>(mgr, |m| m.instances);
                let inst2 = off.wrapping_add(array2);
                let trigger =
                    sx(c.read_object::<WorldTriggerInstance, _>(inst2, |i| i.audio_trigger));
                if trigger != other {
                    count = next;
                }
            }
        }
        let more = (rem as i64) >= 0;
        off = off.wrapping_add(WTI_SIZE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_6670);
            }
        } else {
            return Ok(count);
        }
    }
}

/// `bool WorldTriggerManager_PlayingTriggerInstance(this, objectRef, volNum, except)`
/// (0x002b66e8): whether any active instance (other than `except` by 64-bit pointer) matches the
/// two register arguments.
pub fn world_trigger_manager_is_duplicate_active(
    c: &mut Cpu,
    mgr: u32,
    a1: u64,
    a2: u64,
    except: u64,
) -> u32 {
    let mut p = c.read_object::<Wtm, _>(mgr, |m| m.instances);
    let mut index: i32 = 0;
    loop {
        let active = c.read_object::<WorldTriggerInstance, _>(p, |i| i.in_use) == 1;

        let more = if !active {
            index = index.wrapping_add(1);
            (index as i64) < 40
        } else if sx(p) as u64 == except {
            index = index.wrapping_add(1);
            (index as i64) < 40
        } else if sx(c.read_object::<WorldTriggerInstance, _>(p, |i| i.object_ref)) != a1 {
            index = index.wrapping_add(1);
            (index as i64) < 40
        } else if sx(c.read_object::<WorldTriggerInstance, _>(p, |i| i.vol_num)) != a2 {
            index = index.wrapping_add(1);
            (index as i64) < 40
        } else {
            return 1;
        };
        p = sx(p.wrapping_add(WTI_SIZE)) as u32;
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_66f8);
            }
        } else {
            return 0;
        }
    }
}

/// `bool WorldTriggerManager_AfterCollisionTrigger(this, trigger)` (0x002b67d8): for trigger
/// indices >= 2 (unsigned 64-bit), whether the trigger data's `+4` flag word equals 1.
fn world_trigger_flag_at(c: &mut Cpu, mgr: u32, idx: u64, field: u32) -> u32 {
    if idx < 2 {
        return 0;
    }
    let table = sx(c.read_object::<Wtm, _>(mgr, |m| m.trigger_table));
    let entry = (idx as u32).wrapping_shl(3).wrapping_add(table as u32);
    let obj = c.lw(entry.wrapping_add(TTP_DATA));
    let word = c.lw((obj as u32).wrapping_add(field));
    ((word ^ 1) == 0) as u32
}

/// `WorldTriggerManager_AfterCollisionTrigger` (0x002b67d8).
pub fn world_trigger_manager_is_trigger_flag4(c: &mut Cpu, mgr: u32, idx: u64) -> u32 {
    world_trigger_flag_at(c, mgr, idx, 0x4)
}

/// `WorldTriggerManager_SyncToAnimationTrigger` (0x002b6988).
pub fn world_trigger_manager_is_trigger_flag8(c: &mut Cpu, mgr: u32, idx: u64) -> u32 {
    world_trigger_flag_at(c, mgr, idx, 0x8)
}

/// `bool WorldTriggerManager_ObjectHit(this, inst)` (0x002b6808): update the cached last checked
/// object and report whether `id` (whole 64-bit register) is in the hit-object list.
pub fn world_trigger_manager_was_played(c: &mut Cpu, mgr: u32, id: u64) -> u32 {
    let last = sx(c.read_object::<Wtm, _>(mgr, |m| m.last_hit_checked));
    if id != last {
        let count = sx(c.read_object::<Wtm, _>(mgr, |m| m.num_hit_objects));
        let mut index: i32 = (count as u32).wrapping_sub(1) as i32;
        let negative = (index as i64) < 0;
        c.object::<Wtm>(mgr).last_hit_checked = id as u32;
        if !negative {
            loop {
                // The old walk reads the list from its last entry down; a count past the
                // 200 words (the game caps it in `MarkPlayed`) reads what follows them.
                let word = if index < 200 {
                    sx(c.read_object::<Wtm, _>(mgr, |m| m.hit_objects[index as usize]))
                } else {
                    let at = mgr
                        .wrapping_add((index as u32).wrapping_shl(2))
                        .wrapping_add(WTM_HIT_OBJECTS);
                    c.peek_at(&[at], |c| c.lw(at))
                };
                let hit = word == id;
                index = index.wrapping_sub(1);
                if hit {
                    c.object::<Wtm>(mgr).last_hit_result = 1;
                    return 1;
                }
                let more = (index as i64) >= 0;
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_6848);
                    }
                } else {
                    break;
                }
            }
        }
        c.object::<Wtm>(mgr).last_hit_result = 0;
        0
    } else {
        sx(c.read_object::<Wtm, _>(mgr, |m| m.last_hit_result)) as u32
    }
}

/// `void WorldTriggerManager_AddHitObject(this, inst)` (0x002b6868): append `id` to the
/// hit-object list when it was not already there and the list is under 200 entries, clear the
/// last-object cache, and reset the result word.
pub fn world_trigger_manager_mark_played(c: &mut Cpu, mgr: u64, id: u64) -> R<()> {
    let this = mgr as u32;
    let played = call_words64(
        c,
        WORLD_TRIGGER_MANAGER_WAS_PLAYED,
        [mgr, id, 0, 0, 0, 0, 0, 0],
    )?;
    if played != 0 {
        return Ok(());
    }
    let count = sx(c.read_object::<Wtm, _>(this, |m| m.num_hit_objects));
    if (count as i64) < WTM_HIT_OBJECTS_MAX {
        if (0..200).contains(&(count as i64)) {
            c.object::<Wtm>(this).hit_objects[count as usize] = id as u32;
        } else {
            // A negative count (the game never makes one) wrote before the list;
            // that word is lent for the store.
            let slot = this
                .wrapping_add((count as u32).wrapping_shl(2))
                .wrapping_add(WTM_HIT_OBJECTS);
            c.lend_at(&[slot], |c| wr32(c, slot, id as u32));
        }
        let count2 = sx(c.read_object::<Wtm, _>(this, |m| m.num_hit_objects));
        let next = sx((count2 as u32).wrapping_add(1));
        c.object::<Wtm>(this).num_hit_objects = next as u32;
    }
    c.object::<Wtm>(this).last_hit_checked = 0xffff_ffff;
    Ok(())
}

/// `void WorldTriggerManager_ResetStates(this)` (0x002b6900): clear the hit-object count/result
/// and set both last-object cache words to -1.
pub fn world_trigger_manager_reset_played_list(c: &mut Cpu, mgr: u32) {
    c.object::<Wtm>(mgr).last_hit_result = 0;
    c.object::<Wtm>(mgr).last_hit_checked = 0xffff_ffff;
    c.object::<Wtm>(mgr).num_hit_objects = 0;
    c.object::<Wtm>(mgr).last_hit_object = 0xffff_ffff;
}

/// `bool WorldTriggerManager_ObjectRefFirstFrame(this, objectRef, inst)` (0x002b69b8): call the
/// object's animation query and detect the first frame (float result below the tracked frame).
pub fn world_trigger_manager_check_crossing(
    c: &mut Cpu,
    trigger: u32,
    state_arg: u64,
    a3: u64,
) -> R<u32> {
    let obj1 = c.lw(trigger.wrapping_add(0xc));
    if obj1 == 0 {
        return Ok(0);
    }
    let state = state_arg as u32;
    let obj2 = c.lw((obj1 as u32).wrapping_add(0xc));
    // The tracked frame is taken typed before the animation query runs.
    let threshold = FpuF32(c.read_object::<WorldTriggerInstance, _>(state, |i| i.last_frame));
    let delta = c.lh((obj2 as u32).wrapping_add(0xf0)) as u32;
    let func = c.lw((obj2 as u32).wrapping_add(0xf4)) as u32;
    let adjusted = (obj1 as u32).wrapping_add(delta);
    call_words64(
        c,
        func,
        [sx(adjusted) as u64, obj1, state_arg, a3, 0, 0, 0, 0],
    )?;
    let lt = FpuF32(c.f[0]).lt(threshold);
    crate::abi::set_fcc(c, lt);
    let cond = lt as u32;
    // The last-cond word is read typed after the query (it may have rewritten it).
    let was_zero = c.read_object::<WorldTriggerInstance, _>(state, |i| i.decrease) == 0;
    let change = if was_zero { 0 } else { cond ^ 1 };
    let f0 = c.f[0];
    let inst = c.object::<WorldTriggerInstance>(state);
    inst.decrease = cond;
    inst.last_frame = f0;
    Ok(change)
}

/// `void WorldTriggerManager_TouchAllUsed(this)` (0x002b6a68): set the touch flag of every active
/// instance (word == 1) to 1.
pub fn world_trigger_manager_flag_all_active(c: &mut Cpu, mgr: u32) {
    let mut off: u32 = 0;
    let mut rem: i32 = 0x27;
    let mut base = c.read_object::<Wtm, _>(mgr, |m| m.instances);
    loop {
        rem = rem.wrapping_sub(1);
        let slot = base.wrapping_add(off);
        let active = c.read_object::<WorldTriggerInstance, _>(slot, |i| i.in_use);
        if active == 1 {
            c.object::<WorldTriggerInstance>(slot).touch = active;
        }
        let more = (rem as i64) >= 0;
        // The old loop re-reads *mgr before delivering its back-edge event, then uses that value
        // for the next slot.
        off = off.wrapping_add(WTI_SIZE);
        if more {
            base = c.read_object::<Wtm, _>(mgr, |m| m.instances);
            if event_due(c) {
                deliver_event_here(c, 0x002b_6a78);
            }
        } else {
            return;
        }
    }
}

// --- cWorldSound. ------------------------------------------------------------------------------

/// `cWorldSound* cWorldSound_ctor(cWorldSound* this)` (0x002b6aa0): clear both 0x120-byte
/// overlap lists and copy the shared 16-byte trigger data from `0x4ff120` to each list's tail;
/// returns `this`.
pub fn c_world_sound_ctor(c: &mut Cpu, this: u64) -> u64 {
    let mut p = this as u32;
    for i in 0..2 {
        let data: [u32; 4] = std::array::from_fn(|k| {
            c.bus
                .read32(WORLD_SOUND_TRIGGER_DATA.wrapping_add(4 * k as u32))
        });
        let list = c.object::<WorldSoundList>(p);
        list.count = 0;
        list.pos = data;
        p = sx(p.wrapping_add(WORLD_SOUND_LIST_SIZE)) as u32;
        if i == 0 && event_due(c) {
            deliver_event_here(c, 0x002b_6ab8);
        }
    }
    this
}

/// `void cWorldSound_dtor(cWorldSound* this, int flags)` (0x002b6ae0): delete when `flags & 1`.
pub fn c_world_sound_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    if flags & 1 != 0 {
        call_words64(c, BUILTIN_DELETE, [this, flags & 1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `bool cWorldSound_InitWorldAudioFile(this, section)` (0x002b6b08): relocate the section's
/// emitters when present; always returns 1.
pub fn c_world_sound_on_section_loaded(c: &mut Cpu, this: u64, section: u64) -> R<u32> {
    if section != 0 {
        call_words64(
            c,
            WORLD_SOUND_RELOCATE_EMITTERS,
            [this, section, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(1)
}

/// `void cWorldSound_PurgeWorldAudioFile(this, section)` (0x002b6b30): unlink the section's
/// emitters when present.
pub fn c_world_sound_on_section_unloaded(c: &mut Cpu, this: u64, section: u64) -> R<()> {
    if section != 0 {
        call_words64(
            c,
            WORLD_SOUND_UNLINK_EMITTERS,
            [this, section, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `bool cWorldSound_CreateAudioGrid(this, list, count)` (0x002b6c90): insert every emitter entry
/// (stride 0x18) whose `+0xc` field is non-zero into the grid; returns 1.
pub fn c_world_sound_insert_emitters(c: &mut Cpu, this: u64, list: u64, count: u64) -> R<u32> {
    if (count as i64) > 0 {
        let mut entry = list;
        let mut rem = count;
        loop {
            let flag = c.lw((entry as u32).wrapping_add(0xc));
            if flag != 0 {
                call_words64(
                    c,
                    WORLD_SOUND_ADD_INSTANCE_TO_GRID,
                    [this, entry, 0, 0, 0, 0, 0, 0],
                )?;
            }
            rem = sx((rem as u32).wrapping_sub(1));
            entry = sx((entry as u32).wrapping_add(0x18));
            if rem != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x002b_6cb8);
                }
            } else {
                return Ok(1);
            }
        }
    }
    Ok(1)
}

/// `void cWorldSound_RemoveInstanceFromOverlapList(this, inst)` (0x002b77c0): clear every entry
/// equal (whole 64-bit register) to `inst` from both 0x120-byte overlap lists.
pub fn c_world_sound_remove_emitter(c: &mut Cpu, this: u32, inst: u64) {
    for list in 0..2u32 {
        let base = this.wrapping_add(list.wrapping_mul(WORLD_SOUND_LIST_SIZE));
        let count = c.read_object::<WorldSoundList, _>(base, |l| l.count) as i32 as i64;
        if count > 0 {
            let mut index: i32 = 0;
            loop {
                // The count is re-read each round, as the old body did: nothing in the loop
                // writes it, but the view must not outlive a callee that could.
                let v = crate::sound_state::world_sound_list_entry(c, base, index as u32);
                index = index.wrapping_add(1);
                if sx(v) as u64 == inst {
                    if index <= 67 {
                        c.object::<WorldSoundList>(base).ids[(index - 1) as usize] = 0;
                    } else {
                        let at = base.wrapping_add(4 * index as u32);
                        c.lend_at(&[at], |c| wr32(c, at, 0));
                    }
                }
                let more = (index as i64)
                    < (c.read_object::<WorldSoundList, _>(base, |l| l.count) as i32 as i64);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002b_7808);
                }
            }
        }
        if list == 0 && event_due(c) {
            deliver_event_here(c, 0x002b_77d8);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_world_trigger_instance_ctor(c: &mut Cpu) {
    adapt(c, e_world_trigger_instance_ctor)
}

fn e_world_trigger_instance_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_trigger_instance_ctor(c, a.d(0))))
}

fn a_world_trigger_instance_dtor(c: &mut Cpu) {
    adapt(c, e_world_trigger_instance_dtor)
}

fn e_world_trigger_instance_dtor(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_instance_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_world_trigger_instance_matches(c: &mut Cpu) {
    adapt(c, e_world_trigger_instance_matches)
}

fn e_world_trigger_instance_matches(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_instance_matches(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )))
}

fn a_world_trigger_get_info(c: &mut Cpu) {
    adapt(c, e_world_trigger_get_info)
}

fn e_world_trigger_get_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_trigger_get_info(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.d(5),
        a.d(6),
        a.d(7),
    )?))
}

fn a_world_trigger_get_name(c: &mut Cpu) {
    adapt(c, e_world_trigger_get_name)
}

fn e_world_trigger_get_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_trigger_get_name(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.d(5),
        a.d(6),
        a.d(7),
    )?))
}

fn a_world_trigger_instance_reset(c: &mut Cpu) {
    adapt(c, e_world_trigger_instance_reset)
}

fn e_world_trigger_instance_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_instance_reset(c, a.d(0))))
}

fn a_world_trigger_manager_ctor(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_ctor)
}

fn e_world_trigger_manager_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_trigger_manager_ctor(c, a.d(0))?))
}

fn a_world_trigger_manager_find_free_instance(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_find_free_instance)
}

fn e_world_trigger_manager_find_free_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_find_free_instance(
        c,
        a.w(0),
    )))
}

fn a_world_trigger_manager_find_instance(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_find_instance)
}

fn e_world_trigger_manager_find_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_find_instance(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_world_trigger_manager_add_trigger(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_add_trigger)
}

fn e_world_trigger_manager_add_trigger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_add_trigger(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.w(4),
        a.w(5),
        a.w(6),
        a.f(0),
    )?))
}

fn a_world_trigger_manager_stop_all(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_stop_all)
}

fn e_world_trigger_manager_stop_all(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_manager_stop_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_world_trigger_manager_get_trigger_info(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_get_trigger_info)
}

fn e_world_trigger_manager_get_trigger_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_trigger_manager_trigger_to_patch(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.d(5),
        a.d(6),
    )?))
}

fn a_world_trigger_manager_get_special_trigger_info(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_get_special_trigger_info)
}

fn e_world_trigger_manager_get_special_trigger_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_trigger_manager_get_special_trigger_info(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.d(5),
    )?))
}

fn a_world_trigger_manager_count_active_others(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_count_active_others)
}

fn e_world_trigger_manager_count_active_others(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_count_active_others(
        c,
        a.w(0),
        a.d(1),
    )?))
}

fn a_world_trigger_manager_is_duplicate_active(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_is_duplicate_active)
}

fn e_world_trigger_manager_is_duplicate_active(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_is_duplicate_active(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )))
}

fn a_world_trigger_manager_is_trigger_flag4(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_is_trigger_flag4)
}

fn e_world_trigger_manager_is_trigger_flag4(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_is_trigger_flag4(
        c,
        a.w(0),
        a.d(1),
    )))
}

fn a_world_trigger_manager_was_played(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_was_played)
}

fn e_world_trigger_manager_was_played(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_was_played(
        c,
        a.w(0),
        a.d(1),
    )))
}

fn a_world_trigger_manager_mark_played(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_mark_played)
}

fn e_world_trigger_manager_mark_played(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_manager_mark_played(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_world_trigger_manager_reset_played_list(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_reset_played_list)
}

fn e_world_trigger_manager_reset_played_list(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_manager_reset_played_list(c, a.w(0));
    Ok(Out::VOID)
}

fn a_world_trigger_manager_is_trigger_flag8(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_is_trigger_flag8)
}

fn e_world_trigger_manager_is_trigger_flag8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_is_trigger_flag8(
        c,
        a.w(0),
        a.d(1),
    )))
}

fn a_world_trigger_manager_check_crossing(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_check_crossing)
}

fn e_world_trigger_manager_check_crossing(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_check_crossing(
        c,
        a.w(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_world_trigger_manager_flag_all_active(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_flag_all_active)
}

fn e_world_trigger_manager_flag_all_active(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_manager_flag_all_active(c, a.w(0));
    Ok(Out::VOID)
}

fn a_c_world_sound_ctor(c: &mut Cpu) {
    adapt(c, e_c_world_sound_ctor)
}

fn e_c_world_sound_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_world_sound_ctor(c, a.d(0))))
}

fn a_c_world_sound_dtor(c: &mut Cpu) {
    adapt(c, e_c_world_sound_dtor)
}

fn e_c_world_sound_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_world_sound_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_world_sound_on_section_loaded(c: &mut Cpu) {
    adapt(c, e_c_world_sound_on_section_loaded)
}

fn e_c_world_sound_on_section_loaded(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_sound_on_section_loaded(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_c_world_sound_on_section_unloaded(c: &mut Cpu) {
    adapt(c, e_c_world_sound_on_section_unloaded)
}

fn e_c_world_sound_on_section_unloaded(c: &mut Cpu, a: &Args) -> Done {
    c_world_sound_on_section_unloaded(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_world_sound_insert_emitters(c: &mut Cpu) {
    adapt(c, e_c_world_sound_insert_emitters)
}

fn e_c_world_sound_insert_emitters(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_sound_insert_emitters(
        c,
        a.d(0),
        a.d(2),
        a.d(3),
    )?))
}

fn a_c_world_sound_remove_emitter(c: &mut Cpu) {
    adapt(c, e_c_world_sound_remove_emitter)
}

fn e_c_world_sound_remove_emitter(c: &mut Cpu, a: &Args) -> Done {
    c_world_sound_remove_emitter(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
fn a_world_trigger_is_type5(c: &mut Cpu) {
    adapt(c, e_world_trigger_is_type5)
}

fn e_world_trigger_is_type5(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_is_type5(c, a.d(1))?))
}

fn a_world_trigger_manager_any_trigger_flagged(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_any_trigger_flagged)
}

fn e_world_trigger_manager_any_trigger_flagged(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_any_trigger_flagged(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// WorldTriggerManager_ResetPlayedList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_reset_played_list(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6900;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_reset_played_list)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        world_trigger_manager_reset_played_list(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerInstance_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_instance_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b5898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_instance_reset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = world_trigger_instance_reset(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_CountActiveOthers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_count_active_others(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6630;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_count_active_others)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_trigger_manager_count_active_others(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_IsDuplicateActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_is_duplicate_active(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b66e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_is_duplicate_active)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = world_trigger_manager_is_duplicate_active(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_AnyTriggerFlagged called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_any_trigger_flagged(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6740;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_any_trigger_flagged)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_trigger_manager_any_trigger_flagged(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_IsTriggerFlag4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_is_trigger_flag4(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b67d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_is_trigger_flag4)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = world_trigger_manager_is_trigger_flag4(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_WasPlayed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_was_played(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6808;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_was_played)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = world_trigger_manager_was_played(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_MarkPlayed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_mark_played(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6868;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_mark_played)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            world_trigger_manager_mark_played(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_IsTriggerFlag8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_is_trigger_flag8(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_is_trigger_flag8)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = world_trigger_manager_is_trigger_flag8(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldSound_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_sound_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_sound_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = c_world_sound_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        c.g[V0][0] = v;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldSound_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_sound_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b6ae0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_sound_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_world_sound_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_CheckCrossing called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_check_crossing(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b69b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_check_crossing)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_trigger_manager_check_crossing(
            c,
            x1,
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerManager_AddTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_manager_add_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b5c68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_manager_add_trigger)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            x4 as u64,
            x5 as u64,
            x6 as u64,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_trigger_manager_add_trigger(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            x4,
            x5,
            x6,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_4b70,
        a_world_trigger_instance_ctor,
        "WorldTriggerInstance_ctor",
    ),
    (
        0x002b_4be0,
        a_world_trigger_instance_dtor,
        "WorldTriggerInstance_dtor",
    ),
    (
        0x002b_4c08,
        a_world_trigger_instance_matches,
        "WorldTriggerInstance_Matches",
    ),
    (
        0x002b_5818,
        a_world_trigger_get_info,
        "WorldTrigger_GetInfo",
    ),
    (
        0x002b_5838,
        a_world_trigger_is_type5,
        "WorldTrigger_IsType5",
    ),
    (
        0x002b_5878,
        a_world_trigger_get_name,
        "WorldTrigger_GetName",
    ),
    (
        0x002b_5898,
        a_world_trigger_instance_reset,
        "WorldTriggerInstance_Reset",
    ),
    (
        0x002b_58d0,
        a_world_trigger_manager_ctor,
        "WorldTriggerManager_ctor",
    ),
    (
        0x002b_5b90,
        a_world_trigger_manager_find_free_instance,
        "WorldTriggerManager_FindFreeInstance",
    ),
    (
        0x002b_5bc0,
        a_world_trigger_manager_find_instance,
        "WorldTriggerManager_FindInstance",
    ),
    (
        0x002b_5c68,
        a_world_trigger_manager_add_trigger,
        "WorldTriggerManager_AddTrigger",
    ),
    (
        0x002b_5e68,
        a_world_trigger_manager_stop_all,
        "WorldTriggerManager_StopAll",
    ),
    (
        0x002b_63d0,
        a_world_trigger_manager_get_trigger_info,
        "WorldTriggerManager_GetTriggerInfo",
    ),
    (
        0x002b_6550,
        a_world_trigger_manager_get_special_trigger_info,
        "WorldTriggerManager_GetSpecialTriggerInfo",
    ),
    (
        0x002b_6630,
        a_world_trigger_manager_count_active_others,
        "WorldTriggerManager_CountActiveOthers",
    ),
    (
        0x002b_66e8,
        a_world_trigger_manager_is_duplicate_active,
        "WorldTriggerManager_IsDuplicateActive",
    ),
    (
        0x002b_67d8,
        a_world_trigger_manager_is_trigger_flag4,
        "WorldTriggerManager_IsTriggerFlag4",
    ),
    (
        0x002b_6740,
        a_world_trigger_manager_any_trigger_flagged,
        "WorldTriggerManager_AnyTriggerFlagged",
    ),
    (
        0x002b_6808,
        a_world_trigger_manager_was_played,
        "WorldTriggerManager_WasPlayed",
    ),
    (
        0x002b_6868,
        a_world_trigger_manager_mark_played,
        "WorldTriggerManager_MarkPlayed",
    ),
    (
        0x002b_6900,
        a_world_trigger_manager_reset_played_list,
        "WorldTriggerManager_ResetPlayedList",
    ),
    (
        0x002b_6988,
        a_world_trigger_manager_is_trigger_flag8,
        "WorldTriggerManager_IsTriggerFlag8",
    ),
    (
        0x002b_69b8,
        a_world_trigger_manager_check_crossing,
        "WorldTriggerManager_CheckCrossing",
    ),
    (
        0x002b_6a68,
        a_world_trigger_manager_flag_all_active,
        "WorldTriggerManager_FlagAllActive",
    ),
    (0x002b_6aa0, a_c_world_sound_ctor, "cWorldSound_ctor"),
    (0x002b_6ae0, a_c_world_sound_dtor, "cWorldSound_dtor"),
    (
        0x002b_6b08,
        a_c_world_sound_on_section_loaded,
        "cWorldSound_OnSectionLoaded",
    ),
    (
        0x002b_6b30,
        a_c_world_sound_on_section_unloaded,
        "cWorldSound_OnSectionUnloaded",
    ),
    (
        0x002b_6c90,
        a_c_world_sound_insert_emitters,
        "cWorldSound_InsertEmitters",
    ),
    (
        0x002b_77c0,
        a_c_world_sound_remove_emitter,
        "cWorldSound_RemoveEmitter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::sound_state::{WorldTriggerManager, adopt_stale};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x25e0;
    const MAGIC: u32 = 0x5e20_004f;
    const FIX: u32 = DATA + 0x30000;
    const RESULT: u32 = FIX;

    // Script/answer/journal words in FIX+0x100..0x200.
    const CFG_ANS_NEW: u32 = FIX + 0x100;
    const CFG_ANS_FIND_INST: u32 = FIX + 0x108;
    const CFG_ANS_FIND_FREE: u32 = FIX + 0x110;
    const CFG_ANS_APP: u32 = FIX + 0x118;
    const CFG_ANS_RAND: u32 = FIX + 0x120;
    const CFG_ANS_SPECIAL: u32 = FIX + 0x128;
    const CFG_ANS_PASAY: u32 = FIX + 0x130;
    const CFG_ANS_TRIGINFO: u32 = FIX + 0x138;
    const CFG_ANS_TRIGNAME: u32 = FIX + 0x140;
    const CFG_ANS_WASPLAYED: u32 = FIX + 0x148;
    const J_GETINFO_T0: u32 = FIX + 0x150;
    const J_GETNAME_T0: u32 = FIX + 0x170;
    const J_SPECIAL_T0: u32 = FIX + 0x190;
    const J_SPECIAL_T1: u32 = FIX + 0x198;
    const CFG_POS_ADDR: u32 = FIX + 0x1a0;
    const CFG_MUTATE_FIND: u32 = FIX + 0x1a4;
    const CFG_MUTATE_FREE: u32 = FIX + 0x1a8;
    const CFG_POS_NEW0: u32 = FIX + 0x1ac;
    const CFG_POS_NEW1: u32 = FIX + 0x1b0;
    const CFG_POS_NEW2: u32 = FIX + 0x1b4;
    const CFG_MUTATE_F12: u32 = FIX + 0x1b8;
    const CFG_F12_NEW: u32 = FIX + 0x1bc;
    const CFG_STRCMP_MUTATE: u32 = FIX + 0x1c0;
    const CFG_MGR_ADDR: u32 = FIX + 0x1c4;
    const CFG_ALT_ARRAY: u32 = FIX + 0x1c8;
    const CFG_MATCH_TARGET: u32 = FIX + 0x1d0;
    const CFG_SPECIAL_MARK: u32 = FIX + 0x1d8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(at.wrapping_add(i), r.next_u32());
        }
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    fn raw_args(c: &mut Cpu, a: &[u64]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, r) in R.iter().enumerate() {
            c.g[*r][0] = a.get(i).copied().unwrap_or(0);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! fake_u32 {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                let v: u32 = $body;
                $c.g[V0][0] = sx(v);
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! fake_u64 {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                let v: u64 = $body;
                $c.g[V0][0] = v;
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    fake_u32!(fake_delete, s10, f_00317e50__generated, |c| 0);
    fake_u32!(fake_instance_ctor, s08, f_002b4b70__generated, |c| 0);
    fake_u32!(fake_load_info, s08, f_002b5a18__generated, |c| 0);
    fake_u32!(fake_stop, s08, f_002b5758__generated, |c| 0);
    fake_u32!(fake_relocate, s08, f_002b6b50__generated, |c| 0);
    fake_u32!(fake_unlink, s08, f_002b6c20__generated, |c| 0);
    fake_u32!(fake_add_grid, s08, f_002b7318__generated, |c| 0);
    fake_u64!(fake_new_named, s10, f_00317e30__generated, |c| c
        .bus
        .read64(CFG_ANS_NEW));
    fake_u64!(fake_get_instance, s07, f_0028b180__generated, |c| c
        .bus
        .read64(CFG_ANS_APP));
    fake_u64!(fake_audio_rand, s08, f_002adf60__generated, |c| c
        .bus
        .read64(CFG_ANS_RAND));
    fake_u64!(fake_pasay, s08, f_002a34d0__generated, |c| c
        .bus
        .read64(CFG_ANS_PASAY));
    fake_u64!(fake_was_played, s08, f_002b6808__generated, |c| c
        .bus
        .read64(CFG_ANS_WASPLAYED));

    fn fake_matches(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let target = c.bus.read64(CFG_MATCH_TARGET);
        let v = if c.g[A0][0] == target { 1u32 } else { 0u32 };
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(CFG_MUTATE_FIND) != 0 {
            let pos = c.bus.read32(CFG_POS_ADDR);
            if pos != 0 {
                let p0 = c.bus.read32(CFG_POS_NEW0);
                let p1 = c.bus.read32(CFG_POS_NEW1);
                let p2 = c.bus.read32(CFG_POS_NEW2);
                c.bus.write32(pos, p0);
                c.bus.write32(pos.wrapping_add(4), p1);
                c.bus.write32(pos.wrapping_add(8), p2);
            }
            if c.bus.read32(CFG_MUTATE_F12) != 0 {
                c.f[12] = c.bus.read32(CFG_F12_NEW);
            }
        }
        let v = c.bus.read64(CFG_ANS_FIND_INST);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(CFG_MUTATE_FREE) != 0 {
            let pos = c.bus.read32(CFG_POS_ADDR);
            if pos != 0 {
                let p0 = c.bus.read32(CFG_POS_NEW0);
                let p1 = c.bus.read32(CFG_POS_NEW1);
                let p2 = c.bus.read32(CFG_POS_NEW2);
                c.bus.write32(pos, p0);
                c.bus.write32(pos.wrapping_add(4), p1);
                c.bus.write32(pos.wrapping_add(8), p2);
            }
        }
        let v = c.bus.read64(CFG_ANS_FIND_FREE);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_trigger_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for i in 0..4u32 {
            c.bus.write64(J_GETINFO_T0 + 8 * i, c.g[T0 + i as usize][0]);
        }
        let v = c.bus.read64(CFG_ANS_TRIGINFO);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_trigger_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for i in 0..4u32 {
            c.bus.write64(J_GETNAME_T0 + 8 * i, c.g[T0 + i as usize][0]);
        }
        let v = c.bus.read64(CFG_ANS_TRIGNAME);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_special(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(J_SPECIAL_T0, c.g[T0][0]);
        c.bus.write64(J_SPECIAL_T1, c.g[T1][0]);
        let mark = c.bus.read32(CFG_SPECIAL_MARK);
        if mark != 0 {
            let a2 = c.g[A2][0] as u32;
            let a3 = c.g[A3][0] as u32;
            c.sw(a2, mark as u64);
            c.sw(a3, (mark ^ 0xffff_ffff) as u64);
        }
        let v = c.bus.read64(CFG_ANS_SPECIAL);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strcmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(CFG_STRCMP_MUTATE) != 0 {
            let mgr = c.bus.read32(CFG_MGR_ADDR);
            let alt = c.bus.read32(CFG_ALT_ARRAY);
            if mgr != 0 && alt != 0 {
                c.bus.write32(mgr, alt);
                c.bus.write32(CFG_STRCMP_MUTATE, 0);
            }
        }
        let a = c.g[A0][0] as u32;
        let b = c.bus.read8(a);
        let v = if b == 0 { 0u32 } else { 1u32 };
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! arm_slot {
        ($module:ident, $slot:ident, $fake:ident) => {
            hook(
                ssx3_game_base::ports::named(stringify!(ssx3_ee::$module::$slot)),
                $fake,
            );
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            arm_slot!(s10, OVERRIDE_00317E50, fake_delete);
            arm_slot!(s10, OVERRIDE_00317E30, fake_new_named);
            arm_slot!(s07, OVERRIDE_0028B180, fake_get_instance);
            arm_slot!(s15, OVERRIDE_004165A8, fake_strcmp);
            arm_slot!(s08, OVERRIDE_002B4B70, fake_instance_ctor);
            arm_slot!(s08, OVERRIDE_002B4C08, fake_matches);
            arm_slot!(s08, OVERRIDE_002B5A18, fake_load_info);
            arm_slot!(s08, OVERRIDE_002B5B90, fake_find_free);
            arm_slot!(s08, OVERRIDE_002B5BC0, fake_find_instance);
            arm_slot!(s08, OVERRIDE_002B5758, fake_stop);
            arm_slot!(s08, OVERRIDE_002B63D0, fake_get_trigger_info);
            arm_slot!(s08, OVERRIDE_002B65B0, fake_get_trigger_name);
            arm_slot!(s08, OVERRIDE_002B6550, fake_special);
            arm_slot!(s08, OVERRIDE_002B6808, fake_was_played);
            arm_slot!(s08, OVERRIDE_002B6B50, fake_relocate);
            arm_slot!(s08, OVERRIDE_002B6C20, fake_unlink);
            arm_slot!(s08, OVERRIDE_002B7318, fake_add_grid);
            arm_slot!(s08, OVERRIDE_002ADF60, fake_audio_rand);
            arm_slot!(s08, OVERRIDE_002A34D0, fake_pasay);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run_leaf(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    fn run_calls_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            count_others_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- WorldTriggerInstance_ctor / dtor / Matches / Reset. -------------------------------------

    v0_pair!(new_instance_ctor, a_world_trigger_instance_ctor);

    // Branches: none; clears the instance fields, copies the global empty-name byte and returns
    // this.
    #[test]
    fn world_trigger_instance_ctor_boundary() {
        run_leaf(new_instance_ctor, 40, &|c, r, seed| {
            c.pc = 0x002b_4b70;
            let this = FIX + 0x1000;
            fill_random(c, r, this, WTI_SIZE / 4);
            let armed = if seed % 3 == 0 {
                0
            } else {
                (r.next_u32() & 0xff) as u8
            };
            put8(c, EMPTY_TRIGGER_NAME as u32, armed);
            c.g[A0][0] = sx(this);
        });
    }

    // Branches: flags & 1 zero (no delete) and nonzero (delete, including high-word-only bits).
    #[test]
    fn world_trigger_instance_dtor_boundary() {
        run_calls(
            a_world_trigger_instance_dtor,
            0x002b_4be0,
            40,
            &|c, r, seed| {
                let this = FIX + 0x1000;
                let flags: u64 = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff_ffff_ffff,
                    5 => 0x1_0000_0001,
                    _ => rand64(r) | 1,
                };
                c.g[A0][0] = sx(this);
                c.g[A1][0] = flags;
                c.g[A2][0] = rand64(r);
                c.g[A3][0] = rand64(r);
            },
        );
    }

    v0_pair!(new_instance_matches, a_world_trigger_instance_matches);

    // Branches: mismatch at +4, at +8, at +0x3c, all match, and non-canonical high words in the
    // 64-bit comparisons.
    #[test]
    fn world_trigger_instance_matches_boundary() {
        run_leaf(new_instance_matches, 60, &|c, r, seed| {
            c.pc = 0x002b_4c08;
            let t = FIX + 0x1000;
            fill_random(c, r, t, 0x40 / 4);
            let w4 = (r.next_u32() & 0x7fff_ffff) | 1;
            let w8 = (r.next_u32() & 0x7fff_ffff) | 2;
            let wc = (r.next_u32() & 0x7fff_ffff) | 4;
            put32(c, t + WTI_OBJECT_REF, w4);
            put32(c, t + WTI_VOL_NUM, w8);
            put32(c, t + WTI_VIEWPORT, wc);
            let s4 = sx(w4) as u64;
            let s8 = sx(w8) as u64;
            let sc = sx(wc) as u64;
            let (mut a, mut b, mut k) = (s4, s8, sc);
            match seed % 6 {
                0 => a = s4 | (1u64 << 33),
                1 => b = s8 | (1u64 << 34),
                2 => {}
                3 => k = sc ^ 1,
                4 => k = sc | (1u64 << 35),
                _ => {
                    a = raw_or(s4, r);
                    b = s8;
                    k = sc;
                }
            }
            c.g[A0][0] = sx(t);
            c.g[A1][0] = a;
            c.g[A2][0] = b;
            c.g[A3][0] = k;
        });
    }

    fn raw_or(v: u64, r: &mut Rng) -> u64 {
        if r.next_u32() & 1 == 0 { v } else { v | 1 }
    }

    v0_pair!(new_instance_reset, a_world_trigger_instance_reset);

    // Branches: none; clears the tail fields, stores the armed global byte and returns it.
    #[test]
    fn world_trigger_instance_reset_boundary() {
        run_leaf(new_instance_reset, 32, &|c, r, seed| {
            c.pc = 0x002b_5898;
            let this = FIX + 0x1000;
            fill_random(c, r, this, WTI_SIZE / 4);
            let armed = if seed % 3 == 0 {
                0xff
            } else {
                (r.next_u32() & 0xff) as u8
            };
            put8(c, EMPTY_TRIGGER_NAME as u32, armed);
            c.g[A0][0] = sx(this);
        });
    }

    // --- WorldTrigger_GetInfo / GetName wrappers. ----------------------------------------------

    v0_pair!(new_trigger_get_info, a_world_trigger_get_info);

    // Branches: one forwarding call; all eight incoming lanes are forwarded whole and the full
    // 64-bit v0 is returned. The fake journals t0-t3.
    #[test]
    fn world_trigger_get_info_boundary() {
        run_calls(new_trigger_get_info, 0x002b_5818, 32, &|c, r, _seed| {
            let mgr = FIX + 0x1000;
            put32(c, GAME_GP + 0x21e4, mgr);
            put64(c, CFG_ANS_TRIGINFO, rand64(r));
            let args = [
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
            ];
            raw_args(c, &args);
        });
    }

    v0_pair!(new_trigger_get_name, a_world_trigger_get_name);

    // Branches: one forwarding call; all eight incoming lanes are forwarded whole and the full
    // 64-bit v0 is returned. The fake journals t0-t3.
    #[test]
    fn world_trigger_get_name_boundary() {
        run_calls(new_trigger_get_name, 0x002b_5878, 32, &|c, r, _seed| {
            let mgr = FIX + 0x1000;
            put32(c, GAME_GP + 0x21e4, mgr);
            put64(c, CFG_ANS_TRIGNAME, rand64(r));
            let args = [
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
                rand64(r),
            ];
            raw_args(c, &args);
        });
    }

    // --- WorldTriggerManager_ctor. -------------------------------------------------------------

    v0_pair!(new_manager_ctor, a_world_trigger_manager_ctor);

    // Branches: none beyond the fixed 40-instance loop; allocator answer (with high garbage),
    // header write, 40 ctor calls 0x70 apart, array pointer store, file pointer clear, load call
    // and full this return.
    #[test]
    fn world_trigger_manager_ctor_boundary() {
        run_calls(new_manager_ctor, 0x002b_58d0, 16, &|c, r, _seed| {
            let mgr = FIX + 0x1000;
            let block = FIX + 0x2000;
            fill_random(c, r, mgr, 0x344 / 4);
            fill_random(c, r, block, 0x1190 / 4);
            put64(
                c,
                CFG_ANS_NEW,
                sx(block) as u64 | ((r.next_u32() as u64) << 32),
            );
            c.g[A0][0] = sx(mgr);
        });
    }

    // --- WorldTriggerManager_FindFreeInstance / FindInstance. ----------------------------------

    v0_pair!(new_find_free, a_world_trigger_manager_find_free_instance);

    // Branches: first slot free, a later slot free, and all 40 active (returns 0).
    #[test]
    fn world_trigger_manager_find_free_instance_boundary() {
        run_leaf(new_find_free, 80, &|c, r, seed| {
            c.pc = 0x002b_5b90;
            let mgr = FIX + 0x1000;
            let array = FIX + 0x2000;
            fill_random(c, r, mgr, 0x20 / 4);
            fill_random(c, r, array, 40 * WTI_SIZE / 4);
            let mode = seed % 4;
            for i in 0..40u32 {
                let slot = array + i * WTI_SIZE;
                let active = if mode == 0 {
                    1 + (r.next_u32() % 0x7fff_ffff)
                } else if mode == 1 {
                    if i == (seed / 4) % 40 {
                        0
                    } else {
                        1 + (r.next_u32() & 0xffff)
                    }
                } else if mode == 2 {
                    if i == 0 { 0 } else { 1 }
                } else if i == 39 {
                    0
                } else {
                    1 + (r.next_u32() & 0xffff)
                };
                put32(c, slot, active);
            }
            put32(c, mgr, array);
            c.g[A0][0] = sx(mgr);
        });
    }

    v0_pair!(new_find_instance, a_world_trigger_manager_find_instance);

    // Branches: all empty, empty slots skipped, matching instance at first/late slot (reloads the
    // array pointer), no match after 40 slots.
    #[test]
    fn world_trigger_manager_find_instance_boundary() {
        run_calls(new_find_instance, 0x002b_5bc0, 60, &|c, r, seed| {
            let mgr = FIX + 0x1000;
            let array = FIX + 0x2000;
            fill_random(c, r, mgr, 0x20 / 4);
            fill_random(c, r, array, 40 * WTI_SIZE / 4);
            let mode = seed % 5;
            let mut target = 0u32;
            for i in 0..40u32 {
                let slot = array + i * WTI_SIZE;
                let active = match mode {
                    0 => 0,
                    1 => {
                        if i == 0 {
                            0
                        } else {
                            1
                        }
                    }
                    2 => 1,
                    3 => {
                        if i % 3 == 0 {
                            1
                        } else {
                            0
                        }
                    }
                    _ => 1,
                };
                put32(c, slot, active);
                if active != 0 && i < 40 {
                    if mode == 1 && i == 1 {
                        target = slot;
                    }
                    if mode == 2 && i == 37 {
                        target = slot;
                    }
                    if mode == 3 && i == 18 {
                        target = slot;
                    }
                }
            }
            if mode == 4 || mode == 0 {
                target = FIX + 0xf000;
            }
            put32(c, mgr, array);
            put64(c, CFG_MATCH_TARGET, sx(target) as u64);
            raw_args(
                c,
                &[sx(mgr) as u64, rand64(r), rand64(r), rand64(r), 0, 0, 0, 0],
            );
        });
    }

    // --- WorldTriggerManager_AddTrigger. -------------------------------------------------------

    v0_pair!(new_add_trigger, a_world_trigger_manager_add_trigger);

    // Branches: monitor disabled (0, no calls); existing instance (radius/touch update, with
    // f12/f13 snapshot); new instance (FindFreeInstance, all fields and the 4-word position);
    // position and f12 mutation during the calls must not affect the snapshot.
    #[test]
    fn world_trigger_manager_add_trigger_boundary() {
        run_calls(new_add_trigger, 0x002b_5c68, 90, &|c, r, seed| {
            let mgr = FIX + 0x1000;
            let pos = FIX + 0x2000;
            let existing = FIX + 0x3000;
            let free = FIX + 0x4000;
            fill_random(c, r, mgr, 0x344 / 4);
            fill_random(c, r, pos, 0x20 / 4);
            fill_random(c, r, existing, 0x80 / 4);
            fill_random(c, r, free, 0x80 / 4);
            let mode = seed % 6;
            put32(
                c,
                mgr + WTM_MONITOR_TRIGGERS,
                if mode == 0 { 0 } else { r.next_u32() | 1 },
            );
            let finds = matches!(mode, 1 | 5);
            put64(
                c,
                CFG_ANS_FIND_INST,
                if finds { sx(existing) as u64 } else { 0 },
            );
            put64(c, CFG_ANS_FIND_FREE, sx(free) as u64);
            put32(c, CFG_POS_ADDR, pos);
            put32(c, CFG_MUTATE_FIND, matches!(mode, 2 | 5) as u32);
            put32(c, CFG_MUTATE_FREE, matches!(mode, 3 | 4) as u32);
            put32(c, CFG_POS_NEW0, r.next_u32());
            put32(c, CFG_POS_NEW1, r.next_u32());
            put32(c, CFG_POS_NEW2, r.next_u32());
            put32(c, CFG_MUTATE_F12, matches!(mode, 2 | 3 | 4 | 5) as u32);
            put32(c, CFG_F12_NEW, r.next_u32());
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            raw_args(
                c,
                &[
                    sx(mgr) as u64,
                    rand64(r),
                    rand64(r),
                    rand64(r),
                    rand64(r),
                    rand64(r),
                    sx(pos) as u64,
                    rand64(r),
                ],
            );
        });
    }

    // A full pool (FindFree answered null) stores at null without adopting it.
    #[test]
    fn world_trigger_manager_add_trigger_full_pool() {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 7, MAGIC as u64 ^ 0x002b_5c68, 0);
        c.pc = 0x002b_5c68;
        c.g[RA][0] = sx(0x0040_0000);
        arm(&mut c);
        let mgr = FIX + 0x1000;
        let pos = FIX + 0x2000;
        fill_random(&mut c, &mut r, mgr, 0x344 / 4);
        fill_random(&mut c, &mut r, pos, 0x20 / 4);
        put32(&mut c, mgr + WTM_MONITOR_TRIGGERS, 1);
        put64(&mut c, CFG_ANS_FIND_INST, 0);
        put64(&mut c, CFG_ANS_FIND_FREE, 0);
        put32(&mut c, CFG_POS_ADDR, pos);
        raw_args(
            &mut c,
            &[
                sx(mgr) as u64,
                0x1111,
                0x2222,
                0x3333,
                0,
                0,
                sx(pos) as u64,
                0,
            ],
        );
        a_world_trigger_manager_add_trigger(&mut c);
        assert!(c.live_object::<WorldTriggerInstance>(0).is_none());
        assert_eq!(c.bus.read32(0x04), 0x1111);
        assert_eq!(c.bus.read32(0x00), 1);
    }

    // --- WorldTriggerManager_StopAll. ----------------------------------------------------------

    // Branches: active == 1 stops/clears each slot (reloading the array pointer), active != 1
    // skips; all 40 slots are walked.
    #[test]
    fn world_trigger_manager_stop_all_boundary() {
        run_calls(
            a_world_trigger_manager_stop_all,
            0x002b_5e68,
            40,
            &|c, r, seed| {
                let mgr = FIX + 0x1000;
                let array = FIX + 0x2000;
                fill_random(c, r, mgr, 0x20 / 4);
                fill_random(c, r, array, 40 * WTI_SIZE / 4);
                for i in 0..40u32 {
                    let slot = array + i * WTI_SIZE;
                    let active = match (seed as u32 + i) % 5 {
                        0 => 1,
                        1 => 0,
                        2 => 2,
                        3 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, slot, active);
                }
                put32(c, mgr, array);
                c.g[A0][0] = sx(mgr);
            },
        );
    }

    // --- WorldTriggerManager_TriggerToPatch / GetSpecialTriggerInfo. ----------------------------

    v0_pair!(
        new_trigger_to_patch,
        a_world_trigger_manager_get_trigger_info
    );

    // Branches: index out of range; swap (type 3); banked (type 1); random (type 2) all four
    // weight buckets with the app/rand pointer chain; unknown type with check set and clear
    // (delegating to the special fake, which journals t0/t1 and marks the output pointers);
    // high-word garbage in the output pointer arguments.
    #[test]
    fn world_trigger_manager_get_trigger_info_boundary() {
        run_calls(new_trigger_to_patch, 0x002b_63d0, 120, &|c, r, seed| {
            let mgr = FIX + 0x1000;
            let table = FIX + 0x2000;
            let obj1 = FIX + 0x3000;
            let obj2 = FIX + 0x3100;
            let app = FIX + 0x5000;
            let p1 = FIX + 0x5100;
            let p2 = FIX + 0x5200;
            let rand_obj = FIX + 0x5300;
            let bank_ptr = FIX + 0x6100;
            let patch_ptr = FIX + 0x6104;
            let noaudio_ptr = FIX + 0x6108;
            fill_random(c, r, mgr, 0x344 / 4);
            fill_random(c, r, table, 0x60 / 4);
            fill_random(c, r, obj1, 0x80 / 4);
            fill_random(c, r, obj2, 0x80 / 4);
            fill_random(c, r, bank_ptr, 0x10 / 4);
            put32(c, mgr + WTM_TRIGGER_TABLE, table);
            put32(c, mgr + WTM_NUM_TRIGGERS, 5);
            // Entry 0: swap; entry 1: banked; entry 2: random; entry 3/4: unknown.
            put32(c, table + 0 * 8 + TTP_TYPE, 3);
            put32(c, table + 0 * 8 + TTP_DATA, obj1);
            put32(c, table + 1 * 8 + TTP_TYPE, 1);
            put32(c, table + 1 * 8 + TTP_DATA, obj1);
            put32(c, table + 2 * 8 + TTP_TYPE, 2);
            put32(c, table + 2 * 8 + TTP_DATA, obj2);
            put32(c, table + 3 * 8 + TTP_TYPE, 4);
            put32(c, table + 3 * 8 + TTP_DATA, obj1);
            put32(c, table + 4 * 8 + TTP_TYPE, 0);
            put32(c, table + 4 * 8 + TTP_DATA, obj2);
            put32(c, obj2 + RANDOM_WEIGHT0, 100);
            put32(c, obj2 + RANDOM_WEIGHT1, 100);
            put32(c, obj2 + RANDOM_WEIGHT2, 100);
            put32(c, obj2 + RANDOM_TOTAL_WEIGHT, 0x7fff);
            put32(c, app + 0x118, p1);
            put32(c, p1, p2);
            put32(c, p2 + 0x1d8, rand_obj);
            put64(
                c,
                CFG_ANS_APP,
                sx(app) as u64 | ((r.next_u32() as u64) << 32),
            );
            let mode = seed % 12;
            let idx: u64 = match mode {
                0 => 7,
                1 => 0,
                2 => 1,
                3..=6 => 2,
                7 => 3,
                8 => 3,
                9 => 4,
                10 => 3,
                _ => 2,
            };
            let check: u64 = match mode {
                0 => r.next_u32() as u64,
                7 => 1,
                8 => 0,
                9 => 0,
                10 => 0xffff_ffff_ffff_ffff,
                11 => 0,
                _ => 0,
            };
            if matches!(mode, 3..=6 | 11) {
                let chosen = match mode {
                    3 => 50u32,
                    4 => 150,
                    5 => 250,
                    6 => 500,
                    _ => r.next_u32() & 0x7fff,
                };
                put64(
                    c,
                    CFG_ANS_RAND,
                    (chosen as u64) | ((r.next_u32() as u64) << 32),
                );
            }
            put32(c, CFG_SPECIAL_MARK, 0x5a5a_1234);
            put64(c, CFG_ANS_SPECIAL, rand64(r));
            let high = |v: u64, r: &mut Rng| -> u64 {
                if r.next_u32() & 1 == 0 {
                    v
                } else {
                    v | 1u64 << 32
                }
            };
            raw_args(
                c,
                &[
                    sx(mgr) as u64,
                    idx,
                    high(sx(bank_ptr) as u64, r),
                    high(sx(patch_ptr) as u64, r),
                    high(sx(noaudio_ptr) as u64, r),
                    rand64(r) | 1,
                    check,
                    rand64(r),
                ],
            );
        });
    }

    v0_pair!(
        new_special_info,
        a_world_trigger_manager_get_special_trigger_info
    );

    // Branches: trigger == 0x4d (zero outputs, noaudio=1, two forwarding calls with high-word
    // garbage in mgr/pointers/viewport) and any other trigger (zeros only, no calls; includes a
    // high-word-only 0x4d that must not match the 64-bit compare).
    #[test]
    fn world_trigger_manager_get_special_trigger_info_boundary() {
        run_calls(new_special_info, 0x002b_6550, 80, &|c, r, seed| {
            let bank_ptr = FIX + 0x6100;
            let patch_ptr = FIX + 0x6104;
            let noaudio_ptr = FIX + 0x6108;
            fill_random(c, r, bank_ptr, 0x10 / 4);
            let trigger: u64 = match seed % 8 {
                0 => 0x4d,
                1 => 0,
                2 => 0x4c,
                3 => 0x4e,
                4 => 0x1_0000_004d,
                5 => 0x4d,
                6 => 0xffff_ffff_ffff_ffff,
                _ => 0x4d,
            };
            put64(c, CFG_ANS_APP, rand64(r));
            put64(c, CFG_ANS_PASAY, rand64(r));
            let high = |v: u64, r: &mut Rng| -> u64 {
                if r.next_u32() & 1 == 0 {
                    v
                } else {
                    v | 1u64 << 32
                }
            };
            raw_args(
                c,
                &[
                    rand64(r),
                    trigger,
                    high(sx(bank_ptr) as u64, r),
                    high(sx(patch_ptr) as u64, r),
                    high(sx(noaudio_ptr) as u64, r),
                    rand64(r) | 1,
                    rand64(r),
                    rand64(r),
                ],
            );
        });
    }

    // --- WorldTriggerManager_CountActiveOthers. ------------------------------------------------

    v0_pair!(
        new_count_others,
        a_world_trigger_manager_count_active_others
    );

    // Branches: inactive slot, active slot with empty name (strcmp 0), active non-empty name with
    // trigger number equal to `other` (skip), active non-empty different (count), high-word
    // non-canonical `other` (never equal), and the strcmp fake repointing the manager's array
    // pointer mid-walk on some seeds.
    fn count_others_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_65a8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn world_trigger_manager_count_active_others_boundary() {
        run_calls_mapped(new_count_others, 0x002b_6630, 100, &|c, r, seed| {
            let mgr = FIX + 0x1000;
            let array = FIX + 0x2000;
            let alt = FIX + 0x4000;
            fill_random(c, r, mgr, 0x20 / 4);
            fill_random(c, r, array, 40 * WTI_SIZE / 4);
            fill_random(c, r, alt, 40 * WTI_SIZE / 4);
            for i in 0..40u32 {
                let slot = array + i * WTI_SIZE;
                let active = match (seed as u32 + i) % 4 {
                    0 => 1,
                    1 => 1,
                    2 => 0,
                    _ => r.next_u32() | 2,
                };
                put32(c, slot, active);
                if active == 1 {
                    let b = if (seed as u32 + i) % 3 == 0 {
                        0u8
                    } else {
                        1 + (r.next_u32() & 0xfe) as u8
                    };
                    put8(c, slot + WTI_SWAP_STRING, b);
                    let trig = match (seed as u32 + i) % 3 {
                        0 => 5u32,
                        1 => 0xffff_ffff,
                        _ => 7,
                    };
                    put32(c, slot + WTI_AUDIO_TRIGGER, trig);
                }
                let alt_slot = alt + i * WTI_SIZE;
                put32(c, alt_slot, 0);
                put32(c, alt_slot + WTI_AUDIO_TRIGGER, r.next_u32());
            }
            put32(c, mgr, array);
            let other: u64 = match seed % 4 {
                0 => rand64(r) | (1u64 << 32),
                1 => 5u64,
                2 => sx(0xffff_ffff) as u64,
                _ => rand64(r) | 1,
            };
            // The compare is in Rust on the typed side (no `strcmp` call to change the
            // array pointer through), so the mid-walk repoint is not armed; the walk
            // still re-reads the array pointer after every compare.
            put32(c, CFG_STRCMP_MUTATE, 0);
            put32(c, CFG_MGR_ADDR, mgr);
            put32(c, CFG_ALT_ARRAY, alt);
            c.g[A0][0] = sx(mgr);
            c.g[A1][0] = other;
        });
    }

    // --- WorldTriggerManager_IsDuplicateActive. ------------------------------------------------

    v0_pair!(
        new_is_duplicate,
        a_world_trigger_manager_is_duplicate_active
    );

    // Branches: inactive slots; active instance equal to except (skipped); +4 mismatch; +8
    // mismatch; matching instance found; no match after 40; full 64-bit comparisons of a1/a2 and
    // the except pointer.
    #[test]
    fn world_trigger_manager_is_duplicate_active_boundary() {
        run_leaf(new_is_duplicate, 100, &|c, r, seed| {
            c.pc = 0x002b_66e8;
            let mgr = FIX + 0x1000;
            let array = FIX + 0x2000;
            fill_random(c, r, mgr, 0x20 / 4);
            fill_random(c, r, array, 40 * WTI_SIZE / 4);
            for i in 0..40u32 {
                put32(
                    c,
                    array + i * WTI_SIZE,
                    match (seed as u32 + i) % 4 {
                        0 => 1,
                        1 => 0,
                        2 => 2,
                        _ => r.next_u32(),
                    },
                );
            }
            put32(c, mgr, array);
            let val1 = (r.next_u32() & 0x7fff_ffff) as u64;
            let val2 = (r.next_u32() & 0x7fff_ffff) as u64;
            let k = (seed as u32 % 40) as u32;
            let slot = array + k * WTI_SIZE;
            let mut a1 = sx(val1 as u32) as u64;
            let mut a2 = sx(val2 as u32) as u64;
            let mut except = sx(FIX + 0x7000) as u64;
            match seed % 6 {
                0 => {
                    for i in 0..40u32 {
                        put32(c, array + i * WTI_SIZE, 0);
                    }
                }
                1 => {
                    put32(c, slot, 1);
                    put32(c, slot + WTI_OBJECT_REF, val1 as u32);
                    put32(c, slot + WTI_VOL_NUM, val2 as u32);
                }
                2 => {
                    put32(c, slot, 1);
                    put32(c, slot + WTI_OBJECT_REF, (val1 as u32).wrapping_add(1));
                    put32(c, slot + WTI_VOL_NUM, val2 as u32);
                }
                3 => {
                    put32(c, slot, 1);
                    put32(c, slot + WTI_OBJECT_REF, val1 as u32);
                    put32(c, slot + WTI_VOL_NUM, (val2 as u32).wrapping_add(1));
                }
                4 => {
                    put32(c, slot, 1);
                    put32(c, slot + WTI_OBJECT_REF, val1 as u32);
                    put32(c, slot + WTI_VOL_NUM, val2 as u32);
                    except = sx(slot) as u64;
                }
                _ => {
                    put32(c, slot, 1);
                    put32(c, slot + WTI_OBJECT_REF, val1 as u32);
                    put32(c, slot + WTI_VOL_NUM, val2 as u32);
                    match r.next_u32() % 3 {
                        0 => except = sx(slot) as u64 | (1u64 << 32),
                        1 => a1 |= 1u64 << 32,
                        _ => a2 |= 1u64 << 32,
                    }
                }
            }
            raw_args(c, &[sx(mgr) as u64, a1, a2, except, 0, 0, 0, 0]);
        });
    }

    // --- WorldTriggerManager_IsTriggerFlag4 / Flag8. -------------------------------------------

    v0_pair!(new_flag4, a_world_trigger_manager_is_trigger_flag4);

    // Branches: index 0/1 early return; index >= 2 with flag word 1 (true) or other (false);
    // high-word index >= 2 using the low-word offset.
    #[test]
    fn world_trigger_manager_is_trigger_flag4_boundary() {
        run_leaf(new_flag4, 80, &|c, r, seed| {
            c.pc = 0x002b_67d8;
            let mgr = FIX + 0x1000;
            let table = FIX + 0x2000;
            fill_random(c, r, mgr, 0x20 / 4);
            fill_random(c, r, table, 8 * 8 / 4);
            put32(c, mgr + WTM_TRIGGER_TABLE, table);
            for i in 0..8u32 {
                let obj = FIX + 0x3000 + i * 0x40;
                fill_random(c, r, obj, 0x20 / 4);
                put32(c, table + i * 8 + TTP_DATA, obj);
                put32(
                    c,
                    obj + 4,
                    match i % 3 {
                        0 => 1,
                        1 => 0,
                        _ => 0xffff_ffff,
                    },
                );
            }
            let idx: u64 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2 + (seed as u64 % 5),
                3 => 2 + (seed as u64 % 5),
                _ => 0x1_0000_0000u64 | (2 + (seed as u64 % 5)),
            };
            raw_args(c, &[sx(mgr) as u64, idx, 0, 0, 0, 0, 0, 0]);
        });
    }

    v0_pair!(new_flag8, a_world_trigger_manager_is_trigger_flag8);

    // Branches: same as flag4, reading the +8 word of the trigger data.
    #[test]
    fn world_trigger_manager_is_trigger_flag8_boundary() {
        run_leaf(new_flag8, 80, &|c, r, seed| {
            c.pc = 0x002b_6988;
            let mgr = FIX + 0x1000;
            let table = FIX + 0x2000;
            fill_random(c, r, mgr, 0x20 / 4);
            fill_random(c, r, table, 8 * 8 / 4);
            put32(c, mgr + WTM_TRIGGER_TABLE, table);
            for i in 0..8u32 {
                let obj = FIX + 0x3000 + i * 0x40;
                fill_random(c, r, obj, 0x20 / 4);
                put32(c, table + i * 8 + TTP_DATA, obj);
                put32(
                    c,
                    obj + 8,
                    match i % 3 {
                        0 => 1,
                        1 => 0,
                        _ => 0x7fff_ffff,
                    },
                );
            }
            let idx: u64 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2 + (seed as u64 % 5),
                3 => 2 + (seed as u64 % 5),
                _ => 0x8000_0000_0000_0000u64 | (2 + (seed as u64 % 5)),
            };
            raw_args(c, &[sx(mgr) as u64, idx, 0, 0, 0, 0, 0, 0]);
        });
    }

    // --- WorldTriggerManager_WasPlayed / MarkPlayed / ResetPlayedList. --------------------------

    v0_pair!(new_was_played, a_world_trigger_manager_was_played);

    // Branches: cached last id equal (returns cached result with sign extension); id differs with
    // negative count (0xffffffff), zero count, scan hit at several positions, scan miss; full
    // 64-bit id comparisons including a high-word-only id.
    #[test]
    fn world_trigger_manager_was_played_boundary() {
        // The manager is live, as in the game.
        run_leaf(new_was_played, 120, &|c, r, seed| {
            c.pc = 0x002b_6808;
            let mgr = FIX + 0x1000;
            fill_random(c, r, mgr, 0x340 / 4);
            let count: u32 = match seed % 8 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 1 + (seed as u32 % 5),
                3 => 3,
                4 => 1 + (seed as u32 % 5),
                5 => 5,
                6 => 4,
                _ => 1 + (seed as u32 % 6),
            };
            put32(c, mgr + WTM_NUM_HIT_OBJECTS, count);
            let last: u32 = match seed % 3 {
                0 => 0x7fff_0001,
                1 => (r.next_u32() & 0x7fff_ffff) | 1,
                _ => 0xffff_ffff,
            };
            put32(c, mgr + WTM_LAST_HIT_CHECKED, last);
            let flag: u32 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0001,
                _ => r.next_u32(),
            };
            put32(c, mgr + WTM_LAST_HIT_RESULT, flag);
            for i in 0..8u32 {
                put32(c, mgr + WTM_HIT_OBJECTS + 4 * i, 0x1111_0000 + i);
            }
            let mut id: u64 = 0;
            match seed % 8 {
                0 | 1 | 2 | 4 | 6 | 7 => {
                    let count_small = (1 + (seed as u32 % 5)) as u32;
                    let hit = (seed as u32 % count_small) as u32;
                    let w = 0x2000_0000 + hit;
                    put32(c, mgr + WTM_HIT_OBJECTS + 4 * hit, w);
                    id = sx(w) as u64;
                    if seed % 8 == 2 {
                        id = id | (1u64 << 32);
                    }
                    if seed % 8 == 7 {
                        id = sx(0x3000_0000u32) as u64;
                    }
                }
                3 => {
                    id = sx(0x2000_0001) as u64;
                }
                5 => {
                    let w = 0x8000_0001u32;
                    put32(c, mgr + WTM_HIT_OBJECTS + 4, w);
                    id = sx(w) as u64;
                }
                _ => {}
            }
            if seed % 3 == 0 {
                id = id.wrapping_add(1 + (r.next_u32() & 3) as u64);
            }
            if seed % 11 == 0 {
                id = sx(last) as u64;
            }
            if seed % 16 == 7 {
                // One more than the list holds: its last entry is the count.
                put32(c, mgr + WTM_NUM_HIT_OBJECTS, 201);
                id = 201;
            }
            adopt_stale::<WorldTriggerManager>(c, mgr);
            raw_args(c, &[sx(mgr) as u64, id, 0, 0, 0, 0, 0, 0]);
        });
    }

    // Branches: WasPlayed returns nonzero (including high-word-only) skips writes; zero appends
    // when count < 200 (including negative counts) or skips append at 200/201; always clears the
    // last-checked word.
    #[test]
    fn world_trigger_manager_mark_played_boundary() {
        run_calls(
            a_world_trigger_manager_mark_played,
            0x002b_6868,
            80,
            &|c, r, seed| {
                let mgr = FIX + 0x1000;
                fill_random(c, r, mgr, 0x344 / 4);
                let count: u32 = match (seed / 6) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    3 => 199,
                    4 => 200,
                    5 => 201,
                    6 => 0xffff_ffff,
                    _ => r.next_u32() % 220,
                };
                put32(c, mgr + WTM_NUM_HIT_OBJECTS, count);
                let ans: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => rand64(r) | (1u64 << 40),
                    4 => 0,
                    _ => rand64(r),
                };
                put64(c, CFG_ANS_WASPLAYED, ans);
                let id = if seed % 5 == 0 {
                    rand64(r) | (1u64 << 32)
                } else {
                    rand64(r)
                };
                c.g[A0][0] = sx(mgr);
                c.g[A1][0] = id;
                c.g[A2][0] = rand64(r);
                c.g[A3][0] = rand64(r);
            },
        );
    }

    // Branches: none; clears the count/result and sets both last-object words to -1.
    #[test]
    fn world_trigger_manager_reset_played_list_boundary() {
        run_leaf(
            a_world_trigger_manager_reset_played_list,
            32,
            &|c, r, _seed| {
                c.pc = 0x002b_6900;
                let mgr = FIX + 0x1000;
                fill_random(c, r, mgr, 0x340 / 4);
                c.g[A0][0] = sx(mgr);
            },
        );
    }

    // --- WorldTriggerManager_CheckCrossing (ObjectRefFirstFrame). -------------------------------

    // The fixture seeds a live history that disagrees with RAM; the generated side
    // releases it before it runs, so only the typed side can see it.
    fn new_check_crossing(c: &mut Cpu) {
        a_world_trigger_manager_check_crossing(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: trigger +0xc null (early 0, no call); virtual call reached with positive and
    // negative signed delta; f0 < threshold true/false; previous state word zero/nonzero (four
    // output combinations).
    #[test]
    fn world_trigger_manager_check_crossing_boundary() {
        run_calls(new_check_crossing, 0x002b_69b8, 96, &|c, r, seed| {
            let trig = FIX + 0x1000;
            let state = FIX + 0x2000;
            let obj1 = FIX + 0x3000;
            let obj2 = FIX + 0x4000;
            fill_random(c, r, trig, 0x40 / 4);
            fill_random(c, r, state, 0x80 / 4);
            fill_random(c, r, obj1, 0x20 / 4);
            fill_random(c, r, obj2, 0x100 / 4);
            let mode = seed % 8;
            if mode == 0 {
                put32(c, trig + 0xc, 0);
            } else {
                let want_lt = matches!(mode, 1 | 2 | 5 | 6);
                let was_zero = matches!(mode, 1 | 3 | 5 | 7);
                put32(c, trig + 0xc, obj1);
                put32(c, obj1 + 0xc, obj2);
                let delta: i16 = if matches!(mode, 5 | 6 | 7) { -8 } else { 12 };
                c.bus.write16(obj2 + 0xf0, delta as u16);
                put32(c, obj2 + 0xf4, FIX + 0x8000);
                c.f[0] = 0x3f80_0000; // 1.0f
                put32(
                    c,
                    state + HAS_AFTER_COLLISION_STATE_OFFSET,
                    if want_lt { 0x4000_0000 } else { 0x3f00_0000 },
                );
                put32(
                    c,
                    state + AFTER_COLLISION_STATE_LAST,
                    if was_zero {
                        0
                    } else {
                        1 + (r.next_u32() & 0xff)
                    },
                );
                // The live history disagrees with RAM: the typed side must read
                // its own last-frame/decrease, not the bytes.
                let inst = c.object::<WorldTriggerInstance>(state);
                inst.last_frame = if want_lt { 0x3f00_0000 } else { 0x4000_0000 };
                inst.decrease = if was_zero { 7 } else { 0 };
            }
            c.g[A0][0] = rand64(r);
            c.g[A1][0] = sx(trig);
            c.g[A2][0] = sx(state);
            c.g[A3][0] = rand64(r);
        });
    }

    // --- WorldTriggerManager_FlagAllActive. -----------------------------------------------------

    // Branches: active == 1 sets touch=1, other active values leave the slot unchanged; 40 slots
    // walked with the array pointer reloaded every iteration.
    #[test]
    fn world_trigger_manager_flag_all_active_boundary() {
        run_leaf(
            a_world_trigger_manager_flag_all_active,
            40,
            &|c, r, seed| {
                c.pc = 0x002b_6a68;
                let mgr = FIX + 0x1000;
                let array = FIX + 0x2000;
                fill_random(c, r, mgr, 0x20 / 4);
                fill_random(c, r, array, 40 * WTI_SIZE / 4);
                for i in 0..40u32 {
                    let slot = array + i * WTI_SIZE;
                    let active = match (seed as u32 + i) % 5 {
                        0 => 1,
                        1 => 0,
                        2 => 2,
                        3 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, slot, active);
                }
                put32(c, mgr, array);
                c.g[A0][0] = sx(mgr);
            },
        );
    }

    // --- cWorldSound_ctor / dtor / section hooks / InsertEmitters / RemoveEmitter. -------------

    v0_pair!(new_world_sound_ctor, a_c_world_sound_ctor);

    // Branches: the fixed two-list loop; clears each list's first word and copies the 16-byte
    // source at 0x4ff120 to each list's +0x110 tail; returns this.
    #[test]
    fn c_world_sound_ctor_boundary() {
        run_leaf(new_world_sound_ctor, 32, &|c, r, _seed| {
            c.pc = 0x002b_6aa0;
            let this = FIX + 0x1000;
            fill_random(c, r, this, 0x240 / 4);
            for i in 0..4u32 {
                put32(c, WORLD_SOUND_TRIGGER_DATA + 4 * i, r.next_u32());
            }
            c.g[A0][0] = sx(this);
        });
    }

    // Branches: flags & 1 zero and nonzero (delete).
    #[test]
    fn c_world_sound_dtor_boundary() {
        run_calls(a_c_world_sound_dtor, 0x002b_6ae0, 40, &|c, r, seed| {
            let this = FIX + 0x1000;
            let flags: u64 = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_ffff,
                5 => 0x1_0000_0001,
                _ => rand64(r) | 1,
            };
            c.g[A0][0] = sx(this);
            c.g[A1][0] = flags;
            c.g[A2][0] = rand64(r);
            c.g[A3][0] = rand64(r);
        });
    }

    v0_pair!(new_section_loaded, a_c_world_sound_on_section_loaded);

    // Branches: section zero (no call) and nonzero (call with both lanes, including a high-word-
    // only section value); always returns 1.
    #[test]
    fn c_world_sound_on_section_loaded_boundary() {
        run_calls(new_section_loaded, 0x002b_6b08, 40, &|c, r, seed| {
            let this = FIX + 0x1000;
            let section: u64 = match seed % 4 {
                0 => 0,
                1 => sx(FIX + 0x2000) as u64,
                2 => 0x1_0000_0000,
                _ => rand64(r) | 1,
            };
            c.g[A0][0] = sx(this);
            c.g[A1][0] = section;
            c.g[A2][0] = rand64(r);
            c.g[A3][0] = rand64(r);
        });
    }

    // Branches: section zero (no call) and nonzero (call with both lanes, including a high-word-
    // only section value).
    #[test]
    fn c_world_sound_on_section_unloaded_boundary() {
        run_calls(
            a_c_world_sound_on_section_unloaded,
            0x002b_6b30,
            40,
            &|c, r, seed| {
                let this = FIX + 0x1000;
                let section: u64 = match seed % 4 {
                    0 => 0,
                    1 => sx(FIX + 0x2000) as u64,
                    2 => 0x1_0000_0000,
                    _ => rand64(r) | 1,
                };
                c.g[A0][0] = sx(this);
                c.g[A1][0] = section;
                c.g[A2][0] = rand64(r);
                c.g[A3][0] = rand64(r);
            },
        );
    }

    v0_pair!(new_insert_emitters, a_c_world_sound_insert_emitters);

    // Branches: count <= 0 (0, -1, high negative) skips; positive counts 1/4/3 walk the 0x18-
    // stride entries, skipping flag==0 entries and calling AddInstanceToGrid for the others,
    // including a full 64-bit count with a high word.
    #[test]
    fn c_world_sound_insert_emitters_boundary() {
        run_calls(new_insert_emitters, 0x002b_6c90, 90, &|c, r, seed| {
            let this = FIX + 0x1000;
            let list = FIX + 0x2000;
            fill_random(c, r, list, 8 * 0x18 / 4);
            let (count, nflags, flags): (u64, usize, [bool; 4]) = match seed % 6 {
                0 => (0, 0, [false; 4]),
                1 => (u64::MAX, 0, [false; 4]),
                2 => (0x8000_0000_0000_0000, 0, [false; 4]),
                3 => (1, 1, [true, false, false, false]),
                4 => (4, 4, [false, true, true, false]),
                _ => (0x1_0000_0003, 3, [true, true, true, false]),
            };
            for i in 0..nflags {
                let flag = flags[i];
                put32(
                    c,
                    list + i as u32 * 0x18 + 0xc,
                    if flag { 1 + (r.next_u32() & 0xff) } else { 0 },
                );
            }
            raw_args(
                c,
                &[
                    sx(this) as u64,
                    rand64(r),
                    sx(list) as u64,
                    count,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        });
    }

    // Branches: both 0x120 lists with count <= 0 and count > 0; matching and non-matching entries
    // (cleared to 0); full 64-bit pointer comparison including a high-word non-canonical inst.
    #[test]
    fn c_world_sound_remove_emitter_boundary() {
        run_leaf(a_c_world_sound_remove_emitter, 64, &|c, r, seed| {
            c.pc = 0x002b_77c0;
            let this = FIX + 0x1000;
            fill_random(c, r, this, 0x240 / 4);
            let mode = seed % 5;
            let (p_word, p_inst): (u32, u64) = match mode {
                0 => (0x1234_5678, sx(0x1234_5678u32) as u64),
                1 => (0x8000_0001, sx(0x8000_0001u32) as u64),
                2 => (0xffff_ffff, sx(0xffff_ffffu32) as u64),
                3 => (0x1234_5678, 0x1234_5678u64 | (1u64 << 32)),
                _ => (0x8000_0001, sx(0x8000_0001u32) as u64),
            };
            for l in 0..2u32 {
                let base = this + l * WORLD_SOUND_LIST_SIZE;
                let count: u32 = match (seed as u32 + l * 3) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    // Past the 67 ids: the position, then the next list.
                    _ if l == 0 && seed % 2 == 0 => [68, 72][seed as usize / 2 % 2],
                    _ => 6,
                };
                put32(c, base, count);
                for j in 0..count {
                    let mut w = r.next_u32();
                    if j == 0 || (j == 2 && count > 2) || j == 67 {
                        w = p_word;
                    }
                    put32(c, base + 4 + 4 * j, w);
                }
            }
            adopt_stale::<WorldSoundList>(c, this);
            adopt_stale::<WorldSoundList>(c, this + WORLD_SOUND_LIST_SIZE);
            c.g[A0][0] = sx(this);
            c.g[A1][0] = p_inst;
        });
    }

    // --- n45: the owned-result cores (`trigger_to_patch_value`, `world_trigger_is_type5`,
    // `world_trigger_manager_any_trigger_flagged`). They run against the real generated callees
    // (`GetTriggerInfo`, `GetSpecialTriggerInfo`, `GetTriggerIds`), of which only the leaf calls
    // the typed side also makes (`GetInstance`, `AudioRand`, `PA_Say`, `IsTriggerFlag4`,
    // `GetGameModule`) are faked, under a gate of their own so that the fakes above (which
    // answer `GetTriggerInfo` itself) stay out of these tests. ---------------------------------

    const CGATE: u32 = DATA + 0x3b00;
    const CMAGIC: u32 = 0x5e45_0b01;
    const CX: u32 = DATA + 0x5_0000;
    const C_APP: u32 = CX + 0x100;
    const C_RAND: u32 = CX + 0x108;
    const C_PASAY: u32 = CX + 0x110;
    const C_GAME: u32 = CX + 0x118;
    const C_FLAGS: u32 = CX + 0x120;
    const CRES: u32 = CX + 0x180;
    const C_MGR: u32 = CX + 0x1000;
    const C_TABLE: u32 = CX + 0x2000;
    const C_OBJ_A: u32 = CX + 0x3000;
    const C_OBJ_B: u32 = CX + 0x3100;
    const C_APP_OBJ: u32 = CX + 0x5000;
    const C_P1: u32 = CX + 0x5100;
    const C_P2: u32 = CX + 0x5200;
    const C_RAND_OBJ: u32 = CX + 0x5300;
    const C_OUT: u32 = CX + 0x6000;
    const C_WSOUND: u32 = CX + 0x7000;
    const C_TDATA: u32 = CX + 0x7100;
    const C_HDR: u32 = CX + 0x7200;

    macro_rules! core_fake {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(CGATE) != CMAGIC {
                    return fall_back($c);
                }
                let v: u64 = $body;
                $c.g[V0][0] = v;
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    core_fake!(core_fake_get_instance, s07, f_0028b180__generated, |c| c
        .bus
        .read64(C_APP));
    core_fake!(core_fake_game_module, s07, f_0028b1c8__generated, |c| c
        .bus
        .read64(C_GAME));
    core_fake!(core_fake_rand, s08, f_002adf60__generated, |c| c
        .bus
        .read64(C_RAND));
    core_fake!(core_fake_pasay, s08, f_002a34d0__generated, |c| c
        .bus
        .read64(C_PASAY));
    core_fake!(core_fake_flag4, s08, f_002b67d8__generated, |c| {
        let id = c.g[A1][0] as u32;
        c.bus.read64(C_FLAGS + 8 * (id % 8))
    });

    fn core_arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            arm_slot!(s07, OVERRIDE_0028B180, core_fake_get_instance);
            arm_slot!(s07, OVERRIDE_0028B1C8, core_fake_game_module);
            arm_slot!(s08, OVERRIDE_002ADF60, core_fake_rand);
            arm_slot!(s08, OVERRIDE_002A34D0, core_fake_pasay);
            arm_slot!(s08, OVERRIDE_002B67D8, core_fake_flag4);
        });
        c.bus.write32(CGATE, CMAGIC);
    }

    /// The typed side drops the legacy entries the old body runs for real (the compared argument
    /// lanes stop at the typed side's last nonzero one, so the old special lookup's out-pointer
    /// residue in `GetInstance`'s `a2`/`a3` does not count).
    fn core_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x002b_63d0 | 0x002b_6550 | 0x002b_8190 => fakes::Map::Drop(0),
            // Leaf callees that take no float: the old body's `f12`/`f13` residue is not an input.
            0x0028_b180 | 0x0028_b1c8 | 0x002a_34d0 | 0x002a_df60 | 0x002b_67d8 => {
                fakes::Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0])
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    fn core_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        core_arm(c);
        // Words the old body reads but never writes (its frame) and the typed side has no frame
        // for: zero them on both sides.
        for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
            c.bus.write32(a, 0);
        }
        c.bus.write64(CRES, 0);
        r
    }

    /// A manager whose table holds, by index: 0 banked with bank 5, 1 banked with another bank,
    /// 2 swap, 3 random with bank 5, 4 unknown type, 5 unknown type 0; `NUM_TRIGGERS` = 6 (the
    /// PA trigger 0x4d lies beyond the table).
    fn core_manager(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill_random(c, r, C_MGR, 0x344);
        fill_random(c, r, C_TABLE, 0x60);
        fill_random(c, r, C_OBJ_A, 0x80);
        fill_random(c, r, C_OBJ_B, 0x80);
        put32(c, GAME_GP + 0x21e4, C_MGR);
        put32(c, C_MGR + WTM_TRIGGER_TABLE, C_TABLE);
        put32(c, C_MGR + WTM_NUM_TRIGGERS, 6);
        let other_bank = (r.next_u32() & !7) | 8;
        put32(c, C_TABLE + TTP_TYPE, 1);
        put32(c, C_TABLE + TTP_DATA, C_OBJ_A);
        put32(
            c,
            C_OBJ_A + RANDOM_BANK,
            if seed % 2 == 0 { 5 } else { 0x8000_0005 },
        );
        put32(c, C_TABLE + 8 + TTP_TYPE, 1);
        put32(c, C_TABLE + 8 + TTP_DATA, C_OBJ_B);
        put32(c, C_OBJ_B + RANDOM_BANK, other_bank);
        put32(c, C_TABLE + 16 + TTP_TYPE, 3);
        put32(c, C_TABLE + 16 + TTP_DATA, C_OBJ_A);
        put32(c, C_TABLE + 24 + TTP_TYPE, 2);
        put32(c, C_TABLE + 24 + TTP_DATA, C_OBJ_A);
        put32(c, C_TABLE + 32 + TTP_TYPE, 4);
        put32(c, C_TABLE + 32 + TTP_DATA, C_OBJ_B);
        put32(c, C_TABLE + 40 + TTP_TYPE, 0);
        put32(c, C_TABLE + 40 + TTP_DATA, C_OBJ_B);
        // The random trigger's weights: buckets of 100, total weight 0x7fff.
        put32(c, C_OBJ_A + RANDOM_WEIGHT0, 100);
        put32(c, C_OBJ_A + RANDOM_WEIGHT1, 100);
        put32(c, C_OBJ_A + RANDOM_WEIGHT2, 100);
        put32(c, C_OBJ_A + RANDOM_TOTAL_WEIGHT, 0x7fff);
        put32(c, C_APP_OBJ + 0x118, C_P1);
        put32(c, C_P1, C_P2);
        put32(c, C_P2 + 0x1d8, C_RAND_OBJ);
        put64(
            c,
            C_APP,
            sx(C_APP_OBJ) as u64 | ((r.next_u32() as u64) << 32),
        );
        let pick = [50u32, 150, 250, 500][seed as usize % 4];
        put64(c, C_RAND, pick as u64 | ((r.next_u32() as u64) << 32));
        put64(c, C_PASAY, rand64(r));
    }

    fn new_is_type5(c: &mut Cpu) {
        a_world_trigger_is_type5(c);
        let v = c.g[V0][0];
        c.bus.write64(CRES, v);
    }

    // Branches: banked trigger with bank 5 (also with the high bit of the bank word set, which
    // is not 5), banked with another bank, swap (bank 3), random (all four weight buckets) with
    // bank 5, unknown types with `check` set (bank left unwritten: 0), index past the table and
    // an index whose high word makes the 64-bit compare fail.
    #[test]
    fn world_trigger_is_type5_boundary() {
        fakes::boundary_mapped(
            new_is_type5,
            120,
            &|c, seed| {
                c.pc = 0x002b_5838;
                let mut r = core_machine(c, seed, 0x2b5838);
                core_manager(c, &mut r, seed);
                let idx: u64 = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 | 4 => 3,
                    5 => 4,
                    6 => 5,
                    7 => 9,
                    _ => 3 | (1u64 << 32),
                };
                raw_args(c, &[rand64(&mut r), idx, rand64(&mut r), rand64(&mut r)]);
            },
            core_map,
            &[],
        );
    }

    /// The test adapter of the core: stores its answer into the out-words as the pointer form does.
    fn new_trigger_to_patch_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (bank_p, patch_p, noaudio_p) = (arg(c, 2), arg(c, 3), arg(c, 4));
        let r = trigger_to_patch_value(c, arg(c, 0), arg64(c, 1), arg64(c, 5), arg64(c, 6));
        if let Ok(p) = r {
            wr32(c, noaudio_p, p.no_audio);
            if let Some(b) = p.bank {
                wr32(c, bank_p, b);
            }
            if let Some(v) = p.patch {
                wr32(c, patch_p, v);
            }
            c.g[V0][0] = p.found;
            c.bus.write64(CRES, p.found);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    // Branches: every table entry of `core_manager` with `check` set and clear (unknown types
    // fall to the special lookup, which answers 0), the PA trigger 0x4d with a table that
    // reaches it (noaudio set, `GetInstance` and `PA_Say` called), out of range, and the high
    // word of `idx` and `check`.
    #[test]
    fn trigger_to_patch_value_boundary() {
        fakes::boundary_mapped(
            new_trigger_to_patch_value,
            180,
            &|c, seed| {
                c.pc = 0x002b_63d0;
                let mut r = core_machine(c, seed, 0x2b63d0);
                core_manager(c, &mut r, seed);
                fill_random(c, &mut r, C_OUT, 0x20);
                let idx: u64 = match seed % 11 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 | 4 => 3,
                    5 | 6 => 4,
                    7 => 5,
                    8 => 9,
                    9 => 0x4d,
                    _ => 4 | (1u64 << 32),
                };
                if idx == 0x4d {
                    // Make the table reach the PA trigger: an unknown type at that slot.
                    put32(c, C_MGR + WTM_NUM_TRIGGERS, 0x50);
                    let entry = C_TABLE + 0x4d * 8;
                    put32(c, entry + TTP_TYPE, 7);
                    put32(c, entry + TTP_DATA, C_OBJ_B);
                }
                let check: u64 = match seed % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 0xffff_ffff_0000_0000 | (seed as u64 & 1) << 32,
                };
                raw_args(
                    c,
                    &[
                        sx(C_MGR) as u64,
                        idx,
                        sx(C_OUT) as u64,
                        sx(C_OUT + 4) as u64,
                        sx(C_OUT + 8) as u64,
                        rand64(&mut r),
                        check,
                        rand64(&mut r),
                    ],
                );
            },
            core_map,
            &[],
        );
    }

    fn new_any_trigger_flagged(c: &mut Cpu) {
        a_world_trigger_manager_any_trigger_flagged(c);
        let v = c.g[V0][0];
        c.bus.write64(CRES, v);
    }

    // Branches: 0..6 trigger records of every type (strides 0x1c/0x30/0x30/0x18, an unknown
    // type of stride 0), and for each id count the first/second/third/fourth id flagged, none
    // flagged, a nonzero answer with a zero low word, and ids with the high bit set.
    #[test]
    fn world_trigger_manager_any_trigger_flagged_boundary() {
        fakes::boundary_mapped(
            new_any_trigger_flagged,
            200,
            &|c, seed| {
                c.pc = 0x002b_6740;
                let mut r = core_machine(c, seed, 0x2b6740);
                fill_random(c, &mut r, C_WSOUND, 0x100);
                fill_random(c, &mut r, C_TDATA, 0x40);
                fill_random(c, &mut r, C_HDR, 0x400);
                put32(c, C_WSOUND + 0x8c, C_TDATA);
                put32(c, C_TDATA + 0x10, C_HDR);
                let count = (seed % 7) as u32;
                let offset = seed / 7 % 3;
                put32(c, C_HDR, offset);
                put32(c, C_HDR + 4, count);
                let mut at = C_HDR + 8 + 4 * offset;
                for i in 0..count {
                    let ty = if seed % 13 == 12 && i == 1 {
                        7
                    } else {
                        (seed + i) % 4
                    };
                    put32(c, at, ty);
                    // Ids: distinct residues mod 8, some with the high bit set.
                    let id = (i + 1) | if (seed + i) % 3 == 0 { 0x8000_0000 } else { 0 };
                    put32(c, at + 4, id);
                    at += [0x1c_u32, 0x30, 0x30, 0x18]
                        .get(ty as usize)
                        .copied()
                        .unwrap_or(0);
                }
                // Flag answers per id residue: which of 1..4 is flagged.
                let flagged = seed / 3 % 6; // 0..3: that residue flagged; 4: none; 5: odd answer
                for k in 0..8u32 {
                    let v: u64 = if flagged < 4 && k == flagged + 1 {
                        1 | ((r.next_u32() as u64) << 32)
                    } else if flagged == 5 && k == 2 {
                        (r.next_u32() as u64 | 1) << 32
                    } else {
                        0
                    };
                    put64(c, C_FLAGS + 8 * k, v);
                }
                put64(c, C_GAME, sx(CX + 0x200) as u64);
                raw_args(c, &[sx(C_MGR) as u64, sx(C_WSOUND) as u64]);
            },
            core_map,
            &[],
        );
    }
}

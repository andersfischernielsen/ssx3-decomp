//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-4`): the script database (`cScriptDatabaseObject`, the
//! "engine" of the other lists: 20 script object slots, 30 entity records and the listener), its
//! entity record calls, and the scripted camera object's constructor and `SetBinding`.
//!
//! The database is the typed [`ssx3_game_base::script_engine::ScriptEngine`] (issue #407): the
//! object slots (`object_database`, 20, null when free) and the entity records (`entity_database`,
//! 30: the entity, null when free; the owner slot `obj_id`; the player `player_id`; the state
//! `relation`, 1 for "in use by a process"; the reserved player). The listener (`+0x2a8`, a pointer to a gcc 2.9x vtable `{ i16
//! delta; i16; u32 fn }` per slot; slot 4 is "accept a value for an owner's entity") stays guest,
//! as do the entities (a cScriptEntity keeps its record index at `+0x4`) and the script objects'
//! headers (vtable at `+0xc`: slot 4 sets a value, slot 5 releases it, slot 6 counts its
//! entities, slot 7 gives entity `i`). The live database is `gp + 0x3ec`. An index past the
//! arrays (an unbound entity's -1) is never made by the game; it reaches the guest word the old
//! address arithmetic named.
//!
//! The scripted camera is the typed [`ssx3_game_base::script_engine::ScriptObjCamera`], adopted by
//! its constructor after the cScriptObject base (its header stays guest).
//!
//! Calls into code that is still register-level (including the functions of this file that call
//! each other) are `gcall`s by address, so the call logs match the old bodies'. Argument registers
//! the old body hands on untouched are passed on where the callee may read them (`a1` of the
//! tracks' slot calls carries the function itself, `a2` of the objects' slot calls the object, as
//! the compiled calls leave them); the virtual calls that take only `this` pass just that.
//!
//! The channel readers dereference the value pointer a track gives (a field of the typed channel)
//! inside a read window.
//!
//! The scripted camera's default matrix (`0x4ff1a0`, 64 bytes) is copied as words (the old bodies
//! used `lqc2`/`sqc2`; the VU0 registers `vf1`..`vf4` they left behind are scratch).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the scratch values the old bodies left in registers (and `v0` of the void
//! functions).

/// `ScriptEngine_RemoveAllScriptObjs(engine)`.
#[cfg(test)]
const REMOVE_ALL_SCRIPT_OBJS: u32 = 0x0027_d050;
/// `InSeq_ChannelGetTrack(channel, index)`.
#[cfg(test)]
const CHANNEL_GET_TRACK: u32 = 0x0027_42c8;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::script_engine::{
    ScriptEntityRecord, adopt_script_obj_camera, read_script_engine, read_script_obj_camera,
    with_script_engine, with_script_obj_camera,
};

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptEngine_AddBinding(engine, owner, entity)`.
#[cfg(test)]
const ADD_BINDING: u32 = 0x0027_d330;
/// `ScriptEngine_RemoveBinding(engine, entity)`.
#[cfg(test)]
const REMOVE_BINDING: u32 = 0x0027_d390;
/// `ScriptEngine_SetBindingFilter(engine, entity, filter)`.
#[cfg(test)]
const SET_BINDING_FILTER: u32 = 0x0027_d540;
/// `ScriptEngine_ClearBindingFilter(engine, entity)`.
#[cfg(test)]
const CLEAR_BINDING_FILTER: u32 = 0x0027_d558;
/// `ScriptEngine_GetInstance()` / `ScriptEngine_GetBindingProcess(engine, entity)`.
#[cfg(test)]
const GET_INSTANCE: u32 = 0x0027_d2e8;
#[cfg(test)]
const GET_BINDING_PROCESS: u32 = 0x0027_d2f0;
/// `ScriptBinding_ClearListener(entity, 1)`.
#[cfg(test)]
const BINDING_CLEAR_LISTENER: u32 = 0x0028_2f90;
/// `ScriptObj_ctor(obj, handle)`.
#[cfg(test)]
const SCRIPT_OBJ_CTOR: u32 = 0x0028_3200;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data. -------------------------------------------------------------------------------

/// The live database pointer (`D_004A34DC`, `gp + 0x3ec`).
const GP_DATABASE: u32 = 0x3ec;
/// The engine: object slots, entity records, the listener (a guest vptr).
const OBJECT_SLOTS: u32 = 20;
const E_RECORDS: u32 = 0x50;
const RECORD_SIZE: u32 = 0x14;
const RECORD_COUNT: u32 = 30;
const E_LISTENER: u32 = 0x2a8;
/// The engine's class vtable, installed by the constructor and the destructor.
const ENGINE_VTABLE: u32 = 0x0048_2528;
/// An entity record's words (the guest fallback past the 30 records).
const R_ENTITY: u32 = 0x0;
const R_OWNER: u32 = 0x4;
const R_VALUE: u32 = 0x8;
const R_STATE: u32 = 0xc;
const R_RESERVED: u32 = 0x10;
/// The record state of an entity that holds a script process.
const STATE_PROCESS: i32 = 1;
/// An entity's record index.
const ENTITY_INDEX: u32 = 0x4;
/// The listener's slot 4: accept a value for an owner's entity (`this`, owner, value).
const L_SLOT_ACCEPT: u32 = 4;
/// A script object: the vtable (`+0xc`) and its slots (4 set, 5 release, 6 count, 7 entity `i`).
const O_VTABLE: u32 = 0xc;
const O_SLOT_SET: u32 = 4;
const O_SLOT_RELEASE: u32 = 5;
const O_SLOT_COUNT: u32 = 6;
const O_SLOT_ENTITY: u32 = 7;
/// A channel track: its vtable (`+0x4`; slot 4 gives the value pointer, slot 5 the custom data).
const T_VTABLE: u32 = 0x4;
const T_SLOT_VALUE: u32 = 4;
const T_SLOT_CUSTOM: u32 = 5;

/// The scripted camera's cScriptObject vtable (header `+0xc`, guest).
const CAM_VTABLE_FIELD: u32 = 0xc;
const CAM_VTABLE: u32 = 0x0048_20b8;
/// The default matrix (`t4mat_Identity`, `D_004FF1A0`).
const DEFAULT_MATRIX: u32 = 0x004f_f1a0;

// --- Helpers. ----------------------------------------------------------------------------------

/// The guest address of entity record `index` (the 32-bit product wraps, as the `mult` does).
fn record(engine: u32, index: u32) -> u32 {
    engine
        .wrapping_add(index.wrapping_mul(RECORD_SIZE))
        .wrapping_add(E_RECORDS)
}

/// The record index of the entity `entity` (its word at `+0x4`).
fn entity_index(c: &mut Cpu, entity: u32) -> u32 {
    rd32(c, entity.wrapping_add(ENTITY_INDEX))
}

/// Entity record `index` of the engine. Past the 30 records (never in the game) the five guest
/// words the old address arithmetic reached.
fn get_record(c: &mut Cpu, engine: u32, index: u32) -> ScriptEntityRecord {
    if index < RECORD_COUNT {
        return read_script_engine(c, engine, |e| e.entity_database[index as usize]);
    }
    let at = record(engine, index);
    ScriptEntityRecord::new(
        rd32(c, at.wrapping_add(R_ENTITY)),
        rd32(c, at.wrapping_add(R_OWNER)) as i32,
        rd32(c, at.wrapping_add(R_VALUE)) as i32,
        rd32(c, at.wrapping_add(R_STATE)) as i32,
        rd32(c, at.wrapping_add(R_RESERVED)) as i32,
    )
}

/// Change entity record `index` of the engine with `f` (past the 30 records, as [`get_record`]).
fn update_record<T>(
    c: &mut Cpu,
    engine: u32,
    index: u32,
    f: impl FnOnce(&mut ScriptEntityRecord) -> T,
) -> T {
    if index < RECORD_COUNT {
        return with_script_engine(c, engine, |e| f(&mut e.entity_database[index as usize]));
    }
    let mut rec = get_record(c, engine, index);
    let r = f(&mut rec);
    let at = record(engine, index);
    wr32(
        c,
        at.wrapping_add(R_RESERVED),
        rec.reserved_player_id as u32,
    );
    wr32(c, at.wrapping_add(R_OWNER), rec.obj_id as u32);
    wr32(c, at.wrapping_add(R_ENTITY), rec.entity);
    wr32(c, at.wrapping_add(R_VALUE), rec.player_id as u32);
    wr32(c, at.wrapping_add(R_STATE), rec.relation as u32);
    r
}

/// Object slot `index` of the engine. Past the 20 slots (never in the game) the guest word at
/// `engine + 4 index`.
fn object_at(c: &mut Cpu, engine: u32, index: u32) -> u32 {
    if index < OBJECT_SLOTS {
        return read_script_engine(c, engine, |e| e.object_database[index as usize]);
    }
    rd32(c, engine.wrapping_add(index << 2))
}

/// Set object slot `index` of the engine (past the 20 slots, as [`object_at`]).
fn set_object_at(c: &mut Cpu, engine: u32, index: u32, obj: u32) {
    if index < OBJECT_SLOTS {
        return with_script_engine(c, engine, |e| e.object_database[index as usize] = obj);
    }
    wr32(c, engine.wrapping_add(index << 2), obj);
}

/// Slot `slot` of the vtable at `obj + vtoff`: `this` for the call (`obj + delta`) and the function.
fn vslot(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(vtoff));
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = rd32(c, at.wrapping_add(4));
    (obj.wrapping_add(delta), f)
}

/// The default matrix (`.rodata`), by rows.
fn default_matrix(c: &mut Cpu) -> [[f32; 4]; 4] {
    let mut m = [[0.0f32; 4]; 4];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = f32::from_bits(rd32(c, DEFAULT_MATRIX + 16 * i as u32 + 4 * j as u32));
        }
    }
    m
}

// --- The channel field readers. ----------------------------------------------------------------

/// Call slot `slot` of the vtable of the track (`track + 4`); `a1` carries the function too, as
/// the compiled call leaves it.
fn track_call(c: &mut Cpu, track: u32, slot: u32) -> R<u32> {
    let (this, f) = vslot(c, track, T_VTABLE, slot);
    gcall(c, f, [this, f])
}

/// Track `index`'s value (`*track->value()`, a field of the typed channel: read in a window) and
/// custom data (`track->custom()`), each from its own `ChannelGetTrack`.
fn track_fields(c: &mut Cpu, this: u32, index: u32) -> R<(u32, u32)> {
    let track = ssx3_game_replay::replaycache::call_in_seq_channel_get_track(c, this, index)?;
    let value = track_call(c, track, T_SLOT_VALUE)?;
    let first = c.peek_at(&[value], |c| rd32(c, value));
    let track = ssx3_game_replay::replaycache::call_in_seq_channel_get_track(c, this, index)?;
    let custom = track_call(c, track, T_SLOT_CUSTOM)?;
    Ok((first, custom))
}

/// `void ScriptDummyObj_ReadFields(self, int* out)` (0x27cbb0): track 0's value (`*value()`) and
/// its custom data (`out[0]`, `out[1]`).
pub fn script_dummy_obj_read_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    let (first, custom) = track_fields(c, this, 0)?;
    wr32(c, out, first);
    wr32(c, out.wrapping_add(4), custom);
    Ok(())
}

/// `void ScriptAudio_ReadFields(self, int* out)` (0x27cc28): five tracks, two words each:
/// `out[2i] = *track_i->value()`, `out[2i + 1] = track_i->custom()`.
pub fn script_audio_read_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    for i in 0..5u32 {
        let (first, custom) = track_fields(c, this, i)?;
        wr32(c, out.wrapping_add(8 * i), first);
        wr32(c, out.wrapping_add(8 * i + 4), custom);
    }
    Ok(())
}

// --- Construction. -----------------------------------------------------------------------------

/// `ScriptObjTable* ScriptEngine_ObjTableCtor(self)` (0x27cdd0): the class vtable, the live
/// database pointer, the 20 object slots cleared and the 30 entity records set to "none" (entity
/// null, owner and player -1, state 0, reserved player -1). Gives `self`.
pub fn script_engine_obj_table_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(E_LISTENER), ENGINE_VTABLE);
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_DATABASE), this);
    with_script_engine(c, this, |e| {
        e.object_database = [0; OBJECT_SLOTS as usize];
        e.entity_database = [ScriptEntityRecord::new(0, -1, -1, 0, -1); RECORD_COUNT as usize];
    });
    this
}

/// `void ScriptEngine_ObjTableDtor(self, int flags)` (0x27ce58): the class vtable back, every
/// object removed, the live database pointer cleared, and the object deleted when bit 0 of
/// `flags` is set.
pub fn script_engine_obj_table_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(E_LISTENER), ENGINE_VTABLE);
    crate::bxscriptengine::call_remove_all_script_objs(c, this)?;
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_DATABASE), 0);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- Script objects. ---------------------------------------------------------------------------

/// `f` for each entity of `obj`: `obj->v06()` counts them, `obj->v07(k)` gives entity `k`.
fn each_object_entity(c: &mut Cpu, obj: u32, mut f: impl FnMut(&mut Cpu, u32) -> R<()>) -> R<()> {
    let count = gvcall(c, obj, O_VTABLE, O_SLOT_COUNT, &[])? as i32;
    for k in 0..count.max(0) as u32 {
        let entity = gvcall(c, obj, O_VTABLE, O_SLOT_ENTITY, &[k])?;
        f(c, entity)?;
    }
    Ok(())
}

/// `int ScriptEngine_AddScriptObj(engine, obj)` (0x27cea8): put `obj` in the first free object
/// slot (20 when all are taken: nothing is stored) and add each of its entities to the records
/// (`obj->v06()` counts them, `obj->v07(k)` gives entity `k`). Gives the slot.
pub fn script_engine_add_script_obj(c: &mut Cpu, this: u32, obj: u32) -> R<u32> {
    let slot = with_script_engine(c, this, |e| {
        let free = e.object_database.iter().position(|&o| o == 0);
        if let Some(k) = free {
            e.object_database[k] = obj;
        }
        free.map_or(OBJECT_SLOTS, |k| k as u32)
    });
    each_object_entity(c, obj, |c, entity| {
        crate::ssxscriptengine_6::call_add_binding(c, this, slot, entity).map(|_| ())
    })?;
    Ok(slot)
}

/// `int ScriptEngine_RemoveScriptObj(engine, index)` (0x27cf88): when the slot holds an object,
/// remove each of its entities and clear the slot (1); 0 for a free slot.
pub fn script_engine_remove_script_obj(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let obj = object_at(c, this, index);
    if obj == 0 {
        return Ok(0);
    }
    each_object_entity(c, obj, |c, entity| {
        call_remove_binding(c, this, entity).map(|_| ())
    })?;
    set_object_at(c, this, index, 0);
    Ok(1)
}

/// `f` for each entity of the object in slot `index` (no check for a free slot, as the old
/// bodies had none).
fn each_entity(c: &mut Cpu, this: u32, index: u32, f: impl FnMut(&mut Cpu, u32) -> R<()>) -> R<()> {
    let obj = object_at(c, this, index);
    each_object_entity(c, obj, f)
}

/// `void ScriptEngine_SetObjBindingFilter(engine, index, filter)` (0x27d0c0): the reserved
/// player `filter` for every entity of the object in slot `index`.
pub fn script_engine_set_obj_binding_filter(
    c: &mut Cpu,
    this: u32,
    index: u32,
    filter: u32,
) -> R<()> {
    each_entity(c, this, index, |c, entity| {
        call_set_binding_filter(c, this, entity, filter).map(|_| ())
    })
}

/// `void ScriptEngine_ClearObjBindingFilter(engine, index)` (0x27d170): the reserved player
/// cleared (-1) for every entity of the object in slot `index`.
pub fn script_engine_clear_obj_binding_filter(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    each_entity(c, this, index, |c, entity| {
        call_clear_binding_filter(c, this, entity).map(|_| ())
    })
}

// --- Entity records. ---------------------------------------------------------------------------

/// `bool ScriptEngine_BindingHasProcess(engine, int i, int process)` (0x27d2c8): whether the
/// player of record `i` is `process`.
pub fn script_engine_binding_has_process(c: &mut Cpu, this: u32, i: u32, process: u32) -> u32 {
    let player = get_record(c, this, i).player_id;
    (player as u32 == process) as u32
}

/// `ScriptEngine* ScriptEngine_GetInstance(void)` (0x27d2e8): the live database.
pub fn script_engine_get_instance(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(GP_DATABASE))
}

/// `ScriptProcess* ScriptEngine_GetBindingProcess(engine, entity)` (0x27d2f0): the player of the
/// entity's record when its state says "process", else -1.
pub fn script_engine_get_binding_process(c: &mut Cpu, this: u32, entity: u32) -> u32 {
    let index = entity_index(c, entity);
    let rec = get_record(c, this, index);
    if rec.relation != STATE_PROCESS {
        return u32::MAX;
    }
    rec.player_id as u32
}

/// `ScriptObj* ScriptEngine_GetScriptObj(engine, int index)` (0x27d320): the object of slot
/// `index`.
pub fn script_engine_get_script_obj(c: &mut Cpu, this: u32, index: u32) -> u32 {
    object_at(c, this, index)
}

/// `int ScriptEngine_RemoveBinding(engine, entity)` (0x27d390): when the record's state says
/// "process" the entity's listener is cleared (`ClearListener(entity, 1)`); the held entity's
/// record index is reset (the entity word is read after the call, as the old body did) and the
/// whole record reset to "none". Gives 1.
pub fn script_engine_remove_binding(c: &mut Cpu, this: u32, entity: u32) -> R<u32> {
    let index = entity_index(c, entity);
    if get_record(c, this, index).relation == STATE_PROCESS {
        crate::bxscriptengine::call_binding_clear_listener(c, entity)?;
    }
    let held = get_record(c, this, index).entity;
    wr32(c, held.wrapping_add(ENTITY_INDEX), u32::MAX);
    update_record(c, this, index, |r| {
        r.reserved_player_id = -1;
        r.obj_id = -1;
        r.entity = 0;
        r.player_id = -1;
        r.relation = 0;
    });
    Ok(1)
}

/// The owner's object of record `index` and slot `slot` of its vtable (`this`, function).
fn owner_slot(c: &mut Cpu, this: u32, index: u32, slot: u32) -> (u32, u32, u32) {
    let owner = get_record(c, this, index).obj_id as u32;
    let obj = object_at(c, this, owner);
    let (target, f) = vslot(c, obj, O_VTABLE, slot);
    (obj, target, f)
}

/// `void ScriptEngine_ActivateBinding(engine, entity, int value)` (0x27d400): offer `value` to
/// the listener (slot 4, with the record's owner); when it declines (0) the owner's object sets it
/// itself (its slot 4, `a2` carries the object). The player `value` and the state 1 go in the
/// record.
pub fn script_engine_activate_binding(c: &mut Cpu, this: u32, entity: u32, value: u32) -> R<()> {
    let index = entity_index(c, entity);
    let owner = get_record(c, this, index).obj_id as u32;
    let (listener, f) = vslot(c, this, E_LISTENER, L_SLOT_ACCEPT);
    let accepted = gcall(c, f, [listener, owner, value])?;
    if accepted == 0 {
        let (obj, target, f) = owner_slot(c, this, index, O_SLOT_SET);
        gcall(c, f, [target, value, obj])?;
    }
    update_record(c, this, index, |r| {
        r.player_id = value as i32;
        r.relation = STATE_PROCESS;
    });
    Ok(())
}

/// `void ScriptEngine_DeactivateBinding(engine, entity)` (0x27d4a0): the record's player reset
/// (-1, state 0) and offered to the listener as it was (slot 4, with the owner); when it declines
/// (0) the owner's object releases it (its slot 5, `a2` carries the object).
pub fn script_engine_deactivate_binding(c: &mut Cpu, this: u32, entity: u32) -> R<()> {
    let index = entity_index(c, entity);
    let (old, owner) = update_record(c, this, index, |r| {
        let old = r.player_id as u32;
        r.player_id = -1;
        r.relation = 0;
        (old, r.obj_id as u32)
    });
    let (listener, f) = vslot(c, this, E_LISTENER, L_SLOT_ACCEPT);
    let accepted = gcall(c, f, [listener, owner, old])?;
    if accepted == 0 {
        let (obj, target, f) = owner_slot(c, this, index, O_SLOT_RELEASE);
        gcall(c, f, [target, old, obj])?;
    }
    Ok(())
}

/// `void ScriptEngine_SetBindingFilter(engine, entity, int filter)` (0x27d540): the entity's
/// record's reserved player.
pub fn script_engine_set_binding_filter(c: &mut Cpu, this: u32, entity: u32, filter: u32) {
    let index = entity_index(c, entity);
    update_record(c, this, index, |r| r.reserved_player_id = filter as i32);
}

/// `void ScriptEngine_ClearBindingFilter(engine, entity)` (0x27d558): the reserved player -1.
pub fn script_engine_clear_binding_filter(c: &mut Cpu, this: u32, entity: u32) {
    let index = entity_index(c, entity);
    update_record(c, this, index, |r| r.reserved_player_id = -1);
}

/// The entities [`script_engine_collect_free_bindings`] collects from `records`, in order, at most
/// `max` (none for `max` 0): held (entity not null), not in use by a process, and free
/// (reserved player negative) or reserved for `owner`.
fn free_bindings(
    records: &[ScriptEntityRecord],
    owner: u32,
    max: u32,
) -> impl Iterator<Item = u32> {
    records
        .iter()
        .filter(move |r| {
            r.entity != 0
                && r.relation != STATE_PROCESS
                && (r.reserved_player_id < 0 || r.reserved_player_id as u32 == owner)
        })
        .map(|r| r.entity)
        .take(max as usize)
}

/// `int ScriptEngine_CollectFreeBindings(engine, int owner, void** out, int max)` (0x27d578): walk
/// the 30 records and collect the entities (stored at `out`) that are not processes (state not 1)
/// and are free (reserved player negative) or reserved for `owner`, until `max` are collected
/// (`max` 0 collects nothing). Gives how many.
pub fn script_engine_collect_free_bindings(
    c: &mut Cpu,
    this: u32,
    owner: u32,
    out: u32,
    max: u32,
) -> u32 {
    let records = read_script_engine(c, this, |e| e.entity_database);
    let mut n = 0u32;
    for entity in free_bindings(&records, owner, max) {
        wr32(c, out.wrapping_add(4 * n), entity);
        n += 1;
    }
    n
}

// --- The scripted camera. ----------------------------------------------------------------------

/// `ScriptObjCam* ScriptObjCam_ctor(self, int view)` (0x27d5e8): the object base
/// (`ScriptObj_ctor(self, 1)`), the camera vtable; then the camera is adopted: no player (-1), no
/// manager, entity or weight, the default base transform, the view index and the base rotations
/// cleared. Gives `self`.
pub fn script_obj_cam_ctor(c: &mut Cpu, this: u32, view: u32) -> R<u32> {
    crate::bxscriptengine::call_script_obj_ctor(c, this, 1)?;
    wr32(c, this.wrapping_add(CAM_VTABLE_FIELD), CAM_VTABLE);
    let transform = default_matrix(c);
    let cam = adopt_script_obj_camera(c, this);
    cam.player_id = -1;
    cam.camera_manager = 0;
    cam.camera_entity = 0;
    cam.weight = 0.0;
    cam.base_transform = transform;
    cam.view_index = view as i32;
    cam.base_rot_x = 0.0;
    cam.base_rot_y = 0.0;
    cam.base_rot_z = 0.0;
    Ok(this)
}

/// `void ScriptObjCam_SetBinding(self, anim)` (0x27d688): bind the camera to the camera entity
/// `anim`. A new entity: its player (`GetBindingProcess(GetInstance(), anim)`); a previous entity
/// ends its use first (vtable slot 5, with the old player), then the entity and player are
/// recorded and the use starts (slot 4). No entity: when one is bound, the base transform and
/// rotations reset, its use ends (slot 5) and the binding is cleared (player -1).
pub fn script_obj_cam_set_binding(c: &mut Cpu, this: u32, anim: u32) -> R<()> {
    if anim != 0 {
        let instance = call_get_instance(c)?;
        let player = call_get_binding_process(c, instance, anim)?;
        let (bound, old) = read_script_obj_camera(c, this, |m| (m.camera_entity, m.player_id));
        if bound != 0 {
            let (target, f) = vslot(c, this, CAM_VTABLE_FIELD, O_SLOT_RELEASE);
            gcall(c, f, [target, old as u32])?;
        }
        with_script_obj_camera(c, this, |m| {
            m.camera_entity = anim;
            m.player_id = player as i32;
        });
        let (target, f) = vslot(c, this, CAM_VTABLE_FIELD, O_SLOT_SET);
        gcall(c, f, [target, player])?;
    } else if read_script_obj_camera(c, this, |m| m.camera_entity) != 0 {
        let transform = default_matrix(c);
        let old = with_script_obj_camera(c, this, |m| {
            m.base_transform = transform;
            m.base_rot_x = 0.0;
            m.base_rot_y = 0.0;
            m.base_rot_z = 0.0;
            m.player_id
        });
        let (target, f) = vslot(c, this, CAM_VTABLE_FIELD, O_SLOT_RELEASE);
        gcall(c, f, [target, old as u32])?;
        with_script_obj_camera(c, this, |m| {
            m.camera_entity = 0;
            m.player_id = -1;
        });
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_dummy_read_fields(c: &mut Cpu) {
    adapt(c, e_dummy_read_fields)
}

fn e_dummy_read_fields(c: &mut Cpu, a: &Args) -> Done {
    script_dummy_obj_read_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_audio_read_fields(c: &mut Cpu) {
    adapt(c, e_audio_read_fields)
}

fn e_audio_read_fields(c: &mut Cpu, a: &Args) -> Done {
    script_audio_read_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_obj_table_ctor(c: &mut Cpu) {
    adapt(c, e_obj_table_ctor)
}

fn e_obj_table_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_obj_table_ctor(c, a.w(0))))
}

fn a_obj_table_dtor(c: &mut Cpu) {
    adapt(c, e_obj_table_dtor)
}

fn e_obj_table_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_engine_obj_table_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_add_script_obj(c: &mut Cpu) {
    adapt(c, e_add_script_obj)
}

fn e_add_script_obj(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_add_script_obj(c, a.w(0), a.w(1))?))
}

fn a_remove_script_obj(c: &mut Cpu) {
    adapt(c, e_remove_script_obj)
}

fn e_remove_script_obj(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_remove_script_obj(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_set_obj_binding_filter(c: &mut Cpu) {
    adapt(c, e_set_obj_binding_filter)
}

fn e_set_obj_binding_filter(c: &mut Cpu, a: &Args) -> Done {
    script_engine_set_obj_binding_filter(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_clear_obj_binding_filter(c: &mut Cpu) {
    adapt(c, e_clear_obj_binding_filter)
}

fn e_clear_obj_binding_filter(c: &mut Cpu, a: &Args) -> Done {
    script_engine_clear_obj_binding_filter(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_binding_has_process(c: &mut Cpu) {
    adapt(c, e_binding_has_process)
}

fn e_binding_has_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_binding_has_process(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_get_instance(c: &mut Cpu) {
    adapt(c, e_get_instance)
}

fn e_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(script_engine_get_instance(c)))
}

fn a_get_binding_process(c: &mut Cpu) {
    adapt(c, e_get_binding_process)
}

fn e_get_binding_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_binding_process(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_get_script_obj(c: &mut Cpu) {
    adapt(c, e_get_script_obj)
}

fn e_get_script_obj(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_script_obj(c, a.w(0), a.w(1))))
}

fn a_remove_binding(c: &mut Cpu) {
    adapt(c, e_remove_binding)
}

fn e_remove_binding(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_remove_binding(c, a.w(0), a.w(1))?))
}

fn a_activate_binding(c: &mut Cpu) {
    adapt(c, e_activate_binding)
}

fn e_activate_binding(c: &mut Cpu, a: &Args) -> Done {
    script_engine_activate_binding(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_deactivate_binding(c: &mut Cpu) {
    adapt(c, e_deactivate_binding)
}

fn e_deactivate_binding(c: &mut Cpu, a: &Args) -> Done {
    script_engine_deactivate_binding(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_set_binding_filter(c: &mut Cpu) {
    adapt(c, e_set_binding_filter)
}

fn e_set_binding_filter(c: &mut Cpu, a: &Args) -> Done {
    script_engine_set_binding_filter(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_clear_binding_filter(c: &mut Cpu) {
    adapt(c, e_clear_binding_filter)
}

fn e_clear_binding_filter(c: &mut Cpu, a: &Args) -> Done {
    script_engine_clear_binding_filter(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_collect_free_bindings(c: &mut Cpu) {
    adapt(c, e_collect_free_bindings)
}

fn e_collect_free_bindings(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_collect_free_bindings(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_cam_ctor(c: &mut Cpu) {
    adapt(c, e_cam_ctor)
}

fn e_cam_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_cam_ctor(c, a.w(0), a.w(1))?))
}

fn a_cam_set_binding(c: &mut Cpu) {
    adapt(c, e_cam_set_binding)
}

fn e_cam_set_binding(c: &mut Cpu, a: &Args) -> Done {
    script_obj_cam_set_binding(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptDummyObj_ReadFields called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dummy_read_fields(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027cbb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dummy_read_fields)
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
        let r = script_dummy_obj_read_fields(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ObjTableCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_obj_table_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027cdd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_obj_table_ctor)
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
        let v = script_engine_obj_table_ctor(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ObjTableDtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_obj_table_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027ce58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_obj_table_dtor)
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
        let r = script_engine_obj_table_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_AddScriptObj called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_script_obj(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027cea8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_script_obj)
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
        let r = script_engine_add_script_obj(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_BindingHasProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_has_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d2c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_binding_has_process)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = script_engine_binding_has_process(c, x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetBindingProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_binding_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d2f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_binding_process)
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
        let v = script_engine_get_binding_process(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetScriptObj called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_script_obj(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_script_obj)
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
        let v = script_engine_get_script_obj(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_RemoveBinding called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_binding(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_binding)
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
        let r = script_engine_remove_binding(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ActivateBinding called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_activate_binding(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_activate_binding)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_activate_binding(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_DeactivateBinding called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deactivate_binding(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d4a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_deactivate_binding)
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
        let r = script_engine_deactivate_binding(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_SetBindingFilter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_binding_filter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_binding_filter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        script_engine_set_binding_filter(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ClearBindingFilter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clear_binding_filter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d558;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clear_binding_filter)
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
        script_engine_clear_binding_filter(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_CollectFreeBindings called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_collect_free_bindings(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d578;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_collect_free_bindings)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let v = script_engine_collect_free_bindings(c, x0, x1, x2, x3);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObjCam_SetBinding called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_set_binding(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d688;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_set_binding)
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
        let r = script_obj_cam_set_binding(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAudio_ReadFields called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_read_fields(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027cc28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_read_fields)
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
        let r = script_audio_read_fields(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ClearObjBindingFilter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clear_obj_binding_filter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d170;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clear_obj_binding_filter)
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
        let r = script_engine_clear_obj_binding_filter(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_instance(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d2e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_instance)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = script_engine_get_instance(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_RemoveScriptObj called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_script_obj(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027cf88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_script_obj)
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
        let r = script_engine_remove_script_obj(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_SetObjBindingFilter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_obj_binding_filter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d0c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_obj_binding_filter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_set_obj_binding_filter(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0027_cbb0,
        a_dummy_read_fields,
        "ScriptDummyObj_ReadFields",
    ),
    (0x0027_cc28, a_audio_read_fields, "ScriptAudio_ReadFields"),
    (0x0027_cdd0, a_obj_table_ctor, "ScriptEngine_ObjTableCtor"),
    (0x0027_ce58, a_obj_table_dtor, "ScriptEngine_ObjTableDtor"),
    (0x0027_cea8, a_add_script_obj, "ScriptEngine_AddScriptObj"),
    (
        0x0027_cf88,
        a_remove_script_obj,
        "ScriptEngine_RemoveScriptObj",
    ),
    (
        0x0027_d0c0,
        a_set_obj_binding_filter,
        "ScriptEngine_SetObjBindingFilter",
    ),
    (
        0x0027_d170,
        a_clear_obj_binding_filter,
        "ScriptEngine_ClearObjBindingFilter",
    ),
    (
        0x0027_d2c8,
        a_binding_has_process,
        "ScriptEngine_BindingHasProcess",
    ),
    (0x0027_d2e8, a_get_instance, "ScriptEngine_GetInstance"),
    (
        0x0027_d2f0,
        a_get_binding_process,
        "ScriptEngine_GetBindingProcess",
    ),
    (0x0027_d320, a_get_script_obj, "ScriptEngine_GetScriptObj"),
    (0x0027_d390, a_remove_binding, "ScriptEngine_RemoveBinding"),
    (
        0x0027_d400,
        a_activate_binding,
        "ScriptEngine_ActivateBinding",
    ),
    (
        0x0027_d4a0,
        a_deactivate_binding,
        "ScriptEngine_DeactivateBinding",
    ),
    (
        0x0027_d540,
        a_set_binding_filter,
        "ScriptEngine_SetBindingFilter",
    ),
    (
        0x0027_d558,
        a_clear_binding_filter,
        "ScriptEngine_ClearBindingFilter",
    ),
    (
        0x0027_d578,
        a_collect_free_bindings,
        "ScriptEngine_CollectFreeBindings",
    ),
    (0x0027_d5e8, a_cam_ctor, "ScriptObjCam_ctor"),
    (0x0027_d688, a_cam_set_binding, "ScriptObjCam_SetBinding"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::ScriptChannelSpline;
    use ssx3_game_base::script_engine::{ScriptEngine, ScriptObjCamera};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x7a00;
    /// This file's gate word of the fake callees (the real bodies run when it is off), their
    /// call counter, the answer of the virtual calls and the track the channel answers.
    const GATE: u32 = DATA + 0x7a40;
    const COUNTER: u32 = GATE + 4;
    const ANS_VCALL: u32 = GATE + 8;
    const ANS_TRACK: u32 = GATE + 0xc;
    const MAGIC: u32 = 0x5d04_a4a4;

    /// The engine (0xa50 bytes; the fixture writes the first 0x2c0), the listener's vtable, the
    /// script objects (the one in the slots and the one to add) and their vtable, an entity (the
    /// binding object the calls take), the output buffer, the channel (an opaque address), a
    /// track, its vtable and the word the value pointer points at, the scripted camera and its
    /// vtable. Nothing else lies on a word the typed engine owns (0x0..0x2c0, 0x52c..0x628,
    /// 0xa48).
    const ENGINE: u32 = DATA + 0x9000;
    const LISTENER_VT: u32 = DATA + 0x9400;
    const OBJ_VT: u32 = DATA + 0xa000;
    const OBJ: u32 = DATA + 0xa100;
    const ADD: u32 = DATA + 0x9700;
    const ENTITY: u32 = DATA + 0x9800;
    const OUT: u32 = DATA + 0x9900;
    const CHANNEL: u32 = DATA + 0x9e00;
    const TRACK: u32 = DATA + 0x9a00;
    const TRACK_VT: u32 = DATA + 0x9a80;
    const VAL: u32 = DATA + 0x9b00;
    const CAM: u32 = DATA + 0x9c00;
    const CAM_VT: u32 = DATA + 0x9d00;
    /// The camera's bound entity (`mpCameraEntity`).
    const CAM_ENTITY: u32 = 0x14;
    /// The spline channel's current key value (`GetValue` points at it).
    const SPLINE_VALUE: u32 = 0x1c;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// `words` random words from `at`.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// The virtual calls answer from `ANS_VCALL` (the miss hook cannot answer zero).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == fakes::FAKE {
            Map::AsWith(*r, c.bus.read32(ANS_VCALL) as u64)
        } else {
            Map::Keep
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d04_a400 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the track the fixture scripted for the channel, everything else
    /// a pointer from a hash of the call index and the target (both sides make the same calls in
    /// the same order).
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            CHANNEL_GET_TRACK => c.bus.read32(ANS_TRACK),
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                c.bus.write32(ANS_VCALL, 0);
                c.bus.write32(ANS_TRACK, 0);
            }
        };
    }

    gate_fakes! {
        (fk_get_track, PV_GET_TRACK, CHANNEL_GET_TRACK, ssx3_ee::s07::OVERRIDE_002742C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_remove_all, PV_REMOVE_ALL, REMOVE_ALL_SCRIPT_OBJS, ssx3_ee::s07::OVERRIDE_0027D050, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_add_binding, PV_ADD_BINDING, ADD_BINDING, ssx3_ee::s07::OVERRIDE_0027D330, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_remove_binding, PV_REMOVE_BINDING, REMOVE_BINDING, ssx3_ee::s07::OVERRIDE_0027D390, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_filter, PV_SET_FILTER, SET_BINDING_FILTER, ssx3_ee::s07::OVERRIDE_0027D540, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_clear_filter, PV_CLEAR_FILTER, CLEAR_BINDING_FILTER, ssx3_ee::s07::OVERRIDE_0027D558, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_instance, PV_GET_INSTANCE, GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0027D2E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_binding_process, PV_GET_BINDING_PROCESS, GET_BINDING_PROCESS, ssx3_ee::s07::OVERRIDE_0027D2F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_clear_listener, PV_CLEAR_LISTENER, BINDING_CLEAR_LISTENER, ssx3_ee::s07::OVERRIDE_00282F90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_ctor, PV_OBJ_CTOR, SCRIPT_OBJ_CTOR, ssx3_ee::s07::OVERRIDE_00283200, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// Slots of a vtable at `vt` set to `{ delta, FAKE }` (a random delta each).
    fn fake_slots(c: &mut Cpu, r: &mut Rng, vt: u32, slots: &[u32]) {
        for slot in slots {
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(vt + 8 * slot, delta as u16);
            put32(c, vt + 8 * slot + 4, fakes::FAKE);
        }
    }

    /// The engine: every word random, then the listener (slot 4 a fake) and the objects `OBJ` and
    /// `ADD` (random words, the vtable `OBJ_VT` with slots 4 to 7 fakes). The fakes are armed.
    fn engine(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        noise(c, r, ENGINE, 0xb0);
        put32(c, ENGINE + E_LISTENER, LISTENER_VT);
        fake_slots(c, r, LISTENER_VT, &[L_SLOT_ACCEPT]);
        for obj in [OBJ, ADD] {
            noise(c, r, obj, 8);
            put32(c, obj + O_VTABLE, OBJ_VT);
        }
        fake_slots(c, r, OBJ_VT, &[4, 5, 6, 7]);
    }

    /// The entity the calls take, with record index `index` (and random other words).
    fn entity(c: &mut Cpu, r: &mut Rng, index: u32) {
        noise(c, r, ENTITY, 8);
        put32(c, ENTITY + ENTITY_INDEX, index);
    }

    /// The record `index`: the entity it holds (`OBJ`, so the reset write lands in the fixture),
    /// the owner slot and the state.
    fn set_record(c: &mut Cpu, index: u32, entity: u32, owner: u32, state: u32) {
        let rec = record(ENGINE, index);
        put32(c, rec + R_ENTITY, entity);
        put32(c, rec + R_OWNER, owner);
        put32(c, rec + R_STATE, state);
    }

    /// All 20 object slots hold `OBJ`.
    fn all_objects(c: &mut Cpu) {
        for k in 0..OBJECT_SLOTS {
            put32(c, ENGINE + 4 * k, OBJ);
        }
    }

    /// A channel whose track (a spline channel: a random delta in both vtable slots, both fakes)
    /// is answered by the channel call; the slot calls answer the value pointer, which the value
    /// call dereferences and the custom call stores as it is: half the time `VAL` (random
    /// content), half the time the track's own current key value with the track adopted stale;
    /// the output buffer random.
    fn channel(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, ANS_TRACK, TRACK);
        noise(c, r, TRACK, ScriptChannelSpline::SIZE / 4);
        put32(c, TRACK + T_VTABLE, TRACK_VT);
        fake_slots(c, r, TRACK_VT, &[T_SLOT_VALUE, T_SLOT_CUSTOM]);
        noise(c, r, VAL, 4);
        noise(c, r, OUT, 12);
        noise(c, r, CHANNEL, 8);
        if r.next_u32() % 2 == 0 {
            put32(c, ANS_VCALL, TRACK + SPLINE_VALUE);
            adopt_stale::<ScriptChannelSpline>(c, TRACK);
        } else {
            put32(c, ANS_VCALL, VAL);
        }
    }

    /// The engine adopted (its typed words stale in the block) half the time: after the
    /// fixture's last raw write.
    fn stale_engine(c: &mut Cpu, r: &mut Rng) {
        maybe_stale::<ScriptEngine>(c, r, ENGINE);
    }

    /// The default matrix (`.rodata`, zero in the test machine) random.
    fn matrix(c: &mut Cpu, r: &mut Rng) {
        noise(c, r, DEFAULT_MATRIX, 16);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// A random delta in both track vtable slots; the value pointer's word and the custom data
    /// stored (two channel reads, track index 0).
    #[test]
    fn dummy_read_fields_boundary() {
        run(a_dummy_read_fields, 0x0027_cbb0, SEEDS, &|c, r, _| {
            channel(c, r);
            args(c, &[CHANNEL, OUT]);
        });
    }

    /// As the dummy: five tracks, indices 0 to 4, ten words stored.
    #[test]
    fn audio_read_fields_boundary() {
        run(a_audio_read_fields, 0x0027_cc28, SEEDS, &|c, r, _| {
            channel(c, r);
            args(c, &[CHANNEL, OUT]);
        });
    }

    /// Random engine contents: the vtable, the live pointer, 20 slots and 30 records set.
    #[test]
    fn obj_table_ctor_boundary() {
        store_v0!(t, a_obj_table_ctor);
        run(t, 0x0027_cdd0, SEEDS, &|c, r, _| {
            engine(c, r);
            let live = r.next_u32();
            put32(c, GAME_GP + GP_DATABASE, live);
            stale_engine(c, r);
            args(c, &[ENGINE]);
        });
    }

    /// Five flag combinations (bit 0 deletes the object); the live pointer set before.
    #[test]
    fn obj_table_dtor_boundary() {
        run(a_obj_table_dtor, 0x0027_ce58, SEEDS, &|c, r, _| {
            engine(c, r);
            put32(c, GAME_GP + GP_DATABASE, ENGINE);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[ENGINE, flags]);
        });
    }

    /// The first free slot at 0, 1, 5, 19 or none (20: nothing stored); the object with no
    /// entities (answer 0), one, two and three.
    #[test]
    fn add_script_obj_boundary() {
        store_v0!(t, a_add_script_obj);
        run(t, 0x0027_cea8, SEEDS, &|c, r, _| {
            engine(c, r);
            let first_free = pick(r, &[0, 1, 5, 19, 20]);
            for k in 0..OBJECT_SLOTS {
                let v = if k < first_free {
                    OBJ
                } else if k == first_free {
                    0
                } else {
                    pick(r, &[0, OBJ])
                };
                put32(c, ENGINE + 4 * k, v);
            }
            let count = pick(r, &[0, 1, 2, 3]);
            put32(c, ANS_VCALL, count);
            stale_engine(c, r);
            args(c, &[ENGINE, ADD]);
        });
    }

    /// A free slot (0 returned); an object with no entities (answer 0), one, two, three.
    #[test]
    fn remove_script_obj_boundary() {
        store_v0!(t, a_remove_script_obj);
        run(t, 0x0027_cf88, SEEDS, &|c, r, _| {
            engine(c, r);
            for k in 0..OBJECT_SLOTS {
                let v = pick(r, &[0, OBJ]);
                put32(c, ENGINE + 4 * k, v);
            }
            let count = pick(r, &[0, 1, 2, 3]);
            put32(c, ANS_VCALL, count);
            let index = pick(r, &[0, 1, 7, 19]);
            stale_engine(c, r);
            args(c, &[ENGINE, index]);
        });
    }

    /// No entities (answer 0), one, two, three; a random filter and slot.
    #[test]
    fn set_obj_binding_filter_boundary() {
        run(a_set_obj_binding_filter, 0x0027_d0c0, SEEDS, &|c, r, _| {
            engine(c, r);
            all_objects(c);
            let count = pick(r, &[0, 1, 2, 3]);
            put32(c, ANS_VCALL, count);
            let index = pick(r, &[0, 1, 7, 19]);
            let filter = r.next_u32();
            stale_engine(c, r);
            args(c, &[ENGINE, index, filter]);
        });
    }

    /// As the set test, without the filter.
    #[test]
    fn clear_obj_binding_filter_boundary() {
        run(
            a_clear_obj_binding_filter,
            0x0027_d170,
            SEEDS,
            &|c, r, _| {
                engine(c, r);
                all_objects(c);
                let count = pick(r, &[0, 1, 2, 3]);
                put32(c, ANS_VCALL, count);
                let index = pick(r, &[0, 1, 7, 19]);
                stale_engine(c, r);
                args(c, &[ENGINE, index]);
            },
        );
    }

    /// The record's word equal to the process or not; records 0 to 29.
    #[test]
    fn binding_has_process_boundary() {
        store_v0!(t, a_binding_has_process);
        run(t, 0x0027_d2c8, SEEDS, &|c, r, _| {
            engine(c, r);
            let i = r.next_u32() % RECORD_COUNT;
            let process = pick(r, &[0, 1, 0xffff_ffff, 0x1234_5678]);
            let word = pick(r, &[process, process, 7, 0x1234_5678]);
            put32(c, record(ENGINE, i) + R_VALUE, word);
            stale_engine(c, r);
            args(c, &[ENGINE, i, process]);
        });
    }

    /// A random live pointer.
    #[test]
    fn get_instance_boundary() {
        store_v0!(t, a_get_instance);
        run(t, 0x0027_d2e8, SEEDS, &|c, r, _| {
            let live = r.next_u32();
            put32(c, GAME_GP + GP_DATABASE, live);
            args(c, &[]);
        });
    }

    /// The record's state 1 (the value returned: random) or not (-1 returned).
    #[test]
    fn get_binding_process_boundary() {
        store_v0!(t, a_get_binding_process);
        run(t, 0x0027_d2f0, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32() % RECORD_COUNT;
            entity(c, r, index);
            let state = pick(r, &[0, 1, 1, 2, 0xffff_ffff]);
            put32(c, record(ENGINE, index) + R_STATE, state);
            stale_engine(c, r);
            args(c, &[ENGINE, ENTITY]);
        });
    }

    /// Slots 0, 1, 7, 19 (any word, the pointer or null).
    #[test]
    fn get_script_obj_boundary() {
        store_v0!(t, a_get_script_obj);
        run(t, 0x0027_d320, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 7, 19]);
            stale_engine(c, r);
            args(c, &[ENGINE, index]);
        });
    }

    /// The record's state 1 (the listener of the entity cleared, called with `a1` = 1) and other
    /// states; the record's entity `OBJ` (its index word reset).
    #[test]
    fn remove_binding_boundary() {
        store_v0!(t, a_remove_binding);
        run(t, 0x0027_d390, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32() % RECORD_COUNT;
            entity(c, r, index);
            let state = pick(r, &[0, 1, 1, 2, 0xffff_ffff]);
            set_record(c, index, OBJ, 3, state);
            stale_engine(c, r);
            args(c, &[ENGINE, ENTITY]);
        });
    }

    /// The listener accepts (answer 1 or another word: nothing more) or declines (0: the owner's
    /// object's slot 4 is called with the object in `a2`).
    #[test]
    fn activate_binding_boundary() {
        run(a_activate_binding, 0x0027_d400, SEEDS, &|c, r, _| {
            engine(c, r);
            all_objects(c);
            let index = r.next_u32() % RECORD_COUNT;
            entity(c, r, index);
            let owner = pick(r, &[0, 1, 7, 19]);
            set_record(c, index, OBJ, owner, 0);
            let accepted = pick(r, &[0, 0, 1, 0x1234]);
            put32(c, ANS_VCALL, accepted);
            let value = r.next_u32();
            stale_engine(c, r);
            args(c, &[ENGINE, ENTITY, value]);
        });
    }

    /// As the activate test: the old value (random, now and then -1) offered; declined, the
    /// object's slot 5 called.
    #[test]
    fn deactivate_binding_boundary() {
        run(a_deactivate_binding, 0x0027_d4a0, SEEDS, &|c, r, _| {
            engine(c, r);
            all_objects(c);
            let index = r.next_u32() % RECORD_COUNT;
            entity(c, r, index);
            let owner = pick(r, &[0, 1, 7, 19]);
            set_record(c, index, OBJ, owner, 1);
            let value = pick(r, &[0xffff_ffff, 5, 0x1234_5678]);
            put32(c, record(ENGINE, index) + R_VALUE, value);
            let accepted = pick(r, &[0, 0, 1, 0x1234]);
            put32(c, ANS_VCALL, accepted);
            stale_engine(c, r);
            args(c, &[ENGINE, ENTITY]);
        });
    }

    /// Records 0 to 29, a random filter.
    #[test]
    fn set_binding_filter_boundary() {
        run(a_set_binding_filter, 0x0027_d540, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32() % RECORD_COUNT;
            entity(c, r, index);
            let filter = r.next_u32();
            stale_engine(c, r);
            args(c, &[ENGINE, ENTITY, filter]);
        });
    }

    /// Records 0 to 29.
    #[test]
    fn clear_binding_filter_boundary() {
        run(a_clear_binding_filter, 0x0027_d558, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32() % RECORD_COUNT;
            entity(c, r, index);
            stale_engine(c, r);
            args(c, &[ENGINE, ENTITY]);
        });
    }

    /// Records free (entity null), process records (state 1), reserved for the key, reserved for
    /// another player and free of reservation (negative); `max` 0, 1, 3, 10, 30 and 100 (some
    /// runs end on `max`, some on the 30th record), the key 5 or 7 (or -1).
    #[test]
    fn collect_free_bindings_boundary() {
        store_v0!(t, a_collect_free_bindings);
        run(t, 0x0027_d578, SEEDS, &|c, r, _| {
            engine(c, r);
            let key = pick(r, &[5, 7, 0xffff_ffff]);
            for i in 0..RECORD_COUNT {
                let rec = record(ENGINE, i);
                let entity = pick(r, &[0, 0x0090_0000 + 0x10 * i, 0x0090_0000 + 0x10 * i]);
                let state = pick(r, &[0, 1, 2, 0xffff_ffff]);
                let reserved = pick(r, &[0xffff_ffff, key, 5, 7, 9, 0x8000_0000]);
                put32(c, rec + R_ENTITY, entity);
                put32(c, rec + R_STATE, state);
                put32(c, rec + R_RESERVED, reserved);
            }
            noise(c, r, OUT, 0x40);
            let max = pick(r, &[0, 1, 3, 10, 30, 100]);
            stale_engine(c, r);
            args(c, &[ENGINE, key, OUT, max]);
        });
    }

    /// Random camera contents: the base constructor called with 1, the vtable, the words and
    /// the matrix set.
    #[test]
    fn cam_ctor_boundary() {
        store_v0!(t, a_cam_ctor);
        run(t, 0x0027_d5e8, SEEDS, &|c, r, _| {
            engine(c, r);
            matrix(c, r);
            noise(c, r, CAM, 0x20);
            let owner = r.next_u32();
            args(c, &[CAM, owner]);
        });
    }

    /// A camera with no animation or one bound; the argument no animation or `anim`: bind (the
    /// process looked up; a previous animation released first), unbind (matrix reset, the process
    /// released) and nothing (no animation either way).
    #[test]
    fn cam_set_binding_boundary() {
        run(a_cam_set_binding, 0x0027_d688, SEEDS, &|c, r, _| {
            engine(c, r);
            matrix(c, r);
            noise(c, r, CAM, 0x20);
            put32(c, CAM + CAM_VTABLE_FIELD, CAM_VT);
            fake_slots(c, r, CAM_VT, &[4, 5]);
            let bound = pick(r, &[0, 0x0093_0000, 0x0093_0010]);
            put32(c, CAM + CAM_ENTITY, bound);
            let anim = pick(r, &[0, 0x0094_0000, 0x0094_0020]);
            maybe_stale::<ScriptObjCamera>(c, r, CAM);
            args(c, &[CAM, anim]);
        });
    }
}

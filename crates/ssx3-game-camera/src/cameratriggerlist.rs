//! `src/camera/trigger/cameratriggerlist.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerlist-1`): the camera trigger list's destructor, trigger insert,
//! file loader, header reader, trigger free walk, data clear and version reader.
//!
//! The list (`CameraTriggerList`) and its triggers stay in guest RAM where the register-level
//! code still reads them, through named offsets: the list is `{ Triggers (+0x0), NumTriggers
//! (+0x4), NextID (+0x8), Cookie (+0xc), Time (+0x10) }`; a trigger is `{ ID (+0x0), Type (+0x4),
//! Volume (+0x8), EnterAction (+0xc), ExitAction (+0x10), Kind (+0x1c) }` (0x24 bytes). Calls
//! into code that is still register-level (the allocator, `EA_MemFree`, the loader, `ReadHeader`,
//! `ReadTrigger`, `AddTrigger`, `Trigger_dtor`, `ResetHeader`, the actions' virtual slot 1)
//! stay `gcall`s by address so the call logs match the old bodies'.
//!
//! The free walk (`CameraTriggerMan_FreeTriggers`) re-reads the list's array pointer, the trigger
//! pointer and the action pointers at the old body's points across every guest call: the
//! allocator, the virtual purge and the trigger destructor can all change them.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the free walk, stack frames
//! and callee-saved spills, and the stale argument registers the old bodies leave for callees
//! that do not read them. Kernel services: none.
//!
//! `CameraTriggerMan_Parse` (0x16c228) (n47) is typed and installed. Its trigger-pointer slot is
//! lent to `ReadTrigger` (it reads it through its pointer and never writes it) and kept as a
//! Rust value here; the stream cursor is the serializer's `void** stream` object: one word lent
//! (`scratch::lend`) to the register-level `ReadVersion`, `ReadHeader` and `ReadTrigger` for the whole parse (the
//! serializer library and the deeper trigger readers advance it through the pointer). The typed
//! body never reads it back. It is the one place where such a lent stream object crosses
//! several calls; the orchestrator should confirm that decision.
//!
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

/// `CameraTriggerMan_FreeTriggers(this)`.
#[cfg(test)]
const FREE_TRIGGERS: u32 = 0x0016_bf40;
/// `CameraTriggerMan_ResetHeader(this)`.
#[cfg(test)]
const RESET_HEADER: u32 = 0x0016_c390;
/// `CameraTriggerMan_Parse(this, void* buffer)`.
#[cfg(test)]
const PARSE: u32 = 0x0016_c228;
type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const READ_TRIGGER: u32 = 0x0016_c428;
#[cfg(test)]
const ADD_TRIGGER: u32 = 0x0016_c120;
/// `operator_new(size, tag, flags, align)` with a name tag (the trigger objects).
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7d70;
/// `CameraTrigger_dtor(trigger, flags)`.
#[cfg(test)]
const TRIGGER_DTOR: u32 = 0x0016_c5a8;
/// `Serialize_ReadU32_2(void** cursor, u32* out)` (`get_uint`).
const READ_U32: u32 = 0x002d_2558;
/// `operator_new__FUi(size, tag, flags, align)`.
#[cfg(test)]
const OPERATOR_NEW: u32 = 0x0031_7e30;
/// `__builtin_delete(ptr)` (`operator_delete`).
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EA_MemFree(ptr)`.
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
/// `BXFILE_exists(name)` and the path size helper.
#[cfg(test)]
const BXFILE_EXISTS: u32 = 0x0031_7f38;
#[cfg(test)]
const FILE_SIZE: u32 = 0x0031_7f98;
/// `FILE_loadpackat(name, buffer, size)`.
#[cfg(test)]
const FILE_LOADPACKAT: u32 = 0x003e_2470;

// --- Guest data. -------------------------------------------------------------------------------

// The trigger list (`CameraTriggerList`).
const LIST_TRIGGERS: u32 = 0x0;
const LIST_NUM_TRIGGERS: u32 = 0x4;
const LIST_NEXT_ID: u32 = 0x8;
const LIST_COOKIE: u32 = 0xc;
const LIST_TIME: u32 = 0x10;

// A trigger (`tCameraTrigger`): its owned parts.
const TRIGGER_VOLUME: u32 = 0x8;
const TRIGGER_ENTER_ACTION: u32 = 0xc;
const TRIGGER_EXIT_ACTION: u32 = 0x10;
/// The maximum number of triggers `insert` appends.
const MAX_TRIGGERS: i64 = 120;
/// The destructor flags passed to `CameraTrigger_dtor`.
const TRIGGER_DTOR_FLAGS: u32 = 3;

// An action part (`sTrigPart_16BF40`): its vtable pointer at +0x4; slot 1 (offset 0x8) is
// `{ i16 delta; i16; fn }`, the virtual `purge`.
const PART_VTABLE: u32 = 0x4;
const PART_SLOT_BYTES: u32 = 8;
const VT_PURGE: u32 = PART_SLOT_BYTES;
const PART_FN: u32 = VT_PURGE + 4;

/// The file version `Parse` accepts (`kCookie`).
const FILE_VERSION: u32 = 7;
/// The allocation tags of the trigger array and of a trigger (`0x460000 - back`).
const TRIGGER_ARRAY_TAG: u32 = 0x0046_0000 - 0x40c0;
const TRIGGER_TAG: u32 = 0x0046_0000 - 0x40a8;
/// The size of a trigger (`tCameraTrigger`) and the words `Parse` initialises before reading it:
/// ID (+0x0) 0, Type (+0x4) 3, Volume/EnterAction/ExitAction (+0x8/+0xc/+0x10) 0, Kind (+0x1c) 4.
const TRIGGER_SIZE: u32 = 0x24;
const TRIGGER_ID: u32 = 0x0;
const TRIGGER_TYPE: u32 = 0x4;
const TRIGGER_KIND: u32 = 0x1c;
const TRIGGER_INIT_TYPE: u32 = 3;
const TRIGGER_INIT_KIND: u32 = 4;

/// The loader's allocation tag (`0x460000 - back`) and flags.
const LOAD_BUFFER_TAG: u32 = 0x0046_0000 - 0x40d0;
const LOAD_BUFFER_FLAGS: u32 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Read the trigger pointer stored in the list's array at `offset` (`arr + 4 * i`); the old
/// bodies read `this->Triggers` again at each point.
fn trigger_at(c: &mut Cpu, this: u32, offset: u32) -> u32 {
    let base = rd32(c, this.wrapping_add(LIST_TRIGGERS));
    rd32(c, base.wrapping_add(offset))
}

/// Purge and delete one owned action part of a trigger (`trigger + part_off`): the virtual
/// `purge` (slot 1 of `*(part + 4)`, called with `part + delta`) and then `operator_delete`.
/// The trigger, its part pointer and the list's array pointer are re-read across the virtual
/// call, as the old body does.
fn free_trigger_part(c: &mut Cpu, this: u32, offset: u32, part_off: u32) -> R<()> {
    let trigger = trigger_at(c, this, offset);
    let part = rd32(c, trigger.wrapping_add(part_off));
    if part == 0 {
        return Ok(());
    }
    let vtable = rd32(c, part.wrapping_add(PART_VTABLE));
    let delta = c.lh(vtable.wrapping_add(VT_PURGE)) as u32;
    let target = rd32(c, vtable.wrapping_add(PART_FN));
    gcall(c, target, [part.wrapping_add(delta)])?;
    let trigger = trigger_at(c, this, offset);
    let part = rd32(c, trigger.wrapping_add(part_off));
    ssx3_game_mem::delete::call_builtin_delete_a(c, part)?;
    let trigger = trigger_at(c, this, offset);
    wr32(c, trigger.wrapping_add(part_off), 0);
    Ok(())
}

// --- CameraTriggerMan_Destroy (0x16c098). ------------------------------------------------------

/// `void CameraTriggerMan_Destroy(CameraTriggerMan* this)` (0x16c098): free the trigger list
/// (`FreeTriggers`), then free the trigger array and clear the pointer when it is set.
pub fn camera_trigger_man_destroy(c: &mut Cpu, this: u32) -> R<()> {
    call_camera_trigger_man_free_triggers(c, this)?;
    let triggers = rd32(c, this.wrapping_add(LIST_TRIGGERS));
    if triggers != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, triggers)?;
        wr32(c, this.wrapping_add(LIST_TRIGGERS), 0);
    }
    Ok(())
}

// --- CameraTriggerMan_AddTrigger (0x16c120). ---------------------------------------------------

/// `int CameraTriggerMan_AddTrigger(CameraTriggerMan* man, void* value, int index)` (0x16c120):
/// append `value` when `index` is negative and fewer than 120 triggers are stored, else store at
/// `index`. Returns 1, or 0 when an append finds the list full. The index is compared as the
/// whole 64-bit register; the count is read as a sign-extended word.
pub fn camera_trigger_man_add_trigger(c: &mut Cpu, man: u32, value: u32, index: i64) -> u32 {
    if index < 0 {
        let count = c.lw(man.wrapping_add(LIST_NUM_TRIGGERS)) as i64;
        if count < MAX_TRIGGERS {
            let base = rd32(c, man.wrapping_add(LIST_TRIGGERS));
            let slot = base.wrapping_add((count as u32) << 2);
            wr32(c, slot, value);
            let next = rd32(c, man.wrapping_add(LIST_NUM_TRIGGERS)).wrapping_add(1);
            wr32(c, man.wrapping_add(LIST_NUM_TRIGGERS), next);
            1
        } else {
            0
        }
    } else {
        let base = rd32(c, man.wrapping_add(LIST_TRIGGERS));
        let slot = base.wrapping_add((index as u32) << 2);
        wr32(c, slot, value);
        1
    }
}

// --- CameraTriggerMan_LoadFile (0x16c170). -----------------------------------------------------

/// `int CameraTriggerMan_LoadFile(CameraTriggerMan* this, const char* name)` (0x16c170): when
/// the file exists, free the old list, size and load the file into a buffer, parse it and free
/// the buffer. Returns 1 when the file is missing, 2 when the buffer allocation failed, else the
/// parse status.
pub fn camera_trigger_man_load_file(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let exists = ssx3_game_sys::eafile::call_adapt_path_exists(c, name)?;
    if exists == 0 {
        return Ok(1);
    }
    call_camera_trigger_man_free_triggers(c, this)?;
    let size = ssx3_game_sys::eafile::call_adapt_get_path_size(c, name)?;
    let buf = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        size,
        LOAD_BUFFER_TAG,
        LOAD_BUFFER_FLAGS,
        0,
    )?;
    ssx3_game_sys::eafile::call_adapt_load_decompressed_into_thunk(c, name, buf, size)?;
    if buf != 0 {
        let status = call_camera_trigger_man_parse(c, this, buf)?;
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buf)?;
        Ok(status)
    } else {
        Ok(2)
    }
}

// --- CameraTriggerMan_ReadHeader (0x16c3d0). ---------------------------------------------------

/// `int CameraTriggerMan_ReadHeader(CameraTriggerMan* this, void** buffer)` (0x16c3d0): read
/// three serialized words into `Time` (+0x10), `NumTriggers` (+0x4) and `NextID` (+0x8), in
/// that order, and return 0.
pub fn camera_trigger_man_read_header(c: &mut Cpu, this: u32, buffer: u32) -> R<u32> {
    gcall(c, READ_U32, [buffer, this.wrapping_add(LIST_TIME)])?;
    gcall(c, READ_U32, [buffer, this.wrapping_add(LIST_NUM_TRIGGERS)])?;
    gcall(c, READ_U32, [buffer, this.wrapping_add(LIST_NEXT_ID)])?;
    Ok(0)
}

// --- CameraTriggerMan_FreeTriggers (0x16bf40). -------------------------------------------------

/// `void CameraTriggerMan_FreeTriggers(CameraTriggerMan* this)` (0x16bf40): for every trigger
/// (`i < NumTriggers`), delete its volume, purge and delete its EnterAction and ExitAction
/// (virtual slot 1), destroy a non-null trigger with `Trigger_dtor(t, 3)`, clear the slot, then
/// reset the header. Every list/trigger/part pointer is re-read across guest calls, and the count
/// is re-read after each trigger.
pub fn camera_trigger_man_free_triggers(c: &mut Cpu, this: u32) -> R<()> {
    let mut count = c.lw(this.wrapping_add(LIST_NUM_TRIGGERS)) as i64;
    let mut i: u32 = 0;
    if count > 0 {
        loop {
            let offset = i << 2;
            let trigger = trigger_at(c, this, offset);
            let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
            if volume != 0 {
                ssx3_game_mem::delete::call_builtin_delete_a(c, volume)?;
                let trigger = trigger_at(c, this, offset);
                wr32(c, trigger.wrapping_add(TRIGGER_VOLUME), 0);
            }
            free_trigger_part(c, this, offset, TRIGGER_ENTER_ACTION)?;
            free_trigger_part(c, this, offset, TRIGGER_EXIT_ACTION)?;
            let trigger = trigger_at(c, this, offset);
            if trigger != 0 {
                crate::cameratriggervolumes::call_camera_trigger_dtor(
                    c,
                    trigger,
                    TRIGGER_DTOR_FLAGS,
                )?;
            }
            let base = rd32(c, this.wrapping_add(LIST_TRIGGERS));
            wr32(c, base.wrapping_add(offset), 0);
            i = i.wrapping_add(1);
            count = c.lw(this.wrapping_add(LIST_NUM_TRIGGERS)) as i64;
            if !((i as i32 as i64) < count) {
                break;
            }
        }
    }
    crate::camera_fields::call_reset_trigger_header(c, this)?;
    Ok(())
}

// --- CameraTriggerMan_Parse (0x16c228). --------------------------------------------------------

/// `int CameraTriggerMan_Parse(CameraTriggerMan* this, void* buffer)` (0x16c228): reset the
/// header, read the version into the cookie (a mismatch stores the expected version and returns
/// 3), read the header (a non-zero answer is returned whole), allocate the trigger array and read
/// `NumTriggers` triggers: each is allocated, initialised (type 3, kind 4, the other words
/// zero), read by `ReadTrigger` and inserted at its index; a failing read destroys a non-null
/// trigger with `Trigger_dtor(t, 3)` and returns the read's whole 64-bit answer. Success stores
/// the version in the cookie again and returns 0. The count and cookie are re-read at the old
/// body's points across guest calls. The stream cursor is one stack word lent to the
/// register-level readers for the whole parse (see the module header); the trigger pointer slot
/// is lent to `ReadTrigger` and kept as a Rust value here.
pub fn camera_trigger_man_parse(c: &mut Cpu, this: u32, buffer: u32) -> R<u64> {
    // The cursor and the trigger slot go to the readers by address: lent guest memory.
    lend(c, 0x10, |c, frame| -> R<u64> {
        let cursor = frame;
        let slot = frame.wrapping_add(4);
        wr32(c, cursor, buffer);
        crate::camera_fields::call_reset_trigger_header(c, this)?;
        call_camera_trigger_man_read_version(c, this, cursor)?;
        if rd32(c, this.wrapping_add(LIST_COOKIE)) != FILE_VERSION {
            wr32(c, this.wrapping_add(LIST_COOKIE), FILE_VERSION);
            return Ok(3);
        }
        call_camera_trigger_man_read_header(c, this, cursor)?;
        let status = c.g[V0][0];
        if status != 0 {
            return Ok(status);
        }
        let bytes = rd32(c, this.wrapping_add(LIST_NUM_TRIGGERS)) << 2;
        let array =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, bytes, TRIGGER_ARRAY_TAG, 0, 0)?;
        let mut count = c.lw(this.wrapping_add(LIST_NUM_TRIGGERS)) as i64;
        wr32(c, this.wrapping_add(LIST_TRIGGERS), array);
        let mut i: i32 = 0;
        while count > 0 {
            let trigger = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                TRIGGER_SIZE,
                TRIGGER_TAG,
                0,
                0,
            )?;
            let cookie = rd32(c, this.wrapping_add(LIST_COOKIE));
            wr32(c, slot, trigger);
            wr32(c, trigger.wrapping_add(TRIGGER_KIND), TRIGGER_INIT_KIND);
            wr32(c, trigger.wrapping_add(TRIGGER_VOLUME), 0);
            wr32(c, trigger.wrapping_add(TRIGGER_ENTER_ACTION), 0);
            wr32(c, trigger.wrapping_add(TRIGGER_EXIT_ACTION), 0);
            wr32(c, trigger.wrapping_add(TRIGGER_ID), 0);
            wr32(c, trigger.wrapping_add(TRIGGER_TYPE), TRIGGER_INIT_TYPE);
            crate::cameratriggerman_8::call_camera_trigger_man_read_trigger(
                c, cursor, slot, cookie,
            )?;
            let read = c.g[V0][0];
            if read != 0 {
                if trigger != 0 {
                    crate::cameratriggervolumes::call_camera_trigger_dtor(
                        c,
                        trigger,
                        TRIGGER_DTOR_FLAGS,
                    )?;
                }
                return Ok(read);
            }
            call_camera_trigger_man_add_trigger(c, this, trigger, i as u32)?;
            i = i.wrapping_add(1);
            count = c.lw(this.wrapping_add(LIST_NUM_TRIGGERS)) as i64;
            if !((i as i64) < count) {
                break;
            }
        }
        wr32(c, this.wrapping_add(LIST_COOKIE), FILE_VERSION);
        Ok(0)
    })
}

// --- CameraTriggerMan_ClearData (0x16bf20). ----------------------------------------------------

/// `CameraTriggerMan* CameraTriggerMan_ClearData(CameraTriggerMan* this)` (0x16bf20): clear the
/// list's `Triggers` pointer and call `ResetHeader(this)`; `v0` keeps the callee's answer.
pub fn camera_trigger_man_clear_data(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this.wrapping_add(LIST_TRIGGERS), 0);
    crate::camera_fields::call_reset_trigger_header(c, this)?;
    Ok(())
}

// --- CameraTriggerMan_ReadVersion (0x16c3a8). --------------------------------------------------

/// `void CameraTriggerMan_ReadVersion(CameraTriggerMan* this, void** buffer)` (0x16c3a8): read
/// one serialized word into the list's `Cookie` (+0xc) and leave the serializer's answer in `v0`.
pub fn camera_trigger_man_read_version(c: &mut Cpu, this: u32, buffer: u32) -> R<()> {
    gcall(c, READ_U32, [buffer, this.wrapping_add(LIST_COOKIE)])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish with the whole 64-bit answer in `v0`.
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

fn a_camera_trigger_man_parse(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_parse)
}

fn e_camera_trigger_man_parse(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(camera_trigger_man_parse(c, a.w(0), a.w(1))?))
}

fn a_camera_trigger_man_destroy(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_destroy)
}

fn e_camera_trigger_man_destroy(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_destroy(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_add_trigger(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_add_trigger)
}

fn e_camera_trigger_man_add_trigger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_man_add_trigger(
        c,
        a.w(0),
        a.w(1),
        a.d(2) as i64,
    )))
}

fn a_camera_trigger_man_load_file(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_load_file)
}

fn e_camera_trigger_man_load_file(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_man_load_file(c, a.w(0), a.w(1))?))
}

fn a_camera_trigger_man_read_header(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_read_header)
}

fn e_camera_trigger_man_read_header(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_man_read_header(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_man_free_triggers(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_free_triggers)
}

fn e_camera_trigger_man_free_triggers(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_free_triggers(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_clear_data(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_clear_data)
}

fn e_camera_trigger_man_clear_data(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_clear_data(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_read_version(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_read_version)
}

fn e_camera_trigger_man_read_version(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_read_version(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTriggerMan_FreeTriggers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_free_triggers(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016bf40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_free_triggers)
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
        let ra = c.g[RA][0];
        let r = camera_trigger_man_free_triggers(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_Destroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_destroy(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_destroy)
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
        let ra = c.g[RA][0];
        let r = camera_trigger_man_destroy(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_AddTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_add_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c120;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_add_trigger)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = camera_trigger_man_add_trigger(c, x0, x1, ssx3_ee_rt::cpu::sx(x2) as i64);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_Parse called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_parse(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_parse)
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
        let r = camera_trigger_man_parse(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_ReadVersion called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_read_version(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c3a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_read_version)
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
        let r = camera_trigger_man_read_version(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_ReadHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_read_header(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c3d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_read_header)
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
        let r = camera_trigger_man_read_header(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_c098,
        a_camera_trigger_man_destroy,
        "CameraTriggerMan_Destroy",
    ),
    (
        0x0016_c120,
        a_camera_trigger_man_add_trigger,
        "CameraTriggerMan_AddTrigger",
    ),
    (
        0x0016_c170,
        a_camera_trigger_man_load_file,
        "CameraTriggerMan_LoadFile",
    ),
    (
        0x0016_c3d0,
        a_camera_trigger_man_read_header,
        "CameraTriggerMan_ReadHeader",
    ),
    (
        0x0016_bf40,
        a_camera_trigger_man_free_triggers,
        "CameraTriggerMan_FreeTriggers",
    ),
    (
        0x0016_bf20,
        a_camera_trigger_man_clear_data,
        "CameraTriggerMan_ClearData",
    ),
    (
        0x0016_c3a8,
        a_camera_trigger_man_read_version,
        "CameraTriggerMan_ReadVersion",
    ),
    (
        0x0016_c228,
        a_camera_trigger_man_parse,
        "CameraTriggerMan_Parse",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 128;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerlist`).
    const GATE: u32 = DATA + 0x4860;
    const MAGIC: u32 = 0x5e32_0017;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    /// Fake controls inside the private fixture range.
    const CTRL: u32 = FIX + 0x3f000;
    const CTRL_EXISTS: u32 = CTRL;
    const CTRL_SIZE: u32 = CTRL + 4;
    const CTRL_NEW: u32 = CTRL + 8;
    const CTRL_PARSE_STATUS: u32 = CTRL + 0xc;
    const CTRL_UNWIND: u32 = CTRL + 0x10;
    /// The file version cookie (`kCookie`) the trigger list keeps.
    const COOKIE: u32 = 7;
    /// `Parse` fixtures: the call counters, failure controls (1-based call numbers, 0 = never)
    /// and the `ReadTrigger` journal, inside the fake-control range.
    const P_NEW_COUNT: u32 = CTRL + 0x20;
    const P_NEW_NULL_AT: u32 = CTRL + 0x24;
    const P_READ_COUNT: u32 = CTRL + 0x28;
    const P_READ_FAIL_AT: u32 = CTRL + 0x2c;
    const P_READ_STATUS: u32 = CTRL + 0x30;
    const P_LOG: u32 = CTRL + 0x100;
    /// The trigger objects and the array the fake allocators hand out.
    const P_ARRAY: u32 = FIX + 0x2000;
    const P_TRIGGERS: u32 = FIX + 0x8000;
    const P_BUFFER: u32 = FIX + 0x7000;
    const NEW_NAMED: u32 = OPERATOR_NEW_NAMED;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_raw(c: &mut Cpu, a: usize, v: u64) {
        c.g[a][0] = v;
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    store_v0!(destroy_typed, a_camera_trigger_man_destroy);
    store_v0!(add_trigger_typed, a_camera_trigger_man_add_trigger);
    store_v0!(load_file_typed, a_camera_trigger_man_load_file);
    store_v0!(read_header_typed, a_camera_trigger_man_read_header);
    store_v0!(free_triggers_typed, a_camera_trigger_man_free_triggers);
    store_v0!(clear_data_typed, a_camera_trigger_man_clear_data);
    store_v0!(read_version_typed, a_camera_trigger_man_read_version);

    fn parse_typed(c: &mut Cpu) {
        a_camera_trigger_man_parse(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake that unwinds at the call whose target is in `CTRL_UNWIND`: it leaves `v` in `v0`
    /// and a wrong `pc`, as a host-thread unwind does.
    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn maybe_unwind(c: &mut Cpu, target: u32, v: u32) -> bool {
        if c.bus.read32(CTRL_UNWIND) == target {
            c.g[V0][0] = sx(v);
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_reset_header s02 OVERRIDE_0016C390 f_0016c390__generated |c| {
            let list = c.g[A0][0] as u32;
            wr32(c, list.wrapping_add(LIST_TIME), 0);
            wr32(c, list.wrapping_add(LIST_COOKIE), COOKIE);
            wr32(c, list.wrapping_add(LIST_NUM_TRIGGERS), 0);
            wr32(c, list.wrapping_add(LIST_NEXT_ID), 0);
            if maybe_unwind(c, RESET_HEADER, COOKIE) {
                return;
            }
            answer(c, COOKIE);
        };
        fake_read_u32 s09 OVERRIDE_002D2558 f_002d2558__generated |c| {
            let stream = c.g[A0][0] as u32;
            let out = c.g[A1][0] as u32;
            let cur = rd32(c, stream);
            let v = rd32(c, cur);
            wr32(c, out, v);
            wr32(c, stream, cur.wrapping_add(4));
            if maybe_unwind(c, READ_U32, 4) {
                return;
            }
            answer(c, 4);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            if maybe_unwind(c, BUILTIN_DELETE, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_trigger_dtor s02 OVERRIDE_0016C5A8 f_0016c5a8__generated |c| {
            if maybe_unwind(c, TRIGGER_DTOR, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_free_triggers s02 OVERRIDE_0016BF40 f_0016bf40__generated |c| {
            if maybe_unwind(c, FREE_TRIGGERS, COOKIE) {
                return;
            }
            answer(c, COOKIE);
        };
        fake_parse s02 OVERRIDE_0016C228 f_0016c228__generated |c| {
            let status = rd32(c, CTRL_PARSE_STATUS);
            if maybe_unwind(c, PARSE, status) {
                return;
            }
            answer(c, status);
        };
        // `Parse`: the named allocator hands out consecutive trigger blocks (null at the call
        // numbered in `P_NEW_NULL_AT`).
        fake_new_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = rd32(c, P_NEW_COUNT).wrapping_add(1);
            wr32(c, P_NEW_COUNT, n);
            let ptr = if rd32(c, P_NEW_NULL_AT) == n {
                0
            } else {
                P_TRIGGERS + 0x40 * (n - 1)
            };
            if maybe_unwind(c, NEW_NAMED, ptr) {
                return;
            }
            answer(c, ptr);
        };
        // `ReadTrigger` advances the cursor word through its pointer and journals what it can
        // see: the cursor, the slot's trigger and the words `Parse` initialised. It fails with
        // the whole 64-bit status in `P_READ_STATUS` at the call numbered `P_READ_FAIL_AT`.
        fake_read_trigger s02 OVERRIDE_0016C428 f_0016c428__generated |c| {
            let n = rd32(c, P_READ_COUNT).wrapping_add(1);
            wr32(c, P_READ_COUNT, n);
            let cursor_at = c.g[A0][0] as u32;
            let slot = c.g[A1][0] as u32;
            let cur = rd32(c, cursor_at);
            wr32(c, cursor_at, cur.wrapping_add(8));
            let trigger = rd32(c, slot);
            let at = P_LOG + 0x20 * (n % 8);
            c.bus.write32(at, cur);
            c.bus.write32(at + 4, trigger);
            let v = rd32(c, trigger.wrapping_add(TRIGGER_TYPE));
            c.bus.write32(at + 8, v);
            let v = rd32(c, trigger.wrapping_add(TRIGGER_KIND));
            c.bus.write32(at + 12, v);
            let v = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
            c.bus.write32(at + 16, v);
            let status = if rd32(c, P_READ_FAIL_AT) == n {
                c.bus.read64(P_READ_STATUS)
            } else {
                0
            };
            if maybe_unwind(c, READ_TRIGGER, status as u32) {
                return;
            }
            answer64(c, status);
        };
        fake_add_trigger s02 OVERRIDE_0016C120 f_0016c120__generated |c| {
            if maybe_unwind(c, ADD_TRIGGER, 1) {
                return;
            }
            answer(c, 1);
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            if maybe_unwind(c, MEM_FREE, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let ptr = rd32(c, CTRL_NEW);
            if maybe_unwind(c, OPERATOR_NEW, ptr) {
                return;
            }
            answer(c, ptr);
        };
        fake_bxfile_exists s10 OVERRIDE_00317F38 f_00317f38__generated |c| {
            let exists = rd32(c, CTRL_EXISTS);
            if maybe_unwind(c, BXFILE_EXISTS, exists) {
                return;
            }
            answer(c, exists);
        };
        fake_file_size s10 OVERRIDE_00317F98 f_00317f98__generated |c| {
            let size = rd32(c, CTRL_SIZE);
            if maybe_unwind(c, FILE_SIZE, size) {
                return;
            }
            answer(c, size);
        };
        fake_loadpackat s14 OVERRIDE_003E2470 f_003e2470__generated |c| {
            if maybe_unwind(c, FILE_LOADPACKAT, 0) {
                return;
            }
            answer(c, 0);
        };
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes gated on, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CameraTriggerMan_Destroy. -------------------------------------------------------------

    /// Reached: null trigger array (no free); non-null trigger array (free and clear); unwind at
    /// `FreeTriggers` and at `EA_MemFree`. Not reached: none.
    #[test]
    fn camera_trigger_man_destroy_boundary() {
        run(destroy_typed, 0x0016_c098, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, r, list, 0x10);
            let triggers = if seed % 3 == 0 {
                0
            } else {
                FIX + 0x6000 + 0x40 * (seed % 8)
            };
            put32(c, list + LIST_TRIGGERS, triggers);
            let unwind = match seed {
                7 => FREE_TRIGGERS,
                14 => MEM_FREE,
                _ => 0,
            };
            if seed == 14 {
                put32(c, list + LIST_TRIGGERS, FIX + 0x6000);
            }
            put32(c, CTRL_UNWIND, unwind);
            put_raw(c, A0, sx(list));
        });
    }

    // --- CameraTriggerMan_AddTrigger. ----------------------------------------------------------

    /// Reached: negative whole-register indexes (append, full count >= 120 returns 0, count 119
    /// and sign-extended negative counts wrap the slot), non-negative indexes including a
    /// noncanonical high word (slot from the low word). Not reached: none.
    #[test]
    fn camera_trigger_man_add_trigger_boundary() {
        run(add_trigger_typed, 0x0016_c120, SEEDS, &|c, r, seed| {
            let man = FIX + 0x1000;
            let arr = FIX + 0x2000;
            fill(c, r, man, 0x500);
            let counts = [0u32, 1, 119, 120, 121, 200, 0x8000_0000, 0xffff_ffff];
            let count = counts[((seed / 4) % counts.len() as u32) as usize];
            put32(c, man + LIST_TRIGGERS, arr);
            put32(c, man + LIST_NUM_TRIGGERS, count);
            let index = match seed % 4 {
                0 => -1i64,
                1 => -2i64,
                2 => (r.next_u32() % 119) as i64,
                _ => 0x1_0000_0000i64 | (r.next_u32() % 30) as i64,
            };
            let value = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            put_raw(c, A0, sx(man));
            put_raw(c, A1, value);
            put_raw(c, A2, index as u64);
        });
    }

    // --- CameraTriggerMan_LoadFile. ------------------------------------------------------------

    /// Reached: missing file (returns 1); buffer allocation null (returns 2 after loadpackat);
    /// parse status 0/1/2/3/7 returned; size values including 0 and 0xffffffff; unwind at
    /// FreeTriggers, file size, operator_new, loadpackat, Parse and EA_MemFree. Not reached: none.
    #[test]
    fn camera_trigger_man_load_file_boundary() {
        run(load_file_typed, 0x0016_c170, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000;
            let name = FIX + 0x5000;
            fill(c, r, list, 0x20);
            for (i, b) in b"triggers.bin\0".iter().enumerate() {
                c.bus.write8(name + i as u32, *b);
            }
            let special = seed % 20 == 19;
            let (exists, buf, status, size, unwind): (u32, u32, u32, u32, u32) = if special {
                let target = match (seed / 20) % 6 {
                    0 => FREE_TRIGGERS,
                    1 => FILE_SIZE,
                    2 => OPERATOR_NEW,
                    3 => FILE_LOADPACKAT,
                    4 => PARSE,
                    _ => MEM_FREE,
                };
                (1, FIX + 0x6000, 7, 0x40, target)
            } else if seed % 5 == 0 {
                (0, 0, 0, 0, 0)
            } else if seed % 7 == 0 {
                (1, 0, 0, 0x55, 0)
            } else {
                let exists = if seed % 11 == 0 { 2 } else { 1 };
                let size = [0, 4, 0x100, 0x1234, 0xffff_ffff][(seed as usize) % 5];
                let buf = FIX + 0x6000 + 0x100 * (seed % 4);
                let status = [0, 3, 1, 2][((seed / 3) % 4) as usize];
                (exists, buf, status, size, 0)
            };
            put32(c, CTRL_EXISTS, exists);
            put32(c, CTRL_SIZE, size);
            put32(c, CTRL_NEW, buf);
            put32(c, CTRL_PARSE_STATUS, status);
            put32(c, CTRL_UNWIND, unwind);
            put_raw(c, A0, sx(list));
            put_raw(c, A1, sx(name));
        });
    }

    // --- CameraTriggerMan_ReadHeader. ----------------------------------------------------------

    /// Reached: the three serializer reads into +0x10, +0x4, +0x8 with the cursor advanced, and
    /// unwind at the serializer. Not reached: none.
    #[test]
    fn camera_trigger_man_read_header_boundary() {
        run(read_header_typed, 0x0016_c3d0, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let stream = FIX + 0x2000 + 0x40 * (seed % 4);
            let cursor = FIX + 0x3000 + 0x40 * (seed % 4);
            fill(c, r, list, 0x10);
            fill(c, r, cursor, 8);
            put32(c, stream, cursor);
            put32(c, CTRL_UNWIND, if seed % 32 == 31 { READ_U32 } else { 0 });
            put_raw(c, A0, sx(list));
            put_raw(c, A1, sx(stream));
        });
    }

    // --- CameraTriggerMan_FreeTriggers. --------------------------------------------------------

    /// Reached: empty and negative counts; 1..3 triggers with null and non-null slots; volume
    /// null/non-null; EnterAction and ExitAction null/non-null with positive and negative vtable
    /// deltas; trigger null and non-null; count re-read at the end of each round; unwind at
    /// operator_delete, Trigger_dtor and ResetHeader. Not reached: a callee that changes the
    /// list count or array pointer mid-walk (the body re-reads both; the fixture keeps them
    /// stable).
    #[test]
    fn camera_trigger_man_free_triggers_boundary() {
        const FT_LIST: u32 = FIX + 0x1000;
        const FT_ARRAY: u32 = FIX + 0x2000;
        const FT_TRIG: u32 = FIX + 0x3000;
        const FT_PART: u32 = FIX + 0x5000;
        const FT_VT: u32 = FIX + 0x7000;
        const FT_VOLUME: u32 = FIX + 0x9000;
        run(free_triggers_typed, 0x0016_bf40, SEEDS, &|c, r, seed| {
            let special = seed >= 120;
            let count: i32 = if special {
                let unwind =
                    [BUILTIN_DELETE, TRIGGER_DTOR, RESET_HEADER][((seed - 120) % 3) as usize];
                put32(c, CTRL_UNWIND, unwind);
                2
            } else {
                put32(c, CTRL_UNWIND, 0);
                [0i32, -1, 1, 2, 3][((seed / 4) % 5) as usize]
            };
            fill(c, r, FT_LIST, 8);
            fill(c, r, FT_ARRAY, 8);
            fill(c, r, FT_TRIG, 0x80);
            fill(c, r, FT_PART, 0x100);
            fill(c, r, FT_VOLUME, 0x20);
            put32(c, FT_LIST + LIST_TRIGGERS, FT_ARRAY);
            put32(c, FT_LIST + LIST_NUM_TRIGGERS, count as u32);
            if count > 0 {
                for i in 0..(count as u32) {
                    let trig_ptr = if !special && r.next_u32() % 6 == 0 {
                        0
                    } else {
                        FT_TRIG + 0x40 * i
                    };
                    put32(c, FT_ARRAY + 4 * i, trig_ptr);
                    if trig_ptr == 0 {
                        continue;
                    }
                    if special || r.next_u32() % 2 == 0 {
                        put32(c, trig_ptr + TRIGGER_VOLUME, FT_VOLUME + 0x40 * i);
                    } else {
                        put32(c, trig_ptr + TRIGGER_VOLUME, 0);
                    }
                    for (k, off) in [TRIGGER_ENTER_ACTION, TRIGGER_EXIT_ACTION]
                        .into_iter()
                        .enumerate()
                    {
                        if special || r.next_u32() % 2 == 0 {
                            let part = FT_PART + 0x40 * (i * 2 + k as u32);
                            let vt = FT_VT + 0x40 * (i * 2 + k as u32);
                            let delta = r.next_u32() as u16;
                            c.bus.write16(vt + VT_PURGE, delta);
                            put32(c, vt + PART_FN, fakes::FAKE + 0x10 * (i * 2 + k as u32 + 1));
                            put32(c, part + PART_VTABLE, vt);
                            put32(c, trig_ptr + off, part);
                        } else {
                            put32(c, trig_ptr + off, 0);
                        }
                    }
                }
            }
            put_raw(c, A0, sx(FT_LIST));
        });
    }

    // --- CameraTriggerMan_ClearData. -----------------------------------------------------------

    /// Reached: clearing a non-zero first word then ResetHeader, and unwind at ResetHeader.
    /// Not reached: none.
    #[test]
    fn camera_trigger_man_clear_data_boundary() {
        run(clear_data_typed, 0x0016_bf20, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, r, list, 0x10);
            put32(c, list + LIST_TRIGGERS, FIX + 0x6000 + 0x20 * (seed % 4));
            put32(
                c,
                CTRL_UNWIND,
                if seed % 32 == 31 { RESET_HEADER } else { 0 },
            );
            put_raw(c, A0, sx(list));
        });
    }

    // --- CameraTriggerMan_ReadVersion. ---------------------------------------------------------

    /// Reached: the serializer read into the list's Cookie with the cursor advanced, and unwind
    /// at the serializer. Not reached: none.
    #[test]
    fn camera_trigger_man_read_version_boundary() {
        run(read_version_typed, 0x0016_c3a8, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let stream = FIX + 0x2000 + 0x40 * (seed % 4);
            let cursor = FIX + 0x3000 + 0x40 * (seed % 4);
            fill(c, r, list, 0x10);
            fill(c, r, cursor, 4);
            put32(c, stream, cursor);
            put32(c, CTRL_UNWIND, if seed % 32 == 31 { READ_U32 } else { 0 });
            put_raw(c, A0, sx(list));
            put_raw(c, A1, sx(stream));
        });
    }

    // --- CameraTriggerMan_Parse. ---------------------------------------------------------------

    /// `Parse` on a serialized buffer (`version`, `time`, `count`, `next id`, then trigger data)
    /// with the real `ResetHeader`-fake, `ReadVersion` and `ReadHeader` over the fake serializer.
    ///
    /// Reached: a wrong version (cookie rewritten, returns 3); right version with count 0,
    /// negative, 1, 2, 3 and 5 triggers; every read succeeding (each trigger inserted at its
    /// index, the cookie stored at the end); a read failing at the first, a middle and the last
    /// trigger with whole-register answers (1, 3, a status whose low word is 0 but whose high word
    /// is not, and a negative one); a failing read of a null allocation (no destructor) and of a
    /// real one (`Trigger_dtor(t, 3)`); the unwinds at every callee. The cursor and the words
    /// `Parse` initialised are journaled at each `ReadTrigger`. Not reached: a `ReadHeader`
    /// answer that is not zero (the fake serializer and the real body always return 0).
    #[test]
    fn camera_trigger_man_parse_boundary() {
        run(parse_typed, 0x0016_c228, 160, &|c, r, seed| {
            let list = FIX + 0x1000;
            fill(c, r, list, 8);
            fill(c, r, P_TRIGGERS, 0x200 / 4);
            fill(c, r, P_BUFFER, 0x10);
            let count = [0u32, 0xffff_ffff, 1, 2, 3, 5][(seed % 6) as usize];
            let version = if seed % 11 == 0 { 6 } else { COOKIE };
            put32(c, P_BUFFER, version);
            put32(c, P_BUFFER + 4, 0x1234_0000 + seed);
            put32(c, P_BUFFER + 8, count);
            put32(c, P_BUFFER + 12, 0x77);
            put32(c, CTRL_NEW, P_ARRAY);
            put32(c, P_NEW_COUNT, 0);
            put32(c, P_READ_COUNT, 0);
            let triggers = if (count as i32) > 0 { count } else { 0 };
            let fail_at = match (seed / 6) % 4 {
                0 => 0,
                1 => 1,
                2 => triggers.max(1).div_ceil(2),
                _ => triggers,
            };
            put32(c, P_READ_FAIL_AT, fail_at);
            let statuses: [u64; 4] = [1, 3, 0x1_0000_0000, 0xffff_ffff_ffff_fffd];
            c.bus
                .write64(P_READ_STATUS, statuses[((seed / 24) % 4) as usize]);
            // A null allocation at the failing read (no destructor), else a real one.
            put32(c, P_NEW_NULL_AT, if seed % 17 == 5 { fail_at } else { 0 });
            let unwind = if seed >= 140 {
                [
                    RESET_HEADER,
                    READ_U32,
                    OPERATOR_NEW,
                    NEW_NAMED,
                    READ_TRIGGER,
                    ADD_TRIGGER,
                    TRIGGER_DTOR,
                ][((seed - 140) % 7) as usize]
            } else {
                0
            };
            put32(c, CTRL_UNWIND, unwind);
            put_raw(c, A0, sx(list));
            put_raw(c, A1, sx(P_BUFFER));
        });
    }
}

//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-3`; typed state #407): the script engine's bank slots (load,
//! unload, cancel, the free-slot and by-id searches, the two async-load completions), its
//! free-node list, the script mode exit, the dummy script object and the field readers of the
//! script camera and view objects.
//!
//! The engine's own fields are its typed [`ScriptEngine`] (the free setup-info list
//! `setup_info_unused`, the filter file, buffer and table, the playing NIS list, the skip delay,
//! the async load count and the attaching bank number); each bank slot is its own typed
//! [`ScriptBankInfo`](ssx3_game_base::script_engine::ScriptBankInfo) at `engine + 0x628 + 0x10 i`
//! (`CLEAR_SLOT` takes its address; its typed port reads the object there). The data manager
//! (`engine + 0x51c`) is passed to its own methods. What stays guest: the setup-info nodes
//! (three index words, flags `+0xc`, link `+0x10`), the loaded filter data, the dummy object
//! (`cScriptObjGS`, not typed) and the channel vptrs the track calls read.
//!
//! Calls into code that is still register-level are `gcall`s by address with the callee's real
//! arguments only (the C++ signatures); `a1` of a virtual call holds the method's address, as the
//! compiled code issues it.
//!
//! Buffers whose address a callee receives are lent guest memory (`scratch::lend`), as large as
//! the old frames gave them: the bank loaded handler's name buffer and output words (0x90
//! bytes), the filter handler's and the dummy object's output words (0x10 bytes).
//!
//! Floats: none (the camera and view readers copy raw words, as `lwc1`/`swc1` do).
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loop back edges, stack
//! frames and saved registers, the scratch values the old bodies left in registers (the stale
//! argument lanes of their callees, `v0` of the void functions), and `LoadBankAsync`'s second
//! test of the slot's async file after the count (nothing runs in between that could clear it).

/// `ASYNCFILE_load(name, flags, mem_size)`: start a plain async load; the async file.
#[cfg(test)]
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;
/// `ASYNCFILE_loadat(name, mem, mem_size)`: start a load into a buffer; the async file.
#[cfg(test)]
const ASYNC_FILE_LOAD_INTO: u32 = 0x003d_f748;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{
    BANK_SLOT_COUNT, ScriptEngine, bank_slot_at, read_bank_slot, read_script_engine,
    with_bank_slot, with_script_engine,
};

type R<T> = Result<T, Unwound>;

/// No argument registers (`gcall` clears them all).
const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `ASYNCFILE_cancel(file)`.
#[cfg(test)]
const ASYNC_FILE_CANCEL: u32 = 0x003d_faf0;
/// `ASYNCFILE_release(file, &data, &size)`: takes the finished load's buffer and size.
#[cfg(test)]
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
/// `tSSXScriptBankInfo_Clear(slot)`.
#[cfg(test)]
const CLEAR_SLOT: u32 = 0x0027_7f08;
/// `cDataManager_DetachData(manager, handle)`: the data instance.
#[cfg(test)]
const DETACH_DATA: u32 = 0x0027_5a20;
/// `cDataManager_AttachData(manager, name, data, size)`: the new data handle.
#[cfg(test)]
const ATTACH_DATA: u32 = 0x0027_5920;
/// `cMemMan_free(ptr)`.
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
/// `sprintf(buffer, format, ...)`.
const SPRINTF: u32 = 0x0041_7828;
/// `ScriptEngine_PollAsyncLoads(engine)`.
#[cfg(test)]
const POLL_ASYNC_LOADS: u32 = 0x0027_8918;
/// `SSXAudioSystem_GetInstance()` / `SSXAudioSystem_EndScriptMusic(audio)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
#[cfg(test)]
const AUDIO_END_SCRIPT_MUSIC: u32 = 0x0028_e888;
/// `WorldPainter_SetScriptSurfaceMode(mode)`.
#[cfg(test)]
const SET_SCRIPT_SURFACE_MODE: u32 = 0x002e_f368;
/// `ScriptBinding_ctor(self)` / `ScriptObj_ctor(self, slots)` / `ScriptObj_Deactivate(self)`.
#[cfg(test)]
const SCRIPT_BINDING_CTOR: u32 = 0x0028_2f60;
#[cfg(test)]
const SCRIPT_OBJ_CTOR: u32 = 0x0028_3200;
#[cfg(test)]
const SCRIPT_OBJ_DEACTIVATE: u32 = 0x0028_3440;
/// `ScriptDummyObj_ReadFields(args, out)`.
#[cfg(test)]
const DUMMY_READ_FIELDS: u32 = 0x0027_cbb0;
/// `InSeq_ChannelGetTrack(channel, index)`: the track object.
#[cfg(test)]
const CHANNEL_GET_TRACK: u32 = 0x0027_42c8;

// --- Guest data. -------------------------------------------------------------------------------

/// `keNISList_Num`: "script mode off" in `playing_nis_list`.
const NIS_LIST_NONE: i32 = 2;

/// The first bank slot handed out for async loads (0 and 1 never are).
const FIRST_SOUND_SLOT: u32 = 2;
/// `mCurrAttachingBankNum` when no bank is attaching.
const NO_ATTACHING_BANK: i32 = 10;

/// A setup-info node (guest): three index words, the flags word (`+0xc`) and the link (`+0x10`).
const NODE_FLAGS: u32 = 0xc;
const NODE_NEXT: u32 = 0x10;
/// The loaded filter data: a count word, then entries of two words (the second is relocated by
/// the data's base when the first is set).
const FILTER_HEADER: u32 = 4;
const FILTER_ENTRY_SHIFT: u32 = 3;
const FILTER_ENTRY_VALUE: u32 = 4;

/// The format `sprintf` makes the data name of a loaded bank with (`"async%08d"`, a literal of
/// the game).
const BANK_NAME_FORMAT: u32 = 0x0048_1eb0;
/// The name buffer, the data pointer and the size words of `OnBankLoaded`'s frame.
const BANK_SCRATCH: u32 = 0x90;
const BANK_OUT_DATA: u32 = 0x80;
const BANK_OUT_SIZE: u32 = 0x84;
/// The output words of `AsyncFile_GetResult` in `OnFilterLoaded`, and of the dummy object's
/// field reader.
const OUT_WORDS: u32 = 0x10;

// The dummy script object: the binding base, the script object at `+0xc` and two vtables.
const DUMMY_OBJ: u32 = 0xc;
const DUMMY_OBJ_SLOTS: u32 = 4;
const DUMMY_VTABLE: u32 = 0x0048_22e0;
const DUMMY_OBJ_VTABLE: u32 = 0x0048_2318;
const DUMMY_OBJ_VTABLE_AT: u32 = 0x18;
/// The command the dummy object accepts.
const DUMMY_COMMAND: u32 = 6;

// A track object (`*(obj + 4)` is its vtable, the channel's raw vptr) and its vtable slots
// (`{ i16 delta; i16; u32 fn }`).
const TRACK_VTABLE: u32 = 0x4;
const SLOT_VALUE: u32 = 0x20;
const SLOT_END: u32 = 0x28;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// One async load less in flight.
fn pending_down(c: &mut Cpu, this: u32) {
    with_script_engine(c, this, |e| e.num_asyncs = e.num_asyncs.wrapping_sub(1));
}

/// A call of method `slot` (`{ i16 delta; i16; u32 fn }` at `vtable + slot`) of the object
/// `obj` whose vtable pointer is at `obj + 4`: `this = obj + delta`, `a1` holds the method's
/// address (the compiled code issues the call from that register).
fn track_call(c: &mut Cpu, obj: u32, slot: u32) -> R<u32> {
    let vt = rd32(c, obj.wrapping_add(TRACK_VTABLE));
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let f = rd32(c, at.wrapping_add(4));
    gcall(c, f, [obj.wrapping_add(delta), f])
}

/// The word a track's value method points at: the typed channel's current key value as a rule,
/// so it is read through a window.
fn track_value(c: &mut Cpu, track: u32) -> R<u32> {
    let src = track_call(c, track, SLOT_VALUE)?;
    Ok(c.peek_at(&[src], |c| rd32(c, src)))
}

/// `out[i] = *track_i->value()` for the first `count` tracks of the sequencer channel `chan`.
fn read_track_words(c: &mut Cpu, chan: u32, out: u32, count: u32) -> R<()> {
    for i in 0..count {
        let track = ssx3_game_replay::replaycache::call_in_seq_channel_get_track(c, chan, i)?;
        let word = track_value(c, track)?;
        wr32(c, out.wrapping_add(4 * i), word);
    }
    Ok(())
}

// --- Bank slots. -------------------------------------------------------------------------------

/// `void ScriptEngine_LoadBankAsync(ScriptEngine* self, int bank, char* name, int flags, int key,
/// void* mem, int mem_size)` (0x27b370, `AsyncLoadScriptBank`): store the key in bank slot
/// `bank`, start the load (into `mem` when given, else a plain async load with `flags`), then
/// account for it: a slot that got an async file counts as in flight, else it is cleared.
#[allow(clippy::too_many_arguments)]
pub fn script_engine_load_bank_async(
    c: &mut Cpu,
    this: u32,
    bank: u32,
    name: u32,
    flags: u32,
    key: u32,
    mem: u32,
    mem_size: u32,
) -> R<()> {
    let slot = bank_slot_at(this, bank);
    with_bank_slot(c, slot, |s| s.data_identifier = key as i32);
    let (file, dynamic) = if mem != 0 {
        (
            ssx3_game_fe::feasyncfile_3::call_async_file_load_into_a(c, name, mem, mem_size)?,
            0,
        )
    } else {
        (
            ssx3_game_fe::feasyncfile_3::call_async_file_load_a(c, name, flags)?,
            1,
        )
    };
    with_bank_slot(c, slot, |s| {
        s.async_handle = file;
        s.dynamic_mem = dynamic;
    });
    if file == 0 {
        crate::datamanager::call_script_bank_slot_clear(c, slot)?;
    } else {
        with_script_engine(c, this, |e| e.num_asyncs = e.num_asyncs.wrapping_add(1));
    }
    Ok(())
}

/// `void ScriptEngine_UnloadBank(ScriptEngine* self, int index)` (0x27b410, `PurgeScriptBank`):
/// release what slot `index` holds (a data instance: detach it and free it when the engine
/// allocated it; else the async file: cancel it, release its result and count it out) and clear
/// the slot.
pub fn script_engine_unload_bank(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let slot = bank_slot_at(this, index);
    let (handle, file) = read_bank_slot(c, slot, |s| (s.attach_handle, s.async_handle));
    if handle != 0 {
        let manager = this.wrapping_add(ScriptEngine::DATA_MANAGER);
        let instance = crate::datamanager::call_data_instance_man_remove_data(c, manager, handle)?;
        let dynamic = read_bank_slot(c, slot, |s| s.dynamic_mem);
        if dynamic != 0 && instance != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, instance)?;
        }
    } else if file != 0 {
        release_async(c, this, slot, file)?;
    }
    crate::datamanager::call_script_bank_slot_clear(c, slot)?;
    Ok(())
}

/// Cancel the async load `file` of `slot`, release its result (read the slot again after the
/// cancel, as the old bodies do) and count it out.
fn release_async(c: &mut Cpu, this: u32, slot: u32, file: u32) -> R<()> {
    ssx3_game_fe::feasyncfile_3::call_async_file_cancel_a(c, file)?;
    let file = read_bank_slot(c, slot, |s| s.async_handle);
    ssx3_game_sys::ea_stream_file::call_get_result(c, file, 0, 0)?;
    pending_down(c, this);
    Ok(())
}

/// `void ScriptEngine_CancelBankLoad(ScriptEngine* self, int index)` (0x27b4b8,
/// `CancelAsyncLoadScriptBank`): cancel and release the async load in slot `index`, count it out
/// and clear the slot; nothing when the slot has no async file.
pub fn script_engine_cancel_bank_load(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let slot = bank_slot_at(this, index);
    let file = read_bank_slot(c, slot, |s| s.async_handle);
    if file != 0 {
        release_async(c, this, slot, file)?;
        crate::datamanager::call_script_bank_slot_clear(c, slot)?;
    }
    Ok(())
}

/// Whether a bank slot holds nothing: no async file and no data handle.
fn slot_free(c: &mut Cpu, this: u32, index: u32) -> bool {
    read_bank_slot(c, bank_slot_at(this, index), |s| {
        s.async_handle == 0 && s.attach_handle == 0
    })
}

/// `int ScriptEngine_FindFreeBankSlot(ScriptEngine* self)` (0x27b528,
/// `GetNextAvailableAsyncBankID`): the first free sound-bank slot (2 to 9; no data handle and no
/// async file), else -1.
pub fn script_engine_find_free_bank_slot(c: &mut Cpu, this: u32) -> u32 {
    (FIRST_SOUND_SLOT..BANK_SLOT_COUNT)
        .find(|&index| slot_free(c, this, index))
        .unwrap_or(u32::MAX)
}

/// `int ScriptEngine_FindBankSlotById(ScriptEngine* self, int key, int start)` (0x27b578,
/// `GetBankNumberByDataIdentifier`): the first slot from `start` that is in use (a data handle
/// or an async file) and whose key equals `key`, else -1.
pub fn script_engine_find_bank_slot_by_id(c: &mut Cpu, this: u32, key: u32, start: u32) -> u32 {
    let mut index = start;
    while (index as i32) < BANK_SLOT_COUNT as i32 {
        let (in_use, id) = read_bank_slot(c, bank_slot_at(this, index), |s| {
            (
                s.async_handle != 0 || s.attach_handle != 0,
                s.data_identifier,
            )
        });
        if in_use && id as u32 == key {
            return index;
        }
        index = index.wrapping_add(1);
    }
    u32::MAX
}

/// `void ScriptEngine_OnBankLoaded(ScriptEngine* self, void* file)` (0x27b5d8,
/// `ProcessAsyncLoadScriptBankComplete`): the slot whose async file is `file` (if any) has
/// finished: take the result and count it out; with an empty result clear the slot, else name
/// the data (`sprintf` of the slot's key), drop the file and attach the data to the data
/// manager, keeping the handle in the slot (the attaching bank number holds the slot index
/// meanwhile and 10 after).
pub fn script_engine_on_bank_loaded(c: &mut Cpu, this: u32, file: u32) -> R<()> {
    let Some(index) = (0..BANK_SLOT_COUNT)
        .find(|&i| read_bank_slot(c, bank_slot_at(this, i), |s| s.async_handle) == file)
    else {
        return Ok(());
    };
    let slot = bank_slot_at(this, index);
    lend(c, BANK_SCRATCH, |c, buf| -> R<()> {
        let out_data = buf.wrapping_add(BANK_OUT_DATA);
        let out_size = buf.wrapping_add(BANK_OUT_SIZE);
        ssx3_game_sys::ea_stream_file::call_get_result(c, file, out_data, out_size)?;
        let (data, size) = (rd32(c, out_data), rd32(c, out_size));
        pending_down(c, this);
        if size == 0 {
            crate::datamanager::call_script_bank_slot_clear(c, slot)?;
            return Ok(());
        }
        let key = read_bank_slot(c, slot, |s| s.data_identifier) as u32;
        gcall(c, SPRINTF, [buf, BANK_NAME_FORMAT, key])?;
        with_bank_slot(c, slot, |s| s.async_handle = 0);
        with_script_engine(c, this, |e| e.curr_attaching_bank_num = index as i32);
        let manager = this.wrapping_add(ScriptEngine::DATA_MANAGER);
        let handle =
            crate::datamanager::call_data_instance_man_add_data(c, manager, buf, data, size)?;
        with_bank_slot(c, slot, |s| s.attach_handle = handle);
        with_script_engine(c, this, |e| e.curr_attaching_bank_num = NO_ATTACHING_BANK);
        Ok(())
    })
}

/// `void ScriptEngine_OnFilterLoaded(ScriptEngine* self, void* file)` (0x27b6b0,
/// `ProcessAsyncLoadTrackTableComplete`): the filter file finished: forget the file handle, take
/// the result and count it out; with data, keep it as the filter header and its category table
/// (behind the count word) and add the data's base to the second word of every entry whose first
/// word is set.
pub fn script_engine_on_filter_loaded(c: &mut Cpu, this: u32, file: u32) -> R<()> {
    let (data, size) = lend(c, OUT_WORDS, |c, buf| -> R<(u32, u32)> {
        with_script_engine(c, this, |e| e.filter_table_async_handle = 0);
        ssx3_game_sys::ea_stream_file::call_get_result(c, file, buf, buf.wrapping_add(4))?;
        Ok((rd32(c, buf), rd32(c, buf.wrapping_add(4))))
    })?;
    pending_down(c, this);
    if size == 0 {
        return Ok(());
    }
    let table = data.wrapping_add(FILTER_HEADER);
    with_script_engine(c, this, |e| {
        e.filter_table_header = data;
        e.category_filter_table = table;
    });
    // The loaded data (guest): the count word, then the entries.
    let count = rd32(c, data) as i32;
    for i in 0..count.max(0) as u32 {
        let entry = table.wrapping_add(i << FILTER_ENTRY_SHIFT);
        if rd32(c, entry) != 0 {
            let at = entry.wrapping_add(FILTER_ENTRY_VALUE);
            let v = rd32(c, at).wrapping_add(data);
            wr32(c, at, v);
        }
    }
    Ok(())
}

// --- The free-node list. -----------------------------------------------------------------------

/// `ScriptNode* ScriptEngine_PopFreeNode(ScriptEngine* self)` (0x27bd78): pop the head of the
/// free setup-info list (`setup_info_unused`), clearing its link.
pub fn script_engine_pop_free_node(c: &mut Cpu, this: u32) -> u32 {
    let node = read_script_engine(c, this, |e| e.setup_info_unused);
    let next = rd32(c, node.wrapping_add(NODE_NEXT));
    with_script_engine(c, this, |e| e.setup_info_unused = next);
    wr32(c, node.wrapping_add(NODE_NEXT), 0);
    node
}

/// `void ScriptEngine_PushFreeNode(ScriptEngine* self, ScriptNode* node)` (0x27bd90): set the
/// node's three index words and flags to -1 and push it onto the free setup-info list.
pub fn script_engine_push_free_node(c: &mut Cpu, this: u32, node: u32) {
    let head = read_script_engine(c, this, |e| e.setup_info_unused);
    wr32(c, node.wrapping_add(NODE_FLAGS), u32::MAX);
    wr32(c, node.wrapping_add(NODE_NEXT), head);
    wr32(c, node, u32::MAX);
    wr32(c, node.wrapping_add(4), u32::MAX);
    wr32(c, node.wrapping_add(8), u32::MAX);
    with_script_engine(c, this, |e| e.setup_info_unused = node);
}

// --- Bank slot queries and the script mode. --------------------------------------------------

/// `bool ScriptEngine_IsBankSlotLoaded(ScriptEngine* self, int slot)` (0x27bf50): pump the async
/// loaders, then whether slot `slot` has an async file set.
pub fn script_engine_is_bank_slot_loaded(c: &mut Cpu, this: u32, slot: u32) -> R<u32> {
    crate::ssxscriptengine_6::call_poll_async_loads(c, this)?;
    let file = read_bank_slot(c, bank_slot_at(this, slot), |s| s.async_handle);
    Ok((file != 0) as u32)
}

/// `void ScriptEngine_ExitScriptMode(ScriptEngine* self)` (0x27bf90): unless script mode is
/// already off, turn it off (playing NIS list 2, skip delay 0), end the script music and clear
/// the script surface mode.
pub fn script_engine_exit_script_mode(c: &mut Cpu, this: u32) -> R<()> {
    let was_off = with_script_engine(c, this, |e| {
        let off = e.playing_nis_list == NIS_LIST_NONE;
        if !off {
            e.playing_nis_list = NIS_LIST_NONE;
            e.num_frames_no_skip = 0;
        }
        off
    });
    if was_off {
        return Ok(());
    }
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    ssx3_game_sound::bankmanager::call_ssx_audio_system_end_script_music(c, audio)?;
    ssx3_game_visualfx::renderstateman::call_world_painter_set_script_surface_mode(c, 0)?;
    Ok(())
}

// --- The dummy script object. ---------------------------------------------------------------

/// `ScriptDummyObj* ScriptDummyObj_ctor(ScriptDummyObj* self)` (0x27bfd0): construct the binding
/// base and the four-slot script object at `+0xc`, then install the two vtables (`+0` and
/// `+0x18`). Returns `self`. The object (the engine's `cScriptObjGS`) stays guest.
pub fn script_dummy_obj_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::bxscriptengine::call_binding_ctor(c, this)?;
    crate::bxscriptengine::call_script_obj_ctor(c, this.wrapping_add(DUMMY_OBJ), DUMMY_OBJ_SLOTS)?;
    wr32(c, this.wrapping_add(DUMMY_OBJ_VTABLE_AT), DUMMY_OBJ_VTABLE);
    wr32(c, this, DUMMY_VTABLE);
    Ok(this)
}

/// `void ScriptDummyObj_Deactivate(ScriptDummyObj* self)` (0x27c020): deactivate the script
/// object at `+0xc`; its result.
pub fn script_dummy_obj_deactivate(c: &mut Cpu, this: u32) -> R<u32> {
    crate::bxscriptengine::call_script_obj_deactivate(c, this.wrapping_add(DUMMY_OBJ))
}

/// `bool ScriptDummyObj_AcceptCommand(void* self, int cmd, int which)` (0x27c040): the dummy
/// object accepts command 6 only.
pub fn script_dummy_obj_accept_command(which: u32) -> u32 {
    (which == DUMMY_COMMAND) as u32
}

/// `void ScriptDummyObj_Apply(ScriptDummyObj* self, void* args)` (0x27c050): read the scripted
/// fields of `args` into a lent buffer (two words) through `ScriptDummyObj_ReadFields`; they
/// are not used.
pub fn script_dummy_obj_apply(c: &mut Cpu, args: u32) -> R<()> {
    lend(c, OUT_WORDS, |c, buf| -> R<()> {
        crate::ssxscriptengine_4::call_dummy_read_fields(c, args, buf)?;
        Ok(())
    })
}

// --- Field readers. ----------------------------------------------------------------------------

/// `void ScriptCam_ReadManualFields(ScriptCam* self, float* out)` (0x27c0f0): ten manual-camera
/// values, `out[i] = *track_i->value()`.
pub fn script_cam_read_manual_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    read_track_words(c, this, out, 10)
}

/// `void ScriptCam_ReadTargetFields(ScriptCam* self, float* out)` (0x27c300): ten
/// target-camera values (the same reads as the manual camera's).
pub fn script_cam_read_target_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    read_track_words(c, this, out, 10)
}

/// `void ScriptCam_ReadSubjectFields(ScriptCam* self, float* out)` (0x27c510): the first nine
/// subject values.
pub fn script_cam_read_subject_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    read_track_words(c, this, out, 9)
}

/// `void ScriptCam_ReadAlgorithmicFields(ScriptCam* self, float* out)` (0x27c6f8): the first
/// nine values of the algorithmic camera (the same reads as the subject camera's).
pub fn script_cam_read_algorithmic_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    read_track_words(c, this, out, 9)
}

/// `void ScriptView_ReadFields(ScriptView* self, int* out)` (0x27c8e0): `out[0]` is the word the
/// first track's value method points at, `out[1]` what its end method returns (both tracks are
/// `GetTrack(self, 0)`).
pub fn script_view_read_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    let track = ssx3_game_replay::replaycache::call_in_seq_channel_get_track(c, this, 0)?;
    let word = track_value(c, track)?;
    wr32(c, out, word);
    let track = ssx3_game_replay::replaycache::call_in_seq_channel_get_track(c, this, 0)?;
    let end = track_call(c, track, SLOT_END)?;
    wr32(c, out.wrapping_add(4), end);
    Ok(())
}

// --- Adapters (the override table's register interface). -----------------------------------

/// Finish a function with a result: `v0`, return to the caller's `ra` (an unwound callee ends
/// the function as it is).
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

fn a_load_bank_async(c: &mut Cpu) {
    adapt(c, e_load_bank_async)
}

fn e_load_bank_async(c: &mut Cpu, a: &Args) -> Done {
    script_engine_load_bank_async(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6))?;
    Ok(Out::VOID)
}

fn a_unload_bank(c: &mut Cpu) {
    adapt(c, e_unload_bank)
}

fn e_unload_bank(c: &mut Cpu, a: &Args) -> Done {
    script_engine_unload_bank(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cancel_bank_load(c: &mut Cpu) {
    adapt(c, e_cancel_bank_load)
}

fn e_cancel_bank_load(c: &mut Cpu, a: &Args) -> Done {
    script_engine_cancel_bank_load(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_find_free_bank_slot(c: &mut Cpu) {
    adapt(c, e_find_free_bank_slot)
}

fn e_find_free_bank_slot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_find_free_bank_slot(c, a.w(0))))
}

fn a_find_bank_slot_by_id(c: &mut Cpu) {
    adapt(c, e_find_bank_slot_by_id)
}

fn e_find_bank_slot_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_find_bank_slot_by_id(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_on_bank_loaded(c: &mut Cpu) {
    adapt(c, e_on_bank_loaded)
}

fn e_on_bank_loaded(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_bank_loaded(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_on_filter_loaded(c: &mut Cpu) {
    adapt(c, e_on_filter_loaded)
}

fn e_on_filter_loaded(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_filter_loaded(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_pop_free_node(c: &mut Cpu) {
    adapt(c, e_pop_free_node)
}

fn e_pop_free_node(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_pop_free_node(c, a.w(0))))
}

fn a_push_free_node(c: &mut Cpu) {
    script_engine_push_free_node(c, arg(c, 0), arg(c, 1));
    // The old body leaves -1 in `v0`.
    set_ret(c, u32::MAX);
    ret(c);
}

fn a_is_bank_slot_loaded(c: &mut Cpu) {
    adapt(c, e_is_bank_slot_loaded)
}

fn e_is_bank_slot_loaded(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_bank_slot_loaded(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_exit_script_mode(c: &mut Cpu) {
    adapt(c, e_exit_script_mode)
}

fn e_exit_script_mode(c: &mut Cpu, a: &Args) -> Done {
    script_engine_exit_script_mode(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_dummy_obj_ctor(c: &mut Cpu) {
    adapt(c, e_dummy_obj_ctor)
}

fn e_dummy_obj_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_dummy_obj_ctor(c, a.w(0))?))
}

fn a_dummy_obj_deactivate(c: &mut Cpu) {
    adapt(c, e_dummy_obj_deactivate)
}

fn e_dummy_obj_deactivate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_dummy_obj_deactivate(c, a.w(0))?))
}

fn a_dummy_obj_accept_command(c: &mut Cpu) {
    adapt(c, e_dummy_obj_accept_command)
}

fn e_dummy_obj_accept_command(c: &mut Cpu, a: &Args) -> Done {
    let v = script_dummy_obj_accept_command(a.w(2));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_dummy_obj_apply(c: &mut Cpu) {
    adapt(c, e_dummy_obj_apply)
}

fn e_dummy_obj_apply(c: &mut Cpu, a: &Args) -> Done {
    script_dummy_obj_apply(c, a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_read_manual_fields(c: &mut Cpu) {
    adapt(c, e_cam_read_manual_fields)
}

fn e_cam_read_manual_fields(c: &mut Cpu, a: &Args) -> Done {
    script_cam_read_manual_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_read_target_fields(c: &mut Cpu) {
    adapt(c, e_cam_read_target_fields)
}

fn e_cam_read_target_fields(c: &mut Cpu, a: &Args) -> Done {
    script_cam_read_target_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_read_subject_fields(c: &mut Cpu) {
    adapt(c, e_cam_read_subject_fields)
}

fn e_cam_read_subject_fields(c: &mut Cpu, a: &Args) -> Done {
    script_cam_read_subject_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_read_algorithmic_fields(c: &mut Cpu) {
    adapt(c, e_cam_read_algorithmic_fields)
}

fn e_cam_read_algorithmic_fields(c: &mut Cpu, a: &Args) -> Done {
    script_cam_read_algorithmic_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_view_read_fields(c: &mut Cpu) {
    adapt(c, e_view_read_fields)
}

fn e_view_read_fields(c: &mut Cpu, a: &Args) -> Done {
    script_view_read_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptEngine_OnBankLoaded called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_bank_loaded(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027b5d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_bank_loaded)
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
        let r = script_engine_on_bank_loaded(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_OnFilterLoaded called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_filter_loaded(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027b6b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_filter_loaded)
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
        let r = script_engine_on_filter_loaded(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ExitScriptMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_exit_script_mode(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027bf90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_exit_script_mode)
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
        let r = script_engine_exit_script_mode(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptView_ReadFields called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_read_fields(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c8e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_read_fields)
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
        let r = script_view_read_fields(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_UnloadBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027b410;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unload_bank)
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
        let r = script_engine_unload_bank(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_CancelBankLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cancel_bank_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027b4b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cancel_bank_load)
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
        let r = script_engine_cancel_bank_load(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_FindFreeBankSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_free_bank_slot(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027b528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_free_bank_slot)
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
        let v = script_engine_find_free_bank_slot(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_FindBankSlotById called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank_slot_by_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027b578;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank_slot_by_id)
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
        let v = script_engine_find_bank_slot_by_id(c, x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_PopFreeNode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pop_free_node(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027bd78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pop_free_node)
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
        let v = script_engine_pop_free_node(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_PushFreeNode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_push_free_node(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027bd90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_push_free_node)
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
        script_engine_push_free_node(c, x0, x1);
        // The old body leaves -1 in `v0`.
        set_ret(c, u32::MAX);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_IsBankSlotLoaded called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_bank_slot_loaded(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027bf50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_bank_slot_loaded)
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
        let r = script_engine_is_bank_slot_loaded(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptDummyObj_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dummy_obj_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027bfd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dummy_obj_ctor)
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
        let r = script_dummy_obj_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0027_b370, a_load_bank_async, "ScriptEngine_LoadBankAsync"),
    (0x0027_b410, a_unload_bank, "ScriptEngine_UnloadBank"),
    (
        0x0027_b4b8,
        a_cancel_bank_load,
        "ScriptEngine_CancelBankLoad",
    ),
    (
        0x0027_b528,
        a_find_free_bank_slot,
        "ScriptEngine_FindFreeBankSlot",
    ),
    (
        0x0027_b578,
        a_find_bank_slot_by_id,
        "ScriptEngine_FindBankSlotById",
    ),
    (0x0027_b5d8, a_on_bank_loaded, "ScriptEngine_OnBankLoaded"),
    (
        0x0027_b6b0,
        a_on_filter_loaded,
        "ScriptEngine_OnFilterLoaded",
    ),
    (0x0027_bd78, a_pop_free_node, "ScriptEngine_PopFreeNode"),
    (0x0027_bd90, a_push_free_node, "ScriptEngine_PushFreeNode"),
    (
        0x0027_bf50,
        a_is_bank_slot_loaded,
        "ScriptEngine_IsBankSlotLoaded",
    ),
    (
        0x0027_bf90,
        a_exit_script_mode,
        "ScriptEngine_ExitScriptMode",
    ),
    (0x0027_bfd0, a_dummy_obj_ctor, "ScriptDummyObj_ctor"),
    (
        0x0027_c020,
        a_dummy_obj_deactivate,
        "ScriptDummyObj_Deactivate",
    ),
    (
        0x0027_c040,
        a_dummy_obj_accept_command,
        "ScriptDummyObj_AcceptCommand",
    ),
    (0x0027_c050, a_dummy_obj_apply, "ScriptDummyObj_Apply"),
    (
        0x0027_c0f0,
        a_cam_read_manual_fields,
        "ScriptCam_ReadManualFields",
    ),
    (
        0x0027_c300,
        a_cam_read_target_fields,
        "ScriptCam_ReadTargetFields",
    ),
    (
        0x0027_c510,
        a_cam_read_subject_fields,
        "ScriptCam_ReadSubjectFields",
    ),
    (
        0x0027_c6f8,
        a_cam_read_algorithmic_fields,
        "ScriptCam_ReadAlgorithmicFields",
    ),
    (0x0027_c8e0, a_view_read_fields, "ScriptView_ReadFields"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::ScriptChannelSpline;
    use ssx3_game_base::script_engine::ScriptBankInfo;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6100;
    /// This file's gate word of the fake callees (the real bodies run when it is off; the magic
    /// is this unit's own, so the fakes of other units chained on the same slots stay out), their
    /// call counter, the virtual-call counter, the two words `AsyncFile_GetResult` writes
    /// through its pointers and the table of scripted answers (one word per entry of `FAKED`;
    /// `HASHV` means "a pointer from a hash of the call index and target").
    const GATE: u32 = DATA + 0x5400;
    const COUNTER: u32 = GATE + 4;
    const VCOUNT: u32 = GATE + 8;
    /// When set, every virtual call answers this word (the typed track's current key value).
    const VANS: u32 = GATE + 0xc;
    const OUT0: u32 = GATE + 0x30;
    const OUT1: u32 = GATE + 0x34;
    const ANS_TABLE: u32 = GATE + 0x40;
    const MAGIC: u32 = 0x5e03_b0a7;
    const HASHV: u32 = 0x5eed_5eed;

    /// The engine (every word random), two nodes, the filter data, a track and its vtable, an
    /// output buffer, the float block the virtual calls point at, the dummy object, a channel.
    const ENGINE: u32 = DATA + 0x1000;
    const NODE_A: u32 = DATA + 0x2000;
    const NODE_B: u32 = DATA + 0x2100;
    const FILTER: u32 = DATA + 0x2400;
    const TRACK: u32 = DATA + 0x2600;
    const VT: u32 = DATA + 0x2700;
    const OUT: u32 = DATA + 0x2800;
    const FLOATS: u32 = DATA + 0x2900;
    const DUMMY: u32 = DATA + 0x2a00;
    const CHAN: u32 = DATA + 0x2b00;

    /// The engine's fields the fixtures write (`setup_info_unused`, `playing_nis_list`) and a bank
    /// slot's words (attach handle, data identifier, async handle, dynamic memory).
    const E_FREE_NODES: u32 = 0x548;
    const E_ACTIVE: u32 = 0x550;
    const SLOT_DATA: u32 = 0x0;
    const SLOT_KEY: u32 = 0x4;
    const SLOT_FILE: u32 = 0x8;
    const SLOT_PLAIN: u32 = 0xc;
    /// `cScriptPlayerChannelSpline::mCurrKeyValue`: what the value method points at.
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

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// The eight argument registers as the compiled caller leaves 32-bit values (sign-extended):
    /// `first`, then random words (the registers the functions hand on untouched).
    fn args8(c: &mut Cpu, r: &mut Rng, first: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            let v = match first.get(i) {
                Some(v) => *v,
                None => r.next_u32(),
            };
            c.g[reg][0] = sx(v);
        }
    }

    /// The virtual calls (a vtable slot at `FAKE`) answer a pointer into the float block, the
    /// next word each time, or `VANS` when it is set.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == fakes::FAKE {
            let n = c.bus.read32(VCOUNT);
            c.bus.write32(VCOUNT, n + 1);
            let fixed = c.bus.read32(VANS);
            let v = if fixed != 0 {
                fixed
            } else {
                FLOATS + 4 * (n & 15)
            };
            Map::AsWith(*r, v as u64)
        } else {
            Map::Keep
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e03_b0a7 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    const FAKED: &[u32] = &[
        ASYNC_FILE_LOAD_INTO,
        ASYNC_FILE_LOAD,
        ASYNC_FILE_CANCEL,
        ASYNC_FILE_GET_RESULT,
        CLEAR_SLOT,
        DETACH_DATA,
        ATTACH_DATA,
        MEM_FREE,
        SPRINTF,
        POLL_ASYNC_LOADS,
        AUDIO_GET_INSTANCE,
        AUDIO_END_SCRIPT_MUSIC,
        SET_SCRIPT_SURFACE_MODE,
        SCRIPT_BINDING_CTOR,
        SCRIPT_OBJ_CTOR,
        SCRIPT_OBJ_DEACTIVATE,
        DUMMY_READ_FIELDS,
        CHANNEL_GET_TRACK,
    ];

    /// What a fake callee answers: the scripted word for its target, else a pointer from a hash
    /// of the call index and the target (both sides make the same calls in the same order).
    /// `AsyncFile_GetResult` also writes the two scripted words through its pointers.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let slot = FAKED
            .iter()
            .position(|a| *a == addr)
            .expect("a faked callee");
        let scripted = c.bus.read32(ANS_TABLE + 4 * slot as u32);
        let v0 = if scripted == HASHV {
            0x0080_0000 + (h as u32 & 0x3fff0)
        } else {
            scripted
        };
        if addr == ASYNC_FILE_GET_RESULT {
            let (p0, p1) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            if p0 != 0 {
                let v = c.bus.read32(OUT0);
                c.bus.write32(p0, v);
            }
            if p1 != 0 {
                let v = c.bus.read32(OUT1);
                c.bus.write32(p1, v);
            }
        }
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
            /// this machine, every answer unscripted.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                c.bus.write32(VCOUNT, 0);
                c.bus.write32(VANS, 0);
                c.bus.write32(OUT0, 0);
                c.bus.write32(OUT1, 0);
                for i in 0..FAKED.len() as u32 {
                    c.bus.write32(ANS_TABLE + 4 * i, HASHV);
                }
            }
        };
    }

    gate_fakes! {
        (fk_load_into, PV_LOAD_INTO, ASYNC_FILE_LOAD_INTO, ssx3_ee::s14::OVERRIDE_003DF748, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load, PV_LOAD, ASYNC_FILE_LOAD, ssx3_ee::s14::OVERRIDE_003DF690, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cancel, PV_CANCEL, ASYNC_FILE_CANCEL, ssx3_ee::s14::OVERRIDE_003DFAF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_result, PV_GET_RESULT, ASYNC_FILE_GET_RESULT, ssx3_ee::s14::OVERRIDE_003DF9D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_clear_slot, PV_CLEAR_SLOT, CLEAR_SLOT, ssx3_ee::s07::OVERRIDE_00277F08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_detach, PV_DETACH, DETACH_DATA, ssx3_ee::s07::OVERRIDE_00275A20, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_attach, PV_ATTACH, ATTACH_DATA, ssx3_ee::s07::OVERRIDE_00275920, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sprintf, PV_SPRINTF, SPRINTF, ssx3_ee::s15::OVERRIDE_00417828, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_poll, PV_POLL, POLL_ASYNC_LOADS, ssx3_ee::s07::OVERRIDE_00278918, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_instance, PV_AUDIO_INSTANCE, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_end_music, PV_END_MUSIC, AUDIO_END_SCRIPT_MUSIC, ssx3_ee::s07::OVERRIDE_0028E888, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_surface_mode, PV_SURFACE_MODE, SET_SCRIPT_SURFACE_MODE, ssx3_ee::s09::OVERRIDE_002EF368, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_binding_ctor, PV_BINDING_CTOR, SCRIPT_BINDING_CTOR, ssx3_ee::s07::OVERRIDE_00282F60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_ctor, PV_OBJ_CTOR, SCRIPT_OBJ_CTOR, ssx3_ee::s07::OVERRIDE_00283200, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_deactivate, PV_OBJ_DEACTIVATE, SCRIPT_OBJ_DEACTIVATE, ssx3_ee::s07::OVERRIDE_00283440, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_dummy_read, PV_DUMMY_READ, DUMMY_READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027CBB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_track, PV_GET_TRACK, CHANNEL_GET_TRACK, ssx3_ee::s07::OVERRIDE_002742C8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Script the answer of the callee at `addr`.
    fn ans(c: &mut Cpu, addr: u32, v: u32) {
        let slot = FAKED
            .iter()
            .position(|a| *a == addr)
            .expect("a faked callee");
        c.bus.write32(ANS_TABLE + 4 * slot as u32, v);
    }

    /// The two words `AsyncFile_GetResult` writes through its pointers.
    fn result_words(c: &mut Cpu, first: u32, second: u32) {
        put32(c, OUT0, first);
        put32(c, OUT1, second);
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The engine: every word random, the fakes armed with every answer unscripted.
    fn engine(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        for w in 0..0x400 {
            let v = r.next_u32();
            put32(c, ENGINE + 4 * w, v);
        }
    }

    fn slot_addr(index: u32) -> u32 {
        bank_slot_at(ENGINE, index)
    }

    /// Half the time, the engine and its ten bank slots adopted (their typed words stale in the
    /// block): after the fixture's last raw write.
    fn stale_engine(c: &mut Cpu, r: &mut Rng) {
        if r.next_u32() % 2 == 0 {
            adopt_stale::<ScriptEngine>(c, ENGINE);
            for i in 0..BANK_SLOT_COUNT {
                adopt_stale::<ScriptBankInfo>(c, slot_addr(i));
            }
        }
    }

    /// A random block of `words` words.
    fn random_block(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// A channel whose track (the same object for every index, a spline channel with random
    /// words) has a vtable with the two method slots at `FAKE` (the delta 0, 8, 0x10 or -8); the
    /// float block and the output buffer random. Half the time the virtual calls answer the
    /// track's own current key value, with the track adopted stale (read through a window).
    fn track_fixture(c: &mut Cpu, r: &mut Rng) {
        engine(c, r);
        random_block(c, r, TRACK, ScriptChannelSpline::SIZE / 4);
        put32(c, TRACK + TRACK_VTABLE, VT);
        for slot in [SLOT_VALUE, SLOT_END] {
            let delta = pick(r, &[0, 8, 0x10, 0xfff8]);
            c.bus.write16(VT + slot, delta as u16);
            put32(c, VT + slot + 4, fakes::FAKE);
        }
        ans(c, CHANNEL_GET_TRACK, TRACK);
        random_block(c, r, FLOATS, 32);
        random_block(c, r, OUT, 16);
        if r.next_u32() % 2 == 0 {
            put32(c, VANS, TRACK + SPLINE_VALUE);
            adopt_stale::<ScriptChannelSpline>(c, TRACK);
        }
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Bank 0, 1, 2, 5 or 9; a load into a buffer (`into` set) or a plain load; the async file
    /// answered zero (the slot is cleared) or a pointer (counted in flight). The branch where the
    /// file reads back zero after the count was bumped needs a callee that writes the slot
    /// meanwhile, which no fake does: not reached.
    #[test]
    fn load_bank_async_boundary() {
        run(a_load_bank_async, 0x0027_b370, &|c, r| {
            engine(c, r);
            let bank = pick(r, &[0, 1, 2, 5, 9]);
            let into = pick(r, &[0, DATA + 0x3400]);
            let (size, offset, a6) = (r.next_u32(), r.next_u32(), r.next_u32());
            let name = r.next_u32();
            let file_into = pick(r, &[0, HASHV]);
            ans(c, ASYNC_FILE_LOAD_INTO, file_into);
            let file = pick(r, &[0, HASHV]);
            ans(c, ASYNC_FILE_LOAD, file);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, bank, name, size, offset, into, a6]);
        });
    }

    /// A slot with a data handle (the data instance detached; freed when the slot is a plain load
    /// and the instance is not null) or without one and with an async file (cancelled, result
    /// fetched, counted out) or without one (just cleared); `a2`/`a3` random.
    #[test]
    fn unload_bank_boundary() {
        run(a_unload_bank, 0x0027_b410, &|c, r| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3, 9]);
            let s = slot_addr(index);
            let handle = pick(r, &[0, 0x1234_5670]);
            put32(c, s + SLOT_DATA, handle);
            let plain = pick(r, &[0, 1]);
            put32(c, s + SLOT_PLAIN, plain);
            let file = pick(r, &[0, 0x2222_0000]);
            put32(c, s + SLOT_FILE, file);
            let instance = pick(r, &[0, HASHV]);
            ans(c, DETACH_DATA, instance);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// A slot with an async file (cancelled, result fetched, counted out, cleared) or without
    /// (nothing); `a2`/`a3` random.
    #[test]
    fn cancel_bank_load_boundary() {
        run(a_cancel_bank_load, 0x0027_b4b8, &|c, r| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3, 9]);
            let file = pick(r, &[0, 0x2222_0000]);
            put32(c, slot_addr(index) + SLOT_FILE, file);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// The first free slot (neither a handle nor an async file) is 2, 3, 5, 9 or none (-1);
    /// slots 0 and 1 and those after it random.
    #[test]
    fn find_free_bank_slot_boundary() {
        store_v0!(t, a_find_free_bank_slot);
        run(t, 0x0027_b528, &|c, r| {
            engine(c, r);
            let first = pick(r, &[2, 3, 5, 9, 10]);
            for i in 0..BANK_SLOT_COUNT {
                let s = slot_addr(i);
                let (data, file) = if i < FIRST_SOUND_SLOT {
                    (pick(r, &[0, 1]), pick(r, &[0, 1]))
                } else if i < first {
                    // Busy: a file, or a handle without a file.
                    match r.next_u32() % 3 {
                        0 => (0, 1),
                        1 => (1, 0),
                        _ => (1, 1),
                    }
                } else if i == first {
                    (0, 0)
                } else {
                    (pick(r, &[0, 1]), pick(r, &[0, 1]))
                };
                put32(c, s + SLOT_DATA, data);
                put32(c, s + SLOT_FILE, file);
            }
            stale_engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The first slot from `start` (0, 2, 5, 9, 10 or 12: past the end finds nothing) that is in
    /// use and has the key (keys 1 to 3, the argument 1 to 3 or 7: no match).
    #[test]
    fn find_bank_slot_by_id_boundary() {
        store_v0!(t, a_find_bank_slot_by_id);
        run(t, 0x0027_b578, &|c, r| {
            engine(c, r);
            for i in 0..BANK_SLOT_COUNT {
                let s = slot_addr(i);
                let data = pick(r, &[0, 1]);
                put32(c, s + SLOT_DATA, data);
                let file = pick(r, &[0, 1]);
                put32(c, s + SLOT_FILE, file);
                let key = pick(r, &[1, 2, 3]);
                put32(c, s + SLOT_KEY, key);
            }
            let key = pick(r, &[1, 2, 3, 7]);
            let start = pick(r, &[0, 2, 5, 9, 10, 12]);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, key, start]);
        });
    }

    /// The slots' files are 0 or one of three files; the loaded file is one of them or none of
    /// them (no match: nothing happens). The result words: a data pointer and a size of 0 (the
    /// slot is cleared) or 0x40 (named, attached).
    #[test]
    fn on_bank_loaded_boundary() {
        run(a_on_bank_loaded, 0x0027_b5d8, &|c, r| {
            engine(c, r);
            for i in 0..BANK_SLOT_COUNT {
                let f = pick(r, &[0, 0x7000_0001, 0x7000_0002, 0x7000_0003]);
                put32(c, slot_addr(i) + SLOT_FILE, f);
            }
            let bank = 0x7000_0001 + pick(r, &[0, 1, 2, 0xfe]);
            let size = pick(r, &[0, 0x40]);
            result_words(c, DATA + 0x3400, size);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, bank]);
        });
    }

    /// The result words: the filter data (a count of -1, 0, 1, 3 or 4; four entries whose first
    /// word is 0 or set) and a size of 0 (nothing) or 8; `a2`/`a3` random.
    #[test]
    fn on_filter_loaded_boundary() {
        run(a_on_filter_loaded, 0x0027_b6b0, &|c, r| {
            engine(c, r);
            let count = pick(r, &[0xffff_ffff, 0, 1, 3, 4]);
            put32(c, FILTER, count);
            for e in 0..4 {
                let first = pick(r, &[0, 0x1111_1110, 0x2222_2220]);
                put32(c, FILTER + 4 + 8 * e, first);
                let second = r.next_u32();
                put32(c, FILTER + 8 + 8 * e, second);
            }
            let size = pick(r, &[0, 8]);
            result_words(c, FILTER, size);
            let file = r.next_u32();
            stale_engine(c, r);
            args8(c, r, &[ENGINE, file]);
        });
    }

    /// A head node with a random link (never null: the old body would read word 0x10).
    #[test]
    fn pop_free_node_boundary() {
        store_v0!(t, a_pop_free_node);
        run(t, 0x0027_bd78, &|c, r| {
            engine(c, r);
            put32(c, ENGINE + E_FREE_NODES, NODE_A);
            random_block(c, r, NODE_A, 8);
            stale_engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A random head; a node with random words (all set to -1 and linked).
    #[test]
    fn push_free_node_boundary() {
        store_v0!(t, a_push_free_node);
        run(t, 0x0027_bd90, &|c, r| {
            engine(c, r);
            random_block(c, r, NODE_B, 8);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, NODE_B]);
        });
    }

    /// Slot 0, 1, 5 or 9 with an async file (0, 1 or a negative word); the poll's answer random.
    #[test]
    fn is_bank_slot_loaded_boundary() {
        store_v0!(t, a_is_bank_slot_loaded);
        run(t, 0x0027_bf50, &|c, r| {
            engine(c, r);
            let slot = pick(r, &[0, 1, 5, 9]);
            let file = pick(r, &[0, 1, 0x8000_0000]);
            put32(c, slot_addr(slot) + SLOT_FILE, file);
            stale_engine(c, r);
            args8(c, r, &[ENGINE, slot]);
        });
    }

    /// The active list 0, 1, 3 (the mode is turned off, the music ended, the surface mode
    /// cleared) or 2 (already off: nothing); `a1..a3` random.
    #[test]
    fn exit_script_mode_boundary() {
        run(a_exit_script_mode, 0x0027_bf90, &|c, r| {
            engine(c, r);
            let active = pick(r, &[0, 1, 2, 2, 3]);
            put32(c, ENGINE + E_ACTIVE, active);
            let instance = pick(r, &[0, HASHV]);
            ans(c, AUDIO_GET_INSTANCE, instance);
            stale_engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A random object (the vtables overwrite words 0 and 6); `a1..a3` random.
    #[test]
    fn dummy_obj_ctor_boundary() {
        store_v0!(t, a_dummy_obj_ctor);
        run(t, 0x0027_bfd0, &|c, r| {
            engine(c, r);
            random_block(c, r, DUMMY, 32);
            args8(c, r, &[DUMMY]);
        });
    }

    /// The deactivate's answer comes back; `a1..a3` random.
    #[test]
    fn dummy_obj_deactivate_boundary() {
        store_v0!(t, a_dummy_obj_deactivate);
        run(t, 0x0027_c020, &|c, r| {
            engine(c, r);
            args8(c, r, &[DUMMY]);
        });
    }

    /// The command 6 is accepted; 0, 5, 7, -6 and a random word are not.
    #[test]
    fn dummy_obj_accept_command_boundary() {
        store_v0!(t, a_dummy_obj_accept_command);
        run(t, 0x0027_c040, &|c, r| {
            engine(c, r);
            let random = r.next_u32();
            let which = pick(r, &[6, 6, 0, 5, 7, 0xffff_fffa, random]);
            args8(c, r, &[DUMMY, 0, which]);
        });
    }

    /// The fields reader runs with a stack buffer for its two words; the arguments (`args`,
    /// `a2`, `a3`) random.
    #[test]
    fn dummy_obj_apply_boundary() {
        run(a_dummy_obj_apply, 0x0027_c050, &|c, r| {
            engine(c, r);
            let args = r.next_u32();
            args8(c, r, &[DUMMY, args]);
        });
    }

    /// Ten tracks; the track's vtable deltas 0, 8, 0x10, -8; the values read through the
    /// virtual calls' answers (the float block) land in the ten output words.
    #[test]
    fn cam_read_manual_fields_boundary() {
        run(a_cam_read_manual_fields, 0x0027_c0f0, &|c, r| {
            track_fixture(c, r);
            args8(c, r, &[CHAN, OUT]);
        });
    }

    /// As the manual camera's: ten values.
    #[test]
    fn cam_read_target_fields_boundary() {
        run(a_cam_read_target_fields, 0x0027_c300, &|c, r| {
            track_fixture(c, r);
            args8(c, r, &[CHAN, OUT]);
        });
    }

    /// Nine values (the tenth output word keeps its old content).
    #[test]
    fn cam_read_subject_fields_boundary() {
        run(a_cam_read_subject_fields, 0x0027_c510, &|c, r| {
            track_fixture(c, r);
            args8(c, r, &[CHAN, OUT]);
        });
    }

    /// As the subject camera's: nine values.
    #[test]
    fn cam_read_algorithmic_fields_boundary() {
        run(a_cam_read_algorithmic_fields, 0x0027_c6f8, &|c, r| {
            track_fixture(c, r);
            args8(c, r, &[CHAN, OUT]);
        });
    }

    /// Two reads: the word the first virtual call's answer points at, and the second answer
    /// itself.
    #[test]
    fn view_read_fields_boundary() {
        run(a_view_read_fields, 0x0027_c8e0, &|c, r| {
            track_fixture(c, r);
            args8(c, r, &[CHAN, OUT]);
        });
    }
}

//! `bankmonitor_8` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-8`): the PATH
//! platform track open/close pair, the speech instance's next-speech starter and the speech
//! system constructor.
//!
//! The PATH player/bank records, the speech system and the voice object stay in guest RAM at
//! their addresses and layouts, accessed through the named offsets below. Calls to every other
//! function stay `gcall`s by address so the call logs match the old bodies' (same-unit calls
//! included).
//!
//! `SpeechSystem_ctor` builds the two vtable copies on the stack when `in_charge == 0` from the
//! `.rodata` tables (`0x4838a0`, `0x4838c0`) in a scratch frame of the old size (`0xc0`) and
//! stores those frame pointers into the objects, so the pointer words equal the old frame
//! addresses.
//!
//! `SpeechInstance_LoadEvents` (0x002afd40) keeps its `|`-split name prefix and the path scratch as
//! Rust values: the formatted names come from the owned printf core
//! (`ssx3_game_sys::printf::sprintf_bytes`), the bank entries from the owned
//! `big_find_entry_value` (no `BIG_locateentryz` out-record); only the formatted name goes back to
//! the caller's buffer (the callee's `name` argument is its own output), and the bank path/name
//! strings are lent to `SpeechInstance_AddBank` in a scratch buffer (an ABI view for one call).
//! `SpeechInstance_LoadSpeechInf` (0x002b0088) holds the ini reader as the owned
//! `IniParser` value (`soundsys_7`; `open` in `ssxaudio_2`, `close` in `bankmonitor`), reads the
//! keys and values as Rust strings, calls `SpeechInstance_LoadEvents` directly, and lends its
//! stream-file, bank path and bank name strings to the register-level callees in one scratch frame.
//! Undefined old reads: the old body hands `SpeechInstance_AddBank` the stack word `sp+0x9d0` it
//! never wrote (the C++ `name`); the typed body passes the value the `BANK` key read. The old
//! body also passed stale stack (`sp+0x910`) to `StreamArray_SetStreamFile` when its `GetString`
//! failed; the typed one passes the last successfully read value (empty before the first). A
//! `LoadEvents` bank path shorter than four characters would make the old body write below its
//! `path` buffer; the typed one truncates to empty. The tests keep off these paths.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the ctor's vtable scratch frame), event back-edge delivery (native code charges
//! no cycles, so the loop checks remain in the structured loops but are not triggered by the
//! 60 Hz boundary fixtures), and the stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::guest::Addr;
use crate::soundsys_7::IniParser;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::ealib::big_find_entry_value;
use ssx3_game_sys::printf::{sprintf_bytes, Arg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATH_PLAT_FIND_FREE_TRACK_SLOT: u32 = 0x002a_e1b8;
const PATH_PLAT_TRACK_INIT: u32 = 0x002a_e138;
const PATH_PLAT_FIND_BANK_SLOT: u32 = 0x002a_e230;
const PATH_PLAT_CLEAR_BANK: u32 = 0x002a_e1f0;
const PATH_PLAT_FORGET_PLAYER: u32 = 0x002a_e188;
const SND_PLAY_SET_DEF: u32 = 0x003b_a020;
const SNDSTRM_CREATE: u32 = 0x003b_7818;
const SNDSTRM_DESTROY: u32 = 0x003b_7838;
const LIBC_SPRINTF: u32 = 0x0041_7828;
const SPCH_START_NEXT_REQUEST: u32 = 0x003d_7ec8;
const C_SOUNDSYS_CTOR: u32 = 0x002a_de88;
const C_BANKMANAGER_CTOR: u32 = 0x0028_b9b8;
const C_STREAMSYS_CTOR: u32 = 0x002a_a490;
const C_SPEECHSYS_CLEAR_REQUESTS: u32 = 0x002b_1428;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const BIG_OPEN: u32 = 0x003e_1908;
const BIG_FIND_HANDLE: u32 = 0x003e_2df0;
const BIG_FREE: u32 = 0x0025_23a8;
const BIG_SET_FLAGS: u32 = 0x003d_66c0;
const BIG_COUNT: u32 = 0x003e_2ee0;
const SPEECH_INSTANCE_ADD_BANK: u32 = 0x002b_0348;
const STREAM_ARRAY_SET_STREAM_FILE: u32 = 0x002a_ab98;

// --- Guest data and offsets. -------------------------------------------------------------------

/// PATH platform globals: 24 slot pointers at `0x4d3e98`, the 24 bank records (0x28 bytes each)
/// at `0x4d3ef8`, and the free-hook pointer at `gp+0x6a4`.
const PATH_PLAT_PLAYERS: u32 = 0x004d_3e98;
const PATH_PLAT_BANKS: u32 = 0x004d_3ef8;
const PATH_BANK_SIZE: u32 = 0x28;
const PATH_BANK_MEMORY: u32 = 0x14;
const GP_FREE_HOOK: u32 = 0x6a4;

/// A PATH player record: stream handle (`+0`), current/dry/fx levels (`+0x10`/`+0x14`), name
/// (`+0x1c`), play options (`+0x30`, fx-level-0 byte `+0x35`), request count byte (`+0x66`),
/// bank-player byte (`+0x64`), request table (`+0x6c`).
const PLAT_HANDLE: u32 = 0x0;
const PLAT_FX_LEVEL: u32 = 0x10;
const PLAT_DRY_LEVEL: u32 = 0x14;
const PLAT_NAME: u32 = 0x1c;
const PLAT_OPTS: u32 = 0x30;
const PLAT_OPTS_FX0: u32 = 0x35;
const PLAT_IS_BANK_PLAYER: u32 = 0x64;
const PLAT_REQUEST_COUNT: u32 = 0x66;
const PLAT_REQUESTS: u32 = 0x6c;
const PLAT_PLAYER_SIZE: u32 = 0x70;
const PLAT_NAME_FORMAT: u32 = 0x004a_37a8;

/// `SpeechInstance`: stream slot (`+4`), speech system (`+0x4` of system), the ready flag
/// (`+0x900`) and the speech system global at `gp+0x6c4`.
const SPEECH_INSTANCE_READY: u32 = 0x900;
const GP_SPEECH_SYSTEM: u32 = 0x6c4;
/// `gp+0x6c0`: the speech ini's file name.
const GP_SPEECH_INI_PATH: u32 = 0x6c0;

/// `SpeechInstance` fields `LoadEvents` and `LoadSpeechInf` use: the stream slot (`+4`), the
/// base path (`+0x6c`), the per-index voice handle/active words (`+0xcc`/`+0xd0`, 8 bytes apart),
/// the event-file index (`+0xec`) and the per-index table handles (`+0x8d4`, `+4` for the
/// language head).
const SPEECH_INSTANCE_STREAM: u32 = 0x4;
const SPEECH_INSTANCE_BASE_PATH: u32 = 0x6c;
const SPEECH_INSTANCE_VOICE_HANDLE: u32 = 0xcc;
const SPEECH_INSTANCE_VOICE_ACTIVE: u32 = 0xd0;
const SPEECH_INSTANCE_INDEX: u32 = 0xec;
const SPEECH_INSTANCE_TABLES: u32 = 0x8d4;

/// `.rodata` text: the base-path format (`D_004832C0`), the headers/langhead file name formats,
/// the bank path format and the ini keys.
const FORMAT_BASE_PATH: u32 = 0x0048_32c0;
const FORMAT_HEADERS: u32 = 0x0048_32d8;
const FORMAT_LANGHEAD: u32 = 0x0048_32e8;
const FORMAT_BANK_PATH: u32 = 0x004a_36e0;
const KEY_STREAM_FILE: u32 = 0x004a_37c8;
const KEY_BASE_PATH: u32 = 0x0048_28c0;
const KEY_BANK: u32 = 0x004a_37d0;

/// `SpeechSystem` fields and vtable tables written by the constructor.
const SPEECH_INSTANCES: u32 = 0x4;
const SPEECH_CALLBACK_INSTANCE: u32 = 0x10;
const SPEECH_VTABLE: u32 = 0x1bc;
const SPEECH_BANK_MEM: u32 = 0x8;
const SPEECH_CALLBACK: u32 = 0xc;
const SPEECH_BIG_NAMES: u32 = 0x158;
const SPEECH_SOUNDSYS_BASE: u32 = 0x1c0;
const SPEECH_BANKMANAGER_BASE: u32 = 0x1c8;
const SPEECH_STREAMSYS_BASE: u32 = 0xc98;
const SPEECH_SOUNDSYS_PTR: u32 = 0x3a0;
const SOUNDSYS_VTABLE_SLOT: u32 = 0x4;
const BANKMANAGER_MONITOR_VTABLE: u32 = 0xab0;
const BANKMANAGER_VTABLE: u32 = 0x1d4;
const SOUNDSYS_SOUNDSYS_PTR: u32 = 0x1d8;

const VT_SPEECH_SOUNDSYS: u32 = 0x0048_38a0;
const VT_SPEECH_BANKMANAGER: u32 = 0x0048_38c0;
const VT_SPEECH_BANKMONITOR: u32 = 0x0048_3b48;
const VT_SPEECH_SYSTEM: u32 = 0x0048_3870;
const SPEECH_INSTANCE_NAME: u32 = 0x0048_3308;
const SPEECH_BIG_NAME_0: u32 = 0x0048_3318;
const SPEECH_BIG_NAME_1: u32 = 0x0048_3330;
const SPEECH_BIG_NAME_2: u32 = 0x0048_3348;
const SPEECH_BIG_NAME_3: u32 = 0x0048_3360;
const SPEECH_BIG_NAME_4: u32 = 0x0048_3378;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` when `f` completes.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Copy `count` quadwords from `src` to `dst` (rodata vtable tables into the scratch frame).
fn copy_qwords(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let q = c.ld(src.wrapping_add(8 * i));
        c.sd(dst.wrapping_add(8 * i), q);
    }
}

/// Copy one `.rodata` big-file name (17 or 18 bytes) to `dst` with the old unaligned qword pair
/// plus byte/halfword tail.
fn copy_big_name(c: &mut Cpu, dst: u32, src: u32, len: u32) {
    let q0 = Addr(src).read_u64_unaligned(c);
    let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    if len == 18 {
        let tail = c.lhu(src.wrapping_add(16));
        c.sh(dst.wrapping_add(16), tail);
    } else {
        let tail = c.lbu(src.wrapping_add(16));
        c.sb(dst.wrapping_add(16), tail);
    }
}

// --- PATH platform tracks. ---------------------------------------------------------------------

/// `int PATH_PlatAddTrack(char* name, SNDPLAYOPTS* desc, int count, int maxChunks, char* mem,
/// int size)` (0x2ae4c0): claim a free player slot, place the player and its request table in
/// `mem`, initialise the header, fill the request handles with -1, copy or default the play
/// options, format the name, create the stream (or mark a bank player), then finish the header;
/// returns the slot, -13 when none is free, or SNDSTRM_create's negative handle.
pub fn path_plat_add_track(
    c: &mut Cpu,
    name: u32,
    desc: u32,
    count: u64,
    max_chunks: u64,
    mem: u32,
    size: u32,
) -> R<u32> {
    gcall(
        c,
        PATH_PLAT_FIND_FREE_TRACK_SLOT,
        [name, desc, count as u32, max_chunks as u32, mem, size],
    )?;
    let slot = c.g[V0][0];
    if (slot as i64) < 0 {
        return Ok(0xffff_fff3);
    }
    let slot_at = PATH_PLAT_PLAYERS.wrapping_add((slot as u32).wrapping_shl(2));
    wr32(c, slot_at, mem);
    let mut mem_cur = mem.wrapping_add(PLAT_PLAYER_SIZE);
    gcall(
        c,
        PATH_PLAT_TRACK_INIT,
        [mem, desc, count as u32, max_chunks as u32, mem, size],
    )?;
    let player = rd32(c, slot_at);
    let count_lo = count as u32;
    let req_bytes = count_lo.wrapping_mul(0x0c);
    wr32(c, player.wrapping_add(PLAT_REQUESTS), mem_cur);
    mem_cur = mem_cur.wrapping_add(req_bytes);
    let off = mem_cur.wrapping_sub(player);
    let off64 = sx(off);
    let a1 = mem_cur.wrapping_add(0x10);
    let v0 = if (-1i64) < (off64 as i64) {
        off64
    } else {
        sx(off.wrapping_add(0x0f))
    };
    let aligned = ((((v0 as u32) as i32) >> 4) as u32) << 4;
    let rem = off.wrapping_sub(aligned);
    let mem_new = a1.wrapping_sub(rem);
    let new_off = mem_new.wrapping_sub(player);
    let size_rem = size.wrapping_sub(new_off);
    mem_cur = mem_new;
    if (count as i64) > 0 {
        let mut left = count;
        let mut offset: u32 = 0;
        loop {
            let requests = rd32(c, player.wrapping_add(PLAT_REQUESTS));
            left = sx((left as u32).wrapping_sub(1));
            let at = offset.wrapping_add(requests);
            wr32(c, at.wrapping_add(4), 0xffff_ffff);
            let more = left != 0;
            offset = offset.wrapping_add(0x0c);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_e588);
            }
        }
    }
    if desc != 0 {
        let q0 = Addr(desc).read_u64_unaligned(c);
        let q1 = Addr(desc.wrapping_add(8)).read_u64_unaligned(c);
        let q2 = Addr(desc.wrapping_add(16)).read_u64_unaligned(c);
        Addr(player.wrapping_add(PLAT_OPTS)).write_u64_unaligned(c, q0);
        Addr(player.wrapping_add(PLAT_OPTS + 8)).write_u64_unaligned(c, q1);
        Addr(player.wrapping_add(PLAT_OPTS + 16)).write_u64_unaligned(c, q2);
    } else {
        let a1_lane = if (count as i64) > 0 { u32::MAX } else { a1 };
        gcall(
            c,
            SND_PLAY_SET_DEF,
            [
                player.wrapping_add(PLAT_OPTS),
                a1_lane,
                count as u32,
                max_chunks as u32,
                mem,
                size,
            ],
        )?;
    }
    c.sb(player.wrapping_add(PLAT_OPTS_FX0), 0);
    gcall(
        c,
        LIBC_SPRINTF,
        [player.wrapping_add(PLAT_NAME), PLAT_NAME_FORMAT, 0x0b, name],
    )?;
    if (max_chunks as i64) <= 0 {
        c.sb(player.wrapping_add(PLAT_IS_BANK_PLAYER), 1);
    } else {
        let handle = gcall(
            c,
            SNDSTRM_CREATE,
            [
                player.wrapping_add(PLAT_OPTS),
                count as u32,
                max_chunks as u32,
                mem_cur,
                size_rem,
            ],
        )?;
        wr32(c, player.wrapping_add(PLAT_HANDLE), handle);
    }
    let handle = c.lw(player);
    if (handle as i64) < 0 && c.lb(player.wrapping_add(PLAT_IS_BANK_PLAYER)) == 0 {
        return Ok(handle as u32);
    }
    c.sb(player.wrapping_add(PLAT_REQUEST_COUNT), count);
    wr32(c, player.wrapping_add(PLAT_DRY_LEVEL), 0x7f);
    wr32(c, player.wrapping_add(PLAT_FX_LEVEL), 0);
    Ok(slot as u32)
}

/// `void PATH_PlatStopTrack(int idx)` (0x2ae690): close a platform player slot. A bank player
/// walks its bank records (`PATH_PlatFindBankSlot(idx, -1)`), calls the free hook on each
/// record's memory and clears the record; a stream player destroys its stream. Then forgets the
/// player (`PATH_PlatForgetPlayer`).
pub fn path_plat_stop_track(c: &mut Cpu, idx: u32) -> R<()> {
    let slot_at = PATH_PLAT_PLAYERS.wrapping_add(idx.wrapping_shl(2));
    let player = rd32(c, slot_at);
    if c.lb(player.wrapping_add(PLAT_IS_BANK_PLAYER)) != 0 {
        gcall(c, PATH_PLAT_FIND_BANK_SLOT, [idx, 0xffff_ffff])?;
        let first = c.g[V0][0];
        if (first as i64) >= 0 {
            let mut off = (first as u32).wrapping_mul(PATH_BANK_SIZE);
            loop {
                let record = PATH_PLAT_BANKS.wrapping_add(off);
                let hook_at = gp(c, GP_FREE_HOOK);
                let hook_full = c.lw(hook_at);
                if hook_full != 0 {
                    let memory_full = c.lw(record.wrapping_add(PATH_BANK_MEMORY));
                    if memory_full != 0 {
                        gcall(c, hook_full as u32, [memory_full as u32, 0xffff_ffff])?;
                    }
                }
                gcall(c, PATH_PLAT_CLEAR_BANK, [record, 0xffff_ffff])?;
                gcall(c, PATH_PLAT_FIND_BANK_SLOT, [idx, 0xffff_ffff])?;
                let next = c.g[V0][0];
                if (next as i64) < 0 {
                    break;
                }
                off = (next as u32).wrapping_mul(PATH_BANK_SIZE);
                if event_due(c) {
                    deliver_event_here(c, 0x002a_e6f0);
                }
            }
        }
        gcall(c, PATH_PLAT_FORGET_PLAYER, [player, 0xffff_ffff])?;
    } else {
        let handle = c.lw(player);
        gcall(c, SNDSTRM_DESTROY, [handle as u32])?;
        gcall(c, PATH_PLAT_FORGET_PLAYER, [player])?;
    }
    Ok(())
}

// --- Speech. -----------------------------------------------------------------------------------

/// `int SpeechInstance_CancelPending(SpeechInstance* self, int channel)` (0x2afd10): start the
/// next speech request (`SPCH_startNextRequest(channel)`) and clear the instance's ready flag at
/// `+0x900` when it returns nonzero; returns the callee's whole `v0`.
pub fn speech_instance_cancel_pending(c: &mut Cpu, this: u32, channel: u32) -> R<u64> {
    gcall(c, SPCH_START_NEXT_REQUEST, [channel, channel])?;
    let result = c.g[V0][0];
    if result != 0 {
        wr32(c, this.wrapping_add(SPEECH_INSTANCE_READY), 0);
    }
    Ok(result)
}

/// `SpeechSystem* SpeechSystem_ctor(SpeechSystem* self, int in_charge, int maxBanks, int
/// maxStreams, int heap)` (0x2b07f8): build the virtual bases when in charge, install the speech
/// system's vtables (with the adjusted stack copies when not in charge), clear the callback
/// fields, register the instance, allocate and clear the two speech-instance slots, clear the
/// request table and copy the five big-file names; returns `self`.
pub fn speech_system_ctor(
    c: &mut Cpu,
    this: u32,
    in_charge: u64,
    max_banks: u32,
    max_streams: u32,
    heap: u32,
) -> R<u32> {
    with_stack(c, 0xc0, |c, local| {
        if in_charge != 0 {
            let vsound = this.wrapping_add(SPEECH_SOUNDSYS_BASE);
            let vstream = this.wrapping_add(SPEECH_STREAMSYS_BASE);
            let vbank = this.wrapping_add(SPEECH_BANKMANAGER_BASE);
            wr32(c, this.wrapping_add(SPEECH_STREAMSYS_BASE), vbank);
            wr32(c, this, vstream);
            wr32(c, this.wrapping_add(SPEECH_SOUNDSYS_PTR), vsound);
            gcall(c, C_SOUNDSYS_CTOR, [vsound, heap, vstream, max_streams])?;
            let bank = rd32(c, this.wrapping_add(SPEECH_STREAMSYS_BASE));
            gcall(c, C_BANKMANAGER_CTOR, [bank, 0, max_banks, heap])?;
            let stream = rd32(c, this);
            gcall(
                c,
                C_STREAMSYS_CTOR,
                [stream, 0, max_banks, max_streams, heap],
            )?;
        }
        let stream = rd32(c, this);
        let bank = rd32(c, stream);
        let sound = rd32(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
        wr32(
            c,
            sound.wrapping_add(SOUNDSYS_VTABLE_SLOT),
            VT_SPEECH_SOUNDSYS,
        );
        let stream = rd32(c, this);
        let bank = rd32(c, stream);
        wr32(
            c,
            bank.wrapping_add(BANKMANAGER_MONITOR_VTABLE),
            VT_SPEECH_BANKMONITOR,
        );
        let stream = rd32(c, this);
        let bank = rd32(c, stream);
        wr32(
            c,
            bank.wrapping_add(BANKMANAGER_VTABLE),
            VT_SPEECH_BANKMANAGER,
        );
        if in_charge == 0 {
            copy_qwords(c, VT_SPEECH_SOUNDSYS, local, 4);
            copy_qwords(c, VT_SPEECH_BANKMANAGER, local.wrapping_add(0x20), 7);
            let orig_sound = c.lhu(VT_SPEECH_SOUNDSYS.wrapping_add(8)) as u32;
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            let sound = rd32(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
            wr32(c, sound.wrapping_add(SOUNDSYS_VTABLE_SLOT), local);
            let delta = this.wrapping_sub(sound.wrapping_sub(SPEECH_SOUNDSYS_BASE));
            c.sh(local.wrapping_add(8), orig_sound.wrapping_add(delta) as u64);
            let orig_bank = c.lhu(VT_SPEECH_BANKMANAGER.wrapping_add(8)) as u32;
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            wr32(
                c,
                bank.wrapping_add(BANKMANAGER_VTABLE),
                local.wrapping_add(0x20),
            );
            let delta = this.wrapping_sub(bank.wrapping_sub(SPEECH_BANKMANAGER_BASE));
            c.sh(
                local.wrapping_add(0x28),
                orig_bank.wrapping_add(delta) as u64,
            );
        }
        wr32(c, this.wrapping_add(SPEECH_CALLBACK_INSTANCE), 0xffff_ffff);
        wr32(c, this.wrapping_add(SPEECH_VTABLE), VT_SPEECH_SYSTEM);
        wr32(c, this.wrapping_add(SPEECH_BANK_MEM), 0);
        wr32(c, this.wrapping_add(SPEECH_CALLBACK), 0);
        let at = gp(c, GP_SPEECH_SYSTEM);
        wr32(c, at, this);
        let array = gcall(c, OPERATOR_NEW, [8, SPEECH_INSTANCE_NAME, 0, 0])?;
        wr32(c, this.wrapping_add(SPEECH_INSTANCES), array);
        let mut i: u32 = 0;
        loop {
            let array = rd32(c, this.wrapping_add(SPEECH_INSTANCES));
            let at = i.wrapping_shl(2).wrapping_add(array);
            i = sx(i.wrapping_add(1)) as u32;
            let more = (i as i64) < 2;
            wr32(c, at, 0);
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x002b_09b0);
                }
            } else {
                break;
            }
        }
        gcall(c, C_SPEECHSYS_CLEAR_REQUESTS, [this, 2])?;
        copy_big_name(
            c,
            this.wrapping_add(SPEECH_BIG_NAMES),
            SPEECH_BIG_NAME_0,
            17,
        );
        copy_big_name(
            c,
            this.wrapping_add(SPEECH_BIG_NAMES + 0x14),
            SPEECH_BIG_NAME_1,
            18,
        );
        copy_big_name(
            c,
            this.wrapping_add(SPEECH_BIG_NAMES + 0x28),
            SPEECH_BIG_NAME_2,
            17,
        );
        copy_big_name(
            c,
            this.wrapping_add(SPEECH_BIG_NAMES + 0x3c),
            SPEECH_BIG_NAME_3,
            17,
        );
        copy_big_name(
            c,
            this.wrapping_add(SPEECH_BIG_NAMES + 0x50),
            SPEECH_BIG_NAME_4,
            18,
        );
        Ok(this)
    })
}

// --- Speech event tables and the speech ini. ---------------------------------------------------

/// The NUL-terminated guest string at `at`.
fn guest_cstr(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = at;
    loop {
        let b = c.lbu(p) as u8;
        if b == 0 || out.len() >= 0x1_0000 {
            return out;
        }
        out.push(b);
        p = p.wrapping_add(1);
    }
}

/// Store `bytes` and a NUL at `at`.
fn put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        c.sb(at.wrapping_add(i as u32), *b as u64);
    }
    c.sb(at.wrapping_add(bytes.len() as u32), 0);
}

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`).
fn gcall_full(c: &mut Cpu, f: u32, a: &[u64]) -> R<u32> {
    for i in 0..4 {
        c.g[A0 + i][0] = a.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// Dispatcher-shaped loop back edge: deliver a due event at `head`, unwinding when asked.
fn back_edge(c: &mut Cpu, head: u32) -> R<()> {
    if back_edge_unwinds(c, head) {
        Err(Unwound)
    } else {
        Ok(())
    }
}

fn instance_index(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(SPEECH_INSTANCE_INDEX))
}

/// The voice words (`+0xcc` handle, `+0xd0` active) of instance index `idx`.
fn voice_word(this: u32, idx: u32, field: u32) -> u32 {
    this.wrapping_add(field).wrapping_add(idx.wrapping_shl(3))
}

/// `int SpeechInstance_LoadEvents(SpeechInstance* self, int mode, char* name, int tableFlags)`
/// (0x2afd40): open the big file `name` as this index's table (`self+0x8d4`, `+4` for mode 0),
/// then register its bank entries. For `mode != 0` the name is formatted from the base path (it
/// is written back to `name`, the callee's own buffer), a `|`-separated prefix becomes the bank
/// path prefix and the rest names the voice; mode 0 uses the prefix `|`. A table that cannot be
/// opened falls back to the default base-path file kept as the voice itself. Every entry whose
/// data is not already the voice handle is added with `SpeechInstance_AddBank` (path without its
/// extension, file name after the last `\`). Returns 1, or 0 when a table or voice could not be
/// loaded.
pub fn speech_instance_load_events(
    c: &mut Cpu,
    this: u32,
    mode: u64,
    name: u32,
    table_flags: u64,
) -> R<u32> {
    // `S3`: 4 for mode 0 (the language head slot), else 0.
    let sel = if mode == 0 { 4 } else { 0 };
    let table_at = |idx: u32| {
        this.wrapping_add(SPEECH_INSTANCE_TABLES)
            .wrapping_add(sel)
            .wrapping_add(idx.wrapping_shl(3))
    };
    let base_path = this.wrapping_add(SPEECH_INSTANCE_BASE_PATH);

    let opened = gcall(c, BIG_OPEN, [name, 0])?;
    let idx = instance_index(c, this);
    wr32(c, table_at(idx), opened);
    let idx = instance_index(c, this);
    if rd32(c, table_at(idx)) == 0 {
        // No table: the default file named by the base path is the voice itself.
        let format = guest_cstr(c, FORMAT_BASE_PATH);
        let text = sprintf_bytes(c, &format, &[Arg::GuestStr(base_path)]);
        put_cstr(c, name, &text);
        let voice = gcall(c, BIG_OPEN, [name, 0])?;
        let idx = instance_index(c, this);
        wr32(
            c,
            voice_word(this, idx, SPEECH_INSTANCE_VOICE_HANDLE),
            voice,
        );
        let idx = instance_index(c, this);
        if rd32(c, voice_word(this, idx, SPEECH_INSTANCE_VOICE_HANDLE)) == 0 {
            return Ok(0);
        }
        wr32(c, voice_word(this, idx, SPEECH_INSTANCE_VOICE_ACTIVE), 1);
        let idx = instance_index(c, this);
        let voice = rd32(c, voice_word(this, idx, SPEECH_INSTANCE_VOICE_HANDLE));
        gcall_full(c, BIG_SET_FLAGS, &[sx(voice), table_flags])?;
        return Ok(1);
    }

    // The bank path prefix (up to and including the `|`).
    let prefix: Vec<u8>;
    if mode != 0 {
        let format = guest_cstr(c, FORMAT_BASE_PATH);
        let text = sprintf_bytes(c, &format, &[Arg::GuestStr(base_path)]);
        put_cstr(c, name, &text);
        let len = text.iter().position(|b| *b == 0).unwrap_or(text.len());
        // The voice name is what follows the first `|` (the whole text without one).
        let bar = text[..len].iter().position(|b| *b == b'|');
        let (voice_name, split) = match bar {
            Some(i) => (name.wrapping_add(i as u32 + 1), text[..=i].to_vec()),
            None => (name, Vec::new()),
        };
        prefix = split;
        let idx = instance_index(c, this);
        let table = rd32(c, table_at(idx));
        let voice = gcall(c, BIG_FIND_HANDLE, [table, voice_name])?;
        let idx = instance_index(c, this);
        wr32(
            c,
            voice_word(this, idx, SPEECH_INSTANCE_VOICE_HANDLE),
            voice,
        );
        let idx = instance_index(c, this);
        wr32(c, voice_word(this, idx, SPEECH_INSTANCE_VOICE_ACTIVE), 0);
        let idx = instance_index(c, this);
        let voice = rd32(c, voice_word(this, idx, SPEECH_INSTANCE_VOICE_HANDLE));
        if voice == 0 {
            let table = rd32(c, table_at(idx));
            gcall(c, BIG_FREE, [table])?;
            let idx = instance_index(c, this);
            wr32(c, table_at(idx), 0);
            return Ok(0);
        }
        gcall_full(c, BIG_SET_FLAGS, &[sx(voice), table_flags])?;
    } else {
        prefix = vec![b'|'];
    }

    let idx = instance_index(c, this);
    let table = rd32(c, table_at(idx));
    let count = gcall(c, BIG_COUNT, [table])? as i32;
    let mut entry_index = 0u32;
    while (entry_index as i32) < count {
        let idx = instance_index(c, this);
        let table = rd32(c, table_at(idx));
        let entry = big_find_entry_value(c, table, 0, entry_index)?;
        let idx = instance_index(c, this);
        let table = rd32(c, table_at(idx));
        let data = table.wrapping_add(entry.offset);
        let voice = rd32(c, voice_word(this, idx, SPEECH_INSTANCE_VOICE_HANDLE));
        if data != voice {
            // The bank path: prefix and entry name without its three-letter extension; the bank
            // name is the part after the last `\`. The buffer is an ABI view lent to AddBank.
            let format = guest_cstr(c, FORMAT_BANK_PATH);
            let mut path =
                sprintf_bytes(c, &format, &[Arg::Str(&prefix), Arg::GuestStr(entry.name)]);
            if let Some(nul) = path.iter().position(|b| *b == 0) {
                path.truncate(nul);
            }
            path.truncate(path.len().saturating_sub(4));
            let bank_name = path.iter().rposition(|b| *b == b'\\').map_or(0, |j| j + 1);
            with_stack(c, (path.len() as u32 + 0x20) & !0xf, |c, buf| {
                put_cstr(c, buf, &path);
                gcall(
                    c,
                    SPEECH_INSTANCE_ADD_BANK,
                    [this, buf, buf.wrapping_add(bank_name as u32), data],
                )
            })?;
        }
        entry_index += 1;
        if (entry_index as i32) < count {
            back_edge(c, 0x002a_ff10)?;
        }
    }
    Ok(1)
}

/// `void SpeechInstance_LoadSpeechInf(SpeechInstance* self, int instance, const char* section,
/// int loadLangHead)` (0x2b0088): read the speech ini (`gp+0x6c0`) from the section whose name
/// and `section` are prefixes of each other. Keys: the stream-file key sets the stream file of
/// the speech system's stream array; the base-path key stores the base path (`self+0x6c`) and
/// loads the headers table (`%sheaders.big`, stopping at the first failure) and, when
/// `loadLangHead` is set, the language head (`%slanghead.big`), then counts the event file
/// (`+0xec`); the bank key formats `%s%s` from the base path and the bank value and adds it with
/// `SpeechInstance_AddBank`.
pub fn speech_instance_load_speech_inf(
    c: &mut Cpu,
    this: u32,
    instance: u64,
    section: u32,
    load_lang_head: u32,
) -> R<()> {
    let ini_path_at = gp(c, GP_SPEECH_INI_PATH);
    let ini_path = rd32(c, ini_path_at);
    let mut parser = IniParser::open(c, ini_path, 0x100)?;
    let prefix = guest_cstr(c, section);
    if parser.find_section_prefix(c, &prefix) {
        parser.skip_section_headers(c);
        let key_stream = guest_cstr(c, KEY_STREAM_FILE);
        let key_base = guest_cstr(c, KEY_BASE_PATH);
        let key_bank = guest_cstr(c, KEY_BANK);
        let base_path = this.wrapping_add(SPEECH_INSTANCE_BASE_PATH);
        // One scratch frame lent to the register-level callees: the events name buffer, the
        // stream-file string, and the bank path and name strings.
        with_stack(c, 0x2c0, |c, frame| {
            let value = frame;
            let stream_buf = frame.wrapping_add(0x100);
            let path_buf = frame.wrapping_add(0x140);
            let name_buf = frame.wrapping_add(0x240);
            c.sb(stream_buf, 0);
            let mut bank_value: Vec<u8> = Vec::new();
            loop {
                if parser.at_section_end(c) {
                    break;
                }
                back_edge(c, 0x002b_0100)?;
                let key = parser.read_token(c).to_vec();
                if key.eq_ignore_ascii_case(&key_stream) {
                    if let Some(v) = parser.get_string(c, &key_stream) {
                        put_cstr(c, stream_buf, &v);
                    }
                    let system_at = gp(c, GP_SPEECH_SYSTEM);
                    let system = rd32(c, system_at);
                    let streams = rd32(c, system);
                    let stream = rd32(c, this.wrapping_add(SPEECH_INSTANCE_STREAM));
                    gcall(
                        c,
                        STREAM_ARRAY_SET_STREAM_FILE,
                        [streams, stream, stream_buf],
                    )?;
                }
                if key.eq_ignore_ascii_case(&key_base) {
                    if let Some(v) = parser.get_string(c, &key_base) {
                        put_cstr(c, base_path, &v);
                    }
                    let format = guest_cstr(c, FORMAT_HEADERS);
                    let text = sprintf_bytes(c, &format, &[Arg::GuestStr(base_path)]);
                    put_cstr(c, value, &text);
                    if speech_instance_load_events(c, this, 1, value, instance)? == 0 {
                        break;
                    }
                    if load_lang_head != 0 {
                        let format = guest_cstr(c, FORMAT_LANGHEAD);
                        let text = sprintf_bytes(c, &format, &[Arg::GuestStr(base_path)]);
                        put_cstr(c, value, &text);
                        speech_instance_load_events(c, this, 0, value, instance)?;
                    }
                    let n = instance_index(c, this);
                    wr32(
                        c,
                        this.wrapping_add(SPEECH_INSTANCE_INDEX),
                        n.wrapping_add(1),
                    );
                }
                if key.eq_ignore_ascii_case(&key_bank) {
                    if let Some(v) = parser.get_string(c, &key_bank) {
                        bank_value = v;
                    }
                    let format = guest_cstr(c, FORMAT_BANK_PATH);
                    let path = sprintf_bytes(
                        c,
                        &format,
                        &[Arg::GuestStr(base_path), Arg::Str(&bank_value)],
                    );
                    put_cstr(c, path_buf, &path);
                    put_cstr(c, name_buf, &bank_value);
                    gcall(c, SPEECH_INSTANCE_ADD_BANK, [this, path_buf, name_buf, 0])?;
                }
            }
            Ok(())
        })?;
    }
    parser.close(c)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_path_plat_add_track(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_add_track(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_u32(c, ra, r);
}

fn a_path_plat_stop_track(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_stop_track(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_speech_instance_cancel_pending(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_cancel_pending(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_speech_system_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_system_ctor(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_u32(c, ra, r);
}

fn a_speech_instance_load_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_load_events(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_speech_instance_load_speech_inf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_load_speech_inf(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_e4c0, a_path_plat_add_track, "PATH_PlatAddTrack"),
    (0x002a_e690, a_path_plat_stop_track, "PATH_PlatStopTrack"),
    (
        0x002a_fd10,
        a_speech_instance_cancel_pending,
        "SpeechInstance_CancelPending",
    ),
    (
        0x002a_fd40,
        a_speech_instance_load_events,
        "SpeechInstance_LoadEvents",
    ),
    (
        0x002b_0088,
        a_speech_instance_load_speech_inf,
        "SpeechInstance_LoadSpeechInf",
    ),
    (0x002b_07f8, a_speech_system_ctor, "SpeechSystem_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    const GATE: u32 = DATA + 0x2200;
    const MAGIC: u32 = 0x5e20_0011;
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;
    const JOURNAL: u32 = DATA + 0x13000;

    const CFG_FREE: u32 = 0x00;
    const CFG_HANDLE: u32 = 0x04;
    const CFG_SCRIPT: u32 = 0x08;
    const CFG_COUNTER: u32 = 0x18;
    const CFG_STATUS_LO: u32 = 0x1c;
    const CFG_STATUS_HI: u32 = 0x20;
    const CFG_ARRAY: u32 = 0x24;

    // PATH track fixture regions.
    const NAME_BUF: u32 = DATA + 0x14000;
    const DESC_BUF: u32 = DATA + 0x14200;
    const PLAYER_MEM: u32 = DATA + 0x15000;
    const BANK_RECORDS: u32 = PATH_PLAT_BANKS;
    const HOOK_TARGET: u32 = DATA + 0x35000;

    // Speech fixtures.
    const SPEECH_INSTANCE: u32 = DATA + 0x18000;
    const SPEECH_SYSTEM: u32 = DATA + 0x20000;
    const SPEECH_STREAMSYS: u32 = DATA + 0x22000;
    const SPEECH_BANKMGR: u32 = DATA + 0x24000;
    const SPEECH_SOUNDSYS: u32 = DATA + 0x26000;
    const SPEECH_ARRAY: u32 = DATA + 0x28000;

    // `.rodata` vtable words at 0x4838a0 / 0x4838c0 and the five big-file names.
    const RODATA_SOUNDSYS: [u32; 8] = [
        0x0000_fe40,
        0x0000_0000,
        0x0000_fe40,
        0x002b_0ae8,
        0x0000_0000,
        0x002a_df80,
        0x0000_0000,
        0x0000_0000,
    ];
    const RODATA_BANKMGR: [u32; 14] = [
        0x0000_fe38,
        0x0000_0000,
        0x0000_fe38,
        0x002b_0ae8,
        0x0000_0000,
        0x0028_beb8,
        0x0000_0000,
        0x0028_bee0,
        0x0000_0000,
        0x0028_bf10,
        0x0000_0000,
        0x0028_bf38,
        0x0000_0000,
        0x0000_0000,
    ];
    const BIG_NAMES: [(u32, &[u8]); 5] = [
        (SPEECH_BIG_NAME_0, b"audio/speech.big\0"),
        (SPEECH_BIG_NAME_1, b"audio/english.big\0"),
        (SPEECH_BIG_NAME_2, b"audio/french.big\0"),
        (SPEECH_BIG_NAME_3, b"audio/german.big\0"),
        (SPEECH_BIG_NAME_4, b"audio/spanish.big\0"),
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_words(c: &mut Cpu, base: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(base.wrapping_add(4 * i as u32), *w);
        }
    }

    fn write_speech_rodata(c: &mut Cpu) {
        put_words(c, VT_SPEECH_SOUNDSYS, &RODATA_SOUNDSYS);
        put_words(c, VT_SPEECH_BANKMANAGER, &RODATA_BANKMGR);
        for (base, bytes) in BIG_NAMES {
            for (i, b) in bytes.iter().enumerate() {
                c.bus.write8(base.wrapping_add(i as u32), *b);
            }
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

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
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_find_free_player s08 OVERRIDE_002AE1B8 f_002ae1b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_FREE);
            answer(c, v)
        };
        fake_init_player s08 OVERRIDE_002AE138 f_002ae138__generated |c| {
            let p = c.g[A0][0] as u32;
            c.bus.write32(p, 0xffff_ffff);
            c.bus.write8(p.wrapping_add(0x64), 0);
            answer(c, 0)
        };
        fake_set_play_def s13 OVERRIDE_003BA020 f_003ba020__generated |c| answer(c, 0);
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| answer(c, 0);
        fake_sndstrm_create s13 OVERRIDE_003B7818 f_003b7818__generated |c| {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            let v = c.bus.read32(CFG + CFG_HANDLE);
            answer(c, v)
        };
        fake_sndstrm_destroy s13 OVERRIDE_003B7838 f_003b7838__generated |c| answer(c, 0);
        fake_find_bank_slot s08 OVERRIDE_002AE230 f_002ae230__generated |c| {
            let n = c.bus.read32(CFG + CFG_COUNTER);
            c.bus.write32(CFG + CFG_COUNTER, n.wrapping_add(1));
            let v = c.bus.read32(CFG + CFG_SCRIPT + 4 * (n % 4));
            answer(c, v)
        };
        fake_clear_bank s08 OVERRIDE_002AE1F0 f_002ae1f0__generated |c| answer(c, 0);
        fake_forget_player s08 OVERRIDE_002AE188 f_002ae188__generated |c| answer(c, 0);
        fake_start_next_request s14 OVERRIDE_003D7EC8 f_003d7ec8__generated |c| {
            let lo = c.bus.read32(CFG + CFG_STATUS_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_STATUS_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_c_soundsys_ctor s08 OVERRIDE_002ADE88 f_002ade88__generated |c| answer(c, 0);
        fake_c_bankmanager_ctor s07 OVERRIDE_0028B9B8 f_0028b9b8__generated |c| answer(c, 0);
        fake_c_streamsys_ctor s08 OVERRIDE_002AA490 f_002aa490__generated |c| {
            c.bus.write64(JOURNAL + 0x40, c.g[T0][0]);
            answer(c, 0)
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let p = c.bus.read32(CFG + CFG_ARRAY);
            answer(c, p)
        };
        fake_clear_requests s08 OVERRIDE_002B1428 f_002b1428__generated |c| answer(c, 0);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn run_calls(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            c.bus.write64(JOURNAL, 0);
            c.bus.write64(JOURNAL + 0x40, 0);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    // --- PATH_PlatAddTrack. --------------------------------------------------------------------
    // Branches: no free slot (-13); free slot 0..3; count <= 0 (no request loop, a1 lane 0) and
    // count 1..3 (handles -1 in each request); desc 0 (SNDplaysetdef) and an unaligned desc copy;
    // maxChunks <= 0 (bank player flag) and > 0 (SNDSTRM_create, whose t0=size-rem journal is
    // compared); negative and positive stream handles, with the bank-player byte 0 or 1. The
    // alignment branch for a negative offset is not reachable with bounded positive counts.

    wrapped!(old_add_track, ssx3_ee::s08::f_002ae4c0__generated);
    wrapped!(new_add_track, a_path_plat_add_track);

    #[test]
    fn path_plat_add_track_boundary() {
        run_calls(
            old_add_track,
            new_add_track,
            0x002a_e4c0,
            240,
            &|c, r, seed| {
                fill(c, r, NAME_BUF, 0x40 / 4);
                fill(c, r, DESC_BUF, 0x80 / 4);
                fill(c, r, PLAYER_MEM, 0x400 / 4);
                for i in 0..8u32 {
                    put32(c, PATH_PLAT_PLAYERS + 4 * i, 0);
                }
                let free = if seed % 5 == 0 { 0xffff_ffff } else { seed % 4 };
                put32(c, CFG + CFG_FREE, free);
                let count_i: i32 = match seed % 9 {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (r.next_u32() % 4) as i32,
                };
                let count = sx(count_i as u32);
                let max_i: i32 = match seed % 7 {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (r.next_u32() % 4) as i32,
                };
                let max_chunks = sx(max_i as u32);
                let desc = if seed % 3 == 0 {
                    0
                } else {
                    DESC_BUF + (r.next_u32() % 8)
                };
                let mem = PLAYER_MEM + 4 * (r.next_u32() % 4);
                let size = 0x200 + (r.next_u32() % 0x200);
                let handle = if seed % 4 == 0 {
                    0xffff_fffe
                } else if seed % 4 == 1 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, CFG + CFG_HANDLE, handle);
                c.g[A0][0] = sx(NAME_BUF);
                c.g[A1][0] = sx(desc);
                c.g[A2][0] = count;
                c.g[A3][0] = max_chunks;
                c.g[T0][0] = sx(mem);
                c.g[T1][0] = sx(size);
            },
        );
    }

    // --- PATH_PlatStopTrack. -------------------------------------------------------------------
    // Branches: stream player (bank-player byte 0) destroying its stream and forgetting; bank
    // player (bytes 1/0xff) with PATH_PlatFindBankSlot answering -8 at once, or 1-2 records: the
    // free hook absent (`gp+0x6a4 == 0`), present with a zero memory word, or present with a
    // memory word (synthetic target); clear-bank per record; forget with a1=-1.

    #[test]
    fn path_plat_stop_track_boundary() {
        run_calls(
            ssx3_ee::s08::f_002ae690__generated,
            a_path_plat_stop_track,
            0x002a_e690,
            240,
            &|c, r, seed| {
                let idx = (seed % 24) as u32;
                for i in 0..24u32 {
                    put32(c, PATH_PLAT_PLAYERS + 4 * i, 0);
                }
                let player = PLAYER_MEM + 0x100 * (seed % 4);
                fill(c, r, player, 0x80 / 4);
                put32(c, PATH_PLAT_PLAYERS + 4 * idx, player);
                let bank = seed % 3 == 0;
                let bank_byte = match seed % 6 {
                    0 => 1u8,
                    3 => 0xff,
                    _ => 0u8,
                };
                c.bus.write8(player.wrapping_add(0x64), bank_byte);
                put32(c, player, r.next_u32());
                // Bank records 0..3.
                fill(c, r, BANK_RECORDS, 4 * PATH_BANK_SIZE / 4);
                for id in 0..4u32 {
                    let rec = BANK_RECORDS + id * PATH_BANK_SIZE;
                    let mem = if (seed + id) % 3 == 0 {
                        0
                    } else {
                        DATA + 0x17000 + 4 * ((seed + id) % 4)
                    };
                    put32(c, rec + PATH_BANK_MEMORY, mem);
                }
                let hook_ptr = if seed % 5 == 0 { 0 } else { HOOK_TARGET };
                put32(c, GAME_GP + GP_FREE_HOOK, hook_ptr);
                for j in 0..4u32 {
                    put32(c, CFG + CFG_SCRIPT + 4 * j, 0xffff_fff8);
                }
                if bank && seed % 5 != 0 {
                    let id0 = seed % 4;
                    put32(c, CFG + CFG_SCRIPT, id0);
                    if seed % 2 == 0 {
                        put32(c, CFG + CFG_SCRIPT + 4, (id0 + 1) % 4);
                    }
                }
                put32(c, CFG + CFG_COUNTER, 0);
                c.g[A0][0] = sx(idx);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SpeechInstance_CancelPending. ---------------------------------------------------------
    // Branches: SPCH_startNextRequest returns zero (no write), low-word nonzero, and high-word-only
    // nonzero (the full 64-bit v0 is tested and returned): the ready word at +0x900 is cleared to
    // zero only in the nonzero cases.

    wrapped!(old_cancel_pending, ssx3_ee::s08::f_002afd10__generated);
    wrapped!(new_cancel_pending, a_speech_instance_cancel_pending);

    #[test]
    fn speech_instance_cancel_pending_boundary() {
        run_calls(
            old_cancel_pending,
            new_cancel_pending,
            0x002a_fd10,
            120,
            &|c, r, seed| {
                fill(c, r, SPEECH_INSTANCE, 0x910 / 4);
                put32(c, SPEECH_INSTANCE + SPEECH_INSTANCE_READY, 0xdead_beef);
                let (lo, hi) = match seed % 6 {
                    0 => (0u32, 0u32),
                    1 => (1, 0),
                    2 => (0, 1),
                    3 => (r.next_u32() | 1, r.next_u32()),
                    4 => (0xffff_ffff, 0),
                    _ => (0, 0x8000_0000),
                };
                put32(c, CFG + CFG_STATUS_LO, lo);
                put32(c, CFG + CFG_STATUS_HI, hi);
                let channel = r.next_u32();
                c.g[A0][0] = sx(SPEECH_INSTANCE);
                c.g[A1][0] = sx(channel);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SpeechSystem_ctor. --------------------------------------------------------------------
    // Branches: in_charge 0 (no base constructors; the stack vtable copies are built and the
    // patched deltas written), nonzero including high-word-only (the three base constructors run;
    // the vtable words are the .rodata tables); the two-slot instance loop (both entries cleared;
    // event due not triggered); operator_new's array pointer; ClearRequests and the five big-file
    // name copies from .rodata. The ctor returns `self`.

    wrapped!(old_speech_ctor, ssx3_ee::s08::f_002b07f8__generated);
    wrapped!(new_speech_ctor, a_speech_system_ctor);

    #[test]
    fn speech_system_ctor_boundary() {
        run_calls(
            old_speech_ctor,
            new_speech_ctor,
            0x002b_07f8,
            120,
            &|c, r, seed| {
                write_speech_rodata(c);
                fill(c, r, SPEECH_SYSTEM, 0xc9c / 4);
                fill(c, r, SPEECH_STREAMSYS, 0x40 / 4);
                fill(c, r, SPEECH_BANKMGR, 0xac0 / 4);
                fill(c, r, SPEECH_SOUNDSYS, 0x40 / 4);
                fill(c, r, SPEECH_ARRAY, 0x20 / 4);
                put32(c, CFG + CFG_ARRAY, SPEECH_ARRAY);
                let in_charge: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 0x0000_0001_0000_0000,
                    _ => 0,
                };
                if in_charge == 0 {
                    put32(c, SPEECH_SYSTEM, SPEECH_STREAMSYS);
                    put32(c, SPEECH_STREAMSYS, SPEECH_BANKMGR);
                    put32(c, SPEECH_BANKMGR + SOUNDSYS_SOUNDSYS_PTR, SPEECH_SOUNDSYS);
                }
                let max_banks = (r.next_u32() % 8) as u32;
                let max_streams = (r.next_u32() % 8) as u32;
                let heap = (r.next_u32() % 3) as u32;
                c.g[A0][0] = sx(SPEECH_SYSTEM);
                c.g[A1][0] = in_charge;
                c.g[A2][0] = sx(max_banks);
                c.g[A3][0] = sx(max_streams);
                c.g[T0][0] = sx(heap);
            },
        );
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod speech_tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    const GATE: u32 = DATA + 0x2fc0;
    const MAGIC: u32 = 0x5e20_00a1;
    const RESULT: u32 = DATA + 0x5_1800;
    const CFG: u32 = DATA + 0x5_0000;
    const JOURNAL: u32 = DATA + 0x5_1000;

    // CFG words.
    const CFG_OPEN_COUNTER: u32 = 0x00;
    const CFG_HANDLE: u32 = 0x04;
    const CFG_COUNT: u32 = 0x08;
    const CFG_HEADER: u32 = 0x0c;
    const CFG_OPEN_SCRIPT: u32 = 0x10;
    const CFG_INI_SIZE: u32 = 0x24;
    // JOURNAL words.
    const J_FREE_COUNT: u32 = 0x10;
    const J_BANK_HASH: u32 = 0x20;
    const J_BANK_COUNT: u32 = 0x24;
    const J_STREAM_HASH: u32 = 0x30;
    const J_STREAM_COUNT: u32 = 0x34;
    const J_MEM_FREE_COUNT: u32 = 0x40;
    const J_MEM_FREE_PTR: u32 = 0x44;

    const SELF: u32 = DATA + 0x5_2000;
    const NAME: u32 = DATA + 0x5_4000;
    const BIGMEM: u32 = DATA + 0x5_6000;
    const INI_TEXT: u32 = DATA + 0x5_8000;
    const INI_BUF: u32 = DATA + 0x5_a000;
    const SYSTEM_PTR: u32 = DATA + 0x5_c000;
    const SECTION: u32 = DATA + 0x5_c200;
    const INI_PATH: u32 = DATA + 0x5_c300;

    /// The archive entries: name, data offset from the archive start.
    const ENTRIES: [(&[u8], u32); 4] = [
        (b"snd\\a1.abc", 0x100),
        (b"snd\\sub\\b2.abc", 0x140),
        (b"flat.abc", 0x180),
        (b"c3.abc", 0x1c0),
    ];
    // The parser's own literals (`]`, `"`, `=`): .rodata is zero in the test machine, and an
    // empty `Expect` text would consume nothing in the old body.
    const TEXTS: [(u32, &[u8]); 10] = [
        (0x004a_3720, b"]"),
        (0x004a_3728, b"\""),
        (0x004a_3740, b"="),
        (FORMAT_BASE_PATH, b"%s"),
        (FORMAT_HEADERS, b"%sheaders.big"),
        (FORMAT_LANGHEAD, b"%slanghead.big"),
        (FORMAT_BANK_PATH, b"%s%s"),
        (KEY_STREAM_FILE, b"STREAMFILE"),
        (KEY_BASE_PATH, b"BASEPATH"),
        (KEY_BANK, b"BANK"),
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_text(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(s.len() as u32), 0);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn cstr(c: &mut Cpu, at: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut p = at;
        while out.len() < 0x400 {
            let b = c.bus.read8(p);
            if b == 0 {
                break;
            }
            out.push(b);
            p = p.wrapping_add(1);
        }
        out
    }

    /// Fold the string at `at` into the journal hash word `hash_at` and count it.
    fn journal_string(c: &mut Cpu, at: u32, hash_at: u32, count_at: u32) {
        let mut h = c.bus.read32(hash_at);
        for b in cstr(c, at) {
            h = h.wrapping_mul(31).wrapping_add(b as u32 + 1);
        }
        h = h.wrapping_mul(31).wrapping_add(7);
        c.bus.write32(hash_at, h);
        let n = c.bus.read32(count_at);
        c.bus.write32(count_at, n.wrapping_add(1));
    }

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
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_big_open s14 OVERRIDE_003E1908 f_003e1908__generated |c| {
            let n = c.bus.read32(CFG + CFG_OPEN_COUNTER);
            c.bus.write32(CFG + CFG_OPEN_COUNTER, n.wrapping_add(1));
            let v = c.bus.read32(CFG + CFG_OPEN_SCRIPT + 4 * (n % 4));
            answer(c, v)
        };
        fake_big_find_handle s14 OVERRIDE_003E2DF0 f_003e2df0__generated |c| {
            let v = c.bus.read32(CFG + CFG_HANDLE);
            answer(c, v)
        };
        fake_big_free s06 OVERRIDE_002523A8 f_002523a8__generated |c| {
            let n = c.bus.read32(JOURNAL + J_FREE_COUNT);
            c.bus.write32(JOURNAL + J_FREE_COUNT, n.wrapping_add(1));
            answer(c, 0)
        };
        fake_set_flags s14 OVERRIDE_003D66C0 f_003d66c0__generated |c| answer(c, 0);
        fake_big_count s14 OVERRIDE_003E2EE0 f_003e2ee0__generated |c| {
            let v = c.bus.read32(CFG + CFG_COUNT);
            answer(c, v)
        };
        fake_add_bank s08 OVERRIDE_002B0348 f_002b0348__generated |c| {
            let (path, name) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            journal_string(c, path, JOURNAL + J_BANK_HASH, JOURNAL + J_BANK_COUNT);
            journal_string(c, name, JOURNAL + J_BANK_HASH, JOURNAL + J_BANK_COUNT);
            answer(c, 0)
        };
        fake_set_stream_file s08 OVERRIDE_002AAB98 f_002aab98__generated |c| {
            let s = c.g[A2][0] as u32;
            journal_string(c, s, JOURNAL + J_STREAM_HASH, JOURNAL + J_STREAM_COUNT);
            answer(c, 0)
        };
        fake_big_type s14 OVERRIDE_003E2500 f_003e2500__generated |c| answer(c, 2);
        fake_big_header_size s14 OVERRIDE_003E2580 f_003e2580__generated |c| {
            let v = c.bus.read32(CFG + CFG_HEADER);
            answer(c, v)
        };
        fake_big_footer s14 OVERRIDE_003E2610 f_003e2610__generated |c| answer(c, 0);
        fake_bxfile_size s10 OVERRIDE_00317F98 f_00317f98__generated |c| {
            let v = c.bus.read32(CFG + CFG_INI_SIZE);
            answer(c, v)
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| answer(c, INI_BUF);
        fake_file_loadat s14 OVERRIDE_003E1B68 f_003e1b68__generated |c| {
            let dst = c.g[A1][0] as u32;
            let n = c.bus.read32(CFG + CFG_INI_SIZE);
            for i in 0..n {
                let b = c.bus.read8(INI_TEXT.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
            answer(c, 0)
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            let n = c.bus.read32(JOURNAL + J_MEM_FREE_COUNT);
            c.bus.write32(JOURNAL + J_MEM_FREE_COUNT, n.wrapping_add(1));
            let p = c.g[A0][0] as u32;
            c.bus.write32(JOURNAL + J_MEM_FREE_PTR, p);
            answer(c, 0)
        };
    }

    /// The old body's calls the typed side folds into Rust, and the real code underneath them
    /// (parser, libc, `BIG_locateentryz`): not compared.
    fn speech_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let t = r[0] as u32;
        let folded = t == 0x003e_2768
            || t == 0x002a_fd40
            || (0x0041_6000..0x0042_0000).contains(&t)
            || (0x002a_77f8..0x002a_8200).contains(&t);
        if folded {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// The archive with `ENTRIES` at `BIGMEM` (type 2: 4-byte big-endian offset and size, then the
    /// name), the opened handle's data addresses at `BIGMEM + offset`.
    fn write_archive(c: &mut Cpu) {
        let mut at = BIGMEM + 0x10;
        for (name, off) in ENTRIES {
            for (i, b) in off.to_be_bytes().iter().enumerate() {
                c.bus.write8(at + i as u32, *b);
            }
            for i in 4..8 {
                c.bus.write8(at + i, 0);
            }
            put_text(c, at + 8, name);
            at += 8 + name.len() as u32 + 1;
        }
        put32(c, CFG + CFG_HEADER, at - BIGMEM);
    }

    fn base_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        // The formats (`%s%s`, `%sheaders.big`, ...), the locale and libc's reent live in `.rodata`
        // and `.data`: without them both sides format empty paths.
        crate::difftest::elf_image(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        for (at, text) in TEXTS {
            put_text(c, at, text);
        }
        write_archive(c);
        fill(c, &mut r, SELF, 0xa00 / 4);
        fill(c, &mut r, NAME, 0x100 / 4);
        r
    }

    /// The table/voice scripts shared by both tests: open answers, voice handle, count and the
    /// voice word seeded on the instance.
    fn table_fixture(c: &mut Cpu, seed: u32, idx: u32, opens_ok: bool) {
        let open0 = if opens_ok && seed % 5 != 0 { BIGMEM } else { 0 };
        // Every answer is a table (a later call may open a table) or zero.
        let open1 = if opens_ok && (seed / 5) % 3 != 0 {
            BIGMEM
        } else {
            0
        };
        for (i, v) in [open0, open1, open0, open1].into_iter().enumerate() {
            put32(c, CFG + CFG_OPEN_SCRIPT + 4 * i as u32, v);
        }
        let data = |k: usize| BIGMEM + ENTRIES[k % 4].1;
        let found = match (seed / 2) % 4 {
            0 => data(seed as usize / 8),
            1 => 0,
            2 => 0x5555_0000 | seed,
            _ => data(seed as usize / 8 + 1),
        };
        put32(c, CFG + CFG_HANDLE, found);
        let count = if seed % 11 == 0 {
            0xffff_ffff
        } else {
            (seed / 3) % 4
        };
        put32(c, CFG + CFG_COUNT, count);
        put32(c, SELF + SPEECH_INSTANCE_INDEX, idx);
        let preset = if seed % 2 == 0 {
            data(seed as usize / 4)
        } else {
            0x7777_0000 | seed
        };
        put32(
            c,
            voice_word(SELF, idx, SPEECH_INSTANCE_VOICE_HANDLE),
            preset,
        );
        let bases: [&[u8]; 4] = [b"en|speech", b"speech", b"a|b|c", b"|x"];
        put_text(
            c,
            SELF + SPEECH_INSTANCE_BASE_PATH,
            bases[(seed as usize / 7) % 4],
        );
    }

    fn old_events(c: &mut Cpu) {
        ssx3_ee::s08::f_002afd40__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_events(c: &mut Cpu) {
        a_speech_instance_load_events(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- SpeechInstance_LoadEvents. ------------------------------------------------------------
    // Branches: the table opens or not (the default base-path voice then opens or not, the voice
    // flags call); mode 0 (language head, prefix `|`), mode 1/2, 0xffffffff and a high-word-only
    // mode; the base path with and without `|` (split prefix, voice name after it); the voice
    // lookup answering a handle, a bank-data address or zero (the table is freed and cleared);
    // entry counts 0..3 and a negative one; entries equal to the voice handle (skipped) and not
    // (AddBank with the prefix path without its extension and the name after the last `\`).
    // Not covered: a bank path shorter than four characters (the old body writes below its buffer).
    #[test]
    fn speech_instance_load_events_boundary() {
        fakes::boundary_mapped(
            old_events,
            new_events,
            240,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x002a_fd40);
                let idx = seed % 3;
                table_fixture(c, seed, idx, true);
                let mode: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff,
                    4 => 1 << 32,
                    _ => 1,
                };
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = mode;
                c.g[A2][0] = sx(NAME);
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
            speech_map,
            &[],
        );
    }

    fn old_inf(c: &mut Cpu) {
        ssx3_ee::s08::f_002b0088__generated(c);
    }

    fn new_inf(c: &mut Cpu) {
        a_speech_instance_load_speech_inf(c);
    }

    /// The ini text of one fixture: a section, the keys in the order of the variant.
    fn ini_text(variant: u32) -> String {
        let stream = "STREAMFILE = \"audio\\speech.str\"\r\n";
        let base = "BASEPATH = \"audio\\en|\"\r\n";
        let bank = "BANK = \"bankname\"\r\n";
        let body = match variant % 6 {
            0 => format!("{stream}{base}{bank}"),
            1 => base.to_string(),
            2 => format!("{bank}{bank}{stream}"),
            3 => String::new(),
            4 => format!("{base}{bank}"),
            _ => format!("FOO = \"x\"\r\n{stream}{base}{base}{bank}"),
        };
        if variant % 6 == 3 {
            format!("; speech\r\n[OTHER]\r\n{stream}{base}")
        } else {
            format!("; speech\r\n[SPEECH_ENG]\r\n{body}\r\n[LATER]\r\n{bank}")
        }
    }

    // --- SpeechInstance_LoadSpeechInf. ---------------------------------------------------------
    // The ini is opened and parsed for real by the old body (its parser calls are folded); the
    // typed side reads the same text through the owned parser. Branches: section found and
    // absent; the stream-file, base-path and bank keys, an unknown key, repeated keys; the
    // headers table failing (the loop stops, the bank key after it is not read) and loading, with
    // and without the language head; the event index counted; the parser buffer freed.
    // Not covered: the bank key's undefined `sp+0x9d0` read (the fixture stores the bank value
    // there, which is what the typed body passes), a failing `GetString` before the first
    // successful one (stale stack in the old body).
    #[test]
    fn speech_instance_load_speech_inf_boundary() {
        fakes::boundary_mapped(
            old_inf,
            new_inf,
            120,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x002b_0088);
                let variant = seed / 2;
                // Each base-path key bumps the event-file index; the voice words are 8 bytes
                // apart from `+0xcc`, so index 4 lands on the index word itself (`+0xec`). The
                // game never gets there: variant 5 repeats the key, so it starts lower.
                let idx = if variant % 6 == 5 { seed % 2 } else { seed % 3 };
                // Variant 4 makes the headers table fail: no table opens, no default voice.
                table_fixture(c, seed, idx, variant % 6 != 4);
                let text = ini_text(variant);
                put_text(c, INI_TEXT, text.as_bytes());
                put32(c, CFG + CFG_INI_SIZE, text.len() as u32);
                put_text(c, INI_PATH, b"speech.ini");
                put_text(c, SECTION, b"SPEECH");
                put32(c, GAME_GP + GP_SPEECH_INI_PATH, INI_PATH);
                put32(c, GAME_GP + GP_SPEECH_SYSTEM, SYSTEM_PTR);
                put32(c, SYSTEM_PTR, SYSTEM_PTR + 0x100);
                put32(c, SELF + SPEECH_INSTANCE_STREAM, r.next_u32());
                // `sp+0x9d0` of the old body's frame: the bank value the key reads.
                let sp = c.g[SP][0] as u32;
                put_text(c, sp.wrapping_sub(0x110), b"bankname");
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A2][0] = sx(SECTION);
                c.g[A3][0] = if seed % 2 == 0 { 0 } else { 1 << 32 | 1 };
            },
            speech_map,
            &[],
        );
    }
}

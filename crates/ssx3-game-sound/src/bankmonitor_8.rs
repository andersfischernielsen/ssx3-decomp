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
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the ctor's vtable scratch frame), event back-edge delivery (native code charges
//! no cycles, so the loop checks remain in the structured loops but are not triggered by the
//! 60 Hz boundary fixtures), and the stale argument registers for callees that ignore them.
//! Kernel services: none.

const PATH_PLAT_FIND_FREE_TRACK_SLOT: u32 = 0x002a_e1b8;
const PATH_PLAT_TRACK_INIT: u32 = 0x002a_e138;
const PATH_PLAT_CLEAR_BANK: u32 = 0x002a_e1f0;
const PATH_PLAT_FORGET_PLAYER: u32 = 0x002a_e188;
const SND_PLAY_SET_DEF: u32 = 0x003b_a020;
const SNDSTRM_CREATE: u32 = 0x003b_7818;
use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SPEECH_SYS, read_audio_base, with_audio_base};
use ssx3_game_base::pathfinder::{PathPlayer, PathRequest, read_player, with_player};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBC_SPRINTF: u32 = 0x0041_7828;
const SPCH_START_NEXT_REQUEST: u32 = 0x003d_7ec8;
const C_SOUNDSYS_CTOR: u32 = 0x002a_de88;
const C_STREAMSYS_CTOR: u32 = 0x002a_a490;
const C_SPEECHSYS_CLEAR_REQUESTS: u32 = 0x002b_1428;

// --- Guest data and offsets. -------------------------------------------------------------------

/// PATH platform globals: 24 slot pointers at `0x4d3e98`, the 24 bank records (0x28 bytes each)
/// at `0x4d3ef8`, and the free-hook pointer at `gp+0x6a4`.
const PATH_PLAT_PLAYERS: u32 = 0x004d_3e98;
const PATH_PLAT_BANKS: u32 = 0x004d_3ef8;
const PATH_BANK_SIZE: u32 = 0x28;
const PATH_BANK_MEMORY: u32 = 0x14;
const GP_FREE_HOOK: u32 = 0x6a4;

/// A PATH player record (`ssx3_game_base::pathfinder::PathPlayer` owns its named fields): the
/// name text (`+0x1c`) and the play options (`+0x30`, fx-level-0 byte `+0x35`) stay guest bytes.
const PLAT_NAME: u32 = 0x1c;
const PLAT_OPTS: u32 = 0x30;
const PLAT_OPTS_FX0: u32 = 0x35;
const PLAT_PLAYER_SIZE: u32 = 0x70;
const PLAT_NAME_FORMAT: u32 = 0x004a_37a8;

/// `SpeechInstance`: stream slot (`+4`), speech system (`+0x4` of system), the ready flag
/// (`+0x900`) and the speech system global at `gp+0x6c4`.
const SPEECH_INSTANCE_READY: u32 = 0x900;
const GP_SPEECH_SYSTEM: u32 = 0x6c4;

/// `SpeechSystem` vtable tables written by the constructor (its data members are `SsxAudio`
/// fields: `speech_instance`, `speech_bank_mem`, `speech_callback`, `speech_callback_instance`).
const SPEECH_VTABLE: u32 = 0x1bc;
const SPEECH_BIG_NAMES: u32 = 0x158;
// The virtual-base words (typed, `vbase`/`set_vbase`): the speech system's own
// `_vb$10cStreamSys` at `+0` (`audio + 0x5560`), the stream system's `_vb$12cBankManager` (its
// first word; `+0xc98` when the speech system is in charge, else `audio + 0x7768`) and the bank
// monitor's `cSndPlayOpts::_vb$9cSoundSys` (`bank + 0x1d8`; `+0x3a0` when in charge).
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
    // The player: from here on its fields live in the typed object (each request from the
    // loop below that clears it).
    c.object::<PathPlayer>(player);
    let req_bytes = count_lo.wrapping_mul(0x0c);
    with_player(c, player, |p| p.requests = mem_cur);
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
            let requests = read_player(c, player, |p| p.requests);
            left = sx((left as u32).wrapping_sub(1));
            let at = offset.wrapping_add(requests);
            c.object::<PathRequest>(at).handle = 0xffff_ffff;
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
    // The name text is guest bytes; a long name would run on into the typed fields behind it.
    c.lend_span(player.wrapping_add(PLAT_NAME), PLAT_OPTS - PLAT_NAME, |c| {
        gcall(
            c,
            LIBC_SPRINTF,
            [player.wrapping_add(PLAT_NAME), PLAT_NAME_FORMAT, 0x0b, name],
        )
    })?;
    if (max_chunks as i64) <= 0 {
        with_player(c, player, |p| p.is_bank = 1);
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
        with_player(c, player, |p| p.handle = handle);
    }
    let (handle, is_bank) = read_player(c, player, |p| (p.handle, p.is_bank));
    if (sx(handle) as i64) < 0 && is_bank == 0 {
        return Ok(handle);
    }
    with_player(c, player, |p| {
        p.request_count = count as i8;
        p.dry_level = 0x7f;
        p.fx_level = 0;
    });
    Ok(slot as u32)
}

/// `void PATH_PlatStopTrack(int idx)` (0x2ae690): close a platform player slot. A bank player
/// walks its bank records (`PATH_PlatFindBankSlot(idx, -1)`), calls the free hook on each
/// record's memory and clears the record; a stream player destroys its stream. Then forgets the
/// player (`PATH_PlatForgetPlayer`).
pub fn path_plat_stop_track(c: &mut Cpu, idx: u32) -> R<()> {
    let slot_at = PATH_PLAT_PLAYERS.wrapping_add(idx.wrapping_shl(2));
    let player = rd32(c, slot_at);
    if read_player(c, player, |p| p.is_bank) != 0 {
        crate::bankmonitor::call_path_plat_find_bank_slot(c, idx, 0xffff_ffff)?;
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
                crate::bankmonitor::call_path_plat_find_bank_slot(c, idx, 0xffff_ffff)?;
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
        let handle = read_player(c, player, |p| p.handle);
        ssx3_game_sys::sndstrm::call_adapt_close(c, handle)?;
        crate::bankmonitor::call_path_plat_remove_track_slot(c, player)?;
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
    // The old frame, for the vtable copies whose addresses the virtual bases keep.
    lend(c, 0xc0, |c, local| {
        if in_charge != 0 {
            let vsound = this.wrapping_add(SPEECH_SOUNDSYS_BASE);
            let vstream = this.wrapping_add(SPEECH_STREAMSYS_BASE);
            let vbank = this.wrapping_add(SPEECH_BANKMANAGER_BASE);
            set_vbase(c, this.wrapping_add(SPEECH_STREAMSYS_BASE), vbank);
            set_vbase(c, this, vstream);
            set_vbase(c, this.wrapping_add(SPEECH_SOUNDSYS_PTR), vsound);
            gcall(c, C_SOUNDSYS_CTOR, [vsound, heap, vstream, max_streams])?;
            let bank = vbase(c, this.wrapping_add(SPEECH_STREAMSYS_BASE));
            crate::bankmanager_3::call_snd_bank_man_ctor(c, bank, 0, max_banks, heap)?;
            let stream = vbase(c, this);
            gcall(
                c,
                C_STREAMSYS_CTOR,
                [stream, 0, max_banks, max_streams, heap],
            )?;
        }
        let stream = vbase(c, this);
        let bank = vbase(c, stream);
        let sound = vbase(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
        wr32(
            c,
            sound.wrapping_add(SOUNDSYS_VTABLE_SLOT),
            VT_SPEECH_SOUNDSYS,
        );
        let stream = vbase(c, this);
        let bank = vbase(c, stream);
        wr32(
            c,
            bank.wrapping_add(BANKMANAGER_MONITOR_VTABLE),
            VT_SPEECH_BANKMONITOR,
        );
        let stream = vbase(c, this);
        let bank = vbase(c, stream);
        wr32(
            c,
            bank.wrapping_add(BANKMANAGER_VTABLE),
            VT_SPEECH_BANKMANAGER,
        );
        if in_charge == 0 {
            copy_qwords(c, VT_SPEECH_SOUNDSYS, local, 4);
            copy_qwords(c, VT_SPEECH_BANKMANAGER, local.wrapping_add(0x20), 7);
            let orig_sound = c.lhu(VT_SPEECH_SOUNDSYS.wrapping_add(8)) as u32;
            let stream = vbase(c, this);
            let bank = vbase(c, stream);
            let sound = vbase(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
            wr32(c, sound.wrapping_add(SOUNDSYS_VTABLE_SLOT), local);
            let delta = this.wrapping_sub(sound.wrapping_sub(SPEECH_SOUNDSYS_BASE));
            c.sh(local.wrapping_add(8), orig_sound.wrapping_add(delta) as u64);
            let orig_bank = c.lhu(VT_SPEECH_BANKMANAGER.wrapping_add(8)) as u32;
            let stream = vbase(c, this);
            let bank = vbase(c, stream);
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
        with_audio_base(c, this, SPEECH_SYS, |a| a.speech_callback_instance = -1);
        wr32(c, this.wrapping_add(SPEECH_VTABLE), VT_SPEECH_SYSTEM);
        with_audio_base(c, this, SPEECH_SYS, |a| {
            a.speech_bank_mem = 0;
            a.speech_callback = 0;
        });
        let at = gp(c, GP_SPEECH_SYSTEM);
        wr32(c, at, this);
        let array =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, 8, SPEECH_INSTANCE_NAME, 0, 0)?;
        with_audio_base(c, this, SPEECH_SYS, |a| a.speech_instance = array);
        for i in 0..2u32 {
            let array = read_audio_base(c, this, SPEECH_SYS, |a| a.speech_instance);
            wr32(c, i.wrapping_shl(2).wrapping_add(array), 0);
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

/// The replacements of this unit: (address, adapter, name).
/// PATH_PlatStopTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_stop_track(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae690;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_stop_track)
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
        let r = path_plat_stop_track(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatAddTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_add_track(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae4c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_add_track)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            x4 as u64,
            x5 as u64,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_plat_add_track(
            c,
            x0,
            x1,
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            x4,
            x5,
        );
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b07f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            x4 as u64,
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
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_system_ctor(c, x0, ssx3_ee_rt::cpu::sx(x1), x2, x3, x4);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_e4c0, a_path_plat_add_track, "PATH_PlatAddTrack"),
    (0x002a_e690, a_path_plat_stop_track, "PATH_PlatStopTrack"),
    (
        0x002a_fd10,
        a_speech_instance_cancel_pending,
        "SpeechInstance_CancelPending",
    ),
    (0x002b_07f8, a_speech_system_ctor, "SpeechSystem_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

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
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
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
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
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

    wrapped!(new_add_track, a_path_plat_add_track);

    #[test]
    fn path_plat_add_track_boundary() {
        run_calls(new_add_track, 0x002a_e4c0, 240, &|c, r, seed| {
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
        });
    }

    // --- PATH_PlatStopTrack. -------------------------------------------------------------------
    // Branches: stream player (bank-player byte 0) destroying its stream and forgetting; bank
    // player (bytes 1/0xff) with PATH_PlatFindBankSlot answering -8 at once, or 1-2 records: the
    // free hook absent (`gp+0x6a4 == 0`), present with a zero memory word, or present with a
    // memory word (synthetic target); clear-bank per record; forget with a1=-1.

    #[test]
    fn path_plat_stop_track_boundary() {
        run_calls(a_path_plat_stop_track, 0x002a_e690, 240, &|c, r, seed| {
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
        });
    }

    // --- SpeechInstance_CancelPending. ---------------------------------------------------------
    // Branches: SPCH_startNextRequest returns zero (no write), low-word nonzero, and high-word-only
    // nonzero (the full 64-bit v0 is tested and returned): the ready word at +0x900 is cleared to
    // zero only in the nonzero cases.

    wrapped!(new_cancel_pending, a_speech_instance_cancel_pending);

    #[test]
    fn speech_instance_cancel_pending_boundary() {
        run_calls(new_cancel_pending, 0x002a_fd10, 120, &|c, r, seed| {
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
        });
    }

    // --- SpeechSystem_ctor. --------------------------------------------------------------------
    // Branches: in_charge 0 (no base constructors; the stack vtable copies are built and the
    // patched deltas written), nonzero including high-word-only (the three base constructors run;
    // the vtable words are the .rodata tables); the two-slot instance loop (both entries cleared;
    // event due not triggered); operator_new's array pointer; ClearRequests and the five big-file
    // name copies from .rodata. The ctor returns `self`.

    wrapped!(new_speech_ctor, a_speech_system_ctor);

    #[test]
    fn speech_system_ctor_boundary() {
        run_calls(new_speech_ctor, 0x002b_07f8, 120, &|c, r, seed| {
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
            // About half the seeds: the vbase words the ctor reads are typed objects (the
            // stream system's word is left a guest word: in this fixture it lies inside the
            // extent of the speech system's audio view).
            if seed / 6 % 2 == 1 {
                let words = if in_charge == 0 {
                    [SPEECH_SYSTEM, SPEECH_BANKMGR + SOUNDSYS_SOUNDSYS_PTR]
                } else {
                    [SPEECH_SYSTEM, SPEECH_SYSTEM + SPEECH_SOUNDSYS_PTR]
                };
                ssx3_game_base::vbase::adopt_vbases(c, 0, &words);
            }
            c.g[A0][0] = sx(SPEECH_SYSTEM);
            c.g[A1][0] = in_charge;
            c.g[A2][0] = sx(max_banks);
            c.g[A3][0] = sx(max_streams);
            c.g[T0][0] = sx(heap);
        });
    }
}

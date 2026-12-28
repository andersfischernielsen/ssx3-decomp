//! `soundsys_6` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-6`):
//! `CrowdAudio_UpdateInstance`.
//!
//! `cCrowdInstance` (the voice) and its ambient loop records (`tCrowdAmbientInfo`) stay in
//! guest RAM at their game addresses and layout because other sound code still reads them;
//! the named offsets below are the fields this function touches. The crowd system is reached
//! through `gp + 0x608` (`gpCrowdSys`), whose first word is the cBankManager virtual base and
//! whose `+0xc` vptr has `GetTrickPowerLevel` in slot 2. The bank monitor's play-option arrays
//! are the operator-new arrays at `cBankMonitor + 0x20..+0x84`.
//!
//! Calls to every other function stay `gcall`s by address (same-unit helpers included), and the
//! virtual `GetTrickPowerLevel` call goes through `gvcall`. The 8-byte callback record copied
//! from `.data` (`0x4a3700`, the pointer-to-member constant for `cCrowdSys::LoopPitchCallback`)
//! and the 24-byte play-option default record are copied byte for byte, as the old unaligned
//! `ldl`/`ldr`/`sdl`/`sdr` pairs do.
//!
//! Floats use `FpuF32` in the exact operation order of the old body for the position average
//! and per-loop average. `outA`/`outB` are initialized to `0x1000` and passed to the virtual
//! getter in a small `with_stack` buffer (a buffer this file fills and lends to one call); the
//! only implementation (`cSSXAudio_GetTrickPowerLevel`, 0x290fd0) leaves its `pitchScale` and
//! `volumeScale` arguments untouched, so the code carries their legitimate initial values.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register saves, the dead
//! stack scratch (mean / per-loop position / distance / sum vectors are Rust locals), the empty
//! three-iteration loop's register walks (its two event checks are kept), the stale argument
//! lanes left for callees that do not read them, and the `v0` leftovers of this void function.
//! Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MONITOR, SsxAudio, read_audio_base, with_audio_base};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BANK_MONITOR_FIND_INSTANCE: u32 = 0x002a_d550;
const MEMSET: u32 = 0x0041_6210;
const BANK_SYS_SFX_END: u32 = 0x0029_06b8;
const CROWD_AUDIO_INSTANCE_STOP_SOUND: u32 = 0x002a_6848;
const CROWD_AUDIO_PICK_RANDOM_SAMPLE: u32 = 0x002a_4ca0;
const MIDIBANKS_PUSH_PLAY_PARAMS: u32 = 0x002a_8450;
const MIDIBANKS_PLAY: u32 = 0x002a_86b8;
const BANK_MONITOR_INSTANCE_SET_PITCH: u32 = 0x002a_be78;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `gp + 0x608`: the crowd sound system pointer (`gpCrowdSys`).
const SND_SYSTEM_GP: u32 = 0x608;

/// The cCrowdSys object: the virtual-base pointer to its cBankManager (`+0`), cBankSys's bank
/// and patch arrays (`+4`, `+8`), its vptr (`+0xc`) and cMidiSys's bank/data table (`+0x10`).
const SYS_BANK_MANAGER: u32 = 0x0;
#[cfg(test)]
const SYS_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PATCH: u32 = 0x8;
const SYS_VPTR: u32 = 0xc;
#[cfg(test)]
const SYS_MIDI_BANKS: u32 = 0x10;
const GET_TRICK_POWER_LEVEL_SLOT: u32 = 2;

/// `cBankManager`'s `cBankMonitor` base is at `+0x1d8`.
const BM_OFFSET: u32 = 0x1d8;
/// `cBankMonitor` / `cSndPlayOpts` fields used here.
#[cfg(test)]
const BM_INST: u32 = 0x1c;
const BM_DEFAULT: u32 = 0x4;
#[cfg(test)]
const BM_CURRENT: u32 = 0x20;
const BM_POSITION: u32 = 0x24;
#[cfg(test)]
const BM_POS_STATIC: u32 = 0x34;
#[cfg(test)]
const BM_BASE_VOL: u32 = 0x38;
#[cfg(test)]
const BM_VOL_CONTROL: u32 = 0x3c;
const BM_CALLBACK: u32 = 0x40;
#[cfg(test)]
const BM_PTR: u32 = 0x60;
#[cfg(test)]
const BM_VIEWPORT: u32 = 0x64;
#[cfg(test)]
const BM_VANISH: u32 = 0x68;
#[cfg(test)]
const BM_RADIUS: u32 = 0x6c;
#[cfg(test)]
const BM_DELAY: u32 = 0x70;
#[cfg(test)]
const BM_EXTERNAL_VOL: u32 = 0x74;
#[cfg(test)]
const BM_MAP_TO_MAX_VOL: u32 = 0x78;
#[cfg(test)]
const BM_CLOSE_ON_END: u32 = 0x7c;
#[cfg(test)]
const BM_TWO_PLAYER_PAN: u32 = 0x80;
#[cfg(test)]
const BM_TWO_PLAYER_SIDE: u32 = 0x84;
const PLAY_OPTS_SIZE: u32 = 0x18;
const DELAY_SIZE: u32 = 0x10;
/// `cSndPlayOpts::mInst` on the cBankManager object (`+0x1d8 + 0x1c`).
#[cfg(test)]
const MGR_INST: u32 = 0x1f4;
/// The pointer-to-member record for `cCrowdSys::LoopPitchCallback` copied into `mCallback[mInst]`.
const CROWD_LOOP_CALLBACK: u32 = 0x004a_3700;

/// `cCrowdInstance` fields.
#[cfg(test)]
const V_VIEWPORT: u32 = 0x00;
const V_CROWD_POS: u32 = 0x10;
const V_SLOTS: u32 = 0x20;
const V_SLOT_SIZE: u32 = 0xc;
const V_SLOT_COUNT: u32 = 15;
#[cfg(test)]
const V_COUNT: u32 = 0xd4;
#[cfg(test)]
const V_CROWD_BANK: u32 = 0xd8;
const V_GROUPS: u32 = 0xe0;
const V_GROUP_SIZE: u32 = 0x30;
#[cfg(test)]
const V_GROUP_SAMPLE_ID: u32 = 0x0;
#[cfg(test)]
const V_GROUP_HANDLE: u32 = 0x4;
#[cfg(test)]
const V_GROUP_NUM_OBJECTS: u32 = 0x8;
const V_GROUP_POS: u32 = 0x10;
#[cfg(test)]
const V_GROUP_INDEX: u32 = 0x20;
#[cfg(test)]
const V_MODE: u32 = 0x170;
#[cfg(test)]
const V_CHEER_HANDLE: u32 = 0x174;
#[cfg(test)]
const V_VOL_CONTROL: u32 = 0x17c;
#[cfg(test)]
const V_CHEER_STATE: u32 = 0x180;
#[cfg(test)]
const V_CHEER_TIME_LEFT: u32 = 0x188;
#[cfg(test)]
const V_CURRENT_CHEER: u32 = 0x18c;
#[cfg(test)]
const SLOT_POS: u32 = 0x0;
#[cfg(test)]
const SLOT_LOUDNESS: u32 = 0x4;
#[cfg(test)]
const SLOT_GROUP: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd_s32(c: &mut Cpu, a: u32) -> i32 {
    c.lw(a) as i32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn sys_ptr(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(SND_SYSTEM_GP))
}

fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in 0..len {
        let b = c.bus.read8(src.wrapping_add(i));
        c.bus.write8(dst.wrapping_add(i), b);
    }
}

fn write_vec4(c: &mut Cpu, addr: u32, v: [u32; 4]) {
    let q =
        (v[0] as u128) | ((v[1] as u128) << 32) | ((v[2] as u128) << 64) | ((v[3] as u128) << 96);
    c.bus.write128(addr, q);
}

use crate::sound_state::{BankMonitorInstance, CrowdInstance};

fn crowd(c: &mut Cpu, voice: u32) -> &mut CrowdInstance {
    c.object::<CrowdInstance>(voice)
}

fn crowd_read<R>(c: &mut Cpu, voice: u32, f: impl FnOnce(&CrowdInstance) -> R) -> R {
    c.read_object::<CrowdInstance, _>(voice, f)
}

/// Which of the instance's three records `grp` points at, when it points into this instance
/// (the only records `InstanceAddSource` ever links a source to).
fn grp_index(voice: u32, grp: u32) -> Option<usize> {
    let off = grp.wrapping_sub(voice.wrapping_add(V_GROUPS));
    if off < V_GROUP_SIZE * 3 && off.is_multiple_of(V_GROUP_SIZE) {
        Some((off / V_GROUP_SIZE) as usize)
    } else {
        None
    }
}

fn grp_word(c: &mut Cpu, voice: u32, grp: u32, word: usize) -> u32 {
    match grp_index(voice, grp) {
        Some(g) => crowd_read(c, voice, |i| {
            crate::sound_state::crowd_group_word(i, g, word)
        }),
        None => {
            let at = grp.wrapping_add(4 * word as u32);
            c.peek_at(&[at], |c| rd32(c, at))
        }
    }
}

fn grp_set(c: &mut Cpu, voice: u32, grp: u32, word: usize, v: u32) {
    match grp_index(voice, grp) {
        Some(g) => crate::sound_state::crowd_group_set(crowd(c, voice), g, word, v),
        None => {
            let at = grp.wrapping_add(4 * word as u32);
            c.lend_at(&[at], |c| wr32(c, at, v));
        }
    }
}

fn grp_set_pos(c: &mut Cpu, grp: u32, v: [u32; 4]) {
    let at = grp.wrapping_add(V_GROUP_POS);
    c.lend_at(&[at], |c| write_vec4(c, at, v));
}

/// The channel (word 8) of a source's record. The game sets 0, 1 and 2 and keeps a mean per
/// channel on its stack: any other number would write past that.
fn grp_channel(c: &mut Cpu, voice: u32, grp: u32) -> R<usize> {
    let channel = grp_word(c, voice, grp, 8);
    if channel < 3 {
        return Ok(channel as usize);
    }
    let what = format!("crowd instance {voice:#x}: a record for channel {channel}");
    Err(crate::guest_call::halt(c, &what))
}

/// The source at `slot`: its position pointer, loudness and record pointer. With fewer sources
/// than the instance counts, the scan runs into the words after the fifteen.
fn source_at(c: &mut Cpu, voice: u32, sources: &[[u32; 3]; 15], slot: u32) -> [u32; 3] {
    let index = slot.wrapping_sub(voice.wrapping_add(V_SLOTS)) / V_SLOT_SIZE;
    match sources.get(index as usize) {
        Some(source) => *source,
        None => c.peek_at(&[slot], |c| {
            [0, 4, 8].map(|at| rd32(c, slot.wrapping_add(at)))
        }),
    }
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes.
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

/// One word of the play options (`cSndPlayOpts`) of the audio system whose bank monitor is `bm`.
fn opts<R>(c: &mut Cpu, bm: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, bm, BANK_MONITOR, f)
}

/// `cSndPlayOpts::mInst`.
fn opts_inst(c: &mut Cpu, bm: u32) -> u32 {
    opts(c, bm, |a| a.opts_inst) as u32
}

/// `mPosition[inst]` of the play options: a slot past the four is guest bytes.
fn set_position(c: &mut Cpu, bm: u32, inst: u32, v: u32) {
    if inst < 4 {
        with_audio_base(c, bm, BANK_MONITOR, |a| a.opts_position[inst as usize] = v);
    } else {
        wr32(
            c,
            bm.wrapping_add(BM_POSITION)
                .wrapping_add(inst.wrapping_mul(4)),
            v,
        );
    }
}

/// `SND_MAX(0, SND_MIN(baseVol[mInst], 127))` stored as the signed byte volume of
/// `mCurrent[mInst]`; the old body tests `baseVol` against 0 and 127 and reads the low byte
/// otherwise.
fn clamp_write_play_vol(c: &mut Cpu, bm: u32) {
    let inst = opts_inst(c, bm);
    let base_ptr = opts(c, bm, |a| a.opts_base_vol);
    let base = rd_s32(c, base_ptr.wrapping_add(inst.wrapping_mul(4)));
    let vol: u32 = if base < 0 {
        0
    } else if base >= 127 {
        0x7f
    } else {
        base as u32
    };
    let current = opts(c, bm, |a| a.opts_current);
    let dst = current.wrapping_add(inst.wrapping_mul(PLAY_OPTS_SIZE));
    c.sb(dst, vol as u64);
}

/// The ambient-loop / cheer voice creation shared by the mode-1 and per-loop paths: push a
/// play-option level, reset its options, copy the loop-pitch callback member pointer, and call
/// `cBankSys_SFX_End` for the handle (stored into `grp->handle`).
fn begin_crowd_voice(
    c: &mut Cpu,
    voice: u32,
    grp: u32,
    pos_ptr: u32,
    base_vol: u32,
    group_mode: bool,
) -> R<()> {
    let bank = crowd_read(c, voice, |i| i.handle);
    let sys_saved = sys_ptr(c);
    let mgr_saved = rd32(c, sys_saved.wrapping_add(SYS_BANK_MANAGER));
    let bm = mgr_saved.wrapping_add(BM_OFFSET);
    let sample = grp_word(c, voice, grp, 0);
    let inst = opts_inst(c, bm).wrapping_add(1);
    with_audio_base(c, bm, BANK_MONITOR, |a| a.opts_inst = inst as i32);
    let current_ptr = opts(c, bm, |a| a.opts_current);
    let cur = current_ptr.wrapping_add(inst.wrapping_mul(PLAY_OPTS_SIZE));
    copy_bytes(c, bm.wrapping_add(BM_DEFAULT), cur, PLAY_OPTS_SIZE);
    set_position(c, bm, inst, 0);
    let pos_static = opts(c, bm, |a| a.opts_pos_static);
    wr32(c, pos_static.wrapping_add(inst.wrapping_mul(4)), 0);
    let base_ptr = opts(c, bm, |a| a.opts_base_vol);
    let default_vol = c.lb(cur) as i32 as u32;
    wr32(c, base_ptr.wrapping_add(inst.wrapping_mul(4)), default_vol);
    let vol_ctrl_ptr = opts(c, bm, |a| a.opts_vol_control);
    wr32(c, vol_ctrl_ptr.wrapping_add(inst.wrapping_mul(4)), 0);
    let callback = bm
        .wrapping_add(BM_CALLBACK)
        .wrapping_add(inst.wrapping_mul(8));
    // `mCallback[inst]` is a member pointer of the audio system: the callee clears it there.
    c.lend_at(&[callback], |c| gcall(c, MEMSET, [callback, 0, 8]))?;

    let sys = sys_ptr(c);
    let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
    let bm = mgr.wrapping_add(BM_OFFSET);
    let ptr_arr = opts(c, bm, |a| a.opts_ptr);
    wr32(c, ptr_arr.wrapping_add(inst.wrapping_mul(4)), 0);
    let viewport_arr = opts(c, bm, |a| a.opts_viewport);
    wr32(c, viewport_arr.wrapping_add(inst.wrapping_mul(4)), 0);
    let vanish_arr = opts(c, bm, |a| a.opts_vanish);
    wr32(c, vanish_arr.wrapping_add(inst.wrapping_mul(4)), 0);
    let radius_arr = opts(c, bm, |a| a.opts_radius);
    wr32(c, radius_arr.wrapping_add(inst.wrapping_mul(4)), 0);
    let delay_ptr = opts(c, bm, |a| a.opts_delay);
    let delay = delay_ptr.wrapping_add(inst.wrapping_mul(DELAY_SIZE));
    wr32(c, delay.wrapping_add(4), 0);
    wr32(c, delay, 100);
    wr32(c, delay.wrapping_add(8), 90);
    wr32(c, delay.wrapping_add(0xc), 50);
    let ext_vol = opts(c, bm, |a| a.opts_external_vol);
    wr32(c, ext_vol.wrapping_add(inst.wrapping_mul(4)), 0);
    let pan = opts(c, bm, |a| a.opts_two_player_pan);
    wr32(c, pan.wrapping_add(inst.wrapping_mul(4)), 0);
    let side = opts(c, bm, |a| a.opts_two_player_side);
    wr32(c, side.wrapping_add(inst.wrapping_mul(4)), 0);
    let map_max = opts(c, bm, |a| a.opts_map_to_max_vol);
    wr32(c, map_max.wrapping_add(inst.wrapping_mul(4)), 0x7f);
    let close = opts(c, bm, |a| a.opts_close_on_end);
    wr32(c, close.wrapping_add(inst.wrapping_mul(4)), 1);
    let bank_arr = read_audio_base(c, sys_saved, 0, |a| a.bank_sys_bank);
    wr32(c, bank_arr.wrapping_add(inst.wrapping_mul(4)), bank);
    let patch_arr = read_audio_base(c, sys_saved, 0, |a| a.bank_sys_patch);
    wr32(c, patch_arr.wrapping_add(inst.wrapping_mul(4)), sample);
    set_position(c, bm, inst, pos_ptr);
    let base_ptr = opts(c, bm, |a| a.opts_base_vol);
    wr32(c, base_ptr.wrapping_add(inst.wrapping_mul(4)), base_vol);
    clamp_write_play_vol(c, bm);

    let sys = sys_ptr(c);
    let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
    let bm = mgr.wrapping_add(BM_OFFSET);
    let vol_ctrl_arr = opts(c, bm, |a| a.opts_vol_control);
    let voice_vol_ctrl = crowd_read(c, voice, |i| i.vol_control);
    wr32(
        c,
        vol_ctrl_arr.wrapping_add(inst.wrapping_mul(4)),
        voice_vol_ctrl,
    );
    let ext_vol = opts(c, bm, |a| a.opts_external_vol);
    wr32(c, ext_vol.wrapping_add(inst.wrapping_mul(4)), 1);
    let callback = bm
        .wrapping_add(BM_CALLBACK)
        .wrapping_add(inst.wrapping_mul(8));
    if group_mode {
        let viewport_arr = opts(c, bm, |a| a.opts_viewport);
        let viewport = crowd_read(c, voice, |i| i.id_word);
        wr32(c, viewport_arr.wrapping_add(inst.wrapping_mul(4)), viewport);
        c.lend_at(&[callback], |c| {
            copy_bytes(c, CROWD_LOOP_CALLBACK, callback, 8)
        });
    } else {
        c.lend_at(&[callback], |c| {
            copy_bytes(c, CROWD_LOOP_CALLBACK, callback, 8)
        });
    }
    let ptr_arr = opts(c, bm, |a| a.opts_ptr);
    wr32(c, ptr_arr.wrapping_add(inst.wrapping_mul(4)), voice);
    let close_arr = opts(c, bm, |a| a.opts_close_on_end);
    wr32(c, close_arr.wrapping_add(inst.wrapping_mul(4)), 0);
    if !group_mode {
        let viewport_arr = opts(c, bm, |a| a.opts_viewport);
        let viewport = crowd_read(c, voice, |i| i.id_word);
        wr32(c, viewport_arr.wrapping_add(inst.wrapping_mul(4)), viewport);
    }
    let sys_end = sys_ptr(c);
    let handle = gcall(c, BANK_SYS_SFX_END, [sys_end])?;
    grp_set(c, voice, grp, 1, handle);
    Ok(())
}

fn finish_update(c: &mut Cpu, voice: u32, best: i32, mean: [u32; 4]) -> R<()> {
    crowd(c, voice).loudness = best as u32;
    crowd(c, voice).pos = mean;
    Ok(())
}

// --- Implementation. ---------------------------------------------------------------------------

/// `void CrowdAudio_UpdateInstance(cCrowdInstance* self)` (0x2a4e88): update the crowd
/// instance's averaged position and loudness, its ambient loops and its cheer voice.
pub fn crowd_audio_update_instance(c: &mut Cpu, voice: u32) -> R<()> {
    if crowd_read(c, voice, |i| i.source_count) == 0 {
        return Ok(());
    }
    // The old three-iteration loop over the loop registers (two back-edge checks).
    for _ in 0..2 {
        if event_due(c) {
            deliver_event_here(c, 0x002a_4ef0);
        }
    }
    for _ in 0..2 {
        if event_due(c) {
            deliver_event_here(c, 0x002a_4f18);
        }
    }

    let mut chan_pos = [[0u32; 4]; 3];
    let mut chan_dist = [0i32; 3];
    let mut chan_sum = [0i32; 3];

    // The scans below make no calls: take the source array once for them.
    let sources = crowd_read(c, voice, |i| i.sources);
    // Find the first used object slot.
    let mut scanned: u32 = 0;
    let mut slot = voice.wrapping_add(V_SLOTS);
    let mut grp: u32;
    let mut pos_ptr: u32;
    loop {
        scanned = scanned.wrapping_add(1);
        [pos_ptr, _, grp] = source_at(c, voice, &sources, slot);
        if pos_ptr != 0 || !((scanned as i64) < V_SLOT_COUNT as i64) {
            break;
        }
        slot = slot.wrapping_add(V_SLOT_SIZE);
        if event_due(c) {
            deliver_event_here(c, 0x002a_4f58);
        }
    }
    let q = c.bus.read128(pos_ptr);
    let mut mean = [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ];
    let mut best = source_at(c, voice, &sources, slot)[1] as i32;
    let idx0 = grp_channel(c, voice, grp)?;
    chan_pos[idx0] = mean;
    chan_dist[idx0] = best;
    let mut bonus: i32 = 0;

    if 1i64 < (crowd_read(c, voice, |i| i.source_count) as i32 as i64) {
        let mut t0 = 0x20u32.wrapping_add(scanned.wrapping_mul(V_SLOT_SIZE));
        let mut s5: u32 = 1;
        loop {
            let t5 = s5.wrapping_add(1);
            let mut cur_slot = voice.wrapping_add(t0);
            loop {
                t0 = t0.wrapping_add(V_SLOT_SIZE);
                let next = cur_slot.wrapping_add(V_SLOT_SIZE);
                [pos_ptr, _, grp] = source_at(c, voice, &sources, cur_slot);
                scanned = scanned.wrapping_add(1);
                if pos_ptr != 0 || !((scanned as i64) < V_SLOT_COUNT as i64) {
                    slot = cur_slot;
                    break;
                }
                cur_slot = next;
                if event_due(c) {
                    deliver_event_here(c, 0x002a_4fe0);
                }
            }
            let loud = source_at(c, voice, &sources, slot)[1] as i32;
            let pos = pos_ptr;
            let w = FpuF32::from_i32(loud).div(FpuF32::from_i32(
                (best as u32).wrapping_add(loud as u32) as i32,
            ));
            let m0 = FpuF32(mean[0]);
            let p0 = FpuF32(rd32(c, pos));
            mean[0] = (m0 + ((p0 - m0) * w)).0;
            let m1 = FpuF32(mean[1]);
            let p1 = FpuF32(rd32(c, pos.wrapping_add(4)));
            mean[1] = (m1 + ((p1 - m1) * w)).0;
            let m2 = FpuF32(mean[2]);
            let p2 = FpuF32(rd32(c, pos.wrapping_add(8)));
            mean[2] = (m2 + ((p2 - m2) * w)).0;
            if best < loud {
                bonus = bonus.wrapping_add(best >> 2);
                best = loud;
            } else {
                bonus = bonus.wrapping_add(loud >> 2);
            }
            let mode = crowd_read(c, voice, |i| i.mode) as i32;
            if mode >= 2 {
                let gidx = grp_channel(c, voice, grp)?;
                let cd = chan_dist[gidx];
                let w2 = FpuF32::from_i32(loud).div(FpuF32::from_i32(cd.wrapping_add(loud)));
                let c0 = FpuF32(chan_pos[gidx][0]);
                let pp0 = FpuF32(rd32(c, pos));
                chan_pos[gidx][0] = (c0 + ((pp0 - c0) * w2)).0;
                let c1 = FpuF32(chan_pos[gidx][1]);
                let pp1 = FpuF32(rd32(c, pos.wrapping_add(4)));
                chan_pos[gidx][1] = (c1 + ((pp1 - c1) * w2)).0;
                let c2 = FpuF32(chan_pos[gidx][2]);
                let pp2 = FpuF32(rd32(c, pos.wrapping_add(8)));
                chan_pos[gidx][2] = (c2 + ((pp2 - c2) * w2)).0;
                if chan_dist[gidx] < loud {
                    chan_sum[gidx] = chan_sum[gidx].wrapping_add(chan_dist[gidx] >> 2);
                    chan_dist[gidx] = loud;
                } else {
                    chan_sum[gidx] = chan_sum[gidx].wrapping_add(loud >> 2);
                }
            }
            s5 = t5;
            let count_now = crowd_read(c, voice, |i| i.source_count) as i32 as i64;
            if !((s5 as i64) < count_now) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_4fd0);
            }
        }
    }

    let mode = crowd_read(c, voice, |i| i.mode) as i32;
    best = best.wrapping_add(bonus);

    if mode == 1 {
        let handle = grp_word(c, voice, grp, 1) as i32;
        if handle >= 0 {
            let pos = grp.wrapping_add(V_GROUP_POS);
            let sys = sys_ptr(c);
            grp_set_pos(c, grp, mean);
            let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
            let bm = mgr.wrapping_add(BM_OFFSET);
            gcall(c, BANK_MONITOR_FIND_INSTANCE, [bm, handle as u32, 1])?;
            let inst_full = c.g[V0][0];
            if inst_full != 0 {
                let inst_ptr = inst_full as u32;
                c.object::<BankMonitorInstance>(inst_ptr).volume = best as u32;
            } else {
                begin_crowd_voice(c, voice, grp, pos, best as u32, false)?;
            }
        }
    } else {
        let mut s5: u32 = 0;
        loop {
            let group = voice
                .wrapping_add(V_GROUPS)
                .wrapping_add(s5.wrapping_mul(V_GROUP_SIZE));
            let cnt = grp_word(c, voice, group, 2);
            if cnt == 0 {
                s5 = s5.wrapping_add(1);
            } else {
                let handle = grp_word(c, voice, group, 1) as i32;
                if handle >= 0 {
                    let idx = grp_channel(c, voice, group)?;
                    let sys = sys_ptr(c);
                    let pos = group.wrapping_add(V_GROUP_POS);
                    grp_set_pos(c, group, chan_pos[idx]);
                    let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
                    let bm = mgr.wrapping_add(BM_OFFSET);
                    gcall(c, BANK_MONITOR_FIND_INSTANCE, [bm, handle as u32, 1])?;
                    let res_full = c.g[V0][0];
                    if res_full != 0 {
                        let inst_ptr = res_full as u32;
                        let vol = chan_dist[idx].wrapping_add(chan_sum[idx]);
                        c.object::<BankMonitorInstance>(inst_ptr).volume = vol as u32;
                    } else {
                        let base = chan_dist[idx].wrapping_add(chan_sum[idx]) as u32;
                        begin_crowd_voice(c, voice, group, pos, base, true)?;
                    }
                }
                s5 = s5.wrapping_add(1);
            }
            if !((s5 as i64) < 3) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_55f0);
            }
        }
    }

    // Cheer handling.
    let out_a: u32 = 0x1000;
    let out_b: u32 = 0x1000;
    let state0 = crowd_read(c, voice, |i| i.state);
    if state0 != 0 {
        let s0_full = with_stack(c, 0x10, |c, scratch| -> R<u64> {
            wr32(c, scratch.wrapping_add(4), 0x1000);
            wr32(c, scratch, 0x1000);
            let viewport = crowd_read(c, voice, |i| i.id_word);
            let sys = sys_ptr(c);
            gvcall(
                c,
                sys,
                SYS_VPTR,
                GET_TRICK_POWER_LEVEL_SLOT,
                &[viewport, scratch, scratch.wrapping_add(4)],
            )?;
            Ok(c.g[V0][0])
        })?;
        let s0_low = s0_full as u32;
        if s0_low == 1 || s0_low == 2 {
            crowd(c, voice).reaction = s0_low;
        }
        let state_after = crowd_read(c, voice, |i| i.state);
        if state_after == 1 && s0_full != 3 {
            gcall(c, CROWD_AUDIO_INSTANCE_STOP_SOUND, [voice])?;
            let sys = sys_ptr(c);
            let list = s0_low
                .wrapping_mul(0x54)
                .wrapping_add(sys)
                .wrapping_add(0x4c);
            // The list is the `anticipate` `tCrowdEventData` of the audio system.
            c.peek_at(&[list], |c| {
                gcall(c, CROWD_AUDIO_PICK_RANDOM_SAMPLE, [list])
            })?;
            let sample_full = c.g[V0][0];
            if sample_full != 0 {
                let sys = sys_ptr(c);
                let bank = crowd_read(c, voice, |i| i.handle);
                let sample_arg = sample_full as u32;
                gcall(c, MIDIBANKS_PUSH_PLAY_PARAMS, [sys, bank, sample_arg])?;
                let sys = sys_ptr(c);
                let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
                let bm = mgr.wrapping_add(BM_OFFSET);
                let inst = opts_inst(c, bm);
                set_position(c, bm, inst, voice.wrapping_add(V_CROWD_POS));
                let prod = best.wrapping_mul(out_b as i32);
                let base_vol = ((prod as u32 as i32) >> 12) as u32;
                let base_ptr = opts(c, bm, |a| a.opts_base_vol);
                wr32(c, base_ptr.wrapping_add(inst.wrapping_mul(4)), base_vol);
                clamp_write_play_vol(c, bm);
                let sys = sys_ptr(c);
                let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
                let bm = mgr.wrapping_add(BM_OFFSET);
                let vol_ctrl_arr = opts(c, bm, |a| a.opts_vol_control);
                let voice_vol_ctrl = crowd_read(c, voice, |i| i.vol_control);
                wr32(
                    c,
                    vol_ctrl_arr.wrapping_add(inst.wrapping_mul(4)),
                    voice_vol_ctrl,
                );
                let ext_vol = opts(c, bm, |a| a.opts_external_vol);
                wr32(c, ext_vol.wrapping_add(inst.wrapping_mul(4)), 1);
                let viewport_arr = opts(c, bm, |a| a.opts_viewport);
                let viewport = crowd_read(c, voice, |i| i.id_word);
                wr32(c, viewport_arr.wrapping_add(inst.wrapping_mul(4)), viewport);
                let sys = sys_ptr(c);
                gcall(c, MIDIBANKS_PLAY, [sys])?;
                let play_full = c.g[V0][0];
                crowd(c, voice).cheer_handle = play_full as u32;
                if (play_full as i64) < 0 {
                    return finish_update(c, voice, best, mean);
                }
                crowd(c, voice).state = 2;
            }
        }
    }

    let handle = crowd_read(c, voice, |i| i.cheer_handle) as i32;
    if handle < 0 {
        return finish_update(c, voice, best, mean);
    }
    let sys = sys_ptr(c);
    let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
    let bm = mgr.wrapping_add(BM_OFFSET);
    gcall(c, BANK_MONITOR_FIND_INSTANCE, [bm, handle as u32, 2])?;
    let inst_full = c.g[V0][0];
    if inst_full != 0 {
        let inst_ptr = inst_full as u32;
        let state_now = crowd_read(c, voice, |i| i.state);
        let vol = if state_now != 2 {
            best as u32
        } else {
            gcall(c, BANK_MONITOR_INSTANCE_SET_PITCH, [inst_ptr, out_a])?;
            let prod = best.wrapping_mul(out_b as i32);
            ((prod as u32 as i32) >> 12) as u32
        };
        c.object::<BankMonitorInstance>(inst_ptr).volume = vol;
    } else {
        gcall(c, CROWD_AUDIO_INSTANCE_STOP_SOUND, [voice])?;
        crowd(c, voice).reaction = 0;
    }
    finish_update(c, voice, best, mean)
}

// --- Register adapter. -------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_update_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_update_instance(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002a_4e88,
    a_crowd_audio_update_instance,
    "CrowdAudio_UpdateInstance",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, fill};
    use crate::sound_state::adopt_stale;
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2330;
    const MAGIC: u32 = 0x5e20_0024;

    const CFG: u32 = DATA + 0x10000;
    const FIND_CTR: u32 = CFG + 0x00;
    const PICK_CTR: u32 = CFG + 0x04;
    const TRICK_CTR: u32 = CFG + 0x08;
    const PLAY_CTR: u32 = CFG + 0x0c;
    const JOURNAL_OUT_A: u32 = CFG + 0x14;
    const JOURNAL_OUT_B: u32 = CFG + 0x18;
    const CFG_VOICE: u32 = CFG + 0x20;
    const CFG_MUTATE_STATE: u32 = CFG + 0x24;
    const CFG_FIND_MUTATE_STATE: u32 = CFG + 0x28;
    const SCRIPT_TRICK: u32 = CFG + 0x100;
    const SCRIPT_FIND: u32 = CFG + 0x140;
    const SCRIPT_PICK: u32 = CFG + 0x180;
    const SCRIPT_PLAY: u32 = CFG + 0x1c0;

    const VOICE: u32 = DATA + 0x11000;
    const POS: u32 = DATA + 0x12000;
    const SYS: u32 = DATA + 0x13000;
    const MGR: u32 = DATA + 0x14000;
    const INST: u32 = DATA + 0x15000;
    const MCURRENT: u32 = DATA + 0x16000;
    const MPOSSTATIC: u32 = DATA + 0x16100;
    const MBASEVOL: u32 = DATA + 0x16110;
    const MVOLCTRL: u32 = DATA + 0x16120;
    const MPTR: u32 = DATA + 0x16130;
    const MVIEWPORT: u32 = DATA + 0x16140;
    const MVANISH: u32 = DATA + 0x16150;
    const MRADIUS: u32 = DATA + 0x16160;
    const MDELAY: u32 = DATA + 0x16170;
    const MEXTVOL: u32 = DATA + 0x161c0;
    const MMAPMAX: u32 = DATA + 0x161d0;
    const MCLOSE: u32 = DATA + 0x161e0;
    const MPAN: u32 = DATA + 0x161f0;
    const MSIDE: u32 = DATA + 0x16200;
    const MBANK: u32 = DATA + 0x16210;
    const MPATCH: u32 = DATA + 0x16220;
    const MMIDIBANKS: u32 = DATA + 0x16230;
    const VTABLE: u32 = DATA + 0x16300;
    const SAMPLE: u32 = DATA + 0x16400;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn next_script(c: &mut Cpu, ctr: u32, script: u32) -> u64 {
        let n = c.bus.read32(ctr);
        c.bus.write32(ctr, n.wrapping_add(1));
        c.bus.read64(script.wrapping_add((n & 7) * 8))
    }

    fn fake_002ad550(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002ad550),
                ssx3_ee::s08::f_002ad550__generated,
            );
        }
        let v = next_script(c, FIND_CTR, SCRIPT_FIND);
        c.g[V0][0] = v;
        let mode = c.g[A2][0] as u32;
        if mode == 2 {
            let m = c.bus.read32(CFG + CFG_FIND_MUTATE_STATE);
            if m != 0 {
                let voice = c.bus.read32(CFG + CFG_VOICE);
                if voice != 0 {
                    // A callee changing the instance: only the live value on the
                    // typed side, only RAM on the generated side.
                    if let Some(obj) = c.live_object::<CrowdInstance>(voice) {
                        obj.state = m;
                    } else {
                        c.sw(voice.wrapping_add(V_CHEER_STATE), m as u64);
                    }
                }
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_00416210(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00416210),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let val = (c.g[A1][0] as u32) as u8;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        c.g[V0][0] = dst as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002906b8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002906b8),
                ssx3_ee::s07::f_002906b8__generated,
            );
        }
        let sys = c.g[A0][0] as u32;
        let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
        let inst = rd32(c, mgr.wrapping_add(MGR_INST)).wrapping_sub(1);
        wr32(c, mgr.wrapping_add(MGR_INST), inst);
        c.g[V0][0] = sx(0x1000u32.wrapping_add(inst));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a6848(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002a6848),
                ssx3_ee::s08::f_002a6848__generated,
            );
        }
        let voice = c.g[A0][0] as u32;
        let lim = FpuF32(0x3e80_0000);
        // The stop is a typed function now: on a live instance it changes only the
        // typed values; on the generated side only RAM.
        if let Some(obj) = c.live_object::<CrowdInstance>(voice) {
            if lim.lt(FpuF32(obj.volume)) {
                obj.volume = lim.0;
            }
            obj.state = 0;
            if (obj.cheer_handle as i32) >= 0 {
                obj.cheer_handle = 0xffff_ffff;
            }
        } else {
            let cur = FpuF32(c.bus.read32(voice.wrapping_add(V_CHEER_TIME_LEFT)));
            if lim.lt(cur) {
                c.sw(voice.wrapping_add(V_CHEER_TIME_LEFT), lim.0 as u64);
            }
            c.sw(voice.wrapping_add(V_CHEER_STATE), 0);
            let handle = c.lw(voice.wrapping_add(V_CHEER_HANDLE)) as i32;
            if handle >= 0 {
                c.sw(voice.wrapping_add(V_CHEER_HANDLE), 0xffff_ffffu32 as u64);
            }
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a4ca0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002a4ca0),
                ssx3_ee::s08::f_002a4ca0__generated,
            );
        }
        let v = next_script(c, PICK_CTR, SCRIPT_PICK);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a8450(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002a8450),
                ssx3_ee::s08::f_002a8450__generated,
            );
        }
        let sys = c.g[A0][0] as u32;
        let bank = c.g[A1][0] as u32;
        let sample = c.g[A2][0] as u32;
        let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
        let bm = mgr.wrapping_add(BM_OFFSET);
        let inst = rd32(c, bm.wrapping_add(BM_INST)).wrapping_add(1);
        wr32(c, bm.wrapping_add(BM_INST), inst);
        let current_ptr = rd32(c, bm.wrapping_add(BM_CURRENT));
        let cur = current_ptr.wrapping_add(inst.wrapping_mul(PLAY_OPTS_SIZE));
        copy_bytes(c, bm.wrapping_add(BM_DEFAULT), cur, PLAY_OPTS_SIZE);
        wr32(
            c,
            bm.wrapping_add(BM_POSITION)
                .wrapping_add(inst.wrapping_mul(4)),
            0,
        );
        let pos_static = rd32(c, bm.wrapping_add(BM_POS_STATIC));
        wr32(c, pos_static.wrapping_add(inst.wrapping_mul(4)), 0);
        let base_ptr = rd32(c, bm.wrapping_add(BM_BASE_VOL));
        let default_vol = c.lb(cur) as i32 as u32;
        wr32(c, base_ptr.wrapping_add(inst.wrapping_mul(4)), default_vol);
        let vol_ctrl = rd32(c, bm.wrapping_add(BM_VOL_CONTROL));
        wr32(c, vol_ctrl.wrapping_add(inst.wrapping_mul(4)), 0);
        let callback = bm
            .wrapping_add(BM_CALLBACK)
            .wrapping_add(inst.wrapping_mul(8));
        for i in 0..8u32 {
            c.bus.write8(callback.wrapping_add(i), 0);
        }
        let ptr_arr = rd32(c, bm.wrapping_add(BM_PTR));
        wr32(c, ptr_arr.wrapping_add(inst.wrapping_mul(4)), 0);
        let view = rd32(c, bm.wrapping_add(BM_VIEWPORT));
        wr32(c, view.wrapping_add(inst.wrapping_mul(4)), 0);
        let vanish = rd32(c, bm.wrapping_add(BM_VANISH));
        wr32(c, vanish.wrapping_add(inst.wrapping_mul(4)), 0);
        let radius = rd32(c, bm.wrapping_add(BM_RADIUS));
        wr32(c, radius.wrapping_add(inst.wrapping_mul(4)), 0);
        let delay_ptr = rd32(c, bm.wrapping_add(BM_DELAY));
        let delay = delay_ptr.wrapping_add(inst.wrapping_mul(DELAY_SIZE));
        wr32(c, delay.wrapping_add(4), 0);
        wr32(c, delay, 100);
        wr32(c, delay.wrapping_add(8), 90);
        wr32(c, delay.wrapping_add(0xc), 50);
        let ext = rd32(c, bm.wrapping_add(BM_EXTERNAL_VOL));
        wr32(c, ext.wrapping_add(inst.wrapping_mul(4)), 0);
        let pan = rd32(c, bm.wrapping_add(BM_TWO_PLAYER_PAN));
        wr32(c, pan.wrapping_add(inst.wrapping_mul(4)), 0);
        let side = rd32(c, bm.wrapping_add(BM_TWO_PLAYER_SIDE));
        wr32(c, side.wrapping_add(inst.wrapping_mul(4)), 0);
        let map = rd32(c, bm.wrapping_add(BM_MAP_TO_MAX_VOL));
        wr32(c, map.wrapping_add(inst.wrapping_mul(4)), 0x7f);
        let close = rd32(c, bm.wrapping_add(BM_CLOSE_ON_END));
        wr32(c, close.wrapping_add(inst.wrapping_mul(4)), 1);
        let midi = rd32(c, sys.wrapping_add(SYS_MIDI_BANKS));
        let entry = midi.wrapping_add(inst.wrapping_mul(8));
        wr32(c, entry, bank);
        wr32(c, entry.wrapping_add(4), sample);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a86b8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002a86b8),
                ssx3_ee::s08::f_002a86b8__generated,
            );
        }
        let sys = c.g[A0][0] as u32;
        let mgr = rd32(c, sys.wrapping_add(SYS_BANK_MANAGER));
        let inst = rd32(c, mgr.wrapping_add(MGR_INST)).wrapping_sub(1);
        wr32(c, mgr.wrapping_add(MGR_INST), inst);
        let v = next_script(c, PLAY_CTR, SCRIPT_PLAY);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002abe78(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002abe78),
                ssx3_ee::s08::f_002abe78__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_00290fd0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00290fd0),
                ssx3_ee::s07::f_00290fd0__generated,
            );
        }
        let out_a = c.g[A2][0] as u32;
        let out_b = c.g[A3][0] as u32;
        let va = c.bus.read32(out_a);
        let vb = c.bus.read32(out_b);
        c.bus.write32(CFG + JOURNAL_OUT_A, va);
        c.bus.write32(CFG + JOURNAL_OUT_B, vb);
        let v = next_script(c, TRICK_CTR, SCRIPT_TRICK);
        c.g[V0][0] = v;
        let m = c.bus.read32(CFG + CFG_MUTATE_STATE);
        if m != 0 {
            let voice = c.bus.read32(CFG + CFG_VOICE);
            if voice != 0 {
                if let Some(obj) = c.live_object::<CrowdInstance>(voice) {
                    obj.state = m;
                } else {
                    c.sw(voice.wrapping_add(V_CHEER_STATE), m as u64);
                }
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD550),
                fake_002ad550,
                prev_cell(fake_002ad550),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_00416210,
                prev_cell(fake_00416210),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_002906b8,
                prev_cell(fake_002906b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A6848),
                fake_002a6848,
                prev_cell(fake_002a6848),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A4CA0),
                fake_002a4ca0,
                prev_cell(fake_002a4ca0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A8450),
                fake_002a8450,
                prev_cell(fake_002a8450),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A86B8),
                fake_002a86b8,
                prev_cell(fake_002a86b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ABE78),
                fake_002abe78,
                prev_cell(fake_002abe78),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00290FD0),
                fake_00290fd0,
                prev_cell(fake_00290fd0),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2a4e88, 0);
        c.pc = 0x002a_4e88;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.g[A0][0] = sx(VOICE);
        arm(c);
        // cCrowdSys::LoopPitchCallback pointer-to-member record (real .data words).
        c.bus.write32(0x004a_3700, 0xffff_0000);
        c.bus.write32(0x004a_3704, 0x002a_77a8);
        c.bus.write32(GAME_GP + SND_SYSTEM_GP, SYS);
        c.bus.write32(SYS + SYS_BANK_MANAGER, MGR);
        c.bus.write32(SYS + SYS_BANK, MBANK);
        c.bus.write32(SYS + SYS_PATCH, MPATCH);
        c.bus.write32(SYS + SYS_VPTR, VTABLE);
        c.bus.write32(SYS + SYS_MIDI_BANKS, MMIDIBANKS);
        let delta: i16 = match seed % 4 {
            0 | 1 => 0,
            2 => -8,
            _ => 0x10,
        };
        c.bus.write16(VTABLE + 0x10, delta as u16);
        c.bus.write32(VTABLE + 0x14, 0x0029_0fd0);

        fill(c, &mut r, MGR, 0x300 / 4);
        let bm = MGR + BM_OFFSET;
        put32(c, bm + BM_INST, seed % 3);
        put32(c, bm + BM_CURRENT, MCURRENT);
        put32(c, bm + BM_POS_STATIC, MPOSSTATIC);
        put32(c, bm + BM_BASE_VOL, MBASEVOL);
        put32(c, bm + BM_VOL_CONTROL, MVOLCTRL);
        put32(c, bm + BM_PTR, MPTR);
        put32(c, bm + BM_VIEWPORT, MVIEWPORT);
        put32(c, bm + BM_VANISH, MVANISH);
        put32(c, bm + BM_RADIUS, MRADIUS);
        put32(c, bm + BM_DELAY, MDELAY);
        put32(c, bm + BM_EXTERNAL_VOL, MEXTVOL);
        put32(c, bm + BM_MAP_TO_MAX_VOL, MMAPMAX);
        put32(c, bm + BM_CLOSE_ON_END, MCLOSE);
        put32(c, bm + BM_TWO_PLAYER_PAN, MPAN);
        put32(c, bm + BM_TWO_PLAYER_SIDE, MSIDE);
        fill(c, &mut r, MCURRENT, 4 * PLAY_OPTS_SIZE / 4);
        fill(c, &mut r, MPOSSTATIC, 4);
        fill(c, &mut r, MBASEVOL, 4);
        fill(c, &mut r, MVOLCTRL, 4);
        fill(c, &mut r, MPTR, 4);
        fill(c, &mut r, MVIEWPORT, 4);
        fill(c, &mut r, MVANISH, 4);
        fill(c, &mut r, MRADIUS, 4);
        fill(c, &mut r, MDELAY, 4 * DELAY_SIZE / 4);
        fill(c, &mut r, MEXTVOL, 4);
        fill(c, &mut r, MMAPMAX, 4);
        fill(c, &mut r, MCLOSE, 4);
        fill(c, &mut r, MPAN, 4);
        fill(c, &mut r, MSIDE, 4);
        fill(c, &mut r, MBANK, 4);
        fill(c, &mut r, MPATCH, 4);
        fill(c, &mut r, MMIDIBANKS, 8);
        fill(c, &mut r, INST, 4 * 0xc0 / 4);
        fill(c, &mut r, POS, 16 * 16 / 4);
        for i in 0..16u32 {
            for k in 0..4u32 {
                c.bus.write32(POS + 16 * i + 4 * k, r.edge_f32());
            }
        }
        fill(c, &mut r, VOICE, 0x190 / 4);
        for i in 0..3u32 {
            let g = VOICE + V_GROUPS + V_GROUP_SIZE * i;
            put32(c, g + V_GROUP_SAMPLE_ID, 100 + i + (seed % 7));
            let handle: i32 = if (seed / 7 + i) % 2 == 0 {
                -1 - (r.next_u32() % 3) as i32
            } else {
                (r.next_u32() % 0x1000) as i32
            };
            put32(c, g + V_GROUP_HANDLE, handle as u32);
            let cnt = if (seed / 11 + i) % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 4
            };
            put32(c, g + V_GROUP_NUM_OBJECTS, cnt);
            for k in 0..4u32 {
                c.bus.write32(g + V_GROUP_POS + 4 * k, r.edge_f32());
            }
            put32(c, g + V_GROUP_INDEX, i);
        }
        put32(c, VOICE + V_VIEWPORT, r.next_u32());
        put32(c, VOICE + V_CROWD_BANK, r.next_u32() % 0x1000);
        let mode: u32 = match (seed / 3) % 4 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3,
        };
        put32(c, VOICE + V_MODE, mode);
        put32(c, VOICE + V_CHEER_STATE, (seed / 5) % 4);
        let initial_handle: i32 = if seed % 2 == 0 {
            -1 - (r.next_u32() % 4) as i32
        } else {
            (r.next_u32() % 0x40) as i32
        };
        put32(c, VOICE + V_CHEER_HANDLE, initial_handle as u32);
        put32(c, VOICE + V_VOL_CONTROL, SAMPLE);
        put32(c, VOICE + 0x184, r.next_u32());
        let cheer_time: u32 = match seed % 4 {
            0 => 0,
            1 => 0x3e80_0000,
            2 => 0x3f00_0000,
            _ => r.edge_f32(),
        };
        put32(c, VOICE + V_CHEER_TIME_LEFT, cheer_time);
        put32(c, VOICE + V_CURRENT_CHEER, r.next_u32());

        let shape = seed % 41;
        let mut active = [false; 15];
        let count: i32;
        if shape == 0 {
            count = 0;
        } else if shape == 1 {
            count = -1;
            active[0] = true;
        } else if shape == 2 {
            count = 1;
        } else {
            let active_n: u32 = match ((shape - 3) % 9) as u32 {
                0 => 1,
                1 => 2,
                2 => 3,
                3 => 4,
                4 => 5,
                5 => 6,
                6 => 8,
                7 => 12,
                _ => 15,
            };
            count = active_n as i32;
            let lead: u32 = if active_n <= 7 {
                ((seed / 7) % 2) as u32
            } else {
                0
            };
            let spacing: u32 = if active_n <= 7 { 2 } else { 1 };
            for j in 0..active_n {
                let p = lead + j * spacing;
                active[p as usize] = true;
            }
        }
        put32(c, VOICE + V_COUNT, count as u32);
        for i in 0..15u32 {
            let slot = VOICE + V_SLOTS + V_SLOT_SIZE * i;
            let grp_ptr = VOICE + V_GROUPS + V_GROUP_SIZE * ((i + seed % 3) % 3);
            let pos_ptr = if active[i as usize] { POS + 16 * i } else { 0 };
            let loud: u32 = if active[i as usize] {
                match (seed + i) % 8 {
                    0 => (-10i32) as u32,
                    1 => 0,
                    2 => 1 + (seed + i) % 20,
                    3 => 30 + (seed + i) % 30,
                    4 => 60 + (seed + i) % 30,
                    5 => 90 + (seed + i) % 30,
                    6 => 126,
                    _ => 127 + (seed + i) % 90,
                }
            } else {
                r.next_u32() % 200
            };
            put32(c, slot + SLOT_POS, pos_ptr);
            put32(c, slot + SLOT_LOUDNESS, loud);
            put32(c, slot + SLOT_GROUP, grp_ptr);
        }

        put32(c, CFG + FIND_CTR, 0);
        put32(c, CFG + PICK_CTR, 0);
        put32(c, CFG + TRICK_CTR, 0);
        put32(c, CFG + PLAY_CTR, 0);
        put32(c, CFG + JOURNAL_OUT_A, 0);
        put32(c, CFG + JOURNAL_OUT_B, 0);
        put32(c, CFG + CFG_VOICE, VOICE);
        put32(
            c,
            CFG + CFG_MUTATE_STATE,
            if seed % 11 == 0 { 2 } else { 0 },
        );
        put32(
            c,
            CFG + CFG_FIND_MUTATE_STATE,
            if seed % 19 == 0 { 2 } else { 0 },
        );
        for i in 0..8u32 {
            let mut find_val: u64 = if ((seed + i) % 2) == 0 {
                (INST + (i % 4) * 0xc0) as u64
            } else {
                0
            };
            if seed % 53 == 0 && i == 0 {
                find_val = 0x0000_0001_0000_0000;
            }
            c.bus.write64(SCRIPT_FIND + 8 * i, find_val);
            let pick_val: u64 = if seed % 2 == 0 {
                (SAMPLE + (i % 8) * 4) as u64
            } else {
                0
            };
            c.bus.write64(SCRIPT_PICK + 8 * i, pick_val);
            let mut trick_val: u64 = ((seed / 2) % 4) as u64;
            if seed % 47 == 0 {
                trick_val = 0x0000_0001_0000_0003;
            } else if seed % 59 == 0 {
                trick_val = 0x0000_0001_0000_0001;
            }
            c.bus.write64(SCRIPT_TRICK + 8 * i, trick_val);
            let play_val: u64 = if (seed / 3) % 2 == 0 {
                if (seed / 17) % 2 == 0 {
                    0xffff_ffff_ffff_ffff
                } else {
                    0xffff_ffff_0000_0005
                }
            } else if (seed / 19) % 2 == 0 {
                (0x100 + i) as u64
            } else {
                0x0000_0001_0000_0005
            };
            c.bus.write64(SCRIPT_PLAY + 8 * i, play_val);
        }
    }

    // The crowd instance and the bank slots that `FindInstance` answers are live.
    fn old_update_instance(c: &mut Cpu) {
        c.release_object(VOICE);
        for i in 0..4 {
            c.release_object(INST + 0xc0 * i);
        }
        ssx3_ee::s08::f_002a4e88__generated(c);
    }

    // Branches reached by the fixture across seeds: count == 0 (early return), negative count,
    // all-null slots (15-slot scan give-up), count 1..15 with leading nulls and gaps, mode
    // 0/1/2/3 (mode 1 single loop vs 3-group loop, mode >= 2 per-loop average), negative/best
    // vs quiet/loud bonuses, chanDist vs loudness, single/group handle negative vs >= 0,
    // FindInstance zero (new ambient voice with memset + SFX_End) vs non-zero (existing voice
    // volume), clamp below 0 / 0..126 / >= 127, cheer state 0/1/2/3, GetTrickPowerLevel
    // result 0/1/2/3 and full 64-bit high-word results (1, 3), StopSound + PickRandomSample
    // zero/non-zero, MIDIBanks_PushPlayParams, PlayMidi negative (both full -1 and high-word
    // negative) and positive (including high-word positive), handle phase handle < 0,
    // FindInstance zero (StopSound + clear current cheer) vs non-zero with state 2 (SetPitch)
    // vs other state, and both vtable this-deltas (0, negative, positive).
    #[test]
    fn crowd_audio_update_instance_boundary() {
        fakes::boundary(
            old_update_instance,
            a_crowd_audio_update_instance,
            240,
            &|c, seed| {
                setup(c, seed);
                adopt_all(c);
            },
        );
    }

    fn adopt_all(c: &mut Cpu) {
        adopt_stale::<CrowdInstance>(c, VOICE);
        for i in 0..4 {
            adopt_stale::<BankMonitorInstance>(c, INST + 0xc0 * i);
        }
    }

    /// Fewer sources than the instance counts: the scan takes the count, the handle and the
    /// word after them for a sixteenth.
    #[test]
    fn a_count_above_the_sources_reads_the_words_after_them() {
        fakes::boundary(
            old_update_instance,
            a_crowd_audio_update_instance,
            96,
            &|c, seed| {
                setup(c, seed);
                let used = (0..15u32)
                    .filter(|i| c.bus.read32(VOICE + V_SLOTS + V_SLOT_SIZE * i) != 0)
                    .count() as u32;
                put32(c, VOICE + V_COUNT, used + 1);
                put32(c, VOICE + V_COUNT + 4, 60 + seed);
                put32(c, VOICE + V_COUNT + 8, VOICE + V_GROUPS);
                adopt_all(c);
            },
        );
    }

    #[test]
    #[should_panic(expected = "a record for channel 3")]
    fn a_record_for_a_fourth_channel_halts() {
        crate::driver_fakes::run_typed(0x002a_4e88, a_crowd_audio_update_instance, |c, _, _| {
            setup(c, 3);
            for i in 0..3 {
                put32(c, VOICE + V_GROUPS + V_GROUP_SIZE * i + V_GROUP_INDEX, 3);
            }
        });
    }
}

//! `soundsys_20` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-20`): the
//! rider-collision speech dispatcher, the rail-glide surface-loop program, the trick-points
//! tick and the INI whitespace skipper.
//!
//! The audio system is a typed object (`ssx3_game_base::audio::SsxAudio`): its named fields (the
//! points tick, the glide levels, the bank and patch tables, the play options and the bank
//! manager's counters, which the push block reaches through the manager pointer by offset:
//! [`mgr_word`]/[`opts_word`]) are read and written through `read_audio`/`with_audio`; the vptrs,
//! the virtual-base pointers and the play options' default block stay guest bytes. Riders, the
//! speech system, the heap tables the push block fills, the parser cursor and the
//! `.rodata`/`.data` constants stay in guest RAM. Calls to every other function stay
//! `gcall`/`call_words` by address (including the virtual rider slots and the same-unit
//! parsers) so the call logs match the old bodies.
//!
//! Floats: `SSXAudioSystem_CalcSurfaceLoopGroup2` uses [`FpuF32`] in the twin's operation order
//! (threshold compare, `1 - (a + b)`, slow scale, `abs`, quarter-way smoothing and the curve
//! conversion/4096 pitch scale). Its two `.rodata` curves are copied with the old unaligned
//! `ldl`/`ldr` pairs into the old 0xb0-byte scratch frame (two 0x28-byte buffers lent to the
//! two `Audio_EvalCurve5` calls; the scratch is not read back by typed code). The remaining
//! functions do no floating-point arithmetic (the finish-time compares use `FpuF32` total
//! order).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from the
//! lent curve buffers), the stale argument registers the old bodies leave behind for callees
//! that do not read them, and the `v0` leftovers of void functions. Kernel services: none (the
//! SND lock calls remain guest calls by address).

use crate::abi::{arg, arg64};
use crate::board_loops::LoopOutput;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, BANK_MONITOR, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
    with_audio_base,
};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::scratch;
use ssx3_game_base::script_engine::{read_script_engine, script_engine};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// SSXAudioSystem_SpeechRiderCollision.
const IS_SPEECH_VOLUME_ON: u32 = 0x0029_f0a0;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const RIDER_GET_CHEAT_IDENTITY: u32 = 0x0012_3168;
const RIDER_GET_IDENTITY: u32 = 0x0012_3128;
const FIND_RIDER: u32 = 0x0028_5d98;
const PLAY_RIDER_GRUNT: u32 = 0x0029_f660;
const SPEECH_IS_INSTANCE_READY: u32 = 0x002b_0e28;
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const GET_RIDER_SPEECH_MASK: u32 = 0x0029_f330;
const GET_RIDER_RIVALRY: u32 = 0x002a_1820;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const SPCH_MAKE_KEY: u32 = 0x003d_8008;

// SSXAudioSystem_CalcSurfaceLoopGroup2.
const AUDIO_EVAL_CURVE5: u32 = 0x0029_0b58;

// SSXAudioSystem_PlayTrickPointsTick.
const SND_LOCK: u32 = 0x003b_58a0;
const SND_IS_HANDLE_DONE: u32 = 0x003b_8ab8;
const SND_UNLOCK: u32 = 0x003b_58d8;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const MEMSET: u32 = 0x0041_6210;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;

// IniParser_SkipWhitespace.
const INI_PARSER_SKIP_COMMENT: u32 = 0x002a_79c8;
const INI_PARSER_GET_CHAR: u32 = 0x002a_78e0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `SSXAudioSystem` fields used by the speech collision and trick-points tick (the virtual-base
/// pointers `+0x0` and `+0x118` are typed words: [`audio_vbase`]).
#[cfg(test)]
const SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const SYS_SOUND_ROOT: u32 = 0x118;
const SYS_SPEECH: u32 = 0x5560;
#[cfg(test)]
const SYS_POINTS_LAST: u32 = 0x5fa8;
#[cfg(test)]
const SYS_POINTS_HANDLE: u32 = 0x5fac;

/// `Rider` / `cBeing`: the embedded controller object (`0x6c0`, not a named field) + its vtable
/// slots (position and is-computer).
const RIDER_OBJECT: u32 = 0x6c0;
const VT_GET_POSITION: u32 = 0x28;
const VT_IS_COMPUTER: u32 = 0x48;

/// Speech-collision globals relative to `gp`.
const GP_SPEECH_DISTANCE: u32 = 0x5e8;
const GP_SPEECH_POST_HOOK: u32 = 0x173c;

/// `SSXAudioSystem` level table and `.rodata` curves of `CalcSurfaceLoopGroup2`.
const SYS_LEVELS: u32 = 0x59b8;
const RAIL_VOLUME_CURVE: u32 = 0x0048_2c18;
const RAIL_BEND_CURVE: u32 = 0x0048_2c40;
const GP_SURFACE_THRESHOLD: u32 = 0x45bc;

/// `BankMonitor` push queue embedded at `track + 0x1d8`: count, 24-byte record template,
/// record/table pointers, inline memset area, delay entries and the remaining tables.
const MON_QUEUE: u32 = 0x1d8;
const MON_PUSH_COUNT: u32 = 0x1f4;
const MON_TEMPLATE: u32 = 0x1dc;
const MON_RECORDS: u32 = 0x20;
const MON_TABLE34: u32 = 0x34;
const MON_TABLE38: u32 = 0x38;
const MON_TABLE3C: u32 = 0x3c;
const MON_SLOTS: u32 = 0x40;
const MON_TABLE60: u32 = 0x60;
const MON_TABLE64: u32 = 0x64;
const MON_TABLE68: u32 = 0x68;
const MON_TABLE6C: u32 = 0x6c;
const MON_TABLE70: u32 = 0x70;
const MON_TABLE74: u32 = 0x74;
const MON_TABLE78: u32 = 0x78;
const MON_TABLE7C: u32 = 0x7c;
const MON_TABLE80: u32 = 0x80;
const MON_TABLE84: u32 = 0x84;
const MON_RECORD_SIZE: u32 = 0x18;

/// `IniParser` cursor pointer.
const INI_PARSER_CURSOR: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with the eight argument registers prepared as whole 64-bit words (`a0`..`a3`,
/// `t0`..`t3`; unlisted lanes zero) and return the whole 64-bit `v0`.
fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, reg) in REGS.into_iter().enumerate() {
        c.g[reg][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The gcc 2.9x virtual slot `{short delta; short; u32 fn}` at `vt + off`: adjusted `this`
/// (`base + delta`, sign-extended `lh`) and target address.
fn virtual_slot(c: &mut Cpu, vt: u32, base: u32, off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let target = rd32(c, vt.wrapping_add(off + 4));
    (base.wrapping_add(delta), target)
}

/// Copy one 0x28-byte curve with the old unaligned `ldl`/`ldr`/`sdl`/`sdr` moves. The registers
/// are the pitch curve's: the fourth doubleword stays in `v0`, which the evaluator leaves.
fn copy_curve(c: &mut Cpu, src: u32, dst: u32) {
    const REGS: [usize; 5] = [2, 3, 6, 2, 3];
    for (q, reg) in REGS.into_iter().enumerate() {
        let off = 8 * q as u32;
        c.ldl(reg, src.wrapping_add(off + 7));
        c.ldr(reg, src.wrapping_add(off));
        c.sdl(reg, dst.wrapping_add(off + 7));
        c.sdr(reg, dst.wrapping_add(off));
    }
}

/// A push-queue table store (`table[count] = value`, with a shift and optional extra offset),
/// re-reading the count and table base each time as the old inlined block does.
fn push_table(c: &mut Cpu, track: u32, sub: u32, table: u32, shift: u32, extra: u32, value: u32) {
    let idx = mgr_word(c, track, MON_PUSH_COUNT);
    let base = opts_word(c, sub, table);
    wr32(
        c,
        base.wrapping_add(idx.wrapping_shl(shift))
            .wrapping_add(extra),
        value,
    );
}

// --- The play-option and bank-manager words of the audio system. ------------------------------

/// A named word of the audio system that code reaches through a pointer to its bank manager (the
/// shared virtual base `cBankManager` at [`BANK_MANAGER`]): the play options' (`cSndPlayOpts`)
/// words, the monitor's counters and the bank table. The pushed-sound code addresses them as
/// `manager + off` or `options + off` with a runtime slot index, so they are picked by offset.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MgrWord {
    Inst,
    Current,
    Position(usize),
    PosStatic,
    BaseVol,
    VolControl,
    /// The `__delta` and `__index` halves of `opts_callback[i]`.
    CallbackHead(usize),
    /// The `__pfn` word of `opts_callback[i]`.
    CallbackPfn(usize),
    Ptr,
    Viewport,
    Vanish,
    Radius,
    Delay,
    ExternalVol,
    MapToMaxVol,
    CloseOnEnd,
    TwoPlayerPan,
    TwoPlayerSide,
    Counter,
    LastCounter,
    MaxBanks,
    Bank,
}

impl MgrWord {
    /// The word at `at`, an offset of the audio allocation, if a field of it is named there.
    pub(crate) fn at(at: u32) -> Option<MgrWord> {
        use MgrWord::*;
        if at & 3 != 0 {
            return None;
        }
        Some(match at {
            0x6e8c => Inst,
            0x6e90 => Current,
            0x6e94..=0x6ea3 => Position(((at - 0x6e94) / 4) as usize),
            0x6ea4 => PosStatic,
            0x6ea8 => BaseVol,
            0x6eac => VolControl,
            0x6eb0..=0x6ecf => {
                let (i, half) = (((at - 0x6eb0) / 8) as usize, (at - 0x6eb0) % 8);
                if half == 0 {
                    CallbackHead(i)
                } else {
                    CallbackPfn(i)
                }
            }
            0x6ed0 => Ptr,
            0x6ed4 => Viewport,
            0x6ed8 => Vanish,
            0x6edc => Radius,
            0x6ee0 => Delay,
            0x6ee4 => ExternalVol,
            0x6ee8 => MapToMaxVol,
            0x6eec => CloseOnEnd,
            0x6ef0 => TwoPlayerPan,
            0x6ef4 => TwoPlayerSide,
            0x6ef8 => Counter,
            0x6efc => LastCounter,
            0x7760 => MaxBanks,
            0x7764 => Bank,
            _ => return None,
        })
    }

    fn get(self, a: &SsxAudio) -> u32 {
        match self {
            MgrWord::Inst => a.opts_inst as u32,
            MgrWord::Current => a.opts_current,
            MgrWord::Position(i) => a.opts_position[i],
            MgrWord::PosStatic => a.opts_pos_static,
            MgrWord::BaseVol => a.opts_base_vol,
            MgrWord::VolControl => a.opts_vol_control,
            MgrWord::CallbackHead(i) => {
                let f = &a.opts_callback[i];
                u32::from(f.delta as u16) | (u32::from(f.index as u16) << 16)
            }
            MgrWord::CallbackPfn(i) => a.opts_callback[i].pfn,
            MgrWord::Ptr => a.opts_ptr,
            MgrWord::Viewport => a.opts_viewport,
            MgrWord::Vanish => a.opts_vanish,
            MgrWord::Radius => a.opts_radius,
            MgrWord::Delay => a.opts_delay,
            MgrWord::ExternalVol => a.opts_external_vol,
            MgrWord::MapToMaxVol => a.opts_map_to_max_vol,
            MgrWord::CloseOnEnd => a.opts_close_on_end,
            MgrWord::TwoPlayerPan => a.opts_two_player_pan,
            MgrWord::TwoPlayerSide => a.opts_two_player_side,
            MgrWord::Counter => a.monitor_counter as u32,
            MgrWord::LastCounter => a.monitor_last_counter as u32,
            MgrWord::MaxBanks => a.bank_manager_max_banks as u32,
            MgrWord::Bank => a.bank_manager_bank,
        }
    }

    fn set(self, a: &mut SsxAudio, v: u32) {
        match self {
            MgrWord::Inst => a.opts_inst = v as i32,
            MgrWord::Current => a.opts_current = v,
            MgrWord::Position(i) => a.opts_position[i] = v,
            MgrWord::PosStatic => a.opts_pos_static = v,
            MgrWord::BaseVol => a.opts_base_vol = v,
            MgrWord::VolControl => a.opts_vol_control = v,
            MgrWord::CallbackHead(i) => {
                a.opts_callback[i].delta = v as u16 as i16;
                a.opts_callback[i].index = (v >> 16) as u16 as i16;
            }
            MgrWord::CallbackPfn(i) => a.opts_callback[i].pfn = v,
            MgrWord::Ptr => a.opts_ptr = v,
            MgrWord::Viewport => a.opts_viewport = v,
            MgrWord::Vanish => a.opts_vanish = v,
            MgrWord::Radius => a.opts_radius = v,
            MgrWord::Delay => a.opts_delay = v,
            MgrWord::ExternalVol => a.opts_external_vol = v,
            MgrWord::MapToMaxVol => a.opts_map_to_max_vol = v,
            MgrWord::CloseOnEnd => a.opts_close_on_end = v,
            MgrWord::TwoPlayerPan => a.opts_two_player_pan = v,
            MgrWord::TwoPlayerSide => a.opts_two_player_side = v,
            MgrWord::Counter => a.monitor_counter = v as i32,
            MgrWord::LastCounter => a.monitor_last_counter = v as i32,
            MgrWord::MaxBanks => a.bank_manager_max_banks = v as i32,
            MgrWord::Bank => a.bank_manager_bank = v,
        }
    }
}

/// `*(manager + off)`: the word at `off` of the bank manager `mgr` (a pointer to the shared
/// virtual base). A named word is read from the typed audio system; any other word (the
/// templates, the vptrs) is a guest word.
pub(crate) fn mgr_word(c: &mut Cpu, mgr: u32, off: u32) -> u32 {
    match MgrWord::at(BANK_MANAGER.wrapping_add(off)) {
        Some(w) => read_audio_base(c, mgr, BANK_MANAGER, |a| w.get(a)),
        None => rd32(c, mgr.wrapping_add(off)),
    }
}

/// `*(manager + off) = v`: [`mgr_word`]'s store.
pub(crate) fn set_mgr_word(c: &mut Cpu, mgr: u32, off: u32, v: u32) {
    match MgrWord::at(BANK_MANAGER.wrapping_add(off)) {
        Some(w) => with_audio_base(c, mgr, BANK_MANAGER, |a| w.set(a, v)),
        None => wr32(c, mgr.wrapping_add(off), v),
    }
}

/// The play options (`cSndPlayOpts`) sit this far into the bank manager.
const OPTS_IN_MGR: u32 = BANK_MONITOR - BANK_MANAGER;

/// `*(options + off)`: a word of the play options `opts` (the manager's `+0x1d8`).
pub(crate) fn opts_word(c: &mut Cpu, opts: u32, off: u32) -> u32 {
    mgr_word(
        c,
        opts.wrapping_sub(OPTS_IN_MGR),
        OPTS_IN_MGR.wrapping_add(off),
    )
}

/// `*(u64*)(manager + off) = v` (unaligned): a pair of the named words, or the guest bytes when
/// the address is not word-aligned.
pub(crate) fn set_mgr_dword(c: &mut Cpu, mgr: u32, off: u32, v: u64) {
    if mgr.wrapping_add(off) & 3 != 0 {
        Addr(mgr.wrapping_add(off)).write_u64_unaligned(c, v);
        return;
    }
    set_mgr_word(c, mgr, off, v as u32);
    set_mgr_word(c, mgr, off.wrapping_add(4), (v >> 32) as u32);
}

/// `mLastGlide[index]` as float bits: the guest word at the same address past the array.
fn last_glide_bits(c: &mut Cpu, this: u32, index: u32) -> u32 {
    read_audio(c, this, |a| {
        a.last_glide.get(index as usize).map(|v| v.to_bits())
    })
    .unwrap_or_else(|| {
        rd32(
            c,
            this.wrapping_add(SYS_LEVELS)
                .wrapping_add(index.wrapping_shl(2)),
        )
    })
}

/// `mLastGlide[index] = bits`: the guest word past the array.
fn set_last_glide_bits(c: &mut Cpu, this: u32, index: u32, bits: u32) {
    let stored = with_audio(c, this, |a| match a.last_glide.get_mut(index as usize) {
        Some(v) => {
            *v = f32::from_bits(bits);
            true
        }
        None => false,
    });
    if !stored {
        wr32(
            c,
            this.wrapping_add(SYS_LEVELS)
                .wrapping_add(index.wrapping_shl(2)),
            bits,
        );
    }
}

// --- SSXAudioSystem_SpeechRiderCollision (0x2a0a30). ------------------------------------------

/// `void SSXAudioSystem_SpeechRiderCollision(SSXAudioSystem* self, Rider* attacker, Rider*
/// victim, int isBump, int isHardHit)` (0x2a0a30): the victim's grunt on a rider-on-rider hit,
/// plus the victim/attacker speech requests with their post hook when both flags are clear.
pub fn ssx_audio_system_speech_rider_collision(
    c: &mut Cpu,
    this64: u64,
    attacker: u64,
    victim: u64,
    arg_a3: u64,
    arg_t0: u64,
) -> R<()> {
    let this = this64 as u32;
    let atk = attacker as u32;
    let vic = victim as u32;
    let gp = c.g[GP][0] as u32;

    let on = call_words(c, IS_SPEECH_VOLUME_ON, &[this64, attacker, victim, arg_a3])?;
    if on == 0 {
        return Ok(());
    }
    // The script engine's `mPlayingNISList` must be 2.
    let engine = script_engine(c);
    if read_script_engine(c, engine, |e| e.playing_nis_list) != 2 {
        return Ok(());
    }
    if call_words(c, IS_REPLAY_PLAYING, &[this64, attacker, victim, arg_a3])? != 0 {
        return Ok(());
    }
    if call_words(
        c,
        RIDER_GET_CHEAT_IDENTITY,
        &[attacker, attacker, victim, arg_a3],
    )? != 0
    {
        return Ok(());
    }
    if call_words(
        c,
        RIDER_GET_CHEAT_IDENTITY,
        &[victim, attacker, victim, arg_a3],
    )? != 0
    {
        return Ok(());
    }
    let finish_a = FpuF32::from_f32(read_rider(c, atk, |x| x.finish_time));
    if FpuF32::ZERO.le(finish_a) {
        return Ok(());
    }
    let finish_b = FpuF32::from_f32(read_rider(c, vic, |x| x.finish_time));
    if FpuF32::ZERO.le(finish_b) {
        return Ok(());
    }

    // chkA: attacker is computer or not local.
    let base_a = atk.wrapping_add(RIDER_OBJECT);
    let vt_a = rd32(c, base_a);
    let (this_a, target_a) = virtual_slot(c, vt_a, base_a, VT_IS_COMPUTER);
    let comp_a = call_words(c, target_a, &[sx(this_a), sx(base_a), victim, arg_a3])?;
    let chk_a = if comp_a != 0 {
        true
    } else {
        read_rider(c, atk, |x| x.is_local) == 0
    };

    // chkB: victim is computer or not local; the vtable pointer is re-read after chkA.
    let base_b = vic.wrapping_add(RIDER_OBJECT);
    let vt_b = rd32(c, base_b);
    let (this_b, target_b) = virtual_slot(c, vt_b, base_b, VT_IS_COMPUTER);
    let comp_b = call_words(c, target_b, &[sx(this_b), sx(base_b), victim, arg_a3])?;
    let chk_b = if comp_b != 0 {
        true
    } else {
        read_rider(c, vic, |x| x.is_local) == 0
    };

    let focus = call_words(c, FIND_RIDER, &[this64, u64::MAX, victim, arg_a3])?;
    if chk_a && chk_b && attacker != focus && victim != focus {
        return Ok(());
    }

    call_words(c, PLAY_RIDER_GRUNT, &[this64, victim, 0, 1])?;
    let speech = sx(this.wrapping_add(SYS_SPEECH));
    if call_words(c, SPEECH_IS_INSTANCE_READY, &[speech, 0, 0, 1])? == 0 {
        return Ok(());
    }

    // Camera range checks: victim first, then attacker.
    let vt_v = rd32(c, base_b);
    let (pos_this_b, pos_target_b) = virtual_slot(c, vt_v, base_b, VT_GET_POSITION);
    let pos_b = call_words(c, pos_target_b, &[sx(pos_this_b), 0, 0, 1])?;
    c.f[12] = c.bus.read32(gp.wrapping_add(GP_SPEECH_DISTANCE));
    let range_b = call_words(c, FIND_VIEW_IN_RANGE, &[this64, pos_b, 0, 1])?;
    let ok_b = (range_b as u32 as i32) >= 0;

    let vt_a2 = rd32(c, base_a);
    let (pos_this_a, pos_target_a) = virtual_slot(c, vt_a2, base_a, VT_GET_POSITION);
    let pos_a = call_words(c, pos_target_a, &[sx(pos_this_a), pos_b, 0, 1])?;
    c.f[12] = c.bus.read32(gp.wrapping_add(GP_SPEECH_DISTANCE));
    let range_a = call_words(c, FIND_VIEW_IN_RANGE, &[this64, pos_a, 0, 1])?;
    let ok_a = (range_a as u32 as i32) >= 0;
    if !ok_b && !ok_a {
        return Ok(());
    }

    let mask_a = call_words(c, GET_RIDER_SPEECH_MASK, &[attacker, pos_a, 0, 1])?;
    let mask_b = call_words(c, GET_RIDER_SPEECH_MASK, &[victim, pos_a, 0, 1])?;
    if arg_t0 != 0 {
        return Ok(());
    }
    if arg_a3 != 0 {
        return Ok(());
    }

    let sel = call_words(c, GET_RIDER_RIVALRY, &[this64, attacker, victim, 1])?;
    if sel == 2 || sel == 1 {
        let event: u64 = if sel == 2 { 0x208f } else { 0x207e };
        let id_b = call_words(c, RIDER_GET_IDENTITY, &[victim, attacker, victim, 1])?;
        c.f[12] = 0;
        let accepted = call_words(
            c,
            SPEECH_SET_EVENT_CONTEXT,
            &[speech, 0, event, victim, id_b, 0, 0],
        )?;
        if accepted != 0 {
            let key = call_words(c, SPCH_MAKE_KEY, &[1, 0, event, victim])?;
            let post = rd32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK));
            call_words(c, post, &[key, 2, mask_b, 3])?;
            let id_a = call_words(c, RIDER_GET_IDENTITY, &[attacker, 2, mask_b, 3])?;
            c.f[12] = 0;
            let accepted2 = call_words(
                c,
                SPEECH_SET_EVENT_CONTEXT,
                &[speech, 0, 0x208a, attacker, id_a, 0, 0],
            )?;
            if accepted2 != 0 {
                let key2 = call_words(c, SPCH_MAKE_KEY, &[1, 0, 0x208a, attacker])?;
                let post2 = rd32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK));
                call_words(c, post2, &[key2, 2, mask_a, 3])?;
            }
        } else {
            let id_a = call_words(c, RIDER_GET_IDENTITY, &[attacker, 0, event, victim])?;
            c.f[12] = 0;
            let accepted2 = call_words(
                c,
                SPEECH_SET_EVENT_CONTEXT,
                &[speech, 0, 0x208a, attacker, id_a, 0, 0],
            )?;
            if accepted2 != 0 {
                let key2 = call_words(c, SPCH_MAKE_KEY, &[1, 0, 0x208a, attacker])?;
                let post2 = rd32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK));
                call_words(c, post2, &[key2, 2, mask_a, 3])?;
            }
        }
        return Ok(());
    }
    if sel != 0 {
        return Ok(());
    }

    // Neutral relation: victim says 0x2078, attacker 0x208e.
    let id_b = call_words(c, RIDER_GET_IDENTITY, &[victim, attacker, victim, 1])?;
    c.f[12] = 0;
    let accepted = call_words(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        &[speech, 0, 0x2078, victim, id_b, 0, 0],
    )?;
    let id_a = if accepted != 0 {
        let key = call_words(c, SPCH_MAKE_KEY, &[1, 0, 0x2078, victim])?;
        let post = rd32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK));
        call_words(c, post, &[key, 2, mask_b, 3])?;
        call_words(c, RIDER_GET_IDENTITY, &[attacker, 2, mask_b, 3])?
    } else {
        call_words(c, RIDER_GET_IDENTITY, &[attacker, 0, 0x2078, victim])?
    };
    c.f[12] = 0;
    let accepted2 = call_words(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        &[speech, 0, 0x208e, attacker, id_a, 0, 0],
    )?;
    if accepted2 != 0 {
        let key2 = call_words(c, SPCH_MAKE_KEY, &[1, 0, 0x208e, attacker])?;
        let post2 = rd32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK));
        call_words(c, post2, &[key2, 2, mask_a, 3])?;
    }
    Ok(())
}

// --- SSXAudioSystem_CalcSurfaceLoopGroup2 (0x293948). -----------------------------------------

/// `void SSXAudioSystem_CalcSurfaceLoopGroup2(SSXAudioSystem* self, Rider* rider, int* volume,
/// int* pitch)` (0x293948): the rail-glide level from pressure, edging/braking and speed, eased
/// a quarter of the way toward the previous gliding level when it moved by more than 0.1, then
/// mapped through the volume and bend curves (bend scaled by 4096).
pub fn ssx_audio_system_calc_surface_loop_group2(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    volume_out: u32,
    pitch_out: u32,
) -> R<()> {
    let mut out = LoopOutput::words(volume_out, pitch_out);
    surface_loop_group2(c, this, rider, &mut out)
}

/// The two curves lent to `Audio_EvalCurve5`: the volume curve at `+0`, the bend curve at
/// `+0x30` (the old frame's offsets).
const SURFACE_CURVES_BYTES: u32 = 0x60;

/// The body of [`ssx_audio_system_calc_surface_loop_group2`] over either kind of output.
pub(crate) fn surface_loop_group2(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    out: &mut LoopOutput<'_>,
) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let threshold = FpuF32(c.bus.read32(gp.wrapping_sub(GP_SURFACE_THRESHOLD)));
    let (braking, edging, speed, pressure) = read_rider(c, rider, |x| {
        (
            FpuF32::from_f32(x.audio_braking),
            FpuF32::from_f32(x.audio_edging),
            FpuF32::from_f32(x.audio_speed),
            FpuF32::from_f32(x.audio_pressure),
        )
    });
    let factor = FpuF32::ONE - (edging + braking);
    let slow = speed.lt(threshold);
    let mut level = pressure * factor;
    if slow {
        level = (level * speed) * FpuF32(0x4120_0000);
    }

    let base = rider.wrapping_add(RIDER_OBJECT);
    let vt = rd32(c, base);
    let (ai_this, ai_target) = virtual_slot(c, vt, base, 0x38);
    c.f[12] = speed.0;
    let [volume_out, pitch_out] = out.pointers();
    let index = call_words(
        c,
        ai_target,
        &[sx(ai_this), sx(base), volume_out, pitch_out],
    )? as u32;
    let prev = FpuF32(last_glide_bits(c, this, index));
    let diff = prev - level;
    let abs_diff = diff.abs();
    if threshold.lt(abs_diff) {
        if level.lt(prev) {
            level = prev - diff * FpuF32(0x3e80_0000);
        } else if prev.lt(level) {
            level = prev + (level - prev) * FpuF32(0x3e80_0000);
        }
    }

    scratch::lend(c, SURFACE_CURVES_BYTES, |c, frame| -> R<()> {
        copy_curve(c, RAIL_VOLUME_CURVE, frame);
        set_last_glide_bits(c, this, index, level.0);
        copy_curve(c, RAIL_BEND_CURVE, frame.wrapping_add(0x30));
        c.f[12] = level.0;
        call_words(c, AUDIO_EVAL_CURVE5, &[sx(frame)])?;
        let vol = FpuF32(c.f[0]).to_i32() as u32;
        out.set_volume(c, vol);
        c.f[12] = level.0;
        call_words(c, AUDIO_EVAL_CURVE5, &[sx(frame.wrapping_add(0x30))])?;
        let pitch = (FpuF32(c.f[0]) * FpuF32(0x4580_0000)).to_i32() as u32;
        out.set_pitch(c, pitch);
        Ok(())
    })
}

// --- SSXAudioSystem_PlayTrickPointsTick (0x29a7d8). -------------------------------------------

/// `void SSXAudioSystem_PlayTrickPointsTick(SSXAudioSystem* self, Rider* rider, int points)`
/// (0x29a7d8): for a local human's shown score, when `points % 100` wraps below the last value,
/// stop the old tick if still playing, push bank sound 0x4d through the bank-monitor queue and
/// play it, then remember the value (the no-wrap path only stores the value).
pub fn ssx_audio_system_play_trick_points_tick(
    c: &mut Cpu,
    this64: u64,
    rider64: u64,
    points64: u64,
) -> R<()> {
    let this = this64 as u32;
    let rider = rider64 as u32;
    if call_words(c, IS_REPLAY_PLAYING, &[this64, rider64, points64])? != 0 {
        return Ok(());
    }
    // The old test is `0 < local` on the sign-extended 64-bit load (nonzero).
    if !read_rider(c, rider, |x| x.is_human != 0 && x.is_local != 0) {
        return Ok(());
    }
    let rem = ((points64 as u32 as i32) % 0x64) as u32;
    let cur = sx(rem);
    let last = read_audio(c, this, |a| sx(a.points_last_value as u32));
    if (cur as i64) < (last as i64) {
        call_words(c, SND_LOCK, &[])?;
        let handle = read_audio(c, this, |a| sx(a.points_event_handle as u32));
        let done = call_words(c, SND_IS_HANDLE_DONE, &[handle])?;
        call_words(c, SND_UNLOCK, &[])?;
        if done == 0 {
            // `cMusicSys::_vb$10cStreamSys`, then `cStreamSys::_vb$12cBankManager`.
            let audio = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
            let base = vbase(c, audio);
            let handle2 = read_audio(c, this, |a| sx(a.points_event_handle as u32));
            c.f[12] = 0;
            call_words(
                c,
                BANK_MONITOR_STOP_HANDLE,
                &[sx(base.wrapping_add(MON_QUEUE)), handle2, 1],
            )?;
        }
        // `cBankSys::_vb$12cBankManager`.
        let track = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        let sub = track.wrapping_add(MON_QUEUE);
        let inst = mgr_word(c, track, MON_PUSH_COUNT).wrapping_add(1);
        set_mgr_word(c, track, MON_PUSH_COUNT, inst);
        let idx = mgr_word(c, track, MON_PUSH_COUNT);
        let records = opts_word(c, sub, MON_RECORDS);
        let slot = records.wrapping_add(idx.wrapping_mul(MON_RECORD_SIZE));
        let src = track.wrapping_add(MON_TEMPLATE);
        let w0 = Addr(src).read_u64_unaligned(c);
        let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
        let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
        Addr(slot).write_u64_unaligned(c, w0);
        Addr(slot.wrapping_add(8)).write_u64_unaligned(c, w1);
        Addr(slot.wrapping_add(16)).write_u64_unaligned(c, w2);
        let idx = mgr_word(c, track, MON_PUSH_COUNT);
        set_mgr_word(
            c,
            track,
            idx.wrapping_shl(2).wrapping_add(MON_PUSH_COUNT + 8),
            0,
        );
        push_table(c, track, sub, MON_TABLE34, 2, 0, 0);
        let idx = mgr_word(c, track, MON_PUSH_COUNT);
        let records = opts_word(c, sub, MON_RECORDS);
        let rec = records.wrapping_add(idx.wrapping_mul(MON_RECORD_SIZE));
        let vol = c.lb(rec) as u32;
        let base_vol = opts_word(c, sub, MON_TABLE38);
        wr32(c, base_vol.wrapping_add(idx.wrapping_shl(2)), vol);
        push_table(c, track, sub, MON_TABLE3C, 2, 0, 0);
        let idx = mgr_word(c, track, MON_PUSH_COUNT);
        let dest = sub
            .wrapping_add(idx.wrapping_shl(3))
            .wrapping_add(MON_SLOTS);
        // The slot is a callback of the play options (a named field): lent to the memset.
        c.lend_at(&[dest], |c| call_words(c, MEMSET, &[sx(dest), 0, 8]))?;
        push_table(c, track, sub, MON_TABLE60, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE64, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE68, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE6C, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE70, 4, 4, 0);
        push_table(c, track, sub, MON_TABLE70, 4, 0, 0x64);
        push_table(c, track, sub, MON_TABLE70, 4, 8, 0x5a);
        push_table(c, track, sub, MON_TABLE70, 4, 0xc, 0x32);
        push_table(c, track, sub, MON_TABLE74, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE80, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE84, 2, 0, 0);
        push_table(c, track, sub, MON_TABLE78, 2, 0, 0x7f);
        push_table(c, track, sub, MON_TABLE7C, 2, 0, 1);
        let track_now = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        let bank = read_audio(c, this, |a| a.bank_sys_bank);
        let idx = mgr_word(c, track_now, MON_PUSH_COUNT);
        wr32(c, bank.wrapping_add(idx.wrapping_shl(2)), 0);
        let track_now = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        let patch = read_audio(c, this, |a| a.bank_sys_patch);
        let idx = mgr_word(c, track_now, MON_PUSH_COUNT);
        wr32(c, patch.wrapping_add(idx.wrapping_shl(2)), 0x4d);
        let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let gain = call_words(c, GET_CHANNEL_GAIN_PTR, &[this64, 9, 0])?;
        let track_end = vbase(c, sys);
        let idx = mgr_word(c, track_end, MON_PUSH_COUNT);
        let volumes = mgr_word(c, track_end, MON_PUSH_COUNT + 0x20);
        wr32(c, volumes.wrapping_add(idx.wrapping_shl(2)), gain as u32);
        let pushed = call_words(
            c,
            AUDIO_PLAY_PUSHED_SOUND,
            &[this64, sx(track_end), sx(volumes)],
        )?;
        with_audio(c, this, |a| {
            a.points_event_handle = pushed as u32 as i32;
            a.points_last_value = cur as u32 as i32;
        });
    } else {
        with_audio(c, this, |a| a.points_last_value = cur as u32 as i32);
    }
    Ok(())
}

// --- IniParser_SkipWhitespace (0x2a78f8). -----------------------------------------------------

/// `int IniParser_SkipWhitespace(IniParser* self)` (0x2a78f8): skip comments, spaces, tabs,
/// newlines and carriage returns; returns 1 at the end of the text, after a comment that ran to
/// the end, or at a `[` section header, else 0.
pub fn ini_parser_skip_whitespace(c: &mut Cpu, this: u64) -> R<u32> {
    let lo = this as u32;
    let cursor = rd32(c, lo.wrapping_add(INI_PARSER_CURSOR));
    let ch = c.lb(cursor);
    if ch == 0 {
        return Ok(1);
    }
    loop {
        if call_words(c, INI_PARSER_SKIP_COMMENT, &[this])? == 1 {
            return Ok(1);
        }
        let cursor = rd32(c, lo.wrapping_add(INI_PARSER_CURSOR));
        let ch = c.lb(cursor);
        let whitespace =
            ch == b' ' as u64 || ch == b'\t' as u64 || ch == b'\n' as u64 || ch == b'\r' as u64;
        if !whitespace {
            return Ok(if ch == b'[' as u64 { 1 } else { 0 });
        }
        call_words(c, INI_PARSER_GET_CHAR, &[this])?;
        let cursor = rd32(c, lo.wrapping_add(INI_PARSER_CURSOR));
        let ch = c.lb(cursor);
        if ch == 0 {
            return Ok(1);
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_7940);
        }
    }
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
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_speech_rider_collision(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_speech_rider_collision(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_void(c, ra, r);
}

fn a_ssx_audio_system_calc_surface_loop_group2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ssx_audio_system_calc_surface_loop_group2(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_trick_points_tick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_trick_points_tick(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ini_parser_skip_whitespace(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ini_parser_skip_whitespace(c, arg64(c, 0));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// IniParser_SkipWhitespace called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_skip_whitespace(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a78f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_skip_whitespace)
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
        let ra = c.g[RA][0];
        let r = ini_parser_skip_whitespace(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_0a30,
        a_ssx_audio_system_speech_rider_collision,
        "SSXAudioSystem_SpeechRiderCollision",
    ),
    (
        0x0029_3948,
        a_ssx_audio_system_calc_surface_loop_group2,
        "SSXAudioSystem_CalcSurfaceLoopGroup2",
    ),
    (
        0x0029_a7d8,
        a_ssx_audio_system_play_trick_points_tick,
        "SSXAudioSystem_PlayTrickPointsTick",
    ),
    (
        0x002a_78f8,
        a_ini_parser_skip_whitespace,
        "IniParser_SkipWhitespace",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const RIDER_FINISH_TIME: u32 = 0x470;
    const RIDER_AUDIO_EDGING: u32 = 0x754;
    const RIDER_AUDIO_BRAKING: u32 = 0x750;
    const RIDER_AUDIO_PRESSURE: u32 = 0x758;
    const RIDER_AUDIO_SPEED: u32 = 0x75c;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_20`).
    const GATE: u32 = DATA + 0x2410;
    const MAGIC: u32 = 0x5e20_0032;

    /// `SPCH_QueueEvent` (0x003d76f0), the real post-hook target installed at `gp + 0x173c`.
    const SPCH_QUEUE_EVENT: u32 = 0x003d_76f0;

    // Shared fake configuration/journal area: DATA + 0x10000 .. 0x10380.
    const CFG: u32 = DATA + 0x10000;
    const CFG_REPLAY: u32 = CFG + 0x00;
    const CFG_VOL_ON: u32 = CFG + 0x04;
    const CFG_CHEAT_CTR: u32 = CFG + 0x08;
    const CFG_CHEAT0: u32 = CFG + 0x0c;
    const CFG_CHEAT1: u32 = CFG + 0x10;
    const CFG_READY: u32 = CFG + 0x14;
    const CFG_VIEW_CTR: u32 = CFG + 0x18;
    const CFG_VIEW0: u32 = CFG + 0x1c;
    const CFG_VIEW1: u32 = CFG + 0x20;
    const CFG_SET_CTR: u32 = CFG + 0x24;
    const CFG_SET0: u32 = CFG + 0x28;
    const CFG_SET1: u32 = CFG + 0x2c;
    const CFG_ATK: u32 = CFG + 0x30;
    const CFG_VIC: u32 = CFG + 0x34;
    const CFG_MASK_A: u32 = CFG + 0x38;
    const CFG_MASK_B: u32 = CFG + 0x40;
    const CFG_ID_A: u32 = CFG + 0x48;
    const CFG_ID_B: u32 = CFG + 0x50;
    const CFG_FOCUS: u32 = CFG + 0x58;
    const CFG_RIVALRY: u32 = CFG + 0x60;
    const CFG_HANDLE_DONE: u32 = CFG + 0x68;
    const CFG_GAIN: u32 = CFG + 0x6c;
    const CFG_PLAY: u32 = CFG + 0x70;
    const CFG_AI: u32 = CFG + 0x78;
    const CFG_EVAL_CTR: u32 = CFG + 0x80;
    const CFG_SCRIPT_EVAL: u32 = CFG + 0x100;
    const CFG_CURVE_JOURNAL: u32 = CFG + 0x200;
    const CFG_SET_JOURNAL: u32 = CFG + 0x300;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    $body
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_volume_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            let v = c.bus.read32(CFG_VOL_ON);
            answer(c, v)
        };
        fake_is_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG_REPLAY);
            answer(c, v)
        };
        fake_cheat s00 OVERRIDE_00123168 f_00123168__generated |c| {
            let n = c.bus.read32(CFG_CHEAT_CTR);
            c.bus.write32(CFG_CHEAT_CTR, n.wrapping_add(1));
            let off = if n == 0 { CFG_CHEAT0 } else { CFG_CHEAT1 };
            let v = c.bus.read32(off);
            answer(c, v)
        };
        fake_get_identity s00 OVERRIDE_00123128 f_00123128__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let off = if a0 == c.bus.read32(CFG_ATK) { CFG_ID_A } else { CFG_ID_B };
            let v = c.bus.read64(off);
            answer64(c, v)
        };
        fake_play_grunt s08 OVERRIDE_0029F660 f_0029f660__generated |c| answer(c, 0);
        fake_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            let v = c.bus.read32(CFG_READY);
            answer(c, v)
        };
        fake_find_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| {
            let n = c.bus.read32(CFG_VIEW_CTR);
            c.bus.write32(CFG_VIEW_CTR, n.wrapping_add(1));
            let off = if n == 0 { CFG_VIEW0 } else { CFG_VIEW1 };
            let v = c.bus.read32(off);
            answer(c, v)
        };
        fake_mask s08 OVERRIDE_0029F330 f_0029f330__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let off = if a0 == c.bus.read32(CFG_ATK) { CFG_MASK_A } else { CFG_MASK_B };
            let v = c.bus.read64(off);
            answer64(c, v)
        };
        fake_rivalry s08 OVERRIDE_002A1820 f_002a1820__generated |c| {
            let v = c.bus.read64(CFG_RIVALRY);
            answer64(c, v)
        };
        fake_set_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            let n = c.bus.read32(CFG_SET_CTR);
            c.bus.write32(CFG_SET_CTR, n.wrapping_add(1));
            let j = CFG_SET_JOURNAL + 0x20 * (n & 3);
            c.bus.write64(j, c.g[T0][0]);
            c.bus.write64(j + 8, c.g[T1][0]);
            c.bus.write64(j + 16, c.g[T2][0]);
            let off = if n == 0 { CFG_SET0 } else { CFG_SET1 };
            let v = c.bus.read32(off);
            answer(c, v)
        };
        fake_make_key s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let v = ((a0 & 0xff) << 24) | ((a1 & 0xff) << 16) | (a2 & 0xffff);
            answer(c, v)
        };
        fake_post s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| answer(c, 0);
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read64(CFG_FOCUS);
            answer64(c, v)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| answer(c, 0);
        fake_snd_handle_done s13 OVERRIDE_003B8AB8 f_003b8ab8__generated |c| {
            let v = c.bus.read32(CFG_HANDLE_DONE);
            answer(c, v)
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| answer(c, 0);
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dest = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let count = c.g[A2][0] as u32;
            for i in 0..count {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            answer(c, dest)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG_GAIN);
            answer(c, v)
        };
        fake_play s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG_PLAY);
            answer(c, v)
        };
        fake_ai_index s01 OVERRIDE_00140B80 f_00140b80__generated |c| {
            let v = c.bus.read64(CFG_AI);
            answer64(c, v)
        };
        fake_eval_curve5 s07 OVERRIDE_00290B58 f_00290b58__generated |c| {
            let n = c.bus.read32(CFG_EVAL_CTR);
            c.bus.write32(CFG_EVAL_CTR, n.wrapping_add(1));
            let at = c.g[A0][0] as u32;
            let j = CFG_CURVE_JOURNAL + 0x40 * (n & 3);
            for i in 0..10u32 {
                let w = c.bus.read32(at.wrapping_add(4 * i));
                c.bus.write32(j.wrapping_add(4 * i), w);
            }
            c.f[0] = c.bus.read32(CFG_SCRIPT_EVAL + 4 * (n & 15));
            answer(c, 0)
        };
    }

    fn base(c: &mut Cpu, seed: u32, salt: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    // --- SSXAudioSystem_SpeechRiderCollision. -------------------------------------------------

    // Branches: speech volume off; mode != 2; replay; each cheat identity; attacker/victim
    // finish time >= 0; chkA/chkB computer/local combinations; focus rider mismatch/match;
    // instance not ready; range both fail and each combination; hard-hit/bump flags; rivalry
    // values 2, 1, 0 and other (including 64-bit high-word variants); for each relation, the
    // first and second request accepted/rejected; post hook with key, priority 2, speech mask
    // (full 64-bit journal) and mode 3; 64-bit argument high-word variants.

    const CR_SELF: u32 = DATA + 0x20000;
    const CR_ATK: u32 = DATA + 0x30000;
    const CR_VIC: u32 = DATA + 0x31000;
    const CR_VT_A: u32 = DATA + 0x32000;
    const CR_VT_B: u32 = DATA + 0x32400;
    const CR_HOLDER: u32 = DATA + 0x33000;

    fn cr_vtable(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, target);
    }

    #[test]
    fn ssx_audio_system_speech_rider_collision_boundary() {
        const VT_IS_COMPUTER_FN: u32 = 0x0014_0bc8;
        const VT_GET_POSITION_FN: u32 = 0x0014_08f0;
        fakes::boundary(
            a_ssx_audio_system_speech_rider_collision,
            280,
            &|c, seed| {
                let mut r = base(c, seed, 0x002a_0a30, 0x002a_0a30);
                let gp = c.g[GP][0] as u32;
                let group = seed % 14;
                let k = seed / 14;
                fill(c, &mut r, CR_SELF, 0x2000 / 4);
                fill(c, &mut r, CR_ATK, 0xa00 / 4);
                fill(c, &mut r, CR_VIC, 0xa00 / 4);
                fill(c, &mut r, CR_VT_A, 0x60 / 4);
                fill(c, &mut r, CR_VT_B, 0x60 / 4);
                put32(c, CR_HOLDER, 0);
                put32(
                    c,
                    gp.wrapping_sub(ssx3_game_base::script_engine::GP_SCRIPT_ENGINE),
                    CR_HOLDER,
                );
                put32(
                    c,
                    gp.wrapping_add(GP_SPEECH_DISTANCE),
                    r.next_u32() & 0x7f7f_ffff,
                );
                put32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK), SPCH_QUEUE_EVENT);
                put32(
                    c,
                    CR_HOLDER.wrapping_add(0x550),
                    if group == 1 { 3 } else { 2 },
                );
                put32(c, CFG_VOL_ON, if group == 0 { 0 } else { 1 });
                put32(c, CFG_REPLAY, if group == 2 { 1 } else { 0 });
                put32(c, CFG_CHEAT_CTR, 0);
                put32(c, CFG_CHEAT0, if group == 3 { 1 } else { 0 });
                put32(c, CFG_CHEAT1, if group == 4 { 1 } else { 0 });
                put32(c, CFG_READY, if group == 7 { 0 } else { 1 });
                put32(c, CFG_VIEW_CTR, 0);
                let range_b = if group == 8 {
                    if k % 2 == 0 { 0xffff_ffff } else { 0x8000_0000 }
                } else if k % 5 == 1 && group >= 12 {
                    0xffff_ffff
                } else if k % 5 == 2 && group >= 12 {
                    0
                } else {
                    (r.next_u32() & 0x7fff_ffff) as u32
                };
                let range_a = if group == 8 {
                    if k % 2 == 0 { 0xffff_ffff } else { 0x8000_0000 }
                } else if k % 5 == 3 && group >= 12 {
                    0xffff_ffff
                } else if k % 5 == 4 && group >= 12 {
                    1
                } else {
                    (r.next_u32() & 0x7fff_ffff) as u32
                };
                put32(c, CFG_VIEW0, range_b);
                put32(c, CFG_VIEW1, range_a);

                let hi: u64 = if seed % 5 == 0 {
                    0x0000_0001u64 << 32
                } else {
                    0
                };
                let self64 = (CR_SELF as u64) | hi;
                let atk64 = (CR_ATK as u64) | hi;
                let vic64 = (CR_VIC as u64) | hi;
                put32(c, CFG_ATK, CR_ATK);
                put32(c, CFG_VIC, CR_VIC);

                // Finish times: negative passes; group 5/6 force the >= 0 early returns.
                let fa = if group == 5 {
                    0.0f32.to_bits()
                } else {
                    (-1.0f32).to_bits()
                };
                let fb = if group == 6 {
                    0.0f32.to_bits()
                } else {
                    (-2.0f32).to_bits()
                };
                put32(c, CR_ATK + RIDER_FINISH_TIME, fa);
                put32(c, CR_VIC + RIDER_FINISH_TIME, fb);

                // Vtables at the rider objects.
                let deltas = [-0x6c0i16, -0x6d0, -0x6b0, -0x6c8];
                let d_is_a = deltas[k as usize % deltas.len()];
                let d_is_b = deltas[(k as usize + 1) % deltas.len()];
                let d_pos_a = deltas[(k as usize + 2) % deltas.len()];
                let d_pos_b = deltas[(k as usize + 3) % deltas.len()];
                cr_vtable(c, CR_VT_A, VT_IS_COMPUTER, d_is_a, VT_IS_COMPUTER_FN);
                cr_vtable(c, CR_VT_A, VT_GET_POSITION, d_pos_a, VT_GET_POSITION_FN);
                cr_vtable(c, CR_VT_B, VT_IS_COMPUTER, d_is_b, VT_IS_COMPUTER_FN);
                cr_vtable(c, CR_VT_B, VT_GET_POSITION, d_pos_b, VT_GET_POSITION_FN);
                put32(c, CR_ATK + RIDER_OBJECT, CR_VT_A);
                put32(c, CR_VIC + RIDER_OBJECT, CR_VT_B);

                // isComputer/read flags: choose chkA/chkB outcomes.
                let (chk_a, chk_b) = if group == 11 {
                    (true, true)
                } else {
                    (((k & 1) == 0), ((k & 2) == 0))
                };
                let comp_a = if chk_a && (k % 3 != 1) {
                    true
                } else if chk_a {
                    false
                } else {
                    false
                };
                let comp_b = if chk_b && (k % 3 != 2) {
                    true
                } else if chk_b {
                    false
                } else {
                    false
                };
                let local_a = if chk_a {
                    if comp_a { r.next_u32() | 1 } else { 0 }
                } else {
                    r.next_u32() | 1
                };
                let local_b = if chk_b {
                    if comp_b { r.next_u32() | 1 } else { 0 }
                } else {
                    r.next_u32() | 1
                };
                // Real cRider_isComputer reads this+0x874 and returns !value.
                let this_a_word = (CR_ATK as i32 + 0x6c0 + d_is_a as i32) as u32;
                let this_b_word = (CR_VIC as i32 + 0x6c0 + d_is_b as i32) as u32;
                put32(
                    c,
                    this_a_word.wrapping_add(RIDER_HUMAN),
                    if comp_a { 0 } else { 1 },
                );
                put32(
                    c,
                    this_b_word.wrapping_add(RIDER_HUMAN),
                    if comp_b { 0 } else { 1 },
                );
                put32(c, CR_ATK + RIDER_LOCAL, local_a);
                put32(c, CR_VIC + RIDER_LOCAL, local_b);

                // Focus rider: mismatch only in group 11, else match when both checks ran.
                let focus = if group == 11 {
                    if k % 2 == 0 {
                        sx(0x1234_5678)
                    } else {
                        0x0000_0002_1234_5678
                    }
                } else if chk_a && chk_b {
                    if k % 2 == 0 { atk64 } else { vic64 }
                } else {
                    match k % 3 {
                        0 => atk64,
                        1 => vic64,
                        _ => 0x0000_0002_0000_0000,
                    }
                };
                put64(c, CFG_FOCUS, focus);

                // Masks and identities (full 64-bit words).
                let mask_a = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let mask_b = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                put64(c, CFG_MASK_A, mask_a);
                put64(c, CFG_MASK_B, mask_b);
                let id_a = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let id_b = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                put64(c, CFG_ID_A, id_a);
                put64(c, CFG_ID_B, id_b);

                // Relation values for the full-path groups (64-bit).
                let sel: u64 = if group >= 12 {
                    match k % 4 {
                        0 => 2,
                        1 => 1,
                        2 => 0,
                        _ => match k % 5 {
                            0 => 3,
                            1 => 0x0000_0001_0000_0002,
                            2 => 0x0000_0001_0000_0001,
                            3 => 0x0000_0001_0000_0000,
                            _ => sx(r.next_u32()),
                        },
                    }
                } else {
                    2
                };
                put64(c, CFG_RIVALRY, sel);
                // Request return scripts: cover all accepted/rejected pairs.
                let (set0, set1) = if group >= 12 {
                    (u32::from((k / 4) % 2 != 0), u32::from((k / 8) % 2 != 0))
                } else {
                    (r.next_u32() % 2, r.next_u32() % 2)
                };
                put32(c, CFG_SET0, set0);
                put32(c, CFG_SET1, set1);
                put32(c, CFG_SET_CTR, 0);

                let a3 = if group == 10 { 1 + (k % 3) } else { 0 };
                let t0 = if group == 9 { 1 + (k % 3) } else { 0 };
                c.g[A0][0] = self64;
                c.g[A1][0] = atk64;
                c.g[A2][0] = vic64;
                c.g[A3][0] = a3 as u64;
                c.g[T0][0] = t0 as u64;
                crate::difftest::maybe_stale::<ssx3_game_base::script_engine::ScriptEngine>(
                    c, &mut r, CR_HOLDER,
                );
            },
        );
    }

    // --- SSXAudioSystem_CalcSurfaceLoopGroup2. -------------------------------------------------

    // Branches: slow (speed < threshold, including equality/negative), `1 - (edging + braking)`
    // and pressure; rail level smoothing moved/not moved, down/up/equal; getAIIndex virtual slot
    // with high-word variants and vtable deltas; curve copies from the real `.rodata` addresses;
    // both `Audio_EvalCurve5` calls (f0 scripted for truncation/clamping), volume stored before
    // the second call, pitch scaled by 4096.

    const G2_SYS: u32 = DATA + 0x20000;
    const G2_RIDER: u32 = DATA + 0x30000;
    const G2_VT: u32 = DATA + 0x31000;
    const G2_VOLUME: u32 = DATA + 0x11000;
    const G2_PITCH: u32 = DATA + 0x11004;

    #[test]
    fn ssx_audio_system_calc_surface_loop_group2_boundary() {
        const AI_INDEX_FN: u32 = 0x0014_0b80;
        fakes::boundary(
            a_ssx_audio_system_calc_surface_loop_group2,
            240,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_3948, 0x0029_3948);
                let case = seed % 10;
                let (thr, f750, f754, f758, f75c, prev): (u32, u32, u32, u32, u32, u32) = match case
                {
                    0 => (
                        0.1f32.to_bits(),
                        0.0f32.to_bits(),
                        0.0f32.to_bits(),
                        0.8f32.to_bits(),
                        0.05f32.to_bits(),
                        0.0f32.to_bits(),
                    ),
                    1 => (
                        0.1f32.to_bits(),
                        0.2f32.to_bits(),
                        0.3f32.to_bits(),
                        1.0f32.to_bits(),
                        0.1f32.to_bits(),
                        0.5f32.to_bits(),
                    ),
                    2 => (
                        0.1f32.to_bits(),
                        0.25f32.to_bits(),
                        0.25f32.to_bits(),
                        1.0f32.to_bits(),
                        0.5f32.to_bits(),
                        0.9f32.to_bits(),
                    ),
                    3 => (
                        0.1f32.to_bits(),
                        0.25f32.to_bits(),
                        0.25f32.to_bits(),
                        1.0f32.to_bits(),
                        0.5f32.to_bits(),
                        0.1f32.to_bits(),
                    ),
                    4 => (
                        0.1f32.to_bits(),
                        0.0f32.to_bits(),
                        0.0f32.to_bits(),
                        1.0f32.to_bits(),
                        1.0f32.to_bits(),
                        0.55f32.to_bits(),
                    ),
                    5 => (
                        0.1f32.to_bits(),
                        0.0f32.to_bits(),
                        0.0f32.to_bits(),
                        0.5f32.to_bits(),
                        1.0f32.to_bits(),
                        0.5f32.to_bits(),
                    ),
                    6 => (
                        0.1f32.to_bits(),
                        0.1f32.to_bits(),
                        0.0f32.to_bits(),
                        1.0f32.to_bits(),
                        (-0.2f32).to_bits(),
                        0.0f32.to_bits(),
                    ),
                    7 => (
                        0.1f32.to_bits(),
                        0.0f32.to_bits(),
                        0.0f32.to_bits(),
                        0.0f32.to_bits(),
                        0.5f32.to_bits(),
                        0.0f32.to_bits(),
                    ),
                    _ => (
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                    ),
                };
                put32(c, GAME_GP.wrapping_sub(GP_SURFACE_THRESHOLD), thr);
                put32(c, G2_RIDER + RIDER_AUDIO_BRAKING, f750);
                put32(c, G2_RIDER + RIDER_AUDIO_EDGING, f754);
                put32(c, G2_RIDER + RIDER_AUDIO_PRESSURE, f758);
                put32(c, G2_RIDER + RIDER_AUDIO_SPEED, f75c);
                fill(c, &mut r, G2_SYS, 0x100 / 4);
                for i in 0..10u32 {
                    put32(c, G2_SYS + SYS_LEVELS + 4 * i, prev);
                }
                put32(c, G2_RIDER + RIDER_OBJECT, G2_VT);
                fill(c, &mut r, G2_VT, 0x60 / 4);
                let delta = if seed % 3 == 0 {
                    0xf940u16
                } else {
                    (((r.next_u32() % 5) as i16 - 2) * 4) as u16
                };
                c.bus.write16(G2_VT + 0x38, delta);
                put32(c, G2_VT + 0x3c, AI_INDEX_FN);
                let idx = (seed / 10) % 4;
                let slot64 = match (seed / 3) % 3 {
                    0 => idx as u64,
                    1 => (1u64 << 32) | idx as u64,
                    _ => (0xffff_ffffu64 << 32) | idx as u64,
                };
                put64(c, CFG_AI, slot64);
                for i in 0..20u32 {
                    put32(c, RAIL_VOLUME_CURVE + 4 * i, r.next_u32());
                }
                put32(c, CFG_EVAL_CTR, 0);
                for i in 0..16u32 {
                    let bits = match (seed as usize + i as usize) % 10 {
                        0 => 0.0f32.to_bits(),
                        1 => 1.5f32.to_bits(),
                        2 => (-2.25f32).to_bits(),
                        3 => 127.9f32.to_bits(),
                        4 => (-0.5f32).to_bits(),
                        5 => 100.25f32.to_bits(),
                        6 => 4095.99f32.to_bits(),
                        7 => (-4095.99f32).to_bits(),
                        8 => 5000.0f32.to_bits(),
                        _ => r.edge_f32(),
                    };
                    put32(c, CFG_SCRIPT_EVAL + 4 * i, bits);
                }
                put32(c, G2_VOLUME, r.next_u32());
                put32(c, G2_PITCH, r.next_u32());
                c.g[A0][0] = sx(G2_SYS);
                c.g[A1][0] = sx(G2_RIDER);
                c.g[A2][0] = sx(G2_VOLUME);
                c.g[A3][0] = sx(G2_PITCH);
            },
        );
    }

    // --- SSXAudioSystem_PlayTrickPointsTick. ---------------------------------------------------

    // Branches: replay; display off (human flag zero / local flag zero); no wrap (cur >= last);
    // wrap with the old handle done or still playing (stop path), several queue depths/template
    // copies, the inline memset area, all queue tables, bank/patch arrays, gain pointer and
    // pushed-sound call, handle/score stores; 64-bit argument high-word variants.

    const TP_SND: u32 = DATA + 0x20000;
    const TP_ROOT: u32 = DATA + 0x26000;
    const TP_TRACK: u32 = DATA + 0x30000;
    const TP_RIDER: u32 = DATA + 0x31000;
    const TP_BANK: u32 = DATA + 0x33000;
    const TP_PATCH: u32 = DATA + 0x33400;
    const TP_RECORDS: u32 = DATA + 0x34000;

    fn tp_table(off: u32) -> u32 {
        DATA + 0x35000 + 0x80 * (off / 4)
    }

    #[test]
    fn ssx_audio_system_play_trick_points_tick_boundary() {
        fakes::boundary(
            a_ssx_audio_system_play_trick_points_tick,
            320,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_a7d8, 0x0029_a7d8);
                let group = seed % 14;
                fill(c, &mut r, TP_SND, 0x1000 / 4);
                fill(c, &mut r, TP_TRACK, 0x300 / 4);
                fill(c, &mut r, TP_RIDER, 0x8a0 / 4);
                fill(c, &mut r, TP_BANK, 0x100 / 4);
                fill(c, &mut r, TP_PATCH, 0x100 / 4);
                fill(c, &mut r, TP_RECORDS, 0x200 / 4);
                for &off in &[
                    MON_TABLE34,
                    MON_TABLE38,
                    MON_TABLE3C,
                    MON_TABLE60,
                    MON_TABLE64,
                    MON_TABLE68,
                    MON_TABLE6C,
                    MON_TABLE70,
                    MON_TABLE74,
                    MON_TABLE78,
                    MON_TABLE7C,
                    MON_TABLE80,
                    MON_TABLE84,
                ] {
                    fill(c, &mut r, tp_table(off), 0x80 / 4);
                    put32(c, TP_TRACK + MON_QUEUE + off, tp_table(off));
                }
                put32(c, TP_SND + 0, TP_TRACK);
                put32(c, TP_SND + SYS_PUSH_BANK, TP_BANK);
                put32(c, TP_SND + SYS_PUSH_SAMPLE, TP_PATCH);
                put32(c, TP_SND + SYS_SOUND_ROOT, TP_ROOT);
                put32(c, TP_ROOT, TP_TRACK);
                put32(c, TP_TRACK + MON_QUEUE + MON_RECORDS, TP_RECORDS);
                let inst0: u32 = match seed % 4 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 1,
                    _ => 2,
                };
                put32(c, TP_TRACK + MON_PUSH_COUNT, inst0);
                fill(c, &mut r, TP_TRACK + MON_TEMPLATE, 6);
                let last = 1 + (r.next_u32() % 98);
                let points: u32 = if group == 3 {
                    last + (r.next_u32() % (100 - last))
                } else {
                    (r.next_u32() % last) as u32
                };
                put32(c, TP_SND + SYS_POINTS_LAST, last);
                put32(c, TP_SND + SYS_POINTS_HANDLE, r.next_u32());
                put32(c, TP_RIDER + RIDER_HUMAN, if group == 1 { 0 } else { 1 });
                put32(
                    c,
                    TP_RIDER + RIDER_LOCAL,
                    if group == 2 { 0 } else { r.next_u32() | 1 },
                );
                put32(c, CFG_REPLAY, if group == 0 { 1 } else { 0 });
                let done = match group {
                    4 => 1u32,
                    5 => 0u32,
                    _ => match seed % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        _ => r.next_u32() | 1,
                    },
                };
                put32(c, CFG_HANDLE_DONE, done);
                put32(c, CFG_GAIN, r.next_u32());
                put32(c, CFG_PLAY, r.next_u32());
                let hi: u64 = if seed % 9 == 0 {
                    0x0000_0001u64 << 32
                } else {
                    0
                };
                let self64 = (TP_SND as u64) | hi;
                let rider64 = (TP_RIDER as u64) | hi;
                let points64 = if seed % 9 == 0 {
                    ((1u64 << 32) | points as u64) ^ (seed as u64 & 1)
                } else {
                    sx(points)
                };
                // Odd seeds: the three virtual-base words typed, their blocks wrong.
                if seed % 2 == 1 {
                    for at in [TP_SND, TP_SND + SYS_SOUND_ROOT, TP_ROOT] {
                        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                    }
                }
                c.g[A0][0] = self64;
                c.g[A1][0] = rider64;
                c.g[A2][0] = points64;
            },
        );
    }

    // --- IniParser_SkipWhitespace. -------------------------------------------------------------

    // Branches: empty text; end after SkipComment; whitespace characters; `[` and other
    // characters; comment lines that consume to the end (real SkipComment/GetChar run).

    #[test]
    fn ini_parser_skip_whitespace_boundary() {
        const PARSER: u32 = DATA + 0x20000;
        const TEXT: u32 = DATA + 0x21000;
        fakes::boundary(a_ini_parser_skip_whitespace, 300, &|c, seed| {
            let mut r = base(c, seed, 0x002a_78f8, 0x002a_78f8);
            put32(c, PARSER + INI_PARSER_CURSOR, TEXT);
            let len = seed % 24;
            let set = b" \t\n\r\t ;/#[a=";
            for i in 0..len {
                let k = r.next_u32() as usize % if seed % 3 == 0 { 6 } else { set.len() };
                c.bus.write8(TEXT + i, set[k]);
            }
            c.bus.write8(TEXT + len, 0);
            c.g[A0][0] = sx(PARSER);
        });
    }
    /// The bank-manager words [`MgrWord`] picks by offset sit where the typed audio system names
    /// them.
    #[test]
    fn manager_words_are_the_named_fields() {
        use ssx3_game_base::audio::SsxAudio;
        let at = |name: &str| {
            SsxAudio::FIELDS
                .iter()
                .find(|f| f.0 == name)
                .map(|f| f.1 as u32)
                .unwrap_or_else(|| panic!("no field {name}"))
        };
        let table = [
            ("opts_inst", "Inst"),
            ("opts_current", "Current"),
            ("opts_pos_static", "PosStatic"),
            ("opts_base_vol", "BaseVol"),
            ("opts_vol_control", "VolControl"),
            ("opts_ptr", "Ptr"),
            ("opts_viewport", "Viewport"),
            ("opts_vanish", "Vanish"),
            ("opts_radius", "Radius"),
            ("opts_delay", "Delay"),
            ("opts_external_vol", "ExternalVol"),
            ("opts_map_to_max_vol", "MapToMaxVol"),
            ("opts_close_on_end", "CloseOnEnd"),
            ("opts_two_player_pan", "TwoPlayerPan"),
            ("opts_two_player_side", "TwoPlayerSide"),
            ("monitor_counter", "Counter"),
            ("monitor_last_counter", "LastCounter"),
            ("bank_manager_max_banks", "MaxBanks"),
            ("bank_manager_bank", "Bank"),
        ];
        for (field, word) in table {
            let w = MgrWord::at(at(field)).unwrap_or_else(|| panic!("{field} unmapped"));
            assert_eq!(format!("{w:?}"), word, "{field}");
        }
        assert!(matches!(
            MgrWord::at(at("opts_position") + 8),
            Some(MgrWord::Position(2))
        ));
        assert!(matches!(
            MgrWord::at(at("opts_callback") + 8 * 3 + 4),
            Some(MgrWord::CallbackPfn(3))
        ));
        assert!(MgrWord::at(at("opts_callback") + 8 * 4).is_some());
        assert!(
            MgrWord::at(at("opts_inst") - 4).is_none(),
            "mDefault stays guest"
        );
    }
}

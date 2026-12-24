//! `uianimation` (user interface), native list `list-n28-ui-uianimation-1`.
//!
//! The UI animation object (`cUIAnimation`: data at `+0`, track array at `+4`, current frame
//! at `+8`, frame at `+0xa`, start frame at `+0xc`, bounce direction at `+0xe`, vtable at
//! `+0x10`), its data (`+2` frame count, `+4` track count), `cUIAnimationChannel` keys and the
//! bank/entry layout stay in guest RAM where the register-level code still reads them, through
//! the named offsets below. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes (same-unit calls included), so the call logs
//! match the generated bodies'.
//!
//! Floats: `UIAnim_EvalChannel` performs the PS2 scalar float operations (`cvt.s.w`, `sub.s`,
//! `div.s`, `mul.s`, `add.s`) through [`FpuF32`] in the old operation order; `UIAnim_Apply`'s
//! above-60-Hz blending also blends through [`FpuF32`]. At 60 Hz `UIAnim_Apply` runs the
//! original body only.
//!
//! `UIAnim_Advance` and `UIAnim_Apply` keep the above-60-Hz 60-fps timeline behaviour of the
//! old bodies through `ssx3_game_base::tick::frame60_due`/`frame60_ran`/`frame60_phase` and
//! `crate::uiscreen::{updating_screen, timeline_thread}` (all no-ops at or below 60 Hz).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and event delivery timing in loops (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due; the loop
//! heads are kept). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_ANIM_SET_DATA: u32 = 0x0039_7298;
const UI_ANIM_CTOR: u32 = 0x0039_72a0;
const UI_ANIM_EVAL_CHANNEL: u32 = 0x0039_71c8;
const UI_ANIM_GET_FRAME_COUNT_SAFE: u32 = 0x0039_7278;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const OPERATOR_NEW_UI: u32 = 0x0031_7e30;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `cUIAnimation` fields.
const ANIM_TRACKS: u32 = 0x4;
const ANIM_CUR: u32 = 0x8;
const ANIM_FRAME: u32 = 0xa;
const ANIM_START: u32 = 0xc;
const ANIM_DIR: u32 = 0xe;
const ANIM_VTABLE: u32 = 0x10;
const ANIM_VTABLE_VALUE: u32 = 0x0049_4d08;

/// Bank entry layout (`cUIAnimationBank` entries after the `+4` header): id at `+8`, stride at
/// `+0xc`.
const BANK_ENTRIES: u32 = 0x4;
const ENTRY_ID: u32 = 0x8;
const ENTRY_STRIDE: u32 = 0xc;
/// Animation data: frame count (`u16`) at `+2`, track count (`u32`) at `+4`.
const DATA_FRAME_COUNT: u32 = 0x2;
const DATA_TRACK_COUNT: u32 = 0x4;
/// Channel layout (`cUIAnimationChannel`): parameter/type `u16` at `+2`, key count `u16` at
/// `+6`, initial value `s16` at `+0xa`, keys from `+0xc` (`{u16 dt; s16 value}` stride 4).
const CHAN_PARAM: u32 = 0x2;
const CHAN_COUNT: u32 = 0x6;
const CHAN_INITIAL: u32 = 0xa;
const CHAN_KEYS: u32 = 0xc;
const KEY_DT: u32 = 0x0;
const KEY_VALUE: u32 = 0x2;
const KEY_STRIDE: u32 = 4;
/// Animation description (`cUIAnimationDesc`): count at `+4`, entries from `+0x10`; each entry
/// has its stride (`u16`) at `+4`.
const DESC_COUNT: u32 = 0x4;
const DESC_ENTRIES: u32 = 0x10;
const DESC_ENTRY_STRIDE: u32 = 0x4;

/// `cUIObject` target vtable field and the `UIObject_SetAnimParam` slot at `vt+0x60`/`+0x64`.
const TARGET_VTABLE: u32 = 0x8;
const VT_DELTA: u32 = 0x60;
const VT_SETTER: u32 = 0x64;

/// `cUIThread` timeline fields used by the above-60-Hz blend.
const THREAD_FRAME: u32 = 0xc;
const THREAD_LAST_FRAME: u32 = 0xe;
const THREAD_END_FRAME: u32 = 0x10;
const THREAD_STEP: u32 = 0x12;

/// Allocator tags and flags.
const UI_ANIM_ALLOC_SIZE: u64 = 0x14;
const UI_ANIM_ALLOC_TAG: u64 = 0x004a_4768;
const UI_ANIM_ALLOC_FLAGS: u64 = 0x100;
const UI_ANIM_ARRAY_TAG: u64 = 0x0049_3d60;
const UI_ANIM_ARRAY_FLAGS: u64 = 0x100;
const UI_ANIM_ARRAY_HEADER: u32 = 0x10;

/// `UIObject_SetAnimParam`'s one integer parameter (`cvt.w.s` into bits of `+0x14`): never set
/// to an in-between value.
const PARAM_INT: u32 = 12;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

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

// --- UIAnimSet_CreateAnim (0x397140). ----------------------------------------------------------

/// `UIAnim* UIAnimSet_CreateAnim(UIAnimSet* self, u32 id)` (0x397140): find the bank entry
/// whose id at `+8` matches the whole `id`, allocate 0x14 bytes tagged `D_004A4768` and run
/// `UIAnim_ctor(alloc, entry)`; 0 when there is no such entry.
pub fn ui_anim_set_create_anim(c: &mut Cpu, set: u32, id: u64) -> R<u64> {
    let desc = c.lw(set) as u32;
    let count = c.lw(desc);
    let mut result = 0u64;
    if count != 0 {
        let mut entry = desc.wrapping_add(BANK_ENTRIES);
        let mut index: u64 = 0;
        loop {
            let loaded = c.lw(entry.wrapping_add(ENTRY_ID));
            if loaded != id {
                let desc_reload = c.lw(set) as u32;
                let stride = c.lw(entry.wrapping_add(ENTRY_STRIDE));
                index = sx((index as u32).wrapping_add(1));
                let more = index < c.lw(desc_reload);
                entry = entry.wrapping_add(stride as u32);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0039_7168);
                }
            } else {
                let alloc = call_full(
                    c,
                    EA_MEM_ALLOC_NAMED,
                    [
                        UI_ANIM_ALLOC_SIZE,
                        UI_ANIM_ALLOC_TAG,
                        UI_ANIM_ALLOC_FLAGS,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                result = call_full(c, UI_ANIM_CTOR, [alloc, sx(entry), 0, 0, 0, 0, 0, 0])?;
                break;
            }
        }
    }
    Ok(result)
}

fn a_ui_anim_set_create_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_anim_set_create_anim(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- UIAnim_EvalChannel (0x3971c8). ------------------------------------------------------------

/// `float UIAnim_EvalChannel(UIAnimChannel** slot, int t)` (0x3971c8): evaluate the keyed
/// channel at frame `t`; the keys are `{u16 dt; s16 value}` at `+0xc`, the count is `u16` at
/// `+6` and the initial value `s16` at `+0xa`. Returns 0.0 for a null channel and 0.0 (the
/// initial `v`) when there are fewer than two keys; otherwise linearly interpolates between
/// the bracketing keys through the PS2 FPU helpers in the old operation order.
pub fn uianim_eval_channel(c: &mut Cpu, slot: u32, t_full: u64) -> FpuF32 {
    let anim = c.lw(slot);
    if anim == 0 {
        return FpuF32::ZERO;
    }
    let chan = anim as u32;
    let mut prev_v = FpuF32::from_i32(c.lh(chan.wrapping_add(CHAN_INITIAL)) as i32);
    let mut v = FpuF32::ZERO;
    let count = c.lhu(chan.wrapping_add(CHAN_COUNT));
    let single = !(1u64 < count);
    let mut k = chan.wrapping_add(CHAN_KEYS);
    let mut acc_t: u32 = 0;
    let mut prev_t: u32 = 0;
    let mut i_sx: u64 = 1;
    if !single {
        loop {
            let dt = c.lhu(k.wrapping_add(KEY_DT)) as u32;
            let val = c.lh(k.wrapping_add(KEY_VALUE));
            acc_t = acc_t.wrapping_add(dt);
            v = FpuF32::from_i32(val as i32);
            let past = !((sx(acc_t) as i64) < (t_full as i64));
            i_sx = sx((i_sx as u32).wrapping_add(1));
            if past {
                let diff = (t_full as u32).wrapping_sub(prev_t);
                let num = FpuF32::from_i32(diff as i32);
                let den = FpuF32::from_i32(dt as i32);
                let dv = v - prev_v;
                return num.div(den) * dv + prev_v;
            }
            prev_t = acc_t;
            prev_v = v;
            let more = i_sx < count;
            k = k.wrapping_add(KEY_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0039_7238);
            }
        }
    }
    v
}

fn a_uianim_eval_channel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uianim_eval_channel(c, arg(c, 0), arg64(c, 1));
    c.f[0] = v.0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_GetFrameCountSafe (0x397278). ------------------------------------------------------

/// `int UIAnim_GetFrameCountSafe(UIAnimChannel** slot)` (0x397278): the channel's `u16` at `+2`,
/// or 0 when `*slot` is null.
pub fn uianim_get_frame_count_safe(c: &mut Cpu, slot: u32) -> u32 {
    let p = c.lw(slot);
    if p == 0 {
        return 0;
    }
    c.lhu((p as u32).wrapping_add(DATA_FRAME_COUNT)) as u32
}

fn a_uianim_get_frame_count_safe(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uianim_get_frame_count_safe(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_dtor (0x3973a8). -------------------------------------------------------------------

/// `void UIAnim_dtor(UIAnim* self, int flags)` (0x3973a8): install the vtable at `+0x10`, free
/// the track array block (`*(self+4) - 0x10`) through `EA_MemFree` when present, then delete the
/// object through `operator delete` when bit 0 of the whole `flags` is set.
pub fn ui_anim_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(ANIM_VTABLE), ANIM_VTABLE_VALUE as u64);
    let base_raw = c.lw(this.wrapping_add(ANIM_TRACKS));
    if base_raw != 0 {
        let base = base_raw as u32;
        let block = base.wrapping_sub(UI_ANIM_ARRAY_HEADER);
        let count = c.lw(block);
        let scaled = sx((count as u32) << 2);
        let end = sx(base.wrapping_add(scaled as u32));
        let empty = base_raw == end;
        let mut cursor = (end as u32).wrapping_sub(4);
        if !empty {
            loop {
                let more = base_raw != sx(cursor);
                cursor = cursor.wrapping_sub(4);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_73f0);
                    }
                } else {
                    break;
                }
            }
        }
        let arg = sx(block);
        call_full(c, EA_MEM_FREE, [arg, 0, 0, 0, 0, 0, 0, 0])?;
    }
    if flags_full & 1 != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

fn a_ui_anim_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_anim_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

// --- UIAnim_IsDone (0x397440). -----------------------------------------------------------------

/// `bool UIAnim_IsDone(UIAnim* anim)` (0x397440): true when the signed frame at `+0xa` has
/// reached the unsigned frame count at `*(anim)+2`.
pub fn uianim_is_done(c: &mut Cpu, this: u32) -> u32 {
    let data = c.lw(this);
    let frame = c.lh(this.wrapping_add(ANIM_FRAME));
    let count = c.lhu((data as u32).wrapping_add(DATA_FRAME_COUNT));
    if (frame as i64) < (count as i64) {
        0
    } else {
        1
    }
}

fn a_uianim_is_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uianim_is_done(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_GetFrameCount (0x397458). ----------------------------------------------------------

/// `int UIAnim_GetFrameCount(UIAnim* anim)` (0x397458): the signed frame count at `*(anim)+2`.
pub fn uianim_get_frame_count(c: &mut Cpu, this: u32) -> i32 {
    let data = c.lw(this);
    c.lh((data as u32).wrapping_add(DATA_FRAME_COUNT)) as i32
}

fn a_uianim_get_frame_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uianim_get_frame_count(c, arg(c, 0));
    set_ret(c, v as u32);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_SetPlayMode (0x397468). ------------------------------------------------------------

/// `void UIAnim_SetPlayMode(UIAnim* anim, int mode, int loops)` (0x397468): mask `mode` to 3
/// bits and `loops` to 16; mode 0 stores the start frame at `+0xc`, mode 2 sets `dir = 1` and
/// `frame = count - 1`, other modes clear `dir` and `frame`. Answers the old body's `v0`
/// (`2`, or `1` for mode 2).
pub fn uianim_set_play_mode(c: &mut Cpu, this: u32, mode: u32, loops: u32) -> u32 {
    let mode = mode & 7;
    let loops = loops & 0xffff;
    if mode == 0 {
        c.sh(this.wrapping_add(ANIM_START), loops as u64);
    }
    if mode == 2 {
        c.sb(this.wrapping_add(ANIM_DIR), 1);
        let data = c.lw(this);
        let count = c.lhu((data as u32).wrapping_add(DATA_FRAME_COUNT)) as u32;
        c.sh(this.wrapping_add(ANIM_FRAME), sx(count.wrapping_sub(1)));
        1
    } else {
        c.sh(this.wrapping_add(ANIM_FRAME), 0);
        c.sb(this.wrapping_add(ANIM_DIR), 0);
        2
    }
}

fn a_uianim_set_play_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uianim_set_play_mode(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_Advance (0x3974b0). ----------------------------------------------------------------

/// One original frame step of `UIAnim_Advance`: `flags & 7` selects forward (1), backward (2)
/// or bounce (3, using the signed direction byte at `+0xe`); bit 3 wraps instead of clamping.
fn ui_anim_step(c: &mut Cpu, anim: u32, flags: u64) {
    let data = c.lw(anim);
    let flags = flags & 0xff;
    if data == 0 {
        return;
    }
    let mode = flags & 7;
    if mode == 0 {
        return;
    }
    let data_low = data as u32;
    match mode {
        2 => {
            let dec = sx((c.lhu(anim.wrapping_add(ANIM_FRAME)) as u32).wrapping_sub(1));
            let shifted = sx((dec as u32) << 16);
            let non_negative = (shifted as i64) >= 0;
            c.sh(anim.wrapping_add(ANIM_FRAME), dec);
            if non_negative {
                return;
            }
            if flags & 8 != 0 {
                let count = c.lhu(data_low.wrapping_add(DATA_FRAME_COUNT)) as u32;
                c.sh(anim.wrapping_add(ANIM_FRAME), sx(count.wrapping_sub(1)));
            } else {
                c.sh(anim.wrapping_add(ANIM_FRAME), 0);
            }
        }
        1 => {
            let inc = sx((c.lhu(anim.wrapping_add(ANIM_FRAME)) as u32).wrapping_add(1));
            c.sh(anim.wrapping_add(ANIM_FRAME), inc);
            let shifted = sx((inc as u32) << 16);
            let frame_sx = sx(((shifted as u32) as i32 >> 16) as u32);
            let count = c.lhu(data_low.wrapping_add(DATA_FRAME_COUNT));
            if (frame_sx as i64) < (count as i64) {
                return;
            }
            if flags & 8 != 0 {
                c.sh(anim.wrapping_add(ANIM_FRAME), 0);
            } else {
                c.sh(
                    anim.wrapping_add(ANIM_FRAME),
                    sx((count as u32).wrapping_sub(1)),
                );
            }
        }
        3 => {
            let dir_nonzero = c.lb(anim.wrapping_add(ANIM_DIR)) != 0;
            let base = c.lhu(anim.wrapping_add(ANIM_FRAME)) as u32;
            let candidate = if dir_nonzero {
                sx(base.wrapping_sub(1))
            } else {
                sx(base.wrapping_add(1))
            };
            c.sh(anim.wrapping_add(ANIM_FRAME), candidate);
            let dir_signed_first = c.lb(anim.wrapping_add(ANIM_DIR));
            let dir_byte = c.lbu(anim.wrapping_add(ANIM_DIR)) as u32;
            let dir_signed = (dir_byte as u8 as i8) as i32;
            if dir_signed_first == 0 {
                let data_now = c.lw(anim);
                let frame_lh = c.lh(anim.wrapping_add(ANIM_FRAME));
                let count = c.lhu((data_now as u32).wrapping_add(DATA_FRAME_COUNT));
                let in_range = (frame_lh as i64) < (count as i64);
                if in_range {
                    return;
                }
                c.sb(anim.wrapping_add(ANIM_DIR), 1);
                let count2 = c.lhu((data_now as u32).wrapping_add(DATA_FRAME_COUNT)) as u32;
                c.sh(anim.wrapping_add(ANIM_FRAME), sx(count2.wrapping_sub(1)));
                return;
            }
            if dir_signed == 1 {
                let frame_lh = c.lh(anim.wrapping_add(ANIM_FRAME));
                if (frame_lh as i64) < 0 {
                    c.sh(anim.wrapping_add(ANIM_FRAME), 0);
                    c.sb(anim.wrapping_add(ANIM_DIR), 0);
                }
            }
        }
        _ => {}
    }
}

/// `void UIAnim_Advance(UIAnim* self, unsigned flags)` (0x3974b0): step the animation one frame
/// according to `flags & 7` and bit 8 (wrap), once per 60 Hz frame of the animation's own clock
/// (always at or below 60 Hz, one in `rate/60` ticks above; `frame60_due`/`frame60_ran`).
pub fn ui_anim_advance(c: &mut Cpu, anim: u32, flags: u64) {
    let frame = c.bus.read16(anim.wrapping_add(ANIM_FRAME)) as u32;
    if !ssx3_game_base::tick::frame60_due(c, anim, frame) {
        return;
    }
    ui_anim_step(c, anim, flags);
    let frame = c.bus.read16(anim.wrapping_add(ANIM_FRAME)) as u32;
    ssx3_game_base::tick::frame60_ran(c, anim, frame);
}

fn a_ui_anim_advance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_anim_advance(c, arg(c, 0), arg64(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_Apply (0x3975e0). ------------------------------------------------------------------

/// The original `UIAnim_Apply` body: apply the animation at its timeline or own frame to
/// `target` when the frame/`cur` pair changed, evaluating each track and calling its setter.
fn ui_anim_apply_original(c: &mut Cpu, anim: u32, target: u32, mode: u64, clock: u64) -> R<()> {
    let mode = mode & 7;
    let clock = clock & 0xffff;
    let mut frame = c.lhu(anim.wrapping_add(ANIM_FRAME));
    if mode == 0 {
        let start = c.lhu(anim.wrapping_add(ANIM_START)) & 0xffff;
        if start != 0xffff {
            if clock < start {
                return Ok(());
            }
            let new_clock = sx((clock as u32).wrapping_sub(start as u32));
            let old = sx((frame as u32) << 16);
            let old16 = sx(((old as u32) as i32 >> 16) as u32);
            frame = new_clock & 0xffff;
            if old16 == frame {
                return Ok(());
            }
            c.sh(anim.wrapping_add(ANIM_FRAME), frame);
        }
    }
    let cur = c.lh(anim.wrapping_add(ANIM_CUR));
    if cur != frame {
        let data = c.lw(anim);
        let count = c.lhu((data as u32).wrapping_add(DATA_FRAME_COUNT));
        if frame < count {
            let n = c.lw((data as u32).wrapping_add(DATA_TRACK_COUNT));
            let mut i: u32 = 0;
            if n != 0 {
                let mut tracks = c.lw(anim.wrapping_add(ANIM_TRACKS)) as u32;
                loop {
                    let off = sx(i.wrapping_shl(2));
                    let next_i = sx(i.wrapping_add(1));
                    i = next_i as u32;
                    let slot_arg = sx(tracks.wrapping_add(off as u32));
                    call_full(c, UI_ANIM_EVAL_CHANNEL, [slot_arg, frame, 0, 0, 0, 0, 0, 0])?;
                    let value = FpuF32(c.f[0]);
                    let vt = c.lw(target.wrapping_add(TARGET_VTABLE)) as u32;
                    let tracks2 = c.lw(anim.wrapping_add(ANIM_TRACKS)) as u32;
                    let delta = c.lh(vt.wrapping_add(VT_DELTA)) as u32;
                    let slot2 = sx(tracks2.wrapping_add(off as u32));
                    let this = sx(target.wrapping_add(delta));
                    let param = call_full(
                        c,
                        UI_ANIM_GET_FRAME_COUNT_SAFE,
                        [slot2, frame, 0, 0, 0, 0, 0, 0],
                    )?;
                    let setter = c.lw(vt.wrapping_add(VT_SETTER)) as u32;
                    c.f[12] = value.0;
                    call_full(c, setter, [this, param, 0, 0, 0, 0, 0, 0])?;
                    let data2 = c.lw(anim);
                    let ntracks = c.lw((data2 as u32).wrapping_add(DATA_TRACK_COUNT));
                    let more = next_i < ntracks;
                    if !more {
                        break;
                    }
                    tracks = c.lw(anim.wrapping_add(ANIM_TRACKS)) as u32;
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_7690);
                    }
                }
            }
        }
        c.sh(anim.wrapping_add(ANIM_CUR), frame);
    }
    Ok(())
}

/// `next_event` while [`off_the_clock`] holds events: never in the game; in tests the cycle
/// budget, so a blend that runs away still fails there.
#[cfg(not(test))]
const HELD: u64 = u64::MAX;
#[cfg(test)]
const HELD: u64 = crate::difftest::CYCLE_BUDGET;

/// Run the blend off the guest's clock: no event may see a clock that is then set back. Events
/// are held for the whole blend, and the clock is put back afterwards.
fn off_the_clock<T>(c: &mut Cpu, blend: impl FnOnce(&mut Cpu) -> T) -> T {
    let (cycles, next_event) = (c.cycles, c.next_event);
    c.next_event = HELD;
    let r = blend(c);
    let asked = c.next_event != HELD;
    c.cycles = cycles;
    c.next_event = if asked {
        next_event.min(c.now())
    } else {
        next_event
    };
    r
}

thread_local! {
    /// Animations whose channels were last set to in-between values, and their blended frame.
    static BLENDED: std::cell::RefCell<std::collections::HashMap<u32, u32>> = Default::default();
}

/// The frame [`ui_anim_step`] would leave the animation at, restoring the animation's frame and
/// direction afterwards.
fn next_own_frame(c: &mut Cpu, anim: u32, mode: u32) -> u32 {
    let frame = c.bus.read16(anim.wrapping_add(ANIM_FRAME));
    let dir = c.bus.read8(anim.wrapping_add(ANIM_DIR));
    ui_anim_step(c, anim, mode as u64);
    let next = c.bus.read16(anim.wrapping_add(ANIM_FRAME)) as u32;
    c.bus.write16(anim.wrapping_add(ANIM_FRAME), frame);
    c.bus.write8(anim.wrapping_add(ANIM_DIR), dir);
    next
}

/// The applied frame, the frame the animation takes next and how far it is towards it
/// (0 < w < 1), or `None` when nothing moves on this tick.
fn blend_frames(c: &mut Cpu, anim: u32, mode: u32, clock: u32) -> Option<(u32, u32, f32)> {
    let data = c.bus.read32(anim);
    if data == 0 {
        return None;
    }
    let count = c.bus.read16(data.wrapping_add(DATA_FRAME_COUNT)) as u32;
    let cur = c.bus.read16(anim.wrapping_add(ANIM_CUR)) as u32;
    if cur >= count {
        return None;
    }
    let start = c.bus.read16(anim.wrapping_add(ANIM_START)) as u32;
    let (next, phase) = if mode & 7 == 0 {
        if start == 0xffff {
            return None;
        }
        let screen = crate::uiscreen::updating_screen(c)?;
        let thread = crate::uiscreen::timeline_thread(c, screen);
        if thread == 0 {
            return None;
        }
        let frame = c.bus.read16(thread.wrapping_add(THREAD_FRAME)) as u32;
        let end = c.bus.read16(thread.wrapping_add(THREAD_END_FRAME)) as u32;
        let step = c.bus.read8(thread.wrapping_add(THREAD_STEP)) as i8 as i32;
        let running = c.bus.read16(thread.wrapping_add(THREAD_LAST_FRAME)) as u32 != frame;
        let moves = end == 0xffff || (step > 0 && frame < end) || (step < 0 && end < frame);
        if frame != clock || !running || !moves || step == 0 || frame.wrapping_sub(start) != cur {
            return None;
        }
        let next = (frame as i32 + step) as u32 & 0xffff;
        if next < start {
            return None;
        }
        (
            next - start,
            ssx3_game_base::tick::frame60_phase(c, thread, frame),
        )
    } else {
        let frame = c.bus.read16(anim.wrapping_add(ANIM_FRAME)) as u32;
        if frame != cur {
            return None;
        }
        (
            next_own_frame(c, anim, mode),
            ssx3_game_base::tick::frame60_phase(c, anim, frame),
        )
    };
    if phase == 0 || next >= count || next.abs_diff(cur) != 1 {
        return None;
    }
    Some((
        cur,
        next,
        phase as f32 / ssx3_game_base::tick::rate(c) as f32,
    ))
}

/// Set each channel of the animation on `target` to its value at frame `a` blended towards `b`
/// by `w`, through the target's setter.
fn set_channels(c: &mut Cpu, anim: u32, target: u32, a: u32, b: u32, w: f32) -> R<()> {
    let data = c.bus.read32(anim);
    let channels = c.bus.read32(anim.wrapping_add(4));
    let n = c.bus.read32(data.wrapping_add(4));
    for i in 0..n {
        let slot = channels.wrapping_add(i.wrapping_mul(4));
        let ch = c.bus.read32(slot);
        let param = if ch == 0 {
            0
        } else {
            c.bus.read16(ch.wrapping_add(CHAN_PARAM)) as u32
        };
        if param == PARAM_INT && w != 0.0 {
            continue;
        }
        let mut v = uianim_eval_channel(c, slot, a as u64);
        if w != 0.0 {
            let to = uianim_eval_channel(c, slot, b as u64);
            v = v + (to - v) * FpuF32::from_f32(w);
        }
        let vt = c.bus.read32(target.wrapping_add(TARGET_VTABLE));
        let delta = c.bus.read16(vt.wrapping_add(VT_DELTA)) as i16 as u32;
        let this = target.wrapping_add(delta);
        let setter = c.bus.read32(vt.wrapping_add(VT_SETTER));
        c.f[12] = v.0;
        call_full(c, setter, [sx(this), param as u64, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void UIAnim_Apply(UIAnim* self, UIObject* target, u8 mode, u16 clock)` (0x3975e0): apply
/// the frame when `cur` changed, evaluating each track and calling the target's setter. Above
/// 60 Hz the in-between channels are also blended per tick (off the guest clock), as the old
/// body does; at or below 60 Hz only the original runs.
pub fn ui_anim_apply(c: &mut Cpu, anim: u32, target: u32, mode: u64, clock: u64) -> R<()> {
    ui_anim_apply_original(c, anim, target, mode, clock)?;
    if ssx3_game_base::tick::rate(c) <= 60 {
        return Ok(());
    }
    let (g, f, hi, lo, fcr31) = (c.g, c.f, c.hi, c.lo, c.fcr31);
    let was = BLENDED.with(|b| b.borrow_mut().remove(&anim));
    let applied = c.bus.read16(anim.wrapping_add(ANIM_CUR)) as u32;
    let mode_byte = (mode as u32) & 0xff;
    let clock16 = (clock as u32) & 0xffff;
    let flow = off_the_clock(c, |c| match blend_frames(c, anim, mode_byte, clock16) {
        Some((cur, next, w)) => {
            BLENDED.with(|b| {
                let mut b = b.borrow_mut();
                if b.len() > 4096 {
                    b.clear();
                }
                b.insert(anim, cur);
            });
            set_channels(c, anim, target, cur, next, w)
        }
        None if was == Some(applied) => {
            let data = c.bus.read32(anim);
            if data != 0 && applied < c.bus.read16(data.wrapping_add(DATA_FRAME_COUNT)) as u32 {
                set_channels(c, anim, target, applied, applied, 0.0)
            } else {
                Ok(())
            }
        }
        None => Ok(()),
    });
    if flow.is_err() {
        return Err(Unwound);
    }
    (c.g, c.f, c.hi, c.lo, c.fcr31) = (g, f, hi, lo, fcr31);
    Ok(())
}

fn a_ui_anim_apply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_anim_apply(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

// --- UIAnim_SetData (0x397298). ----------------------------------------------------------------

/// `void UIAnim_SetData(void* slot, void* data)` (0x397298): store the low word of `data` at
/// `slot` (`sw`).
pub fn ui_anim_set_data(c: &mut Cpu, ptr: u32, value: u64) {
    c.sw(ptr, value);
}

fn a_ui_anim_set_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_anim_set_data(c, arg(c, 0), arg64(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- UIAnim_ctor (0x3972a0). -------------------------------------------------------------------

/// `UIAnim* UIAnim_ctor(UIAnim* self, UIAnimDesc* desc)` (0x3972a0): install the vtable and
/// default fields, then for a non-zero desc count allocate `count*4 + 0x10` bytes tagged
/// `D_00493D60`, store `count` at its head, zero the slot array at `+0x10`, store that array at
/// `self+4`, and fill each slot through `UIAnim_SetData` with the desc entries at `+0x10`
/// (stride from each entry's `u16` at `+4`). Returns the whole incoming `self`.
pub fn ui_anim_ctor(c: &mut Cpu, this_full: u64, desc_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(ANIM_VTABLE), ANIM_VTABLE_VALUE as u64);
    c.sh(this.wrapping_add(ANIM_CUR), 0xffff);
    c.sh(this.wrapping_add(ANIM_START), 0xffff);
    c.sw(this, desc_full);
    c.sw(this.wrapping_add(ANIM_TRACKS), 0);
    c.sh(this.wrapping_add(ANIM_FRAME), 0);
    let desc = desc_full as u32;
    let n = c.lw(desc.wrapping_add(DESC_COUNT));
    if n == 0 {
        return Ok(this_full);
    }
    let size = sx((n as u32) << 2);
    let size = sx((size as u32).wrapping_add(UI_ANIM_ARRAY_HEADER));
    let alloc = call_full(
        c,
        OPERATOR_NEW_UI,
        [size, UI_ANIM_ARRAY_TAG, UI_ANIM_ARRAY_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let ptr = alloc as u32;
    let arr = sx(ptr.wrapping_add(UI_ANIM_ARRAY_HEADER));
    c.sw(ptr, n);
    let mut v1 = sx((n as u32).wrapping_sub(1));
    let mut at = ptr.wrapping_add(UI_ANIM_ARRAY_HEADER);
    loop {
        c.sw(at, 0);
        v1 = sx((v1 as u32).wrapping_sub(1));
        let more = v1 != u64::MAX;
        at = at.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0039_7320);
            }
        } else {
            break;
        }
    }
    c.sw(this.wrapping_add(ANIM_TRACKS), arr);
    let desc_raw = c.lw(this);
    let count = c.lw((desc_raw as u32).wrapping_add(DESC_COUNT));
    let mut q = sx((desc_raw as u32).wrapping_add(DESC_ENTRIES));
    if count != 0 {
        let mut i: u32 = 0;
        loop {
            let arr_raw = c.lw(this.wrapping_add(ANIM_TRACKS));
            let off = sx(i.wrapping_shl(2));
            let next_i = sx(i.wrapping_add(1));
            i = next_i as u32;
            let slot = sx((arr_raw as u32).wrapping_add(off as u32));
            call_full(c, UI_ANIM_SET_DATA, [slot, q, 0, 0, 0, 0, 0, 0])?;
            let desc_reload = c.lw(this);
            let stride = c.lhu((q as u32).wrapping_add(DESC_ENTRY_STRIDE));
            let count_reload = c.lw((desc_reload as u32).wrapping_add(DESC_COUNT));
            let more = next_i < count_reload;
            q = sx((q as u32).wrapping_add(stride as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0039_7358);
            }
        }
    }
    Ok(this_full)
}

fn a_ui_anim_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_anim_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_7140,
        a_ui_anim_set_create_anim,
        "UIAnimSet_CreateAnim",
    ),
    (0x0039_71c8, a_uianim_eval_channel, "UIAnim_EvalChannel"),
    (
        0x0039_7278,
        a_uianim_get_frame_count_safe,
        "UIAnim_GetFrameCountSafe",
    ),
    (0x0039_73a8, a_ui_anim_dtor, "UIAnim_dtor"),
    (0x0039_7440, a_uianim_is_done, "UIAnim_IsDone"),
    (
        0x0039_7458,
        a_uianim_get_frame_count,
        "UIAnim_GetFrameCount",
    ),
    (0x0039_7468, a_uianim_set_play_mode, "UIAnim_SetPlayMode"),
    (0x0039_74b0, a_ui_anim_advance, "UIAnim_Advance"),
    (0x0039_75e0, a_ui_anim_apply, "UIAnim_Apply"),
    (0x0039_7298, a_ui_anim_set_data, "UIAnim_SetData"),
    (0x0039_72a0, a_ui_anim_ctor, "UIAnim_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uianimation`).
    const GATE: u32 = DATA + 0x3ff0;
    const MAGIC: u32 = 0x5e28_0002;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_ALLOC_RET: u32 = CFG + 0x00;
    const CFG_NEW_RET: u32 = CFG + 0x08;
    const CFG_EVAL_BITS: u32 = CFG + 0x10;
    const CFG_COUNT_RET: u32 = CFG + 0x18;
    const CFG_FREE_RET: u32 = CFG + 0x20;
    const CFG_DELETE_RET: u32 = CFG + 0x28;
    const THIS: u32 = BASE + 0x1000;
    const DATA_OBJ: u32 = BASE + 0x2000;
    const CHANS: u32 = BASE + 0x3000;
    const TARGET: u32 = BASE + 0x4000;
    const VTABLE: u32 = BASE + 0x5000;
    const CHAN_AREA: u32 = BASE + 0x7000;
    const ALLOC: u32 = BASE + 0x20000;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_anim_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_FREE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_DELETE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new_ui(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new_ui),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_NEW_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_ctor),
                ssx3_ee::s13::f_003972a0__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_eval(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_eval),
                ssx3_ee::s13::f_003971c8__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        c.f[0] = c.bus.read32(CFG_EVAL_BITS) ^ a0.rotate_left(7) ^ a1.rotate_left(3);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_count_safe(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_count_safe),
                ssx3_ee::s13::f_00397278__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        c.g[V0][0] = c.bus.read64(CFG_COUNT_RET) ^ (a0 as u64 & 0xffff);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_set_anim_param(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_set_anim_param),
                ssx3_ee::s13::f_003a0048__generated,
            );
        }
        c.g[V0][0] = c.f[12] as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_ui_anim_alloc,
                prev_cell(fake_ui_anim_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ui_anim_free,
                prev_cell(fake_ui_anim_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_ui_anim_delete,
                prev_cell(fake_ui_anim_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_ui,
                prev_cell(fake_operator_new_ui),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003972A0),
                fake_ui_anim_ctor,
                prev_cell(fake_ui_anim_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003971C8),
                fake_ui_anim_eval,
                prev_cell(fake_ui_anim_eval),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397278),
                fake_ui_anim_count_safe,
                prev_cell(fake_ui_anim_count_safe),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0048),
                fake_ui_object_set_anim_param,
                prev_cell(fake_ui_object_set_anim_param),
            );
        });
        c.bus.write32(GATE, MAGIC);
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

    // --- 1. UIAnimSet_CreateAnim (0x397140). ---------------------------------------------------
    // Branches: empty bank (count 0, returns 0); match at entry 0/1/2; no match after the walk;
    // entry strides 0x14/0x20/0x28; whole id with high bits matching a sign-extended entry id;
    // whole alloc answer forwarded through the ctor answer. Event back edge not reached at 60 Hz.

    pair_u64!(
        old_create_anim,
        new_create_anim,
        ssx3_ee::s13::f_00397140__generated,
        a_ui_anim_set_create_anim
    );

    #[test]
    fn ui_anim_set_create_anim_boundary() {
        const ENTRY: u32 = 0x0039_7140;
        fakes::boundary(old_create_anim, new_create_anim, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let desc = DATA_OBJ;
            put32(c, THIS, desc);
            let n = match seed % 8 {
                0 => 0,
                1 | 2 | 7 => 1,
                3 | 6 => 2,
                _ => 3,
            };
            put32(c, desc, n);
            let stride = [0x14u32, 0x20, 0x28][(seed % 3) as usize];
            for i in 0..3u32 {
                let e = desc + BANK_ENTRIES + i * stride;
                let id = if seed % 8 == 6 { 0xffff_fffe } else { i % 3 };
                put32(c, e + ENTRY_ID, id);
                put32(c, e + ENTRY_STRIDE, stride);
            }
            let hash = match seed % 8 {
                0 => 7u64,
                1 | 2 => 0,
                3 => 1,
                4 => 2,
                5 | 7 => 9,
                _ => 0xffff_ffff_ffff_fffe,
            };
            put64(c, CFG_ALLOC_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = hash;
        });
    }

    // --- 2. UIAnim_EvalChannel (0x3971c8). -----------------------------------------------------
    // Branches: null channel (0.0); count 0 and 1 (single, initial v = 0.0); count 2..5 with t
    // before/between/after the keys and past the last (loop end returns v); zero dt division;
    // signed key/initial values; negative/high-bit/whole t. Event back edge not reached at 60 Hz.

    fn old_eval_channel(c: &mut Cpu) {
        ssx3_ee::s13::f_003971c8__generated(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    fn new_eval_channel(c: &mut Cpu) {
        a_uianim_eval_channel(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    #[test]
    fn uianim_eval_channel_boundary() {
        const ENTRY: u32 = 0x0039_71c8;
        fakes::boundary_mapped(
            old_eval_channel,
            new_eval_channel,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let chan = DATA_OBJ;
                fill(c, &mut r, chan, 0x40 / 4);
                let null = seed % 7 == 0;
                put32(c, THIS, if null { 0 } else { chan });
                let count = match seed % 6 {
                    0 => 0u16,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 5,
                    _ => 4,
                };
                put16(c, chan + CHAN_COUNT, count);
                let init = if seed % 9 == 0 {
                    0x8000u16
                } else {
                    (r.next_u32() & 0xffff) as u16
                };
                put16(c, chan + CHAN_INITIAL, init);
                let dts = [1u16, 2, 3, 1, 4, 0];
                for i in 0..5u32 {
                    let k = chan + CHAN_KEYS + KEY_STRIDE * i;
                    let dt = if seed % 13 == 0 && i == 1 {
                        0
                    } else {
                        dts[((seed as usize) + i as usize) % dts.len()]
                    };
                    put16(c, k + KEY_DT, dt);
                    let val = if (seed + i) % 5 == 0 {
                        0x8000u16
                    } else {
                        (r.next_u32() & 0xffff) as u16
                    };
                    put16(c, k + KEY_VALUE, val);
                }
                let t_full = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 3,
                    3 => 1000,
                    4 => 0x0000_0001_0000_0001,
                    5 => 0xffff_ffff_ffff_ffff,
                    6 => 2,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = t_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 3. UIAnim_GetFrameCountSafe (0x397278). ----------------------------------------------
    // Branches: null pointer (0); present pointer with frame count 0, 1, 0x7fff, 0x8000 and
    // 0xffff.

    pair_u64!(
        old_count_safe,
        new_count_safe,
        ssx3_ee::s13::f_00397278__generated,
        a_uianim_get_frame_count_safe
    );

    #[test]
    fn uianim_get_frame_count_safe_boundary() {
        const ENTRY: u32 = 0x0039_7278;
        fakes::boundary_mapped(
            old_count_safe,
            new_count_safe,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                if seed % 3 == 0 {
                    put32(c, THIS, 0);
                } else {
                    put32(c, THIS, DATA_OBJ);
                    let count = match seed % 5 {
                        0 => 0u16,
                        1 => 1,
                        2 => 0x7fff,
                        3 => 0x8000,
                        _ => 0xffff,
                    };
                    put16(c, DATA_OBJ + DATA_FRAME_COUNT, count);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 4. UIAnim_dtor (0x3973a8). ------------------------------------------------------------
    // Branches: track array null/present; block count 0 and positive; flags bit 0 clear/set;
    // whole this forwarded to operator delete; high bits in `this` and `flags`. Event back edge
    // not reached at 60 Hz.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s13::f_003973a8__generated,
        a_ui_anim_dtor
    );

    #[test]
    fn ui_anim_dtor_boundary() {
        const ENTRY: u32 = 0x0039_73a8;
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x20 / 4);
            put32(c, THIS + ANIM_VTABLE, r.next_u32());
            let has_base = seed % 5 != 0;
            let block = DATA_OBJ;
            let base = block + 0x10;
            let count = [0u32, 1, 2, 5][(seed % 4) as usize];
            put32(c, block, count);
            put32(c, THIS + ANIM_TRACKS, if has_base { base } else { 0 });
            put64(c, CFG_FREE_RET, full64(&mut r));
            put64(c, CFG_DELETE_RET, full64(&mut r));
            let flags = (high_bits(&mut r, seed) & !1u64) | ((seed / 5) & 1) as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags;
        });
    }

    // --- 5. UIAnim_IsDone (0x397440). ----------------------------------------------------------
    // Branches: signed frame below/equal/above the unsigned count, including negative signed
    // frames (0x8000/0xffff) and high-bit counts.

    pair_u64!(
        old_is_done,
        new_is_done,
        ssx3_ee::s13::f_00397440__generated,
        a_uianim_is_done
    );

    #[test]
    fn uianim_is_done_boundary() {
        const ENTRY: u32 = 0x0039_7440;
        fakes::boundary_mapped(
            old_is_done,
            new_is_done,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, THIS, DATA_OBJ);
                let frame = match seed % 8 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0x7fff,
                    3 => 0x8000,
                    4 => 0xffff,
                    5 => (r.next_u32() & 0x7fff) as u16,
                    6 => (r.next_u32() | 0x8000) as u16,
                    _ => r.next_u32() as u16,
                };
                let count = match (seed / 8) % 6 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0x7fff,
                    3 => 0x8000,
                    4 => 0xffff,
                    _ => r.next_u32() as u16,
                };
                put16(c, THIS + ANIM_FRAME, frame);
                put16(c, DATA_OBJ + DATA_FRAME_COUNT, count);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. UIAnim_GetFrameCount (0x397458). ---------------------------------------------------
    // Branches: signed frame count 0, positive, 0x8000 and 0xffff (negative sign-extended).

    pair_u64!(
        old_get_frame_count,
        new_get_frame_count,
        ssx3_ee::s13::f_00397458__generated,
        a_uianim_get_frame_count
    );

    #[test]
    fn uianim_get_frame_count_boundary() {
        const ENTRY: u32 = 0x0039_7458;
        fakes::boundary_mapped(
            old_get_frame_count,
            new_get_frame_count,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, THIS, DATA_OBJ);
                let count = match seed % 6 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0x7fff,
                    3 => 0x8000,
                    4 => 0xffff,
                    _ => r.next_u32() as u16,
                };
                put16(c, DATA_OBJ + DATA_FRAME_COUNT, count);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. UIAnim_SetPlayMode (0x397468). -----------------------------------------------------
    // Branches: modes 0..7 (mode 0 writes start; mode 2 writes dir=1 and count-1; other modes
    // clear dir/frame); counts 0/1/5/0x8000/0xffff; high bits in mode/loops; v0 1 vs 2.

    pair_u64!(
        old_set_play_mode,
        new_set_play_mode,
        ssx3_ee::s13::f_00397468__generated,
        a_uianim_set_play_mode
    );

    #[test]
    fn uianim_set_play_mode_boundary() {
        const ENTRY: u32 = 0x0039_7468;
        fakes::boundary_mapped(
            old_set_play_mode,
            new_set_play_mode,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x20 / 4);
                put32(c, THIS, DATA_OBJ);
                let count = match seed % 5 {
                    0 => 0u16,
                    1 => 1,
                    2 => 5,
                    3 => 0x8000,
                    _ => 0xffff,
                };
                put16(c, DATA_OBJ + DATA_FRAME_COUNT, count);
                put16(c, THIS + ANIM_FRAME, r.next_u32() as u16);
                put16(c, THIS + ANIM_START, r.next_u32() as u16);
                put8(c, THIS + ANIM_DIR, r.next_u32() as u8);
                let mode = match seed % 9 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    7 => 7,
                    _ => 0x8000_0003,
                };
                let loops = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x1234,
                    3 => 0xffff,
                    _ => 0x8000_abc0,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | mode as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 2) | loops as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 8. UIAnim_Advance (0x3974b0). ---------------------------------------------------------
    // Branches: data null; modes 0..7 (0 no-op); mode 1 forward in range, overflow with wrap
    // clear (clamp count-1) and set (0), signed 0x8000 frame; mode 2 backward non-negative,
    // underflow to 0 and wrap to count-1, 0xffff/0x8000 frames; mode 3 bounce forward in range
    // and overflow (dir=1, count-1), backward with dir=1 reset at negative frame, dir=2 and
    // dir=0xff no reset; high flags bits masked. Event back edge not reached at 60 Hz.

    pair_void!(
        old_advance,
        new_advance,
        ssx3_ee::s13::f_003974b0__generated,
        a_ui_anim_advance
    );

    #[test]
    fn ui_anim_advance_boundary() {
        const ENTRY: u32 = 0x0039_74b0;
        fakes::boundary_mapped(
            old_advance,
            new_advance,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x20 / 4);
                let data = DATA_OBJ;
                fill(c, &mut r, data, 0x20 / 4);
                put32(c, THIS, if seed % 11 == 0 { 0 } else { data });
                let count = [0u16, 1, 2, 3, 5, 8][((seed / 11) % 6) as usize];
                put16(c, data + DATA_FRAME_COUNT, count);
                let frame = match (seed / 3) % 10 {
                    0 => 0u16,
                    1 => 1,
                    2 => 2,
                    3 => 0x7fff,
                    4 => 0x8000,
                    5 => 0xffff,
                    6 => count,
                    7 => count.wrapping_sub(1),
                    8 => 4,
                    _ => (r.next_u32() & 0xffff) as u16,
                };
                put16(c, THIS + ANIM_FRAME, frame);
                let dir = match seed % 6 {
                    0 => 0u8,
                    1 => 1,
                    2 => 2,
                    3 => 0xff,
                    4 => 0x80,
                    _ => r.next_u32() as u8,
                };
                put8(c, THIS + ANIM_DIR, dir);
                let mode = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    _ => 7,
                };
                let wrap = if (seed / 8) % 2 == 0 { 0u32 } else { 8 };
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | (mode | wrap) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Above 60 Hz a looping animation steps at 60 frames per second: one frame per tick at 60,
    /// one per four ticks at 240.
    #[test]
    fn ui_anim_advance_rate() {
        for (hz, ticks) in [(60u32, 60u32), (240, 240)] {
            let mut c = crate::difftest::fresh();
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            let anim = BASE + 0x400;
            let data = BASE + 0x600;
            c.bus.write32(anim, data);
            c.bus.write16(data + DATA_FRAME_COUNT, 1000);
            c.bus.write16(anim + ANIM_FRAME, 0);
            c.bus.write8(anim + ANIM_DIR, 0);
            for t in 1..=ticks {
                let app = c.bus.read32(ssx3_game_base::tick::APPMAN_PTR);
                c.bus.write32(app + ssx3_game_base::tick::APPMAN_VSYNC, t);
                c.g[A0][0] = anim as u64;
                c.g[A1][0] = 1;
                c.g[RA][0] = sx(0x0010_0000);
                a_ui_anim_advance(&mut c);
                assert_eq!(c.pc, 0x0010_0000);
            }
            assert_eq!(c.bus.read16(anim + ANIM_FRAME), 60, "{hz} Hz");
        }
    }

    // --- 9. UIAnim_Apply (0x3975e0). -----------------------------------------------------------
    // Branches at 60 Hz: timeline start 0xffff; start present with clock before start; frame
    // unchanged; frame moved with cur==frame; cur!=frame with frame>=count; track count 0/1/2/3
    // with calls and frame writes; own clock cur==frame, cur!=frame, loop, frame>=count, 0x8000
    // frame/cur signed comparisons. Event back edge not reached at 60 Hz.

    pair_void!(
        old_apply,
        new_apply,
        ssx3_ee::s13::f_003975e0__generated,
        a_ui_anim_apply
    );

    #[test]
    fn ui_anim_apply_boundary() {
        const ENTRY: u32 = 0x0039_75e0;
        fakes::boundary(old_apply, new_apply, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x20 / 4);
            fill(c, &mut r, DATA_OBJ, 0x20 / 4);
            fill(c, &mut r, TARGET, 0x20 / 4);
            fill(c, &mut r, VTABLE, 0x80 / 4);
            put32(c, THIS, DATA_OBJ);
            put32(c, THIS + ANIM_TRACKS, CHANS);
            put32(c, TARGET + TARGET_VTABLE, VTABLE);
            let delta = [0i16, 0x10, -0x10][((seed / 16) % 3) as usize];
            put16(c, VTABLE + VT_DELTA, delta as u16);
            put32(c, VTABLE + VT_SETTER, 0x003a_0048);
            put64(c, CFG_EVAL_BITS, r.next_u32() as u64);
            put64(c, CFG_COUNT_RET, full64(&mut r));
            let (mode, start, frame, cur, clock, count, n) = match seed % 16 {
                0 => (0u32, 0xffffu16, 0u16, 0u16, 0u32, 4u16, 0u32),
                1 => (0, 0xffff, 1, 0, 0, 4, 0),
                2 => (0, 0xffff, 1, 0, 0, 4, 2),
                3 => (0, 0xffff, 1, 0, 0, 0, 0),
                4 => (0, 5, 0, 0, 2, 4, 0),
                5 => (0, 3, 2, 0, 5, 4, 0),
                6 => (0, 3, 2, 3, 6, 4, 0),
                7 => (0, 2, 1, 1, 6, 6, 0),
                8 => (0, 2, 1, 1, 6, 6, 3),
                9 => (0, 2, 1, 1, 6, 4, 1),
                10 => (1, 0xffff, 2, 2, 0, 6, 0),
                11 => (1, 0xffff, 2, 1, 0, 8, 0),
                12 => (2, 0xffff, 0, 1, 0, 3, 2),
                13 => (3, 0xffff, 3, 0, 0, 2, 1),
                14 => (1, 0xffff, 0x8000, 0, 0, 1, 0),
                _ => (0, 0xffff, 0x8000, 0x8000, 0, 1, 0),
            };
            put32(c, DATA_OBJ + DATA_TRACK_COUNT, n);
            put16(c, DATA_OBJ + DATA_FRAME_COUNT, count);
            put16(c, THIS + ANIM_FRAME, frame);
            put16(c, THIS + ANIM_CUR, cur);
            put16(c, THIS + ANIM_START, start);
            for i in 0..n {
                let slot = CHANS + 4 * i;
                let ch = CHAN_AREA + 0x40 * i;
                put32(c, slot, ch);
                put16(
                    c,
                    ch + CHAN_PARAM,
                    [0u16, 1, 12, 0xffff][((seed + i) % 4) as usize],
                );
                put16(c, ch + CHAN_COUNT, 2);
                put16(c, ch + CHAN_INITIAL, 0);
                put16(c, ch + CHAN_KEYS, 10);
                put16(c, ch + CHAN_KEYS + KEY_VALUE, 100);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | TARGET as u64;
            c.g[A2][0] = high_bits(&mut r, seed + 2) | mode as u64;
            c.g[A3][0] = high_bits(&mut r, seed + 3) | clock as u64;
        });
    }

    /// A 20-frame animation whose one channel (parameter 0, the target's `+0x44`) goes 0 to 100
    /// over frames 0-10, on a target whose setter is `UIObject_SetAnimParam`. Returns
    /// (anim, target).
    fn apply_fixture_at(c: &mut Cpu, start: u16, base: u32) -> (u32, u32) {
        let (anim, data, chans, chan) = (base + 0x100, base + 0x200, base + 0x300, base + 0x400);
        let (target, vt) = (base + 0x500, base + 0x600);
        c.bus.write32(anim, data);
        c.bus.write32(anim + ANIM_TRACKS, chans);
        c.bus.write16(anim + ANIM_CUR, 0xffff);
        c.bus
            .write16(anim + ANIM_FRAME, if start == 0xffff { 0 } else { 0xffff });
        c.bus.write16(anim + ANIM_START, start);
        c.bus.write8(anim + ANIM_DIR, 0);
        c.bus.write16(data + DATA_FRAME_COUNT, 20);
        c.bus.write32(data + DATA_TRACK_COUNT, 1);
        c.bus.write32(chans, chan);
        c.bus.write16(chan + CHAN_PARAM, 0);
        c.bus.write16(chan + CHAN_COUNT, 2);
        c.bus.write16(chan + CHAN_INITIAL, 0);
        c.bus.write16(chan + CHAN_KEYS, 10);
        c.bus.write16(chan + CHAN_KEYS + KEY_VALUE, 100);
        c.bus.write32(target + TARGET_VTABLE, vt);
        c.bus.write16(vt + VT_DELTA, 0);
        c.bus.write32(vt + VT_SETTER, 0x003a_0048);
        (anim, target)
    }

    fn apply(c: &mut Cpu, anim: u32, target: u32, mode: u32, clock: u32) -> f32 {
        c.pc = 0x0039_75e0;
        c.g[A0][0] = anim as u64;
        c.g[A1][0] = target as u64;
        c.g[A2][0] = mode as u64;
        c.g[A3][0] = clock as u64;
        c.g[RA][0] = sx(0x0010_0000);
        a_ui_anim_apply(c);
        assert_eq!(c.pc, 0x0010_0000);
        f32::from_bits(c.bus.read32(target + 0x44))
    }

    // --- 10. UIAnim_SetData (0x397298). --------------------------------------------------------
    // Branches: leaf store of the low word of the whole value at the aligned pointer; high bits
    // of pointer/value dropped, surrounding words unchanged.

    pair_void!(
        old_set_data,
        new_set_data,
        ssx3_ee::s13::f_00397298__generated,
        a_ui_anim_set_data
    );

    #[test]
    fn ui_anim_set_data_boundary() {
        const ENTRY: u32 = 0x0039_7298;
        fakes::boundary_mapped(
            old_set_data,
            new_set_data,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x20 / 4);
                let value = full64(&mut r);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = value;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 11. UIAnim_ctor (0x3972a0). -----------------------------------------------------------
    // Branches: desc count 0 (no allocation, no SetData) and 1..3 (allocation, head count,
    // zeroed slots, SetData per entry, entry strides 0x10/0x18/0x20); allocator answer with
    // high bits truncated to its low pointer word; whole self returned (with high bits). The
    // duplicate `count == 0` guard inside the allocation path is unreachable. Event back edges
    // not reached at 60 Hz.

    pair_u64!(
        old_ctor,
        new_ctor,
        ssx3_ee::s13::f_003972a0__generated,
        a_ui_anim_ctor
    );

    #[test]
    fn ui_anim_ctor_boundary() {
        const ENTRY: u32 = 0x0039_72a0;
        fakes::boundary(old_ctor, new_ctor, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x20 / 4);
            fill(c, &mut r, DATA_OBJ, 0x100 / 4);
            let n = [0u32, 1, 2, 3][(seed % 4) as usize];
            put32(c, DATA_OBJ + DESC_COUNT, n);
            let stride = [0x10u32, 0x18, 0x20][(seed % 3) as usize];
            for i in 0..3u32 {
                let q = DATA_OBJ + DESC_ENTRIES + i * stride;
                put16(c, q + DESC_ENTRY_STRIDE, stride as u16);
                put32(c, q, r.next_u32());
            }
            put64(c, CFG_NEW_RET, high_bits(&mut r, seed) | ALLOC as u64);
            c.g[A0][0] = high_bits(&mut r, seed + 1) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 2) | DATA_OBJ as u64;
        });
    }

    // --- Rate tests for UIAnim_Advance / UIAnim_Apply (typed only, 60 Hz boundary separate). ----

    fn advance(c: &mut Cpu, anim: u32) {
        c.g[A0][0] = anim as u64;
        c.g[A1][0] = 1;
        c.g[RA][0] = sx(0x0010_0000);
        a_ui_anim_advance(c);
        assert_eq!(c.pc, 0x0010_0000);
    }

    /// A counting setter behind `apply_fixture_at` (the setter is the miss fake).
    fn counting_fixture(c: &mut Cpu, base: u32) -> (u32, u32) {
        use crate::difftest::fakes::{FAKE, LOG_COUNT, LOG_UNWIND_AT, fake_call};
        let (anim, target) = apply_fixture_at(c, 0xffff, base);
        c.bus.write32(base + 0x600 + VT_SETTER, FAKE);
        c.hooks.miss = fake_call;
        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
        c.bus.write32(LOG_COUNT, 0);
        (anim, target)
    }

    /// A widget animation with its own clock (`UIObject_UpdateAnim`: apply, then advance) moves
    /// every tick at any rate, at 60 frames per second: at 60 the original's 0, 10, 20, ...;
    /// at 120/240 also the in-between values.
    #[test]
    fn ui_anim_apply_moves_every_tick() {
        BLENDED.with(|b| b.borrow_mut().clear());
        for (idx, hz) in [60u32, 120, 240].into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            crate::difftest::elf_image(&mut c);
            c.bus.write32(GATE, 0);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            let base = BASE + 0x20000 + idx as u32 * 0x1000;
            let (anim, target) = apply_fixture_at(&mut c, 0xffff, base);
            let k = hz / 60;
            for t in 0..8 * k {
                let v = apply(&mut c, anim, target, 1, 0);
                let want = if t == 0 {
                    0.0
                } else {
                    10.0 * (1.0 + (t - 1) as f32 / k as f32)
                };
                assert!((v - want).abs() < 1e-3, "{hz} Hz tick {t}: {v} != {want}");
                advance(&mut c, anim);
            }
        }
    }

    /// Above 60 each tick sets the channel once: the original on a step tick (the frame's
    /// values), the blend between steps; a step after a blended tick is not set again.
    #[test]
    fn ui_anim_apply_sets_each_channel_once_per_tick() {
        use crate::difftest::fakes::LOG_COUNT;
        let mut c = crate::difftest::fresh();
        c.bus.write32(GATE, 0);
        ssx3_game_base::tick::set_for_test(&mut c, 120);
        BLENDED.with(|b| b.borrow_mut().clear());
        let base = BASE + 0x23000;
        let (anim, target) = counting_fixture(&mut c, base);
        for t in 0..16u32 {
            c.bus.write32(LOG_COUNT, 0);
            apply(&mut c, anim, target, 1, 0);
            assert_eq!(c.bus.read32(LOG_COUNT), 1, "tick {t}: setter calls");
            advance(&mut c, anim);
        }
    }

    /// Dropping from 120 to 60 on a blended frame applies nothing: the early return keeps the
    /// blended values and the blend entry.
    #[test]
    fn ui_anim_apply_returns_early_below_60() {
        use crate::difftest::fakes::LOG_COUNT;
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        c.bus.write32(GATE, 0);
        ssx3_game_base::tick::set_for_test(&mut c, 120);
        BLENDED.with(|b| b.borrow_mut().clear());
        let base = BASE + 0x24000;
        let (anim, target) = counting_fixture(&mut c, base);
        apply(&mut c, anim, target, 1, 0);
        advance(&mut c, anim);
        apply(&mut c, anim, target, 1, 0);
        advance(&mut c, anim);
        apply(&mut c, anim, target, 1, 0);
        ssx3_game_base::tick::set_for_test(&mut c, 60);
        c.bus.write32(LOG_COUNT, 0);
        apply(&mut c, anim, target, 1, 0);
        assert_eq!(c.bus.read32(LOG_COUNT), 0, "60 Hz apply: setter calls");
        assert!(
            BLENDED.with(|b| b.borrow().contains_key(&anim)),
            "60 Hz apply: blend entry kept"
        );
    }

    /// The blend is off the guest's clock: on a blended tick no event is delivered inside the
    /// apply, the clock is put back, and a requested event stays due.
    #[test]
    fn ui_anim_apply_blends_off_the_clock() {
        use crate::difftest::fakes::{FAKE, LOG_UNWIND_AT, fake_call};
        thread_local! {
            static SEEN: std::cell::Cell<(u32, u64)> = const { std::cell::Cell::new((0, 0)) };
        }
        fn event(c: &mut Cpu) -> bool {
            c.next_event = u64::MAX;
            SEEN.with(|s| s.set((s.get().0 + 1, c.cycles)));
            false
        }
        fn setter_with_check(c: &mut Cpu, target: u32) {
            if event_due(c) {
                deliver_event_here(c, target);
            }
            fake_call(c, target);
        }
        let base = BASE + 0x25000;
        let setup = |c: &mut Cpu| {
            ssx3_game_base::tick::set_for_test(c, 120);
            let (anim, target) = apply_fixture_at(c, 0xffff, base);
            c.bus.write32(base + 0x600 + VT_SETTER, FAKE);
            c.hooks.miss = setter_with_check;
            c.hooks.event = event;
            c.bus.write32(LOG_UNWIND_AT, u32::MAX);
            (anim, target)
        };
        BLENDED.with(|b| b.borrow_mut().clear());
        let mut q = crate::difftest::fresh();
        let (anim, target) = setup(&mut q);
        apply(&mut q, anim, target, 1, 0);
        let before = q.cycles;
        apply(&mut q, anim, target, 1, 0);
        let original = q.cycles - before;
        assert!(BLENDED.with(|b| !b.borrow().contains_key(&anim)));
        let mut c = crate::difftest::fresh();
        let (anim, target) = setup(&mut c);
        let mut blends = 0;
        for t in 0..16u32 {
            c.next_event = c.cycles;
            let (events, before) = (SEEN.with(|s| s.get().0), c.cycles);
            apply(&mut c, anim, target, 1, 0);
            if BLENDED.with(|b| b.borrow().contains_key(&anim)) {
                blends += 1;
                let (inside, _) = SEEN.with(|s| s.get());
                assert_eq!(inside, events, "tick {t}: event delivered in the blend");
                assert_eq!(
                    c.cycles - before,
                    original,
                    "tick {t}: blend cycles counted"
                );
                assert!(event_due(&c), "tick {t}: held event lost");
                deliver_event_here(&mut c, 0x0010_0000);
                assert_eq!(SEEN.with(|s| s.get()), (events + 1, before + original));
            }
            advance(&mut c, anim);
        }
        assert_eq!(blends, 7, "blended ticks");
    }

    /// A request made inside the blend (an interrupt raised by a store in the setter) is kept:
    /// right after the blend the event is due at the clock the blend put back.
    #[test]
    fn ui_anim_apply_blend_keeps_event_requests() {
        use crate::difftest::fakes::{FAKE, LOG_UNWIND_AT, fake_call};
        fn no_event(_: &mut Cpu) -> bool {
            false
        }
        fn setter_requesting(c: &mut Cpu, target: u32) {
            c.cycles += 40;
            c.request_event();
            fake_call(c, target);
        }
        // With charges as time, and as the game runs: charges pile up on a clock that stands.
        for game in [false, true] {
            let mut c = crate::difftest::fresh();
            c.bus.write32(GATE, 0);
            ssx3_game_base::tick::set_for_test(&mut c, 120);
            BLENDED.with(|b| b.borrow_mut().clear());
            let base = BASE + 0x26000;
            let (anim, target) = apply_fixture_at(&mut c, 0xffff, base);
            c.bus.write32(base + 0x600 + VT_SETTER, FAKE);
            c.hooks.miss = setter_requesting;
            c.hooks.event = no_event;
            c.bus.write32(LOG_UNWIND_AT, u32::MAX);
            c.clock = game.then_some(c.cycles);
            let mut blends = 0;
            for t in 0..16u32 {
                c.cycles += 1000;
                c.next_event = c.now() + 1_000_000;
                apply(&mut c, anim, target, 1, 0);
                if BLENDED.with(|b| b.borrow().contains_key(&anim)) {
                    blends += 1;
                    assert_eq!(c.next_event, c.now(), "tick {t}: request lost");
                }
                advance(&mut c, anim);
            }
            assert_eq!(blends, 7, "blended ticks");
        }
    }

    /// At or below 60 Hz the blend never runs: a widget animation keeps the original's
    /// applied values, one frame per tick.
    #[test]
    fn ui_anim_apply_below_sixty_keeps_original() {
        BLENDED.with(|b| b.borrow_mut().clear());
        for (idx, hz) in [30u32, 45, 60].into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            crate::difftest::elf_image(&mut c);
            c.bus.write32(GATE, 0);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            let base = BASE + 0x27000 + idx as u32 * 0x1000;
            let (anim, target) = apply_fixture_at(&mut c, 0xffff, base);
            for t in 0..8u32 {
                let v = apply(&mut c, anim, target, 1, 0);
                assert!((v - 10.0 * t as f32).abs() < 1e-3, "{hz} Hz tick {t}: {v}");
                advance(&mut c, anim);
            }
        }
    }

    /// A widget animation on the screen's timeline (mode 0, start frame 0) moves every tick
    /// too: the timeline thread steps once per 60 Hz frame, the values between follow its
    /// clock; a thread that stops leaves the widget at its last frame's value.
    #[test]
    fn ui_anim_apply_follows_the_timeline() {
        BLENDED.with(|b| b.borrow_mut().clear());
        for (idx, hz) in [60u32, 120, 240].into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            crate::difftest::elf_image(&mut c);
            c.bus.write32(GATE, 0);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            let base = BASE + 0x2a000 + idx as u32 * 0x1000;
            let (anim, target) = apply_fixture_at(&mut c, 0, base);
            let screen = base + 0x800;
            let thread = base + 0x900;
            let sentinel = base + 0xa00;
            c.bus.write32(screen + 0x1c, thread);
            c.bus.write32(thread, screen + 0x18);
            c.bus.write32(thread + 4, sentinel);
            c.bus.write32(sentinel + 4, sentinel);
            c.bus.write32(thread + 0x10, 1 << 25);
            c.bus.write16(thread + 0xc, 0);
            c.bus.write16(thread + 0xe, 0xffff);
            c.bus.write16(thread + 0x10, 6);
            c.bus.write8(thread + 0x12, 1);
            let k = hz / 60;
            for t in 0..10 * k {
                let f = c.bus.read16(thread + 0xc) as u32;
                if c.bus.read16(thread + 0xe) as u32 != f
                    && ssx3_game_base::tick::frame60_due(&mut c, thread, f)
                {
                    c.bus.write16(thread + 0xe, f as u16);
                    let next = if f < 6 { f + 1 } else { f };
                    c.bus.write16(thread + 0xc, next as u16);
                    ssx3_game_base::tick::frame60_ran(&mut c, thread, next);
                }
                let clock = c.bus.read16(thread + 0xc) as u32;
                let mut v = 0.0;
                crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
                    v = apply(c, anim, target, 0, clock);
                });
                let want = 10.0 * (1.0 + t as f32 / k as f32).min(6.0);
                assert!((v - want).abs() < 1e-3, "{hz} Hz tick {t}: {v} != {want}");
            }
        }
    }

    /// A timeline thread stepping more than one frame at a time never blends: the widget holds
    /// each stepped frame's value, forward and in reverse.
    #[test]
    fn ui_anim_apply_timeline_guards_multi_step() {
        BLENDED.with(|b| b.borrow_mut().clear());
        for (idx, (step, start_frame)) in [(2i32, 0u32), (-2, 6)].into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            crate::difftest::elf_image(&mut c);
            c.bus.write32(GATE, 0);
            ssx3_game_base::tick::set_for_test(&mut c, 120);
            let base = BASE + 0x2d000 + idx as u32 * 0x1000;
            let (anim, target) = apply_fixture_at(&mut c, 0, base);
            let screen = base + 0x800;
            let thread = base + 0x900;
            let sentinel = base + 0xa00;
            c.bus.write32(screen + 0x1c, thread);
            c.bus.write32(thread, screen + 0x18);
            c.bus.write32(thread + 4, sentinel);
            c.bus.write32(sentinel + 4, sentinel);
            c.bus.write32(thread + 0x10, 1 << 25);
            c.bus.write16(thread + 0xc, start_frame as u16);
            c.bus.write16(thread + 0xe, 0xffff);
            c.bus.write16(thread + 0x10, 6);
            c.bus.write8(thread + 0x12, step as u8);
            for t in 0..8u32 {
                let f = c.bus.read16(thread + 0xc) as u32;
                if c.bus.read16(thread + 0xe) as u32 != f
                    && ssx3_game_base::tick::frame60_due(&mut c, thread, f)
                {
                    c.bus.write16(thread + 0xe, f as u16);
                    let next = (f as i32 + step).clamp(0, 6) as u16;
                    c.bus.write16(thread + 0xc, next);
                    ssx3_game_base::tick::frame60_ran(&mut c, thread, next as u32);
                }
                let clock = c.bus.read16(thread + 0xc) as u32;
                let mut v = 0.0;
                crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
                    v = apply(c, anim, target, 0, clock);
                });
                let want = 10.0 * clock as f32;
                assert!(
                    (v - want).abs() < 1e-3,
                    "step {step} tick {t}: {v} != {want}"
                );
            }
        }
    }

    /// Two animations blending at once keep both blend entries.
    #[test]
    fn ui_anim_apply_blend_keeps_both_entries() {
        let mut c = crate::difftest::fresh();
        c.bus.write32(GATE, 0);
        ssx3_game_base::tick::set_for_test(&mut c, 120);
        BLENDED.with(|b| b.borrow_mut().clear());
        let (anim1, target1) = counting_fixture(&mut c, BASE + 0x2f000);
        let (anim2, target2) = counting_fixture(&mut c, BASE + 0x30000);
        for (anim, target) in [(anim1, target1), (anim2, target2)] {
            apply(&mut c, anim, target, 1, 0);
            advance(&mut c, anim);
            apply(&mut c, anim, target, 1, 0);
            advance(&mut c, anim);
            apply(&mut c, anim, target, 1, 0);
        }
        assert_eq!(BLENDED.with(|b| b.borrow().len()), 2, "both blends kept");
    }

    /// A timeline stopped right after a blend restores the frame's own values on the next
    /// apply (and a count shrunk to the applied frame does not call the setter).
    #[test]
    fn ui_anim_apply_restores_stopped_timeline_frame() {
        use crate::difftest::fakes::{FAKE, LOG_COUNT, LOG_UNWIND_AT, fake_call};
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        c.bus.write32(GATE, 0);
        ssx3_game_base::tick::set_for_test(&mut c, 120);
        BLENDED.with(|b| b.borrow_mut().clear());
        let base = BASE + 0x31000;
        let (anim, target) = apply_fixture_at(&mut c, 0, base);
        let screen = base + 0x800;
        let thread = base + 0x900;
        let sentinel = base + 0xa00;
        c.bus.write32(screen + 0x1c, thread);
        c.bus.write32(thread, screen + 0x18);
        c.bus.write32(thread + 4, sentinel);
        c.bus.write32(sentinel + 4, sentinel);
        c.bus.write32(thread + 0x10, 1 << 25);
        c.bus.write16(thread + 0xc, 0);
        c.bus.write16(thread + 0xe, 0xffff);
        c.bus.write16(thread + 0x10, 6);
        c.bus.write8(thread + 0x12, 1);
        c.bus.write32(base + 0x600 + VT_SETTER, FAKE);
        c.hooks.miss = fake_call;
        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
        for _ in 0..8u32 {
            let f = c.bus.read16(thread + 0xc) as u32;
            if c.bus.read16(thread + 0xe) as u32 != f
                && ssx3_game_base::tick::frame60_due(&mut c, thread, f)
            {
                c.bus.write16(thread + 0xe, f as u16);
                let next = if f < 6 { f + 1 } else { f };
                c.bus.write16(thread + 0xc, next as u16);
                ssx3_game_base::tick::frame60_ran(&mut c, thread, next);
            }
            let clock = c.bus.read16(thread + 0xc) as u32;
            crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
                apply(c, anim, target, 0, clock);
            });
            if BLENDED.with(|b| b.borrow().contains_key(&anim)) {
                break;
            }
        }
        assert!(
            BLENDED.with(|b| b.borrow().contains_key(&anim)),
            "no blend happened"
        );
        let f = c.bus.read16(thread + 0xc);
        c.bus.write16(thread + 0xe, f);
        c.bus.write32(LOG_COUNT, 0);
        crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
            apply(c, anim, target, 0, f as u32);
        });
        assert_eq!(c.bus.read32(LOG_COUNT), 1, "stopped apply: setter calls");
        c.bus.write16(thread + 0xc, 0);
        c.bus.write16(thread + 0xe, 0xffff);
        for _ in 0..10u32 {
            let f = c.bus.read16(thread + 0xc) as u32;
            if c.bus.read16(thread + 0xe) as u32 != f
                && ssx3_game_base::tick::frame60_due(&mut c, thread, f)
            {
                c.bus.write16(thread + 0xe, f as u16);
                let next = if f < 6 { f + 1 } else { f };
                c.bus.write16(thread + 0xc, next as u16);
                ssx3_game_base::tick::frame60_ran(&mut c, thread, next);
            }
            let clock = c.bus.read16(thread + 0xc) as u32;
            crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
                apply(c, anim, target, 0, clock);
            });
            if BLENDED.with(|b| b.borrow().contains_key(&anim)) {
                break;
            }
        }
        assert!(
            BLENDED.with(|b| b.borrow().contains_key(&anim)),
            "no re-blend happened"
        );
        let data = c.bus.read32(anim);
        let applied = c.bus.read16(anim + ANIM_CUR);
        c.bus.write16(data + DATA_FRAME_COUNT, applied);
        let f = c.bus.read16(thread + 0xc);
        c.bus.write16(thread + 0xe, f);
        c.bus.write32(LOG_COUNT, 0);
        crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
            apply(c, anim, target, 0, f as u32);
        });
        assert_eq!(
            c.bus.read32(LOG_COUNT),
            0,
            "shrunk-count apply: setter calls"
        );
    }

    /// The same restore on a thread with no end (`+0x10` 0xffff): the widget blends from frame
    /// f toward f+1 on the off tick, the script stops the thread at f, and the next apply puts
    /// the frame's own values back.
    #[test]
    fn ui_anim_apply_restores_stopped_endless_timeline_frame() {
        use crate::difftest::fakes::{FAKE, LOG_COUNT, LOG_UNWIND_AT, fake_call};
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        c.bus.write32(GATE, 0);
        ssx3_game_base::tick::set_for_test(&mut c, 120);
        BLENDED.with(|b| b.borrow_mut().clear());
        let base = BASE + 0x32000;
        let (anim, target) = apply_fixture_at(&mut c, 0, base);
        let screen = base + 0x800;
        let thread = base + 0x900;
        let sentinel = base + 0xa00;
        c.bus.write32(screen + 0x1c, thread);
        c.bus.write32(thread, screen + 0x18);
        c.bus.write32(thread + 4, sentinel);
        c.bus.write32(sentinel + 4, sentinel);
        c.bus.write32(thread + 0x10, 1 << 25);
        c.bus.write16(thread + 0xc, 0);
        c.bus.write16(thread + 0xe, 0xffff);
        c.bus.write16(thread + 0x10, 0xffff);
        c.bus.write8(thread + 0x12, 1);
        c.bus.write32(base + 0x600 + VT_SETTER, FAKE);
        c.hooks.miss = fake_call;
        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
        for _ in 0..10u32 {
            let f = c.bus.read16(thread + 0xc) as u32;
            if c.bus.read16(thread + 0xe) as u32 != f
                && ssx3_game_base::tick::frame60_due(&mut c, thread, f)
            {
                c.bus.write16(thread + 0xe, f as u16);
                c.bus.write16(thread + 0xc, (f + 1) as u16);
                ssx3_game_base::tick::frame60_ran(&mut c, thread, f + 1);
            }
            let clock = c.bus.read16(thread + 0xc) as u32;
            crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
                apply(c, anim, target, 0, clock);
            });
            if BLENDED.with(|b| b.borrow().contains_key(&anim)) {
                break;
            }
        }
        assert!(
            BLENDED.with(|b| b.borrow().contains_key(&anim)),
            "no blend happened"
        );
        let f = c.bus.read16(thread + 0xc);
        c.bus.write16(thread + 0xe, f);
        c.bus.write32(LOG_COUNT, 0);
        crate::uiscreen::with_updating_screen(&mut c, screen, |c| {
            apply(c, anim, target, 0, f as u32);
        });
        assert_eq!(c.bus.read32(LOG_COUNT), 1, "stopped apply: setter calls");
    }
}

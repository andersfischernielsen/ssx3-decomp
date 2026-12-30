//! `soundsys_22` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-22`): the INI
//! parser's section scanner and `Expect`, `MIDIBanks_BaseCtor`, the tracked-sound ring expiry
//! update, the object-loop clear and the rider bump sound.
//!
//! The parser objects, the bank-system object's vtables and the embedded bank manager (and the
//! rodata vtables they copy) stay in guest RAM at their addresses and layout. The audio system
//! is a typed object (`ssx3_game_base::audio::SsxAudio`): the tracked-sound ring (`play_history`),
//! the attached sounds, the bank and patch tables and the bank manager's play-option words
//! (`soundsys_20::mgr_word`) are read and written through `read_audio`/`with_audio`; the vptrs
//! and virtual-base pointers stay guest bytes. Calls to every other function stay `gcall`s by
//! address, so the call logs match the generated bodies' (same-unit calls included).
//!
//! `MIDIBanks_BaseCtor` builds its not-in-charge vtable copies in a scratch frame below `sp` of
//! the old size (`0xb0`) at the old offsets, and stores those frame pointers in the objects as
//! the old body does. Floats: none of these functions computes floats.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves (apart from
//! the `MIDIBanks_BaseCtor` stack copies), the `v0` leftovers of void functions, and stale
//! argument registers for callees that ignore them. Kernel services: none (no semaphore, thread,
//! alarm or handler calls in these functions).

const INI_GET_CHAR: u32 = 0x002a_78e0;
const INI_SKIP_WHITESPACE: u32 = 0x002a_78f8;
const SOUND_MANAGER_REF_CTOR: u32 = 0x002a_de88;
const MEMSET: u32 = 0x0041_6210;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::Unwound;
use crate::call::gcall;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::soundsys_20::{mgr_word, opts_word, set_mgr_word};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest state and offsets. ------------------------------------------------------------------

/// `IniParser`: text cursor (`mPtr`, +8) and section-name buffer (`mTempStr`, +0xc).
const INI_MPTR: u32 = 0x8;
const INI_TEMP: u32 = 0xc;
const SECTION_OPEN: u32 = 0x5b;
const SECTION_CLOSE: u32 = 0x5d;
const SECTION_TOKEN: u32 = 0x004a_3720;

/// `.rodata` vtables rebased by `MIDIBanks_BaseCtor`:
/// `0x483a60` (sound-manager copy), `0x483a80` (bank-manager copy), `0x483b48` (bank
/// manager's `+0xab0` table), `0x483a48` (bank-system vtable installed at `this+0xc`).
const VT_SOUND_MANAGER: u32 = 0x0048_3a60;
const VT_BANK_MANAGER: u32 = 0x0048_3a80;
const VT_BANK_MANAGER_AB0: u32 = 0x0048_3b48;
const VT_BANK_SYSTEM: u32 = 0x0048_3a48;

/// Allocation names passed to `operator new named`.
const ALLOC_BANKS_NAME: u32 = 0x004a_3668;
const ALLOC_PATCHES_NAME: u32 = 0x004a_3670;
const GP_BANKS_SYSTEM: u32 = 0x574;

/// Audio system tracked-sound ring (`+0x597c` size, `+0x5980` buffer pointer, `+0x5984` write
/// index, `+0x5988` read index).
#[cfg(test)]
const AUDIO_RING_SIZE: u32 = 0x597c;
#[cfg(test)]
const AUDIO_RING_BUF: u32 = 0x5980;
#[cfg(test)]
const AUDIO_RING_WRITE: u32 = 0x5984;
#[cfg(test)]
const AUDIO_RING_READ: u32 = 0x5988;

/// `SSXAudioSystem` attached-sound records (`AttachedSounds[30]`): the last index.
const OBJ_LOOPS_COUNT: u32 = 0x1d;

/// `Rider`: the sound-source position.
const RIDER_SOURCE: u32 = 0x110;

/// `SSXAudioSystem`: bank monitor (`+0`), push bank/sample tables (`+4`, `+8`) and the
/// sound-root holder (`+0x118`, whose first word is the root bank monitor). The two holders are
/// virtual-base words, typed ([`audio_vbase`]).
#[cfg(test)]
const SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const SYS_ROOT_HOLDER: u32 = 0x118;

/// `BankMonitor` / its push queue (queue at monitor `+0x1d8`): push count (`+0x1f4`),
/// 24-byte template (`+0x1dc`), inline source table (`+0x1fc`), gains table (`+0x214`),
/// listeners table (`+0x23c`), clock (`+0x260`), and queue-relative table pointers.
const MON_QUEUE: u32 = 0x1d8;
const MON_PUSH_COUNT: u32 = 0x1f4;
const MON_TEMPLATE: u32 = 0x1dc;
const MON_SOURCE: u32 = 0x1fc;
const MON_GAINS: u32 = 0x214;
const MON_LISTENERS: u32 = 0x23c;
const MON_CLOCK: u32 = 0x260;
const Q_RECORDS: u32 = 0x20;
const Q_TABLE34: u32 = 0x34;
const Q_TABLE38: u32 = 0x38;
const Q_TABLE3C: u32 = 0x3c;
const Q_SLOTS: u32 = 0x40;
const Q_TABLE60: u32 = 0x60;
const Q_TABLE64: u32 = 0x64;
const Q_TABLE68: u32 = 0x68;
const Q_TABLE6C: u32 = 0x6c;
const Q_TABLE70: u32 = 0x70;
const Q_TABLE74: u32 = 0x74;
const Q_TABLE78: u32 = 0x78;
const Q_TABLE7C: u32 = 0x7c;
const Q_TABLE80: u32 = 0x80;
const Q_TABLE84: u32 = 0x84;
const RECORD_SIZE: u32 = 0x18;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Signed division remainder in HI as `Cpu::div` computes it (including divide by zero).
fn div_rem_hi(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

// --- IniParser_Expect (0x2a7ef0). --------------------------------------------------------------

/// `int IniParser_Expect(IniParser* self, const char* text)` (0x2a7ef0): skip whitespace, compare
/// the input cursor against `text` character by character; mismatch returns 1, otherwise the
/// character of `text` at the stop position (0 at the end).
pub fn ini_parser_expect_2(c: &mut Cpu, p: u32, text: u32) -> R<u32> {
    gcall(c, INI_SKIP_WHITESPACE, [p, text])?;
    let ptr = rd32(c, p.wrapping_add(INI_MPTR));
    let head = c.lb(ptr);
    let mut v1 = text;
    if head == 0 {
        return Ok(c.lb(v1) as u32);
    }
    if c.lb(text) == 0 {
        return Ok(0);
    }
    let mut s2: u32 = 0;
    let mut s0 = text;
    loop {
        gcall(c, INI_GET_CHAR, [p, text])?;
        let got = c.g[V0][0];
        let want = c.lb(s0);
        if got != want {
            return Ok(1);
        }
        let ptr = rd32(c, p.wrapping_add(INI_MPTR));
        let cur = c.lb(ptr);
        s2 = s2.wrapping_add(1);
        if cur == 0 {
            v1 = text.wrapping_add(s2);
            return Ok(c.lb(v1) as u32);
        }
        let at = text.wrapping_add(s2);
        let next = c.lb(at);
        s0 = at;
        if next != 0 {
            if event_due(c) {
                deliver_event_here(c, 0x002a_7f38);
            }
            continue;
        }
        v1 = at;
        return Ok(c.lb(v1) as u32);
    }
}

// --- IniParser_NextSection (0x2a7b08). ---------------------------------------------------------

/// The name-scanning part of `IniParser_NextSection`: copy the name up to the closing `]` into
/// `p+0xc`, call `IniParser_Expect(p, "]")`, and return the buffer pointer or 0 on failure.
fn ini_next_section_scan(c: &mut Cpu, p: u32) -> R<u32> {
    let ptr = rd32(c, p.wrapping_add(INI_MPTR));
    let first = c.lb(ptr);
    let mut s1: u32 = 0;
    if first != SECTION_CLOSE as u64 {
        let buf = p.wrapping_add(INI_TEMP);
        loop {
            crate::soundsys_7::call_ini_parser_get_char(c, p)?;
            let ch = c.g[V0][0];
            let at = buf.wrapping_add(s1);
            c.sb(at, ch);
            let ptr = rd32(c, p.wrapping_add(INI_MPTR));
            let next = c.lb(ptr);
            let more = next != SECTION_CLOSE as u64;
            s1 = s1.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_7b80);
            }
        }
    }
    call_ini_parser_expect(c, p, SECTION_TOKEN)?;
    let expect_failed = c.g[V0][0] != 0;
    let s4 = p.wrapping_add(INI_TEMP);
    let end = s4.wrapping_add(s1);
    if expect_failed {
        return Ok(0);
    }
    let v0 = s4;
    c.sb(end, 0);
    Ok(v0)
}

/// `char* IniParser_NextSection(IniParser* p)` (0x2a7b08): skip comments and characters until a
/// `[name]` line, copy the name into `p+0xc`, and return that buffer after `IniParser_Expect`
/// accepts the closing `]`; 0 at the end of the text or when the closing token fails.
pub fn ini_parser_next_section(c: &mut Cpu, p: u32) -> R<u32> {
    let ptr = rd32(c, p.wrapping_add(INI_MPTR));
    if c.lb(ptr) == 0 {
        return Ok(0);
    }
    loop {
        crate::soundsys_7::call_ini_parser_skip_comment(c, p)?;
        crate::soundsys_7::call_ini_parser_get_char(c, p)?;
        let ch = c.g[V0][0];
        if ch == SECTION_OPEN as u64 {
            return ini_next_section_scan(c, p);
        }
        let ptr = rd32(c, p.wrapping_add(INI_MPTR));
        if c.lb(ptr) == 0 {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_7b48);
        }
    }
}

/// `mBank = table`: the bank system's table word. A base of the audio system (not in charge) is
/// the typed audio system; the object built in charge stands alone.
fn set_bank_table(c: &mut Cpu, this: u32, in_charge: u64, table: u32) {
    if in_charge == 0 {
        with_audio(c, this, |a| a.bank_sys_bank = table);
    } else {
        wr32(c, this.wrapping_add(4), table);
    }
}

/// `mPatch = table`: [`set_bank_table`]'s twin.
fn set_patch_table(c: &mut Cpu, this: u32, in_charge: u64, table: u32) {
    if in_charge == 0 {
        with_audio(c, this, |a| a.bank_sys_patch = table);
    } else {
        wr32(c, this.wrapping_add(8), table);
    }
}

// --- MIDIBanks_BaseCtor (0x28fd00). ------------------------------------------------------------

/// `cBankSys* MIDIBanks_BaseCtor(cBankSys* this, int in_charge, int banks, int heap)` (0x28fd00,
/// frame 0xb0). With `in_charge` set, constructs the sound-manager reference and bank manager
/// inside `this`; rewrites the two objects' vtables (copying and rebasing them onto the stack
/// when not in charge); installs the bank-system vtable, publishes `this` at `gp+0x574` and
/// allocates the 0x10-byte bank and patch tables. Returns `this`.
pub fn midi_banks_base_ctor(
    c: &mut Cpu,
    this: u32,
    in_charge: u64,
    banks: u32,
    heap: u32,
) -> R<u32> {
    // The not-in-charge vtable copies live in this frame and their addresses stay in the
    // objects' vtable words: the whole old frame is lent, at its old size and offsets.
    scratch::lend(c, 0xb0, |c, frame| -> R<u32> {
        if in_charge != 0 {
            let sound_ref = this.wrapping_add(0x10);
            let bank_mgr = this.wrapping_add(0x18);
            // The virtual-base words: `cBankSys` -> its bank manager, the manager's play options
            // -> the sound-manager reference.
            set_vbase(c, this, bank_mgr);
            set_vbase(c, this.wrapping_add(0x1f0), sound_ref);
            gcall(c, SOUND_MANAGER_REF_CTOR, [sound_ref, heap, banks, heap])?;
            let bank_mgr = vbase(c, this);
            crate::bankmanager_3::call_snd_bank_man_ctor(c, bank_mgr, 0, banks, heap)?;
        }

        let vt_sound = VT_SOUND_MANAGER;
        let vt_bank = VT_BANK_MANAGER;
        let vt_ab0 = VT_BANK_MANAGER_AB0;
        let vt_system = VT_BANK_SYSTEM;
        let v1 = vbase(c, this);
        let v0 = vbase(c, v1.wrapping_add(0x1d8));
        wr32(c, v0.wrapping_add(4), vt_sound);
        let v0 = vbase(c, this);
        wr32(c, v0.wrapping_add(0xab0), vt_ab0);
        let v1 = vbase(c, this);
        wr32(c, v1.wrapping_add(0x1d4), vt_bank);

        if in_charge == 0 {
            let q_v1 = c.ld(vt_sound.wrapping_add(0x10));
            let t4 = frame.wrapping_add(0x20);
            let q_a0 = c.ld(vt_sound.wrapping_add(0x18));
            let q_a1 = c.ld(vt_sound);
            let q_v0 = c.ld(vt_sound.wrapping_add(0x8));
            c.sd(frame, q_a1);
            c.sd(frame.wrapping_add(0x18), q_a0);
            c.sd(frame.wrapping_add(0x10), q_v1);
            c.sd(frame.wrapping_add(0x8), q_v0);

            let v0 = vbase(c, this);
            let half = c.lhu(vt_sound.wrapping_add(8)) as u32;
            let sub = vbase(c, v0.wrapping_add(0x1d8));
            let t3 = c.ld(vt_bank);
            wr32(c, sub.wrapping_add(4), frame);
            let q_v1 = c.ld(vt_bank.wrapping_add(0x28));
            let bank_mgr = vbase(c, this);
            let q_a3 = c.ld(vt_bank.wrapping_add(0x8));
            let sub2 = vbase(c, bank_mgr.wrapping_add(0x1d8));
            let q_t2 = c.ld(vt_bank.wrapping_add(0x10));
            let delta = this.wrapping_sub(sub2.wrapping_sub(0x10));
            let q_t0 = c.ld(vt_bank.wrapping_add(0x18));
            let q_a2 = c.ld(vt_bank.wrapping_add(0x20));
            let q_a1b = c.ld(vt_bank.wrapping_add(0x30));
            let a0 = half.wrapping_add(delta);
            c.sd(frame.wrapping_add(0x28), q_a3);
            c.sd(frame.wrapping_add(0x48), q_v1);
            c.sh(frame.wrapping_add(0x8), a0 as u64);
            c.sd(frame.wrapping_add(0x20), t3);
            c.sd(frame.wrapping_add(0x30), q_t2);
            c.sd(frame.wrapping_add(0x38), q_t0);
            c.sd(frame.wrapping_add(0x40), q_a2);
            c.sd(frame.wrapping_add(0x50), q_a1b);
            wr32(c, bank_mgr.wrapping_add(0x1d4), t4);
            let half2 = c.lhu(vt_bank.wrapping_add(8)) as u32;
            let fresh = vbase(c, this);
            let delta2 = this.wrapping_sub(fresh.wrapping_sub(0x18));
            let v1 = half2.wrapping_add(delta2);
            c.sh(frame.wrapping_add(0x28), v1 as u64);
        }

        wr32(c, this.wrapping_add(0xc), vt_system);
        let gp = c.g[GP][0] as u32;
        wr32(c, gp.wrapping_add(GP_BANKS_SYSTEM), this);
        let a =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, 0x10, ALLOC_BANKS_NAME, 0, 0)?;
        set_bank_table(c, this, in_charge, a);
        let b =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, 0x10, ALLOC_PATCHES_NAME, 0, 0)?;
        set_patch_table(c, this, in_charge, b);
        Ok(this)
    })
}

// --- SSXAudioSystem_SetTrackedSoundExpiry (0x295950). ------------------------------------------

/// `mPlayHistory.ArraySize`: the tracked-sound ring's size.
fn ring_size(c: &mut Cpu, audio: u32) -> u32 {
    read_audio(c, audio, |a| a.play_history.array_size as u32)
}

/// `mPlayHistory.Array`: the ring's buffer (a heap array).
fn ring_buf(c: &mut Cpu, audio: u32) -> u32 {
    read_audio(c, audio, |a| a.play_history.array)
}

/// `mPlayHistory.Head`: the push index.
fn ring_write(c: &mut Cpu, audio: u32) -> u32 {
    read_audio(c, audio, |a| a.play_history.head as u32)
}

/// `mPlayHistory.Tail`: the pop index.
fn ring_read(c: &mut Cpu, audio: u32) -> u32 {
    read_audio(c, audio, |a| a.play_history.tail as u32)
}

fn set_ring_write(c: &mut Cpu, audio: u32, v: u32) {
    with_audio(c, audio, |a| a.play_history.head = v as i32);
}

fn set_ring_read(c: &mut Cpu, audio: u32, v: u32) {
    with_audio(c, audio, |a| a.play_history.tail = v as i32);
}

fn ring_pop_mid(c: &mut Cpu, audio: u32, a0: &mut u32, a1: &mut u32) -> u64 {
    if *a0 != *a1 {
        let old_r = ring_read(c, audio);
        let buf = ring_buf(c, audio);
        let size = ring_size(c, audio);
        let val = c.lw(buf.wrapping_add(old_r.wrapping_shl(2)));
        let next = (*a1).wrapping_add(1);
        let in_range = (next as i32 as i64) < (size as i32 as i64);
        set_ring_read(c, audio, next);
        if !in_range {
            set_ring_read(c, audio, 0);
        }
        *a0 = ring_write(c, audio);
        *a1 = ring_read(c, audio);
        val
    } else {
        u64::MAX
    }
}

fn ring_pop_hull(c: &mut Cpu, audio: u32, a0: u32, a1: u32) -> u64 {
    if a0 != a1 {
        let old_r = ring_read(c, audio);
        let buf = ring_buf(c, audio);
        let size = ring_size(c, audio);
        let val = c.lw(buf.wrapping_add(old_r.wrapping_shl(2)));
        let next = a1.wrapping_add(1);
        let in_range = (next as i32 as i64) < (size as i32 as i64);
        set_ring_read(c, audio, next);
        if !in_range {
            set_ring_read(c, audio, 0);
        }
        val
    } else {
        u64::MAX
    }
}

fn ring_push(c: &mut Cpu, audio: u32, w: u32, value: u64, last: bool, remaining: &mut u32) -> u32 {
    let size = ring_size(c, audio);
    let candidate = w.wrapping_add(1);
    let rem = div_rem_hi(candidate as i32, size as i32) as u32;
    let read = ring_read(c, audio);
    if rem == read {
        if last {
            *remaining = (*remaining).wrapping_sub(1);
        } else {
            return ring_write(c, audio);
        }
        return 0;
    }
    let write_idx = ring_write(c, audio);
    let buf = ring_buf(c, audio);
    let at = buf.wrapping_add(write_idx.wrapping_shl(2));
    c.sw(at, value);
    let next = ring_write(c, audio).wrapping_add(1);
    let size2 = ring_size(c, audio);
    let in_range = (next as i32 as i64) < (size2 as i32 as i64);
    set_ring_write(c, audio, next);
    if !in_range {
        set_ring_write(c, audio, 0);
    }
    if last {
        *remaining = (*remaining).wrapping_sub(1);
        0
    } else {
        ring_write(c, audio)
    }
}

/// `void SSXAudioSystem_SetTrackedSoundExpiry(Audio* a, void* hist, int idx, int time)`
/// (0x295950): walks the tracked-sound ring once (five-word records `{hist, handle, time,
/// looping, hull}`), popping and pushing each record back and replacing the `time` word with the
/// new time when both the history pointer and hull match.
pub fn ssx_audio_system_set_tracked_sound_expiry(
    c: &mut Cpu,
    audio: u32,
    hist: u64,
    time: u64,
    hull_index: u64,
) {
    let w0 = ring_write(c, audio);
    let r0 = ring_read(c, audio);
    let size = ring_size(c, audio);
    let diff = w0.wrapping_sub(r0).wrapping_add(size);
    let count = div_rem_hi(diff as i32, size as i32);
    if count <= 0 {
        return;
    }
    let mut remaining = count as u32;
    let mut w_iter = ring_write(c, audio);
    loop {
        let w = w_iter;
        let r = ring_read(c, audio);
        let mut a0 = w;
        let mut a1 = r;
        let t3: u64;
        if w != r {
            let old_r = ring_read(c, audio);
            let buf = ring_buf(c, audio);
            let sz = ring_size(c, audio);
            let val = c.lw(buf.wrapping_add(old_r.wrapping_shl(2)));
            let next = a1.wrapping_add(1);
            let in_range = (next as i32 as i64) < (sz as i32 as i64);
            set_ring_read(c, audio, next);
            if !in_range {
                set_ring_read(c, audio, 0);
            }
            t3 = val;
            a0 = ring_write(c, audio);
            a1 = ring_read(c, audio);
        } else {
            t3 = u64::MAX;
        }
        let t5 = ring_pop_mid(c, audio, &mut a0, &mut a1);
        let t2_pop = ring_pop_mid(c, audio, &mut a0, &mut a1);
        let t6 = ring_pop_mid(c, audio, &mut a0, &mut a1);
        let hull = ring_pop_hull(c, audio, a0, a1);
        let mut t2 = t2_pop;
        if hist == t3 && (hull_index ^ hull) == 0 {
            t2 = time;
        }
        let w_push = ring_write(c, audio);
        let w1 = ring_push(c, audio, w_push, t3, false, &mut remaining);
        let w2 = ring_push(c, audio, w1, t5, false, &mut remaining);
        let w3 = ring_push(c, audio, w2, t2, false, &mut remaining);
        let w4 = ring_push(c, audio, w3, t6, false, &mut remaining);
        let _ = ring_push(c, audio, w4, hull, true, &mut remaining);
        if remaining != 0 {
            w_iter = ring_write(c, audio);
            if event_due(c) {
                deliver_event_here(c, 0x0029_5990);
            }
        } else {
            break;
        }
    }
}

// --- SSXAudioSystem_ClearObjectLoops (0x297f70). ----------------------------------------------

/// `void SSXAudioSystem_ClearObjectLoops(this)` (0x297f70): clear the first word of each of the
/// thirty attached-sound records (`AttachedSounds[29]` down to `[0]`: `used`).
pub fn ssx_audio_system_clear_object_loops(c: &mut Cpu, this: u32) {
    // The records of the attached sounds, from the last (`+0x5f70`) down to the first.
    let mut record = OBJ_LOOPS_COUNT as usize;
    let mut v0: u32 = OBJ_LOOPS_COUNT;
    loop {
        with_audio(c, this, |a| a.attached_sounds[record].used = 0);
        v0 = v0.wrapping_sub(1);
        let more = (sx(v0) as i64) >= 0;
        if !more {
            break;
        }
        record -= 1;
        if event_due(c) {
            deliver_event_here(c, 0x0029_7f78);
        }
    }
}

// --- SSXAudioSystem_PlayRiderBumpSound (0x298138). --------------------------------------------

/// `void SSXAudioSystem_PlayRiderBumpSound(SSXAudioSystem* snd, Rider* a, Rider* b)`
/// (0x298138): when rider `a` (or else `b`) is active and sound 5 is not tracked, push a voice
/// record into the bank monitor's voice table (copy the 24-byte descriptor, reset the parameter
/// arrays, fill defaults, resolve gain/listener/pushed handle) and track sound 5 until clock+50.
pub fn ssx_audio_system_play_rider_bump_sound(
    c: &mut Cpu,
    snd: u32,
    rider_a: u32,
    rider_b: u32,
) -> R<()> {
    let active_a = read_rider(c, rider_a, |x| x.is_human) != 0;
    let mut a_ok = false;
    if active_a {
        let count = read_rider(c, rider_a, |x| x.is_local) as u64;
        a_ok = 0u64 < count;
    }
    let play = if a_ok {
        true
    } else {
        let active_b = read_rider(c, rider_b, |x| x.is_human) != 0;
        let mut b_ok = false;
        if active_b {
            let count = read_rider(c, rider_b, |x| x.is_local) as u64;
            b_ok = 0u64 < count;
        }
        b_ok
    };
    if !play {
        return Ok(());
    }

    crate::soundsys_9::call_ssx_audio_system_is_tracked_sound_playing(c, snd, 5, 0)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }

    let player = audio_vbase(c, snd, SsxAudio::BANK_SYS_VBASE);
    let queue = player.wrapping_add(MON_QUEUE);
    let new_count = mgr_word(c, player, MON_PUSH_COUNT).wrapping_add(1);
    set_mgr_word(c, player, MON_PUSH_COUNT, new_count);
    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let record_table = opts_word(c, queue, Q_RECORDS);
    let record = count.wrapping_mul(RECORD_SIZE).wrapping_add(record_table);
    let q0 = Addr(player.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(player.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(player.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, q0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, q2);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    set_mgr_word(c, player, MON_SOURCE.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE34);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let rec_table = opts_word(c, queue, Q_RECORDS);
    let rec_idx = count.wrapping_shl(2);
    let rec = count.wrapping_mul(RECORD_SIZE).wrapping_add(rec_table);
    let table38 = opts_word(c, queue, Q_TABLE38);
    let table38_entry = rec_idx.wrapping_add(table38);
    let first_byte = c.lb(rec) as u32;
    wr32(c, table38_entry, first_byte);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE3C);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let slot = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(Q_SLOTS);
    // The slot is a play-option callback (a named field): lent to the memset.
    c.lend_at(&[slot], |c| gcall(c, MEMSET, [slot, 0, 8, table38_entry]))?;

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE60);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE64);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE68);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE6C);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE70);
    let entry = count.wrapping_shl(4).wrapping_add(ptr);
    wr32(c, entry.wrapping_add(4), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE70);
    let entry = count.wrapping_shl(4).wrapping_add(ptr);
    wr32(c, entry, 0x64);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE70);
    let entry = count.wrapping_shl(4).wrapping_add(ptr);
    wr32(c, entry.wrapping_add(8), 0x5a);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE70);
    let entry = count.wrapping_shl(4).wrapping_add(ptr);
    wr32(c, entry.wrapping_add(0xc), 0x32);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE74);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE80);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE84);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE78);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 0x7f);

    let count = mgr_word(c, player, MON_PUSH_COUNT);
    let ptr = opts_word(c, queue, Q_TABLE7C);
    wr32(c, ptr.wrapping_add(count.wrapping_shl(2)), 1);

    let player_bank = audio_vbase(c, snd, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, snd, |a| a.bank_sys_bank);
    let count = mgr_word(c, player_bank, MON_PUSH_COUNT);
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), 0);

    let player_sample = audio_vbase(c, snd, SsxAudio::BANK_SYS_VBASE);
    let push_sample = read_audio(c, snd, |a| a.bank_sys_patch);
    let count = mgr_word(c, player_sample, MON_PUSH_COUNT);
    wr32(c, push_sample.wrapping_add(count.wrapping_shl(2)), 0x5a);

    let holder = audio_vbase(c, snd, SsxAudio::MUSIC_SYS_VBASE);
    gcall(c, GET_CHANNEL_GAIN_PTR, [snd, 5, 0, push_sample])?;
    let gain = c.g[V0][0] as u32;

    let player_gain = vbase(c, holder);
    let rider_source = rider_a.wrapping_add(RIDER_SOURCE);
    let count = mgr_word(c, player_gain, MON_PUSH_COUNT);
    let gains = mgr_word(c, player_gain, MON_GAINS);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);

    let holder2 = audio_vbase(c, snd, SsxAudio::MUSIC_SYS_VBASE);
    let player_src = vbase(c, holder2);
    let count = mgr_word(c, player_src, MON_PUSH_COUNT);
    set_mgr_word(
        c,
        player_src,
        count.wrapping_shl(2).wrapping_add(MON_SOURCE),
        rider_source,
    );

    let holder3 = audio_vbase(c, snd, SsxAudio::MUSIC_SYS_VBASE);
    gcall(
        c,
        GET_RIDER_LISTENER_INDEX,
        [snd, rider_a, holder2, player_gain],
    )?;
    let listener = c.g[V0][0] as u32;

    let player_list = vbase(c, holder3);
    let count = mgr_word(c, player_list, MON_PUSH_COUNT);
    let listeners = mgr_word(c, player_list, MON_LISTENERS);
    wr32(c, listeners.wrapping_add(count.wrapping_shl(2)), listener);

    gcall(
        c,
        AUDIO_PLAY_PUSHED_SOUND,
        [snd, player_list, listeners, player_gain],
    )?;
    let pushed = c.g[V0][0] as u32;

    let holder4 = audio_vbase(c, snd, SsxAudio::MUSIC_SYS_VBASE);
    let player_track = vbase(c, holder4);
    let clock = mgr_word(c, player_track, MON_CLOCK);
    let time = clock.wrapping_add(0x32);
    crate::soundsys_10::call_ssx_audio_system_track_sound(c, snd, 5, pushed, time, 0, 0)?;
    Ok(())
}

// --- Adapters and TYPED table. -----------------------------------------------------------------

fn a_ini_parser_expect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ini_parser_expect_2(c, arg(c, 0), arg(c, 1)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ini_parser_next_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ini_parser_next_section(c, arg(c, 0)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_midi_banks_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = midi_banks_base_ctor(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_set_tracked_sound_expiry(c: &mut Cpu) {
    ssx_audio_system_set_tracked_sound_expiry(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    ret(c);
}

fn a_ssx_audio_system_clear_object_loops(c: &mut Cpu) {
    ssx_audio_system_clear_object_loops(c, arg(c, 0));
    ret(c);
}

fn a_ssx_audio_system_play_rider_bump_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if ssx_audio_system_play_rider_bump_sound(c, arg(c, 0), arg(c, 1), arg(c, 2)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// IniParser_NextSection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_next_section(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7b08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_next_section)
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
        if let Ok(v) = ini_parser_next_section(c, x0) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// IniParser_Expect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_expect(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7ef0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_expect)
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
        if let Ok(v) = ini_parser_expect_2(c, x0, x1) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetTrackedSoundExpiry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_tracked_sound_expiry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00295950;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_tracked_sound_expiry)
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
        ssx_audio_system_set_tracked_sound_expiry(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_7ef0, a_ini_parser_expect, "IniParser_Expect"),
    (
        0x002a_7b08,
        a_ini_parser_next_section,
        "IniParser_NextSection",
    ),
    (0x0028_fd00, a_midi_banks_base_ctor, "MIDIBanks_BaseCtor"),
    (
        0x0029_5950,
        a_ssx_audio_system_set_tracked_sound_expiry,
        "SSXAudioSystem_SetTrackedSoundExpiry",
    ),
    (
        0x0029_7f70,
        a_ssx_audio_system_clear_object_loops,
        "SSXAudioSystem_ClearObjectLoops",
    ),
    (
        0x0029_8138,
        a_ssx_audio_system_play_rider_bump_sound,
        "SSXAudioSystem_PlayRiderBumpSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const RIDER_BUMP_ACTIVE: u32 = 0x874;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;

    // The offsets of typed fields, to fill the block.
    const RIDER_BUMP_COUNT: u32 = 0x87c;

    const GATE: u32 = DATA + 0x2430;
    const MAGIC: u32 = 0x5e20_0034;

    const CTRL: u32 = DATA + 0x1_0000;
    const CTRL_EXPECT: u32 = CTRL + 0x00;
    const CTRL_TRACKED: u32 = CTRL + 0x08;
    const CTRL_GAIN: u32 = CTRL + 0x10;
    const CTRL_LISTENER: u32 = CTRL + 0x14;
    const CTRL_PUSHED: u32 = CTRL + 0x18;
    const CTRL_TRACK_T0: u32 = CTRL + 0x20;
    const CTRL_TRACK_T1: u32 = CTRL + 0x28;
    const CTRL_ALLOC_BASE: u32 = CTRL + 0x30;
    const CTRL_ALLOC_NEXT: u32 = CTRL + 0x34;

    const PARSER_OBJ: u32 = DATA + 0x1_1000;
    const PARSER_TEXT: u32 = DATA + 0x1_1200;
    const PARSER_NAME: u32 = DATA + 0x1_1400;

    const MIDI_THIS: u32 = DATA + 0x1_2000;
    const MIDI_BANK_MGR: u32 = DATA + 0x1_3000;
    const MIDI_SUB_A: u32 = DATA + 0x1_4000;
    const MIDI_SUB_B: u32 = DATA + 0x1_5000;
    const MIDI_ALLOC: u32 = DATA + 0x1_7000;

    const RING_AUDIO: u32 = DATA + 0x2_0000;
    const RING_BUF: u32 = DATA + 0x2_6000;

    const SND: u32 = DATA + 0x2_8000;
    const PLAYER: u32 = DATA + 0x2_9000;
    const HOLDER: u32 = DATA + 0x2_a000;
    const RIDER_A: u32 = DATA + 0x2_b000;
    const RIDER_B: u32 = DATA + 0x2_c000;
    const REC_TABLE: u32 = DATA + 0x2_e000;
    const TABLES: u32 = DATA + 0x3_0000;
    const PUSH_BANK: u32 = DATA + 0x3_1000;
    const PUSH_SAMPLE: u32 = DATA + 0x3_1100;
    const TABLE_STRIDE: u32 = 0x100;

    fn finish_value(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_char, s08, OVERRIDE_002A78E0, f_002a78e0__generated, |c| {
            let p = c.g[A0][0] as u32;
            let ptr = c.bus.read32(p.wrapping_add(INI_MPTR));
            let ch = c.lb(ptr);
            c.sw(p.wrapping_add(INI_MPTR), sx(ptr.wrapping_add(1)));
            c.g[V0][0] = ch;
            c.pc = c.g[RA][0] as u32;
        };
        fake_skip_comment, s08, OVERRIDE_002A79C8, f_002a79c8__generated, |c| {
            finish_value(c, 0);
        };
        fake_skip_ws, s08, OVERRIDE_002A78F8, f_002a78f8__generated, |c| {
            finish_value(c, 0);
        };
        fake_expect, s08, OVERRIDE_002A7EF0, f_002a7ef0__generated, |c| {
            let v = c.bus.read32(CTRL_EXPECT);
            finish_value(c, v);
        };
        fake_sound_ref_ctor, s08, OVERRIDE_002ADE88, f_002ade88__generated, |c| {
            finish_value(c, 0);
        };
        fake_snd_bank_man_ctor, s07, OVERRIDE_0028B9B8, f_0028b9b8__generated, |c| {
            finish_value(c, 0);
        };
        fake_new_named, s10, OVERRIDE_00317E30, f_00317e30__generated, |c| {
            let n = c.bus.read32(CTRL_ALLOC_NEXT);
            c.bus.write32(CTRL_ALLOC_NEXT, n.wrapping_add(1));
            let base = c.bus.read32(CTRL_ALLOC_BASE);
            finish_value(c, base.wrapping_add(n.wrapping_mul(0x100)));
        };
        fake_is_tracked, s08, OVERRIDE_00295028, f_00295028__generated, |c| {
            let v = c.bus.read64(CTRL_TRACKED);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        };
        fake_memset, s15, OVERRIDE_00416210, f_00416210__generated, |c| {
            let dst = c.g[A0][0] as u32;
            let ch = c.g[A1][0];
            let n = c.g[A2][0] as u32;
            let n = n.min(0x100);
            for i in 0..n {
                c.sb(dst.wrapping_add(i), ch);
            }
            finish_value(c, dst);
        };
        fake_gain_ptr, s07, OVERRIDE_00287968, f_00287968__generated, |c| {
            let v = c.bus.read32(CTRL_GAIN);
            finish_value(c, v);
        };
        fake_listener, s07, OVERRIDE_00288A20, f_00288a20__generated, |c| {
            let v = c.bus.read32(CTRL_LISTENER);
            finish_value(c, v);
        };
        fake_play_pushed, s07, OVERRIDE_002906B8, f_002906b8__generated, |c| {
            let v = c.bus.read32(CTRL_PUSHED);
            finish_value(c, v);
        };
        fake_track, s08, OVERRIDE_00295628, f_00295628__generated, |c| {
            c.bus.write64(CTRL_TRACK_T0, c.g[T0][0]);
            c.bus.write64(CTRL_TRACK_T1, c.g[T1][0]);
            finish_value(c, 0);
        };
    }

    fn setup_machine(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let _ = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
    }

    // --- IniParser_Expect. ---------------------------------------------------------------------
    // Branches: input empty (returns text[0]), text empty, mismatch (returns 1), full match
    // (returns 0), input ends before text (returns the next text character), text ends before
    // input, multi-character match loop.

    fn setup_expect(c: &mut Cpu, seed: u32) {
        setup_machine(c, seed, 0x2a7e_f0, 0x002a_7ef0);
        let mut r = Rng(0x2a7e_f0 ^ (seed as u64) << 8);
        let p = PARSER_OBJ;
        let input = PARSER_TEXT;
        let name = PARSER_NAME;
        fill(c, &mut r, p, 0x40 / 4);
        fill(c, &mut r, input, 0x100 / 4);
        fill(c, &mut r, name, 0x100 / 4);
        c.bus.write32(p + INI_MPTR, input);
        let mode = seed % 7;
        let mut in_bytes: Vec<u8> = Vec::new();
        let mut name_bytes: Vec<u8> = Vec::new();
        match mode {
            0 => {
                // input empty; name empty or not
                if seed % 2 == 0 {
                    name_bytes.push(b'a');
                }
            }
            1 => {
                // name empty, input nonempty
                in_bytes.extend_from_slice(b"ab");
            }
            2 => {
                // mismatch after a shared prefix
                let n = (seed / 7 % 3) as usize;
                for i in 0..n {
                    let ch = if i == 0 { b'a' } else { b'a' + (i as u8 & 1) };
                    in_bytes.push(ch);
                    name_bytes.push(ch);
                }
                in_bytes.push(b'x');
                name_bytes.push(b'y');
            }
            3 => {
                // full match
                let n = 1 + (seed / 7 % 3) as usize;
                for i in 0..n {
                    let ch = b'a' + (i as u8 & 1);
                    in_bytes.push(ch);
                    name_bytes.push(ch);
                }
            }
            4 => {
                // input ends before the name
                name_bytes.extend_from_slice(b"abc");
                in_bytes.extend_from_slice(b"ab");
            }
            5 => {
                // name ends before the input
                name_bytes.extend_from_slice(b"ab");
                in_bytes.extend_from_slice(b"abc");
            }
            _ => {
                // prefix plus a mismatch at varying lengths
                let n = (seed / 7 % 3) as usize;
                for i in 0..n {
                    let ch = b'a' + (i as u8 & 1);
                    in_bytes.push(ch);
                    name_bytes.push(ch);
                }
                in_bytes.push(b'z');
                name_bytes.push(b'w');
            }
        }
        for (i, b) in in_bytes.iter().enumerate() {
            c.bus.write8(input + i as u32, *b);
        }
        c.bus.write8(input + in_bytes.len() as u32, 0);
        for (i, b) in name_bytes.iter().enumerate() {
            c.bus.write8(name + i as u32, *b);
        }
        c.bus.write8(name + name_bytes.len() as u32, 0);
        c.bus.write8(name + name_bytes.len() as u32 + 1, 0);
        c.g[A0][0] = sx(p);
        c.g[A1][0] = sx(name);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    #[test]
    fn ini_parser_expect_boundary() {
        fakes::boundary(a_ini_parser_expect, 140, &|c, seed| setup_expect(c, seed));
    }

    // --- IniParser_NextSection. ----------------------------------------------------------------
    // Branches: empty cursor; non-'[' text to end of input; '[' with empty name "[]"; '[' with
    // name and closing ']'; Expect success and failure; loop back edge.

    const NEXT_PIECES: &[&[u8]] = &[b"a ", b"[", b"[]", b"[ab]", b";c\n", b"\n", b"]", b"x"];

    fn setup_next_section(c: &mut Cpu, seed: u32) {
        setup_machine(c, seed, 0x2a7b08, 0x002a_7b08);
        let mut r = Rng(0x2a7b08 ^ (seed as u64) << 8);
        let p = PARSER_OBJ;
        let text = PARSER_TEXT;
        fill(c, &mut r, p, 0x40 / 4);
        fill(c, &mut r, text, 0x100 / 4);
        c.bus.write32(p + INI_MPTR, text);
        let expect_fail = (seed / 17) % 3 == 0;
        c.bus.write32(CTRL_EXPECT, expect_fail as u32);
        let mode = seed % 5;
        let mut at = text;
        match mode {
            0 => {
                c.bus.write8(at, 0);
            }
            1 => {
                for b in b"abc" {
                    c.bus.write8(at, *b);
                    at += 1;
                }
                c.bus.write8(at, 0);
                c.bus.write8(at + 1, 0);
            }
            2 => {
                for b in b"ab" {
                    c.bus.write8(at, *b);
                    at += 1;
                }
                c.bus.write8(at, b'[');
                at += 1;
                c.bus.write8(at, b']');
                at += 1;
                c.bus.write8(at, 0);
                c.bus.write8(at + 1, 0);
            }
            _ => {
                for _ in 0..(r.next_u32() % 8) {
                    let piece = NEXT_PIECES[(r.next_u32() % NEXT_PIECES.len() as u32) as usize];
                    for b in piece {
                        c.bus.write8(at, *b);
                        at += 1;
                    }
                }
                c.bus.write8(at, b']');
                c.bus.write8(at + 1, 0);
                c.bus.write8(at + 2, 0);
            }
        }
        c.g[A0][0] = sx(p);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    #[test]
    fn ini_parser_next_section_boundary() {
        fakes::boundary(a_ini_parser_next_section, 160, &|c, seed| {
            setup_next_section(c, seed)
        });
    }

    // --- MIDIBanks_BaseCtor. -------------------------------------------------------------------
    // Branches: in-charge (0, 1, high-only 64-bit nonzero) and not-in-charge; vtable rewrites;
    // stack copies and rebasing; gp publish; two named allocations.

    fn setup_midi_base(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x28fd00, 0);
        c.pc = 0x0028_fd00;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        elf_image(c);
        fill(c, &mut r, MIDI_THIS, 0xb00 / 4);
        fill(c, &mut r, MIDI_BANK_MGR, 0xb00 / 4);
        fill(c, &mut r, MIDI_SUB_A, 0x40 / 4);
        fill(c, &mut r, MIDI_SUB_B, 0x40 / 4);
        c.bus.write32(MIDI_THIS, MIDI_BANK_MGR);
        c.bus.write32(MIDI_BANK_MGR + 0x1d8, MIDI_SUB_B);
        c.bus.write32(MIDI_THIS + 0x18 + 0x1d8, MIDI_SUB_A);
        c.bus.write32(CTRL_ALLOC_BASE, MIDI_ALLOC);
        c.bus.write32(CTRL_ALLOC_NEXT, 0);
        // Odd seeds: the three virtual-base words typed, their blocks wrong.
        if seed % 2 == 1 {
            for at in [MIDI_THIS, MIDI_BANK_MGR + 0x1d8, MIDI_THIS + 0x1f0] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
        c.g[A0][0] = sx(MIDI_THIS);
        c.g[A1][0] = match seed % 3 {
            0 => 0,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        c.g[A2][0] = sx(r.next_u32() & 0xff);
        c.g[A3][0] = sx(r.next_u32() & 0xff);
    }

    #[test]
    fn midi_banks_base_ctor_boundary() {
        fakes::boundary(a_midi_banks_base_ctor, 48, &|c, seed| {
            setup_midi_base(c, seed)
        });
    }

    // --- SSXAudioSystem_SetTrackedSoundExpiry. -------------------------------------------------
    // Branches: empty/non-empty count; ring pop non-empty and empty (out = -1); hist match and
    // mismatch (including noncanonical 64-bit history/index); hull match and mismatch; time
    // update; wrap-around and full-ring push branches.

    fn setup_tracked_expiry(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, 0x2959_50, 0);
        c.pc = 0x0029_5950;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        let mut r = Rng(0x2959_50 ^ (seed as u64) << 9);
        let audio = RING_AUDIO;
        let buf = RING_BUF;
        let mode = seed % 4;
        let size = match seed % 8 {
            0 => 1,
            1 => 2,
            2 => 3,
            3 => 5,
            4 => 10,
            5 => 15,
            _ => 2 + (seed / 8 % 12),
        };
        let rd = if seed % 5 == 0 {
            0
        } else {
            r.next_u32() % size
        };
        let w = match seed % 3 {
            0 => rd,
            1 => rd.wrapping_add(1) % size,
            _ => r.next_u32() % size,
        };
        let hist_low = 0x0090_1230u32;
        let hull_low = 3 + (seed % 5) as u32;
        for i in 0..size.max(1) {
            let word = match mode {
                0 => 0x0090_5550,
                1 | 2 => hist_low,
                _ => {
                    if i % 2 == 0 {
                        hist_low
                    } else {
                        hull_low
                    }
                }
            };
            c.bus.write32(buf + 4 * i, word);
        }
        c.bus.write32(audio + AUDIO_RING_SIZE, size);
        c.bus.write32(audio + AUDIO_RING_BUF, buf);
        c.bus.write32(audio + AUDIO_RING_WRITE, w);
        c.bus.write32(audio + AUDIO_RING_READ, rd);
        let hist = match mode {
            0 => 0x0000_0001_0000_0000u64 | hist_low as u64,
            1 => hist_low as u64,
            2 => hist_low as u64,
            _ => 0x0000_0000_0000_0000u64 | hist_low as u64,
        };
        let hull = match mode {
            0 => hull_low as u64,
            1 => hist_low as u64,
            2 => 0x0000_0001_0000_0000u64 | hull_low as u64,
            _ => hull_low as u64,
        };
        let time = (0x1000 + seed) as u64;
        c.g[A0][0] = sx(audio);
        c.g[A1][0] = hist;
        c.g[A2][0] = time;
        c.g[A3][0] = hull;
    }

    #[test]
    fn ssx_audio_system_set_tracked_sound_expiry_boundary() {
        fakes::boundary_mapped(
            a_ssx_audio_system_set_tracked_sound_expiry,
            200,
            &|c, seed| setup_tracked_expiry(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_ClearObjectLoops. ------------------------------------------------------
    // One loop over 30 records writing zero; object data random before.

    fn setup_clear_loops(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x297f70, 0);
        c.pc = 0x0029_7f70;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        let this = DATA + 0x2_0000;
        fill(c, &mut r, this, 0x6000 / 4);
        c.g[A0][0] = sx(this);
    }

    #[test]
    fn ssx_audio_system_clear_object_loops_boundary() {
        fakes::boundary_mapped(
            a_ssx_audio_system_clear_object_loops,
            20,
            &|c, seed| setup_clear_loops(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_PlayRiderBumpSound. ----------------------------------------------------
    // Branches: rider a active/count (0, positive, negative/high-bit nonzero), fallback to b,
    // no play, sound already tracked (0, 1, high-only 64-bit nonzero), voice record path with
    // all table resets, unaligned qword copy, and the five callees including t0/t1 recording.

    fn put_rider(c: &mut Cpu, rider: u32, kind: u32) {
        let (active, count): (u32, u32) = match kind {
            0 => (0, 5),
            1 => (1, 0),
            2 => (1, 7),
            _ => (1, 0x8000_0010),
        };
        c.bus.write32(rider + RIDER_BUMP_ACTIVE, active);
        c.bus.write32(rider + RIDER_BUMP_COUNT, count);
        hold_live::<Rider>(c, rider);
    }

    fn setup_rider_bump(c: &mut Cpu, seed: u32) {
        setup_machine(c, seed, 0x298138, 0x0029_8138);
        let mut r = Rng(0x298138 ^ (seed as u64) << 8);
        let snd = SND;
        let player = PLAYER;
        let holder = HOLDER;
        let rider_a = RIDER_A;
        let rider_b = RIDER_B;
        let tables = [
            Q_RECORDS, Q_TABLE34, Q_TABLE38, Q_TABLE3C, Q_TABLE60, Q_TABLE64, Q_TABLE68, Q_TABLE6C,
            Q_TABLE70, Q_TABLE74, Q_TABLE78, Q_TABLE7C, Q_TABLE80, Q_TABLE84,
        ];
        fill(c, &mut r, snd, 0x400 / 4);
        fill(c, &mut r, player, 0x400 / 4);
        fill(c, &mut r, holder, 0x10 / 4);
        fill(c, &mut r, rider_a, 0x900 / 4);
        fill(c, &mut r, rider_b, 0x900 / 4);
        fill(c, &mut r, REC_TABLE, 0x400 / 4);
        fill(c, &mut r, TABLES, (tables.len() as u32 * TABLE_STRIDE) / 4);
        fill(c, &mut r, PUSH_BANK, 0x100 / 4);
        fill(c, &mut r, PUSH_SAMPLE, 0x100 / 4);

        put_rider(c, rider_a, seed % 4);
        put_rider(c, rider_b, (seed / 4) % 4);
        c.bus.write64(
            CTRL_TRACKED,
            match seed % 16 {
                0 => 1,
                1 => 0x0000_0001_0000_0000,
                _ => 0,
            },
        );
        c.bus.write32(CTRL_GAIN, DATA + 0x34000 + (seed & 0x3f));
        c.bus.write32(CTRL_LISTENER, 0x100);
        c.bus.write32(CTRL_PUSHED, 0x200 + (seed & 0xf));
        c.bus.write64(CTRL_TRACK_T0, 0);
        c.bus.write64(CTRL_TRACK_T1, 0);

        c.bus.write32(snd, player);
        c.bus.write32(snd + SYS_PUSH_BANK, PUSH_BANK);
        c.bus.write32(snd + SYS_PUSH_SAMPLE, PUSH_SAMPLE);
        c.bus.write32(snd + SYS_ROOT_HOLDER, holder);
        c.bus.write32(holder, player);
        for i in 0..6u32 {
            c.bus.write32(player + MON_TEMPLATE + 4 * i, r.next_u32());
        }
        let n0 = seed % 3;
        c.bus.write32(player + MON_PUSH_COUNT, n0);
        c.bus.write32(player + 0x1f8, REC_TABLE);
        for (i, off) in tables.iter().enumerate().skip(1) {
            c.bus.write32(
                player + MON_QUEUE + off,
                TABLES + TABLE_STRIDE * (i as u32 - 1),
            );
        }
        c.bus.write32(player + MON_CLOCK, r.next_u32() & 0xffff);
        // Odd seeds: the three virtual-base words typed, their blocks wrong.
        if seed % 2 == 1 {
            for at in [snd, snd + SYS_ROOT_HOLDER, holder] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
        c.g[A0][0] = sx(snd);
        c.g[A1][0] = sx(rider_a);
        c.g[A2][0] = sx(rider_b);
        c.g[A3][0] = 0;
    }

    #[test]
    fn ssx_audio_system_play_rider_bump_sound_boundary() {
        fakes::boundary(a_ssx_audio_system_play_rider_bump_sound, 160, &|c, seed| {
            setup_rider_bump(c, seed)
        });
    }
}

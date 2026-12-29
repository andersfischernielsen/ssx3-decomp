//! `soundsys_5` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-5`): the crowd
//! audio sample-list cleanup and crowd-audio instance destruction.
//!
//! `SampleList` stays in guest RAM at its game address and layout (the count at `+0` and the
//! sample pointer table at `+4`); `CrowdAudio_DestroyInstance` touches no fields directly, it
//! just forwards to the stop-sound and remove-all-sources callees (the second with `f12 = 0.0`)
//! and deletes the instance when `flags & 1`. Calls to every callee stay `gcall`s by address so
//! the call logs match the old bodies' (the same-unit destroy/remove calls included, until the
//! old bodies are deleted).
//!
//! Not reproduced on purpose: cycle charges, the guest stack frames and register saves, the
//! `v0` leftovers of these void functions, and the stale argument registers left for callees
//! that do not read them (`a1`..`a3` at the stop-sound/remove-sources/delete calls; the callees
//! read `a0` only, and `f12` for remove-all-sources). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CROWD_AUDIO_INSTANCE_REMOVE_ALL_SOURCES: u32 = 0x002a_6430;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `SampleList`: the signed sample count (`+0`) and the pointer table (`+4`, 4-byte slots).
const SAMPLE_LIST_COUNT: u32 = 0x0;
const SAMPLE_LIST_SAMPLES: u32 = 0x4;
const SAMPLE_LIST_SLOT_SIZE: u32 = 0x4;

// --- Implementations. --------------------------------------------------------------------------

/// `void CrowdAudio_FreeSampleList(SampleList* list)` (0x2a4cf8): for a positive sample count,
/// free every non-null sample pointer in the list (through `0x317e98`) and clear its slot,
/// re-reading the count every round; then clear the list count.
pub fn crowd_audio_free_sample_list(c: &mut Cpu, list: u32) -> R<()> {
    // The list is a `tCrowdEventData` of the audio system: raw access through a window.
    c.lend_at(&[list], |c| free_sample_list(c, list))
}

/// The body of [`crowd_audio_free_sample_list`], on the list's guest bytes.
fn free_sample_list(c: &mut Cpu, list: u32) -> R<()> {
    if (c.lw(list) as i64) <= 0 {
        c.sw(list.wrapping_add(SAMPLE_LIST_COUNT), 0);
        return Ok(());
    }
    let mut index: u32 = 0;
    let mut slot = list.wrapping_add(SAMPLE_LIST_SAMPLES);
    loop {
        let sample = c.lw(slot) as u32;
        if sample != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, sample)?;
        }
        c.sw(slot, 0);
        index = index.wrapping_add(1);
        let more = (sx(index) as i64) < (c.lw(list) as i64);
        slot = slot.wrapping_add(SAMPLE_LIST_SLOT_SIZE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_4d20);
        }
    }
    c.sw(list.wrapping_add(SAMPLE_LIST_COUNT), 0);
    Ok(())
}

/// `void CrowdAudio_DestroyInstance(CrowdAudio* self, int flags)` (0x2a4e38): stop the
/// instance's sound, remove all its sources with a zero fade (`f12 = 0.0`), and delete the
/// instance when `flags & 1`.
pub fn crowd_audio_destroy_instance(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    crate::soundsys_7::call_crowd_audio_instance_stop_sound(c, this)?;
    c.f[12] = 0;
    gcall(c, CROWD_AUDIO_INSTANCE_REMOVE_ALL_SOURCES, [this])?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_free_sample_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_free_sample_list(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_audio_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_destroy_instance(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// CrowdAudio_FreeSampleList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_free_sample_list(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4cf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_free_sample_list)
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
        let r = crowd_audio_free_sample_list(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_DestroyInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_destroy_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4e38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_destroy_instance)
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
        let r = crowd_audio_destroy_instance(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_4cf8,
        a_crowd_audio_free_sample_list,
        "CrowdAudio_FreeSampleList",
    ),
    (
        0x002a_4e38,
        a_crowd_audio_destroy_instance,
        "CrowdAudio_DestroyInstance",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv`).
    const GATE: u32 = DATA + 0x2320;
    const MAGIC: u32 = 0x5e20_0023;

    const FIX: u32 = DATA + 0x1_0000;
    const LIST: u32 = FIX + 0x2000;
    const SAMPLES: u32 = FIX + 0x2200;
    const CROWD_INSTANCE: u32 = FIX + 0x3000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, r) in R.iter().enumerate() {
            c.g[*r][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! noop_fake {
        ($name:ident, $module:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    noop_fake!(fake_00317e98, s10, f_00317e98__generated);
    noop_fake!(fake_00317e50, s10, f_00317e50__generated);
    noop_fake!(fake_002a6430, s08, f_002a6430__generated);
    noop_fake!(fake_002a6848, s08, f_002a6848__generated);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7e98, fake_00317e98, prev_cell(fake_00317e98));
            hook(0x0031_7e50, fake_00317e50, prev_cell(fake_00317e50));
            hook(0x002a_6430, fake_002a6430, prev_cell(fake_002a6430));
            hook(0x002a_6848, fake_002a6848, prev_cell(fake_002a6848));
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            fix(c, seed);
        });
    }

    // --- CrowdAudio_FreeSampleList. ------------------------------------------------------------
    // Branches: count <= 0 (zero, negative, i32::MIN) skips the loop; count > 0 walks the table
    // with both null (cleared, no call) and non-null (freed, cleared) slots and terminates when
    // the index reaches the count. The event-delivery back edge is not reached on the fixture
    // (no event due inside the short loop).

    #[test]
    fn crowd_audio_free_sample_list_boundary() {
        run(
            a_crowd_audio_free_sample_list,
            0x002a_4cf8,
            64,
            &|c, seed| {
                let count: i32 = match seed % 8 {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 4,
                    5 => i32::MIN,
                    6 => 3,
                    _ => 5,
                };
                put32(c, LIST, count as u32);
                for i in 0..6u32 {
                    let p = if (seed + i) % 3 == 0 {
                        0
                    } else {
                        SAMPLES + 4 * i
                    };
                    put32(c, LIST + 4 + 4 * i, p);
                }
                args(c, &[LIST]);
            },
        );
    }

    // --- CrowdAudio_DestroyInstance. -----------------------------------------------------------
    // Branches: flags bit 0 clear (no delete: 0, 2, 4, high-word-only) and set (delete: 1, 3,
    // 0x1_0000_0001, all ones); f12 is random at the stop-sound call and zero at remove-sources.

    #[test]
    fn crowd_audio_destroy_instance_boundary() {
        run(
            a_crowd_audio_destroy_instance,
            0x002a_4e38,
            48,
            &|c, seed| {
                let flags: u64 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x1_0000_0001,
                    5 => 0x1_0000_0000,
                    6 => 0xffff_ffff_ffff_ffff,
                    _ => 4,
                };
                args(c, &[CROWD_INSTANCE]);
                c.g[A1][0] = flags;
            },
        );
    }
}

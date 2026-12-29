//! The sound driver's critical-section depth and its zero-input callbacks.
//!
//! `seg_2B4578.c:1927/1947` declares `SNDSYS_entercritical(void)` and
//! `SNDSYS_leavecritical(void)`, with `void (*gMutexLockFn[])(void)` and
//! `void (*gMutexUnlockFn_58D8[])(void)`. The original ELF initializes those
//! slots to DefaultMutexLockFn (0x3b5860) and DefaultMutexUnlockFn (0x3b5880).
//! Their declared SNDI_mutexlock/unlock targets are the native, zero-input
//! owners in `ssx3-game/src/game/lib/mutex.rs:67/78`.
//!
//! All fourteen instructions of each wrapper were checked. Neither reads
//! incoming a2/a3, t0-t3 or floating-point lanes. They physically survive to
//! the indirect call, but the callback interface consumes none of them.
//! Lock replaces a0 with the hook at 0x3b58a8; unlock replaces a0 with 0x450000
//! and a1 with the hook at 0x3b58e8/0x3b58f0. After the call, lock only reloads
//! and increments the live depth; unlock only restores ra/sp. Thus there is
//! no continuation consumer of any incoming argument lane or callback result.

use crate::abi;
use crate::call::{Flow, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;

const SND_LOCK_HOOK: u32 = 0x0044_c46c;
const SND_UNLOCK_HOOK: u32 = 0x0044_c470;
const SND_GLOBALS: u32 = 0x0050_a8e8;
const SND_LOCK_DEPTH: u32 = SND_GLOBALS + 0x176;

pub fn snd_lock(c: &mut Cpu) -> Flow {
    let hook = c.lw(SND_LOCK_HOOK) as u32;
    gcall(c, hook, [])?;
    // The callback can change the depth, including wrapping it.
    let depth = c.lbu(SND_LOCK_DEPTH) as u8;
    c.sb(SND_LOCK_DEPTH, u64::from(depth.wrapping_add(1)));
    Ok(())
}

pub fn snd_unlock(c: &mut Cpu) -> Flow {
    let depth = c.lbu(SND_LOCK_DEPTH) as u8;
    let hook = c.lw(SND_UNLOCK_HOOK) as u32;
    c.sb(SND_LOCK_DEPTH, u64::from(depth.wrapping_sub(1)));
    gcall(c, hook, [])?;
    Ok(())
}

fn lock_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    if snd_lock(c).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn unlock_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    if snd_unlock(c).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// SND_Lock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lock_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b58a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(lock_adapter)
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
        let return_address = c.g[RA][0];
        if snd_lock(c).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Unlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unlock_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b58d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(unlock_adapter)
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
        let return_address = c.g[RA][0];
        if snd_unlock(c).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_58a0, lock_adapter, "SND_Lock"),
    (0x003b_58d8, unlock_adapter, "SND_Unlock"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0, V1};
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f0b8;
    const MAGIC: u32 = 0x6e12_001b;
    const BASE: u32 = DATA + 0x1c0000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE_DEPTH: u32 = BASE + 8;
    const CALLBACK_DEPTH: u32 = BASE + 12;
    const REPOINT: u32 = BASE + 16;
    const OUTCOME: u32 = BASE + 20;
    const UNWIND_PC: u32 = BASE + 24;
    const JOURNAL: u32 = BASE + 0x100;
    const DEFAULT_LOCK: u32 = 0x003b_5860;
    const DEFAULT_UNLOCK: u32 = 0x003b_5880;
    const RETURN_PC: u32 = 0x0010_0010;

    fn callback(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 2, "bounded critical-section callback journal");
        let at = JOURNAL + index * 16;
        c.bus.write32(CALL_COUNT, index + 1);
        c.bus.write32(at, target);
        let depth = c.lbu(SND_LOCK_DEPTH) as u32;
        c.bus.write32(at + 4, depth);
        let lock_hook = c.bus.read32(SND_LOCK_HOOK);
        let unlock_hook = c.bus.read32(SND_UNLOCK_HOOK);
        c.bus.write32(at + 8, lock_hook);
        c.bus.write32(at + 12, unlock_hook);
        // The formal callback is void(void): neither its answer nor any
        // integer/float input register is an observable part of the journal.
        fakes::fake_call(c, target);
        if c.bus.read32(MUTATE_DEPTH) != 0 {
            let depth = c.bus.read32(CALLBACK_DEPTH);
            c.sb(SND_LOCK_DEPTH, u64::from(depth));
        }
        if c.bus.read32(REPOINT) != 0 {
            let replacement = if target == DEFAULT_LOCK {
                DEFAULT_UNLOCK
            } else {
                DEFAULT_LOCK
            };
            c.bus.write32(SND_LOCK_HOOK, replacement);
            c.bus.write32(SND_UNLOCK_HOOK, replacement);
        }
        let hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3, V0, V1]
            .into_iter()
            .enumerate()
        {
            c.g[reg] = [
                fakes::mix(hash ^ i as u64),
                fakes::mix(hash ^ (i + 16) as u64),
            ];
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(hash ^ (i + 32) as u64) as u32;
        }
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    static PREV_LOCK: AtomicUsize = AtomicUsize::new(0);
    static PREV_UNLOCK: AtomicUsize = AtomicUsize::new(0);

    fn fake_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_LOCK);
        }
        callback(c, DEFAULT_LOCK);
    }

    fn fake_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_UNLOCK);
        }
        callback(c, DEFAULT_UNLOCK);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        // The ELF initializes both hook slots to the default callbacks.
        c.bus.write32(SND_LOCK_HOOK, DEFAULT_LOCK);
        c.bus.write32(SND_UNLOCK_HOOK, DEFAULT_UNLOCK);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            match seed % 6 {
                1 => 0,
                3 | 5 => 1,
                _ => u32::MAX,
            },
        );
        c.bus.write32(MUTATE_DEPTH, u32::from(seed % 3 != 0));
        c.bus
            .write32(CALLBACK_DEPTH, [0, 255, 1, 128][(seed / 3 % 4) as usize]);
        c.bus.write32(REPOINT, (seed / 4) & 1);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.sb(
            SND_LOCK_DEPTH,
            [0, 1, 2, 127, 128, 254, 255, 37][(seed % 8) as usize],
        );
        // No incoming lane has an ABI meaning here. Include noncanonical
        // low/high 64-bit halves rather than assuming ordinary word callers.
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg] = [
                0x8123_4567_8000_0000 ^ (u64::from(seed) << 8) ^ i as u64,
                0xfedc_ba98_7654_3210 ^ u64::from(seed) ^ i as u64,
            ];
        }
        fakes::hook(0x003b_5860, fake_lock, &PREV_LOCK);
        fakes::hook(0x003b_5880, fake_unlock, &PREV_UNLOCK);
    }

    fn run(c: &mut Cpu, body: GuestFn, locking: bool) {
        let slot = if locking {
            SND_LOCK_HOOK
        } else {
            SND_UNLOCK_HOOK
        };
        // The harness's caller: each call returns to `RETURN_PC`, the run as a whole to it.
        let caller = c.g[RA][0];
        for index in 0..2 {
            let before = c.lbu(SND_LOCK_DEPTH) as u8;
            let target = c.bus.read32(slot);
            c.g[RA][0] = u64::from(RETURN_PC);
            body(c);
            assert_eq!(c.bus.read32(CALL_COUNT), index + 1);
            assert_eq!(c.bus.read32(JOURNAL + index * 16), target);
            let at_callback = if locking {
                before
            } else {
                before.wrapping_sub(1)
            };
            assert_eq!(
                c.bus.read32(JOURNAL + index * 16 + 4),
                u32::from(at_callback),
            );
            let unwound = index == c.bus.read32(UNWIND_AT);
            let after_callback = if c.bus.read32(MUTATE_DEPTH) != 0 {
                c.bus.read32(CALLBACK_DEPTH) as u8
            } else {
                at_callback
            };
            let expected = if locking && !unwound {
                after_callback.wrapping_add(1)
            } else {
                after_callback
            };
            assert_eq!(c.lbu(SND_LOCK_DEPTH), u64::from(expected));
            if unwound {
                assert_eq!(c.pc, 0xdead_0000 | index << 4);
                c.bus.write32(OUTCOME, 2);
                c.bus.write32(UNWIND_PC, c.pc);
                return;
            }
            assert_eq!(c.pc, RETURN_PC);
        }
        c.bus.write32(OUTCOME, 1);
        c.g[RA][0] = caller;
        c.pc = caller as u32;
    }

    fn new_lock(c: &mut Cpu) {
        run(c, lock_adapter, true);
    }

    #[test]
    fn snd_lock_boundary() {
        // Zero/interior/wrap depths, callbacks overwriting the live byte and
        // both hook slots, repeated target sampling, and either call unwinding.
        fakes::boundary(new_lock, 48, &|c, seed| {
            setup(c, seed, 0x003b_58a0);
        });
    }

    fn new_unlock(c: &mut Cpu) {
        run(c, unlock_adapter, false);
    }

    #[test]
    fn snd_unlock_boundary() {
        // Underflow/zero/interior depths; the callback sees the decrement
        // even on unwind, and its own depth/target mutations survive.
        fakes::boundary(new_unlock, 48, &|c, seed| {
            setup(c, seed, 0x003b_58d8);
        });
    }
}

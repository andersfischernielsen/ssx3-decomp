//! `EAMutex_Lock` (0x3e5700) and `EAMutex_Unlock` (0x3e5760), native: the recursive mutex of the
//! allocator and the file system.
//!
//! The originals guard the owner and the depth with a kernel semaphore. Here every guest thread is
//! a job, and a job gives the machine up only where it awaits, never inside a lock. So the mutex
//! is its owner and depth words and nothing else: no wait, no signal, no switch to another thread.
//! The words keep their layout for the code that reads them. The semaphore's id behind them is
//! neither set nor read.
//!
//! A mutex that another thread holds cannot be waited for, because nothing would run the holder.
//! Taking one stops the machine with a message.
//!
//! Neither function has a result, and `v0` stays as it is. The originals leave what the kernel
//! answered there.

use crate::abi::ret;
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// The id of the thread that holds the mutex, 0 when it is free.
const OWNER: u32 = 0x4;
/// How often the owner has taken it.
const DEPTH: u32 = 0x8;

fn current_thread(c: &mut Cpu) -> u32 {
    (c.hooks.thread_id)(c)
}

/// `void EAMutex_Lock(EAMutex* mutex)` (0x3e5700).
fn lock(c: &mut Cpu, mutex: Addr) {
    let thread = current_thread(c);
    let owned = mutex.off(OWNER).read_u32(c) == thread;
    let depth = mutex.off(DEPTH).read_u32(c);
    if !owned {
        if depth as i32 > 0 {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "EAMutex_Lock: held by another thread");
            return;
        }
        mutex.off(OWNER).write_u32(c, thread);
    }
    mutex.off(DEPTH).write_u32(c, depth.wrapping_add(1));
}

/// `void EAMutex_Unlock(EAMutex* mutex)` (0x3e5760): give up one level, and the mutex with the
/// last one. A thread that does not hold the mutex changes nothing.
fn unlock(c: &mut Cpu, mutex: Addr) {
    let thread = current_thread(c);
    if mutex.off(OWNER).read_u32(c) != thread {
        return;
    }
    let depth = mutex.off(DEPTH).read_u32(c).wrapping_sub(1);
    mutex.off(DEPTH).write_u32(c, depth);
    if depth == 0 {
        mutex.off(OWNER).write_u32(c, 0);
    }
}

fn a_lock(c: &mut Cpu) {
    adapt(c, e_lock)
}

fn e_lock(c: &mut Cpu, a: &Args) -> Done {
    let mutex = Addr(a.w(0));
    lock(c, mutex);
    Ok(Out::VOID)
}

fn a_unlock(c: &mut Cpu) {
    adapt(c, e_unlock)
}

fn e_unlock(c: &mut Cpu, a: &Args) -> Done {
    let mutex = Addr(a.w(0));
    unlock(c, mutex);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// EAMutex_Lock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lock(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5700;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lock)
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
        let mutex = Addr(x0);
        lock(c, mutex);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAMutex_Unlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unlock(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unlock)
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
        let mutex = Addr(x0);
        unlock(c, mutex);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_5700, a_lock, "EAMutex_Lock"),
    (0x003e_5760, a_unlock, "EAMutex_Unlock"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, fresh};
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};

    const MAGIC: u64 = 0x5e0a_4c0b;
    const RESULT: u32 = DATA + 0x1_1000;
    const MUTEX: Addr = Addr(DATA + 0x1_1104);
    /// The semaphore's id, which only the originals use.
    const SEMAPHORE: u32 = 0xc;
    /// The flag that sends the original's signal through the interrupt-safe call.
    const IN_INTERRUPT: u32 = 0x0045_0de4;
    /// The thread the original's `GetThreadId` answers with under [`kernel_map`].
    const THREAD: u32 = 1;

    fn thread_one(_: &mut Cpu) -> u32 {
        THREAD
    }

    fn keep_pc(c: &mut Cpu, f: GuestFn) {
        f(c);
        let pc = c.pc;
        c.bus.write32(RESULT, pc);
    }

    /// Mutexes in every state the native lock accepts: free, held by this thread at several
    /// depths, and for the unlock also held by another thread. The kernel calls of the original
    /// and what they leave in `v0` are not part of the comparison.
    fn compare(entry: u32, typed: GuestFn, unlocking: bool) {
        fakes::boundary_mapped(
            typed,
            300,
            &|c, seed| {
                c.pc = entry;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                c.hooks.thread_id = thread_one;
                let random = r.next_u32();
                let (owner, depth) = match seed % 5 {
                    0 => (0, 0),
                    1 => (THREAD, 1),
                    2 => (THREAD, [2, 3, 0x7fff_ffff, 0][random as usize % 4]),
                    3 if unlocking => (THREAD + 1, 1 + random % 3),
                    3 => (THREAD + 1, [0, u32::MAX][random as usize % 2]),
                    _ => (random | 2, 0),
                };
                c.bus.write32(MUTEX.0, r.next_u32());
                MUTEX.off(OWNER).write_u32(c, owner);
                MUTEX.off(DEPTH).write_u32(c, depth);
                MUTEX.off(SEMAPHORE).write_u32(c, r.next_u32());
                c.bus.write32(IN_INTERRUPT, r.next_u32() % 2);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | MUTEX.0 as u64;
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn lock_boundary() {
        compare(0x003e_5700, |c| keep_pc(c, a_lock), false);
    }

    #[test]
    fn unlock_boundary() {
        compare(0x003e_5760, |c| keep_pc(c, a_unlock), true);
    }

    const SEVEN: u32 = 7;
    const OTHER: u32 = 8;

    fn thread_seven(_: &mut Cpu) -> u32 {
        SEVEN
    }

    fn words(c: &mut Cpu) -> [u32; 2] {
        [OWNER, DEPTH].map(|field| MUTEX.off(field).read_u32(c))
    }

    /// Every way through both functions: the words before and after. None touches `v0`, which
    /// callers hand on, or the semaphore's id, which nothing sets here.
    #[test]
    fn every_path_leaves_v0_and_the_semaphore_alone() {
        const POISON: u32 = 0x8000_0004;
        const INCOMING: u64 = 0x1234_5678_9abc_def0;
        let cases: [(GuestFn, [u32; 2], [u32; 2]); 8] = [
            (a_lock, [0, 0], [SEVEN, 1]),
            (a_lock, [SEVEN, 1], [SEVEN, 2]),
            (a_lock, [OTHER, 0], [SEVEN, 1]),
            (a_lock, [OTHER, 1], [OTHER, 1]),
            (a_unlock, [SEVEN, 2], [SEVEN, 1]),
            (a_unlock, [SEVEN, 1], [0, 0]),
            (a_unlock, [OTHER, 1], [OTHER, 1]),
            (a_unlock, [0, 0], [0, 0]),
        ];
        for (i, (f, before, after)) in cases.into_iter().enumerate() {
            let mut c = fresh();
            c.hooks.thread_id = thread_seven;
            c.hooks.fatal = |_, _, _| {};
            MUTEX.off(OWNER).write_u32(&mut c, before[0]);
            MUTEX.off(DEPTH).write_u32(&mut c, before[1]);
            MUTEX.off(SEMAPHORE).write_u32(&mut c, POISON);
            c.g[A0][0] = MUTEX.0 as u64;
            c.g[V0][0] = INCOMING;
            f(&mut c);
            assert_eq!(words(&mut c), after, "case {i}");
            assert_eq!(c.g[V0][0], INCOMING, "case {i}");
            assert_eq!(MUTEX.off(SEMAPHORE).read_u32(&mut c), POISON, "case {i}");
        }
    }

    /// Three levels deep and back out: the owner goes only with the last level.
    #[test]
    fn lock_is_recursive() {
        let mut c = fresh();
        c.hooks.thread_id = thread_seven;
        for depth in 1..=3 {
            lock(&mut c, MUTEX);
            assert_eq!(words(&mut c), [SEVEN, depth]);
        }
        for depth in [2, 1] {
            unlock(&mut c, MUTEX);
            assert_eq!(words(&mut c), [SEVEN, depth]);
        }
        unlock(&mut c, MUTEX);
        assert_eq!(words(&mut c), [0, 0]);
    }

    /// Taking a mutex another thread holds stops the machine and leaves the mutex as it was.
    #[test]
    fn lock_held_by_another_thread_stops_the_machine() {
        let mut c = fresh();
        c.hooks.thread_id = thread_seven;
        c.hooks.fatal = |c, pc, message| {
            assert_eq!(message, "EAMutex_Lock: held by another thread");
            c.g[RA][0] = pc as u64 + 0x8000_0000;
        };
        MUTEX.off(OWNER).write_u32(&mut c, OTHER);
        MUTEX.off(DEPTH).write_u32(&mut c, 1);
        c.pc = 0x003e_5700;
        lock(&mut c, MUTEX);
        assert_eq!(c.g[RA][0], 0x803e_5700);
        assert_eq!(words(&mut c), [OTHER, 1]);
    }
}

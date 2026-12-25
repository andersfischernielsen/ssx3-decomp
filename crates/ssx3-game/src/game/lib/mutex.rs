//! The sound driver's recursive mutex (`SND_MutexLock/Unlock`) for
//! the single loop (`docs/plans/single-loop.md`, milestone C): the jobs run one at a time and
//! never lose the machine inside a lock (a job gives it up only at its awaits), so a mutex is
//! its owner and depth words and nothing else: no semaphore wait or signal, no thread-id
//! syscall. The words keep their layout (owner thread id, depth) for the code that reads them.
//! A lock another thread holds cannot be waited for (nothing would run it): that halts with a
//! message, like every wait that has no resume point.

use crate::abi::ret;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

fn thread(c: &mut Cpu) -> u32 {
    (c.hooks.thread_id)(c)
}

fn contended(c: &mut Cpu, what: &str) {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
}

/// A recursive lock on the words `owner` (thread id, `free` when unowned) and `depth`.
fn lock(c: &mut Cpu, owner: u32, depth: u32, what: &str) {
    let me = thread(c);
    if c.lw(owner) as u32 == me {
        let d = c.lw(depth) as u32;
        c.sw(depth, d.wrapping_add(1) as u64);
    } else if c.lw(depth) as i32 > 0 {
        contended(c, what);
    } else {
        c.sw(owner, me as u64);
        let d = c.lw(depth) as u32;
        c.sw(depth, d.wrapping_add(1) as u64);
    }
}

/// Release one level; the owner word becomes `free` when the last level goes.
fn unlock(c: &mut Cpu, owner: u32, depth: u32, free: u32) {
    let me = thread(c);
    if c.lw(owner) as u32 == me {
        let d = (c.lw(depth) as u32).wrapping_sub(1);
        c.sw(depth, d as u64);
        if d == 0 {
            c.sw(owner, free as u64);
        }
    }
}

const SND_OWNER: u32 = 0x0050_ad00 + 0x1b14;
const SND_DEPTH: u32 = 0x0050_ad00 + 0x1b18;

/// `void SND_MutexLock(void)` (0x3c3380): the sound driver's lock.
pub fn snd_mutex_lock(c: &mut Cpu) {
    lock(
        c,
        SND_OWNER,
        SND_DEPTH,
        "SND_MutexLock: held by another thread",
    );
    ret(c);
}

/// `void SND_MutexUnlock(void)` (0x3c33e0): the owner is -1 when free.
pub fn snd_mutex_unlock(c: &mut Cpu) {
    unlock(c, SND_OWNER, SND_DEPTH, u32::MAX);
    ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fresh;

    fn tid5(_: &mut Cpu) -> u32 {
        5
    }

    fn setup() -> Box<Cpu> {
        let mut c = fresh();
        c.hooks.thread_id = tid5;
        c.g[RA][0] = 0x40;
        c
    }

    #[test]
    fn snd_mutex_frees_to_minus_one() {
        let mut c = setup();
        c.sw(SND_OWNER, u32::MAX as u64);
        snd_mutex_lock(&mut c);
        assert_eq!((c.lw(SND_OWNER) as u32, c.lw(SND_DEPTH) as u32), (5, 1));
        snd_mutex_unlock(&mut c);
        assert_eq!(
            (c.lw(SND_OWNER) as u32, c.lw(SND_DEPTH) as u32),
            (u32::MAX, 0)
        );
    }

    #[test]
    fn a_lock_held_by_another_thread_halts() {
        let mut c = setup();
        c.sw(SND_OWNER, 9);
        c.sw(SND_DEPTH, 1);
        c.hooks.fatal = |c, _, _| c.cop0[0] = 0xdead;
        snd_mutex_lock(&mut c);
        assert_eq!(c.cop0[0], 0xdead);
        assert_eq!((c.lw(SND_OWNER) as u32, c.lw(SND_DEPTH) as u32), (9, 1));
    }
}

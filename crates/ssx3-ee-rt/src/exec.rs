//! A small single-threaded executor for the game's sequential load chains
//! (`docs/plans/single-loop.md`, milestone A).
//!
//! A job is an `async fn` over a [`Ctx`]. It reaches the machine through
//! [`Ctx::cpu`], which borrows the context, so the compiler rejects a `&mut Cpu`
//! kept across an `.await`. Each job owns a register file ([`Regs`]): it is
//! swapped in while the job is polled and out again afterwards, so a body that
//! keeps its locals in registers survives a suspension. The only suspension
//! point is [`Ctx::sleep`] (whole frames). There are no wakers: the frame driver
//! polls every job once per frame.

use crate::cpu::Cpu;
use std::cell::Cell;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

thread_local! {
    static CPU: Cell<*mut Cpu> = const { Cell::new(std::ptr::null_mut()) };
    static FRAME: Cell<u64> = const { Cell::new(0) };
}

/// The register state a job owns.
#[derive(Clone, Copy)]
pub struct Regs {
    g: [[u64; 2]; 32],
    hi: [u64; 2],
    lo: [u64; 2],
    sa: u32,
    f: [u32; 32],
    facc: u32,
    fcr31: u32,
    pc: u32,
    depth: u32,
}

impl Regs {
    pub fn of(c: &Cpu) -> Self {
        Self {
            g: c.g,
            hi: c.hi,
            lo: c.lo,
            sa: c.sa,
            f: c.f,
            facc: c.facc,
            fcr31: c.fcr31,
            pc: c.pc,
            depth: c.depth,
        }
    }

    pub fn load(&self, c: &mut Cpu) {
        c.g = self.g;
        c.hi = self.hi;
        c.lo = self.lo;
        c.sa = self.sa;
        c.f = self.f;
        c.facc = self.facc;
        c.fcr31 = self.fcr31;
        c.pc = self.pc;
        c.depth = self.depth;
    }
}

/// Handle to the machine for the job being polled. Not `Copy`: [`Ctx::cpu`]
/// and every `.await` on a `Ctx` method need it exclusively.
pub struct Ctx(PhantomData<*mut ()>);

impl Ctx {
    /// The machine, while a job is being polled.
    pub fn cpu(&mut self) -> &mut Cpu {
        let p = CPU.with(Cell::get);
        assert!(!p.is_null(), "Ctx::cpu outside Executor::poll");
        // SAFETY: `poll` set the pointer from a live `&mut Cpu` that outlives the
        // poll, and one job runs at a time; the returned borrow is tied to
        // `&mut self`, so it cannot live across an `.await` on this context.
        unsafe { &mut *p }
    }

    /// A handle for a job awaited inside this one (it runs in this poll, with this machine).
    pub fn child(&mut self) -> Ctx {
        Ctx(PhantomData)
    }

    /// The frame number being polled.
    pub fn frame(&self) -> u64 {
        FRAME.with(Cell::get)
    }

    /// Suspend until the next poll.
    pub fn yield_now(&mut self) -> YieldNow {
        YieldNow(false)
    }

    /// Suspend until `frames` more frames have been polled (at least one).
    pub fn sleep(&mut self, frames: u64) -> Sleep {
        Sleep {
            until: self.frame() + frames.max(1),
        }
    }
}

/// Suspend until the next poll of the jobs (which comes whenever the frame
/// driver looks for work again, not once per frame).
pub struct YieldNow(bool);

impl Future for YieldNow {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            Poll::Pending
        }
    }
}

pub struct Sleep {
    until: u64,
}

impl Future for Sleep {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if FRAME.with(Cell::get) >= self.until {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// What a native job is registered as: a constructor of its future.
pub type JobFn = fn(Ctx) -> Pin<Box<dyn Future<Output = ()>>>;

type Fut = Pin<Box<dyn Future<Output = ()>>>;
type Done = Box<dyn FnOnce(&mut Cpu)>;

struct Job {
    fut: Fut,
    regs: Regs,
    done: Option<Done>,
    /// What the owner uses to identify the job (the kernel: its thread id).
    tag: i32,
}

/// Called around each poll of a job: `(machine, tag, entering)`.
pub type Around<'a> = &'a mut dyn FnMut(&mut Cpu, i32, bool);

#[derive(Default)]
pub struct Executor {
    jobs: Vec<Job>,
    frame: u64,
}

impl Executor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a job with the registers of `c` as they are now, and run it up to
    /// its first suspension. `done` runs (with the job's registers) when it ends.
    pub fn spawn<F: Future<Output = ()> + 'static>(
        &mut self,
        c: &mut Cpu,
        tag: i32,
        done: Option<Done>,
        f: impl FnOnce(Ctx) -> F,
    ) {
        self.spawn_idle(c, tag, done, f);
        let i = self.jobs.len() - 1;
        FRAME.with(|f| f.set(self.frame));
        if Self::step(&mut self.jobs[i], c, &mut |_, _, _| {}) {
            self.jobs.remove(i);
        }
    }

    /// Like [`Executor::spawn`], but the job first runs at the next poll.
    pub fn spawn_idle<F: Future<Output = ()> + 'static>(
        &mut self,
        c: &mut Cpu,
        tag: i32,
        done: Option<Done>,
        f: impl FnOnce(Ctx) -> F,
    ) {
        self.jobs.push(Job {
            fut: Box::pin(f(Ctx(PhantomData))),
            regs: Regs::of(c),
            done,
            tag,
        });
    }

    /// The tags of the jobs not finished yet.
    pub fn tags(&self) -> impl Iterator<Item = i32> + '_ {
        self.jobs.iter().map(|j| j.tag)
    }

    /// Drop the jobs `end` names, unfinished: their futures are dropped and `done` does not run.
    pub fn end_where(&mut self, end: impl Fn(i32) -> bool) {
        self.jobs.retain(|j| !end(j.tag));
    }

    /// Jobs not finished yet.
    pub fn pending(&self) -> usize {
        self.jobs.len()
    }

    /// Take over the jobs of `other` (spawned while this executor was polled).
    pub fn absorb(&mut self, other: &mut Executor) {
        self.jobs.append(&mut other.jobs);
    }

    /// Poll every job once, in spawn order, at frame number `frame`; finished
    /// jobs go. `around` runs before and after each poll.
    pub fn poll_at(&mut self, c: &mut Cpu, frame: u64, around: Around) {
        self.frame = frame;
        FRAME.with(|f| f.set(frame));
        self.jobs.retain_mut(|j| !Self::step(j, c, around));
    }

    /// One frame: [`Executor::poll_at`] the next frame number.
    pub fn poll(&mut self, c: &mut Cpu) {
        self.poll_at(c, self.frame + 1, &mut |_, _, _| {});
    }

    /// Poll one job on `c` with its registers; true when it finished.
    fn step(j: &mut Job, c: &mut Cpu, around: Around) -> bool {
        let host = Regs::of(c);
        around(c, j.tag, true);
        j.regs.load(c);
        let prev = CPU.with(|p| p.replace(c));
        let mut cx = Context::from_waker(Waker::noop());
        let ready = j.fut.as_mut().poll(&mut cx).is_ready();
        CPU.with(|p| p.set(std::ptr::null_mut()));
        j.regs = Regs::of(c);
        if ready && let Some(d) = j.done.take() {
            d(c);
        }
        host.load(c);
        around(c, j.tag, false);
        CPU.with(|p| p.set(prev));
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn cpu() -> Box<Cpu> {
        Cpu::new(
            Box::<crate::platform::NullPlatform>::default(),
            crate::cpu::Hooks::DETACHED,
        )
    }

    #[test]
    fn job_runs_across_frames_with_its_own_registers() {
        let mut c = cpu();
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut ex = Executor::new();
        c.g[16][0] = 100;
        let l = log.clone();
        ex.spawn(&mut c, 0, None, |mut cx| async move {
            for i in 0..3u64 {
                cx.cpu().g[16][0] += 1;
                l.borrow_mut().push((cx.frame(), i, cx.cpu().g[16][0]));
                cx.sleep(2).await;
            }
        });
        // The host's own register is untouched between polls.
        c.g[16][0] = 7;
        for _ in 0..8 {
            ex.poll(&mut c);
            assert_eq!(c.g[16][0], 7);
        }
        assert_eq!(*log.borrow(), vec![(0, 0, 101), (2, 1, 102), (4, 2, 103)]);
        assert_eq!(ex.pending(), 0);
    }

    #[test]
    fn jobs_poll_in_spawn_order_and_done_runs_once() {
        let mut c = cpu();
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut ex = Executor::new();
        for n in 0..3 {
            let (l, d) = (log.clone(), log.clone());
            ex.spawn(
                &mut c,
                0,
                Some(Box::new(move |_| d.borrow_mut().push(100 + n))),
                |mut cx| async move {
                    l.borrow_mut().push(n);
                    cx.sleep(1).await;
                    l.borrow_mut().push(n + 10);
                },
            );
        }
        ex.poll(&mut c);
        ex.poll(&mut c);
        assert_eq!(*log.borrow(), vec![0, 1, 2, 10, 100, 11, 101, 12, 102]);
    }

    #[test]
    #[should_panic(expected = "outside Executor::poll")]
    fn cpu_outside_poll_panics() {
        Ctx(PhantomData).cpu();
    }
}

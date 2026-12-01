//! A small single-threaded executor for the game's sequential load chains
//! (`docs/plans/single-loop.md`, milestone A).
//!
//! A chain is an `async fn` that never holds the [`Cpu`] across an `.await`:
//! it reaches it through [`Ctx::with`], which only works while [`Executor::poll`]
//! is running. The only suspension point is [`Ctx::sleep`] (whole frames). There
//! are no wakers: the frame driver polls every job once per frame.

use crate::cpu::Cpu;
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

thread_local! {
    static CPU: Cell<*mut Cpu> = const { Cell::new(std::ptr::null_mut()) };
    static FRAME: Cell<u64> = const { Cell::new(0) };
}

/// Handle to the machine for the job being polled. Zero-sized and `Copy`.
#[derive(Clone, Copy)]
pub struct Ctx;

impl Ctx {
    /// Run `f` on the machine. Never nest, never keep the reference past `f`.
    pub fn with<R>(self, f: impl FnOnce(&mut Cpu) -> R) -> R {
        let p = CPU.with(|p| p.replace(std::ptr::null_mut()));
        assert!(!p.is_null(), "Ctx::with outside Executor::poll, or nested");
        // SAFETY: `poll` set the pointer from a live `&mut Cpu` and gets it
        // back below; it is cleared while `f` runs, so no second borrow exists.
        let r = f(unsafe { &mut *p });
        CPU.with(|q| q.set(p));
        r
    }

    /// The frame number being polled.
    pub fn frame(self) -> u64 {
        FRAME.with(Cell::get)
    }

    /// Suspend until `frames` more frames have been polled (0: resume at the
    /// next poll, like a yield).
    pub fn sleep(self, frames: u64) -> Sleep {
        Sleep {
            until: self.frame() + frames.max(1),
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

type Job = Pin<Box<dyn Future<Output = ()>>>;

#[derive(Default)]
pub struct Executor {
    jobs: Vec<Job>,
    frame: u64,
}

impl Executor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a job. It first runs at the next [`Executor::poll`].
    pub fn spawn<F: Future<Output = ()> + 'static>(&mut self, f: impl FnOnce(Ctx) -> F) {
        self.jobs.push(Box::pin(f(Ctx)));
    }

    /// Jobs not finished yet.
    pub fn pending(&self) -> usize {
        self.jobs.len()
    }

    /// One frame: poll every job once, in spawn order; finished jobs go.
    pub fn poll(&mut self, c: &mut Cpu) {
        self.frame += 1;
        FRAME.with(|f| f.set(self.frame));
        CPU.with(|p| p.set(c));
        let mut cx = Context::from_waker(Waker::noop());
        self.jobs
            .retain_mut(|j| j.as_mut().poll(&mut cx).is_pending());
        CPU.with(|p| p.set(std::ptr::null_mut()));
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
    fn job_runs_across_frames_and_sees_the_machine() {
        let mut c = cpu();
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut ex = Executor::new();
        let l = log.clone();
        ex.spawn(|cx| async move {
            for i in 0..3u64 {
                cx.with(|c| c.g[8][0] += 1);
                l.borrow_mut().push((cx.frame(), i));
                cx.sleep(2).await;
            }
        });
        for _ in 0..8 {
            ex.poll(&mut c);
        }
        assert_eq!(c.g[8][0], 3);
        assert_eq!(*log.borrow(), vec![(1, 0), (3, 1), (5, 2)]);
        assert_eq!(ex.pending(), 0);
    }

    #[test]
    fn jobs_poll_in_spawn_order() {
        let mut c = cpu();
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut ex = Executor::new();
        for n in 0..3 {
            let l = log.clone();
            ex.spawn(|cx| async move {
                l.borrow_mut().push(n);
                cx.sleep(1).await;
                l.borrow_mut().push(n + 10);
            });
        }
        ex.poll(&mut c);
        ex.poll(&mut c);
        assert_eq!(*log.borrow(), vec![0, 1, 2, 10, 11, 12]);
    }

    #[test]
    #[should_panic(expected = "outside Executor::poll")]
    fn with_outside_poll_panics() {
        Ctx.with(|_| ());
    }
}

//! The call protocol: how a replacement calls other guest functions.
//!
//! A replacement that calls guest code has to look, from the outside,
//! exactly like the compiled function:
//!
//! - the same stack frame: `sp -= size`, `ra` saved with `sd`, callee-saved
//!   registers saved with `sq` (all 128 bits) at the same offsets ([`Frame`]);
//! - the same registers at the moment of each call: arguments, `ra = return
//!   address`, `pc = callee`, and also the scratch values the original
//!   happens to leave in v0/v1/a2.. (a callee may not touch them, so they can
//!   survive to the caller's caller). Write them in a marked "registers at
//!   the call" block before each call;
//! - the call itself through the generated function path ([`Callee`]: the
//!   shard's `f_X` or its readable alias, which goes through the override
//!   slot, so a replaced callee is reached too) or through the function
//!   table ([`call_ptr`]: `call_indirect`, for `jalr` and for the cross-shard
//!   direct calls the generator emitted as `call_indirect`);
//! - the unwind check (below);
//! - cycles charged block by block at the same points relative to the calls
//!   (a callee sees `c.cycles`);
//! - the epilogue reloading saved registers through the current `sp`.
//!
//! Callee-saved values (`this` in s0 ...) can be kept in Rust locals after a
//! call: every guest function preserves s0-s7 and sp.
//!
//! # Host-thread unwind
//!
//! An event delivered inside a callee (a thread switch, a VBlank that
//! completes a frame) can ask the host thread to unwind back to the
//! trampoline, which later continues the guest thread at its saved `pc`. A
//! callee that unwinds returns with `pc` somewhere other than the return
//! address. The compiled caller then returns at once, leaving every register
//! as it is, and so must a replacement: the calling helpers return [`Flow`]
//! (`Err(Unwound)` when `pc != ret`), bodies propagate it with `?`, and
//! [`guest`] turns such a body into a plain `fn(&mut Cpu)`. Nothing after
//! the call runs in the replacement. (Loops that check events themselves
//! follow the rules in [`crate::events`].)
//!
//! Tests drive these paths with fake callees that unwind at chosen call
//! indices (`difftest::fakes`).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::{GuestFn, call_indirect};

use crate::guest::Addr;

/// A callee did not return to the expected address: the caller must return
/// immediately (host-thread unwind).
#[derive(Debug)]
pub struct Unwound;

/// Result of a body that makes calls.
pub type Flow = Result<(), Unwound>;

/// Run a body written with `?` on calls as a guest function.
#[inline(always)]
pub fn guest(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Flow) {
    let _ = body(c);
}

/// A direct-call target: guest address and the generated function
/// (`ssx3_ee::sNN::f_X` or its readable alias, which dispatches through its
/// override slot).
#[derive(Clone, Copy)]
pub struct Callee {
    pub addr: u32,
    pub f: GuestFn,
}

impl Callee {
    /// `jal addr` returning to `ret`.
    #[inline]
    pub fn call(self, c: &mut Cpu, ret: u32) -> Flow {
        c.g[RA][0] = sx(ret);
        c.pc = self.addr;
        (self.f)(c);
        returned(c, ret)
    }
}

/// `jalr target` returning to `ret` (through the function table).
#[inline]
pub fn call_ptr(c: &mut Cpu, target: u32, ret: u32) -> Flow {
    c.g[RA][0] = sx(ret);
    c.pc = target;
    call_indirect(c, target);
    returned(c, ret)
}

/// `Ok` if the callee came back to `ret`.
#[inline(always)]
pub fn returned(c: &Cpu, ret: u32) -> Flow {
    if c.pc == ret { Ok(()) } else { Err(Unwound) }
}

/// What a one-call wrapper calls.
#[derive(Clone, Copy)]
pub enum Target {
    /// A direct call through the generated function.
    Direct(Callee),
    /// A call through the function table (`call_indirect`).
    Table(u32),
}

/// The shape of gcc's 7-cycle forwarding wrappers: a 0x10 frame holding
/// `ra`, optionally `a0 = *(a0 + off)` (`lw`), one call returning to `ret`,
/// return what the callee returned.
pub fn tail_wrapper(c: &mut Cpu, a0_field: Option<u32>, target: Target, ret: u32) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        if let Some(off) = a0_field {
            c.g[A0][0] = Addr((c.g[A0][0] as u32).wrapping_add(off)).lw(c);
        }
        match target {
            Target::Direct(f) => f.call(c, ret)?,
            Target::Table(addr) => call_ptr(c, addr, ret)?,
        }
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// The function's stack frame. Offsets are relative to the current `sp`
/// register, read each time as the compiled code does.
#[derive(Clone, Copy)]
pub struct Frame {
    pub size: u32,
}

impl Frame {
    /// `addiu sp, sp, -size`.
    #[inline]
    pub fn open(c: &mut Cpu, size: u32) -> Frame {
        c.g[SP][0] = sx(sp(c).wrapping_sub(size));
        Frame { size }
    }
    /// The address `off(sp)`.
    #[inline]
    pub fn at(self, c: &Cpu, off: u32) -> u32 {
        sp(c).wrapping_add(off)
    }
    /// `sd ra, off(sp)`.
    #[inline]
    pub fn save_ra(self, c: &mut Cpu, off: u32) {
        let a = self.at(c, off);
        c.sd(a, c.g[RA][0]);
    }
    /// `sq reg, off(sp)` (callee-saved GPR, all 128 bits).
    #[inline]
    pub fn save(self, c: &mut Cpu, reg: usize, off: u32) {
        let a = self.at(c, off);
        c.sq(reg, a);
    }
    /// `lq reg, off(sp)`.
    #[inline]
    pub fn restore(self, c: &mut Cpu, reg: usize, off: u32) {
        let a = self.at(c, off);
        c.lq(reg, a);
    }
    /// `swc1 f, off(sp)` (FPU callee-saved registers, f20..f31).
    #[inline]
    pub fn save_fpr(self, c: &mut Cpu, f: usize, off: u32) {
        let a = self.at(c, off);
        c.swc1(f, a);
    }
    /// `lwc1 f, off(sp)`.
    #[inline]
    pub fn restore_fpr(self, c: &mut Cpu, f: usize, off: u32) {
        let a = self.at(c, off);
        c.lwc1(f, a);
    }
    /// `ld ra, off(sp)`.
    #[inline]
    pub fn restore_ra(self, c: &mut Cpu, off: u32) {
        let a = self.at(c, off);
        c.g[RA][0] = c.ld(a);
    }
    /// `addiu sp, sp, size; jr ra`.
    #[inline]
    pub fn close(self, c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx(sp(c).wrapping_add(self.size));
        c.pc = ra;
    }
}

/// The current stack pointer.
#[inline(always)]
pub fn sp(c: &Cpu) -> u32 {
    c.g[SP][0] as u32
}

/// A gcc 2.9x vtable entry: `{ short delta; short; void (*fn)(); }`. The
/// method is called with `this + delta`.
#[derive(Clone, Copy)]
pub struct VSlot {
    /// `lh vt+off` (sign-extended).
    pub delta: u64,
    /// `lw vt+off+4` (sign-extended).
    pub func: u64,
}

impl VSlot {
    /// Read slot `off` of the vtable at `vt` (`lh`, then `lw`).
    #[inline]
    pub fn read(c: &mut Cpu, vt: u64, off: u32) -> VSlot {
        let base = (vt as u32).wrapping_add(off);
        let delta = Addr(base).lh(c);
        let func = Addr(base.wrapping_add(4)).lw(c);
        VSlot { delta, func }
    }
    /// The adjusted `this` (`addu this, delta`).
    #[inline]
    pub fn this(self, obj: u64) -> u64 {
        crate::abi::addu(obj, self.delta)
    }
}

/// The return address the guest sees for calls made by typed job code (`gcall`).
pub const JOB_RA: u32 = 0x0010_0004;

/// Call `f` with up to eight word arguments in a0..a3, then t0..t3; its `v0`.
/// Unspecified a0..a3 are zeroed. Unspecified t0..t3 retain explicitly prepared ABI arguments.
pub fn gcall(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> Result<u32, Unwound> {
    let a = a.as_ref();
    assert!(
        a.len() <= 8,
        "gcall accepts at most eight register arguments"
    );
    for i in 0..4 {
        c.g[A0 + i][0] = sx(a.get(i).copied().unwrap_or(0));
    }
    for (i, v) in a.iter().copied().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = sx(v);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// Call a virtual method of the object `obj` whose vtable pointer is at `obj + vtoff`:
/// slot `slot` is `{ short delta; short; fn }`, called with `this = obj + delta`.
pub fn gvcall(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, a: &[u32]) -> Result<u32, Unwound> {
    let vt = c.lw(obj.wrapping_add(vtoff)) as u32;
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = c.lw(at.wrapping_add(4)) as u32;
    let mut args = vec![obj.wrapping_add(delta)];
    args.extend_from_slice(a);
    gcall(c, f, args)
}

/// [`gvcall`] for an object whose vtable word the caller read typed (`vtable`): slot `slot` of
/// the vtable (rodata, read raw) is `{ short delta; short; fn }`, called with `this = obj +
/// delta` and the arguments `a`.
pub fn typed_vcall(
    c: &mut Cpu,
    obj: u32,
    vtable: u32,
    slot: u32,
    a: &[u32],
) -> Result<u32, Unwound> {
    let at = vtable.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = c.lw(at.wrapping_add(4)) as u32;
    let mut args = vec![obj.wrapping_add(delta)];
    args.extend_from_slice(a);
    gcall(c, f, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: u32 = 0x4000;
    const LOG: u32 = 0x8000;

    fn record_args(c: &mut Cpu, target: u32) {
        assert_eq!(target, TARGET);
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(LOG + 8 * i as u32, c.g[r][0]);
        }
        c.g[V0][0] = 17;
        c.pc = c.g[RA][0] as u32;
    }

    fn machine() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.hooks.miss = record_args;
        c
    }

    #[test]
    fn gcall_passes_all_eight_register_arguments() {
        let mut c = machine();
        let args = [1, 2, 3, 4, 0x8000_0005, 6, 7, 0xffff_ffff];
        assert_eq!(gcall(&mut c, TARGET, args).unwrap(), 17);
        for (i, v) in args.into_iter().enumerate() {
            assert_eq!(c.bus.read64(LOG + 8 * i as u32), sx(v));
        }
    }

    #[test]
    fn gcall_preserves_manually_prepared_extended_arguments() {
        let mut c = machine();
        for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.g[r][0] = 0x1234_5678_0000_0000 + i as u64;
        }
        gcall(&mut c, TARGET, [9]).unwrap();
        for i in 1..4 {
            assert_eq!(c.bus.read64(LOG + 8 * i), 0);
        }
        for i in 0..4 {
            assert_eq!(
                c.bus.read64(LOG + 8 * (i + 4)),
                0x1234_5678_0000_0000 + i as u64
            );
        }
    }

    #[test]
    fn gvcall_passes_extended_arguments_after_adjusting_this() {
        let mut c = machine();
        let (obj, vt) = (0x9000, 0xa000);
        c.sw(obj + 4, vt as u64);
        c.sh(vt + 16, (-8i16) as u64);
        c.sw(vt + 20, TARGET as u64);
        gvcall(&mut c, obj, 4, 2, &[1, 2, 3, 4, 5, 6, 7]).unwrap();
        assert_eq!(c.bus.read64(LOG), sx(obj - 8));
        for i in 1..8 {
            assert_eq!(c.bus.read64(LOG + 8 * i), i as u64);
        }
    }

    #[test]
    fn typed_vcall_reads_the_slot_of_the_given_vtable() {
        let mut c = machine();
        let (obj, vt) = (0x9000, 0xa000);
        // The object's own vtable word is not read: the caller passes the table.
        c.sw(obj + 0x44, 0xdead_0000);
        c.sh(vt + 16, (-8i16) as u64);
        c.sw(vt + 20, TARGET as u64);
        assert_eq!(
            typed_vcall(&mut c, obj, vt, 2, &[1, 2, 3, 4, 5, 6, 7]).unwrap(),
            17
        );
        assert_eq!(c.bus.read64(LOG), sx(obj - 8));
        for i in 1..8 {
            assert_eq!(c.bus.read64(LOG + 8 * i), i as u64);
        }
    }

    #[test]
    fn gcall_propagates_extended_callee_unwind() {
        let mut c = machine();
        c.hooks.miss = |c, target| {
            record_args(c, target);
            c.pc = 0xdead_0000;
        };
        assert!(gcall(&mut c, TARGET, [1, 2, 3, 4, 5]).is_err());
        assert_eq!(c.bus.read64(LOG + 32), 5);
        assert_eq!(c.pc, 0xdead_0000);
    }

    #[test]
    #[should_panic(expected = "gcall accepts at most eight register arguments")]
    fn gcall_rejects_arguments_without_a_register() {
        gcall(&mut machine(), TARGET, [0; 9]).unwrap();
    }
}

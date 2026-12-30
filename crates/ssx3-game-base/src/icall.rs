//! Calls through a guest function pointer, with typed arguments and results (the erased call ABI
//! of `docs/plans/delete-oracle.md`, stage 5).
//!
//! The game keeps its function pointers (virtual methods, callbacks, handler tables) in guest RAM
//! until #403, so such a call names its callee by guest address. A caller describes the call as
//! [`Args`] and gets [`Ret`] back; it writes and reads no registers itself. An unwind is the
//! `Err` of the result.
//!
//! Every port is still a register adapter (stage 6 gives each one a typed entry), so [`icall`]
//! reaches it through one shim: it writes the lanes the [`Args`] set, runs the function at the
//! address as `jalr` does (its slot, recorded as every call is) and reads [`Ret`]. The shim
//! writes exactly what the register-level call sites wrote, so recorded calls and outcomes do
//! not change.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};

use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;

/// The integer argument registers, lane by lane: a0..a3, then t0..t3.
const INT_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

/// The arguments of a call: the integer lanes (a0..a3, t0..t3, whole 64-bit values), the float
/// lanes (f12..f19, as bits), which of them the call sets (a lane it leaves alone keeps what the
/// caller's registers held, as the register-level call sites left them, except that `gcall`'s
/// calls zero a0..a3), and the return address the callee sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Args {
    ints: [u64; 8],
    floats: [u32; 8],
    set_ints: u8,
    set_floats: u8,
    /// a0..a3 that the call does not set are 0 (`gcall`).
    zero_a: bool,
    ret: u32,
}

impl Default for Args {
    fn default() -> Self {
        Args {
            ints: [0; 8],
            floats: [0; 8],
            set_ints: 0,
            set_floats: 0,
            zero_a: false,
            ret: JOB_RA,
        }
    }
}

impl Args {
    /// No lane set; the callee returns to [`JOB_RA`].
    pub fn new() -> Args {
        Args::default()
    }

    /// `gcall`'s arguments: up to eight words, sign-extended, a0..a3 always set (0 past the
    /// words given), t0..t3 only as far as words are given.
    pub fn words(words: &[u32]) -> Args {
        assert!(words.len() <= 8, "at most eight register arguments");
        let a = Args {
            zero_a: true,
            ..Args::new()
        };
        words
            .iter()
            .enumerate()
            .fold(a, |a, (lane, &w)| a.int(lane, sx(w)))
    }

    /// Whole 64-bit values in the lanes from a0 on, as many as given; the others are not set.
    pub fn whole(values: &[u64]) -> Args {
        assert!(values.len() <= 8, "at most eight register arguments");
        values
            .iter()
            .enumerate()
            .fold(Args::new(), |a, (lane, &v)| a.int(lane, v))
    }

    /// Whole 64-bit values in the lanes from a0 on, and the lanes below `zeroed` they do not
    /// reach set to 0 (`zeroed` 4: a0..a3 always set, as `gcall` sets them).
    pub fn whole_zeroed(values: &[u64], zeroed: usize) -> Args {
        assert!(values.len() <= 8, "at most eight register arguments");
        (0..values.len().max(zeroed)).fold(Args::new(), |a, lane| {
            a.int(lane, values.get(lane).copied().unwrap_or(0))
        })
    }

    /// Integer lane `lane` (0..4: a0..a3, 4..8: t0..t3) set to `value`.
    pub fn int(mut self, lane: usize, value: u64) -> Args {
        self.ints[lane] = value;
        self.set_ints |= 1 << lane;
        self
    }

    /// Float lane `lane` (0..8: f12 + `lane`) set to the bits `bits`.
    pub fn float(mut self, lane: usize, bits: u32) -> Args {
        self.floats[lane] = bits;
        self.set_floats |= 1 << lane;
        self
    }

    /// The return address the callee sees, in place of [`JOB_RA`].
    pub fn returning_to(mut self, ret: u32) -> Args {
        self.ret = ret;
        self
    }

    /// Integer lane `lane`, if the call sets it.
    pub fn int_lane(&self, lane: usize) -> Option<u64> {
        if self.set_ints & (1 << lane) != 0 {
            Some(self.ints[lane])
        } else {
            (self.zero_a && lane < 4).then_some(0)
        }
    }

    /// Float lane `lane`, if the call sets it.
    pub fn float_lane(&self, lane: usize) -> Option<u32> {
        (self.set_floats & (1 << lane) != 0).then_some(self.floats[lane])
    }
}

/// What a call returns: `v0` and `v1` whole, `f0` as bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ret {
    pub v0: u64,
    pub v1: u64,
    pub f0: u32,
}

impl Ret {
    /// The low word of `v0`.
    pub fn word(&self) -> u32 {
        self.v0 as u32
    }

    /// `f0` as a float.
    pub fn float(&self) -> f32 {
        f32::from_bits(self.f0)
    }
}

/// What a port's entry leaves in the result registers: `v0` and `f0` when it sets them (a function
/// without a result leaves them as its callees left them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Out {
    v0: Option<u64>,
    f0: Option<u32>,
}

impl Out {
    /// No result.
    pub const VOID: Out = Out { v0: None, f0: None };

    /// A word in `v0`, sign-extended as `set_ret` writes it.
    pub fn word(v: u32) -> Out {
        Out::raw(sx(v))
    }

    /// `v0` whole.
    pub fn raw(v: u64) -> Out {
        Out {
            v0: Some(v),
            f0: None,
        }
    }

    /// A float in `f0`.
    pub fn fpu(v: FpuF32) -> Out {
        Out {
            v0: None,
            f0: Some(v.0),
        }
    }

    /// The registers it sets: `v0` and `f0`.
    pub fn v0(&self) -> Option<u64> {
        self.v0
    }

    pub fn f0(&self) -> Option<u32> {
        self.f0
    }
}

/// What a port's entry ends with: its result, or the unwind a callee started.
pub type Done = Result<Out, Unwound>;

/// A port's typed entry: its arguments as lanes, its result as a value.
pub type Entry = fn(&mut Cpu, &Args) -> Done;

impl Args {
    /// Every lane as the registers hold it (a0..a3, t0..t3 whole; f12..f19).
    pub fn from_registers(c: &Cpu) -> Args {
        Args {
            ints: INT_REGS.map(|r| c.g[r][0]),
            floats: std::array::from_fn(|lane| c.f[12 + lane]),
            set_ints: 0xff,
            set_floats: 0xff,
            ..Args::new()
        }
    }

    /// Integer lane `lane` as a word (`arg`).
    #[inline]
    pub fn w(&self, lane: usize) -> u32 {
        self.ints[lane] as u32
    }

    /// Integer lane `lane` whole (`arg64`).
    #[inline]
    pub fn d(&self, lane: usize) -> u64 {
        self.ints[lane]
    }

    /// Float lane `lane`, f12 first (`farg`).
    #[inline]
    pub fn f(&self, lane: usize) -> FpuF32 {
        FpuF32(self.floats[lane])
    }
}

/// The register adapter of a port with a typed entry: the lanes from the registers, the entry
/// run, its result written and the caller's `ra` returned to (nothing on an unwind: the callee
/// that unwound set `pc`).
#[inline]
pub fn adapt(c: &mut Cpu, entry: Entry) {
    let ra = c.g[RA][0];
    let args = Args::from_registers(c);
    if let Ok(out) = entry(c, &args) {
        if let Some(v) = out.v0 {
            c.g[V0][0] = v;
        }
        if let Some(bits) = out.f0 {
            c.f[0] = bits;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Call the function at the guest address `target` with `args`.
pub fn icall(c: &mut Cpu, target: u32, args: &Args) -> Result<Ret, Unwound> {
    registers(c, target, args)
}

/// Call a virtual method of the object `obj` whose vtable pointer is at `obj + vtoff`: slot `slot`
/// of the vtable is `{ short delta; short; fn }`, called with `this = obj + delta` in a0 and
/// `args` from a1 on (their lane 0 is a1).
pub fn ivcall(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, args: &Args) -> Result<Ret, Unwound> {
    let vtable = c.lw(obj.wrapping_add(vtoff)) as u32;
    method(c, obj, vtable, slot, args)
}

/// [`ivcall`] for an object whose vtable word the caller read itself (`vtable`).
pub fn method(c: &mut Cpu, obj: u32, vtable: u32, slot: u32, args: &Args) -> Result<Ret, Unwound> {
    let at = vtable.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = c.lw(at.wrapping_add(4)) as u32;
    icall(c, f, &args.with_this(obj.wrapping_add(delta)))
}

impl Args {
    /// These arguments moved up a lane, with `this` in a0 (as `gvcall` hands them to `gcall`).
    fn with_this(&self, this: u32) -> Args {
        assert!(
            self.set_ints & 0x80 == 0,
            "at most eight register arguments"
        );
        Args {
            ints: [0; 8],
            set_ints: 0,
            ..*self
        }
        .int(0, sx(this))
        .lanes_from(self, 1)
    }

    /// The integer lanes `from` sets, each moved up `by` lanes.
    fn lanes_from(self, from: &Args, by: usize) -> Args {
        (0..8 - by)
            .filter(|&lane| from.set_ints & (1 << lane) != 0)
            .fold(self, |a, lane| a.int(lane + by, from.ints[lane]))
    }
}

/// The register shim: the lanes `args` sets written, the function at `target` run as `jalr`
/// runs it, `Ret` read back.
fn registers(c: &mut Cpu, target: u32, args: &Args) -> Result<Ret, Unwound> {
    for (lane, &r) in INT_REGS.iter().enumerate() {
        if let Some(v) = args.int_lane(lane) {
            c.g[r][0] = v;
        }
    }
    for lane in 0..8 {
        if let Some(bits) = args.float_lane(lane) {
            c.f[12 + lane] = bits;
        }
    }
    call_ptr(c, target, args.ret)?;
    Ok(Ret {
        v0: c.g[V0][0],
        v1: c.g[V1][0],
        f0: c.f[0],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: u32 = 0x4000;
    const LOG: u32 = 0x8000;

    /// Logs every argument register and `ra`, answers v0 = 17, v1 = 18, f0 = 1.5.
    fn record_args(c: &mut Cpu, target: u32) {
        assert_eq!(target, TARGET);
        for (i, r) in INT_REGS.into_iter().chain([RA]).enumerate() {
            c.bus.write64(LOG + 8 * i as u32, c.g[r][0]);
        }
        for i in 0..4 {
            c.bus.write32(LOG + 0x80 + 4 * i, c.f[12 + i as usize]);
        }
        c.g[V0][0] = 17;
        c.g[V1][0] = 18;
        c.f[0] = 1.5f32.to_bits();
        c.pc = c.g[RA][0] as u32;
    }

    fn machine() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.hooks.miss = record_args;
        for (i, r) in INT_REGS.into_iter().enumerate() {
            c.g[r][0] = 0xdead_0000 + i as u64;
        }
        c
    }

    fn logged(c: &mut Cpu) -> Vec<u64> {
        (0..9).map(|i| c.bus.read64(LOG + 8 * i)).collect()
    }

    #[test]
    fn words_set_what_gcall_sets() {
        let mut c = machine();
        let r = icall(&mut c, TARGET, &Args::words(&[1, 0x8000_0002])).unwrap();
        let mut g = machine();
        let v = crate::call::gcall(&mut g, TARGET, [1, 0x8000_0002]).unwrap();
        assert_eq!(logged(&mut c), logged(&mut g));
        assert_eq!((r.word(), r.v1, r.float()), (v, 18, 1.5));
        assert_eq!(logged(&mut c)[4], 0xdead_0004, "t0 is left alone");
    }

    #[test]
    fn whole_sets_only_the_lanes_given() {
        let mut c = machine();
        icall(&mut c, TARGET, &Args::whole(&[u64::MAX, 2, 3, 4, 5])).unwrap();
        let log = logged(&mut c);
        assert_eq!(&log[..5], &[u64::MAX, 2, 3, 4, 5]);
        assert_eq!(&log[5..8], &[0xdead_0005, 0xdead_0006, 0xdead_0007]);
        assert_eq!(log[8], sx(JOB_RA));
    }

    #[test]
    fn whole_zeroed_fills_the_first_lanes() {
        let mut c = machine();
        icall(&mut c, TARGET, &Args::whole_zeroed(&[9], 4)).unwrap();
        let log = logged(&mut c);
        assert_eq!(&log[..5], &[9, 0, 0, 0, 0xdead_0004]);
        let mut c = machine();
        icall(&mut c, TARGET, &Args::whole_zeroed(&[1, 2, 3, 4, 5], 4)).unwrap();
        assert_eq!(&logged(&mut c)[..6], &[1, 2, 3, 4, 5, 0xdead_0005]);
    }

    #[test]
    fn floats_and_the_return_address() {
        let mut c = machine();
        let back = 0x0012_3450;
        c.hooks.miss = |c, t| {
            record_args(c, t);
            c.pc = 0x0012_3450;
        };
        let a = Args::new().float(1, 2.5f32.to_bits()).returning_to(back);
        icall(&mut c, TARGET, &a).unwrap();
        assert_eq!(c.bus.read32(LOG + 0x84), 2.5f32.to_bits());
        assert_eq!(logged(&mut c)[8] as u32, back);
    }

    #[test]
    fn a_callee_that_does_not_come_back_unwinds() {
        let mut c = machine();
        c.hooks.miss = |c, t| {
            record_args(c, t);
            c.pc = 0x1234;
        };
        assert!(icall(&mut c, TARGET, &Args::words(&[1])).is_err());
    }

    #[test]
    fn a_method_gets_this_in_a0_as_gvcall_gives_it() {
        const OBJ: u32 = 0x9000;
        const VT: u32 = 0xa000;
        let setup = |c: &mut Cpu| {
            c.bus.write32(OBJ + 4, VT);
            c.bus.write16(VT + 2 * 8, 0x10);
            c.bus.write32(VT + 2 * 8 + 4, TARGET);
        };
        let mut c = machine();
        setup(&mut c);
        let r = ivcall(&mut c, OBJ, 4, 2, &Args::words(&[7])).unwrap();
        let mut g = machine();
        setup(&mut g);
        let v = crate::call::gvcall(&mut g, OBJ, 4, 2, &[7]).unwrap();
        assert_eq!(logged(&mut c), logged(&mut g));
        assert_eq!(logged(&mut c)[0], u64::from(OBJ + 0x10));
        assert_eq!(r.word(), v);
    }

    /// Doubles lane 1 into `v0` and passes float lane 2 on in `f0`; unwinds when lane 0 is 0.
    fn entry(c: &mut Cpu, a: &Args) -> Done {
        if a.w(0) == 0 {
            c.pc = 0x1234;
            return Err(Unwound);
        }
        assert_eq!(a.d(3), 0xdead_0003);
        Ok(Out {
            v0: Some(u64::from(a.w(1)) * 2),
            f0: Some(a.f(2).0),
        })
    }

    #[test]
    fn adapt_runs_the_entry_on_the_registers() {
        let mut c = machine();
        c.g[A0][0] = 1;
        c.g[A1][0] = 21;
        c.f[14] = 2.5f32.to_bits();
        c.g[RA][0] = 0x5000;
        adapt(&mut c, entry);
        assert_eq!((c.g[V0][0], c.f[0], c.pc), (42, 2.5f32.to_bits(), 0x5000));
    }

    #[test]
    fn adapt_leaves_an_unwind_where_the_callee_set_it() {
        let mut c = machine();
        c.g[A0][0] = 0;
        c.g[V0][0] = 7;
        c.g[RA][0] = 0x5000;
        adapt(&mut c, entry);
        assert_eq!((c.g[V0][0], c.pc), (7, 0x1234));
    }

    #[test]
    fn a_word_result_is_sign_extended() {
        assert_eq!(Out::word(0x8000_0000).v0(), Some(0xffff_ffff_8000_0000));
        assert_eq!(Out::VOID.v0(), None);
    }
}

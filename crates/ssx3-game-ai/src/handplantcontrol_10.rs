//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-10`): `RiderTuning_StaticInit` (the `__sti__all_in_one_ai_cpp`
//! static initialiser of the rider tuning tables) and `RiderIface_dtor`.
//!
//! `StaticInit` is a run of constant stores. The old body builds every address with `lui` +
//! `addiu` (table rows at `0x4a5e60..0x4a62f0`) or off `gp` (the byte-key table at `gp + 0x1b18`
//! and the floats at `gp + 0x1b94..0x1bbc`), and every value is a `.lit4` constant loaded from
//! `gp - off`, a float built with `mtc1` from an immediate, or zero. The two tables below are
//! that run in the old order: [`PRE`] is what is stored before `InitTerminalVelocityTable`, [`POST`]
//! what is stored after it. Each entry is `(destination, source)`; a `.lit4` source is read when it
//! is stored (nothing in the function writes the literal pool).
//!
//! The key table's byte stores (`sb`) are all overwritten by the packed words stored later, and
//! the reads back (`lbu`) see the bytes just written, so they are folded into the final words
//! (`0xffffffff`, `0x00000000`, `0x001`..`0xd0d` style words, see the table).
//!
//! `InitTerminalVelocityTable` (0x11b2c0) is called with `a0..a3` as the old body left them (the
//! last values of its scratch registers, `0xa0a`, `0x909`, `0xd`, `0x707`; the function takes no
//! arguments) and with `f12`/`f13` holding the two floats it loaded last (`gp - 0x6f60` and
//! `gp - 0x6f5c`).
//!
//! Not reproduced on purpose: cycle charges, the stack frame and the saves of the callee-saved
//! registers, the scratch register leftovers (including `v0`). The arguments are compared as
//! 32-bit values (the old body compared all 64 bits of `a0`/`a1`). Kernel services: none.

/// `InitTerminalVelocityTable()` (0x11b2c0).
const INIT_TERMINAL_VELOCITY_TABLE: u32 = 0x0011_b2c0;
/// `operator delete(ptr)` (0x317e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;
use crate::call::Unwound;
use crate::call::gcall;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// The destructor's vtable word: `0x460000 - 0x6338`.
const IFACE_VTABLE: u32 = 0x0045_9cc8;

/// Where a tuning store goes: an absolute address, or an offset from `gp`.
#[derive(Clone, Copy)]
enum Dst {
    A(u32),
    G(u32),
}

/// What it stores: an immediate word (a float's bits or zero), or the `.lit4` word at `gp - off`.
#[derive(Clone, Copy)]
enum Src {
    I(u32),
    L(u32),
}

use Dst::{A, G};
use Src::{I, L};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// The last `.lit4` words the call to `InitTerminalVelocityTable` sees in `f12` and `f13`.
const CALL_F12: u32 = 0x6f60;
const CALL_F13: u32 = 0x6f5c;

/// Make the stores of `table` in order.
fn store_all(c: &mut Cpu, gp: u32, table: &[(Dst, Src)]) {
    for &(d, s) in table {
        let addr = match d {
            A(a) => a,
            G(o) => gp.wrapping_add(o),
        };
        let v = match s {
            I(v) => v,
            L(o) => c.lw(gp.wrapping_sub(o)) as u32,
        };
        c.sw(addr, v as u64);
    }
}

/// `void RiderTuning_StaticInit(int init, int priority)` (0x13fb20): runs only for
/// `priority == 0xffff` and a nonzero `init`.
pub fn rider_tuning_static_init(c: &mut Cpu, init: u32, priority: u32) -> R<()> {
    if priority != 0xffff || init == 0 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    store_all(c, gp, PRE);
    let f12 = c.lw(gp.wrapping_sub(CALL_F12)) as u32;
    let f13 = c.lw(gp.wrapping_sub(CALL_F13)) as u32;
    c.f[12] = f12;
    c.f[13] = f13;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, INIT_TERMINAL_VELOCITY_TABLE, [0xa0a, 0x909, 0xd, 0x707])?;
    store_all(c, gp, POST);
    Ok(())
}

/// `void RiderIface_dtor(RiderIface *self, int flags)` (0x140680): stores the interface's vtable
/// word and deletes `self` for `flags & 1`.
pub fn rider_iface_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    c.sw(this, IFACE_VTABLE as u64);
    if flags & 1 != 0 {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, OPERATOR_DELETE, [this, 1])?;
    }
    Ok(())
}

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_tuning_static_init(c: &mut Cpu) {
    adapt(c, e_rider_tuning_static_init)
}

fn e_rider_tuning_static_init(c: &mut Cpu, a: &Args) -> Done {
    rider_tuning_static_init(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_iface_dtor(c: &mut Cpu) {
    adapt(c, e_rider_iface_dtor)
}

fn e_rider_iface_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_iface_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderTuning_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_tuning_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013fb20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_tuning_static_init)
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
        let r = rider_tuning_static_init(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_fb20,
        a_rider_tuning_static_init,
        "RiderTuning_StaticInit",
    ),
    (0x0014_0680, a_rider_iface_dtor, "RiderIface_dtor"),
];

// The stores of `RiderTuning_StaticInit` in the old order (generated from the old body).
const PRE: &[(Dst, Src)] = &[
    (A(0x4a5e70), L(0x6f90)),
    (A(0x4a5e80), L(0x6f8c)),
    (A(0x4a5e90), L(0x6f88)),
    (A(0x4a5e9c), L(0x6f84)),
    (A(0x4a5ea0), L(0x6f80)),
    (A(0x4a5eb0), L(0x6f7c)),
    (A(0x4a5ec0), L(0x6f78)),
    (A(0x4a5ecc), L(0x6f74)),
    (A(0x4a5ed0), L(0x6f70)),
    (A(0x4a5ee0), L(0x6f6c)),
    (A(0x4a5e60), I(0x3f800000)),
    (A(0x4a5e6c), I(0x3f000000)),
    (A(0x4a5e8c), I(0x0)),
    (A(0x4a5e94), L(0x6f68)),
    (A(0x4a5e98), L(0x6f64)),
    (A(0x4a5ea4), L(0x6f60)),
    (A(0x4a5ea8), L(0x6f5c)),
    (A(0x4a5eac), I(0x0)),
    (A(0x4a5ebc), I(0x0)),
    (A(0x4a5ec4), L(0x6f58)),
    (A(0x4a5ec8), L(0x6f54)),
    (A(0x4a5ed4), L(0x6f50)),
    (A(0x4a5edc), I(0x3f800000)),
    (A(0x4a5e64), I(0x3f800000)),
    (A(0x4a5e68), I(0x3f800000)),
    (A(0x4a5e74), I(0x3f800000)),
    (A(0x4a5e78), I(0x3f800000)),
    (A(0x4a5e7c), I(0x0)),
    (A(0x4a5e84), I(0x3f800000)),
    (A(0x4a5e88), I(0x3f800000)),
    (A(0x4a5eb4), I(0x3f800000)),
    (A(0x4a5eb8), I(0x3f800000)),
    (A(0x4a5ed8), I(0x3f800000)),
    (A(0x4a5ee4), L(0x6f4c)),
    (A(0x4a5ef0), L(0x6f48)),
    (A(0x4a5efc), L(0x6f44)),
    (A(0x4a5f2c), L(0x6f40)),
    (A(0x4a5ee8), L(0x6f3c)),
    (A(0x4a5eec), I(0x0)),
    (A(0x4a5ef4), L(0x6f38)),
    (A(0x4a5ef8), L(0x6f34)),
    (A(0x4a5f00), I(0x3f800000)),
    (A(0x4a5f0c), I(0x3f800000)),
    (A(0x4a5f10), I(0x3f800000)),
    (A(0x4a5f1c), I(0x0)),
    (A(0x4a5f20), I(0x3f800000)),
    (A(0x4a5f28), L(0x6f30)),
    (A(0x4a5f30), I(0x3f800000)),
    (A(0x4a5f3c), I(0x3f800000)),
    (A(0x4a5f40), I(0x3f800000)),
    (A(0x4a5f4c), I(0x3f800000)),
    (A(0x4a5f50), I(0x3f800000)),
    (A(0x4a5f5c), I(0x0)),
    (A(0x4a5f60), I(0x3f800000)),
    (A(0x4a5f04), I(0x3f800000)),
    (A(0x4a5f08), I(0x3f800000)),
    (A(0x4a5f14), I(0x0)),
    (A(0x4a5f18), I(0x0)),
    (A(0x4a5f24), L(0x6f40)),
    (A(0x4a5f34), I(0x3f800000)),
    (A(0x4a5f38), I(0x3f800000)),
    (A(0x4a5f44), I(0x3f800000)),
    (A(0x4a5f48), I(0x3f800000)),
    (A(0x4a5f54), I(0x0)),
    (A(0x4a5f58), I(0x0)),
    (A(0x4a5f64), I(0x0)),
    (A(0x4a5f68), I(0x0)),
    (A(0x4a5f6c), I(0x0)),
    (A(0x4a5fac), I(0x3f000000)),
    (A(0x4a5fbc), L(0x6f2c)),
    (A(0x4a5fd0), L(0x6f28)),
    (A(0x4a5f70), I(0x3f800000)),
    (A(0x4a5f7c), I(0x3f800000)),
    (A(0x4a5f80), I(0x3f800000)),
    (A(0x4a5f8c), I(0x3f000000)),
    (A(0x4a5f90), I(0x3f800000)),
    (A(0x4a5f9c), I(0x3f000000)),
    (A(0x4a5fa0), I(0x3f800000)),
    (A(0x4a5fb0), I(0x3f800000)),
    (A(0x4a5fb4), L(0x6f24)),
    (A(0x4a5fb8), L(0x6f20)),
    (A(0x4a5fc0), I(0x3f800000)),
    (A(0x4a5fc8), L(0x6f1c)),
    (A(0x4a5fcc), I(0x0)),
    (A(0x4a5fd4), L(0x6f18)),
    (A(0x4a5fd8), L(0x6f14)),
    (A(0x4a5fdc), I(0x0)),
    (A(0x4a5fe0), I(0x3f800000)),
    (A(0x4a5fec), I(0x3f800000)),
    (A(0x4a5ff0), I(0x3f800000)),
    (A(0x4a5f74), I(0x3f800000)),
    (A(0x4a5f78), I(0x3f800000)),
    (A(0x4a5f84), I(0x3f000000)),
    (A(0x4a5f88), I(0x3f800000)),
    (A(0x4a5f94), I(0x3f000000)),
    (A(0x4a5f98), I(0x3f800000)),
    (A(0x4a5fa4), I(0x3f000000)),
    (A(0x4a5fa8), I(0x3f800000)),
    (A(0x4a5fc4), I(0x3f800000)),
    (A(0x4a5fe4), I(0x3f800000)),
    (A(0x4a5fe8), I(0x3f800000)),
    (A(0x4a5ff4), I(0x3f800000)),
    (A(0x4a601c), L(0x6f10)),
    (A(0x4a603c), L(0x6f0c)),
    (A(0x4a5ff8), L(0x6efc)),
    (A(0x4a5ffc), I(0x0)),
    (A(0x4a6000), I(0x3f800000)),
    (A(0x4a6008), L(0x6ef4)),
    (A(0x4a6004), L(0x6ef8)),
    (A(0x4a600c), I(0x0)),
    (A(0x4a6010), I(0x3f800000)),
    (A(0x4a6014), L(0x6ef0)),
    (A(0x4a6018), L(0x6eec)),
    (A(0x4a6020), I(0x3f800000)),
    (A(0x4a6028), L(0x6ee8)),
    (A(0x4a602c), I(0x3f800000)),
    (A(0x4a6030), I(0x3f800000)),
    (A(0x4a6034), L(0x6f08)),
    (A(0x4a6040), I(0x3f800000)),
    (A(0x4a604c), I(0x3f800000)),
    (A(0x4a6050), I(0x3f800000)),
    (A(0x4a605c), I(0x3f800000)),
    (A(0x4a6060), I(0x3f800000)),
    (A(0x4a6064), L(0x6f00)),
    (A(0x4a6068), L(0x6f04)),
    (A(0x4a606c), I(0x0)),
    (A(0x4a6070), I(0x3f800000)),
    (A(0x4a6024), L(0x6ee4)),
    (A(0x4a6038), I(0x3f800000)),
    (A(0x4a6044), I(0x3f800000)),
    (A(0x4a6048), I(0x3f800000)),
    (A(0x4a6054), I(0x3f800000)),
    (A(0x4a6058), I(0x3f800000)),
    (A(0x4a6074), I(0x3f800000)),
    (A(0x4a6078), I(0x3f800000)),
    (A(0x4a607c), I(0x3f800000)),
    (A(0x4a60b0), L(0x6ee0)),
    (A(0x4a60cc), L(0x6edc)),
    (A(0x4a60dc), L(0x6ed8)),
    (A(0x4a60fc), L(0x6ed4)),
    (A(0x4a6080), I(0x3f800000)),
    (A(0x4a6084), L(0x6ed0)),
    (A(0x4a608c), I(0x0)),
    (A(0x4a6090), I(0x3f800000)),
    (A(0x4a609c), I(0x3f800000)),
    (A(0x4a60a0), I(0x3f800000)),
    (A(0x4a60ac), I(0x0)),
    (A(0x4a60bc), I(0x0)),
    (A(0x4a60c0), I(0x3f800000)),
    (A(0x4a60c4), L(0x6ecc)),
    (A(0x4a60c8), L(0x6ec8)),
    (A(0x4a60d0), I(0x3f800000)),
    (A(0x4a60d4), L(0x6ec4)),
    (A(0x4a60e0), I(0x3f800000)),
    (A(0x4a60e8), L(0x6ec0)),
    (A(0x4a60ec), I(0x0)),
    (A(0x4a60f0), I(0x3f800000)),
    (A(0x4a60f4), L(0x6ebc)),
    (A(0x4a6100), I(0x3f800000)),
    (A(0x4a6088), I(0x3f800000)),
    (A(0x4a6094), I(0x3f800000)),
    (A(0x4a6098), I(0x3f800000)),
    (A(0x4a60a4), I(0x3f800000)),
    (A(0x4a60a8), I(0x0)),
    (A(0x4a60b4), I(0x0)),
    (A(0x4a60b8), I(0x0)),
    (A(0x4a60d8), I(0x3f800000)),
    (A(0x4a60e4), I(0x3f800000)),
    (A(0x4a60f8), I(0x3f800000)),
    (A(0x4a6104), I(0x3f800000)),
    (A(0x4a615c), L(0x6eb8)),
    (A(0x4a616c), L(0x6eb4)),
    (A(0x4a610c), I(0x3f800000)),
    (A(0x4a6110), I(0x3f800000)),
    (A(0x4a611c), L(0x6ee4)),
    (A(0x4a6120), I(0x3f800000)),
    (A(0x4a612c), I(0x0)),
    (A(0x4a6130), I(0x3f800000)),
    (A(0x4a613c), I(0x0)),
    (A(0x4a6140), I(0x3f800000)),
    (A(0x4a614c), I(0x0)),
    (A(0x4a6150), I(0x3f800000)),
    (A(0x4a6154), L(0x6eb0)),
    (A(0x4a6160), I(0x3f800000)),
    (A(0x4a6168), L(0x6eac)),
    (A(0x4a6170), I(0x3f800000)),
    (A(0x4a6178), L(0x6ea8)),
    (A(0x4a617c), I(0x0)),
    (A(0x4a6180), I(0x3f800000)),
    (A(0x4a6184), L(0x6ea4)),
    (A(0x4a6188), L(0x6ea0)),
    (A(0x4a6108), I(0x3f800000)),
    (A(0x4a6114), L(0x6ee4)),
    (A(0x4a6118), I(0x3f800000)),
    (A(0x4a6124), I(0x3f800000)),
    (A(0x4a6128), I(0x0)),
    (A(0x4a6134), I(0x3f800000)),
    (A(0x4a6138), I(0x0)),
    (A(0x4a6144), I(0x3f800000)),
    (A(0x4a6148), I(0x0)),
    (A(0x4a6158), I(0x3f800000)),
    (A(0x4a6164), I(0x3f800000)),
    (A(0x4a6174), I(0x3f800000)),
    (A(0x4a618c), I(0x0)),
    (A(0x4a61ac), L(0x6e9c)),
    (A(0x4a61bc), L(0x6e98)),
    (A(0x4a6190), I(0x3f800000)),
    (A(0x4a6194), L(0x6e94)),
    (A(0x4a6198), L(0x6e90)),
    (A(0x4a619c), I(0x0)),
    (A(0x4a61a0), I(0x3f800000)),
    (A(0x4a61a4), L(0x6e8c)),
    (A(0x4a61a8), L(0x6e88)),
    (A(0x4a61b0), I(0x3f800000)),
    (A(0x4a61b4), L(0x6e84)),
    (A(0x4a61b8), L(0x6e80)),
    (A(0x4a61c0), I(0x3f800000)),
    (A(0x4a61cc), I(0x0)),
    (A(0x4a61d0), I(0x3f800000)),
    (A(0x4a61dc), I(0x0)),
    (A(0x4a61e0), L(0x6e7c)),
    (A(0x4a61e8), L(0x6e7c)),
    (A(0x4a61ec), I(0x0)),
    (G(0x1b18), I(0xffffffff)),
    (G(0x1b28), I(0x0)),
    (A(0x4a61c4), I(0x0)),
    (A(0x4a61c8), I(0x3f800000)),
    (A(0x4a61d4), I(0x3f800000)),
    (A(0x4a61d8), I(0x0)),
    (A(0x4a61e4), L(0x6e7c)),
    (G(0x1b24), I(0x0)),
    (G(0x1b20), I(0x0)),
    (G(0x1b30), I(0x101)),
    (G(0x1b38), I(0x202)),
    (G(0x1b40), I(0x303)),
    (G(0x1b48), I(0x404)),
    (G(0x1b50), I(0x505)),
    (G(0x1b58), I(0x606)),
    (G(0x1b60), I(0x707)),
    (G(0x1b68), I(0x808)),
    (G(0x1b70), I(0x909)),
    (G(0x1b78), I(0xa0a)),
    (G(0x1b80), I(0xb0b)),
    (G(0x1b88), I(0xc0c)),
    (G(0x1b94), L(0x6e78)),
    (G(0x1b90), I(0xd0d)),
];
const POST: &[(Dst, Src)] = &[
    (A(0x4a622c), L(0x6e74)),
    (G(0x1b9c), L(0x6e70)),
    (A(0x4a61f0), I(0x0)),
    (A(0x4a620c), L(0x6e6c)),
    (A(0x4a6210), I(0x0)),
    (A(0x4a6218), L(0x6e68)),
    (A(0x4a6220), L(0x6e64)),
    (A(0x4a6224), L(0x6e60)),
    (G(0x1ba4), L(0x6e50)),
    (G(0x1bb0), L(0x6e4c)),
    (G(0x1bac), L(0x6e58)),
    (G(0x1bb8), L(0x6e54)),
    (G(0x1bbc), L(0x6e5c)),
    (A(0x4a6230), I(0x0)),
    (A(0x4a6238), I(0x41800000)),
    (A(0x4a6240), I(0x42a00000)),
    (A(0x4a624c), I(0x3f800000)),
    (A(0x4a61f8), L(0x6e68)),
    (A(0x4a61fc), L(0x6e68)),
    (A(0x4a6204), L(0x6e68)),
    (A(0x4a61f4), L(0x6e6c)),
    (A(0x4a6200), L(0x6e64)),
    (A(0x4a6208), I(0x3f800000)),
    (A(0x4a6214), L(0x6e74)),
    (A(0x4a621c), L(0x6e60)),
    (A(0x4a6228), I(0x3f800000)),
    (G(0x1ba0), L(0x6e5c)),
    (G(0x1ba8), L(0x6e58)),
    (G(0x1bb4), L(0x6e54)),
    (A(0x4a6234), L(0x6e6c)),
    (A(0x4a623c), L(0x6e6c)),
    (A(0x4a6244), I(0x3f800000)),
    (A(0x4a6248), I(0x42f00000)),
    (A(0x4a6250), I(0x0)),
    (A(0x4a626c), L(0x6e48)),
    (A(0x4a62cc), L(0x6e44)),
    (A(0x4a6270), I(0x0)),
    (A(0x4a628c), I(0x3f800000)),
    (A(0x4a6290), I(0x0)),
    (A(0x4a6294), L(0x6e6c)),
    (A(0x4a629c), L(0x6e40)),
    (A(0x4a62a4), L(0x6ee4)),
    (A(0x4a62ac), I(0x3f800000)),
    (A(0x4a62b0), I(0x0)),
    (A(0x4a62d0), I(0x0)),
    (A(0x4a6254), L(0x6e48)),
    (A(0x4a6258), I(0x41a00000)),
    (A(0x4a625c), L(0x6e48)),
    (A(0x4a6260), I(0x42480000)),
    (A(0x4a6264), L(0x6e48)),
    (A(0x4a6268), I(0x42f00000)),
    (A(0x4a6274), I(0x3f800000)),
    (A(0x4a6278), I(0x41a00000)),
    (A(0x4a627c), I(0x3f800000)),
    (A(0x4a6280), I(0x42480000)),
    (A(0x4a6284), I(0x3f800000)),
    (A(0x4a6288), I(0x42f00000)),
    (A(0x4a6298), I(0x41a00000)),
    (A(0x4a62a0), I(0x42480000)),
    (A(0x4a62a8), I(0x42f00000)),
    (A(0x4a62b4), L(0x6e44)),
    (A(0x4a62b8), I(0x41a00000)),
    (A(0x4a62bc), L(0x6e44)),
    (A(0x4a62c0), I(0x42480000)),
    (A(0x4a62c4), L(0x6e44)),
    (A(0x4a62c8), I(0x42f00000)),
    (A(0x4a62d4), L(0x6e3c)),
    (A(0x4a62d8), I(0x41a00000)),
    (A(0x4a62ec), L(0x6e3c)),
    (A(0x4a62f0), I(0x0)),
    (A(0x4a630c), I(0x3f800000)),
    (A(0x4a62f8), I(0x41a00000)),
    (A(0x4a6300), I(0x42480000)),
    (A(0x4a6308), I(0x42f00000)),
    (A(0x4a62dc), L(0x6e3c)),
    (A(0x4a62e0), I(0x42480000)),
    (A(0x4a62e4), L(0x6e3c)),
    (A(0x4a62e8), I(0x42f00000)),
    (A(0x4a62f4), I(0x3f800000)),
    (A(0x4a62fc), I(0x3f800000)),
    (A(0x4a6304), I(0x3f800000)),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x6300;
    const MAGIC: u32 = 0x5e07_0030;
    /// What the fakes saw: `a0..a3`, `f12`, `f13` (six words), and the delete's `a0`, `a1`.
    const LOG: u32 = DATA + 0x1_0000;
    const LOG_DELETE: u32 = DATA + 0x1_0040;
    /// The object the destructor is called on.
    const THIS: u32 = DATA + 0x1_1000;

    fn answer(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for i in 0..4 {
            let a = c.g[A0 + i][0] as u32;
            c.bus.write32(LOG + 4 * i as u32, a);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        c.bus.write32(LOG + 0x10, f12);
        c.bus.write32(LOG + 0x14, f13);
        answer(c)
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        c.bus.write32(LOG_DELETE, a0);
        c.bus.write32(LOG_DELETE + 4, a1);
        answer(c)
    }

    fn arm(c: &mut Cpu) {
        hook(0x0011_b2c0, fake_init_table);
        hook(0x0031_7e50, fake_delete);
        c.bus.write32(GATE, MAGIC);
    }

    fn put(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// `StaticInit`: the full path (`init != 0`, `priority == 0xffff`) for most seeds, with every
    /// `.lit4` word random (so a store from a wrong literal shows), the table rows and the key
    /// table pre-filled with random words (so a missed store shows), and the early exits (`init`
    /// zero, another priority, both). Not reached: an unwound `InitTerminalVelocityTable` is
    /// covered by the harness's scripted unwinds only when it picks that call (one call).
    #[test]
    fn rider_tuning_static_init_boundary() {
        fakes::boundary_mapped(
            a_rider_tuning_static_init,
            80,
            &|c, seed| {
                let mut r: Rng = fakes::machine(c, seed, 0x5e07_0030_0000_0000 ^ 0x13fb20, 1);
                c.pc = 0x0013_fb20;
                arm(c);
                for i in 0..6 {
                    put(c, LOG + 4 * i, 0);
                }
                // The literal pool the function reads (gp - 0x6f90 .. gp - 0x6e38).
                let mut o = 0x6e38;
                while o <= 0x6f90 {
                    put(c, GAME_GP - o, r.next_u32());
                    o += 4;
                }
                // The tables it overwrites.
                let mut a = 0x4a_5e60;
                while a < 0x4a_6320 {
                    put(c, a, r.next_u32());
                    a += 4;
                }
                let mut a = GAME_GP + 0x1b18;
                while a < GAME_GP + 0x1bc0 {
                    put(c, a, r.next_u32());
                    a += 4;
                }
                let (init, prio) = match seed % 10 {
                    7 => (0u32, 0xffffu32),
                    8 => (1, 0xfffe),
                    9 => (0, 3),
                    _ => (1 + r.next_u32() % 5, 0xffff),
                };
                c.g[A0][0] = sx(init);
                c.g[A1][0] = sx(prio);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `dtor`: the vtable word is stored; `delete(self, 1)` only for odd `flags` (also with
    /// high bits set and bit 0 clear).
    #[test]
    fn rider_iface_dtor_boundary() {
        fakes::boundary_mapped(
            a_rider_iface_dtor,
            40,
            &|c, seed| {
                let mut r: Rng = fakes::machine(c, seed, 0x5e07_0030_0000_0000 ^ 0x140680, 1);
                c.pc = 0x0014_0680;
                arm(c);
                put(c, LOG_DELETE, 0);
                put(c, LOG_DELETE + 4, 0);
                put(c, THIS, r.next_u32() | 1);
                let flags = [0u32, 1, 2, 3, 0x8000_0001, 0xffff_fffe, 0x100][seed as usize % 7];
                c.g[A0][0] = sx(THIS);
                c.g[A1][0] = sx(flags);
                // Only two arguments reach the delete; the old body leaves the rest as given.
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! `BELibrary_GetInterface` (`BELibrary`, 0x14dd58), native: the current library's interface
//! method, called through slot 1 of its table.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and saved registers, and the lowered
//! `sp` that the method sees.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// Game globals.
const GP_BASE: u32 = 0x004a_30f0;
/// The index of the BELibrary instance (`gp - 0x1efc`) and the table of the instances.
const BE_INDEX: u32 = GP_BASE - 0x1efc;
const BE_TABLE: u32 = 0x0053_08a8;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `void* BELibrary_GetInterface(BELibrary*, kind)` (0x14dd58): the method in slot 1 of the
/// current library's table, called with the library (adjusted by the slot's `this` delta), the
/// kind in the 64-bit `a1` and the library itself in `a2`; its answer is the answer of this.
/// `a3` reaches the method as the caller left it, like the old body (the method has two
/// parameters: the `a3` listed by the audit is stale).
pub fn be_library_get_interface(c: &mut Cpu, kind: u64) -> R<()> {
    let index = rd32(c, BE_INDEX);
    let lib = rd32(c, BE_TABLE.wrapping_add(index.wrapping_mul(4)));
    let table = rd32(c, lib.wrapping_add(4));
    let delta = c.lh(table.wrapping_add(8)) as u32;
    let method = rd32(c, table.wrapping_add(0xc));
    let args = Args::whole(&[sx(lib.wrapping_add(delta)), kind, sx(lib)]);
    icall(c, method, &args).map(|_| ())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound). `v0` is whatever the last callee left.
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_library_get_interface(c: &mut Cpu) {
    adapt(c, e_be_library_get_interface)
}

fn e_be_library_get_interface(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(1);
    be_library_get_interface(c, kind)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BELibrary_GetInterface called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_library_get_interface(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014dd58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_library_get_interface)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let kind = ssx3_ee_rt::cpu::sx(x1);
        let r = be_library_get_interface(c, kind);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0014_dd58,
    a_be_library_get_interface,
    "BELibrary_GetInterface",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 200;
    const SALT: u64 = 0x4e38_4301;

    // The fixtures live in `DATA + 0x10000..0x20000`.
    const W: u32 = DATA + 0x1_0000;
    /// The number of method-table fakes called so far.
    const VN: u32 = W;
    /// What the method-table fakes answer (by call index modulo 16) and the `f14` they saw.
    const VSCRIPT: u32 = W + 0x10;
    const F14LOG: u32 = W + 0x50;
    const RES: u32 = W + 0x600;
    const LIBS: u32 = W + 0xb000;
    const LIB_VTS: u32 = W + 0xc000;

    /// The method-table target (`FAKE + off`) of a library's interface method.
    const T_LIBRARY: u32 = fakes::FAKE + 0xb0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn script(c: &mut Cpu, v: &[u32]) {
        for (i, w) in v.iter().enumerate() {
            put32(c, VSCRIPT + 4 * i as u32, *w);
        }
    }

    /// The method-table calls (targets `FAKE + off`) answer the next word of `VSCRIPT` and log
    /// the `f14` they saw; the rest maps as the kernel boundary does.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (fakes::FAKE..fakes::FAKE + 0x100).contains(&t) {
            let n = c.bus.read32(VN);
            c.bus.write32(VN, n + 1);
            let v = c.bus.read32(VSCRIPT + 4 * (n & 15));
            let f14 = c.f[14];
            c.bus.write32(F14LOG + 4 * (n & 15), f14);
            return Map::AsWith(*r, sx(v));
        }
        fakes::kernel_map(c, r)
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// The method answers (kind 1 = BE library 1) of `BELibrary_GetInterface`: any of nine
    /// libraries, the table's delta, a 64-bit `kind` with and without sign extension, the answer
    /// of the library's method passed back as it is.
    #[test]
    fn be_library_get_interface_boundary() {
        store_v0!(t, a_be_library_get_interface);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x14dd58, 0);
                c.pc = 0x0014_dd58;
                let index = r.next_u32() % 9;
                put32(c, BE_INDEX, index);
                for i in 0..9 {
                    put32(c, BE_TABLE + 4 * i, LIBS + 0x100 * i);
                    put32(c, LIBS + 0x100 * i + 4, LIB_VTS + 0x40 * i);
                    let delta = (r.next_u32() % 16 * 4) as u16;
                    c.bus.write16(LIB_VTS + 0x40 * i + 8, delta);
                    put32(c, LIB_VTS + 0x40 * i + 0xc, T_LIBRARY);
                }
                let v = r.next_u32();
                script(c, &[v]);
                let be = pick(&mut r, &[0, 0x1234_5678, LIBS]);
                let kind = pick(&mut r, &[0, 1, 5, 0x8000_0000]);
                args(c, &[be, kind]);
                if seed % 3 == 0 {
                    c.g[A1][0] = 0x1_0000_0000 | kind as u64;
                }
            },
            vmap,
            &[],
        );
    }
}

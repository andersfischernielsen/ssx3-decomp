//! `__muldi3` (0x4114d0), native: the compiler's 64-bit multiplication.
//!
//! The original builds the product from 32-bit halves. Left out on purpose: cycle charges, `HI`
//! and `LO`, and the scratch registers (no caller reads anything but the product).

use crate::abi::{arg64, ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::funcs::GuestFn;

/// `long long __muldi3(long long a, long long b)` (0x4114d0): the low 64 bits of the product.
fn a_muldi3(c: &mut Cpu) {
    c.g[V0][0] = arg64(c, 0).wrapping_mul(arg64(c, 1));
    ret(c);
}

/// The replacement of this unit: (address, register adapter, name).
/// __muldi3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_muldi3(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004114d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_muldi3)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        c.g[V0][0] = ssx3_ee_rt::cpu::sx(x0).wrapping_mul(ssx3_ee_rt::cpu::sx(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0041_14d0, a_muldi3, "__muldi3")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, kernel_map};
    use ssx3_ee_rt::cpu::reg::{A0, A1};

    const MAGIC: u64 = 0x5e0a_4c08;
    const RESULT: u32 = DATA + 0x1_1000;
    /// Halves whose products carry, wrap or change sign.
    const HALVES: [u32; 6] = [0, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0x0001_0000];

    fn keep_result(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (product, pc) = (c.g[V0][0], c.pc);
        c.bus.write64(RESULT, product);
        c.bus.write32(RESULT + 8, pc);
    }

    /// Every pairing of the edge halves in all four places, then random factors.
    #[test]
    fn muldi3_boundary() {
        fakes::boundary_mapped(
            |c| keep_result(c, a_muldi3),
            1600,
            &|c, seed| {
                c.pc = 0x0041_14d0;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                let edges = HALVES.len() as u32;
                let half = |n: u32| HALVES[(seed / edges.pow(n) % edges) as usize] as u64;
                let factors = if seed < edges.pow(4) {
                    [half(0) << 32 | half(1), half(2) << 32 | half(3)]
                } else {
                    [0, 1].map(|_| (r.next_u32() as u64) << 32 | r.next_u32() as u64)
                };
                c.g[A0][0] = factors[0];
                c.g[A1][0] = factors[1];
            },
            kernel_map,
            &[],
        );
    }
}

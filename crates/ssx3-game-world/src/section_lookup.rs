//! `SectionMan_FindLogicalSection` (`SectionMan`, 0x22e0e0), native: the index of a world
//! section in the table of the fifty logical sections.

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// Fifty `{.., world section, ..}` records of 16 bytes (the id at `+4`).
const SECTION_TABLE: u32 = 0x0044_2168;
const SECTION_COUNT: u32 = 50;

/// `int SectionMan_FindLogicalSection(SectionMan*, world_section)` (0x22e0e0): the index of
/// the record whose id is the 64-bit `world_section`, or 50 (`a0` is not read).
pub fn section_man_find_logical_section(c: &mut Cpu, world_section: u64) -> u32 {
    for i in 0..SECTION_COUNT {
        let id = c.lw(SECTION_TABLE.wrapping_add(16 * i + 4));
        if id == world_section {
            return i;
        }
    }
    SECTION_COUNT
}

fn a_section_man_find_logical_section(c: &mut Cpu) {
    adapt(c, e_section_man_find_logical_section)
}

fn e_section_man_find_logical_section(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_man_find_logical_section(c, a.d(1))))
}

/// The replacements of this unit: (address, adapter, name).
/// SectionMan_FindLogicalSection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_find_logical_section(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e0e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_find_logical_section)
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
        let v = section_man_find_logical_section(c, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0022_e0e0,
    a_section_man_find_logical_section,
    "SectionMan_FindLogicalSection",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    const SALT: u64 = 0x4e38_4301;

    // The fixtures live in `DATA + 0x10000..0x20000`.
    const W: u32 = DATA + 0x1_0000;
    const RES: u32 = W + 0x600;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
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

    /// Found at several indices, not found (50), and a 64-bit id that matches no sign-extended
    /// table word.
    #[test]
    fn section_man_find_logical_section_boundary() {
        store_v0!(t, a_section_man_find_logical_section);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x22e0e0, 0);
                c.pc = 0x0022_e0e0;
                for i in 0..50 {
                    let id = r.next_u32() % 64;
                    put32(c, SECTION_TABLE + 16 * i + 4, id);
                }
                let want = r.next_u32() % 64;
                let id = match seed % 4 {
                    0 => 0x1234,
                    _ => want,
                };
                args(c, &[0, id]);
                if seed % 7 == 0 {
                    c.g[A1][0] = 0x1_0000_0000 | id as u64;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}

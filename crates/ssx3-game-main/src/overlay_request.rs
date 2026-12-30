//! Asking the game module to switch its overlay state.

use crate::abi::ret;
use ssx3_ee_rt::{Cpu, funcs::GuestFn};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::GameModule;

/// GameModule_RequestOverlayState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_request_overlay_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00231278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_request_overlay_state)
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
        request_overlay_state(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0023_1278,
    a_request_overlay_state,
    "GameModule_RequestOverlayState",
)];

/// Leave `state` for the module to enter on its next update.
fn request_overlay_state(c: &mut Cpu, module: u32, state: u32) {
    c.object::<GameModule>(module).pending_preload_state_id = state as i32;
}

fn a_request_overlay_state(c: &mut Cpu) {
    adapt(c, e_request_overlay_state)
}

fn e_request_overlay_state(c: &mut Cpu, a: &Args) -> Done {
    request_overlay_state(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA, fakes, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};

    const MODULE: u32 = DATA;
    const RESULT: u32 = DATA + 0x30000;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.flush_objects();
        assert_eq!(c.bus.read32(MODULE + 0x208), c.g[A1][0] as u32);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    #[test]
    fn request_overlay_state_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_request_overlay_state(c);
                journal(c)
            },
            16,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x231278, 0);
                c.pc = 0x0023_1278;
                fill(c, &mut r, MODULE, 0x400 / 4);
                // `a1` and `v0` keep the machine's noise in both halves.
                c.g[A0][0] = (r.next_u32() as u64) << 32 | MODULE as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}

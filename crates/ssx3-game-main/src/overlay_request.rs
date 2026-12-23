//! Asking the game module to switch its overlay state.

use crate::abi::{arg, ret};
use ssx3_ee_rt::{funcs::GuestFn, Cpu};
use ssx3_game_base::race::GameModule;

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
    request_overlay_state(c, arg(c, 0), arg(c, 1));
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, DATA, RA};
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
                ssx3_ee::s06::f_00231278__generated(c);
                journal(c)
            },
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

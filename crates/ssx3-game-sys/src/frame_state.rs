//! Frame-buffer ownership and render status for the graphics manager.

use crate::abi;
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::V1;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

const PKT_FLIP: u32 = 0x5a10;
const SWAP_STATE: u32 = 0x5a8c;
const QUEUE_STATE: u32 = 0x5a90;
const FREE: u32 = 0;
const BUILDING: u32 = 1;

/// Claim the selected half or keep building it. The queue and display
/// own all other states. The caller also sees the state before the claim.
fn acquire_frame_buffer(c: &mut Cpu, manager: Addr) -> (bool, u32) {
    let index = manager.off(PKT_FLIP).read_u32(c);
    let slot = manager.off(QUEUE_STATE).off(index << 2);
    // No calls or events can change this RAM word between the original reads.
    let state = slot.read_u32(c);
    if state == FREE {
        slot.write_u32(c, BUILDING);
    }
    (state <= BUILDING, state)
}

fn a_acquire_frame_buffer(c: &mut Cpu) {
    let manager = Addr(abi::arg(c, 0));
    let (acquired, previous) = acquire_frame_buffer(c, manager);
    abi::set_ret(c, u32::from(acquired));
    abi::set_word(c, V1, previous);
    abi::ret(c);
}

fn is_render_idle(c: &mut Cpu, manager: Addr) -> bool {
    manager.off(SWAP_STATE).read_u32(c) == 0
}

fn a_is_render_idle(c: &mut Cpu) {
    adapt(c, e_is_render_idle)
}

fn e_is_render_idle(c: &mut Cpu, a: &Args) -> Done {
    let manager = Addr(a.w(0));
    let idle = is_render_idle(c, manager);
    abi::set_ret(c, u32::from(idle));
    Ok(Out::VOID)
}

/// The SDK returns the address of the shared display parameters.
fn graph_parameters() -> Addr {
    Addr(crate::graph::GRAPH_PARAM)
}

fn a_get_gparam(c: &mut Cpu) {
    adapt(c, e_get_gparam)
}

fn e_get_gparam(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, graph_parameters().0);
    Ok(Out::VOID)
}

/// sceGsGetGParam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_gparam(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003fdaa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_gparam)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        abi::set_ret(c, graph_parameters().0);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_26e0,
        a_acquire_frame_buffer,
        "PS2GraphicsMan_AcquireFrameBuffer",
    ),
    (0x0038_2730, a_is_render_idle, "PS2GraphicsMan_IsRenderIdle"),
    (0x003f_daa0, a_get_gparam, "sceGsGetGParam"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes};

    use ssx3_ee_rt::cpu::reg::{A0, RA, SP, V0};

    const MANAGER: u32 = DATA + 0x72_1000;
    const RESULT: u32 = MANAGER + 0x100;
    const STATES: [u32; 6] = [0, 1, 2, 3, 0x8000_0001, u32::MAX];

    fn fixture(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xa634_d5a6_0000_0000;
        c.g[SP][1] = 0x4a93_8bad_1dea_ac3f;
        let alias = if seed % 2 == 0 { 0 } else { 0x8000_0000 };
        c.g[A0][0] = 0xd1d2_d3d4_0000_0000 | u64::from(MANAGER | alias);
    }

    fn observe(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let at = RESULT + 16 * i as u32;
            c.sd(at, c.g[reg][0]);
            c.sd(at + 8, c.g[reg][1]);
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
    }

    #[test]
    fn acquire_frame_buffer_boundary() {
        // Free, building, queued, in flight and signed busy words on
        // both halves. A wrapped index selects the same RAM through a shift.
        fakes::boundary_mapped(
            |c| observe(c, a_acquire_frame_buffer),
            24,
            &|c, seed| {
                fixture(c, seed, 0x0038_26e0);
                let half = seed % 2;
                let index = if seed < 12 { half } else { half | 0xc000_0000 };
                let state = STATES[(seed / 2 % 6) as usize];
                c.bus.write32(MANAGER + 0x5a10, index);
                c.bus.write32(MANAGER + 0x5a90 + 4 * (1 - half), !state);
                c.bus.write32(MANAGER + 0x5a90 + 4 * half, state);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn is_render_idle_boundary() {
        // Zero alone is idle, even with the top bit of a busy word set.
        fakes::boundary_mapped(
            |c| observe(c, a_is_render_idle),
            12,
            &|c, seed| {
                fixture(c, seed, 0x0038_2730);
                let state = STATES[(seed / 2) as usize];
                c.bus.write32(MANAGER + 0x5a8c, state);
                c.bus.write32(MANAGER + 0x5a90, !state);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn sce_gs_get_gparam_boundary() {
        // The address is independent of both the incoming lanes and the contents.
        fakes::boundary_mapped(
            |c| observe(c, a_get_gparam),
            4,
            &|c, seed| {
                fixture(c, seed, 0x003f_daa0);
                c.bus.write32(0x0045_1550, 0x1357_9bdf ^ seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

use ssx3_ee_rt::{
    cpu::reg::{A0, RA},
    Cpu,
};

pub(crate) const UI_STATE_RENDER: u32 = 0x0039_e6b8;

pub(crate) fn ui_state_render(c: &mut Cpu) {
    let state = c.g[A0][0];
    let ra = c.g[RA][0];
    let layout = crate::menu_layout::state(c, state as u32);
    if ssx3_game_fe::widget_support::ui_state_render(c, state).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
        layout.finished();
    }
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee_rt::cpu::reg::V0;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f0a0;
    const MAGIC: u32 = 0xfe12_0001;
    const UNWIND_PC: u32 = 0xdead_1230;

    fn first_screen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fakes::fall_back(
                c,
                fakes::prev_cell(first_screen),
                crate::ssx3_ee::s13::f_00397840__generated,
            );
            return;
        }
        c.g[V0][0] = 0;
        c.pc = if c.bus.read32(GATE + 4) == 0 {
            c.g[RA][0] as u32
        } else {
            UNWIND_PC
        };
    }

    #[test]
    fn render_preserves_return_address_but_not_unwind_state() {
        fakes::hook(
            addr_of_mut!(crate::ssx3_ee::s13::OVERRIDE_00397840),
            first_screen,
            fakes::prev_cell(first_screen),
        );
        for unwind in [false, true] {
            let mut c = difftest::fresh();
            let return_address = 0x1234_5678;
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(GATE + 4, u32::from(unwind));
            c.g[A0][0] = u64::from(DATA + 0x170000);
            c.g[RA][0] = return_address;
            ui_state_render(&mut c);
            if unwind {
                assert_eq!(c.pc, UNWIND_PC);
                assert_eq!(c.g[RA][0], u64::from(ssx3_game_base::call::JOB_RA));
            } else {
                assert_eq!(c.pc, return_address as u32);
                assert_eq!(c.g[RA][0], return_address);
            }
        }
    }
}

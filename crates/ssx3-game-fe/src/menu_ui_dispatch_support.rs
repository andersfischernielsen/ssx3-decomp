//! Native cut-scene TV-parameter snapshots over the live graphics layout.
//!
//! The separately assigned UI-state dispatcher remains uninstalled: its
//! untyped screen/update/activation continuations still have open contracts.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

mod graphics {
    pub const SINGLETON_GP: u32 = 0x2a90;
    pub const VTABLE: u32 = 0x10d8;
    pub const GET_TV_PARAMETERS_SLOT: u32 = 0x150;
}

mod transition {
    pub const SAVED_PARAMETERS: u32 = 0x20;
    pub const CURRENT_MODE: u32 = 0x34;
    pub const CURRENT_A: u32 = 0x38;
    pub const CURRENT_B: u32 = 0x3c;
    pub const CURRENT_C: u32 = 0x40;
    pub const CURRENT_D: u32 = 0x44;
    pub const DEFAULT_D_GP: u32 = 0x39a8;
}

fn parameter_pointer(c: &mut Cpu, graphics: u32, delta: u32, target: u32) -> Result<u32, Unwound> {
    c.g[A0][0] = sx(graphics.wrapping_add(delta));
    c.g[A1][0] = sx(graphics);
    // The concrete getter ignores a2/a3 but returns them live. Do not clear
    // them on behalf of the still-unproved continuation in ForceOn.
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

pub fn cut_scene_transition_man_find_tv_parameters(
    c: &mut Cpu,
    this: u64,
    global_base: u32,
) -> Flow {
    let object = this as u32;
    let graphics = c.lw(global_base.wrapping_add(graphics::SINGLETON_GP)) as u32;
    let table = c.lw(graphics.wrapping_add(graphics::VTABLE)) as u32;
    let method = table.wrapping_add(graphics::GET_TV_PARAMETERS_SLOT);
    let delta = c.lh(method) as u32;
    let target = c.lw(method.wrapping_add(4)) as u32;
    let source = parameter_pointer(c, graphics, delta, target)?;

    // Both unaligned doublewords and the final word are read before any store.
    let saved = [
        c.bus.read32(source),
        c.bus.read32(source.wrapping_add(4)),
        c.bus.read32(source.wrapping_add(8)),
        c.bus.read32(source.wrapping_add(12)),
        c.bus.read32(source.wrapping_add(16)),
    ];
    for (index, word) in saved.into_iter().enumerate() {
        c.sw(
            object.wrapping_add(transition::SAVED_PARAMETERS + index as u32 * 4),
            u64::from(word),
        );
    }

    let mode = c.lw(object.wrapping_add(transition::SAVED_PARAMETERS));
    let default_d = c
        .bus
        .read32(global_base.wrapping_sub(transition::DEFAULT_D_GP));
    c.sw(
        object.wrapping_add(transition::CURRENT_D),
        u64::from(default_d),
    );
    if mode == 2 {
        c.sw(object.wrapping_add(transition::CURRENT_MODE), 2);
        c.sw(object.wrapping_add(transition::CURRENT_B), 0x3f80_0000);
        c.sw(object.wrapping_add(transition::CURRENT_C), 0x3f40_0000);
        c.sw(object.wrapping_add(transition::CURRENT_A), 0);
    } else {
        c.sw(object.wrapping_add(transition::CURRENT_MODE), 1);
        c.sw(object.wrapping_add(transition::CURRENT_A), 0x3e00_0000);
        c.sw(object.wrapping_add(transition::CURRENT_C), 0x3f40_0000);
        c.sw(object.wrapping_add(transition::CURRENT_B), 0x3f40_0000);
    }
    Ok(())
}

fn find_tv_parameters_adapter(c: &mut Cpu) {
    let (this, globals, ra) = (abi::arg64(c, 0), c.g[GP][0] as u32, c.g[RA][0]);
    if cut_scene_transition_man_find_tv_parameters(c, this, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_aa28,
    find_tv_parameters_adapter,
    "cCutSceneTransitionMan_FindTVParameters",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use fakes::{fall_back, hook, prev_cell};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f240;
    const MAGIC: u32 = 0x6e13_0015;
    const BASE: u32 = DATA + 0x580000;
    const SEED: u32 = BASE;
    const SOURCE: u32 = BASE + 8;
    const REAL_GETTER: u32 = BASE + 16;
    const UNWIND: u32 = BASE + 20;
    const CALLS: u32 = BASE + 24;
    const OUTCOME: u32 = BASE + 28;
    const OUTCOME_PC: u32 = BASE + 32;
    const GLOBALS: u32 = BASE + 36;
    const JOURNAL: u32 = BASE + 0x100;
    const OBJECT: u32 = BASE + 0x1000;
    const GRAPHICS: u32 = BASE + 0x4000;
    const GRAPHICS_TWO: u32 = BASE + 0x6000;
    const PARAMETERS: u32 = BASE + 0x9000;
    const TABLE: u32 = BASE + 0xa000;
    const GRAPHICS_TABLE: u32 = 0x0049_3260;
    const GET_PARAMETERS: u32 = 0x0039_53b0;
    const UNWOUND: u32 = 0xdead_0130;

    fn wide(low: u32, seed: u32) -> u64 {
        u64::from(low) | u64::from([0, 0x8123_4567, u32::MAX][seed as usize % 3]) << 32
    }

    fn get_parameters(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(get_parameters), ee::s13::f_003953b0__generated);
        }
        let seed = c.bus.read32(SEED);
        let globals = c.bus.read32(GLOBALS);
        let delta = c.lh(TABLE + graphics::GET_TV_PARAMETERS_SLOT) as u32;
        assert_eq!(c.g[A0][0], sx(GRAPHICS.wrapping_add(delta)));
        assert_eq!(
            c.bus
                .read32(GRAPHICS_TABLE + graphics::GET_TV_PARAMETERS_SLOT + 4),
            GET_PARAMETERS
        );
        let calls = c.bus.read32(CALLS);
        c.bus.write32(CALLS, calls + 1);
        // The concrete getter consumes only a0, no extended GPR or FPR lanes.
        c.bus.write64(JOURNAL, c.g[A0][0]);
        if c.bus.read32(REAL_GETTER) != 0 {
            // The real getter: its port, on both sides (a replay has no generated code).
            return fall_back(c, prev_cell(get_parameters), ee::s13::f_003953b0__generated);
        }
        if seed & 8 != 0 {
            c.bus
                .write32(globals.wrapping_add(graphics::SINGLETON_GP), GRAPHICS_TWO);
            c.bus.write32(GRAPHICS + graphics::VTABLE, 0);
            c.bus
                .write32(globals.wrapping_sub(transition::DEFAULT_D_GP), 0xbf12_3456);
        }
        for reg in [A1, A2, A3] {
            c.g[reg][0] = 0;
        }
        c.f[12] = 0;
        c.f[13] = 0;
        fakes::fake_call(c, GET_PARAMETERS);
        for (index, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(u64::from(seed) << 32 | index as u64);
        }
        for index in 12..16 {
            c.f[index] = fakes::mix(u64::from(seed) << 32 | index as u64) as u32;
        }
        c.g[V0][0] = c.bus.read64(SOURCE);
        if c.bus.read32(UNWIND) != 0 {
            c.pc = UNWOUND;
        }
    }

    fn setup(c: &mut Cpu, seed: u32, real: bool) {
        difftest::elf_image(c);
        // The graphics manager's own vtable (game data, not in the synthetic image) has the
        // getter with no `this` adjustment; the fixture's table below copies it.
        c.bus
            .write32(GRAPHICS_TABLE + graphics::GET_TV_PARAMETERS_SLOT, 0);
        c.bus.write32(
            GRAPHICS_TABLE + graphics::GET_TV_PARAMETERS_SLOT + 4,
            GET_PARAMETERS,
        );
        c.pc = 0x002e_aa28;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(REAL_GETTER, u32::from(real));
        c.bus.write32(UNWIND, u32::from(!real && seed & 16 != 0));
        c.bus.write32(CALLS, 0);
        c.g[A0][0] = wide(OBJECT + (seed & 1) * 4, seed / 2);
        for (index, reg) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(u64::from(seed) << 32 | 0x100 | index as u64);
        }
        for index in 12..16 {
            c.f[index] = 0x3f00_0000 + index as u32 + seed;
        }
        let object = c.g[A0][0] as u32;
        let globals = if seed & 4 == 0 {
            difftest::GAME_GP
        } else {
            object + transition::SAVED_PARAMETERS + 4 + transition::DEFAULT_D_GP
        };
        c.g[GP][0] = u64::from(globals);
        c.bus.write32(GLOBALS, globals);
        c.bus
            .write32(globals.wrapping_add(graphics::SINGLETON_GP), GRAPHICS);
        c.bus
            .write32(globals.wrapping_sub(transition::DEFAULT_D_GP), 0x3f21_47ae);
        c.bus.write32(GRAPHICS + graphics::VTABLE, TABLE);
        c.bus.write32(TABLE + graphics::GET_TV_PARAMETERS_SLOT, 0);
        c.bus
            .write32(TABLE + graphics::GET_TV_PARAMETERS_SLOT + 4, GET_PARAMETERS);
        let delta = if real {
            0i16
        } else {
            [0, -4, 12][seed as usize % 3]
        };
        c.bus
            .write16(TABLE + graphics::GET_TV_PARAMETERS_SLOT, delta as u16);
        let source = match seed / 32 % 5 {
            0 => PARAMETERS + (seed & 1) * 4,
            1 => object + transition::SAVED_PARAMETERS - 4,
            2 => object + transition::SAVED_PARAMETERS,
            3 => object + transition::SAVED_PARAMETERS + 4,
            _ => object + transition::SAVED_PARAMETERS + 12,
        };
        c.bus.write64(SOURCE, wide(source, seed / 3));
        for index in 0..5 {
            c.bus.write32(
                source + index * 4,
                if index == 0 {
                    [2, 0, 1, 0x8000_0002][(seed / 2) as usize % 4]
                } else {
                    fakes::mix(u64::from(seed) << 32 | u64::from(index)) as u32
                },
            );
        }
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_003953B0),
            get_parameters,
            prev_cell(get_parameters),
        );
    }

    fn record_outcome(c: &mut Cpu, implementation: GuestFn) {
        implementation(c);
        assert_eq!(c.bus.read32(CALLS), 1);
        c.bus.write32(OUTCOME, u32::from(c.pc == difftest::RA));
        c.bus.write32(OUTCOME_PC, c.pc);
    }

    fn old(c: &mut Cpu) {
        record_outcome(c, ee::s09::f_002eaa28__generated);
    }

    fn native(c: &mut Cpu) {
        record_outcome(c, find_tv_parameters_adapter);
    }

    fn concrete_getter_map(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] == u64::from(GET_PARAMETERS) {
            fakes::Map::As([call[0], call[1], 0, 0, 0, 0, 0])
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn cut_scene_transition_man_find_tv_parameters_boundary() {
        // Both modes; signed adjustments; wide handles; four/eight-byte
        // alignment; overlapping copies; a coefficient changed by the copy
        // or getter; singleton/vtable mutation; preserving real leaf; unwind.
        fakes::boundary_mapped(
            old,
            native,
            160,
            &|c, seed| setup(c, seed, false),
            concrete_getter_map,
            &[],
        );
        // This composes the actual no-call getter rather than adding fake calls
        // to satisfy boundary's minimum-call threshold.
        fakes::boundary_mapped(
            old,
            native,
            16,
            &|c, seed| setup(c, seed, true),
            concrete_getter_map,
            &[],
        );
    }
}

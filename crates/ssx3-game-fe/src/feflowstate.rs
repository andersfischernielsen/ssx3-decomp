//! Front-end flow-state selections. The byte count and selection-buffer pointer keep their
//! guest layout for the remaining front-end readers; temporary values are native locals.

use crate::abi;
use crate::call::{call_ptr, gcall, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const NUM_STATES: u32 = 0;
const MENU_SELECTIONS: u32 = 4;

const FREE_FLOW_STATE: u32 = 0x001a_06b0;
const ALLOCATE: u32 = 0x0031_7e30;
const FREE: u32 = 0x0031_7e98;
const MEMSET: u32 = 0x0041_6210;
const ALLOCATION_NAME: u32 = 0x0046_0b80;

// The allocation result is moved whole into memset's first argument, not truncated to a word.
fn gcall_wide(c: &mut Cpu, target: u32, args: [u64; 4]) -> Result<u64, Unwound> {
    for (i, value) in args.into_iter().enumerate() {
        c.g[A0 + i][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Replaces the old selection buffer, recording and allocating the signed-byte state count.
pub fn fe_flow_state_init(c: &mut Cpu, this: u32, count: i8) -> Flow {
    gcall(c, FREE_FLOW_STATE, [this])?;
    c.sb(this.wrapping_add(NUM_STATES), count as u8 as u64);
    let size = count as i64 as u64;
    let selections = gcall_wide(c, ALLOCATE, [size, ALLOCATION_NAME as u64, 0x100, 0])?;
    c.sw(this.wrapping_add(MENU_SELECTIONS), selections);
    gcall_wide(c, MEMSET, [selections, 0, size, 0])?;
    Ok(())
}

pub fn feflowstate_get_menu_selection(c: &mut Cpu, this: u32, index: i8) -> i8 {
    let selections = c.lw(this.wrapping_add(MENU_SELECTIONS)) as u32;
    c.lb(selections.wrapping_add(index as i32 as u32)) as i8
}

pub fn feflowstate_set_menu_selection(c: &mut Cpu, this: u32, index: i8, value: u8) {
    let selections = c.lw(this.wrapping_add(MENU_SELECTIONS)) as u32;
    c.sb(selections.wrapping_add(index as i32 as u32), value as u64);
}

pub fn fe_flow_state_free(c: &mut Cpu, this: u32) -> Flow {
    let selections = c.lw(this.wrapping_add(MENU_SELECTIONS)) as u32;
    if selections != 0 {
        gcall(c, FREE, [selections])?;
        c.sw(this.wrapping_add(MENU_SELECTIONS), 0);
    }
    c.sb(this.wrapping_add(NUM_STATES), 0);
    Ok(())
}

fn fe_flow_state_init_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let count = abi::arg(c, 1) as u8 as i8;
    let ra = c.g[RA][0];
    if fe_flow_state_init(c, this, count).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn feflowstate_get_menu_selection_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let index = abi::arg(c, 1) as u8 as i8;
    let selection = feflowstate_get_menu_selection(c, this, index);
    abi::set_ret(c, selection as i32 as u32);
    abi::ret(c);
}

fn feflowstate_set_menu_selection_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let index = abi::arg(c, 1) as u8 as i8;
    let value = abi::arg(c, 2) as u8;
    feflowstate_set_menu_selection(c, this, index, value);
    abi::ret(c);
}

fn fe_flow_state_free_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let ra = c.g[RA][0];
    if fe_flow_state_free(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001a_0648, fe_flow_state_init_a, "FEFlowState_Init"),
    (
        0x001a_06f0,
        feflowstate_get_menu_selection_a,
        "FEFlowState_GetMenuSelection",
    ),
    (
        0x001a_0708,
        feflowstate_set_menu_selection_a,
        "FEFlowState_SetMenuSelection",
    ),
    (FREE_FLOW_STATE, fe_flow_state_free_a, "FEFlowState_Free"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{Rng, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f004;
    const MAGIC: u32 = 0x6e11_0002;
    const STATE: u32 = DATA + 0x14100;
    const SELECTIONS: u32 = DATA + 0x14500;
    const OLD_BUFFER: u32 = DATA + 0x14900;
    const NEW_BUFFER: u32 = DATA + 0x14d00;
    const RESULT: u32 = DATA + 0x15000;
    const ALLOCATION_RESULT: u32 = DATA + 0x15100;
    const UNWIND_TARGET: u32 = DATA + 0x15108;
    const ALLOCATE_ARGS: u32 = DATA + 0x15200;
    const MEMSET_ARGS: u32 = DATA + 0x15220;
    const FREE_ARG: u32 = DATA + 0x15240;
    const COUNT_AT_ALLOCATE: u32 = DATA + 0x15248;
    const POINTER_AT_MEMSET: u32 = DATA + 0x1524c;

    fn clobber_arguments(c: &mut Cpu, target: u32) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ i as u64);
        }
        if c.bus.read32(UNWIND_TARGET) == target {
            c.pc = 0xdead_1100;
        }
    }

    static PREV_ALLOCATE: AtomicUsize = AtomicUsize::new(0);
    fn fake_allocate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_ALLOCATE, ssx3_ee::s10::f_00317e30__generated);
        }
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write64(ALLOCATE_ARGS + 8 * i as u32, c.g[reg][0]);
        }
        let count = c.bus.read8(STATE + NUM_STATES);
        c.bus.write32(COUNT_AT_ALLOCATE, count as u32);
        c.bus.write8(STATE + NUM_STATES, 0xa5);
        fakes::fake_call(c, ALLOCATE);
        c.g[V0][0] = c.bus.read64(ALLOCATION_RESULT);
        clobber_arguments(c, ALLOCATE);
    }

    static PREV_MEMSET: AtomicUsize = AtomicUsize::new(0);
    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_MEMSET, ssx3_ee::s15::f_00416210__generated);
        }
        for (i, reg) in [A0, A1, A2].into_iter().enumerate() {
            c.bus.write64(MEMSET_ARGS + 8 * i as u32, c.g[reg][0]);
        }
        let selections = c.bus.read32(STATE + MENU_SELECTIONS);
        c.bus.write32(POINTER_AT_MEMSET, selections);
        let destination = c.g[A0][0] as u32;
        let value = c.g[A1][0] as u8;
        let size = c.g[A2][0];
        // Negative counts and failed allocations are compared as calls, without asking the
        // fake to perform an enormous or null write. Valid counts also exercise real stores.
        if destination != 0 && size <= i8::MAX as u64 {
            for i in 0..size as u32 {
                c.bus.write8(destination.wrapping_add(i), value);
            }
        }
        fakes::fake_call(c, MEMSET);
        clobber_arguments(c, MEMSET);
    }

    static PREV_FREE: AtomicUsize = AtomicUsize::new(0);
    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_FREE, ssx3_ee::s10::f_00317e98__generated);
        }
        c.bus.write64(FREE_ARG, c.g[A0][0]);
        c.bus.write32(STATE + MENU_SELECTIONS, NEW_BUFFER);
        c.bus.write8(STATE + NUM_STATES, 0x5a);
        fakes::fake_call(c, FREE);
        clobber_arguments(c, FREE);
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_allocate,
            &PREV_ALLOCATE,
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            &PREV_MEMSET,
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_free,
            &PREV_FREE,
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x6e11_0002_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        for i in 0..0x200 {
            c.bus.write8(STATE - 0x80 + i, r.next_u32() as u8);
            c.bus
                .write8(SELECTIONS - 0x80 + i, (i as u8).wrapping_add(0x35));
            c.bus.write8(NEW_BUFFER + i, 0xc3);
        }
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | STATE as u64;
        c.bus.write32(STATE + MENU_SELECTIONS, SELECTIONS);
        r
    }

    fn init_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x001a_0648);
        arm(c);
        let counts: [u32; 8] = [0, 1, 7, 0x7f, 0x80, 0xff, 0x100, 0xffff_ff80];
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | counts[seed as usize % 8] as u64;
        c.bus.write32(
            STATE + MENU_SELECTIONS,
            if seed % 3 == 0 { 0 } else { OLD_BUFFER },
        );
        let answer = match seed / 8 % 4 {
            0 => NEW_BUFFER as u64,
            1 => 0xdead_beef_0000_0000 | NEW_BUFFER as u64,
            2 => 0,
            _ => STATE as u64,
        };
        c.bus.write64(ALLOCATION_RESULT, answer);
        c.bus.write32(
            UNWIND_TARGET,
            [0, FREE, ALLOCATE, MEMSET][(seed / 32 % 4) as usize],
        );
    }

    // Counts truncate and sign-extend a byte (zero, positive, negative and wider inputs);
    // the real Free runs with/without an owned buffer. The allocator can return a wide
    // pointer, null or the state itself. Journals check every allocation/memset argument
    // whole, and observe stores around mutating, volatile-clobbering and unwinding calls.
    #[test]
    fn fe_flow_state_init_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a0648__generated,
            fe_flow_state_init_a,
            128,
            &init_setup,
        );
    }

    fn selection_setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = machine(c, seed, entry);
        let raw_index = (r.next_u32() & 0xffff_ff00) | seed as u8 as u32;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | raw_index as u64;
        let selections = match seed % 5 {
            0 => STATE + MENU_SELECTIONS,
            1 => STATE,
            _ => SELECTIONS,
        };
        c.bus.write32(STATE + MENU_SELECTIONS, selections);
        r
    }

    fn old_get_selection(c: &mut Cpu) {
        ssx3_ee::s03::f_001a06f0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_get_selection(c: &mut Cpu) {
        feflowstate_get_menu_selection_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Every signed-byte index, ignored upper argument bits, signed selection values and
    // selection buffers aliasing the state. The signed result is compared as a whole register.
    #[test]
    fn feflowstate_get_menu_selection_boundary() {
        fakes::boundary_mapped(
            old_get_selection,
            new_get_selection,
            256,
            &|c, seed| {
                selection_setup(c, seed, 0x001a_06f0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Every signed-byte index, byte truncation of the stored value, untouched neighboring
    // bytes and destinations aliasing the state's count or selection-buffer pointer.
    #[test]
    fn feflowstate_set_menu_selection_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a0708__generated,
            feflowstate_set_menu_selection_a,
            256,
            &|c, seed| {
                let mut r = selection_setup(c, seed, 0x001a_0708);
                c.g[A2][0] = ((r.next_u32() as u64) << 32)
                    | (r.next_u32() & 0xffff_ff00) as u64
                    | (seed as u8 ^ 0xa5) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Null/non-null ownership, pointer sign extension from lw, and a callee that mutates
    // the very fields Free must clear afterwards (or leave intact when the call unwinds).
    #[test]
    fn fe_flow_state_free_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a06b0__generated,
            fe_flow_state_free_a,
            48,
            &|c, seed| {
                machine(c, seed, FREE_FLOW_STATE);
                arm(c);
                let owned = match seed % 4 {
                    0 => 0,
                    1 => OLD_BUFFER,
                    2 => 0x8000_0000 | OLD_BUFFER,
                    _ => 0xa000_0000 | OLD_BUFFER,
                };
                c.bus.write32(STATE + MENU_SELECTIONS, owned);
                c.bus
                    .write32(UNWIND_TARGET, if seed % 3 == 0 { FREE } else { 0 });
            },
        );
    }
}

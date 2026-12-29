//! Camera input queries.
//!
//! Input-map owners replace incoming a3 before their first guest edge.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::read_input;

const INPUT_BINDING: u32 = 0x18;
const INPUT_MAP_BOOL: u32 = 0x0032_1108;

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

macro_rules! bool_query {
    ($core:ident, $adapter:ident, $action:expr) => {
        pub fn $core(c: &mut Cpu, input: u32) -> Result<u64, Unwound> {
            let binding = c.lw(input.wrapping_add(INPUT_BINDING)) as u32;
            input_binding_eval_bool(c, binding, $action)
        }

        fn $adapter(c: &mut Cpu) {
            let (input, ra) = (abi::arg(c, 0), c.g[RA][0]);
            if let Ok(result) = $core(c, input) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

bool_query!(feui_input_is_cam_zoom, is_zoom_adapter, 0x90);
bool_query!(feui_input_is_cam_pan, is_pan_adapter, 0x92);
bool_query!(feui_input_is_cam_rotate, is_rotate_adapter, 0x91);

macro_rules! float_query {
    ($core:ident, $adapter:ident, $action:expr) => {
        pub fn $core(c: &mut Cpu, input: u32) -> Result<FpuF32, Unwound> {
            let binding = c.lw(input.wrapping_add(INPUT_BINDING)) as u32;
            ssx3_game_camera::camera::input_binding_eval_float(c, binding, $action)
        }

        fn $adapter(c: &mut Cpu) {
            let (input, ra) = (abi::arg(c, 0), c.g[RA][0]);
            if let Ok(result) = $core(c, input) {
                abi::set_fret(c, result);
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

float_query!(feui_input_get_cam_zoom, get_zoom_adapter, 0x90);
float_query!(feui_input_get_cam_pan, get_pan_adapter, 0x92);
float_query!(feui_input_get_cam_rotate, get_rotate_adapter, 0x91);

pub fn input_binding_eval_bool(c: &mut Cpu, binding: u32, state: u64) -> Result<u64, Unwound> {
    let (pad, map) = read_input(c, binding, |i| (sx(i.pad), sx(i.map)));
    // The installed inputmap::eval_bool reads no a3 (its VM state is a Rust value), so the
    // fourth lane is only a placeholder.
    legacy_call(c, INPUT_MAP_BOOL, &[map, pad, state, 0])
}

fn binding_bool_adapter(c: &mut Cpu) {
    let (binding, state, ra) = (abi::arg(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = input_binding_eval_bool(c, binding, state) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// InputBinding_EvalBool called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_bool_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00320c48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(binding_bool_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let (binding, state, ra) = (x0, ssx3_ee_rt::cpu::sx(x1), c.g[RA][0]);
        if let Ok(result) = input_binding_eval_bool(c, binding, state) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_0240, is_zoom_adapter, "FEUIInput_IsCamZoom"),
    (0x0018_0260, is_pan_adapter, "FEUIInput_IsCamPan"),
    (0x0018_0280, is_rotate_adapter, "FEUIInput_IsCamRotate"),
    (0x0018_02a0, get_zoom_adapter, "FEUIInput_GetCamZoom"),
    (0x0018_02c0, get_pan_adapter, "FEUIInput_GetCamPan"),
    (0x0018_02e0, get_rotate_adapter, "FEUIInput_GetCamRotate"),
    (0x0032_0c48, binding_bool_adapter, "InputBinding_EvalBool"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes};
    use fakes::{Map, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use ssx3_game_base::input::Input;

    const GATE: u32 = DATA + 0x3f220;
    const MAGIC: u32 = 0x6e13_0013;
    const BASE: u32 = DATA + 0x540000;
    const CALLS: u32 = BASE;
    const BYTES: u32 = BASE + 4;
    const UNWIND_AT: u32 = BASE + 8;
    const PRESERVE: u32 = BASE + 12;
    const MUTATE: u32 = BASE + 16;
    const REPEAT: u32 = BASE + 20;
    const RESULT: u32 = BASE + 24;
    const FIRST_RESULT: u32 = BASE + 32;
    const OUTCOME: u32 = BASE + 40;
    const UNWOUND_PC: u32 = BASE + 44;
    const ANSWER: u32 = BASE + 48;
    const FLOAT_ANSWER: u32 = BASE + 56;
    const BINDING_PAD: u32 = 0;
    const BINDING_MAP: u32 = 4;
    const OBJECT: u32 = BASE + 0x1000;
    const BINDING: u32 = BASE + 0x1800;
    const BINDING_TWO: u32 = BASE + 0x1900;
    const JOURNAL: u32 = BASE + 0x8000;
    const FIXTURE_END: u32 = DATA + 0x560000;
    const BINDING_BOOL: u32 = 0x0032_0c48;
    const BINDING_FLOAT: u32 = 0x0032_0bf0;
    const INPUT_MAP_FLOAT: u32 = 0x0032_0fa8;
    const ARGUMENTS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x8123_4567, u32::MAX][seed as usize % 3]) << 32)
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[u64]) -> u32 {
        let index = c.bus.read32(CALLS);
        let bytes = c.bus.read32(BYTES);
        let at = JOURNAL + bytes;
        let next = at + 8 + arguments.len() as u32 * 8;
        assert!(next <= FIXTURE_END, "journal exceeds this unit's fixture");
        c.bus.write32(CALLS, index + 1);
        c.bus.write32(BYTES, next - JOURNAL);
        c.bus.write32(at, target);
        c.bus.write32(at + 4, arguments.len() as u32);
        for (i, &argument) in arguments.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
        }
        index
    }

    fn answer(c: &mut Cpu, target: u32, index: u32, result: u64) {
        fakes::fake_call(c, target);
        if c.bus.read32(PRESERVE) == 0 {
            for (i, register) in ARGUMENTS.into_iter().enumerate() {
                c.g[register][0] =
                    fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ i as u64);
            }
            for i in 0..4 {
                c.f[12 + i] =
                    fakes::mix(u64::from(target) ^ u64::from(index) << 24 ^ i as u64) as u32;
            }
        }
        c.g[V0][0] = result;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn map_input(c: &mut Cpu, target: u32) {
        // The installed owners consume three word-sized inputs, not a3
        // or the incoming float lanes (the non-configured map methods).
        let arguments = [A0, A1, A2].map(|reg| u64::from(c.g[reg][0] as u32));
        let index = record(c, target, &arguments);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(OBJECT + INPUT_BINDING, BINDING_TWO);
            // The binding's words, typed when an input lives there (as the setters do).
            ssx3_game_base::input::with_input(c, BINDING_TWO, |i| {
                i.pad = 0x8000_0042;
                i.map = 0x8123_4560;
            });
        }
        let result = c.bus.read64(ANSWER);
        let float = c.bus.read32(FLOAT_ANSWER);
        answer(c, target, index, result);
        c.f[0] = float;
    }

    macro_rules! gated {
        ($name:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                ($body)(c);
            }
        };
    }

    gated!(
        map_bool,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { map_input(c, INPUT_MAP_BOOL) }
    );
    gated!(
        map_float,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { map_input(c, INPUT_MAP_FLOAT) }
    );
    gated!(
        old_bool_producer,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { ssx3_game_base::difftest::fakes::deleted_body(c) }
    );
    gated!(
        old_float_producer,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { ssx3_game_base::difftest::fakes::deleted_body(c) }
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for at in [CALLS, BYTES, MUTATE, REPEAT, OUTCOME, UNWOUND_PC] {
            c.bus.write32(at, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(PRESERVE, seed / 8 % 2);
        c.bus.write64(RESULT, 0);
        c.bus.write64(FIRST_RESULT, 0);
        c.bus.write64(
            ANSWER,
            [0, 1, 0x8000_0000_0000_0001, u64::MAX][seed as usize % 4],
        );
        c.bus.write32(
            FLOAT_ANSWER,
            [0, 0x8000_0000, 0x3f00_0000, 0xbf80_0000, 1, 0x7f7f_ffff][seed as usize % 6],
        );
        for (i, register) in ARGUMENTS.into_iter().enumerate() {
            c.g[register][0] = wide(seed + i as u32, 0x8123_0000 | seed << 4 | i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3e80_0000 ^ seed.rotate_left(9) ^ i as u32;
        }
        hook(0x0032_1108, map_bool, prev_cell(map_bool));
        hook(0x0032_0fa8, map_float, prev_cell(map_float));
        hook(0x0032_0c48, old_bool_producer, prev_cell(old_bool_producer));
        hook(
            0x0032_0bf0,
            old_float_producer,
            prev_cell(old_float_producer),
        );
    }

    fn call_map(_c: &mut Cpu, record: &[u64; 7]) -> Map {
        let target = record[0] as u32;
        if matches!(target, BINDING_BOOL | BINDING_FLOAT) {
            // These are composed real producers, not faked-away effects.
            return Map::Drop(0);
        }
        if !matches!(target, INPUT_MAP_BOOL | INPUT_MAP_FLOAT) {
            return Map::Keep;
        }
        // The map reads three words.
        let mut mapped = *record;
        mapped[4] = 0;
        for argument in &mut mapped[1..4] {
            *argument = u64::from(*argument as u32);
        }
        Map::As(mapped)
    }

    fn finish(c: &mut Cpu, ra: u64, float: bool, value: bool) {
        if c.pc == ra as u32 {
            c.bus.write32(OUTCOME, 1);
            if float {
                c.bus.write32(RESULT, c.f[0]);
            } else if value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWOUND_PC, c.pc);
        }
    }

    fn run_query(c: &mut Cpu, implementation: GuestFn, entry: u32, float: bool) {
        let (object, state, ra) = (c.g[A0][0], c.g[A1][0], c.g[RA][0]);
        implementation(c);
        if c.pc == ra as u32 && c.bus.read32(REPEAT) != 0 {
            c.bus.write64(
                FIRST_RESULT,
                if float { u64::from(c.f[0]) } else { c.g[V0][0] },
            );
            c.g[A0][0] = object;
            c.g[A1][0] = state;
            c.g[RA][0] = ra;
            c.pc = entry;
            implementation(c);
        }
        finish(c, ra, float, true);
    }

    macro_rules! query_test {
        ($test:ident, $new:ident, $entry:expr, $adapter:ident, $float:expr) => {
            fn $new(c: &mut Cpu) {
                run_query(c, $adapter, $entry, $float);
            }
            #[test]
            fn $test() {
                // Binding aliases input; distinct binding; live replacement on a
                // second call; preserving/clobbering callbacks; first/second-call
                // unwind; full result bits, including signed zero for floats.
                fakes::boundary_mapped(
                    $new,
                    96,
                    &|c, seed| {
                        setup(c, seed, $entry);
                        let binding = if seed % 3 == 0 { OBJECT } else { BINDING };
                        c.bus.write32(OBJECT + INPUT_BINDING, binding);
                        c.bus.write32(binding + BINDING_PAD, 0x8000_0040 | seed);
                        c.bus.write32(binding + BINDING_MAP, 0x8123_4500 | seed);
                        c.g[A0][0] = wide(seed, OBJECT);
                        c.bus.write32(REPEAT, u32::from(seed >= 24));
                        c.bus.write32(MUTATE, u32::from(seed >= 24));
                        if seed >= 48 {
                            c.bus.write32(UNWIND_AT, seed % 2);
                        }
                    },
                    call_map,
                    &[],
                );
            }
        };
    }

    query_test!(
        feui_input_is_cam_zoom_boundary,
        new_is_zoom,
        0x0018_0240,
        is_zoom_adapter,
        false
    );
    query_test!(
        feui_input_is_cam_pan_boundary,
        new_is_pan,
        0x0018_0260,
        is_pan_adapter,
        false
    );
    query_test!(
        feui_input_is_cam_rotate_boundary,
        new_is_rotate,
        0x0018_0280,
        is_rotate_adapter,
        false
    );
    query_test!(
        feui_input_get_cam_zoom_boundary,
        new_get_zoom,
        0x0018_02a0,
        get_zoom_adapter,
        true
    );
    query_test!(
        feui_input_get_cam_pan_boundary,
        new_get_pan,
        0x0018_02c0,
        get_pan_adapter,
        true
    );
    query_test!(
        feui_input_get_cam_rotate_boundary,
        new_get_rotate,
        0x0018_02e0,
        get_rotate_adapter,
        true
    );

    fn new_binding(c: &mut Cpu) {
        run_query(c, binding_bool_adapter, BINDING_BOOL, false);
    }

    #[test]
    fn input_binding_eval_bool_boundary() {
        // Null/high-bit pad/map words; wide states/results; first/second
        // map-call unwind; repeated evaluation after a live binding edit.
        fakes::boundary_mapped(
            new_binding,
            96,
            &|c, seed| {
                setup(c, seed, BINDING_BOOL);
                c.g[A0][0] = wide(seed, BINDING_TWO);
                c.g[A1][0] = wide(
                    seed / 3,
                    [0, 0x90, 0x8000_0091, u32::MAX][seed as usize % 4],
                );
                c.bus.write32(
                    BINDING_TWO + BINDING_PAD,
                    [0, 0x8000_0000, 0x7654_3210][seed as usize % 3],
                );
                c.bus.write32(
                    BINDING_TWO + BINDING_MAP,
                    [0x8000_0000, 0, 0x8123_4560][seed as usize % 3],
                );
                if seed % 2 == 1 {
                    // A live typed input holds the words; the guest words are stale.
                    c.object::<Input>(BINDING_TWO);
                    c.bus.write32(BINDING_TWO + BINDING_PAD, 0x1357_9bdf);
                    c.bus.write32(BINDING_TWO + BINDING_MAP, 0x2468_ace0);
                }
                c.bus.write32(REPEAT, u32::from(seed >= 24));
                c.bus.write32(MUTATE, u32::from(seed >= 24));
                if seed >= 48 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
            call_map,
            &[],
        );
    }
}

//! Root rotation of an animation controller, and the table entry of a layer's animation.

use crate::abi::{arg, arg64, farg};
use crate::call::{Flow, Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::read_anim;
use ssx3_game_base::object_calls::{call, enter};
use ssx3_game_base::scratch::lend;
use ssx3_game_util::math_sincos::sin_cos;

/// AnimController_GetLayerAnimEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_layer_anim_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311ae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_layer_anim_entry)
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
        let (controller, layer) = (x0, x1);
        enter(c, |c| {
            c.g[V0][0] = layer_anim_entry(c, controller, layer)?;
            Ok(())
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_RotateRoots called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rotate_roots(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311b48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rotate_roots)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (controller, angle) = (ssx3_ee_rt::cpu::sx(x0), ssx3_game_base::ps2f::FpuF32(f0));
        enter(c, |c| rotate_roots(c, controller, angle));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_1ae8,
        a_layer_anim_entry,
        "AnimController_GetLayerAnimEntry",
    ),
    (0x0031_1b48, a_rotate_roots, "AnimController_RotateRoots"),
];

const GET_TABLE_ENTRY: u32 = 0x0031_15c8;
const TRANSFORM_ROOTS: u32 = 0x0031_1bf0;

/// The animation of a layer that plays none.
const NO_ANIMATION: u32 = 0x1b6;

/// The point the roots turn about and the axis, both in the executable's data.
const PIVOT: u32 = 0x004f_f130;
const AXIS: u32 = 0x004f_f160;

const HALF: FpuF32 = FpuF32(0x3f00_0000);

/// The first word of the table entry of the animation a layer plays, or 0 if it plays none.
fn layer_anim_entry(c: &mut Cpu, controller: u32, layer: u32) -> Result<u64, Unwound> {
    let animation = if layer < 6 {
        read_anim(c, controller, |a| a.current_anim_id[layer as usize]) as u32
    } else {
        c.bus.read32(controller.wrapping_add(layer << 2))
    };
    if animation == NO_ANIMATION {
        return Ok(0);
    }
    let entry = gcall(c, GET_TABLE_ENTRY, [animation])?;
    Ok(c.lw(entry))
}

/// Turn every root bone by `-angle` about the root axis.
///
/// The transform (the pivot, then the rotation's vector part and its cosine) goes to the
/// callee by address: it is lent guest memory, at the bottom of the original's 0x80-byte frame.
fn rotate_roots(c: &mut Cpu, controller: u64, angle: FpuF32) -> Flow {
    let pivot = c.bus.read128(PIVOT);
    let (sine, cosine) = sin_cos(-angle * HALF);
    let axis = [0, 4, 8].map(|lane| FpuF32(c.bus.read32(AXIS + lane)));
    lend(c, 0x80, |c, at| {
        c.bus.write128(at, pivot);
        for (lane, axis) in (0..).step_by(4).zip(axis) {
            c.sw(at.wrapping_add(0x10 + lane), (sine * axis).0 as u64);
        }
        c.sw(at.wrapping_add(0x1c), cosine.0 as u64);
        call(c, TRANSFORM_ROOTS, &[controller, sx(at)])?;
        Ok(())
    })
}

fn a_layer_anim_entry(c: &mut Cpu) {
    let (controller, layer) = (arg(c, 0), arg(c, 1));
    enter(c, |c| {
        c.g[V0][0] = layer_anim_entry(c, controller, layer)?;
        Ok(())
    });
}

fn a_rotate_roots(c: &mut Cpu) {
    let (controller, angle) = (arg64(c, 0), farg(c, 0));
    enter(c, |c| rotate_roots(c, controller, angle));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{Map, fall_back, hook};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};
    use ssx3_game_util::math_sincos::{HALF_PI, SIN_POLY, TWO_OVER_PI};

    const CONTROLLER: u32 = BASE + 0x1000;
    const ENTRY: u32 = BASE + 0x1100;
    const TRANSFORM: u32 = BASE + 0x1200;

    scripted_callees! { arm:
        fake table_entry = s10::OVERRIDE_003115C8, f_003115c8__generated;
    }

    /// Keep a copy of the transform, which is on the stack and so out of the comparison.
    fn transform_roots(c: &mut Cpu) {
        if !gated(c, GATE) {
            return fall_back(c);
        }
        let from = c.g[A1][0] as u32;
        for i in 0..8 {
            let v = c.bus.read32(from + 4 * i);
            put(c, TRANSFORM + 4 * i, v);
        }
        let target = c.pc;
        faked(c, target);
    }

    fn arm_transform() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_1bf0, transform_roots);
        });
    }

    journaled!(
        old_entry,
        new_entry,
        s10::f_00311ae8__generated,
        a_layer_anim_entry,
        V0
    );
    journaled!(
        old_rotate,
        new_rotate,
        s10::f_00311b48__generated,
        a_rotate_roots,
        Nothing
    );

    #[test]
    fn layer_anim_entry_boundary() {
        compare(new_entry, 160, (1, 0), &[], &|c, seed| {
            arm();
            let mut r = machine(c, GATE, seed, 0x0031_1ae8, 1);
            let layer = r.next_u32() % 6;
            for i in 0..6 {
                let animation = [NO_ANIMATION, 0, 0x1b5, 0x1b7, 0x8000_01b6, 0x1_01b6]
                    [r.next_u32() as usize % 6];
                put(c, CONTROLLER + 4 * i, animation);
            }
            let first = [0, 7, 0x8000_0001][r.next_u32() as usize % 3];
            put(c, ENTRY, first);
            answer(c, 0, ENTRY as u64);
            c.g[A0][0] = CONTROLLER as u64;
            c.g[A1][0] = layer as u64 | (seed as u64) << 32;
        });
    }

    /// The sine and cosine are worked out in Rust here, so that call leaves the log. The
    /// original's leaves its scratch in `f12` at the next call, which does not read it.
    fn folded(_: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] as u32 {
            0x0031_be50 => Map::Drop(0),
            TRANSFORM_ROOTS => {
                let mut call = *call;
                call[5] = 0;
                call[6] = 0;
                Map::As(call)
            }
            _ => Map::Keep,
        }
    }

    /// Angles in every quarter turn, both signs, large, tiny and out of range.
    #[test]
    fn rotate_roots_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            arm_transform();
            let mut r = machine(c, GATE, seed, 0x0031_1b48, 1);
            // The constants the original's sine and cosine load.
            let series = [TWO_OVER_PI, HALF_PI].into_iter().chain(SIN_POLY);
            for (at, v) in (0x004a_0230..).step_by(4).zip(series) {
                put(c, at, v.0);
            }
            for i in 0..4 {
                let (pivot, axis) = (r.f32(90.0), r.f32(1.0));
                put(c, PIVOT + 4 * i, pivot);
                put(c, AXIS + 4 * i, axis);
            }
            c.g[A0][0] = CONTROLLER as u64 | (seed as u64) << 32;
            c.f[12] = match seed % 5 {
                0 => r.edge_f32(),
                1 => r.f32(1000.0),
                _ => r.f32(7.0),
            };
        };
        compare_mapped(new_rotate, 400, (1, 0), &[], &setup, folded);
    }
}

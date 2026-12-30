//! `cGameViewMan`'s per-view camera update and readiness check: plain loops over the typed view
//! manager (`ssx3_game_base::view_man`). The cameras' vtable words stay guest words.

use crate::abi;
use crate::call::{Flow, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{
    reg::{RA, V0},
    sx,
};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::GameCamera;
use ssx3_game_base::view_man::{view_camera, view_count};

/// `GameCamera`'s vtable word (guest).
const CAMERA_VTABLE: u32 = 0x90;
/// The vtable slot of the camera's per-frame update (`+0x18`).
const UPDATE_SLOT: u32 = 3;

/// The loop test of both methods: the index and the count compared as sign-extended words,
/// unsigned (`sltu`).
fn below(i: u32, count: u32) -> bool {
    sx(i) < sx(count)
}

/// `cGameViewMan::updateAll` (0x0022e840): call every view camera's update (vtable slot 3, with
/// the adjusted `this` and the camera itself in `a1`, as the original leaves it). The view count
/// and the next camera are read again after each update, which can change both.
fn update_cameras(c: &mut Cpu, manager: u32) -> Flow {
    let mut i = 0u32;
    while below(i, view_count(c, manager)) {
        let camera = view_camera(c, manager, i);
        gvcall(c, camera, CAMERA_VTABLE, UPDATE_SLOT, &[camera])?;
        i = i.wrapping_add(1);
    }
    Ok(())
}

/// The original leaves its last loop test (0) in `v0`.
fn a_update_cameras(c: &mut Cpu) {
    let manager = abi::arg(c, 0);
    let ra = abi::reg(c, RA);
    if update_cameras(c, manager).is_ok() {
        abi::set_reg(c, V0, 0);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

/// `cGameViewMan::isStreamReady` (0x0022e920): whether every view camera's stream is ready. The
/// count is read once.
fn all_views_ready(c: &mut Cpu, manager: u32) -> bool {
    let count = view_count(c, manager);
    let mut i = 0u32;
    while below(i, count) {
        let camera = view_camera(c, manager, i);
        if c.read_object::<GameCamera, _>(camera, |k| k.stream_ready) == 0 {
            return false;
        }
        i = i.wrapping_add(1);
    }
    true
}

fn a_all_views_ready(c: &mut Cpu) {
    adapt(c, e_all_views_ready)
}

fn e_all_views_ready(c: &mut Cpu, a: &Args) -> Done {
    let manager = a.w(0);
    let ready = all_views_ready(c, manager);
    abi::set_reg(c, V0, u64::from(ready));
    Ok(Out::VOID)
}

/// GameViewMan_AllViewsReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_all_views_ready(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e920;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_all_views_ready)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let manager = x0;
        let ready = all_views_ready(c, manager);
        abi::set_reg(c, V0, u64::from(ready));
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameViewMan_UpdateCameras called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_cameras(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e840;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_cameras)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let manager = x0;
        let ra = abi::reg(c, RA);
        if update_cameras(c, manager).is_ok() {
            abi::set_reg(c, V0, 0);
            abi::set_reg(c, RA, ra);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_e840, a_update_cameras, "GameViewMan_UpdateCameras"),
    (0x0022_e920, a_all_views_ready, "GameViewMan_AllViewsReady"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA as CALLER, adopt_stale, elf_image, fakes, store32};

    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V1};
    use ssx3_game_base::view_man::GameViewMan;

    const GATE: u32 = DATA + 0x6e_0000;
    const MAGIC: u32 = 0x22e8_4038;
    const SHAPE: u32 = GATE + 4;
    const CALLS: u32 = GATE + 8;
    const EXPECT_CALLS: u32 = GATE + 12;
    const STOP: u32 = GATE + 24;
    const EARLY: u32 = GATE + 28;
    const KEEP: u32 = GATE + 32;
    const MANAGER: u32 = GATE + 0x100;
    const CAMERA: u32 = GATE + 0x400;
    const ALTERNATE: u32 = CAMERA + 0x600;
    const CALL_LOG: u32 = GATE + 0x3000;
    const RESULT: u32 = GATE + 0x5000;

    const GAME_TABLE: u32 = 0x0045_b888;
    const BASE_TABLE: u32 = 0x0045_b8b0;
    const GAME_UPDATE: u32 = 0x0015_df98;
    const BASE_UPDATE: u32 = 0x0016_8060;

    /// The methods' outcome: where they returned to, and the `v0` of a normal return (their
    /// register and stack leftovers are not outputs).
    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        let stop = c.bus.read32(STOP);
        if stop == 0 {
            assert_eq!(c.pc, CALLER);
            c.bus.write64(RESULT, abi::reg(c, V0));
        } else {
            assert_eq!(c.pc, 0xdead_0000 + stop * 16);
        }
        c.bus.write32(RESULT + 8, c.pc);
        assert_eq!(c.bus.read32(CALLS), c.bus.read32(EXPECT_CALLS));
    }

    /// The camera update. It logs the lanes it is given (the adjusted `this` and the camera in
    /// `a1`, whole registers) and changes the manager, a camera or a table in some shapes.
    fn fake_update(c: &mut Cpu, target: u32) {
        assert_eq!(c.pc, target);
        let n = c.bus.read32(CALLS);
        assert!(n < 3);
        let call = n + 1;
        c.bus.write32(CALLS, call);
        c.bus.write64(CALL_LOG + n * 0x10, abi::reg(c, A0));
        c.bus.write64(CALL_LOG + n * 0x10 + 8, abi::reg(c, A1));
        let stop = c.bus.read32(STOP) == call;
        if !stop || c.bus.read32(EARLY) == 0 {
            let camera = abi::arg(c, 1);
            c.bus.write32(camera + 0xb4, 0x17_0000 + call);
            match (call, c.bus.read32(SHAPE)) {
                (1, 4 | 14) => store32(c, MANAGER + 0x10, 1),
                (1, 5) => {
                    store32(c, MANAGER + 0x10, 3);
                    store32(c, MANAGER + 8, ALTERNATE);
                }
                (1, 6) => store32(c, MANAGER + 0x10, 2),
                (1, 7) => store32(c, MANAGER + 8, ALTERNATE),
                (2, 8) => store32(c, MANAGER + 0xc, ALTERNATE),
                (1, 9) => c.bus.write32(CAMERA + 0x200 + 0x90, GAME_TABLE),
                (1, 10) => c.bus.write32(camera + 0x90, BASE_TABLE),
                (2, 11) => store32(c, MANAGER + 0x10, 2),
                (1, 12) => store32(c, MANAGER + 0x10, 0x8000_0000),
                (3, 12) => store32(c, MANAGER + 0x10, 0),
                _ => {}
            }
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                abi::set_reg(
                    c,
                    reg,
                    0x6ade_0000_0000_0000 | (u64::from(call) << 16) | i as u64,
                );
            }
            for f in [0, 12, 13, 14, 15, 16, 17, 18, 19] {
                c.f[f] = 0x3f00_0000 + call * 0x1000 + f as u32;
            }
            if c.bus.read32(KEEP) == 0 {
                abi::set_reg(c, V0, 0x8000_0000_0000_9876 + u64::from(call));
                abi::set_reg(c, V1, 0xcdef_4321_0000_0000 + u64::from(call));
            }
        }
        if stop {
            c.pc = 0xdead_0000 + call * 16;
        } else {
            abi::ret(c);
        }
    }

    fn game_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_update(c, GAME_UPDATE);
    }

    fn base_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_update(c, BASE_UPDATE);
    }

    /// A manager with `count` views and three cameras (the third in the `gf_state` word, which a
    /// count past two reaches).
    fn views(c: &mut Cpu, entry: u32, seed: u32, shape: u32, count: u32) {
        fakes::machine(c, seed, entry.into(), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xace0_1234_0000_0000;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SHAPE, shape);
        abi::set_reg(c, A0, 0xcafe_9876_0000_0000 | u64::from(MANAGER));
        c.bus.write32(MANAGER + 0x10, count);
        for i in 0..3 {
            let camera = CAMERA + 0x200 * i;
            c.bus.write32(MANAGER + 4 + 4 * i, camera);
            let table = if i == 1 { BASE_TABLE } else { GAME_TABLE };
            c.bus.write32(camera + 0x90, table);
            c.bus.write32(camera + 0xb4, 0x8000_0100 + i);
        }
        c.bus.write32(ALTERNATE + 0x90, BASE_TABLE);
        c.bus.write32(ALTERNATE + 0xb4, 0);
    }

    /// GameCamera's and CameraBase's own update slots as the game has them (no receiver
    /// adjustment) over the game image for the first shape: the synthetic image has hash words
    /// there, so the fixture writes them. Other shapes exercise signed receiver adjustments too.
    fn tables(c: &mut Cpu, shape: u32) {
        if shape == 0 {
            elf_image(c);
        }
        for (table, target, delta) in [
            (GAME_TABLE, GAME_UPDATE, -8_i16),
            (BASE_TABLE, BASE_UPDATE, 12),
        ] {
            let delta = if shape == 0 { 0 } else { delta };
            c.bus.write16(table + 0x18, delta as u16);
            c.bus.write32(table + 0x1c, target);
        }
    }

    /// Shapes: initial count and the calls once the updates have changed what they change (see
    /// `fake_update`). Every case runs twice, the second time over a live typed manager.
    #[test]
    fn game_view_man_update_cameras_boundary() {
        fakes::hook(0x0015_df98, game_update);
        fakes::hook(0x0016_8060, base_update);

        let shapes: [(u32, u32); 15] = [
            (3, 3),
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 1),           // shrink inside the first update
            (1, 3),           // grow and replace the next camera inside the first update
            (3, 2),           // lower the count to two inside the first update
            (3, 3),           // replace the next camera after its slot
            (3, 3),           // replace the third camera (the `gf_state` word) in the second
            (3, 3),           // change the next camera's table before it is read
            (3, 3),           // one camera twice, now with a different table
            (0x8000_0001, 2), // sign-extended count, matched after the second update
            (3, 3),           // a count with the sign bit, then zero
            (2, 2),           // sign-extended receiver and vtable
            (0x1_0000, 1),    // a nonzero count with a zero low half, then shrink
        ];
        let cases: Vec<_> = shapes
            .into_iter()
            .enumerate()
            .flat_map(|(shape, (count, calls))| {
                let variants = if calls == 0 { 1 } else { 2 + 3 * calls };
                (0..variants).map(move |variant| (shape as u32, count, calls, variant))
            })
            .flat_map(|case| [false, true].map(move |typed| (case, typed)))
            .collect();
        fakes::boundary_mapped(
            |c| run(c, a_update_cameras),
            cases.len() as u32,
            &|c, seed| {
                let ((shape, count, calls, variant), typed) = cases[seed as usize];
                views(c, 0x0022_e840, seed, shape, count);
                tables(c, shape);
                if shape == 10 {
                    c.bus.write32(MANAGER + 12, CAMERA);
                }
                if shape == 13 {
                    c.bus.write32(MANAGER + 4, CAMERA | 0x8000_0000);
                    c.bus.write32(CAMERA + 0x90, GAME_TABLE | 0xa000_0000);
                }
                // Return normally with or without a result, then unwind
                // before and after the work of every update in turn.
                let expected = if variant < 2 {
                    calls
                } else {
                    let stop = 1 + (variant - 2) / 3;
                    c.bus.write32(STOP, stop);
                    c.bus.write32(EARLY, u32::from(variant % 3 == 2));
                    stop
                };
                c.bus.write32(KEEP, u32::from(variant % 3 == 1));
                c.bus.write32(EXPECT_CALLS, expected);
                if typed {
                    adopt_stale::<GameViewMan>(c, MANAGER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Count and first unready camera (one-based, or zero for none); the last shape puts the
    /// manager and a camera in the direct-mapped segment. Every shape but that one runs again
    /// over a live typed manager.
    #[test]
    fn game_view_man_all_views_ready_boundary() {
        const DIRECT: usize = 8;
        let shapes: [(u32, u32); 9] = [
            (3, 0),
            (0, 0),
            (1, 0),
            (2, 2),
            (3, 1),
            (3, 3),
            (2, 1),
            (0x8000_0001, 2), // unsigned comparison, bounded by a clear flag
            (3, 0),           // DIRECT
        ];
        let cases: Vec<_> = (0..shapes.len())
            .flat_map(|shape| [false, true].map(move |typed| (shape, typed)))
            .filter(|&(shape, typed)| !(typed && shape == DIRECT))
            .collect();
        fakes::boundary_mapped(
            |c| run(c, a_all_views_ready),
            cases.len() as u32,
            &|c, seed| {
                let (shape, typed) = cases[seed as usize];
                let (count, failed) = shapes[shape];
                views(c, 0x0022_e920, seed, shape as u32, count);
                if failed != 0 {
                    c.bus.write32(CAMERA + 0x200 * (failed - 1) + 0xb4, 0);
                }
                if shape == DIRECT {
                    abi::set_word(c, A0, 0x8000_0000 | MANAGER);
                    c.bus.write32(MANAGER + 8, 0xa000_0000 | CAMERA);
                }
                if typed {
                    adopt_stale::<GameViewMan>(c, MANAGER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}

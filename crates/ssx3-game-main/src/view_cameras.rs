//! GameViewMan's per-view camera update and readiness checks. Both loops
//! deliver events at a back edge and continue with the scheduler's registers.

use crate::abi;
use crate::call::{Flow, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{
    reg::{A0, A1, A2, RA, S0, S1, S2, SP, V0, V1},
    sx,
};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameCamera;

const CAMERAS: u32 = 4;
const CAMERA_COUNT: u32 = 0x10;
const CAMERA_VTABLE: u32 = 0x90;
const UPDATE: u32 = 0x18;

/// The pointers and counters advance with 32-bit additions. The loop test
/// compares the resulting sign-extended values as unsigned 64-bit integers.
struct Views {
    slot: u64,
    index: u64,
}

impl Views {
    fn first(manager: u64) -> Self {
        Self {
            slot: abi::addu(manager, u64::from(CAMERAS)),
            index: 0,
        }
    }

    fn camera(&self, c: &mut Cpu) -> u64 {
        Addr(self.slot as u32).lw(c)
    }
}

/// Update takes the adjusted receiver in a0 and the original pointer in a1.
/// A non-returning method leaves the cursor advanced to the following view.
fn update_camera(c: &mut Cpu, manager: u64, next: &Views, camera: u64) -> Flow {
    let table = Addr(camera as u32).off(CAMERA_VTABLE).lw(c);
    let method = VSlot::read(c, table, UPDATE);
    abi::set_reg(c, S0, next.slot);
    abi::set_reg(c, S1, next.index);
    abi::set_reg(c, S2, manager);
    abi::set_reg(c, V0, table);
    abi::set_reg(c, V1, method.func);
    abi::set_reg(c, A0, method.this(camera));
    abi::set_reg(c, A1, camera);
    call_ptr(c, method.func as u32, 0x0022_e88c)
}

fn update_cameras(c: &mut Cpu, mut manager: u64) -> Flow {
    if Addr(manager as u32).off(CAMERA_COUNT).lw(c) == 0 {
        abi::set_reg(c, V0, 0);
        return Ok(());
    }
    let mut views = Views::first(manager);
    let mut camera = views.camera(c);
    loop {
        views.index = abi::addu(views.index, 1);
        views.slot = abi::addu(views.slot, 4);
        update_camera(c, manager, &views, camera)?;
        // A callback can change both the count and the next camera.
        let count = Addr(manager as u32).off(CAMERA_COUNT).lw(c);
        let more = views.index < count;
        abi::set_reg(c, V0, u64::from(more));
        if !more {
            return Ok(());
        }
        // The delay slot fetches the next pointer *before* the event.
        camera = views.camera(c);
        if event_due(c) {
            abi::set_reg(c, A1, camera);
            deliver_event_here(c, 0x0022_e870);
            views.slot = abi::reg(c, S0);
            views.index = abi::reg(c, S1);
            manager = abi::reg(c, S2);
            camera = abi::reg(c, A1);
        }
    }
}

fn a_update_cameras(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    let sp = abi::r32(c, SP);
    let ra = abi::reg(c, RA);
    let caller = [S0, S1, S2].map(|reg| abi::gpr128(c, reg));
    abi::set_word(c, SP, sp.wrapping_sub(0x40));
    if update_cameras(c, manager).is_ok() {
        for (reg, value) in [S0, S1, S2].into_iter().zip(caller) {
            abi::set_gpr128(c, reg, value);
        }
        abi::set_word(c, SP, sp);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

/// This loop takes its count once. On failure the slot still points at the
/// camera whose flag was clear, while the index already counts that camera.
fn all_views_ready(c: &mut Cpu, manager: u64) -> bool {
    let mut count = Addr(manager as u32).off(CAMERA_COUNT).lw(c);
    if count == 0 {
        abi::set_reg(c, V1, count);
        abi::set_reg(c, A1, 0);
        return true;
    }
    let mut views = Views::first(manager);
    loop {
        let camera = Addr(views.camera(c) as u32);
        let ready = sx(c.read_object::<GameCamera, _>(camera.0, |k| k.stream_ready) as u32);
        views.index = abi::addu(views.index, 1);
        abi::set_reg(c, V1, ready);
        abi::set_reg(c, A1, views.index);
        abi::set_reg(c, A2, count);
        if ready == 0 {
            abi::set_reg(c, A0, views.slot);
            return false;
        }
        views.slot = abi::addu(views.slot, 4);
        abi::set_reg(c, A0, views.slot);
        if views.index >= count {
            return true;
        }
        if event_due(c) {
            abi::set_reg(c, V0, 1);
            deliver_event_here(c, 0x0022_e938);
            views.slot = abi::reg(c, A0);
            views.index = abi::reg(c, A1);
            count = abi::reg(c, A2);
        }
    }
}

fn a_all_views_ready(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    let ready = all_views_ready(c, manager);
    abi::set_reg(c, V0, u64::from(ready));
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_e840, a_update_cameras, "GameViewMan_UpdateCameras"),
    (0x0022_e920, a_all_views_ready, "GameViewMan_AllViewsReady"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA as CALLER, elf_image, fakes, put_vec};
    use crate::ssx3_ee::{s01, s02, s05};
    use ssx3_ee_rt::cpu::reg::{A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x6e_0000;
    const MAGIC: u32 = 0x22e8_4038;
    const SHAPE: u32 = GATE + 4;
    const CALLS: u32 = GATE + 8;
    const EXPECT_CALLS: u32 = GATE + 12;
    const EVENTS: u32 = GATE + 16;
    const EXPECT_EVENTS: u32 = GATE + 20;
    const STOP: u32 = GATE + 24;
    const EARLY: u32 = GATE + 28;
    const KEEP: u32 = GATE + 32;
    const MANAGER: u32 = GATE + 0x100;
    const OTHER: u32 = GATE + 0x200;
    const CAMERA: u32 = GATE + 0x400;
    const ALTERNATE: u32 = CAMERA + 0x600;
    const EVENT_LOG: u32 = GATE + 0x1000;
    const CALL_LOG: u32 = GATE + 0x3000;
    const RESULT: u32 = GATE + 0x5000;

    const GAME_TABLE: u32 = 0x0045_b888;
    const BASE_TABLE: u32 = 0x0045_b8b0;
    const GAME_UPDATE: u32 = 0x0015_df98;
    const BASE_UPDATE: u32 = 0x0016_8060;

    fn journal(c: &mut Cpu, at: u32) {
        for i in 0..32 {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, i));
            c.bus.write32(at + 0x200 + 4 * i as u32, c.f[i]);
            let vf = c.vu0().vf(i);
            put_vec(c, at + 0x300 + 16 * i as u32, vf);
        }
        c.bus.write32(at + 0x280, c.pc);
        c.bus.write32(at + 0x284, c.fcr31);
        let acc = c.vu0().acc();
        put_vec(c, at + 0x500, acc);
        for vi in (1..=23).chain([27]) {
            let value = c.vu0().read_ctrl(vi);
            c.bus.write32(at + 0x510 + 4 * vi, value);
        }
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        let stop = c.bus.read32(STOP);
        if stop == 0 {
            assert_eq!(c.pc, CALLER);
        } else {
            assert_eq!(c.pc, 0xdead_0000 + stop * 16);
        }
        assert_eq!(c.bus.read32(CALLS), c.bus.read32(EXPECT_CALLS));
        assert_eq!(c.bus.read32(EVENTS), c.bus.read32(EXPECT_EVENTS));
        journal(c, RESULT);
    }

    /// Both loops ignore an unwind request here. Change one live value at
    /// the first back edge, or just change memory under an already read value.
    fn event(c: &mut Cpu) -> bool {
        let n = c.bus.read32(EVENTS);
        assert!(n < 3);
        c.bus.write32(EVENTS, n + 1);
        journal(c, EVENT_LOG + n * 0x600);
        let shape = c.bus.read32(SHAPE);
        if n == 0 {
            match (c.pc, shape) {
                (0x0022_e870, 6) => abi::set_word(c, S2, OTHER),
                (0x0022_e870, 7) => abi::set_word(c, S0, OTHER + 8),
                (0x0022_e870, 8) => abi::set_word(c, S1, 0x7fff_ffff),
                (0x0022_e870, 9) => {
                    abi::set_reg(c, A1, 0x1234_5678_0000_0000 | u64::from(ALTERNATE))
                }
                (0x0022_e870, 11) => abi::set_word(c, S1, 0x8000_0000),
                (0x0022_e870, 12) => c.bus.write32(MANAGER + 8, ALTERNATE),
                (0x0022_e938, 6) => {
                    abi::set_reg(c, A0, 0xabed_0123_0000_0000 | u64::from(OTHER + 8))
                }
                (0x0022_e938, 7) => abi::set_word(c, A1, 0x7fff_ffff),
                (0x0022_e938, 8) => abi::set_word(c, A2, 2),
                (0x0022_e938, 9) => abi::set_reg(c, A2, 0x1_0000_0002),
                (0x0022_e938, 10) => c.bus.write32(MANAGER + 0x10, 1),
                (0x0022_e870 | 0x0022_e938, _) => {}
                _ => panic!("unexpected loop head {:#x}", c.pc),
            }
        }
        true
    }

    fn fake_update(c: &mut Cpu, target: u32) {
        assert_eq!(c.pc, target);
        let n = c.bus.read32(CALLS);
        assert!(n < 3);
        let call = n + 1;
        c.bus.write32(CALLS, call);
        journal(c, CALL_LOG + n * 0x600);
        let stop = c.bus.read32(STOP) == call;
        if !stop || c.bus.read32(EARLY) == 0 {
            let camera = abi::arg(c, 1);
            c.bus.write32(camera + 0xb4, 0x17_0000 + call);
            if call == 1 {
                match c.bus.read32(SHAPE) {
                    4 | 14 => c.bus.write32(MANAGER + 0x10, 1),
                    5 => {
                        c.bus.write32(MANAGER + 0x10, 3);
                        c.bus.write32(MANAGER + 8, ALTERNATE);
                    }
                    10 => c.bus.write32(camera + 0x90, BASE_TABLE),
                    _ => {}
                }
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
            return fakes::fall_back(c, fakes::prev_cell(game_update), s01::f_0015df98__generated);
        }
        fake_update(c, GAME_UPDATE);
    }

    fn base_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(base_update), s02::f_00168060__generated);
        }
        fake_update(c, BASE_UPDATE);
    }

    fn views(c: &mut Cpu, entry: u32, seed: u32, shape: u32, count: u32) {
        let mut rng = fakes::machine(c, seed, entry.into(), 0);
        c.pc = entry;
        c.hooks.event = event;
        c.next_event = 0;
        c.g[RA][0] |= 0xace0_1234_0000_0000;
        for i in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(i, rng.next_u32());
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SHAPE, shape);
        abi::set_reg(c, A0, 0xcafe_9876_0000_0000 | u64::from(MANAGER));
        c.bus.write32(MANAGER + 0x10, count);
        c.bus.write32(OTHER + 0x10, 2);
        for i in 0..3 {
            let camera = CAMERA + 0x200 * i;
            c.bus.write32(MANAGER + 4 + 4 * i, camera);
            c.bus.write32(OTHER + 4 + 4 * i, ALTERNATE);
            let table = if i == 1 { BASE_TABLE } else { GAME_TABLE };
            c.bus.write32(camera + 0x90, table);
            c.bus.write32(camera + 0xb4, 0x8000_0100 + i);
        }
        c.bus.write32(ALTERNATE + 0x90, BASE_TABLE);
        c.bus.write32(ALTERNATE + 0xb4, 0);
    }

    /// Keep both GameCamera and CameraBase's own slots for the first
    /// shape. Other shapes exercise signed receiver adjustments too.
    fn tables(c: &mut Cpu, shape: u32) {
        if shape == 0 {
            elf_image(c);
        }
        for (table, target, delta) in [
            (GAME_TABLE, GAME_UPDATE, -8_i16),
            (BASE_TABLE, BASE_UPDATE, 12),
        ] {
            if shape == 0 {
                assert_eq!(c.bus.read16(table + 0x18), 0);
                assert_eq!(c.bus.read32(table + 0x1c), target);
            } else {
                c.bus.write16(table + 0x18, delta as u16);
                c.bus.write32(table + 0x1c, target);
            }
        }
    }

    #[test]
    fn game_view_man_update_cameras_boundary() {
        fakes::hook(
            addr_of_mut!(s01::OVERRIDE_0015DF98),
            game_update,
            fakes::prev_cell(game_update),
        );
        fakes::hook(
            addr_of_mut!(s02::OVERRIDE_00168060),
            base_update,
            fakes::prev_cell(base_update),
        );

        // Initial count and calls after callbacks or events have run.
        let shapes: [(u32, u32); 15] = [
            (3, 3),
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 1),
            (1, 3), // shrink and grow inside the first callback
            (3, 2),
            (3, 3),
            (3, 2),
            (3, 3),           // manager, slot, index, camera
            (3, 3),           // one camera twice, now with a different table
            (0x8000_0001, 2), // sign-extended count, matched on the second iteration
            (3, 3),           // event changes the slot after its pointer was loaded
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
            .collect();
        fakes::boundary_mapped(
            |c| run(c, s05::f_0022e840__generated),
            |c| run(c, a_update_cameras),
            cases.len() as u32,
            &|c, seed| {
                let (shape, count, calls, variant) = cases[seed as usize];
                views(c, 0x0022_e840, seed, shape, count);
                tables(c, shape);
                if shape == 10 {
                    c.bus.write32(MANAGER + 12, CAMERA);
                    c.next_event = u64::MAX;
                }
                if shape == 13 {
                    c.bus.write32(MANAGER + 4, CAMERA | 0x8000_0000);
                    c.bus.write32(CAMERA + 0x90, GAME_TABLE | 0xa000_0000);
                }
                // Return normally with or without a result, then unwind
                // before and after the work of every callback in turn.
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
                let events = if shape == 10 {
                    0
                } else {
                    expected.saturating_sub(1)
                };
                c.bus.write32(EXPECT_EVENTS, events);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn game_view_man_all_views_ready_boundary() {
        // Count, first unready camera (one-based or zero), back edges taken.
        let shapes: [(u32, u32, u32); 14] = [
            (3, 0, 2),
            (0, 0, 0),
            (1, 0, 0),
            (2, 2, 1),
            (3, 1, 0),
            (3, 3, 2),
            (3, 0, 1),           // redirected to an unready view
            (3, 0, 1),           // index crosses the sign bit
            (3, 0, 1),           // count lowered in a2
            (3, 3, 2),           // wide count in a2
            (3, 0, 2),           // changed count in memory is ignored
            (0x8000_0001, 2, 1), // unsigned comparison, bounded by a clear flag
            (3, 0, 0),           // no event due
            (3, 0, 2),           // camera and manager in the direct-mapped segment
        ];
        fakes::boundary_mapped(
            |c| run(c, s05::f_0022e920__generated),
            |c| run(c, a_all_views_ready),
            shapes.len() as u32,
            &|c, seed| {
                let (count, failed, events) = shapes[seed as usize];
                views(c, 0x0022_e920, seed, seed, count);
                if failed != 0 {
                    c.bus.write32(CAMERA + 0x200 * (failed - 1) + 0xb4, 0);
                }
                if seed == 12 {
                    c.next_event = u64::MAX;
                }
                if seed == 13 {
                    abi::set_word(c, A0, 0x8000_0000 | MANAGER);
                    c.bus.write32(MANAGER + 8, 0xa000_0000 | CAMERA);
                }
                c.bus.write32(EXPECT_EVENTS, events);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

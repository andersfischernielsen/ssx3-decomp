//! The graphics manager's scissor rectangle and viewport, given as floats.

use crate::abi;
use crate::call::{Flow, VSlot, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::view_man::view_rect_at;

const MANAGER_VTABLE: u32 = 0x10d8;
const SCREEN_WIDTH: u32 = 0x50;
const SCREEN_HEIGHT: u32 = 0x58;
const SET_VIEWPORT: u32 = 0xb8;
/// Scissor x, y, width and height as halfwords.
const SCISSOR: u32 = 0x5900;

/// Run `body` on a stack frame of `size` bytes and return to the caller. If a
/// callee unwinds, the frame and return address stay as they were at the call.
fn with_frame(c: &mut Cpu, size: u32, body: impl FnOnce(&mut Cpu) -> Flow) {
    let sp = abi::r32(c, SP);
    let ra = abi::reg(c, RA);
    abi::set_word(c, SP, sp.wrapping_sub(size));
    if body(c).is_ok() {
        abi::set_word(c, SP, sp);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

/// Ask the manager for a screen dimension. The result is left in v0.
fn screen_size(c: &mut Cpu, manager: u64, slot: u32, resume: u32) -> Flow {
    let table = Addr(manager as u32).off(MANAGER_VTABLE).lw(c);
    let getter = VSlot::read(c, table, slot);
    abi::set_reg(c, V0, getter.func);
    abi::set_reg(c, V1, table);
    abi::set_reg(c, A0, getter.this(manager));
    call_ptr(c, getter.func as u32, resume)
}

/// Move a negative origin to zero and take what was cut off the size.
fn clip_origin(c: &mut Cpu, origin: FpuF32, size: FpuF32) -> (FpuF32, FpuF32) {
    if abi::c_lt_s(c, origin, FpuF32::ZERO) {
        (FpuF32::ZERO, size + origin)
    } else {
        (origin, size)
    }
}

/// `a` if it is smaller as a signed 64-bit value, else `b`.
fn smaller(a: u64, b: u64) -> u64 {
    if abi::slt(a, b) != 0 { a } else { b }
}

/// Clamp the rectangle to the screen and store it. The origin stays on the last
/// row and column, and the size ends at the screen edge or at zero.
fn set_scissor(c: &mut Cpu, manager: u64, rect: [FpuF32; 4]) -> Flow {
    let [x, y, width, height] = rect;
    screen_size(c, manager, SCREEN_WIDTH, 0x0037_6980)?;
    let screen_width = abi::reg(c, V0);
    screen_size(c, manager, SCREEN_HEIGHT, 0x0037_6998)?;
    let screen_height = abi::reg(c, V0);

    let (x, width) = clip_origin(c, x, width);
    let (y, height) = clip_origin(c, y, height);
    let [x, y, width, height] = [x, y, width, height].map(|v| sx(v.to_i32() as u32));

    let scissor = Addr(manager as u32).off(SCISSOR);
    let left = smaller(x, abi::subu(screen_width, 1));
    let top = smaller(y, abi::subu(screen_height, 1));
    scissor.sh(c, left);
    scissor.off(2).sh(c, top);

    let room = abi::subu(screen_width, left & 0xffff);
    let clamped_width = if (width as i64) < 0 {
        0
    } else {
        smaller(room, width)
    };
    let stored_top = scissor.off(2).lhu(c);
    scissor.off(4).sh(c, clamped_width);

    let room = abi::subu(screen_height, stored_top);
    let (clamped_height, last) = if (height as i64) < 0 {
        (0, stored_top)
    } else {
        (smaller(room, height), abi::slt(room, height))
    };
    scissor.off(6).sh(c, clamped_height);

    abi::set_reg(c, V0, last);
    abi::set_reg(c, V1, clamped_height);
    abi::set_reg(c, A0, room);
    abi::set_reg(c, A1, clamped_width);
    abi::set_reg(c, A2, x);
    abi::set_reg(c, A3, y);
    abi::set_reg(c, T0, width);
    abi::set_reg(c, T1, screen_height);
    abi::set_fret(c, FpuF32(height as u32));
    Ok(())
}

fn a_set_scissor(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    let rect = [0, 1, 2, 3].map(|i| abi::farg(c, i));
    with_frame(c, 0x50, |c| set_scissor(c, manager, rect));
}

/// Pass a stored rectangle to the manager's viewport method. The rect is usually one of the
/// view manager's `m_ViewRect[i]`, handed here by pointer: [`view_rect_at`] reads the typed rect
/// when the pointer lies inside a live `cGameViewMan`, else the four guest words.
fn set_viewport(c: &mut Cpu, manager: u64, rect: u64, extra: u64) -> Flow {
    let table = Addr(manager as u32).off(MANAGER_VTABLE).lw(c);
    let method = VSlot::read(c, table, SET_VIEWPORT);
    for (i, bits) in view_rect_at(c, rect as u32).into_iter().enumerate() {
        abi::set_fpr(c, 12 + i, FpuF32(bits));
    }
    abi::set_reg(c, V0, rect);
    abi::set_reg(c, V1, table);
    abi::set_reg(c, A0, method.this(manager));
    abi::set_reg(c, A1, extra);
    abi::set_reg(c, A2, method.delta);
    abi::set_reg(c, A3, method.func);
    call_ptr(c, method.func as u32, 0x0039_53a4)
}

fn a_set_viewport(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    let rect = abi::arg64(c, 1);
    let extra = abi::arg64(c, 2);
    with_frame(c, 0x10, |c| set_viewport(c, manager, rect, extra));
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_6938,
        a_set_scissor,
        "PS2GraphicsMan_SetScissorClamped",
    ),
    (
        0x0039_5370,
        a_set_viewport,
        "PS2GraphicsMan_SetViewportRect",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA as CALLER, SP as STACK, elf_image, fakes};
    use crate::ssx3_ee::{s12, s13};
    use ssx3_ee_rt::cpu::reg::{T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x6c_0000;
    const MAGIC: u32 = 0x3769_3853;
    const CALLS: u32 = GATE + 4;
    /// The call that unwinds, or 0.
    const STOP: u32 = GATE + 8;
    /// The unwinding callee does nothing first.
    const EARLY: u32 = GATE + 0xc;
    /// Callees leave v0 alone.
    const PRESERVE: u32 = GATE + 0x10;
    /// The width getter moves the manager to a second table.
    const SWAP: u32 = GATE + 0x14;
    /// Width and height as whole registers.
    const SCREEN: u32 = GATE + 0x20;
    const RECT: u32 = GATE + 0x40;
    const SECOND_TABLE: u32 = GATE + 0x80;
    const LOG: u32 = GATE + 0x200;
    const RESULT: u32 = GATE + 0x800;
    /// A view manager whose `m_ViewRect[i]` some seeds hand over (typed, its block stale).
    const VIEW_MAN: u32 = GATE + 0x600;
    const MANAGER: u32 = GATE + 0x1000;
    const TABLE: u32 = 0x0049_3260;

    const GET_WIDTH: u32 = 0x0039_5330;
    const GET_HEIGHT: u32 = 0x0039_5350;
    const VIEWPORT: u32 = 0x0037_6a70;
    const LANES: [usize; 12] = [A0, A1, A2, A3, T0, T1, T2, T3, V0, V1, SP, RA];

    fn callee(c: &mut Cpu, target: u32, frame: u32) {
        assert_eq!((c.pc, abi::r32(c, SP)), (target, STACK - frame));
        let call = c.bus.read32(CALLS) + 1;
        assert!(call <= 2);
        c.bus.write32(CALLS, call);
        let at = LOG + 0x100 * call;
        for (i, reg) in LANES.into_iter().enumerate() {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, reg));
        }
        for i in 12..16 {
            c.bus.write32(at + 0xc0 + 4 * i as u32, c.f[i]);
        }
        let stop = c.bus.read32(STOP) == call;
        if !stop || c.bus.read32(EARLY) == 0 {
            if c.bus.read32(SWAP) != 0 {
                c.bus.write32(MANAGER + MANAGER_VTABLE, SECOND_TABLE);
            }
            for (i, reg) in LANES[..8].iter().enumerate() {
                c.g[*reg] = [0x4a00_0000_1000_0000 * u64::from(call) + i as u64, !0];
            }
            for i in 0..20 {
                c.f[i] = 0x3e00_0000 + 0x10_0000 * call + i as u32;
            }
            if c.bus.read32(PRESERVE) == 0 {
                let size = c.bus.read64(SCREEN + 8 * (call - 1));
                c.g[V0] = [size, 0x1234_5678];
                c.g[V1] = [0x6789_abcd_1234_0000 + u64::from(call), 0x9876_5432];
            }
        }
        if stop {
            c.pc = 0xdead_0000 + 16 * call;
        } else {
            abi::ret(c);
        }
    }

    macro_rules! render_fakes {
        ($($name:ident $shard:ident $slot:ident $body:ident $target:ident $frame:literal;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $shard::$body);
                }
                callee(c, $target, $frame);
            })*
            fn hook_fakes() {
                $(fakes::hook(addr_of_mut!($shard::$slot), $name, fakes::prev_cell($name));)*
            }
        };
    }
    render_fakes! {
        fake_width s13 OVERRIDE_00395330 f_00395330__generated GET_WIDTH 0x50;
        fake_height s13 OVERRIDE_00395350 f_00395350__generated GET_HEIGHT 0x50;
        fake_viewport s12 OVERRIDE_00376A70 f_00376a70__generated VIEWPORT 0x10;
    }

    /// Run an entry and store every register it leaves, except the saved ones
    /// after an unwind.
    fn run(c: &mut Cpu, entry: GuestFn, calls: u32) {
        entry(c);
        let stop = c.bus.read32(STOP);
        let (pc, made) = if stop == 0 {
            (CALLER, calls)
        } else {
            (0xdead_0000 + 16 * stop, stop)
        };
        assert_eq!((c.pc, c.bus.read32(CALLS)), (pc, made));
        for i in (0..32).filter(|i| stop == 0 || !(16..24).contains(i)) {
            c.bus.write128(RESULT + 16 * i as u32, abi::gpr128(c, i));
        }
        for i in (0..32).filter(|i| stop == 0 || !(20..24).contains(i)) {
            c.bus.write32(RESULT + 0x200 + 4 * i as u32, c.f[i]);
        }
        c.bus.write32(RESULT + 0x280, c.fcr31);
    }

    /// Cross returning and unwinding at each call, before and after its work, with
    /// a result and without. Returns the rest of the seed.
    fn setup(c: &mut Cpu, entry: u32, seed: u32, calls: u32) -> u32 {
        fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xaced_0123_0000_0000;
        c.bus.write32(GATE, MAGIC);
        let n = 2 + 3 * calls;
        let (stop, early, preserve) = match seed % n {
            0 => (0, 0, 0),
            1 => (0, 0, 1),
            v => (
                (v - 2) / 3 + 1,
                u32::from(v % 3 == 2),
                u32::from(v % 3 == 1),
            ),
        };
        c.bus.write32(STOP, stop);
        c.bus.write32(EARLY, early);
        c.bus.write32(PRESERVE, preserve);
        c.bus.write32(MANAGER + MANAGER_VTABLE, TABLE);
        c.g[A0][0] = 0x1357_2468_0000_0000 | u64::from(MANAGER);
        seed / n
    }

    /// The game's table must hold `target` for the first shape. Other shapes change
    /// the adjustment.
    fn slot(c: &mut Cpu, slot: u32, target: u32, shape: u32) {
        if shape == 0 {
            elf_image(c);
            assert_eq!(c.bus.read16(TABLE + slot), 0);
            assert_eq!(c.bus.read32(TABLE + slot + 4), target);
        }
        for (table, step) in [(TABLE, 0), (SECOND_TABLE, 0x10)] {
            let delta = [0, -8i16, 12][(shape % 3) as usize] + step;
            c.bus.write16(table + slot, delta as u16);
            c.bus.write32(table + slot + 4, target);
        }
    }

    // Origins and sizes on, inside and past each screen edge, negative and too
    // large for an integer, and screens given as wide, zero and negative
    // registers. Without a result the screen size is the getter's address.
    #[test]
    fn ps2_graphics_man_set_scissor_clamped_boundary() {
        hook_fakes();
        const SCREENS: [[u64; 2]; 6] = [
            [640, 448],
            [512, 224],
            [0x1_0000_0280, 0xffff_ffff_0000_01c0],
            [0, 1],
            [0x1_2345, 0x1_0001],
            [u64::MAX, 0x8000_0000],
        ];
        const RECTS: [[f32; 4]; 18] = [
            [0.0, 0.0, 640.0, 448.0],
            [10.5, 20.9, 100.9, 50.1],
            [-10.5, -20.25, 100.0, 50.0],
            [-10.0, 5.0, 10.0, 443.0],
            [5.0, -30.0, 635.0, 20.0],
            [639.0, 447.0, 1.0, 1.0],
            [640.0, 448.0, 5.0, 5.0],
            [638.0, 446.0, 2.0, 2.0],
            [638.0, 446.0, 3.0, 3.0],
            [1000.0, 1000.0, 1000.0, 1000.0],
            [0.0, 0.0, -1.0, -1.0],
            [0.0, 0.0, -0.5, -0.5],
            [0.0, 0.0, 0.0, 0.0],
            [-0.0, -0.0, 3.0e9, 3.0e9],
            [3.0e9, 3.0e9, -3.0e9, -3.0e9],
            [-3.0e9, -3.0e9, 7.0, 7.0],
            [1.0e-40, -1.0e-40, 8.0, 9.0],
            [100.0, 0.0, 541.0, 449.0],
        ];
        fakes::boundary_mapped(
            |c| run(c, s12::f_00376938__generated, 2),
            |c| run(c, a_set_scissor, 2),
            8 * 6 * 18,
            &|c, seed| {
                let shape = setup(c, 0x0037_6938, seed, 2);
                slot(c, SCREEN_WIDTH, GET_WIDTH, shape);
                slot(c, SCREEN_HEIGHT, GET_HEIGHT, shape);
                c.bus.write32(SWAP, shape % 2);
                // The scissor and a word on each side, so that a stray store shows.
                for i in 0..4 {
                    c.bus
                        .write32(MANAGER + SCISSOR - 4 + 4 * i, 0xa5c3_9601 + i);
                }
                let [width, height] = SCREENS[(shape / 18) as usize];
                c.bus.write64(SCREEN, width);
                c.bus.write64(SCREEN + 8, height);
                let rect = RECTS[(shape % 18) as usize];
                for (i, v) in rect.into_iter().enumerate() {
                    c.f[12 + i] = v.to_bits();
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ps2_graphics_man_set_viewport_rect_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, s13::f_00395370__generated, 1),
            |c| run(c, a_set_viewport, 1),
            15,
            &|c, seed| {
                let shape = setup(c, 0x0039_5370, seed, 1);
                slot(c, SET_VIEWPORT, VIEWPORT, shape);
                // Odd seeds: a plain rect. Even seeds: `m_ViewRect[0]` or `[1]` of a live view
                // manager (its block stale), so the rect must come from the typed manager.
                let rect = if seed % 2 == 1 {
                    RECT
                } else {
                    VIEW_MAN
                        + ssx3_game_base::view_man::VIEW_RECT
                        + ssx3_game_base::view_man::RECT_STRIDE * ((seed / 2) % 2)
                };
                for i in 0..4 {
                    c.bus.write32(rect + 4 * i, 0x4100_0001 + 0x10_0000 * i);
                }
                if rect != RECT {
                    crate::difftest::hold_live::<ssx3_game_base::view_man::GameViewMan>(
                        c, VIEW_MAN,
                    );
                }
                c.g[A1][0] = 0x9753_1864_0000_0000 | u64::from(rect);
                c.g[A2][0] = 0xfedc_ba98_7654_3210;
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! The pop-up messages of the race HUD: set a message's text and show it.
//!
//! The messages are `cHUDFX` effects (`HudFx`).

use crate::abi::{arg64, farg, ret};
use crate::call::Flow;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{back_edge, call, enter};
use ssx3_game_base::race::{HudFx, with_hud_fx};

/// cHUDFX_Show called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117048;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (message, kind, text, style) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        let timer = ssx3_game_base::ps2f::FpuF32(f0);
        enter(c, |c| show(c, message, kind, text, style, timer));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cHUDFX_ShowNumberDelayed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show_number_delayed(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001171a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show_number_delayed)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (message, kind, number, style) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        let delay = ssx3_game_base::ps2f::FpuF32(f0);
        enter(c, |c| {
            show_number_delayed(c, message, kind, number, style, delay)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (SET_TEXT, a_set_text, "cHUDFX_SetText"),
    (0x0011_7048, a_show, "cHUDFX_Show"),
    (
        0x0011_71a8,
        a_show_number_delayed,
        "cHUDFX_ShowNumberDelayed",
    ),
];

const SET_TEXT: u32 = 0x0011_7008;
const SPRINTF: u32 = 0x0041_7828;

/// The text buffer every number message is formatted in, and the format `"%d"`.
const NUMBER_TEXT: u64 = 0x004a_5e20;
const NUMBER_FORMAT: u64 = 0x004a_1070;

/// Copy `text` into a message; null gives an empty text.
fn set_text(c: &mut Cpu, message: u32, text: u64) {
    let mut index = 0usize;
    if text != 0 {
        let mut from = text as u32;
        let mut character = c.peek_span(from, 1, |c| c.bus.read8(from));
        while character != 0 {
            if index < HudFx::TEXT_LEN as usize {
                with_hud_fx(c, message, |x| x.display_str[index] = character);
            }
            from = from.wrapping_add(1);
            index += 1;
            character = c.peek_span(from, 1, |c| c.bus.read8(from));
            if character != 0 {
                back_edge(c, 0x0011_7020);
            }
        }
    }
    if index < HudFx::TEXT_LEN as usize {
        with_hud_fx(c, message, |x| x.display_str[index] = 0);
    }
}

/// Show `text` at once.
fn show(c: &mut Cpu, message: u64, kind: u64, text: u64, style: u64, timer: FpuF32) -> Flow {
    let message = message as u32;
    call(c, SET_TEXT, &[message as u64, text])?;
    with_hud_fx(c, message, |x| {
        x.id = kind as u32 as i32;
        x.max_decay = timer.to_f32();
        x.data = style as u32 as i32;
        x.display_int = 0;
        x.cur_decay = 0.0;
    });
    Ok(())
}

/// Show `number` after `delay` seconds.
fn show_number_delayed(
    c: &mut Cpu,
    message: u64,
    kind: u64,
    number: u64,
    style: u64,
    delay: FpuF32,
) -> Flow {
    call(c, SPRINTF, &[NUMBER_TEXT, NUMBER_FORMAT, number, style])?;
    let message = message as u32;
    call(c, SET_TEXT, &[message as u64, NUMBER_TEXT])?;
    with_hud_fx(c, message, |x| {
        x.display_int = number as u32 as i32;
        x.id = kind as u32 as i32;
        x.cur_decay = (-delay).to_f32();
        x.data = style as u32 as i32;
        x.max_decay = -1.0;
    });
    Ok(())
}

fn a_set_text(c: &mut Cpu) {
    let text = arg64(c, 1);
    set_text(c, arg64(c, 0) as u32, text);
    // The original ends with the last character in `v0`, and does not touch it without a text.
    if text != 0 {
        c.g[V0][0] = 0;
    }
    ret(c);
}

fn a_show(c: &mut Cpu) {
    let (message, kind, text, style) = (arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    let timer = farg(c, 0);
    enter(c, |c| show(c, message, kind, text, style, timer));
}

fn a_show_number_delayed(c: &mut Cpu) {
    let (message, kind, number, style) = (arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    let delay = farg(c, 0);
    enter(c, |c| {
        show_number_delayed(c, message, kind, number, style, delay)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const TEXT: u32 = HudFx::TEXT;
    use crate::difftest::fakes::{fall_back, hook};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        quiet set_text_fake = s00::OVERRIDE_00117008, f_00117008__generated;
        quiet sprintf_fake = s15::OVERRIDE_00417828, f_00417828__generated;
    }

    /// `a1` to `a3` at each call of `sprintf`: the oracle leaves out the last ones a typed body
    /// passes as 0.
    const LANES: u32 = BASE + 0x1800;

    fn log_lanes(c: &mut Cpu) {
        if gated(c, GATE) {
            let at = LANES + 0x18 * calls_made(c);
            for (i, lane) in [A1, A2, A3].into_iter().enumerate() {
                let v = c.g[lane][0];
                c.bus.write64(at + 8 * i as u32, v);
            }
        }
    }

    fn sprintf_with_lanes(c: &mut Cpu) {
        log_lanes(c);
        fall_back(c);
    }

    fn arm_with_lanes() {
        arm();
        let slot = 0x0041_7828;
        hook(slot, sprintf_with_lanes);
    }

    const MESSAGE: u32 = BASE + 0x1000;
    const SOURCE: u32 = BASE + 0x2000;

    journaled!(
        old_set_text,
        new_set_text,
        s00::f_00117008__generated,
        a_set_text,
        V0
    );
    journaled!(old_show, new_show, s00::f_00117048__generated, a_show, V0);
    journaled!(
        old_delayed,
        new_delayed,
        s00::f_001171a8__generated,
        a_show_number_delayed,
        V0
    );

    fn put_text(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + text.len() as u32, 0);
    }

    /// No text, an empty one, control codes and bytes above 0x7f, a text that starts inside the
    /// message, and one an event changes ahead of the copy.
    #[test]
    fn set_text_boundary() {
        let texts: [&[u8]; 5] = [b"", b"A", b"\x01\x7f\x80\xff!", b"540 INDY", b"\xff"];
        compare(new_set_text, 80, (0, 0), &[0x0011_7020], &|c, seed| {
            machine(c, GATE, seed, 0x0011_7008, 0);
            c.bus.write32(MESSAGE + TEXT, 0x5a5a_5a5a);
            c.bus.write32(MESSAGE + TEXT + 4, 0x5a5a_5a5a);
            let text = texts[seed as usize / 8 % 5];
            c.g[A0][0] = 0x7777_0000_0000_0000 | MESSAGE as u64;
            c.g[A1][0] = match seed % 8 {
                0 => 0,
                // Not null: the original tests all 64 bits.
                1 => {
                    put_text(c, 0, text);
                    1 << 32
                }
                2 => {
                    put_text(c, MESSAGE + TEXT + 2, text);
                    (MESSAGE + TEXT + 2) as u64
                }
                _ => {
                    put_text(c, SOURCE, text);
                    0xffff_ffff_0000_0000 | SOURCE as u64
                }
            };
            if seed % 8 == 5 {
                store_in_event(c, 0, SOURCE, 0x0042_4344);
            }
            if seed % 8 == 4 {
                store_in_event(c, 1, SOURCE, 0x4500_4344);
            }
        });
    }

    fn message_fixture(c: &mut Cpu, seed: u32, entry: u32, calls: u32) {
        let mut r = machine(c, GATE, seed, entry, calls);
        arm_with_lanes();
        for i in 0..8 {
            put(c, MESSAGE + 4 * i, 0xa5a5_0000 + i);
        }
        c.g[A0][0] = (r.next_u32() as u64) << 32 | MESSAGE as u64;
        c.f[12] = [0x3fc0_0000, 0xbf80_0001, 0, 0x8000_0000, 0x7fff_ffff][seed as usize % 5];
        // A callee that writes the message is overwritten afterwards.
        store_in_call(c, seed / 5 % calls, MESSAGE + 4 * (seed % 8), 0x1234_5678);
    }

    #[test]
    fn show_boundary() {
        compare(new_show, 80, (1, 0), &[], &|c, seed| {
            message_fixture(c, seed, 0x0011_7048, 1);
        });
    }

    #[test]
    fn show_number_delayed_boundary() {
        compare(new_delayed, 120, (2, 0), &[], &|c, seed| {
            message_fixture(c, seed, 0x0011_71a8, 2);
        });
    }
}

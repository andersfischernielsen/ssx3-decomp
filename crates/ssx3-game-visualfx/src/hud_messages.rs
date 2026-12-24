//! The pop-up messages of the race HUD: set a message's text and show it.
//!
//! The race code owns the message records, and the renderer reads them, so they stay in guest RAM.

use crate::abi::{arg64, farg, ret};
use crate::call::Flow;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{back_edge, call, enter};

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

const KIND: u32 = 0;
/// Seconds since the message appeared, or -1 while it waits for its delay to pass.
const TIMER: u32 = 4;
/// The delay, counting up from a negative number of seconds.
const DELAY: u32 = 8;
const STYLE: u32 = 0xc;
const NUMBER: u32 = 0x14;
const TEXT: u32 = 0x18;

/// Copy `text` into a message; null gives an empty text.
fn set_text(c: &mut Cpu, message: u32, text: u64) {
    let mut to = message.wrapping_add(TEXT);
    if text != 0 {
        let mut from = text as u32;
        let mut character = c.bus.read8(from);
        while character != 0 {
            c.sb(to, character as u64);
            from = from.wrapping_add(1);
            to = to.wrapping_add(1);
            character = c.bus.read8(from);
            if character != 0 {
                back_edge(c, 0x0011_7020);
            }
        }
    }
    c.sb(to, 0);
}

/// Show `text` at once.
fn show(c: &mut Cpu, message: u64, kind: u64, text: u64, style: u64, timer: FpuF32) -> Flow {
    call(c, SET_TEXT, &[message, text])?;
    let message = message as u32;
    c.sw(message.wrapping_add(KIND), kind);
    c.sw(message.wrapping_add(TIMER), timer.0 as u64);
    c.sw(message.wrapping_add(STYLE), style);
    c.sw(message.wrapping_add(NUMBER), 0);
    c.sw(message.wrapping_add(DELAY), 0);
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
    call(c, SET_TEXT, &[message, NUMBER_TEXT])?;
    let message = message as u32;
    c.sw(message.wrapping_add(NUMBER), number);
    c.sw(message.wrapping_add(KIND), kind);
    c.sw(message.wrapping_add(DELAY), (-delay).0 as u64);
    c.sw(message.wrapping_add(STYLE), style);
    c.sw(message.wrapping_add(TIMER), FpuF32::from_f32(-1.0).0 as u64);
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
    enter(c, 0x50, |c| show(c, message, kind, text, style, timer));
}

fn a_show_number_delayed(c: &mut Cpu) {
    let (message, kind, number, style) = (arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    let delay = farg(c, 0);
    enter(c, 0x70, |c| {
        show_number_delayed(c, message, kind, number, style, delay)
    });
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{fall_back, hook, prev_cell};
    use ssx3_ee::s15;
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
        fall_back(c, prev_cell(sprintf_with_lanes), s15::f_00417828__generated);
    }

    fn arm_with_lanes() {
        arm();
        let slot = std::ptr::addr_of_mut!(s15::OVERRIDE_00417828);
        hook(slot, sprintf_with_lanes, prev_cell(sprintf_with_lanes));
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
        compare(
            old_set_text,
            new_set_text,
            80,
            (0, 0),
            &[0x0011_7020],
            &|c, seed| {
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
            },
        );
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
        compare(old_show, new_show, 80, (1, 0), &[], &|c, seed| {
            message_fixture(c, seed, 0x0011_7048, 1);
        });
    }

    #[test]
    fn show_number_delayed_boundary() {
        compare(old_delayed, new_delayed, 120, (2, 0), &[], &|c, seed| {
            message_fixture(c, seed, 0x0011_71a8, 2);
        });
    }
}

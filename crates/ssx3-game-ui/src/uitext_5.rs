//! `uitext_5` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uitext-5`): the scroll widget's set-string routine.
//!
//! Floats: glyph advance and line width accumulate on [`FpuF32`] in the old `mul.s` /
//! `add.s` / `c.lt.s` order, so PS2 truncation, clamping and total-order compares match.
//! Calls into still register-level code stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included), so the call logs match the generated body's.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_FONT: u32 = 0x003a_12d0;
const ADD_LINE: u32 = 0x003a_1bf8;
const STRLEN: u32 = 0x0041_6810;
const ASCII_TO_WIDE: u32 = 0x002c_2540;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const FONT_GET_CHAR_WIDTH_W: u32 = 0x0039_2c60;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cUITextScroll` fields.
const SCROLL_VTABLE: u32 = 0x08;
const SCROLL_SCALE: u32 = 0x50;
const SCROLL_WIDTH: u32 = 0x60;

/// Vtable slot v05: `{ i16 delta; i16; u32 fn }`.
const VT_SLOT_V05: u32 = 0x28;

/// Allocator tag `D_00494078` and flags `0x100`.
const LINE_ALLOC_TAG: u64 = 0x0049_4078;
const ALLOC_FLAGS: u64 = 0x100;

/// Wide characters the loop splits on.
const BACKSLASH: u64 = 0x5c;
const CARRIAGE_RETURN: u64 = 0x0d;

/// Event-delivery PC at the top of the line-breaking loop.
const LOOP_HEAD: u32 = 0x003a_1ab0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- cUITextScroll_SetString (0x003a19f8). -----------------------------------------------------

/// `void cUITextScroll_SetString(cUITextScroll* self, char* str)` (0x3a19f8): call vtable slot
/// v05 with `(self + delta, 1)`, return 0 when `GetFont` returns zero (whole 64 bits), convert
/// the ASCII string to a heap wide buffer of `(strlen + 1) * 2` bytes, then walk the wide text:
/// a doubled backslash or a CR terminates the current line (the separator is zeroed and
/// `AddLine` is called with the line start), otherwise accumulate `charWidth * self->scale`
/// into the width, remember the last space, and when the width exceeds `self->width` break at
/// the last space (or one character before the overflow when there was no space) after the
/// prefix length is above zero. A trailing unterminated prefix is added as a final line. Free
/// the buffer when non-zero. Returns the live `v0`: 0 on the font-null and empty/null-buffer
/// exits, the final `AddLine` result when no buffer was allocated, or the `free` result.
pub fn ui_text_scroll_set_string(c: &mut Cpu, this_full: u64, str_full: u64) -> R<u64> {
    let this = this_full as u32;
    let vt = rd32(c, this.wrapping_add(SCROLL_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_SLOT_V05)) as u32;
    let slot_fn = rd32(c, vt.wrapping_add(VT_SLOT_V05 + 4));
    let adjusted = sx(this.wrapping_add(delta));
    call_full(c, slot_fn, [adjusted, 1, 0, 0, 0, 0, 0, 0])?;

    let font_full = call_full(c, GET_FONT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if font_full == 0 {
        return Ok(0);
    }

    let len_full = call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?;
    let size = sx((len_full as u32).wrapping_add(1).wrapping_shl(1));
    let buf_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, LINE_ALLOC_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let buf = buf_full as u32;
    call_full(c, ASCII_TO_WIDE, [buf_full, str_full, 0, 0, 0, 0, 0, 0])?;

    let mut index: u64 = 0;
    let mut start: u64 = 0;
    let mut last: u64 = u64::MAX;
    let mut width = FpuF32::ZERO;
    if (len_full as i64) > 0 {
        loop {
            let offset = buf.wrapping_add((index as u32).wrapping_shl(1));
            let current = c.lhu(offset);
            let mut ended_line = false;
            if current == BACKSLASH {
                let next = c.lhu(offset.wrapping_add(2));
                if next == current {
                    let line = sx(buf.wrapping_add((start as u32).wrapping_shl(1)));
                    c.sh(offset, 0);
                    index = sx((index as u32).wrapping_add(2));
                    call_full(c, ADD_LINE, [this_full, line, 0, 0, 0, 0, 0, 0])?;
                    width = FpuF32::ZERO;
                    last = u64::MAX;
                    start = index;
                    ended_line = true;
                }
            }
            if !ended_line {
                let s0 = offset;
                if c.lhu(s0) == CARRIAGE_RETURN {
                    let line = sx(buf.wrapping_add((start as u32).wrapping_shl(1)));
                    c.sh(s0, 0);
                    index = sx((index as u32).wrapping_add(1));
                    call_full(c, ADD_LINE, [this_full, line, 0, 0, 0, 0, 0, 0])?;
                    width = FpuF32::ZERO;
                    last = u64::MAX;
                    start = index;
                } else {
                    let ch = c.lhu(s0);
                    call_full(c, FONT_GET_CHAR_WIDTH_W, [font_full, ch, 0, 0, 0, 0, 0, 0])?;
                    let glyph = FpuF32(c.f[0]);
                    let scale = FpuF32(rd32(c, this.wrapping_add(SCROLL_SCALE)));
                    let limit = FpuF32(rd32(c, this.wrapping_add(SCROLL_WIDTH)));
                    let advance = glyph * scale;
                    let is_space = (c.lhu(s0) ^ 0x20) == 0;
                    width = width + advance;
                    let over = limit.lt(width);
                    if is_space {
                        last = index;
                    }
                    if over {
                        let minus_one_below = (u64::MAX as i64) < (last as i64);
                        if !minus_one_below {
                            last = sx((index as u32).wrapping_sub(1));
                        }
                        if (last as i64) > 0 {
                            let line = sx(buf.wrapping_add((start as u32).wrapping_shl(1)));
                            let cut = buf.wrapping_add((last as u32).wrapping_shl(1));
                            c.sh(cut, 0);
                            index = last;
                            width = FpuF32::ZERO;
                            call_full(c, ADD_LINE, [this_full, line, 0, 0, 0, 0, 0, 0])?;
                            last = u64::MAX;
                            start = sx((index as u32).wrapping_add(1));
                        }
                    }
                    index = sx((index as u32).wrapping_add(1));
                }
            }
            if (index as i64) < (len_full as i64) {
                if event_due(c) {
                    deliver_event_here(c, LOOP_HEAD);
                }
                continue;
            }
            break;
        }
    }

    let mut v0 = sx((index as u32) << 1);
    if start != index {
        let line = sx(buf.wrapping_add((start as u32).wrapping_shl(1)));
        v0 = call_full(c, ADD_LINE, [this_full, line, 0, 0, 0, 0, 0, 0])?;
    }
    if buf_full != 0 {
        v0 = call_full(c, EA_MEM_FREE, [buf_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(v0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_text_scroll_set_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_scroll_set_string(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x003a_19f8,
    a_ui_text_scroll_set_string,
    "cUITextScroll_SetString",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uitext_5`).
    const GATE: u32 = DATA + 0x4100;
    const MAGIC: u32 = 0x5e28_0013;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const THIS: u32 = FIX + 0x1000;
    const VT: u32 = FIX + 0x2000;
    const STR: u32 = FIX + 0x3000;
    const BUF: u32 = FIX + 0x4000;
    const FAKE_SLOT: u32 = fakes::FAKE + 0x40;

    // `CFG` words for the gated fake callees.
    const CFG_FONT_RET: u32 = 0x00;
    const CFG_ADDLINE_RET: u32 = 0x08;
    const CFG_ALLOC_RET: u32 = 0x10;
    const CFG_FREE_RET: u32 = 0x18;
    const CFG_WIDTH: u32 = 0x20;
    const CFG_CHAR_MUT_ADDR: u32 = 0x24;
    const CFG_CHAR_MUT_VAL: u32 = 0x28;
    const CFG_ADD_MUT_ADDR: u32 = 0x2c;
    const CFG_ADD_MUT_VAL: u32 = 0x30;
    const CFG_ALLOC_MUT_ADDR: u32 = 0x34;
    const CFG_ALLOC_MUT_VAL: u32 = 0x38;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn set_vslot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        c.bus.write16(vt.wrapping_add(off), delta as u16);
        c.bus.write32(vt.wrapping_add(off + 4), target);
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let at = c.bus.read32(CFG + addr_off);
        if at != 0 {
            let v = c.bus.read32(CFG + val_off);
            c.bus.write32(at, v);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_get_font(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_font),
                ssx3_ee::s13::f_003a12d0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_FONT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_line(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_line),
                ssx3_ee::s13::f_003a1bf8__generated,
            );
        }
        mutate(c, CFG_ADD_MUT_ADDR, CFG_ADD_MUT_VAL);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ADDLINE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_font_get_char_width_w(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_get_char_width_w),
                ssx3_ee::s13::f_00392c60__generated,
            );
        }
        mutate(c, CFG_CHAR_MUT_ADDR, CFG_CHAR_MUT_VAL);
        c.f[0] = c.bus.read32(CFG + CFG_WIDTH);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        mutate(c, CFG_ALLOC_MUT_ADDR, CFG_ALLOC_MUT_VAL);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_00317e98__generated);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_FREE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A12D0),
            fake_get_font,
            prev_cell(fake_get_font),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A1BF8),
            fake_add_line,
            prev_cell(fake_add_line),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00392C60),
            fake_font_get_char_width_w,
            prev_cell(fake_font_get_char_width_w),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_operator_new,
            prev_cell(fake_operator_new),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_free,
            prev_cell(fake_free),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x200 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..(0x40 / 8) {
            put64(c, RESULT + 8 * i, 0);
        }
        arm(c);
        r
    }

    fn old_set(c: &mut Cpu) {
        ssx3_ee::s13::f_003a19f8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_set(c: &mut Cpu) {
        a_ui_text_scroll_set_string(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- cUITextScroll_SetString. --------------------------------------------------------------
    // Branches: font null (early return) and non-null including high-word-only (whole 64-bit
    // test); signed vtable slot deltas including 0, +/-4, 0x7ffc and i16::MIN; empty text with
    // null and non-null buffers (loop skipped, free skipped vs called); non-empty text with
    // normal characters, single backslash, doubled backslash, CR, spaces and a space at index
    // zero; no-overflow and overflow with last space above zero (wrap, cut, AddLine, start=last+1),
    // at zero and absent (last = -1, i-1 <= 0 skips the line); final AddLine skipped and called;
    // scale/width/char reloaded after the width and line callees mutate them; whole incoming
    // self/string lanes forwarded, whole font and allocator results forwarded and the free result
    // returned. Unreached: the live `v0` of a final AddLine when no buffer was allocated (the
    // allocator failed on non-empty text, which dereferences a null wide buffer in the old body).

    #[test]
    fn ui_text_scroll_set_string_boundary() {
        const ENTRY: u32 = 0x003a_19f8;
        fakes::boundary(old_set, new_set, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x100 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            fill(c, &mut r, STR, 0x100 / 4);
            fill(c, &mut r, BUF, 0x100 / 4);
            put32(c, THIS + SCROLL_VTABLE, VT);
            let d = delta_for(seed / 3 + 1, &mut r);
            set_vslot(c, VT, VT_SLOT_V05, d, FAKE_SLOT);

            let text: Vec<u8> = match seed % 16 {
                0 => Vec::new(),
                1 => b"abc def ghi".to_vec(),
                2 => b"aaaaaaaaaaaaaaaa".to_vec(),
                3 => b"ab\\cd".to_vec(),
                4 => b"ab\\\\cd".to_vec(),
                5 => b"ab\rcd".to_vec(),
                6 => b"\ra\rb\r".to_vec(),
                7 => b"a\r".to_vec(),
                8 => b" ".to_vec(),
                9 => b" a".to_vec(),
                10 => b"\\\\".to_vec(),
                11 => b"\\\\\\".to_vec(),
                12 => b"\\a".to_vec(),
                13 => b"abc\rdef ghi".to_vec(),
                14 => b"abc\\\\def\rghi jkl".to_vec(),
                _ => {
                    let len = 1 + (r.next_u32() % 24) as usize;
                    let mut v = Vec::with_capacity(len);
                    for _ in 0..len {
                        let b = match r.next_u32() % 8 {
                            0 | 1 => b' ',
                            2 => b'\\',
                            3 => b'\r',
                            _ => b'a' + (r.next_u32() % 26) as u8,
                        };
                        v.push(b);
                    }
                    v
                }
            };
            for (i, b) in text.iter().enumerate() {
                c.bus.write8(STR + i as u32, *b);
            }
            c.bus.write8(STR + text.len() as u32, 0);

            let empty = text.is_empty();
            let null_buf = empty && (seed / 16) % 3 == 0;
            let font_full = if seed % 11 == 0 {
                0
            } else if seed % 13 == 5 {
                0x0000_0001_0000_0000
            } else {
                high_bits(&mut r, seed) | (FIX + 0x8000) as u64
            };
            put64(c, CFG + CFG_FONT_RET, font_full);
            put64(c, CFG + CFG_ADDLINE_RET, full64(&mut r));
            put64(c, CFG + CFG_FREE_RET, full64(&mut r));
            let alloc_full = if null_buf {
                0
            } else {
                high_bits(&mut r, seed / 3) | BUF as u64
            };
            put64(c, CFG + CFG_ALLOC_RET, alloc_full);

            // Keep every single-character advance <= the box width: the old loop cuts at
            // `i - 1` and re-reads the same character after a line break, so an advance wider
            // than the box runs away. All mutation targets also stay on the safe side of that.
            let width = [0.0f32, 0.25, 0.5, 1.0, 1.5, 2.0, 3.0][(seed % 7) as usize];
            let scale = [0.5f32, 1.0, 1.5, 2.0, 0.0][(seed / 2 % 5) as usize];
            let advance = width * scale;
            let limit = match seed % 4 {
                0 => 100.0f32,
                _ => advance * (1.5 + (seed % 3) as f32 * 0.5) + 0.25,
            };
            put32(c, THIS + SCROLL_SCALE, scale.to_bits());
            put32(c, THIS + SCROLL_WIDTH, limit.to_bits());
            put32(c, CFG + CFG_WIDTH, width.to_bits());
            let scale_mut = if width > 0.0 {
                (limit / width * 0.75).min(2.0)
            } else {
                1.0
            };
            let limit_down = advance + (limit - advance) * 0.5;
            let limit_up = limit * 2.0 + 1.0;

            match seed % 5 {
                1 => {
                    put32(c, CFG + CFG_CHAR_MUT_ADDR, THIS + SCROLL_SCALE);
                    put32(c, CFG + CFG_CHAR_MUT_VAL, scale_mut.to_bits());
                }
                2 => {
                    put32(c, CFG + CFG_CHAR_MUT_ADDR, THIS + SCROLL_WIDTH);
                    put32(c, CFG + CFG_CHAR_MUT_VAL, limit_down.to_bits());
                }
                3 => {
                    put32(c, CFG + CFG_CHAR_MUT_ADDR, BUF);
                    put32(c, CFG + CFG_CHAR_MUT_VAL, 0x0000_0020);
                }
                4 => {
                    put32(c, CFG + CFG_CHAR_MUT_ADDR, THIS + SCROLL_WIDTH);
                    put32(c, CFG + CFG_CHAR_MUT_VAL, limit_up.to_bits());
                }
                _ => {}
            }
            if seed % 9 == 4 {
                put32(c, CFG + CFG_ADD_MUT_ADDR, THIS + SCROLL_SCALE);
                put32(c, CFG + CFG_ADD_MUT_VAL, scale_mut.to_bits());
            }
            if seed % 10 == 3 {
                put32(c, CFG + CFG_ALLOC_MUT_ADDR, THIS + SCROLL_SCALE);
                put32(c, CFG + CFG_ALLOC_MUT_VAL, scale_mut.to_bits());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STR as u64;
        });
    }
}

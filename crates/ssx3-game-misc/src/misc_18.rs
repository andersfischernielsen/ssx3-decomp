//! `misc_18` (`misc`), native (cluster n32, list `list-n32-misc-misc-18`):
//! `execute_cfa_insn`, `eofread` and `floor`.
//!
//! `execute_cfa_insn` decodes one DWARF CFA instruction: the frame state, CIE record, opcode stream
//! and location word stay in guest RAM at their real layouts, reached through the named offsets
//! below. The decode/malloc/free/abort callees stay calls by address with the real arguments (the
//! old body's stale a1..a3 on malloc/abort and a2/a3 on decode_uleb128 are not arguments and are
//! not copied). The old body's 0x50-byte scratch frame is kept only because `decode_uleb128` writes
//! its decoded words through `sp+0`, `sp+4` and `sp+8`. The odd primary-opcode test (`& 0x40` first,
//! so 0xc0..0xff take the advance_loc path) and every width/sign-extension quirk of the compiled
//! body are preserved.
//!
//! `eofread` is a leaf returning 0.
//!
//! `floor` is the libm soft-double `floor`: the exponent bands and bit masks are typed locals; the
//! huge constant stays read from `0x49a7f8`; `__adddf3` and `__cmpdf2` stay whole-64-bit calls by
//! address with their real double arguments. `floor_combine`'s result is
//! `(hi32 << 32) | lo32` (the incoming `s3` is masked out), matching the old tails.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from the
//! `execute_cfa_insn` scratch frame), event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due), LO/HI leftovers beyond the
//! two multiplication sites (kept through `abi::mult`), and stale argument registers for callees
//! that ignore them. Kernel services: none. No function is held out of `TYPED`. `execute_cfa_insn`
//! is entered only at its start through the override slot (the wrapper's resume-head entries are
//! not part of the installed replacement).

use crate::abi::{arg64, mult, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `decode_uleb128` (0x0041_3b38).
const DECODE_ULEB128: u32 = 0x0041_3b38;
/// `malloc` (0x0041_88c0), `free` (0x0041_8910) and `abort` (0x0041_8790).
const MALLOC: u32 = 0x0041_88c0;
const FREE: u32 = 0x0041_8910;
const ABORT: u32 = 0x0041_8790;
/// `__adddf3` (0x0041_1f18) and `__cmpdf2` (0x0041_2500).
const ADDDF3: u32 = 0x0041_1f18;
const CMPDF2: u32 = 0x0041_2500;

// --- Helpers. ----------------------------------------------------------------------------------

/// Open a scratch frame of `bytes` bytes below `sp`; restored on normal return and left lowered
/// when the body unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its whole
/// 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- execute_cfa_insn (0x0041_4338). -----------------------------------------------------------

/// `frame_state_internal` offsets.
const FS_CFA_OFFSET: u32 = 0x08;
const FS_ARGS_SIZE: u32 = 0x10;
const FS_REGS: u32 = 0x18;
const FS_CFA_REG: u32 = 0x298;
const FS_SAVED: u32 = 0x29c;
const FS_SAVED_STATE: u32 = 0x2f0;
/// Bytes copied by the 0x20-byte loop before the 0x18-byte tail.
const FS_LOOP_END: u32 = 0x2e0;
/// `cie_info` fields.
const CIE_CODE_ALIGN: u32 = 0x08;
const CIE_DATA_ALIGN: u32 = 0x0c;
/// The old scratch frame (`s0-s2`, `ra` saves and the uleb output words).
const CFA_FRAME: u32 = 0x50;

/// A little-endian unaligned 32-bit read as the `lwl(addr+3); lwr(addr)` pair performs it: the
/// aligned word at `(addr + 3) & !3` is read first, then the aligned word at `addr & !3`.
fn read32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let hi = c.bus.read32(a.wrapping_add(3) & !3);
    let lo = c.bus.read32(a & !3);
    let s = a & 3;
    if s == 0 {
        lo
    } else {
        (lo >> (s * 8)) | (hi << ((4 - s) * 8))
    }
}

/// Call `abort` and return the next opcode pointer (the old join after the abort call).
fn abort_tail(c: &mut Cpu, insn: u64) -> R<u64> {
    call_full(c, ABORT, [0; 8])?;
    Ok(insn)
}

/// `void *execute_cfa_insn(void *p, frame_state_internal *state, cie_info *info, void **pc)`
/// (0x00414338): execute one DWARF CFA opcode from the stream at `p`, update the state/CIE/location
/// words, and return the next opcode pointer (the old `s0` in `v0`).
pub fn execute_cfa_insn(c: &mut Cpu, stream: u64, state: u64, info: u64, pc_ptr: u64) -> R<u64> {
    let state = state as u32;
    let info = info as u32;
    let loc = pc_ptr as u32;
    with_frame(c, CFA_FRAME, |c, frame| {
        let frame_full = sx(frame);
        let opcode = c.lbu(stream as u32) as u32;
        let mut insn = sx((stream as u32).wrapping_add(1));

        // DW_CFA_advance_loc / restore primary opcodes (bit 6 set, including 0xc0..0xff):
        // delta = (opcode & 0x3f) * info->code_align; *pc += delta; return.
        if opcode & 0x40 != 0 {
            let code_align = c.lw(info.wrapping_add(CIE_CODE_ALIGN)) as u32;
            let delta = opcode & 0x3f;
            let current = c.lw(loc) as u32;
            let product = mult(c, delta, code_align);
            c.sw(loc, current.wrapping_add(product) as u64);
            return Ok(insn);
        }

        // DW_CFA_offset primary opcodes (0x80..0xbf): reg = opcode & 0x3f; uleb offset;
        // offset *= info->data_align; saved[reg] = REG_SAVED_OFFSET; reg_or_offset[reg] =
        // sign_extend(offset * data_align).
        if opcode & 0x80 != 0 {
            let reg = opcode & 0x3f;
            insn = call_full(c, DECODE_ULEB128, [insn, frame_full, 0, 0, 0, 0, 0, 0])?;
            let offset = c.lw(frame) as u32;
            let data_align = c.lw(info.wrapping_add(CIE_DATA_ALIGN)) as u32;
            let scaled = sx(mult(c, offset, data_align));
            c.sb(state.wrapping_add(FS_SAVED).wrapping_add(reg), 1);
            c.sd(
                state
                    .wrapping_add(FS_REGS)
                    .wrapping_add(reg.wrapping_shl(3)),
                scaled,
            );
            return Ok(insn);
        }

        if opcode >= 0x2f {
            return abort_tail(c, insn);
        }

        match opcode {
            // DW_CFA_undefined, DW_CFA_same_value, DW_CFA_nop.
            0x00 | 0x07 | 0x08 => Ok(insn),
            // DW_CFA_set_loc: *pc = read_pointer(insnPtr); insnPtr += 4.
            0x01 => {
                let value = read32_unaligned(c, insn as u32);
                insn = sx((insn as u32).wrapping_add(4));
                c.sw(loc, value as u64);
                Ok(insn)
            }
            // DW_CFA_advance_loc1: 1-byte delta.
            0x02 => {
                let delta = c.lbu(insn as u32) as u32;
                let current = c.lw(loc) as u32;
                insn = sx((insn as u32).wrapping_add(1));
                c.sw(loc, current.wrapping_add(delta) as u64);
                Ok(insn)
            }
            // DW_CFA_advance_loc2: 2-byte little-endian delta (masked to 16 bits).
            0x03 => {
                let hi = c.lbu(insn.wrapping_add(1) as u32) as u32;
                let lo = c.lbu(insn as u32) as u32;
                let delta = ((hi << 8) | lo) & 0xffff;
                let current = c.lw(loc) as u32;
                insn = sx((insn as u32).wrapping_add(2));
                c.sw(loc, current.wrapping_add(delta) as u64);
                Ok(insn)
            }
            // DW_CFA_advance_loc4: 4-byte unaligned delta.
            0x04 => {
                let delta = read32_unaligned(c, insn as u32);
                let current = c.lw(loc) as u32;
                insn = sx((insn as u32).wrapping_add(4));
                c.sw(loc, current.wrapping_add(delta) as u64);
                Ok(insn)
            }
            // DW_CFA_offset_extended (0x05): uleb reg at frame+4, uleb offset at frame.
            0x05 => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full | 4, 0, 0, 0, 0, 0, 0])?;
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full, 0, 0, 0, 0, 0, 0])?;
                let reg = c.lw(frame.wrapping_add(4)) as u32;
                let offset = c.lw(frame) as u32;
                let data_align = c.lw(info.wrapping_add(CIE_DATA_ALIGN)) as u32;
                let scaled = sx(mult(c, offset, data_align));
                c.sb(state.wrapping_add(FS_SAVED).wrapping_add(reg), 1);
                c.sd(
                    state
                        .wrapping_add(FS_REGS)
                        .wrapping_add(reg.wrapping_shl(3)),
                    scaled,
                );
                Ok(insn)
            }
            // DW_CFA_restore_extended (0x06).
            0x06 => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full | 4, 0, 0, 0, 0, 0, 0])?;
                let reg = c.lw(frame.wrapping_add(4)) as u32;
                c.sb(state.wrapping_add(FS_SAVED).wrapping_add(reg), 0);
                Ok(insn)
            }
            // DW_CFA_register (0x09): two ulebs (reg at frame+4, reg2 at frame+8); the
            // offset word stores reg2 zero-extended.
            0x09 => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full | 4, 0, 0, 0, 0, 0, 0])?;
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full | 8, 0, 0, 0, 0, 0, 0])?;
                let reg = c.lw(frame.wrapping_add(4)) as u32;
                let reg2 = c.lw(frame.wrapping_add(8));
                c.sb(state.wrapping_add(FS_SAVED).wrapping_add(reg), 2);
                c.sd(
                    state
                        .wrapping_add(FS_REGS)
                        .wrapping_add(reg.wrapping_shl(3)),
                    (reg2 as u32) as u64,
                );
                Ok(insn)
            }
            // DW_CFA_remember_state (0x0a): malloc(0x2f8), snapshot the state, store the
            // snapshot pointer at state+0x2f0.
            0x0a => {
                let alloc_full = call_full(c, MALLOC, [0x2f8, 0, 0, 0, 0, 0, 0, 0])?;
                let alloc = alloc_full as u32;
                let mut src = state;
                let end = state.wrapping_add(FS_LOOP_END);
                let mut dst = alloc;
                while src != end {
                    let a = c.ld(src);
                    let b = c.ld(src.wrapping_add(8));
                    let d = c.ld(src.wrapping_add(0x10));
                    let e = c.ld(src.wrapping_add(0x18));
                    c.sd(dst, a);
                    c.sd(dst.wrapping_add(8), b);
                    c.sd(dst.wrapping_add(0x10), d);
                    c.sd(dst.wrapping_add(0x18), e);
                    src = src.wrapping_add(0x20);
                    dst = dst.wrapping_add(0x20);
                }
                let a = c.ld(src);
                let b = c.ld(src.wrapping_add(8));
                let d = c.ld(src.wrapping_add(0x10));
                c.sd(dst, a);
                c.sd(dst.wrapping_add(8), b);
                c.sd(dst.wrapping_add(0x10), d);
                c.sw(state.wrapping_add(FS_SAVED_STATE), alloc as u64);
                Ok(insn)
            }
            // DW_CFA_restore_state (0x0b): snapshot = state->saved_state; copy it back;
            // free(snapshot).
            0x0b => {
                let saved = c.lw(state.wrapping_add(FS_SAVED_STATE));
                let saved_ptr = saved as u32;
                let mut src = saved_ptr;
                let end = saved_ptr.wrapping_add(FS_LOOP_END);
                let mut dst = state;
                while src != end {
                    let a = c.ld(src);
                    let b = c.ld(src.wrapping_add(8));
                    let d = c.ld(src.wrapping_add(0x10));
                    let e = c.ld(src.wrapping_add(0x18));
                    c.sd(dst, a);
                    c.sd(dst.wrapping_add(8), b);
                    c.sd(dst.wrapping_add(0x10), d);
                    c.sd(dst.wrapping_add(0x18), e);
                    src = src.wrapping_add(0x20);
                    dst = dst.wrapping_add(0x20);
                }
                let a = c.ld(src);
                let b = c.ld(src.wrapping_add(8));
                let d = c.ld(src.wrapping_add(0x10));
                c.sd(dst, a);
                c.sd(dst.wrapping_add(8), b);
                c.sd(dst.wrapping_add(0x10), d);
                call_full(c, FREE, [saved, 0, 0, 0, 0, 0, 0, 0])?;
                Ok(insn)
            }
            // DW_CFA_def_cfa (0x0c).
            0x0c => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full | 4, 0, 0, 0, 0, 0, 0])?;
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full, 0, 0, 0, 0, 0, 0])?;
                let reg = c.lhu(frame.wrapping_add(4));
                let offset = c.lw(frame);
                c.sh(state.wrapping_add(FS_CFA_REG), reg);
                c.sd(state.wrapping_add(FS_CFA_OFFSET), offset);
                Ok(insn)
            }
            // DW_CFA_def_cfa_register (0x0d).
            0x0d => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full | 4, 0, 0, 0, 0, 0, 0])?;
                let reg = c.lhu(frame.wrapping_add(4));
                c.sh(state.wrapping_add(FS_CFA_REG), reg);
                Ok(insn)
            }
            // DW_CFA_def_cfa_offset (0x0e).
            0x0e => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full, 0, 0, 0, 0, 0, 0])?;
                let offset = c.lw(frame);
                c.sd(state.wrapping_add(FS_CFA_OFFSET), offset);
                Ok(insn)
            }
            // DW_CFA_GNU_window_save (0x2d): regs 16..31 saved as offsets (reg-16)*4.
            0x2d => {
                for reg in 16..32u32 {
                    c.sb(state.wrapping_add(FS_SAVED).wrapping_add(reg), 1);
                    let value = ((reg - 16) << 2) as u64;
                    c.sd(
                        state
                            .wrapping_add(FS_REGS)
                            .wrapping_add(reg.wrapping_shl(3)),
                        value,
                    );
                }
                Ok(insn)
            }
            // DW_CFA_GNU_args_size (0x2e).
            0x2e => {
                insn = call_full(c, DECODE_ULEB128, [insn, frame_full, 0, 0, 0, 0, 0, 0])?;
                let size = c.lw(frame);
                c.sd(state.wrapping_add(FS_ARGS_SIZE), size);
                Ok(insn)
            }
            // 0x0f..0x2c (and 0x2f..0x3f above): the abort tail.
            _ => abort_tail(c, insn),
        }
    })
}

// --- eofread (0x004178a8). ---------------------------------------------------------------------

/// `int eofread(void)` (0x4178a8): always 0 (no sticky EOF flag).
pub fn eofread() -> u32 {
    0
}

// --- floor (0x0041ed60). -----------------------------------------------------------------------

/// The libm huge constant read by the inexact path (`0x4a_0000 - 0x5808`).
const FLOOR_HUGE: u32 = 0x0049_a7f8;
/// `0x000fffff`: the small-exponent fraction mask before shifting right by the exponent.
const MASK_SMALL: u32 = 0x000f_ffff;

/// Fold the two 32-bit words back into the 64-bit result (`floor_combine`): the old body masks
/// out its incoming `s3` and leaves `(s0 << 32) | s2` (word-wise).
fn floor_combine(s0: u64, s2: u64) -> u64 {
    ((s0 as u32) as u64) << 32 | (s2 as u32) as u64
}

/// `double floor(double x)` (0x41ed60): round toward negative infinity by masking the fraction
/// bits the unbiased exponent leaves, nudging across the integer boundary with `__adddf3` when
/// the masked fraction is nonzero.
pub fn floor(c: &mut Cpu, x: u64) -> R<u64> {
    let mut s2 = sx(x as u32);
    let mut s0 = ((x as i64) >> 32) as u64;
    let biased = (((s0 as u32) as i32 >> 20) as u32) & 0x7ff;
    let s1 = biased.wrapping_sub(0x3ff) as i32;

    if !((s1 as i64) < 20) {
        // Large exponent band (s1 >= 20).
        if !((s1 as i64) < 52) {
            // Integral or inf/NaN band.
            let keep = s1 != 0x400;
            if keep {
                return Ok(x);
            }
            let sum = call_full(c, ADDDF3, [x, x, 0, 0, 0, 0, 0, 0])?;
            return Ok(sum);
        }
        // 20 <= s1 < 52: mask the low 32 bits by `0xffffffff >> (s1 - 20)`.
        let shift = biased.wrapping_sub(0x413);
        let s4 = sx((0xffff_ffffu32) >> (shift & 31));
        let v1 = s2 & s4;
        if v1 == 0 {
            return Ok(x);
        }
        let huge = c.ld(FLOOR_HUGE);
        let sum = call_full(c, ADDDF3, [x, huge, 0, 0, 0, 0, 0, 0])?;
        let cmp = call_full(c, CMPDF2, [sum, 0, 0, 0, 0, 0, 0, 0])? as i64;
        if cmp <= 0 {
            return Ok(floor_combine(s0, s2));
        }
        let s0_nonneg = (s0 as i64) >= 0;
        let v0 = !s4;
        if !s0_nonneg {
            if s1 != 0x14 {
                let sh = 0x34u32.wrapping_sub(s1 as u32);
                let mut v1 = sx(1u32 << (sh & 31));
                v1 = sx((s2 as u32).wrapping_add(v1 as u32));
                let carry = (v1 < s2) as u64;
                s0 = sx((s0 as u32).wrapping_add(carry as u32));
                s2 = v1;
            } else {
                s0 = sx((s0 as u32).wrapping_add(1));
            }
        }
        s2 &= v0;
        return Ok(floor_combine(s0, s2));
    }

    // Small exponent band (s1 < 20).
    if !((s1 as i64) >= 0) {
        let huge = c.ld(FLOOR_HUGE);
        let sum = call_full(c, ADDDF3, [x, huge, 0, 0, 0, 0, 0, 0])?;
        let cmp = call_full(c, CMPDF2, [sum, 0, 0, 0, 0, 0, 0, 0])? as i64;
        if cmp <= 0 {
            return Ok(floor_combine(s0, s2));
        }
        if (s0 as i64) < 0 {
            let mag = (s0 & 0x7fff_ffff) | s2;
            if mag == 0 {
                return Ok(floor_combine(s0, s2));
            }
            return Ok(0xbff0_0000_0000_0000);
        }
        return Ok(0);
    }

    // 0 <= s1 < 20: mask by `0x000fffff >> s1`.
    let s4 = sx(((MASK_SMALL as i32) >> (s1 as u32 & 31)) as u32);
    let v1 = (s0 & s4) | s2;
    if v1 == 0 {
        return Ok(x);
    }
    let huge = c.ld(FLOOR_HUGE);
    let sum = call_full(c, ADDDF3, [x, huge, 0, 0, 0, 0, 0, 0])?;
    let cmp = call_full(c, CMPDF2, [sum, 0, 0, 0, 0, 0, 0, 0])? as i64;
    if cmp <= 0 {
        return Ok(floor_combine(s0, s2));
    }
    let s0_nonneg = (s0 as i64) >= 0;
    let v0 = !s4;
    if !s0_nonneg {
        let add = sx(((0x0010_0000u32 as i32) >> (s1 as u32 & 31)) as u32);
        s0 = sx((s0 as u32).wrapping_add(add as u32));
    }
    s2 = 0;
    s0 &= v0;
    Ok(floor_combine(s0, s2))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_execute_cfa_insn(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = execute_cfa_insn(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_eofread(c: &mut Cpu) {
    let r = eofread();
    set_ret(c, r);
    ret(c);
}

fn a_floor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floor(c, arg64(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_4338, a_execute_cfa_insn, "execute_cfa_insn"),
    (0x0041_78a8, a_eofread, "eofread"),
    (0x0041_ed60, a_floor, "floor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_18`).
    const GATE: u32 = DATA + 0x4a20;
    const MAGIC: u32 = 0x5e32_0033;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_ALLOC: u32 = F + 0x20;
    const STATE: u32 = F + 0x1000;
    const STREAM: u32 = F + 0x2000;
    const LOC: u32 = F + 0x3000;
    const CIE: u32 = F + 0x4000;
    const SNAP: u32 = F + 0x5000;
    const ALLOC_BUF: u32 = F + 0x6000;
    /// `sizeof(struct frame_state_internal)` (the remember/restore snapshot size).
    const FS_BYTES: u32 = 0x2f8;

    const ENTRY_CFA: u32 = 0x0041_4338;
    const ENTRY_EOF: u32 = 0x0041_78a8;
    const ENTRY_FLOOR: u32 = 0x0041_ed60;
    const FLOOR_HUGE_ADDR: u32 = 0x0049_a7f8;
    const JUMP_TABLE: u32 = 0x0049_9900;

    /// The real opcode jump table from `orig/SLUS_207.72` at `0x499900` (47 entries,
    /// `0x00..=0x2e`; the old generated body dispatches through it).
    const JUMP_WORDS: [u32; 47] = [
        0x0041_46b4,
        0x0041_43d4,
        0x0041_43e8,
        0x0041_43f8,
        0x0041_4420,
        0x0041_443c,
        0x0041_448c,
        0x0041_46b4,
        0x0041_46b4,
        0x0041_44ac,
        0x0041_455c,
        0x0041_45c4,
        0x0041_44f4,
        0x0041_4524,
        0x0041_4540,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_46ac,
        0x0041_462c,
        0x0041_4690,
    ];

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc as u64;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc as u64;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc);
            }
        };
    }

    // --- execute_cfa_insn fixtures. ------------------------------------------------------------

    /// Gated callees for the execute_cfa_insn fixture: `malloc` answers the configured pointer,
    /// `free`/`abort` return without touching memory, and all three fall back to the generated
    /// bodies when the module gate is not armed (other modules' tests in the same process).
    fn fake_malloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_malloc),
                ssx3_ee::s15::f_004188c0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s15::f_00418910__generated);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_abort(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_abort),
                ssx3_ee::s15::f_00418790__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004188C0),
                fake_malloc,
                prev_cell(fake_malloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418910),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418790),
                fake_abort,
                prev_cell(fake_abort),
            );
        });
    }

    /// The opcode stream cases: every dispatch arm, the advance/offset primary forms (including
    /// the 0xc0..0xff advance classification), the GNU pair, the abort entries, and multi-byte
    /// ULEB operands with high-bit/sign-extension edges.
    const EXEC_CASES: &[(u8, &[u8])] = &[
        (0x00, &[]),
        (0x07, &[]),
        (0x08, &[]),
        (0x01, &[0x78, 0x56, 0x34, 0x12]),
        (0x01, &[0xff, 0xff, 0xff, 0xff]),
        (0x02, &[0x00]),
        (0x02, &[0xff]),
        (0x03, &[0x34, 0x12]),
        (0x03, &[0xff, 0xff]),
        (0x04, &[0x78, 0x56, 0x34, 0x12]),
        (0x04, &[0xff, 0xff, 0xff, 0xff]),
        (0x40, &[]),
        (0x41, &[]),
        (0x7f, &[]),
        (0xc0, &[]),
        (0xc1, &[]),
        (0xff, &[]),
        (0x80, &[0x01]),
        (0x81, &[0xac, 0x02]),
        (0xbf, &[0xff, 0x7f]),
        (0x80, &[0xff, 0xff, 0xff, 0xff, 0x0f]),
        (0x05, &[0x05, 0x03]),
        (0x05, &[0x3f, 0xac, 0x02]),
        (0x06, &[0x09]),
        (0x06, &[0x3f]),
        (0x09, &[0x05, 0x44]),
        (0x09, &[0x3f, 0x80, 0x80, 0x80, 0x80, 0x08]),
        (0x0c, &[0x1d, 0x08]),
        (0x0c, &[0xac, 0x02, 0xff, 0xff, 0xff, 0xff, 0x0f]),
        (0x0d, &[0x1d]),
        (0x0d, &[0xff, 0x7f]),
        (0x0e, &[0x08]),
        (0x0e, &[0xff, 0xff, 0xff, 0xff, 0x0f]),
        (0x2e, &[0x08]),
        (0x2e, &[0x80, 0x80, 0x80, 0x80, 0x08]),
        (0x0a, &[]),
        (0x0b, &[]),
        (0x0b, &[]),
        (0x0f, &[]),
        (0x2c, &[]),
        (0x2f, &[]),
        (0x3f, &[]),
        (0x2d, &[]),
    ];

    fn execute_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_CFA);
        c.bus.write32(GATE, MAGIC);
        arm();
        for (i, w) in JUMP_WORDS.iter().enumerate() {
            c.bus.write32(JUMP_TABLE + 4 * i as u32, *w);
        }
        for i in 0..0x40u32 {
            c.bus.write8(STREAM + i, 0x55);
        }
        let n = EXEC_CASES.len() as u32;
        let case = (seed % n) as usize;
        let v = (seed / n) % 4;
        let align = v;
        let stream = STREAM + align;
        let (op, bytes) = EXEC_CASES[case];
        c.bus.write8(stream, op);
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(stream + 1 + i as u32, *b);
        }
        let loc_val = match v {
            0 => 0x1234_5678,
            1 => 0x8000_0001,
            2 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        c.bus.write32(LOC, loc_val);
        c.bus.write32(LOC + 4, 0xa5a5_5a5a);
        let code_align = match v {
            0 => 1,
            1 => 0xffff_fffc, // -4
            2 => 0x7fff_ffff,
            _ => r.next_u32(),
        };
        let data_align = match v {
            0 => 1,
            1 => 0xffff_fffc, // -4
            2 => 0x8000_0000,
            _ => r.next_u32(),
        };
        c.bus.write32(CIE + CIE_CODE_ALIGN, code_align);
        c.bus.write32(CIE + CIE_DATA_ALIGN, data_align);
        for i in 0..(FS_BYTES / 4) {
            c.bus.write32(STATE + 4 * i, r.next_u32());
        }
        for i in 0..(FS_BYTES / 4) {
            c.bus.write32(SNAP + 4 * i, r.next_u32());
        }
        for i in 0..(FS_BYTES / 4) {
            c.bus.write32(ALLOC_BUF + 4 * i, 0x5a5a_5a5a);
        }
        let snap_null = v % 2 == 1;
        if op == 0x0b {
            c.bus
                .write32(STATE + FS_SAVED_STATE, if snap_null { 0 } else { SNAP });
        }
        let alloc_full = match v {
            0 => ALLOC_BUF as u64,
            1 => ALLOC_BUF as u64,
            2 => 0xdead_beef_0000_0000 | ALLOC_BUF as u64,
            _ => 0xffff_ffff_0000_0000 | ALLOC_BUF as u64,
        };
        c.bus.write64(CFG_ALLOC, alloc_full);
        let hi_stream = match v {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(&mut r) & 0xffff_ffff_0000_0000,
        };
        let hi_state = full64(&mut r) & 0xffff_ffff_0000_0000;
        let hi_info = full64(&mut r) & 0xffff_ffff_0000_0000;
        let hi_loc = full64(&mut r) & 0xffff_ffff_0000_0000;
        c.g[A0][0] = hi_stream | stream as u64;
        c.g[A1][0] = hi_state | STATE as u64;
        c.g[A2][0] = hi_info | CIE as u64;
        c.g[A3][0] = hi_loc | LOC as u64;
    }

    pair!(
        old_execute_cfa_insn,
        new_execute_cfa_insn,
        ssx3_ee::s15::f_00414338__generated,
        a_execute_cfa_insn
    );

    /// Branches reached: advance_loc primary bytes 0x40/0x41/0x7f and the 0xc0/0xc1/0xff advance
    /// classification; offsets 0x80/0x81/0xbf including 5-byte ULEB and negative data_align;
    /// set_loc and advance_loc4 unaligned little-endian reads at all four stream alignments;
    /// advance_loc1/2 including 0xff/0xffff; offset_extended/restore_extended/register (including
    /// a zero-extended high-bit reg2) / def_cfa / def_cfa_register / def_cfa_offset / args_size
    /// with sign-extended 32-bit results; remember_state copy and pointer store (configured malloc
    /// with and without noncanonical high bits); restore_state with a non-null snapshot and a null
    /// snapshot (free of both); window_save regs 16..31; no-op 0x00/0x07/0x08; abort 0x0f/0x2c/
    /// 0x2f/0x3f; stream/state/info/loc pointer upper halves varied. Not reached: resume-head
    /// entries (the installed adapter is only entered at the function start) and event back-edge
    /// delivery (native code charges no cycles).
    #[test]
    fn execute_cfa_insn_boundary() {
        let seeds = 4 * EXEC_CASES.len() as u32;
        fakes::boundary(
            old_execute_cfa_insn,
            new_execute_cfa_insn,
            seeds,
            &|c, seed| execute_setup(c, seed),
        );
    }

    // --- eofread fixtures. ---------------------------------------------------------------------

    fn eofread_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_EOF);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair!(
        old_eofread,
        new_eofread,
        ssx3_ee::s15::f_004178a8__generated,
        a_eofread
    );

    /// Leaf: return value 0 and the return pc; no branches.
    #[test]
    fn eofread_boundary() {
        fakes::boundary_mapped(
            old_eofread,
            new_eofread,
            8,
            &|c, seed| eofread_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- floor fixtures. -----------------------------------------------------------------------

    fn floor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_FLOOR);
        let group = (seed / 23) % 4;
        let huge = match group {
            0 => 0x7e37_e43c_8800_759c, // 1e300
            1 => 0,
            2 => 0xfe37_e43c_8800_759c, // -1e300
            _ => 0x7ff0_0000_0000_0000, // +inf
        };
        c.bus.write64(FLOOR_HUGE_ADDR, huge);
        let bits = match seed % 23 {
            0 => 0x0000_0000_0000_0000u64,
            1 => 0x3fb9_9999_9999_999a,
            2 => 0x4059_c000_0000_0000,
            3 => 0xc059_c000_0000_0000,
            4 => 0x4330_0000_0000_0000,
            5 => 0x7ff0_0000_0000_0000,
            6 => 0x7ff8_0000_0000_0000,
            7 => 0xbff0_0000_0000_0000,
            8 => 0x0000_0000_0000_0001,
            9 => 0x4130_0000_0000_0000,
            10 => 0x41d0_0000_0000_0000,
            11 => 0x4270_0000_0000_0000,
            12 => 0x41d0_0000_0000_0001,
            13 => 0xc1d0_0000_0000_0001,
            14 => 0xbfe0_0000_0000_0000,
            15 => 0xbf50_0000_0000_0000,
            16 => 0xbfb9_9999_9999_999a,
            17 => 0x3fe0_0000_0000_0000,
            18 => 0x4009_21fb_5444_2d18,
            19 => 0xc009_21fb_5444_2d18,
            20 => 0x8000_0000_0000_0000,
            21 => 0xc130_0000_8000_0000,
            _ => full64(&mut r),
        };
        let x = if seed % 23 == 22 {
            match seed / 23 {
                0 => full64(&mut r),
                1 => 0xc1d0_0000_ffc0_0000, // mask_large negative, carry out of low word
                2 => 0xc140_0000_ffff_ffff, // s1 == 21, carry
                _ => full64(&mut r),
            }
        } else {
            bits
        };
        c.g[A0][0] = x;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    pair!(
        old_floor,
        new_floor,
        ssx3_ee::s15::f_0041ed60__generated,
        a_floor
    );

    /// Branches reached: s1 >= 52 with s1 != 0x400 (returns x) and s1 == 0x400 (inf/NaN,
    /// __adddf3(x, x)); 20 <= s1 < 52 with zero and nonzero masked fraction, cmp <= 0 and > 0,
    /// positive and negative high word, s1 == 20 and s1 != 20 (including low-word carry out of
    /// 0xffc00000/0xffffffff); s1 < 0 with cmp <= 0 and > 0, negative magnitude zero (-0.0) and
    /// nonzero (-1.0), nonnegative (+0); 0 <= s1 < 20 with zero/nonzero masked fraction, cmp <= 0
    /// and > 0, positive high word and negative adjustment; the huge constant read at
    /// 0x49a7f8 varied across 1e300, 0, -1e300 and +inf. Not reached: no opcode branch.
    #[test]
    fn floor_boundary() {
        fakes::boundary(old_floor, new_floor, 23 * 4 * 2, &|c, seed| {
            floor_setup(c, seed)
        });
    }
}

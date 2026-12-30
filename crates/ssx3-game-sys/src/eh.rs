//! The gcc 2.9x C++ exception-handling runtime (libgcc `__throw` and friends), native (cluster
//! n4, list `list-n4-eh-1.txt`).
//!
//! The runtime keeps its state in guest RAM that register-level code (the compiled `__throw`,
//! `__rethrow`, the sjlj landing pads, the frame registry) still reads, so every word keeps its
//! address and layout:
//!
//! * the three handler slots, `*0x453440` (terminate handler), `*0x453444` (the current thread's
//!   `__get_eh_context` getter) and `*0x453a38` (unexpected handler);
//! * the static exception context at `0x52ada0` (with its "initialised" word at `0x52adb0`);
//! * the `eh` object (`*(a0)` handler label, `+8` matcher context, `+0xc` rethrow table index),
//!   the exception tables (`{ version, size, rows of { start, end, handler, match_info } }`) and
//!   the DWARF frame states (`+4` eh table, `+0x298` cfa register, `+0x29a` return-address
//!   column, `+0x29c` one saved-tag byte per register, `0x2f0` bytes) that `throw_helper` walks
//!   and that the register-level frame registry (`__frame_state_for`) fills.
//!
//! List `list-n4-eh-3.txt` adds the throw entry points (`__throw`, `__rethrow`, `__check_eh_spec`,
//! the `__throw_bad_*` pair), the handler records (`__cp_push_exception`, `__cp_pop_exception`),
//! `__frame_state_for` and small helpers. The throws keep a real guest frame (the unwinder reads
//! the saved registers by the original layout; `__throw` lands by restoring them), and a `__throw`
//! that returns is not reproduced: it halts with a message (the code after it is entered through
//! the landing labels, `check_eh_spec_resume`).
//!
//! Every function is `fn(&mut Cpu, ..) -> R<T>`; the `*_a` functions are the thin register
//! adapters of [`TYPED`]. Calls into code that is still register-level, and into other
//! functions of this unit, go through `gcall` by address (the install table decides what they
//! reach, and the call logs of the boundary tests match the old bodies').
//!
//! Not reproduced on purpose: cycle charges, the frame bookkeeping and callee-saved register
//! saves, register garbage, and the delivery of events inside the scan loops (native code
//! charges no cycles). The two "noreturn fall-through" shapes are kept as the old bodies had
//! them, because the boundary tests drive them with callees that return: `cp_exception_info`
//! (0x412848 is `unexpected()`, which runs the handler and then falls into the next function,
//! `__cp_exception_info`, because the compiler emitted no epilogue after the noreturn call) and
//! `terminate_cpp` halts if the handler returns (the old fall-through into `set_terminate` recursed forever).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::{GuestFn, call_indirect};

use crate::abi;
use crate::call::{Unwound, gcall};
use ssx3_game_base::icall::{self, Args, Done, Out, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------
// Guest addresses.

/// `*0x453440`: the installed terminate handler (`set_terminate`).
const TERMINATE_HANDLER: u32 = 0x0045_3440;
/// `*0x453444`: the per-thread `__get_eh_context` getter (`eh_context_initialize` installs
/// `eh_context_static`).
const EH_CONTEXT_GETTER: u32 = 0x0045_3444;
/// `*0x453a38`: the installed unexpected handler (`set_unexpected`).
const UNEXPECTED_HANDLER: u32 = 0x0045_3a38;

/// The static exception context (16 bytes) and its "initialised" word.
const EH_CONTEXT: u32 = 0x0052_ada0;
const EH_CONTEXT_READY: u32 = 0x0052_adb0;
/// What `eh_context_static` links at `EH_CONTEXT + 4` (the dynamic handler chain cell).
const EH_CONTEXT_CHAIN: u32 = 0x0052_adb8;

// Functions called by address.
const ABORT: u32 = 0x0041_8790;
const GET_EH_INFO: u32 = 0x0041_0490;
const TERMINATE: u32 = 0x0041_03b0;
const TERMINATE_CPP: u32 = 0x0041_2800;
const EH_CONTEXT_STATIC: u32 = 0x0041_04e0;
const UNWINDING_CLEANUP: u32 = 0x0041_0c10;
const FIND_HANDLER: u32 = 0x0041_0930;

/// Where `cp_exception_info` ends up after its fall-through (the return address the old body
/// left in `ra`: the entry of the second function).
const CP_EXCEPTION_INFO_NEXT: u32 = 0x0041_2860;

const NO_ARGS: [u32; 0] = [];

// ---------------------------------------------------------------------------
// Field offsets (names after the gcc 2.95 sources).

/// The handler record `__get_eh_info` points at: a caught word and a use counter.
const CP_EH_CAUGHT: u32 = 0x14;
const CP_EH_COUNT: u32 = 0x20;

/// The `eh` object `throw_helper` receives.
const EH_HANDLER_LABEL: u32 = 0;
const EH_INFO: u32 = 8;
const EH_TABLE_INDEX: u32 = 0xc;

/// The exception table: rows start after an 8-byte header; `version` is `NEW_EH_RUNTIME` for the
/// new format.
const TABLE_ROWS: u32 = 8;
const NEW_EH_RUNTIME: u32 = 0xffff_fffe;
const ROW_SIZE: u32 = 16;
const ROW_END: u32 = 4;
const ROW_HANDLER: u32 = 8;
const ROW_MATCH_INFO: u32 = 0xc;
/// The start word of the closing row.
const NO_ROW: u32 = 0xffff_ffff;

/// The DWARF frame state (`frame_state`).
const FS_EH_PTR: u32 = 4;
const FS_SLOTS: u32 = 0x18;
const FS_CFA_REG: u32 = 0x298;
const FS_RETADDR_COL: u32 = 0x29a;
const FS_SAVED: u32 = 0x29c;
const FS_SIZE: u32 = 0x2f0;
/// `DWARF_FRAME_REGISTERS`.
const DWARF_REGS: u32 = 79;

/// The old `throw_helper` frame: `ustruct` at 0, `saved_ustruct` at 0x2f0 and the `cleanup`
/// word `find_exception_handler` writes at 0x5e0 (the rest of its locals are Rust values).
const THROW_FRAME: u32 = 0x6a0;
const THROW_SAVED: u32 = 0x2f0;
const THROW_CLEANUP: u32 = 0x5e0;

/// A register chain (`get_reg_addr`) visits each register at most once.
const MAX_CHAIN: u32 = 256;

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `gcall` with a fifth register argument (`t0`).
fn gcall5(c: &mut Cpu, f: u32, a: [u32; 5]) -> R<u32> {
    c.g[T0][0] = sx(a[4]);
    gcall(c, f, &a[..4])
}

// ---------------------------------------------------------------------------
// Termination.

/// `void __default_terminate(void)` (0x4103a0): `abort()`, then `__terminate()`.
pub fn default_terminate(c: &mut Cpu) -> R<()> {
    gcall(c, ABORT, NO_ARGS)?;
    gcall(c, TERMINATE, NO_ARGS)?;
    Ok(())
}

/// `void __terminate(void)` (0x4103b0): call the installed terminate handler.
pub fn terminate(c: &mut Cpu) -> R<()> {
    let handler = rd(c, TERMINATE_HANDLER);
    gcall(c, handler, NO_ARGS)?;
    Ok(())
}

/// `void terminate(void)` (0x412800, the C++ `terminate()`): call the installed handler. The
/// handler never returns in a real run. The old body fell into `set_terminate` here, which
/// itself calls `terminate()` first: an endless recursion if the handler returned, so a return
/// halts with a message instead.
pub fn terminate_cpp(c: &mut Cpu) -> R<()> {
    let handler = rd(c, TERMINATE_HANDLER);
    gcall(c, handler, NO_ARGS)?;
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, "terminate: the handler returned");
    Ok(())
}

/// `void (*set_unexpected(void (*fn)(void)))(void)` (0x412838): install `f` as the unexpected
/// handler; returns the previous one.
pub fn set_unexpected(c: &mut Cpu, f: u32) -> u32 {
    let old = rd(c, UNEXPECTED_HANDLER);
    wr(c, UNEXPECTED_HANDLER, f);
    old
}

// ---------------------------------------------------------------------------
// The per-thread exception context.

/// `void *__get_eh_context(void)` (0x410468): the current thread's context, from the getter in
/// its slot.
pub fn get_eh_context(c: &mut Cpu) -> R<u32> {
    let getter = rd(c, EH_CONTEXT_GETTER);
    gcall(c, getter, NO_ARGS)
}

/// `void *__get_eh_info(void)` (0x410490): `__get_eh_context() + 8`.
pub fn get_eh_info(c: &mut Cpu) -> R<u32> {
    let ctx = get_eh_context(c)?;
    Ok(ctx.wrapping_add(8))
}

/// `void __eh_context_initialize(void)` (0x4104b8): publish `eh_context_static` as the getter,
/// then run it and return its context block.
pub fn eh_context_initialize(c: &mut Cpu) -> R<u32> {
    wr(c, EH_CONTEXT_GETTER, EH_CONTEXT_STATIC);
    gcall(c, EH_CONTEXT_STATIC, NO_ARGS)
}

/// `void *eh_context_static(void)` (0x4104e0): the static exception context; on first use it is
/// zeroed and its second word linked to the handler chain cell.
pub fn eh_context_static(c: &mut Cpu) -> R<u32> {
    if rd(c, EH_CONTEXT_READY) == 0 {
        wr(c, EH_CONTEXT_READY, 1);
        ssx3_game_libc::mem::call_memset(c, EH_CONTEXT, 0, 0x10)?;
        wr(c, EH_CONTEXT + 4, EH_CONTEXT_CHAIN);
    }
    Ok(EH_CONTEXT)
}

/// `void *__cp_exception_info(void)` (0x412848, fused with `unexpected()`): run the unexpected
/// handler, then (the handler never returns in a real run) return `*__get_eh_info() + 8`.
pub fn cp_exception_info(c: &mut Cpu) -> R<u32> {
    let handler = rd(c, UNEXPECTED_HANDLER);
    gcall(c, handler, NO_ARGS)?;
    let info = gcall(c, GET_EH_INFO, NO_ARGS)?;
    Ok(rd(c, info).wrapping_add(8))
}

/// `void *__cp_eh_info(void)` (0x412888): `*__get_eh_info()`, the current handler record.
pub fn cp_eh_info(c: &mut Cpu) -> R<u32> {
    let info = gcall(c, GET_EH_INFO, NO_ARGS)?;
    Ok(rd(c, info))
}

/// `void *__start_cp_handler(void)` (0x4128a8): mark the current handler caught and count it;
/// returns the record.
pub fn start_cp_handler(c: &mut Cpu) -> R<u32> {
    let info = gcall(c, GET_EH_INFO, NO_ARGS)?;
    let handler = rd(c, info);
    let count = c.ld(handler.wrapping_add(CP_EH_COUNT));
    wr(c, handler.wrapping_add(CP_EH_CAUGHT), 1);
    c.sd(handler.wrapping_add(CP_EH_COUNT), count.wrapping_add(1));
    Ok(handler)
}

/// `bool uncaught_exception(void)` (0x412dd8): a handler record exists and its caught word is
/// zero.
pub fn uncaught_exception(c: &mut Cpu) -> R<u32> {
    let info = gcall(c, GET_EH_INFO, NO_ARGS)?;
    let handler = rd(c, info);
    if handler == 0 {
        return Ok(0);
    }
    Ok((rd(c, handler.wrapping_add(CP_EH_CAUGHT)) == 0) as u32)
}

/// `void *__eh_alloc(size_t n)` (0x4128e0): `malloc`, or `terminate()` when it fails.
pub fn eh_alloc(c: &mut Cpu, n: u32) -> R<u32> {
    let p = crate::malloc::call_malloc(c, n)?;
    if p == 0 {
        return gcall(c, TERMINATE_CPP, NO_ARGS);
    }
    Ok(p)
}

/// `void __eh_free(void *p)` (0x412908): `free`.
pub fn eh_free(c: &mut Cpu, p: u32) -> R<u32> {
    crate::malloc::call_free(c, p)
}

// ---------------------------------------------------------------------------
// Unwinding.

/// `uint32 decode_uleb128(const uint8 *p, uint32 *out)` (0x413b38): read the unsigned LEB128 at
/// `p`, store its value to `*out`, return the pointer past it. Groups beyond bit 31 wrap (the
/// shift count is taken modulo 32, as the compiled shift does).
pub fn decode_uleb128(c: &mut Cpu, p: u32, out: u32) -> u32 {
    let mut p = p;
    let mut byte = c.lbu(p) as u32;
    p = p.wrapping_add(1);
    let mut value = byte & 0x7f;
    let mut shift = 0u32;
    if byte & 0x80 != 0 {
        loop {
            byte = c.lbu(p) as u32;
            p = p.wrapping_add(1);
            shift += 7;
            value |= (byte & 0x7f) << (shift & 31);
            if byte & 0x80 == 0 {
                break;
            }
        }
    }
    wr(c, out, value);
    p
}

/// `void *find_exception_handler(void *pc, exception_table *table, __eh_info *eh_info,
/// int rethrow, int *cleanup)` (0x410930): the handler of the first row of the new-format
/// `table` covering `pc - 1` (for a rethrow, `pc` points at the row the throw came from and the
/// search resumes after it, at that row's end). A row without match info is a cleanup and is
/// remembered as the answer; a row whose match info the matcher in `*eh_info` accepts ends the
/// search and clears `*cleanup`. Returns the handler or 0.
pub fn find_exception_handler(
    c: &mut Cpu,
    pc: u32,
    table: u32,
    eh_info: u32,
    rethrow: bool,
    cleanup: u32,
) -> R<u32> {
    wr(c, cleanup, 1);
    if table == 0 {
        return Ok(0);
    }
    let rows = table.wrapping_add(TABLE_ROWS);
    let mut pos = 0u32;
    let pc = if rethrow {
        pos = (((pc.wrapping_sub(rows)) as i32) >> 4) as u32;
        let end = rd(c, pc.wrapping_add(ROW_END));
        let at = (pos << 4).wrapping_add(rows);
        if rd(c, at) != NO_ROW {
            pos = pos.wrapping_add(1);
        }
        end.wrapping_sub(1)
    } else {
        pc.wrapping_sub(1)
    };
    let mut row = (pos << 4).wrapping_add(rows);
    let mut found = 0u32;
    loop {
        let start = rd(c, row);
        if start == NO_ROW {
            return Ok(found);
        }
        let end = rd(c, row.wrapping_add(ROW_END));
        if pc < start || pc >= end {
            row = row.wrapping_add(ROW_SIZE);
            continue;
        }
        let info = rd(c, row.wrapping_add(ROW_MATCH_INFO));
        if info == 0 {
            if found == 0 {
                found = rd(c, row.wrapping_add(ROW_HANDLER));
            }
            row = row.wrapping_add(ROW_SIZE);
            continue;
        }
        let matcher = rd(c, eh_info);
        if matcher == 0 {
            row = row.wrapping_add(ROW_SIZE);
            continue;
        }
        if gcall(c, matcher, [eh_info, info, table])? == 0 {
            row = row.wrapping_add(ROW_SIZE);
            continue;
        }
        if found == 0 {
            found = rd(c, row.wrapping_add(ROW_HANDLER));
        }
        wr(c, cleanup, 0);
        return Ok(found);
    }
}

/// `void *get_reg_addr(uint32 reg, frame_state *area)` (0x410a78): the address of register
/// `reg`'s saved value in `area`. A register tagged 2 forwards to the register named by its
/// slot word; the register the chain ends on must be tagged 1 (saved at `*area + slot`), else
/// `abort()`.
pub fn get_reg_addr(c: &mut Cpu, reg: u32, area: u32) -> R<u32> {
    let tags = area.wrapping_add(FS_SAVED);
    let slots = area.wrapping_add(FS_SLOTS);
    let mut reg = reg;
    let mut steps = 0u32;
    while c.lb(tags.wrapping_add(reg)) as u8 == 2 {
        steps += 1;
        if steps > MAX_CHAIN {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "get_reg_addr: register chain does not end");
            return Ok(0);
        }
        reg = rd(c, slots.wrapping_add(reg << 3));
    }
    if c.lb(tags.wrapping_add(reg)) as u8 == 1 {
        let base = rd(c, area);
        let off = rd(c, slots.wrapping_add(reg << 3));
        Ok(base.wrapping_add(off))
    } else {
        crate::crt::call_abort(c)
    }
}

/// `void copy_reg(uint32 reg, frame_state *src, frame_state *dst)` (0x410b00): copy register
/// `reg`'s saved value from `src` to `dst` (16 bytes for the general registers, 4 for 31..=63,
/// 8 above). Returns `memcpy`'s result.
pub fn copy_reg(c: &mut Cpu, reg: u32, src: u32, dst: u32) -> R<u32> {
    let from = call_get_reg_addr_a(c, reg, src)?;
    let to = call_get_reg_addr_a(c, reg, dst)?;
    let size = if (reg as i32) < 31 {
        0x10u32
    } else if (reg as i32) > 63 {
        8
    } else {
        4
    };
    ssx3_game_lib::memory::call_memcpy_a(c, to, from, size)
}

/// `frame_state *next_stack_level(void *pc, frame_state *udata, frame_state *sub)` (0x410b80):
/// resolve the frame state of `pc` into `sub` (`__frame_state_for`) and advance its CFA by the
/// saved value of its CFA register in `udata` (the register's save slot when `udata` saved it,
/// else the first word of `udata`), then by the word at `+8`. Returns the frame state, or 0 at
/// the end of the chain.
pub fn next_stack_level(c: &mut Cpu, pc: u32, udata: u32, sub: u32) -> R<u32> {
    let state = call_frame_state_for_a(c, pc, sub)?;
    if state == 0 {
        return Ok(0);
    }
    let cfa_reg = c.lhu(state.wrapping_add(FS_CFA_REG)) as u32;
    let saved = c.lb(udata.wrapping_add(cfa_reg).wrapping_add(FS_SAVED)) as u8;
    let cfa = if saved != 0 {
        let at = call_get_reg_addr_a(c, cfa_reg, udata)?;
        rd(c, at)
    } else {
        rd(c, udata)
    };
    wr(c, state, cfa);
    let sum = rd(c, state).wrapping_add(rd(c, state.wrapping_add(8)));
    wr(c, state, sum);
    Ok(state)
}

/// Copy one frame state (`memcpy(dst, src, sizeof(frame_state))`, doubleword at a time).
fn copy_state(c: &mut Cpu, dst: u32, src: u32) {
    for i in 0..FS_SIZE / 8 {
        let v = c.ld(src.wrapping_add(i * 8));
        c.sd(dst.wrapping_add(i * 8), v);
    }
}

/// `void *throw_helper(eh *eh, void *pc, frame_state *my_udata, frame_state **udata_p)`
/// (0x410c18): the landing-pad search of `__throw`. Walks the frame chain from `pc` with
/// `next_stack_level`, looking each frame's exception table up (`find_exception_handler` for a
/// rethrow or a new-format table, `old_find_exception_handler` otherwise) until a non-cleanup
/// handler is found; the first cleanup seen is remembered and used when the chain ends (or, as
/// the old body did, whenever one was seen). No handler at all is `__terminate()`. The handler
/// goes to `eh->handler_label`; when it was found above the throw frame the registers saved by
/// the frames in between are copied into `my_udata` (`copy_reg`) and `*udata_p` is the frame
/// state of the handler's frame, else `my_udata`. Returns the handler.
///
/// The frame states of the walk live in guest memory (the callees fill them, and `*udata_p` may
/// end up pointing at the saved one): two in a lent block with the old frame's size and
/// offsets, and the one the caller passed in `*udata_p`.
pub fn throw_helper(c: &mut Cpu, eh: u32, pc: u32, my_udata: u32, udata_p: u32) -> R<u32> {
    lend(c, THROW_FRAME, |c, frame| {
        throw_scan(c, frame, eh, pc, my_udata, udata_p)
    })
}

fn throw_scan(
    c: &mut Cpu,
    frame: u32,
    eh: u32,
    saved_pc: u32,
    my_udata: u32,
    udata_p: u32,
) -> R<u32> {
    let cleanup = frame.wrapping_add(THROW_CLEANUP);
    let saved_ustruct = frame.wrapping_add(THROW_SAVED);
    let eh_info = rd(c, eh.wrapping_add(EH_INFO));
    let mut rethrow = rd(c, eh.wrapping_add(EH_TABLE_INDEX)) != 0;
    let mut udata = rd(c, udata_p);
    wr(c, cleanup, 0);
    // `sub_udata`: the buffer the next frame state is built in (the frame's own one first).
    let mut sub = frame;
    let mut pc = saved_pc;
    let mut handler = 0u32;
    let mut saved_state = false;
    let mut only_cleanup = false;
    let mut handler_p = 0u32;
    let mut pc_p = 0u32;

    // Search up the chain.
    loop {
        let prev = udata;
        udata = call_next_stack_level_a(c, pc, prev, sub)?;
        sub = prev;
        if udata == 0 {
            break;
        }
        let eh_ptr = rd(c, udata.wrapping_add(FS_EH_PTR));
        let new_model = eh_ptr != 0 && rd(c, eh_ptr) == NEW_EH_RUNTIME;
        handler = if rethrow {
            rethrow = false;
            let table_index = rd(c, eh.wrapping_add(EH_TABLE_INDEX));
            let h = gcall5(c, FIND_HANDLER, [table_index, eh_ptr, eh_info, 1, cleanup])?;
            wr(c, eh.wrapping_add(EH_TABLE_INDEX), 0);
            h
        } else if new_model {
            gcall5(c, FIND_HANDLER, [pc, eh_ptr, eh_info, 0, cleanup])?
        } else {
            call_old_find_exception_handler_a(c, pc, eh_ptr)?
        };
        // The flag is only written by the new-format search: after an old-format one it is
        // what an earlier search (or the entry) left.
        let is_cleanup = rd(c, cleanup) != 0;
        if handler != 0 {
            if !is_cleanup {
                only_cleanup = false;
                break;
            }
            if !saved_state {
                copy_state(c, saved_ustruct, udata);
                handler_p = handler;
                pc_p = pc;
                saved_state = true;
                only_cleanup = true;
            }
        }
        let col = c.lhu(udata.wrapping_add(FS_RETADDR_COL)) as u32;
        let at = call_get_reg_addr_a(c, col, udata)?;
        pc = rd(c, at).wrapping_sub(1);
    }

    // A cleanup seen on the way is used (and announced when nothing else was found).
    if saved_state {
        udata = saved_ustruct;
        handler = handler_p;
        pc = pc_p;
        if only_cleanup {
            gcall(c, UNWINDING_CLEANUP, NO_ARGS)?;
        }
    }
    if handler == 0 {
        gcall(c, TERMINATE, NO_ARGS)?;
    }
    wr(c, eh.wrapping_add(EH_HANDLER_LABEL), handler);

    if pc == saved_pc {
        // Found in the throw context: nothing to unwind.
        udata = my_udata;
    } else {
        // Unwind: copy every register the frames between here and the handler saved into the
        // throw context's save area.
        let handler_pc = pc;
        copy_state(c, udata, my_udata);
        pc = saved_pc;
        let mut prev = udata;
        loop {
            udata = call_next_stack_level_a(c, pc, prev, sub)?;
            sub = prev;
            let mut col = c.lhu(udata.wrapping_add(FS_RETADDR_COL)) as u32;
            for i in 0..DWARF_REGS {
                if i != col && c.lb(udata.wrapping_add(FS_SAVED).wrapping_add(i)) as u8 != 0 {
                    call_copy_reg_a(c, i, udata, my_udata)?;
                    col = c.lhu(udata.wrapping_add(FS_RETADDR_COL)) as u32;
                }
            }
            let at = call_get_reg_addr_a(c, col, udata)?;
            pc = rd(c, at).wrapping_sub(1);
            prev = udata;
            if pc == handler_pc {
                break;
            }
        }
    }
    wr(c, udata_p, udata);
    Ok(handler)
}

// ---------------------------------------------------------------------------
// LEB128, frame descriptions and the frame registry (list `list-n4-eh-2.txt`).
//
// The frame registry is a singly linked list of `object`s (head at `OBJECT_LIST`); each object
// describes the frame descriptions (FDEs) of one image. `frame_init` turns the raw FDE chain
// into a sorted array the first time `find_fde` needs it. Everything lives in guest RAM that
// the register-level `__frame_state_for` reads, so every word keeps its place.

/// `*0x52ade8`: the head of the registered objects.
const OBJECT_LIST: u32 = 0x0052_ade8;

/// The registry `object` (0x18 bytes).
const OB_PC_BEGIN: u32 = 0;
const OB_PC_END: u32 = 4;
/// The raw FDE chain.
const OB_FDE_BEGIN: u32 = 8;
/// The sorted FDE array once `frame_init` ran (before that, for a table registration, the
/// null-terminated list of raw FDE chains).
const OB_FDE_ARRAY: u32 = 0xc;
const OB_COUNT: u32 = 0x10;
const OB_NEXT: u32 = 0x14;

/// A frame description: `{ length, CIE offset, pc_begin, pc_range, .. }`.
const FDE_CIE: u32 = 4;
const FDE_PC_BEGIN: u32 = 8;
const FDE_PC_RANGE: u32 = 0xc;

/// The accumulator `frame_init` builds in its frame: the linear vector `{ array, count }` at 0,
/// the erratic vector at 8, and the pc range seen at 0x10 (begin) and 0x14 (end).
const ACC_LINEAR: u32 = 0;
const ACC_ERRATIC: u32 = 8;
const ACC_PC_BEGIN: u32 = 0x10;
const ACC_PC_END: u32 = 0x14;
const ACC_SIZE: u32 = 0x20;

const ADD_FDES: u32 = 0x0041_3f80;
const SJTHROW: u32 = 0x0041_0570;
/// Where `terminate()` ends up after its call (`__throw_bad_cast`, 0x412cd8) and the
/// dispatcher entries the exception landing pads jump into.
const THROW_BAD_CAST: u32 = 0x0041_2cd8;
const SPEC_RESUME_A: u32 = 0x0041_2ca0;
const SPEC_RESUME_B: u32 = 0x0041_2b98;

/// `int32 decode_sleb128(const uint8 **pp, int32 *out)` (0x413b80): read the signed LEB128 at
/// `p`, store its value (sign-extended from the last group when fewer than 32 bits were read)
/// to `*out`, return the pointer past it.
pub fn decode_sleb128(c: &mut Cpu, p: u32, out: u32) -> u32 {
    let mut p = p;
    let mut shift = 0u32;
    let mut value = 0u32;
    let mut byte;
    loop {
        byte = c.lbu(p) as u32;
        p = p.wrapping_add(1);
        value |= (byte & 0x7f) << (shift & 31);
        shift = shift.wrapping_add(7);
        if byte & 0x80 == 0 {
            break;
        }
    }
    if shift < 0x20 && byte & 0x40 != 0 {
        value |= u32::MAX << (shift & 31);
    }
    wr(c, out, value);
    p
}

/// `size_t count_fdes(fde *p)` (0x413f38): the number of entries of the chain at `p` that carry
/// a CIE offset and a pc (the chain ends at a zero length; the next entry is `length + 4`
/// bytes on).
pub fn count_fdes(c: &mut Cpu, first: u32) -> u32 {
    let mut p = first;
    let mut len = rd(c, p);
    let mut n = 0u32;
    if len == 0 {
        return 0;
    }
    loop {
        if rd(c, p.wrapping_add(FDE_CIE)) != 0 && rd(c, p.wrapping_add(FDE_PC_BEGIN)) != 0 {
            n = n.wrapping_add(1);
        }
        let next = p.wrapping_add(len).wrapping_add(4);
        len = rd(c, next);
        p = next;
        if len == 0 {
            break;
        }
    }
    n
}

/// The pc of an FDE pointer (the sort key).
fn fde_pc(c: &mut Cpu, fde: u32) -> u32 {
    rd(c, fde.wrapping_add(FDE_PC_BEGIN))
}

/// `a.pc - b.pc > 0` as the compiled signed difference.
fn fde_after(c: &mut Cpu, a: u32, b: u32) -> bool {
    (fde_pc(c, a).wrapping_sub(fde_pc(c, b)) as i32) > 0
}

/// `void fde_merge(fde_vector *dst, fde_vector *src)` (0x413bd0): merge the sorted `src` into
/// the sorted `dst` in place, from the back (`dst`'s array has room for both); an empty `src`
/// changes nothing.
pub fn fde_merge(c: &mut Cpu, dst: u32, src: u32) {
    let n = rd(c, src.wrapping_add(4));
    if n == 0 {
        return;
    }
    let dst_count = rd(c, dst.wrapping_add(4));
    let base = rd(c, dst);
    let sarr = rd(c, src);
    let at = |i: u32| base.wrapping_add(i.wrapping_mul(4));
    // Dst elements not yet placed.
    let mut left = dst_count;
    let mut k = n;
    while k != 0 {
        k -= 1;
        let cur = rd(c, sarr.wrapping_add(k.wrapping_mul(4)));
        if left != 0 {
            let last = rd(c, at(left - 1));
            if fde_after(c, last, cur) {
                // Shift the dst elements above `cur` up.
                let mut slot = k.wrapping_add(left);
                loop {
                    let v = rd(c, at(left - 1));
                    wr(c, at(slot), v);
                    left -= 1;
                    slot = slot.wrapping_sub(1);
                    if left == 0 {
                        break;
                    }
                    let next = rd(c, at(left - 1));
                    if !fde_after(c, next, cur) {
                        break;
                    }
                }
            }
        }
        wr(c, at(left.wrapping_add(k)), cur);
    }
    wr(c, dst.wrapping_add(4), dst_count.wrapping_add(n));
}

/// `void fde_split(fde_vector *linear, fde_vector *erratic)` (0x4149f0): walk the FDEs in
/// order; an entry whose pc is below the chain of the entries kept so far moves them (and
/// nulls their slots) into `erratic`, so what stays is sorted; then compact the survivors and
/// store their count to `linear`'s count word.
pub fn fde_split(c: &mut Cpu, accu: u32, out: u32) {
    const NONE: u32 = 0xffff_ffff;
    let count = rd(c, accu.wrapping_add(4));
    if count > 0x0100_0000 {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "fde_split: implausible FDE count");
        return;
    }
    // `marker[i]`: the entry kept before `i` in its chain (the old body kept it on the stack).
    let mut marker = vec![0u32; count as usize];
    let mut prev = NONE;
    for i in 0..count {
        let arr = rd(c, accu);
        let mut chain = prev;
        if chain != NONE {
            let fi = rd(c, arr.wrapping_add(i.wrapping_mul(4)));
            let fp = rd(c, arr.wrapping_add(chain.wrapping_mul(4)));
            if (fde_pc(c, fi).wrapping_sub(fde_pc(c, fp)) as i32) < 0 {
                let out_arr = rd(c, out);
                loop {
                    let n = rd(c, out.wrapping_add(4));
                    let moved = rd(c, arr.wrapping_add(chain.wrapping_mul(4)));
                    wr(c, out_arr.wrapping_add(n.wrapping_mul(4)), moved);
                    wr(c, out.wrapping_add(4), n.wrapping_add(1));
                    let next = marker[chain as usize];
                    wr(c, arr.wrapping_add(chain.wrapping_mul(4)), 0);
                    chain = next;
                    if chain == NONE {
                        break;
                    }
                    let fi = rd(c, arr.wrapping_add(i.wrapping_mul(4)));
                    let fc = rd(c, arr.wrapping_add(chain.wrapping_mul(4)));
                    if (fde_pc(c, fi).wrapping_sub(fde_pc(c, fc)) as i32) >= 0 {
                        break;
                    }
                }
            }
        }
        marker[i as usize] = chain;
        prev = i;
    }
    // Compact the survivors.
    let arr = rd(c, accu);
    let mut kept = 0u32;
    for i in 0..count {
        let v = rd(c, arr.wrapping_add(i.wrapping_mul(4)));
        if v != 0 {
            wr(c, arr.wrapping_add(kept.wrapping_mul(4)), v);
            kept += 1;
        }
    }
    wr(c, accu.wrapping_add(4), kept);
}

/// Sift `a[i]` down in the max-heap `a[0..n]` (keyed on the FDE pc).
fn downheap(c: &mut Cpu, a: u32, i: u32, n: u32) {
    let at = |i: u32| a.wrapping_add(i.wrapping_mul(4));
    let mut i = i;
    loop {
        let left = i.wrapping_mul(2).wrapping_add(1);
        if left >= n {
            return;
        }
        let right = left.wrapping_add(1);
        if right < n {
            let l = rd(c, at(left));
            let r = rd(c, at(right));
            if fde_after(c, r, l) {
                let ai = rd(c, at(i));
                if fde_after(c, r, ai) {
                    wr(c, at(i), r);
                    wr(c, at(right), ai);
                    i = right;
                    continue;
                }
            }
        }
        let l = rd(c, at(left));
        let ai = rd(c, at(i));
        if fde_after(c, l, ai) {
            wr(c, at(i), l);
            wr(c, at(left), ai);
            i = left;
        } else {
            return;
        }
    }
}

/// `fde **end_fde_sort(fde_accumulator *accu, size_t count)` (0x413cd0): split the unsorted
/// FDEs (`fde_split`), heap-sort the erratic ones, merge them back into the linear vector,
/// free the erratic array and return the linear array. A count that does not add up aborts.
pub fn end_fde_sort(c: &mut Cpu, accu: u32, count: u32) -> R<u32> {
    let erratic = accu.wrapping_add(ACC_ERRATIC);
    let linear = rd(c, accu.wrapping_add(4));
    if linear != count {
        gcall(c, ABORT, NO_ARGS)?;
    }
    call_fde_split_a(c, accu, erratic)?;
    let kept = rd(c, accu.wrapping_add(4));
    let moved = rd(c, accu.wrapping_add(0xc));
    if kept.wrapping_add(moved) != linear {
        gcall(c, ABORT, NO_ARGS)?;
    }
    let a = rd(c, erratic);
    let n = rd(c, erratic.wrapping_add(4));
    let at = |i: u32| a.wrapping_add(i.wrapping_mul(4));
    for i in (0..n).rev() {
        downheap(c, a, i, n);
    }
    if n >= 2 {
        let mut m = n;
        loop {
            m -= 1;
            let (x, y) = (rd(c, at(0)), rd(c, at(m)));
            wr(c, at(0), y);
            wr(c, at(m), x);
            if m <= 1 {
                break;
            }
            downheap(c, a, 0, m);
        }
    }
    call_fde_merge_a(c, accu, erratic)?;
    let free_me = rd(c, accu.wrapping_add(8));
    crate::malloc::call_free(c, free_me)?;
    Ok(rd(c, accu))
}

/// `void frame_init(object *ob)` (0x414008): count the FDEs of the object (one raw chain, or
/// the null-terminated list of chains), build the accumulator (two `malloc`ed vectors, the pc
/// range starting at `~0`/`0`), add every chain (`add_fdes`), sort (`end_fde_sort`) and store
/// the sorted array, the pc end and the pc begin into the object.
pub fn frame_init(c: &mut Cpu, ob: u32) -> R<()> {
    let tables = rd(c, ob.wrapping_add(OB_FDE_ARRAY));
    let mut count = 0u32;
    if tables != 0 {
        let mut p = tables;
        if rd(c, p) != 0 {
            loop {
                let chain = rd(c, p);
                p = p.wrapping_add(4);
                count = count.wrapping_add(call_count_fdes_a(c, chain)?);
                if rd(c, p) == 0 {
                    break;
                }
            }
        }
    } else {
        let chain = rd(c, ob.wrapping_add(OB_FDE_BEGIN));
        count = call_count_fdes_a(c, chain)?;
    }
    wr(c, ob.wrapping_add(OB_COUNT), count);
    // The accumulator is guest memory the register-level `add_fdes` writes through.
    lend(c, ACC_SIZE, |c, acc| frame_init_build(c, ob, acc, count))
}

fn frame_init_build(c: &mut Cpu, ob: u32, acc: u32, count: u32) -> R<()> {
    let size = count << 2;
    let linear = crate::malloc::call_malloc(c, size)?;
    wr(c, acc.wrapping_add(ACC_LINEAR), linear);
    let erratic = crate::malloc::call_malloc(c, size)?;
    wr(c, acc.wrapping_add(ACC_ERRATIC), erratic);
    wr(c, acc.wrapping_add(ACC_PC_BEGIN), 0xffff_ffff);
    wr(c, acc.wrapping_add(ACC_LINEAR + 4), 0);
    wr(c, acc.wrapping_add(ACC_ERRATIC + 4), 0);
    wr(c, acc.wrapping_add(ACC_PC_END), 0);
    let (pc_begin, pc_end) = (acc.wrapping_add(ACC_PC_BEGIN), acc.wrapping_add(ACC_PC_END));
    let tables = rd(c, ob.wrapping_add(OB_FDE_ARRAY));
    if tables != 0 {
        let mut p = tables;
        if rd(c, p) != 0 {
            loop {
                let chain = rd(c, p);
                gcall(c, ADD_FDES, [chain, acc, pc_begin, pc_end])?;
                p = p.wrapping_add(4);
                if rd(c, p) == 0 {
                    break;
                }
            }
        }
    } else {
        let chain = rd(c, ob.wrapping_add(OB_FDE_BEGIN));
        gcall(c, ADD_FDES, [chain, acc, pc_begin, pc_end])?;
    }
    let sorted = call_end_fde_sort_a(c, acc, count)?;
    let begin = rd(c, pc_begin);
    let end = rd(c, pc_end);
    wr(c, ob.wrapping_add(OB_FDE_ARRAY), sorted);
    wr(c, ob.wrapping_add(OB_PC_END), end);
    wr(c, ob.wrapping_add(OB_PC_BEGIN), begin);
    Ok(())
}

/// `fde *find_fde(void *pc)` (0x414148): the FDE covering `pc`, or 0. Walks the registry,
/// initialising each object once (`frame_init`, signalled by a zero `pc_begin`), skips the
/// objects whose pc range misses, and binary-searches the sorted array of the first that
/// covers it.
pub fn find_fde(c: &mut Cpu, pc: u32) -> R<u32> {
    let mut ob = rd(c, OBJECT_LIST);
    while ob != 0 {
        if rd(c, ob.wrapping_add(OB_PC_BEGIN)) == 0 {
            call_frame_init_a(c, ob)?;
        }
        let begin = rd(c, ob.wrapping_add(OB_PC_BEGIN));
        let end = rd(c, ob.wrapping_add(OB_PC_END));
        if pc < begin || pc >= end {
            ob = rd(c, ob.wrapping_add(OB_NEXT));
            continue;
        }
        let mut hi = rd(c, ob.wrapping_add(OB_COUNT));
        let array = rd(c, ob.wrapping_add(OB_FDE_ARRAY));
        let mut lo = 0u32;
        if hi == 0 {
            return Ok(0);
        }
        loop {
            let mid = lo.wrapping_add(hi) >> 1;
            let fde = rd(c, array.wrapping_add(mid.wrapping_mul(4)));
            let start = rd(c, fde.wrapping_add(FDE_PC_BEGIN));
            if pc < start {
                hi = mid;
            } else {
                let range = rd(c, fde.wrapping_add(FDE_PC_RANGE));
                lo = mid.wrapping_add(1);
                if pc < start.wrapping_add(range) {
                    return Ok(fde);
                }
            }
            if lo >= hi {
                return Ok(0);
            }
        }
    }
    Ok(0)
}

/// `void (*set_terminate(void (*f)(void)))(void)` (0x412818): the old body began by calling
/// `terminate()` (the compiler's fall-through from the noreturn call above it), then swapped
/// the handler slot; kept as it was (the call does not return in a real run). Returns the
/// previous handler.
pub fn set_terminate(c: &mut Cpu, f: u32) -> R<u32> {
    gcall(c, TERMINATE_CPP, NO_ARGS)?;
    let old = rd(c, TERMINATE_HANDLER);
    wr(c, TERMINATE_HANDLER, f);
    Ok(old)
}

/// `void __uncatch_exception(void)` (0x412af0): clear the caught word of the current handler
/// record; with no record, `terminate()` (which does not return; the store then goes through
/// what it answered, as the old body did). Returns the record.
pub fn uncatch_exception(c: &mut Cpu) -> R<u32> {
    let info = gcall(c, GET_EH_INFO, NO_ARGS)?;
    let mut rec = rd(c, info);
    if rec == 0 {
        rec = gcall(c, TERMINATE_CPP, NO_ARGS)?;
    }
    wr(c, rec.wrapping_add(CP_EH_CAUGHT), 0);
    Ok(rec)
}

/// `void __register_frame_info(void *begin, object *ob)` (0x4146d0): link `ob` at the head of
/// the registry with `begin` as its raw FDE chain.
pub fn register_frame_info(c: &mut Cpu, begin: u32, ob: u32) {
    let head = rd(c, OBJECT_LIST);
    wr(c, ob.wrapping_add(OB_FDE_BEGIN), begin);
    wr(c, ob.wrapping_add(OB_NEXT), head);
    wr(c, OBJECT_LIST, ob);
    wr(c, ob.wrapping_add(OB_PC_END), 0);
    wr(c, ob.wrapping_add(OB_PC_BEGIN), 0);
    wr(c, ob.wrapping_add(OB_FDE_ARRAY), 0);
    wr(c, ob.wrapping_add(OB_COUNT), 0);
}

/// `void __register_frame(void *begin)` (0x4146f8): `__register_frame_info(begin, malloc(0x18))`.
pub fn register_frame(c: &mut Cpu, begin: u32) -> R<()> {
    let ob = crate::malloc::call_malloc(c, 0x18)?;
    call_register_frame_info_a(c, begin, ob)?;
    Ok(())
}

/// `void __register_frame_info_table(void *begin, object *ob)` (0x414728): as
/// `register_frame_info`, but `begin` is the list of FDE chains (the array slot).
pub fn register_frame_info_table(c: &mut Cpu, begin: u32, ob: u32) {
    let head = rd(c, OBJECT_LIST);
    wr(c, ob.wrapping_add(OB_FDE_ARRAY), begin);
    wr(c, ob.wrapping_add(OB_NEXT), head);
    wr(c, OBJECT_LIST, ob);
    wr(c, ob.wrapping_add(OB_FDE_BEGIN), begin);
    wr(c, ob.wrapping_add(OB_PC_END), 0);
    wr(c, ob.wrapping_add(OB_PC_BEGIN), 0);
    wr(c, ob.wrapping_add(OB_COUNT), 0);
}

/// `void __register_frame_table(void *begin)` (0x414750).
pub fn register_frame_table(c: &mut Cpu, begin: u32) -> R<()> {
    let ob = crate::malloc::call_malloc(c, 0x18)?;
    call_register_frame_info_table_a(c, begin, ob)?;
    Ok(())
}

/// `void __deregister_frame(void *begin)` (0x4147f8): unlink the object
/// (`__deregister_frame_info`) and free it.
pub fn deregister_frame(c: &mut Cpu, begin: u32) -> R<u32> {
    let ob = call_deregister_frame_info_a(c, begin)?;
    crate::malloc::call_free(c, ob)
}

/// `int __eh_rtime_match(void *type)` (0x410800): ask the matcher of the current handler
/// record (its first word) whether `type` matches: 1 or 0; no matcher is 0 without a call.
pub fn eh_rtime_match(c: &mut Cpu, ty: u32) -> R<u32> {
    let info = gcall(c, GET_EH_INFO, NO_ARGS)?;
    let rec = rd(c, info);
    let matcher = rd(c, rec);
    if matcher == 0 {
        return Ok(0);
    }
    let r = gcall(c, matcher, [rec, ty, 0])?;
    Ok((r != 0) as u32)
}

/// The landing pad at 0x412cb4: `__cp_pop_exception(s4)`, then into the dispatcher at 0x412ca0.
/// Register-level by nature (`s4` is the pad's own); the jump keeps `ra` where the call left it.
pub fn eh_pop_then_dispatch(c: &mut Cpu) -> R<()> {
    let s4 = c.g[S4][0] as u32;
    call_cp_pop_exception_a(c, s4)?;
    c.g[RA][0] = sx(0x0041_2cbc);
    c.pc = SPEC_RESUME_A;
    call_indirect(c, SPEC_RESUME_A);
    Ok(())
}

/// The tail jump at 0x412cc4 into the dispatcher at 0x412b98 (`ra` untouched).
pub fn eh_resume_412b98(c: &mut Cpu) {
    c.pc = SPEC_RESUME_B;
    call_indirect(c, SPEC_RESUME_B);
}

/// The landing pad at 0x412ccc: `terminate()`, then the tail call to `__throw_bad_cast`.
pub fn eh_terminate_bad_cast(c: &mut Cpu) -> R<()> {
    gcall(c, TERMINATE_CPP, NO_ARGS)?;
    c.g[RA][0] = sx(0x0041_2cd4);
    c.pc = THROW_BAD_CAST;
    call_indirect(c, THROW_BAD_CAST);
    Ok(())
}

// ---------------------------------------------------------------------------
// setjmp/longjmp throws.
//
// The handler chain of the thread's exception context (`*(ctx + 4)`) is a list of
// `{ next, func, arg }` cleanup links hanging off `{ next, _, fp, label, sp }` jump nodes. A
// throw links a node of its own at the head, runs the cleanup links (`func(arg, 2, &link)`,
// each unlinking itself first), restores the chain, then pops the node it finds and
// longjmps: `fp`, `sp` from the node and a jump to its label (or, for the throw's own label,
// a restart). The nodes live in guest stack frames that the register-level landing pads read.

/// The frame of `__sjthrow` / `__sjpopnthrow` (`ustruct` node at 0, the rest saved registers).
const SJ_FRAME: u32 = 0x750;
/// Jump node fields.
const JN_NEXT: u32 = 0;
const JN_FP: u32 = 8;
const JN_LABEL: u32 = 0xc;
const JN_SP: u32 = 0x10;
/// The labels the throws store in their own node.
const SJTHROW_LABEL: u32 = 0x0041_0628;
const SJPOPNTHROW_LABEL: u32 = 0x0041_0790;
const SJ_LINK_FUNC: u32 = 4;
const SJ_LINK_ARG: u32 = 8;

/// Fill the node of a throw at `at` (previous chain `chain`, its landing `label`, `sp = at`).
fn sj_node(c: &mut Cpu, at: u32, chain: u32, label: u32) {
    wr(c, at.wrapping_add(JN_NEXT), chain);
    wr(c, at.wrapping_add(4), 0);
    wr(c, at.wrapping_add(JN_FP), at);
    wr(c, at.wrapping_add(JN_LABEL), label);
    wr(c, at.wrapping_add(JN_SP), at);
}

/// Run the cleanup links hanging off the first link cell `link`, then put `saved` back as the
/// chain head `head`.
fn sj_cleanups(c: &mut Cpu, head: u32, link: u32, saved: u32) -> R<()> {
    let mut cur = rd(c, link);
    while cur != 0 {
        let next = rd(c, cur);
        let arg = rd(c, cur.wrapping_add(SJ_LINK_ARG));
        let func = rd(c, cur.wrapping_add(SJ_LINK_FUNC));
        wr(c, link, next);
        gcall(c, func, [arg, 2, link])?;
        cur = rd(c, link);
    }
    wr(c, head, saved);
    Ok(())
}

/// `void __sjthrow(void)` (0x410570): deliver the pending exception to the current thread's
/// chain of jump nodes. If the chain has cleanup links, a node of this frame goes in front
/// while they run (`SJTHROW_LABEL`). Then the first node of the chain is popped (its `next`
/// becomes the head; with no node, or no handler context, `__terminate()` first) and control
/// longjmps to it: `fp`, `sp` from the node, a jump to its label, or a restart of this
/// function when the label is its own entry. Does not return.
///
/// The node this function links in front is guest memory (the chain head points at it while
/// the cleanups run, and a landing at its label restores `sp` from it): a lent block of the old
/// frame's size, the node at its start. The longjmp itself (`fp`, `sp` from the popped node)
/// happens after it.
///
/// Not reproduced: the callee-saved register saves in the frame (nothing reads them: the
/// frame is abandoned by the longjmp).
pub fn sjthrow(c: &mut Cpu) -> R<()> {
    loop {
        let (node, head) = lend(c, SJ_FRAME, |c, fp| -> R<(u32, u32)> {
            c.g[FP][0] = sx(fp);
            let getter = rd(c, EH_CONTEXT_GETTER);
            let ctx = gcall(c, getter, NO_ARGS)?;
            let head = ctx.wrapping_add(4);
            let chain = rd(c, head);
            let link = chain.wrapping_add(4);
            if rd(c, link) != 0 {
                sj_node(c, fp, chain, SJTHROW_LABEL);
                wr(c, head, fp);
                sj_cleanups(c, head, link, chain)?;
            }
            let mut node = 0;
            let mut found = false;
            if rd(c, ctx.wrapping_add(8)) != 0 {
                node = rd(c, head);
                found = rd(c, node.wrapping_add(JN_NEXT)) != 0;
            }
            if !found {
                gcall(c, TERMINATE, NO_ARGS)?;
                node = rd(c, head);
            }
            Ok((node, head))
        })?;
        let next = rd(c, node.wrapping_add(JN_NEXT));
        wr(c, head, next);
        let new_fp = rd(c, node.wrapping_add(JN_FP));
        let target = rd(c, node.wrapping_add(JN_LABEL));
        let new_sp = rd(c, node.wrapping_add(JN_SP));
        c.g[FP][0] = sx(new_fp);
        c.g[SP][0] = sx(new_sp);
        c.g[A0][0] = sx(node);
        c.g[A1][0] = sx(head);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[V0][0] = sx(target);
        c.g[V1][0] = sx(node.wrapping_add(8));
        if target == SJTHROW {
            continue;
        }
        c.jump_out(target, SJTHROW, 0x0041_06e8);
        return Ok(());
    }
}

/// `void __sjpopnthrow(void)` (0x4106e8): as `__sjthrow` but the node it links in front has
/// `SJPOPNTHROW_LABEL`, the chain head is dropped to the next node afterwards and the work is
/// done by `__sjthrow` (a call); the old body then fell through into `__eh_rtime_match`
/// (the compiler's no-epilogue shape after a noreturn call), which halts here.
///
/// The node is lent only while the cleanups run (the chain head points at it then); it is
/// unlinked again before the call to `__sjthrow`, which is made from the caller's `sp`: a lent
/// block would put `sp` back over the one the longjmp left.
pub fn sjpopnthrow(c: &mut Cpu) -> R<()> {
    let head = lend(c, SJ_FRAME, |c, sp| -> R<u32> {
        let getter = rd(c, EH_CONTEXT_GETTER);
        let ctx = gcall(c, getter, NO_ARGS)?;
        let head = ctx.wrapping_add(4);
        let chain = rd(c, head);
        let link = chain.wrapping_add(4);
        if rd(c, link) != 0 {
            sj_node(c, sp, chain, SJPOPNTHROW_LABEL);
            wr(c, head, sp);
            sj_cleanups(c, head, link, chain)?;
        }
        Ok(head)
    })?;
    let node = rd(c, head);
    let next = rd(c, node.wrapping_add(JN_NEXT));
    wr(c, head, next);
    gcall(c, SJTHROW, NO_ARGS)?;
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, "__sjpopnthrow: __sjthrow returned");
    Ok(())
}

// ---------------------------------------------------------------------------
// List n4-eh-3: the throw entry points, handler records, the frame state resolver.
//
// `__throw`, `__rethrow`, `__check_eh_spec` and the `__throw_bad_*` functions keep a real guest
// frame: the register-level unwinder (`throw_helper` and `copy_reg`) reads their saved registers
// from it by the frame layout of the original code, and `__throw` lands by restoring the
// registers from it. Their locals are Rust values; only the words a register-level callee takes
// a pointer to or a landing pad reads stay in the frame.

const THROW: u32 = 0x0041_0f48;
const EH_ALLOC: u32 = 0x0041_28e0;
const CP_PUSH_EXCEPTION: u32 = 0x0041_2998;
const UNCATCH_EXCEPTION: u32 = 0x0041_2af0;
const CP_EXCEPTION_INFO: u32 = 0x0041_2848;
const START_CP_HANDLER: u32 = 0x0041_28a8;
/// `__tf13bad_exception`: the type information of `bad_exception`.
const BAD_EXCEPTION_TYPE: u32 = 0x0041_2e80;
const TYPE_MATCH_RTTI: u32 = 0x0041_5260;
const EXTRACT_CIE_INFO: u32 = 0x0041_4230;
const EXECUTE_CFA_INSN: u32 = 0x0041_4338;

/// Open a frame of `size` bytes (`sp -= size`) that is never closed; returns the new `sp`.
///
/// Only for the two functions that throw out of their own frame (`__throw_bad_*` and
/// `__check_eh_spec`): the landing pads run in that frame (the unwinder restores `sp` into it
/// and `__throw`'s stub adds the cfa difference to the `sp` it left), so the frame must stay
/// open across the unwinding call. `scratch::lend` would put `sp` back over it.
fn open_frame(c: &mut Cpu, size: u32) -> u32 {
    let sp = (c.g[SP][0] as u32).wrapping_sub(size);
    c.g[SP][0] = sx(sp);
    sp
}

/// A call whose return address is `ret`, a label inside the calling function: a throw through
/// it finds the handler rows of that function (`gcall` returns to a fixed job address).
fn call_at(c: &mut Cpu, f: u32, ret: u32, a: &[u32]) -> R<u32> {
    debug_assert!(a.len() <= 4, "call_at sets a0..a3 only");
    Ok(icall(c, f, &Args::words(a).returning_to(ret))?.word())
}

/// Copy `n` bytes (a multiple of 16) the way the compiled copy loops do: four doublewords
/// loaded, then four stored; the last 16 bytes two and two.
fn copy_batched(c: &mut Cpu, dst: u32, src: u32, n: u32) {
    let mut at = 0;
    while at + 0x10 <= n {
        let words = ((n - at).min(0x20) / 8) as usize;
        let mut w = [0u64; 4];
        for (i, v) in w.iter_mut().enumerate().take(words) {
            *v = c.ld(src.wrapping_add(at + 8 * i as u32));
        }
        for (i, v) in w.iter().enumerate().take(words) {
            c.sd(dst.wrapping_add(at + 8 * i as u32), *v);
        }
        at += 8 * words as u32;
    }
}

/// `short __get_eh_table_version(void *table)` (0x410848): the halfword at `table + 6`.
pub fn get_eh_table_version(c: &mut Cpu, table: u32) -> u32 {
    c.lh(table.wrapping_add(6)) as u32
}

/// `short __get_eh_table_language(void *table)` (0x410850): the halfword at `table + 4`.
pub fn get_eh_table_language(c: &mut Cpu, table: u32) -> u32 {
    c.lh(table.wrapping_add(4)) as u32
}

/// `void __unwinding_cleanup(void)` (0x410c10): a marker the debugger breaks on; does nothing.
pub fn unwinding_cleanup() {}

/// `void *new_eh_context(void)` (0x410410): a zeroed 0x18-byte exception context whose second
/// word points 0x10 into it; `malloc` failing is `__terminate()` (and the function carries on
/// with the null block, as the old body did).
pub fn new_eh_context(c: &mut Cpu) -> R<u32> {
    let p = crate::malloc::call_malloc(c, 0x18)?;
    if p == 0 {
        call_terminate_a(c)?;
    }
    ssx3_game_libc::mem::call_memset(c, p, 0, 0x18)?;
    wr(c, p.wrapping_add(4), p.wrapping_add(0x10));
    Ok(p)
}

/// `void *old_find_exception_handler(void *pc, old_exception_table *table)` (0x410858): the
/// handler of the best row covering `pc` in the old-format table (12-byte rows `{ start, end,
/// handler }` up to a row starting at -1; the table is not sorted, so the best row is the
/// covering one that nests inside the earlier best, and a row starting after `pc` ends the scan
/// once there is a best). 0 for no table or no row.
pub fn old_find_exception_handler(c: &mut Cpu, pc: u32, table: u32) -> u32 {
    if table == 0 {
        return 0;
    }
    let mut best: i32 = -1;
    let mut pos = 0u32;
    loop {
        let row = table.wrapping_add(pos.wrapping_mul(12));
        let start = rd(c, row);
        if start == NO_ROW {
            break;
        }
        let end = rd(c, row.wrapping_add(4));
        if pc >= start && pc < end {
            let nests = best < 0 || {
                let b = table.wrapping_add((best as u32).wrapping_mul(12));
                end <= rd(c, b.wrapping_add(4)) && start >= rd(c, b)
            };
            if nests {
                best = pos as i32;
            }
        } else if best >= 0 && pc < start {
            break;
        }
        pos = pos.wrapping_add(1);
    }
    if best < 0 {
        return 0;
    }
    let b = table.wrapping_add((best as u32).wrapping_mul(12));
    rd(c, b.wrapping_add(8))
}

// ---- __throw / __rethrow

/// The frame of `__throw` (and, with every saved-register offset 0x10 higher and a 0x700-byte
/// frame, `__rethrow`): the frame state `ustruct` at 0, `my_ustruct` (the throw context's copy
/// the landing registers come from) at 0x2f0, the cell holding the current frame state pointer
/// at 0x5e0 (`throw_helper` takes its address), then the saved registers.
const TF_MY_USTRUCT: u32 = 0x2f0;
const TF_USTRUCT_CELL: u32 = 0x5e0;

struct ThrowShape {
    size: u32,
    /// Added to the saved-register offsets of `__throw`.
    bias: u32,
    /// A code address inside the function, the `pc` handed to `__frame_state_for`.
    fsf_pc: u32,
    /// The landing stub (`sp += v1; jump a0`) the saved return address is replaced with.
    stub: u32,
}

const THROW_SHAPE: ThrowShape = ThrowShape {
    size: 0x6f0,
    bias: 0,
    fsf_pc: 0x0041_0fec,
    stub: 0x0041_10b8,
};
const RETHROW_SHAPE: ThrowShape = ThrowShape {
    size: 0x700,
    bias: 0x10,
    fsf_pc: 0x0041_11d4,
    stub: 0x0041_12a0,
};

/// Offsets of the saved registers: `s0..s7` at 0x5f0 + 0x10 k, `fp` at 0x670, `ra` at 0x680,
/// `f20..f31` at 0x690 + 8 (n - 20).
const TF_SAVE_S0: u32 = 0x5f0;
const TF_SAVE_FP: u32 = 0x670;
const TF_SAVE_RA: u32 = 0x680;
const TF_SAVE_F20: u32 = 0x690;

/// `__throw` (`eh_arg` None) and `__rethrow(eh)`: resolve the frame state of the caller, snapshot
/// the register window of the throw frame, run `throw_helper` to find the landing pad, then
/// leave through the stub with the registers of the landing frame: `a0` the handler, `v1` the
/// stack adjustment (`cfa` difference), `v0` the exception context; `sp` and the callee-saved
/// registers restored from the (possibly rewritten) frame, `ra`/`pc` the stub. Does not return.
fn throw_core(c: &mut Cpu, shape: &ThrowShape, eh_arg: Option<u32>) -> R<()> {
    let entry_sp = c.g[SP][0] as u32;
    lend(c, shape.size, |c, frame| {
        throw_frame(c, shape, eh_arg, entry_sp, frame)
    })
}

/// The body of [`throw_core`] in its frame (`entry_sp - size`, the layout the unwinder reads).
fn throw_frame(
    c: &mut Cpu,
    shape: &ThrowShape,
    eh_arg: Option<u32>,
    entry_sp: u32,
    frame: u32,
) -> R<()> {
    let b = shape.bias;
    for k in 0..8u32 {
        let v = c.g[S0 + k as usize][0];
        c.sd(frame + TF_SAVE_S0 + b + 0x10 * k, v);
    }
    let v = c.g[FP][0];
    c.sd(frame + TF_SAVE_FP + b, v);
    let v = c.g[RA][0];
    c.sd(frame + TF_SAVE_RA + b, v);
    for n in 20..32u32 {
        c.swc1(n as usize, frame + TF_SAVE_F20 + b + 8 * (n - 20));
    }

    let getter = rd(c, EH_CONTEXT_GETTER);
    let ctx = gcall(c, getter, NO_ARGS)?;
    let my_ustruct = frame + TF_MY_USTRUCT;
    let cell = frame + TF_USTRUCT_CELL;
    wr(c, cell, frame);
    if rd(c, ctx.wrapping_add(EH_INFO)) == 0 {
        gcall(c, TERMINATE, NO_ARGS)?;
    }
    if let Some(eh) = eh_arg {
        wr(c, ctx.wrapping_add(EH_TABLE_INDEX), eh);
    }
    // The frame state of the caller, built in this frame (`ustruct`).
    let at = rd(c, cell);
    let state = call_frame_state_for_a(c, shape.fsf_pc, at)?;
    wr(c, cell, state);
    if state == 0 {
        gcall(c, TERMINATE, NO_ARGS)?;
    }
    // Snapshot: the throw frame's cfa is the entry `sp`; keep a copy of the state.
    let state = rd(c, cell);
    wr(c, state, entry_sp);
    copy_batched(c, my_ustruct, state, FS_SIZE);

    let ra = rd(c, frame + TF_SAVE_RA + b);
    let handler = call_throw_helper_a(c, ctx, ra.wrapping_sub(1), my_ustruct, cell)?;

    // Land: the stack adjustment is the cfa of the handler's frame less ours; the saved return
    // address becomes the landing stub.
    let landed = rd(c, cell);
    let adjust = rd(c, landed).wrapping_sub(rd(c, my_ustruct));
    wr(c, frame + TF_SAVE_RA + b, shape.stub);
    for k in 0..8u32 {
        c.g[S0 + k as usize][0] = c.ld(frame + TF_SAVE_S0 + b + 0x10 * k);
    }
    c.g[FP][0] = c.ld(frame + TF_SAVE_FP + b);
    c.g[RA][0] = c.ld(frame + TF_SAVE_RA + b);
    for n in 20..32u32 {
        c.lwc1(n as usize, frame + TF_SAVE_F20 + b + 8 * (n - 20));
    }
    // `sp` goes back to the entry `sp` (`frame + size`) when the lent frame ends.
    c.g[A0][0] = sx(handler);
    c.g[V0][0] = sx(ctx);
    c.g[V1][0] = sx(adjust);
    c.pc = c.g[RA][0] as u32;
    Ok(())
}

/// `void __throw(void)` (0x410f48): throw the pending exception (see [`throw_core`]).
pub fn throw_(c: &mut Cpu) -> R<()> {
    throw_core(c, &THROW_SHAPE, None)
}

/// `void __rethrow(void *eh)` (0x411128): as `__throw`, with `eh` stored as the context's table
/// index so the search resumes at the row the exception came from.
pub fn rethrow(c: &mut Cpu, eh: u32) -> R<()> {
    throw_core(c, &RETHROW_SHAPE, Some(eh))
}

// ---- catch handler records

/// The type matcher a pushed handler record carries (`__cplus_type_matcher`).
const CPLUS_TYPE_MATCHER: u32 = 0x0041_2928;

/// Fields of the handler record `__cp_push_exception` builds (0x30 bytes): `+0` matcher, `+4`
/// language (halfword) and `+6` version (halfword), `+8` object, `+0xc` type info, `+0x10`
/// cleanup function, `+0x14` caught word, `+0x18` the next record, `+0x20` use count
/// (doubleword), `+0x28` the object to free.
const CP_REC_OBJECT: u32 = 8;
const CP_REC_TYPE: u32 = 0xc;
const CP_REC_CLEANUP: u32 = 0x10;
const CP_REC_NEXT: u32 = 0x18;
const CP_REC_FREE: u32 = 0x28;

/// `void __cp_push_exception(void *obj, void *type, void *cleanup)` (0x412998): push a handler
/// record for the exception being thrown: allocate it (`__eh_alloc`), fill it and make it the
/// head of the current thread's chain (`*__get_eh_info()`).
pub fn cp_push_exception(c: &mut Cpu, obj: u32, ty: u32, cleanup: u32) -> R<()> {
    let rec = call_eh_alloc_a(c, 0x30)?;
    wr(c, rec.wrapping_add(CP_REC_TYPE), ty);
    wr(c, rec.wrapping_add(CP_REC_CLEANUP), cleanup);
    wr(c, rec.wrapping_add(CP_REC_FREE), obj);
    wr(c, rec.wrapping_add(CP_REC_OBJECT), obj);
    c.sd(rec.wrapping_add(CP_EH_COUNT), 0);
    wr(c, rec.wrapping_add(CP_EH_CAUGHT), 0);
    wr(c, rec, CPLUS_TYPE_MATCHER);
    c.sh(rec.wrapping_add(4), 4);
    c.sh(rec.wrapping_add(6), 1);
    let head = gcall(c, GET_EH_INFO, NO_ARGS)?;
    let prev = rd(c, head);
    wr(c, rec.wrapping_add(CP_REC_NEXT), prev);
    wr(c, head, rec);
    Ok(())
}

/// The tail of `__cp_pop_exception`: unlink the record from the cell `cell` (storing `next`
/// there), run its cleanup function (`cleanup(obj, 2)`), free the object unless the type is a
/// pointer, free the record.
fn pop_destroy(c: &mut Cpu, obj: u32, cell: u32, next: u32) -> R<()> {
    let cleanup = rd(c, obj.wrapping_add(CP_REC_CLEANUP));
    wr(c, cell, next);
    if cleanup != 0 {
        let this = rd(c, obj.wrapping_add(CP_REC_OBJECT));
        gcall(c, cleanup, [this, 2])?;
    }
    let ty = rd(c, obj.wrapping_add(CP_REC_TYPE));
    if crate::rtti::call_is_pointer(c, ty)? == 0 {
        let p = rd(c, obj.wrapping_add(CP_REC_FREE));
        call_eh_free_a(c, p)?;
    }
    call_eh_free_a(c, obj)?;
    Ok(())
}

/// `terminate()` where the chain has no such record, then the destroy tail with what `terminate`
/// answered (it never returns in a real run).
fn pop_terminate_destroy(c: &mut Cpu, obj: u32, cell: u32) -> R<()> {
    let v = gcall(c, TERMINATE_CPP, NO_ARGS)?;
    pop_destroy(c, obj, cell, v)
}

/// `void __cp_pop_exception(void *obj)` (0x412a28): drop one use of the handler record `obj`;
/// on the last use unlink it from the thread's chain (a record that is not on the chain, or an
/// empty chain, is `terminate()`) and destroy it. A head record with no cleanup pending (`+0x14`
/// zero) is left alone.
pub fn cp_pop_exception(c: &mut Cpu, obj: u32) -> R<()> {
    let head_cell = gcall(c, GET_EH_INFO, NO_ARGS)?;
    let count = c.ld(obj.wrapping_add(CP_EH_COUNT)).wrapping_sub(1);
    c.sd(obj.wrapping_add(CP_EH_COUNT), count);
    if count != 0 {
        return Ok(());
    }
    let head = rd(c, head_cell);
    if head == obj && rd(c, obj.wrapping_add(CP_EH_CAUGHT)) == 0 {
        return Ok(());
    }
    if head == 0 {
        return pop_terminate_destroy(c, obj, head_cell);
    }
    if head == obj {
        let next = rd(c, obj.wrapping_add(CP_REC_NEXT));
        return pop_destroy(c, obj, head_cell, next);
    }
    // Walk the chain for the record that points at `obj`.
    let mut prev = head;
    loop {
        let cell = prev.wrapping_add(CP_REC_NEXT);
        let next = rd(c, cell);
        if next == 0 {
            return pop_terminate_destroy(c, obj, cell);
        }
        if next == obj {
            let after = rd(c, obj.wrapping_add(CP_REC_NEXT));
            return pop_destroy(c, obj, cell, after);
        }
        prev = next;
    }
}

// ---- __throw_bad_cast / __throw_bad_typeid

/// The shared start of the two: a 0x50-byte frame (saves of `s0..s2` and `ra`), the vtable of
/// the exception in `s1`, `__eh_alloc(4)`; the rest (store the vtable, push the handler record,
/// throw) is the register-level code at `cont`, entered with the object in `s0`, the vtable in
/// `s1` and `0x4a0000` in `s2`. Does not return.
fn throw_bad(c: &mut Cpu, vtable_off: u32, ret: u32, cont: u32) -> R<()> {
    let sp = open_frame(c, 0x50);
    for (reg, off) in [(S1, 0x20), (S2, 0x30), (RA, 0x40), (S0, 0x10)] {
        let v = c.g[reg][0];
        c.sd(sp + off, v);
    }
    let s1 = 0x004a_0000u32.wrapping_sub(vtable_off);
    c.g[S1][0] = sx(s1);
    c.g[S2][0] = 0x004a_0000;
    wr(c, sp, s1);
    let obj = call_at(c, EH_ALLOC, ret, &[4])?;
    c.g[S0][0] = sx(obj);
    c.pc = cont;
    call_indirect(c, cont);
    Ok(())
}

/// `void __throw_bad_cast(void)` (0x412cd8): throw a `bad_cast`.
pub fn throw_bad_cast(c: &mut Cpu) -> R<()> {
    throw_bad(c, 0x65d0, 0x0041_2d04, 0x0041_2d08)
}

/// `void __throw_bad_typeid(void)` (0x412d58): throw a `bad_typeid`.
pub fn throw_bad_typeid(c: &mut Cpu) -> R<()> {
    throw_bad(c, 0x65e8, 0x0041_2d84, 0x0041_2d88)
}

// ---- __check_eh_spec

/// The frame of `__check_eh_spec` (saves of `s0..s5` at 0x10 each from 0x10, `ra` at 0x70) and
/// its slot 0 (the vtable word of the exception being built, read by the landing pads).
const SPEC_FRAME: u32 = 0x80;

/// The callee-saved registers the body keeps its locals in. They are written back to the
/// registers before every call: a throw through the body lands in a pad of this function, which
/// reads them (`s2` the handler record, `s3` the count, `s4` the new record, `s5` the list).
struct Spec {
    s: [u32; 6],
}

impl Spec {
    fn load(c: &Cpu) -> Spec {
        Spec {
            s: std::array::from_fn(|i| c.g[S0 + i][0] as u32),
        }
    }
    fn spill(&self, c: &mut Cpu) {
        for (i, v) in self.s.iter().enumerate() {
            c.g[S0 + i][0] = sx(*v);
        }
    }
    fn call(&self, c: &mut Cpu, f: u32, ret: u32, a: &[u32]) -> R<u32> {
        self.spill(c);
        call_at(c, f, ret, a)
    }
    /// `__throw`, which does not return: the landing is a jump into one of this function's pads.
    fn throw(&self, c: &mut Cpu, ret: u32) -> R<()> {
        self.call(c, THROW, ret, &[])?;
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "__check_eh_spec: __throw returned");
        Ok(())
    }
}

/// The return labels of the three calls of one scan of the allowed list.
struct ScanLabels {
    matcher: u32,
    uncatch: u32,
    throw: u32,
}
const SCAN_FIRST: ScanLabels = ScanLabels {
    matcher: 0x0041_2b70,
    uncatch: 0x0041_2b80,
    throw: 0x0041_2b88,
};
const SCAN_HANDLER: ScanLabels = ScanLabels {
    matcher: 0x0041_2bd8,
    uncatch: 0x0041_2be8,
    throw: 0x0041_2bf0,
};

/// Walk the allowed-type list (`s5`, `s3` entries) against the record `rec`: an entry the record
/// matches (`__throw_type_match_rtti_2(entry, rec.type, rec.object)`) is allowed, so the
/// exception is uncaught and rethrown (`true`, the throw does not return); no match is `false`.
fn spec_scan(c: &mut Cpu, st: &mut Spec, rec: u32, l: &ScanLabels) -> R<bool> {
    st.s[1] = st.s[5];
    st.s[0] = st.s[3];
    loop {
        let entry = rd(c, st.s[1]);
        let ty = rd(c, rec.wrapping_add(CP_REC_TYPE));
        let obj = rd(c, rec.wrapping_add(CP_REC_OBJECT));
        if st.call(c, TYPE_MATCH_RTTI, l.matcher, &[entry, ty, obj])? == 0 {
            st.s[0] = st.s[0].wrapping_sub(1);
        } else {
            st.call(c, UNCATCH_EXCEPTION, l.uncatch, &[])?;
            st.throw(c, l.throw)?;
            return Ok(true);
        }
        st.s[1] = st.s[1].wrapping_add(4);
        if st.s[0] == 0 {
            return Ok(false);
        }
    }
}

/// `void __check_eh_spec(int n, const void *list)` (0x412b20): a function declared
/// `throw(T1, .., Tn)` threw something else. When the thrown type is in the list, rethrow it
/// (`__uncatch_exception`, `__throw`); otherwise call `unexpected()` (`__cp_exception_info`,
/// whose first part is the unexpected handler) and rethrow what it left.
///
/// The `__throw`s do not return: the code after them is the landing pads, entered through
/// [`check_eh_spec_resume`]. A `__throw` that does return halts with a message.
pub fn check_eh_spec(c: &mut Cpu, n: u32, list: u32) -> R<()> {
    let sp = open_frame(c, SPEC_FRAME);
    for (reg, off) in [
        (S0, 0x10),
        (S1, 0x20),
        (S2, 0x30),
        (S3, 0x40),
        (S4, 0x50),
        (S5, 0x60),
        (RA, 0x70),
    ] {
        let v = c.g[reg][0];
        c.sd(sp + off, v);
    }
    let mut st = Spec::load(c);
    st.s[5] = list;
    st.s[3] = n;
    let info = st.call(c, GET_EH_INFO, 0x0041_2b4c, &[])?;
    st.s[2] = rd(c, info);
    let rec = st.s[2];
    if (n as i32) > 0 && spec_scan(c, &mut st, rec, &SCAN_FIRST)? {
        return Ok(());
    }
    // `unexpected()`.
    st.call(c, CP_EXCEPTION_INFO, 0x0041_2b98, &[])?;
    st.throw(c, 0x0041_2ba0)
}

/// The entries a landing makes into `__check_eh_spec` (`entry` is the handler label; the
/// registers and the frame are the ones the unwinder restored):
/// * 0x412b98 the cleanup pad after `unexpected()` threw: `__throw` again;
/// * 0x412ba0 the `catch (...)` handler of that call: `__start_cp_handler`, then the allowed
///   list against the new record, then the `bad_exception` check below;
/// * 0x412ca0 `__throw` after `terminate()`;
/// * 0x412ca8 the cleanup pad of the `bad_exception` construction: store its vtable and rethrow.
pub fn check_eh_spec_resume(c: &mut Cpu, entry: u32) -> R<()> {
    let sp = c.g[SP][0] as u32;
    let mut st = Spec::load(c);
    match entry {
        0x0041_2b98 => st.throw(c, 0x0041_2ba0),
        0x0041_2ba0 => spec_handler(c, &mut st, sp),
        0x0041_2ca0 => st.throw(c, 0x0041_2ca8),
        _ => {
            wr(c, sp, st.s[2].wrapping_sub(0x6748));
            st.throw(c, 0x0041_2c54)
        }
    }
}

/// The handler of `unexpected()`'s exception (0x412ba0): the new record is allowed when the
/// list names its type (`__uncatch_exception`, `__throw`); else when `bad_exception` is allowed
/// a `bad_exception` is built and thrown in its place; else `terminate()`.
fn spec_handler(c: &mut Cpu, st: &mut Spec, sp: u32) -> R<()> {
    st.s[4] = st.call(c, START_CP_HANDLER, 0x0041_2ba8, &[])?;
    if st.s[2] != st.s[4] {
        let more = (st.s[3] as i32) > 0;
        let rec = st.s[4];
        st.s[2] = rec;
        if more && spec_scan(c, st, rec, &SCAN_HANDLER)? {
            return Ok(());
        }
    }
    st.s[0] = 0;
    st.s[1] = st.call(c, BAD_EXCEPTION_TYPE, 0x0041_2c00, &[])?;
    if (st.s[3] as i32) > 0 {
        loop {
            let entry = rd(c, st.s[5].wrapping_add(st.s[0] << 2));
            let obj = rd(c, st.s[2].wrapping_add(CP_REC_OBJECT));
            if st.call(c, TYPE_MATCH_RTTI, 0x0041_2c24, &[entry, st.s[1], obj])? != 0 {
                return spec_bad_exception(c, st, sp);
            }
            st.s[0] = st.s[0].wrapping_add(1);
            if (st.s[0] as i32) >= (st.s[3] as i32) {
                break;
            }
        }
    }
    st.call(c, TERMINATE_CPP, 0x0041_2ca0, &[])?;
    st.throw(c, 0x0041_2ca8)
}

/// Build the `bad_exception` (`__eh_alloc(4)`, its vtable stored), construct it (the method in
/// the vtable's first slot), push a handler record for it and throw it.
fn spec_bad_exception(c: &mut Cpu, st: &mut Spec, sp: u32) -> R<()> {
    st.s[2] = 0x004a_0000;
    st.s[1] = 0x004a_0000u32.wrapping_sub(0x6760);
    wr(c, sp, st.s[1]);
    let obj = st.call(c, EH_ALLOC, 0x0041_2c40, &[4])?;
    st.s[0] = obj;
    wr(c, obj, st.s[1]);
    wr(c, sp, st.s[2].wrapping_sub(0x6748));
    let vtable = rd(c, obj);
    let method = rd(c, vtable.wrapping_add(4));
    let info = st.call(c, method, 0x0041_2c6c, &[])?;
    st.call(c, CP_PUSH_EXCEPTION, 0x0041_2c80, &[obj, info, 0x0041_2e38])?;
    st.throw(c, 0x0041_2c88)
}

// ---- __deregister_frame_info, __frame_state_for

/// `void *__deregister_frame_info(void *begin)` (0x414780): unlink the registry object whose
/// FDE chain starts at `begin` (freeing its sorted array when it has one) and return it; no such
/// object, or an empty registry, is `abort()`.
pub fn deregister_frame_info(c: &mut Cpu, begin: u32) -> R<u32> {
    if rd(c, OBJECT_LIST) != 0 {
        let mut cell = OBJECT_LIST;
        loop {
            let ob = rd(c, cell);
            let matches = rd(c, ob.wrapping_add(OB_FDE_BEGIN)) == begin;
            let next = rd(c, ob.wrapping_add(OB_NEXT));
            if matches {
                let has_array = rd(c, ob.wrapping_add(OB_PC_BEGIN)) != 0;
                wr(c, cell, next);
                if has_array {
                    let array = rd(c, ob.wrapping_add(OB_FDE_ARRAY));
                    crate::malloc::call_free(c, array)?;
                }
                return Ok(ob);
            }
            if next == 0 {
                break;
            }
            cell = ob.wrapping_add(OB_NEXT);
        }
    }
    gcall(c, ABORT, NO_ARGS)
}

/// The frame of `__frame_state_for`: the CIE information (`cie_info`, 0x20 bytes: augmentation
/// string at 0, `eh_ptr` at 4, return column halfword at 0x10) at 0, the frame state it builds
/// at 0x20 (0x2f8 bytes cleared), the ULEB128 output at 0x320 and the running pc at 0x324. The
/// register-level `extract_cie_info`/`execute_cfa_insn` take pointers into it.
const FSF_FRAME: u32 = 0x3c0;
const FSF_STATE: u32 = 0x20;
const FSF_ULEB: u32 = 0x320;
const FSF_PC: u32 = 0x324;
const CIE_AUGMENTATION: u32 = 0;
const CIE_EH_PTR: u32 = 4;
const CIE_RETADDR_COL: u32 = 0x10;

/// `frame_state *__frame_state_for(void *pc, frame_state *udata)` (0x414818): the frame state
/// for `pc` into `udata`: find the FDE (`find_fde`) and its CIE (`extract_cie_info`), clear a
/// state, run the CIE's instructions, then the FDE's up to `pc`, copy the state to `udata` and
/// return it. 0 when there is no FDE or CIE information.
pub fn frame_state_for(c: &mut Cpu, pc: u32, udata: u32) -> R<u32> {
    lend(c, FSF_FRAME, |c, sp| frame_state_scan(c, sp, pc, udata))
}

fn frame_state_scan(c: &mut Cpu, sp: u32, pc: u32, udata: u32) -> R<u32> {
    let info = sp;
    let state = sp + FSF_STATE;
    let fde = call_find_fde_a(c, pc)?;
    if fde == 0 {
        return Ok(0);
    }
    let mut insn = gcall(c, EXTRACT_CIE_INFO, [fde, info])?;
    if insn == 0 {
        return Ok(0);
    }
    ssx3_game_libc::mem::call_memset(c, state, 0, 0x2f8)?;
    let cie = fde.wrapping_sub(rd(c, fde.wrapping_add(FDE_CIE)).wrapping_sub(4));
    let column = c.lhu(info + CIE_RETADDR_COL) as u16;
    let eh_ptr = rd(c, info + CIE_EH_PTR);
    c.sh(state + FS_RETADDR_COL, column as u64);
    wr(c, state + FS_EH_PTR, eh_ptr);
    // The CIE's instructions.
    let cie_end = cie.wrapping_add(rd(c, cie)).wrapping_add(4);
    while insn < cie_end {
        insn = gcall(c, EXECUTE_CFA_INSN, [insn, state, info, 0])?;
    }
    // The FDE's instructions, after its augmentation data when the CIE has a 'z' augmentation.
    insn = fde.wrapping_add(0x10);
    let augmentation = rd(c, info + CIE_AUGMENTATION);
    if c.lb(augmentation) as u8 == b'z' {
        let end = call_decode_uleb128_a(c, insn, sp + FSF_ULEB)?;
        insn = end.wrapping_add(rd(c, sp + FSF_ULEB));
    }
    let fde_end = fde.wrapping_add(rd(c, fde)).wrapping_add(4);
    let pc_begin = rd(c, fde.wrapping_add(FDE_PC_BEGIN));
    wr(c, sp + FSF_PC, pc_begin);
    if insn < fde_end && pc >= pc_begin {
        loop {
            insn = gcall(c, EXECUTE_CFA_INSN, [insn, state, info, sp + FSF_PC])?;
            if insn >= fde_end || pc < rd(c, sp + FSF_PC) {
                break;
            }
        }
    }
    copy_batched(c, udata, state, FS_SIZE);
    Ok(udata)
}

// ---------------------------------------------------------------------------
// Register adapters.

/// Run a typed body as the register-level function it replaces: the result goes to `v0`, `ra`
/// survives the call, the function returns. An unwound body leaves the machine as it is.
fn adapt(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<u32>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// As [`adapt`] for a function with no result.
fn adapt_void(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<()>) {
    let ra = c.g[RA][0];
    if body(c).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn default_terminate_a(c: &mut Cpu) {
    adapt_void(c, default_terminate);
}
fn terminate_a(c: &mut Cpu) {
    adapt_void(c, terminate);
}
fn get_eh_context_a(c: &mut Cpu) {
    adapt(c, get_eh_context);
}
fn get_eh_info_a(c: &mut Cpu) {
    adapt(c, get_eh_info);
}
fn cp_eh_info_a(c: &mut Cpu) {
    adapt(c, cp_eh_info);
}
fn start_cp_handler_a(c: &mut Cpu) {
    adapt(c, start_cp_handler);
}
fn eh_alloc_a(c: &mut Cpu) {
    adapt(c, |c| eh_alloc(c, abi::arg(c, 0)));
}
fn eh_free_a(c: &mut Cpu) {
    adapt(c, |c| eh_free(c, abi::arg(c, 0)));
}
fn find_exception_handler_a(c: &mut Cpu) {
    adapt(c, |c| {
        find_exception_handler(
            c,
            abi::arg(c, 0),
            abi::arg(c, 1),
            abi::arg(c, 2),
            abi::arg(c, 3) != 0,
            abi::arg(c, 4),
        )
    });
}
fn get_reg_addr_a(c: &mut Cpu) {
    adapt(c, |c| get_reg_addr(c, abi::arg(c, 0), abi::arg(c, 1)));
}
fn copy_reg_a(c: &mut Cpu) {
    adapt(c, |c| {
        copy_reg(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2))
    });
}
fn next_stack_level_a(c: &mut Cpu) {
    adapt(c, |c| {
        next_stack_level(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2))
    });
}
fn throw_helper_a(c: &mut Cpu) {
    adapt(c, |c| {
        throw_helper(
            c,
            abi::arg(c, 0),
            abi::arg(c, 1),
            abi::arg(c, 2),
            abi::arg(c, 3),
        )
    });
}
fn eh_context_initialize_a(c: &mut Cpu) {
    adapt(c, eh_context_initialize);
}
fn eh_context_static_a(c: &mut Cpu) {
    adapt(c, eh_context_static);
}
fn uncaught_exception_a(c: &mut Cpu) {
    adapt(c, uncaught_exception);
}
fn decode_uleb128_a(c: &mut Cpu) {
    icall::adapt(c, decode_uleb128_a_entry)
}

fn decode_uleb128_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(decode_uleb128(c, a.w(0), a.w(1))))
}
fn set_unexpected_a(c: &mut Cpu) {
    icall::adapt(c, set_unexpected_a_entry)
}

fn set_unexpected_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_unexpected(c, a.w(0))))
}

fn decode_sleb128_a(c: &mut Cpu) {
    icall::adapt(c, decode_sleb128_a_entry)
}

fn decode_sleb128_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(decode_sleb128(c, a.w(0), a.w(1))))
}
fn count_fdes_a(c: &mut Cpu) {
    icall::adapt(c, count_fdes_a_entry)
}

fn count_fdes_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(count_fdes(c, a.w(0))))
}
fn frame_init_a(c: &mut Cpu) {
    adapt_void(c, |c| frame_init(c, abi::arg(c, 0)));
}
fn fde_merge_a(c: &mut Cpu) {
    icall::adapt(c, fde_merge_a_entry)
}

fn fde_merge_a_entry(c: &mut Cpu, a: &Args) -> Done {
    fde_merge(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}
fn end_fde_sort_a(c: &mut Cpu) {
    adapt(c, |c| end_fde_sort(c, abi::arg(c, 0), abi::arg(c, 1)));
}
fn fde_split_a(c: &mut Cpu) {
    icall::adapt(c, fde_split_a_entry)
}

fn fde_split_a_entry(c: &mut Cpu, a: &Args) -> Done {
    fde_split(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}
fn find_fde_a(c: &mut Cpu) {
    adapt(c, |c| find_fde(c, abi::arg(c, 0)));
}
fn set_terminate_a(c: &mut Cpu) {
    adapt(c, |c| set_terminate(c, abi::arg(c, 0)));
}
fn uncatch_exception_a(c: &mut Cpu) {
    adapt(c, uncatch_exception);
}
fn register_frame_info_a(c: &mut Cpu) {
    icall::adapt(c, register_frame_info_a_entry)
}

fn register_frame_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    register_frame_info(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}
fn register_frame_a(c: &mut Cpu) {
    adapt_void(c, |c| register_frame(c, abi::arg(c, 0)));
}
fn register_frame_info_table_a(c: &mut Cpu) {
    icall::adapt(c, register_frame_info_table_a_entry)
}

fn register_frame_info_table_a_entry(c: &mut Cpu, a: &Args) -> Done {
    register_frame_info_table(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}
fn register_frame_table_a(c: &mut Cpu) {
    adapt_void(c, |c| register_frame_table(c, abi::arg(c, 0)));
}
fn deregister_frame_a(c: &mut Cpu) {
    adapt(c, |c| deregister_frame(c, abi::arg(c, 0)));
}
fn eh_rtime_match_a(c: &mut Cpu) {
    adapt(c, |c| eh_rtime_match(c, abi::arg(c, 0)));
}

/// The landing pads and the longjmp throws end in a jump, not a return: nothing to restore.
fn eh_pop_then_dispatch_a(c: &mut Cpu) {
    let _ = eh_pop_then_dispatch(c);
}
fn eh_resume_412b98_a(c: &mut Cpu) {
    eh_resume_412b98(c);
}
fn eh_terminate_bad_cast_a(c: &mut Cpu) {
    let _ = eh_terminate_bad_cast(c);
}
fn sjthrow_a(c: &mut Cpu) {
    let _ = sjthrow(c);
}
fn sjpopnthrow_a(c: &mut Cpu) {
    let _ = sjpopnthrow(c);
}

/// `unexpected()` and `__cp_exception_info` share one body, and the old body ended the way the
/// compiled one does: a return to the entry of the second function (0x412860, the `ra` the
/// handler call left). Its second frame (`sp` 0x10 lower, never closed) held nothing anyone
/// reads and is not reproduced.
fn cp_exception_info_a(c: &mut Cpu) {
    if let Ok(v) = cp_exception_info(c) {
        abi::set_ret(c, v);
        c.g[RA][0] = sx(CP_EXCEPTION_INFO_NEXT);
        c.pc = CP_EXCEPTION_INFO_NEXT;
    }
}

fn terminate_cpp_a(c: &mut Cpu) {
    adapt_void(c, terminate_cpp);
}

// List n4-eh-3 adapters.

fn get_eh_table_version_a(c: &mut Cpu) {
    icall::adapt(c, get_eh_table_version_a_entry)
}

fn get_eh_table_version_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_eh_table_version(c, a.w(0))))
}
fn get_eh_table_language_a(c: &mut Cpu) {
    icall::adapt(c, get_eh_table_language_a_entry)
}

fn get_eh_table_language_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_eh_table_language(c, a.w(0))))
}
fn unwinding_cleanup_a(c: &mut Cpu) {
    unwinding_cleanup();
    abi::ret(c);
}
fn new_eh_context_a(c: &mut Cpu) {
    adapt(c, new_eh_context);
}
fn old_find_exception_handler_a(c: &mut Cpu) {
    icall::adapt(c, old_find_exception_handler_a_entry)
}

fn old_find_exception_handler_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(old_find_exception_handler(c, a.w(0), a.w(1))))
}
/// `__throw` and `__rethrow` leave through the landing stub (`pc`, `sp` and `ra` set): nothing
/// to restore.
fn throw_a(c: &mut Cpu) {
    let _ = throw_(c);
}
fn rethrow_a(c: &mut Cpu) {
    let eh = abi::arg(c, 0);
    let _ = rethrow(c, eh);
}
fn cp_push_exception_a(c: &mut Cpu) {
    adapt_void(c, |c| {
        cp_push_exception(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2))
    });
}
fn cp_pop_exception_a(c: &mut Cpu) {
    if c.pc != 0x0041_2a28 {
        let pc = c.pc;
        return c.jump_out(pc, 0x0041_2a28, 0x0041_2aec);
    }
    adapt_void(c, |c| cp_pop_exception(c, abi::arg(c, 0)));
}
/// The entry and the landing labels of `__check_eh_spec` (the generated body was a dispatcher on
/// `pc`); the function does not return.
fn check_eh_spec_a(c: &mut Cpu) {
    match c.pc {
        0x0041_2b20 => {
            let (n, list) = (abi::arg(c, 0), abi::arg(c, 1));
            let _ = check_eh_spec(c, n, list);
        }
        pc @ (0x0041_2b98 | 0x0041_2ba0 | 0x0041_2ca0 | 0x0041_2ca8) => {
            let _ = check_eh_spec_resume(c, pc);
        }
        pc => c.jump_out(pc, 0x0041_2b20, 0x0041_2cb4),
    }
}
fn throw_bad_cast_a(c: &mut Cpu) {
    let _ = throw_bad_cast(c);
}
fn throw_bad_typeid_a(c: &mut Cpu) {
    let _ = throw_bad_typeid(c);
}
fn deregister_frame_info_a(c: &mut Cpu) {
    adapt(c, |c| deregister_frame_info(c, abi::arg(c, 0)));
}
fn frame_state_for_a(c: &mut Cpu) {
    adapt(c, |c| frame_state_for(c, abi::arg(c, 0), abi::arg(c, 1)));
}

/// The replacements of this unit: (address, register adapter, name).
/// old_find_exception_handler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_old_find_exception_handler_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00410858;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(old_find_exception_handler_a)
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
        let v = old_find_exception_handler(c, x0, x1);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// get_reg_addr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_reg_addr_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00410a78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_reg_addr_a)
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
        adapt(c, |c| get_reg_addr(c, x0, x1));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// copy_reg called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_copy_reg_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00410b00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(copy_reg_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, |c| copy_reg(c, x0, x1, x2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// next_stack_level called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_stack_level_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00410b80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(next_stack_level_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, |c| next_stack_level(c, x0, x1, x2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// throw_helper called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_throw_helper_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00410c18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(throw_helper_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, |c| throw_helper(c, x0, x1, x2, x3));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __eh_alloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eh_alloc_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004128e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(eh_alloc_a)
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
        adapt(c, |c| eh_alloc(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __eh_free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eh_free_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00412908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(eh_free_a)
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
        adapt(c, |c| eh_free(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __cp_push_exception called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cp_push_exception_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00412998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(cp_push_exception_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt_void(c, |c| cp_push_exception(c, x0, x1, x2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __cp_pop_exception called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cp_pop_exception_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00412a28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(cp_pop_exception_a)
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
        if c.pc != 0x0041_2a28 {
            let pc = c.pc;
            return c.jump_out(pc, 0x0041_2a28, 0x0041_2aec);
        }
        adapt_void(c, |c| cp_pop_exception(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// decode_uleb128 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_decode_uleb128_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00413b38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(decode_uleb128_a)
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
        let v = decode_uleb128(c, x0, x1);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// fde_merge called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fde_merge_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00413bd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fde_merge_a)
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
        fde_merge(c, x0, x1);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// end_fde_sort called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_fde_sort_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00413cd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(end_fde_sort_a)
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
        adapt(c, |c| end_fde_sort(c, x0, x1));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// count_fdes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_count_fdes_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00413f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(count_fdes_a)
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
        let v = count_fdes(c, x0);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// frame_init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_frame_init_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414008;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(frame_init_a)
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
        adapt_void(c, |c| frame_init(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __register_frame_info called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_frame_info_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004146d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(register_frame_info_a)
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
        register_frame_info(c, x0, x1);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __register_frame_info_table called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_frame_info_table_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(register_frame_info_table_a)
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
        register_frame_info_table(c, x0, x1);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __deregister_frame_info called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deregister_frame_info_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414780;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(deregister_frame_info_a)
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
        adapt(c, |c| deregister_frame_info(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __frame_state_for called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_frame_state_for_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414818;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(frame_state_for_a)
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
        adapt(c, |c| frame_state_for(c, x0, x1));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// fde_split called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fde_split_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004149f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fde_split_a)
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
        fde_split(c, x0, x1);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// decode_sleb128 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_decode_sleb128_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00413b80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(decode_sleb128_a)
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
        let v = decode_sleb128(c, x0, x1);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __terminate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_terminate_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004103b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(terminate_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt_void(c, terminate);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// find_fde called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_fde_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414148;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(find_fde_a)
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
        adapt(c, |c| find_fde(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_03a0, default_terminate_a, "__default_terminate"),
    (0x0041_03b0, terminate_a, "__terminate"),
    (0x0041_0468, get_eh_context_a, "__get_eh_context"),
    (0x0041_0490, get_eh_info_a, "__get_eh_info"),
    (0x0041_2848, cp_exception_info_a, "__cp_exception_info"),
    (0x0041_2888, cp_eh_info_a, "__cp_eh_info"),
    (0x0041_28a8, start_cp_handler_a, "__start_cp_handler"),
    (0x0041_28e0, eh_alloc_a, "__eh_alloc"),
    (0x0041_2908, eh_free_a, "__eh_free"),
    (
        0x0041_0930,
        find_exception_handler_a,
        "find_exception_handler",
    ),
    (0x0041_0a78, get_reg_addr_a, "get_reg_addr"),
    (0x0041_0b00, copy_reg_a, "copy_reg"),
    (0x0041_0b80, next_stack_level_a, "next_stack_level"),
    (0x0041_0c18, throw_helper_a, "throw_helper"),
    (
        0x0041_04b8,
        eh_context_initialize_a,
        "eh_context_initialize",
    ),
    (0x0041_04e0, eh_context_static_a, "eh_context_static"),
    (0x0041_2800, terminate_cpp_a, "terminate"),
    (0x0041_2838, set_unexpected_a, "set_unexpected"),
    (0x0041_2dd8, uncaught_exception_a, "uncaught_exception"),
    (0x0041_3b38, decode_uleb128_a, "decode_uleb128"),
    (0x0041_3b80, decode_sleb128_a, "decode_sleb128"),
    (0x0041_3f38, count_fdes_a, "count_fdes"),
    (0x0041_4008, frame_init_a, "frame_init"),
    (0x0041_3bd0, fde_merge_a, "fde_merge"),
    (0x0041_3cd0, end_fde_sort_a, "end_fde_sort"),
    (0x0041_2818, set_terminate_a, "set_terminate"),
    (0x0041_4148, find_fde_a, "find_fde"),
    (0x0041_49f0, fde_split_a, "fde_split"),
    (0x0041_2cb4, eh_pop_then_dispatch_a, "eh_pop_then_dispatch"),
    (0x0041_2cc4, eh_resume_412b98_a, "eh_resume_412b98"),
    (
        0x0041_2ccc,
        eh_terminate_bad_cast_a,
        "eh_terminate_bad_cast",
    ),
    (0x0041_2af0, uncatch_exception_a, "__uncatch_exception"),
    (0x0041_46d0, register_frame_info_a, "__register_frame_info"),
    (0x0041_46f8, register_frame_a, "__register_frame"),
    (
        0x0041_4728,
        register_frame_info_table_a,
        "__register_frame_info_table",
    ),
    (
        0x0041_4750,
        register_frame_table_a,
        "__register_frame_table",
    ),
    (0x0041_47f8, deregister_frame_a, "__deregister_frame"),
    (0x0041_0570, sjthrow_a, "__sjthrow"),
    (0x0041_06e8, sjpopnthrow_a, "__sjpopnthrow"),
    (0x0041_0800, eh_rtime_match_a, "__eh_rtime_match"),
    (
        0x0041_0848,
        get_eh_table_version_a,
        "__get_eh_table_version",
    ),
    (
        0x0041_0850,
        get_eh_table_language_a,
        "__get_eh_table_language",
    ),
    (0x0041_0c10, unwinding_cleanup_a, "__unwinding_cleanup"),
    (0x0041_0f48, throw_a, "__throw"),
    (0x0041_1128, rethrow_a, "__rethrow"),
    (0x0041_2998, cp_push_exception_a, "__cp_push_exception"),
    (0x0041_2a28, cp_pop_exception_a, "__cp_pop_exception"),
    (0x0041_2b20, check_eh_spec_a, "__check_eh_spec"),
    (0x0041_2cd8, throw_bad_cast_a, "__throw_bad_cast"),
    (0x0041_2d58, throw_bad_typeid_a, "__throw_bad_typeid"),
    (
        0x0041_4780,
        deregister_frame_info_a,
        "__deregister_frame_info",
    ),
    (0x0041_4818, frame_state_for_a, "__frame_state_for"),
    (0x0041_0410, new_eh_context_a, "new_eh_context"),
    (
        0x0041_0858,
        old_find_exception_handler_a,
        "old_find_exception_handler",
    ),
];

// =============================================================================================
// Tests: each adapter against the generated twin at the boundary (`boundary`/`boundary_mapped`:
// the guest calls with their arguments, and the RAM outside the stack window); the result `v0`
// is stored to a RAM cell on both sides (`stored!`). The slots point at the fake method
// (`FAKE`), so the calls through them are logged as misses; `fake_v0(n, FAKE)` is what the n-th
// fake call answers, which steers the pointers the functions dereference. Leaf functions
// (`set_unexpected`, `decode_uleb128`, `get_reg_addr` without its abort) use `check`.
//
// Branches reached (and not): see the comment on each test. Not reachable by any fixture:
// `eh_alloc`'s `malloc` returning 0 (the allocator has no override slot to fake), and
// `throw_helper`'s `pc == saved_pc` test right after the unwind copy (it cannot be true there).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        self, FAKE, Map, boundary, boundary_mapped, fall_back, hook, machine, mix,
    };
    use crate::difftest::{DATA, Rng};

    /// Working base for fixtures: clear of the pointers the fakes answer (`DATA..DATA+0x40000`).
    const DB: u32 = DATA + 0x4_0000;
    /// The cell the stored results go to.
    const RESULT: u32 = DB + 0xff0;
    const SEEDS: u32 = 200;

    /// What the n-th fake call (0-based) of a boundary run answers in `v0`.
    fn fake_v0(n: u64, target: u32) -> u32 {
        DATA + (mix(n << 32 ^ target as u64) & 0x3fff0) as u32
    }

    /// A machine whose three slots hold the fake method.
    fn eh_machine(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> Rng {
        let r = machine(c, seed, salt, 1);
        for slot in [TERMINATE_HANDLER, EH_CONTEXT_GETTER, UNEXPECTED_HANDLER] {
            c.bus.write32(slot, FAKE);
        }
        c.pc = pc;
        r
    }

    /// Wrap a body and its adapter so both store `v0` to `RESULT` after running.
    macro_rules! stored {
        ($typed:ident, $adapter:path) => {
            fn $typed(c: &mut Cpu) {
                $adapter(c);
                c.bus.write32(RESULT, c.g[V0][0] as u32);
            }
        };
    }

    /// The matcher fake: the match info (`a1`) decides, odd accepts.
    fn matcher_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == FAKE {
            Map::AsWith(*r, r[2] & 1)
        } else {
            Map::Keep
        }
    }

    fn keep_map(_c: &mut Cpu, _r: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// Calls whose callee ignores the argument registers the old body leaves stale: `fde_merge`
    /// takes two arguments, and the context getter (a fake method call) none.
    /// The landing pad continues into the real `__throw`, which hands the `a2` it was entered
    /// with (the old pad's stale register, the typed pad's 0) down every call: not compared.
    fn pop_dispatch_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let r = [r[0], r[1], r[2], 0, r[4], r[5], r[6]];
        match ignored_args_map(c, &r) {
            Map::Keep => Map::As(r),
            m => m,
        }
    }

    fn ignored_args_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        // `fde_merge`, `__frame_state_for`, `_free_r`: two arguments.
        if matches!(r[0], 0x0041_3bd0 | 0x0041_4818 | 0x0041_8910) {
            Map::As([r[0], r[1], r[2], 0, 0, r[5], r[6]])
        } else if r[0] == FAKE as u64 {
            Map::As([r[0], r[1], 0, 0, 0, r[5], r[6]])
        } else {
            Map::Keep
        }
    }

    // ----------------------------------------------------------------- termination

    // `abort` (real, generated) then the `__terminate` slot call.
    #[test]
    fn default_terminate_matches() {
        boundary(default_terminate_a, 40, &|c, seed| {
            eh_machine(c, seed, 0x1041, 0x0041_03a0);
        });
    }

    #[test]
    fn terminate_matches() {
        boundary(terminate_a, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x1042, 0x0041_03b0);
        });
    }

    // Typed only (the generated body recurses through `set_terminate` forever): the handler
    // call is made once with no arguments, and its return halts with a message.
    #[test]
    fn terminate_cpp_halts_when_handler_returns() {
        fn record_fatal(c: &mut Cpu, _pc: u32, _msg: &str) {
            c.bus.write32(RESULT, 0xfa7a_1);
        }
        let mut c = crate::difftest::fresh();
        eh_machine(&mut c, 1, 0x1043, 0x0041_2800);
        c.bus
            .write32(crate::difftest::fakes::LOG_UNWIND_AT, u32::MAX);
        c.hooks.fatal = record_fatal;
        terminate_cpp_a(&mut c);
        assert_eq!(c.bus.read32(RESULT), 0xfa7a_1);
        assert_eq!(c.pc, c.g[RA][0] as u32);
    }

    // Leaf: a random old handler and a random new one.
    stored!(su_new, set_unexpected_a);
    #[test]
    fn set_unexpected_matches() {
        boundary_mapped(
            su_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1044, 0x0041_2838);
                c.bus.write32(UNEXPECTED_HANDLER, r.next_u32());
                c.g[A0][0] = r.next_u32() as u64;
            },
            keep_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- context

    stored!(gec_new, get_eh_context_a);
    #[test]
    fn get_eh_context_matches() {
        boundary(gec_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x1045, 0x0041_0468);
        });
    }

    stored!(gei_new, get_eh_info_a);
    #[test]
    fn get_eh_info_matches() {
        boundary(gei_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x1046, 0x0041_0490);
        });
    }

    // The unexpected-handler call (fake call 0), then `__get_eh_info` (fake call 1): its answer
    // plus 8 holds the record pointer.
    stored!(cei_new, cp_exception_info_a);
    #[test]
    fn cp_exception_info_matches() {
        boundary(cei_new, SEEDS, &|c, seed| {
            fakes::may_not_return();
            let mut r = eh_machine(c, seed, 0x1047, 0x0041_2848);
            c.bus
                .write32(fake_v0(1, FAKE).wrapping_add(8), r.next_u32());
        });
    }

    stored!(ceh_new, cp_eh_info_a);
    #[test]
    fn cp_eh_info_matches() {
        boundary(ceh_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1048, 0x0041_2888);
            c.bus
                .write32(fake_v0(0, FAKE).wrapping_add(8), r.next_u32());
        });
    }

    // The record at `DB+0x300` with a random 64-bit counter and a pre-filled caught word.
    stored!(scp_new, start_cp_handler_a);
    #[test]
    fn start_cp_handler_matches() {
        boundary(scp_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1049, 0x0041_28a8);
            c.bus.write32(fake_v0(0, FAKE).wrapping_add(8), DB + 0x300);
            c.bus.write32(DB + 0x314, r.next_u32());
            c.bus.write32(DB + 0x320, r.next_u32());
            c.bus.write32(DB + 0x324, r.next_u32());
        });
    }

    // Seed % 3: no record, a caught record, an uncaught one.
    stored!(unc_new, uncaught_exception_a);
    #[test]
    fn uncaught_exception_matches() {
        boundary(unc_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x104a, 0x0041_2dd8);
            let info = fake_v0(0, FAKE).wrapping_add(8);
            match seed % 3 {
                0 => c.bus.write32(info, 0),
                k => {
                    c.bus.write32(info, DB + 0x300);
                    c.bus
                        .write32(DB + 0x314, if k == 1 { 0 } else { r.next_u32() | 1 });
                }
            }
        });
    }

    // Small requests: the real allocator serves them (the failing arm is unreachable).
    stored!(eha_new, eh_alloc_a);
    #[test]
    fn eh_alloc_matches() {
        boundary(eha_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x104b, 0x0041_28e0);
            c.g[A0][0] = ((seed % 4) * 8 + 8) as u64;
        });
    }

    // `free(NULL)`: the one path of the wrapper.
    stored!(ehf_new, eh_free_a);
    #[test]
    fn eh_free_matches() {
        boundary(ehf_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x104c, 0x0041_2908);
            c.g[A0][0] = 0;
        });
    }

    // Initialised and uninitialised context: the first-use zeroing and link, and the plain
    // return.
    stored!(ecs_new, eh_context_static_a);
    #[test]
    fn eh_context_static_matches() {
        boundary(ecs_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x104d, 0x0041_04e0);
            c.bus.write32(
                EH_CONTEXT_READY,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            for i in 0..4 {
                c.bus.write32(EH_CONTEXT + 4 * i, r.next_u32());
            }
        });
    }

    stored!(eci_new, eh_context_initialize_a);
    #[test]
    fn eh_context_initialize_matches() {
        boundary(eci_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x104e, 0x0041_04b8);
            c.bus.write32(
                EH_CONTEXT_READY,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
        });
    }

    // ----------------------------------------------------------------- leaf: ULEB128

    // One-, two-, three- and five-byte values and a six-byte run (groups past bit 31 wrap).
    stored!(dul_new, decode_uleb128_a);
    #[test]
    fn decode_uleb128_matches() {
        boundary_mapped(
            dul_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x104f, 0x0041_3b38);
                match seed % 5 {
                    0 => c.bus.write8(DB, (r.next_u32() & 0x7f) as u8),
                    1 => {
                        c.bus.write8(DB, 0x80 | (r.next_u32() & 0x7f) as u8);
                        c.bus.write8(DB + 1, (r.next_u32() & 0x7f) as u8);
                    }
                    2 => {
                        c.bus.write8(DB, 0x80);
                        c.bus.write8(DB + 1, 0x80);
                        c.bus.write8(DB + 2, (r.next_u32() & 0x7f) as u8);
                    }
                    3 => {
                        for i in 0..4u32 {
                            c.bus.write8(DB + i, 0xff);
                        }
                        c.bus.write8(DB + 4, 0x07);
                    }
                    _ => {
                        for i in 0..5u32 {
                            c.bus.write8(DB + i, 0x80 | (r.next_u32() as u8));
                        }
                        c.bus.write8(DB + 5, (r.next_u32() & 0x7f) as u8);
                    }
                }
                c.bus.write32(DB + 0x200, 0xdead_beef);
                c.g[A0][0] = DB as u64;
                c.g[A1][0] = (DB + 0x200) as u64;
            },
            keep_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- tables and frames

    /// A frame state (or a save area) at `f`: eh table `eh_ptr` at +4, cfa register and
    /// return-address column 1, registers 1, 3 and 5 saved directly (slots `0`, `0x10`, `0x20`
    /// from the base word `f + 0x700`), the return address `ret_pc` at the base, and filler
    /// after it.
    fn frame_area(c: &mut Cpu, r: &mut Rng, f: u32, eh_ptr: u32, ret_pc: u32) {
        c.bus.write32(f, f + 0x700);
        c.bus.write32(f + 4, eh_ptr);
        c.bus.write16(f + 0x298, 1);
        c.bus.write16(f + 0x29a, 1);
        for i in 0..80u32 {
            c.bus.write8(f + 0x29c + i, 0);
        }
        for (i, off) in [(1u32, 0u32), (3, 0x10), (5, 0x20)] {
            c.bus.write8(f + 0x29c + i, 1);
            c.bus.write32(f + 0x18 + i * 8, off);
            c.bus.write32(f + 0x1c + i * 8, 0);
        }
        c.bus.write32(f + 0x700, ret_pc);
        for i in 1..16u32 {
            c.bus.write32(f + 0x700 + i * 4, r.next_u32());
        }
    }

    fn put(c: &mut Cpu, at: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
    }

    const TBL_M: u32 = DB + 0x2200;
    const TBL_C: u32 = DB + 0x2100;
    const TBL_MISS: u32 = DB + 0x2180;
    const TBL_OLD: u32 = DB + 0x2300;
    const EH: u32 = DB + 0x100;
    const EHI: u32 = DB + 0x180;
    const UDP: u32 = DB + 0x200;
    const F1: u32 = DB + 0x4000;
    const F2: u32 = DB + 0x5000;
    const M: u32 = DB + 0x6000;
    const U0: u32 = DB + 0x7000;

    /// The four tables the throw fixtures use. New format (`version` -2): `TBL_M` has a row
    /// whose matcher refuses (info 0x10) and one it accepts (0x11); `TBL_C` one cleanup row
    /// (no info); `TBL_MISS` only a row away from the probes. `TBL_OLD`: the old format, one
    /// row covering 0x1000..0x2000, handler 0xabcd.
    fn tables(c: &mut Cpu) {
        put(
            c,
            TBL_M,
            &[
                NEW_EH_RUNTIME,
                0,
                0x1000,
                0x2000,
                0xaaaa,
                0x10,
                0x1000,
                0x2000,
                0xbbbb,
                0x11,
                NO_ROW,
                0,
                0,
                0,
            ],
        );
        put(
            c,
            TBL_C,
            &[
                NEW_EH_RUNTIME,
                0,
                0x1000,
                0x2000,
                0xcccc,
                0,
                NO_ROW,
                0,
                0,
                0,
            ],
        );
        put(
            c,
            TBL_MISS,
            &[
                NEW_EH_RUNTIME,
                0,
                0x3000,
                0x3100,
                0xdddd,
                0x11,
                NO_ROW,
                0,
                0,
                0,
            ],
        );
        put(c, TBL_OLD, &[0x1000, 0x2000, 0xabcd, NO_ROW]);
    }

    // ----------------------------------------------------------------- find_exception_handler

    // Random new-format tables of 1-4 rows (cleanup rows, rows the matcher refuses and accepts),
    // probes in and out of range, a missing table (seed % 11), a missing matcher (seed % 7), and
    // rethrows (seed % 5) from every row including the closing one.
    stored!(feh_new, find_exception_handler_a);
    #[test]
    fn find_exception_handler_matches() {
        boundary_mapped(
            feh_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1050, 0x0041_0930);
                let table = DB + 0x400;
                c.bus.write32(table, NEW_EH_RUNTIME);
                let n = 1 + seed % 4;
                for k in 0..n {
                    let start = 0x1000 + (r.next_u32() % 8) * 0x80;
                    let end = start + 0x80 * (1 + r.next_u32() % 8);
                    let info = [0, 0x10, 0x11][(r.next_u32() % 3) as usize];
                    put(c, table + 8 + 16 * k, &[start, end, 0x2000 + k, info]);
                }
                put(c, table + 8 + 16 * n, &[NO_ROW, 0, 0, 0]);
                c.bus.write32(EHI, if seed % 7 == 0 { 0 } else { FAKE });
                c.bus.write32(DB + 0x380, 0x7777);
                c.g[A0][0] = (0x1000 + r.next_u32() % 0x500) as u64;
                c.g[A1][0] = if seed % 11 == 0 { 0 } else { table as u64 };
                c.g[A2][0] = EHI as u64;
                c.g[A3][0] = 0;
                c.g[T0][0] = (DB + 0x380) as u64;
                if seed % 5 == 0 {
                    let k = r.next_u32() % (n + 1);
                    c.g[A0][0] = (table + 8 + 16 * k) as u64;
                    c.g[A3][0] = 1;
                }
            },
            matcher_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- get_reg_addr, copy_reg

    /// A save area at `a`: base word, 80 tags and slot words. Registers 0..7 form chains that
    /// only move forward (tag 2 names a later register, register 7 is direct), the rest are
    /// direct; `bad` clears the tag of one register (the abort arm).
    fn reg_area(c: &mut Cpu, r: &mut Rng, a: u32, base: u32, bad: Option<u32>) {
        c.bus.write32(a, base);
        for i in 0..80u32 {
            let tag = if i < 7 {
                [1u8, 2, 2, 1][(r.next_u32() % 4) as usize]
            } else {
                1
            };
            c.bus.write8(a + 0x29c + i, tag);
            let slot = if tag == 2 {
                i + 1 + r.next_u32() % (7 - i)
            } else {
                (r.next_u32() % 0x20) * 4
            };
            c.bus.write32(a + 0x18 + i * 8, slot);
            c.bus.write32(a + 0x1c + i * 8, r.next_u32());
        }
        c.bus.write32(a + 0x18 + 7 * 8, 0x24);
        if let Some(i) = bad {
            c.bus.write8(a + 0x29c + i, 0);
        }
    }

    // Registers 0..7 over random chains (direct and forwarded), no abort.
    stored!(gra_new, get_reg_addr_a);
    #[test]
    fn get_reg_addr_matches() {
        boundary_mapped(
            gra_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1051, 0x0041_0a78);
                reg_area(c, &mut r, DB + 0x400, DB + 0x1000, None);
                c.g[A0][0] = (seed % 8) as u64;
                c.g[A1][0] = (DB + 0x400) as u64;
            },
            keep_map,
            &[],
        );
    }

    // The abort arm: the tag of the asked register is 0 (real `abort`, logged).
    #[test]
    fn get_reg_addr_abort_matches() {
        boundary(gra_new, 40, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1052, 0x0041_0a78);
            reg_area(c, &mut r, DB + 0x400, DB + 0x1000, Some(seed % 8));
            c.g[A0][0] = (seed % 8) as u64;
            c.g[A1][0] = (DB + 0x400) as u64;
        });
    }

    // Registers over the three size classes (16 bytes below 31, 4 for 31..=63, 8 above) between
    // two save areas whose targets are pre-filled so a wrong size or address shows.
    stored!(cr_new, copy_reg_a);
    #[test]
    fn copy_reg_matches() {
        boundary(cr_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1053, 0x0041_0b00);
            let (src, dst) = (DB + 0x400, DB + 0xc00);
            reg_area(c, &mut r, src, DB + 0x1000, None);
            reg_area(c, &mut r, dst, DB + 0x1800, None);
            for i in 0..0x40u32 {
                c.bus.write32(DB + 0x1000 + i * 4, 0xa11c_0000 | i);
                c.bus.write32(DB + 0x1800 + i * 4, 0xbead_0000 | i);
            }
            let reg = if seed % 2 == 0 {
                seed / 2 % 8
            } else {
                [7, 8, 30, 31, 32, 47, 62, 63, 64, 70, 78][(seed / 2) as usize % 11]
            };
            c.g[A0][0] = reg as u64;
            c.g[A1][0] = src as u64;
            c.g[A2][0] = dst as u64;
        });
    }

    // ----------------------------------------------------------------- next_stack_level

    /// Gate word (and answer cell) of the `__frame_state_for` and `next_stack_level` fakes:
    /// gated through a RAM word so the other tests of the process run the generated bodies.
    const GATE: u32 = DB + 0xf00;
    const GATE_ON: u32 = 0xc0de_0001;
    const FSF_RESULT: u32 = DB + 0xf08;

    fn fake_frame_state_for(c: &mut Cpu) {
        if c.bus.read32(GATE) != GATE_ON {
            return fall_back(c);
        }
        c.g[V0][0] = sx(c.bus.read32(FSF_RESULT));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_frame_state_for() {
        hook(0x0041_4818, fake_frame_state_for);
    }

    // The fake resolves to a frame state at `DB+0x1000` (seed % 3 == 0: none, the chain ends).
    // Its cfa register is 0..2: the area `a1` has that register saved (the register search
    // arm), or its tag cleared on every other nine seeds (the word-shuffle arm).
    stored!(nsl_new, next_stack_level_a);
    #[test]
    fn next_stack_level_matches() {
        install_frame_state_for();
        boundary_mapped(
            nsl_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1054, 0x0041_0b80);
                let state = DB + 0x1000;
                let area = DB + 0x400;
                reg_area(c, &mut r, area, DB + 0x1800, None);
                for i in 0..0x40u32 {
                    c.bus.write32(state + i * 4, r.next_u32());
                }
                c.bus.write16(state + FS_CFA_REG, (seed / 3 % 3) as u16);
                if seed / 9 % 2 == 1 {
                    c.bus.write8(area + FS_SAVED + seed / 3 % 3, 0);
                }
                c.bus.write32(GATE, GATE_ON);
                c.bus
                    .write32(FSF_RESULT, if seed % 3 == 0 { 0 } else { state });
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = area as u64;
                c.g[A2][0] = (DB + 0x800) as u64;
            },
            keep_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- throw_helper

    /// The frame chain the `next_stack_level` fake walks: the n-th call answers word n of the
    /// sequence at `SEQ`; the generated body runs when the gate is off.
    const SEQ: u32 = DB + 0xe00;
    const SEQ_N: u32 = DB + 0xe80;

    fn fake_next_stack_level(c: &mut Cpu) {
        if c.bus.read32(GATE) != GATE_ON {
            return fall_back(c);
        }
        let n = c.bus.read32(SEQ_N);
        c.bus.write32(SEQ_N, n + 1);
        c.g[V0][0] = sx(c.bus.read32(SEQ + 4 * n));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_next_stack_level() {
        hook(0x0041_0b80, fake_next_stack_level);
    }

    // Nine chains over the probe pc 0x1500 (frame returns resolve to 0x1800):
    //  0 handler in the throw frame (the matcher refuses the first row, accepts the second)
    //  1 handler one frame up, so the registers of the frame between are copied
    //  2 a cleanup in the throw frame and nothing after: `__unwinding_cleanup`, no unwind
    //  3 a cleanup one frame up, the chain ends: unwind to it
    //  4 an empty chain: `__terminate`
    //  5 a rethrow from the first row of the throw frame's table
    //  6 an old-format table hit with the cleanup flag clear
    //  7 a new-format miss, then an old-format hit with the flag stale (cleanup): saved, unwind
    //  8 a cleanup, then a real handler: the saved cleanup wins
    stored!(th_new, throw_helper_a);
    #[test]
    fn throw_helper_matches() {
        install_next_stack_level();
        boundary_mapped(
            th_new,
            45,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1055, 0x0041_0c18);
                tables(c);
                let sc = seed % 9;
                let e1: u32 = match sc {
                    0 | 5 => TBL_M,
                    2 | 8 => TBL_C,
                    6 => TBL_OLD,
                    7 => TBL_MISS,
                    _ => 0,
                };
                let e2: u32 = match sc {
                    1 | 8 => TBL_M,
                    3 => TBL_C,
                    7 => TBL_OLD,
                    _ => 0,
                };
                let seq: &[u32] = match sc {
                    0 | 5 | 6 => &[F1],
                    1 => &[F1, F2, F1],
                    2 => &[F1, F2, 0],
                    3 => &[F1, F2, 0, F1],
                    4 => &[0],
                    7 => &[F1, F2, 0, F1],
                    _ => &[F1, F2],
                };
                frame_area(c, &mut r, F1, e1, 0x1801);
                frame_area(c, &mut r, F2, e2, 0x1901);
                frame_area(c, &mut r, M, 0, 0);
                for (i, f) in seq.iter().enumerate() {
                    c.bus.write32(SEQ + 4 * i as u32, *f);
                }
                c.bus.write32(SEQ_N, 0);
                c.bus.write32(GATE, GATE_ON);
                c.bus.write32(EHI, FAKE);
                put(
                    c,
                    EH,
                    &[0x5555, 0, EHI, if sc == 5 { TBL_M + 8 } else { 0 }],
                );
                c.bus.write32(UDP, U0);
                c.g[A0][0] = EH as u64;
                c.g[A1][0] = 0x1500;
                c.g[A2][0] = M as u64;
                c.g[A3][0] = UDP as u64;
            },
            matcher_map,
            &[],
        );
    }

    // =============================================================================================
    // List n4-eh-2: LEB128, frame registry, longjmp throws, landing pads.

    /// Gate words of the fakes below (a RAM word each, so the other tests of the process run the
    /// real bodies): 0 runs the real function, 1 returns (`v0` as noted), 2 unwinds.
    const TERM_GATE: u32 = DB + 0xf20;
    const THROW_GATE: u32 = DB + 0xf24;
    const FREE_GATE: u32 = DB + 0xf28;
    const SJ_GATE: u32 = DB + 0xf2c;
    /// What the fake `terminate()` answers in `v0` (a record to clear).
    const TERM_V0: u32 = DB + 0x700;

    fn gated(c: &mut Cpu, gate: u32, v0: u32) {
        match c.bus.read32(gate) {
            0 => fall_back(c),
            1 => {
                c.g[V0][0] = sx(v0);
                c.pc = c.g[RA][0] as u32;
            }
            _ => c.pc = 0xdead_0000,
        }
    }
    fn fake_terminate(c: &mut Cpu) {
        gated(c, TERM_GATE, TERM_V0);
    }
    fn fake_throw_bad_cast(c: &mut Cpu) {
        gated(c, THROW_GATE, 0);
    }
    fn fake_free(c: &mut Cpu) {
        gated(c, FREE_GATE, 0);
    }
    fn fake_sjthrow(c: &mut Cpu) {
        gated(c, SJ_GATE, 0);
    }
    fn install_fakes() {
        hook(0x0041_2800, fake_terminate);
        hook(0x0041_2cd8, fake_throw_bad_cast);
        hook(0x0041_8910, fake_free);
        hook(0x0041_0570, fake_sjthrow);
    }

    // ----------------------------------------------------------------- decode_sleb128

    // One byte (positive and negative), two bytes, a four-byte run whose sign extends from
    // shift 28, one that ends at shift 28 positive, five bytes (shift 35: no extension) and a
    // six-byte run.
    stored!(dsl_new, decode_sleb128_a);
    #[test]
    fn decode_sleb128_matches() {
        boundary_mapped(
            dsl_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1060, 0x0041_3b80);
                let lo = |r: &mut Rng| (r.next_u32() & 0x3f) as u8;
                let more = |r: &mut Rng| 0x80 | (r.next_u32() & 0x7f) as u8;
                match seed % 7 {
                    0 => c.bus.write8(DB, lo(&mut r)),
                    1 => c.bus.write8(DB, 0x40 | lo(&mut r)),
                    2 => {
                        c.bus.write8(DB, more(&mut r));
                        c.bus.write8(DB + 1, (r.next_u32() & 0x7f) as u8);
                    }
                    3 => {
                        for i in 0..3u32 {
                            c.bus.write8(DB + i, more(&mut r));
                        }
                        c.bus.write8(DB + 3, 0x40 | lo(&mut r));
                    }
                    4 => {
                        for i in 0..3u32 {
                            c.bus.write8(DB + i, more(&mut r));
                        }
                        c.bus.write8(DB + 3, lo(&mut r));
                    }
                    5 => {
                        for i in 0..4u32 {
                            c.bus.write8(DB + i, more(&mut r));
                        }
                        c.bus.write8(DB + 4, (r.next_u32() & 0x7f) as u8);
                    }
                    _ => {
                        for i in 0..5u32 {
                            c.bus.write8(DB + i, more(&mut r));
                        }
                        c.bus.write8(DB + 5, (r.next_u32() & 0x7f) as u8);
                    }
                }
                c.bus.write32(DB + 0x200, 0xdead_beef);
                c.g[A0][0] = DB as u64;
                c.g[A1][0] = (DB + 0x200) as u64;
            },
            keep_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- frame descriptions

    /// A chain of `n` FDEs at `at` (`length` 0x10 or 0x14, a CIE offset that is 0 for a quarter
    /// of them (a CIE: skipped), a pc, a range) ending in the zero length; returns the address
    /// after the terminator.
    fn fde_chain(c: &mut Cpu, r: &mut Rng, at: u32, n: u32, zero_pc: bool) -> u32 {
        let mut p = at;
        for _ in 0..n {
            let len = 0x10 + 4 * (r.next_u32() % 2);
            c.bus.write32(p, len);
            c.bus.write32(
                p + FDE_CIE,
                if r.next_u32() % 4 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            let pc = if zero_pc && r.next_u32() % 4 == 0 {
                0
            } else {
                0x1000 + (r.next_u32() % 0x100) * 0x10
            };
            c.bus.write32(p + FDE_PC_BEGIN, pc);
            c.bus
                .write32(p + FDE_PC_RANGE, 0x10 + (r.next_u32() % 4) * 0x10);
            p += len + 4;
        }
        c.bus.write32(p, 0);
        p + 4
    }

    // Chains of 0..5 entries: CIEs, zero pcs, plain entries.
    stored!(cf_new, count_fdes_a);
    #[test]
    fn count_fdes_matches() {
        boundary_mapped(
            cf_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1061, 0x0041_3f38);
                fde_chain(c, &mut r, DB + 0x800, seed % 6, true);
                c.g[A0][0] = (DB + 0x800) as u64;
            },
            keep_map,
            &[],
        );
    }

    /// `n` FDEs at `base + 16 i` with the pcs `pcs`, and the pointer array of `order` at `arr`.
    fn fde_array(c: &mut Cpu, base: u32, arr: u32, pcs: &[u32]) {
        for (i, pc) in pcs.iter().enumerate() {
            let f = base + 16 * i as u32;
            c.bus.write32(f, 0x10);
            c.bus.write32(f + FDE_CIE, 1);
            c.bus.write32(f + FDE_PC_BEGIN, *pc);
            c.bus.write32(f + FDE_PC_RANGE, 8);
            c.bus.write32(arr + 4 * i as u32, f);
        }
    }

    fn random_pcs(r: &mut Rng, n: u32) -> Vec<u32> {
        (0..n)
            .map(|_| 0x1000 + (r.next_u32() % 12) * 0x10)
            .collect()
    }

    // Two sorted vectors of 0..6 entries each (ties included, either empty): the shifting loop
    // and the plain placement.
    #[test]
    fn fde_merge_matches() {
        boundary_mapped(
            fde_merge_a,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1062, 0x0041_3bd0);
                let (dst, src) = (DB + 0x1000, DB + 0x1010);
                let mut a = random_pcs(&mut r, seed % 7);
                let mut b = random_pcs(&mut r, seed / 7 % 7);
                a.sort();
                b.sort();
                fde_array(c, DB + 0x1800, DB + 0x1100, &a);
                fde_array(c, DB + 0x2000, DB + 0x1400, &b);
                c.bus.write32(dst, DB + 0x1100);
                c.bus.write32(dst + 4, a.len() as u32);
                c.bus.write32(src, DB + 0x1400);
                c.bus.write32(src + 4, b.len() as u32);
                c.g[A0][0] = dst as u64;
                c.g[A1][0] = src as u64;
            },
            keep_map,
            &[],
        );
    }

    /// The accumulator at `DB+0x1000` for `n` unsorted FDEs (and a pre-existing erratic count of
    /// `seed % 2` with a marked first slot).
    fn accu(c: &mut Cpu, r: &mut Rng, seed: u32, n: u32) -> u32 {
        let pcs = random_pcs(r, n);
        let a = DB + 0x1000;
        fde_array(c, DB + 0x1800, DB + 0x1100, &pcs);
        c.bus.write32(a, DB + 0x1100);
        c.bus.write32(a + 4, n);
        c.bus.write32(a + 8, DB + 0x1300);
        c.bus.write32(a + 0xc, seed % 2);
        c.bus.write32(DB + 0x1300, 0x5151_5151);
        a
    }

    // 0..8 FDEs in random order (ties included): chains broken and popped, compaction, and a
    // non-empty erratic vector.
    #[test]
    fn fde_split_matches() {
        boundary_mapped(
            fde_split_a,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1063, 0x0041_49f0);
                let a = accu(c, &mut r, seed, seed % 9);
                c.g[A0][0] = a as u64;
                c.g[A1][0] = (a + 8) as u64;
            },
            keep_map,
            &[],
        );
    }

    // Split, heap-sort (0..8 erratic entries, so n < 2 and the sort loop), merge, free (a fake
    // that answers 0). The abort arms are unreachable (the counts add up by construction).
    stored!(efs_new, end_fde_sort_a);
    #[test]
    fn end_fde_sort_matches() {
        install_fakes();
        boundary_mapped(
            efs_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1064, 0x0041_3cd0);
                let n = seed % 9;
                let a = accu(c, &mut r, 0, n);
                c.bus.write32(FREE_GATE, 1);
                c.g[A0][0] = a as u64;
                c.g[A1][0] = n as u64;
            },
            ignored_args_map,
            &[],
        );
    }

    /// An object `ob` (pc range `begin..end`) over `n` FDEs at `base` (sorted, ranges 0x60).
    fn object(c: &mut Cpu, ob: u32, begin: u32, end: u32, base: u32, n: u32, next: u32) {
        let pcs: Vec<u32> = (0..n).map(|i| begin + 0x80 * i).collect();
        fde_array(c, base, base + 0x200, &pcs);
        for i in 0..n {
            c.bus.write32(base + 16 * i + FDE_PC_RANGE, 0x60);
        }
        c.bus.write32(ob + OB_PC_BEGIN, begin);
        c.bus.write32(ob + OB_PC_END, end);
        c.bus.write32(ob + OB_FDE_ARRAY, base + 0x200);
        c.bus.write32(ob + OB_COUNT, n);
        c.bus.write32(ob + OB_NEXT, next);
    }

    // Object lists of two objects: the first initialised or (seed % 4 == 0) not yet (an empty
    // chain, so the real `frame_init` runs and leaves the range empty), the second always;
    // probes below, inside and above both ranges, in the gaps between FDEs, in an object with
    // no FDEs (seed % 5 == 0) and past the end of the list.
    stored!(ff_new, find_fde_a);
    #[test]
    fn find_fde_matches() {
        install_fakes();
        boundary(ff_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1065, 0x0041_4148);
            let (o1, o2) = (DB + 0x100, DB + 0x120);
            let n1 = if seed % 5 == 0 {
                0
            } else {
                1 + r.next_u32() % 5
            };
            let n2 = 1 + r.next_u32() % 5;
            object(c, o1, 0x1000, 0x1400, DB + 0x2000, n1, o2);
            object(c, o2, 0x2000, 0x2400, DB + 0x3000, n2, 0);
            if seed % 4 == 0 {
                c.bus.write32(o1 + OB_PC_BEGIN, 0);
                c.bus.write32(o1 + OB_FDE_ARRAY, 0);
                c.bus.write32(o1 + OB_FDE_BEGIN, DB + 0x4000);
                c.bus.write32(DB + 0x4000, 0);
            }
            c.bus.write32(FREE_GATE, 1);
            c.bus.write32(OBJECT_LIST, o1);
            c.g[A0][0] = (0x0f80 + r.next_u32() % 0x1600) as u64;
        });
    }

    // One chain (`ob+0xc == 0`) or a null-terminated list of two, of 0..4 FDEs each with
    // nonzero pcs (so `count_fdes` and `add_fdes` agree and the sort's abort arms stay quiet);
    // the real `malloc`, `count_fdes`, `add_fdes`, `end_fde_sort` and a fake `free`.
    #[test]
    fn frame_init_matches() {
        install_fakes();
        boundary_mapped(
            frame_init_a,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1066, 0x0041_4008);
                let ob = DB + 0x100;
                let c1 = DB + 0x1000;
                let e1 = fde_chain(c, &mut r, c1, seed % 5, false);
                if seed % 2 == 0 {
                    c.bus.write32(ob + OB_FDE_BEGIN, c1);
                    c.bus.write32(ob + OB_FDE_ARRAY, 0);
                } else {
                    fde_chain(c, &mut r, e1, seed / 2 % 5, false);
                    let list = DB + 0x180;
                    c.bus.write32(list, c1);
                    c.bus.write32(list + 4, e1);
                    c.bus.write32(list + 8, 0);
                    c.bus.write32(ob + OB_FDE_BEGIN, list);
                    c.bus.write32(ob + OB_FDE_ARRAY, list);
                }
                c.bus.write32(FREE_GATE, 1);
                c.g[A0][0] = ob as u64;
            },
            ignored_args_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- frame registry

    // A registry with an old head (or none), an object block filled with junk.
    #[test]
    fn register_frame_info_matches() {
        boundary_mapped(
            register_frame_info_a,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1067, 0x0041_46d0);
                let ob = DB + 0x100;
                for i in 0..8 {
                    c.bus.write32(ob + 4 * i, r.next_u32());
                }
                c.bus
                    .write32(OBJECT_LIST, if seed % 3 == 0 { 0 } else { r.next_u32() });
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = ob as u64;
            },
            keep_map,
            &[],
        );
    }

    #[test]
    fn register_frame_info_table_matches() {
        boundary_mapped(
            register_frame_info_table_a,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1068, 0x0041_4728);
                let ob = DB + 0x100;
                for i in 0..8 {
                    c.bus.write32(ob + 4 * i, r.next_u32());
                }
                c.bus
                    .write32(OBJECT_LIST, if seed % 3 == 0 { 0 } else { r.next_u32() });
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = ob as u64;
            },
            keep_map,
            &[],
        );
    }

    // `malloc(0x18)` (real), then the registration through the table (real, as the old tail
    // jump does).
    #[test]
    fn register_frame_matches() {
        boundary(register_frame_a, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1069, 0x0041_46f8);
            c.bus.write32(OBJECT_LIST, r.next_u32());
            c.g[A0][0] = r.next_u32() as u64;
        });
    }

    #[test]
    fn register_frame_table_matches() {
        boundary(register_frame_table_a, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x106a, 0x0041_4750);
            c.bus.write32(OBJECT_LIST, r.next_u32());
            c.g[A0][0] = r.next_u32() as u64;
        });
    }

    // Registered objects (one to three) and a begin that matches one of them or none: the real
    // `__deregister_frame_info`, then the fake `free` with its answer.
    stored!(drf_new, deregister_frame_a);
    #[test]
    fn deregister_frame_matches() {
        install_fakes();
        boundary(drf_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x106b, 0x0041_47f8);
            let (o1, o2, o3) = (DB + 0x100, DB + 0x120, DB + 0x140);
            let n = 1 + seed % 3;
            let obs = [o1, o2, o3];
            for k in 0..n {
                let ob = obs[k as usize];
                c.bus.write32(ob + OB_FDE_BEGIN, 0x7000 + 0x100 * k);
                c.bus.write32(ob + OB_FDE_ARRAY, 0);
                c.bus.write32(
                    ob + OB_NEXT,
                    if k + 1 < n { obs[k as usize + 1] } else { 0 },
                );
            }
            c.bus.write32(OBJECT_LIST, o1);
            c.bus.write32(FREE_GATE, 1);
            c.g[A0][0] = (0x7000 + 0x100 * (r.next_u32() % n)) as u64;
        });
    }

    // ----------------------------------------------------------------- terminate and friends

    // The fake `terminate()` unwinds: the only arm the old recursion allows; the call is made
    // once with no arguments.
    #[test]
    fn set_terminate_unwinds_matches() {
        install_fakes();
        boundary(set_terminate_a, 40, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x106c, 0x0041_2818);
            c.bus.write32(TERM_GATE, 2);
            c.bus.write32(TERMINATE_HANDLER, r.next_u32());
            c.g[A0][0] = r.next_u32() as u64;
        });
    }

    // Typed only (the old body recurses through `terminate` when it returns): the store arm,
    // with a fake `terminate()` that returns.
    #[test]
    fn set_terminate_stores() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        eh_machine(&mut c, 1, 0x106d, 0x0041_2818);
        c.bus.write32(TERM_GATE, 1);
        c.bus.write32(TERMINATE_HANDLER, 0x1234_5678);
        c.g[A0][0] = 0x0abc_def0;
        c.g[RA][0] = sx(0x0010_0004);
        set_terminate_a(&mut c);
        assert_eq!(c.bus.read32(TERMINATE_HANDLER), 0x0abc_def0);
        assert_eq!(c.g[V0][0] as u32, 0x1234_5678);
        assert_eq!(c.pc, 0x0010_0004);
    }

    // The record present (cleared), and absent (the fake `terminate()` answers a record that is
    // cleared instead, as the old body did).
    stored!(ue_new, uncatch_exception_a);
    #[test]
    fn uncatch_exception_matches() {
        install_fakes();
        boundary(ue_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x106e, 0x0041_2af0);
            let info = fake_v0(0, FAKE).wrapping_add(8);
            c.bus.write32(TERM_GATE, 1);
            c.bus
                .write32(info, if seed % 2 == 0 { 0 } else { DB + 0x300 });
            c.bus.write32(DB + 0x314, r.next_u32());
            c.bus.write32(TERM_V0 + 0x14, r.next_u32());
        });
    }

    // No matcher (the record's first word 0), and a matcher whose answer (a1, the type, odd
    // accepts) is 0 or nonzero. The getter slot is moved off `FAKE` so only the matcher call is
    // steered.
    stored!(erm_new, eh_rtime_match_a);
    #[test]
    fn eh_rtime_match_matches() {
        boundary_mapped(
            erm_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x106f, 0x0041_0800);
                c.bus.write32(EH_CONTEXT_GETTER, FAKE + 0x10);
                let info = fake_v0(0, FAKE + 0x10).wrapping_add(8);
                c.bus.write32(info, DB + 0x300);
                c.bus
                    .write32(DB + 0x300, if seed % 4 == 0 { 0 } else { FAKE });
                c.g[A0][0] = r.next_u32() as u64;
            },
            matcher_map,
            &[],
        );
    }

    // The landing pads: `__cp_pop_exception(s4)` then the jump into the dispatcher; the tail
    // call after `terminate()` (a fake that returns, and a fake `__throw_bad_cast`); the bare
    // tail jump. What the jumps reach is the real dispatcher code, run identically on both
    // sides.
    #[test]
    fn eh_pop_then_dispatch_matches() {
        boundary_mapped(
            eh_pop_then_dispatch_a,
            40,
            &|c, seed| {
                fakes::may_not_return();
                eh_machine(c, seed, 0x1070, 0x0041_2cb4);
                // A record whose use count stays above zero after the pop.
                c.g[S4][0] = (DB + 0x300) as u64;
                c.bus.write32(DB + 0x320, 5);
                c.bus.write32(DB + 0x324, 0);
            },
            pop_dispatch_map,
            &[],
        );
    }

    /// `__check_eh_spec`'s entry in the function table of [`eh_resume_412b98_matches`]: its slot
    /// (the port) at every `pc`, as the skeleton build's wrapper does. The generated wrapper runs
    /// the generated body for entries other than the start, so with the oracle the typed tail
    /// jump would run the old dispatcher and its outcome (the stale argument registers of its
    /// calls) would differ from a replay's, where the port runs.
    fn check_eh_spec_via_slot(c: &mut Cpu) {
        ssx3_ee_rt::prof::enter(c, 0x0041_2b20);
        let port = ssx3_game_base::ports::get(0x0041_2b20).expect("__check_eh_spec has a slot");
        port(c);
    }

    fn resume_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE.get_or_init(|| {
            let mut table = ssx3_game_base::ports::ranges().to_vec();
            let e = table
                .iter_mut()
                .find(|e| e.start == 0x0041_2b20)
                .expect("__check_eh_spec is in the function table");
            assert!(e.start <= SPEC_RESUME_B && SPEC_RESUME_B < e.end);
            e.f = check_eh_spec_via_slot;
            table
        })
    }

    /// The bare tail jump lands in the dispatcher's cleanup pad, set up as
    /// `check_eh_spec_resume_b98_matches` sets it up: its `__throw` is the logging fake that
    /// unwinds (the real unwinder would walk hash words of the image). On both sides the jump
    /// reaches the dispatcher's port through its slot ([`resume_table`]; the dispatcher itself
    /// is compared with the old one by `check_eh_spec_resume_b98_matches`), in a child process
    /// because the function table is the process's.
    #[test]
    fn eh_resume_412b98_matches() {
        fakes::in_child(module_path!(), "eh_resume_412b98_matches", || {
            install_eh3_fakes();
            boundary(eh_resume_412b98_a, 40, &|c, seed| {
                ssx3_ee_rt::funcs::register_functions(resume_table());
                fakes::may_not_return();
                let mut r = spec_fixture(c, seed, 0x1071, 0x0041_2cc4);
                spec_landing(c, seed, &mut r);
            });
        });
    }

    #[test]
    fn eh_terminate_bad_cast_matches() {
        install_fakes();
        boundary(eh_terminate_bad_cast_a, 40, &|c, seed| {
            fakes::may_not_return();
            eh_machine(c, seed, 0x1072, 0x0041_2ccc);
            c.bus.write32(TERM_GATE, 1);
            c.bus.write32(THROW_GATE, 1);
        });
    }

    // ----------------------------------------------------------------- longjmp throws

    /// The thread context at `ctx` (what the fake getter answers), its chain cell pointing at a
    /// jump node `C` (`next` nonzero unless `seed % 4 == 3`, label a non-entry address, with
    /// `fp`/`sp`), cleanup links: none (`seed % 4 == 0`), one or two (each `{ next, FAKE,
    /// arg }`); the context's `+8` word is zero for `seed % 4 == 2` (no handler: `terminate()`).
    fn throw_fixture(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let ctx = fake_v0(0, FAKE);
        let (node, l1, l2) = (DB + 0x300, DB + 0x400, DB + 0x420);
        c.bus.write32(ctx + 4, node);
        c.bus
            .write32(ctx + 8, if seed % 4 == 2 { 0 } else { r.next_u32() | 1 });
        c.bus
            .write32(node, if seed % 4 == 3 { 0 } else { r.next_u32() | 1 });
        c.bus.write32(node + 4, if seed % 4 == 0 { 0 } else { l1 });
        c.bus.write32(node + JN_FP, r.next_u32());
        c.bus.write32(node + JN_LABEL, DB + 0x900 + 4 * (seed % 5));
        c.bus.write32(node + JN_SP, SP_TEST - 0x2000);
        c.bus.write32(l1, if seed % 8 >= 4 { l2 } else { 0 });
        c.bus.write32(l1 + SJ_LINK_FUNC, FAKE);
        c.bus.write32(l1 + SJ_LINK_ARG, r.next_u32());
        c.bus.write32(l2, 0);
        c.bus.write32(l2 + SJ_LINK_FUNC, FAKE);
        c.bus.write32(l2 + SJ_LINK_ARG, r.next_u32());
    }
    const SP_TEST: u32 = crate::difftest::SP;

    // Chains with and without cleanup links (one or two matchers called), a handler context
    // missing (`__terminate` first, a real call through the slot), a last node. The jump out
    // is a fake call to the label. The restart arm (label = the entry) is not reached: it
    // would loop on the fake getter.
    #[test]
    fn sjthrow_matches() {
        boundary(sjthrow_a, SEEDS, &|c, seed| {
            fakes::may_not_return();
            let mut r = eh_machine(c, seed, 0x1073, 0x0041_0570);
            throw_fixture(c, seed, &mut r);
        });
    }

    // As above for `__sjpopnthrow`, with a fake `__sjthrow` that unwinds (the real one never
    // returns, and the fall-through into `__eh_rtime_match` after it is dead: the typed body
    // halts there).
    #[test]
    fn sjpopnthrow_matches() {
        install_fakes();
        boundary(sjpopnthrow_a, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1074, 0x0041_06e8);
            throw_fixture(c, seed, &mut r);
            c.bus.write32(SJ_GATE, 2);
        });
    }

    // =============================================================================================
    // List n4-eh-3: the throw entry points, handler records, the frame state resolver.
    //
    // Fakes (gated through a RAM word each, so the other tests of the process run the real
    // bodies): 0 runs the real function, 1 returns (`v0` from an answer cell), 2 unwinds. The
    // fake `__throw` dumps the registers a landing would see (callee-saved registers, `sp`, `ra`)
    // into RAM, so the comparison covers the register state the typed side leaves a call with.

    const G_THROW: u32 = DB + 0xf40;
    const G_RTTI: u32 = DB + 0xf44;
    const G_UNC: u32 = DB + 0xf48;
    const G_CEI: u32 = DB + 0xf4c;
    const G_SCP: u32 = DB + 0xf50;
    const G_BADT: u32 = DB + 0xf54;
    const G_PUSH: u32 = DB + 0xf58;
    const G_ALLOC: u32 = DB + 0xf5c;
    const G_ISPTR: u32 = DB + 0xf60;
    const G_MALLOC: u32 = DB + 0xf64;
    const G_THELP: u32 = DB + 0xf68;
    const A_SCP: u32 = DB + 0xf80;
    const A_ALLOC: u32 = DB + 0xf84;
    const A_ISPTR: u32 = DB + 0xf88;
    const A_MALLOC: u32 = DB + 0xf8c;
    const A_HANDLER: u32 = DB + 0xf90;
    const A_USTATE: u32 = DB + 0xf94;
    const A_BIAS: u32 = DB + 0xf98;
    const A_SLOT: u32 = DB + 0xf9c;
    const RTTI_MASK: u32 = DB + 0xfa0;
    const RTTI_N: u32 = DB + 0xfa4;
    const THROW_N: u32 = DB + 0xfa8;
    const ZERO: u32 = DB + 0xfac;
    const DUMP: u32 = DB + 0xd00;

    /// The gate protocol: `answer` is the cell `v0` comes from when the gate is 1.
    fn gated_at(c: &mut Cpu, gate: u32, answer: u32) {
        match c.bus.read32(gate) {
            0 => fall_back(c),
            1 => {
                let v = c.bus.read32(answer);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
            _ => c.pc = 0xdead_0000,
        }
    }

    fn f_throw(c: &mut Cpu) {
        let gate = c.bus.read32(G_THROW);
        if gate == 0 {
            return fall_back(c);
        }
        let n = c.bus.read32(THROW_N);
        c.bus.write32(THROW_N, n + 1);
        let at = DUMP + 0x60 * n;
        let regs = [S0, S1, S2, S3, S4, S5, S6, S7, FP, SP, RA];
        for (i, r) in regs.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, c.g[*r][0] as u32);
        }
        if gate == 1 {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        } else {
            c.pc = 0xdead_0000;
        }
    }
    fn f_rtti(c: &mut Cpu) {
        if c.bus.read32(G_RTTI) == 0 {
            return fall_back(c);
        }
        let n = c.bus.read32(RTTI_N);
        c.bus.write32(RTTI_N, n + 1);
        let v = (c.bus.read32(RTTI_MASK) >> (n & 31)) & 1;
        c.g[V0][0] = v as u64;
        c.pc = c.g[RA][0] as u32;
    }
    fn f_unc(c: &mut Cpu) {
        gated_at(c, G_UNC, ZERO);
    }
    fn f_cei(c: &mut Cpu) {
        gated_at(c, G_CEI, ZERO);
    }
    fn f_scp(c: &mut Cpu) {
        gated_at(c, G_SCP, A_SCP);
    }
    fn f_badt(c: &mut Cpu) {
        gated_at(c, G_BADT, A_SCP);
    }
    fn f_push(c: &mut Cpu) {
        gated_at(c, G_PUSH, ZERO);
    }
    fn f_alloc(c: &mut Cpu) {
        gated_at(c, G_ALLOC, A_ALLOC);
    }
    fn f_isptr(c: &mut Cpu) {
        gated_at(c, G_ISPTR, A_ISPTR);
    }
    fn f_malloc(c: &mut Cpu) {
        gated_at(c, G_MALLOC, A_MALLOC);
    }
    /// `throw_helper`: stores the answer state in `*udata_p` (a3), rewrites the saved `s0` slot of
    /// the throw frame (so the landing restores a changed register) and answers the handler.
    fn f_thelp(c: &mut Cpu) {
        if c.bus.read32(G_THELP) == 0 {
            return fall_back(c);
        }
        let (a2, a3) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
        let state = c.bus.read32(A_USTATE);
        c.bus.write32(a3, state);
        let frame = a2.wrapping_sub(0x2f0);
        let bias = c.bus.read32(A_BIAS);
        let slot = c.bus.read32(A_SLOT);
        c.bus
            .write64(frame + 0x5f0 + bias, slot as u64 | 0xabcd_0000_0000);
        c.g[V0][0] = sx(c.bus.read32(A_HANDLER));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_eh3_fakes() {
        install_fakes();
        macro_rules! h {
            ($slot:ident, $fake:ident, $prev:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::s15::$slot)),
                    $fake,
                )
            };
        }
        h!(OVERRIDE_00410F48, f_throw, F_THROW_PREV);
        h!(OVERRIDE_00415260, f_rtti, F_RTTI_PREV);
        h!(OVERRIDE_00412AF0, f_unc, F_UNC_PREV);
        h!(OVERRIDE_00412848, f_cei, F_CEI_PREV);
        h!(OVERRIDE_004128A8, f_scp, F_SCP_PREV);
        h!(OVERRIDE_00412E80, f_badt, F_BADT_PREV);
        h!(OVERRIDE_00412998, f_push, F_PUSH_PREV);
        h!(OVERRIDE_004128E0, f_alloc, F_ALLOC_PREV);
        h!(OVERRIDE_00415728, f_isptr, F_ISPTR_PREV);
        h!(OVERRIDE_004188C0, f_malloc, F_MALLOC_PREV);
        h!(OVERRIDE_00410C18, f_thelp, F_THELP_PREV);
        install_frame_state_for();
    }

    // ----------------------------------------------------------------- table accessors

    // Leaf: halfwords of both signs.
    stored!(gtv_new, get_eh_table_version_a);
    #[test]
    fn get_eh_table_version_matches() {
        boundary_mapped(
            gtv_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1090, 0x0041_0848);
                let t = DB + 0x100 + 4 * (seed % 16);
                c.bus.write16(t + 6, r.next_u32() as u16);
                c.g[A0][0] = t as u64;
            },
            keep_map,
            &[],
        );
    }

    stored!(gtl_new, get_eh_table_language_a);
    #[test]
    fn get_eh_table_language_matches() {
        boundary_mapped(
            gtl_new,
            SEEDS,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1091, 0x0041_0850);
                let t = DB + 0x100 + 4 * (seed % 16);
                c.bus.write16(t + 4, r.next_u32() as u16);
                c.g[A0][0] = t as u64;
            },
            keep_map,
            &[],
        );
    }

    // No effect: the typed adapter returns to `ra` and leaves the memory alone.
    #[test]
    fn unwinding_cleanup_matches() {
        boundary_mapped(
            unwinding_cleanup_a,
            8,
            &|c, seed| {
                eh_machine(c, seed, 0x1092, 0x0041_0c10);
            },
            keep_map,
            &[],
        );
        let mut c = crate::difftest::fresh();
        c.g[RA][0] = 0x1234;
        unwinding_cleanup_a(&mut c);
        assert_eq!(c.pc, 0x1234);
    }

    // ----------------------------------------------------------------- new_eh_context

    // `malloc` real for even seeds (a block from the test heap, `memset` real), faked to fail for
    // odd ones (`__terminate()` through the slot, then `memset(0, ..)` and the store at 4).
    stored!(nec_new, new_eh_context_a);
    #[test]
    fn new_eh_context_matches() {
        install_eh3_fakes();
        boundary(nec_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x1093, 0x0041_0410);
            if seed % 2 == 1 {
                c.bus.write32(G_MALLOC, 1);
                c.bus.write32(A_MALLOC, 0);
            }
        });
    }

    // ----------------------------------------------------------------- old_find_exception_handler

    // Tables of 0..7 rows around `pc = 0x1500` with random (unsorted) bounds, a null table every
    // 11th seed and an empty one every 13th: covering and not covering rows, nesting and
    // non-nesting second rows, a row past `pc` ending the scan with and without a best.
    stored!(ofh_new, old_find_exception_handler_a);
    #[test]
    fn old_find_exception_handler_matches() {
        boundary_mapped(
            ofh_new,
            400,
            &|c, seed| {
                let mut r = eh_machine(c, seed, 0x1094, 0x0041_0858);
                let pc = 0x1500u32;
                let base = DB + 0x400;
                let rows = if seed % 13 == 0 { 0 } else { r.next_u32() % 8 };
                for i in 0..rows {
                    let start = (pc + 0x100).wrapping_sub(r.next_u32() % 0x200);
                    let end = start.wrapping_add(r.next_u32() % 0x300);
                    let at = base + 12 * i;
                    c.bus.write32(at, start);
                    c.bus.write32(at + 4, end);
                    c.bus.write32(at + 8, r.next_u32() | 1);
                }
                c.bus.write32(base + 12 * rows, 0xffff_ffff);
                c.g[A0][0] = pc as u64;
                c.g[A1][0] = if seed % 11 == 0 { 0 } else { base as u64 };
            },
            keep_map,
            &[],
        );
    }

    // ----------------------------------------------------------------- __cp_push_exception

    // Real allocator and `__get_eh_info` (the slot fake answers the context); the chain head cell
    // holds a random record.
    #[test]
    fn cp_push_exception_matches() {
        boundary(cp_push_exception_a, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1095, 0x0041_2998);
            c.bus
                .write32(fake_v0(0, FAKE).wrapping_add(8), r.next_u32());
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
        });
    }

    // ----------------------------------------------------------------- __cp_pop_exception

    // Nine chains (`seed % 9`) over a record `REC`; `seed / 9` odd gives it a cleanup function
    // (a fake call), `seed / 18` odd makes its type a pointer (no object free):
    //  0 count stays above zero          1 head record, nothing caught: left alone
    //  2 head record with a caught word  3 one record in front of it
    //  4 two records in front            5 one record in front, chain ends: `terminate()`
    //  6 empty chain: `terminate()`      7 two in front, chain ends: `terminate()`
    //  8 as 2 with both options on
    // `free` and `terminate` are faked (their calls and arguments are compared).
    #[test]
    fn cp_pop_exception_matches() {
        install_eh3_fakes();
        boundary(cp_pop_exception_a, 180, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1096, 0x0041_2a28);
            c.bus.write32(FREE_GATE, 1);
            c.bus.write32(TERM_GATE, 1);
            c.bus.write32(G_ISPTR, 1);
            let (rec, x, y) = (DB + 0x400, DB + 0x440, DB + 0x480);
            let info = fake_v0(0, FAKE).wrapping_add(8);
            let sc = seed % 9;
            let (cleanup, ptr) = if sc == 8 {
                (true, true)
            } else {
                (seed / 9 % 2 == 1, seed / 18 % 2 == 1)
            };
            c.bus.write64(rec + 0x20, if sc == 0 { 2 } else { 1 });
            c.bus.write32(
                rec + 0x14,
                if matches!(sc, 1) { 0 } else { r.next_u32() | 1 },
            );
            c.bus.write32(rec + 0x10, if cleanup { FAKE } else { 0 });
            c.bus.write32(rec + 8, r.next_u32());
            c.bus.write32(rec + 0xc, r.next_u32());
            c.bus.write32(rec + 0x18, r.next_u32());
            c.bus.write32(rec + 0x28, r.next_u32());
            c.bus.write32(A_ISPTR, ptr as u32);
            let (head, xn, yn) = match sc {
                3 => (x, rec, 0),
                4 => (x, y, rec),
                5 => (x, 0, 0),
                6 => (0, 0, 0),
                7 => (x, y, 0),
                _ => (rec, 0, 0),
            };
            c.bus.write32(info, head);
            c.bus.write32(x + 0x18, xn);
            c.bus.write32(y + 0x18, yn);
            c.g[A0][0] = rec as u64;
        });
    }

    // ----------------------------------------------------------------- __throw_bad_cast / typeid

    // The register-level rest (store the vtable, push the record, `__throw`) runs for real up to
    // the unwinding fake `__throw`, which dumps the registers.
    #[test]
    fn throw_bad_cast_matches() {
        install_eh3_fakes();
        boundary(throw_bad_cast_a, 60, &|c, seed| {
            eh_machine(c, seed, 0x1097, 0x0041_2cd8);
            c.bus.write32(G_THROW, 2);
        });
    }

    #[test]
    fn throw_bad_typeid_matches() {
        install_eh3_fakes();
        boundary(throw_bad_typeid_a, 60, &|c, seed| {
            eh_machine(c, seed, 0x1098, 0x0041_2d58);
            c.bus.write32(G_THROW, 2);
        });
    }

    // ----------------------------------------------------------------- __check_eh_spec

    /// The common fixture: every callee faked (the `__throw`s unwind and dump the registers), the
    /// thrown record at `REC` (type and object words random), the allowed list at `LIST`, and the
    /// n-th matcher call answering bit n of a random mask.
    fn spec_fixture(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = eh_machine(c, seed, salt, entry);
        let (rec, list) = (DB + 0x400, DB + 0x500);
        for g in [G_THROW] {
            c.bus.write32(g, 2);
        }
        for g in [
            G_RTTI, G_UNC, G_CEI, G_SCP, G_BADT, G_PUSH, G_ALLOC, TERM_GATE,
        ] {
            c.bus.write32(g, 1);
        }
        c.bus.write32(RTTI_MASK, r.next_u32());
        c.bus
            .write32(A_SCP, if seed % 2 == 0 { rec } else { DB + 0x440 });
        c.bus.write32(A_ALLOC, DB + 0x900);
        // The `bad_exception` vtable's first slot (read by the method call).
        c.bus.write32(0x0049_98a4, FAKE);
        c.bus.write32(rec + 8, r.next_u32());
        c.bus.write32(rec + 0xc, r.next_u32());
        c.bus.write32(DB + 0x440 + 8, r.next_u32());
        c.bus.write32(DB + 0x440 + 0xc, r.next_u32());
        for i in 0..4 {
            c.bus.write32(list + 4 * i, r.next_u32());
        }
        c.bus.write32(fake_v0(0, FAKE).wrapping_add(8), rec);
        r
    }

    /// A landing entry: the frame is open (`sp` 0x80 below) and `s2` (the record), `s3` (the
    /// count), `s4` and `s5` (the list) hold the function's locals.
    fn spec_landing(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let sp = (crate::difftest::SP as u64).wrapping_sub(0x80);
        c.g[SP][0] = sx(sp as u32);
        c.g[S2][0] = if seed % 4 < 2 {
            (DB + 0x400) as u64
        } else {
            r.next_u32() as u64
        };
        c.g[S3][0] = (seed / 4 % 4) as u64;
        c.g[S4][0] = (DB + 0x440) as u64;
        c.g[S5][0] = (DB + 0x500) as u64;
    }

    // Counts 0..3 (`seed / 4 % 4`), the first, a later, or no entry matching (random mask): the
    // scan's `__uncatch_exception` and `__throw`, or `unexpected()` and its `__throw`.
    #[test]
    fn check_eh_spec_matches() {
        install_eh3_fakes();
        boundary(check_eh_spec_a, SEEDS, &|c, seed| {
            spec_fixture(c, seed, 0x1099, 0x0041_2b20);
            c.g[A0][0] = (seed / 4 % 4) as u64;
            c.g[A1][0] = (DB + 0x500) as u64;
        });
    }

    #[test]
    fn check_eh_spec_resume_b98_matches() {
        install_eh3_fakes();
        boundary(check_eh_spec_a, 40, &|c, seed| {
            c.pc = 0x0041_2b20;
            let mut r = spec_fixture(c, seed, 0x109a, 0x0041_2b98);
            spec_landing(c, seed, &mut r);
        });
    }

    // The catch handler: `s2` equal to the answer of `__start_cp_handler` or not, counts 0..3,
    // a match in the scan, a match in the `bad_exception` loop (building and throwing it), no
    // match at all (`terminate()` and its `__throw`).
    #[test]
    fn check_eh_spec_resume_ba0_matches() {
        install_eh3_fakes();
        boundary(check_eh_spec_a, SEEDS, &|c, seed| {
            c.pc = 0x0041_2b20;
            let mut r = spec_fixture(c, seed, 0x109b, 0x0041_2ba0);
            spec_landing(c, seed, &mut r);
        });
    }

    #[test]
    fn check_eh_spec_resume_ca0_matches() {
        install_eh3_fakes();
        boundary(check_eh_spec_a, 40, &|c, seed| {
            c.pc = 0x0041_2b20;
            let mut r = spec_fixture(c, seed, 0x109c, 0x0041_2ca0);
            spec_landing(c, seed, &mut r);
        });
    }

    #[test]
    fn check_eh_spec_resume_ca8_matches() {
        install_eh3_fakes();
        boundary(check_eh_spec_a, 40, &|c, seed| {
            c.pc = 0x0041_2b20;
            let mut r = spec_fixture(c, seed, 0x109d, 0x0041_2ca8);
            spec_landing(c, seed, &mut r);
        });
    }

    // ----------------------------------------------------------------- __deregister_frame_info

    // Eight registries (`seed % 8`) over objects A, B, C at DB+0x400/0x440/0x480 (`begin` at
    // `DB+0x600`; `+0` nonzero means a sorted array to free):
    //  0 empty: `abort()`           1 head matches, no array     2 head matches, array
    //  3 second matches, array      4 third matches, no array    5 no match: `abort()`
    //  6 head matches, array, last  7 second matches, no array
    // `free` is faked; `abort` runs for real (its syscall is a fake).
    #[test]
    fn deregister_frame_info_matches() {
        install_eh3_fakes();
        boundary(deregister_frame_info_a, 160, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x109e, 0x0041_4780);
            c.bus.write32(FREE_GATE, 1);
            let begin = DB + 0x600;
            let obs = [DB + 0x400, DB + 0x440, DB + 0x480];
            let sc = seed % 8;
            let (matching, array): (Option<usize>, bool) = match sc {
                1 => (Some(0), false),
                2 | 6 => (Some(0), true),
                3 => (Some(1), true),
                4 => (Some(2), false),
                7 => (Some(1), false),
                _ => (None, false),
            };
            for (i, ob) in obs.iter().enumerate() {
                let last = i == if sc == 6 { 0 } else { 2 };
                let has_array = matching == Some(i) && array;
                c.bus.write32(
                    *ob,
                    if has_array {
                        r.next_u32() | 1
                    } else if matching == Some(i) {
                        0
                    } else {
                        r.next_u32()
                    },
                );
                c.bus.write32(
                    *ob + 8,
                    if matching == Some(i) {
                        begin
                    } else {
                        begin ^ 4
                    },
                );
                c.bus.write32(*ob + 0xc, r.next_u32());
                c.bus
                    .write32(*ob + 0x14, if last { 0 } else { obs[(i + 1) % 3] });
            }
            c.bus.write32(OBJECT_LIST, if sc == 0 { 0 } else { obs[0] });
            c.g[A0][0] = begin as u64;
        });
    }

    // ----------------------------------------------------------------- __frame_state_for

    // The registry holds one object whose sorted array has one FDE covering the query pc; the
    // real `find_fde`, `extract_cie_info` and `execute_cfa_insn` run. Variants (`seed % 8`):
    // an FDE that is not found (pc outside), a CIE whose instruction window is empty or holds
    // advance sleds, with and without the 'z' augmentation (a ULEB128 skip), and a query pc
    // before / after the instructions' pc.
    #[test]
    fn frame_state_for_matches() {
        boundary(frame_state_for_a, 96, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x109f, 0x0041_4818);
            crate::difftest::fill(c, &mut r, DB + 0x400, 32);
            crate::difftest::fill(c, &mut r, DB + 0x500, 8);
            crate::difftest::fill(c, &mut r, DB + 0x600, 16);
            crate::difftest::fill(c, &mut r, DB + 0x800, 64);
            c.bus.write32(DB + 0x400, 1);
            c.bus.write32(DB + 0x404, 0x200000);
            c.bus.write32(DB + 0x40c, DB + 0x500);
            c.bus.write32(DB + 0x410, 1);
            c.bus.write32(DB + 0x414, 0);
            c.bus.write32(OBJECT_LIST, DB + 0x400);
            c.bus.write32(DB + 0x500, DB + 0x600);
            // FDE at DB+0x600: `[0]` steers the end of its instructions, `[+4]` the CIE.
            let sc = seed % 8;
            c.bus.write32(DB + 0x600, if sc >= 4 { 0x200 } else { 0 });
            c.bus.write32(
                DB + 0x604,
                if sc >= 4 {
                    0xffff_ff0d
                } else {
                    (DB + 0x600).wrapping_sub(0x100)
                },
            );
            c.bus.write32(DB + 0x608, 0x180000);
            c.bus.write32(DB + 0x60c, 0x100);
            // The FDE's instructions: advance_loc(1) opcodes only (valid, no registers), after
            // the augmentation length byte when there is a 'z' augmentation.
            for i in 0..0x30u32 {
                c.bus.write8(DB + 0x610 + i, 0x41);
            }
            if sc >= 4 {
                // CIE at DB+0x6f7.. with a 'z' augmentation and a sled of advance_loc(1).
                c.bus.write8(DB + 0x700, 0x7a);
                c.bus.write8(DB + 0x701, 0x01);
                c.bus.write8(DB + 0x702, 0x00);
                for i in 0..0x200u32 {
                    c.bus.write8(DB + 0x703 + i, 0x41);
                }
                c.bus.write32(DB + 0x6f7, 0x100);
                c.bus.write8(DB + 0x610, (sc % 2) as u8);
            }
            c.g[A0][0] = match sc % 4 {
                3 => 0x180010,
                2 => 0x7fffff,
                _ => 0x180000,
            };
            c.g[A1][0] = (DB + 0x800) as u64;
        });
    }

    // ----------------------------------------------------------------- __throw / __rethrow

    /// What a landing sees: the registers the stub reads (`a0` handler, `v1` adjustment, `v0`
    /// context), `sp`, `ra`, `pc`, the callee-saved registers and `f20..f31`, dumped to RAM.
    fn land_dump(c: &mut Cpu) {
        let regs = [V0, V1, A0, SP, RA, S0, S1, S2, S3, S4, S5, S6, S7, FP];
        for (i, r) in regs.iter().enumerate() {
            c.bus.write64(DB + 0xe00 + 8 * i as u32, c.g[*r][0]);
        }
        c.bus.write32(DB + 0xe80, c.pc);
        for n in 20..32usize {
            c.bus.write32(DB + 0xe84 + 4 * (n as u32 - 20), c.f[n]);
        }
    }
    fn throw_new(c: &mut Cpu) {
        throw_a(c);
        land_dump(c);
    }
    fn rethrow_new(c: &mut Cpu) {
        rethrow_a(c);
        land_dump(c);
    }

    /// The throw fixture (`seed % 7`): the context's handler word zero (`terminate()` first) for
    /// 0, no frame state (`terminate()`, then the null state) for 1, else the normal path; the
    /// answered state and handler random, the throw frame's saved `s0` rewritten by the fake
    /// `throw_helper`. `bias` is 0x10 for `__rethrow`.
    fn throw_fixture2(c: &mut Cpu, seed: u32, salt: u64, pc: u32, bias: u32) -> Rng {
        let mut r = eh_machine(c, seed, salt, pc);
        let ctx = fake_v0(0, FAKE);
        let sc = seed % 7;
        c.bus
            .write32(ctx + 8, if sc == 0 { 0 } else { r.next_u32() | 1 });
        let state = DB + 0x1000;
        let state2 = DB + 0x1400;
        crate::difftest::fill(c, &mut r, state, 0xc0);
        crate::difftest::fill(c, &mut r, state2, 0xc0);
        c.bus.write32(GATE, GATE_ON);
        c.bus.write32(FSF_RESULT, if sc == 1 { 0 } else { state });
        c.bus.write32(G_THELP, 1);
        c.bus.write32(A_USTATE, state2);
        c.bus.write32(A_HANDLER, r.next_u32() | 1);
        c.bus.write32(A_BIAS, bias);
        c.bus.write32(A_SLOT, r.next_u32());
        c.bus.write32(TERM_GATE, 1);
        r
    }

    #[test]
    fn throw_matches() {
        install_eh3_fakes();
        boundary(throw_new, 56, &|c, seed| {
            fakes::may_not_return();
            throw_fixture2(c, seed, 0x10a0, 0x0041_0f48, 0);
        });
    }

    #[test]
    fn rethrow_matches() {
        install_eh3_fakes();
        boundary(rethrow_new, 56, &|c, seed| {
            fakes::may_not_return();
            let mut r = throw_fixture2(c, seed, 0x10a1, 0x0041_1128, 0x10);
            c.g[A0][0] = r.next_u32() as u64;
        });
    }
}

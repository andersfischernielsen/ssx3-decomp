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

use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

use crate::abi;
use crate::call::{gcall, Unwound};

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
const MALLOC: u32 = 0x0041_88c0;
const FREE: u32 = 0x0041_8910;
const MEMSET: u32 = 0x0041_6210;
const MEMCPY: u32 = 0x0041_605c;
const GET_EH_INFO: u32 = 0x0041_0490;
const TERMINATE: u32 = 0x0041_03b0;
const TERMINATE_CPP: u32 = 0x0041_2800;
const EH_CONTEXT_STATIC: u32 = 0x0041_04e0;
const FRAME_STATE_FOR: u32 = 0x0041_4818;
const UNWINDING_CLEANUP: u32 = 0x0041_0c10;
const OLD_FIND_HANDLER: u32 = 0x0041_0858;
const FIND_HANDLER: u32 = 0x0041_0930;
const GET_REG_ADDR: u32 = 0x0041_0a78;
const COPY_REG: u32 = 0x0041_0b00;
const NEXT_STACK_LEVEL: u32 = 0x0041_0b80;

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
        gcall(c, MEMSET, [EH_CONTEXT, 0, 0x10])?;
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
    let p = gcall(c, MALLOC, [n])?;
    if p == 0 {
        return gcall(c, TERMINATE_CPP, NO_ARGS);
    }
    Ok(p)
}

/// `void __eh_free(void *p)` (0x412908): `free`.
pub fn eh_free(c: &mut Cpu, p: u32) -> R<u32> {
    gcall(c, FREE, [p])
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
        gcall(c, ABORT, [1])
    }
}

/// `void copy_reg(uint32 reg, frame_state *src, frame_state *dst)` (0x410b00): copy register
/// `reg`'s saved value from `src` to `dst` (16 bytes for the general registers, 4 for 31..=63,
/// 8 above). Returns `memcpy`'s result.
pub fn copy_reg(c: &mut Cpu, reg: u32, src: u32, dst: u32) -> R<u32> {
    let from = gcall(c, GET_REG_ADDR, [reg, src])?;
    let to = gcall(c, GET_REG_ADDR, [reg, dst])?;
    let size = if (reg as i32) < 31 {
        0x10u32
    } else if (reg as i32) > 63 {
        8
    } else {
        4
    };
    gcall(c, MEMCPY, [to, from, size])
}

/// `frame_state *next_stack_level(void *pc, frame_state *udata, frame_state *sub)` (0x410b80):
/// resolve the frame state of `pc` into `sub` (`__frame_state_for`) and advance its CFA by the
/// saved value of its CFA register in `udata` (the register's save slot when `udata` saved it,
/// else the first word of `udata`), then by the word at `+8`. Returns the frame state, or 0 at
/// the end of the chain.
pub fn next_stack_level(c: &mut Cpu, pc: u32, udata: u32, sub: u32) -> R<u32> {
    let state = gcall(c, FRAME_STATE_FOR, [pc, sub])?;
    if state == 0 {
        return Ok(0);
    }
    let cfa_reg = c.lhu(state.wrapping_add(FS_CFA_REG)) as u32;
    let saved = c.lb(udata.wrapping_add(cfa_reg).wrapping_add(FS_SAVED)) as u8;
    let cfa = if saved != 0 {
        let at = gcall(c, GET_REG_ADDR, [cfa_reg, udata])?;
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
/// The frame states of the walk live in guest memory (the callees fill them): two in this
/// function's frame, as before, and the one the caller passed in `*udata_p`.
pub fn throw_helper(c: &mut Cpu, eh: u32, pc: u32, my_udata: u32, udata_p: u32) -> R<u32> {
    let old_sp = c.g[SP][0];
    let frame = (old_sp as u32).wrapping_sub(THROW_FRAME);
    c.g[SP][0] = sx(frame);
    let r = throw_scan(c, frame, eh, pc, my_udata, udata_p);
    c.g[SP][0] = old_sp;
    r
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
        udata = gcall(c, NEXT_STACK_LEVEL, [pc, prev, sub])?;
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
            gcall(c, OLD_FIND_HANDLER, [pc, eh_ptr])?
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
        let at = gcall(c, GET_REG_ADDR, [col, udata, prev])?;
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
            udata = gcall(c, NEXT_STACK_LEVEL, [pc, prev, sub])?;
            sub = prev;
            let mut col = c.lhu(udata.wrapping_add(FS_RETADDR_COL)) as u32;
            for i in 0..DWARF_REGS {
                if i != col && c.lb(udata.wrapping_add(FS_SAVED).wrapping_add(i)) as u8 != 0 {
                    gcall(c, COPY_REG, [i, udata, my_udata])?;
                    col = c.lhu(udata.wrapping_add(FS_RETADDR_COL)) as u32;
                }
            }
            let at = gcall(c, GET_REG_ADDR, [col, udata, prev])?;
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
    let v = decode_uleb128(c, abi::arg(c, 0), abi::arg(c, 1));
    abi::set_ret(c, v);
    abi::ret(c);
}
fn set_unexpected_a(c: &mut Cpu) {
    let v = set_unexpected(c, abi::arg(c, 0));
    abi::set_ret(c, v);
    abi::ret(c);
}

/// `unexpected()` and `__cp_exception_info` share one body, and the old body ended the way the
/// compiled one does: a second frame opened and never closed (`sp` 0x10 lower) and a return to
/// the entry of the second function (0x412860, the `ra` the handler call left).
fn cp_exception_info_a(c: &mut Cpu) {
    let sp = c.g[SP][0] as u32;
    if let Ok(v) = cp_exception_info(c) {
        abi::set_ret(c, v);
        c.g[SP][0] = sx(sp.wrapping_sub(0x10));
        c.g[RA][0] = sx(CP_EXCEPTION_INFO_NEXT);
        c.pc = CP_EXCEPTION_INFO_NEXT;
    }
}

fn terminate_cpp_a(c: &mut Cpu) {
    adapt_void(c, terminate_cpp);
}

/// The replacements of this unit: (address, register adapter, name).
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        boundary, boundary_mapped, fall_back, hook, machine, mix, Map, FAKE,
    };
    use crate::difftest::{Rng, DATA};
    use std::sync::atomic::AtomicUsize;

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
        ($old:ident, $typed:ident, $gen:path, $adapter:path) => {
            fn $old(c: &mut Cpu) {
                $gen(c);
                c.bus.write32(RESULT, c.g[V0][0] as u32);
            }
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

    // ----------------------------------------------------------------- termination

    // `abort` (real, generated) then the `__terminate` slot call.
    #[test]
    fn default_terminate_matches() {
        boundary(
            ssx3_ee::s15::f_004103a0__generated,
            default_terminate_a,
            40,
            &|c, seed| {
                eh_machine(c, seed, 0x1041, 0x0041_03a0);
            },
        );
    }

    #[test]
    fn terminate_matches() {
        boundary(
            ssx3_ee::s15::f_004103b0__generated,
            terminate_a,
            SEEDS,
            &|c, seed| {
                eh_machine(c, seed, 0x1042, 0x0041_03b0);
            },
        );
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
    stored!(
        su_old,
        su_new,
        ssx3_ee::s15::f_00412838__generated,
        set_unexpected_a
    );
    #[test]
    fn set_unexpected_matches() {
        boundary_mapped(
            su_old,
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

    stored!(
        gec_old,
        gec_new,
        ssx3_ee::s15::f_00410468__generated,
        get_eh_context_a
    );
    #[test]
    fn get_eh_context_matches() {
        boundary(gec_old, gec_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x1045, 0x0041_0468);
        });
    }

    stored!(
        gei_old,
        gei_new,
        ssx3_ee::s15::f_00410490__generated,
        get_eh_info_a
    );
    #[test]
    fn get_eh_info_matches() {
        boundary(gei_old, gei_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x1046, 0x0041_0490);
        });
    }

    // The unexpected-handler call (fake call 0), then `__get_eh_info` (fake call 1): its answer
    // plus 8 holds the record pointer.
    stored!(
        cei_old,
        cei_new,
        ssx3_ee::s15::f_00412848__generated,
        cp_exception_info_a
    );
    #[test]
    fn cp_exception_info_matches() {
        boundary(cei_old, cei_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1047, 0x0041_2848);
            c.bus
                .write32(fake_v0(1, FAKE).wrapping_add(8), r.next_u32());
        });
    }

    stored!(
        ceh_old,
        ceh_new,
        ssx3_ee::s15::f_00412888__generated,
        cp_eh_info_a
    );
    #[test]
    fn cp_eh_info_matches() {
        boundary(ceh_old, ceh_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1048, 0x0041_2888);
            c.bus
                .write32(fake_v0(0, FAKE).wrapping_add(8), r.next_u32());
        });
    }

    // The record at `DB+0x300` with a random 64-bit counter and a pre-filled caught word.
    stored!(
        scp_old,
        scp_new,
        ssx3_ee::s15::f_004128a8__generated,
        start_cp_handler_a
    );
    #[test]
    fn start_cp_handler_matches() {
        boundary(scp_old, scp_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1049, 0x0041_28a8);
            c.bus.write32(fake_v0(0, FAKE).wrapping_add(8), DB + 0x300);
            c.bus.write32(DB + 0x314, r.next_u32());
            c.bus.write32(DB + 0x320, r.next_u32());
            c.bus.write32(DB + 0x324, r.next_u32());
        });
    }

    // Seed % 3: no record, a caught record, an uncaught one.
    stored!(
        unc_old,
        unc_new,
        ssx3_ee::s15::f_00412dd8__generated,
        uncaught_exception_a
    );
    #[test]
    fn uncaught_exception_matches() {
        boundary(unc_old, unc_new, SEEDS, &|c, seed| {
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
    stored!(
        eha_old,
        eha_new,
        ssx3_ee::s15::f_004128e0__generated,
        eh_alloc_a
    );
    #[test]
    fn eh_alloc_matches() {
        boundary(eha_old, eha_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x104b, 0x0041_28e0);
            c.g[A0][0] = ((seed % 4) * 8 + 8) as u64;
        });
    }

    // `free(NULL)`: the one path of the wrapper.
    stored!(
        ehf_old,
        ehf_new,
        ssx3_ee::s15::f_00412908__generated,
        eh_free_a
    );
    #[test]
    fn eh_free_matches() {
        boundary(ehf_old, ehf_new, SEEDS, &|c, seed| {
            eh_machine(c, seed, 0x104c, 0x0041_2908);
            c.g[A0][0] = 0;
        });
    }

    // Initialised and uninitialised context: the first-use zeroing and link, and the plain
    // return.
    stored!(
        ecs_old,
        ecs_new,
        ssx3_ee::s15::f_004104e0__generated,
        eh_context_static_a
    );
    #[test]
    fn eh_context_static_matches() {
        boundary(ecs_old, ecs_new, SEEDS, &|c, seed| {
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

    stored!(
        eci_old,
        eci_new,
        ssx3_ee::s15::f_004104b8__generated,
        eh_context_initialize_a
    );
    #[test]
    fn eh_context_initialize_matches() {
        boundary(eci_old, eci_new, SEEDS, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x104e, 0x0041_04b8);
            c.bus.write32(
                EH_CONTEXT_READY,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
        });
    }

    // ----------------------------------------------------------------- leaf: ULEB128

    // One-, two-, three- and five-byte values and a six-byte run (groups past bit 31 wrap).
    stored!(
        dul_old,
        dul_new,
        ssx3_ee::s15::f_00413b38__generated,
        decode_uleb128_a
    );
    #[test]
    fn decode_uleb128_matches() {
        boundary_mapped(
            dul_old,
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
    stored!(
        feh_old,
        feh_new,
        ssx3_ee::s15::f_00410930__generated,
        find_exception_handler_a
    );
    #[test]
    fn find_exception_handler_matches() {
        boundary_mapped(
            feh_old,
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
    stored!(
        gra_old,
        gra_new,
        ssx3_ee::s15::f_00410a78__generated,
        get_reg_addr_a
    );
    #[test]
    fn get_reg_addr_matches() {
        boundary_mapped(
            gra_old,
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
        boundary(gra_old, gra_new, 40, &|c, seed| {
            let mut r = eh_machine(c, seed, 0x1052, 0x0041_0a78);
            reg_area(c, &mut r, DB + 0x400, DB + 0x1000, Some(seed % 8));
            c.g[A0][0] = (seed % 8) as u64;
            c.g[A1][0] = (DB + 0x400) as u64;
        });
    }

    // Registers over the three size classes (16 bytes below 31, 4 for 31..=63, 8 above) between
    // two save areas whose targets are pre-filled so a wrong size or address shows.
    stored!(
        cr_old,
        cr_new,
        ssx3_ee::s15::f_00410b00__generated,
        copy_reg_a
    );
    #[test]
    fn copy_reg_matches() {
        boundary(cr_old, cr_new, SEEDS, &|c, seed| {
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

    static FSF_PREV: AtomicUsize = AtomicUsize::new(0);

    fn fake_frame_state_for(c: &mut Cpu) {
        if c.bus.read32(GATE) != GATE_ON {
            return fall_back(c, &FSF_PREV, ssx3_ee::s15::f_00414818__generated);
        }
        c.g[V0][0] = sx(c.bus.read32(FSF_RESULT));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_frame_state_for() {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00414818),
            fake_frame_state_for,
            &FSF_PREV,
        );
    }

    // The fake resolves to a frame state at `DB+0x1000` (seed % 3 == 0: none, the chain ends).
    // Its cfa register is 0..2: the area `a1` has that register saved (the register search
    // arm), or its tag cleared on every other nine seeds (the word-shuffle arm).
    stored!(
        nsl_old,
        nsl_new,
        ssx3_ee::s15::f_00410b80__generated,
        next_stack_level_a
    );
    #[test]
    fn next_stack_level_matches() {
        install_frame_state_for();
        boundary_mapped(
            nsl_old,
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

    static NSL_PREV: AtomicUsize = AtomicUsize::new(0);

    fn fake_next_stack_level(c: &mut Cpu) {
        if c.bus.read32(GATE) != GATE_ON {
            return fall_back(c, &NSL_PREV, ssx3_ee::s15::f_00410b80__generated);
        }
        let n = c.bus.read32(SEQ_N);
        c.bus.write32(SEQ_N, n + 1);
        c.g[V0][0] = sx(c.bus.read32(SEQ + 4 * n));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_next_stack_level() {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00410B80),
            fake_next_stack_level,
            &NSL_PREV,
        );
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
    stored!(
        th_old,
        th_new,
        ssx3_ee::s15::f_00410c18__generated,
        throw_helper_a
    );
    #[test]
    fn throw_helper_matches() {
        install_next_stack_level();
        boundary_mapped(
            th_old,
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
}

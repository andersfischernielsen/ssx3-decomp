//! `src/input/inputparse.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-input-inputparse-1`): the input script parser's lookups, the expression VM, the
//! preprocessor's character plumbing and the pad queue.
//!
//! The VM runs natively on a Rust `cInputExec` ([`crate::vmdata::InputExec`]) over a statement's
//! words ([`vm_run`]); the compiled code is typed ([`crate::vmdata::OpCodes`]: the emitters write
//! it through `op_word`/`set_op_word`/`set_op_half`). The parser is typed too (`InputParser`,
//! `ParseNodes`, `Identifiers`, adopted by `InputMap_CreateParser`): the lookups, the lexer, the
//! statement parser, every expression level and the emitters use its helpers (the emitters' result
//! slots stay guest stack words the by-address node emitter writes through), and the old
//! `strcasecmp`/`strncasecmp`/`strcpy` on its text are native. The rest stays in guest RAM: the map file's text the lexer reads, the
//! preprocessor (`InputPreproc`: output length, capacity and buffer at
//! `+0/+4/+8`, the current character at `+0xc`), its input cursor (start, length and read
//! pointer at `+0/+4/+8`, the line number at `+0xc`) and the pad queue (the ring words at
//! `+0x2ee0/+0x2ee4`, the pad count at `+0x2ee8`, the pad pointers from `+0x2eec`), all through
//! named offsets.
//!
//! Calls into code that is still register-level (and between the functions of this file, whose
//! old bodies are the callers' authority) are `gcall`s by address, so the call logs match the old
//! bodies'. Float arguments and results go through `f12` and `f0` as the game's ABI does.
//!
//! Floats: the VM does its arithmetic through [`FpuF32`] in the old operation order (the
//! results reach guest memory). `f12` carries the maths callees' argument; the FPU scratch
//! registers and the FCC bit the old body left behind are not reproduced.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the loop back edges, stack
//! frames (except the scratch buffers that register-level callees fill), the callee-saved
//! register spills, and the register garbage the old bodies left behind.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::vmdata::{
    IDENTIFIER_BYTES, IDENTIFIER_COUNT, InputExec, cstr, eq_ignore_case_c, eq_ignore_case_n,
    guest_cstr, identifier_addr, node, op_word, read_identifiers, read_parser, set_op_half,
    set_op_word, statement_words, with_identifiers, with_node, with_parser,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{FwdDiffCache, read_fwd_diff_cache};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ---------------------------------------------------

/// `strcasecmp` (the lookups compare natively now; the tests drop the old bodies' calls).
#[cfg(test)]
const STRCASECMP: u32 = 0x0041_aa88;
/// `InputParser_Error(parser, fmt, ...)`.
const PARSER_ERROR: u32 = 0x0032_1500;
/// `InputParser_EmitNode`: compiles an identifier's operand, returns the number of words.
const EMIT_NODE: u32 = 0x0032_4678;
/// `InputVM_ReadOperand`, `InputVM_GetRegPtr`, `InputVM_ReadBuiltin`, `InputVM_ReadPadChannel`
/// (the old VM bodies called them; the native VM does not: the tests drop them).
#[cfg(test)]
const VM_READ_OPERAND: u32 = 0x0032_5260;
#[cfg(test)]
const VM_GET_REG_PTR: u32 = 0x0032_52e8;
#[cfg(test)]
const VM_READ_BUILTIN: u32 = 0x0032_5430;
#[cfg(test)]
const VM_READ_PAD_CHANNEL: u32 = 0x0032_52f8;
/// `Math_Atan`, `Math_Sin`, `Math_Cos`, `logf` and `expf` (float in `f12`, result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
const MATH_SIN: u32 = 0x0031_bf60;
const MATH_COS: u32 = 0x0031_c040;
const LOGF: u32 = 0x0040_da10;
const EXPF: u32 = 0x0040_d758;
const SPRINTF: u32 = 0x0041_7828;

// --- Guest data. ----------------------------------------------------------------------------------

// The parser (`InputParser`, typed: `crate::vmdata`). The fixtures' raw offsets of its
// identifiers: the count at `+0x80e4` (`0x8000 + 0xe4`), the 0x44-byte entries from `+0x80e8`, the
// name first and the expression at `+0x40`.
#[cfg(test)]
const PARSER_BLOCK: u32 = 0x8000;
#[cfg(test)]
const PARSER_COUNT: u32 = 0xe4;
#[cfg(test)]
const PARSER_ENTRIES: u32 = 0x80e8;
#[cfg(test)]
const ENTRY_SIZE: u32 = 0x44;
#[cfg(test)]
const ENTRY_VALUE: u32 = 0x40;
/// The built-in operand block (`InputParser_BuiltinOperand`).
const BUILTIN_BLOCK: u32 = 0x40;
/// The modifier names `LookupModifier` compares against (read-only strings).
const MODIFIER_NAMES: [u32; 5] = [
    0x004a_3ef8,
    0x004a_3f00,
    0x004a_3f08,
    0x0048_ddd8,
    0x004a_3f10,
];
/// The error strings `CompileIdentifier` raises.
const ERR_UNKNOWN_IDENTIFIER: u32 = 0x0048_e208;
const ERR_OUT_OF_SPACE: u32 = 0x0048_e228;
/// The terminator word the compiled identifier ends with.
const END_MARK: u32 = 0x20;

// The VM (`cInputExec`, `crate::vmdata::InputExec`).
/// Operand ids: variables `< 0x40`, builtins `0x40..0x60`, pad channels `0x60..0x3fc`.
const OPERAND_VARS: u32 = 0x40;
const OPERAND_BUILTINS: u32 = 0x20;
const OPERAND_PAD_BASE: u32 = 0x60;
const OPERAND_PAD_SPAN: u32 = 0x39c;
/// The opcode that ends a run.
const OP_STOP: u32 = 0x20;
/// `gp`-relative literals of the expression opcodes: the atan2 half-plane corrections (0x13) and
/// the angle wrap (0x1d).
const LIT_HALF_PI_NEG: i32 = -0x2e24;
const LIT_HALF_PI: i32 = -0x2e20;
const LIT_PI: i32 = -0x2e1c;
const LIT_PI_SUB: i32 = -0x2e18;
const LIT_INV_TWO_PI: i32 = -0x2e14;
const LIT_TWO_PI: i32 = -0x2e10;

// The preprocessor (`InputPreproc`) and its cursor.
const PP_LEN: u32 = 0x0;
const PP_CAP: u32 = 0x4;
const PP_BUF: u32 = 0x8;
/// The current character (`-1` at the end of the input).
const PP_CHAR: u32 = 0xc;
const CUR_START: u32 = 0x0;
const CUR_LEN: u32 = 0x4;
const CUR_PTR: u32 = 0x8;
const CUR_LINE: u32 = 0xc;
/// The output buffer grows by at least this much (`InputPreproc_Write`).
const PP_GROW: u32 = 0x400;
/// The allocation tag of the output buffer.
const PP_TAG: u32 = 0x0048_e3b8;
/// The `# <line> "<text>"` format of the line markers.
const LINE_MARKER_FMT: u32 = 0x0048_e3c8;
/// The message `SkipLineComment` hands the stub at the end of the input.
const EOF_MESSAGE: u32 = 0x0048_e3d8;
const NEWLINE: u32 = 0xa;

// The pad queue (`PadQueue`).
const PQ_COUNT: u32 = 0x2ee0;
const PQ_CURSOR: u32 = 0x2ee4;
const PQ_PADS_LEN: u32 = 0x2ee8;
const PQ_PADS: u32 = 0x2eec;
/// The ring size, and the number of pads the queue creates.
const PQ_RING: i32 = 0x1e;
const PQ_PAD_COUNT: u32 = 4;
/// Vtable slots (`{ i16 delta; i16; u32 fn }`): the pad's destructor, the device's actuator
/// count and the actuator setter.
const VT_DTOR_DELTA: u32 = 0x8;
const VT_DTOR_FN: u32 = 0xc;
const VT_COUNT_DELTA: u32 = 0x18;
const VT_COUNT_FN: u32 = 0x1c;
const VT_SET_DELTA: u32 = 0x20;
const VT_SET_FN: u32 = 0x24;
/// The flag word of the pad destructor (`3`: destroy and delete).
const DTOR_DELETE: u32 = 3;

// --- Helpers. -----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A signed halfword at `a` (a vtable's `this` adjustment).
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// The float at `gp + off`.
fn gp_float(c: &mut Cpu, off: i32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(rd32(c, gp.wrapping_add(off as u32)))
}

/// Call `target` with the float `f12` (the game's ABI) and take `f0`.
fn fcall(c: &mut Cpu, target: u32, f12: FpuF32) -> R<FpuF32> {
    c.f[12] = f12.0;
    gcall(c, target, NO_ARGS)?;
    Ok(FpuF32(c.f[0]))
}

// --- Parser lookups. ----------------------------------------------------------------------------

/// The most of a name the lookups read: only a guard against a missing NUL (the token text of a
/// too-long token runs on past `TokenText`, and the old string calls followed it).
const TEXT_MAX: u32 = 0x1_0000;

/// The C string at `addr` (up to its NUL, at most `max` bytes, without the NUL), read through
/// windows on the typed parts that hold it: the parser's token text, an identifier's name.
/// Rodata and other untyped bytes read as they are.
fn text_at(c: &mut Cpu, addr: u32, max: u32) -> Vec<u8> {
    const CHUNK: u32 = 0x40;
    let mut out: Vec<u8> = Vec::new();
    while (out.len() as u32) < max {
        let at = addr.wrapping_add(out.len() as u32);
        let n = CHUNK.min(max - out.len() as u32);
        let chunk = c.peek_span(at, n, |c| c.bus.read_bytes(at, n as usize));
        if let Some(z) = chunk.iter().position(|&b| b == 0) {
            out.extend_from_slice(&chunk[..z]);
            return out;
        }
        out.extend(chunk);
    }
    out
}

/// The index of `entry` among the 0x200 identifiers of the parser at `p` (`None` for an address
/// that is none of them: the old raw access, kept as a view).
fn identifier_index(p: u32, entry: u32) -> Option<usize> {
    let off = entry.wrapping_sub(identifier_addr(p, 0));
    (off.is_multiple_of(IDENTIFIER_BYTES) && off / IDENTIFIER_BYTES < IDENTIFIER_COUNT)
        .then_some((off / IDENTIFIER_BYTES) as usize)
}

/// The expression of the identifier at `entry` (an entry of the parser at `p`): `tIdentifier::
/// Expression`, the typed entry's, else the guest word at `entry + 0x40`.
fn identifier_expression(c: &mut Cpu, p: u32, entry: u32) -> u32 {
    match identifier_index(p, entry) {
        Some(i) => read_identifiers(c, p, |ids| ids.entries[i].expression),
        None => {
            let at = entry.wrapping_add(IDENTIFIER_EXPRESSION);
            c.peek_span(at, 4, |c| rd32(c, at))
        }
    }
}

/// Set the expression of the identifier at `entry`, as [`identifier_expression`] finds it.
fn set_identifier_expression(c: &mut Cpu, p: u32, entry: u32, expr: u32) {
    match identifier_index(p, entry) {
        Some(i) => with_identifiers(c, p, |ids| ids.entries[i].expression = expr),
        None => {
            let at = entry.wrapping_add(IDENTIFIER_EXPRESSION);
            c.lend_span(at, 4, |c| wr32(c, at, expr));
        }
    }
}

/// `tIdentifier::Expression`'s offset in an entry (for an entry outside the typed array).
const IDENTIFIER_EXPRESSION: u32 = 0x40;

/// `int InputParser_LookupModifier(void* parser, const char* name)` (0x3217d0): the index of the
/// modifier name (the first four names give 0..3), 4 for the fifth, 6 for none. Only `name`
/// (`a1`) is read. The old `strcasecmp` calls are native (newlib's equality: ASCII letters in
/// either case); the names are read from the executable.
pub fn lookup_modifier(c: &mut Cpu, name: u32) -> R<u32> {
    let text = text_at(c, name, TEXT_MAX);
    for (i, lit) in MODIFIER_NAMES.iter().enumerate() {
        let lit = guest_cstr(c, *lit, TEXT_MAX);
        if eq_ignore_case_c(&text, &lit) {
            return Ok(if i < 4 { i as u32 } else { 4 });
        }
    }
    Ok(6)
}

/// `InputEntry* InputParser_FindIdentifier(InputParser* self, char* name)` (0x321a40): the first
/// of the parser's `NumIdentifiers` identifiers whose name matches `name` (case-insensitively,
/// newlib's `strcasecmp == 0`, now native), else null. Nothing changes the count during the
/// search, so it is read once. An index past the 0x200 typed entries (a count the game never
/// reaches) reads the guest bytes there, as the old raw loop did.
pub fn find_identifier(c: &mut Cpu, parser: u32, name: u32) -> R<u32> {
    let text = text_at(c, name, TEXT_MAX);
    let (count, hit) = read_identifiers(c, parser, |ids| {
        let n = (ids.count as i32).clamp(0, IDENTIFIER_COUNT as i32) as usize;
        let hit = ids.entries[..n]
            .iter()
            .position(|e| eq_ignore_case_c(&text, &e.name));
        (ids.count as i32, hit)
    });
    if let Some(i) = hit {
        return Ok(identifier_addr(parser, i as u32));
    }
    let mut i = IDENTIFIER_COUNT as i32;
    while i < count {
        let entry = identifier_addr(parser, i as u32);
        if eq_ignore_case_c(&text, &text_at(c, entry, TEXT_MAX)) {
            return Ok(entry);
        }
        i += 1;
    }
    Ok(0)
}

/// `char* InputParser_BuiltinOperand(InputParser* p, int index)` (0x321ad0): `index + 0x40`
/// (the first argument is not used).
pub fn builtin_operand(index: u32) -> u32 {
    index.wrapping_add(BUILTIN_BLOCK)
}

/// `int InputParser_PadChannelOperand(int player, int channel, int base)` (0x321ad8): the operand
/// id `base + channel * 6 + 0x60` (the player is not used).
pub fn pad_channel_operand(channel: u32, base: u32) -> u32 {
    channel
        .wrapping_mul(6)
        .wrapping_add(base)
        .wrapping_add(OPERAND_PAD_BASE)
}

/// `int InputParser_CompileIdentifier(InputParser* self, char* name, int* out, int room,
/// int ctx)` (0x3245a8): look the identifier up, let the node emitter write its words at `out`
/// (it returns how many), and end them with the terminator word. Raises a parser error and
/// returns -1 when the name is unknown or the words fill the room; else the word count + 1.
///
/// The identifier's expression is read typed (`identifier_expression`); the emitter's
/// destination slot stays a stack word (`EMIT_NODE` writes through it), and `t0..t3` are its
/// real argument lanes.
pub fn compile_identifier(
    c: &mut Cpu,
    parser: u32,
    name: u32,
    out: u32,
    room: u32,
    ctx: u32,
) -> R<u32> {
    let entry = call_find_identifier(c, parser, name)?;
    if entry == 0 {
        gcall(c, PARSER_ERROR, [parser, ERR_UNKNOWN_IDENTIFIER, name])?;
        return Ok(u32::MAX);
    }
    let value = identifier_expression(c, parser, entry);
    let words = lend(c, 0x10, |c, local| {
        wr32(c, local, 0);
        c.g[T0][0] = sx(room);
        c.g[T1][0] = sx(ctx);
        c.g[T2][0] = 0;
        c.g[T3][0] = 0;
        gcall(c, EMIT_NODE, [parser, value, local, out])
    })?;
    let room = room.wrapping_sub(words) as i32;
    let out = out.wrapping_add(words << 2);
    if room <= 0 {
        gcall(c, PARSER_ERROR, [parser, ERR_OUT_OF_SPACE])?;
        return Ok(u32::MAX);
    }
    set_op_word(c, out, END_MARK);
    Ok(words.wrapping_add(1))
}

// --- The expression VM. -----------------------------------------------------------------------------
//
// The VM runs natively on a Rust [`InputExec`] (`cInputExec`, never in guest RAM) over the words of
// one statement ([`vm_run`]): operands read `temp`/`config` and the pad directly, the maths stay
// calls by address. The six old VM addresses keep thin adapters over the old 0x188-byte layout
// ([`InputExec::load`], the core, [`InputExec::store`] where the core changes the state).

/// The old `cInputExec` layout's `Temp` (`+0x8`) and `Config` (`+0x108`) offsets: the address
/// `InputVM_GetRegPtr` answers, and the guest word `InputVM_ReadBuiltin` reads past `Config[31]`.
const VM_REGS: u32 = 0x8;
const VM_BUILTINS: u32 = 0x108;

/// `InputVM* InputVM_Init(InputVM* vm)` (0x325250): clear `DefaultButtonModifier`, return the
/// object.
pub fn vm_init(c: &mut Cpu, vm: u32) -> u32 {
    let mut exec = InputExec::load(c, vm);
    exec.default_modifier = 0;
    exec.store(c, vm);
    vm
}

/// `float* InputVM_GetRegPtr(InputVM* vm, int index)` (0x3252e8): the address of `Temp[index]`
/// in the old layout, `vm + index * 4 + 8`.
pub fn vm_get_reg_ptr(vm: u32, index: u32) -> u32 {
    vm.wrapping_add(index << 2).wrapping_add(VM_REGS)
}

/// `Config[index]`, 0.0 for index 0 (`index < 0x20`).
fn builtin(exec: &InputExec, index: u32) -> FpuF32 {
    if index == 0 {
        return FpuF32::ZERO;
    }
    FpuF32(exec.config[index as usize])
}

/// `float InputVM_ReadBuiltin(InputVM* vm, int index)` (0x325430): 0.0 for index 0, else
/// `Config[index]`. An index past `Config[31]` (no operand id reaches one) reads the guest word
/// there, as the old body did.
pub fn vm_read_builtin(c: &mut Cpu, vm: u32, index: u32) -> FpuF32 {
    if index < OPERAND_BUILTINS {
        return builtin(&InputExec::load(c, vm), index);
    }
    FpuF32(rd32(
        c,
        vm.wrapping_add(index << 2).wrapping_add(VM_BUILTINS),
    ))
}

/// Operand `id`: a variable (`id < 0x40`), a builtin (`0x40..0x60`), pad channel `(id - 0x60) / 6`
/// reading `(id - 0x60) % 6` (`0x60..0x3fc`), else 0.0.
fn operand(c: &mut Cpu, exec: &InputExec, id: u32) -> R<FpuF32> {
    if id < OPERAND_VARS {
        return Ok(FpuF32(exec.temp[id as usize]));
    }
    let index = id.wrapping_sub(OPERAND_VARS);
    if index < OPERAND_BUILTINS {
        return Ok(builtin(exec, index));
    }
    let pad = id.wrapping_sub(OPERAND_PAD_BASE);
    if pad < OPERAND_PAD_SPAN {
        return pad_channel(c, exec, (pad / 6) as i32, pad % 6);
    }
    Ok(FpuF32::ZERO)
}

/// `float InputVM_ReadOperand(InputVM* vm, int id)` (0x325260): operand `id` of the VM at `vm`.
pub fn vm_read_operand(c: &mut Cpu, vm: u32, id: u32) -> R<FpuF32> {
    let exec = InputExec::load(c, vm);
    operand(c, &exec, id)
}

/// `float InputVM_Execute(InputVM* vm, void* arg, const u32* code)` (0x325450): set `Pad` to
/// `arg`, run the statement at `code` ([`vm_run`]) and return operand 0.
pub fn vm_execute(c: &mut Cpu, vm: u32, arg: u32, code: u32) -> R<FpuF32> {
    let mut exec = InputExec::load(c, vm);
    exec.pad = arg;
    let words = statement_words(c, code);
    let r = vm_run(c, &mut exec, &words);
    exec.store(c, vm);
    r
}

/// The VM (`cInputExec::execute`): run the statement `code` (its words through the END op 0x20,
/// [`statement_words`]) on `exec` and return operand 0. An instruction word holds the opcode (bits
/// 0..5), the destination register (6..11) and two operand ids (12..21 and 22..31); ops 2 and 3
/// read the first operand id from bits 6..15 and a skip count from bits 16..31, op 0 is followed
/// by a float word, an opcode above 0x20 does nothing. The words end the run like an END: the
/// compiler always ends a statement with one (the old body read the guest words after it).
pub fn vm_run(c: &mut Cpu, exec: &mut InputExec, code: &[u32]) -> R<FpuF32> {
    let mut idx = 0usize;
    while let Some(&w) = code.get(idx) {
        idx += 1;
        let op = w & 0x3f;
        if op == OP_STOP {
            break;
        }
        if op < OP_STOP {
            run_op(c, exec, code, &mut idx, op, w)?;
        }
    }
    operand(c, exec, 0)
}

/// The destination register of an instruction word.
fn dest_reg(w: u32) -> usize {
    ((w >> 6) & 0x3f) as usize
}

/// The two operand ids of an instruction word.
fn operands(c: &mut Cpu, exec: &InputExec, w: u32) -> R<(FpuF32, FpuF32)> {
    let a = operand(c, exec, (w >> 12) & 0x3ff)?;
    let b = operand(c, exec, w >> 22)?;
    Ok((a, b))
}

/// `dst = (op1 OP op2) ? 1.0 : 0.0` where `one_if` says which result of `cond` stores 1.0 (0x0b
/// tests equality and stores 1.0 when it fails).
fn compare(
    c: &mut Cpu,
    exec: &mut InputExec,
    w: u32,
    one_if: bool,
    cond: fn(FpuF32, FpuF32) -> bool,
) -> R<()> {
    let (a, b) = operands(c, exec, w)?;
    let v = if cond(a, b) == one_if {
        FpuF32::ONE
    } else {
        FpuF32::ZERO
    };
    exec.temp[dest_reg(w)] = v.0;
    Ok(())
}

/// `dst = op1 OP op2`.
fn binary(c: &mut Cpu, exec: &mut InputExec, w: u32, op: fn(FpuF32, FpuF32) -> FpuF32) -> R<()> {
    let (a, b) = operands(c, exec, w)?;
    exec.temp[dest_reg(w)] = op(a, b).0;
    Ok(())
}

/// `dst = f(a)` through one of the maths callees (`f12` carries the argument).
fn unary(c: &mut Cpu, exec: &mut InputExec, w: u32, target: u32) -> R<()> {
    let a = operand(c, exec, (w >> 12) & 0x3ff)?;
    exec.temp[dest_reg(w)] = fcall(c, target, a)?.0;
    Ok(())
}

/// `dst = max/min` (the old body read the winner once more: operand reads have no effect).
fn pick(c: &mut Cpu, exec: &mut InputExec, w: u32, a_wins: fn(FpuF32, FpuF32) -> bool) -> R<()> {
    let (a, b) = operands(c, exec, w)?;
    exec.temp[dest_reg(w)] = if a_wins(a, b) { a.0 } else { b.0 };
    Ok(())
}

/// The truncation of `a` as a float (`cvt.s.w` of `cvt.w.s`).
fn trunc(a: FpuF32) -> FpuF32 {
    FpuF32::from_i32(a.to_i32())
}

/// One opcode; `w` is the instruction word, `idx` the index of the word after it.
fn run_op(
    c: &mut Cpu,
    exec: &mut InputExec,
    code: &[u32],
    idx: &mut usize,
    op: u32,
    w: u32,
) -> R<()> {
    let d = dest_reg(w);
    let a_idx = (w >> 12) & 0x3ff;
    match op {
        // `dst = the float word following the instruction` (0 past the statement's words).
        0 => {
            exec.temp[d] = code.get(*idx).copied().unwrap_or(0);
            *idx += 1;
        }
        // `dst = operand(a)`.
        1 => exec.temp[d] = operand(c, exec, a_idx)?.0,
        // Skip `(word >> 16)` words when operand `(word >> 6) & 0x3ff` is zero.
        2 => {
            if operand(c, exec, (w >> 6) & 0x3ff)?.eq_s(FpuF32::ZERO) {
                *idx += (w >> 16) as usize;
            }
        }
        // Skip forward unconditionally.
        3 => *idx += (w >> 16) as usize,
        // `dst = (a != 0) || (b != 0)`, `dst = (a != 0) && (b != 0)`.
        4 | 5 => {
            let a_set = !operand(c, exec, a_idx)?.eq_s(FpuF32::ZERO);
            let set = if op == 4 {
                a_set || !operand(c, exec, w >> 22)?.eq_s(FpuF32::ZERO)
            } else {
                a_set && !operand(c, exec, w >> 22)?.eq_s(FpuF32::ZERO)
            };
            exec.temp[d] = FpuF32::from_i32(set as i32).0;
        }
        // `a > b`, `a >= b` (the compares are `b < a`, `b <= a`), `a < b`, `a <= b`, `a == b`,
        // `a != b`.
        6 => compare(c, exec, w, true, |a, b| b.lt(a))?,
        7 => compare(c, exec, w, true, |a, b| b.le(a))?,
        8 => compare(c, exec, w, true, |a, b| a.lt(b))?,
        9 => compare(c, exec, w, true, |a, b| a.le(b))?,
        10 => compare(c, exec, w, true, |a, b| a.eq_s(b))?,
        11 => compare(c, exec, w, false, |a, b| a.eq_s(b))?,
        // `a + b`, `a - b`, `a * b`, `a / b`.
        12 => binary(c, exec, w, |a, b| a + b)?,
        13 => binary(c, exec, w, |a, b| a - b)?,
        14 => binary(c, exec, w, |a, b| a * b)?,
        15 => binary(c, exec, w, |a, b| a.div(b))?,
        // `max(a, b)`, `min(a, b)`.
        16 => pick(c, exec, w, |a, b| b.lt(a))?,
        17 => pick(c, exec, w, |a, b| a.lt(b))?,
        // `pow(a, b)` = `exp(log(a) * b)`.
        18 => {
            let (a, b) = operands(c, exec, w)?;
            let log = fcall(c, LOGF, a)?;
            exec.temp[d] = fcall(c, EXPF, log * b)?.0;
        }
        // `atan2(a, b)`: `atan(a / b)` corrected into the half plane, +-pi/2 for `b == 0`.
        19 => {
            let zero = FpuF32::ZERO;
            let (a, b) = operands(c, exec, w)?;
            let v = if !b.eq_s(zero) {
                let t = fcall(c, MATH_ATAN, a.div(b))?;
                if !b.lt(zero) {
                    t
                } else if zero.lt(a) {
                    t + gp_float(c, LIT_PI)
                } else {
                    t - gp_float(c, LIT_PI_SUB)
                }
            } else if a.eq_s(zero) {
                a
            } else if !zero.le(a) {
                gp_float(c, LIT_HALF_PI_NEG)
            } else {
                gp_float(c, LIT_HALF_PI)
            };
            exec.temp[d] = v.0;
        }
        // `atan(a)`, `sin(a)`, `cos(a)`, `exp(a)`, `log(a)`.
        20 => unary(c, exec, w, MATH_ATAN)?,
        21 => unary(c, exec, w, MATH_SIN)?,
        22 => unary(c, exec, w, MATH_COS)?,
        23 => unary(c, exec, w, EXPF)?,
        24 => unary(c, exec, w, LOGF)?,
        // `floor(a)`, `ceil(a)`.
        25 => {
            let a = operand(c, exec, a_idx)?;
            let mut n = trunc(a);
            if a.lt(n) {
                n = n - FpuF32::ONE;
            }
            exec.temp[d] = n.0;
        }
        26 => {
            let a = operand(c, exec, a_idx)?;
            let mut n = trunc(a);
            if n.lt(a) {
                n = n + FpuF32::ONE;
            }
            exec.temp[d] = n.0;
        }
        // `abs(a)`, `sqrt(a)`.
        27 => exec.temp[d] = operand(c, exec, a_idx)?.abs().0,
        28 => exec.temp[d] = operand(c, exec, a_idx)?.sqrt().0,
        // `a - floor(a / 2pi + 0.5) * 2pi` (wrap into [-pi, pi)).
        29 => {
            let a = operand(c, exec, a_idx)?;
            let half = FpuF32(0x3f00_0000);
            let inv = gp_float(c, LIT_INV_TWO_PI);
            let scaled = a * inv + half;
            let mut n = trunc(scaled);
            if scaled.lt(n) {
                n = n - FpuF32::ONE;
            }
            let two_pi = gp_float(c, LIT_TWO_PI);
            exec.temp[d] = (a - n * two_pi).0;
        }
        // `-a`.
        30 => exec.temp[d] = (-operand(c, exec, a_idx)?).0,
        // `a == 0 ? 1.0 : 0.0` (logical not).
        31 => {
            let v = if operand(c, exec, a_idx)?.eq_s(FpuF32::ZERO) {
                FpuF32::ONE
            } else {
                FpuF32::ZERO
            };
            exec.temp[d] = v.0;
        }
        _ => {}
    }
    Ok(())
}

// --- The preprocessor. ----------------------------------------------------------------------------

/// `void InputPreproc_Write(InputPreproc* p, char ch)` (0x326360): append a character to the
/// output buffer, growing it (to at least 1.5 times, and 0x400 more) when it is full.
pub fn preproc_write(c: &mut Cpu, p: u32, ch: u32) -> R<()> {
    let ch = ch as i8 as i32 as u32;
    let mut len = rd32(c, p + PP_LEN);
    let cap = rd32(c, p + PP_CAP);
    if len == cap {
        let mut new_cap = len.wrapping_add(PP_GROW) as i32;
        let tripled = len.wrapping_shl(1).wrapping_add(len) as i32;
        let grown = tripled.wrapping_add(((tripled as u32) >> 31) as i32) >> 1;
        if new_cap < grown {
            new_cap = grown;
        }
        let new_cap = new_cap as u32;
        let new_buf = ssx3_game_mem::allocate::call_operator_new_named_a(c, new_cap, PP_TAG, 0, 0)?;
        let old_buf = rd32(c, p + PP_BUF);
        let old_cap = rd32(c, p + PP_CAP);
        ssx3_game_lib::memory::call_memcpy_a(c, new_buf, old_buf, old_cap)?;
        let old_buf = rd32(c, p + PP_BUF);
        if old_buf != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, old_buf)?;
        }
        wr32(c, p + PP_BUF, new_buf);
        wr32(c, p + PP_CAP, new_cap);
        len = rd32(c, p + PP_LEN);
    }
    let buf = rd32(c, p + PP_BUF);
    c.sb(buf.wrapping_add(len), ch as u64);
    wr32(c, p + PP_LEN, len.wrapping_add(1));
    Ok(())
}

/// `void InputPreproc_WriteString(InputPreproc* p, const char* s)` (0x326308): `Write` every
/// character up to the NUL (as a signed char).
pub fn preproc_write_string(c: &mut Cpu, p: u32, s: u32) -> R<()> {
    let mut s = s;
    loop {
        let ch = c.lb(s) as u32;
        if ch == 0 {
            return Ok(());
        }
        s = s.wrapping_add(1);
        call_preproc_write(c, p, ch)?;
    }
}

/// `void InputPreproc_EmitLineMarker(InputPreproc* p, int line, char* text)` (0x326430): format
/// `# <line> "<text>"` in a 0xb0-byte buffer and write it out.
pub fn preproc_emit_line_marker(c: &mut Cpu, p: u32, line: u32, text: u32) -> R<()> {
    lend(c, 0xb0, |c, buf| {
        gcall(c, SPRINTF, [buf, LINE_MARKER_FMT, line, text])?;
        call_preproc_write_string(c, p, buf)?;
        Ok(())
    })
}

/// `int InputPreproc_NextChar(InputPreproc* p, Cursor* cur)` (0x326478): the byte at the read
/// pointer, which then advances; -1 at the end. The result is also the current character
/// (`p + 0xc`).
pub fn preproc_next_char(c: &mut Cpu, p: u32, cur: u32) -> u32 {
    let start = rd32(c, cur + CUR_START);
    let len = rd32(c, cur + CUR_LEN);
    let ptr = rd32(c, cur + CUR_PTR);
    let ch = if ptr != start.wrapping_add(len) {
        let byte = c.lbu(ptr) as u32;
        wr32(c, cur + CUR_PTR, ptr.wrapping_add(1));
        byte
    } else {
        u32::MAX
    };
    wr32(c, p + PP_CHAR, ch);
    ch
}

/// `void InputPreproc_SkipLineComment(InputPreproc* p, Cursor* cur, void* a, void* b)`
/// (0x3265c0): skip characters up to the newline; there count the line, write the newline and
/// step past it. At the end of the input the stub is called with the message (and `a`, `b`).
pub fn preproc_skip_line_comment(c: &mut Cpu, p: u32, cur: u32, _a: u32, _b: u32) -> R<()> {
    let mut ch = rd32(c, p + PP_CHAR);
    loop {
        if ch == NEWLINE {
            let line = rd32(c, cur + CUR_LINE).wrapping_add(1);
            wr32(c, cur + CUR_LINE, line);
            let newline = c.lb(p.wrapping_add(PP_CHAR)) as u32;
            call_preproc_write(c, p, newline)?;
            call_preproc_next_char(c, p, cur)?;
            return Ok(());
        }
        if (ch as i32) < 0 {
            c.g[T0][0] = sx(EOF_MESSAGE);
            call_empty_stub(c)?;
            return Ok(());
        }
        call_preproc_next_char(c, p, cur)?;
        ch = rd32(c, p + PP_CHAR);
    }
}

/// `void InputPreproc_SkipLine(InputPreproc* p, Cursor* cur)` (0x326678): consume characters up
/// to and including the next newline (or the end of the input); a newline also counts a line.
pub fn preproc_skip_line(c: &mut Cpu, p: u32, cur: u32) -> R<()> {
    let mut ch = rd32(c, p + PP_CHAR);
    loop {
        if (ch as i32) < 0 {
            return Ok(());
        }
        call_preproc_next_char(c, p, cur)?;
        ch = rd32(c, p + PP_CHAR);
        if ch == NEWLINE {
            call_preproc_next_char(c, p, cur)?;
            let line = rd32(c, cur + CUR_LINE).wrapping_add(1);
            wr32(c, cur + CUR_LINE, line);
            return Ok(());
        }
    }
}

// --- The pad queue. --------------------------------------------------------------------------------

/// `void PadQueue_Init(PadQueue* q)` (0x326a28): create the pads (`PS2Pad_Create(q + 0x2eec, 4)`),
/// remember how many came out, and set the ring words (`+0x2ee0` = 0x1d, the write cursor
/// `+0x2ee4` = 0).
pub fn pad_queue_init(c: &mut Cpu, q: u32) -> R<()> {
    let made = call_ps2_pad_create(c, q + PQ_PADS, PQ_PAD_COUNT)?;
    wr32(c, q + PQ_PADS_LEN, made);
    wr32(c, q + PQ_COUNT, (PQ_RING - 1) as u32);
    wr32(c, q + PQ_CURSOR, 0);
    Ok(())
}

/// `void PadQueue_Shutdown(PadQueue* q)` (0x326a68): call the virtual destructor (flag 3) of every
/// non-null pad. The pad count is read again after every call.
pub fn pad_queue_shutdown(c: &mut Cpu, q: u32) -> R<()> {
    if (rd32(c, q + PQ_PADS_LEN) as i32) <= 0 {
        return Ok(());
    }
    let mut i: i32 = 0;
    let mut slot = q.wrapping_add(PQ_PADS);
    loop {
        let pad = rd32(c, slot);
        if pad != 0 {
            let vt = rd32(c, pad);
            let delta = rd16s(c, vt + VT_DTOR_DELTA);
            let target = rd32(c, vt + VT_DTOR_FN);
            gcall(c, target, [pad.wrapping_add(delta), DTOR_DELETE, pad])?;
        }
        i = i.wrapping_add(1);
        slot = slot.wrapping_add(4);
        if i >= rd32(c, q + PQ_PADS_LEN) as i32 {
            return Ok(());
        }
    }
}

/// `int PadQueue_Flush(PadQueue* q)` (0x326c60): the new count word is `(cursor + 29) % 30`; the
/// result is `(cursor - old count + 30) % 30` (signed remainders).
pub fn pad_queue_flush(c: &mut Cpu, q: u32) -> u32 {
    let cursor = rd32(c, q + PQ_CURSOR);
    let count = rd32(c, q + PQ_COUNT);
    let next = (cursor.wrapping_add((PQ_RING - 1) as u32) as i32) % PQ_RING;
    let wrapped = (cursor.wrapping_sub(count).wrapping_add(PQ_RING as u32) as i32) % PQ_RING;
    wr32(c, q + PQ_COUNT, next as u32);
    wrapped as u32
}

/// `void PadDevice_StopActuators(PadDevice* d)` (0x326cf0): ask the device for its actuator count
/// (vtable `+0x18`), then for each index below it call the actuator setter (vtable `+0x20`) with
/// 0.0 in `f12`. The count is asked again before every index; the vtable is read each time.
pub fn pad_device_stop_actuators(c: &mut Cpu, d: u32) -> R<()> {
    let mut i: i32 = 0;
    loop {
        let vt = rd32(c, d);
        let delta = rd16s(c, vt + VT_COUNT_DELTA);
        let target = rd32(c, vt + VT_COUNT_FN);
        let count = gcall(c, target, [d.wrapping_add(delta)])? as i32;
        c.f[12] = 0;
        if i >= count {
            return Ok(());
        }
        let vt = rd32(c, d);
        let delta = rd16s(c, vt + VT_SET_DELTA);
        let target = rd32(c, vt + VT_SET_FN);
        gcall(c, target, [d.wrapping_add(delta), i as u32])?;
        i = i.wrapping_add(1);
    }
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lookup_modifier(c: &mut Cpu) {
    adapt(c, e_lookup_modifier)
}

fn e_lookup_modifier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lookup_modifier(c, a.w(1))?))
}

fn a_find_identifier(c: &mut Cpu) {
    adapt(c, e_find_identifier)
}

fn e_find_identifier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(find_identifier(c, a.w(0), a.w(1))?))
}

fn a_builtin_operand(c: &mut Cpu) {
    adapt(c, e_builtin_operand)
}

fn e_builtin_operand(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, builtin_operand(a.w(1)));
    Ok(Out::VOID)
}

fn a_pad_channel_operand(c: &mut Cpu) {
    adapt(c, e_pad_channel_operand)
}

fn e_pad_channel_operand(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, pad_channel_operand(a.w(1), a.w(2)));
    Ok(Out::VOID)
}

fn a_compile_identifier(c: &mut Cpu) {
    adapt(c, e_compile_identifier)
}

fn e_compile_identifier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(compile_identifier(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_vm_init(c: &mut Cpu) {
    adapt(c, e_vm_init)
}

fn e_vm_init(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vm_init(c, a.w(0))))
}

fn a_vm_read_operand(c: &mut Cpu) {
    adapt(c, e_vm_read_operand)
}

fn e_vm_read_operand(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(vm_read_operand(c, a.w(0), a.w(1))?))
}

fn a_vm_get_reg_ptr(c: &mut Cpu) {
    adapt(c, e_vm_get_reg_ptr)
}

fn e_vm_get_reg_ptr(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, vm_get_reg_ptr(a.w(0), a.w(1)));
    Ok(Out::VOID)
}

fn a_vm_read_builtin(c: &mut Cpu) {
    adapt(c, e_vm_read_builtin)
}

fn e_vm_read_builtin(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(vm_read_builtin(c, a.w(0), a.w(1))))
}

fn a_vm_execute(c: &mut Cpu) {
    adapt(c, e_vm_execute)
}

fn e_vm_execute(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(vm_execute(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_preproc_write_string(c: &mut Cpu) {
    adapt(c, e_preproc_write_string)
}

fn e_preproc_write_string(c: &mut Cpu, a: &Args) -> Done {
    preproc_write_string(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_preproc_write(c: &mut Cpu) {
    adapt(c, e_preproc_write)
}

fn e_preproc_write(c: &mut Cpu, a: &Args) -> Done {
    preproc_write(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_preproc_emit_line_marker(c: &mut Cpu) {
    adapt(c, e_preproc_emit_line_marker)
}

fn e_preproc_emit_line_marker(c: &mut Cpu, a: &Args) -> Done {
    preproc_emit_line_marker(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_preproc_next_char(c: &mut Cpu) {
    adapt(c, e_preproc_next_char)
}

fn e_preproc_next_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(preproc_next_char(c, a.w(0), a.w(1))))
}

fn a_preproc_skip_line_comment(c: &mut Cpu) {
    adapt(c, e_preproc_skip_line_comment)
}

fn e_preproc_skip_line_comment(c: &mut Cpu, a: &Args) -> Done {
    preproc_skip_line_comment(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_preproc_skip_line(c: &mut Cpu) {
    adapt(c, e_preproc_skip_line)
}

fn e_preproc_skip_line(c: &mut Cpu, a: &Args) -> Done {
    preproc_skip_line(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_pad_queue_init(c: &mut Cpu) {
    adapt(c, e_pad_queue_init)
}

fn e_pad_queue_init(c: &mut Cpu, a: &Args) -> Done {
    pad_queue_init(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_pad_queue_shutdown(c: &mut Cpu) {
    adapt(c, e_pad_queue_shutdown)
}

fn e_pad_queue_shutdown(c: &mut Cpu, a: &Args) -> Done {
    pad_queue_shutdown(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_pad_queue_flush(c: &mut Cpu) {
    adapt(c, e_pad_queue_flush)
}

fn e_pad_queue_flush(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(pad_queue_flush(c, a.w(0))))
}

fn a_pad_device_stop_actuators(c: &mut Cpu) {
    adapt(c, e_pad_device_stop_actuators)
}

fn e_pad_device_stop_actuators(c: &mut Cpu, a: &Args) -> Done {
    pad_device_stop_actuators(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List n6-input-inputparse-2: the pads, the lexer, the expression levels. ------------------------
//
// Same conventions as above: guest state keeps its address and layout, callees that are still
// register-level (or whose old bodies the callers are checked against) are `gcall`s by address.

#[cfg(test)]
const STRNCASECMP: u32 = 0x0041_ab78;
#[cfg(test)]
const STRCPY: u32 = 0x0041_66f4;
const SSCANF: u32 = 0x0041_78b0;
const SCE_PAD_PORT_CLOSE: u32 = 0x003f_f8f0;
/// libpad: the DMA buffer of a port/slot, and the interrupt toggles around its copy.
const LIBPAD_GET_DMA_BUFFER: u32 = 0x003f_f9a8;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
/// libpad calls the pad state machine makes.
const SCE_PAD_PORT_OPEN: u32 = 0x003f_f708;
const SCE_PAD_GET_REQ_STATE: u32 = 0x003f_fcd8;
const SCE_PAD_INFO_ACT: u32 = 0x003f_fd60;
const SCE_PAD_INFO_MODE: u32 = 0x003f_ffa0;
const SCE_PAD_SET_MAIN_MODE: u32 = 0x0040_00d8;
const SCE_PAD_SET_ACT_DIRECT: u32 = 0x0040_0190;
const SCE_PAD_SET_ACT_ALIGN: u32 = 0x0040_0250;
const SCE_PAD_INFO_PRESS_MODE: u32 = 0x0040_0490;
const SCE_PAD_ENTER_PRESS_MODE: u32 = 0x0040_04f0;
#[cfg(test)]
const PARSER_FREE_NODE: u32 = 0x0032_1638;
const PARSER_PARSE_MULTIPLICATIVE: u32 = 0x0032_3a68;
const PARSER_PARSE_UNARY: u32 = 0x0032_3bd8;
const PARSER_PARSE_FUNCTION2: u32 = 0x0032_4138;
const PARSER_PARSE_FUNCTION1: u32 = 0x0032_4398;
const PARSER_EMIT_BINARY_OP: u32 = 0x0032_4ec8;
const PARSER_EMIT_UNARY_OP: u32 = 0x0032_50d8;

// The pad (`PS2Pad`).
const PD_VTABLE_PAD: u32 = 0x0048_e488;
const PD_VTABLE_DEVICE: u32 = 0x0048_e4b8;
const PD_PORT: u32 = 0x04;
const PD_SLOT: u32 = 0x08;
const PD_CLEAR: u32 = 0x0c;
const PD_CLEAR_LEN: u32 = 0x24;
const PD_ACT_SMALL: u32 = 0x30;
const PD_LAST_SMALL: u32 = 0x34;
const PD_ACT_BIG: u32 = 0x38;
const PD_LAST_BIG: u32 = 0x3c;
const PD_ACT_DIRECT: u32 = 0x40;
const PD_PHASE: u32 = 0x48;
const PD_RETRY: u32 = 0x4c;
const PD_MODE_SET: u32 = 0x50;
const PD_PRESSURE: u32 = 0x54;
const PD_ANALOG: u32 = 0x58;
const PD_ACTUATOR: u32 = 0x5c;
const PD_DMA_BUF: u32 = 0x80;
/// Size and allocation tag/flags of a pad object.
const PD_SIZE: u32 = 0x180;
const PD_TAG: u32 = 0x004a_3fb0;
const PD_ALLOC_FLAGS: u32 = 0x0400_0000;
/// `gp`-relative literals of `PS2Pad_Update`: the actuator alignment block (an address), the
/// pressure and stick scale floats.
const PD_GP_ACT_ALIGN: u32 = 0xec8;
const PD_GP_PRESSURE_SCALE: i32 = -0x2e0c;
const PD_GP_STICK_SCALE: i32 = -0x2e08;
const PAD_ONE: u32 = 0x3f80_0000;
/// Floats `PS2Pad_Update` writes on a good read.
const PD_OUT_COUNT: u32 = 0x18;

// libpad's port table: `0x526250 + port * 0x70 + slot * 0x1c`.
const LP_PORTS: u32 = 0x0052_6250;
const LP_PORT_STRIDE: u32 = 0x70;
const LP_SLOT_STRIDE: u32 = 0x1c;
const LP_OPEN: u32 = 0x10;
const LP_STATE: u32 = 0x70;
const LP_REQ_STATE: u32 = 0x71;
const LP_DATA_LEN: u32 = 0x60;
const LP_HALF: u32 = 0x80;

// The fixtures' old `cInputExec` layout: the default channel kind at `+0`, the pad it reads at
// `+4` (a `cInputPad`, `crate::pad`).
#[cfg(test)]
const VM_DEF_KIND: u32 = 0x0;
#[cfg(test)]
const VM_LIST: u32 = 0x4;

// The parser's fields (typed: `crate::vmdata::InputParser`): `TokenText` and `TokenValue`, whose
// addresses go to by-address callees; the fixtures write `CurrentToken`, `CurrentIdentifier` and
// an identifier's `Expression` raw before they adopt.
#[cfg(test)]
const P_TOKEN: u32 = 0x98;
const P_TEXT: u32 = 0x9c;
const P_VALUE: u32 = 0xdc;
#[cfg(test)]
const P_CUR_IDENT: u32 = 0x1_08e8;
#[cfg(test)]
const P_ENTRY_EXPR: u32 = 0x40;
/// The lexer's fields (the tokenizer is the parser's head; typed, the fixtures write them raw):
/// `File`, `FileLength`, `FilePointer`, `LineNumber`, `IsLineStart`.
#[cfg(test)]
const TK_BASE: u32 = 0x0;
#[cfg(test)]
const TK_LEN: u32 = 0x4;
#[cfg(test)]
const TK_POS: u32 = 0x8;
#[cfg(test)]
const TK_LINE: u32 = 0x8c;
#[cfg(test)]
const TK_LINE_START: u32 = 0x90;
/// The token text's characters before the "too long" error, and the file name's.
const TK_TEXT_MAX: u32 = 0x3f;
const TK_FNAME_MAX: u32 = 0x7f;

// Token kinds.
const TOK_EOF: u32 = 0;
const TOK_ERROR: u32 = 1;
const TOK_IDENT: u32 = 2;
const TOK_ASSIGN: u32 = 3;
const TOK_PERIOD: u32 = 4;
const TOK_SEMICOLON: u32 = 5;
const TOK_QUESTION: u32 = 6;
const TOK_COLON: u32 = 7;
const TOK_COMMA: u32 = 8;
const TOK_OPEN: u32 = 9;
const TOK_CLOSE: u32 = 10;
const TOK_CONSTANT: u32 = 11;
const TOK_OR: u32 = 12;
const TOK_AND: u32 = 13;
const TOK_GR: u32 = 14;
const TOK_GE: u32 = 15;
const TOK_LS: u32 = 16;
const TOK_LE: u32 = 17;
const TOK_EQ: u32 = 18;
const TOK_NE: u32 = 19;
const TOK_PLUS: u32 = 20;
const TOK_MINUS: u32 = 21;
const TOK_MUL: u32 = 22;
const TOK_DIV: u32 = 23;
const TOK_NOT: u32 = 24;
const TOK_FIRST_FUNCTION: u32 = 25;
const TOK_LAST_FUNCTION: u32 = 38;
/// The keyword strings (token `25 + index`): `max min pow atan2 atan sin cos exp log floor ceil
/// abs sqrt` and, last, `minradian`.
const KEYWORDS: [u32; 14] = [
    0x004a_3f30,
    0x004a_3f38,
    0x004a_3f40,
    0x004a_3f48,
    0x004a_3f50,
    0x004a_3f58,
    0x004a_3f60,
    0x004a_3f68,
    0x004a_3f70,
    0x004a_3f78,
    0x004a_3f80,
    0x004a_3f88,
    0x004a_3f90,
    0x0048_de50,
];
/// The lexer's messages and the `sscanf` format.
const MSG_PREPROC: u32 = 0x0048_dde8;
const MSG_PLUS_PLUS: u32 = 0x0048_de08;
const MSG_IDENT_LONG: u32 = 0x0048_de28;
const MSG_CONSTANT_LONG: u32 = 0x0048_de60;
const MSG_MALFORMED_FLOAT: u32 = 0x0048_de80;
const MSG_UNEXPECTED_CHAR: u32 = 0x0048_dea8;
const FMT_FLOAT: u32 = 0x004a_3f98;

// Parse node kinds (`tParseNode::Type`; the nodes are typed: `crate::vmdata::ParseNode`).
const PN_IDENT: u32 = 1;
const PN_BUTTON: u32 = 2;
const PN_CONFIG: u32 = 3;
const PN_CONST: u32 = 4;
const PN_NEG: u32 = 0x12;
const PN_NOT: u32 = 0x13;
/// "No modifier", and `LookupModifier`'s "unknown modifier".
const MOD_NONE: u32 = 5;
const MOD_BAD: u32 = 6;
/// The statement parser's and the term parser's messages.
const MSG_UNARY_EXPECTED_MODIFIER: u32 = 0x0048_e008;
const MSG_UNARY_BAD_BUTTON_MODIFIER: u32 = 0x0048_e028;
const MSG_UNARY_RECURSIVE: u32 = 0x0048_e048;
const MSG_UNARY_BAD_REF_MODIFIER: u32 = 0x0048_e070;
const MSG_UNARY_UNEXPECTED_IDENT: u32 = 0x0048_e098;
const MSG_UNARY_EXPECTED_RPAREN: u32 = 0x0048_e0b8;
const MSG_UNARY_EXPECTED_TERM: u32 = 0x0048_e0d8;
const MSG_STMT_EXPECTED_IDENT: u32 = 0x0048_ded0;
const MSG_STMT_BUTTON_NAME: u32 = 0x0048_def8;
const MSG_STMT_CONFIG_NAME: u32 = 0x0048_df20;
const MSG_STMT_DUPLICATE: u32 = 0x0048_df48;
const MSG_STMT_EXPECTED_ASSIGN: u32 = 0x0048_df68;
const MSG_STMT_EXPECTED_SEMICOLON: u32 = 0x0048_df88;
/// `EmitNode`'s messages; the fixtures' raw offsets of the temporary-register pool (typed:
/// `FreeRegisters`, `NumFreeRegisters`) from `parser + 0x10000`.
const MSG_EMIT_NO_REGISTER: u32 = 0x0048_e240;
const MSG_EMIT_BRANCH: u32 = 0x0048_e268;
#[cfg(test)]
const EMIT_POOL: u32 = 0x1_0000;
#[cfg(test)]
const EMIT_POOL_REGS: u32 = 0x8ec;
#[cfg(test)]
const EMIT_POOL_COUNT: u32 = 0x9e8;
/// The `lookup_builtin_name` strings: `padtype`, `arg`, `config`.
const BUILTIN_PADTYPE: u32 = 0x004a_3f18;
const BUILTIN_ARG: u32 = 0x004a_3f20;
const BUILTIN_CONFIG: u32 = 0x004a_3f28;

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

// --- Pads. ----------------------------------------------------------------------------------------

/// `int PS2Pad_Create(PS2Pad** out, int n)` (0x326d60): allocate and construct `min(n, 2)` pads
/// (`n` below 3 is kept as it is, so a negative count builds none), store them in `out`, return the
/// count.
pub fn ps2_pad_create(c: &mut Cpu, out: u32, n: i32) -> R<u32> {
    let count = if n < 3 { n } else { 2 };
    let mut i: i32 = 0;
    while i < count {
        let pad = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            PD_SIZE,
            PD_TAG,
            PD_ALLOC_FLAGS,
            0,
        )?;
        let made = call_ps2_pad_ctor(c, pad, i as u32, 0)?;
        wr32(c, out.wrapping_add((i as u32) << 2), made);
        i += 1;
    }
    Ok(count as u32)
}

/// `PS2Pad* PS2Pad_ctor(PS2Pad* pad, int port, int slot)` (0x326df0): install the vtable, remember
/// the port and slot, clear the 0x24 bytes at `+0xc` and the state words; returns `pad`.
pub fn ps2_pad_ctor(c: &mut Cpu, pad: u32, port: u32, slot: u32) -> R<u32> {
    wr32(c, pad + PD_PORT, port);
    wr32(c, pad + PD_SLOT, slot);
    wr32(c, pad, PD_VTABLE_PAD);
    ssx3_game_libc::mem::call_memset(c, pad + PD_CLEAR, 0, PD_CLEAR_LEN)?;
    for off in [
        PD_PRESSURE,
        PD_ANALOG,
        PD_MODE_SET,
        PD_ACTUATOR,
        PD_PHASE,
        PD_RETRY,
    ] {
        wr32(c, pad + off, 0);
    }
    Ok(pad)
}

/// `void PS2Pad_dtor(PS2Pad* pad, int flags)` (0x326e50): restore the pad vtable, close the port,
/// restore the device vtable and delete the object when `flags & 1`.
pub fn ps2_pad_dtor(c: &mut Cpu, pad: u32, flags: u32) -> R<()> {
    wr32(c, pad, PD_VTABLE_PAD);
    let port = rd32(c, pad + PD_PORT);
    let slot = rd32(c, pad + PD_SLOT);
    gcall(c, SCE_PAD_PORT_CLOSE, [port, slot])?;
    wr32(c, pad, PD_VTABLE_DEVICE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, pad)?;
    }
    Ok(())
}

/// `void PS2Pad_SetActuator(PS2Pad* pad, int mode, float strength)` (0x327740): mode 1 stores
/// whether the strength is non-zero at `+0x30`; any other mode stores `(int)(strength * 205 + 50)`
/// clamped to 50..=255 (0 for a zero strength) at `+0x38`. PS2 float arithmetic.
pub fn ps2pad_set_actuator(c: &mut Cpu, pad: u32, mode: u32, strength: FpuF32) {
    let off = strength.eq_s(FpuF32::ZERO);
    if mode == 1 {
        wr32(c, pad + PD_ACT_SMALL, if off { 0 } else { 1 });
        return;
    }
    let value = if off {
        0
    } else {
        let scaled = strength * FpuF32(0x434d_0000) + FpuF32(0x4248_0000);
        scaled.to_i32().clamp(50, 255)
    };
    wr32(c, pad + PD_ACT_BIG, value as u32);
}

/// `PadDevice_dtor(PadDevice* d, int flags)` (0x3277d0): restore the device vtable, delete the
/// object when `flags & 1`.
pub fn pad_device_dtor(c: &mut Cpu, d: u32, flags: u32) -> R<()> {
    wr32(c, d, PD_VTABLE_DEVICE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, d)?;
    }
    Ok(())
}

/// `AIFwdDiffCache* AIFwdDiffCache_ctor(AIFwdDiffCache* this)` (0x327810): adopt the cache and
/// zero its four head words, return `this`.
pub fn ai_fwd_diff_cache_ctor(c: &mut Cpu, this: u32) -> u32 {
    let x = c.object::<FwdDiffCache>(this);
    x.cache = 0;
    x.age_queue = 0;
    x.patch_hash = 0;
    x.hash_size = 0;
    this
}

/// `void AIFwdDiffCache_dtor(AIFwdDiffCache* this, uint flags)` (0x327828): free the blocks at
/// `+0` and `+8`, delete the object when `flags & 1`.
pub fn ai_fwd_diff_cache_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let (first, second) = read_fwd_diff_cache(c, this, |x| (x.cache, x.patch_hash));
    if first != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, first)?;
    }
    if second != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, second)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// Is the libpad port/slot open? (the flag word of its table entry)
fn libpad_open(c: &mut Cpu, port: u32, slot: u32) -> bool {
    let entry = LP_PORTS
        .wrapping_add(port.wrapping_mul(LP_PORT_STRIDE))
        .wrapping_add(slot.wrapping_mul(LP_SLOT_STRIDE));
    rd32(c, entry + LP_OPEN) != 0
}

/// `int scePadRead(int port, int slot, u8* data)` (0x3ffa58): 0 when the port is closed; else, with
/// interrupts off, copy the current 0x80-byte DMA half to a scratch buffer, copy its first `len`
/// (`+0x60`) bytes to `data`, turn interrupts back on if they were on, and return `len`.
pub fn sce_pad_read(c: &mut Cpu, port: u32, slot: u32, data: u32) -> R<u32> {
    if !libpad_open(c, port, slot) {
        return Ok(0);
    }
    let was_on = gcall(c, DINTR, NO_ARGS)?;
    let dma = gcall(c, LIBPAD_GET_DMA_BUFFER, [port, slot])?;
    lend(c, LP_HALF, |c, half| {
        for i in 0..LP_HALF {
            let b = rd8(c, dma.wrapping_add(i));
            wr8(c, half + i, b);
        }
        let len = rd32(c, half + LP_DATA_LEN);
        ssx3_game_lib::memory::call_memcpy_a(c, data, half, len)?;
        if was_on == 1 {
            gcall(c, EINTR, NO_ARGS)?;
        }
        Ok(rd32(c, half + LP_DATA_LEN))
    })
}

/// `int scePadGetState(int port, int slot)` (0x3ffbc0): 99 for a closed port; else the DMA
/// buffer's state byte, with 5 (busy) when it is 6 (stable) and a request is running (2).
pub fn sce_pad_get_state(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    if !libpad_open(c, port, slot) {
        return Ok(0x63);
    }
    let dma = gcall(c, LIBPAD_GET_DMA_BUFFER, [port, slot])?;
    let state = rd8(c, dma + LP_STATE);
    if state != 6 {
        return Ok(state);
    }
    if rd8(c, dma + LP_REQ_STATE) != 2 {
        return Ok(rd8(c, dma + LP_STATE));
    }
    Ok(5)
}

/// `void PadQueue_Poll(PadQueue* q)` (0x326b88): read every device into the queue's current frame
/// (`record.result = dev->read(record.data, 0x18)`, the device vtable's slot at `+0x10`), then
/// advance the write cursor modulo 30. The pad count and the cursor are read again each round.
pub fn pad_queue_poll(c: &mut Cpu, q: u32) -> R<()> {
    const FRAME_BYTES: u32 = 0x190;
    const RECORD_BYTES: u32 = 0x64;
    const READ_SLOT: u32 = 0x10;
    const READ_BYTES: u32 = 0x18;
    if (rd32(c, q + PQ_PADS_LEN) as i32) > 0 {
        let mut i: i32 = 0;
        let mut slot = q.wrapping_add(PQ_PADS);
        let mut rec: u32 = 0;
        loop {
            let tail = rd32(c, q + PQ_CURSOR);
            let dev = rd32(c, slot);
            i = i.wrapping_add(1);
            slot = slot.wrapping_add(4);
            let vt = rd32(c, dev);
            let delta = rd16s(c, vt + READ_SLOT);
            let read = rd32(c, vt + READ_SLOT + 4);
            let record = tail
                .wrapping_mul(FRAME_BYTES)
                .wrapping_add(q)
                .wrapping_add(rec);
            let result = gcall(
                c,
                read,
                [
                    dev.wrapping_add(delta),
                    record.wrapping_add(4),
                    READ_BYTES,
                    dev,
                ],
            )?;
            let tail = rd32(c, q + PQ_CURSOR);
            let at = q
                .wrapping_add(tail.wrapping_mul(FRAME_BYTES))
                .wrapping_add(rec);
            wr32(c, at, result);
            rec = rec.wrapping_add(RECORD_BYTES);
            if i >= rd32(c, q + PQ_PADS_LEN) as i32 {
                break;
            }
        }
    }
    let tail = rd32(c, q + PQ_CURSOR);
    wr32(c, q + PQ_CURSOR, tail.wrapping_add(1) % (PQ_RING as u32));
    Ok(())
}

/// A pressed (active-low) digital button as a float's bits.
fn pad_button(bits: u32, mask: u32) -> u32 {
    if bits & mask == 0 { PAD_ONE } else { 0 }
}

/// One stick half-axis ramp: `((0x4f - b) * 255) / 0x4f` and `((b - 0xb0) * 255) / 0x4f`
/// (signed divisions), each clamped to at least 0.
fn pad_stick(b: u32) -> (i32, i32) {
    let neg = 0x4fu32.wrapping_sub(b);
    let pos = b.wrapping_sub(0xb0);
    let neg_num = (neg << 8).wrapping_sub(neg) as i32;
    let pos_num = (pos << 8).wrapping_sub(pos) as i32;
    ((neg_num / 0x4f).max(0), (pos_num / 0x4f).max(0))
}

/// The bytes of the pad packet `PS2Pad_Update` reads (`scePadRead` fills them).
const PAD_PACKET: usize = 0x20;

/// The 24 floats `PS2Pad_Update` writes after a good read of the 0x20-byte pad packet `data`:
/// the d-pad, 12 buttons (pressure bytes over 255 in pressure mode, else 0/1 from the active-low
/// bits) and 8 stick half-axes (0 unless the pad is analog).
fn pad_fill(c: &mut Cpu, pad: u32, out: u32, data: &[u8; PAD_PACKET]) {
    let b2 = u32::from(data[2]);
    wr32(c, out, pad_button(b2, 0x01));
    wr32(c, out + 0x04, pad_button(b2, 0x08));
    wr32(c, out + 0x08, pad_button(b2, 0x02));
    wr32(c, out + 0x0c, pad_button(b2, 0x04));
    if rd32(c, pad + PD_PRESSURE) != 0 {
        let scale = gp_float(c, PD_GP_PRESSURE_SCALE);
        for i in 0..12u32 {
            let b = u32::from(data[8 + i as usize]);
            let v = FpuF32::from_i32(b as i32) * scale;
            wr32(c, out + 0x10 + 4 * i, v.0);
            if i == 7 {
                // The old unrolled loop leaves this product in `f12`, which the later
                // `scePadSetActDirect` call (and the oracle's call log) carries along.
                c.f[12] = v.0;
            }
        }
    } else {
        let b3 = u32::from(data[3]);
        wr32(c, out + 0x10, pad_button(b2, 0x20));
        wr32(c, out + 0x14, pad_button(b2, 0x80));
        wr32(c, out + 0x18, pad_button(b2, 0x10));
        wr32(c, out + 0x1c, pad_button(b2, 0x40));
        wr32(c, out + 0x20, pad_button(b3, 0x10));
        wr32(c, out + 0x24, pad_button(b3, 0x20));
        wr32(c, out + 0x28, pad_button(b3, 0x40));
        wr32(c, out + 0x2c, pad_button(b3, 0x80));
        wr32(c, out + 0x30, pad_button(b3, 0x04));
        wr32(c, out + 0x34, pad_button(b3, 0x08));
        wr32(c, out + 0x38, pad_button(b3, 0x01));
        wr32(c, out + 0x3c, pad_button(b3, 0x02));
    }
    if rd32(c, pad + PD_ANALOG) == 0 {
        for i in 0..8u32 {
            wr32(c, out + 0x40 + 4 * i, 0);
        }
    } else {
        let scale = gp_float(c, PD_GP_STICK_SCALE);
        for i in 0..4u32 {
            let b = u32::from(data[4 + i as usize]);
            let (neg, pos) = pad_stick(b);
            wr32(c, out + 0x40 + 8 * i, (FpuF32::from_i32(neg) * scale).0);
            wr32(c, out + 0x44 + 8 * i, (FpuF32::from_i32(pos) * scale).0);
        }
    }
}

/// `int PS2Pad_Update(PS2Pad* pad, float* out)` (0x326eb0): one frame of a controller. Open the port
/// (phase 0), then step the libpad connection state machine on `pad->phase`: probe the id and mode
/// (1), lock analog mode (2), wait for it (3), ask for and enter pressure mode (4, 5, 6), query
/// and align the motors (7, 8, 9) and read (10). A good read fills 24 floats at `out` and returns
/// 0x18, anything else 0; while reading, changed motor values go out through `scePadSetActDirect`.
pub fn ps2_pad_update(c: &mut Cpu, pad: u32, out: u32) -> R<u32> {
    if rd32(c, pad + PD_PHASE) == 0 {
        let port = rd32(c, pad + PD_PORT);
        let slot = rd32(c, pad + PD_SLOT);
        let opened = gcall(
            c,
            SCE_PAD_PORT_OPEN,
            [port, slot, pad.wrapping_add(PD_DMA_BUF)],
        )?;
        if opened == 1 {
            wr32(c, pad + PD_PHASE, opened);
            wr32(c, pad + PD_LAST_BIG, u32::MAX);
            wr32(c, pad + PD_MODE_SET, 0);
            wr32(c, pad + PD_ACT_SMALL, 0);
            wr32(c, pad + PD_LAST_SMALL, u32::MAX);
            wr32(c, pad + PD_ACT_BIG, 0);
        }
    }
    let port = rd32(c, pad + PD_PORT);
    let slot = rd32(c, pad + PD_SLOT);
    let state = call_sce_pad_get_state(c, port, slot)?;
    if state == 0 || state == 7 {
        wr32(c, pad + PD_MODE_SET, 0);
        wr32(c, pad + PD_PHASE, 1);
    }
    let phase = rd32(c, pad + PD_PHASE);
    let mut result = 0;
    let port = rd32(c, pad + PD_PORT);
    let slot = rd32(c, pad + PD_SLOT);
    match phase {
        // Stable (6) or busy (2): probe the controller id and mode.
        1 => {
            if state == 6 || state == 2 {
                wr32(c, pad + PD_PRESSURE, 0);
                wr32(c, pad + PD_ANALOG, 0);
                wr32(c, pad + PD_ACTUATOR, 0);
                let id = gcall(c, SCE_PAD_INFO_MODE, [port, slot, 1, 0])?;
                if id != 0 {
                    let ext = gcall(c, SCE_PAD_INFO_MODE, [port, slot, 2, 0])? as i32;
                    if ext == 4 {
                        // A digital DualShock: set the analog mode.
                        wr32(c, pad + PD_PHASE, 2);
                    } else if ext >= 5 {
                        if ext == 7 {
                            // An analog DualShock.
                            wr32(c, pad + PD_ANALOG, 1);
                            wr32(c, pad + PD_PHASE, 2);
                        }
                    } else if ext == 0 && id == 4 {
                        // A plain digital pad: read it directly.
                        wr32(c, pad + PD_PHASE, 0xa);
                    }
                }
            }
        }
        // Lock analog mode (unless it is already set for an analog pad).
        2 => {
            let mut set_mode = true;
            if rd32(c, pad + PD_ANALOG) != 0 && rd32(c, pad + PD_MODE_SET) != 0 {
                set_mode = false;
                wr32(c, pad + PD_PHASE, 4);
            }
            if set_mode {
                let r = gcall(c, SCE_PAD_SET_MAIN_MODE, [port, slot, 1, 3])?;
                if r == 1 {
                    wr32(c, pad + PD_MODE_SET, r);
                    wr32(c, pad + PD_PHASE, 3);
                }
            }
        }
        // Wait for the mode change to finish.
        3 => {
            let r = call_sce_pad_get_state(c, port, slot)?;
            if r != 5 {
                wr32(c, pad + PD_PHASE, 1);
            }
        }
        // Pressure mode available?
        4 => {
            let r = gcall(c, SCE_PAD_INFO_PRESS_MODE, [port, slot])?;
            wr32(c, pad + PD_PHASE, if r != 1 { 7 } else { 5 });
        }
        // Enter pressure mode.
        5 => {
            let r = gcall(c, SCE_PAD_ENTER_PRESS_MODE, [port, slot])?;
            if r == 1 {
                wr32(c, pad + PD_RETRY, 0);
                wr32(c, pad + PD_PHASE, 6);
            }
        }
        // Wait for the request; five failures settle it (6: pressure mode on, 9: motors on).
        6 | 9 => {
            let req = gcall(c, SCE_PAD_GET_REQ_STATE, [port, slot])?;
            if req == 1 {
                wr32(c, pad + PD_PHASE, 1);
                wr32(c, pad + PD_MODE_SET, 0);
            } else if req != 0 {
                wr32(c, pad + PD_RETRY, 0);
            } else {
                let tries = rd32(c, pad + PD_RETRY).wrapping_add(1);
                wr32(c, pad + PD_RETRY, tries);
                if (tries as i32) >= 5 {
                    if phase == 6 {
                        wr32(c, pad + PD_PRESSURE, 1);
                        wr32(c, pad + PD_PHASE, 7);
                    } else {
                        wr32(c, pad + PD_ACTUATOR, 1);
                        wr32(c, pad + PD_PHASE, 0xa);
                    }
                }
            }
        }
        // Motors present? Align them, else go reading.
        7 => {
            let r = gcall(c, SCE_PAD_INFO_ACT, [port, slot, u32::MAX, 0])?;
            wr32(c, pad + PD_PHASE, if r == 0 { 0xa } else { 8 });
        }
        8 => {
            let gp = c.g[GP][0] as u32;
            let r = gcall(
                c,
                SCE_PAD_SET_ACT_ALIGN,
                [port, slot, gp.wrapping_add(PD_GP_ACT_ALIGN)],
            )?;
            if r == 1 {
                wr32(c, pad + PD_RETRY, 0);
                wr32(c, pad + PD_PHASE, 9);
            }
        }
        // Read; a bad read or a non-zero status byte reprobes.
        // The packet is lent to `scePadRead` (it fills it) and read once after it.
        10 => {
            let packet = lend(c, 0x80, |c, data| -> R<_> {
                let len = call_sce_pad_read(c, port, slot, data)?;
                let packet: [u8; PAD_PACKET] =
                    std::array::from_fn(|i| rd8(c, data + i as u32) as u8);
                Ok((len != 0 && packet[0] == 0).then_some(packet))
            })?;
            if let Some(packet) = packet {
                result = PD_OUT_COUNT;
                pad_fill(c, pad, out, &packet);
            } else {
                wr32(c, pad + PD_MODE_SET, 0);
                wr32(c, pad + PD_PHASE, 1);
            }
        }
        _ => {}
    }
    // While reading: send changed motor values.
    if rd32(c, pad + PD_PHASE) == 0xa {
        let act_small = rd32(c, pad + PD_ACT_SMALL);
        let changed = act_small != rd32(c, pad + PD_LAST_SMALL)
            || rd32(c, pad + PD_ACT_BIG) != rd32(c, pad + PD_LAST_BIG);
        if changed {
            let small = rd8(c, pad + PD_ACT_SMALL);
            let big = rd8(c, pad + PD_ACT_BIG);
            let big_word = rd32(c, pad + PD_ACT_BIG);
            wr8(c, pad + PD_ACT_DIRECT, small);
            wr8(c, pad + PD_ACT_DIRECT + 1, big);
            wr32(c, pad + PD_LAST_SMALL, act_small);
            wr32(c, pad + PD_LAST_BIG, big_word);
            gcall(
                c,
                SCE_PAD_SET_ACT_DIRECT,
                [port, slot, pad.wrapping_add(PD_ACT_DIRECT), big_word],
            )?;
        }
    }
    Ok(result)
}

/// An unsigned word as a float (`cvt.s.w`, doubled after a halving when the top bit is set).
fn word_to_float(word: u32) -> FpuF32 {
    if (word as i32) >= 0 {
        FpuF32::from_i32(word as i32)
    } else {
        let f = FpuF32::from_i32(((word >> 1) | (word & 1)) as i32);
        f + f
    }
}

/// Button `idx` of the VM's pad (`crate::pad`): kind 0 is its value, kinds 1..=4 its held,
/// pressed, released or repeat word (as a float), kind 5 retries with the VM's default kind; a
/// button past the count (or an unknown kind) gives 0.0.
fn pad_channel(c: &mut Cpu, exec: &InputExec, idx: i32, kind: u32) -> R<FpuF32> {
    let mut kind = kind;
    if kind == 5 {
        kind = exec.default_modifier;
        if kind == 5 {
            // The default kind is itself "default": the old loop never ends.
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "InputVM_ReadPadChannel: default kind is 5");
            return Err(Unwound);
        }
    }
    if kind >= 6 {
        return Ok(FpuF32::ZERO);
    }
    if idx < 0 {
        // Channel operands are 0x60.. (`InputParser_PadChannelOperand`): the old body would
        // read before the pad.
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, &format!("InputVM_ReadPadChannel: channel {idx}"));
        return Err(Unwound);
    }
    Ok(crate::pad::read(c, exec.pad, |p| match p.button(idx) {
        None => FpuF32::ZERO,
        Some(b) if kind == 0 => b.value,
        Some(b) => word_to_float(b.word(kind)),
    }))
}

/// `float InputVM_ReadPadChannel(InputVM* vm, int idx, int kind)` (0x3252f8): button `idx` of the
/// VM's pad ([`pad_channel`] on the VM at `vm`).
pub fn input_vm_read_pad_channel(c: &mut Cpu, vm: u32, idx: i32, kind: u32) -> R<FpuF32> {
    let exec = InputExec::load(c, vm);
    pad_channel(c, &exec, idx, kind)
}

// --- The lexer. -------------------------------------------------------------------------------------

/// The bytes from `TokenText` (`+0x9c`) through `FreeParseNodes` (`+0xe0`): a token longer than 63
/// characters runs on over `TokenValue` and `FreeParseNodes`, as the old body wrote it.
const LEX_HEADER_TEXT: usize = 0x48;

/// What `readToken` reads and writes of the parser header, loaded once per token and written
/// back once ([`Lexer::flush`]), and around every guest call (whose callee may read them: the
/// error reporter prints the file name and the line).
struct Lexer {
    /// The parser.
    p: u32,
    /// `File + FileLength`: where the text ends.
    end: u32,
    /// `FilePointer`.
    pos: u32,
    /// `LineNumber`.
    line: u32,
    /// `IsLineStart`.
    line_start: u32,
    /// `FileName[128]`.
    file_name: [u8; 0x80],
    /// `CurrentToken`.
    token: u32,
    /// The bytes from `TokenText` on: the 0x48 header bytes through `FreeParseNodes`, then what a
    /// token longer than that wrote into the parse nodes after them (the old raw writes).
    text: Vec<u8>,
}

impl Lexer {
    fn load(c: &mut Cpu, p: u32) -> Self {
        let mut l = Lexer {
            p,
            end: 0,
            pos: 0,
            line: 0,
            line_start: 0,
            file_name: [0; 0x80],
            token: 0,
            text: vec![0; LEX_HEADER_TEXT],
        };
        l.reload(c);
        l
    }

    /// Read the header fields again (after a guest call); the bytes past the header stay.
    fn reload(&mut self, c: &mut Cpu) {
        let (end, pos, line, line_start, token, file_name, head) = read_parser(c, self.p, |h| {
            let mut head = [0u8; LEX_HEADER_TEXT];
            head[..0x40].copy_from_slice(&h.token_text);
            head[0x40..0x44].copy_from_slice(&h.token_value.to_le_bytes());
            head[0x44..0x48].copy_from_slice(&h.free_parse_nodes.to_le_bytes());
            (
                h.file.wrapping_add(h.file_length),
                h.file_pointer,
                h.line_number,
                h.is_line_start,
                h.current_token,
                h.file_name,
                head,
            )
        });
        (self.end, self.pos, self.line, self.line_start, self.token) =
            (end, pos, line, line_start, token);
        self.file_name = file_name;
        self.text[..LEX_HEADER_TEXT].copy_from_slice(&head);
    }

    /// Write the fields back; the bytes past the header go where the old body wrote them.
    fn flush(&self, c: &mut Cpu) {
        let word = |i: usize| u32::from_le_bytes(self.text[i..i + 4].try_into().expect("word"));
        with_parser(c, self.p, |h| {
            h.file_pointer = self.pos;
            h.line_number = self.line;
            h.is_line_start = self.line_start;
            h.file_name = self.file_name;
            h.current_token = self.token;
            h.token_text.copy_from_slice(&self.text[..0x40]);
            h.token_value = word(0x40);
            h.free_parse_nodes = word(0x44);
        });
        if self.text.len() > LEX_HEADER_TEXT {
            let at = self.text_addr().wrapping_add(LEX_HEADER_TEXT as u32);
            let rest = &self.text[LEX_HEADER_TEXT..];
            c.lend_span(at, rest.len() as u32, |c| c.bus.write_bytes(at, rest));
        }
    }

    /// `TokenText`'s address.
    fn text_addr(&self) -> u32 {
        self.p.wrapping_add(P_TEXT)
    }

    /// `InputParser_Error(p, msg[, arg])` with the fields written back before it and read again
    /// after it.
    fn error(&mut self, c: &mut Cpu, args: &[u32]) -> R<()> {
        self.flush(c);
        let mut a = vec![self.p];
        a.extend_from_slice(args);
        gcall(c, PARSER_ERROR, a)?;
        self.reload(c);
        Ok(())
    }

    /// The character at the read position, or -1 at the end of the input.
    fn peek(&self, c: &mut Cpu) -> i32 {
        if self.pos < self.end {
            rd8(c, self.pos) as i32
        } else {
            -1
        }
    }

    /// The character after the read position (or -1).
    fn peek1(&self, c: &mut Cpu) -> i32 {
        if self.pos.wrapping_add(1) < self.end {
            rd8(c, self.pos.wrapping_add(1)) as i32
        } else {
            -1
        }
    }

    /// Step past the current character (not past the end).
    fn adv(&mut self) {
        if self.pos < self.end {
            self.pos = self.pos.wrapping_add(1);
        }
    }

    /// Skip blanks (not newlines, not the end).
    fn blanks(&mut self, c: &mut Cpu) {
        loop {
            let ch = self.peek(c);
            if !(tk_ws(ch) && ch != -1 && ch != 0xa) {
                return;
            }
            self.adv();
        }
    }

    /// Skip to the end of the line (the newline itself stays).
    fn skip_to_eol(&mut self, c: &mut Cpu) {
        loop {
            let ch = self.peek(c);
            if ch == 0xa || ch == -1 {
                return;
            }
            self.adv();
        }
    }

    /// Write `b` at byte `i` of the token text (past the header: into the parse nodes after it).
    fn set(&mut self, c: &mut Cpu, i: u32, b: u8) {
        let i = i as usize;
        // Writes run on one byte at a time, so `i` is at most one past what is held; a gap (none
        // happens) would be read from the guest first.
        while self.text.len() < i {
            let at = self.text_addr().wrapping_add(self.text.len() as u32);
            let v = c.peek_span(at, 1, |c| c.bus.read8(at));
            self.text.push(v);
        }
        if i < self.text.len() {
            self.text[i] = b;
        } else {
            self.text.push(b);
        }
    }

    /// Append `ch` to the token text at `*i` (63 characters, then an error and on regardless)
    /// and step past it.
    fn push(&mut self, c: &mut Cpu, i: &mut u32, ch: i32, msg: u32) -> R<()> {
        if *i as i32 >= TK_TEXT_MAX as i32 {
            self.set(c, *i, 0);
            self.error(c, &[msg])?;
            self.token = TOK_ERROR;
        }
        self.set(c, *i, ch as u8);
        *i = i.wrapping_add(1);
        self.adv();
        Ok(())
    }

    /// Finish a token: its text is what `i` covers plus the NUL, its kind `tok`.
    fn end_token(&mut self, c: &mut Cpu, i: u32, tok: u32) {
        self.set(c, i, 0);
        self.token = tok;
    }

    /// A `# <line> "<file>"` directive (the `#` is the current character): set the line number and
    /// file name, or report a malformed directive. Returns the character to carry on with.
    fn directive(&mut self, c: &mut Cpu, ch: i32) -> R<i32> {
        self.adv();
        self.blanks(c);
        if !tk_digit(self.peek(c)) {
            self.error(c, &[MSG_PREPROC])?;
            self.skip_to_eol(c);
            return Ok(ch);
        }
        self.line = 0;
        while tk_digit(self.peek(c)) {
            let d = self.peek(c) as u32;
            self.line = self
                .line
                .wrapping_mul(10)
                .wrapping_add(d.wrapping_sub(0x30));
            self.adv();
        }
        self.blanks(c);
        if self.peek(c) != 0x22 {
            self.error(c, &[MSG_PREPROC])?;
            self.skip_to_eol(c);
            return Ok(0x20);
        }
        self.adv();
        let mut n: usize = 0;
        loop {
            let pk = self.peek(c);
            if pk == 0xa || pk == -1 {
                self.error(c, &[MSG_PREPROC])?;
                self.adv();
                break;
            }
            if pk == 0x22 {
                self.adv();
                break;
            }
            if n < TK_FNAME_MAX as usize {
                self.file_name[n] = pk as u8;
                n += 1;
            }
            self.adv();
        }
        self.file_name[n] = 0;
        self.blanks(c);
        if self.peek(c) != 0xa {
            self.error(c, &[MSG_PREPROC])?;
            self.blanks(c);
        } else {
            self.adv();
        }
        Ok(self.peek(c))
    }

    /// A one- or two-character operator: `follow` is the character that extends it.
    fn two(&mut self, c: &mut Cpu, i: &mut u32, follow: i32, single: u32, double: u32) {
        self.adv();
        let next = self.peek(c);
        if next == follow {
            self.set(c, *i, next as u8);
            *i = i.wrapping_add(1);
            self.adv();
            self.end_token(c, *i, double);
        } else {
            self.end_token(c, *i, single);
        }
    }

    /// A one-character operator.
    fn one(&mut self, c: &mut Cpu, i: u32, tok: u32) {
        self.adv();
        self.end_token(c, i, tok);
    }

    /// `&&` or `||` (the first character is the current one, the second the same).
    fn double(&mut self, c: &mut Cpu, i: &mut u32, tok: u32) {
        self.adv();
        let second = self.peek(c);
        self.set(c, *i, second as u8);
        *i = i.wrapping_add(1);
        self.adv();
        self.end_token(c, *i, tok);
    }
}

fn tk_ws(ch: i32) -> bool {
    matches!(ch as i8, 0x20 | 9 | 0xa | 0xd)
}

fn tk_digit(ch: i32) -> bool {
    (ch as u32).wrapping_sub(0x30) < 10
}

fn tk_alpha(ch: i32) -> bool {
    (ch as u32).wrapping_sub(0x61) < 26 || (ch as u32).wrapping_sub(0x41) < 26
}

/// `void InputParser_NextToken(InputParser* s)` (0x321af0, `cInputMapParser::readToken`): read the
/// next token of an input-map script into `CurrentToken`, `TokenText` and, for a number,
/// `TokenValue` (through `sscanf("%f")`). Whitespace, `//` comments and `# <line> "<file>"`
/// directives (which set the line and file for error messages) are skipped first.
///
/// The header fields are read once into a `Lexer` and written back once at the end (and around
/// each guest call: the error reporter and `sscanf`). The keyword check (`strcasecmp` against the
/// 14 function names in the executable) is native; `sscanf` stays the guest call (newlib's exact
/// float parse), with the token text lent to it.
pub fn input_parser_next_token(c: &mut Cpu, s: u32) -> R<()> {
    let mut lx = Lexer::load(c, s);
    let mut ch;
    loop {
        ch = lx.peek(c);
        if ch == 0xa {
            lx.adv();
            lx.line_start = 1;
            lx.line = lx.line.wrapping_add(1);
        } else if ch == 0x23 && lx.line_start != 0 {
            ch = lx.directive(c, ch)?;
        } else if ch == 0x2f && lx.peek1(c) == ch {
            lx.adv();
            lx.adv();
            lx.skip_to_eol(c);
            lx.line_start = 0;
            ch = 0x20;
        } else if tk_ws(ch) {
            lx.adv();
        }
        if !tk_ws(ch) {
            break;
        }
    }
    let mut i: u32 = 0;
    lx.line_start = 0;
    ch = lx.peek(c);
    lx.set(c, i, ch as u8);
    i += 1;
    if ch == -1 {
        lx.adv();
        lx.end_token(c, i, TOK_EOF);
        lx.flush(c);
        return Ok(());
    }
    match ch as u8 as char {
        '!' => lx.two(c, &mut i, 0x3d, TOK_NOT, TOK_NE),
        '+' | '-' => {
            let single = if ch == 0x2b { TOK_PLUS } else { TOK_MINUS };
            lx.adv();
            let next = lx.peek(c);
            if next == 0x2b {
                lx.set(c, i, next as u8);
                i += 1;
                lx.adv();
                lx.set(c, i, 0);
                lx.error(c, &[MSG_PLUS_PLUS])?;
                lx.token = TOK_ERROR;
            } else {
                lx.end_token(c, i, single);
            }
        }
        '.' => lx.one(c, i, TOK_PERIOD),
        '*' => lx.one(c, i, TOK_MUL),
        '/' => lx.one(c, i, TOK_DIV),
        '=' => lx.two(c, &mut i, 0x3d, TOK_ASSIGN, TOK_EQ),
        '<' => lx.two(c, &mut i, 0x3d, TOK_LS, TOK_LE),
        '>' => lx.two(c, &mut i, 0x3d, TOK_GR, TOK_GE),
        '&' if lx.peek1(c) == ch => lx.double(c, &mut i, TOK_AND),
        '|' if lx.peek1(c) == ch => lx.double(c, &mut i, TOK_OR),
        '(' => lx.one(c, i, TOK_OPEN),
        ')' => lx.one(c, i, TOK_CLOSE),
        ',' => lx.one(c, i, TOK_COMMA),
        '?' => lx.one(c, i, TOK_QUESTION),
        ';' => lx.one(c, i, TOK_SEMICOLON),
        ':' => lx.one(c, i, TOK_COLON),
        _ if tk_alpha(ch) => {
            // An identifier, or one of the keywords.
            lx.adv();
            loop {
                let next = lx.peek(c);
                if tk_alpha(next) || tk_digit(next) || next == 0x5f {
                    lx.push(c, &mut i, next, MSG_IDENT_LONG)?;
                } else {
                    break;
                }
            }
            lx.set(c, i, 0);
            let mut tok = TOK_IDENT;
            for (k, kw) in KEYWORDS.iter().enumerate() {
                let kw = guest_cstr(c, *kw, TEXT_MAX);
                if eq_ignore_case_c(cstr(&lx.text), &kw) {
                    tok = TOK_FIRST_FUNCTION + k as u32;
                    break;
                }
            }
            lx.token = tok;
        }
        _ if tk_digit(ch) => {
            // A number: digits, an optional fraction and exponent, an optional `f`.
            lx.adv();
            let mut cur;
            loop {
                cur = lx.peek(c);
                if tk_digit(cur) {
                    lx.push(c, &mut i, cur, MSG_CONSTANT_LONG)?;
                } else {
                    break;
                }
            }
            if cur == 0x2e || cur == 0x45 || cur == 0x65 {
                if cur == 0x2e {
                    loop {
                        lx.push(c, &mut i, cur, MSG_CONSTANT_LONG)?;
                        cur = lx.peek(c);
                        if !tk_digit(cur) {
                            break;
                        }
                    }
                }
                if cur == 0x45 || cur == 0x65 {
                    lx.push(c, &mut i, cur, MSG_CONSTANT_LONG)?;
                    cur = lx.peek(c);
                    if cur == 0x2d || cur == 0x2b {
                        lx.push(c, &mut i, cur, MSG_CONSTANT_LONG)?;
                        cur = lx.peek(c);
                    }
                    if !tk_digit(cur) {
                        lx.set(c, i, 0);
                        lx.error(c, &[MSG_MALFORMED_FLOAT])?;
                        lx.token = TOK_ERROR;
                    }
                    loop {
                        lx.push(c, &mut i, cur, MSG_CONSTANT_LONG)?;
                        cur = lx.peek(c);
                        if !tk_digit(cur) {
                            break;
                        }
                    }
                }
            }
            if cur == 0x66 {
                lx.adv();
                let _ = lx.peek(c);
            }
            lx.set(c, i, 0);
            // `sscanf(TokenText, "%f", &TokenValue)` reads the text and writes the value: lend it
            // the bytes from the text on (a long number runs past `TokenText`).
            lx.flush(c);
            let text = lx.text_addr();
            let span = (lx.text.len() as u32).max(0x44);
            c.lend_span(text, span, |c| {
                gcall(c, SSCANF, [text, FMT_FLOAT, s.wrapping_add(P_VALUE)])
            })?;
            lx.reload(c);
            lx.token = TOK_CONSTANT;
        }
        _ => {
            lx.error(c, &[MSG_UNEXPECTED_CHAR, ch as u32])?;
            lx.set(c, i, 0);
            lx.adv();
            lx.token = TOK_ERROR;
        }
    }
    lx.flush(c);
    Ok(())
}

// --- The parser's lookups and statement. ---------------------------------------------------------

/// The byte `i` of a name (0, its NUL, past its end).
fn name_byte(name: &[u8], i: usize) -> u32 {
    name.get(i).copied().unwrap_or(0) as u32
}

/// The decimal number at byte `at` of `name`, if it is one digit or more, not followed by a letter
/// or `_` (the number wraps like the 32-bit original's).
fn builtin_number(name: &[u8], at: usize) -> Option<i32> {
    let first = name_byte(name, at);
    if first.wrapping_sub(0x30) >= 10 {
        return None;
    }
    let mut n = first.wrapping_sub(0x30) as i32;
    let mut p = at + 1;
    while name_byte(name, p).wrapping_sub(0x30) < 10 {
        n = n
            .wrapping_mul(10)
            .wrapping_add(name_byte(name, p).wrapping_sub(0x30) as i32);
        p += 1;
    }
    let next = name_byte(name, p);
    if tk_alpha(next as i32) || next == 0x5f {
        return None;
    }
    Some(n)
}

/// `int InputParser_LookupBuiltinName(InputParser* self, const char* name)` (0x321880): the config
/// names of an input map: `padtype` -> 0, `arg<N>` (N < 8) -> N + 1, `config<N>` (N < 23) -> N + 9,
/// else -1 (case-insensitive prefixes; the number may not run into a letter or `_`).
///
/// The name (the parser's token text or an identifier's name) is read once through windows on
/// the typed parser; the old `strcasecmp`/`strncasecmp` calls are native (newlib's equality), the
/// three names are read from the executable.
pub fn input_parser_lookup_builtin_name(c: &mut Cpu, name: u32) -> R<i32> {
    let text = text_at(c, name, TEXT_MAX);
    let padtype = guest_cstr(c, BUILTIN_PADTYPE, TEXT_MAX);
    if eq_ignore_case_c(&text, &padtype) {
        return Ok(0);
    }
    let arg = guest_cstr(c, BUILTIN_ARG, TEXT_MAX);
    if eq_ignore_case_n(&text, &arg, 3)
        && let Some(n) = builtin_number(&text, 3)
        && n < 8
    {
        return Ok(n.wrapping_add(1));
    }
    let config = guest_cstr(c, BUILTIN_CONFIG, TEXT_MAX);
    if !eq_ignore_case_n(&text, &config, 6) {
        return Ok(-1);
    }
    match builtin_number(&text, 6) {
        Some(n) if n < 23 => Ok(n.wrapping_add(9)),
        _ => Ok(-1),
    }
}

/// `strcpy(entry, text)` into the identifier at `entry` of the parser at `p`: the typed entry's
/// name when the text and its NUL fit, else the bytes at `entry` (a longer name runs on over the
/// expression and the next entries, as the old copy wrote).
fn copy_identifier_name(c: &mut Cpu, p: u32, entry: u32, text: &[u8]) {
    let mut bytes = text.to_vec();
    bytes.push(0);
    match identifier_index(p, entry) {
        Some(i) if bytes.len() <= 0x40 => with_identifiers(c, p, |ids| {
            ids.entries[i].name[..bytes.len()].copy_from_slice(&bytes)
        }),
        _ => c.lend_span(entry, bytes.len() as u32, |c| {
            c.bus.write_bytes(entry, &bytes)
        }),
    }
}

/// `void InputParser_ParseStatement(InputParser* p)` (0x3230e0): one `name = expression;`
/// statement: the name must be an identifier that is no button, config value or defined name; it is
/// recorded as the next identifier (`NumIdentifiers`, `CurrentIdentifier`) with its expression.
/// Every error is reported and the rest of the statement skipped.
///
/// The parser's fields are typed; the old `strcpy` of the token text into the entry is a typed
/// copy. The lookups still get the token text's address (their ports read it through windows).
pub fn input_parser_parse_statement(c: &mut Cpu, p: u32) -> R<()> {
    let skip = |c: &mut Cpu| -> R<()> {
        crate::inputmap::call_skip_statement(c, p)?;
        Ok(())
    };
    let token = |c: &mut Cpu| read_parser(c, p, |h| h.current_token);
    if token(c) != TOK_IDENT {
        gcall(c, PARSER_ERROR, [p, MSG_STMT_EXPECTED_IDENT])?;
        return skip(c);
    }
    let name = p.wrapping_add(P_TEXT);
    if (crate::inputmap::call_lookup_button(c, p, name)? as i32) >= 0 {
        gcall(c, PARSER_ERROR, [p, MSG_STMT_BUTTON_NAME, name])?;
        return skip(c);
    }
    if (call_lookup_builtin_name(c, name)? as i32) >= 0 {
        gcall(c, PARSER_ERROR, [p, MSG_STMT_CONFIG_NAME, name])?;
        return skip(c);
    }
    if call_find_identifier(c, p, name)? != 0 {
        gcall(c, PARSER_ERROR, [p, MSG_STMT_DUPLICATE, name])?;
        return skip(c);
    }
    let count = read_identifiers(c, p, |ids| ids.count);
    let entry = identifier_addr(p, count);
    with_parser(c, p, |h| h.current_identifier = entry);
    let text = text_at(c, name, TEXT_MAX);
    copy_identifier_name(c, p, entry, &text);
    call_next_token(c, p)?;
    if token(c) != TOK_ASSIGN {
        gcall(c, PARSER_ERROR, [p, MSG_STMT_EXPECTED_ASSIGN])?;
        return skip(c);
    }
    call_next_token(c, p)?;
    let expr = call_parse_conditional(c, p)?;
    set_identifier_expression(c, p, entry, expr);
    if expr == 0 {
        return skip(c);
    }
    if token(c) != TOK_SEMICOLON {
        gcall(c, PARSER_ERROR, [p, MSG_STMT_EXPECTED_SEMICOLON])?;
        return skip(c);
    }
    call_next_token(c, p)?;
    with_identifiers(c, p, |ids| ids.count = ids.count.wrapping_add(1));
    Ok(())
}

// --- The expression levels. -----------------------------------------------------------------------

/// How a binary level folds and builds: `(first token, node kind, fold)` pairs for its two
/// operators, and what the second operator does to a constant right operand it moves into the
/// left (`a - c` becomes `a + (-c)`, `a / c` becomes `a * (1 / c)`).
struct Level {
    next: u32,
    tokens: [u32; 2],
    kinds: [u32; 2],
    /// The kind of the node built for a constant right operand of the second operator.
    merged_kind: u32,
    fold: fn(bool, FpuF32, FpuF32) -> FpuF32,
    invert: fn(FpuF32) -> FpuF32,
}

/// `operand (op operand)*` over `level.next`, folding constants (left to right; a constant on the
/// right of a non-constant left is folded into the last constant seen). 0 when an operand fails.
/// Nodes are typed ([`crate::vmdata::ParseNodes`]); a node pointer outside them is a view.
fn binary_level(c: &mut Cpu, p: u32, level: &Level) -> R<u32> {
    let mut left = gcall(c, level.next, [p])?;
    if left == 0 {
        return Ok(0);
    }
    let mut konst = if node(c, left).kind == PN_CONST {
        left
    } else {
        0
    };
    loop {
        let token = read_parser(c, p, |h| h.current_token);
        let second = if token == level.tokens[0] {
            false
        } else if token == level.tokens[1] {
            true
        } else {
            return Ok(left);
        };
        let kind = level.kinds[second as usize];
        call_next_token(c, p)?;
        let right = gcall(c, level.next, [p])?;
        if right == 0 {
            crate::inputmap::call_free_node(c, p, left)?;
            return Ok(0);
        }
        let right_const = node(c, right).kind == PN_CONST;
        if right_const && konst != 0 {
            let a = FpuF32(node(c, konst).a);
            let b = FpuF32(node(c, right).a);
            let v = (level.fold)(second, a, b);
            with_node(c, konst, |n| n.a = v.0);
            crate::inputmap::call_free_node(c, p, right)?;
            continue;
        }
        let kind = if right_const {
            konst = right;
            if second {
                let v = (level.invert)(FpuF32(node(c, right).a));
                with_node(c, right, |n| n.a = v.0);
            }
            level.merged_kind
        } else {
            kind
        };
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| {
            n.a = left;
            n.kind = kind;
            n.b = right;
        });
        left = new;
    }
}

fn fold_additive(second: bool, a: FpuF32, b: FpuF32) -> FpuF32 {
    if second { a - b } else { a + b }
}

fn fold_multiplicative(second: bool, a: FpuF32, b: FpuF32) -> FpuF32 {
    if second { a.div(b) } else { a * b }
}

/// `ParseNode* InputParser_ParseAdditive(InputParser* p)` (0x323900): `term ((+|-) term)*` over
/// `ParseMultiplicative`, folding constants (node kinds 0xe add, 0xf subtract).
pub fn input_parser_parse_additive(c: &mut Cpu, p: u32) -> R<u32> {
    binary_level(
        c,
        p,
        &Level {
            next: PARSER_PARSE_MULTIPLICATIVE,
            tokens: [TOK_PLUS, TOK_MINUS],
            kinds: [0xe, 0xf],
            merged_kind: 0xe,
            fold: fold_additive,
            invert: |a| -a,
        },
    )
}

/// `ParseNode* InputParser_ParseMultiplicative(InputParser* p)` (0x323a68): `unary ((*|/) unary)*`
/// over `ParseUnary`, folding constants (node kinds 0x10 multiply, 0x11 divide).
pub fn input_parser_parse_multiplicative(c: &mut Cpu, p: u32) -> R<u32> {
    binary_level(
        c,
        p,
        &Level {
            next: PARSER_PARSE_UNARY,
            tokens: [TOK_MUL, TOK_DIV],
            kinds: [0x10, 0x11],
            merged_kind: 0x10,
            fold: fold_multiplicative,
            invert: |a| FpuF32::ONE.div(a),
        },
    )
}

/// The constant a comparison of two constants folds to (`1.0` or `0.0`); `None` for a kind that is
/// no comparison.
fn fold_compare(kind: u32, left: FpuF32, right: FpuF32) -> Option<FpuF32> {
    let truth = match kind {
        8 => right.lt(left),
        9 => right.le(left),
        0xa => left.lt(right),
        0xb => left.le(right),
        0xc => left.eq_s(right),
        0xd => !left.eq_s(right),
        _ => return None,
    };
    Some(if truth { FpuF32::ONE } else { FpuF32::ZERO })
}

/// `ParseNode* InputParser_ParseComparison(InputParser* p)` (0x3236d8): `sum (cmp sum)*` with
/// `> >= < <= == !=` (tokens 0xe..0x13, node kinds 8..0xd). Two constants compare to a constant 1.0
/// or 0.0 (the left node is reused, the right one freed); otherwise a binary node. 0 when an
/// operand fails.
pub fn input_parser_parse_comparison(c: &mut Cpu, p: u32) -> R<u32> {
    let mut left = call_parse_additive(c, p)?;
    if left == 0 {
        return Ok(0);
    }
    loop {
        let token = read_parser(c, p, |h| h.current_token);
        if token.wrapping_sub(TOK_GR) >= 6 {
            return Ok(left);
        }
        let kind = token - 6;
        call_next_token(c, p)?;
        let right = call_parse_additive(c, p)?;
        if right == 0 {
            crate::inputmap::call_free_node(c, p, left)?;
            return Ok(0);
        }
        let (l, r) = (node(c, left), node(c, right));
        if l.kind == PN_CONST && r.kind == PN_CONST {
            if let Some(v) = fold_compare(kind, FpuF32(l.a), FpuF32(r.a)) {
                with_node(c, left, |n| n.a = v.0);
            }
            crate::inputmap::call_free_node(c, p, right)?;
            continue;
        }
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| {
            n.a = left;
            n.kind = kind;
            n.b = right;
        });
        left = new;
    }
}

/// `CurrentToken` of the parser at `p`.
fn current_token(c: &mut Cpu, p: u32) -> u32 {
    read_parser(c, p, |h| h.current_token)
}

/// Is the node at `at` a constant (`Type == 4`)?
fn is_const(c: &mut Cpu, at: u32) -> bool {
    node(c, at).kind == PN_CONST
}

/// Report a parse error (`Error(p, msg[, arg])`) and fail with 0.
fn unary_fail(c: &mut Cpu, p: u32, msg: u32, arg: u32) -> R<u32> {
    gcall(c, PARSER_ERROR, [p, msg, arg])?;
    Ok(0)
}

/// A modifier after a `.` (the token after the dot is the current one): its name, looked up; the
/// "bad" message is raised for an unknown one. `Ok(Err(()))` after an error (the result is 0).
fn unary_modifier(c: &mut Cpu, p: u32, text: u32, bad_msg: u32) -> R<Result<u32, ()>> {
    if current_token(c, p) != TOK_IDENT {
        gcall(c, PARSER_ERROR, [p, MSG_UNARY_EXPECTED_MODIFIER])?;
        return Ok(Err(()));
    }
    let modifier = call_lookup_modifier(c, text)?;
    if modifier == MOD_BAD {
        gcall(c, PARSER_ERROR, [p, bad_msg, text])?;
        return Ok(Err(()));
    }
    call_next_token(c, p)?;
    Ok(Ok(modifier))
}

/// A defined identifier's reference node (`entry` its table entry, `modifier` the modifier): a
/// constant definition is copied (`{4, value}`), anything else becomes `{1, entry, modifier}`.
/// The definition is read again after the new node's type is written (the old order).
fn unary_reference(c: &mut Cpu, p: u32, entry: u32, modifier: u32) -> R<u32> {
    let expr = identifier_expression(c, p, entry);
    let kind = node(c, expr).kind;
    if kind == PN_CONST {
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| n.kind = kind);
        let expr = identifier_expression(c, p, entry);
        let value = node(c, expr).a;
        with_node(c, new, |n| n.a = value);
        return Ok(new);
    }
    let new = crate::inputmap::call_alloc_node(c, p)?;
    with_node(c, new, |n| {
        n.a = entry;
        n.kind = PN_IDENT;
        n.b = modifier;
    });
    Ok(new)
}

/// An identifier token: a button (`buttonN` with an optional `.modifier`), a config value, or a
/// defined identifier; anything else is an error. The lookups get the token text's address
/// (their ports read it through windows on the typed parser).
fn unary_name(c: &mut Cpu, p: u32) -> R<u32> {
    let text = p.wrapping_add(P_TEXT);
    let button = crate::inputmap::call_lookup_button(c, p, text)?;
    if (button as i32) >= 0 {
        let mut modifier = MOD_NONE;
        call_next_token(c, p)?;
        if current_token(c, p) == TOK_PERIOD {
            call_next_token(c, p)?;
            match unary_modifier(c, p, text, MSG_UNARY_BAD_BUTTON_MODIFIER)? {
                Ok(m) => modifier = m,
                Err(()) => return Ok(0),
            }
        }
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| {
            n.a = button;
            n.kind = PN_BUTTON;
            n.b = modifier;
        });
        return Ok(new);
    }
    let config = call_lookup_builtin_name(c, text)?;
    if (config as i32) >= 0 {
        call_next_token(c, p)?;
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| {
            n.a = config;
            n.kind = PN_CONFIG;
        });
        return Ok(new);
    }
    let entry = call_find_identifier(c, p, text)?;
    if entry == 0 {
        return unary_fail(c, p, MSG_UNARY_UNEXPECTED_IDENT, text);
    }
    call_next_token(c, p)?;
    if entry == read_parser(c, p, |h| h.current_identifier) {
        return unary_fail(c, p, MSG_UNARY_RECURSIVE, 0);
    }
    let mut modifier = MOD_NONE;
    if current_token(c, p) == TOK_PERIOD {
        call_next_token(c, p)?;
        match unary_modifier(c, p, text, MSG_UNARY_BAD_REF_MODIFIER)? {
            Ok(m) => modifier = m,
            Err(()) => return Ok(0),
        }
    }
    unary_reference(c, p, entry, modifier)
}

/// `-term` / `!term`: parse the operand; a constant is folded (negated, or `x == 0 ? 1 : 0`),
/// anything else wrapped in a `{kind, operand}` node.
fn unary_prefix(c: &mut Cpu, p: u32, not: bool) -> R<u32> {
    call_next_token(c, p)?;
    let operand = call_parse_unary(c, p)?;
    if operand == 0 {
        return Ok(0);
    }
    let n = node(c, operand);
    if n.kind == PN_CONST {
        let v = FpuF32(n.a);
        let folded = if not {
            if v.eq_s(FpuF32::ZERO) {
                FpuF32::ONE
            } else {
                FpuF32::ZERO
            }
        } else {
            -v
        };
        with_node(c, operand, |n| n.a = folded.0);
        return Ok(operand);
    }
    let new = crate::inputmap::call_alloc_node(c, p)?;
    with_node(c, new, |n| {
        n.a = operand;
        n.kind = if not { PN_NOT } else { PN_NEG };
    });
    Ok(new)
}

/// `ParseNode* InputParser_ParseUnary(InputParser* p)` (0x323bd8, `cInputMapParser::parseTerm`): one
/// term at the current token: a button (`button12.pressed`), a config value, a defined identifier
/// (constants are copied), a number, unary `+`/`-`/`!` (constants folded), a parenthesised
/// expression or a built-in function call (`max(a, b)`, `sin(x)`). Returns the node, or 0 after
/// reporting a syntax error.
///
/// The parser's header and nodes are typed ([`crate::vmdata`]): `CurrentToken`, `TokenValue`,
/// `CurrentIdentifier` and the identifiers' expressions are fields; a node pointer outside the
/// parse nodes (none in the game) is a view.
pub fn input_parser_parse_unary(c: &mut Cpu, p: u32) -> R<u32> {
    let mut token = current_token(c, p);
    loop {
        match token {
            TOK_IDENT => return unary_name(c, p),
            TOK_CONSTANT => {
                let new = crate::inputmap::call_alloc_node(c, p)?;
                with_node(c, new, |n| n.kind = PN_CONST);
                let value = read_parser(c, p, |h| h.token_value);
                with_node(c, new, |n| n.a = value);
                call_next_token(c, p)?;
                return Ok(new);
            }
            TOK_PLUS => {
                call_next_token(c, p)?;
                token = current_token(c, p);
            }
            TOK_MINUS => return unary_prefix(c, p, false),
            TOK_NOT => return unary_prefix(c, p, true),
            TOK_OPEN => {
                call_next_token(c, p)?;
                let inner = call_parse_conditional(c, p)?;
                if current_token(c, p) == TOK_CLOSE {
                    call_next_token(c, p)?;
                    return Ok(inner);
                }
                gcall(c, PARSER_ERROR, [p, MSG_UNARY_EXPECTED_RPAREN])?;
                crate::inputmap::call_free_node(c, p, inner)?;
                return Ok(0);
            }
            TOK_FIRST_FUNCTION..=TOK_LAST_FUNCTION => {
                // `max min pow atan2` take two arguments, the rest one; the node kind follows
                // the keyword (0x14..).
                let kind = 0x14 + (token - TOK_FIRST_FUNCTION);
                call_next_token(c, p)?;
                let parse = if kind < 0x18 {
                    PARSER_PARSE_FUNCTION2
                } else {
                    PARSER_PARSE_FUNCTION1
                };
                return gcall(c, parse, [p, kind]);
            }
            _ => return unary_fail(c, p, MSG_UNARY_EXPECTED_TERM, 0),
        }
    }
}

// --- Compiling a node to opcodes. -------------------------------------------------------------------

/// `(word & !0x3f) | op`, the opcode field of an instruction word.
fn with_op(word: u32, op: u32) -> u32 {
    (word & !0x3f) | op
}

/// `InputParser_Error(p, msg)` and the failure result.
fn emit_fail(c: &mut Cpu, p: u32, msg: u32) -> R<i32> {
    gcall(c, PARSER_ERROR, [p, msg])?;
    Ok(-1)
}

/// `EmitBinaryOp` / `EmitUnaryOp(self, node, dst, code, cap, op, defaultModifier)`: `t0..t2`
/// are the emitter's real argument lanes.
#[allow(clippy::too_many_arguments)]
fn emit_op(
    c: &mut Cpu,
    emitter: u32,
    p: u32,
    at: u32,
    dst: u32,
    code: u32,
    cap: i32,
    op: u32,
    modifier: u32,
) -> R<i32> {
    c.g[T0][0] = sx(cap as u32);
    c.g[T1][0] = sx(op);
    c.g[T2][0] = sx(modifier);
    Ok(gcall(c, emitter, [p, at, dst, code])? as i32)
}

/// A pad channel node (kind 2) or a built-in value node (kind 3): with `*dst == -1` the operand id
/// becomes the result, else emit `move dst, id` (1 word). `operand` makes the id. `dst` is a
/// result slot (a guest word the by-address emitters write through), never a parser word.
fn emit_move(c: &mut Cpu, p: u32, dst: u32, code: u32, cap: i32, operand: u32) -> R<i32> {
    if rd32(c, dst) == u32::MAX {
        wr32(c, dst, operand);
        return Ok(0);
    }
    if cap <= 0 {
        return emit_fail(c, p, ERR_OUT_OF_SPACE);
    }
    // One read-modify-write of the code word (the old body stored the opcode first; `dst` is a
    // result slot, never a code word).
    let word = with_op(op_word(c, code), 1) & 0xffff_f03f;
    let dst_field = (rd32(c, dst) & 0x3f) << 6;
    let src_field = (operand & 0x3ff) << 12;
    set_op_word(
        c,
        code,
        (((word | dst_field) & 0xffc0_0fff) | src_field) & 0x003f_ffff,
    );
    Ok(1)
}

/// `int InputParser_EmitNode(InputParser* p, ParseNode* node, int* dst, InputOp* code, int cap,
/// int defaultModifier)` (0x324678, `cInputMapParser::compileParseNode`): compile one expression
/// node into input-VM opcodes at `code` (at most `cap` words), the result in register `*dst`
/// (taken from the parser's temporary pool when negative; -1 lets operand nodes return their
/// operand id). Returns the number of words written, or -1 after reporting an error. Variables
/// (kind 1) loop on their expression, conditionals (5) emit `cond; jz; then; jmp; else`, kinds
/// 6..=33 go to the binary and unary emitters.
///
/// The nodes, the identifiers' expressions and the register pool are typed ([`crate::vmdata`]);
/// `dst` stays a guest result slot (the by-address emitters write through it).
pub fn input_parser_emit_node(
    c: &mut Cpu,
    p: u32,
    at: u32,
    dst: u32,
    code: u32,
    cap: i32,
    modifier: u32,
) -> R<i32> {
    let mut at = at;
    let mut modifier = modifier;
    loop {
        let n = node(c, at);
        let kind = n.kind;
        if kind.wrapping_sub(1) >= 0x21 {
            return Ok(-1);
        }
        match kind {
            1 => {
                // A variable: compile its expression with the variable's modifier unless that
                // says "default".
                if n.b != MOD_NONE {
                    modifier = n.b;
                }
                at = identifier_expression(c, p, n.a);
            }
            2 => {
                let m = if n.b == MOD_NONE { modifier } else { n.b };
                let operand = call_pad_channel_operand(c, n.a, m)?;
                return emit_move(c, p, dst, code, cap, operand);
            }
            3 => {
                if rd32(c, dst) == u32::MAX {
                    let operand = call_builtin_operand(c, n.a)?;
                    wr32(c, dst, operand);
                    return Ok(0);
                }
                if cap <= 0 {
                    return emit_fail(c, p, ERR_OUT_OF_SPACE);
                }
                // The opcode and the destination before the by-address call, the operand after
                // it (`dst` is a result slot, never a code word); the index is read again.
                let word = with_op(op_word(c, code), 1) & 0xffff_f03f;
                let dst_field = (rd32(c, dst) & 0x3f) << 6;
                set_op_word(c, code, word | dst_field);
                let index = node(c, at).a;
                let operand = call_builtin_operand(c, index)?;
                let word = op_word(c, code);
                let src_field = (operand & 0x3ff) << 12;
                set_op_word(c, code, ((word & 0xffc0_0fff) | src_field) & 0x003f_ffff);
                return Ok(1);
            }
            4 => return emit_constant(c, p, at, dst, code, cap),
            5 => return emit_conditional(c, p, at, dst, code, cap, modifier),
            6..=17 => {
                return emit_op(
                    c,
                    PARSER_EMIT_BINARY_OP,
                    p,
                    at,
                    dst,
                    code,
                    cap,
                    kind - 2,
                    modifier,
                );
            }
            20..=23 => {
                return emit_op(
                    c,
                    PARSER_EMIT_BINARY_OP,
                    p,
                    at,
                    dst,
                    code,
                    cap,
                    kind - 4,
                    modifier,
                );
            }
            24..=33 => {
                return emit_op(
                    c,
                    PARSER_EMIT_UNARY_OP,
                    p,
                    at,
                    dst,
                    code,
                    cap,
                    kind - 4,
                    modifier,
                );
            }
            _ => {
                // 18 and 19 (negate, not).
                return emit_op(
                    c,
                    PARSER_EMIT_UNARY_OP,
                    p,
                    at,
                    dst,
                    code,
                    cap,
                    kind + 12,
                    modifier,
                );
            }
        }
    }
}

/// `FreeRegisters`' offset in the parser (for an index past its 63 entries).
const FREE_REGISTERS: u32 = 0x1_08ec;
/// How many entries `FreeRegisters` has.
const FREE_REGISTER_COUNT: u32 = 63;

/// `NumFreeRegisters` of the parser at `p`.
fn pool_count(c: &mut Cpu, p: u32) -> u32 {
    read_parser(c, p, |h| h.num_free_registers)
}

/// Set `NumFreeRegisters` of the parser at `p`.
fn set_pool_count(c: &mut Cpu, p: u32, count: u32) {
    with_parser(c, p, |h| h.num_free_registers = count);
}

/// The address of the register pool's word `i` (an index past the 63 entries lands on
/// `NumFreeRegisters` and after it, as the old raw access).
fn pool_register_addr(p: u32, i: u32) -> u32 {
    p.wrapping_add(FREE_REGISTERS)
        .wrapping_add(i.wrapping_shl(2))
}

/// `FreeRegisters[i]` of the parser at `p` (an index the game never reaches reads the bytes
/// there).
fn pool_register(c: &mut Cpu, p: u32, i: u32) -> u32 {
    if i < FREE_REGISTER_COUNT {
        return read_parser(c, p, |h| h.free_registers[i as usize]);
    }
    let at = pool_register_addr(p, i);
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

/// Set `FreeRegisters[i]` of the parser at `p`, as [`pool_register`] finds it.
fn set_pool_register(c: &mut Cpu, p: u32, i: u32, reg: u32) {
    if i < FREE_REGISTER_COUNT {
        with_parser(c, p, |h| h.free_registers[i as usize] = reg);
        return;
    }
    let at = pool_register_addr(p, i);
    c.lend_span(at, 4, |c| c.bus.write32(at, reg));
}

/// Take a register from the pool into the result slot `dst` when one is left (`count > 0`:
/// `*dst = FreeRegisters[--NumFreeRegisters]`, the count written first as the old body did).
fn pool_take(c: &mut Cpu, p: u32, dst: u32) {
    let count = pool_count(c, p) as i32;
    if count > 0 {
        let left = (count as u32).wrapping_sub(1);
        set_pool_count(c, p, left);
        let reg = pool_register(c, p, left);
        wr32(c, dst, reg);
    }
}

/// Kind 4, a constant: take `*dst` from the pool when it is negative, then emit `load dst` and the
/// float value (2 words).
fn emit_constant(c: &mut Cpu, p: u32, at: u32, dst: u32, code: u32, cap: i32) -> R<i32> {
    if (rd32(c, dst) as i32) < 0 {
        pool_take(c, p, dst);
        if (rd32(c, dst) as i32) < 0 {
            return emit_fail(c, p, MSG_EMIT_NO_REGISTER);
        }
    }
    if cap < 2 {
        return emit_fail(c, p, ERR_OUT_OF_SPACE);
    }
    // `load dst` (the old body cleared the opcode, then stored the destination field alone: the
    // word is that field; `dst` is a result slot, never a code word), then the value.
    let dst_field = (rd32(c, dst) & 0x3f) << 6;
    set_op_word(c, code, dst_field);
    let value = node(c, at).a;
    set_op_word(c, code.wrapping_add(4), value);
    Ok(2)
}

/// Kind 5, a conditional: compile the condition into a temporary (a scratch word), emit `jz cond,
/// +n` (op 2) and give the temporary back, the `then` branch, `jmp +m` (op 3), the `else` branch;
/// patch both offsets (16 bits, at `+2` of the jump).
///
/// The condition's slot is lent guest memory: the node emitter, still called by address, writes
/// the condition's register through it. The branches' nodes are read where the old body
/// read them (after the emitter calls before them).
fn emit_conditional(
    c: &mut Cpu,
    p: u32,
    at: u32,
    dst: u32,
    code: u32,
    cap: i32,
    modifier: u32,
) -> R<i32> {
    let mut code = code;
    let mut cap = cap;
    // The emitter fills the condition's slot; it is read once after the call.
    let (n1, cond) = lend(c, 0x10, |c, cond_slot| -> R<_> {
        wr32(c, cond_slot, u32::MAX);
        let cond_node = node(c, at).a;
        c.g[T0][0] = sx(cap as u32);
        c.g[T1][0] = sx(modifier);
        let n1 = gcall(c, EMIT_NODE, [p, cond_node, cond_slot, code])? as i32;
        Ok((n1, rd32(c, cond_slot)))
    })?;
    if n1 < 0 {
        return Ok(-1);
    }
    code = code.wrapping_add((n1 as u32) << 2);
    cap = cap.wrapping_sub(n1);
    if cap <= 0 {
        return emit_fail(c, p, ERR_OUT_OF_SPACE);
    }
    // jz cond.
    let jz = code;
    let word = op_word(c, jz);
    set_op_word(
        c,
        jz,
        (with_op(word, 2) & 0xffff_003f) | ((cond & 0x3ff) << 6),
    );
    if cond < 0x40 {
        // Give the condition's temporary back to the pool.
        emit_return_register(c, p, cond);
    }
    // The `then` branch after the jz.
    cap = cap.wrapping_sub(1);
    let then_node = node(c, at).b;
    c.g[T0][0] = sx(cap as u32);
    c.g[T1][0] = sx(modifier);
    let n2 = gcall(c, EMIT_NODE, [p, then_node, dst, jz.wrapping_add(4)])? as i32;
    if n2 < 0 {
        return Ok(-1);
    }
    let skip = n2.wrapping_add(1);
    if skip > 0xffff {
        return emit_fail(c, p, MSG_EMIT_BRANCH);
    }
    set_op_half(c, jz.wrapping_add(2), skip as u16);
    let jmp = jz.wrapping_add((n2 as u32) << 2).wrapping_add(4);
    cap = cap.wrapping_sub(n2);
    if cap <= 0 {
        return emit_fail(c, p, ERR_OUT_OF_SPACE);
    }
    // jmp, then the `else` branch.
    let word = op_word(c, jmp);
    set_op_word(c, jmp, with_op(word, 3) & 0xffff_003f);
    let else_node = node(c, at).c;
    c.g[T0][0] = sx(cap.wrapping_sub(1) as u32);
    c.g[T1][0] = sx(modifier);
    let n3 = gcall(c, EMIT_NODE, [p, else_node, dst, jmp.wrapping_add(4)])? as i32;
    if n3 < 0 {
        return Ok(-1);
    }
    if n3 > 0xffff {
        return emit_fail(c, p, MSG_EMIT_BRANCH);
    }
    set_op_half(c, jmp.wrapping_add(2), n3 as u16);
    Ok(n1.wrapping_add(n2).wrapping_add(n3).wrapping_add(2))
}

// --- Adapters (second list). -----------------------------------------------------------------------

fn a_ps2_pad_create(c: &mut Cpu) {
    adapt(c, e_ps2_pad_create)
}

fn e_ps2_pad_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ps2_pad_create(c, a.w(0), a.w(1) as i32)?))
}

fn a_ps2_pad_ctor(c: &mut Cpu) {
    adapt(c, e_ps2_pad_ctor)
}

fn e_ps2_pad_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ps2_pad_ctor(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_ps2_pad_dtor(c: &mut Cpu) {
    adapt(c, e_ps2_pad_dtor)
}

fn e_ps2_pad_dtor(c: &mut Cpu, a: &Args) -> Done {
    ps2_pad_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ps2pad_set_actuator(c: &mut Cpu) {
    let strength = FpuF32(c.f[12]);
    ps2pad_set_actuator(c, arg(c, 0), arg(c, 1), strength);
    ret(c);
}

fn a_pad_device_dtor(c: &mut Cpu) {
    adapt(c, e_pad_device_dtor)
}

fn e_pad_device_dtor(c: &mut Cpu, a: &Args) -> Done {
    pad_device_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_fwd_diff_cache_ctor(c: &mut Cpu) {
    adapt(c, e_ai_fwd_diff_cache_ctor)
}

fn e_ai_fwd_diff_cache_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_fwd_diff_cache_ctor(c, a.w(0))))
}

fn a_ai_fwd_diff_cache_dtor(c: &mut Cpu) {
    adapt(c, e_ai_fwd_diff_cache_dtor)
}

fn e_ai_fwd_diff_cache_dtor(c: &mut Cpu, a: &Args) -> Done {
    ai_fwd_diff_cache_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ps2_pad_update(c: &mut Cpu) {
    adapt(c, e_ps2_pad_update)
}

fn e_ps2_pad_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ps2_pad_update(c, a.w(0), a.w(1))?))
}

fn a_input_vm_read_pad_channel(c: &mut Cpu) {
    adapt(c, e_input_vm_read_pad_channel)
}

fn e_input_vm_read_pad_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(input_vm_read_pad_channel(
        c,
        a.w(0),
        a.w(1) as i32,
        a.w(2),
    )?))
}

fn a_pad_queue_poll(c: &mut Cpu) {
    adapt(c, e_pad_queue_poll)
}

fn e_pad_queue_poll(c: &mut Cpu, a: &Args) -> Done {
    pad_queue_poll(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sce_pad_read(c: &mut Cpu) {
    adapt(c, e_sce_pad_read)
}

fn e_sce_pad_read(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_pad_read(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_sce_pad_get_state(c: &mut Cpu) {
    adapt(c, e_sce_pad_get_state)
}

fn e_sce_pad_get_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_pad_get_state(c, a.w(0), a.w(1))?))
}

fn a_lookup_builtin_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_parser_lookup_builtin_name(c, arg(c, 1)).map(|v| v as u32);
    done(c, ra, r);
}

fn a_next_token(c: &mut Cpu) {
    adapt(c, e_next_token)
}

fn e_next_token(c: &mut Cpu, a: &Args) -> Done {
    input_parser_next_token(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_parse_comparison(c: &mut Cpu) {
    adapt(c, e_parse_comparison)
}

fn e_parse_comparison(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_comparison(c, a.w(0))?))
}

fn a_parse_additive(c: &mut Cpu) {
    adapt(c, e_parse_additive)
}

fn e_parse_additive(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_additive(c, a.w(0))?))
}

fn a_parse_multiplicative(c: &mut Cpu) {
    adapt(c, e_parse_multiplicative)
}

fn e_parse_multiplicative(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_multiplicative(c, a.w(0))?))
}

fn a_parse_unary(c: &mut Cpu) {
    adapt(c, e_parse_unary)
}

fn e_parse_unary(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_unary(c, a.w(0))?))
}

fn a_emit_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_parser_emit_node(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4) as i32,
        arg(c, 5),
    )
    .map(|v| v as u32);
    done(c, ra, r);
}

fn a_parse_statement(c: &mut Cpu) {
    adapt(c, e_parse_statement)
}

fn e_parse_statement(c: &mut Cpu, a: &Args) -> Done {
    input_parser_parse_statement(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List n6-input-inputparse-3: the logical/conditional levels, the function parsers, the opcode
// emitters, the preprocessor's driver and the pad queue's stop-all. ---------------------------------
//
// Same conventions as above. Every callee is a `gcall` by address (the old bodies call through
// the call table): the typed bodies do not call each other. Where the old body left a stack
// buffer for a register-level callee (`ProcessFile`'s stream and name, `Directive`'s word and
// names, the emitters' operand slots) the typed one lends the same buffer (`scratch::lend`). Not reproduced: cycle charges, event delivery on the loop back edges, the
// callee-saved spills and the register garbage the old bodies left.

const STRRCHR: u32 = 0x0041_acc0;
const STRNCPY: u32 = 0x0041_6ce0;
const EAFILE_LOAD: u32 = 0x003e_1a10;

/// `"%s%s"` and `"include"`.
const FMT_S_S: u32 = 0x004a_3fa0;
const STR_INCLUDE: u32 = 0x004a_3fa8;

/// "Expected ':' in expression", "Expected '(' ...", "Expected ',' ...", "Expected ')' ...".
const MSG_COND_EXPECTED_COLON: u32 = 0x0048_dfa8;
const MSG_FUNC_EXPECTED_LPAREN: u32 = 0x0048_e198;
const MSG_FUNC_EXPECTED_COMMA: u32 = 0x0048_e1b8;
const MSG_FUNC_EXPECTED_RPAREN: u32 = 0x0048_e0b8;
/// The preprocessor's directive messages.
const MSG_DIRECTIVE_EOF: u32 = 0x0048_e3f8;
const MSG_DIRECTIVE_INCLUDE: u32 = 0x0048_e420;
const MSG_DIRECTIVE_UNKNOWN: u32 = 0x0048_e440;

/// Node kinds the levels build: the select node, `||` and `&&`.
const PN_SELECT: u32 = 5;
const PN_OR: u32 = 6;
const PN_AND: u32 = 7;

/// The gp-relative float literals of `ParseFunction2` (`atan2`'s quadrant constants: +pi,
/// -pi, and the two half-pi results) and of `ParseFunction1` (`1 / 2pi`, `2pi`).
const LIT2_PI: i32 = -0x2e34;
const LIT2_PI_SUB: i32 = -0x2e30;
const LIT2_HALF_PI_NEG: i32 = -0x2e3c;
const LIT2_HALF_PI: i32 = -0x2e38;
const LIT1_INV_TWO_PI: i32 = -0x2e2c;
const LIT1_TWO_PI: i32 = -0x2e28;

/// Is the constant node at `at` (its value `Operand1`) equal to 0.0 on the FPU compare the parser
/// uses?
fn const_is_zero(c: &mut Cpu, at: u32) -> bool {
    FpuF32(node(c, at).a).eq_s(FpuF32::ZERO)
}

/// `ParseNode* InputParser_ParseConditional(InputParser* p)` (0x323268): `cond ? a : b` over
/// `ParseLogicalOr` (token 6 `?`, token 7 `:`); a constant condition picks its branch and frees the
/// other, else a select node (kind 5: `+4` condition, `+8` then, `+0xc` else). 0 after a failure
/// (the operands parsed so far are freed). The token and the nodes are typed.
pub fn input_parser_parse_conditional(c: &mut Cpu, p: u32) -> R<u32> {
    let cond = call_parse_logical_or(c, p)?;
    if cond == 0 {
        return Ok(0);
    }
    if current_token(c, p) != TOK_QUESTION {
        return Ok(cond);
    }
    call_next_token(c, p)?;
    let then = call_parse_conditional(c, p)?;
    if then == 0 {
        crate::inputmap::call_free_node(c, p, cond)?;
        return Ok(0);
    }
    if current_token(c, p) != TOK_COLON {
        gcall(c, PARSER_ERROR, [p, MSG_COND_EXPECTED_COLON])?;
        crate::inputmap::call_free_node(c, p, cond)?;
        crate::inputmap::call_free_node(c, p, then)?;
        return Ok(0);
    }
    call_next_token(c, p)?;
    let other = call_parse_conditional(c, p)?;
    if other == 0 {
        crate::inputmap::call_free_node(c, p, cond)?;
        crate::inputmap::call_free_node(c, p, then)?;
        return Ok(0);
    }
    if is_const(c, cond) {
        if !const_is_zero(c, cond) {
            crate::inputmap::call_free_node(c, p, other)?;
            return Ok(then);
        }
        crate::inputmap::call_free_node(c, p, then)?;
        return Ok(other);
    }
    let new = crate::inputmap::call_alloc_node(c, p)?;
    with_node(c, new, |n| {
        n.a = cond;
        n.kind = PN_SELECT;
        n.b = then;
        n.c = other;
    });
    Ok(new)
}

/// `ParseNode* InputParser_ParseLogicalOr(InputParser* p)` (0x3233b8): `a || b ...` over
/// `ParseLogicalAnd` (token 0xc, node kind 6). Once the chain is a non-zero constant it stays the
/// constant 1.0 and later operands are freed; a zero constant operand disappears; a non-zero
/// constant operand becomes the chain's 1.0. The token and the nodes are typed.
pub fn input_parser_parse_logical_or(c: &mut Cpu, p: u32) -> R<u32> {
    let mut left = call_parse_logical_and(c, p)?;
    if left == 0 {
        return Ok(0);
    }
    let mut truth = is_const(c, left) && !const_is_zero(c, left);
    while current_token(c, p) == TOK_OR {
        call_next_token(c, p)?;
        let right = call_parse_logical_and(c, p)?;
        if right == 0 {
            crate::inputmap::call_free_node(c, p, left)?;
            return Ok(0);
        }
        if truth {
            with_node(c, left, |n| n.a = FpuF32::ONE.0);
            crate::inputmap::call_free_node(c, p, right)?;
        } else if !is_const(c, right) {
            if is_const(c, left) {
                crate::inputmap::call_free_node(c, p, left)?;
                left = right;
            } else {
                let new = crate::inputmap::call_alloc_node(c, p)?;
                with_node(c, new, |n| {
                    n.a = left;
                    n.b = right;
                    n.kind = PN_OR;
                });
                left = new;
            }
        } else if !const_is_zero(c, right) {
            with_node(c, right, |n| n.a = FpuF32::ONE.0);
            crate::inputmap::call_free_node(c, p, left)?;
            left = right;
            truth = true;
        } else {
            crate::inputmap::call_free_node(c, p, right)?;
        }
    }
    Ok(left)
}

/// `ParseNode* InputParser_ParseLogicalAnd(InputParser* p)` (0x323540): `a && b ...` over
/// `ParseComparison` (token 0xd, node kind 7). Once the chain is the constant 0 later operands are
/// freed; a zero constant operand makes the chain that constant; a non-zero constant operand
/// disappears (a constant left becomes 1.0). The token and the nodes are typed.
pub fn input_parser_parse_logical_and(c: &mut Cpu, p: u32) -> R<u32> {
    let mut left = call_parse_comparison(c, p)?;
    if left == 0 {
        return Ok(0);
    }
    let mut falsy = is_const(c, left) && const_is_zero(c, left);
    while current_token(c, p) == TOK_AND {
        call_next_token(c, p)?;
        let right = call_parse_comparison(c, p)?;
        if right == 0 {
            crate::inputmap::call_free_node(c, p, left)?;
            return Ok(0);
        }
        if falsy {
            crate::inputmap::call_free_node(c, p, right)?;
        } else if !is_const(c, right) {
            if is_const(c, left) {
                crate::inputmap::call_free_node(c, p, left)?;
                left = right;
            } else {
                let new = crate::inputmap::call_alloc_node(c, p)?;
                with_node(c, new, |n| {
                    n.a = left;
                    n.b = right;
                    n.kind = PN_AND;
                });
                left = new;
            }
        } else if const_is_zero(c, right) {
            crate::inputmap::call_free_node(c, p, left)?;
            left = right;
            falsy = true;
        } else {
            crate::inputmap::call_free_node(c, p, right)?;
            if is_const(c, left) {
                with_node(c, left, |n| n.a = FpuF32::ONE.0);
            }
        }
    }
    Ok(left)
}

/// `ParseNode* InputParser_ParseFunction2(InputParser* p, int op)` (0x324138): the `( a , b )` of
/// a two-argument function; two constants fold for ops 0x15 min, 0x14 max, 0x16 pow
/// (`exp(log(a) * b)`) and 0x17 atan2 (into `a`, `b` freed; any other op leaves `a` as it is),
/// else a binary node `{op, a, b}`. An error is reported and frees the operands parsed so far
/// (the second operand failing frees nothing, as the original). 0 after a failure. The token
/// and the nodes are typed.
pub fn input_parser_parse_function_2(c: &mut Cpu, p: u32, op: u32) -> R<u32> {
    if current_token(c, p) != TOK_OPEN {
        gcall(c, PARSER_ERROR, [p, MSG_FUNC_EXPECTED_LPAREN])?;
        return Ok(0);
    }
    call_next_token(c, p)?;
    let a = call_parse_conditional(c, p)?;
    if a == 0 {
        return Ok(0);
    }
    if current_token(c, p) != TOK_COMMA {
        gcall(c, PARSER_ERROR, [p, MSG_FUNC_EXPECTED_COMMA])?;
        crate::inputmap::call_free_node(c, p, a)?;
        return Ok(0);
    }
    call_next_token(c, p)?;
    let b = call_parse_conditional(c, p)?;
    if b == 0 {
        return Ok(0);
    }
    if current_token(c, p) != TOK_CLOSE {
        gcall(c, PARSER_ERROR, [p, MSG_FUNC_EXPECTED_RPAREN])?;
        crate::inputmap::call_free_node(c, p, a)?;
        crate::inputmap::call_free_node(c, p, b)?;
        return Ok(0);
    }
    call_next_token(c, p)?;
    if !is_const(c, a) || !is_const(c, b) {
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| {
            n.kind = op;
            n.a = a;
            n.b = b;
        });
        return Ok(new);
    }
    let av = FpuF32(node(c, a).a);
    let bv = FpuF32(node(c, b).a);
    let folded = match op {
        // `min.s`/`max.s` of (b, a).
        0x15 => Some(bv.min(av)),
        0x14 => Some(bv.max(av)),
        0x16 => {
            let log = fcall(c, LOGF, av)?;
            Some(fcall(c, EXPF, log * bv)?)
        }
        0x17 => Some(atan2_fold(c, av, bv)?),
        _ => None,
    };
    if let Some(v) = folded {
        with_node(c, a, |n| n.a = v.0);
    }
    crate::inputmap::call_free_node(c, p, b)?;
    Ok(a)
}

/// `atan2(a, b)` as `ParseFunction2` folds it: `atan(a / b)` moved into the half plane of `b`
/// (+pi when `b < 0` and `a > 0`, else -pi), +-pi/2 for `b == 0` (0 for `a == 0` too). The FPU
/// register the old body computed in (`f12`, seen by the next callee, which takes no float) is
/// not reproduced.
fn atan2_fold(c: &mut Cpu, a: FpuF32, b: FpuF32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if !b.eq_s(zero) {
        let t = fcall(c, MATH_ATAN, a.div(b))?;
        if !b.lt(zero) {
            return Ok(t);
        }
        if zero.lt(a) {
            Ok(t + gp_float(c, LIT2_PI))
        } else {
            Ok(t - gp_float(c, LIT2_PI_SUB))
        }
    } else if a.eq_s(zero) {
        Ok(a)
    } else if !zero.le(a) {
        Ok(gp_float(c, LIT2_HALF_PI_NEG))
    } else {
        Ok(gp_float(c, LIT2_HALF_PI))
    }
}

/// `ParseNode* InputParser_ParseFunction1(InputParser* p, int op)` (0x324398): the `( expr )` of a
/// one-argument function; a constant operand is folded in place for ops 0x18 atan, 0x19 sin,
/// 0x1a cos, 0x1b exp, 0x1c log, 0x1d floor, 0x1e ceil, 0x1f abs, 0x20 sqrt and 0x21 (wrap into
/// one period; any other op leaves the value), else a unary node `{op, a}`. 0 after a failure
/// (a missing `)` frees the operand). The token and the nodes are typed.
pub fn input_parser_parse_function_1(c: &mut Cpu, p: u32, op: u32) -> R<u32> {
    if current_token(c, p) != TOK_OPEN {
        gcall(c, PARSER_ERROR, [p, MSG_FUNC_EXPECTED_LPAREN])?;
        return Ok(0);
    }
    call_next_token(c, p)?;
    let a = call_parse_conditional(c, p)?;
    if a == 0 {
        return Ok(0);
    }
    if current_token(c, p) != TOK_CLOSE {
        gcall(c, PARSER_ERROR, [p, MSG_FUNC_EXPECTED_RPAREN])?;
        crate::inputmap::call_free_node(c, p, a)?;
        return Ok(0);
    }
    call_next_token(c, p)?;
    let n = node(c, a);
    if n.kind != PN_CONST {
        let new = crate::inputmap::call_alloc_node(c, p)?;
        with_node(c, new, |n| {
            n.kind = op;
            n.a = a;
        });
        return Ok(new);
    }
    let v = FpuF32(n.a);
    let folded = match op {
        0x18 => Some(fcall(c, MATH_ATAN, v)?),
        0x19 => Some(fcall(c, MATH_SIN, v)?),
        0x1a => Some(fcall(c, MATH_COS, v)?),
        0x1b => Some(fcall(c, EXPF, v)?),
        0x1c => Some(fcall(c, LOGF, v)?),
        0x1d => {
            let mut n = trunc(v);
            if v.lt(n) {
                n = n - FpuF32::ONE;
            }
            Some(n)
        }
        0x1e => {
            let mut n = trunc(v);
            if n.lt(v) {
                n = n + FpuF32::ONE;
            }
            Some(n)
        }
        0x1f => Some(v.abs()),
        0x20 => Some(v.sqrt()),
        0x21 => {
            // `v - floor(v / 2pi + 0.5) * 2pi`.
            let half = FpuF32(0x3f00_0000);
            let inv = gp_float(c, LIT1_INV_TWO_PI);
            let scaled = v * inv + half;
            let mut n = trunc(scaled);
            if scaled.lt(n) {
                n = n - FpuF32::ONE;
            }
            let two_pi = gp_float(c, LIT1_TWO_PI);
            Some(v - n * two_pi)
        }
        _ => None,
    };
    if let Some(r) = folded {
        with_node(c, a, |n| n.a = r.0);
    }
    Ok(a)
}

/// Give the temporary register `reg` back to the parser's pool (`FreeRegisters[count++] = reg`;
/// the register is written before the count, as the old body did).
fn emit_return_register(c: &mut Cpu, p: u32, reg: u32) {
    let count = pool_count(c, p);
    set_pool_register(c, p, count, reg);
    set_pool_count(c, p, count.wrapping_add(1));
}

/// Take the destination register from the pool when `*dst` is negative; fail (error reported) when
/// none is left.
fn emit_take_destination(c: &mut Cpu, p: u32, dst: u32) -> R<bool> {
    if (rd32(c, dst) as i32) >= 0 {
        return Ok(true);
    }
    pool_take(c, p, dst);
    if (rd32(c, dst) as i32) < 0 {
        gcall(c, PARSER_ERROR, [p, MSG_EMIT_NO_REGISTER])?;
        return Ok(false);
    }
    Ok(true)
}

/// `int InputParser_EmitBinaryOp(InputParser* p, ParseNode* node, int* dst, InputOp* code, int
/// cap, int op, int modifier)` (0x324ec8): compile both operands (`node+4`, `node+8`) with
/// `EmitNode` into their own result slots, return the slots that are temporaries (below 0x40) to
/// the pool (the right one first), pick the destination register (`*dst`, from the pool when
/// negative) and emit the word `op | dst << 6 | left << 12 | right << 22`. Returns the words
/// written (the operands' and one more), -1 after an error or when no word is left.
///
/// The node and the register pool are typed; the two result slots are lent guest memory (the
/// node emitter, still called by address, writes through them).
#[allow(clippy::too_many_arguments)]
pub fn input_parser_emit_binary_op(
    c: &mut Cpu,
    p: u32,
    at: u32,
    dst: u32,
    code: u32,
    cap: i32,
    op: u32,
    modifier: u32,
) -> R<i32> {
    // The two slots are lent to the emitter calls (they fill them) and read after both.
    let emitted = lend(c, 0x10, |c, slots| -> R<_> {
        let (left, right) = (slots, slots.wrapping_add(4));
        wr32(c, left, u32::MAX);
        let lnode = node(c, at).a;
        c.g[T0][0] = sx(cap as u32);
        c.g[T1][0] = sx(modifier);
        let n1 = gcall(c, EMIT_NODE, [p, lnode, left, code])? as i32;
        if n1 < 0 {
            return Ok(None);
        }
        let code2 = code.wrapping_add((n1 as u32) << 2);
        let cap2 = cap.wrapping_sub(n1);
        wr32(c, right, u32::MAX);
        let rnode = node(c, at).b;
        c.g[T0][0] = sx(cap2 as u32);
        c.g[T1][0] = sx(modifier);
        let n2 = gcall(c, EMIT_NODE, [p, rnode, right, code2])? as i32;
        if n2 < 0 {
            return Ok(None);
        }
        Ok(Some((n1, n2, rd32(c, left), rd32(c, right))))
    })?;
    let Some((n1, n2, lreg, rreg)) = emitted else {
        return Ok(-1);
    };
    let code3 = code
        .wrapping_add((n1 as u32) << 2)
        .wrapping_add((n2 as u32) << 2);
    let cap3 = cap.wrapping_sub(n1).wrapping_sub(n2);
    if rreg < 0x40 {
        emit_return_register(c, p, rreg);
    }
    if lreg < 0x40 {
        emit_return_register(c, p, lreg);
    }
    if !emit_take_destination(c, p, dst)? {
        return Ok(-1);
    }
    if cap3 <= 0 {
        gcall(c, PARSER_ERROR, [p, ERR_OUT_OF_SPACE])?;
        return Ok(-1);
    }
    // One read-modify-write of the instruction word (the old body stored the opcode first;
    // `dst` is a result slot, never a code word).
    let word = (op_word(c, code3) & !0x3f) | (op & 0x3f);
    let word = word & 0xffff_f03f;
    let word = word | ((rd32(c, dst) & 0x3f) << 6);
    let word = word & 0xffc0_0fff;
    let word = word | ((lreg & 0x3ff) << 12);
    let word = word & 0x003f_ffff;
    set_op_word(c, code3, word | (rreg << 22));
    Ok(n1.wrapping_add(n2).wrapping_add(1))
}

/// `int InputParser_EmitUnaryOp(InputParser* p, ParseNode* node, int* dst, InputOp* code, int
/// cap, int op, int modifier)` (0x3250d8): as the binary emitter for the one operand (`node+4`):
/// the word is `op | dst << 6 | operand << 12`. Returns the words written, -1 after an error.
/// The node and the register pool are typed; the operand's result slot is lent guest memory.
#[allow(clippy::too_many_arguments)]
pub fn input_parser_emit_unary_op(
    c: &mut Cpu,
    p: u32,
    at: u32,
    dst: u32,
    code: u32,
    cap: i32,
    op: u32,
    modifier: u32,
) -> R<i32> {
    // The slot is lent to the emitter (it fills it) and read once after it.
    let (n, reg) = lend(c, 0x10, |c, slot| -> R<_> {
        wr32(c, slot, u32::MAX);
        let operand = node(c, at).a;
        c.g[T0][0] = sx(cap as u32);
        c.g[T1][0] = sx(modifier);
        let n = gcall(c, EMIT_NODE, [p, operand, slot, code])? as i32;
        Ok((n, rd32(c, slot)))
    })?;
    if n < 0 {
        return Ok(-1);
    }
    let code2 = code.wrapping_add((n as u32) << 2);
    let cap2 = cap.wrapping_sub(n);
    if reg < 0x40 {
        emit_return_register(c, p, reg);
    }
    if !emit_take_destination(c, p, dst)? {
        return Ok(-1);
    }
    if cap2 <= 0 {
        gcall(c, PARSER_ERROR, [p, ERR_OUT_OF_SPACE])?;
        return Ok(-1);
    }
    // One read-modify-write of the instruction word (as the binary emitter).
    let word = (op_word(c, code2) & !0x3f) | (op & 0x3f);
    let word = word & 0xffff_f03f;
    let word = word | ((rd32(c, dst) & 0x3f) << 6);
    let word = word & 0xffc0_0fff;
    let word = word | ((reg & 0x3ff) << 12);
    set_op_word(c, code2, word & 0x003f_ffff);
    Ok(n.wrapping_add(1))
}

/// `void InputParser_ParseAll(InputParser* p)` (0x323098): the first token, then statements until
/// `CurrentToken` is 0 (the end of the input).
pub fn input_parser_parse_all(c: &mut Cpu, p: u32) -> R<()> {
    call_next_token(c, p)?;
    while read_parser(c, p, |h| h.current_token) != 0 {
        call_parse_statement(c, p)?;
    }
    Ok(())
}

/// Space, tab or carriage return.
fn pp_blank(ch: u32) -> bool {
    ch == 0x20 || ch == 9 || ch == 0xd
}

/// `[A-Za-z]`.
fn pp_alpha(ch: u32) -> bool {
    ch.wrapping_sub(0x61) < 26 || ch.wrapping_sub(0x41) < 26
}

/// The current character as `lb` leaves it (the byte, sign-extended): what the original hands
/// to `InputPreproc_Write`.
fn pp_current_byte(c: &mut Cpu, p: u32) -> u32 {
    c.lb(p.wrapping_add(PP_CHAR)) as u32
}

/// `bool InputPreproc_ProcessText(InputPreproc* p, Cursor* cur, a2, a3)` (0x326150): copy one source
/// line to the output. Leading blanks are written through; `#` starts a directive, `//` a line
/// comment, `/*` a block comment (each handled by its own function); any other character copies
/// the rest of the line (counting the line at its newline). True while the current character
/// is not the end of the input.
pub fn input_preproc_process_text(c: &mut Cpu, p: u32, cur: u32, a2: u32, a3: u32) -> R<bool> {
    while pp_blank(rd32(c, p + PP_CHAR)) {
        let ch = pp_current_byte(c, p);
        call_preproc_write(c, p, ch)?;
        call_preproc_next_char(c, p, cur)?;
        if (rd32(c, p + PP_CHAR) as i32) < 0 {
            return Ok(false);
        }
    }
    let ch = rd32(c, p + PP_CHAR);
    let alive = |c: &mut Cpu| (rd32(c, p + PP_CHAR) as i32) >= 0;
    if ch == b'#' as u32 {
        call_preproc_next_char(c, p, cur)?;
        call_directive(c, p, cur, a2, a3)?;
        return Ok(alive(c));
    }
    if ch == b'/' as u32 {
        call_preproc_next_char(c, p, cur)?;
        let next = rd32(c, p + PP_CHAR);
        if next == b'/' as u32 {
            call_preproc_skip_line_comment(c, p, cur, a2, a3)?;
            return Ok(alive(c));
        }
        if next == b'*' as u32 {
            call_preproc_next_char(c, p, cur)?;
            call_skip_block_comment(c, p, cur, a2, a3)?;
            return Ok(alive(c));
        }
        call_preproc_write(c, p, b'/' as u32)?;
    }
    loop {
        if (rd32(c, p + PP_CHAR) as i32) < 0 {
            return Ok(false);
        }
        let ch = pp_current_byte(c, p);
        call_preproc_write(c, p, ch)?;
        if rd32(c, p + PP_CHAR) != NEWLINE {
            call_preproc_next_char(c, p, cur)?;
            continue;
        }
        let line = rd32(c, cur + CUR_LINE).wrapping_add(1);
        wr32(c, cur + CUR_LINE, line);
        call_preproc_next_char(c, p, cur)?;
        return Ok(alive(c));
    }
}

/// `void InputPreproc_ProcessFile(InputPreproc* p, const char* path, const char* name)`
/// (0x326078): load the file `path` + `name` (formatted `"%s%s"` into a work buffer), start its
/// stream (`{base, size, cur, line = 1}`), read the first character, write the line marker,
/// preprocess it line by line and free the loaded data.
pub fn input_preproc_process_file(c: &mut Cpu, p: u32, path: u32, name: u32) -> R<()> {
    lend(c, 0xb0, |c, buf| {
        let stream = buf.wrapping_add(0xa0);
        gcall(c, SPRINTF, [buf, FMT_S_S, path, name])?;
        let data = gcall(c, EAFILE_LOAD, [buf, stream.wrapping_add(4), 0])?;
        wr32(c, stream.wrapping_add(8), data);
        wr32(c, stream.wrapping_add(0xc), 1);
        wr32(c, stream, data);
        call_preproc_next_char(c, p, stream)?;
        let line = rd32(c, stream.wrapping_add(0xc));
        call_preproc_emit_line_marker(c, p, line, buf)?;
        while call_process_text(c, p, stream, path, name)? != 0 {}
        let base = rd32(c, stream);
        if base != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, base)?;
        }
        Ok(())
    })
}

/// Report a preprocessor error through the (empty) stub: `stub(p, cur, path, name, msg)`.
fn directive_error(c: &mut Cpu, _p: u32, _cur: u32, _path: u32, _name: u32, msg: u32) -> R<()> {
    c.g[T0][0] = sx(msg);
    call_empty_stub(c)?;
    Ok(())
}

/// A malformed include: report it and skip the rest of the line.
fn directive_skip(c: &mut Cpu, p: u32, cur: u32, path: u32, name: u32, msg: u32) -> R<()> {
    directive_error(c, p, cur, path, name, msg)?;
    call_preproc_skip_line(c, p, cur)?;
    Ok(())
}

/// `void InputPreproc_Directive(InputPreproc* p, Cursor* cur, const char* path, const char* name)`
/// (0x3266e8): a `#` directive (the `#` is consumed). Only `include "file"` is known: the file
/// name (copied unchecked into a 160-byte buffer) is processed relative to `path`, then the line
/// marker of the including file (`path` + `name`) is written back. Anything else is reported
/// and the line skipped; the end of the input right after `#` is reported without a skip.
pub fn input_preproc_directive(c: &mut Cpu, p: u32, cur: u32, path: u32, fname: u32) -> R<()> {
    lend(c, 0x150, |c, buf| {
        let word = buf;
        let name = buf.wrapping_add(0x10);
        let marker = buf.wrapping_add(0xb0);
        while pp_blank(rd32(c, p + PP_CHAR)) {
            call_preproc_next_char(c, p, cur)?;
        }
        if (rd32(c, p + PP_CHAR) as i32) <= 0 {
            return directive_error(c, p, cur, path, fname, MSG_DIRECTIVE_EOF);
        }
        // The directive word: up to 15 letters.
        let mut w = word;
        while pp_alpha(rd32(c, p + PP_CHAR)) {
            let b = c.lbu(p.wrapping_add(PP_CHAR));
            c.sb(w, b);
            call_preproc_next_char(c, p, cur)?;
            w = w.wrapping_add(1);
            if (w.wrapping_sub(word) as i32) >= 15 {
                break;
            }
        }
        c.sb(w, 0);
        if ssx3_game_libc::mem::call_strcmp(c, word, STR_INCLUDE)? != 0 {
            return directive_skip(c, p, cur, path, fname, MSG_DIRECTIVE_UNKNOWN);
        }
        while pp_blank(rd32(c, p + PP_CHAR)) {
            call_preproc_next_char(c, p, cur)?;
        }
        if rd32(c, p + PP_CHAR) != b'"' as u32 {
            return directive_skip(c, p, cur, path, fname, MSG_DIRECTIVE_INCLUDE);
        }
        call_preproc_next_char(c, p, cur)?;
        // The file name up to the closing quote (not across a newline or the end of the input).
        let mut n: u32 = 0;
        while rd32(c, p + PP_CHAR) != b'"' as u32 {
            let ch = rd32(c, p + PP_CHAR);
            if (ch as i32) < 0 || ch == NEWLINE {
                return directive_skip(c, p, cur, path, fname, MSG_DIRECTIVE_INCLUDE);
            }
            let b = c.lbu(p.wrapping_add(PP_CHAR));
            c.sb(name.wrapping_add(n), b);
            n = n.wrapping_add(1);
            call_preproc_next_char(c, p, cur)?;
        }
        c.sb(name.wrapping_add(n), 0);
        call_preproc_next_char(c, p, cur)?;
        while pp_blank(rd32(c, p + PP_CHAR)) {
            call_preproc_next_char(c, p, cur)?;
        }
        let ch = rd32(c, p + PP_CHAR);
        if (ch as i32) >= 0 && ch != NEWLINE {
            return directive_skip(c, p, cur, path, fname, MSG_DIRECTIVE_INCLUDE);
        }
        if ch == NEWLINE {
            let line = rd32(c, cur + CUR_LINE).wrapping_add(1);
            wr32(c, cur + CUR_LINE, line);
        }
        call_process_file(c, p, path, name)?;
        gcall(c, SPRINTF, [marker, FMT_S_S, path, fname])?;
        let line = rd32(c, cur + CUR_LINE);
        call_preproc_emit_line_marker(c, p, line, marker)?;
        call_preproc_next_char(c, p, cur)?;
        Ok(())
    })
}

/// `void InputPreproc_SkipBlockComment(InputPreproc* p, Cursor* cur, a2, a3)` (0x3264b0): skip a
/// `/* ... */` comment whose opening has been consumed. A newline is written through (and counted
/// in `cur`'s line, and a comment with a newline writes nothing for its end); the closing `*/`
/// ends it, writing one space when no newline was seen. The end of the input first is reported
/// through the stub.
pub fn input_preproc_skip_block_comment(
    c: &mut Cpu,
    p: u32,
    cur: u32,
    _a2: u32,
    _a3: u32,
) -> R<()> {
    let mut single = true;
    let mut ch = rd32(c, p + PP_CHAR);
    loop {
        if ch == NEWLINE {
            let line = rd32(c, cur + CUR_LINE).wrapping_add(1);
            single = false;
            wr32(c, cur + CUR_LINE, line);
            let byte = pp_current_byte(c, p);
            call_preproc_write(c, p, byte)?;
        } else if ch == b'*' as u32 {
            call_preproc_next_char(c, p, cur)?;
            ch = rd32(c, p + PP_CHAR);
            if ch != b'/' as u32 {
                continue;
            }
            call_preproc_next_char(c, p, cur)?;
            if single {
                call_preproc_write(c, p, 0x20)?;
            }
            return Ok(());
        } else if (ch as i32) < 0 {
            c.g[T0][0] = sx(EOF_MESSAGE);
            call_empty_stub(c)?;
            return Ok(());
        }
        call_preproc_next_char(c, p, cur)?;
        ch = rd32(c, p + PP_CHAR);
    }
}

/// `void InputPreproc_EmptyStub(void)` (0x326a20): does nothing (the error report, compiled out).
pub fn input_preproc_empty_stub() {}

/// `char* InputPreproc_Run(InputPreproc* p, const char* path, int* size)` (0x325f48): reset the
/// preprocessor (length 0, capacity 0x800, a fresh 0x800-byte output buffer), split `path` at its
/// last `/` into the directory (empty without one) and the file name, run `ProcessFile` over
/// them, copy the output to a buffer of exactly its length, free the work buffer, store the length
/// in `*size` and return the copy.
pub fn input_preproc_run(c: &mut Cpu, p: u32, path: u32, size_out: u32) -> R<u32> {
    wr32(c, p + PP_LEN, 0);
    wr32(c, p + PP_CAP, 0x800);
    let work = ssx3_game_mem::allocate::call_operator_new_named_a(c, 0x800, PP_TAG, 0, 0)?;
    wr32(c, p + PP_BUF, work);
    lend(c, 0x100, |c, buf| -> R<()> {
        let file = buf.wrapping_add(0x80);
        let slash = gcall(c, STRRCHR, [path, b'/' as u32])?;
        let after = slash.wrapping_add(1);
        if slash != 0 {
            let dir_len = after.wrapping_sub(path);
            gcall(c, STRNCPY, [buf, path, dir_len])?;
            c.sb(buf.wrapping_add(dir_len), 0);
            ssx3_game_libc::mem::call_strcpy(c, file, after)?;
        } else {
            c.sb(buf, 0);
            ssx3_game_libc::mem::call_strcpy(c, file, path)?;
        }
        call_process_file(c, p, buf, file)?;
        Ok(())
    })?;
    let len = rd32(c, p + PP_LEN);
    let copy = ssx3_game_mem::allocate::call_operator_new_named_a(c, len, path, 0x100, 0)?;
    let work = rd32(c, p + PP_BUF);
    let len = rd32(c, p + PP_LEN);
    ssx3_game_lib::memory::call_memcpy_a(c, copy, work, len)?;
    let work = rd32(c, p + PP_BUF);
    if work != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, work)?;
    }
    let len = rd32(c, p + PP_LEN);
    wr32(c, size_out, len);
    Ok(copy)
}

/// `void PadQueue_StopAllActuators(PadQueue* q)` (0x326ae0): stop the actuators of every pad
/// device of the queue (the count, re-read after each call, at `+0x2ee8`; the device pointers
/// from `+0x2eec`).
pub fn pad_queue_stop_all_actuators(c: &mut Cpu, q: u32) -> R<()> {
    let mut i: u32 = 0;
    loop {
        let count = rd32(c, q + PQ_PADS_LEN) as i32;
        if (i as i32) >= count {
            return Ok(());
        }
        let device = rd32(c, q + PQ_PADS + 4 * i);
        call_pad_device_stop_actuators(c, device)?;
        i += 1;
    }
}

/// `int PadDevice_GetNumActuators(PadDevice*)` (0x327800): no actuators.
pub fn pad_device_get_num_actuators() -> u32 {
    0
}

/// `void PadDevice_SetActuator(PadDevice*, int, float)` (0x327808): ignored.
pub fn pad_device_set_actuator() {}

/// `int PS2Pad_GetNumActuators(PS2Pad*)` (0x327738): two (small and big motor).
pub fn ps2_pad_get_num_actuators() -> u32 {
    2
}

// --- Adapters (third list). ------------------------------------------------------------------------

fn a_parse_conditional(c: &mut Cpu) {
    adapt(c, e_parse_conditional)
}

fn e_parse_conditional(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_conditional(c, a.w(0))?))
}

fn a_parse_logical_or(c: &mut Cpu) {
    adapt(c, e_parse_logical_or)
}

fn e_parse_logical_or(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_logical_or(c, a.w(0))?))
}

fn a_parse_logical_and(c: &mut Cpu) {
    adapt(c, e_parse_logical_and)
}

fn e_parse_logical_and(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_logical_and(c, a.w(0))?))
}

fn a_parse_function_2(c: &mut Cpu) {
    adapt(c, e_parse_function_2)
}

fn e_parse_function_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_function_2(c, a.w(0), a.w(1))?))
}

fn a_parse_function_1(c: &mut Cpu) {
    adapt(c, e_parse_function_1)
}

fn e_parse_function_1(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_parser_parse_function_1(c, a.w(0), a.w(1))?))
}

fn a_emit_binary_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_parser_emit_binary_op(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4) as i32,
        arg(c, 5),
        arg(c, 6),
    )
    .map(|v| v as u32);
    done(c, ra, r);
}

fn a_emit_unary_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_parser_emit_unary_op(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4) as i32,
        arg(c, 5),
        arg(c, 6),
    )
    .map(|v| v as u32);
    done(c, ra, r);
}

fn a_parse_all(c: &mut Cpu) {
    adapt(c, e_parse_all)
}

fn e_parse_all(c: &mut Cpu, a: &Args) -> Done {
    input_parser_parse_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        input_preproc_process_text(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)).map(|b| b as u32);
    done(c, ra, r);
}

fn a_process_file(c: &mut Cpu) {
    adapt(c, e_process_file)
}

fn e_process_file(c: &mut Cpu, a: &Args) -> Done {
    input_preproc_process_file(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_directive(c: &mut Cpu) {
    adapt(c, e_directive)
}

fn e_directive(c: &mut Cpu, a: &Args) -> Done {
    input_preproc_directive(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_skip_block_comment(c: &mut Cpu) {
    adapt(c, e_skip_block_comment)
}

fn e_skip_block_comment(c: &mut Cpu, a: &Args) -> Done {
    input_preproc_skip_block_comment(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_empty_stub(c: &mut Cpu) {
    input_preproc_empty_stub();
    ret(c);
}

fn a_run(c: &mut Cpu) {
    adapt(c, e_run)
}

fn e_run(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_preproc_run(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_stop_all_actuators(c: &mut Cpu) {
    adapt(c, e_stop_all_actuators)
}

fn e_stop_all_actuators(c: &mut Cpu, a: &Args) -> Done {
    pad_queue_stop_all_actuators(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_num_actuators(c: &mut Cpu) {
    adapt(c, e_get_num_actuators)
}

fn e_get_num_actuators(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, pad_device_get_num_actuators());
    Ok(Out::VOID)
}

fn a_set_actuator(c: &mut Cpu) {
    pad_device_set_actuator();
    ret(c);
}

fn a_ps2_pad_get_num_actuators(c: &mut Cpu) {
    adapt(c, e_ps2_pad_get_num_actuators)
}

fn e_ps2_pad_get_num_actuators(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, ps2_pad_get_num_actuators());
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// InputParser_FindIdentifier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_identifier(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321a40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_identifier)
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
        let ra = c.g[RA][0];
        let r = find_identifier(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_NextToken called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_token(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321af0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_next_token)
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
        let ra = c.g[RA][0];
        let r = input_parser_next_token(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00323098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_all)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_all(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseStatement called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_statement(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003230e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_statement)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_statement(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseConditional called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_conditional(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00323268;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_conditional)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_conditional(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseLogicalOr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_logical_or(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003233b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_logical_or)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_logical_or(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseLogicalAnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_logical_and(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00323540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_logical_and)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_logical_and(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseComparison called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_comparison(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003236d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_comparison)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_comparison(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseAdditive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_additive(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00323900;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_additive)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_additive(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ParseUnary called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_unary(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00323bd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_unary)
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
        let ra = c.g[RA][0];
        let r = input_parser_parse_unary(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_ProcessFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_file)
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
        let ra = c.g[RA][0];
        let r = input_preproc_process_file(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_ProcessText called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_text(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326150;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_text)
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
        let ra = c.g[RA][0];
        let r = input_preproc_process_text(c, x0, x1, x2, x3).map(|b| b as u32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_WriteString called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_preproc_write_string(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326308;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_preproc_write_string)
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
        let ra = c.g[RA][0];
        let r = preproc_write_string(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_Write called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_preproc_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326360;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_preproc_write)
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
        let ra = c.g[RA][0];
        let r = preproc_write(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_EmitLineMarker called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_preproc_emit_line_marker(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326430;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_preproc_emit_line_marker)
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
        let ra = c.g[RA][0];
        let r = preproc_emit_line_marker(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_NextChar called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_preproc_next_char(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326478;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_preproc_next_char)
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
        let v = preproc_next_char(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_SkipLine called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_preproc_skip_line(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_preproc_skip_line)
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
        let ra = c.g[RA][0];
        let r = preproc_skip_line(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_Directive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_directive(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003266e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_directive)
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
        let ra = c.g[RA][0];
        let r = input_preproc_directive(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PadQueue_StopAllActuators called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_all_actuators(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326ae0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_all_actuators)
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
        let ra = c.g[RA][0];
        let r = pad_queue_stop_all_actuators(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2Pad_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_pad_create(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326d60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_pad_create)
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
        let ra = c.g[RA][0];
        let r = ps2_pad_create(c, x0, x1 as i32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2Pad_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_pad_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326df0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_pad_ctor)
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
        let ra = c.g[RA][0];
        let r = ps2_pad_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AIFwdDiffCache_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_fwd_diff_cache_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00327828;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_fwd_diff_cache_dtor)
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
        let ra = c.g[RA][0];
        let r = ai_fwd_diff_cache_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// scePadRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_pad_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ffa58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_pad_read)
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
        let ra = c.g[RA][0];
        let r = sce_pad_read(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// scePadGetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_pad_get_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ffbc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_pad_get_state)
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
        let ra = c.g[RA][0];
        let r = sce_pad_get_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_SkipBlockComment called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_skip_block_comment(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003264b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_skip_block_comment)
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
        let ra = c.g[RA][0];
        let r = input_preproc_skip_block_comment(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_SkipLineComment called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_preproc_skip_line_comment(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003265c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_preproc_skip_line_comment)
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
        let ra = c.g[RA][0];
        let r = preproc_skip_line_comment(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PadDevice_StopActuators called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pad_device_stop_actuators(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326cf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pad_device_stop_actuators)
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
        let ra = c.g[RA][0];
        let r = pad_device_stop_actuators(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_LookupModifier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lookup_modifier(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003217d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lookup_modifier)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = lookup_modifier(c, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_LookupBuiltinName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lookup_builtin_name(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321880;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lookup_builtin_name)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = input_parser_lookup_builtin_name(c, x1).map(|v| v as u32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_BuiltinOperand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_builtin_operand(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321ad0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_builtin_operand)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, builtin_operand(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_PadChannelOperand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pad_channel_operand(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321ad8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pad_channel_operand)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, pad_channel_operand(x1, x2));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_CompileIdentifier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_compile_identifier(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003245a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_compile_identifier)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = compile_identifier(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_EmitNode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_emit_node(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00324678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_emit_node)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = input_parser_emit_node(c, x0, x1, x2, x3, x4 as i32, x5).map(|v| v as u32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPreproc_EmptyStub called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_empty_stub(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00326a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_empty_stub)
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
        input_preproc_empty_stub();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0032_17d0, a_lookup_modifier, "InputParser_LookupModifier"),
    (0x0032_1a40, a_find_identifier, "InputParser_FindIdentifier"),
    (0x0032_1ad0, a_builtin_operand, "InputParser_BuiltinOperand"),
    (
        0x0032_1ad8,
        a_pad_channel_operand,
        "InputParser_PadChannelOperand",
    ),
    (
        0x0032_45a8,
        a_compile_identifier,
        "InputParser_CompileIdentifier",
    ),
    (0x0032_5250, a_vm_init, "InputVM_Init"),
    (0x0032_5260, a_vm_read_operand, "InputVM_ReadOperand"),
    (0x0032_52e8, a_vm_get_reg_ptr, "InputVM_GetRegPtr"),
    (0x0032_5430, a_vm_read_builtin, "InputVM_ReadBuiltin"),
    (0x0032_5450, a_vm_execute, "InputVM_Execute"),
    (
        0x0032_6308,
        a_preproc_write_string,
        "InputPreproc_WriteString",
    ),
    (0x0032_6360, a_preproc_write, "InputPreproc_Write"),
    (
        0x0032_6430,
        a_preproc_emit_line_marker,
        "InputPreproc_EmitLineMarker",
    ),
    (0x0032_6478, a_preproc_next_char, "InputPreproc_NextChar"),
    (
        0x0032_65c0,
        a_preproc_skip_line_comment,
        "InputPreproc_SkipLineComment",
    ),
    (0x0032_6678, a_preproc_skip_line, "InputPreproc_SkipLine"),
    (0x0032_6a28, a_pad_queue_init, "PadQueue_Init"),
    (0x0032_6a68, a_pad_queue_shutdown, "PadQueue_Shutdown"),
    (0x0032_6c60, a_pad_queue_flush, "PadQueue_Flush"),
    (
        0x0032_6cf0,
        a_pad_device_stop_actuators,
        "PadDevice_StopActuators",
    ),
    (0x0032_6d60, a_ps2_pad_create, "PS2Pad_Create"),
    (0x0032_6df0, a_ps2_pad_ctor, "PS2Pad_ctor"),
    (0x0032_6e50, a_ps2_pad_dtor, "PS2Pad_dtor"),
    (0x0032_7740, a_ps2pad_set_actuator, "PS2Pad_SetActuator"),
    (0x0032_77d0, a_pad_device_dtor, "PadDevice_dtor"),
    (0x0032_7810, a_ai_fwd_diff_cache_ctor, "AIFwdDiffCache_ctor"),
    (0x0032_7828, a_ai_fwd_diff_cache_dtor, "AIFwdDiffCache_dtor"),
    (0x0032_6eb0, a_ps2_pad_update, "PS2Pad_Update"),
    (
        0x0032_52f8,
        a_input_vm_read_pad_channel,
        "InputVM_ReadPadChannel",
    ),
    (0x0032_6b88, a_pad_queue_poll, "PadQueue_Poll"),
    (0x003f_fa58, a_sce_pad_read, "scePadRead"),
    (0x003f_fbc0, a_sce_pad_get_state, "scePadGetState"),
    (
        0x0032_1880,
        a_lookup_builtin_name,
        "InputParser_LookupBuiltinName",
    ),
    (0x0032_1af0, a_next_token, "InputParser_NextToken"),
    (
        0x0032_36d8,
        a_parse_comparison,
        "InputParser_ParseComparison",
    ),
    (0x0032_3900, a_parse_additive, "InputParser_ParseAdditive"),
    (
        0x0032_3a68,
        a_parse_multiplicative,
        "InputParser_ParseMultiplicative",
    ),
    (0x0032_3bd8, a_parse_unary, "InputParser_ParseUnary"),
    (0x0032_4678, a_emit_node, "InputParser_EmitNode"),
    (0x0032_30e0, a_parse_statement, "InputParser_ParseStatement"),
    (
        0x0032_3268,
        a_parse_conditional,
        "InputParser_ParseConditional",
    ),
    (
        0x0032_33b8,
        a_parse_logical_or,
        "InputParser_ParseLogicalOr",
    ),
    (
        0x0032_3540,
        a_parse_logical_and,
        "InputParser_ParseLogicalAnd",
    ),
    (
        0x0032_4138,
        a_parse_function_2,
        "InputParser_ParseFunction2",
    ),
    (
        0x0032_4398,
        a_parse_function_1,
        "InputParser_ParseFunction1",
    ),
    (0x0032_4ec8, a_emit_binary_op, "InputParser_EmitBinaryOp"),
    (0x0032_50d8, a_emit_unary_op, "InputParser_EmitUnaryOp"),
    (0x0032_3098, a_parse_all, "InputParser_ParseAll"),
    (0x0032_6150, a_process_text, "InputPreproc_ProcessText"),
    (0x0032_6078, a_process_file, "InputPreproc_ProcessFile"),
    (0x0032_66e8, a_directive, "InputPreproc_Directive"),
    (
        0x0032_64b0,
        a_skip_block_comment,
        "InputPreproc_SkipBlockComment",
    ),
    (0x0032_6a20, a_empty_stub, "InputPreproc_EmptyStub"),
    (0x0032_5f48, a_run, "InputPreproc_Run"),
    (
        0x0032_6ae0,
        a_stop_all_actuators,
        "PadQueue_StopAllActuators",
    ),
    (
        0x0032_7800,
        a_get_num_actuators,
        "PadDevice_GetNumActuators",
    ),
    (0x0032_7808, a_set_actuator, "PadDevice_SetActuator"),
    (
        0x0032_7738,
        a_ps2_pad_get_num_actuators,
        "PS2Pad_GetNumActuators",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, store32};
    use crate::vmdata::{InputParser, adopt_opcodes, adopt_parser};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0` / `f0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate word of this file's fakes (armed by `arm`) and its magic; unique to this file.
    const GATE: u32 = DATA + 0x3_f000;
    const MAGIC: u32 = 0x1a9a_5e01;
    /// The answers of the fakes: `operator new`, `PS2Pad_Create`, the node emitter's word
    /// counts (by call index), the string `sprintf` writes.
    const NEW_ANSWER: u32 = GATE + 0x4;
    const CREATE_ANSWER: u32 = GATE + 0x8;
    const COMPILE_N: u32 = GATE + 0xc;
    const COMPILE_SCRIPT: u32 = GATE + 0x20;
    const SPRINTF_TEXT: u32 = GATE + 0x100;
    /// The stop-actuators count (answered by the map).
    const ACT_COUNT: u32 = GATE + 0x10;
    /// The fixtures' objects. The lookups' parser is a block of its own (`InputParser::SIZE`
    /// bytes), clear of the other fixtures' data.
    const PARSER: u32 = DATA + 0x2_1000;
    const VM: u32 = DATA + 0x100;
    const CODE: u32 = DATA + 0x400;
    const PP: u32 = DATA + 0x200;
    const CUR: u32 = DATA + 0x220;
    const TEXT: u32 = DATA + 0x300;
    const BUF: u32 = DATA + 0x4000;
    const NEWMEM: u32 = DATA + 0x8000;
    const OUT: u32 = DATA + 0xc000;
    /// A code buffer block of the compile test (its output pointer is `+0x40` in it).
    const TEMP_CODE: u32 = DATA + 0x2_0000;
    const QUEUE: u32 = DATA + 0x10000;
    const VTABLE: u32 = DATA + 0x2000;
    const DEVICE: u32 = DATA + 0x2100;
    const NAME: u32 = DATA + 0x2200;
    /// The vtable's fake targets (no table entry: the machine's `miss` hook answers).
    const FAKE_DTOR: u32 = fakes::FAKE + 0x20;
    const FAKE_COUNT: u32 = fakes::FAKE + 0x30;
    const FAKE_SET: u32 = fakes::FAKE + 0x40;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_str(c: &mut Cpu, a: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(a + i as u32, b);
        }
        c.bus.write8(a + s.len() as u32, 0);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick_of(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros, negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 14] = [
            0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 0.001, 100.0, -77.25, 127.0, 2.0, -2.5, 6.25,
            1.5707964,
        ];
        if r.next_u32() % 9 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 14) as usize].to_bits()
        }
    }

    fn run_with(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1a9a_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_with(typed, entry, seeds, fakes::kernel_map, fix)
    }

    /// A code buffer at `start` (`len` bytes, a noted block so the code helpers find it), adopted
    /// as typed `OpCodes` on even seeds. Called after every raw fixture write into it.
    fn code_block(c: &mut Cpu, start: u32, len: u32, seed: u32) {
        c.note_block(start, len);
        if seed % 2 == 0 {
            adopt_opcodes(c, start);
        }
    }

    /// A parser at `p` (a noted block, so the typed parts find it), adopted as typed
    /// (`adopt_parser`) when `adopt`. Called after every raw fixture write into it.
    fn parser_block(c: &mut Cpu, p: u32, adopt: bool) {
        c.note_block(p, InputParser::SIZE);
        if adopt {
            adopt_parser(c, p);
        }
    }

    /// `tolower` (the old `strcasecmp`/`strncasecmp` bodies call it).
    const TOLOWER: u32 = 0x0041_ea18;

    /// The string calls the typed side makes natively (`strcasecmp`, `strncasecmp` and the
    /// `tolower` they call, `strcpy`): not compared (their effects stay in the RAM diff).
    fn str_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            STRCASECMP | STRNCASECMP | TOLOWER | STRCPY => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// The old VM bodies call each other by address; the native VM reads its operands itself.
    fn vm_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            VM_READ_OPERAND | VM_GET_REG_PTR | VM_READ_BUILTIN | VM_READ_PAD_CHANNEL => {
                Map::Drop(0)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(NEW_ANSWER);
        answer(c, v);
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CREATE_ANSWER);
        answer(c, v);
    }

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    /// The node emitter: the word counts of the script, by call index.
    fn fake_emit(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(COMPILE_N);
        c.bus.write32(COMPILE_N, n + 1);
        let v = c.bus.read32(COMPILE_SCRIPT + 4 * (n % 4));
        answer(c, v);
    }

    /// `sprintf`: writes the fixture's text into the buffer (`a0`).
    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let dst = c.g[A0][0] as u32;
        let mut i = 0;
        loop {
            let b = c.bus.read8(SPRINTF_TEXT + i);
            c.bus.write8(dst + i, b);
            if b == 0 {
                break;
            }
            i += 1;
        }
        answer(c, i);
    }

    /// Math fakes: `f0 = f12 ^ constant`.
    fn fake_atan(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12] ^ 0x11111111;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12] ^ 0x22222222;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12] ^ 0x4444444;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_logf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12] ^ 0x5555555;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_expf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12] ^ 0x6666666;
        c.pc = c.g[RA][0] as u32;
    }

    /// The maths callees as fakes answering `f0` from `f12` (no nested soft-float calls).
    fn arm_math(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 5] = [
            (0x0031_c228, fake_atan),
            (0x0031_bf60, fake_sin),
            (0x0031_c040, fake_cos),
            (0x0040_da10, fake_logf),
            (0x0040_d758, fake_expf),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 6] = [
            (0x0031_7e30, fake_new),
            (0x0031_7e98, fake_free),
            (0x0032_6d60, fake_create),
            (0x0032_1500, fake_error),
            (0x0032_4678, fake_emit),
            (0x0041_7828, fake_sprintf),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    // --- Parser lookups. ----------------------------------------------------------------------------

    /// Each of the five names (the first four give 0..3, the fifth 4), in other letter case, and
    /// names that are none of them (6).
    #[test]
    fn lookup_modifier_boundary() {
        store_v0!(t, a_lookup_modifier);
        run_with(t, 0x0032_17d0, SEEDS, str_map, &|c, r, _| {
            elf_image(c);
            let name = match r.next_u32() % 4 {
                0 | 1 => MODIFIER_NAMES[r.next_u32() as usize % 5],
                2 => {
                    // The same name, upper-cased.
                    let src = MODIFIER_NAMES[r.next_u32() as usize % 5];
                    let mut i = 0;
                    loop {
                        let b = c.bus.read8(src + i);
                        c.bus.write8(NAME + i, b.to_ascii_uppercase());
                        if b == 0 {
                            break;
                        }
                        i += 1;
                    }
                    NAME
                }
                _ => {
                    put_str(c, NAME, ["zzz", "", "Jump2"][r.next_u32() as usize % 3]);
                    NAME
                }
            };
            let junk = r.next_u32();
            args(c, &[junk, name]);
        });
    }

    /// The parser's identifiers (four names, a count) and the name looked up: in a string of its
    /// own or in the parser's token text. The parser is adopted on half the seeds (`adopt`).
    fn parser_fixture(c: &mut Cpu, r: &mut Rng, adopt: bool) -> u32 {
        const NAMES: [&str; 4] = ["jump", "Grind", "spin", "tuck"];
        let count = pick_of(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
        put32(c, PARSER + PARSER_BLOCK + PARSER_COUNT, count);
        for i in 0..4u32 {
            let e = PARSER + PARSER_ENTRIES + i * ENTRY_SIZE;
            put_str(c, e, NAMES[i as usize]);
            let v = r.next_u32();
            put32(c, e + ENTRY_VALUE, v);
        }
        let name = ["JUMP", "grind", "SPIN", "tuck", "nope"][r.next_u32() as usize % 5];
        let at = if r.next_u32() % 2 == 0 {
            NAME
        } else {
            PARSER + P_TEXT
        };
        put_str(c, at, name);
        parser_block(c, PARSER, adopt);
        at
    }

    /// No, negative and positive counts; a hit at each entry (in other letter case), no hit; the
    /// name in a string of its own or in the token text; typed and raw parsers.
    #[test]
    fn find_identifier_boundary() {
        store_v0!(t, a_find_identifier);
        run_with(t, 0x0032_1a40, SEEDS, str_map, &|c, r, seed| {
            elf_image(c);
            let name = parser_fixture(c, r, seed % 2 == 0);
            args(c, &[PARSER, name]);
        });
    }

    #[test]
    fn builtin_operand_boundary() {
        store_v0!(t, a_builtin_operand);
        run(t, 0x0032_1ad0, 40, &|c, r, _| {
            let (a, b) = (r.next_u32(), r.next_u32());
            args(c, &[a, b]);
        });
    }

    #[test]
    fn pad_channel_operand_boundary() {
        store_v0!(t, a_pad_channel_operand);
        run(t, 0x0032_1ad8, 60, &|c, r, _| {
            let (a, b, d) = (
                r.next_u32(),
                pick_of(r, &[0, 1, 5, 0xffff_ffff]),
                r.next_u32(),
            );
            args(c, &[a, b, d]);
        });
    }

    /// An unknown name (the error, -1); a known one whose words fit, fill the room exactly
    /// (error) or are more than the room (error); counts 0..4.
    #[test]
    fn compile_identifier_boundary() {
        store_v0!(t, a_compile_identifier);
        run_with(t, 0x0032_45a8, 400, str_map, &|c, r, seed| {
            elf_image(c);
            arm(c);
            let name = parser_fixture(c, r, (seed >> 1) % 2 == 0);
            for i in 0..4 {
                let v = pick_of(r, &[0, 1, 2, 3, 4]);
                put32(c, COMPILE_SCRIPT + 4 * i, v);
            }
            let room = pick_of(r, &[0, 1, 2, 3, 5, 8, 0xffff_ffff]);
            let ctx = r.next_u32();
            code_block(c, TEMP_CODE, 0x100, seed);
            args(c, &[PARSER, name, TEMP_CODE + 0x40, room, ctx]);
        });
    }

    // --- The VM. ----------------------------------------------------------------------------------

    #[test]
    fn vm_init_boundary() {
        store_v0!(t, a_vm_init);
        run(t, 0x0032_5250, 40, &|c, r, _| {
            let v = r.next_u32();
            put32(c, VM, v);
            args(c, &[VM]);
        });
    }

    #[test]
    fn vm_get_reg_ptr_boundary() {
        store_v0!(t, a_vm_get_reg_ptr);
        run(t, 0x0032_52e8, 60, &|c, r, _| {
            let (a, b) = (r.next_u32(), pick_of(r, &[0, 1, 63, 0x3ff, 0xffff_ffff]));
            args(c, &[a, b]);
        });
    }

    fn vm_fixture(c: &mut Cpu, r: &mut Rng) {
        for i in 0..64 {
            let v = rf(r);
            put32(c, VM + VM_REGS + 4 * i, v);
        }
        for i in 0..32 {
            let v = rf(r);
            put32(c, VM + VM_BUILTINS + 4 * i, v);
        }
    }

    /// Index 0 (0.0) and others.
    #[test]
    fn vm_read_builtin_boundary() {
        store_f0!(t, a_vm_read_builtin);
        run(t, 0x0032_5430, 100, &|c, r, _| {
            vm_fixture(c, r);
            let idx = pick_of(r, &[0, 1, 2, 31, 5]);
            args(c, &[VM, idx]);
        });
    }

    /// Variables (first, last), builtins (first, last), pad channels (first, middle, last,
    /// remainders 0..5), ids just past the end, and negative ids.
    #[test]
    fn vm_read_operand_boundary() {
        store_f0!(t, a_vm_read_operand);
        run_with(t, 0x0032_5260, 400, vm_map, &|c, r, _| {
            elf_image(c);
            vm_fixture(c, r);
            const IDS: [u32; 22] = [
                0,
                5,
                0x3f,
                0x40,
                0x41,
                0x5f,
                0x60,
                0x61,
                0x65,
                0x66,
                0x100,
                0x3fb,
                0x3fc,
                0x3fd,
                0xffff_ffff,
                0x8000_0000,
                0x7fff_ffff,
                0x37f,
                0x20,
                0x62,
                0x6a,
                0x400,
            ];
            args(c, &[VM, pick_of(r, &IDS)]);
        });
    }

    /// One instruction word.
    fn ins(op: u32, d: u32, a: u32, b: u32) -> u32 {
        op | (d & 0x3f) << 6 | (a & 0x3ff) << 12 | (b & 0x3ff) << 22
    }

    /// A random program of up to eight instructions over a few variables, builtins and a pad
    /// channel, followed by stops: every opcode, the skips (short), the literal load, opcodes
    /// above the stop (nothing).
    fn program(c: &mut Cpu, r: &mut Rng) {
        const OPS: [u32; 34] = [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            24, 25, 26, 27, 28, 29, 30, 31, 33, 0x3f,
        ];
        const IDS: [u32; 10] = [0, 1, 2, 3, 0x40, 0x41, 0x61, 0x3fc, 4, 5];
        for i in 0..64 {
            put32(c, CODE + 4 * i, OP_STOP);
        }
        let n = 1 + r.next_u32() % 8;
        let mut at = CODE;
        for _ in 0..n {
            let op = pick_of(r, &OPS);
            let (d, a, b) = (
                pick_of(r, &[0, 1, 2, 3, 4, 5]),
                pick_of(r, &IDS),
                pick_of(r, &IDS),
            );
            let w = match op {
                2 | 3 => op | (pick_of(r, &IDS) & 0x3ff) << 6 | (r.next_u32() % 4) << 16,
                _ => ins(op, d, a, b),
            };
            put32(c, at, w);
            at += 4;
            if op == 0 {
                let v = rf(r);
                put32(c, at, v);
                at += 4;
            }
        }
    }

    /// Random programs with the maths callees faked on both sides (the old body's operand and
    /// register calls are dropped: the native VM reads its operands itself); the result is operand
    /// 0 (the stored float). The code is an interior pointer of a code block, typed on even seeds.
    #[test]
    fn vm_execute_boundary() {
        store_f0!(t, a_vm_execute);
        run_with(t, 0x0032_5450, 600, vm_map, &|c, r, seed| {
            elf_image(c);
            // Stack words the nested soft-float code reads but never writes: zero them, so the
            // two frame layouts read the same thing.
            for w in 0..0x800 {
                c.bus.write32(crate::difftest::SP - 0x2000 + 4 * w, 0);
            }
            arm_math(c);
            vm_fixture(c, r);
            program(c, r);
            code_block(c, CODE - 0x20, 0x120, seed);
            let arg1 = r.next_u32();
            args(c, &[VM, arg1, CODE]);
        });
    }

    // --- The preprocessor. ----------------------------------------------------------------------

    /// The output buffer with room (append), full with capacity 0 (no free), 4, 0x40, 0x400 and
    /// 0x1000 (grown, copied, freed); characters including negative ones.
    #[test]
    fn preproc_write_boundary() {
        run(a_preproc_write, 0x0032_6360, SEEDS, &|c, r, _| {
            arm(c);
            put32(c, NEW_ANSWER, NEWMEM);
            let cap = pick_of(r, &[0, 4, 0x40, 0x400, 0x1000]);
            let len = if cap > 0 && r.next_u32() % 3 == 0 {
                pick_of(r, &[0, 1, 3]).min(cap - 1)
            } else {
                cap
            };
            put32(c, PP + PP_LEN, len);
            put32(c, PP + PP_CAP, cap);
            put32(c, PP + PP_BUF, if cap == 0 { 0 } else { BUF });
            for i in 0..(cap / 4) {
                let v = r.next_u32();
                put32(c, BUF + 4 * i, v);
            }
            args(
                c,
                &[PP, pick_of(r, &[0x41, 0x0a, 0x80, 0xff, 0x1234_5678, 0])],
            );
        });
    }

    /// The empty string, a short one, and one with a character above 0x7f.
    #[test]
    fn preproc_write_string_boundary() {
        run(a_preproc_write_string, 0x0032_6308, SEEDS, &|c, r, _| {
            arm(c);
            put32(c, NEW_ANSWER, NEWMEM);
            let cap = pick_of(r, &[0, 2, 0x400]);
            put32(c, PP + PP_LEN, 0);
            put32(c, PP + PP_CAP, cap);
            put32(c, PP + PP_BUF, if cap == 0 { 0 } else { BUF });
            let s = ["", "ab", "x y\n"][r.next_u32() as usize % 3];
            put_str(c, TEXT, s);
            if r.next_u32() % 4 == 0 {
                c.bus.write8(TEXT, 0xe9);
                c.bus.write8(TEXT + 1, 0);
            }
            args(c, &[PP, TEXT]);
        });
    }

    /// The marker text written through the real `WriteString` and `Write`.
    #[test]
    fn preproc_emit_line_marker_boundary() {
        run(
            a_preproc_emit_line_marker,
            0x0032_6430,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, NEW_ANSWER, NEWMEM);
                let cap = pick_of(r, &[0, 2, 0x400]);
                put32(c, PP + PP_LEN, 0);
                put32(c, PP + PP_CAP, cap);
                put32(c, PP + PP_BUF, if cap == 0 { 0 } else { BUF });
                put_str(
                    c,
                    SPRINTF_TEXT,
                    ["# 3 \"a\"", "", "#"][r.next_u32() as usize % 3],
                );
                args(c, &[PP, r.next_u32() % 100, TEXT]);
            },
        );
    }

    /// The cursor over `text`: the start, the length, the read pointer (inside or at the end).
    fn cursor_fixture(c: &mut Cpu, r: &mut Rng, text: &str) {
        put_str(c, TEXT, text);
        let len = text.len() as u32;
        put32(c, CUR + CUR_START, TEXT);
        put32(c, CUR + CUR_LEN, len);
        let at = TEXT + r.next_u32() % (len + 1);
        put32(c, CUR + CUR_PTR, at);
        let line = r.next_u32() % 50;
        put32(c, CUR + CUR_LINE, line);
        let ch = pick_of(r, &[0x41, 0xa, 0xffff_ffff, 0, 0x7f]);
        put32(c, PP + PP_CHAR, ch);
    }

    /// A byte inside, a byte at the end (-1), a high byte.
    #[test]
    fn preproc_next_char_boundary() {
        store_v0!(t, a_preproc_next_char);
        run(t, 0x0032_6478, SEEDS, &|c, r, _| {
            let text = ["", "a", "ab\n", "x", "hello"][r.next_u32() as usize % 5];
            cursor_fixture(c, r, text);
            if r.next_u32() % 4 == 0 && !text.is_empty() {
                c.bus.write8(TEXT, 0xe9);
            }
            args(c, &[PP, CUR]);
        });
    }

    /// The comment running to a newline, ending at the end of the input (the stub), already at a
    /// newline or at the end (the current character).
    #[test]
    fn preproc_skip_line_comment_boundary() {
        run(
            a_preproc_skip_line_comment,
            0x0032_65c0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, NEW_ANSWER, NEWMEM);
                put32(c, PP + PP_LEN, 0);
                put32(c, PP + PP_CAP, 0x400);
                put32(c, PP + PP_BUF, BUF);
                let text =
                    ["", "x", "abc\nd", "\n", "ab\ncd\n", "no newline"][r.next_u32() as usize % 6];
                cursor_fixture(c, r, text);
                let (a, b) = (r.next_u32(), r.next_u32());
                args(c, &[PP, CUR, a, b]);
            },
        );
    }

    #[test]
    fn preproc_skip_line_boundary() {
        run(a_preproc_skip_line, 0x0032_6678, SEEDS, &|c, r, _| {
            let text =
                ["", "x", "abc\nd", "\n", "ab\ncd\n", "no newline"][r.next_u32() as usize % 6];
            cursor_fixture(c, r, text);
            args(c, &[PP, CUR]);
        });
    }

    // --- The pad queue. -------------------------------------------------------------------------

    /// Any number of pads created.
    #[test]
    fn pad_queue_init_boundary() {
        run(a_pad_queue_init, 0x0032_6a28, 60, &|c, r, _| {
            arm(c);
            put32(c, CREATE_ANSWER, pick_of(r, &[0, 1, 2, 4, 0xffff_ffff]));
            let (a, b) = (r.next_u32(), r.next_u32());
            put32(c, QUEUE + PQ_COUNT, a);
            put32(c, QUEUE + PQ_CURSOR, b);
            args(c, &[QUEUE]);
        });
    }

    /// No pads, negative, one and several; null entries are skipped; the destructors answer.
    #[test]
    fn pad_queue_shutdown_boundary() {
        run(a_pad_queue_shutdown, 0x0032_6a68, SEEDS, &|c, r, _| {
            let n = pick_of(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, QUEUE + PQ_PADS_LEN, n);
            for i in 0..4 {
                let pad = if r.next_u32() % 4 == 0 {
                    0
                } else {
                    DEVICE + 0x40 * i
                };
                put32(c, QUEUE + PQ_PADS + 4 * i, pad);
                if pad != 0 {
                    // The pad's vtable: a destructor with a `this` adjustment.
                    put32(c, pad, VTABLE);
                }
            }
            let delta = pick_of(r, &[0, 4, 0xfffc]);
            c.bus.write16(VTABLE + VT_DTOR_DELTA, delta as u16);
            put32(c, VTABLE + VT_DTOR_FN, FAKE_DTOR);
            args(c, &[QUEUE]);
        });
    }

    /// Cursors and counts from 0..29 (the wrap), and arbitrary words.
    #[test]
    fn pad_queue_flush_boundary() {
        store_v0!(t, a_pad_queue_flush);
        run(t, 0x0032_6c60, SEEDS, &|c, r, _| {
            let (cursor, count) = if r.next_u32() % 3 == 0 {
                (r.next_u32(), r.next_u32())
            } else {
                (r.next_u32() % 30, r.next_u32() % 30)
            };
            put32(c, QUEUE + PQ_CURSOR, cursor);
            put32(c, QUEUE + PQ_COUNT, count);
            args(c, &[QUEUE]);
        });
    }

    /// The count answers from the fixture (0..3 and negative): no setter call, one, several.
    fn stop_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == FAKE_COUNT {
            let n = c.bus.read32(ACT_COUNT);
            // As `lw` leaves it: sign-extended (the old body compares the whole register).
            return Map::AsWith(*r, n as i32 as i64 as u64);
        }
        fakes::kernel_map(c, r)
    }

    #[test]
    fn pad_device_stop_actuators_boundary() {
        run_with(
            a_pad_device_stop_actuators,
            0x0032_6cf0,
            SEEDS,
            stop_map,
            &|c, r, _| {
                put32(c, ACT_COUNT, pick_of(r, &[0, 1, 2, 3, 0xffff_ffff]));
                put32(c, DEVICE, VTABLE);
                c.bus
                    .write16(VTABLE + VT_COUNT_DELTA, pick_of(r, &[0, 8, 0xfff8]) as u16);
                put32(c, VTABLE + VT_COUNT_FN, FAKE_COUNT);
                c.bus
                    .write16(VTABLE + VT_SET_DELTA, pick_of(r, &[0, 4, 0xfffc]) as u16);
                put32(c, VTABLE + VT_SET_FN, FAKE_SET);
                args(c, &[DEVICE]);
            },
        );
    }

    // ===== List n6-input-inputparse-2. =====
    //
    // The second list's fakes are gated by their own word (`GATE2`, armed by `arm2`) so the first
    // list's `arm` fakes (same override slots, `GATE`) never see this list's machines.

    const GATE2: u32 = DATA + 0x3_f800;
    const MAGIC2: u32 = 0x2b2b_0002;
    /// Per-fake call counters and answer rows (8 words each, by call index).
    const G2_COUNT: u32 = GATE2 + 0x10;
    const G2_ANS: u32 = GATE2 + 0x200;
    /// The token script of the `NextToken` fake (16 words) and its position.
    const G2_TOK: u32 = GATE2 + 0x1000;
    const G2_TOK_IDX: u32 = GATE2 + 0x1040;
    const G2_POOL_IDX: u32 = GATE2 + 0x1044;
    /// The `EmitNode` fake's "write `*dst`" flag and values.
    const G2_EMIT_DST: u32 = GATE2 + 0x1048;
    /// What the `sscanf` fake stores.
    const G2_SSCANF: u32 = GATE2 + 0x1060;
    /// The pad packet the `scePadRead` fake writes (0x20 bytes).
    const G2_PACKET: u32 = GATE2 + 0x1080;

    /// The fixtures of this list: a parser (the tokenizer is its head), the fake `AllocNode` pool
    /// (outside the parser: its nodes are views), the nodes and the identifier entries (the
    /// parser's own parse nodes from index 0x80 and identifiers 16 and 17: typed when the parser
    /// is adopted), the lexer's text, a pad, libpad's DMA buffer.
    const PP2: u32 = DATA + 0x5_0000;
    const NODE_POOL: u32 = DATA + 0x7_0000;
    const NODES: u32 = PP2 + 0xe4 + 0x80 * 16;
    const ENTRIES: u32 = PP2 + PARSER_ENTRIES + 16 * ENTRY_SIZE;
    const SRC: u32 = DATA + 0x7_3000;
    const PADO: u32 = DATA + 0x7_4000;
    const DMA: u32 = DATA + 0x7_5000;
    const UPD_OUT: u32 = DATA + 0x7_6000;
    const CODEB: u32 = DATA + 0x7_7000;
    const DSTW: u32 = DATA + 0x7_8000;
    const LIST: u32 = DATA + 0x7_4800;
    const PAD_OUT: u32 = DATA + 0x7_9000;
    const FAKE_READ: u32 = fakes::FAKE + 0x50;

    macro_rules! fake2 {
        ($name:ident, $gen:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE2) != MAGIC2 {
                    return fall_back(c);
                }
                ($body)(c);
            }
        };
    }

    /// Answer the next word of fake `k`'s row.
    fn scripted(c: &mut Cpu, k: u32) {
        let n = c.bus.read32(G2_COUNT + 4 * k);
        c.bus.write32(G2_COUNT + 4 * k, n + 1);
        let v = c.bus.read32(G2_ANS + 0x20 * k + 4 * (n % 8));
        answer(c, v);
    }

    /// `NextToken`: the next token of the script into the parser's token word.
    fn fake_next_token_body(c: &mut Cpu) {
        let p = c.g[A0][0] as u32;
        let k = c.bus.read32(G2_TOK_IDX);
        c.bus.write32(G2_TOK_IDX, k + 1);
        let t = c.bus.read32(G2_TOK + 4 * k.min(15));
        store32(c, p + P_TOKEN, t);
        answer(c, 0);
    }

    /// `AllocNode`: a zeroed node from a pool.
    fn fake_alloc_node_body(c: &mut Cpu) {
        let i = c.bus.read32(G2_POOL_IDX);
        c.bus.write32(G2_POOL_IDX, i + 1);
        let node = NODE_POOL + 16 * (i % 64);
        for w in 0..4 {
            c.bus.write32(node + 4 * w, 0);
        }
        answer(c, node);
    }

    /// `EmitNode` (the recursion): the scripted word count, and `*dst` written from the fixture
    /// when it asks for it.
    fn fake_emit_node_body(c: &mut Cpu) {
        let dst = c.g[A2][0] as u32;
        let n = c.bus.read32(G2_COUNT + 4 * F2_EMIT_NODE);
        c.bus.write32(G2_COUNT + 4 * F2_EMIT_NODE, n + 1);
        let v = c.bus.read32(G2_ANS + 0x20 * F2_EMIT_NODE + 4 * (n % 8));
        if c.bus.read32(G2_EMIT_DST) != 0 {
            let w = c.bus.read32(G2_EMIT_DST + 4 + 4 * (n % 4));
            c.bus.write32(dst, w);
        }
        answer(c, v);
    }

    /// `strcpy(dst, src)`, as the C library does it (the typed side copies natively; the call is
    /// not counted).
    fn fake_strcpy_body(c: &mut Cpu) {
        let (d, s) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let mut i = 0;
        loop {
            let b = c.bus.read8(s + i);
            c.bus.write8(d + i, b);
            if b == 0 {
                break;
            }
            i += 1;
        }
        answer(c, d);
    }

    fn fake_sscanf_body(c: &mut Cpu) {
        let dst = c.g[A2][0] as u32;
        let v = c.bus.read32(G2_SSCANF);
        c.bus.write32(dst, v);
        answer(c, 1);
    }

    /// `memcpy(dst, src, n)`: at most 0x100 bytes.
    fn fake_memcpy_body(c: &mut Cpu) {
        let (d, s, n) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            (c.g[A2][0] as u32).min(0x100),
        );
        for i in 0..n {
            let b = c.bus.read8(s + i);
            c.bus.write8(d + i, b);
        }
        answer(c, d);
    }

    /// `scePadRead(port, slot, data)`: the fixture's packet into `data`, the scripted length.
    fn fake_pad_read_body(c: &mut Cpu) {
        let d = c.g[A2][0] as u32;
        for i in 0..0x20 {
            let b = c.bus.read8(G2_PACKET + i);
            c.bus.write8(d + i, b);
        }
        scripted(c, F2_PAD_READ);
    }

    fn fill_script(c: &mut Cpu, r: &mut Rng, k: u32, of: &[u32]) {
        for i in 0..8 {
            let v = pick_of(r, of);
            put32(c, G2_ANS + 0x20 * k + 4 * i, v);
        }
    }

    /// The token script: `of` for the first words, ending in 0 (end of file) so loops end.
    fn fill_tokens(c: &mut Cpu, r: &mut Rng, of: &[u32]) {
        for i in 0..15 {
            let v = pick_of(r, of);
            put32(c, G2_TOK + 4 * i, v);
        }
        put32(c, G2_TOK + 4 * 15, 0);
    }

    fn mk_node(c: &mut Cpu, at: u32, kind: u32, a: u32, b: u32, d: u32) {
        put32(c, at, kind);
        put32(c, at + 4, a);
        put32(c, at + 8, b);
        put32(c, at + 12, d);
    }

    /// Eight nodes at `NODES`: constants (kind 4, a random float) and other kinds.
    fn node_fixture(c: &mut Cpu, r: &mut Rng) {
        nodes_at(c, r, NODES);
    }

    /// Eight nodes from `base` (16 bytes each), as [`node_fixture`].
    fn nodes_at(c: &mut Cpu, r: &mut Rng, base: u32) {
        for i in 0..8 {
            let at = base + 16 * i;
            if i % 2 == 0 {
                let v = rf(r);
                mk_node(c, at, 4, v, 0, 0);
            } else {
                let (a, b) = (r.next_u32(), r.next_u32());
                mk_node(c, at, pick_of(r, &[1, 2, 8, 0xe, 0x10]), a, b, 0);
            }
        }
    }

    fn node_ptrs(of: &[u32]) -> Vec<u32> {
        node_ptrs_at(NODES, of)
    }

    fn node_ptrs_at(base: u32, of: &[u32]) -> Vec<u32> {
        of.iter().map(|i| base + 16 * i).collect()
    }

    // ===== List n6-input-inputparse-2: gated fakes (gate word `GATE2`). =====

    const F2_ALLOC_NAMED: u32 = 0;
    const F2_FREE: u32 = 1;
    const F2_DELETE: u32 = 2;
    const F2_CTOR: u32 = 3;
    const F2_ERROR: u32 = 4;
    const F2_LOOKUP_BUTTON: u32 = 5;
    const F2_LOOKUP_MODIFIER: u32 = 6;
    const F2_LOOKUP_BUILTIN: u32 = 7;
    const F2_FIND_IDENTIFIER: u32 = 8;
    const F2_PARSE_CONDITIONAL: u32 = 9;
    const F2_PARSE_ADDITIVE: u32 = 10;
    const F2_PARSE_MULT: u32 = 11;
    const F2_PARSE_UNARY: u32 = 12;
    const F2_PARSE_FUNC2: u32 = 13;
    const F2_PARSE_FUNC1: u32 = 14;
    const F2_EMIT_BINARY: u32 = 15;
    const F2_EMIT_UNARY: u32 = 16;
    const F2_SKIP_STATEMENT: u32 = 17;
    const F2_FREE_NODE: u32 = 18;
    const F2_EMIT_NODE: u32 = 21;
    const F2_PORT_CLOSE: u32 = 22;
    const F2_DINTR: u32 = 25;
    const F2_EINTR: u32 = 26;
    const F2_DMA_BUFFER: u32 = 27;
    const F2_PORT_OPEN: u32 = 29;
    const F2_GET_STATE: u32 = 30;
    const F2_GET_REQ_STATE: u32 = 31;
    const F2_INFO_ACT: u32 = 32;
    const F2_INFO_MODE: u32 = 33;
    const F2_SET_MAIN_MODE: u32 = 34;
    const F2_SET_ACT_DIRECT: u32 = 35;
    const F2_SET_ACT_ALIGN: u32 = 36;
    const F2_INFO_PRESS_MODE: u32 = 37;
    const F2_ENTER_PRESS_MODE: u32 = 38;
    const F2_PAD_READ: u32 = 39;

    fake2!(
        f2_alloc_named,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_ALLOC_NAMED)
    );
    fake2!(
        f2_free,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_FREE)
    );
    fake2!(
        f2_delete,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_DELETE)
    );
    fake2!(
        f2_ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_CTOR)
    );
    fake2!(
        f2_error,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_ERROR)
    );
    fake2!(
        f2_lookup_button,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_LOOKUP_BUTTON)
    );
    fake2!(
        f2_lookup_modifier,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_LOOKUP_MODIFIER)
    );
    fake2!(
        f2_lookup_builtin,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_LOOKUP_BUILTIN)
    );
    fake2!(
        f2_find_identifier,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_FIND_IDENTIFIER)
    );
    fake2!(
        f2_parse_conditional,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PARSE_CONDITIONAL)
    );
    fake2!(
        f2_parse_additive,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PARSE_ADDITIVE)
    );
    fake2!(
        f2_parse_mult,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PARSE_MULT)
    );
    fake2!(
        f2_parse_unary,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PARSE_UNARY)
    );
    fake2!(
        f2_parse_func2,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PARSE_FUNC2)
    );
    fake2!(
        f2_parse_func1,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PARSE_FUNC1)
    );
    fake2!(
        f2_emit_binary,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_EMIT_BINARY)
    );
    fake2!(
        f2_emit_unary,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_EMIT_UNARY)
    );
    fake2!(
        f2_skip_statement,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_SKIP_STATEMENT)
    );
    fake2!(
        f2_free_node,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_FREE_NODE)
    );
    fake2!(
        f2_next_token,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_next_token_body(c)
    );
    fake2!(
        f2_alloc_node,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_alloc_node_body(c)
    );
    fake2!(
        f2_emit_node,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_emit_node_body(c)
    );
    fake2!(
        f2_port_close,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PORT_CLOSE)
    );
    fake2!(
        f2_strcpy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_strcpy_body(c)
    );
    fake2!(
        f2_sscanf,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_sscanf_body(c)
    );
    fake2!(
        f2_dintr,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_DINTR)
    );
    fake2!(
        f2_eintr,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_EINTR)
    );
    fake2!(
        f2_dma_buffer,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_DMA_BUFFER)
    );
    fake2!(
        f2_memcpy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_memcpy_body(c)
    );
    fake2!(
        f2_port_open,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_PORT_OPEN)
    );
    fake2!(
        f2_get_state,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_GET_STATE)
    );
    fake2!(
        f2_get_req_state,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_GET_REQ_STATE)
    );
    fake2!(
        f2_info_act,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_INFO_ACT)
    );
    fake2!(
        f2_info_mode,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_INFO_MODE)
    );
    fake2!(
        f2_set_main_mode,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_SET_MAIN_MODE)
    );
    fake2!(
        f2_set_act_direct,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_SET_ACT_DIRECT)
    );
    fake2!(
        f2_set_act_align,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_SET_ACT_ALIGN)
    );
    fake2!(
        f2_info_press_mode,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_INFO_PRESS_MODE)
    );
    fake2!(
        f2_enter_press_mode,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted(c, F2_ENTER_PRESS_MODE)
    );
    fake2!(
        f2_pad_read,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_pad_read_body(c)
    );

    /// Hook the second list's fakes into the override slots (once per process) and gate them on
    /// for this machine.
    fn arm2(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 40] = [
            (0x0031_7d70, f2_alloc_named),
            (0x0031_7e98, f2_free),
            (0x0031_7e50, f2_delete),
            (0x0032_6df0, f2_ctor),
            (0x0032_1500, f2_error),
            (0x0032_16e8, f2_lookup_button),
            (0x0032_17d0, f2_lookup_modifier),
            (0x0032_1880, f2_lookup_builtin),
            (0x0032_1a40, f2_find_identifier),
            (0x0032_3268, f2_parse_conditional),
            (0x0032_3900, f2_parse_additive),
            (0x0032_3a68, f2_parse_mult),
            (0x0032_3bd8, f2_parse_unary),
            (0x0032_4138, f2_parse_func2),
            (0x0032_4398, f2_parse_func1),
            (0x0032_4ec8, f2_emit_binary),
            (0x0032_50d8, f2_emit_unary),
            (0x0032_1590, f2_skip_statement),
            (0x0032_1638, f2_free_node),
            (0x0032_1af0, f2_next_token),
            (0x0032_15f8, f2_alloc_node),
            (0x0032_4678, f2_emit_node),
            (0x003f_f8f0, f2_port_close),
            (0x0041_66f4, f2_strcpy),
            (0x0041_78b0, f2_sscanf),
            (0x0042_c078, f2_dintr),
            (0x0042_c0c0, f2_eintr),
            (0x003f_f9a8, f2_dma_buffer),
            (0x0041_605c, f2_memcpy),
            (0x003f_f708, f2_port_open),
            (0x003f_fbc0, f2_get_state),
            (0x003f_fcd8, f2_get_req_state),
            (0x003f_fd60, f2_info_act),
            (0x003f_ffa0, f2_info_mode),
            (0x0040_00d8, f2_set_main_mode),
            (0x0040_0190, f2_set_act_direct),
            (0x0040_0250, f2_set_act_align),
            (0x0040_0490, f2_info_press_mode),
            (0x0040_04f0, f2_enter_press_mode),
            (0x003f_fa58, f2_pad_read),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE2, MAGIC2);
    }

    // --- The pads. -----------------------------------------------------------------------------

    /// Counts below, at and above the cap (a negative count builds none); the allocator and
    /// constructor answers end up in `out`.
    #[test]
    fn ps2_pad_create_boundary() {
        run(a_ps2_pad_create, 0x0032_6d60, SEEDS, &|c, r, _| {
            arm2(c);
            fill_script(c, r, F2_ALLOC_NAMED, &[0x90_0000, 0x90_1000, 0x90_2000]);
            fill_script(c, r, F2_CTOR, &[0x90_0000, 0x90_1000, 0x90_2000, 0x90_3000]);
            let n = pick_of(r, &[0xffff_ffff, 0, 1, 2, 3, 7]);
            args(c, &[PAD_OUT, n]);
        });
    }

    /// Random pad words; port and slot; the real `memset`.
    #[test]
    fn ps2_pad_ctor_boundary() {
        store_v0!(t, a_ps2_pad_ctor);
        run(t, 0x0032_6df0, SEEDS, &|c, r, _| {
            for i in 0..0x30 {
                let v = r.next_u32();
                put32(c, PADO + 4 * i, v);
            }
            let (port, slot) = (r.next_u32() % 3, r.next_u32() % 3);
            args(c, &[PADO, port, slot]);
        });
    }

    /// Flags 0..3: delete or keep.
    #[test]
    fn ps2_pad_dtor_boundary() {
        run(a_ps2_pad_dtor, 0x0032_6e50, SEEDS, &|c, r, _| {
            arm2(c);
            for i in 0..8 {
                let v = r.next_u32();
                put32(c, PADO + 4 * i, v);
            }
            let flags = pick_of(r, &[0, 1, 2, 3]);
            args(c, &[PADO, flags]);
        });
    }

    /// Mode 1 (on/off) and the scaled mode: zero, small, large (clamped to 255), negative (clamped
    /// to 50), a denormal (zero for the PS2 compare), NaN and arbitrary bits.
    #[test]
    fn ps2pad_set_actuator_boundary() {
        run(a_ps2pad_set_actuator, 0x0032_7740, SEEDS, &|c, r, _| {
            for i in 0..0x20 {
                let v = r.next_u32();
                put32(c, PADO + 4 * i, v);
            }
            const STRENGTH: [u32; 12] = [
                0,
                0x8000_0000,
                0x3f80_0000,
                0x3f00_0000,
                0x3dcc_cccd,
                0x4000_0000,
                0xbf80_0000,
                0x0000_0001,
                0x7fc0_0000,
                0x7f80_0000,
                0x3f4c_cccd,
                0x3c23_d70a,
            ];
            c.f[12] = if r.next_u32() % 5 == 0 {
                r.next_u32()
            } else {
                pick_of(r, &STRENGTH)
            };
            let mode = pick_of(r, &[1, 1, 0, 2, 5]);
            args(c, &[PADO, mode]);
        });
    }

    #[test]
    fn pad_device_dtor_boundary() {
        run(a_pad_device_dtor, 0x0032_77d0, SEEDS, &|c, r, _| {
            arm2(c);
            let v = r.next_u32();
            put32(c, PADO, v);
            let flags = pick_of(r, &[0, 1, 2, 3]);
            args(c, &[PADO, flags]);
        });
    }

    #[test]
    fn ai_fwd_diff_cache_ctor_boundary() {
        store_v0!(t, a_ai_fwd_diff_cache_ctor);
        run(t, 0x0032_7810, 40, &|c, r, _| {
            for i in 0..6 {
                let v = r.next_u32();
                put32(c, PADO + 4 * i, v);
            }
            args(c, &[PADO]);
        });
    }

    /// Both blocks, one, none; flag set or clear.
    #[test]
    fn ai_fwd_diff_cache_dtor_boundary() {
        run(a_ai_fwd_diff_cache_dtor, 0x0032_7828, SEEDS, &|c, r, _| {
            arm2(c);
            let first = pick_of(r, &[0, 0x90_0000]);
            let second = pick_of(r, &[0, 0x90_1000]);
            put32(c, PADO, first);
            put32(c, PADO + 8, second);
            let flags = pick_of(r, &[0, 1, 2, 3]);
            args(c, &[PADO, flags]);
        });
    }

    /// The channel list: kinds 0..4 (the float, the unsigned words with and without the top bit),
    /// 5 (the default kind, never 5 itself), 6 and above (0.0); indices inside, at and past the
    /// count.
    #[test]
    fn input_vm_read_pad_channel_boundary() {
        store_f0!(t, a_input_vm_read_pad_channel);
        run(t, 0x0032_52f8, 500, &|c, r, _| {
            elf_image(c);
            let def = pick_of(r, &[0, 1, 2, 3, 4, 6, 9]);
            put32(c, VM + VM_DEF_KIND, def);
            put32(c, VM + VM_LIST, LIST);
            let count = pick_of(r, &[0, 1, 2, 3]);
            put32(c, LIST, count);
            for i in 0..(3 * 7) {
                let v = if r.next_u32() % 3 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    rf(r)
                };
                put32(c, LIST + 4 + 4 * i, v);
            }
            // Channel operands are never negative (the typed pad halts on one).
            let idx = pick_of(r, &[0, 1, 2, 3, 4, 100]);
            let kind = pick_of(r, &[0, 1, 2, 3, 4, 5, 6, 0x8000_0000, 0xffff_ffff]);
            args(c, &[VM, idx, kind]);
        });
    }

    /// Any number of devices (none, negative, one to four); the read answers.
    #[test]
    fn pad_queue_poll_boundary() {
        run(a_pad_queue_poll, 0x0032_6b88, SEEDS, &|c, r, _| {
            let n = pick_of(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, QUEUE + PQ_PADS_LEN, n);
            let cursor = if r.next_u32() % 4 == 0 {
                29
            } else {
                r.next_u32() % 30
            };
            put32(c, QUEUE + PQ_CURSOR, cursor);
            put32(c, QUEUE + PQ_COUNT, 7);
            for i in 0..4 {
                put32(c, QUEUE + PQ_PADS + 4 * i, DEVICE + 0x40 * i);
                put32(c, DEVICE + 0x40 * i, VTABLE);
            }
            let delta = pick_of(r, &[0, 4, 0xfff8]);
            c.bus.write16(VTABLE + 0x10, delta as u16);
            put32(c, VTABLE + 0x14, FAKE_READ);
            args(c, &[QUEUE]);
        });
    }

    /// libpad's port table: a closed port (0) or an open one.
    fn libpad_fixture(c: &mut Cpu, r: &mut Rng, port: u32, slot: u32) {
        let open = pick_of(r, &[0, 1, 1, 1]);
        put32(
            c,
            LP_PORTS + port * LP_PORT_STRIDE + slot * LP_SLOT_STRIDE + LP_OPEN,
            open,
        );
    }

    /// A closed port; interrupts on and off around the copy; lengths 0 to 0x60.
    #[test]
    fn sce_pad_read_boundary() {
        store_v0!(t, a_sce_pad_read);
        run(t, 0x003f_fa58, SEEDS, &|c, r, _| {
            arm2(c);
            let (port, slot) = (r.next_u32() % 2, r.next_u32() % 3);
            libpad_fixture(c, r, port, slot);
            fill_script(c, r, F2_DINTR, &[0, 1]);
            fill_script(c, r, F2_DMA_BUFFER, &[DMA, DMA + 4]);
            for i in 0..0x20 {
                let v = r.next_u32();
                put32(c, DMA + 4 * i, v);
                put32(c, DMA + 4 + 4 * i, v ^ 0x5a5a_5a5a);
            }
            let len = pick_of(r, &[0, 4, 0x20, 0x60]);
            put32(c, DMA + LP_DATA_LEN, len);
            put32(c, DMA + 4 + LP_DATA_LEN, len);
            args(c, &[port, slot, PAD_OUT]);
        });
    }

    /// Closed port (99); state bytes 0, 2, 5, 6, 7 and, when stable, a running request or not.
    #[test]
    fn sce_pad_get_state_boundary() {
        store_v0!(t, a_sce_pad_get_state);
        run(t, 0x003f_fbc0, SEEDS, &|c, r, _| {
            arm2(c);
            let (port, slot) = (r.next_u32() % 2, r.next_u32() % 3);
            libpad_fixture(c, r, port, slot);
            fill_script(c, r, F2_DMA_BUFFER, &[DMA]);
            let state = pick_of(r, &[0, 2, 5, 6, 6, 7]);
            let req = pick_of(r, &[0, 1, 2, 3]);
            c.bus.write8(DMA + LP_STATE, state as u8);
            c.bus.write8(DMA + LP_REQ_STATE, req as u8);
            args(c, &[port, slot]);
        });
    }

    /// Every pad state machine phase (0 to 11), the libpad answers, packets with and without a
    /// bad status byte, pressure and digital buttons, analog and digital sticks, and motor values
    /// that changed or not.
    #[test]
    fn ps2_pad_update_boundary() {
        store_v0!(t, a_ps2_pad_update);
        run(t, 0x0032_6eb0, 800, &|c, r, _| {
            elf_image(c);
            arm2(c);
            put32(c, PADO + PD_PORT, r.next_u32() % 2);
            put32(c, PADO + PD_SLOT, r.next_u32() % 2);
            let phase = pick_of(
                r,
                &[0, 0, 1, 1, 2, 3, 4, 5, 6, 6, 7, 8, 9, 9, 10, 10, 10, 10, 11],
            );
            put32(c, PADO + PD_PHASE, phase);
            for off in [PD_ANALOG, PD_PRESSURE, PD_MODE_SET, PD_ACTUATOR] {
                let v = pick_of(r, &[0, 1]);
                put32(c, PADO + off, v);
            }
            put32(c, PADO + PD_RETRY, r.next_u32() % 7);
            let small = r.next_u32() % 300;
            let big = r.next_u32() % 300;
            put32(c, PADO + PD_ACT_SMALL, small);
            put32(c, PADO + PD_ACT_BIG, big);
            let last_small = if r.next_u32() % 2 == 0 {
                small
            } else {
                r.next_u32() % 300
            };
            let last_big = if r.next_u32() % 2 == 0 {
                big
            } else {
                r.next_u32() % 300
            };
            put32(c, PADO + PD_LAST_SMALL, last_small);
            put32(c, PADO + PD_LAST_BIG, last_big);
            fill_script(c, r, F2_PORT_OPEN, &[0, 1, 1, 2]);
            fill_script(c, r, F2_GET_STATE, &[0, 2, 3, 5, 5, 6, 6, 7]);
            fill_script(c, r, F2_INFO_MODE, &[0, 1, 2, 4, 4, 5, 6, 7, 7]);
            fill_script(c, r, F2_GET_REQ_STATE, &[0, 0, 1, 2, 3]);
            fill_script(c, r, F2_INFO_ACT, &[0, 1]);
            fill_script(c, r, F2_SET_MAIN_MODE, &[0, 1]);
            fill_script(c, r, F2_SET_ACT_ALIGN, &[0, 1]);
            fill_script(c, r, F2_INFO_PRESS_MODE, &[0, 1]);
            fill_script(c, r, F2_ENTER_PRESS_MODE, &[0, 1]);
            fill_script(c, r, F2_PAD_READ, &[0, 0x20, 0x20, 0x20]);
            for i in 0..0x20 {
                let b = r.next_u32() as u8;
                c.bus.write8(G2_PACKET + i, b);
            }
            let status = if r.next_u32() % 4 == 0 { 0x70 } else { 0 };
            c.bus.write8(G2_PACKET, status);
            for i in 0..0x18 {
                put32(c, UPD_OUT + 4 * i, 0xdead_beef);
            }
            args(c, &[PADO, UPD_OUT]);
        });
    }

    // --- The lexer. ----------------------------------------------------------------------------

    /// The lexer's tokenizer fixture: the text at `SRC` (NUL terminated), the read position
    /// `start` bytes in, and the line state.
    fn lexer_fixture(c: &mut Cpu, r: &mut Rng, text: &[u8], start: u32) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(SRC + i as u32, *b);
        }
        c.bus.write8(SRC + text.len() as u32, 0);
        put32(c, PP2 + TK_BASE, SRC);
        put32(c, PP2 + TK_LEN, text.len() as u32);
        put32(c, PP2 + TK_POS, SRC + start.min(text.len() as u32));
        put32(c, PP2 + TK_LINE, r.next_u32() % 50);
        let line_start = pick_of(r, &[0, 1, 1]);
        put32(c, PP2 + TK_LINE_START, line_start);
        let tok = r.next_u32();
        put32(c, PP2 + P_TOKEN, tok);
        let value = r.next_u32();
        put32(c, G2_SSCANF, value);
    }

    /// Random scripts built from pieces: every operator and its two-character forms, the
    /// keywords, identifiers (also one that is too long), numbers with fractions, exponents (also
    /// malformed ones) and the `f` suffix (also one that is too long), comments, line directives
    /// (also malformed ones, a long file name), stray characters and the end of the input.
    #[test]
    fn input_parser_next_token_boundary() {
        run_with(a_next_token, 0x0032_1af0, 800, str_map, &|c, r, seed| {
            elf_image(c);
            arm2(c);
            const PIECES: &[&str] = &[
                "foo",
                "Bar_9",
                "12",
                "3.5",
                "0.25f",
                "1e5",
                "2E-3",
                "7e",
                "1.5e+",
                "max",
                "SQRT",
                "minradian",
                "atan2",
                "atan",
                "log",
                "!=",
                "==",
                "<=",
                ">=",
                "&&",
                "||",
                "&",
                "|",
                "++",
                "-+",
                "--",
                "+-",
                "(",
                ")",
                ",",
                "?",
                ";",
                ":",
                "=",
                "<",
                ">",
                "!",
                "+",
                "-",
                "*",
                "/",
                ".",
                "// comment\n",
                "\n",
                " ",
                "\t",
                "#",
                "# 12 \"file.txt\"\n",
                "# x\n",
                "# 5 name\n",
                "# 7 \"unterminated",
                "@",
                "$",
                "Min",
                "pow",
                "sin",
                "COS",
                "exp",
                "floor",
                "ceil",
                "abs",
                "5f",
            ];
            let mut text: Vec<u8> = Vec::new();
            let parts = 1 + r.next_u32() % 4;
            for _ in 0..parts {
                match r.next_u32() % 24 {
                    0 => text.extend_from_slice(&[b'a'; 70]),
                    1 => text.extend_from_slice(&[b'7'; 70]),
                    2 => {
                        text.extend_from_slice(b"# 3 \"");
                        text.extend_from_slice(&[b'f'; 200]);
                        text.extend_from_slice(b"\"\n");
                    }
                    3 => text.push(0xe9),
                    4 => text.extend_from_slice(b"1.5e"),
                    _ => {
                        let piece = PIECES[r.next_u32() as usize % PIECES.len()];
                        text.extend_from_slice(piece.as_bytes());
                    }
                }
                if r.next_u32() % 2 == 0 {
                    text.push(
                        pick_of(r, &[b' ' as u32, b'\n' as u32, b'\t' as u32, b'\r' as u32]) as u8,
                    );
                }
            }
            let start = pick_of(r, &[0, 0, 0, 1, 2]);
            lexer_fixture(c, r, &text, start);
            fill_script(c, r, F2_ERROR, &[0]);
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2]);
        });
    }

    // --- The parser. ---------------------------------------------------------------------------

    /// Names for the parser's text field.
    fn parser_text(c: &mut Cpu, r: &mut Rng) {
        const NAMES: &[&str] = &["jump", "button3", "arg2", "padtype", "config5", "other"];
        let name = NAMES[r.next_u32() as usize % NAMES.len()];
        put_str(c, PP2 + P_TEXT, name);
    }

    /// Every name check: not an identifier, button, config value, duplicate; the token and the
    /// expression after the name; a good statement (the count grows).
    #[test]
    fn input_parser_parse_statement_boundary() {
        run_with(
            a_parse_statement,
            0x0032_30e0,
            SEEDS,
            str_map,
            &|c, r, seed| {
                arm2(c);
                parser_text(c, r);
                let first = pick_of(r, &[2, 2, 2, 2, 0, 1, 5]);
                put32(c, PP2 + P_TOKEN, first);
                let count = pick_of(r, &[0, 1, 2, 3]);
                put32(c, PP2 + PARSER_BLOCK + PARSER_COUNT, count);
                fill_script(
                    c,
                    r,
                    F2_LOOKUP_BUTTON,
                    &[0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 3, 0],
                );
                fill_script(
                    c,
                    r,
                    F2_LOOKUP_BUILTIN,
                    &[0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 5],
                );
                fill_script(c, r, F2_FIND_IDENTIFIER, &[0, 0, 0, ENTRIES]);
                fill_script(c, r, F2_PARSE_CONDITIONAL, &[0, NODES, NODES + 16, NODES]);
                for i in 0..4 {
                    let tok = pick_of(r, &[3, 3, 3, 2]);
                    let semi = pick_of(r, &[5, 5, 5, 2]);
                    put32(
                        c,
                        G2_TOK + 4 * i,
                        if i == 0 {
                            tok
                        } else if i == 1 {
                            semi
                        } else {
                            0
                        },
                    );
                }
                put32(c, G2_TOK + 4 * 15, 0);
                parser_block(c, PP2, seed % 2 == 0);
                args(c, &[PP2]);
            },
        );
    }

    /// The binary levels' operand nodes: eight of the parser's own parse nodes (typed when the
    /// parser is adopted; the nodes `AllocNode` answers are outside it, views).
    const LEVEL_NODES: u32 = PP2 + 0xe4 + 0x40 * 16;

    /// Binary level fixtures: eight nodes, the operand parser answering node pointers (or 0), the
    /// token script (operators, then the end). The test adopts the parser after its last write.
    fn level_fixture(c: &mut Cpu, r: &mut Rng, next: u32, tokens: &[u32]) {
        arm2(c);
        nodes_at(c, r, LEVEL_NODES);
        let ptrs = node_ptrs_at(LEVEL_NODES, &[0, 1, 2, 3, 4, 5, 6, 7]);
        let mut of = ptrs.clone();
        of.push(0);
        fill_script(c, r, next, &of);
        let first = pick_of(r, tokens);
        put32(c, PP2 + P_TOKEN, first);
        fill_tokens(c, r, tokens);
        args(c, &[PP2]);
    }

    /// Constants folded left to right (add, subtract), a constant on the right of a non-constant
    /// left (moved, negated for a subtraction), non-constants, a failing operand; typed and raw
    /// parsers.
    #[test]
    fn input_parser_parse_additive_boundary() {
        store_v0!(t, a_parse_additive);
        run(t, 0x0032_3900, 800, &|c, r, seed| {
            level_fixture(c, r, F2_PARSE_MULT, &[0x14, 0x15, 0x14, 0x15, 0x16, 0]);
            parser_block(c, PP2, seed % 2 == 0);
        });
    }

    /// As the additive level, with multiply and divide (the constant on the right becomes its
    /// reciprocal for a division).
    #[test]
    fn input_parser_parse_multiplicative_boundary() {
        store_v0!(t, a_parse_multiplicative);
        run(t, 0x0032_3a68, 800, &|c, r, seed| {
            level_fixture(c, r, F2_PARSE_UNARY, &[0x16, 0x17, 0x16, 0x17, 0x14, 0]);
            parser_block(c, PP2, seed % 2 == 0);
        });
    }

    /// All six comparisons of two constants (equal values too), a comparison with a non-constant
    /// side, a failing operand, a token that is no comparison.
    #[test]
    fn input_parser_parse_comparison_boundary() {
        store_v0!(t, a_parse_comparison);
        run(t, 0x0032_36d8, 800, &|c, r, seed| {
            elf_image(c);
            level_fixture(
                c,
                r,
                F2_PARSE_ADDITIVE,
                &[0xe, 0xf, 0x10, 0x11, 0x12, 0x13, 0x14, 0],
            );
            // Equal constants now and then.
            if r.next_u32() % 3 == 0 {
                let v = rf(r);
                put32(c, LEVEL_NODES + 4, v);
                put32(c, LEVEL_NODES + 16 * 2 + 4, v);
            }
            parser_block(c, PP2, seed % 2 == 0);
        });
    }

    /// The term parser: names (buttons with and without modifiers, config values, defined
    /// identifiers: constants copied, recursive, with modifiers), numbers, unary plus, minus and
    /// not (constants folded), parentheses, the 14 function keywords, and unexpected tokens;
    /// typed and raw parsers (the nodes and entries are the parser's own).
    #[test]
    fn input_parser_parse_unary_boundary() {
        store_v0!(t, a_parse_unary);
        run(t, 0x0032_3bd8, 800, &|c, r, seed| {
            elf_image(c);
            arm2(c);
            node_fixture(c, r);
            let first = pick_of(
                r,
                &[
                    2, 2, 2, 0xb, 0xb, 0x14, 0x15, 0x15, 0x18, 0x18, 9, 9, 0x19, 0x1a, 0x1b, 0x1c,
                    0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0, 1, 3, 7, 0x27,
                    0x30,
                ],
            );
            put32(c, PP2 + P_TOKEN, first);
            parser_text(c, r);
            let value = rf(r);
            put32(c, PP2 + P_VALUE, value);
            fill_tokens(
                c,
                r,
                &[4, 4, 2, 2, 0xa, 0xa, 0xb, 0x15, 0x18, 0x14, 9, 0x19, 0, 5],
            );
            // Two identifier entries: one defined as a constant, one as an expression.
            let (v, w) = (rf(r), 0u32);
            mk_node(c, NODES + 16 * 8, 4, v, 0, 0);
            mk_node(c, NODES + 16 * 9, 8, w, 0, 0);
            put32(c, ENTRIES + P_ENTRY_EXPR, NODES + 16 * 8);
            put32(c, ENTRIES + 0x44 + P_ENTRY_EXPR, NODES + 16 * 9);
            let cur = pick_of(r, &[0, ENTRIES, ENTRIES + 0x44]);
            put32(c, PP2 + P_CUR_IDENT, cur);
            fill_script(c, r, F2_LOOKUP_BUTTON, &[0xffff_ffff, 0xffff_ffff, 7, 3, 0]);
            fill_script(c, r, F2_LOOKUP_MODIFIER, &[0, 1, 2, 3, 4, 5, 6, 6]);
            fill_script(
                c,
                r,
                F2_LOOKUP_BUILTIN,
                &[0xffff_ffff, 0xffff_ffff, 0, 5, 12],
            );
            fill_script(
                c,
                r,
                F2_FIND_IDENTIFIER,
                &[0, ENTRIES, ENTRIES + 0x44, ENTRIES],
            );
            let nodes = node_ptrs(&[0, 1, 2, 3]);
            let mut of = nodes.clone();
            of.push(0);
            fill_script(c, r, F2_PARSE_UNARY, &of);
            fill_script(c, r, F2_PARSE_CONDITIONAL, &of);
            fill_script(c, r, F2_PARSE_FUNC2, &of);
            fill_script(c, r, F2_PARSE_FUNC1, &of);
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2]);
        });
    }

    // --- The lookups. --------------------------------------------------------------------------

    /// `padtype`, `arg0`..`arg7` and beyond, `config0`..`config22` and beyond, names that run into
    /// a letter or `_`, long numbers (the 32-bit wrap), other letter cases, and none of them.
    #[test]
    fn input_parser_lookup_builtin_name_boundary() {
        store_v0!(t, a_lookup_builtin_name);
        run_with(t, 0x0032_1880, 500, str_map, &|c, r, _| {
            elf_image(c);
            const NAMES: &[&str] = &[
                "padtype",
                "PADTYPE",
                "padtype2",
                "arg0",
                "arg7",
                "arg8",
                "ARG3",
                "arg12",
                "arg3x",
                "arg3_",
                "argx",
                "arg",
                "config0",
                "config22",
                "config23",
                "Config5_",
                "config5a",
                "config",
                "config007",
                "config9",
                "foo",
                "",
                "arg99999999999",
                "config4294967295",
                "arg4294967289",
                "arg1_2",
                "Arg5",
                "CONFIG10",
                "configx",
                "config1_",
                "pad",
                "a",
                "arg2147483647",
            ];
            let name = NAMES[r.next_u32() as usize % NAMES.len()];
            put_str(c, NAME, name);
            let junk = r.next_u32();
            args(c, &[junk, NAME]);
        });
    }

    // --- Compiling a node. ---------------------------------------------------------------------

    /// A node of any kind (0..=35: the variable chain, pad channel, built-in, constant,
    /// conditional, the binary and unary operators, kinds that fail), the destination word (-1,
    /// registers, temporaries), the room (none to plenty), the modifier, the temporary pool; the
    /// recursion and the operator emitters answer from scripts; typed and raw code buffers and
    /// parsers (the node, the entry and the pool are the parser's own).
    #[test]
    fn input_parser_emit_node_boundary() {
        store_v0!(t, a_emit_node);
        run(t, 0x0032_4678, 1500, &|c, r, seed| {
            elf_image(c);
            arm2(c);
            let kind = if r.next_u32() % 4 == 0 {
                pick_of(r, &[1, 5])
            } else {
                r.next_u32() % 37
            };
            let (a, b, d) = (
                pick_of(r, &[0, 1, 5, 0x3f, 0x4000]),
                pick_of(r, &[0, 1, 5, 5, 2]),
                r.next_u32(),
            );
            let node = NODES;
            if kind == 1 {
                // A variable: its entry's expression is a node of another kind.
                let inner = pick_of(r, &[2, 3, 4, 5, 7]);
                mk_node(c, NODES + 16, inner, a, b, d);
                put32(c, ENTRIES + P_ENTRY_EXPR, NODES + 16);
                mk_node(c, node, 1, ENTRIES, b, d);
            } else {
                let v = if kind == 4 { rf(r) } else { a };
                mk_node(c, node, kind, v, b, d);
            }
            put32(
                c,
                DSTW,
                pick_of(r, &[0xffff_ffff, 0, 3, 0x3f, 0x40, 0x8000_0000]),
            );
            for i in 0..8 {
                let v = r.next_u32();
                put32(c, CODEB + 4 * i, v);
            }
            let pool = PP2 + EMIT_POOL;
            put32(c, pool + EMIT_POOL_COUNT, pick_of(r, &[0, 1, 2, 3]));
            for i in 0..4 {
                let v = r.next_u32() % 0x40;
                put32(c, pool + EMIT_POOL_REGS + 4 * i, v);
            }
            fill_script(
                c,
                r,
                F2_EMIT_NODE,
                &[0xffff_ffff, 0, 1, 2, 3, 4, 0xfffe, 0xffff, 0x10000],
            );
            put32(c, G2_EMIT_DST, pick_of(r, &[0, 1]));
            for i in 0..4 {
                let v = pick_of(r, &[0xffff_ffff, 0, 3, 0x20, 0x40, 0x41]);
                put32(c, G2_EMIT_DST + 4 + 4 * i, v);
            }
            fill_script(c, r, F2_EMIT_BINARY, &[0xffff_ffff, 0, 3, 5, 100]);
            fill_script(c, r, F2_EMIT_UNARY, &[0xffff_ffff, 0, 3, 5, 100]);
            let cap = pick_of(r, &[0xffff_ffff, 0, 1, 2, 3, 5, 100]);
            let modifier = pick_of(r, &[0, 1, 2, 3, 4, 5, 6]);
            code_block(c, CODEB - 0x20, 0x120, seed);
            parser_block(c, PP2, (seed >> 1) % 2 == 0);
            args(c, &[PP2, node, DSTW, CODEB, cap, modifier]);
        });
    }

    // ===== List n6-input-inputparse-3: gated fakes (gate word `GATE3`). =====
    //
    // This list's fakes have their own gate (`GATE3`, armed by `arm3`), so the first two lists'
    // fakes (same override slots, `GATE` and `GATE2`) never answer for these machines and the
    // other way round. A test arms `arm2` too only for the callees `arm2` fakes (`NextToken`,
    // `AllocNode`, `FreeNode`, `Error`, `ParseConditional`, `EmitNode`) and `arm3` for the rest;
    // the slots both sets fake are never called by the same test.

    const GATE3: u32 = DATA + 0x4_1000;
    const MAGIC3: u32 = 0x3c3c_0003;
    /// Per-fake call counters (words) and answer rows (8 words each, by call index).
    const G3_COUNT: u32 = GATE3 + 0x10;
    const G3_ANS: u32 = GATE3 + 0x200;
    /// What the file loader fake answers: the data pointer and its size.
    const G3_LOAD: u32 = GATE3 + 0x800;

    const F3_OR: u32 = 0;
    const F3_AND: u32 = 1;
    const F3_CMP: u32 = 2;
    const F3_DIRECTIVE: u32 = 3;
    const F3_PROCESS_FILE: u32 = 4;
    const F3_PROCESS_TEXT: u32 = 5;
    const F3_NEW: u32 = 6;
    const F3_STOP: u32 = 7;
    const F3_LOAD: u32 = 8;

    macro_rules! fake3 {
        ($name:ident, $gen:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE3) != MAGIC3 {
                    return fall_back(c);
                }
                ($body)(c);
            }
        };
    }

    /// Count a call of fake `k`; the index of this call.
    fn bump3(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(G3_COUNT + 4 * k);
        c.bus.write32(G3_COUNT + 4 * k, n + 1);
        n
    }

    fn row3(c: &mut Cpu, k: u32, n: u32) -> u32 {
        c.bus.read32(G3_ANS + 0x20 * k + 4 * (n % 8))
    }

    /// Answer the next word of fake `k`'s row.
    fn scripted3(c: &mut Cpu, k: u32) {
        let n = bump3(c, k);
        let v = row3(c, k, n);
        answer(c, v);
    }

    /// Fill fake `k`'s row (8 words) from `of`.
    fn fill3(c: &mut Cpu, r: &mut Rng, k: u32, of: &[u32]) {
        for i in 0..8 {
            let v = pick_of(r, of);
            put32(c, G3_ANS + 0x20 * k + 4 * i, v);
        }
    }

    /// The C string at `a` (at most 0x200 bytes).
    fn cstr3(c: &mut Cpu, a: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..0x200 {
            let b = c.bus.read8(a.wrapping_add(i));
            if b == 0 {
                break;
            }
            out.push(b);
        }
        out
    }

    /// `PadDevice_StopActuators`: the queue's count (`PQ_PADS_LEN`) becomes the scripted word.
    fn f3_stop_body(c: &mut Cpu) {
        let n = bump3(c, F3_STOP);
        let v = row3(c, F3_STOP, n);
        c.bus.write32(QUEUE + PQ_PADS_LEN, v);
        answer(c, 0);
    }

    /// `Directive`: the current character (`self + 0xc`) becomes the scripted word.
    fn f3_directive_body(c: &mut Cpu) {
        let p = c.g[A0][0] as u32;
        let n = bump3(c, F3_DIRECTIVE);
        let v = row3(c, F3_DIRECTIVE, n);
        c.bus.write32(p + PP_CHAR, v);
        answer(c, 0);
    }

    /// `ProcessFile`: the preprocessor's length word (`self + 0`) becomes the scripted word.
    fn f3_process_file_body(c: &mut Cpu) {
        let p = c.g[A0][0] as u32;
        let n = bump3(c, F3_PROCESS_FILE);
        let v = row3(c, F3_PROCESS_FILE, n);
        c.bus.write32(p, v);
        answer(c, 0);
    }

    /// `EAFile_LoadFileGetSizeEx(name, &size, 0)`: the first call loads the fixture's data
    /// (pointer, size), later ones nothing.
    fn f3_load_body(c: &mut Cpu) {
        let size_at = c.g[A1][0] as u32;
        let n = bump3(c, F3_LOAD);
        let (ptr, size) = if n == 0 {
            (c.bus.read32(G3_LOAD), c.bus.read32(G3_LOAD + 4))
        } else {
            (0, 0)
        };
        c.bus.write32(size_at, size);
        answer(c, ptr);
    }

    /// `sprintf(dst, "%s%s", a, b)`.
    fn f3_sprintf_body(c: &mut Cpu) {
        let dst = c.g[A0][0] as u32;
        let (a, b) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
        let mut text = cstr3(c, a);
        text.extend(cstr3(c, b));
        for (i, ch) in text.iter().enumerate() {
            c.bus.write8(dst + i as u32, *ch);
        }
        c.bus.write8(dst + text.len() as u32, 0);
        answer(c, text.len() as u32);
    }

    fn f3_strcmp_body(c: &mut Cpu) {
        let (a, b) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let (x, y) = (cstr3(c, a), cstr3(c, b));
        let v = match x.cmp(&y) {
            std::cmp::Ordering::Less => -1i32,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        };
        answer(c, v as u32);
    }

    /// `strrchr(s, ch)`: the last `ch` in `s`, or 0.
    fn f3_strrchr_body(c: &mut Cpu) {
        let (s, ch) = (c.g[A0][0] as u32, c.g[A1][0] as u8);
        let text = cstr3(c, s);
        let at = text.iter().rposition(|b| *b == ch);
        answer(c, at.map_or(0, |i| s + i as u32));
    }

    /// `strncpy(dst, src, n)`: copies up to the NUL, pads with zeros up to `n`.
    fn f3_strncpy_body(c: &mut Cpu) {
        let (dst, src, n) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            (c.g[A2][0] as u32).min(0x200),
        );
        let text = cstr3(c, src);
        for i in 0..n {
            let b = text.get(i as usize).copied().unwrap_or(0);
            c.bus.write8(dst + i, b);
        }
        answer(c, dst);
    }

    fn f3_strcpy_body(c: &mut Cpu) {
        let (dst, src) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let text = cstr3(c, src);
        for (i, ch) in text.iter().enumerate() {
            c.bus.write8(dst + i as u32, *ch);
        }
        c.bus.write8(dst + text.len() as u32, 0);
        answer(c, dst);
    }

    fn f3_memcpy_body(c: &mut Cpu) {
        let (d, s, n) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            (c.g[A2][0] as u32).min(0x100),
        );
        for i in 0..n {
            let b = c.bus.read8(s + i);
            c.bus.write8(d + i, b);
        }
        answer(c, d);
    }

    /// Math fakes: `f0 = f12 ^ constant` (the argument decides the result).
    fn f3_math(c: &mut Cpu, k: u32) {
        c.f[0] = c.f[12] ^ k;
        c.pc = c.g[RA][0] as u32;
    }

    fake3!(
        f3_or,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| { scripted3(c, F3_OR) }
    );
    fake3!(
        f3_and,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted3(c, F3_AND)
    );
    fake3!(
        f3_cmp,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted3(c, F3_CMP)
    );
    fake3!(
        f3_statement,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| fake_next_token_body(c)
    );
    fake3!(
        f3_directive,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_directive_body(c)
    );
    fake3!(
        f3_process_file,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_process_file_body(c)
    );
    fake3!(
        f3_process_text,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted3(c, F3_PROCESS_TEXT)
    );
    fake3!(
        f3_marker,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| answer(c, 0)
    );
    fake3!(
        f3_new,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| scripted3(c, F3_NEW)
    );
    fake3!(
        f3_free,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| answer(c, 0)
    );
    fake3!(
        f3_stop,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_stop_body(c)
    );
    fake3!(
        f3_load,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_load_body(c)
    );
    fake3!(
        f3_sprintf,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_sprintf_body(c)
    );
    fake3!(
        f3_strcmp,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_strcmp_body(c)
    );
    fake3!(
        f3_strrchr,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_strrchr_body(c)
    );
    fake3!(
        f3_strncpy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_strncpy_body(c)
    );
    fake3!(
        f3_strcpy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_strcpy_body(c)
    );
    fake3!(
        f3_memcpy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_memcpy_body(c)
    );
    fake3!(
        f3_atan,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_math(c, 0x1111_1111)
    );
    fake3!(
        f3_sin,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_math(c, 0x2222_2222)
    );
    fake3!(
        f3_cos,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_math(c, 0x0444_4444)
    );
    fake3!(
        f3_log,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_math(c, 0x0555_5555)
    );
    fake3!(
        f3_exp,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| f3_math(c, 0x0666_6666)
    );

    /// Hook this list's fakes into the override slots (once per process) and gate them on for
    /// this machine.
    fn arm3(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 23] = [
            (0x0032_33b8, f3_or),
            (0x0032_3540, f3_and),
            (0x0032_36d8, f3_cmp),
            (0x0032_30e0, f3_statement),
            (0x0032_66e8, f3_directive),
            (0x0032_6078, f3_process_file),
            (0x0032_6150, f3_process_text),
            (0x0032_6430, f3_marker),
            (0x0031_7e30, f3_new),
            (0x0031_7e98, f3_free),
            (0x0032_6cf0, f3_stop),
            (0x003e_1a10, f3_load),
            (0x0041_7828, f3_sprintf),
            (0x0041_65a8, f3_strcmp),
            (0x0041_acc0, f3_strrchr),
            (0x0041_6ce0, f3_strncpy),
            (0x0041_66f4, f3_strcpy),
            (0x0041_605c, f3_memcpy),
            (0x0031_c228, f3_atan),
            (0x0031_bf60, f3_sin),
            (0x0031_c040, f3_cos),
            (0x0040_da10, f3_log),
            (0x0040_d758, f3_exp),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE3, MAGIC3);
    }

    /// The parser fixture of the expression tests: the real constants (`.rodata`, the gp literals),
    /// the `arm2` and `arm3` fakes, eight nodes.
    fn parse3_fixture(c: &mut Cpu, r: &mut Rng) {
        elf_image(c);
        arm2(c);
        arm3(c);
        node_fixture(c, r);
    }

    /// The eight fixture nodes and the end (0), as answers of a scripted operand parser.
    fn node_answers(of: &[u32]) -> Vec<u32> {
        let mut v = node_ptrs(of);
        v.push(0);
        v
    }

    /// Every path of the conditional: no condition, no `?`, the "then" failing, a missing `:`, the
    /// "else" failing, a constant condition (non-zero and zero, so each branch is kept), a
    /// non-constant one (the select node).
    #[test]
    fn input_parser_parse_conditional_boundary() {
        store_v0!(t, a_parse_conditional);
        run(t, 0x0032_3268, 800, &|c, r, seed| {
            parse3_fixture(c, r);
            let of = node_answers(&[0, 1, 2, 3, 4, 5, 6, 7]);
            fill3(c, r, F3_OR, &of);
            fill_script(c, r, F2_PARSE_CONDITIONAL, &of);
            let first = pick_of(r, &[6, 6, 6, 6, 0, 2]);
            put32(c, PP2 + P_TOKEN, first);
            fill_tokens(c, r, &[7, 7, 7, 6, 0, 2]);
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2]);
        });
    }

    /// `a || b ...`: constants (zero and non-zero: the chain turns 1.0, a zero one disappears), a
    /// constant on one side of a non-constant, two non-constants (the `||` node), a failing
    /// operand, no operator at all.
    #[test]
    fn input_parser_parse_logical_or_boundary() {
        store_v0!(t, a_parse_logical_or);
        run(t, 0x0032_33b8, 1000, &|c, r, seed| {
            parse3_fixture(c, r);
            let of = node_answers(&[0, 1, 2, 3, 4, 5, 6, 7]);
            fill3(c, r, F3_AND, &of);
            let first = pick_of(r, &[0xc, 0xc, 0xc, 0, 2]);
            put32(c, PP2 + P_TOKEN, first);
            fill_tokens(c, r, &[0xc, 0xc, 0xc, 0xd, 0]);
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2]);
        });
    }

    /// `a && b ...`: as the `||` level (a zero constant makes the chain 0, a non-zero one drops
    /// out and turns a constant left into 1.0).
    #[test]
    fn input_parser_parse_logical_and_boundary() {
        store_v0!(t, a_parse_logical_and);
        run(t, 0x0032_3540, 1000, &|c, r, seed| {
            parse3_fixture(c, r);
            let of = node_answers(&[0, 1, 2, 3, 4, 5, 6, 7]);
            fill3(c, r, F3_CMP, &of);
            let first = pick_of(r, &[0xd, 0xd, 0xd, 0, 2]);
            put32(c, PP2 + P_TOKEN, first);
            fill_tokens(c, r, &[0xd, 0xd, 0xd, 0xc, 0]);
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2]);
        });
    }

    /// `FreeNode(p, node)` takes no float: the FPU register the old `atan2` fold computed in
    /// (`f12`, not reproduced) is not compared.
    fn free_node_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            PARSER_FREE_NODE => Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0]),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Both operands constants (min, max, pow, atan2 with `b` zero, negative and positive and `a`
    /// of each sign, an op that is none of them), non-constants (the binary node), each of the
    /// three errors and the failing operands; typed and raw parsers.
    #[test]
    fn input_parser_parse_function_2_boundary() {
        store_v0!(t, a_parse_function_2);
        run_with(t, 0x0032_4138, 2000, free_node_map, &|c, r, seed| {
            parse3_fixture(c, r);
            let of = node_answers(&[0, 2, 4, 6, 0, 2, 4, 6, 1, 3]);
            fill_script(c, r, F2_PARSE_CONDITIONAL, &of);
            let first = pick_of(r, &[9, 9, 9, 9, 9, 0, 1]);
            put32(c, PP2 + P_TOKEN, first);
            let (comma, close) = (
                pick_of(r, &[8, 8, 8, 8, 8, 10, 0]),
                pick_of(r, &[10, 10, 10, 10, 10, 8, 0]),
            );
            put32(c, G2_TOK, comma);
            put32(c, G2_TOK + 4, close);
            let op = pick_of(
                r,
                &[
                    0x14, 0x15, 0x16, 0x17, 0x14, 0x15, 0x16, 0x17, 0x13, 0x18, 2,
                ],
            );
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2, op]);
        });
    }

    /// Every folding op 0x18..=0x21 on constants (random floats, also NaN bits), ops that fold
    /// nothing, non-constants (the unary node), the missing `(` and `)`, a failing operand.
    #[test]
    fn input_parser_parse_function_1_boundary() {
        store_v0!(t, a_parse_function_1);
        run(t, 0x0032_4398, 2500, &|c, r, seed| {
            parse3_fixture(c, r);
            let of = node_answers(&[0, 2, 4, 6, 0, 2, 4, 6, 1, 3]);
            fill_script(c, r, F2_PARSE_CONDITIONAL, &of);
            let first = pick_of(r, &[9, 9, 9, 9, 9, 9, 9, 0, 1]);
            put32(c, PP2 + P_TOKEN, first);
            let close = pick_of(r, &[10, 10, 10, 10, 10, 10, 8, 0]);
            put32(c, G2_TOK, close);
            let op = if r.next_u32() % 6 == 0 {
                pick_of(r, &[0x17, 0x22, 0x30, 2, 0])
            } else {
                0x18 + r.next_u32() % 10
            };
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2, op]);
        });
    }

    /// The emitters' fixture: a node with two operands, the destination word, the code buffer, the
    /// register pool, the operand emitter's word counts (by call index; negative ones fail) and
    /// the result slots it writes (below and above 0x40, and -1).
    fn emit3_fixture(c: &mut Cpu, r: &mut Rng) {
        arm2(c);
        let (a, b) = (r.next_u32(), r.next_u32());
        mk_node(c, NODES, 6, a, b, 0);
        let dst = pick_of(r, &[0xffff_ffff, 0, 3, 0x3f, 0x40, 0x8000_0000]);
        put32(c, DSTW, dst);
        for i in 0..8 {
            let v = r.next_u32();
            put32(c, CODEB + 4 * i, v);
        }
        let pool = PP2 + EMIT_POOL;
        let count = pick_of(r, &[0, 1, 2, 3]);
        put32(c, pool + EMIT_POOL_COUNT, count);
        for i in 0..4 {
            let v = r.next_u32() % 0x40;
            put32(c, pool + EMIT_POOL_REGS + 4 * i, v);
        }
        fill_script(c, r, F2_EMIT_NODE, &[0xffff_ffff, 0, 1, 2, 3, 4, 5]);
        let flag = pick_of(r, &[0, 1, 1]);
        put32(c, G2_EMIT_DST, flag);
        for i in 0..4 {
            let v = pick_of(r, &[0xffff_ffff, 0, 3, 0x20, 0x40, 0x41, 0x3f]);
            put32(c, G2_EMIT_DST + 4 + 4 * i, v);
        }
    }

    /// Either operand failing, the slots given back (also none), a destination from the pool, none
    /// left in the pool, no room (`cap` <= 0 after the operands), and the emitted word.
    #[test]
    fn input_parser_emit_binary_op_boundary() {
        store_v0!(t, a_emit_binary_op);
        run(t, 0x0032_4ec8, 2000, &|c, r, seed| {
            emit3_fixture(c, r);
            code_block(c, CODEB - 0x20, 0x120, seed);
            parser_block(c, PP2, (seed >> 1) % 2 == 0);
            let cap = pick_of(r, &[0xffff_ffff, 0, 1, 2, 3, 5, 100]);
            let (op, modifier) = (r.next_u32(), pick_of(r, &[0, 1, 5, 6]));
            args(c, &[PP2, NODES, DSTW, CODEB, cap, op, modifier]);
        });
    }

    /// As the binary emitter, for the one operand.
    #[test]
    fn input_parser_emit_unary_op_boundary() {
        store_v0!(t, a_emit_unary_op);
        run(t, 0x0032_50d8, 2000, &|c, r, seed| {
            emit3_fixture(c, r);
            code_block(c, CODEB - 0x20, 0x120, seed);
            parser_block(c, PP2, (seed >> 1) % 2 == 0);
            let cap = pick_of(r, &[0xffff_ffff, 0, 1, 2, 3, 5, 100]);
            let (op, modifier) = (r.next_u32(), pick_of(r, &[0, 1, 5, 6]));
            args(c, &[PP2, NODES, DSTW, CODEB, cap, op, modifier]);
        });
    }

    /// A token script ending in 0: the statements parsed until then (none when the first token
    /// is 0).
    #[test]
    fn input_parser_parse_all_boundary() {
        run(a_parse_all, 0x0032_3098, SEEDS, &|c, r, seed| {
            arm2(c);
            arm3(c);
            fill_tokens(c, r, &[2, 2, 5, 0, 3, 9]);
            parser_block(c, PP2, seed % 2 == 0);
            args(c, &[PP2]);
        });
    }

    /// The preprocessor object with a roomy output buffer (nothing grows).
    fn pp3_fixture(c: &mut Cpu) {
        put32(c, PP + PP_LEN, 0);
        put32(c, PP + PP_CAP, 0x400);
        put32(c, PP + PP_BUF, BUF);
    }

    /// Every opening character (blanks and then each of the others, `#` and its directive, `//`
    /// and `/*` comments, a plain `/`, ordinary text up to the newline, the end of the input at each
    /// point); the directive answers with a new current character.
    #[test]
    fn input_preproc_process_text_boundary() {
        store_v0!(t, a_process_text);
        run(t, 0x0032_6150, 1000, &|c, r, _| {
            arm3(c);
            pp3_fixture(c);
            const TEXTS: &[&str] = &[
                "",
                " x",
                "\t\r a",
                "# include\n",
                "/ x\n",
                "// c\nz",
                "/* c */ y",
                "/* open",
                "//",
                "ab\ncd",
                "/*\n*/z",
                "  ",
                "x/y",
                "\n",
                "*",
                "a",
            ];
            let text = TEXTS[r.next_u32() as usize % TEXTS.len()];
            cursor_fixture(c, r, text);
            let ch = pick_of(
                r,
                &[
                    0x20,
                    9,
                    0xd,
                    0x23,
                    0x2f,
                    0x41,
                    0xa,
                    0xffff_ffff,
                    0xe9,
                    0x2f,
                    0x23,
                    0x20,
                ],
            );
            put32(c, PP + PP_CHAR, ch);
            fill3(c, r, F3_DIRECTIVE, &[0xffff_ffff, 0x41, 0xa, 0x20]);
            let (a, b) = (r.next_u32(), r.next_u32());
            args(c, &[PP, CUR, a, b]);
        });
    }

    /// Newlines (counted, written, a comment with one writes no space at its end), a lone `*`, `**/`,
    /// the end of the input inside the comment (the stub).
    #[test]
    fn input_preproc_skip_block_comment_boundary() {
        run(a_skip_block_comment, 0x0032_64b0, SEEDS, &|c, r, _| {
            pp3_fixture(c);
            const TEXTS: &[&str] = &[
                "",
                "*/",
                "x*/",
                "ab\ncd*/",
                "a * b */ z",
                "**/",
                "no end",
                "\n\n*/",
                "*",
                "/",
                "a\n",
                "*x*/",
            ];
            let text = TEXTS[r.next_u32() as usize % TEXTS.len()];
            cursor_fixture(c, r, text);
            let ch = pick_of(r, &[0x41, 0xa, 0xffff_ffff, 0x2a, 0x2f, 0xe9]);
            put32(c, PP + PP_CHAR, ch);
            let (a, b) = (r.next_u32(), r.next_u32());
            args(c, &[PP, CUR, a, b]);
        });
    }

    #[test]
    fn input_preproc_empty_stub_boundary() {
        run(a_empty_stub, 0x0032_6a20, 20, &|_c, _r, _| {});
    }

    /// The cursor of a directive: `text`, read up to its first character (the current one).
    fn directive_fixture(c: &mut Cpu, r: &mut Rng, text: &str) {
        put_str(c, TEXT, text);
        let len = text.len() as u32;
        put32(c, CUR + CUR_START, TEXT);
        put32(c, CUR + CUR_LEN, len);
        put32(c, CUR + CUR_PTR, TEXT + len.min(1));
        let line = r.next_u32() % 50;
        put32(c, CUR + CUR_LINE, line);
        let first = text.bytes().next().map_or(0xffff_ffff, |b| b as u32);
        put32(c, PP + PP_CHAR, first);
    }

    /// `include "file"` with the closing line ends (newline: counted; the end of the input), blanks
    /// around, an empty name; every error: nothing after `#`, an unknown or empty word, a long
    /// word, no quote, a newline or the end inside the name, text after the name.
    #[test]
    fn input_preproc_directive_boundary() {
        // `Directive` is void: `v0` is a leftover of its last callee, not an output.
        run(a_directive, 0x0032_66e8, 1200, &|c, r, _| {
            elf_image(c);
            arm3(c);
            pp3_fixture(c);
            put_str(c, STR_INCLUDE, "include");
            const TEXTS: &[&str] = &[
                "include \"a.txt\"\n",
                " include \"a.txt\"",
                "include \"a.txt\" x\n",
                "include a\n",
                "include \"unterminated",
                "include \"a\nb\"\n",
                "define x\n",
                "",
                "   ",
                "x",
                "includeeeeeeeeeeeeeeeeeee \"a\"",
                "include\t\"b/c.txt\"  \r\n",
                "include \"\"\n",
                "include \"a.txt\"",
                "1abc",
                "\n",
                "includ \"a\"\n",
                "include",
            ];
            let text = TEXTS[r.next_u32() as usize % TEXTS.len()];
            directive_fixture(c, r, text);
            put_str(c, NAME, "dir/");
            put_str(c, NAME + 0x40, "main.txt");
            fill3(c, r, F3_PROCESS_FILE, &[0, 5, 0x40]);
            args(c, &[PP, CUR, NAME, NAME + 0x40]);
        });
    }

    /// The loaded data empty or not (the free), the lines processed until the scripted 0.
    #[test]
    fn input_preproc_process_file_boundary() {
        run(a_process_file, 0x0032_6078, 500, &|c, r, _| {
            arm3(c);
            pp3_fixture(c);
            put_str(c, NAME, "dir/");
            put_str(c, NAME + 0x40, "file.txt");
            put_str(c, TEXT, "abc");
            let (ptr, size) = pick_of_pair(r, &[(0, 0), (TEXT, 3), (TEXT, 0), (TEXT, 3)]);
            put32(c, G3_LOAD, ptr);
            put32(c, G3_LOAD + 4, size);
            fill3(c, r, F3_PROCESS_TEXT, &[1, 1, 0]);
            // Whatever the row holds, the eighth answer ends the loop.
            put32(c, G3_ANS + 0x20 * F3_PROCESS_TEXT + 4 * 7, 0);
            args(c, &[PP, NAME, NAME + 0x40]);
        });
    }

    fn pick_of_pair(r: &mut Rng, of: &[(u32, u32)]) -> (u32, u32) {
        of[r.next_u32() as usize % of.len()]
    }

    /// Paths with and without a `/` (and an empty one), the work buffer present or not (the free),
    /// the output lengths from 0 up to the copy's limit.
    #[test]
    fn input_preproc_run_boundary() {
        store_v0!(t, a_run);
        run(t, 0x0032_5f48, 600, &|c, r, _| {
            arm3(c);
            const PATHS: &[&str] = &["dir/sub/file.txt", "file.txt", "/x", "dir/", ""];
            let path = PATHS[r.next_u32() as usize % PATHS.len()];
            put_str(c, NAME, path);
            let (work, copy) = (
                pick_of(r, &[0, NEWMEM + 0x2000, NEWMEM + 0x2800]),
                pick_of(r, &[NEWMEM + 0x1000, NEWMEM + 0x1800]),
            );
            put32(c, G3_ANS + 0x20 * F3_NEW, work);
            put32(c, G3_ANS + 0x20 * F3_NEW + 4, copy);
            let len = pick_of(r, &[0, 5, 0x40, 0x100, 0x7f]);
            put32(c, G3_ANS + 0x20 * F3_PROCESS_FILE, len);
            for i in 0..0x40 {
                let v = r.next_u32();
                put32(c, NEWMEM + 0x2000 + 4 * i, v);
                put32(c, NEWMEM + 0x2800 + 4 * i, v);
            }
            args(c, &[PP, NAME, OUT]);
        });
    }

    /// No devices, negative, several; the count answered anew by each call (shrinking it).
    #[test]
    fn pad_queue_stop_all_actuators_boundary() {
        run(a_stop_all_actuators, 0x0032_6ae0, SEEDS, &|c, r, _| {
            arm3(c);
            let n = pick_of(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, QUEUE + PQ_PADS_LEN, n);
            for i in 0..4 {
                put32(c, QUEUE + PQ_PADS + 4 * i, DEVICE + 0x40 * i);
            }
            fill3(c, r, F3_STOP, &[0, 1, 2, 3, 4, 4, 0xffff_ffff]);
            args(c, &[QUEUE]);
        });
    }

    #[test]
    fn pad_device_get_num_actuators_boundary() {
        store_v0!(t, a_get_num_actuators);
        run(t, 0x0032_7800, 20, &|c, r, _| {
            let a = r.next_u32();
            args(c, &[a]);
        });
    }

    #[test]
    fn pad_device_set_actuator_boundary() {
        run(a_set_actuator, 0x0032_7808, 20, &|c, r, _| {
            let (a, b) = (r.next_u32(), r.next_u32());
            args(c, &[a, b]);
            c.f[12] = rf(r);
        });
    }

    #[test]
    fn ps2_pad_get_num_actuators_boundary() {
        store_v0!(t, a_ps2_pad_get_num_actuators);
        run(t, 0x0032_7738, 20, &|c, r, _| {
            let a = r.next_u32();
            args(c, &[a]);
        });
    }
}

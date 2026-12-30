//! `src/input/inputmap.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-input-inputmap-1`): the input map (`cInputMap`: the compiled statement table and its
//! evaluation through the input VM), the pad's debounce and auto-repeat (`cInputPad::update`)
//! and the parser's small helpers (`cInputMapParser`: node pool, error report, statement skip,
//! button names).
//!
//! The map header is typed ([`InputMap`]); its code buffers ("TempOpCodes", "InputOpCodes") and
//! its statement offsets ("InputMapTable") are typed arrays (`crate::vmdata`: `OpCodes`,
//! `MapOffsets`), adopted here at their creators (`init`, `CompileEntry`, `purgeMapFile`) and
//! written back when the block is freed. The pad is typed (`crate::pad`). The parser (0x109ec
//! bytes: the file cursor, the error state, the 0x800 parse nodes of 16 bytes and the stack of
//! free register ids) is three typed parts (`crate::vmdata`: `InputParser`, `ParseNodes`,
//! `Identifiers`), reached through the helpers there (the typed part when one holds the address,
//! else the guest bytes); a node pointer stays the guest address. The parser's helpers here read
//! and write it only through them, and hand its bytes to the formatters through windows.
//!
//! Calls into code that is still register-level (the allocator, the EA memory helpers, libc, the
//! parser's token reader and statement compiler) stay `gcall`s by address, as do the calls
//! between functions of this file (so the call logs match the old bodies').
//!
//! `cInputExec` (the VM state) is a Rust value ([`InputExec`]) of the four `getValue*` /
//! `getState*`: zeroed, with the modifier and (`1` variants) the config values `f12..f19` in
//! `Config[1..9]`; the statement's words are copied once and the VM runs natively on them
//! (`crate::inputparse::vm_run`).
//!
//! Floats: the pad's pressed test (`0 < value`) and the bool variants' zero test go through
//! [`FpuF32`] (`c.lt.s` / `c.eq.s` ordering: denormals as zero, NaN by sign-magnitude key).
//! The pad's timers are authored in 60 Hz frames (3, 24, 12) and converted with the tick rate
//! the application manager holds (exact at 60), as the old body did.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames,
//! the callee-saved register spills and the scratch values (and FCC bits) the old bodies left
//! in registers.

use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::pad::{self, MAX_BUTTONS};
use crate::ps2f::FpuF32;
use crate::vmdata::{
    InputExec, NODE_COUNT, NODES_OFFSET, ParseNode, ParseNodes, adopt_map_offsets, adopt_opcodes,
    adopt_parser, eq_ignore_case_n, guest_cstr, map_offset, node, node_addr, read_parser,
    set_map_offset, statement_words, with_identifiers, with_node, with_parser,
};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Bus, Cpu, GuestObject};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemSet(dst, value, bytes)`.
#[cfg(test)]
const EA_MEM_SET: u32 = 0x003e_6448;
/// `memset(dst, value, bytes)`: `newParseNode`'s clear, now a typed one (tests only).
#[cfg(test)]
const MEMSET: u32 = 0x0041_6210;
const SPRINTF: u32 = 0x0041_7828;
const VSPRINTF: u32 = 0x0041_86c8;
/// `EAFile_LoadFileGetSizeEx(path, &size, align)`: the loaded buffer.
const EA_FILE_LOAD_GET_SIZE_EX: u32 = 0x003e_1a10;

// --- Guest data. -------------------------------------------------------------------------------

// The map's guest layout (`cInputMap`; [`InputMap`] is its typed state). Only the fixtures and
// the view use it.
const IM_COUNT: u32 = 0x0;
const IM_OFFSETS: u32 = 0x4;
const IM_PARSER: u32 = 0x8;
const IM_CAP: u32 = 0xc;
const IM_USED: u32 = 0x10;
const IM_CODE: u32 = 0x14;

/// `cInputMap` as typed state (`docs/plans/typed-state.md`): the statement count, the guest
/// offsets table (one word per statement: its first code word, -1 when not compiled), the parser
/// while the map file is read, and the compiled code buffer (capacity and words used). The
/// tables stay guest buffers (the input VM reads the code); the header is a Rust value per map,
/// its guest block (0x18 bytes, tag "InputMap") the handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputMap {
    pub count: u32,
    pub offsets: u32,
    pub parser: u32,
    pub cap: u32,
    pub used: u32,
    pub code: u32,
}

impl GuestObject for InputMap {
    fn load(bus: &mut Bus, addr: u32) -> Self {
        let w = |bus: &mut Bus, o: u32| bus.read32(addr.wrapping_add(o));
        InputMap {
            count: w(bus, IM_COUNT),
            offsets: w(bus, IM_OFFSETS),
            parser: w(bus, IM_PARSER),
            cap: w(bus, IM_CAP),
            used: w(bus, IM_USED),
            code: w(bus, IM_CODE),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (o, v) in [
            (IM_COUNT, self.count),
            (IM_OFFSETS, self.offsets),
            (IM_PARSER, self.parser),
            (IM_CAP, self.cap),
            (IM_USED, self.used),
            (IM_CODE, self.code),
        ] {
            bus.write32(addr.wrapping_add(o), v);
        }
    }
}

/// The map at `addr`, to change (loaded from its block the first time).
fn map(c: &mut Cpu, addr: u32) -> &mut InputMap {
    c.object::<InputMap>(addr)
}

/// The map at `addr`, read (a block no typed code has written is read as it is).
fn read_map(c: &mut Cpu, addr: u32) -> InputMap {
    c.read_object::<InputMap, _>(addr, |m| *m)
}

// The pad's guest layout (`cInputPad`, `crate::pad` is its typed state): the button count, then
// the buttons. Only the fixtures write it.
#[cfg(test)]
const PAD_COUNT: u32 = 0x0;
#[cfg(test)]
const PAD_BUTTONS: u32 = 0x4;
#[cfg(test)]
const BUTTON_SIZE: u32 = 0x1c;
// A button: the value, the pressed and released edges, the held state, the auto-repeat flag
// and timer, and the frames since the last edge.
#[cfg(test)]
const B_VALUE: u32 = 0x0;
#[cfg(test)]
const B_PRESSED: u32 = 0x4;
#[cfg(test)]
const B_RELEASED: u32 = 0x8;
#[cfg(test)]
const B_HELD: u32 = 0xc;
#[cfg(test)]
const B_REPEAT: u32 = 0x10;
#[cfg(test)]
const B_TIMER: u32 = 0x14;
#[cfg(test)]
const B_SETTLE: u32 = 0x18;

/// Frames after an edge during which a button's value is not compared, the first auto-repeat
/// delay and the repeat period (60 Hz frames).
const SETTLE_FRAMES: u32 = 3;
const REPEAT_DELAY_FRAMES: u32 = 0x18;
const REPEAT_PERIOD_FRAMES: u32 = 0xc;

// The parser (`cInputMapParser`, 0x109ec bytes; `crate::vmdata::InputParser` and its two other
// parts). `FileName` (`InputParser::file_name`), which the error report hands to `sprintf`.
const PR_FILE_NAME: u32 = 0xc;
/// The fields the fixtures write raw (before they adopt the parser): `LineNumber`, `ErrorFlag`,
/// `CurrentToken` (0 is the end of the file, 5 the semicolon), `TokenText`, `FreeParseNodes` (the
/// head of the free node list, linked through each node's first operand), `NumIdentifiers` and
/// `NumFreeRegisters` (and `IsLineStart`).
#[cfg(test)]
const PR_LINE: u32 = 0x8c;
#[cfg(test)]
const PR_LINE_START: u32 = 0x90;
#[cfg(test)]
const PR_ERROR: u32 = 0x94;
#[cfg(test)]
const PR_TOKEN: u32 = 0x98;
#[cfg(test)]
const PR_TOKEN_TEXT: u32 = 0x9c;
#[cfg(test)]
const PR_FREE_NODES: u32 = 0xe0;
#[cfg(test)]
const PR_NUM_IDENTIFIERS: u32 = crate::vmdata::IDENTIFIERS_OFFSET;
#[cfg(test)]
const PR_NUM_FREE_REGS: u32 = 0x109e8;
const PARSER_SIZE: u32 = 0x109ec;
const TOKEN_EOF: u32 = 0;
const TOKEN_SEMICOLON: u32 = 5;
/// A parse node's type word and its operands (tests only: the code uses `ParseNode`).
#[cfg(test)]
const NODE_TYPE: u32 = 0x0;
#[cfg(test)]
const NODE_CHILD: u32 = 0x4;
/// The number of children each parse node type owns (the old jump table at `0x48dd50`):
/// the unary nodes, the binary ones, the selection and the leaves. Types from 0x22 are leaves.
const NODE_CHILDREN: [u8; 0x22] = [
    0, 0, 0, 0, 0, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 2, 2, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1,
];

// The allocation tags, the `"%s(%d): "` format and the `"button"` prefix.
const TAG_OFFSETS: u32 = 0x0048_dd00;
const TAG_PARSER: u32 = 0x0048_dd10;
const TAG_CODE: u32 = 0x0048_dd20;
const TAG_OPCODES: u32 = 0x0048_dd30;
const FMT_FILE_LINE: u32 = 0x0048_dd40;
const BUTTON_PREFIX: u32 = 0x004a_3ef0;

/// The button numbers from this one up are not buttons.
const BUTTON_LIMIT: i32 = 924;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The bytes the name readers take at a time through a window.
const TEXT_CHUNK: u32 = 0x40;

/// A C string at a guest address that may lie in a typed part (the parser's token text, an
/// identifier's name), read as far as its reader looks: a chunk at a time, through windows on
/// the typed objects holding the bytes.
struct GuestText {
    addr: u32,
    bytes: Vec<u8>,
}

impl GuestText {
    fn new(addr: u32) -> Self {
        GuestText {
            addr,
            bytes: Vec::new(),
        }
    }

    /// The byte `i` of the string (bytes past its NUL are what is there, as a raw read).
    fn byte(&mut self, c: &mut Cpu, i: u32) -> u8 {
        while i as usize >= self.bytes.len() {
            let at = self.addr.wrapping_add(self.bytes.len() as u32);
            let chunk = c.peek_span(at, TEXT_CHUNK, |c| {
                c.bus.read_bytes(at, TEXT_CHUNK as usize)
            });
            self.bytes.extend(chunk);
        }
        self.bytes[i as usize]
    }
}

use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::tick::ticks_from_frames60;

// --- The input map. ----------------------------------------------------------------------------

/// `void cInputMap::init(int count)` (0x320ca0, `InputMap_Init`): size the map, allocate the
/// `count` word offsets table and fill it with -1; no parser, no statements, no code buffer.
/// The table is adopted after the fill (`MapOffsets`).
pub fn init(c: &mut Cpu, this: u32, count: u32) -> R<()> {
    map(c, this).count = count;
    let offsets = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        count.wrapping_shl(2),
        TAG_OFFSETS,
        0,
        0,
    )?;
    let m = map(c, this);
    m.offsets = offsets;
    let bytes = m.count.wrapping_shl(2);
    ssx3_game_libc::mem::call_ea_mem_set(c, offsets, 0xffff_ffff, bytes)?;
    adopt_map_offsets(c, offsets);
    let m = map(c, this);
    m.used = 0;
    m.code = 0;
    m.cap = 0;
    Ok(())
}

/// `void cInputMap::purgeMapFile()` (0x320f10, `InputMap_FinalizeOpcodes`): delete the parser,
/// copy the `used` words of the code buffer into a buffer of exactly that size, free the old
/// buffer and set the capacity to `used`. The copy reads the old buffer's guest bytes, written
/// back from its typed array first (a window opens no array); the new buffer is adopted after it
/// (`OpCodes`).
pub fn finalize_opcodes(c: &mut Cpu, this: u32) -> R<()> {
    let parser = map(c, this).parser;
    if parser != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, parser)?;
    }
    let m = map(c, this);
    m.parser = 0;
    let used = m.used;
    let copy = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        used.wrapping_shl(2),
        TAG_OPCODES,
        0,
        0,
    )?;
    let m = *map(c, this);
    let bytes = m.used.wrapping_shl(2);
    c.sync_object(m.code);
    c.peek_span(m.code, bytes, |c| {
        ssx3_game_libc::mem::call_ea_mem_copy(c, copy, m.code, bytes)
    })?;
    adopt_opcodes(c, copy);
    if m.code != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, m.code)?;
    }
    let m = map(c, this);
    m.code = copy;
    m.cap = m.used;
    Ok(())
}

/// The statement `id`'s code: `code + 4 * offsets[id]`.
fn statement_code(c: &mut Cpu, this: u32, id: u32) -> u32 {
    let m = read_map(c, this);
    let offset = map_offset(c, m.offsets, id);
    m.code.wrapping_add(offset.wrapping_shl(2))
}

/// Run the statement `id` on a VM state `exec`: the statement's words are copied once, the VM
/// runs natively on them; the value is the VM's float result (temp 0).
fn run_statement(c: &mut Cpu, this: u32, id: u32, mut exec: InputExec) -> R<FpuF32> {
    let code = statement_code(c, this, id);
    let words = statement_words(c, code);
    crate::inputparse::vm_run(c, &mut exec, &words)
}

/// `float cInputMap::getValue(cInputPad* pad, int id)` (0x320fa8, `InputMap_EvalFloat`): run a
/// fresh VM (modifier 0, the pad) over the statement's code, the value is the VM's float result.
pub fn eval_float(c: &mut Cpu, this: u32, pad: u32, id: u32) -> R<FpuF32> {
    run_statement(c, this, id, InputExec::new(0, pad))
}

/// `bool cInputMap::getState(cInputPad* pad, int id)` (0x321108, `InputMap_EvalBool`): whether
/// the statement's value is not 0.0.
pub fn eval_bool(c: &mut Cpu, this: u32, pad: u32, id: u32) -> R<bool> {
    let value = eval_float(c, this, pad, id)?;
    Ok(!value.eq_s(FpuF32::ZERO))
}

/// The VM with its modifier and the eight config values (`Config[1..9]`), the statement run:
/// the shared body of `getValue1` and `getState1`.
fn eval_with_config(
    c: &mut Cpu,
    this: u32,
    pad: u32,
    id: u32,
    modifier: u32,
    config: [u32; 8],
) -> R<FpuF32> {
    let mut exec = InputExec::new(modifier, pad);
    exec.config[1..9].copy_from_slice(&config);
    run_statement(c, this, id, exec)
}

/// `float cInputMap::getValue1(cInputPad* pad, int id, int modifier, float c0..c7)` (0x321010,
/// `InputMap_EvalFloatArgs`): as `getValue` with the modifier and the eight config values
/// (float bits, `f12..f19` in the adapter) in the VM.
pub fn eval_float_args(
    c: &mut Cpu,
    this: u32,
    pad: u32,
    id: u32,
    modifier: u32,
    config: [u32; 8],
) -> R<FpuF32> {
    eval_with_config(c, this, pad, id, modifier, config)
}

/// `bool cInputMap::getState1(cInputPad* pad, int id, int modifier, float c0..c7)` (0x321188,
/// `InputMap_EvalBoolArgs`): as `getValue1`, whether the value is not 0.0.
pub fn eval_bool_args(
    c: &mut Cpu,
    this: u32,
    pad: u32,
    id: u32,
    modifier: u32,
    config: [u32; 8],
) -> R<bool> {
    let value = eval_with_config(c, this, pad, id, modifier, config)?;
    Ok(!value.eq_s(FpuF32::ZERO))
}

/// `void cInputMap::CompileEntry(int idx, const char* src)` (0x320e18, `InputMap_CompileEntry`):
/// grow the code buffer by 0x400 words when fewer than 0x100 are left (copy, free the old one),
/// record the current `used` as `offsets[idx]`, compile the statement at the end of the buffer
/// and add the words it produced to `used`. The grown buffer is adopted (`OpCodes`) after the
/// copy (which reads the old buffer's guest bytes, written back from its typed array first), or
/// right away when there was none; the compiler writes the code through the typed array.
pub fn compile_entry(c: &mut Cpu, this: u32, idx: u32, src: u32) -> R<()> {
    let m = *map(c, this);
    if (m.cap.wrapping_sub(m.used) as i32) < 0x100 {
        let new_cap = m.cap.wrapping_add(0x400);
        let buf = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            new_cap.wrapping_shl(2),
            TAG_CODE,
            0x100,
            0,
        )?;
        let m = *map(c, this);
        if m.code != 0 {
            let bytes = m.cap.wrapping_shl(2);
            c.sync_object(m.code);
            c.peek_span(m.code, bytes, |c| {
                ssx3_game_libc::mem::call_ea_mem_copy(c, buf, m.code, bytes)
            })?;
            adopt_opcodes(c, buf);
            ssx3_game_mem::delete::call_ea_mem_free_a(c, m.code)?;
        } else {
            adopt_opcodes(c, buf);
        }
        let m = map(c, this);
        m.code = buf;
        m.cap = new_cap;
    }
    let m = *map(c, this);
    set_map_offset(c, m.offsets, idx, m.used);
    let room = m.cap.wrapping_sub(m.used);
    let code = m.code.wrapping_add(m.used.wrapping_shl(2));
    // The fifth argument (the statement kind) goes in `t0`.
    let words =
        crate::inputparse::call_compile_identifier(c, m.parser, src, code, room, TOKEN_SEMICOLON)?;
    let m = map(c, this);
    m.used = m.used.wrapping_add(words);
    Ok(())
}

/// `void cInputMap::free()` (0x320d08, `InputMap_Free`): frees the offsets table (`+4`) and the
/// code buffer (`+0x14`), each only when set (the free writes a typed array back and drops it).
pub fn free(c: &mut Cpu, this: u32) -> R<()> {
    let m = read_map(c, this);
    if m.offsets != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, m.offsets)?;
    }
    if m.code != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, m.code)?;
    }
    Ok(())
}

/// `void cInputMap::createParser(char* file, int length)` (0x320db0, `InputMap_CreateParser`):
/// allocate the 0x109ec-byte parser (256-aligned), construct it over the file text and keep it
/// at `+8`. The new block (noted by `EA_MemAllocNamed`) is adopted as the parser's three parts
/// (`InputParser`, `ParseNodes`, `Identifiers`) before the constructor, so the constructor and the
/// whole parse it runs work on the typed parser; `purgeMapFile`'s delete writes them back and
/// drops them.
pub fn create_parser(c: &mut Cpu, this: u32, file: u32, length: u32) -> R<()> {
    let parser =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, PARSER_SIZE, TAG_PARSER, 0x100, 0)?;
    if parser != 0 {
        adopt_parser(c, parser);
    }
    let parser = call_parser_ctor(c, parser, file, length)?;
    map(c, this).parser = parser;
    Ok(())
}

/// `void cInputMap::parseFile(const char* path)` (0x320d50, `InputMap_ParseFile`): load the
/// file (its size comes back in a stack word), create the parser over it and free the buffer
/// (a null buffer is not freed). The size word is lent guest memory: the loader, still called by
/// address, writes it through the pointer.
pub fn parse_file(c: &mut Cpu, this: u32, path: u32) -> R<()> {
    let (buffer, size) = lend(c, 0x10, |c, size_at| -> R<_> {
        let buffer = gcall(c, EA_FILE_LOAD_GET_SIZE_EX, [path, size_at, 0x100])?;
        Ok((buffer, rd32(c, size_at)))
    })?;
    call_create_parser(c, this, buffer, size)?;
    if buffer != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
    }
    Ok(())
}

// --- The pad. ----------------------------------------------------------------------------------

/// `void cInputPad::update(int n, float* values)` (0x321298, `InputPad_Update`): the typed pad
/// (`crate::pad`) takes the `n` values: it grows over cleared buttons, then runs each button's
/// debounce (no edge in the 3 frames after one), edges and auto-repeat (first after 24 frames,
/// then every 12; frame counts at 60 Hz, converted with the tick rate). The values stay a guest
/// array (the pad queue's, the replay's and the online sample's).
pub fn pad_update(c: &mut Cpu, this: u32, n: u32, values: u32) -> R<()> {
    if (n as i32) < 0 {
        // The old body sets the count and returns (a smaller count would clear before the block).
        let count = pad::pad(c, this).count;
        if count < n as i32 {
            let pc = c.pc;
            let msg = format!("InputPad_Update({this:#x}, {}): count {count}", n as i32);
            (c.hooks.fatal)(c, pc, &msg);
            return Err(Unwound);
        }
        pad::pad(c, this).count = n as i32;
        return Ok(());
    }
    let values: Vec<FpuF32> = (0..n.min(MAX_BUTTONS as u32 + 1))
        .map(|i| FpuF32(rd32(c, values.wrapping_add(4 * i))))
        .collect();
    let settle = ticks_from_frames60(c, SETTLE_FRAMES) as i64;
    let delay = ticks_from_frames60(c, REPEAT_DELAY_FRAMES);
    let period = ticks_from_frames60(c, REPEAT_PERIOD_FRAMES);
    let r = pad::pad(c, this).update(&values, settle, delay, period);
    if let Err(e) = r {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, &format!("InputPad_Update({this:#x}, {n}): {e:?}"));
        return Err(Unwound);
    }
    Ok(())
}

// --- The parser. -------------------------------------------------------------------------------

/// `void* cInputMapParser::newParseNode()` (0x3215f8, `InputParser_AllocNode`): pop the head of
/// the free node list, clear the node (its four words) and return it. (An empty list is not
/// checked: the old body reads through its null end, and the node helpers read and clear what is
/// at a null or foreign pointer, as it did.) The old `memset` call is a typed clear.
pub fn alloc_node(c: &mut Cpu, this: u32) -> R<u32> {
    let head = read_parser(c, this, |p| p.free_parse_nodes);
    let next = node(c, head).a;
    with_parser(c, this, |p| p.free_parse_nodes = next);
    with_node(c, head, |n| *n = ParseNode::new(0, 0, 0, 0));
    Ok(head)
}

/// `void cInputMapParser::error(const char* fmt, ...)` (0x321500, `InputParser_Error`): format
/// `"%s(%d): "` (file name, line) and then the message into a 1 KB local buffer, and set the
/// error flag. `va` are the argument registers `a2..a3, t0..t3` as the old body spilled them
/// (the message's arguments), `fregs` is `f12, f14, f16, f18`.
///
/// The buffer and the register save area are lent guest memory of the old size: the formatters,
/// still called by address, write the one and walk the other. They read the parser's bytes
/// through pointers (the file name; a `%s` argument is the token text or an identifier's name),
/// so each runs with windows on what it reads: the file name, and `POINTER_WINDOW` bytes at
/// each of the message's arguments.
pub fn parser_error(c: &mut Cpu, this: u32, fmt: u32, va: [u64; 6], fregs: [u32; 4]) -> R<()> {
    let line = read_parser(c, this, |p| p.line_number);
    lend(c, 0x4b0, |c, buf| -> R<()> {
        // The register save area `va_list` walks (and the float registers below it).
        for (i, v) in va.into_iter().enumerate() {
            c.sd(buf + 0x480 + 8 * i as u32, v);
        }
        for (i, v) in fregs.into_iter().enumerate() {
            wr32(c, buf + 0x470 + 4 * i as u32, v);
        }
        let name = this.wrapping_add(PR_FILE_NAME);
        let len = c.peek_span(name, 0x80, |c| {
            gcall(c, SPRINTF, [buf, FMT_FILE_LINE, name, line])
        })?;
        let pointers = va.map(|v| v as u32);
        c.peek_at(&pointers, |c| {
            gcall(c, VSPRINTF, [buf.wrapping_add(len), fmt, buf + 0x480])
        })?;
        Ok(())
    })?;
    with_parser(c, this, |p| p.error_flag = 1);
    Ok(())
}

/// `InputParser_ctor` (0x321428, `cInputMapParser::cInputMapParser(file, length)`): set the
/// source, the cursor, the line (1) and line-start flag, clear the identifier count, the file
/// name and the error flag, push the register ids 63..1, link the 0x800 parse nodes into the free
/// list (through each node's first operand) and parse the whole file. Returns `this`.
///
/// Exactly the words the old body wrote (it clears nothing else: the token, its text and value,
/// the current identifier and the nodes' other words are left as they were).
pub fn parser_ctor(c: &mut Cpu, this: u32, file: u32, length: u32) -> R<u32> {
    with_parser(c, this, |p| {
        p.file_length = length;
        p.file_pointer = file;
        p.file = file;
        p.is_line_start = 1;
        p.line_number = 1;
        p.file_name[0] = 0;
        p.error_flag = 0;
        // The free register ids, 63 down to 1.
        for (i, id) in p.free_registers.iter_mut().enumerate() {
            *id = 63 - i as u32;
        }
        p.num_free_registers = 63;
        p.free_parse_nodes = node_addr(this, 0);
    });
    with_identifiers(c, this, |ids| ids.count = 0);
    // The node free list: every node points at the next, the last at nothing.
    c.with_view::<ParseNodes, _>(this.wrapping_add(NODES_OFFSET), |n| {
        for (i, slot) in n.nodes.iter_mut().enumerate() {
            let next = i as u32 + 1;
            slot.a = if next < NODE_COUNT {
                node_addr(this, next)
            } else {
                0
            };
        }
    });
    crate::inputparse::call_parse_all(c, this)?;
    Ok(this)
}

/// `void cInputMapParser::skipPastSemicolon()` (0x321590, `InputParser_SkipStatement`): read
/// tokens until the current one is a semicolon or the end of the file, then read one more.
pub fn skip_statement(c: &mut Cpu, this: u32) -> R<()> {
    let token = |c: &mut Cpu| read_parser(c, this, |p| p.current_token);
    let mut current = token(c);
    while current != TOKEN_SEMICOLON && current != TOKEN_EOF {
        crate::inputparse::call_next_token(c, this)?;
        current = token(c);
    }
    crate::inputparse::call_next_token(c, this)?;
    Ok(())
}

/// `void cInputMapParser::freeParseNode(tParseNode* node)` (0x321638, `InputParser_FreeNode`):
/// free the node's operands first (none, one, two or three, by the node's type; each read again
/// after the one before it is freed), then push the node onto the free list. A null node is
/// ignored.
pub fn free_node(c: &mut Cpu, this: u32, at: u32) -> R<()> {
    if at == 0 {
        return Ok(());
    }
    let ty = node(c, at).kind;
    let children = NODE_CHILDREN.get(ty as usize).copied().unwrap_or(0);
    for k in 0..children {
        let n = node(c, at);
        let child = [n.a, n.b, n.c][k as usize];
        call_free_node(c, this, child)?;
    }
    let head = read_parser(c, this, |p| p.free_parse_nodes);
    with_node(c, at, |n| n.a = head);
    with_parser(c, this, |p| p.free_parse_nodes = at);
    Ok(())
}

fn is_digit(ch: i32) -> bool {
    (0x30..=0x39).contains(&ch)
}

fn is_letter(ch: i32) -> bool {
    ((ch.wrapping_sub(0x61)) as u32) < 26 || ((ch.wrapping_sub(0x41)) as u32) < 26
}

/// `int cInputMapParser::lookupButton(const char* name)` (0x3216e8, `InputParser_LookupButton`):
/// parse `"buttonNN"` (the prefix case-insensitive) and return the button number, or -1 when
/// the name lacks the prefix or the digits, a letter or an underscore follows the number, or the
/// number is 924 or more.
///
/// The name is the parser's token text or an identifier's name: it is read through windows on
/// the typed parser ([`GuestText`]). The old `strncasecmp(name, "button", 6)` is native (newlib's
/// equality: ASCII letters in either case, up to a NUL); the prefix is read from the executable.
pub fn lookup_button(c: &mut Cpu, _this: u32, name: u32) -> R<i32> {
    const PREFIX_LEN: u32 = 6;
    let mut text = GuestText::new(name);
    let head: Vec<u8> = (0..PREFIX_LEN).map(|i| text.byte(c, i)).collect();
    let prefix = guest_cstr(c, BUTTON_PREFIX, PREFIX_LEN);
    if !eq_ignore_case_n(&head, &prefix, PREFIX_LEN as usize) {
        return Ok(-1);
    }
    let mut ch = |c: &mut Cpu, i: u32| text.byte(c, i) as i8 as i32;
    let first = ch(c, 6);
    if !is_digit(first) {
        return Ok(-1);
    }
    let mut number = first.wrapping_sub(0x30);
    let mut at = 7;
    if is_digit(ch(c, 7)) {
        loop {
            let digit = ch(c, at);
            at += 1;
            number = number
                .wrapping_mul(10)
                .wrapping_sub(0x30)
                .wrapping_add(digit);
            if !is_digit(ch(c, at)) {
                break;
            }
        }
    }
    let next = ch(c, at);
    if is_letter(next) || next == 0x5f || number >= BUTTON_LIMIT {
        return Ok(-1);
    }
    Ok(number)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a
/// callee unwound).
fn finish(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// [`finish`] with a word result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// [`finish`] with a float result (`f0`).
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_init(c: &mut Cpu) {
    adapt(c, e_init)
}

fn e_init(c: &mut Cpu, a: &Args) -> Done {
    init(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_finalize_opcodes(c: &mut Cpu) {
    adapt(c, e_finalize_opcodes)
}

fn e_finalize_opcodes(c: &mut Cpu, a: &Args) -> Done {
    finalize_opcodes(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_eval_float(c: &mut Cpu) {
    adapt(c, e_eval_float)
}

fn e_eval_float(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(eval_float(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_eval_bool(c: &mut Cpu) {
    adapt(c, e_eval_bool)
}

fn e_eval_bool(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        eval_bool(c, a.w(0), a.w(1), a.w(2)).map(|b| b as u32)?,
    ))
}

fn a_pad_update(c: &mut Cpu) {
    adapt(c, e_pad_update)
}

fn e_pad_update(c: &mut Cpu, a: &Args) -> Done {
    pad_update(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_parser_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let va = [
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let fregs = [c.f[12], c.f[14], c.f[16], c.f[18]];
    let r = parser_error(c, arg(c, 0), arg(c, 1), va, fregs);
    finish(c, ra, r);
}

fn a_alloc_node(c: &mut Cpu) {
    adapt(c, e_alloc_node)
}

fn e_alloc_node(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(alloc_node(c, a.w(0))?))
}

fn a_lookup_button(c: &mut Cpu) {
    adapt(c, e_lookup_button)
}

fn e_lookup_button(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        lookup_button(c, a.w(0), a.w(1)).map(|v| v as u32)?,
    ))
}

fn a_compile_entry(c: &mut Cpu) {
    adapt(c, e_compile_entry)
}

fn e_compile_entry(c: &mut Cpu, a: &Args) -> Done {
    compile_entry(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_parser_ctor(c: &mut Cpu) {
    adapt(c, e_parser_ctor)
}

fn e_parser_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(parser_ctor(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_create_parser(c: &mut Cpu) {
    adapt(c, e_create_parser)
}

fn e_create_parser(c: &mut Cpu, a: &Args) -> Done {
    create_parser(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_free(c: &mut Cpu) {
    adapt(c, e_free)
}

fn e_free(c: &mut Cpu, a: &Args) -> Done {
    free(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_parse_file(c: &mut Cpu) {
    adapt(c, e_parse_file)
}

fn e_parse_file(c: &mut Cpu, a: &Args) -> Done {
    parse_file(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The eight config values of the `1` variants (`f12..f19`).
fn config_args(c: &Cpu) -> [u32; 8] {
    std::array::from_fn(|i| c.f[12 + i])
}

fn a_eval_float_args(c: &mut Cpu) {
    adapt(c, e_eval_float_args)
}

fn e_eval_float_args(c: &mut Cpu, a: &Args) -> Done {
    let config = config_args(c);
    Ok(Out::fpu(eval_float_args(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        config,
    )?))
}

fn a_eval_bool_args(c: &mut Cpu) {
    adapt(c, e_eval_bool_args)
}

fn e_eval_bool_args(c: &mut Cpu, a: &Args) -> Done {
    let config = config_args(c);
    Ok(Out::word(
        eval_bool_args(c, a.w(0), a.w(1), a.w(2), a.w(3), config).map(|b| b as u32)?,
    ))
}

fn a_skip_statement(c: &mut Cpu) {
    adapt(c, e_skip_statement)
}

fn e_skip_statement(c: &mut Cpu, a: &Args) -> Done {
    skip_statement(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_free_node(c: &mut Cpu) {
    adapt(c, e_free_node)
}

fn e_free_node(c: &mut Cpu, a: &Args) -> Done {
    free_node(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// InputMap_CreateParser called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_create_parser(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00320db0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_create_parser)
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
        let r = create_parser(c, x0, x1, x2);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputMap_EvalFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eval_float(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00320fa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eval_float)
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
        let r = eval_float(c, x0, x1, x2);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputPad_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pad_update(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321298;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pad_update)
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
        let r = pad_update(c, x0, x1, x2);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parser_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parser_ctor)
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
        let r = parser_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_SkipStatement called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_skip_statement(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321590;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_skip_statement)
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
        let r = skip_statement(c, x0);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_AllocNode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_node(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003215f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_node)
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
        let r = alloc_node(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_FreeNode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_node(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00321638;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_node)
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
        let r = free_node(c, x0, x1);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputParser_LookupButton called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lookup_button(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003216e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lookup_button)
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
        let r = lookup_button(c, x0, x1);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0032_0ca0, a_init, "InputMap_Init"),
    (0x0032_0f10, a_finalize_opcodes, "InputMap_FinalizeOpcodes"),
    (0x0032_0fa8, a_eval_float, "InputMap_EvalFloat"),
    (0x0032_1108, a_eval_bool, "InputMap_EvalBool"),
    (0x0032_1298, a_pad_update, "InputPad_Update"),
    (0x0032_1500, a_parser_error, "InputParser_Error"),
    (0x0032_15f8, a_alloc_node, "InputParser_AllocNode"),
    (0x0032_16e8, a_lookup_button, "InputParser_LookupButton"),
    (0x0032_0e18, a_compile_entry, "InputMap_CompileEntry"),
    (0x0032_1428, a_parser_ctor, "InputParser_ctor"),
    (0x0032_0db0, a_create_parser, "InputMap_CreateParser"),
    (0x0032_0d08, a_free, "InputMap_Free"),
    (0x0032_0d50, a_parse_file, "InputMap_ParseFile"),
    (0x0032_1010, a_eval_float_args, "InputMap_EvalFloatArgs"),
    (0x0032_1188, a_eval_bool_args, "InputMap_EvalBoolArgs"),
    (0x0032_1590, a_skip_statement, "InputParser_SkipStatement"),
    (0x0032_1638, a_free_node, "InputParser_FreeNode"),
];

/// The pad's timers follow the tick rate (the 60 Hz frame counts become ticks); no old body or
/// callee is needed.
#[cfg(test)]
mod rate_tests {
    use super::*;
    use crate::difftest::DATA;
    use ssx3_game_base::tick::{APPMAN_PTR, APPMAN_RATE};

    /// One held button (value 1.0) through `ticks` updates at rate `hz` from state `held` and
    /// settle counter `settle`: the ticks (1-based) that set the pressed edge and the repeat
    /// flag.
    fn pad_events(hz: u32, ticks: u32, held: u32, settle: u32) -> (Vec<u32>, Vec<u32>) {
        let mut c = crate::difftest::fresh();
        const APP: u32 = 0x01ff_f000;
        c.bus.write32(APPMAN_PTR, APP);
        c.bus.write32(APP + APPMAN_RATE, hz);
        let pad = DATA;
        let b = pad + PAD_BUTTONS;
        let vals = DATA + 0x400;
        c.bus.write32(pad, 1);
        for (off, v) in [
            (B_VALUE, 0u32),
            (B_PRESSED, 0),
            (B_RELEASED, 0),
            (B_HELD, held),
            (B_REPEAT, 0),
            (B_TIMER, 0),
            (B_SETTLE, settle),
        ] {
            c.bus.write32(b + off, v);
        }
        c.bus.write32(vals, 1.0f32.to_bits());
        let (mut pressed, mut repeats) = (Vec::new(), Vec::new());
        for t in 1..=ticks {
            assert!(pad_update(&mut c, pad, 1, vals).is_ok());
            let button = crate::pad::pad(&mut c, pad).buttons[0];
            if button.pressed != 0 {
                pressed.push(t);
            }
            if button.repeat != 0 {
                repeats.push(t);
            }
        }
        (pressed, repeats)
    }

    /// The debounce (3 frames after an edge) and the held-button repeat (first after 24 frames,
    /// then every 12) keep their wall-clock times: at rate r a 60 Hz event on tick i happens on
    /// tick (i - 1) * r / 60 + 1.
    #[test]
    fn pad_update_timers_follow_the_rate() {
        let (p60, _) = pad_events(60, 60, 0, 0);
        let (_, r60) = pad_events(60, 60, 1, 100);
        assert_eq!(p60, vec![4]);
        assert_eq!(r60, vec![1, 25, 37, 49]);
        for hz in [120u32, 240] {
            let q = hz / 60;
            let scaled = |v: &[u32]| v.iter().map(|&i| (i - 1) * q + 1).collect::<Vec<_>>();
            let (p, _) = pad_events(hz, 60 * q, 0, 0);
            let (_, r) = pad_events(hz, 60 * q, 1, 100);
            assert_eq!(p, scaled(&p60), "{hz} Hz: debounce");
            assert_eq!(r, scaled(&r60), "{hz} Hz: auto-repeat");
        }
    }

    /// The character classes of the button name parser.
    #[test]
    fn button_name_classes() {
        assert!(is_digit(0x30) && is_digit(0x39) && !is_digit(0x2f) && !is_digit(0x3a));
        assert!(is_letter(b'a' as i32) && is_letter(b'Z' as i32));
        assert!(!is_letter(b'_' as i32) && !is_letter(b'0' as i32) && !is_letter(-1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, store32};
    use crate::vmdata::set_op_word;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The map / the parser / the pad under test, the VM's pad, the statement table and code.
    const SELF: u32 = DATA + 0x100;
    const TABLE: u32 = DATA + 0x500;
    const CODE: u32 = DATA + 0x600;
    const PAD: u32 = DATA + 0x1000;
    /// Memory the faked allocators answer with.
    const NEWMEM: u32 = DATA + 0x1_0000;
    const ALLOCMEM: u32 = DATA + 0x3_0000;
    /// The parser of the parser tests (its three parts, one noted block of 0x109ec bytes).
    const PARSER: u32 = DATA + 0x4_0000;
    /// The gate, the answer cells and scripts of the fake callees, the result cells.
    const CTRL: u32 = DATA + 0x20_0000;
    const GATE: u32 = CTRL;
    const MAGIC: u32 = 0x1a9a_0001;
    const ANS_NEW: u32 = CTRL + 0x04;
    const ANS_ALLOC: u32 = CTRL + 0x08;
    const ANS_COMPILE: u32 = CTRL + 0x10;
    const ANS_FILE_V0: u32 = CTRL + 0x18;
    const ANS_FILE_SIZE: u32 = CTRL + 0x1c;
    const ANS_SPRINTF: u32 = CTRL + 0x20;
    const TOK_IDX: u32 = CTRL + 0x24;
    const TOKS: u32 = CTRL + 0x40;
    const RES: u32 = CTRL + 0x80;
    const RESF: u32 = CTRL + 0x84;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// As `store_v0` for the float functions: `f0` (their `v0` is register residue of the
    /// callees).
    macro_rules! store_f {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let f = c.f[0];
                c.bus.write32(RESF, f);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fake
    /// callees armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, seeds, fakes::kernel_map, fix)
    }

    fn run_mapped(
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
                arm(c);
                put32(c, ANS_NEW, NEWMEM);
                put32(c, ANS_ALLOC, ALLOCMEM);
                put32(c, ANS_COMPILE, 3 + seed % 5);
                put32(c, ANS_SPRINTF, 6 + seed % 4);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). -------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A gated fake: `$gen` runs with the gate off, else `$body` is the answer (`v0`).
    macro_rules! gfake {
        ($name:ident, $gen:path, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                let v: u32 = $body;
                answer($c, v);
            }
        };
    }

    gfake!(
        fake_new,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| c.bus.read32(ANS_NEW)
    );
    gfake!(
        fake_delete,
        ssx3_game_base::difftest::fakes::deleted_body,
        |_c| 0
    );
    gfake!(
        fake_free,
        ssx3_game_base::difftest::fakes::deleted_body,
        |_c| 0
    );
    gfake!(
        fake_alloc,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| c.bus.read32(ANS_ALLOC)
    );
    /// `EA_MemCopy(dst, src, n)`: copies the guest bytes, as the real one does (it reads no
    /// typed object), for a count the fixtures can hold; nothing for a wild one.
    fn fake_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (dst, src, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        if n <= 0x2000 {
            let bytes = c.bus.read_bytes(src, n as usize);
            c.bus.write_bytes(dst, &bytes);
        }
        answer(c, 0);
    }
    /// `EA_MemSet(dst, byte, n)`: sets the bytes (the typed pad clears its new buttons itself).
    fn fake_ea_set(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (dst, byte, n) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
        for i in 0..n.min(0x1000) {
            c.bus.write8(dst.wrapping_add(i), byte);
        }
        answer(c, 0);
    }
    /// `memset(dst, byte, n)`: sets the bytes (the typed side clears a new parse node itself, the
    /// old body's call is dropped from its log).
    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (dst, byte, n) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
        for i in 0..n.min(0x1000) {
            c.bus.write8(dst.wrapping_add(i), byte);
        }
        answer(c, dst);
    }
    gfake!(
        fake_sprintf,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| c.bus.read32(ANS_SPRINTF)
    );
    gfake!(
        fake_vsprintf,
        ssx3_game_base::difftest::fakes::deleted_body,
        |_c| 0
    );
    /// `strncasecmp`: the typed side compares natively, so the old side runs the real one, folded
    /// (neither it nor its `tolower` calls are in the log).
    fn fake_strcmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }
    gfake!(
        fake_compile,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| c.bus.read32(ANS_COMPILE)
    );
    /// `cInputMapParser(file, length)`: writes `File`, `FileLength`, `FilePointer` and
    /// `LineNumber` through `store32` (into the typed parser once it is adopted) and answers
    /// `this`, as the real constructor does.
    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (p, file, length) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        store32(c, p, file);
        store32(c, p + 4, length);
        store32(c, p + 8, file);
        store32(c, p + PR_LINE, 1);
        answer(c, p);
    }
    gfake!(
        fake_parse_all,
        ssx3_game_base::difftest::fakes::deleted_body,
        |_c| 0
    );
    gfake!(
        fake_create,
        ssx3_game_base::difftest::fakes::deleted_body,
        |_c| 0
    );

    /// `readToken`: the current token becomes the next of the script.
    fn fake_next_token(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let parser = c.g[A0][0] as u32;
        let k = c.bus.read32(TOK_IDX);
        let token = c.bus.read32(TOKS + 4 * k.min(7));
        c.bus.write32(TOK_IDX, k + 1);
        // The parser may be typed: the token goes into the live object.
        store32(c, parser.wrapping_add(PR_TOKEN), token);
        answer(c, 0);
    }

    /// `EAFile_LoadFileGetSizeEx`: stores the size, answers the buffer.
    fn fake_file_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let out = c.g[A1][0] as u32;
        let size = c.bus.read32(ANS_FILE_SIZE);
        c.bus.write32(out, size);
        let v = c.bus.read32(ANS_FILE_V0);
        answer(c, v);
    }

    /// `freeParseNode`'s recursion runs this test crate's own port on both sides. The slot table
    /// holds the port of the library build of this crate, another crate instance whose typed
    /// parts are other types (other `TypeId`s): it would not see the parser this test adopted, and
    /// would push the freed children with raw writes under the live object.
    fn fake_free_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        a_free_node(c);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        macro_rules! slot {
            ($p:expr, $f:expr) => {
                (
                    ssx3_game_base::ports::named(stringify!($p)),
                    $f as fn(&mut Cpu),
                )
            };
        }
        let slots: [(u32, fn(&mut Cpu)); 17] = [
            slot!(ssx3_ee::s10::OVERRIDE_00317E30, fake_new),
            slot!(ssx3_ee::s10::OVERRIDE_00317E50, fake_delete),
            slot!(ssx3_ee::s10::OVERRIDE_00317E98, fake_free),
            slot!(ssx3_ee::s10::OVERRIDE_00317D70, fake_alloc),
            slot!(ssx3_ee::s14::OVERRIDE_003E6574, fake_copy),
            slot!(ssx3_ee::s14::OVERRIDE_003E6448, fake_ea_set),
            slot!(ssx3_ee::s15::OVERRIDE_00416210, fake_memset),
            slot!(ssx3_ee::s15::OVERRIDE_00417828, fake_sprintf),
            slot!(ssx3_ee::s15::OVERRIDE_004186C8, fake_vsprintf),
            slot!(ssx3_ee::s15::OVERRIDE_0041AB78, fake_strcmp),
            slot!(ssx3_ee::s10::OVERRIDE_003245A8, fake_compile),
            slot!(ssx3_ee::s10::OVERRIDE_00321428, fake_ctor),
            slot!(ssx3_ee::s10::OVERRIDE_00323098, fake_parse_all),
            slot!(ssx3_ee::s10::OVERRIDE_00320DB0, fake_create),
            slot!(ssx3_ee::s10::OVERRIDE_00321AF0, fake_next_token),
            slot!(ssx3_ee::s14::OVERRIDE_003E1A10, fake_file_size),
            slot!(ssx3_ee::s10::OVERRIDE_00321638, fake_free_node),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// The parser under test is an allocation (a noted block, as the game's allocator leaves
    /// it); with `adopt` its three parts are typed. Called after every raw fixture write into it.
    fn parser_block(c: &mut Cpu, adopt: bool) {
        c.note_block(PARSER, PARSER_SIZE);
        if adopt {
            adopt_parser(c, PARSER);
        }
    }

    // --- The tests. ------------------------------------------------------------------------------

    /// Counts 1..8 (the offsets table allocation and its -1 fill); stale words in the fields the
    /// body clears.
    #[test]
    fn init_boundary() {
        run(a_init, 0x0032_0ca0, 40, &|c, r, seed| {
            for off in [IM_OFFSETS, IM_PARSER, IM_CAP, IM_USED, IM_CODE] {
                let v = r.next_u32();
                put32(c, SELF + off, v);
            }
            let count = 1 + seed % 8;
            args(c, &[SELF, count]);
            // Half the seeds: the new table is a block, adopted after its fill.
            if (seed / 8) % 2 == 1 {
                c.note_block(NEWMEM, 4 * count);
            }
        });
    }

    /// No parser / a parser to delete; a code buffer to free / none; used 0..4 words.
    #[test]
    fn finalize_opcodes_boundary() {
        run(a_finalize_opcodes, 0x0032_0f10, SEEDS, &|c, r, seed| {
            put32(
                c,
                SELF + IM_PARSER,
                if seed % 2 == 0 { 0 } else { DATA + 0x800 },
            );
            put32(c, SELF + IM_USED, seed % 5);
            put32(
                c,
                SELF + IM_CODE,
                if (seed / 2) % 3 == 0 {
                    0
                } else {
                    DATA + 0x2000
                },
            );
            let v = r.next_u32();
            put32(c, SELF + IM_CAP, v);
            for i in 0..4 {
                let w = r.next_u32();
                put32(c, DATA + 0x2000 + 4 * i, w);
            }
            args(c, &[SELF]);
            // Half the seeds: both code buffers are blocks, the old one adopted (the copy
            // reads it through a window), the new one adopted after the copy.
            if (seed / 6) % 2 == 1 {
                c.note_block(NEWMEM, 4 * (seed % 5));
                c.note_block(DATA + 0x2000, 0x10);
                adopt_opcodes(c, DATA + 0x2000);
                // Code the compiler wrote through the typed array: newer than the guest bytes.
                for i in 0..4 {
                    set_op_word(c, DATA + 0x2000 + 4 * i, seed.rotate_left(i) ^ 0xa5a5_0000);
                }
            }
        });
    }

    /// The VM addresses the old `Eval*` reach (`InputVM_Init`, `_Execute`, `_ReadOperand`,
    /// `_GetRegPtr`, `_ReadPadChannel`, `_ReadBuiltin`): the typed side runs the VM natively on a
    /// Rust `InputExec`, the old side runs the real VM ports over the same bytecode.
    const VM_CALLS: [u32; 6] = [
        0x0032_5250,
        0x0032_5450,
        0x0032_5260,
        0x0032_52e8,
        0x0032_52f8,
        0x0032_5430,
    ];

    fn vm_map(c: &mut Cpu, a: &[u64; 7]) -> fakes::Map {
        if VM_CALLS.contains(&(a[0] as u32)) {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, a)
        }
    }

    /// The opcode that ends a statement.
    const END: u32 = 0x20;
    /// The one-word opcodes a program body uses: move, or/and, the compares, the arithmetic,
    /// max/min, floor/ceil, abs and sqrt (no maths callees, no `gp` literals).
    const BODY_OPS: [u32; 19] = [
        1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 25, 26, 27, 28,
    ];

    /// An operand id: a temp 0..3, a pad channel of buttons 0..4 (kind 5 takes the modifier's
    /// kind), with `config` a config slot 0..8 (slot 0 reads 0.0).
    fn operand(r: &mut Rng, config: bool) -> u32 {
        match r.next_u32() % if config { 3 } else { 2 } {
            0 => r.next_u32() % 4,
            1 => 0x60 + 6 * (r.next_u32() % 5) + r.next_u32() % 6,
            _ => 0x40 + r.next_u32() % 9,
        }
    }

    /// A statement: literals into temps 0..3 (every temp is written before it is read), up to
    /// eight one-word ops over the temps, the pad channels and (with `config`) the config slots,
    /// among them conditional (op 2) and plain (op 3) skips that land inside the body or on END
    /// and opcodes above END (no-ops); then END. The result is temp 0.
    fn program(r: &mut Rng, config: bool) -> Vec<u32> {
        let mut w = Vec::new();
        for t in 0..4u32 {
            w.push(t << 6);
            w.push(r.edge_f32());
        }
        let n = r.next_u32() % 9;
        for i in 0..n {
            let left = n - 1 - i;
            let word = match r.next_u32() % 8 {
                0 => 2 | (operand(r, config) << 6) | ((r.next_u32() % (left + 1)) << 16),
                1 => 3 | ((r.next_u32() % (left + 1)) << 16),
                2 => (0x21 + r.next_u32() % 0x1f) | (r.next_u32() << 6),
                _ => {
                    let op = BODY_OPS[(r.next_u32() % BODY_OPS.len() as u32) as usize];
                    let dst = r.next_u32() % 4;
                    let a = operand(r, config);
                    let b = operand(r, config);
                    op | (dst << 6) | (a << 12) | (b << 22)
                }
            };
            w.push(word);
        }
        w.push(END);
        w
    }

    /// The VM's pad: 0..4 buttons (channels name buttons 0..4: one past the count reads 0.0),
    /// edge values and flag words.
    fn pad_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, PAD + PAD_COUNT, r.next_u32() % 5);
        for i in 0..5 {
            let b = PAD + PAD_BUTTONS + BUTTON_SIZE * i;
            let v = r.edge_f32();
            put32(c, b + B_VALUE, v);
            for off in [B_PRESSED, B_RELEASED, B_HELD, B_REPEAT] {
                let v = r.next_u32() % 3;
                put32(c, b + off, v);
            }
        }
    }

    /// The map's statement table and code (four statements of real bytecode, `forced` the
    /// value of statement `id` when set), the pad and the id. Half the seeds the table and the
    /// code are adopted blocks.
    fn eval_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, config: bool, forced: Option<u32>) {
        let id = seed % 4;
        let mut code = Vec::new();
        for k in 0..4 {
            put32(c, TABLE + 4 * k, code.len() as u32);
            match forced {
                Some(v) if k == id => code.extend([0, v, END]),
                _ => code.extend(program(r, config)),
            }
        }
        for (i, w) in code.iter().enumerate() {
            put32(c, CODE + 4 * i as u32, *w);
        }
        put32(c, SELF + IM_OFFSETS, TABLE);
        put32(c, SELF + IM_CODE, CODE);
        pad_fixture(c, r);
        args(c, &[SELF, PAD, id]);
        if (seed / 4) % 2 == 1 {
            c.note_block(TABLE, 16);
            c.note_block(CODE, 4 * code.len() as u32);
            adopt_map_offsets(c, TABLE);
            adopt_opcodes(c, CODE);
        }
    }

    /// The values `getState*` tests: 0.0 (false), 1.0, a denormal (zero by the FPU's rule), a
    /// NaN pattern and -0.0.
    const BOOL_VALUES: [u32; 5] = [0, 0x3f80_0000, 0x0000_0001, 0x7fc0_0000, 0x8000_0000];

    fn bool_value(seed: u32) -> Option<u32> {
        (seed % 3 != 0).then_some(BOOL_VALUES[(seed % 5) as usize])
    }

    #[test]
    fn eval_float_boundary() {
        store_f!(t, a_eval_float);
        run_mapped(t, 0x0032_0fa8, SEEDS, vm_map, &|c, r, seed| {
            eval_fixture(c, r, seed, false, None)
        });
    }

    /// Random statements and the edge values of [`BOOL_VALUES`].
    #[test]
    fn eval_bool_boundary() {
        store_v0!(t, a_eval_bool);
        run_mapped(t, 0x0032_1108, SEEDS, vm_map, &|c, r, seed| {
            eval_fixture(c, r, seed, false, bool_value(seed))
        });
    }

    /// The statements read the config slots too; modifiers 0..4 (the pad's default kind).
    fn config_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, forced: Option<u32>) {
        eval_fixture(c, r, seed, true, forced);
        args(c, &[SELF, PAD, seed % 4, seed % 5]);
        for i in 0..8usize {
            c.f[12 + i] = r.f32(100.0);
        }
    }

    #[test]
    fn eval_float_args_boundary() {
        store_f!(t, a_eval_float_args);
        run_mapped(t, 0x0032_1010, SEEDS, vm_map, &|c, r, seed| {
            config_fixture(c, r, seed, None)
        });
    }

    #[test]
    fn eval_bool_args_boundary() {
        store_v0!(t, a_eval_bool_args);
        run_mapped(t, 0x0032_1188, SEEDS, vm_map, &|c, r, seed| {
            config_fixture(c, r, seed, bool_value(seed))
        });
    }

    /// Edge floats, the settle counter on both sides of the threshold, every held / repeat
    /// state, counts 0..2 against `n` 0..4 (growing the array: clears the new buttons; shrinking;
    /// the same size; `n` 0).
    #[test]
    fn pad_update_boundary() {
        /// The old body clears the new buttons with `EA_MemSet`; the typed pad clears them.
        fn map(c: &mut Cpu, a: &[u64; 7]) -> fakes::Map {
            if a[0] as u32 == EA_MEM_SET {
                fakes::Map::Drop(0)
            } else {
                fakes::kernel_map(c, a)
            }
        }
        run_mapped(a_pad_update, 0x0032_1298, 400, map, &|c, r, seed| {
            let count = seed % 3;
            let n = (seed / 3) % 5;
            let vals = DATA + 0x400;
            put32(c, SELF + PAD_COUNT, count);
            for i in 0..4 {
                let b = SELF + PAD_BUTTONS + BUTTON_SIZE * i;
                let v = r.edge_f32();
                put32(c, b + B_VALUE, v);
                put32(c, b + B_PRESSED, r.next_u32() % 2);
                put32(c, b + B_RELEASED, r.next_u32() % 2);
                put32(c, b + B_HELD, r.next_u32() % 2);
                put32(c, b + B_REPEAT, r.next_u32() % 2);
                put32(c, b + B_TIMER, r.next_u32() % 0x20);
                put32(c, b + B_SETTLE, r.next_u32() % 5);
            }
            for i in 0..4 {
                let v = r.edge_f32();
                put32(c, vals + 4 * i, v);
            }
            args(c, &[SELF, n, vals]);
        });
    }

    /// An empty free list (a null node) and a list of one or more (stale words in the node the
    /// clear overwrites); half the seeds the parser is typed. The old body's `memset` is dropped
    /// from its log (the typed side clears the node itself; the fake clears it on the old side).
    #[test]
    fn alloc_node_boundary() {
        fn map(c: &mut Cpu, a: &[u64; 7]) -> fakes::Map {
            if a[0] as u32 == MEMSET {
                fakes::Map::Drop(0)
            } else {
                fakes::kernel_map(c, a)
            }
        }
        store_v0!(t, a_alloc_node);
        run_mapped(t, 0x0032_15f8, 60, map, &|c, r, seed| {
            let node = node_addr(PARSER, 5);
            if seed % 3 == 0 {
                put32(c, PARSER + PR_FREE_NODES, 0);
            } else {
                put32(c, PARSER + PR_FREE_NODES, node);
                for off in [0x0, 0x8, 0xc] {
                    let v = r.next_u32();
                    put32(c, node + off, v);
                }
                put32(
                    c,
                    node + NODE_CHILD,
                    if seed % 2 == 0 {
                        0
                    } else {
                        node_addr(PARSER, 9)
                    },
                );
            }
            args(c, &[PARSER]);
            parser_block(c, (seed / 6) % 2 == 1);
        });
    }

    /// The message's arguments in every spill register, 64-bit garbage and the float registers;
    /// different formatted lengths; half the seeds the parser is typed.
    #[test]
    fn parser_error_boundary() {
        run(a_parser_error, 0x0032_1500, 60, &|c, r, seed| {
            let fmt = DATA + 0x800;
            put32(c, PARSER + PR_LINE, r.next_u32());
            put32(c, PARSER + PR_ERROR, seed % 2);
            args(c, &[PARSER, fmt]);
            for reg in [A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            }
            // A `%s` argument in the token text (the formatter reads it through a window).
            if seed % 3 == 0 {
                c.g[A2][0] = sx(PARSER + PR_TOKEN_TEXT);
            }
            for i in 0..7 {
                c.f[12 + i] = r.edge_f32();
            }
            parser_block(c, (seed / 6) % 2 == 1);
        });
    }

    /// Names: a number, two digits, a trailing underscore or letter, no digits, a longer name,
    /// 923 and 924, a wrapped number, a name without the prefix, the prefix in other cases (the
    /// executable's prefix written in two cases too). Each name raw, in an untyped parser's
    /// token text and in a typed one's. The old side runs the real `strncasecmp` (folded: the
    /// typed side compares natively) over the `_ctype_` table of the image.
    #[test]
    fn lookup_button_boundary() {
        store_v0!(t, a_lookup_button);
        let names: [&[u8]; 17] = [
            b"button0\0",
            b"button12\0",
            b"button12_\0",
            b"buttonA\0",
            b"button\0",
            b"buttons\0",
            b"button9999\0",
            b"butto\0",
            b"button923\0",
            b"button924\0",
            b"button5a\0",
            b"button7Z\0",
            b"button99999999999\0",
            b"button007\0",
            b"button3_\0",
            b"BUTTON5\0",
            b"bUtToN12x\0",
        ];
        run(t, 0x0032_16e8, 4 * 17, &|c, _r, seed| {
            elf_image(c);
            let prefix: &[u8] = if seed % 2 == 0 {
                b"button\0"
            } else {
                b"BuTtOn\0"
            };
            for (i, b) in prefix.iter().enumerate() {
                c.bus.write8(BUTTON_PREFIX + i as u32, *b);
            }
            let name = names[(seed % 17) as usize];
            let mode = (seed / 17) % 4;
            let at = if mode % 2 == 0 {
                DATA + 0x900
            } else {
                PARSER + PR_TOKEN_TEXT
            };
            for (i, b) in name.iter().enumerate() {
                c.bus.write8(at + i as u32, *b);
            }
            args(c, &[PARSER, at]);
            parser_block(c, mode == 3);
        });
    }

    /// Room left (no growth), growth with and without an old buffer, a capacity below `used`,
    /// exactly 0xff words left; ids 0..7.
    #[test]
    fn compile_entry_boundary() {
        run(a_compile_entry, 0x0032_0e18, 300, &|c, r, seed| {
            put32(c, SELF + IM_OFFSETS, DATA + 0x1800);
            put32(c, SELF + IM_PARSER, DATA + 0x1900);
            let used = r.next_u32() % 0x300;
            let cap = match seed % 4 {
                0 => used + 0x100 + r.next_u32() % 0x200,
                1 => used + r.next_u32() % 0x100,
                2 => used.wrapping_sub(r.next_u32() % 8),
                _ => used + 0xff,
            };
            put32(c, SELF + IM_CAP, cap);
            put32(c, SELF + IM_USED, used);
            put32(
                c,
                SELF + IM_CODE,
                if seed % 5 == 0 { 0 } else { DATA + 0x2000 },
            );
            for i in 0..8 {
                let v = r.next_u32();
                put32(c, DATA + 0x1800 + 4 * i, v);
                let w = r.next_u32();
                put32(c, DATA + 0x2000 + 4 * i, w);
            }
            args(c, &[SELF, seed % 8, DATA + 0x700]);
            // Half the seeds: the offsets table and the code buffers are blocks, the table
            // and the old buffer adopted (the copy reads it through a window), the new
            // buffer adopted by the typed side after the copy (or at once without one).
            if (seed / 4) % 2 == 1 {
                c.note_block(DATA + 0x1800, 0x20);
                c.note_block(DATA + 0x2000, 0x400);
                c.note_block(NEWMEM, cap.wrapping_add(0x400).wrapping_shl(2));
                adopt_map_offsets(c, DATA + 0x1800);
                adopt_opcodes(c, DATA + 0x2000);
                // Code the compiler wrote through the typed array: newer than the guest bytes.
                for i in 0..8 {
                    set_op_word(c, DATA + 0x2000 + 4 * i, seed.rotate_left(i) ^ 0xa5a5_0000);
                }
            }
        });
    }

    /// The free-id stack, the 0x800-node list and the cleared fields (stale words in them, and
    /// in words the constructor leaves: the token, its text, the nodes' other words); the whole
    /// parser is compared. Half the seeds the parser is typed.
    #[test]
    fn parser_ctor_boundary() {
        store_v0!(t, a_parser_ctor);
        run(t, 0x0032_1428, 12, &|c, r, seed| {
            for off in [
                PR_NUM_IDENTIFIERS,
                PR_LINE,
                PR_LINE_START,
                PR_ERROR,
                PR_FILE_NAME,
                PR_TOKEN,
                PR_TOKEN_TEXT,
            ] {
                let v = r.next_u32() | 1;
                put32(c, PARSER + off, v);
            }
            put32(c, PARSER + PR_NUM_FREE_REGS, r.next_u32() % 70);
            for i in [0, 1, 0x3ff, 0x7ff] {
                for off in [0x0, 0x4, 0x8, 0xc] {
                    let v = r.next_u32();
                    put32(c, node_addr(PARSER, i) + off, v);
                }
            }
            args(c, &[PARSER, DATA + 0x100, r.next_u32() % 0x1000]);
            parser_block(c, seed % 2 == 1);
        });
    }

    #[test]
    fn create_parser_boundary() {
        run(a_create_parser, 0x0032_0db0, 40, &|c, r, _| {
            let v = r.next_u32();
            put32(c, SELF + IM_PARSER, v);
            // The allocator notes the block it hands out (the fake allocator answers
            // `ALLOCMEM`): the typed side adopts the parser there before the constructor.
            c.note_block(ALLOCMEM, PARSER_SIZE);
            args(c, &[SELF, DATA + 0x2000, r.next_u32() % 0x4000]);
        });
    }

    /// Both buffers set, one set, none.
    #[test]
    fn free_boundary() {
        run(a_free, 0x0032_0d08, 96, &|c, _r, seed| {
            put32(
                c,
                SELF + IM_OFFSETS,
                if seed % 3 == 0 { 0 } else { DATA + 0x400 },
            );
            put32(
                c,
                SELF + IM_CODE,
                if seed % 2 == 0 { 0 } else { DATA + 0x800 },
            );
            args(c, &[SELF]);
            // Half the seeds: both are adopted arrays.
            if (seed / 6) % 2 == 1 {
                c.note_block(DATA + 0x400, 0x20);
                c.note_block(DATA + 0x800, 0x40);
                adopt_map_offsets(c, DATA + 0x400);
                adopt_opcodes(c, DATA + 0x800);
            }
        });
    }

    /// A loaded buffer (freed) and none (not freed), several sizes.
    #[test]
    fn parse_file_boundary() {
        run(a_parse_file, 0x0032_0d50, 96, &|c, _r, seed| {
            put32(c, ANS_FILE_SIZE, DATA + 0x2000 + 16 * seed);
            put32(
                c,
                ANS_FILE_V0,
                if seed % 3 == 0 { 0 } else { DATA + 0x3000 },
            );
            args(c, &[SELF, DATA + 0x1000]);
        });
    }

    /// Already at a semicolon, at the end of the file, a token script of random types ending in
    /// the semicolon; half the seeds the parser is typed (the token reader's fake writes the
    /// token into it).
    #[test]
    fn skip_statement_boundary() {
        run(a_skip_statement, 0x0032_1590, 96, &|c, r, seed| {
            let first = [TOKEN_SEMICOLON, TOKEN_EOF, 3, 7][(seed % 4) as usize];
            put32(c, PARSER + PR_TOKEN, first);
            put32(c, TOK_IDX, 0);
            for i in 0..7u32 {
                put32(c, TOKS + 4 * i, r.next_u32() % 4);
            }
            put32(c, TOKS + 4 * 7, TOKEN_SEMICOLON);
            args(c, &[PARSER]);
            parser_block(c, (seed / 4) % 2 == 1);
        });
    }

    /// A tree of nodes of every type (the jump table of the image is loaded), children later in
    /// the array than their parent or null, a free list to push on; null node; the children
    /// recurse through the real body on both sides (this crate's port: `fake_free_node`). Half
    /// the seeds the parser is typed.
    #[test]
    fn free_node_boundary() {
        run(a_free_node, 0x0032_1638, 300, &|c, r, seed| {
            elf_image(c);
            let node = |i: u32| node_addr(PARSER, i);
            put32(
                c,
                PARSER + PR_FREE_NODES,
                if seed % 4 == 0 { 0 } else { node(9) },
            );
            // A tree, not a DAG: every node has one parent (a freed node's first
            // child word becomes the free-list link, so a shared node would send the
            // old body round a cycle). Children come from the next unused nodes.
            let mut next = 1u32;
            for i in 0..8u32 {
                let ty = match r.next_u32() % 8 {
                    0 => 0x22 + r.next_u32() % 4,
                    _ => r.next_u32() % 0x22,
                };
                put32(c, node(i) + NODE_TYPE, ty);
                for k in 0..3 {
                    let child = if next < 8 && r.next_u32() % 3 != 0 {
                        next += 1;
                        node(next - 1)
                    } else {
                        0
                    };
                    put32(c, node(i) + NODE_CHILD + 4 * k, child);
                }
            }
            args(c, &[PARSER, if seed % 11 == 10 { 0 } else { node(0) }]);
            parser_block(c, (seed / 12) % 2 == 1);
        });
    }
}

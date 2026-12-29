//! The final UI forwarding boundaries: native control flow with live legacy ABI lanes.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::ui_runtime_support::ui_text_set_wide_string_internal;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

const OBJECT_FLAGS: u32 = 0x14;
const GROUP_CHILDREN: u32 = 0x74;
const PASSIVE_DISPLAY: u64 = 1 << 5;
// ELF metadata: Visit is slot +0x10, delta 0, target UIInputVisitor_Visit (0x3a4d00).
const INPUT_VISITOR_VTABLE: u32 = 0x0049_4bb8;
const BASE_VISITOR_VTABLE: u32 = 0x0049_4ce8;
const VISITOR_CONTEXT: u32 = 4;
const OBJECT_VTABLE: u32 = 8;
const NODE_NEXT: u32 = 4;
const TRAVERSE_FLAT_SLOT: u32 = 0x10;
const INPUT_SLOT: u32 = 0x78;
const NODE_FLAT: u32 = 0x0039_7788;
const GROUP_FLAT: u32 = 0x003a_51a0;
const PAIR_FLAT: u32 = 0x0039_bd38;
const INPUT_VISIT: u32 = 0x003a_4d00;
const GROUP_INPUT: u32 = 0x0039_8798;
const INPUT_METHODS: [u32; 7] = [
    0x003a_4bd8,
    0x003a_13e0,
    0x0039_dfe8,
    0x0039_9970,
    0x0039_bed8,
    0x0039_b000,
    GROUP_INPUT,
];
const DIRTY_SLOT: u32 = 0x28;
const OBJECT_SCALE_X: u32 = 0x50;
const OBJECT_WIDTH: u32 = 0x60;
const LINE_BREAK: u32 = 0x004a_47a8;
const GET_FONT: u32 = 0x003a_04f0;
const CHAR_WIDTH: u32 = 0x0039_2c60;

// Unlike gcall, this genuine legacy boundary replaces only the supplied prefix.
// In particular, callback-produced argument lanes must survive to the next call.
fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (i, &argument) in arguments.iter().enumerate() {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The operator a Group's unproved virtual edge receives: the pointer-ABI input visitor. Until
/// an edge needs its address, its two words are the Rust values `INPUT_VISITOR_VTABLE` and the
/// input; once exposed (`Some(at)`, lent for the rest of the Group) its words stay authoritative
/// until the Group returns, as unknown implementations may consume, retain or mutate them.
#[derive(Clone, Copy)]
struct InputOperator {
    input: u32,
    visitor: Option<u32>,
}

impl InputOperator {
    fn table(self, c: &mut Cpu) -> u32 {
        self.visitor
            .map_or(INPUT_VISITOR_VTABLE, |at| c.lw(at) as u32)
    }

    fn input(self, c: &mut Cpu) -> u32 {
        self.visitor.map_or(self.input, |at| {
            c.lw(at.wrapping_add(VISITOR_CONTEXT)) as u32
        })
    }
}

/// A call of a child node that needs the visitor's address.
#[derive(Clone, Copy)]
enum Exposing {
    /// An unknown `traverseFlat(object, visitor, node)`.
    Flat { target: u32, object: u64, node: u64 },
    /// A replaced operator slot `+0x10` (`visitor + delta`, object, visitor).
    Operator {
        target: u32,
        delta: u32,
        object: u64,
    },
    /// An unproved `onInput(this, input, visitor)`; accepted only for a non-null object.
    Input {
        target: u32,
        this: u64,
        input: u32,
        object: u64,
    },
}

impl Exposing {
    fn call(self, c: &mut Cpu, visitor: u32) -> Result<bool, Unwound> {
        let pointer = sx(visitor);
        Ok(match self {
            Self::Flat {
                target,
                object,
                node,
            } => legacy_call(c, target, &[object, pointer, node])? != 0,
            Self::Operator {
                target,
                delta,
                object,
            } => {
                let this = sx(visitor.wrapping_add(delta));
                legacy_call(c, target, &[this, object, pointer])? != 0
            }
            Self::Input {
                target,
                this,
                input,
                object,
            } => legacy_call(c, target, &[this, sx(input), pointer])? != 0 && object != 0,
        })
    }
}

/// What one child node did: accepted the input or not, or it needs the visitor's address.
enum Step {
    Done(bool),
    Exposing(Exposing),
}

/// One child node of a Group: its `traverseFlat`, then (for the three known flat bodies) the
/// operator's slot `+0x10`, then (for the input visitor) the object's `onInput`. A nested Group
/// runs here as a nested call.
fn child_input(c: &mut Cpu, node: u64, operator: InputOperator) -> Result<Step, Unwound> {
    let table = c.lw((node as u32).wrapping_add(OBJECT_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(TRAVERSE_FLAT_SLOT));
    let target = c.lw(table.wrapping_add(TRAVERSE_FLAT_SLOT + 4)) as u32;
    let object = sx((node as u32).wrapping_add(delta as u32));
    if !matches!(target, NODE_FLAT | GROUP_FLAT | PAIR_FLAT) {
        return Ok(Step::Exposing(Exposing::Flat {
            target,
            object,
            node,
        }));
    }
    // All three concrete traverseFlat bodies dispatch directly to operator slot +0x10;
    // Group/Pair do not flatten children.
    let operator_table = operator.table(c);
    let operator_delta = c.lh(operator_table.wrapping_add(TRAVERSE_FLAT_SLOT));
    let operator_target = c.lw(operator_table.wrapping_add(TRAVERSE_FLAT_SLOT + 4)) as u32;
    if operator_target != INPUT_VISIT || operator_delta != 0 {
        return Ok(Step::Exposing(Exposing::Operator {
            target: operator_target,
            delta: operator_delta as u32,
            object,
        }));
    }
    // The input visitor loads this table BEFORE its live input word. Its returned object is
    // not the adjusted input this.
    let table = c.lw((object as u32).wrapping_add(OBJECT_VTABLE)) as u32;
    let input = operator.input(c);
    let delta = c.lh(table.wrapping_add(INPUT_SLOT));
    let target = c.lw(table.wrapping_add(INPUT_SLOT + 4)) as u32;
    let object_this = sx((object as u32).wrapping_add(delta as u32));
    if target == GROUP_INPUT {
        if c.lw((object_this as u32).wrapping_add(OBJECT_FLAGS)) & PASSIVE_DISPLAY != 0 {
            return Ok(Step::Done(false));
        }
        // A nested Group's canonical true makes this input visitor return the original full
        // object and short-circuit.
        let accepted = group_children_input(c, object_this, input)?;
        return Ok(Step::Done(accepted && object != 0));
    }
    if INPUT_METHODS.contains(&target) {
        // All seven concrete methods ignore entry a2. Other opaque CURRENT lanes remain at
        // this ABI boundary, including Menu's still-legacy routes.
        let result = legacy_call(c, target, &[object_this, sx(input)])?;
        return Ok(Step::Done(result != 0 && object != 0));
    }
    // An unproved input implementation can consume the forwarded visitor in a2, so do not
    // fabricate it.
    Ok(Step::Exposing(Exposing::Input {
        target,
        this: object_this,
        input,
        object,
    }))
}

/// A Group's children with Rust-owned input and cursor values: the first child that accepts
/// ends the walk.
fn group_children_input(c: &mut Cpu, group: u64, input: u32) -> Result<bool, Unwound> {
    let first = c.lw((group as u32).wrapping_add(GROUP_CHILDREN + NODE_NEXT));
    children_input(
        c,
        first,
        InputOperator {
            input,
            visitor: None,
        },
    )
}

/// The children from `node` on. The first edge that needs the visitor's address lends it (two
/// words, the input visitor's table and the input) for the rest of the Group, which ends with
/// the base visitor table written back.
fn children_input(c: &mut Cpu, mut node: u64, operator: InputOperator) -> Result<bool, Unwound> {
    loop {
        if c.lw((node as u32).wrapping_add(NODE_NEXT)) == node {
            return Ok(false);
        }
        // Cache only this node's next link. Future tables/links remain live, including while
        // a nested Group runs.
        let next = c.lw((node as u32).wrapping_add(NODE_NEXT));
        let accepted = match child_input(c, node, operator)? {
            Step::Done(accepted) => accepted,
            Step::Exposing(edge) => match operator.visitor {
                Some(visitor) => edge.call(c, visitor)?,
                None => return expose(c, operator.input, edge, next),
            },
        };
        if accepted {
            return Ok(true);
        }
        node = next;
    }
}

/// Lend the visitor for `edge` and the children after it (from `next`).
fn expose(c: &mut Cpu, input: u32, edge: Exposing, next: u64) -> Result<bool, Unwound> {
    lend(c, 0x10, |c, visitor| {
        c.sw(visitor.wrapping_add(VISITOR_CONTEXT), u64::from(input));
        c.sw(visitor, u64::from(INPUT_VISITOR_VTABLE));
        let accepted = edge.call(c, visitor)?
            || children_input(
                c,
                next,
                InputOperator {
                    input,
                    visitor: Some(visitor),
                },
            )?;
        c.sw(visitor, u64::from(BASE_VISITOR_VTABLE));
        Ok(accepted)
    })
}

/// Known flat nodes and plain nested Groups use Rust-owned input/cursor values.
/// Only an unproved virtual edge materializes a pointer-ABI operator.
pub fn ui_group_handle_input(c: &mut Cpu, group: u64, input: u64) -> Result<bool, Unwound> {
    if c.lw((group as u32).wrapping_add(OBJECT_FLAGS)) & PASSIVE_DISPLAY != 0 {
        return Ok(false);
    }
    group_children_input(c, group, input as u32)
}

fn wrapped_wide_at(c: &mut Cpu, text: u64, source: u64, delimiter: u32) -> Flow {
    let object = text as u32;
    let table = c.lw(object.wrapping_add(OBJECT_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(DIRTY_SLOT));
    let target = c.lw(table.wrapping_add(DIRTY_SLOT + 4)) as u32;

    // 0x3a0d00 saves a0/a1 as text/source, then kills a1 at 0x3a0d1c
    // and a0 at 0x3a0d3c (the adjusted this is formed at 0x3a0d48).
    // Incoming a2/a3 reach this virtual call unchanged. At 0x3a0d50 only
    // a0 is replaced, so GetFont sees the callback's CURRENT a1-a3/t0-t3.
    // The font/source locals, not surviving argument registers, drive the
    // continuation. UStr_Len precedes the first local kills of a2/a3 at
    // 0x3a0d84/0x3a0d88. The no-font path has no local kill of either.
    legacy_call(c, target, &[sx(object.wrapping_add(delta as u32)), 1])?;
    let font = legacy_call(c, GET_FONT, &[text])?;
    if font == 0 {
        return Ok(());
    }

    // The old copy followed both callbacks and preceded every glyph query.
    // No glyph query receives this private workspace's address.
    let mut value = Vec::new();
    let mut source = source as u32;
    loop {
        let code = c.lhu(source) as u16;
        value.push(code);
        if code == 0 {
            break;
        }
        source = source.wrapping_add(2);
    }
    let length = value.len() - 1;
    let mut index = 0usize;
    let mut last_space = None;
    let mut width = FpuF32::ZERO;
    while index < length {
        let line_break = c.lhu(delimiter) as u16;
        let code = value[index];
        if code == line_break && value[index + 1] == code {
            last_space = None;
            width = FpuF32::ZERO;
            index += 2;
            continue;
        }

        legacy_call(c, CHAR_WIDTH, &[font, u64::from(code)])?;
        let advance = FpuF32(c.f[0]);
        let scale = FpuF32(c.lwu(object.wrapping_add(OBJECT_SCALE_X)) as u32);
        let limit = FpuF32(c.lwu(object.wrapping_add(OBJECT_WIDTH)) as u32);
        let advance = advance * scale;
        // Scaling and width remain live across the glyph callback; the copied
        // UTF-16 input does not, even if a callback changes the original source.
        width = width + advance;
        if code == u16::from(b' ') {
            last_space = Some(index);
        }
        if limit.lt(width)
            && let Some(space) = last_space
        {
            width = FpuF32::ZERO;
            value[space] = 13;
            index = space;
            last_space = None;
        }
        index += 1;
    }
    ui_text_set_wide_string_internal(c, text, &value)
}

pub fn ui_text_set_wrapped_wide_string(c: &mut Cpu, text: u64, source: u64) -> Flow {
    wrapped_wide_at(c, text, source, LINE_BREAK)
}

fn group_input_a(c: &mut Cpu) {
    let (group, input, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(accepted) = ui_group_handle_input(c, group, input) {
        abi::set_ret(c, u32::from(accepted));
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn wrapped_wide_a(c: &mut Cpu) {
    let (text, source, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let delimiter = (c.g[GP][0] as u32).wrapping_add(0x16b8);
    if wrapped_wide_at(c, text, source, delimiter).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_8798, group_input_a, "cUIGroup_HandleInput"),
    (0x003a_0d00, wrapped_wide_a, "cUIText_setUnicodeStringWrap"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use fakes::{Map, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, SP, T3};

    const GATE: u32 = DATA + 0x3f078;
    const MAGIC: u32 = 0x6e12_0013;
    const BASE: u32 = DATA + 0xe8000;
    const RESULT: u32 = BASE;
    const COUNT: u32 = BASE + 0x20;
    const UNWIND_AT: u32 = BASE + 0x24;
    const VISITOR_RESULT: u32 = BASE + 0x28;
    const FONT_RESULT: u32 = BASE + 0x30;
    const TEXT_RESULT: u32 = BASE + 0x38;
    const MODE: u32 = BASE + 0x40;
    const LINE_RESULT: u32 = BASE + 0x48;
    const LINE_ARRAY_RESULT: u32 = BASE + 0x50;
    const DIRTY_CALLS: u32 = BASE + 0x58;
    const WIDTH_CALLS: u32 = BASE + 0x5c;
    const SOURCE_POINTER: u32 = BASE + 0x60;
    const PERSISTENT_FREES: u32 = BASE + 0x68;
    const SELF: u32 = BASE + 0x1000;
    const INPUT: u32 = BASE + 0x2000;
    const OLD_TEXT: u32 = BASE + 0x2800;
    const OLD_LINES: u32 = BASE + 0x2900;
    const TEXT: u32 = BASE + 0x3000;
    const TABLE: u32 = BASE + 0x4000;
    const TABLE2: u32 = BASE + 0x4100;
    const FONT: u32 = BASE + 0x4200;
    const LINE_ARRAY: u32 = BASE + 0x4400;
    const ALT_TEXT: u32 = BASE + 0x4800;
    const WORKSPACE: u32 = BASE + 0x6000;
    const WORKSPACE_END: u32 = WORKSPACE + 0x1000;
    const JOURNAL: u32 = BASE + 0x8000;

    const DIRTY: u32 = 0x003a_4a08;
    const ACCEPT_VISITOR: u32 = 0x0039_79f8;
    const STYLE: u32 = 0x003a_5e88;
    const STYLE_SLOT: u32 = 0xc0;
    const SET_WIDE_INTERNAL: u32 = 0x003a_0eb0;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const ALLOCATE: u32 = 0x0031_7e30;
    const FREE: u32 = 0x0031_7e98;
    const WIDE_COPY: u32 = 0x003d_be20;
    const WIDE_NCOPY: u32 = 0x003d_be40;
    const WIDE_LENGTH: u32 = 0x003d_bca0;
    const WRAP_LABEL: u32 = 0x0049_4078;
    const TEXT_LABEL: u32 = 0x0049_4088;
    const LINES_LABEL: u32 = 0x0049_4098;
    const TEXT_STRING: u32 = 0xb4;
    const TEXT_CAPACITY: u32 = 0xb8;
    const TEXT_LINE_ARRAY: u32 = 0xac;
    const TEXT_LINE_CAPACITY: u32 = 0xba;
    const TEXT_LINES: u32 = 0xa8;
    const MUTATE_DIRTY: u32 = 1;
    const MUTATE_FONT: u32 = 2;
    const MUTATE_ALLOCATE: u32 = 4;
    const MUTATE_WIDTH: u32 = 8;
    const MUTATE_LINES: u32 = 16;

    fn wide(low: u32, seed: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x1234_5678, u32::MAX][seed as usize % 3]) << 32)
    }

    fn write_wide(c: &mut Cpu, destination: u32, value: &[u16]) {
        for (i, &code) in value.iter().enumerate() {
            c.bus.write16(destination + i as u32 * 2, code);
        }
        c.bus.write16(destination + value.len() as u32 * 2, 0);
    }

    fn hash_wide(c: &mut Cpu, mut source: u32) -> u64 {
        let mut hash = 0x1234u64;
        for _ in 0..1024 {
            let code = c.bus.read16(source);
            if code == 0 {
                return hash;
            }
            hash = hash.rotate_left(7) ^ u64::from(code);
            source = source.wrapping_add(2);
        }
        panic!("unterminated UI ABI fixture");
    }

    // All eight integer and four float lanes are recorded at genuine forwarding
    // edges. Known value interfaces record their consumed arguments only.
    fn record(
        c: &mut Cpu,
        target: u32,
        arguments: usize,
        forwarding: bool,
        visitor: bool,
    ) -> ([u64; 8], u32) {
        let args = std::array::from_fn(|i| c.g[A0 + i][0]);
        let n = c.bus.read32(COUNT);
        assert!(n < 128, "unbounded UI ABI fixture");
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x90;
        c.bus.write32(at, target);
        let count = if forwarding { 8 } else { arguments };
        for (i, &argument) in args.iter().take(count).enumerate() {
            let argument = if visitor && i == 1 { 0 } else { argument };
            c.bus.write64(at + 8 + i as u32 * 8, argument);
        }
        if forwarding {
            for i in 0..4 {
                c.bus.write32(at + 0x48 + i * 4, c.f[12 + i as usize]);
            }
        }
        (args, at)
    }

    fn finish(c: &mut Cpu, target: u32, result: Option<u64>) {
        let n = c.bus.read32(COUNT) - 1;
        fakes::fake_call(c, target);
        if let Some(result) = result {
            c.g[V0][0] = result;
        }
        for register in A0..=T3 {
            c.g[register][0] = fakes::mix(u64::from(target) ^ u64::from(n) << 32 ^ register as u64);
        }
        for register in 12..16 {
            c.f[register] = 0x3f00_0000 ^ target ^ register as u32 ^ n.rotate_left(8);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! fake {
        ($name:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                ($body)(c);
            }
        };
    }

    fake!(
        visitor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            fall_back(c, prev_cell(visitor));
        }
    );

    fake!(
        dirty,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let n = c.bus.read32(DIRTY_CALLS);
            c.bus.write32(DIRTY_CALLS, n + 1);
            record(c, DIRTY, 2, n == 0, false);
            if c.bus.read32(MODE) & MUTATE_DIRTY != 0 {
                let source = c.bus.read64(SOURCE_POINTER) as u32;
                c.bus.write16(source, if n == 0 { 32 } else { 68 });
                c.bus.write32(SELF + OBJECT_VTABLE, TABLE2);
            }
            finish(c, DIRTY, None);
        }
    );

    fake!(
        get_font,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, GET_FONT, 1, true, false);
            if c.bus.read32(MODE) & MUTATE_FONT != 0 {
                let source = c.bus.read64(SOURCE_POINTER) as u32;
                c.bus.write16(source + 2, u16::from(b'F'));
                c.bus.write16(source + 6, 0);
                c.bus.write32(SELF + OBJECT_SCALE_X, 1.5f32.to_bits());
            }
            let result = c.bus.read64(FONT_RESULT);
            finish(c, GET_FONT, Some(result));
        }
    );

    fake!(
        allocate,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.g[A1][0] as u32 == WRAP_LABEL {
                // Only the old wrapper owns this allocation. No callback gets its
                // pointer; no fake mutation or external journal is attached to it.
                c.g[V0][0] = u64::from(WORKSPACE);
                return abi::ret(c);
            }
            let (args, at) = record(c, ALLOCATE, 4, false, false);
            let text = c.bus.read32(SELF + TEXT_STRING);
            let lines = c.bus.read32(SELF + TEXT_LINES);
            c.bus.write32(at + 0x58, text);
            c.bus.write32(at + 0x5c, lines);
            let result = match args[1] as u32 {
                TEXT_LABEL => {
                    if c.bus.read32(MODE) & MUTATE_ALLOCATE != 0 {
                        let source = c.bus.read64(SOURCE_POINTER) as u32;
                        c.bus.write16(source, u16::from(b'X'));
                        c.bus.write16(source + 4, 0);
                    }
                    c.bus.read64(TEXT_RESULT)
                }
                LINES_LABEL => {
                    if c.bus.read32(MODE) & MUTATE_LINES != 0 {
                        c.bus.write32(SELF + TEXT_STRING, ALT_TEXT);
                        c.bus.write32(SELF + TEXT_LINES, 0x1_0003);
                    }
                    c.bus.read64(LINE_ARRAY_RESULT)
                }
                other => panic!("unexpected persistent allocation label {other:#x}"),
            };
            finish(c, ALLOCATE, Some(result));
        }
    );

    fake!(
        width,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (args, at) = record(c, CHAR_WIDTH, 2, false, false);
            let n = c.bus.read32(WIDTH_CALLS);
            c.bus.write32(WIDTH_CALLS, n + 1);
            let scale = c.bus.read32(SELF + OBJECT_SCALE_X);
            let limit = c.bus.read32(SELF + OBJECT_WIDTH);
            c.bus.write32(at + 0x58, scale);
            c.bus.write32(at + 0x5c, limit);
            if c.bus.read32(MODE) & MUTATE_WIDTH != 0 {
                c.bus.write32(SELF + OBJECT_SCALE_X, 1.5f32.to_bits());
                c.bus.write32(SELF + OBJECT_WIDTH, 2.0f32.to_bits());
                let source = c.bus.read64(SOURCE_POINTER) as u32;
                c.bus.write16(source, u16::from(b'Z'));
                c.bus.write16(source + 4, 0);
                if args[1] == u64::from(b'B') {
                    c.bus.write16(LINE_BREAK, u16::from(b'&'));
                }
            }
            let result = if args[1] == u64::from(b' ') {
                0.75f32
            } else {
                1.25f32
            };
            finish(c, CHAR_WIDTH, None);
            c.f[0] = result.to_bits();
        }
    );

    fake!(
        style,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, STYLE, 2, false, false);
            if c.bus.read32(MODE) & MUTATE_DIRTY != 0 {
                let source = c.bus.read64(SOURCE_POINTER) as u32;
                c.bus.write16(source + 2, u16::from(b'S'));
            }
            finish(c, STYLE, None);
        }
    );

    fake!(
        internal,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            fall_back(c, prev_cell(internal));
        }
    );

    fake!(
        free_text,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (_, at) = record(c, FREE_TEXT, 1, false, false);
            let text = c.bus.read32(SELF + TEXT_STRING);
            let lines = c.bus.read32(SELF + TEXT_LINE_ARRAY);
            c.bus.write32(at + 0x58, text);
            c.bus.write32(at + 0x5c, lines);
            let n = c.bus.read32(COUNT) - 1;
            if n == c.bus.read32(UNWIND_AT) {
                return finish(c, FREE_TEXT, None);
            }
            // Both setters execute the real deletion chain. Persistent frees below
            // are observed by `free`; they are not mapped out with workspace free.
            fall_back(c, prev_cell(free_text));
        }
    );

    fake!(
        free,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.g[A0][0] as u32 == WORKSPACE {
                return abi::ret(c);
            }
            let (args, at) = record(c, FREE, 1, false, false);
            let n = c.bus.read32(PERSISTENT_FREES);
            c.bus.write32(PERSISTENT_FREES, n + 1);
            for i in 0..4 {
                let word = c.bus.read32((args[0] as u32).wrapping_add(i * 4));
                c.bus.write32(at + 0x58 + i * 4, word);
            }
            c.bus.write16(args[0] as u32, 0xdead);
            finish(c, FREE, None);
        }
    );

    fake!(
        count_lines,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (_, at) = record(c, COUNT_LINES, 1, false, false);
            let text = c.bus.read32(SELF + TEXT_STRING);
            let hash = hash_wide(c, text);
            c.bus.write64(at + 0x58, hash);
            let result = c.bus.read64(LINE_RESULT);
            finish(c, COUNT_LINES, Some(result));
        }
    );

    fake!(
        real_copy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            fall_back(c, prev_cell(real_copy));
        }
    );
    fake!(
        real_ncopy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            fall_back(c, prev_cell(real_ncopy));
        }
    );
    fake!(
        real_length,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            fall_back(c, prev_cell(real_length));
        }
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        macro_rules! install {
            ($slot:path, $fake:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!($slot)),
                    $fake,
                    prev_cell($fake),
                );
            };
        }
        install!(ee::s13::OVERRIDE_003979F8, visitor);
        install!(ee::s13::OVERRIDE_003A4A08, dirty);
        install!(ee::s13::OVERRIDE_003A5E88, style);
        install!(ee::s13::OVERRIDE_003A04F0, get_font);
        install!(ee::s10::OVERRIDE_00317E30, allocate);
        install!(ee::s14::OVERRIDE_003DBE20, real_copy);
        install!(ee::s14::OVERRIDE_003DBE40, real_ncopy);
        install!(ee::s13::OVERRIDE_00392C60, width);
        install!(ee::s13::OVERRIDE_003A0EB0, internal);
        install!(ee::s13::OVERRIDE_003A0B38, free_text);
        install!(ee::s13::OVERRIDE_003A0B90, count_lines);
        install!(ee::s10::OVERRIDE_00317E98, free);
        install!(ee::s14::OVERRIDE_003DBCA0, real_length);
        for offset in (0..0x10000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write64(FONT_RESULT, wide(FONT, seed + 1));
        c.bus.write64(TEXT_RESULT, wide(TEXT, seed + 2));
        c.bus.write64(LINE_ARRAY_RESULT, wide(LINE_ARRAY, seed + 1));
        c.bus.write64(LINE_RESULT, 1);
        c.bus.write64(SOURCE_POINTER, wide(INPUT, seed + 1));
        c.bus.write32(SELF + OBJECT_VTABLE, TABLE);
        c.bus.write32(SELF + OBJECT_SCALE_X, 1.0f32.to_bits());
        c.bus.write32(SELF + OBJECT_WIDTH, 4.0f32.to_bits());
        c.bus.write32(SELF + TEXT_STRING, OLD_TEXT);
        c.bus.write32(SELF + TEXT_LINE_ARRAY, OLD_LINES);
        c.bus.write32(SELF + TEXT_LINES, 2);
        c.bus.write16(SELF + TEXT_CAPACITY, 17);
        c.bus.write16(SELF + TEXT_LINE_CAPACITY, 3);
        for (table, delta) in [(TABLE, 4i16), (TABLE2, -8)] {
            c.bus.write16(table + DIRTY_SLOT, delta as u16);
            c.bus.write32(table + DIRTY_SLOT + 4, DIRTY);
            c.bus.write16(table + STYLE_SLOT, delta as u16);
            c.bus.write32(table + STYLE_SLOT + 4, STYLE);
        }
        // The real vtables' slots (the text vtable's dirty and style slots, the input visitor's
        // slot at 0x10), written here: the synthetic image has hash words there.
        c.bus.write32(0x0049_4588 + DIRTY_SLOT + 4, DIRTY);
        c.bus.write32(0x0049_4588 + STYLE_SLOT + 4, STYLE);
        c.bus.write16(INPUT_VISITOR_VTABLE + 0x10, 0);
        c.bus.write32(INPUT_VISITOR_VTABLE + 0x14, 0x003a_4d00);
        let delimiter = (c.g[GP][0] as u32).wrapping_add(0x16b8);
        assert_eq!(delimiter, LINE_BREAK);
        c.bus.write16(delimiter, u16::from(b'\\'));
        write_wide(c, INPUT, &[65, 66, 67]);
        write_wide(c, OLD_TEXT, &[88, 13, 89]);
        write_wide(c, ALT_TEXT, &[88, 13, 89, 13, 90]);
        c.bus.write32(OLD_LINES, OLD_TEXT);
        c.bus.write32(OLD_LINES + 4, OLD_TEXT + 4);
        c.g[A0][0] = wide(SELF, seed);
        c.g[A1][0] = wide(INPUT, seed + 1);
        c.g[A2][0] = wide(0x8765_4321, seed + 2);
        c.g[A3][0] = wide(0x8123_4567, seed);
        for i in 4..8 {
            c.g[A0 + i][0] = wide(0x9123_0000 + i as u32 * 0x101, seed + i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3f20_1234 + seed * 0x101 + i as u32;
        }
        c.pc = entry;
    }

    mod group_composition {
        use super::*;

        const ACCEPT_AT: u32 = BASE + 0x70;
        const CHANGES: u32 = BASE + 0x74;
        const A: u32 = BASE + 0x2000;
        const B: u32 = BASE + 0x2200;
        const C: u32 = BASE + 0x2400;
        const D: u32 = BASE + 0x2600;
        const CHILD: u32 = BASE + 0x3000;
        const DEEP_LEAF: u32 = BASE + 0x6800;
        const TABLE_A: u32 = BASE + 0x7000;
        const TABLE_B: u32 = BASE + 0x7100;
        const TABLE_GROUP: u32 = BASE + 0x7200;
        const TABLE_MENU: u32 = BASE + 0x7300;
        const TABLE_ALT: u32 = BASE + 0x7400;
        const TABLE_OPERATOR: u32 = BASE + 0x7500;
        const TABLE_UNKNOWN: u32 = BASE + 0x7600;
        const TABLE_UNKNOWN_INPUT: u32 = BASE + 0x7700;
        const TABLE_SCROLL: u32 = BASE + 0x7800;
        const TABLE_LIST_BOX: u32 = BASE + 0x7900;
        // Explicit mock extension interfaces, not arbitrary unrelated game
        // methods. Their unknown contracts are not asserted scanner-closed.
        const UNKNOWN_FLAT: u32 = fakes::FAKE;
        const UNKNOWN_OPERATOR: u32 = fakes::FAKE + 0x20;
        const UNKNOWN_INPUT: u32 = fakes::FAKE + 0x40;
        const CHANGE_LINKS: u32 = 1;
        const END_NEXT: u32 = 2;
        const CHANGE_CONTEXT: u32 = 4;
        const CHANGE_OPERATOR: u32 = 8;

        #[derive(Default)]
        struct Observed {
            visitor: u32,
            leaf_stack: u64,
        }

        fn input_record(c: &mut Cpu, target: u32) -> ([u64; 8], u32) {
            let (args, at) = record(c, target, 2, false, false);
            // a2 is scanner-no for every concrete input method. Every other
            // opaque lane is still journaled, including Menu's live entry a3.
            for i in 3..8 {
                c.bus.write64(at + 8 + i as u32 * 8, args[i]);
            }
            for i in 0..4 {
                c.bus.write32(at + 0x48 + i * 4, c.f[12 + i as usize]);
            }
            let stack = c.g[SP][0];
            c.state::<Observed>().leaf_stack = stack;
            (args, at)
        }

        fn answer(c: &mut Cpu) -> u64 {
            if c.bus.read32(COUNT) - 1 == c.bus.read32(ACCEPT_AT) {
                c.bus.read64(VISITOR_RESULT)
            } else {
                0
            }
        }

        fn leaf(c: &mut Cpu, target: u32) {
            input_record(c, target);
            let n = c.bus.read32(COUNT) - 1;
            let changes = c.bus.read32(CHANGES);
            if n == 0 && changes & CHANGE_LINKS != 0 {
                c.bus
                    .write32(SELF + GROUP_CHILDREN + NODE_NEXT, SELF + 0x80);
                c.bus.write32(A + NODE_NEXT, SELF + 0x80);
                c.bus.write32(B + OBJECT_VTABLE, TABLE_ALT);
                c.bus.write32(B + NODE_NEXT, D);
                c.bus.write32(SELF + OBJECT_FLAGS, u32::MAX);
            }
            if n == 0 && changes & END_NEXT != 0 {
                c.bus.write32(B + NODE_NEXT, B);
            }
            let pointer = c.state::<Observed>().visitor;
            if pointer != 0 && changes & CHANGE_CONTEXT != 0 {
                let input = c.bus.read32(pointer + VISITOR_CONTEXT);
                c.bus
                    .write32(pointer + VISITOR_CONTEXT, input.wrapping_add(1));
            }
            let result = answer(c);
            finish(c, target, Some(result));
        }

        macro_rules! input_fake {
            ($name:ident, $target:expr, $old:path) => {
                fake!($name, $old, |c: &mut Cpu| { leaf(c, $target) });
            };
        }

        input_fake!(
            object_input,
            0x003a_4bd8,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        input_fake!(
            scroll_input,
            0x003a_13e0,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        input_fake!(
            slider_input,
            0x0039_dfe8,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        input_fake!(
            list_box_input,
            0x0039_9970,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        input_fake!(
            pair_input,
            0x0039_bed8,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        input_fake!(
            menu_input,
            0x0039_b000,
            ssx3_game_base::difftest::fakes::deleted_body
        );

        fake!(
            real_node,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c: &mut Cpu| {
                fall_back(c, prev_cell(real_node));
            }
        );
        fake!(
            real_flat_group,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c: &mut Cpu| {
                fall_back(c, prev_cell(real_flat_group));
            }
        );
        fake!(
            real_flat_pair,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c: &mut Cpu| {
                fall_back(c, prev_cell(real_flat_pair));
            }
        );
        fake!(
            real_input_visit,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c: &mut Cpu| {
                fall_back(c, prev_cell(real_input_visit));
            }
        );
        fake!(
            real_group,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c: &mut Cpu| {
                fall_back(c, prev_cell(real_group));
            }
        );

        fn extension(c: &mut Cpu, target: u32) {
            if c.bus.read32(GATE) != MAGIC
                || !matches!(target, UNKNOWN_FLAT | UNKNOWN_OPERATOR | UNKNOWN_INPUT)
            {
                return fakes::fake_call(c, target);
            }
            let (args, at) = record(c, target, 8, true, target == UNKNOWN_FLAT);
            let pointer = match target {
                UNKNOWN_FLAT => args[1] as u32,
                UNKNOWN_OPERATOR => {
                    c.bus.write64(at + 8, 0);
                    c.bus.write64(at + 24, 0);
                    c.bus
                        .write32(at + 0x60, (args[0] as u32).wrapping_sub(args[2] as u32));
                    args[2] as u32
                }
                _ => {
                    c.bus.write64(at + 24, 0);
                    args[2] as u32
                }
            };
            if c.state::<Observed>().visitor == 0 {
                c.state::<Observed>().visitor = pointer;
            }
            let table = c.bus.read32(pointer);
            let input = c.bus.read32(pointer + VISITOR_CONTEXT);
            c.bus.write32(at + 0x58, table);
            c.bus.write32(at + 0x5c, input);
            c.bus
                .write32(pointer + VISITOR_CONTEXT, input.wrapping_add(1));
            if target == UNKNOWN_FLAT && c.bus.read32(CHANGES) & CHANGE_OPERATOR != 0 {
                c.bus.write32(pointer, TABLE_OPERATOR);
            } else if target == UNKNOWN_OPERATOR {
                c.bus.write32(pointer, INPUT_VISITOR_VTABLE);
            }
            let result = answer(c);
            finish(c, target, Some(result));
        }

        fn slot(c: &mut Cpu, table: u32, at: u32, delta: i16, target: u32) {
            c.bus.write16(table + at, delta as u16);
            c.bus.write32(table + at + 4, target);
        }

        fn list(c: &mut Cpu, group: u32, first: u32) -> u32 {
            let end = group + GROUP_CHILDREN + 0x0c;
            c.bus.write32(group + OBJECT_FLAGS, 0);
            c.bus.write32(group + OBJECT_VTABLE, TABLE_GROUP);
            c.bus.write32(group + GROUP_CHILDREN + NODE_NEXT, first);
            c.bus.write32(end + NODE_NEXT, end);
            end
        }

        fn node(c: &mut Cpu, at: u32, next: u32, table: u32, delta: i16) {
            c.bus.write32(at + NODE_NEXT, next);
            c.bus.write32(at + OBJECT_VTABLE, table);
            let object = at.wrapping_add(delta as u32);
            c.bus.write32(object.wrapping_add(OBJECT_VTABLE), table);
        }

        fn deep(c: &mut Cpu, count: u32) {
            for index in 0..count {
                let group = SELF + index * 0xa0;
                let first = if index + 1 == count {
                    DEEP_LEAF
                } else {
                    group + 0xa0
                };
                let end = list(c, group, first);
                c.bus.write32(first + NODE_NEXT, end);
            }
            node(c, DEEP_LEAF, SELF + (count - 1) * 0xa0 + 0x80, TABLE_A, -32);
        }

        fn setup_group(c: &mut Cpu, seed: u32) {
            setup(c, seed, GROUP_INPUT);
            macro_rules! install {
                ($slot:path, $fake:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!($slot)),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            install!(ee::s13::OVERRIDE_00397788, real_node);
            install!(ee::s13::OVERRIDE_003A51A0, real_flat_group);
            install!(ee::s13::OVERRIDE_0039BD38, real_flat_pair);
            install!(ee::s13::OVERRIDE_003A4D00, real_input_visit);
            install!(ee::s13::OVERRIDE_00398798, real_group);
            install!(ee::s13::OVERRIDE_003A4BD8, object_input);
            install!(ee::s13::OVERRIDE_003A13E0, scroll_input);
            install!(ee::s13::OVERRIDE_0039DFE8, slider_input);
            install!(ee::s13::OVERRIDE_00399970, list_box_input);
            install!(ee::s13::OVERRIDE_0039BED8, pair_input);
            install!(ee::s13::OVERRIDE_0039B000, menu_input);
            c.hooks.miss = extension;
            for (table, flat, delta, input, input_delta) in [
                (TABLE_A, NODE_FLAT, -32, 0x003a_4bd8, 12),
                (TABLE_B, PAIR_FLAT, 32, 0x0039_dfe8, -16),
                (TABLE_GROUP, GROUP_FLAT, 0, GROUP_INPUT, 0),
                (TABLE_MENU, GROUP_FLAT, 0, 0x0039_b000, 0),
                (TABLE_ALT, PAIR_FLAT, 0, 0x0039_bed8, -12),
                (TABLE_UNKNOWN, UNKNOWN_FLAT, 0, 0x003a_4bd8, 0),
                (TABLE_UNKNOWN_INPUT, NODE_FLAT, 0, UNKNOWN_INPUT, 0),
                (TABLE_SCROLL, NODE_FLAT, 0, 0x003a_13e0, 0),
                (TABLE_LIST_BOX, NODE_FLAT, 0, 0x0039_9970, 0),
            ] {
                slot(c, table, TRAVERSE_FLAT_SLOT, delta, flat);
                slot(c, table, INPUT_SLOT, input_delta, input);
            }
            slot(c, TABLE_OPERATOR, TRAVERSE_FLAT_SLOT, -4, UNKNOWN_OPERATOR);
            let end = list(c, SELF, A);
            node(c, A, B, TABLE_A, -32);
            node(c, B, C, TABLE_B, 32);
            node(c, C, end, TABLE_SCROLL, 0);
            node(c, D, end, TABLE_LIST_BOX, 0);
            c.bus.write32(ACCEPT_AT, u32::MAX);
            c.bus.write64(
                VISITOR_RESULT,
                [0, 1, 0x1234_5678_0000_0000, u64::MAX][seed as usize / 16 % 4],
            );
            c.g[A1][0] = wide(
                [0, 0x42, 0x8123_4567, u32::MAX][seed as usize / 16 % 4],
                seed,
            );
            match seed % 16 {
                0 => c.bus.write32(SELF + OBJECT_FLAGS, 0x20),
                1 => c.bus.write32(SELF + GROUP_CHILDREN + NODE_NEXT, end),
                2 => c.bus.write32(A + NODE_NEXT, end),
                4..=6 => c.bus.write32(ACCEPT_AT, seed % 16 - 4),
                7 => c.bus.write32(CHANGES, CHANGE_LINKS),
                8 => c.bus.write32(CHANGES, END_NEXT),
                9 => {
                    let child_end = list(c, CHILD, A);
                    c.bus.write32(A + NODE_NEXT, child_end);
                    c.bus.write32(SELF + GROUP_CHILDREN + NODE_NEXT, CHILD);
                    c.bus.write32(CHILD + NODE_NEXT, B);
                    c.bus.write32(CHANGES, CHANGE_LINKS);
                }
                10 => {
                    deep(c, 12);
                    c.bus.write32(ACCEPT_AT, 0);
                }
                11 => node(c, A, B, TABLE_MENU, 0),
                12 | 13 => {
                    node(c, A, B, TABLE_UNKNOWN, 0);
                    c.bus.write32(
                        CHANGES,
                        CHANGE_CONTEXT | if seed % 16 == 13 { CHANGE_OPERATOR } else { 0 },
                    );
                    if seed / 16 % 3 == 2 {
                        c.bus.write32(ACCEPT_AT, u32::from(seed % 16 == 13));
                    }
                }
                14 => {
                    node(c, A, B, TABLE_UNKNOWN_INPUT, 0);
                    if seed / 16 % 3 == 2 {
                        c.bus.write32(ACCEPT_AT, 0);
                    }
                }
                15 => {
                    list(c, CHILD, A);
                    c.bus.write32(CHILD + OBJECT_FLAGS, 0x20);
                    c.bus.write32(CHILD + NODE_NEXT, B);
                    c.bus.write32(SELF + GROUP_CHILDREN + NODE_NEXT, CHILD);
                }
                _ => {}
            }
            if seed >= 16 {
                c.bus.write32(UNWIND_AT, seed / 16 - 1);
            }
        }

        fn outcome(c: &mut Cpu) {
            if c.pc == difftest::RA {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            c.bus.write32(RESULT + 8, c.pc);
            let pointer = c.state::<Observed>().visitor;
            if pointer != 0 {
                let table = c.bus.read32(pointer);
                let input = c.bus.read32(pointer + VISITOR_CONTEXT);
                c.bus.write32(RESULT + 12, table);
                c.bus.write32(RESULT + 16, input);
            }
        }

        fn new(c: &mut Cpu) {
            group_input_a(c);
            outcome(c);
        }

        fn map(_: &mut Cpu, call: &[u64; 7]) -> Map {
            match call[0] as u32 {
                ACCEPT_VISITOR | NODE_FLAT | GROUP_FLAT | PAIR_FLAT | INPUT_VISIT | GROUP_INPUT => {
                    Map::Drop(0)
                }
                target if INPUT_METHODS.contains(&target) => {
                    let mut call = *call;
                    call[3] = 0; // proven unused entry a2, not opaque a3
                    Map::As(call)
                }
                _ => Map::Keep,
            }
        }

        #[test]
        fn ui_group_handle_input_boundary() {
            // Compose the actual List/three node methods/InputVisitor/Groups.
            // Keep every leaf/extension call and all meaningful ABI lanes.
            // Passive/empty, all three flat methods and six external onInput
            // targets, signed deltas, input truncation, full-width answers,
            // short circuit, cached-next/live future tables, nested Groups,
            // sentinel mutation, unknown node/input/operator context changes,
            // post-exposure sampling, cleanup and early/deep unwind.
            fakes::boundary_mapped(new, 192, &setup_group, map, &[]);

            let mut c = difftest::fresh();
            setup_group(&mut c, 3);
            deep(&mut c, 128);
            let stack = c.g[SP][0];
            c.bus.write32(ACCEPT_AT, 0);
            c.bus.write64(VISITOR_RESULT, 0x8000_0000_0000_0000);
            group_input_a(&mut c);
            assert_eq!(c.pc, difftest::RA);
            assert_eq!(c.g[V0][0], 1);
            assert_eq!(c.g[SP][0], stack);
            assert_eq!(c.state::<Observed>().leaf_stack, stack);
            assert_eq!(c.state::<Observed>().visitor, 0);
        }
    }

    fn new_wrapped(c: &mut Cpu) {
        wrapped_wide_a(c);
        c.bus.write32(RESULT, c.pc);
    }

    fn workspace_map(_: &mut Cpu, call: &[u64; 7]) -> Map {
        let target = call[0] as u32;
        let private = |pointer: u64| (WORKSPACE..WORKSPACE_END).contains(&(pointer as u32));
        match target {
            // The real setter/length/copy chain produces the same persistent
            // text from the old workspace as the native owned-value API.
            SET_WIDE_INTERNAL | WIDE_LENGTH => return Map::Drop(0),
            ALLOCATE if call[2] as u32 == WRAP_LABEL => return Map::Drop(u64::from(WORKSPACE)),
            FREE if call[1] as u32 == WORKSPACE => return Map::Drop(0),
            WIDE_COPY | WIDE_NCOPY if private(call[1]) || private(call[2]) => {
                return Map::Drop(0);
            }
            _ => {}
        }
        let arguments = match target {
            DIRTY | STYLE | CHAR_WIDTH => 2,
            GET_FONT | FREE_TEXT | COUNT_LINES | FREE => 1,
            ALLOCATE => 4,
            _ => return Map::Keep,
        };
        // These interfaces do not consume scratch integer/float lanes left
        // behind by the removed allocator/copy. Forwarding at the initial
        // dirty/GetFont edges is still checked in the full eight-lane journal.
        let mut normalized = [0; 7];
        normalized[..=arguments].copy_from_slice(&call[..=arguments]);
        Map::As(normalized)
    }

    fn wrapped_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x003a_0d00);
        match seed % 16 {
            0 => c.bus.write64(
                FONT_RESULT,
                if seed / 16 % 2 == 0 {
                    0
                } else {
                    0x1234_5678_0000_0000
                },
            ),
            1 => {
                write_wide(c, INPUT, &[]);
                if seed / 16 % 2 != 0 {
                    c.bus.write64(TEXT_RESULT, 0);
                }
            }
            2 => {
                write_wide(c, INPUT, &[65]);
                c.bus.write64(
                    TEXT_RESULT,
                    if seed / 16 % 3 == 2 {
                        0x1234_5678_0000_0000
                    } else {
                        wide(TEXT + 4, seed)
                    },
                );
            }
            3 => c.bus.write32(SELF + OBJECT_WIDTH, 2.0f32.to_bits()),
            4 => {
                write_wide(c, INPUT, &[92, 92, 65, 92, 92]);
                c.bus.write64(LINE_RESULT, 3);
            }
            5 => write_wide(c, INPUT, &[92, 65, 92, 66]),
            6 => {
                write_wide(c, INPUT, &[32, 65, 66, 67]);
                c.bus.write32(SELF + OBJECT_WIDTH, 0.5f32.to_bits());
                c.bus.write64(LINE_RESULT, 3);
            }
            7 => {
                write_wide(c, INPUT, &[65, 66, 32, 67, 68, 32, 69, 70]);
                c.bus.write32(SELF + OBJECT_WIDTH, 3.0f32.to_bits());
                c.bus.write64(LINE_RESULT, 3);
                c.bus.write32(MODE, MUTATE_LINES);
            }
            8 => {
                write_wide(c, INPUT, &[65, 32, 66]);
                c.bus.write32(SELF + OBJECT_WIDTH, 2.0f32.to_bits());
                c.bus.write64(LINE_RESULT, 3);
            }
            9 => {
                write_wide(c, INPUT, &[65, 66, 67, 68, 69, 70]);
                c.bus
                    .write32(MODE, MUTATE_DIRTY | MUTATE_FONT | MUTATE_ALLOCATE);
                c.bus.write64(LINE_RESULT, 3);
            }
            10 => {
                write_wide(c, INPUT, &[65, 66, 67, 32, 38, 38, 32, 68, 69, 70]);
                c.bus.write32(MODE, MUTATE_WIDTH);
                c.bus.write64(LINE_RESULT, 3);
            }
            11 => {
                write_wide(c, SELF + OBJECT_SCALE_X, &[32, 0x3f80, 65, 66]);
                c.g[A1][0] = wide(SELF + OBJECT_SCALE_X, seed + 1);
                c.bus.write64(SOURCE_POINTER, c.g[A1][0]);
                c.bus.write32(MODE, MUTATE_WIDTH);
            }
            12 => {
                write_wide(c, INPUT, &[32, 65, 32, 66, 67]);
                c.bus.write32(SELF + TEXT_STRING, INPUT);
                c.bus.write32(MODE, MUTATE_DIRTY);
            }
            13 => {
                c.bus.write64(LINE_RESULT, 0xffff_ffff_0000_0003);
            }
            14 => {
                write_wide(c, INPUT, &vec![92; 800]);
            }
            _ => {
                let mut value = vec![92; 800];
                value.push(65);
                write_wide(c, INPUT, &value);
            }
        }
        if seed >= 16 {
            c.bus.write32(UNWIND_AT, seed / 16 - 1);
        }
    }

    #[test]
    fn ui_text_set_wrapped_wide_string_boundary() {
        // Compose actual old setters, deletion and UStr length/copy chains.
        // Only the private workspace's allocation/copies/free/RAM disappear.
        // All persistent allocations, frees, dirty/style/font/glyph/count
        // journals and callback mutations remain. Cover empty/missing/wide font,
        // separators, overflow/rewind, exact limit, source snapshots after the
        // initial callbacks but before glyph/internal callbacks, source aliases,
        // packed/null/wide persistent destinations, 800/801 cutoff, line-array
        // mutations, signed-wide line counts and surviving callee unwinds.
        fakes::boundary_mapped(
            new_wrapped,
            192,
            &wrapped_setup,
            workspace_map,
            &[WORKSPACE..WORKSPACE_END],
        );
        let mut c = difftest::fresh();
        wrapped_setup(&mut c, 7);
        wrapped_wide_a(&mut c);
        assert_eq!(c.pc, difftest::RA);
        assert!(c.bus.read32(PERSISTENT_FREES) > 0);
        assert_ne!(c.bus.read32(SELF + TEXT_STRING), 0);
    }
}

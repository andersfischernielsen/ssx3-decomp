//! Flat-list traversal and the input operator, with Rust-owned visitor context.
//!
//! 0x3979f8 kills incoming a2 at 0x397a08, then supplies the current node
//! there at every call. Incoming a3/t0-t3/f12-f15 are neither read nor killed
//! locally: they reach the node's `traverseFlat` interface (vptr +8, slot
//! byte +0x10, function +0x14). The widget family has three concrete targets:
//! cListNode 0x397788, cUIGroup/cUIMenu 0x3a51a0 and cUIPair 0x39bd38.
//! Their descendant argument contracts are not inferred from their arity.
//! In particular, replacing this dispatch with a direct input callback is
//! not valid for arbitrary nodes: Group and Pair override `traverseFlat`.
//!
//! 0x3a4d00 saves the entire incoming a1 as its result object, then kills a1
//! at 0x3a4d14 with `lw(visitor+4)` and a0 at 0x3a4d18/24 with adjusted this.
//! Incoming a2/a3/t0-t3/f12-f15 are never read or overwritten locally: they
//! reach cUIThing/UIObject::onInput (vptr +8, slot byte +0x78, fn +0x7c).
//! The continuation tests the whole returned v0 and returns either zero or
//! the entire original object value; it reads no surviving argument lane.
//! The seven concrete onInput targets are listed in the interface fixture;
//! their descendant lane contracts remain unresolved, not assumed unary.

use crate::abi;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const NODE_NEXT: u32 = 4;
const NODE_VTABLE: u32 = 8;
const TRAVERSE_FLAT_SLOT: u32 = 0x10;
const INPUT_SLOT: u32 = 0x78;
const VISITOR_INPUT: u32 = 4;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    // Replace only the explicitly supplied prefix. Opaque lanes, including
    // clobbers from a preceding callback, remain at this legacy boundary.
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Visit each non-sentinel node until a full-width nonzero result is returned.
///
/// The callback receives the node and its vtable, read before caching its next
/// link. The cached link survives the callback, but the following node's links
/// and table remain live. The closure's context never needs a guest pointer.
pub fn ui_list_accept_with(
    c: &mut Cpu,
    list: u64,
    mut visit: impl FnMut(&mut Cpu, u64, u64) -> Result<u64, Unwound>,
) -> Result<u64, Unwound> {
    let mut node = c.lw(field(list, NODE_NEXT));
    loop {
        if c.lw(field(node, NODE_NEXT)) == node {
            return Ok(0);
        }
        let table = c.lw(field(node, NODE_VTABLE));
        let next = c.lw(field(node, NODE_NEXT));
        let result = visit(c, node, table)?;
        if result != 0 {
            return Ok(result);
        }
        node = next;
    }
}

/// Pointer-ABI adapter for an arbitrary `cListOperator`, including live changes
/// to that operator by a callback. This is node dispatch, not operator dispatch.
pub fn ui_list_accept_visitor(c: &mut Cpu, list: u64, visitor: u64) -> Result<u64, Unwound> {
    ui_list_accept_with(c, list, |c, node, table| {
        let delta = c.lh(field(table, TRAVERSE_FLAT_SLOT));
        let target = c.lw(field(table, TRAVERSE_FLAT_SLOT + 4));
        legacy_call(
            c,
            target as u32,
            &[sx((node as u32).wrapping_add(delta as u32)), visitor, node],
        )
    })
}

fn list_adapter(c: &mut Cpu) {
    let (list, visitor, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = ui_list_accept_visitor(c, list, visitor) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn input_visit_at(c: &mut Cpu, object: u64, table: u64, input: u32) -> Result<u64, Unwound> {
    let delta = c.lh(field(table, INPUT_SLOT));
    let target = c.lw(field(table, INPUT_SLOT + 4));
    let accepted = legacy_call(
        c,
        target as u32,
        &[sx((object as u32).wrapping_add(delta as u32)), sx(input)],
    )?;
    Ok(if accepted == 0 { 0 } else { object })
}

/// Visit with a Rust-owned input address, without a guest `cListOpOnInput`.
///
/// The legacy operator stores its input pointer with sw and reloads it with
/// lw. A u32 here preserves that truncation and the sign extension at dispatch,
/// even if a native caller originally received a noncanonical 64-bit pointer.
pub fn ui_input_visit(c: &mut Cpu, object: u64, input: u32) -> Result<u64, Unwound> {
    let table = c.lw(field(object, NODE_VTABLE));
    input_visit_at(c, object, table, input)
}

/// Compatibility entry for remaining pointer-ABI operators. Load the object's
/// table before the live input word, in the same order as the old entry.
pub fn ui_input_visitor_visit(c: &mut Cpu, visitor: u64, object: u64) -> Result<u64, Unwound> {
    let table = c.lw(field(object, NODE_VTABLE));
    let input = c.lw(field(visitor, VISITOR_INPUT)) as u32;
    input_visit_at(c, object, table, input)
}

fn input_adapter(c: &mut Cpu) {
    let (visitor, object, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = ui_input_visitor_visit(c, visitor, object) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_79f8, list_adapter, "UIList_AcceptVisitor"),
    (0x003a_4d00, input_adapter, "UIInputVisitor_Visit"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use fakes::{fall_back, hook, prev_cell};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f088;
    const MAGIC: u32 = 0x6e12_0016;
    const BASE: u32 = DATA + 0x130000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const ACCEPT_AT: u32 = BASE + 12;
    const CALLBACK_RESULT: u32 = BASE + 16;
    const OUTCOME: u32 = BASE + 24;
    const RESULT: u32 = BASE + 32;
    const UNWIND_PC: u32 = BASE + 40;
    const REPEAT: u32 = BASE + 44;
    const FIRST_RESULT: u32 = BASE + 48;
    const LIST: u32 = BASE + 0x1000;
    const SENTINEL: u32 = LIST + 0x0c;
    const NODE_ONE: u32 = BASE + 0x2000;
    const NODE_TWO: u32 = BASE + 0x2200;
    const NODE_THREE: u32 = BASE + 0x2400;
    const NODE_FOUR: u32 = BASE + 0x2600;
    const VISITOR: u32 = BASE + 0x3000;
    const TABLE_ONE: u32 = BASE + 0x4000;
    const TABLE_TWO: u32 = BASE + 0x4200;
    const TABLE_THREE: u32 = BASE + 0x4400;
    const TABLE_FOUR: u32 = BASE + 0x4600;
    const JOURNAL: u32 = BASE + 0x8000;

    const NODE_FLAT: u32 = 0x0039_7788;
    const GROUP_FLAT: u32 = 0x003a_51a0;
    const PAIR_FLAT: u32 = 0x0039_bd38;
    const NODE_TABLE: u32 = 0x0049_4cc0;
    const GROUP_TABLE: u32 = 0x0049_49e8;
    const MENU_TABLE: u32 = 0x0049_4928;
    const PAIR_TABLE: u32 = 0x0049_4868;
    const OBJECT_TABLE: u32 = 0x0049_4bd8;
    const INPUT_OPERATOR_TABLE: u32 = 0x0049_4bb8;
    const INPUT_INTERFACES: &[(u32, u32)] = &[
        (OBJECT_TABLE, 0x003a_4bd8),
        (0x0049_41b8, 0x003a_4bd8), // cUIVector
        (0x0049_4278, 0x003a_13e0), // cUITextScroll
        (0x0049_4348, 0x0039_dfe8), // cUISlider
        (0x0049_4408, 0x003a_4bd8), // cUIProgress
        (0x0049_44c8, 0x003a_4bd8), // cUIScrollBar
        (0x0049_4588, 0x003a_4bd8), // cUIText
        (0x0049_4798, 0x0039_9970), // cUIListBox
        (PAIR_TABLE, 0x0039_bed8),
        (MENU_TABLE, 0x0039_b000),
        (GROUP_TABLE, 0x0039_8798),
        (0x0049_4aa8, 0x003a_4bd8), // cUIIcon
    ];
    const INPUT_TARGETS: &[u32] = &[
        0x003a_4bd8,
        0x003a_13e0,
        0x0039_dfe8,
        0x0039_9970,
        0x0039_bed8,
        0x0039_b000,
        0x0039_8798,
    ];

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x1234_5678, u32::MAX][seed as usize % 3]) << 32)
    }

    fn record(c: &mut Cpu, target: u32) -> ([u64; 8], u32) {
        let arguments = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let index = c.bus.read32(COUNT);
        assert!(index < 8, "bounded input visitor fixture");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x80;
        c.bus.write32(at, target);
        // Descendant contracts remain open. No higher lane is discarded merely
        // because the general boundary oracle records only a0-a3/f12-f13.
        for (i, &argument) in arguments.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
        }
        for i in 0..4 {
            c.bus.write32(at + 0x48 + i * 4, c.f[12 + i as usize]);
        }
        (arguments, index)
    }

    fn finish_callback(c: &mut Cpu, target: u32, index: u32) {
        fakes::fake_call(c, target);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ i as u64);
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(u64::from(target) ^ u64::from(index) << 24 ^ i as u64) as u32;
        }
        c.g[V0][0] = if index == c.bus.read32(ACCEPT_AT) {
            c.bus.read64(CALLBACK_RESULT)
        } else {
            0
        };
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn node_callback(c: &mut Cpu, target: u32) {
        let (arguments, index) = record(c, target);
        let at = JOURNAL + index * 0x80;
        let visitor = arguments[1] as u32;
        let visitor_table = c.bus.read32(visitor);
        let input = c.bus.read32(visitor + VISITOR_INPUT);
        c.bus.write32(at + 0x58, visitor_table);
        c.bus.write32(at + 0x5c, input);
        if c.bus.read32(MUTATE) != 0 {
            // The operator stays a pointer ABI: its changed words are visible
            // to subsequent callbacks, not captured by native traversal.
            c.bus.write32(visitor, visitor_table ^ 0xabc0_0000);
            c.bus
                .write32(visitor + VISITOR_INPUT, input.wrapping_add(1));
            if index == 0 {
                c.bus.write32(LIST + NODE_NEXT, SENTINEL);
                c.bus.write32(NODE_ONE + NODE_NEXT, SENTINEL);
                c.bus.write32(NODE_TWO + NODE_VTABLE, TABLE_FOUR);
                match c.bus.read32(MUTATE) {
                    1 => c.bus.write32(NODE_TWO + NODE_NEXT, NODE_FOUR),
                    2 => c.bus.write32(NODE_TWO + NODE_NEXT, NODE_TWO),
                    _ => {}
                }
            }
        }
        finish_callback(c, target, index);
    }

    macro_rules! node_fake {
        ($fake:ident, $target:expr, $old:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $old);
                }
                node_callback(c, $target);
            }
        };
    }

    node_fake!(node_flat, NODE_FLAT, ee::s13::f_00397788__generated);
    node_fake!(group_flat, GROUP_FLAT, ee::s13::f_003a51a0__generated);
    node_fake!(pair_flat, PAIR_FLAT, ee::s13::f_0039bd38__generated);

    fn input_callback(c: &mut Cpu, target: u32) {
        let (_, index) = record(c, target);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(NODE_ONE + NODE_VTABLE, TABLE_FOUR);
            c.bus.write32(NODE_ONE + NODE_NEXT, NODE_FOUR);
            c.bus.write32(VISITOR, 0x1234_5678);
            let input = c.bus.read32(VISITOR + VISITOR_INPUT);
            c.bus.write32(VISITOR + VISITOR_INPUT, input ^ 0x8000_0042);
            // Results still name the original object, not callback arguments,
            // the adjusted this, a changed table, or any of these live words.
        }
        finish_callback(c, target, index);
    }

    macro_rules! input_fake {
        ($fake:ident, $target:expr, $old:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $old);
                }
                input_callback(c, $target);
            }
        };
    }

    input_fake!(object_input, 0x003a_4bd8, ee::s13::f_003a4bd8__generated);
    input_fake!(scroll_input, 0x003a_13e0, ee::s13::f_003a13e0__generated);
    input_fake!(slider_input, 0x0039_dfe8, ee::s13::f_0039dfe8__generated);
    input_fake!(list_box_input, 0x0039_9970, ee::s13::f_00399970__generated);
    input_fake!(pair_input, 0x0039_bed8, ee::s13::f_0039bed8__generated);
    input_fake!(menu_input, 0x0039_b000, ee::s13::f_0039b000__generated);
    input_fake!(group_input, 0x0039_8798, ee::s13::f_00398798__generated);

    fn slot(c: &mut Cpu, table: u32, offset: u32, delta: i16, target: u32) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write16(table + offset + 2, 0);
        c.bus.write32(table + offset + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, 0);
        c.bus.write32(ACCEPT_AT, u32::MAX);
        c.bus.write64(CALLBACK_RESULT, 0x8000_0000_0000_0000);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write32(REPEAT, 0);
        c.bus.write64(FIRST_RESULT, 0);
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_00397788),
            node_flat,
            prev_cell(node_flat),
        );
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A51A0),
            group_flat,
            prev_cell(group_flat),
        );
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039BD38),
            pair_flat,
            prev_cell(pair_flat),
        );
        for (table, target) in [
            (NODE_TABLE, NODE_FLAT),
            (OBJECT_TABLE, NODE_FLAT),
            (GROUP_TABLE, GROUP_FLAT),
            (MENU_TABLE, GROUP_FLAT),
            (PAIR_TABLE, PAIR_FLAT),
        ] {
            assert_eq!(c.bus.read16(table + TRAVERSE_FLAT_SLOT), 0);
            assert_eq!(c.bus.read32(table + TRAVERSE_FLAT_SLOT + 4), target);
        }
        slot(c, TABLE_ONE, TRAVERSE_FLAT_SLOT, -24, NODE_FLAT);
        slot(c, TABLE_TWO, TRAVERSE_FLAT_SLOT, 12, GROUP_FLAT);
        slot(c, TABLE_THREE, TRAVERSE_FLAT_SLOT, -8, PAIR_FLAT);
        slot(c, TABLE_FOUR, TRAVERSE_FLAT_SLOT, -36, PAIR_FLAT);
        c.bus.write32(LIST + NODE_NEXT, NODE_ONE);
        c.bus.write32(SENTINEL + NODE_NEXT, SENTINEL);
        for (node, next, table) in [
            (NODE_ONE, NODE_TWO, TABLE_ONE),
            (NODE_TWO, NODE_THREE, TABLE_TWO),
            (NODE_THREE, SENTINEL, TABLE_THREE),
            (NODE_FOUR, SENTINEL, TABLE_THREE),
        ] {
            c.bus.write32(node + NODE_NEXT, next);
            c.bus.write32(node + NODE_VTABLE, table);
        }
        assert_eq!(c.bus.read16(INPUT_OPERATOR_TABLE + TRAVERSE_FLAT_SLOT), 0);
        assert_eq!(
            c.bus.read32(INPUT_OPERATOR_TABLE + TRAVERSE_FLAT_SLOT + 4),
            0x003a_4d00
        );
        c.bus.write32(VISITOR, INPUT_OPERATOR_TABLE);
        c.bus.write32(VISITOR + 4, 0x8123_4567 ^ seed);
        for (i, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8000_0010 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3e80_0000 ^ seed.rotate_left(9) ^ i as u32;
        }
        c.g[A0][0] = wide(seed, LIST);
        c.g[A1][0] = wide(seed / 3, VISITOR);
    }

    fn input_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x003a_4d00);
        for &(table, target) in INPUT_INTERFACES {
            assert_eq!(c.bus.read16(table + INPUT_SLOT), 0);
            assert_eq!(c.bus.read32(table + INPUT_SLOT + 4), target);
        }
        for (slot, fake) in [
            (
                addr_of_mut!(ee::s13::OVERRIDE_003A4BD8),
                object_input as GuestFn,
            ),
            (addr_of_mut!(ee::s13::OVERRIDE_003A13E0), scroll_input),
            (addr_of_mut!(ee::s13::OVERRIDE_0039DFE8), slider_input),
            (addr_of_mut!(ee::s13::OVERRIDE_00399970), list_box_input),
            (addr_of_mut!(ee::s13::OVERRIDE_0039BED8), pair_input),
            (addr_of_mut!(ee::s13::OVERRIDE_0039B000), menu_input),
            (addr_of_mut!(ee::s13::OVERRIDE_00398798), group_input),
        ] {
            hook(slot, fake, prev_cell(fake));
        }
        let target = INPUT_TARGETS[seed as usize % INPUT_TARGETS.len()];
        let next_target = INPUT_TARGETS[(seed as usize + 1) % INPUT_TARGETS.len()];
        slot(
            c,
            TABLE_ONE,
            INPUT_SLOT,
            [-28, 20, -4][seed as usize / 7 % 3],
            target,
        );
        slot(c, TABLE_FOUR, INPUT_SLOT, -40, next_target);
        c.bus.write32(NODE_ONE + NODE_VTABLE, TABLE_ONE);
        c.g[A0][0] = wide(seed, VISITOR);
        c.g[A1][0] = wide(seed / 7, NODE_ONE);
        let input = [0, 0x0000_0042, 0x8123_4567, u32::MAX][seed as usize / 7 % 4];
        c.bus.write32(VISITOR + VISITOR_INPUT, input);
    }

    fn finish(c: &mut Cpu, return_address: u32) {
        if c.pc == return_address {
            c.bus.write32(OUTCOME, 1);
            c.bus.write64(RESULT, c.g[V0][0]);
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    fn old_list(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        ee::s13::f_003979f8__generated(c);
        finish(c, return_address);
    }

    fn new_list(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        list_adapter(c);
        finish(c, return_address);
    }

    #[test]
    fn ui_list_accept_visitor_boundary() {
        // Empty/one/three nodes; first/middle/last acceptance and all rejected;
        // high-only results; signed this deltas; current/future link and table
        // mutations; changed operator words; every callback can unwind. All
        // eight integer and four float argument lanes survive conservatively.
        fakes::boundary(old_list, new_list, 72, &|c, seed| {
            setup(c, seed, 0x0039_79f8);
            match seed % 12 {
                0 => c.bus.write32(LIST + NODE_NEXT, SENTINEL),
                1 => c.bus.write32(NODE_ONE + NODE_NEXT, SENTINEL),
                2..=4 => c.bus.write32(ACCEPT_AT, seed % 12 - 2),
                5 => c.bus.write32(MUTATE, 1),
                6 => c.bus.write32(MUTATE, 2),
                7 => c.bus.write32(MUTATE, 3),
                8..=10 => c.bus.write32(UNWIND_AT, seed % 12 - 8),
                _ => {}
            }
            let result = [1, 0x8000_0000_0000_0000, u64::MAX][seed as usize / 12 % 3];
            c.bus.write64(CALLBACK_RESULT, result);
        });
    }

    fn run_input(c: &mut Cpu, implementation: GuestFn) {
        let (visitor, object, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
        implementation(c);
        if c.pc == ra as u32 && c.bus.read32(REPEAT) != 0 {
            c.bus.write64(FIRST_RESULT, c.g[V0][0]);
            c.g[A0][0] = visitor;
            c.g[A1][0] = object;
            c.g[RA][0] = ra;
            c.pc = 0x003a_4d00;
            implementation(c);
        }
        finish(c, ra as u32);
    }

    fn old_input(c: &mut Cpu) {
        run_input(c, ee::s13::f_003a4d00__generated);
    }

    fn new_input(c: &mut Cpu) {
        run_input(c, input_adapter);
    }

    #[test]
    fn ui_input_visitor_visit_boundary() {
        // All seven real UI input implementations; reject/accept/high-only
        // answers; noncanonical object and operator high words; sign-extended
        // input words; positive/negative this deltas; changed object/operator
        // state and input read again on the second visit; both unwinds.
        fakes::boundary(old_input, new_input, 126, &|c, seed| {
            input_setup(c, seed);
            let case = seed / 7 % 9;
            c.bus
                .write32(ACCEPT_AT, if case == 0 { u32::MAX } else { 0 });
            let result = [1, 0x8000_0000_0000_0000, u64::MAX][case as usize % 3];
            c.bus.write64(CALLBACK_RESULT, result);
            c.bus.write32(MUTATE, u32::from(case >= 3));
            c.bus.write32(REPEAT, u32::from(case >= 4));
            if matches!(case, 2 | 5) {
                c.bus.write32(UNWIND_AT, 0);
            } else if case == 6 {
                c.bus.write32(UNWIND_AT, 1);
            }
        });
    }

    fn value_input_adapter(c: &mut Cpu) {
        let (visitor, object, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
        let input = c.bus.read32(field(visitor, VISITOR_INPUT));
        if let Ok(result) = ui_input_visit(c, object, input) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn new_value_input(c: &mut Cpu) {
        run_input(c, value_input_adapter);
    }

    #[test]
    fn ui_input_visit_value_boundary() {
        // The Rust value follows the same interface as the live pointer
        // adapter, without constructing any operator in production.
        fakes::boundary(old_input, new_value_input, 42, &|c, seed| {
            input_setup(c, seed);
            c.bus.write32(ACCEPT_AT, if seed / 7 == 0 { 1 } else { 0 });
            c.bus.write32(MUTATE, seed / 14);
            if seed / 7 == 2 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }
}

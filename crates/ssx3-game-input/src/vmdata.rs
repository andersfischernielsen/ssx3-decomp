//! The compiled input-map data as typed state (`docs/plans/typed-state.md`): the code buffers
//! ("TempOpCodes", "InputOpCodes"), the statement offsets ("InputMapTable"), the input VM's state
//! (`cInputExec`) and the input-map parser (`cInputMapParser`).
//!
//! **Code and offsets.** [`OpCodes`] and [`MapOffsets`] are guest arrays of words, the whole
//! allocation (the words and the bytes after the last whole word). [`op_word`], [`set_op_word`],
//! [`set_op_half`], [`statement_words`], [`map_offset`] and [`set_map_offset`] take the guest
//! address of the word and find the typed array that holds it, else use the guest bytes. None of
//! the helpers adopts: the creators do ([`adopt_opcodes`], [`adopt_map_offsets`]).
//!
//! **The VM.** [`InputExec`] is a plain Rust value, never in guest RAM. Its old `0x188` layout
//! exists only for the adapters of the old VM addresses ([`InputExec::load`], [`InputExec::store`]).
//!
//! **The parser.** `cInputMapParser` (0x109ec) is three typed parts keyed at their addresses:
//! [`InputParser`] (the header; it skips the other two), [`ParseNodes`] (the 0x800 parse nodes at
//! `+0xe4`) and [`Identifiers`] (the count and the 0x200 identifiers at `+0x80e4`). A pointer into
//! them (a node pointer, an identifier entry) stays the `u32` the guest holds: [`node`] and
//! [`with_node`] follow it. [`adopt_parser`] adopts all three parts.
//!
//! Strings: [`cstr`], [`eq_ignore_case_c`] and [`eq_ignore_case_n`] (newlib's `strcasecmp` and
//! `strncasecmp` equality: ASCII `tolower` only) and [`guest_cstr`] (rodata is not typed: raw
//! reads).

use ssx3_ee_rt::bus::Bus;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_ee_rt::{Cpu, GuestArray};

// --- Code buffers and offset tables. ----------------------------------------------------------

/// What both word arrays offer.
trait WordArray: GuestArray {
    fn count(&self) -> u32;
    fn word(&self, i: u32) -> Option<u32>;
    fn word_mut(&mut self, i: u32) -> Option<&mut u32>;
}

macro_rules! word_array {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        pub struct $name {
            words: Vec<u32>,
            tail: Vec<u8>,
        }

        impl $name {
            /// The word `i`.
            pub fn get(&self, i: u32) -> Option<u32> {
                self.words.get(i as usize).copied()
            }

            /// The word `i`, to change.
            pub fn get_mut(&mut self, i: u32) -> Option<&mut u32> {
                self.words.get_mut(i as usize)
            }

            /// How many whole words there are.
            pub fn len(&self) -> u32 {
                self.words.len() as u32
            }

            /// Whether there is no whole word.
            pub fn is_empty(&self) -> bool {
                self.words.is_empty()
            }
        }

        impl GuestArray for $name {
            fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
                let n = len / 4;
                $name {
                    words: (0..n)
                        .map(|i| bus.read32(addr.wrapping_add(4 * i)))
                        .collect(),
                    tail: bus.read_bytes(addr.wrapping_add(4 * n), (len - 4 * n) as usize),
                }
            }

            fn store(&self, bus: &mut Bus, addr: u32) {
                for (i, &w) in self.words.iter().enumerate() {
                    bus.write32(addr.wrapping_add(4 * i as u32), w);
                }
                bus.write_bytes(addr.wrapping_add(4 * self.len()), &self.tail);
            }
        }

        impl WordArray for $name {
            fn count(&self) -> u32 {
                self.len()
            }

            fn word(&self, i: u32) -> Option<u32> {
                self.get(i)
            }

            fn word_mut(&mut self, i: u32) -> Option<&mut u32> {
                self.get_mut(i)
            }
        }
    };
}

word_array! {
    /// A compiled code buffer (`cInputMap::OpCodeBuf`, tags "TempOpCodes" and "InputOpCodes"),
    /// the whole allocation.
    OpCodes
}

word_array! {
    /// The statement offsets (`cInputMap::MapOffset`, tag "InputMapTable"): one word per
    /// statement id, -1 when there is none.
    MapOffsets
}

/// The opcode that ends a statement.
const OP_END: u32 = 0x20;
/// The opcode followed by a literal word.
const OP_LITERAL: u32 = 0;

/// Where the statement that starts at `words[i]` ends (one past its END op): an op-0 literal is
/// skipped, so a literal that looks like END does not end it.
fn statement_end(words: &[u32], i: usize) -> usize {
    let mut j = i;
    while let Some(&w) = words.get(j) {
        j += 1;
        match w & 0x3f {
            OP_LITERAL => j += 1,
            OP_END => break,
            _ => {}
        }
    }
    j.min(words.len())
}

impl OpCodes {
    /// The statement at word `i`: the words from `i` through its END (op 0x20), an op-0 literal
    /// skipped. Past the buffer's end: what is left (nothing for `i` past it).
    pub fn statement(&self, i: u32) -> &[u32] {
        let i = i as usize;
        if i >= self.words.len() {
            return &[];
        }
        &self.words[i..statement_end(&self.words, i)]
    }
}

/// The typed array of type `T` holding the word at `addr` (an interior pointer, on a word
/// boundary), and the word's index in it.
fn holder<T: WordArray>(c: &mut Cpu, addr: u32) -> Option<(u32, u32)> {
    let start = c.block_start(addr)?;
    let off = addr - start;
    if off % 4 != 0 {
        return None;
    }
    let a = c.live_array::<T>(start)?;
    (off / 4 < a.count()).then_some((start, off / 4))
}

/// The word at `addr` of a word array: the typed array's when one holds it, else the guest word.
fn word_at<T: WordArray>(c: &mut Cpu, addr: u32) -> u32 {
    if let Some((start, i)) = holder::<T>(c, addr)
        && let Some(w) = c.live_array::<T>(start).and_then(|a| a.word(i))
    {
        return w;
    }
    c.peek_span(addr, 4, |c| c.bus.read32(addr))
}

/// Set the word at `addr` of a word array, as [`word_at`] finds it.
fn set_word_at<T: WordArray>(c: &mut Cpu, addr: u32, value: u32) {
    if let Some((start, i)) = holder::<T>(c, addr)
        && let Some(w) = c.live_array::<T>(start).and_then(|a| a.word_mut(i))
    {
        *w = value;
        return;
    }
    c.lend_span(addr, 4, |c| c.bus.write32(addr, value));
}

/// Adopt the code buffer at `buf` (just allocated and filled); `None` when `buf` is in no live
/// block.
pub fn adopt_opcodes(c: &mut Cpu, buf: u32) -> Option<&mut OpCodes> {
    c.array::<OpCodes>(buf)
}

/// The code word at `addr`.
pub fn op_word(c: &mut Cpu, addr: u32) -> u32 {
    word_at::<OpCodes>(c, addr)
}

/// Set the code word at `addr`.
pub fn set_op_word(c: &mut Cpu, addr: u32, value: u32) {
    set_word_at::<OpCodes>(c, addr, value);
}

/// Set the halfword at `addr` of a code word, the other half unchanged (the conditional's jump
/// patch at `ins + 2` changes the high half). `addr` is 2-aligned.
pub fn set_op_half(c: &mut Cpu, addr: u32, value: u16) {
    let word = addr & !3;
    let shift = (addr & 2) * 8;
    if let Some((start, i)) = holder::<OpCodes>(c, word)
        && let Some(w) = c.live_array::<OpCodes>(start).and_then(|a| a.word_mut(i))
    {
        *w = (*w & !(0xffff << shift)) | ((value as u32) << shift);
        return;
    }
    c.lend_span(word, 4, |c| c.bus.write16(addr, value));
}

/// The statement that starts at `code` (an interior pointer of a code buffer): the words from
/// there through its END, an op-0 literal skipped. A copy: the code never changes once compiled.
pub fn statement_words(c: &mut Cpu, code: u32) -> Vec<u32> {
    if let Some((start, i)) = holder::<OpCodes>(c, code)
        && let Some(a) = c.live_array::<OpCodes>(start)
    {
        return a.statement(i).to_vec();
    }
    // The guest bytes: read in windows until the END (or the end of the live block).
    const WINDOW: u32 = 256;
    let limit = c.block_len(code).map_or(1 << 16, |n| n / 4);
    let mut words: Vec<u32> = Vec::new();
    while (words.len() as u32) < limit {
        let at = code.wrapping_add(4 * words.len() as u32);
        let n = WINDOW.min(limit - words.len() as u32);
        c.peek_span(at, 4 * n, |c| {
            for k in 0..n {
                words.push(c.bus.read32(at.wrapping_add(4 * k)));
            }
        });
        if statement_complete(&words) {
            words.truncate(statement_end(&words, 0));
            break;
        }
    }
    words
}

/// Whether the statement at `words[0]` reached its END inside `words`.
fn statement_complete(words: &[u32]) -> bool {
    let mut j = 0;
    while let Some(&w) = words.get(j) {
        j += 1;
        match w & 0x3f {
            OP_LITERAL => j += 1,
            OP_END => return true,
            _ => {}
        }
    }
    false
}

/// Adopt the offset table at `table` (just allocated and filled with -1); `None` when `table` is
/// in no live block.
pub fn adopt_map_offsets(c: &mut Cpu, table: u32) -> Option<&mut MapOffsets> {
    c.array::<MapOffsets>(table)
}

/// The offset of statement `id` in the table at `table`.
pub fn map_offset(c: &mut Cpu, table: u32, id: u32) -> u32 {
    word_at::<MapOffsets>(c, table.wrapping_add(id.wrapping_mul(4)))
}

/// Set the offset of statement `id` in the table at `table`.
pub fn set_map_offset(c: &mut Cpu, table: u32, id: u32, value: u32) {
    set_word_at::<MapOffsets>(c, table.wrapping_add(id.wrapping_mul(4)), value);
}

// --- The VM's state. ---------------------------------------------------------------------------

/// `cInputExec`: the VM's state, a local of the `getValue*` functions (never in guest RAM).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputExec {
    /// `DefaultButtonModifier`.
    pub default_modifier: u32,
    /// `Pad` (a `cInputPad*`).
    pub pad: u32,
    /// `Temp[64]`, float bits.
    pub temp: [u32; 64],
    /// `Config[32]`, float bits (index 0 reads 0.0).
    pub config: [u32; 32],
}

impl InputExec {
    /// The bytes of the old guest layout.
    pub const SIZE: u32 = 0x188;

    /// A zeroed VM state with the modifier and the pad set.
    pub fn new(default_modifier: u32, pad: u32) -> Self {
        InputExec {
            default_modifier,
            pad,
            temp: [0; 64],
            config: [0; 32],
        }
    }

    /// The state in the old layout at `vm` (for the adapters of the old VM addresses).
    pub fn load(c: &mut Cpu, vm: u32) -> Self {
        let b = c.bus.read_bytes(vm, Self::SIZE as usize);
        let w = |off: usize| u32::from_le_bytes(b[off..off + 4].try_into().expect("word"));
        InputExec {
            default_modifier: w(0),
            pad: w(4),
            temp: std::array::from_fn(|i| w(8 + 4 * i)),
            config: std::array::from_fn(|i| w(0x108 + 4 * i)),
        }
    }

    /// Write the state in the old layout at `vm`.
    pub fn store(&self, c: &mut Cpu, vm: u32) {
        let mut b = Vec::with_capacity(Self::SIZE as usize);
        b.extend_from_slice(&self.default_modifier.to_le_bytes());
        b.extend_from_slice(&self.pad.to_le_bytes());
        for w in self.temp.iter().chain(&self.config) {
            b.extend_from_slice(&w.to_le_bytes());
        }
        c.bus.write_bytes(vm, &b);
    }
}

// --- The parser. -------------------------------------------------------------------------------

/// The parse nodes' offset in the parser.
pub const NODES_OFFSET: u32 = 0xe4;
/// The identifiers' offset in the parser.
pub const IDENTIFIERS_OFFSET: u32 = 0x80e4;
/// How many parse nodes there are.
pub const NODE_COUNT: u32 = 0x800;
/// The bytes of one parse node.
pub const NODE_BYTES: u32 = 0x10;
/// How many identifiers there are.
pub const IDENTIFIER_COUNT: u32 = 0x200;
/// The bytes of one identifier.
pub const IDENTIFIER_BYTES: u32 = 0x44;

ssx3_ee_rt::guest_struct! {
    /// `cInputMapParser`'s header (0x109ec bytes in all; the parse nodes and the identifiers are
    /// [`ParseNodes`] and [`Identifiers`]).
    pub struct InputParser: 0x109ec {
        0x00000 =>
            /// `File`: the map file's text.
            pub file: u32,
        0x00004 =>
            /// `FileLength`.
            pub file_length: u32,
        0x00008 =>
            /// `FilePointer`: the lexer's cursor.
            pub file_pointer: u32,
        0x0000c =>
            /// `FileName[128]`.
            pub file_name: [u8; 0x80],
        0x0008c =>
            /// `LineNumber`.
            pub line_number: u32,
        0x00090 =>
            /// `IsLineStart`.
            pub is_line_start: u32,
        0x00094 =>
            /// `ErrorFlag`.
            pub error_flag: u32,
        0x00098 =>
            /// `CurrentToken`.
            pub current_token: u32,
        0x0009c =>
            /// `TokenText[64]`.
            pub token_text: [u8; 0x40],
        0x000dc =>
            /// `TokenValue` (float bits).
            pub token_value: u32,
        0x000e0 =>
            /// `FreeParseNodes`: the address of the first free node.
            pub free_parse_nodes: u32,
        0x108e8 =>
            /// `CurrentIdentifier`.
            pub current_identifier: u32,
        0x108ec =>
            /// `FreeRegisters[63]`.
            pub free_registers: [u32; 63],
        0x109e8 =>
            /// `NumFreeRegisters`.
            pub num_free_registers: u32,
    }
    skip [(0xe4, 0x8000), (0x80e4, 0x8804)]
}

ssx3_ee_rt::guest_record! {
    /// `tParseNode`.
    pub struct ParseNode: 0x10 {
        0x0 =>
            /// `Type`.
            pub kind: u32,
        0x4 =>
            /// `Operand1` / `Identifier` / `Index` / `Value`; a free node links through it.
            pub a: u32,
        0x8 =>
            /// `Operand2` / `Modifier`.
            pub b: u32,
        0xc =>
            /// `Operand3`.
            pub c: u32,
    }
}

impl ParseNode {
    /// A node with these fields.
    pub fn new(kind: u32, a: u32, b: u32, c: u32) -> Self {
        let mut bytes = [0u8; 0x10];
        for (i, v) in [kind, a, b, c].into_iter().enumerate() {
            bytes[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        <ParseNode as GuestField>::from_le(&bytes)
    }
}

ssx3_ee_rt::guest_struct! {
    /// The parser's parse nodes (`cInputMapParser::ParseNodes`, 0x800 of them at `+0xe4`).
    pub struct ParseNodes: 0x8000 {
        0x0 =>
            /// The nodes.
            pub nodes: [ParseNode; 0x800],
    }
}

ssx3_ee_rt::guest_record! {
    /// `tIdentifier`.
    pub struct Identifier: 0x44 {
        0x00 =>
            /// The name (a NUL-terminated string).
            pub name: [u8; 0x40],
        0x40 =>
            /// The expression (an address).
            pub expression: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// The parser's identifiers (`NumIdentifiers` and `tIdentifier[0x200]` at `+0x80e4`).
    pub struct Identifiers: 0x8804 {
        0x0 =>
            /// `NumIdentifiers`.
            pub count: u32,
        0x4 =>
            /// The entries.
            pub entries: [Identifier; 0x200],
    }
}

/// Adopt the three parts of the parser at `p` (just constructed).
pub fn adopt_parser(c: &mut Cpu, p: u32) {
    c.object::<InputParser>(p);
    c.object::<ParseNodes>(p.wrapping_add(NODES_OFFSET));
    c.object::<Identifiers>(p.wrapping_add(IDENTIFIERS_OFFSET));
}

/// Read the parser header at `p` (the typed header when one lives there, else the guest bytes).
pub fn read_parser<R>(c: &mut Cpu, p: u32, f: impl FnOnce(&InputParser) -> R) -> R {
    c.read_object(p, f)
}

/// Change the parser header at `p`, as [`read_parser`] finds it.
pub fn with_parser<R>(c: &mut Cpu, p: u32, f: impl FnOnce(&mut InputParser) -> R) -> R {
    c.with_view(p, f)
}

/// The address of parse node `i` of the parser at `p`.
pub fn node_addr(p: u32, i: u32) -> u32 {
    p.wrapping_add(NODES_OFFSET)
        .wrapping_add(i.wrapping_mul(NODE_BYTES))
}

/// The typed [`ParseNodes`] holding the node at `addr`: its address and the node's index. `None`
/// for a pointer outside every live typed node array (a view).
fn node_holder(c: &mut Cpu, addr: u32) -> Option<(u32, usize)> {
    let nodes = c.block_start(addr)?.wrapping_add(NODES_OFFSET);
    let off = addr.wrapping_sub(nodes);
    if off >= NODE_COUNT * NODE_BYTES || off % NODE_BYTES != 0 {
        return None;
    }
    c.live_object::<ParseNodes>(nodes)?;
    Some((nodes, (off / NODE_BYTES) as usize))
}

/// The parse node at the guest address `addr`: the typed node when the parser is adopted, else
/// the guest bytes (a null or foreign pointer reads what is there, as the raw access did).
pub fn node(c: &mut Cpu, addr: u32) -> ParseNode {
    if let Some((nodes, i)) = node_holder(c, addr) {
        return c.read_object::<ParseNodes, _>(nodes, |n| n.nodes[i]);
    }
    let bytes = c.peek_span(addr, NODE_BYTES, |c| {
        c.bus.read_bytes(addr, NODE_BYTES as usize)
    });
    <ParseNode as GuestField>::from_le(&bytes)
}

/// Change the parse node at the guest address `addr`, as [`node`] finds it.
pub fn with_node<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut ParseNode) -> R) -> R {
    if let Some((nodes, i)) = node_holder(c, addr) {
        return c.with_view::<ParseNodes, _>(nodes, |n| f(&mut n.nodes[i]));
    }
    c.lend_span(addr, NODE_BYTES, |c| {
        let bytes = c.bus.read_bytes(addr, NODE_BYTES as usize);
        let mut n = <ParseNode as GuestField>::from_le(&bytes);
        let r = f(&mut n);
        let mut out = [0u8; NODE_BYTES as usize];
        GuestField::to_le(&n, &mut out);
        c.bus.write_bytes(addr, &out);
        r
    })
}

/// The address of identifier `i` of the parser at `p`.
pub fn identifier_addr(p: u32, i: u32) -> u32 {
    p.wrapping_add(IDENTIFIERS_OFFSET)
        .wrapping_add(4)
        .wrapping_add(i.wrapping_mul(IDENTIFIER_BYTES))
}

/// Read the parser's identifiers (the parser at `p`).
pub fn read_identifiers<R>(c: &mut Cpu, p: u32, f: impl FnOnce(&Identifiers) -> R) -> R {
    c.read_object(p.wrapping_add(IDENTIFIERS_OFFSET), f)
}

/// Change the parser's identifiers (the parser at `p`), as [`read_identifiers`] finds them.
pub fn with_identifiers<R>(c: &mut Cpu, p: u32, f: impl FnOnce(&mut Identifiers) -> R) -> R {
    c.with_view(p.wrapping_add(IDENTIFIERS_OFFSET), f)
}

// --- Strings. ----------------------------------------------------------------------------------

/// The bytes up to the first NUL (all of them when there is none).
pub fn cstr(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    &s[..n]
}

/// `tolower` of newlib's C locale: ASCII only.
fn lower(b: u8) -> u8 {
    b.to_ascii_lowercase()
}

/// The byte `i` of a string that ends at its NUL or at the end of the slice.
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `strcasecmp(a, b) == 0`: equal up to the NUL, ASCII letters in either case.
pub fn eq_ignore_case_c(a: &[u8], b: &[u8]) -> bool {
    eq_ignore_case_n(a, b, usize::MAX)
}

/// `strncasecmp(a, b, n) == 0`: equal in the first `n` bytes or up to the NUL.
pub fn eq_ignore_case_n(a: &[u8], b: &[u8], n: usize) -> bool {
    for i in 0..n {
        let (x, y) = (lower(at(a, i)), lower(at(b, i)));
        if x != y {
            return false;
        }
        if x == 0 {
            return true;
        }
    }
    true
}

/// The NUL-terminated string at `addr`, at most `max` bytes (without the NUL): rodata is not
/// typed, so these are raw reads.
pub fn guest_cstr(c: &mut Cpu, addr: u32, max: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..max {
        let b = c.bus.read8(addr.wrapping_add(i));
        if b == 0 {
            break;
        }
        out.push(b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An instruction word with opcode `op` and the other bits `rest`.
    fn ins(op: u32, rest: u32) -> u32 {
        (rest << 6) | op
    }

    #[test]
    fn layouts() {
        InputParser::check_layout();
        ParseNodes::check_layout();
        Identifiers::check_layout();
        assert_eq!(InputParser::SIZE, 0x109ec);
        assert_eq!(ParseNodes::SIZE, 0x8000);
        assert_eq!(Identifiers::SIZE, 0x8804);
        assert_eq!(IDENTIFIER_BYTES * IDENTIFIER_COUNT + 4, Identifiers::SIZE);
        // The parts tile the parser: nothing of the header overlaps the other two.
        assert_eq!(
            InputParser::SKIP,
            [
                (NODES_OFFSET as usize, 0x8000),
                (IDENTIFIERS_OFFSET as usize, 0x8804)
            ]
        );
        assert_eq!(NODES_OFFSET + 0x8000, IDENTIFIERS_OFFSET);
        assert_eq!(IDENTIFIERS_OFFSET + 0x8804, 0x108e8);
    }

    #[test]
    fn statement_runs_to_its_end() {
        let mut c = Cpu::detached();
        let (buf, words) = (
            0x0010_0000,
            [ins(1, 5), ins(7, 9), ins(OP_END, 0), ins(1, 1)],
        );
        c.note_block(buf, 16);
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(buf + 4 * i as u32, *w);
        }
        let a = adopt_opcodes(&mut c, buf).expect("adopted");
        assert_eq!(a.statement(0), &words[..3]);
        assert_eq!(a.statement(1), &words[1..3]);
        assert_eq!(a.statement(2), &words[2..3]);
        // No END: what is left. Past the end: nothing.
        assert_eq!(a.statement(3), &words[3..]);
        assert!(a.statement(4).is_empty());
        assert!(a.statement(99).is_empty());
    }

    #[test]
    fn statement_skips_a_literal_that_looks_like_end() {
        let mut c = Cpu::detached();
        let buf = 0x0010_0000;
        // `op 0, literal 0x20, op 1, END`, then the next statement.
        let words = [ins(0, 3), OP_END, ins(1, 2), ins(OP_END, 0), ins(1, 7)];
        c.note_block(buf, 20);
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(buf + 4 * i as u32, *w);
        }
        let a = adopt_opcodes(&mut c, buf).expect("adopted");
        assert_eq!(a.statement(0), &words[..4]);
        // A trailing op 0 with its literal cut off by the buffer's end.
        let mut cut = vec![ins(1, 1), ins(0, 1)];
        cut.push(0xdead_beef);
        let mut c = Cpu::detached();
        c.note_block(buf, 12);
        for (i, w) in cut.iter().enumerate() {
            c.bus.write32(buf + 4 * i as u32, *w);
        }
        let a = adopt_opcodes(&mut c, buf).expect("adopted");
        assert_eq!(a.statement(0), &cut[..]);
        assert_eq!(a.statement(2), &cut[2..]);
    }

    #[test]
    fn statement_words_agree_typed_and_raw() {
        let buf = 0x0010_0000;
        let words = [
            ins(1, 1),
            ins(0, 2),
            OP_END,
            ins(1, 4),
            ins(OP_END, 0),
            ins(3, 0),
        ];
        for adopted in [false, true] {
            let mut c = Cpu::detached();
            c.note_block(buf, 24);
            for (i, w) in words.iter().enumerate() {
                c.bus.write32(buf + 4 * i as u32, *w);
            }
            if adopted {
                adopt_opcodes(&mut c, buf);
            }
            assert_eq!(statement_words(&mut c, buf), words[..5], "{adopted}");
            assert_eq!(statement_words(&mut c, buf + 12), words[3..5], "{adopted}");
            assert_eq!(statement_words(&mut c, buf + 20), words[5..], "{adopted}");
        }
        // Not in any block: read from the bytes until END.
        let mut c = Cpu::detached();
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(buf + 4 * i as u32, *w);
        }
        assert_eq!(statement_words(&mut c, buf + 12), words[3..5]);
    }

    #[test]
    fn op_words_and_halves() {
        let buf = 0x0010_0000;
        for adopted in [false, true] {
            let mut c = Cpu::detached();
            c.note_block(buf, 0x12);
            c.bus.write32(buf + 4, 0x1234_5678);
            if adopted {
                adopt_opcodes(&mut c, buf);
            }
            assert_eq!(op_word(&mut c, buf + 4), 0x1234_5678);
            set_op_half(&mut c, buf + 6, 0xbeef);
            assert_eq!(op_word(&mut c, buf + 4), 0xbeef_5678, "high half only");
            set_op_half(&mut c, buf + 4, 0x1111);
            assert_eq!(op_word(&mut c, buf + 4), 0xbeef_1111);
            set_op_word(&mut c, buf + 8, 0xcafe_f00d);
            assert_eq!(op_word(&mut c, buf + 8), 0xcafe_f00d);
            c.free_block(buf);
            assert_eq!(c.bus.read32(buf + 4), 0xbeef_1111, "{adopted}");
            assert_eq!(c.bus.read32(buf + 8), 0xcafe_f00d, "{adopted}");
        }
    }

    #[test]
    fn map_offsets_are_words_by_id() {
        let table = 0x0020_0000;
        for adopted in [false, true] {
            let mut c = Cpu::detached();
            c.note_block(table, 0x14);
            for i in 0..5 {
                c.bus.write32(table + 4 * i, u32::MAX);
            }
            if adopted {
                adopt_map_offsets(&mut c, table);
            }
            assert_eq!(map_offset(&mut c, table, 3), u32::MAX);
            set_map_offset(&mut c, table, 3, 42);
            assert_eq!(map_offset(&mut c, table, 3), 42);
            assert_eq!(map_offset(&mut c, table, 2), u32::MAX);
            c.free_block(table);
            assert_eq!(c.bus.read32(table + 12), 42, "{adopted}");
        }
    }

    #[test]
    fn exec_round_trips_its_old_layout() {
        let mut c = Cpu::detached();
        let vm = 0x0030_0000;
        let bytes: Vec<u8> = (0..InputExec::SIZE).map(|i| (i * 7) as u8).collect();
        c.bus.write_bytes(vm, &bytes);
        let e = InputExec::load(&mut c, vm);
        assert_eq!(
            e.default_modifier,
            u32::from_le_bytes(bytes[0..4].try_into().unwrap())
        );
        assert_eq!(e.pad, u32::from_le_bytes(bytes[4..8].try_into().unwrap()));
        assert_eq!(
            e.temp[0],
            u32::from_le_bytes(bytes[8..12].try_into().unwrap())
        );
        assert_eq!(
            e.config[1],
            u32::from_le_bytes(bytes[0x10c..0x110].try_into().unwrap())
        );
        c.bus.write_bytes(vm, &[0u8; InputExec::SIZE as usize]);
        e.store(&mut c, vm);
        assert_eq!(c.bus.read_bytes(vm, InputExec::SIZE as usize), bytes);
        assert_eq!(InputExec::new(3, 4).temp, [0; 64]);
    }

    /// A parser block whose bytes are a hash of the offset.
    fn parser_block(c: &mut Cpu, p: u32) {
        c.note_block(p, InputParser::SIZE);
        for off in (0..InputParser::SIZE).step_by(4) {
            c.bus
                .write32(p + off, off.wrapping_mul(0x9e37_79b1) ^ 0x55aa);
        }
    }

    #[test]
    fn parser_parts_agree_typed_and_raw() {
        let p = 0x0040_0000;
        for adopted in [false, true] {
            let mut c = Cpu::detached();
            parser_block(&mut c, p);
            let word = |off: u32| off.wrapping_mul(0x9e37_79b1) ^ 0x55aa;
            if adopted {
                adopt_parser(&mut c, p);
            }
            assert_eq!(read_parser(&mut c, p, |h| h.file_length), word(4));
            assert_eq!(read_parser(&mut c, p, |h| h.file_pointer), word(8));
            assert_eq!(read_parser(&mut c, p, |h| h.free_parse_nodes), word(0xe0));
            assert_eq!(
                read_parser(&mut c, p, |h| h.free_registers[2]),
                word(0x108f4)
            );
            with_parser(&mut c, p, |h| {
                h.num_free_registers = 7;
                h.token_text[0] = b'x';
            });
            assert_eq!(read_parser(&mut c, p, |h| h.num_free_registers), 7);

            let n = node_addr(p, 5);
            assert_eq!(n, p + 0xe4 + 0x50);
            let nd = node(&mut c, n);
            assert_eq!(
                (nd.kind, nd.a, nd.b, nd.c),
                (
                    word(0xe4 + 0x50),
                    word(0xe4 + 0x54),
                    word(0xe4 + 0x58),
                    word(0xe4 + 0x5c)
                )
            );
            with_node(&mut c, n, |x| {
                x.a = 9;
                x.kind = 2;
            });
            let nd = node(&mut c, n);
            assert_eq!((nd.kind, nd.a, nd.b), (2, 9, word(0xe4 + 0x58)));
            // A foreign pointer is a view over the guest bytes.
            let far = 0x0050_0000;
            c.bus.write32(far + 4, 77);
            assert_eq!(node(&mut c, far).a, 77);
            with_node(&mut c, far, |x| x.b = 5);
            assert_eq!(c.bus.read32(far + 8), 5);

            let ia = identifier_addr(p, 3);
            assert_eq!(ia, p + 0x80e4 + 4 + 3 * 0x44);
            assert_eq!(read_identifiers(&mut c, p, |i| i.count), word(0x80e4));
            with_identifiers(&mut c, p, |i| {
                i.entries[3].expression = 0x1234;
                i.entries[3].name[..3].copy_from_slice(b"abc");
                i.count = 4;
            });
            assert_eq!(
                read_identifiers(&mut c, p, |i| i.entries[3].expression),
                0x1234
            );
            c.free_block(p);
            assert_eq!(c.bus.read32(p + 0x109e8), 7, "{adopted}");
            assert_eq!(c.bus.read32(p + 0xe4 + 0x54), 9, "{adopted}");
            assert_eq!(c.bus.read32(ia + 0x40), 0x1234, "{adopted}");
            assert_eq!(c.bus.read32(p + 0x80e4), 4, "{adopted}");
            assert_eq!(c.bus.read8(p + 0x9c), b'x', "{adopted}");
        }
    }

    #[test]
    fn strings() {
        assert_eq!(cstr(b"abc\0def"), b"abc");
        assert_eq!(cstr(b"abc"), b"abc");
        assert_eq!(cstr(b"\0"), b"");

        assert!(eq_ignore_case_c(b"Hello\0", b"hELLO\0xyz"));
        assert!(eq_ignore_case_c(b"", b"\0"));
        assert!(eq_ignore_case_c(b"abc", b"ABC\0"), "the slice end is a NUL");
        assert!(!eq_ignore_case_c(b"abc\0", b"abcd\0"), "prefix");
        assert!(!eq_ignore_case_c(b"abcd\0", b"abc\0"), "prefix, other way");
        assert!(!eq_ignore_case_c(b"abc\0", b"abd\0"));
        // Only ASCII is lowered: 0xc0 and 0xe0 differ, as do 0x80 and 0xff with themselves equal.
        assert!(!eq_ignore_case_c(b"\xc0\0", b"\xe0\0"));
        assert!(eq_ignore_case_c(b"\x80\xff\0", b"\x80\xff\0"));
        assert!(!eq_ignore_case_c(b"\x80\0", b"\0"));
        // `@`/`[` and `` ` ``/`{` sit next to the letters and are not folded.
        assert!(!eq_ignore_case_c(b"@\0", b"`\0"));
        assert!(!eq_ignore_case_c(b"[\0", b"{\0"));

        assert!(eq_ignore_case_n(b"abcX\0", b"ABCY\0", 3));
        assert!(!eq_ignore_case_n(b"abcX\0", b"ABCY\0", 4));
        assert!(
            eq_ignore_case_n(b"abc\0", b"ABC\0zzz", 10),
            "stops at the NUL"
        );
        assert!(eq_ignore_case_n(b"abc", b"xyz", 0), "nothing is compared");
        assert!(!eq_ignore_case_n(b"ab\0", b"abc\0", 3));
        assert!(eq_ignore_case_n(b"ab\0", b"abc\0", 2));
        assert!(!eq_ignore_case_n(b"\xc0", b"\xe0", 1));
    }

    #[test]
    fn guest_cstr_stops_at_the_nul_or_the_cap() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(0x10_1000, b"jump\0tail");
        assert_eq!(guest_cstr(&mut c, 0x10_1000, 64), b"jump");
        assert_eq!(guest_cstr(&mut c, 0x10_1000, 2), b"ju");
        assert_eq!(guest_cstr(&mut c, 0x1004, 64), b"");
        assert_eq!(guest_cstr(&mut c, 0x10_1000, 0), b"");
    }

    #[test]
    fn parse_node_new_sets_the_fields() {
        let n = ParseNode::new(1, 2, 3, 4);
        assert_eq!((n.kind, n.a, n.b, n.c), (1, 2, 3, 4));
        let mut c = Cpu::detached();
        c.bus.write_bytes(0x10_2000, &[0xab; 0x10]);
        let loaded = c.read_object::<ParseNodes, _>(0x10_2000, |n| n.nodes[0]);
        assert_eq!(loaded.kind, 0xabab_abab);
    }
}

//! `quadtree` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-1`): the quadtree node flattener, the memory-card/ASCII
//! conversion helpers, the UTF-16 string copy/find/lower-case helpers, and the cPS2MemCard
//! state accessors and request wrappers.
//!
//! The `cPS2MemCard` object keeps its guest layout (`+4` state, `+0xc` handle/index, `+0x10`
//! pending word, `+0x1c` save slot index, `+0x20`/`+0x2c` payload words, `+0x30` buffer pointer,
//! `+0x40` busy/result word, `+0x4c` state counter, `+0xb9` ASCII name, `+0xf9` ASCII path,
//! `+0x139` directory name, `+0x480` directory entry, `+0x4c0` directory buffer, `+0x1b0` slot
//! names with stride `0x78`, vtable at `+0`), the gp-relative memcard status/info words
//! (`gp+0x848`, `gp+0x84c`, `gp+0x850`, `gp+0x854`), the static SJIS tables (`0x445940`,
//! `0x445950`, `0x445998`, `gp+0x7a0`) and the quadtree arrays stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes, so the call
//! logs match the generated bodies' (same-unit calls included).
//!
//! `QuadTree_FlattenNode` (0x2c2088) is a recursive tree walk in the generated body; the typed
//! body runs the preorder walk with an explicit frame stack (no host-stack recursion), re-reading
//! each sibling after the preceding subtree returns and each node's `self+0x20` base pointer at
//! the original points.
//!
//! `cPS2MemCard_RequestListDirW`, `cPS2MemCard_v38` and `cPS2MemCard_v29` are native: the ASCII
//! text they pass on (the narrowed wide name, the slot's save name) is built as a Rust `Vec<u8>`
//! by the owned cores `quadtree_9::ustr_to_ascii_bytes` and `quadtree_8::save_name_bytes`, and
//! lent to the one callee that takes it (`scratch::lend`).
//! `quad_tree_flatten_node_value` is the owned-count form of the flattener for `QuadTree_Compact`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the stack scratch above), event back-edge delivery timing (native code charges no cycles, so
//! the 60 Hz boundary fixtures never make an event due), stale argument registers for callees that
//! ignore them, `mult` LO/HI leftovers, and the leftover `v0` of void functions. The adapters of
//! the two dispatcher-shaped generated loops accept their entry `pc` and hand other resume `pc`s
//! to the generated body through `jump_out`. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::Unwound;
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const USTR_COPY_2508: u32 = 0x002c_2508;
const USTR_TO_ASCII: u32 = 0x002c_2580;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const MEM_CARD_CTOR: u32 = 0x002c_3fa8;
const MEM_CARD_INIT: u32 = 0x002c_4050;
const MEM_CARD_SET_STATE: u32 = 0x002c_48c0;
const MEM_CARD_CLOSE: u32 = 0x002c_6360;
const MEM_CARD_REQUEST_READ_SAVE: u32 = 0x002c_4788;
const MEM_FREE_2523A8: u32 = 0x0025_23a8;
const BUILTIN_DELETE_317E50: u32 = 0x0031_7e50;
const STRCPY: u32 = 0x0041_66f4;
const SPRINTF: u32 = 0x0041_7828;
const EA_MEMSET: u32 = 0x003e_6448;
const SCE_MC_GET_DIR: u32 = 0x0040_a688;
const SCE_MC_FORMAT: u32 = 0x0040_a998;
const MC_MANAGER_GET_INFO: u32 = 0x0040_a498;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cPS2MemCard` fields.
const MC_STATE: u32 = 0x04;
const MC_HANDLE: u32 = 0x0c;
const MC_PENDING: u32 = 0x10;
const MC_SAVE_INDEX: u32 = 0x1c;
const MC_FIELD_20: u32 = 0x20;
const MC_FIELD_2C: u32 = 0x2c;
const MC_BUFFER: u32 = 0x30;
const MC_FLAG_40: u32 = 0x40;
const MC_FIELD_4C: u32 = 0x4c;
const MC_NAME_ASCII: u32 = 0xb9;
const MC_PATH_ASCII: u32 = 0xf9;
const MC_DIR_NAME: u32 = 0x139;
const MC_SLOT_NAME: u32 = 0x1b0;
const MC_DIR_ENTRY: u32 = 0x480;
const MC_DIR_BUFFER: u32 = 0x4c0;
const MC_SLOT_STRIDE: u32 = 0x78;
const MC_FIELD_3C: u32 = 0x3c;

/// `cPS2MemCard` vtables.
const MC_VTABLE_CTOR: u32 = 0x0048_6f78;
const MC_VTABLE_BASE: u32 = 0x0048_71e8;

/// `cPS2MemCard_GetSaveName` format literals.
const FMT_NAME_TWICE: u32 = 0x004a_3948;
const FMT_NAME_ONCE: u32 = 0x004a_3950;

/// Allocation tag for `cPS2MemCard_Create` (`D_00485FF0`).
const MEM_CARD_ALLOC_TAG: u32 = 0x0048_5ff0;
const MEM_CARD_ALLOC_SIZE: u32 = 0x1500;
const MEM_CARD_ALLOC_ALIGN: u32 = 0x100;

/// `gp`-relative globals.
const GP_MC_INFO_RESULT: u32 = 0x848;
const GP_MC_INFO_1: u32 = 0x84c;
const GP_MC_STATUS: u32 = 0x850;
const GP_MC_INFO_2: u32 = 0x854;
const GP_SJIS_TO_ASCII_RANGE: u32 = 0x7a0;

/// Static SJIS conversion tables.
const ASCII_TO_SJIS_RANGE_TABLE: u32 = 0x0044_5940;
const ASCII_TO_SJIS_PUNCT_TABLE: u32 = 0x0044_5950;
const SJIS_TO_ASCII_PUNCT_TABLE: u32 = 0x0044_5998;

/// Loop back-edge heads of the event checks.
const QUADTREE_FLATTEN_EVENT: u32 = 0x002c_2120;
const ASCII_TO_SJIS_EVENT: u32 = 0x002c_2230;
const USTR_LEN_EVENT: u32 = 0x002c_24e0;
const USTR_FROM_ASCII_EVENT: u32 = 0x002c_2550;
const USTR_COPY_N_EVENT: u32 = 0x002c_25d0;
const USTR_CAT_EVENT: u32 = 0x002c_26a0;
const STR_TO_LOWER_EVENT: u32 = 0x002c_2870;

/// Dispatcher entries and extents of the two resumed generated loops.
const SJIS_TO_ASCII_ENTRY: u32 = 0x002c_2268;
const SJIS_TO_ASCII_END: u32 = 0x002c_22c4;
const STR_TO_LOWER_ENTRY: u32 = 0x002c_2868;
const STR_TO_LOWER_END: u32 = 0x002c_289c;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Sign-extended 32-bit add as the generated bodies leave it (`sx(lo + hi)`).
fn sx_add(lo: u32, hi: u32) -> u64 {
    sx(lo.wrapping_add(hi)) as u64
}

// --- QuadTree_FlattenNode (0x2c2088). ----------------------------------------------------------

/// Where `QuadTree_FlattenNode` keeps its running node count: the guest word its `a2` points at
/// (the register entry), or a Rust value (typed callers whose count is private to them).
trait Counter {
    fn get(&mut self, c: &mut Cpu) -> u32;
    fn set(&mut self, c: &mut Cpu, v: u32);
}

struct GuestCounter(u32);

impl Counter for GuestCounter {
    fn get(&mut self, c: &mut Cpu) -> u32 {
        rd32(c, self.0)
    }
    fn set(&mut self, c: &mut Cpu, v: u32) {
        wr32(c, self.0, v);
    }
}

struct OwnedCounter(u32);

impl Counter for OwnedCounter {
    fn get(&mut self, _c: &mut Cpu) -> u32 {
        self.0
    }
    fn set(&mut self, _c: &mut Cpu, v: u32) {
        self.0 = v;
    }
}

/// Write one flattened node entry (`out[*count] = {node->f0, node->f4}`), record its index in
/// `map[((node - self->base) >> 3) & 0xffff]`, bump `*count`, and answer whether its first child
/// word has bit 0 set. Reads and stores happen in the generated body's exact order.
fn flatten_visit<K: Counter>(
    c: &mut Cpu,
    this: u32,
    out: u32,
    count: &mut K,
    map: u32,
    node: u32,
) -> bool {
    let count_a = count.get(c);
    let payload4 = rd32(c, node.wrapping_add(4));
    let out_a = out.wrapping_add(count_a << 3);
    wr32(c, out_a.wrapping_add(4), payload4);

    let count_b = count.get(c);
    let payload0 = rd32(c, node);
    let out_b = out.wrapping_add(count_b << 3);
    wr32(c, out_b, payload0);

    let base = rd32(c, this.wrapping_add(0x20));
    let count_c = count.get(c);
    let entry = (((node.wrapping_sub(base)) >> 3) & 0xffff) << 2;
    wr32(c, map.wrapping_add(entry), count_c);
    count.set(c, count_c.wrapping_add(1));

    (c.lhu(node) & 1) != 0
}

struct FlattenFrame {
    node: u32,
    next: u32,
}

fn flatten_walk<K: Counter>(c: &mut Cpu, this: u32, out: u32, count: &mut K, map: u32, node: u32) {
    let mut stack: Vec<FlattenFrame> = Vec::new();
    if flatten_visit(c, this, out, count, map, node) {
        stack.push(FlattenFrame { node, next: 0 });
    }
    while !stack.is_empty() {
        let i = stack.last().unwrap().next;
        if i >= 4 {
            stack.pop();
            continue;
        }
        let node = stack.last().unwrap().node;
        stack.last_mut().unwrap().next = i + 1;
        let word = if i == 0 {
            c.lhu(node) as u32
        } else {
            let w = c.lhu(node.wrapping_add(i * 2)) as u32;
            if event_due(c) {
                deliver_event_here(c, QUADTREE_FLATTEN_EVENT);
            }
            w
        };
        let base = rd32(c, this.wrapping_add(0x20));
        let child = base.wrapping_add((word >> 1) << 3);
        if flatten_visit(c, this, out, count, map, child) {
            stack.push(FlattenFrame {
                node: child,
                next: 0,
            });
        }
    }
}

/// `void QuadTree_FlattenNode(self, out, count, map, node)` (0x2c2088): emit a quadtree node into
/// the flat array (`out[*count] = {node->f0, node->f4}`), record its index in `map`
/// (`((node - self->base) >> 3) & 0xffff`), then visit the four children (`base + (word >> 1) * 8`)
/// when the node's first child word has bit 0 set. Iterative preorder with an explicit frame
/// stack (no host-stack recursion); each sibling word and base pointer is re-read when its turn
/// comes. `count` is the guest word holding the running count.
pub fn quad_tree_flatten_node(c: &mut Cpu, this: u32, out: u32, count: u32, map: u32, node: u32) {
    flatten_walk(c, this, out, &mut GuestCounter(count), map, node);
}

/// [`quad_tree_flatten_node`] with the running count as a Rust value (no guest word): the same
/// reads and stores, the count starts at `count` and the final one is returned.
pub fn quad_tree_flatten_node_value(
    c: &mut Cpu,
    this: u32,
    out: u32,
    map: u32,
    node: u32,
    count: u32,
) -> u32 {
    let mut counter = OwnedCounter(count);
    flatten_walk(c, this, out, &mut counter, map, node);
    counter.0
}

/// The bytes to lend for `text` and its terminating NUL (16-byte rounded).
fn text_bytes(text: &[u8]) -> u32 {
    (text.len() as u32 + 1 + 15) & !15
}

/// Lay out `text` and a terminating NUL at `at` (a lent buffer of [`text_bytes`]).
fn put_text(c: &mut Cpu, at: u32, text: &[u8]) {
    for (i, b) in text.iter().enumerate() {
        c.sb(at.wrapping_add(i as u32), *b as u64);
    }
    c.sb(at.wrapping_add(text.len() as u32), 0);
}

// --- MemCard_AsciiToSjisString (0x2c2210). -----------------------------------------------------

/// `void MemCard_AsciiToSjisString(self, dst, src)` (0x2c2210): convert a NUL-terminated ASCII
/// string at `src` to 16-bit SJIS units at `dst`, calling `MemCard_AsciiCharToSjis` for each byte
/// and terminating with 0.
pub fn mem_card_ascii_to_sjis_string(c: &mut Cpu, dst: u32, src: u32) -> R<()> {
    let mut src = src;
    let mut dst = dst;
    if c.lb(src) != 0 {
        loop {
            let ch = c.lbu(src) as u32;
            src = src.wrapping_add(1);
            let code = call_memcard_ascii_char_to_sjis(c, ch)?;
            c.sh(dst, code as u64);
            let more = c.lb(src) != 0;
            dst = dst.wrapping_add(2);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, ASCII_TO_SJIS_EVENT);
            }
        }
    }
    c.sh(dst, 0);
    Ok(())
}

// --- MemCard_SjisToAsciiString (0x2c2268). -----------------------------------------------------

/// `void MemCard_SjisToAsciiString(self, dst, src)` (0x2c2268): convert the 16-bit SJIS string at
/// `src` into single-byte characters at `dst`, calling `MemCard_SjisCharToAscii` with each
/// sign-extended 16-bit unit, and terminate with 0.
pub fn memcard_sjis_to_ascii_string(c: &mut Cpu, dst: u32, src: u32) -> R<()> {
    let mut src = src;
    let mut dst = dst;
    loop {
        let signed = c.lh(src);
        let word = c.lhu(src);
        if signed == 0 {
            break;
        }
        if event_due(c) && back_edge_unwinds(c, 0x002c_2288) {
            return Err(Unwound);
        }
        let code = (word as u16 as i16 as i32) as u32;
        src = src.wrapping_add(2);
        let ascii = call_memcard_sjis_char_to_ascii(c, code)?;
        c.sb(dst, ascii as u64);
        dst = dst.wrapping_add(1);
    }
    c.sb(dst, 0);
    Ok(())
}

// --- cPS2MemCard_Create (0x2c22c8). ------------------------------------------------------------

/// `void* cPS2MemCard_Create()` (0x2c22c8): allocate `0x1500` bytes (tag `0x485ff0`, alignment
/// `0x100`) through `EA_MemAllocNamed`, construct the object and return the whole `v0` the
/// constructor answered.
pub fn c_ps2_mem_card_create(c: &mut Cpu) -> R<u64> {
    let obj = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            MEM_CARD_ALLOC_SIZE as u64,
            MEM_CARD_ALLOC_TAG as u64,
            MEM_CARD_ALLOC_ALIGN as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, MEM_CARD_CTOR, [obj, 0, 0, 0, 0, 0, 0, 0])
}

// --- cPS2MemCard_Destroy (0x2c2300). -----------------------------------------------------------

/// `void cPS2MemCard_Destroy(cPS2MemCard* card)` (0x2c2300): when the whole incoming pointer is
/// nonzero, call virtual slot 1 (`delta` at `vt+8`, `fn` at `vt+0xc`) with the adjusted `this`,
/// flags 3 and the whole object in `a2`.
pub fn c_ps2_mem_card_destroy(c: &mut Cpu, obj_full: u64) -> R<()> {
    if obj_full != 0 {
        let obj = obj_full as u32;
        let vt = rd32(c, obj);
        let slot = vt.wrapping_add(8);
        let delta = c.lh(slot) as u32;
        let target = rd32(c, slot.wrapping_add(4));
        let this = sx_add(obj, delta);
        call_full(c, target, [this, 3, obj_full, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- MemCard_AsciiCharToSjis (0x2c2338). -------------------------------------------------------

/// `short MemCard_AsciiCharToSjis(uchar ch)` (0x2c2338): map an ASCII byte to its byte-swapped
/// SJIS code through the static range and punctuation tables, 0 for unmapped bytes.
pub fn memcard_ascii_char_to_sjis(c: &mut Cpu, ch: u8) -> u32 {
    let (off, idx): (u32, u32) = if (0x20..=0x2f).contains(&ch) {
        (0x01, 0)
    } else if (0x30..=0x39).contains(&ch) {
        (0, 0)
    } else if (0x3a..=0x40).contains(&ch) {
        (0x0b, 0)
    } else if (0x41..=0x5a).contains(&ch) {
        (0, 1)
    } else if (0x5b..=0x60).contains(&ch) {
        (0x25, 0)
    } else if (0x61..=0x7a).contains(&ch) {
        (0, 2)
    } else if (0x7b..=0x7e).contains(&ch) {
        (0x3f, 0)
    } else {
        return 0;
    };
    let raw: u32 = if off != 0 {
        let index = (ch as u32).wrapping_sub(off.wrapping_add(0x1f));
        let at = ASCII_TO_SJIS_PUNCT_TABLE.wrapping_add(index << 1);
        c.lhu(at) as u32
    } else {
        let at = ASCII_TO_SJIS_RANGE_TABLE.wrapping_add(idx << 2);
        let base = c.lhu(at) as u32;
        let first = c.lhu(at.wrapping_add(2)) as u32;
        base.wrapping_add(ch as u32).wrapping_sub(first) & 0xffff
    };
    let swapped = ((raw & 0xff) << 8) | (raw >> 8);
    (swapped as u16 as i16 as i32) as u32
}

// --- MemCard_SjisCharToAscii (0x2c2430). -------------------------------------------------------

/// `uchar MemCard_SjisCharToAscii(ushort sjis)` (0x2c2430): map a two-byte SJIS code back to
/// ASCII through the punctuation table (`trail == 0x81`) or the eight-way range table at
/// `gp+0x7a0` (`trail == 0x82`), else 0.
pub fn memcard_sjis_char_to_ascii(c: &mut Cpu, code: u32) -> u32 {
    let lead = (code >> 8) & 0xff;
    let trail = code & 0xff;
    if trail == 0x81 {
        let at = SJIS_TO_ASCII_PUNCT_TABLE
            .wrapping_add(lead)
            .wrapping_sub(0x40);
        return c.lbu(at) as u32;
    }
    if trail != 0x82 {
        return 0;
    }
    let idx: u32 = if lead.wrapping_sub(0x4f) < 0x0a {
        0
    } else if lead.wrapping_sub(0x60) < 0x1a {
        2
    } else if (lead.wrapping_add(0x7f) & 0xff) < 0x1a {
        4
    } else {
        0
    };
    let gp = c.g[GP][0] as u32;
    let at0 = gp.wrapping_add(GP_SJIS_TO_ASCII_RANGE).wrapping_add(idx);
    let at1 = gp
        .wrapping_add(GP_SJIS_TO_ASCII_RANGE + 1)
        .wrapping_add(idx);
    let b0 = c.lbu(at0) as u32;
    let b1 = c.lbu(at1) as u32;
    b1.wrapping_add(lead).wrapping_sub(b0) & 0xff
}

// --- UStr_Len_2 (0x2c24d0). ---------------------------------------------------------------------

/// `int UStr_Len_2(const u16* s)` (0x2c24d0): length in 16-bit units.
pub fn ustr_len_2(c: &mut Cpu, s: u32) -> u32 {
    let mut p = s;
    let mut n = 0u32;
    let first = c.lhu(p);
    p = p.wrapping_add(2);
    if first != 0 {
        loop {
            let ch = c.lhu(p);
            n = n.wrapping_add(1);
            let more = ch != 0;
            p = p.wrapping_add(2);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_LEN_EVENT);
            }
        }
    }
    n
}

// --- UStr_FromAscii_2 (0x2c2540). ---------------------------------------------------------------

/// `u16* UStr_FromAscii_2(u16* dst, const char* src)` (0x2c2540): copy a NUL-terminated byte
/// string into `dst` as 16-bit units (each byte sign-extended) and terminate; returns the whole
/// incoming `dst`.
pub fn ustr_from_ascii_2(c: &mut Cpu, dst_full: u64, src: u32) -> u64 {
    let mut src = src;
    let mut dst = dst_full as u32;
    let first = c.lb(src);
    let mut byte = c.lbu(src) as u32;
    if first != 0 {
        loop {
            let ch = (byte as u8 as i8 as i32) as u32;
            src = src.wrapping_add(1);
            c.sh(dst, ch as u64);
            dst = dst.wrapping_add(2);
            let more = c.lb(src) != 0;
            byte = c.lbu(src) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_FROM_ASCII_EVENT);
            }
        }
    }
    c.sh(dst, 0);
    dst_full
}

// --- UStr_CopyN (0x2c25b8). ---------------------------------------------------------------------

/// `u16* UStr_CopyN(u16* dst, const u16* src, int n)` (0x2c25b8): copy at most `n` 16-bit units
/// and terminate; returns the whole incoming `dst`.
pub fn ustr_copy_n(c: &mut Cpu, dst_full: u64, src: u32, n_full: u64) -> u64 {
    let mut src = src;
    let mut dst = dst_full as u32;
    let first = c.lhu(src) as u32;
    if first != 0 && (n_full as i64) > 0 {
        c.sh(dst, first as u64);
        let mut n = n_full;
        loop {
            src = src.wrapping_add(2);
            let ch = c.lhu(src) as u32;
            dst = dst.wrapping_add(2);
            let at_end = ch == 0;
            n = sx((n as u32).wrapping_sub(1)) as u64;
            if at_end {
                break;
            }
            if (n as i64) > 0 {
                c.sh(dst, ch as u64);
            } else {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_COPY_N_EVENT);
            }
        }
    }
    c.sh(dst, 0);
    dst_full
}

// --- UStr_Cat (0x2c2688). -----------------------------------------------------------------------

/// `void UStr_Cat(u16* dst, const u16* src)` (0x2c2688): find the terminator of `dst` and call
/// `UStr_Copy(dst_end, src)` (0x2c2508) with the whole incoming `src` lane.
pub fn ustr_cat(c: &mut Cpu, dst_full: u64, src_full: u64) -> R<()> {
    let mut p = dst_full;
    if c.lhu(p as u32) != 0 {
        p = sx((p as u32).wrapping_add(2)) as u64;
        loop {
            if c.lhu(p as u32) == 0 {
                break;
            }
            p = sx((p as u32).wrapping_add(2)) as u64;
            if event_due(c) {
                deliver_event_here(c, USTR_CAT_EVENT);
            }
        }
    }
    let _ = call_full(c, USTR_COPY_2508, [p, src_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Str_ToLowerInPlace (0x2c2868). -------------------------------------------------------------

/// `void Str_ToLowerInPlace(char* s)` (0x2c2868): lower-case the ASCII `A`-`Z` bytes of a
/// NUL-terminated string in place.
pub fn str_to_lower_in_place(c: &mut Cpu, s: u32) -> R<()> {
    let mut p = s;
    let mut signed = c.lb(p);
    loop {
        let more = signed != 0;
        let byte = c.lbu(p) as u32;
        if !more {
            break;
        }
        if event_due(c) && back_edge_unwinds(c, STR_TO_LOWER_EVENT) {
            return Err(Unwound);
        }
        if (0x41..=0x5a).contains(&byte) {
            c.sb(p, (byte + 0x20) as u64);
        }
        p = p.wrapping_add(1);
        signed = c.lb(p);
    }
    Ok(())
}

// --- cPS2MemCard_ctor (0x2c3fa8). ---------------------------------------------------------------

/// `cPS2MemCard* cPS2MemCard_ctor(cPS2MemCard* self)` (0x2c3fa8): install the class vtable at
/// `self+0`, initialise the card through `cPS2MemCard_Init` and return the whole incoming `self`.
pub fn c_ps2_mem_card_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    wr32(c, self_full as u32, MC_VTABLE_CTOR);
    call_full(c, MEM_CARD_INIT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(self_full)
}

// --- cPS2MemCard_dtor (0x2c3fe0). ---------------------------------------------------------------

/// `void cPS2MemCard_dtor(cPS2MemCard* self, int flags)` (0x2c3fe0): install the class vtable,
/// close the card, free the buffer at `self+0x30` when nonzero, install the base vtable and free
/// the whole incoming object when the whole 64-bit `flags` has bit 0 set.
pub fn c_ps2_mem_card_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    wr32(c, this, MC_VTABLE_CTOR);
    call_full(c, MEM_CARD_CLOSE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let buffer = c.lw(this.wrapping_add(MC_BUFFER));
    if buffer != 0 {
        call_full(c, MEM_FREE_2523A8, [buffer, 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, this, MC_VTABLE_BASE);
    if flags_full & 1 != 0 {
        call_full(c, BUILTIN_DELETE_317E50, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cPS2MemCard_RequestListDir (0x2c41d8). -----------------------------------------------------

/// `void cPS2MemCard_RequestListDir(cPS2MemCard* self, const char* name)` (0x2c41d8): copy the
/// directory name into `self+0x139` and switch the card to state 5.
pub fn c_ps2_mem_card_request_list_dir(c: &mut Cpu, self_full: u64, name_full: u64) -> R<()> {
    let dst = sx_add(self_full as u32, MC_DIR_NAME);
    call_full(c, STRCPY, [dst, name_full, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MEM_CARD_SET_STATE, [self_full, 5, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_RequestListDirW (0x2c4198). ---------------------------------------------------

/// `void cPS2MemCard_RequestListDirW(cPS2MemCard* self, const u16* name)` (0x2c4198): narrow the
/// wide name to ASCII and pass it to virtual slot 6 of `*self` (`{ i16 delta; i16; u32 fn }` at
/// `vt + 0x30`), `this = self + delta`.
pub fn c_ps2_mem_card_request_list_dir_w(c: &mut Cpu, self_full: u64, name_full: u64) -> R<()> {
    let text = crate::quadtree_9::ustr_to_ascii_bytes(c, name_full);
    let this = self_full as u32;
    let vt = c.lw(this) as u32;
    let delta = c.lh(vt.wrapping_add(0x30)) as u32;
    let func = c.lw(vt.wrapping_add(0x34)) as u32;
    let adjusted = sx_add(this, delta);
    scratch::lend(c, text_bytes(&text), |c, buf| -> R<()> {
        put_text(c, buf, &text);
        call_full(c, func, [adjusted, sx(buf), 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- cPS2MemCard_v38 (0x2c46c0). ---------------------------------------------------------------

/// `void cPS2MemCard_v38(cPS2MemCard* self, int slot, a2, a3)` (0x2c46c0): the slot's save name
/// goes to virtual slot 36 of `*self` (`vt + 0x120`) with the incoming `a2`/`a3` lanes forwarded.
pub fn c_ps2_mem_card_v38(
    c: &mut Cpu,
    self_full: u64,
    slot_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let name = crate::quadtree_8::save_name_bytes(c, self_full, slot_full);
    let this = self_full as u32;
    let vt = c.lw(this) as u32;
    let delta = c.lh(vt.wrapping_add(0x120)) as u32;
    let func = c.lw(vt.wrapping_add(0x124)) as u32;
    let adjusted = sx_add(this, delta);
    scratch::lend(c, text_bytes(&name), |c, buf| -> R<()> {
        put_text(c, buf, &name);
        call_full(c, func, [adjusted, sx(buf), a2_full, a3_full, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- cPS2MemCard_v29 (0x2c4800). ---------------------------------------------------------------

/// `void cPS2MemCard_v29(cPS2MemCard* self, int slot, a2, a3)` (0x2c4800): the slot's save name
/// goes to `cPS2MemCard_RequestReadSave` (0x2c4788) with the incoming `a2`/`a3` lanes forwarded.
pub fn c_ps2_mem_card_v29(
    c: &mut Cpu,
    self_full: u64,
    slot_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let name = crate::quadtree_8::save_name_bytes(c, self_full, slot_full);
    scratch::lend(c, text_bytes(&name), |c, buf| -> R<()> {
        put_text(c, buf, &name);
        call_full(
            c,
            MEM_CARD_REQUEST_READ_SAVE,
            [self_full, sx(buf), a2_full, a3_full, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- cPS2MemCard_DoListDir (0x2c4210). ----------------------------------------------------------

/// `void cPS2MemCard_DoListDir(cPS2MemCard* self)` (0x2c4210): clear the `0x1000`-byte directory
/// buffer at `self+0x4c0`, ask the IOP for the current directory's entries, store the whole `v0`
/// sign decision into `gp+0x850`, and enter state 1 on failure or 6 on success.
pub fn c_ps2_mem_card_do_list_dir(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let buf = sx_add(this, MC_DIR_BUFFER);
    call_full(c, EA_MEMSET, [buf, 0, 0x1000, 0, 0, 0, 0, 0])?;
    let fd = c.lw(this.wrapping_add(MC_HANDLE));
    let name = sx_add(this, MC_DIR_NAME);
    let result = call_full(c, SCE_MC_GET_DIR, [fd, 0, name, 0, 6, buf, 0, 0])?;
    let ok = (result as i64) >= 0;
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_MC_STATUS), result as u32);
    if ok {
        call_full(c, MEM_CARD_SET_STATE, [self_full, 6, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(c, MEM_CARD_SET_STATE, [self_full, 1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cPS2MemCard_DoGetSaveDirEntry (0x2c42b0). --------------------------------------------------

/// `void cPS2MemCard_DoGetSaveDirEntry(cPS2MemCard* self)` (0x2c42b0): clear `self+0x3c`, copy
/// the name of slot `self+0x1c` (`stride 0x78`, names at `self+0x1b0`), format the path at
/// `self+0xf9` with that name twice, ask `sceMcGetDir` for one entry into `self+0x480`, store
/// the whole `v0` sign decision at `gp+0x850` and enter state 1 on failure or 0x23 on success.
pub fn cps2_mem_card_do_get_save_dir_entry(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    wr32(c, this.wrapping_add(MC_FIELD_3C), 0);
    let index = rd32(c, this.wrapping_add(MC_SAVE_INDEX));
    let name = sx_add(this, MC_NAME_ASCII);
    let path = sx_add(this, MC_PATH_ASCII);
    let slot_offset = index.wrapping_mul(MC_SLOT_STRIDE);
    let slot_name = sx(this.wrapping_add(slot_offset).wrapping_add(MC_SLOT_NAME)) as u64;
    call_full(c, STRCPY, [name, slot_name, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        SPRINTF,
        [path, FMT_NAME_TWICE as u64, name, name, 0, 0, 0, 0],
    )?;
    let fd = c.lw(this.wrapping_add(MC_HANDLE));
    let entry = sx_add(this, MC_DIR_ENTRY);
    let result = call_full(c, SCE_MC_GET_DIR, [fd, 0, path, 0, 1, entry, 0, 0])?;
    let ok = (result as i64) >= 0;
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_MC_STATUS), result as u32);
    if ok {
        call_full(c, MEM_CARD_SET_STATE, [self_full, 0x23, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(c, MEM_CARD_SET_STATE, [self_full, 1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cPS2MemCard_DoFormat (0x2c4388). -----------------------------------------------------------

/// `void cPS2MemCard_DoFormat(cPS2MemCard* self)` (0x2c4388): format the card through
/// `sceMcFormat`, store the whole `v0` sign decision at `gp+0x850` and enter state 1 on failure
/// or 0x12 on success.
pub fn c_ps2_mem_card_do_format(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let fd = c.lw(this.wrapping_add(MC_HANDLE));
    let result = call_full(c, SCE_MC_FORMAT, [fd, 0, 0, 0, 0, 0, 0, 0])?;
    let ok = (result as i64) >= 0;
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_MC_STATUS), result as u32);
    if ok {
        call_full(c, MEM_CARD_SET_STATE, [self_full, 0x12, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(c, MEM_CARD_SET_STATE, [self_full, 1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cPS2MemCard_RequestGetInfo (0x2c4480). -----------------------------------------------------

/// `void cPS2MemCard_RequestGetInfo(cPS2MemCard* self, int op)` (0x2c4480): store `op` at
/// `self+0xc`, call virtual slot 11 (`delta` at `vt+0x58`, `fn` at `vt+0x5c`) with the whole
/// incoming `op` in `a1`; when its whole `v0` is zero, store `op` at `self+0x10` and enter state
/// 3.
pub fn ps2_memcard_request_get_info(c: &mut Cpu, self_full: u64, op_full: u64) -> R<()> {
    let this = self_full as u32;
    wr32(c, this.wrapping_add(MC_HANDLE), op_full as u32);
    let vt = rd32(c, this);
    let slot = vt.wrapping_add(0x58);
    let delta = c.lh(slot) as u32;
    let target = rd32(c, slot.wrapping_add(4));
    let this_adj = sx_add(this, delta);
    let answer = call_full(c, target, [this_adj, op_full, 0, 0, 0, 0, 0, 0])?;
    if answer == 0 {
        wr32(c, this.wrapping_add(MC_PENDING), op_full as u32);
        call_full(c, MEM_CARD_SET_STATE, [self_full, 3, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cPS2MemCard_ClearPortChanged (0x2c44e0). ---------------------------------------------------

/// `void cPS2MemCard_ClearPortChanged(cPS2MemCard* self)` (0x2c44e0): clear the current level's
/// `+0x18c` word and, when its `+0x184` word is -1 (sign-extended `lw` equals all ones), clear
/// that too. The level word at `self+0xc` is re-read for the second access.
pub fn c_ps2_mem_card_clear_port_changed(c: &mut Cpu, this: u32) {
    let level = rd32(c, this.wrapping_add(MC_HANDLE));
    let off = (level as i32).wrapping_mul(0x14) as u32;
    wr32(c, this.wrapping_add(off).wrapping_add(0x18c), 0);
    let level2 = rd32(c, this.wrapping_add(MC_HANDLE));
    let off2 = (level2 as i32).wrapping_mul(0x14) as u32;
    let word = this.wrapping_add(0x184).wrapping_add(off2);
    if c.lw(word) == u64::MAX {
        wr32(c, word, 0);
    }
}

// --- cPS2MemCard_v34 (0x2c4520). ----------------------------------------------------------------

/// `void cPS2MemCard_v34(self, const char* name)` (0x2c4520): copy the name to `self+0xb9`,
/// format `self+0xf9` with `D_004A3950` and the name, and enter state 0x14.
pub fn c_ps2_mem_card_v34(c: &mut Cpu, self_full: u64, name_full: u64) -> R<()> {
    let this = self_full as u32;
    let buf = sx_add(this, MC_NAME_ASCII);
    let path = sx_add(this, MC_PATH_ASCII);
    call_full(c, STRCPY, [buf, name_full, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SPRINTF, [path, FMT_NAME_ONCE as u64, buf, 0, 0, 0, 0, 0])?;
    call_full(c, MEM_CARD_SET_STATE, [self_full, 0x14, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v35 (0x2c4578). ----------------------------------------------------------------

/// `void cPS2MemCard_v35(self, const u16* name)` (0x2c4578): convert the wide name to ASCII at
/// `self+0xb9`, format `self+0xf9` with `D_004A3950` and the name, and enter state 0x14.
pub fn c_ps2_mem_card_v35(c: &mut Cpu, self_full: u64, name_full: u64) -> R<()> {
    let this = self_full as u32;
    let buf = sx_add(this, MC_NAME_ASCII);
    let path = sx_add(this, MC_PATH_ASCII);
    call_full(c, USTR_TO_ASCII, [buf, name_full, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SPRINTF, [path, FMT_NAME_ONCE as u64, buf, 0, 0, 0, 0, 0])?;
    call_full(c, MEM_CARD_SET_STATE, [self_full, 0x14, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v37 (0x2c45d0). ----------------------------------------------------------------

/// `void cPS2MemCard_v37(self, const u16* wname, int a2, int a3)` (0x2c45d0): convert the wide
/// name to ASCII at `self+0xb9`, format `self+0xf9` with `D_004A3948` and the name twice, store
/// `a2` at `self+0x2c` and `a3` at `self+0x20`, and enter state 0x15.
pub fn cps2_mem_card_v37(
    c: &mut Cpu,
    self_full: u64,
    name_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let buf = sx_add(this, MC_NAME_ASCII);
    let path = sx_add(this, MC_PATH_ASCII);
    call_full(c, USTR_TO_ASCII, [buf, name_full, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        SPRINTF,
        [path, FMT_NAME_TWICE as u64, buf, buf, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(MC_FIELD_2C), a2_full as u32);
    wr32(c, this.wrapping_add(MC_FIELD_20), a3_full as u32);
    call_full(c, MEM_CARD_SET_STATE, [self_full, 0x15, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v36 (0x2c4648). ----------------------------------------------------------------

/// `void cPS2MemCard_v36(self, const char* name, int a2, int a3)` (0x2c4648): copy the name to
/// `self+0xb9`, format `self+0xf9` with `D_004A3948` and the name twice, store `a2` at
/// `self+0x2c` and `a3` at `self+0x20`, and enter state 0x15.
pub fn cps2_mem_card_v36(
    c: &mut Cpu,
    self_full: u64,
    name_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let buf = sx_add(this, MC_NAME_ASCII);
    let path = sx_add(this, MC_PATH_ASCII);
    call_full(c, STRCPY, [buf, name_full, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        SPRINTF,
        [path, FMT_NAME_TWICE as u64, buf, buf, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(MC_FIELD_2C), a2_full as u32);
    wr32(c, this.wrapping_add(MC_FIELD_20), a3_full as u32);
    call_full(c, MEM_CARD_SET_STATE, [self_full, 0x15, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_IsState34 (0x2c4748). ----------------------------------------------------------

/// `bool cPS2MemCard_IsState34(cPS2MemCard* self)` (0x2c4748): state word `+4` equals 0x34.
pub fn c_ps2_mem_card_is_state34(c: &mut Cpu, this: u32) -> u32 {
    (c.lw(this.wrapping_add(MC_STATE)) == 0x34) as u32
}

// --- cPS2MemCard_RequestReadSave (0x2c4788). ----------------------------------------------------

/// `void cPS2MemCard_RequestReadSave(self, const char* name, int a2, int a3)` (0x2c4788): copy
/// the name to `self+0xb9`, format `self+0xf9` with `D_004A3948` and the name twice, store `a2`
/// at `self+0x2c` and `a3` at `self+0x20`, and enter state 0x1b.
pub fn cps2_mem_card_request_read_save(
    c: &mut Cpu,
    self_full: u64,
    name_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let buf = sx_add(this, MC_NAME_ASCII);
    let path = sx_add(this, MC_PATH_ASCII);
    call_full(c, STRCPY, [buf, name_full, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        SPRINTF,
        [path, FMT_NAME_TWICE as u64, buf, buf, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(MC_FIELD_2C), a2_full as u32);
    wr32(c, this.wrapping_add(MC_FIELD_20), a3_full as u32);
    call_full(c, MEM_CARD_SET_STATE, [self_full, 0x1b, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_IsState35 (0x2c4880). ----------------------------------------------------------

/// `bool cPS2MemCard_IsState35(cPS2MemCard* self)` (0x2c4880): state word `+4` equals 0x35.
pub fn c_ps2_mem_card_is_state35(c: &mut Cpu, this: u32) -> u32 {
    (c.lw(this.wrapping_add(MC_STATE)) == 0x35) as u32
}

// --- cPS2MemCard_DoGetInfo (0x2c50e0). ----------------------------------------------------------

/// `int cPS2MemCard_DoGetInfo(cPS2MemCard* self)` (0x2c50e0): clear the gp+0x848/0x84c/0x854
/// info words and `self+0x20`, ask the memory-card manager for the info of handle `self+0xc`,
/// record whether its whole `v0` equals zero at `self+0x40`, set `self+0x4c = 5` and return 0/1
/// whole.
pub fn ps2_memcard_do_get_info(c: &mut Cpu, self_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let this = self_full as u32;
    wr32(c, gp.wrapping_add(GP_MC_INFO_RESULT), 0);
    wr32(c, this.wrapping_add(MC_FIELD_20), 0);
    let a2 = sx(gp.wrapping_add(GP_MC_INFO_RESULT)) as u64;
    let fd = c.lw(this.wrapping_add(MC_HANDLE));
    let a3 = sx(gp.wrapping_add(GP_MC_INFO_1)) as u64;
    let t0 = sx(gp.wrapping_add(GP_MC_INFO_2)) as u64;
    wr32(c, gp.wrapping_add(GP_MC_INFO_2), 0);
    wr32(c, gp.wrapping_add(GP_MC_INFO_1), 0);
    let result = call_full(c, MC_MANAGER_GET_INFO, [fd, 0, a2, a3, t0, 0, 0, 0])?;
    let r = (result == 0) as u64;
    wr32(c, this.wrapping_add(MC_FLAG_40), r as u32);
    wr32(c, this.wrapping_add(MC_FIELD_4C), 5);
    Ok(r)
}

// --- cPS2MemCard_IsBusy (0x2c5140). -------------------------------------------------------------

/// `bool cPS2MemCard_IsBusy(cPS2MemCard* self)` (0x2c5140): busy while the state word `+4` or
/// the flag word `+0x40` is non-zero.
pub fn c_ps2_mem_card_is_busy(c: &mut Cpu, this: u32) -> u32 {
    if c.lw(this.wrapping_add(MC_STATE)) != 0 {
        1
    } else if c.lw(this.wrapping_add(MC_FLAG_40)) == 0 {
        0
    } else {
        1
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_quad_tree_flatten_node(c: &mut Cpu) {
    adapt(c, e_quad_tree_flatten_node)
}

fn e_quad_tree_flatten_node(c: &mut Cpu, a: &Args) -> Done {
    quad_tree_flatten_node(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4));
    Ok(Out::VOID)
}

fn a_mem_card_ascii_to_sjis_string(c: &mut Cpu) {
    adapt(c, e_mem_card_ascii_to_sjis_string)
}

fn e_mem_card_ascii_to_sjis_string(c: &mut Cpu, a: &Args) -> Done {
    mem_card_ascii_to_sjis_string(c, a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_memcard_sjis_to_ascii_string(c: &mut Cpu) {
    if c.pc != SJIS_TO_ASCII_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, SJIS_TO_ASCII_ENTRY, SJIS_TO_ASCII_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = memcard_sjis_to_ascii_string(c, arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_create(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_create)
}

fn e_c_ps2_mem_card_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(c_ps2_mem_card_create(c)?))
}

fn a_c_ps2_mem_card_destroy(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_destroy)
}

fn e_c_ps2_mem_card_destroy(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_destroy(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_memcard_ascii_char_to_sjis(c: &mut Cpu) {
    adapt(c, e_memcard_ascii_char_to_sjis)
}

fn e_memcard_ascii_char_to_sjis(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(memcard_ascii_char_to_sjis(c, a.w(0) as u8)))
}

fn a_memcard_sjis_char_to_ascii(c: &mut Cpu) {
    adapt(c, e_memcard_sjis_char_to_ascii)
}

fn e_memcard_sjis_char_to_ascii(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(memcard_sjis_char_to_ascii(c, a.w(0))))
}

fn a_ustr_len_2(c: &mut Cpu) {
    adapt(c, e_ustr_len_2)
}

fn e_ustr_len_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ustr_len_2(c, a.w(0))))
}

fn a_ustr_from_ascii_2(c: &mut Cpu) {
    adapt(c, e_ustr_from_ascii_2)
}

fn e_ustr_from_ascii_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ustr_from_ascii_2(c, a.d(0), a.w(1))))
}

fn a_ustr_copy_n(c: &mut Cpu) {
    adapt(c, e_ustr_copy_n)
}

fn e_ustr_copy_n(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ustr_copy_n(c, a.d(0), a.w(1), a.d(2))))
}

fn a_ustr_cat(c: &mut Cpu) {
    adapt(c, e_ustr_cat)
}

fn e_ustr_cat(c: &mut Cpu, a: &Args) -> Done {
    ustr_cat(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_str_to_lower_in_place(c: &mut Cpu) {
    if c.pc != STR_TO_LOWER_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, STR_TO_LOWER_ENTRY, STR_TO_LOWER_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = str_to_lower_in_place(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_ctor(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_ctor)
}

fn e_c_ps2_mem_card_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_ps2_mem_card_ctor(c, a.d(0))?))
}

fn a_c_ps2_mem_card_dtor(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_dtor)
}

fn e_c_ps2_mem_card_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_request_list_dir_w(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_request_list_dir_w)
}

fn e_c_ps2_mem_card_request_list_dir_w(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_request_list_dir_w(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_v38(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_v38)
}

fn e_c_ps2_mem_card_v38(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_v38(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_v29(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_v29)
}

fn e_c_ps2_mem_card_v29(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_v29(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_request_list_dir(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_request_list_dir)
}

fn e_c_ps2_mem_card_request_list_dir(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_request_list_dir(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_do_list_dir(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_do_list_dir)
}

fn e_c_ps2_mem_card_do_list_dir(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_do_list_dir(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_cps2_mem_card_do_get_save_dir_entry(c: &mut Cpu) {
    adapt(c, e_cps2_mem_card_do_get_save_dir_entry)
}

fn e_cps2_mem_card_do_get_save_dir_entry(c: &mut Cpu, a: &Args) -> Done {
    cps2_mem_card_do_get_save_dir_entry(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_do_format(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_do_format)
}

fn e_c_ps2_mem_card_do_format(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_do_format(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_ps2_memcard_request_get_info(c: &mut Cpu) {
    adapt(c, e_ps2_memcard_request_get_info)
}

fn e_ps2_memcard_request_get_info(c: &mut Cpu, a: &Args) -> Done {
    ps2_memcard_request_get_info(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_clear_port_changed(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_clear_port_changed)
}

fn e_c_ps2_mem_card_clear_port_changed(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_clear_port_changed(c, a.w(0));
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_v34(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_v34)
}

fn e_c_ps2_mem_card_v34(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_v34(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_v35(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_v35)
}

fn e_c_ps2_mem_card_v35(c: &mut Cpu, a: &Args) -> Done {
    c_ps2_mem_card_v35(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_cps2_mem_card_v37(c: &mut Cpu) {
    adapt(c, e_cps2_mem_card_v37)
}

fn e_cps2_mem_card_v37(c: &mut Cpu, a: &Args) -> Done {
    cps2_mem_card_v37(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_cps2_mem_card_v36(c: &mut Cpu) {
    adapt(c, e_cps2_mem_card_v36)
}

fn e_cps2_mem_card_v36(c: &mut Cpu, a: &Args) -> Done {
    cps2_mem_card_v36(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_is_state34(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_is_state34)
}

fn e_c_ps2_mem_card_is_state34(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_ps2_mem_card_is_state34(c, a.w(0))))
}

fn a_cps2_mem_card_request_read_save(c: &mut Cpu) {
    adapt(c, e_cps2_mem_card_request_read_save)
}

fn e_cps2_mem_card_request_read_save(c: &mut Cpu, a: &Args) -> Done {
    cps2_mem_card_request_read_save(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_c_ps2_mem_card_is_state35(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_is_state35)
}

fn e_c_ps2_mem_card_is_state35(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_ps2_mem_card_is_state35(c, a.w(0))))
}

fn a_ps2_memcard_do_get_info(c: &mut Cpu) {
    adapt(c, e_ps2_memcard_do_get_info)
}

fn e_ps2_memcard_do_get_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_memcard_do_get_info(c, a.d(0))?))
}

fn a_c_ps2_mem_card_is_busy(c: &mut Cpu) {
    adapt(c, e_c_ps2_mem_card_is_busy)
}

fn e_c_ps2_mem_card_is_busy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_ps2_mem_card_is_busy(c, a.w(0))))
}

/// The replacements of this unit: (address, adapter, name).
/// MemCard_AsciiCharToSjis called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memcard_ascii_char_to_sjis(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c2338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_memcard_ascii_char_to_sjis)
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
        let v = memcard_ascii_char_to_sjis(c, x0 as u8);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MemCard_SjisCharToAscii called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memcard_sjis_char_to_ascii(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c2430;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_memcard_sjis_char_to_ascii)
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
        let v = memcard_sjis_char_to_ascii(c, x0);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cPS2MemCard_Destroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_ps2_mem_card_destroy(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c2300;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_ps2_mem_card_destroy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = c_ps2_mem_card_destroy(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UStr_Len_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ustr_len_2(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c24d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ustr_len_2)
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
        let v = ustr_len_2(c, x0);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UStr_FromAscii_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ustr_from_ascii_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c2540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ustr_from_ascii_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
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
        let v = ustr_from_ascii_2(c, ssx3_ee_rt::cpu::sx(x0), x1);
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cPS2MemCard_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_ps2_mem_card_create(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c22c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_ps2_mem_card_create)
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
        let ra = c.g[RA][0];
        let r = c_ps2_mem_card_create(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_2088,
        a_quad_tree_flatten_node,
        "QuadTree_FlattenNode",
    ),
    (
        0x002c_2210,
        a_mem_card_ascii_to_sjis_string,
        "MemCard_AsciiToSjisString",
    ),
    (
        0x002c_2268,
        a_memcard_sjis_to_ascii_string,
        "MemCard_SjisToAsciiString",
    ),
    (0x002c_22c8, a_c_ps2_mem_card_create, "cPS2MemCard_Create"),
    (0x002c_2300, a_c_ps2_mem_card_destroy, "cPS2MemCard_Destroy"),
    (
        0x002c_2338,
        a_memcard_ascii_char_to_sjis,
        "MemCard_AsciiCharToSjis",
    ),
    (
        0x002c_2430,
        a_memcard_sjis_char_to_ascii,
        "MemCard_SjisCharToAscii",
    ),
    (0x002c_24d0, a_ustr_len_2, "UStr_Len_2"),
    (0x002c_2540, a_ustr_from_ascii_2, "UStr_FromAscii_2"),
    (0x002c_25b8, a_ustr_copy_n, "UStr_CopyN"),
    (0x002c_2688, a_ustr_cat, "UStr_Cat"),
    (0x002c_2868, a_str_to_lower_in_place, "Str_ToLowerInPlace"),
    (0x002c_3fa8, a_c_ps2_mem_card_ctor, "cPS2MemCard_ctor"),
    (0x002c_3fe0, a_c_ps2_mem_card_dtor, "cPS2MemCard_dtor"),
    (
        0x002c_4198,
        a_c_ps2_mem_card_request_list_dir_w,
        "cPS2MemCard_RequestListDirW",
    ),
    (0x002c_46c0, a_c_ps2_mem_card_v38, "cPS2MemCard_v38"),
    (0x002c_4800, a_c_ps2_mem_card_v29, "cPS2MemCard_v29"),
    (
        0x002c_41d8,
        a_c_ps2_mem_card_request_list_dir,
        "cPS2MemCard_RequestListDir",
    ),
    (
        0x002c_4210,
        a_c_ps2_mem_card_do_list_dir,
        "cPS2MemCard_DoListDir",
    ),
    (
        0x002c_42b0,
        a_cps2_mem_card_do_get_save_dir_entry,
        "cPS2MemCard_DoGetSaveDirEntry",
    ),
    (
        0x002c_4388,
        a_c_ps2_mem_card_do_format,
        "cPS2MemCard_DoFormat",
    ),
    (
        0x002c_4480,
        a_ps2_memcard_request_get_info,
        "cPS2MemCard_RequestGetInfo",
    ),
    (
        0x002c_44e0,
        a_c_ps2_mem_card_clear_port_changed,
        "cPS2MemCard_ClearPortChanged",
    ),
    (0x002c_4520, a_c_ps2_mem_card_v34, "cPS2MemCard_v34"),
    (0x002c_4578, a_c_ps2_mem_card_v35, "cPS2MemCard_v35"),
    (0x002c_45d0, a_cps2_mem_card_v37, "cPS2MemCard_v37"),
    (0x002c_4648, a_cps2_mem_card_v36, "cPS2MemCard_v36"),
    (
        0x002c_4748,
        a_c_ps2_mem_card_is_state34,
        "cPS2MemCard_IsState34",
    ),
    (
        0x002c_4788,
        a_cps2_mem_card_request_read_save,
        "cPS2MemCard_RequestReadSave",
    ),
    (
        0x002c_4880,
        a_c_ps2_mem_card_is_state35,
        "cPS2MemCard_IsState35",
    ),
    (
        0x002c_50e0,
        a_ps2_memcard_do_get_info,
        "cPS2MemCard_DoGetInfo",
    ),
    (0x002c_5140, a_c_ps2_mem_card_is_busy, "cPS2MemCard_IsBusy"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx as sx_test;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree`).
    const GATE: u32 = DATA + 0x3b30;
    const MAGIC: u32 = 0x5e26_0001;

    /// Private fixture range: DATA+0x174_0000 .. DATA+0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x800;
    const SELF: u32 = F + 0x1000;
    const BUF: u32 = F + 0x4000;
    const TREE: u32 = F + 0x10000;
    const VTABLE: u32 = F + 0x20000;

    const MAIL_ALLOC: u32 = CFG;
    const MAIL_CTOR: u32 = CFG + 0x08;
    const MAIL_INIT: u32 = CFG + 0x10;
    const MAIL_GETDIR: u32 = CFG + 0x18;
    const MAIL_FORMAT: u32 = CFG + 0x20;
    const MAIL_GETINFO: u32 = CFG + 0x28;
    const COUNT_WORD: u32 = CFG + 0x30;
    /// Set by the text tests: the old side's `UStr_ToAscii` and `strcpy` run real, unrecorded.
    const REAL_TEXT: u32 = CFG + 0x38;
    const J_TEXT: u32 = JOURNAL + 0x100;

    const J_T0: u32 = JOURNAL;
    const J_T1: u32 = JOURNAL + 0x08;
    const J_INFO_T0: u32 = JOURNAL + 0x10;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn put_ascii(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    fn put_units(c: &mut Cpu, at: u32, units: &[u16]) {
        for (i, &u) in units.iter().enumerate() {
            c.bus.write16(at + 2 * i as u32, u);
        }
        c.bus.write16(at + 2 * units.len() as u32, 0);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0031_7d70);
        c.g[V0][0] = c.bus.read64(MAIL_ALLOC);
    }

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002c_3fa8);
        c.g[V0][0] = c.bus.read64(MAIL_CTOR);
    }

    fn fake_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002c_4050);
        c.g[V0][0] = c.bus.read64(MAIL_INIT);
    }

    fn fake_close(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002c_6360);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0025_23a8);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0031_7e50);
    }

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(REAL_TEXT) != 0 {
            // The typed side builds the text itself: the real copy runs unrecorded.
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        fakes::fake_call(c, 0x0041_66f4);
    }

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0041_7828);
    }

    fn fake_set_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002c_48c0);
    }

    fn fake_mem_set(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x003e_6448);
    }

    fn fake_get_dir(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0040_a688);
        c.bus.write64(J_T0, c.g[T0][0]);
        c.bus.write64(J_T1, c.g[T1][0]);
        c.g[V0][0] = c.bus.read64(MAIL_GETDIR);
    }

    fn fake_format(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0040_a998);
        c.g[V0][0] = c.bus.read64(MAIL_FORMAT);
    }

    fn fake_get_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0040_a498);
        c.bus.write64(J_INFO_T0, c.g[T0][0]);
        c.g[V0][0] = c.bus.read64(MAIL_GETINFO);
    }

    fn fake_ustr_to_ascii(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(REAL_TEXT) != 0 {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        fakes::fake_call(c, 0x002c_2580);
    }

    /// The callee that takes the lent text (virtual slot targets and `RequestReadSave`): records
    /// the call and journals the C string at `a1`.
    fn journal_text(c: &mut Cpu) {
        let src = c.g[A1][0] as u32;
        let mut n = 0u32;
        while n < 0x200 {
            let b = c.bus.read8(src.wrapping_add(n));
            c.bus.write8(J_TEXT + n, b);
            if b == 0 {
                break;
            }
            n += 1;
        }
    }

    fn fake_text_sink(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002c_4720);
        journal_text(c);
    }

    fn fake_read_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002c_4788);
        journal_text(c);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7d70, fake_alloc);
        hook(0x002c_3fa8, fake_ctor);
        hook(0x002c_4050, fake_init);
        hook(0x002c_6360, fake_close);
        hook(0x0025_23a8, fake_mem_free);
        hook(0x0031_7e50, fake_delete);
        hook(0x0041_66f4, fake_strcpy);
        hook(0x0041_7828, fake_sprintf);
        hook(0x002c_48c0, fake_set_state);
        hook(0x003e_6448, fake_mem_set);
        hook(0x0040_a688, fake_get_dir);
        hook(0x0040_a998, fake_format);
        hook(0x0040_a498, fake_get_info);
        hook(0x002c_2580, fake_ustr_to_ascii);
        hook(0x002c_4720, fake_text_sink);
        hook(0x002c_4788, fake_read_save);
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx_test(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- QuadTree_FlattenNode. -----------------------------------------------------------------
    // Branches: leaf root, root with four leaf children, depth-2 tree with nested internal node
    // and a shared leaf, duplicate child indices, odd/even sibling child words; count starts
    // 0..3; out/map writes and *count updates at every preorder visit; node base at self+0x20.

    fn drop_self_flatten(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x002c_2088 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    pair_void!(new_flatten, a_quad_tree_flatten_node);

    #[test]
    fn quad_tree_flatten_node_boundary() {
        fakes::boundary_mapped(
            new_flatten,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2088, 0);
                let this = SELF + 0x1000;
                let base = TREE + 0x1000;
                let out = TREE;
                let map = TREE + 0x2000;
                fill(c, &mut r, this, 0x40 / 4);
                put32(c, this + 0x20, base);
                fill(c, &mut r, out, 0x200 / 4);
                fill(c, &mut r, map, 0x400 / 4);
                fill(c, &mut r, base, 0x80 / 4);
                // All nodes are leaves by default: clear bit 0 of the first word.
                for i in 0..12u32 {
                    let node = base + i * 8;
                    let w0 = put32_word(c, node);
                    put32(c, node, w0 & !1);
                }
                let mut kids = [[0u32; 4]; 12];
                let mut internal = [false; 12];
                match seed % 6 {
                    0 => {}
                    1 => {
                        internal[0] = true;
                        kids[0] = [1, 2, 3, 4];
                    }
                    2 => {
                        internal[0] = true;
                        kids[0] = [1, 2, 3, 4];
                        internal[1] = true;
                        kids[1] = [5, 6, 7, 8];
                        internal[2] = true;
                        kids[2] = [9, 10, 11, 8];
                    }
                    3 => {
                        internal[0] = true;
                        kids[0] = [1, 1, 2, 3];
                    }
                    4 => {
                        internal[0] = true;
                        kids[0] = [4, 2, 1, 5];
                        internal[4] = true;
                        kids[4] = [6, 7, 8, 9];
                    }
                    _ => {
                        internal[0] = true;
                        kids[0] = [1, 1, 1, 1];
                    }
                }
                for i in 0..12u32 {
                    let node = base + i * 8;
                    if internal[i as usize] {
                        let k = kids[i as usize];
                        let bit = |r: &mut Rng| (r.next_u32() & 1) as u32;
                        let word0 = (k[0] << 1) | 1 | ((k[1] << 1 | bit(&mut r)) << 16);
                        let word1 = (k[2] << 1 | bit(&mut r)) | ((k[3] << 1 | bit(&mut r)) << 16);
                        put32(c, node, word0);
                        put32(c, node + 4, word1);
                    }
                }
                put32(c, COUNT_WORD, (seed % 4) as u32);
                let root = base;
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(out, high_bits(&mut r, seed / 2));
                c.g[A2][0] = ptr_hi(COUNT_WORD, high_bits(&mut r, seed / 3));
                c.g[A3][0] = ptr_hi(map, high_bits(&mut r, seed / 4));
                c.g[T0][0] = ptr_hi(root, high_bits(&mut r, seed / 5));
            },
            drop_self_flatten,
            &[],
        );
    }

    fn put32_word(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    // --- MemCard_AsciiToSjisString. ------------------------------------------------------------
    // Branches: empty source (no conversion call, terminator at dst); non-empty strings of lengths
    // 1, 2, 3, 4, 8 with bytes across the ASCII and high-byte range; every call receives the
    // low byte and its 16-bit result is stored before the next source byte is read.

    pair_void!(new_ascii_to_sjis_string, a_mem_card_ascii_to_sjis_string);

    #[test]
    fn mem_card_ascii_to_sjis_string_boundary() {
        fakes::boundary(new_ascii_to_sjis_string, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_2210, 0);
            let src = BUF + 0x100;
            let dst = BUF + 0x2000;
            let len = [0usize, 1, 2, 3, 4, 8][(seed % 6) as usize];
            let mut bytes = Vec::new();
            for i in 0..len {
                let b = match (seed as usize + i) % 10 {
                    0 => 0x20,
                    1 => 0x30,
                    2 => 0x41,
                    3 => 0x61,
                    4 => 0x7e,
                    5 => 0x7f,
                    6 => 0x80,
                    7 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                bytes.push(if b == 0 { 1 } else { b });
            }
            put_ascii(c, src, &bytes);
            fill(c, &mut r, dst, 0x40 / 4);
            c.g[A0][0] = full64(&mut r) | 0x1234;
            c.g[A1][0] = ptr_hi(dst, high_bits(&mut r, seed));
            c.g[A2][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MemCard_SjisToAsciiString. ------------------------------------------------------------
    // Branches: dispatcher entry pc; empty 16-bit source; strings of 1, 2, 4 units with 0x81xx
    // punctuation lead, 0x82xx range lead, unmapped trails and sign-bit-set units (sign-extended
    // call argument); terminator byte after the last conversion.

    pair_void!(new_sjis_to_ascii_string, a_memcard_sjis_to_ascii_string);

    #[test]
    fn mem_card_sjis_to_ascii_string_boundary() {
        fakes::boundary(new_sjis_to_ascii_string, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_2268, 0);
            let src = BUF + 0x400;
            let dst = BUF + 0x2400;
            let len = [0usize, 1, 2, 4, 3][(seed % 5) as usize];
            let mut units = Vec::new();
            for i in 0..len {
                let u = match (seed as usize + i) % 8 {
                    0 => 0x813f,
                    1 => 0x8140,
                    2 => 0x8250,
                    3 => 0x8280,
                    4 => 0x8200,
                    5 => 0xff41,
                    6 => 0x0041,
                    _ => (r.next_u32() & 0xffff) as u16,
                };
                units.push(u);
            }
            put_units(c, src, &units);
            fill(c, &mut r, dst, 0x20 / 4);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = ptr_hi(dst, high_bits(&mut r, seed));
            c.g[A2][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_Create. -------------------------------------------------------------------
    // Branches: single straight-line path; allocator receives (0x1500, 0x485ff0, 0x100, 0) and
    // its whole noncanonical v0 lane is forwarded to the constructor in a0; the constructor's
    // whole v0 lane is returned.

    pair!(new_create, a_c_ps2_mem_card_create);

    #[test]
    fn c_ps2_mem_card_create_boundary() {
        fakes::boundary(new_create, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_22c8, 0);
            let alloc = match seed % 4 {
                0 => 0x0080_1000u64,
                1 => 0xdead_beef_0080_2000,
                2 => 0xffff_ffff_8000_3000,
                _ => full64(&mut r),
            };
            let answer = match seed % 4 {
                0 => 0x0080_4000u64,
                1 => 0x1234_5678_9abc_def0,
                2 => 0,
                _ => full64(&mut r),
            };
            put64(c, MAIL_ALLOC, alloc);
            put64(c, MAIL_CTOR, answer);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_Destroy. ------------------------------------------------------------------
    // Branches: whole incoming pointer zero (no call) vs nonzero (including noncanonical high
    // bits); vtable slot 1 delta values 0, positive, negative, extremes; the virtual call gets
    // the adjusted this in a0, flags 3 in a1 and the whole object in a2.

    pair_void!(new_destroy, a_c_ps2_mem_card_destroy);

    #[test]
    fn c_ps2_mem_card_destroy_boundary() {
        fakes::boundary(new_destroy, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_2300, 0);
            let obj = SELF + 0x1000;
            let vt = VTABLE;
            fill(c, &mut r, vt, 0x20 / 4);
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, vt + 8, delta as u16);
            put32(c, vt + 0x0c, fakes::FAKE + 0x10 * ((seed % 2) as u32));
            put32(c, obj, vt);
            let arg = if seed % 4 == 0 {
                0
            } else if seed % 4 == 1 {
                ptr_hi(obj, 0xdead_beef_0000_0000)
            } else {
                ptr_hi(obj, high_bits(&mut r, seed))
            };
            c.g[A0][0] = arg;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MemCard_AsciiCharToSjis. --------------------------------------------------------------
    // Leaf: all seven ranges, their boundary bytes (0x1f/0x20, 0x2f/0x30, 0x39/0x3a, 0x40/0x41,
    // 0x5a/0x5b, 0x60/0x61, 0x7a/0x7b, 0x7e/0x7f) and unmapped bytes 0, 0x80, 0xff; distinct
    // seeded range and punctuation tables; both byte-swap sign cases; high bits of a0 ignored.

    pair!(new_ascii_char_to_sjis, a_memcard_ascii_char_to_sjis);

    #[test]
    fn mem_card_ascii_char_to_sjis_boundary() {
        fakes::boundary_mapped(
            new_ascii_char_to_sjis,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2338, 0);
                for i in 0..6u32 {
                    put16(
                        c,
                        ASCII_TO_SJIS_RANGE_TABLE + 2 * i,
                        (r.next_u32() & 0xffff) as u16,
                    );
                }
                for i in 0..0x22u32 {
                    put16(
                        c,
                        ASCII_TO_SJIS_PUNCT_TABLE + 2 * i,
                        (r.next_u32() & 0xffff) as u16,
                    );
                }
                let ch: u32 = match seed % 20 {
                    0 => 0x00,
                    1 => 0x1f,
                    2 => 0x20,
                    3 => 0x2f,
                    4 => 0x30,
                    5 => 0x39,
                    6 => 0x3a,
                    7 => 0x40,
                    8 => 0x41,
                    9 => 0x5a,
                    10 => 0x5b,
                    11 => 0x60,
                    12 => 0x61,
                    13 => 0x7a,
                    14 => 0x7b,
                    15 => 0x7e,
                    16 => 0x7f,
                    17 => 0x80,
                    18 => 0xff,
                    _ => r.next_u32() & 0xff,
                };
                c.g[A0][0] = ptr_hi(ch as u32, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MemCard_SjisCharToAscii. --------------------------------------------------------------
    // Leaf: trail 0x81 with leads across the punctuation table (including low and high leads);
    // trail 0x82 with every lead-range boundary (0x4e/0x4f, 0x58/0x59, 0x5f/0x60, 0x79/0x7a,
    // 0x9a/0x9b, 0x00, 0xff), all four range results (idx 0, 1, 2, fallback 0) and a distinct
    // gp+0x7a0 byte table; other trails returns 0; high bits of code ignored.

    pair!(new_sjis_char_to_ascii, a_memcard_sjis_char_to_ascii);

    #[test]
    fn mem_card_sjis_char_to_ascii_boundary() {
        fakes::boundary_mapped(
            new_sjis_char_to_ascii,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2430, 0);
                for i in 0..64u32 {
                    put32(
                        c,
                        SJIS_TO_ASCII_PUNCT_TABLE.wrapping_sub(0x40) + 4 * i,
                        r.next_u32(),
                    );
                }
                put32(c, GAME_GP + GP_SJIS_TO_ASCII_RANGE, r.next_u32());
                put32(c, GAME_GP + GP_SJIS_TO_ASCII_RANGE + 4, r.next_u32());
                let lead: u32 = match seed % 24 {
                    0 => 0x00,
                    1 => 0x3f,
                    2 => 0x40,
                    3 => 0x4e,
                    4 => 0x4f,
                    5 => 0x58,
                    6 => 0x59,
                    7 => 0x5f,
                    8 => 0x60,
                    9 => 0x79,
                    10 => 0x7a,
                    11 => 0x9a,
                    12 => 0x9b,
                    13 => 0xff,
                    14 => 0x7f,
                    15 => 0x80,
                    16 => 0x81,
                    17 => 0x99,
                    _ => r.next_u32() & 0xff,
                };
                let trail: u32 = match (seed / 24) % 4 {
                    0 => 0x81,
                    1 => 0x82,
                    2 => 0x82,
                    _ => [0x00u32, 0x80, 0x83, 0xff][(seed % 4) as usize],
                };
                let code = (lead << 8) | trail;
                c.g[A0][0] = ptr_hi(code, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_Len_2. ---------------------------------------------------------------------------
    // Leaf: empty string, lengths 1, 2, 5 including high-bit-set units; high bits of the pointer
    // are ignored in address formation; result is the sign-extended 32-bit count.

    pair!(new_ustr_len_2, a_ustr_len_2);

    #[test]
    fn ustr_len_2_boundary() {
        fakes::boundary_mapped(
            new_ustr_len_2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_24d0, 0);
                let s = BUF + 0x800;
                let len = [0usize, 1, 2, 5, 3][(seed % 5) as usize];
                let mut units = Vec::new();
                for i in 0..len {
                    let u = match (seed as usize + i) % 5 {
                        0 => 0x0041,
                        1 => 0x8000,
                        2 => 0xffff,
                        3 => 0x0001,
                        _ => (r.next_u32() & 0xffff) as u16,
                    };
                    units.push(u);
                }
                put_units(c, s, &units);
                c.g[A0][0] = ptr_hi(s, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_FromAscii_2. ---------------------------------------------------------------------
    // Leaf: empty source (only terminator store) and lengths 1, 2, 3, 6 with ASCII, 0x7f, 0x80
    // and 0xff bytes (sign-extended 16-bit stores); whole incoming dst returned including
    // noncanonical high bits.

    pair!(new_ustr_from_ascii_2, a_ustr_from_ascii_2);

    #[test]
    fn ustr_from_ascii_2_boundary() {
        fakes::boundary_mapped(
            new_ustr_from_ascii_2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2540, 0);
                let src = BUF + 0xc00;
                let dst = BUF + 0x2800;
                let len = [0usize, 1, 2, 3, 6][(seed % 5) as usize];
                let mut bytes = Vec::new();
                for i in 0..len {
                    let b = match (seed as usize + i) % 6 {
                        0 => 0x41,
                        1 => 0x7f,
                        2 => 0x80,
                        3 => 0xff,
                        4 => 0x00,
                        _ => (r.next_u32() & 0xff) as u8,
                    };
                    bytes.push(if b == 0 { 1 } else { b });
                }
                put_ascii(c, src, &bytes);
                fill(c, &mut r, dst, 0x40 / 4);
                c.g[A0][0] = ptr_hi(dst, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_CopyN. ---------------------------------------------------------------------------
    // Leaf: empty source; n = 0, -1, 1, 2, 3, 5, high-word positive (0x1_0000_0002) and
    // high-word positive with low zero (0x1_0000_0000, whose first decrement sign-extends low
    // 0xffffffff to -1); source lengths 0, 1, 3, 5; whole dst return and high pointer bits.

    pair!(new_ustr_copy_n, a_ustr_copy_n);

    #[test]
    fn ustr_copy_n_boundary() {
        fakes::boundary_mapped(
            new_ustr_copy_n,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_25b8, 0);
                let src = BUF + 0x1000;
                let dst = BUF + 0x3000;
                let len = [0usize, 1, 3, 5][(seed % 4) as usize];
                let mut units = Vec::new();
                for _ in 0..len {
                    units.push(((r.next_u32() & 0xffff) as u16) | 1);
                }
                put_units(c, src, &units);
                fill(c, &mut r, dst, 0x40 / 4);
                let n = match seed % 8 {
                    0 => 0u64,
                    1 => u64::MAX,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 5,
                    6 => 0x0000_0001_0000_0002,
                    _ => 0x0000_0001_0000_0000,
                };
                c.g[A0][0] = ptr_hi(dst, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
                c.g[A2][0] = n;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_Cat. -----------------------------------------------------------------------------
    // Branches: empty dst (no scan, a0 keeps whole incoming value) and dst lengths 1, 3, 5
    // (scan to terminator with a0 sign-extended after each 2-byte step); every seed calls
    // UStr_Copy (0x2c2508) with the whole end pointer and whole incoming src lane.

    pair_void!(new_ustr_cat, a_ustr_cat);

    #[test]
    fn ustr_cat_boundary() {
        fakes::boundary(new_ustr_cat, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_2688, 0);
            let dst = BUF + 0x1400;
            let src = BUF + 0x3400;
            let dlen = [0usize, 1, 3, 5][(seed % 4) as usize];
            let slen = [0usize, 1, 2, 4][((seed / 4) % 4) as usize];
            let mut du = Vec::new();
            for _ in 0..dlen {
                du.push(((r.next_u32() & 0xffff) as u16) | 1);
            }
            let mut su = Vec::new();
            for _ in 0..slen {
                su.push(((r.next_u32() & 0xffff) as u16) | 1);
            }
            put_units(c, dst, &du);
            put_units(c, src, &su);
            fill(c, &mut r, dst + 0x40, 0x20 / 4);
            c.g[A0][0] = ptr_hi(dst, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Str_ToLowerInPlace. -------------------------------------------------------------------
    // Branches: dispatcher entry pc; empty string; strings with lower case (no store), upper
    // case (store at each A-Z byte), digits/punctuation (no store), and bytes 0x80/0xff (signed
    // non-zero but not folded); terminator stops the loop.

    pair_void!(new_str_to_lower, a_str_to_lower_in_place);

    #[test]
    fn str_to_lower_in_place_boundary() {
        fakes::boundary_mapped(
            new_str_to_lower,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2868, 0);
                let s = BUF + 0x1800;
                let pattern = seed % 6;
                let base: &[u8] = match pattern {
                    0 => b"",
                    1 => b"ABC",
                    2 => b"abcXYZ",
                    3 => b"A1[]a",
                    4 => b"Hello, World! 123",
                    _ => &[0x40, 0x41, 0x5a, 0x5b, 0x7f, 0x80, 0xff, 0x61, 0x7a],
                };
                put_ascii(c, s, base);
                c.g[A0][0] = ptr_hi(s, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_ctor. ---------------------------------------------------------------------
    // Branches: single path; vtable word written at self low address; init call receives whole
    // self and writes its own v0 which the constructor ignores; ctor returns whole incoming self.

    pair!(new_ctor, a_c_ps2_mem_card_ctor);

    #[test]
    fn c_ps2_mem_card_ctor_boundary() {
        fakes::boundary(new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_3fa8, 0);
            let this = SELF + 0x1000;
            fill(c, &mut r, this, 0x20 / 4);
            let init = match seed % 4 {
                0 => 0u64,
                1 => 0xdead_beef_1234_5678,
                2 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            put64(c, MAIL_INIT, init);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_dtor. ---------------------------------------------------------------------
    // Branches: buffer word at +0x30 zero (no free) vs low-positive vs sign-bit-set pointer
    // (whole sign-extended a0 to free); flags bit 0 clear (no delete) vs set including high bits,
    // and nonzero even flags; both vtable stores (class then base) and three call kinds.

    pair_void!(new_dtor, a_c_ps2_mem_card_dtor);

    #[test]
    fn c_ps2_mem_card_dtor_boundary() {
        fakes::boundary(new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_3fe0, 0);
            let this = SELF + 0x1400;
            fill(c, &mut r, this, 0x40 / 4);
            let buf = match seed % 4 {
                0 => 0u32,
                1 => 0x0081_2345,
                2 => 0x8123_4567,
                _ => r.next_u32(),
            };
            put32(c, this + 0x30, buf);
            let flags = match seed % 5 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_ffff,
                _ => 0x0000_0001_0000_0000,
            };
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_RequestListDir. -----------------------------------------------------------
    // Branches: single path; strcpy gets the whole self+0x139 pointer in a0 and whole incoming
    // name in a1; SetState gets whole self and state 5; no memory writes except through callees.

    pair_void!(new_request_list_dir, a_c_ps2_mem_card_request_list_dir);

    #[test]
    fn c_ps2_mem_card_request_list_dir_boundary() {
        fakes::boundary(new_request_list_dir, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_41d8, 0);
            let this = SELF + 0x1800;
            let name = BUF + 0x1c00;
            fill(c, &mut r, this, 0x200 / 4);
            put_ascii(c, name, b"BASCUS-12345");
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(name, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_RequestListDirW / v38 / v29. ----------------------------------------------
    // The old bodies run with the real `UStr_ToAscii` and `strcpy` (unrecorded: the typed side
    // builds the text as a Rust value) and the real `cPS2MemCard_GetSaveName` entry, whose record
    // `text_map` drops; the callee that takes the lent text journals the string it was given.
    // Branches: names of length 0, 3 and 17 (wide units with set high bytes), slots 0..2 with
    // stray high lane bits, vtable deltas 0, 4, -4, 0x40, the whole `a2`/`a3` lanes forwarded
    // (v38, v29), the callee's answer left in `v0`.

    fn text_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x002c_54d0 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    fn text_delta(seed: u32) -> i16 {
        [0i16, 4, -4, 0x40][((seed / 3) % 4) as usize]
    }

    /// A card at `SELF` whose vtable slot at `slot_off` points at `target`, and three slot names.
    fn text_card(c: &mut Cpu, r: &mut Rng, seed: u32, slot_off: u32, target: u32) -> u32 {
        let this = SELF + 0x40;
        fill(c, r, this, 0x40 / 4);
        put32(c, this, VTABLE);
        put16(c, VTABLE + slot_off, text_delta(seed) as u16);
        put32(c, VTABLE + slot_off + 4, target);
        for slot in 0..3u32 {
            let at = this + 0x1a4 + 0x0c + slot * 0x78;
            let name: &[u8] = match (seed / 5 + slot) % 3 {
                0 => b"",
                1 => b"BASCUS-97481",
                _ => b"BASCUS-97481SSX3SAVE",
            };
            put_ascii(c, at, name);
        }
        put32(c, REAL_TEXT, 1);
        this
    }

    pair_void!(new_request_list_dir_w, a_c_ps2_mem_card_request_list_dir_w);

    #[test]
    fn c_ps2_mem_card_request_list_dir_w_boundary() {
        fakes::boundary_mapped(
            new_request_list_dir_w,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4198, 0);
                let this = text_card(c, &mut r, seed, 0x30, 0x002c_4720);
                let name = BUF + 0x2000;
                let units: &[u16] = match seed % 3 {
                    0 => &[],
                    1 => &[0x0053, 0x0141, 0x0156],
                    _ => &[
                        0x0042, 0x4143, 0x0053, 0x2d55, 0x0039, 0x0037, 0x0034, 0x0038, 0x0031,
                        0x0053, 0x0053, 0x0058, 0x0033, 0x8001, 0x00ff, 0x0100, 0x7f7f,
                    ],
                };
                put_units(c, name, units);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(name, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            text_map,
            &[],
        );
    }

    pair_void!(new_v38, a_c_ps2_mem_card_v38);

    #[test]
    fn c_ps2_mem_card_v38_boundary() {
        fakes::boundary_mapped(
            new_v38,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_46c0, 0);
                let this = text_card(c, &mut r, seed, 0x120, 0x002c_4720);
                let slot = [0u64, 1, 2, 0xdead_beef_0000_0001][(seed % 4) as usize];
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = slot;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            text_map,
            &[],
        );
    }

    pair_void!(new_v29, a_c_ps2_mem_card_v29);

    #[test]
    fn c_ps2_mem_card_v29_boundary() {
        fakes::boundary_mapped(
            new_v29,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4800, 0);
                let this = text_card(c, &mut r, seed, 0x120, 0x002c_4720);
                let slot = [0u64, 1, 2, 0xdead_beef_0000_0002][(seed % 4) as usize];
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = slot;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            text_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoListDir. ----------------------------------------------------------------
    // Branches: EA_MemSet(4c0-buffer, 0, 0x1000); sceMcGetDir with a0 handle loaded sign-extended
    // from +0xc (low-positive and sign-bit-set words), a2 self+0x139, t0 = 6 and t1 = buffer
    // (journaled); whole v0 answer 0, positive, low-only positive with high bits, sign-bit-set
    // negative -> gp+0x850 low word and SetState state 6 vs 1.

    fn get_dir_pair_setup(c: &mut Cpu, seed: u32, entry: u32, save_mode: bool) -> Rng {
        let mut r = prepare(c, seed, entry, 0);
        let this = SELF + 0x1000;
        fill(c, &mut r, this, 0x60 / 4);
        put32(
            c,
            this + MC_HANDLE,
            match seed % 4 {
                0 => 0x0000_0001,
                1 => 0x8123_4567,
                2 => 0,
                _ => r.next_u32(),
            },
        );
        if save_mode {
            put32(
                c,
                this + MC_SAVE_INDEX,
                match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    _ => 0x10000,
                },
            );
            put32(c, this + MC_FIELD_3C, r.next_u32());
        }
        put32(c, this + 0x139, 0x4142_4344);
        put32(c, this + 0x480, 0);
        put32(c, GAME_GP + GP_MC_STATUS, r.next_u32());
        put64(
            c,
            MAIL_GETDIR,
            match seed % 5 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                _ => 0x0000_0000_7fff_ffff,
            },
        );
        c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    pair_void!(new_do_list_dir, a_c_ps2_mem_card_do_list_dir);

    #[test]
    fn c_ps2_mem_card_do_list_dir_boundary() {
        fakes::boundary(new_do_list_dir, 64, &|c, seed| {
            let _ = get_dir_pair_setup(c, seed, 0x002c_4210, false);
        });
    }

    // --- cPS2MemCard_DoGetSaveDirEntry. --------------------------------------------------------
    // Branches: clears +0x3c; slot index 0, 1, 3, 0x10000 multiplies by 0x78 for strcpy's a1;
    // strcpy(name at +0xb9, slot name at +0x1b0); sprintf(path at +0xf9, fmt 0x4a3948, name,
    // name); sceMcGetDir with t0 = 1, t1 = +0x480 (journaled) and a2 path; whole v0 sign gives
    // gp+0x850 and SetState state 0x23 vs 1.

    pair_void!(
        new_do_get_save_dir_entry,
        a_cps2_mem_card_do_get_save_dir_entry
    );

    #[test]
    fn c_ps2_mem_card_do_get_save_dir_entry_boundary() {
        fakes::boundary(new_do_get_save_dir_entry, 64, &|c, seed| {
            let _ = get_dir_pair_setup(c, seed, 0x002c_42b0, true);
        });
    }

    // --- cPS2MemCard_DoFormat. -----------------------------------------------------------------
    // Branches: sceMcFormat(handle, 0) with a0 handle sign-extended from +0xc; whole v0 answer
    // 0 / positive / high-only positive / high-only negative / all ones controls gp+0x850 and
    // SetState state 0x12 vs 1.

    pair_void!(new_do_format, a_c_ps2_mem_card_do_format);

    #[test]
    fn c_ps2_mem_card_do_format_boundary() {
        fakes::boundary(new_do_format, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_4388, 0);
            let this = SELF + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            put32(
                c,
                this + MC_HANDLE,
                match seed % 4 {
                    0 => 0,
                    1 => 0x0000_0042,
                    2 => 0x8765_4321,
                    _ => r.next_u32(),
                },
            );
            put32(c, GAME_GP + GP_MC_STATUS, r.next_u32());
            put64(
                c,
                MAIL_FORMAT,
                match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_0000_0001,
                    _ => 0xffff_ffff_ffff_ffff,
                },
            );
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_RequestGetInfo. -----------------------------------------------------------
    // Branches: op stored at +0xc; virtual slot 11 delta values 0, positive, negative, extremes
    // and a2/a3 payload; whole v0 answer zero (stores op at +0x10 and calls SetState 3) vs
    // nonzero including high-only nonzero (skips both); whole op forwarded in a1.

    pair_void!(new_request_get_info, a_ps2_memcard_request_get_info);

    #[test]
    fn c_ps2_mem_card_request_get_info_boundary() {
        fakes::boundary(new_request_get_info, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_4480, 0);
            let this = SELF + 0x1000;
            let vt = VTABLE;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => 4,
                2 => -8,
                3 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, vt + 0x58, delta as u16);
            put32(c, vt + 0x5c, 0x002c_3fa8);
            put32(c, this, vt);
            put64(
                c,
                MAIL_CTOR,
                match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => 0x0000_0000_8000_0000,
                },
            );
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = match seed % 4 {
                0 => 0u64,
                1 => 0x0000_0001_0000_0007,
                2 => 0xdead_beef_0000_0003,
                _ => full64(&mut r),
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_ClearPortChanged. ---------------------------------------------------------
    // Leaf: level word at +0xc 0..3 and -1; level's +0x18c always cleared; level's +0x184 word
    // 0xffffffff (-1, lw sign-extended equals all ones) vs 0, 1, 0xfffffffe, 0x7fffffff and
    // random (not cleared); level re-read for the second address.

    pair_void!(new_clear_port_changed, a_c_ps2_mem_card_clear_port_changed);

    #[test]
    fn c_ps2_mem_card_clear_port_changed_boundary() {
        fakes::boundary_mapped(
            new_clear_port_changed,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_44e0, 0);
                let this = SELF + 0x1000;
                fill(c, &mut r, this - 0x20, 0x200 / 4);
                let level: u32 = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0xffff_ffff,
                };
                put32(c, this + MC_HANDLE, level);
                for l in 0..4u32 {
                    let base = this.wrapping_add(l.wrapping_mul(0x14));
                    put32(c, base + 0x18c, r.next_u32());
                    put32(c, base + 0x184, r.next_u32());
                }
                let base = this.wrapping_add(level.wrapping_mul(0x14));
                put32(c, base + 0x18c, r.next_u32());
                put32(
                    c,
                    base + 0x184,
                    match seed % 6 {
                        0 => 0xffff_ffff,
                        1 => 0,
                        2 => 1,
                        3 => 0xffff_fffe,
                        4 => 0x7fff_ffff,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_v34 / v35 / v37 / v36 / RequestReadSave. ----------------------------------
    // Branches: single path each; copy/convert call receives whole self buffers in a0 and whole
    // incoming name in a1; sprintf receives path, format (0x4a3950 once vs 0x4a3948 with name
    // twice), and name; v37/v36/RequestReadSave store a2 low word at +0x2c and a3 low word at
    // +0x20 before SetState with state 0x14 / 0x15 / 0x1b; whole self forwarded to SetState.

    fn name_call_setup(c: &mut Cpu, seed: u32, entry: u32, payload: bool) -> Rng {
        let mut r = prepare(c, seed, entry, 0);
        let this = SELF + 0x1000;
        let name = BUF + 0x1a00;
        fill(c, &mut r, this, 0x180 / 4);
        put_ascii(c, name, b"SAVE_01");
        c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(name, high_bits(&mut r, seed / 2));
        c.g[A2][0] = if payload {
            match seed % 4 {
                0 => 0u64,
                1 => 0x0000_0001_0000_0002,
                2 => 0xdead_beef_0000_0003,
                _ => full64(&mut r),
            }
        } else {
            full64(&mut r)
        };
        c.g[A3][0] = if payload {
            match seed % 4 {
                0 => 0xffff_ffff_ffff_ffff,
                1 => 0,
                2 => 0x1234_5678_0000_0004,
                _ => full64(&mut r),
            }
        } else {
            full64(&mut r)
        };
        r
    }

    pair_void!(new_v34, a_c_ps2_mem_card_v34);

    #[test]
    fn c_ps2_mem_card_v34_boundary() {
        fakes::boundary(new_v34, 64, &|c, seed| {
            let _ = name_call_setup(c, seed, 0x002c_4520, false);
        });
    }

    pair_void!(new_v35, a_c_ps2_mem_card_v35);

    #[test]
    fn c_ps2_mem_card_v35_boundary() {
        fakes::boundary(new_v35, 64, &|c, seed| {
            let _ = name_call_setup(c, seed, 0x002c_4578, false);
        });
    }

    pair_void!(new_v37, a_cps2_mem_card_v37);

    #[test]
    fn c_ps2_mem_card_v37_boundary() {
        fakes::boundary(new_v37, 64, &|c, seed| {
            let _ = name_call_setup(c, seed, 0x002c_45d0, true);
        });
    }

    pair_void!(new_v36, a_cps2_mem_card_v36);

    #[test]
    fn c_ps2_mem_card_v36_boundary() {
        fakes::boundary(new_v36, 64, &|c, seed| {
            let _ = name_call_setup(c, seed, 0x002c_4648, true);
        });
    }

    // --- cPS2MemCard_IsState34. ----------------------------------------------------------------
    // Leaf: state word 0x34 (true) vs 0x35, 0, 0x80000034 (sign-extended compare false),
    // 0xffffffcb and random; high pointer bits ignored.

    pair!(new_is_state34, a_c_ps2_mem_card_is_state34);

    #[test]
    fn c_ps2_mem_card_is_state34_boundary() {
        fakes::boundary_mapped(
            new_is_state34,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4748, 0);
                let this = SELF + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                put32(
                    c,
                    this + MC_STATE,
                    match seed % 6 {
                        0 => 0x34,
                        1 => 0x35,
                        2 => 0,
                        3 => 0x8000_0034,
                        4 => 0xffff_ffcb,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_void!(new_request_read_save, a_cps2_mem_card_request_read_save);

    #[test]
    fn c_ps2_mem_card_request_read_save_boundary() {
        fakes::boundary(new_request_read_save, 64, &|c, seed| {
            let _ = name_call_setup(c, seed, 0x002c_4788, true);
        });
    }

    // --- cPS2MemCard_IsState35. ----------------------------------------------------------------
    // Leaf: state word 0x35 (true) vs 0x34, 0, 0x80000035 (sign-extended compare false),
    // 0xffffffca and random; high pointer bits ignored.

    pair!(new_is_state35, a_c_ps2_mem_card_is_state35);

    #[test]
    fn c_ps2_mem_card_is_state35_boundary() {
        fakes::boundary_mapped(
            new_is_state35,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4880, 0);
                let this = SELF + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                put32(
                    c,
                    this + MC_STATE,
                    match seed % 6 {
                        0 => 0x35,
                        1 => 0x34,
                        2 => 0,
                        3 => 0x8000_0035,
                        4 => 0xffff_ffca,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoGetInfo. ----------------------------------------------------------------
    // Branches: clears gp+0x848, self+0x20, then gp+0x854 and gp+0x84c; manager call gets a0
    // handle sign-extended from +0xc, a1 0, a2 gp+0x848, a3 gp+0x84c, t0 gp+0x854 (journaled);
    // whole v0 answer 0 (returns true) vs 1, high-only nonzero, negative, all ones (returns
    // false); store self+0x40 and self+0x4c = 5; whole 0/1 returned.

    pair!(new_do_get_info, a_ps2_memcard_do_get_info);

    #[test]
    fn c_ps2_mem_card_do_get_info_boundary() {
        fakes::boundary(new_do_get_info, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_50e0, 0);
            let this = SELF + 0x1000;
            fill(c, &mut r, this, 0x80 / 4);
            put32(
                c,
                this + MC_HANDLE,
                match seed % 4 {
                    0 => 0,
                    1 => 0x0000_0021,
                    2 => 0x9123_4567,
                    _ => r.next_u32(),
                },
            );
            put32(c, GAME_GP + GP_MC_INFO_RESULT, r.next_u32());
            put32(c, GAME_GP + GP_MC_INFO_1, r.next_u32());
            put32(c, GAME_GP + GP_MC_INFO_2, r.next_u32());
            put64(
                c,
                MAIL_GETINFO,
                match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_0000_0000,
                    _ => 0xffff_ffff_ffff_ffff,
                },
            );
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_IsBusy. -------------------------------------------------------------------
    // Leaf: state +4 zero vs nonzero, flag +0x40 zero vs nonzero; (0,0) false, (nonzero,*)
    // true including high-bit words, (0,nonzero) true; high pointer bits ignored.

    pair!(new_is_busy, a_c_ps2_mem_card_is_busy);

    #[test]
    fn c_ps2_mem_card_is_busy_boundary() {
        fakes::boundary_mapped(
            new_is_busy,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_5140, 0);
                let this = SELF + 0x1000;
                fill(c, &mut r, this, 0x80 / 4);
                let state = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let flag = match (seed / 4) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, this + MC_STATE, state);
                put32(c, this + MC_FLAG_40, flag);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! `src/input/inputparse.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[allow(unused_imports)]
use ssx3_ee_rt::cpu::reg::*;
#[allow(unused_imports)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// `gp`-relative literals the expression opcodes read: the atan2 half-plane
/// corrections (0x13) and the angle wrap (0x1d).
pub(crate) mod literal {}

// ---------------------------------------------------------------------------
// Input system.

// ---------------------------------------------------------------------------
// Pad queue.

// ---------------------------------------------------------------------------
// Forward-difference cache.

// ---------------------------------------------------------------------------
// Input VM: operand values.

// ---------------------------------------------------------------------------
// Misc small accessors.

// ---------------------------------------------------------------------------
// Pads and strings.

// ---------------------------------------------------------------------------
// The interpreter's state: the values the original keeps in s0..s6.

// ---------------------------------------------------------------------------
// FPU and call helpers.

// ---------------------------------------------------------------------------
// InputVM_Execute.

// ---------------------------------------------------------------------------
// List walks and buffer management.

// ---------------------------------------------------------------------------
// Input parser.

// ---------------------------------------------------------------------------
// Input preprocessor.

pub(crate) mod ps2pad {}

// ---------------------------------------------------------------------------
// InputVM_ReadPadChannel (0x003252f8)
// ---------------------------------------------------------------------------

pub(crate) mod pad_queue {}

pub(crate) mod libpad {}

// ---------------------------------------------------------------------------
// InputParser_NextToken (`cInputMapParser_readToken`)

// ---------------------------------------------------------------------------
// `InputParser_EmitNode` (cInputMapParser::compileParseNode).

// ---------------------------------------------------------------------------
// InputParser_ParseUnary (`cInputMapParser_parseTerm`)

// ---------------------------------------------------------------------------
// InputParser_LookupBuiltinName (0x321880)

// ---------------------------------------------------------------------------
// The input map's expression parser: comparison, additive and
// multiplicative levels (0x3236d8, 0x323900, 0x323a68).

// ---------------------------------------------------------------- helpers

/// `lw` through a register: `*(reg + off)` (sign-extended word).
pub(crate) fn o406_lw(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    c.lw(a)
}

/// `sw` through a register: `*(reg + off) = val_reg`.
pub(crate) fn o406_sw(c: &mut Cpu, reg: usize, off: u32, val_reg: usize) {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    let v = c.g[val_reg][0];
    c.sw(a, v);
}

// ----------------------------------------------- InputParser_ParseLogicalAnd

// ------------------------------------------------ InputParser_ParseLogicalOr

// ------------------------------------------------ InputParser_ParseConditional

// ------------------------------------------------ InputParser_ParseStatement

// ------------------------------------------------ InputParser_EmitBinaryOp

// ------------------------------------------------ InputPreproc_ProcessText

// ---------------------------------------------------------------------------
// InputParser_EmitUnaryOp (0x003250d8)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    /// An empty guest function (returns immediately, 2 cycles).
    pub(crate) const EMPTY: u32 = 0x0038_dc60;

    // ------------------------------------------------------- input and bolts

    // ------------------------------------------------------ input preproc

    // --------------------------------------------------------- PS2Pad_Update

    use ssx3_ee_rt::Cpu;

    // -------------------------------------------------------- scePadGetState

    // ------------------------------------------------- InputParser_ParseUnary

    /// The libc character-class table `tolower` reads (bit 0: uppercase).
    pub(crate) fn oc396_ctype_upper(c: &mut Cpu) {
        for ch in b'A'..=b'Z' {
            c.bus.write8(0x0049_9c81 + ch as u32, 1);
        }
    }

    // ------------------------------------------------- expression parser

    use std::ptr::addr_of_mut;

    // ------------------------------------------------------------ fixtures

    /// Gate of the callee fakes (a magic word in the machine's RAM). Above
    /// the fakes' call log (`DATA + 0x10_0000`).
    pub(crate) const O406_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const O406_MAGIC: u32 = 0x4f34_3036;

    /// Index of the next 64-bit fake result, and the results (24).
    pub(crate) const O406_RESULT_IDX: u32 = O406_CTRL + 0x10;

    pub(crate) const O406_RESULTS: u32 = O406_CTRL + 0x20;

    /// Index of the next token kind a `NextToken` fake delivers, and the kinds (32).
    pub(crate) const O406_KIND_IDX: u32 = O406_CTRL + 0x14;

    pub(crate) const O406_KINDS: u32 = O406_CTRL + 0x104;

    /// Index of the next character a `NextChar` fake delivers, and the characters (64).
    pub(crate) const O406_CHAR_IDX: u32 = O406_CTRL + 0x18;

    pub(crate) const O406_CHARS: u32 = O406_CTRL + 0x204;

    pub(crate) const O406_BOLT_DB: u32 = DATA + 0x1000;

    /// A sequence track (the `GetTrack` fake's result).
    pub(crate) const O406_TRACK: u32 = DATA + 0x400;

    pub(crate) fn o406_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    pub(crate) fn o406_pop64(c: &mut Cpu) -> u64 {
        let i = c.bus.read32(O406_RESULT_IDX);
        c.bus.write32(O406_RESULT_IDX, i + 1);
        if i >= 24 {
            0
        } else {
            c.bus.read64(O406_RESULTS + 8 * i)
        }
    }

    pub(crate) fn o406_pop_kind(c: &mut Cpu) -> u32 {
        let i = c.bus.read32(O406_KIND_IDX);
        c.bus.write32(O406_KIND_IDX, i + 1);
        if i >= 32 {
            0
        } else {
            c.bus.read32(O406_KINDS + 4 * i)
        }
    }

    pub(crate) fn o406_pop_char(c: &mut Cpu) -> u32 {
        let i = c.bus.read32(O406_CHAR_IDX);
        c.bus.write32(O406_CHAR_IDX, i + 1);
        if i >= 64 {
            u32::MAX
        } else {
            c.bus.read32(O406_CHARS + 4 * i)
        }
    }

    /// A gated callee fake: logs the call like `fakes::fake` and, for the
    /// callees whose results the parsers and sequences act on, delivers the
    /// next queued value (the setup of the test fills the queues).
    pub(crate) fn o406_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        let a0 = c.g[A0][0] as u32;
        let a2 = c.g[A2][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match addr {
            // ParseComparison, Lookup*/FindIdentifier, FindBoltIndex,
            // SetCharProfileBoltEquipped, ChannelGetLength/Listener/Flush, the
            // rider state, an animation id, a flag test.
            0x0032_36d8 | 0x0032_16e8 | 0x0032_1880 | 0x0032_1a40 | 0x0014_d448 | 0x0015_1c90
            | 0x0027_4c70 | 0x0027_4d70 | 0x0027_3d20 | 0x0011_fe98 | 0x0031_1ae8 | 0x0014_46a0 => {
                c.g[V0][0] = o406_pop64(c);
            }
            // NextToken: the parser's token kind.
            0x0032_1af0 => {
                let kind = o406_pop_kind(c);
                c.bus.write32(a0 + 0x98, kind);
            }
            // EmitNode: a word count and the register it chose.
            0x0032_4678 => {
                c.g[V0][0] = o406_pop64(c);
                let reg = o406_pop64(c) as u32;
                c.bus.write32(a2, reg);
            }
            // NextChar: the preprocessor's lookahead character.
            0x0032_6478 => {
                let ch = o406_pop_char(c);
                c.bus.write32(a0 + 0xc, ch);
            }
            // EventTrack_NextKey: the next key.
            0x0027_3468 => {
                let key = o406_pop64(c) as u32;
                c.bus.write32(a0 + 0x14, key);
            }
            0x0014_bdb8 => c.g[V0][0] = O406_BOLT_DB as u64,
            0x0027_42c8 => c.g[V0][0] = O406_TRACK as u64,
            _ => {}
        }
    }

    macro_rules! o406_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                pub(crate) fn $name(c: &mut Cpu) {
                    if c.bus.read32(O406_CTRL) != O406_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    o406_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once
            /// per process; with the gate off they run what the slots held).
            pub(crate) fn o406_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    o406_fakes! {
        (o406_fake_boost, 0x0011_4130, s00, OVERRIDE_00114130, f_00114130__generated),
        (o406_fake_wait_push, 0x0012_c0c0, s00, OVERRIDE_0012C0C0, f_0012c0c0__generated),
        (o406_fake_push, 0x0012_c130, s00, OVERRIDE_0012C130, f_0012c130__generated),
        (o406_fake_charge, 0x0012_c230, s00, OVERRIDE_0012C230, f_0012c230__generated),
        (o406_fake_launch, 0x0012_c408, s00, OVERRIDE_0012C408, f_0012c408__generated),
        (o406_fake_rider_state, 0x0011_fe98, s00, OVERRIDE_0011FE98, f_0011fe98__generated),
        (o406_fake_rider_misc, 0x0011_5640, s00, OVERRIDE_00115640, f_00115640__generated),
        (o406_fake_rider_leave, 0x0011_fec8, s00, OVERRIDE_0011FEC8, f_0011fec8__generated),
        (o406_fake_compare, 0x0032_36d8, s10, OVERRIDE_003236D8, f_003236d8__generated),
        (o406_fake_next_token, 0x0032_1af0, s10, OVERRIDE_00321AF0, f_00321af0__generated),
        (o406_fake_alloc_node, 0x0032_15f8, s10, OVERRIDE_003215F8, f_003215f8__generated),
        (o406_fake_parser_error, 0x0032_1500, s10, OVERRIDE_00321500, f_00321500__generated),
        (o406_fake_lookup_button, 0x0032_16e8, s10, OVERRIDE_003216E8, f_003216e8__generated),
        (o406_fake_lookup_builtin, 0x0032_1880, s10, OVERRIDE_00321880, f_00321880__generated),
        (o406_fake_find_identifier, 0x0032_1a40, s10, OVERRIDE_00321A40, f_00321a40__generated),
        (o406_fake_emit_node, 0x0032_4678, s10, OVERRIDE_00324678, f_00324678__generated),
        (o406_fake_preproc_write, 0x0032_6360, s10, OVERRIDE_00326360, f_00326360__generated),
        (o406_fake_next_char, 0x0032_6478, s10, OVERRIDE_00326478, f_00326478__generated),
        (o406_fake_skip_line_comment, 0x0032_65c0, s10, OVERRIDE_003265C0, f_003265c0__generated),
        (o406_fake_rand, 0x0031_77f0, s10, OVERRIDE_003177F0, f_003177f0__generated),
        (o406_fake_new_named, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (o406_fake_anim_a, 0x0031_1ae8, s10, OVERRIDE_00311AE8, f_00311ae8__generated),
        (o406_fake_anim_b, 0x0031_1b20, s10, OVERRIDE_00311B20, f_00311b20__generated),
        (o406_fake_chunk_record, 0x0032_c540, s10, OVERRIDE_0032C540, f_0032c540__generated),
        (o406_fake_event_fire_key, 0x0027_3418, s07, OVERRIDE_00273418, f_00273418__generated),
        (o406_fake_event_next_key, 0x0027_3468, s07, OVERRIDE_00273468, f_00273468__generated),
        (o406_fake_flush_events, 0x0027_3d20, s07, OVERRIDE_00273D20, f_00273d20__generated),
        (o406_fake_get_length, 0x0027_4c70, s07, OVERRIDE_00274C70, f_00274c70__generated),
        (o406_fake_get_listener, 0x0027_4d70, s07, OVERRIDE_00274D70, f_00274d70__generated),
        (o406_fake_get_track, 0x0027_42c8, s07, OVERRIDE_002742C8, f_002742c8__generated),
        (o406_fake_node_matrix, 0x0034_fed8, s11, OVERRIDE_0034FED8, f_0034fed8__generated),
        (o406_fake_collide_instance, 0x0033_5960, s11, OVERRIDE_00335960, f_00335960__generated),
        (o406_fake_collide_object, 0x0033_5b90, s11, OVERRIDE_00335B90, f_00335b90__generated),
        (o406_fake_bolts_db, 0x0014_bdb8, s01, OVERRIDE_0014BDB8, f_0014bdb8__generated),
        (o406_fake_find_bolt, 0x0014_d448, s01, OVERRIDE_0014D448, f_0014d448__generated),
        (o406_fake_set_bolt, 0x0015_1c90, s01, OVERRIDE_00151C90, f_00151c90__generated),
        (o406_fake_flags_test, 0x0014_46a0, s01, OVERRIDE_001446A0, f_001446a0__generated),
        (o406_fake_mem_fill, 0x003e_6448, s14, OVERRIDE_003E6448, f_003e6448__generated),
    }

    /// The miss hook of the sequence tests: the track player's tick (vtable
    /// target `FAKE`) answers from the result queue and writes a flag word;
    /// the key-distance call (`FAKE + 0x30`) answers a small count.
    pub(crate) fn o406_miss(c: &mut Cpu, target: u32) {
        let a1 = c.g[A1][0] as u32;
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ra {
            return;
        }
        if target == fakes::FAKE {
            c.g[V0][0] = o406_pop64(c);
            let flags = o406_pop64(c) as u32;
            c.bus.write32(a1, flags);
        } else if target == fakes::FAKE + 0x30 {
            c.g[V0][0] = o406_pop64(c);
        }
    }

    /// Scrambled registers, the gate, `pc` at the entry, the fakes.
    pub(crate) fn o406_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        o406_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.pc = entry;
        c.bus.write32(O406_CTRL, O406_MAGIC);
        c.hooks.miss = o406_miss;
        r
    }

    /// Fill the 64-bit result queue.
    pub(crate) fn o406_results(c: &mut Cpu, values: &[u64]) {
        for (i, v) in values.iter().enumerate() {
            c.bus.write64(O406_RESULTS + 8 * i as u32, *v);
        }
    }

    // --------------------------------------- InputParser_ParseLogicalAnd/Or/...

    // --------------------------------------------- InputParser_EmitBinaryOp

    // --------------------------------------------- InputPreproc_ProcessText
}

//! `src/input/inputparse.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[allow(unused_imports)]
use ssx3_ee_rt::cpu::reg::*;
#[allow(unused_imports)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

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

// ----------------------------------------------- InputParser_ParseLogicalAnd

// ------------------------------------------------ InputParser_ParseLogicalOr

// ------------------------------------------------ InputParser_ParseConditional

// ------------------------------------------------ InputParser_ParseStatement

// ------------------------------------------------ InputParser_EmitBinaryOp

// ------------------------------------------------ InputPreproc_ProcessText

// ---------------------------------------------------------------------------
// InputParser_EmitUnaryOp (0x003250d8)

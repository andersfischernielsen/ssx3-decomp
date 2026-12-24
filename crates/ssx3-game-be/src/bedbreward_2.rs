//! `bedbreward_2` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-bedbreward-2`): the back end's static initialiser/destructor and the small
//! global-string setters from `src/be/bedbreward.cpp`.
//!
//! `BE_StaticInitDestroy` writes the back end's static tables (`0x4a63d0..0x4a6750`) from the
//! game image's literal pool (`gp - 0x6de8 .. gp - 0x6ce0` and the 69 unique pool words), resets
//! the character-profile blocks (`3 × 10` blocks of `0xf88` bytes at `0x4a6ca8`), the small
//! option-index table at `gp + 0x1bd8..0x1c48` and the block at `0x4c4090`, and constructs the
//! global string and reward/option objects through the functions below (as the old body did,
//! by address, so the call logs match). Its destroy path tears those down again. The two byte
//! stores and the word stores of the option-index table are kept as the old body's final word
//! values (the old body wrote the low byte, read it back and formed `(index << 8) | value`).
//!
//! The global-string wrappers pass their incoming 64-bit string/destination lanes on to the
//! register-level callees unchanged; `BE_AssignGlobalString1bc8`, `BE_SetString*` and
//! `BE_SetNameEntry535617` take the string lane in `a1`/`a2` and forward it whole (the callees
//! compare/consume the full 64-bit lane). `BE_CopyGlobalString1bc8` returns its whole 64-bit
//! `a0` (`dst`), as the old body returns its saved `s0`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes of callees that ignore them, and register/FPU scratch leftovers (the old
//! body's `f0`..`f19` literal loads). The `f12`/`f13` lanes at the first static-init call are
//! set from the same literal-pool words the old body loaded. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const BE_STATIC_INIT_CTOR: u32 = 0x0031_82d8;
const BOLTS_INIT_DB: u32 = 0x0014_c620;
const REWARDS_FILE_CTOR: u32 = 0x0015_a778;
const REWARD_INT_NEW_REWARDS_CTOR: u32 = 0x0015_a488;
const BE_CLEAR_OPTION_STATE: u32 = 0x0015_c228;
const BE_CHAR_PROFILE_DTOR: u32 = 0x0015_1368;
const REWARDS_FILE_DTOR: u32 = 0x0015_a7d0;
const BOLTS_DESTROY_DB: u32 = 0x0014_c658;
const BE_STATIC_INIT_DTOR: u32 = 0x0031_8260;
const C_BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const C_BX_STRING_COPY: u32 = 0x0031_7fe8;
const STRCPY: u32 = 0x0041_66f4;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The priority the static initialiser/destructor acts on (a whole 64-bit compare in the old
/// body: `a1 != 0xffff`).
const INIT_PRIORITY: u64 = 0xffff;

/// The backend globals. The static tables live at `0x4a63d0..0x4a6750` (the old body fills the
/// reward/option tables and the bolt/name records there). The global string object is at
/// `gp + 0x1bc8` (`D_004A4CB8`); the initial string literal passed to its constructor is at
/// `0x4a1278`.
const GLOBAL_STRING_GP_OFF: u32 = 0x1bc8;
const INIT_STRING_LITERAL: u32 = 0x004a_1278;
const BOLTS_DB: u32 = 0x004a_6750;

/// The three character-profile blocks (`0x9b50` bytes each, ten `0xf88`-byte sub-blocks) and the
/// trailing block at `0x4c4090`.
const PROFILES_BASE: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const PROFILE_BLOCKS: u32 = 3;
const SUB_BLOCK_STRIDE: u32 = 0xf88;
const SUB_BLOCKS: u32 = 10;
const BLOCK_TABLE: u32 = 0x290;
const BLOCK_COUNT: u32 = 0x288;
const BLOCK_ENTRIES: i32 = 0x20c;
/// The character-profile destructor's argument (bit 0 = delete).
const PROFILE_DTOR_FLAGS: u32 = 2;
const EXTRA_BLOCK: u32 = 0x004c_4090;
const REWARDS_FILE: u32 = 0x004c_3e98;
const REWARD_INT_NEW_REWARDS: u32 = 0x004c_3ef0;
const OPTION_TABLE_CALL_OBJ: u32 = 0x004c_4090;
/// The literal-pool words the old static-init body loaded into `f12` and `f13` before its
/// first call (`lwc1 12, gp-0x6d3c; lwc1 13, gp-0x6db8`).
const F12_POOL_OFF: u32 = 0x6d3c;
const F13_POOL_OFF: u32 = 0x6db8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// Call `target` with the four integer argument lanes, preserving whole 64-bit values (the
/// global-string functions forward incoming lanes unchanged).
fn call_lanes(c: &mut Cpu, target: u32, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u32> {
    for (r, v) in [(A0, a0), (A1, a1), (A2, a2), (A3, a3)] {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

// --- BE_StaticInitDestroy (0x0015b028). --------------------------------------------------------

/// One store of the static initialiser, in the old body's store order. `Pool` copies a word from
/// the game image's literal pool (`gp + off`); the remaining variants store an immediate word or
/// byte, or a word at a `gp`-relative address.
#[derive(Clone, Copy)]
enum InitOp {
    Pool(u32, i32),
    Word(u32, u32),
    ByteGp(i32, u8),
    WordGp(i32, u32),
}

/// The `0x4a63d0..0x4a6750` static-table stores of `BE_StaticInitDestroy`'s init path.
const INIT_OPS: &[InitOp] = &[
    InitOp::Pool(0x004a63e0, -0x6de8),
    InitOp::Pool(0x004a63f0, -0x6de4),
    InitOp::Pool(0x004a6400, -0x6de0),
    InitOp::Pool(0x004a640c, -0x6ddc),
    InitOp::Pool(0x004a6410, -0x6dd8),
    InitOp::Pool(0x004a6420, -0x6dd4),
    InitOp::Pool(0x004a6430, -0x6dd0),
    InitOp::Pool(0x004a643c, -0x6dcc),
    InitOp::Pool(0x004a6440, -0x6dc8),
    InitOp::Pool(0x004a6450, -0x6dc4),
    InitOp::Word(0x004a63d0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63dc, 0x3f000000), // 0.5f
    InitOp::Word(0x004a63ec, 0x00000000),
    InitOp::Word(0x004a63fc, 0x00000000),
    InitOp::Pool(0x004a6404, -0x6dc0),
    InitOp::Pool(0x004a6408, -0x6dbc),
    InitOp::Pool(0x004a6414, -0x6db8),
    InitOp::Pool(0x004a6418, -0x6db4),
    InitOp::Word(0x004a641c, 0x00000000),
    InitOp::Word(0x004a642c, 0x00000000),
    InitOp::Pool(0x004a6434, -0x6db0),
    InitOp::Pool(0x004a6438, -0x6dac),
    InitOp::Pool(0x004a6444, -0x6da8),
    InitOp::Word(0x004a644c, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63d4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63d8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63e4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63e8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63f4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a63f8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6424, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6428, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6448, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6454, -0x6da4),
    InitOp::Pool(0x004a6460, -0x6da0),
    InitOp::Pool(0x004a646c, -0x6d9c),
    InitOp::Pool(0x004a649c, -0x6d98),
    InitOp::Pool(0x004a6458, -0x6d94),
    InitOp::Word(0x004a645c, 0x00000000),
    InitOp::Pool(0x004a6464, -0x6d90),
    InitOp::Pool(0x004a6468, -0x6d8c),
    InitOp::Word(0x004a6470, 0x3f800000), // 1.0f
    InitOp::Word(0x004a647c, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6480, 0x3f800000), // 1.0f
    InitOp::Word(0x004a648c, 0x00000000),
    InitOp::Word(0x004a6490, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6498, -0x6d88),
    InitOp::Word(0x004a64a0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64ac, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64b0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64bc, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64c0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64cc, 0x00000000),
    InitOp::Word(0x004a64d0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6474, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6478, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6484, 0x00000000),
    InitOp::Word(0x004a6488, 0x00000000),
    InitOp::Pool(0x004a6494, -0x6d98),
    InitOp::Word(0x004a64a4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64a8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64b4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64b8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64c4, 0x00000000),
    InitOp::Word(0x004a64c8, 0x00000000),
    InitOp::Word(0x004a64d4, 0x00000000),
    InitOp::Word(0x004a64d8, 0x00000000),
    InitOp::Word(0x004a64dc, 0x00000000),
    InitOp::Word(0x004a651c, 0x3f000000), // 0.5f
    InitOp::Pool(0x004a652c, -0x6d84),
    InitOp::Pool(0x004a6540, -0x6d80),
    InitOp::Word(0x004a64e0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64ec, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64f0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64fc, 0x3f000000), // 0.5f
    InitOp::Word(0x004a6500, 0x3f800000), // 1.0f
    InitOp::Word(0x004a650c, 0x3f000000), // 0.5f
    InitOp::Word(0x004a6510, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6520, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6524, -0x6d7c),
    InitOp::Pool(0x004a6528, -0x6d78),
    InitOp::Word(0x004a6530, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6538, -0x6d74),
    InitOp::Word(0x004a653c, 0x00000000),
    InitOp::Pool(0x004a6544, -0x6d70),
    InitOp::Pool(0x004a6548, -0x6d6c),
    InitOp::Word(0x004a654c, 0x00000000),
    InitOp::Word(0x004a6550, 0x3f800000), // 1.0f
    InitOp::Word(0x004a655c, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6560, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64e4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64e8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a64f4, 0x3f000000), // 0.5f
    InitOp::Word(0x004a64f8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6504, 0x3f000000), // 0.5f
    InitOp::Word(0x004a6508, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6514, 0x3f000000), // 0.5f
    InitOp::Word(0x004a6518, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6534, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6554, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6558, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6564, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a658c, -0x6d68),
    InitOp::Pool(0x004a65ac, -0x6d64),
    InitOp::Pool(0x004a6568, -0x6d60),
    InitOp::Word(0x004a656c, 0x00000000),
    InitOp::Word(0x004a6570, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6574, -0x6d5c),
    InitOp::Pool(0x004a6578, -0x6d58),
    InitOp::Word(0x004a657c, 0x00000000),
    InitOp::Word(0x004a6580, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6584, -0x6d54),
    InitOp::Pool(0x004a6588, -0x6d50),
    InitOp::Word(0x004a6590, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6598, -0x6d4c),
    InitOp::Word(0x004a659c, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65a0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a65a4, -0x6d48),
    InitOp::Word(0x004a65b0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65bc, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65c0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65cc, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65d0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a65d4, -0x6d40),
    InitOp::Pool(0x004a65d8, -0x6d44),
    InitOp::Word(0x004a65dc, 0x00000000),
    InitOp::Word(0x004a65e0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6594, -0x6d3c),
    InitOp::Word(0x004a65a8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65b4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65b8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65c4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65c8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65e4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65e8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65ec, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6620, -0x6d38),
    InitOp::Pool(0x004a663c, -0x6d34),
    InitOp::Pool(0x004a664c, -0x6d30),
    InitOp::Pool(0x004a666c, -0x6d2c),
    InitOp::Word(0x004a65f0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a65f4, -0x6d28),
    InitOp::Word(0x004a65fc, 0x00000000),
    InitOp::Word(0x004a6600, 0x3f800000), // 1.0f
    InitOp::Word(0x004a660c, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6610, 0x3f800000), // 1.0f
    InitOp::Word(0x004a661c, 0x00000000),
    InitOp::Word(0x004a662c, 0x00000000),
    InitOp::Word(0x004a6630, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6634, -0x6d24),
    InitOp::Pool(0x004a6638, -0x6d20),
    InitOp::Word(0x004a6640, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6644, -0x6d1c),
    InitOp::Word(0x004a6650, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6658, -0x6d18),
    InitOp::Word(0x004a665c, 0x00000000),
    InitOp::Word(0x004a6660, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6664, -0x6d14),
    InitOp::Word(0x004a6670, 0x3f800000), // 1.0f
    InitOp::Word(0x004a65f8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6604, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6608, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6614, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6618, 0x00000000),
    InitOp::Word(0x004a6624, 0x00000000),
    InitOp::Word(0x004a6628, 0x00000000),
    InitOp::Word(0x004a6648, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6654, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6668, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6674, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a668c, -0x6d3c),
    InitOp::Pool(0x004a66cc, -0x6d10),
    InitOp::Pool(0x004a66dc, -0x6d0c),
    InitOp::Word(0x004a667c, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6680, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6690, 0x3f800000), // 1.0f
    InitOp::Word(0x004a669c, 0x00000000),
    InitOp::Word(0x004a66a0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66ac, 0x00000000),
    InitOp::Word(0x004a66b0, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66bc, 0x00000000),
    InitOp::Word(0x004a66c0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a66c4, -0x6d08),
    InitOp::Word(0x004a66d0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a66d8, -0x6d04),
    InitOp::Word(0x004a66e0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a66e8, -0x6d00),
    InitOp::Word(0x004a66ec, 0x00000000),
    InitOp::Word(0x004a66f0, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a66f4, -0x6cfc),
    InitOp::Pool(0x004a66f8, -0x6cf8),
    InitOp::Word(0x004a6678, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6688, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6684, -0x6d3c),
    InitOp::Word(0x004a6694, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6698, 0x00000000),
    InitOp::Word(0x004a66a4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66a8, 0x00000000),
    InitOp::Word(0x004a66b4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66b8, 0x00000000),
    InitOp::Word(0x004a66c8, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66d4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66e4, 0x3f800000), // 1.0f
    InitOp::Word(0x004a66fc, 0x00000000),
    InitOp::ByteGp(0x1bc0, 0xff),
    InitOp::Pool(0x004a671c, -0x6cf4),
    InitOp::Pool(0x004a672c, -0x6cf0),
    InitOp::Word(0x004a6700, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6704, -0x6cec),
    InitOp::Pool(0x004a6708, -0x6ce8),
    InitOp::Word(0x004a670c, 0x00000000),
    InitOp::Word(0x004a6710, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6714, -0x6ce4),
    InitOp::Pool(0x004a6718, -0x6ce0),
    InitOp::Word(0x004a6720, 0x3f800000), // 1.0f
    InitOp::Pool(0x004a6724, -0x6cdc),
    InitOp::Pool(0x004a6728, -0x6cd8),
    InitOp::Word(0x004a6730, 0x3f800000), // 1.0f
    InitOp::Word(0x004a673c, 0x00000000),
    InitOp::Word(0x004a6740, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6744, 0x3f800000), // 1.0f
    InitOp::Word(0x004a674c, 0x00000000),
    InitOp::WordGp(0x1bc0, 0xffffffff),
    InitOp::Word(0x004a6738, 0x3f800000), // 1.0f
    InitOp::Word(0x004a6734, 0x00000000),
    InitOp::Word(0x004a6748, 0x00000000),
];

fn apply_init_ops(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    for op in INIT_OPS {
        match *op {
            InitOp::Pool(dst, off) => {
                let v = rd32(c, gp.wrapping_add(off as u32));
                wr32(c, dst, v);
            }
            InitOp::Word(dst, v) => wr32(c, dst, v),
            InitOp::ByteGp(off, v) => c.bus.write8(gp.wrapping_add(off as u32), v),
            InitOp::WordGp(off, v) => wr32(c, gp.wrapping_add(off as u32), v),
        }
    }
}

/// The `0x20c`+1 halfword pairs `(0xffff, 0)` at `base + 0x290` and the zero count word at
/// `base + 0x288` that the old loop writes for each `0xf88`-byte sub-block. The old loop's
/// counter starts at `0x20c` and is decremented before comparing with `-1`, so it runs `0x20d`
/// times.
fn fill_block(c: &mut Cpu, base: u32) {
    let mut at = base.wrapping_add(BLOCK_TABLE);
    let mut n: i32 = BLOCK_ENTRIES;
    loop {
        c.bus.write16(at, 0xffff);
        c.bus.write16(at.wrapping_add(2), 0);
        n -= 1;
        at = at.wrapping_add(4);
        if n == -1 {
            break;
        }
    }
    wr32(c, base.wrapping_add(BLOCK_COUNT), 0);
}

/// Fill the three character-profile regions (`3 × 10` sub-blocks of `0xf88` bytes) at
/// `0x4a6ca8`, `0x4b07f8`, `0x4ba348`.
fn fill_profiles(c: &mut Cpu) {
    let mut profile = PROFILES_BASE;
    for _ in 0..PROFILE_BLOCKS {
        let mut base = profile;
        for _ in 0..SUB_BLOCKS {
            fill_block(c, base);
            base = base.wrapping_add(SUB_BLOCK_STRIDE);
        }
        profile = profile.wrapping_add(PROFILE_STRIDE);
    }
}

/// The option-index table at `gp + 0x1be0..0x1c50`: the old body wrote the low byte of each
/// entry, read it back and stored `(index << 8) | value` at the same address, then the tail
/// entries `0xb..0xd`. Only the final word values remain observable (no call intervenes).
fn write_option_index_table(c: &mut Cpu, gp: u32) {
    const TABLE: &[(u32, u32)] = &[
        (0x1be0, 0),
        (0x1be8, 1),
        (0x1bf0, 2),
        (0x1bf8, 3),
        (0x1c00, 4),
        (0x1c08, 5),
        (0x1c10, 6),
        (0x1c18, 7),
        (0x1c20, 8),
        (0x1c28, 9),
        (0x1c30, 10),
    ];
    const TAIL: &[(u32, u32)] = &[(0x1c38, 11), (0x1c40, 12), (0x1c48, 13)];
    for &(off, v) in TABLE {
        c.bus.write8(gp.wrapping_add(off), v as u8);
    }
    for &(off, v) in TABLE {
        wr32(c, gp.wrapping_add(off), (v << 8) | v);
    }
    wr32(c, gp.wrapping_add(0x1bdc), 0);
    wr32(c, gp.wrapping_add(0x1bd8), 0);
    for &(off, v) in TAIL {
        c.bus.write8(gp.wrapping_add(off), v as u8);
    }
    for &(off, v) in TAIL {
        wr32(c, gp.wrapping_add(off), (v << 8) | v);
    }
}

fn be_static_init_init(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    apply_init_ops(c);

    // The old body's first call sees `f12`/`f13` loaded from the literal pool.
    c.f[12] = rd32(c, gp.wrapping_sub(F12_POOL_OFF));
    c.f[13] = rd32(c, gp.wrapping_sub(F13_POOL_OFF));
    gcall(
        c,
        BE_STATIC_INIT_CTOR,
        [gp.wrapping_add(GLOBAL_STRING_GP_OFF), INIT_STRING_LITERAL],
    )?;
    gcall(c, BOLTS_INIT_DB, [BOLTS_DB])?;

    fill_profiles(c);

    gcall(c, REWARDS_FILE_CTOR, [REWARDS_FILE])?;
    gcall(c, REWARD_INT_NEW_REWARDS_CTOR, [REWARD_INT_NEW_REWARDS])?;
    gcall(c, BE_CLEAR_OPTION_STATE, [])?;

    write_option_index_table(c, gp);
    fill_block(c, EXTRA_BLOCK);
    Ok(())
}

fn be_static_init_destroy_path(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    gcall(
        c,
        BE_CHAR_PROFILE_DTOR,
        [OPTION_TABLE_CALL_OBJ, PROFILE_DTOR_FLAGS],
    )?;
    gcall(c, REWARDS_FILE_DTOR, [REWARDS_FILE, PROFILE_DTOR_FLAGS])?;

    // The old body walks the three profiles backwards from 0x4ba348 down to 0x4a6ca8 in
    // 0x9b50-byte steps; each profile's ten 0xf88-byte sub-blocks are destroyed from the top
    // sub-block down to the profile itself.
    let mut profile = 0x004c_3e98u32.wrapping_sub(PROFILE_STRIDE); // 0x4ba348
    let last = PROFILES_BASE;
    loop {
        let mut block = profile
            .wrapping_add(PROFILE_STRIDE)
            .wrapping_sub(SUB_BLOCK_STRIDE);
        loop {
            gcall(c, BE_CHAR_PROFILE_DTOR, [block, 0])?;
            if profile == block {
                break;
            }
            block = block.wrapping_sub(SUB_BLOCK_STRIDE);
        }
        let done = profile == last;
        profile = profile.wrapping_sub(PROFILE_STRIDE);
        if done {
            break;
        }
    }

    gcall(c, BOLTS_DESTROY_DB, [BOLTS_DB, PROFILE_DTOR_FLAGS])?;
    gcall(
        c,
        BE_STATIC_INIT_DTOR,
        [gp.wrapping_add(GLOBAL_STRING_GP_OFF), PROFILE_DTOR_FLAGS],
    )?;
    Ok(())
}

/// `void BE_StaticInitDestroy(int init, int priority)` (0x15b028): when `priority == 0xffff`
/// (whole 64-bit), `init != 0` (whole 64-bit) fills the back end's static tables and constructs
/// its globals; `init == 0` destroys the profile blocks and the bolt and name-string singletons.
pub fn be_static_init_destroy(c: &mut Cpu, init: u64, priority: u64) -> R<()> {
    if priority != INIT_PRIORITY {
        return Ok(());
    }
    if init == 0 {
        be_static_init_destroy_path(c)
    } else {
        be_static_init_init(c)
    }
}

// --- Global-string wrappers. -------------------------------------------------------------------

/// `void BE_AssignGlobalString1bc8(const char* str)` (0x15bc10): assign `str` (the incoming
/// whole 64-bit `a1` lane) to the global `cBXString` at `gp + 0x1bc8`.
pub fn be_assign_global_string_1bc8(c: &mut Cpu, str_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let global = sx(gp.wrapping_add(GLOBAL_STRING_GP_OFF)) as u64;
    call_lanes(c, C_BX_STRING_ASSIGN_CSTR, global, str_full, 0, 0)?;
    Ok(())
}

/// `cBXString* BE_CopyGlobalString1bc8(cBXString* dst)` (0x15bc30): copy the global string at
/// `gp + 0x1bc8` into `dst` and return `dst` (the whole 64-bit `a0` lane).
pub fn be_copy_global_string_1bc8(c: &mut Cpu, dst_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let global = sx(gp.wrapping_add(GLOBAL_STRING_GP_OFF)) as u64;
    call_lanes(c, C_BX_STRING_COPY, dst_full, global, 0, 0)?;
    Ok(dst_full)
}

/// `void BE_SetNameEntry535617(int index, const char* name)` (0x15c188): copy `name` (whole
/// 64-bit `a2` lane, moved to `a1`) into the `index`-th `0x40`-byte entry at
/// `0x530000 + 0x5617`.
pub fn be_set_name_entry_535617(c: &mut Cpu, index: u32, name_full: u64) -> R<()> {
    let dest = sx(0x0053_5617u32.wrapping_add(index.wrapping_shl(6))) as u64;
    call_lanes(c, STRCPY, dest, name_full, 0, 0)?;
    Ok(())
}

/// `void BE_SetString534d48(const char* name)` (0x15c338): `strcpy(0x534d48, name)` with the
/// incoming whole 64-bit `a1` lane.
pub fn be_set_string_534d48(c: &mut Cpu, name_full: u64) -> R<()> {
    let dest = sx(0x0053_4d48) as u64;
    call_lanes(c, STRCPY, dest, name_full, 0, 0)?;
    Ok(())
}

/// `void BE_SetString534dc0(const char* name)` (0x15c368): `strcpy(0x534dc0, name)`.
pub fn be_set_string_534dc0(c: &mut Cpu, name_full: u64) -> R<()> {
    let dest = sx(0x0053_4dc0) as u64;
    call_lanes(c, STRCPY, dest, name_full, 0, 0)?;
    Ok(())
}

/// `void BE_SetString534e38(const char* name)` (0x15c398): `strcpy(0x534e38, name)`.
pub fn be_set_string_534e38(c: &mut Cpu, name_full: u64) -> R<()> {
    let dest = sx(0x0053_4e38) as u64;
    call_lanes(c, STRCPY, dest, name_full, 0, 0)?;
    Ok(())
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

fn a_be_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_static_init_destroy(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_be_assign_global_string_1bc8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_assign_global_string_1bc8(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_be_copy_global_string_1bc8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_copy_global_string_1bc8(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_be_set_name_entry_535617(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_set_name_entry_535617(c, arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_be_set_string_534d48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_set_string_534d48(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_be_set_string_534dc0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_set_string_534dc0(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_be_set_string_534e38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_set_string_534e38(c, arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_b028,
        a_be_static_init_destroy,
        "BE_StaticInitDestroy",
    ),
    (
        0x0015_bc10,
        a_be_assign_global_string_1bc8,
        "BE_AssignGlobalString1bc8",
    ),
    (
        0x0015_bc30,
        a_be_copy_global_string_1bc8,
        "BE_CopyGlobalString1bc8",
    ),
    (
        0x0015_c188,
        a_be_set_name_entry_535617,
        "BE_SetNameEntry535617",
    ),
    (0x0015_c338, a_be_set_string_534d48, "BE_SetString534d48"),
    (0x0015_c368, a_be_set_string_534dc0, "BE_SetString534dc0"),
    (0x0015_c398, a_be_set_string_534e38, "BE_SetString534e38"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `bedbreward_2`).
    const GATE: u32 = DATA + 0x3030;
    const MAGIC: u32 = 0x5e23_0004;

    // This module's private fixture range: DATA + 0x7c0000 .. DATA + 0x800000.
    const RESULT: u32 = DATA + 0x7c_0000;
    const STR: u32 = DATA + 0x7c_0100;
    // The static-table range the old init body fills (seeded by the fixture).
    const INIT_TABLES_BASE: u32 = 0x004a_63d0;
    const INIT_TABLES_LEN: u32 = 0x004a_6750 - 0x004a_63d0;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    macro_rules! callee_fake {
        ($name:ident, $generated:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    callee_fake!(fake_assign_cstr, ssx3_ee::s10::f_003184e8__generated);
    callee_fake!(fake_bx_copy, ssx3_ee::s10::f_00317fe8__generated);
    callee_fake!(fake_strcpy, ssx3_ee::s15::f_004166f4__generated);
    callee_fake!(fake_bx_ctor, ssx3_ee::s10::f_003182d8__generated);
    callee_fake!(fake_bolts_init, ssx3_ee::s01::f_0014c620__generated);
    callee_fake!(fake_rewards_ctor, ssx3_ee::s01::f_0015a778__generated);
    callee_fake!(fake_rewards_new_ctor, ssx3_ee::s01::f_0015a488__generated);
    callee_fake!(fake_clear_option, ssx3_ee::s01::f_0015c228__generated);
    callee_fake!(fake_profile_dtor, ssx3_ee::s01::f_00151368__generated);
    callee_fake!(fake_rewards_dtor, ssx3_ee::s01::f_0015a7d0__generated);
    callee_fake!(fake_bolts_destroy, ssx3_ee::s01::f_0014c658__generated);
    callee_fake!(fake_bx_dtor, ssx3_ee::s10::f_00318260__generated);

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003184E8),
            fake_assign_cstr,
            prev_cell(fake_assign_cstr),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317FE8),
            fake_bx_copy,
            prev_cell(fake_bx_copy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
            fake_strcpy,
            prev_cell(fake_strcpy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003182D8),
            fake_bx_ctor,
            prev_cell(fake_bx_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014C620),
            fake_bolts_init,
            prev_cell(fake_bolts_init),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A778),
            fake_rewards_ctor,
            prev_cell(fake_rewards_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A488),
            fake_rewards_new_ctor,
            prev_cell(fake_rewards_new_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015C228),
            fake_clear_option,
            prev_cell(fake_clear_option),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151368),
            fake_profile_dtor,
            prev_cell(fake_profile_dtor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A7D0),
            fake_rewards_dtor,
            prev_cell(fake_rewards_dtor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014C658),
            fake_bolts_destroy,
            prev_cell(fake_bolts_destroy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
            fake_bx_dtor,
            prev_cell(fake_bx_dtor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        c.bus.write8(STR, b's');
        c.bus.write8(STR + 1, b's');
        c.bus.write8(STR + 2, b'x');
        c.bus.write8(STR + 3, 0);
        r
    }

    fn high_full64(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => sx(STR) as u64,
            2 => 0xdead_beef_0000_0000u64 | STR as u64,
            _ => full64(r),
        }
    }

    fn fill_words(c: &mut Cpu, r: &mut Rng, base: u32, len: u32) {
        let mut at = base;
        while at < base + len {
            c.bus.write32(at, r.next_u32());
            at = at.wrapping_add(4);
        }
    }

    // --- BE_StaticInitDestroy. ----------------------------------------------------------------
    // Branches: priority != 0xffff (early return, including whole-64-bit 0xdeadbeef0000ffff),
    // priority == 0xffff with init == 0 (destroy path: two initial dtors, three profiles × ten
    // sub-blocks × ten dtor calls = 30, Bolts destroy and global-string dtor) and init != 0
    // (init path: 225 table/pool stores, profiles `3 × 10 × 525` halfword pairs, option-index
    // table, 5 calls, extra block `525` pairs); whole-64-bit init with only high bits set.
    #[test]
    fn be_static_init_destroy_boundary() {
        const ENTRY: u32 = 0x0015_b028;
        fakes::boundary(
            ssx3_ee::s01::f_0015b028__generated,
            a_be_static_init_destroy,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for &op in INIT_OPS {
                    if let InitOp::Pool(_, off) = op {
                        let at = GAME_GP.wrapping_add(off as u32);
                        c.bus.write32(at, r.next_u32());
                    }
                }
                fill_words(c, &mut r, INIT_TABLES_BASE, INIT_TABLES_LEN);
                fill_words(c, &mut r, GAME_GP.wrapping_add(0x1bc0), 0x90);
                fill_words(c, &mut r, EXTRA_BLOCK.wrapping_add(0x284), 0x84c);
                let (init, priority) = match seed % 4 {
                    3 => (
                        full64(&mut r) | 1,
                        if seed % 8 == 7 {
                            0xdead_beef_0000_ffff
                        } else {
                            0xfffe
                        },
                    ),
                    2 => (0, 0xffff),
                    _ => (
                        if seed % 8 == 1 {
                            1u64 << 32
                        } else {
                            1 + (r.next_u32() as u64 & 0xff)
                        },
                        0xffff,
                    ),
                };
                c.g[A0][0] = init;
                c.g[A1][0] = priority;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- Global-string wrappers. ----------------------------------------------------------------

    // The string lane is forwarded whole 64-bit: 0, a fixture pointer, high-garbage low-pointer,
    // and random full 64-bit values; the destination/caller registers are random.
    #[test]
    fn be_assign_global_string_1bc8_boundary() {
        const ENTRY: u32 = 0x0015_bc10;
        fakes::boundary(
            ssx3_ee::s01::f_0015bc10__generated,
            a_be_assign_global_string_1bc8,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_full64(&mut r, seed);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    fn old_copy_global_string(c: &mut Cpu) {
        ssx3_ee::s01::f_0015bc30__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_copy_global_string(c: &mut Cpu) {
        a_be_copy_global_string_1bc8(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // The copied destination is returned whole 64-bit (0, fixture pointer, high-garbage
    // low-pointer, random full 64-bit), and incoming `a0` is forwarded whole to the callee.
    #[test]
    fn be_copy_global_string_1bc8_boundary() {
        const ENTRY: u32 = 0x0015_bc30;
        fakes::boundary(
            old_copy_global_string,
            new_copy_global_string,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = high_full64(&mut r, seed);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // The index lane is used low-32 (`idx << 6`, wrapping), the name lane is forwarded whole
    // 64-bit from `a2` to `a1`; `a0`/`a3` are random.
    #[test]
    fn be_set_name_entry_535617_boundary() {
        const ENTRY: u32 = 0x0015_c188;
        fakes::boundary(
            ssx3_ee::s01::f_0015c188__generated,
            a_be_set_name_entry_535617,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = match seed % 4 {
                    0 => 0xdead_beef_0000_0000u64 | ((r.next_u32() as u64) & 0x3f),
                    1 => full64(&mut r),
                    _ => (r.next_u32() as u64) & 0x7f,
                };
                c.g[A2][0] = high_full64(&mut r, seed);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    macro_rules! string_wrapper_test {
        ($name:ident, $old:expr, $new:expr, $entry:expr) => {
            #[test]
            fn $name() {
                fakes::boundary($old, $new, 32, &|c, seed| {
                    let mut r = prepare(c, seed, $entry);
                    c.g[A0][0] = full64(&mut r);
                    c.g[A1][0] = high_full64(&mut r, seed);
                    c.g[A2][0] = full64(&mut r);
                    c.g[A3][0] = full64(&mut r);
                });
            }
        };
    }

    string_wrapper_test!(
        be_set_string_534d48_boundary,
        ssx3_ee::s01::f_0015c338__generated,
        a_be_set_string_534d48,
        0x0015_c338
    );
    string_wrapper_test!(
        be_set_string_534dc0_boundary,
        ssx3_ee::s01::f_0015c368__generated,
        a_be_set_string_534dc0,
        0x0015_c368
    );
    string_wrapper_test!(
        be_set_string_534e38_boundary,
        ssx3_ee::s01::f_0015c398__generated,
        a_be_set_string_534e38,
        0x0015_c398
    );
}

//! `quadtree_5` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-5`): the surface-property cache default initializer.
//!
//! `SurfPropCache_InitDefaults` fills 19 `0xb0`-byte surface-property rows in guest RAM: a
//! default scalar/curve pass over all rows (with the original event check at the loop back
//! edge), then the tuned scalar fields of every row, then one `EA_MemCopy` of the tuned
//! `0x20`-byte curve per row in the original copy order (`row 18` after `row 7`). The scalar
//! constants are the `.lit4` pool values embedded from the ELF image; the curve source
//! pointers are guest state read from the `gp + 0x7b4` table just before each copy call.
//!
//! The calls stay `gcall` calls by address (`EA_MemCopy`, 0x003e6574) so the call log matches
//! the generated body; row field writes use named offsets. Not reproduced on purpose: cycle
//! charges, the guest stack frame and its saved `s0`/`ra`/`f20`..`f31` registers, the stack
//! scratch the curve qword stores passed through, the other compiled-code register leftovers,
//! and register snapshots at event back edges (native code charges no cycles; the 60 Hz fixture
//! never makes an event due). The two leftover float call lanes the oracle compares, `f12` and
//! `f13`, are set to the tuned tail's constants before the copy calls. Kernel services: none.

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions, data and constants. ------------------------------------------------------

/// `EA_MemCopy` (0x003e6574), still called through the function table.
const EA_MEM_COPY: u32 = 0x003e_6574;
/// The row loop's back-edge head (`l_2c2fa0`).
const LOOP_HEAD: u32 = 0x002c_2fa0;
/// `SurfPropCache` row stride and curve offset.
const ROW_SIZE: u32 = 0xb0;
const CURVE: u32 = 0x90;
const ROWS: u32 = 19;
const CURVE_BYTES: u32 = 0x20;
/// The `gp`-relative table of 19 tuned-curve source pointers.
const SOURCE_TABLE_GP: u32 = 0x7b4;
/// The order the rows' curves are copied in (row 18 comes after row 7).
const COPY_ORDER: [u32; 19] = [
    0, 1, 2, 3, 4, 5, 6, 7, 18, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17,
];
/// The compiled body's leftover `f12`/`f13` at every `EA_MemCopy` call site.
const COPY_F12_BITS: u32 = 0x424f_6683;
const COPY_F13_BITS: u32 = 0x425c_5da6;

/// `SurfProp` row scalar fields, named after the C++ field names (row-relative byte offsets).
const F00: u32 = 0x00;
const F04: u32 = 0x04;
const F08: u32 = 0x08;
const F0C: u32 = 0x0c;
const F10: u32 = 0x10;
const F14: u32 = 0x14;
const F18: u32 = 0x18;
const F1C: u32 = 0x1c;
const F20: u32 = 0x20;
const F24: u32 = 0x24;
const F28: u32 = 0x28;
const F2C: u32 = 0x2c;
const F30: u32 = 0x30;
const F34: u32 = 0x34;
const F38: u32 = 0x38;
const F3C: u32 = 0x3c;
const F40: u32 = 0x40;
const F44: u32 = 0x44;
const F48: u32 = 0x48;
const F4C: u32 = 0x4c;
const F50: u32 = 0x50;
const F54: u32 = 0x54;
const F58: u32 = 0x58;
const F5C: u32 = 0x5c;
const F60: u32 = 0x60;
const F64: u32 = 0x64;
const F68: u32 = 0x68;
const F6C: u32 = 0x6c;
const F70: u32 = 0x70;
const F74: u32 = 0x74;
const F78: u32 = 0x78;
const F7C: u32 = 0x7c;
const F80: u32 = 0x80;
const F84: u32 = 0x84;
const F88: u32 = 0x88;
const F8C: u32 = 0x8c;

const ROW_FIELDS: [u32; 36] = [
    F00, F04, F08, F0C, F10, F14, F18, F1C, F20, F24, F28, F2C, F30, F34, F38, F3C, F40, F44, F48,
    F4C, F50, F54, F58, F5C, F60, F64, F68, F6C, F70, F74, F78, F7C, F80, F84, F88, F8C,
];

/// Fields every row gets in the 19-row loop, `f00`..`f8c` (raw IEEE-754/int word bits).
const ROW_DEFAULTS: [u32; 36] = [
    0x4475_0000,
    0x0000_0000,
    0x3f80_0000,
    0x4269_3333,
    0x41a0_0000,
    0x4120_0000,
    0x41a0_0000,
    0x41f0_0000,
    0x4252_0000,
    0x400c_cccd,
    0x3f8c_cccd,
    0x3dcc_cccd,
    0x3f80_0000,
    0x41d8_0000,
    0x41a0_0000,
    0x3f80_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x3f80_0000,
    0x0000_0000,
    0x4234_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0001,
    0x3f8c_cccd,
    0x3f8c_cccd,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
];

/// The four default curve points `(x, y)` written after each row's scalar defaults.
const CURVE_DEFAULTS: [(u32, u32); 4] = [
    (0x0000_0000, 0x3b83_126f),
    (0x4220_0000, 0x3c8b_4396),
    (0x42a0_0000, 0x3d23_d70a),
    (0x42f0_0000, 0x3d8f_5c29),
];

/// Tuned scalar fields of all 19 rows, in row-major order (raw word bits). The old body writes
/// these same 36 fields per row in one straight-line block before any call.
const TUNED_ROWS: [[u32; 36]; 19] = [
    [
        0x44a2_9b36,
        0x0000_0000,
        0x405f_f983,
        0x4234_029e,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424c_010e,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3f00_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0001,
        0x4000_0000,
        0x0000_0001,
        0x0000_0000,
        0x3e19_999a,
        0x0000_0000,
        0x3f80_0000,
        0x3dcc_cccd,
        0x0000_0001,
        0x3fe6_6666,
        0x4019_999a,
        0x0000_0000,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3fff_ffe3,
        0x4248_0120,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3f47_ae14,
        0x0000_0001,
        0x4234_0000,
        0x0000_0001,
        0x4040_0000,
        0x0000_0001,
        0x0000_0000,
        0x3e4c_cccd,
        0x0000_0000,
        0x3f8c_cccd,
        0x3ea3_d70a,
        0x0000_0001,
        0x3f99_999a,
        0x3fa6_6666,
        0x0000_0000,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x448f_e9f9,
        0xbf80_0000,
        0x408f_ffe6,
        0x421f_fdb1,
        0x41f0_466a,
        0x41a0_5dc9,
        0x4248_0384,
        0x4013_31d4,
        0x4221_fd00,
        0x3f00_006b,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f24_947a,
        0x44b8_52a6,
        0x0000_0000,
        0x3f80_0000,
        0x3f80_0000,
        0x0000_0001,
        0x4234_0000,
        0x0000_0001,
        0x4080_0000,
        0x0000_0001,
        0x0000_0001,
        0x3e4c_cccd,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0001,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x4479_c8a9,
        0xbf80_0000,
        0x4060_0900,
        0x4234_0010,
        0x4220_4d17,
        0x41ec_985d,
        0x426f_f563,
        0x4013_7a4f,
        0x41ef_f8ed,
        0x3f00_01bc,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f01_3fc8,
        0x44b4_acbe,
        0x0000_0000,
        0x3f80_0000,
        0x3f86_6666,
        0x0000_0001,
        0x4234_0000,
        0x0000_0001,
        0x40a0_0000,
        0x0000_0001,
        0x0000_0001,
        0x3e4c_cccd,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0001,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x44a8_ddeb,
        0x3f80_0000,
        0x3fc0_0c99,
        0x41ef_fe3d,
        0x4000_96cb,
        0x3f00_0000,
        0x400b_f43b,
        0x4081_ad5b,
        0x4280_0c3b,
        0x4040_07a4,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x4212_8217,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f00_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3f80_0504,
        0x425c_5da6,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f00_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3f80_0504,
        0x425c_5da6,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f40_0000,
        0x3ecc_cccd,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
    ],
    [
        0x44a2_6bf0,
        0x0000_0000,
        0x3deb_8519,
        0x416e_d078,
        0x4003_9eb4,
        0x3f00_0000,
        0x3fc2_60b2,
        0x41f0_0000,
        0x4270_28bb,
        0x3f00_998f,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3e4c_cccd,
        0x3f80_0000,
        0x3f80_0000,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0001,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3f80_0504,
        0x425c_5da6,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f19_999a,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0001,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3f80_0504,
        0x425c_5da6,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3f80_0504,
        0x425c_5da6,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0001,
    ],
    [
        0x44a8_ddeb,
        0x3f80_0000,
        0x3fc0_0c99,
        0x41ef_fe3d,
        0x4000_96cb,
        0x3f00_0000,
        0x400b_f43b,
        0x4081_ad5b,
        0x4280_0c3b,
        0x4040_07a4,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x4212_8217,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f00_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x44a2_9b36,
        0x0000_0000,
        0x3f80_0504,
        0x425c_5da6,
        0x402f_7d8d,
        0x3f00_0000,
        0x4020_445b,
        0x40a0_2f29,
        0x424f_6683,
        0x4000_1376,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
    ],
    [
        0x4479_7eb7,
        0xbf80_0000,
        0x404a_1f65,
        0x4252_06ff,
        0x4196_e1d7,
        0x41ea_3378,
        0x426f_16e6,
        0x403e_6007,
        0x4210_a87c,
        0x3c44_9ba6,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3f86_6666,
        0x0000_0001,
        0x4234_0000,
        0x0000_0001,
        0x40a0_0000,
        0x0000_0001,
        0x0000_0001,
        0x3e4c_cccd,
        0x0000_0000,
        0x3f80_0000,
        0x3ecc_cccd,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0001,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x4475_0000,
        0x0000_0000,
        0x3f80_0000,
        0x4269_3333,
        0x41a0_0000,
        0x4120_0000,
        0x41a0_0000,
        0x41f0_0000,
        0x4252_0000,
        0x400c_cccd,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3ecc_cccd,
        0x3f80_0000,
        0x0000_0000,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0001,
        0x0000_0000,
    ],
    [
        0x4475_0000,
        0x0000_0000,
        0x3f80_0000,
        0x4269_3333,
        0x41a0_0000,
        0x4120_0000,
        0x41a0_0000,
        0x41f0_0000,
        0x4252_0000,
        0x400c_cccd,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3f80_0000,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
    ],
    [
        0x4475_0000,
        0x0000_0000,
        0x3f80_0000,
        0x4269_3333,
        0x41a0_0000,
        0x4120_0000,
        0x41a0_0000,
        0x41f0_0000,
        0x4252_0000,
        0x400c_cccd,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3e4c_cccd,
        0x3f80_0000,
        0x3f80_0000,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0001,
    ],
    [
        0x4475_0000,
        0x0000_0000,
        0x3f80_0000,
        0x4269_3333,
        0x41a0_0000,
        0x4120_0000,
        0x41a0_0000,
        0x41f0_0000,
        0x4252_0000,
        0x400c_cccd,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x3f80_0000,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0001,
    ],
    [
        0x4475_0000,
        0x0000_0000,
        0x3f80_0000,
        0x4269_3333,
        0x41a0_0000,
        0x4120_0000,
        0x41a0_0000,
        0x41f0_0000,
        0x4252_0000,
        0x400c_cccd,
        0x3f8c_cccd,
        0x3dcc_cccd,
        0x3f80_0000,
        0x41d8_0000,
        0x41a0_0000,
        0x3f80_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3f80_0000,
        0x0000_0000,
        0x4234_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x0000_0000,
        0x3e4c_cccd,
        0x3f80_0000,
        0x3f80_0000,
        0x0000_0001,
        0x3f8c_cccd,
        0x3f8c_cccd,
        0x0000_0000,
        0x0000_0000,
        0x0000_0001,
    ],
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- SurfPropCache_InitDefaults (0x2c2f18). ----------------------------------------------------

/// `void SurfPropCache_InitDefaults(SurfPropCache* self)` (0x2c2f18): fill the 19
/// surface-property rows with the default scalars and 4-point curves, overwrite every row's
/// scalars with the tuned values, then copy each row's tuned `0x20`-byte curve from the
/// `gp + 0x7b4` source table in the original row order. The loop checks for a due event at
/// its back edge (`0x2c2fa0`) after each of the first 18 rows; calls to `EA_MemCopy` stay by
/// address and propagate an unwind.
pub fn surf_prop_cache_init_defaults(c: &mut Cpu, this: u32) -> R<()> {
    for row in 0..ROWS {
        let base = this.wrapping_add(row * ROW_SIZE);
        for (&field, &bits) in ROW_FIELDS.iter().zip(ROW_DEFAULTS.iter()) {
            wr32(c, base.wrapping_add(field), bits);
        }
        for (k, &(x, y)) in CURVE_DEFAULTS.iter().enumerate() {
            let at = base.wrapping_add(CURVE + 8 * k as u32);
            wr32(c, at, x);
            wr32(c, at.wrapping_add(4), y);
        }
        if row + 1 < ROWS {
            if event_due(c) {
                deliver_event_here(c, LOOP_HEAD);
            }
        }
    }
    for (row, values) in TUNED_ROWS.iter().enumerate() {
        let base = this.wrapping_add(row as u32 * ROW_SIZE);
        for (&field, &bits) in ROW_FIELDS.iter().zip(values.iter()) {
            wr32(c, base.wrapping_add(field), bits);
        }
    }
    // The generated body's leftover float-argument lanes at each copy call.
    c.f[12] = COPY_F12_BITS;
    c.f[13] = COPY_F13_BITS;
    for (k, &row) in COPY_ORDER.iter().enumerate() {
        let gp = c.g[GP][0] as u32;
        let src = c.lw(gp.wrapping_add(SOURCE_TABLE_GP + 8 * k as u32)) as u32;
        let dst = this.wrapping_add(CURVE + ROW_SIZE * row);
        let _ = gcall(c, EA_MEM_COPY, [dst, src, CURVE_BYTES])?;
    }
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_surf_prop_cache_init_defaults(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = surf_prop_cache_init_defaults(c, this);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002c_2f18,
    a_surf_prop_cache_init_defaults,
    "SurfPropCache_InitDefaults",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, GP, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_5`).
    const GATE: u32 = DATA + 0x3b70;
    const MAGIC: u32 = 0x5e26_0005;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const CACHE_BASE: u32 = FIXTURE + 0x1000;
    const SOURCE_BASE: u32 = FIXTURE + 0x8000;
    const SOURCE_STRIDE: u32 = 0x40;
    const CACHE_BYTES: u32 = ROW_SIZE * ROWS;

    fn fake_ea_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = c.g[A2][0] as i32;
        if n > 0 {
            for i in 0..n as u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_ea_mem_copy,
                prev_cell(fake_ea_mem_copy),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// `SurfPropCache_InitDefaults`: all 19 default rows, all tuned scalar fields, all 19 curve
    /// copies with fixture source pointers, random pre-filled cache and surrounding words, and
    /// both 8-aligned and 4-aligned (to 8) cache bases; `a0` carries junk high bits on some
    /// seeds. Branches: the 19-iteration row loop and its 18 back-edge event checks (never due at
    /// 60 Hz), the tuned-row store block, the 19 copy calls in row order (row 18 after 7). The
    /// event-due path of the loop and a callee unwind are not reached by this 60 Hz fixture.
    #[test]
    fn surf_prop_cache_init_defaults_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c2f18__generated,
            a_surf_prop_cache_init_defaults,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002c_2f18, 0);
                c.pc = 0x002c_2f18;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                elf_image(c);
                arm(c);
                let cache = CACHE_BASE + 4 * ((seed % 4) as u32);
                fill(c, &mut r, cache, CACHE_BYTES / 4);
                for k in 0..ROWS {
                    let src = SOURCE_BASE + SOURCE_STRIDE * k;
                    fill(c, &mut r, src, 0x20 / 4);
                    c.bus.write32(GAME_GP + SOURCE_TABLE_GP + 8 * k, src);
                }
                let hi = if seed % 3 == 0 {
                    0u64
                } else {
                    (r.next_u32() as u64) << 32
                };
                c.g[GP][0] = GAME_GP as u64;
                c.g[A0][0] = hi | cache as u64;
            },
        );
    }
}

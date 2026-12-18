//! `font_3` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-font-3`): `Renderer_StaticInitDestroy` (0x0039_3048), gcc's static constructor and
//! destructor body for the renderer unit.
//!
//! The static tables, matrices, microcode records and `gp`-relative words stay in guest RAM at
//! their original addresses because other renderer units still read them; they are written through
//! the named offsets and tables below. Literal words (`RendererWord::Lit`) are read from `gp - off`
//! at their original points, like the compiled body. The four remaining callees are still
//! register-level and are called by address with `gcall` so the call records match.
//!
//! Only the construct pass at priority `0xffff` (`A1` whole 64-bit) and a nonzero `initialize`
//! (`A0` whole 64-bit) does anything; the destroy pass has nothing to destroy. The old body's empty
//! static-constructor counters and event checks have no memory effect and are omitted.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and its saved registers, the
//! microcode values the old body spills into its frame, leftover GPR/FPR/VU registers, and event
//! delivery at the empty-loop back edges (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.

use crate::abi::arg64;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEMSET: u32 = 0x0041_6210;
const RAND_GET_DEFAULT_STATE: u32 = 0x0031_7930;
const SPR_STREAM_SET_MODE: u32 = 0x0038_f300;
const RENDERER_BUILD_SINE_TABLE: u32 = 0x0039_2df0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The priority the unit's constructors run at (gcc's default, 0xffff).
const RENDERER_INIT_PRIORITY: u64 = 0xffff;

/// The live `v0` the construct pass leaves in the old body (the first vec4 after the sine table).
const RENDERER_RESULT: u64 = 0x0050_59b8;

/// 56 vec4 constants (mostly `w = 0` or `1`).
const RENDERER_VEC4S_A: u32 = 0x0050_10a0;

/// A 16-byte block cleared with `memset`.
const RENDERER_CLEARED_BLOCK: u32 = 0x0050_1420;

/// Two halfwords set to -1, right after the cleared block.
const RENDERER_HALF_PAIR: u32 = 0x0050_1430;

/// Two halfwords set to -1 (the compiled code addresses them absolutely; at the game's gp this is
/// `gp+0x2920`).
const RENDERER_GLOBAL_HALF_PAIR: u32 = 0x004a_5a10;

/// Five vec4 constants.
const RENDERER_VEC4S_B: u32 = 0x0050_46e0;

/// A 4x4 matrix: x * 0.5, y * -0.5, then + (0.5, 0.5, 1, 1).
const RENDERER_HALF_SCALE_MATRIX: u32 = 0x0050_4760;

/// A 4x4 axis swap: x' = -y, y' = z, z' = x.
const RENDERER_AXIS_MATRIX: u32 = 0x0050_47a0;

/// A random state (0x18 bytes) filled by `Rand_GetDefaultState`.
const RENDERER_RAND_STATE: u32 = 0x0050_47e0;

/// Two words cleared after the random state.
const RENDERER_CLEARED_PAIR: u32 = 0x0050_47f8;

/// Two vec4 (1, 1, 1, 1).
const RENDERER_ONES: u32 = 0x0050_4810;

/// A copy of the all-ones entry 10 of [`RENDERER_VEC4S_A`].
const RENDERER_ONES_COPY: u32 = 0x0050_4830;

const RENDERER_ONES_SOURCE: u32 = RENDERER_VEC4S_A + 0xa0;

/// Four records (stride 0x60) of twelve VU microcode entry addresses.
const RENDERER_MICROCODE_TABLES: u32 = 0x0050_4840;

/// A second copy of the half-scale matrix.
const RENDERER_HALF_SCALE_MATRIX_2: u32 = 0x0050_49c0;

/// The renderer's scratchpad stream, set to mode 3.
const RENDERER_SPR_STREAM: u32 = 0x0050_4f80;

const RENDERER_SPR_STREAM_MODE: u32 = 3;

/// 640 floats filled by `Renderer_BuildSineTable`.
const RENDERER_SINE_TABLE: u32 = 0x0050_4fb8;

/// Two vec4 after the sine table.
const RENDERER_VEC4S_C: u32 = 0x0050_59b8;

/// `gp`-relative globals: two records of words (bit masks and sizes) and two flags.
const RENDERER_GP_WORDS: [(u32, u32); 24] = [
    (0x28bc, 0xc),
    (0x28d4, 0x0180_0000),
    (0x28d8, 0x0040_0000),
    (0x28dc, 0x0030_0000),
    (0x28e4, 0x7c),
    (0x28b8, 3),
    (0x28c0, 0),
    (0x28c4, 0),
    (0x28c8, 0),
    (0x28cc, 0),
    (0x28d0, 0),
    (0x28e0, 0x000f_f000),
    (0x28e8, 0),
    (0x28ec, 3),
    (0x28f4, 0x3e0),
    (0x28f8, 0x3c0),
    (0x28fc, 0xc00),
    (0x2900, 0x000f_f000),
    (0x2904, 0x1f),
    (0x2910, 0x3fff_ffff),
    (0x2908, 0),
    (0x290c, 0),
    (0x2914, 0),
    (0x2918, 0),
];

/// The second record's mask, which the compiled code passes through a stack slot
/// (stored at `gp+0x28f0`).
const RENDERER_GP_MASK: u32 = 0x1fff_fc00;

const RENDERER_GP_MASK_WORD: u32 = 0x28f0;

/// A word set to -1 (`gp+0x2928`).
const RENDERER_GP_FLAG: u32 = 0x2928;

/// A word cleared after the stream mode is set (`gp+0x2930`).
const RENDERER_GP_STREAM_WORD: u32 = 0x2930;

/// The literals the compiled body last loads into `f12` and `f13` while filling the first vec4
/// table; they stay there across all four calls (the callees take no float arguments, but the call
/// record carries those lanes).
const RENDERER_CALL_F12_LITERAL: u32 = 0x25e4;
const RENDERER_CALL_F13_LITERAL: u32 = 0x2660;

const RENDERER_ONE: u32 = 0x3f80_0000;

const RENDERER_HALF: u32 = 0x3f00_0000;

const RENDERER_NEG_HALF: u32 = 0xbf00_0000;

const RENDERER_NEG_ONE: u32 = 0xbf80_0000;

/// One float word of a static table: a constant, or the literal at `gp - offset`.
#[derive(Clone, Copy)]
enum RendererWord {
    One,
    Half,
    NegHalf,
    NegOne,
    Zero,
    Lit(u32),
}

const RENDERER_VEC4S_A_INIT: [[RendererWord; 4]; 56] = {
    use RendererWord::{Half, Lit, One, Zero};
    [
        [One, One, One, Half],
        [Lit(0x2690), One, One, Zero],
        [Lit(0x268c), One, One, Zero],
        [Lit(0x2688), Lit(0x2668), Lit(0x2664), Lit(0x2684)],
        [Lit(0x2680), Lit(0x2660), Lit(0x265c), Zero],
        [Lit(0x267c), One, One, Zero],
        [Lit(0x2678), Lit(0x2658), Lit(0x2654), Lit(0x2674)],
        [Lit(0x2670), Lit(0x2650), One, One],
        [Lit(0x266c), Lit(0x264c), Lit(0x263c), Zero],
        [Lit(0x2648), Lit(0x2638), Lit(0x2634), Lit(0x2644)],
        [One, One, One, One],
        [One, Zero, Zero, Zero],
        [One, Lit(0x2640), Lit(0x2630), Lit(0x2640)],
        [One, One, One, One],
        [One, One, One, One],
        [One, Zero, Zero, Zero],
        [One, Zero, Zero, Zero],
        [One, One, One, One],
        [One, Half, One, Half],
        [One, Half, One, Half],
        [One, Half, One, Half],
        [One, Lit(0x2624), Lit(0x2620), Lit(0x262c)],
        [One, One, Lit(0x261c), Zero],
        [Lit(0x2628), Lit(0x2618), Lit(0x2614), Zero],
        [One, One, One, One],
        [One, One, Lit(0x2608), Zero],
        [One, Lit(0x2604), Lit(0x2600), Zero],
        [One, Lit(0x25fc), Lit(0x25f8), Lit(0x2610)],
        [One, Lit(0x25e4), Lit(0x25f4), One],
        [One, Lit(0x25f0), One, Lit(0x260c)],
        [One, One, One, One],
        [One, One, One, One],
        [One, Lit(0x25ec), Lit(0x25e8), Zero],
        [One, One, One, One],
        [One, Lit(0x25d0), One, Zero],
        [One, One, One, One],
        [One, One, Zero, Zero],
        [Lit(0x25e0), Zero, Zero, Zero],
        [One, Lit(0x25cc), Lit(0x25c8), Lit(0x25dc)],
        [One, Lit(0x25c4), One, Lit(0x25d8)],
        [One, One, Lit(0x25c0), Zero],
        [One, Lit(0x25bc), One, Lit(0x25d4)],
        [One, One, One, One],
        [One, Lit(0x25e4), One, Lit(0x25e4)],
        [One, One, Zero, Zero],
        [One, One, Zero, Zero],
        [One, One, Zero, Zero],
        [One, Lit(0x25b0), One, Lit(0x25b8)],
        [One, One, Lit(0x25ac), Lit(0x25b4)],
        [One, One, Lit(0x25a8), Zero],
        [One, Lit(0x25a4), Lit(0x25a0), Zero],
        [One, Lit(0x2594), Lit(0x2590), Zero],
        [One, Lit(0x258c), Lit(0x2588), Lit(0x259c)],
        [One, Lit(0x2584), Lit(0x2580), Lit(0x2598)],
        [One, Zero, One, Zero],
        [One, One, Zero, Zero],
    ]
};

const RENDERER_VEC4S_B_INIT: [[RendererWord; 4]; 5] = {
    use RendererWord::{Lit, One};
    [
        [Lit(0x257c), Lit(0x2574), Lit(0x2570), One],
        [Lit(0x2574), Lit(0x2574), Lit(0x2570), One],
        [Lit(0x257c), Lit(0x2574), Lit(0x2570), One],
        [Lit(0x2574), Lit(0x2574), Lit(0x2570), One],
        [One, Lit(0x256c), Lit(0x2568), Lit(0x2578)],
    ]
};

const RENDERER_HALF_SCALE_INIT: [[RendererWord; 4]; 4] = {
    use RendererWord::{Half, NegHalf, One, Zero};
    [
        [Half, Zero, Zero, Zero],
        [Zero, NegHalf, Zero, Zero],
        [Zero, Zero, Zero, Zero],
        [Half, Half, One, One],
    ]
};

const RENDERER_AXIS_INIT: [[RendererWord; 4]; 4] = {
    use RendererWord::{NegOne, One, Zero};
    [
        [Zero, Zero, One, Zero],
        [NegOne, Zero, Zero, Zero],
        [Zero, One, Zero, Zero],
        [Zero, Zero, Zero, One],
    ]
};

const RENDERER_ONES_INIT: [[RendererWord; 4]; 2] = {
    use RendererWord::One;
    [[One, One, One, One], [One, One, One, One]]
};

const RENDERER_VEC4S_C_INIT: [[RendererWord; 4]; 2] = {
    use RendererWord::{Lit, One};
    [[One, One, One, One], [Lit(0x2564), One, One, One]]
};

/// VU microcode entry points as byte offsets in the microprogram (stored as instruction addresses,
/// offset >> 3), one row per record.
const RENDERER_MICROCODE_ENTRIES: [[u32; 12]; 4] = [
    [
        0x610, 0x610, 0x6b8, 0x790, 0x868, 0x8a0, 0x8d8, 0x910, 0x948, 0x980, 0x948, 0x980,
    ],
    [
        0x648, 0x648, 0x700, 0x7d8, 0x868, 0x8a0, 0x8d8, 0x910, 0x948, 0x980, 0x948, 0x980,
    ],
    [
        0x680, 0x680, 0x748, 0x820, 0x868, 0x8a0, 0x8d8, 0x910, 0x948, 0x980, 0x948, 0x980,
    ],
    [
        0x930, 0x930, 0x9a0, 0xa38, 0xb00, 0xb68, 0xc48, 0xc48, 0xcf0, 0xcf0, 0xcf0, 0xcf0,
    ],
];

const RENDERER_MICROCODE_STRIDE: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn renderer_word(c: &mut Cpu, w: RendererWord) -> u32 {
    match w {
        RendererWord::One => RENDERER_ONE,
        RendererWord::Half => RENDERER_HALF,
        RendererWord::NegHalf => RENDERER_NEG_HALF,
        RendererWord::NegOne => RENDERER_NEG_ONE,
        RendererWord::Zero => 0,
        RendererWord::Lit(off) => rd32(c, gp(c).wrapping_sub(off)),
    }
}

/// Write `table` as consecutive vec4 at `base`.
fn renderer_write_vec4s(c: &mut Cpu, base: u32, table: &[[RendererWord; 4]]) {
    for (i, vec) in table.iter().enumerate() {
        for (k, &w) in vec.iter().enumerate() {
            let v = renderer_word(c, w);
            wr32(c, base + 0x10 * i as u32 + 4 * k as u32, v);
        }
    }
}

/// After `Rand_GetDefaultState`: the cleared pair, the ones vectors and their copy, the four
/// microcode records and the second half-scale matrix.
fn renderer_write_microcode_records(c: &mut Cpu) {
    wr32(c, RENDERER_CLEARED_PAIR + 4, 0);
    wr32(c, RENDERER_CLEARED_PAIR, 0);
    renderer_write_vec4s(c, RENDERER_ONES, &RENDERER_ONES_INIT);
    for off in [0u32, 8u32] {
        let v = c.bus.read64(RENDERER_ONES_SOURCE.wrapping_add(off));
        c.bus.write64(RENDERER_ONES_COPY.wrapping_add(off), v);
    }
    for (i, record) in RENDERER_MICROCODE_ENTRIES.iter().enumerate() {
        let base = RENDERER_MICROCODE_TABLES + RENDERER_MICROCODE_STRIDE * i as u32;
        for (k, &entry) in record.iter().enumerate() {
            c.sd(base + 8 * k as u32, (entry >> 3) as u64);
        }
    }
    renderer_write_vec4s(c, RENDERER_HALF_SCALE_MATRIX_2, &RENDERER_HALF_SCALE_INIT);
}

/// `void Renderer_StaticInitDestroy(int initialize, int priority)` (0x393048): gcc's static
/// constructor/destructor body for the renderer unit. Only the construct pass at priority 0xffff
/// and a nonzero initialize runs; it fills the unit's constant vec4 tables, matrices and
/// gp-relative words, clears the 16-byte block, copies the default random state, writes four
/// records of VU microcode entry addresses, sets the scratchpad stream to mode 3 and builds the
/// sine table. Returns the old body's live `v0` (0xffff on an early return, the first vec4 after
/// the sine table at the end of the construct pass).
pub fn renderer_static_init_destroy(c: &mut Cpu, initialize: u64, priority: u64) -> R<u64> {
    if priority != RENDERER_INIT_PRIORITY {
        return Ok(RENDERER_INIT_PRIORITY);
    }
    if initialize == 0 {
        return Ok(RENDERER_INIT_PRIORITY);
    }
    renderer_construct_statics(c)?;
    Ok(RENDERER_RESULT)
}

fn renderer_construct_statics(c: &mut Cpu) -> R<()> {
    let gp = gp(c);
    renderer_write_vec4s(c, RENDERER_VEC4S_A, &RENDERER_VEC4S_A_INIT);
    c.f[12] = rd32(c, gp.wrapping_sub(RENDERER_CALL_F12_LITERAL));
    c.f[13] = rd32(c, gp.wrapping_sub(RENDERER_CALL_F13_LITERAL));
    for &(off, v) in &RENDERER_GP_WORDS {
        wr32(c, gp.wrapping_add(off), v);
    }
    wr32(c, gp.wrapping_add(RENDERER_GP_MASK_WORD), RENDERER_GP_MASK);

    // The global halfword pair (the old body writes -1 to each halfword).
    wr16(c, RENDERER_GLOBAL_HALF_PAIR, 0xffff);
    wr16(c, RENDERER_GLOBAL_HALF_PAIR + 2, 0xffff);

    // The halfword pair after the cleared block.
    wr16(c, RENDERER_HALF_PAIR, 0xffff);
    wr16(c, RENDERER_HALF_PAIR + 2, 0xffff);

    gcall(c, MEMSET, [RENDERER_CLEARED_BLOCK, 0, 0x10])?;

    wr32(c, gp.wrapping_add(RENDERER_GP_FLAG), 0xffff_ffff);
    renderer_write_vec4s(c, RENDERER_VEC4S_B, &RENDERER_VEC4S_B_INIT);
    renderer_write_vec4s(c, RENDERER_HALF_SCALE_MATRIX, &RENDERER_HALF_SCALE_INIT);
    renderer_write_vec4s(c, RENDERER_AXIS_MATRIX, &RENDERER_AXIS_INIT);
    gcall(c, RAND_GET_DEFAULT_STATE, [RENDERER_RAND_STATE])?;

    renderer_write_microcode_records(c);

    wr32(c, RENDERER_SPR_STREAM, 0);
    gcall(
        c,
        SPR_STREAM_SET_MODE,
        [RENDERER_SPR_STREAM, RENDERER_SPR_STREAM_MODE],
    )?;
    wr32(c, gp.wrapping_add(RENDERER_GP_STREAM_WORD), 0);
    gcall(c, RENDERER_BUILD_SINE_TABLE, [RENDERER_SINE_TABLE])?;

    renderer_write_vec4s(c, RENDERER_VEC4S_C, &RENDERER_VEC4S_C_INIT);
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_renderer_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_static_init_destroy(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0039_3048,
    a_renderer_static_init_destroy,
    "Renderer_StaticInitDestroy",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA, GAME_GP, SP as STACK_TOP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `font_3`).
    const GATE: u32 = DATA + 0x3770;
    const MAGIC: u32 = 0x5e25_0008;

    // This module's private fixture range: DATA + 0x8c0000 .. 0x900000.
    const RESULT: u32 = DATA + 0x8c_0000;
    const COUNT: u32 = DATA + 0x8c_0004;
    const UNWIND_AT: u32 = DATA + 0x8c_0008;

    const ENTRY: u32 = 0x0039_3048;

    fn finish(c: &mut Cpu, idx: u32) {
        c.g[V0][0] = sx(0x100 + idx);
        if c.bus.read32(UNWIND_AT) == idx {
            c.pc = 0xdead_0000 | (idx << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn next_index(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNT);
        c.bus.write32(COUNT, n + 1);
        n
    }

    /// `memset(dest, value, len)` gated by this module.
    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let idx = next_index(c);
        let dest = c.g[A0][0] as u32;
        let value = c.g[A1][0] as u8;
        let len = (c.g[A2][0] as u32).min(0x100);
        for i in 0..len {
            c.bus.write8(dest.wrapping_add(i), value);
        }
        finish(c, idx);
    }

    /// `Rand_GetDefaultState(state)` gated by this module.
    fn fake_rand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_rand), ssx3_ee::s10::f_00317930__generated);
        }
        let idx = next_index(c);
        let ptr = c.g[A0][0] as u32;
        for i in 0..0x18u32 {
            c.bus.write8(
                ptr.wrapping_add(i),
                (ptr as u8)
                    .wrapping_add((i as u8).wrapping_mul(37))
                    .wrapping_add(0x5a),
            );
        }
        finish(c, idx);
    }

    /// `SprStream_SetMode(stream, mode)` gated by this module.
    fn fake_spr_stream_set_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_stream_set_mode),
                ssx3_ee::s12::f_0038f300__generated,
            );
        }
        let idx = next_index(c);
        let stream = c.g[A0][0] as u32;
        let mode = c.g[A1][0] as u32;
        c.bus.write32(stream, mode);
        finish(c, idx);
    }

    /// `Renderer_BuildSineTable(table)` gated by this module.
    fn fake_build_sine_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_sine_table),
                ssx3_ee::s13::f_00392df0__generated,
            );
        }
        let idx = next_index(c);
        let table = c.g[A0][0] as u32;
        c.bus.write32(table, table ^ 0xa5a5_0000);
        c.bus.write32(
            table.wrapping_add(0x9fc),
            table.wrapping_add(0x9fc) ^ 0x5a5a_0000,
        );
        finish(c, idx);
    }

    fn install_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317930),
            fake_rand,
            prev_cell(fake_rand),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F300),
            fake_spr_stream_set_mode,
            prev_cell(fake_spr_stream_set_mode),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00392DF0),
            fake_build_sine_table,
            prev_cell(fake_build_sine_table),
        );
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Boundary pair: run the generated twin or the typed adapter, then publish `v0` so the RAM
    /// comparison includes the function's live return value.
    fn old_entry(c: &mut Cpu) {
        ssx3_ee::s13::f_00393048__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_entry(c: &mut Cpu) {
        a_renderer_static_init_destroy(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Branches: priority not 0xffff (including high-word-only mismatches), priority 0xffff with
    /// initialize 0 (early return), and the construct pass with initialize nonzero (including
    /// high-word-only nonzero); construct passes unwind at each of the four calls (indices 0..3)
    /// or complete (4). Static tables, gp words and literal pool are seeded random.
    #[test]
    fn renderer_static_init_destroy_boundary() {
        install_fakes();
        fakes::boundary(old_entry, new_entry, 128, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
            c.pc = ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            for a in (STACK_TOP - 0x1000..STACK_TOP).step_by(4) {
                c.bus.write32(a, 0);
            }
            put32(c, GATE, MAGIC);
            put32(c, COUNT, 0);
            c.bus.write64(RESULT, 0);

            // Seed the real tables and literal pool the function overwrites/reads.
            fill(c, &mut r, 0x0050_10a0, (0x0050_1440 - 0x0050_10a0) / 4);
            fill(c, &mut r, 0x0050_46e0, (0x0050_5a00 - 0x0050_46e0) / 4);
            fill(c, &mut r, GAME_GP + 0x28b0, 0x24);
            fill(c, &mut r, GAME_GP - 0x2690, 0x4c);

            let variant = seed % 8;
            let construct = variant >= 2;
            let priority = match variant {
                0 => [0u64, 0xfffe, 0x1_0000_ffff, 0xffff_ffff_0000_ffff][(seed / 8) as usize % 4],
                1 => 0xffff,
                _ => 0xffff,
            };
            let initialize = match variant {
                1 => 0,
                2 => 0x1_0000_0000,
                _ => 0x1 + ((seed / 8) as u64 % 0x100),
            };
            let unwind_at = if construct {
                (seed / 8) % 5
            } else {
                0xffff_ffff
            };
            put32(c, UNWIND_AT, unwind_at);
            c.g[A0][0] = initialize;
            c.g[A1][0] = priority;
        });
    }
}

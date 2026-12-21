//! `wscriptcache_11` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-11`): the subtitle parser hold and the thirteen `AVSubtitle`
//! field setters from `src/ealib/seg_2AEDC0.cpp`.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back / passed on by the caller; the old register-level body stays in `ssx3-game`):
//!
//! - `AV_ParseSubtitles` (0x003a_f7f0): the `0x240`-byte frame holds callee-written scan
//!   records that the body reads back. Legacy `AV_FindToken` (0x003a_f670) writes the in/out text
//!   pointer and length and the matched-token index at `frame+0x80..0x8b` (call at
//!   0x003a_f95c) and `frame+0x8c..0x93` (call at 0x003a_fac0, with the token index at
//!   `frame+0x88`), and the body reads `frame+0x88` to pick the token handler. Legacy
//!   `AV_ParseIntField` (0x003af560) writes the in/out length and the parsed out word at
//!   `frame+0x94..0x9f` (FRAME), `0xa0..0xab` (STRINGID), `0xac..0xb7` (WIDTH), `0xb8..0xc3`
//!   (HEIGHT), `0xc4..0xcf` (SHAPE), `0xd0..0xdb` (X), `0xdc..0xe7` (Y), `0xe8..0xf3` (A),
//!   `0xf4..0xff` (R), `0x100..0x10b` (G) and `0x10c..0x117` (B); the body reads the out words at
//!   `frame+0x9c`, `0xa8`, `0xb4`, `0xc0`, `0xcc`, `0xd8`, `0xe4`, `0xf0`, `0xfc`, `0x108` and
//!   `0x114` and forwards them to the subtitle setters. Frontier: the callee-written scan
//!   records at `frame+0x80..frame+0x117` (0x98 bytes; read-back outputs at `frame+0x88` and the
//!   eleven `*out` words listed above). The token pointer/length tables at `frame+0x00..0x34`
//!   and `frame+0x40..0x70` are typed-fillable inputs to legacy `AV_FindToken`; the text buffer
//!   delimiter bytes temporarily NULled and restored by `AV_ParseIntField`/`AV_ParseJustify` are
//!   caller-owned input, restored before return. Persistent subtitle records written by
//!   `AV_SubtitleInit` and the setters are live guest state, not scratch.
//!
//! Installed bodies: the thirteen `AV_SubtitleSet*` setters (0x003b03a8..0x003b0408) are
//! straight-line leaf stores into the `RCMP_AV_SUBTITLE` (`AVSubtitle`) record at offsets `+0x00`
//! through `+0x27` (word stores for the position/size/id/frame/justify/shape fields, byte stores
//! for the `A`/`R`/`G`/`B` colour bytes). The record stays in guest RAM at its real layout and is
//! written through the named field offsets below; the incoming value keeps only the low 32 bits
//! (word) or low 8 bits (byte) as the old stores do, and the pointer keeps only its low 32 bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, and
//! incidental register leftovers (the setters leave `v0` as the caller had it). Kernel services:
//! none.

use crate::abi::{arg, ret};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

// --- `AVSubtitle` (`RCMP_AV_SUBTITLE`) layout. -------------------------------------------------

const SUBTITLE_POS_X: u32 = 0x00;
const SUBTITLE_POS_Y: u32 = 0x04;
const SUBTITLE_WIDTH: u32 = 0x08;
const SUBTITLE_HEIGHT: u32 = 0x0c;
const SUBTITLE_STR_ID: u32 = 0x10;
const SUBTITLE_FRAME_NUMBER: u32 = 0x14;
const SUBTITLE_JUSTIFY_X: u32 = 0x18;
const SUBTITLE_JUSTIFY_Y: u32 = 0x1c;
const SUBTITLE_SHAPE_INDEX: u32 = 0x20;
const SUBTITLE_A: u32 = 0x24;
const SUBTITLE_R: u32 = 0x25;
const SUBTITLE_G: u32 = 0x26;
const SUBTITLE_B: u32 = 0x27;

// --- Setters. ---------------------------------------------------------------------------------

/// `void AV_SubtitleSetX(AVSubtitle* self, int x)` (0x3b03a8): store `x` into `mPosX` at `+0x00`.
pub fn av_subtitle_set_x(c: &mut Cpu, self_: u32, x: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_POS_X), x as u64);
}

/// `void AV_SubtitleSetY(AVSubtitle* self, int y)` (0x3b03b0): store `y` into `mPosY` at `+0x04`.
pub fn av_subtitle_set_y(c: &mut Cpu, self_: u32, y: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_POS_Y), y as u64);
}

/// `void AV_SubtitleSetWidth(AVSubtitle* self, int w)` (0x3b03b8): store `w` into `mWidth` at
/// `+0x08`.
pub fn av_subtitle_set_width(c: &mut Cpu, self_: u32, w: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_WIDTH), w as u64);
}

/// `void AV_SubtitleSetHeight(AVSubtitle* self, int h)` (0x3b03c0): store `h` into `mHeight` at
/// `+0x0c`.
pub fn av_subtitle_set_height(c: &mut Cpu, self_: u32, h: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_HEIGHT), h as u64);
}

/// `void AV_SubtitleSetStringId(AVSubtitle* self, int id)` (0x3b03c8): store `id` into `mStrID`
/// at `+0x10`.
pub fn av_subtitle_set_string_id(c: &mut Cpu, self_: u32, id: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_STR_ID), id as u64);
}

/// `void AV_SubtitleSetFrame(AVSubtitle* self, int frame)` (0x3b03d0): store `frame` into
/// `mFrameNumber` at `+0x14`.
pub fn av_subtitle_set_frame(c: &mut Cpu, self_: u32, frame: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_FRAME_NUMBER), frame as u64);
}

/// `void AV_SubtitleSetJustifyX(AVSubtitle* self, int jx)` (0x3b03d8): store `jx` into
/// `mJustifyX` at `+0x18`.
pub fn av_subtitle_set_justify_x(c: &mut Cpu, self_: u32, jx: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_JUSTIFY_X), jx as u64);
}

/// `void AV_SubtitleSetJustifyY(AVSubtitle* self, int jy)` (0x3b03e0): store `jy` into
/// `mJustifyY` at `+0x1c`.
pub fn av_subtitle_set_justify_y(c: &mut Cpu, self_: u32, jy: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_JUSTIFY_Y), jy as u64);
}

/// `void AV_SubtitleSetShape(AVSubtitle* self, int shape)` (0x3b03e8): store `shape` into
/// `mShapeIndex` at `+0x20`.
pub fn av_subtitle_set_shape(c: &mut Cpu, self_: u32, shape: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_SHAPE_INDEX), shape as u64);
}

/// `void AV_SubtitleSetColor0(AVSubtitle* self, int color)` (0x3b03f0): store the low byte into
/// `mA` at `+0x24`.
pub fn av_subtitle_set_color0(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_A), color as u64);
}

/// `void AV_SubtitleSetColor1(AVSubtitle* self, int color)` (0x3b03f8): store the low byte into
/// `mR` at `+0x25`.
pub fn av_subtitle_set_color1(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_R), color as u64);
}

/// `void AV_SubtitleSetColor2(AVSubtitle* self, int color)` (0x3b0400): store the low byte into
/// `mG` at `+0x26`.
pub fn av_subtitle_set_color2(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_G), color as u64);
}

/// `void AV_SubtitleSetColor3(AVSubtitle* self, int color)` (0x3b0408): store the low byte into
/// `mB` at `+0x27`.
pub fn av_subtitle_set_color3(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_B), color as u64);
}

// --- Adapters. --------------------------------------------------------------------------------

fn a_av_subtitle_set_x(c: &mut Cpu) {
    av_subtitle_set_x(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_y(c: &mut Cpu) {
    av_subtitle_set_y(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_width(c: &mut Cpu) {
    av_subtitle_set_width(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_height(c: &mut Cpu) {
    av_subtitle_set_height(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_string_id(c: &mut Cpu) {
    av_subtitle_set_string_id(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_frame(c: &mut Cpu) {
    av_subtitle_set_frame(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_justify_x(c: &mut Cpu) {
    av_subtitle_set_justify_x(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_justify_y(c: &mut Cpu) {
    av_subtitle_set_justify_y(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_shape(c: &mut Cpu) {
    av_subtitle_set_shape(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_color0(c: &mut Cpu) {
    av_subtitle_set_color0(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_color1(c: &mut Cpu) {
    av_subtitle_set_color1(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_color2(c: &mut Cpu) {
    av_subtitle_set_color2(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_av_subtitle_set_color3(c: &mut Cpu) {
    av_subtitle_set_color3(c, arg(c, 0), arg(c, 1));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_03a8, a_av_subtitle_set_x, "AV_SubtitleSetX"),
    (0x003b_03b0, a_av_subtitle_set_y, "AV_SubtitleSetY"),
    (0x003b_03b8, a_av_subtitle_set_width, "AV_SubtitleSetWidth"),
    (
        0x003b_03c0,
        a_av_subtitle_set_height,
        "AV_SubtitleSetHeight",
    ),
    (
        0x003b_03c8,
        a_av_subtitle_set_string_id,
        "AV_SubtitleSetStringId",
    ),
    (0x003b_03d0, a_av_subtitle_set_frame, "AV_SubtitleSetFrame"),
    (
        0x003b_03d8,
        a_av_subtitle_set_justify_x,
        "AV_SubtitleSetJustifyX",
    ),
    (
        0x003b_03e0,
        a_av_subtitle_set_justify_y,
        "AV_SubtitleSetJustifyY",
    ),
    (0x003b_03e8, a_av_subtitle_set_shape, "AV_SubtitleSetShape"),
    (
        0x003b_03f0,
        a_av_subtitle_set_color0,
        "AV_SubtitleSetColor0",
    ),
    (
        0x003b_03f8,
        a_av_subtitle_set_color1,
        "AV_SubtitleSetColor1",
    ),
    (
        0x003b_0400,
        a_av_subtitle_set_color2,
        "AV_SubtitleSetColor2",
    ),
    (
        0x003b_0408,
        a_av_subtitle_set_color3,
        "AV_SubtitleSetColor3",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache_11`).
    const GATE: u32 = DATA + 0x4400;
    const MAGIC: u32 = 0x5e30_0015;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const OBJECT: u32 = F + 0x100;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pointer_high(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare_store(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        // Random surrounding words catch a wrong offset or store width; the pointer keeps the
        // object's low 32 bits with varying high halves, and the value is a whole random word.
        fill(c, &mut r, OBJECT, 0x40 / 4);
        c.g[A0][0] = pointer_high(&mut r, seed) | OBJECT as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    // --- AV_SubtitleSetX. ---------------------------------------------------------------------
    // Branches: none (straight-line word store at +0x00); high pointer bits ignored, whole-random
    // value truncated to its low word, surrounding object words untouched.

    #[test]
    fn av_subtitle_set_x_boundary() {
        const ENTRY: u32 = 0x003b_03a8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03a8__generated,
            a_av_subtitle_set_x,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetY. ---------------------------------------------------------------------
    // Branches: none (straight-line word store at +0x04).

    #[test]
    fn av_subtitle_set_y_boundary() {
        const ENTRY: u32 = 0x003b_03b0;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03b0__generated,
            a_av_subtitle_set_y,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetWidth. -----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x08).

    #[test]
    fn av_subtitle_set_width_boundary() {
        const ENTRY: u32 = 0x003b_03b8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03b8__generated,
            a_av_subtitle_set_width,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetHeight. ----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x0c).

    #[test]
    fn av_subtitle_set_height_boundary() {
        const ENTRY: u32 = 0x003b_03c0;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03c0__generated,
            a_av_subtitle_set_height,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetStringId. --------------------------------------------------------------
    // Branches: none (straight-line word store at +0x10).

    #[test]
    fn av_subtitle_set_string_id_boundary() {
        const ENTRY: u32 = 0x003b_03c8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03c8__generated,
            a_av_subtitle_set_string_id,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetFrame. -----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x14).

    #[test]
    fn av_subtitle_set_frame_boundary() {
        const ENTRY: u32 = 0x003b_03d0;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03d0__generated,
            a_av_subtitle_set_frame,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetJustifyX. --------------------------------------------------------------
    // Branches: none (straight-line word store at +0x18).

    #[test]
    fn av_subtitle_set_justify_x_boundary() {
        const ENTRY: u32 = 0x003b_03d8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03d8__generated,
            a_av_subtitle_set_justify_x,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetJustifyY. --------------------------------------------------------------
    // Branches: none (straight-line word store at +0x1c).

    #[test]
    fn av_subtitle_set_justify_y_boundary() {
        const ENTRY: u32 = 0x003b_03e0;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03e0__generated,
            a_av_subtitle_set_justify_y,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetShape. -----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x20).

    #[test]
    fn av_subtitle_set_shape_boundary() {
        const ENTRY: u32 = 0x003b_03e8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03e8__generated,
            a_av_subtitle_set_shape,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor0. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mA at +0x24); only the low byte of the value
    // changes, the other three colour bytes and surrounding words stay random.

    #[test]
    fn av_subtitle_set_color0_boundary() {
        const ENTRY: u32 = 0x003b_03f0;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03f0__generated,
            a_av_subtitle_set_color0,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor1. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mR at +0x25).

    #[test]
    fn av_subtitle_set_color1_boundary() {
        const ENTRY: u32 = 0x003b_03f8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b03f8__generated,
            a_av_subtitle_set_color1,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor2. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mG at +0x26).

    #[test]
    fn av_subtitle_set_color2_boundary() {
        const ENTRY: u32 = 0x003b_0400;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b0400__generated,
            a_av_subtitle_set_color2,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor3. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mB at +0x27).

    #[test]
    fn av_subtitle_set_color3_boundary() {
        const ENTRY: u32 = 0x003b_0408;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003b0408__generated,
            a_av_subtitle_set_color3,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }
}

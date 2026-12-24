//! `graphicsman_9` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-9`): the bloom render pass (`PS2GraphicsMan_RenderBloom`).
//!
//! The graphics manager's bloom state stays in guest RAM at its real layout: the bloom
//! parameters (`+0x6cd4`, `0x1c` bytes per entry), colour columns (`+0x59b0`, `8` bytes per
//! entry), Z-buffer page (`+0x5a80`), texture base pointer (`+0x5a84`), view method table
//! (`+0x10d8`) and texture-manager pointer (`+0x18f4`). The `gp`-relative bloom switches and
//! parameters (`gp+0x12d8..0x1308`) are read and written through the named offsets below.
//!
//! `PS2GraphicsMan_ResetBloomParams` is already native (`graphicsman_3`) so the reset call is a
//! direct Rust call. The other callees (`PS2GraphicsMan_EmitBlurDownsample`,
//! `PS2GraphicsMan_EmitBlendedFill`, `PS2GraphicsMan_EmitBloomComposite`,
//! `TexMan_EmitPath3Window`) and the view-table getters (slots 10/11 at `vt+0x50`/`vt+0x58`) stay
//! calls by address with whole 64-bit argument lanes and the old stack-argument frame
//! (`0x120` bytes, arguments at `sp+0..sp+0x20`).
//!
//! Floats: the scalar FPU scaling (`*127.5`, `*16.0`) and `cvt.w.s` conversions run on
//! [`FpuF32`] in the old operation order. The old body writes `f12` at the first blur call and
//! at every down-sample call and leaves `f13` alone; those lanes are published at the same
//! points for the call records. The callee-saved `f20`/`f21` are not touched (the typed body
//! keeps the scale as a Rust constant, preserving the caller's values).
//!
//! Not reproduced on purpose: cycle charges, guest saved registers (apart from the stack frame
//! holding outgoing stack arguments), the old `ldl`/`ldr` levels copy (the four levels stay Rust
//! locals), FPU scratch leftovers (`f0`..`f3`, `f20`, `f21`), stale argument lanes for callees
//! that do not read them (view getters take only the receiver; `TexMan_EmitPath3Window` is
//! passed its two arguments), and event back-edge timing (native code charges no cycles; the
//! 60 Hz boundary fixture never makes an event due). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::graphicsman_3::ps2_graphics_man_reset_bloom_params;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PS2GFX_EMIT_BLUR_DOWNSAMPLE: u32 = 0x0036_b9d8;
const PS2GFX_EMIT_BLENDED_FILL: u32 = 0x0036_c188;
const PS2GFX_EMIT_BLOOM_COMPOSITE: u32 = 0x0036_c398;
const TEX_MAN_EMIT_PATH3_WINDOW: u32 = 0x0036_8138;

// --- `gp`-relative bloom globals. --------------------------------------------------------------

/// `D_004A43C8`, `D_004A43CC`, `D_004A43D0`, `D_004A43D8`, `D_004A43E8`, `D_004A43EC`,
/// `D_004A43F8` (offsets from the game's `gp`).
const GP_BLOOM_ENABLE: u32 = 0x12d8;
const GP_BLOOM_RESET: u32 = 0x12dc;
const GP_BLOOM_SHIFT: u32 = 0x12e0;
const GP_BLOOM_ALPHA: u32 = 0x12e8;
const GP_BLOOM_LEVEL0: u32 = 0x12f8;
const GP_BLOOM_LEVEL1: u32 = 0x12fc;
const GP_BLOOM_BLUR: u32 = 0x1308;

// --- `cPS2GraphicsMan` fields and bloom entry layout. -----------------------------------------

const GM_VIEW_TABLE: u32 = 0x10d8;
const GM_COLS: u32 = 0x59b0;
const GM_ZBUF_PAGE: u32 = 0x5a80;
const GM_TBP: u32 = 0x5a84;
const GM_GLOWS: u32 = 0x6cd4;
const GM_TEX_MAN: u32 = 0x18f4;

const GLOW_V0: u32 = 0x00;
const GLOW_V2: u32 = 0x08;
const GLOW_V3: u32 = 0x0c;
const GLOW_V4: u32 = 0x10;
const GLOW_V5: u32 = 0x14;
const GLOW_V6: u32 = 0x18;
const GLOW_STRIDE: u32 = 0x1c;

/// View method-table entry `{ i16 delta; i16; u32 fn }`: width is slot 10 (`+0x50`), height is
/// slot 11 (`+0x58`).
const VIEW_SLOT_WIDTH: u32 = 0x50;
const VIEW_SLOT_HEIGHT: u32 = 0x58;
const VIEW_SLOT_FN: u32 = 4;

/// The old caller frame (`sp -= 0x120`) and the loop back-edge event head.
const FRAME_BYTES: u32 = 0x120;
const LOOP_HEAD: u32 = 0x0036_c9c8;

const SCALE_127_5: FpuF32 = FpuF32(0x42ff_0000);
const SCALE_16: FpuF32 = FpuF32(0x4180_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd16u(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
}

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when `f` unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- PS2GraphicsMan_RenderBloom (0x36c790). ----------------------------------------------------

/// `void PS2GraphicsMan_RenderBloom(char* self, int idx, void* pkt2, int* handle)` (0x36c790):
/// when `D_004A43C8` is set, optionally reset the bloom entry (`D_004A43CC`), turn the bloom
/// parameters into byte levels (`* 127.5`), run the three-level blur/down-sample chain with the
/// blend-fill and composite passes, and finish with the PATH3 window packet. Returns the old
/// body's whole `v0` (`0` on the early returns, otherwise the final callee's `v0`).
pub fn ps2gfx_render_bloom(
    c: &mut Cpu,
    this_full: u64,
    idx: u32,
    pkt2: u32,
    handle_full: u64,
) -> R<u64> {
    with_frame(c, FRAME_BYTES, |c, frame| -> R<u64> {
        let gp = c.g[GP][0] as u32;
        if rd32(c, gp.wrapping_add(GP_BLOOM_ENABLE)) == 0 {
            return Ok(0);
        }
        let this = this_full as u32;
        if rd32(c, gp.wrapping_add(GP_BLOOM_RESET)) != 0 {
            ps2_graphics_man_reset_bloom_params(c, this, idx);
        }

        let glow = this
            .wrapping_add(idx.wrapping_mul(GLOW_STRIDE))
            .wrapping_add(GM_GLOWS);
        let level0 = (rd_f32(c, gp.wrapping_add(GP_BLOOM_LEVEL0)) * SCALE_127_5).to_i32();
        let level1 = (rd_f32(c, gp.wrapping_add(GP_BLOOM_LEVEL1)) * SCALE_127_5).to_i32();
        let level2 = (rd_f32(c, glow.wrapping_add(GLOW_V5)) * SCALE_127_5).to_i32();
        let level3 = (rd_f32(c, glow.wrapping_add(GLOW_V6)) * SCALE_127_5).to_i32();
        let levels = [level0, level1, level2, level3];
        if levels == [0; 4] {
            return Ok(0);
        }

        let zbp = rd32(c, this.wrapping_add(GM_ZBUF_PAGE));
        let blur_word = (rd_f32(c, gp.wrapping_add(GP_BLOOM_BLUR)) * SCALE_16).to_i32() as u32;
        let vt = rd32(c, this.wrapping_add(GM_VIEW_TABLE));
        let shift = rd32(c, gp.wrapping_add(GP_BLOOM_SHIFT));
        let w0 = 1u32 << (shift & 31);
        let cols = this.wrapping_add(idx.wrapping_shl(3)).wrapping_add(GM_COLS);
        let c0 = rd16u(c, cols);
        let c1 = rd16u(c, cols.wrapping_add(2));
        let c2 = rd16u(c, cols.wrapping_add(4));
        let tbp = rd32(c, this.wrapping_add(GM_TBP));
        let c3 = rd16u(c, cols.wrapping_add(6));
        let delta10 = c.lh(vt.wrapping_add(VIEW_SLOT_WIDTH)) as i16 as i32;
        let target10 = rd32(c, vt.wrapping_add(VIEW_SLOT_WIDTH + VIEW_SLOT_FN));

        let fb0_word = zbp.wrapping_shl(5);
        let fb_words = [fb0_word, fb0_word.wrapping_add(0x400)];
        let fb0_lane = sx(fb_words[0]);
        let tb_lane = sx(tbp.wrapping_shl(5));
        let w0_signed = w0 as i32;

        let receiver10 = sx(this.wrapping_add(delta10 as u32));
        let n_full = call_full(c, target10, [receiver10, 0, 0, 0, 0, 0, 0, 0])?;

        c.f[12] = (rd_f32(c, glow.wrapping_add(GLOW_V3)) * SCALE_127_5).0;
        c.sw(frame.wrapping_add(0x18), 1);
        c.sw(frame, w0 as u64);
        c.sw(frame.wrapping_add(0x08), w0 as u64);
        c.sw(frame.wrapping_add(0x10), 0);
        c.sw(frame.wrapping_add(0x20), handle_full);
        let _ = call_full(
            c,
            PS2GFX_EMIT_BLUR_DOWNSAMPLE,
            [
                this_full,
                tb_lane,
                n_full,
                sx(c0 as u32),
                sx(c1 as u32),
                sx(c2 as u32),
                sx(c3 as u32),
                fb0_lane,
            ],
        )?;

        let gray = (rd_f32(c, glow.wrapping_add(GLOW_V0)) * SCALE_127_5).to_i32();
        let alpha = (rd_f32(c, gp.wrapping_add(GP_BLOOM_ALPHA)) * SCALE_127_5).to_i32();
        let _ = call_full(
            c,
            PS2GFX_EMIT_BLENDED_FILL,
            [
                this_full,
                fb0_lane,
                sx(w0),
                sx(w0),
                sx(gray as u32),
                sx(alpha as u32),
                handle_full,
                0,
            ],
        )?;

        let mut w = w0_signed;
        let mut h = w0_signed;
        let mut src = 0usize;
        let mut i: u32 = 0;
        loop {
            if levels[i as usize] != 0 {
                let amount = (rd_f32(c, glow.wrapping_add(GLOW_V4)) * SCALE_127_5).to_i32();
                c.sw(frame, c3 as u64);
                c.sw(frame.wrapping_add(0x08), levels[i as usize] as u32 as u64);
                c.sw(frame.wrapping_add(0x10), amount as u32 as u64);
                c.sw(frame.wrapping_add(0x18), handle_full);
                let _ = call_full(
                    c,
                    PS2GFX_EMIT_BLOOM_COMPOSITE,
                    [
                        this_full,
                        sx(fb_words[src]),
                        sx(h as u32),
                        sx(w as u32),
                        tb_lane,
                        sx(c0 as u32),
                        sx(c1 as u32),
                        sx(c2 as u32),
                    ],
                )?;
            }

            let next_i = i.wrapping_add(1);
            let next_src = (next_i as usize) & 1;
            let prev_src = src;
            let prev_h = h;
            let prev_w = w;
            c.f[12] = (rd_f32(c, glow.wrapping_add(GLOW_V2)) * SCALE_127_5).0;
            h >>= 1;
            w >>= 1;
            c.sw(frame.wrapping_add(0x10), blur_word as u64);
            c.sw(frame, h as u32 as u64);
            c.sw(frame.wrapping_add(0x18), 4);
            c.sw(frame.wrapping_add(0x08), w as u32 as u64);
            c.sw(frame.wrapping_add(0x20), handle_full);
            let _ = call_full(
                c,
                PS2GFX_EMIT_BLUR_DOWNSAMPLE,
                [
                    this_full,
                    sx(fb_words[prev_src]),
                    sx(prev_h as u32),
                    0,
                    0,
                    sx(prev_h as u32),
                    sx(prev_w as u32),
                    sx(fb_words[next_src]),
                ],
            )?;
            src = next_src;
            i = next_i;
            if (i as i64) < 3 {
                if event_due(c) {
                    deliver_event_here(c, LOOP_HEAD);
                }
                continue;
            }
            break;
        }

        if levels[3] != 0 {
            let amount = (rd_f32(c, glow.wrapping_add(GLOW_V4)) * SCALE_127_5).to_i32();
            c.sw(frame, c3 as u64);
            c.sw(frame.wrapping_add(0x08), levels[3] as u32 as u64);
            c.sw(frame.wrapping_add(0x10), amount as u32 as u64);
            c.sw(frame.wrapping_add(0x18), handle_full);
            let _ = call_full(
                c,
                PS2GFX_EMIT_BLOOM_COMPOSITE,
                [
                    this_full,
                    sx(fb_words[src]),
                    sx(h as u32),
                    sx(w as u32),
                    tb_lane,
                    sx(c0 as u32),
                    sx(c1 as u32),
                    sx(c2 as u32),
                ],
            )?;
        }

        let p_word = rd32(c, handle_full as u32) | 0x3000_0000;
        let vt = rd32(c, this.wrapping_add(GM_VIEW_TABLE));
        let delta_w = c.lh(vt.wrapping_add(VIEW_SLOT_WIDTH)) as i16 as i32;
        let fn_w = rd32(c, vt.wrapping_add(VIEW_SLOT_WIDTH + VIEW_SLOT_FN));
        let width1 = call_full(
            c,
            fn_w,
            [sx(this.wrapping_add(delta_w as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let off_x_word = (0x1000u32.wrapping_sub(width1 as u32) >> 1).wrapping_shl(4);

        let vt = rd32(c, this.wrapping_add(GM_VIEW_TABLE));
        let delta_h = c.lh(vt.wrapping_add(VIEW_SLOT_HEIGHT)) as i16 as i32;
        let fn_h = rd32(c, vt.wrapping_add(VIEW_SLOT_HEIGHT + VIEW_SLOT_FN));
        let height = call_full(
            c,
            fn_h,
            [sx(this.wrapping_add(delta_h as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        c.sd(p_word.wrapping_add(0x18), 0x0e);
        c.sd(p_word, 0x1000_0003);
        let off_y_diff = 0x1000u32.wrapping_sub(height as u32);
        c.sd(p_word.wrapping_add(0x10), 0x1000_0000_0000_8002);
        let off_y_half = off_y_diff >> 1;
        c.sd(p_word.wrapping_add(0x08), 0);
        let off_y_word = off_y_half.wrapping_shl(4);

        let vt = rd32(c, this.wrapping_add(GM_VIEW_TABLE));
        let delta_w2 = c.lh(vt.wrapping_add(VIEW_SLOT_WIDTH)) as i16 as i32;
        let fn_w2 = rd32(c, vt.wrapping_add(VIEW_SLOT_WIDTH + VIEW_SLOT_FN));
        let width2 = call_full(
            c,
            fn_w2,
            [sx(this.wrapping_add(delta_w2 as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        let p4 = sx(tbp) | ((((width2 as u32) >> 6) as u64) << 16);
        let p6 = sx(off_x_word) | ((off_y_word as u64) << 32);
        c.sd(p_word.wrapping_add(0x20), p4);
        c.sd(p_word.wrapping_add(0x28), 0x4c);
        c.sd(p_word.wrapping_add(0x30), p6);
        c.sd(p_word.wrapping_add(0x38), 0x18);
        let new_handle = p_word.wrapping_add(0x40) & 0x0fff_ffff;
        c.sw(handle_full as u32, new_handle as u64);

        let tex_man = sx(rd32(c, this.wrapping_add(GM_TEX_MAN)));
        call_full(
            c,
            TEX_MAN_EMIT_PATH3_WINDOW,
            [tex_man, sx(pkt2), 0, 0, 0, 0, 0, 0],
        )
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2gfx_render_bloom(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2gfx_render_bloom(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0036_c790,
    a_ps2gfx_render_bloom,
    "PS2GraphicsMan_RenderBloom",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's own gate word and magic.
    const GATE: u32 = DATA + 0x3820;
    const MAGIC: u32 = 0x5e25_0013;

    /// This module's private fixture block, inside `DATA + 0xb8_0000 .. DATA + 0xbc_0000`.
    const FIX: u32 = DATA + 0xb8_0000;
    const RESULT: u32 = FIX;
    const COUNT: u32 = FIX + 0x10;
    const JOURNAL: u32 = FIX + 0x100;
    const OBJ: u32 = FIX + 0x4000;
    const VT: u32 = FIX + 0x10000;
    const HANDLE: u32 = FIX + 0x10100;
    const PKT: u32 = FIX + 0x20000;
    const PKT2: u32 = FIX + 0x22000;

    /// The four legacy callees are gated fakes: with the gate set they journal the register
    /// call lanes their real callees read (`t0`..`t3` as whole 64-bit words, plus the outgoing
    /// stack-argument words `sp+0..sp+0x20`), answer `ret`, and return; with the gate clear they
    /// run the generated body. The journal is compared as RAM, so it checks arguments the
    /// boundary trace does not record.
    macro_rules! bloom_fake {
        ($name:ident, $gen:path, $addr:expr, $tcount:expr, $slots:expr, $ret:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let n = c.bus.read32(COUNT);
                c.bus.write32(COUNT, n.wrapping_add(1));
                if n < 64 {
                    let base = JOURNAL.wrapping_add(n.wrapping_mul(0x40));
                    c.bus.write32(base, $addr);
                    for (i, r) in [T0, T1, T2, T3].into_iter().take($tcount).enumerate() {
                        c.bus
                            .write64(base.wrapping_add(8 + 8 * i as u32), c.g[r][0]);
                    }
                    let sp = c.g[SP][0] as u32;
                    for i in 0..$slots {
                        let w = c.bus.read32(sp.wrapping_add(8 * i));
                        c.bus.write32(base.wrapping_add(0x28 + 4 * i), w);
                    }
                }
                c.g[V0][0] = $ret;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    bloom_fake!(
        fake_blur_downsample,
        ssx3_ee::s12::f_0036b9d8__generated,
        0x0036_b9d8,
        4,
        5,
        0u64
    );
    bloom_fake!(
        fake_blended_fill,
        ssx3_ee::s12::f_0036c188__generated,
        0x0036_c188,
        3,
        0,
        0u64
    );
    bloom_fake!(
        fake_bloom_composite,
        ssx3_ee::s12::f_0036c398__generated,
        0x0036_c398,
        4,
        4,
        0u64
    );
    bloom_fake!(
        fake_path3_window,
        ssx3_ee::s12::f_00368138__generated,
        0x0036_8138,
        0,
        0,
        0xdead_beef_cafe_f00d
    );

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036B9D8),
                fake_blur_downsample,
                prev_cell(fake_blur_downsample),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036C188),
                fake_blended_fill,
                prev_cell(fake_blended_fill),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036C398),
                fake_bloom_composite,
                prev_cell(fake_bloom_composite),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00368138),
                fake_path3_window,
                prev_cell(fake_path3_window),
            );
        });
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

    fn unit(r: &mut Rng, nonzero: bool, edge: bool) -> u32 {
        if !nonzero {
            return 0;
        }
        if edge {
            r.edge_f32()
        } else {
            (0.3 + (r.next_u32() % 700) as f32 / 1000.0).to_bits()
        }
    }

    fn varied(r: &mut Rng) -> u32 {
        match r.next_u32() % 4 {
            0 => r.edge_f32(),
            1 => 0,
            2 => (0.3 + (r.next_u32() % 700) as f32 / 1000.0).to_bits(),
            _ => r.edge_f32(),
        }
    }

    fn delta_for(r: &mut Rng, sel: u32) -> i16 {
        match sel % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        arm();
        r
    }

    fn bloom_map(_c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        // `PS2GraphicsMan_ResetBloomParams` is called directly (native) by the typed body.
        if rec[0] == 0x0036_c740 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0036_c790);
        let group = seed / 32;
        let mask = seed % 16;
        let reset = (seed / 16) % 2 == 1;
        let early = group % 8 == 0;
        let edge = group % 8 == 7;
        let idx: u32 = match group % 5 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 0xffff_ffff,
        };

        // Prefill this file's private scratch and objects so stray writes show.
        fill(c, &mut r, JOURNAL, 0x1000 / 4);
        fill(c, &mut r, OBJ, 0x8000 / 4);
        fill(c, &mut r, VT, 0x100 / 4);
        fill(c, &mut r, HANDLE & !0x3f, 0x80 / 4);
        fill(c, &mut r, PKT, 0x1000 / 4);
        c.bus.write32(COUNT, 0);

        // View method table slots 10 and 11 point into the miss hook.
        let d10 = delta_for(&mut r, seed / 3);
        let d11 = delta_for(&mut r, seed / 5);
        c.bus.write16(VT + VIEW_SLOT_WIDTH, d10 as u16);
        c.bus
            .write32(VT + VIEW_SLOT_WIDTH + VIEW_SLOT_FN, fakes::FAKE);
        c.bus.write16(VT + VIEW_SLOT_HEIGHT, d11 as u16);
        c.bus
            .write32(VT + VIEW_SLOT_HEIGHT + VIEW_SLOT_FN, fakes::FAKE);

        // Manager fields.
        c.bus.write32(OBJ + GM_VIEW_TABLE, VT);
        let zbp = match (seed / 3) % 4 {
            0 => 0,
            1 => r.next_u32() % 0x100,
            2 => 0x8000_0001,
            _ => r.next_u32(),
        };
        c.bus.write32(OBJ + GM_ZBUF_PAGE, zbp);
        let tbp = match (seed / 5) % 4 {
            0 => 0,
            1 => r.next_u32() % 0x1000,
            2 => 0x8000_0000,
            _ => r.next_u32(),
        };
        c.bus.write32(OBJ + GM_TBP, tbp);
        c.bus.write32(
            OBJ + GM_TEX_MAN,
            if (seed / 7) % 2 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32() | 1
            },
        );
        let cols = OBJ.wrapping_add(idx.wrapping_shl(3)).wrapping_add(GM_COLS);
        for k in 0..4u32 {
            c.bus.write16(cols.wrapping_add(2 * k), r.next_u32() as u16);
        }

        // Bloom entry: levels 2/3 and gp+0x1300/0x1304 follow mask bits 2/3 so the branch
        // classes stay deterministic in the non-edge groups even across the reset call.
        let levels = [
            unit(&mut r, mask & 1 != 0, edge),
            unit(&mut r, mask & 2 != 0, edge),
            unit(&mut r, mask & 4 != 0, edge),
            unit(&mut r, mask & 8 != 0, edge),
        ];
        let glow = OBJ
            .wrapping_add(idx.wrapping_mul(GLOW_STRIDE))
            .wrapping_add(GM_GLOWS);
        c.bus.write32(glow.wrapping_add(GLOW_V0), varied(&mut r));
        c.bus.write32(glow.wrapping_add(0x04), r.next_u32());
        c.bus.write32(glow.wrapping_add(GLOW_V2), varied(&mut r));
        c.bus.write32(glow.wrapping_add(GLOW_V3), varied(&mut r));
        c.bus.write32(glow.wrapping_add(GLOW_V4), varied(&mut r));
        c.bus.write32(glow.wrapping_add(GLOW_V5), levels[2]);
        c.bus.write32(glow.wrapping_add(GLOW_V6), levels[3]);

        // gp-relative parameters and the ResetBloomParams defaults.
        c.bus.write32(GAME_GP + 0x12e4, varied(&mut r));
        c.bus.write32(GAME_GP + GP_BLOOM_ALPHA, varied(&mut r));
        c.bus.write32(GAME_GP + 0x12ec, varied(&mut r));
        c.bus.write32(GAME_GP + 0x12f0, varied(&mut r));
        c.bus.write32(GAME_GP + 0x12f4, varied(&mut r));
        c.bus.write32(GAME_GP + GP_BLOOM_LEVEL0, levels[0]);
        c.bus.write32(GAME_GP + GP_BLOOM_LEVEL1, levels[1]);
        c.bus.write32(GAME_GP + 0x1300, levels[2]);
        c.bus.write32(GAME_GP + 0x1304, levels[3]);
        c.bus.write32(GAME_GP + GP_BLOOM_BLUR, varied(&mut r));
        let shift = match (seed / 3) % 9 {
            0 => 0,
            1 => 1,
            2 => 4,
            3 => 10,
            4 => 31,
            5 => 32,
            6 => 0xffff_ffff,
            7 => 0xffff_fff0,
            _ => r.next_u32(),
        };
        c.bus.write32(GAME_GP + GP_BLOOM_SHIFT, shift);
        c.bus.write32(
            GAME_GP + GP_BLOOM_ENABLE,
            if early {
                0
            } else {
                match (seed / 7) % 4 {
                    0 => 1,
                    1 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                }
            },
        );
        c.bus.write32(GAME_GP + GP_BLOOM_RESET, reset as u32);

        let pkt = PKT + 0x100 * (seed % 4);
        c.bus.write32(HANDLE, pkt);

        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 3) | PKT2 as u64;
        c.g[A3][0] = high_bits(&mut r, seed / 5) | HANDLE as u64;
    }

    fn old_render_bloom(c: &mut Cpu) {
        ssx3_ee::s12::f_0036c790__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_render_bloom(c: &mut Cpu) {
        a_ps2gfx_render_bloom(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `PS2GraphicsMan_RenderBloom` boundary: 256 seeds. Seeds with `group % 8 == 0` take the
    /// `D_004A43C8 == 0` early return. The rest cover both `D_004A43CC` values and every 4-bit
    /// level mask: all zero early return, the four first-nonzero arms of the level chain, both
    /// call/skip arms of each of the three loop composites, both final-composite arms, idx
    /// `0..3` and `-1`, edge/unit floats for the `*127.5`/`*16.0`/`cvt.w.s` paths, negative and
    /// edge view-table deltas, high-bit `tbp`/Z-page/tex-man arguments, and whole incoming
    /// `self`/`handle` lanes. Unreached: loop back-edge event delivery (native code charges no
    /// cycles; fixtures never make an event due) and callee unwinds.
    #[test]
    fn ps2gfx_render_bloom_boundary() {
        fakes::boundary_mapped(
            old_render_bloom,
            new_render_bloom,
            256,
            &|c, seed| setup(c, seed),
            bloom_map,
            &[],
        );
    }
}

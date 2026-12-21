//! `particle_25` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-25`): the skinned shadow model drawer, the shadow-char matrix header
//! setter, the transition screen-copy packet, and the render-target texture upload packet.
//!
//! The graphics manager, its render-state stack, the deferred-draw ring, the texture table and
//! the packet storage stay in guest RAM at their real layouts via the named offsets below. Calls
//! into code that is still register-level stay `gcall`/`call_full` calls by address with whole
//! 64-bit argument lanes where the old body leaves them live (`SprStream_BeginBlock`,
//! `SprStream_EndBlockAligned` with its stale `a2`/`a3`, and `TexMan_BuildUploadPacket` with its
//! forwarded `a1`/`a3`), so the call logs match the generated twins'. `SetRenderTargetTexture`
//! keeps the old 0x50-byte frame for the packet-word pointer it lends to `TexMan_BuildUploadPacket`
//! (accepted Rule 4 bridge: one scratch word, written before and read back after the call).
//!
//! Floats: `DrawSkinnedModelShadow`'s colour channels run on [`FpuF32`] in the old `lwc1`/`mul.s`
//! (`* 128.0f`)/`cvt.w.s` order, then reproduce the old sign-extended `mfc1` packing into the
//! 64-bit RGBAQ qword. The other three functions do no float arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent packet-word frame of `SetRenderTargetTexture`), VU0 VF1-4 scratch of the model matrix
//! copies, FPU/GPR leftovers, stale argument registers for callees that ignore them, the
//! `por(3, 0, 0)` 128-bit clear except as the resulting zero high lane of the packet tag, and
//! event back-edge delivery timing (native code charges no cycles; the 60 Hz fixtures never make
//! an event due). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, q, 4)` (0x0038_f668).
const SPR_STREAM_END_ALIGNED: u32 = 0x0038_f668;
/// `TexMan_BuildUploadPacket(texset, id, &p)` (0x0036_7db8).
const TEX_MAN_BUILD_UPLOAD_PACKET: u32 = 0x0036_7db8;

// --- Guest objects and layout offsets. ---------------------------------------------------------

/// `cPS2GraphicsMan` fields.
const GM_RENDER_STATE: u32 = 0x0e84;
const GM_DEFER_MAN: u32 = 0x18f0;
const GM_TEX_TABLE: u32 = 0x18f4;
const GM_MVIF_CURSOR: u32 = 0x5a00;
const GM_TRANSITION_FLAG: u32 = 0x0f44;
const GM_VIEW_WORDS: u32 = 0x5900;
const GM_DISPLAY_WIDTH: u32 = 0x5a54;
const GM_DISPLAY_HEIGHT: u32 = 0x5a58;
const GM_DISPLAY_WIDTH_PAGES: u32 = 0x5a5c;
const GM_ZBUF_PAGE: u32 = 0x5a80;
const GM_FRAMEBUF_PAGE: u32 = 0x5a88;
const GM_MODEL_BONES_GP: u32 = 0x13e8;
const GM_GP_SPR_STREAM: u32 = 0x1384;

/// `cPS2DeferManager` fields and the uncached alias.
const DEFER_COUNT: u32 = 0x00;
const DEFER_RECORDS: u32 = 0x80;
const DEFER_ACTIVE_VIEW: u32 = 0x69cc0;
const DEFER_ACTIVE_PORT: u32 = 0x69cc4;
const DEFER_LIMIT: i64 = 2600;
const UNCACHED_ALIAS: u32 = 0x3000_0000;
const CURSOR_MASK: u32 = 0x0fff_ffff;

/// Render-state record (`0x14` bytes).
const RS_F0: u32 = 0x00;
const RS_F4: u32 = 0x04;
const RS_F8: u32 = 0x08;
const RS_FC: u32 = 0x0c;
const RS_TEX0: u32 = 0x10;
const RS_TEX1: u32 = 0x12;
const RS_BYTES: u32 = 0x14;

/// Deferred draw record fields.
const REC_BUF: u32 = 0x14;
const REC_NEXT: u32 = 0x18;
const REC_KEY: u32 = 0x1c;
const REC_FLAG: u32 = 0x1e;

/// `Model` / skinned-model fields.
const MODEL_GROUP_OFFSET: u32 = 0x20;
const MODEL_PALETTES: u32 = 0x3c;
const MODEL_GROUP_COUNT: u32 = 0x48;
const MODEL_GROUP_STRIDE: u32 = 0x14;
const GROUP_FLAGS: u32 = 0x00;
const GROUP_BATCH_COUNT: u32 = 0x0c;
const GROUP_BATCHES: u32 = 0x10;
const PALETTE_STRIDE: u32 = 0x08;
const PALETTE_BONE_PTR: u32 = 0x04;
const BONE_STRIDE: u32 = 0x40;

/// Loop heads for back-edge event delivery.
const HEAD_GROUP: u32 = 0x0037_b6d8;
const HEAD_BATCH: u32 = 0x0037_b820;
const HEAD_BONE: u32 = 0x0037_b878;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return
/// and left lowered on unwind (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).read_u64_unaligned(c)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).write_u64_unaligned(c, v);
}

/// Copy a 0x14-byte render-state record, all reads before any write (old `ldl`/`ldr`, `lw`,
/// `sdl`/`sdr`, `sw` order).
fn copy_state20(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = rd64_unaligned(c, src);
    let q1 = rd64_unaligned(c, src.wrapping_add(8));
    let w = c.lw(src.wrapping_add(0x10));
    wr64_unaligned(c, dst, q0);
    wr64_unaligned(c, dst.wrapping_add(8), q1);
    c.sw(dst.wrapping_add(0x10), w);
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PS2GraphicsMan_DrawSkinnedModelShadow (0x0037b548). --------------------------------------

#[inline]
fn rs_at(c: &mut Cpu, self_: u32) -> u32 {
    c.lw(self_.wrapping_add(GM_RENDER_STATE)) as u32
}

/// `void PS2GraphicsMan_DrawSkinnedModelShadow(self, Model* model, base, float* colour)`
/// (0x37b548): patch the shadow draw state, then for each flagged model group emit its shadow
/// packet: the fixed header and colour RGBAQ, then per batch the palette's bone matrices and the
/// element chain record, advancing the packet cursor; finally queue the deferred draw record and
/// clear the state's type / w3 fields. Returns the final `v0` leftover.
pub fn ps2_graphics_man_draw_skinned_model_shadow(
    c: &mut Cpu,
    self_: u32,
    model: u32,
    base: u32,
    colour: u32,
) -> u64 {
    // Prologue: packet cursor, render-state field patches.
    let buf = c.lw(self_.wrapping_add(GM_MVIF_CURSOR));
    let mut p = (buf as u32) | UNCACHED_ALIAS;
    let rs = rs_at(c, self_);
    let v = c.lw(rs.wrapping_add(RS_F0)) | 0x30;
    c.sw(rs.wrapping_add(RS_F0), v);

    let rs = rs_at(c, self_);
    let v = (c.lw(rs.wrapping_add(RS_F4)) & 0xffff_ffff_ffff_ff83) | 0x4;
    c.sw(rs.wrapping_add(RS_F4), v);

    let rs = rs_at(c, self_);
    let v = (c.lw(rs.wrapping_add(RS_F4)) & 0xffff_ffff_ffff_f07f) | 0x580;
    c.sw(rs.wrapping_add(RS_F4), v);

    let rs = rs_at(c, self_);
    let v = (c.lw(rs.wrapping_add(RS_F0)) & 0xffff_ffff_f00f_ffff) | 0x0640_0000;
    c.sw(rs.wrapping_add(RS_F0), v);

    let rs = rs_at(c, self_);
    let v = (c.lw(rs.wrapping_add(RS_F4)) & 0xffff_ffff_fe7f_ffff) | 0x0100_0000;
    c.sw(rs.wrapping_add(RS_F4), v);

    let rs = rs_at(c, self_);
    let v = (c.lw(rs.wrapping_add(RS_F4)) & 0xffff_ffff_ffcf_ffff) | 0x0030_0000;
    c.sw(rs.wrapping_add(RS_F4), v);

    let rs = rs_at(c, self_);
    let v = (c.lw(rs.wrapping_add(RS_F4)) & 0xffff_ffff_fff0_0fff) | 0x0001_4000;
    c.sw(rs.wrapping_add(RS_F4), v);

    let rs = rs_at(c, self_);
    c.sh(rs.wrapping_add(RS_TEX0), 0xffff);
    let rs = rs_at(c, self_);
    c.sh(rs.wrapping_add(RS_TEX1), 0xffff);

    let group_offset = c.lw(model.wrapping_add(MODEL_GROUP_OFFSET));
    let ngroups = c.lh(model.wrapping_add(MODEL_GROUP_COUNT)) as i64;
    let mut group = base.wrapping_add(group_offset as u32);
    if ngroups > 0 {
        let mut first_batch: u32 = 0;
        let mut group_idx: i64 = 0;
        loop {
            let flags = c.lw(group.wrapping_add(GROUP_FLAGS)) as u32;
            let next_group = group.wrapping_add(MODEL_GROUP_STRIDE);
            let next_group_idx = sx((group_idx as u32).wrapping_add(1)) as i64;
            if flags & 1 != 0 {
                // Fixed 0x40-byte shadow header at the current packet cursor.
                let a0 = {
                    let t = 0x5000_0002u64;
                    ((t << 16) | 0x1100) << 16
                };
                let a1 = (0x1000_0000u64 << 32) | 0x8001;
                let hdr = p;
                c.sd(hdr, 0x1000_0003);
                c.sd(hdr.wrapping_add(8), 0);
                c.sd(hdr.wrapping_add(0x10), 0);
                c.sd(hdr.wrapping_add(0x18), a0);
                c.sd(hdr.wrapping_add(0x20), a1);
                c.sd(hdr.wrapping_add(0x28), 0xe);

                // Colour RGBAQ through the FPU (`* 128.0f`, `cvt.w.s`) in the old order.
                let k = FpuF32(0x4300_0000);
                let col2 = FpuF32(rd_guest32(c, colour.wrapping_add(8)));
                let col3 = FpuF32(rd_guest32(c, colour.wrapping_add(0xc)));
                let col1 = FpuF32(rd_guest32(c, colour.wrapping_add(4)));
                let m2 = col2 * k;
                let col0 = FpuF32(rd_guest32(c, colour));
                let m3 = col3 * k;
                let m1 = col1 * k;
                let m0 = col0 * k;
                let i2 = m2.to_i32();
                let i3 = m3.to_i32();
                let i1 = m1.to_i32();
                let i0 = m0.to_i32();
                let g2 = sx(i2 as u32);
                let g3 = sx(i3 as u32);
                let g1 = sx(i1 as u32);
                let g0 = sx(i0 as u32);
                let mut v0 = g2 << 8;
                let v1 = g3 << 16;
                v0 |= g1;
                v0 |= v1;
                let alpha = 0x3f80_0000u64 << 32;
                v0 |= g0 << 24;
                v0 |= alpha;
                c.sd(hdr.wrapping_add(0x30), v0);
                c.sd(hdr.wrapping_add(0x38), 1);

                let palettes = c.lw(model.wrapping_add(MODEL_PALETTES));
                let next_p = p.wrapping_add(0x40);
                let nbatch_word = c.lw(group.wrapping_add(GROUP_BATCH_COUNT));
                let palette_start = (palettes as u32).wrapping_add(first_batch.wrapping_shl(3));
                let nbatch = nbatch_word as i64;
                p = next_p;
                if nbatch > 0 {
                    let t7 = 0x1400_000e_1400_0010u64;
                    let s4 = 1u64 << 60;
                    let s3 = 0x0100_0101u64;
                    let s2 = 0x6001_03ffu64;
                    let s5 = 0x1000_0000u64;
                    let s1 = 0x5000_0000u64;
                    let _t3 = 0x6c00_0011u64;
                    let mut palette = palette_start;
                    let mut batch_idx: i64 = 0;
                    loop {
                        let n_word = c.lw(palette) as u32;
                        let n = n_word as i32 as i64;
                        let next_batch_idx = sx((batch_idx as u32).wrapping_add(1)) as i64;
                        let cur_p = p;
                        let next_palette = palette.wrapping_add(PALETTE_STRIDE);
                        let hi_word = (n_word.wrapping_shl(18) | 0x6c00_0011) as u64;
                        let v0a = hi_word << 32 | s3;
                        let v1a = sx(n_word.wrapping_shl(2).wrapping_add(2)) | s5;
                        let t4 = (batch_idx as u32).wrapping_shl(3);
                        let bones = c.lw(self_.wrapping_add(GM_MODEL_BONES_GP)) as u32;
                        let indices = c.lw(palette.wrapping_add(PALETTE_BONE_PTR)) as u32;
                        c.sd(cur_p, v1a);
                        c.sd(cur_p.wrapping_add(0x18), v0a);
                        c.sd(cur_p.wrapping_add(8), 0);
                        c.sd(cur_p.wrapping_add(0x10), s4);
                        let mut cur = cur_p.wrapping_add(0x20);
                        if n <= 0 {
                            // Skip the bone copy loop.
                        } else {
                            let mut idx_ptr = indices;
                            let mut remaining = n;
                            loop {
                                let bone_index = c.lw(idx_ptr) as u32;
                                let src = (bone_index.wrapping_shl(6)).wrapping_add(bones);
                                let q0 = c.bus.read128(src);
                                let q1 = c.bus.read128(src.wrapping_add(0x10));
                                let q2 = c.bus.read128(src.wrapping_add(0x20));
                                let q3 = c.bus.read128(src.wrapping_add(0x30));
                                c.bus.write128(cur, q0);
                                c.bus.write128(cur.wrapping_add(0x10), q1);
                                c.bus.write128(cur.wrapping_add(0x20), q2);
                                c.bus.write128(cur.wrapping_add(0x30), q3);
                                cur = cur.wrapping_add(BONE_STRIDE);
                                remaining = sx((remaining as u32).wrapping_sub(1)) as i64;
                                let more = remaining != 0;
                                idx_ptr = idx_ptr.wrapping_add(4);
                                if more {
                                    if event_due(c) {
                                        deliver_event_here(c, HEAD_BONE);
                                    }
                                    continue;
                                } else {
                                    break;
                                }
                            }
                        }
                        // Batch count / start record, then the element chain word.
                        c.sd(cur.wrapping_add(8), t7);
                        let q = ((n_word as u64) << 32) | s2;
                        c.sd(cur, q);
                        cur = cur.wrapping_add(0x10);
                        p = cur;
                        let batches = c.lw(group.wrapping_add(GROUP_BATCHES)) as u32;
                        let batch_at = (batches).wrapping_add(t4);
                        let elem = c.lw(batch_at) as u32;
                        let elem_word = c.lwu(elem) as u64;
                        let chain = (elem_word << 32) | s1;
                        c.sd(p, chain);
                        c.sd(p.wrapping_add(8), 0);
                        p = p.wrapping_add(0x10);
                        let count_now = c.lw(group.wrapping_add(GROUP_BATCH_COUNT)) as i64;
                        batch_idx = next_batch_idx;
                        let more = (batch_idx as i64) < count_now;
                        palette = next_palette;
                        if more {
                            if event_due(c) {
                                deliver_event_here(c, HEAD_BATCH);
                            }
                            continue;
                        } else {
                            break;
                        }
                    }
                }
            }
            let nbatch_tail = c.lw(group.wrapping_add(GROUP_BATCH_COUNT)) as u32;
            first_batch = first_batch.wrapping_add(nbatch_tail);
            group = next_group;
            group_idx = next_group_idx;
            let ng = c.lh(model.wrapping_add(MODEL_GROUP_COUNT)) as i64;
            if group_idx < ng {
                if event_due(c) {
                    deliver_event_here(c, HEAD_GROUP);
                }
                continue;
            } else {
                break;
            }
        }
    }

    // Deferred record / packet cursor epilogue.
    let p_final = p & CURSOR_MASK;
    let defer = c.lw(self_.wrapping_add(GM_DEFER_MAN)) as u32;
    let rs_t0 = c.lw(self_.wrapping_add(GM_RENDER_STATE)) as u32;
    c.sw(self_.wrapping_add(GM_MVIF_CURSOR), p_final as u64);
    let ring_count = c.lw(defer);
    if (ring_count as i64) < DEFER_LIMIT {
        let key_base = defer;
        let rs8 = (c.lw(rs_t0.wrapping_add(RS_F8)) & 0xffff_ffff_ffff_ffe0)
            | (c.lw(key_base.wrapping_add(DEFER_ACTIVE_PORT)) & 0x1f);
        c.sw(rs_t0.wrapping_add(RS_F8), rs8);
        let count2 = c.lw(defer) as u32;
        let matrix = c.lw(key_base.wrapping_add(DEFER_ACTIVE_VIEW));
        let rec = ((defer.wrapping_add(DEFER_RECORDS)) | UNCACHED_ALIAS)
            .wrapping_add(count2.wrapping_shl(7));
        c.sw(
            defer.wrapping_add(DEFER_COUNT),
            sx(count2.wrapping_add(1)) as u64,
        );
        copy_state20(c, rs_t0, rec);
        c.sh(rec.wrapping_add(REC_FLAG), 1);
        c.sw(rec.wrapping_add(REC_NEXT), p_final as u64);
        c.sw(rec.wrapping_add(REC_BUF), buf as u64);
        c.sh(rec.wrapping_add(REC_KEY), matrix);
    }

    let cur = c.lw(self_.wrapping_add(GM_MVIF_CURSOR)) as u32;
    let rs_a0 = c.lw(self_.wrapping_add(GM_RENDER_STATE)) as u32;
    let next = cur.wrapping_add(0x10);
    c.sw(self_.wrapping_add(GM_MVIF_CURSOR), sx(next) as u64);
    let rs0 = c.lw(rs_a0.wrapping_add(RS_F0)) & 0xffff_ffff_ffff_fc3f;
    c.sw(rs_a0.wrapping_add(RS_F0), rs0);
    let rs_v1 = c.lw(self_.wrapping_add(GM_RENDER_STATE)) as u32;
    let v0 = c.lw(rs_v1.wrapping_add(RS_FC)) & 0xffff_ffff_c000_0000;
    c.sw(rs_v1.wrapping_add(RS_FC), v0);
    v0
}

#[inline]
fn rd_guest32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn a_ps2_graphics_man_draw_skinned_model_shadow(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v =
        ps2_graphics_man_draw_skinned_model_shadow(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- cPS2GraphicsMan_SetShadowCharMatrices (0x0037ba50). ---------------------------------------

/// `cPS2GraphicsMan_SetShadowCharMatrices(self, mat, a, b)` (0x37ba50): write the shadow
/// char-matrix packet header and the copied matrix / VU quads at the packet cursor, advance the
/// cursor, patch the render state's f0/fC fields, and return the final `v0` leftover.
pub fn ps2_graphics_man_set_shadow_char_matrices(
    c: &mut Cpu,
    self_: u32,
    mat: u32,
    a: u32,
    b: u32,
) -> u64 {
    let buf = c.lw(self_.wrapping_add(GM_MVIF_CURSOR));
    let t0 = buf | UNCACHED_ALIAS as u64;
    let p = t0 as u32;
    c.sd(p, 0x6000_0007);
    c.sd(p.wrapping_add(0x10), 0x1000_0000_0000_0000);
    let t2 = 0xd80cu64 << 47;
    c.sd(p.wrapping_add(0x18), t2);
    c.sd(p.wrapping_add(8), 0);

    let dest = sx((t0 as u32).wrapping_add(0x20)) as u32;
    let q0 = c.bus.read128(mat);
    let q1 = c.bus.read128(mat.wrapping_add(0x10));
    let q2 = c.bus.read128(mat.wrapping_add(0x20));
    let q3 = c.bus.read128(mat.wrapping_add(0x30));
    c.bus.write128(dest, q0);
    c.bus.write128(dest.wrapping_add(0x10), q1);
    c.bus.write128(dest.wrapping_add(0x20), q2);
    c.bus.write128(dest.wrapping_add(0x30), q3);

    let t1 = buf & 0x3fff_ffff;
    let qa = c.bus.read128(a);
    c.bus.write128(p.wrapping_add(0x60), qa);
    let qb = c.bus.read128(b);
    c.bus.write128(p.wrapping_add(0x70), qb);

    let new_ptr = sx((t0 as u32).wrapping_add(0x80)) & CURSOR_MASK as u64;
    let rs = c.lw(self_.wrapping_add(GM_RENDER_STATE)) as u32;
    c.sw(self_.wrapping_add(GM_MVIF_CURSOR), new_ptr);
    let f0 = (c.lw(rs.wrapping_add(RS_F0)) & 0xffff_ffff_ffff_fc3f) | 0x1c0;
    c.sw(rs.wrapping_add(RS_F0), f0);
    let rs2 = c.lw(self_.wrapping_add(GM_RENDER_STATE)) as u32;
    let v0 = (c.lw(rs2.wrapping_add(RS_FC)) & 0xffff_ffff_c000_0000) | (t1 as u64);
    c.sw(rs2.wrapping_add(RS_FC), v0);
    v0
}

fn a_ps2_graphics_man_set_shadow_char_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v =
        ps2_graphics_man_set_shadow_char_matrices(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- DrawTransition (0x0037cc98). --------------------------------------------------------------

/// `void PS2GraphicsMan_DrawTransition(PS2GraphicsMan* gm, tex)` (0x37cc98): push a render state,
/// open a sprite-stream block, build the GIF packet that copies the screen into the transition
/// texture, close the block aligned, queue the deferred record when the ring has room, and pop the
/// state with the transition flag set. Returns the epilogue's whole `v0`.
pub fn draw_transition(c: &mut Cpu, gm: u32, tex: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;

    // Push a copy of the current render state.
    let rs0 = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    copy_state20(c, rs0, rs0.wrapping_add(RS_BYTES));
    let t1 = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    let stream = c.lw(gp.wrapping_add(GM_GP_SPR_STREAM));
    let table = c.lw(gm.wrapping_add(GM_TEX_TABLE));
    c.sw(
        gm.wrapping_add(GM_RENDER_STATE),
        sx(t1.wrapping_add(RS_BYTES)) as u64,
    );
    let id = c.lw(tex.wrapping_add(4)) as u32;
    let v1 = c.lw(t1.wrapping_add(RS_BYTES)) & 0xffff_ffff_ffff_fc3f;
    let t0 = (table as u32).wrapping_add(id.wrapping_shl(2));
    let t3 = c.lw(t0.wrapping_add(8)) as u32;
    c.sw(t1.wrapping_add(RS_BYTES), v1);
    let top = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    let v0 = c.lw(top.wrapping_add(RS_FC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(RS_FC), v0);

    let buf = c.lw(gm.wrapping_add(GM_MVIF_CURSOR));
    let size = c.lw(t3.wrapping_add(0x28));
    let fbp = c.lw(gm.wrapping_add(GM_FRAMEBUF_PAGE));
    let big = (-1i64) < (size as i64);
    let mut s1 = sx((size as u32).wrapping_add(0x1f));
    let s3 = sx((fbp as u32).wrapping_shl(5));
    if big {
        s1 = size;
    }
    let s1 = sx(((s1 as u32 as i32) >> 5) as u32);
    let s2 = c.lw(gm.wrapping_add(GM_DISPLAY_WIDTH_PAGES));
    let s0_zbuf = c.lw(gm.wrapping_add(GM_ZBUF_PAGE));
    let v0 = gcall(
        c,
        SPR_STREAM_BEGIN,
        [stream as u32, buf as u32, 0xffff_ffff, 0],
    )?;

    let dst = v0;
    let a0_pair = 0x5000_0012u64 << 32;
    let mut s0 = ((s0_zbuf | 0x0100_0000) as u32) as u64;
    let s2 = s2.wrapping_shl(14);
    let mut s2 = s3 | s2;
    let a1_aa = 0xaa00u64 << 18;
    let mut a3 = 0x3f80_0000u64 << 32;
    let a2_col = 0x8080_8080u64;
    let t0 = {
        let t = 0xff_0000u64;
        let t = (t << 16) | 0xff;
        t << 16
    };
    let t6 = (0x80u64 << 32) | 0x80;
    let t7 = 0x3b;
    let t8 = 0x5;
    let t9 = 0x80008u64;
    let s7 = 0x3u64;
    let a1_dt = {
        let t = 0xffffu64;
        let t = (t << 16) | 0x1000;
        (t << 16) | 0x1000
    };

    c.sd(dst.wrapping_add(0x18), a0_pair);
    c.sd(dst.wrapping_add(0x10), 0);
    c.bus.write128(dst, 0x1000_0013u128);
    s0 |= 0x8000u64 << 17;
    let dst2 = sx(dst.wrapping_add(0x20)) as u32;
    a3 |= a2_col;
    s2 |= a1_aa;
    let v1_tag = (0x1000_0000u64 << 32) | 0x8011;
    let a2_4e = 0x4eu64;
    let a0_40 = 0x40u64;
    let s1_hi = 0xffffu64 << 32;
    let mut s1_out = s1 | 0x40000;
    let s3_const = 0x14u64;
    let s4_const = 0x6u64;
    let s5_const = 0x116u64;
    let s6_const = 0x1u64;
    let t1_const = 0x30000u64;
    let t2_const = 0x47u64;
    let t3_const = 0x18u64;
    let t4_const = 0x2au64;
    let t5_const = 0x42u64;

    c.sd(dst2.wrapping_add(8), 0xe);
    c.sd(dst2.wrapping_add(0x10), s1_out);
    c.sd(dst2.wrapping_add(0x18), 0x4c);
    c.sd(dst2, v1_tag);
    c.sd(dst2.wrapping_add(0x20), s0);
    c.sd(dst2.wrapping_add(0x28), a2_4e);
    c.sd(dst2.wrapping_add(0x30), t0);
    c.sd(dst2.wrapping_add(0x40), t1_const);
    c.sd(dst2.wrapping_add(0xb0), a3);
    c.sd(dst2.wrapping_add(0x48), t2_const);
    c.sd(dst2.wrapping_add(0x58), t3_const);
    c.sd(dst2.wrapping_add(0x60), t4_const);
    c.sd(dst2.wrapping_add(0x68), t5_const);
    c.sd(dst2.wrapping_add(0x70), t6);
    c.sd(dst2.wrapping_add(0x78), t7);
    c.sd(dst2.wrapping_add(0x88), s3_const);
    c.sd(dst2.wrapping_add(0x90), s2);
    c.sd(dst2.wrapping_add(0x98), s4_const);
    c.sd(dst2.wrapping_add(0xa0), s5_const);
    c.sd(dst2.wrapping_add(0xb8), s6_const);
    c.sd(dst2.wrapping_add(0x38), a0_40);
    c.sd(dst2.wrapping_add(0x50), 0);
    c.sd(dst2.wrapping_add(0x80), 0);
    c.sd(dst2.wrapping_add(0xa8), 0);
    s1_out = s1_hi;

    let dst3 = sx(dst2.wrapping_add(0xc0)) as u32;
    let height = c.lw(gm.wrapping_add(GM_DISPLAY_HEIGHT));
    let width = c.lw(gm.wrapping_add(GM_DISPLAY_WIDTH));
    let mut v1 = sx((height as u32).wrapping_shl(4));
    c.sd(dst3, t9);
    let mut a0 = sx((width as u32).wrapping_shl(4));
    v1 = sx((v1 as u32).wrapping_sub(8));
    v1 = v1.wrapping_shl(16);
    a0 = sx((a0 as u32).wrapping_sub(8));
    a0 |= v1;
    c.sd(dst3.wrapping_add(0x10), s1_out);
    c.sd(dst3.wrapping_add(8), s7);
    c.sd(dst3.wrapping_add(0x18), t8);
    c.sd(dst3.wrapping_add(0x20), a0);
    c.sd(dst3.wrapping_add(0x30), a1_dt);
    c.sd(dst3.wrapping_add(0x28), s7);
    c.sd(dst3.wrapping_add(0x38), t8);

    let dst4 = sx(dst3.wrapping_add(0x40)) as u32;
    c.sd(dst4.wrapping_add(8), 0x3f);
    let end_ptr = sx(dst4.wrapping_add(0x20)) as u32;
    c.sd(dst4, 0);

    let x0 = c.lhu(gm.wrapping_add(GM_VIEW_WORDS)) as u32;
    let w = c.lhu(gm.wrapping_add(GM_VIEW_WORDS + 4)) as u32;
    let mut v1s = sx(x0.wrapping_sub(1));
    let y0_early = c.lhu(gm.wrapping_add(GM_VIEW_WORDS + 2));
    v1s = sx((v1s as u32).wrapping_add(w));
    let t1s = c.lhu(gm.wrapping_add(GM_VIEW_WORDS + 6));
    let x0b = c.lhu(gm.wrapping_add(GM_VIEW_WORDS));
    v1s = v1s.wrapping_shl(16);
    let y0 = c.lhu(gm.wrapping_add(GM_VIEW_WORDS + 2));
    let mut a3_sc = sx((y0_early as u32).wrapping_sub(1));
    a3_sc = sx((a3_sc as u32).wrapping_add(t1s as u32));
    let scissor = x0b | v1s | (y0.wrapping_shl(32)) | a3_sc.wrapping_shl(48);
    let a3_call = a3_sc.wrapping_shl(48);
    c.sd(dst4.wrapping_add(0x18), 0x40);
    c.sd(dst4.wrapping_add(0x10), scissor);

    let stream2 = c.lw(gp.wrapping_add(GM_GP_SPR_STREAM));
    let end = sx(end_ptr) as u64;
    let next = call_full(
        c,
        SPR_STREAM_END_ALIGNED,
        [stream2, end, 4, a3_call, 0, 0, 0, 0],
    )?;
    let t1_next = next as u32;
    let defer = c.lw(gm.wrapping_add(GM_DEFER_MAN)) as u32;
    c.sw(gm.wrapping_add(GM_MVIF_CURSOR), t1_next as u64);
    let ring_count = c.lw(defer);
    let rs = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    if (ring_count as i64) < DEFER_LIMIT {
        let key_base = defer;
        let rs8 = (c.lw(rs.wrapping_add(RS_F8)) & 0xffff_ffff_ffff_ffe0)
            | (c.lw(key_base.wrapping_add(DEFER_ACTIVE_PORT)) & 0x1f);
        let a2_base = sx(defer.wrapping_add(DEFER_RECORDS)) | UNCACHED_ALIAS as u64;
        c.sw(rs.wrapping_add(RS_F8), rs8);
        let count = c.lw(defer) as u32;
        let matrix = c.lw(key_base.wrapping_add(DEFER_ACTIVE_VIEW));
        let rec = (a2_base as u32).wrapping_add(count.wrapping_shl(7));
        c.sw(
            defer.wrapping_add(DEFER_COUNT),
            sx(count.wrapping_add(1)) as u64,
        );
        copy_state20(c, rs, rec);
        c.sw(rec.wrapping_add(REC_NEXT), t1_next as u64);
        c.sw(rec.wrapping_add(REC_BUF), buf as u64);
        c.sh(rec.wrapping_add(REC_KEY), matrix);
        c.sh(rec.wrapping_add(REC_FLAG), 0);
    }

    let cur = c.lw(gm.wrapping_add(GM_MVIF_CURSOR));
    let rs_e = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    let next_v0 = sx((cur as u32).wrapping_add(0x10));
    c.sw(gm.wrapping_add(GM_TRANSITION_FLAG), 1);
    let popped = sx(rs_e.wrapping_sub(RS_BYTES));
    c.sw(gm.wrapping_add(GM_MVIF_CURSOR), next_v0);
    c.sw(gm.wrapping_add(GM_RENDER_STATE), popped);
    Ok(next_v0)
}

fn a_draw_transition(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = draw_transition(c, arg(c, 0), arg(c, 1));
    done_ret(c, ra, r.map(|v| v));
}

// --- PS2GraphicsMan_SetRenderTargetTexture (0x0037d348). ---------------------------------------

/// `void SetRenderTargetTexture(PS2GraphicsMan* gm, int id)` (0x37d348): build the upload packet
/// through `TexMan_BuildUploadPacket` using a one-word stack frame, store the next masked packet
/// cursor, then, below 2600 queued records, patch the render state's f8 scissor bits and write the
/// deferred record; always advance the cursor by 0x10 and return 1.
pub fn ps2_graphics_man_set_render_target_texture(
    c: &mut Cpu,
    gm: u32,
    id_full: u64,
    a3_full: u64,
) -> R<u64> {
    with_frame(c, 0x50, |c, frame| -> R<u64> {
        let buf = c.lw(gm.wrapping_add(GM_MVIF_CURSOR));
        let texset = c.lw(gm.wrapping_add(GM_TEX_TABLE));
        let header = buf | UNCACHED_ALIAS as u64;
        c.sw(frame, header);
        call_full(
            c,
            TEX_MAN_BUILD_UPLOAD_PACKET,
            [texset, id_full, sx(frame), a3_full, 0, 0, 0, 0],
        )?;
        let v1 = c.lw(frame);
        let t1 = (v1 & CURSOR_MASK as u64) as u32;
        let defer = c.lw(gm.wrapping_add(GM_DEFER_MAN)) as u32;
        let rs = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
        c.sw(gm.wrapping_add(GM_MVIF_CURSOR), t1 as u64);
        let ring_count = c.lw(defer);
        if (ring_count as i64) < DEFER_LIMIT {
            let key_base = defer;
            let rs8 = (c.lw(rs.wrapping_add(RS_F8)) & 0xffff_ffff_ffff_ffe0)
                | (c.lw(key_base.wrapping_add(DEFER_ACTIVE_PORT)) & 0x1f);
            let a2_base = sx(defer.wrapping_add(DEFER_RECORDS)) | UNCACHED_ALIAS as u64;
            c.sw(rs.wrapping_add(RS_F8), rs8);
            let count = c.lw(defer) as u32;
            let matrix = c.lw(key_base.wrapping_add(DEFER_ACTIVE_VIEW));
            let rec = (a2_base as u32).wrapping_add(count.wrapping_shl(7));
            c.sw(
                defer.wrapping_add(DEFER_COUNT),
                sx(count.wrapping_add(1)) as u64,
            );
            copy_state20(c, rs, rec);
            c.sw(rec.wrapping_add(REC_BUF), buf as u64);
            c.sw(rec.wrapping_add(REC_NEXT), t1 as u64);
            c.sh(rec.wrapping_add(REC_KEY), matrix);
            c.sh(rec.wrapping_add(REC_FLAG), 0);
        }
        let cur = c.lw(gm.wrapping_add(GM_MVIF_CURSOR));
        let next = sx((cur as u32).wrapping_add(0x10));
        c.sw(gm.wrapping_add(GM_MVIF_CURSOR), next);
        Ok(1)
    })
}

fn a_ps2_graphics_man_set_render_target_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_set_render_target_texture(c, arg(c, 0), arg64(c, 1), arg64(c, 3));
    done_ret(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_b548,
        a_ps2_graphics_man_draw_skinned_model_shadow,
        "PS2GraphicsMan_DrawSkinnedModelShadow",
    ),
    (
        0x0037_ba50,
        a_ps2_graphics_man_set_shadow_char_matrices,
        "cPS2GraphicsMan_SetShadowCharMatrices",
    ),
    (0x0037_cc98, a_draw_transition, "DrawTransition"),
    (
        0x0037_d348,
        a_ps2_graphics_man_set_render_target_texture,
        "SetRenderTargetTexture",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_25`).
    const GATE: u32 = DATA + 0x3a20;
    const MAGIC: u32 = 0x5e25_0033;

    /// This module's private fixture range: `DATA + 0x138_0000 .. DATA + 0x13c_0000`.
    const F: u32 = DATA + 0x138_0000;
    const RESULT: u32 = F;
    const CTRL_CALLS: u32 = F + 0x10;
    const CTRL_UNWIND: u32 = F + 0x14;
    const UNWIND_PC: u32 = 0x00de_ad00;

    /// The real live DeferMan allocation (`render.md`); its key words sit at `+0x69cc0/+0x69cc4`.
    const LIVE_DEFER: u32 = 0x0080_95f0;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CTRL_CALLS, 0);
        c.bus.write32(CTRL_UNWIND, u32::MAX);
        r
    }

    fn seed_ring(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let count = match seed % 5 {
            0 => 2600 + (seed % 50),
            1 => 2599,
            _ => seed % 8,
        };
        c.bus.write32(LIVE_DEFER + 0x00, count);
        c.bus.write32(LIVE_DEFER + 0x69cc0, r.next_u32());
        c.bus.write32(LIVE_DEFER + 0x69cc4, r.next_u32());
        if count < 2600 {
            let rec = LIVE_DEFER + 0x80 + count * 0x80;
            fill(c, r, rec, 0x20 / 4);
        }
    }

    // --- PS2GraphicsMan_DrawSkinnedModelShadow. ----------------------------------------------
    // Leaf. Branches: model group count <= 0 (0, -1, -2) skipping the loop; positive counts with
    // group flag bit 0 clear/set; nbatch <= 0 skipping the batch loop and 1..3 batches; palette
    // bone count 0 skipping the copy loop and 1..4 bones with 1-element and multiple-element copy
    // loops; ring count below 2600 (record written, including at 2599) and at/above 2600 (skipped);
    // colour channels random and edge floats (sign-extended packing). Event back-edges are never
    // due at 60 Hz.

    const SHADOW_SELF: u32 = F + 0x1000;
    const SHADOW_RS: u32 = F + 0x4000;
    const SHADOW_MODEL: u32 = F + 0x4100;
    const SHADOW_COLOUR: u32 = F + 0x4200;
    const SHADOW_BASE: u32 = F + 0x4300;
    const SHADOW_GROUPS: u32 = F + 0x5000;
    const SHADOW_PALETTES: u32 = F + 0x6000;
    const SHADOW_BATCHES: u32 = F + 0x7000;
    const SHADOW_ELEMS: u32 = F + 0x8000;
    const SHADOW_BONES: u32 = F + 0x9000;
    const SHADOW_INDICES: u32 = F + 0xa000;
    const SHADOW_PKT: u32 = F + 0x20000;

    fn shadow_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0037_b548);
        fill(c, &mut r, SHADOW_SELF, 0x2000 / 4);
        fill(c, &mut r, SHADOW_RS, 0x20 / 4);
        fill(c, &mut r, SHADOW_MODEL, 0x100 / 4);
        fill(c, &mut r, SHADOW_BASE, 0x100 / 4);
        fill(c, &mut r, SHADOW_GROUPS, 0x200 / 4);
        fill(c, &mut r, SHADOW_PALETTES, 0x200 / 4);
        fill(c, &mut r, SHADOW_BATCHES, 0x200 / 4);
        fill(c, &mut r, SHADOW_ELEMS, 0x200 / 4);
        fill(c, &mut r, SHADOW_BONES, 0x400 / 4);
        fill(c, &mut r, SHADOW_INDICES, 0x400 / 4);
        fill(c, &mut r, SHADOW_COLOUR, 4);
        fill(c, &mut r, SHADOW_PKT, 0x4000 / 4);
        seed_ring(c, &mut r, seed);

        let ngroups: i16 = match seed % 8 {
            0 => 0,
            1 => -1,
            2 => -2,
            _ => 1 + ((seed / 8) % 5) as i16,
        };
        c.bus.write16(SHADOW_MODEL + 0x48, ngroups as u16);
        c.bus.write32(SHADOW_MODEL + 0x3c, SHADOW_PALETTES);
        c.bus
            .write32(SHADOW_MODEL + 0x20, SHADOW_GROUPS.wrapping_sub(SHADOW_BASE));
        c.bus.write32(SHADOW_SELF + 0x13e8, SHADOW_BONES);
        c.bus.write32(SHADOW_SELF + 0xe84, SHADOW_RS);
        c.bus.write32(SHADOW_SELF + 0x18f0, LIVE_DEFER);
        let pkt0 = SHADOW_PKT + ((r.next_u32() & 0x7f0) & !0xf);
        c.bus.write32(SHADOW_SELF + 0x5a00, pkt0);
        for i in 0..4u32 {
            let v = if seed % 7 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            c.bus.write32(SHADOW_COLOUR + 4 * i, v);
        }
        let mut total_batches = 0u32;
        for g in 0..ngroups.max(0) as u32 {
            let g_addr = SHADOW_GROUPS + 0x14 * g;
            let flags = if (seed + g) % 3 == 0 {
                r.next_u32() & !1
            } else {
                r.next_u32() | 1
            };
            let nbatch = match (seed / 3 + g) % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 1 + r.next_u32() % 3,
            };
            c.bus.write32(g_addr, flags);
            c.bus.write32(g_addr + 0xc, nbatch);
            let batches = SHADOW_BATCHES + 0x40 * g;
            c.bus.write32(g_addr + 0x10, batches);
            for b in 0..nbatch {
                let batch = batches + 8 * b;
                let elem = SHADOW_ELEMS + 4 * total_batches;
                c.bus.write32(batch, elem);
                c.bus.write32(batch + 4, r.next_u32());
                let pal = SHADOW_PALETTES + 8 * total_batches;
                let n = match (seed + total_batches) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 1 + r.next_u32() % 4,
                };
                c.bus.write32(pal, n);
                let idx = SHADOW_INDICES + 0x20 * total_batches;
                c.bus.write32(pal + 4, idx);
                for j in 0..n {
                    c.bus.write32(idx + 4 * j, r.next_u32() % 6);
                }
                total_batches += 1;
            }
        }
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | SHADOW_SELF as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | SHADOW_MODEL as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | SHADOW_BASE as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | SHADOW_COLOUR as u64;
    }

    fn old_shadow(c: &mut Cpu) {
        ssx3_ee::s12::f_0037b548__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_shadow(c: &mut Cpu) {
        a_ps2_graphics_man_draw_skinned_model_shadow(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_draw_skinned_model_shadow_boundary() {
        fakes::boundary_mapped(
            old_shadow,
            new_shadow,
            200,
            &|c, seed| shadow_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GraphicsMan_SetShadowCharMatrices. ----------------------------------------------
    // Leaf. Branch: single straight-line path; masks of the render-state f0/fC fields, packet
    // header/cursor masking and the copied matrix/quads are varied over 32 seeds.

    const MAT_SELF: u32 = F + 0x1000;
    const MAT_RS: u32 = F + 0x4000;
    const MAT_M: u32 = F + 0x5000;
    const MAT_A: u32 = F + 0x5100;
    const MAT_B: u32 = F + 0x5200;
    const MAT_PKT: u32 = F + 0x20000;

    fn shadow_mat_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0037_ba50);
        fill(c, &mut r, MAT_SELF, 0x2000 / 4);
        fill(c, &mut r, MAT_RS, 0x20 / 4);
        fill(c, &mut r, MAT_M, 0x40 / 4);
        fill(c, &mut r, MAT_A, 0x10 / 4);
        fill(c, &mut r, MAT_B, 0x10 / 4);
        fill(c, &mut r, MAT_PKT, 0x400 / 4);
        let p = MAT_PKT + ((r.next_u32() & 0x1f0) & !0xf);
        c.bus.write32(MAT_SELF + 0x5a00, p);
        c.bus.write32(MAT_SELF + 0xe84, MAT_RS);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | MAT_SELF as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | MAT_M as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | MAT_A as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | MAT_B as u64;
    }

    fn old_shadow_mat(c: &mut Cpu) {
        ssx3_ee::s12::f_0037ba50__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_shadow_mat(c: &mut Cpu) {
        a_ps2_graphics_man_set_shadow_char_matrices(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_set_shadow_char_matrices_boundary() {
        fakes::boundary_mapped(
            old_shadow_mat,
            new_shadow_mat,
            48,
            &|c, seed| shadow_mat_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Shared gated callee fakes for DrawTransition and SetRenderTargetTexture. -------------

    fn fake_call(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CTRL_CALLS);
        c.bus.write32(CTRL_CALLS, n.wrapping_add(1));
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if n == c.bus.read32(CTRL_UNWIND) {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_spr_begin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_begin),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        fake_call(c, 0x0038_f460);
    }

    fn fake_spr_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_end),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        fake_call(c, 0x0038_f668);
    }

    fn fake_tex_upload(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_upload),
                ssx3_ee::s12::f_00367db8__generated,
            );
        }
        fake_call(c, 0x0036_7db8);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_spr_begin,
                prev_cell(fake_spr_begin),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_spr_end,
                prev_cell(fake_spr_end),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367DB8),
                fake_tex_upload,
                prev_cell(fake_tex_upload),
            );
        });
    }

    // --- DrawTransition. ----------------------------------------------------------------------
    // Branches: texture size >= 0 (no bias) and negative (with the +0x1f bias); ring count below
    // 2600 (record written) and at/above 2600 (skipped); no unwind, unwind at BeginBlock and unwind
    // at EndBlockAligned; texture ids 0..3 and scissor halfwords with and without 16-bit wrap.

    const DT_GM: u32 = F + 0x1000;
    const DT_RS: u32 = F + 0x9000;
    const DT_TBL: u32 = F + 0xa000;
    const DT_TEX: u32 = F + 0xb000;
    const DT_ARGS: u32 = F + 0xc000;
    const DT_PKT: u32 = F + 0x20000;

    fn transition_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0037_cc98);
        c.bus.write32(GATE, MAGIC);
        let unwind = match seed % 12 {
            0 => 0,
            1 => 1,
            _ => u32::MAX,
        };
        c.bus.write32(CTRL_UNWIND, unwind);
        fill(c, &mut r, DT_GM, 0x6000 / 4);
        fill(c, &mut r, DT_RS, 0x40 / 4);
        fill(c, &mut r, DT_TBL, 0x100 / 4);
        fill(c, &mut r, DT_TEX, 0x400 / 4);
        fill(c, &mut r, DT_ARGS, 0x10 / 4);
        fill(c, &mut r, DT_PKT, 0x400 / 4);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(DT_ARGS + 4, seed % 4);
        for i in 0..4u32 {
            let entry = DT_TEX + 0x40 * i;
            c.bus.write32(DT_TBL + 8 + 4 * i, entry);
            let size = match (seed as u32 + i) % 10 {
                0 => (-64i32) as u32,
                1 => (-1i32) as u32,
                2 => 0,
                3 => 1,
                4 => 31,
                5 => 32,
                6 => 33,
                7 => 0x7fff_ffff,
                8 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(entry + 0x28, size);
        }
        c.bus.write32(DT_GM + 0xe84, DT_RS);
        c.bus.write32(DT_GM + 0x18f4, DT_TBL);
        c.bus.write32(DT_GM + 0x18f0, LIVE_DEFER);
        let buf = DT_PKT + ((r.next_u32() & 0xff0) & !0xf);
        c.bus.write32(DT_GM + 0x5a00, buf);
        c.bus.write32(DT_GM + 0x5a54, r.next_u32());
        c.bus.write32(DT_GM + 0x5a58, r.next_u32());
        c.bus.write32(DT_GM + 0x5a5c, r.next_u32());
        c.bus.write32(DT_GM + 0x5a80, r.next_u32());
        c.bus.write32(DT_GM + 0x5a88, r.next_u32());
        c.bus.write32(GAME_GP + 0x1384, DT_PKT + 0x1000);
        seed_ring(c, &mut r, seed);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | DT_GM as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | DT_ARGS as u64;
    }

    fn old_transition(c: &mut Cpu) {
        ssx3_ee::s12::f_0037cc98__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_transition(c: &mut Cpu) {
        a_draw_transition(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn draw_transition_boundary() {
        install_fakes();
        fakes::boundary(old_transition, new_transition, 96, &|c, seed| {
            transition_setup(c, seed)
        });
    }

    // --- SetRenderTargetTexture. --------------------------------------------------------------
    // Branches: ring count below 2600 (record written, including 2599) and at/above 2600
    // (skipped); builder unwind and normal return; incoming whole 64-bit a1/a3 lanes and the
    // stack pointer passed as a2.

    const RTT_GM: u32 = F + 0x1000;
    const RTT_RS: u32 = F + 0x4000;
    const RTT_PKT: u32 = F + 0x20000;

    fn render_target_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0037_d348);
        c.bus.write32(GATE, MAGIC);
        c.bus
            .write32(CTRL_UNWIND, if seed % 9 == 0 { 0 } else { u32::MAX });
        fill(c, &mut r, RTT_GM, 0x2000 / 4);
        fill(c, &mut r, RTT_RS, 0x40 / 4);
        fill(c, &mut r, RTT_PKT, 0x400 / 4);
        c.bus.write32(GATE, MAGIC);
        c.bus
            .write32(RTT_GM + 0x5a00, RTT_PKT + ((r.next_u32() & 0xff0) & !0xf));
        let texset = match seed % 4 {
            0 => r.next_u32() | 0x8000_0000,
            1 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        c.bus.write32(RTT_GM + 0x18f4, texset);
        c.bus.write32(RTT_GM + 0x18f0, LIVE_DEFER);
        c.bus.write32(RTT_GM + 0xe84, RTT_RS);
        seed_ring(c, &mut r, seed);
        let hi1 = match seed % 4 {
            0 => 0u64,
            1 => 0xdead_beef_u64 << 32,
            2 => 0xffff_ffff_u64 << 32,
            _ => (r.next_u32() as u64) << 32,
        };
        let hi3 = match (seed / 4) % 4 {
            0 => 0u64,
            1 => 0xdead_beef_u64 << 32,
            2 => 0xffff_ffff_u64 << 32,
            _ => (r.next_u32() as u64) << 32,
        };
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | RTT_GM as u64;
        c.g[A1][0] = hi1 | r.next_u32() as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A3][0] = hi3 | r.next_u32() as u64;
    }

    fn old_render_target(c: &mut Cpu) {
        ssx3_ee::s12::f_0037d348__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_render_target(c: &mut Cpu) {
        a_ps2_graphics_man_set_render_target_texture(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_set_render_target_texture_boundary() {
        install_fakes();
        fakes::boundary(old_render_target, new_render_target, 64, &|c, seed| {
            render_target_setup(c, seed)
        });
    }
}

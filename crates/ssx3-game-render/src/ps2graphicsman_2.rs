//! `ps2graphicsman_2` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-ps2graphicsman-2`): the texture loader, the graphics-manager texture-name
//! cache lookup and the temp-VRAM-heap initialiser (`TexMan_LoadTexture`,
//! `PS2GraphicsMan_GetTextureByName`, `TexMan_InitTempHeap`).
//!
//! The texture manager, its texture-info and VRAM-heap records, the graphics manager's texture
//! cache and shape-bank list, and the v-table entries stay in guest RAM at their real layouts,
//! reached through the named offsets below. Calls to the remaining register-level callees go
//! through `call_full` by address with whole 64-bit argument lanes and keep their whole 64-bit
//! `v0`. `PS2GraphicsMan_GetTextureByName` keeps the old `0x80`-byte scratch frame: the first
//! bytes are the typed-filled 4-character key buffer lent to `strcmp` and `strcpy` (accepted
//! Rule 4 bridge: filled by typed code, only read by the callees, never read back).
//!
//! Floats: none. The switch cases are embedded (`tex_load_fmt_psm`, `tex_load_psm_bpp`,
//! `tex_load_page_dims`), the same cases the old jump tables held. The `plzcw` log-2 sequence is
//! reproduced bit for bit in Rust, including the sign-bit inversion and zero input.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the key buffer frame), scratch/v0 register leftovers before calls, stale argument registers
//! for callees that ignore them, and event back-edge delivery timing in the 60 Hz fixtures.
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// The bytes of a texture name the loader's callees read (a `cFont` name is 32 bytes).
const NAME_WINDOW: u32 = 32;
/// `TexMan_AllocNBTexInfo(TexMan*)` (0x0036_7150).
const TEX_LOAD_NB_ALLOC: u32 = 0x0036_7150;
/// `TexMan_AllocBTexInfo(TexMan*, int)` (0x0036_7260).
const TEX_LOAD_B_ALLOC: u32 = 0x0036_7260;
/// `strncpy(dst, src, n)` (0x0041_6ce0).
const TEX_LOAD_STRNCPY: u32 = 0x0041_6ce0;
/// `operator new(size, tag, flags, align)` (0x0031_7e30).
const TEX_LOAD_NEW: u32 = 0x0031_7e30;
/// `EA_MemCopy(dst, src, size)` (0x003e_6574).
const TEX_LOAD_MEMCOPY: u32 = 0x003e_6574;
/// `VramHeap_Alloc(heap, size, id, a3, t0, t1)` (0x0036_6ce0).
const TEX_LOAD_VRAM_ALLOC: u32 = 0x0036_6ce0;
/// `TexMan_CopyToTempTex(TexMan*, tTexInfo*)` (0x0036_6e90).
const TEX_LOAD_COPY_TO_TEMP: u32 = 0x0036_6e90;

/// `strcmp(a, b)` (0x0041_65a8).
const STRCMP: u32 = 0x0041_65a8;
/// `strcpy(dst, src)` (0x0041_66f4).
const STRCPY: u32 = 0x0041_66f4;
/// `SHPS_FindEntryByName(bank, name)` (0x003b_3900).
const SHPS_FIND_ENTRY_BY_NAME: u32 = 0x003b_3900;
/// `VramHeap_Init(heap, a1, a2, owners)` (0x0036_5e40).
const VRAM_HEAP_INIT: u32 = 0x0036_5e40;

// --- Guest layouts, field offsets and constants. -----------------------------------------------

/// `tTexInfo` fields.
mod tex_load_info {
    pub const OWNED: u32 = 0x00;
    pub const NAME: u32 = 0x04;
    pub const FORMAT: u32 = 0x0c;
    pub const DATA_BYTES: u32 = 0x10;
    pub const VRAM_BYTES: u32 = 0x14;
    pub const BPP: u32 = 0x18;
    pub const PIXELS: u32 = 0x1c;
    pub const CLUT: u32 = 0x20;
    pub const MIPS: u32 = 0x24;
    pub const VRAM_BLOCK: u32 = 0x28;
    pub const UNUSED_2C: u32 = 0x2c;
    pub const VRAM_NODE: u32 = 0x30;
    pub const UNUSED_34: u32 = 0x34;
    pub const TEX0: u32 = 0x38;
    pub const TEX1: u32 = 0x40;
    pub const MIPTBP1: u32 = 0x48;
    pub const MIPTBP2: u32 = 0x50;
}

/// `TexMan` fields used by the loader.
mod tex_load_man {
    pub const SLOTS: u32 = 0x08;
    pub const ALLOC_FLAGS: u32 = 0x1f58;
    pub const VRAM_HEAP: u32 = 0x1f60;
    pub const VRAM_NODES: u32 = 0x3f50;
    pub const T8_LIMIT: u32 = 0x6344;
}

/// `PS2GraphicsMan` texture cache and shape-bank fields.
const GM_TEX_CACHE: u32 = 0x280;
const GM_TEX_CACHE_COUNT: u32 = 0xe80;
const GM_SHAPE_BANK_COUNT: u32 = 0x278;
const GM_SHAPE_BANKS: u32 = 0x27c;
const GM_VTABLE: u32 = 0x10d8;
const GM_VTABLE_SLOT: u32 = 0x170;
const GM_VTABLE_FN: u32 = 0x174;
const CACHE_STRIDE: u32 = 0x0c;

/// The global texture-name string passed to the shape-load virtual method.
const D_004A41A0: u32 = 0x004a_41a0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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
/// lowered on an unwind (the old prologue/epilogue).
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

/// `fmt < 13` -> GS PSM; formats outside the table use PSMCT32 (0).
fn tex_load_fmt_psm(fmt: u64) -> u64 {
    match fmt {
        2 => 0x02,
        8 => 0x01,
        9 | 10 => 0x13,
        11 | 12 => 0x14,
        _ => 0x00,
    }
}

/// GS PSM (`< 0x3b`) -> bits per pixel; PSMs outside the switch are 0.
fn tex_load_psm_bpp(psm: u64) -> u64 {
    match psm {
        0x00 | 0x01 | 0x30 | 0x31 => 0x20,
        0x02 | 0x0a | 0x32 | 0x3a => 0x10,
        0x13 | 0x1b => 0x08,
        0x14 | 0x24 | 0x2c => 0x04,
        _ => 0,
    }
}

/// The page (width, height) for a `bpp - 4` table index (`< 0x1d`), else 64x32.
fn tex_load_page_dims(idx: u64) -> (u64, u64) {
    let case = if idx < 0x1d {
        match idx {
            0 => 0,
            4 => 1,
            11 | 12 => 2,
            _ => 3,
        }
    } else {
        3
    };
    const DIMS: [(u64, u64); 4] = [(0x80, 0x80), (0x80, 0x40), (0x40, 0x40), (0x40, 0x20)];
    DIMS[case]
}

/// The `plzcw`-based `texLog2` sequence used by the loader (low word only, sign-extended).
fn tex_load_log2(x: u32) -> u64 {
    let y = if (x as i32) < 0 { !x } else { x };
    let lzc = y.leading_zeros().saturating_sub(1).min(31);
    sx((lzc ^ 0x1f).wrapping_sub(1))
}

// --- TexMan_LoadTexture (0x367440). ------------------------------------------------------------

/// `int TexMan_LoadTexture(TexMan* man, void* pixels, const char* name, int w, int h, int mips,
/// int fmt, int clutFmt, void* clut, int vramMode, int owned, int id)` (0x0036_7440; the last
/// four arguments are on the caller's stack at `sp`): allocate or pick the texture slot, name
/// it, compute the format-derived PSM and bits per pixel, the mip data and VRAM sizes, copy or
/// reference the pixels and CLUT, build the GS TEX0/TEX1/MIPTBP images, reserve VRAM for modes
/// 1 and 3, and for PSMT8 either swizzle into a temporary copy or retag TEX0 as T8H. Returns the
/// slot id (`-1` for an invalid PSM).
pub fn tex_man_load_texture(
    c: &mut Cpu,
    man: u32,
    pixels: u64,
    name: u32,
    w: u64,
    h: u64,
    mips: u64,
    fmt: u64,
    clut_fmt: u64,
) -> R<u32> {
    use tex_load_info as ti;
    use tex_load_man as tm;
    let stack = c.g[SP][0] as u32;
    let id_word = rd32(c, stack.wrapping_add(0x18));

    let slot_id: u32 = if (id_word as i32) >= 0 {
        call_full(
            c,
            TEX_LOAD_B_ALLOC,
            [sx(man), sx(id_word), 0, 0, 0, 0, 0, 0],
        )?;
        id_word
    } else {
        let v = call_full(c, TEX_LOAD_NB_ALLOC, [sx(man), 0, 0, 0, 0, 0, 0, 0])?;
        v as u32
    };
    let tex = rd32(
        c,
        man.wrapping_add(slot_id.wrapping_shl(2))
            .wrapping_add(tm::SLOTS),
    );
    // A font hands its name (`cFont+0x64`) here: the copy reads through the pointer.
    c.peek_span(name, NAME_WINDOW, |c| {
        call_full(
            c,
            TEX_LOAD_STRNCPY,
            [sx(tex.wrapping_add(ti::NAME)), sx(name), 8, 0, 0, 0, 0, 0],
        )
    })?;

    let owned_word = rd32(c, stack.wrapping_add(0x10));
    c.sw(tex.wrapping_add(ti::UNUSED_34), u64::MAX);
    c.sw(tex.wrapping_add(ti::OWNED), sx(owned_word));
    c.sw(tex.wrapping_add(ti::FORMAT), sx(fmt as u32));
    c.sw(tex.wrapping_add(ti::VRAM_BLOCK), u64::MAX);
    c.sw(tex.wrapping_add(ti::VRAM_NODE), u64::MAX);
    c.sw(tex.wrapping_add(ti::UNUSED_2C), u64::MAX);
    c.sw(tex.wrapping_add(ti::MIPS), sx(mips as u32));

    let psm: u64 = if fmt < 0xd { tex_load_fmt_psm(fmt) } else { 0 };
    let bpp: u64 = if psm < 0x3b { tex_load_psm_bpp(psm) } else { 0 };
    c.sw(tex.wrapping_add(ti::BPP), sx(bpp as u32));
    if (bpp as i64) <= 0 {
        return Ok(u32::MAX);
    }

    let w_minus1 = sx((w as u32).wrapping_sub(1));
    let h_minus1 = sx((h as u32).wrapping_sub(1));
    let w_plus_3f = sx((w as u32).wrapping_add(0x3f));
    let bpp_lt9 = ((bpp as i64) < 9) as u64;
    let mips_shift = mips.wrapping_shl(32);
    let mut data_bytes: u64 = 0;
    let mut vram_bytes: u64 = 0;
    let clut_val: u64;

    if pixels != 0 {
        if (mips as i64) >= 0 {
            let mut level: u64 = 0;
            loop {
                let lv = (level as u32) & 31;
                let t1 = sx((w as u32) >> lv);
                let t2 = sx((h as u32) >> lv);
                let mut v1 = sx((t1 as u32).wrapping_mul(t2 as u32));
                let t0 = sx((bpp as u32).wrapping_sub(4));
                let a3 = (t0 < 0x1d) as u64;
                v1 = sx((v1 as u32).wrapping_mul(bpp as u32));
                let a0 = ((u64::MAX as i64) < (v1 as i64)) as u64;
                let mut v0 = sx((v1 as u32).wrapping_add(7));
                if a0 != 0 {
                    v0 = v1;
                }
                v0 = sx(((v0 as u32) as i32 >> 3) as u32);
                let a1 = ((0xffi64) < (v0 as i64)) as u64;
                if a1 == 0 {
                    v0 = 0x100;
                }
                data_bytes = sx((data_bytes as u32).wrapping_add(v0 as u32));

                let idx = if a3 != 0 { t0 } else { u64::MAX };
                let (pw, ph) = tex_load_page_dims(idx);
                let mut a1w = pw;
                let mut v1h = ph;
                let c1 = ((t1 as i64) < (a1w as i64)) as u64;
                let c0 = ((t2 as i64) < (v1h as i64)) as u64;
                if c1 == 0 {
                    a1w = t1;
                }
                if c0 == 0 {
                    v1h = t2;
                }
                let mut v1 = sx((a1w as u32).wrapping_mul(v1h as u32));
                level = sx((level as u32).wrapping_add(1));
                let more = ((mips as i64) < (level as i64)) as u64;
                v1 = sx((v1 as u32).wrapping_mul(bpp as u32));
                let a0b = ((u64::MAX as i64) < (v1 as i64)) as u64;
                let mut v0b = sx((v1 as u32).wrapping_add(7));
                if a0b != 0 {
                    v0b = v1;
                }
                v0b = sx(((v0b as u32) as i32 >> 3) as u32);
                let v1r = sx(0u32.wrapping_sub(v0b as u32)) & 0xff;
                let v0r = sx((v0b as u32).wrapping_add(v1r as u32));
                vram_bytes = sx((vram_bytes as u32).wrapping_add(v0r as u32));
                if more != 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0036_75e0);
                }
            }
        }
        let owned = c.lw(tex.wrapping_add(ti::OWNED));
        c.sw(tex.wrapping_add(ti::VRAM_BYTES), sx(vram_bytes as u32));
        c.sw(tex.wrapping_add(ti::DATA_BYTES), sx(data_bytes as u32));
        if owned != 0 {
            let flags = c.lw(man.wrapping_add(tm::ALLOC_FLAGS));
            let a2 = sx((flags as u32) | 0x0500_0000);
            let p = c.peek_span(name, NAME_WINDOW, |c| {
                call_full(c, TEX_LOAD_NEW, [data_bytes, sx(name), a2, 0, 0, 0, 0, 0])
            })?;
            c.sw(tex.wrapping_add(ti::PIXELS), p);
            call_full(c, TEX_LOAD_MEMCOPY, [p, pixels, data_bytes, 0, 0, 0, 0, 0])?;
            clut_val = c.lw(stack);
        } else {
            c.sw(tex.wrapping_add(ti::PIXELS), pixels);
            clut_val = c.lw(stack);
        }
    } else {
        let bpp_m4 = sx((bpp as u32).wrapping_sub(4));
        c.sw(tex.wrapping_add(ti::PIXELS), 0);
        let in_range = (bpp_m4 < 0x1d) as u64;
        c.sw(tex.wrapping_add(ti::DATA_BYTES), 0);
        let idx = if in_range != 0 { bpp_m4 } else { u64::MAX };
        let (pw, ph) = tex_load_page_dims(idx);
        let mut a2w = pw;
        let mut a0h = ph;
        let c1 = ((h as i64) < (a0h as i64)) as u64;
        let c0 = ((w as i64) < (a2w as i64)) as u64;
        if c1 == 0 {
            a0h = h;
        }
        if c0 == 0 {
            a2w = w;
        }
        let a0 = sx((a2w as u32).wrapping_mul(a0h as u32));
        let a0b = sx((a0 as u32).wrapping_mul(bpp as u32));
        let v1m1 = ((u64::MAX as i64) < (a0b as i64)) as u64;
        let mut v0c = sx((a0b as u32).wrapping_add(7));
        if v1m1 != 0 {
            v0c = a0b;
        }
        v0c = sx(((v0c as u32) as i32 >> 3) as u32);
        let v1r = sx(0u32.wrapping_sub(v0c as u32)) & 0xff;
        let v0r = sx((v0c as u32).wrapping_add(v1r as u32));
        c.sw(tex.wrapping_add(ti::VRAM_BYTES), sx(v0r as u32));
        clut_val = c.lw(stack);
    }

    let mut entry_size: u64 = 0;
    let mut has_clut = false;
    if clut_val != 0 {
        let is1 = clut_fmt == 1;
        let lt2 = ((clut_fmt as i64) < 2) as u64;
        if is1 {
            entry_size = 4;
        } else {
            entry_size = 0;
            if lt2 == 0 && clut_fmt == 2 {
                entry_size = 2;
            }
        }
        has_clut = entry_size != 0;
    }
    if has_clut {
        let fmt_tex = rd32(c, tex.wrapping_add(ti::FORMAT));
        let mut entries: u64 = 0x100;
        let v0_diff = sx(fmt_tex.wrapping_sub(0xb));
        let owned_c = c.lw(tex.wrapping_add(ti::OWNED));
        let cmp = (1u64 < v0_diff) as u64;
        if cmp == 0 {
            entries = 0x10;
        }
        if owned_c != 0 {
            let flags = c.lw(man.wrapping_add(tm::ALLOC_FLAGS));
            let a2 = sx((flags as u32) | 0x0500_0000);
            let p = c.peek_span(name, NAME_WINDOW, |c| {
                call_full(c, TEX_LOAD_NEW, [0x400, sx(name), a2, 0, 0, 0, 0, 0])
            })?;
            let size = sx((entries as u32).wrapping_mul(entry_size as u32));
            let clut_now = c.lw(stack);
            c.sw(tex.wrapping_add(ti::CLUT), p);
            call_full(c, TEX_LOAD_MEMCOPY, [p, clut_now, size, 0, 0, 0, 0, 0])?;
        } else {
            let clut_now = c.lw(stack);
            c.sw(tex.wrapping_add(ti::CLUT), clut_now);
        }
    } else {
        c.sw(tex.wrapping_add(ti::CLUT), 0);
    }

    let mut t0_lcm: u64 = 0;
    let t2_l: u64 = 0;
    let mut t1_k: u64 = sx(0xffff_ff47u32);
    let mut a3_mmin: u64 = 5;
    if mips == 0 {
        t0_lcm = 1;
        t1_k = 0;
        a3_mmin = 1;
    }

    let lw2 = tex_load_log2(w_minus1 as u32);
    let lh2 = tex_load_log2(h_minus1 as u32);
    let cpsm: u64 = if clut_fmt == 2 { 2 } else { 0 };

    let a0 = sx((lw2 as u32).wrapping_add(1)).wrapping_shl(26);
    let v1 = sx((lh2 as u32).wrapping_add(1)).wrapping_shl(30);
    let mut v0 = sx((w_plus_3f as u32) >> 6);
    v0 = v0.wrapping_shl(32) >> 18;
    let a1 = psm.wrapping_shl(20);
    v0 |= a1;
    v0 |= a0;
    v0 |= v1;
    let a0c = 0x8000u64 << 19;
    v0 |= a0c;
    let v1c = cpsm << 51;
    let mut a2_tex0 = v0 | v1c;
    if bpp_lt9 != 0 {
        a2_tex0 |= 0x8000u64 << 46;
    }
    let a0_tex1 = a3_mmin.wrapping_shl(6) | 0x20;
    let v0_l = t2_l.wrapping_shl(19);
    let mut v1_tex1 = mips_shift >> 30;
    v1_tex1 |= t0_lcm;
    c.sd(tex.wrapping_add(ti::TEX0), a2_tex0);
    v1_tex1 |= a0_tex1;
    v1_tex1 |= v0_l;
    v1_tex1 |= t1_k.wrapping_shl(32);
    c.sd(tex.wrapping_add(ti::TEX1), v1_tex1);

    if mips != 0 {
        let width = |add: u32, shift: u32| -> u64 { sx((w as u32).wrapping_add(add) >> shift) };
        let v0 = width(0x7f, 7).wrapping_shl(32) >> 18;
        let v1 = width(0x3ff, 10).wrapping_shl(32) >> 18;
        let a2 = width(0xff, 8).wrapping_shl(34);
        let a3 = width(0x7ff, 11).wrapping_shl(34);
        let a0 = width(0x1ff, 9).wrapping_shl(54);
        let a1 = width(0xfff, 12).wrapping_shl(54);
        let mip1 = v0 | a2 | a0;
        let mip2 = v1 | a3 | a1;
        c.sd(tex.wrapping_add(ti::MIPTBP1), mip1);
        c.sd(tex.wrapping_add(ti::MIPTBP2), mip2);
    }

    let mode1 = c.lw(stack.wrapping_add(8));
    let mode2 = c.lw(stack.wrapping_add(8));
    let reserve = mode1 == 1 || mode2 == 3;
    if reserve {
        let three = mode1 != 1;
        let mut a1 = c.lw(tex.wrapping_add(ti::VRAM_BYTES));
        let a0 = sx(man.wrapping_add(tm::VRAM_HEAP));
        let a2 = sx(slot_id);
        if three {
            a1 = sx((a1 as u32).wrapping_add(0x2000));
        }
        let v0 = call_full(
            c,
            TEX_LOAD_VRAM_ALLOC,
            [a0, a1, a2, u64::MAX, u64::MAX, 1, 0, 0],
        )?;
        let nodes = c.lw(man.wrapping_add(tm::VRAM_NODES));
        let prod = sx((0x1cu32).wrapping_mul(v0 as u32));
        let node_at = sx((nodes as u32).wrapping_add(prod as u32));
        let flags0 = c.lw(node_at as u32);
        if three {
            let flags = flags0 | 0x22;
            let a2v = sx(((flags as u32) as i32 >> 8) as u32);
            c.sw(node_at as u32, flags);
            let a0v = sx(0u32.wrapping_sub(a2v as u32));
            c.sw(tex.wrapping_add(ti::VRAM_NODE), sx(v0 as u32));
            let a0m = sx((a0v as u32) & 0x1f);
            let a2r = sx((a2v as u32).wrapping_add(a0m as u32));
            c.sw(tex.wrapping_add(ti::VRAM_BLOCK), a2r);
        } else {
            let flags = flags0 | 2;
            c.sw(node_at as u32, flags);
            let v1 = sx(((flags as u32) as i32 >> 8) as u32);
            c.sw(tex.wrapping_add(ti::VRAM_NODE), sx(v0 as u32));
            c.sw(tex.wrapping_add(ti::VRAM_BLOCK), v1);
        }
    }

    let owned_final = c.lw(tex.wrapping_add(ti::OWNED)) != 0;
    let fmt_final = c.lw(tex.wrapping_add(ti::FORMAT));
    if fmt_final == 9 {
        let mut retag = true;
        let mut tex0_val: u64 = 0;
        if owned_final {
            let limit = c.lw(man.wrapping_add(tm::T8_LIMIT));
            let vram_b = c.lw(tex.wrapping_add(ti::VRAM_BYTES));
            let cmp = ((limit as i64) < (vram_b as i64)) as u64;
            let mode_t8 = c.lw(stack.wrapping_add(8));
            if cmp != 0 {
                if mode_t8 == 0 {
                    call_full(
                        c,
                        TEX_LOAD_COPY_TO_TEMP,
                        [sx(man), sx(tex), 0, 0, 0, 0, 0, 0],
                    )?;
                    retag = false;
                } else {
                    tex0_val = c.ld(tex.wrapping_add(ti::TEX0));
                }
            } else {
                tex0_val = c.ld(tex.wrapping_add(ti::TEX0));
            }
        } else {
            tex0_val = c.ld(tex.wrapping_add(ti::TEX0));
        }
        if retag {
            let v = (tex0_val & 0xffff_ffff_fc0f_ffffu64) | 0x01b0_0000u64;
            c.sd(tex.wrapping_add(ti::TEX0), v);
        }
    }
    Ok(slot_id)
}

// --- PS2GraphicsMan_GetTextureByName (0x3696c8). -----------------------------------------------

/// `int PS2GraphicsMan_GetTextureByName(PS2GraphicsMan* this, const char* name)` (0x0036_96c8):
/// copy at most four characters of `name` into the key buffer, look it up in the 12-byte-entry
/// texture cache (`this+0x280`, count at `+0xe80`), otherwise append a new entry, search the
/// shape banks (`+0x278` count, `+0x27c` array) with `SHPS_FindEntryByName` and create the
/// texture through v-table slot 46 (`+0x170`) or store `-1`. Returns the entry's handle.
pub fn ps2_graphics_man_get_texture_by_name(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    with_frame(c, 0x80, |c, buf| -> R<u32> {
        let first = c.lb(name);
        let mut src = name;
        if first != 0 {
            let mut dst = buf;
            let mut byte = c.lbu(src) as u8;
            loop {
                src = sx(src.wrapping_add(1)) as u32;
                c.sb(dst, byte as u64);
                let next = c.lb(src);
                let done = next == 0;
                dst = dst.wrapping_add(1);
                if done {
                    break;
                }
                let diff = src.wrapping_sub(name);
                let v0 = sx(diff);
                if !((v0 as i64) < 4i64) {
                    break;
                }
                byte = c.lbu(src) as u8;
                if event_due(c) {
                    deliver_event_here(c, 0x0036_9700);
                }
            }
        }
        let len = src.wrapping_sub(name);
        let term = buf.wrapping_add(len);
        c.sb(term, 0);

        let count0 = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT)) as i64;
        if count0 > 0 {
            let mut entry = this.wrapping_add(GM_TEX_CACHE);
            let mut name_at = this.wrapping_add(GM_TEX_CACHE + 4);
            let mut idx: i64 = 0;
            loop {
                let n = call_full(c, STRCMP, [sx(buf), sx(name_at), 0, 0, 0, 0, 0, 0])?;
                if n != 0 {
                    let cnt = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT)) as i64;
                    idx = sx((idx as u32).wrapping_add(1)) as i64;
                    entry = entry.wrapping_add(CACHE_STRIDE);
                    let more = idx < cnt;
                    name_at = name_at.wrapping_add(CACHE_STRIDE);
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, 0x0036_9748);
                        }
                        continue;
                    }
                    break;
                } else {
                    return Ok(rd32(c, entry));
                }
            }
        }

        let count = rd32(c, this.wrapping_add(GM_TEX_CACHE_COUNT));
        let dst = this
            .wrapping_add(count.wrapping_mul(CACHE_STRIDE))
            .wrapping_add(GM_TEX_CACHE + 4);
        call_full(c, STRCPY, [sx(dst), sx(buf), 0, 0, 0, 0, 0, 0])?;

        let banks0 = c.lw(this.wrapping_add(GM_SHAPE_BANK_COUNT)) as i64;
        if banks0 > 0 {
            let mut idx: i64 = 0;
            let mut count_for_name = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT));
            loop {
                let bank_list = rd32(c, this.wrapping_add(GM_SHAPE_BANKS));
                // The list can be a typed object's (a model's `texture_files`): read through a peek.
                let at = bank_list.wrapping_add((idx as u32).wrapping_mul(4));
                let bank = c.peek_span(at, 4, |c| rd32(c, at));
                let name_ptr = this
                    .wrapping_add((count_for_name as u32).wrapping_mul(CACHE_STRIDE))
                    .wrapping_add(GM_TEX_CACHE + 4);
                let r = call_full(
                    c,
                    SHPS_FIND_ENTRY_BY_NAME,
                    [sx(bank), sx(name_ptr), 0, 0, 0, 0, 0, 0],
                )?;
                if r != 0 {
                    let vt = rd32(c, this.wrapping_add(GM_VTABLE));
                    let delta = c.lh(vt.wrapping_add(GM_VTABLE_SLOT)) as u32;
                    let method = rd32(c, vt.wrapping_add(GM_VTABLE_FN));
                    let this_adj = sx(this.wrapping_add(delta));
                    let handle = call_full(
                        c,
                        method,
                        [this_adj, r, sx(D_004A41A0), 0, 1, u64::MAX, 0, 0],
                    )?;
                    let c1 = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT));
                    let entry1 = this
                        .wrapping_add(GM_TEX_CACHE)
                        .wrapping_add((c1 as u32).wrapping_mul(CACHE_STRIDE));
                    c.sw(entry1, handle);
                    let c2 = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT));
                    let newc = sx((c2 as u32).wrapping_add(1));
                    let entry2 = this
                        .wrapping_add(GM_TEX_CACHE)
                        .wrapping_add((c2 as u32).wrapping_mul(CACHE_STRIDE));
                    let ret = rd32(c, entry2);
                    c.sw(this.wrapping_add(GM_TEX_CACHE_COUNT), newc);
                    return Ok(ret);
                }
                let banks = c.lw(this.wrapping_add(GM_SHAPE_BANK_COUNT)) as i64;
                idx = sx((idx as u32).wrapping_add(1)) as i64;
                if idx < banks {
                    count_for_name = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT));
                    if event_due(c) {
                        deliver_event_here(c, 0x0036_97b0);
                    }
                } else {
                    break;
                }
            }
        }

        let c1 = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT));
        let entry1 = this
            .wrapping_add(GM_TEX_CACHE)
            .wrapping_add((c1 as u32).wrapping_mul(CACHE_STRIDE));
        c.sw(entry1, u64::MAX);
        let c2 = c.lw(this.wrapping_add(GM_TEX_CACHE_COUNT));
        let newc = sx((c2 as u32).wrapping_add(1));
        let entry2 = this
            .wrapping_add(GM_TEX_CACHE)
            .wrapping_add((c2 as u32).wrapping_mul(CACHE_STRIDE));
        let ret = rd32(c, entry2);
        c.sw(this.wrapping_add(GM_TEX_CACHE_COUNT), newc);
        Ok(ret)
    })
}

// --- TexMan_InitTempHeap (0x367340). -----------------------------------------------------------

/// `void TexMan_InitTempHeap(TexMan* this)` (0x0036_7340): initialise the temp VRAM heap at
/// `this + 0x4350` with the owners array at `this + 8`, forwarding the caller's whole `a1` and
/// `a2` lanes; returns the callee's whole `v0`.
pub fn tex_man_init_temp_heap(c: &mut Cpu, this: u32, a1: u64, a2: u64) -> R<u64> {
    let heap = sx(this.wrapping_add(0x4350));
    let owners = sx(this.wrapping_add(8));
    call_full(c, VRAM_HEAP_INIT, [heap, a1, a2, owners, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_tex_man_load_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_load_texture(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    if let Ok(id) = r {
        set_ret(c, id);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_get_texture_by_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_get_texture_by_name(c, arg(c, 0), arg(c, 1));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tex_man_init_temp_heap(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_init_temp_heap(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_7440, a_tex_man_load_texture, "TexMan_LoadTexture"),
    (
        0x0036_96c8,
        a_ps2_graphics_man_get_texture_by_name,
        "PS2GraphicsMan_GetTextureByName",
    ),
    (0x0036_7340, a_tex_man_init_temp_heap, "TexMan_InitTempHeap"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::SP as STACK_TOP;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `ps2graphicsman_2`).
    const GATE: u32 = DATA + 0x3ae0;
    const MAGIC: u32 = 0x5e25_003f;
    /// This module's private fixture block, inside `DATA + 0x168_0000 .. DATA + 0x16c_0000`.
    const FIX: u32 = DATA + 0x168_0000;
    const RESULT: u32 = FIX;

    /// The old loader's jump tables (`.rodata`), read by the generated twin in tests.
    const TEX_LOAD_FMT_TABLE: u32 = 0x0049_2090;
    const TEX_LOAD_PAGE_TABLE2: u32 = 0x0049_2240;

    /// A fake callee call: bump the call counter, unwind at the chosen ordinal, otherwise
    /// answer `out` in `v0` and return to `ra`.
    fn fake_step(c: &mut Cpu, ctrl: u32, out: u64) -> bool {
        let n = c.bus.read32(ctrl);
        c.bus.write32(ctrl, n.wrapping_add(1));
        let unwind_at = c.bus.read32(ctrl + 4);
        if n == unwind_at {
            c.g[V0][0] = 0xdead_0000u64 | ((n as u64) << 4);
            c.pc = 0xdead_0000u32 | (n << 4);
            return false;
        }
        c.g[V0][0] = out;
        c.pc = c.g[RA][0] as u32;
        true
    }

    macro_rules! gated_fake {
        ($name:ident, $gen:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $gen);
                }
                $body
            }
        };
    }

    fn publish(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.pc as u64);
    }

    /// Copy the loader's four jump tables (`0x492090..0x4922b4`) from the game image: the
    /// generated twin jumps through them. The typed side alone (a replay or a record) needs none,
    /// and a build without the oracle has no executable to read them from.
    fn tex_load_texture_tables(c: &mut Cpu) {
        if crate::difftest::vectors::replay() {
            return;
        }
        static TABLES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let bytes = TABLES.get_or_init(|| {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../orig/SLUS_207.72");
            let d = std::fs::read(path).expect("orig/SLUS_207.72");
            let u32_at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
            let ph = u32_at(0x1c) as usize;
            let (off, vaddr) = (u32_at(ph + 4) as usize, u32_at(ph + 8));
            let at = off + (TEX_LOAD_FMT_TABLE - vaddr) as usize;
            d[at..at + (TEX_LOAD_PAGE_TABLE2 + 29 * 4 - TEX_LOAD_FMT_TABLE) as usize].to_vec()
        });
        let at = TEX_LOAD_FMT_TABLE as usize;
        c.bus.ram[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for i in 0..16u32 {
            c.bus.write8(at.wrapping_add(i), 0);
        }
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(s.len() as u32), 0);
    }

    // --- TexMan_LoadTexture. -------------------------------------------------------------------

    const LOAD_CTRL: u32 = FIX + 0x100;
    const LOAD_COUNT: u32 = LOAD_CTRL;
    const LOAD_UNWIND: u32 = LOAD_CTRL + 4;
    const LOAD_CURSOR: u32 = LOAD_CTRL + 8;
    const LOAD_NB_SLOT: u32 = LOAD_CTRL + 0x10;
    const LOAD_VH_NODE: u32 = LOAD_CTRL + 0x14;
    const LOAD_JOURNAL: u32 = FIX + 0x180;
    const LOAD_NAME: u32 = FIX + 0x200;
    const LOAD_MAN: u32 = FIX + 0x10000;
    const LOAD_TEX_BASE: u32 = FIX + 0x20000;
    const LOAD_NODES: u32 = FIX + 0x21000;
    const LOAD_PIX_SRC: u32 = FIX + 0x28000;
    const LOAD_CLUT_SRC: u32 = FIX + 0x2f000;
    const LOAD_ALLOC_BASE: u32 = FIX + 0x30000;

    gated_fake!(fake_load_nb, ssx3_ee::s12::f_00367150__generated, |c| {
        let id = c.bus.read32(LOAD_NB_SLOT) as u64;
        let _ = fake_step(c, LOAD_COUNT, id);
    });

    gated_fake!(fake_load_b, ssx3_ee::s12::f_00367260__generated, |c| {
        let _ = fake_step(c, LOAD_COUNT, 0);
    });

    gated_fake!(
        fake_load_strncpy,
        ssx3_ee::s15::f_00416ce0__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            if fake_step(c, LOAD_COUNT, sx(dst)) {
                let mut hit = false;
                for i in 0..n {
                    let b = if hit {
                        0
                    } else {
                        let x = c.bus.read8(src.wrapping_add(i));
                        if x == 0 {
                            hit = true;
                        }
                        x
                    };
                    c.bus.write8(dst.wrapping_add(i), b);
                }
            }
        }
    );

    gated_fake!(fake_load_new, ssx3_ee::s10::f_00317e30__generated, |c| {
        let size = c.g[A0][0] as u32;
        let cur = c.bus.read32(LOAD_CURSOR);
        let bump = ((size.wrapping_add(0xff)) & !0xff).max(0x100);
        c.bus.write32(LOAD_CURSOR, cur.wrapping_add(bump));
        let _ = fake_step(c, LOAD_COUNT, cur as u64);
    });

    gated_fake!(
        fake_load_memcopy,
        ssx3_ee::s14::f_003e6574__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let size = c.g[A2][0] as u32;
            if fake_step(c, LOAD_COUNT, sx(dst)) {
                for i in 0..size {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(dst.wrapping_add(i), b);
                }
            }
        }
    );

    gated_fake!(
        fake_load_vram_alloc,
        ssx3_ee::s12::f_00366ce0__generated,
        |c| {
            for (i, r) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
                c.bus.write64(LOAD_JOURNAL + 8 * i as u32, c.g[r][0]);
            }
            let node = c.bus.read32(LOAD_VH_NODE) as u64;
            let _ = fake_step(c, LOAD_COUNT, node);
        }
    );

    gated_fake!(
        fake_load_copy_to_temp,
        ssx3_ee::s12::f_00366e90__generated,
        |c| {
            let _ = fake_step(c, LOAD_COUNT, 0);
        }
    );

    fn hook_load_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367150),
            fake_load_nb,
            prev_cell(fake_load_nb),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367260),
            fake_load_b,
            prev_cell(fake_load_b),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00366CE0),
            fake_load_vram_alloc,
            prev_cell(fake_load_vram_alloc),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00366E90),
            fake_load_copy_to_temp,
            prev_cell(fake_load_copy_to_temp),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416CE0),
            fake_load_strncpy,
            prev_cell(fake_load_strncpy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_load_new,
            prev_cell(fake_load_new),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_load_memcopy,
            prev_cell(fake_load_memcopy),
        );
    }

    fn old_load(c: &mut Cpu) {
        ssx3_ee::s12::f_00367440__generated(c);
        publish(c);
    }

    fn new_load(c: &mut Cpu) {
        a_tex_man_load_texture(c);
        publish(c);
    }

    fn setup_load(c: &mut Cpu, seed: u32) {
        hook_load_fakes();
        let mut r = fakes::machine(c, seed, 0x0036_7440, 0);
        c.pc = 0x0036_7440;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        tex_load_texture_tables(c);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);

        let mut fmt: u64 = match (seed / 2) % 16 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 6,
            7 => 7,
            8 => 8,
            9 | 10 => 9,
            11 => 10,
            12 => 11,
            13 => 12,
            14 => 13,
            _ => 0x1_0000_0002,
        };
        let sizes = [8u32, 16, 32, 64];
        let mut w = sizes[(r.next_u32() % 4) as usize];
        let mut h = sizes[(r.next_u32() % 4) as usize];
        if seed % 37 == 0 {
            w = 1;
        }
        let mut mips: u64 = match (seed / 3) % 5 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => u64::MAX,
            _ => (r.next_u32() % 3) as u64,
        };
        let mut clut_fmt: u64 = match (seed / 7) % 6 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => u64::MAX,
            _ => r.next_u32() as u64,
        };
        let mut mode: u64 = ((seed / 11) % 4) as u64;
        let mut owned: u32 = ((seed / 13) % 2) as u32;
        let mut id: u32 = if seed % 4 == 0 {
            (seed / 4) % 8
        } else {
            0xffff_ffff
        };
        let mut has_pixels = seed % 5 != 4;
        let mut has_clut = (seed / 17) % 3 != 0;
        let mut unwind_at = u32::MAX;
        let mut limit = match seed % 3 {
            0 => 0u32,
            1 => 0x7fff_ffffu32,
            _ => r.next_u32() % 0x8000,
        };

        if (176..192).contains(&seed) {
            fmt = 2;
            w = 32;
            h = 32;
            mips = 1;
            clut_fmt = 1;
            mode = 3;
            owned = 1;
            id = 0xffff_ffff;
            has_pixels = true;
            has_clut = true;
            limit = 0;
            unwind_at = ((seed - 176) % 7) as u32;
        } else if (192..208).contains(&seed) {
            fmt = 9;
            w = 32;
            h = 32;
            mips = ((seed - 192) % 3) as u64;
            clut_fmt = 1;
            mode = 0;
            owned = 1;
            id = 0xffff_ffff;
            has_pixels = true;
            has_clut = true;
            limit = 0;
            if seed == 207 {
                unwind_at = 6;
            }
        } else if (208..216).contains(&seed) {
            fmt = 9;
            w = 32;
            h = 32;
            mips = ((seed - 208) % 3) as u64;
            clut_fmt = 1;
            mode = 0;
            owned = 1;
            id = 0xffff_ffff;
            has_pixels = true;
            has_clut = true;
            limit = 0x7fff_ffff;
        } else if (216..224).contains(&seed) {
            fmt = 9;
            w = 32;
            h = 32;
            mips = ((seed - 216) % 3) as u64;
            clut_fmt = 1;
            mode = 1;
            owned = 1;
            id = 0xffff_ffff;
            has_pixels = true;
            has_clut = true;
            limit = 0;
        } else if (224..232).contains(&seed) {
            fmt = 9;
            w = 32;
            h = 32;
            mips = 0;
            clut_fmt = 1;
            mode = 0;
            owned = 0;
            id = 0xffff_ffff;
            has_pixels = true;
            has_clut = true;
            limit = 0;
        }

        let nb_slot = 1 + (seed % 6);
        let vh_node = 1 + (seed % 5);
        let flags: u32 = if seed % 7 == 0 {
            0x8000_1234
        } else {
            r.next_u32() & 0x00ff_ffff
        };

        fill(c, &mut r, LOAD_JOURNAL, 0x20);
        fill(c, &mut r, LOAD_TEX_BASE, 0x100);
        fill(c, &mut r, LOAD_NODES, 0x38);
        fill(c, &mut r, LOAD_NAME, 4);
        c.bus.write8(LOAD_NAME + 8, 0);
        fill(c, &mut r, LOAD_PIX_SRC, 0x1000);
        fill(c, &mut r, LOAD_CLUT_SRC, 0x100);

        c.bus.write32(LOAD_COUNT, 0);
        c.bus.write32(LOAD_UNWIND, unwind_at);
        c.bus.write32(LOAD_CURSOR, LOAD_ALLOC_BASE);
        c.bus.write32(LOAD_NB_SLOT, nb_slot);
        c.bus.write32(LOAD_VH_NODE, vh_node);
        for i in 0..8u32 {
            let tex = LOAD_TEX_BASE + 0x80 * i;
            c.bus.write32(LOAD_MAN + tex_load_man::SLOTS + 4 * i, tex);
        }
        c.bus.write32(LOAD_MAN + tex_load_man::ALLOC_FLAGS, flags);
        c.bus
            .write32(LOAD_MAN + tex_load_man::VRAM_NODES, LOAD_NODES);
        c.bus.write32(LOAD_MAN + tex_load_man::T8_LIMIT, limit);

        let w_arg: u64 = if seed % 29 == 0 {
            sx(w) | 0x0000_0002_0000_0000u64
        } else {
            sx(w)
        };
        let h_arg = sx(h);

        c.g[SP][0] = sx(STACK_TOP);
        c.bus
            .write64(STACK_TOP, if has_clut { sx(LOAD_CLUT_SRC) } else { 0 });
        c.bus.write64(STACK_TOP + 8, mode);
        c.bus.write64(STACK_TOP + 0x10, sx(owned as u32));
        c.bus.write64(STACK_TOP + 0x18, sx(id));

        c.g[A0][0] = sx(LOAD_MAN);
        c.g[A1][0] = if has_pixels { sx(LOAD_PIX_SRC) } else { 0 };
        c.g[A2][0] = sx(LOAD_NAME);
        c.g[A3][0] = w_arg;
        c.g[T0][0] = h_arg;
        c.g[T1][0] = mips;
        c.g[T2][0] = fmt;
        c.g[T3][0] = clut_fmt;
    }

    /// Branches reached over the 256 seeds:
    /// - fresh slot (`id < 0`, allocator A) and fixed slot (`id >= 0`, allocator B);
    /// - every format case (0..12, out-of-table 13, `u64::MAX` and a noncanonical high word);
    /// - with and without pixels (sizes 1, 8, 16, 32, 64; noncanonical whole `w` high word);
    /// - mip count 0 (LCM/MMIN shortcut), 1, 2 and negative (loop skipped);
    /// - owned and referenced pixels;
    /// - CLUT present/absent, every CLUT format (4/2/other entry sizes, 16 vs 256 entries);
    /// - VRAM modes 0, 1, 2, 3 (reserve non-3, reserve 3 with 0x2000 and 32-block alignment);
    /// - PSMT8 swizzle: `CopyToTempTex` (owned, over budget, mode 0), TEX0 retag (under budget,
    ///   or over budget in mode 1/3), referenced PSMT8 retag;
    /// - unwind propagation at the first seven call sites, plus `CopyToTempTex`.
    /// No branch is unreachable; the invalid-PSM early return is unreachable from every format
    /// the switch yields and is kept for exactness.
    #[test]
    fn tex_man_load_texture_boundary() {
        fakes::boundary(old_load, new_load, 256, &|c, seed| {
            setup_load(c, seed);
        });
    }

    // --- PS2GraphicsMan_GetTextureByName. ------------------------------------------------------

    const GTN_CTRL: u32 = FIX + 0x100;
    const GTN_COUNT: u32 = GTN_CTRL;
    const GTN_UNWIND: u32 = GTN_CTRL + 4;
    const GTN_SHPS_IDX: u32 = GTN_CTRL + 0x10;
    const GTN_RET: u32 = GTN_CTRL + 0x20;
    const GTN_JOURNAL: u32 = FIX + 0x180;
    const GTN_BANK_LIST: u32 = FIX + 0x200;
    const GTN_NAME: u32 = FIX + 0x220;
    const GTN_RESP: u32 = FIX + 0x400;
    const GTN_MAN: u32 = FIX + 0x10000;
    const GTN_BANKS: u32 = FIX + 0x28000;
    const GTN_VT: u32 = FIX + 0x30000;
    const GTN_VTABLE_METHOD: u32 = 0x0036_73d0;

    gated_fake!(fake_gtn_strcmp, ssx3_ee::s15::f_004165a8__generated, |c| {
        let a = c.g[A0][0] as u32;
        let b = c.g[A1][0] as u32;
        let mut diff: i32 = 1;
        let mut i = 0u32;
        while i < 256 {
            let x = c.bus.read8(a.wrapping_add(i)) as i32;
            let y = c.bus.read8(b.wrapping_add(i)) as i32;
            if x != y {
                diff = x - y;
                break;
            }
            if x == 0 {
                diff = 0;
                break;
            }
            i += 1;
        }
        let _ = fake_step(c, GTN_COUNT, sx(diff as u32));
    });

    gated_fake!(fake_gtn_strcpy, ssx3_ee::s15::f_004166f4__generated, |c| {
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        if fake_step(c, GTN_COUNT, sx(dst)) {
            let mut i = 0u32;
            while i < 512 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
        }
    });

    gated_fake!(fake_gtn_shps, ssx3_ee::s13::f_003b3900__generated, |c| {
        let idx = c.bus.read32(GTN_SHPS_IDX);
        c.bus.write32(GTN_SHPS_IDX, idx.wrapping_add(1));
        let resp = if idx < 8 {
            c.bus.read64(GTN_RESP + 8 * idx)
        } else {
            0
        };
        let _ = fake_step(c, GTN_COUNT, resp);
    });

    gated_fake!(fake_gtn_vtable, ssx3_ee::s12::f_003673d0__generated, |c| {
        for (i, reg) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
            c.bus.write64(GTN_JOURNAL + 8 * i as u32, c.g[reg][0]);
        }
        let ret = c.bus.read64(GTN_RET);
        let _ = fake_step(c, GTN_COUNT, ret);
    });

    fn hook_gtn_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004165A8),
            fake_gtn_strcmp,
            prev_cell(fake_gtn_strcmp),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
            fake_gtn_strcpy,
            prev_cell(fake_gtn_strcpy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B3900),
            fake_gtn_shps,
            prev_cell(fake_gtn_shps),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003673D0),
            fake_gtn_vtable,
            prev_cell(fake_gtn_vtable),
        );
    }

    fn old_gtn(c: &mut Cpu) {
        ssx3_ee::s12::f_003696c8__generated(c);
        publish(c);
    }

    fn new_gtn(c: &mut Cpu) {
        a_ps2_graphics_man_get_texture_by_name(c);
        publish(c);
    }

    fn setup_gtn(c: &mut Cpu, seed: u32) {
        hook_gtn_fakes();
        let mut r = fakes::machine(c, seed, 0x0036_96c8, 0);
        c.pc = 0x0036_96c8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);

        fill(c, &mut r, GTN_JOURNAL, 0x20);
        fill(c, &mut r, GTN_RESP, 0x10);
        fill(c, &mut r, GTN_MAN + 0x280, 0x30);
        fill(c, &mut r, GTN_MAN + 0x10d0, 8);

        c.bus.write32(GTN_COUNT, 0);
        c.bus.write32(GTN_UNWIND, u32::MAX);
        c.bus.write32(GTN_SHPS_IDX, 0);

        let names: [&[u8]; 5] = [b"", b"sky", b"tree", b"rocks01", b"wxyz"];
        let name = names[(seed % 5) as usize];
        put_cstr(c, GTN_NAME, name);
        let key: Vec<u8> = name.iter().take(4).copied().collect();

        c.g[A0][0] = sx(GTN_MAN);
        c.g[A1][0] = sx(GTN_NAME);

        let count = match (seed / 5) % 4 {
            0 => 0u32,
            1 => 1 + (r.next_u32() % 3),
            2 => 2 + (r.next_u32() % 3),
            _ => 4 + (r.next_u32() % 2),
        };
        let mut cache_hit = false;
        let mut cache_hit_at = 0u32;
        if count > 0 && (seed / 5) % 4 >= 2 {
            cache_hit = true;
            cache_hit_at = r.next_u32() % count;
        }
        let pool: [&[u8]; 5] = [b"zz", b"q", b"ab", b"trees", b"w"];
        for i in 0..count {
            let e = GTN_MAN + GM_TEX_CACHE + CACHE_STRIDE * i;
            c.bus.write32(e, r.next_u32());
            if cache_hit && i == cache_hit_at {
                put_cstr(c, e + 4, &key);
            } else {
                put_cstr(c, e + 4, pool[(r.next_u32() % 5) as usize]);
            }
        }
        c.bus.write32(GTN_MAN + GM_TEX_CACHE_COUNT, count);

        let mut nbanks = match (seed / 20) % 4 {
            0 => 0u32,
            1 => 1 + (r.next_u32() % 2),
            2 => 2 + (r.next_u32() % 2),
            _ => 4,
        };
        let mut hit_bank: Option<u32> = None;
        let mut high_ptr = false;
        if nbanks > 0 && (seed / 20) % 4 >= 2 {
            hit_bank = Some(r.next_u32() % nbanks);
            high_ptr = (seed / 40) % 2 == 0;
        }
        let mut unwind_at = u32::MAX;
        if (160..176).contains(&seed) {
            c.bus.write32(GTN_MAN + GM_TEX_CACHE_COUNT, 0);
            nbanks = 1;
            hit_bank = Some(0);
            high_ptr = false;
            unwind_at = ((seed - 160) % 3) as u32;
        } else if seed % 13 == 12 {
            unwind_at = ((seed / 13) % 8) as u32;
        }
        c.bus.write32(GTN_UNWIND, unwind_at);
        c.bus.write32(GTN_MAN + GM_SHAPE_BANK_COUNT, nbanks);
        c.bus.write32(GTN_MAN + GM_SHAPE_BANKS, GTN_BANK_LIST);
        for k in 0..4u32 {
            c.bus.write32(GTN_BANK_LIST + 4 * k, GTN_BANKS + 0x1000 * k);
        }
        if let Some(hb) = hit_bank {
            let ptr = if high_ptr {
                0xdead_beef_0000_1234u64
            } else {
                (GTN_BANKS + 0x1000 * hb) as u64
            };
            c.bus.write64(GTN_RESP + 8 * hb as u32, ptr);
        }
        c.bus
            .write64(GTN_RET, r.next_u32() as u64 | ((r.next_u32() as u64) << 32));

        c.bus.write32(GTN_MAN + GM_VTABLE, GTN_VT);
        let delta: i16 = if seed % 7 == 0 { -0x20 } else { 0x10 };
        c.bus.write16(GTN_VT + GM_VTABLE_SLOT, delta as u16);
        c.bus.write32(GTN_VT + GM_VTABLE_FN, GTN_VTABLE_METHOD);
    }

    /// Branches reached over the 192 seeds:
    /// - key copy: empty name, 1-3 chars, exactly 4, longer than 4 (truncated with NUL at 4);
    /// - cache loop: count 0, hits at entry 0 / middle / last, all misses, count reloaded at
    ///   the loop tail;
    /// - shape-bank loop: bank count 0, all banks miss, hit at bank 0 / later bank, with a
    ///   canonical and a noncanonical high-word `SHPS_FindEntryByName` result;
    /// - v-table slot 46: positive and negative `this` delta, all six argument lanes
    ///   journaled, handle stored and reloaded from the entry;
    /// - miss path storing `-1` and returning the reloaded handle;
    /// - unwind propagation at `strcmp`, `strcpy`, `SHPS_FindEntryByName` and the v-table call.
    /// No branch is unreachable.
    #[test]
    fn ps2_graphics_man_get_texture_by_name_boundary() {
        fakes::boundary(old_gtn, new_gtn, 192, &|c, seed| {
            setup_gtn(c, seed);
        });
    }

    // --- TexMan_InitTempHeap. ------------------------------------------------------------------

    const INIT_COUNT: u32 = FIX + 0x100;
    const INIT_UNWIND: u32 = FIX + 0x104;
    const INIT_RET: u32 = FIX + 0x110;

    gated_fake!(fake_init_vh, ssx3_ee::s12::f_00365e40__generated, |c| {
        let ret = c.bus.read64(INIT_RET);
        let _ = fake_step(c, INIT_COUNT, ret);
    });

    fn hook_init_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00365E40),
            fake_init_vh,
            prev_cell(fake_init_vh),
        );
    }

    fn old_init(c: &mut Cpu) {
        ssx3_ee::s12::f_00367340__generated(c);
        publish(c);
    }

    fn new_init(c: &mut Cpu) {
        a_tex_man_init_temp_heap(c);
        publish(c);
    }

    fn setup_init(c: &mut Cpu, seed: u32) {
        hook_init_fakes();
        let mut r = fakes::machine(c, seed, 0x0036_7340, 0);
        c.pc = 0x0036_7340;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);
        c.bus.write32(INIT_COUNT, 0);
        c.bus
            .write32(INIT_UNWIND, if seed % 8 == 7 { 0 } else { u32::MAX });
        let ret = if seed % 4 == 0 {
            0xdead_beef_0000_0001u64
        } else {
            r.next_u32() as u64 | ((r.next_u32() as u64) << 32)
        };
        c.bus.write64(INIT_RET, ret);
        let this = FIX + 0x2000 + (seed % 8) * 0x100;
        c.g[A0][0] = (r.next_u32() as u64) << 32 | this as u64;
        c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
    }

    /// Branches reached over the 48 seeds:
    /// - the single `VramHeap_Init` call with whole noncanonical `a1`/`a2` lanes forwarded and
    ///   `a0`/`a3` derived from `this`'s low word (the high word of `a0` ignored);
    /// - whole 64-bit `v0` returned from the callee (including noncanonical high words);
    /// - unwind propagation from the call.
    #[test]
    fn tex_man_init_temp_heap_boundary() {
        fakes::boundary(old_init, new_init, 48, &|c, seed| {
            setup_init(c, seed);
        });
    }
}

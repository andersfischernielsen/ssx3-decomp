//! The graphics manager's kernel users, native (`target/gate/native/n1/design.md`, unit
//! "gfxman"): `Renderer_Init`, `PS2GraphicsMan_EndFrame`, the two interrupt handlers
//! `OnVBlankStart` / `OnVif1DmaEnd`, the handler removal and `PS2GraphicsMan_Shutdown`.
//!
//! What the kernel constructs became here:
//! - the kick semaphore (`gm+0x5ac8`), the queue mutex (`gm+0x5acc`) and the kick thread
//!   (`gm+0x5ad0`) are no longer created; the three words keep whatever they held. The queue
//!   mutex is a lock (nothing), `SignalSema(kick)` is `Hooks::kick(false)`, `iSignalSema(kick)`
//!   from the handlers is `Hooks::kick(true)`;
//! - `AddIntcHandler(2, 0x3825c0)` / `AddDmacHandler(1, 0x382650)` go through
//!   `Hooks::add_handler` (the ids still land in `gm+0x5ac0` / `gm+0x5ac4`), the removals
//!   through `Hooks::remove_handler`, the guarded `Disable/EnableIntc/Dmac` through
//!   `Hooks::irq_enable`;
//! - `SyncDCache` (0x4247d8) is nothing;
//! - the kick thread bodies (0x382740, 0x382760) halt: the kick is native.
//!
//! The functions call game code that is still register-level by address (`gcall` / `gvcall`).
//! Two things keep a little guest stack: the rectangle / vector / matrix structures that the
//! register-level callees take by pointer (they must live in guest memory, below `sp`, so the
//! callees' own frames stay clear of them), at the offsets of the old frame.

use crate::abi;
use crate::call::{Flow, Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use crate::waits::{At, pass};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Time};
use ssx3_game_base::scratch::lend;

/// `PS2GraphicsMan` fields (the manager is the object at `*0x4a5b80`). The names are the
/// readers' guesses where the C++ gives none.
mod gm {
    /// Pointer to the 0x14-byte GIF state block that start-up and every frame refresh.
    pub const STATE_BLOCK: u32 = 0xe84;
    /// The display object: a gcc 2.9x vtable pointer (`{ i16 delta; i16; u32 fn }` slots).
    pub const DISPLAY: u32 = 0x10d8;
    pub const DEFER: u32 = 0x18f0;
    pub const TEXTURES: u32 = 0x18f4;
    /// Packet buffer 0 / current (`+4`), its allocation (`+8`), buffer 1 (`+0xc`), buffer flip.
    pub const PKT_BASE: u32 = 0x5a00;
    pub const PKT_CUR: u32 = 0x5a04;
    pub const PKT_ALLOC: u32 = 0x5a08;
    pub const PKT_ALT: u32 = 0x5a0c;
    pub const PKT_FLIP: u32 = 0x5a10;
    /// The second list: base, current, allocation, alternate, flip.
    pub const LIST_BASE: u32 = 0x5a14;
    pub const LIST_CUR: u32 = 0x5a18;
    pub const LIST_ALLOC: u32 = 0x5a1c;
    pub const LIST_ALT: u32 = 0x5a20;
    pub const LIST_FLIP: u32 = 0x5a24;
    /// The kick queue: swap state, per-buffer states, wait word, the queued frame.
    pub const SWAP_STATE: u32 = 0x5a8c;
    pub const QUEUE_STATE: u32 = 0x5a90;
    pub const QUEUE_INDEX: u32 = 0x5aa4;
    pub const QUEUE_PKT: u32 = 0x5aa8;
    pub const QUEUE_OUT0: u32 = 0x5aac;
    pub const QUEUE_LIST: u32 = 0x5ab0;
    pub const QUEUE_OUT1: u32 = 0x5ab4;
    pub const WAIT_COUNT: u32 = 0x5ab8;
    pub const COUNTER: u32 = 0x5abc;
    pub const INTC_HANDLER: u32 = 0x5ac0;
    pub const DMAC_HANDLER: u32 = 0x5ac4;
    /// The kick semaphore (then the queue mutex, then the kick thread): no longer written.
    #[cfg(test)]
    pub const KICK_SEMA: u32 = 0x5ac8;
}

/// Guest functions the code calls.
mod target {
    pub const DMA_GET_CHAN: u32 = 0x003f_df88;
    pub const DMA_RESET: u32 = 0x003f_dfb0;
    pub const VIF0_RESET: u32 = 0x003f_f060;
    pub const VU0_RESET: u32 = 0x003f_e690;
    pub const VU1_RESET: u32 = 0x003f_ebc0;
    pub const GS_RESET_PATH: u32 = 0x003f_dab0;
    pub const UPLOAD_MICROCODE_A: u32 = 0x0039_12a8;
    pub const UPLOAD_MICROCODE_B: u32 = 0x0039_1360;
    pub const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
    pub const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
    pub const BUILTIN_DELETE: u32 = 0x0031_7e50;
    pub const DEFER_MAN_CTOR: u32 = 0x0039_4d50;
    pub const DEFER_MAN_INIT: u32 = 0x0036_29b8;
    pub const DEFER_MAN_RESET_FRAME: u32 = 0x0036_2cc8;
    pub const TEX_MAN_CTOR: u32 = 0x0036_6fe8;
    pub const TEX_MAN_SHUTDOWN: u32 = 0x0036_7360;
    pub const TEX_MAN_END_FRAME: u32 = 0x0036_73d0;
    pub const INTC_TABLE_INIT: u32 = 0x0036_1eb8;
    pub const INTC_TABLE_SHUTDOWN: u32 = 0x0036_1f40;
    pub const INTC_TABLE_END_FRAME: u32 = 0x0036_1f90;
    pub const BUILD_DISPLAY_MODE_TABLE: u32 = 0x0037_bb10;
    pub const SET_DITHER_MATRIX: u32 = 0x0037_c198;
    pub const SET_BRIGHTNESS_RGB: u32 = 0x0037_c570;
    pub const SET_BRIGHTNESS_ALPHA: u32 = 0x0037_c720;
    pub const RENDER_FRAME: u32 = 0x0036_3490;
    /// The `INTC 2` (VBlank start) and `DMAC 1` (VIF1) handler entries.
    pub const VBLANK_HANDLER: u32 = 0x0038_25c0;
    pub const VIF1_HANDLER: u32 = 0x0038_2650;
}

/// The interrupt-controller table the manager owns (an object in the data segment).
const INTC_TABLE: u32 = 0x0050_59d8;
/// The 0x14-byte GIF state block start-up and `EndFrame` copy into `gm.STATE_BLOCK`.
const STATE_BLOCK_SRC: u32 = 0x0050_1420;
/// The 0x40-byte dither matrix `Renderer_Init` hands to `SetDitherMatrix`.
const DITHER_SRC: u32 = 0x0049_2898;
/// One pass of the old hardware polling loops: 7 cycles.
const POLL_STEP: Time = Time::from_cycles(7);
/// The GS-reset settle loop: 0x2710 polling passes.
const SETTLE: Time = POLL_STEP.times(0x2710);

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn ld(c: &mut Cpu, addr: u32) -> u32 {
    c.lw(addr) as u32
}

fn st(c: &mut Cpu, addr: u32, v: u32) {
    c.sw(addr, v as u64);
}

/// A guest call with word arguments (`gcall`, slice form so that `&[]` types).
fn g(c: &mut Cpu, f: u32, a: &[u32]) -> Result<u32, Unwound> {
    gcall(c, f, a)
}

/// A virtual method of the display object (`gm.DISPLAY`) at vtable byte offset `off`.
fn vcall(c: &mut Cpu, gm: u32, off: u32, a: &[u32]) -> Result<u32, Unwound> {
    gvcall(c, gm, gm::DISPLAY, off / 8, a)
}

/// `cvt.s.w` of an unsigned 32-bit width/height: values with the top bit set go through
/// `(v >> 1 | v & 1)` doubled, as the compiler emits it.
fn unsigned_to_fpu(v: u32) -> FpuF32 {
    if (v as i32) < 0 {
        let half = FpuF32::from_i32(((v & 1) | (v >> 1)) as i32);
        half + half
    } else {
        FpuF32::from_i32(v as i32)
    }
}

/// The display's width or height (vtable offset 0x50 / 0x58) as an FPU float.
fn display_size(c: &mut Cpu, gm: u32, off: u32) -> Result<FpuF32, Unwound> {
    let v = vcall(c, gm, off, &[])?;
    Ok(unsigned_to_fpu(v))
}

/// Set the display's viewport: build the rectangle `{ 0, 0, width, height }` (floats) at
/// `rect` and call the display's slot 0xc0 with `(this, &rect, 1)`. The slot's `this` and
/// function address are fetched before the size queries, as the compiled code does.
fn set_viewport(c: &mut Cpu, gm: u32, rect: u32) -> Flow {
    let vt = ld(c, at(gm, gm::DISPLAY));
    let this = at(gm, c.lh(at(vt, 0xc0)) as u32);
    let slot_fn = at(vt, 0xc4);
    let w = display_size(c, gm, 0x50)?;
    let h = display_size(c, gm, 0x58)?;
    st(c, rect, 0);
    st(c, at(rect, 4), 0);
    st(c, at(rect, 8), w.0);
    st(c, at(rect, 12), h.0);
    let f = ld(c, slot_fn);
    g(c, f, &[this, rect, 1])?;
    Ok(())
}

/// Copy `len` (at most 64) bytes between guest addresses (unaligned doubleword moves in the
/// old body; the bytes are read first, then written).
fn copy_block(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    let mut tmp = [0u8; 64];
    for i in 0..len {
        tmp[i as usize] = c.bus.read8(at(src, i));
    }
    for i in 0..len {
        c.bus.write8(at(dst, i), tmp[i as usize]);
    }
}

/// `void Renderer_Init(PS2GraphicsMan* gm)` (0x375a40): reset the DMA/VIF/VU/GS path, allocate
/// the two packet buffers, bring the display up, create the defer and texture managers and
/// register the VBlank and VIF1 interrupt handlers.
pub fn renderer_init(c: &mut Cpu, gm: u32) -> Flow {
    // The 0x160-byte frame of the old body, lent with its offsets: the dither matrix copy, the
    // brightness vector and the viewport rectangle live in it (callees take them by pointer).
    lend(c, 0x160, |c, frame| renderer_init_in(c, gm, frame))
}

/// [`renderer_init`] with its lent buffers at `frame`.
fn renderer_init_in(c: &mut Cpu, gm: u32, frame: u32) -> Flow {
    let gp = c.g[GP][0] as u32;
    let matrix = at(frame, 0x50);
    let vector = at(frame, 0x90);
    let rect = at(frame, 0xa0);

    let chan = at(gp, 0x2930);
    let dma = g(c, target::DMA_GET_CHAN, &[0])?;
    st(c, chan, dma);
    g(c, target::UPLOAD_MICROCODE_A, &[chan])?;
    g(c, target::UPLOAD_MICROCODE_B, &[chan])?;

    st(c, at(gm, 0x13e0), 0);
    st(c, at(gm, 0x10dc), 0);
    st(c, at(gm, 0x6d3c), 0);
    st(c, at(gm, 0x13e8), 0x7000_0000);
    st(c, at(gm, 0x13e4), at(gm, 0x10e0));
    st(c, at(gm, 0x59c8), 0xffff_ffff);
    g(c, target::VIF0_RESET, &[])?;
    g(c, target::VU0_RESET, &[])?;
    g(c, target::VU1_RESET, &[])?;
    g(c, target::GS_RESET_PATH, &[])?;
    g(c, target::DMA_RESET, &[1])?;
    st(c, at(gm, 0x6b90), 0);

    // The two packet buffers, 128-byte aligned.
    let pkt = g(
        c,
        target::OPERATOR_NEW_NAMED,
        &[0x0019_9940, 0x004a_4368, 0, 0],
    )?;
    let pkt_aligned = at(pkt, 0x7f) & 0xffff_ff80;
    st(c, at(gm, gm::PKT_FLIP), 0);
    st(c, at(gm, gm::PKT_BASE), pkt_aligned);
    st(c, at(gm, gm::PKT_ALT), pkt_aligned);
    st(c, at(gm, gm::PKT_CUR), pkt_aligned);
    st(c, at(gm, gm::PKT_ALLOC), pkt);
    let list = g(
        c,
        target::OPERATOR_NEW_NAMED,
        &[0x0004_cc40, 0x004a_4370, 0, 0],
    )?;
    let list_aligned = at(list, 0x7f) & 0xffff_ff80;
    st(c, at(gm, gm::LIST_FLIP), 0);
    st(c, at(gm, gm::LIST_ALLOC), list);
    st(c, at(gm, gm::LIST_BASE), list_aligned);
    st(c, at(gm, gm::LIST_ALT), list_aligned);
    st(c, at(gm, gm::LIST_CUR), list_aligned);
    vcall(c, gm, 0x3a8, &[0, 0])?;

    // The old body went on to the hardware here: it acknowledged the DMAC end status of
    // channels 1/2 (`sceDmaReset` above already cleared it), wrote the VIF1 and GIF channels'
    // CHCR (every later start writes the whole CHCR), reset the GIF and VIF1 again
    // (`sceGsResetPath` above did), flushed VIF1 with the zero quadword stored at the
    // scratchpad below, and waited for the two channels, VIF1 and the GS FIFO to go idle. DMA
    // completes inside its start and the GS is detached, so the waits were met at their first
    // check and the rest is not observable: none of it is asked of the hardware any more. The
    // GS reset still settles (hardware time passes), and the scratchpad quadword is still
    // stored.
    pass(c, SETTLE, At::Head(0x0037_5be8));
    c.sd(0x7000_0008, 0);
    c.sd(0x7000_0000, 0);

    // The kick queue starts idle.
    st(c, at(gm, gm::SWAP_STATE), 0);
    st(c, at(gm, gm::QUEUE_STATE), 0);
    st(c, at(gm, gm::QUEUE_STATE + 4), 0);
    st(c, at(gm, gm::QUEUE_STATE + 8), 0xffff_ffff);
    st(c, at(gm, gm::QUEUE_INDEX), 1);
    st(c, at(gm, gm::WAIT_COUNT), 1);
    st(c, at(gm, gm::COUNTER), 0);

    // Interrupt handlers. (No kick semaphore, queue mutex or kick thread any more.)
    let irq = c.hooks.irq_enable;
    let add = c.hooks.add_handler;
    irq(c, false, 2, false);
    let id = add(c, false, 2, target::VBLANK_HANDLER, gm);
    st(c, at(gm, gm::INTC_HANDLER), id as u32);
    irq(c, false, 2, true);
    irq(c, true, 1, false);
    let id = add(c, true, 1, target::VIF1_HANDLER, gm);
    st(c, at(gm, gm::DMAC_HANDLER), id as u32);
    irq(c, true, 1, true);

    g(c, target::BUILD_DISPLAY_MODE_TABLE, &[gm])?;

    // The defer manager and the texture manager.
    let block = g(
        c,
        target::EA_MEM_ALLOC_NAMED,
        &[0x0006_b100, 0x0049_2888, 0, 0],
    )?;
    let defer = g(c, target::DEFER_MAN_CTOR, &[block])?;
    st(c, at(gm, gm::DEFER), defer);
    g(c, target::DEFER_MAN_INIT, &[defer])?;
    let tex = g(c, target::EA_MEM_ALLOC_NAMED, &[0x6740, 0x004a_4378, 0, 0])?;
    st(c, at(tex, 0x3f50), at(tex, 0x1f60));
    st(c, at(tex, 0x6340), at(tex, 0x4350));
    st(c, at(gm, gm::TEXTURES), tex);
    g(c, target::TEX_MAN_CTOR, &[tex])?;
    g(c, target::INTC_TABLE_INIT, &[INTC_TABLE])?;

    let dst = ld(c, at(gm, gm::STATE_BLOCK));
    copy_block(c, STATE_BLOCK_SRC, dst, 0x14);
    st(c, at(gm, 0x59d0), 1);
    copy_block(c, DITHER_SRC, matrix, 0x40);
    g(c, target::SET_DITHER_MATRIX, &[gm, matrix])?;

    // Brightness: the display's slot 0x78 gets a zero vector, then the manager {1, 1, 1}.
    st(c, vector, 0);
    st(c, at(vector, 4), 0);
    st(c, at(vector, 8), 0);
    vcall(c, gm, 0x78, &[vector])?;
    const ONE: u32 = 0x3f80_0000;
    st(c, at(gm, 0x59e8), 1);
    st(c, at(vector, 8), ONE);
    st(c, vector, ONE);
    st(c, at(vector, 4), ONE);
    st(c, at(gm, 0x59fc), ONE);
    g(c, target::SET_BRIGHTNESS_RGB, &[gm, vector])?;
    // `SetBrightnessAlpha(gm, 0.0f)`: the float argument goes in f12.
    c.f[12] = 0;
    g(c, target::SET_BRIGHTNESS_ALPHA, &[gm])?;

    vcall(c, gm, 0x140, &[0])?;
    vcall(c, gm, 0x40, &[0])?;
    set_viewport(c, gm, rect)?;
    vcall(c, gm, 0x128, &[])?;

    // The camera constants, some loaded from the gp literal pool.
    let lit = |c: &mut Cpu, back: u32| ld(c, gp.wrapping_sub(back));
    st(c, at(gm, 0x6d14), 0);
    let l_27ec = lit(c, 0x27ec);
    let l_27e8 = lit(c, 0x27e8);
    let l_27e4 = lit(c, 0x27e4);
    let l_27e0 = lit(c, 0x27e0);
    let l_27dc = lit(c, 0x27dc);
    let l_27d8 = lit(c, 0x27d8);
    let l_27d4 = lit(c, 0x27d4);
    let l_27d0 = lit(c, 0x27d0);
    let l_27cc = lit(c, 0x27cc);
    // The last two loaded floats stay in f12 / f13 for the calls below.
    c.f[12] = l_27d8;
    c.f[13] = l_27d4;
    const HALF: u32 = 0x3f00_0000;
    const SIX: u32 = 0x40c0_0000;
    const NEG_SIX: u32 = 0xc0c0_0000;
    const K128: u32 = 0x4300_0000;
    let words: [(u32, u32); 29] = [
        (0x0050_4730, l_27ec),
        (0x0050_4750, NEG_SIX),
        (0x0050_83bc, K128),
        (0x0050_83cc, ONE),
        (0x0050_4738, SIX),
        (0x0050_4740, l_27e8),
        (0x0050_4744, l_27e4),
        (0x0050_4748, l_27e0),
        (0x0050_8380, ONE),
        (0x0050_8388, l_27d0),
        (0x0050_8394, l_27d8),
        (0x0050_8398, l_27cc),
        (0x0050_83a4, HALF),
        (0x0050_83a8, l_27d4),
        (0x0050_83b8, l_27dc),
        (0x0050_83c0, ONE),
        (0x0050_4734, HALF),
        (0x0050_473c, 0),
        (0x0050_474c, HALF),
        (0x0050_8384, ONE),
        (0x0050_838c, ONE),
        (0x0050_8390, l_27d8),
        (0x0050_839c, ONE),
        (0x0050_83a0, l_27d4),
        (0x0050_83ac, ONE),
        (0x0050_83b0, l_27dc),
        (0x0050_83b4, l_27dc),
        (0x0050_83c4, ONE),
        (0x0050_83c8, ONE),
    ];
    for (a, v) in words {
        st(c, a, v);
    }
    st(c, at(gm, 0x6c50), 0);
    // Four zero words at gm+0x6c54..0x6c60.
    for k in 0..4 {
        st(c, at(gm, 0x6c60 - 4 * k), 0);
    }
    st(c, at(gm, 0x5a28), 0);
    st(c, at(gm, 0x5a2c), 0);
    // Slot 0x3a0 of the display, once per list (0, 1), then with -1.
    for i in 0..2 {
        vcall(c, gm, 0x3a0, &[i])?;
    }
    vcall(c, gm, 0x3a0, &[0xffff_ffff])?;
    Ok(())
}

/// `void PS2GraphicsMan_EndFrame(PS2GraphicsMan* gm)` (0x377a10): set the viewport, render the
/// frame into the current packet buffers, queue it for the kick and flip the buffers.
pub fn end_frame(c: &mut Cpu, gm: u32) -> Flow {
    // The 0x80-byte frame of the old body, lent with its offsets: the viewport rectangle at +0,
    // the two results of `RenderFrame` at +0x10 / +0x14.
    lend(c, 0x80, |c, frame| end_frame_in(c, gm, frame))
}

/// [`end_frame`] with its lent buffers at `frame`.
fn end_frame_in(c: &mut Cpu, gm: u32, frame: u32) -> Flow {
    set_viewport(c, gm, frame)?;
    vcall(c, gm, 0x1b0, &[])?;

    let defer = ld(c, at(gm, gm::DEFER));
    let pkt = ld(c, at(gm, gm::PKT_BASE));
    let list = ld(c, at(gm, gm::LIST_BASE));
    c.g[T0][0] = sx(at(frame, 0x14));
    g(
        c,
        target::RENDER_FRAME,
        &[
            defer,
            at(gm, gm::PKT_BASE),
            at(frame, 0x10),
            at(gm, gm::LIST_BASE),
        ],
    )?;

    // Queue the frame for the kick (the queue mutex is a lock: nothing).
    let n = ld(c, at(gm, gm::PKT_FLIP));
    let out0 = ld(c, at(frame, 0x10));
    let out1 = ld(c, at(frame, 0x14));
    st(c, at(gm, gm::QUEUE_INDEX), n);
    st(c, at(gm, gm::QUEUE_OUT0), out0);
    st(c, at(gm, gm::QUEUE_OUT1), out1);
    st(c, at(gm, gm::QUEUE_PKT), pkt);
    st(c, at(gm, gm::QUEUE_LIST), list);
    st(c, at(at(gm, gm::QUEUE_STATE), n << 2), 2);
    (c.hooks.kick)(c, false);

    // Flip: the other packet buffer and list for the next frame.
    let pkt_flip = (ld(c, at(gm, gm::PKT_FLIP)) == 0) as u32;
    let pkt_alt = ld(c, at(gm, gm::PKT_ALT));
    let list_flip = (ld(c, at(gm, gm::LIST_FLIP)) == 0) as u32;
    let list_alt = ld(c, at(gm, gm::LIST_ALT));
    st(c, at(gm, gm::PKT_FLIP), pkt_flip);
    st(c, at(gm, gm::LIST_FLIP), list_flip);
    let new_pkt = at(pkt_alt, pkt_flip.wrapping_mul(0x000c_cc80));
    let new_list = at(list_alt, list_flip.wrapping_mul(0x0002_6600));
    st(c, at(gm, gm::LIST_BASE), new_list);
    st(c, at(gm, gm::PKT_CUR), new_pkt);
    st(c, at(gm, gm::PKT_BASE), new_pkt);
    st(c, at(gm, gm::LIST_CUR), new_list);
    // (SyncDCache of both buffers: nothing.)

    let dst = ld(c, at(gm, gm::STATE_BLOCK));
    copy_block(c, STATE_BLOCK_SRC, dst, 0x14);
    let defer = ld(c, at(gm, gm::DEFER));
    g(c, target::DEFER_MAN_RESET_FRAME, &[defer])?;
    let tex = ld(c, at(gm, gm::TEXTURES));
    g(c, target::TEX_MAN_END_FRAME, &[tex])?;
    set_viewport(c, gm, frame)?;
    g(c, target::INTC_TABLE_END_FRAME, &[INTC_TABLE])?;
    Ok(())
}

/// `void PS2GraphicsMan_OnVBlankStart(PS2GraphicsMan* gm)` (0x3825f8): the interrupt handler;
/// while a swap is pending (state 4) count VBlanks, and when enough have passed move to state 5
/// and kick.
pub fn on_vblank_start(c: &mut Cpu, gm: u32) {
    let count = ld(c, at(gm, gm::COUNTER));
    let state = ld(c, at(gm, gm::SWAP_STATE));
    let next = count.wrapping_add(1);
    st(c, at(gm, gm::COUNTER), next);
    if state == 4 {
        let wait = ld(c, at(gm, gm::WAIT_COUNT));
        if (next as i32) < (wait as i32) {
            return;
        }
        st(c, at(gm, gm::SWAP_STATE), 5);
        st(c, at(gm, gm::COUNTER), 0);
        (c.hooks.kick)(c, true);
    }
}

/// `void PS2GraphicsMan_OnVif1DmaEnd(PS2GraphicsMan* gm)` (0x382688): the VIF1 DMA end handler:
/// state 1 becomes 2 and kicks, state 3 becomes 4.
pub fn on_vif1_dma_end(c: &mut Cpu, gm: u32) {
    let state = ld(c, at(gm, gm::SWAP_STATE));
    if state == 1 {
        st(c, at(gm, gm::SWAP_STATE), 2);
        (c.hooks.kick)(c, true);
    } else if state == 3 {
        st(c, at(gm, gm::SWAP_STATE), 4);
    }
}

/// `void PS2GraphicsMan_RemoveInterruptHandlers(PS2GraphicsMan* gm)` (0x389118): mask and
/// remove the VBlank (INTC 2) and VIF1 (DMAC 1) handlers. (The old body removes the DMAC
/// handler on "channel 0"; the hook takes the id only.)
pub fn remove_interrupt_handlers(c: &mut Cpu, gm: u32) {
    let irq = c.hooks.irq_enable;
    let remove = c.hooks.remove_handler;
    irq(c, false, 2, false);
    let id = ld(c, at(gm, gm::INTC_HANDLER)) as i32;
    remove(c, false, id);
    irq(c, true, 1, false);
    let id = ld(c, at(gm, gm::DMAC_HANDLER)) as i32;
    remove(c, true, id);
}

/// `void PS2GraphicsMan_Shutdown(PS2GraphicsMan* gm)` (0x376268): remove the handlers, free the
/// defer and texture managers and shut the interrupt table down. (The kick thread and the two
/// semaphores are not deleted: they are never created.)
pub fn shutdown(c: &mut Cpu, gm: u32) -> Flow {
    remove_interrupt_handlers(c, gm);
    let defer = ld(c, at(gm, gm::DEFER));
    g(c, target::BUILTIN_DELETE, &[defer])?;
    let tex = ld(c, at(gm, gm::TEXTURES));
    g(c, target::TEX_MAN_SHUTDOWN, &[tex])?;
    let tex = ld(c, at(gm, gm::TEXTURES));
    g(c, target::BUILTIN_DELETE, &[tex])?;
    g(c, target::INTC_TABLE_SHUTDOWN, &[INTC_TABLE])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Register adapters (what the override table installs).

/// Run a typed body that makes guest calls as a guest function: `gcall` leaves its own return
/// address in `ra`, so the caller's is put back; a host-thread unwind (`Unwound`) returns at
/// once and leaves the registers as the callee set them.
fn adapt(c: &mut Cpu, body: fn(&mut Cpu, u32) -> Flow) {
    let gm = abi::arg(c, 0);
    let ra = c.g[RA][0];
    if body(c, gm).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn renderer_init_adapter(c: &mut Cpu) {
    adapt(c, renderer_init);
}

fn end_frame_adapter(c: &mut Cpu) {
    adapt(c, end_frame);
}

fn shutdown_adapter(c: &mut Cpu) {
    adapt(c, shutdown);
}

fn on_vblank_start_adapter(c: &mut Cpu) {
    let gm = abi::arg(c, 0);
    on_vblank_start(c, gm);
    abi::ret(c);
}

fn on_vif1_dma_end_adapter(c: &mut Cpu) {
    let gm = abi::arg(c, 0);
    on_vif1_dma_end(c, gm);
    abi::ret(c);
}

fn remove_interrupt_handlers_adapter(c: &mut Cpu) {
    let gm = abi::arg(c, 0);
    remove_interrupt_handlers(c, gm);
    abi::ret(c);
}

/// `GraphicsMan_RemoveInterruptHandlers` (0x3946e8): the base class's empty method.
fn graphics_man_remove_interrupt_handlers_adapter(c: &mut Cpu) {
    abi::ret(c);
}

/// `Renderer_DmaKickThreadEntry` (0x382740): the kick thread's entry; the kick is native.
fn dma_kick_thread_entry_adapter(c: &mut Cpu) {
    (c.hooks.fatal)(
        c,
        0x0038_2740,
        "Renderer_DmaKickThreadEntry: the kick is native",
    );
}

/// `Renderer_DmaKickThread` (0x382760): the kick thread's loop; the kick is native.
fn dma_kick_thread_adapter(c: &mut Cpu) {
    (c.hooks.fatal)(c, 0x0038_2760, "Renderer_DmaKickThread: the kick is native");
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_5a40, renderer_init_adapter, "Renderer_Init"),
    (0x0037_7a10, end_frame_adapter, "PS2GraphicsMan_EndFrame"),
    (
        0x0038_25f8,
        on_vblank_start_adapter,
        "PS2GraphicsMan_OnVBlankStart",
    ),
    (
        0x0038_2688,
        on_vif1_dma_end_adapter,
        "PS2GraphicsMan_OnVif1DmaEnd",
    ),
    (
        0x0038_9118,
        remove_interrupt_handlers_adapter,
        "PS2GraphicsMan_RemoveInterruptHandlers",
    ),
    (
        0x0039_46e8,
        graphics_man_remove_interrupt_handlers_adapter,
        "GraphicsMan_RemoveInterruptHandlers",
    ),
    (0x0037_6268, shutdown_adapter, "PS2GraphicsMan_Shutdown"),
    (
        0x0038_2740,
        dma_kick_thread_entry_adapter,
        "Renderer_DmaKickThreadEntry",
    ),
    (
        0x0038_2760,
        dma_kick_thread_adapter,
        "Renderer_DmaKickThread",
    ),
];

// ---------------------------------------------------------------------------------------
// Tests: the boundary oracle against the generated twins, with this unit's own harness.
//
// `fakes::boundary_mapped` cannot be used here: the old bodies call kernel stubs, the guarded
// interrupt wrappers and `memset` as real generated code, and the call trace
// (`prof::trace`, which `boundary_mapped` appends to its log) records those entries, which the
// typed side never makes. This harness keeps one log in call order instead: the callees are
// gated fakes in their override slots, the vtable slots are fakes, the old body's kernel
// syscalls go through `fakes::kernel_map` (thread and semaphore calls dropped, the kick
// semaphore turned into the kick hook), and the typed side's hooks record the same entries.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, hook};
    use crate::difftest::{self, CYCLE_BUDGET, DATA, Rng, fill};
    use std::cell::RefCell;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// The manager, its vtable, the forced width/height, the state-block destination.
    const GM: u32 = DATA + 0x5_0000;
    const VT: u32 = DATA + 0x6_0000;
    const FORCE: u32 = DATA + 0x6_2000;
    const BLOCK_DST: u32 = DATA + 0x6_3000;
    const KICK_ID: u32 = 0x777;
    /// The display vtable slots (byte offsets) that go to fakes `FAKE + 0x10 * index`.
    const VT_SLOTS: [u32; 10] = [
        0x3a8, 0x78, 0x140, 0x40, 0xc0, 0x128, 0x3a0, 0x50, 0x58, 0x1b0,
    ];
    const WIDTH_FAKE: u32 = fakes::FAKE + 0x10 * 7;
    const HEIGHT_FAKE: u32 = fakes::FAKE + 0x10 * 8;

    #[derive(Default)]
    struct Log {
        calls: Vec<[u64; 7]>,
        kick_sema: u32,
    }

    thread_local! {
        static LOG: RefCell<Option<Log>> = const { RefCell::new(None) };
    }

    /// The result the fakes answer: from the call index and target alone, as `fakes` does.
    fn det_v0(n: usize, target: u32) -> u64 {
        0x0080_0000 + (fakes::mix((n as u64) << 32 ^ target as u64) & 0x3fff0)
    }

    fn push(rec: [u64; 7]) -> Option<u64> {
        LOG.with(|l| {
            let mut l = l.borrow_mut();
            let log = l.as_mut()?;
            let n = log.calls.len();
            log.calls.push(rec);
            Some(det_v0(n, rec[0] as u32))
        })
    }

    fn record_call(c: &Cpu, target: u32) -> Option<u64> {
        push([
            target as u64,
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.f[12] as u64,
            c.f[13] as u64,
        ])
    }

    /// A gated fake in the override slot of the callee at `$addr`: with a log running, record
    /// the call and answer; without, the body the slot held before.
    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    let Some(v0) = record_call(c, $addr) else {
                        return fakes::fall_back(c, &$prev, $generated);
                    };
                    let ra = c.g[RA][0] as u32;
                    c.g[V0][0] = v0;
                    c.pc = ra;
                }
            )*
            fn install_fakes() {
                $( hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    gate_fakes! {
        (fk_3fdf88, PV_3FDF88, 0x003f_df88, ssx3_ee::s15::OVERRIDE_003FDF88, ssx3_ee::s15::f_003fdf88__generated),
        (fk_3912a8, PV_3912A8, 0x0039_12a8, ssx3_ee::s12::OVERRIDE_003912A8, ssx3_ee::s12::f_003912a8__generated),
        (fk_391360, PV_391360, 0x0039_1360, ssx3_ee::s12::OVERRIDE_00391360, ssx3_ee::s12::f_00391360__generated),
        (fk_3ff060, PV_3FF060, 0x003f_f060, ssx3_ee::s15::OVERRIDE_003FF060, ssx3_ee::s15::f_003ff060__generated),
        (fk_3fe690, PV_3FE690, 0x003f_e690, ssx3_ee::s15::OVERRIDE_003FE690, ssx3_ee::s15::f_003fe690__generated),
        (fk_3febc0, PV_3FEBC0, 0x003f_ebc0, ssx3_ee::s15::OVERRIDE_003FEBC0, ssx3_ee::s15::f_003febc0__generated),
        (fk_3fdab0, PV_3FDAB0, 0x003f_dab0, ssx3_ee::s15::OVERRIDE_003FDAB0, ssx3_ee::s15::f_003fdab0__generated),
        (fk_3fdfb0, PV_3FDFB0, 0x003f_dfb0, ssx3_ee::s15::OVERRIDE_003FDFB0, ssx3_ee::s15::f_003fdfb0__generated),
        (fk_317e30, PV_317E30, 0x0031_7e30, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_ee::s10::f_00317e30__generated),
        (fk_317d70, PV_317D70, 0x0031_7d70, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_ee::s10::f_00317d70__generated),
        (fk_394d50, PV_394D50, 0x0039_4d50, ssx3_ee::s13::OVERRIDE_00394D50, ssx3_ee::s13::f_00394d50__generated),
        (fk_3629b8, PV_3629B8, 0x0036_29b8, ssx3_ee::s12::OVERRIDE_003629B8, ssx3_ee::s12::f_003629b8__generated),
        (fk_366fe8, PV_366FE8, 0x0036_6fe8, ssx3_ee::s12::OVERRIDE_00366FE8, ssx3_ee::s12::f_00366fe8__generated),
        (fk_361eb8, PV_361EB8, 0x0036_1eb8, ssx3_ee::s12::OVERRIDE_00361EB8, ssx3_ee::s12::f_00361eb8__generated),
        (fk_37c198, PV_37C198, 0x0037_c198, ssx3_ee::s12::OVERRIDE_0037C198, ssx3_ee::s12::f_0037c198__generated),
        (fk_37c570, PV_37C570, 0x0037_c570, ssx3_ee::s12::OVERRIDE_0037C570, ssx3_ee::s12::f_0037c570__generated),
        (fk_37c720, PV_37C720, 0x0037_c720, ssx3_ee::s12::OVERRIDE_0037C720, ssx3_ee::s12::f_0037c720__generated),
        (fk_37bb10, PV_37BB10, 0x0037_bb10, ssx3_ee::s12::OVERRIDE_0037BB10, ssx3_ee::s12::f_0037bb10__generated),
        (fk_363490, PV_363490, 0x0036_3490, ssx3_ee::s12::OVERRIDE_00363490, ssx3_ee::s12::f_00363490__generated),
        (fk_362cc8, PV_362CC8, 0x0036_2cc8, ssx3_ee::s12::OVERRIDE_00362CC8, ssx3_ee::s12::f_00362cc8__generated),
        (fk_3673d0, PV_3673D0, 0x0036_73d0, ssx3_ee::s12::OVERRIDE_003673D0, ssx3_ee::s12::f_003673d0__generated),
        (fk_361f90, PV_361F90, 0x0036_1f90, ssx3_ee::s12::OVERRIDE_00361F90, ssx3_ee::s12::f_00361f90__generated),
        (fk_317e50, PV_317E50, 0x0031_7e50, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_ee::s10::f_00317e50__generated),
        (fk_367360, PV_367360, 0x0036_7360, ssx3_ee::s12::OVERRIDE_00367360, ssx3_ee::s12::f_00367360__generated),
        (fk_361f40, PV_361F40, 0x0036_1f40, ssx3_ee::s12::OVERRIDE_00361F40, ssx3_ee::s12::f_00361f40__generated),
    }

    /// The `miss` hook: the display's vtable fakes. The width and height queries answer the
    /// values the fixture stored (so both conversion arms run).
    fn my_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let v0 = record_call(c, target).expect("a log is running");
        c.g[V0][0] = match target {
            WIDTH_FAKE => c.lw(FORCE),
            HEIGHT_FAKE => c.lw(FORCE + 4),
            _ => v0,
        };
        c.pc = ra;
    }

    /// The `syscall` hook (the old body's kernel stubs): the semaphore, thread and cache
    /// calls dropped, the kick semaphore the kick hook, handlers and masks as the hooks.
    fn my_syscall(c: &mut Cpu, at: u32) {
        let ret = c.pc;
        let rec = [
            at as u64,
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.f[12] as u64,
            c.f[13] as u64,
        ];
        let kick = LOG.with(|l| l.borrow().as_ref().map_or(0, |l| l.kick_sema));
        let name = fakes::stub_name(at);
        let map = match name {
            Some("CreateThread" | "StartThread" | "DeleteThread" | "TerminateThread") => {
                Map::Drop(0)
            }
            Some("SignalSema" | "iSignalSema") if rec[1] as u32 == kick => Map::As([
                fakes::hook::KICK as u64,
                (name == Some("iSignalSema")) as u64,
                0,
                0,
                0,
                0,
                0,
            ]),
            _ => fakes::kernel_map(c, &rec),
        };
        let (logged, forced) = match map {
            Map::Keep => (rec, None),
            Map::Drop(v0) => {
                c.g[V0][0] = v0;
                c.pc = ret;
                return;
            }
            Map::As(r) => (r, None),
            Map::AsWith(r, v0) => (r, Some(v0)),
        };
        let v0 = push(logged).expect("a log is running");
        c.g[V0][0] = forced.unwrap_or(v0);
        c.pc = ret;
    }

    fn h_kick(_c: &mut Cpu, interrupt: bool) {
        push([fakes::hook::KICK as u64, interrupt as u64, 0, 0, 0, 0, 0]);
    }

    fn h_add_handler(_c: &mut Cpu, dmac: bool, cause: u32, entry: u32, arg: u32) -> i32 {
        let r = [
            fakes::hook::ADD_HANDLER as u64,
            dmac as u64,
            cause as u64,
            entry as u64,
            arg as u64,
            0,
            0,
        ];
        push(r).expect("a log is running") as i32
    }

    fn h_remove_handler(_c: &mut Cpu, dmac: bool, id: i32) -> i32 {
        push([
            fakes::hook::REMOVE_HANDLER as u64,
            dmac as u64,
            id as u32 as u64,
            0,
            0,
            0,
            0,
        ]);
        0
    }

    fn h_irq_enable(_c: &mut Cpu, dmac: bool, n: u32, enable: bool) -> bool {
        push([
            fakes::hook::IRQ_ENABLE as u64,
            dmac as u64,
            n as u64,
            enable as u64,
            0,
            0,
            0,
        ]);
        true
    }

    fn h_start_job(_c: &mut Cpu, _entry: u32, _arg: u32, _gp: u32, _sp: u32) -> i32 {
        panic!("the graphics manager starts no job");
    }

    fn h_fatal(_c: &mut Cpu, pc: u32, msg: &str) {
        panic!("fatal at {pc:#x}: {msg}");
    }

    /// Events deliver nothing: the hardware these fixtures touch may make one due.
    fn no_event(c: &mut Cpu) -> bool {
        c.next_event = CYCLE_BUDGET;
        false
    }

    /// A machine with the fakes, the game image and the hooks of this harness.
    fn machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        install_fakes();
        let r = fakes::machine(c, seed, salt, 0);
        difftest::elf_image(c);
        c.hooks.miss = my_miss;
        c.hooks.syscall = my_syscall;
        c.hooks.event = no_event;
        c.hooks.kick = h_kick;
        c.hooks.add_handler = h_add_handler;
        c.hooks.remove_handler = h_remove_handler;
        c.hooks.irq_enable = h_irq_enable;
        c.hooks.start_job = h_start_job;
        c.hooks.fatal = h_fatal;
        r
    }

    /// The manager's random fields, its display vtable (fake slots) and the words the kick
    /// and state-block code reads.
    fn manager(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, GM, 0x6d40 / 4);
        c.bus.write32(GM + gm::DISPLAY, VT);
        c.bus.write32(GM + gm::STATE_BLOCK, BLOCK_DST);
        c.bus.write32(GM + gm::KICK_SEMA, KICK_ID);
        c.bus.write32(GM + gm::KICK_SEMA + 4, KICK_ID + 1);
        for (i, off) in VT_SLOTS.into_iter().enumerate() {
            let i = i as u32;
            c.bus.write16(VT + off, (0x24 + 0x18 * i) as u16);
            c.bus.write32(VT + off + 4, fakes::FAKE + 0x10 * i);
        }
        c.g[A0][0] = GM as u64;
    }

    /// The display's answers to the width/height queries: the top bit clear or set.
    fn sizes(c: &mut Cpu, r: &mut Rng, width_top: bool, height_top: bool) {
        for (k, top) in [(0u32, width_top), (1, height_top)] {
            let v = if top {
                0x8000_0000 | r.next_u32()
            } else {
                0x100 + (r.next_u32() & 0x3ff)
            };
            c.bus.write32(FORCE + 4 * k, v);
        }
    }

    /// Run `f` on a fresh machine after `setup`; the machine, the log and the fixture's `sp`.
    /// An old body runs as generated code (`difftest::run_generated`): its libkernel stub calls
    /// run their old bodies, whose syscalls reach [`my_syscall`], instead of the stubs' halting
    /// ports (the kernel has no threads or semaphores).
    fn run(
        f: fn(&mut Cpu),
        generated: bool,
        setup: &dyn Fn(&mut Cpu, u32),
        seed: u32,
    ) -> (Box<Cpu>, Vec<[u64; 7]>, u32) {
        let mut c = difftest::fresh();
        setup(&mut c, seed);
        let sp = c.g[29][0] as u32;
        let kick_sema = c.bus.read32(GM + gm::KICK_SEMA);
        LOG.with(|l| {
            *l.borrow_mut() = Some(Log {
                calls: Vec::new(),
                kick_sema,
            })
        });
        if generated {
            difftest::run_generated(&mut c, f);
        } else {
            f(&mut c);
        }
        let log = LOG.with(|l| l.borrow_mut().take()).expect("log");
        (c, log.calls, sp)
    }

    /// Compare the old body and the typed one over `seeds` fixtures: same calls (hook calls
    /// included) with the same arguments in order, same RAM outside the stack window and the
    /// words in `skip` (the kernel object ids the old body stored).
    fn boundary(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        min_calls: usize,
        skip: &[std::ops::Range<u32>],
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut total = 0;
        if difftest::vectors::replay() {
            // The typed side alone (no oracle): its calls in order with their arguments and the
            // RAM it leaves (outside the stack window and `skip`), against the recorded outcome.
            use difftest::vectors::{Digest, check_outcome, value_or_stack};
            for seed in 0..difftest::seed_count(seeds) {
                let (b, log_b, sp) = run(typed, false, setup, seed);
                let stack = sp.wrapping_sub(0x1000)..sp;
                let mut skips = vec![stack.clone()];
                skips.extend(skip.iter().cloned());
                let mut digest = Digest::default();
                digest.ram(&b, &skips);
                digest.u64(log_b.len() as u64);
                for call in &log_b {
                    for &v in call {
                        digest.u64(value_or_stack(v, &stack));
                    }
                }
                check_outcome(seed, &digest);
                total += log_b.len();
            }
            assert!(total >= min_calls, "calls compared: {total}");
            return;
        }
        for seed in 0..difftest::seed_count(seeds) {
            let (a, log_a, sp) = run(old, true, setup, seed);
            let (b, log_b, _) = run(typed, false, setup, seed);
            total += log_a.len();
            assert_eq!(
                log_a.len(),
                log_b.len(),
                "seed {seed}: number of calls\nold:   {:x?}\ntyped: {:x?}",
                log_a.iter().map(|k| k[0]).collect::<Vec<_>>(),
                log_b.iter().map(|k| k[0]).collect::<Vec<_>>()
            );
            for (i, (x, y)) in log_a.iter().zip(&log_b).enumerate() {
                assert!(
                    difftest::same_call(x, y),
                    "seed {seed}: call {i} (target, a0-a3, f12, f13): {x:x?} vs {y:x?}"
                );
            }
            let d: Vec<String> = difftest::ram_diff(&a, &b, sp.wrapping_sub(0x1000)..sp)
                .into_iter()
                .filter(|line| {
                    let addr = line
                        .split_whitespace()
                        .nth(1)
                        .and_then(|w| w.trim_end_matches(':').strip_prefix("0x"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok());
                    !addr.is_some_and(|x| skip.iter().any(|r| r.contains(&x)))
                })
                .collect();
            assert!(d.is_empty(), "seed {seed}: {d:#?}");
        }
        assert!(total >= min_calls, "calls compared: {total}");
    }

    /// The kernel object ids the old `Renderer_Init` stored: kick semaphore, queue mutex,
    /// kick thread (`gm+0x5ac8..0x5ad4`).
    const KERNEL_IDS: std::ops::Range<u32> = GM + 0x5ac8..GM + 0x5ad4;

    /// Branches: the width and the height each with the top bit clear / set (`seed % 4`: both
    /// conversion arms of both queries), the state-block destination at eight alignments
    /// (`seed / 4 % 8`). Every call, hook call and RAM word of the start-up is compared. The old
    /// body's DMAC/VIF1/GIF register writes and idle waits (met at their first check: the
    /// hardware is idle and DMA completes inside its start) are not RAM; the typed body asks the
    /// hardware for nothing in their place (its callees are fakes here).
    #[test]
    fn renderer_init_matches() {
        fn typed(c: &mut Cpu) {
            renderer_init_adapter(c);
            let ops = fakes::take_hardware();
            assert!(ops.is_empty(), "Renderer_Init asked the hardware: {ops:x?}");
        }
        boundary(
            ssx3_ee::s12::f_00375a40__generated,
            typed,
            32,
            32 * 20,
            &[KERNEL_IDS],
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0001);
                fakes::record_hardware(c);
                manager(c, &mut r);
                sizes(c, &mut r, seed % 2 == 1, seed / 2 % 2 == 1);
                c.bus
                    .write32(GM + gm::STATE_BLOCK, BLOCK_DST + seed / 4 % 8);
                c.pc = 0x0037_5a40;
            },
        );
    }

    /// Branches: both buffer flips on both lists (`seed % 2`, `seed / 2 % 2`: the old index 0
    /// or 1 selects the queue state word), both conversion arms of width and height
    /// (`seed / 4 % 2`, `seed / 8 % 2`).
    #[test]
    fn end_frame_matches() {
        boundary(
            ssx3_ee::s12::f_00377a10__generated,
            end_frame_adapter,
            32,
            32 * 8,
            &[],
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0002);
                manager(c, &mut r);
                sizes(c, &mut r, seed / 4 % 2 == 1, seed / 8 % 2 == 1);
                c.bus.write32(GM + gm::PKT_FLIP, seed % 2);
                c.bus.write32(GM + gm::LIST_FLIP, seed / 2 % 2);
                c.pc = 0x0037_7a10;
            },
        );
    }

    /// Branches: the swap state 4 (the wait reached exactly, passed, still waiting) and another
    /// state.
    #[test]
    fn on_vblank_start_matches() {
        boundary(
            ssx3_ee::s12::f_003825f8__generated,
            on_vblank_start_adapter,
            64,
            4,
            &[],
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0003);
                manager(c, &mut r);
                let state = if seed % 4 == 3 { r.next_u32() % 8 } else { 4 };
                let count = r.next_u32() % 6;
                let wait = match seed / 4 % 3 {
                    0 => count + 1,
                    1 => r.next_u32() % 4,
                    _ => count + 3,
                };
                c.bus.write32(GM + gm::SWAP_STATE, state);
                c.bus.write32(GM + gm::COUNTER, count);
                c.bus.write32(GM + gm::WAIT_COUNT, wait);
                c.pc = 0x0038_25f8;
            },
        );
    }

    /// Branches: swap state 1 (kick), 3, and the others (0, 2, 4, 5).
    #[test]
    fn on_vif1_dma_end_matches() {
        boundary(
            ssx3_ee::s12::f_00382688__generated,
            on_vif1_dma_end_adapter,
            24,
            2,
            &[],
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0004);
                manager(c, &mut r);
                c.bus.write32(GM + gm::SWAP_STATE, seed % 6);
                c.pc = 0x0038_2688;
            },
        );
    }

    #[test]
    fn remove_interrupt_handlers_matches() {
        boundary(
            ssx3_ee::s12::f_00389118__generated,
            remove_interrupt_handlers_adapter,
            8,
            8 * 4,
            &[],
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0005);
                manager(c, &mut r);
                c.pc = 0x0038_9118;
            },
        );
    }

    /// The old body also terminates and deletes the kick thread and deletes the two
    /// semaphores (dropped by the harness); the typed one removes the handlers, frees both
    /// managers and shuts the interrupt table down.
    #[test]
    fn shutdown_matches() {
        boundary(
            ssx3_ee::s12::f_00376268__generated,
            shutdown_adapter,
            16,
            16 * 8,
            &[],
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0006);
                manager(c, &mut r);
                c.pc = 0x0037_6268;
            },
        );
    }

    #[test]
    fn graphics_man_remove_interrupt_handlers_matches() {
        boundary(
            ssx3_ee::s13::f_003946e8__generated,
            graphics_man_remove_interrupt_handlers_adapter,
            4,
            0,
            &[],
            &|c, seed| {
                let _ = machine(c, seed, 0x4731_0007);
                c.pc = 0x0039_46e8;
            },
        );
    }

    /// The GS reset settles for 70,000 cycles and delivers one event; nothing else in the
    /// start-up takes time while the hardware is idle.
    #[test]
    fn renderer_init_lets_the_reset_settle() {
        use crate::waits::testing::watch;
        run(
            |c| {
                let w = watch(c, 1, |_, _| {}, renderer_init_adapter);
                assert_eq!(w.events, [(70_000, 0x0037_5be8)]);
                assert_eq!((w.halts.len(), w.end.0), (0, 70_000));
            },
            false,
            &|c, seed| {
                let mut r = machine(c, seed, 0x4731_0001);
                manager(c, &mut r);
                sizes(c, &mut r, false, false);
                c.bus.write32(GM + gm::STATE_BLOCK, BLOCK_DST);
                c.pc = 0x0037_5a40;
            },
            0,
        );
    }
}

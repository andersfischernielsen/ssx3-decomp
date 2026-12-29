//! libmpeg's colour-space conversion without the kernel (`docs/plans/single-loop.md`, cluster n2).
//!
//! This is the fallback path: the movies normally run on the native decoder (`movie.rs` of
//! `ssx3-game`, whose OVERRIDES replace `sceMpegGetPicture` and friends), and libmpeg's EE code
//! runs only with `SSX3_NATIVE_MPEG=0` (the switch is `movie::native_mpeg()`).
//!
//! [`convert_picture_csc`] (`libmpeg_ConvertPictureCsc`, 0x409088) registers a DMAC handler
//! around a long IPU transfer. The handler it installed (`libmpeg_IpuToDmaHandler`, 0x408fb0)
//! read its transfer state (quadwords left, next address) from the caller's stack through the
//! handler argument. Here the state is [`IpuXfer`] in the machine's typed state and the handler is
//! [`ipu_to_dma_handler`], a native handler (`fn(&mut Cpu, cause, arg) -> u32`) that ignores its
//! argument (0 is registered). **The orchestrator must register it** for the entry address
//! 0x408fb0 (`register_native_handler`, like those of `game/bx/handlers.rs`): the guest body at
//! 0x408fb0 still reads its state from the argument and must never be reached with the 0 that
//! `convert_picture_csc` registers.
//!
//! `libmpeg_CopyrightExtension` (0x407d30) is a false positive of the kernel scan: it only reads
//! the extension's fields through `libmpeg_GetBits` and calls no kernel service; it stays as it is.

use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// Hardware registers.
const IPU_CTRL: u32 = 0x1000_2010;
const D_STAT: u32 = 0x1000_e010;
const D4_CHCR: u32 = 0x1000_b400;
const D4_MADR: u32 = 0x1000_b410;
const D4_QWC: u32 = 0x1000_b420;

/// DMAC channel 4 is the memory-to-IPU channel.
const TO_IPU: u32 = 4;
/// `D_STAT` bit of channel 4 (write one to acknowledge).
const D_STAT_CH4: u32 = 0x10;
/// `CHCR`: start, normal mode, from memory.
const CHCR_START: u32 = 0x101;
/// The most quadwords one `QWC` takes here, and the byte step of that many quadwords.
const CHUNK: u32 = 0xffff;
const CHUNK_BYTES: u32 = 0xf_fff0;
const ADDR_MASK: u32 = 0x0fff_ffff;

/// `DecState` offsets: the callback object `DispatchCallback` takes, and the RGB output buffer.
const DEC_CALLBACK: u32 = 0x858;
const DEC_OUT: u32 = 0xd8;
/// `Picture` offsets: source address, macroblock rows and columns.
const PIC_ADDR: u32 = 0;
const PIC_ROWS: u32 = 0xc;
const PIC_COLS: u32 = 0x10;
/// 0x18 quadwords per macroblock.
const QW_PER_MB: i32 = 0x18;
/// Macroblock count from which the large-picture converter is used.
const LARGE_MBS: i32 = 1024;
/// `IPU_CTRL` bits: error code detected (reset with the BCLR bit); busy is the sign bit.
const IPU_ECD: u64 = 0x4000;
const IPU_BCLR: u32 = 0x4000_0000;

// Guest functions that are still register-level.
const DISPATCH_CALLBACK: u32 = 0x0040_2c30;
const IPU_COMMAND: u32 = 0x0040_6df0;
const IPU_CSC: u32 = 0x0040_8b80;
const IPU_CSC_DMA: u32 = 0x0040_8df0;
/// The handler the DMAC runs when a chunk is through ([`ipu_to_dma_handler`]).
pub const IPU_TO_DMA_HANDLER: u32 = 0x0040_8fb0;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
const DISABLE_DMAC: u32 = 0x0042_4950;
const ENABLE_DMAC: u32 = 0x0042_49b8;

/// How often the IPU's busy bit is polled before the wait halts (the old loop delivered events
/// between polls; the emulated IPU is idle at once, nothing here can clear it later).
const SPINS: u32 = 4096;

const NO_ARGS: [u32; 0] = [];

/// The memory-to-IPU transfer in progress: quadwords left and the next address. Shared by
/// [`convert_picture_csc`] and [`ipu_to_dma_handler`] (was `{cnt, addr}` on the caller's stack,
/// reached through the handler argument).
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct IpuXfer {
    pub cnt: u32,
    pub addr: u32,
}

/// Wait for the IPU to stop being busy (`IPU_CTRL` bit 31); halts if it never does.
fn wait_idle(c: &mut Cpu) -> R<()> {
    for _ in 0..SPINS {
        if (c.lw(IPU_CTRL) as i64) >= 0 {
            return Ok(());
        }
    }
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "libmpeg_ConvertPictureCsc: the IPU stays busy (no event can clear it any more)",
    );
    Err(Unwound)
}

/// Start the next DMA from the memory at `addr` for `qwc` quadwords.
fn kick(c: &mut Cpu, addr: u32, qwc: u32) {
    c.sw(D4_MADR, addr as u64);
    c.sw(D4_QWC, qwc as u64);
    c.sw(D4_CHCR, CHCR_START as u64);
}

/// The colour-space conversion proper: `libmpeg_IpuCsc` for fewer than 1024 macroblocks,
/// `libmpeg_IpuCscDma` for more, into the decoder's output buffer.
fn csc(c: &mut Cpu, dec: u32, n: i32) -> R<()> {
    let out = c.lw(dec.wrapping_add(DEC_OUT)) as u32;
    let f = if n < LARGE_MBS { IPU_CSC } else { IPU_CSC_DMA };
    gcall(c, f, [dec, out, n as u32])?;
    Ok(())
}

/// `void libmpeg_ConvertPictureCsc(DecState* dec, Picture* pic)` (0x409088): convert a picture
/// to RGB through the IPU's colour-space converter. Tells the callback chain (`DispatchCallback`
/// event 2), clears an IPU error, waits for the IPU, issues `IpuCommand(dec, 0)`, then feeds the
/// source `pic[0]` (`pic[3] * pic[4]` macroblocks of 0x18 quadwords) through the to-IPU DMA: in
/// one go when it fits `0xffff` quadwords, else `0xffff` at a time with the DMAC handler
/// [`ipu_to_dma_handler`] sending the rest. The converter runs meanwhile; at the end the callback
/// chain gets event 3.
///
/// Kernel services gone: `AddDmacHandler`/`RemoveDmacHandler` are `Hooks::add_handler`/
/// `remove_handler` (channel 4, entry [`IPU_TO_DMA_HANDLER`], argument 0; the transfer state is
/// [`IpuXfer`]); `EnableDmac`/`DisableDmac` stay the (already typed) guest wrappers, `DIntr`/
/// `EIntr` stay guest calls. Not reproduced: the stack frame (only the 0x30-byte event record
/// `DispatchCallback` reads, event number at +0, is lent), cycle charges, register garbage.
pub fn convert_picture_csc(c: &mut Cpu, dec: u32, pic: u32) -> R<()> {
    lend(c, 0x30, |c, ev| -> R<()> {
        let rows = c.lw(pic.wrapping_add(PIC_ROWS)) as i32;
        let cols = c.lw(pic.wrapping_add(PIC_COLS)) as i32;
        let n = rows.wrapping_mul(cols);

        // Event 2: the callback chain stops its DMA.
        let cb = c.lw(dec.wrapping_add(DEC_CALLBACK)) as u32;
        c.sw(ev, 2);
        gcall(c, DISPATCH_CALLBACK, [cb, ev])?;

        // Clear an IPU error, wait for the IPU, give it the command, wait again.
        if c.lw(IPU_CTRL) & IPU_ECD != 0 {
            c.sw(IPU_CTRL, IPU_BCLR as u64);
        }
        wait_idle(c)?;
        gcall(c, IPU_COMMAND, [dec, 0])?;
        let src = c.lw(pic.wrapping_add(PIC_ADDR)) as u32;
        wait_idle(c)?;

        let cnt = n.wrapping_mul(QW_PER_MB) as u32;
        let addr = src & ADDR_MASK;
        *c.state::<IpuXfer>() = IpuXfer { cnt, addr };

        if (CHUNK as u64) < sx(cnt) {
            // More than one chunk: the handler sends the rest.
            let id = (c.hooks.add_handler)(c, true, TO_IPU, IPU_TO_DMA_HANDLER, 0);
            c.sw(D_STAT, D_STAT_CH4 as u64);
            gcall(c, ENABLE_DMAC, [TO_IPU])?;
            let was_on = gcall(c, DINTR, NO_ARGS)?;
            let first = c.state::<IpuXfer>().addr;
            kick(c, first, CHUNK);
            if was_on != 0 {
                gcall(c, EINTR, NO_ARGS)?;
            }
            // (The handler may have run inside `EIntr`: advance what the state holds now.)
            let st = c.state::<IpuXfer>();
            st.addr = st.addr.wrapping_add(CHUNK_BYTES) & ADDR_MASK;
            st.cnt = st.cnt.wrapping_sub(CHUNK);
            csc(c, dec, n)?;
            gcall(c, DISABLE_DMAC, [TO_IPU])?;
            (c.hooks.remove_handler)(c, true, id);
        } else {
            let was_on = gcall(c, DINTR, NO_ARGS)?;
            kick(c, addr, cnt);
            if was_on != 0 {
                gcall(c, EINTR, NO_ARGS)?;
            }
            c.state::<IpuXfer>().cnt = 0;
            csc(c, dec, n)?;
        }

        // Event 3: the callback chain restarts its DMA.
        c.sw(ev, 3);
        let cb = c.lw(dec.wrapping_add(DEC_CALLBACK)) as u32;
        gcall(c, DISPATCH_CALLBACK, [cb, ev])?;
        Ok(())
    })
}

fn a_convert_picture_csc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (dec, pic) = (crate::abi::arg(c, 0), crate::abi::arg(c, 1));
    if convert_picture_csc(c, dec, pic).is_ok() {
        c.g[RA][0] = ra;
        crate::abi::ret(c);
    }
}

/// `libmpeg_IpuToDmaHandler` (0x408fb0), the DMAC channel 4 handler of a long to-IPU transfer:
/// acknowledge the interrupt and send the next chunk (at most 0xffff quadwords) from the saved
/// address. Returns 1 when nothing was left, else 0. The `ei` the old body ended with is the
/// kernel's restore of the status register. `arg` is unused (the old body got a pointer to the
/// transfer state on the caller's stack).
pub fn ipu_to_dma_handler(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    c.sw(D_STAT, D_STAT_CH4 as u64);
    let IpuXfer { cnt, addr } = *c.state::<IpuXfer>();
    let left = sx(cnt);
    if left == 0 {
        return 1;
    }
    if (CHUNK as u64) < left {
        kick(c, addr, CHUNK);
        *c.state::<IpuXfer>() = IpuXfer {
            cnt: cnt.wrapping_sub(CHUNK),
            addr: addr.wrapping_add(CHUNK_BYTES) & ADDR_MASK,
        };
    } else {
        kick(c, addr, cnt);
        c.state::<IpuXfer>().cnt = 0;
    }
    0
}

/// `sceMpeg` system struct: pointer to the work area (`DecState`-like) at +0x40.
const SYS_WORK: u32 = 0x40;
/// Work area offsets the picture requests latch into.
const W_CLEAR: u32 = 0xb0;
const W_FLAGS: u32 = 0xd8;
const W_X: u32 = 0xdc;
const W_Y: u32 = 0xe0;
const W_ARG: u32 = 0xe4;
/// The picture-format flags word: the request's low 28 bits and the RAW8 format bit.
const FLAGS_KEEP: u32 = 0x0fff_ffff;
const FLAGS_RAW8: u32 = 0x2000_0000;
/// `libmpeg_GetPictureCommon`.
const GET_PICTURE_COMMON: u32 = 0x0040_2e10;

/// `int sceMpegGetPictureRAW8(sys, flags, arg)` (0x402a58): latch the picture request into the
/// work area at `sys[0x40]` (`+0xe4` the raw `arg`, `+0xd8` the RAW8 flags, `+0xdc`/`+0xb0`/`+0xe0`
/// cleared), then `libmpeg_GetPictureCommon(sys, flags', arg, work)`. Returns its result.
/// Not reproduced: the stack frame, cycle charges, register garbage.
pub fn sce_mpeg_get_picture_raw8(c: &mut Cpu, sys: u32, flags: u32, arg: u32) -> R<u32> {
    let flags = (flags & FLAGS_KEEP) | FLAGS_RAW8;
    let work = c.lw(sys.wrapping_add(SYS_WORK)) as u32;
    c.sw(work.wrapping_add(W_ARG), arg as u64);
    c.sw(work.wrapping_add(W_FLAGS), flags as u64);
    c.sw(work.wrapping_add(W_X), 0);
    c.sw(work.wrapping_add(W_CLEAR), 0);
    c.sw(work.wrapping_add(W_Y), 0);
    gcall(c, GET_PICTURE_COMMON, [sys, flags, arg, work])
}

/// `int sceMpegGetPictureRAW8xy(sys, flags, x, y)` (0x402aa0): like RAW8 but latches the
/// position: `+0xdc` = `x << 4`, `+0xe0` = `y << 4`, `+0xe4` = `x * y` (low 32 bits), `+0xb0`
/// cleared; calls `libmpeg_GetPictureCommon(sys, flags', x << 4, y << 4)`. Returns its result.
/// (`t0` held the product in the old body at the call; it is set the same here.)
pub fn sce_mpeg_get_picture_raw8xy(c: &mut Cpu, sys: u32, flags: u32, x: u32, y: u32) -> R<u32> {
    let prod = (x as i32).wrapping_mul(y as i32) as u32;
    let flags = (flags & FLAGS_KEEP) | FLAGS_RAW8;
    let (x16, y16) = (x << 4, y << 4);
    let work = c.lw(sys.wrapping_add(SYS_WORK)) as u32;
    c.sw(work.wrapping_add(W_Y), y16 as u64);
    c.sw(work.wrapping_add(W_FLAGS), flags as u64);
    c.sw(work.wrapping_add(W_ARG), prod as u64);
    c.sw(work.wrapping_add(W_X), x16 as u64);
    c.sw(work.wrapping_add(W_CLEAR), 0);
    c.g[T0][0] = sx(prod);
    gcall(c, GET_PICTURE_COMMON, [sys, flags, x16, y16])
}

fn a_sce_mpeg_get_picture_raw8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (
        crate::abi::arg(c, 0),
        crate::abi::arg(c, 1),
        crate::abi::arg(c, 2),
    );
    if let Ok(v) = sce_mpeg_get_picture_raw8(c, a0, a1, a2) {
        c.g[RA][0] = ra;
        crate::abi::set_ret(c, v);
        crate::abi::ret(c);
    }
}

fn a_sce_mpeg_get_picture_raw8xy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2, a3) = (
        crate::abi::arg(c, 0),
        crate::abi::arg(c, 1),
        crate::abi::arg(c, 2),
        crate::abi::arg(c, 3),
    );
    if let Ok(v) = sce_mpeg_get_picture_raw8xy(c, a0, a1, a2, a3) {
        c.g[RA][0] = ra;
        crate::abi::set_ret(c, v);
        crate::abi::ret(c);
    }
}

/// The replacements of this unit: (address, register adapter, name). The handler is registered
/// natively by the orchestrator (see the module comment), not through this table.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_9088,
        a_convert_picture_csc,
        "libmpeg_ConvertPictureCsc",
    ),
    (
        0x0040_2a58,
        a_sce_mpeg_get_picture_raw8,
        "sceMpegGetPictureRAW8",
    ),
    (
        0x0040_2aa0,
        a_sce_mpeg_get_picture_raw8xy,
        "sceMpegGetPictureRAW8xy",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, boundary_mapped, hook, kernel_map};
    use crate::difftest::{DATA, elf_image, fresh};

    const DEC: u32 = DATA + 0x1000;
    const PIC: u32 = DATA + 0x1800;
    const CB_OBJ: u32 = DATA + 0x2000;
    const OUT_BUF: u32 = DATA + 0x3000;
    /// What the fixture's `DIntr` answers (nonzero: interrupts were on, `EIntr` follows).
    const DINTR_ANSWER: u32 = DATA + 0x4000;
    /// Gate word: while it holds `MAGIC` the real callees (called through their override slots,
    /// so they run on both sides) are replaced by leaves; the real `IpuCscDma` and friends spin
    /// on the DMA and IPU state the fixture cannot finish.
    const GATE: u32 = DATA + 0x4100;
    const MAGIC: u32 = 0x6d70_6567;

    macro_rules! leaf {
        ($name:ident, $slot:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), ssx3_ee::s15::$gen);
                }
                c.g[V0][0] = 0;
                crate::abi::ret(c);
            }
        };
    }
    leaf!(leaf_dispatch, OVERRIDE_00402C30, f_00402c30__generated);
    leaf!(leaf_ipu_command, OVERRIDE_00406DF0, f_00406df0__generated);
    leaf!(leaf_csc, OVERRIDE_00408B80, f_00408b80__generated);
    leaf!(leaf_csc_dma, OVERRIDE_00408DF0, f_00408df0__generated);
    leaf!(
        leaf_get_picture_common,
        OVERRIDE_00402E10,
        f_00402e10__generated
    );

    fn hook_leaves() {
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
            leaf_dispatch,
            fakes::prev_cell(leaf_dispatch),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406DF0),
            leaf_ipu_command,
            fakes::prev_cell(leaf_ipu_command),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408B80),
            leaf_csc,
            fakes::prev_cell(leaf_csc),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408DF0),
            leaf_csc_dma,
            fakes::prev_cell(leaf_csc_dma),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402E10),
            leaf_get_picture_common,
            fakes::prev_cell(leaf_get_picture_common),
        );
    }

    /// The RAM the transfers read (the real IPU's DMA reads it; far from the fixtures).
    const SRC: u32 = 0x0100_0000;

    /// The old body's kernel calls as the typed side makes them: handler registration with
    /// argument 0 (the old body passed a stack pointer), `DIntr` answered from the fixture, the
    /// guarded `Enable/DisableDmac` wrappers kept as guest calls (the typed side calls them too).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            DINTR => return Map::AsWith(*r, c.bus.read32(DINTR_ANSWER) as u64),
            ENABLE_DMAC | DISABLE_DMAC => return Map::Keep,
            _ => {}
        }
        match kernel_map(c, r) {
            Map::As(mut a) if a[0] == hook::ADD_HANDLER as u64 => {
                a[4] = 0;
                Map::As(a)
            }
            m => m,
        }
    }

    /// Macroblock rows and columns by seed: 5, 1023, 1024 macroblocks (the converter switch),
    /// 2730 (0xffe8 quadwords: one go) and 2731 (0x10008: chunked) at the 0xffff boundary, 2760,
    /// 3000, and 0 (an empty picture).
    fn dims(seed: u32) -> (u32, u32) {
        [
            (1, 5),
            (1, 1023),
            (1, 1024),
            (35, 78),
            (2731, 1),
            (40, 69),
            (3000, 1),
            (7, 0),
        ][seed as usize % 8]
    }

    #[test]
    fn convert_picture_csc_matches_the_generated_body() {
        // Reached: one-go and chunked transfers (n <= 2730 / n >= 2731), IpuCsc (n < 1024) and
        // IpuCscDma, DIntr answering 0 and 1 (EIntr or not), source addresses with the high
        // bits set (the mask), the empty picture. Not reached: the IPU error clear (the
        // fixture's IPU never has the error bit) and the busy wait (the IPU is idle).
        boundary_mapped(
            ssx3_ee::s15::f_00409088__generated,
            a_convert_picture_csc,
            64,
            &|c, seed| {
                elf_image(c);
                hook_leaves();
                let mut r = fakes::machine(c, seed, 0x0040_9088, 0);
                c.bus.write32(GATE, MAGIC);
                c.pc = 0x0040_9088;
                let (rows, cols) = dims(seed);
                c.bus.write32(DEC + DEC_CALLBACK, CB_OBJ);
                c.bus.write32(DEC + DEC_OUT, OUT_BUF);
                c.bus.write32(
                    PIC + PIC_ADDR,
                    SRC | (r.next_u32() & 0xf000_0000) | 0x1_0000,
                );
                c.bus.write32(PIC + PIC_ROWS, rows);
                c.bus.write32(PIC + PIC_COLS, cols);
                c.bus.write32(DINTR_ANSWER, seed / 8 % 2);
                c.g[A0][0] = sx(DEC);
                c.g[A1][0] = sx(PIC);
            },
            map,
            &[],
        );
    }

    /// The handler against the old body: the chunk and the final piece, a negative count, none
    /// left; the state (old: the struct in RAM), the DMA registers, `D_STAT` and the result. In a
    /// replay the typed side's are its recorded outcome.
    #[test]
    fn ipu_to_dma_handler_matches_the_generated_body() {
        const XFER: u32 = DATA + 0x1000;
        let cnts = [0, 5, 0xffff, 0x1_0000, 0x2_0000, 0x1_ffff, 0xdead_beef, 1];
        for seed in 0..64u32 {
            let cnt = cnts[seed as usize % 8];
            let addr = SRC + (seed / 8) * 0x1230;

            if crate::difftest::vectors::replay() {
                use crate::difftest::vectors::{Digest, check_outcome};
                let mut new = fresh();
                *new.state::<IpuXfer>() = IpuXfer { cnt, addr };
                let v_new = ipu_to_dma_handler(&mut new, 4, 0);
                let st = *new.state::<IpuXfer>();
                let mut d = Digest::default();
                d.u64(v_new as u64);
                d.u64(st.cnt as u64);
                d.u64(st.addr as u64);
                for reg in [D4_MADR, D4_QWC, D_STAT] {
                    d.u64(new.lw(reg));
                }
                check_outcome(seed, &d);
                continue;
            }

            let mut old = fresh();
            old.bus.write32(XFER, cnt);
            old.bus.write32(XFER + 4, addr);
            old.g[A0][0] = TO_IPU as u64;
            old.g[A1][0] = XFER as u64;
            old.pc = IPU_TO_DMA_HANDLER;
            ssx3_ee::s15::f_00408fb0__generated(&mut old);
            let v_old = old.g[V0][0] as u32;

            let mut new = fresh();
            *new.state::<IpuXfer>() = IpuXfer { cnt, addr };
            let v_new = ipu_to_dma_handler(&mut new, 4, 0);

            assert_eq!(v_old, v_new, "seed {seed}: result");
            let st = *new.state::<IpuXfer>();
            assert_eq!(
                (old.bus.read32(XFER), old.bus.read32(XFER + 4)),
                (st.cnt, st.addr),
                "seed {seed}: state"
            );
            for reg in [D4_MADR, D4_QWC, D_STAT] {
                assert_eq!(old.lw(reg), new.lw(reg), "seed {seed}: register {reg:#x}");
            }
        }
    }

    const SYS: u32 = DATA + 0x5000;
    const WORK: u32 = DATA + 0x5200;

    fn picture_setup(c: &mut Cpu, seed: u32, pc: u32) {
        elf_image(c);
        hook_leaves();
        let mut r = fakes::machine(c, seed, pc as u64, 0);
        c.bus.write32(GATE, MAGIC);
        c.pc = pc;
        c.bus.write32(SYS + SYS_WORK, WORK);
        // Old work contents: garbage the request must overwrite.
        for off in [W_CLEAR, W_FLAGS, W_X, W_Y, W_ARG] {
            c.bus.write32(WORK + off, r.next_u32());
        }
        let small = [
            0,
            1,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_ffff,
            0x1234_5678,
            0x0800_0000,
            7,
        ];
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = sx(if seed % 2 == 0 {
            r.next_u32()
        } else {
            small[seed as usize / 2 % 8]
        });
        c.g[A3][0] = sx(if seed % 3 == 0 {
            r.next_u32()
        } else {
            small[seed as usize / 3 % 8]
        });
    }

    /// Every seed reaches the whole body (no branches): random and edge request words (sign
    /// bits, products that overflow 32 bits); `GetPictureCommon` is a leaf in the fixture, so
    /// the call arguments and the work area are what is compared.
    #[test]
    fn sce_mpeg_get_picture_raw8_matches_the_generated_body() {
        boundary_mapped(
            ssx3_ee::s15::f_00402a58__generated,
            a_sce_mpeg_get_picture_raw8,
            64,
            &|c, seed| picture_setup(c, seed, 0x0040_2a58),
            map,
            &[],
        );
    }

    #[test]
    fn sce_mpeg_get_picture_raw8xy_matches_the_generated_body() {
        boundary_mapped(
            ssx3_ee::s15::f_00402aa0__generated,
            a_sce_mpeg_get_picture_raw8xy,
            64,
            &|c, seed| picture_setup(c, seed, 0x0040_2aa0),
            map,
            &[],
        );
    }
}

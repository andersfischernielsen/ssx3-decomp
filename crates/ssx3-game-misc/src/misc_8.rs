//! `misc_8` (misc), native (cluster n32, list `list-n32-misc-misc-8`): EA RefPack
//! decompression and the pad actuator DMA paths (the stream chunk parser and read callbacks moved
//! to `ssx3_game_sys::ea_stream::read`).
//!
//! Pad slot tables and the debug flag stay in guest RAM at their real layouts,
//! through the named offsets below. Calls into code that is still register-level (the SIF/DMA
//! layer, `scePrintf`) stay `gcall`s by address,
//! so the call logs match the old bodies'.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due). The one
//! guest stack buffer is the 16-byte `sceSifDmaData` structure that `libpad_SendActDma` lends
//! to `sceSifSetDma` in the old frame size (`0x150`). Kernel services: none. No function is
//! held out of `TYPED`.

#[cfg(test)]
const STREAM_FILE_PARSE_CHUNKS: u32 = 0x003d_fed0;
#[cfg(test)]
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
#[cfg(test)]
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const STREAM_FILE_ISSUE_READ: u32 = 0x003e_03d0;
#[cfg(test)]
const STREAM_FILE_START_NEXT_REQUEST: u32 = 0x003e_0270;
#[cfg(test)]
const EA_FILE_RELEASE_REQUEST: u32 = 0x003d_d310;
#[cfg(test)]
const EA_FILE_QUEUE_OPEN: u32 = 0x003d_d4e8;
#[cfg(test)]
const EA_FILE_QUEUE_CLOSE: u32 = 0x003d_d5a0;
#[cfg(test)]
const STR_CMP: u32 = 0x0041_65a8;
#[cfg(test)]
const STR_CPY: u32 = 0x0041_66f4;
/// The SIF/DMA layer and the libpad helpers.
#[cfg(test)]
const SCE_SIF_DMA_STAT: u32 = 0x0042_4140;
#[cfg(test)]
const SCE_SIF_SET_DMA: u32 = 0x0042_4160;
#[cfg(test)]
const SYNC_DCACHE: u32 = 0x0042_4698;
const SCE_PRINTF: u32 = 0x0042_5c60;
#[cfg(test)]
const LIBPAD_GET_DMA_BUFFER: u32 = 0x003f_f9a8;
#[cfg(test)]
const LIBPAD_SEND_ACT_DMA: u32 = 0x003f_f390;

// --- Helpers. ---------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd8(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

// --- RefPack_Decode (0x003b49d0). -------------------------------------------------------------

const RP_HEADER_FOUR: u32 = 0x8000;
const RP_HEADER_PACKED: u32 = 0x100;

/// Literal copies: 2-byte, 3-byte, 4-byte, long and end forms.
const RP_LIT_2: u32 = 0x003b_4ac0;
const RP_MATCH_2: u32 = 0x003b_4b00;
const RP_LIT_3: u32 = 0x003b_4b58;
const RP_MATCH_3: u32 = 0x003b_4b98;
const RP_LIT_4: u32 = 0x003b_4bf8;
const RP_MATCH_4: u32 = 0x003b_4c48;
const RP_LIT_LONG: u32 = 0x003b_4c90;
const RP_LIT_END: u32 = 0x003b_4cd0;
/// Main control-loop back-edge heads (`long literal` / other commands).
const RP_LOOP_LONG: u32 = 0x003b_4a88;
const RP_LOOP_OTHER: u32 = 0x003b_4a8c;

/// Copy `count` bytes from `src` to `dst`, byte by byte (the match copies may overlap and must
/// stay forward), checking for events at the old loop head after every non-final byte.
fn refpack_copy_bytes(
    c: &mut Cpu,
    mut src: u32,
    mut dst: u32,
    count: u32,
    head: u32,
) -> (u32, u32) {
    let mut left = count;
    while left != 0 {
        let b = rd8(c, src);
        src = src.wrapping_add(1);
        wr8(c, dst, b);
        dst = dst.wrapping_add(1);
        left -= 1;
        if left != 0 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    (src, dst)
}

/// `int RefPack_Decode(u8* dst, const u8* src, int* consumed)` (0x3b49d0): EA RefPack (QFS)
/// decompression. The header gives the unpacked size (3 or 4 big-endian bytes, after an
/// optional packed-size field when flag 0x100 is set); then control bytes: `0xxxxxxx` (2-byte
/// form: 0-3 literals, a 3-10 byte match up to 1 KiB back), `10xxxxxx` (3-byte form: 4-67
/// bytes up to 16 KiB back), `110xxxxx` (4-byte form: 5-1028 bytes up to 128 KiB back),
/// `111xxxxx` below 0xfc (4-112 literals), and 0xfc-0xff (0-3 literals, end). Returns the
/// unpacked size (0 for a null `src`) and stores the bytes read to `*consumed` if given.
pub fn refpack_decode(c: &mut Cpu, dst: u32, src: u32, consumed: u32) -> u32 {
    let mut out = dst;
    let mut p = src;
    let mut size = 0u32;
    if src != 0 {
        let h0 = rd8(c, src) as u32;
        let h1 = rd8(c, src.wrapping_add(1)) as u32;
        let flags = h0.wrapping_shl(8).wrapping_add(h1);
        let four = (flags & RP_HEADER_FOUR) != 0;
        let packed = (flags & RP_HEADER_PACKED) != 0;
        if four {
            p = if packed {
                src.wrapping_add(6)
            } else {
                src.wrapping_add(2)
            };
            let mut s = 0u32;
            for _ in 0..4 {
                s = s.wrapping_shl(8) | rd8(c, p) as u32;
                p = p.wrapping_add(1);
            }
            size = s;
        } else {
            p = if packed {
                src.wrapping_add(5)
            } else {
                src.wrapping_add(2)
            };
            let mut s = 0u32;
            for _ in 0..3 {
                s = s.wrapping_shl(8) | rd8(c, p) as u32;
                p = p.wrapping_add(1);
            }
            size = s;
        }

        let mut ctl = rd8(c, p) as u32;
        p = p.wrapping_add(1);
        loop {
            if (ctl & 0x80) == 0 {
                // 0ooccrrr oooooooo: r literals, then c+3 bytes from o+1 back.
                let second = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let lit = ctl & 3;
                if lit != 0 {
                    let (np, no) = refpack_copy_bytes(c, p, out, lit, RP_LIT_2);
                    p = np;
                    out = no;
                }
                let offset = ((ctl & 0x60) << 3) | second;
                let len = ((ctl & 0x1c) >> 2) + 3;
                let ref_at = out.wrapping_sub(1).wrapping_sub(offset);
                let (_, no) = refpack_copy_bytes(c, ref_at, out, len, RP_MATCH_2);
                out = no;
                ctl = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RP_LOOP_OTHER);
                }
            } else if (ctl & 0x40) == 0 {
                // 10cccccc rroooooo oooooooo: r literals, c+4 bytes.
                let second = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let third = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let lit = second >> 6;
                if lit != 0 {
                    let (np, no) = refpack_copy_bytes(c, p, out, lit, RP_LIT_3);
                    p = np;
                    out = no;
                }
                let offset = ((second & 0x3f) << 8) | third;
                let len = (ctl & 0x3f) + 4;
                let ref_at = out.wrapping_sub(1).wrapping_sub(offset);
                let (_, no) = refpack_copy_bytes(c, ref_at, out, len, RP_MATCH_3);
                out = no;
                ctl = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RP_LOOP_OTHER);
                }
            } else if (ctl & 0x20) == 0 {
                // 110occrr oooooooo oooooooo cccccccc: r literals, then the long match.
                let second = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let third = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let fourth = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let lit = ctl & 3;
                if lit != 0 {
                    let (np, no) = refpack_copy_bytes(c, p, out, lit, RP_LIT_4);
                    p = np;
                    out = no;
                }
                let high = ((ctl & 0x10) >> 4) << 16;
                let offset = high | (second << 8) | third;
                let len = ((ctl & 0x0c) << 6) + fourth + 5;
                let ref_at = out.wrapping_sub(1).wrapping_sub(offset);
                let (_, no) = refpack_copy_bytes(c, ref_at, out, len, RP_MATCH_4);
                out = no;
                ctl = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RP_LOOP_OTHER);
                }
            } else {
                // 111rrrrr: (r+1)*4 literals, or the end code (0xfc-0xff).
                let run = ((ctl & 0x1f) << 2) + 4;
                if run <= 0x70 {
                    let (np, no) = refpack_copy_bytes(c, p, out, run, RP_LIT_LONG);
                    p = np;
                    out = no;
                    if event_due(c) {
                        deliver_event_here(c, RP_LOOP_LONG);
                    }
                    ctl = rd8(c, p) as u32;
                    p = p.wrapping_add(1);
                    continue;
                }
                let lit = ctl & 3;
                if lit != 0 {
                    let (np, _) = refpack_copy_bytes(c, p, out, lit, RP_LIT_END);
                    p = np;
                }
                break;
            }
        }
    }
    let used = p.wrapping_sub(src);
    if consumed != 0 {
        wr32(c, consumed, used);
    }
    size
}

fn a_refpack_decode(c: &mut Cpu) {
    adapt(c, e_refpack_decode)
}

fn e_refpack_decode(c: &mut Cpu, a: &Args) -> Done {
    let dst = a.w(0);
    let src = a.w(1);
    let consumed = a.w(2);
    Ok(Out::word(refpack_decode(c, dst, src, consumed)))
}

// --- StreamFile_ParseChunks (0x003dfed0). -----------------------------------------------------

// --- StreamFile_OnRead (0x003e0170). ----------------------------------------------------------

// --- StreamFile_StartNextRequest (0x003e0270). ------------------------------------------------

// --- libpad_SendActDma (0x003ff390). ----------------------------------------------------------

/// libpad's per-port/slot state table (0x526250): 0x70 bytes per port, 0x1c per slot.
const PAD_SLOTS: u32 = 0x0052_6250;
const PAD_PORT_STRIDE: u32 = 0x70;
const PAD_SLOT_STRIDE: u32 = 0x1c;
/// Slot fields: actuator packet buffer (+4), IOP destination (+8), last DMA id (+0xc).
const PAD_ACT_BUF: u32 = 0x4;
const PAD_IOP_DEST: u32 = 0x8;
const PAD_DMA_ID: u32 = 0xc;
/// libpad's debug-print flag (0x4515cc) and the "busy" message (0x497888).
const PAD_DEBUG_BASE: u32 = 0x0045_0000;
const PAD_DEBUG_FLAG: u32 = 0x15cc;
const PAD_BUSY_MSG: u32 = 0x0049_7888;
/// The 16-byte `sceSifDmaData` record lent to `sceSifSetDma`.
const PAD_DMA_RECORD: u32 = 0x10;

/// `int libpad_SendActDma(int port, int slot)` (0x3ff390): send the slot's actuator (vibration)
/// packet to the IOP. If the previous DMA is still running (`sceSifDmaStat >= 0`) it gives up
/// (printing a message when libpad debugging is on) and returns 0; otherwise it bumps the packet
/// counter, writes back the buffer, DMAs 0x20 bytes into the IOP's double-buffered destination
/// and records the DMA id (returns 1; 0 and the message when `sceSifSetDma` fails).
pub fn libpad_send_act_dma(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    let slot_entry = PAD_SLOTS
        .wrapping_add(port.wrapping_mul(PAD_PORT_STRIDE))
        .wrapping_add(slot.wrapping_mul(PAD_SLOT_STRIDE));
    let act = rd32(c, slot_entry.wrapping_add(PAD_ACT_BUF));
    let dma_id = rd32(c, slot_entry.wrapping_add(PAD_DMA_ID));
    let mut busy = false;
    if dma_id != 0 {
        let _ = ssx3_game_sys::sif::call_sce_sif_dma_stat_a(c, dma_id)?;
        let stat = c.g[V0][0];
        busy = (stat as i64) >= 0;
    }
    if !busy {
        let counter = rd32(c, act).wrapping_add(1);
        let dest_base = rd32(c, slot_entry.wrapping_add(PAD_IOP_DEST));
        let half = (counter & 1) << 5;
        let dest = dest_base.wrapping_add(half);
        let _buf_end = act.wrapping_add(0x1f);
        wr32(c, act, counter);
        ssx3_game_sys::kernel::call_dcache_guarded_a_424698(c)?;
        let (id_low, id_full) = lend(c, PAD_DMA_RECORD, |c, base| -> R<(u32, u64)> {
            wr32(c, base, act);
            wr32(c, base.wrapping_add(4), dest);
            wr32(c, base.wrapping_add(8), 0x20);
            wr32(c, base.wrapping_add(0xc), 0);
            let low = ssx3_game_sys::sif::call_sce_sif_set_dma_a(c, base, 1)?;
            Ok((low, c.g[V0][0]))
        })?;
        if id_full != 0 {
            wr32(c, slot_entry.wrapping_add(PAD_DMA_ID), id_low);
            return Ok(1);
        }
    }
    if rd32(c, PAD_DEBUG_BASE.wrapping_add(PAD_DEBUG_FLAG)) != 0 {
        gcall(c, SCE_PRINTF, [PAD_BUSY_MSG])?;
    }
    Ok(0)
}

fn a_libpad_send_act_dma(c: &mut Cpu) {
    adapt(c, e_libpad_send_act_dma)
}

fn e_libpad_send_act_dma(c: &mut Cpu, a: &Args) -> Done {
    let port = a.w(0);
    let slot = a.w(1);
    Ok(Out::word(libpad_send_act_dma(c, port, slot)?))
}

// --- scePadSetActDirect (0x00400190). ---------------------------------------------------------

/// Slot field: the pad's DMA receive buffer (two 0x80-byte halves; the current one has the
/// connection state byte at +0x72, 1 = stable).
const PAD_STATE_STABLE: u8 = 1;
const PAD_DMA_STATE: u32 = 0x72;
/// Actuator packet: command (+4) = 1, length (+8) = 6, the six motor bytes at +0xc.
const PAD_ACT_CMD: u32 = 0x4;
const PAD_ACT_LEN: u32 = 0x8;
const PAD_ACT_DATA: u32 = 0xc;
const PAD_ACT_BYTES: u32 = 6;

/// `int scePadSetActDirect(int port, int slot, const u8* data)` (0x400190): set the vibration
/// motors of a connected pad. Returns 0 unless the pad's state is "stable"; then copies the six
/// actuator bytes into the slot's actuator packet (command 1, length 6) and sends it
/// (`libpad_SendActDma`), returning 1 when that succeeded.
pub fn sce_pad_set_act_direct(c: &mut Cpu, port: u32, slot: u32, data: u32) -> R<u32> {
    let dma = crate::misc_5::call_libpad_get_dma_buffer(c, port, slot)?;
    if rd8(c, dma.wrapping_add(PAD_DMA_STATE)) != PAD_STATE_STABLE {
        return Ok(0);
    }
    let slot_entry = PAD_SLOTS
        .wrapping_add(port.wrapping_mul(PAD_PORT_STRIDE))
        .wrapping_add(slot.wrapping_mul(PAD_SLOT_STRIDE));
    let packet = rd32(c, slot_entry.wrapping_add(PAD_ACT_BUF));
    let dst = packet.wrapping_add(PAD_ACT_DATA);
    let mut i = 0u32;
    loop {
        let b = rd8(c, data.wrapping_add(i));
        wr8(c, dst.wrapping_add(i), b);
        i = i.wrapping_add(1);
        let more = (i as i64) < PAD_ACT_BYTES as i64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_01f0);
        }
    }
    wr32(c, packet.wrapping_add(PAD_ACT_CMD), 1);
    wr32(c, packet.wrapping_add(PAD_ACT_LEN), PAD_ACT_BYTES);
    let _ = call_libpad_send_act_dma(c, port, slot)?;
    let sent = c.g[V0][0];
    Ok(((sent ^ 1) == 0) as u32)
}

fn a_sce_pad_set_act_direct(c: &mut Cpu) {
    adapt(c, e_sce_pad_set_act_direct)
}

fn e_sce_pad_set_act_direct(c: &mut Cpu, a: &Args) -> Done {
    let port = a.w(0);
    let slot = a.w(1);
    let data = a.w(2);
    Ok(Out::word(sce_pad_set_act_direct(c, port, slot, data)?))
}

/// libpad_SendActDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libpad_send_act_dma(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ff390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_libpad_send_act_dma)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let port = x0;
        let slot = x1;
        if let Ok(v) = libpad_send_act_dma(c, port, slot) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_49d0, a_refpack_decode, "RefPack_Decode"),
    (0x003f_f390, a_libpad_send_act_dma, "libpad_SendActDma"),
    (0x0040_0190, a_sce_pad_set_act_direct, "scePadSetActDirect"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const EA_FILE_SET_REQUEST_CALLBACK: u32 = 0x003d_cf70;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_8`).
    const GATE: u32 = DATA + 0x4980;
    const MAGIC: u32 = 0x5e32_0029;

    /// The private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    /// Config words used by the gated fakes (zeroed by `prepare`).
    const CFG_UNWIND: u32 = FIX + 0x10;
    const CFG_LOCK_MUTATE: u32 = FIX + 0x14;
    const CFG_RELEASED: u32 = FIX + 0x18;
    const CFG_PARSED: u32 = FIX + 0x1c;
    const CFG_OPEN: u32 = FIX + 0x20;
    const CFG_CLOSE: u32 = FIX + 0x24;
    const CFG_DMA_STAT: u32 = FIX + 0x28;
    const CFG_SET_DMA: u32 = FIX + 0x2c;
    const CFG_SEND: u32 = FIX + 0x30;
    const CFG_JOURNAL: u32 = FIX + 0x200;

    const ENTRY_REFPAK: u32 = 0x003b_49d0;
    const ENTRY_SEND_ACT_DMA: u32 = 0x003f_f390;
    const ENTRY_SET_ACT_DIRECT: u32 = 0x0040_0190;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn unwind_if_armed(c: &mut Cpu, target: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == target {
            c.g[V0][0] = sx(0);
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| {
            if unwind_if_armed(c, EA_MUTEX_LOCK) { return; }
            let mutate = c.bus.read32(CFG_LOCK_MUTATE);
            if mutate != 0 { c.bus.write32(mutate, 4); }
            answer(c, 0);
        };
        fake_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| {
            if unwind_if_armed(c, EA_MUTEX_UNLOCK) { return; }
            answer(c, 0);
        };
        fake_release_request s14 OVERRIDE_003DD310 f_003dd310__generated |c| {
            if unwind_if_armed(c, EA_FILE_RELEASE_REQUEST) { return; }
            let v = c.bus.read32(CFG_RELEASED);
            answer(c, v);
        };
        fake_parse_chunks s14 OVERRIDE_003DFED0 f_003dfed0__generated |c| {
            if unwind_if_armed(c, STREAM_FILE_PARSE_CHUNKS) { return; }
            let v = c.bus.read32(CFG_PARSED);
            answer(c, v);
        };
        fake_start_next_request s14 OVERRIDE_003E0270 f_003e0270__generated |c| {
            if unwind_if_armed(c, STREAM_FILE_START_NEXT_REQUEST) { return; }
            answer(c, 0);
        };
        fake_issue_read s14 OVERRIDE_003E03D0 f_003e03d0__generated |c| {
            if unwind_if_armed(c, STREAM_FILE_ISSUE_READ) { return; }
            answer(c, 0);
        };
        fake_queue_open s14 OVERRIDE_003DD4E8 f_003dd4e8__generated |c| {
            if unwind_if_armed(c, EA_FILE_QUEUE_OPEN) { return; }
            let v = c.bus.read32(CFG_OPEN);
            answer(c, v);
        };
        fake_queue_close s14 OVERRIDE_003DD5A0 f_003dd5a0__generated |c| {
            if unwind_if_armed(c, EA_FILE_QUEUE_CLOSE) { return; }
            let v = c.bus.read32(CFG_CLOSE);
            answer(c, v);
        };
        fake_set_callback s14 OVERRIDE_003DCF70 f_003dcf70__generated |c| {
            if unwind_if_armed(c, EA_FILE_SET_REQUEST_CALLBACK) { return; }
            answer(c, 0);
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            if unwind_if_armed(c, STR_CMP) { return; }
            let a = c.g[A0][0] as u32;
            let b = c.g[A1][0] as u32;
            let mut i = 0u32;
            loop {
                let x = c.bus.read8(a.wrapping_add(i)) as u8;
                let y = c.bus.read8(b.wrapping_add(i)) as u8;
                if x != y {
                    answer(c, (x as i32 - y as i32) as u32);
                    return;
                }
                if x == 0 || i >= 0x100 {
                    answer(c, 0);
                    return;
                }
                i = i.wrapping_add(1);
            }
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            if unwind_if_armed(c, STR_CPY) { return; }
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            loop {
                let b = c.bus.read8(src.wrapping_add(i)) as u8;
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 || i >= 0x100 {
                    break;
                }
                i = i.wrapping_add(1);
            }
            answer(c, dst);
        };
        fake_dma_stat s15 OVERRIDE_00424140 f_00424140__generated |c| {
            if unwind_if_armed(c, SCE_SIF_DMA_STAT) { return; }
            let v = c.bus.read32(CFG_DMA_STAT);
            answer(c, v);
        };
        fake_sync_dcache s15 OVERRIDE_00424698 f_00424698__generated |c| {
            if unwind_if_armed(c, SYNC_DCACHE) { return; }
            answer(c, 0);
        };
        fake_set_dma s15 OVERRIDE_00424160 f_00424160__generated |c| {
            if unwind_if_armed(c, SCE_SIF_SET_DMA) { return; }
            let src = c.g[A0][0] as u32;
            for i in 0..4u32 {
                let w = c.bus.read32(src.wrapping_add(4 * i));
                c.bus.write32(CFG_JOURNAL + 4 * i, w);
            }
            let v = c.bus.read32(CFG_SET_DMA);
            answer(c, v);
        };
        fake_printf s15 OVERRIDE_00425C60 f_00425c60__generated |c| {
            if unwind_if_armed(c, SCE_PRINTF) { return; }
            answer(c, 0);
        };
        fake_get_dma_buffer s15 OVERRIDE_003FF9A8 f_003ff9a8__generated |c| {
            if unwind_if_armed(c, LIBPAD_GET_DMA_BUFFER) { return; }
            answer(c, FIX + 0x4000);
        };
        fake_send_act_dma s15 OVERRIDE_003FF390 f_003ff390__generated |c| {
            if unwind_if_armed(c, LIBPAD_SEND_ACT_DMA) { return; }
            let v = c.bus.read32(CFG_SEND);
            answer(c, v);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..12u32 {
            c.bus.write32(FIX + 0x10 + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- RefPack_Decode. ----------------------------------------------------------------------

    /// A random RefPack stream: header (3- or 4-byte sizes, with or without the packed-size
    /// field), then every command form with random literal counts, lengths and offsets, and an
    /// end code with 0-3 trailing literals.
    fn refpack_stream(r: &mut Rng, seed: u32) -> Vec<u8> {
        let mut s = Vec::new();
        let four = seed % 2 == 1;
        let skip = seed % 4 >= 2;
        let flags: u16 = 0x10fb | (if four { 0x8000 } else { 0 }) | (if skip { 0x100 } else { 0 });
        s.extend_from_slice(&flags.to_be_bytes());
        let width = if four { 4 } else { 3 };
        for _ in 0..if skip { 2 } else { 1 } {
            let v = r.next_u32();
            s.extend_from_slice(&v.to_be_bytes()[4 - width..]);
        }
        let lit = |r: &mut Rng, s: &mut Vec<u8>, n: u32| {
            for _ in 0..n {
                s.push(r.next_u32() as u8);
            }
        };
        let n = r.next_u32() % 9;
        for _ in 0..n {
            let rl = r.next_u32() % 4;
            match r.next_u32() % 4 {
                0 => {
                    let len = 3 + r.next_u32() % 8;
                    let off = r.next_u32() % 1024;
                    s.push((((off >> 8) << 5) | ((len - 3) << 2) | rl) as u8);
                    s.push(off as u8);
                }
                1 => {
                    let len = 4 + r.next_u32() % 64;
                    let off = r.next_u32() % 0x4000;
                    s.push((0x80 | (len - 4)) as u8);
                    s.push(((rl << 6) | (off >> 8)) as u8);
                    s.push(off as u8);
                }
                2 => {
                    let len = 5 + r.next_u32() % 300;
                    let off = r.next_u32() % 0x2_0000;
                    s.push((0xc0 | ((off >> 16) << 4) | (((len - 5) >> 8) << 2) | rl) as u8);
                    s.push((off >> 8) as u8);
                    s.push(off as u8);
                    s.push((len - 5) as u8);
                }
                _ => {
                    let k = r.next_u32() % 28;
                    s.push((0xe0 | k) as u8);
                    lit(r, &mut s, (k + 1) * 4);
                    continue;
                }
            }
            lit(r, &mut s, rl);
        }
        let rl = r.next_u32() % 4;
        s.push((0xfc | rl) as u8);
        lit(r, &mut s, rl);
        s
    }

    fn new_refpack_decode(c: &mut Cpu) {
        a_refpack_decode(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: 3- and 4-byte headers, with and without the 0x100 packed-size field;
    /// null source; null and non-null consumed; all five command forms (2-byte, 3-byte, 4-byte,
    /// long literal and end); zero and nonzero literal runs; overlapping match copies; the
    /// trailing 0-3 literals. Unreachable: the long-literal `v1 == -1` skip arm (its count is
    /// always >= 4), and the event back-edge checks (60 Hz fixtures never make an event due).
    #[test]
    fn refpack_decode_boundary() {
        const SRC: u32 = FIX + 0x10000;
        const DST: u32 = FIX + 0x20000;
        const USED: u32 = FIX + 0x100;
        fakes::boundary_mapped(
            new_refpack_decode,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_REFPAK);
                for (i, b) in refpack_stream(&mut r, seed).into_iter().enumerate() {
                    c.bus.write8(SRC + i as u32, b);
                }
                c.g[A0][0] = sx(DST);
                c.g[A1][0] = if seed % 13 == 0 { 0 } else { sx(SRC) };
                c.g[A2][0] = if seed % 5 == 0 { 0 } else { sx(USED) };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamFile_ParseChunks. --------------------------------------------------------------

    // --- StreamFile_OnRead. -------------------------------------------------------------------

    // --- StreamFile_StartNextRequest. ---------------------------------------------------------

    // --- libpad_SendActDma. -------------------------------------------------------------------

    fn new_send_act_dma(c: &mut Cpu) {
        a_libpad_send_act_dma(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: no previous DMA id and a present one; DMA-stat busy (`>= 0`) with
    /// debug print off/on; DMA-stat idle (including negative/high-bit results); SetDma failure
    /// with debug print off/on; SetDma success (ordinary and high-bit ids); both packet-counter
    /// parities / half-buffer offsets; unwind propagation at DmaStat, SyncDCache, SetDma and
    /// scePrintf. The 16-byte DMA record is journalled by the fake.
    #[test]
    fn libpad_send_act_dma_boundary() {
        fakes::boundary(new_send_act_dma, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SEND_ACT_DMA);
            let case = seed % 10;
            let port = (seed / 2) % 2;
            let slot = (seed / 4) % 4;
            let entry = PAD_SLOTS + port * PAD_PORT_STRIDE + slot * PAD_SLOT_STRIDE;
            let act = FIX + 0x4000;
            let dest_base = FIX + 0x5000 + 0x20 * (r.next_u32() % 4);
            let (has_id, stat, setdma, debug) = match case {
                0 => (false, 0u32, 0u32, 0u32),
                1 => (false, 0, 0, 1),
                2 => (false, 0, 0x77, 0),
                3 => (true, 0, 0, 0),
                4 => (true, 0, 0, 1),
                5 => (true, 0xffff_ffff, 0x1234, 0),
                6 => (true, 0x8000_0000, 0, 0),
                7 => (true, 0xffff_ffff, 0, 1),
                8 => (true, 0xffff_ffff, 0x8000_0000, 0),
                _ => (false, 0, 0xffff_ffff, 0),
            };
            let dma_id = if has_id {
                if seed % 3 == 0 {
                    0x8000_0000 | (r.next_u32() & 0xff)
                } else {
                    1 + (r.next_u32() & 0xff)
                }
            } else {
                0
            };
            c.bus.write32(entry + PAD_ACT_BUF, act);
            c.bus.write32(entry + PAD_IOP_DEST, dest_base);
            c.bus.write32(entry + PAD_DMA_ID, dma_id);
            let counter = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => r.next_u32(),
                _ => 2,
            };
            c.bus.write32(act, counter);
            for i in 1..8 {
                c.bus.write32(act + 4 * i, r.next_u32());
            }
            c.bus.write32(PAD_DEBUG_BASE + PAD_DEBUG_FLAG, debug);
            c.bus.write32(CFG_DMA_STAT, stat);
            c.bus.write32(CFG_SET_DMA, setdma);
            let unwind = match seed {
                0 => SYNC_DCACHE,
                10 => SCE_SIF_SET_DMA,
                1 => SCE_PRINTF,
                3 => SCE_SIF_DMA_STAT,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
            c.g[A0][0] = sx(port);
            c.g[A1][0] = sx(slot);
        });
    }

    // --- scePadSetActDirect. ------------------------------------------------------------------

    fn new_set_act_direct(c: &mut Cpu) {
        a_sce_pad_set_act_direct(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: unstable pad state (early 0), stable pad state with the six-byte copy
    /// and the command/length writes, `libpad_SendActDma` answering 1, 0, 2, -1 and high-bit
    /// values; unwind propagation at `libpad_GetDmaBuffer` and `libpad_SendActDma`. The packet is
    /// pre-filled and compared word for word, so only the six motor bytes and +4/+8 are written.
    /// Not reached: the copy-loop event check (cycles stay below `next_event`).
    #[test]
    fn sce_pad_set_act_direct_boundary() {
        fakes::boundary(new_set_act_direct, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SET_ACT_DIRECT);
            let case = seed % 8;
            let port = seed % 2;
            let slot = (seed / 2) % 4;
            let entry = PAD_SLOTS + port * PAD_PORT_STRIDE + slot * PAD_SLOT_STRIDE;
            let dma = FIX + 0x4000;
            let packet = FIX + 0x5000;
            let data = FIX + 0x6000 + 4 * (r.next_u32() % 4);
            let stable = case != 0;
            let send = match case {
                1 => 1u32,
                2 => 0,
                3 => 2,
                4 => 0xffff_ffff,
                5 => 0x8000_0000,
                6 => 1,
                7 => 0x1234,
                _ => 1,
            };
            c.bus.write32(entry + PAD_ACT_BUF, packet);
            c.bus.write32(entry + PAD_IOP_DEST, FIX + 0x7000);
            c.bus.write32(entry + PAD_DMA_ID, r.next_u32() & 0xff);
            let state = if stable {
                1
            } else if seed % 2 == 0 {
                0
            } else {
                2
            };
            c.bus.write8(dma + PAD_DMA_STATE, state);
            for i in 0..8 {
                c.bus.write32(packet + 4 * i, r.next_u32());
                c.bus.write32(data + 4 * i, r.next_u32());
            }
            c.bus.write32(CFG_SEND, send);
            let unwind = match seed {
                9 => LIBPAD_GET_DMA_BUFFER,
                17 => LIBPAD_SEND_ACT_DMA,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
            c.g[A0][0] = sx(port);
            c.g[A1][0] = sx(slot);
            c.g[A2][0] = sx(data);
        });
    }
}

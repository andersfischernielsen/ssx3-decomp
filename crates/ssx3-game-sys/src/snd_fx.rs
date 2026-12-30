//! The SND library's effects, SPR/SIF DMA helpers, decoder registration and global stop/set
//! (`docs/plans/single-loop.md`, cluster n5, list `list-n5-snd_fx-1`): the effect bus setters
//! (`SND_SetFx`, `SND_SetFxSend`, `SND_SetFxVolume`, `SND_SetFxEnable`), `SND_StopAll`,
//! `SND_SetLowpass`, the IOP defaults and effect request, the three decoder registrations, the
//! scratchpad DMA helpers and the SIF DMA queue.
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. State other sound code still reads stays in guest RAM at its
//! address (the driver state block at `0x50a8e8`, the second block at `0x50ad00`, the mixer
//! block at `0x515b40`), accessed through named offsets.
//!
//! Calls into code that is still register-level (and the functions of this unit that call each
//! other) stay `gcall`s by address, so the call logs match the old bodies'. Buffers a callee
//! fills (the channel cursor, the pan pair) are lent below `sp` (`scratch::lend`) for the call.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage. `SND_StrCat` returns 0 like the old body (it left `v0` at the terminator).
//! The interrupt disable/enable pair of the SIF queue keeps its `di` / `ei`. The SIF queue's
//! wait for room lets the clock run and halts after about a second. The scratchpad transfers
//! are plain copies (#411): no DMA channel register is written or polled.

/// `SND_DmaToSpr`/`FromSpr` flag: wait for the transfer (the save/restore pass it; the copies
/// are complete when they return, so nothing reads it any more).
#[cfg(test)]
const WAIT: u32 = 0x1_0000;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_state::{read_set, route_main_fx_to_iop};
use crate::waits::{At, pass_scanline};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{SifRpc, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::spr::{from_scratchpad, to_scratchpad};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;
const SIF_DMA_QUEUE: u32 = 0x003c_4668;
const SIF_SEND_CMD: u32 = 0x0042_61b0;
const ISIF_SEND_CMD: u32 = 0x0042_61f0;

// --- Guest data. -------------------------------------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`, `0x510000 - 0x5718`).
const STATE: u32 = 0x0050_a8e8;
/// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
const SYNC: u32 = 0x0050_ad00;
/// The mixer block (`0x510000 + 0x5b40`): decoder table, the IOP request word and mode byte.
const MIXER: u32 = 0x0051_5b40;
/// The speaker layout block the IOP defaults fill.
const LAYOUTS: u32 = 0x0050_ab20;
/// The kind-8 effect bus record's pan pair (`0x50ab08 + 0xc`), 0x14 bytes a bus.
const FX_BUS_PAN: u32 = 0x0050_ab14;
#[cfg(test)]
/// The scratchpad address the sound DMA saves to / restores from (the settings' `fastramaddr`).
const SPR_BUF_PTR: u32 = 0x0050_a94c;
/// The IOP command packet `SND_SifDmaStartNext` fills (`0x510000 + 0x5780`).
const SIF_PACKET: u32 = 0x0051_5780;
/// The pointer to the IOP effect parameter block (`0x50aaf4 + 4`).
const IOP_PARAM_PTR: u32 = 0x0050_aaf8;

// State block fields.
#[cfg(test)]
/// `u8`: non-zero when the IOP link is the active renderer (`STATE + 0x42`).
const ST_IOP_MODE: u32 = 0x42;
/// `s16`: the number of channels.
const ST_CHANNEL_COUNT: u32 = 0x17e;
/// `u32`: the audio tick.
const ST_TICKS: u32 = 0x180;
/// `u32`: the channel table (0x8c bytes a channel).
const ST_CHANNELS: u32 = 0x1f0;
/// The per-bus send level bytes: `STATE + 0x14 * bus + off` for the three bus kinds.
const ST_SEND_DRY: u32 = 0x1fa;
const ST_SEND_WET: u32 = 0x20e;
const ST_SEND_FX: u32 = 0x222;
/// Bytes between the records of two buses.
const FX_REC_SIZE: i32 = 0x14;

// Channel fields.
const CH_SIZE: u32 = 0x8c;
/// `s8[]`: per-bus level bytes (`+ bus`).
const CH_SENDS: u32 = 0x61;
/// `s8`: the effect enable.
const CH_FX_ENABLE: u32 = 0x5f;

// Second block fields.
/// `u8` (signed): queued SIF DMA entries.
const SY_QUEUED: u32 = 0xcc0;
/// `u8`: the entry chosen to start.
const SY_CHOSEN: u32 = 0xcc1;
/// `u8`: a transfer is in flight.
const SY_BUSY: u32 = 0xcc2;
/// `u32`: the audio tick the transfer started at.
const SY_STARTED: u32 = 0xcc4;
/// `u32`: the request counter.
const SY_REQUEST: u32 = 0xcbc;
/// 28 entries of 16 bytes: `{ u32 id, u32 src, u32 dst, u16 size, u8 priority }`.
const SY_ENTRIES: u32 = 0xcc8;
const ENTRY_COUNT: i32 = 28;
const ENTRY_SIZE: u32 = 16;
/// `u32`: the IOP destination address of the transfers.
const SY_IOP_DEST: u32 = 0xe8c;
/// `u16`: the scratchpad block size in bytes (the DMA moves `>> 4` quadwords).
const SY_SPR_BYTES: u32 = 0x1aae;
/// `u32`: the scratchpad block's memory copy. (The seven words before it, `+0x1b1c`.., held
/// the DMA channel registers the old save/restore pair kept; nothing else reads them, and the
/// pair no longer touches them.)
const SY_SPR_MEM: u32 = 0x1b38;

/// The bus kind bits of an effect flag word.
const FX_KINDS: u32 = 0x1f8;
/// `1/127`.
const INV_127: FpuF32 = FpuF32(0x3c01_0204);

/// The channel's QWC register is 16 bits wide: a transfer moves `qwc & 0xffff` quadwords.
const QWC_BITS: u32 = 0xffff;
/// How many scanlines a wait lets pass before it halts (about a second).
const WAIT_LINES: u32 = 263 * 60;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

/// A signed byte (`lb`).
fn rds8(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i8 as i32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

/// A signed halfword (`lh`).
fn rds16(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as i16 as i32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Copy `len` (at most 0x18) bytes: read first, then written (the old `ldl`/`ldr` and
/// `sdl`/`sdr` pairs load a doubleword before storing it).
fn copy(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    let mut bytes = [0u8; 0x18];
    for i in 0..len {
        bytes[i as usize] = c.lbu(src.wrapping_add(i)) as u8;
    }
    for i in 0..len {
        c.sb(dst.wrapping_add(i), bytes[i as usize] as u64);
    }
}

/// Nothing can end the wait or the loop: halt with `what`.
fn stuck(c: &mut Cpu, what: &str) -> R<()> {
    let pc = c.pc;
    c.fatal(pc, what);
    Err(Unwound)
}

/// Let one scanline pass (and deliver what is due), for a wait on something the machine
/// finishes over time; halts after about a second of lines.
fn wait_line(c: &mut Cpu, lines: &mut u32, what: &str) -> R<()> {
    if *lines >= WAIT_LINES {
        return stuck(c, what);
    }
    *lines += 1;
    let pc = c.pc;
    pass_scanline(c, At::Head(pc));
    Ok(())
}

/// Whether the SIF queue has at least five of its 28 slots free.
fn queue_has_room(c: &mut Cpu) -> bool {
    ENTRY_COUNT - rds8(c, SYNC + SY_QUEUED) >= 5
}

// --- Defaults and decoder registration. -------------------------------------------------------

/// `void SND_IopInitDefaults()` (0x3c7480): copy the default IOP-side layout records from the
/// game image (`0x44e1c8`.., seven records of 0x18/0x10 bytes) to the speaker layout block at
/// `0x50ab20` (offsets 0, 0x18, 0x30, 0x48, 0x60, 0x78, 0x90).
pub fn iop_init_defaults(c: &mut Cpu) {
    const RECORDS: [(u32, u32, u32); 7] = [
        (0x0044_e1c8, 0x00, 0x18),
        (0x0044_e1e0, 0x18, 0x18),
        (0x0044_e1f8, 0x30, 0x18),
        (0x0044_e210, 0x48, 0x18),
        (0x0044_e228, 0x60, 0x18),
        (0x0044_e240, 0x78, 0x10),
        (0x0044_e250, 0x90, 0x10),
    ];
    for (src, off, len) in RECORDS {
        copy(c, src, LAYOUTS + off, len);
    }
}

/// `void SND_RegisterPcm16Decoders()` (0x3c9268): the PCM16 decoder entry points and object
/// sizes in the mixer's decoder table.
pub fn register_pcm16_decoders(c: &mut Cpu) {
    wr32(c, MIXER + 0x18, 0x003c_9ac8);
    wr32(c, MIXER + 0x68, 0x34);
    wr32(c, MIXER + 0x60, 0x2c);
    wr32(c, MIXER + 0x1c, 0x003c_9bc8);
    wr32(c, MIXER + 0x64, 0x30);
    wr32(c, MIXER + 0x20, 0x003c_9d28);
}

/// `void SND_RegisterEaxaDecoders()` (0x3c92b0): the EA-XA decoder entry points and object
/// sizes.
pub fn register_eaxa_decoders(c: &mut Cpu) {
    wr32(c, MIXER + 0x24, 0x003c_a028);
    wr32(c, MIXER + 0x74, 0x3c);
    wr32(c, MIXER + 0x6c, 0x2c);
    wr32(c, MIXER + 0x70, 0x54);
    wr32(c, MIXER + 0x28, 0x003c_a388);
    wr32(c, MIXER + 0x2c, 0x003c_a610);
}

/// `void SND_RegisterUtkDecoders(void)` (0x3c92f8): the UTK codec's entry points (`0x3c9420`,
/// `0x3c9618`, `0x3c9960`) with the object sizes 0x2c, 0x30 and 0x3c, each stored twice
/// (`+0x30..` and `+0x3c..`; sizes at `+0x78..` and `+0x84..`).
pub fn register_utk_decoders(c: &mut Cpu) {
    const FUNCS: [u32; 3] = [0x003c_9420, 0x003c_9618, 0x003c_9960];
    const SIZES: [u32; 3] = [0x2c, 0x30, 0x3c];
    for i in 0..3usize {
        let at = 4 * i as u32;
        wr32(c, MIXER + 0x30 + at, FUNCS[i]);
        wr32(c, MIXER + 0x3c + at, FUNCS[i]);
        wr32(c, MIXER + 0x78 + at, SIZES[i]);
        wr32(c, MIXER + 0x84 + at, SIZES[i]);
    }
}

// --- Effects. ----------------------------------------------------------------------------------

/// `int SND_SetFx(flags, level, rec_a, rec_b, rec_c)` (0x3b82b8): with no bus kind bit in
/// `flags` all of 0x1f8 is taken. Each kind of the mask `SND_FxFlagsToMask` answers gets its
/// record from `SND_GetFxParams(bus, kind)` (a halfword, and words at `+4` and `+8`) and is
/// applied by `SND_ApplyGroupEffect_Wrapper`; then `SND_SetFxSend` sets the send level (0 when
/// `rec_a` is 0). Returns 0.
pub fn set_fx(c: &mut Cpu, flags: u32, level: u32, rec_a: u32, rec_b: u32, rec_c: u32) -> R<u32> {
    let kinds = if flags & FX_KINDS != 0 {
        flags
    } else {
        flags | FX_KINDS
    };
    let bus = kinds & !FX_KINDS;
    let mut mask = crate::snd_dsp::call_fx_flags_to_mask(c, kinds)?;
    let mut bit = 4u32;
    if mask != 0 {
        loop {
            if bit & mask != 0 {
                let rec = crate::snd::call_get_fx_params(c, bus, bit)?;
                wr32(c, rec.wrapping_add(8), rec_c);
                wr16(c, rec, rec_a);
                wr32(c, rec.wrapping_add(4), rec_b);
                call_apply_group_effect_wrapper(c, bus, bit)?;
                mask &= !bit;
            }
            bit <<= 1;
            if mask == 0 {
                break;
            }
        }
    }
    let send = if rec_a != 0 { level } else { 0 };
    call_set_fx_send(c, kinds, send)?;
    Ok(0)
}

/// `int SND_SetFxSend(flags, level)` (0x3b83a0): the bus kinds named in the mask (0x10, 0x20,
/// 0x40) write the level byte into the bus's record of the driver state (stride 0x14); the 0x40
/// kind also pushes the level through `SND_SetFxVolume` (a pan pair `level * (1/127)`). Under
/// the lock, each channel gets `SND_SetAuxSend(handle, bus, its level byte)`. Returns 0.
pub fn set_fx_send(c: &mut Cpu, flags: u32, level: u32) -> R<u32> {
    let bus = flags & !FX_KINDS;
    let kinds = if flags & FX_KINDS != 0 {
        flags
    } else {
        flags | FX_KINDS
    };
    let rec = STATE.wrapping_add((bus as i32).wrapping_mul(FX_REC_SIZE) as u32);
    if kinds & 0x10 != 0 {
        wr8(c, rec.wrapping_add(ST_SEND_DRY), level);
    }
    if kinds & 0x20 != 0 {
        wr8(c, rec.wrapping_add(ST_SEND_WET), level);
    }
    let volume = kinds & 0x40 != 0;
    if volume {
        wr8(c, rec.wrapping_add(ST_SEND_FX), level);
    }
    gcall(c, LOCK, NO_ARGS)?;
    if volume {
        let gain = FpuF32::from_i32(level as i32) * INV_127;
        lend(c, 0x10, |c, pair| -> R<()> {
            wr32(c, pair, gain.0);
            wr32(c, pair.wrapping_add(4), gain.0);
            call_set_fx_volume(c, bus, 8, 0, pair)?;
            Ok(())
        })?;
    }
    if rds16(c, STATE + ST_CHANNEL_COUNT) > 0 {
        let mut n = 0i32;
        loop {
            let chan = rd32(c, STATE + ST_CHANNELS).wrapping_add((n as u32).wrapping_mul(CH_SIZE));
            n += 1;
            let handle = rd32(c, chan);
            let send = rds8(c, chan.wrapping_add(bus).wrapping_add(CH_SENDS)) as u32;
            crate::snd_util::call_set_aux_send(c, handle, bus, send)?;
            if n >= rds16(c, STATE + ST_CHANNEL_COUNT) {
                break;
            }
        }
    }
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(0)
}

/// `int SND_SetFxVolume(bus, flags, c, panPair*)` (0x3b84e0): with flags bit 0x8 the 8-byte pan
/// pair is copied into the bus record (`0x50ab14`, stride 0x14). Then `SND_SetSpuFxVolume` runs
/// with the same arguments. Returns 0.
pub fn set_fx_volume(c: &mut Cpu, bus: u32, flags: u32, _a2: u32, pair: u32) -> R<u32> {
    if flags & 8 != 0 {
        let dst = FX_BUS_PAN.wrapping_add((bus as i32).wrapping_mul(FX_REC_SIZE) as u32);
        copy(c, pair, dst, 8);
    }
    crate::snd::call_set_spu_fx_volume(c, flags)?;
    Ok(0)
}

/// `int SND_SetFxEnable(handle, enable)` (0x3b8700): every channel of
/// `SND_HandleToChannel(handle)` (walked with `SND_NextHandleChannel`) gets `enable` at its
/// byte `+0x5f` and `SND_ChannelApplyFxEnable`. Returns the handle's channel (negative: none).
pub fn set_fx_enable(c: &mut Cpu, handle: u32, enable: u32) -> R<u32> {
    let ch = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (ch as i32) >= 0 {
        lend(c, 0x10, |c, cursor| -> R<()> {
            wr32(c, cursor, u32::MAX);
            loop {
                let more = crate::snd_handles::call_next_handle_channel(c, ch, cursor)?;
                let cur = rd32(c, cursor);
                if more == 0 {
                    break;
                }
                let chan = rd32(c, STATE + ST_CHANNELS);
                let at = chan
                    .wrapping_add(cur.wrapping_mul(CH_SIZE))
                    .wrapping_add(CH_FX_ENABLE);
                wr8(c, at, enable);
                crate::snd::call_channel_apply_fx_enable(c, cur)?;
            }
            Ok(())
        })?;
    }
    Ok(ch)
}

/// `void SND_StopAll(void)` (0x3b8a38): under the lock, `SND_Stop(handle)` for each channel of
/// the driver state (the count and table are re-read every round).
pub fn stop_all(c: &mut Cpu) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    if rds16(c, STATE + ST_CHANNEL_COUNT) > 0 {
        let mut n = 0i32;
        loop {
            let chan = rd32(c, STATE + ST_CHANNELS).wrapping_add((n as u32).wrapping_mul(CH_SIZE));
            n += 1;
            let handle = rd32(c, chan);
            crate::snd_handles::call_stop(c, handle)?;
            if n >= rds16(c, STATE + ST_CHANNEL_COUNT) {
                break;
            }
        }
    }
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(())
}

/// `int SND_SetLowpass(handle, cutoff)` (0x3b8978): `SND_ChannelApplyLowpass(channel, cutoff)`
/// for every channel of a handle. Returns the handle's first channel (or the negative error of
/// `SND_HandleToChannel`, which skips the loop).
pub fn set_lowpass(c: &mut Cpu, handle: u32, cutoff: u32) -> R<u32> {
    let ch = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (ch as i32) < 0 {
        return Ok(ch);
    }
    lend(c, 0x10, |c, cursor| -> R<()> {
        wr32(c, cursor, u32::MAX);
        loop {
            let more = crate::snd_handles::call_next_handle_channel(c, ch, cursor)?;
            let cur = rd32(c, cursor);
            if more == 0 {
                break;
            }
            crate::snd::call_channel_apply_lowpass(c, cur, cutoff)?;
        }
        Ok(())
    })?;
    Ok(ch)
}

/// `void SND_IopSetEffect(effect)` (0x3c3450): with the IOP mode byte set the mixer's request
/// word gets `0x3cc878` and its mode byte 1; effect 1 sends the parameter (the big-endian word
/// at the pointer in `0x50aaf8`) in a second RPC, any other effect sends the fixed request
/// (`0x44dd70`, 4 bytes) and clears the mode byte again.
pub fn iop_set_effect(c: &mut Cpu, effect: u32) -> R<()> {
    if route_main_fx_to_iop(c) != 0 {
        wr32(c, MIXER + 0x10, 0x003c_c878);
        wr8(c, MIXER + 0xf, 1);
    }
    if effect != 1 {
        crate::snd_util::call_iop_call_rpc(c, 2, 0x0044_dd70, 4)?;
        if route_main_fx_to_iop(c) != 0 {
            wr8(c, MIXER + 0xf, 0);
        }
    } else {
        let iop = route_main_fx_to_iop(c) != 0;
        let param = rd32(c, IOP_PARAM_PTR);
        if iop {
            wr8(c, MIXER + 0xf, 1);
        }
        let v = crate::snd::call_read_big_endian(c, param.wrapping_add(4), 4)?;
        crate::snd_util::call_iop_call_rpc(c, 2, param, v)?;
    }
    Ok(())
}

/// `int SND_ApplyGroupEffect_Wrapper(bus, kind)` (0x3c36a8): forwards `kind` to
/// `SND_ApplyGroupEffect`. Returns 0.
pub fn apply_group_effect_wrapper(c: &mut Cpu, _bus: u32, kind: u32) -> R<u32> {
    crate::snd::call_apply_group_effect(c, kind)?;
    Ok(0)
}

// --- Strings. ----------------------------------------------------------------------------------

/// `char *SND_StrCat(char *dst, const char *src)` (0x3c15d8): append `src` to `dst` (walk to
/// the terminator, copy byte by byte re-reading the source after each store, write the final
/// NUL). Returns 0, which is what the old body left in `v0`.
pub fn str_cat(c: &mut Cpu, dst: u32, src: u32) -> u32 {
    let mut d = dst;
    while rds8(c, d) != 0 {
        d = d.wrapping_add(1);
    }
    let mut s = src;
    let mut more = rds8(c, s) != 0;
    let mut byte = rd8(c, s);
    while more {
        wr8(c, d, byte);
        s = s.wrapping_add(1);
        d = d.wrapping_add(1);
        more = rds8(c, s) != 0;
        byte = rd8(c, s);
    }
    wr8(c, d, 0);
    0
}

// --- Scratchpad DMA. ---------------------------------------------------------------------------

/// `void SND_DmaToSpr(mem, spr, qwc, flags)` (0x3c4978): copy `qwc` quadwords from `mem` into
/// the scratchpad at `spr`, what channel 9's normal-mode transfer did, as a plain copy. The old
/// body waited for the channel to go idle, wrote MADR/SADR/QWC/CHCR and, with `flags &
/// 0x10000`, waited for the end: the copy is complete when this returns, so `flags` has nothing
/// left to select.
pub fn dma_to_spr(c: &mut Cpu, mem: u32, spr: u32, qwc: u32) {
    to_scratchpad(c, mem, spr, qwc & QWC_BITS);
}

/// `void SND_DmaFromSpr(spr, mem, qwc, flags)` (0x3c4a38): the same from the scratchpad at
/// `spr` to `mem` (channel 8).
pub fn dma_from_spr(c: &mut Cpu, spr: u32, mem: u32, qwc: u32) {
    from_scratchpad(c, spr, mem, qwc & QWC_BITS);
}

/// `void SND_SaveSprDma(void)` (0x3c09b8): copy the sound scratchpad block out to memory. The
/// old body first saved seven channel 8/9 registers (MADR/SADR/QWC, ch9 TADR) into the sync
/// block (`+0x1b1c`..) for its restore to put back; every scratchpad transfer is a plain copy
/// now (#411), so there is no channel state to keep, and only the pair read those words.
pub fn save_spr_dma(c: &mut Cpu) -> R<()> {
    let spr = read_set(c, |s| s.fast_ram_addr);
    let mem = rd32(c, SYNC + SY_SPR_MEM);
    let qwc = rd16(c, SYNC + SY_SPR_BYTES) >> 4;
    call_dma_from_spr(c, spr, mem, qwc)?;
    Ok(())
}

/// `void SND_RestoreSprDma(void)` (0x3c0a60): copy the sound scratchpad block back in. The old
/// body then wrote the saved channel registers back; there are none to restore (see
/// [`save_spr_dma`]).
pub fn restore_spr_dma(c: &mut Cpu) -> R<()> {
    let spr = read_set(c, |s| s.fast_ram_addr);
    let qwc = rd16(c, SYNC + SY_SPR_BYTES) >> 4;
    let mem = rd32(c, SYNC + SY_SPR_MEM);
    call_dma_to_spr(c, mem, spr, qwc)?;
    Ok(())
}

// --- SIF DMA queue. ----------------------------------------------------------------------------

/// `void SND_SifDmaStartNext(int nonblocking)` (0x3c4450): start the next queued SIF DMA. Scans
/// the 28 queue entries for the used one (id != 0) with the highest priority byte (`+0xe`; ties
/// go to the smaller id), stopping once the queued count of used entries was seen, records its
/// index (`+0xcc1`) and the audio tick (`+0xcc4`), copies it to the IOP (`SND_SifSetDma(src,
/// dest, size, nonblocking)`), marks the queue busy (`+0xcc2`) and sends the 0x30-byte command
/// packet (`sceSifSendCmd`, or the interrupt-safe `isceSifSendCmd` when `nonblocking != 0`).
pub fn sif_dma_start_next(c: &mut Cpu, nonblocking: u32) -> R<()> {
    let queued = rds8(c, SYNC + SY_QUEUED);
    let mut best_id = u32::MAX;
    let mut best_priority = 0u32;
    let mut seen = 0i32;
    let mut index = 0i32;
    let mut entry = SYNC + SY_ENTRIES;
    loop {
        let id = rd32(c, entry);
        if id == 0 {
            index += 1;
        } else {
            let priority = rd8(c, entry.wrapping_add(0xe));
            seen += 1;
            if best_priority < priority || (priority == best_priority && id < best_id) {
                wr8(c, SYNC + SY_CHOSEN, index as u32);
                best_id = id;
                best_priority = priority;
            }
            index += 1;
            if seen >= queued {
                break;
            }
        }
        entry = entry.wrapping_add(ENTRY_SIZE);
        if index >= ENTRY_COUNT {
            break;
        }
    }
    // The chosen index is a signed byte.
    let chosen = rds8(c, SYNC + SY_CHOSEN);
    let rec = (SYNC + SY_ENTRIES).wrapping_add((chosen << 4) as u32);
    let ticks = rd32(c, STATE + ST_TICKS);
    let dest = rd32(c, SYNC + SY_IOP_DEST);
    wr32(c, SYNC + SY_STARTED, ticks);
    let src = rd32(c, rec.wrapping_add(4));
    let size = rd16(c, rec.wrapping_add(0xc));
    crate::snd::call_sif_set_dma(c, src, dest, size, nonblocking)?;
    wr8(c, SYNC + SY_BUSY, 1);
    let dest = rd32(c, SYNC + SY_IOP_DEST);
    let priority = rd8(c, rec.wrapping_add(0xe));
    let id = rd32(c, rec);
    let third = rd32(c, rec.wrapping_add(8));
    let size = rd16(c, rec.wrapping_add(0xc));
    // The command packet: size byte, then the request words.
    wr8(c, SIF_PACKET, 0x30);
    wr32(c, SIF_PACKET + 0x10, 1);
    wr32(c, SIF_PACKET + 0x14, id);
    wr32(c, SIF_PACKET + 0x18, dest);
    wr32(c, SIF_PACKET + 0x1c, third);
    wr16(c, SIF_PACKET + 0x20, size);
    wr16(c, SIF_PACKET + 0x22, priority);
    // The command's fifth and sixth arguments (`sceSifSendCmd(cmd, packet, size, src, dest,
    // dsize)`) are zero.
    // The native sound driver answers the command directly (no packet over the SIF).
    if (c.hooks.sif_rpc)(c, SifRpc::UserCmd { packet: SIF_PACKET }).is_some() {
        return Ok(());
    }
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    let send = if nonblocking == 0 {
        SIF_SEND_CMD
    } else {
        ISIF_SEND_CMD
    };
    gcall(c, send, [0, SIF_PACKET, 0x30, 0])?;
    Ok(())
}

/// `int SND_SifDmaQueue(key, src, dst, size, priority)` (0x3c4668): queue one SIF DMA transfer.
/// Rounds `size` up to 64 bytes, disables interrupts, bumps the request counter (`+0xcbc`,
/// wrapping to 1). Key 0x100 starts the transfer at once (`SND_SifSetDma`); any other key takes
/// the first free queue entry (`+0xcc8`, 28 of 16 bytes), counts it (`+0xcc0`) and kicks the
/// queue (`SND_SifDmaKick(0)`). Returns the request id (0 when the queue is full).
pub fn sif_dma_queue(
    c: &mut Cpu,
    key: u32,
    src: u32,
    dst: u32,
    size: u32,
    priority: u32,
) -> R<u32> {
    let size = if size & 0x3f != 0 {
        size.wrapping_add(0x40) & 0xffff_ffc0
    } else {
        size
    };
    c.di();
    let id = rd32(c, SYNC + SY_REQUEST).wrapping_add(1);
    wr32(c, SYNC + SY_REQUEST, id);
    if rd32(c, SYNC + SY_REQUEST) == 0 {
        wr32(c, SYNC + SY_REQUEST, 1);
    }
    if key == 0x100 {
        crate::snd::call_sif_set_dma(c, src, dst, size, 0)?;
        c.ei();
        return Ok(rd32(c, SYNC + SY_REQUEST));
    }
    let mut entry = SYNC + SY_ENTRIES;
    let mut n = 0;
    loop {
        let used = rd32(c, entry);
        n += 1;
        if used == 0 {
            let queued = rd8(c, SYNC + SY_QUEUED).wrapping_add(1);
            wr8(c, SYNC + SY_QUEUED, queued);
            let id = rd32(c, SYNC + SY_REQUEST);
            wr8(c, entry.wrapping_add(0xe), priority);
            wr32(c, entry, id);
            wr32(c, entry.wrapping_add(4), src);
            wr32(c, entry.wrapping_add(8), dst);
            wr16(c, entry.wrapping_add(0xc), size);
            c.ei();
            crate::snd::call_sif_dma_kick(c, 0)?;
            return Ok(rd32(c, SYNC + SY_REQUEST));
        }
        entry = entry.wrapping_add(ENTRY_SIZE);
        if n >= ENTRY_COUNT {
            break;
        }
    }
    c.ei();
    Ok(0)
}

/// `int SND_SifDmaUpload(playLoc, src, dst, bytes, priority)` (0x3c4788): upload `bytes` bytes
/// to the sound IOP in chunks of at most 0x1000. Before each chunk, kick the transfer queue
/// until at least 5 of its 28 slots are free (the clock runs between kicks; halts after about a
/// second), then queue the chunk (`SND_SifDmaQueue`). Returns the last transfer id (0 if
/// nothing was sent).
pub fn sif_dma_upload(
    c: &mut Cpu,
    play_loc: u32,
    src: u32,
    dst: u32,
    bytes: u32,
    priority: u32,
) -> R<u32> {
    let mut left = bytes as i32;
    let mut src = src;
    let mut dst = dst;
    if left <= 0 {
        return Ok(0);
    }
    loop {
        let chunk = if left > 0xfff { 0x1000 } else { left };
        if !queue_has_room(c) {
            let mut lines = 0;
            loop {
                crate::snd::call_sif_dma_kick(c, 0)?;
                if queue_has_room(c) {
                    break;
                }
                wait_line(c, &mut lines, "SND SIF DMA queue stays full")?;
            }
        }
        left = left.wrapping_sub(chunk);
        c.g[T0][0] = sx(priority);
        let id = gcall(c, SIF_DMA_QUEUE, [play_loc, src, dst, chunk as u32])?;
        src = src.wrapping_add(chunk as u32);
        dst = dst.wrapping_add(chunk as u32);
        if left <= 0 {
            return Ok(id);
        }
    }
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same for a function without a result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_iop_init_defaults(c: &mut Cpu) {
    adapt(c, e_iop_init_defaults)
}

fn e_iop_init_defaults(c: &mut Cpu, _: &Args) -> Done {
    iop_init_defaults(c);
    Ok(Out::VOID)
}

fn a_register_pcm16_decoders(c: &mut Cpu) {
    adapt(c, e_register_pcm16_decoders)
}

fn e_register_pcm16_decoders(c: &mut Cpu, _: &Args) -> Done {
    register_pcm16_decoders(c);
    Ok(Out::VOID)
}

fn a_register_eaxa_decoders(c: &mut Cpu) {
    adapt(c, e_register_eaxa_decoders)
}

fn e_register_eaxa_decoders(c: &mut Cpu, _: &Args) -> Done {
    register_eaxa_decoders(c);
    Ok(Out::VOID)
}

fn a_register_utk_decoders(c: &mut Cpu) {
    adapt(c, e_register_utk_decoders)
}

fn e_register_utk_decoders(c: &mut Cpu, _: &Args) -> Done {
    register_utk_decoders(c);
    Ok(Out::VOID)
}

fn a_set_fx(c: &mut Cpu) {
    adapt(c, e_set_fx)
}

fn e_set_fx(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_fx(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_set_fx_send(c: &mut Cpu) {
    adapt(c, e_set_fx_send)
}

fn e_set_fx_send(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_fx_send(c, a.w(0), a.w(1))?))
}

fn a_set_fx_volume(c: &mut Cpu) {
    adapt(c, e_set_fx_volume)
}

fn e_set_fx_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_fx_volume(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_set_fx_enable(c: &mut Cpu) {
    adapt(c, e_set_fx_enable)
}

fn e_set_fx_enable(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_fx_enable(c, a.w(0), a.w(1))?))
}

fn a_stop_all(c: &mut Cpu) {
    adapt(c, e_stop_all)
}

fn e_stop_all(c: &mut Cpu, _: &Args) -> Done {
    stop_all(c)?;
    Ok(Out::VOID)
}

fn a_set_lowpass(c: &mut Cpu) {
    adapt(c, e_set_lowpass)
}

fn e_set_lowpass(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_lowpass(c, a.w(0), a.w(1))?))
}

fn a_iop_set_effect(c: &mut Cpu) {
    adapt(c, e_iop_set_effect)
}

fn e_iop_set_effect(c: &mut Cpu, a: &Args) -> Done {
    iop_set_effect(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_apply_group_effect_wrapper(c: &mut Cpu) {
    adapt(c, e_apply_group_effect_wrapper)
}

fn e_apply_group_effect_wrapper(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(apply_group_effect_wrapper(c, a.w(0), a.w(1))?))
}

fn a_str_cat(c: &mut Cpu) {
    adapt(c, e_str_cat)
}

fn e_str_cat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(str_cat(c, a.w(0), a.w(1))))
}

fn a_dma_to_spr(c: &mut Cpu) {
    adapt(c, e_dma_to_spr)
}

fn e_dma_to_spr(c: &mut Cpu, a: &Args) -> Done {
    dma_to_spr(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_dma_from_spr(c: &mut Cpu) {
    adapt(c, e_dma_from_spr)
}

fn e_dma_from_spr(c: &mut Cpu, a: &Args) -> Done {
    dma_from_spr(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_save_spr_dma(c: &mut Cpu) {
    adapt(c, e_save_spr_dma)
}

fn e_save_spr_dma(c: &mut Cpu, _: &Args) -> Done {
    save_spr_dma(c)?;
    Ok(Out::VOID)
}

fn a_restore_spr_dma(c: &mut Cpu) {
    adapt(c, e_restore_spr_dma)
}

fn e_restore_spr_dma(c: &mut Cpu, _: &Args) -> Done {
    restore_spr_dma(c)?;
    Ok(Out::VOID)
}

fn a_sif_dma_start_next(c: &mut Cpu) {
    adapt(c, e_sif_dma_start_next)
}

fn e_sif_dma_start_next(c: &mut Cpu, a: &Args) -> Done {
    sif_dma_start_next(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sif_dma_queue(c: &mut Cpu) {
    adapt(c, e_sif_dma_queue)
}

fn e_sif_dma_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sif_dma_queue(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_sif_dma_upload(c: &mut Cpu) {
    adapt(c, e_sif_dma_upload)
}

fn e_sif_dma_upload(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sif_dma_upload(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// SND_StrCat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_str_cat(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c15d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_str_cat)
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
        let v = str_cat(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetFxSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_fx_send(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b83a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_fx_send)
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
        let r = set_fx_send(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetFxVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_fx_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b84e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_fx_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = set_fx_volume(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetFxEnable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_fx_enable(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8700;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_fx_enable)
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
        let r = set_fx_enable(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetLowpass called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_lowpass(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8978;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_lowpass)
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
        let r = set_lowpass(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IopSetEffect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_iop_set_effect(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_iop_set_effect)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = iop_set_effect(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ApplyGroupEffect_Wrapper called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_group_effect_wrapper(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c36a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_group_effect_wrapper)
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
        let r = apply_group_effect_wrapper(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifDmaStartNext called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_start_next(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_start_next)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sif_dma_start_next(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetFx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_fx(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b82b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_fx)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = set_fx(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifDmaQueue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_queue(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4668;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_queue)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sif_dma_queue(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifDmaUpload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_upload(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_upload)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sif_dma_upload(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DmaToSpr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dma_to_spr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4978;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dma_to_spr)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        dma_to_spr(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DmaFromSpr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dma_from_spr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4a38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dma_from_spr)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        dma_from_spr(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_7480, a_iop_init_defaults, "SND_IopInitDefaults"),
    (
        0x003c_9268,
        a_register_pcm16_decoders,
        "SND_RegisterPcm16Decoders",
    ),
    (
        0x003c_92b0,
        a_register_eaxa_decoders,
        "SND_RegisterEaxaDecoders",
    ),
    (
        0x003c_92f8,
        a_register_utk_decoders,
        "SND_RegisterUtkDecoders",
    ),
    (0x003b_82b8, a_set_fx, "SND_SetFx"),
    (0x003b_83a0, a_set_fx_send, "SND_SetFxSend"),
    (0x003b_84e0, a_set_fx_volume, "SND_SetFxVolume"),
    (0x003b_8700, a_set_fx_enable, "SND_SetFxEnable"),
    (0x003b_8a38, a_stop_all, "SND_StopAll"),
    (0x003c_09b8, a_save_spr_dma, "SND_SaveSprDma"),
    (0x003c_0a60, a_restore_spr_dma, "SND_RestoreSprDma"),
    (0x003c_15d8, a_str_cat, "SND_StrCat"),
    (0x003c_3450, a_iop_set_effect, "SND_IopSetEffect"),
    (
        0x003c_36a8,
        a_apply_group_effect_wrapper,
        "SND_ApplyGroupEffect_Wrapper",
    ),
    (0x003c_4978, a_dma_to_spr, "SND_DmaToSpr"),
    (0x003c_4a38, a_dma_from_spr, "SND_DmaFromSpr"),
    (0x003b_8978, a_set_lowpass, "SND_SetLowpass"),
    (0x003c_4450, a_sif_dma_start_next, "SND_SifDmaStartNext"),
    (0x003c_4668, a_sif_dma_queue, "SND_SifDmaQueue"),
    (0x003c_4788, a_sif_dma_upload, "SND_SifDmaUpload"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill};

    const SEEDS: u32 = 300;
    const DMA_SEEDS: u32 = 40;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x9100;
    const SPR_COPY: u32 = DATA + 0x80000;
    const SPR: u32 = 0x7000_0000;
    /// Gate and answers of the fake callees (this file's own gate word).
    const GATE: u32 = DATA + 0x9000;
    const MAGIC: u32 = 0x5d00_0f01;
    const ANSWER: u32 = GATE + 4;
    const ANS_MASK: u32 = GATE + 8;
    const ANS_HANDLE: u32 = GATE + 0xc;
    const ANS_RBE: u32 = GATE + 0x10;
    const ANS_QUEUE: u32 = GATE + 0x14;
    const NEXT_N: u32 = GATE + 0x18;
    const NEXT_K: u32 = GATE + 0x1c;
    const NEXT_IDX: u32 = GATE + 0x20;
    /// The pan pair `SND_SetFxVolume`'s fake saw.
    const PAIR: u32 = GATE + 0x40;
    /// Fixture areas.
    const CHANS: u32 = DATA + 0xa000;
    const RECS: u32 = DATA + 0xb000;
    const PAIR_SRC: u32 = DATA + 0xd000;
    const STRS: u32 = DATA + 0xe000;

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_skipping(typed, entry, seeds, &[], fix);
    }

    /// [`run`] with RAM ranges left out of the comparison.
    fn run_skipping(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        skip: &[std::ops::Range<u32>],
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0f00 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            skip,
        );
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    macro_rules! fake_word {
        ($name:ident, $gen:path, $word:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32($word));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_word!(
        fake_mask,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANS_MASK
    );
    fake_word!(
        fake_wrapper,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_send,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_lock,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_unlock,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_spu_volume,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_aux,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_handle,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANS_HANDLE
    );
    fake_word!(
        fake_fx_enable,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_stop,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_lowpass,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_group,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_set_dma,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_from_spr,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_to_spr,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_rpc,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_big_endian,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANS_RBE
    );
    fake_word!(
        fake_send_cmd,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );
    fake_word!(
        fake_isend_cmd,
        ssx3_game_base::difftest::fakes::deleted_body,
        ANSWER
    );

    /// `SND_GetFxParams(bus, kind)`: a record of its own per kind (`RECS + (kind << 4)`).
    fn fake_get_fx(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let kind = c.g[A1][0] as u32;
        c.g[V0][0] = sx(RECS.wrapping_add(kind << 4));
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SetFxVolume(bus, flags, c, pair)`: records the pair it was given.
    fn fake_fx_volume(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let p = c.g[A3][0] as u32;
        let (x, y) = (c.bus.read32(p), c.bus.read32(p.wrapping_add(4)));
        c.bus.write32(PAIR, x);
        c.bus.write32(PAIR + 4, y);
        c.g[V0][0] = sx(c.bus.read32(ANSWER));
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_NextHandleChannel(first, cursor)`: the first `NEXT_K` calls store the next index of
    /// the script at `NEXT_IDX` into `*cursor` and answer 1, then 0.
    fn fake_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(NEXT_N);
        c.bus.write32(NEXT_N, n + 1);
        if n < c.bus.read32(NEXT_K) {
            let cursor = c.g[A1][0] as u32;
            let idx = c.bus.read32(NEXT_IDX + 4 * (n % 8));
            c.bus.write32(cursor, idx);
            c.g[V0][0] = 1;
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SifDmaKick(0)`: frees eight queue slots (the signed byte at `+0xcc0` drops by 8).
    fn fake_kick(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let q = c.bus.read8(SYNC + SY_QUEUED);
        c.bus.write8(SYNC + SY_QUEUED, q.wrapping_sub(8));
        c.g[V0][0] = sx(c.bus.read32(ANSWER));
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SifDmaQueue(...)`: queues three more slots, answers a counter that starts at the
    /// script word.
    fn fake_queue(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let q = c.bus.read8(SYNC + SY_QUEUED);
        c.bus.write8(SYNC + SY_QUEUED, q.wrapping_add(3));
        let n = c.bus.read32(ANS_QUEUE);
        c.bus.write32(ANS_QUEUE, n.wrapping_add(1));
        c.g[V0][0] = sx(n);
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine, answering 0.
    fn arm(c: &mut Cpu) {
        macro_rules! slot {
            ($shard:ident, $name:ident, $fake:expr) => {
                (
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$name)),
                    $fake as fn(&mut Cpu),
                )
            };
        }
        let slots: [(u32, fn(&mut Cpu)); 24] = [
            slot!(s13, OVERRIDE_003B8290, fake_mask),
            slot!(s13, OVERRIDE_003B8218, fake_get_fx),
            slot!(s13, OVERRIDE_003C36A8, fake_wrapper),
            slot!(s13, OVERRIDE_003B83A0, fake_send),
            slot!(s13, OVERRIDE_003B58A0, fake_lock),
            slot!(s13, OVERRIDE_003B58D8, fake_unlock),
            slot!(s13, OVERRIDE_003B84E0, fake_fx_volume),
            slot!(s13, OVERRIDE_003C36C8, fake_spu_volume),
            slot!(s13, OVERRIDE_003B88C8, fake_aux),
            slot!(s13, OVERRIDE_003BA6E8, fake_handle),
            slot!(s13, OVERRIDE_003BAA00, fake_next),
            slot!(s13, OVERRIDE_003C2EC8, fake_fx_enable),
            slot!(s13, OVERRIDE_003B89E0, fake_stop),
            slot!(s13, OVERRIDE_003C3178, fake_lowpass),
            slot!(s13, OVERRIDE_003C35F8, fake_group),
            slot!(s13, OVERRIDE_003C43C0, fake_set_dma),
            slot!(s13, OVERRIDE_003C45E8, fake_kick),
            slot!(s13, OVERRIDE_003C4668, fake_queue),
            slot!(s13, OVERRIDE_003C4A38, fake_from_spr),
            slot!(s13, OVERRIDE_003C4978, fake_to_spr),
            slot!(s13, OVERRIDE_003C0B10, fake_rpc),
            slot!(s13, OVERRIDE_003C72F8, fake_big_endian),
            slot!(s15, OVERRIDE_004261B0, fake_send_cmd),
            slot!(s15, OVERRIDE_004261F0, fake_isend_cmd),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        put32(c, GATE, MAGIC);
        put32(c, ANSWER, 0);
        put32(c, ANS_QUEUE, 0x40);
    }

    /// The channel table (eight channels and the bytes behind them the bus indexes reach) and
    /// the driver state's channel count and table pointer.
    fn channels(c: &mut Cpu, r: &mut Rng, count: u32) {
        fill(c, r, CHANS, (0x8c * 8 + 0x300) / 4);
        put32(c, STATE + ST_CHANNELS, CHANS);
        put16(c, STATE + ST_CHANNEL_COUNT, count);
    }

    /// The scripted answers of `SND_NextHandleChannel` and the handle's channel.
    fn cursor_script(c: &mut Cpu, r: &mut Rng) {
        put32(
            c,
            ANS_HANDLE,
            pick(r, &[0xffff_ffff, 0x8000_0000, 0, 3, 100]),
        );
        put32(c, NEXT_N, 0);
        put32(c, NEXT_K, r.next_u32() % 5);
        for i in 0..8 {
            put32(c, NEXT_IDX + 4 * i, r.next_u32() % 8);
        }
    }

    // --- Defaults and decoders. --------------------------------------------------------------

    /// The image's defaults are overwritten by random bytes, so every byte copied is checked.
    #[test]
    fn iop_init_defaults_boundary() {
        run(a_iop_init_defaults, 0x003c_7480, 8, &|c, r, _| {
            elf_image(c);
            fill(c, r, 0x0044_e1c8, 0x98 / 4);
            fill(c, r, LAYOUTS, 0xa8 / 4);
        });
    }

    fn decoder_fixture(c: &mut Cpu, r: &mut Rng) {
        elf_image(c);
        fill(c, r, MIXER, 0x98 / 4);
    }

    #[test]
    fn register_pcm16_decoders_boundary() {
        run(a_register_pcm16_decoders, 0x003c_9268, 4, &|c, r, _| {
            decoder_fixture(c, r)
        });
    }

    #[test]
    fn register_eaxa_decoders_boundary() {
        run(a_register_eaxa_decoders, 0x003c_92b0, 4, &|c, r, _| {
            decoder_fixture(c, r)
        });
    }

    #[test]
    fn register_utk_decoders_boundary() {
        run(a_register_utk_decoders, 0x003c_92f8, 4, &|c, r, _| {
            decoder_fixture(c, r)
        });
    }

    // --- Effects. ------------------------------------------------------------------------------

    store_v0!(set_fx_new, a_set_fx);

    /// With and without kind bits (all of 0x1f8 taken), bus indexes with bit 9 and low bits,
    /// every mask of the kinds 4, 8 and 0x100 and none, a zero and non-zero `rec_a` (the send
    /// level is passed or zeroed), a halfword with its high bits set.
    #[test]
    fn set_fx_boundary() {
        run(set_fx_new, 0x003b_82b8, SEEDS, &|c, r, _| {
            arm(c);
            put32(
                c,
                ANS_MASK,
                pick(r, &[0, 4, 8, 0xc, 0x100, 0x104, 0x108, 0x10c]),
            );
            fill(c, r, RECS, 0x1100 / 4);
            let kinds = pick(r, &[0, 0x10, 0x20, 0x40, 0x30, 0x70, 0x1f8, 0x8, 0x100]);
            let bus = pick(r, &[0, 1, 2, 5, 0x200]);
            let rnd = r.next_u32();
            let rec_a = pick(r, &[0, 1, 0x1_0007, rnd]);
            let rest = [r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &[kinds | bus, rest[0], rec_a, rest[1], rest[2]]);
        });
    }

    store_v0!(set_fx_send_new, a_set_fx_send);

    /// Each kind and combination (none takes all), bus indexes 0..7 and 0x200, levels that
    /// round differently as floats, channel counts 0, 1, 3, 8 and negative; the pan pair the
    /// volume call got is compared through `PAIR`.
    #[test]
    fn set_fx_send_boundary() {
        run(set_fx_send_new, 0x003b_83a0, SEEDS, &|c, r, _| {
            fill(c, r, STATE, 0x300 / 4);
            arm(c);
            let count = pick(r, &[0, 1, 3, 8, 0xffff, 0x8000]);
            channels(c, r, count);
            let kinds = pick(
                r,
                &[0, 0x10, 0x20, 0x40, 0x30, 0x70, 0x60, 0x50, 0x1f8, 0x100],
            );
            let bus = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 0x200]);
            let rnd = r.next_u32();
            let level = pick(r, &[0, 1, 127, 100, 0xff, 0x80, 0xffff_ffff, rnd]);
            args(c, &[kinds | bus, level]);
        });
    }

    store_v0!(set_fx_volume_new, a_set_fx_volume);

    /// Flag bit 8 set and clear, buses 0..7, a pair at an odd address (the unaligned copy).
    #[test]
    fn set_fx_volume_boundary() {
        run(set_fx_volume_new, 0x003b_84e0, SEEDS, &|c, r, seed| {
            fill(c, r, FX_BUS_PAN - 0x10, 0x100 / 4);
            fill(c, r, PAIR_SRC, 8);
            arm(c);
            let pair = PAIR_SRC + seed % 7;
            let rnd = r.next_u32();
            let flags = pick(r, &[0, 8, 0x18, 1, rnd]);
            let (bus, a2) = (r.next_u32() % 8, r.next_u32());
            args(c, &[bus, flags, a2, pair]);
        });
    }

    store_v0!(set_fx_enable_new, a_set_fx_enable);

    /// No channel (negative answer), a handle with zero to four channels walked, indexes 0..7.
    #[test]
    fn set_fx_enable_boundary() {
        run(set_fx_enable_new, 0x003b_8700, SEEDS, &|c, r, _| {
            arm(c);
            channels(c, r, 8);
            cursor_script(c, r);
            let (handle, enable) = (r.next_u32(), r.next_u32());
            args(c, &[handle, enable]);
        });
    }

    /// Counts 0, 1, 3, 8 and negative.
    #[test]
    fn stop_all_boundary() {
        run(a_stop_all, 0x003b_8a38, SEEDS, &|c, r, _| {
            arm(c);
            let count = pick(r, &[0, 1, 3, 8, 0xfffe, 0x8000]);
            channels(c, r, count);
        });
    }

    store_v0!(set_lowpass_new, a_set_lowpass);

    /// No channel (negative answer: the loop is skipped), zero to four channels walked.
    #[test]
    fn set_lowpass_boundary() {
        run(set_lowpass_new, 0x003b_8978, SEEDS, &|c, r, _| {
            arm(c);
            cursor_script(c, r);
            let (handle, cutoff) = (r.next_u32(), r.next_u32());
            args(c, &[handle, cutoff]);
        });
    }

    /// The IOP mode byte clear, set and 0xff; effect 1 (the second RPC with the parameter word)
    /// and others (the fixed request).
    #[test]
    fn iop_set_effect_boundary() {
        run(a_iop_set_effect, 0x003c_3450, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, MIXER, 0x20 / 4);
            put8(c, STATE + ST_IOP_MODE, pick(r, &[0, 1, 0xff]));
            put32(c, IOP_PARAM_PTR, DATA + 0xf000);
            let rbe = r.next_u32();
            put32(c, ANS_RBE, rbe);
            args(c, &[pick(r, &[1, 1, 0, 2, 5, 0xffff_ffff])]);
        });
    }

    store_v0!(wrapper_new, a_apply_group_effect_wrapper);

    #[test]
    fn apply_group_effect_wrapper_boundary() {
        run(wrapper_new, 0x003c_36a8, 8, &|c, r, _| {
            arm(c);
            let (bus, kind) = (r.next_u32(), r.next_u32());
            args(c, &[bus, kind]);
        });
    }

    // --- Strings. ------------------------------------------------------------------------------

    store_v0!(str_cat_new, a_str_cat);

    /// Empty and non-empty destination and source (lengths 0..9, bytes with the high bit set).
    #[test]
    fn str_cat_boundary() {
        run(str_cat_new, 0x003c_15d8, SEEDS, &|c, r, _| {
            fill(c, r, STRS, 0x100 / 4);
            let dst = STRS + 0x10 * (r.next_u32() % 4);
            let src = STRS + 0x80 + 0x10 * (r.next_u32() % 4);
            for at in [dst, src] {
                let len = r.next_u32() % 10;
                for i in 0..len {
                    let b = (r.next_u32() % 255) + 1;
                    put8(c, at + i, b);
                }
                put8(c, at + len, 0);
            }
            args(c, &[dst, src]);
        });
    }

    // --- Scratchpad DMA. -----------------------------------------------------------------------

    /// The CHCR registers of channel 9 (to the scratchpad) and 8 (from it): the fixture leaves
    /// them idle so the old body's waits end.
    const CH9_CHCR: u32 = 0x1000_d400;
    const CH8_CHCR: u32 = 0x1000_d000;

    /// What the transfer left in the scratchpad, copied into RAM (the channel registers are not
    /// outputs any more: the typed copy writes none).
    fn snapshot(c: &mut Cpu) {
        for k in 0..0x1000u32 {
            let v = c.bus.read32(SPR + 4 * k);
            c.bus.write32(SPR_COPY + 4 * k, v);
        }
    }

    fn dma_to_new(c: &mut Cpu) {
        a_dma_to_spr(c);
        snapshot(c);
    }

    fn dma_from_new(c: &mut Cpu) {
        a_dma_from_spr(c);
        snapshot(c);
    }

    fn dma_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, mem_first: bool) {
        c.bus.write32(CH9_CHCR, 0);
        c.bus.write32(CH8_CHCR, 0);
        fill(c, r, DATA + 0x4000, 0x400);
        for k in 0..0x1000u32 {
            let v = r.next_u32();
            c.bus.write32(SPR + 4 * k, v);
        }
        let mem = DATA + 0x4000 + 0x100 * (seed % 8) + 4 * (seed % 4);
        let base = if seed % 7 == 6 {
            0x3fe0
        } else {
            (seed * 16) % 0x3000
        };
        let spr = base | (seed % 3) * 4 | if seed % 3 == 0 { SPR } else { 0 };
        let flags = (r.next_u32() & !WAIT) | if seed % 2 == 0 { WAIT } else { 0 };
        let qwc = [0, 1, 2, 3, 4, 0x1_0003][seed as usize % 6];
        if mem_first {
            args(c, &[mem, spr, qwc, flags]);
        } else {
            args(c, &[spr, mem, qwc, flags]);
        }
    }

    /// The test machine runs the real DMA model, so the old body's register writes do the copy.
    /// Both flag settings (wait or not), the SPR address with and without the 0x70000000 bit,
    /// with low bits set, and at 0x3fe0 (the copy wraps at 16 KiB); memory addresses not
    /// quadword aligned; zero to four quadwords and 0x10003 (QWC keeps 16 bits); the channel
    /// idle (the model finishes at once, so the "channel busy at entry" wait does not loop).
    /// RAM and the scratchpad (copied into RAM) are compared.
    #[test]
    fn dma_to_spr_boundary() {
        run(dma_to_new, 0x003c_4978, DMA_SEEDS, &|c, r, seed| {
            dma_fixture(c, r, seed, true)
        });
    }

    #[test]
    fn dma_from_spr_boundary() {
        run(dma_from_new, 0x003c_4a38, DMA_SEEDS, &|c, r, seed| {
            dma_fixture(c, r, seed, false)
        });
    }

    /// The channel 8/9 registers the old save/restore pair kept, in the order of the saved
    /// words at `SYNC + SY_SAVED_REGS`.
    const SAVED_DMA_REGS: [u32; 7] = [
        0x1000_d010,
        0x1000_d080,
        0x1000_d020,
        0x1000_d410,
        0x1000_d430,
        0x1000_d480,
        0x1000_d420,
    ];
    const SY_SAVED_REGS: u32 = 0x1b1c;

    /// Random channel registers (the old body copies them; they are hardware state, not an
    /// output), the block size and pointers in the state, the DMA call itself faked (its
    /// arguments are compared). RAM is compared except the seven saved-register words
    /// (`SYNC + 0x1b1c..0x1b38`): the old body copies the channel registers there, the typed
    /// one keeps no channel state, and only `SND_RestoreSprDma` read those words.
    #[test]
    fn save_spr_dma_boundary() {
        let saved = SYNC + SY_SAVED_REGS..SYNC + SY_SPR_MEM;
        run_skipping(a_save_spr_dma, 0x003c_09b8, SEEDS, &[saved], &|c, r, _| {
            arm(c);
            fill(c, r, SYNC + 0x1a00, 0x200 / 4);
            let ptr = r.next_u32();
            put32(c, SPR_BUF_PTR, ptr);
            for reg in SAVED_DMA_REGS {
                let v = r.next_u32();
                c.bus.write32(reg, v);
            }
        });
    }

    /// The faked DMA call's arguments and all of RAM are compared. No longer compared: the
    /// seven channel 8/9 registers the old body writes back from the sync block after the call
    /// (they were read back through RAM before). They are hardware state no transfer uses any
    /// more, and none of them is a CHCR, so the old writes start no DMA and leave RAM alone.
    #[test]
    fn restore_spr_dma_boundary() {
        run(a_restore_spr_dma, 0x003c_0a60, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, SYNC + 0x1a00, 0x200 / 4);
            let ptr = r.next_u32();
            put32(c, SPR_BUF_PTR, ptr);
        });
    }

    // --- SIF DMA queue. ------------------------------------------------------------------------

    /// Queue entries: ids 0 (free) and small ids, priorities 0..3 (ties), random sources. With
    /// `free_at < 28` only that entry is free. Returns the number of used entries.
    fn queue_entries(c: &mut Cpu, r: &mut Rng, free_at: u32) -> u32 {
        let mut used = 0;
        for i in 0..28u32 {
            let e = SYNC + SY_ENTRIES + 16 * i;
            let free = if free_at < 28 {
                i == free_at
            } else {
                r.next_u32() % 2 == 0
            };
            let id = if free { 0 } else { 1 + r.next_u32() % 6 };
            used += (id != 0) as u32;
            put32(c, e, id);
            let (src, dst, size, prio) = (r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32());
            put32(c, e + 4, src);
            put32(c, e + 8, dst);
            put16(c, e + 0xc, size);
            put8(c, e + 0xe, prio % 4);
        }
        used
    }

    /// Mixed free and used entries, priorities 0..3 with ties (smaller id wins), the queued
    /// count equal to, below, above the used count, zero, and negative; blocking and
    /// non-blocking sends; a chosen byte left over from before (no entry picked).
    #[test]
    fn sif_dma_start_next_boundary() {
        run(a_sif_dma_start_next, 0x003c_4450, SEEDS, &|c, r, _| {
            fill(c, r, SYNC + 0xc00, 0x300 / 4);
            fill(c, r, SIF_PACKET - 0x10, 0x60 / 4);
            fill(c, r, STATE + 0x170, 0x20 / 4);
            arm(c);
            let used = queue_entries(c, r, 99);
            let queued = pick(
                r,
                &[used, used.wrapping_sub(1), used + 1, 0, 28, 0x80, 0xff, 3],
            );
            put8(c, SYNC + SY_QUEUED, queued);
            args(c, &[pick(r, &[0, 1, 5])]);
        });
    }

    store_v0!(sif_queue_new, a_sif_dma_queue);

    /// Key 0x100 (direct) and others, sizes aligned and not, the request counter wrapping to
    /// zero, a free entry at any index or none (the full queue answers 0).
    #[test]
    fn sif_dma_queue_boundary() {
        run(sif_queue_new, 0x003c_4668, SEEDS, &|c, r, _| {
            fill(c, r, SYNC + 0xc00, 0x300 / 4);
            arm(c);
            let free_at = r.next_u32() % 32;
            queue_entries(c, r, free_at);
            let counter = pick(r, &[0, 0xffff_ffff, 7, 0x7fff_ffff]);
            put32(c, SYNC + SY_REQUEST, counter);
            let key = pick(r, &[0x100, 0x100, 1, 7, 0]);
            let rnd = r.next_u32();
            let size = pick(r, &[0, 0x40, 0x41, 0x7f, 0x1000, 0xfff, rnd]);
            let rest = [r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &[key, rest[0], rest[1], size, rest[2]]);
        });
    }

    store_v0!(sif_upload_new, a_sif_dma_upload);

    /// Nothing to send (zero and negative sizes), one chunk, exact and larger multiples of
    /// 0x1000 with a short last chunk; queue counts with room (the fake queue fills three more
    /// slots a chunk, so later chunks wait for the kick to free them) and without.
    #[test]
    fn sif_dma_upload_boundary() {
        run(sif_upload_new, 0x003c_4788, SEEDS, &|c, r, _| {
            fill(c, r, SYNC + 0xc00, 0x100 / 4);
            arm(c);
            let queued = pick(r, &[0, 5, 20, 23, 24, 30, 40, 0xf0]);
            put8(c, SYNC + SY_QUEUED, queued);
            let bytes = pick(
                r,
                &[
                    0,
                    0xffff_ffff,
                    5,
                    0xfff,
                    0x1000,
                    0x1001,
                    0x2500,
                    0x3000,
                    0x7000,
                ],
            );
            let rest = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &[rest[0], rest[1], rest[2], bytes, rest[3]]);
        });
    }

    /// A scanline a round, `pc` left where an event leaves it, the halt after sixty frames.
    #[test]
    fn wait_line_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, MOVED, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_line(c, &mut rounds, "stuck").is_ok());
                }
            },
        );
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, MOVED)]);
        assert_eq!((w.halts.len(), w.end.1), (0, MOVED));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_line(c, &mut rounds, "stuck").is_ok() {}
            },
        );
        assert_eq!(w.halts, [(263 * 60 * LINE, 0x1234, "stuck".into())]);
        assert_eq!(w.end, (263 * 60 * LINE, 0x1234));
    }
}

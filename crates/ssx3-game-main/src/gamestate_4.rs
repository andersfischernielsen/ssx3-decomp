//! `gamestate_4` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamestate-4`): the input-sync updater, its empty hook, the local-pad
//! creator, and the reset/restart-race state entries.
//!
//! The `InputSync`, its synced pads and rings, the game-comm, the world/game/mode-manager chain,
//! the race settings table and the BE interfaces stay in guest RAM at their original layouts,
//! reached through the named offsets below. Calls into code that is still register-level go
//! through `call_full` by address with whole 64-bit argument lanes (same-unit calls included, so
//! the call logs match the generated bodies'). `InputSync_Update`'s buffers are lent guest memory
//! (`scratch::lend`): for a remote pad the sample and packed-sample buffers (`+0`, `+0x70`), which
//! `cGameComm_PopPacket` and `InputSync_UnpackSample` (installed native owners
//! `gamecomm_2::c_game_comm_pop_packet` and `gamestate_2::input_sync_unpack_sample`) fill and
//! consume and the body then copies into the ring; for a local pad the sample lent to
//! `InputSync_SendSample` and copied into the ring.
//!
//! Floats: `InputSync_Update`'s send-limit computation reads the float the delay callee returns
//! in `f0`, divides by the app timer period and truncates with the PS2 float helpers
//! ([`FpuF32`]), matching `div.s`/`cvt.w.s`/`mfc1` bit for bit; the local sample's button words
//! are copied as raw 32-bit values (the old body loaded/stored them through `lwc1`/`swc1`). The
//! other four functions do no float arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU and
//! VU0 scratch register leftovers (including the `f0`/`f1` of the send-limit calculation), the
//! `LO`/`HI` leftovers of multiply, stale argument registers for callees that ignore them, the
//! dispatcher's mid-loop resume after an event unwind (the event checks stay at the old loop
//! heads as structured-loop `deliver_event_here` checks), and the incidental `v0` of void paths
//! (the adapters leave the last callee result untouched). Kernel services: none. No function is
//! held out of `TYPED`.

use crate::abi::{div, ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::gamemode::man_word;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::input::{Input, read_input};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::read_script_engine;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UNPACK_SAMPLE: u32 = 0x0023_7be8;
const SEND_SAMPLE: u32 = 0x0023_7a98;
const POP_PACKET: u32 = 0x0025_7bd8;
const GET_INPUT_DELAY: u32 = 0x0025_8360;
const MEM_FILL: u32 = 0x003e_6448;

const OPERATOR_NEW_SAMPLES: u32 = 0x0031_7e30;
const OPERATOR_NEW: u32 = 0x0031_7d70;
const VALUE_PAIR_SET_FIRST: u32 = 0x0024_4400;
const VALUE_PAIR_SET_SECOND: u32 = 0x0024_4408;

const BE_GET: u32 = 0x0014_dc80;
const BE_IFACE: u32 = 0x0014_dd58;
const FUNC_158E30: u32 = 0x0015_8e30;
const AI_SET_AI_STATE: u32 = 0x0011_3b10;
const BE_SET_STATE: u32 = 0x0014_de68;
const SCRIPT_MAN_LOAD: u32 = 0x0030_9030;
const SCRIPT_MAN_UNLOAD: u32 = 0x0030_9f18;
const RACE_STATE: u32 = 0x0014_4be0;
const RACE_CHECK: u32 = 0x0014_4cc0;
const PLAYER_SETUP: u32 = 0x0014_6e10;
const WORLD_VIEW: u32 = 0x001f_36d8;
const RESET_FLAG_QUERY: u32 = 0x0027_aa80;
const SCRIPT_FLAG: u32 = 0x0027_8f68;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const FUNC_2B3A98: u32 = 0x002b_3a98;
const FUNC_2A4B68: u32 = 0x002a_4b68;

const WSCRIPT_RESET: u32 = 0x0030_b7f8;
const MODE_MAN_RESET: u32 = 0x0023_82d8;
const GAME_MODULE_RESET_RACE: u32 = 0x0023_0180;
const RACE_SET_NUM_AI: u32 = 0x0014_4d98;
const PLAYER_SET_CHAR: u32 = 0x0014_7338;
const PLAYER_SET_ALT: u32 = 0x0014_73d0;
const RACE_PLAYER_A: u32 = 0x0012_ab20;
const RACE_PLAYER_B: u32 = 0x0012_ac48;
const SCRIPT_RESTART_A: u32 = 0x0027_a860;
const SCRIPT_RESTART_B: u32 = 0x0027_90a0;
const SCRIPT_RESTART_C: u32 = 0x0027_aaf8;
const SCRIPT_RESTART_D: u32 = 0x0027_8f38;
const WORLD_VIEW_3: u32 = 0x001f_36c0;

// --- Guest data, GP globals and object layouts. -----------------------------------------------

/// GP-relative globals (offsets subtracted from `gp`).
const GP_GAME_COMM: u32 = 0x204;
const GP_SSXAPP: u32 = 0x848;
const GP_STATE_MANAGER: u32 = 0x488;
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_WSCRIPT: u32 = 0xce8;

/// `cGameComm` fields.
const GC_STATE: u32 = 0x70;
const GC_SYNC_INPUT: u32 = 0x40;
const GC_ERROR: u32 = 0x04;
const GC_CONNECTED: u32 = 0x00;

/// `InputSync` fields and synced-pad stride.
const IS_SENDLIMIT: u32 = 0x00;
const IS_LATENCY: u32 = 0x04;
const IS_NUMSAMPLES: u32 = 0x08;
const IS_TICK: u32 = 0x0c;
const IS_NUMPADS: u32 = 0x10;
const IS_PADS: u32 = 0x14;
const PAD_STRIDE: u32 = 0x18;
const PAD_SAMPLES: u32 = 0x00;
const PAD_READPOS: u32 = 0x04;
const PAD_WRITEPOS: u32 = 0x08;
const PAD_SOURCEPAD: u32 = 0x0c;
const PAD_TARGET: u32 = 0x10;
const PAD_OBJECT: u32 = 0x14;

/// `InputSync_Update` sample shapes and the remote pads' lent buffers (the sample, then the
/// packed sample).
const SAMPLE_SIZE: u32 = 0x64;
const COMPRESSED_SIZE: u32 = 0x1c;
#[cfg(test)]
const BUTTON_STRIDE: u32 = 0x1c;
const NORMAL_BUTTONS: u32 = 0x18;
const SAMPLE_BUFFER: u32 = 0x00;
const PACKED_BUFFER: u32 = 0x70;
const REMOTE_BUFFERS: u32 = PACKED_BUFFER + COMPRESSED_SIZE;

/// `InputSync` allocation names/tags and frame record shapes.
const TAG_SAMPLES: u64 = 0x0047_c078;
const TAG_PAD: u64 = 0x0047_c088;
const TAG_OBJECT: u64 = 0x0047_c098;
const PAD_TARGET_SIZE: u64 = 0x2a4;
const OBJECT_SIZE: u64 = 0x8;

/// `SSXApp`/`Game`/state-manager/race-settings chain.
const APP_TIMER_PERIOD: u32 = 0x14;
const APP_GAME: u32 = 0x84;
const APP_MODE_MAN: u32 = 0xc0;
const SECTION_FIELD: u32 = 0x1bc;
const RACE_SETTINGS: u32 = 0x0053_5bc8;
const RACE_SETTINGS_MODE: u32 = 0x48;
const RACE_SETTINGS_FLAG: u32 = 0x49;
#[cfg(test)]
const MODE_MAN_COUNT: u32 = 0x10;
#[cfg(test)]
const MODE_MAN_F14: u32 = 0x14;
const MODE_MAN_CHARS: u32 = 0x18;
const MODE_MAN_ALT_CHARS: u32 = 0x40;
#[cfg(test)]
const MODE_MAN_F98: u32 = 0x98;
const VTABLE_FIELD: u32 = 0x0c;
const VSLOT_DELTA: u32 = 0x08;
const VSLOT_FN: u32 = 0x0c;

/// State entry/layout fields.
const GS_WORD_0: u32 = 0x00;
const GS_WORD_4: u32 = 0x04;
const GS_RESET_STATE: u32 = 0x10;
const GS_RESET_F14: u32 = 0x14;
const GS_RESET_FLAG: u32 = 0x18;
const GS_TRANSPORT: u32 = 0x1c;

/// Input-sync loop heads (event checks stay at the generated bodies' back edges).
const UPD_HEAD_PAD: u32 = 0x0023_7400;
const UPD_HEAD_POP: u32 = 0x0023_7450;
const UPD_HEAD_NET_COPY: u32 = 0x0023_7478;
const UPD_HEAD_NET_COPY_UA: u32 = 0x0023_74ac;
const UPD_HEAD_NET_COPY_AL: u32 = 0x0023_7504;
const UPD_HEAD_FILL: u32 = 0x0023_75f8;
const UPD_HEAD_FILL_COPY: u32 = 0x0023_7610;
const UPD_HEAD_FILL_COPY_UA: u32 = 0x0023_7644;
const UPD_HEAD_FILL_COPY_AL: u32 = 0x0023_769c;
const UPD_HEAD_LOCAL_COPY: u32 = 0x0023_77e8;
const UPD_HEAD_LOCAL_COPY_UA: u32 = 0x0023_781c;
const UPD_HEAD_LOCAL_COPY_AL: u32 = 0x0023_7874;
const LOCAL_PAD_LOOP_HEAD: u32 = 0x0023_71d0;
const RESTART_LOOP_HEAD: u32 = 0x0023_5bb0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call a register-level `cAI` function: it reads and writes the AI block itself, so the typed
/// view is written back and dropped first (`regs[0]` is the AI).
fn call_ai(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    c.release_object(regs[0] as u32);
    call_full(c, target, regs)
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Event check at a structured loop back edge (the result is ignored, as in the old structured
/// loops: a requested thread switch is kept by the machine for the next check).
#[inline]
fn back_edge(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `writepos - readpos < latency + 1 - numsamples` (signed 32-bit differences compared as
/// signed 64-bit), reading latency, writepos, readpos and numsamples in the old order.
fn network_condition(c: &mut Cpu, this: u32, pad: u32) -> (bool, u64) {
    let latency = c.lw(this.wrapping_add(IS_LATENCY));
    let writepos = c.lw(pad.wrapping_add(PAD_WRITEPOS));
    let readpos = c.lw(pad.wrapping_add(PAD_READPOS));
    let v0 = sx((latency as u32).wrapping_add(1));
    let numsamples = c.lw(this.wrapping_add(IS_NUMSAMPLES));
    let v1 = sx((writepos as u32).wrapping_sub(readpos as u32));
    let rhs = sx((v0 as u32).wrapping_sub(numsamples as u32));
    (((v1 as i64) < (rhs as i64)), numsamples)
}

/// One sample copy into `pad`'s ring: destination `samples + (writepos % latency) * 0x64`;
/// `0x20`-byte chunks (aligned `ld`/`sd` when the destination is 8-byte aligned, `ldl`/`ldr` and
/// `sdl`/`sdr` otherwise, all loads before stores within a chunk), then the final word and
/// `writepos++`. Event checks sit at the chunk loop's `aligned_head`/`unaligned_head`.
fn ring_copy_iteration(
    c: &mut Cpu,
    pad: u32,
    sample: u32,
    latency: u32,
    aligned_head: u32,
    unaligned_head: u32,
) {
    let writepos = c.lw(pad.wrapping_add(PAD_WRITEPOS)) as u32;
    let (_, rem) = div(c, writepos, latency);
    let samples = c.lw(pad.wrapping_add(PAD_SAMPLES)) as u32;
    let dest_sum = sx(samples.wrapping_add(rem.wrapping_mul(SAMPLE_SIZE))) as u32;
    let aligned = dest_sum & 7 == 0;
    let head = if aligned {
        aligned_head
    } else {
        unaligned_head
    };
    let end = sample.wrapping_add(0x60);
    let mut src = sample;
    let mut dst = dest_sum;
    loop {
        if aligned {
            let a1 = c.ld(src);
            let a3 = c.ld(src.wrapping_add(0x8));
            let t2 = c.ld(src.wrapping_add(0x10));
            let t3 = c.ld(src.wrapping_add(0x18));
            c.sd(dst, a1);
            c.sd(dst.wrapping_add(0x8), a3);
            c.sd(dst.wrapping_add(0x10), t2);
            c.sd(dst.wrapping_add(0x18), t3);
        } else {
            c.ldl(A1, src.wrapping_add(0x7));
            c.ldr(A1, src);
            c.ldl(A3, src.wrapping_add(0xf));
            c.ldr(A3, src.wrapping_add(0x8));
            c.ldl(T2, src.wrapping_add(0x17));
            c.ldr(T2, src.wrapping_add(0x10));
            c.ldl(T3, src.wrapping_add(0x1f));
            c.ldr(T3, src.wrapping_add(0x18));
            c.sdl(A1, dst.wrapping_add(0x7));
            c.sdr(A1, dst);
            c.sdl(A3, dst.wrapping_add(0xf));
            c.sdr(A3, dst.wrapping_add(0x8));
            c.sdl(T2, dst.wrapping_add(0x17));
            c.sdr(T2, dst.wrapping_add(0x10));
            c.sdl(T3, dst.wrapping_add(0x1f));
            c.sdr(T3, dst.wrapping_add(0x18));
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src != end {
            back_edge(c, head);
            continue;
        }
        break;
    }
    let word = c.lw(src);
    c.sw(dst, word);
    let wp = c.lw(pad.wrapping_add(PAD_WRITEPOS));
    let wp_next = sx((wp as u32).wrapping_add(1));
    c.sw(pad.wrapping_add(PAD_WRITEPOS), wp_next);
}

/// Copy `numsamples` copies of one sample into `pad`'s ring. The j loop reloads the latency
/// before the event back edge and the sample count after the writepos store, as the old body.
fn ring_copy_loop(
    c: &mut Cpu,
    this: u32,
    pad: u32,
    sample: u32,
    outer_head: u32,
    aligned_head: u32,
    unaligned_head: u32,
) {
    let mut latency = c.lw(this.wrapping_add(IS_LATENCY)) as u32;
    let mut j: u32 = 0;
    loop {
        ring_copy_iteration(c, pad, sample, latency, aligned_head, unaligned_head);
        let next_j = sx(j.wrapping_add(1));
        let limit = c.lw(this.wrapping_add(IS_NUMSAMPLES));
        let more = (next_j as i64) < (limit as i64);
        j = next_j as u32;
        if !more {
            break;
        }
        latency = c.lw(this.wrapping_add(IS_LATENCY)) as u32;
        back_edge(c, outer_head);
    }
}

// --- InputSync_Update (0x2373b8). --------------------------------------------------------------

/// `void InputSync_Update(InputSync* self)` (0x2373b8): if `GameComm()->mState >= 14`, for each
/// synced pad fill its sample ring. A remote pad (source pad 0) takes network packets while the
/// ring is short (or a neutral sample, unpacked and repeated, when the comms are idle); a local
/// pad samples its buttons every `numsamples` ticks, sends the sample and refreshes the send
/// limit from the comm delay and the app timer period.
pub fn input_sync_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let gc = rd32(c, gp.wrapping_sub(GP_GAME_COMM));
    let state = c.lw(gc.wrapping_add(GC_STATE));
    if (state as i64) < 14 {
        return Ok(());
    }
    let initial_count = c.lw(this.wrapping_add(IS_NUMPADS));
    if (initial_count as i64) > 0 {
        let mut i: u32 = 0;
        loop {
            let pad = this
                .wrapping_add(IS_PADS)
                .wrapping_add(i.wrapping_mul(PAD_STRIDE));
            let sourcepad = c.lw(pad.wrapping_add(PAD_SOURCEPAD));
            if sourcepad != 0 {
                // Local pad: ring is short while writepos - readpos < sendlimit + 1 -
                // numsamples.
                let sendlimit_word = c.lw(this.wrapping_add(IS_SENDLIMIT));
                let writepos = c.lw(pad.wrapping_add(PAD_WRITEPOS));
                let readpos = c.lw(pad.wrapping_add(PAD_READPOS));
                let sendlimit1 = sx((sendlimit_word as u32).wrapping_add(1));
                let numsamples = c.lw(this.wrapping_add(IS_NUMSAMPLES));
                let v1 = sx((writepos as u32).wrapping_sub(readpos as u32));
                let v0 = sx((sendlimit1 as u32).wrapping_sub(numsamples as u32));
                if (v1 as i64) < (v0 as i64) {
                    let tick = c.lw(this.wrapping_add(IS_TICK));
                    let tick_next = sx((tick as u32).wrapping_add(1));
                    let (_, rem) = div(c, tick_next as u32, numsamples as u32);
                    wr32(c, this.wrapping_add(IS_TICK), tick_next as u32);
                    if rem == 0 {
                        // The local sample: the source pad's count and button values
                        // (`cInputPad::getNumButtons` / `getButtonValue`).
                        let source = rd32(c, pad.wrapping_add(PAD_SOURCEPAD));
                        let (count, values) = ssx3_game_input::pad::read(c, source, |p| {
                            let values: Vec<u32> = (0..p.count.max(0))
                                .map(|i| p.button(i).map_or(0, |b| b.value.0))
                                .collect();
                            (p.count, values)
                        });
                        // Lent to `InputSync_SendSample` and copied into the ring from
                        // there.
                        let bytes = (4 + 4 * values.len() as u32).max(SAMPLE_SIZE);
                        lend(c, bytes, |c, local| -> R<()> {
                            wr32(c, local, count as u32);
                            for (k, &v) in values.iter().enumerate() {
                                c.bus.write32(local.wrapping_add(4 + 4 * k as u32), v);
                            }
                            // The words past the buttons, which the ring copy takes too: the
                            // old frame's stale stack words, zero here.
                            let end = 4 + 4 * values.len() as u32;
                            for at in (end..SAMPLE_SIZE).step_by(4) {
                                c.bus.write32(local.wrapping_add(at), 0);
                            }
                            call_full(c, SEND_SAMPLE, [this_full, sx(local), 0, 0, 0, 0, 0, 0])?;
                            let ns = c.lw(this.wrapping_add(IS_NUMSAMPLES));
                            if (ns as i64) > 0 {
                                ring_copy_loop(
                                    c,
                                    this,
                                    pad,
                                    local,
                                    UPD_HEAD_LOCAL_COPY,
                                    UPD_HEAD_LOCAL_COPY_AL,
                                    UPD_HEAD_LOCAL_COPY_UA,
                                );
                            }
                            Ok(())
                        })?;
                        let gc_now = c.lw(gp.wrapping_sub(GP_GAME_COMM));
                        call_full(c, GET_INPUT_DELAY, [gc_now, 0, 0, 0, 0, 0, 0, 0])?;
                        let app = c.lw(gp.wrapping_sub(GP_SSXAPP));
                        let period =
                            FpuF32(c.bus.read32((app as u32).wrapping_add(APP_TIMER_PERIOD)));
                        let delay = FpuF32(c.f[0]);
                        let n = delay.div(period).to_i32();
                        let n64 = sx(n as u32) as i64;
                        let n_eff = if 1 < n64 { n64 } else { 2 };
                        let numsamples_now = c.lw(this.wrapping_add(IS_NUMSAMPLES));
                        let sendlimit =
                            sx((n_eff as u32).wrapping_mul(numsamples_now as u32)) as i64;
                        let latency_word = c.lw(this.wrapping_add(IS_LATENCY));
                        wr32(c, this.wrapping_add(IS_SENDLIMIT), sendlimit as u32);
                        if (latency_word as i64) < sendlimit {
                            wr32(c, this.wrapping_add(IS_SENDLIMIT), latency_word as u32);
                        }
                    }
                }
            } else {
                // Remote pad: network while ring is short, or neutral sample otherwise.
                let gc_now = c.lw(gp.wrapping_sub(GP_GAME_COMM));
                let mut net = false;
                if c.lw((gc_now as u32).wrapping_add(GC_SYNC_INPUT)) != 0
                    && c.lw((gc_now as u32).wrapping_add(GC_ERROR)) == 0
                {
                    net = c.lw((gc_now as u32).wrapping_add(GC_CONNECTED)) != 0;
                }
                // `cGameComm_PopPacket` fills the packed buffer, `InputSync_UnpackSample`
                // unpacks it into the sample buffer, which is copied into the ring from
                // there: both lent as guest memory.
                lend(c, REMOTE_BUFFERS, |c, buf| -> R<()> {
                    let sample = buf.wrapping_add(SAMPLE_BUFFER);
                    let packed = sx(buf.wrapping_add(PACKED_BUFFER));
                    if net {
                        loop {
                            let (cond, _ns) = network_condition(c, this, pad);
                            if !cond {
                                break;
                            }
                            let gc_call = c.lw(gp.wrapping_sub(GP_GAME_COMM));
                            let got = call_full(
                                c,
                                POP_PACKET,
                                [gc_call, 0, packed, COMPRESSED_SIZE as u64, 0, 0, 0, 0],
                            )?;
                            if got == 0 {
                                break;
                            }
                            back_edge(c, UPD_HEAD_POP);
                            call_full(
                                c,
                                UNPACK_SAMPLE,
                                [this_full, sx(sample), packed, 0, 0, 0, 0, 0],
                            )?;
                            let ns = c.lw(this.wrapping_add(IS_NUMSAMPLES));
                            if (ns as i64) > 0 {
                                ring_copy_loop(
                                    c,
                                    this,
                                    pad,
                                    sample,
                                    UPD_HEAD_NET_COPY,
                                    UPD_HEAD_NET_COPY_AL,
                                    UPD_HEAD_NET_COPY_UA,
                                );
                            }
                        }
                    } else {
                        call_full(
                            c,
                            MEM_FILL,
                            [packed, 0, COMPRESSED_SIZE as u64, 0, 0, 0, 0, 0],
                        )?;
                        c.sb(packed as u32, NORMAL_BUTTONS as u64);
                        call_full(
                            c,
                            UNPACK_SAMPLE,
                            [this_full, sx(sample), packed, 0, 0, 0, 0, 0],
                        )?;
                        let (cond, numsamples) = network_condition(c, this, pad);
                        if cond {
                            let mut ns_val = numsamples;
                            loop {
                                if (ns_val as i64) > 0 {
                                    ring_copy_loop(
                                        c,
                                        this,
                                        pad,
                                        sample,
                                        UPD_HEAD_FILL_COPY,
                                        UPD_HEAD_FILL_COPY_AL,
                                        UPD_HEAD_FILL_COPY_UA,
                                    );
                                }
                                let (cond2, ns2) = network_condition(c, this, pad);
                                if !cond2 {
                                    break;
                                }
                                back_edge(c, UPD_HEAD_FILL);
                                ns_val = ns2;
                            }
                        }
                    }
                    Ok(())
                })?;
            }
            let next_i = sx(i.wrapping_add(1));
            let limit = c.lw(this.wrapping_add(IS_NUMPADS));
            i = next_i as u32;
            if (next_i as i64) < (limit as i64) {
                back_edge(c, UPD_HEAD_PAD);
            } else {
                break;
            }
        }
    }
    Ok(())
}

// --- InputSync_EmptyHook (0x237948). -----------------------------------------------------------

/// `void InputSync_EmptyHook(void)` (0x237948): does nothing.
pub fn input_sync_empty_hook() {}

// --- InputSync_AddLocalPad (0x237140). ---------------------------------------------------------

/// `void* InputSync_AddLocalPad(InputSync* self, const void* src)` (0x237140): append a local
/// pad record (`0x18` bytes at `self + 0x14`, count at `+0x10`): a zeroed `latency * 0x64` sample
/// buffer (every sample's button count set to `0x18`), `readpos = 0`, `writepos = sendlimit`,
/// `sourcepad = *src`, a `0x2a4`-byte target block (first word zeroed) and a `8`-byte object
/// linked by `ValuePair_SetFirst/Second` to the target and `src[1]`; returns the object.
pub fn input_sync_add_local_pad(c: &mut Cpu, this: u32, src: u32) -> R<u64> {
    let count_word = c.lw(this.wrapping_add(IS_NUMPADS));
    let latency = c.lw(this.wrapping_add(IS_LATENCY));
    let record_index = sx((count_word as u32).wrapping_mul(PAD_STRIDE)) as u32;
    let sample_bytes = sx((latency as u32).wrapping_mul(SAMPLE_SIZE));
    let count_now = c.lw(this.wrapping_add(IS_NUMPADS));
    wr32(
        c,
        this.wrapping_add(IS_NUMPADS),
        sx((count_now as u32).wrapping_add(1)) as u32,
    );
    let record = this.wrapping_add(IS_PADS).wrapping_add(record_index);
    let buffer_word = call_full(
        c,
        OPERATOR_NEW_SAMPLES,
        [sample_bytes, TAG_SAMPLES, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, record.wrapping_add(PAD_SAMPLES), buffer_word as u32);
    let latency_now = c.lw(this.wrapping_add(IS_LATENCY));
    let alloc_bytes = sx((latency_now as u32).wrapping_mul(SAMPLE_SIZE));
    call_full(c, MEM_FILL, [buffer_word, 0, alloc_bytes, 0, 0, 0, 0, 0])?;
    let frames = c.lw(this.wrapping_add(IS_LATENCY));
    if (frames as i64) > 0 {
        let mut i: u32 = 0;
        loop {
            let samples = c.lw(record.wrapping_add(PAD_SAMPLES));
            let offset = sx(i.wrapping_mul(SAMPLE_SIZE));
            let at = sx((samples as u32).wrapping_add(offset as u32)) as u32;
            wr32(c, at, NORMAL_BUTTONS);
            let total = c.lw(this.wrapping_add(IS_LATENCY));
            let next_i = sx(i.wrapping_add(1));
            let more = (next_i as i64) < (total as i64);
            i = next_i as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, LOCAL_PAD_LOOP_HEAD);
            }
        }
    }
    wr32(c, record.wrapping_add(PAD_READPOS), 0);
    let sendlimit = c.lw(this.wrapping_add(IS_SENDLIMIT));
    wr32(c, record.wrapping_add(PAD_WRITEPOS), sendlimit as u32);
    let source_word = read_input(c, src, |i| i.pad);
    wr32(c, record.wrapping_add(PAD_SOURCEPAD), source_word);
    let target = call_full(
        c,
        OPERATOR_NEW,
        [PAD_TARGET_SIZE, TAG_PAD, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, record.wrapping_add(PAD_TARGET), target as u32);
    ssx3_game_input::pad::pad(c, target as u32).count = 0;
    let object = call_full(c, OPERATOR_NEW, [OBJECT_SIZE, TAG_OBJECT, 0, 0, 0, 0, 0, 0])?;
    if object as u32 != 0 {
        c.object::<Input>(object as u32);
    }
    let first = c.lw(record.wrapping_add(PAD_TARGET));
    let second = sx(read_input(c, src, |i| i.map));
    call_full(c, VALUE_PAIR_SET_FIRST, [object, first, 0, 0, 0, 0, 0, 0])?;
    call_full(c, VALUE_PAIR_SET_SECOND, [object, second, 0, 0, 0, 0, 0, 0])?;
    wr32(c, record.wrapping_add(PAD_OBJECT), object as u32);
    Ok(object)
}

// --- GameStateReset_Enter (0x2355c0). ---------------------------------------------------------

/// `void GameStateReset_Enter(GameStateReset* self)` (0x2355c0): record whether the script
/// engine is in a transport sequence, clear the user awards, read the race setup, pick the next
/// state from the course flag/mode/section, switch the AI state in mode 4, reset the BE state,
/// restart the missions/scripts, enter the hub when the location type is 1, start the NIS or idle
/// list and re-enable the audio engine.
pub fn game_state_reset_enter(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    wr32(c, this.wrapping_add(GS_TRANSPORT), 0);
    let script = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let flag_result = call_full(c, RESET_FLAG_QUERY, [script, 0, 0, 0, 0, 0, 0, 0])?;
    if flag_result != 0 {
        wr32(c, this.wrapping_add(GS_TRANSPORT), 1);
    }
    let be0 = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be0, 0, 0, 0, 0, 0, 0, 0])?;
    let be1 = call_full(c, BE_GET, [0; 8])?;
    let iface_d = call_full(c, BE_IFACE, [be1, 0xd, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FUNC_158E30, [iface_d, 0, 0, 0, 0, 0, 0, 0])?;
    let flag = c.lb(RACE_SETTINGS.wrapping_add(RACE_SETTINGS_FLAG));
    let mode = c.lb(RACE_SETTINGS.wrapping_add(RACE_SETTINGS_MODE));
    if flag != 0 {
        wr32(c, this.wrapping_add(GS_WORD_0), 1);
        wr32(c, this.wrapping_add(GS_WORD_4), 0);
    } else {
        let world = c.lw(gp.wrapping_sub(GP_SSXAPP));
        let game = c.lw((world as u32).wrapping_add(APP_GAME));
        let section_ptr = sx(c.read_object::<GameModule, _>(game as u32, |g| g.section_man));
        let section = c.lw((section_ptr as u32).wrapping_add(SECTION_FIELD));
        let delta = sx((section as u32).wrapping_sub(0xe));
        let in_range = (delta as u64) < 3;
        if !in_range {
            wr32(c, this.wrapping_add(GS_WORD_4), 0);
            wr32(c, this.wrapping_add(GS_WORD_0), 4);
        } else {
            wr32(c, this.wrapping_add(GS_WORD_0), 1);
            wr32(c, this.wrapping_add(GS_WORD_4), 1);
        }
    }
    if mode == 4 {
        let state_man = c.lw(gp.wrapping_sub(GP_STATE_MANAGER));
        let race_ptr = sx(c.read_object::<GameModule, _>(state_man as u32, |g| g.ai));
        call_ai(c, AI_SET_AI_STATE, [race_ptr, 3, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, BE_SET_STATE, [0; 8])?;
    let wscript1 = c.lw(gp.wrapping_add(GP_WSCRIPT));
    call_full(c, SCRIPT_MAN_LOAD, [wscript1, 0, 0, 0, 0, 0, 0, 0])?;
    let wscript2 = c.lw(gp.wrapping_add(GP_WSCRIPT));
    call_full(c, SCRIPT_MAN_UNLOAD, [wscript2, 0, 0, 0, 0, 0, 0, 0])?;
    let state1 = call_full(c, RACE_STATE, [race, 0, 0, 0, 0, 0, 0, 0])?;
    let check = call_full(c, RACE_CHECK, [race, state1, 0, 0, 0, 0, 0, 0])?;
    let mut state_man = c.lw(gp.wrapping_sub(GP_STATE_MANAGER));
    if check == 1 {
        let be2 = call_full(c, BE_GET, [0; 8])?;
        let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;
        let state2 = call_full(c, RACE_STATE, [race, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, PLAYER_SETUP, [player, 0, state2, 0, 0, 0, 0, 0])?;
        let vt = c.lw((player as u32).wrapping_add(VTABLE_FIELD));
        let delta = c.lh((vt as u32).wrapping_add(VSLOT_DELTA));
        let method = c.lw((vt as u32).wrapping_add(VSLOT_FN)) as u32;
        let this_adj = sx((player as u32).wrapping_add(delta as u32));
        call_full(c, method, [this_adj, 0, 0, 0, 0, 0, 0, 0])?;
        state_man = c.lw(gp.wrapping_sub(GP_STATE_MANAGER));
    }
    let race_not4 = (mode ^ 4) != 0;
    let world = c.lw(gp.wrapping_sub(GP_SSXAPP));
    let race_ptr = sx(c.read_object::<GameModule, _>(state_man as u32, |g| g.ai));
    c.object::<Ai>(race_ptr as u32).computers_active = race_not4 as i32;
    let game = c.lw((world as u32).wrapping_add(APP_GAME));
    let f94 = sx(c.read_object::<GameModule, _>(game as u32, |g| g.load_indicator));
    call_full(c, WORLD_VIEW, [f94, 0, 0, 0, 0, 0, 0, 0])?;
    if flag == 0 {
        let v0 = c.lw(this.wrapping_add(GS_RESET_F14));
        let script_now = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        if v0 != 0 {
            call_full(c, SCRIPT_FLAG, [script_now, 1, 1, 0, 0, 0, 0, 0])?;
        }
    } else {
        wr32(c, this.wrapping_add(GS_WORD_0), 1);
        wr32(c, this.wrapping_add(GS_WORD_4), 0);
        // `mPlayingNISList == 2`: no NIS list is playing.
        let script_now = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let playing = read_script_engine(c, script_now as u32, |e| e.playing_nis_list);
        if playing == 2 {
            call_full(c, SCRIPT_FLAG, [script_now, 1, 0, 1, 0, 0, 0, 0])?;
            let script_again = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
            let playing_again = read_script_engine(c, script_again as u32, |e| e.playing_nis_list);
            if playing_again == 2 {
                call_full(c, SCRIPT_FLAG, [script_again, 0, 0, 1, 0, 0, 0, 0])?;
            }
        }
    }
    let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
    let audio_field = sx((audio as u32).wrapping_add(0x118));
    call_full(c, FUNC_2B3A98, [audio_field, 0, 0, 0, 0, 0, 0, 0])?;
    let audio2 = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(c, FUNC_2A4B68, [audio2, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameStateRestartRace_Enter (0x235aa0). ---------------------------------------------------

/// `void GameStateRestartRace_Enter(GameState* self)` (0x235aa0): reset the game mode and the
/// race; bail to state 3 when the race mode is 5 or 6 or the course flag is set; otherwise
/// re-add the AI riders (`n = iNumberAI - iSimAI` of the game-mode manager, base
/// `state_man->race->numPlayers`),
/// restart the replay/camera/scripts/audio and set the state words to 0.
pub fn game_state_restart_race_enter(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    call_full(c, BE_SET_STATE, [0; 8])?;
    let wscript = c.lw(gp.wrapping_add(GP_WSCRIPT));
    call_full(c, WSCRIPT_RESET, [wscript, 0, 0, 0, 0, 0, 0, 0])?;
    let be0 = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be0, 0, 0, 0, 0, 0, 0, 0])?;
    let be1 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be1, 1, 0, 0, 0, 0, 0, 0])?;
    let world = c.lw(gp.wrapping_sub(GP_SSXAPP));
    let gm = c.lw((world as u32).wrapping_add(APP_MODE_MAN));
    call_full(c, MODE_MAN_RESET, [gm, 0, 0, 0, 0, 0, 0, 0])?;
    let world2 = c.lw(gp.wrapping_sub(GP_SSXAPP));
    let game = c.lw((world2 as u32).wrapping_add(APP_GAME));
    c.release_object(game as u32);
    call_full(c, GAME_MODULE_RESET_RACE, [game, 0, 0, 0, 0, 0, 0, 0])?;
    let mode = c.lb(RACE_SETTINGS.wrapping_add(RACE_SETTINGS_MODE));
    if mode == 5 {
        wr32(c, this.wrapping_add(GS_RESET_STATE), 3);
        return Ok(());
    }
    if mode == 6 {
        wr32(c, this.wrapping_add(GS_RESET_STATE), 3);
        return Ok(());
    }
    let flag = c.lb(RACE_SETTINGS.wrapping_add(RACE_SETTINGS_FLAG));
    let state_man = c.lw(gp.wrapping_sub(GP_STATE_MANAGER));
    if flag != 0 {
        wr32(c, this.wrapping_add(GS_RESET_STATE), 3);
        return Ok(());
    }
    let (ai_count, sim_ai) = read_game_mode_man(c, gm as u32, |m| (m.number_ai, m.sim_ai));
    let state_race = sx(c.read_object::<GameModule, _>(state_man as u32, |g| g.ai));
    let n_full = sx(ai_count.wrapping_sub(sim_ai) as u32);
    let base = c.read_object::<Ai, _>(state_race as u32, |a| a.players_allocated as u32);
    call_full(c, RACE_SET_NUM_AI, [race, n_full, 0, 0, 0, 0, 0, 0])?;
    let vt = c.lw((race as u32).wrapping_add(VTABLE_FIELD));
    let delta = c.lh((vt as u32).wrapping_add(VSLOT_DELTA));
    let method = c.lw((vt as u32).wrapping_add(VSLOT_FN)) as u32;
    let this_adj = sx((race as u32).wrapping_add(delta as u32));
    call_full(c, method, [this_adj, 0, 0, 0, 0, 0, 0, 0])?;
    if (n_full as i64) > 0 {
        let mut player_index = base;
        let mut i: u32 = 0;
        loop {
            let word = player_index.wrapping_mul(4);
            let char_id = sx(man_word(c, gm as u32, MODE_MAN_CHARS.wrapping_add(word)));
            call_full(
                c,
                PLAYER_SET_CHAR,
                [player, sx(player_index), char_id, 0, 0, 0, 0, 0],
            )?;
            let next_i = sx(i.wrapping_add(1));
            i = next_i as u32;
            let alt_id = sx(man_word(
                c,
                gm as u32,
                MODE_MAN_ALT_CHARS.wrapping_add(word),
            ));
            call_full(
                c,
                PLAYER_SET_ALT,
                [player, sx(player_index), alt_id, 0, 0, 0, 0, 0],
            )?;
            let more = (sx(i) as i64) < (n_full as i64);
            player_index = sx(i.wrapping_add(base)) as u32;
            if !more {
                break;
            }
            back_edge(c, RESTART_LOOP_HEAD);
        }
    }
    let player_vt = c.lw((player as u32).wrapping_add(VTABLE_FIELD));
    let player_delta = c.lh((player_vt as u32).wrapping_add(VSLOT_DELTA));
    let player_method = c.lw((player_vt as u32).wrapping_add(VSLOT_FN)) as u32;
    let player_this = sx((player as u32).wrapping_add(player_delta as u32));
    call_full(c, player_method, [player_this, 0, 0, 0, 0, 0, 0, 0])?;
    let world3 = c.lw(gp.wrapping_sub(GP_SSXAPP));
    let game3 = c.lw((world3 as u32).wrapping_add(APP_GAME));
    let race3 = sx(c.read_object::<GameModule, _>(game3 as u32, |g| g.ai));
    call_ai(c, RACE_PLAYER_A, [race3, 0, 0, 0, 0, 0, 0, 0])?;
    if (n_full as i64) >= 2 {
        let world4 = c.lw(gp.wrapping_sub(GP_SSXAPP));
        let game4 = c.lw((world4 as u32).wrapping_add(APP_GAME));
        let race4 = sx(c.read_object::<GameModule, _>(game4 as u32, |g| g.ai));
        call_ai(c, RACE_PLAYER_B, [race4, 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, this.wrapping_add(GS_RESET_FLAG), 0);
    let mode_again = c.lb(RACE_SETTINGS.wrapping_add(RACE_SETTINGS_MODE));
    let mut script = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    if mode_again == 0 {
        wr32(c, this.wrapping_add(GS_RESET_FLAG), 1);
        call_full(c, SCRIPT_RESTART_A, [script, 1, 0, 0, 0, 0, 0, 0])?;
        script = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    }
    call_full(c, SCRIPT_RESTART_B, [script, 0, 0, 0, 0, 0, 0, 0])?;
    let last_heat = read_game_mode_man(c, gm as u32, |m| m.is_last_heat) != 0;
    let script_next = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let list_mode = if last_heat { 3u64 } else { 2u64 };
    call_full(
        c,
        SCRIPT_RESTART_C,
        [script_next, list_mode, 0, 0, 0, 0, 0, 0],
    )?;
    let script_prepare = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    call_full(c, SCRIPT_RESTART_D, [script_prepare, 0, 0, 0, 0, 0, 0, 0])?;
    let world5 = c.lw(gp.wrapping_sub(GP_SSXAPP));
    let game5 = c.lw((world5 as u32).wrapping_add(APP_GAME));
    let f94 = sx(c.read_object::<GameModule, _>(game5 as u32, |g| g.load_indicator));
    call_full(c, WORLD_VIEW_3, [f94, 3, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(GS_RESET_STATE), 0);
    wr32(c, this.wrapping_add(GS_RESET_F14), 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_input_sync_update(c: &mut Cpu) {
    adapt(c, e_input_sync_update)
}

fn e_input_sync_update(c: &mut Cpu, a: &Args) -> Done {
    input_sync_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_input_sync_empty_hook(c: &mut Cpu) {
    input_sync_empty_hook();
    ret(c);
}

fn a_input_sync_add_local_pad(c: &mut Cpu) {
    adapt(c, e_input_sync_add_local_pad)
}

fn e_input_sync_add_local_pad(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(input_sync_add_local_pad(
        c,
        a.d(0) as u32,
        a.d(1) as u32,
    )?))
}

fn a_game_state_reset_enter(c: &mut Cpu) {
    adapt(c, e_game_state_reset_enter)
}

fn e_game_state_reset_enter(c: &mut Cpu, a: &Args) -> Done {
    game_state_reset_enter(c, a.d(0) as u32)?;
    Ok(Out::VOID)
}

fn a_game_state_restart_race_enter(c: &mut Cpu) {
    adapt(c, e_game_state_restart_race_enter)
}

fn e_game_state_restart_race_enter(c: &mut Cpu, a: &Args) -> Done {
    game_state_restart_race_enter(c, a.d(0) as u32)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// InputSync_AddLocalPad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_add_local_pad(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00237140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_add_local_pad)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = input_sync_add_local_pad(
            c,
            ssx3_ee_rt::cpu::sx(x0) as u32,
            ssx3_ee_rt::cpu::sx(x1) as u32,
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputSync_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002373b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_update)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = input_sync_update(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputSync_EmptyHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_empty_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00237948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_empty_hook)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        input_sync_empty_hook();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0023_73b8, a_input_sync_update, "InputSync_Update"),
    (0x0023_7948, a_input_sync_empty_hook, "InputSync_EmptyHook"),
    (
        0x0023_7140,
        a_input_sync_add_local_pad,
        "InputSync_AddLocalPad",
    ),
    (
        0x0023_55c0,
        a_game_state_reset_enter,
        "GameStateReset_Enter",
    ),
    (
        0x0023_5aa0,
        a_game_state_restart_race_enter,
        "GameStateRestartRace_Enter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const GAME_F78: u32 = 0x78;
    const GAME_F94: u32 = 0x94;
    const GAME_RACE: u32 = 0x0c;
    const STATE_MAN_RACE: u32 = 0x0c;
    const RACE_F14: u32 = 0x14;
    const RACE_NUM_PLAYERS: u32 = 0x7c;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, store32};
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_game_base::script_engine::ScriptEngine;

    /// `cSSXScriptEngine::mPlayingNISList`.
    const SCRIPT_F550: u32 = 0x550;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gamestate_4`).
    const GATE: u32 = DATA + 0x3540;
    const MAGIC: u32 = 0x5e24_0025;

    /// This module's private fixture range: `DATA + 0x100_0000 .. DATA + 0x104_0000`.
    const FIX: u32 = DATA + 0x100_0000;
    const RESULT: u32 = FIX + 0x3_ff00;

    /// Control cells (inside the fixture range).
    const CTRL: u32 = FIX + 0x20_000;
    const CTRL_POP_PACKETS: u32 = CTRL;
    const CTRL_DELAY_FLOAT: u32 = CTRL + 0x4;
    const CTRL_BUF_RET: u32 = CTRL + 0x8;
    const CTRL_TARGET_RET: u32 = CTRL + 0x10;
    const CTRL_OBJ_RET: u32 = CTRL + 0x18;
    const CTRL_BE_RET: u32 = CTRL + 0x20;
    const CTRL_IFACE0_RET: u32 = CTRL + 0x28;
    const CTRL_IFACE1_RET: u32 = CTRL + 0x30;
    const CTRL_RESET_FLAG_RET: u32 = CTRL + 0x38;
    const CTRL_STATE_QUERY_RET: u32 = CTRL + 0x40;
    const CTRL_STATE_RESULT_RET: u32 = CTRL + 0x48;
    const CTRL_MUTATE_550: u32 = CTRL + 0x50;
    const CTRL_SCRIPT_OBJ: u32 = CTRL + 0x54;
    const CTRL_MUTATE_MODE: u32 = CTRL + 0x58;
    /// The manager that [`fake_player_set_char`] and [`fake_script_restart_b`] change, 0 for none.
    const CTRL_MODE_MAN: u32 = CTRL + 0x5c;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    /// `InputSync_UnpackSample`: after the log, fill the `0x64`-byte sample buffer with a
    /// deterministic pattern derived from the sync pointer so both sides have the same bytes.
    fn fake_unpack_sample(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, UNPACK_SAMPLE, ra);
        if c.pc == ra {
            let sample = c.g[A1][0] as u32;
            let self_low = c.g[A0][0] as u32;
            for k in 0..SAMPLE_SIZE {
                let b = (self_low ^ k.wrapping_mul(0x25)).wrapping_add(k) as u8;
                c.bus.write8(sample.wrapping_add(k), b);
            }
        }
    }

    /// `cGameComm_PopPacket`: answer 1 while the scripted packet count is positive (decrementing
    /// it), then 0, so the old while loop terminates on every fixture.
    fn fake_pop_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, POP_PACKET, ra);
        if c.pc == ra {
            let remaining = c.bus.read32(CTRL_POP_PACKETS);
            if remaining != 0 {
                c.bus.write32(CTRL_POP_PACKETS, remaining - 1);
                c.g[V0][0] = 1;
            } else {
                c.g[V0][0] = 0;
            }
        }
    }

    /// `cGameComm_GetInputDelay`: the delay is returned in `f0`.
    fn fake_get_input_delay(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GET_INPUT_DELAY, ra);
        if c.pc == ra {
            c.f[0] = c.bus.read32(CTRL_DELAY_FLOAT);
        }
    }

    fn fake_alloc_many(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW_SAMPLES, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read64(CTRL_BUF_RET);
        }
    }

    fn fake_alloc_one(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW, ra);
        if c.pc == ra {
            let size = c.g[A0][0] as u32;
            let at = if size == PAD_TARGET_SIZE as u32 {
                CTRL_TARGET_RET
            } else {
                CTRL_OBJ_RET
            };
            c.g[V0][0] = c.bus.read64(at);
        }
    }

    fn fake_be_get(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BE_GET, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read64(CTRL_BE_RET);
        }
    }

    fn fake_be_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BE_IFACE, ra);
        if c.pc == ra {
            let kind = c.g[A1][0] as u32;
            let at = if kind == 1 {
                CTRL_IFACE1_RET
            } else {
                CTRL_IFACE0_RET
            };
            c.g[V0][0] = c.bus.read64(at);
        }
    }

    fn fake_reset_flag_query(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RESET_FLAG_QUERY, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read64(CTRL_RESET_FLAG_RET);
        }
    }

    fn fake_race_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RACE_STATE, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read64(CTRL_STATE_QUERY_RET);
        }
    }

    fn fake_race_check(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RACE_CHECK, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read64(CTRL_STATE_RESULT_RET);
        }
    }

    /// `func_00278F68`: optionally rewrite the script-mode word after the first call, so the
    /// reloaded `isMode2` check sees the new value.
    fn fake_script_flag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SCRIPT_FLAG, ra);
        if c.pc == ra {
            let mutate = c.bus.read32(CTRL_MUTATE_550);
            if mutate != 0 {
                let script = c.bus.read32(CTRL_SCRIPT_OBJ);
                store32(c, script.wrapping_add(SCRIPT_F550), mutate);
            }
        }
    }

    /// `func_0012AB20`: optionally change the race mode byte after the call, so the later mode
    /// re-read sees it.
    fn fake_race_player_a(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RACE_PLAYER_A, ra);
        if c.pc == ra {
            let mutate = c.bus.read32(CTRL_MUTATE_MODE);
            if mutate != 0 {
                c.bus
                    .write8(RACE_SETTINGS.wrapping_add(RACE_SETTINGS_MODE), mutate as u8);
            }
        }
    }

    gated_fake!(fake_send_sample, SEND_SAMPLE, s06, f_00237a98__generated);
    gated_fake!(fake_mem_fill, MEM_FILL, s14, f_003e6448__generated);
    gated_fake!(
        fake_vp_first,
        VALUE_PAIR_SET_FIRST,
        s06,
        f_00244400__generated
    );
    gated_fake!(
        fake_vp_second,
        VALUE_PAIR_SET_SECOND,
        s06,
        f_00244408__generated
    );
    gated_fake!(fake_func_158e30, FUNC_158E30, s01, f_00158e30__generated);
    gated_fake!(
        fake_ai_set_state,
        AI_SET_AI_STATE,
        s00,
        f_00113b10__generated
    );
    gated_fake!(fake_be_set_state, BE_SET_STATE, s01, f_0014de68__generated);
    gated_fake!(
        fake_script_man_load,
        SCRIPT_MAN_LOAD,
        s10,
        f_00309030__generated
    );
    gated_fake!(
        fake_script_man_unload,
        SCRIPT_MAN_UNLOAD,
        s10,
        f_00309f18__generated
    );
    gated_fake!(fake_player_setup, PLAYER_SETUP, s01, f_00146e10__generated);
    gated_fake!(fake_world_view, WORLD_VIEW, s04, f_001f36d8__generated);
    gated_fake!(
        fake_audio_get,
        AUDIO_GET_INSTANCE,
        s07,
        f_0028b180__generated
    );
    gated_fake!(fake_func_2b3a98, FUNC_2B3A98, s08, f_002b3a98__generated);
    gated_fake!(fake_func_2a4b68, FUNC_2A4B68, s08, f_002a4b68__generated);
    gated_fake!(
        fake_wscript_reset,
        WSCRIPT_RESET,
        s10,
        f_0030b7f8__generated
    );
    gated_fake!(
        fake_mode_man_reset,
        MODE_MAN_RESET,
        s06,
        f_002382d8__generated
    );
    gated_fake!(
        fake_reset_race,
        GAME_MODULE_RESET_RACE,
        s06,
        f_00230180__generated
    );
    gated_fake!(
        fake_race_set_num_ai,
        RACE_SET_NUM_AI,
        s01,
        f_00144d98__generated
    );
    /// `PLAYER_SET_CHAR`. The fake flips the manager's cheat characters, so that reading them
    /// before the call fails; the real function leaves them alone.
    fn fake_player_set_char(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        assert_eq!(c.g[A2][0], sx(c.g[A2][0] as u32));
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, PLAYER_SET_CHAR, ra);
        flip_mode_man(c, MODE_MAN_ALT_CHARS, 8);
    }

    /// `SCRIPT_RESTART_B`. The fake flips the manager's last-heat word, so that reading it before
    /// the call fails; the real function leaves it alone.
    fn fake_script_restart_b(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SCRIPT_RESTART_B, ra);
        flip_mode_man(c, MODE_MAN_F98, 1);
    }

    /// Flip the low bit of `count` words at `offset` of the manager in [`CTRL_MODE_MAN`].
    fn flip_mode_man(c: &mut Cpu, offset: u32, count: u32) {
        let gm = c.bus.read32(CTRL_MODE_MAN);
        if gm == 0 {
            return;
        }
        for i in 0..count {
            let at = gm + offset + 4 * i;
            let word = c.peek_span(at, 4, |c| c.bus.read32(at));
            store32(c, at, word ^ 1);
        }
    }

    gated_fake!(
        fake_player_set_alt,
        PLAYER_SET_ALT,
        s01,
        f_001473d0__generated
    );
    gated_fake!(
        fake_race_player_b,
        RACE_PLAYER_B,
        s00,
        f_0012ac48__generated
    );
    gated_fake!(
        fake_script_restart_a,
        SCRIPT_RESTART_A,
        s07,
        f_0027a860__generated
    );
    gated_fake!(
        fake_script_restart_c,
        SCRIPT_RESTART_C,
        s07,
        f_0027aaf8__generated
    );
    gated_fake!(
        fake_script_restart_d,
        SCRIPT_RESTART_D,
        s07,
        f_00278f38__generated
    );
    gated_fake!(fake_world_view_3, WORLD_VIEW_3, s04, f_001f36c0__generated);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_fake {
                ($slot:path, $fake:ident) => {
                    hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
                };
            }
            hook_fake!(ssx3_ee::s06::OVERRIDE_00237BE8, fake_unpack_sample);
            hook_fake!(ssx3_ee::s06::OVERRIDE_00257BD8, fake_pop_packet);
            hook_fake!(ssx3_ee::s06::OVERRIDE_00258360, fake_get_input_delay);
            hook_fake!(ssx3_ee::s06::OVERRIDE_00237A98, fake_send_sample);
            hook_fake!(ssx3_ee::s14::OVERRIDE_003E6448, fake_mem_fill);
            hook_fake!(ssx3_ee::s10::OVERRIDE_00317E30, fake_alloc_many);
            hook_fake!(ssx3_ee::s10::OVERRIDE_00317D70, fake_alloc_one);
            hook_fake!(ssx3_ee::s06::OVERRIDE_00244400, fake_vp_first);
            hook_fake!(ssx3_ee::s06::OVERRIDE_00244408, fake_vp_second);
            hook_fake!(ssx3_ee::s01::OVERRIDE_0014DC80, fake_be_get);
            hook_fake!(ssx3_ee::s01::OVERRIDE_0014DD58, fake_be_interface);
            hook_fake!(ssx3_ee::s01::OVERRIDE_00158E30, fake_func_158e30);
            hook_fake!(ssx3_ee::s00::OVERRIDE_00113B10, fake_ai_set_state);
            hook_fake!(ssx3_ee::s01::OVERRIDE_0014DE68, fake_be_set_state);
            hook_fake!(ssx3_ee::s10::OVERRIDE_00309030, fake_script_man_load);
            hook_fake!(ssx3_ee::s10::OVERRIDE_00309F18, fake_script_man_unload);
            hook_fake!(ssx3_ee::s01::OVERRIDE_00144BE0, fake_race_state);
            hook_fake!(ssx3_ee::s01::OVERRIDE_00144CC0, fake_race_check);
            hook_fake!(ssx3_ee::s01::OVERRIDE_00146E10, fake_player_setup);
            hook_fake!(ssx3_ee::s04::OVERRIDE_001F36D8, fake_world_view);
            hook_fake!(ssx3_ee::s07::OVERRIDE_0027AA80, fake_reset_flag_query);
            hook_fake!(ssx3_ee::s07::OVERRIDE_00278F68, fake_script_flag);
            hook_fake!(ssx3_ee::s07::OVERRIDE_0028B180, fake_audio_get);
            hook_fake!(ssx3_ee::s08::OVERRIDE_002B3A98, fake_func_2b3a98);
            hook_fake!(ssx3_ee::s08::OVERRIDE_002A4B68, fake_func_2a4b68);
            hook_fake!(ssx3_ee::s10::OVERRIDE_0030B7F8, fake_wscript_reset);
            hook_fake!(ssx3_ee::s06::OVERRIDE_002382D8, fake_mode_man_reset);
            hook_fake!(ssx3_ee::s06::OVERRIDE_00230180, fake_reset_race);
            hook_fake!(ssx3_ee::s01::OVERRIDE_00144D98, fake_race_set_num_ai);
            hook_fake!(ssx3_ee::s01::OVERRIDE_00147338, fake_player_set_char);
            hook_fake!(ssx3_ee::s01::OVERRIDE_001473D0, fake_player_set_alt);
            hook_fake!(ssx3_ee::s00::OVERRIDE_0012AB20, fake_race_player_a);
            hook_fake!(ssx3_ee::s00::OVERRIDE_0012AC48, fake_race_player_b);
            hook_fake!(ssx3_ee::s07::OVERRIDE_0027A860, fake_script_restart_a);
            hook_fake!(ssx3_ee::s07::OVERRIDE_002790A0, fake_script_restart_b);
            hook_fake!(ssx3_ee::s07::OVERRIDE_0027AAF8, fake_script_restart_c);
            hook_fake!(ssx3_ee::s07::OVERRIDE_00278F38, fake_script_restart_d);
            hook_fake!(ssx3_ee::s04::OVERRIDE_001F36C0, fake_world_view_3);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- InputSync_Update. --------------------------------------------------------------------
    // Branches: comm state <14 (early return) and >=14; numsyncedpads 0, negative and 1..3;
    // local vs remote pads, mixed within one sync; remote net and neutral (comm sync 0, error,
    // disconnected, connected 0/negative/normal); net while condition false, PopPacket 0 and
    // packets followed by 0; numsamples 0 (net only), 1 and 2 for the inner copies; neutral fill
    // one and two passes; local ring condition false/true, tick remainder nonzero/zero, source
    // pad count 0 and 1..3, sendlimit clamp vs latency, delay float producing n <= 1 and > 1
    // (with negative n). Events are never due in the fixture.

    pair_void!(new_input_sync_update, a_input_sync_update);

    #[test]
    fn input_sync_update_boundary() {
        fakes::boundary(new_input_sync_update, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_73b8);
            // Zero the stack window: a local sample's words past its buttons are the old
            // frame's stale stack words (the typed side writes zeros there).
            let sp = crate::difftest::SP;
            for a in (sp - 0x400..sp).step_by(4) {
                c.bus.write32(a, 0);
            }
            let gp = GAME_GP;
            let this = FIX + 0x1000;
            let gc = FIX + 0x2000;
            let app = FIX + 0x3000;
            let rings = FIX + 0x4000;
            let pads = FIX + 0x8000;
            put32(c, gp.wrapping_sub(GP_GAME_COMM), gc);
            put32(c, gp.wrapping_sub(GP_SSXAPP), app);
            put32(
                c,
                app.wrapping_add(APP_TIMER_PERIOD),
                (1.0f32 / 60.0).to_bits(),
            );
            // Prologue state gate.
            let state = if seed % 11 == 0 { 13 } else { 14 + seed % 3 };
            put32(c, gc.wrapping_add(GC_STATE), state);
            // Comm net conditions across seeds.
            let net_case = (seed / 7) % 6;
            match net_case {
                0 => {
                    put32(c, gc + GC_SYNC_INPUT, 1);
                    put32(c, gc + GC_ERROR, 0);
                    put32(c, gc + GC_CONNECTED, 1);
                }
                1 => {
                    put32(c, gc + GC_SYNC_INPUT, 0);
                    put32(c, gc + GC_ERROR, 0);
                    put32(c, gc + GC_CONNECTED, 1);
                }
                2 => {
                    put32(c, gc + GC_SYNC_INPUT, 1);
                    put32(c, gc + GC_ERROR, 1);
                    put32(c, gc + GC_CONNECTED, 1);
                }
                3 => {
                    put32(c, gc + GC_SYNC_INPUT, 1);
                    put32(c, gc + GC_ERROR, 0);
                    put32(c, gc + GC_CONNECTED, 0);
                }
                4 => {
                    put32(c, gc + GC_SYNC_INPUT, 1);
                    put32(c, gc + GC_ERROR, 0);
                    put32(c, gc + GC_CONNECTED, 0x8000_0000);
                }
                _ => {
                    put32(c, gc + GC_SYNC_INPUT, 2);
                    put32(c, gc + GC_ERROR, 0);
                    put32(c, gc + GC_CONNECTED, 5);
                }
            }
            // InputSync fields.
            let pad_count = match seed % 17 {
                0 => 0xffff_ffff,
                1 => 0,
                _ => 1 + (seed / 13) % 3,
            };
            let latency = [1u32, 2, 3, 4][((seed / 3) % 4) as usize];
            let numsamples = if net_case == 0 && seed % 9 == 0 {
                0
            } else {
                1 + (seed / 5) % 2
            };
            let tick = r.next_u32() % 7;
            put32(c, this + IS_SENDLIMIT, 1 + (seed / 2) % 4);
            put32(c, this + IS_LATENCY, latency);
            put32(c, this + IS_NUMSAMPLES, numsamples);
            put32(c, this + IS_TICK, tick);
            put32(c, this + IS_NUMPADS, pad_count);
            let real_count = if pad_count > 3 { 0 } else { pad_count };
            for i in 0..real_count {
                let pad = this + IS_PADS + PAD_STRIDE * i;
                let ring = rings + 0x800 * i;
                let source = pads + 0x100 * i;
                let local = ((seed >> (4 + i)) & 1) != 0;
                put32(c, pad + PAD_SAMPLES, ring);
                if local {
                    let read = (seed / 3 + i) % 4;
                    let write = read + (seed / 5 + i) % 5;
                    put32(c, pad + PAD_READPOS, read);
                    put32(c, pad + PAD_WRITEPOS, write);
                    put32(c, pad + PAD_SOURCEPAD, source);
                    let count = (seed / 11 + i) % 4;
                    put32(c, source, count);
                    for j in 0..4u32 {
                        put32(c, source + 4 + BUTTON_STRIDE * j, r.next_u32());
                    }
                } else {
                    // Vary the ring deficit so both the "not short" and "short" cases occur.
                    let mut write = (seed / 3 + i) % 5;
                    let read = (seed / 5 + i) % 3;
                    if net_case == 0 && seed % 6 == 0 {
                        write = read + latency + 2;
                    }
                    put32(c, pad + PAD_READPOS, read);
                    put32(c, pad + PAD_WRITEPOS, write);
                    put32(c, pad + PAD_SOURCEPAD, 0);
                    for k in 0..0x200u32 {
                        put32(c, ring + 4 * k, r.next_u32());
                    }
                }
            }
            // Network packets script: 0 (immediate exit), 1..3 (then 0).
            put32(c, CTRL_POP_PACKETS, (seed / 23) % 4);
            // Delay float: 0.005 (n=0 -> clamp 2), 0.02 (n=1 -> clamp 2), 0.05 (n=3), 1.0
            // (n=60), negative (n<0 -> clamp 2).
            let delay = match (seed / 29) % 5 {
                0 => 0.005f32,
                1 => 0.02,
                2 => 0.05,
                3 => 1.0,
                _ => -3.0,
            };
            put32(c, CTRL_DELAY_FLOAT, delay.to_bits());
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.next_event = u64::MAX;
        });
    }

    // --- InputSync_EmptyHook. -----------------------------------------------------------------
    // Leaf, no branches and no guest state: both sides only return to `ra`.

    pair_void!(new_input_sync_empty_hook, a_input_sync_empty_hook);

    #[test]
    fn input_sync_empty_hook_boundary() {
        fakes::boundary_mapped(
            new_input_sync_empty_hook,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0023_7948);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputSync_AddLocalPad. ---------------------------------------------------------------
    // Branches: latency 0 (frame loop skipped, buffer size 0), 1..3 (frames written, event back
    // edge not due), record index 0..2; high halves on the allocated buffer/target/object
    // pointers (whole forwarded to MEM_fill and ValuePair setters, whole object returned; target
    // reloaded sign-extended from the record and its low word zeroed).

    pair_u64!(new_input_sync_add_local_pad, a_input_sync_add_local_pad);

    #[test]
    fn input_sync_add_local_pad_boundary() {
        fakes::boundary(new_input_sync_add_local_pad, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_7140);
            let this = FIX + 0x1000;
            let src = FIX + 0x2000;
            let latency = [0u32, 1, 2, 3][(seed % 4) as usize];
            let count = (seed / 4) % 3;
            put32(c, this, r.next_u32());
            put32(c, this + IS_LATENCY, latency);
            put32(c, this + IS_NUMPADS, count);
            put32(c, src, r.next_u32());
            put32(c, src + 4, r.next_u32());
            if seed % 2 == 1 {
                // The source input is a live typed object; its guest words are stale.
                c.object::<Input>(src);
                put32(c, src, r.next_u32());
                put32(c, src + 4, r.next_u32());
            }
            let buf = FIX + 0x1_0000;
            let target = FIX + 0x1_8000;
            let object = FIX + 0x2_8000;
            put64(c, CTRL_BUF_RET, ptr_hi(buf, high_bits(&mut r, seed)));
            put64(
                c,
                CTRL_TARGET_RET,
                ptr_hi(target, high_bits(&mut r, seed ^ 1)),
            );
            put64(c, CTRL_OBJ_RET, ptr_hi(object, high_bits(&mut r, seed ^ 2)));
            fill(c, &mut r, buf, 0x400);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed >> 1));
            c.next_event = u64::MAX;
        });
    }

    // --- GameStateReset_Enter. ----------------------------------------------------------------
    // Branches: transport query 0 vs high-word-only nonzero; course flag 0/1; mode 0,4,5,6,7;
    // section id 0xd,0xe,0xf,0x10,0x20,negative (in-range 0xe..0x10 vs outside); race check
    // 0,1,2 and high-word-only 1; player path virtual slot with signed delta; self+0x14 0 vs
    // nonzero; script mode 2 vs other, with and without mid-call rewrite between the two mode-2
    // queries; unwinds are not reached (fake_det always returns).

    pair_void!(new_game_state_reset_enter, a_game_state_reset_enter);

    #[test]
    fn game_state_reset_enter_boundary() {
        fakes::boundary(new_game_state_reset_enter, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_55c0);
            let this = FIX + 0x1000;
            let script = FIX + 0x2000;
            let world = FIX + 0x3000;
            let game = FIX + 0x4000;
            let section_ptr = FIX + 0x5000;
            let state_man = FIX + 0x6000;
            let race = FIX + 0x7000;
            let wscript = FIX + 0x8000;
            let iface0 = FIX + 0x10000;
            let iface1 = FIX + 0x11000;
            let vt = FIX + 0x12000;
            put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), script);
            put32(c, GAME_GP.wrapping_sub(GP_SSXAPP), world);
            put32(c, GAME_GP.wrapping_sub(GP_STATE_MANAGER), state_man);
            put32(c, GAME_GP.wrapping_add(GP_WSCRIPT), wscript);
            put32(c, world + APP_GAME, game);
            put32(c, game + GAME_F78, section_ptr);
            let sections = [0xdu32, 0xe, 0xf, 0x10, 0x20, 0xffff_ffff];
            put32(
                c,
                section_ptr + SECTION_FIELD,
                sections[((seed / 7) % 6) as usize],
            );
            put32(c, state_man + STATE_MAN_RACE, race);
            put32(c, race + RACE_F14, r.next_u32());
            let flag = if seed % 3 == 0 { 1u8 } else { 0 };
            let modes = [0u8, 4, 5, 6, 7];
            let mode = modes[((seed / 3) % 5) as usize];
            c.bus.write8(RACE_SETTINGS + RACE_SETTINGS_FLAG, flag);
            c.bus.write8(RACE_SETTINGS + RACE_SETTINGS_MODE, mode);
            put32(
                c,
                this + GS_RESET_F14,
                [0u32, 1, 0xdead_beef][((seed / 11) % 3) as usize],
            );
            let script_550 = if seed % 2 == 0 { 2u32 } else { 3 };
            put32(c, script + SCRIPT_F550, script_550);
            put32(
                c,
                CTRL_MUTATE_550,
                if flag != 0 && seed % 5 == 0 { 3 } else { 0 },
            );
            put32(c, CTRL_SCRIPT_OBJ, script);
            put64(
                c,
                CTRL_RESET_FLAG_RET,
                if seed % 2 == 0 { 0 } else { 1u64 << 32 },
            );
            put64(
                c,
                CTRL_BE_RET,
                ptr_hi(FIX + 0x1_0000, high_bits(&mut r, seed)),
            );
            put64(
                c,
                CTRL_IFACE0_RET,
                ptr_hi(iface0, high_bits(&mut r, seed ^ 3)),
            );
            put64(
                c,
                CTRL_IFACE1_RET,
                ptr_hi(iface1, high_bits(&mut r, seed ^ 5)),
            );
            put64(
                c,
                CTRL_STATE_QUERY_RET,
                ptr_hi(0x1234_5678, high_bits(&mut r, seed ^ 7)),
            );
            let checks = [1u64, 1, 0, 2, 0x0000_0001_0000_0001];
            put64(c, CTRL_STATE_RESULT_RET, checks[((seed / 4) % 5) as usize]);
            put32(c, iface1 + VTABLE_FIELD, vt);
            let delta = (r.next_u32() % 0x80) as i16 - 0x40;
            c.bus.write16(vt + VSLOT_DELTA, delta as u16);
            put32(c, vt + VSLOT_FN, fakes::FAKE);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.next_event = u64::MAX;
            if (seed / 2) % 2 == 1 {
                adopt_stale::<ScriptEngine>(c, script);
            }
        });
    }

    // --- GameStateRestartRace_Enter. ----------------------------------------------------------
    // Branches: modes 5,6 (bail), other modes with flag 1 (bail) and flag 0 (normal); n negative,
    // 0, 1, 2 and 4 (zero iterations, one, and several; `n >= 2` second race call); base 0..2;
    // both virtual calls with signed deltas; race mode 0 with a mid-call rewrite to nonzero and
    // without; last heat 0/1 (list mode 2 vs 3); high halves forwarded on BE/race/player results;
    // unwinds are not reached (fake_det always returns).

    pair_void!(
        new_game_state_restart_race_enter,
        a_game_state_restart_race_enter
    );

    #[test]
    fn game_state_restart_race_enter_boundary() {
        fakes::boundary(new_game_state_restart_race_enter, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_5aa0);
            let this = FIX + 0x1000;
            let script = FIX + 0x2000;
            let world = FIX + 0x3000;
            let game = FIX + 0x4000;
            let race_obj = FIX + 0x5000;
            let gm = FIX + 0x6000;
            let state_man = FIX + 0x8000;
            let state_race = FIX + 0x9000;
            let wscript = FIX + 0xa000;
            let race = FIX + 0x10000;
            let player = FIX + 0x11000;
            let race_vt = FIX + 0x12000;
            let player_vt = FIX + 0x13000;
            put32(c, GAME_GP.wrapping_sub(GP_SSXAPP), world);
            put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), script);
            put32(c, GAME_GP.wrapping_sub(GP_STATE_MANAGER), state_man);
            put32(c, GAME_GP.wrapping_add(GP_WSCRIPT), wscript);
            put32(c, world + APP_GAME, game);
            put32(c, world + APP_MODE_MAN, gm);
            put32(c, game + GAME_RACE, race_obj);
            put32(c, game + GAME_F94, FIX + 0x30000);
            put32(c, state_man + STATE_MAN_RACE, state_race);
            let base = (seed % 3) as u32;
            put32(c, state_race + RACE_NUM_PLAYERS, base);
            let n_options = [0i32, 1, 2, 4, -3];
            let n = n_options[((seed / 5) % 5) as usize];
            let total = if n < 0 { 2u32 } else { n as u32 + 5 };
            let f14 = 5u32;
            put32(c, gm + MODE_MAN_COUNT, total);
            put32(c, gm + MODE_MAN_F14, f14);
            put32(c, gm + MODE_MAN_F98, r.next_u32() % 2);
            for i in 0..8u32 {
                put32(c, gm + MODE_MAN_CHARS + 4 * i, r.next_u32());
                put32(c, gm + MODE_MAN_ALT_CHARS + 4 * i, r.next_u32());
            }
            put32(c, CTRL_MODE_MAN, gm);
            adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, gm);
            let modes = [5u8, 6, 0, 3];
            let mode = modes[(seed % 4) as usize];
            let flag = ((seed >> 2) & 1) as u8;
            c.bus.write8(RACE_SETTINGS + RACE_SETTINGS_MODE, mode);
            c.bus.write8(RACE_SETTINGS + RACE_SETTINGS_FLAG, flag);
            put32(
                c,
                CTRL_MUTATE_MODE,
                if mode == 0 && seed % 7 == 0 { 3 } else { 0 },
            );
            put64(
                c,
                CTRL_BE_RET,
                ptr_hi(FIX + 0x1_0000, high_bits(&mut r, seed)),
            );
            put64(
                c,
                CTRL_IFACE0_RET,
                ptr_hi(race, high_bits(&mut r, seed ^ 2)),
            );
            put64(
                c,
                CTRL_IFACE1_RET,
                ptr_hi(player, high_bits(&mut r, seed ^ 4)),
            );
            put32(c, race + VTABLE_FIELD, race_vt);
            let delta_r = (r.next_u32() % 0x80) as i16 - 0x40;
            c.bus.write16(race_vt + VSLOT_DELTA, delta_r as u16);
            put32(c, race_vt + VSLOT_FN, fakes::FAKE);
            put32(c, player + VTABLE_FIELD, player_vt);
            let delta_p = (r.next_u32() % 0x80) as i16 - 0x40;
            c.bus.write16(player_vt + VSLOT_DELTA, delta_p as u16);
            put32(c, player_vt + VSLOT_FN, fakes::FAKE + 0x10);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.next_event = u64::MAX;
        });
    }
}

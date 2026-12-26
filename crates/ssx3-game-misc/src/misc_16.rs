//! `misc_16` (misc), native (cluster n32, list `list-n32-misc-misc-16`): the Huffman
//! packer/block encoder/whole-stream encoder, the RefPack size sniffers, the `ExitThread`
//! stub, the DMAC table handler helpers and the DMA tag chain patcher, in list order.
//!
//! The Huffman codec context, block streams, DMA tag chains and DMAC tables stay in guest RAM
//! at their real layouts, reached through the named offsets below. Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit register lanes
//! (same-unit calls included), so the call logs match the old bodies'. `HUFF_encode` lends a
//! stack frame of the old size (`0xa0`) holding its two stream structs to `HUFF_EncodeBlock`.
//! `RefPack_GetSizes` and the DMA chain checks keep the old 64-bit pointer/tag comparisons.
//! `DmacTable_*` are the typed replacements for `DisableDmac`/`AddDmacHandler`/`EnableDmac`
//! and `RemoveDmacHandler`: interrupt masks and handler registration go through the machine
//! hooks (`irq_enable`, `add_handler`, `remove_handler`); the wrapper stubs are no longer
//! called. `ExitThread` is a removed kernel thread service: the typed body halts with a
//! diagnostic; the old twin's fallthrough into `frame_dummy` after the non-returning syscall is
//! unreachable and is not modelled.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the `HUFF_encode` stream scratch), stale argument registers for callees that ignore them,
//! event back-edge unwinding timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), and the `DMA tag` REF/id-unmatched loop, which spins
//! forever in the old body and halts with a diagnostic here. Kernel services: `ExitThread`'s
//! syscall (removed, halts) and the DMAC handler/interrupt-mask syscalls (hooks). No function
//! is held out of `TYPED`.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const HUFF_WRITEBITS: u32 = 0x002c_8600;
const HUFF_WRITENUM: u32 = 0x002c_8a78;
const HUFF_WRITECODE: u32 = 0x002c_8ca8;
const HUFF_INIT_NUM_TABLES: u32 = 0x002c_8cf8;
const HUFF_ANALYSIS: u32 = 0x002c_8e48;
const HUFF_PACK: u32 = 0x002c_9a48;
const HUFF_ENCODE_BLOCK: u32 = 0x002c_9f60;
const HUFF_DELTA_ENCODE: u32 = 0x002c_85c0;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const EAC_GET_UNPACKED_SIZE: u32 = 0x003b_4818;
const MEM_COPY: u32 = 0x003e_6574;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `HuffEncodeContext` fields.
const HUFF_QLEAPCODE: u32 = 0x0000;
const HUFF_PRESENT_COUNT: u32 = 0x0100;
const HUFF_NUM_BITS: u32 = 0x0d44;
const HUFF_CODE_LEN: u32 = 0x2564;
const HUFF_CODE: u32 = 0x2964;
const HUFF_MASKS: u32 = 0x2d64;
const HUFF_BITCOUNT: u32 = 0x2da8;
const HUFF_BITBUF: u32 = 0x2dac;
const HUFF_IN_PTR: u32 = 0x2db0;
const HUFF_IN_END: u32 = 0x2db4;
const HUFF_IN_SIZE: u32 = 0x2db8;
const HUFF_NUM_COUNT: u32 = 0x2dc0;
const HUFF_ORDER_COUNT: u32 = 0x2dc4;
const HUFF_CUR: u32 = 0x2dcc;
const HUFF_DELTA_BASE: u32 = 0x2dd0;
const HUFF_MODE: u32 = 0x2dd4;
const HUFF_LIT_SEL: u32 = 0x2dd8;
const HUFF_DELTA_MIN: u32 = 0x2ddc;
const HUFF_DELTA_MAX: u32 = 0x2de0;
const HUFF_BYTE_COUNT: u32 = 0x2de4;
const HUFF_RAW_LEN: u32 = 0x2de8;
const HUFF_NUM_LIST: u32 = 0x0d04;
const HUFF_ORDER_TAB: u32 = 0x2dec;

/// Loop back-edge heads of the Huffman packer/encoder.
const HUFF_PACK_NUM_LIST_HEAD: u32 = 0x002c_9aa0;
const HUFF_PACK_CLEAR_FLAGS_HEAD: u32 = 0x002c_9ad8;
const HUFF_PACK_ORDER_NEXT_HEAD: u32 = 0x002c_9b10;
const HUFF_PACK_ORDER_SCAN_HEAD: u32 = 0x002c_9b20;
const HUFF_PACK_MAIN_HEAD: u32 = 0x002c_9b80;
const HUFF_PACK_RUN_COUNT_HEAD: u32 = 0x002c_9bb0;
const HUFF_PACK_LEVEL_COST_HEAD: u32 = 0x002c_9c70;
const HUFF_PACK_LITERAL_RUN_HEAD: u32 = 0x002c_9cf0;
const HUFF_PACK_LEVEL_CODES_HEAD: u32 = 0x002c_9d80;
const HUFF_PACK_LEVEL_CODE_RUN_HEAD: u32 = 0x002c_9dc8;
const HUFF_ENCODE_BLOCK_HEAD: u32 = 0x002c_9fa8;

/// `HUFF_encode` old frame size (`addiu sp, sp, -0xa0`).
const HUFF_ENCODE_FRAME: u32 = 0xa0;

/// `RefPack_GetSizes` loop back-edge head.
const REFPACK_SIZES_HEAD: u32 = 0x003b_4d50;

/// `DmaChain_PatchRefTags` loop back-edge head.
const DMA_CHAIN_LOOP_HEAD: u32 = 0x0037_21e8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally
/// and left lowered when it unwinds (the old prologue/epilogue).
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `lw` of a `u32` table entry at `base + 4 * index`.
fn table_word(c: &mut Cpu, base: u32, index: u32) -> u32 {
    rd32(c, base.wrapping_add(index.wrapping_mul(4)))
}

// --- HUFF_pack (0x002c9a48). ------------------------------------------------------------------

/// The tail every byte path joins before the next input byte: a near-byte delta if the delta
/// window admits it and its code is shorter than the symbol's own code, otherwise a literal
/// writecode. `last` is updated to the current byte in either case.
fn huff_pack_tail(
    c: &mut Cpu,
    ctx: u32,
    ctx_full: u64,
    out_lane: u64,
    code_len_tab: u32,
    code_tab: u32,
    current: u32,
    last: &mut u32,
) -> R<()> {
    let lit_sel = rd32(c, ctx.wrapping_add(HUFF_LIT_SEL));
    let mut coded = false;
    if lit_sel != 0 {
        let max = rd32(c, ctx.wrapping_add(HUFF_DELTA_MAX)) as i32;
        let diff = current.wrapping_sub(*last) as i32;
        if !(max < diff) {
            let min = rd32(c, ctx.wrapping_add(HUFF_DELTA_MIN)) as i32;
            if !(diff < min) {
                let base = rd32(c, ctx.wrapping_add(HUFF_DELTA_BASE));
                let mut idx = base.wrapping_add((diff as u32).wrapping_sub(1).wrapping_shl(1));
                if current < *last {
                    idx = base
                        .wrapping_add(
                            (*last)
                                .wrapping_sub(current)
                                .wrapping_sub(1)
                                .wrapping_shl(1),
                        )
                        .wrapping_add(1);
                }
                let delta_bits = table_word(c, code_len_tab, idx);
                let sym_bits = table_word(c, code_len_tab, current);
                if delta_bits < sym_bits {
                    let code = table_word(c, code_tab, idx);
                    call_full(
                        c,
                        HUFF_WRITEBITS,
                        [ctx_full, out_lane, sx(code), sx(delta_bits), 0, 0, 0, 0],
                    )?;
                    coded = true;
                }
            }
        }
    }
    *last = current;
    if !coded {
        call_full(
            c,
            HUFF_WRITECODE,
            [ctx_full, out_lane, sx(current), 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void HUFF_pack(HuffEncodeContext* ctx, HUFFMemStruct* out, unsigned opt)` (0x2c9a48):
/// emit the stored code-length list and symbol order, then code the pending input bytes as
/// literal/writecode or repeat-run/delta codes, and the fixed terminator.
pub fn huff_pack(c: &mut Cpu, ctx_full: u64, out_full: u64) -> R<()> {
    let ctx = ctx_full as u32;
    let out_lane = sx(out_full as u32);
    let cur0 = rd32(c, ctx.wrapping_add(HUFF_CUR));
    call_full(
        c,
        HUFF_WRITEBITS,
        [ctx_full, out_full, sx(cur0), 8, 0, 0, 0, 0],
    )?;
    let code_len_tab = ctx.wrapping_add(HUFF_CODE_LEN);
    let code_tab = ctx.wrapping_add(HUFF_CODE);

    let num_count = rd32(c, ctx.wrapping_add(HUFF_NUM_COUNT));
    if num_count != 0 {
        let mut val = rd32(c, ctx.wrapping_add(HUFF_NUM_LIST));
        let mut idx = 1u32;
        loop {
            call_full(
                c,
                HUFF_WRITENUM,
                [ctx_full, out_lane, sx(val), 0, 0, 0, 0, 0],
            )?;
            idx = idx.wrapping_add(1);
            if num_count < idx {
                break;
            }
            val = rd32(
                c,
                ctx.wrapping_add(HUFF_NUM_LIST)
                    .wrapping_add(idx.wrapping_sub(1).wrapping_mul(4)),
            );
            if event_due(c) {
                deliver_event_here(c, HUFF_PACK_NUM_LIST_HEAD);
            }
        }
    }

    for i in 0..0x100u32 {
        c.sb(ctx.wrapping_add(HUFF_QLEAPCODE).wrapping_add(i), 0);
        if i + 1 < 0x100 && event_due(c) {
            deliver_event_here(c, HUFF_PACK_CLEAR_FLAGS_HEAD);
        }
    }

    let order_count = rd32(c, ctx.wrapping_add(HUFF_ORDER_COUNT));
    if order_count != 0 {
        let mut run = 0xffu32;
        let mut idx = 0u32;
        loop {
            let target = rd32(
                c,
                ctx.wrapping_add(HUFF_ORDER_TAB)
                    .wrapping_add(idx.wrapping_mul(4)),
            );
            let mut n: i32 = -1;
            loop {
                run = run.wrapping_add(1) & 0xff;
                if c.lbu(ctx.wrapping_add(HUFF_QLEAPCODE).wrapping_add(run)) == 0 {
                    n = n.wrapping_add(1);
                }
                if target == run {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, HUFF_PACK_ORDER_SCAN_HEAD);
                }
            }
            c.sb(ctx.wrapping_add(HUFF_QLEAPCODE).wrapping_add(run), 1);
            call_full(
                c,
                HUFF_WRITENUM,
                [ctx_full, out_lane, sx(n as u32), 0, 0, 0, 0, 0],
            )?;
            idx = idx.wrapping_add(1);
            let count_now = rd32(c, ctx.wrapping_add(HUFF_ORDER_COUNT));
            if idx >= count_now {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, HUFF_PACK_ORDER_NEXT_HEAD);
            }
        }
    }

    let mode = rd32(c, ctx.wrapping_add(HUFF_MODE));
    if mode == 0 {
        wr32(c, ctx.wrapping_add(HUFF_CUR), 0x7d00);
    }
    let mut s7 = rd32(c, ctx.wrapping_add(HUFF_IN_PTR));
    let mut last = 0x100u32;
    loop {
        let in_end = rd32(c, ctx.wrapping_add(HUFF_IN_END));
        if !(s7 < in_end) {
            break;
        }
        let mut current = c.lbu(s7) as u32;
        if event_due(c) {
            deliver_event_here(c, HUFF_PACK_MAIN_HEAD);
        }
        let repeated = current == last;
        s7 = s7.wrapping_add(1);
        if repeated {
            let mode_now = rd32(c, ctx.wrapping_add(HUFF_MODE));
            let lim_end = s7.wrapping_add(0x7530);
            let lim = if in_end < lim_end { in_end } else { lim_end };
            let mut run = 0u32;
            if s7 < lim {
                current = c.lbu(s7) as u32;
                loop {
                    run = run.wrapping_add(1);
                    let end_run = current != last;
                    s7 = s7.wrapping_add(1);
                    if end_run {
                        break;
                    }
                    if !(s7 < lim) {
                        break;
                    }
                    current = c.lbu(s7) as u32;
                    if event_due(c) {
                        deliver_event_here(c, HUFF_PACK_RUN_COUNT_HEAD);
                    }
                }
            }

            let cost1 = run.wrapping_mul(table_word(c, code_len_tab, last));
            let mut cost2 = 0x7d00u32;
            let mut cost3 = 0x7d00u32;
            if mode_now != 0 {
                let cur = rd32(c, ctx.wrapping_add(HUFF_CUR));
                let present = rd32(
                    c,
                    ctx.wrapping_add(HUFF_PRESENT_COUNT)
                        .wrapping_add(cur.wrapping_mul(4)),
                );
                if present != 0 {
                    cost2 = 0x14;
                    if run < 0xfc {
                        let num_bits = rd32(
                            c,
                            ctx.wrapping_add(HUFF_NUM_BITS)
                                .wrapping_add(run.wrapping_mul(4)),
                        );
                        cost2 = table_word(c, code_len_tab, cur)
                            .wrapping_add(3)
                            .wrapping_add(num_bits.wrapping_shl(1));
                    }
                }
                if mode_now >= 2 {
                    let mut k = mode_now.wrapping_sub(1);
                    let mut rem = run;
                    cost3 = 0;
                    if k != 0 {
                        loop {
                            let count = rd32(
                                c,
                                ctx.wrapping_add(HUFF_PRESENT_COUNT)
                                    .wrapping_add(cur.wrapping_add(k).wrapping_mul(4)),
                            );
                            if count != 0 {
                                let q = rem / k;
                                rem = rem.wrapping_sub(q.wrapping_mul(k));
                                cost3 = cost3.wrapping_add(q.wrapping_mul(table_word(
                                    c,
                                    code_len_tab,
                                    cur.wrapping_add(k),
                                )));
                            }
                            k = k.wrapping_sub(1);
                            if k == 0 {
                                break;
                            }
                            if event_due(c) {
                                deliver_event_here(c, HUFF_PACK_LEVEL_COST_HEAD);
                            }
                        }
                    }
                    if rem != 0 {
                        cost3 = 0x7d00;
                    }
                }
            }

            let code_path = (cost2 < cost1) || (cost3 < cost1);
            if !code_path {
                for i in 0..run {
                    call_full(
                        c,
                        HUFF_WRITECODE,
                        [ctx_full, out_lane, sx(last), 0, 0, 0, 0, 0],
                    )?;
                    if i + 1 < run && event_due(c) {
                        deliver_event_here(c, HUFF_PACK_LITERAL_RUN_HEAD);
                    }
                }
            } else if cost2 < cost3 {
                let cur = rd32(c, ctx.wrapping_add(HUFF_CUR));
                let bits = table_word(c, code_len_tab, cur);
                let code = table_word(c, code_tab, cur);
                call_full(
                    c,
                    HUFF_WRITEBITS,
                    [ctx_full, out_lane, sx(code), sx(bits), 0, 0, 0, 0],
                )?;
                call_full(
                    c,
                    HUFF_WRITENUM,
                    [ctx_full, out_lane, sx(run), 0, 0, 0, 0, 0],
                )?;
            } else {
                let mut k = mode_now.wrapping_sub(1);
                let mut rem = run;
                if k != 0 {
                    loop {
                        let cur = rd32(c, ctx.wrapping_add(HUFF_CUR));
                        let count = rd32(
                            c,
                            ctx.wrapping_add(HUFF_PRESENT_COUNT)
                                .wrapping_add(cur.wrapping_add(k).wrapping_mul(4)),
                        );
                        if count != 0 {
                            let q = rem / k;
                            rem = rem.wrapping_sub(q.wrapping_mul(k));
                            for i in 0..q {
                                let cur_now = rd32(c, ctx.wrapping_add(HUFF_CUR));
                                call_full(
                                    c,
                                    HUFF_WRITECODE,
                                    [
                                        ctx_full,
                                        out_lane,
                                        sx(cur_now.wrapping_add(k)),
                                        0,
                                        0,
                                        0,
                                        0,
                                        0,
                                    ],
                                )?;
                                if i + 1 < q && event_due(c) {
                                    deliver_event_here(c, HUFF_PACK_LEVEL_CODE_RUN_HEAD);
                                }
                            }
                        }
                        k = k.wrapping_sub(1);
                        if k == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, HUFF_PACK_LEVEL_CODES_HEAD);
                        }
                    }
                }
            }
        }
        huff_pack_tail(
            c,
            ctx,
            ctx_full,
            out_lane,
            code_len_tab,
            code_tab,
            current,
            &mut last,
        )?;
    }

    let cur = rd32(c, ctx.wrapping_add(HUFF_CUR));
    let bits = table_word(c, code_len_tab, cur);
    let code = table_word(c, code_tab, cur);
    call_full(
        c,
        HUFF_WRITEBITS,
        [ctx_full, out_lane, sx(code), sx(bits), 0, 0, 0, 0],
    )?;
    call_full(c, HUFF_WRITENUM, [ctx_full, out_lane, 0, 0, 0, 0, 0, 0])?;
    call_full(c, HUFF_WRITEBITS, [ctx_full, out_lane, 2, 2, 0, 0, 0, 0])?;
    call_full(c, HUFF_WRITEBITS, [ctx_full, out_lane, 0, 7, 0, 0, 0, 0])?;
    Ok(())
}

// --- HUFF_EncodeBlock (0x002c9f60). -----------------------------------------------------------

/// `int HUFF_EncodeBlock(HuffEncodeContext* s, in*, out*, unsigned len, int mode)`
/// (0x2c9f60): build the bit masks and number tables, set up the block's input/output streams,
/// analyse the block, write the 30FB/31FB..35FB header (with both lengths when the input length
/// differs from the block length), pack the symbols and return the output byte count.
pub fn huff_encode_block(
    c: &mut Cpu,
    ctx_full: u64,
    input_full: u64,
    output_full: u64,
    len_full: u64,
    mode_full: u64,
) -> R<u32> {
    let ctx = ctx_full as u32;
    let input = input_full as u32;
    let output = output_full as u32;

    wr32(c, ctx.wrapping_add(HUFF_BITCOUNT), 0);
    wr32(c, ctx.wrapping_add(HUFF_BITBUF), 0);
    wr32(c, ctx.wrapping_add(HUFF_MASKS), 0);
    for k in 1..=16u32 {
        wr32(
            c,
            ctx.wrapping_add(HUFF_MASKS).wrapping_add(k.wrapping_mul(4)),
            (1u32 << k) - 1,
        );
        if k < 16 && event_due(c) {
            deliver_event_here(c, HUFF_ENCODE_BLOCK_HEAD);
        }
    }

    call_full(c, HUFF_INIT_NUM_TABLES, [ctx_full, 0, 0, 0, 0, 0, 0, 0])?;

    let in_ptr = rd32(c, input);
    wr32(c, ctx.wrapping_add(HUFF_IN_PTR), in_ptr);
    let in_len = rd32(c, input.wrapping_add(4));
    wr32(c, ctx.wrapping_add(HUFF_IN_SIZE), in_len);
    wr32(
        c,
        ctx.wrapping_add(HUFF_IN_END),
        in_ptr.wrapping_add(in_len),
    );
    wr32(c, ctx.wrapping_add(HUFF_RAW_LEN), in_len);
    wr32(c, output.wrapping_add(4), 0);
    wr32(c, ctx.wrapping_add(HUFF_BITCOUNT), 0);
    wr32(c, ctx.wrapping_add(HUFF_BITBUF), 0);
    wr32(c, ctx.wrapping_add(HUFF_BYTE_COUNT), 0);

    call_full(c, HUFF_ANALYSIS, [ctx_full, 0x39, 0xf, 0, 0, 0, 0, 0])?;

    let in_len_after = sx(rd32(c, input.wrapping_add(4)));
    if len_full != in_len_after {
        let header = match mode_full {
            0 => 0x31fbu64,
            1 => 0x33fb,
            2 => 0x35fb,
            _ => 0,
        };
        call_full(
            c,
            HUFF_WRITEBITS,
            [ctx_full, output_full, header, 0x10, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            HUFF_WRITEBITS,
            [ctx_full, output_full, len_full, 0x18, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            HUFF_WRITEBITS,
            [ctx_full, output_full, in_len_after, 0x18, 0, 0, 0, 0],
        )?;
    } else {
        let header = match mode_full {
            0 => 0x30fbu64,
            1 => 0x32fb,
            2 => 0x34fb,
            _ => 0,
        };
        call_full(
            c,
            HUFF_WRITEBITS,
            [ctx_full, output_full, header, 0x10, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            HUFF_WRITEBITS,
            [ctx_full, output_full, in_len_after, 0x18, 0, 0, 0, 0],
        )?;
    }

    call_full(c, HUFF_PACK, [ctx_full, output_full, 0x39, 0, 0, 0, 0, 0])?;
    Ok(rd32(c, output.wrapping_add(4)))
}

// --- HUFF_encode (0x002ca100). -----------------------------------------------------------------

/// `int HUFF_encode(const void* src, int size, void* dst, int* opts)` (0x2ca100): allocate the
/// stream state, delta-encode into a scratch block for options 1 (once) and 2 (twice), encode
/// the block and free the scratch/state; returns the encoded length or 0 when the state
/// allocation fails.
pub fn huff_encode(
    c: &mut Cpu,
    src_full: u64,
    size_full: u64,
    dst_full: u64,
    opts_full: u64,
) -> R<u64> {
    with_frame(c, HUFF_ENCODE_FRAME, |c, base| {
        let mode: u64 = if opts_full != 0 {
            sx(rd32(c, opts_full as u32))
        } else {
            0
        };
        let state_full = call_full(
            c,
            MEM_ALLOC_NAMED,
            [0x31ec, 0x48_6600, 0x2000_0000, 0, 0, 0, 0, 0],
        )?;
        if state_full == 0 {
            return Ok(0);
        }
        let mut input_buf_full = src_full;
        let mut tmp_full: u64 = 0;
        if mode == 1 {
            tmp_full = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [size_full, 0x48_6618, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                HUFF_DELTA_ENCODE,
                [src_full, tmp_full, size_full, 0, 0, 0, 0, 0],
            )?;
            input_buf_full = tmp_full;
        } else if (mode as i64) < 2 {
            // Modes below 2 (and mode 0 without options) encode the input directly.
        } else if mode == 2 {
            tmp_full = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [size_full, 0x48_6618, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                HUFF_DELTA_ENCODE,
                [src_full, tmp_full, size_full, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                HUFF_DELTA_ENCODE,
                [tmp_full, tmp_full, size_full, 0, 0, 0, 0, 0],
            )?;
            input_buf_full = tmp_full;
        }
        let size_low = size_full as u32;
        c.sw(base, (input_buf_full as u32) as u64);
        c.sw(base.wrapping_add(0x4), size_low as u64);
        c.sw(base.wrapping_add(0x10), (dst_full as u32) as u64);
        c.sw(base.wrapping_add(0x14), size_low as u64);
        let sp_full = c.g[SP][0];
        let out_struct = sx(base.wrapping_add(0x10));
        let result = call_full(
            c,
            HUFF_ENCODE_BLOCK,
            [state_full, sp_full, out_struct, size_full, mode, 0, 0, 0],
        )?;
        if tmp_full != 0 {
            call_full(c, EA_MEM_FREE, [tmp_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        call_full(c, BUILTIN_DELETE, [state_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(result)
    })
}

// --- RefPack_GetUnpackedSize (0x003b49b0). ----------------------------------------------------

/// `int RefPack_GetUnpackedSize(const void* src)` (0x3b49b0): pass `src` unchanged to
/// `EAC_GetUnpackedSize` and return its answer.
pub fn refpack_get_unpacked_size(c: &mut Cpu, src_full: u64) -> R<u64> {
    call_full(c, EAC_GET_UNPACKED_SIZE, [src_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- RefPack_GetSizes (0x003b4d00). -----------------------------------------------------------

/// `int RefPack_GetSizes(unsigned char* p, int* outlen)` (0x3b4d00): sniff the RefPack header
/// (5-byte long form when the first byte is odd, else 3-byte short form), read the 24-bit
/// unpacked size, and when `outlen` is non-null walk the pack opcodes to the end marker
/// (`0xfc..0xff`) and store the packed byte count `q - p`.
pub fn refpack_get_sizes(c: &mut Cpu, p_full: u64, out_full: u64) -> u32 {
    let p = p_full as u32;
    let out = out_full as u32;
    if p_full == 0 {
        return 0;
    }
    let flags = c.lbu(p) as u32;
    let mut cursor = if (flags << 8) & 0x100 != 0 {
        p.wrapping_add(5)
    } else {
        p.wrapping_add(2)
    };
    let b0 = c.lbu(cursor) as u32;
    cursor = cursor.wrapping_add(1);
    let b1 = c.lbu(cursor) as u32;
    cursor = cursor.wrapping_add(1);
    let hi = b0.wrapping_shl(8).wrapping_add(b1);
    let b2 = c.lbu(cursor) as u32;
    cursor = cursor.wrapping_add(1);
    let n = hi.wrapping_shl(8).wrapping_add(b2);
    if out_full != 0 {
        loop {
            let command = c.lbu(cursor) as u32;
            cursor = cursor.wrapping_add(1);
            if command & 0x80 == 0 {
                cursor = cursor.wrapping_add(1);
                cursor = cursor.wrapping_add(command & 0x3);
                if event_due(c) {
                    deliver_event_here(c, REFPACK_SIZES_HEAD);
                }
                continue;
            }
            if command & 0x40 == 0 {
                let next = c.lbu(cursor) as u32;
                cursor = cursor.wrapping_add(2);
                cursor = cursor.wrapping_add(next >> 6);
                if event_due(c) {
                    deliver_event_here(c, REFPACK_SIZES_HEAD);
                }
                continue;
            }
            if command & 0x20 == 0 {
                cursor = cursor.wrapping_add(3);
                cursor = cursor.wrapping_add(command & 0x3);
                if event_due(c) {
                    deliver_event_here(c, REFPACK_SIZES_HEAD);
                }
                continue;
            }
            let literals = ((command & 0x1f) << 2) + 4;
            if literals < 0x71 {
                cursor = cursor.wrapping_add(literals);
                if event_due(c) {
                    deliver_event_here(c, REFPACK_SIZES_HEAD);
                }
                continue;
            }
            cursor = cursor.wrapping_add(command & 0x3);
            let packed_len = cursor.wrapping_sub(p);
            wr32(c, out, packed_len);
            break;
        }
    }
    n
}

// --- ExitThread (0x001001d0). -----------------------------------------------------------------

/// `void ExitThread(void)` (0x1001d0): the PS2 thread service is gone (threads are jobs); a
/// call halts with a diagnostic.
pub fn exit_thread(c: &mut Cpu) {
    (c.hooks.fatal)(
        c,
        0x0010_01d0,
        "ExitThread: the kernel has no threads (docs/plans/single-loop.md)",
    );
}

// --- DmacTable_AddHandler (0x00362058). -------------------------------------------------------

/// `void DmacTable_AddHandler(void* table, int ch, void* fn, void* data)` (0x362058): mask the
/// channel, register the handler through the machine hook, store its id in
/// `table->mDMACID[ch]` (`+0x40 + 4*ch`) and unmask the channel.
pub fn dmac_table_add_handler(
    c: &mut Cpu,
    table: u32,
    channel: u32,
    handler: u32,
    data: u32,
) -> u32 {
    let _ = (c.hooks.irq_enable)(c, true, channel, false);
    let id = (c.hooks.add_handler)(c, true, channel, handler, data);
    let slot = table
        .wrapping_add(0x40)
        .wrapping_add(channel.wrapping_shl(2));
    wr32(c, slot, id as u32);
    let enabled = (c.hooks.irq_enable)(c, true, channel, true);
    enabled as u32
}

// --- DmacTable_RemoveHandler (0x003620c8). ----------------------------------------------------

/// `void DmacTable_RemoveHandler(void* table, int ch)` (0x3620c8): mask the channel, replace
/// `table->mDMACID[ch]` with -1 and unregister the stored handler id through the machine hook.
pub fn dmac_table_remove_handler(c: &mut Cpu, table: u32, channel: u32) {
    let _ = (c.hooks.irq_enable)(c, true, channel, false);
    let slot = table
        .wrapping_add(0x40)
        .wrapping_add(channel.wrapping_shl(2));
    let old_id = rd32(c, slot);
    wr32(c, slot, 0xffff_ffff);
    (c.hooks.remove_handler)(c, true, old_id as i32);
}

// --- DmaChain_PatchRefTags (0x00372198). ------------------------------------------------------

/// `void DmaChain_PatchRefTags(void* buf, int addrA, int addrB, int addrC)` (0x372198): walk a
/// DMA tag chain, flattening it to `buf + 0x10`: CNT tags copy their data block, REF tags whose
/// address word matches A (the saved low 32 bits), B or C (whole 64-bit words) emit two
/// rewritten qwords (the C rewrite carrying `0x3000000005000001`), RET tags copy the remaining
/// `(qwc + 1)` qwords and finish; the chain head's qword gets its count low 16 bits replaced.
pub fn dma_chain_patch_ref_tags(
    c: &mut Cpu,
    buf: u32,
    addr_a: u32,
    addr_b: u64,
    addr_c: u64,
) -> R<()> {
    let mut tag = c.ld(buf);
    let mut dst = buf.wrapping_add(0x10);
    let mut src = buf;
    let mut count = 0u32;
    let a_lane = sx(addr_a);
    loop {
        let id = ((tag >> 28) & 7) as u32;
        let qwc = (tag & 0xffff) as u32;
        let tag_addr = ((tag as i64) >> 32) as u64;
        let mut done = false;
        match id {
            1 => {
                // CNT: copy qwc * 16 bytes.
                let size = qwc.wrapping_shl(4);
                src = src.wrapping_add(0x10);
                let old_dst = dst;
                gcall(c, MEM_COPY, [old_dst, src, size])?;
                count = count.wrapping_add(qwc);
                dst = dst.wrapping_add(size);
                src = src.wrapping_add(size);
            }
            3 => {
                // REF: rewrite the reference against the three addresses.
                if tag_addr == a_lane {
                    c.sd(dst, 0);
                    count = count.wrapping_add(1);
                    dst = dst.wrapping_add(8);
                    src = src.wrapping_add(0x10);
                    c.sd(dst, 0);
                    dst = dst.wrapping_add(8);
                } else if tag_addr == addr_b {
                    c.sd(dst, 0);
                    count = count.wrapping_add(1);
                    dst = dst.wrapping_add(8);
                    src = src.wrapping_add(0x10);
                    c.sd(dst, 0);
                    dst = dst.wrapping_add(8);
                } else if tag_addr == addr_c {
                    c.sd(dst, 0x3000_0000_0500_0001);
                    count = count.wrapping_add(1);
                    src = src.wrapping_add(0x10);
                    dst = dst.wrapping_add(8);
                    c.sd(dst, 0);
                    dst = dst.wrapping_add(8);
                } else {
                    (c.hooks.fatal)(
                        c,
                        0x0037_2198,
                        "DmaChain_PatchRefTags: REF tag matches no address (the old body loops forever)",
                    );
                    return Ok(());
                }
            }
            6 => {
                // RET: copy (qwc + 1) qwords and finish.
                let size = qwc.wrapping_add(1).wrapping_shl(4);
                gcall(c, MEM_COPY, [dst, src, size])?;
                src = src.wrapping_add(0x10);
                let rest = qwc.wrapping_shl(4);
                dst = dst.wrapping_add(0x10).wrapping_add(rest);
                src = src.wrapping_add(rest);
                done = true;
            }
            _ => {
                (c.hooks.fatal)(
                    c,
                    0x0037_2198,
                    "DmaChain_PatchRefTags: unknown DMA tag id (the old body loops forever)",
                );
                return Ok(());
            }
        }
        if done {
            let head = c.ld(buf);
            let rewritten = (head & 0x0000_0000_ffff_0000u64) | ((count as u64) & 0xffff);
            c.sd(buf, rewritten);
            break;
        }
        tag = c.ld(src);
        if event_due(c) {
            deliver_event_here(c, DMA_CHAIN_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_huff_pack(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = huff_pack(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_huff_encode_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ctx = arg64(c, 0);
    let input = arg64(c, 1);
    let output = arg64(c, 2);
    let len = arg64(c, 3);
    let mode = arg64(c, 4);
    if let Ok(v) = huff_encode_block(c, ctx, input, output, len, mode) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_huff_encode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = huff_encode(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_refpack_get_unpacked_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = refpack_get_unpacked_size(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_refpack_get_sizes(c: &mut Cpu) {
    let v = refpack_get_sizes(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_exit_thread(c: &mut Cpu) {
    exit_thread(c);
}

fn a_dmac_table_add_handler(c: &mut Cpu) {
    let r = dmac_table_add_handler(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, r);
    ret(c);
}

fn a_dmac_table_remove_handler(c: &mut Cpu) {
    dmac_table_remove_handler(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dma_chain_patch_ref_tags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dma_chain_patch_ref_tags(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_9a48, a_huff_pack, "HUFF_pack"),
    (0x002c_9f60, a_huff_encode_block, "HUFF_EncodeBlock"),
    (0x002c_a100, a_huff_encode, "HUFF_encode"),
    (
        0x003b_49b0,
        a_refpack_get_unpacked_size,
        "RefPack_GetUnpackedSize",
    ),
    (0x003b_4d00, a_refpack_get_sizes, "RefPack_GetSizes"),
    (0x0010_01d0, a_exit_thread, "ExitThread"),
    (
        0x0036_2058,
        a_dmac_table_add_handler,
        "DmacTable_AddHandler",
    ),
    (
        0x0036_20c8,
        a_dmac_table_remove_handler,
        "DmacTable_RemoveHandler",
    ),
    (
        0x0037_2198,
        a_dma_chain_patch_ref_tags,
        "DmaChain_PatchRefTags",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_16`).
    const GATE: u32 = DATA + 0x4a00;
    const MAGIC: u32 = 0x5e32_0031;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;

    // Fixture control words and journals (below the per-test data at FIX + 0x1000).
    const CFG_ALLOC: u32 = FIX + 0x10;
    const CFG_NEW: u32 = FIX + 0x18;
    const CFG_EB_RET: u32 = FIX + 0x20;
    const CFG_EAC_RET: u32 = FIX + 0x28;
    const CFG_NEW_N: u32 = FIX + 0x30;
    const CFG_DELTA_N: u32 = FIX + 0x34;
    const CFG_WB_N: u32 = FIX + 0x38;
    const CFG_WRITENUM_N: u32 = FIX + 0x3c;
    const CFG_WRITECODE_N: u32 = FIX + 0x40;
    const CFG_J_ALLOC: u32 = FIX + 0x100;
    const CFG_J_NEW: u32 = FIX + 0x140;
    const CFG_J_FREE: u32 = FIX + 0x180;
    const CFG_J_DELETE: u32 = FIX + 0x190;
    const CFG_J_EB: u32 = FIX + 0x1c0;
    const CFG_J_STRUCT: u32 = FIX + 0x200;
    const CFG_J_EAC: u32 = FIX + 0x220;
    const CFG_J_DELTA: u32 = FIX + 0x240;
    const CFG_J_WB: u32 = FIX + 0x700;
    const CFG_J_WRITENUM: u32 = FIX + 0xb00;
    const CFG_J_WRITECODE: u32 = FIX + 0xf00;

    // Huffman pack fixture regions.
    const TP_S: u32 = FIX + 0x4000;
    const TP_IN: u32 = FIX + 0x8000;
    const TP_OUT: u32 = FIX + 0x9000;
    const TP_BUF: u32 = FIX + 0x9100;
    const TP_NUM_CODE: u32 = FIX + 0x4000 + 0x1134;

    // Huffman encode-block / encode fixture regions.
    const HE_S: u32 = FIX + 0x4000;
    const HE_SRC: u32 = FIX + 0x8000;
    const HE_IN: u32 = FIX + 0x9000;
    const HE_OUT: u32 = FIX + 0x9010;
    const HE_DST: u32 = FIX + 0xa000;
    const EN_OPTS: u32 = FIX + 0xa020;

    // RefPack fixture regions.
    const RP_HEAD: u32 = FIX + 0x5000;
    const RP_OUT: u32 = FIX + 0x5200;

    // DMAC / DMA-chain fixture regions.
    const DMAC_TABLE: u32 = FIX + 0x5000;
    const CHAIN: u32 = FIX + 0x6000;

    const ENTRY_HUFF_PACK: u32 = 0x002c_9a48;
    const ENTRY_HUFF_ENCODE_BLOCK: u32 = 0x002c_9f60;
    const ENTRY_HUFF_ENCODE: u32 = 0x002c_a100;
    const ENTRY_REFPACK_UNPACKED: u32 = 0x003b_49b0;
    const ENTRY_REFPACK_SIZES: u32 = 0x003b_4d00;
    const ENTRY_EXIT_THREAD: u32 = 0x0010_01d0;
    const ENTRY_DMAC_ADD: u32 = 0x0036_2058;
    const ENTRY_DMAC_REMOVE: u32 = 0x0036_20c8;
    const ENTRY_DMA_CHAIN: u32 = 0x0037_2198;

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn note(c: &mut Cpu, at: u32, words: &[u64]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *w);
        }
    }

    fn push(c: &mut Cpu, count: u32, base: u32, words: &[u64]) {
        let n = c.bus.read32(count);
        if n < 16 {
            note(c, base + n * 64, words);
            c.bus.write32(count, n + 1);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_writebits s09 OVERRIDE_002C8600 f_002c8600__generated |c| {
            let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
            push(c, CFG_WB_N, CFG_J_WB, &regs);
            answer(c, 0);
        };
        fake_writenum s09 OVERRIDE_002C8A78 f_002c8a78__generated |c| {
            let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
            push(c, CFG_WRITENUM_N, CFG_J_WRITENUM, &regs);
            answer(c, 0);
        };
        fake_writecode s09 OVERRIDE_002C8CA8 f_002c8ca8__generated |c| {
            let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
            push(c, CFG_WRITECODE_N, CFG_J_WRITECODE, &regs);
            answer(c, 0);
        };
        fake_init_num_tables s09 OVERRIDE_002C8CF8 f_002c8cf8__generated |c| {
            answer(c, 0);
        };
        fake_analysis s09 OVERRIDE_002C8E48 f_002c8e48__generated |c| {
            answer(c, 0);
        };
        fake_pack s09 OVERRIDE_002C9A48 f_002c9a48__generated |c| {
            answer(c, 0);
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
            note(c, CFG_J_ALLOC, &regs);
            let v = c.bus.read64(CFG_ALLOC);
            answer(c, v);
        };
        fake_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let n = c.bus.read32(CFG_NEW_N);
            if n < 16 {
                let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
                note(c, CFG_J_NEW + n * 64, &regs);
                c.bus.write32(CFG_NEW_N, n + 1);
            }
            let v = c.bus.read64(CFG_NEW);
            answer(c, v);
        };
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            let a0 = c.g[A0][0];
            note(c, CFG_J_FREE, &[a0]);
            answer(c, 0);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let a0 = c.g[A0][0];
            note(c, CFG_J_DELETE, &[a0]);
            answer(c, 0);
        };
        fake_delta_encode s09 OVERRIDE_002C85C0 f_002c85c0__generated |c| {
            let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
            push(c, CFG_DELTA_N, CFG_J_DELTA, &regs);
            answer(c, 0);
        };
        fake_encode_block s09 OVERRIDE_002C9F60 f_002c9f60__generated |c| {
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let w0 = c.lw(a1);
            let w1 = c.lw(a1.wrapping_add(4));
            let w2 = c.lw(a2);
            let w3 = c.lw(a2.wrapping_add(4));
            note(c, CFG_J_STRUCT, &[w0, w1, w2, w3]);
            let regs = [
                c.g[A0][0],
                c.g[A1][0],
                c.g[A2][0],
                c.g[A3][0],
                c.g[T0][0],
            ];
            note(c, CFG_J_EB, &regs);
            let v = c.bus.read64(CFG_EB_RET);
            answer(c, v);
        };
        fake_eac_get_unpacked_size s13 OVERRIDE_003B4818 f_003b4818__generated |c| {
            let a0 = c.g[A0][0];
            note(c, CFG_J_EAC, &[a0]);
            let v = c.bus.read64(CFG_EAC_RET);
            answer(c, v);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        r
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- HUFF_pack. ---------------------------------------------------------------------------
    // Branches reached by the fixture: empty and non-empty number lists, empty and multi-entry
    // order lists (forward wrap over zero/nonzero qleapcode), raw and packed modes 1..4, an
    // empty input range, literal/delta/repeat-tail choices, repeat runs bounded by the buffer
    // and by the 30000-byte window, level cost and level code loops at modes 2..4, delta index
    // rising and falling, and both literal and delta tails. Cost-equality edges are seeds
    // 144..151 (mapped to 0..7). Not reached: event back-edge unwinds (no cycles charged) and a
    // mode whose level cost needs zero iterations.

    fn huff_pack_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put32(c, CFG_WB_N, 0);
        put32(c, CFG_WRITENUM_N, 0);
        put32(c, CFG_WRITECODE_N, 0);
        for i in 0..0x80u32 {
            put32(c, TP_S + HUFF_CODE_LEN + i * 4, i);
            put32(c, TP_S + HUFF_CODE + i * 4, 1 + (i % 5));
            put32(c, TP_S + HUFF_PRESENT_COUNT + i * 4, 0);
        }
        for i in 0..0x100u32 {
            put32(c, TP_S + HUFF_NUM_BITS + i * 4, 1);
        }
        for i in 0..0x40u32 {
            put32(c, TP_NUM_CODE + i * 4, 0);
        }
        for i in 0..32u32 {
            put32(c, TP_S + HUFF_MASKS + i * 4, 0xffff_ffff);
        }
        let edge = seed.checked_sub(144);
        let sc = match edge {
            Some(0 | 1 | 7) => 2,
            Some(2..=4) => 1,
            Some(5) => 4,
            Some(_) => 3,
            None => seed % 8,
        };
        let d = if edge.is_some() { 0 } else { seed / 8 % 4 };
        let window = edge == Some(6) || (edge.is_none() && seed / 32 % 2 != 0);
        let (mode, cur, n_nums, n_orders, lit) = match sc {
            0 => (1, 0, 0, 0, 1),
            1 => (1, 1, 1, 1, 1),
            2 => (2, 2, 2, 2, 1),
            3 => (1, 0x40, 0, 0, 1),
            4 => (0, 0, 0, 0, 0),
            5 => (1, 0, 2, 2, 1),
            6 => (3, 1, 0, 0, 1),
            _ => (4, 0, 0, 0, 1),
        };
        put32(c, TP_S + HUFF_NUM_COUNT, n_nums);
        put32(c, TP_S + HUFF_ORDER_COUNT, n_orders);
        put32(c, TP_S + HUFF_MODE, mode);
        put32(c, TP_S + HUFF_CUR, cur);
        put32(c, TP_S + HUFF_LIT_SEL, lit);
        put32(c, TP_S + HUFF_DELTA_BASE, 0);
        put32(c, TP_S + HUFF_DELTA_MAX, 16);
        put32(
            c,
            TP_S + HUFF_DELTA_MIN,
            if window { -16i32 as u32 } else { 17 },
        );
        put32(c, TP_S + HUFF_BITCOUNT, 0);
        put32(c, TP_S + HUFF_BITBUF, 0);
        put32(c, TP_S + HUFF_BYTE_COUNT, 0);
        c.bus.write16(TP_S + 0x2dae, 0x5a5a);
        let nums: &[u32] = match sc {
            1 => &[5],
            2 => &[5, 0x150],
            5 => &[0x10 + d, 5],
            _ => &[],
        };
        for (i, &n) in nums.iter().enumerate() {
            put32(c, TP_S + HUFF_NUM_LIST + i as u32 * 4, n);
        }
        let orders: &[u32] = match sc {
            1 => &[0x10],
            2 => &[0x20, 0x05 + d],
            5 => &[0x30, 0x07 + d],
            _ => &[],
        };
        for (i, &o) in orders.iter().enumerate() {
            put32(c, TP_S + HUFF_ORDER_TAB + i as u32 * 4, o);
        }
        match sc {
            1 => put32(c, TP_S + HUFF_PRESENT_COUNT + 4, 7),
            2 => {
                put32(c, TP_S + HUFF_PRESENT_COUNT + 8, 3);
                put32(c, TP_S + HUFF_PRESENT_COUNT + 12, 5);
            }
            6 => {
                put32(c, TP_S + HUFF_PRESENT_COUNT + 8, 3);
                put32(c, TP_S + HUFF_PRESENT_COUNT + 12, 5);
            }
            7 => {
                for i in 1..4u32 {
                    put32(c, TP_S + HUFF_PRESENT_COUNT + i * 4, i);
                }
            }
            _ => {}
        }
        let long_run: Vec<u8> = [0x41; 253].into_iter().chain([0x42]).collect();
        let input: &[u8] = match edge {
            Some(0) => &[3, 3, 3, 4, 4, 4, 4, 0x40],
            Some(1) => {
                put32(c, TP_S + HUFF_PRESENT_COUNT + 12, 0);
                &[7, 7, 0x40]
            }
            Some(2) => &[3, 3, 3, 0x42],
            Some(3) => {
                put32(c, TP_S + HUFF_NUM_BITS + 8, 31);
                &[0x20, 0x20, 0x20, 0x42]
            }
            Some(4) => &long_run,
            Some(5) => {
                put32(c, TP_S + HUFF_CODE_LEN + 0x42 * 4, 0x3e80);
                &[0x42, 0x42, 0x42, 0x43]
            }
            Some(6) => {
                put32(c, TP_S + HUFF_DELTA_BASE, 0x41);
                &[0x40, 0x41, 0x51, 0x41]
            }
            Some(_) => {
                put32(c, TP_S + HUFF_NUM_BITS + 12, 2);
                &[0x10, 0x10, 0x10, 0x10, 0x40]
            }
            None => &[],
        };
        let input: &[u8] = if edge.is_some() {
            input
        } else {
            match sc {
                1 => &[0x41, 0x41, 0x42],
                2 => &[0x40, 0x40, 0x40, 0x40 + d as u8],
                3 => &[0x40, 0x41 + d as u8],
                4 => &[0x42, 0x42],
                5 => &[0x43, 0x43, 0x43, 0x44 + d as u8],
                6 => &[0x45, 0x45, 0x45, 0x45, 0x45, 0x46 + d as u8, 0x44],
                7 => &[0x47, 0x47, 0x47, 0x47, 0x47, 0x47, 0x47, 0x48 + d as u8],
                _ => &[],
            }
        };
        for i in 0..8u32 {
            c.bus.write8(TP_IN + i, 0xa5);
        }
        for (i, &b) in input.iter().enumerate() {
            c.bus.write8(TP_IN + i as u32, b);
        }
        put32(c, TP_S + HUFF_IN_PTR, TP_IN);
        put32(c, TP_S + HUFF_IN_END, TP_IN + input.len() as u32);
        put32(c, TP_OUT, TP_BUF);
        put32(c, TP_OUT + 4, 0);
        for i in 0..64u32 {
            c.bus.write8(TP_BUF + i, 0xa5);
        }
        let _ = r.next_u32();
        c.g[A0][0] = sx(TP_S);
        c.g[A1][0] = sx(TP_OUT);
        if seed % 19 == 0 {
            c.g[A0][0] |= 1u64 << 40;
            c.g[A1][0] |= 1u64 << 40;
        }
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.pc = ENTRY_HUFF_PACK;
    }

    fn old_huff_pack(c: &mut Cpu) {
        ssx3_ee::s09::f_002c9a48__generated(c);
    }

    fn new_huff_pack(c: &mut Cpu) {
        a_huff_pack(c);
    }

    #[test]
    fn huff_pack_boundary() {
        fakes::boundary(old_huff_pack, new_huff_pack, 72, &|c, seed| {
            let fixture_seed = if seed < 8 { 144 + seed } else { seed - 8 };
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_HUFF_PACK as u64, 0);
            huff_pack_fixture(c, &mut r, fixture_seed);
        });
    }

    // --- HUFF_EncodeBlock. --------------------------------------------------------------------
    // Branches reached by the fixture: mode 0..5 plus a noncanonical mode (whole 64-bit mode
    // comparison), equal and unequal input/block lengths, a noncanonical length, every mask-table
    // entry written, and noncanonical context/output pointers. Not reached: due-event back edges.

    fn huff_encode_block_fixture(c: &mut Cpu, seed: u32) {
        for i in 0..(0x2e00u32 / 4) {
            put32(c, HE_S + i * 4, 0xa5a5_a5a5);
        }
        arm(c);
        put32(c, CFG_WB_N, 0);
        put32(c, CFG_WRITENUM_N, 0);
        put32(c, CFG_WRITECODE_N, 0);
        let len_low = [0u32, 1, 8][(seed % 3) as usize];
        let in_len = if (seed / 3) % 2 == 0 {
            len_low
        } else {
            len_low + 1
        };
        let len_full = if seed % 5 == 0 {
            (1u64 << 40) | len_low as u64
        } else {
            len_low as u64
        };
        let modes = [
            0u64,
            1,
            2,
            3,
            4,
            5,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
        ];
        let mode_full = modes[((seed / 6) % 8) as usize];
        put32(c, HE_SRC, 0x81a2b3c4);
        put32(c, HE_SRC + 4, 0x5c6d7e8f);
        put32(c, HE_IN, HE_SRC);
        put32(c, HE_IN + 4, in_len);
        put32(c, HE_OUT, HE_DST);
        put32(c, HE_OUT + 4, 0x5a5a_5a5a);
        let ctx_full = if seed % 13 == 0 {
            (1u64 << 48) | HE_S as u64
        } else {
            HE_S as u64
        };
        let output_full = if seed % 17 == 0 {
            (1u64 << 44) | HE_OUT as u64
        } else {
            HE_OUT as u64
        };
        c.g[A0][0] = ctx_full;
        c.g[A1][0] = HE_IN as u64;
        c.g[A2][0] = output_full;
        c.g[A3][0] = len_full;
        c.g[T0][0] = mode_full;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.pc = ENTRY_HUFF_ENCODE_BLOCK;
    }

    fn old_huff_encode_block(c: &mut Cpu) {
        ssx3_ee::s09::f_002c9f60__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_huff_encode_block(c: &mut Cpu) {
        a_huff_encode_block(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn huff_encode_block_boundary() {
        fakes::boundary(
            old_huff_encode_block,
            new_huff_encode_block,
            48,
            &|c, seed| {
                let _r = prepare(c, seed, ENTRY_HUFF_ENCODE_BLOCK);
                huff_encode_block_fixture(c, seed);
            },
        );
    }

    // --- HUFF_encode. -------------------------------------------------------------------------
    // Branches reached by the fixture: null/zero/nonzero/3/4/-1 options, modes 0/1/2 direct and
    // delta paths, state-allocation failure, scratch-allocation failure, live scratch free,
    // sizes 0/1/8/16 (some with noncanonical high words), a noncanonical source pointer and a
    // noncanonical state return. Not reached: none (all paths terminate through the fakes).

    fn huff_encode_fixture(c: &mut Cpu, seed: u32) {
        arm(c);
        put32(c, CFG_NEW_N, 0);
        put32(c, CFG_DELTA_N, 0);
        put32(c, CFG_WB_N, 0);
        let mode_case = seed % 6;
        let alloc_case = (seed / 6) % 3;
        let size_idx = (seed / 18) % 4;
        let size_low = [0u32, 1, 8, 16][size_idx as usize];
        let size_full = if seed % 5 == 0 {
            (1u64 << 40) | size_low as u64
        } else {
            size_low as u64
        };
        let state_val = if seed % 4 == 0 {
            (1u64 << 40) | (FIX + 0x3000) as u64
        } else {
            (FIX + 0x3000) as u64
        };
        let tmp_val = if seed % 4 == 1 {
            (1u64 << 41) | (FIX + 0x3800) as u64
        } else {
            (FIX + 0x3800) as u64
        };
        let eb_ret = ((seed as u64) << 32) | (0x1000 + seed as u64);
        c.bus
            .write64(CFG_ALLOC, if alloc_case == 0 { 0 } else { state_val });
        c.bus
            .write64(CFG_NEW, if alloc_case == 1 { 0 } else { tmp_val });
        c.bus.write64(CFG_EB_RET, eb_ret);
        let opts_word = match mode_case {
            0 => None,
            1 => Some(0u32),
            2 => Some(1),
            3 => Some(2),
            4 => Some(3),
            _ => Some(u32::MAX),
        };
        if let Some(m) = opts_word {
            put32(c, EN_OPTS, m);
        }
        let opts_full = match opts_word {
            None => 0,
            Some(_) if seed % 11 == 0 => (1u64 << 40) | EN_OPTS as u64,
            Some(_) => EN_OPTS as u64,
        };
        let src_full = if seed % 7 == 0 {
            (1u64 << 32) | HE_SRC as u64
        } else {
            HE_SRC as u64
        };
        c.g[A0][0] = src_full;
        c.g[A1][0] = size_full;
        c.g[A2][0] = HE_DST as u64;
        c.g[A3][0] = opts_full;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.pc = ENTRY_HUFF_ENCODE;
    }

    fn old_huff_encode(c: &mut Cpu) {
        ssx3_ee::s09::f_002ca100__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_huff_encode(c: &mut Cpu) {
        a_huff_encode(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn huff_encode_boundary() {
        fakes::boundary(old_huff_encode, new_huff_encode, 72, &|c, seed| {
            prepare(c, seed, ENTRY_HUFF_ENCODE);
            huff_encode_fixture(c, seed);
        });
    }

    // --- RefPack_GetUnpackedSize. -------------------------------------------------------------
    // Branches reached: the single call path with a canonical and a noncanonical source pointer
    // and varied whole 64-bit callee answers (the old body forwards the argument and answer
    // unchanged). No branch in the function itself.

    fn refpack_unpacked_fixture(c: &mut Cpu, seed: u32) {
        arm(c);
        put32(c, FIX + 0x5000, 0x30fbfb90);
        let src_full = if seed % 2 == 0 {
            (FIX + 0x5000) as u64
        } else {
            (1u64 << 40) | (FIX + 0x5000) as u64
        };
        let ret = if seed % 3 == 0 {
            (0x1234_5678u64 << 32) | 0x9abc_def0
        } else {
            0x123456
        };
        c.bus.write64(CFG_EAC_RET, ret);
        c.g[A0][0] = src_full;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.pc = ENTRY_REFPACK_UNPACKED;
    }

    fn old_refpack_unpacked(c: &mut Cpu) {
        ssx3_ee::s13::f_003b49b0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_refpack_unpacked(c: &mut Cpu) {
        a_refpack_get_unpacked_size(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn refpack_get_unpacked_size_boundary() {
        fakes::boundary(
            old_refpack_unpacked,
            new_refpack_unpacked,
            16,
            &|c, seed| {
                prepare(c, seed, ENTRY_REFPACK_UNPACKED);
                refpack_unpacked_fixture(c, seed);
            },
        );
    }

    // --- RefPack_GetSizes. --------------------------------------------------------------------
    // Branches reached: null pointer; both header forms; null out pointer; lone end marker and
    // every opcode class (2-byte, 3-byte, 4-byte, literal run, end) in two orders; noncanonical
    // high halves of both pointer arguments. No calls; the walk loop's back edge is the only
    // loop branch.

    #[derive(Clone, Copy)]
    enum RpOp {
        Copy2(u8),
        Copy3(u8, u8),
        Copy4(u8),
        Literals(u8),
        End(u8),
    }

    fn rp_ops(c: &mut Cpu, mut q: u32, ops: &[RpOp]) -> u32 {
        let mut put = |q: &mut u32, b: u8| {
            c.bus.write8(*q, b);
            *q += 1;
        };
        for &op in ops {
            let (cmd, b1, skip) = match op {
                RpOp::Copy2(k) => (k, None, 1 + (k & 3) as u32),
                RpOp::Copy3(k, b) => (k, Some(b), 1 + (b >> 6) as u32),
                RpOp::Copy4(k) => (k, None, 3 + (k & 3) as u32),
                RpOp::Literals(k) => (k, None, 4 + 4 * (k & 0x1f) as u32),
                RpOp::End(k) => (k, None, (k & 3) as u32),
            };
            put(&mut q, cmd);
            if let Some(b) = b1 {
                put(&mut q, b);
            }
            for _ in 0..skip {
                put(&mut q, 0xa5);
            }
        }
        q
    }

    const RP_EVERY: [RpOp; 5] = [
        RpOp::Copy2(0x03),
        RpOp::Copy3(0x80, 0xc7),
        RpOp::Copy4(0xc2),
        RpOp::Literals(0xe3),
        RpOp::End(0xfe),
    ];

    const RP_OTHER: [RpOp; 6] = [
        RpOp::Literals(0xe0),
        RpOp::Copy4(0xdf),
        RpOp::Copy3(0xbf, 0x41),
        RpOp::Copy2(0x7c),
        RpOp::Copy2(0x01),
        RpOp::End(0xfd),
    ];

    fn rp_header(c: &mut Cpu, long: bool, ops: &[RpOp]) {
        c.bus.write8(RP_HEAD, if long { 0x91 } else { 0x10 });
        c.bus.write8(RP_HEAD + 1, 0xfb);
        let at = RP_HEAD + if long { 5 } else { 2 };
        for (i, b) in [0x9au8, 0xbc, 0xde].into_iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        rp_ops(c, at + 3, ops);
    }

    fn refpack_sizes_fixture(c: &mut Cpu, seed: u32) {
        put32(c, RP_OUT, 0xa5a5_a5a5);
        let p = (FIX + 0x5000) as u64;
        let out = RP_OUT as u64;
        let mut p_full = p;
        let mut out_full = out;
        match seed % 6 {
            0 => p_full = 0,
            1 | 2 => {
                rp_header(c, seed % 6 == 2, &[RpOp::End(0xff)]);
                out_full = 0;
            }
            3 => rp_header(c, false, &[RpOp::End(0xfc)]),
            4 => rp_header(c, false, &RP_EVERY),
            _ => rp_header(c, true, &RP_OTHER),
        }
        if seed % 5 == 4 && p_full != 0 {
            p_full |= 1u64 << 40;
        }
        if seed % 7 == 3 && out_full != 0 {
            out_full |= 0xffff_0000_0000_0000;
        }
        c.g[A0][0] = p_full;
        c.g[A1][0] = out_full;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.pc = ENTRY_REFPACK_SIZES;
    }

    fn old_refpack_sizes(c: &mut Cpu) {
        ssx3_ee::s13::f_003b4d00__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_refpack_sizes(c: &mut Cpu) {
        a_refpack_get_sizes(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn refpack_get_sizes_boundary() {
        fakes::boundary_mapped(
            old_refpack_sizes,
            new_refpack_sizes,
            18,
            &|c, seed| {
                prepare(c, seed, ENTRY_REFPACK_SIZES);
                refpack_sizes_fixture(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ExitThread. --------------------------------------------------------------------------
    // The old twin's syscall returns to the next instruction in the test machine; in the game
    // it never returns (the fallthrough into frame_dummy is unreachable). The fixture models
    // the non-returning syscall by unwinding at the trap, so the old body returns immediately;
    // the typed body halts with the removed-thread-service diagnostic (there too the fixture
    // unwinds). Branches reached: the single halt path; not reached: the unreachable frame_dummy
    // tail.

    fn old_exit_thread(c: &mut Cpu) {
        ssx3_ee::s00::f_001001d0__generated(c);
    }

    fn new_exit_thread(c: &mut Cpu) {
        a_exit_thread(c);
    }

    #[test]
    fn exit_thread_boundary() {
        FATAL.with(|f| f.set(0));
        fakes::boundary_mapped(
            old_exit_thread,
            new_exit_thread,
            8,
            &|c, seed| {
                prepare(c, seed, ENTRY_EXIT_THREAD);
                c.hooks.fatal = |c, pc, what| {
                    rec_fatal(c, pc, what);
                    c.pc = 0xdead_0000;
                };
                c.hooks.syscall = |c: &mut Cpu, _at: u32| {
                    c.pc = 0xdead_0000;
                };
            },
            fakes::kernel_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // --- DMAC table handlers. -----------------------------------------------------------------
    // The old bodies make the wrapper/syscall calls; the map below drops the wrapper entries
    // and maps the syscall instructions to the host hooks (kernel_map), so both sides record
    // the same IRQ-enable / add-handler / remove-handler calls. Branches reached: add and
    // remove over channels 0..3 with varied old ids (including -1); EIE clear so the guarded
    // wrappers skip DIntr/EIntr; the stored id is compared in RAM.

    fn dmac_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0042_4950 | 0x0042_49b8 | 0x0042_3b10 | 0x0042_3b00 | 0x0042_3ab0 | 0x0042_3ad0
            | 0x0042_c078 | 0x0042_c0c0 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn dmac_add_fixture(c: &mut Cpu, seed: u32) {
        let channel = seed % 4;
        for i in 0..0x100u32 {
            c.bus.write8(DMAC_TABLE + i, 0x61 + (i % 26) as u8);
        }
        c.g[A0][0] = DMAC_TABLE as u64;
        c.g[A1][0] = channel as u64;
        c.g[A2][0] = 0x1111_0000u64 + seed as u64;
        c.g[A3][0] = 0x2222_0000u64 + seed as u64;
        c.pc = ENTRY_DMAC_ADD;
    }

    fn old_dmac_add(c: &mut Cpu) {
        ssx3_ee::s12::f_00362058__generated(c);
    }

    fn new_dmac_add(c: &mut Cpu) {
        a_dmac_table_add_handler(c);
    }

    #[test]
    fn dmac_table_add_handler_boundary() {
        fakes::boundary_mapped(
            old_dmac_add,
            new_dmac_add,
            16,
            &|c, seed| {
                prepare(c, seed, ENTRY_DMAC_ADD);
                c.cop0[12] = 0;
                dmac_add_fixture(c, seed);
            },
            dmac_map,
            &[],
        );
    }

    fn dmac_remove_fixture(c: &mut Cpu, seed: u32) {
        let channel = seed % 4;
        for i in 0..0x100u32 {
            c.bus.write8(DMAC_TABLE + i, 0x61 + (i % 26) as u8);
        }
        let slot = DMAC_TABLE + 0x40 + 4 * channel;
        let old_id = match seed % 4 {
            0 => 0,
            1 => 0x1234_0000 + seed,
            2 => 0xffff_ffff,
            _ => 0x8000_0000 | seed,
        };
        put32(c, slot, old_id);
        c.g[A0][0] = DMAC_TABLE as u64;
        c.g[A1][0] = channel as u64;
        c.pc = ENTRY_DMAC_REMOVE;
    }

    fn old_dmac_remove(c: &mut Cpu) {
        ssx3_ee::s12::f_003620c8__generated(c);
    }

    fn new_dmac_remove(c: &mut Cpu) {
        a_dmac_table_remove_handler(c);
    }

    #[test]
    fn dmac_table_remove_handler_boundary() {
        fakes::boundary_mapped(
            old_dmac_remove,
            new_dmac_remove,
            16,
            &|c, seed| {
                prepare(c, seed, ENTRY_DMAC_REMOVE);
                c.cop0[12] = 0;
                dmac_remove_fixture(c, seed);
            },
            dmac_map,
            &[],
        );
    }

    // --- DmaChain_PatchRefTags. ---------------------------------------------------------------
    // Branches reached: CNT copy (qwc > 0 and qwc 0), RET copy with zero/nonzero low word, REF
    // matching A (with noncanonical high incoming A1), B and C, a multi-entry chain with CNT,
    // REF and RET, and the final head count rewrite. Not reached: an unmatched REF/tag id or
    // unknown id, because the old body loops forever on those (the typed body halts instead).

    const PATCH_ROWS: [(&[(u32, u64)], [u64; 3]); 8] = [
        (
            &[(0, 0x0000_1234_1000_0002), (0x30, 0x6000_0000)],
            [0, 0, 0],
        ),
        (&[(0, 0x6000_0000)], [0, 0, 0]),
        (
            &[
                (0, 0x1000_0000),
                (0x10, 0x0000_4242_3000_0000),
                (0x20, 0x6000_0000),
            ],
            [0x4242, 0, 0],
        ),
        (
            &[
                (0, 0x1000_0000),
                (0x10, 0x8000_4242_3000_0000),
                (0x20, 0x6000_0000),
            ],
            [0, 0xffff_ffff_8000_4242, 0],
        ),
        (
            &[
                (0, 0x1000_0000),
                (0x10, 0x0000_4242_3000_0000),
                (0x20, 0x6000_0000),
            ],
            [0, 0, 0x0000_0000_0000_4242],
        ),
        (
            &[
                (0, 0x1000_0003),
                (0x40, 0x0000_4242_3000_0000),
                (0x50, 0x1000_0001),
                (0x70, 0x0000_3333_3000_0000),
                (0x80, 0x6000_0002),
            ],
            [0x4242, 0, 0x3333],
        ),
        (&[(0, 0x1000_0000), (0x10, 0x6000_0001)], [0, 0, 0]),
        (
            &[
                (0, 0x1000_0000),
                (0x10, 0xffff_4242_3000_0000),
                (0x20, 0x6000_0000),
            ],
            [0x0000_0001_ffff_4242, 0, 0],
        ),
    ];

    fn patch_fixture(c: &mut Cpu, seed: u32) {
        elf_image(c);
        for i in 0..0x40u32 {
            put32(c, CHAIN + 4 * i, 0x5a5a_0000 + 4 * i);
        }
        let (tags, args) = PATCH_ROWS[(seed as usize) % PATCH_ROWS.len()];
        for &(off, tag) in tags {
            c.bus.write64(CHAIN + off, tag);
        }
        c.g[A0][0] = CHAIN as u64;
        c.g[A1][0] = args[0];
        c.g[A2][0] = args[1];
        c.g[A3][0] = args[2];
        c.pc = ENTRY_DMA_CHAIN;
    }

    fn old_dma_chain(c: &mut Cpu) {
        ssx3_ee::s12::f_00372198__generated(c);
    }

    fn new_dma_chain(c: &mut Cpu) {
        a_dma_chain_patch_ref_tags(c);
    }

    #[test]
    fn dma_chain_patch_ref_tags_boundary() {
        fakes::boundary(old_dma_chain, new_dma_chain, 16, &|c, seed| {
            prepare(c, seed, ENTRY_DMA_CHAIN);
            patch_fixture(c, seed);
        });
    }
}

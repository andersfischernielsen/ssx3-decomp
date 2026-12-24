//! `wscriptcache_12` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-12`): the MPEG2 header/extension parsers and the PS2 chunk-resolver /
//! RCMP chunk-release helpers.
//!
//! The MPEG2 decoder state stays in guest RAM: the active `sMpegLayer` pointer at `LD_PTR`
//! (`D_0050A088`) and the parsed fields in the globals around `0x509400..0x509648`, with the
//! layer fields and matrix tables reached through the named offsets below. Calls into code that
//! is still register-level (the bit reader, the header and extension parsers, the start-code
//! scan, ...) stay `call_full` calls by address with whole 64-bit argument lanes, so the call
//! logs match the generated bodies'. The extension switch table and the MPEG scan/default-matrix
//! tables are read from guest RAM where the old bodies read them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (the no-argument extension parsers and the
//! marker-bit/error text calls keep their intentional `a0`), and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MPEG2_ERROR: u32 = 0x003b_11e8;
const MPEG2_SHOW_BITS: u32 = 0x003b_1258;
const MPEG2_FLUSH_BUFFER: u32 = 0x003b_1290;
const MPEG2_GET_BITS: u32 = 0x003b_1300;
const MPEG2_FLUSH_BUFFER32: u32 = 0x003b_1340;
const MPEG2_GET_BITS32: u32 = 0x003b_13a8;
const MPEG2_NEXT_START_CODE: u32 = 0x003b_1498;
const MPEG2_SEQUENCE_HEADER: u32 = 0x003b_14f0;
const MPEG2_GROUP_OF_PICTURES_HEADER: u32 = 0x003b_16e0;
const MPEG2_PICTURE_HEADER: u32 = 0x003b_17a8;
const MPEG2_EXTENSION_AND_USER_DATA: u32 = 0x003b_1988;
const MPEG2_SEQUENCE_EXTENSION: u32 = 0x003b_1ab0;
const MPEG2_SEQUENCE_DISPLAY_EXTENSION: u32 = 0x003b_1cc0;
const MPEG2_QUANT_MATRIX_EXTENSION: u32 = 0x003b_1d58;
const MPEG2_SEQUENCE_SCALABLE_EXTENSION: u32 = 0x003b_1ee0;
const MPEG2_PICTURE_DISPLAY_EXTENSION: u32 = 0x003b_1fc8;
const MPEG2_PICTURE_CODING_EXTENSION: u32 = 0x003b_20b8;
const MPEG2_PICTURE_SPATIAL_SCALABLE_EXTENSION: u32 = 0x003b_2230;
const MPEG2_PICTURE_TEMPORAL_SCALABLE_EXTENSION: u32 = 0x003b_22f8;
const MPEG2_EXTRA_BIT_INFORMATION: u32 = 0x003b_2318;
const MPEG2_MARKER_BIT: u32 = 0x003b_2360;
const MPEG2_USER_DATA: u32 = 0x003b_2380;
const MPEG2_COPYRIGHT_EXTENSION: u32 = 0x003b_23a0;
const MPEG2_UPDATE_TEMPORAL_REFERENCE_TACKING_DATA: u32 = 0x003b_2440;

// --- Decoder globals, tables and layer offsets. ------------------------------------------------

/// `D_0050A088`: pointer to the active `sMpegLayer`.
const LD_PTR: u32 = 0x0050_a088;

/// `sMpegLayer` fields.
const LD_COUNT: u32 = 0x08;
const LD_INTRA_MATRIX: u32 = 0x10;
const LD_NON_INTRA_MATRIX: u32 = 0x110;
const LD_CHROMA_INTRA_MATRIX: u32 = 0x210;
const LD_CHROMA_NON_INTRA_MATRIX: u32 = 0x310;
const LD_LOAD_INTRA_MATRIX: u32 = 0x410;
const LD_LOAD_NON_INTRA_MATRIX: u32 = 0x414;
const LD_LOAD_CHROMA_INTRA_MATRIX: u32 = 0x418;
const LD_LOAD_CHROMA_NON_INTRA_MATRIX: u32 = 0x41c;
const LD_MPEG2_FLAG: u32 = 0x420;
const LD_SCALABLE_MODE: u32 = 0x424;
const LD_Q_SCALE_TYPE: u32 = 0x428;
const LD_ALTERNATE_SCAN: u32 = 0x42c;
const LD_PICT_SCAL: u32 = 0x430;
const LD_PRIORITY_BREAKPOINT: u32 = 0x434;
const LD_QUANTIZER_SCALE: u32 = 0x438;
const LD_INTRA_SLICE: u32 = 0x43c;

/// Parsed sequence / picture / extension globals (`D_005094F4` .. `D_00509624`).
const SEQUENCE_HORIZONTAL_SIZE: u32 = 0x0050_94f4;
const SEQUENCE_VERTICAL_SIZE: u32 = 0x0050_94f8;
const SEQUENCE_ASPECT_RATIO: u32 = 0x0050_950c;
const SEQUENCE_FRAME_RATE_CODE: u32 = 0x0050_9510;
const SEQUENCE_BIT_RATE: u32 = 0x0050_9514;
const SEQUENCE_VBV_BUFFER_SIZE: u32 = 0x0050_9518;
const SEQUENCE_CONSTRAINED_PARAMETERS: u32 = 0x0050_951c;

const DISPLAY_EXT_FORMAT: u32 = 0x0050_9538;
const DISPLAY_EXT_COLOUR_DESCRIPTION: u32 = 0x0050_953c;
const DISPLAY_EXT_HORIZONTAL_SIZE: u32 = 0x0050_9540;
const DISPLAY_EXT_VERTICAL_SIZE: u32 = 0x0050_9544;
const DISPLAY_EXT_DISPLAY_ASPECT: u32 = 0x0050_9548;
const DISPLAY_EXT_FIRST_SIZE: u32 = 0x0050_954c;
const DISPLAY_EXT_SECOND_SIZE: u32 = 0x0050_9550;

const PICTURE_TEMPORAL_REFERENCE: u32 = 0x0050_9554;
const PICTURE_CODING_TYPE: u32 = 0x0050_9558;
const PICTURE_VBV_DELAY: u32 = 0x0050_955c;
const PICTURE_FULL_PEL_FORWARD_VECTOR: u32 = 0x0050_9560;
const PICTURE_FORWARD_F_CODE: u32 = 0x0050_9564;
const PICTURE_FULL_PEL_BACKWARD_VECTOR: u32 = 0x0050_9568;
const PICTURE_BACKWARD_F_CODE: u32 = 0x0050_956c;

const CODING_EXT_F_CODE: [u32; 4] = [0x0050_9570, 0x0050_9574, 0x0050_9578, 0x0050_957c];
const CODING_EXT_INTRA_DC_PRECISION: u32 = 0x0050_9580;
const CODING_EXT_PICTURE_STRUCTURE: u32 = 0x0050_9584;
const CODING_EXT_TOP_FIELD_FIRST: u32 = 0x0050_9588;
const CODING_EXT_FRAME_PRED_FRAME_DCT: u32 = 0x0050_958c;
const CODING_EXT_CONCEALMENT_MOTION_VECTORS: u32 = 0x0050_9590;
const CODING_EXT_INTRA_VLC_FORMAT: u32 = 0x0050_9594;
const CODING_EXT_REPEAT_FIRST_FIELD: u32 = 0x0050_9598;
const CODING_EXT_CHROMA_420_TYPE: u32 = 0x0050_959c;
const CODING_EXT_PROGRESSIVE_FRAME: u32 = 0x0050_95a0;
const CODING_EXT_COMPOSITE_DISPLAY_FLAG: u32 = 0x0050_95a4;
const CODING_EXT_V_AXIS: u32 = 0x0050_95a8;
const CODING_EXT_FIELD_SEQUENCE: u32 = 0x0050_95ac;
const CODING_EXT_SUB_CARRIER: u32 = 0x0050_95b0;
const CODING_EXT_BURST_AMPLITUDE: u32 = 0x0050_95b4;
const CODING_EXT_SUB_CARRIER_PHASE: u32 = 0x0050_95b8;

const SCALABLE_EXT_LAYER_ID: u32 = 0x0050_95dc;
const SCALABLE_EXT_LOWER_LAYER_PRED_H_SIZE: u32 = 0x0050_95e0;
const SCALABLE_EXT_LOWER_LAYER_PRED_V_SIZE: u32 = 0x0050_95e4;
const SCALABLE_EXT_H_SUBSAMPLING_M: u32 = 0x0050_95e8;
const SCALABLE_EXT_H_SUBSAMPLING_N: u32 = 0x0050_95ec;
const SCALABLE_EXT_V_SUBSAMPLING_M: u32 = 0x0050_95f0;
const SCALABLE_EXT_V_SUBSAMPLING_N: u32 = 0x0050_95f4;

const COPYRIGHT_EXT_FLAG: u32 = 0x0050_9610;
const COPYRIGHT_EXT_IDENTIFIER: u32 = 0x0050_9614;
const COPYRIGHT_EXT_ORIGINAL_COPY: u32 = 0x0050_9618;
const COPYRIGHT_EXT_FIRST_NUMBER: u32 = 0x0050_961c;
const COPYRIGHT_EXT_SECOND_NUMBER: u32 = 0x0050_9620;
const COPYRIGHT_EXT_THIRD_NUMBER: u32 = 0x0050_9624;

/// Read-only MPEG tables in the game image.
const MPEG2_SCAN_TABLE: u32 = 0x0044_c218;
const DEFAULT_INTRA_MATRIX: u32 = 0x0044_c298;
const QUANTIZER_SCALE_TABLE: u32 = 0x0044_c2d8;

/// Marker-bit / error text strings handed in `a0`.
const STR_SEQUENCE_HEADER: u32 = 0x0049_5450;
const STR_SEQUENCE_DISPLAY_EXT: u32 = 0x0049_54d0;
const STR_SEQUENCE_SCALABLE_EXT: u32 = 0x0049_54f0;
const STR_COPYRIGHT_MARKER_1: u32 = 0x0049_5630;
const STR_COPYRIGHT_MARKER_2: u32 = 0x0049_5658;
const STR_COPYRIGHT_MARKER_3: u32 = 0x0049_5688;
const STR_TEMPORAL_SCALABILITY: u32 = 0x0049_5510;

/// Loop back-edge heads of the emitted loops.
const GET_HDR_LOOP_HEAD: u32 = 0x003b_1400;
const NEXT_START_CODE_LOOP_HEAD: u32 = 0x003b_14c8;
const EXTENSION_LOOP_HEAD: u32 = 0x003b_1990;
const SEQUENCE_INTRA_STREAM_LOOP_HEAD: u32 = 0x003b_15a8;
const SEQUENCE_INTRA_DEFAULT_LOOP_HEAD: u32 = 0x003b_15f0;
const SEQUENCE_NON_INTRA_STREAM_LOOP_HEAD: u32 = 0x003b_1630;
const SEQUENCE_NON_INTRA_DEFAULT_LOOP_HEAD: u32 = 0x003b_1670;
const SEQUENCE_COPY_LOOP_HEAD: u32 = 0x003b_16a0;
const QUANT_INTRA_STREAM_LOOP_HEAD: u32 = 0x003b_1d98;
const QUANT_NON_INTRA_STREAM_LOOP_HEAD: u32 = 0x003b_1df0;
const QUANT_CHROMA_INTRA_STREAM_LOOP_HEAD: u32 = 0x003b_1e48;
const QUANT_CHROMA_NON_INTRA_STREAM_LOOP_HEAD: u32 = 0x003b_1e98;

const RCMP_RELEASE_FN_OFFSET: u32 = 0x0c;
const RCMP_RELEASE_CTX_OFFSET: u32 = 0x04;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn ld_ptr(c: &mut Cpu) -> u32 {
    c.lw(LD_PTR) as u32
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

fn call0(c: &mut Cpu, target: u32) -> R<u64> {
    call_full(c, target, [0; 8])
}

fn get_bits(c: &mut Cpu, width: u32) -> R<u64> {
    call_full(c, MPEG2_GET_BITS, [width as u64, 0, 0, 0, 0, 0, 0, 0])
}

fn marker_bit(c: &mut Cpu, text: u32) -> R<()> {
    call_full(c, MPEG2_MARKER_BIT, [text as u64, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Stream 64 zigzag bytes into one or two of the layer matrices.
fn load_quant_matrix(c: &mut Cpu, matrix: u32, second: Option<u32>, loop_head: u32) -> R<()> {
    let mut i = 0u32;
    loop {
        let value = get_bits(c, 8)?;
        let scan = c.bus.read8(MPEG2_SCAN_TABLE.wrapping_add(i)) as u32;
        i = i.wrapping_add(1);
        let more = (i as i64) < 64;
        let ld = ld_ptr(c);
        let offset = scan.wrapping_mul(4);
        c.sw(ld.wrapping_add(matrix).wrapping_add(offset), value);
        if let Some(second) = second {
            c.sw(ld.wrapping_add(second).wrapping_add(offset), value);
        }
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
    Ok(())
}

// --- MPEG2_Error (0x3b11e8). ------------------------------------------------------------------

/// `void MPEG2_Error(void)`: the error stub is a bare return; callers report through their own
/// paths.
pub fn mpeg2_error(c: &mut Cpu) {
    ret(c);
}

// --- MPEG2_Get_Bits1 (0x3b1270). --------------------------------------------------------------

/// `u32 MPEG2_Get_Bits1(void)`: one bit from the stream (`MPEG2_Get_Bits(1)`), returning the
/// callee's whole `v0`.
pub fn mpeg2_get_bits1(c: &mut Cpu) -> R<u64> {
    get_bits(c, 1)
}

// --- MPEG2_Get_Hdr (0x3b13d8). ----------------------------------------------------------------

/// `u32 MPEG2_Get_Hdr(void)`: scan start codes and dispatch: sequence headers and groups of
/// pictures are parsed and the scan continues, a sequence end (`0x1b7`) returns 0 and a picture
/// header (`0x100`) returns 1 after its parser.
pub fn mpeg2_get_hdr(c: &mut Cpu) -> R<u64> {
    loop {
        call0(c, MPEG2_NEXT_START_CODE)?;
        let code = call0(c, MPEG2_GET_BITS32)?;
        if code == 0x1b3 {
            call0(c, MPEG2_SEQUENCE_HEADER)?;
            if event_due(c) {
                deliver_event_here(c, GET_HDR_LOOP_HEAD);
            }
            continue;
        }
        if (code as i64) < 436 {
            if code == 0x100 {
                call0(c, MPEG2_PICTURE_HEADER)?;
                return Ok(1);
            }
            if event_due(c) {
                deliver_event_here(c, GET_HDR_LOOP_HEAD);
            }
            continue;
        }
        if code == 0x1b7 {
            return Ok(0);
        }
        if code == 0x1b8 {
            call0(c, MPEG2_GROUP_OF_PICTURES_HEADER)?;
        }
        if event_due(c) {
            deliver_event_here(c, GET_HDR_LOOP_HEAD);
        }
    }
}

// --- MPEG2_next_start_code (0x3b1498). --------------------------------------------------------

/// `void MPEG2_next_start_code(void)`: byte-align the bit reader (`count & 7` bits dropped),
/// then drop 8 bits at a time until the next 24 bits show `1`. Leaves the scanner's whole `v0`.
pub fn mpeg2_next_start_code(c: &mut Cpu) -> R<()> {
    let ld = ld_ptr(c);
    let align = (c.lw(ld.wrapping_add(LD_COUNT)) as u32) & 7;
    call_full(c, MPEG2_FLUSH_BUFFER, [align as u64, 0, 0, 0, 0, 0, 0, 0])?;
    loop {
        let bits = call_full(c, MPEG2_SHOW_BITS, [0x18, 0, 0, 0, 0, 0, 0, 0])?;
        if bits != 1 {
            call_full(c, MPEG2_FLUSH_BUFFER, [8, 0, 0, 0, 0, 0, 0, 0])?;
            if event_due(c) {
                deliver_event_here(c, NEXT_START_CODE_LOOP_HEAD);
            }
            continue;
        }
        return Ok(());
    }
}

// --- MPEG2_sequence_header (0x3b14f0). --------------------------------------------------------

/// `void MPEG2_sequence_header(void)`: parse the sequence header fields, install the default or
/// streamed intra/non-intra quantiser matrices, copy both into the chroma windows, then run the
/// extension/user-data tail.
pub fn mpeg2_sequence_header(c: &mut Cpu) -> R<()> {
    let bits = get_bits(c, 0xc)?;
    c.sw(SEQUENCE_HORIZONTAL_SIZE, bits);
    let bits = get_bits(c, 0xc)?;
    c.sw(SEQUENCE_VERTICAL_SIZE, bits);
    let bits = get_bits(c, 4)?;
    c.sw(SEQUENCE_ASPECT_RATIO, bits);
    let bits = get_bits(c, 4)?;
    c.sw(SEQUENCE_FRAME_RATE_CODE, bits);
    let bits = get_bits(c, 0x12)?;
    c.sw(SEQUENCE_BIT_RATE, bits);
    marker_bit(c, STR_SEQUENCE_HEADER)?;
    let bits = get_bits(c, 0xa)?;
    c.sw(SEQUENCE_VBV_BUFFER_SIZE, bits);
    let bits = get_bits(c, 1)?;
    c.sw(SEQUENCE_CONSTRAINED_PARAMETERS, bits);

    let load_intra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_LOAD_INTRA_MATRIX), load_intra);
    if load_intra != 0 {
        let mut i = 0u32;
        loop {
            let value = get_bits(c, 8)?;
            let scan = c.bus.read8(MPEG2_SCAN_TABLE.wrapping_add(i)) as u32;
            i = i.wrapping_add(1);
            let more = (i as i64) < 64;
            let ld = ld_ptr(c);
            c.sw(
                ld.wrapping_add(LD_INTRA_MATRIX)
                    .wrapping_add(scan.wrapping_mul(4)),
                value,
            );
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SEQUENCE_INTRA_STREAM_LOOP_HEAD);
            }
        }
    } else {
        let mut i = 0u32;
        loop {
            let value = c.bus.read8(DEFAULT_INTRA_MATRIX.wrapping_add(i)) as u64;
            let dst = i;
            i = i.wrapping_add(1);
            let more = (i as i64) < 64;
            let ld = ld_ptr(c);
            c.sw(
                ld.wrapping_add(LD_INTRA_MATRIX)
                    .wrapping_add(dst.wrapping_mul(4)),
                value,
            );
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SEQUENCE_INTRA_DEFAULT_LOOP_HEAD);
            }
        }
    }

    let load_non_intra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_LOAD_NON_INTRA_MATRIX), load_non_intra);
    if load_non_intra != 0 {
        let mut i = 0u32;
        loop {
            let value = get_bits(c, 8)?;
            let scan = c.bus.read8(MPEG2_SCAN_TABLE.wrapping_add(i)) as u32;
            i = i.wrapping_add(1);
            let more = (i as i64) < 64;
            let ld = ld_ptr(c);
            c.sw(
                ld.wrapping_add(LD_NON_INTRA_MATRIX)
                    .wrapping_add(scan.wrapping_mul(4)),
                value,
            );
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SEQUENCE_NON_INTRA_STREAM_LOOP_HEAD);
            }
        }
    } else {
        let ld = ld_ptr(c);
        let mut ptr = ld.wrapping_add(LD_NON_INTRA_MATRIX);
        let mut counter = 0x3fu32;
        loop {
            c.sw(ptr, 0x10);
            counter = counter.wrapping_sub(1);
            let more = (counter as i32 as i64) >= 0;
            ptr = ptr.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SEQUENCE_NON_INTRA_DEFAULT_LOOP_HEAD);
            }
        }
    }

    let ld = ld_ptr(c);
    let mut a0 = ld.wrapping_add(LD_CHROMA_NON_INTRA_MATRIX);
    let mut counter = 0x3fu32;
    loop {
        let intra = c.lw(a0.wrapping_sub(0x300));
        counter = counter.wrapping_sub(1);
        let non_intra = c.lw(a0.wrapping_sub(0x200));
        c.sw(a0.wrapping_sub(0x100), intra);
        c.sw(a0, non_intra);
        let more = (counter as i32 as i64) >= 0;
        a0 = a0.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SEQUENCE_COPY_LOOP_HEAD);
        }
    }

    call0(c, MPEG2_EXTENSION_AND_USER_DATA)?;
    Ok(())
}

// --- MPEG2_picture_header (0x3b17a8). ---------------------------------------------------------

/// `void MPEG2_picture_header(void)`: parse the picture header fields (temporal reference, coding
/// type, VBV delay and the forward/backward vector flags for P/B pictures), then run the
/// extra-bit, extension/user-data and temporal-reference tail.
pub fn mpeg2_picture_header(c: &mut Cpu) -> R<()> {
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_PICT_SCAL), 0);
    let bits = get_bits(c, 0xa)?;
    c.sw(PICTURE_TEMPORAL_REFERENCE, bits);
    let bits = get_bits(c, 3)?;
    c.sw(PICTURE_CODING_TYPE, bits);
    let bits = get_bits(c, 0x10)?;
    c.sw(PICTURE_VBV_DELAY, bits);
    let diff = sx((rd32(c, PICTURE_CODING_TYPE)).wrapping_sub(2));
    if diff < 2 {
        let bits = get_bits(c, 1)?;
        c.sw(PICTURE_FULL_PEL_FORWARD_VECTOR, bits);
        let bits = get_bits(c, 3)?;
        c.sw(PICTURE_FORWARD_F_CODE, bits);
    }
    if c.lw(PICTURE_CODING_TYPE) == 3 {
        let bits = get_bits(c, 1)?;
        c.sw(PICTURE_FULL_PEL_BACKWARD_VECTOR, bits);
        let bits = get_bits(c, 3)?;
        c.sw(PICTURE_BACKWARD_F_CODE, bits);
    }
    call0(c, MPEG2_EXTRA_BIT_INFORMATION)?;
    call0(c, MPEG2_EXTENSION_AND_USER_DATA)?;
    call0(c, MPEG2_UPDATE_TEMPORAL_REFERENCE_TACKING_DATA)?;
    Ok(())
}

// --- MPEG2_slice_header (0x3b1878). -----------------------------------------------------------

/// `u32 MPEG2_slice_header(void)`: parse a slice header (vertical extension on tall sequences,
/// priority breakpoint when scalable mode is DP, quantiser scale through the table or doubling,
/// then intra-slice/extra bits) and return the vertical extension.
pub fn mpeg2_slice_header(c: &mut Cpu) -> R<u64> {
    let ld = ld_ptr(c);
    let vertical_extension = if c.lw(ld.wrapping_add(LD_MPEG2_FLAG)) != 0 {
        if (c.lw(SEQUENCE_VERTICAL_SIZE) as i64) < 2801 {
            0
        } else {
            get_bits(c, 3)?
        }
    } else {
        0
    };

    let ld = ld_ptr(c);
    if c.lw(ld.wrapping_add(LD_SCALABLE_MODE)) == 1 {
        let bp = get_bits(c, 7)?;
        let ld = ld_ptr(c);
        c.sw(ld.wrapping_add(LD_PRIORITY_BREAKPOINT), bp);
    }

    let quant = get_bits(c, 5)?;
    let ld = ld_ptr(c);
    let scale = if c.lw(ld.wrapping_add(LD_MPEG2_FLAG)) != 0 {
        if c.lw(ld.wrapping_add(LD_Q_SCALE_TYPE)) != 0 {
            let at = QUANTIZER_SCALE_TABLE.wrapping_add(quant as u32);
            c.bus.read8(at) as u64
        } else {
            sx((quant as u32) << 1)
        }
    } else {
        quant
    };
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_QUANTIZER_SCALE), scale);

    let extra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    if extra == 0 {
        c.sw(ld.wrapping_add(LD_INTRA_SLICE), 0);
    } else {
        let intra = get_bits(c, 1)?;
        let ld = ld_ptr(c);
        c.sw(ld.wrapping_add(LD_INTRA_SLICE), intra);
        let _ = get_bits(c, 1)?;
        let _ = get_bits(c, 6)?;
        call0(c, MPEG2_EXTRA_BIT_INFORMATION)?;
    }
    Ok(vertical_extension)
}

// --- MPEG2_extension_and_user_data (0x3b1988). ------------------------------------------------

/// `void MPEG2_extension_and_user_data(void)`: scan start codes and dispatch extension ids 1..10
/// (id 6 skips; ids 1..5 and 7..10 run their parser; other ids rescan) and user-data `0x1b2`
/// chunks (flush and skip), stopping on any other start code. Leaves `0x1b2` in `v0` as the old
/// body does.
pub fn mpeg2_extension_and_user_data(c: &mut Cpu) -> R<()> {
    call0(c, MPEG2_NEXT_START_CODE)?;
    loop {
        let token = call_full(c, MPEG2_SHOW_BITS, [0x20, 0, 0, 0, 0, 0, 0, 0])?;
        if token == 0x1b5 {
            call0(c, MPEG2_FLUSH_BUFFER32)?;
            let id = call_full(c, MPEG2_GET_BITS, [4, 0, 0, 0, 0, 0, 0, 0])?;
            match id as u32 {
                1 => {
                    call0(c, MPEG2_SEQUENCE_EXTENSION)?;
                }
                2 => {
                    call0(c, MPEG2_SEQUENCE_DISPLAY_EXTENSION)?;
                }
                3 => {
                    call0(c, MPEG2_QUANT_MATRIX_EXTENSION)?;
                }
                4 => {
                    call0(c, MPEG2_COPYRIGHT_EXTENSION)?;
                }
                5 => {
                    call0(c, MPEG2_SEQUENCE_SCALABLE_EXTENSION)?;
                }
                6 => {}
                7 => {
                    call0(c, MPEG2_PICTURE_DISPLAY_EXTENSION)?;
                }
                8 => {
                    call0(c, MPEG2_PICTURE_CODING_EXTENSION)?;
                }
                9 => {
                    call0(c, MPEG2_PICTURE_SPATIAL_SCALABLE_EXTENSION)?;
                }
                10 => {
                    call0(c, MPEG2_PICTURE_TEMPORAL_SCALABLE_EXTENSION)?;
                }
                _ => {}
            }
            call0(c, MPEG2_NEXT_START_CODE)?;
            if event_due(c) {
                deliver_event_here(c, EXTENSION_LOOP_HEAD);
            }
            continue;
        }
        if token == 0x1b2 {
            call0(c, MPEG2_FLUSH_BUFFER32)?;
            call0(c, MPEG2_USER_DATA)?;
            if event_due(c) {
                deliver_event_here(c, EXTENSION_LOOP_HEAD);
            }
            continue;
        }
        c.g[V0][0] = 0x1b2;
        return Ok(());
    }
}

// --- MPEG2_sequence_display_extension (0x3b1cc0). ---------------------------------------------

/// `void MPEG2_sequence_display_extension(void)`: parse the sequence display extension (format,
/// colour-description flag and optional size triple, markers and two 14-bit sizes).
pub fn mpeg2_sequence_display_extension(c: &mut Cpu) -> R<()> {
    let bits = get_bits(c, 3)?;
    c.sw(DISPLAY_EXT_FORMAT, bits);
    let colour = get_bits(c, 1)?;
    c.sw(DISPLAY_EXT_COLOUR_DESCRIPTION, colour);
    if colour != 0 {
        let bits = get_bits(c, 8)?;
        c.sw(DISPLAY_EXT_HORIZONTAL_SIZE, bits);
        let bits = get_bits(c, 8)?;
        c.sw(DISPLAY_EXT_VERTICAL_SIZE, bits);
        let bits = get_bits(c, 8)?;
        c.sw(DISPLAY_EXT_DISPLAY_ASPECT, bits);
    }
    let bits = get_bits(c, 0xe)?;
    c.sw(DISPLAY_EXT_FIRST_SIZE, bits);
    marker_bit(c, STR_SEQUENCE_DISPLAY_EXT)?;
    let bits = get_bits(c, 0xe)?;
    c.sw(DISPLAY_EXT_SECOND_SIZE, bits);
    Ok(())
}

// --- MPEG2_quant_matrix_extension (0x3b1d58). -------------------------------------------------

/// `void MPEG2_quant_matrix_extension(void)`: four load flags; each set flag streams 64 zigzag
/// bytes into the intra/chroma-intra, non-intra/chroma-non-intra, chroma-intra or chroma-non-intra
/// tables as its section specifies.
pub fn mpeg2_quant_matrix_extension(c: &mut Cpu) -> R<()> {
    let load_intra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_LOAD_INTRA_MATRIX), load_intra);
    if load_intra != 0 {
        load_quant_matrix(
            c,
            LD_INTRA_MATRIX,
            Some(LD_CHROMA_INTRA_MATRIX),
            QUANT_INTRA_STREAM_LOOP_HEAD,
        )?;
    }

    let load_non_intra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_LOAD_NON_INTRA_MATRIX), load_non_intra);
    if load_non_intra != 0 {
        load_quant_matrix(
            c,
            LD_NON_INTRA_MATRIX,
            Some(LD_CHROMA_NON_INTRA_MATRIX),
            QUANT_NON_INTRA_STREAM_LOOP_HEAD,
        )?;
    }

    let load_chroma_intra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(
        ld.wrapping_add(LD_LOAD_CHROMA_INTRA_MATRIX),
        load_chroma_intra,
    );
    if load_chroma_intra != 0 {
        load_quant_matrix(
            c,
            LD_CHROMA_INTRA_MATRIX,
            None,
            QUANT_CHROMA_INTRA_STREAM_LOOP_HEAD,
        )?;
    }

    let load_chroma_non_intra = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(
        ld.wrapping_add(LD_LOAD_CHROMA_NON_INTRA_MATRIX),
        load_chroma_non_intra,
    );
    if load_chroma_non_intra != 0 {
        load_quant_matrix(
            c,
            LD_CHROMA_NON_INTRA_MATRIX,
            None,
            QUANT_CHROMA_NON_INTRA_STREAM_LOOP_HEAD,
        )?;
    }
    Ok(())
}

// --- MPEG2_sequence_scalable_extension (0x3b1ee0). --------------------------------------------

/// `void MPEG2_sequence_scalable_extension(void)`: store `scalable_mode = bits(2) + 1` and the
/// layer id, parse the spatial tail when mode is 2, report temporal scalability when mode is 4.
pub fn mpeg2_sequence_scalable_extension(c: &mut Cpu) -> R<()> {
    let mode_bits = get_bits(c, 2)?;
    let ld = ld_ptr(c);
    let mode = sx((mode_bits as u32).wrapping_add(1));
    c.sw(ld.wrapping_add(LD_SCALABLE_MODE), mode);
    let layer_id = get_bits(c, 4)?;
    c.sw(SCALABLE_EXT_LAYER_ID, layer_id);

    let ld = ld_ptr(c);
    if c.lw(ld.wrapping_add(LD_SCALABLE_MODE)) == 2 {
        let bits = get_bits(c, 0xe)?;
        c.sw(SCALABLE_EXT_LOWER_LAYER_PRED_H_SIZE, bits);
        marker_bit(c, STR_SEQUENCE_SCALABLE_EXT)?;
        let bits = get_bits(c, 0xe)?;
        c.sw(SCALABLE_EXT_LOWER_LAYER_PRED_V_SIZE, bits);
        let bits = get_bits(c, 5)?;
        c.sw(SCALABLE_EXT_H_SUBSAMPLING_M, bits);
        let bits = get_bits(c, 5)?;
        c.sw(SCALABLE_EXT_H_SUBSAMPLING_N, bits);
        let bits = get_bits(c, 5)?;
        c.sw(SCALABLE_EXT_V_SUBSAMPLING_M, bits);
        let bits = get_bits(c, 5)?;
        c.sw(SCALABLE_EXT_V_SUBSAMPLING_N, bits);
    }
    let ld = ld_ptr(c);
    c.g[V0][0] = sx(ld);
    if c.lw(ld.wrapping_add(LD_SCALABLE_MODE)) == 4 {
        call_full(
            c,
            MPEG2_ERROR,
            [STR_TEMPORAL_SCALABILITY as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- MPEG2_picture_coding_extension (0x3b20b8). -----------------------------------------------

/// `void MPEG2_picture_coding_extension(void)`: parse the picture coding extension fields
/// (f-codes, intra DC precision, picture structure, prediction flags, q-scale type, alternate scan
/// and the composite-display tail) into the decoder globals and layer flags.
pub fn mpeg2_picture_coding_extension(c: &mut Cpu) -> R<()> {
    for global in CODING_EXT_F_CODE {
        let bits = get_bits(c, 4)?;
        c.sw(global, bits);
    }
    let bits = get_bits(c, 2)?;
    c.sw(CODING_EXT_INTRA_DC_PRECISION, bits);
    let bits = get_bits(c, 2)?;
    c.sw(CODING_EXT_PICTURE_STRUCTURE, bits);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_TOP_FIELD_FIRST, bits);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_FRAME_PRED_FRAME_DCT, bits);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_CONCEALMENT_MOTION_VECTORS, bits);
    let q_scale_type = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_Q_SCALE_TYPE), q_scale_type);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_INTRA_VLC_FORMAT, bits);
    let alternate = get_bits(c, 1)?;
    let ld = ld_ptr(c);
    c.sw(ld.wrapping_add(LD_ALTERNATE_SCAN), alternate);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_REPEAT_FIRST_FIELD, bits);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_CHROMA_420_TYPE, bits);
    let bits = get_bits(c, 1)?;
    c.sw(CODING_EXT_PROGRESSIVE_FRAME, bits);
    let composite = get_bits(c, 1)?;
    c.sw(CODING_EXT_COMPOSITE_DISPLAY_FLAG, composite);
    if composite != 0 {
        let bits = get_bits(c, 1)?;
        c.sw(CODING_EXT_V_AXIS, bits);
        let bits = get_bits(c, 3)?;
        c.sw(CODING_EXT_FIELD_SEQUENCE, bits);
        let bits = get_bits(c, 1)?;
        c.sw(CODING_EXT_SUB_CARRIER, bits);
        let bits = get_bits(c, 7)?;
        c.sw(CODING_EXT_BURST_AMPLITUDE, bits);
        let bits = get_bits(c, 8)?;
        c.sw(CODING_EXT_SUB_CARRIER_PHASE, bits);
    }
    Ok(())
}

// --- MPEG2_marker_bit (0x3b2360). -------------------------------------------------------------

/// `u32 MPEG2_marker_bit(void)`: read one marker bit (`MPEG2_Get_Bits(1)`), returning the
/// callee's whole `v0`.
pub fn mpeg2_marker_bit(c: &mut Cpu) -> R<u64> {
    get_bits(c, 1)
}

// --- MPEG2_user_data (0x3b2380). --------------------------------------------------------------

/// `void MPEG2_user_data(void)`: skip user data by scanning for the next start code.
pub fn mpeg2_user_data(c: &mut Cpu) -> R<()> {
    call0(c, MPEG2_NEXT_START_CODE)?;
    Ok(())
}

// --- MPEG2_copyright_extension (0x3b23a0). ----------------------------------------------------

/// `void MPEG2_copyright_extension(void)`: parse the copyright extension (flag, identifier,
/// original/copy flag, reserved 7 bits, three marked 20/22/22-bit numbers) into the decoder globals.
pub fn mpeg2_copyright_extension(c: &mut Cpu) -> R<()> {
    let bits = get_bits(c, 1)?;
    c.sw(COPYRIGHT_EXT_FLAG, bits);
    let bits = get_bits(c, 8)?;
    c.sw(COPYRIGHT_EXT_IDENTIFIER, bits);
    let bits = get_bits(c, 1)?;
    c.sw(COPYRIGHT_EXT_ORIGINAL_COPY, bits);
    let _ = get_bits(c, 7)?;
    marker_bit(c, STR_COPYRIGHT_MARKER_1)?;
    let bits = get_bits(c, 0x14)?;
    c.sw(COPYRIGHT_EXT_FIRST_NUMBER, bits);
    marker_bit(c, STR_COPYRIGHT_MARKER_2)?;
    let bits = get_bits(c, 0x16)?;
    c.sw(COPYRIGHT_EXT_SECOND_NUMBER, bits);
    marker_bit(c, STR_COPYRIGHT_MARKER_3)?;
    let bits = get_bits(c, 0x16)?;
    c.sw(COPYRIGHT_EXT_THIRD_NUMBER, bits);
    Ok(())
}

// --- cPS2ChunkResolve_v08 (0x003adc48). -------------------------------------------------------

/// `u32 cPS2ChunkResolve_v08(void)`: returns 1.
pub fn c_ps2_chunk_resolve_v08(_c: &mut Cpu) -> u64 {
    1
}

// --- RCMP_DECODER_ReleaseChunk (0x3b06f8). ----------------------------------------------------

/// `void RCMP_DECODER_ReleaseChunk(void* self, void* blk)`: call `self->fn(self + 0xc)` with
/// `a0 = self` (whole incoming pointer), `a1 = *(self + 0x4)` (sign-extended) and `a2 = blk`
/// (whole incoming pointer).
pub fn rcmp_decoder_release_chunk(c: &mut Cpu, self_full: u64, blk_full: u64) -> R<()> {
    let this = self_full as u32;
    let target = c.lw(this.wrapping_add(RCMP_RELEASE_FN_OFFSET)) as u32;
    let ctx = c.lw(this.wrapping_add(RCMP_RELEASE_CTX_OFFSET));
    call_full(c, target, [self_full, ctx, blk_full, 0, 0, 0, 0, 0])?;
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

fn a_mpeg2_error(c: &mut Cpu) {
    mpeg2_error(c);
}

fn a_mpeg2_get_bits1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_get_bits1(c);
    done_u64(c, ra, r);
}

fn a_mpeg2_get_hdr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_get_hdr(c);
    done_u64(c, ra, r);
}

fn a_mpeg2_next_start_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_next_start_code(c);
    done_void(c, ra, r);
}

fn a_mpeg2_sequence_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_sequence_header(c);
    done_void(c, ra, r);
}

fn a_mpeg2_picture_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_picture_header(c);
    done_void(c, ra, r);
}

fn a_mpeg2_slice_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_slice_header(c);
    done_u64(c, ra, r);
}

fn a_mpeg2_extension_and_user_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_extension_and_user_data(c);
    done_void(c, ra, r);
}

fn a_mpeg2_sequence_display_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_sequence_display_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_quant_matrix_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_quant_matrix_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_sequence_scalable_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_sequence_scalable_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_picture_coding_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_picture_coding_extension(c);
    done_void(c, ra, r);
}

fn a_mpeg2_marker_bit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_marker_bit(c);
    done_u64(c, ra, r);
}

fn a_mpeg2_user_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_user_data(c);
    done_void(c, ra, r);
}

fn a_mpeg2_copyright_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_copyright_extension(c);
    done_void(c, ra, r);
}

fn a_c_ps2_chunk_resolve_v08_003adc48(c: &mut Cpu) {
    let v = c_ps2_chunk_resolve_v08(c);
    c.g[V0][0] = v;
    ret(c);
}

fn a_rcmp_decoder_release_chunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_release_chunk(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_11e8, a_mpeg2_error, "MPEG2_Error"),
    (0x003b_1270, a_mpeg2_get_bits1, "MPEG2_Get_Bits1"),
    (0x003b_13d8, a_mpeg2_get_hdr, "MPEG2_Get_Hdr"),
    (
        0x003b_1498,
        a_mpeg2_next_start_code,
        "MPEG2_next_start_code",
    ),
    (
        0x003b_14f0,
        a_mpeg2_sequence_header,
        "MPEG2_sequence_header",
    ),
    (0x003b_17a8, a_mpeg2_picture_header, "MPEG2_picture_header"),
    (0x003b_1878, a_mpeg2_slice_header, "MPEG2_slice_header"),
    (
        0x003b_1988,
        a_mpeg2_extension_and_user_data,
        "MPEG2_extension_and_user_data",
    ),
    (
        0x003b_1cc0,
        a_mpeg2_sequence_display_extension,
        "MPEG2_sequence_display_extension",
    ),
    (
        0x003b_1d58,
        a_mpeg2_quant_matrix_extension,
        "MPEG2_quant_matrix_extension",
    ),
    (
        0x003b_1ee0,
        a_mpeg2_sequence_scalable_extension,
        "MPEG2_sequence_scalable_extension",
    ),
    (
        0x003b_20b8,
        a_mpeg2_picture_coding_extension,
        "MPEG2_picture_coding_extension",
    ),
    (0x003b_2360, a_mpeg2_marker_bit, "MPEG2_marker_bit"),
    (0x003b_2380, a_mpeg2_user_data, "MPEG2_user_data"),
    (
        0x003b_23a0,
        a_mpeg2_copyright_extension,
        "MPEG2_copyright_extension",
    ),
    (
        0x003a_dc48,
        a_c_ps2_chunk_resolve_v08_003adc48,
        "cPS2ChunkResolve_v08",
    ),
    (
        0x003b_06f8,
        a_rcmp_decoder_release_chunk,
        "RCMP_DECODER_ReleaseChunk",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_12`).
    const GATE: u32 = DATA + 0x4410;
    const MAGIC: u32 = 0x5e30_0016;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const GB_POS: u32 = CFG;
    const GB32_POS: u32 = CFG + 4;
    const SHOW_POS: u32 = CFG + 8;
    const VOID_RET: u32 = CFG + 0x10;
    const JOURNAL: u32 = BASE + 0x200;
    const GB_SCRIPT: u32 = BASE + 0x4000;
    const GB32_SCRIPT: u32 = BASE + 0x5000;
    const SHOW_SCRIPT: u32 = BASE + 0x5400;
    const GB_SCRIPT_LEN: u32 = 512;
    const GB32_SCRIPT_LEN: u32 = 64;
    const SHOW_SCRIPT_LEN: u32 = 64;
    const LAYER: u32 = BASE + 0x7000;
    const END: u32 = BASE + 0x8000;

    const RCMP_RELEASE_TARGET: u32 = 0x003b_1228;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x40 + n.wrapping_mul(0x20);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(JOURNAL, n.wrapping_add(1));
    }

    fn script_next(c: &mut Cpu, pos: u32, script: u32, len: u32) -> u32 {
        let n = c.bus.read32(pos);
        c.bus.write32(pos, n.wrapping_add(1));
        if n < len {
            c.bus.read32(script.wrapping_add(4 * n))
        } else {
            0
        }
    }

    fn set_script(c: &mut Cpu, script: u32, pos: u32, vals: &[u32]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(script + 4 * i as u32, *v);
        }
        c.bus.write32(pos, 0);
    }

    fn gb(c: &mut Cpu, vals: &[u32]) {
        set_script(c, GB_SCRIPT, GB_POS, vals);
    }

    fn gb32(c: &mut Cpu, vals: &[u32]) {
        set_script(c, GB32_SCRIPT, GB32_POS, vals);
    }

    fn show_bits(c: &mut Cpu, vals: &[u32]) {
        set_script(c, SHOW_SCRIPT, SHOW_POS, vals);
    }

    fn void_return(c: &mut Cpu) {
        c.g[V0][0] = sx(c.bus.read32(VOID_RET));
    }

    fn seed_globals(c: &mut Cpu, seed: u32) {
        let mut w = 0x509400u32;
        while w < 0x510000 {
            let v = 0xa5a5_0000 | ((w ^ seed.wrapping_mul(0x9e37_79b9)) & 0xffff);
            c.bus.write32(w, v);
            w += 4;
        }
    }

    fn set_ld(c: &mut Cpu, ld: u32) {
        put32(c, LD_PTR, ld);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_get_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_bits),
                ssx3_ee::s13::f_003b1300__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let v = script_next(c, GB_POS, GB_SCRIPT, GB_SCRIPT_LEN);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_bits32(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_bits32),
                ssx3_ee::s13::f_003b13a8__generated,
            );
        }
        let v = script_next(c, GB32_POS, GB32_SCRIPT, GB32_SCRIPT_LEN);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_show_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_show_bits),
                ssx3_ee::s13::f_003b1258__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let v = script_next(c, SHOW_POS, SHOW_SCRIPT, SHOW_SCRIPT_LEN);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flush_buffer(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_buffer),
                ssx3_ee::s13::f_003b1290__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        void_return(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_marker_bit(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_marker_bit),
                ssx3_ee::s13::f_003b2360__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        void_return(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s13::f_003b11e8__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        void_return(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_release_target(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_release_target),
                ssx3_ee::s13::f_003b1228__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        void_return(c);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! void_fake {
        ($name:ident, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                void_return(c);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    void_fake!(fake_flush_buffer32, ssx3_ee::s13::f_003b1340__generated);
    void_fake!(fake_next_start_code, ssx3_ee::s13::f_003b1498__generated);
    void_fake!(fake_sequence_header, ssx3_ee::s13::f_003b14f0__generated);
    void_fake!(
        fake_group_of_pictures_header,
        ssx3_ee::s13::f_003b16e0__generated
    );
    void_fake!(fake_picture_header, ssx3_ee::s13::f_003b17a8__generated);
    void_fake!(
        fake_extension_and_user_data,
        ssx3_ee::s13::f_003b1988__generated
    );
    void_fake!(fake_sequence_extension, ssx3_ee::s13::f_003b1ab0__generated);
    void_fake!(
        fake_sequence_display_extension,
        ssx3_ee::s13::f_003b1cc0__generated
    );
    void_fake!(
        fake_quant_matrix_extension,
        ssx3_ee::s13::f_003b1d58__generated
    );
    void_fake!(
        fake_sequence_scalable_extension,
        ssx3_ee::s13::f_003b1ee0__generated
    );
    void_fake!(
        fake_picture_display_extension,
        ssx3_ee::s13::f_003b1fc8__generated
    );
    void_fake!(
        fake_picture_coding_extension,
        ssx3_ee::s13::f_003b20b8__generated
    );
    void_fake!(
        fake_picture_spatial_scalable_extension,
        ssx3_ee::s13::f_003b2230__generated
    );
    void_fake!(
        fake_picture_temporal_scalable_extension,
        ssx3_ee::s13::f_003b22f8__generated
    );
    void_fake!(
        fake_extra_bit_information,
        ssx3_ee::s13::f_003b2318__generated
    );
    void_fake!(fake_user_data, ssx3_ee::s13::f_003b2380__generated);
    void_fake!(
        fake_update_temporal_reference,
        ssx3_ee::s13::f_003b2440__generated
    );

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1300),
                fake_get_bits,
                prev_cell(fake_get_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B13A8),
                fake_get_bits32,
                prev_cell(fake_get_bits32),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1258),
                fake_show_bits,
                prev_cell(fake_show_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1290),
                fake_flush_buffer,
                prev_cell(fake_flush_buffer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2360),
                fake_marker_bit,
                prev_cell(fake_marker_bit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B11E8),
                fake_error,
                prev_cell(fake_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1228),
                fake_release_target,
                prev_cell(fake_release_target),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1340),
                fake_flush_buffer32,
                prev_cell(fake_flush_buffer32),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1498),
                fake_next_start_code,
                prev_cell(fake_next_start_code),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B14F0),
                fake_sequence_header,
                prev_cell(fake_sequence_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B16E0),
                fake_group_of_pictures_header,
                prev_cell(fake_group_of_pictures_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B17A8),
                fake_picture_header,
                prev_cell(fake_picture_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1988),
                fake_extension_and_user_data,
                prev_cell(fake_extension_and_user_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1AB0),
                fake_sequence_extension,
                prev_cell(fake_sequence_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1CC0),
                fake_sequence_display_extension,
                prev_cell(fake_sequence_display_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1D58),
                fake_quant_matrix_extension,
                prev_cell(fake_quant_matrix_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1EE0),
                fake_sequence_scalable_extension,
                prev_cell(fake_sequence_scalable_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1FC8),
                fake_picture_display_extension,
                prev_cell(fake_picture_display_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B20B8),
                fake_picture_coding_extension,
                prev_cell(fake_picture_coding_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2230),
                fake_picture_spatial_scalable_extension,
                prev_cell(fake_picture_spatial_scalable_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B22F8),
                fake_picture_temporal_scalable_extension,
                prev_cell(fake_picture_temporal_scalable_extension),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2318),
                fake_extra_bit_information,
                prev_cell(fake_extra_bit_information),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2380),
                fake_user_data,
                prev_cell(fake_user_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2440),
                fake_update_temporal_reference,
                prev_cell(fake_update_temporal_reference),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        let mut a = BASE;
        while a < END {
            c.bus.write32(a, 0);
            a += 4;
        }
        c.bus.write64(RESULT, 0);
        let void_ret = 0x1357_0000u32.wrapping_add(seed.wrapping_mul(0x9e37_79b9)) | 1;
        c.bus.write32(VOID_RET, void_ret);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- MPEG2_Error. --------------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: none
    // (bare return to `ra`).

    pair!(
        old_mpeg2_error,
        new_mpeg2_error,
        ssx3_ee::s13::f_003b11e8__generated,
        a_mpeg2_error
    );

    #[test]
    fn mpeg2_error_boundary() {
        fakes::boundary_mapped(
            old_mpeg2_error,
            new_mpeg2_error,
            8,
            &|c, seed| {
                prepare(c, seed, 0x003b_11e8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MPEG2_Get_Bits1. ----------------------------------------------------------------------
    // Branches: none (one `MPEG2_Get_Bits(1)` call; its whole sign-extended result is returned).

    pair!(
        old_mpeg2_get_bits1,
        new_mpeg2_get_bits1,
        ssx3_ee::s13::f_003b1270__generated,
        a_mpeg2_get_bits1
    );

    #[test]
    fn mpeg2_get_bits1_boundary() {
        fakes::boundary(old_mpeg2_get_bits1, new_mpeg2_get_bits1, 16, &|c, seed| {
            prepare(c, seed, 0x003b_1270);
            let v = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => 0x7fff_ffff ^ seed,
            };
            gb(c, &[v]);
        });
    }

    // --- MPEG2_Get_Hdr. ------------------------------------------------------------------------
    // Branches: sequence header code (`0x1b3`) parses and rescans; picture code (`0x100`) parses
    // and returns 1; sequence end (`0x1b7`) returns 0; group-of-pictures (`0x1b8`) parses and
    // rescans; an unknown code below `0x1b4` (`0x50`) rescans; an unknown code at/above `0x1b4`
    // (`0x1b4`) rescans. Loop back-edge event check is not due at 60 Hz.

    pair!(
        old_mpeg2_get_hdr,
        new_mpeg2_get_hdr,
        ssx3_ee::s13::f_003b13d8__generated,
        a_mpeg2_get_hdr
    );

    #[test]
    fn mpeg2_get_hdr_boundary() {
        fakes::boundary(old_mpeg2_get_hdr, new_mpeg2_get_hdr, 32, &|c, seed| {
            prepare(c, seed, 0x003b_13d8);
            let seq: &[u32] = match seed % 8 {
                0 => &[0x1b3, 0x1b7],
                1 => &[0x1b3, 0x1b8, 0x100],
                2 => &[0x1b8, 0x1b7],
                3 => &[0x100],
                4 => &[0x1b7],
                5 => &[0x1b4, 0x100],
                6 => &[0x50, 0x1b3, 0x1b7],
                _ => &[0x1b3, 0x1b3, 0x1b8, 0x1b8, 0x1b4, 0x50, 0x100],
            };
            gb32(c, seq);
        });
    }

    // --- MPEG2_next_start_code. ----------------------------------------------------------------
    // Branches: initial byte alignment `count & 7` (all eight residues); the scanner sees a
    // 24-bit window != 1 (0, 2, all ones) and drops 8 bits per retry, then sees 1 and returns.
    // Loop back-edge event check is not due at 60 Hz.

    pair!(
        old_mpeg2_next_start_code,
        new_mpeg2_next_start_code,
        ssx3_ee::s13::f_003b1498__generated,
        a_mpeg2_next_start_code
    );

    #[test]
    fn mpeg2_next_start_code_boundary() {
        fakes::boundary(
            old_mpeg2_next_start_code,
            new_mpeg2_next_start_code,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_1498);
                set_ld(c, LAYER);
                put32(c, LAYER.wrapping_add(LD_COUNT), 0x1234_5670 | (seed & 7));
                let seq: &[u32] = match seed % 4 {
                    0 => &[1],
                    1 => &[0, 1],
                    2 => &[2, 1],
                    _ => &[0, 0xffff_ffff, 2, 1],
                };
                show_bits(c, seq);
            },
        );
    }

    // --- MPEG2_sequence_header. ----------------------------------------------------------------
    // Branches: all four combinations of load_intra / load_non_intra: default intra copy from
    // D_0044C298 vs streamed intra zigzag through D_0044C218; default non-intra fill 16 vs
    // streamed non-intra zigzag; the four-window matrix rotation; the extension tail. Loop
    // back-edge event checks are not due at 60 Hz.

    pair!(
        old_mpeg2_sequence_header,
        new_mpeg2_sequence_header,
        ssx3_ee::s13::f_003b14f0__generated,
        a_mpeg2_sequence_header
    );

    #[test]
    fn mpeg2_sequence_header_boundary() {
        fakes::boundary(
            old_mpeg2_sequence_header,
            new_mpeg2_sequence_header,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_14f0);
                elf_image(c);
                seed_globals(c, seed);
                set_ld(c, LAYER);
                let load_intra = seed & 1;
                let load_non_intra = (seed >> 1) & 1;
                let h = seed.wrapping_mul(0x9e37_79b9);
                let mut vals = vec![
                    h >> 4 & 0xfff,
                    h >> 12 & 0xfff,
                    h >> 24 & 0xf,
                    h >> 28 & 0xf,
                    h.rotate_left(7) & 0x3ffff,
                    h >> 9 & 0x3ff,
                    h >> 3 & 1,
                    load_intra,
                ];
                for k in 0..64 * load_intra {
                    vals.push(((h >> (k % 24)) | 0x11 | k) & 0xff);
                }
                vals.push(load_non_intra);
                for k in 0..64 * load_non_intra {
                    vals.push(((h.rotate_left(11) >> (k % 24)) | 0x21 | (k << 1)) & 0xff);
                }
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_picture_header. -----------------------------------------------------------------
    // Branches: picture coding type I (`1`), P (`2`, forward vector fields), B (`3`, forward and
    // backward vector fields), D (`4`) and `0`, neither vector branch; extra-bit, extension and
    // temporal-reference tail.

    pair!(
        old_mpeg2_picture_header,
        new_mpeg2_picture_header,
        ssx3_ee::s13::f_003b17a8__generated,
        a_mpeg2_picture_header
    );

    #[test]
    fn mpeg2_picture_header_boundary() {
        fakes::boundary(
            old_mpeg2_picture_header,
            new_mpeg2_picture_header,
            20,
            &|c, seed| {
                prepare(c, seed, 0x003b_17a8);
                seed_globals(c, seed);
                set_ld(c, LAYER);
                let pct = [1u32, 2, 3, 4, 0][seed as usize % 5];
                let h = seed.wrapping_mul(0x9e37_79b9) | 0x0101_0101;
                let mut vals = vec![h >> 7 & 0x3ff, pct, h >> 13 & 0xffff];
                if pct == 2 || pct == 3 {
                    vals.push(h >> 3 & 1);
                    vals.push(1 + h % 7);
                }
                if pct == 3 {
                    vals.push(h >> 5 & 1);
                    vals.push(1 + (h >> 9) % 7);
                }
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_slice_header. -------------------------------------------------------------------
    // Branches: MPEG2_Flag 0 skips the vertical check; flag 1 reads the 3-bit vertical extension
    // when the signed vertical size is >= 2801 (2801/3000) and skips it below (0/2800/-1);
    // scalable_mode == 1 reads the 7-bit priority breakpoint vs other modes; quantiser scale is
    // the raw 5-bit code (flag 0), doubled (flag 1, q_scale_type 0), or a table byte via
    // D_0044C2D8 (flag 1, q_scale_type 1); extra-bit flag 0 clears intra_slice vs nonzero reads
    // intra_slice, a discarded bit, 6 discarded bits and extra_bit_information.

    pair!(
        old_mpeg2_slice_header,
        new_mpeg2_slice_header,
        ssx3_ee::s13::f_003b1878__generated,
        a_mpeg2_slice_header
    );

    #[test]
    fn mpeg2_slice_header_boundary() {
        fakes::boundary(
            old_mpeg2_slice_header,
            new_mpeg2_slice_header,
            32,
            &|c, seed| {
                prepare(c, seed, 0x003b_1878);
                elf_image(c);
                seed_globals(c, seed);
                set_ld(c, LAYER);
                let ld = LAYER;
                let flag = seed & 1;
                put32(c, ld.wrapping_add(LD_MPEG2_FLAG), flag);
                let vertical = match (seed >> 1) % 5 {
                    0 => 0u32,
                    1 => 2800,
                    2 => 0xffff_ffff,
                    3 => 2801,
                    _ => 3000,
                };
                put32(c, SEQUENCE_VERTICAL_SIZE, vertical);
                let scalable = if (seed >> 3) & 1 == 1 {
                    1u32
                } else {
                    [0u32, 2][((seed >> 3) / 2 % 2) as usize]
                };
                put32(c, ld.wrapping_add(LD_SCALABLE_MODE), scalable);
                put32(c, ld.wrapping_add(LD_Q_SCALE_TYPE), (seed >> 4) & 1);
                let extra = (seed >> 5) & 1;
                let h = seed.wrapping_mul(0x9e37_79b9);
                let mut vals = Vec::new();
                if flag != 0 {
                    if (vertical as i32 as i64) >= 2801 {
                        vals.push(1 + h % 7);
                    }
                }
                if scalable == 1 {
                    vals.push(h >> 7 & 0x7f);
                }
                vals.push((h >> 11) % 32);
                vals.push(extra);
                if extra != 0 {
                    vals.push((h >> 3) & 1);
                    vals.push((h >> 5) & 1);
                    vals.push((h >> 9) % 64);
                }
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_extension_and_user_data. --------------------------------------------------------
    // Branches: the token loop at Show_Bits(32): extension `0x1b5` with all 16 nibble values of
    // Get_Bits(4) (1..10 valid: id 6 skips, ids 1-5 and 7-10 call their parser; 0 and 11-15
    // rescan), user-data `0x1b2` (flush and skip), and any other token exits leaving `0x1b2` in
    // v0. The extension table is read from the ELF image. Loop event checks are not due at 60 Hz.

    pair!(
        old_mpeg2_extension_and_user_data,
        new_mpeg2_extension_and_user_data,
        ssx3_ee::s13::f_003b1988__generated,
        a_mpeg2_extension_and_user_data
    );

    #[test]
    fn mpeg2_extension_and_user_data_boundary() {
        fakes::boundary(
            old_mpeg2_extension_and_user_data,
            new_mpeg2_extension_and_user_data,
            32,
            &|c, seed| {
                prepare(c, seed, 0x003b_1988);
                elf_image(c);
                show_bits(c, &[0x1b5, 0x1b2, 0]);
                gb(c, &[seed % 16]);
            },
        );
    }

    // --- MPEG2_sequence_display_extension. -----------------------------------------------------
    // Branches: colour-description flag 0 skips the 8/8/8 size triple, 1 reads it; the marker-bit
    // string and the two 14-bit sizes always run.

    pair!(
        old_mpeg2_sequence_display_extension,
        new_mpeg2_sequence_display_extension,
        ssx3_ee::s13::f_003b1cc0__generated,
        a_mpeg2_sequence_display_extension
    );

    #[test]
    fn mpeg2_sequence_display_extension_boundary() {
        fakes::boundary(
            old_mpeg2_sequence_display_extension,
            new_mpeg2_sequence_display_extension,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_1cc0);
                seed_globals(c, seed);
                let colour = seed & 1;
                let h = seed.wrapping_mul(0x9e37_79b9);
                let mut vals = vec![h >> 4 & 7, colour];
                if colour != 0 {
                    vals.push(h >> 7 & 0xff);
                    vals.push(h >> 11 & 0xff);
                    vals.push(h >> 15 & 0xff);
                }
                vals.push(h >> 19 & 0x3fff);
                vals.push(h.rotate_left(5) & 0x3fff);
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_quant_matrix_extension. ---------------------------------------------------------
    // Branches: all 16 combinations of the four load flags; each set flag streams 64 zigzag bytes
    // (D_0044C218) into the intra+chroma-intra, non-intra+chroma-non-intra, chroma-intra or
    // chroma-non-intra matrix. Loop event checks are not due at 60 Hz.

    pair!(
        old_mpeg2_quant_matrix_extension,
        new_mpeg2_quant_matrix_extension,
        ssx3_ee::s13::f_003b1d58__generated,
        a_mpeg2_quant_matrix_extension
    );

    #[test]
    fn mpeg2_quant_matrix_extension_boundary() {
        fakes::boundary(
            old_mpeg2_quant_matrix_extension,
            new_mpeg2_quant_matrix_extension,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_1d58);
                elf_image(c);
                seed_globals(c, seed);
                set_ld(c, LAYER);
                let h = seed.wrapping_mul(0x27d4_eb2f);
                let mut vals = Vec::new();
                for m in 0..4u32 {
                    let on = (seed >> m) & 1;
                    vals.push(on);
                    for k in 0..64 * on {
                        vals.push(((h >> ((k + m) % 24)) | 0x41 | (k << 1)) & 0xff);
                    }
                }
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_sequence_scalable_extension. ----------------------------------------------------
    // Branches: scalable_mode from the 2-bit read + 1 takes values 1, 2, 3, 4: mode 2 takes the
    // spatial tail (14, marker, 14, 5, 5, 5, 5), mode 4 calls MPEG2_Error with its text string,
    // modes 1 and 3 take the plain tail; final v0 is the layer pointer except on the error path.

    pair!(
        old_mpeg2_sequence_scalable_extension,
        new_mpeg2_sequence_scalable_extension,
        ssx3_ee::s13::f_003b1ee0__generated,
        a_mpeg2_sequence_scalable_extension
    );

    #[test]
    fn mpeg2_sequence_scalable_extension_boundary() {
        fakes::boundary(
            old_mpeg2_sequence_scalable_extension,
            new_mpeg2_sequence_scalable_extension,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_1ee0);
                seed_globals(c, seed);
                set_ld(c, LAYER);
                let mode_bits = seed % 4;
                let h = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
                let mut vals = vec![mode_bits, h & 0xf];
                if mode_bits == 1 {
                    vals.push(h >> 4 & 0x3fff);
                    vals.push(h >> 18 & 0x3fff);
                    vals.push(h >> 7 & 0x1f);
                    vals.push(h >> 12 & 0x1f);
                    vals.push(h >> 17 & 0x1f);
                    vals.push(h >> 22 & 0x1f);
                }
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_picture_coding_extension. -------------------------------------------------------
    // Branches: composite_display_flag 0 skips the five composite fields, 1 reads v_axis (1),
    // field_sequence (3), sub_carrier (1), burst_amplitude (7), sub_carrier_phase (8); all 16
    // base fields are stored (four f-codes, intra DC precision, picture structure, prediction
    // flags, q_scale_type/alternate_scan on the layer, repeat/chroma/progressive/composite).

    pair!(
        old_mpeg2_picture_coding_extension,
        new_mpeg2_picture_coding_extension,
        ssx3_ee::s13::f_003b20b8__generated,
        a_mpeg2_picture_coding_extension
    );

    #[test]
    fn mpeg2_picture_coding_extension_boundary() {
        fakes::boundary(
            old_mpeg2_picture_coding_extension,
            new_mpeg2_picture_coding_extension,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_20b8);
                seed_globals(c, seed);
                set_ld(c, LAYER);
                let composite = seed & 1;
                let h = seed.wrapping_mul(0x9e37_79b9) | 0x0101_0101;
                let widths = [4u32, 4, 4, 4, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1];
                let mut vals = Vec::new();
                for (i, w) in widths.iter().enumerate() {
                    let v = if i == 15 {
                        composite
                    } else {
                        (h >> ((i * 3) % 24)) & ((1u32 << w) - 1)
                    };
                    vals.push(v);
                }
                if composite != 0 {
                    vals.push(h >> 1 & 1);
                    vals.push(h >> 3 & 7);
                    vals.push(h >> 5 & 1);
                    vals.push(h >> 7 & 0x7f);
                    vals.push(h >> 11 & 0xff);
                }
                gb(c, &vals);
            },
        );
    }

    // --- MPEG2_marker_bit. ---------------------------------------------------------------------
    // Branches: none (one `MPEG2_Get_Bits(1)` call; its whole sign-extended result is returned).

    pair!(
        old_mpeg2_marker_bit,
        new_mpeg2_marker_bit,
        ssx3_ee::s13::f_003b2360__generated,
        a_mpeg2_marker_bit
    );

    #[test]
    fn mpeg2_marker_bit_boundary() {
        fakes::boundary(
            old_mpeg2_marker_bit,
            new_mpeg2_marker_bit,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_2360);
                let v = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => 0x7fff_ffff ^ seed,
                };
                gb(c, &[v]);
            },
        );
    }

    // --- MPEG2_user_data. ----------------------------------------------------------------------
    // Branches: none (one `MPEG2_next_start_code` call; its `v0` is left untouched).

    pair!(
        old_mpeg2_user_data,
        new_mpeg2_user_data,
        ssx3_ee::s13::f_003b2380__generated,
        a_mpeg2_user_data
    );

    #[test]
    fn mpeg2_user_data_boundary() {
        fakes::boundary(old_mpeg2_user_data, new_mpeg2_user_data, 8, &|c, seed| {
            prepare(c, seed, 0x003b_2380);
        });
    }

    // --- MPEG2_copyright_extension. ------------------------------------------------------------
    // Branches: none (straight-line reads: flag 1, identifier 8, original/copy 1, discarded 7,
    // marker 1, 20-bit number, marker 2, 22-bit number, marker 3, 22-bit number).

    pair!(
        old_mpeg2_copyright_extension,
        new_mpeg2_copyright_extension,
        ssx3_ee::s13::f_003b23a0__generated,
        a_mpeg2_copyright_extension
    );

    #[test]
    fn mpeg2_copyright_extension_boundary() {
        fakes::boundary(
            old_mpeg2_copyright_extension,
            new_mpeg2_copyright_extension,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_23a0);
                seed_globals(c, seed);
                let h = seed.wrapping_mul(0x9e37_79b9) | 0x0101_0101;
                gb(
                    c,
                    &[
                        h >> 3 & 1,
                        h >> 7 & 0xff,
                        h >> 11 & 1,
                        h >> 13 & 0x7f,
                        h >> 17 & 0xfffff,
                        h.rotate_left(3) & 0x3fffff,
                        h.rotate_left(9) & 0x3fffff,
                    ],
                );
            },
        );
    }

    // --- cPS2ChunkResolve_v08. -----------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: none
    // (returns 1).

    pair!(
        old_c_ps2_chunk_resolve_v08,
        new_c_ps2_chunk_resolve_v08,
        ssx3_ee::s13::f_003adc48__generated,
        a_c_ps2_chunk_resolve_v08_003adc48
    );

    #[test]
    fn c_ps2_chunk_resolve_v08_boundary() {
        fakes::boundary_mapped(
            old_c_ps2_chunk_resolve_v08,
            new_c_ps2_chunk_resolve_v08,
            8,
            &|c, seed| {
                prepare(c, seed, 0x003a_dc48);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RCMP_DECODER_ReleaseChunk. ------------------------------------------------------------
    // Branches: none (single indirect call through the word at `self + 0xc`). Fixture: whole
    // 64-bit incoming self/blk lanes, sign-extended ctx (0, positive, negative, random), target
    // at `self + 0xc`; the gated target journals all three 64-bit argument lanes.

    pair!(
        old_rcmp_decoder_release_chunk,
        new_rcmp_decoder_release_chunk,
        ssx3_ee::s13::f_003b06f8__generated,
        a_rcmp_decoder_release_chunk
    );

    #[test]
    fn rcmp_decoder_release_chunk_boundary() {
        fakes::boundary(
            old_rcmp_decoder_release_chunk,
            new_rcmp_decoder_release_chunk,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_06f8);
                let this = LAYER;
                put32(
                    c,
                    this.wrapping_add(RCMP_RELEASE_FN_OFFSET),
                    RCMP_RELEASE_TARGET,
                );
                let ctx = match seed % 4 {
                    0 => 0u32,
                    1 => 0x7fff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, this.wrapping_add(RCMP_RELEASE_CTX_OFFSET), ctx);
                let self_full = high_bits(&mut r, seed) | this as u64;
                let mut blk = full64(&mut r);
                if blk == 0 {
                    blk = seed as u64 | 1;
                }
                c.g[A0][0] = self_full;
                c.g[A1][0] = blk;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}

//! `wscriptcache_5` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-5`): the unit's static initialiser, the global-constructor
//! thunk, and the two SHP image-size helpers from `src/world/wscriptcache.cpp`.
//!
//! The static tables stay in guest RAM at their original addresses and layouts: the 56
//! 16-byte colour records at `0x00509080..0x005093ff`, the small region at
//! `0x004a5a70..0x004a5ae7` (`gp + 0x2980`), and the three 16-byte VIF MSCAL packets at
//! `0x00509400..0x0050942f`. `World_StaticInitDestroy` writes the float words directly (the
//! old body reads the same bit patterns from the `.lit4` pool), writes only the first word of
//! each two-word region record (`initE` leaves the second word untouched), and returns the
//! old live `v0` (`0xffff` on the priority exit, `0x510000` on the no-init exit, `0x509420`
//! after construction).
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit calls included), so the call logs match the generated
//! bodies'. `SHP_NormalizeBpp` lends its one-byte format header on a `0x20`-byte scratch frame
//! to `SHP_GetBpp`. `SHP_CalcImageSize` is dispatcher-shaped: it accepts its entry and its two
//! event-resume heads (`0x003b2600` next level, `0x003b2604` level test), keeps its loop state
//! in a Rust value saved in `Cpu` state across an event unwind, and reproduces the old signed
//! 32-bit multiply/divide sequence exactly.
//!
//! Floats: only raw float bit patterns are stored; no FPU arithmetic is performed.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and event back-edge delivery timing in
//! the 60 Hz boundary fixtures (native code charges no cycles, so no event is due there).
//! Kernel services: none. Held out of `TYPED`: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `World_StaticInitDestroy` (0x003a_d290).
const WORLD_STATIC_INIT_DESTROY: u32 = 0x003a_d290;
/// `SHP_NormalizeBpp` (0x003b_2528).
const SHP_NORMALIZE_BPP: u32 = 0x003b_2528;
/// `SHP_FormatFromBpp` (0x003b_3da8).
const SHP_FORMAT_FROM_BPP: u32 = 0x003b_3da8;
/// `SHP_GetBpp` (0x003b_39d8).
const SHP_GET_BPP: u32 = 0x003b_39d8;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `DEFAULT_INIT_PRIORITY` (`0xffff`): the only priority the static initialiser acts on.
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;
/// `v0` left by the priority early exit.
const PRIORITY_EXIT_V0: u64 = 0xffff;
/// `v0` left by the zero-init early exit.
const NO_INIT_EXIT_V0: u64 = 0x0051_0000;
/// `v0` left after the full construction (the last address computed for the packet tail).
const CONSTRUCT_DONE_V0: u64 = 0x0050_9420;

/// The 56 16-byte colour records at `0x00509080..0x005093ff`.
const STATIC_RECORDS: u32 = 0x0050_9080;
const STATIC_RECORD_COUNT: usize = 56;
const RECORD_STRIDE: u32 = 0x10;

/// Exact float bit patterns of the colour records in address order.
const STATIC_RECORD_WORDS: [[u32; 4]; STATIC_RECORD_COUNT] = [
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f00_0000],
    [0x3eff_eeb3, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    [0x3e04_a01b, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    [0x3e65_a6c6, 0x3f70_b2fb, 0x3f0a_e1ac, 0x39d3_49bf],
    [0x3eee_2fbe, 0x3ea4_b685, 0x3f7e_8d54, 0x0000_0000],
    [0x3e36_323c, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    [0x3ee1_e18f, 0x3ed3_e8de, 0x3ea4_6aa1, 0x3ee1_309c],
    [0x3f00_4157, 0x3e7e_75bc, 0x3f80_0000, 0x3f80_0000],
    [0x3e8d_c24c, 0x3f23_ba56, 0x3e09_75f3, 0x0000_0000],
    [0x3f64_c5da, 0x3f06_bead, 0x3f01_512f, 0x3f5e_6517],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f0c_cccd, 0x3f08_f5c3, 0x3f0c_cccd],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    [0x3f80_0000, 0x3f48_665e, 0x3d7c_cd10, 0x3d23_3376],
    [0x3f80_0000, 0x3f80_0000, 0x3f4c_7fdc, 0x0000_0000],
    [0x3f7d_198b, 0x3f6c_4d01, 0x3eaf_ad08, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f4c_3255, 0x0000_0000],
    [0x3f80_0000, 0x3f6c_19b1, 0x3eaf_0004, 0x0000_0000],
    [0x3f80_0000, 0x3f48_e64b, 0x3d78_0022, 0x3d26_6666],
    [0x3f80_0000, 0x3f4c_cccd, 0x3ee6_6666, 0x3f80_0000],
    [0x3f80_0000, 0x3ea8_0022, 0x3f80_0000, 0x3eb5_332b],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f5c_800f, 0x3ec3_32f0, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3ea6_1cbd, 0x3f80_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    [0x3f33_6178, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f48_690e, 0x3d7b_84dc, 0x3d29_d51b],
    [0x3f80_0000, 0x3ea6_5626, 0x3f80_0000, 0x3eb4_a255],
    [0x3f80_0000, 0x3f80_0000, 0x3f4c_386d, 0x0000_0000],
    [0x3f80_0000, 0x3efc_ccab, 0x3f80_0000, 0x3efb_ccd1],
    [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    [0x3f80_0000, 0x3f4c_cccd, 0x3f80_0000, 0x3f4c_cccd],
    [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    [0x3f80_0000, 0x3ea7_995f, 0x3f80_0000, 0x3eb5_3309],
    [0x3f80_0000, 0x3f80_0000, 0x3d79_db23, 0x3d1f_be77],
    [0x3f80_0000, 0x3f80_0000, 0x3f4c_ccab, 0x0000_0000],
    [0x3f80_0000, 0x3f75_7ffa, 0x3f1d_47f1, 0x0000_0000],
    [0x3f80_0000, 0x3f6d_b329, 0x3eae_1262, 0x0000_0000],
    [0x3f80_0000, 0x3f5f_b2ff, 0x3e7f_4cf5, 0x3c8f_ffbd],
    [0x3f80_0000, 0x3f48_ccbc, 0x3d7b_3312, 0x3d21_9978],
    [0x3f80_0000, 0x0000_0000, 0x3f80_0000, 0x0000_0000],
    [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
];

/// `D_004A5A70` / `D_004A5A74`: cleared words.
const REGION_ZERO_A: u32 = 0x004a_5a70;
const REGION_ZERO_B: u32 = 0x004a_5a74;
/// `D_004A5A78`..`D_004A5AE0`: 14 two-word records, only their first word initialised.
const REGION_INDEX_RECORDS: u32 = 0x004a_5a78;
const REGION_RECORD_STRIDE: u32 = 0x08;
const REGION_RECORD_COUNT: u32 = 14;

/// The three shared VIF MSCAL packets at `0x00509400..0x0050942f`.
const MSCAL_2400_PACKET: u32 = 0x0050_9400;
const MSCAL_2270_PACKET: u32 = 0x0050_9410;
const MSCAL_22C8_PACKET: u32 = 0x0050_9420;
const VIF_MSCAL: u32 = 0x1400_0000;
const MICROCODE_2400: u32 = 0x2400;
const MICROCODE_2270: u32 = 0x2270;
const MICROCODE_22C8: u32 = 0x22c8;

/// `SHP_CalcImageSize` entry, its two event-resume heads and its end.
const SHP_CALC_IMAGE_SIZE_ENTRY: u32 = 0x003b_2558;
const SHP_CALC_IMAGE_SIZE_NEXT_LEVEL: u32 = 0x003b_2600;
const SHP_CALC_IMAGE_SIZE_LEVEL: u32 = 0x003b_2604;
const SHP_CALC_IMAGE_SIZE_END: u32 = 0x003b_2684;
/// Largest pixel count (`w * h`) an image may have.
const SHP_MAX_PIXELS: i64 = 1_000_000_000;
/// Largest valid width or height (`0x10000`).
const SHP_MAX_DIMENSION: i64 = 0x10000;
/// 16-byte alignment mask (`~0xf` as the old `subu`/`and` pair forms it).
const ALIGN_MASK: u64 = 0xffff_ffff_ffff_fff0;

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

/// Run `f` with a scratch stack frame of `size` bytes below `sp` and restore `sp` afterwards.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Write one 32-bit table word at `addr`.
fn write_word(c: &mut Cpu, addr: u32, value: u32) {
    c.sw(addr, value as u64);
}

/// Write one shared VIF MSCAL packet: a zero doubleword and a VIF MSCAL of `microcode`.
fn write_vif_mscal_packet(c: &mut Cpu, packet: u32, microcode: u32) {
    c.sd(packet, 0);
    let vif = VIF_MSCAL | (microcode >> 3);
    c.sd(packet.wrapping_add(8), (vif as u64) << 32);
}

// --- World_StaticInitDestroy (0x003ad290). -----------------------------------------------------

/// `void World_StaticInitDestroy(int init, int priority)` (0x3ad290): the unit's static
/// initialiser. Acts only when the whole 64-bit `priority` equals `0xffff`; a zero whole
/// 64-bit `init` leaves the tables alone, otherwise it fills the 56 colour records, zeros
/// `0x004a5a70`/`0x004a5a74`, gives the 14 two-word records their index byte/word, and builds
/// the three VIF MSCAL packets. Returns the live `v0` the old body leaves.
pub fn world_static_init_destroy(c: &mut Cpu, init_full: u64, priority_full: u64) -> u64 {
    if priority_full != DEFAULT_INIT_PRIORITY {
        return PRIORITY_EXIT_V0;
    }
    if init_full == 0 {
        return NO_INIT_EXIT_V0;
    }
    for (index, words) in STATIC_RECORD_WORDS.iter().enumerate() {
        let base = STATIC_RECORDS.wrapping_add(RECORD_STRIDE * index as u32);
        for (field, &word) in words.iter().enumerate() {
            write_word(c, base.wrapping_add(4 * field as u32), word);
        }
    }
    write_word(c, REGION_ZERO_A, 0);
    write_word(c, REGION_ZERO_B, 0);
    for n in 0..REGION_RECORD_COUNT {
        // initE(p, n): the byte is n, then the word keeps its low byte and ORs in n << 8.
        let record = REGION_INDEX_RECORDS.wrapping_add(REGION_RECORD_STRIDE * n);
        write_word(c, record, n | (n << 8));
    }
    write_vif_mscal_packet(c, MSCAL_2400_PACKET, MICROCODE_2400);
    write_vif_mscal_packet(c, MSCAL_2270_PACKET, MICROCODE_2270);
    write_vif_mscal_packet(c, MSCAL_22C8_PACKET, MICROCODE_22C8);
    CONSTRUCT_DONE_V0
}

// --- World_GlobalCtors (0x003adda0). -----------------------------------------------------------

/// `void World_GlobalCtors(void)` (0x3adda0): run the unit's static initialiser with
/// `World_StaticInitDestroy(1, 0xffff)` and return its whole `v0`.
pub fn world_global_ctors(c: &mut Cpu) -> R<u64> {
    call_full(
        c,
        WORLD_STATIC_INIT_DESTROY,
        [1, DEFAULT_INIT_PRIORITY, 0, 0, 0, 0, 0, 0],
    )
}

// --- SHP_NormalizeBpp (0x003b2528). ------------------------------------------------------------

/// `int SHP_NormalizeBpp(int bpp)` (0x3b2528): map a requested pixel depth to the depth its SHP
/// format stores (0 means 32; 15/16 map to 15, which `SHP_CalcImageSize` treats as 16, unknown
/// depths to 0) by writing the format byte onto a stack header and asking `SHP_GetBpp`.
pub fn shp_normalize_bpp(c: &mut Cpu, bpp_full: u64) -> R<u64> {
    let bpp = if bpp_full == 0 { 0x20 } else { bpp_full };
    let format = call_full(c, SHP_FORMAT_FROM_BPP, [bpp, 0, 0, 0, 0, 0, 0, 0])?;
    with_frame(c, 0x20, |c, header| {
        c.sb(header, format);
        call_full(c, SHP_GET_BPP, [sx(header), 0, 0, 0, 0, 0, 0, 0])
    })
}

// --- SHP_CalcImageSize (0x003b2558). -----------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct CalcImageSizeState {
    ra: u64,
    w: u64,
    h: u64,
    bpp: u64,
    max_level: u64,
    total: u64,
    level: u64,
}

#[derive(Clone, Copy)]
enum CalcImageSizeStage {
    NextLevel,
    Level,
}

/// `int SHP_CalcImageSize(int w, int h, int bpp, int maxLevel)` (0x3b2558): the byte size of an
/// image's pixel chain at the normalised depth (15 counts as 16 bits), with mip levels
/// `0..=maxLevel`, rows rounded up to whole bytes, levels after the first 16-byte aligned, and
/// the chain stopping at a 1x1 level. Returns 0 for a dimension outside `1..=0x10000`, more
/// than 10^9 pixels (the old signed 32-bit product), or an unknown depth. Dispatcher-shaped:
/// resumes at `0x003b2600` (next level) and `0x003b2604` (level test) after an event unwind.
pub fn shp_calc_image_size(c: &mut Cpu) -> R<Option<(u64, u64)>> {
    let head = c.pc;
    let mut state: CalcImageSizeState;
    let mut stage: CalcImageSizeStage;
    match head {
        SHP_CALC_IMAGE_SIZE_ENTRY => {
            let ra = c.g[RA][0];
            let w_full = arg64(c, 0);
            let h_full = arg64(c, 1);
            let fmt_full = arg64(c, 2);
            let max_level = arg64(c, 3);
            let norm = call_full(c, SHP_NORMALIZE_BPP, [fmt_full, 0, 0, 0, 0, 0, 0, 0])?;
            let bpp = if (norm ^ 0xf) != 0 { norm } else { 0x10 };
            state = CalcImageSizeState {
                ra,
                w: w_full,
                h: h_full,
                bpp,
                max_level,
                total: 0,
                level: 0,
            };
            // Width outside 1..=0x10000: sign-extended (w - 1) > 0xffff unsigned.
            if sx((state.w as u32).wrapping_sub(1)) > 0xffff {
                return Ok(Some((0, ra)));
            }
            if (state.h as i64) <= 0 {
                return Ok(Some((0, ra)));
            }
            if SHP_MAX_DIMENSION < (state.h as i64) {
                return Ok(Some((0, ra)));
            }
            // The old `mult` leaves the sign-extended low 32 bits of the signed product.
            let pixels = (state.w as i32).wrapping_mul(state.h as i32) as i64;
            if SHP_MAX_PIXELS < pixels {
                return Ok(Some((0, ra)));
            }
            let fmt_id = call_full(c, SHP_FORMAT_FROM_BPP, [norm, 0, 0, 0, 0, 0, 0, 0])?;
            if fmt_id == 0 {
                return Ok(Some((0, ra)));
            }
            stage = CalcImageSizeStage::Level;
        }
        SHP_CALC_IMAGE_SIZE_NEXT_LEVEL => {
            state = *c.state::<CalcImageSizeState>();
            stage = CalcImageSizeStage::NextLevel;
        }
        SHP_CALC_IMAGE_SIZE_LEVEL => {
            state = *c.state::<CalcImageSizeState>();
            stage = CalcImageSizeStage::Level;
        }
        _ => {
            c.jump_out(head, SHP_CALC_IMAGE_SIZE_ENTRY, SHP_CALC_IMAGE_SIZE_END);
            return Ok(None);
        }
    }

    loop {
        match stage {
            CalcImageSizeStage::NextLevel => {
                state.level = sx((state.level as u32).wrapping_add(1));
                stage = CalcImageSizeStage::Level;
            }
            CalcImageSizeStage::Level => {
                let shift = (state.level as u32) & 31;
                let lw_i = ((state.w as u32) as i32) >> shift;
                let past_last = (state.max_level as i64) < (state.level as i64);
                if past_last {
                    return Ok(Some((state.total, state.ra)));
                }
                let lh_i = ((state.h as u32) as i32) >> shift;
                let lw = sx(lw_i as u32);
                let lh = sx(lh_i as u32);
                let a1 = if 0 < (lw as i64) { lw } else { 1 };
                let a2 = if 0 < (lh as i64) { lh } else { 1 };
                if state.total != 0 {
                    let aligned = sx((state.total as u32).wrapping_add(0xf));
                    state.total = aligned & ALIGN_MASK;
                }
                // Row bytes: signed truncating division of (lw * bpp) by 8.
                let low_prod = (a1 as i32).wrapping_mul(state.bpp as i32);
                let a0 = sx((low_prod as u32).wrapping_add(0x7));
                let non_negative = -1i64 < (a0 as i64);
                let plus14 = sx((low_prod as u32).wrapping_add(0xe));
                let adjusted = if non_negative { a0 } else { plus14 };
                let row_bytes = sx((((adjusted as u32) as i32) >> 3) as u32);
                let bytes = (row_bytes as i32).wrapping_mul(a2 as i32);
                let wide = a1 != 1;
                state.total = sx((bytes as u32).wrapping_add(state.total as u32));
                if wide {
                    if event_due(c) {
                        *c.state::<CalcImageSizeState>() = state;
                        if back_edge_unwinds(c, SHP_CALC_IMAGE_SIZE_NEXT_LEVEL) {
                            return Ok(None);
                        }
                    }
                    stage = CalcImageSizeStage::NextLevel;
                    continue;
                }
                if a2 != a1 {
                    state.level = sx((state.level as u32).wrapping_add(1));
                    if event_due(c) {
                        *c.state::<CalcImageSizeState>() = state;
                        if back_edge_unwinds(c, SHP_CALC_IMAGE_SIZE_LEVEL) {
                            return Ok(None);
                        }
                    }
                    stage = CalcImageSizeStage::Level;
                    continue;
                }
                return Ok(Some((state.total, state.ra)));
            }
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_r_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        done_u64(c, ra, v);
    }
}

fn a_world_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_static_init_destroy(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, v);
}

fn a_world_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_global_ctors(c);
    done_r_u64(c, ra, r);
}

fn a_shp_normalize_bpp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_normalize_bpp(c, arg64(c, 0));
    done_r_u64(c, ra, r);
}

fn a_shp_calc_image_size(c: &mut Cpu) {
    if let Ok(Some((v, ra))) = shp_calc_image_size(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_d290,
        a_world_static_init_destroy,
        "World_StaticInitDestroy",
    ),
    (0x003a_dda0, a_world_global_ctors, "World_GlobalCtors"),
    (0x003b_2528, a_shp_normalize_bpp, "SHP_NormalizeBpp"),
    (0x003b_2558, a_shp_calc_image_size, "SHP_CalcImageSize"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache_5`).
    const GATE: u32 = DATA + 0x43a0;
    const MAGIC: u32 = 0x5e30_000f;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, image: bool) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        if image {
            elf_image(c);
        }
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callee. --------------------------------------------------------------------

    fn fake_world_static_init_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_static_init_destroy),
                ssx3_ee::s13::f_003ad290__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, WORLD_STATIC_INIT_DESTROY, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AD290),
                fake_world_static_init_destroy,
                prev_cell(fake_world_static_init_destroy),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Wrappers storing each result in RESULT. -----------------------------------------------

    macro_rules! wrapper {
        ($old:ident, $new:ident, $generated:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                $generated(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    wrapper!(
        old_world_static_init_destroy,
        new_world_static_init_destroy,
        ssx3_ee::s13::f_003ad290__generated,
        a_world_static_init_destroy
    );
    wrapper!(
        old_world_global_ctors,
        new_world_global_ctors,
        ssx3_ee::s13::f_003adda0__generated,
        a_world_global_ctors
    );
    wrapper!(
        old_shp_normalize_bpp,
        new_shp_normalize_bpp,
        ssx3_ee::s13::f_003b2528__generated,
        a_shp_normalize_bpp
    );
    wrapper!(
        old_shp_calc_image_size,
        new_shp_calc_image_size,
        ssx3_ee::s13::f_003b2558__generated,
        a_shp_calc_image_size
    );

    // --- World_StaticInitDestroy. ---------------------------------------------------------------
    // Branches reached over the 32 seeds (seed % 8): priority != 0xffff (4, 5, 6, 7) returns
    // 0xffff; priority == 0xffff and init == 0 (0) returns 0x510000; priority == 0xffff and
    // init nonzero (1, 2, 3) runs the full construction and returns 0x509420. The fixture loads
    // the game image (the 69 `.lit4` words old body reads) and randomises both destination
    // regions, so every colour word, both cleared words, all 14 index words, the preserved
    // second words and the three packets are checked. No branches are unreachable.

    #[test]
    fn world_static_init_destroy_boundary() {
        const ENTRY: u32 = 0x003a_d290;
        fakes::boundary_mapped(
            old_world_static_init_destroy,
            new_world_static_init_destroy,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY, true);
                crate::difftest::colour_pool(c, 0x004a_0d44, |k| STATIC_RECORD_WORDS[k / 4][k % 4]);
                fill(c, &mut r, 0x0050_9080, 0x3c0 / 4);
                fill(c, &mut r, 0x004a_5a70, 0x78 / 4);
                let (init, priority) = match seed % 8 {
                    0 => (0u64, 0xffffu64),
                    1 => (0x0000_0001_0000_0000u64, 0xffffu64),
                    2 => ((r.next_u32() as u64) | 1, 0xffffu64),
                    3 => (full64(&mut r), 0xffffu64),
                    4 => (1u64, 0x1234u64),
                    5 => (1u64, 0x0000_0001_0000_ffffu64),
                    6 => (0u64, 0u64),
                    _ => (full64(&mut r), full64(&mut r)),
                };
                c.g[A0][0] = init;
                c.g[A1][0] = priority;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_GlobalCtors. ---------------------------------------------------------------------
    // Straight line: sets a0=1, a1=0xffff and forwards to World_StaticInitDestroy (the gated
    // fake); the return value passes through. No internal branches; callee unwind is not reached
    // by the deterministic boundary oracle.

    #[test]
    fn world_global_ctors_boundary() {
        const ENTRY: u32 = 0x003a_dda0;
        fakes::boundary(
            old_world_global_ctors,
            new_world_global_ctors,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY, false);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SHP_NormalizeBpp. ----------------------------------------------------------------------
    // Branches: depth 0 (treated as 32) and nonzero; the nested SHP_FormatFromBpp cases 4, 8,
    // 15/16/555/1555, 32/8888, 17/1/556/24/99 and noncanonical whole lanes; the one-byte header
    // path through SHP_GetBpp with the game image table. All branches of the body are reached.

    #[test]
    fn shp_normalize_bpp_boundary() {
        const ENTRY: u32 = 0x003b_2528;
        fakes::boundary(
            old_shp_normalize_bpp,
            new_shp_normalize_bpp,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY, true);
                let bpp = match seed % 16 {
                    0 => 0u64,
                    1 => 4,
                    2 => 8,
                    3 => 15,
                    4 => 16,
                    5 => 24,
                    6 => 32,
                    7 => 555,
                    8 => 1555,
                    9 => 8888,
                    10 => 17,
                    11 => 1,
                    12 => 556,
                    13 => 0x0000_0001_0000_0004u64,
                    14 => 0x0000_0001_0000_0000u64 | r.next_u32() as u64,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = bpp;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SHP_CalcImageSize. ---------------------------------------------------------------------
    // Branches reached by the case table: bad width (0, 0x10001, 0xffffffff, high-only w),
    // no height (0, negative whole 64-bit), too tall (0x10001, >0x10000 whole), max valid
    // dimensions, pixel rejects (0x8000 x 0x8000) and exact 10^9, low-32 pixel-product
    // overflow, unknown depth (24, 99), whole-64 maxLevel negative/high-only/positive-huge,
    // maxLevel 0 / 1 / 5 / 17, 1x1 break, wide next-level back edge, 1-pixel-wide level back
    // edge, shifted values clamping to 1, later-level 16-byte alignment and zero total, all
    // known depths (0, 4, 8, 15, 16, 32, 555, 1555, 8888) and noncanonical whole lanes in all
    // four arguments. Not reached: event deliveries at the back edges (60 Hz fixture charges
    // no cycles), non-entry resumes and the negative division tweak (real depths are positive).

    const CALC_CASES: &[(u64, u64, u64, u64)] = &[
        (0, 4, 4, 0),
        (0x10001, 4, 4, 0),
        (0xffff_ffff, 4, 4, 0),
        (0x0000_0001_0000_0000, 4, 4, 0),
        (8, 0, 4, 0),
        (8, 0xffff_ffff_ffff_fff0, 4, 0),
        (8, 0x0000_0001_0000_0001, 4, 0),
        (8, 0x10001, 4, 0),
        (8, 0x10000, 4, 0),
        (0x8000, 0x8000, 16, 0),
        (31250, 32000, 16, 0),
        (31250, 32000, 32, 0),
        (0x10000, 0x10000, 16, 1),
        (8, 8, 24, 0),
        (8, 8, 99, 0),
        (8, 8, 4, 0xffff_ffff_ffff_ffff),
        (8, 8, 4, 0xffff_ffff_0000_0000),
        (8, 8, 4, 0x0000_0001_0000_0000),
        (8, 8, 4, 0),
        (1, 1, 4, 5),
        (1, 1, 4, 0),
        (2, 1, 4, 5),
        (1, 4, 4, 5),
        (1, 8, 4, 5),
        (8, 1, 4, 5),
        (4, 4, 8, 5),
        (3, 5, 15, 5),
        (4, 4, 16, 5),
        (4, 4, 0, 5),
        (4, 4, 555, 5),
        (4, 4, 1555, 5),
        (4, 4, 8888, 5),
        (4, 4, 32, 5),
        (4, 4, 4, 5),
        (4, 4, 0x0000_0001_0000_0004, 5),
        (2, 2, 4, 0),
        (2, 2, 4, 1),
        (4, 2, 4, 5),
        (2, 4, 4, 5),
        (65536, 1, 4, 17),
        (1, 65536, 4, 17),
        (65536, 65536, 4, 17),
        (0x0000_0001_0000_0005, 4, 4, 2),
        (8, 0xffff_ffff_0000_0004, 4, 0),
        (4, 4, 4, 0x7fff_ffff_ffff_ffff),
    ];

    #[test]
    fn shp_calc_image_size_boundary() {
        const ENTRY: u32 = 0x003b_2558;
        fakes::boundary(
            old_shp_calc_image_size,
            new_shp_calc_image_size,
            CALC_CASES.len() as u32,
            &|c, seed| {
                prepare(c, seed, ENTRY, true);
                let (w, h, fmt, max_level) = CALC_CASES[(seed as usize) % CALC_CASES.len()];
                c.g[A0][0] = w;
                c.g[A1][0] = h;
                c.g[A2][0] = fmt;
                c.g[A3][0] = max_level;
            },
        );
    }
}

//! `particle_16` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-16`): `BezierPatchCache_Init`.
//!
//! `BezierPatchCache_Init` (0x00372b78) initialises the 4x4, 6x6 and 8x8 Bezier patch caches in
//! guest RAM at their original layout: the three record arrays (records at `+0x18`), free-list
//! buffers and lists (`+0x24`/`+0x30`, counters `+0x3c`), position arrays (`+0x48`), UV arrays
//! (`+0x54`/`+0x60`), the basis tables (`+0x70`/`+0xb0`/`+0x110`) and their pointers/orders
//! (`+0x190`/`+0x19c`), the optional normal caches (`+0x1b4`, free buffers/lists/counters
//! `+0x1c0`/`+0x1cc`/`+0x1d8`) and the derivative basis tables (`+0x1f0`/`+0x230`/`+0x290`) with
//! their pointers (`+0x310`). The only guest calls are the named allocator (`0x00317e30`) and
//! `MEM_fill` (`0x003e6448`), both kept as calls by address through the generated wrappers.
//!
//! The whole 64-bit count registers are preserved for the signed `<= 0`/loop comparisons the
//! old body makes on `n4`/`n6`/`n8`/`nn4`/`nn6`; `nn8` is spilled with `sw` and reloaded with
//! `lw`, so its high half is dropped and the low word sign-extended, as in the old frame.
//!
//! Floats: the basis and derivative-basis rows run on [`FpuF32`] in the old
//! `cvt.s.w`/`mul.s`/`add.s` order (`t = i * step`, `t^3 = t^2 * t`, `3t^2 = t * (t * 3)`), and are
//! written to the tables as the old `lq`/`sq` 16-byte rows (16-byte-aligned stores).
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, the
//! stack copies of the cache slot addresses, the empty `new[]` element-constructor loops (they
//! touch only counters and cycles), the old body's GPR/FPU leftovers, stale argument lanes for
//! callees that ignore them (the stale `a3` of the `MEM_fill` calls), and event back-edge timing
//! (native code charges no cycles; the 60 Hz boundary fixtures never make an event due, though
//! the loop heads are kept). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator new(size, name, 0, 0)` (the named allocator, 0x0031_7e30).
const BPC_NEW: u32 = 0x0031_7e30;
/// `MEM_fill(ptr, value, size)` (0x003e_6448).
const BPC_MEM_FILL: u32 = 0x003e_6448;

// --- BezierPatchCache layout. ------------------------------------------------------------------

/// `cacheSize[3]` at `+0x00`.
const CACHE_SIZE: u32 = 0x00;
/// `m4x4CacheRecord`, `m6x6CacheRecord`, `m8x8CacheRecord` at `+0x0c`.
const CACHE_REC_BUF: u32 = 0x0c;
/// `records[3]` at `+0x18`.
const CACHE_RECORDS: u32 = 0x18;
/// `freeBuf4/6/8` at `+0x24`.
const CACHE_FREE_BUF: u32 = 0x24;
/// `freeList[3]` at `+0x30`.
const CACHE_FREE_LIST: u32 = 0x30;
/// `freeListSP[3]` at `+0x3c`.
const CACHE_FREE_SP: u32 = 0x3c;
/// `pts4/6/8` at `+0x48`.
const CACHE_PTS: u32 = 0x48;
/// `uvA4/6/8` at `+0x54`.
const CACHE_UV_A: u32 = 0x54;
/// `uvB4/6/8` at `+0x60`.
const CACHE_UV_B: u32 = 0x60;
/// Basis tables: 4, 6 and 8 rows of `0x10` bytes at `+0x70`, `+0xb0`, `+0x110`.
const CACHE_BASIS4: u32 = 0x70;
const CACHE_BASIS6: u32 = 0xb0;
const CACHE_BASIS8: u32 = 0x110;
/// `basis[3]` pointers at `+0x190`.
const CACHE_BASIS: u32 = 0x190;
/// `order[3]` at `+0x19c`.
const CACHE_ORDER: u32 = 0x19c;
/// `nrmCacheSize[3]` at `+0x1a8`.
const CACHE_NRM_SIZE: u32 = 0x1a8;
/// `nrm4/6/8` at `+0x1b4`.
const CACHE_NRM: u32 = 0x1b4;
/// `nrmFreeBuf4/6/8` at `+0x1c0`.
const CACHE_NRM_FREE_BUF: u32 = 0x1c0;
/// `nrmFreeList[3]` at `+0x1cc`.
const CACHE_NRM_FREE_LIST: u32 = 0x1cc;
/// `nrmFreeListSP[3]` at `+0x1d8`.
const CACHE_NRM_FREE_SP: u32 = 0x1d8;
/// Derivative basis tables at `+0x1f0`, `+0x230`, `+0x290`.
const CACHE_DBASIS4: u32 = 0x1f0;
const CACHE_DBASIS6: u32 = 0x230;
const CACHE_DBASIS8: u32 = 0x290;
/// `dbasis[3]` pointers at `+0x310`.
const CACHE_DBASIS: u32 = 0x310;

/// Allocation names (`D_00492728` .. `D_00492868`).
const NAME_REC4: u32 = 0x0049_2728;
const NAME_REC6: u32 = 0x0049_2738;
const NAME_REC8: u32 = 0x0049_2748;
const NAME_FREE4: u32 = 0x0049_2758;
const NAME_FREE6: u32 = 0x0049_2768;
const NAME_FREE8: u32 = 0x0049_2778;
const NAME_PTS4: u32 = 0x0049_2788;
const NAME_PTS6: u32 = 0x0049_2798;
const NAME_PTS8: u32 = 0x0049_27a8;
const NAME_UV_A4: u32 = 0x0049_27b8;
const NAME_UV_A6: u32 = 0x0049_27c8;
const NAME_UV_A8: u32 = 0x0049_27d8;
const NAME_UV_B4: u32 = 0x0049_27e8;
const NAME_UV_B6: u32 = 0x0049_27f8;
const NAME_UV_B8: u32 = 0x0049_2808;
const NAME_NRM4: u32 = 0x0049_2818;
const NAME_NRM6: u32 = 0x0049_2828;
const NAME_NRM8: u32 = 0x0049_2838;
const NAME_NRM_FREE4: u32 = 0x0049_2848;
const NAME_NRM_FREE6: u32 = 0x0049_2858;
const NAME_NRM_FREE8: u32 = 0x0049_2868;

/// `gp`-relative basis/derivative step constants (`1/3`, `1/5`, `1/7`).
const GP_BASIS4_STEP: u32 = 0x2810;
const GP_BASIS6_STEP: u32 = 0x280c;
const GP_BASIS8_STEP: u32 = 0x2808;
const GP_DBASIS4_STEP: u32 = 0x2804;
const GP_DBASIS6_STEP: u32 = 0x2800;
const GP_DBASIS8_STEP: u32 = 0x27fc;

/// Loop back-edge heads at which the old body delivers due events.
const HEAD_FREE4: u32 = 0x0037_2cf0;
const HEAD_FREE6: u32 = 0x0037_2db8;
const HEAD_FREE8: u32 = 0x0037_2de8;
const HEAD_BASIS4: u32 = 0x0037_3248;
const HEAD_BASIS6: u32 = 0x0037_3298;
const HEAD_BASIS8: u32 = 0x0037_32e8;
const HEAD_RECORD_OUTER: u32 = 0x0037_3370;
const HEAD_RECORD_INNER: u32 = 0x0037_3398;
const HEAD_NRM_FREE4: u32 = 0x0037_35d8;
const HEAD_NRM_FREE6: u32 = 0x0037_3608;
const HEAD_NRM_FREE8: u32 = 0x0037_3640;
const HEAD_DBASIS4: u32 = 0x0037_3688;
const HEAD_DBASIS6: u32 = 0x0037_36e8;
const HEAD_DBASIS8: u32 = 0x0037_3748;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The named allocator call; returns the low word of its pointer (it is stored with `sw` and
/// reloaded with `lw`).
fn alloc(c: &mut Cpu, size: u32, name: u32) -> R<u32> {
    gcall(c, BPC_NEW, [size, name])
}

/// `MEM_fill(ptr, 0, size)`.
fn mem_fill(c: &mut Cpu, ptr: u32, size: u32) -> R<()> {
    gcall(c, BPC_MEM_FILL, [ptr, 0, size])?;
    Ok(())
}

/// `list[sp++] = i` for `i` in `0..count`, re-reading the list and counter words each round.
fn fill_free_list(c: &mut Cpu, this: u32, list_off: u32, sp_off: u32, count: i64, head: u32) {
    if count <= 0 {
        return;
    }
    let mut i: i32 = 0;
    loop {
        let sp = rd32(c, this.wrapping_add(sp_off));
        let list = rd32(c, this.wrapping_add(list_off));
        let addr = list.wrapping_add(sp.wrapping_mul(4));
        let next_sp = sp.wrapping_add(1);
        wr32(c, addr, i as u32);
        wr32(c, this.wrapping_add(sp_off), next_sp);
        i = i.wrapping_add(1);
        if (i as i64) < count {
            if event_due(c) {
                deliver_event_here(c, head);
            }
            continue;
        }
        return;
    }
}

/// Basis rows `(t^3, t^2, t, 1)` at `dest`, `t = i * step`; the row is written like the old
/// `lq`/`sq` store (16-byte aligned).
fn write_basis_rows(c: &mut Cpu, this: u32, off: u32, step: FpuF32, rows: u32, head: u32) {
    let mut dest = this.wrapping_add(off);
    for i in 0..rows {
        let fi = FpuF32::from_i32(i as i32);
        let t = fi * step;
        let t2 = t * t;
        let t3 = t2 * t;
        let row = (t3.0 as u128)
            | ((t2.0 as u128) << 32)
            | ((t.0 as u128) << 64)
            | ((FpuF32::ONE.0 as u128) << 96);
        c.bus.write128(dest, row);
        dest = dest.wrapping_add(0x10);
        if i + 1 < rows && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Derivative-basis rows `(3t^2, 2t, 1, 0)` at `dest`, `t = i * step`.
fn write_dbasis_rows(c: &mut Cpu, this: u32, off: u32, step: FpuF32, rows: u32, head: u32) {
    let three = FpuF32::from_f32(3.0);
    let mut dest = this.wrapping_add(off);
    for i in 0..rows {
        let fi = FpuF32::from_i32(i as i32);
        let t = fi * step;
        let three_t = t * three;
        let two_t = t + t;
        let three_t2 = t * three_t;
        let row =
            (three_t2.0 as u128) | ((two_t.0 as u128) << 32) | ((FpuF32::ONE.0 as u128) << 64);
        c.bus.write128(dest, row);
        dest = dest.wrapping_add(0x10);
        if i + 1 < rows && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

// --- BezierPatchCache_Init (0x00372b78). ------------------------------------------------------

/// `void BezierPatchCache_Init(BezierPatchCache* self, int n4, int n6, int n8, int nn4,
/// int nn6, int nn8)` (0x372b78): allocate and initialise the patch cache arrays, build the
/// three basis and derivative-basis tables, and return `self + 0x1f0` (the old body's leftover
/// `v0`).
pub fn bezier_patch_cache_init(
    c: &mut Cpu,
    this: u32,
    n4_full: u64,
    n6_full: u64,
    n8_full: u64,
    nn4_full: u64,
    nn6_full: u64,
    nn8_full: u64,
) -> R<u64> {
    let n4 = n4_full as u32;
    let n6 = n6_full as u32;
    let n8 = n8_full as u32;
    let nn4 = nn4_full as u32;
    let nn6 = nn6_full as u32;
    // `nn8` is spilled with `sw` at entry and reloaded with `lw`: only its low word survives,
    // sign-extended.
    let nn8 = nn8_full as u32;
    let n4_s = n4_full as i64;
    let n6_s = n6_full as i64;
    let n8_s = n8_full as i64;
    let nn4_s = nn4_full as i64;
    let nn6_s = nn6_full as i64;
    let nn8_s = (nn8 as i32) as i64;

    // Cache sizes, then records/free lists.
    wr32(c, this.wrapping_add(CACHE_SIZE), n4);
    wr32(c, this.wrapping_add(CACHE_SIZE + 4), n6);
    wr32(c, this.wrapping_add(CACHE_SIZE + 8), n8);

    let rec4_size = n4.wrapping_mul(0xc);
    let rec6_size = n6.wrapping_mul(0xc);
    let rec8_size = n8.wrapping_mul(0xc);

    let rec4 = alloc(c, rec4_size, NAME_REC4)?;
    wr32(c, this.wrapping_add(CACHE_REC_BUF), rec4);
    let rec6 = alloc(c, rec6_size, NAME_REC6)?;
    wr32(c, this.wrapping_add(CACHE_REC_BUF + 4), rec6);
    let rec8 = alloc(c, rec8_size, NAME_REC8)?;

    let stored_rec6 = rd32(c, this.wrapping_add(CACHE_REC_BUF + 4));
    let stored_rec4 = rd32(c, this.wrapping_add(CACHE_REC_BUF));
    wr32(c, this.wrapping_add(CACHE_RECORDS + 4), stored_rec6);
    wr32(c, this.wrapping_add(CACHE_RECORDS + 8), rec8);
    wr32(c, this.wrapping_add(CACHE_REC_BUF + 8), rec8);
    wr32(c, this.wrapping_add(CACHE_RECORDS), stored_rec4);

    let fill4_ptr = rd32(c, this.wrapping_add(CACHE_REC_BUF));
    mem_fill(c, fill4_ptr, rec4_size)?;
    let fill6_ptr = rd32(c, this.wrapping_add(CACHE_REC_BUF + 4));
    mem_fill(c, fill6_ptr, rec6_size)?;
    let fill8_ptr = rd32(c, this.wrapping_add(CACHE_REC_BUF + 8));
    mem_fill(c, fill8_ptr, rec8_size)?;

    let free4_size = n4 << 2;
    let free6_size = n6 << 2;
    let free8_size = n8 << 2;
    let free4 = alloc(c, free4_size, NAME_FREE4)?;
    wr32(c, this.wrapping_add(CACHE_FREE_BUF), free4);
    let free6 = alloc(c, free6_size, NAME_FREE6)?;
    wr32(c, this.wrapping_add(CACHE_FREE_BUF + 4), free6);
    let free8 = alloc(c, free8_size, NAME_FREE8)?;

    let stored_free4 = rd32(c, this.wrapping_add(CACHE_FREE_BUF));
    let stored_free6 = rd32(c, this.wrapping_add(CACHE_FREE_BUF + 4));
    wr32(c, this.wrapping_add(CACHE_FREE_LIST), stored_free4);
    wr32(c, this.wrapping_add(CACHE_FREE_LIST + 4), stored_free6);
    wr32(c, this.wrapping_add(CACHE_FREE_LIST + 8), free8);
    wr32(c, this.wrapping_add(CACHE_FREE_BUF + 8), free8);
    wr32(c, this.wrapping_add(CACHE_FREE_SP), 0);
    wr32(c, this.wrapping_add(CACHE_FREE_SP + 4), 0);
    wr32(c, this.wrapping_add(CACHE_FREE_SP + 8), 0);
    fill_free_list(c, this, CACHE_FREE_LIST, CACHE_FREE_SP, n4_s, HEAD_FREE4);
    fill_free_list(
        c,
        this,
        CACHE_FREE_LIST + 4,
        CACHE_FREE_SP + 4,
        n6_s,
        HEAD_FREE6,
    );
    fill_free_list(
        c,
        this,
        CACHE_FREE_LIST + 8,
        CACHE_FREE_SP + 8,
        n8_s,
        HEAD_FREE8,
    );

    // Position and UV arrays; each allocation's pointer is stored before the next call.
    let pts4_size = n4.wrapping_mul(0xc0);
    let pts6_size = n6.wrapping_mul(0x1b0);
    let pts8_size = n8.wrapping_mul(0x300);
    let uv4_size = n4 << 7;
    let uv6_size = n6.wrapping_mul(0x120);
    let uv8_size = n8 << 9;

    let pts4 = alloc(c, pts4_size, NAME_PTS4)?;
    wr32(c, this.wrapping_add(CACHE_PTS), pts4);
    let pts6 = alloc(c, pts6_size, NAME_PTS6)?;
    wr32(c, this.wrapping_add(CACHE_PTS + 4), pts6);
    let pts8 = alloc(c, pts8_size, NAME_PTS8)?;
    wr32(c, this.wrapping_add(CACHE_PTS + 8), pts8);
    let uv_a4 = alloc(c, uv4_size, NAME_UV_A4)?;
    wr32(c, this.wrapping_add(CACHE_UV_A), uv_a4);
    let uv_a6 = alloc(c, uv6_size, NAME_UV_A6)?;
    wr32(c, this.wrapping_add(CACHE_UV_A + 4), uv_a6);
    let uv_a8 = alloc(c, uv8_size, NAME_UV_A8)?;
    wr32(c, this.wrapping_add(CACHE_UV_A + 8), uv_a8);
    let uv_b4 = alloc(c, uv4_size, NAME_UV_B4)?;
    wr32(c, this.wrapping_add(CACHE_UV_B), uv_b4);
    let uv_b6 = alloc(c, uv6_size, NAME_UV_B6)?;
    wr32(c, this.wrapping_add(CACHE_UV_B + 4), uv_b6);
    let uv_b8 = alloc(c, uv8_size, NAME_UV_B8)?;
    wr32(c, this.wrapping_add(CACHE_UV_B + 8), uv_b8);

    // Basis tables: rows (t^3, t^2, t, 1), t = i * step.
    let gp = c.g[GP][0] as u32;
    let step4 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_BASIS4_STEP)));
    write_basis_rows(c, this, CACHE_BASIS4, step4, 4, HEAD_BASIS4);
    let step6 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_BASIS6_STEP)));
    write_basis_rows(c, this, CACHE_BASIS6, step6, 6, HEAD_BASIS6);
    let step8 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_BASIS8_STEP)));
    write_basis_rows(c, this, CACHE_BASIS8, step8, 8, HEAD_BASIS8);

    // Basis pointers, orders and normal-cache sizes.
    wr32(
        c,
        this.wrapping_add(CACHE_BASIS),
        this.wrapping_add(CACHE_BASIS4),
    );
    wr32(
        c,
        this.wrapping_add(CACHE_BASIS + 4),
        this.wrapping_add(CACHE_BASIS6),
    );
    wr32(
        c,
        this.wrapping_add(CACHE_BASIS + 8),
        this.wrapping_add(CACHE_BASIS8),
    );
    wr32(c, this.wrapping_add(CACHE_ORDER), 4);
    wr32(c, this.wrapping_add(CACHE_ORDER + 4), 6);
    wr32(c, this.wrapping_add(CACHE_ORDER + 8), 8);
    wr32(c, this.wrapping_add(CACHE_NRM_SIZE), nn4);
    wr32(c, this.wrapping_add(CACHE_NRM_SIZE + 4), nn6);
    wr32(c, this.wrapping_add(CACHE_NRM_SIZE + 8), nn8);

    // Mark every record's `f8` as -1: for each size k, records[k][j].
    for k in 0..3u32 {
        let count = c.lw(this.wrapping_add(k * 4)) as i64;
        if count > 0 {
            let rec_slot = this.wrapping_add(CACHE_RECORDS).wrapping_add(k * 4);
            let mut j: i32 = 0;
            let mut off: u32 = 0;
            loop {
                let rec = c.lw(rec_slot) as u32;
                j = j.wrapping_add(1);
                let dst = off.wrapping_add(rec);
                c.sw(dst.wrapping_add(8), u64::MAX);
                let now = c.lw(this.wrapping_add(k * 4)) as i64;
                let more = (j as i64) < now;
                off = off.wrapping_add(0xc);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, HEAD_RECORD_INNER);
                    }
                    continue;
                }
                break;
            }
        }
        if k + 1 < 3 && event_due(c) {
            deliver_event_here(c, HEAD_RECORD_OUTER);
        }
    }

    // Normal position caches, only when their count is > 0.
    if nn4_s > 0 {
        let p = alloc(c, nn4.wrapping_mul(0xc0), NAME_NRM4)?;
        wr32(c, this.wrapping_add(CACHE_NRM), p);
    }
    if nn6_s > 0 {
        let p = alloc(c, nn6.wrapping_mul(0x1b0), NAME_NRM6)?;
        wr32(c, this.wrapping_add(CACHE_NRM + 4), p);
    }
    if nn8_s > 0 {
        let p = alloc(c, nn8.wrapping_mul(0x300), NAME_NRM8)?;
        wr32(c, this.wrapping_add(CACHE_NRM + 8), p);
    }

    // Normal free-list buffers.
    if nn4_s > 0 {
        let p = alloc(c, nn4 << 2, NAME_NRM_FREE4)?;
        wr32(c, this.wrapping_add(CACHE_NRM_FREE_BUF), p);
    }
    if nn6_s > 0 {
        let p = alloc(c, nn6 << 2, NAME_NRM_FREE6)?;
        wr32(c, this.wrapping_add(CACHE_NRM_FREE_BUF + 4), p);
    }
    if nn8_s > 0 {
        let p = alloc(c, nn8 << 2, NAME_NRM_FREE8)?;
        wr32(c, this.wrapping_add(CACHE_NRM_FREE_BUF + 8), p);
    }

    // Normal free lists.
    let nrm_buf4 = rd32(c, this.wrapping_add(CACHE_NRM_FREE_BUF));
    let nrm_buf6 = rd32(c, this.wrapping_add(CACHE_NRM_FREE_BUF + 4));
    let nrm_buf8 = rd32(c, this.wrapping_add(CACHE_NRM_FREE_BUF + 8));
    wr32(c, this.wrapping_add(CACHE_NRM_FREE_LIST), nrm_buf4);
    wr32(c, this.wrapping_add(CACHE_NRM_FREE_LIST + 4), nrm_buf6);
    wr32(c, this.wrapping_add(CACHE_NRM_FREE_LIST + 8), nrm_buf8);
    wr32(c, this.wrapping_add(CACHE_NRM_FREE_SP), 0);
    wr32(c, this.wrapping_add(CACHE_NRM_FREE_SP + 4), 0);
    wr32(c, this.wrapping_add(CACHE_NRM_FREE_SP + 8), 0);
    fill_free_list(
        c,
        this,
        CACHE_NRM_FREE_LIST,
        CACHE_NRM_FREE_SP,
        nn4_s,
        HEAD_NRM_FREE4,
    );
    fill_free_list(
        c,
        this,
        CACHE_NRM_FREE_LIST + 4,
        CACHE_NRM_FREE_SP + 4,
        nn6_s,
        HEAD_NRM_FREE6,
    );
    fill_free_list(
        c,
        this,
        CACHE_NRM_FREE_LIST + 8,
        CACHE_NRM_FREE_SP + 8,
        nn8_s,
        HEAD_NRM_FREE8,
    );

    // Derivative basis tables: rows (3t^2, 2t, 1, 0).
    let db_step4 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_DBASIS4_STEP)));
    write_dbasis_rows(c, this, CACHE_DBASIS4, db_step4, 4, HEAD_DBASIS4);
    let db_step6 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_DBASIS6_STEP)));
    write_dbasis_rows(c, this, CACHE_DBASIS6, db_step6, 6, HEAD_DBASIS6);
    let db_step8 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_DBASIS8_STEP)));
    write_dbasis_rows(c, this, CACHE_DBASIS8, db_step8, 8, HEAD_DBASIS8);

    // dbasis[] pointers, then the old body's leftover v0 (`this + 0x1f0`).
    wr32(
        c,
        this.wrapping_add(CACHE_DBASIS + 8),
        this.wrapping_add(CACHE_DBASIS8),
    );
    wr32(
        c,
        this.wrapping_add(CACHE_DBASIS),
        this.wrapping_add(CACHE_DBASIS4),
    );
    wr32(
        c,
        this.wrapping_add(CACHE_DBASIS + 4),
        this.wrapping_add(CACHE_DBASIS6),
    );
    Ok(sx(this.wrapping_add(CACHE_DBASIS4)))
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a void call-making function: restore the caller's return address and the old body's
/// whole leftover `v0` (nothing if a callee unwound).
fn done_v0(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bezier_patch_cache_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bezier_patch_cache_init(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    done_v0(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0037_2b78,
    a_bezier_patch_cache_init,
    "BezierPatchCache_Init",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_16`).
    const GATE: u32 = DATA + 0x3990;
    const MAGIC: u32 = 0x5e25_002a;

    /// This module's private fixture range: `DATA + 0x114_0000 .. DATA + 0x118_0000`.
    const F: u32 = DATA + 0x114_0000;
    const BPC_OBJ: u32 = F + 0x100;
    const ALLOC_START: u32 = F + 0x1_0000;
    const ALLOC_END: u32 = F + 0x3_0000;
    const CURSOR: u32 = F + 0x3_f000;
    const CALLS: u32 = F + 0x3_f004;
    const UNWIND: u32 = F + 0x3_f008;
    const RESULT: u32 = F + 0x3_f010;
    const ENTRY: u32 = 0x0037_2b78;

    /// The gated fake of the named allocator: returns sequential 16-byte-aligned pointers in
    /// the private fixture range, and unwinds at the fixture's call index when one is set.
    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let n = c.bus.read32(CALLS);
        c.bus.write32(CALLS, n.wrapping_add(1));
        if c.bus.read32(UNWIND) == n {
            c.pc = 0xdead_0000 | (n << 4);
            return;
        }
        let size = c.g[A0][0] as u32;
        let cursor = c.bus.read32(CURSOR);
        let stride = (size.wrapping_add(15) & !15).max(16);
        let next = cursor.wrapping_add(stride);
        assert!(next <= ALLOC_END, "fixture allocations overflow");
        c.bus.write32(CURSOR, next);
        c.g[V0][0] = cursor as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// The gated fake of `MEM_fill`: fills `size` bytes at `ptr` with the low byte of `value`
    /// (the old body always passes 0), and unwinds at the fixture's call index when set.
    fn fake_mem_fill(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_fill),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let n = c.bus.read32(CALLS);
        c.bus.write32(CALLS, n.wrapping_add(1));
        if c.bus.read32(UNWIND) == n {
            c.pc = 0xdead_0000 | (n << 4);
            return;
        }
        let ptr = c.g[A0][0] as u32;
        let value = c.g[A1][0] as u8;
        let size = c.g[A2][0] as u32;
        for i in 0..size {
            c.bus.write8(ptr.wrapping_add(i), value);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_fill,
                prev_cell(fake_mem_fill),
            );
        });
    }

    fn patch_count(seed: u32, which: u32) -> u64 {
        let low = seed.wrapping_add(which * 2) % 5;
        match (seed % 19, which) {
            // A negative whole 64-bit count with a small positive low word: the free-list
            // condition uses the whole register while the stored record count uses the low word.
            (0, 0) => (0xdead_beef_u64 << 32) | (1 + (seed % 4)) as u64,
            (5, 1) => (0xffff_ffff_u64 << 32) | (1 + (seed % 4)) as u64,
            (11, 2) => (0x8000_0000_u64 << 32) | (1 + (seed % 4)) as u64,
            _ => low as u64,
        }
    }

    fn normal_count(r: &mut Rng, seed: u32, which: u32) -> u64 {
        let base = ((r.next_u32() % 6) as i32 - 2) as u32;
        match (seed % 23, which) {
            // High word sign-extended but low word positive: nn4/nn6 use the whole register.
            (2, 0) => (0xdead_beef_u64 << 32) | (1 + (seed % 3)) as u64,
            (7, 1) => (0xffff_ffff_u64 << 32) | (1 + (seed % 3)) as u64,
            // nn8 drops its high word (sw/lw spill), so both of these use the low word.
            (12, 2) => (0xdead_beef_u64 << 32) | (1 + (seed % 3)) as u64,
            (17, 2) => (0x0000_0001_u64 << 32) | base as u64,
            _ => sx(base),
        }
    }

    fn unwind_at(seed: u32) -> u32 {
        match seed % 8 {
            0 => 0,
            1 => 2,
            2 => 3,
            3 => 5,
            4 => 12,
            5 => 18,
            6 => 23,
            _ => u32::MAX,
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        for (off, v) in [
            (GP_BASIS4_STEP, 0x3eaa_aaab),
            (GP_BASIS6_STEP, 0x3e4c_cccd),
            (GP_BASIS8_STEP, 0x3e12_4925),
            (GP_DBASIS4_STEP, 0x3eaa_aaab),
            (GP_DBASIS6_STEP, 0x3e4c_cccd),
            (GP_DBASIS8_STEP, 0x3e12_4925),
        ] {
            c.bus.write32(GAME_GP.wrapping_sub(off), v);
        }
        fill(c, &mut r, BPC_OBJ, 0x400 / 4);
        fill(c, &mut r, ALLOC_START, 0x8000 / 4);
        c.bus.write32(CURSOR, ALLOC_START);
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND, unwind_at(seed));
        c.bus.write64(RESULT, 0);
        let n4 = patch_count(seed, 0);
        let n6 = patch_count(seed, 1);
        let n8 = patch_count(seed, 2);
        let nn4 = normal_count(&mut r, seed, 0);
        let nn6 = normal_count(&mut r, seed, 1);
        let nn8 = normal_count(&mut r, seed, 2);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | BPC_OBJ as u64;
        c.g[A1][0] = n4;
        c.g[A2][0] = n6;
        c.g[A3][0] = n8;
        c.g[T0][0] = nn4;
        c.g[T1][0] = nn6;
        c.g[T2][0] = nn8;
    }

    fn old_entry(c: &mut Cpu) {
        ssx3_ee::s12::f_00372b78__generated(c);
        if c.pc == c.g[RA][0] as u32 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    fn new_entry(c: &mut Cpu) {
        a_bezier_patch_cache_init(c);
        if c.pc == c.g[RA][0] as u32 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    /// Branches reached over 160 seeds: patch counts 0..4 for each size (empty and non-empty
    /// allocation sizes, free lists, record marking), signed 64-bit count comparisons with a
    /// negative high word and positive low word, normal counts -2..3 (absent, zero and present
    /// normal position/free-list caches, and the high word of `nn8` dropped by its spill),
    /// every allocation/fill stage, full basis and derivative-basis tables, and unwinds in the
    /// allocation, `MEM_fill`, UV and optional normal-cache calls. The old empty `new[]`
    /// constructor loops are not represented (they only touch counters and cycles); event
    /// back-edge checks are never due at 60 Hz.
    #[test]
    fn bezier_patch_cache_init_boundary() {
        install_fakes();
        fakes::boundary(old_entry, new_entry, 160, &setup);
    }
}

//! `worldlightman` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-1`): the world light manager's overlap-list allocator and
//! cache helpers, the rider state-name getters, the avalanche/hash-table destroyer resets, the
//! spark/trail effect resets, the fog-particle base constructor and the strongest-light selector.
//!
//! Guest objects and tables stay in guest RAM at their original layouts, reached through named
//! offsets. Calls into code that is still register-level (`operator new`/`delete`,
//! `Avalanche_FreeHistories`, the byte fill at `0x416210`, `EA_MemFree` and
//! `WorldLightMan_LightContribution`) go by address through [`call_full`]/[`gcall`] so the call
//! logs match the generated bodies'. The spark reset's unaligned descriptor copies keep the
//! old `ldl`/`ldr`/`sdl`/`sdr` byte effects through [`store_left`]/[`store_right`] (the sources
//! are the aligned 16-byte descriptors at `0x501420`). The trail reset does its per-vertex
//! colour arithmetic on [`FpuF32`] in the old operation order and reloads every base pointer at
//! the old points so aliasing stores behave the same.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (the
//! strongest-light selector's score buffer is a Rust `Vec`); FPU/GPR scratch leftovers of void
//! functions; stale argument lanes for callees that ignore them. The strongest-light selector
//! halts with a message when a brighter light is seen with `max <= 0`, where the old body
//! indexes its score array at `max - 1` outside the array (undefined stack read). Kernel
//! services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `operator new(size, type, flags, alignment)` at `0x0031_7d70`.
const OPERATOR_NEW: u32 = 0x0031_7d70;
/// `__builtin_delete(ptr)` at `0x0031_7e50`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `Avalanche_FreeHistories()` at `0x002d_9a80`.
const AVALANCHE_FREE_HISTORIES: u32 = 0x002d_9a80;
/// The byte-fill routine at `0x0041_6210`.
const BYTE_FILL: u32 = 0x0041_6210;
/// `EA_MemFree(ptr)` at `0x0031_7e98`.
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `WorldLightMan_LightContribution(self, point, light)` at `0x002f_5d30`.
const LIGHT_CONTRIBUTION: u32 = 0x002f_5d30;

/// Rider state-name tables and their default string.
const RIDER_MAIN_STATE: u32 = 0xde0;
const RIDER_SUB_STATE: u32 = 0xde4;
const RIDER_MAIN_NAMES: u32 = 0x0045_9d70;
const RIDER_SUB_NAMES: u32 = 0x0045_9dc8;
const RIDER_DEFAULT_NAME: u32 = 0x0045_6c48;

/// `cPS2FogParticleMan` v-table installed at `this + 4`.
const FOG_PARTICLE_VTABLE: u32 = 0x0048_8308;

/// The default position vector (`D_004FF130`), the default origin row (`D_004FF120`), the
/// default GS descriptor (`D_00501420`) and the descriptor's fourth word.
const DEFAULT_POS: u32 = 0x004f_f130;
const DEFAULT_ROW0: u32 = 0x004f_f120;
const DEFAULT_GS_DESC: u32 = 0x0050_1420;
/// `D_00538450` = `0x540000 - 0x7bb0`.
const AVALANCHE_FILL_BASE: u32 = 0x0053_8450;
const AVALANCHE_FILL_BYTES: u32 = 0x400;

/// `gp`-relative offsets of the avalanche manager's tables.
const GP_AVALANCHE_LIST: u32 = 0x9c0;
const GP_AVALANCHE_PTR: u32 = 0x9c4;
const GP_AVALANCHE_FLAG: u32 = 0x9c8;
const GP_AVALANCHE_MARK: u32 = 0x9cc;
const GP_AVALANCHE_CLEAR: u32 = 0x9d0;

/// `WorldLightMan` field offsets used by the overlap-list and instance helpers.
const OVERLAP_LIST_HEAD: u32 = 0x40;
const OVERLAP_LIST_STRIDE: u32 = 0x40;
const OVERLAP_LIST_COUNT: u32 = 8;
const NODE_ARRAY: u32 = 0x210;
const NODE_STRIDE: u32 = 0x180;
const NODE_COUNT: u32 = 32;
const NODE_PRIORITY: u32 = 4;
const NODE_PREV: u32 = 0x170;
const NODE_NEXT: u32 = 0x174;
const NODE_SCORE_OFFSET: u32 = 0x2c0;
const REGION_ARRAY: u32 = 0x10;
const REGION_STRIDE: u32 = 0x40;
const REGION_COUNT: u32 = 8;
const INSTANCE_HEADS: u32 = 0x3210;
const INSTANCE_HEADS_END: u32 = 0x3290;

/// `WorldLightMan` spark/trail reset field offsets.
const SPARK_STATE_A: u32 = 0x70;
const SPARK_STATE_B: u32 = 0x74;
const SPARK_STATE_C: u32 = 0x78;
const SPARK_RS_A: u32 = 0x7c;
const SPARK_RS_B: u32 = 0x90;
const SPARK_TEX_A: u32 = 0x8c;
const SPARK_TEX_B: u32 = 0xa0;
const SPARK_POS: u32 = 0x10;

/// `gp - 0x854`: the texture manager pointer; `+ 0xfa8` is the texture handle.
const GP_TEXMAN: u32 = 0x854;
const TEX_HANDLE_OFF: u32 = 0xfa8;

/// `sBoardTrailFX` reset offsets.
const TRAIL_COLOUR_B0: u32 = 0xb0;
const TRAIL_COLOUR_C0: u32 = 0xc0;
const TRAIL_COLOUR_D0: u32 = 0xd0;
const TRAIL_ALPHA_A: u32 = 0x4;
const TRAIL_ALPHA_B: u32 = 0x8;
const TRAIL_FLAG_E0: u32 = 0xe0;
#[cfg(all(test, feature = "ee-reference"))]
const TRAIL_FIELDS: [u32; 6] = [0x10, 0x14, 0x18, 0x1c, 0x20, 0x24];
const TRAIL_COLOR_A: u32 = 0x8c;
const TRAIL_COLOR_B: u32 = 0x90;
const TRAIL_COLOR_C: u32 = 0x94;
const TRAIL_COLOR_D: u32 = 0x98;
const TRAIL_COLOR_E: u32 = 0x9c;
const TRAIL_COLOR_F: u32 = 0xa0;
const TRAIL_COLOR_G: u32 = 0xa4;
const TRAIL_BASE_OFF: u32 = 0x30;
const TRAIL_COMPONENTS: i64 = 54;
const GP_TRAIL_TEMPLATE: u32 = 0x14c0;

// --- Helpers. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    c.g[V0][0] = sx(v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)
}

/// The `sdl` byte effect: merge the left bytes of `value` at `addr`.
fn store_left(c: &mut Cpu, addr: u32, value: u64) {
    let s = addr & 7;
    let base = addr & !7;
    let mem = c.bus.read64(base);
    let mask = if s == 7 { 0 } else { u64::MAX << ((s + 1) * 8) };
    let v = (mem & mask) | (value >> (56 - s * 8));
    c.bus.write64(base, v);
}

/// The `sdr` byte effect: merge the right bytes of `value` at `addr`.
fn store_right(c: &mut Cpu, addr: u32, value: u64) {
    let s = addr & 7;
    let base = addr & !7;
    let mem = c.bus.read64(base);
    let mask = if s == 0 { 0 } else { u64::MAX >> ((8 - s) * 8) };
    let v = (mem & mask) | (value << (s * 8));
    c.bus.write64(base, v);
}

// --- Rider state names. ------------------------------------------------------------------------

/// `const char* RiderBase_GetMainStateName(RiderBase* self)` (0x111830): index
/// `*(u32*)(self + 0xde0)` into the seven-entry main-state name table, or the default name.
pub fn rider_base_get_main_state_name(c: &mut Cpu, this: u32) -> u32 {
    let state = c.lw(this.wrapping_add(RIDER_MAIN_STATE)) as u32;
    if state < 7 {
        c.lw(RIDER_MAIN_NAMES.wrapping_add(state << 2)) as u32
    } else {
        RIDER_DEFAULT_NAME
    }
}

/// `const char* RiderBase_GetSubStateName(RiderBase* self)` (0x111860): index
/// `*(u32*)(self + 0xde4)` into the fifteen-entry sub-state name table, or the default name.
pub fn rider_base_get_sub_state_name(c: &mut Cpu, this: u32) -> u32 {
    let state = c.lw(this.wrapping_add(RIDER_SUB_STATE)) as u32;
    if state < 15 {
        c.lw(RIDER_SUB_NAMES.wrapping_add(state << 2)) as u32
    } else {
        RIDER_DEFAULT_NAME
    }
}

// --- WorldLightMan overlap lists. --------------------------------------------------------------

/// `void WorldLightMan_AllocOverlapList(WorldLightMan* self)` (0x2f5298): build the eight
/// 0x40-byte overlap-list headers (each with a fresh 0xa14-byte list header buffer), clear the
/// 32 node records' id/origin/links and clear the 32 instance head slots.
pub fn world_light_man_alloc_overlap_list(c: &mut Cpu, this: u32) -> R<()> {
    let mut header = this;
    for _ in 0..OVERLAP_LIST_COUNT {
        c.sw(header.wrapping_add(0x10), 0xffff_ffff);
        c.sw(header.wrapping_add(0x14), 0);
        let buf = gcall(c, OPERATOR_NEW, [0xa14u32, 0x0048_7cd8, 0x2000_0000, 0])?;
        // The owner word is read after the allocation call, as the old body does.
        let owner = c.lw(this) as u32;
        c.sw(header.wrapping_add(OVERLAP_LIST_HEAD), buf as u64);
        c.sw(buf, owner as u64);
        header = header.wrapping_add(OVERLAP_LIST_STRIDE);
        c.sw(buf.wrapping_add(4), 0);
        c.sw(buf.wrapping_add(8), 0xffff_ffff);
        c.sw(buf.wrapping_add(0x10c), 0xffff_ffff);
        c.sw(buf.wrapping_add(0x210), 0xffff_ffff);
    }

    // Node records: clear +0x214 before each record's turn, then the 16-byte origin row at
    // +0x2c0 and the words at +0x210/+0x2d0/+0x380/+0x384.
    let mut node = this;
    c.sw(node.wrapping_add(0x214), 0);
    for i in 0..NODE_COUNT {
        c.sw(node.wrapping_add(0x210), 0xffff_ffff);
        let row = c.bus.read128(DEFAULT_ROW0);
        c.sw(node.wrapping_add(0x2d0), 0);
        c.bus.write128(node.wrapping_add(NODE_SCORE_OFFSET), row);
        c.sw(node.wrapping_add(0x380), 0);
        c.sw(node.wrapping_add(0x384), 0);
        node = node.wrapping_add(NODE_STRIDE);
        if i + 1 < NODE_COUNT {
            c.sw(node.wrapping_add(0x214), 0);
        }
    }

    c.sw(this.wrapping_add(INSTANCE_HEADS_END), 0);
    let mut head = this.wrapping_add(INSTANCE_HEADS);
    for _ in 0..NODE_COUNT {
        c.sw(head, 0);
        head = head.wrapping_add(4);
    }
    Ok(())
}

/// `void WorldLightMan_FreeOverlapLists(WorldLightMan* self)` (0x2f53b0): delete the eight
/// overlap list buffers at `self + 0x40 + 0x40*i`.
pub fn world_light_man_free_overlap_lists(c: &mut Cpu, this: u32) -> R<()> {
    let mut slot = this.wrapping_add(OVERLAP_LIST_HEAD);
    let mut buf = c.lw(slot) as u32;
    for i in 0..OVERLAP_LIST_COUNT {
        let _ = gcall(c, OPERATOR_DELETE, [buf])?;
        if i + 1 < OVERLAP_LIST_COUNT {
            slot = slot.wrapping_add(OVERLAP_LIST_STRIDE);
            buf = c.lw(slot) as u32;
        }
    }
    Ok(())
}

// --- WorldLightMan regions and instances. ------------------------------------------------------

/// `void WorldLightMan_ResetRegions(WorldLightMan* man)` (0x2f5998): set the eight 0x40-byte
/// region records' ids at `man + 0x10 + 0x40*i` to -1.
pub fn world_light_man_reset_regions(c: &mut Cpu, this: u32) {
    let mut region = this.wrapping_add(REGION_ARRAY);
    for _ in 0..REGION_COUNT {
        c.sw(region, 0xffff_ffff);
        region = region.wrapping_add(REGION_STRIDE);
    }
}

/// `void* WorldLightMan_EvictOldestInstance(WorldLightMan* self, int threshold)` (0x2f59d0):
/// pick the node at `self + 0x210 + 0x180*i` with the smallest priority below
/// `(u32)threshold + 1` (signed), unlink it from the instance heads at `self + 0x3210` and
/// return it, or 0 when no node qualifies. Returns the whole sign-extended node pointer.
pub fn world_light_man_evict_oldest_instance(c: &mut Cpu, this: u32, threshold: u32) -> u64 {
    let mut min = (threshold.wrapping_add(1)) as i32 as i64;
    let mut best = 0u32;
    let mut node = this.wrapping_add(NODE_ARRAY);
    for _ in 0..NODE_COUNT {
        let priority = c.lw(node.wrapping_add(NODE_PRIORITY)) as i64;
        if priority < min {
            min = priority;
            best = node;
        }
        node = node.wrapping_add(NODE_STRIDE);
    }

    let key = c.ld(best);
    let next = c.lw(best.wrapping_add(NODE_NEXT)) as u32;
    let slot = ((((key << 24) as i64) >> 32) as u64 & 0x1f) as u32;
    if next != 0 {
        let prev = c.lw(best.wrapping_add(NODE_PREV)) as u32;
        if prev != 0 {
            c.sw(next.wrapping_add(NODE_PREV), prev as u64);
            let prev2 = c.lw(best.wrapping_add(NODE_PREV)) as u32;
            let next2 = c.lw(best.wrapping_add(NODE_NEXT)) as u32;
            c.sw(prev2.wrapping_add(NODE_NEXT), next2 as u64);
        } else {
            c.sw(next.wrapping_add(NODE_PREV), 0);
            return sx(best);
        }
    } else {
        let prev = c.lw(best.wrapping_add(NODE_PREV)) as u32;
        c.sw(
            this.wrapping_add(INSTANCE_HEADS).wrapping_add(slot << 2),
            prev as u64,
        );
        let prev2 = c.lw(best.wrapping_add(NODE_PREV)) as u32;
        if prev2 != 0 {
            c.sw(prev2.wrapping_add(NODE_NEXT), 0);
        } else {
            return sx(best);
        }
    }
    sx(best)
}

// --- Avalanche destroy and board effects resets. -----------------------------------------------

/// `void Avalanche_DestroyAll()` (0x2d9b40): release the avalanche history chains at `gp+0x9c0`,
/// clear the manager tables and release the optional buffer pair at `gp+0x9c4`/`gp+0x9c8`.
pub fn avalanche_destroy_all(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let _ = gcall(c, AVALANCHE_FREE_HISTORIES, [0u32; 0])?;

    let mut head = c.lw(gp.wrapping_add(GP_AVALANCHE_LIST)) as u32;
    if head != 0 {
        let mut node = c.lw(head.wrapping_add(4)) as u32;
        loop {
            let list = head;
            while node != 0 {
                let next = c.lw(node.wrapping_add(0xf4)) as u32;
                let _ = gcall(c, OPERATOR_DELETE, [node])?;
                node = next;
            }
            head = c.lw(list.wrapping_add(8)) as u32;
            let _ = gcall(c, OPERATOR_DELETE, [list])?;
            if head != 0 {
                node = c.lw(head.wrapping_add(4)) as u32;
            } else {
                break;
            }
        }
    }

    c.sw(gp.wrapping_add(GP_AVALANCHE_LIST), 0);
    c.sw(gp.wrapping_add(GP_AVALANCHE_CLEAR), 0);
    let _ = gcall(c, BYTE_FILL, [AVALANCHE_FILL_BASE, 0, AVALANCHE_FILL_BYTES])?;
    let ptr = c.lw(gp.wrapping_add(GP_AVALANCHE_PTR)) as u32;
    let flag = c.lw(gp.wrapping_add(GP_AVALANCHE_FLAG)) as u32;
    if ptr != 0 && flag != 0 {
        let _ = gcall(c, EA_MEM_FREE, [ptr])?;
        c.sw(gp.wrapping_add(GP_AVALANCHE_PTR), 0);
        c.sw(gp.wrapping_add(GP_AVALANCHE_FLAG), 0);
    }
    c.sw(gp.wrapping_add(GP_AVALANCHE_MARK), 0);
    Ok(())
}

/// `void cBoardSparkFX_Reset(SparkFx* self)` (0x2daa78): copy the default position vector and
/// the default GS descriptor twice, patch the two descriptor words' blend/texture bits and
/// patch their texture handles from the texture manager at `gp - 0x854`.
pub fn c_board_spark_fx_reset(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;

    let pos = c.bus.read128(DEFAULT_POS);
    c.sw(this.wrapping_add(SPARK_STATE_A), 0);
    c.bus.write128(this.wrapping_add(SPARK_POS), pos);
    c.sw(this.wrapping_add(SPARK_STATE_B), 0);
    c.sw(this.wrapping_add(SPARK_STATE_C), 0);

    let desc_lo = c.bus.read64(DEFAULT_GS_DESC);
    let desc_hi = c.bus.read64(DEFAULT_GS_DESC + 8);
    let desc_w4 = c.bus.read32(DEFAULT_GS_DESC + 0x10);
    store_left(c, this.wrapping_add(SPARK_RS_A + 7), desc_lo);
    store_right(c, this.wrapping_add(SPARK_RS_A), desc_lo);
    store_left(c, this.wrapping_add(SPARK_RS_A + 15), desc_hi);
    store_right(c, this.wrapping_add(SPARK_RS_A + 8), desc_hi);
    c.sw(this.wrapping_add(SPARK_TEX_A), desc_w4 as u64);

    let mut w0 = c.lw(this.wrapping_add(0x80)) as u32;
    let mut w1 = c.lw(this.wrapping_add(0x84)) as u32;
    w0 |= 0x0040_0000;
    w1 &= 0xffff_fc1f;
    w0 &= 0xfe7f_ffff;
    let texman = c.lw(gp.wrapping_sub(GP_TEXMAN)) as u32;
    w0 &= 0xffcf_ffff;
    w1 |= 0xe0;
    w0 &= 0xfff0_0fff;
    c.sw(this.wrapping_add(0x84), w1 as u64);
    w0 &= 0xffff_fffc;
    w0 |= 0x2;
    w0 &= 0xffff_ff83;
    w0 |= 0x1c;
    c.sw(this.wrapping_add(0x80), w0 as u64);
    let tex = c.lw(texman.wrapping_add(TEX_HANDLE_OFF)) as u32;
    c.sh(this.wrapping_add(SPARK_TEX_A), tex as u64);

    let desc2_lo = c.bus.read64(DEFAULT_GS_DESC);
    let desc2_hi = c.bus.read64(DEFAULT_GS_DESC + 8);
    let desc2_w4 = c.bus.read32(DEFAULT_GS_DESC + 0x10);
    store_left(c, this.wrapping_add(SPARK_RS_B + 7), desc2_lo);
    store_right(c, this.wrapping_add(SPARK_RS_B), desc2_lo);
    store_left(c, this.wrapping_add(SPARK_RS_B + 15), desc2_hi);
    store_right(c, this.wrapping_add(SPARK_RS_B + 8), desc2_hi);
    c.sw(this.wrapping_add(SPARK_TEX_B), desc2_w4 as u64);

    let mut v0 = c.lw(this.wrapping_add(0x94)) as u32;
    let mut v1 = c.lw(this.wrapping_add(0x98)) as u32;
    v0 |= 0x0040_0000;
    let texman2 = c.lw(gp.wrapping_sub(GP_TEXMAN)) as u32;
    v1 &= 0xffff_fc1f;
    v0 &= 0xfe7f_ffff;
    v1 |= 0xe0;
    v0 &= 0xffcf_ffff;
    c.sw(this.wrapping_add(0x98), v1 as u64);
    v0 &= 0xfff0_0fff;
    let mut w90 = c.lw(this.wrapping_add(SPARK_RS_B)) as u32;
    v0 |= 0x9000;
    v0 &= 0xffff_fffc;
    w90 |= 0xc;
    v0 |= 0x2;
    v0 &= 0xffff_ff83;
    v0 |= 0x1c;
    c.sw(this.wrapping_add(0x94), v0 as u64);
    let tex2 = c.lw(texman2.wrapping_add(TEX_HANDLE_OFF)) as u32;
    c.sw(this.wrapping_add(SPARK_RS_B), w90 as u64);
    c.sh(this.wrapping_add(SPARK_TEX_B), tex2 as u64);
}

/// `void cPS2FogParticleMan_BaseCtor(cPS2FogParticleMan* this)` (0x2dbf80): clear the first
/// word, install the fog-particle v-table at `+4` and return the whole incoming `this`.
pub fn c_ps2_fog_particle_man_base_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this, 0);
    c.sw(this.wrapping_add(4), FOG_PARTICLE_VTABLE as u64);
    this_full
}

/// `void cBoardTrailFX_Reset(cBoardTrailFX* self)` (0x2e8560): reset the fade/alpha words,
/// copy the three default colour quads and fill the 54 trail vertex records.
pub fn c_board_trail_fx_reset(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;

    c.sw(this.wrapping_add(TRAIL_COLOR_C), 2);
    c.sw(this.wrapping_add(TRAIL_COLOR_B), 0);
    c.sw(this.wrapping_add(TRAIL_COLOR_A), 0);
    c.sw(this.wrapping_add(TRAIL_COLOR_D), 0);
    c.sw(this.wrapping_add(TRAIL_COLOR_E), 0);
    c.sw(this.wrapping_add(TRAIL_COLOR_F), 0);
    c.sw(this.wrapping_add(TRAIL_COLOR_G), 0);

    let one = FpuF32::ONE;
    let q_b0 = c.bus.read128(DEFAULT_POS);
    c.bus.write128(this.wrapping_add(TRAIL_COLOUR_B0), q_b0);
    let q_c0 = c.bus.read128(DEFAULT_ROW0);
    c.bus.write128(this.wrapping_add(TRAIL_COLOUR_C0), q_c0);
    let q_d0 = c.bus.read128(DEFAULT_ROW0);
    c.sw(this.wrapping_add(TRAIL_ALPHA_A), one.0 as u64);
    c.bus.write128(this.wrapping_add(TRAIL_COLOUR_D0), q_d0);
    c.sw(this.wrapping_add(TRAIL_ALPHA_B), one.0 as u64);
    c.sw(this.wrapping_add(TRAIL_FLAG_E0), 0);

    let mut t3: u32 = 0;
    let mut t2: u32 = 0;
    loop {
        // First component stores, one field pointer loaded just before its store.
        let addr = t2.wrapping_add(c.lw(this.wrapping_add(0x18)) as u32);
        let c2 = c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 8));
        let t_bits = if t3 & 1 != 0 { FpuF32::ONE.0 } else { 0 };
        t3 = t3.wrapping_add(1);
        c.sw(addr, c2 as u64);
        let more = (t3 as i32 as i64) < TRAIL_COMPONENTS;

        let addr = t2.wrapping_add(c.lw(this.wrapping_add(0x10)) as u32);
        let t4 = c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 4));
        c.sw(addr, t4 as u64);
        let addr = t2.wrapping_add(c.lw(this.wrapping_add(0x1c)) as u32);
        let t0 = c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE));
        c.sw(addr, t0 as u64);

        let addr = t2.wrapping_add(c.lw(this.wrapping_add(0x20)) as u32);
        let c0 = FpuF32(c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE)));
        let inv0 = FpuF32::ONE - c0;
        c.sw(addr, inv0.0 as u64);
        let addr = t2.wrapping_add(c.lw(this.wrapping_add(0x14)) as u32);
        let c1 = FpuF32(c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 4)));
        let inv1 = FpuF32::ONE - c1;
        c.sw(addr, inv1.0 as u64);
        let addr = t2.wrapping_add(c.lw(this.wrapping_add(0x24)) as u32);
        let c2f = FpuF32(c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 8)));
        let inv2 = FpuF32::ONE - c2f;
        c.sw(addr, inv2.0 as u64);

        // Second channel: reload all six base pointers before the six +4 stores.
        let p24 = t2.wrapping_add(c.lw(this.wrapping_add(0x24)) as u32);
        let p14 = t2.wrapping_add(c.lw(this.wrapping_add(0x14)) as u32);
        let p18 = t2.wrapping_add(c.lw(this.wrapping_add(0x18)) as u32);
        let p10 = t2.wrapping_add(c.lw(this.wrapping_add(0x10)) as u32);
        let p1c = t2.wrapping_add(c.lw(this.wrapping_add(0x1c)) as u32);
        let p20 = t2.wrapping_add(c.lw(this.wrapping_add(0x20)) as u32);
        c.sw(p24.wrapping_add(4), t_bits as u64);
        c.sw(p14.wrapping_add(4), t_bits as u64);
        c.sw(p20.wrapping_add(4), t_bits as u64);
        c.sw(p1c.wrapping_add(4), t_bits as u64);
        c.sw(p10.wrapping_add(4), t_bits as u64);
        c.sw(p18.wrapping_add(4), t_bits as u64);

        // Third channel: reload all six base pointers before the six +8 stores.
        let p24 = t2.wrapping_add(c.lw(this.wrapping_add(0x24)) as u32);
        let p14 = t2.wrapping_add(c.lw(this.wrapping_add(0x14)) as u32);
        let p18 = t2.wrapping_add(c.lw(this.wrapping_add(0x18)) as u32);
        let p10 = t2.wrapping_add(c.lw(this.wrapping_add(0x10)) as u32);
        let p1c = t2.wrapping_add(c.lw(this.wrapping_add(0x1c)) as u32);
        let p20 = t2.wrapping_add(c.lw(this.wrapping_add(0x20)) as u32);
        c.sw(p24.wrapping_add(8), one.0 as u64);
        c.sw(p14.wrapping_add(8), one.0 as u64);
        c.sw(p20.wrapping_add(8), one.0 as u64);
        c.sw(p1c.wrapping_add(8), one.0 as u64);
        c.sw(p10.wrapping_add(8), one.0 as u64);
        c.sw(p18.wrapping_add(8), one.0 as u64);

        t2 = t2.wrapping_add(TRAIL_BASE_OFF);
        if !more {
            break;
        }
    }
}

// --- WorldLightMan strongest lights. -----------------------------------------------------------

/// `void WorldLightMan_FindStrongestLights(a, b, mgr, out, max)` (0x2f5b68): store the
/// strongest lights, [`find_strongest_lights_value`], as the `out[0..max]` light pointers.
pub fn world_light_man_find_strongest_lights(
    c: &mut Cpu,
    a: u64,
    b: u64,
    mgr: u32,
    out: u32,
    max: i64,
) -> R<()> {
    let lights = find_strongest_lights_value(c, a, b, mgr, max)?;
    // `out` is the rider's `active_lights`.
    c.lend_at(&[out], |c| {
        for (i, light) in lights.into_iter().enumerate() {
            c.sw(out.wrapping_add((i as u32).wrapping_mul(4)), light as u64);
        }
    });
    Ok(())
}

/// The owned core of `WorldLightMan_FindStrongestLights`: the `max` strongest type-6 lights of
/// `mgr` (count at `+0x210`, light pointers from `+0x214`), as light pointers in descending
/// `WorldLightMan_LightContribution(a, b, light)` score order, `0` for the empty slots (`max <= 0`
/// gives none). A typed caller keeps the list in Rust instead of lending the old body a guest
/// `out` buffer.
pub fn find_strongest_lights_value(c: &mut Cpu, a: u64, b: u64, mgr: u32, max: i64) -> R<Vec<u32>> {
    const COUNT_OFF: u32 = 0x210;
    const ARRAY_OFF: u32 = 0x214;
    let n = if max > 0 { max as u32 } else { 0 };
    let mut out = vec![0u32; n as usize];
    let mut score = vec![FpuF32::ZERO; n as usize];

    let total = c.lw(mgr.wrapping_add(COUNT_OFF));
    let mut j: u64 = 0;
    let mut min_score = FpuF32::ZERO;
    let mut selected: i64 = 0;

    while j < total {
        let light_full = c.lw(mgr.wrapping_add(ARRAY_OFF).wrapping_add((j as u32) << 2));
        let light = light_full as u32;
        if c.lw(light.wrapping_add(8)) == 6 {
            call_full(c, LIGHT_CONTRIBUTION, [a, b, light_full, 0, 0, 0, 0, 0])?;
            let s = FpuF32(c.f[0]);
            if min_score.lt(s) {
                if max <= 0 {
                    (c.hooks.fatal)(
                        c,
                        0x002f_5b68,
                        "WorldLightMan_FindStrongestLights: max <= 0 with a brighter light",
                    );
                    return Ok(out);
                }
                let last = ((max as u32).wrapping_sub(1) as i32) as i64;
                if last < 0 || last as usize >= score.len() {
                    (c.hooks.fatal)(
                        c,
                        0x002f_5b68,
                        "WorldLightMan_FindStrongestLights: max low word is not a score slot",
                    );
                    return Ok(out);
                }

                let mut k: i64 = 0;
                let insert_ok;
                if selected <= 0 {
                    insert_ok = k < max;
                } else if !s.lt(score[0]) {
                    insert_ok = k < max;
                } else {
                    k = 1;
                    loop {
                        if !(k < selected) {
                            insert_ok = k < max;
                            break;
                        }
                        if !s.lt(score[k as usize]) {
                            insert_ok = k < max;
                            break;
                        }
                        k = (k as i32).wrapping_add(1) as i64;
                    }
                }
                if insert_ok {
                    let grows = if selected < max { 1i32 } else { 0 };
                    selected = (selected as i32).wrapping_add(grows) as i64;
                    let m0 = ((selected as u32).wrapping_sub(1) as i32) as i64;
                    if k < m0 {
                        let mut m = m0;
                        while k < m {
                            let mi = m as usize;
                            let prev = mi - 1;
                            out[mi] = out[prev];
                            score[mi] = score[prev];
                            m -= 1;
                        }
                    }
                    out[k as usize] = light_full as u32;
                    score[k as usize] = s;
                }
                min_score = score[last as usize];
            }
        }
        j += 1;
    }
    Ok(out)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_world_light_man_alloc_overlap_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_light_man_alloc_overlap_list(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_rider_base_get_main_state_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rider_base_get_main_state_name(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_rider_base_get_sub_state_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rider_base_get_sub_state_name(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_avalanche_destroy_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_destroy_all(c);
    done_void(c, ra, r);
}

fn a_c_board_spark_fx_reset(c: &mut Cpu) {
    c_board_spark_fx_reset(c, arg(c, 0));
    ret(c);
}

fn a_c_ps2_fog_particle_man_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ps2_fog_particle_man_base_ctor(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_c_board_trail_fx_reset(c: &mut Cpu) {
    c_board_trail_fx_reset(c, arg(c, 0));
    ret(c);
}

fn a_world_light_man_free_overlap_lists(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_light_man_free_overlap_lists(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_world_light_man_reset_regions(c: &mut Cpu) {
    world_light_man_reset_regions(c, arg(c, 0));
    ret(c);
}

fn a_world_light_man_evict_oldest_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_light_man_evict_oldest_instance(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, v);
}

fn a_world_light_man_find_strongest_lights(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_light_man_find_strongest_lights(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg64(c, 4) as i64,
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_5298,
        a_world_light_man_alloc_overlap_list,
        "WorldLightMan_AllocOverlapList",
    ),
    (
        0x0011_1830,
        a_rider_base_get_main_state_name,
        "RiderBase_GetMainStateName",
    ),
    (
        0x0011_1860,
        a_rider_base_get_sub_state_name,
        "RiderBase_GetSubStateName",
    ),
    (0x002d_9b40, a_avalanche_destroy_all, "Avalanche_DestroyAll"),
    (0x002d_aa78, a_c_board_spark_fx_reset, "cBoardSparkFX_Reset"),
    (
        0x002d_bf80,
        a_c_ps2_fog_particle_man_base_ctor,
        "cPS2FogParticleMan_BaseCtor",
    ),
    (0x002e_8560, a_c_board_trail_fx_reset, "cBoardTrailFX_Reset"),
    (
        0x002f_53b0,
        a_world_light_man_free_overlap_lists,
        "WorldLightMan_FreeOverlapLists",
    ),
    (
        0x002f_5998,
        a_world_light_man_reset_regions,
        "WorldLightMan_ResetRegions",
    ),
    (
        0x002f_59d0,
        a_world_light_man_evict_oldest_instance,
        "WorldLightMan_EvictOldestInstance",
    ),
    (
        0x002f_5b68,
        a_world_light_man_find_strongest_lights,
        "WorldLightMan_FindStrongestLights",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman`).
    const GATE: u32 = DATA + 0x3f30;
    const MAGIC: u32 = 0x5e27_002b;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x177_f000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    /// Allocator fixture control and arena for the overlap-list test.
    const ALLOC_CTRL: u32 = F + 0x3e000;
    const ALLOC_ARENA: u32 = F + 0x10000;

    /// Strongest-light fixture layout.
    const LIGHT_OUT: u32 = F + 0x1000;
    const LIGHT_MGR: u32 = F + 0x2000;
    const LIGHT_OBJS: u32 = F + 0x3000;
    const LIGHT_SCORES: u32 = F + 0x8000;
    const LIGHT_CTRL: u32 = F + 0x8f00;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    macro_rules! gated_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $( hook(addr_of_mut!($slot), $name, prev_cell($name)); )*
                    hook(
                        addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                        fake_00317d70,
                        prev_cell(fake_00317d70),
                    );
                    hook(
                        addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F5D30),
                        fake_002f5d30,
                        prev_cell(fake_002f5d30),
                    );
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_002d9a80, 0x002d_9a80, ssx3_ee::s09::OVERRIDE_002D9A80, ssx3_ee::s09::f_002d9a80__generated;
        fake_00317e50, 0x0031_7e50, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_ee::s10::f_00317e50__generated;
        fake_00317e98, 0x0031_7e98, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_ee::s10::f_00317e98__generated;
        fake_00416210, 0x0041_6210, ssx3_ee::s15::OVERRIDE_00416210, ssx3_ee::s15::f_00416210__generated;
    }

    /// `operator new` fake: returns distinct buffers in the fixture arena, one per call.
    fn fake_00317d70(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00317d70),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW, ra);
        let n = c.bus.read32(ALLOC_CTRL);
        c.bus.write32(ALLOC_CTRL, n.wrapping_add(1));
        c.g[V0][0] = ALLOC_ARENA.wrapping_add(n.wrapping_mul(0x1000)) as u64;
    }

    /// `WorldLightMan_LightContribution` fake: answers the fixture's score table.
    fn fake_002f5d30(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002f5d30),
                ssx3_ee::s09::f_002f5d30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIGHT_CONTRIBUTION, ra);
        let n = c.bus.read32(LIGHT_CTRL);
        c.bus.write32(LIGHT_CTRL, n.wrapping_add(1));
        c.f[0] = c.bus.read32(LIGHT_SCORES.wrapping_add(4 * (n % 8)));
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    pair_u64!(
        old_rider_base_get_main_state_name,
        new_rider_base_get_main_state_name,
        ssx3_ee::s00::f_00111830__generated,
        a_rider_base_get_main_state_name
    );
    pair_u64!(
        old_rider_base_get_sub_state_name,
        new_rider_base_get_sub_state_name,
        ssx3_ee::s00::f_00111860__generated,
        a_rider_base_get_sub_state_name
    );
    pair_u64!(
        old_c_ps2_fog_particle_man_base_ctor,
        new_c_ps2_fog_particle_man_base_ctor,
        ssx3_ee::s09::f_002dbf80__generated,
        a_c_ps2_fog_particle_man_base_ctor
    );
    pair_u64!(
        old_world_light_man_evict_oldest_instance,
        new_world_light_man_evict_oldest_instance,
        ssx3_ee::s09::f_002f59d0__generated,
        a_world_light_man_evict_oldest_instance
    );

    // --- WorldLightMan_AllocOverlapList (0x2f5298). -------------------------------------------
    // 8 header allocations + 32 node records + 32 instance head slots; straight-line loops (no
    // data branches). Branch coverage: all loop arms are fixed-count.
    #[test]
    fn world_light_man_alloc_overlap_list_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002f5298__generated,
            a_world_light_man_alloc_overlap_list,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5298);
                fill(c, &mut r, 0x004f_f120, 4);
                let this = F + 0x100 + 0x40 * (seed % 4) as u32;
                fill(c, &mut r, this, 0x3400 / 4);
                c.g[A0][0] = sx(this);
                c.bus.write32(ALLOC_CTRL, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_GetMainStateName (0x111830). ------------------------------------------------
    // Branches reached: state < 7 (indices 0,6 and random 0..6) -> table load; state >= 7
    // (7, 0xffffffff, 0x80000000, random) -> default name.
    #[test]
    fn rider_base_get_main_state_name_boundary() {
        fakes::boundary_mapped(
            old_rider_base_get_main_state_name,
            new_rider_base_get_main_state_name,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_1830);
                let this = F + 0x100 + 0x10 * (seed % 8) as u32;
                fill(c, &mut r, this, 4);
                let state = match seed % 6 {
                    0 => 0,
                    1 => 6,
                    2 => 7,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(this + 0xde0, state);
                for i in 0..7u32 {
                    c.bus.write32(0x0045_9d70 + 4 * i, r.next_u32());
                }
                c.bus.write32(0x0045_6c48, r.next_u32());
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_GetSubStateName (0x111860). -------------------------------------------------
    // Branches reached: state < 15 (indices 0,14 and random 0..14) -> table load; state >= 15
    // (15, 0xffffffff, 0x80000000, random) -> default name.
    #[test]
    fn rider_base_get_sub_state_name_boundary() {
        fakes::boundary_mapped(
            old_rider_base_get_sub_state_name,
            new_rider_base_get_sub_state_name,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_1860);
                let this = F + 0x100 + 0x10 * (seed % 8) as u32;
                fill(c, &mut r, this, 4);
                let state = match seed % 6 {
                    0 => 0,
                    1 => 14,
                    2 => 15,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(this + 0xde4, state);
                for i in 0..15u32 {
                    c.bus.write32(0x0045_9dc8 + 4 * i, r.next_u32());
                }
                c.bus.write32(0x0045_6c48, r.next_u32());
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_DestroyAll (0x2d9b40). ------------------------------------------------------
    // Branches reached: empty list head; one/two list nodes; child chains of length 0/1/2;
    // list chain stopping after 1/2 entries; 0x9c4/0x9c8 all four (zero/nonzero) combinations.
    #[test]
    fn avalanche_destroy_all_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002d9b40__generated,
            a_avalanche_destroy_all,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_9b40);
                c.g[GP][0] = GAME_GP as u64;
                let base = F + 0x1000;
                fill(c, &mut r, base, 0x1000 / 4);
                let h0 = base;
                let h1 = base + 0x100;
                let h2 = base + 0x200;
                let c00 = base + 0x400;
                let c01 = base + 0x500;
                let c10 = base + 0x600;
                c.bus.write32(h0 + 4, if seed % 3 == 0 { 0 } else { c00 });
                c.bus.write32(h0 + 8, if seed % 4 == 0 { 0 } else { h1 });
                c.bus.write32(h1 + 4, if seed % 2 == 0 { 0 } else { c10 });
                c.bus.write32(h1 + 8, if seed % 4 == 1 { 0 } else { h2 });
                c.bus.write32(h2 + 4, 0);
                c.bus.write32(h2 + 8, 0);
                c.bus
                    .write32(c00 + 0xf4, if seed % 5 == 0 { 0 } else { c01 });
                c.bus.write32(c01 + 0xf4, 0);
                c.bus.write32(c10 + 0xf4, 0);
                c.bus
                    .write32(GAME_GP + 0x9c0, if seed % 4 == 2 { 0 } else { h0 });
                let (p, q) = match seed % 4 {
                    0 => (0, base + 0x900),
                    1 => (base + 0x800, 0),
                    2 => (0, 0),
                    _ => (base + 0x800, base + 0x900),
                };
                c.bus.write32(GAME_GP + 0x9c4, p);
                c.bus.write32(GAME_GP + 0x9c8, q);
                c.bus.write32(GAME_GP + 0x9cc, r.next_u32());
                c.bus.write32(GAME_GP + 0x9d0, r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoardSparkFX_Reset (0x2daa78). -------------------------------------------------------
    // Straight line (no data branches); random descriptor/position/object words exercise every
    // bit mask and both texture-handle patches.
    #[test]
    fn c_board_spark_fx_reset_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002daa78__generated,
            a_c_board_spark_fx_reset,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_aa78);
                c.g[GP][0] = GAME_GP as u64;
                let this = F + 0x100 + 0x20 * (seed % 8) as u32;
                fill(c, &mut r, this, 0xa8 / 4);
                fill(c, &mut r, 0x004f_f130, 4);
                fill(c, &mut r, 0x0050_1420, 5);
                let texman = F + 0x800;
                c.bus.write32(texman + 0xfa8, r.next_u32());
                c.bus.write32(GAME_GP - 0x854, texman);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2FogParticleMan_BaseCtor (0x2dbf80). -----------------------------------------------
    // Straight line; whole 64-bit `this` with zero and noncanonical upper words returns intact.
    #[test]
    fn c_ps2_fog_particle_man_base_ctor_boundary() {
        fakes::boundary_mapped(
            old_c_ps2_fog_particle_man_base_ctor,
            new_c_ps2_fog_particle_man_base_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_bf80);
                let this = F + 0x100 + 0x10 * (seed % 8) as u32;
                fill(c, &mut r, this, 4);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(this, high);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoardTrailFX_Reset (0x2e8560). -------------------------------------------------------
    // The 54-iteration record fill is fixed-count; fixture variants share all six base pointers
    // (alias), pair them, or give six distinct buffers, with random edge float templates.
    #[test]
    fn c_board_trail_fx_reset_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002e8560__generated,
            a_c_board_trail_fx_reset,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_8560);
                c.g[GP][0] = GAME_GP as u64;
                let this = F + 0x100 + 0x40 * (seed % 4) as u32;
                fill(c, &mut r, this, 0xe4 / 4);
                let base = F + 0x10000;
                fill(c, &mut r, base, 0x6000 / 4);
                let ptrs = match seed % 4 {
                    0 => [
                        base,
                        base + 0x1000,
                        base + 0x2000,
                        base + 0x3000,
                        base + 0x4000,
                        base + 0x5000,
                    ],
                    1 => [base; 6],
                    2 => [
                        base,
                        base + 0x1000,
                        base,
                        base + 0x1000,
                        base,
                        base + 0x1000,
                    ],
                    _ => [
                        base,
                        base,
                        base + 0x1000,
                        base + 0x1000,
                        base + 0x2000,
                        base + 0x2000,
                    ],
                };
                for (i, off) in TRAIL_FIELDS.iter().enumerate() {
                    c.bus.write32(this.wrapping_add(*off), ptrs[i]);
                }
                fill(c, &mut r, 0x004f_f120, 8);
                for off in [0x14c0u32, 0x14c4, 0x14c8] {
                    c.bus.write32(GAME_GP + off, r.edge_f32());
                }
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldLightMan_FreeOverlapLists (0x2f53b0). --------------------------------------------
    // Fixed eight delete calls; seeds vary the slot pointers (zero and random).
    #[test]
    fn world_light_man_free_overlap_lists_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002f53b0__generated,
            a_world_light_man_free_overlap_lists,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_53b0);
                let this = F + 0x100;
                fill(c, &mut r, this, 0x240 / 4);
                if seed % 3 == 0 {
                    for i in 0..8u32 {
                        c.bus.write32(this + 0x40 + 0x40 * i, 0);
                    }
                }
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldLightMan_ResetRegions (0x2f5998). ------------------------------------------------
    // Straight line; fixed eight-region loop.
    #[test]
    fn world_light_man_reset_regions_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002f5998__generated,
            a_world_light_man_reset_regions,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5998);
                let this = F + 0x100 + 0x10 * (seed % 4) as u32;
                fill(c, &mut r, this, 0x220 / 4);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldLightMan_EvictOldestInstance (0x2f59d0). -----------------------------------------
    // Branches reached: no node below threshold (best = 0 at address 0); chosen node with
    // next!=0/prev!=0, next!=0/prev==0, next==0/prev!=0, next==0/prev==0; signed priority and
    // threshold wrap edges (0, 0x7fffffff, 0xffffffff, 0x80000000).
    #[test]
    fn world_light_man_evict_oldest_instance_boundary() {
        fakes::boundary_mapped(
            old_world_light_man_evict_oldest_instance,
            new_world_light_man_evict_oldest_instance,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_59d0);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x32a0 / 4);
                let thr = match seed % 7 {
                    0 => 0u32,
                    1 => 0x7fff_ffff,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => (seed % 50) as u32,
                };
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = ptr_hi(thr, high);

                let min = (thr.wrapping_add(1)) as i32 as i64;
                let no_match = seed % 5 == 0 || min == i32::MIN as i64;
                let chosen = ((seed / 5) % 32) as u32;
                for i in 0..32u32 {
                    let node = this + 0x210 + 0x180 * i;
                    let prio = if !no_match && i == chosen {
                        min.wrapping_sub(1) as i32 as u32
                    } else {
                        i32::MAX as u32
                    };
                    c.bus.write32(node + 4, prio);
                    c.bus.write32(node + 0x170, 0);
                    c.bus.write32(node + 0x174, 0);
                }
                let prev_target = F + 0x30000 + 0x100 * (seed % 8) as u32;
                let next_target = F + 0x31000 + 0x100 * (seed % 8) as u32;
                fill(c, &mut r, prev_target, 0x180 / 4);
                fill(c, &mut r, next_target, 0x180 / 4);
                if !no_match {
                    let node = this + 0x210 + 0x180 * chosen;
                    match seed % 4 {
                        0 => {
                            c.bus.write32(node + 0x170, prev_target);
                            c.bus.write32(node + 0x174, next_target);
                        }
                        1 => c.bus.write32(node + 0x174, next_target),
                        2 => c.bus.write32(node + 0x170, prev_target),
                        _ => {}
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldLightMan_FindStrongestLights (0x2f5b68). ------------------------------------------
    // Branches reached: max <= 0 (no_out, no lights), count == 0 (no_lights, with and without
    // the clear loop), non-type-6 light, type-6 score <= minScore, brighter light with empty
    // list, s >= score[0] (insert at 0), search stopping at k >= count (append), search
    // stopping at s >= score[k] (middle), full-list insert and front/middle shifts. `k < max`
    // false (insert_ok false) is unreachable under the descending-list invariant: count < max
    // implies k <= count < max, and count == max means s > minScore == score[max-1], so
    // k <= max-1. The `max <= 0` brighter-light halt guards the old body's out-of-array stack
    // read and is not reached by a boundary fixture.
    #[test]
    fn world_light_man_find_strongest_lights_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s09::f_002f5b68__generated,
            a_world_light_man_find_strongest_lights,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5b68);
                let block = seed / 16;
                let class = (seed / 3) % 5;
                let max: i64 = match seed % 16 {
                    0 => 0,
                    1 => -1,
                    _ => 1 + (block % 5) as i64,
                };
                let count = if max <= 0 || seed % 11 == 0 {
                    0
                } else {
                    1 + ((seed / 2) % 5) as u32
                };
                fill(c, &mut r, LIGHT_MGR, 0x300 / 4);
                fill(c, &mut r, LIGHT_OUT, 0x80 / 4);
                c.bus.write32(LIGHT_MGR + 0x210, count);
                for j in 0..count {
                    let light = LIGHT_OBJS + 0x40 * j;
                    fill(c, &mut r, light, 0x40 / 4);
                    let is6 = if block % 3 == 2 {
                        (j + seed / 7) % 3 != 2
                    } else {
                        true
                    };
                    let kind = if is6 {
                        6
                    } else {
                        match seed % 8 {
                            0 => 0,
                            1 => 1,
                            2 => 2,
                            3 => 3,
                            _ => (seed + j) % 8,
                        }
                    };
                    c.bus.write32(light + 8, kind);
                    c.bus.write32(LIGHT_MGR + 0x214 + 4 * j, light);
                }
                let table: [f32; 8] = match class {
                    0 => [3.0, 1.0, 2.0, 4.0, 0.5, 1.5, 2.5, 0.25],
                    1 => [1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0],
                    2 => [0.0, -1.0, 2.0, 0.0, 3.0, 1.0, 0.5, 4.0],
                    3 => [3.0, 2.0, 1.0, 0.5, 4.0, 1.0, 2.0, 3.0],
                    _ => [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
                };
                for (i, v) in table.iter().enumerate() {
                    c.bus.write32(LIGHT_SCORES + 4 * i as u32, v.to_bits());
                }
                c.bus.write32(LIGHT_CTRL, 0);
                let a = F + 0x100;
                let b = F + 0x200;
                let high_a = high_bits(&mut r, seed);
                let high_b = high_bits(&mut r, seed / 3);
                c.g[A0][0] = ptr_hi(a, high_a);
                c.g[A1][0] = ptr_hi(b, high_b);
                c.g[A2][0] = sx(LIGHT_MGR);
                c.g[A3][0] = sx(LIGHT_OUT);
                c.g[T0][0] = max as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}

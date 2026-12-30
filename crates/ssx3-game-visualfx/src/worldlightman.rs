//! `worldlightman` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-1`): the world light manager's overlap-list allocator and
//! cache helpers, the rider state-name getters, the avalanche/hash-table destroyer resets, the
//! spark/trail effect resets, the fog-particle base constructor and the strongest-light selector.
//!
//! Guest objects and tables stay in guest RAM at their original layouts, reached through named
//! offsets; the rider handler parts (spark and trail FX, the state words) go through the typed
//! accessors. Calls into code that is still register-level (`operator new`/`delete`,
//! `Avalanche_FreeHistories`, the byte fill at `0x416210`, `EA_MemFree` and
//! `WorldLightMan_LightContribution`) go by address through [`call_full`]/[`gcall`] so the call
//! logs match the generated bodies'. The trail reset does its per-vertex colour arithmetic
//! on [`FpuF32`] in the old operation order.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (the
//! strongest-light selector's score buffer is a Rust `Vec`); FPU/GPR scratch leftovers of void
//! functions; stale argument lanes for callees that ignore them. The strongest-light selector
//! halts with a message when a brighter light is seen with `max <= 0`, where the old body
//! indexes its score array at `max - 1` outside the array (undefined stack read). Kernel
//! services: none.

/// `operator new(size, type, flags, alignment)` at `0x0031_7d70`.
#[cfg(test)]
const OPERATOR_NEW: u32 = 0x0031_7d70;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, Vec4};
use crate::worldlightman_2::light_contribution_at;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
#[cfg(test)]
use ssx3_game_base::abi::arg;
#[cfg(test)]
use ssx3_game_base::abi::arg64;
use ssx3_game_base::fog::with_fog_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lighting::{
    ENTRIES, NODES, entry_addr, hash_slot, node_addr, read_light_entry, read_overlap_node,
    read_world_light_man, with_light_entry, with_overlap_node, with_world_light_man,
};
use ssx3_game_base::race::rider_handler::{
    RIDER_HANDLER_STATE, read_board_spark_fx, read_board_trail_fx, read_rider_handler_state,
    with_board_spark_fx, with_board_trail_fx,
};
use ssx3_game_base::race::{OverlapKind, OverlapList, overlaps};

type R<T> = Result<T, Unwound>;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `WorldLightMan_LightContribution(self, point, light)` at `0x002f_5d30`.
const LIGHT_CONTRIBUTION: u32 = 0x002f_5d30;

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

const SPARK_TEX_A: u32 = 0x8c;
const SPARK_TEX_B: u32 = 0xa0;

/// `gp - 0x854`: the texture manager pointer; `+ 0xfa8` is the texture handle.
const GP_TEXMAN: u32 = 0x854;
const TEX_HANDLE_OFF: u32 = 0xfa8;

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
    icall(c, target, &Args::whole(&regs))?;
    Ok(())
}

// --- Rider state names. ------------------------------------------------------------------------

/// `const char* RiderBase_GetMainStateName(RiderBase* self)` (0x111830): index
/// `*(u32*)(self + 0xde0)` into the seven-entry main-state name table, or the default name.
pub fn rider_base_get_main_state_name(c: &mut Cpu, this: u32) -> u32 {
    let state = read_rider_handler_state(c, this.wrapping_add(RIDER_HANDLER_STATE), |h| {
        h.motion_state
    }) as u32;
    if state < 7 {
        c.lw(RIDER_MAIN_NAMES.wrapping_add(state << 2)) as u32
    } else {
        RIDER_DEFAULT_NAME
    }
}

/// `const char* RiderBase_GetSubStateName(RiderBase* self)` (0x111860): index
/// `*(u32*)(self + 0xde4)` into the fifteen-entry sub-state name table, or the default name.
pub fn rider_base_get_sub_state_name(c: &mut Cpu, this: u32) -> u32 {
    let state = read_rider_handler_state(c, this.wrapping_add(RIDER_HANDLER_STATE), |h| {
        h.control_state
    }) as u32;
    if state < 15 {
        c.lw(RIDER_SUB_NAMES.wrapping_add(state << 2)) as u32
    } else {
        RIDER_DEFAULT_NAME
    }
}

// --- WorldLightMan overlap lists. --------------------------------------------------------------

/// `void WorldLightMan_AllocOverlapList(WorldLightMan* self)` (0x2f5298): build the eight
/// overlap nodes (each free, with a fresh [`OverlapList`]), clear the 32 cache entries' key,
/// stamp, position row and links and clear the entry count and the 32 hash heads.
pub fn world_light_man_alloc_overlap_list(c: &mut Cpu, this: u32) -> R<()> {
    for k in 0..NODES {
        let node = node_addr(this, k);
        with_overlap_node(c, node, |n| {
            n.rid = u32::MAX;
            n.tick = 0;
        });
        let buf = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            OverlapList::SIZE,
            0x0048_7cd8,
            0x2000_0000,
            0,
        )?;
        // The owner word is read after the allocation call, as the old body does.
        let owner = read_world_light_man(c, this, |w| w.nash);
        with_overlap_node(c, node, |n| n.overlap_list = buf as u32);
        c.object::<OverlapList>(buf).init(owner);
    }

    // Every entry starts free, at the default origin row, unlinked.
    let row = c.bus.read128(DEFAULT_ROW0);
    let pos = <[f32; 4] as GuestField>::from_le(&row.to_le_bytes());
    for k in 0..ENTRIES {
        with_light_entry(c, entry_addr(this, k), |e| {
            e.rid = u32::MAX;
            e.tick = 0;
            e.pos = pos;
            e.overlap_node = 0;
            e.next = 0;
            e.prev = 0;
        });
    }

    with_world_light_man(c, this, |w| {
        w.num_entries = 0;
        w.hash = [0; 32];
    });
    Ok(())
}

/// `void WorldLightMan_FreeOverlapLists(WorldLightMan* self)` (0x2f53b0): delete the eight
/// overlap lists the nodes hold.
pub fn world_light_man_free_overlap_lists(c: &mut Cpu, this: u32) -> R<()> {
    for k in 0..NODES {
        let buf = read_overlap_node(c, node_addr(this, k), |n| n.overlap_list);
        let _ = ssx3_game_mem::delete::call_builtin_delete_a(c, buf)?;
    }
    Ok(())
}

// --- WorldLightMan regions and instances. ------------------------------------------------------

/// `void WorldLightMan_ResetRegions(WorldLightMan* man)` (0x2f5998): free all eight overlap
/// nodes (key -1).
pub fn world_light_man_reset_regions(c: &mut Cpu, this: u32) {
    for k in 0..NODES {
        with_overlap_node(c, node_addr(this, k), |n| n.rid = u32::MAX);
    }
}

/// `void* WorldLightMan_EvictOldestInstance(WorldLightMan* self, int threshold)` (0x2f59d0):
/// pick the cache entry with the smallest stamp below `(u32)threshold + 1` (signed), unlink it
/// from its hash chain and return it, or 0 when no entry qualifies (the unlink then works on the
/// words at address 0, as the old body does). Returns the whole sign-extended entry pointer.
pub fn world_light_man_evict_oldest_instance(c: &mut Cpu, this: u32, threshold: u32) -> u64 {
    let mut min = (threshold.wrapping_add(1)) as i32 as i64;
    let mut best = 0u32;
    for k in 0..ENTRIES {
        let entry = entry_addr(this, k);
        let tick = read_light_entry(c, entry, |e| e.tick) as i64;
        if tick < min {
            min = tick;
            best = entry;
        }
    }

    let (rid, next, prev) = read_light_entry(c, best, |e| (e.rid, e.next, e.prev));
    if prev != 0 {
        // Not the head of its chain: link the neighbours together.
        with_light_entry(c, prev, |e| e.next = next);
        if next != 0 {
            with_light_entry(c, next, |e| e.prev = prev);
        }
    } else {
        // The head: the chain starts at the next entry.
        with_world_light_man(c, this, |w| w.hash[hash_slot(rid) as usize] = next);
        if next != 0 {
            with_light_entry(c, next, |e| e.prev = 0);
        }
    }
    sx(best)
}

// --- Avalanche destroy and board effects resets. -----------------------------------------------

/// `void Avalanche_DestroyAll()` (0x2d9b40): release the avalanche history chains at `gp+0x9c0`,
/// clear the manager tables and release the optional buffer pair at `gp+0x9c4`/`gp+0x9c8`.
pub fn avalanche_destroy_all(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let _ = crate::avalanche::call_avalanche_free_histories(c)?;

    let mut head = c.lw(gp.wrapping_add(GP_AVALANCHE_LIST)) as u32;
    if head != 0 {
        let mut node = c.lw(head.wrapping_add(4)) as u32;
        loop {
            let list = head;
            while node != 0 {
                let next = c.lw(node.wrapping_add(0xf4)) as u32;
                let _ = ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
                node = next;
            }
            head = c.lw(list.wrapping_add(8)) as u32;
            let _ = ssx3_game_mem::delete::call_builtin_delete_a(c, list)?;
            if head != 0 {
                node = c.lw(head.wrapping_add(4)) as u32;
            } else {
                break;
            }
        }
    }

    c.sw(gp.wrapping_add(GP_AVALANCHE_LIST), 0);
    c.sw(gp.wrapping_add(GP_AVALANCHE_CLEAR), 0);
    let _ = ssx3_game_libc::mem::call_memset(c, AVALANCHE_FILL_BASE, 0, AVALANCHE_FILL_BYTES)?;
    let ptr = c.lw(gp.wrapping_add(GP_AVALANCHE_PTR)) as u32;
    let flag = c.lw(gp.wrapping_add(GP_AVALANCHE_FLAG)) as u32;
    if ptr != 0 && flag != 0 {
        let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, ptr)?;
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

    let pos = Vec4::from_bits(c.bus.read128(DEFAULT_POS)).to_f32s();
    with_board_spark_fx(c, this, |s| {
        s.render_sparks = 0;
        s.flash_base_position = pos;
        s.render_spark_flash = 0;
        s.render_chunks = 0;
    });

    let desc_lo = c.bus.read64(DEFAULT_GS_DESC);
    let desc_hi = c.bus.read64(DEFAULT_GS_DESC + 8);
    let desc_w4 = c.bus.read32(DEFAULT_GS_DESC + 0x10);
    let desc_words = [
        desc_lo as u32,
        (desc_lo >> 32) as u32,
        desc_hi as u32,
        (desc_hi >> 32) as u32,
    ];
    with_board_spark_fx(c, this, |s| s.spark_draw_state.m_bit_groups = desc_words);
    // Word 4 of the draw state record: no named field, the record owns the bytes.
    c.lend_span(this.wrapping_add(SPARK_TEX_A), 4, |c| {
        c.sw(this.wrapping_add(SPARK_TEX_A), desc_w4 as u64)
    });

    let [_, mut w0, mut w1, _] = read_board_spark_fx(c, this, |s| s.spark_draw_state.m_bit_groups);
    w0 |= 0x0040_0000;
    w1 &= 0xffff_fc1f;
    w0 &= 0xfe7f_ffff;
    let texman = c.lw(gp.wrapping_sub(GP_TEXMAN)) as u32;
    w0 &= 0xffcf_ffff;
    w1 |= 0xe0;
    w0 &= 0xfff0_0fff;
    with_board_spark_fx(c, this, |s| s.spark_draw_state.m_bit_groups[2] = w1);
    w0 &= 0xffff_fffc;
    w0 |= 0x2;
    w0 &= 0xffff_ff83;
    w0 |= 0x1c;
    with_board_spark_fx(c, this, |s| s.spark_draw_state.m_bit_groups[1] = w0);
    let tex = c.lw(texman.wrapping_add(TEX_HANDLE_OFF)) as u32;
    // Word 4 of the draw state record: no named field, the record owns the bytes.
    c.lend_span(this.wrapping_add(SPARK_TEX_A), 4, |c| {
        c.sh(this.wrapping_add(SPARK_TEX_A), tex as u64)
    });

    let desc2_lo = c.bus.read64(DEFAULT_GS_DESC);
    let desc2_hi = c.bus.read64(DEFAULT_GS_DESC + 8);
    let desc2_w4 = c.bus.read32(DEFAULT_GS_DESC + 0x10);
    let desc2_words = [
        desc2_lo as u32,
        (desc2_lo >> 32) as u32,
        desc2_hi as u32,
        (desc2_hi >> 32) as u32,
    ];
    with_board_spark_fx(c, this, |s| {
        s.spark_flash_draw_state.m_bit_groups = desc2_words
    });
    // Word 4 of the draw state record: no named field, the record owns the bytes.
    c.lend_span(this.wrapping_add(SPARK_TEX_B), 4, |c| {
        c.sw(this.wrapping_add(SPARK_TEX_B), desc2_w4 as u64)
    });

    let [mut w90, mut v0, mut v1, _] =
        read_board_spark_fx(c, this, |s| s.spark_flash_draw_state.m_bit_groups);
    v0 |= 0x0040_0000;
    let texman2 = c.lw(gp.wrapping_sub(GP_TEXMAN)) as u32;
    v1 &= 0xffff_fc1f;
    v0 &= 0xfe7f_ffff;
    v1 |= 0xe0;
    v0 &= 0xffcf_ffff;
    with_board_spark_fx(c, this, |s| s.spark_flash_draw_state.m_bit_groups[2] = v1);
    v0 &= 0xfff0_0fff;
    v0 |= 0x9000;
    v0 &= 0xffff_fffc;
    w90 |= 0xc;
    v0 |= 0x2;
    v0 &= 0xffff_ff83;
    v0 |= 0x1c;
    with_board_spark_fx(c, this, |s| s.spark_flash_draw_state.m_bit_groups[1] = v0);
    let tex2 = c.lw(texman2.wrapping_add(TEX_HANDLE_OFF)) as u32;
    with_board_spark_fx(c, this, |s| s.spark_flash_draw_state.m_bit_groups[0] = w90);
    // Word 4 of the draw state record: no named field, the record owns the bytes.
    c.lend_span(this.wrapping_add(SPARK_TEX_B), 4, |c| {
        c.sh(this.wrapping_add(SPARK_TEX_B), tex2 as u64)
    });
}

/// `void cPS2FogParticleMan_BaseCtor(cPS2FogParticleMan* this)` (0x2dbf80): clear the first
/// word, install the fog-particle v-table at `+4` and return the whole incoming `this`.
pub fn c_ps2_fog_particle_man_base_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    with_fog_man(c, this, |m| {
        m.num_sphere = 0;
        m.vptr = FOG_PARTICLE_VTABLE;
    });
    this_full
}

/// `void cBoardTrailFX_Reset(cBoardTrailFX* self)` (0x2e8560): reset the fade/alpha words,
/// copy the three default colour quads and fill the 54 trail vertex records.
pub fn c_board_trail_fx_reset(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;
    let one = FpuF32::ONE;

    let q_b0 = Vec4::from_bits(c.bus.read128(DEFAULT_POS)).to_f32s();
    let q_c0 = Vec4::from_bits(c.bus.read128(DEFAULT_ROW0)).to_f32s();
    let q_d0 = Vec4::from_bits(c.bus.read128(DEFAULT_ROW0)).to_f32s();
    with_board_trail_fx(c, this, |t| {
        t.state = 2;
        t.buf_len = 0;
        t.buf_head = 0;
        t.cur_alpha = 0.0;
        t.cur_depth = 0.0;
        t.cur_height = 0.0;
        t.light_side = 0.0;
        t.last_cen = q_b0;
        t.last_vel = q_c0;
        t.left_rand_width = one.to_f32();
        t.last_side = q_d0;
        t.right_rand_width = one.to_f32();
        t.delay_sampling = 0;
    });

    // The six vertex-buffer base pointers (`buf_verts[0..6]`), in the old body's field order
    // 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24.
    let verts = read_board_trail_fx(c, this, |t| t.buf_verts);
    let mut t3: u32 = 0;
    let mut t2: u32 = 0;
    loop {
        // First component stores.
        let addr = t2.wrapping_add(verts[2]);
        let c2 = c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 8));
        let t_bits = if t3 & 1 != 0 { FpuF32::ONE.0 } else { 0 };
        t3 = t3.wrapping_add(1);
        c.sw(addr, c2 as u64);
        let more = (t3 as i32 as i64) < TRAIL_COMPONENTS;

        let addr = t2.wrapping_add(verts[0]);
        let t4 = c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 4));
        c.sw(addr, t4 as u64);
        let addr = t2.wrapping_add(verts[3]);
        let t0 = c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE));
        c.sw(addr, t0 as u64);

        let addr = t2.wrapping_add(verts[4]);
        let c0 = FpuF32(c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE)));
        let inv0 = FpuF32::ONE - c0;
        c.sw(addr, inv0.0 as u64);
        let addr = t2.wrapping_add(verts[1]);
        let c1 = FpuF32(c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 4)));
        let inv1 = FpuF32::ONE - c1;
        c.sw(addr, inv1.0 as u64);
        let addr = t2.wrapping_add(verts[5]);
        let c2f = FpuF32(c.bus.read32(gp.wrapping_add(GP_TRAIL_TEMPLATE + 8)));
        let inv2 = FpuF32::ONE - c2f;
        c.sw(addr, inv2.0 as u64);

        // Second channel (+4) and third channel (+8): the six strip pointers, in store order.
        for (delta, value) in [(4u32, t_bits), (8, one.0)] {
            for i in [5usize, 1, 4, 3, 0, 2] {
                c.sw(t2.wrapping_add(verts[i]).wrapping_add(delta), value as u64);
            }
        }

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
/// the overlap list `mgr`, as light pointers in descending
/// `WorldLightMan_LightContribution(a, b, light)` score order, `0` for the empty slots (`max <= 0`
/// gives none). A typed caller keeps the list in Rust instead of lending the old body a guest
/// `out` buffer.
pub fn find_strongest_lights_value(c: &mut Cpu, a: u64, b: u64, mgr: u32, max: i64) -> R<Vec<u32>> {
    strongest_lights(c, mgr, max, |c, light| {
        call_full(c, LIGHT_CONTRIBUTION, [a, b, sx(light), 0, 0, 0, 0, 0])?;
        Ok(FpuF32(c.f[0]))
    })
}

/// [`find_strongest_lights_value`] with the point by value: the scores come from
/// [`light_contribution_at`] directly, with no guest call to `LightContribution`.
pub fn find_strongest_lights_at(
    c: &mut Cpu,
    point: [FpuF32; 3],
    mgr: u32,
    max: i64,
) -> R<Vec<u32>> {
    strongest_lights(c, mgr, max, |c, light| {
        Ok(light_contribution_at(c, point, light))
    })
}

/// The selector: `score(c, light)` is the light's `LightContribution`.
fn strongest_lights(
    c: &mut Cpu,
    mgr: u32,
    max: i64,
    mut score_of: impl FnMut(&mut Cpu, u32) -> R<FpuF32>,
) -> R<Vec<u32>> {
    let n = if max > 0 { max as u32 } else { 0 };
    let mut out = vec![0u32; n as usize];
    let mut score = vec![FpuF32::ZERO; n as usize];

    let mut min_score = FpuF32::ZERO;
    let mut selected: i64 = 0;

    for light in overlaps(
        c,
        mgr,
        OverlapKind::Typed,
        "WorldLightMan_FindStrongestLights",
    )? {
        if c.lw(light.wrapping_add(8)) == 6 {
            let s = score_of(c, light)?;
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
                    out[k as usize] = light;
                    score[k as usize] = s;
                }
                min_score = score[last as usize];
            }
        }
    }
    Ok(out)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_world_light_man_alloc_overlap_list(c: &mut Cpu) {
    adapt(c, e_world_light_man_alloc_overlap_list)
}

fn e_world_light_man_alloc_overlap_list(c: &mut Cpu, a: &Args) -> Done {
    world_light_man_alloc_overlap_list(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_base_get_main_state_name(c: &mut Cpu) {
    adapt(c, e_rider_base_get_main_state_name)
}

fn e_rider_base_get_main_state_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_base_get_main_state_name(c, a.w(0))))
}

fn a_rider_base_get_sub_state_name(c: &mut Cpu) {
    adapt(c, e_rider_base_get_sub_state_name)
}

fn e_rider_base_get_sub_state_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_base_get_sub_state_name(c, a.w(0))))
}

fn a_avalanche_destroy_all(c: &mut Cpu) {
    adapt(c, e_avalanche_destroy_all)
}

fn e_avalanche_destroy_all(c: &mut Cpu, _: &Args) -> Done {
    avalanche_destroy_all(c)?;
    Ok(Out::VOID)
}

fn a_c_board_spark_fx_reset(c: &mut Cpu) {
    adapt(c, e_c_board_spark_fx_reset)
}

fn e_c_board_spark_fx_reset(c: &mut Cpu, a: &Args) -> Done {
    c_board_spark_fx_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_c_ps2_fog_particle_man_base_ctor(c: &mut Cpu) {
    adapt(c, e_c_ps2_fog_particle_man_base_ctor)
}

fn e_c_ps2_fog_particle_man_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_ps2_fog_particle_man_base_ctor(c, a.d(0))))
}

fn a_c_board_trail_fx_reset(c: &mut Cpu) {
    adapt(c, e_c_board_trail_fx_reset)
}

fn e_c_board_trail_fx_reset(c: &mut Cpu, a: &Args) -> Done {
    c_board_trail_fx_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_world_light_man_free_overlap_lists(c: &mut Cpu) {
    adapt(c, e_world_light_man_free_overlap_lists)
}

fn e_world_light_man_free_overlap_lists(c: &mut Cpu, a: &Args) -> Done {
    world_light_man_free_overlap_lists(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_world_light_man_reset_regions(c: &mut Cpu) {
    adapt(c, e_world_light_man_reset_regions)
}

fn e_world_light_man_reset_regions(c: &mut Cpu, a: &Args) -> Done {
    world_light_man_reset_regions(c, a.w(0));
    Ok(Out::VOID)
}

fn a_world_light_man_evict_oldest_instance(c: &mut Cpu) {
    adapt(c, e_world_light_man_evict_oldest_instance)
}

fn e_world_light_man_evict_oldest_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_light_man_evict_oldest_instance(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_world_light_man_find_strongest_lights(c: &mut Cpu) {
    adapt(c, e_world_light_man_find_strongest_lights)
}

fn e_world_light_man_find_strongest_lights(c: &mut Cpu, a: &Args) -> Done {
    world_light_man_find_strongest_lights(c, a.d(0), a.d(1), a.w(2), a.w(3), a.d(4) as i64)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderBase_GetSubStateName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_get_sub_state_name(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_get_sub_state_name)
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
        let v = rider_base_get_sub_state_name(c, x0);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_DestroyAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_destroy_all(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d9b40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_destroy_all)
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
        let ra = c.g[RA][0];
        let r = avalanche_destroy_all(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cPS2FogParticleMan_BaseCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_ps2_fog_particle_man_base_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002dbf80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_ps2_fog_particle_man_base_ctor)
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
        let v = c_ps2_fog_particle_man_base_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_GetMainStateName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_get_main_state_name(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111830;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_get_main_state_name)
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
        let v = rider_base_get_main_state_name(c, x0);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    const TRAIL_FIELDS: [u32; 6] = [0x10, 0x14, 0x18, 0x1c, 0x20, 0x24];
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, hold_live};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lighting::adopt_world_light_man;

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
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                    hook(
                        0x0031_7d70,
                        fake_00317d70);
                    hook(
                        0x002f_5d30,
                        fake_002f5d30);
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_002d9a80, 0x002d_9a80, ssx3_ee::s09::OVERRIDE_002D9A80, ssx3_game_base::difftest::fakes::deleted_body;
        fake_00317e50, 0x0031_7e50, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body;
        fake_00317e98, 0x0031_7e98, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body;
        fake_00416210, 0x0041_6210, ssx3_ee::s15::OVERRIDE_00416210, ssx3_game_base::difftest::fakes::deleted_body;
    }

    /// `operator new` fake: returns distinct buffers in the fixture arena, one per call.
    fn fake_00317d70(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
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
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIGHT_CONTRIBUTION, ra);
        let n = c.bus.read32(LIGHT_CTRL);
        c.bus.write32(LIGHT_CTRL, n.wrapping_add(1));
        c.f[0] = c.bus.read32(LIGHT_SCORES.wrapping_add(4 * (n % 8)));
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    pair_u64!(
        new_rider_base_get_main_state_name,
        a_rider_base_get_main_state_name
    );
    pair_u64!(
        new_rider_base_get_sub_state_name,
        a_rider_base_get_sub_state_name
    );
    pair_u64!(
        new_c_ps2_fog_particle_man_base_ctor,
        a_c_ps2_fog_particle_man_base_ctor
    );

    pair_u64!(
        new_world_light_man_evict_oldest_instance,
        a_world_light_man_evict_oldest_instance
    );

    // --- WorldLightMan_AllocOverlapList (0x2f5298). -------------------------------------------
    // 8 header allocations + 32 node records + 32 instance head slots; straight-line loops (no
    // data branches). Branch coverage: all loop arms are fixed-count.
    #[test]
    fn world_light_man_alloc_overlap_list_boundary() {
        fakes::boundary_mapped(
            a_world_light_man_alloc_overlap_list,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5298);
                fill(c, &mut r, 0x004f_f120, 4);
                let this = F + 0x100 + 0x40 * (seed % 4) as u32;
                fill(c, &mut r, this, 0x3400 / 4);
                c.g[A0][0] = sx(this);
                c.bus.write32(ALLOC_CTRL, 0);
                // Half the seeds hold the manager as typed parts.
                if seed % 2 == 1 {
                    adopt_world_light_man(c, this);
                }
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
            new_c_ps2_fog_particle_man_base_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_bf80);
                let this = F + 0x100 + 0x10 * (seed % 8) as u32;
                fill(c, &mut r, this, 4);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(this, high);
                // About half the seeds run the typed path (adopted stale after the raw writes).
                crate::difftest::maybe_stale::<ssx3_game_base::fog::FogParticleMan>(
                    c, &mut r, this,
                );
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
                if seed % 2 == 1 {
                    adopt_world_light_man(c, this);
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
            a_world_light_man_reset_regions,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5998);
                let this = F + 0x100 + 0x10 * (seed % 4) as u32;
                fill(c, &mut r, this, 0x220 / 4);
                if seed % 2 == 1 {
                    adopt_world_light_man(c, this);
                }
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
                if (seed / 4) % 2 == 1 {
                    adopt_world_light_man(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The strongest-light fixture. With `real`, the `LightContribution` fake is off (the real port
    /// scores) on light records of type 0 (the score is the scale word) or another type (score 0).
    fn strongest_setup(c: &mut Cpu, seed: u32, real: bool) {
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
        fill(c, &mut r, LIGHT_MGR, OverlapList::SIZE / 4);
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
        hold_live::<OverlapList>(c, LIGHT_MGR);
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
        if real {
            c.bus.write32(GATE, 0);
            for j in 0..count {
                let light = LIGHT_OBJS + 0x40 * j;
                let ambient = (seed / 5 + j) % 5 != 4;
                c.bus.write32(light + 0x10, if ambient { 0 } else { 3 });
                let score = c.bus.read32(LIGHT_SCORES + 4 * ((seed + j) % 8));
                c.bus.write32(light + 0x18, score);
            }
        }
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
            a_world_light_man_find_strongest_lights,
            96,
            &|c, seed| {
                strongest_setup(c, seed, false);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `find_strongest_lights_at` behind the old body's argument registers: the point is read
    /// from `b` once and the lights go to `out` as the old body leaves them.
    fn a_find_strongest_lights_at(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let point_at = arg(c, 1);
        let point = [0u32, 4, 8].map(|o| FpuF32(c.bus.read32(point_at.wrapping_add(o))));
        let (mgr, out, max) = (arg(c, 2), arg(c, 3), arg64(c, 4) as i64);
        let r = find_strongest_lights_at(c, point, mgr, max);
        if let Ok(lights) = &r {
            for (i, light) in lights.iter().enumerate() {
                c.sw(out.wrapping_add((i as u32).wrapping_mul(4)), *light as u64);
            }
        }
        done_void(c, ra, r.map(|_| ()));
    }

    // --- The value core `find_strongest_lights_at`. ---------------------------------------------
    // Same branches as the pointer version; the `LightContribution` fake is off, so the typed
    // side's direct `light_contribution_at` call scores ambient lights (score = scale word) and
    // lights of another type (score 0).
    /// The old body scores by calling `LightContribution`; the core calls it directly.
    fn contribution_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x002f_5d30 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn find_strongest_lights_at_boundary() {
        fakes::boundary_mapped(
            a_find_strongest_lights_at,
            96,
            &|c, seed| strongest_setup(c, seed, true),
            contribution_map,
            &[],
        );
    }
}

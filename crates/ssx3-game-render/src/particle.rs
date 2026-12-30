//! `particle` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-1`): the dynamic-colour emitter's spawn, constructor, destructor,
//! particle reset, render, spawn-at and the small `mEmitter`/`RailTube`/`PathArrow`/`Bezier`/
//! `BoaderShadow` lifecycle helpers.
//!
//! Emitters, colour/position/velocity rings, render-state stack and globals stay in guest RAM at
//! their original layouts, reached through the named offsets below. Calls into code that is still
//! register-level (including same-unit calls) stay `call_full` calls by address with whole 64-bit
//! argument lanes, so the call logs match the generated twins' calls through the shard wrappers.
//!
//! Floats: `DynamicEmitter_Spawn` advances its rate/time on [`FpuF32`] in the old `mul.s`/`add.s`
//! and `cvt.w.s` order, and the jitter age runs `(r - 1) + 1` as the old `sub.s`/`add.s` pair;
//! `DynamicEmitter_SpawnAt` clamps its four colour channels through [`FpuF32`] (`mul.s`, the
//! total-order `c.le.s`, `min.s` and `cvt.w.s`). `mEmitter_Render` only truncates its frame
//! counter. The render-state copies keep the old unaligned qword pairs and aligned-down word.
//!
//! `DynamicEmitter_Load` (0x0037_1318): the 0x14-byte stream record is read by the data object's
//! `read` virtual (`vt+0x10/+0x14`) into lent guest memory (`scratch::lend`) for that one call
//! (the stream's own ABI: the callee fills the caller's buffer); its five words are read back
//! once, right after the call, and stored into the emitter.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, the `mult` LO/HI leftovers of
//! `BezierPatchCache_MarkUsed`, incidental `v0`/FPU leftovers, and event back-edge delivery timing
//! in loops (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due; the old event checks stay at the same back edges). Kernel services: none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{
    ColourEmitter, PARTICLE_IN_DYNAMIC, read_colour_emitter, read_dyn_emitter, with_colour_emitter,
    with_dyn_emitter, with_particle_emitter,
};
use ssx3_game_base::emitter_rings::{read_quad, write_colour, write_quad};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `randUnit`'s float source (0x0031_77f0).
const RANDOM: u32 = 0x0031_77f0;
/// `DynamicEmitter_Spawn(Emitter*, const Vec4*, const Vec4*, int, float)` (0x0037_10d0).
const DYNAMIC_EMITTER_SPAWN: u32 = 0x0037_10d0;
/// `DynamicEmitter_ctor(Emitter*)` (0x0037_0b60).
const DYNAMIC_EMITTER_CTOR: u32 = 0x0037_0b60;
/// `mEmitter_FreeData(mEmitter*, int)` (0x0037_15b0).
const MEMITTER_FREE_DATA: u32 = 0x0037_15b0;
/// `DynamicEmitter_dtor(Emitter*, int)` (0x0037_0c08).
const DYNAMIC_EMITTER_DTOR: u32 = 0x0037_0c08;
/// `DynamicEmitter_ResetParticles(Emitter*)` (0x0037_0d60).
const DYNAMIC_EMITTER_RESET: u32 = 0x0037_0d60;
/// `cMemMan_free(void*)` (0x0031_7e98).
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `operator delete(void*)` (0x0031_7e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `Emitter` / `mEmitter` fields.
#[cfg(test)]
const EMITTER_PERIOD: u32 = 0x0c;
#[cfg(test)]
const EMITTER_TIME: u32 = 0x10;
#[cfg(test)]
const EMITTER_RATE: u32 = 0x14;
const EMITTER_VTABLE: u32 = 0x1f8;
#[cfg(test)]
const EMITTER_RENDER_STATE: u32 = 0x1e4;
#[cfg(test)]
const EMITTER_ENABLED: u32 = 0x174;
#[cfg(test)]
const EMITTER_CAPACITY: u32 = 0x178;
#[cfg(test)]
const EMITTER_CURSOR: u32 = 0x17c;
#[cfg(test)]
const EMITTER_POSITIONS: u32 = 0x1a0;
#[cfg(test)]
const EMITTER_VELOCITIES: u32 = 0x1a4;
const EMITTER_DEFAULT_POS: u32 = 0x1b0;
const EMITTER_DEFAULT_VEL: u32 = 0x1c0;
#[cfg(test)]
const EMITTER_DEFAULT_COLOUR: u32 = 0x1d0;
#[cfg(test)]
const EMITTER_LAYERED: u32 = 0x1e0;
#[cfg(test)]
const EMITTER_LIVE: u32 = 0x1e0;
#[cfg(test)]
const EMITTER_BASE: u32 = 0x04;
#[cfg(test)]
const EMITTER_KIND: u32 = 0x08;
#[cfg(test)]
const EMITTER_FLAGS_A: u32 = 0x1e8;
#[cfg(test)]
const EMITTER_FLAGS_B: u32 = 0x1ec;
#[cfg(test)]
const EMITTER_COLOURS: u32 = 0x204;
const M_EMITTER_VTABLE: u32 = 0x4930d0;
const M_EMITTER_TAG: u32 = 0x0049_30d0;
const RAIL_TUBE_VTABLE: u32 = 0x0049_3068;
const RAIL_TUBE_BASE_VTABLE: u32 = 0x0048_8680;
const RAIL_TUBE_BUFFER: u32 = 0x08;

/// `PS2GraphicsMan` context fields reached through `gp + 0x2a90`.
const GFX_MAN_GP: u32 = 0x2a90;
const CTX_VTABLE: u32 = 0x10d8;
const CTX_TOP: u32 = 0xe84;
const CTX_TEX_IDS: u32 = 0xf50;
const DRAW_ME_SLOT: u32 = 0x2a0;
const RENDER_STATE_SIZE: u32 = 0x14;
const RENDER_STATE_WORD: u32 = 0x10;
const EMITTER_BLEND_TABLE: u32 = 0x0044_b420;

/// `PathArrow` vtable, global initialisation flag and the eight-entry arrow record table.
const PATH_ARROW_VTABLE: u32 = 0x0049_3038;
const PATH_ARROW_READY_GP: u32 = 0x114c;
const PATH_ARROW_FIELD_GP: [u32; 4] = [0x1118, 0x111c, 0x1120, 0x1124];
const PATH_ARROW_TABLE: u32 = 0x0050_4560;
const PATH_ARROW_STRIDE: u32 = 0x30;
const PATH_ARROW_END: u32 = 0x0050_46e0;
const PATH_ARROW_HALFWORD_ONE: u32 = 0x3f80_0000;

/// `BezierPatchCache` list-table base (`+0x18 + idx*4`) and list entry stride.
const BEZIER_LISTS: u32 = 0x18;
const BEZIER_ITEM_STRIDE: u32 = 0x10;
const BEZIER_ITEM_INDEX: u32 = 0x0c;
const BEZIER_BLOCK_STRIDE: u32 = 0x0c;
const BEZIER_BLOCK_FLAGS: u32 = 0x04;
const BEZIER_MASK_LOW: u32 = 0x0c;

/// `BezierManBase` vtable and singleton global (`gp+0x1158`, `D_004A4248`).
const BEZIER_MAN_VTABLE: u32 = 0x0049_3820;
const BEZIER_MAN_VTABLE_SLOT: u32 = 0x04;
const BEZIER_MAN_GLOBAL_GP: u32 = 0x1158;

/// `BoaderShadow_SetParams` fields stored in order.
const SHADOW_PARAM_D: u32 = 0x190;
const SHADOW_PARAMS: [u32; 5] = [0x17c, 0x180, 0x184, 0x188, 0x18c];

/// `gp + 0x28a8..` scratch colour word and its initialised flag (`D_004A5998..D_004A599C`).
const SCRATCH_COLOUR_GP: u32 = 0x28a8;
const SCRATCH_COLOUR_READY_GP: u32 = 0x28ac;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The stream's `read(buf, len)` virtual (`{ i16 delta; i16; u32 fn }` at `vt+0x10`).
const STREAM_READ: u32 = 0x10;

/// `void DynamicEmitter_Load(Emitter* self, Stream* data)` (0x0037_1318): read the 20-byte
/// record `{ a: f32, b: f32, c, d, e }` through the data object's `read` virtual, then store `a` at
/// `self+0`, `b` at `self+0x28`, `d` at `self+0x170`, `c` at `self+0x174` and `e` at `self+0x17c`.
pub fn dynamic_emitter_load(c: &mut Cpu, this_full: u64, data_full: u64) -> R<()> {
    let this = this_full as u32;
    let data = data_full as u32;
    // The 20-byte record is lent to the read virtual and read back once.
    let (a, b, rec_c, rec_d, rec_e) = lend(c, 0x20, |c, buf| -> R<(f32, f32, u32, u32, u32)> {
        let vt = c.bus.read32(data);
        let delta = c.lh(vt.wrapping_add(STREAM_READ)) as u32;
        let read = c.bus.read32(vt.wrapping_add(STREAM_READ + 4));
        call_full(
            c,
            read,
            [
                sx(data.wrapping_add(delta)),
                sx(buf),
                0x14,
                data_full,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok((
            f32::from_bits(c.bus.read32(buf)),
            f32::from_bits(c.bus.read32(buf.wrapping_add(4))),
            c.bus.read32(buf.wrapping_add(8)),
            c.bus.read32(buf.wrapping_add(0xc)),
            c.bus.read32(buf.wrapping_add(0x10)),
        ))
    })?;
    with_dyn_emitter(c, this, |d| {
        d.duration = a;
        d.sub_emitter_id = rec_e as i32;
        d.initialized = rec_d;
        d.enabled = rec_c;
    });
    with_particle_emitter(c, this.wrapping_add(PARTICLE_IN_DYNAMIC), |p| {
        p.end_time = b
    });
    Ok(())
}

#[inline]
fn gp_addr(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// An unaligned 32-bit load as `lwl a+3; lwr a` performs it.
fn read_u32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let s = a & 3;
    let hi_word = c.bus.read32(a.wrapping_add(3) & !3);
    let lo_word = c.bus.read32(a & !3);
    if s == 0 {
        lo_word
    } else {
        (lo_word >> (s * 8)) | (hi_word << ((4 - s) * 8))
    }
}

/// An unaligned 32-bit store as `swl a+3; swr a` performs it (two read-modify-writes, at `a+3`
/// then `a`).
fn write_u32_unaligned(c: &mut Cpu, a: u32, v: u32) {
    const SWL_MASK: [u32; 4] = [0xffff_ff00, 0xffff_0000, 0xff00_0000, 0];
    const SWL_SHIFT: [u32; 4] = [24, 16, 8, 0];
    const SWR_MASK: [u32; 4] = [0, 0x0000_00ff, 0x0000_ffff, 0x00ff_ffff];
    const SWR_SHIFT: [u32; 4] = [0, 8, 16, 24];
    let hi_a = a.wrapping_add(3);
    let s = (hi_a & 3) as usize;
    let mem = c.bus.read32(hi_a & !3);
    let w = (mem & SWL_MASK[s]) | (v >> SWL_SHIFT[s]);
    c.bus.write32(hi_a & !3, w);
    let s = (a & 3) as usize;
    let mem = c.bus.read32(a & !3);
    let w = (mem & SWR_MASK[s]) | (v << SWR_SHIFT[s]);
    c.bus.write32(a & !3, w);
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(a.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(a.wrapping_add(i as u32), byte);
    }
}

/// The 20-byte render-state copy the old bodies emit: two unaligned qword pairs and one word,
/// stored at `dst + 0x14` (the word read/store are the compiler's plain aligned-down `lw`/`sw`).
fn copy_render_state(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = rd64_unaligned(c, src);
    let q1 = rd64_unaligned(c, src.wrapping_add(8));
    let w = c.lw(src.wrapping_add(RENDER_STATE_WORD));
    wr64_unaligned(c, dst.wrapping_add(RENDER_STATE_SIZE), q0);
    wr64_unaligned(c, dst.wrapping_add(RENDER_STATE_SIZE + 8), q1);
    c.sw(dst.wrapping_add(RENDER_STATE_SIZE + RENDER_STATE_WORD), w);
}

/// [`copy_render_state`] from a draw state held as bytes (the emitter's typed words).
fn store_render_state(c: &mut Cpu, state: &[u8; RENDER_STATE_SIZE as usize], dst: u32) {
    let q = |at: usize| u64::from_le_bytes(state[at..at + 8].try_into().expect("qword"));
    let w = u32::from_le_bytes(state[0x10..0x14].try_into().expect("word"));
    wr64_unaligned(c, dst.wrapping_add(RENDER_STATE_SIZE), q(0));
    wr64_unaligned(c, dst.wrapping_add(RENDER_STATE_SIZE + 8), q(8));
    c.sw(
        dst.wrapping_add(RENDER_STATE_SIZE + RENDER_STATE_WORD),
        w as u64,
    );
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- DynamicEmitter_Spawn (0x3710d0). ----------------------------------------------------------

/// The four floats of a vector as the quadword the guest holds.
fn quad_bits(q: [f32; 4]) -> u128 {
    q.iter()
        .enumerate()
        .fold(0u128, |a, (i, f)| a | ((f.to_bits() as u128) << (32 * i)))
}

/// The four words of a guest quadword.
fn quad_words(q: u128) -> [u32; 4] {
    std::array::from_fn(|i| (q >> (32 * i)) as u32)
}

/// The four floats of a guest quadword.
fn bits_quad(q: u128) -> [f32; 4] {
    std::array::from_fn(|i| f32::from_bits((q >> (32 * i)) as u32))
}

/// A quadword read through a caller's pointer: the position, velocity and colour passed to the
/// emitters may point into a rider handler's typed `DynamicSprayFx` (`board_pos`, `burst_pos`,
/// `colour`), so the read opens that object to raw code first.
fn peek_quad(c: &mut Cpu, at: u32) -> u128 {
    c.peek_at(&[at], |c| c.bus.read128(at))
}

/// `void DynamicEmitter_Spawn(Emitter* e, const Vec4* pos, const Vec4* vel, int jitter,
/// float dt /*f12*/)` (0x0037_10d0): if enabled, write the particle at the ring cursor (position,
/// velocity with w = 0 or a random `[1, 2)` when `jitter`), keep the live count, move the cursor
/// back and advance the emitter's clock.
pub fn dynamic_emitter_spawn(
    c: &mut Cpu,
    e_full: u64,
    pos_in: u64,
    vel_in: u64,
    jitter_lane: u64,
    dt: FpuF32,
) -> R<()> {
    let e = e_full as u32;
    // One read of the emitter's words.
    let (enabled, cursor, velocities, positions, live_count, def_pos, def_vel) =
        read_dyn_emitter(c, e, |d| {
            (
                d.enabled,
                d.sub_emitter_id as u32,
                d.velocities,
                d.positions,
                d.enabled_count as u32,
                quad_bits(d.curr_position),
                quad_bits(d.curr_velocity),
            )
        });
    if enabled == 0 {
        return Ok(());
    }

    // Was the slot's previous particle alive (velocity w > 0)?
    let age = FpuF32(read_quad(c, velocities, cursor)[3]);
    let alive = FpuF32::ZERO.lt(age);

    // Live count: a reused live slot without jitter -1, a dead slot with jitter +1.
    let live = match (alive, jitter_lane != 0) {
        (true, false) => Some(live_count.wrapping_sub(1)),
        (false, true) => Some(live_count.wrapping_add(1)),
        _ => None,
    };

    // The position / velocity written (null: the emitter's own defaults, left as they are).
    let mut pos_lane = pos_in;
    let mut new_pos = None;
    let pos_q = if pos_lane == 0 {
        pos_lane = sx(e.wrapping_add(EMITTER_DEFAULT_POS));
        def_pos
    } else {
        let q = peek_quad(c, pos_lane as u32);
        new_pos = Some(q);
        q
    };
    let mut vel_lane = vel_in;
    let mut new_vel = None;
    let vel_q = if vel_lane == 0 {
        vel_lane = sx(e.wrapping_add(EMITTER_DEFAULT_VEL));
        def_vel
    } else {
        let q = peek_quad(c, vel_lane as u32);
        new_vel = Some(q);
        q
    };

    // positions[cursor] = pos, w = 0; velocities[cursor] = vel.
    let mut pos_w = quad_words(pos_q);
    pos_w[3] = 0;
    write_quad(c, positions, cursor, pos_w);
    write_quad(c, velocities, cursor, quad_words(vel_q));

    let slot_age = if jitter_lane != 0 {
        // The old `lq 4, vel` leaves the velocity quad's low word in a0; a1 still holds pos.
        let raw = call_full(
            c,
            RANDOM,
            [vel_q as u64, pos_lane, vel_lane, jitter_lane, 0, 0, 0, 0],
        )? as u32;
        let r_bits = (raw & 0x007f_ffff) | 0x3f80_0000;
        let one = FpuF32::ONE;
        ((FpuF32(r_bits) - one) + one).0
    } else {
        0
    };
    let mut slot = read_quad(c, velocities, cursor);
    slot[3] = slot_age;
    write_quad(c, velocities, cursor, slot);

    // cursor-- (wrap to capacity - 1); time += rate * dt, back to 0 once (int)time reaches the
    // period.
    with_dyn_emitter(c, e, |d| {
        if let Some(n) = live {
            d.enabled_count = n as i32;
        }
        if let Some(q) = new_pos {
            d.curr_position = bits_quad(q);
        }
        if let Some(q) = new_vel {
            d.curr_velocity = bits_quad(q);
        }
        let next = d.sub_emitter_id.wrapping_sub(1);
        d.sub_emitter_id = if next < 0 {
            d.num_sub_emitters.wrapping_sub(1)
        } else {
            next
        };
        let rate = FpuF32(d.flip_texture_rate.to_bits());
        let time = FpuF32(d.current_flip_texture.to_bits());
        let new_time = time + rate * dt;
        let keep = (new_time.to_i32() as i64) < (d.num_flip_textures as i64);
        d.current_flip_texture = f32::from_bits(if keep { new_time.0 } else { 0 });
    });
    Ok(())
}

// --- mEmitter_ctor (0x3714b8). -----------------------------------------------------------------

/// `mEmitter* mEmitter_ctor(mEmitter* self)` (0x0037_14b8): construct the dynamic-emitter base,
/// install the `mEmitter` vtable at `+0x1f8`, clear the two particle list pointers and return
/// `self`.
pub fn emitter_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.object::<ColourEmitter>(this);
    call_full(c, DYNAMIC_EMITTER_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    with_colour_emitter(c, this, |k| {
        k.is_avalanche = 0;
        k.colours = 0;
    });
    c.sw(this.wrapping_add(EMITTER_VTABLE), M_EMITTER_VTABLE as u64);
    Ok(this_full)
}

// --- mEmitter_dtor (0x3714f8). -----------------------------------------------------------------

/// `void mEmitter_dtor(mEmitter* self, int flags)` (0x0037_14f8): install the `mEmitter` vtable,
/// release the emitter's data and destroy the dynamic-emitter base.
pub fn memitter_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(EMITTER_VTABLE), M_EMITTER_TAG as u64);
    call_full(c, MEMITTER_FREE_DATA, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        DYNAMIC_EMITTER_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- mEmitter_ResetParticles (0x371600). ------------------------------------------------------

/// `void mEmitter_ResetParticles(mEmitter* self)` (0x0037_1600): reset the base emitter, then
/// clear the packed colour of every particle (the scratch colour word at `gp+0x28a8` is copied
/// unaligned into each particle slot, initialising it to zero once when its flag is clear).
pub fn memitter_reset_particles(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(c, DYNAMIC_EMITTER_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let count = read_dyn_emitter(c, this, |d| d.num_sub_emitters);
    if count <= 0 {
        return Ok(());
    }
    let colours = read_colour_emitter(c, this, |k| k.colours);
    if c.lw(gp_addr(c, SCRATCH_COLOUR_READY_GP)) == 0 {
        let g = gp_addr(c, SCRATCH_COLOUR_GP);
        for k in 0..4 {
            c.sb(g.wrapping_add(k), 0);
        }
        c.sw(gp_addr(c, SCRATCH_COLOUR_READY_GP), 1);
    }
    let v = read_u32_unaligned(c, gp_addr(c, SCRATCH_COLOUR_GP));
    for i in 0..count as u32 {
        if colours & 3 == 0 {
            write_colour(c, colours, i, v);
        } else {
            write_u32_unaligned(c, i.wrapping_shl(2).wrapping_add(colours), v);
        }
    }
    Ok(())
}

// --- mEmitter_Render (0x371688). ---------------------------------------------------------------

/// `void mEmitter_Render(mEmitter* e, int blend)` (0x0037_1688): if the emitter is visible,
/// layered and its texture id is valid, patch its render state's blend/layer bits and texture,
/// push a copy on the render-state stack and draw it through vtable slot 84.
pub fn m_emitter_render(c: &mut Cpu, e_full: u64, blend: u32) -> R<()> {
    let e = e_full as u32;
    let (enabled, layered, time, base, kind) = read_dyn_emitter(c, e, |d| {
        (
            d.enabled,
            d.enabled_count,
            d.current_flip_texture,
            d.texture_id as u32,
            d.blend_mode,
        )
    });
    if enabled == 0 {
        return Ok(());
    }
    let ctx = c.lw(gp_addr(c, GFX_MAN_GP)) as u32;
    if layered == 0 {
        return Ok(());
    }
    let frame = FpuF32(time.to_bits()).to_i32() as u32;
    let index = base.wrapping_add(frame);
    let tex = c.lw(ctx
        .wrapping_add(CTX_TEX_IDS)
        .wrapping_add(index.wrapping_shl(2)));
    if (tex as i64) < 0 {
        return Ok(());
    }
    let layer = c.lw(EMITTER_BLEND_TABLE.wrapping_add(kind.wrapping_shl(2))) as u32;
    // Patch the layer, blend and texture bits; the render state is the patched draw state.
    let state = with_dyn_emitter(c, e, |d| {
        d.draw_bits[1] = (d.draw_bits[1] & !0x7c) | (layer.wrapping_shl(2) & 0x7c);
        d.draw_bits[2] = (d.draw_bits[2] & !0x3e0) | (blend.wrapping_shl(5) & 0x3e0);
        d.draw_ids[0] = tex as u16;
        let mut state = [0u8; RENDER_STATE_SIZE as usize];
        for (k, w) in d.draw_bits.iter().enumerate() {
            state[4 * k..4 * k + 4].copy_from_slice(&w.to_le_bytes());
        }
        state[0x10..0x12].copy_from_slice(&d.draw_ids[0].to_le_bytes());
        state[0x12..0x14].copy_from_slice(&d.draw_ids[1].to_le_bytes());
        state
    });

    let top = c.lw(ctx.wrapping_add(CTX_TOP)) as u32;
    copy_render_state(c, top, top);
    let top2 = c.lw(ctx.wrapping_add(CTX_TOP)) as u32;
    let new_top = top2.wrapping_add(RENDER_STATE_SIZE);
    c.sw(ctx.wrapping_add(CTX_TOP), new_top as u64);
    store_render_state(c, &state, top2);

    let vt = c.lw(ctx.wrapping_add(CTX_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(DRAW_ME_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(DRAW_ME_SLOT + 4)) as u32;
    let receiver = ctx.wrapping_add(delta);
    call_full(c, target, [sx(receiver), e_full, 0, 0, 0, 0, 0, 0])?;
    let top3 = c.lw(ctx.wrapping_add(CTX_TOP));
    let new_top3 = (top3 as u32).wrapping_sub(RENDER_STATE_SIZE);
    c.sw(ctx.wrapping_add(CTX_TOP), new_top3 as u64);
    Ok(())
}

// --- DynamicEmitter_SpawnAt (0x3717c0). --------------------------------------------------------

/// Clamp one colour channel (`v * 255`, `0 <= x ? min(x, 255) : 0`, `cvt.w.s`).
fn clamp_colour_channel(bits: u32) -> u32 {
    let limit = FpuF32(0x437f_0000);
    let zero = FpuF32::ZERO;
    let scaled = FpuF32(bits) * limit;
    if zero.le(scaled) {
        scaled.min(limit).to_i32() as u32
    } else {
        0
    }
}

/// `void DynamicEmitter_SpawnAt(Emitter* e, const Vec4* pos, const Vec4* vel,
/// const Vec4* colour, int flag, float dt)` (0x0037_17c0): optionally copy the colour into the
/// emitter's default colour, write the four clamped RGBA bytes into the current particle's colour
/// slot and spawn it.
pub fn dynamic_emitter_spawn_at(
    c: &mut Cpu,
    e_full: u64,
    pos_lane: u64,
    vel_lane: u64,
    colour_lane: u64,
    flag_lane: u64,
    dt: FpuF32,
) -> R<()> {
    let e = e_full as u32;
    // The colour (the argument's, which becomes the default, or the default itself) and the
    // ring head.
    let (colour, cursor) = if colour_lane == 0 {
        read_dyn_emitter(c, e, |d| {
            (d.curr_colour.map(f32::to_bits), d.sub_emitter_id as u32)
        })
    } else {
        let q = peek_quad(c, colour_lane as u32);
        with_dyn_emitter(c, e, |d| {
            d.curr_colour = bits_quad(q);
            (d.curr_colour.map(f32::to_bits), d.sub_emitter_id as u32)
        })
    };
    let colours = read_colour_emitter(c, e, |k| k.colours);
    let slot = cursor.wrapping_shl(2).wrapping_add(colours);

    // Alpha, red, green, blue -> slot bytes 3, 0, 1, 2.
    if slot & 3 == 0 {
        let [r, g, b, a] = [0, 1, 2, 3].map(|ch| clamp_colour_channel(colour[ch]) & 0xff);
        write_colour(c, colours, cursor, r | g << 8 | b << 16 | a << 24);
    } else {
        for (byte, channel) in [(3, 3), (0, 0), (1, 1), (2, 2)] {
            let v = clamp_colour_channel(colour[channel]);
            c.sb(slot.wrapping_add(byte), v as u64);
        }
    }
    c.f[12] = dt.0;
    call_full(
        c,
        DYNAMIC_EMITTER_SPAWN,
        [e_full, pos_lane, vel_lane, flag_lane, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- RailTube_dtor (0x372660). -----------------------------------------------------------------

/// `void RailTube_dtor(RailTube* self, int flags)` (0x0037_2660): install the class and base
/// vtables, free the `+8` buffer when non-null and delete `self` when `flags & 1`.
pub fn rail_tube_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this, RAIL_TUBE_VTABLE as u64);
    let buffer = c.lw(this.wrapping_add(RAIL_TUBE_BUFFER)) as u32;
    if buffer != 0 {
        call_full(c, EA_MEM_FREE, [sx(buffer), 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(this, RAIL_TUBE_BASE_VTABLE as u64);
    if (flags_full & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- PathArrow_ctor (0x372aa0). ----------------------------------------------------------------

/// `void* PathArrow_ctor(PathArrow* self)` (0x0037_2aa0): install the arrow vtable and, once,
/// initialise the eight-entry global arrow table.
pub fn path_arrow_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    c.sw(this_full as u32, PATH_ARROW_VTABLE as u64);
    if c.lw(gp_addr(c, PATH_ARROW_READY_GP)) != 0 {
        return this_full;
    }
    let field_a = c.lw(gp_addr(c, PATH_ARROW_FIELD_GP[3]));
    let field_r = c.lw(gp_addr(c, PATH_ARROW_FIELD_GP[0]));
    let field_g = c.lw(gp_addr(c, PATH_ARROW_FIELD_GP[1]));
    let field_b = c.lw(gp_addr(c, PATH_ARROW_FIELD_GP[2]));
    let mut ptr = PATH_ARROW_TABLE;
    let end = PATH_ARROW_END;
    c.sw(ptr.wrapping_add(0x1c), field_a);
    loop {
        c.sw(ptr.wrapping_add(0x10), field_r);
        c.sw(ptr.wrapping_add(0x14), field_g);
        c.sw(ptr.wrapping_add(0x18), field_b);
        c.sw(ptr.wrapping_add(0x8), PATH_ARROW_HALFWORD_ONE as u64);
        c.sw(ptr.wrapping_add(0xc), 0);
        c.sw(ptr, 0);
        c.sw(ptr.wrapping_add(0x4), 0);
        ptr = ptr.wrapping_add(PATH_ARROW_STRIDE);
        let more = (sx(ptr) as i64) < (sx(end) as i64);
        if !more {
            c.sw(gp_addr(c, PATH_ARROW_READY_GP), 1);
            break;
        }
        c.sw(ptr.wrapping_add(0x1c), field_a);
        if event_due(c) {
            deliver_event_here(c, 0x0037_2ae0);
        }
    }
    this_full
}

// --- BezierPatchCache_ctor (0x372b30). --------------------------------------------------------

/// `BezierPatchCache* BezierPatchCache_ctor(BezierPatchCache* self)` (0x0037_2b30): clear the
/// three-word list at `+0xc` and return `self`.
pub fn bezier_patch_cache_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(0xc), 0);
    c.sw(this.wrapping_add(0x10), 0);
    c.sw(this.wrapping_add(0x14), 0);
    this_full
}

// --- BezierPatchCache_MarkUsed (0x374a88). ----------------------------------------------------

/// `void BezierPatchCache_MarkUsed(Cache* self, int count, Item* items, int idx, int bit)`
/// (0x0037_4a88): set `bit` and the two low bits in the `+4` word of each item's block in
/// `self->lists[idx]`, skipping items whose short index at `+0xc` is negative.
pub fn bezier_patch_cache_mark_used(
    c: &mut Cpu,
    this: u32,
    count_full: u64,
    items: u32,
    idx: u32,
    bit: u32,
) {
    let mask = (1u32 << (bit & 31)) | BEZIER_MASK_LOW;
    if (count_full as i64) <= 0 {
        return;
    }
    let list_slot = this
        .wrapping_add(BEZIER_LISTS)
        .wrapping_add(idx.wrapping_shl(2));
    let mut count = count_full;
    let mut item = items;
    loop {
        let index = c.lh(item.wrapping_add(BEZIER_ITEM_INDEX)) as i16;
        if index >= 0 {
            let offset = (index as u32).wrapping_mul(BEZIER_BLOCK_STRIDE);
            let list = c.lw(list_slot) as u32;
            let block = list.wrapping_add(offset);
            let old = c.lw(block.wrapping_add(BEZIER_BLOCK_FLAGS)) as u32;
            c.sw(block.wrapping_add(BEZIER_BLOCK_FLAGS), (old | mask) as u64);
        }
        count = sx((count as u32).wrapping_sub(1));
        let more = count != 0;
        item = item.wrapping_add(BEZIER_ITEM_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0037_4aa8);
        }
    }
}

// --- BezierManBase_ctor (0x374c90). -----------------------------------------------------------

/// `BezierManBase* BezierManBase_ctor(BezierManBase* self)` (0x0037_4c90): install the vtable at
/// `+4`, publish `self` in the global slot and return `self`.
pub fn bezier_man_base_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(BEZIER_MAN_VTABLE_SLOT),
        BEZIER_MAN_VTABLE as u64,
    );
    c.sw(gp_addr(c, BEZIER_MAN_GLOBAL_GP), this_full as u32 as u64);
    this_full
}

// --- BezierManBase_dtor (0x374ca8). -----------------------------------------------------------

/// `void BezierManBase_dtor(BezierManBase* self, int flags)` (0x0037_4ca8): install the vtable,
/// clear the global singleton and delete `self` when `flags & 1`.
pub fn bezier_man_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(BEZIER_MAN_VTABLE_SLOT),
        BEZIER_MAN_VTABLE as u64,
    );
    let masked = flags_full & 1;
    c.sw(gp_addr(c, BEZIER_MAN_GLOBAL_GP), 0);
    if masked != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, masked, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- BoaderShadow_SetParams (0x374ce0). -------------------------------------------------------

/// `void BoaderShadow_SetParams(s, a, b, c, d, e, f)` (0x0037_4ce0): store the six words at
/// `+0x190` (last argument) and `+0x17c..+0x18c`.
pub fn boader_shadow_set_params(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    a4: u32,
    a5: u32,
    a6: u32,
) {
    c.sw(this.wrapping_add(SHADOW_PARAM_D), a6 as u64);
    c.sw(this.wrapping_add(SHADOW_PARAMS[0]), a1 as u64);
    c.sw(this.wrapping_add(SHADOW_PARAMS[1]), a2 as u64);
    c.sw(this.wrapping_add(SHADOW_PARAMS[2]), a3 as u64);
    c.sw(this.wrapping_add(SHADOW_PARAMS[3]), a4 as u64);
    c.sw(this.wrapping_add(SHADOW_PARAMS[4]), a5 as u64);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_dynamic_emitter_load(c: &mut Cpu) {
    adapt(c, e_dynamic_emitter_load)
}

fn e_dynamic_emitter_load(c: &mut Cpu, a: &Args) -> Done {
    dynamic_emitter_load(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_dynamic_emitter_spawn(c: &mut Cpu) {
    adapt(c, e_dynamic_emitter_spawn)
}

fn e_dynamic_emitter_spawn(c: &mut Cpu, a: &Args) -> Done {
    dynamic_emitter_spawn(c, a.d(0), a.d(1), a.d(2), a.d(3), a.f(0))?;
    Ok(Out::VOID)
}

fn a_emitter_ctor(c: &mut Cpu) {
    adapt(c, e_emitter_ctor)
}

fn e_emitter_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(emitter_ctor(c, a.d(0))?))
}

fn a_memitter_dtor(c: &mut Cpu) {
    adapt(c, e_memitter_dtor)
}

fn e_memitter_dtor(c: &mut Cpu, a: &Args) -> Done {
    memitter_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_memitter_reset_particles(c: &mut Cpu) {
    adapt(c, e_memitter_reset_particles)
}

fn e_memitter_reset_particles(c: &mut Cpu, a: &Args) -> Done {
    memitter_reset_particles(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_m_emitter_render(c: &mut Cpu) {
    adapt(c, e_m_emitter_render)
}

fn e_m_emitter_render(c: &mut Cpu, a: &Args) -> Done {
    m_emitter_render(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_dynamic_emitter_spawn_at(c: &mut Cpu) {
    adapt(c, e_dynamic_emitter_spawn_at)
}

fn e_dynamic_emitter_spawn_at(c: &mut Cpu, a: &Args) -> Done {
    dynamic_emitter_spawn_at(c, a.d(0), a.d(1), a.d(2), a.d(3), a.d(4), a.f(0))?;
    Ok(Out::VOID)
}

fn a_rail_tube_dtor(c: &mut Cpu) {
    adapt(c, e_rail_tube_dtor)
}

fn e_rail_tube_dtor(c: &mut Cpu, a: &Args) -> Done {
    rail_tube_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_path_arrow_ctor(c: &mut Cpu) {
    adapt(c, e_path_arrow_ctor)
}

fn e_path_arrow_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_arrow_ctor(c, a.d(0))))
}

fn a_bezier_patch_cache_ctor(c: &mut Cpu) {
    adapt(c, e_bezier_patch_cache_ctor)
}

fn e_bezier_patch_cache_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bezier_patch_cache_ctor(c, a.d(0))))
}

fn a_bezier_patch_cache_mark_used(c: &mut Cpu) {
    adapt(c, e_bezier_patch_cache_mark_used)
}

fn e_bezier_patch_cache_mark_used(c: &mut Cpu, a: &Args) -> Done {
    bezier_patch_cache_mark_used(c, a.w(0), a.d(1), a.w(2), a.w(3), a.w(4));
    Ok(Out::VOID)
}

fn a_bezier_man_base_ctor(c: &mut Cpu) {
    adapt(c, e_bezier_man_base_ctor)
}

fn e_bezier_man_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bezier_man_base_ctor(c, a.d(0))))
}

fn a_bezier_man_base_dtor(c: &mut Cpu) {
    adapt(c, e_bezier_man_base_dtor)
}

fn e_bezier_man_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    bezier_man_base_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_boader_shadow_set_params(c: &mut Cpu) {
    adapt(c, e_boader_shadow_set_params)
}

fn e_boader_shadow_set_params(c: &mut Cpu, a: &Args) -> Done {
    boader_shadow_set_params(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// mEmitter_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_emitter_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003714b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_emitter_ctor)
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
        let r = emitter_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// mEmitter_ResetParticles called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memitter_reset_particles(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00371600;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_memitter_reset_particles)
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
        let r = memitter_reset_particles(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// mEmitter_Render called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_m_emitter_render(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00371688;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_m_emitter_render)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let r = m_emitter_render(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DynamicEmitter_Spawn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dynamic_emitter_spawn(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003710d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dynamic_emitter_spawn)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = dynamic_emitter_spawn(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DynamicEmitter_SpawnAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dynamic_emitter_spawn_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003717c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dynamic_emitter_spawn_at)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = dynamic_emitter_spawn_at(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_1318, a_dynamic_emitter_load, "DynamicEmitter_Load"),
    (0x0037_10d0, a_dynamic_emitter_spawn, "DynamicEmitter_Spawn"),
    (0x0037_14b8, a_emitter_ctor, "mEmitter_ctor"),
    (0x0037_14f8, a_memitter_dtor, "mEmitter_dtor"),
    (
        0x0037_1600,
        a_memitter_reset_particles,
        "mEmitter_ResetParticles",
    ),
    (0x0037_1688, a_m_emitter_render, "mEmitter_Render"),
    (
        0x0037_17c0,
        a_dynamic_emitter_spawn_at,
        "DynamicEmitter_SpawnAt",
    ),
    (0x0037_2660, a_rail_tube_dtor, "RailTube_dtor"),
    (0x0037_2aa0, a_path_arrow_ctor, "PathArrow_ctor"),
    (
        0x0037_2b30,
        a_bezier_patch_cache_ctor,
        "BezierPatchCache_ctor",
    ),
    (
        0x0037_4a88,
        a_bezier_patch_cache_mark_used,
        "BezierPatchCache_MarkUsed",
    ),
    (0x0037_4c90, a_bezier_man_base_ctor, "BezierManBase_ctor"),
    (0x0037_4ca8, a_bezier_man_base_dtor, "BezierManBase_dtor"),
    (
        0x0037_4ce0,
        a_boader_shadow_set_params,
        "BoaderShadow_SetParams",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ps2f::FpuF32;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::emitter_rings::{adopt_colour_ring, adopt_quad_ring};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle`).
    const GATE: u32 = DATA + 0x38a0;
    const MAGIC: u32 = 0x5e25_001b;

    /// This module's private fixture block: `DATA+0xd8_0000..DATA+0xdc_0000`.
    const F: u32 = DATA + 0xd8_0000;
    const RESULT: u32 = F;

    /// `sPtVec4c` particle position/velocity ring stride.
    const PARTICLE_STRIDE: u32 = 0x10;

    const RANDOM_ADDR: u32 = 0x0031_77f0;
    const SPAWN_ADDR: u32 = 0x0037_10d0;
    const EMITTER_CTOR_ADDR: u32 = 0x0037_0b60;
    const MEMITTER_FREE_ADDR: u32 = 0x0037_15b0;
    const EMITTER_DTOR_ADDR: u32 = 0x0037_0c08;
    const EMITTER_RESET_ADDR: u32 = 0x0037_0d60;
    const EA_MEM_FREE_ADDR: u32 = 0x0031_7e98;
    const OPERATOR_DELETE_ADDR: u32 = 0x0031_7e50;

    fn fbits(x: f32) -> u32 {
        x.to_bits()
    }

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        fbits(lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo))
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_random(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RANDOM_ADDR, ra);
    }

    fn fake_spawn(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPAWN_ADDR, ra);
    }

    fn fake_emitter_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMITTER_CTOR_ADDR, ra);
    }

    fn fake_memitter_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MEMITTER_FREE_ADDR, ra);
    }

    fn fake_emitter_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMITTER_DTOR_ADDR, ra);
    }

    fn fake_emitter_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMITTER_RESET_ADDR, ra);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEM_FREE_ADDR, ra);
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_DELETE_ADDR, ra);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_77f0, fake_random);
            hook(0x0037_10d0, fake_spawn);
            hook(0x0037_0b60, fake_emitter_ctor);
            hook(0x0037_15b0, fake_memitter_free);
            hook(0x0037_0c08, fake_emitter_dtor);
            hook(0x0037_0d60, fake_emitter_reset);
            hook(0x0031_7e98, fake_mem_free);
            hook(0x0031_7e50, fake_operator_delete);
        });
    }

    // --- DynamicEmitter_Spawn. ----------------------------------------------------------------
    // Branches: enabled zero (no-op) and non-zero; old slot alive/dead crossed with jitter-0 /
    // jitter-non-zero (live count -1, +1 or unchanged); null and non-null pos/vel (copy defaults);
    // cursor 0 wrapping to capacity-1 and cursor 1..3; jitter random age; time keep and reset;
    // RANDOM called and not called.

    #[test]
    fn dynamic_emitter_spawn_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_dynamic_emitter_spawn(c);
        }
        fakes::boundary(new_entry, 128, &|c, seed| {
            c.pc = 0x0037_10d0;
            let mut r = prepare(c, seed, 0x3710_d0);
            let e = F + 0x1000;
            let pos_arg = F + 0x100;
            let vel_arg = F + 0x110;
            c.bus.write32(GATE, MAGIC);
            c.bus
                .write32(e + EMITTER_ENABLED, if seed % 8 == 0 { 0 } else { 1 });
            c.bus.write32(e + EMITTER_CAPACITY, 4);
            let cursor = if seed % 16 == 1 { 0 } else { r.next_u32() % 4 };
            c.bus.write32(e + EMITTER_CURSOR, cursor);
            c.bus.write32(e + EMITTER_POSITIONS, F + 0x2000);
            c.bus.write32(e + EMITTER_VELOCITIES, F + 0x3000);
            c.bus.write32(e + EMITTER_COLOURS, F + 0x4000);
            let period = match (seed / 16) % 4 {
                0 => 0u32,
                1 => 1u32,
                2 => 4u32,
                _ => 0xffff_ffffu32,
            };
            c.bus.write32(e + EMITTER_PERIOD, period);
            c.bus.write32(e + EMITTER_TIME, uf(&mut r, 0.0, 4.0));
            c.bus.write32(e + EMITTER_RATE, uf(&mut r, 0.0, 2.0));
            c.bus.write32(e + EMITTER_LIVE, r.next_u32() % 8);
            fill(c, &mut r, e + EMITTER_DEFAULT_POS, 8);
            fill(c, &mut r, F + 0x2000, 0x40 / 4);
            fill(c, &mut r, F + 0x3000, 0x40 / 4);
            for k in 0..4u32 {
                c.bus.write32(
                    F + 0x3000 + PARTICLE_STRIDE * k + 0xc,
                    if (seed / 2 + k) % 2 == 0 {
                        fbits(1.0)
                    } else {
                        fbits(-1.0)
                    },
                );
            }
            fill(c, &mut r, pos_arg, 4);
            fill(c, &mut r, vel_arg, 4);
            let pos_lane = match seed % 3 {
                0 => 0u64,
                1 => pos_arg as u64,
                _ => (0x1234_5678u64 << 32) | pos_arg as u64,
            };
            let vel_lane = match seed % 5 {
                0 => 0u64,
                1 => vel_arg as u64,
                _ => (0xdead_beefu64 << 32) | vel_arg as u64,
            };
            let jitter_lane = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xdead_beefu64 << 32) | 1,
                _ => (0x1234_5678u64 << 32) | 0x9abc_def0,
            };
            let e_full = match seed % 7 {
                0 => (0x00ab_cdefu64 << 32) | e as u64,
                _ => sx(e),
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = pos_lane;
            c.g[A2][0] = vel_lane;
            c.g[A3][0] = jitter_lane;
            c.f[12] = uf(&mut r, 0.0, 3.0);
            c.bus.write64(RESULT, 0);
            // Half the seeds: the rings are typed (adopted after every raw write).
            if seed % 2 == 1 {
                for ring in [F + 0x2000, F + 0x3000] {
                    c.note_block(ring, 0x40);
                    adopt_quad_ring(c, ring);
                }
            }
        });
    }

    // --- mEmitter_ctor. -----------------------------------------------------------------------
    // Branches: single path; returns the whole 64-bit self lane.

    #[test]
    fn emitter_ctor_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_emitter_ctor(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(new_entry, 32, &|c, seed| {
            c.pc = 0x0037_14b8;
            let mut r = prepare(c, seed, 0x3714_b8);
            let e = F + 0x1000;
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, e, 0x220 / 4);
            let e_full = match seed % 3 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- mEmitter_dtor. -----------------------------------------------------------------------
    // Branches: flag lanes with low word 0/1 and non-zero upper halves; both cleanup calls.

    #[test]
    fn memitter_dtor_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_memitter_dtor(c);
        }
        fakes::boundary(new_entry, 32, &|c, seed| {
            c.pc = 0x0037_14f8;
            let mut r = prepare(c, seed, 0x3714_f8);
            let e = F + 0x1000;
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, e, 0x220 / 4);
            let e_full = match seed % 3 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xdead_beefu64 << 32) | 0xffff_fffe,
                _ => ((r.next_u32() as u64) << 32) | 1,
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = flags;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- mEmitter_ResetParticles. -------------------------------------------------------------
    // Branches: count 0, negative and 1..4; scratch-colour flag clear (clear bytes, set flag) and
    // set (copy existing bytes); unaligned colour slot writes.

    #[test]
    fn memitter_reset_particles_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_memitter_reset_particles(c);
        }
        fakes::boundary(new_entry, 64, &|c, seed| {
            c.pc = 0x0037_1600;
            let mut r = prepare(c, seed, 0x3716_00);
            let e = F + 0x1000;
            let colours = F + 0x2000;
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, e, 0x220 / 4);
            let count = match seed % 8 {
                0 => 0u32,
                1 => 0xffff_ffff,
                k => 1 + ((seed as u32 + k) % 4),
            };
            c.bus.write32(e + EMITTER_CAPACITY, count);
            c.bus.write32(e + EMITTER_COLOURS, colours);
            fill(c, &mut r, colours, 8);
            c.bus.write32(
                GAME_GP.wrapping_add(SCRATCH_COLOUR_GP),
                r.next_u32() | 0x0101_0101,
            );
            c.bus.write32(
                GAME_GP.wrapping_add(SCRATCH_COLOUR_READY_GP),
                if seed % 3 == 0 { 0 } else { 1 },
            );
            if seed % 2 == 1 {
                c.note_block(colours, 0x20);
                adopt_colour_ring(c, colours);
            }
            let e_full = match seed % 5 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- mEmitter_Render. ---------------------------------------------------------------------
    // Branches: visible flag zero; layered flag zero; negative texture id; valid texture with
    // aligned and unaligned render-state top, kinds 0..7, blend low/high bits, nonzero a0 upper
    // half, delta positive/negative, and the vtable slot-84 call.

    #[test]
    fn m_emitter_render_boundary() {
        fn new_entry(c: &mut Cpu) {
            a_m_emitter_render(c);
        }
        fakes::boundary(new_entry, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x3716_88);
            let ctx = F + 0x2000;
            let vt = F + 0x5000;
            let e = F + 0x9000;
            c.pc = 0x0037_1688;
            fill(c, &mut r, ctx, 0x800 / 4);
            fill(c, &mut r, vt, 0x2b0 / 4);
            fill(c, &mut r, F + 0x6f00, 0xc00 / 4);
            fill(c, &mut r, e, 0x220 / 4);
            // The read-only blend table the old body indexes by kind.
            for k in 0..8u32 {
                c.bus.write32(EMITTER_BLEND_TABLE + 4 * k, r.next_u32());
            }
            let cls = seed % 12;
            let base = 8 + (seed % 4);
            let frame_bits = match (seed / 4) % 5 {
                0 => fbits(0.0),
                1 => fbits(1.5),
                2 => fbits(-2.9),
                3 => fbits(0.9),
                _ => fbits(-0.9),
            };
            let index = base.wrapping_add(FpuF32(frame_bits).to_i32() as u32);
            let tex = if cls == 2 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32() & 0x7fff_ffff
            };
            c.bus.write32(
                ctx.wrapping_add(CTX_TEX_IDS)
                    .wrapping_add(index.wrapping_shl(2)),
                tex,
            );
            c.bus.write32(GAME_GP.wrapping_add(GFX_MAN_GP), ctx);
            c.bus.write32(ctx.wrapping_add(CTX_VTABLE), vt);
            let top = F + 0x7000 + (seed % 5);
            c.bus.write32(ctx.wrapping_add(CTX_TOP), top);
            let delta = (r.next_u32() % 0x40) as i16 - 0x20;
            c.bus.write16(vt.wrapping_add(DRAW_ME_SLOT), delta as u16);
            c.bus.write32(vt.wrapping_add(DRAW_ME_SLOT + 4), FAKE);
            c.bus
                .write32(e + EMITTER_ENABLED, if cls == 0 { 0 } else { 1 });
            c.bus
                .write32(e + EMITTER_LAYERED, if cls == 1 { 0 } else { 1 });
            c.bus.write32(e + EMITTER_BASE, base);
            c.bus.write32(e + EMITTER_KIND, r.next_u32() % 8);
            c.bus.write32(e + EMITTER_TIME, frame_bits);
            c.bus.write32(e + EMITTER_FLAGS_A, r.next_u32());
            c.bus.write32(e + EMITTER_FLAGS_B, r.next_u32());
            for k in 0..5u32 {
                c.bus
                    .write32(e + EMITTER_RENDER_STATE + 4 * k, r.next_u32());
            }
            let e_full = match seed % 3 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() as u64);
        });
    }

    // --- DynamicEmitter_SpawnAt. --------------------------------------------------------------
    // Branches: colour pointer null (default colour) and non-null (copy default, read from the
    // argument); each channel clamps negative to 0, mid to scaled, >255 to 255; the final spawn
    // call forwards all four argument lanes.

    #[test]
    fn dynamic_emitter_spawn_at_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_dynamic_emitter_spawn_at(c);
        }
        fakes::boundary(new_entry, 128, &|c, seed| {
            c.pc = 0x0037_17c0;
            let mut r = prepare(c, seed, 0x3717_c0);
            let e = F + 0x1000;
            let colours = F + 0x2000;
            let pos_arg = F + 0x300;
            let vel_arg = F + 0x400;
            let colour_arg = F + 0x200;
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, e, 0x220 / 4);
            fill(c, &mut r, colours, 0x20 / 4);
            let e_full = match seed % 7 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            c.bus.write32(e + EMITTER_CURSOR, r.next_u32() % 4);
            c.bus.write32(e + EMITTER_COLOURS, colours);
            if seed % 2 == 1 {
                c.note_block(colours, 0x20);
                adopt_colour_ring(c, colours);
            }
            let mode = (seed / 3) % 4;
            let comps: [(u32, u32, u32, u32); 4] = [
                (fbits(-1.0), fbits(-0.5), fbits(-100.0), fbits(-0.001)),
                (fbits(0.0), fbits(0.5), fbits(0.25), fbits(0.125)),
                (fbits(2.0), fbits(1000.0), fbits(1.0), fbits(1.5)),
                (fbits(-0.5), fbits(0.5), fbits(2.0), 0x0000_0001),
            ];
            let (rr, gg, bb, aa) = comps[mode as usize];
            for (k, v) in [rr, gg, bb, aa].into_iter().enumerate() {
                c.bus.write32(e + EMITTER_DEFAULT_COLOUR + 4 * k as u32, v);
            }
            for (k, v) in [rr, gg, bb, aa].into_iter().enumerate() {
                c.bus.write32(colour_arg + 4 * k as u32, v);
            }
            let colour_lane = match seed % 3 {
                0 => 0u64,
                1 => colour_arg as u64,
                _ => (0xdead_beefu64 << 32) | colour_arg as u64,
            };
            let pos_lane = match seed % 4 {
                0 => 0u64,
                1 => pos_arg as u64,
                _ => (0x1234_5678u64 << 32) | pos_arg as u64,
            };
            let vel_lane = match seed % 5 {
                0 => 0u64,
                1 => vel_arg as u64,
                _ => (0x00ff_00ffu64 << 32) | vel_arg as u64,
            };
            let flag_lane = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xfeed_faceu64 << 32) | 1,
                _ => (0xcafe_babeu64 << 32) | 0x7fff_ffff,
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = pos_lane;
            c.g[A2][0] = vel_lane;
            c.g[A3][0] = colour_lane;
            c.g[T0][0] = flag_lane;
            c.f[12] = uf(&mut r, 0.0, 3.0);
        });
    }

    // --- RailTube_dtor. ----------------------------------------------------------------------
    // Branches: buffer pointer zero/non-zero (free call); flags low bit clear/set (delete call);
    // non-zero upper flag and self halves.

    #[test]
    fn rail_tube_dtor_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_rail_tube_dtor(c);
        }
        fakes::boundary(new_entry, 64, &|c, seed| {
            c.pc = 0x0037_2660;
            let mut r = prepare(c, seed, 0x3726_60);
            let e = F + 0x1000;
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, e, 0x40 / 4);
            let buffer = match seed % 4 {
                0 => 0u32,
                1 => F + 0x2000,
                2 => 0xdead_0000,
                _ => r.next_u32() | 0x8000_0001,
            };
            c.bus.write32(e + RAIL_TUBE_BUFFER, buffer);
            let e_full = match seed % 5 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xdead_beefu64 << 32) | 0xffff_fffe,
                _ => ((r.next_u32() as u64) << 32) | 1,
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = flags;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- PathArrow_ctor. ---------------------------------------------------------------------
    // Branches: global ready flag non-zero (skip table init) and zero (initialise all eight
    // entries and set the flag); returns the whole 64-bit self lane.

    #[test]
    fn path_arrow_ctor_boundary() {
        fn new_entry(c: &mut Cpu) {
            a_path_arrow_ctor(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            new_entry,
            32,
            &|c, seed| {
                c.pc = 0x0037_2aa0;
                let mut r = prepare(c, seed, 0x372a_a0);
                let e = F + 0x1000;
                fill(c, &mut r, e, 0x20 / 4);
                for (i, off) in PATH_ARROW_FIELD_GP.into_iter().enumerate() {
                    c.bus.write32(
                        GAME_GP.wrapping_add(off),
                        0x0011_0000 + i as u32 + (r.next_u32() & 0xff),
                    );
                }
                c.bus.write32(
                    GAME_GP.wrapping_add(PATH_ARROW_READY_GP),
                    if seed % 4 == 0 { r.next_u32() | 1 } else { 0 },
                );
                let e_full = match seed % 3 {
                    0 => (0xabcd_0000u64 << 32) | e as u64,
                    _ => sx(e),
                };
                c.g[A0][0] = e_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_ctor. --------------------------------------------------------------
    // Branch: single path; whole 64-bit self returned.

    #[test]
    fn bezier_patch_cache_ctor_boundary() {
        fn new_entry(c: &mut Cpu) {
            a_bezier_patch_cache_ctor(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            new_entry,
            32,
            &|c, seed| {
                c.pc = 0x0037_2b30;
                let mut r = prepare(c, seed, 0x372b_30);
                let e = F + 0x1000;
                fill(c, &mut r, e, 0x40 / 4);
                let e_full = match seed % 3 {
                    0 => (0xabcd_0000u64 << 32) | e as u64,
                    _ => sx(e),
                };
                c.g[A0][0] = e_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_MarkUsed. ----------------------------------------------------------
    // Branches: count zero, negative low/upper lanes, positive 1..4; item short index negative
    // (skip) and non-negative (OR mask into block+4); bit low bits >= 32 wrap; list pointer
    // reloaded per item.

    #[test]
    fn bezier_patch_cache_mark_used_boundary() {
        fn new_entry(c: &mut Cpu) {
            a_bezier_patch_cache_mark_used(c);
        }
        fakes::boundary_mapped(
            new_entry,
            96,
            &|c, seed| {
                c.pc = 0x0037_4a88;
                let mut r = prepare(c, seed, 0x374a_88);
                let cache = F + 0x1000;
                let items = F + 0x2000;
                let lists = F + 0x3000;
                fill(c, &mut r, cache, 0x40 / 4);
                fill(c, &mut r, items, 0x80 / 4);
                fill(c, &mut r, lists, 0x60 / 4);
                let idx = r.next_u32() % 4;
                c.bus.write32(cache + BEZIER_LISTS + idx * 4, lists);
                let count: u64 = match seed % 8 {
                    0 => 0,
                    1 => sx(0xffff_ffff),
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 0xdead_beef_0000_0002,
                    _ => sx(1 + (seed % 4)),
                };
                for i in 0..4u32 {
                    let v: i16 = match (seed + i) % 4 {
                        0 => 0,
                        1 => -((r.next_u32() % 4) as i16) - 1,
                        2 => 3 + (r.next_u32() % 4) as i16,
                        _ => (r.next_u32() % 7) as i16,
                    };
                    c.bus.write16(items + i * 0x10 + 0xc, v as u16);
                }
                let bit = r.next_u32() | (((r.next_u32() & 0xffff) as u32) << 16);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | cache as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | items as u64;
                c.g[A3][0] = (r.next_u32() as u64) << 32 | idx as u64;
                c.g[T0][0] = (r.next_u32() as u64) << 32 | bit as u64;
                c.g[T1][0] = 0xc;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierManBase_ctor. -----------------------------------------------------------------
    // Branch: single path; whole 64-bit self returned.

    #[test]
    fn bezier_man_base_ctor_boundary() {
        fn new_entry(c: &mut Cpu) {
            a_bezier_man_base_ctor(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            new_entry,
            32,
            &|c, seed| {
                c.pc = 0x0037_4c90;
                let mut r = prepare(c, seed, 0x374c_90);
                let e = F + 0x1000;
                fill(c, &mut r, e, 0x20 / 4);
                c.bus.write32(0x004a_4248, r.next_u32());
                let e_full = match seed % 3 {
                    0 => (0xabcd_0000u64 << 32) | e as u64,
                    _ => sx(e),
                };
                c.g[A0][0] = e_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierManBase_dtor. -----------------------------------------------------------------
    // Branches: flags low bit clear (no delete) and set (operator delete with whole self and
    // masked flag lanes); non-zero upper flag bits.

    #[test]
    fn bezier_man_base_dtor_boundary() {
        install_fakes();
        fn new_entry(c: &mut Cpu) {
            a_bezier_man_base_dtor(c);
        }
        fakes::boundary(new_entry, 64, &|c, seed| {
            c.pc = 0x0037_4ca8;
            let mut r = prepare(c, seed, 0x374c_a8);
            let e = F + 0x1000;
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, e, 0x20 / 4);
            c.bus.write32(0x004a_4248, r.next_u32());
            let e_full = match seed % 5 {
                0 => (0xabcd_0000u64 << 32) | e as u64,
                _ => sx(e),
            };
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xdead_beefu64 << 32) | 0xffff_fffe,
                _ => ((r.next_u32() as u64) << 32) | 1,
            };
            c.g[A0][0] = e_full;
            c.g[A1][0] = flags;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- BoaderShadow_SetParams. -------------------------------------------------------------
    // Branch: single path; six low-word stores at +0x190 then +0x17c..+0x18c.

    #[test]
    fn boader_shadow_set_params_boundary() {
        fn new_entry(c: &mut Cpu) {
            a_boader_shadow_set_params(c);
        }
        fakes::boundary_mapped(
            new_entry,
            32,
            &|c, seed| {
                c.pc = 0x0037_4ce0;
                let mut r = prepare(c, seed, 0x374c_e0);
                let s = F + 0x1000;
                fill(c, &mut r, s, 0x1a0 / 4);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | s as u64;
                for reg in [A1, A2, A3, T0, T1, T2] {
                    c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DynamicEmitter_Load. -----------------------------------------------------------------
    // Straight line: the stream read virtual (gated fake of `ReplayStream_Read` fills the buffer
    // with hashed words) with deltas 0/+4/-4/0x7ffc/MIN/random; sign-extended and dirty upper
    // lanes of the data pointer reach the read call's `a3`.

    fn fake_stream_read(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let p = c.g[A1][0] as u32;
        let n = c.g[A2][0] as u32;
        let salt = c.bus.read32(F + 0x7f00) as u64;
        for k in 0..n / 4 {
            let v = fakes::mix(salt ^ (k as u64) << 32 ^ n as u64) as u32;
            c.bus.write32(p.wrapping_add(4 * k), v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn new_dynamic_emitter_load(c: &mut Cpu) {
        a_dynamic_emitter_load(c);
    }

    #[test]
    fn dynamic_emitter_load_boundary() {
        const DATA_OBJ: u32 = F + 0x7000;
        const VT: u32 = F + 0x7100;
        const EM: u32 = F + 0x7400;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0026_ea20, fake_stream_read);
        });
        fakes::boundary(new_dynamic_emitter_load, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_1318);
            c.pc = 0x0037_1318;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            fill(c, &mut r, EM, 0x200 / 4);
            fill(c, &mut r, DATA_OBJ, 0x10 / 4);
            fill(c, &mut r, VT, 0x20 / 4);
            let delta: i16 = match seed % 6 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus.write16(VT + 0x10, delta as u16);
            c.bus.write32(VT + 0x14, 0x0026_ea20);
            c.bus.write32(DATA_OBJ, VT);
            c.bus.write32(F + 0x7f00, r.next_u32());
            let hi = [0, 0xdead_beef_0000_0000, 0xffff_ffff_0000_0000, 0][(seed % 4) as usize];
            c.g[A0][0] = hi | EM as u64;
            c.g[A1][0] = hi | DATA_OBJ as u64;
        });
    }
}

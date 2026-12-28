//! Native versions of the dynamic spray and board spark renderers (`cDynamicSprayFX_Render`,
//! `cBoardSparkFX_Render`), callees of the third n8 dropped-argument audit. Their old bodies were
//! register-level (`visualfx/{boardwakefx,boardsparkfx}.rs`); the generated twins are the oracle
//! of the tests.
//!
//! The effect objects, the emitters and the graphics object with its render state stack stay in
//! guest RAM where register-level code still reads them, through named offsets. The spray part's
//! `_vb$6cRider` word goes through `vbase`; the spark part's draw states are read typed and
//! pushed by value (no window). Calls into code
//! that is still register-level (`mEmitter_Render`, the graphics object's methods) stay `gcall` /
//! `gvcall` by address; the `t0` / `t1` arguments of those calls are set where the old body set
//! them.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (a scratch frame
//! only where a callee reads a buffer, at the old body's offset) and the argument registers the
//! old bodies left stale.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::read_dyn_emitter;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_board_spark_fx, read_dynamic_spray_fx};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const GP_BASE: u32 = 0x004a_30f0;

/// `mEmitter_Render(emitter, 7)`.
const EMITTER_RENDER: u32 = 0x0037_1688;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The word at `gp + off`.
fn gp_rd(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

fn gp_wr(c: &mut Cpu, off: i32, v: u32) {
    wr32(c, GP_BASE.wrapping_add(off as u32), v);
}

/// Copy `N` bytes (the loads precede the stores, as with the old `ldl`/`ldr` pairs).
fn copy_bytes<const N: usize>(c: &mut Cpu, from: u32, to: u32) {
    let mut b = [0u8; N];
    for (i, v) in b.iter_mut().enumerate() {
        *v = c.bus.read8(from.wrapping_add(i as u32));
    }
    for (i, v) in b.iter().enumerate() {
        c.bus.write8(to.wrapping_add(i as u32), *v);
    }
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- Dynamic spray and board spark renderers. ----------------------------------------------------

/// The graphics object whose render state stack the effects push to (`gp - 0x854`) and the one
/// that draws the sprites (`gp + 0x2a90`); the object at `+0x10d8` answers the draw calls.
const GFX_STATE_OBJECT: i32 = -0x854;
const GFX_SPRITE_OBJECT: i32 = 0x2a90;
const GFX_SUB: u32 = 0x10d8;
const GFX_STACK_TOP: u32 = 0xe84;
const STATE_SIZE: u32 = 0x14;
/// Slot 78 draws a textured quad (`DrawSprite3D`), slot 82 an emitter's strip (`DrawEmitter`).
const GFX_DRAW_SPRITE: u32 = 78;
const GFX_DRAW_EMITTER: u32 = 82;

/// The wakes of the dynamic spray: ten `DynEmitter` elements of 0x210 bytes from `spray->emitters`.
/// Each one's `enabled` word (`+0x174`) and live particle count (`enabled_count`, `+0x1e0`) decide
/// whether it renders.
const WAKE_SIZE: u32 = 0x210;
const WAKE_COUNT: u32 = 10;

/// `void cDynamicSprayFX_Render(cDynamicSprayFX* this)` (0x2e24d0): when the configuration is
/// enabled, render (`mEmitter_Render(emitter, 7)`) each of the ten wakes that is enabled and has
/// live particles.
pub fn spray_render(c: &mut Cpu, this: u32) -> R<()> {
    // The part's `_vb$6cRider` word.
    let rider = vbase(c, this);
    if read_rider(c, rider, |r| r.is_on_screen) == 0 {
        return Ok(());
    }
    let emitters = read_dynamic_spray_fx(c, this, |s| s.emitters);
    for i in 0..WAKE_COUNT {
        let wake = emitters.wrapping_add(i * WAKE_SIZE);
        let (enabled, live) = read_dyn_emitter(c, wake, |e| (e.enabled, e.enabled_count));
        if enabled != 0 && live > 0 {
            gcall(c, EMITTER_RENDER, [wake, 7])?;
        }
    }
    Ok(())
}

const SPARK_QUADS: u32 = 0x30;
const SPARK_SIZES: u32 = 0x60;
/// The word after each draw state's four bit-group words (`+0x10`: the slot ids, not a field of
/// the typed `DrawState`, so a guest word).
const SPARK_TRAIL_STATE_TAIL: u32 = 0x7c + 0x10;
const SPARK_QUAD_STATE_TAIL: u32 = 0x90 + 0x10;
const SPARK_QUAD_COUNT: u32 = 3;

/// The one-time statics of the quad draw: the texture origin (`gp + 0x23e0`, flag `0x23e8`), the
/// tint (`gp + 0x23f0..0x23f8`, flag `0x23f8`) and the scale vector (`0x4d57a0`, flag `0x23fc`).
const UV_ORIGIN: i32 = 0x23e0;
const UV_READY: i32 = 0x23e8;
const TINT: i32 = 0x23f0;
const TINT_READY: i32 = 0x23f8;
const SCALE_READY: i32 = 0x23fc;
const SCALE: u32 = 0x004d_57a0;

/// Push a copy of the top render state, then the draw state (its four bit-group words and the
/// word after them) on top of it.
fn push_state(c: &mut Cpu, groups: [u32; 4], tail: u32) {
    let gfx = gp_rd(c, GFX_STATE_OBJECT);
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    copy_bytes::<0x14>(c, top, top.wrapping_add(STATE_SIZE));
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP)).wrapping_add(STATE_SIZE);
    wr32(c, gfx.wrapping_add(GFX_STACK_TOP), top);
    let words = [groups[0], groups[1], groups[2], groups[3], tail];
    for (i, w) in words.into_iter().enumerate() {
        for (j, b) in w.to_le_bytes().into_iter().enumerate() {
            c.bus.write8(top.wrapping_add((4 * i + j) as u32), b);
        }
    }
}

fn pop_state(c: &mut Cpu) {
    let gfx = gp_rd(c, GFX_STATE_OBJECT);
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    wr32(
        c,
        gfx.wrapping_add(GFX_STACK_TOP),
        top.wrapping_sub(STATE_SIZE),
    );
}

/// Set up the shared sprite statics the first time they are used.
fn init_sprite_statics(c: &mut Cpu) {
    let one = FpuF32::ONE.0;
    if gp_rd(c, UV_READY) == 0 {
        gp_wr(c, UV_ORIGIN, 0);
        gp_wr(c, UV_READY, 1);
        gp_wr(c, UV_ORIGIN + 4, 0);
    }
    if gp_rd(c, TINT_READY) == 0 {
        gp_wr(c, TINT_READY, 1);
        gp_wr(c, TINT + 4, one);
        gp_wr(c, TINT, one);
    }
    if gp_rd(c, SCALE_READY) == 0 {
        for lane in 0..4 {
            wr32(c, SCALE + 4 * lane, one);
        }
        gp_wr(c, SCALE_READY, 1);
    }
}

/// `void cBoardSparkFX_Render(cBoardSparkFX* this)` (0x2db478): step the spark emitter when it has
/// live particles; then (each in its own pushed render state) draw the trail strip (the
/// graphics object's slot 82 with `this + 0x28`) when `+0x70` is set and the three spark quads
/// (slot 78 of the sprite object, with the quad, a two-float size buffer, the texture origin, the
/// tint in `t0` and the scale vector in `t1`) when `+0x74` is set.
pub fn board_spark_render(c: &mut Cpu, this: u32) -> R<()> {
    let emitter = read_board_spark_fx(c, this, |s| s.emitter);
    if read_dyn_emitter(c, emitter, |e| e.enabled_count) > 0 {
        gcall(c, EMITTER_RENDER, [emitter, 7])?;
    }
    if read_board_spark_fx(c, this, |s| s.render_sparks) != 0 {
        let groups = read_board_spark_fx(c, this, |s| s.spark_draw_state.m_bit_groups);
        let tail = c.bus.read32(this.wrapping_add(SPARK_TRAIL_STATE_TAIL));
        push_state(c, groups, tail);
        let gfx = gp_rd(c, GFX_STATE_OBJECT);
        let strip = read_board_spark_fx(c, this, |s| s.spark_emitter);
        gvcall(c, gfx, GFX_SUB, GFX_DRAW_EMITTER, &[strip])?;
        pop_state(c);
    }
    if read_board_spark_fx(c, this, |s| s.render_spark_flash) != 0 {
        let groups = read_board_spark_fx(c, this, |s| s.spark_flash_draw_state.m_bit_groups);
        let tail = c.bus.read32(this.wrapping_add(SPARK_QUAD_STATE_TAIL));
        push_state(c, groups, tail);
        init_sprite_statics(c);
        framed(c, 0x80, |c, buf| {
            for i in 0..SPARK_QUAD_COUNT {
                let size = rd32(c, this.wrapping_add(SPARK_SIZES + 4 * i));
                wr32(c, buf, size);
                wr32(c, buf.wrapping_add(4), size);
                let quad = this.wrapping_add(SPARK_QUADS + 0x10 * i);
                let gfx = gp_rd(c, GFX_SPRITE_OBJECT);
                let origin = GP_BASE.wrapping_add(UV_ORIGIN as u32);
                let tint = GP_BASE.wrapping_add(TINT as u32);
                // `a1..a3` take the quad, the size buffer and the origin; `t0`/`t1` the tint and
                // the scale vector. The quads (`+0x30`) and sizes (`+0x60`) are not fields of the
                // partial `BoardSparkFx`: guest bytes, handed over as they are.
                gvcall(
                    c,
                    gfx,
                    GFX_SUB,
                    GFX_DRAW_SPRITE,
                    &[quad, buf, origin, tint, SCALE],
                )?;
            }
            Ok(())
        })?;
        pop_state(c);
    }
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spray_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spray_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_board_spark_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_spark_render(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_24d0, a_spray_render, "cDynamicSprayFX_Render"),
    (0x002d_b478, a_board_spark_render, "cBoardSparkFX_Render"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_game_base::race::rider_handler::BoardSparkFx;
    use ssx3_game_base::vbase::adopt_vbase;

    const SEEDS: u32 = 200;
    /// The gate word of the fake: it answers only while it holds the magic.
    const GATE: u32 = DATA + 0x6cc;
    const MAGIC: u32 = 0x4e38_4503;
    const STACK: u32 = crate::difftest::SP;

    /// The records of the sprite calls (the cursor, then `{t0, t1, size, size}` per call).
    const REC_N: u32 = DATA + 0x7_01f0;
    const REC: u32 = DATA + 0x7_0200;

    /// Fixture areas (all within `DATA + 0x7_0000..0x8_0000`).
    const OBJ: u32 = DATA + 0x7_1000;
    const GFX: u32 = DATA + 0x7_4000;
    const GFX2: u32 = DATA + 0x7_5200;
    const VT: u32 = DATA + 0x7_6400;
    const TOP: u32 = DATA + 0x7_6800;
    const CONFIG: u32 = DATA + 0x7_6a00;
    const WAKES: u32 = DATA + 0x7_8000;

    /// The fakes at the virtual slots: `FAKE + 0x10 * i`.
    const V_DRAW: u32 = 0;
    const V_SPRITE: u32 = 1;
    const V_COUNT: u32 = 2;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// A vtable slot at byte offset `off`: `{delta, fake index}`.
    fn vt_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, idx: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * idx);
    }

    fn delta(r: &mut Rng) -> i16 {
        (r.next_u32() % 8 * 4) as i16
    }

    /// The sprite call takes `t0`, `t1` and the two floats of its size buffer as well; they are
    /// kept in `REC` where the RAM comparison sees them. The calls through the slots answer
    /// their hashed `v0` (the same on both sides).
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (fakes::FAKE..fakes::FAKE + 0x10 * V_COUNT).contains(&t) {
            if (t - fakes::FAKE) / 0x10 == V_SPRITE {
                let n = c.bus.read32(REC_N);
                let at = REC + 0x10 * (n % 8);
                let buf = r[3] as u32;
                let (t0, t1) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
                let (s0, s1) = (c.bus.read32(buf), c.bus.read32(buf.wrapping_add(4)));
                for (i, v) in [t0, t1, s0, s1].into_iter().enumerate() {
                    c.bus.write32(at + 4 * i as u32, v);
                }
                c.bus.write32(REC_N, n + 1);
            }
            return Map::Keep;
        }
        fakes::kernel_map(c, r)
    }

    /// `mEmitter_Render`: the real body runs while the gate is off; with it on the call answers 0.
    fn fake_emitter_render(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emitter_render),
                ssx3_ee::s12::f_00371688__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fake into its override slot (once per process) and open the gate for this machine.
    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371688),
            fake_emitter_render,
            prev_cell(fake_emitter_render),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4503 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                fix(c, &mut r, seed);
            },
            vmap,
            &[],
        );
    }

    /// Finite float values (the PS2 float has no NaN or infinity); the last ones are large
    /// enough to saturate sums.
    const POOL: [f32; 12] = [
        0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 100.0, 1500.0, 1e-3, 3.0, 3.0e38, -3.0e38,
    ];

    /// Disabled and enabled configuration; ten wakes whose emitter word is zero, one or random
    /// and whose live count is negative, zero, one or larger; the wake table pointer is re-read;
    /// half the seeds with a typed `_vb$6cRider` word.
    #[test]
    fn spray_render_boundary() {
        run(
            ssx3_ee::s09::f_002e24d0__generated,
            a_spray_render,
            0x002e_24d0,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, CONFIG, 0x400);
                put32(c, OBJ, CONFIG);
                put32(c, OBJ + 0x28, WAKES);
                let typed = (seed / 2) % 2 == 1;
                let enabled = if seed % 4 == 0 { 0 } else { r.next_u32() | 1 };
                put32(c, CONFIG + 0xb18, enabled);
                for i in 0..10 {
                    let wake = WAKES + 0x210 * i;
                    fill(c, r, wake, 0x80);
                    let emitter = pick(r, &[0, 1, 0x1234, 0xffff_ffff]);
                    put32(c, wake + 0x174, emitter);
                    let live = pick(r, &[0xffff_fffd, 0, 1, 7, 0x8000_0000]);
                    put32(c, wake + 0x1e0, live);
                }
                args(c, &[OBJ]);
                // Half the seeds: the part's `_vb$6cRider` word is a live typed word (after every
                // raw write).
                if typed {
                    adopt_vbase(c, OBJ);
                }
            },
        );
    }

    /// The emitter step (live count at or below zero, positive), the trail (`+0x70`) and the
    /// quads (`+0x74`) each off and on, the sprite statics unset, set or half set, the state
    /// object and the sprite object the same or not; the pushed states, the sprite calls' `t0`,
    /// `t1` and size buffers and the statics are compared as RAM, the calls' arguments as calls;
    /// a typed spark part on half the seeds.
    #[test]
    fn board_spark_render_boundary() {
        run(
            ssx3_ee::s09::f_002db478__generated,
            a_board_spark_render,
            0x002d_b478,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40);
                put32(c, OBJ + 0x20, WAKES);
                let live = [0xffff_fffe, 0, 1, 5][seed as usize % 4];
                put32(c, WAKES + 0x1e0, live);
                let trail = (seed / 4) % 2;
                let quads = (seed / 8) % 2;
                put32(c, OBJ + 0x70, if trail == 0 { 0 } else { r.next_u32() | 1 });
                put32(c, OBJ + 0x74, if quads == 0 { 0 } else { r.next_u32() | 1 });
                for i in 0..3 {
                    let size = pickf(r, &POOL);
                    put32(c, OBJ + 0x60 + 4 * i, size);
                }
                let gfx2 = if seed % 3 == 0 { GFX } else { GFX2 };
                for g in [GFX, GFX2] {
                    fill(c, r, g, 0x440);
                    put32(c, g + 0x10d8, VT);
                    put32(c, g + 0xe84, TOP);
                }
                put32(c, GAME_GP.wrapping_sub(0x854), GFX);
                put32(c, GAME_GP + 0x2a90, gfx2);
                let d = delta(r);
                vt_slot(c, VT, 0x290, d, V_DRAW);
                let d = delta(r);
                vt_slot(c, VT, 0x270, d, V_SPRITE);
                fill(c, r, TOP, 0x20);
                for off in [0x23e0u32, 0x23e4, 0x23f0, 0x23f4] {
                    let v = pickf(r, &POOL);
                    put32(c, GAME_GP + off, v);
                }
                for off in [0x23e8u32, 0x23f8, 0x23fc] {
                    let flag = pick(r, &[0, 1, 7]);
                    put32(c, GAME_GP + off, flag);
                }
                for i in 0..4 {
                    let v = pickf(r, &POOL);
                    put32(c, 0x004d_57a0 + 4 * i, v);
                }
                args(c, &[OBJ]);
                // Odd sixteens of the seeds: the spark part is a live typed object (after every
                // raw write); its draw states are read typed.
                if (seed / 16) % 2 == 1 {
                    c.object::<BoardSparkFx>(OBJ);
                }
            },
        );
    }
}

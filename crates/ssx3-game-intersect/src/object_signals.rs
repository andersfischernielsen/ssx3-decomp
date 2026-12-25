//! `object_signals`: native signal methods of the object modifiers
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-signals`): the spline
//! modifier's, the texture flipper's and the UV scroller's `signal(this, id; f12 = value)` and
//! the three default methods that do nothing.
//!
//! They are the callbacks `ModifierBlock_HandleEvent` (`object_events`) reaches through the root
//! transform's v-table (slot +0x28), the physics modifier's (+0x18), each effect's (+0x38) and
//! the direct UV and texture-flip calls. Every one takes `(this, id; f12)` only: the register
//! level bodies read no other argument register (`a2`, `a3`, `t0`..`t3`, `f14`, `f15`), and
//! the typed caller passes zeros there.
//!
//! The UV scroller is a typed object ([`UvScrollModifier`]); the other two keep their guest layout,
//! through the named offsets below. Nothing of the old frames, saved registers, cycle charges or
//! the FCC latch is kept: the bodies are typed functions over the guest words, and a callee that
//! unwinds ends them.
//!
//! | what | address | does |
//! |---|---|---|
//! | spline modifier signal | 0x359eb8 | 400 sets the speed (`SplineModifier_SetSpeed`) and starts, 401 starts, 402 reverses and starts |
//! | texture flipper signal | 0x35f598 | 300 sets the speed, 301 picks a texture (`TexFlipModifier_SetFrame`), 302 steps to the next one |
//! | UV scroller signal | 0x35fb30 | 200..205 store a range-checked value in one of the six scroll words |
//! | transform, physics and effect defaults | 0x360b48, 0x360c60, 0x360d10 | `jr ra` |
//!
//! The ids are compared as whole 64-bit registers (`id == 400` is false for `0x1_0000_0190`);
//! only the UV scroller first picks the group of the id by its low word (`id - 200 < 2`, as an
//! unsigned word) and then the word by the whole register.
//!
//! What the two callees read (their generated bodies, the dossiers):
//!
//! | callee | reads | writes |
//! |---|---|---|
//! | `SplineModifier_SetSpeed`, 0x359688 | `a0` (low word), `f12`, the `.sdata` scale at `gp - 0x2a60` | `this + 0x48` = `f12 * scale` (it clobbers `f0` and `f12`, which no caller reads afterwards) |
//! | `TexFlipModifier_SetFrame`, 0x35f378 | `a0` (low word), `a1` (whole: a signed compare with the count) | `this + 0x14`, then `TexFlipModifier_ApplyFrame` (0x35f3a8: reads `a0` only) |
//!
//! The texture flipper's speed (id 300) is stored per tick: the script value is per 60 Hz frame,
//! so at another game rate it is scaled by `60 / rate` (what the register-level port in
//! `railmodifier.rs` does; at 60 the value is stored as it is).

use crate::abi::{arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::uv_scroll::UvScrollModifier;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `SplineModifier_SetSpeed(this; f12 = speed)` and `TexFlipModifier_SetFrame(this, index)`.
const SPLINE_SET_SPEED: u32 = 0x0035_9688;
const TEX_FLIP_SET_FRAME: u32 = 0x0035_f378;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The spline modifier's velocity, its `Complete` flag and its `Start` flag (words).
const SPLINE_VELOCITY: u32 = 0x48;
const SPLINE_COMPLETE: u32 = 0x50;
const SPLINE_START: u32 = 0x54;
/// The spline modifier's signals.
const SPLINE_SIGNAL_SET_SPEED: u64 = 400;
const SPLINE_SIGNAL_START: u64 = 401;
const SPLINE_SIGNAL_REVERSE: u64 = 402;

/// The texture flipper's speed (a float), current texture index and number of flip materials
/// (words), and its signals.
const TEX_SPEED: u32 = 0x8;
const TEX_INDEX: u32 = 0x14;
const TEX_COUNT: u32 = 0x20;
const TEX_SIGNAL_SPEED: u64 = 300;
const TEX_SIGNAL_SET_TEXTURE: u64 = 301;
const TEX_SIGNAL_NEXT_TEXTURE: u64 = 302;
/// The textures `SetTexture` can pick are the indices `0..TEX_PICK_LIMIT`.
const TEX_PICK_LIMIT: FpuF32 = FpuF32(0x4110_0000);

/// The word of the UV scroller a signal stores into.
type UvWord = fn(&mut UvScrollModifier) -> &mut FpuF32;

/// One group of the UV scroller's signals: the first id of the pair (the group is picked by
/// the id's low word), the range the value must lie in (both ends included), and the word the
/// whole id picks: `at_pivot` when it equals `pivot`, `elsewhere` otherwise.
struct UvGroup {
    first: u32,
    min: FpuF32,
    max: FpuF32,
    pivot: u64,
    at_pivot: UvWord,
    elsewhere: UvWord,
}

/// The groups: the scroll offsets (201 stores the U word, 200 the V word), the on and off times
/// (202 stores `TimeOn`, 203 `TimeOff`) and the texture offset (204 stores U, 205 V).
const UV_GROUPS: [UvGroup; 3] = [
    UvGroup {
        first: 200,
        min: FpuF32(0xbf80_0000),
        max: FpuF32(0x3f80_0000),
        pivot: 201,
        at_pivot: |m| &mut m.scroll_u,
        elsewhere: |m| &mut m.scroll_v,
    },
    UvGroup {
        first: 202,
        min: FpuF32(0),
        max: FpuF32(0x4270_0000),
        pivot: 202,
        at_pivot: |m| &mut m.time_on,
        elsewhere: |m| &mut m.time_off,
    },
    UvGroup {
        first: 204,
        min: FpuF32(0xc080_0000),
        max: FpuF32(0x4080_0000),
        pivot: 204,
        at_pivot: |m| &mut m.u,
        elsewhere: |m| &mut m.v,
    },
];

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A float word (`lwc1`) and its store (`swc1`).
fn rd_float(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn wr_float(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<()> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

// --- The signals. ------------------------------------------------------------------------------

/// The spline modifier is told to run: `Complete` clear, `Start` set.
fn spline_start(c: &mut Cpu, this: u32) {
    wr32(c, at(this, SPLINE_COMPLETE), 0);
    wr32(c, at(this, SPLINE_START), 1);
}

/// `SplineModifier_v05(this, id; f12 = value)`, the spline modifier's `signal`: 400 sets the
/// speed (`SplineModifier_SetSpeed` with `this` whole and `f12 = value`) and then starts the
/// modifier, 401 starts it, 402 negates the velocity (a sign flip of the word) and starts it;
/// another id (whole 64-bit) does nothing. A `SetSpeed` that unwinds ends the signal before the
/// start.
pub fn spline_modifier_signal(c: &mut Cpu, this: u64, id: u64, value: FpuF32) -> R<()> {
    let this32 = this as u32;
    match id {
        SPLINE_SIGNAL_SET_SPEED => {
            c.f[12] = value.0;
            call64(c, SPLINE_SET_SPEED, [this, 0, 0, 0])?;
            spline_start(c, this32);
        }
        SPLINE_SIGNAL_START => spline_start(c, this32),
        SPLINE_SIGNAL_REVERSE => {
            let velocity = rd_float(c, at(this32, SPLINE_VELOCITY));
            spline_start(c, this32);
            wr_float(c, at(this32, SPLINE_VELOCITY), -velocity);
        }
        _ => {}
    }
    Ok(())
}

/// `TexFlipModifier_SetFrame(this, index)`; the index is passed sign-extended, as the register
/// level body left it.
fn tex_flip_set_frame(c: &mut Cpu, this: u64, value: FpuF32, index: i32) -> R<()> {
    c.f[12] = value.0;
    call64(c, TEX_FLIP_SET_FRAME, [this, sx(index as u32), 0, 0])
}

/// `TexFlipModifier_HandleEvent(this, id; f12 = value)`, the texture flipper's `signal`:
/// 300 stores the speed (the per-60-Hz-frame value scaled to the game rate), 301 with
/// `0 <= value < 9` picks the texture index `ceil(value)` (stored first, then handed to
/// `SetFrame`), 302 steps the index by one (back to 1 when it would reach the count) and hands
/// it to `SetFrame`; another id (whole 64-bit) or a value out of range does nothing.
pub fn tex_flip_modifier_signal(c: &mut Cpu, this: u64, id: u64, value: FpuF32) -> R<()> {
    let this32 = this as u32;
    match id {
        TEX_SIGNAL_SPEED => {
            let hz = tick::rate(c);
            let speed = if hz != 60 {
                value * FpuF32::from_f32(60.0 / hz as f32)
            } else {
                value
            };
            wr_float(c, at(this32, TEX_SPEED), speed);
        }
        TEX_SIGNAL_SET_TEXTURE => {
            if FpuF32::ZERO.le(value) && value.lt(TEX_PICK_LIMIT) {
                let mut whole = FpuF32::from_i32(value.to_i32());
                if whole.lt(value) {
                    whole = whole + FpuF32::ONE;
                }
                let index = whole.to_i32();
                wr32(c, at(this32, TEX_INDEX), index as u32);
                tex_flip_set_frame(c, this, value, index)?;
            }
        }
        TEX_SIGNAL_NEXT_TEXTURE => {
            let current = rd32(c, at(this32, TEX_INDEX)) as i32;
            let count = rd32(c, at(this32, TEX_COUNT)) as i32;
            let mut next = current.wrapping_add(1);
            if next >= count {
                next = 1;
            }
            wr32(c, at(this32, TEX_INDEX), next as u32);
            tex_flip_set_frame(c, this, value, next)?;
        }
        _ => {}
    }
    Ok(())
}

/// `UVScrollModifier_SetParam(this, id; f12 = value)`, the UV scroller's `signal`: the ids
/// 200..205 (the group is picked by the id's low word) store `value` in one of the six scroll
/// words (the word is picked by the whole id, see `UvGroup`: a wide id whose low word picks the
/// group takes the `elsewhere` word) when it lies in the group's range; any other id, or a value
/// outside the range, does nothing.
pub fn uv_scroll_modifier_set_param(c: &mut Cpu, this: u32, id: u64, value: FpuF32) {
    let low = id as u32;
    for g in &UV_GROUPS {
        if low.wrapping_sub(g.first) < 2 {
            if g.min.le(value) && value.le(g.max) {
                let word = if id == g.pivot {
                    g.at_pivot
                } else {
                    g.elsewhere
                };
                *word(c.object(this)) = value;
            }
            return;
        }
    }
}

/// `TransformModifier_HandleEvent`, `BoostModifier_BaseHandleEvent` and
/// `ParticleModifier_BaseHandleEvent` (0x360b48, 0x360c60, 0x360d10): the defaults of the
/// modifiers that take no signal, which do nothing (`jr ra`).
pub fn default_signal() {}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spline_signal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_signal(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_tex_flip_signal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_signal(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_uv_scroll_set_param(c: &mut Cpu) {
    uv_scroll_modifier_set_param(c, arg64(c, 0) as u32, arg64(c, 1), farg(c, 0));
    ret(c);
}

fn a_default_signal(c: &mut Cpu) {
    default_signal();
    ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_9eb8, a_spline_signal, "SplineModifier_v05"),
    (
        0x0035_f598,
        a_tex_flip_signal,
        "TexFlipModifier_HandleEvent",
    ),
    (
        0x0035_fb30,
        a_uv_scroll_set_param,
        "UVScrollModifier_SetParam",
    ),
    (
        0x0036_0b48,
        a_default_signal,
        "TransformModifier_HandleEvent",
    ),
    (
        0x0036_0c60,
        a_default_signal,
        "BoostModifier_BaseHandleEvent",
    ),
    (
        0x0036_0d10,
        a_default_signal,
        "ParticleModifier_BaseHandleEvent",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};

    const SEEDS: u32 = 700;
    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x82f0;
    const MAGIC: u32 = 0x5e0a_002f;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the word the
    // wrappers store the outcome in, and the journal: one 0x40-byte slot per fake call (a tag,
    // the whole registers the callee reads from +0x08, the float registers from +0x30).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;

    // The fixtures (all 16-aligned): the three modifiers, and what the real `SetFrame` and
    // `ApplyFrame` read: the instance (its v-table-like word at +0x94 is the material table),
    // the table, two material records and the frame lists they point to.
    const SPLINE: u32 = DATA + 0x11000;
    const TEX: u32 = DATA + 0x11200;
    const UV: u32 = DATA + 0x11400;
    const INSTANCE: u32 = DATA + 0x11600;
    const TABLE: u32 = DATA + 0x11700;
    const MATERIALS: [u32; 2] = [DATA + 0x11800, DATA + 0x11900];
    const FRAMES: [u32; 2] = [DATA + 0x12000, DATA + 0x12400];

    // `TexFlipModifier_ApplyFrame`'s words.
    const TEX_INSTANCE: u32 = 0x18;
    const TEX_MATERIALS: u32 = 0x1c;
    const INSTANCE_TABLE: u32 = 0x94;
    const MATERIAL_FRAMES: u32 = 0x10;

    // The ids of each method: the ones it compares with, their neighbours, zero, and wide ones
    // (the upper half set with the low word matching, the low word zero, all ones).
    const SPLINE_IDS: [u64; 16] = [
        400,
        401,
        402,
        399,
        403,
        0,
        !0,
        0x1_0000_0190,
        0x1_0000_0191,
        0x1_0000_0192,
        0xffff_ffff_0000_0190,
        0xffff_ffff_8000_0191,
        0x8000_0190,
        0x190_0000_0000,
        0x192_0000_0192,
        0x191_0000_0000,
    ];
    const TEX_IDS: [u64; 16] = [
        300,
        301,
        302,
        299,
        303,
        0,
        !0,
        0x1_0000_012c,
        0x1_0000_012d,
        0x1_0000_012e,
        0xffff_ffff_0000_012d,
        0xffff_ffff_8000_012e,
        0x8000_012c,
        0x12d_0000_0000,
        0x12c_0000_012e,
        0x12e_0000_0000,
    ];
    const TEX_REAL_IDS: [u64; 8] = [
        301,
        302,
        303,
        299,
        0x1_0000_012d,
        0x1_0000_012e,
        0,
        0xffff_ffff_0000_012d,
    ];
    // 200..205; their neighbours; zero and all ones; and the pair's low words with the upper
    // half set (the group is picked by the low word, the word by the whole id: these differ
    // from the pivot id of their group and take its other word); low words that match nothing.
    const UV_IDS: [u64; 16] = [
        200,
        201,
        202,
        203,
        204,
        205,
        199,
        206,
        0,
        !0,
        0x1_0000_00c9,
        0x1_0000_00ca,
        0x2_0000_00cc,
        0xffff_ffff_0000_00cb,
        0xffff_ffff_0000_00c8,
        0xc8_0000_0000,
    ];

    // The values: both ends of every range and the floats next to them, zeros and denormals of
    // either sign, exponent 255, and the whole numbers and halves `ceil` rounds.
    const FLOATS: &[u32] = &[
        0x0000_0000, // 0
        0x8000_0000, // -0
        0x0000_0001,
        0x8000_0001,
        0x007f_ffff,
        0x807f_ffff,
        0x0080_0000,
        0x8080_0000,
        0x3c88_8889, // 1/60
        0x3f00_0000, // 0.5
        0x3f7f_ffff,
        0x3f80_0000, // 1
        0x3f80_0001,
        0xbf7f_ffff,
        0xbf80_0000, // -1
        0xbf80_0001,
        0x3fc0_0000, // 1.5
        0x4000_0000, // 2
        0x403f_ffff,
        0x4040_0000, // 3
        0x4040_0001,
        0x407f_ffff,
        0x4080_0000, // 4
        0x4080_0001,
        0xc07f_ffff,
        0xc080_0000, // -4
        0xc080_0001,
        0x40f0_0000, // 7.5
        0x4100_0000, // 8
        0x4108_0000, // 8.5
        0x410f_ffff,
        0x4110_0000, // 9
        0x4110_0001,
        0x426f_ffff,
        0x4270_0000, // 60
        0x4270_0001,
        0xc270_0000,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0000,
        0xffc0_0000,
        0x7fff_ffff,
        0xffff_ffff,
        0x7149_f2ca, // 1e30
    ];
    // The texture index and the count of the flipper: edge values of both signs and the
    // 32-bit wrap (the next index is the index plus one, compared with the count as a signed
    // word).
    const INDEXES: [u32; 11] = [
        0,
        1,
        2,
        5,
        8,
        9,
        0xffff_ffff,
        0xffff_fffe,
        0x7fff_fffe,
        0x7fff_ffff,
        0x8000_0000,
    ];
    const COUNTS: [u32; 10] = [0, 1, 2, 3, 4, 9, 10, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    // A word that is an edge-case float half of the time, random bits otherwise.
    fn float_word(r: &mut Rng) -> u32 {
        match r.next_u32() % 2 {
            0 => r.edge_f32(),
            _ => r.next_u32(),
        }
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => ((r.next_u32() as u64) << 32) | v as u64,
            _ => sx(v),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // The id and the value of the seed: every pair of the two lists comes up once in the
    // first `ids * values` seeds (the unwinding seeds are one in seven: they meet every id).
    fn case(seed: u32, ids: &[u64]) -> (u64, u32) {
        let n = ids.len() as u32;
        (
            ids[(seed % n) as usize],
            FLOATS[(seed / n) as usize % FLOATS.len()],
        )
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // Open the journal slot of this call (the tag, the whole integer registers and the float
    // registers the callee reads); the call number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize], fregs: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        for (i, f) in fregs.iter().enumerate() {
            let v = c.f[*f];
            put32(c, slot + 0x30 + 4 * i as u32, v);
        }
        n
    }

    // Return to the caller, or unwind when this is the call the fixture picked. (The callees
    // return nothing: no `v0` is set.)
    fn finish(c: &mut Cpu, n: u32) {
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | (n << 4)
        } else {
            c.g[RA][0] as u32
        };
    }

    // `SetSpeed` writes the speed word: a mark of the call and of `f12`, so that a store of the
    // caller before the call would not survive and the call's own word shows.
    fn effect_set_speed(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        let f12 = c.f[12];
        put32(c, at(this, SPLINE_VELOCITY), f12 ^ 0x5a5a_0000 ^ n);
    }

    // `SetFrame` overwrites the index word with a mark of its argument: the caller's own store
    // of the index must come before the call (it would overwrite the mark after it).
    fn effect_set_frame(c: &mut Cpu, _: u32) {
        let this = c.g[A0][0] as u32;
        let index = c.g[A1][0] as u32;
        put32(c, at(this, TEX_INDEX), 0xf00d_0000 | (index & 0xffff));
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] [$($freg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = journal(c, $tag, &[$($reg),*], &[$($freg),*]);
                    let effect: fn(&mut Cpu, u32) = $effect;
                    effect(c, n);
                    finish(c, n);
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // What the callees read: `SetSpeed` `a0` and `f12`; `SetFrame` `a0` and `a1` (nothing of
    // `a2`, `a3`, `t0`..`t3`, `f14` or `f15`, nor of `f12` in `SetFrame`).
    gated_fakes! {
        fake_set_speed s11 OVERRIDE_00359688 f_00359688__generated 1 [A0] [12] effect_set_speed;
        fake_set_frame s12 OVERRIDE_0035F378 f_0035f378__generated 2 [A0, A1] [] effect_set_frame;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the counter and the stack window zeroed; on one seed in seven
    // the call numbered `(seed / 7) % calls` unwinds (`calls`: the most calls the function makes;
    // none if zero).
    fn world(c: &mut Cpu, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // A scrambled machine at `entry`, the fakes armed, the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                world(c, seed, calls);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The same with the real callees: the gate stays off (the fakes fall back to the generated
    // bodies) and the game's image supplies the constants they read.
    fn run_real(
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
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64 ^ 1, 0);
                c.pc = entry;
                elf_image(c);
                world(c, seed, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers.
    fn outcome(c: &mut Cpu, ra: u32) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra);
            }
        };
    }

    // --- SplineModifier_v05. ---------------------------------------------------------------------

    wrapped!(old_spline, ssx3_ee::s11::f_00359eb8__generated);
    wrapped!(typed_spline, a_spline_signal);

    // The modifier: random words, and a velocity that is an edge-case float half of the time
    // (the reverse negates its bits), `Complete` and `Start` anything but their stores.
    fn spline_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, ids: &[u64]) {
        fill(c, r, SPLINE, 0x20);
        let velocity = float_word(r);
        put32(c, SPLINE + SPLINE_VELOCITY, velocity);
        let (id, value) = case(seed, ids);
        args64(c, &[junk(r, SPLINE), id]);
        c.f[12] = value;
    }

    // Branches: 400 (the `SetSpeed` call: `this` whole with a random upper half, `a1` not read,
    // `f12` the value; its store of the speed word, then `Complete` zero and `Start` one; one
    // seed in seven unwinds in the call: neither flag is stored), 401 (the flags only), 402 (the
    // velocity word negated, flags stored), 399 and 403 and zero (nothing), and the wide ids: a
    // matching low word with the upper half set, a zero low word, all ones, none of which
    // matches (the compare is on the whole register); every value of the list reaches `f12` and
    // the negated word (denormals, zeros of both signs, exponent 255).
    #[test]
    fn spline_modifier_signal_boundary() {
        run(old_spline, typed_spline, 0x0035_9eb8, 1, &|c, r, seed| {
            spline_fixture(c, r, seed, &SPLINE_IDS);
        });
    }

    // The same with the real `SetSpeed` (`f12 * scale` into the speed word): the typed side
    // passes what the callee reads.
    #[test]
    fn spline_modifier_signal_real_set_speed_boundary() {
        run_real(old_spline, typed_spline, 0x0035_9eb8, &|c, r, seed| {
            spline_fixture(c, r, seed, &SPLINE_IDS);
        });
    }

    // --- TexFlipModifier_HandleEvent. ------------------------------------------------------------

    wrapped!(old_tex_flip, ssx3_ee::s12::f_0035f598__generated);
    wrapped!(typed_tex_flip, a_tex_flip_signal);

    // The flipper: random words, the index and the count from the edge lists (the pair
    // changes with the seed's value, which the next-texture signal ignores).
    fn tex_flip_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, ids: &[u64]) {
        fill(c, r, TEX, 0x40);
        let (id, value) = case(seed, ids);
        let k = (seed / ids.len() as u32) as usize;
        put32(c, TEX + TEX_INDEX, INDEXES[k % INDEXES.len()]);
        put32(c, TEX + TEX_COUNT, COUNTS[(k / 3) % COUNTS.len()]);
        args64(c, &[junk(r, TEX), id]);
        c.f[12] = value;
    }

    // Branches: 300 (the value stored whole at +8 at 60 Hz, whatever its bits), 301 (`0 <=
    // value < 9` through both ends, `-0`, denormals (zero), the whole numbers (`ceil` adds
    // nothing) and the fractions (it adds one), exponent 255 (out of range), then the index
    // stored before the call and the call with `this` whole and the index sign-extended; one seed
    // in seven unwinds in `SetFrame`: the index is stored and nothing else happens), 302 (the
    // index plus one wrapping at 32 bits, back to 1 when it is not below the count as a signed
    // word, stored before the call), 299 and 303 and zero (nothing), the wide ids that do not
    // match as whole registers; `a2`, `a3` and the rest are not passed.
    #[test]
    fn tex_flip_modifier_signal_boundary() {
        run(
            old_tex_flip,
            typed_tex_flip,
            0x0035_f598,
            1,
            &|c, r, seed| {
                tex_flip_fixture(c, r, seed, &TEX_IDS);
            },
        );
    }

    // The same with the real `SetFrame` and `ApplyFrame`: the index clamped against the count,
    // the instance's material table and frame lists (a material without a frame list, none to
    // two materials, the number of materials zero and negative too), and the halfwords written
    // into the flipper.
    #[test]
    fn tex_flip_modifier_signal_real_set_frame_boundary() {
        run_real(old_tex_flip, typed_tex_flip, 0x0035_f598, &|c, r, seed| {
            tex_flip_fixture(c, r, seed, &TEX_REAL_IDS);
            // The counts and indices stay small, so the frame lists read stay in the fixture.
            let k = (seed / TEX_REAL_IDS.len() as u32) as usize;
            let count = [
                0,
                1,
                2,
                3,
                9,
                10,
                100,
                0x7fff_ffff,
                0xffff_ffff,
                0xffff_fffe,
            ][(k / 2) % 10];
            let index = [0, 1, 2, 5, 8, 0xffff_ffff, 0xffff_fffe][k % 7];
            put32(c, TEX + TEX_COUNT, count);
            put32(c, TEX + TEX_INDEX, index);
            let materials = [0, 1, 2, 0xffff_ffff, 1, 2][(k / 5) % 6];
            put32(c, TEX + TEX_MATERIALS, materials);
            put32(c, TEX + TEX_INSTANCE, INSTANCE);
            fill(c, r, INSTANCE, 0x40);
            put32(c, INSTANCE + INSTANCE_TABLE, TABLE);
            fill(c, r, TABLE, 4);
            for (i, (material, frames)) in MATERIALS.into_iter().zip(FRAMES).enumerate() {
                put32(c, TABLE + 4 + 4 * i as u32, material);
                fill(c, r, material, 8);
                let list = if r.next_u32() % 4 == 0 { 0 } else { frames };
                put32(c, material + MATERIAL_FRAMES, list);
                fill(c, r, frames - 0x80, 0x40);
            }
        });
    }

    // The speed is stored per tick: at 60 Hz as it is, at another rate scaled by `60 / rate`
    // (what the register-level port does; the generated body has no rate).
    #[test]
    fn tex_flip_speed_follows_the_game_rate() {
        for (hz, value, expect) in [
            (60, 1.0f32, 1.0f32),
            (60, 0.3, 0.3),
            (120, 1.0, 0.5),
            (120, 0.75, 0.375),
            (240, 1.0, 0.25),
            (30, 1.0, 2.0),
        ] {
            let mut c = crate::difftest::fresh();
            tick::set_for_test(&mut c, hz);
            c.bus.write32(TEX + TEX_SPEED, 0xdead_beef);
            c.g[RA][0] = crate::difftest::RA as u64;
            c.g[A0][0] = sx(TEX);
            c.g[A1][0] = TEX_SIGNAL_SPEED;
            c.f[12] = value.to_bits();
            a_tex_flip_signal(&mut c);
            assert_eq!(c.pc, crate::difftest::RA, "{hz} Hz");
            let stored = c.bus.read32(TEX + TEX_SPEED);
            assert_eq!(f32::from_bits(stored), expect, "{hz} Hz, {value}");
        }
    }

    // --- UVScrollModifier_SetParam. --------------------------------------------------------------

    fn old_uv_released(c: &mut Cpu) {
        c.release_object(UV);
        ssx3_ee::s12::f_0035fb30__generated(c);
    }
    wrapped!(old_uv, old_uv_released);
    wrapped!(typed_uv, a_uv_scroll_set_param);

    // The scroller: random words (every word a value can land in); half of the time a live
    // object whose block then holds other words.
    fn uv_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, UV, 0x20);
        if r.next_u32() % 2 == 0 {
            c.object::<UvScrollModifier>(UV);
            fill(c, r, UV, UvScrollModifier::SIZE / 4);
        }
        let (id, value) = case(seed, &UV_IDS);
        args64(c, &[junk(r, UV), id]);
        c.f[12] = value;
    }

    // Branches: each of the three groups (the id minus 200, 202 or 204 below two, as a word)
    // with the value inside the range, on either end, just outside it (the neighbours of
    // +-1, 60 and +-4, `-0` and denormals compared as zero, exponent 255 above and below), and
    // the word of the pair (whole 64-bit compare with the pivot id: 201, 202, 204);
    // `0x1_0000_00c9`.. (the group by the low word, the other word by the whole id), ids that
    // match no group (199, 206, zero, all ones, a zero low word); the value stored as it
    // is (the bits of the float register).
    #[test]
    fn uv_scroll_modifier_set_param_boundary() {
        run(old_uv, typed_uv, 0x0035_fb30, 0, &|c, r, seed| {
            uv_fixture(c, r, seed);
        });
    }

    // --- The three default methods. --------------------------------------------------------------

    macro_rules! hook_tests {
        ($($test:ident $entry:literal $twin:expr;)*) => {
            $(
                #[test]
                fn $test() {
                    wrapped!(old_default, $twin);
                    wrapped!(typed_default, a_default_signal);
                    run(old_default, typed_default, $entry, 0, &|c, r, _| {
                        fill(c, r, UV, 0x20);
                    });
                }
            )*
        };
    }

    // Branches: none; the defaults make no call, touch no memory and return to `ra`, whatever
    // the scrambled registers hold.
    hook_tests! {
        transform_modifier_handle_event_boundary 0x0036_0b48 ssx3_ee::s12::f_00360b48__generated;
        boost_modifier_base_handle_event_boundary 0x0036_0c60 ssx3_ee::s12::f_00360c60__generated;
        particle_modifier_base_handle_event_boundary 0x0036_0d10 ssx3_ee::s12::f_00360d10__generated;
    }
}

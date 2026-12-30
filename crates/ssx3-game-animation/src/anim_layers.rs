//! `AnimController_GetLayerSequence`, `AnimController_Reset` and `AnimController_FadeOutLayer`
//! (`cAnimController`), native: the animation controller's layer queries. Their old bodies were
//! register-level (`skeleton.rs`, `fe/festatecharsetup.rs`); the generated twins are the oracle of
//! the tests.
//!
//! The animation controller and its sequence lists stay in guest RAM where register-level code
//! still reads them, through named offsets. Calls into the list walkers that are still
//! register-level stay `gcall` by address; the float argument of the fade is set where the old
//! body set it.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the argument
//! registers the old bodies left stale and the `LO` / `HI` of the index multiplies.

use crate::abi::set_ret;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, Vec4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_anim, with_anim};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn vec_at(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(a))
}

/// The controller's six sequencers (8 bytes per layer) and its per-layer current animation ids
/// (`NO_ANIM` for an empty layer).
const ANIM_LAYER_COUNT: u32 = 6;
const NO_ANIM: u32 = 0x1b6;
/// The two quadwords copied to `+0x30` and `+0x40` by the reset.
const ANIM_DEFAULTS: u32 = 0x004f_f230;

/// The sequence list of `layer` (8 bytes per layer from the table at `this + 0x50`).
fn layer_list(c: &mut Cpu, this: u32, layer: u32) -> u32 {
    read_anim(c, this, |a| a.sequencer).wrapping_add(layer << 3)
}

/// `current_anim_id[layer] = id`; the words after the six (`is_flipped`, `frame_rate_factor`) are
/// what an out-of-range layer lands on.
fn set_layer_anim(c: &mut Cpu, this: u32, layer: u32, id: u32) {
    match layer {
        0..=5 => with_anim(c, this, |a| a.current_anim_id[layer as usize] = id as i32),
        6 => with_anim(c, this, |a| a.is_flipped = id as i32),
        7 => with_anim(c, this, |a| a.frame_rate_factor = f32::from_bits(id)),
        _ => wr32(c, this.wrapping_add(layer << 2), id),
    }
}

/// `AnimSequence* AnimController_GetLayerSequence(AnimController* this, int layer)` (0x311b20):
/// the first sequence of the layer's list.
pub fn anim_get_layer_sequence(c: &mut Cpu, this: u32, layer: u32) -> R<u32> {
    let list = layer_list(c, this, layer);
    crate::skeleton::call_get_at(c, list, 0)
}

/// `void AnimController_Reset(AnimController* this)` (0x311a50): clear the six layer lists, mark
/// every layer empty, then `+0x18 = 0`, `+0x1c = 1.0f`, `+0x20 = -1` (64 bits) and the two
/// default quadwords into `+0x30` and `+0x40`.
pub fn anim_reset(c: &mut Cpu, this: u32) -> R<()> {
    for layer in 0..ANIM_LAYER_COUNT {
        let list = layer_list(c, this, layer);
        crate::animsequencer::call_list_clear(c, list)?;
        set_layer_anim(c, this, layer, NO_ANIM);
    }
    let first = vec_at(c, ANIM_DEFAULTS).to_f32s();
    let second = vec_at(c, ANIM_DEFAULTS.wrapping_add(0x10)).to_f32s();
    with_anim(c, this, |a| {
        a.is_flipped = 0;
        a.frame_rate_factor = FpuF32::ONE.to_f32();
        a.graft_mask = u64::MAX;
        a.orientation_offset = [first, second];
    });
    Ok(())
}

/// `void AnimController_FadeOutLayer(AnimController* this, int layer, float fade)` (0x311e88,
/// `fade` in `f12`): drop the layer's end-event triggers (event 0x3f), fade all its sequences
/// out over `fade` and mark the layer empty.
pub fn anim_fade_out_layer(c: &mut Cpu, this: u32, layer: u32, fade: FpuF32) -> R<()> {
    let list = layer_list(c, this, layer);
    crate::animsequencer::call_list_remove_event_trigger(c, list, 0x3f)?;
    let list = layer_list(c, this, layer);
    crate::animsequencer::call_list_fade_out_all(c, list, fade.0)?;
    set_layer_anim(c, this, layer, NO_ANIM);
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

/// As [`done_void`] for a function answering a word in `v0`.
fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_get_layer_sequence(c: &mut Cpu) {
    adapt(c, e_anim_get_layer_sequence)
}

fn e_anim_get_layer_sequence(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(anim_get_layer_sequence(c, a.w(0), a.w(1))?))
}

fn a_anim_reset(c: &mut Cpu) {
    adapt(c, e_anim_reset)
}

fn e_anim_reset(c: &mut Cpu, a: &Args) -> Done {
    anim_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_anim_fade_out_layer(c: &mut Cpu) {
    adapt(c, e_anim_fade_out_layer)
}

fn e_anim_fade_out_layer(c: &mut Cpu, a: &Args) -> Done {
    let fade = a.f(0);
    anim_fade_out_layer(c, a.w(0), a.w(1), fade)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AnimController_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_reset)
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
        let r = anim_reset(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_GetLayerSequence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_get_layer_sequence(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311b20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_get_layer_sequence)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = anim_get_layer_sequence(c, x0, x1);
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_FadeOutLayer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_fade_out_layer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311e88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_fade_out_layer)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let fade = ssx3_game_base::ps2f::FpuF32(f0);
        let r = anim_fade_out_layer(c, x0, x1, fade);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_1b20,
        a_anim_get_layer_sequence,
        "AnimController_GetLayerSequence",
    ),
    (0x0031_1a50, a_anim_reset, "AnimController_Reset"),
    (
        0x0031_1e88,
        a_anim_fade_out_layer,
        "AnimController_FadeOutLayer",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6cc;
    const MAGIC: u32 = 0x4e38_4503;
    const STACK: u32 = crate::difftest::SP;

    /// Where the wrappers store `v0` and `f0`.
    const RES: u32 = DATA + 0x7_0000;

    /// Fixture areas (all within `DATA + 0x7_0000..0x8_0000`).
    const OBJ: u32 = DATA + 0x7_1000;
    const LISTS: u32 = DATA + 0x7_2000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// The real bodies of the register-level callees that are too heavy or too far from these
    /// functions run while the gate is off; with it on they answer 0 (the fill also does its
    /// work, so the RAM comparison sees how much of the block the reset clears).
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    c.g[V0][0] = 0;
                    c.pc = c.g[RA][0] as u32;
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_path_parse s07 OVERRIDE_0026ADF0 f_0026adf0__generated;
        fake_seq_clear s10 OVERRIDE_00314668 f_00314668__generated;
        fake_seq_fade_out_all s10 OVERRIDE_003146D0 f_003146d0__generated;
        fake_seq_remove_trigger s10 OVERRIDE_00314718 f_00314718__generated;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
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
            fakes::kernel_map,
            &[],
        );
    }

    /// Store `v0` (all 64 bits) where the RAM comparison sees it.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Layers 0..7 of a table of random heads; the head of the layer's list (word at `+4`) is
    /// answered (stored).
    #[test]
    fn anim_get_layer_sequence_boundary() {
        store_v0!(t, a_anim_get_layer_sequence);
        run(t, 0x0031_1b20, &|c, r, seed| {
            fill(c, r, OBJ, 0x30);
            put32(c, OBJ + 0x50, LISTS);
            fill(c, r, LISTS, 0x20);
            if seed % 4 == 0 {
                put32(c, LISTS + 8 * (seed % 8) + 4, 0);
            }
            args(c, &[OBJ, seed % 8]);
        });
    }

    /// Six lists cleared in order (the pointer re-read each time), the layer ids set to 0x1b6
    /// after each clear, the defaults (`0`, `1.0`, `-1` as 64 bits, two random quadwords).
    #[test]
    fn anim_reset_boundary() {
        run(a_anim_reset, 0x0031_1a50, &|c, r, _| {
            fill(c, r, OBJ, 0x30);
            put32(c, OBJ + 0x50, LISTS);
            fill(c, r, 0x004f_f230, 8);
            args(c, &[OBJ]);
        });
    }

    /// Layers 0..7 and edge fade times: the trigger removal with event 0x3f and the fade with the
    /// same time in `f12`, the layer's id cleared.
    #[test]
    fn anim_fade_out_layer_boundary() {
        run(a_anim_fade_out_layer, 0x0031_1e88, &|c, r, seed| {
            fill(c, r, OBJ, 0x30);
            put32(c, OBJ + 0x50, LISTS);
            fill(c, r, LISTS, 0x20);
            args(c, &[OBJ, seed % 8]);
            c.f[12] = r.edge_f32();
        });
    }
}

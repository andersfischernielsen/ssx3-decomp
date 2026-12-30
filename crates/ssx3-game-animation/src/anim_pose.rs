//! The pose entry points of `AnimController`: `AnimController_IsLayerAnimFinished` and
//! `AnimController_EvaluatePose` (the six layers' tracks collected and blended into a pose).
//!
//! The controller and its sequence lists stay in guest RAM where the register-level code still
//! reads them, through named offsets.
//!
//! Calls into code that is still register-level (`AnimSeqList_GetAt`,
//! `AnimSeqList_CollectTracks`, `RiderModel_BlendAnimPose`) stay `gcall` by address. Every callee
//! takes two to four words (audited: none reads a register the old body did not set).
//!
//! Not reproduced on purpose: cycle charges, stack frames, the saved registers and the leftovers
//! in registers.

/// `AnimSeqList_CollectTracks(list, tracks, room)`: how many tracks it wrote.
const ANIM_SEQ_LIST_COLLECT_TRACKS: u32 = 0x0031_4418;
use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_anim, read_sequence};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- AnimController. ----------------------------------------------------------------------------

/// `RiderModel_BlendAnimPose(model, count, tracks, out)`.
const RIDER_MODEL_BLEND_ANIM_POSE: u32 = 0x0030_f2b0;

// The controller (`AnimController`).
const LAYER_COUNT: u32 = 6;
/// A pose track and the room for them (`64 * 0x50` bytes).
const TRACK_SIZE: u32 = 0x50;
const MAX_TRACKS: u32 = 0x40;
/// The scratch buffer `AnimController_EvaluatePose` collects the tracks in.
const TRACKS_SIZE: u32 = MAX_TRACKS * TRACK_SIZE;
/// The guest memory the pose evaluation lends: the tracks at its bottom and 0x70 bytes above them
/// (where the old body saved its registers), so the end of a full buffer (`tracks + 64 * 0x50`,
/// passed on as the next list's destination) stays inside the lent memory.
const POSE_LEND: u32 = TRACKS_SIZE + 0x70;

/// `bool AnimController_IsLayerAnimFinished(AnimController* this, int layer)` (0x312ae8): the
/// finished flag of the first sequence of the layer's list. (No null check: a layer without a
/// sequence reads address `0xc0`.)
pub fn anim_controller_is_layer_anim_finished(c: &mut Cpu, this: u32, layer: u32) -> R<u32> {
    let lists = read_anim(c, this, |a| a.sequencer);
    let seq = crate::skeleton::call_get_at(c, lists.wrapping_add(layer.wrapping_shl(3)), 0)?;
    Ok(read_sequence(c, seq, |s| s.end_event) as u32)
}

/// `void AnimController_EvaluatePose(AnimController* this, Pose* out)` (0x312598): collects the
/// tracks of the six layers' lists (each list gets the room the earlier ones left; the lists
/// pointer is read again for every layer) into a lent track buffer (`TRACKS_SIZE` bytes: the
/// register-level callees fill and read it) and blends them into `out` with the controller's
/// model.
pub fn anim_controller_evaluate_pose(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, POSE_LEND, |c, tracks| {
        evaluate_pose_into(c, this, out, tracks)
    })
}

fn evaluate_pose_into(c: &mut Cpu, this: u32, out: u32, tracks: u32) -> R<()> {
    let mut n = 0u32;
    for layer in 0..LAYER_COUNT {
        let lists = read_anim(c, this, |a| a.sequencer);
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        let got = gcall(
            c,
            ANIM_SEQ_LIST_COLLECT_TRACKS,
            [
                lists.wrapping_add(layer << 3),
                tracks.wrapping_add(n.wrapping_mul(TRACK_SIZE)),
                MAX_TRACKS.wrapping_sub(n),
            ],
        )?;
        n = n.wrapping_add(got);
    }
    let model = read_anim(c, this, |a| a.anim_model);
    gcall(c, RIDER_MODEL_BLEND_ANIM_POSE, [model, n, tracks, out])?;
    Ok(())
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound) and leave the integer result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_controller_is_layer_anim_finished(c: &mut Cpu) {
    adapt(c, e_anim_controller_is_layer_anim_finished)
}

fn e_anim_controller_is_layer_anim_finished(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(anim_controller_is_layer_anim_finished(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_anim_controller_evaluate_pose(c: &mut Cpu) {
    adapt(c, e_anim_controller_evaluate_pose)
}

fn e_anim_controller_evaluate_pose(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        anim_controller_evaluate_pose(c, a.w(0), a.w(1)).map(|()| 0)?,
    ))
}

/// The replacements of this unit: (address, adapter, name).
/// AnimController_EvaluatePose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_evaluate_pose(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_evaluate_pose)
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
        let r = anim_controller_evaluate_pose(c, x0, x1);
        done(c, ra, r.map(|()| 0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_IsLayerAnimFinished called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_is_layer_anim_finished(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312ae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_is_layer_anim_finished)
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
        let r = anim_controller_is_layer_anim_finished(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_2598,
        a_anim_controller_evaluate_pose,
        "AnimController_EvaluatePose",
    ),
    (
        0x0031_2ae8,
        a_anim_controller_is_layer_anim_finished,
        "AnimController_IsLayerAnimFinished",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The controller's sequencer block pointer, and a sequence's end-event word.
    const AC_LAYERS: u32 = 0x50;
    const AC_MODEL: u32 = 0x54;
    const SEQ_FINISHED: u32 = 0xc0;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6d0;
    const MAGIC: u32 = 0x4e38_4504;
    /// Where the wrapper stores `v0`.
    const RES: u32 = DATA + 0x8_f000;
    /// Two buffers: the model and the output.
    const BUF_A: u32 = DATA + 0x8_0000;
    const BUF_B: u32 = DATA + 0x8_4000;
    /// The controller, its lists and the sequence nodes.
    const SELF: u32 = DATA + 0x8_8000;
    const LISTS: u32 = DATA + 0x8_8100;
    const NODES: u32 = DATA + 0x8_8400;
    /// The fakes' records.
    const REC: u32 = DATA + 0x8_b000;
    const ANS: u32 = DATA + 0x8_b100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// `AnimController_IsLayerAnimFinished`: the real `AnimSeqList_GetAt`, a layer with a
    /// sequence (its flag random) and without one (the flag word read at `0xc0`).
    #[test]
    fn anim_controller_is_layer_anim_finished_boundary() {
        store_v0!(typed, a_anim_controller_is_layer_anim_finished);
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x2ae8, 0);
                c.pc = 0x0031_2ae8;
                fill(c, &mut r, SELF, 0x40);
                let lists = LISTS + pick(&mut r, &[0, 8, 0x10]);
                put32(c, SELF + AC_LAYERS, lists);
                for layer in 0..8 {
                    let head = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        NODES + 0x100 * (r.next_u32() % 8)
                    };
                    put32(c, lists + 8 * layer, r.next_u32());
                    put32(c, lists + 8 * layer + 4, head);
                }
                for node in 0..8 {
                    fill(c, &mut r, NODES + 0x100 * node, 0x40);
                }
                put32(c, SEQ_FINISHED, r.next_u32());
                let layer = r.next_u32() % 8;
                args(c, &[SELF, layer]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_4418, fake_collect);
        hook(0x0030_f2b0, fake_blend);
        hook(0x0038_9cb8, fake_light);
        c.bus.write32(GATE, MAGIC);
        put32(c, REC, 0);
    }

    /// `AnimSeqList_CollectTracks` answers the wanted count of its list (the room it was given
    /// at most), and on its second call switches the controller to another lists pointer
    /// (`REC + 4`, when set): the lists pointer is read again for each layer.
    fn fake_collect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let list = c.g[A0][0] as u32;
        let room = c.g[A2][0] as u32;
        let want = c.bus.read32(ANS + 4 * ((list >> 3) & 15));
        let v = if room <= MAX_TRACKS {
            want % (room + 1)
        } else {
            want % 8
        };
        let calls = c.bus.read32(REC);
        c.bus.write32(REC, calls + 1);
        let switch = c.bus.read32(REC + 4);
        if calls == 1 && switch != 0 {
            c.bus.write32(SELF + AC_LAYERS, switch);
        }
        answer(c, v);
    }

    fn fake_blend(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    /// `Irradiance_AddCameraRelativeLight` records its arguments and the scale.
    fn fake_light(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(REC);
        let at = REC + 0x10 + 0x10 * n;
        let (a0, a1, f12) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.f[12]);
        c.bus.write32(at, a0);
        c.bus.write32(at + 4, a1);
        c.bus.write32(at + 8, f12);
        c.bus.write32(REC, n + 1);
        answer(c, 0);
    }

    /// `AnimController_EvaluatePose`: the six lists answer counts that fit, fill the 64 tracks
    /// and exceed them (the room shrinks to 0 and then is not reduced further); the lists
    /// pointer changes under the loop on some seeds; the model and the output pass through.
    #[test]
    fn anim_controller_evaluate_pose_boundary() {
        fakes::boundary_mapped(
            a_anim_controller_evaluate_pose,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x2598, 0);
                c.pc = 0x0031_2598;
                arm(c);
                fill(c, &mut r, SELF, 0x40);
                let lists = LISTS + 8 * (r.next_u32() % 4);
                put32(c, SELF + AC_LAYERS, lists);
                put32(c, SELF + AC_MODEL, BUF_B + 4 * (r.next_u32() % 64));
                for i in 0..16 {
                    let rnd = r.next_u32();
                    let want = pick(&mut r, &[0, 1, 5, 12, 30, 64, 100, rnd]);
                    put32(c, ANS + 4 * i, want);
                }
                if r.next_u32() % 3 == 0 {
                    put32(c, REC + 4, lists + 0x18);
                }
                let out = BUF_A + 0x10 * (r.next_u32() % 16);
                args(c, &[SELF, out]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

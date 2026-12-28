//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-26`): `Rider_PlaceAtMatrix`
//! (0x1234d0).
//!
//! The rider, the world, the stage and the entry list stay in guest RAM at their layout (other
//! areas still read them), through the named offsets below. The two vectors the old body built
//! in its frame (the matrix's translation row and the view-space product of the constant vector)
//! live in a scratch frame of the old frame's size (`0x60`, below `sp`): `Rider_Place` takes
//! pointers to them.
//!
//! Floats: the VU0 macro code (`mula`/`madda`/`madda`/`madd`: constant vector times the four
//! matrix rows, lane by lane) goes through [`VuF32`] in the old order. `f12` is untouched until
//! the old body's `mtc1 f12, zero` before `Rider_Place` (the blend time 0.0), and stays 0.0
//! after it, as at the old calls.
//!
//! Not reproduced on purpose: cycle charges, the old frame's saves (`s0`, `s1`, `ra`), the
//! second copy of the product at `sp+0x20`, VU0 register and accumulator leftovers, stale
//! `a2`/`a3` for callees that do not read them. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::VuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{GATE_CONTROL, with_gate_control};
use ssx3_game_base::race::{GameCamera, GameModule, read_rider};
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `void cReplay_eventReset(void* replay, int key)` (`Replay_OnRiderReset`).
const REPLAY_ON_RIDER_RESET: u32 = 0x0027_0970;
/// `void cRiderMetrix_evReset(void* metrix, int mode)`.
const METRIX_ON_RIDER_RESET: u32 = 0x0011_9368;
/// `void cRider_setMotionState(cRider*, int)` (`Rider_SetMainState`).
const RIDER_SET_MAIN_STATE: u32 = 0x0011_fe78;
/// `void cRider_setControlState(cRider*, int)` (`Rider_SetSubState`).
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
/// `void cRider_putAt(cRider*, const Vec4* pos, const Vec4* dir, int mode, float t /*f12*/)`
/// (`Rider_Place`).
const RIDER_PLACE: u32 = 0x0011_d660;
/// `void cRider_cancelRiderTransitions(cRider*)` (`Rider_StopTransition`).
const RIDER_STOP_TRANSITION: u32 = 0x0012_5038;
/// `void cRiderHandler_resetRiderFX(void*)` (`RiderBase_ResetFX`).
const RIDER_BASE_RESET_FX: u32 = 0x0011_1890;
/// `void cAttachedEmitterFX_clearDisableSnowTrailSpray(void*)` (`AttachedEmitterFX_Reset`).
const EMITTER_FX_RESET: u32 = 0x002f_1a00;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The world pointer (`gp - 0x848`); its `+0x84` is the stage.
const GP_WORLD: u32 = 0x848;
const WORLD_STAGE: u32 = 0x84;
/// The stage is the `GameModule`; its view manager (`view_man`) holds `PlayerCamera[2]` at `+4`
/// (`view_camera`).
#[cfg(test)]
const LIST_FIRST: u32 = 4;
/// An entry is a `GameCamera`: its chase controller's vtable pointer (`+0x14`), whose slot 4
/// (`{i16 delta; i16; u32 fn}` at `+0x20`) is called.
const BASE_VTABLE: u32 = 0x14;
const BASE_SLOT: u32 = 0x20 / 8;
/// The constant vector (`.data`, `0x500000 - 0xec0`) multiplied by the matrix rows.
const CONST_VECTOR: u32 = 0x004f_f140;
/// The matrix's translation row.
const M_ROW3: u32 = 0x30;

/// The scratch frame (the old frame's size): the translation row (`+0x00`) and the product
/// (`+0x10`) `Rider_Place` reads through its pointers.
const FRAME: u32 = 0x60;
const F_POS: u32 = 0x00;
const F_DIR: u32 = 0x10;

/// Main state 3, sub states 13 and 6, and the placement mode 5.
const MAIN_STATE: u32 = 3;
const SUB_STATE_PLACE: u32 = 13;
const SUB_STATE_DONE: u32 = 6;
const PLACE_MODE: u32 = 5;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The world's stage pointer.
fn stage(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(GP_WORLD));
    rd32(c, world.wrapping_add(WORLD_STAGE))
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- Rider_PlaceAtMatrix. ----------------------------------------------------------------------

/// `void Rider_PlaceAtMatrix(cRider* self, const Matrix* m)` (0x1234d0): tell the replay about
/// the reset, put the rider at the matrix (position = its translation row, direction = the
/// constant vector transformed by the matrix: `mula.x`, `madda.y`, `madda.z`, `madd.w` on the
/// four rows), reset the metrix, enter main state 3 and sub state 13, place the rider (mode 5),
/// set the FX object's state to 2, enter sub state 6, cancel transitions, reset the FX object
/// and the emitter and, when the index at `+0x870` is below 2, call slot 4 of the physics base
/// of the stage's entry `index + 1` (`this` = base + delta, `a1` = the base).
pub fn rider_place_at_matrix(c: &mut Cpu, r: u32, m: u32) -> R<()> {
    framed(c, FRAME, |c, buf| {
        let st = stage(c);
        let key = read_rider(c, r, |x| x.ai_index) as u32;
        let replay = c.read_object::<GameModule, _>(st, |g| g.replay);
        gcall(c, REPLAY_ON_RIDER_RESET, [replay, key])?;

        // Position: the translation row as it is; direction: the constant vector times the rows.
        let row3 = rdq(c, m.wrapping_add(M_ROW3));
        wrq(c, buf + F_POS, row3);
        let k = rdq(c, CONST_VECTOR);
        let rows = [
            rdq(c, m),
            rdq(c, m.wrapping_add(0x10)),
            rdq(c, m.wrapping_add(0x20)),
            row3,
        ];
        let mut dir = [VuF32::ZERO; 4];
        for (i, lane) in dir.iter_mut().enumerate() {
            let acc = rows[0][i] * k[0];
            let acc = VuF32::madd(acc, rows[1][i], k[1]);
            let acc = VuF32::madd(acc, rows[2][i], k[2]);
            *lane = VuF32::madd(acc, rows[3][i], k[3]);
        }
        wrq(c, buf + F_DIR, dir);

        let metrix = read_rider(c, r, |x| x.metrix);
        gcall(c, METRIX_ON_RIDER_RESET, [metrix, 1])?;
        gcall(c, RIDER_SET_MAIN_STATE, [r, MAIN_STATE])?;
        gcall(c, RIDER_SET_SUB_STATE, [r, SUB_STATE_PLACE])?;
        c.f[12] = 0;
        gcall(c, RIDER_PLACE, [r, buf + F_POS, buf + F_DIR, PLACE_MODE])?;

        let fx = read_rider(c, r, |x| x.rider_handler);
        with_gate_control(c, fx.wrapping_add(GATE_CONTROL), |g| g.gate_state = 2);
        gcall(c, RIDER_SET_SUB_STATE, [r, SUB_STATE_DONE])?;
        gcall(c, RIDER_STOP_TRANSITION, [r])?;
        let fx = read_rider(c, r, |x| x.rider_handler);
        gcall(c, RIDER_BASE_RESET_FX, [fx])?;
        let emitter = read_rider(c, r, |x| x.attached_emitter_fx);
        gcall(c, EMITTER_FX_RESET, [emitter])?;

        let index = read_rider(c, r, |x| x.view_index) as u32;
        if index < 2 {
            let st = stage(c);
            let list = c.read_object::<GameModule, _>(st, |g| g.view_man);
            let entry = view_camera(c, list, index);
            let base = c.read_object::<GameCamera, _>(entry, |g| g.chase_controller);
            gvcall(c, base, BASE_VTABLE, BASE_SLOT, &[base])?;
        }
        Ok(())
    })
}

fn a_rider_place_at_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let res = rider_place_at_matrix(c, arg(c, 0), arg(c, 1));
    if res.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0012_34d0, a_rider_place_at_matrix, "Rider_PlaceAtMatrix")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_game_base::race::{Rider, rider_handler::GateControl, with_rider};

    // The offsets of typed fields, to fill the block.
    const R_REPLAY_KEY: u32 = 0x86c;
    const R_INDEX: u32 = 0x870;
    const R_METRIX: u32 = 0x790;
    const R_FX: u32 = 0x77c;
    const R_EMITTER: u32 = 0x88c;
    const FX_STATE: u32 = 0x290;

    const ENTRY_BASE: u32 = 0xa8;

    const STAGE_REPLAY: u32 = 0x28;
    const STAGE_LIST: u32 = 0x84;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6500;
    const MAGIC: u32 = 0x5e07_0050;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x1_0000;
    const WORLD: u32 = DATA + 0x1_1000;
    const STAGE: u32 = DATA + 0x1_1100;
    const LIST: u32 = DATA + 0x1_1200;
    const ENTRY_A: u32 = DATA + 0x1_1300;
    const ENTRY_B: u32 = DATA + 0x1_1400;
    const BASE_A: u32 = DATA + 0x1_2000;
    const BASE_B: u32 = DATA + 0x1_2800;
    const VT_A: u32 = DATA + 0x1_3000;
    const VT_B: u32 = DATA + 0x1_3400;
    const FX: u32 = DATA + 0x1_4000;
    const METRIX: u32 = DATA + 0x1_5000;
    const EMITTER: u32 = DATA + 0x1_5800;
    const REPLAY: u32 = DATA + 0x1_6000;
    const MATRIX: u32 = DATA + 0x1_7000;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x3_8000;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    /// The handler `Rider_StopTransition` leaves the rider with (0: the one it has).
    const FX_AFTER_STOP: u32 = DATA + 0x3_7ff4;
    const FX_B: u32 = DATA + 0x1_4800;
    /// The function the base's slot 4 points at (faked, to record its arguments).
    const VMETH: u32 = 0x0011_fee8;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, and `f12`.
    gated_fakes! {
        fake_replay s07 OVERRIDE_00270970 f_00270970__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[1, a0, a1, f12]);
            0
        }
        fake_metrix s00 OVERRIDE_00119368 f_00119368__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[2, a0, a1, f12]);
            0
        }
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[3, a0, a1, f12]);
            0
        }
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[4, a0, a1, f12]);
            0
        }
        fake_place s00 OVERRIDE_0011D660 f_0011d660__generated |c| {
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            // The vectors the pointers lead to are part of the argument.
            let mut w = vec![5, a0, a1, a2, a3, f12];
            for i in 0..4 {
                w.push(c.bus.read32(a1 + 4 * i));
            }
            for i in 0..4 {
                w.push(c.bus.read32(a2 + 4 * i));
            }
            rec_words(c, &w);
            0
        }
        fake_stop s00 OVERRIDE_00125038 f_00125038__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[6, a0, f12]);
            let after = c.bus.read32(FX_AFTER_STOP);
            if after != 0 {
                with_rider(c, a0, |x| x.rider_handler = after);
            }
            0
        }
        fake_reset_fx s00 OVERRIDE_00111890 f_00111890__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[7, a0, f12]);
            0
        }
        fake_emitter s09 OVERRIDE_002F1A00 f_002f1a00__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[8, a0, f12]);
            0
        }
        fake_vmeth s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[9, a0, a1, f12]);
            0
        }
    }

    fn old_place(c: &mut Cpu) {
        ssx3_ee::s00::f_001234d0__generated(c);
    }

    fn new_place(c: &mut Cpu) {
        a_rider_place_at_matrix(c);
    }

    fn put_words(c: &mut Cpu, at: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
    }

    /// `Rider_PlaceAtMatrix`. By seed: the index at `+0x870` is 0, 1 (the virtual call on either
    /// entry's base, with a vtable delta of 0 or 0x10), 2, 5 and negative (no virtual call);
    /// the matrix rows and the constant vector are random floats, one seed in seven with huge
    /// values (the products overflow and clamp), one in eleven and one in thirteen with special
    /// constant vectors (zeros; a unit x); the stop call leaves the FX object or, every other
    /// seed, puts another in its place (the reset after it gets that one); the replay key and
    /// the other pointers are fixed objects; `f12` holds a stale value at entry (it must reach the first
    /// calls unchanged and be 0.0 from `Rider_Place` on). Not reachable: none (the callees are
    /// faked; a callee unwinding is covered by the machine's unwind index).
    #[test]
    fn rider_place_at_matrix_boundary() {
        fakes::boundary_mapped(
            old_place,
            new_place,
            400,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0050_0000 ^ 0x12_34d0, 4);
                arm(c);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0012_34d0;
                c.f[12] = 0x3f00_1234 ^ seed;
                // The world, the stage, the entry list and the two physics bases.
                c.bus.write32(GAME_GP - GP_WORLD, WORLD);
                c.bus.write32(WORLD + WORLD_STAGE, STAGE);
                c.bus.write32(STAGE + STAGE_REPLAY, REPLAY);
                c.bus.write32(STAGE + STAGE_LIST, LIST);
                c.bus.write32(LIST + LIST_FIRST, ENTRY_A);
                c.bus.write32(LIST + LIST_FIRST + 4, ENTRY_B);
                c.bus.write32(ENTRY_A + ENTRY_BASE, BASE_A);
                c.bus.write32(ENTRY_B + ENTRY_BASE, BASE_B);
                c.bus.write32(BASE_A + BASE_VTABLE, VT_A);
                c.bus.write32(BASE_B + BASE_VTABLE, VT_B);
                for (vt, delta) in [(VT_A, 0u16), (VT_B, 0x10)] {
                    let d = if seed / 5 % 2 == 0 {
                        delta
                    } else {
                        0x10 - delta
                    };
                    c.bus.write16(vt + 0x20, d);
                    c.bus.write32(vt + 0x24, VMETH);
                }
                // The rider.
                let index = [0u32, 1, 2, 5, 0x8000_0000, 1][(seed % 6) as usize];
                c.bus.write32(RIDER + R_INDEX, index);
                let key = r.next_u32();
                c.bus.write32(RIDER + R_REPLAY_KEY, key);
                c.bus.write32(RIDER + R_METRIX, METRIX);
                c.bus.write32(RIDER + R_FX, FX);
                c.bus
                    .write32(FX_AFTER_STOP, if seed % 2 == 0 { FX_B } else { 0 });
                c.bus.write32(RIDER + R_EMITTER, EMITTER);
                let stale = r.next_u32();
                c.bus.write32(FX + FX_STATE, stale);
                hold_live::<Rider>(c, RIDER);
                hold_live::<GateControl>(c, FX + GATE_CONTROL);
                // The matrix and the constant vector.
                let range = if seed % 7 == 0 { 1.0e30 } else { 10.0 };
                for i in 0..16 {
                    let v = r.f32(range);
                    c.bus.write32(MATRIX + 4 * i, v);
                }
                let mut k = [r.f32(2.0), r.f32(2.0), r.f32(2.0), 0x3f80_0000];
                if seed % 11 == 0 {
                    k = [0, 0, 0, 0x3f80_0000];
                }
                if seed % 13 == 0 {
                    k = [0x3f80_0000, 0, 0, 0];
                }
                put_words(c, CONST_VECTOR, &k);
                // Half the seeds: the view manager is a live typed object with wrong bytes
                // behind it.
                if seed / 2 % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, LIST);
                }
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(MATRIX);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-15`): `Player_GetControlInput`
//! (`cPlayer::getControlCmd`).
//!
//! The player's rider comes from its typed `_vb$6cRider` word (`vbase`); the input binding and
//! the 8-byte input record stay in guest RAM at their layout, through the named offsets below.
//! The jump table over the rider's substate becomes a `match`;
//! every bit-field store of the old body (a load, a mask, an or and a store of the word) is
//! [`put_field`], in the old order, so the two words of the record go through the same
//! intermediate values.
//!
//! Floats: the stick value is `(int)(value * 31.0)` through [`FpuF32`] (PS2 rounding, the
//! saturating truncation); the dead zone compares of substate 5's third stick go through
//! [`FpuF32`] as well.
//!
//! Not reproduced on purpose: cycle charges, the old frame (`s0`, `s1`, `f20`, `ra` saves),
//! register leftovers (`v0`, `v1`, `a0`, `a1`, `at`, `f0`, `f1`, FCC) and the jump table read.
//! `f12` and `f13` are never touched (the old body leaves them as they came in). Kernel
//! services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_player_fields};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `void* EA_MemSet(void* dst, int value, unsigned size)`.
const MEMSET: u32 = 0x003e_6448;
/// `int Rider_GetSubState(Rider*)`.
const GET_SUB_STATE: u32 = 0x0011_fee8;
/// `int InputBinding_EvalBool(InputBinding*, int id)`.
const EVAL_BOOL: u32 = 0x0032_0c48;
/// `float InputBinding_EvalFloat(InputBinding*, int id)` (the result in `f0`).
const EVAL_FLOAT: u32 = 0x0032_0bf0;
/// `int Player_GetTrickButton(Player*)`.
const GET_TRICK_BUTTON: u32 = 0x0012_76f0;
/// `int Player_GetUberGrindButton(Player*)`.
const GET_UBER_GRIND_BUTTON: u32 = 0x0012_7848;
/// `int ReplayCache_Update(ReplayCache*, Input*)`: records or plays back the input.
const REPLAY_CACHE_UPDATE: u32 = 0x0026_d178;

// --- Guest struct offsets. ----------------------------------------------------------------------

/// The ground motion's `_vb$6cRider` word (handler + 0x18, a `VbPtr`): the player's rider,
/// `Rider_GetSubState`'s argument.
const P_RIDER: u32 = 0x18;

/// Stick values are scaled to `0..=63` by this factor before the mask (`li at, 31.0`).
const STICK_SCALE: FpuF32 = FpuF32(0x41f8_0000);
/// The dead-zone limits of substate 5's third stick.
const NEG_HALF: FpuF32 = FpuF32(0xbf00_0000);
const POS_HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `word = (word & ~(bits << shift)) | ((v & bits) << shift)` at `at`: the compiled bit-field
/// store.
fn put_field(c: &mut Cpu, at: u32, bits: u32, shift: u32, v: u32) {
    let word = rd32(c, at);
    wr32(c, at, (word & !(bits << shift)) | ((v & bits) << shift));
}

/// `InputBinding_EvalBool(player->binding, id)`.
fn eval_bool(c: &mut Cpu, player: u32, id: u32) -> R<u32> {
    let binding = read_player_fields(c, player.wrapping_add(OWN_FIELDS), |p| p.input);
    gcall(c, EVAL_BOOL, [binding, id])
}

/// `InputBinding_EvalFloat(player->binding, id)`: the stick value (the callee's `f0`).
fn eval_float(c: &mut Cpu, player: u32, id: u32) -> R<FpuF32> {
    let binding = read_player_fields(c, player.wrapping_add(OWN_FIELDS), |p| p.input);
    gcall(c, EVAL_FLOAT, [binding, id])?;
    Ok(FpuF32(c.f[0]))
}

/// `(int)(v * 31.0)`: a stick value as the integer that is masked into the record.
fn scaled(v: FpuF32) -> u32 {
    (v * STICK_SCALE).to_i32() as u32
}

/// Button `id` into bit `n` of the first word.
fn button(c: &mut Cpu, player: u32, input: u32, id: u32, n: u32) -> R<()> {
    let v = eval_bool(c, player, id)?;
    put_field(c, input, 1, n, v);
    Ok(())
}

/// Stick `id` into the six bits at `shift` of the word at `at`.
fn stick(c: &mut Cpu, player: u32, at: u32, id: u32, shift: u32) -> R<()> {
    let v = eval_float(c, player, id)?;
    put_field(c, at, 0x3f, shift, scaled(v));
    Ok(())
}

/// The tail shared by substates 0, 1, 2 and 7: the stick value `first` (already read) goes into
/// bits 0-5 of the second word, then stick `next` into bits 6-11.
fn second_word_sticks(c: &mut Cpu, player: u32, input: u32, first: FpuF32, next: u32) -> R<()> {
    let second = input.wrapping_add(4);
    put_field(c, second, 0x3f, 0, scaled(first));
    stick(c, player, second, next, 6)
}

/// Substate 5's stick direction: -1 below -0.5, +1 above 0.5, else 0 (NaN counts as -1).
fn dead_zone(v: FpuF32) -> u32 {
    if !NEG_HALF.le(v) {
        u32::MAX
    } else if POS_HALF.lt(v) {
        1
    } else {
        0
    }
}

// --- Player_GetControlInput. --------------------------------------------------------------------

/// `void Player_GetControlInput(Player* player, Input* input)` (0x127998): clear the 8-byte
/// input record, then pack the buttons (one bit each) and the analog sticks (6 bits each,
/// `(int)(value * 31)`) that the rider's current substate uses into it; the replay cache
/// (`player+0xdf8`), if any, then records or plays back the record.
pub fn player_get_control_input(c: &mut Cpu, player: u32, input: u32) -> R<()> {
    gcall(c, MEMSET, [input, 0, 8])?;
    let rider = vbase(c, player.wrapping_add(P_RIDER));
    let substate = gcall(c, GET_SUB_STATE, [rider])?;
    let second = input.wrapping_add(4);
    match substate {
        0 => {
            for (id, n) in [
                (0x2e, 12),
                (0x19, 13),
                (0x11, 14),
                (0x12, 15),
                (0x13, 16),
                (0x14, 17),
                (5, 18),
                (6, 19),
            ] {
                button(c, player, input, id, n)?;
            }
            stick(c, player, input, 0, 20)?;
            stick(c, player, input, 1, 26)?;
            let v = eval_float(c, player, 2)?;
            second_word_sticks(c, player, input, v, 3)?;
        }
        1 => {
            for (id, n) in [
                (0x2e, 12),
                (0x13, 13),
                (0x14, 14),
                (0x11, 16),
                (0x12, 15),
                (0x16, 17),
            ] {
                button(c, player, input, id, n)?;
            }
            stick(c, player, input, 0x17, 24)?;
            stick(c, player, input, 0, 18)?;
            let v = eval_float(c, player, 3)?;
            second_word_sticks(c, player, input, v, 4)?;
        }
        2 => {
            for (id, n) in [(0x2e, 12), (0x12, 13), (0x14, 14)] {
                button(c, player, input, id, n)?;
            }
            stick(c, player, input, 8, 15)?;
            stick(c, player, input, 9, 21)?;
            let v = eval_float(c, player, 7)?;
            second_word_sticks(c, player, input, v, 0x17)?;
        }
        3 => {
            for (id, n) in [(0x2e, 12), (0x13, 13), (0x14, 14)] {
                button(c, player, input, id, n)?;
            }
            stick(c, player, input, 0, 15)?;
            stick(c, player, input, 0x17, 21)?;
        }
        4 | 5 => {
            let five = substate == 5;
            let ids: [u32; 4] = if five {
                [0x2e, 0x19, 0x15, 0xc]
            } else {
                [0x2e, 0x19, 5, 6]
            };
            for (id, n) in ids.into_iter().zip(12..16) {
                button(c, player, input, id, n)?;
            }
            // The held trick button (-1 for none) is the third byte of the record.
            let trick = gcall(c, GET_TRICK_BUTTON, [player])?;
            c.sb(input.wrapping_add(2), trick as u64);
            stick(c, player, input, if five { 0xe } else { 0 }, 24)?;
            if !five {
                stick(c, player, second, 1, 0)?;
            } else {
                stick(c, player, second, 0xf, 0)?;
                stick(c, player, second, 0xb, 12)?;
                stick(c, player, second, 0xa, 6)?;
                let v = eval_float(c, player, 3)?;
                put_field(c, second, 3, 18, dead_zone(v));
            }
        }
        6 => stick(c, player, input, 0x1a, 12)?,
        7 => {
            for (id, n) in [(0x2e, 12), (0x11, 13), (0x12, 14), (0x13, 15), (0x14, 16)] {
                button(c, player, input, id, n)?;
            }
            let uber = gcall(c, GET_UBER_GRIND_BUTTON, [player])?;
            put_field(c, input, 0xff, 17, uber);
            stick(c, player, input, 0x17, 25)?;
            let v = eval_float(c, player, 0xd)?;
            second_word_sticks(c, player, input, v, 3)?;
        }
        8 => {
            button(c, player, input, 0x2e, 12)?;
            button(c, player, input, 0x10, 13)?;
        }
        10 => stick(c, player, input, 0, 12)?,
        11 => {
            button(c, player, input, 0x2e, 12)?;
            button(c, player, input, 0x19, 13)?;
            stick(c, player, input, 0x18, 14)?;
        }
        12 => {
            for (id, n) in [(0x2e, 12), (0x13, 13), (0x14, 14)] {
                button(c, player, input, id, n)?;
            }
            let uber = gcall(c, GET_UBER_GRIND_BUTTON, [player])?;
            put_field(c, input, 0xff, 15, uber);
            stick(c, player, input, 0x17, 23)?;
        }
        // 9, 13 and out of range: nothing to read.
        _ => {}
    }
    // Let the replay cache record or play back the input.
    let replay = read_player_fields(c, player.wrapping_add(OWN_FIELDS), |p| p.replay_cache);
    if replay != 0 {
        gcall(c, REPLAY_CACHE_UPDATE, [replay, input])?;
    }
    Ok(())
}

fn a_player_get_control_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = player_get_control_input(c, arg(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0012_7998,
    a_player_get_control_input,
    "Player_GetControlInput",
)];

#[cfg(test)]
mod tests {
    use super::*;

    const P_BINDING: u32 = 0xdf0;
    const P_REPLAY: u32 = 0xdf8;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, adopt_stale, elf_image};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6440;
    const MAGIC: u32 = 0x5e07_0044;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const PLAYER: u32 = DATA + 0x30000;
    const INPUT: u32 = DATA + 0x31000;
    const RIDER_OBJ: u32 = DATA + 0x32000;
    const BINDING: u32 = DATA + 0x33000;
    const REPLAY: u32 = DATA + 0x34000;
    /// Answers of the fakes: `EvalBool` and `EvalFloat` by id (`& 0x3f`), the substate, the trick
    /// and uber-grind buttons.
    const FX: u32 = DATA + 0x35000;
    const FX_BOOL: u32 = FX;
    const FX_FLOAT: u32 = FX + 0x100;
    const FX_SUB: u32 = FX + 0x200;
    const FX_TRICK: u32 = FX + 0x204;
    const FX_UBER: u32 = FX + 0x208;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, and `f12` (the value the old body
    // leaves in it is part of what is compared).
    gated_fakes! {
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[1, a0, a1, a2, f12]);
            0
        }
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[2, a0, f12]);
            c.bus.read32(FX_SUB)
        }
        fake_bool s10 OVERRIDE_00320C48 f_00320c48__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[3, a0, a1, f12]);
            c.bus.read32(FX_BOOL + 4 * (a1 & 0x3f))
        }
        fake_float s10 OVERRIDE_00320BF0 f_00320bf0__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[4, a0, a1, f12]);
            // The float answer is in `f0`.
            c.f[0] = c.bus.read32(FX_FLOAT + 4 * (a1 & 0x3f));
            0
        }
        fake_trick s00 OVERRIDE_001276F0 f_001276f0__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[5, a0, f12]);
            c.bus.read32(FX_TRICK)
        }
        fake_uber s00 OVERRIDE_00127848 f_00127848__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[6, a0, f12]);
            c.bus.read32(FX_UBER)
        }
        fake_replay s07 OVERRIDE_0026D178 f_0026d178__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[7, a0, a1, f12]);
            0
        }
    }

    fn old_gci(c: &mut Cpu) {
        ssx3_ee::s00::f_00127998__generated(c);
    }

    fn new_gci(c: &mut Cpu) {
        a_player_get_control_input(c);
    }

    /// `Player_GetControlInput`. By seed: every substate of the jump table 0..13 (the cases that
    /// read nothing, 9 and 13, included), 14, 15 and large values with the high bit set (the
    /// out-of-range path); the input record starts as random words (the memset is faked, so
    /// every merge keeps stale neighbours), buttons answer random words (bit 0 both ways),
    /// sticks answer 0, +-1, random, +-0.5 and just beyond it (the dead zone of substate 5:
    /// below, at and above both limits), edge values (NaN, infinities, saturating products) and
    /// -1; the trick button answers -1, 0..14 or a random word; the uber-grind button -1, 0..3
    /// or a random word; the replay cache absent (a third of the seeds) or present. Not
    /// reachable: none (a callee unwinding is covered by the machine's unwind index).
    #[test]
    fn player_get_control_input_boundary() {
        fakes::boundary_mapped(
            old_gci,
            new_gci,
            1020,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0044_0000 ^ 0x127998, 4);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0012_7998;
                // Nothing stale on the stack: the old frame's words read as zero on both sides.
                for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.g[A0][0] = sx(PLAYER);
                c.g[A1][0] = sx(INPUT);
                c.bus.write32(INPUT, r.next_u32());
                c.bus.write32(INPUT + 4, r.next_u32());
                c.bus.write32(PLAYER + P_RIDER, RIDER_OBJ);
                c.bus.write32(PLAYER + P_BINDING, BINDING);
                let replay = if seed % 3 == 0 { 0 } else { REPLAY };
                c.bus.write32(PLAYER + P_REPLAY, replay);
                let substate = match seed % 17 {
                    n @ 0..=15 => n,
                    _ => 0x8000_0000 | r.next_u32() % 16,
                };
                c.bus.write32(FX_SUB, substate);
                for id in 0..0x40u32 {
                    c.bus.write32(FX_BOOL + 4 * id, r.next_u32());
                    let value = match r.next_u32() % 8 {
                        0 => 0,
                        1 => 1.0f32.to_bits(),
                        2 => r.f32(1.5),
                        3 => [0.5f32, -0.5, 0.500_001, -0.500_001][r.next_u32() as usize % 4]
                            .to_bits(),
                        4 | 5 => r.edge_f32(),
                        6 => (-1.0f32).to_bits(),
                        _ => r.f32(0.6),
                    };
                    c.bus.write32(FX_FLOAT + 4 * id, value);
                }
                let trick = match r.next_u32() % 4 {
                    0 => u32::MAX,
                    1 => r.next_u32(),
                    _ => r.next_u32() % 15,
                };
                c.bus.write32(FX_TRICK, trick);
                let uber = match r.next_u32() % 4 {
                    0 => u32::MAX,
                    1 => r.next_u32(),
                    _ => r.next_u32() % 4,
                };
                c.bus.write32(FX_UBER, uber);
                // Half the seeds: the vbptr word typed, as the rider handler's ctor leaves it.
                if (seed / 3) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, PLAYER + P_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}

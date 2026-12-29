//! The back end's lazily created interfaces. The first caller allocates and initialises the one
//! object and publishes it in a global. When the global is written differs between them: two are
//! visible to their own initialiser, two publish the pointer their constructor answers.

use crate::guest_calls::{R, answer, call};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

/// BEAggressionInt_GetInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_aggression(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00155a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(aggression)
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
        adapt(c, AGGRESSION_GP, be_aggression_int_get_instance);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_5970, new_player, "BENewPlayerInt_GetInstance"),
    (0x0014_7f78, character, "BECharInt_GetInstance"),
    (0x0014_f250, option, "BEOptionInt_GetInstance"),
    (0x0015_4948, score, "BEScoreInt_GetInstance"),
    (0x0015_5a50, aggression, "BEAggressionInt_GetInstance"),
];

/// `EA_MemAllocNamed(size, name, flags, extra)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const NEW_PLAYER_CTOR: u32 = 0x0014_5930;
const OPTION_CTOR: u32 = 0x0014_f418;
const SCORE_CTOR: u32 = 0x0015_49a8;

/// Offsets below `gp` of the globals.
const NEW_PLAYER_GP: u32 = 0x1f30;
const CHARACTER_GP: u32 = 0x1f2c;
const OPTION_GP: u32 = 0x1ee4;
const SCORE_GP: u32 = 0x1ea8;
const AGGRESSION_GP: u32 = 0x1ea4;

/// The allocation labels.
const NEW_PLAYER_NAME: u64 = 0x0045_a1d8;
const CHARACTER_NAME: u64 = 0x0045_a280;
const OPTION_NAME: u64 = 0x0045_a6b0;
const SCORE_NAME: u64 = 0x0045_a858;
const AGGRESSION_NAME: u64 = 0x0045_a898;

const CHARACTER_VTABLE: u32 = 0x0045_ad68;
const OPTION_VTABLE: u32 = 0x0045_adc8;
const AGGRESSION_VTABLE: u32 = 0x0045_ac48;

const INTERFACE_SIZE: u64 = 0x10;
const SCORE_SIZE: u64 = 0x230;
/// Fields of every interface object.
const STATE: u32 = 0x8;
const VTABLE: u32 = 0xc;

fn allocate(c: &mut Cpu, size: u64, name: u64) -> R<u64> {
    let args = [(A0, size), (A1, name), (A2, 0), (A3, 0)];
    call(c, EA_MEM_ALLOC_NAMED, &args)
}

/// The pointer in `global`, after `create` has filled it if it was null. It is read again at the
/// end because an initialiser can replace it.
fn instance(c: &mut Cpu, global: u32, create: impl FnOnce(&mut Cpu) -> R<()>) -> R<u64> {
    let object = c.lw(global);
    if object == 0 {
        c.g[V0][0] = object;
        create(c)?;
    }
    Ok(c.lw(global))
}

fn be_new_player_int_get_instance(c: &mut Cpu, global: u32) -> R<u64> {
    instance(c, global, |c| {
        let object = allocate(c, INTERFACE_SIZE, NEW_PLAYER_NAME)?;
        let object = call(c, NEW_PLAYER_CTOR, &[(A0, object)])?;
        c.sw(global, object);
        Ok(())
    })
}

/// The first virtual method initialises the object, which is already published.
fn be_char_int_get_instance(c: &mut Cpu, global: u32) -> R<u64> {
    const INIT_SLOT: u32 = 0x10;
    instance(c, global, |c| {
        let object = allocate(c, INTERFACE_SIZE, CHARACTER_NAME)?;
        c.sw(global, object);
        let object = object as u32;
        let delta = c.lh(CHARACTER_VTABLE + INIT_SLOT) as u32;
        let init = c.lw(CHARACTER_VTABLE + INIT_SLOT + 4);
        c.sw(object.wrapping_add(VTABLE), CHARACTER_VTABLE as u64);
        c.sw(object.wrapping_add(STATE), 0);
        let this = sx(object.wrapping_add(delta));
        let args = [(A0, this), (A1, init), (V1, CHARACTER_VTABLE as u64)];
        call(c, init as u32, &args)?;
        Ok(())
    })
}

/// The object is published before its constructor runs.
fn be_option_int_get_instance(c: &mut Cpu, global: u32) -> R<u64> {
    instance(c, global, |c| {
        let object = allocate(c, INTERFACE_SIZE, OPTION_NAME)?;
        let at = object as u32;
        c.sw(at.wrapping_add(VTABLE), OPTION_VTABLE as u64);
        c.sw(global, object);
        c.sw(at.wrapping_add(STATE), 0);
        call(c, OPTION_CTOR, &[(A0, object), (V1, OPTION_VTABLE as u64)])?;
        Ok(())
    })
}

fn be_score_int_get_instance(c: &mut Cpu, global: u32) -> R<u64> {
    /// No new high score for either player, and no track index with one.
    const NEW_HIGH_SCORE: u32 = 0x10;
    const NEW_TRACK_INDEX: u32 = 0x18;
    const FIELDS: [(u32, u64); 5] = [
        (NEW_TRACK_INDEX + 4, u64::MAX),
        (STATE, 0),
        (NEW_HIGH_SCORE, 0),
        (NEW_HIGH_SCORE + 4, 0),
        (NEW_TRACK_INDEX, u64::MAX),
    ];
    instance(c, global, |c| {
        let object = allocate(c, SCORE_SIZE, SCORE_NAME)?;
        let object = call(c, SCORE_CTOR, &[(A0, object)])?;
        c.sw(global, object);
        let object = object as u32;
        for (field, value) in FIELDS {
            c.sw(object.wrapping_add(field), value);
        }
        Ok(())
    })
}

fn be_aggression_int_get_instance(c: &mut Cpu, global: u32) -> R<u64> {
    instance(c, global, |c| {
        let object = allocate(c, INTERFACE_SIZE, AGGRESSION_NAME)?;
        let at = object as u32;
        c.sw(at.wrapping_add(STATE), 0);
        c.sw(at.wrapping_add(VTABLE), AGGRESSION_VTABLE as u64);
        c.sw(global, object);
        Ok(())
    })
}

fn adapt(c: &mut Cpu, offset: u32, get: fn(&mut Cpu, u32) -> R<u64>) {
    let global = (c.g[GP][0] as u32).wrapping_sub(offset);
    answer(c, |c| get(c, global));
}

fn new_player(c: &mut Cpu) {
    adapt(c, NEW_PLAYER_GP, be_new_player_int_get_instance);
}

fn character(c: &mut Cpu) {
    adapt(c, CHARACTER_GP, be_char_int_get_instance);
}

fn option(c: &mut Cpu) {
    adapt(c, OPTION_GP, be_option_int_get_instance);
}

fn score(c: &mut Cpu) {
    adapt(c, SCORE_GP, be_score_int_get_instance);
}

fn aggression(c: &mut Cpu) {
    adapt(c, AGGRESSION_GP, be_aggression_int_get_instance);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, RA as CALLER};
    use crate::guest_calls::stack_token;

    /// The fakes run while this word holds `MAGIC`; the real bodies run otherwise.
    const GATE: u32 = DATA + 0x100;
    const MAGIC: u32 = 0x51e6_0145;
    const CALLS: u32 = DATA + 0x104;
    const EXPECTED: u32 = DATA + 0x108;
    /// The call that unwinds, or `NEVER`.
    const STOP_AT: u32 = DATA + 0x10c;
    const NEVER: u32 = u32::MAX;
    const GLOBAL_AT: u32 = DATA + 0x110;
    /// Set when the calls leave `v0` alone.
    const QUIET: u32 = DATA + 0x114;
    const ANSWERS: u32 = DATA + 0x120;
    const SEEN: u32 = DATA + 0x200;
    const RESULT: u32 = DATA + 0x300;
    const OBJECT: u32 = DATA + 0x1000;
    const UNWOUND: u32 = 0xdead_0000;

    /// Journal the arguments, the global and the object as the callee finds them, then replace the
    /// global.
    fn callee(c: &mut Cpu, target: u32) {
        let k = c.bus.read32(CALLS);
        c.bus.write32(CALLS, k + 1);
        let global = c.bus.read32(GLOBAL_AT);
        let object = c.bus.read32(ANSWERS);
        let seen = [
            target as u64,
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            stack_token(c.g[SP][0]),
            c.g[V0][0],
            c.g[V1][0],
            c.lw(global),
            c.lw(object.wrapping_add(STATE)),
            c.lw(object.wrapping_add(VTABLE)),
        ];
        for (i, v) in seen.into_iter().enumerate() {
            c.bus.write64(SEEN + 0x80 * k + 8 * i as u32, v);
        }
        c.bus.write32(global, 0x8765_4320 + k);
        if c.bus.read32(QUIET) == 0 {
            c.g[V0][0] = c.bus.read64(ANSWERS + 8 * k);
        }
        // No caller may count on an argument register after a call.
        c.g[A0][0] = 0x5a5a_5a5a_0bad_0000 | k as u64;
        c.pc = if k == c.bus.read32(STOP_AT) {
            UNWOUND | k
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $body:ident $address:literal;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                callee(c, $address)
            })*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 0x0031_7d70;
        fake_new_player_ctor s01 OVERRIDE_00145930 f_00145930__generated 0x0014_5930;
        fake_option_ctor s01 OVERRIDE_0014F418 f_0014f418__generated 0x0014_f418;
        fake_score_ctor s01 OVERRIDE_001549A8 f_001549a8__generated 0x0015_49a8;
    }

    fn journal(c: &mut Cpu) {
        let (calls, stop) = (c.bus.read32(CALLS), c.bus.read32(STOP_AT));
        let expected = c.bus.read32(EXPECTED);
        if stop < expected {
            assert_eq!((c.pc, calls), (UNWOUND | stop, stop + 1));
        } else {
            assert_eq!((c.pc, calls), (CALLER, expected));
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, stack_token(c.g[SP][0]));
    }

    /// Pointers the allocator and the constructor answer: an ordinary one, one with a dirty upper
    /// half, null, and those that put each field of the object on the global itself.
    fn pointers(global: u32) -> [u64; 9] {
        [
            OBJECT as u64,
            0x1234_5678_0000_0000 | OBJECT as u64 + 0x400,
            0,
            global as u64 - 0x8,
            global as u64 - 0xc,
            global as u64 - 0x10,
            global as u64 - 0x14,
            global as u64 - 0x18,
            global as u64 - 0x1c,
        ]
    }

    /// Existing objects, every pair of answers, calls without one, then each call unwinding. The
    /// initialiser is a fake function, or a word with the top bit set, where no code is.
    fn check(typed: GuestFn, entry: u32, offset: u32, calls: u32) {
        let setup = |c: &mut Cpu, seed: u32, existing: u32, stop: u32| {
            fakes::machine(c, seed, 0x5147, 0);
            arm(c);
            c.pc = entry;
            c.hooks.miss = callee;
            let global = GAME_GP - offset;
            c.bus.write32(GLOBAL_AT, global);
            c.bus.write32(global, existing);
            c.bus.write32(STOP_AT, stop);
            c.bus
                .write32(EXPECTED, if existing == 0 { calls } else { 0 });
            let answers = pointers(global);
            c.bus.write64(ANSWERS, answers[seed as usize % 9]);
            c.bus.write64(ANSWERS + 8, answers[seed as usize / 9 % 9]);
            for field in (0..0x20).step_by(4) {
                c.bus.write32(OBJECT + field, 0x0bad_0000 | field);
                c.bus.write32(OBJECT + 0x400 + field, 0x0dad_0000 | field);
            }
            let delta = if seed % 2 == 0 { -0x20i16 } else { 0x30 };
            c.bus.write16(CHARACTER_VTABLE + 0x10, delta as u16);
            let init = if seed % 3 == 2 { 0x8abc_0010 } else { FAKE };
            c.bus.write32(CHARACTER_VTABLE + 0x14, init);
        };
        let run = |seeds, setup: &dyn Fn(&mut Cpu, u32)| {
            fakes::boundary_mapped(typed, seeds, setup, fakes::kernel_map, &[]);
        };
        const EXISTING: [u32; 3] = [1, OBJECT, 0x8000_0000];
        run(3, &|c, seed| setup(c, seed, EXISTING[seed as usize], NEVER));
        run(81, &|c, seed| setup(c, seed, 0, NEVER));
        for stop in (0..calls).chain([NEVER]) {
            run(9, &|c, seed| setup(c, seed, 0, stop));
            run(6, &|c, seed| {
                setup(c, seed, 0, stop);
                c.bus.write32(QUIET, 1);
            });
        }
    }

    macro_rules! boundaries {
        ($($name:ident $address:literal $old:ident $typed:ident $offset:ident $calls:literal;)*) => {
            $(#[test]
            fn $name() {
                check(
                    |c| {
                        $typed(c);
                        journal(c)
                    },
                    $address,
                    $offset,
                    $calls,
                );
            })*
        };
    }

    boundaries! {
        be_new_player_int_get_instance_boundary
            0x0014_5970 f_00145970__generated new_player NEW_PLAYER_GP 2;
        be_char_int_get_instance_boundary
            0x0014_7f78 f_00147f78__generated character CHARACTER_GP 2;
        be_option_int_get_instance_boundary
            0x0014_f250 f_0014f250__generated option OPTION_GP 2;
        be_score_int_get_instance_boundary
            0x0015_4948 f_00154948__generated score SCORE_GP 2;
        be_aggression_int_get_instance_boundary
            0x0015_5a50 f_00155a50__generated aggression AGGRESSION_GP 1;
    }
}

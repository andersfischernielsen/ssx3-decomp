//! Autosave popup state over the live FE layouts.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const STATE_VTABLE: u32 = 8;
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const POPUP_ELAPSED: u32 = 0x48;
const ENGINE_STATE_MANAGER: u32 = 0x18;
const POPUP_VTABLE: u32 = 0x0046_b4a0;
const AUTOSAVE_FRAME_NAME: u32 = 0x0045_dc60;
const AUTOSAVE_SCREEN_NAME: u32 = 0x0045_dd10;
const STATE_CTOR: u32 = 0x0039_e2a0;
const STATE_DTOR: u32 = 0x0039_e390;
const STATE_UPDATE: u32 = 0x0039_e510;
const HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const FIND_FRAME: u32 = 0x0039_c778;
const PLAY_FRAME: u32 = 0x0039_c870;
const CLOSE_STATES: u32 = 0x0039_f190;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Keep whole-register results and only replace the ABI arguments this caller supplies.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 8);
    for (index, &value) in args.iter().enumerate() {
        c.g[A0 + index][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn autosave_popup_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, STATE_UPDATE, &[this])?;
    let elapsed = (c.lw(field(this, POPUP_ELAPSED)) as u32).wrapping_add(1);
    // Preserve the existing port's rate-scaled delay and one-shot equality.
    let delay = ssx3_game_base::tick::ticks_from_frames60(c, 240);
    c.sw(field(this, POPUP_ELAPSED), elapsed as u64);
    if sx(elapsed) == u64::from(delay) {
        let name = call(c, HASH, &[u64::from(AUTOSAVE_FRAME_NAME)])?;
        let screen = c.lw(field(this, STATE_SCREEN));
        let frame = call(c, FIND_FRAME, &[screen, name])?;
        if frame != 0xffff {
            let screen = c.lw(field(this, STATE_SCREEN));
            call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
        }
        let engine = c.lw(field(this, STATE_ENGINE));
        call(
            c,
            CLOSE_STATES,
            &[sx(field(engine, ENGINE_STATE_MANAGER)), 1],
        )?;
    }
    Ok(())
}

pub fn autosave_popup_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, 0])?;
    c.sw(field(this, STATE_VTABLE), u64::from(POPUP_VTABLE));
    Ok(this)
}

pub fn autosave_popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, STATE_VTABLE), u64::from(POPUP_VTABLE));
    call(c, STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn autosave_popup_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let name = call(c, HASH, &[u64::from(AUTOSAVE_SCREEN_NAME)])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    c.sw(field(this, POPUP_ELAPSED), 0);
    Ok(())
}

pub fn autosave_popup_transition_in() -> bool {
    true
}

fn update_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if autosave_popup_update(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = autosave_popup_ctor(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn dtor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let flags = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if autosave_popup_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn init_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if autosave_popup_init(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn transition_in_a(c: &mut Cpu) {
    abi::set_ret(c, u32::from(autosave_popup_transition_in()));
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_7cb8, update_a, "FEScreenAutosavePopup_Update"),
    (0x001d_e990, ctor_a, "FEScreenAutosavePopup_ctor_2"),
    (0x001d_e9c8, dtor_a, "FEScreenAutosavePopup_dtor"),
    (0x0018_7c50, init_a, "FEScreenAutosavePopup_Init"),
    (
        0x001d_e9f0,
        transition_in_a,
        "FEScreenAutosavePopup_TransitionIn",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, GP, T0, T1, T2, T3};
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f100;
    const MAGIC: u32 = 0x6e13_0001;
    const BASE: u32 = DATA + 0x200000;
    const SELF: u32 = BASE;
    const ENGINE: u32 = BASE + 0x100;
    const ENGINE2: u32 = BASE + 0x200;
    const SCREEN: u32 = BASE + 0x300;
    const SCREEN2: u32 = BASE + 0x400;
    const COUNT: u32 = BASE + 0x500;
    const UNWIND_AT: u32 = BASE + 0x504;
    const MODE: u32 = BASE + 0x508;
    const ANSWER: u32 = BASE + 0x510;
    const RESULT: u32 = BASE + 0x518;
    const DTOR_VTABLE: u32 = BASE + 0x520;
    const FIXTURE_GP: u32 = BASE + 0x6000;
    const JOURNAL: u32 = BASE + 0x10000;
    const RATE_ONLY: u32 = 0x800;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 5] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 1024);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x38;
        c.bus.write32(at, target);
        for (i, &value) in args.iter().enumerate() {
            if i < argc {
                c.bus.write64(at + 8 + i as u32 * 8, value);
            } else if i < 4 {
                c.g[A0 + i][0] = 0;
            }
        }
        if c.bus.read32(MODE) & RATE_ONLY != 0 {
            c.pc = c.g[RA][0] as u32;
        } else {
            fakes::fake_call(c, target);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(u64::from(target) ^ u64::from(n) << 32 ^ i as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $body:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        update,
        PREV_UPDATE,
        ee::s13::f_0039e510__generated,
        |c: &mut Cpu| {
            record(c, STATE_UPDATE, 1);
            if c.bus.read32(MODE) & 1 != 0 {
                c.bus.write32(SELF + POPUP_ELAPSED, 239);
            }
        }
    );
    fake!(
        hash,
        PREV_HASH,
        ee::s10::f_00317670__generated,
        |c: &mut Cpu| {
            record(c, HASH, 1);
            c.g[V0][0] = wide(1, 0x1234);
            c.bus.write32(SELF + STATE_SCREEN, SCREEN2);
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        }
    );
    fake!(
        find_frame,
        PREV_FIND_FRAME,
        ee::s13::f_0039c778__generated,
        |c: &mut Cpu| {
            record(c, FIND_FRAME, 2);
            c.g[V0][0] = c.bus.read64(ANSWER);
            c.bus.write32(SELF + STATE_SCREEN, SCREEN);
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        }
    );
    fake!(
        play_frame,
        PREV_PLAY_FRAME,
        ee::s13::f_0039c870__generated,
        |c: &mut Cpu| {
            record(c, PLAY_FRAME, 3);
            c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        }
    );
    fake!(
        close_states,
        PREV_CLOSE_STATES,
        ee::s13::f_0039f190__generated,
        |c: &mut Cpu| {
            record(c, CLOSE_STATES, 2);
        }
    );
    fake!(
        state_ctor,
        PREV_STATE_CTOR,
        ee::s13::f_0039e2a0__generated,
        |c: &mut Cpu| {
            let args = record(c, STATE_CTOR, 2);
            for offset in 0..0x4c {
                c.bus.write8(field(args[0], offset), 0xa5);
            }
        }
    );
    fake!(
        state_dtor,
        PREV_STATE_DTOR,
        ee::s13::f_0039e390__generated,
        |c: &mut Cpu| {
            let args = record(c, STATE_DTOR, 2);
            let table = c.bus.read32(field(args[0], STATE_VTABLE));
            c.bus.write32(DTOR_VTABLE, table);
        }
    );
    fake!(
        create_screen,
        PREV_CREATE_SCREEN,
        ee::s13::f_00397cc0__generated,
        |c: &mut Cpu| {
            record(c, CREATE_SCREEN, 4);
            c.g[V0][0] = c.bus.read64(ANSWER);
            c.bus.write32(SELF + POPUP_ELAPSED, 0xabcdef);
        }
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        let mut rng = difftest::Rng(u64::from(MAGIC ^ entry) ^ u64::from(seed) << 32);
        difftest::scramble(c, &mut rng);
        c.g[GP][0] = u64::from(FIXTURE_GP);
        c.hooks.miss = fakes::fake_call;
        c.hooks.jump_out = fakes::fake_jump_out;
        c.hooks.syscall = fakes::fake_syscall;
        c.pc = entry;
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!($slot)),
                    $fake,
                    &$previous,
                );
            };
        }
        hook!(ee::s13::OVERRIDE_0039E510, update, PREV_UPDATE);
        hook!(ee::s10::OVERRIDE_00317670, hash, PREV_HASH);
        hook!(ee::s13::OVERRIDE_0039C778, find_frame, PREV_FIND_FRAME);
        hook!(ee::s13::OVERRIDE_0039C870, play_frame, PREV_PLAY_FRAME);
        hook!(ee::s13::OVERRIDE_0039F190, close_states, PREV_CLOSE_STATES);
        hook!(ee::s13::OVERRIDE_0039E2A0, state_ctor, PREV_STATE_CTOR);
        hook!(ee::s13::OVERRIDE_0039E390, state_dtor, PREV_STATE_DTOR);
        hook!(
            ee::s13::OVERRIDE_00397CC0,
            create_screen,
            PREV_CREATE_SCREEN
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        c.bus.write32(SELF + STATE_SCREEN, SCREEN);
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed + 1, 0x1234);
        c.g[A2][0] = wide(seed + 2, 0x5678);
        c.g[A3][0] = wide(seed + 1, 0x9abc);
    }

    fn sometimes_unwind(c: &mut Cpu, seed: u32, calls: u32) {
        if seed % 5 == 4 {
            c.bus.write32(UNWIND_AT, seed / 5 % calls);
        }
    }

    fn save_result(c: &mut Cpu, body: GuestFn) {
        let ra = c.g[RA][0] as u32;
        body(c);
        if c.pc == ra {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! result_wrappers {
        ($old:ident, $new:ident, $generated:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                save_result(c, $generated);
            }
            fn $new(c: &mut Cpu) {
                save_result(c, $adapter);
            }
        };
    }

    // Counter wrap and either side of the equality, base-update mutations, missing/found
    // frames (including wide 0xffff), live screen/engine changes, and every call unwind.
    #[test]
    fn autosave_popup_update_boundary() {
        fakes::boundary(ee::s02::f_00187cb8__generated, update_a, 96, &|c, seed| {
            setup(c, seed, 0x0018_7cb8);
            let elapsed = [0, 238, 239, 240, u32::MAX, 0x7fff_ffff][seed as usize % 6];
            c.bus.write32(SELF + POPUP_ELAPSED, elapsed);
            c.bus.write32(MODE, seed / 6 % 2);
            let answer = match seed / 12 % 4 {
                0 => 0xffff,
                1 => 0x1234,
                2 => 0x1234_5678_0000_ffff,
                _ => u64::MAX,
            };
            c.bus.write64(ANSWER, answer);
            sometimes_unwind(c, seed, 5);
        });
    }

    result_wrappers!(old_ctor, new_ctor, ee::s04::f_001de990__generated, ctor_a);

    // Wide this/result, base fields overwritten before the derived vtable, and unwind.
    #[test]
    fn autosave_popup_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 24, &|c, seed| {
            setup(c, seed, 0x001d_e990);
            c.bus.write32(SELF + STATE_VTABLE, 0xfeed_beef);
            sometimes_unwind(c, seed, 1);
        });
    }

    // Full-width deletion flags, vtable visible to the base destructor, and unwind.
    #[test]
    fn autosave_popup_dtor_boundary() {
        fakes::boundary(ee::s04::f_001de9c8__generated, dtor_a, 24, &|c, seed| {
            setup(c, seed, 0x001d_e9c8);
            c.g[A1][0] = wide(seed + 1, [0, 1, 2, u32::MAX][seed as usize % 4]);
            c.bus.write32(SELF + STATE_VTABLE, 0xfeed_beef);
            sometimes_unwind(c, seed, 1);
        });
    }

    // Null, ordinary, wide and upper-only screens; the hash mutates the already-cached
    // engine. Creation changes the counter before it is cleared. Every call can unwind.
    #[test]
    fn autosave_popup_init_boundary() {
        fakes::boundary(ee::s02::f_00187c50__generated, init_a, 48, &|c, seed| {
            setup(c, seed, 0x0018_7c50);
            let answer = match seed % 4 {
                0 => 0,
                1 => u64::from(SCREEN),
                2 => wide(1, SCREEN),
                _ => 1u64 << 32,
            };
            c.bus.write64(ANSWER, answer);
            c.bus.write32(SELF + POPUP_ELAPSED, 0xfeed_beef);
            sometimes_unwind(c, seed, 3);
        });
    }

    result_wrappers!(
        old_transition_in,
        new_transition_in,
        ee::s04::f_001de9f0__generated,
        transition_in_a
    );

    #[test]
    fn autosave_popup_transition_in_boundary() {
        fakes::boundary_mapped(
            old_transition_in,
            new_transition_in,
            12,
            &|c, seed| setup(c, seed, 0x001d_e9f0),
            fakes::kernel_map,
            &[],
        );
    }

    // Keep the existing four-second delay at every configured rate, firing exactly once.
    #[test]
    fn autosave_popup_delay_follows_rate() {
        use ssx3_game_base::tick;

        for hz in [60u32, 120, 240] {
            let mut c = difftest::fresh();
            setup(&mut c, hz, 0x0018_7cb8);
            let app = BASE + 0x2000;
            c.bus.write32(tick::APPMAN_PTR, app);
            c.bus.write32(app + tick::APPMAN_RATE, hz);
            c.bus.write32(app + tick::APPMAN_STEP, tick::step_bits(hz));
            c.bus.write32(MODE, RATE_ONLY);
            c.bus.write64(ANSWER, 0x1234);
            let ticks = 4 * hz;
            for index in 1..=ticks + 1 {
                let before = c.bus.read32(COUNT);
                autosave_popup_update(&mut c, u64::from(SELF)).unwrap();
                let after = c.bus.read32(COUNT);
                assert_eq!(after - before, if index == ticks { 5 } else { 1 });
                assert_eq!(c.bus.read32(SELF + POPUP_ELAPSED), index);
            }
        }
    }
}

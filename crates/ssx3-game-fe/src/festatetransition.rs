//! Background and transition state lifecycle. Live UI objects retain their guest layout;
//! engines, hashes and screen handles are ordinary Rust locals. No guest frames or cycles.

use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

const STATE_VTABLE: u32 = 0x08;
const STATE_ID: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_FLAGS: u32 = 0x1c;
const TRANSITION_SCREEN_IN: u32 = 0x48;
const TRANSITION_SCREEN_OUT: u32 = 0x4c;
const TITLE_IDLE_TICKS: u32 = 0x48;
const SCREEN_FLAGS: u32 = 0x54;
const STATE_TRANSITION_PENDING: u32 = 0x08;
const SCREEN_TRANSITION_PENDING: u32 = 0x40;

const BACKGROUND_VTABLE: u32 = 0x0046_bc58;
const TRANSITION_VTABLE: u32 = 0x0046_bb88;
const TITLE_VTABLE: u32 = 0x0046_bab8;
const BACKGROUND_SCREEN_NAME: u64 = 0x0045_ffd8;
const TRANSITION_IN_SCREEN_NAME: u64 = 0x0045_ffe8;
const TRANSITION_OUT_SCREEN_NAME: u64 = 0x0045_fff8;
const TRANSITION_FINISHED_NAME: u64 = 0x004a_1360;
const TRANSITION_STARTED_NAME: u64 = 0x004a_17b8;

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const AUDIO_INSTANCE: u32 = 0x0028_b180;
const PLAY_FE_SOUND: u32 = 0x0029_4f78;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn word(c: &mut Cpu, object: u64, offset: u32) -> u32 {
    c.lw(field(object, offset)) as u32
}

fn store(c: &mut Cpu, object: u64, offset: u32, value: u32) {
    c.sw(field(object, offset), value as u64);
}

// These callers forward whole object registers and compare whole hash/handle answers. Keep
// that ABI at the bridge, rather than narrowing through gcall's 32-bit argument/result API.
fn call_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    debug_assert!(args.len() <= 4);
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

pub fn background_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = call_wide(c, STR_HASH, &[BACKGROUND_SCREEN_NAME])?;
    let screen = call_wide(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if screen != 0 {
        call_wide(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(())
}

pub fn transition_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = call_wide(c, STR_HASH, &[TRANSITION_IN_SCREEN_NAME])?;
    let screen = call_wide(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    // The second engine is read before publishing the first screen and before hashing again.
    let engine = c.lw(field(this, STATE_ENGINE));
    store(c, this, TRANSITION_SCREEN_IN, screen as u32);
    let hash = call_wide(c, STR_HASH, &[TRANSITION_OUT_SCREEN_NAME])?;
    let screen = call_wide(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    store(c, this, TRANSITION_SCREEN_OUT, screen as u32);
    Ok(())
}

pub fn transition_event(c: &mut Cpu, this: u64, screen: u64, id: u64) -> Result<u64, Unwound> {
    let finished = call_wide(c, STR_HASH, &[TRANSITION_FINISHED_NAME])?;
    let started = call_wide(c, STR_HASH, &[TRANSITION_STARTED_NAME])?;
    if id == finished {
        let flags = word(c, this, STATE_FLAGS);
        store(c, this, STATE_FLAGS, flags & !STATE_TRANSITION_PENDING);
        let flags = word(c, screen, SCREEN_FLAGS);
        store(c, screen, SCREEN_FLAGS, flags & !SCREEN_TRANSITION_PENDING);
    } else if id == started {
        let flags = word(c, this, STATE_FLAGS);
        store(c, this, STATE_FLAGS, flags | STATE_TRANSITION_PENDING);
        let flags = word(c, screen, SCREEN_FLAGS);
        store(c, screen, SCREEN_FLAGS, flags | SCREEN_TRANSITION_PENDING);
    }
    Ok(0)
}

pub fn transition_start_fade(c: &mut Cpu, this: u64, which: u64) -> Result<u64, Unwound> {
    let screen_field = match which {
        0 => TRANSITION_SCREEN_IN,
        1 => TRANSITION_SCREEN_OUT,
        _ => return Ok(0),
    };
    let screen = c.lw(field(this, screen_field));
    if screen != 0 {
        let flags = word(c, screen, SCREEN_FLAGS);
        store(c, screen, SCREEN_FLAGS, flags | SCREEN_TRANSITION_PENDING);
        // A screen's flags can alias the owning state's screen pointer.
        let screen = c.lw(field(this, screen_field));
        call_wide(c, PLAY_FRAME, &[screen, 0, 0])?;
        if which == 0 {
            let audio = call_wide(c, AUDIO_INSTANCE, &[])?;
            call_wide(c, PLAY_FE_SOUND, &[audio, 0x0f])?;
        }
    }
    Ok(0)
}

pub fn title_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call_wide(c, UI_STATE_CTOR, &[this, engine])?;
    store(c, this, TITLE_IDLE_TICKS, 0);
    store(c, this, STATE_VTABLE, TITLE_VTABLE);
    store(c, this, STATE_ID, 0);
    Ok(this)
}

pub fn background_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    store(c, this, STATE_VTABLE, BACKGROUND_VTABLE);
    call_wide(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn transition_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    store(c, this, STATE_VTABLE, TRANSITION_VTABLE);
    call_wide(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn background_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call_wide(c, UI_STATE_CTOR, &[this, engine])?;
    store(c, this, STATE_VTABLE, BACKGROUND_VTABLE);
    Ok(this)
}

pub fn transition_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call_wide(c, UI_STATE_CTOR, &[this, engine])?;
    store(c, this, TRANSITION_SCREEN_IN, 0);
    store(c, this, STATE_VTABLE, TRANSITION_VTABLE);
    store(c, this, TRANSITION_SCREEN_OUT, 0);
    Ok(this)
}

pub fn background_default_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    background_ctor(c, this, 0)
}

pub fn transition_default_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    // Unlike the engine-taking constructor, this overload does not clear either screen.
    call_wide(c, UI_STATE_CTOR, &[this, 0])?;
    store(c, this, STATE_VTABLE, TRANSITION_VTABLE);
    Ok(this)
}

fn background_init_a(c: &mut Cpu) {
    adapt(c, background_init_a_entry)
}

fn background_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    background_init(c, this)?;
    Ok(Out::VOID)
}

fn transition_init_a(c: &mut Cpu) {
    adapt(c, transition_init_a_entry)
}

fn transition_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    transition_init(c, this)?;
    Ok(Out::VOID)
}

fn transition_event_a(c: &mut Cpu) {
    adapt(c, transition_event_a_entry)
}

fn transition_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let screen = a.d(1);
    let id = a.d(2);
    Ok(Out::raw(transition_event(c, this, screen, id)?))
}

fn transition_start_fade_a(c: &mut Cpu) {
    adapt(c, transition_start_fade_a_entry)
}

fn transition_start_fade_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let which = a.d(1);
    Ok(Out::raw(transition_start_fade(c, this, which)?))
}

fn title_ctor_a(c: &mut Cpu) {
    adapt(c, title_ctor_a_entry)
}

fn title_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    Ok(Out::raw(title_ctor(c, this, engine)?))
}

fn background_dtor_a(c: &mut Cpu) {
    adapt(c, background_dtor_a_entry)
}

fn background_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    background_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

fn transition_dtor_a(c: &mut Cpu) {
    adapt(c, transition_dtor_a_entry)
}

fn transition_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    transition_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

fn background_ctor_a(c: &mut Cpu) {
    adapt(c, background_ctor_a_entry)
}

fn background_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    Ok(Out::raw(background_ctor(c, this, engine)?))
}

fn transition_ctor_a(c: &mut Cpu) {
    adapt(c, transition_ctor_a_entry)
}

fn transition_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    Ok(Out::raw(transition_ctor(c, this, engine)?))
}

fn background_default_ctor_a(c: &mut Cpu) {
    adapt(c, background_default_ctor_a_entry)
}

fn background_default_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(background_default_ctor(c, this)?))
}

fn transition_default_ctor_a(c: &mut Cpu) {
    adapt(c, transition_default_ctor_a_entry)
}

fn transition_default_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(transition_default_ctor(c, this)?))
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0019_4528, background_init_a, "cFEStateBackground_Init"),
    (0x0019_4588, transition_init_a, "cFEStateTransition_Init"),
    (0x0019_4600, transition_event_a, "cFEStateTransition_v16"),
    (
        0x0019_46a8,
        transition_start_fade_a,
        "cFEStateTransition_StartFade",
    ),
    (0x0019_4738, title_ctor_a, "cFEStateTitle_ctor"),
    (0x001d_e5c8, background_dtor_a, "cFEStateBackground_dtor"),
    (0x001d_e668, transition_dtor_a, "cFEStateTransition_dtor"),
    (0x001d_e590, background_ctor_a, "cFEStateBackground_ctor_3"),
    (0x001d_e628, transition_ctor_a, "cFEStateTransition_ctor_3"),
    (
        0x001d_e558,
        background_default_ctor_a,
        "cFEStateBackground_ctor_2",
    ),
    (
        0x001d_e5f0,
        transition_default_ctor_a,
        "cFEStateTransition_ctor_2",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x3f014;
    const MAGIC: u32 = 0x6e11_0006;
    const OBJECT: u32 = DATA + 0x24420;
    const ENGINE: u32 = DATA + 0x24800;
    const ENGINE_AFTER_HASH: u32 = DATA + 0x24900;
    const ENGINE_AFTER_CREATE: u32 = DATA + 0x24a00;
    const SCREEN_IN: u32 = DATA + 0x24c00;
    const SCREEN_OUT: u32 = DATA + 0x24d00;
    const AUDIO: u32 = DATA + 0x24e00;

    const ENTRY: u32 = DATA + 0x26000;
    const HASH_COUNT: u32 = DATA + 0x26004;
    const CREATE_COUNT: u32 = DATA + 0x26008;
    const PLAY_COUNT: u32 = DATA + 0x2600c;
    const HASH_SCRIPT: u32 = DATA + 0x26010;
    const CREATE_SCRIPT: u32 = DATA + 0x26020;
    const AUDIO_SCRIPT: u32 = DATA + 0x26030;
    const EVENT_SCREEN: u32 = DATA + 0x26038;
    const HASH_ARGS: u32 = DATA + 0x26100;
    const HASH_OBSERVATIONS: u32 = DATA + 0x26120;
    const CREATE_ARGS: u32 = DATA + 0x26200;
    const PLAY_ARGS: u32 = DATA + 0x26300;
    const AUDIO_ARGS: u32 = DATA + 0x26400;
    const CTOR_ARGS: u32 = DATA + 0x26500;
    const DTOR_ARGS: u32 = DATA + 0x26600;
    const RESULT: u32 = DATA + 0x27000;

    fn record(c: &mut Cpu, at: u32, regs: &[usize]) {
        for (i, &reg) in regs.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, c.g[reg][0]);
        }
    }

    fn clobber(c: &mut Cpu, salt: u32) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = 0xdec0_0000_0000_0000 | ((salt as u64) << 8) | i as u64;
        }
        for i in 12..16 {
            c.f[i] = 0x3e00_0000 ^ salt.wrapping_mul(0x101) ^ i as u32;
        }
    }

    macro_rules! gated {
        ($fake:ident, $generated:path, $body:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                ($body)(c);
            }
        };
    }

    gated!(
        fake_hash,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let n = c.bus.read32(HASH_COUNT);
            assert!(n < 2);
            record(c, HASH_ARGS + n * 8, &[A0]);
            c.bus.write32(HASH_COUNT, n + 1);
            let engine = c.bus.read32(OBJECT + STATE_ENGINE);
            c.bus.write32(HASH_OBSERVATIONS + n * 8, engine);
            let screen = c.bus.read32(OBJECT + TRANSITION_SCREEN_IN);
            c.bus.write32(HASH_OBSERVATIONS + n * 8 + 4, screen);
            c.bus.write32(
                OBJECT + STATE_ENGINE,
                if n == 0 { ENGINE_AFTER_HASH } else { ENGINE },
            );
            if c.bus.read32(ENTRY) == 0x0019_4600 {
                let screen = c.bus.read32(EVENT_SCREEN);
                let flags = c.bus.read32(OBJECT + STATE_FLAGS);
                c.bus.write32(OBJECT + STATE_FLAGS, flags ^ (0x4108 << n));
                let flags = c.bus.read32(screen.wrapping_add(SCREEN_FLAGS));
                c.bus
                    .write32(screen.wrapping_add(SCREEN_FLAGS), flags ^ (0x8040 << n));
            }
            let answer = c.bus.read64(HASH_SCRIPT + n * 8);
            fakes::fake_call(c, STR_HASH);
            clobber(c, STR_HASH + n);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_create,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let n = c.bus.read32(CREATE_COUNT);
            assert!(n < 2);
            record(c, CREATE_ARGS + n * 32, &[A0, A1, A2, A3]);
            c.bus.write32(CREATE_COUNT, n + 1);
            c.bus.write32(OBJECT + STATE_ENGINE, ENGINE_AFTER_CREATE);
            if n == 1 {
                c.bus.write32(OBJECT + TRANSITION_SCREEN_IN, 0xface_cafe);
            }
            let answer = c.bus.read64(CREATE_SCRIPT + n * 8);
            fakes::fake_call(c, CREATE_SCREEN);
            clobber(c, CREATE_SCREEN + n);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_play,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let n = c.bus.read32(PLAY_COUNT);
            assert_eq!(n, 0);
            record(c, PLAY_ARGS, &[A0, A1, A2]);
            c.bus.write32(PLAY_COUNT, n + 1);
            c.bus.write32(OBJECT + TRANSITION_SCREEN_IN, SCREEN_OUT);
            fakes::fake_call(c, PLAY_FRAME);
            clobber(c, PLAY_FRAME);
        }
    );

    gated!(
        fake_audio_instance,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let answer = c.bus.read64(AUDIO_SCRIPT);
            fakes::fake_call(c, AUDIO_INSTANCE);
            clobber(c, AUDIO_INSTANCE);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_audio,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, AUDIO_ARGS, &[A0, A1]);
            fakes::fake_call(c, PLAY_FE_SOUND);
            clobber(c, PLAY_FE_SOUND);
        }
    );

    gated!(
        fake_ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, CTOR_ARGS, &[A0, A1]);
            let this = c.g[A0][0] as u32;
            c.bus
                .write32(this.wrapping_add(STATE_ENGINE), c.g[A1][0] as u32);
            c.bus.write32(this.wrapping_add(STATE_VTABLE), 0x0049_46c8);
            c.bus.write32(this.wrapping_add(STATE_ID), 0x1234_5678);
            fakes::fake_call(c, UI_STATE_CTOR);
            clobber(c, UI_STATE_CTOR);
            c.g[V0][0] = 0xbadc_0ffe_0082_4f00;
        }
    );

    gated!(
        fake_dtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, DTOR_ARGS, &[A0, A1]);
            let this = c.g[A0][0] as u32;
            let vtable = c.bus.read32(this.wrapping_add(STATE_VTABLE));
            c.bus.write32(DTOR_ARGS + 16, vtable);
            c.bus.write32(this.wrapping_add(STATE_VTABLE), 0x0049_4cc0);
            fakes::fake_call(c, UI_STATE_DTOR);
            clobber(c, UI_STATE_DTOR);
        }
    );

    fn arm(c: &mut Cpu) {
        macro_rules! install {
            ($slot:path, $fake:ident) => {
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            };
        }
        install!(ssx3_ee::s10::OVERRIDE_00317670, fake_hash);
        install!(ssx3_ee::s13::OVERRIDE_00397CC0, fake_create);
        install!(ssx3_ee::s13::OVERRIDE_0039C870, fake_play);
        install!(ssx3_ee::s07::OVERRIDE_0028B180, fake_audio_instance);
        install!(ssx3_ee::s08::OVERRIDE_00294F78, fake_audio);
        install!(ssx3_ee::s13::OVERRIDE_0039E2A0, fake_ctor);
        install!(ssx3_ee::s13::OVERRIDE_0039E390, fake_dtor);
        c.bus.write32(GATE, MAGIC);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x6e11_0006_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        for at in (0x26000..0x27010).step_by(4) {
            c.bus.write32(DATA + at, 0);
        }
        for object in [OBJECT, SCREEN_IN, SCREEN_OUT] {
            for offset in (0..0x80).step_by(4) {
                c.bus.write32(object + offset, r.next_u32());
            }
        }
        c.bus.write32(ENTRY, entry);
        c.bus.write32(OBJECT + STATE_ENGINE, ENGINE);
        c.bus.write64(HASH_SCRIPT, 0x1234_5678);
        c.bus.write64(HASH_SCRIPT + 8, 0xfedc_ba98_7654_3210);
        c.bus.write64(CREATE_SCRIPT, SCREEN_IN as u64);
        c.bus.write64(CREATE_SCRIPT + 8, SCREEN_OUT as u64);
        c.bus.write64(
            AUDIO_SCRIPT,
            if seed % 2 == 0 {
                AUDIO as u64
            } else {
                0xa0d1_0000_0000_0000 | AUDIO as u64
            },
        );
        c.g[A0][0] = match seed % 4 {
            0 => OBJECT as u64,
            1 => 0x1_0000_0000 | OBJECT as u64,
            2 => 0xdead_beef_0000_0000 | OBJECT as u64,
            _ => 0xffff_ffff_0000_0000 | OBJECT as u64,
        };
        c.g[A1][0] = match seed % 5 {
            0 => 0,
            1 => ENGINE as u64,
            2 => 0x1234_5678_0000_0000 | ENGINE as u64,
            3 => u64::MAX,
            _ => 0x1_0000_0000,
        };
        // No callee here consumes t0-t3 or f12-f15. They deliberately start nonzero and the
        // fakes clobber them; the ordinary call journal still compares exact f12/f13 bits.
        for i in 12..16 {
            c.f[i] = r.next_u32();
        }
    }

    fn background_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        let answer = match seed % 5 {
            0 => 0,
            1 => SCREEN_IN as u64,
            2 => 0x1_0000_0000,
            3 => 0x1234_abcd_0000_0000 | SCREEN_IN as u64,
            _ => sx(0x8000_0000 | SCREEN_IN),
        };
        c.bus.write64(CREATE_SCRIPT, answer);
    }

    fn transition_setup(c: &mut Cpu, seed: u32, entry: u32) {
        background_setup(c, seed, entry);
        c.bus.write64(
            CREATE_SCRIPT + 8,
            if seed % 3 == 0 {
                0
            } else {
                0x1234_0000_0000_0000 | SCREEN_OUT as u64
            },
        );
    }

    fn event_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        let finished = match (seed / 5) % 5 {
            0 => 0,
            1 => 0x8000_0005,
            2 => sx(0x8000_0005),
            3 => 0x1_0000_0005,
            _ => 0xdead_beef_0000_0005,
        };
        let started = if seed % 13 == 0 {
            finished
        } else {
            finished ^ 0x100
        };
        let id = match seed % 5 {
            0 => finished,
            1 => started,
            2 => finished ^ 0x200,
            3 => finished ^ 0x1_0000_0000,
            _ => started ^ 0x1_0000_0000,
        };
        let screen = if (seed / 5) % 2 == 0 {
            SCREEN_IN
        } else {
            OBJECT + STATE_FLAGS - SCREEN_FLAGS
        };
        c.bus.write64(HASH_SCRIPT, finished);
        c.bus.write64(HASH_SCRIPT + 8, started);
        c.bus.write32(EVENT_SCREEN, screen);
        c.g[A1][0] = 0x1111_2222_0000_0000 | screen as u64;
        c.g[A2][0] = id;
    }

    fn fade_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.bus.write32(OBJECT + TRANSITION_SCREEN_IN, SCREEN_IN);
        c.bus.write32(OBJECT + TRANSITION_SCREEN_OUT, SCREEN_OUT);
        c.g[A1][0] = match seed % 12 {
            0 => {
                c.bus.write32(OBJECT + TRANSITION_SCREEN_IN, 0);
                0
            }
            1 | 10 => 0,
            2 => {
                c.bus.write32(OBJECT + TRANSITION_SCREEN_OUT, 0);
                1
            }
            3 | 11 => 1,
            4 => 2,
            5 => u64::MAX,
            6 => 0x1_0000_0000,
            7 => 0x1_0000_0001,
            8 => {
                c.bus.write32(
                    OBJECT + TRANSITION_SCREEN_IN,
                    OBJECT + TRANSITION_SCREEN_IN - SCREEN_FLAGS,
                );
                0
            }
            _ => {
                c.bus.write32(
                    OBJECT + TRANSITION_SCREEN_OUT,
                    OBJECT + TRANSITION_SCREEN_OUT - SCREEN_FLAGS,
                );
                1
            }
        };
        if seed % 12 == 10 {
            c.bus
                .write32(OBJECT + TRANSITION_SCREEN_IN, 0x8000_0000 | SCREEN_IN);
        }
        if seed % 12 == 11 {
            c.bus
                .write32(SCREEN_OUT + SCREEN_FLAGS, SCREEN_TRANSITION_PENDING);
        }
    }

    macro_rules! boundary {
        ($test:ident, $old:path, $new:ident, $entry:literal, $seeds:literal, $setup:ident, $value:literal) => {
            #[test]
            fn $test() {
                fn native(c: &mut Cpu) {
                    $new(c);
                    if $value {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fakes::boundary(native, $seeds, &|c, seed| {
                    $setup(c, seed, $entry);
                });
            }
        };
    }

    // Missing/present screens, whole-register non-null results, engine mutation during the
    // hash, and volatile register/FPU clobbers. Every real callee has a gated fake.
    boundary!(
        background_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        background_init_a,
        0x00194528,
        40,
        background_setup,
        false
    );

    // Both screens are created even when either is null. The first is published before the
    // second hash; its callback mutation is not overwritten. Engine reads straddle calls.
    boundary!(
        transition_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        transition_init_a,
        0x00194588,
        40,
        transition_setup,
        false
    );

    // Finished/started/neither, coincident hashes (finished wins), mismatched high words,
    // wide matching hashes, callback flag changes, and aliased state/screen flag words.
    boundary!(
        transition_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        transition_event_a,
        0x00194600,
        100,
        event_setup,
        true
    );

    // Both fade directions, missing screens, invalid ids including high-word-only 0/1,
    // already-set flags, signed screen pointers and flags aliasing the screen-pointer word.
    // Direction zero alone calls audio; its wide singleton is journaled by the audio fake.
    boundary!(
        transition_start_fade_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        transition_start_fade_a,
        0x001946a8,
        60,
        fade_setup,
        true
    );

    // Constructors forward the engine and return the original whole this register rather than
    // the base constructor's deliberately different result. Preexisting fields are nonzero.
    boundary!(
        title_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        title_ctor_a,
        0x00194738,
        40,
        setup,
        true
    );

    // Each destructor publishes its own vtable before forwarding wide this/flags; the base's
    // subsequent vtable write is retained. The wrapper does not invent a void return value.
    boundary!(
        background_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        background_dtor_a,
        0x001de5c8,
        40,
        setup,
        false
    );
    boundary!(
        transition_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        transition_dtor_a,
        0x001de668,
        40,
        setup,
        false
    );

    boundary!(
        background_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        background_ctor_a,
        0x001de590,
        40,
        setup,
        true
    );
    boundary!(
        transition_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        transition_ctor_a,
        0x001de628,
        40,
        setup,
        true
    );

    // These overloads replace even a nonzero incoming engine with zero. In particular the
    // default transition overload leaves the screen words unchanged (unlike ctor_3).
    boundary!(
        background_default_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        background_default_ctor_a,
        0x001de558,
        40,
        setup,
        true
    );
    boundary!(
        transition_default_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        transition_default_ctor_a,
        0x001de5f0,
        40,
        setup,
        true
    );
}

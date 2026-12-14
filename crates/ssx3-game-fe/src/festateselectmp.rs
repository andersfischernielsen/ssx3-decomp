//! Multiplayer selection screens, with the shared UI object layout kept for legacy readers.
//! Native locals replace the old frames, saved registers and cycle accounting.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const STATE_VTABLE: u32 = 8;
const STATE_ID: u32 = 0x0c;
const WIDGET_ACTION: u32 = 0x18;
const WIDGET_HASH: u32 = 0x38;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATE_STACK: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const CUSTOM_CREATE_STATE_SLOT: u32 = 0x20;
const CUSTOM_BACK_STATE_SLOT: u32 = 0x28;
const MULTIPLAYER_SCREEN_NAME: u32 = 0x0046_13b8;
const FIRST_PLAYER_WIDGET_NAME: u32 = 0x004a_14f8;
const SECOND_PLAYER_WIDGET_NAME: u32 = 0x004a_1500;
const MP_CIRCUIT_VTABLE: u32 = 0x0046_9178;
const MP_CIRCUIT_STATE_ID: u32 = 0x17;

const STR_HASH: u32 = 0x0031_7670;
const ADD_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const SWITCH_STATE: u32 = 0x0039_f400;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;

// These callers forward whole registers, and test callee answers for null before narrowing
// their guest addresses. In particular a nonzero high half must not become a null pointer.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Create the multiplayer screen and start its initial frame when creation succeeds.
pub fn fe_screen_sel_multi_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw((this as u32).wrapping_add(STATE_ENGINE));
    let hash = gcall_wide(c, STR_HASH, &[MULTIPLAYER_SCREEN_NAME as u64])?;
    let screen = gcall_wide(c, ADD_SCREEN, &[engine, this, hash, 0])?;
    c.sw((this as u32).wrapping_add(STATE_SCREEN), screen);
    if screen != 0 {
        gcall_wide(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(())
}

/// Assign the first two player widgets their zero-based action ids.
pub fn fe_screen_sel_multi_on_widget_created(c: &mut Cpu, item: u32) -> Flow {
    let id = c.lw(item.wrapping_add(WIDGET_HASH));
    if id == gcall_wide(c, STR_HASH, &[FIRST_PLAYER_WIDGET_NAME as u64])? {
        c.sw(item.wrapping_add(WIDGET_ACTION), 0);
    } else {
        let id = c.lw(item.wrapping_add(WIDGET_HASH));
        if id == gcall_wide(c, STR_HASH, &[SECOND_PLAYER_WIDGET_NAME as u64])? {
            c.sw(item.wrapping_add(WIDGET_ACTION), 1);
        }
    }
    Ok(())
}

/// Route select/back actions through the engine's custom state factory.
pub fn fescreen_sel_multi_on_widget_action(
    c: &mut Cpu,
    this: u64,
    item: u64,
    message: u64,
) -> Flow {
    if item == 0 {
        return Ok(());
    }
    let slot = match message {
        5 => CUSTOM_CREATE_STATE_SLOT,
        6 => CUSTOM_BACK_STATE_SLOT,
        _ => return Ok(()),
    };
    let engine = c.lw((this as u32).wrapping_add(STATE_ENGINE)) as u32;
    let action = c.lw((item as u32).wrapping_add(WIDGET_ACTION));
    let custom = c.lw(engine.wrapping_add(ENGINE_CUSTOM));
    let table = c.lw((custom as u32).wrapping_add(CUSTOM_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let adjusted = sx((custom as u32).wrapping_add(delta));
    let state = gcall_wide(c, target, &[adjusted, this, action, custom])?;
    if state != 0 {
        // The custom factory can replace the state's engine while choosing its next state.
        let engine = c.lw((this as u32).wrapping_add(STATE_ENGINE)) as u32;
        gcall_wide(
            c,
            SWITCH_STATE,
            &[sx(engine.wrapping_add(ENGINE_STATE_STACK)), state],
        )?;
    }
    Ok(())
}

/// Construct the common UI state, then install the multiplayer circuit's type and methods.
pub fn fe_state_mp_circuit_ctor(c: &mut Cpu, this: u64, owner: u64) -> Result<u64, Unwound> {
    gcall_wide(c, UI_STATE_CTOR, &[this, owner])?;
    c.sw(
        (this as u32).wrapping_add(STATE_ID),
        MP_CIRCUIT_STATE_ID as u64,
    );
    c.sw(
        (this as u32).wrapping_add(STATE_VTABLE),
        MP_CIRCUIT_VTABLE as u64,
    );
    Ok(this)
}

fn fe_screen_sel_multi_init_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if fe_screen_sel_multi_init(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fe_screen_sel_multi_on_widget_created_a(c: &mut Cpu) {
    let item = abi::arg(c, 1);
    let ra = c.g[RA][0];
    if fe_screen_sel_multi_on_widget_created(c, item).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fescreen_sel_multi_on_widget_action_a(c: &mut Cpu) {
    let (this, item, message) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if fescreen_sel_multi_on_widget_action(c, this, item, message).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fe_state_mp_circuit_ctor_a(c: &mut Cpu) {
    let (this, owner) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = fe_state_mp_circuit_ctor(c, this, owner) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_3090,
        fe_screen_sel_multi_init_a,
        "FEScreenSelMulti_Init",
    ),
    (
        0x001a_30f8,
        fe_screen_sel_multi_on_widget_created_a,
        "FEScreenSelMulti_OnWidgetCreated",
    ),
    (
        0x001a_3160,
        fescreen_sel_multi_on_widget_action_a,
        "FEScreenSelMulti_OnWidgetAction",
    ),
    (
        0x001a_3218,
        fe_state_mp_circuit_ctor_a,
        "cFEStateMPCircuit_ctor",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::DATA;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f010;
    const MAGIC: u32 = 0x6e11_0005;
    const STATE: u32 = DATA + 0x20000;
    const ENGINE: u32 = DATA + 0x20400;
    const OTHER_ENGINE: u32 = DATA + 0x20800;
    const CUSTOM: u32 = DATA + 0x20c00;
    const VTABLE: u32 = DATA + 0x21000;
    const ITEM: u32 = DATA + 0x21400;
    const SCREEN: u32 = DATA + 0x21800;
    const COUNT: u32 = DATA + 0x21c00;
    const HASH_ANSWER: u32 = COUNT + 0x20;
    const SCREEN_ANSWER: u32 = COUNT + 0x28;
    const SECOND_HASH_ANSWER: u32 = COUNT + 0x30;
    const NEXT_WIDGET_HASH: u32 = COUNT + 0x38;
    const FINAL_WIDGET_HASH: u32 = COUNT + 0x3c;
    const STATE_ANSWER: u32 = COUNT + 0x40;
    const JOURNAL: u32 = DATA + 0x22000;
    const FE_CUSTOM_VTABLE: u32 = 0x0046_d810;
    const CREATE_STATE: u32 = 0x001a_0830;
    const BACK_STATE: u32 = 0x001a_16c0;
    const RESULT: u32 = DATA + 0x23ff0;

    macro_rules! gated {
        ($name:ident, $old:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $old);
                }
                $body
            }
        };
    }

    fn record(c: &mut Cpu, target: u32, args: &[usize]) {
        let n = c.bus.read32(COUNT);
        assert!(n < 16);
        let row = JOURNAL + n * 0x60;
        c.bus.write32(row, target);
        for (i, &reg) in args.iter().enumerate() {
            c.bus.write64(row + 8 + i as u32 * 8, c.g[reg][0]);
        }
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, target);
    }

    fn clobber(c: &mut Cpu) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = 0x7654_3210_8000_0100 + i as u64;
        }
        c.f[12] = 0x3f80_0000;
        c.f[13] = 0xbf80_0000;
        c.f[14] = 0x4000_0000;
        c.f[15] = 0xc000_0000;
    }

    gated!(fake_hash, ssx3_ee::s10::f_00317670__generated, |c| {
        let name = c.g[A0][0] as u32;
        let answer = c.bus.read64(if name == SECOND_PLAYER_WIDGET_NAME {
            SECOND_HASH_ANSWER
        } else {
            HASH_ANSWER
        });
        record(c, STR_HASH, &[A0]);
        if name == MULTIPLAYER_SCREEN_NAME {
            c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
        } else {
            assert!(name == FIRST_PLAYER_WIDGET_NAME || name == SECOND_PLAYER_WIDGET_NAME);
            let hash = c.bus.read32(if name == FIRST_PLAYER_WIDGET_NAME {
                NEXT_WIDGET_HASH
            } else {
                FINAL_WIDGET_HASH
            });
            c.bus.write32(ITEM + WIDGET_HASH, hash);
        }
        clobber(c);
        c.g[V0][0] = answer;
    });

    gated!(fake_add_screen, ssx3_ee::s13::f_00397cc0__generated, |c| {
        let answer = c.bus.read64(SCREEN_ANSWER);
        record(c, ADD_SCREEN, &[A0, A1, A2, A3]);
        c.bus.write32(STATE + STATE_SCREEN, 0xfeed_1234);
        clobber(c);
        c.g[V0][0] = answer;
    });

    gated!(fake_play_frame, ssx3_ee::s13::f_0039c870__generated, |c| {
        record(c, PLAY_FRAME, &[A0, A1, A2]);
        clobber(c);
    });

    fn custom_state(c: &mut Cpu, target: u32) {
        let answer = c.bus.read64(STATE_ANSWER);
        // Both actual FEUICustom methods consume this, the current UI state and the action.
        record(c, target, &[A0, A1, A2]);
        c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
        c.bus.write32(ITEM + WIDGET_ACTION, 0x1234_abcd);
        clobber(c);
        c.g[V0][0] = answer;
    }

    gated!(
        fake_create_state,
        ssx3_ee::s03::f_001a0830__generated,
        |c| {
            custom_state(c, CREATE_STATE);
        }
    );

    gated!(fake_back_state, ssx3_ee::s03::f_001a16c0__generated, |c| {
        custom_state(c, BACK_STATE);
    });

    gated!(
        fake_switch_state,
        ssx3_ee::s13::f_0039f400__generated,
        |c| {
            let stack = c.g[A0][0] as u32;
            let next = c.g[A1][0];
            record(c, SWITCH_STATE, &[A0, A1]);
            c.bus.write64(stack, next);
            clobber(c);
        }
    );

    gated!(
        fake_ui_state_ctor,
        ssx3_ee::s13::f_0039e2a0__generated,
        |c| {
            let this = c.g[A0][0] as u32;
            let owner = c.g[A1][0];
            record(c, UI_STATE_CTOR, &[A0, A1]);
            c.bus.write32(this, this);
            c.bus.write32(this + 4, this);
            c.bus.write32(this + STATE_VTABLE, 0xfeed_1234);
            c.bus.write32(this + STATE_ID, 0xdead_5678);
            c.bus.write32(this + STATE_ENGINE, owner as u32);
            c.bus.write32(this + STATE_SCREEN, 0);
            clobber(c);
            c.g[V0][0] = 0x1234_5678_dead_beef;
        }
    );

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
            fake_hash,
            prev_cell(fake_hash),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397CC0),
            fake_add_screen,
            prev_cell(fake_add_screen),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
            fake_play_frame,
            prev_cell(fake_play_frame),
        );
        hook(
            addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A0830),
            fake_create_state,
            prev_cell(fake_create_state),
        );
        hook(
            addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A16C0),
            fake_back_state,
            prev_cell(fake_back_state),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F400),
            fake_switch_state,
            prev_cell(fake_switch_state),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E2A0),
            fake_ui_state_ctor,
            prev_cell(fake_ui_state_ctor),
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
    }

    fn wide_pointer(seed: u32, ptr: u32) -> u64 {
        match seed % 3 {
            0 => sx(ptr),
            1 => 0x1234_5678_0000_0000 | ptr as u64,
            _ => 0xffff_ffff_0000_0000 | ptr as u64,
        }
    }

    // Both creation outcomes, whole-register hash/screen answers and self pointers. The hash
    // fake repoints the engine, which must already have been latched. The add fake overwrites
    // the screen field before the caller stores its answer. All consumed arguments are journaled
    // at full width; none of these interfaces consumes t0-t3 or f14-f15.
    #[test]
    fn fe_screen_sel_multi_init_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a3090__generated,
            fe_screen_sel_multi_init_a,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6e11_0005_001a_3090, 0);
                c.pc = 0x001a_3090;
                arm(c);
                c.g[A0][0] = wide_pointer(seed, STATE);
                c.bus.write32(STATE + STATE_ENGINE, ENGINE);
                c.bus.write32(STATE + STATE_SCREEN, r.next_u32());
                c.bus.write64(
                    HASH_ANSWER,
                    wide_pointer(seed / 3, 0x8000_0000 | r.next_u32()),
                );
                let screen = match seed % 4 {
                    0 => 0,
                    1 => SCREEN as u64,
                    2 => wide_pointer(seed, SCREEN),
                    _ => 0x1234_5678_0000_0000,
                };
                c.bus.write64(SCREEN_ANSWER, screen);
            },
        );
    }

    // First match, second match and neither, including signed hashes and noncanonical high
    // halves of both hash answers. Each hash call changes the widget id, so the first comparison
    // must use the old id and the second must reload it before (not after) its hash call.
    #[test]
    fn fe_screen_sel_multi_on_widget_created_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a30f8__generated,
            fe_screen_sel_multi_on_widget_created_a,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6e11_0005_001a_30f8, 0);
                c.pc = 0x001a_30f8;
                arm(c);
                c.g[A0][0] = wide_pointer(seed, STATE);
                c.g[A1][0] = wide_pointer(seed / 3, ITEM);
                let first = match (seed / 8) % 4 {
                    0 => r.next_u32(),
                    1 => 0,
                    2 => u32::MAX,
                    _ => 0x8000_0000,
                };
                let second = first ^ 0x7fff_ffff;
                let neither = first ^ 0x1234_5678;
                let (initial, next, first_answer, second_answer) = match seed % 8 {
                    0 => (first, neither, sx(first), sx(second)),
                    1 => (neither, second, sx(first), sx(second)),
                    2 => (neither, neither, sx(first), sx(second)),
                    3 => (
                        first,
                        second,
                        0x1234_5678_0000_0000 | first as u64,
                        0x1234_5678_0000_0000 | second as u64,
                    ),
                    4 => (first, second, sx(first), sx(second)),
                    5 => (neither, second, sx(second), sx(second)),
                    6 => (second, neither, sx(first), sx(second)),
                    _ => (
                        neither,
                        second,
                        sx(first),
                        0x1234_5678_0000_0000 | second as u64,
                    ),
                };
                c.bus.write32(ITEM + WIDGET_HASH, initial);
                c.bus.write32(ITEM + WIDGET_ACTION, r.next_u32() | 0x100);
                c.bus.write32(NEXT_WIDGET_HASH, next);
                c.bus.write32(FINAL_WIDGET_HASH, first);
                c.bus.write64(HASH_ANSWER, first_answer);
                c.bus.write64(SECOND_HASH_ANSWER, second_answer);
            },
        );
    }

    // Null and nonzero-with-zero-low-word widgets, unhandled messages (including noncanonical
    // high halves of 5/6), and both action slots returning null, canonical and wide pointers.
    // Use the real FEUICustom slot implementations, with signed this deltas in a copied table.
    // The callbacks repoint the engine and clobber volatile arguments: SwitchState must reload
    // the engine and forward the whole returned state, not the action or a cached engine.
    #[test]
    fn fescreen_sel_multi_on_widget_action_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a3160__generated,
            fescreen_sel_multi_on_widget_action_a,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6e11_0005_001a_3160, 0);
                crate::difftest::elf_image(c);
                c.pc = 0x001a_3160;
                arm(c);
                assert_eq!(
                    c.bus
                        .read32(FE_CUSTOM_VTABLE + CUSTOM_CREATE_STATE_SLOT + 4),
                    CREATE_STATE
                );
                assert_eq!(
                    c.bus.read32(FE_CUSTOM_VTABLE + CUSTOM_BACK_STATE_SLOT + 4),
                    BACK_STATE
                );
                let case = seed % 16;
                let message = match case {
                    0 | 1 | 8..=11 => 5,
                    2 | 3 | 12..=15 => 6,
                    4 => 4,
                    5 => 7,
                    6 => 0x1_0000_0005,
                    _ => 0x1_0000_0006,
                };
                c.g[A0][0] = wide_pointer(seed / 3, STATE);
                c.g[A1][0] = match case {
                    0 | 2 => 0,
                    1 | 3 => 0x1234_5678_0000_0000,
                    _ => wide_pointer(seed, ITEM),
                };
                c.g[A2][0] = message;
                c.bus.write32(STATE + STATE_ENGINE, ENGINE);
                c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
                c.bus.write32(CUSTOM + CUSTOM_VTABLE, VTABLE);
                c.bus.write32(ITEM + WIDGET_ACTION, r.next_u32());
                let delta = [0i16, -0x20, 0x18][(seed / 16) as usize % 3];
                for (slot, target) in [
                    (CUSTOM_CREATE_STATE_SLOT, CREATE_STATE),
                    (CUSTOM_BACK_STATE_SLOT, BACK_STATE),
                ] {
                    c.bus.write16(VTABLE + slot, delta as u16);
                    c.bus.write32(VTABLE + slot + 4, target);
                }
                let answer = match case % 4 {
                    0 => 0,
                    1 => SCREEN as u64,
                    2 => wide_pointer(seed / 3, SCREEN),
                    _ => 0x1234_5678_0000_0000,
                };
                c.bus.write64(STATE_ANSWER, answer);
            },
        );
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s03::f_001a3218__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ctor(c: &mut Cpu) {
        fe_state_mp_circuit_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // The base constructor mutates the object and clobbers volatile registers; the derived
    // constructor must replace only its type/vtable and return its original whole this, not
    // the base constructor's answer. Both forwarded arguments and the result are journaled
    // whole, with canonical, noncanonical and null owner values.
    #[test]
    fn fe_state_mp_circuit_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x6e11_0005_001a_3218, 0);
            c.pc = 0x001a_3218;
            arm(c);
            let this = STATE + (seed % 4) * 0x80;
            for off in (0..0x50).step_by(4) {
                c.bus.write32(this + off, r.next_u32());
            }
            c.g[A0][0] = wide_pointer(seed / 4, this);
            c.g[A1][0] = match seed % 6 {
                0 => 0,
                1 => ENGINE as u64,
                2 => wide_pointer(1, ENGINE),
                3 => sx(0x8000_0000 | ENGINE),
                4 => u64::MAX,
                _ => 0x1234_5678_0000_0000,
            };
        });
    }
}

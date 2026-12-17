//! `src/main/gamestate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;

use crate::call::Frame;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_7a98,
        input_sync_send_sample_3,
        "InputSync_SendSample",
    ),
    (
        0x0023_6960,
        game_state_event_switch_load_update,
        "GameStateEventSwitchLoad_Update",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const SECTION_ALLOCATOR_CTOR: Callee = Callee {
        addr: 0x003a_77b0,
        f: ee::s13::SectionAllocator_ctor,
    };

    pub const RIDER_CLEAR_NEARBY_LIGHTS: Callee = Callee {
        addr: 0x0012_2658,
        f: ee::s00::Rider_ClearNearbyLights,
    };

    pub const BUILTIN_DELETE_4: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::__builtin_delete,
    };

    pub const UI_LIST_FIRST_2: Callee = Callee {
        addr: 0x0039_7840,
        f: ee::s13::UIList_First,
    };

    pub const UI_LIST_NODE_DTOR_BODY: Callee = Callee {
        addr: 0x003a_4868,
        f: ee::s13::UIListNode_dtorBody,
    };

    // Cross-shard calls the generator emitted as `call_indirect` (direct
    // `jal`s whose target lives in another shard).
    pub const EA_MEM_ALLOC_NAMED_3: u32 = 0x0031_7d70;

    pub const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;

    pub const STR_HASH: u32 = 0x0031_7670;
}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Input sync.

// ---------------------------------------------------------------------------
// Game state / mode dispatch.

// ---------------------------------------------------------------------------
// Game state.

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off` (32-bit pointer arithmetic).
#[inline(always)]
pub(crate) fn p_2(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gw(c: &Cpu, off: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(off as u32)
}

/// `lw` (sign-extended) from a 32-bit address.
#[inline(always)]
pub(crate) fn lw_at_3(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

/// The two-instruction virtual-method read the originals use:
/// `a0 = lh(vt+off)`, `func = lw(vt+off+4)`. The original leaves `func` in
/// `vreg` (v0 or v1 depending on the site), which callers can see, so the
/// register is written here too. Returns `func` for the `call_ptr`.
#[inline(always)]
pub(crate) fn vslot(c: &mut Cpu, vt: u64, off: u32, vreg: usize) -> u32 {
    let base = (vt as u32).wrapping_add(off);
    c.g[A0][0] = Addr(base).lh(c);
    let func = Addr(base.wrapping_add(4)).lw(c);
    c.g[vreg][0] = func;
    func as u32
}

// ---------------------------------------------------------------------------
// Input sync.

// ---------------------------------------------------------------------------
// Input.

// ---------------------------------------------------------------------------
// GameStateRestartRace_SaveState (0x235f48)

// ---------------------------------------------------------------------------
// GameStateReset_SaveState (0x235990)

// ---------------------------------------------------------------------------
// GameState_*_SaveState wrappers (0x236fa8, 0x236ec8, 0x236d60, 0x236b70)

// ---------------------------------------------------------------------------
// GameState*_SaveState (0x236af8, 0x2361c8, 0x234eb8, 0x234de0, 0x233bd0,
// 0x233b90)
//
// Six identical gcc forwarding wrappers: a 0x10 frame holding `ra`, one call
// to the base `GameState_SaveState(self, serialiser)` and a plain return.

/// `void InputSync_SendSample(InputSync *self, Sample *src)` (0x237a98, `cInputSync::sendClientInput`): pack the sample into a 0x20-byte stack buffer, unpack it back into `self` (the local copy), and send the packet through `cGameComm` when it is synced, error-free and connected.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]
pub fn input_sync_send_sample_3(c: &mut Cpu) {
    guest(c, |c| {
        'b_237af4: {
            c.cycles += 18;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A2][0] = c.g[SP][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S0][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.g[RA][0] = sx(0x00237abc);
            c.g[S1][0] = c.g[A1][0];
            Callee {
                addr: 0x00237b28,
                f: ee::s06::InputSync_PackSample,
            }
            .call(c, 0x00237abc)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x00237ad0);
            c.g[A2][0] = c.g[SP][0];
            Callee {
                addr: 0x00237be8,
                f: ee::s06::InputSync_UnpackSample,
            }
            .call(c, 0x00237ad0)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = 0u64;
            if t {
                break 'b_237af4;
            } else {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                let t = c.g[V0][0] != 0u64;

                if t {
                    break 'b_237af4;
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = (0u64 < c.g[V0][0]) as u64;
                    break 'b_237af4;
                }
            }
        }
        'b_237b0c: {
            c.cycles += 2;
            let t = c.g[A0][0] == 0u64;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
            if t {
                break 'b_237b0c;
            } else {
                c.cycles += 4;
                c.g[A3][0] = c.g[S2][0];
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x00237b0c);
                c.g[A2][0] = c.g[SP][0];
                Callee {
                    addr: 0x00257e98,
                    f: ee::s06::cGameComm_SendPacket,
                }
                .call(c, 0x00237b0c)?;
                break 'b_237b0c;
            }
        }
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = t;
        return Ok(());
    });
}

/// `void GameStateEventSwitchLoad_Update(GameState* self)` (0x236960), the C++
/// `cGFSectionLoadState_update`. While the section manager waits for the
/// transport (`mWaitTransport`, +0x1c8) it steps `self->state` (+0x10):
/// state 0 waits for the section to be loaded, then puts the world-view
/// stream focus (slot `idx`, the one the player camera does not use) at the
/// NIS end position (radius 45000) and moves to state 1; state 1 waits until
/// the focus is closer than 20000 and the transition manager, the NIS
/// transition and the script engine are idle, then ends the transport
/// sequence, activates the section (7) and moves to state 2.
pub fn game_state_event_switch_load_update(c: &mut Cpu) {
    guest(c, |c| {
        let gp = c.g[GP][0] as u32;
        c.cycles += 14;
        let frame = Frame::open(c, 0x80);
        c.g[V0][0] = Addr(gp.wrapping_sub(0x848)).lw(c);
        frame.save(c, S4, 0x30);
        frame.save(c, S0, 0x70);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S1, 0x60);
        frame.save(c, S2, 0x50);
        frame.save(c, S3, 0x40);
        frame.save_ra(c, 0x20);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
        c.g[S2][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x78)).lw(c);
        c.g[V0][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x1c8)).lw(c);
        let not_waiting = c.g[V0][0] == 0;
        c.g[S3][0] = 0x1;
        'exit: {
            'done: {
                if not_waiting {
                    break 'done;
                }
                'state1: {
                    c.cycles += 7;
                    c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x84)).lw(c);
                    c.g[A1][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x10)).lw(c);
                    c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x4)).lw(c);
                    c.g[S1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x10)).lw(c);
                    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xb0)).lw(c);
                    let is_state1 = c.g[A1][0] == c.g[S3][0];
                    c.g[S0][0] = (c.g[V0][0] < 0x1u64) as u64;
                    if is_state1 {
                        break 'state1;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < 2i64) as u64;
                    if c.g[V0][0] == 0 {
                        frame.restore(c, S0, 0x70);
                        break 'exit;
                    }
                    c.cycles += 2;
                    if c.g[A1][0] != 0 {
                        frame.restore(c, S0, 0x70);
                        break 'exit;
                    }

                    // State 0: wait for the section to be loaded.
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1bc)).lw(c);
                    call_ptr(c, 0x0022_d278, 0x0023_69d4)?; // cSectionMan_isLoaded
                    let not_loaded = c.g[V0][0] == 0;
                    c.g[A0][0] = c.g[SP][0];
                    if not_loaded {
                        break 'done;
                    }
                    c.cycles += 19;
                    c.g[A1][0] = Addr(gp.wrapping_sub(0x848)).lw(c);
                    c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x84)).lw(c);
                    c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xc)).lw(c);
                    c.g[A2][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x40)).lw(c);
                    c.g[A1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x18)).lw(c);
                    call_ptr(c, 0x0012_3f38, 0x0023_69f4)?; // cRider_GetNISEndPosition
                    c.g[V0][0] = 0x50;
                    c.g[V1][0] = Addr(c.g[S1][0] as u32).lw(c);
                    c.mult(0, 2, 16, 2);
                    c.lwc1(12, gp.wrapping_sub(0x5168));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let slot = c.g[V1][0] as u32;
                    c.sw(slot.wrapping_add(0x250), c.g[S3][0]);
                    c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x003a_9658, 0x0023_6a20)?; // cWorldView_setFocus
                    let state = c.g[S4][0] as u32;
                    c.sw(state.wrapping_add(0x10), c.g[S3][0]);
                    break 'done;
                }

                // State 1: wait for the focus to arrive and everything to idle.
                c.cycles += 12;
                c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = c.g[SP][0];
                c.g[A3][0] = sx(sp(c).wrapping_add(0x10));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                call_ptr(c, 0x003a_9770, 0x0023_6a40)?; // cWorldView_getTestFocus
                c.lwc1(1, sp(c).wrapping_add(0x10));
                c.lwc1(0, gp.wrapping_sub(0x5164));
                c.c_lt_s(1, 0);
                let close = c.fcc();
                frame.restore(c, S0, 0x70);
                if close {
                    break 'exit;
                }
                c.cycles += 13;
                c.g[V0][0] = Addr(gp.wrapping_sub(0x848)).lw(c);
                c.g[A1][0] = 0;
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
                call_ptr(c, 0x0023_0698, 0x0023_6a68)?; // GameModule_GetTransitionMan
                c.g[S0][0] = c.g[V0][0];
                c.g[V1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x1c)).lw(c);
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x40)).lh(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x44)).lw(c);
                let is_busy = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, is_busy, 0x0023_6a84)?; // isBusy()
                if c.g[V0][0] != 0 {
                    frame.restore(c, S0, 0x70);
                    break 'exit;
                }
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x44)).lw(c);
                let playing = c.g[V0][0] != 0;
                frame.restore(c, S0, 0x70);
                if playing {
                    break 'exit;
                }
                c.cycles += 4;
                c.g[A0][0] = Addr(gp.wrapping_sub(0x84c)).lw(c);
                call_ptr(c, 0x0027_9298, 0x0023_6aa0)?; // IsActiveNISInTransition
                let nis = c.g[V0][0] != 0;
                frame.restore(c, S0, 0x70);
                if nis {
                    break 'exit;
                }
                c.cycles += 9;
                c.g[A0][0] = Addr(gp.wrapping_sub(0x84c)).lw(c);
                call_ptr(c, 0x0027_a9f0, 0x0023_6ab0)?; // EndTransportSequence
                let man = c.g[S2][0] as u32;
                c.sw(man.wrapping_add(0x1c8), 0);
                c.g[A0][0] = c.g[S2][0];
                c.g[A2][0] = 0x7;
                c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1bc)).lw(c);
                call_ptr(c, 0x0022_d088, 0x0023_6ac4)?; // cSectionMan_activate
                c.g[V0][0] = 0x2;
                let state = c.g[S4][0] as u32;
                c.sw(state.wrapping_add(0x10), c.g[V0][0]);
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x70);
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // Game state / mode dispatch.

    // -------------------------------------------------------- game states

    pub(crate) const SEEDS_5: u32 = 100;

    /// Scrambled machine with the two singletons every game path expects: a
    /// non-null BELibrary (so it never builds itself) and a dummy world.
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0xa000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x9000);
        c.bus.write32(DATA + 0x9000 + 0x84, DATA + 0x9400);
        r.next_u32();
        r
    }

    /// A `{ short delta; void* fn; }` vtable slot_2 with a chosen delta.
    pub(crate) fn slot_2(c: &mut Cpu, vt: u32, off: u32, delta: u16, func: u32) {
        c.bus.write16(vt + off, delta);
        c.bus.write32(vt + off + 4, func);
    }

    // ------------------------------------------------------------------
    // Game state / world.

    // ---------------------------------------------------------------- Input.

    // ------------------------------------------------------------------
    // GameStateReset_OverlayUpdate / GameStateRestartRace_Update.

    // -- GameState_*_SaveState wrappers --------------------------------------

    // ------------------------------------------------- game state wrappers

    use crate::difftest::fakes;

    use ssx3_ee_rt::Cpu;

    use crate::difftest::fakes::fake;
    use crate::difftest::RA as DT_RA;

    use ssx3_ee_rt::funcs::register_functions;

    /// Environment switch of the child process (see [`oc682_child`]).
    pub(crate) const OC682_CHILD_ENV: &str = "SSX3_OC682_CHILD";

    /// Seeds per test.
    pub(crate) const OC682_SEEDS: u32 = 160;

    /// Controls the fakes read: the "unknown indirect call returns 0" flag
    /// (+4) and the forced-result table (see [`oc682_force`]).
    pub(crate) const OC682_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC682_FORCE: u32 = OC682_CTRL + 0x100;

    pub(crate) const OC682_FORCE_SLOTS: u32 = 12;

    /// Objects of the fixtures (outside the pointer soup, filled like it).
    pub(crate) const OC682_OBJ: u32 = DATA + 0x5_0000;

    /// The pointer soup: 32-bit words that are pointers into the soup itself,
    /// zero, or small values the state machines compare against.
    pub(crate) const OC682_SOUP_WORDS: u32 = 0x1_0000;

    pub(crate) const OC682_SMALL: [u32; 16] = [
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        8,
        9,
        10,
        12,
        13,
        14,
        17,
        0x16,
        0xffff_ffff,
    ];

    /// A direct callee (a slot of an installed function) replaced by a logging
    /// fake with the forced-result table (child process only).
    macro_rules! oc682_slot_fake {
        ($fake:ident, $addr:expr) => {
            fn $fake(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                oc682_fake_at(c, $addr, ra)
            }
        };
    }

    oc682_slot_fake!(oc682_fake_process_state_change, 0x0023_0f40);

    oc682_slot_fake!(oc682_fake_goto_next, 0x0023_3aa0);

    oc682_slot_fake!(oc682_fake_request_state, 0x0023_1250);

    oc682_slot_fake!(oc682_fake_get_transition_man, 0x0023_0698);

    oc682_slot_fake!(oc682_fake_rand_shuffle, 0x0023_c770);

    oc682_slot_fake!(oc682_fake_sort_by_time, 0x0023_8bf8);

    oc682_slot_fake!(oc682_fake_apply_input, 0x0023_79c8);

    oc682_slot_fake!(oc682_fake_is_ready, 0x0023_7950);

    oc682_slot_fake!(oc682_fake_check_pause_request, 0x0023_1840);

    oc682_slot_fake!(oc682_fake_unpack_sample, 0x0023_7be8);

    oc682_slot_fake!(oc682_fake_pack_sample, 0x0023_7b28);

    /// Child process only: an empty function table (every `call_indirect`
    /// reaches the fakes) and fakes in the slots of the installed functions
    /// the ports call directly. Ungated: the child runs this one test.
    pub(crate) fn oc682_install() {
        if std::env::var_os(OC682_CHILD_ENV).is_none() {
            return;
        }
        register_functions(&[]);
        // SAFETY: the child process runs this one test, single-threaded.
        unsafe {
            ee::s06::OVERRIDE_00230F40 = oc682_fake_process_state_change;
            ee::s06::OVERRIDE_00233AA0 = oc682_fake_goto_next;
            ee::s06::OVERRIDE_00231250 = oc682_fake_request_state;
            ee::s06::OVERRIDE_00230698 = oc682_fake_get_transition_man;
            ee::s06::OVERRIDE_0023C770 = oc682_fake_rand_shuffle;
            ee::s06::OVERRIDE_00238BF8 = oc682_fake_sort_by_time;
            ee::s06::OVERRIDE_002379C8 = oc682_fake_apply_input;
            ee::s06::OVERRIDE_00237950 = oc682_fake_is_ready;
            ee::s06::OVERRIDE_00231840 = oc682_fake_check_pause_request;
            ee::s06::OVERRIDE_00237BE8 = oc682_fake_unpack_sample;
            ee::s06::OVERRIDE_00237B28 = oc682_fake_pack_sample;
        }
    }

    /// A logging fake call of `target` returning to `ra`, then the forced
    /// result (or, for unknown indirect targets, 0 half the time when the
    /// fixture asks for it).
    pub(crate) fn oc682_fake_at(c: &mut Cpu, target: u32, ra: u32) {
        fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        for slot in 0..OC682_FORCE_SLOTS {
            let e = OC682_FORCE + slot * 20;
            if c.bus.read32(e) == target {
                let k = c.bus.read32(e + 16);
                c.bus.write32(e + 16, k + 1);
                let mask = c.bus.read32(e + 12);
                let v = if (mask >> (k & 31)) & 1 != 0 {
                    c.bus.read32(e + 8)
                } else {
                    c.bus.read32(e + 4)
                };
                c.g[V0][0] = sx(v);
                return;
            }
        }
        let indirect = target < 0x0010_0000 || target >= 0x0080_0000;
        if indirect && c.bus.read32(OC682_CTRL + 4) != 0 && target & 4 != 0 {
            c.g[V0][0] = 0;
        }
    }

    /// The `miss` hook: calls to addresses outside the (empty) table.
    pub(crate) fn oc682_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        oc682_fake_at(c, target, ra)
    }

    /// Run `test` in a child process (a private function table) unless this
    /// is that child. Returns true in the child.
    pub(crate) fn oc682_child(module: &str, test: &str) -> bool {
        if std::env::var_os(OC682_CHILD_ENV).is_some() {
            return true;
        }
        let name = format!("{}::{test}", module.split_once("::").map_or("", |p| p.1));
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC682_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
        false
    }

    /// Scrambled registers, the fakes, the pointer soup at `DATA`, the entry
    /// `pc` and the return address.
    pub(crate) fn oc682_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.hooks.miss = oc682_miss;
        oc682_install();
        c.pc = entry;
        c.g[RA][0] = DT_RA as u64;
        // The soup, and the fixture objects (also soup until a test sets a field).
        for i in 0..OC682_SOUP_WORDS + 0x1400 {
            let x = r.next_u32();
            let v = match x % 6 {
                0 | 1 => DATA + ((x >> 8) % OC682_SOUP_WORDS) * 4,
                2 => 0,
                _ => OC682_SMALL[((x >> 8) % 16) as usize],
            };
            let at = if i < OC682_SOUP_WORDS {
                DATA + i * 4
            } else {
                OC682_OBJ + (i - OC682_SOUP_WORDS) * 4
            };
            c.bus.write32(at, v);
        }
        r
    }

    /// A word at `gp + off`.
    pub(crate) fn oc682_gp(c: &mut Cpu, off: i32, v: u32) {
        c.bus.write32(GAME_GP.wrapping_add(off as u32), v);
    }

    /// `InputSync_SendSample` against the generated body: the game comm
    /// synced/error/connected flags (the packet is sent only when all agree;
    /// the send itself runs the real `cGameComm_SendPacket` with an empty
    /// send queue), pack/unpack are fakes.
    #[test]
    fn input_sync_send_sample_matches() {
        if !oc682_child(module_path!(), "input_sync_send_sample_matches") {
            return;
        }
        covered(
            ee::s06::f_00237a98__generated,
            input_sync_send_sample_3,
            OC682_SEEDS,
            &|c, seed| {
                let mut r = oc682_base(c, seed, 0x23_7a98, 6, 0x0023_7a98);
                let comm = OC682_OBJ + 0x2000;
                oc682_gp(c, -0x204, comm);
                c.bus
                    .write32(comm + 0x40, [1u32, 0, 1, 1][(seed % 4) as usize]);
                c.bus
                    .write32(comm + 4, [0u32, 0, 1, 0][((seed / 4) % 4) as usize]);
                c.bus
                    .write32(comm, [5u32, 1, 0, 0xffff_ffff][((seed / 16) % 4) as usize]);
                c.bus.write32(comm + 0x364, 0);
                c.bus.write32(comm + 0x368, 0);
                c.g[A0][0] = (OC682_OBJ + 0x100) as u64;
                c.g[A1][0] = (OC682_OBJ + 0x200) as u64;
                let _ = r.next_u32();
            },
        );
    }

    pub(crate) use crate::game::sound::asyncsys::tests::oc738_install_fakes;
    pub(crate) use crate::game::sound::asyncsys::tests::oc738_machine;
    pub(crate) use crate::game::sound::asyncsys::tests::OC738_CTRL;

    pub(crate) const OC738_NOT_LOADED: u32 = OC738_CTRL + 8;

    pub(crate) const OC738_NIS_IDLE: u32 = OC738_CTRL + 0xc;

    /// `sp` inside the frame of the 0x80-byte functions called with the
    /// machine's stack.
    pub(crate) const SP_AFTER_FRAME: u32 = crate::difftest::SP - 0x80;

    /// `GameStateEventSwitchLoad_Update`: not waiting; state 0 (section not
    /// loaded / loaded); state 1 (focus too far; transition manager busy, a
    /// transition playing, NIS active, or all idle); other states.
    #[test]
    fn game_state_event_switch_load_update_matches() {
        oc738_install_fakes();
        fakes::covered(
            ee::s06::f_00236960__generated,
            game_state_event_switch_load_update,
            600,
            &|c, seed| {
                let mut r = oc738_machine(c, seed, 0x23_6960, 6);
                let gp = GAME_GP;
                let (holder, game, sm, vm, vm2) = (
                    DATA + 0x1000,
                    DATA + 0x1100,
                    DATA + 0x1200,
                    DATA + 0x1300,
                    DATA + 0x1400,
                );
                let (focus, views, this, tm, tm_vt) = (
                    DATA + 0x1500,
                    DATA + 0x1600,
                    DATA + 0x1700,
                    DATA + 0x1800,
                    DATA + 0x1900,
                );
                c.bus.write32(gp.wrapping_sub(0x848), holder);
                c.bus.write32(holder + 0x84, game);
                c.bus.write32(game + 0x78, sm);
                c.bus
                    .write32(sm + 0x1c8, [0u32, 1, 1, 1][(seed % 4) as usize]);
                c.bus.write32(game + 0x84, vm);
                c.bus.write32(vm + 4, vm2);
                c.bus
                    .write32(vm2 + 0xb0, [0u32, 1, 2][((seed / 4) % 3) as usize]);
                c.bus.write32(game + 0x10, focus);
                c.bus.write32(focus, views);
                c.bus.write32(game + 0xc, DATA + 0x1a00);
                c.bus.write32(DATA + 0x1a00 + 0x40, DATA + 0x1b00);
                // The player camera slot read for the NIS end position.
                c.bus.write32(DATA + 0x1b00 + 0x18, DATA + 0x1c00);
                c.bus.write32(sm + 0x1bc, r.next_u32());
                let state = [0u32, 1, 1, 1, 2, 3, u32::MAX][((seed / 12) % 7) as usize];
                c.bus.write32(this + 0x10, state);
                // 45000.0 / 20000.0 float constants.
                c.bus.write32(gp.wrapping_sub(0x5168), 0x472f_c800);
                c.bus.write32(gp.wrapping_sub(0x5164), 0x469c_4000);
                // The focus distance getTestFocus leaves at sp+0x10.
                let dist = if (seed / 3) % 2 == 0 {
                    0x461c_4000u32
                } else {
                    0x46ea_6000
                };
                c.bus.write32(SP_AFTER_FRAME + 0x10, dist);
                c.bus.write32(OC738_NOT_LOADED, (seed / 7) % 2);
                c.bus.write32(OC738_NIS_IDLE, (seed / 5) % 2);
                // Fake call 1 of state 1 is GetTransitionMan: a real object.
                c.bus.write32(fakes::LOG_RESULTS + 4, tm);
                c.bus.write32(tm + 0x1c, tm_vt);
                c.bus
                    .write16(tm_vt + 0x40, (r.next_u32() as i16 as i32 & !3) as u16);
                // isBusy: the zero leaf (idle) or a fake (busy).
                let busy = if (seed / 2) % 2 == 0 {
                    0x0014_06c0
                } else {
                    fakes::FAKE
                };
                c.bus.write32(tm_vt + 0x44, busy);
                c.bus.write32(tm + 0x44, (seed / 11) % 2);
                c.g[A0][0] = sx(this);
                c.pc = 0x0023_6960;
            },
        );
    }
}

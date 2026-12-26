//! `streampause` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-streampause-1`): the game-module deleting destructor, the stream-pause
//! allocation constructor, the static SSXApp initialiser/destructor, the SSXApp list clear and
//! the second module-base deleting destructor.
//!
//! Guest objects and globals keep their original addresses and layouts: the game module's
//! embedded state vtables, the stream-pause object's vtable, the 56 halo/sky colour vectors at
//! `0x4c90a8..0x4c9428`, the SSXApp object at `0x4c9428` and its gp-relative static slot table at
//! `gp+0x1e78..gp+0x1ef8`. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes, so the call logs match the generated bodies'.
//!
//! Floats: no arithmetic; the static initialiser copies the `.lit4` float bit patterns into the
//! colour vectors, so the table stores those exact `u32` bit patterns. The old init path leaves
//! the last two loaded `.lit4` constants (`0x3f4c_cccd`, `0x3ea4_b685`) in `f12`/`f13` at the
//! `cSSXApp` constructor call; the typed path sets those two dead lanes at the same point so the
//! recorded call lanes match (neither constructor reads them). Not reproduced on purpose: cycle
//! charges (the list-clear event back edge fires only when an event is due, not on a cycle
//! count), guest stack frames and saved registers, the byte-then-word store pairs of the slot
//! initialisation (only the final words are observable), and stale argument registers for
//! callees that ignore them. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_DELETE: u32 = 0x0031_7e50;
const MEM_ALLOC_ONE: u32 = 0x0031_7d70;
const C_BX_STRING_DTOR: u32 = 0x0031_8260;
const C_APP_MAN_DTOR: u32 = 0x0031_6d28;
const SSXAPP_CTOR: u32 = 0x0022_6830;
const RANDOM_INIT: u32 = 0x0031_7930;

// --- Guest data, vtables and field offsets. ----------------------------------------------------

/// `cAppModule_vtbl` and `cGameState_vtbl`.
const APP_MODULE_VTABLE: u32 = 0x0046_d970;
const GAME_STATE_VTABLE: u32 = 0x0047_d6e8;
const GENERIC_STREAM_PAUSE_VTABLE: u32 = 0x0047_d0e8;

/// `cGame` object fields: base module vtable at `+0`, the 16 embedded `cGameState` vtables.
const MODULE_VTABLE_FIELD: u32 = 0x00;
const GAME_MODULE_REPLAY_START_STATE_VTABLE: u32 = 0xbc;
const GAME_MODULE_STATE_VTABLE_OFFSETS: [u32; 15] = [
    0x1f8, 0x1e8, 0x1c4, 0x1a8, 0x198, 0x184, 0x164, 0x154, 0x144, 0x134, 0x124, 0x10c, 0xfc, 0xec,
    0xdc,
];

/// The allocation name `str_GenericStreamPause`.
const STR_GENERIC_STREAM_PAUSE: u32 = 0x0047_c520;
const STREAM_PAUSE_ALLOC_FLAGS: u64 = 0x2000_0000;

/// `DEFAULT_INIT_PRIORITY` (0xffff): the only priority the static routine acts for.
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;
const SSXAPP_OBJECT: u32 = 0x004c_9428;
/// `GMrandom`, the shared game random generator (`D_004C9548`).
const GMRANDOM: u32 = 0x004c_9548;

/// The `SSXApp` string members destroyed in order (`+0xcc`, `+0xc8`, `+0xc4`).
const SSXAPP_STRINGS: [u32; 3] = [0xcc, 0xc8, 0xc4];
const DESTRUCT_WITH_FLAGS: u64 = 2;

/// `SSXApp` circular list sentinel field and sentinel layout.
const SSXAPP_LIST_HEAD: u32 = 0x04;
const LIST_NODE_NEXT: u32 = 0x00;
const LIST_SENTINEL_PREV: u32 = 0x04;
const LIST_CLEAR_LOOP_HEAD: u32 = 0x0024_2e80;

/// `gp`-relative static slot table offsets (`D_004A4F68`..`D_004A4FE0`).
const GP_STATIC_SLOT_NEG_ONE: i32 = 0x1e78;
const GP_STATIC_WORD_70: i32 = 0x1e80;
const GP_STATIC_WORD_74: i32 = 0x1e84;
const GP_STATIC_SLOTS: i32 = 0x1e88;
const STATIC_SLOT_COUNT: u32 = 14;

/// The 56 `sV4_2EB8` colour vectors at `0x004c90a8..0x004c9428`: (global address, [x, y, z, w]
/// float bit patterns). The first six are the halo sun/lens vectors; the rest are
/// `D_004C9108`..`D_004C9418`.
const COLOUR_VECTORS: [(u32, [u32; 4]); 56] = [
    (
        0x004c_90a8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_90b8,
        [0x3eff_eeb3, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_90c8,
        [0x3e04_a01b, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_90d8,
        [0x3e65_a6c6, 0x3f70_b2fb, 0x3f0a_e1ac, 0x39d3_49bf],
    ),
    (
        0x004c_90e8,
        [0x3eee_2fbe, 0x3ea4_b685, 0x3f7e_8d54, 0x0000_0000],
    ),
    (
        0x004c_90f8,
        [0x3e36_323c, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_9108,
        [0x3ee1_e18f, 0x3ed3_e8de, 0x3ea4_6aa1, 0x3ee1_309c],
    ),
    (
        0x004c_9118,
        [0x3f00_4157, 0x3e7e_75bc, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9128,
        [0x3e8d_c24c, 0x3f23_ba56, 0x3e09_75f3, 0x0000_0000],
    ),
    (
        0x004c_9138,
        [0x3f64_c5da, 0x3f06_bead, 0x3f01_512f, 0x3f5e_6517],
    ),
    (
        0x004c_9148,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9158,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9168,
        [0x3f80_0000, 0x3f0c_cccd, 0x3f08_f5c3, 0x3f0c_cccd],
    ),
    (
        0x004c_9178,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9188,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9198,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_91a8,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_91b8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_91c8,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_91d8,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_91e8,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_91f8,
        [0x3f80_0000, 0x3f48_665e, 0x3d7c_cd10, 0x3d23_3376],
    ),
    (
        0x004c_9208,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_7fdc, 0x0000_0000],
    ),
    (
        0x004c_9218,
        [0x3f7d_198b, 0x3f6c_4d01, 0x3eaf_ad08, 0x0000_0000],
    ),
    (
        0x004c_9228,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9238,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_3255, 0x0000_0000],
    ),
    (
        0x004c_9248,
        [0x3f80_0000, 0x3f6c_19b1, 0x3eaf_0004, 0x0000_0000],
    ),
    (
        0x004c_9258,
        [0x3f80_0000, 0x3f48_e64b, 0x3d78_0022, 0x3d26_6666],
    ),
    (
        0x004c_9268,
        [0x3f80_0000, 0x3f4c_cccd, 0x3ee6_6666, 0x3f80_0000],
    ),
    (
        0x004c_9278,
        [0x3f80_0000, 0x3ea8_0022, 0x3f80_0000, 0x3eb5_332b],
    ),
    (
        0x004c_9288,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9298,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_92a8,
        [0x3f80_0000, 0x3f5c_800f, 0x3ec3_32f0, 0x0000_0000],
    ),
    (
        0x004c_92b8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_92c8,
        [0x3f80_0000, 0x3ea6_1cbd, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_92d8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_92e8,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_92f8,
        [0x3f33_6178, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9308,
        [0x3f80_0000, 0x3f48_690e, 0x3d7b_84dc, 0x3d29_d51b],
    ),
    (
        0x004c_9318,
        [0x3f80_0000, 0x3ea6_5626, 0x3f80_0000, 0x3eb4_a255],
    ),
    (
        0x004c_9328,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_386d, 0x0000_0000],
    ),
    (
        0x004c_9338,
        [0x3f80_0000, 0x3efc_ccab, 0x3f80_0000, 0x3efb_ccd1],
    ),
    (
        0x004c_9348,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9358,
        [0x3f80_0000, 0x3f4c_cccd, 0x3f80_0000, 0x3f4c_cccd],
    ),
    (
        0x004c_9368,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9378,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9388,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9398,
        [0x3f80_0000, 0x3ea7_995f, 0x3f80_0000, 0x3eb5_3309],
    ),
    (
        0x004c_93a8,
        [0x3f80_0000, 0x3f80_0000, 0x3d79_db23, 0x3d1f_be77],
    ),
    (
        0x004c_93b8,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_ccab, 0x0000_0000],
    ),
    (
        0x004c_93c8,
        [0x3f80_0000, 0x3f75_7ffa, 0x3f1d_47f1, 0x0000_0000],
    ),
    (
        0x004c_93d8,
        [0x3f80_0000, 0x3f6d_b329, 0x3eae_1262, 0x0000_0000],
    ),
    (
        0x004c_93e8,
        [0x3f80_0000, 0x3f5f_b2ff, 0x3e7f_4cf5, 0x3c8f_ffbd],
    ),
    (
        0x004c_93f8,
        [0x3f80_0000, 0x3f48_ccbc, 0x3d7b_3312, 0x3d21_9978],
    ),
    (
        0x004c_9408,
        [0x3f80_0000, 0x0000_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_9418,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_off(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- GameModule_dtor (0x00243838). -------------------------------------------------------------

/// `void GameModule_dtor(cGame* self, int flags)` (0x243838): install the cAppModule vtable at
/// `+0` and `cGameState_vtbl` at `+0xbc` and the 15 embedded state offsets, then call
/// `operator delete` on the whole incoming `self` when bit 0 of the flags is set. Returns the
/// old body's `v0` (the state vtable when no delete runs, else the callee's whole result).
pub fn game_module_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(MODULE_VTABLE_FIELD), APP_MODULE_VTABLE);
    wr32(
        c,
        this.wrapping_add(GAME_MODULE_REPLAY_START_STATE_VTABLE),
        GAME_STATE_VTABLE,
    );
    for off in GAME_MODULE_STATE_VTABLE_OFFSETS {
        wr32(c, this.wrapping_add(off), GAME_STATE_VTABLE);
    }
    if flags_full & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 1, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(sx(GAME_STATE_VTABLE))
    }
}

// --- GenericStreamPause_Create (0x00242d10). ---------------------------------------------------

/// `cStreamPause* GenericStreamPause_Create(void)` (0x242d10): allocate the 4-byte
/// `cGenericStreamPause` at `0x317d70` with `("GenericStreamPause", 0x20000000, 0)`, store the
/// vtable at its low-word address and return the whole 64-bit allocation in `v0`.
pub fn generic_stream_pause_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full(
        c,
        MEM_ALLOC_ONE,
        [
            4,
            sx(STR_GENERIC_STREAM_PAUSE),
            STREAM_PAUSE_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    wr32(c, alloc as u32, GENERIC_STREAM_PAUSE_VTABLE);
    Ok(alloc)
}

// --- SSXApp_StaticInitDestruct (0x00242eb8). ---------------------------------------------------

/// Write the 56 colour vectors at their original global addresses.
fn write_static_vectors(c: &mut Cpu) {
    for &(addr, words) in COLOUR_VECTORS.iter() {
        for (i, &word) in words.iter().enumerate() {
            wr32(c, addr.wrapping_add(4 * i as u32), word);
        }
    }
}

/// Initialise the gp-relative static slot table: slot -1, the two cleared words, and the 14
/// slots numbered 0..13 with `n | (n << 8)` in their first word (the trailing `int c` of each
/// slot is left untouched, as the old constructor leaves it).
fn write_static_slots(c: &mut Cpu) {
    wr32(c, gp_off(c, GP_STATIC_SLOT_NEG_ONE), 0xffff_ffff);
    wr32(c, gp_off(c, GP_STATIC_WORD_70), 0);
    wr32(c, gp_off(c, GP_STATIC_WORD_74), 0);
    for n in 0..STATIC_SLOT_COUNT {
        wr32(c, gp_off(c, GP_STATIC_SLOTS + 8 * n as i32), (n << 8) | n);
    }
}

/// `void SSXApp_StaticInitDestruct(int init, int prio)` (0x242eb8): only `prio == 0xffff`
/// (whole 64-bit compare) does anything. `init != 0` writes the colour vectors and slot table,
/// constructs the SSXApp at `0x4c9428` (`0x226830`) and initialises GMrandom (`0x317930`);
/// `init == 0` destroys the SSXApp's three strings (`+0xcc/+0xc8/+0xc4`, flags 2) and the app
/// manager base (`0x316d28`, flags 2). Returns the old body's `v0`: `0xffff` on the early
/// return, else the last callee's whole 64-bit result.
pub fn ssxapp_static_init_destruct(c: &mut Cpu, init_full: u64, prio_full: u64) -> R<u64> {
    if prio_full != DEFAULT_INIT_PRIORITY {
        return Ok(DEFAULT_INIT_PRIORITY);
    }
    if init_full != 0 {
        write_static_vectors(c);
        write_static_slots(c);
        // Last two `.lit4` constants the old store sequence leaves in f12/f13.
        c.f[12] = 0x3f4c_cccd;
        c.f[13] = 0x3ea4_b685;
        call_full(c, SSXAPP_CTOR, [sx(SSXAPP_OBJECT), 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, RANDOM_INIT, [sx(GMRANDOM), 0, 0, 0, 0, 0, 0, 0])
    } else {
        for off in SSXAPP_STRINGS {
            call_full(
                c,
                C_BX_STRING_DTOR,
                [
                    sx(SSXAPP_OBJECT.wrapping_add(off)),
                    DESTRUCT_WITH_FLAGS,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        call_full(
            c,
            C_APP_MAN_DTOR,
            [sx(SSXAPP_OBJECT), DESTRUCT_WITH_FLAGS, 0, 0, 0, 0, 0, 0],
        )
    }
}

// --- SSXApp_ListClear (0x00242e58). ------------------------------------------------------------

/// `void SSXApp_ListClear(self)` (0x242e58): delete every node of the circular list whose
/// sentinel sits at `*(self + 4)` (a node's word 0 is its next node; the sentinel's word 0 is
/// the first node) through `operator delete`, re-reading the sentinel pointer after every
/// delete, then point the sentinel's `next` and `prev` at itself. A due event is delivered at
/// the loop head `0x242e80`. Returns the final sentinel pointer left in the old body's `v0`.
pub fn ssx_app_list_clear(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let head = c.lw(this.wrapping_add(SSXAPP_LIST_HEAD));
    let first = c.lw((head as u32).wrapping_add(LIST_NODE_NEXT));
    if first != head {
        let mut node = first;
        loop {
            let next = c.lw((node as u32).wrapping_add(LIST_NODE_NEXT));
            call_full(c, OPERATOR_DELETE, [node, 0, 0, 0, 0, 0, 0, 0])?;
            let new_head = c.lw(this.wrapping_add(SSXAPP_LIST_HEAD));
            let more = next != new_head;
            node = next;
            if more {
                if event_due(c) {
                    deliver_event_here(c, LIST_CLEAR_LOOP_HEAD);
                }
                continue;
            }
            break;
        }
    }
    let head_final = c.lw(this.wrapping_add(SSXAPP_LIST_HEAD));
    wr32(c, head_final as u32, head_final as u32);
    let head_prev = c.lw(this.wrapping_add(SSXAPP_LIST_HEAD));
    wr32(
        c,
        (head_prev as u32).wrapping_add(LIST_SENTINEL_PREV),
        head_prev as u32,
    );
    Ok(head_final)
}

// --- ModuleBase_dtor_2 (0x002438b0). -----------------------------------------------------------

/// `void ModuleBase_dtor_2(self, flags)` (0x2438b0): install `cAppModule_vtbl` at `this` and
/// call `operator delete` on the whole incoming `self` when bit 0 of the flags is set. Returns
/// the old body's `v0` (the vtable value when no delete runs, else the callee's whole result).
pub fn module_base_dtor_2(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(MODULE_VTABLE_FIELD), APP_MODULE_VTABLE);
    if flags_full & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 1, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(sx(APP_MODULE_VTABLE))
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_module_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_generic_stream_pause_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = generic_stream_pause_create(c);
    done_u64(c, ra, r);
}

fn a_ssxapp_static_init_destruct(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxapp_static_init_destruct(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ssx_app_list_clear(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_app_list_clear(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_module_base_dtor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = module_base_dtor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_3838, a_game_module_dtor, "GameModule_dtor"),
    (
        0x0024_2d10,
        a_generic_stream_pause_create,
        "GenericStreamPause_Create",
    ),
    (
        0x0024_2eb8,
        a_ssxapp_static_init_destruct,
        "SSXApp_StaticInitDestruct",
    ),
    (0x0024_2e58, a_ssx_app_list_clear, "SSXApp_ListClear"),
    (0x0024_38b0, a_module_base_dtor_2, "ModuleBase_dtor_2"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row
    /// `streampause`).
    const GATE: u32 = DATA + 0x3660;
    const MAGIC: u32 = 0x5e24_0037;

    /// This module's private fixture range: `DATA + 0x148_0000 .. DATA + 0x14c_0000`.
    const FIX: u32 = DATA + 0x148_0000;
    const CALLS: u32 = FIX;
    const UNWIND_AT: u32 = FIX + 4;
    const ALLOC_ANSWER: u32 = FIX + 0x40;
    const RESULT: u32 = FIX + 0x100;
    const ALLOC_PTR: u32 = FIX + 0x2000;
    const OBJ: u32 = FIX + 0x4000;
    const LIST_THIS: u32 = FIX + 0x6000;
    const LIST_HEAD: u32 = FIX + 0x6100;
    const NODES: u32 = FIX + 0x6200;

    /// The static initialiser's real globals, junk-seeded in the fixture so every byte the old
    /// and typed bodies write (or leave untouched) is compared.
    const COLOUR_BASE: u32 = 0x004c_90a8;
    const SLOT_BASE: u32 = 0x004a_4f68;

    const ENTRY_GAME_MODULE_DTOR: u32 = 0x0024_3838;
    const ENTRY_CREATE: u32 = 0x0024_2d10;
    const ENTRY_STATIC_INIT: u32 = 0x0024_2eb8;
    const ENTRY_LIST_CLEAR: u32 = 0x0024_2e58;
    const ENTRY_MODULE_BASE_DTOR: u32 = 0x0024_38b0;

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, 0);
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    /// Record the call in the fixture counter, answer with `v0 | n`, and return to `ra` (or
    /// unwind with `pc = 0xdead_0000` at the configured call index).
    fn answer(c: &mut Cpu, v0: u64) {
        let n = c.bus.read32(CALLS).wrapping_add(1);
        c.bus.write32(CALLS, n);
        c.g[V0][0] = v0 | n as u64;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// The allocation fake answers the fixture's pre-set whole 64-bit pointer (low word
    /// `ALLOC_PTR`, high bits varied), so the caller's whole-register return and low-word
    /// vtable store are both exercised.
    fn answer_alloc(c: &mut Cpu) {
        let n = c.bus.read32(CALLS).wrapping_add(1);
        c.bus.write32(CALLS, n);
        c.g[V0][0] = c.bus.read64(ALLOC_ANSWER);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    const FAKE_V0: u64 = 0x1234_5678_0000_0000;

    macro_rules! gated_fake {
        ($fake:ident, $body:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                ($body)(c);
            }
        };
    }

    gated_fake!(
        fake_delete,
        |c: &mut Cpu| answer(c, FAKE_V0),
        s10,
        f_00317e50__generated
    );
    gated_fake!(fake_mem_alloc_one, answer_alloc, s10, f_00317d70__generated);
    gated_fake!(
        fake_ssxapp_ctor,
        |c: &mut Cpu| answer(c, FAKE_V0),
        s05,
        f_00226830__generated
    );
    gated_fake!(
        fake_random_init,
        |c: &mut Cpu| answer(c, FAKE_V0),
        s10,
        f_00317930__generated
    );
    gated_fake!(
        fake_bxstring_dtor,
        |c: &mut Cpu| answer(c, FAKE_V0),
        s10,
        f_00318260__generated
    );
    gated_fake!(
        fake_app_man_dtor,
        |c: &mut Cpu| answer(c, FAKE_V0),
        s10,
        f_00316d28__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc_one,
                prev_cell(fake_mem_alloc_one),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226830),
                fake_ssxapp_ctor,
                prev_cell(fake_ssxapp_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317930),
                fake_random_init,
                prev_cell(fake_random_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
                fake_bxstring_dtor,
                prev_cell(fake_bxstring_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00316D28),
                fake_app_man_dtor,
                prev_cell(fake_app_man_dtor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                $oldf(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- GameModule_dtor. ---------------------------------------------------------------------
    // Branches: flags bit 0 clear (no delete call) vs set (delete call with the whole incoming
    // self and a1 = 1), whole incoming self with high bits, and both paths' v0.

    pair_u64!(
        old_game_module_dtor,
        new_game_module_dtor,
        ssx3_ee::s06::f_00243838__generated,
        a_game_module_dtor
    );

    #[test]
    fn game_module_dtor_boundary() {
        fakes::boundary(
            old_game_module_dtor,
            new_game_module_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GAME_MODULE_DTOR);
                fill(c, &mut r, OBJ, 0x200 / 4);
                c.g[A0][0] = ptr_hi(OBJ, high_bits(&mut r, seed));
                c.g[A1][0] = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0xffff_ffff_ffff_ffff,
                    _ => ((r.next_u32() as u64) << 32) | (seed % 2) as u64,
                };
            },
        );
    }

    // --- GenericStreamPause_Create. -----------------------------------------------------------
    // Straight line: alloc call with `(4, "GenericStreamPause", 0x20000000, 0)`, vtable store at
    // the low word of a whole 64-bit result with varied high bits, whole result returned.
    // Unwind after the alloc call (seed 4 mod 5) skips the vtable store and returns the callee's
    // v0.

    pair_u64!(
        old_generic_stream_pause_create,
        new_generic_stream_pause_create,
        ssx3_ee::s06::f_00242d10__generated,
        a_generic_stream_pause_create
    );

    #[test]
    fn generic_stream_pause_create_boundary() {
        fakes::boundary(
            old_generic_stream_pause_create,
            new_generic_stream_pause_create,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CREATE);
                fill(c, &mut r, ALLOC_PTR, 8);
                c.bus
                    .write64(ALLOC_ANSWER, ptr_hi(ALLOC_PTR, high_bits(&mut r, seed)));
                if seed % 5 == 4 {
                    c.bus.write32(UNWIND_AT, 1);
                }
            },
        );
    }

    // --- SSXApp_StaticInitDestruct. -----------------------------------------------------------
    // Branches: priority low-word mismatch and high-word-only mismatch (early return with
    // v0 = 0xffff); init != 0 (including high-word-only nonzero) — all 56 colour vectors and
    // the slot table, then the 0x226830 and 0x317930 calls; init == 0 — the three string
    // destructors (+0xcc, +0xc8, +0xc4) and the 0x316d28 base destructor. Unwind after the
    // 0x226830 call, after the 0x317930 call, after the first string destructor and after the
    // base destructor (seed classes 6..9). The old body reads `.lit4` through `elf_image`; the
    // old globals and slot words are junk-seeded for the RAM diff.

    pair_u64!(
        old_ssxapp_static_init_destruct,
        new_ssxapp_static_init_destruct,
        ssx3_ee::s06::f_00242eb8__generated,
        a_ssxapp_static_init_destruct
    );

    #[test]
    fn ssxapp_static_init_destruct_boundary() {
        fakes::boundary_mapped(
            old_ssxapp_static_init_destruct,
            new_ssxapp_static_init_destruct,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_STATIC_INIT);
                elf_image(c);
                crate::difftest::colour_pool(c, 0x0049_dfd4, |k| COLOUR_VECTORS[k / 4].1[k % 4]);
                fill(c, &mut r, COLOUR_BASE, 56 * 4);
                fill(c, &mut r, SLOT_BASE, 0x80 / 4);
                let (init, prio, unwind) = match seed % 12 {
                    0 => (1u64, 0u64, 0),
                    1 => (1u64, 0x0000_0001_0000_ffffu64, 0),
                    2 => (1u64, 0xffffu64, 0),
                    3 => (0x0000_0001_0000_0000u64, 0xffffu64, 0),
                    4 => (0u64, 0xffffu64, 0),
                    5 => (0u64, 0xffffu64, 0),
                    6 => (1u64, 0xffffu64, 1),
                    7 => (1u64, 0xffffu64, 2),
                    8 => (0u64, 0xffffu64, 1),
                    9 => (0u64, 0xffffu64, 4),
                    10 => (1u64, 0xffffu64, 0),
                    _ => (0u64, 0xffffu64, 0),
                };
                c.bus.write32(UNWIND_AT, unwind);
                c.g[A0][0] = init;
                c.g[A1][0] = prio;
            },
            // Constructors take the receiver, destructors also take flags.
            |_, call| {
                let flags = if matches!(call[0] as u32, SSXAPP_CTOR | RANDOM_INIT) {
                    0
                } else {
                    call[2]
                };
                fakes::Map::As([call[0], call[1], flags, 0, 0, 0, 0])
            },
            &[],
        );
    }

    // --- SSXApp_ListClear. --------------------------------------------------------------------
    // Branches: empty list (node == head, no delete), rings of 1, 2 and 3 nodes (loop iterations,
    // per-call sentinel reload and final self-relink); event delivery at the back edge for
    // odd-seed rings of 2 or more nodes (next_event = 0). Whole incoming self with high bits;
    // final sentinel pointer returned in v0.

    pair_u64!(
        old_ssx_app_list_clear,
        new_ssx_app_list_clear,
        ssx3_ee::s06::f_00242e58__generated,
        a_ssx_app_list_clear
    );

    #[test]
    fn ssx_app_list_clear_boundary() {
        fakes::boundary(
            old_ssx_app_list_clear,
            new_ssx_app_list_clear,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LIST_CLEAR);
                fill(c, &mut r, LIST_THIS, 0x20 / 4);
                fill(c, &mut r, LIST_HEAD, 0x20 / 4);
                let nodes = seed % 4;
                for k in 0..nodes {
                    let node = NODES + 0x40 * k;
                    fill(c, &mut r, node, 0x40 / 4);
                    let next = if k + 1 < nodes {
                        node + 0x40
                    } else {
                        LIST_HEAD
                    };
                    c.bus.write32(node, next);
                }
                let first = if nodes == 0 { LIST_HEAD } else { NODES };
                c.bus.write32(LIST_HEAD, first);
                c.bus.write32(LIST_THIS + 4, LIST_HEAD);
                if nodes >= 2 && seed % 2 == 1 {
                    c.next_event = 0;
                }
                c.g[A0][0] = ptr_hi(LIST_THIS, high_bits(&mut r, seed));
            },
        );
    }

    // --- ModuleBase_dtor_2. -------------------------------------------------------------------
    // Branches: flags bit 0 clear (no delete call) vs set (delete call with the whole incoming
    // self and a1 = 1), whole incoming self with high bits, and both paths' v0.

    pair_u64!(
        old_module_base_dtor_2,
        new_module_base_dtor_2,
        ssx3_ee::s06::f_002438b0__generated,
        a_module_base_dtor_2
    );

    #[test]
    fn module_base_dtor_2_boundary() {
        fakes::boundary(
            old_module_base_dtor_2,
            new_module_base_dtor_2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_MODULE_BASE_DTOR);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = ptr_hi(OBJ, high_bits(&mut r, seed));
                c.g[A1][0] = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0xffff_ffff_ffff_ffff,
                    _ => ((r.next_u32() as u64) << 32) | (seed % 2) as u64,
                };
            },
        );
    }
}

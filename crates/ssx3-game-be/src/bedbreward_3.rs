//! `bedbreward_3` (be), native rewrite of the score-destroy thunk, the reward-DB
//! type-text getter, the varargs debug stub and the twelve backend interface
//! `submit`/`discard` stubs from `src/be/bedbreward.cpp`.
//!
//! The score-interface singleton pointer at `gp - 0x1ea8` stays in guest RAM at its
//! original layout and is reached through a named offset. The only call into code
//! still register-level is `operator delete` (`0x00317e50`), a `call_ptr` through
//! the function table with whole 64-bit argument lanes. The reward-DB getter
//! dispatches on the whole 64-bit reward type (`0..=8` select a pointer field and a
//! record stride; `9` and every value `>= 10` return zero) and returns the loaded
//! word sign-extended in `v0`. The debug stub has no guest-visible effect outside
//! its old stack frame but returns its first argument (`v0 = a0`), as the old body
//! leaves it; the twelve interface stubs only return to `ra`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (including the debug stub's varargs save area), scratch registers
//! (`v1`, `a0`, `a3`) and jump-table reads (`0x0045ab90`, folded into the typed
//! match). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete` (`__builtin_delete`).
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x1ea8`: `cBEScoreInterface_instance`, the score-interface singleton pointer.
const GP_BE_SCORE_INTERFACE: u32 = 0x1ea8;

/// `cBERewardDB` record pointer fields read by `getRewardName`.
const REWARD_TROPHIES: u32 = 0x08;
const REWARD_MEDALS: u32 = 0x0c;
const REWARD_PEAK_PASSES: u32 = 0x10;
const REWARD_POSTERS: u32 = 0x14;
const REWARD_TRADING_CARDS: u32 = 0x18;
const REWARD_CONCEPT_ARTS: u32 = 0x1c;
const REWARD_TOYS: u32 = 0x20;
const REWARD_VIDEOS: u32 = 0x24;
const REWARD_CHEAT_CHARS: u32 = 0x28;

/// Record strides of `tTrophyInfo` (12), `tPeakPassInfo` (8) and the 16-byte
/// poster/card/concept/toy/video/cheat records.
const STRIDE_12: u32 = 12;
const STRIDE_8: u32 = 8;
const STRIDE_16: u32 = 16;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

// --- BEScoreInt_DestroyInstance (0x0015c738). -------------------------------------------------

/// `void cBEScoreInterface_purgeInterface(void)` / `BEScoreInt_DestroyInstance` (0x15c738):
/// `delete cBEScoreInterface_instance; cBEScoreInterface_instance = nullptr`. Reads the
/// singleton pointer (sign-extended `lw`) before the call and clears its 32-bit slot after the
/// call returns; leaves the callee's whole `v0`.
pub fn be_score_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_BE_SCORE_INTERFACE);
    let instance = c.lw(slot);
    let _ = call_full(c, OPERATOR_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(slot, 0u64);
    Ok(())
}

// --- BERewardInt_GetRewardTypeText (0x0015af40). ----------------------------------------------

/// `int cBERewardDB_getRewardName(cBERewardDB* self, uint type, int index)` (0x15af40): switch on
/// the whole 64-bit `type` (unsigned `< 10`), select the matching `cBERewardDB` pointer field and
/// record stride, and return `*(self->field + index * stride)` sign-extended. Types 9 and above
/// return 0.
pub fn be_reward_int_get_reward_type_text(c: &mut Cpu, this: u64, kind: u64, index: u64) -> u32 {
    let (field, stride) = match kind {
        0 => (REWARD_TROPHIES, STRIDE_12),
        1 => (REWARD_MEDALS, STRIDE_12),
        2 => (REWARD_PEAK_PASSES, STRIDE_8),
        3 => (REWARD_POSTERS, STRIDE_16),
        4 => (REWARD_TRADING_CARDS, STRIDE_16),
        5 => (REWARD_CONCEPT_ARTS, STRIDE_16),
        6 => (REWARD_VIDEOS, STRIDE_16),
        7 => (REWARD_TOYS, STRIDE_16),
        8 => (REWARD_CHEAT_CHARS, STRIDE_16),
        _ => return 0,
    };
    let table = rd32(c, (this as u32).wrapping_add(field));
    let offset = (index as u32).wrapping_mul(stride);
    rd32(c, table.wrapping_add(offset))
}

// --- DebugPrintf_Stub_afe8 (0x0015afe8). -----------------------------------------------------

/// `void* DebugPrintf_Stub_afe8(void* self, va_list args)` (0x15afe8): the old body saves the
/// varargs registers and four FPU registers into its `0x80`-byte stack frame and returns `self`
/// in `v0`; nothing outside that frame is observable.
pub fn debug_printf_stub_afe8(_c: &mut Cpu, self_full: u64) -> u64 {
    self_full
}

// --- Interface submit/discard stubs. ----------------------------------------------------------

macro_rules! interface_leaf {
    ($name:ident) => {
        pub fn $name(_c: &mut Cpu) {}
    };
}

interface_leaf!(be_interface_commit_0015bb00);
interface_leaf!(be_interface_reset_0015bb08);
interface_leaf!(be_interface_save_state_0015bb10);
interface_leaf!(be_interface_load_state_0015bb18);
interface_leaf!(be_mission_int_commit_0015bcc0);
interface_leaf!(be_mission_int_reset_0015bcc8);
interface_leaf!(be_char_db_int_commit_0015c6c8);
interface_leaf!(be_char_db_int_reset_0015c6d0);
interface_leaf!(be_save_int_commit_0015c6d8);
interface_leaf!(be_save_int_reset_0015c6e0);
interface_leaf!(be_econ_int_commit_0015c7d0);
interface_leaf!(be_econ_int_reset_0015c7d8);

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_score_int_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_reward_int_get_reward_type_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_reward_int_get_reward_type_text(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, v);
}

fn a_debug_printf_stub_afe8(c: &mut Cpu) {
    let v = debug_printf_stub_afe8(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

macro_rules! leaf_adapter {
    ($adapter:ident, $core:ident) => {
        fn $adapter(c: &mut Cpu) {
            $core(c);
            ret(c);
        }
    };
}

leaf_adapter!(a_be_interface_commit_0015bb00, be_interface_commit_0015bb00);
leaf_adapter!(a_be_interface_reset_0015bb08, be_interface_reset_0015bb08);
leaf_adapter!(
    a_be_interface_save_state_0015bb10,
    be_interface_save_state_0015bb10
);
leaf_adapter!(
    a_be_interface_load_state_0015bb18,
    be_interface_load_state_0015bb18
);
leaf_adapter!(
    a_be_mission_int_commit_0015bcc0,
    be_mission_int_commit_0015bcc0
);
leaf_adapter!(
    a_be_mission_int_reset_0015bcc8,
    be_mission_int_reset_0015bcc8
);
leaf_adapter!(
    a_be_char_db_int_commit_0015c6c8,
    be_char_db_int_commit_0015c6c8
);
leaf_adapter!(
    a_be_char_db_int_reset_0015c6d0,
    be_char_db_int_reset_0015c6d0
);
leaf_adapter!(a_be_save_int_commit_0015c6d8, be_save_int_commit_0015c6d8);
leaf_adapter!(a_be_save_int_reset_0015c6e0, be_save_int_reset_0015c6e0);
leaf_adapter!(a_be_econ_int_commit_0015c7d0, be_econ_int_commit_0015c7d0);
leaf_adapter!(a_be_econ_int_reset_0015c7d8, be_econ_int_reset_0015c7d8);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_c738,
        a_be_score_int_destroy_instance,
        "BEScoreInt_DestroyInstance",
    ),
    (
        0x0015_af40,
        a_be_reward_int_get_reward_type_text,
        "BERewardInt_GetRewardTypeText",
    ),
    (
        0x0015_afe8,
        a_debug_printf_stub_afe8,
        "DebugPrintf_Stub_afe8",
    ),
    (
        0x0015_bb00,
        a_be_interface_commit_0015bb00,
        "BEInterface_Commit",
    ),
    (
        0x0015_bb08,
        a_be_interface_reset_0015bb08,
        "BEInterface_Reset",
    ),
    (
        0x0015_bb10,
        a_be_interface_save_state_0015bb10,
        "BEInterface_SaveState",
    ),
    (
        0x0015_bb18,
        a_be_interface_load_state_0015bb18,
        "BEInterface_LoadState",
    ),
    (
        0x0015_bcc0,
        a_be_mission_int_commit_0015bcc0,
        "BEMissionInt_Commit",
    ),
    (
        0x0015_bcc8,
        a_be_mission_int_reset_0015bcc8,
        "BEMissionInt_Reset",
    ),
    (
        0x0015_c6c8,
        a_be_char_db_int_commit_0015c6c8,
        "BECharDBInt_Commit",
    ),
    (
        0x0015_c6d0,
        a_be_char_db_int_reset_0015c6d0,
        "BECharDBInt_Reset",
    ),
    (
        0x0015_c6d8,
        a_be_save_int_commit_0015c6d8,
        "BESaveInt_Commit",
    ),
    (0x0015_c6e0, a_be_save_int_reset_0015c6e0, "BESaveInt_Reset"),
    (
        0x0015_c7d0,
        a_be_econ_int_commit_0015c7d0,
        "BEEconInt_Commit",
    ),
    (0x0015_c7d8, a_be_econ_int_reset_0015c7d8, "BEEconInt_Reset"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, T9, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `bedbreward_3`).
    const GATE: u32 = DATA + 0x3040;
    const MAGIC: u32 = 0x5e23_0005;

    // This module's private fixture range: DATA + 0x80_0000 .. DATA + 0x84_0000.
    const FIXTURE: u32 = DATA + 0x80_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const SCORE_OBJ: u32 = FIXTURE + 0x200;
    const REWARD_SELF: u32 = FIXTURE + 0x100;
    const REWARD_DATA: u32 = FIXTURE + 0x1000;

    /// `cBERewardDB_getRewardName`'s jump table in `.rodata` (`0x460000 - 0x5470`).
    const REWARD_TYPE_TABLE: u32 = 0x0045_ab90;
    const REWARD_TYPE_TARGETS: [u32; 10] = [
        0x0015_af68,
        0x0015_af80,
        0x0015_af8c,
        0x0015_af98,
        0x0015_afa4,
        0x0015_afb0,
        0x0015_afbc,
        0x0015_afc8,
        0x0015_afd4,
        0x0015_afe0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put64(c, RESULT_PC, 0);
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => full64(r),
        }
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- BEScoreInt_DestroyInstance. ----------------------------------------------------------

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let a0 = c.g[A0][0];
        // The callee overwrites the singleton slot after the body loaded it; the body must clear
        // the slot after the call returns.
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_BE_SCORE_INTERFACE), 0x5a5a_5a5a);
        c.g[V0][0] = a0.rotate_left(17) ^ 0x8000_0000_1234_5678;
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, T9, V1] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    pair!(
        old_be_score_int_destroy_instance,
        new_be_score_int_destroy_instance,
        ssx3_ee::s01::f_0015c738__generated,
        a_be_score_int_destroy_instance
    );

    // Branches: the callee always runs once; the singleton pointer is zero, a fixture pointer,
    // a negative/sign-extended word, or random (whole 64-bit a0 lane); GP high bits ignored; the
    // callee overwrites the slot after the load and the body clears it afterwards (low word only;
    // the following word stays intact); the callee's whole 64-bit v0 is left in v0.
    #[test]
    fn be_score_int_destroy_instance_boundary() {
        fakes::boundary(
            old_be_score_int_destroy_instance,
            new_be_score_int_destroy_instance,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_c738);
                arm(c);
                let gp_hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[GP][0] = gp_hi | GAME_GP as u64;
                let slot = GAME_GP.wrapping_sub(GP_BE_SCORE_INTERFACE);
                let instance = match seed % 4 {
                    0 => 0,
                    1 => SCORE_OBJ,
                    2 => 0x8000_0000u32 | SCORE_OBJ,
                    _ => r.next_u32(),
                };
                put32(c, slot, instance);
                put32(c, slot + 4, 0xa5a5_a5a5);
                if seed % 6 == 0 {
                    c.g[A0][0] = 0xdead_beef_0000_0000;
                }
            },
        );
    }

    // --- BERewardInt_GetRewardTypeText. -------------------------------------------------------

    pair!(
        old_be_reward_int_get_reward_type_text,
        new_be_reward_int_get_reward_type_text,
        ssx3_ee::s01::f_0015af40__generated,
        a_be_reward_int_get_reward_type_text
    );

    // Branches: all ten jump-table targets (types 0..=8 select the nine record pointer fields and
    // strides 12/8/16; type 9 returns 0); out-of-range types 10, 11, u64::MAX and values with
    // nonzero high words whose low word is in range (whole 64-bit compare); full 64-bit pointers
    // with ignored high words; index high words ignored while the low word selects the record;
    // loaded word sign extension compared through RESULT. The table words are the real `.rodata`
    // entries from `orig/SLUS_207.72`.
    #[test]
    fn be_reward_int_get_reward_type_text_boundary() {
        fakes::boundary_mapped(
            old_be_reward_int_get_reward_type_text,
            new_be_reward_int_get_reward_type_text,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_af40);
                for (i, target) in REWARD_TYPE_TARGETS.iter().enumerate() {
                    put32(c, REWARD_TYPE_TABLE + 4 * i as u32, *target);
                }
                fill(c, &mut r, REWARD_SELF, 0x40 / 4);
                fill(c, &mut r, REWARD_DATA, 0x400 / 4);
                let fields = [
                    REWARD_TROPHIES,
                    REWARD_MEDALS,
                    REWARD_PEAK_PASSES,
                    REWARD_POSTERS,
                    REWARD_TRADING_CARDS,
                    REWARD_CONCEPT_ARTS,
                    REWARD_VIDEOS,
                    REWARD_TOYS,
                    REWARD_CHEAT_CHARS,
                ];
                for (i, field) in fields.into_iter().enumerate() {
                    put32(c, REWARD_SELF + field, REWARD_DATA + 0x10 * i as u32);
                }
                let kind = match seed % 14 {
                    k @ 0..=8 => k as u64,
                    9 => 9,
                    10 => 10,
                    11 => u64::MAX,
                    12 => 0x0000_0001_0000_0003,
                    _ => 0x8000_0000_0000_0002,
                };
                let idx_hi = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => (r.next_u32() as u64) << 32,
                };
                let idx_low = (r.next_u32() % 16) as u64;
                let self_hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = self_hi | REWARD_SELF as u64;
                c.g[A1][0] = kind;
                c.g[A2][0] = idx_hi | idx_low;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DebugPrintf_Stub_afe8. ---------------------------------------------------------------

    pair!(
        old_debug_printf_stub_afe8,
        new_debug_printf_stub_afe8,
        ssx3_ee::s01::f_0015afe8__generated,
        a_debug_printf_stub_afe8
    );

    // Branches: none (straight-line). All eight integer vararg lanes get edge values (0, 1, -1,
    // sign-extended/unsigned words, high-word values) and f12/f14/f16/f18 edge floats; the old
    // body's stack writes lie in the ignored stack window, while its whole 64-bit v0 = a0 is
    // compared through RESULT.
    #[test]
    fn debug_printf_stub_afe8_boundary() {
        fakes::boundary_mapped(
            old_debug_printf_stub_afe8,
            new_debug_printf_stub_afe8,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_afe8);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[A1][0] = leaf_val(&mut r);
                c.g[A2][0] = leaf_val(&mut r);
                c.g[A3][0] = leaf_val(&mut r);
                c.g[T0][0] = leaf_val(&mut r);
                c.g[T1][0] = leaf_val(&mut r);
                c.g[T2][0] = leaf_val(&mut r);
                c.g[T3][0] = leaf_val(&mut r);
                c.f[12] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[16] = r.edge_f32();
                c.f[18] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Interface submit/discard stubs. ------------------------------------------------------
    // Branches: none (straight-line `jr ra`); each compares v0 preservation and the return pc
    // through RESULT/RESULT_PC.

    pair!(
        old_be_interface_commit_0015bb00,
        new_be_interface_commit_0015bb00,
        ssx3_ee::s01::f_0015bb00__generated,
        a_be_interface_commit_0015bb00
    );
    #[test]
    fn be_interface_commit_0015bb00_boundary() {
        fakes::boundary_mapped(
            old_be_interface_commit_0015bb00,
            new_be_interface_commit_0015bb00,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_bb00);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_interface_reset_0015bb08,
        new_be_interface_reset_0015bb08,
        ssx3_ee::s01::f_0015bb08__generated,
        a_be_interface_reset_0015bb08
    );
    #[test]
    fn be_interface_reset_0015bb08_boundary() {
        fakes::boundary_mapped(
            old_be_interface_reset_0015bb08,
            new_be_interface_reset_0015bb08,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_bb08);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_interface_save_state_0015bb10,
        new_be_interface_save_state_0015bb10,
        ssx3_ee::s01::f_0015bb10__generated,
        a_be_interface_save_state_0015bb10
    );
    #[test]
    fn be_interface_save_state_0015bb10_boundary() {
        fakes::boundary_mapped(
            old_be_interface_save_state_0015bb10,
            new_be_interface_save_state_0015bb10,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_bb10);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_interface_load_state_0015bb18,
        new_be_interface_load_state_0015bb18,
        ssx3_ee::s01::f_0015bb18__generated,
        a_be_interface_load_state_0015bb18
    );
    #[test]
    fn be_interface_load_state_0015bb18_boundary() {
        fakes::boundary_mapped(
            old_be_interface_load_state_0015bb18,
            new_be_interface_load_state_0015bb18,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_bb18);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_mission_int_commit_0015bcc0,
        new_be_mission_int_commit_0015bcc0,
        ssx3_ee::s01::f_0015bcc0__generated,
        a_be_mission_int_commit_0015bcc0
    );
    #[test]
    fn be_mission_int_commit_0015bcc0_boundary() {
        fakes::boundary_mapped(
            old_be_mission_int_commit_0015bcc0,
            new_be_mission_int_commit_0015bcc0,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_bcc0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_mission_int_reset_0015bcc8,
        new_be_mission_int_reset_0015bcc8,
        ssx3_ee::s01::f_0015bcc8__generated,
        a_be_mission_int_reset_0015bcc8
    );
    #[test]
    fn be_mission_int_reset_0015bcc8_boundary() {
        fakes::boundary_mapped(
            old_be_mission_int_reset_0015bcc8,
            new_be_mission_int_reset_0015bcc8,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_bcc8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_char_db_int_commit_0015c6c8,
        new_be_char_db_int_commit_0015c6c8,
        ssx3_ee::s01::f_0015c6c8__generated,
        a_be_char_db_int_commit_0015c6c8
    );
    #[test]
    fn be_char_db_int_commit_0015c6c8_boundary() {
        fakes::boundary_mapped(
            old_be_char_db_int_commit_0015c6c8,
            new_be_char_db_int_commit_0015c6c8,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_c6c8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_char_db_int_reset_0015c6d0,
        new_be_char_db_int_reset_0015c6d0,
        ssx3_ee::s01::f_0015c6d0__generated,
        a_be_char_db_int_reset_0015c6d0
    );
    #[test]
    fn be_char_db_int_reset_0015c6d0_boundary() {
        fakes::boundary_mapped(
            old_be_char_db_int_reset_0015c6d0,
            new_be_char_db_int_reset_0015c6d0,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_c6d0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_save_int_commit_0015c6d8,
        new_be_save_int_commit_0015c6d8,
        ssx3_ee::s01::f_0015c6d8__generated,
        a_be_save_int_commit_0015c6d8
    );
    #[test]
    fn be_save_int_commit_0015c6d8_boundary() {
        fakes::boundary_mapped(
            old_be_save_int_commit_0015c6d8,
            new_be_save_int_commit_0015c6d8,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_c6d8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_save_int_reset_0015c6e0,
        new_be_save_int_reset_0015c6e0,
        ssx3_ee::s01::f_0015c6e0__generated,
        a_be_save_int_reset_0015c6e0
    );
    #[test]
    fn be_save_int_reset_0015c6e0_boundary() {
        fakes::boundary_mapped(
            old_be_save_int_reset_0015c6e0,
            new_be_save_int_reset_0015c6e0,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_c6e0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_econ_int_commit_0015c7d0,
        new_be_econ_int_commit_0015c7d0,
        ssx3_ee::s01::f_0015c7d0__generated,
        a_be_econ_int_commit_0015c7d0
    );
    #[test]
    fn be_econ_int_commit_0015c7d0_boundary() {
        fakes::boundary_mapped(
            old_be_econ_int_commit_0015c7d0,
            new_be_econ_int_commit_0015c7d0,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_c7d0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_be_econ_int_reset_0015c7d8,
        new_be_econ_int_reset_0015c7d8,
        ssx3_ee::s01::f_0015c7d8__generated,
        a_be_econ_int_reset_0015c7d8
    );
    #[test]
    fn be_econ_int_reset_0015c7d8_boundary() {
        fakes::boundary_mapped(
            old_be_econ_int_reset_0015c7d8,
            new_be_econ_int_reset_0015c7d8,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_c7d8);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

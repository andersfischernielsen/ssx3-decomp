//! `execman` (BX library), native (cluster n29, list `list-n29-bx-execman-1`): the execution
//! manager's deleting destructors, the ceiling-log2 helper, two no-op base vtable slots, and the
//! two input-binding argument evaluators.
//!
//! `ExecManBase`/`PS2ExecMan` keep their vtable field at `+0x8` (the `cExecutionMan_vtbl` word
//! `0x48dc30`); `InputBinding` keeps its `InputPad*` at `+0` and `InputMap*` at `+4`. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes, so the call logs match the generated bodies'. The two deleting destructors
//! forward the whole incoming `this`, `a2` and `a3` and `a1 = 1` when bit 0 of `flags` is set, and
//! return the callee's whole 64-bit `v0` on the deleting path (the sign-extended vtable word
//! otherwise). The two input evaluators load the binding's words with sign-extending `lw`, pass
//! the incoming whole `a1`/`a2` lanes as `a2`/`a3`, and leave the incoming `f12`..`f19` float
//! arguments and the callee's `f0`/`v0` answers untouched.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (the destructors' live `a2`/`a3` are forwarded
//! because the old bodies leave them), and volatile scratch leftovers. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::read_input;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete(void*)` (`__builtin_delete`, 0x317e50).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `InputMap_EvalFloatArgs(map, pad, state, modifier, ...)` (0x321010).
const INPUT_MAP_EVAL_FLOAT_ARGS: u32 = 0x0032_1010;
/// `InputMap_EvalBoolArgs(map, pad, state, modifier, ...)` (0x321188).
const INPUT_MAP_EVAL_BOOL_ARGS: u32 = 0x0032_1188;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `ExecManBase` / `PS2ExecMan` vtable field (`+0x8`).
const EXEC_MAN_VTABLE: u32 = 0x08;
/// `cExecutionMan_vtbl` (`0x490000 - 0x23d0`).
const EXEC_MAN_VTABLE_VALUE: u32 = 0x0048_dc30;

/// `InputBinding` fields: the `InputPad*` at `+0` and the `InputMap*` at `+4`.
#[cfg(test)]
const BINDING_PAD: u32 = 0x00;
#[cfg(test)]
const BINDING_MAP: u32 = 0x04;

// --- Helpers. ----------------------------------------------------------------------------------

/// The binding's pad and map words, sign-extended as the old `lw` loads left them.
fn binding_words(c: &mut Cpu, binding: u32) -> (u64, u64) {
    read_input(c, binding, |i| {
        (i.pad as i32 as i64 as u64, i.map as i32 as i64 as u64)
    })
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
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

/// The shared body of the two deleting destructors: publish the `cExecutionMan` vtable at
/// `this+8`, then call `operator delete` with the whole incoming `this`, `a1 = 1` and the live
/// `a2`/`a3` lanes when bit 0 of `flags` is set. Returns the sign-extended vtable word when not
/// deleting, the callee's whole `v0` when deleting.
fn deleting_dtor(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let vtable = sx(EXEC_MAN_VTABLE_VALUE);
    wr32(c, this.wrapping_add(EXEC_MAN_VTABLE), EXEC_MAN_VTABLE_VALUE);
    if flags_full & 1 != 0 {
        return call_full(
            c,
            BUILTIN_DELETE,
            [this_full, 1, a2_full, a3_full, 0, 0, 0, 0],
        );
    }
    Ok(vtable)
}

// --- PS2ExecMan_v01 (0x320ad8). ----------------------------------------------------------------

/// `void PS2ExecMan_v01(PS2ExecMan* self, int flags)` (0x320ad8): deleting destructor of the
/// execution-manager base; see [`deleting_dtor`] for the vtable store, delete call and returned
/// `v0`.
pub fn ps2_exec_man_v01(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, a2_full, a3_full)
}

// --- Math_CeilLog2 (0x320b68). ------------------------------------------------------------------

/// `int Math_CeilLog2(uint x)` (0x320b68): the exact 32-bit bit-smear selecting the leading
/// power-of-two bucket, returning the sign-extended `n ^ 31` in `v0`.
pub fn math_ceil_log2(x: u32) -> u64 {
    let t0 = (((x.wrapping_add(0xffff_0000) as i32) >> 31) & 16) as u32;
    let mut y = x << (t0 & 31);
    let shift = (((y.wrapping_add(0xff00_0000) as i32) >> 31) & 8) as u32;
    y <<= shift;
    let t0 = t0.wrapping_add(shift);
    let shift = (((y.wrapping_add(0xf000_0000) as i32) >> 31) & 4) as u32;
    y <<= shift;
    let t0 = t0.wrapping_add(shift);
    let shift = (((y.wrapping_add(0xc000_0000) as i32) >> 31) & 2) as u32;
    y <<= shift;
    let t0 = t0.wrapping_add(shift);
    let y_sign = ((y as i32) >> 31) as u32;
    let masked = x & x.wrapping_sub(1);
    let non_pow = ((0u32.wrapping_sub(masked) as i32) >> 31) as u32;
    let n = t0
        .wrapping_add(1)
        .wrapping_add(y_sign)
        .wrapping_add(non_pow);
    sx(n ^ 31)
}

// --- ExecManBase_dtor (0x320920). --------------------------------------------------------------

/// `void ExecManBase_dtor(ExecManBase* self, int flags)` (0x320920): deleting destructor of the
/// base execution-manager object; same body as [`ps2_exec_man_v01`].
pub fn exec_man_base_dtor(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, a2_full, a3_full)
}

// --- ExecManBase_v11 (0x320950). ---------------------------------------------------------------

/// `ExecManBase_v11` (0x320950): straight-line leaf; does nothing but return to the caller.
pub fn exec_man_base_v11_00320950() {}

// --- ExecManBase_v12 (0x320958). ---------------------------------------------------------------

/// `ExecManBase_v12` (0x320958): straight-line leaf; does nothing but return to the caller.
pub fn exec_man_base_v12_00320958() {}

// --- InputBinding_EvalFloatArgs (0x320c18). ----------------------------------------------------

/// `float InputBinding_EvalFloatArgs(InputBinding* binding, int a, int b)` (0x320c18): load the
/// pad word at `binding+0` (`a1`) and the map word at `binding+4` (`a0`) with sign-extending
/// `lw`, forward the incoming whole `a1`/`a2` lanes as `a2`/`a3`, and call
/// `InputMap_EvalFloatArgs`. The incoming `f12`..`f19` float arguments and the callee's whole
/// `v0`/`f0` answers pass through untouched.
pub fn input_binding_eval_float_args(
    c: &mut Cpu,
    binding: u32,
    a1_full: u64,
    a2_full: u64,
) -> R<u64> {
    let (pad, map) = binding_words(c, binding);
    call_full(
        c,
        INPUT_MAP_EVAL_FLOAT_ARGS,
        [map, pad, a1_full, a2_full, 0, 0, 0, 0],
    )
}

// --- InputBinding_EvalBoolArgs (0x320c70). -----------------------------------------------------

/// `bool InputBinding_EvalBoolArgs(InputBinding* binding, int a, int b)` (0x320c70): the boolean
/// twin of [`input_binding_eval_float_args`], calling `InputMap_EvalBoolArgs`.
pub fn input_binding_eval_bool_args(
    c: &mut Cpu,
    binding: u32,
    a1_full: u64,
    a2_full: u64,
) -> R<u64> {
    let (pad, map) = binding_words(c, binding);
    call_full(
        c,
        INPUT_MAP_EVAL_BOOL_ARGS,
        [map, pad, a1_full, a2_full, 0, 0, 0, 0],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_exec_man_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_exec_man_v01(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_math_ceil_log2(c: &mut Cpu) {
    c.g[V0][0] = math_ceil_log2(arg(c, 0));
    ret(c);
}

fn a_exec_man_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = exec_man_base_dtor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_exec_man_base_v11_00320950(c: &mut Cpu) {
    exec_man_base_v11_00320950();
    ret(c);
}

fn a_exec_man_base_v12_00320958(c: &mut Cpu) {
    exec_man_base_v12_00320958();
    ret(c);
}

fn a_input_binding_eval_float_args(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_binding_eval_float_args(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_input_binding_eval_bool_args(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_binding_eval_bool_args(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0032_0ad8, a_ps2_exec_man_v01, "PS2ExecMan_v01"),
    (0x0032_0b68, a_math_ceil_log2, "Math_CeilLog2"),
    (0x0032_0920, a_exec_man_base_dtor, "ExecManBase_dtor"),
    (0x0032_0950, a_exec_man_base_v11_00320950, "ExecManBase_v11"),
    (0x0032_0958, a_exec_man_base_v12_00320958, "ExecManBase_v12"),
    (
        0x0032_0c18,
        a_input_binding_eval_float_args,
        "InputBinding_EvalFloatArgs",
    ),
    (
        0x0032_0c70,
        a_input_binding_eval_bool_args,
        "InputBinding_EvalBoolArgs",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::input::Input;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `execman`).
    const GATE: u32 = DATA + 0x4270;
    const MAGIC: u32 = 0x5e29_0013;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_FLOAT: u32 = CFG + 8;
    const J_DELETE: u32 = F + 0x200;
    const J_FLOAT: u32 = F + 0x400;
    const J_BOOL: u32 = F + 0x800;
    const OBJ: u32 = F + 0x2000;
    const BINDING: u32 = F + 0x3000;

    const ENTRY_V01: u32 = 0x0032_0ad8;
    const ENTRY_CEIL_LOG2: u32 = 0x0032_0b68;
    const ENTRY_BASE_DTOR: u32 = 0x0032_0920;
    const ENTRY_V11: u32 = 0x0032_0950;
    const ENTRY_V12: u32 = 0x0032_0958;
    const ENTRY_FLOAT_ARGS: u32 = 0x0032_0c18;
    const ENTRY_BOOL_ARGS: u32 = 0x0032_0c70;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The binding's words: in RAM, or (odd seeds) held by a live typed input over stale RAM.
    fn put_binding(c: &mut Cpu, seed: u32, pad: u32, map: u32) {
        if seed % 2 == 1 {
            put32(c, BINDING + BINDING_PAD, !pad);
            put32(c, BINDING + BINDING_MAP, !map);
            let i = c.object::<Input>(BINDING);
            i.pad = pad;
            i.map = map;
        } else {
            put32(c, BINDING + BINDING_PAD, pad);
            put32(c, BINDING + BINDING_MAP, map);
        }
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn edge_float_bits(r: &mut Rng, k: u32) -> u32 {
        match k % 8 {
            0 => 0,
            1 => 0x8000_0000,
            2 => 0x3f80_0000,
            3 => 0xbfc0_0000,
            4 => 0x0000_0001,
            5 => 0x7f7f_ffff,
            6 => 0x4220_0000,
            _ => r.edge_f32(),
        }
    }

    /// Journal `vals` (64-bit) at `area` (count word at `area`, entries at `area + 0x10 + 0x80*n`).
    fn note(c: &mut Cpu, area: u32, vals: &[u64]) {
        let n = c.bus.read32(area);
        let at = area + 0x10 + n.wrapping_mul(0x80);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(area, n.wrapping_add(1));
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        note(c, J_DELETE, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    /// The `InputMap_Eval*Args` arguments: the four GPR lanes plus the eight float arguments
    /// `f12`..`f19` the real callee copies into its VM frame.
    fn input_args(c: &Cpu) -> [u64; 12] {
        [
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.f[12] as u64,
            c.f[13] as u64,
            c.f[14] as u64,
            c.f[15] as u64,
            c.f[16] as u64,
            c.f[17] as u64,
            c.f[18] as u64,
            c.f[19] as u64,
        ]
    }

    fn fake_input_float(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_input_float),
                ssx3_ee::s10::f_00321010__generated,
            );
        }
        let vals = input_args(c);
        note(c, J_FLOAT, &vals);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.f[0] = c.bus.read32(CFG_FLOAT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_input_bool(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_input_bool),
                ssx3_ee::s10::f_00321188__generated,
            );
        }
        let vals = input_args(c);
        note(c, J_BOOL, &vals);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.f[0] = c.bus.read32(CFG_FLOAT);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00321010),
                fake_input_float,
                prev_cell(fake_input_float),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00321188),
                fake_input_bool,
                prev_cell(fake_input_bool),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        clear(c, RESULT, 8);
        clear(c, CFG, 8);
        clear(c, J_DELETE, 0x80);
        clear(c, J_FLOAT, 0x80);
        clear(c, J_BOOL, 0x80);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// Like [`pair`], also publishing the returned `f0` at `RESULT + 8`.
    macro_rules! pair_vf {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT + 8, f);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT + 8, f);
            }
        };
    }

    /// Flags covering even and bit-0-set values, high-bit-only and noncanonical words.
    fn flags_case(r: &mut Rng, seed: u32) -> u64 {
        match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_ffff_fffe,
            5 => 0x0000_0001_0000_0001,
            6 => 0xdead_beef_0000_0002,
            _ => full64(r),
        }
    }

    // --- PS2ExecMan_v01. -----------------------------------------------------------------------
    // Branches: flags bit 0 clear (vtable stored, whole vtable word returned, no call) and set
    // (vtable stored, __builtin_delete called with whole `this`, `a1 = 1`, live whole `a2`/`a3`,
    // and the callee's whole `v0` returned); high pointer bits on `this`; even/odd and
    // high-bit-only/noncanonical flags.

    pair!(
        old_v01,
        new_v01,
        ssx3_ee::s10::f_00320ad8__generated,
        a_ps2_exec_man_v01
    );

    #[test]
    fn ps2_exec_man_v01_boundary() {
        fakes::boundary(old_v01, new_v01, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V01);
            fill(c, &mut r, OBJ, 0x20 / 4);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = flags_case(&mut r, seed);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = edge_float_bits(&mut r, seed);
            c.f[13] = edge_float_bits(&mut r, seed + 1);
        });
    }

    // --- Math_CeilLog2. ------------------------------------------------------------------------
    // No branches (straight-line bit-smear): x = 0, 1, 2, 3, 0xffffffff, 0x80000000,
    // 0x7fffffff, powers of two, powers of two with a low bit, 0x80000001 and random words cover
    // every shift/sign combination; incoming high pointer bits and all other registers ignored.

    pair!(
        old_ceil_log2,
        new_ceil_log2,
        ssx3_ee::s10::f_00320b68__generated,
        a_math_ceil_log2
    );

    #[test]
    fn math_ceil_log2_boundary() {
        fakes::boundary_mapped(
            old_ceil_log2,
            new_ceil_log2,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CEIL_LOG2);
                let x = match seed % 12 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    6 => 0x7fff_ffff,
                    7 => 1u32 << (seed % 32),
                    8 => (1u32 << (seed % 31)) | 1,
                    9 => 0x8000_0001,
                    10 => r.next_u32(),
                    _ => r.next_u32(),
                };
                let hb = high_bits(&mut r, seed);
                c.g[A0][0] = hb | u64::from(x);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = edge_float_bits(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ExecManBase_dtor. ---------------------------------------------------------------------
    // Branches: flags bit 0 clear (vtable stored, whole vtable word returned, no call) and set
    // (vtable stored, __builtin_delete called with whole `this`, `a1 = 1`, live whole `a2`/`a3`,
    // and the callee's whole `v0` returned); high pointer bits on `this`; even/odd and
    // high-bit-only/noncanonical flags.

    pair!(
        old_base_dtor,
        new_base_dtor,
        ssx3_ee::s10::f_00320920__generated,
        a_exec_man_base_dtor
    );

    #[test]
    fn exec_man_base_dtor_boundary() {
        fakes::boundary(old_base_dtor, new_base_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_BASE_DTOR);
            fill(c, &mut r, OBJ, 0x20 / 4);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = flags_case(&mut r, seed);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = edge_float_bits(&mut r, seed);
            c.f[13] = edge_float_bits(&mut r, seed + 1);
        });
    }

    // --- ExecManBase_v11. ----------------------------------------------------------------------
    // No branches; straight-line leaf with no calls and no memory writes; `v0` and `f0` are the
    // untouched incoming values.

    pair!(
        old_v11,
        new_v11,
        ssx3_ee::s10::f_00320950__generated,
        a_exec_man_base_v11_00320950
    );

    #[test]
    fn exec_man_base_v11_00320950_boundary() {
        fakes::boundary_mapped(
            old_v11,
            new_v11,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_V11);
                c.g[V0][0] = full64(&mut r);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[0] = edge_float_bits(&mut r, seed);
                c.f[12] = edge_float_bits(&mut r, seed + 1);
                c.f[13] = edge_float_bits(&mut r, seed + 2);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ExecManBase_v12. ----------------------------------------------------------------------
    // No branches; straight-line leaf with no calls and no memory writes; `v0` and `f0` are the
    // untouched incoming values.

    pair!(
        old_v12,
        new_v12,
        ssx3_ee::s10::f_00320958__generated,
        a_exec_man_base_v12_00320958
    );

    #[test]
    fn exec_man_base_v12_00320958_boundary() {
        fakes::boundary_mapped(
            old_v12,
            new_v12,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_V12);
                c.g[V0][0] = full64(&mut r);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[0] = edge_float_bits(&mut r, seed);
                c.f[12] = edge_float_bits(&mut r, seed + 1);
                c.f[13] = edge_float_bits(&mut r, seed + 2);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputBinding_EvalFloatArgs. -----------------------------------------------------------
    // No branches. Reaches InputMap_EvalFloatArgs (0x321010) with `a0`/`a1` sign-extended from the
    // binding words at `+4`/`+0`, incoming whole `a1`/`a2` lanes as `a2`/`a3`, and incoming
    // `f12`..`f19`; the fake journals all twelve arguments and answers varied whole `v0` and `f0`
    // which the wrapper publishes at `RESULT`/`RESULT+8`.

    pair_vf!(
        old_float_args,
        new_float_args,
        ssx3_ee::s10::f_00320c18__generated,
        a_input_binding_eval_float_args
    );

    #[test]
    fn input_binding_eval_float_args_boundary() {
        fakes::boundary(old_float_args, new_float_args, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FLOAT_ARGS);
            fill(c, &mut r, BINDING, 4);
            let pad = match seed % 4 {
                0 => 0u32,
                1 => 0x8000_0000,
                2 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            let map = match (seed / 4) % 4 {
                0 => 0xffff_ffff,
                1 => 0x8000_0001,
                2 => 0x0001_0000,
                _ => r.next_u32(),
            };
            put_binding(c, seed, pad, map);
            let ret = match seed % 4 {
                0 => 0,
                1 => 0xffff_ffff_8000_0001,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG_RET, ret);
            put32(c, CFG_FLOAT, edge_float_bits(&mut r, seed / 3));
            c.g[A0][0] = high_bits(&mut r, seed) | BINDING as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[0] = edge_float_bits(&mut r, seed + 7);
            for i in 12..20usize {
                c.f[i] = edge_float_bits(&mut r, seed.wrapping_add(i as u32));
            }
        });
    }

    // --- InputBinding_EvalBoolArgs. ------------------------------------------------------------
    // No branches. Reaches InputMap_EvalBoolArgs (0x321188) with `a0`/`a1` sign-extended from the
    // binding words at `+4`/`+0`, incoming whole `a1`/`a2` lanes as `a2`/`a3`, and incoming
    // `f12`..`f19`; the fake journals all twelve arguments and answers varied whole `v0` and `f0`
    // which the wrapper publishes at `RESULT`/`RESULT+8`.

    pair_vf!(
        old_bool_args,
        new_bool_args,
        ssx3_ee::s10::f_00320c70__generated,
        a_input_binding_eval_bool_args
    );

    #[test]
    fn input_binding_eval_bool_args_boundary() {
        fakes::boundary(old_bool_args, new_bool_args, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_BOOL_ARGS);
            fill(c, &mut r, BINDING, 4);
            let pad = match seed % 4 {
                0 => 0u32,
                1 => 0x8000_0000,
                2 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            let map = match (seed / 4) % 4 {
                0 => 0xffff_ffff,
                1 => 0x8000_0001,
                2 => 0x0001_0000,
                _ => r.next_u32(),
            };
            put_binding(c, seed, pad, map);
            let ret = match seed % 4 {
                0 => 0,
                1 => 0xffff_ffff_8000_0001,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG_RET, ret);
            put32(c, CFG_FLOAT, edge_float_bits(&mut r, seed / 3));
            c.g[A0][0] = high_bits(&mut r, seed) | BINDING as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[0] = edge_float_bits(&mut r, seed + 7);
            for i in 12..20usize {
                c.f[i] = edge_float_bits(&mut r, seed.wrapping_add(i as u32));
            }
        });
    }
}

//! `misc_22` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-misc-22`): the EACore global ctor/dtor trampolines, the EIO errno stubs, the
//! MPEG reference-frame setup, the small integer leaf getters, the four power-curve leaves, the
//! four callback-slot constant stores, the `__throw_bad_cast` / `__throw_bad_typeid` tails and
//! the `return s0` epilogue.
//!
//! Guest state stays in guest RAM at its address and layout, through the named offsets below
//! (the `libmpeg_setup_ref_frames` decoder state and its `c[0..3]` reference/current slots, the
//! callback slots written by the constant stores, and the exception object/vtable words). Calls
//! into code that is still register-level are `gcall`s by address, so the call logs match the old
//! bodies'.
//!
//! Floats: the power curves use [`FpuF32`] in the old instruction order (`mov.s` copies the bits,
//! `mul.s` goes through the PS2 float helper). No other function does FPU arithmetic.
//!
//! `f_003A39DC` (0x003a39dc) is a jump-table fragment of the `UIVector` copy dispatcher, which
//! is installed typed: the fragment is unreachable and its entry halts (`docs/porting/fragments.tsv`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stack
//! word the throw tails write below `sp`, stale argument registers for callees that ignore them,
//! and scratch GPR leftovers (`a1` masking, `v1`, `at`, `t0..t6` temporaries of the old
//! bodies). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `__builtin_delete(void *ptr)` (0x0031_7e50).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EACore_StaticInitDestroy(int init, int priority)` (0x0032_0550).
const EACORE_STATIC_INIT_DESTROY: u32 = 0x0032_0550;
/// `__getreent(void)` (0x0041_5fb8).
const __GETREENT: u32 = 0x0041_5fb8;
/// `__cp_push_exception(void *obj, void *type, void *cleanup)` (0x0041_2998).
const CP_PUSH_EXCEPTION: u32 = 0x0041_2998;
/// `__throw(void)` (0x0041_0f48).
const THROW: u32 = 0x0041_0f48;

/// The two exception-handler type words (`bad_cast` and `bad_typeid`).
const BAD_CAST_HANDLER: u32 = 0x0041_5120;
const BAD_TYPEID_HANDLER: u32 = 0x0041_5088;

// --- Throw-tail entries and extents. -----------------------------------------------------------

const BAD_CAST_BASE: u32 = 0x0041_2d08;
const BAD_CAST_END: u32 = 0x0041_2d4c;

const BAD_TYPEID_BASE: u32 = 0x0041_2d88;
const BAD_TYPEID_END: u32 = 0x0041_2dcc;

/// The `return s0` epilogue entry, its reload label and its end.
const RETURN_S0_ENTRY: u32 = 0x0042_1f08;
const RETURN_S0_RELOAD: u32 = 0x0042_1f0c;
const RETURN_S0_END: u32 = 0x0042_1f1c;

// --- MPEG decoder state offsets (`libmpeg_selectPictureRecord`). -------------------------------

/// Picture coding type (`+0x150`) and picture structure (`+0x174`).
const DEC_F150: u32 = 0x150;
const DEC_F174: u32 = 0x174;
/// Field decoded counts summed against the limit.
const DEC_FA0: u32 = 0xa0;
const DEC_FA4: u32 = 0xa4;
/// Pending decode flags.
const DEC_FE8: u32 = 0xe8;
const DEC_F1A4: u32 = 0x1a4;
const DEC_F1A8: u32 = 0x1a8;
/// Reference slots: for channel `i`, `ref0` at `0x1b8 + i*0x10`, `ref1` at `+4`, `cur` at
/// `+8` and `next` at `+0xc`.
const DEC_C0_REF0: u32 = 0x1b8;
const DEC_C0_REF1: u32 = 0x1bc;
const DEC_C0_CUR: u32 = 0x1c0;
const DEC_C0_NEXT: u32 = 0x1c4;
const DEC_C1_REF0: u32 = 0x1c8;
const DEC_C1_REF1: u32 = 0x1cc;
const DEC_C1_CUR: u32 = 0x1d0;
const DEC_C1_NEXT: u32 = 0x1d4;
const DEC_C2_REF0: u32 = 0x1d8;
const DEC_C2_REF1: u32 = 0x1dc;
const DEC_C2_CUR: u32 = 0x1e0;
const DEC_C2_NEXT: u32 = 0x1e4;
/// The `state` word of a picture record (`struct F7F20 + 0x28`).
const RECORD_STATE: u32 = 0x28;
/// The tail copies `decState->t828`/`t830` (two 64-bit words) and these single words into the
/// selected record.
const DEC_TAIL_PAIRS: [(u32, u32); 12] = [
    (0x13c, 0x34),
    (0x188, 0x38),
    (0x178, 0x3c),
    (0x184, 0x40),
    (0x18c, 0x44),
    (0x190, 0x48),
    (0x194, 0x4c),
    (0x198, 0x50),
    (0x19c, 0x54),
    (0x1a0, 0x58),
    (0x148, 0x5c),
    (0x14c, 0x60),
];

// --- Helpers. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EACoreGlobal_dtor (0x0031ff38). -----------------------------------------------------------

/// `void EACoreGlobal_dtor(EACoreGlobal *self, int free)` (0x0031ff38): when bit 0 of `free`
/// is set, delete the global through `__builtin_delete`.
pub fn eacore_global_dtor(c: &mut Cpu, this: u32, free: u32) -> R<()> {
    if free & 1 != 0 {
        gcall(c, BUILTIN_DELETE, [this])?;
    }
    Ok(())
}

fn a_eacore_global_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eacore_global_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

// --- EACore_GlobalCtors / EACore_GlobalDtors (0x00320b28 / 0x00320b48). -------------------------

/// `void EACore_GlobalCtors()` (0x00320b28): run `EACore_StaticInitDestroy(1, 0xffff)`.
pub fn eacore_global_ctors(c: &mut Cpu) -> R<()> {
    gcall(c, EACORE_STATIC_INIT_DESTROY, [1, 0xffff])?;
    Ok(())
}

fn a_eacore_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eacore_global_ctors(c);
    done_void(c, ra, r);
}

/// `void EACore_GlobalDtors()` (0x00320b48): run `EACore_StaticInitDestroy(0, 0xffff)`.
pub fn eacore_global_dtors(c: &mut Cpu) -> R<()> {
    gcall(c, EACORE_STATIC_INIT_DESTROY, [0, 0xffff])?;
    Ok(())
}

fn a_eacore_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eacore_global_dtors(c);
    done_void(c, ra, r);
}

// --- libc_EioStub_45a0 / 45c8 (0x004245a0 / 0x004245c8). ---------------------------------------

/// The shared EIO errno stub: store 5 in `*__getreent()` and return -1 (sign-extended).
fn libc_eio_stub(c: &mut Cpu) -> R<u64> {
    let reent = gcall(c, __GETREENT, NO_ARGS)?;
    c.sw(reent, 5);
    Ok(u64::MAX)
}

/// `int libc_EioStub_45a0()` (0x004245a0).
pub fn libc_eio_stub_45a0(c: &mut Cpu) -> R<u64> {
    libc_eio_stub(c)
}

fn a_libc_eio_stub_45a0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libc_eio_stub_45a0(c);
    done_u64(c, ra, r);
}

/// `int libc_EioStub_45c8()` (0x004245c8).
pub fn libc_eio_stub_45c8(c: &mut Cpu) -> R<u64> {
    libc_eio_stub(c)
}

fn a_libc_eio_stub_45c8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libc_eio_stub_45c8(c);
    done_u64(c, ra, r);
}

// --- libmpeg_SetupRefFrames (0x00407f20). ------------------------------------------------------

fn record_state_is_one(c: &mut Cpu, record: u32) -> bool {
    c.lw(record.wrapping_add(RECORD_STATE)) as u32 == 1
}

fn ref_state_is_one(c: &mut Cpu, state: u32, ptr_off: u32) -> bool {
    let record = c.lw(state.wrapping_add(ptr_off)) as u32;
    record_state_is_one(c, record)
}

/// Both `c[1].ref1` and `c[2].ref1` are in state 1.
fn two_refs_ready(c: &mut Cpu, state: u32) -> bool {
    ref_state_is_one(c, state, DEC_C1_REF1) && ref_state_is_one(c, state, DEC_C2_REF1)
}

/// `int libmpeg_SetupRefFrames(MpegDec *state, int secondField)` (0x00407f20): select and rotate
/// the reference picture slots for the current picture type, set `refsReady`, and copy the
/// decoder fields into the selected record. Returns `refsReady` (0 or 1).
#[allow(clippy::too_many_lines)]
pub fn libmpeg_setup_ref_frames(c: &mut Cpu, state: u32, second_field: u64) -> bool {
    // `T1` (picture structure), `T2` (coding type) and `T3` (limit) of the old body.
    let mut t1 = c.lw(state.wrapping_add(DEC_F174)) as u32 as i32;
    let f150 = c.lw(state.wrapping_add(DEC_F150)) as u32;
    let lim: i64 = if t1 == 3 { 2 } else { 4 };
    let mut t5: u64 = 0;

    if f150 == 3 {
        // `c[i].cur = c[i].next`, with the sum read before the stores as in the twin.
        let fa0 = c.lw(state.wrapping_add(DEC_FA0));
        let fa4 = c.lw(state.wrapping_add(DEC_FA4));
        let next0 = c.lw(state.wrapping_add(DEC_C0_NEXT)) as u32;
        let next1 = c.lw(state.wrapping_add(DEC_C1_NEXT)) as u32;
        let sum = sx((fa0 as u32).wrapping_add(fa4 as u32));
        let next2 = c.lw(state.wrapping_add(DEC_C2_NEXT)) as u32;
        let under = (sum as i64) < lim;
        c.sw(state.wrapping_add(DEC_C0_CUR), next0 as u64);
        c.sw(state.wrapping_add(DEC_C1_CUR), next1 as u64);
        c.sw(state.wrapping_add(DEC_C2_CUR), next2 as u64);
        if !under {
            c.sw(state.wrapping_add(DEC_FE8), 0);
            c.sw(state.wrapping_add(DEC_F1A8), 0);
            c.sw(state.wrapping_add(DEC_F1A4), 0);
        }
        // The pending-flag block (0x407fc8): clear the flag and, when it was set with f1A4 ==
        // 0, clear the three `ref0` states first.
        let fe8 = c.lw(state.wrapping_add(DEC_FE8)) as u32;
        let mut clear_ref0 = false;
        if fe8 != 0 {
            let f1a4 = c.lw(state.wrapping_add(DEC_F1A4)) as u32;
            if f1a4 != 0 {
                c.sw(state.wrapping_add(DEC_FE8), 0);
            } else {
                clear_ref0 = true;
            }
        } else {
            let f1a8 = c.lw(state.wrapping_add(DEC_F1A8)) as u32;
            if f1a8 == 0 {
                c.sw(state.wrapping_add(DEC_FE8), 0);
            } else {
                let f1a4 = c.lw(state.wrapping_add(DEC_F1A4)) as u32;
                if f1a4 != 0 {
                    c.sw(state.wrapping_add(DEC_FE8), 0);
                } else {
                    clear_ref0 = true;
                }
            }
        }
        if clear_ref0 {
            let p0 = c.lw(state.wrapping_add(DEC_C0_REF0)) as u32;
            let p1 = c.lw(state.wrapping_add(DEC_C1_REF0)) as u32;
            c.sw(p0.wrapping_add(RECORD_STATE), 0);
            let p2 = c.lw(state.wrapping_add(DEC_C2_REF0)) as u32;
            c.sw(p1.wrapping_add(RECORD_STATE), 0);
            c.sw(p2.wrapping_add(RECORD_STATE), 0);
            t1 = c.lw(state.wrapping_add(DEC_F174)) as u32 as i32;
            c.sw(state.wrapping_add(DEC_FE8), 0);
        }
        c.sw(state.wrapping_add(DEC_F1A8), 0);
        if t1 == 3 {
            let c0r0 = ref_state_is_one(c, state, DEC_C0_REF0);
            let f1a4 = c.lw(state.wrapping_add(DEC_F1A4)) as u32;
            if (c0r0 || f1a4 != 0) && ref_state_is_one(c, state, DEC_C0_REF1) {
                t5 = 1;
            }
        } else {
            let c1r0 = ref_state_is_one(c, state, DEC_C1_REF0);
            let c2r0 = if c1r0 {
                ref_state_is_one(c, state, DEC_C2_REF0)
            } else {
                false
            };
            let f1a4 = c.lw(state.wrapping_add(DEC_F1A4)) as u32;
            if ((c1r0 && c2r0) || f1a4 != 0) && two_refs_ready(c, state) {
                t5 = 1;
            }
        }
    } else {
        // The non-B-picture path: optionally swap `ref0`/`ref1`, then `cur = ref1`.

        let c0_ref1: u32 = if second_field != 0 {
            c.lw(state.wrapping_add(DEC_C0_REF1)) as u32
        } else {
            let old_c0r0 = c.lw(state.wrapping_add(DEC_C0_REF0));
            let old_c0r1 = c.lw(state.wrapping_add(DEC_C0_REF1));
            c.sw(state.wrapping_add(DEC_C0_REF1), old_c0r0);
            let old_c1r0 = c.lw(state.wrapping_add(DEC_C1_REF0));
            let old_c1r1 = c.lw(state.wrapping_add(DEC_C1_REF1));
            c.sw(state.wrapping_add(DEC_C1_REF1), old_c1r0);
            let old_c2r0 = c.lw(state.wrapping_add(DEC_C2_REF0));
            let old_c2r1 = c.lw(state.wrapping_add(DEC_C2_REF1));
            c.sw(state.wrapping_add(DEC_C0_REF0), old_c0r1);
            c.sw(state.wrapping_add(DEC_C1_REF0), old_c1r1);
            c.sw(state.wrapping_add(DEC_C2_REF0), old_c2r1);
            c.sw(state.wrapping_add(DEC_C2_REF1), old_c2r0);
            c.lw(state.wrapping_add(DEC_C0_REF1)) as u32
        };
        let c1_ref1 = c.lw(state.wrapping_add(DEC_C1_REF1)) as u32;
        let c2_ref1 = c.lw(state.wrapping_add(DEC_C2_REF1)) as u32;
        c.sw(state.wrapping_add(DEC_C0_CUR), c0_ref1 as u64);
        c.sw(state.wrapping_add(DEC_C1_CUR), c1_ref1 as u64);
        c.sw(state.wrapping_add(DEC_C2_CUR), c2_ref1 as u64);
        if t1 == 3 {
            if f150 != 2 {
                t5 = 1;
            } else if ref_state_is_one(c, state, DEC_C0_REF0) {
                t5 = 1;
            }
        } else {
            let x = if t1 == 1 { c2_ref1 } else { c1_ref1 };
            if f150 != 2 {
                t5 = 1;
            } else if second_field != 0 && record_state_is_one(c, x) {
                t5 = 1;
            } else if ref_state_is_one(c, state, DEC_C1_REF0)
                && ref_state_is_one(c, state, DEC_C2_REF0)
            {
                t5 = 1;
            }
        }
    }

    // The switch on the picture structure selects the record to fill (0 for an unknown type,
    // whose writes still go to `0 + offset` as the old body did).
    let cur_rec: u32 = match t1 {
        3 => c.lw(state.wrapping_add(DEC_C0_CUR)) as u32,
        1 => c.lw(state.wrapping_add(DEC_C1_CUR)) as u32,
        2 => c.lw(state.wrapping_add(DEC_C2_CUR)) as u32,
        _ => 0,
    };
    c.sw(cur_rec.wrapping_add(RECORD_STATE), 0);
    let v1 = c.ld(state.wrapping_add(0x828));
    let a0 = c.lw(state.wrapping_add(DEC_F150));
    c.sd(cur_rec.wrapping_add(0x18), v1);
    c.sw(cur_rec.wrapping_add(0x2c), a0);
    let v1 = c.ld(state.wrapping_add(0x830));
    let a0 = c.lw(state.wrapping_add(DEC_F174));
    c.sd(cur_rec.wrapping_add(0x20), v1);
    c.sw(cur_rec.wrapping_add(0x30), a0);
    for (src, dst) in DEC_TAIL_PAIRS {
        let v = c.lw(state.wrapping_add(src));
        c.sw(cur_rec.wrapping_add(dst), v);
    }
    t5 != 0
}

fn a_libmpeg_setup_ref_frames(c: &mut Cpu) {
    let v = libmpeg_setup_ref_frames(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v as u32);
    ret(c);
}

// --- The integer leaves (0x0014583c .. 0x00145924, 0x001e0014). ---------------------------------

pub fn leaf_0014583c() -> u32 {
    4
}
fn a_leaf_0014583c(c: &mut Cpu) {
    set_ret(c, leaf_0014583c());
    ret(c);
}

pub fn leaf_00145844() -> u32 {
    0
}
fn a_leaf_00145844(c: &mut Cpu) {
    set_ret(c, leaf_00145844());
    ret(c);
}

pub fn leaf_0014584c() -> u32 {
    1
}
fn a_leaf_0014584c(c: &mut Cpu) {
    set_ret(c, leaf_0014584c());
    ret(c);
}

pub fn leaf_00145854() -> u32 {
    2
}
fn a_leaf_00145854(c: &mut Cpu) {
    set_ret(c, leaf_00145854());
    ret(c);
}

pub fn leaf_0014585c() -> u32 {
    3
}
fn a_leaf_0014585c(c: &mut Cpu) {
    set_ret(c, leaf_0014585c());
    ret(c);
}

pub fn leaf_001458ec() -> u32 {
    0
}
fn a_leaf_001458ec(c: &mut Cpu) {
    set_ret(c, leaf_001458ec());
    ret(c);
}

pub fn leaf_001458f4() -> u32 {
    1
}
fn a_leaf_001458f4(c: &mut Cpu) {
    set_ret(c, leaf_001458f4());
    ret(c);
}

pub fn leaf_001458fc() -> u32 {
    3
}
fn a_leaf_001458fc(c: &mut Cpu) {
    set_ret(c, leaf_001458fc());
    ret(c);
}

pub fn leaf_00145904() -> u32 {
    2
}
fn a_leaf_00145904(c: &mut Cpu) {
    set_ret(c, leaf_00145904());
    ret(c);
}

pub fn leaf_0014590c() -> u32 {
    5
}
fn a_leaf_0014590c(c: &mut Cpu) {
    set_ret(c, leaf_0014590c());
    ret(c);
}

pub fn leaf_00145914() -> u32 {
    6
}
fn a_leaf_00145914(c: &mut Cpu) {
    set_ret(c, leaf_00145914());
    ret(c);
}

pub fn leaf_0014591c() -> u32 {
    4
}
fn a_leaf_0014591c(c: &mut Cpu) {
    set_ret(c, leaf_0014591c());
    ret(c);
}

pub fn leaf_00145924() -> u32 {
    0
}
fn a_leaf_00145924(c: &mut Cpu) {
    set_ret(c, leaf_00145924());
    ret(c);
}

pub fn leaf_001e0014() -> u32 {
    1
}
fn a_leaf_001e0014(c: &mut Cpu) {
    set_ret(c, leaf_001e0014());
    ret(c);
}

// --- The power-curve leaves (0x00394a44 .. 0x00394a70). -----------------------------------------

/// `float PowerCurve_One(float x)` (0x00394a44): returns 1.0 (`mtc1` of `0x3f800000`).
pub fn power_curve_one(_input: FpuF32) -> FpuF32 {
    FpuF32(0x3f80_0000)
}
fn a_power_curve_one(c: &mut Cpu) {
    let v = power_curve_one(FpuF32(c.f[12]));
    set_fret(c, v);
    ret(c);
}

/// `float PowerCurve_Linear(float x)` (0x00394a54): returns `x`.
pub fn power_curve_linear(input: FpuF32) -> FpuF32 {
    input
}
fn a_power_curve_linear(c: &mut Cpu) {
    let v = power_curve_linear(FpuF32(c.f[12]));
    set_fret(c, v);
    ret(c);
}

/// `float PowerCurve_Pow2(float x)` (0x00394a5c): `x * x`.
pub fn power_curve_pow2(input: FpuF32) -> FpuF32 {
    input * input
}
fn a_power_curve_pow2(c: &mut Cpu) {
    let v = power_curve_pow2(FpuF32(c.f[12]));
    set_fret(c, v);
    ret(c);
}

/// `float PowerCurve_Pow3(float x)` (0x00394a64): `(x * x) * x`.
pub fn power_curve_pow3(input: FpuF32) -> FpuF32 {
    let square = input * input;
    square * input
}
fn a_power_curve_pow3(c: &mut Cpu) {
    let v = power_curve_pow3(FpuF32(c.f[12]));
    set_fret(c, v);
    ret(c);
}

/// `float PowerCurve_Pow4(float x)` (0x00394a70): `((x * x) * x) * x`.
pub fn power_curve_pow4(input: FpuF32) -> FpuF32 {
    let square = input * input;
    let cube = square * input;
    cube * input
}
fn a_power_curve_pow4(c: &mut Cpu) {
    let v = power_curve_pow4(FpuF32(c.f[12]));
    set_fret(c, v);
    ret(c);
}

// --- The callback-slot constant stores (0x003c559c .. 0x003c55cc). ------------------------------

/// Store `value` at `*a1` and return 0.
fn store_const(c: &mut Cpu, a1: u64, value: u32) -> u64 {
    c.sw(a1 as u32, value as u64);
    0
}

macro_rules! store_const_adapter {
    ($adapter:ident, $core:ident) => {
        fn $adapter(c: &mut Cpu) {
            let v = $core(c, arg64(c, 1));
            c.g[V0][0] = v;
            ret(c);
        }
    };
}

/// `0x003c559c`: store `0x4958e8` at `*a1`, return 0.
pub fn store_const_4958e8(c: &mut Cpu, a1: u64) -> u64 {
    store_const(c, a1, 0x0049_58e8)
}
store_const_adapter!(a_store_const_4958e8, store_const_4958e8);

/// `0x003c55ac`: store `0x4958f0` at `*a1`, return 0.
pub fn store_const_4958f0(c: &mut Cpu, a1: u64) -> u64 {
    store_const(c, a1, 0x0049_58f0)
}
store_const_adapter!(a_store_const_4958f0, store_const_4958f0);

/// `0x003c55bc`: store `0x4958f8` at `*a1`, return 0.
pub fn store_const_4958f8(c: &mut Cpu, a1: u64) -> u64 {
    store_const(c, a1, 0x0049_58f8)
}
store_const_adapter!(a_store_const_4958f8, store_const_4958f8);

/// `0x003c55cc`: store `0x495910` at `*a1`, return 0.
pub fn store_const_495910(c: &mut Cpu, a1: u64) -> u64 {
    store_const(c, a1, 0x0049_5910)
}
store_const_adapter!(a_store_const_495910, store_const_495910);

// --- The throw tails (0x00412d08 / 0x00412d88). ------------------------------------------------

/// The common body entered at `base+0x10`: store `s2 - 0x6748` at the caller's `sp`, call the
/// exception's type-info getter (`*(*(s0)+4)()`), push the handler record, throw, and tail into
/// `tail` (a noreturn continuation in the real runtime).
fn throw_obj_common(c: &mut Cpu, s0: u32, s2: u32, handler: u32, tail: u32) -> R<()> {
    let sp = c.g[SP][0] as u32;
    let v = sx(s2.wrapping_sub(0x6748));
    c.sw(sp, v);
    let vtable = c.lw(s0) as u32;
    let getter = c.lw(vtable.wrapping_add(4)) as u32;
    let typeinfo = gcall(c, getter, NO_ARGS)?;
    let _ = gcall(c, CP_PUSH_EXCEPTION, [s0, typeinfo, handler])?;
    let _ = gcall(c, THROW, NO_ARGS)?;
    let _ = gcall(c, tail, NO_ARGS)?;
    Ok(())
}

fn throw_obj_tail(c: &mut Cpu, base: u32, handler: u32, tail: u32) -> R<()> {
    let pc = c.pc;
    if pc == base {
        let s0 = c.g[S0][0] as u32;
        let s1 = c.g[S1][0] as u32;
        c.sw(s0, s1 as u64);
        let s2 = c.g[S2][0] as u32;
        throw_obj_common(c, s0, s2, handler, tail)
    } else if pc == base + 8 {
        let _ = gcall(c, THROW, NO_ARGS)?;
        let s0 = c.g[S0][0] as u32;
        let s2 = c.g[S2][0] as u32;
        throw_obj_common(c, s0, s2, handler, tail)
    } else if pc == base + 0x10 {
        let s0 = c.g[S0][0] as u32;
        let s2 = c.g[S2][0] as u32;
        throw_obj_common(c, s0, s2, handler, tail)
    } else {
        c.jump_out(pc, base, tail);
        Ok(())
    }
}

/// `__throw_bad_cast` tail (0x00412d08): throws the allocated `bad_cast`.
pub fn f_00412d08(c: &mut Cpu) -> R<()> {
    throw_obj_tail(c, BAD_CAST_BASE, BAD_CAST_HANDLER, BAD_CAST_END)
}

fn a_f_00412d08(c: &mut Cpu) {
    let _ = f_00412d08(c);
}

/// `__throw_bad_typeid` tail (0x00412d88): throws the allocated `bad_typeid`.
pub fn f_00412d88(c: &mut Cpu) -> R<()> {
    throw_obj_tail(c, BAD_TYPEID_BASE, BAD_TYPEID_HANDLER, BAD_TYPEID_END)
}

fn a_f_00412d88(c: &mut Cpu) {
    let _ = f_00412d88(c);
}

// --- The `return s0` epilogue (0x00421f08). -----------------------------------------------------

fn return_s0_epilogue(c: &mut Cpu) {
    let sp = c.g[SP][0] as u32;
    let ra = c.ld(sp);
    c.lq(S0, sp.wrapping_add(0x10));
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(sp.wrapping_add(0x20));
    c.pc = ra as u32;
}

/// Epilogue `return s0` of a function (0x00421f08, resumable at 0x00421f0c): reload `ra` and
/// `s0`, drop the 0x20-byte frame.
pub fn f_00421f08(c: &mut Cpu) {
    match c.pc {
        RETURN_S0_ENTRY => {
            c.g[V0][0] = c.g[S0][0];
            return_s0_epilogue(c);
        }
        RETURN_S0_RELOAD => return_s0_epilogue(c),
        pc => c.jump_out(pc, RETURN_S0_ENTRY, RETURN_S0_END),
    }
}

fn a_f_00421f08(c: &mut Cpu) {
    f_00421f08(c);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `f_003A39DC` (0x003a39dc) is held out under Rule 4 (a four-byte jump-table handler of the
/// held `UIVector` dispatcher whose loop head is `0x003a_3820` and whose tail is `0x003a_39e0`);
/// its old body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_ff38, a_eacore_global_dtor, "EACoreGlobal_dtor"),
    (0x0032_0b28, a_eacore_global_ctors, "EACore_GlobalCtors"),
    (0x0032_0b48, a_eacore_global_dtors, "EACore_GlobalDtors"),
    (0x0042_45a0, a_libc_eio_stub_45a0, "libc_EioStub_45a0"),
    (0x0042_45c8, a_libc_eio_stub_45c8, "libc_EioStub_45c8"),
    (
        0x0040_7f20,
        a_libmpeg_setup_ref_frames,
        "libmpeg_SetupRefFrames",
    ),
    (0x0014_583c, a_leaf_0014583c, "leaf_0014583c"),
    (0x0014_5844, a_leaf_00145844, "leaf_00145844"),
    (0x0014_584c, a_leaf_0014584c, "leaf_0014584c"),
    (0x0014_5854, a_leaf_00145854, "leaf_00145854"),
    (0x0014_585c, a_leaf_0014585c, "leaf_0014585c"),
    (0x0014_58ec, a_leaf_001458ec, "leaf_001458ec"),
    (0x0014_58f4, a_leaf_001458f4, "leaf_001458f4"),
    (0x0014_58fc, a_leaf_001458fc, "leaf_001458fc"),
    (0x0014_5904, a_leaf_00145904, "leaf_00145904"),
    (0x0014_590c, a_leaf_0014590c, "leaf_0014590c"),
    (0x0014_5914, a_leaf_00145914, "leaf_00145914"),
    (0x0014_591c, a_leaf_0014591c, "leaf_0014591c"),
    (0x0014_5924, a_leaf_00145924, "leaf_00145924"),
    (0x001e_0014, a_leaf_001e0014, "leaf_001e0014"),
    (0x0039_4a44, a_power_curve_one, "PowerCurve_One"),
    (0x0039_4a54, a_power_curve_linear, "PowerCurve_Linear"),
    (0x0039_4a5c, a_power_curve_pow2, "PowerCurve_Pow2"),
    (0x0039_4a64, a_power_curve_pow3, "PowerCurve_Pow3"),
    (0x0039_4a70, a_power_curve_pow4, "PowerCurve_Pow4"),
    (0x003c_559c, a_store_const_4958e8, "store_const_4958e8"),
    (0x003c_55ac, a_store_const_4958f0, "store_const_4958f0"),
    (0x003c_55bc, a_store_const_4958f8, "store_const_4958f8"),
    (0x003c_55cc, a_store_const_495910, "store_const_495910"),
    (0x0041_2d08, a_f_00412d08, "f_00412d08"),
    (0x0041_2d88, a_f_00412d88, "f_00412d88"),
    (0x0042_1f08, a_f_00421f08, "f_00421f08"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_22`).
    const GATE: u32 = DATA + 0x4a60;
    const MAGIC: u32 = 0x5e32_0037;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_DELETE: u32 = F + 0x10;
    const CFG_GETREENT: u32 = F + 0x14;
    const CFG_THROW_LIMIT: u32 = F + 0x20;
    const CNT_THROW: u32 = F + 0x24;
    const REENT: u32 = F + 0x100;

    const UNWOUND_PC: u32 = 0xdead_0000;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fake callees (the real bodies run when the gate is off). ------------------------

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        if c.bus.read32(CFG_DELETE) != 0 {
            c.g[V0][0] = sx(0x1111_2222);
            c.pc = UNWOUND_PC;
        } else {
            answer(c, 0x3333_4444);
        }
    }

    fn fake_eacore_sid(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eacore_sid),
                ssx3_ee::s10::f_00320550__generated,
            );
        }
        answer(c, 0x6666_7777);
    }

    fn fake_getreent(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_getreent),
                ssx3_ee::s15::f_00415fb8__generated,
            );
        }
        if c.bus.read32(CFG_GETREENT) != 0 {
            c.g[V0][0] = sx(0x8888_9999);
            c.pc = UNWOUND_PC;
        } else {
            answer(c, REENT);
        }
    }

    fn fake_cp_push(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_cp_push),
                ssx3_ee::s15::f_00412998__generated,
            );
        }
        answer(c, 0xaaaa_bbbb);
    }

    fn fake_throw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_throw),
                ssx3_ee::s15::f_00410f48__generated,
            );
        }
        let n = c.bus.read32(CNT_THROW);
        c.bus.write32(CNT_THROW, n + 1);
        let limit = c.bus.read32(CFG_THROW_LIMIT);
        if n < limit {
            answer(c, 0xcccc_dddd);
        } else {
            c.g[V0][0] = sx(0xeeee_ffff);
            c.pc = UNWOUND_PC;
        }
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320550),
            fake_eacore_sid,
            prev_cell(fake_eacore_sid),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00415FB8),
            fake_getreent,
            prev_cell(fake_getreent),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00412998),
            fake_cp_push,
            prev_cell(fake_cp_push),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00410F48),
            fake_throw,
            prev_cell(fake_throw),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- Wrapper helpers. ----------------------------------------------------------------------

    macro_rules! pair_v0 {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                $oldf(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $newf(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, c.pc as u64);
            }
        };
    }

    // --- EACoreGlobal_dtor / EACore_GlobalCtors / EACore_GlobalDtors. ---------------------------

    /// All arms: `free & 1` clear and set (including high-half-only flags), delete returning
    /// and unwinding (the old frame's stack save is inside the skipped window), and both dtor
    /// trampolines' single `EACore_StaticInitDestroy` call with `(1, 0xffff)` / `(0, 0xffff)`.
    #[test]
    fn eacore_global_dtor_boundary() {
        pair_v0!(
            old,
            new,
            ssx3_ee::s10::f_0031ff38__generated,
            a_eacore_global_dtor
        );
        fakes::boundary_mapped(
            old,
            new,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_ff38);
                arm(c);
                c.bus.write32(CFG_DELETE, (seed % 4 == 3) as u32);
                let this = F + 0x2000 + 4 * (seed % 8);
                c.bus.write32(this, r.next_u32());
                c.g[A0][0] = this as u64;
                c.g[A1][0] = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_fffe,
                    5 => 0xffff_ffff,
                    6 => 0x1_0000_0001,
                    _ => 0x1_0000_0000,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Both trampolines call `EACore_StaticInitDestroy` with `(1, 0xffff)` or `(0, 0xffff)`.
    #[test]
    fn eacore_global_ctors_boundary() {
        pair_v0!(
            old,
            new,
            ssx3_ee::s10::f_00320b28__generated,
            a_eacore_global_ctors
        );
        fakes::boundary_mapped(
            old,
            new,
            32,
            &|c, seed| {
                prepare(c, seed, 0x0032_0b28);
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn eacore_global_dtors_boundary() {
        pair_v0!(
            old,
            new,
            ssx3_ee::s10::f_00320b48__generated,
            a_eacore_global_dtors
        );
        fakes::boundary_mapped(
            old,
            new,
            32,
            &|c, seed| {
                prepare(c, seed, 0x0032_0b48);
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libc_EioStub_45a0 / 45c8. -------------------------------------------------------------

    /// Both EIO stubs: `__getreent` returning (the errno word becomes 5 and `v0` is full -1) and
    /// unwinding (nothing stored, the callee's `v0` left).
    macro_rules! eio_test {
        ($test:ident, $entry:expr, $oldf:path, $newf:path) => {
            #[test]
            fn $test() {
                pair_v0!(old, new, $oldf, $newf);
                fakes::boundary_mapped(
                    old,
                    new,
                    64,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        arm(c);
                        c.bus.write32(CFG_GETREENT, (seed % 4 == 3) as u32);
                        c.bus.write32(REENT, r.next_u32());
                        c.bus.write32(REENT + 4, r.next_u32());
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    eio_test!(
        libc_eio_stub_45a0_boundary,
        0x0042_45a0,
        ssx3_ee::s15::f_004245a0__generated,
        a_libc_eio_stub_45a0
    );
    eio_test!(
        libc_eio_stub_45c8_boundary,
        0x0042_45c8,
        ssx3_ee::s15::f_004245c8__generated,
        a_libc_eio_stub_45c8
    );

    // --- libmpeg_SetupRefFrames. ---------------------------------------------------------------

    const LIBMPEG_BLOCKS: [(u32, u32); 9] = [
        (3, 3),
        (3, 1),
        (3, 2),
        (3, 0),
        (2, 3),
        (2, 1),
        (2, 4),
        (0, 3),
        (0, 0),
    ];

    /// Leaf (no calls). 576 seeds = 9 blocks of 64 reference-state combinations:
    /// * `f150 == 3` blocks with `f174` 3, 1, 2 and 0: the sum below/above the limit, every
    ///   `fE8`/`f1A8`/`f1A4` clear combination, the ref0-state clear and its `f174` reload, the
    ///   `f174 == 3` single-ref test (`ref0` state 1 or `f1A4 != 0`, plus `ref1` state 1/not) and
    ///   the `f174 != 3` two-ref test (`ref0` of channels 1 and 2, or `f1A4`, plus both `ref1`
    ///   states).
    /// * `f150 == 2` blocks with `f174` 3, 1 and 4: the swap and no-swap paths (second field zero,
    ///   one, and high-word-only), the `f174 == 3` `ref0` test, the `x` (`c2.ref1` vs `c1.ref1`)
    ///   test and the two-`ref0` test; the 4 value also takes the signed >=3 default switch arm.
    /// * `f150 == 0` blocks with `f174` 3 and 0: the non-2 non-3 arms and the signed <3 default
    ///   switch arm.
    /// All three switch cases (cur from `c0`/`c1`/`c2`) and the unknown-structure default (writes
    /// at `0x28..0x60`) occur. Not reached: an aliasing record pointer that overwrites a state
    /// field between the reads and the tail copy.
    #[test]
    fn libmpeg_setup_ref_frames_boundary() {
        pair_v0!(
            old,
            new,
            ssx3_ee::s15::f_00407f20__generated,
            a_libmpeg_setup_ref_frames
        );
        fakes::boundary_mapped(
            old,
            new,
            576,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_7f20);
                let state = F + 0x4000;
                for i in 0..0x210u32 {
                    c.bus.write32(state + 4 * i, r.next_u32());
                }
                let refs = [
                    F + 0x8000,
                    F + 0x8080,
                    F + 0x8100,
                    F + 0x8180,
                    F + 0x8200,
                    F + 0x8280,
                ];
                for (i, &base) in refs.iter().enumerate() {
                    for j in 0..0x20u32 {
                        c.bus.write32(base + 4 * j, r.next_u32());
                    }
                    c.bus.write32(base + RECORD_STATE, ((seed >> i) & 1) as u32);
                }
                let scratch = [F + 0x8400, F + 0x8500, F + 0x8600];
                for &base in &scratch {
                    for j in 0..0x40u32 {
                        c.bus.write32(base + 4 * j, r.next_u32());
                    }
                }
                for (off, ptr) in [
                    (DEC_C0_REF0, refs[0]),
                    (DEC_C0_REF1, refs[1]),
                    (DEC_C1_REF0, refs[2]),
                    (DEC_C1_REF1, refs[3]),
                    (DEC_C2_REF0, refs[4]),
                    (DEC_C2_REF1, refs[5]),
                    (DEC_C0_NEXT, scratch[0]),
                    (DEC_C1_NEXT, scratch[1]),
                    (DEC_C2_NEXT, scratch[2]),
                ] {
                    c.bus.write32(state + off, ptr);
                }
                let block = (seed / 64) as usize;
                let (f150, f174) = LIBMPEG_BLOCKS[block];
                c.bus.write32(state + DEC_F150, f150);
                c.bus.write32(state + DEC_F174, f174);
                let low = seed & 0x3f;
                let e8 = ((low >> 0) ^ (low >> 3)) & 1;
                let a8 = ((low >> 1) ^ (low >> 4)) & 1;
                let a4 = ((low >> 2) ^ (low >> 5)) & 1;
                c.bus.write32(state + DEC_FE8, e8);
                c.bus.write32(state + DEC_F1A8, a8);
                c.bus.write32(state + DEC_F1A4, a4);
                c.bus.write32(state + DEC_FA0, seed % 5);
                c.bus.write32(state + DEC_FA4, (seed / 5) % 4);
                let second = if low & 1 == 0 {
                    0
                } else if low & 2 == 0 {
                    1
                } else {
                    0x1_0000_0000
                };
                c.g[A0][0] = sx(state);
                c.g[A1][0] = second;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The integer leaves. -------------------------------------------------------------------

    macro_rules! leaf_test {
        ($test:ident, $entry:expr, $oldf:path, $newf:path) => {
            #[test]
            fn $test() {
                pair_v0!(old, new, $oldf, $newf);
                fakes::boundary_mapped(
                    old,
                    new,
                    16,
                    &|c, seed| {
                        prepare(c, seed, $entry);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    leaf_test!(
        leaf_0014583c_boundary,
        0x0014_583c,
        ssx3_ee::s01::f_0014583c__generated,
        a_leaf_0014583c
    );
    leaf_test!(
        leaf_00145844_boundary,
        0x0014_5844,
        ssx3_ee::s01::f_00145844__generated,
        a_leaf_00145844
    );
    leaf_test!(
        leaf_0014584c_boundary,
        0x0014_584c,
        ssx3_ee::s01::f_0014584c__generated,
        a_leaf_0014584c
    );
    leaf_test!(
        leaf_00145854_boundary,
        0x0014_5854,
        ssx3_ee::s01::f_00145854__generated,
        a_leaf_00145854
    );
    leaf_test!(
        leaf_0014585c_boundary,
        0x0014_585c,
        ssx3_ee::s01::f_0014585c__generated,
        a_leaf_0014585c
    );
    leaf_test!(
        leaf_001458ec_boundary,
        0x0014_58ec,
        ssx3_ee::s01::f_001458ec__generated,
        a_leaf_001458ec
    );
    leaf_test!(
        leaf_001458f4_boundary,
        0x0014_58f4,
        ssx3_ee::s01::f_001458f4__generated,
        a_leaf_001458f4
    );
    leaf_test!(
        leaf_001458fc_boundary,
        0x0014_58fc,
        ssx3_ee::s01::f_001458fc__generated,
        a_leaf_001458fc
    );
    leaf_test!(
        leaf_00145904_boundary,
        0x0014_5904,
        ssx3_ee::s01::f_00145904__generated,
        a_leaf_00145904
    );
    leaf_test!(
        leaf_0014590c_boundary,
        0x0014_590c,
        ssx3_ee::s01::f_0014590c__generated,
        a_leaf_0014590c
    );
    leaf_test!(
        leaf_00145914_boundary,
        0x0014_5914,
        ssx3_ee::s01::f_00145914__generated,
        a_leaf_00145914
    );
    leaf_test!(
        leaf_0014591c_boundary,
        0x0014_591c,
        ssx3_ee::s01::f_0014591c__generated,
        a_leaf_0014591c
    );
    leaf_test!(
        leaf_00145924_boundary,
        0x0014_5924,
        ssx3_ee::s01::f_00145924__generated,
        a_leaf_00145924
    );
    leaf_test!(
        leaf_001e0014_boundary,
        0x001e_0014,
        ssx3_ee::s04::f_001e0014__generated,
        a_leaf_001e0014
    );

    // --- The power curves. ---------------------------------------------------------------------

    macro_rules! power_test {
        ($test:ident, $entry:expr, $oldf:path, $newf:path) => {
            #[test]
            fn $test() {
                fn old(c: &mut Cpu) {
                    $oldf(c);
                    c.bus.write32(RESULT, c.f[0]);
                    c.bus.write64(RESULT_PC, c.pc as u64);
                }
                fn new(c: &mut Cpu) {
                    $newf(c);
                    c.bus.write32(RESULT, c.f[0]);
                    c.bus.write64(RESULT_PC, c.pc as u64);
                }
                fakes::boundary_mapped(
                    old,
                    new,
                    64,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        c.f[12] = r.edge_f32();
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    power_test!(
        power_curve_one_boundary,
        0x0039_4a44,
        ssx3_ee::s13::f_00394a44__generated,
        a_power_curve_one
    );
    power_test!(
        power_curve_linear_boundary,
        0x0039_4a54,
        ssx3_ee::s13::f_00394a54__generated,
        a_power_curve_linear
    );
    power_test!(
        power_curve_pow2_boundary,
        0x0039_4a5c,
        ssx3_ee::s13::f_00394a5c__generated,
        a_power_curve_pow2
    );
    power_test!(
        power_curve_pow3_boundary,
        0x0039_4a64,
        ssx3_ee::s13::f_00394a64__generated,
        a_power_curve_pow3
    );
    power_test!(
        power_curve_pow4_boundary,
        0x0039_4a70,
        ssx3_ee::s13::f_00394a70__generated,
        a_power_curve_pow4
    );

    // --- The callback-slot constant stores. ----------------------------------------------------

    fn drop_epilogue(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x003c_55dc {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    macro_rules! store_const_test {
        ($test:ident, $entry:expr, $oldf:path, $newf:path) => {
            #[test]
            fn $test() {
                pair_v0!(old, new, $oldf, $newf);
                fakes::boundary_mapped(
                    old,
                    new,
                    64,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        let slot = F + 0x1000 + 4 * (seed % 16);
                        c.bus.write32(slot, r.next_u32());
                        let high = match seed % 4 {
                            0 => 0,
                            1 => 0x1_0000_0000,
                            2 => 0xffff_ffff_0000_0000,
                            _ => (r.next_u32() as u64) << 32,
                        };
                        c.g[A1][0] = high | slot as u64;
                    },
                    drop_epilogue,
                    &[],
                );
            }
        };
    }

    store_const_test!(
        store_const_4958e8_boundary,
        0x003c_559c,
        ssx3_ee::s13::f_003c559c__generated,
        a_store_const_4958e8
    );
    store_const_test!(
        store_const_4958f0_boundary,
        0x003c_55ac,
        ssx3_ee::s13::f_003c55ac__generated,
        a_store_const_4958f0
    );
    store_const_test!(
        store_const_4958f8_boundary,
        0x003c_55bc,
        ssx3_ee::s13::f_003c55bc__generated,
        a_store_const_4958f8
    );
    store_const_test!(
        store_const_495910_boundary,
        0x003c_55cc,
        ssx3_ee::s13::f_003c55cc__generated,
        a_store_const_495910
    );

    // --- The throw tails. ----------------------------------------------------------------------

    /// `start`'s slot at every `pc`, as the skeleton build's wrapper runs it. The generated
    /// wrappers of `0x0041_2d08` / `0x0041_2d88` send entries other than the start (the throw
    /// entries `0x0041_2d10` / `0x0041_2d90` the `0x0041_2d4c` / `0x0041_2dcc` tails jump to) to
    /// the generated body, the skeleton's to the port: without this table a record (with the
    /// oracle) and a replay would run different code after the tail jump.
    fn throw_tail_via_slot(c: &mut Cpu, start: u32) {
        ssx3_ee_rt::prof::enter(c, start);
        let port = ssx3_ee::get_override(start).expect("the throw tail has a slot");
        port(c);
    }

    fn bad_cast_tail_via_slot(c: &mut Cpu) {
        throw_tail_via_slot(c, 0x0041_2d08);
    }

    fn bad_typeid_tail_via_slot(c: &mut Cpu) {
        throw_tail_via_slot(c, 0x0041_2d88);
    }

    /// The game's function table with both throw tails' entries going through their slots
    /// ([`throw_tail_via_slot`]). Registered by the fixture of a test run in its own process
    /// (`fakes::in_child`): the function table is the process's.
    fn throw_tail_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE.get_or_init(|| {
            let mut table = ssx3_ee::FUNCTIONS.to_vec();
            for (start, entry, f) in [
                (
                    0x0041_2d08,
                    0x0041_2d10,
                    bad_cast_tail_via_slot as fn(&mut Cpu),
                ),
                (0x0041_2d88, 0x0041_2d90, bad_typeid_tail_via_slot),
            ] {
                let e = table
                    .iter_mut()
                    .find(|e| e.start == start)
                    .expect("the throw tail is in the function table");
                assert!(e.start < entry && entry < e.end);
                e.f = f;
            }
            table
        })
    }

    /// The three entries (base, base+8, base+0x10) plus an unknown entry (`jump_out`); the
    /// type-info getter is the real `0x1406c0` leaf, `__cp_push_exception` and `__throw` are the
    /// gated fakes, and `__throw` returns 0/1/2 times before unwinding (so the common body, the
    /// tail call into `0x412d4c`/`0x412dcc`, the rethrow entry and the unwind propagation all
    /// run). In its own process: the tail's jump back into the throw entry reaches the port
    /// through its slot on both sides and in both builds ([`throw_tail_table`]).
    macro_rules! throw_tail_test {
        ($test:ident, $base:expr, $oldf:path, $newf:path) => {
            #[test]
            fn $test() {
                pair_v0!(old, new, $oldf, $newf);
                fakes::in_child(module_path!(), stringify!($test), || {
                    fakes::boundary_mapped(
                        old,
                        new,
                        48,
                        &|c, seed| {
                            ssx3_ee_rt::funcs::register_functions(throw_tail_table());
                            prepare(c, seed, $base);
                            arm(c);
                            c.bus.write32(CFG_THROW_LIMIT, seed % 3);
                            c.bus.write32(CNT_THROW, 0);
                            let obj = F + 0x2000;
                            let vt = F + 0x2100;
                            c.bus.write32(obj, vt);
                            c.bus.write32(obj + 4, 0x1234_5678);
                            c.bus.write32(vt + 4, 0x0014_06c0);
                            c.g[S0][0] = sx(obj);
                            c.g[S1][0] = sx(vt);
                            c.g[S2][0] = sx(0x004a_0000);
                            let off = [0u32, 8, 0x10, 0x20][(seed / 3 % 4) as usize];
                            c.pc = $base + off;
                        },
                        fakes::kernel_map,
                        &[],
                    );
                });
            }
        };
    }

    throw_tail_test!(
        f_00412d08_boundary,
        0x0041_2d08,
        ssx3_ee::s15::f_00412d08__generated,
        a_f_00412d08
    );
    throw_tail_test!(
        f_00412d88_boundary,
        0x0041_2d88,
        ssx3_ee::s15::f_00412d88__generated,
        a_f_00412d88
    );

    // --- f_00421f08 (`return s0` epilogue). ----------------------------------------------------

    /// The entry (sets `v0 = s0` before restoring `s0`), the reload label (leaves `v0`) and an
    /// unknown pc (`jump_out`), with a filled 0x20-byte frame whose restored `ra`, `s0` lanes
    /// and `sp` are stored to RESULT by both wrappers.
    #[test]
    fn f_00421f08_boundary() {
        const R_V0: u32 = F + 0x40;
        const R_S0_LO: u32 = F + 0x48;
        const R_S0_HI: u32 = F + 0x50;
        const R_SP: u32 = F + 0x58;
        const R_PC: u32 = F + 0x60;
        fn old(c: &mut Cpu) {
            ssx3_ee::s15::f_00421f08__generated(c);
            c.bus.write64(R_V0, c.g[V0][0]);
            c.bus.write64(R_S0_LO, c.g[S0][0]);
            c.bus.write64(R_S0_HI, c.g[S0][1]);
            c.bus.write64(R_SP, c.g[SP][0]);
            c.bus.write64(R_PC, c.pc as u64);
        }
        fn new(c: &mut Cpu) {
            a_f_00421f08(c);
            c.bus.write64(R_V0, c.g[V0][0]);
            c.bus.write64(R_S0_LO, c.g[S0][0]);
            c.bus.write64(R_S0_HI, c.g[S0][1]);
            c.bus.write64(R_SP, c.g[SP][0]);
            c.bus.write64(R_PC, c.pc as u64);
        }
        fakes::boundary_mapped(
            old,
            new,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_1f08);
                let sp = c.g[SP][0] as u32;
                for i in 0..8u32 {
                    c.bus.write32(sp + 4 * i, r.next_u32());
                }
                let ret = 0x0040_0000u32.wrapping_add(8 * seed);
                c.bus.write32(sp, ret);
                c.pc = match seed % 3 {
                    0 => 0x0042_1f08,
                    1 => 0x0042_1f0c,
                    _ => 0x0042_1f10,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }
}

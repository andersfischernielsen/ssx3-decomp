//! `ps2main` (BX library), native (cluster n29, list `list-n29-bx-ps2main-1`): the 4x4
//! determinant/adjugate helpers, the boot-time system initialiser, `ssx_main`, the loader
//! shutdown/re-exec helper and the two quaternion helpers.
//!
//! Guest layouts stay where the remaining register-level readers see them: matrices and
//! quaternions are read/written in place; `gp + 0x2a74` is `cAppMan_TheAppMan`; `gp + 0xda4` is
//! the `bxIop_instance` pointer; the `cAppMan` vtable pointer is at `+0x5c` and its
//! `loadexecpurge` slot is the entry at `+0x10`; the `PS2ExecMan` vtable is installed at `+8`.
//! Calls into code that is still register-level (or owned by another area) stay `call_full`
//! calls by address with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'.
//!
//! Floats: `Mat4_Adjoint`/`Mat4_Determinant` pass raw float words through `Math_Det3x3`'s FPU
//! lanes (`f12`..`f19` plus the ninth argument on the caller stack at `sp + 0`) and combine the
//! determinant results with [`FpuF32`] in the old operation order. `Quat_RotateTowards` runs
//! its VU0 macro arithmetic on [`VuF32`] (cross product, reciprocal length, quaternion product)
//! and mirrors the pure `Math_SinCos` core from `ssx3_game_util::math_sincos` (this crate does
//! not depend on `ssx3-game-util`); its old `Math_SinCos` call (0x0031_be50) is folded away and
//! dropped in the boundary map. `Quat_Slerp` is the value core `quat_slerp_value` (both
//! quaternions by value, for typed callers) behind the pointer entry; the core keeps its
//! `Math_Asin`/`Math_Sin` calls by address (with the `.data`/`.lit4` constants loaded by
//! `elf_image` in the fixture) and does all FPU arithmetic on [`FpuF32`] in the compiled order.
//! `ssx_SystemInit`/`ssx_main`/`ssx_LoadExecPS2` are integer/pointer code only; their immediate
//! float/doubleword constants are embedded from `.data`/`.lit4`.
//!
//! Guest memory lent to callees (`scratch::lend`, #408):
//! - `Mat4_Adjoint`/`Mat4_Determinant`: `Math_Det3x3`'s ninth float argument at the callee's
//!   `sp + 0` (a fixed ABI argument, not a private local).
//! - `ssx_SystemInit`: the 8-byte clock buffer written by native `sceCdReadClock` (0x0040_2520,
//!   `ssx3-game-sys::cdvd`) and read back once for the RNG seed, and the 0x24-byte
//!   `sIoCfg_SysInit` settings block written by native `EAFile_GetSettings` (0x003d_e928),
//!   patched by typed code and passed once to native `EAFile_SetSettings` (0x003d_e9b8), which
//!   copies it (`ssx3-game-sys::eafile`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, the VU0 register/ACC/Q leftovers of
//! `Quat_RotateTowards` (no known consumer reads them; the boundary oracle compares RAM and guest
//! calls), and volatile FPU/FCC leftovers. Kernel services: none (all old callees are guest
//! functions, now native owners in this crate or `ssx3-game-sys`).

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const MATH_DET3X3: u32 = 0x0031_b098;
const MATH_ASIN: u32 = 0x0031_c128;
const MATH_SIN: u32 = 0x0031_bf60;

const SSX_IOP_INIT: u32 = 0x0031_9610;
const SSX_LOAD_IOP_MODULE: u32 = 0x0031_9718;
const RAND_SEED_MAIN: u32 = 0x0031_77c8;
const MEM_INIT: u32 = 0x0031_9a30;
const SCE_MC_INIT: u32 = 0x0040_9940;
const SCE_PAD_INIT: u32 = 0x003f_f4a8;
const SCE_CD_READ_CLOCK: u32 = 0x0040_2520;
const THREAD_INIT: u32 = 0x003e_5018;
const MALLOC: u32 = 0x0041_88c0;
const FREE: u32 = 0x0041_8910;
const END_OF_HEAP: u32 = 0x0042_3d80;
const TIMER_SET_HBLANK_RATE: u32 = 0x003e_6690;
const TIMER_INIT: u32 = 0x003e_4af0;
const FILESYS_GETOPTS: u32 = 0x003d_e928;
const FILESYS_SETOPTS: u32 = 0x003d_e9b8;
const FILESYS_INIT: u32 = 0x003d_cbd8;
const ASYNCFILE_INIT: u32 = 0x003d_f488;
const SYNCTASK_DEL: u32 = 0x003e_58c8;
const SYNCTASK_ADD: u32 = 0x003e_57f8;
const FILESYS_SETCURRENTPATH: u32 = 0x003d_de78;

const MAIN_INIT: u32 = 0x0040_fc90;
const SSX_SYSTEM_INIT: u32 = 0x0031_adb0;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const PS2_EXEC_MAN_CTOR: u32 = 0x0031_7458;
const APP_RUN_MAIN_LOOP: u32 = 0x0031_6d60;

const SCE_CD_MMODE: u32 = 0x0040_2450;
const SCE_CD_INIT: u32 = 0x0040_1718;
const SCE_SIF_EXIT_CMD: u32 = 0x0042_5fb8;
const LOAD_EXEC_PS2: u32 = 0x0042_c6a0;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp + 0x2a74`: `cAppMan_TheAppMan`.
const GP_APP_MAN: u32 = 0x2a74;
/// `gp + 0xda4`: `bxIop_instance`.
const GP_IOP_INSTANCE: u32 = 0xda4;

/// `cAppMan` vtable pointer and the `loadexecpurge` slot (slot 2) inside that table.
const APP_VTABLE: u32 = 0x5c;
const APP_PURGE_SLOT: u32 = 0x10;

/// `PS2ExecMan` vtable field and its value (`0x490000 - 0x2498`).
const EXEC_MAN_VTABLE: u32 = 0x08;
const EXEC_MAN_VTABLE_VALUE: u32 = 0x0048_db68;
/// `EA_MemAllocNamed(0x142c0, 0x48dae8, 0, 0)` for the execution manager.
const EXEC_MAN_ALLOC_SIZE: u32 = 0x0001_42c0;
const EXEC_MAN_ALLOC_NAME: u32 = 0x0048_dae8;

/// IOP module name offsets below `0x0049_0000` loaded by `ssx_SystemInit`.
const IOP_MODULE_BASE: u32 = 0x0049_0000;
const IOP_MODULE_OFFSETS: [u32; 6] = [0x2578, 0x2568, 0x2558, 0x2548, 0x2538, 0x2528];

/// `sIoCfg_SysInit`: size word and field offsets.
const SETTINGS_SIZE: u32 = 0x24;
const SETTINGS_FN_A: u32 = 0x04;
const SETTINGS_FN_B: u32 = 0x08;
const SETTINGS_MODE: u32 = 0x0c;
const FILESYS_FN_A_VALUE: u32 = 0x0025_2fa0;
const FILESYS_FN_B_VALUE: u32 = 0x0025_23a8;

/// `SYNCTASK_del(0x3e4000)` and `SYNCTASK_add(0x31ad20, 0, 0)`.
const SYNCTASK_DEL_TASK: u32 = 0x003e_4000;
const SYNCTASK_ADD_TASK: u32 = 0x0031_ad20;
/// `FILESYS_setcurrentpath("cdrom0:...")` (`.rodata` 0x4a3ed8).
const CD_ROOT_PATH: u32 = 0x004a_3ed8;
const FILESYS_INIT_ARGS: [u32; 3] = [0x30, 0x1f4, 0x20];
const ASYNCFILE_INIT_ARGS: [u32; 2] = [0x10, 0];
const TIMER_HBLANK_RATE: u32 = 1;
const TIMER_INIT_ARG: u32 = 0x3c;
const MALLOC_PROBE_SIZE: u32 = 0x400;
const MALLOC_HEAP_ALIGN: u32 = 0x3f;
const MALLOC_HEAP_SKEW: u32 = 0x800;

/// Embedded `.data`/`.lit4` constants.
const LIMIT: FpuF32 = FpuF32(0x3f7f_ff58);
const PI: FpuF32 = FpuF32(0x4049_0fdb);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const SLERP_THRESHOLD: FpuF32 = FpuF32(0x3a83_126f);

/// The pure `Math_SinCos` core constants (`.lit4` 0x4a0230..0x4a0244).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Call `Math_Asin`/`Math_Sin`/`Math_Asin`-shaped float functions: the argument in `f12`, the
/// result in `f0`.
fn call_float1(c: &mut Cpu, target: u32, x: FpuF32) -> R<FpuF32> {
    Ok(FpuF32(icall(c, target, &Args::new().float(0, x.0))?.f0))
}

/// Call `Math_Det3x3(a..i)` with `a..h` in `f12..f19` and `i` on the caller's stack (`sp + 0`),
/// returning `f0`.
fn call_det3x3(c: &mut Cpu, args: [FpuF32; 9]) -> R<FpuF32> {
    for i in 0..8 {
        c.f[12 + i] = args[i].0;
    }
    lend(c, 0x10, |c, frame| {
        c.sw(frame, args[8].0 as u64);
        call_ptr(c, MATH_DET3X3, JOB_RA)?;
        Ok(FpuF32(c.f[0]))
    })
}

// --- Pure VU0 vector helpers and the folded Math_SinCos core. ----------------------------------

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vmul(a: V4, b: V4) -> V4 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}

/// The VU0 `opmula`/`opmsub` cross product `a x b` with `w` cleared as `vsub.w` does.
#[inline]
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        // `vsub.w` of a lane with itself: +0 - +0 is +0.
        VuF32::ZERO,
    ]
}

/// Quarter-turn range reduction (`n = round(x * 2/pi)`, `p = x - n * pi/2`).
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32; 4]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

/// The pure `Math_SinCos` core (the same operation order as the game's leaf and typed owner).
pub(crate) fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

/// The old body's second VU0 section: `dst_quat * axis_quat` as the compiled `mula`/`madda`/
/// `suba`/`msuba`/`msub`/`madd` sequence computes it.
fn quat_mul(a: V4, b: V4) -> V4 {
    let p = vmul(a, b);
    let cr = vcross(a, b);
    let mut acc = [a[0] * b[3], a[1] * b[3], a[2] * b[3]];
    for i in 0..3 {
        acc[i] = VuF32::madd(acc[i], b[i], a[3]);
    }
    let mut w = p[3] - p[0];
    w = VuF32::msub(w, VuF32::ONE, p[1]);
    w = VuF32::msub(w, VuF32::ONE, p[2]);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        out[i] = VuF32::madd(acc[i], cr[i], VuF32::ONE);
    }
    out[3] = w;
    out
}

// --- Mat4_Adjoint (0x0031b310). ----------------------------------------------------------------

/// The sixteen cofactors in the old call/store order: `(destination offset, matrix entries,
/// positive sign)`. Each triple of entries is one row of `Math_Det3x3`'s arguments.
const ADJOINT_CALLS: [(u32, [usize; 9], bool); 16] = [
    (0x00, [5, 9, 13, 6, 10, 14, 7, 11, 15], true),
    (0x10, [4, 8, 12, 6, 10, 14, 7, 11, 15], false),
    (0x20, [4, 8, 12, 5, 9, 13, 7, 11, 15], true),
    (0x30, [4, 8, 12, 5, 9, 13, 6, 10, 14], false),
    (0x04, [1, 9, 13, 2, 10, 14, 3, 11, 15], false),
    (0x14, [0, 8, 12, 2, 10, 14, 3, 11, 15], true),
    (0x24, [0, 8, 12, 1, 9, 13, 3, 11, 15], false),
    (0x34, [0, 8, 12, 1, 9, 13, 2, 10, 14], true),
    (0x08, [1, 5, 13, 2, 6, 14, 3, 7, 15], true),
    (0x18, [0, 4, 12, 2, 6, 14, 3, 7, 15], false),
    (0x28, [0, 4, 12, 1, 5, 13, 3, 7, 15], true),
    (0x38, [0, 4, 12, 1, 5, 13, 2, 6, 14], false),
    (0x0c, [1, 5, 9, 2, 6, 10, 3, 7, 11], false),
    (0x1c, [0, 4, 8, 2, 6, 10, 3, 7, 11], true),
    (0x2c, [0, 4, 8, 1, 5, 9, 3, 7, 11], false),
    (0x3c, [0, 4, 8, 1, 5, 9, 2, 6, 10], true),
];

/// `void Mat4_Adjoint(Mat4* m)` (0x31b310): replace `m` with the transpose of its cofactor
/// matrix, built from sixteen 3x3 determinants each stored as soon as its call returns.
pub fn mat4_adjoint(c: &mut Cpu, m: u32) -> R<()> {
    let mut a = [FpuF32::ZERO; 16];
    for i in 0..16 {
        a[i] = FpuF32(rd32(c, m.wrapping_add(4 * i as u32)));
    }
    for (off, idx, positive) in ADJOINT_CALLS {
        let args = [
            a[idx[0]], a[idx[1]], a[idx[2]], a[idx[3]], a[idx[4]], a[idx[5]], a[idx[6]], a[idx[7]],
            a[idx[8]],
        ];
        let d = call_det3x3(c, args)?;
        let v = if positive { d } else { -d };
        wr32(c, m.wrapping_add(off), v.0);
    }
    Ok(())
}

// --- Mat4_Determinant (0x0031b178). ------------------------------------------------------------

/// `float Mat4_Determinant(const Mat4* m)` (0x31b178): Laplace expansion along the first row
/// with the four 3x3 minors of rows 1-3 from `Math_Det3x3`.
pub fn mat4_determinant(c: &mut Cpu, m: u32) -> R<FpuF32> {
    let mut a = [FpuF32::ZERO; 16];
    for i in 0..16 {
        a[i] = FpuF32(rd32(c, m.wrapping_add(4 * i as u32)));
    }
    let d0 = call_det3x3(
        c,
        [a[5], a[9], a[13], a[6], a[10], a[14], a[7], a[11], a[15]],
    )?;
    let d1 = call_det3x3(
        c,
        [a[4], a[8], a[12], a[6], a[10], a[14], a[7], a[11], a[15]],
    )?;
    let d2 = call_det3x3(
        c,
        [a[4], a[8], a[12], a[5], a[9], a[13], a[7], a[11], a[15]],
    )?;
    let d3 = call_det3x3(
        c,
        [a[4], a[8], a[12], a[5], a[9], a[13], a[6], a[10], a[14]],
    )?;
    let p0 = a[0] * d0;
    let p1 = a[1] * d1;
    let p2 = a[2] * d2;
    let p3 = a[3] * d3;
    Ok(((p0 - p1) + p2) - p3)
}

// --- ssx_SystemInit (0x0031adb0). --------------------------------------------------------------

/// `void ssx_SystemInit(void)` (0x31adb0): boot-time system bring-up. Starts the IOP, loads the
/// six IOP modules, seeds the main RNG from the CD clock, sets up the heap, timers and file
/// system settings. Normal entry only: resume entries are handled by the generated wrapper
/// before the override.
pub fn ssx_system_init(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let dev = c.lw(gp.wrapping_add(GP_IOP_INSTANCE));
    call_full(c, SSX_IOP_INIT, [dev, 0, 0, 0, 0, 0, 0, 0])?;
    for off in IOP_MODULE_OFFSETS {
        let dev = c.lw(gp.wrapping_add(GP_IOP_INSTANCE));
        let name = sx(IOP_MODULE_BASE.wrapping_sub(off));
        call_full(c, SSX_LOAD_IOP_MODULE, [dev, name, 1, 0, 0, 0, 0, 0])?;
    }
    call_full(c, SCE_MC_INIT, [0; 8])?;
    call_full(c, SCE_PAD_INIT, [0; 8])?;
    // `int clock[2]`, lent to `sceCdReadClock` and read back right after.
    let (lo, hi) = lend(c, 0x10, |c, clock| {
        call_full(c, SCE_CD_READ_CLOCK, [sx(clock), 0, 0, 0, 0, 0, 0, 0])?;
        Ok((rd32(c, clock), rd32(c, clock.wrapping_add(4))))
    })?;
    let seed = sx(lo ^ hi.wrapping_shl(3));
    call_full(c, RAND_SEED_MAIN, [seed, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, THREAD_INIT, [0; 8])?;
    let probe = call_full(c, MALLOC, [MALLOC_PROBE_SIZE as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let probe_low = probe as u32;
    call_full(c, FREE, [probe, 0, 0, 0, 0, 0, 0, 0])?;
    let heap = sx(
        (probe_low.wrapping_add(MALLOC_HEAP_ALIGN) & !MALLOC_HEAP_ALIGN)
            .wrapping_add(MALLOC_HEAP_SKEW),
    );
    let end = call_full(c, END_OF_HEAP, [0; 8])?;
    let size = sx((end as u32).wrapping_sub(heap as u32));
    call_full(c, MEM_INIT, [heap, size, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        TIMER_SET_HBLANK_RATE,
        [TIMER_HBLANK_RATE as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, TIMER_INIT, [TIMER_INIT_ARG as u64, 0, 0, 0, 0, 0, 0, 0])?;
    // `sIoCfg_SysInit cfg`, lent to `FILESYS_getopts` and `FILESYS_setopts` (which copies it).
    lend(c, SETTINGS_SIZE, |c, cfg| {
        wr32(c, cfg, SETTINGS_SIZE);
        call_full(c, FILESYS_GETOPTS, [sx(cfg), 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, cfg.wrapping_add(SETTINGS_FN_A), FILESYS_FN_A_VALUE);
        wr32(c, cfg.wrapping_add(SETTINGS_FN_B), FILESYS_FN_B_VALUE);
        wr32(c, cfg.wrapping_add(SETTINGS_MODE), 2);
        call_full(c, FILESYS_SETOPTS, [sx(cfg), 0, 0, 0, 0, 0, 0, 0])
    })?;
    call_full(
        c,
        FILESYS_INIT,
        [
            FILESYS_INIT_ARGS[0] as u64,
            FILESYS_INIT_ARGS[1] as u64,
            FILESYS_INIT_ARGS[2] as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        ASYNCFILE_INIT,
        [
            ASYNCFILE_INIT_ARGS[0] as u64,
            ASYNCFILE_INIT_ARGS[1] as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        SYNCTASK_DEL,
        [SYNCTASK_DEL_TASK as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        SYNCTASK_ADD,
        [SYNCTASK_ADD_TASK as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        FILESYS_SETCURRENTPATH,
        [CD_ROOT_PATH as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ssx_main (0x0031af80). --------------------------------------------------------------------

/// `void ssx_main(int argc, char** argv)` (0x31af80): run `__main`, initialise the system,
/// allocate and construct the `PS2ExecMan`, install its vtable and enter
/// `App_Run_MainLoop(TheAppMan, exec, argc, argv)`. Normal entry only: resume entries are handled
/// by the generated wrapper before the override.
pub fn ssx_main(c: &mut Cpu, argc_full: u64, argv_full: u64) -> R<()> {
    call_full(c, MAIN_INIT, [argc_full, argv_full, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SSX_SYSTEM_INIT, [0; 8])?;
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            EXEC_MAN_ALLOC_SIZE as u64,
            EXEC_MAN_ALLOC_NAME as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, PS2_EXEC_MAN_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(
        c,
        (alloc as u32).wrapping_add(EXEC_MAN_VTABLE),
        EXEC_MAN_VTABLE_VALUE,
    );
    let gp = c.g[GP][0] as u32;
    let app = c.lw(gp.wrapping_add(GP_APP_MAN));
    call_full(
        c,
        APP_RUN_MAIN_LOOP,
        [app, alloc, argc_full, argv_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ssx_LoadExecPS2 (0x0031b008). -------------------------------------------------------------

/// `void ssx_LoadExecPS2(path, argc, argv)` (0x31b008): flush the app through the `cAppMan`
/// `loadexecpurge` vtable slot, reset the CD mode, exit the command server and re-execute the
/// ELF through `LoadExecPS2`. The virtual call forwards the incoming whole `a1`/`a2` lanes and
/// the app-manager pointer in `a3`, as the old body leaves them live.
pub fn ssx_load_exec_ps2(c: &mut Cpu, path_full: u64, args_full: u64, env_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let table_full = c.lw(gp.wrapping_add(GP_APP_MAN));
    let table = table_full as u32;
    let vt = c.lw(table.wrapping_add(APP_VTABLE));
    let slot = VSlot::read(c, vt, APP_PURGE_SLOT);
    let this = slot.this(table_full);
    let target = slot.func as u32;
    call_full(
        c,
        target,
        [this, args_full, env_full, table_full, 0, 0, 0, 0],
    )?;
    call_full(c, SCE_CD_MMODE, [2, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SCE_CD_INIT, [0, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SCE_CD_INIT, [5, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SCE_SIF_EXIT_CMD, [0; 8])?;
    call_full(
        c,
        LOAD_EXEC_PS2,
        [path_full, args_full, env_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Quat_RotateTowards (0x0031b9b0). ----------------------------------------------------------

/// `void Quat_RotateTowards(Vec4* dst, const Vec4* from, const Vec4* to)` (0x31b9b0): the
/// cross-product axis is normalised and the angle is `Asin(min(|cross|, LIMIT))` (or
/// `PI - asin` for a negative dot), then the half-angle axis quaternion is multiplied into
/// `dst`. A zero cross product returns without touching `dst`.
pub fn quat_rotate_towards(c: &mut Cpu, dst: u32, from: u32, to: u32) -> R<()> {
    let a = rdq(c, from);
    let b = rdq(c, to);
    let cr = vcross(a, b);
    let p = vmul(cr, cr);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let len_sq = VuF32::madd(acc, VuF32::ONE, p[3]);
    let len = VuF32::sqrt(len_sq);
    let len_f = FpuF32(len.0);
    if len_f.eq_s(FpuF32::ZERO) {
        return Ok(());
    }
    let inv = VuF32::div(VuF32::ONE, len);
    let axis = [cr[0] * inv, cr[1] * inv, cr[2] * inv, cr[3] * inv];
    let len_clamped = if LIMIT.lt(len_f) { LIMIT } else { len_f };
    let a2 = rdq(c, from);
    let b2 = rdq(c, to);
    let q = vmul(a2, b2);
    let dacc = q[0] + q[1];
    let dacc = VuF32::madd(dacc, VuF32::ONE, q[2]);
    let dot = VuF32::madd(dacc, VuF32::ONE, q[3]);
    let asin = call_float1(c, MATH_ASIN, len_clamped)?;
    let angle = if FpuF32(dot.0).lt(FpuF32::ZERO) {
        PI - asin
    } else {
        asin
    };
    let (sin_h, cos_h) = sin_cos(angle * HALF);
    let qx = sin_h * FpuF32(axis[0].0);
    let qy = sin_h * FpuF32(axis[1].0);
    let qz = sin_h * FpuF32(axis[2].0);
    let q_axis = [VuF32(qx.0), VuF32(qy.0), VuF32(qz.0), VuF32(cos_h.0)];
    let cur = rdq(c, dst);
    let res = quat_mul(cur, q_axis);
    wrq(c, dst, res);
    Ok(())
}

// --- Quat_Slerp (0x0031bcb0). ------------------------------------------------------------------

/// `Quat_Slerp(dst, a, b, t)` (0x31bcb0): normalised quaternion slerp of the quaternions at `a`
/// and `b` into `dst`, through [`quat_slerp_value`]. Returns the whole incoming `dst` pointer, as
/// the old body does.
///
/// The old body reads `a` twice, before and after its `Math_Asin`/`Math_Sin` calls; those are
/// pure float functions that write no guest memory, so one read is the same value.
pub fn quat_slerp(c: &mut Cpu, dst_full: u64, a: u32, b: u32, t: FpuF32) -> R<u64> {
    let qb = rd_quat(c, b);
    let qa = rd_quat(c, a);
    let q = quat_slerp_value(c, qa, qb, t)?;
    wrq(c, dst_full as u32, q);
    Ok(dst_full)
}

/// The four words of the quaternion at `at`, one word load each (the old body's `lwc1`s: no
/// quad alignment).
fn rd_quat(c: &mut Cpu, at: u32) -> V4 {
    [0, 4, 8, 0x0c].map(|off| VuF32(rd32(c, at.wrapping_add(off))))
}

/// The value core of `Quat_Slerp`: the slerp of `a` towards `b` at `t`, with every FPU operation
/// in the compiled order on [`FpuF32`]. Negates `b` when the dot product is negative, blends
/// with the half-angle sine weights from `Math_Asin`/`Math_Sin` (still called by address: `f12`
/// in, `f0` out) and falls back to a straight lerp when the quaternions are nearly parallel.
pub fn quat_slerp_value(c: &mut Cpu, a: V4, b: V4, t: FpuF32) -> R<V4> {
    let [a0, a1, a2, a3] = a.map(|v| FpuF32(v.0));
    let [b0, b1, b2, b3] = b.map(|v| FpuF32(v.0));
    let p0 = a0 * b0;
    let p1 = a1 * b1;
    let p2 = a2 * b2;
    let p3 = a3 * b3;
    let dot = ((p0 + p1) + p2) + p3;
    let mut cosom = dot;
    let mut to = [b0, b1, b2, b3];
    if cosom.lt(FpuF32::ZERO) {
        cosom = -cosom;
        to = [-b0, -b1, -b2, -b3];
    }
    let one = FpuF32::ONE;
    let (from_w, to_w) = if SLERP_THRESHOLD.lt(one - cosom) {
        let asin = call_float1(c, MATH_ASIN, cosom)?;
        let omega = HALF_PI - asin;
        let sin_omega = call_float1(c, MATH_SIN, omega)?;
        let one_minus_t = one - t;
        let sin_from = call_float1(c, MATH_SIN, one_minus_t * omega)?;
        let t_omega = t * omega;
        let from_w = sin_from.div(sin_omega);
        let sin_to = call_float1(c, MATH_SIN, t_omega)?;
        let to_w = sin_to.div(sin_omega);
        (from_w, to_w)
    } else {
        (one - t, t)
    };
    let r0 = from_w * a0 + to_w * to[0];
    let r1 = from_w * a1 + to_w * to[1];
    let r2 = from_w * a2 + to_w * to[2];
    let r3 = from_w * a3 + to_w * to[3];
    Ok([VuF32(r0.0), VuF32(r1.0), VuF32(r2.0), VuF32(r3.0)])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_mat4_adjoint(c: &mut Cpu) {
    adapt(c, e_mat4_adjoint)
}

fn e_mat4_adjoint(c: &mut Cpu, a: &Args) -> Done {
    mat4_adjoint(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_mat4_determinant(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let m = arg(c, 0);
    if let Ok(v) = mat4_determinant(c, m) {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_system_init(c: &mut Cpu) {
    adapt(c, e_ssx_system_init)
}

fn e_ssx_system_init(c: &mut Cpu, _: &Args) -> Done {
    ssx_system_init(c)?;
    Ok(Out::VOID)
}

fn a_ssx_main(c: &mut Cpu) {
    adapt(c, e_ssx_main)
}

fn e_ssx_main(c: &mut Cpu, a: &Args) -> Done {
    ssx_main(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_load_exec_ps2(c: &mut Cpu) {
    adapt(c, e_ssx_load_exec_ps2)
}

fn e_ssx_load_exec_ps2(c: &mut Cpu, a: &Args) -> Done {
    ssx_load_exec_ps2(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_quat_rotate_towards(c: &mut Cpu) {
    adapt(c, e_quat_rotate_towards)
}

fn e_quat_rotate_towards(c: &mut Cpu, a: &Args) -> Done {
    quat_rotate_towards(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_quat_slerp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let dst = arg64(c, 0);
    let a = arg(c, 1);
    let b = arg(c, 2);
    let t = farg(c, 0);
    if let Ok(v) = quat_slerp(c, dst, a, b, t) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Mat4_Determinant called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mat4_determinant(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031b178;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mat4_determinant)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let m = x0;
        if let Ok(v) = mat4_determinant(c, m) {
            c.f[0] = v.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Mat4_Adjoint called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mat4_adjoint(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031b310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mat4_adjoint)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = mat4_adjoint(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_b310, a_mat4_adjoint, "Mat4_Adjoint"),
    (0x0031_b178, a_mat4_determinant, "Mat4_Determinant"),
    (0x0031_adb0, a_ssx_system_init, "ssx_SystemInit"),
    (0x0031_af80, a_ssx_main, "ssx_main"),
    (0x0031_b008, a_ssx_load_exec_ps2, "ssx_LoadExecPS2"),
    (0x0031_b9b0, a_quat_rotate_towards, "Quat_RotateTowards"),
    (0x0031_bcb0, a_quat_slerp, "Quat_Slerp"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `ps2main`).
    const GATE: u32 = DATA + 0x42a0;
    const MAGIC: u32 = 0x5e29_0016;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_ALLOC_RET: u32 = CFG + 0x00;
    const CFG_END_RET: u32 = CFG + 0x08;
    const CFG_CLOCK: u32 = CFG + 0x10;
    const CFG_TEMPLATE: u32 = CFG + 0x20;
    const CFG_J_FREE: u32 = CFG + 0x50;
    const CFG_J_MEM_INIT: u32 = CFG + 0x58;
    const CFG_J_RAND: u32 = CFG + 0x68;
    const CFG_J_SETTINGS: u32 = CFG + 0x70;
    const CFG_J_PURGE: u32 = CFG + 0xa0;
    const CFG_J_LOADEXEC: u32 = CFG + 0xc0;
    const CFG_J_CTOR: u32 = CFG + 0xe0;
    const CFG_J_RUN: u32 = CFG + 0xe8;
    const CFG_J_IOP: u32 = CFG + 0x110;

    const MAT: u32 = F + 0x1000;
    const VEC_DST: u32 = F + 0x2000;
    const VEC_FROM: u32 = F + 0x2010;
    const VEC_TO: u32 = F + 0x2020;
    const VEC_B: u32 = F + 0x2030;
    const SLERP_DST: u32 = F + 0x2040;
    const LOADER_TABLE: u32 = F + 0x3000;
    const LOADER_VTABLE: u32 = F + 0x3100;
    const EXEC_MAN: u32 = F + 0x4000;

    const ENTRY_SYSTEM_INIT: u32 = 0x0031_adb0;
    const ENTRY_MAIN: u32 = 0x0031_af80;
    const ENTRY_LOAD_EXEC: u32 = 0x0031_b008;

    const SIN_COS_ADDR: u32 = 0x0031_be50;
    const APP_PURGE_ADDR: u32 = 0x0031_7400;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn jnote(c: &mut Cpu, at: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        clear(c, CFG, 0x400 / 4);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                    fakes::may_unwind($c);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_iop_init s10 OVERRIDE_00319610 f_00319610__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_load_iop_module s10 OVERRIDE_00319718 f_00319718__generated |c| {
            let lanes = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
            let n = c.bus.read32(CFG_J_IOP);
            let at = CFG_J_IOP + 0x10 + n.wrapping_mul(0x30);
            for (i, v) in lanes.iter().enumerate() {
                c.bus.write64(at + 8 * i as u32, *v);
            }
            c.bus.write32(CFG_J_IOP, n.wrapping_add(1));
            c.g[V0][0] = 0;
        };
        fake_rand_seed_main s10 OVERRIDE_003177C8 f_003177c8__generated |c| {
            let a0 = c.g[A0][0];
            jnote(c, CFG_J_RAND, &[a0]);
            c.g[V0][0] = 0;
        };
        fake_mem_init s10 OVERRIDE_00319A30 f_00319a30__generated |c| {
            let lanes = [c.g[A0][0], c.g[A1][0]];
            jnote(c, CFG_J_MEM_INIT, &lanes);
            c.g[V0][0] = 0;
        };
        fake_sce_mc_init s15 OVERRIDE_00409940 f_00409940__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_sce_pad_init s15 OVERRIDE_003FF4A8 f_003ff4a8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_sce_cd_read_clock s15 OVERRIDE_00402520 f_00402520__generated |c| {
            let out = c.g[A0][0] as u32;
            let lo = c.bus.read32(CFG_CLOCK);
            let hi = c.bus.read32(CFG_CLOCK + 4);
            c.bus.write32(out, lo);
            c.bus.write32(out.wrapping_add(4), hi);
            c.g[V0][0] = 0;
        };
        fake_thread_init s14 OVERRIDE_003E5018 f_003e5018__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_malloc s15 OVERRIDE_004188C0 f_004188c0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        };
        fake_free s15 OVERRIDE_00418910 f_00418910__generated |c| {
            let a0 = c.g[A0][0];
            jnote(c, CFG_J_FREE, &[a0]);
            c.g[V0][0] = 0;
        };
        fake_end_of_heap s15 OVERRIDE_00423D80 f_00423d80__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_END_RET);
        };
        fake_timer_set_hblank s14 OVERRIDE_003E6690 f_003e6690__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_timer_init s14 OVERRIDE_003E4AF0 f_003e4af0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_filesys_getopts s14 OVERRIDE_003DE928 f_003de928__generated |c| {
            let out = c.g[A0][0] as u32;
            for i in 0..9u32 {
                let w = c.bus.read32(CFG_TEMPLATE + 4 * i);
                c.bus.write32(out.wrapping_add(4 * i), w);
            }
            c.g[V0][0] = 0;
        };
        fake_filesys_setopts s14 OVERRIDE_003DE9B8 f_003de9b8__generated |c| {
            let src = c.g[A0][0] as u32;
            for i in 0..9u32 {
                let w = c.bus.read32(src.wrapping_add(4 * i));
                c.bus.write32(CFG_J_SETTINGS + 4 * i, w);
            }
            c.g[V0][0] = 0;
        };
        fake_filesys_init s14 OVERRIDE_003DCBD8 f_003dcbd8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_asyncfile_init s14 OVERRIDE_003DF488 f_003df488__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_synctask_del s14 OVERRIDE_003E58C8 f_003e58c8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_synctask_add s14 OVERRIDE_003E57F8 f_003e57f8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_filesys_setcurrentpath s14 OVERRIDE_003DDE78 f_003dde78__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_main_init s15 OVERRIDE_0040FC90 f_0040fc90__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_system_init s10 OVERRIDE_0031ADB0 f_0031adb0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        };
        fake_exec_man_ctor s10 OVERRIDE_00317458 f_00317458__generated |c| {
            let a0 = c.g[A0][0];
            jnote(c, CFG_J_CTOR, &[a0]);
            c.g[V0][0] = 0;
        };
        fake_app_run s10 OVERRIDE_00316D60 f_00316d60__generated |c| {
            let lanes = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
            jnote(c, CFG_J_RUN, &lanes);
            c.g[V0][0] = 0;
        };
        fake_app_purge s10 OVERRIDE_00317400 f_00317400__generated |c| {
            let lanes = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
            jnote(c, CFG_J_PURGE, &lanes);
            c.g[V0][0] = 0;
        };
        fake_cd_mmode s15 OVERRIDE_00402450 f_00402450__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_cd_init s15 OVERRIDE_00401718 f_00401718__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_sif_exit_cmd s15 OVERRIDE_00425FB8 f_00425fb8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_load_exec_ps2 s15 OVERRIDE_0042C6A0 f_0042c6a0__generated |c| {
            let lanes = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
            jnote(c, CFG_J_LOADEXEC, &lanes);
            c.g[V0][0] = 0;
        };
    }

    // --- Mat4_Adjoint. -------------------------------------------------------------------------
    // Straight line: input matrix words are random/edge floats, pointer carries ignored high
    // bits; all sixteen Math_Det3x3 calls and the in-place adjugate stores are compared.

    #[test]
    fn mat4_adjoint_boundary() {
        fakes::boundary(a_mat4_adjoint, 96, &|c, seed| {
            c.pc = 0x0031_b310;
            let mut r = Rng(0x31b3_10 ^ seed as u64);
            let _ = fakes::machine(c, seed, 0x0031_b310, 0);
            for i in 0..16u32 {
                let v = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                put32(c, MAT + 4 * i, v);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | MAT as u64;
        });
    }

    // --- Mat4_Determinant. ---------------------------------------------------------------------
    // Straight line: input matrix words random/edge floats, pointer high bits ignored; the four
    // Math_Det3x3 calls and the signed 4x4 determinant returned in f0 are compared.

    fn new_mat4_determinant(c: &mut Cpu) {
        a_mat4_determinant(c);
        let v = c.f[0];
        put32(c, RESULT, v);
    }

    #[test]
    fn mat4_determinant_boundary() {
        fakes::boundary(new_mat4_determinant, 120, &|c, seed| {
            c.pc = 0x0031_b178;
            let mut r = Rng(0x31b1_7800 ^ seed as u64);
            let _ = fakes::machine(c, seed, 0x0031_b178, 0);
            for i in 0..16u32 {
                let v = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                put32(c, MAT + 4 * i, v);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | MAT as u64;
        });
    }

    // --- ssx_SystemInit. -----------------------------------------------------------------------
    // Straight line: gated fakes journal the IOP modules' whole argument lanes (including t0),
    // RNG seed, malloc/free/EndOfHeap/MEM_Init, the generated settings block patched before
    // SetSettings, and the final SetCurrentPath; device pointer is both zero and high-bit set.

    #[test]
    fn ssx_system_init_boundary() {
        fakes::boundary_mapped(
            a_ssx_system_init,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_adb0);
                arm(c);
                c.pc = ENTRY_SYSTEM_INIT;
                put32(
                    c,
                    GAME_GP + GP_IOP_INSTANCE,
                    if seed % 3 == 0 { 0xdead_beef } else { 0 },
                );
                put64(c, CFG_ALLOC_RET, full64(&mut r));
                put64(c, CFG_END_RET, full64(&mut r));
                put32(c, CFG_CLOCK, r.next_u32());
                put32(c, CFG_CLOCK + 4, r.next_u32());
                for i in 0..9u32 {
                    put32(c, CFG_TEMPLATE + 4 * i, r.next_u32());
                }
                put32(c, CFG_TEMPLATE, 0x24);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ssx_main. -----------------------------------------------------------------------------
    // Straight line: gated fakes journal the allocator's whole result through the constructor
    // and App_Run_MainLoop (a0..a3), the high-bit app pointer word, noncanonical argc/argv and
    // the vtable store at the constructed manager.

    #[test]
    fn ssx_main_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0031_af80);
            arm(c);
            c.pc = ENTRY_MAIN;
            put32(
                c,
                GAME_GP + GP_APP_MAN,
                if seed % 2 == 0 {
                    0xdead_beef
                } else {
                    0x1234_5678
                },
            );
            put64(
                c,
                CFG_ALLOC_RET,
                high_bits(&mut r, seed >> 1) | (EXEC_MAN as u64),
            );
            put32(c, EXEC_MAN + 4, r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
        };
        fakes::boundary_mapped(a_ssx_main, 64, &setup, fakes::kernel_map, &[]);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(a_ssx_main, 60, 5, &setup, fakes::kernel_map, &[]);
    }

    // --- ssx_LoadExecPS2. ----------------------------------------------------------------------
    // Straight line: the loader vtable delta varies (zero/positive/negative/extremes), the
    // virtual loadexecpurge journal captures whole a0..a3 (forwarding a1/a2 and the app-manager
    // pointer), and LoadExecPS2 journals whole path/argc/argv; incoming lanes carry high bits.

    #[test]
    fn ssx_load_exec_ps2_boundary() {
        fakes::boundary_mapped(
            a_ssx_load_exec_ps2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_b008);
                arm(c);
                c.pc = ENTRY_LOAD_EXEC;
                put32(c, GAME_GP + GP_APP_MAN, LOADER_TABLE);
                put32(c, LOADER_TABLE + APP_VTABLE, LOADER_VTABLE);
                let deltas = [0i16, 4, -4, 0x7ffc, i16::MIN, (seed as i16) & !3];
                let delta = deltas[(seed % deltas.len() as u32) as usize];
                c.bus.write16(LOADER_VTABLE + APP_PURGE_SLOT, delta as u16);
                put32(c, LOADER_VTABLE + APP_PURGE_SLOT + 4, APP_PURGE_ADDR);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Quat_RotateTowards. -------------------------------------------------------------------
    // Branches: zero cross product (zero/parallel inputs, early return leaving dst), positive
    // and negative dot, clamped length (limit < |cross|) and unclamped; dst aliases from/to on
    // some seeds. The old Math_SinCos call is folded into the pure core and dropped from the
    // log; Math_Asin runs for real (ELF constants). VU0 register leftovers are not compared.

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SIN_COS_ADDR {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn put_v4(c: &mut Cpu, at: u32, v: [u32; 4]) {
        let q = (v[0] as u128) | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96;
        c.bus.write128(at, q);
    }

    #[test]
    fn quat_rotate_towards_boundary() {
        fakes::boundary_mapped(
            a_quat_rotate_towards,
            96,
            &|c, seed| {
                c.pc = 0x0031_b9b0;
                let mut r = fakes::machine(c, seed, 0x0031_b9b0, 0);
                elf_image(c);
                crate::difftest::put_words(c, 0x004a_0218, &[LIMIT.0, PI.0]);
                let one = 0x3f80_0000u32;
                let half = 0x3f00_0000u32;
                let neg_half = 0xbf00_0000u32;
                let (from, to) = match seed % 10 {
                    0 => (
                        [0, 0, 0, 0],
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    ),
                    1 => {
                        let v = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
                        (v, v)
                    }
                    2 => ([one, 0, 0, 0], [0, one, 0, 0]),
                    3 => ([one, 0, 0, 0], [neg_half, one, 0, 0]),
                    4 => ([one, 0, 0, 0], [neg_half, half, 0, 0]),
                    5 => ([one, 0, 0, 0], [half, half, 0, 0]),
                    _ => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    ),
                };
                put_v4(c, VEC_FROM, from);
                put_v4(c, VEC_TO, to);
                let dst = match seed % 7 {
                    0 => VEC_FROM,
                    1 => VEC_TO,
                    _ => VEC_DST,
                };
                if dst == VEC_DST {
                    put_v4(
                        c,
                        VEC_DST,
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | VEC_FROM as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | VEC_TO as u64;
                c.f[13] = r.edge_f32();
            },
            drop_sin_cos,
            &[],
        );
    }

    // --- Quat_Slerp. ---------------------------------------------------------------------------
    // Branches: positive/negative dot (b negated), slerp vs nearly-parallel lerp, threshold
    // boundary values, whole dst returned in v0 (with high garbage in the returned pointer).
    // Math_Asin/Math_Sin run for real with ELF constants; dst aliases a/b on some seeds.

    fn new_quat_slerp(c: &mut Cpu) {
        a_quat_slerp(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    /// The typed side of the value core's boundary: the quaternions read here, the core called
    /// with them by value, the result stored at `dst` and the whole `dst` answered, as callers
    /// that hold the quaternions typed do.
    fn core_quat_slerp(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let dst = c.g[A0][0];
        let (a, b) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let t = FpuF32(c.f[12]);
        let read = |c: &mut Cpu, at: u32| [0u32, 4, 8, 12].map(|o| VuF32(c.bus.read32(at + o)));
        let (qa, qb) = (read(c, a), read(c, b));
        if let Ok(q) = quat_slerp_value(c, qa, qb, t) {
            put_v4(c, dst as u32, q.map(|v| v.0));
            c.g[V0][0] = dst;
            put64(c, RESULT, dst);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    #[test]
    fn quat_slerp_boundary() {
        fakes::boundary(new_quat_slerp, 96, &slerp_fixture);
    }

    #[test]
    fn quat_slerp_value_boundary() {
        fakes::boundary(core_quat_slerp, 96, &slerp_fixture);
    }

    fn slerp_fixture(c: &mut Cpu, seed: u32) {
        c.pc = 0x0031_bcb0;
        let mut r = fakes::machine(c, seed, 0x0031_bcb0, 0);
        elf_image(c);
        crate::difftest::put_words(c, 0x004a_0228, &[SLERP_THRESHOLD.0, HALF_PI.0]);
        let one = 0x3f80_0000u32;
        let cos60 = 0.5f32.to_bits();
        let sin60 = 0.866_025_4f32.to_bits();
        let near_cos = 0.999_9f32.to_bits();
        let near_sin = 0.01f32.to_bits();
        let (qa, qb) = match seed % 8 {
            0 => ([one, 0, 0, 0], [one, 0, 0, 0]),
            1 => ([one, 0, 0, 0], [0xbf80_0000, 0, 0, 0]),
            2 => ([one, 0, 0, 0], [cos60, sin60, 0, 0]),
            3 => ([one, 0, 0, 0], [cos60 ^ 0x8000_0000, sin60, 0, 0]),
            4 => ([one, 0, 0, 0], [near_cos, near_sin, 0, 0]),
            5 => ([one, 0, 0, 0], [near_cos ^ 0x8000_0000, near_sin, 0, 0]),
            _ => (
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            ),
        };
        put_v4(c, VEC_FROM, qa);
        put_v4(c, VEC_B, qb);
        let dst = match seed % 9 {
            0 => VEC_FROM,
            1 => VEC_B,
            _ => SLERP_DST,
        };
        if dst == SLERP_DST {
            put_v4(
                c,
                SLERP_DST,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            );
        }
        c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | VEC_FROM as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 3) | VEC_B as u64;
        c.f[12] = match seed % 5 {
            0 => 0,
            1 => one,
            2 => 0x3f00_0000,
            3 => 0xbf00_0000,
            _ => r.f32(2.0),
        };
        c.f[13] = r.edge_f32();
    }
}

//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-12`): the default-4 and direction-NE chase camera updates,
//! the direction-NE and spoke destructors, the direction-NE colour-table static initialiser and its
//! global constructor.
//!
//! The chase update bodies gather rider state into an `sCamInfo` scratch frame at the old offset
//! and hand it to the chase passes; the frame is sized like the old ABI frame (0xa0) because the
//! callees write through the pointer. Calls into code that is still register-level (the gather and
//! chase passes, the base destructor, the static initialiser) stay `gcall`s / `call_ptr`s by
//! address, so the call logs match the old bodies'. The `f12`..`f19` tuning lanes are set where the
//! old bodies set them and left alone where they did not (the boundary fakes record all eight lanes
//! into RAM, since the oracle only compares `f12`/`f13`).
//!
//! Floats: no arithmetic is done here; the tuning words and fixed constants are copied as raw
//! bits (`FpuF32`), and the angle is read from the algorithm's `+0x390` field.
//!
//! Not reproduced on purpose: cycle charges, stack frames (except the `sCamInfo` scratch frame),
//! callee-saved register spills, and the leftover register / FPR values the old bodies leave. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret, set_reg};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// Load the float registers a register-level callee reads (`f12`..`f19`): the values are all
/// computed before the first register is written.
macro_rules! setf {
    ($c:ident, [$(($r:expr, $v:expr)),* $(,)?] $(,)?) => {{
        let regs = [$(($r as usize, $v)),*];
        for (r, v) in regs.iter() {
            $c.f[*r] = v.0;
        }
    }};
}

// --- Guest functions still called by address. ------------------------------------------------

/// `ChaseCameraAlgorithm_GatherRiderState(this, info)` (`f12`..`f19` tuning).
const GATHER_RIDER_STATE: u32 = 0x0016_2568;
/// The chase-camera update passes.
const UPDATE_HANDPLANT_FADE: u32 = 0x0016_2998;
const UPDATE_AIR_TRANSITIONS: u32 = 0x0016_2a20;
const SET_LOOK_AT_FROM_RIDER: u32 = 0x0016_2b80;
const UPDATE_CHASE_HEADING: u32 = 0x0016_2c78;
const APPLY_3_3010: u32 = 0x0016_3010;
const APPLY_3_3270: u32 = 0x0016_3270;
const APPLY_3_33B0: u32 = 0x0016_33b0;
const APPLY_3_3450: u32 = 0x0016_3450;
const APPLY_3_2B90: u32 = 0x0016_2b90;
const APPLY_3_35F8: u32 = 0x0016_35f8;
const APPLY_3_4878: u32 = 0x0016_4878;
const APPLY_3_46A0: u32 = 0x0016_46a0;
const APPLY_3_41C0: u32 = 0x0016_41c0;
const APPLY_3_43A8: u32 = 0x0016_43a8;
/// `ChaseCameraAlgorithm_ApplyFixedDirection(this)` (angle in `f12`).
const APPLY_3_5540: u32 = 0x0016_5540;
/// `ChaseCameraAlgorithm_dtor(this, flags)`.
const CHASE_CAMERA_ALGORITHM_DTOR: u32 = 0x0016_2458;
/// `DirectionNeChaseCameraAlgorithm_StaticInit(initialize, priority)`.
const DIRECTION_NE_STATIC_INIT: u32 = 0x0017_7650;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The image base the class method tables are formed from (`0x460000 - offset`).
const TABLE_BASE: u32 = 0x0046_0000;
/// `DirectionNeChaseCameraAlgorithm`'s method table (`0x460000 - 0x34d8`).
const DIRECTION_NE_CHASE_VTABLE: u32 = TABLE_BASE - 0x34d8;
/// `SpokeChaseCameraAlgorithm`'s method table (`0x460000 - 0x3338`).
const SPOKE_CHASE_VTABLE: u32 = TABLE_BASE - 0x3338;
/// An algorithm's method-table pointer word.
const ALGORITHM_VTABLE: u32 = 0x10;
/// The direction-NE algorithm's orbit angle (set by its constructor).
const ORBIT_ANGLE: u32 = 0x390;

/// Base of the colour records the static init fills (`D_004C5890`).
const DIRECTION_NE_COLOUR_BASE: u32 = 0x004c_5890;
/// The 56 colour records, 16 bytes each, at `DIRECTION_NE_COLOUR_BASE + 16 * i`: four words
/// (RGBA floats as bits; a zero word where the original stores zero).
const DIRECTION_NE_COLOURS: [[u32; 4]; 56] = [
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000],
    [0x3effeeb3, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3e04a01b, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf],
    [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0x00000000],
    [0x3e36323c, 0x3f800000, 0x3f800000, 0x00000000],
    [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c],
    [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000],
    [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0x00000000],
    [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376],
    [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0x00000000],
    [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f4c3255, 0x00000000],
    [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0x00000000],
    [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666],
    [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000],
    [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3ea61cbd, 0x3f800000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f336178, 0x00000000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b],
    [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255],
    [0x3f800000, 0x3f800000, 0x3f4c386d, 0x00000000],
    [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
    [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309],
    [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77],
    [0x3f800000, 0x3f800000, 0x3f4cccab, 0x00000000],
    [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0x00000000],
    [0x3f800000, 0x3f6db329, 0x3eae1262, 0x00000000],
    [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd],
    [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978],
    [0x3f800000, 0x00000000, 0x3f800000, 0x00000000],
    [0x3f800000, 0x3f800000, 0x00000000, 0x00000000],
];

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    FpuF32(c.lw(GP_BASE.wrapping_sub(off)) as u32)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the `sCamInfo` buffer a register-level
/// callee fills and the next callee reads); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- The chase camera updates. -----------------------------------------------------------------

/// `void Default_4ChaseCameraAlgorithm_Update(this)` (0x177110): gather the rider state and run
/// the default-4 chase passes with this camera's tuning constants (the `gp - 0x6044` value is
/// saved and passed on in `f17` and `f15`).
pub fn default_4_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, 0xa0, |c, info| {
        let zero = FpuF32::ZERO;
        setf!(
            c,
            [
                (12, lit(c, 0x6060)),
                (13, lit(c, 0x605c)),
                (14, lit(c, 0x6058)),
                (15, lit(c, 0x6054)),
                (16, lit(c, 0x6050)),
                (17, lit(c, 0x604c)),
                (18, lit(c, 0x6048)),
                (19, lit(c, 0x6064)),
            ],
        );
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        let saved = lit(c, 0x6044);
        gcall(c, UPDATE_HANDPLANT_FADE, [this, info])?;
        gcall(c, UPDATE_AIR_TRANSITIONS, [this, info])?;
        gcall(c, SET_LOOK_AT_FROM_RIDER, [this, info])?;
        gcall(c, UPDATE_CHASE_HEADING, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6038)),
                (13, lit(c, 0x6034)),
                (14, lit(c, 0x6030)),
                (15, lit(c, 0x602c)),
                (16, lit(c, 0x6028)),
                (17, lit(c, 0x6040)),
                (18, lit(c, 0x603c)),
            ],
        );
        gcall(c, APPLY_3_3010, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6020)),
                (13, lit(c, 0x601c)),
                (14, lit(c, 0x6018)),
                (15, lit(c, 0x6014)),
                (16, lit(c, 0x6024)),
            ],
        );
        gcall(c, APPLY_3_3270, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x6010)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x600c)),
            ],
        );
        gcall(c, APPLY_3_33B0, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6000)),
                (13, lit(c, 0x5ffc)),
                (14, lit(c, 0x5ff8)),
                (15, lit(c, 0x5ff4)),
                (16, zero),
                (17, saved),
                (18, lit(c, 0x6008)),
                (19, lit(c, 0x6004)),
            ],
        );
        gcall(c, APPLY_3_3450, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x5fec)),
                (13, lit(c, 0x5fe8)),
                (14, lit(c, 0x5fe4)),
                (15, lit(c, 0x5fe0)),
                (16, lit(c, 0x5ff0)),
            ],
        );
        gcall(c, APPLY_3_2B90, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x5fd0)),
                (13, lit(c, 0x5fd4)),
                (14, lit(c, 0x5fdc)),
                (15, lit(c, 0x5fd8)),
            ],
        );
        gcall(c, APPLY_3_35F8, [this, info])?;
        setf!(c, [(12, lit(c, 0x5fcc))]);
        gcall(c, APPLY_3_4878, [this, info])?;
        setf!(c, [(12, lit(c, 0x5fc8)), (13, lit(c, 0x5fc4))]);
        gcall(c, APPLY_3_46A0, [this, info])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4416_0000)),
                (13, FpuF32(0x4396_0000)),
                (14, FpuF32(0x42c8_0000)),
                (15, saved),
            ],
        );
        gcall(c, APPLY_3_41C0, [this, info])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4170_0000)),
                (13, FpuF32(0x3fc0_0000)),
                (14, FpuF32(0x3fc0_0000)),
            ],
        );
        gcall(c, APPLY_3_43A8, [this, info])?;
        Ok(())
    })
}

/// `void DirectionNeChaseCameraAlgorithm_Update(this)` (0x177368): gather the rider state, run
/// the direction-NE chase passes and finish with `ApplyFixedDirection(this)` with the orbit angle
/// from `this + 0x390` in `f12`.
pub fn direction_ne_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, 0xa0, |c, info| {
        let zero = FpuF32::ZERO;
        setf!(
            c,
            [
                (12, lit(c, 0x5fb8)),
                (13, lit(c, 0x5fb4)),
                (14, lit(c, 0x5fb0)),
                (15, lit(c, 0x5fac)),
                (16, lit(c, 0x5fa8)),
                (17, lit(c, 0x5fa4)),
                (18, lit(c, 0x5fa0)),
                (19, lit(c, 0x5fbc)),
            ],
        );
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        gcall(c, UPDATE_HANDPLANT_FADE, [this, info])?;
        gcall(c, UPDATE_AIR_TRANSITIONS, [this, info])?;
        gcall(c, SET_LOOK_AT_FROM_RIDER, [this, info])?;
        gcall(c, UPDATE_CHASE_HEADING, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x5f94)),
                (13, zero),
                (14, lit(c, 0x5f90)),
                (15, zero),
                (16, lit(c, 0x5f8c)),
                (17, lit(c, 0x5f9c)),
                (18, lit(c, 0x5f98)),
            ],
        );
        gcall(c, APPLY_3_3010, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x5f84)),
                (14, zero),
                (15, zero),
                (16, lit(c, 0x5f88)),
            ],
        );
        gcall(c, APPLY_3_3270, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x5f80)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x5f7c)),
            ],
        );
        gcall(c, APPLY_3_33B0, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x5f74)),
                (13, lit(c, 0x5f70)),
                (14, lit(c, 0x5f6c)),
                (15, lit(c, 0x5f68)),
                (16, lit(c, 0x5f78)),
            ],
        );
        gcall(c, APPLY_3_2B90, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x5f58)),
                (13, lit(c, 0x5f5c)),
                (14, lit(c, 0x5f64)),
                (15, lit(c, 0x5f60)),
            ],
        );
        gcall(c, APPLY_3_35F8, [this, info])?;
        setf!(c, [(12, lit(c, 0x5f54))]);
        gcall(c, APPLY_3_4878, [this, info])?;
        setf!(c, [(12, zero), (13, lit(c, 0x5f50))]);
        gcall(c, APPLY_3_46A0, [this, info])?;
        let angle = FpuF32(c.lw(this.wrapping_add(ORBIT_ANGLE)) as u32);
        c.f[12] = angle.0;
        gcall(c, APPLY_3_5540, [this])?;
        Ok(())
    })
}

// --- The destructors, static initialiser and global constructor. --------------------------------

/// Shared non-deleting destructor shape: install `vtable` at `this + 0x10` and forward the whole
/// 64-bit `flags` lane to `ChaseCameraAlgorithm_dtor(this, flags)`, returning its full 64-bit `v0`.
fn chase_algorithm_dtor_leaf(c: &mut Cpu, this: u32, flags: u64, vtable: u32) -> R<u64> {
    set_reg(c, V0, sx(vtable));
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), vtable);
    c.g[A0][0] = sx(this);
    c.g[A1][0] = flags;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, CHASE_CAMERA_ALGORITHM_DTOR, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `void DirectionNeChaseCameraAlgorithm_dtor(this, flags)` (0x177520): vtable `D_0045CB28` at
/// `+0x10`, then `ChaseCameraAlgorithm_dtor(this, flags)`.
pub fn direction_ne_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_algorithm_dtor_leaf(c, this, flags, DIRECTION_NE_CHASE_VTABLE)
}

/// `void SpokeChaseCameraAlgorithm_dtor(this, flags)` (0x177e90): vtable `D_0045CCC8` at `+0x10`,
/// then `ChaseCameraAlgorithm_dtor(this, flags)`.
pub fn spoke_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_algorithm_dtor_leaf(c, this, flags, SPOKE_CHASE_VTABLE)
}

/// `void DirectionNeChaseCameraAlgorithm_StaticInit(int initialize, int priority)` (0x177650):
/// whole 64-bit `priority == 0xffff` and nonzero `initialize` write the 56 colour records at
/// `D_004C5890`; the fill path leaves `0x4c5b50` in `v0`, the other paths `0xffff`.
pub fn direction_ne_chase_static_init(c: &mut Cpu, initialize: u64, priority: u64) {
    c.g[V0][0] = 0xffff;
    if priority == 0xffffu64 && initialize != 0u64 {
        for (i, record) in DIRECTION_NE_COLOURS.iter().enumerate() {
            let base = DIRECTION_NE_COLOUR_BASE + 16 * i as u32;
            for (k, word) in record.iter().enumerate() {
                wr32(c, base + 4 * k as u32, *word);
            }
        }
        c.g[V0][0] = sx(0x004c_5b50);
    }
}

/// `void DirectionNeChaseCameraAlgorithm_GlobalCtor(void)` (0x177e30): call the static
/// initialiser with `(1, 0xffff)` and return its full 64-bit `v0`.
pub fn direction_ne_chase_camera_algorithm_global_ctor(c: &mut Cpu) -> R<u64> {
    c.g[A0][0] = sx(1);
    c.g[A1][0] = sx(0xffff);
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, DIRECTION_NE_STATIC_INIT, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! update_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, arg(c, 0));
            done_void(c, ra, r);
        }
    };
}

update_adapter!(
    a_default_4_chase_camera_algorithm_update,
    default_4_chase_camera_algorithm_update
);
update_adapter!(
    a_direction_ne_chase_camera_algorithm_update,
    direction_ne_chase_camera_algorithm_update
);

fn a_direction_ne_chase_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = direction_ne_chase_camera_algorithm_dtor(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_direction_ne_chase_static_init(c: &mut Cpu) {
    direction_ne_chase_static_init(c, arg64(c, 0), arg64(c, 1));
    ret(c);
}

fn a_direction_ne_chase_camera_algorithm_global_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = direction_ne_chase_camera_algorithm_global_ctor(c);
    done_u64(c, ra, r);
}

fn a_spoke_chase_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spoke_chase_camera_algorithm_dtor(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_7110,
        a_default_4_chase_camera_algorithm_update,
        "Default_4ChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_7368,
        a_direction_ne_chase_camera_algorithm_update,
        "DirectionNeChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_7520,
        a_direction_ne_chase_camera_algorithm_dtor,
        "DirectionNeChaseCameraAlgorithm_dtor",
    ),
    (
        0x0017_7650,
        a_direction_ne_chase_static_init,
        "DirectionNeChaseCameraAlgorithm_StaticInit",
    ),
    (
        0x0017_7e30,
        a_direction_ne_chase_camera_algorithm_global_ctor,
        "DirectionNeChaseCameraAlgorithm_GlobalCtor",
    ),
    (
        0x0017_7e90,
        a_spoke_chase_camera_algorithm_dtor,
        "SpokeChaseCameraAlgorithm_dtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_12`).
    const GATE: u32 = DATA + 0x4800;
    const MAGIC: u32 = 0x5e32_0011;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const PASS_N: u32 = FIX + 0x800;
    const PASS_LOG: u32 = FIX + 0x1000;
    const THIS: u32 = FIX + 0x100;
    const RESULT: u32 = FIX + 0x300;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// The literal-pool words at `gp - off` for `lo..=hi` (offsets stepping by four).
    fn seed_lits(c: &mut Cpu, r: &mut Rng, lo: u32, hi: u32) {
        let mut off = lo;
        while off <= hi {
            put32(c, GAME_GP.wrapping_sub(off), r.next_u32());
            off += 4;
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), fakes armed,
    /// then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.bus.write64(RESULT, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    /// A chase pass: log `f12`..`f19` (the float lanes it reads) and answer.
    fn log_pass(c: &mut Cpu) {
        let n = next_call(c, PASS_N);
        let base = PASS_LOG + 0x20 * (n % 32);
        for i in 0..8 {
            let v = c.f[12 + i as usize];
            c.bus.write32(base + 4 * i as u32, v);
        }
    }

    /// The base destructor fake: its answer uses both whole 64-bit arguments and has nonzero upper
    /// 32 bits, so a narrowed or dropped lane shows up in RAM.
    fn fake_chase_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_chase_dtor),
                ssx3_ee::s01::f_00162458__generated,
            );
        }
        let this = c.g[A0][0];
        let flags = c.g[A1][0];
        let v = 0x9e37_79b9_7f4a_7c15u64
            ^ this.wrapping_mul(0x0000_0001_0000_01b3)
            ^ flags.rotate_left(17);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// The static initialiser fake of the global constructor: answers from both arguments in all
    /// 64 bits.
    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_static_init),
                ssx3_ee::s02::f_00177650__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let v =
            0x9e37_79b9_7f4a_7c15u64 ^ a0.wrapping_mul(0x0000_0001_0000_01b3) ^ a1.rotate_left(29);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! pass_fakes {
        ($($name:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::s01::$gen);
                    }
                    log_pass(c);
                    answer(c, 0);
                }
            )*
        };
    }

    pass_fakes! {
        fake_162568 OVERRIDE_00162568 f_00162568__generated;
        fake_162998 OVERRIDE_00162998 f_00162998__generated;
        fake_162a20 OVERRIDE_00162A20 f_00162a20__generated;
        fake_162b80 OVERRIDE_00162B80 f_00162b80__generated;
        fake_162c78 OVERRIDE_00162C78 f_00162c78__generated;
        fake_163010 OVERRIDE_00163010 f_00163010__generated;
        fake_163270 OVERRIDE_00163270 f_00163270__generated;
        fake_1633b0 OVERRIDE_001633B0 f_001633b0__generated;
        fake_163450 OVERRIDE_00163450 f_00163450__generated;
        fake_162b90 OVERRIDE_00162B90 f_00162b90__generated;
        fake_1635f8 OVERRIDE_001635F8 f_001635f8__generated;
        fake_164878 OVERRIDE_00164878 f_00164878__generated;
        fake_1646a0 OVERRIDE_001646A0 f_001646a0__generated;
        fake_1641c0 OVERRIDE_001641C0 f_001641c0__generated;
        fake_1643a8 OVERRIDE_001643A8 f_001643a8__generated;
        fake_165540 OVERRIDE_00165540 f_00165540__generated;
    }

    /// Hook the fakes into the override slots (once per process) and open the gate / reset the
    /// per-machine pass journal.
    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162568),
            fake_162568,
            prev_cell(fake_162568),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162998),
            fake_162998,
            prev_cell(fake_162998),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162A20),
            fake_162a20,
            prev_cell(fake_162a20),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162B80),
            fake_162b80,
            prev_cell(fake_162b80),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162C78),
            fake_162c78,
            prev_cell(fake_162c78),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00163010),
            fake_163010,
            prev_cell(fake_163010),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00163270),
            fake_163270,
            prev_cell(fake_163270),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001633B0),
            fake_1633b0,
            prev_cell(fake_1633b0),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00163450),
            fake_163450,
            prev_cell(fake_163450),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162B90),
            fake_162b90,
            prev_cell(fake_162b90),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001635F8),
            fake_1635f8,
            prev_cell(fake_1635f8),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00164878),
            fake_164878,
            prev_cell(fake_164878),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001646A0),
            fake_1646a0,
            prev_cell(fake_1646a0),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001641C0),
            fake_1641c0,
            prev_cell(fake_1641c0),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001643A8),
            fake_1643a8,
            prev_cell(fake_1643a8),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00165540),
            fake_165540,
            prev_cell(fake_165540),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162458),
            fake_chase_dtor,
            prev_cell(fake_chase_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00177650),
            fake_static_init,
            prev_cell(fake_static_init),
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(PASS_N, 0);
    }

    /// Straight-line update: there are no branches; the fixture varies all `.lit4` words and the
    /// orbit-angle field, and the fake records all eight float lanes (`f12`..`f19`) into RAM.
    #[test]
    fn default_4_chase_camera_algorithm_update_boundary() {
        run(
            ssx3_ee::s02::f_00177110__generated,
            a_default_4_chase_camera_algorithm_update,
            0x0017_7110,
            &|c, r, _| {
                seed_lits(c, r, 0x5fc4, 0x6064);
                fill(c, r, THIS, 0xa0 / 4);
                args(c, &[THIS]);
            },
        );
    }

    /// Straight-line update: no branches; all `.lit4` words, the object and `this + 0x390` random,
    /// with all eight float lanes journaled by the fakes (including the fixed-direction `f12`).
    #[test]
    fn direction_ne_chase_camera_algorithm_update_boundary() {
        run(
            ssx3_ee::s02::f_00177368__generated,
            a_direction_ne_chase_camera_algorithm_update,
            0x0017_7368,
            &|c, r, _| {
                seed_lits(c, r, 0x5f50, 0x5fbc);
                fill(c, r, THIS, 0xa0 / 4);
                put32(c, THIS + ORBIT_ANGLE, r.next_u32());
                args(c, &[THIS]);
            },
        );
    }

    const FLAGS: [u64; 8] = [
        0,
        1,
        2,
        0xffff_ffff,
        0x8000_0000,
        0x1234_5678,
        0xdead_beef_0000_0001,
        0x0000_0001_ffff_fffe,
    ];

    /// Random object bytes and a whole-64-bit flags lane, covering zero, odd/even, sign-bit and
    /// noncanonical high words.
    fn fixture_dtor(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x40 / 4);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = FLAGS[(r.next_u32() as usize) % FLAGS.len()];
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    store_v0!(old_direction_ne_dtor, ssx3_ee::s02::f_00177520__generated);
    store_v0!(
        typed_direction_ne_dtor,
        a_direction_ne_chase_camera_algorithm_dtor
    );

    /// Straight-line destructor (no branches): vtable `D_0045CB28` at `+0x10`, base destructor
    /// called with `(this, flags)` and the whole 64-bit callee result kept.
    #[test]
    fn direction_ne_chase_camera_algorithm_dtor_boundary() {
        run(
            old_direction_ne_dtor,
            typed_direction_ne_dtor,
            0x0017_7520,
            &|c, r, _| fixture_dtor(c, r),
        );
    }

    store_v0!(old_spoke_dtor, ssx3_ee::s02::f_00177e90__generated);
    store_v0!(typed_spoke_dtor, a_spoke_chase_camera_algorithm_dtor);

    /// Straight-line destructor (no branches): vtable `D_0045CCC8` at `+0x10`, base destructor
    /// called with `(this, flags)` and the whole 64-bit callee result kept.
    #[test]
    fn spoke_chase_camera_algorithm_dtor_boundary() {
        run(old_spoke_dtor, typed_spoke_dtor, 0x0017_7e90, &|c, r, _| {
            fixture_dtor(c, r)
        });
    }

    store_v0!(old_static_init, ssx3_ee::s02::f_00177650__generated);
    store_v0!(typed_static_init, a_direction_ne_chase_static_init);

    /// Branches: priority mismatch (low mismatch, high-word-only mismatch), priority match with
    /// zero initialize, high-word-only nonzero initialize (fill), and ordinary fill. The real ELF
    /// image seeds the `.lit4` pool the generated twin reads; both write all 56 colour records.
    #[test]
    fn direction_ne_chase_static_init_boundary() {
        run(
            old_static_init,
            typed_static_init,
            0x0017_7650,
            &|c, r, seed| {
                elf_image(c);
                crate::difftest::colour_pool(c, 0x0049_d1bc, |k| {
                    DIRECTION_NE_COLOURS[k / 4][k % 4]
                });
                let init = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    _ => 1 + (r.next_u32() as u64),
                };
                let priority = match seed % 7 {
                    0 => 0xffff_ffffu64,
                    1 => 0x0000_0001_0000_ffffu64,
                    2 => (r.next_u32() as u64) & 0xfffe,
                    _ => 0xffffu64,
                };
                c.g[A0][0] = init;
                c.g[A1][0] = priority;
            },
        );
    }

    store_v0!(
        old_direction_ne_global_ctor,
        ssx3_ee::s02::f_00177e30__generated
    );
    store_v0!(
        typed_direction_ne_global_ctor,
        a_direction_ne_chase_camera_algorithm_global_ctor
    );

    /// Straight-line global constructor (no branches): calls the static initialiser with `(1,
    /// 0xffff)` and keeps its whole 64-bit result.
    #[test]
    fn direction_ne_chase_camera_algorithm_global_ctor_boundary() {
        run(
            old_direction_ne_global_ctor,
            typed_direction_ne_global_ctor,
            0x0017_7e30,
            &|_, _, _| {},
        );
    }
}

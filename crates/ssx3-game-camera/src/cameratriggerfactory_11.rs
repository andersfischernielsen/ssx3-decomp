//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-11`): the camera-trigger manager's static init/destroy
//! and global ctor/dtor thunks, the small script-camera and camera-algorithm destructors, the
//! `Member10_CallV05` virtual forwarding stub, and the Default_2 / Default_4 chase-camera
//! destructors and Default_2 update.
//!
//! The manager globals and the default cameras stay in guest RAM through named offsets. The
//! static init fills the 56 four-word records at `0x4c54b0..0x4c582c` (each word either a
//! literal bit pattern or the `.lit4` word at `gp - off`), sets `D_004A4DF0` to all ones,
//! installs the two `f12`/`f13` words the old fill leaves for the constructor call, and then
//! constructs (or destroys) the manager at `0x4c5830`. Calls into code that is still
//! register-level (`CameraTriggerMan_ctor`/`_dtor`, `__builtin_delete`, the chase base
//! destructor, the static init called by the global ctor/dtor thunks, the fifteen chase update
//! passes and the virtual update slot of `Member10_CallV05`) stay `gcall`/`call_ptr`s by
//! address so the call logs match the old bodies'.
//!
//! Floats: the update only copies `.lit4` words into `f12`..`f19` (and the fixed literals into
//! `f12`..`f15`); no arithmetic is performed, so the bits are copied unchanged through
//! [`FpuF32`]. The update keeps the old `0xa0`-byte frame below `sp` because the chase passes
//! receive that frame as their `info` pointer.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames (except the update's `info`
//! frame), the scratch values left in registers other than the observable `v0` (the vtable
//! word on the non-deleting destructor path, the callee's `v0` otherwise) and the stale
//! argument lanes the callees do not read. Kernel services: none.

use crate::abi::{arg, arg64, set_reg, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `CameraTriggerMan_ctor(this)` and `CameraTriggerMan_dtor(this, flags)` (at 0x4c5830).
const CTM_CTOR: u32 = 0x0016_c800;
const CTM_DTOR: u32 = 0x0016_c888;
/// `CameraTriggerMan_StaticInitDestroy(init, prio)`.
const CAMERA_TRIGGER_MAN_STATIC_INIT_DESTROY: u32 = 0x0017_5a20;
/// `__builtin_delete(p)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// The shared chase-camera base destructor `ChaseCameraAlgorithm_dtor(this, flags)`.
const CHASE_CAMERA_BASE_DTOR: u32 = 0x0016_2458;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (the `.lit4` pool and manager flag are relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The 56 four-word colour/blend records filled by the static init (`0x4c54b0..0x4c582c`).
const TRIGGER_MAN_VALUES: u32 = 0x004c_54b0;
/// `D_004A4DF0` (`gp + 0x1d00`), set to all ones by the static init.
const TRIGGER_MAN_INIT_FLAGS: u32 = GP_BASE + 0x1d00;
/// The manager object constructed at `0x4c5830`.
const TRIGGER_MAN: u32 = 0x004c_5830;
/// The `f12`/`f13` `.lit4` slots the old fill leaves loaded at the constructor call.
const FILL_F12_OFF: u32 = 0x6258;
const FILL_F13_OFF: u32 = 0x62d4;
/// A manager / algorithm object's method-table pointer word.
const ALGORITHM_VTABLE: u32 = 0x10;
/// Method-table slot 5: delta at `+0x28`, function at `+0x2c`.
const SLOT_UPDATE_DELTA: u32 = 0x28;
const SLOT_UPDATE_FN: u32 = 0x2c;
/// The script/camera algorithm destructor vtable (`0x460000 - 0x4220`).
const CAMERA_ALGORITHM_DTOR_VTABLE: u32 = 0x0046_0000 - 0x4220;
/// The two default chase-camera destructor vtables.
const DEFAULT_2_CHASE_VTABLE: u32 = 0x0046_0000 - 0x3550;
const DEFAULT_4_CHASE_VTABLE: u32 = 0x0046_0000 - 0x3640;

/// One word of the static init's 56 records: a literal bit pattern or the word at `gp - off`.
#[derive(Clone, Copy)]
enum Word {
    Fixed(u32),
    Gp(u32),
}

use Word::{Fixed, Gp};

/// The 56 records, in address order from `TRIGGER_MAN_VALUES`.
const TRIGGER_MAN_WORDS: [[Word; 4]; 56] = [
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f000000),
    ],
    [
        Gp(0x6304),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
    ],
    [
        Gp(0x6300),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
    ],
    [Gp(0x62fc), Gp(0x62dc), Gp(0x62d8), Gp(0x62f8)],
    [Gp(0x62f4), Gp(0x62d4), Gp(0x62d0), Fixed(0x00000000)],
    [
        Gp(0x62f0),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
    ],
    [Gp(0x62ec), Gp(0x62cc), Gp(0x62c8), Gp(0x62e8)],
    [Gp(0x62e4), Gp(0x62c4), Fixed(0x3f800000), Fixed(0x3f800000)],
    [Gp(0x62e0), Gp(0x62c0), Gp(0x62b0), Fixed(0x00000000)],
    [Gp(0x62bc), Gp(0x62ac), Gp(0x62a8), Gp(0x62b8)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [Fixed(0x3f800000), Gp(0x62b4), Gp(0x62a4), Gp(0x62b4)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f000000),
        Fixed(0x3f800000),
        Fixed(0x3f000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f000000),
        Fixed(0x3f800000),
        Fixed(0x3f000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f000000),
        Fixed(0x3f800000),
        Fixed(0x3f000000),
    ],
    [Fixed(0x3f800000), Gp(0x6298), Gp(0x6294), Gp(0x62a0)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Gp(0x6290),
        Fixed(0x00000000),
    ],
    [Gp(0x629c), Gp(0x628c), Gp(0x6288), Fixed(0x00000000)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Gp(0x627c),
        Fixed(0x00000000),
    ],
    [Fixed(0x3f800000), Gp(0x6278), Gp(0x6274), Fixed(0x00000000)],
    [Fixed(0x3f800000), Gp(0x6270), Gp(0x626c), Gp(0x6284)],
    [Fixed(0x3f800000), Gp(0x6258), Gp(0x6268), Fixed(0x3f800000)],
    [Fixed(0x3f800000), Gp(0x6264), Fixed(0x3f800000), Gp(0x6280)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [Fixed(0x3f800000), Gp(0x6260), Gp(0x625c), Fixed(0x00000000)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Gp(0x6244),
        Fixed(0x3f800000),
        Fixed(0x00000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [
        Gp(0x6254),
        Fixed(0x00000000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [Fixed(0x3f800000), Gp(0x6240), Gp(0x623c), Gp(0x6250)],
    [Fixed(0x3f800000), Gp(0x6238), Fixed(0x3f800000), Gp(0x624c)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Gp(0x6234),
        Fixed(0x00000000),
    ],
    [Fixed(0x3f800000), Gp(0x6230), Fixed(0x3f800000), Gp(0x6248)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x3f800000),
    ],
    [Fixed(0x3f800000), Gp(0x6258), Fixed(0x3f800000), Gp(0x6258)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
    [Fixed(0x3f800000), Gp(0x6224), Fixed(0x3f800000), Gp(0x622c)],
    [Fixed(0x3f800000), Fixed(0x3f800000), Gp(0x6220), Gp(0x6228)],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Gp(0x621c),
        Fixed(0x00000000),
    ],
    [Fixed(0x3f800000), Gp(0x6218), Gp(0x6214), Fixed(0x00000000)],
    [Fixed(0x3f800000), Gp(0x6208), Gp(0x6204), Fixed(0x00000000)],
    [Fixed(0x3f800000), Gp(0x6200), Gp(0x61fc), Gp(0x6210)],
    [Fixed(0x3f800000), Gp(0x61f8), Gp(0x61f4), Gp(0x620c)],
    [
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
    ],
    [
        Fixed(0x3f800000),
        Fixed(0x3f800000),
        Fixed(0x00000000),
        Fixed(0x00000000),
    ],
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` word at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// Load the float registers a register-level callee reads (`f12`..`f19`).
macro_rules! setf {
    ($c:ident, [$(($r:expr, $v:expr)),* $(,)?] $(,)?) => {{
        let regs = [$(($r as usize, $v)),*];
        for (r, v) in regs.iter() {
            $c.f[*r] = v.0;
        }
    }};
}

/// Run `f` with `size` bytes of scratch below `sp`, as the old body's frame; `sp` is restored.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- CameraTriggerMan_StaticInitDestroy (0x175a20). --------------------------------------------

/// Store the 56 four-word records at `TRIGGER_MAN_VALUES`: fixed literals and the `.lit4`
/// words at `gp - off`, in address order.
fn fill_trigger_man_values(c: &mut Cpu) {
    for (record, words) in TRIGGER_MAN_WORDS.iter().enumerate() {
        let base = TRIGGER_MAN_VALUES + 0x10 * record as u32;
        for (lane, word) in words.iter().enumerate() {
            let bits = match *word {
                Word::Fixed(bits) => bits,
                Word::Gp(off) => rd32(c, GP_BASE.wrapping_sub(off)),
            };
            wr32(c, base + 4 * lane as u32, bits);
        }
    }
}

/// `void CameraTriggerMan_StaticInitDestroy(int init, uint prio)` (0x175a20): only
/// `prio == 0xffff` (the whole 64-bit argument) acts. `init == 0` destroys the manager at
/// `0x4c5830` with flags 2; any non-zero `init` fills the 56 records, sets `D_004A4DF0` to
/// all ones, leaves the two `.lit4` words in `f12`/`f13`, and constructs the manager. The
/// old body leaves `0xffff` in `v0` on the priority-mismatch path.
pub fn camera_trigger_man_static_init_destroy(c: &mut Cpu, init: u64, prio: u64) -> R<()> {
    set_ret(c, 0xffff);
    if prio != 0xffff {
        return Ok(());
    }
    if init == 0 {
        gcall(c, CTM_DTOR, [TRIGGER_MAN, 2])?;
        return Ok(());
    }
    fill_trigger_man_values(c);
    c.sb(TRIGGER_MAN_INIT_FLAGS, 0xff);
    c.sw(TRIGGER_MAN_INIT_FLAGS, 0xffff_ffff);
    c.f[12] = rd32(c, GP_BASE.wrapping_sub(FILL_F12_OFF));
    c.f[13] = rd32(c, GP_BASE.wrapping_sub(FILL_F13_OFF));
    gcall(c, CTM_CTOR, [TRIGGER_MAN])?;
    Ok(())
}

// --- The destructors. -------------------------------------------------------------------------

/// Deleting destructor shape shared by `CameraTriggerMan_Member45bde0_dtor`,
/// `ScriptCameraAlgo_dtor` and `SubjectScriptCameraAlgo_dtor`: install `vtable` at `this + 0x10`
/// (leaving its sign-extended word in `v0`) and delete `this` when bit 0 of `flags` is set.
fn vptr_delete_dtor(c: &mut Cpu, this: u32, flags: u32, vtable: u32) -> R<()> {
    set_ret(c, vtable);
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), vtable);
    if flags & 1 != 0 {
        gcall(c, BUILTIN_DELETE, [this])?;
    }
    Ok(())
}

/// `void CameraTriggerMan_Member45bde0_dtor(void* this, int flags)` (0x176270).
pub fn camera_trigger_man_member45bde0_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    vptr_delete_dtor(c, this, flags, CAMERA_ALGORITHM_DTOR_VTABLE)
}

/// `void ScriptCameraAlgo_dtor(void* this, int flags)` (0x176328).
pub fn script_camera_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    vptr_delete_dtor(c, this, flags, CAMERA_ALGORITHM_DTOR_VTABLE)
}

/// `void SubjectScriptCameraAlgo_dtor(void* this, int flags)` (0x1763c8).
pub fn subject_script_camera_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    vptr_delete_dtor(c, this, flags, CAMERA_ALGORITHM_DTOR_VTABLE)
}

/// Shared default chase-camera destructor: install `vtable` at `this + 0x10` and call the
/// shared chase base destructor with `(this, flags)` (whole 64-bit flags), returning its full
/// 64-bit `v0`.
fn chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64, vtable: u32) -> R<u64> {
    set_reg(c, V0, sx(vtable));
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), vtable);
    c.g[A0][0] = sx(this);
    c.g[A1][0] = flags;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, CHASE_CAMERA_BASE_DTOR, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `void Default_2ChaseCameraAlgorithm_dtor(void* this)` (0x176aa8).
pub fn default_2_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_camera_algorithm_dtor(c, this, flags, DEFAULT_2_CHASE_VTABLE)
}

/// `void Default_4ChaseCameraAlgorithm_dtor(void* this)` (0x1770a8).
pub fn default_4_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_camera_algorithm_dtor(c, this, flags, DEFAULT_4_CHASE_VTABLE)
}

// --- Member10_CallV05 and the global ctor/dtor thunks. -----------------------------------------

/// `void CameraTriggerMan_Member10_CallV05(void* this)` (0x1762f0): call the virtual at
/// `vtable + 0x2c` with `this` adjusted by the `short` delta at `+0x28`; the old body leaves
/// the target address in `a1` too.
pub fn camera_trigger_man_member10_call_v05(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this.wrapping_add(ALGORITHM_VTABLE));
    let delta = c.lh(vt.wrapping_add(SLOT_UPDATE_DELTA)) as u32;
    let target = rd32(c, vt.wrapping_add(SLOT_UPDATE_FN));
    gcall(c, target, [this.wrapping_add(delta), target])?;
    Ok(())
}

/// Call `CameraTriggerMan_StaticInitDestroy(a0, 0xffff)` as the global ctor/dtor thunks do.
fn static_init_thunk(c: &mut Cpu, init: u32) -> R<()> {
    gcall(c, CAMERA_TRIGGER_MAN_STATIC_INIT_DESTROY, [init, 0xffff])?;
    Ok(())
}

/// `CameraTriggerMan_GlobalCtors` (0x176a28): static init with `(1, 0xffff)`.
pub fn camera_trigger_man_global_ctors(c: &mut Cpu) -> R<()> {
    static_init_thunk(c, 1)
}

/// `CameraTriggerMan_GlobalDtors` (0x176a48): static destroy with `(0, 0xffff)`.
pub fn camera_trigger_man_global_dtors(c: &mut Cpu) -> R<()> {
    static_init_thunk(c, 0)
}

// --- Default_2ChaseCameraAlgorithm_Update (0x176b10). -----------------------------------------

/// `void Default_2ChaseCameraAlgorithm_Update(void* this)` (0x176b10): gather the rider state
/// into the `0xa0`-byte scratch frame, then run the fifteen shared chase-camera passes with this
/// camera's `.lit4` tuning constants and the fixed look-ahead, collision pull and low-speed-hold
/// literals.
pub fn default_2_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, 0xa0, |c, info| {
        setf!(
            c,
            [
                (19, lit(c, 0x61d8)),
                (12, lit(c, 0x61d4)),
                (13, lit(c, 0x61d0)),
                (14, lit(c, 0x61cc)),
                (15, lit(c, 0x61c8)),
                (16, lit(c, 0x61c4)),
                (17, lit(c, 0x61c0)),
                (18, lit(c, 0x61bc)),
            ],
        );
        gcall(c, 0x0016_2568, [this, info])?;

        gcall(c, 0x0016_2998, [this, info])?;
        let f21 = lit(c, 0x61b8);
        gcall(c, 0x0016_2a20, [this, info])?;
        gcall(c, 0x0016_2b80, [this, info])?;
        gcall(c, 0x0016_2c78, [this, info])?;

        setf!(
            c,
            [
                (17, lit(c, 0x61b4)),
                (18, lit(c, 0x61b0)),
                (12, lit(c, 0x61ac)),
                (13, lit(c, 0x61a8)),
                (14, lit(c, 0x61a4)),
                (15, FpuF32(0x40a8_0000)),
                (16, lit(c, 0x61a0)),
            ],
        );
        gcall(c, 0x0016_3010, [this, info])?;

        setf!(
            c,
            [
                (16, lit(c, 0x619c)),
                (12, lit(c, 0x6198)),
                (13, lit(c, 0x6194)),
                (14, lit(c, 0x6190)),
                (15, lit(c, 0x618c)),
            ],
        );
        gcall(c, 0x0016_3270, [this, info])?;

        setf!(
            c,
            [
                (13, lit(c, 0x6188)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x6184)),
                (12, FpuF32::ZERO),
            ],
        );
        gcall(c, 0x0016_33b0, [this, info])?;

        setf!(
            c,
            [
                (18, lit(c, 0x6180)),
                (19, lit(c, 0x617c)),
                (17, f21),
                (12, lit(c, 0x6178)),
                (16, FpuF32::ZERO),
                (13, lit(c, 0x6174)),
                (14, lit(c, 0x6170)),
                (15, lit(c, 0x616c)),
            ],
        );
        gcall(c, 0x0016_3450, [this, info])?;

        setf!(
            c,
            [
                (16, lit(c, 0x6168)),
                (12, lit(c, 0x6164)),
                (13, lit(c, 0x6160)),
                (14, lit(c, 0x615c)),
                (15, lit(c, 0x6158)),
            ],
        );
        gcall(c, 0x0016_2b90, [this, info])?;

        setf!(
            c,
            [
                (14, lit(c, 0x6154)),
                (15, lit(c, 0x6150)),
                (13, lit(c, 0x614c)),
                (12, lit(c, 0x6148)),
            ],
        );
        gcall(c, 0x0016_35f8, [this, info])?;

        setf!(c, [(12, lit(c, 0x6144))]);
        gcall(c, 0x0016_4878, [this, info])?;

        setf!(c, [(12, lit(c, 0x6140)), (13, lit(c, 0x613c))]);
        gcall(c, 0x0016_46a0, [this, info])?;

        setf!(
            c,
            [
                (12, FpuF32(0x4416_0000)),
                (15, f21),
                (13, FpuF32(0x4396_0000)),
                (14, FpuF32(0x42c8_0000)),
            ],
        );
        gcall(c, 0x0016_41c0, [this, info])?;

        setf!(
            c,
            [
                (13, FpuF32(0x3fc0_0000)),
                (12, FpuF32(0x4170_0000)),
                (14, FpuF32(0x3fc0_0000)),
            ],
        );
        gcall(c, 0x0016_43a8, [this, info])?;
        Ok(())
    })
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_trigger_man_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_static_init_destroy(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_member45bde0_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_member45bde0_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_member10_call_v05(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_member10_call_v05(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_script_camera_algo_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_camera_algo_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_subject_script_camera_algo_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = subject_script_camera_algo_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_global_ctors(c);
    done_void(c, ra, r);
}

fn a_camera_trigger_man_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_global_dtors(c);
    done_void(c, ra, r);
}

fn a_default_2_chase_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = default_2_chase_camera_algorithm_dtor(c, this, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_default_2_chase_camera_algorithm_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = default_2_chase_camera_algorithm_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_default_4_chase_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = default_4_chase_camera_algorithm_dtor(c, this, arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_5a20,
        a_camera_trigger_man_static_init_destroy,
        "CameraTriggerMan_StaticInitDestroy",
    ),
    (
        0x0017_6270,
        a_camera_trigger_man_member45bde0_dtor,
        "CameraTriggerMan_Member45bde0_dtor",
    ),
    (
        0x0017_62f0,
        a_camera_trigger_man_member10_call_v05,
        "CameraTriggerMan_Member10_CallV05",
    ),
    (
        0x0017_6328,
        a_script_camera_algo_dtor,
        "ScriptCameraAlgo_dtor",
    ),
    (
        0x0017_63c8,
        a_subject_script_camera_algo_dtor,
        "SubjectScriptCameraAlgo_dtor",
    ),
    (
        0x0017_6a28,
        a_camera_trigger_man_global_ctors,
        "CameraTriggerMan_GlobalCtors",
    ),
    (
        0x0017_6a48,
        a_camera_trigger_man_global_dtors,
        "CameraTriggerMan_GlobalDtors",
    ),
    (
        0x0017_6aa8,
        a_default_2_chase_camera_algorithm_dtor,
        "Default_2ChaseCameraAlgorithm_dtor",
    ),
    (
        0x0017_6b10,
        a_default_2_chase_camera_algorithm_update,
        "Default_2ChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_70a8,
        a_default_4_chase_camera_algorithm_dtor,
        "Default_4ChaseCameraAlgorithm_dtor",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (the real bodies run when the gate is off).
    const GATE: u32 = DATA + 0x47f0;
    const MAGIC: u32 = 0x5e32_0010;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    const OBJ: u32 = FIX + 0x100;
    const VT: u32 = FIX + 0x200;
    const CHASE_OBJ: u32 = FIX + 0x400;
    const PASS_N: u32 = FIX + 0x600;
    const PASS_LOG: u32 = FIX + 0x700;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    /// The next call index of the counter at `at`.
    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    /// A chase pass: log `f12`..`f19` (they are what the pass reads) and answer.
    fn log_pass(c: &mut Cpu) {
        let n = next_call(c, PASS_N);
        let base = PASS_LOG + 0x20 * (n % 32);
        for i in 0..8 {
            let v = c.f[12 + i as usize];
            c.bus.write32(base + 4 * i, v);
        }
    }

    gated_fakes! {
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer64(c, 0x9e37_79b9_7f4a_7c15)
        };
        fake_ctm_ctor s02 OVERRIDE_0016C800 f_0016c800__generated |c| {
            answer64(c, 0x1111_2222_3333_4444)
        };
        fake_ctm_dtor s02 OVERRIDE_0016C888 f_0016c888__generated |c| {
            answer64(c, 0x5555_6666_7777_8888)
        };
        fake_static_init s02 OVERRIDE_00175A20 f_00175a20__generated |c| {
            answer64(c, 0xaaaa_bbbb_cccc_dddd)
        };
        fake_chase_dtor s01 OVERRIDE_00162458 f_00162458__generated |c| {
            let this = c.g[A0][0];
            let flags = c.g[A1][0];
            let v = 0x9e37_79b9_7f4a_7c15u64
                ^ this.wrapping_mul(0x0000_0001_0000_01b3)
                ^ flags.rotate_left(17);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        };
        fake_gather s01 OVERRIDE_00162568 f_00162568__generated |c| {
            log_pass(c);
            answer(c, 0)
        };
        fake_pass_162998 s01 OVERRIDE_00162998 f_00162998__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162a20 s01 OVERRIDE_00162A20 f_00162a20__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162b80 s01 OVERRIDE_00162B80 f_00162b80__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162c78 s01 OVERRIDE_00162C78 f_00162c78__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163010 s01 OVERRIDE_00163010 f_00163010__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163270 s01 OVERRIDE_00163270 f_00163270__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1633b0 s01 OVERRIDE_001633B0 f_001633b0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163450 s01 OVERRIDE_00163450 f_00163450__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162b90 s01 OVERRIDE_00162B90 f_00162b90__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1635f8 s01 OVERRIDE_001635F8 f_001635f8__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_164878 s01 OVERRIDE_00164878 f_00164878__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1646a0 s01 OVERRIDE_001646A0 f_001646a0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1641c0 s01 OVERRIDE_001641C0 f_001641c0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1643a8 s01 OVERRIDE_001643A8 f_001643a8__generated |c| { log_pass(c); answer(c, 0) };
    }

    macro_rules! v0_pair {
        ($old:ident, $typed:ident, $old_fn:path, $typed_fn:path) => {
            fn $old(c: &mut Cpu) {
                store_v0(c, $old_fn);
            }
            fn $typed(c: &mut Cpu) {
                store_v0(c, $typed_fn);
            }
        };
    }

    v0_pair!(
        static_init_old,
        static_init_typed,
        ssx3_ee::s02::f_00175a20__generated,
        a_camera_trigger_man_static_init_destroy
    );
    v0_pair!(
        member45bde0_dtor_old,
        member45bde0_dtor_typed,
        ssx3_ee::s02::f_00176270__generated,
        a_camera_trigger_man_member45bde0_dtor
    );
    v0_pair!(
        member10_call_v05_old,
        member10_call_v05_typed,
        ssx3_ee::s02::f_001762f0__generated,
        a_camera_trigger_man_member10_call_v05
    );
    v0_pair!(
        script_algo_dtor_old,
        script_algo_dtor_typed,
        ssx3_ee::s02::f_00176328__generated,
        a_script_camera_algo_dtor
    );
    v0_pair!(
        subject_algo_dtor_old,
        subject_algo_dtor_typed,
        ssx3_ee::s02::f_001763c8__generated,
        a_subject_script_camera_algo_dtor
    );
    v0_pair!(
        global_ctors_old,
        global_ctors_typed,
        ssx3_ee::s02::f_00176a28__generated,
        a_camera_trigger_man_global_ctors
    );
    v0_pair!(
        global_dtors_old,
        global_dtors_typed,
        ssx3_ee::s02::f_00176a48__generated,
        a_camera_trigger_man_global_dtors
    );
    v0_pair!(
        default_2_dtor_old,
        default_2_dtor_typed,
        ssx3_ee::s02::f_00176aa8__generated,
        a_default_2_chase_camera_algorithm_dtor
    );
    v0_pair!(
        default_2_update_old,
        default_2_update_typed,
        ssx3_ee::s02::f_00176b10__generated,
        a_default_2_chase_camera_algorithm_update
    );
    v0_pair!(
        default_4_dtor_old,
        default_4_dtor_typed,
        ssx3_ee::s02::f_001770a8__generated,
        a_default_4_chase_camera_algorithm_dtor
    );

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// gated on, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e32_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The `flags` values for the destructor fixtures: both low bits, sign bit, zeros and
    /// noncanonical 64-bit high words.
    const DTOR_FLAGS: [u64; 8] = [
        0,
        1,
        2,
        3,
        0xffff_ffff,
        0x1_0000_0001,
        0xdead_beef_0000_0001,
        0x8000_0000,
    ];

    /// Destructor fixture: random object bytes, canonical `this`, varied flags.
    fn fixture_deleting_dtor(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, OBJ, 0x40 / 4);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = DTOR_FLAGS[(seed as usize) % DTOR_FLAGS.len()];
    }

    // --- CameraTriggerMan_StaticInitDestroy ----------------------------------------------------

    /// Branches reached: priority mismatch with ordinary and noncanonical 64-bit priority;
    /// priority match with `init == 0` (destroy path); priority match with `init != 0`, both
    /// canonical and a high-word-only nonzero 64-bit `init` (construct/fill path). The `.lit4`
    /// slots in `gp - 0x61f4 .. gp - 0x6304` are random words so the fill's `Gp` table is read
    /// bit for bit.
    #[test]
    fn camera_trigger_man_static_init_destroy_boundary() {
        run(
            static_init_old,
            static_init_typed,
            0x0017_5a20,
            96,
            &|c, r, seed| {
                for off in (0x61f4u32..=0x6304).step_by(4) {
                    put32(c, GAME_GP.wrapping_sub(off), r.next_u32());
                }
                match seed % 6 {
                    0 => {
                        c.g[A0][0] = sx(1);
                        c.g[A1][0] = sx(0x1234);
                    }
                    1 => {
                        c.g[A0][0] = sx(1);
                        c.g[A1][0] = 0x1_0000_ffff;
                    }
                    2 => {
                        c.g[A0][0] = 0;
                        c.g[A1][0] = 0xffff;
                    }
                    3 => {
                        c.g[A0][0] = sx(1);
                        c.g[A1][0] = 0xffff;
                    }
                    4 => {
                        c.g[A0][0] = 0x1_0000_0000;
                        c.g[A1][0] = 0xffff;
                    }
                    _ => {
                        c.g[A0][0] = sx(1);
                        c.g[A1][0] = 0xffff_ffff_ffff_ffff;
                    }
                }
            },
        );
    }

    // --- The deleting destructors --------------------------------------------------------------

    /// Branches reached: bit 0 of `flags` clear (no delete call, `v0` keeps the vtable) and set
    /// (delete call with `this`; its full 64-bit answer becomes `v0`), across even/odd flags
    /// including high-word bits.
    #[test]
    fn camera_trigger_man_member45bde0_dtor_boundary() {
        run(
            member45bde0_dtor_old,
            member45bde0_dtor_typed,
            0x0017_6270,
            SEEDS,
            &fixture_deleting_dtor,
        );
    }

    /// Branches reached: bit 0 of `flags` clear (no delete) and set (delete), as above.
    #[test]
    fn script_camera_algo_dtor_boundary() {
        run(
            script_algo_dtor_old,
            script_algo_dtor_typed,
            0x0017_6328,
            SEEDS,
            &fixture_deleting_dtor,
        );
    }

    /// Branches reached: bit 0 of `flags` clear (no delete) and set (delete), as above.
    #[test]
    fn subject_script_camera_algo_dtor_boundary() {
        run(
            subject_algo_dtor_old,
            subject_algo_dtor_typed,
            0x0017_63c8,
            SEEDS,
            &fixture_deleting_dtor,
        );
    }

    // --- Member10_CallV05 ----------------------------------------------------------------------

    /// No branches. The vtable slot 5 target is the real empty `func_001762B0` (outside the
    /// translated table, so both sides hit the deterministic miss fake); `delta` covers zero,
    /// positive and negative 16-bit values.
    #[test]
    fn camera_trigger_man_member10_call_v05_boundary() {
        run(
            member10_call_v05_old,
            member10_call_v05_typed,
            0x0017_62f0,
            SEEDS,
            &|c, r, seed| {
                const TARGET: u32 = 0x0017_62b0;
                const DELTAS: [u16; 4] = [0, 0x0010, 0xfff8, 0x7ffc];
                fill(c, r, OBJ, 0x40 / 4);
                put32(c, OBJ + ALGORITHM_VTABLE, VT);
                c.bus
                    .write16(VT + SLOT_UPDATE_DELTA, DELTAS[(seed % 4) as usize]);
                put32(c, VT + SLOT_UPDATE_FN, TARGET);
                c.g[A0][0] = sx(OBJ);
            },
        );
    }

    // --- Global ctor/dtor thunks ---------------------------------------------------------------

    /// No branches: the thunk calls `CameraTriggerMan_StaticInitDestroy(1, 0xffff)` and returns
    /// its full 64-bit answer in `v0`.
    #[test]
    fn camera_trigger_man_global_ctors_boundary() {
        run(
            global_ctors_old,
            global_ctors_typed,
            0x0017_6a28,
            SEEDS,
            &|c, _, seed| {
                c.g[A0][0] = sx(0x10 + seed);
                c.g[A1][0] = sx(0x20 + seed);
            },
        );
    }

    /// No branches: the thunk calls `CameraTriggerMan_StaticInitDestroy(0, 0xffff)` and returns
    /// its full 64-bit answer in `v0`.
    #[test]
    fn camera_trigger_man_global_dtors_boundary() {
        run(
            global_dtors_old,
            global_dtors_typed,
            0x0017_6a48,
            SEEDS,
            &|c, _, seed| {
                c.g[A0][0] = sx(0x10 + seed);
                c.g[A1][0] = sx(0x20 + seed);
            },
        );
    }

    // --- Default_2 / Default_4 chase destructors ------------------------------------------------

    /// No branches: the vtable is installed at `this + 0x10` and the base destructor receives
    /// `(this, flags)` with the whole 64-bit flags; its full 64-bit answer is returned in `v0`.
    #[test]
    fn default_2_chase_camera_algorithm_dtor_boundary() {
        run(
            default_2_dtor_old,
            default_2_dtor_typed,
            0x0017_6aa8,
            SEEDS,
            &fixture_deleting_dtor,
        );
    }

    /// No branches: same shape as Default_2 with its own vtable.
    #[test]
    fn default_4_chase_camera_algorithm_dtor_boundary() {
        run(
            default_4_dtor_old,
            default_4_dtor_typed,
            0x0017_70a8,
            SEEDS,
            &fixture_deleting_dtor,
        );
    }

    // --- Default_2ChaseCameraAlgorithm_Update ---------------------------------------------------

    /// The update's `.lit4` offsets (`gp - off`), seeded with random words by the fixture.
    const UPDATE_LITS: [u32; 40] = [
        0x61d8, 0x61d4, 0x61d0, 0x61cc, 0x61c8, 0x61c4, 0x61c0, 0x61bc, 0x61b8, 0x61b4, 0x61b0,
        0x61ac, 0x61a8, 0x61a4, 0x61a0, 0x619c, 0x6198, 0x6194, 0x6190, 0x618c, 0x6188, 0x6184,
        0x6180, 0x617c, 0x6178, 0x6174, 0x6170, 0x616c, 0x6168, 0x6164, 0x6160, 0x615c, 0x6158,
        0x6154, 0x6150, 0x614c, 0x6148, 0x6144, 0x6140, 0x613c,
    ];

    /// No branches: all fifteen passes are called in order with `(this, &info)` and `f12`..`f19`
    /// (`.lit4` words and the fixed `f15`/`f12` literals), logged by the fakes.
    #[test]
    fn default_2_chase_camera_algorithm_update_boundary() {
        run(
            default_2_update_old,
            default_2_update_typed,
            0x0017_6b10,
            SEEDS,
            &|c, r, _| {
                fill(c, r, CHASE_OBJ, 0x40 / 4);
                put32(c, PASS_N, 0);
                for off in UPDATE_LITS {
                    put32(c, GAME_GP.wrapping_sub(off), r.next_u32());
                }
                c.g[A0][0] = sx(CHASE_OBJ);
            },
        );
    }
}

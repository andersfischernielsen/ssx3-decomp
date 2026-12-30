//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-15`): the camera constants' static initialiser and its
//! constructor, the `cDebugMenuScreen` destructor, and the ellipse / box / line bound-object
//! readers.
//!
//! The fifty-six four-float colour records (`0x4c5f90` .. `0x4c630f`) and the `D_004A4DF8` word
//! are written as a table in the old body's form: literal floats as bit patterns, and the
//! values the old body loads from the `.lit4` pool at `gp - off` read from guest memory at the
//! same offsets when stored. The static initialiser compares whole 64-bit `initialize` and
//! `priority` registers (the old body compares against the zero-extended `0xffff` word).
//!
//! The constructed bound objects stay in guest RAM where register-level code still reads them,
//! through named offsets: their position (`+0`), Euler angles (`+0xc`, `+0x10`, `+0x14`), scale
//! (`+0x18`), method table (`+0x24`) and type word (`+0x28`), plus the line's two extra points
//! (`+0x2c`, `+0x38`). Calls into code that is still register-level (the method-table field
//! accessors and the serializer reads) stay `gcall`s by address, so the call logs match the old
//! bodies'.
//!
//! Whole 64-bit call lanes: the menu destructor passes `operator delete`'s full `v0` through,
//! and the static-initialiser constructor keeps its callee's full `v0`. The readers return the
//! sign-extended low word.
//!
//! Not reproduced on purpose: cycle charges, stack frames and callee-saved spills, and the stale
//! argument registers the old bodies leave for callees that do not read them. Kernel services:
//! none.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Serialize_ReadVec3` (three words) and `Serialize_ReadU32` (a float word).
const READ_VEC3: u32 = 0x002d_25a0;
const READ_U32: u32 = 0x002d_2510;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (the `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The first camera colour record (`cfm_sav_Render_Halo_SUN_kSunColour_9`); 56 records of four
/// floats follow it, through `D_004C6300`.
const COLOURS_BASE: u32 = 0x004c_5f90;
const COLOUR_COUNT: usize = 56;
/// The `tWorldPainterRegionType` slot (`D_004A4DF8`): a `0xff` byte and the `0xffffff` word.
const WORLD_PAINTER_REGION: u32 = 0x004a_4df8;

/// The debug screen's background manager inside the object (`+0x8c10`) and the screen vtable
/// word the destructor installs (`0x46d948`).
const SCREEN_BACKGROUNDS: u32 = 0x8c10;
const DEBUG_SCREEN_VTABLE: u32 = 0x0046_d948;

// A `cCTObject` / bound object: method table, type, and the line's two extra points.
const CT_VTABLE: u32 = 0x24;
const CT_TYPE: u32 = 0x28;
/// The two extra points of a line bound object.
const CT_LINE_POINT_0: u32 = 0x2c;
const CT_LINE_POINT_1: u32 = 0x38;
/// The object shape words: 0 ellipse, 1 box, 2 line.
const TYPE_ELLIPSE: u32 = 0;
const TYPE_BOX: u32 = 1;
const TYPE_LINE: u32 = 2;

/// The five `cCTObject` field accessor slots (byte offsets into the method table; the function
/// pointer is the slot word at `+4`), with the serializer read called on the accessed field.
const SLOT_POS: u32 = 0x08;
const SLOT_SCALE: u32 = 0x28;
const SLOT_HEADING: u32 = 0x10;
const SLOT_PITCH: u32 = 0x18;
const SLOT_ROLL: u32 = 0x20;
const SLOT_FN: u32 = 4;
const BOUND_FIELDS: [(u32, u32); 5] = [
    (SLOT_POS, READ_VEC3),
    (SLOT_SCALE, READ_VEC3),
    (SLOT_HEADING, READ_U32),
    (SLOT_PITCH, READ_U32),
    (SLOT_ROLL, READ_U32),
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A stored value: a fixed bit pattern or a `.lit4` constant at `gp - off`.
#[derive(Clone, Copy)]
enum Value {
    Bits(u32),
    Pool(i32),
}

use Value::{Bits, Pool};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

const ONE: Value = Bits(0x3f80_0000);
const HALF: Value = Bits(0x3f00_0000);
const ZERO: Value = Bits(0);

/// The 56 colour records, four words each (r, g, b, a), in address order.
const COLOURS: [[Value; 4]; COLOUR_COUNT] = [
    [ONE, ONE, ONE, HALF],
    [Pool(-0x5c34), ONE, ONE, ZERO],
    [Pool(-0x5c30), ONE, ONE, ZERO],
    [Pool(-0x5c2c), Pool(-0x5c0c), Pool(-0x5c08), Pool(-0x5c28)],
    [Pool(-0x5c24), Pool(-0x5c04), Pool(-0x5c00), ZERO],
    [Pool(-0x5c20), ONE, ONE, ZERO],
    [Pool(-0x5c1c), Pool(-0x5bfc), Pool(-0x5bf8), Pool(-0x5c18)],
    [Pool(-0x5c14), Pool(-0x5bf4), ONE, ONE],
    [Pool(-0x5c10), Pool(-0x5bf0), Pool(-0x5be0), ZERO],
    [Pool(-0x5bec), Pool(-0x5bdc), Pool(-0x5bd8), Pool(-0x5be8)],
    [ONE, ONE, ONE, ONE],
    [ONE, ZERO, ZERO, ZERO],
    [ONE, Pool(-0x5be4), Pool(-0x5bd4), Pool(-0x5be4)],
    [ONE, ONE, ONE, ONE],
    [ONE, ONE, ONE, ONE],
    [ONE, ZERO, ZERO, ZERO],
    [ONE, ZERO, ZERO, ZERO],
    [ONE, ONE, ONE, ONE],
    [ONE, HALF, ONE, HALF],
    [ONE, HALF, ONE, HALF],
    [ONE, HALF, ONE, HALF],
    [ONE, Pool(-0x5bc8), Pool(-0x5bc4), Pool(-0x5bd0)],
    [ONE, ONE, Pool(-0x5bc0), ZERO],
    [Pool(-0x5bcc), Pool(-0x5bbc), Pool(-0x5bb8), ZERO],
    [ONE, ONE, ONE, ONE],
    [ONE, ONE, Pool(-0x5bac), ZERO],
    [ONE, Pool(-0x5ba8), Pool(-0x5ba4), ZERO],
    [ONE, Pool(-0x5ba0), Pool(-0x5b9c), Pool(-0x5bb4)],
    [ONE, Pool(-0x5b88), Pool(-0x5b98), ONE],
    [ONE, Pool(-0x5b94), ONE, Pool(-0x5bb0)],
    [ONE, ONE, ONE, ONE],
    [ONE, ONE, ONE, ONE],
    [ONE, Pool(-0x5b90), Pool(-0x5b8c), ZERO],
    [ONE, ONE, ONE, ONE],
    [ONE, Pool(-0x5b74), ONE, ZERO],
    [ONE, ONE, ONE, ONE],
    [ONE, ONE, ZERO, ZERO],
    [Pool(-0x5b84), ZERO, ZERO, ZERO],
    [ONE, Pool(-0x5b70), Pool(-0x5b6c), Pool(-0x5b80)],
    [ONE, Pool(-0x5b68), ONE, Pool(-0x5b7c)],
    [ONE, ONE, Pool(-0x5b64), ZERO],
    [ONE, Pool(-0x5b60), ONE, Pool(-0x5b78)],
    [ONE, ONE, ONE, ONE],
    [ONE, Pool(-0x5b88), ONE, Pool(-0x5b88)],
    [ONE, ONE, ZERO, ZERO],
    [ONE, ONE, ZERO, ZERO],
    [ONE, ONE, ZERO, ZERO],
    [ONE, Pool(-0x5b54), ONE, Pool(-0x5b5c)],
    [ONE, ONE, Pool(-0x5b50), Pool(-0x5b58)],
    [ONE, ONE, Pool(-0x5b4c), ZERO],
    [ONE, Pool(-0x5b48), Pool(-0x5b44), ZERO],
    [ONE, Pool(-0x5b38), Pool(-0x5b34), ZERO],
    [ONE, Pool(-0x5b30), Pool(-0x5b2c), Pool(-0x5b40)],
    [ONE, Pool(-0x5b28), Pool(-0x5b24), Pool(-0x5b3c)],
    [ONE, ZERO, ONE, ZERO],
    [ONE, ONE, ZERO, ZERO],
];

fn value_bits(c: &mut Cpu, v: Value) -> u32 {
    match v {
        Bits(bits) => bits,
        Pool(off) => c.bus.read32(GP_BASE.wrapping_add(off as u32)),
    }
}

/// Write the 56 colour records and the `D_004A4DF8` word as the static initialiser does.
fn write_camera_consts(c: &mut Cpu) {
    for (i, colour) in COLOURS.iter().enumerate() {
        let base = COLOURS_BASE.wrapping_add(16 * i as u32);
        for (j, &v) in colour.iter().enumerate() {
            let bits = value_bits(c, v);
            wr32(c, base.wrapping_add(4 * j as u32), bits);
        }
    }
    c.sb(WORLD_PAINTER_REGION, 0xff);
    wr32(c, WORLD_PAINTER_REGION, 0xffff_ffff);
}

// --- Camera constants. -------------------------------------------------------------------------

/// `void CameraConsts_StaticInit_9798(int initialize, int priority)` (0x179798): one-time
/// construction of the camera colour records and the world-painter region record. Both
/// conditions compare the whole 64-bit argument registers: only `priority == 0xffff` and a
/// non-zero `initialize` do the writes.
pub fn camera_consts_static_init_9798(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != 0xffff || initialize == 0 {
        return;
    }
    write_camera_consts(c);
}

/// `void CameraConsts_GlobalCtor_9fa8(void)` (0x179fa8): run the constants' static initialiser
/// with `initialize = 1`, `priority = 0xffff`; leaves its callee's whole 64-bit `v0`.
pub fn camera_consts_global_ctor_9fa8(c: &mut Cpu) -> R<()> {
    call_camera_consts_static_init_9798(c, 1, 0xffff)?;
    Ok(())
}

// --- Debug menu destructor. --------------------------------------------------------------------

/// `void cDebugMenuScreen::~cDebugMenuScreen(this, flags)` (0x1dcd00): free the background set
/// at `this + 0x8c10` with flag 2, store the screen vtable word `0x46d948` at `this + 0`, and
/// with bit 0 of the flags set delete `this`. Returns the delete helper's whole 64-bit `v0`
/// when it is called, else the sign-extended vtable word.
pub fn debug_menu_v01(c: &mut Cpu, this: u32, flags: u32) -> R<u64> {
    crate::cameratriggerfactory_5::call_debug_menu_free_backgrounds(
        c,
        this.wrapping_add(SCREEN_BACKGROUNDS),
        2,
    )?;
    wr32(c, this, DEBUG_SCREEN_VTABLE);
    if flags & 1 == 0 {
        return Ok(sx(DEBUG_SCREEN_VTABLE));
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    Ok(c.g[V0][0])
}

// --- Bound-object readers. ---------------------------------------------------------------------

/// The five field reads shared by the ellipse, box and line bound-object readers: set the type
/// word, then for each method-table slot read the method table afresh, call the accessor with
/// the adjusted `this`, pass its result to the serializer read and sum the byte counts.
fn read_bound_fields(c: &mut Cpu, reader: u32, obj: u32, kind: u32) -> R<u32> {
    wr32(c, obj.wrapping_add(CT_TYPE), kind);
    let mut total = 0u32;
    for (i, &(slot, read)) in BOUND_FIELDS.iter().enumerate() {
        let vt = rd32(c, obj.wrapping_add(CT_VTABLE));
        let delta = c.lh(vt.wrapping_add(slot)) as u32;
        let method = rd32(c, vt.wrapping_add(slot).wrapping_add(SLOT_FN));
        let this = obj.wrapping_add(delta);
        let field = gcall(c, method, [this])?;
        let n = gcall(c, read, [reader, field])?;
        total = if i == 0 { n } else { total.wrapping_add(n) };
    }
    Ok(total)
}

/// `int get_cCTBoundObjEllipse(reader, obj)` (0x171a20): mark the object as an ellipse (type 0)
/// and read its five fields through the method-table accessors; returns the sum of the reads.
pub fn camera_ellipse_bound_obj_read(c: &mut Cpu, reader: u32, obj: u32) -> R<u32> {
    read_bound_fields(c, reader, obj, TYPE_ELLIPSE)
}

/// `int get_cCTBoundObjBox(reader, obj)` (0x171b10): mark the object as a box (type 1) and
/// read its five fields; returns the sum of the reads.
pub fn camera_box_bound_obj_read_2(c: &mut Cpu, reader: u32, obj: u32) -> R<u32> {
    read_bound_fields(c, reader, obj, TYPE_BOX)
}

/// `int get_cCTBoundObjLine(reader, obj)` (0x171c00): mark the object as a line (type 2), read
/// its five fields, then read the two line end points (`+0x2c`, `+0x38`); returns the sum.
pub fn camera_line_bound_obj_read(c: &mut Cpu, reader: u32, obj: u32) -> R<u32> {
    let mut total = read_bound_fields(c, reader, obj, TYPE_LINE)?;
    let p0 = gcall(c, READ_VEC3, [reader, obj.wrapping_add(CT_LINE_POINT_0)])?;
    total = total.wrapping_add(p0);
    let p1 = gcall(c, READ_VEC3, [reader, obj.wrapping_add(CT_LINE_POINT_1)])?;
    Ok(total.wrapping_add(p1))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_consts_static_init_9798(c: &mut Cpu) {
    adapt(c, e_camera_consts_static_init_9798)
}

fn e_camera_consts_static_init_9798(c: &mut Cpu, a: &Args) -> Done {
    camera_consts_static_init_9798(c, a.d(0), a.d(1));
    Ok(Out::VOID)
}

fn a_camera_consts_global_ctor_9fa8(c: &mut Cpu) {
    adapt(c, e_camera_consts_global_ctor_9fa8)
}

fn e_camera_consts_global_ctor_9fa8(c: &mut Cpu, _: &Args) -> Done {
    camera_consts_global_ctor_9fa8(c)?;
    Ok(Out::VOID)
}

fn a_debug_menu_v01(c: &mut Cpu) {
    adapt(c, e_debug_menu_v01)
}

fn e_debug_menu_v01(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(debug_menu_v01(c, a.w(0), a.w(1))?))
}

fn a_camera_ellipse_bound_obj_read(c: &mut Cpu) {
    adapt(c, e_camera_ellipse_bound_obj_read)
}

fn e_camera_ellipse_bound_obj_read(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_ellipse_bound_obj_read(c, a.w(0), a.w(1))?))
}

fn a_camera_box_bound_obj_read_2(c: &mut Cpu) {
    adapt(c, e_camera_box_bound_obj_read_2)
}

fn e_camera_box_bound_obj_read_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_box_bound_obj_read_2(c, a.w(0), a.w(1))?))
}

fn a_camera_line_bound_obj_read(c: &mut Cpu) {
    adapt(c, e_camera_line_bound_obj_read)
}

fn e_camera_line_bound_obj_read(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_line_bound_obj_read(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// CameraEllipseBoundObj_Read called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_ellipse_bound_obj_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00171a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_ellipse_bound_obj_read)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_ellipse_bound_obj_read(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraBoxBoundObj_Read called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_box_bound_obj_read_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00171b10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_box_bound_obj_read_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_box_bound_obj_read_2(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraLineBoundObj_Read called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_line_bound_obj_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00171c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_line_bound_obj_read)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_line_bound_obj_read(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraConsts_StaticInit_9798 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_consts_static_init_9798(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00179798;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_consts_static_init_9798)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        camera_consts_static_init_9798(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_9798,
        a_camera_consts_static_init_9798,
        "CameraConsts_StaticInit_9798",
    ),
    (
        0x0017_9fa8,
        a_camera_consts_global_ctor_9fa8,
        "CameraConsts_GlobalCtor_9fa8",
    ),
    (0x001d_cd00, a_debug_menu_v01, "DebugMenu_v01"),
    (
        0x0017_1a20,
        a_camera_ellipse_bound_obj_read,
        "CameraEllipseBoundObj_Read",
    ),
    (
        0x0017_1b10,
        a_camera_box_bound_obj_read_2,
        "CameraBoxBoundObj_Read",
    ),
    (
        0x0017_1c00,
        a_camera_line_bound_obj_read,
        "CameraLineBoundObj_Read",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 160;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_15`).
    const GATE: u32 = DATA + 0x4830;
    const MAGIC: u32 = 0x5e32_0014;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const OBJ: u32 = FIX + 0x1000;
    const VT: u32 = FIX + 0x2000;
    const READER: u32 = FIX + 0x3000;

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
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open this machine's
            /// gate.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_static_init s02 OVERRIDE_00179798 f_00179798__generated |c| {
            answer64(c, 0x1122_3344_5566_7788)
        };
        fake_backgrounds s02 OVERRIDE_0017ABE0 f_0017abe0__generated |c| answer(c, 0x1234);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer64(c, 0x8877_6655_4433_2211)
        };
        fake_read_vec3 s09 OVERRIDE_002D25A0 f_002d25a0__generated |c| answer(c, 12);
        fake_read_u32 s09 OVERRIDE_002D2510 f_002d2510__generated |c| {
            answer(c, 0x4000_0004)
        };
    }

    macro_rules! pair_v0 {
        ($typed:ident, $typed_fn:expr) => {
            fn $typed(c: &mut Cpu) {
                $typed_fn(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    pair_v0!(global_ctor_typed, a_camera_consts_global_ctor_9fa8);
    pair_v0!(debug_menu_typed, a_debug_menu_v01);
    pair_v0!(ellipse_typed, a_camera_ellipse_bound_obj_read);
    pair_v0!(box_typed, a_camera_box_bound_obj_read_2);
    pair_v0!(line_typed, a_camera_line_bound_obj_read);

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), this
    /// module's fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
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

    /// Both guards: `priority != 0xffff` (including a non-zero high word with low `0xffff`),
    /// `priority == 0xffff` with `initialize == 0`, and `initialize` non-zero only in its high
    /// word (which still runs the writes) cover all paths; the full path writes all 56 colour
    /// records and `D_004A4DF8`.
    #[test]
    fn camera_consts_static_init_9798_boundary() {
        run(
            a_camera_consts_static_init_9798,
            0x0017_9798,
            SEEDS,
            &|c, r, seed| {
                c.g[GP][0] = GAME_GP as u64;
                fill(c, r, GAME_GP - 0x5c34, 0x114 / 4);
                fill(c, r, COLOURS_BASE, 0x380 / 4);
                fill(c, r, WORLD_PAINTER_REGION, 1);
                match seed % 4 {
                    0 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 1;
                    }
                    1 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 0;
                    }
                    2 => {
                        c.g[A1][0] = (((r.next_u32() | 1) as u64) << 32) | 0xffff;
                        c.g[A0][0] = 1;
                    }
                    _ => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = ((r.next_u32() | 1) as u64) << 32;
                    }
                }
            },
        );
    }

    /// Straight-line: calls `CameraConsts_StaticInit_9798(1, 0xffff)` and keeps the callee's
    /// whole 64-bit `v0`.
    #[test]
    fn camera_consts_global_ctor_9fa8_boundary() {
        run(global_ctor_typed, 0x0017_9fa8, SEEDS, &|_, _, _| {});
    }

    /// Both flag branches: even flags free the background manager at `this + 0x8c10` with flag
    /// 2 and store vtable `0x46d948`; odd flags also call `operator delete(this)` and keep its
    /// whole 64-bit answer.
    #[test]
    fn debug_menu_v01_boundary() {
        run(debug_menu_typed, 0x001d_cd00, SEEDS, &|c, r, seed| {
            fill(c, r, OBJ, 0x10 / 4);
            let flags = if seed % 2 == 0 {
                r.next_u32() & !1
            } else {
                r.next_u32() | 1
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(flags);
        });
    }

    /// Five method-table fields, two vector reads then three word reads; the method-table
    /// pointer is reread before every accessor and deltas are zero, positive, negative and
    /// extreme.
    #[test]
    fn camera_ellipse_bound_obj_read_boundary() {
        run(ellipse_typed, 0x0017_1a20, SEEDS, &fixture_bound_reader);
    }

    /// Same straight-line field reads with type 1; the sum is the sign-extended low word.
    #[test]
    fn camera_box_bound_obj_read_boundary() {
        run(box_typed, 0x0017_1b10, SEEDS, &fixture_bound_reader);
    }

    /// The five field reads plus the two line end points (`+0x2c`, `+0x38`) through the vector
    /// reader, with type 2.
    #[test]
    fn camera_line_bound_obj_read_boundary() {
        run(line_typed, 0x0017_1c00, SEEDS, &fixture_bound_reader);
    }

    fn fixture_bound_reader(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const SLOTS: [u32; 5] = [SLOT_POS, SLOT_SCALE, SLOT_HEADING, SLOT_PITCH, SLOT_ROLL];
        const DELTAS: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x3ffc, i16::MIN, 0x100];
        fill(c, r, OBJ, 0x50 / 4);
        fill(c, r, VT, 0x40 / 4);
        fill(c, r, READER, 0x10 / 4);
        for (i, slot) in SLOTS.iter().enumerate() {
            let delta = DELTAS[(seed as usize / 2 + i) % DELTAS.len()];
            c.bus.write16(VT + slot, delta as u16);
            c.bus.write32(VT + slot + 4, FAKE + 0x10 * i as u32);
        }
        c.bus.write32(OBJ + CT_VTABLE, VT);
        c.bus.write32(OBJ + CT_TYPE, r.next_u32());
        c.g[A0][0] = sx(READER);
        c.g[A1][0] = sx(OBJ);
    }
}

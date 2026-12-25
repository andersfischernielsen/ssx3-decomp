//! `railmodifier_11` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-11`): the world-object constant initialiser, the DeadNode/Hide
//! constructors, the DynamicParticleModifier destructor, the ModObj modifier forwarders and the
//! IntersectInfo normal-vector helpers.
//!
//! Guest state stays in RAM at its original layout and is reached through the named offsets
//! below: the DeadNode/Hide vtable word at `+0xc`, the modifier-chain pointer at `+0x1c`, its
//! matrix pointer at `+0x4`, the `cAnimFrame` vtable at `+0x84` and the normal vector at
//! `+0x50..+0x5b`. Calls into code that is still register-level stay by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies' (same-unit calls
//! included).
//!
//! `WorldObjects_StaticInit` writes the 244 scalar words of the colour/light vector table
//! (`D_004FF740_v` .. `D_004FFAB0_v`, `CatmullRom_m`, `D_004FFB00_v`) and copies
//! `D_004FF7F0_v` into `D_004FFB10_v`. The literal-pool sources at `gp - 0x29c8 .. gp - 0x28b0`
//! stay GP-relative guest reads (the `.lit4` data is read-only in the image); the writes keep
//! their original order. `ProcessList_ctor` is called by address with `a0 = gp + 0x2898`
//! (`&gBucketMan`).
//!
//! `DeadNode_v01`/`Hide_dtor` forward their whole incoming `self` and delete flag (`a1`) to
//! `WorldObj_dtor`; `DynamicParticleModifier_v04` forwards both to `DynamicEmitter_dtor`;
//! `ModObj_GetUVScrollMatrix` forwards the whole incoming matrix pointer (`a1`) to
//! `UVScrollModifier_GetMatrix`; `IntersectInfo_ctor_4` forwards the whole incoming `self` to
//! `IntersectInfo_Clear` and returns it. `ModObj_CallTransformV16` calls vtable slot `+0x80`
//! with the adjusted `this`; the slot function pointer is read after the delta, as before.
//! `IntersectInfo_GetNegNormal` negates the three normal components with the `neg.s` bit
//! operation and writes them as one quadword.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU/VU0
//! register leftovers (including the constants `WorldObjects_StaticInit` leaves in `f12`/`f13`
//! before its call, and the quadword `IntersectInfo_GetNegNormal` leaves in `v0`), and stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_intersect::mod_state::{block_of, transform_of, uv_scroll_of};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `ProcessList_ctor(self)` (0x3549d0), the `gBucketMan` list constructor.
const PROCESS_LIST_CTOR: u32 = 0x0035_49d0;
/// `WorldObj_dtor(self, flags)` (0x34fbf0).
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;
/// `DynamicEmitter_dtor(self, flags)` (0x370c08).
const DYNAMIC_EMITTER_DTOR: u32 = 0x0037_0c08;
/// `UVScrollModifier_GetMatrix(self, m)` (0x35fc20).
const UV_SCROLL_GET_MATRIX: u32 = 0x0035_fc20;
/// `IntersectInfo_Clear(self)` (0x3513d0).
const INTERSECT_INFO_CLEAR: u32 = 0x0035_13d0;
/// `ModifierBlock_FreeTransform` (0x3530d0).
const FREE_TRANSFORM: u32 = 0x0035_30d0;
/// `ModifierBlock_FreeUVScroll` (0x353118).
const FREE_UV_SCROLL: u32 = 0x0035_3118;
/// `ModifierBlock_FreeTexFlip` (0x353150).
const FREE_TEX_FLIP: u32 = 0x0035_3150;
/// `ModifierBlock_FreeBoost` (0x353188).
const FREE_BOOST: u32 = 0x0035_3188;
/// `ModifierBlock_FreeParticles` (0x3531d0).
const FREE_PARTICLES: u32 = 0x0035_31d0;
/// `ModifierBlock_ResetParticles` (0x353228).
const RESET_PARTICLES: u32 = 0x0035_3228;
/// `ModifierBlock_RemoveDeadParticles` (0x353278).
const REMOVE_DEAD_PARTICLES: u32 = 0x0035_3278;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Object vtable word (`+0xc`).
const VTABLE_FIELD: u32 = 0x0c;
/// `cAnimFrame` vtable word (`+0x84`).
const ANIM_VTABLE_FIELD: u32 = 0x84;
/// Normal vector components on the intersect record.
const NORMAL_X: u32 = 0x50;
const NORMAL_Y: u32 = 0x54;
const NORMAL_Z: u32 = 0x58;

/// Vtable words installed by the DeadNode and Hide constructors.
const DEAD_NODE_VTABLE: u32 = 0x0049_1b00;
const HIDE_VTABLE: u32 = 0x0049_1800;
/// The `cAnimFrame` vtable installed by `IntersectInfo_ctor_4`.
const ANIMFRAME_VTABLE: u32 = 0x0049_0af0;

/// `gp + 0x2898` is `&gBucketMan`, the list cleared by `ProcessList_ctor`.
const GP_BUCKET_MAN: u32 = 0x2898;

/// Vector lane offsets in the static-init constant tables.
const VEC_X: u32 = 0x00;
const VEC_Y: u32 = 0x04;
const VEC_Z: u32 = 0x08;
const VEC_W: u32 = 0x0c;

/// `CatmullRom_m`, the 4x4 basis matrix written by `WorldObjects_StaticInit`.
const CATMULL_ROM_M: u32 = 0x004f_fac0;
/// `D_004FFB00_v`, the final colour vector.
const D_004FFB00_V: u32 = 0x004f_fb00;
/// `D_004FFB10_v`, the copy of `D_004FF7F0_v`.
const D_004FFB10_V: u32 = 0x004f_fb10;

// Each `sV4_FE10` colour/light vector `D_004FF740_v` .. `D_004FFAB0_v`.
const D_004FF740_V: u32 = 0x004f_f740;
const D_004FF750_V: u32 = 0x004f_f750;
const D_004FF760_V: u32 = 0x004f_f760;
const D_004FF770_V: u32 = 0x004f_f770;
const D_004FF780_V: u32 = 0x004f_f780;
const D_004FF790_V: u32 = 0x004f_f790;
const D_004FF7A0_V: u32 = 0x004f_f7a0;
const D_004FF7B0_V: u32 = 0x004f_f7b0;
const D_004FF7C0_V: u32 = 0x004f_f7c0;
const D_004FF7D0_V: u32 = 0x004f_f7d0;
const D_004FF7E0_V: u32 = 0x004f_f7e0;
const D_004FF7F0_V: u32 = 0x004f_f7f0;
const D_004FF800_V: u32 = 0x004f_f800;
const D_004FF810_V: u32 = 0x004f_f810;
const D_004FF820_V: u32 = 0x004f_f820;
const D_004FF830_V: u32 = 0x004f_f830;
const D_004FF840_V: u32 = 0x004f_f840;
const D_004FF850_V: u32 = 0x004f_f850;
const D_004FF860_V: u32 = 0x004f_f860;
const D_004FF870_V: u32 = 0x004f_f870;
const D_004FF880_V: u32 = 0x004f_f880;
const D_004FF890_V: u32 = 0x004f_f890;
const D_004FF8A0_V: u32 = 0x004f_f8a0;
const D_004FF8B0_V: u32 = 0x004f_f8b0;
const D_004FF8C0_V: u32 = 0x004f_f8c0;
const D_004FF8D0_V: u32 = 0x004f_f8d0;
const D_004FF8E0_V: u32 = 0x004f_f8e0;
const D_004FF8F0_V: u32 = 0x004f_f8f0;
const D_004FF900_V: u32 = 0x004f_f900;
const D_004FF910_V: u32 = 0x004f_f910;
const D_004FF920_V: u32 = 0x004f_f920;
const D_004FF930_V: u32 = 0x004f_f930;
const D_004FF940_V: u32 = 0x004f_f940;
const D_004FF950_V: u32 = 0x004f_f950;
const D_004FF960_V: u32 = 0x004f_f960;
const D_004FF970_V: u32 = 0x004f_f970;
const D_004FF980_V: u32 = 0x004f_f980;
const D_004FF990_V: u32 = 0x004f_f990;
const D_004FF9A0_V: u32 = 0x004f_f9a0;
const D_004FF9B0_V: u32 = 0x004f_f9b0;
const D_004FF9C0_V: u32 = 0x004f_f9c0;
const D_004FF9D0_V: u32 = 0x004f_f9d0;
const D_004FF9E0_V: u32 = 0x004f_f9e0;
const D_004FF9F0_V: u32 = 0x004f_f9f0;
const D_004FFA00_V: u32 = 0x004f_fa00;
const D_004FFA10_V: u32 = 0x004f_fa10;
const D_004FFA20_V: u32 = 0x004f_fa20;
const D_004FFA30_V: u32 = 0x004f_fa30;
const D_004FFA40_V: u32 = 0x004f_fa40;
const D_004FFA50_V: u32 = 0x004f_fa50;
const D_004FFA60_V: u32 = 0x004f_fa60;
const D_004FFA70_V: u32 = 0x004f_fa70;
const D_004FFA80_V: u32 = 0x004f_fa80;
const D_004FFA90_V: u32 = 0x004f_fa90;
const D_004FFAA0_V: u32 = 0x004f_faa0;
const D_004FFAB0_V: u32 = 0x004f_fab0;

/// One word written by `WorldObjects_StaticInit`, in the generated body's order.
#[derive(Clone, Copy)]
enum WorldSource {
    /// An immediate float/word bit pattern.
    Const(u32),
    /// A read-only literal at `gp - offset`.
    GpLit(u32),
    /// A word read back from the initialised table.
    Read(u32),
}

use WorldSource::{Const, GpLit, Read};

/// The straight-line stores of `WorldObjects_StaticInit` (`D_004FF740_v` .. `D_004FFB00_v`).
const WORLD_STORES: &[(u32, WorldSource)] = &[
    (D_004FF750_V + VEC_X, GpLit(0x29c8)),
    (D_004FF760_V + VEC_X, GpLit(0x29c4)),
    (D_004FF770_V + VEC_X, GpLit(0x29c0)),
    (D_004FF770_V + VEC_W, GpLit(0x29bc)),
    (D_004FF780_V + VEC_X, GpLit(0x29b8)),
    (D_004FF790_V + VEC_X, GpLit(0x29b4)),
    (D_004FF7A0_V + VEC_X, GpLit(0x29b0)),
    (D_004FF7A0_V + VEC_W, GpLit(0x29ac)),
    (D_004FF7B0_V + VEC_X, GpLit(0x29a8)),
    (D_004FF7C0_V + VEC_X, GpLit(0x29a4)),
    (D_004FF740_V + VEC_X, Const(0x3f800000)),
    (D_004FF740_V + VEC_W, Const(0x3f000000)),
    (D_004FF760_V + VEC_W, Const(0x00000000)),
    (D_004FF770_V + VEC_Y, GpLit(0x29a0)),
    (D_004FF770_V + VEC_Z, GpLit(0x299c)),
    (D_004FF780_V + VEC_Y, GpLit(0x2998)),
    (D_004FF780_V + VEC_Z, GpLit(0x2994)),
    (D_004FF780_V + VEC_W, Const(0x00000000)),
    (D_004FF790_V + VEC_W, Const(0x00000000)),
    (D_004FF7A0_V + VEC_Y, GpLit(0x2990)),
    (D_004FF7A0_V + VEC_Z, GpLit(0x298c)),
    (D_004FF7B0_V + VEC_W, Const(0x3f800000)),
    (D_004FF7B0_V + VEC_Y, GpLit(0x2988)),
    (D_004FF740_V + VEC_Y, Const(0x3f800000)),
    (D_004FF740_V + VEC_Z, Const(0x3f800000)),
    (D_004FF750_V + VEC_Y, Const(0x3f800000)),
    (D_004FF750_V + VEC_Z, Const(0x3f800000)),
    (D_004FF750_V + VEC_W, Const(0x00000000)),
    (D_004FF760_V + VEC_Y, Const(0x3f800000)),
    (D_004FF760_V + VEC_Z, Const(0x3f800000)),
    (D_004FF790_V + VEC_Y, Const(0x3f800000)),
    (D_004FF790_V + VEC_Z, Const(0x3f800000)),
    (D_004FF7B0_V + VEC_Z, Const(0x3f800000)),
    (D_004FF7C0_V + VEC_Y, GpLit(0x2984)),
    (D_004FF7D0_V + VEC_X, GpLit(0x2980)),
    (D_004FF7D0_V + VEC_W, GpLit(0x297c)),
    (D_004FF800_V + VEC_W, GpLit(0x2978)),
    (D_004FF7C0_V + VEC_Z, GpLit(0x2974)),
    (D_004FF7C0_V + VEC_W, Const(0x00000000)),
    (D_004FF7D0_V + VEC_Y, GpLit(0x2970)),
    (D_004FF7D0_V + VEC_Z, GpLit(0x296c)),
    (D_004FF7E0_V + VEC_X, Const(0x3f800000)),
    (D_004FF7E0_V + VEC_W, Const(0x3f800000)),
    (D_004FF7F0_V + VEC_W, Const(0x00000000)),
    (D_004FF800_V + VEC_X, Const(0x3f800000)),
    (D_004FF800_V + VEC_Z, GpLit(0x2968)),
    (D_004FF810_V + VEC_X, Const(0x3f800000)),
    (D_004FF810_V + VEC_W, Const(0x3f800000)),
    (D_004FF820_V + VEC_X, Const(0x3f800000)),
    (D_004FF820_V + VEC_W, Const(0x3f800000)),
    (D_004FF830_V + VEC_X, Const(0x3f800000)),
    (D_004FF830_V + VEC_W, Const(0x00000000)),
    (D_004FF840_V + VEC_X, Const(0x3f800000)),
    (D_004FF7E0_V + VEC_Y, Const(0x3f800000)),
    (D_004FF7E0_V + VEC_Z, Const(0x3f800000)),
    (D_004FF7F0_V + VEC_X, Const(0x3f800000)),
    (D_004FF7F0_V + VEC_Y, Const(0x00000000)),
    (D_004FF7F0_V + VEC_Z, Const(0x00000000)),
    (D_004FF800_V + VEC_Y, GpLit(0x2978)),
    (D_004FF810_V + VEC_Y, Const(0x3f800000)),
    (D_004FF810_V + VEC_Z, Const(0x3f800000)),
    (D_004FF820_V + VEC_Y, Const(0x3f800000)),
    (D_004FF820_V + VEC_Z, Const(0x3f800000)),
    (D_004FF830_V + VEC_Y, Const(0x00000000)),
    (D_004FF830_V + VEC_Z, Const(0x00000000)),
    (D_004FF840_V + VEC_Y, Const(0x00000000)),
    (D_004FF840_V + VEC_Z, Const(0x00000000)),
    (D_004FF840_V + VEC_W, Const(0x00000000)),
    (D_004FF890_V + VEC_W, GpLit(0x2964)),
    (D_004FF8B0_V + VEC_X, GpLit(0x2960)),
    (D_004FF850_V + VEC_X, Const(0x3f800000)),
    (D_004FF850_V + VEC_W, Const(0x3f800000)),
    (D_004FF860_V + VEC_X, Const(0x3f800000)),
    (D_004FF860_V + VEC_W, Const(0x3f000000)),
    (D_004FF870_V + VEC_X, Const(0x3f800000)),
    (D_004FF870_V + VEC_W, Const(0x3f000000)),
    (D_004FF880_V + VEC_X, Const(0x3f800000)),
    (D_004FF880_V + VEC_W, Const(0x3f000000)),
    (D_004FF890_V + VEC_X, Const(0x3f800000)),
    (D_004FF890_V + VEC_Y, GpLit(0x295c)),
    (D_004FF890_V + VEC_Z, GpLit(0x2958)),
    (D_004FF8A0_V + VEC_X, Const(0x3f800000)),
    (D_004FF8A0_V + VEC_Z, GpLit(0x2954)),
    (D_004FF8A0_V + VEC_W, Const(0x00000000)),
    (D_004FF8B0_V + VEC_Y, GpLit(0x2950)),
    (D_004FF8B0_V + VEC_Z, GpLit(0x294c)),
    (D_004FF8B0_V + VEC_W, Const(0x00000000)),
    (D_004FF8C0_V + VEC_X, Const(0x3f800000)),
    (D_004FF8C0_V + VEC_W, Const(0x3f800000)),
    (D_004FF8D0_V + VEC_X, Const(0x3f800000)),
    (D_004FF850_V + VEC_Y, Const(0x3f800000)),
    (D_004FF850_V + VEC_Z, Const(0x3f800000)),
    (D_004FF860_V + VEC_Y, Const(0x3f000000)),
    (D_004FF860_V + VEC_Z, Const(0x3f800000)),
    (D_004FF870_V + VEC_Y, Const(0x3f000000)),
    (D_004FF870_V + VEC_Z, Const(0x3f800000)),
    (D_004FF880_V + VEC_Y, Const(0x3f000000)),
    (D_004FF880_V + VEC_Z, Const(0x3f800000)),
    (D_004FF8A0_V + VEC_Y, Const(0x3f800000)),
    (D_004FF8C0_V + VEC_Y, Const(0x3f800000)),
    (D_004FF8C0_V + VEC_Z, Const(0x3f800000)),
    (D_004FF8D0_V + VEC_Y, Const(0x3f800000)),
    (D_004FF8F0_V + VEC_W, GpLit(0x2948)),
    (D_004FF910_V + VEC_W, GpLit(0x2944)),
    (D_004FF8D0_V + VEC_Z, GpLit(0x2940)),
    (D_004FF8D0_V + VEC_W, Const(0x00000000)),
    (D_004FF8E0_V + VEC_X, Const(0x3f800000)),
    (D_004FF8E0_V + VEC_Y, GpLit(0x293c)),
    (D_004FF8E0_V + VEC_Z, GpLit(0x2938)),
    (D_004FF8E0_V + VEC_W, Const(0x00000000)),
    (D_004FF8F0_V + VEC_X, Const(0x3f800000)),
    (D_004FF8F0_V + VEC_Y, GpLit(0x2934)),
    (D_004FF8F0_V + VEC_Z, GpLit(0x2930)),
    (D_004FF900_V + VEC_X, Const(0x3f800000)),
    (D_004FF900_V + VEC_Z, GpLit(0x292c)),
    (D_004FF900_V + VEC_W, Const(0x3f800000)),
    (D_004FF910_V + VEC_X, Const(0x3f800000)),
    (D_004FF910_V + VEC_Y, GpLit(0x2928)),
    (D_004FF920_V + VEC_X, Const(0x3f800000)),
    (D_004FF920_V + VEC_W, Const(0x3f800000)),
    (D_004FF930_V + VEC_X, Const(0x3f800000)),
    (D_004FF930_V + VEC_W, Const(0x3f800000)),
    (D_004FF940_V + VEC_X, Const(0x3f800000)),
    (D_004FF940_V + VEC_Z, GpLit(0x2920)),
    (D_004FF940_V + VEC_Y, GpLit(0x2924)),
    (D_004FF940_V + VEC_W, Const(0x00000000)),
    (D_004FF950_V + VEC_X, Const(0x3f800000)),
    (D_004FF900_V + VEC_Y, GpLit(0x291c)),
    (D_004FF910_V + VEC_Z, Const(0x3f800000)),
    (D_004FF920_V + VEC_Y, Const(0x3f800000)),
    (D_004FF920_V + VEC_Z, Const(0x3f800000)),
    (D_004FF930_V + VEC_Y, Const(0x3f800000)),
    (D_004FF930_V + VEC_Z, Const(0x3f800000)),
    (D_004FF950_V + VEC_Y, Const(0x3f800000)),
    (D_004FF950_V + VEC_Z, Const(0x3f800000)),
    (D_004FF950_V + VEC_W, Const(0x3f800000)),
    (D_004FF990_V + VEC_X, GpLit(0x2918)),
    (D_004FF9A0_V + VEC_W, GpLit(0x2914)),
    (D_004FF9B0_V + VEC_W, GpLit(0x2910)),
    (D_004FF9D0_V + VEC_W, GpLit(0x290c)),
    (D_004FF960_V + VEC_X, Const(0x3f800000)),
    (D_004FF960_V + VEC_Y, GpLit(0x2908)),
    (D_004FF960_V + VEC_W, Const(0x00000000)),
    (D_004FF970_V + VEC_X, Const(0x3f800000)),
    (D_004FF970_V + VEC_W, Const(0x3f800000)),
    (D_004FF980_V + VEC_X, Const(0x3f800000)),
    (D_004FF980_V + VEC_W, Const(0x00000000)),
    (D_004FF990_V + VEC_W, Const(0x00000000)),
    (D_004FF9A0_V + VEC_X, Const(0x3f800000)),
    (D_004FF9A0_V + VEC_Y, GpLit(0x2904)),
    (D_004FF9A0_V + VEC_Z, GpLit(0x2900)),
    (D_004FF9B0_V + VEC_X, Const(0x3f800000)),
    (D_004FF9B0_V + VEC_Y, GpLit(0x28fc)),
    (D_004FF9C0_V + VEC_X, Const(0x3f800000)),
    (D_004FF9C0_V + VEC_Z, GpLit(0x28f8)),
    (D_004FF9C0_V + VEC_W, Const(0x00000000)),
    (D_004FF9D0_V + VEC_X, Const(0x3f800000)),
    (D_004FF9D0_V + VEC_Y, GpLit(0x28f4)),
    (D_004FF9E0_V + VEC_X, Const(0x3f800000)),
    (D_004FF960_V + VEC_Z, Const(0x3f800000)),
    (D_004FF970_V + VEC_Y, Const(0x3f800000)),
    (D_004FF970_V + VEC_Z, Const(0x3f800000)),
    (D_004FF980_V + VEC_Y, Const(0x3f800000)),
    (D_004FF980_V + VEC_Z, Const(0x00000000)),
    (D_004FF990_V + VEC_Y, Const(0x00000000)),
    (D_004FF990_V + VEC_Z, Const(0x00000000)),
    (D_004FF9B0_V + VEC_Z, Const(0x3f800000)),
    (D_004FF9C0_V + VEC_Y, Const(0x3f800000)),
    (D_004FF9D0_V + VEC_Z, Const(0x3f800000)),
    (D_004FF9E0_V + VEC_Y, Const(0x3f800000)),
    (D_004FF9F0_V + VEC_W, GpLit(0x291c)),
    (D_004FFA30_V + VEC_W, GpLit(0x28f0)),
    (D_004FFA40_V + VEC_W, GpLit(0x28ec)),
    (D_004FF9E0_V + VEC_W, Const(0x3f800000)),
    (D_004FF9F0_V + VEC_X, Const(0x3f800000)),
    (D_004FFA00_V + VEC_X, Const(0x3f800000)),
    (D_004FFA00_V + VEC_W, Const(0x00000000)),
    (D_004FFA10_V + VEC_X, Const(0x3f800000)),
    (D_004FFA10_V + VEC_W, Const(0x00000000)),
    (D_004FFA20_V + VEC_X, Const(0x3f800000)),
    (D_004FFA20_V + VEC_W, Const(0x00000000)),
    (D_004FFA30_V + VEC_X, Const(0x3f800000)),
    (D_004FFA30_V + VEC_Y, GpLit(0x28e8)),
    (D_004FFA40_V + VEC_X, Const(0x3f800000)),
    (D_004FFA40_V + VEC_Z, GpLit(0x28e4)),
    (D_004FFA50_V + VEC_X, Const(0x3f800000)),
    (D_004FFA50_V + VEC_Z, GpLit(0x28e0)),
    (D_004FFA50_V + VEC_W, Const(0x00000000)),
    (D_004FFA60_V + VEC_X, Const(0x3f800000)),
    (D_004FFA60_V + VEC_Y, GpLit(0x28dc)),
    (D_004FFA60_V + VEC_Z, GpLit(0x28d8)),
    (D_004FF9E0_V + VEC_Z, Const(0x3f800000)),
    (D_004FF9F0_V + VEC_Y, GpLit(0x291c)),
    (D_004FF9F0_V + VEC_Z, Const(0x3f800000)),
    (D_004FFA00_V + VEC_Y, Const(0x3f800000)),
    (D_004FFA00_V + VEC_Z, Const(0x00000000)),
    (D_004FFA10_V + VEC_Y, Const(0x3f800000)),
    (D_004FFA10_V + VEC_Z, Const(0x00000000)),
    (D_004FFA20_V + VEC_Y, Const(0x3f800000)),
    (D_004FFA20_V + VEC_Z, Const(0x00000000)),
    (D_004FFA30_V + VEC_Z, Const(0x3f800000)),
    (D_004FFA40_V + VEC_Y, Const(0x3f800000)),
    (D_004FFA50_V + VEC_Y, Const(0x3f800000)),
    (D_004FFA60_V + VEC_W, Const(0x00000000)),
    (D_004FFA80_V + VEC_W, GpLit(0x28d4)),
    (D_004FFA90_V + VEC_W, GpLit(0x28d0)),
    (D_004FFA70_V + VEC_X, Const(0x3f800000)),
    (D_004FFA70_V + VEC_Y, GpLit(0x28cc)),
    (D_004FFA70_V + VEC_Z, GpLit(0x28c8)),
    (D_004FFA70_V + VEC_W, Const(0x00000000)),
    (D_004FFA80_V + VEC_X, Const(0x3f800000)),
    (D_004FFA80_V + VEC_Y, GpLit(0x28c4)),
    (D_004FFA80_V + VEC_Z, GpLit(0x28c0)),
    (D_004FFA90_V + VEC_X, Const(0x3f800000)),
    (D_004FFA90_V + VEC_Y, GpLit(0x28bc)),
    (D_004FFA90_V + VEC_Z, GpLit(0x28b8)),
    (D_004FFAA0_V + VEC_X, Const(0x3f800000)),
    (D_004FFAA0_V + VEC_W, Const(0x00000000)),
    (D_004FFAB0_V + VEC_X, Const(0x3f800000)),
    (D_004FFAB0_V + VEC_W, Const(0x00000000)),
    (CATMULL_ROM_M, Const(0xbf000000)),
    (CATMULL_ROM_M + 0x10, Const(0x3fc00000)),
    (CATMULL_ROM_M + 0x20, Const(0xbfc00000)),
    (CATMULL_ROM_M + 0x14, Const(0xc0200000)),
    (CATMULL_ROM_M + 0x24, Const(0x40000000)),
    (CATMULL_ROM_M + 0x08, Const(0xbf000000)),
    (D_004FFAA0_V + VEC_Y, Const(0x00000000)),
    (D_004FFAA0_V + VEC_Z, Const(0x3f800000)),
    (D_004FFAB0_V + VEC_Y, Const(0x3f800000)),
    (D_004FFAB0_V + VEC_Z, Const(0x00000000)),
    (CATMULL_ROM_M + 0x30, Const(0x3f000000)),
    (CATMULL_ROM_M + 0x04, Const(0x3f800000)),
    (CATMULL_ROM_M + 0x34, Const(0xbf000000)),
    (CATMULL_ROM_M + 0x18, Read(D_004FF750_V + VEC_W)),
    (CATMULL_ROM_M + 0x28, Const(0x3f000000)),
    (CATMULL_ROM_M + 0x38, Read(D_004FF750_V + VEC_W)),
    (CATMULL_ROM_M + 0x0C, Read(D_004FF750_V + VEC_W)),
    (CATMULL_ROM_M + 0x3C, Read(D_004FF750_V + VEC_W)),
    (D_004FFB00_V + VEC_X, Const(0x3f800000)),
    (D_004FFB00_V + VEC_W, Const(0x3f000000)),
    (D_004FFB00_V + VEC_Y, GpLit(0x28b4)),
    (D_004FFB00_V + VEC_Z, GpLit(0x28b0)),
    (CATMULL_ROM_M + 0x1C, Const(0x3f800000)),
    (CATMULL_ROM_M + 0x2C, Read(D_004FF750_V + VEC_W)),
];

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

// --- WorldObjects_StaticInit (0x35fe10). -------------------------------------------------------

/// `void WorldObjects_StaticInit(int initialize, int priority)` (0x35fe10): when `priority` is
/// exactly `0xffff` and `initialize` is non-zero, fill the world-object constant vectors and
/// Catmull-Rom basis, copy `D_004FF7F0_v` into `D_004FFB10_v`, and initialise `gBucketMan`
/// through `ProcessList_ctor(gp + 0x2898)`. Returns the call's whole `v0`, or `0xffff` when
/// skipped.
pub fn world_objects_static_init(c: &mut Cpu, initialize_full: u64, priority_full: u64) -> R<u64> {
    if priority_full != 0xffff || initialize_full == 0 {
        return Ok(0xffff);
    }
    let gp = c.g[GP][0] as u32;
    for &(at, source) in WORLD_STORES {
        let bits = match source {
            Const(bits) => bits,
            GpLit(offset) => c.lw(gp.wrapping_sub(offset)) as u32,
            Read(addr) => rd32(c, addr),
        };
        c.sw(at, bits as u64);
    }
    let lo = c.ld(D_004FF7F0_V);
    let hi = c.ld(D_004FF7F0_V + 8);
    c.sd(D_004FFB10_V, lo);
    c.sd(D_004FFB10_V + 8, hi);
    let bucket_man = sx(gp.wrapping_add(GP_BUCKET_MAN));
    call_full(c, PROCESS_LIST_CTOR, [bucket_man, 0, 0, 0, 0, 0, 0, 0])
}

// --- DeadNode_v01 (0x360a28). ------------------------------------------------------------------

/// `void DeadNode_v01(void* self, u64 flags)` (0x360a28): install the DeadNode vtable at
/// `self+0xc`, then run `WorldObj_dtor` with the whole incoming `self` and `flags` lanes.
pub fn dead_node_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(VTABLE_FIELD), DEAD_NODE_VTABLE as u64);
    call_full(c, WORLD_OBJ_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Hide_dtor (0x360a70). ---------------------------------------------------------------------

/// `void Hide_dtor(void* self, u64 flags)` (0x360a70): install the Hide vtable at `self+0xc`,
/// then run `WorldObj_dtor` with the whole incoming `self` and `flags` lanes.
pub fn hide_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(VTABLE_FIELD), HIDE_VTABLE as u64);
    call_full(c, WORLD_OBJ_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- DynamicParticleModifier_v04 (0x360c78). ---------------------------------------------------

/// `void DynamicParticleModifier_v04(void* self, u64 flags)` (0x360c78): the deleting-destructor
/// step, `DynamicEmitter_dtor` with the whole incoming `self` and `flags` lanes.
pub fn dynamic_particle_modifier_v04(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    call_full(
        c,
        DYNAMIC_EMITTER_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModObj_CallTransformV16 (0x360de8). -------------------------------------------------------

/// `int ModObj_CallTransformV16(void* self)` (0x360de8): when `self->+0x1c`, its first word and
/// that object's vtable are non-zero, read slot `+0x80` (`delta`, then function pointer), call
/// it with `this = obj + delta`, and return the callee's whole `v0`; otherwise return 0.
pub fn mod_obj_call_transform_v16(c: &mut Cpu, this: u32) -> R<u64> {
    let holder = block_of(c, this);
    if holder == 0 {
        return Ok(0);
    }
    let obj = transform_of(c, holder as u32);
    if obj == 0 {
        return Ok(0);
    }
    let vt = c.lw(obj as u32) as u32;
    let slot = VSlot::read(c, vt as u64, 0x80);
    call_full(c, slot.func as u32, [slot.this(obj), 0, 0, 0, 0, 0, 0, 0])
}

// --- ModObj_GetUVScrollMatrix (0x360ed0). -----------------------------------------------------

/// `float* ModObj_GetUVScrollMatrix(void* self, u64 matrix)` (0x360ed0): when `self->+0x1c` is
/// set and its `+0x4` word is non-zero, forward `(scroll_object, matrix)` to `UVScrollModifier_GetMatrix`; otherwise
/// return 0.
pub fn mod_obj_get_uv_scroll_matrix(c: &mut Cpu, this: u32, matrix_full: u64) -> R<u64> {
    let holder = block_of(c, this);
    if holder == 0 {
        return Ok(0);
    }
    let scroll = uv_scroll_of(c, holder as u32);
    if scroll == 0 {
        return Ok(0);
    }
    call_full(
        c,
        UV_SCROLL_GET_MATRIX,
        [scroll, matrix_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- ModObj_Free* helpers (0x360f20 .. 0x361010). ---------------------------------------------

/// The shared shape of the `ModObj_Free*` helpers: when `self->+0x1c` is non-zero, call the
/// child destructor with the sign-extended child pointer in `a0`.
fn free_child(c: &mut Cpu, this: u32, destructor: u32) -> R<()> {
    let child = block_of(c, this);
    if child != 0 {
        call_full(c, destructor, [child, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void ModObj_FreeTransformModifier(void* self)` (0x360f20).
pub fn mod_obj_free_transform_modifier(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, FREE_TRANSFORM)
}

/// `void ModObj_FreeUVScrollModifier(void* self)` (0x360f48).
pub fn mod_obj_free_uv_scroll_modifier(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, FREE_UV_SCROLL)
}

/// `void ModObj_FreeTexFlipModifier(void* self)` (0x360f70).
pub fn mod_obj_free_tex_flip_modifier(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, FREE_TEX_FLIP)
}

/// `void ModObj_FreeBoostModifier(void* self)` (0x360f98).
pub fn mod_obj_free_boost_modifier(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, FREE_BOOST)
}

/// `void ModObj_RemoveDeadParticles(void* self)` (0x360fc0).
pub fn mod_obj_remove_dead_particles(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, REMOVE_DEAD_PARTICLES)
}

/// `void ModObj_FreeParticles(void* self)` (0x360fe8).
pub fn mod_obj_free_particles(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, FREE_PARTICLES)
}

/// `void ModObj_ResetParticles(void* self)` (0x361010).
pub fn mod_obj_reset_particles(c: &mut Cpu, this: u32) -> R<()> {
    free_child(c, this, RESET_PARTICLES)
}

// --- IntersectInfo_ctor_4 (0x3611a0). ----------------------------------------------------------

/// `void* IntersectInfo_ctor_4(void* self)` (0x3611a0): store the `cAnimFrame` vtable at
/// `self+0x84`, call `IntersectInfo_Clear` with the whole incoming `self`, and return it whole.
pub fn intersect_info_ctor_4(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(ANIM_VTABLE_FIELD),
        ANIMFRAME_VTABLE as u64,
    );
    call_full(c, INTERSECT_INFO_CLEAR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- IntersectInfo_GetNegNormal (0x361208). ----------------------------------------------------

/// `void IntersectInfo_GetNegNormal(void* self, Quad* out)` (0x361208): write
/// `(-self[+0x50], -self[+0x54], -self[+0x58], 0.0f)` to `out` as one quadword.
pub fn intersect_info_get_neg_normal(c: &mut Cpu, this: u32, out: u32) {
    let z = rd32(c, this.wrapping_add(NORMAL_Z));
    let x = rd32(c, this.wrapping_add(NORMAL_X));
    let y = rd32(c, this.wrapping_add(NORMAL_Y));
    let nx = (-FpuF32(x)).0;
    let ny = (-FpuF32(y)).0;
    let nz = (-FpuF32(z)).0;
    let q = nx as u128 | (ny as u128) << 32 | (nz as u128) << 64;
    c.bus.write128(out, q);
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_world_objects_static_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_objects_static_init(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_dead_node_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_node_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_hide_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = hide_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_dynamic_particle_modifier_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_particle_modifier_v04(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_call_transform_v16(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_call_transform_v16(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_mod_obj_get_uv_scroll_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_get_uv_scroll_matrix(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_mod_obj_free_transform_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_free_transform_modifier(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_free_uv_scroll_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_free_uv_scroll_modifier(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_free_tex_flip_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_free_tex_flip_modifier(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_free_boost_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_free_boost_modifier(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_remove_dead_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_remove_dead_particles(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_free_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_free_particles(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_reset_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_reset_particles(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_intersect_info_ctor_4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_ctor_4(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_intersect_info_get_neg_normal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    intersect_info_get_neg_normal(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_fe10,
        a_world_objects_static_init,
        "WorldObjects_StaticInit",
    ),
    (0x0036_0a28, a_dead_node_v01, "DeadNode_v01"),
    (0x0036_0a70, a_hide_dtor, "Hide_dtor"),
    (
        0x0036_0c78,
        a_dynamic_particle_modifier_v04,
        "DynamicParticleModifier_v04",
    ),
    (
        0x0036_0de8,
        a_mod_obj_call_transform_v16,
        "ModObj_CallTransformV16",
    ),
    (
        0x0036_0ed0,
        a_mod_obj_get_uv_scroll_matrix,
        "ModObj_GetUVScrollMatrix",
    ),
    (
        0x0036_0f20,
        a_mod_obj_free_transform_modifier,
        "ModObj_FreeTransformModifier",
    ),
    (
        0x0036_0f48,
        a_mod_obj_free_uv_scroll_modifier,
        "ModObj_FreeUVScrollModifier",
    ),
    (
        0x0036_0f70,
        a_mod_obj_free_tex_flip_modifier,
        "ModObj_FreeTexFlipModifier",
    ),
    (
        0x0036_0f98,
        a_mod_obj_free_boost_modifier,
        "ModObj_FreeBoostModifier",
    ),
    (
        0x0036_0fc0,
        a_mod_obj_remove_dead_particles,
        "ModObj_RemoveDeadParticles",
    ),
    (
        0x0036_0fe8,
        a_mod_obj_free_particles,
        "ModObj_FreeParticles",
    ),
    (
        0x0036_1010,
        a_mod_obj_reset_particles,
        "ModObj_ResetParticles",
    ),
    (0x0036_11a0, a_intersect_info_ctor_4, "IntersectInfo_ctor_4"),
    (
        0x0036_1208,
        a_intersect_info_get_neg_normal,
        "IntersectInfo_GetNegNormal",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::maybe_stale;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::mod_state::{ModPart, ModifierBlock};

    /// The typed words as the guest lays them out.
    const MOD_CHILD: u32 = 0x1c;
    const MOD_MATRIX_PTR: u32 = 0x04;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_11`).
    const GATE: u32 = DATA + 0x2dd0;
    const MAGIC: u32 = 0x5e22_002e;

    /// This module's fixture range: DATA + 0x1d0000 .. DATA + 0x1e0000.
    const BASE: u32 = DATA + 0x1d_0000;
    const RESULT: u32 = BASE;
    const OUT: u32 = BASE + 0x800;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    // --- Gated fakes for the called helpers. --------------------------------------------------

    macro_rules! leaf_fake {
        ($fake:ident, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    leaf_fake!(fake_world_obj_dtor, s11, f_0034fbf0__generated);
    leaf_fake!(fake_dynamic_emitter_dtor, s12, f_00370c08__generated);
    leaf_fake!(fake_intersect_info_clear, s11, f_003513d0__generated);
    leaf_fake!(fake_free_transform, s11, f_003530d0__generated);
    leaf_fake!(fake_free_uv_scroll, s11, f_00353118__generated);
    leaf_fake!(fake_free_tex_flip, s11, f_00353150__generated);
    leaf_fake!(fake_free_boost, s11, f_00353188__generated);
    leaf_fake!(fake_remove_dead_particles, s11, f_00353278__generated);
    leaf_fake!(fake_free_particles, s11, f_003531d0__generated);
    leaf_fake!(fake_reset_particles, s11, f_00353228__generated);

    fn fake_uv_scroll_get_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_uv_scroll_get_matrix),
                ssx3_ee::s12::f_0035fc20__generated,
            );
        }
        let v = (c.g[A0][0] ^ c.g[A1][0]).rotate_left(13) ^ 0x5a5a_a5a5_1234_5678;
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FBF0),
            fake_world_obj_dtor,
            prev_cell(fake_world_obj_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370C08),
            fake_dynamic_emitter_dtor,
            prev_cell(fake_dynamic_emitter_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0035FC20),
            fake_uv_scroll_get_matrix,
            prev_cell(fake_uv_scroll_get_matrix),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003513D0),
            fake_intersect_info_clear,
            prev_cell(fake_intersect_info_clear),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003530D0),
            fake_free_transform,
            prev_cell(fake_free_transform),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353118),
            fake_free_uv_scroll,
            prev_cell(fake_free_uv_scroll),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353150),
            fake_free_tex_flip,
            prev_cell(fake_free_tex_flip),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353188),
            fake_free_boost,
            prev_cell(fake_free_boost),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353278),
            fake_remove_dead_particles,
            prev_cell(fake_remove_dead_particles),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003531D0),
            fake_free_particles,
            prev_cell(fake_free_particles),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353228),
            fake_reset_particles,
            prev_cell(fake_reset_particles),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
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

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    pair!(
        old_world_init,
        new_world_init,
        ssx3_ee::s12::f_0035fe10__generated,
        a_world_objects_static_init
    );
    pair_void!(
        old_dead_node,
        new_dead_node,
        ssx3_ee::s12::f_00360a28__generated,
        a_dead_node_v01
    );
    pair_void!(
        old_hide_dtor,
        new_hide_dtor,
        ssx3_ee::s12::f_00360a70__generated,
        a_hide_dtor
    );
    pair_void!(
        old_dynamic_particle,
        new_dynamic_particle,
        ssx3_ee::s12::f_00360c78__generated,
        a_dynamic_particle_modifier_v04
    );
    pair!(
        old_call_transform,
        new_call_transform,
        ssx3_ee::s12::f_00360de8__generated,
        a_mod_obj_call_transform_v16
    );
    pair!(
        old_get_uv_scroll,
        new_get_uv_scroll,
        ssx3_ee::s12::f_00360ed0__generated,
        a_mod_obj_get_uv_scroll_matrix
    );
    pair_void!(
        old_free_transform,
        new_free_transform,
        ssx3_ee::s12::f_00360f20__generated,
        a_mod_obj_free_transform_modifier
    );
    pair_void!(
        old_free_uv_scroll,
        new_free_uv_scroll,
        ssx3_ee::s12::f_00360f48__generated,
        a_mod_obj_free_uv_scroll_modifier
    );
    pair_void!(
        old_free_tex_flip,
        new_free_tex_flip,
        ssx3_ee::s12::f_00360f70__generated,
        a_mod_obj_free_tex_flip_modifier
    );
    pair_void!(
        old_free_boost,
        new_free_boost,
        ssx3_ee::s12::f_00360f98__generated,
        a_mod_obj_free_boost_modifier
    );
    pair_void!(
        old_remove_dead,
        new_remove_dead,
        ssx3_ee::s12::f_00360fc0__generated,
        a_mod_obj_remove_dead_particles
    );
    pair_void!(
        old_free_particles,
        new_free_particles,
        ssx3_ee::s12::f_00360fe8__generated,
        a_mod_obj_free_particles
    );
    pair_void!(
        old_reset_particles,
        new_reset_particles,
        ssx3_ee::s12::f_00361010__generated,
        a_mod_obj_reset_particles
    );
    pair!(
        old_ctor4,
        new_ctor4,
        ssx3_ee::s12::f_003611a0__generated,
        a_intersect_info_ctor_4
    );
    pair_void!(
        old_neg_normal,
        new_neg_normal,
        ssx3_ee::s12::f_00361208__generated,
        a_intersect_info_get_neg_normal
    );

    // --- Tests. --------------------------------------------------------------------------------

    /// Branches: priority low-word mismatch, high-word-only mismatch, priority == 0xffff with
    /// initialize zero, high-word-only nonzero, and fully random nonzero (run); the body applies
    /// every scalar store (literal pool, constants, read-backs), the 16-byte `D_004FF7F0_v` ->
    /// `D_004FFB10_v` copy, and calls `ProcessList_ctor` with `a0 = gp + 0x2898` (the real
    /// generated callee clears the two bucket-man head words). The old body writes constants to
    /// `f12`/`f13` before the call; `ProcessList_ctor` takes no floats, so the fixture seeds the
    /// typed side's retained values to the same constants. `a1`..`a3` at the call are stale
    /// table-register leftovers in the old body and are not forwarded.
    #[test]
    fn world_objects_static_init_boundary() {
        fakes::boundary(old_world_init, new_world_init, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_fe10);
            for k in 0..0x180u32 {
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x2a00).wrapping_add(4 * k),
                    r.next_u32(),
                );
            }
            for i in 0..0xf8u32 {
                put32(c, 0x004f_f740 + 4 * i, r.next_u32());
            }
            put32(c, GAME_GP.wrapping_add(GP_BUCKET_MAN), r.next_u32());
            put32(
                c,
                GAME_GP.wrapping_add(GP_BUCKET_MAN).wrapping_add(4),
                r.next_u32(),
            );
            c.f[12] = 0xbfc0_0000;
            c.f[13] = 0xc020_0000;
            let (initialize, priority) = match seed % 6 {
                0 => (r.next_u32() as u64, 0xffff_ffff_0000_ffffu64),
                1 => (0, 0xffffu64),
                2 => (1u64, r.next_u32() as u64),
                3 => (0x1_0000_0000u64, 0xffffu64),
                4 => (full64(&mut r) | 1, 0xffffu64),
                _ => (
                    high_bits(&mut r, seed) | 1,
                    high_bits(&mut r, seed / 2) | 0xffff,
                ),
            };
            c.g[A0][0] = initialize;
            c.g[A1][0] = priority;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: vtable store at `self+0xc` and one `WorldObj_dtor` call carrying the whole
    /// incoming `self` and delete flag `a1` (zero, one, sign bit, noncanonical high words).
    #[test]
    fn dead_node_v01_boundary() {
        fakes::boundary(old_dead_node, new_dead_node, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_0a28);
            let this = BASE + 0x100;
            fill(c, &mut r, this, 0x20 / 4);
            let flags = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: Hide vtable store at `self+0xc` and one `WorldObj_dtor` call carrying the
    /// whole incoming `self` and delete flag `a1`.
    #[test]
    fn hide_dtor_boundary() {
        fakes::boundary(old_hide_dtor, new_hide_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_0a70);
            let this = BASE + 0x100;
            fill(c, &mut r, this, 0x20 / 4);
            let flags = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: one `DynamicEmitter_dtor` call carrying the whole incoming `self` and
    /// delete flag `a1`.
    #[test]
    fn dynamic_particle_modifier_v04_boundary() {
        fakes::boundary(
            old_dynamic_particle,
            new_dynamic_particle,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_0c78);
                let this = BASE + 0x100;
                fill(c, &mut r, this, 0x20 / 4);
                let flags = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    /// Branches: `self->+0x1c` null (return 0), holder object null (return 0), and a non-null
    /// chain calling vtable slot `+0x80` with signed deltas 0, +4, -4, 0x7ffc, i16::MIN and
    /// random aligned; the slot target is `fakes::FAKE` (recorded through the miss hook) and
    /// the whole `v0` result is compared.
    #[test]
    fn mod_obj_call_transform_v16_boundary() {
        fakes::boundary(old_call_transform, new_call_transform, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_0de8);
            let owner = BASE + 0x100;
            let holder = BASE + 0x200;
            let obj = BASE + 0x300;
            let vt = BASE + 0x400;
            fill(c, &mut r, owner, 0x20 / 4);
            fill(c, &mut r, holder, 0x10 / 4);
            fill(c, &mut r, obj, 0x10 / 4);
            fill(c, &mut r, vt, 0x90 / 4);
            let mode = seed % 6;
            put32(c, owner + MOD_CHILD, if mode == 0 { 0 } else { holder });
            put32(c, holder, if mode == 1 { 0 } else { obj });
            put32(c, obj, vt);
            let delta: i16 = match (seed / 6) % 6 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus.write16(vt + 0x80, delta as u16);
            put32(c, vt + 0x84, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | owner as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, owner);
            maybe_stale::<ModifierBlock>(c, &mut r, holder);
        });
    }

    /// Branches: `self->+0x1c` null, its `+0x4` word zero, a negative-looking pointer word
    /// (sign-extended whole lane), and a real scroll pointer; the forwarded `(a0, a1)` include
    /// whole high-word matrix pointers and the fake result is compared.
    #[test]
    fn mod_obj_get_uv_scroll_matrix_boundary() {
        fakes::boundary(old_get_uv_scroll, new_get_uv_scroll, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_0ed0);
            let owner = BASE + 0x100;
            let holder = BASE + 0x200;
            let matrix = BASE + 0x500;
            fill(c, &mut r, owner, 0x20 / 4);
            fill(c, &mut r, holder, 0x10 / 4);
            fill(c, &mut r, matrix, 0x40 / 4);
            let mode = seed % 5;
            let holder_val = if mode == 0 { 0 } else { holder };
            let scroll_val = match mode {
                0 | 1 | 2 => 0,
                3 => r.next_u32() | 0x8000_0001,
                _ => matrix,
            };
            put32(c, owner + MOD_CHILD, holder_val);
            put32(c, holder + MOD_MATRIX_PTR, scroll_val);
            let matrix_full = match seed % 4 {
                0 => full64(&mut r),
                1 => 0xdead_beef_0000_0000 | matrix as u64,
                2 => 0x1_0000_0000 | matrix as u64,
                _ => high_bits(&mut r, seed) | matrix as u64,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | owner as u64;
            c.g[A1][0] = matrix_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, owner);
            maybe_stale::<ModifierBlock>(c, &mut r, holder);
        });
    }

    /// The seven `ModObj_Free*` wrappers: child pointer null vs present (including a high-bit
    /// sign-extended word); the child destructor receives the whole sign-extended pointer and
    /// the incoming owner address high words are ignored.
    fn check_free_child(old: fn(&mut Cpu), new: fn(&mut Cpu), entry: u32) {
        fakes::boundary(old, new, 48, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            let owner = BASE + 0x100;
            fill(c, &mut r, owner, 0x20 / 4);
            let child = match seed % 4 {
                0 => 0,
                1 => BASE + 0x200,
                2 => 0x8000_0000 | (BASE + 0x200),
                _ => r.next_u32(),
            };
            put32(c, owner + MOD_CHILD, child);
            c.g[A0][0] = high_bits(&mut r, seed) | owner as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, owner);
        });
    }

    #[test]
    fn mod_obj_free_transform_modifier_boundary() {
        check_free_child(old_free_transform, new_free_transform, 0x0036_0f20);
    }

    #[test]
    fn mod_obj_free_uv_scroll_modifier_boundary() {
        check_free_child(old_free_uv_scroll, new_free_uv_scroll, 0x0036_0f48);
    }

    #[test]
    fn mod_obj_free_tex_flip_modifier_boundary() {
        check_free_child(old_free_tex_flip, new_free_tex_flip, 0x0036_0f70);
    }

    #[test]
    fn mod_obj_free_boost_modifier_boundary() {
        check_free_child(old_free_boost, new_free_boost, 0x0036_0f98);
    }

    #[test]
    fn mod_obj_remove_dead_particles_boundary() {
        check_free_child(old_remove_dead, new_remove_dead, 0x0036_0fc0);
    }

    #[test]
    fn mod_obj_free_particles_boundary() {
        check_free_child(old_free_particles, new_free_particles, 0x0036_0fe8);
    }

    #[test]
    fn mod_obj_reset_particles_boundary() {
        check_free_child(old_reset_particles, new_reset_particles, 0x0036_1010);
    }

    /// Straight-line: vtable store at `self+0x84`, one `IntersectInfo_Clear` call with the whole
    /// incoming `self` (all high-word patterns), and the whole `self` returned in `v0`.
    #[test]
    fn intersect_info_ctor_4_boundary() {
        fakes::boundary(old_ctor4, new_ctor4, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_11a0);
            let this = BASE + 0x100;
            fill(c, &mut r, this, 0x60 / 4);
            put32(c, this + ANIM_VTABLE_FIELD, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Leaf (`boundary_mapped` with the kernel map and no skipped words): the three normal
    /// words are negated by sign bit (including zero, sign bit only and a NaN pattern) and the
    /// full 16-byte quad is written with `w = 0`; one case aliases the output over `self+0x50`
    /// to keep the read-before-write order.
    #[test]
    fn intersect_info_get_neg_normal_boundary() {
        fakes::boundary_mapped(
            old_neg_normal,
            new_neg_normal,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_1208);
                let this = BASE + 0x100;
                fill(c, &mut r, this, 0x60 / 4);
                fill(c, &mut r, OUT, 0x10 / 4);
                for off in [NORMAL_X, NORMAL_Y, NORMAL_Z] {
                    let v = match seed % 5 {
                        0 => r.next_u32(),
                        1 => 0x8000_0000,
                        2 => 0x7fc0_0001,
                        3 => 0,
                        _ => r.edge_f32(),
                    };
                    put32(c, this + off, v);
                }
                let out = if seed % 4 == 0 { this + NORMAL_X } else { OUT };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

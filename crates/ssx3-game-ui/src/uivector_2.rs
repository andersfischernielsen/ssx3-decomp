//! `uivector_2` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uivector-2`): the vector data loader, the icon destructor, the identity
//! "return self" varargs leaf, the UI engine static constructor/destructor, the object
//! constructor, the sound-interface base destructor and the two icon constructors of
//! `src/ui/uivector.cpp`.
//!
//! Guest objects and the UI colour table stay in guest RAM at their real layouts, read and
//! written through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (the object loader, the tagged
//! allocator `operator new[]`/base constructor, `operator delete`, the object/flags/sound
//! constructors and the sub-object initializer), so the call logs match the generated bodies'.
//! `UIIcon_ctor_2`/`UIIcon_ctor` zero or forward the whole `a1`/`a2` words to `UIObject_ctor`;
//! `UIIcon_dtor` forwards the whole incoming `a1` flags to `UIObject_dtor`; `UISound_BaseDtor`
//! masks the whole `a1` to its delete bit before calling `operator delete`.
//!
//! `cUIVector_setUIData` reproduces the flag bitfield at `this+0x74` (fill bit 0, bits 2..16
//! from the record's `+0x21` byte, signed count in bits 17..31 from `+0x20`), the optional
//! triangle pointer at `+0x78`, the three tagged allocations (`16*n` colour bytes at `+0x7c`,
//! `12*n` position bytes at `+0x80` and render-position bytes at `+0x84`) and the 12-byte
//! `t3vect_Zero` record copies from the static table at `0x004f_f0d8` into the position array;
//! when bit 0 of the reloaded flag word is clear it allocates the `0x30*n` line-vertex block at
//! `+0x8c`. Counts are reloaded from the record at each point the old body reloads them, and
//! the record copies keep the old unaligned doubleword accesses. The live `v0` is preserved:
//! the callee's whole `v0` (the last allocation on `cUIVector_setUIData`/`UIIcon_dtor`, the
//! vtable or delete result on `UISound_BaseDtor`, the sound constructor's result on the engine
//! init path, the vtable/sentinel on the engine destroy/wrong-priority paths), and the whole
//! incoming `self` from the constructors and `UIVector_ReturnSelf`.
//!
//! Floats: none. `UIEngine_StaticInitDestroy` copies raw float words from the `gp`-relative
//! literal pool (read on demand) into the UI colour table and writes `0x40000000` (2.0f) into
//! the shadow offset; no FPU arithmetic is involved. Not reproduced on purpose: cycle charges,
//! guest stack frames and saved registers, the variadic argument spill frame of
//! `UIVector_ReturnSelf` (dead scratch below `sp` that it discards before returning), stale
//! argument lanes for callees that ignore them, and FPU/scratch register leftovers. Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const OPERATOR_NEW_FUI: u32 = 0x0031_7e30;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const UI_SOUND_BASE_CTOR: u32 = 0x0039_e288;
const UI_OBJECT_DTOR: u32 = 0x0039_fc48;
const UI_OBJECT_CTOR: u32 = 0x0039_fb30;
const UI_OBJECT_FLAGS_CTOR: u32 = 0x003a_6548;
const UI_SUBOBJECT_INIT: u32 = 0x0021_ccc8;

// --- Guest data, vtables and field offsets. ----------------------------------------------------

/// The static `t3vect_Zero` record copied into each vertex position by `cUIVector_setUIData`.
const ZERO_VECTOR_TABLE: u32 = 0x004f_f0d8;
/// The four placement-allocation tags (`str_UIVectorClr`, `Vtx`, `VtxRdr`, `Line`).
const ALLOC_TAG_COLOUR: u32 = 0x0049_40c8;
const ALLOC_TAG_POSITION: u32 = 0x0049_40d8;
const ALLOC_TAG_RENDER: u32 = 0x0049_40e8;
const ALLOC_TAG_LINE: u32 = 0x0049_40f8;
const ALLOC_FLAGS: u64 = 0x100;

/// `cUIVector` fields.
const VECTOR_FLAGS: u32 = 0x74;
const VECTOR_TRIANGLES: u32 = 0x78;
const VECTOR_COLOURS: u32 = 0x7c;
const VECTOR_POSITIONS: u32 = 0x80;
const VECTOR_POSITIONS_RENDER: u32 = 0x84;
const VECTOR_VERTICES: u32 = 0x8c;

/// `tUIVector` record fields.
const RECORD_COUNT: u32 = 0x20;
const RECORD_LOOP_WORD: u32 = 0x21;
const RECORD_FILL_BYTE: u32 = 0x22;
const RECORD_TRIANGLES: u32 = 0x24;

/// Flag bitfields of the `cUIVector` word at `+0x74`.
const VECTOR_FLAG_FILL: u32 = 0x1;
const VECTOR_FLAG_LOOP: u32 = 0x2;
const VECTOR_FLAG_TRIANGLE_BITS: u32 = 0xfffe_0003;
const VECTOR_FLAG_LOW17: u32 = 0x1_ffff;
const VECTOR_FLAG_RECORD_MASK: u32 = 0x1_fffc;

/// `UIThing`/`UIObject`/`UIIcon` fields and vtables.
const THING_VTABLE: u32 = 0x08;
const OBJECT_SELF_0: u32 = 0x00;
const OBJECT_SELF_4: u32 = 0x04;
const OBJECT_FLAGS: u32 = 0x14;
const ICON_SUBOBJECT: u32 = 0x74;
const ICON_FIELD_78: u32 = 0x78;
const ICON_FIELD_7C: u32 = 0x7c;
const UI_OBJECT_VTABLE: u32 = 0x0049_4bd8;
const UI_ICON_VTABLE: u32 = 0x0049_4aa8;
const UI_SOUND_INTERFACE_VTABLE: u32 = 0x0046_dd60;

/// `gp`-relative UI engine globals and the colour table constants.
const GP_SOUND_NULL: u32 = 0x2968;
const GP_SHADOW_OFFSET: u32 = 0x2970;
const GP_SHADOW_OFFSET_Y: u32 = 0x2974;
/// Last `.lit4` words the generated body leaves in f12 (a colour-table word) and f13 before
/// calling `UISound_BaseCtor`; the call log compares them.
const GP_LEFTOVER_F12: u32 = 0x242c;
const GP_LEFTOVER_F13: u32 = 0x24a8;
const INIT_PRIORITY_DEFAULT: u64 = 0xffff;
const TWO_F32_BITS: u32 = 0x4000_0000;

/// Where a static-init colour store takes its word from.
#[derive(Clone, Copy)]
pub(crate) enum Oc1079Src {
    /// The float literal at `gp - offset` (a `.lit4` pool entry).
    Lit(u32),
    /// A literal bit pattern (0.0 or a constant the compiler built in a register).
    Bits(u32),
}

/// The sColor/t2Vector words stored into the UI colour table
/// (0x5083d0..0x508750), in the generated body's store order.
pub(crate) const OC1079_STORES: &[(u32, Oc1079Src)] = &[
    (0x005083e0, Oc1079Src::Lit(0x24d8)),
    (0x005083f0, Oc1079Src::Lit(0x24d4)),
    (0x00508400, Oc1079Src::Lit(0x24d0)),
    (0x0050840c, Oc1079Src::Lit(0x24cc)),
    (0x00508410, Oc1079Src::Lit(0x24c8)),
    (0x00508420, Oc1079Src::Lit(0x24c4)),
    (0x00508430, Oc1079Src::Lit(0x24c0)),
    (0x0050843c, Oc1079Src::Lit(0x24bc)),
    (0x00508440, Oc1079Src::Lit(0x24b8)),
    (0x00508450, Oc1079Src::Lit(0x24b4)),
    (0x005083d0, Oc1079Src::Bits(0x3f800000)),
    (0x005083dc, Oc1079Src::Bits(0x3f000000)),
    (0x005083ec, Oc1079Src::Bits(0x0)),
    (0x005083fc, Oc1079Src::Bits(0x0)),
    (0x00508404, Oc1079Src::Lit(0x24b0)),
    (0x00508408, Oc1079Src::Lit(0x24ac)),
    (0x00508414, Oc1079Src::Lit(0x24a8)),
    (0x00508418, Oc1079Src::Lit(0x24a4)),
    (0x0050841c, Oc1079Src::Bits(0x0)),
    (0x0050842c, Oc1079Src::Bits(0x0)),
    (0x00508434, Oc1079Src::Lit(0x24a0)),
    (0x00508438, Oc1079Src::Lit(0x249c)),
    (0x00508444, Oc1079Src::Lit(0x2498)),
    (0x0050844c, Oc1079Src::Bits(0x3f800000)),
    (0x005083d4, Oc1079Src::Bits(0x3f800000)),
    (0x005083d8, Oc1079Src::Bits(0x3f800000)),
    (0x005083e4, Oc1079Src::Bits(0x3f800000)),
    (0x005083e8, Oc1079Src::Bits(0x3f800000)),
    (0x005083f4, Oc1079Src::Bits(0x3f800000)),
    (0x005083f8, Oc1079Src::Bits(0x3f800000)),
    (0x00508424, Oc1079Src::Bits(0x3f800000)),
    (0x00508428, Oc1079Src::Bits(0x3f800000)),
    (0x00508448, Oc1079Src::Bits(0x3f800000)),
    (0x00508454, Oc1079Src::Lit(0x2494)),
    (0x00508460, Oc1079Src::Lit(0x2490)),
    (0x0050846c, Oc1079Src::Lit(0x248c)),
    (0x0050849c, Oc1079Src::Lit(0x2488)),
    (0x00508458, Oc1079Src::Lit(0x2484)),
    (0x0050845c, Oc1079Src::Bits(0x0)),
    (0x00508464, Oc1079Src::Lit(0x2480)),
    (0x00508468, Oc1079Src::Lit(0x247c)),
    (0x00508470, Oc1079Src::Bits(0x3f800000)),
    (0x0050847c, Oc1079Src::Bits(0x3f800000)),
    (0x00508480, Oc1079Src::Bits(0x3f800000)),
    (0x0050848c, Oc1079Src::Bits(0x0)),
    (0x00508490, Oc1079Src::Bits(0x3f800000)),
    (0x00508498, Oc1079Src::Lit(0x2478)),
    (0x005084a0, Oc1079Src::Bits(0x3f800000)),
    (0x005084ac, Oc1079Src::Bits(0x3f800000)),
    (0x005084b0, Oc1079Src::Bits(0x3f800000)),
    (0x005084bc, Oc1079Src::Bits(0x3f800000)),
    (0x005084c0, Oc1079Src::Bits(0x3f800000)),
    (0x005084cc, Oc1079Src::Bits(0x0)),
    (0x005084d0, Oc1079Src::Bits(0x3f800000)),
    (0x00508474, Oc1079Src::Bits(0x3f800000)),
    (0x00508478, Oc1079Src::Bits(0x3f800000)),
    (0x00508484, Oc1079Src::Bits(0x0)),
    (0x00508488, Oc1079Src::Bits(0x0)),
    (0x00508494, Oc1079Src::Lit(0x2488)),
    (0x005084a4, Oc1079Src::Bits(0x3f800000)),
    (0x005084a8, Oc1079Src::Bits(0x3f800000)),
    (0x005084b4, Oc1079Src::Bits(0x3f800000)),
    (0x005084b8, Oc1079Src::Bits(0x3f800000)),
    (0x005084c4, Oc1079Src::Bits(0x0)),
    (0x005084c8, Oc1079Src::Bits(0x0)),
    (0x005084d4, Oc1079Src::Bits(0x0)),
    (0x005084d8, Oc1079Src::Bits(0x0)),
    (0x005084dc, Oc1079Src::Bits(0x0)),
    (0x0050851c, Oc1079Src::Bits(0x3f000000)),
    (0x0050852c, Oc1079Src::Lit(0x2474)),
    (0x00508540, Oc1079Src::Lit(0x2470)),
    (0x005084e0, Oc1079Src::Bits(0x3f800000)),
    (0x005084ec, Oc1079Src::Bits(0x3f800000)),
    (0x005084f0, Oc1079Src::Bits(0x3f800000)),
    (0x005084fc, Oc1079Src::Bits(0x3f000000)),
    (0x00508500, Oc1079Src::Bits(0x3f800000)),
    (0x0050850c, Oc1079Src::Bits(0x3f000000)),
    (0x00508510, Oc1079Src::Bits(0x3f800000)),
    (0x00508520, Oc1079Src::Bits(0x3f800000)),
    (0x00508524, Oc1079Src::Lit(0x246c)),
    (0x00508528, Oc1079Src::Lit(0x2468)),
    (0x00508530, Oc1079Src::Bits(0x3f800000)),
    (0x00508538, Oc1079Src::Lit(0x2464)),
    (0x0050853c, Oc1079Src::Bits(0x0)),
    (0x00508544, Oc1079Src::Lit(0x2460)),
    (0x00508548, Oc1079Src::Lit(0x245c)),
    (0x0050854c, Oc1079Src::Bits(0x0)),
    (0x00508550, Oc1079Src::Bits(0x3f800000)),
    (0x0050855c, Oc1079Src::Bits(0x3f800000)),
    (0x00508560, Oc1079Src::Bits(0x3f800000)),
    (0x005084e4, Oc1079Src::Bits(0x3f800000)),
    (0x005084e8, Oc1079Src::Bits(0x3f800000)),
    (0x005084f4, Oc1079Src::Bits(0x3f000000)),
    (0x005084f8, Oc1079Src::Bits(0x3f800000)),
    (0x00508504, Oc1079Src::Bits(0x3f000000)),
    (0x00508508, Oc1079Src::Bits(0x3f800000)),
    (0x00508514, Oc1079Src::Bits(0x3f000000)),
    (0x00508518, Oc1079Src::Bits(0x3f800000)),
    (0x00508534, Oc1079Src::Bits(0x3f800000)),
    (0x00508554, Oc1079Src::Bits(0x3f800000)),
    (0x00508558, Oc1079Src::Bits(0x3f800000)),
    (0x00508564, Oc1079Src::Bits(0x3f800000)),
    (0x0050858c, Oc1079Src::Lit(0x2458)),
    (0x005085ac, Oc1079Src::Lit(0x2454)),
    (0x00508568, Oc1079Src::Lit(0x2450)),
    (0x0050856c, Oc1079Src::Bits(0x0)),
    (0x00508570, Oc1079Src::Bits(0x3f800000)),
    (0x00508574, Oc1079Src::Lit(0x244c)),
    (0x00508578, Oc1079Src::Lit(0x2448)),
    (0x0050857c, Oc1079Src::Bits(0x0)),
    (0x00508580, Oc1079Src::Bits(0x3f800000)),
    (0x00508584, Oc1079Src::Lit(0x2444)),
    (0x00508588, Oc1079Src::Lit(0x2440)),
    (0x00508590, Oc1079Src::Bits(0x3f800000)),
    (0x00508598, Oc1079Src::Lit(0x243c)),
    (0x0050859c, Oc1079Src::Bits(0x3f800000)),
    (0x005085a0, Oc1079Src::Bits(0x3f800000)),
    (0x005085a4, Oc1079Src::Lit(0x2438)),
    (0x005085b0, Oc1079Src::Bits(0x3f800000)),
    (0x005085bc, Oc1079Src::Bits(0x3f800000)),
    (0x005085c0, Oc1079Src::Bits(0x3f800000)),
    (0x005085cc, Oc1079Src::Bits(0x3f800000)),
    (0x005085d0, Oc1079Src::Bits(0x3f800000)),
    (0x005085d4, Oc1079Src::Lit(0x2434)),
    (0x005085d8, Oc1079Src::Lit(0x2430)),
    (0x005085dc, Oc1079Src::Bits(0x0)),
    (0x005085e0, Oc1079Src::Bits(0x3f800000)),
    (0x00508594, Oc1079Src::Lit(0x242c)),
    (0x005085a8, Oc1079Src::Bits(0x3f800000)),
    (0x005085b4, Oc1079Src::Bits(0x3f800000)),
    (0x005085b8, Oc1079Src::Bits(0x3f800000)),
    (0x005085c4, Oc1079Src::Bits(0x3f800000)),
    (0x005085c8, Oc1079Src::Bits(0x3f800000)),
    (0x005085e4, Oc1079Src::Bits(0x3f800000)),
    (0x005085e8, Oc1079Src::Bits(0x3f800000)),
    (0x005085ec, Oc1079Src::Bits(0x3f800000)),
    (0x00508620, Oc1079Src::Lit(0x2428)),
    (0x0050863c, Oc1079Src::Lit(0x2424)),
    (0x0050864c, Oc1079Src::Lit(0x2420)),
    (0x0050866c, Oc1079Src::Lit(0x241c)),
    (0x005085f0, Oc1079Src::Bits(0x3f800000)),
    (0x005085f4, Oc1079Src::Lit(0x2418)),
    (0x005085fc, Oc1079Src::Bits(0x0)),
    (0x00508600, Oc1079Src::Bits(0x3f800000)),
    (0x0050860c, Oc1079Src::Bits(0x3f800000)),
    (0x00508610, Oc1079Src::Bits(0x3f800000)),
    (0x0050861c, Oc1079Src::Bits(0x0)),
    (0x0050862c, Oc1079Src::Bits(0x0)),
    (0x00508630, Oc1079Src::Bits(0x3f800000)),
    (0x00508634, Oc1079Src::Lit(0x2414)),
    (0x00508638, Oc1079Src::Lit(0x2410)),
    (0x00508640, Oc1079Src::Bits(0x3f800000)),
    (0x00508644, Oc1079Src::Lit(0x240c)),
    (0x00508650, Oc1079Src::Bits(0x3f800000)),
    (0x00508658, Oc1079Src::Lit(0x2408)),
    (0x0050865c, Oc1079Src::Bits(0x0)),
    (0x00508660, Oc1079Src::Bits(0x3f800000)),
    (0x00508664, Oc1079Src::Lit(0x2404)),
    (0x00508670, Oc1079Src::Bits(0x3f800000)),
    (0x005085f8, Oc1079Src::Bits(0x3f800000)),
    (0x00508604, Oc1079Src::Bits(0x3f800000)),
    (0x00508608, Oc1079Src::Bits(0x3f800000)),
    (0x00508614, Oc1079Src::Bits(0x3f800000)),
    (0x00508618, Oc1079Src::Bits(0x0)),
    (0x00508624, Oc1079Src::Bits(0x0)),
    (0x00508628, Oc1079Src::Bits(0x0)),
    (0x00508648, Oc1079Src::Bits(0x3f800000)),
    (0x00508654, Oc1079Src::Bits(0x3f800000)),
    (0x00508668, Oc1079Src::Bits(0x3f800000)),
    (0x00508674, Oc1079Src::Bits(0x3f800000)),
    (0x0050868c, Oc1079Src::Lit(0x242c)),
    (0x005086cc, Oc1079Src::Lit(0x2400)),
    (0x005086dc, Oc1079Src::Lit(0x23fc)),
    (0x0050867c, Oc1079Src::Bits(0x3f800000)),
    (0x00508680, Oc1079Src::Bits(0x3f800000)),
    (0x00508690, Oc1079Src::Bits(0x3f800000)),
    (0x0050869c, Oc1079Src::Bits(0x0)),
    (0x005086a0, Oc1079Src::Bits(0x3f800000)),
    (0x005086ac, Oc1079Src::Bits(0x0)),
    (0x005086b0, Oc1079Src::Bits(0x3f800000)),
    (0x005086bc, Oc1079Src::Bits(0x0)),
    (0x005086c0, Oc1079Src::Bits(0x3f800000)),
    (0x005086c4, Oc1079Src::Lit(0x23f8)),
    (0x005086d0, Oc1079Src::Bits(0x3f800000)),
    (0x005086d8, Oc1079Src::Lit(0x23f4)),
    (0x005086e0, Oc1079Src::Bits(0x3f800000)),
    (0x005086e8, Oc1079Src::Lit(0x23f0)),
    (0x005086ec, Oc1079Src::Bits(0x0)),
    (0x005086f0, Oc1079Src::Bits(0x3f800000)),
    (0x005086f4, Oc1079Src::Lit(0x23ec)),
    (0x005086f8, Oc1079Src::Lit(0x23e8)),
    (0x00508678, Oc1079Src::Bits(0x3f800000)),
    (0x00508688, Oc1079Src::Bits(0x3f800000)),
    (0x00508684, Oc1079Src::Lit(0x242c)),
    (0x00508694, Oc1079Src::Bits(0x3f800000)),
    (0x00508698, Oc1079Src::Bits(0x0)),
    (0x005086a4, Oc1079Src::Bits(0x3f800000)),
    (0x005086a8, Oc1079Src::Bits(0x0)),
    (0x005086b4, Oc1079Src::Bits(0x3f800000)),
    (0x005086b8, Oc1079Src::Bits(0x0)),
    (0x005086c8, Oc1079Src::Bits(0x3f800000)),
    (0x005086d4, Oc1079Src::Bits(0x3f800000)),
    (0x005086e4, Oc1079Src::Bits(0x3f800000)),
    (0x005086fc, Oc1079Src::Bits(0x0)),
    (0x0050871c, Oc1079Src::Lit(0x23e4)),
    (0x0050872c, Oc1079Src::Lit(0x23e0)),
    (0x00508700, Oc1079Src::Bits(0x3f800000)),
    (0x00508704, Oc1079Src::Lit(0x23dc)),
    (0x00508708, Oc1079Src::Lit(0x23d8)),
    (0x0050870c, Oc1079Src::Bits(0x0)),
    (0x00508710, Oc1079Src::Bits(0x3f800000)),
    (0x00508714, Oc1079Src::Lit(0x23d4)),
    (0x00508718, Oc1079Src::Lit(0x23d0)),
    (0x00508720, Oc1079Src::Bits(0x3f800000)),
    (0x00508724, Oc1079Src::Lit(0x23cc)),
    (0x00508728, Oc1079Src::Lit(0x23c8)),
    (0x00508730, Oc1079Src::Bits(0x3f800000)),
    (0x0050873c, Oc1079Src::Bits(0x0)),
    (0x00508740, Oc1079Src::Bits(0x3f800000)),
    (0x00508744, Oc1079Src::Bits(0x3f800000)),
    (0x0050874c, Oc1079Src::Bits(0x0)),
    (0x00508738, Oc1079Src::Bits(0x3f800000)),
    (0x00508734, Oc1079Src::Bits(0x0)),
    (0x00508748, Oc1079Src::Bits(0x0)),
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

// --- cUIVector_setUIData (0x003a34c0). ---------------------------------------------------------

/// `void cUIVector_setUIData(cUIVector* self, tUIVector* record)` (0x3a34c0): run the base
/// `UIObject_Load`, fill the vector flag/count word at `+0x74` from the record bytes `+0x21`
/// and `+0x22`, point `+0x78` at the following triangle list when the loop count is nonzero,
/// allocate the colour/position/render-position arrays for a nonzero signed count (copies of
/// the static zero vector into the position array), and allocate the line-vertex block when
/// fill bit 0 is clear. Returns the old live `v0`.
pub fn cui_vector_set_ui_data(c: &mut Cpu, this_full: u64, record_full: u64) -> R<u64> {
    let this = this_full as u32;
    let record = record_full as u32;
    call_full(
        c,
        UI_OBJECT_LOAD,
        [this_full, record_full, 0, 0, 0, 0, 0, 0],
    )?;

    // Attribute flags: fill bit from record+0x22, loop bit cleared, bits 2..16 from
    // record+0x21, count bits 17.. left for the next store.
    let old_flags = rd32(c, this.wrapping_add(VECTOR_FLAGS));
    let fill = (c.lbu(record.wrapping_add(RECORD_FILL_BYTE)) & 1) as u32;
    let mut flags = ((old_flags & !VECTOR_FLAG_FILL) | fill) & !VECTOR_FLAG_LOOP;
    flags &= VECTOR_FLAG_TRIANGLE_BITS;
    let loop_word = (c.lb(record.wrapping_add(RECORD_LOOP_WORD)) & 0x7fff) as u32;
    flags |= loop_word << 2;
    wr32(c, this.wrapping_add(VECTOR_FLAGS), flags);
    if (flags & VECTOR_FLAG_RECORD_MASK) != 0 {
        wr32(
            c,
            this.wrapping_add(VECTOR_TRIANGLES),
            record.wrapping_add(RECORD_TRIANGLES),
        );
    }

    // Count bits in the flag word.
    let count0 = c.lb(record.wrapping_add(RECORD_COUNT)) as i64 as i32;
    let count_word = (flags & VECTOR_FLAG_LOW17) | (count0 as u32).wrapping_shl(17);
    wr32(c, this.wrapping_add(VECTOR_FLAGS), count_word);

    if count0 != 0 {
        let size = sx((count0 as u32).wrapping_shl(4));
        let colours = call_full(
            c,
            OPERATOR_NEW_FUI,
            [size, ALLOC_TAG_COLOUR as u64, ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        wr32(c, this.wrapping_add(VECTOR_COLOURS), colours as u32);

        let count1 = c.lb(record.wrapping_add(RECORD_COUNT)) as i64 as i32;
        let size = sx(count1.wrapping_mul(12) as u32);
        let positions = call_full(
            c,
            OPERATOR_NEW_FUI,
            [size, ALLOC_TAG_POSITION as u64, ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        wr32(c, this.wrapping_add(VECTOR_POSITIONS), positions as u32);

        let count2 = c.lb(record.wrapping_add(RECORD_COUNT)) as i64 as i32;
        let size = sx(count2.wrapping_mul(12) as u32);
        let render = call_full(
            c,
            OPERATOR_NEW_FUI,
            [size, ALLOC_TAG_RENDER as u64, ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        wr32(c, this.wrapping_add(VECTOR_POSITIONS_RENDER), render as u32);

        let count3 = c.lb(record.wrapping_add(RECORD_COUNT)) as i64 as i32;
        if count3 > 0 {
            let mut v1: i64 = 0;
            let mut offset: u32 = 0;
            loop {
                let base = rd32(c, this.wrapping_add(VECTOR_POSITIONS));
                v1 = sx((v1 as u32).wrapping_add(1)) as i64;
                let dst = base.wrapping_add(offset);
                let src = ZERO_VECTOR_TABLE;
                let lo = Addr(src).read_u64_unaligned(c);
                let hi = c.lw(src.wrapping_add(8));
                Addr(dst).write_u64_unaligned(c, lo);
                c.sw(dst.wrapping_add(8), hi);
                let count = c.lb(record.wrapping_add(RECORD_COUNT)) as i64;
                let more = v1 < count;
                offset = offset.wrapping_add(0xc);
                if !more {
                    break;
                }
            }
        }
    }

    let flags2 = rd32(c, this.wrapping_add(VECTOR_FLAGS));
    if (flags2 & VECTOR_FLAG_FILL) != 0 {
        return Ok((flags2 & VECTOR_FLAG_FILL) as u64);
    }
    let shifted = sx(flags2 >> 17);
    let size = sx((shifted as u32).wrapping_mul(0x30));
    let vertices = call_full(
        c,
        OPERATOR_NEW_FUI,
        [size, ALLOC_TAG_LINE as u64, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(VECTOR_VERTICES), vertices as u32);
    Ok(vertices)
}

// --- UIIcon_dtor (0x003a4e80). -----------------------------------------------------------------

/// `void UIIcon_dtor(UIIcon* self, int flags)` (0x3a4e80): install the icon vtable at `+8` and
/// run `UIObject_dtor(self, flags)`. Returns the callee's whole `v0`.
pub fn uiicon_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(THING_VTABLE), UI_ICON_VTABLE as u64);
    call_full(c, UI_OBJECT_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])
}

// --- UIVector_ReturnSelf (0x003a3f08). ---------------------------------------------------------

/// `UIVector* UIVector_ReturnSelf(UIVector* self, ...)` (0x3a3f08): variadic identity leaf;
/// returns the whole incoming `self`. Its argument spill frame below `sp` is dead scratch.
pub fn ui_vector_return_self(this_full: u64) -> u64 {
    this_full
}

// --- UIEngine_StaticInitDestroy (0x003a3f48). --------------------------------------------------

/// `void UIEngine_StaticInitDestroy(int initialize, int priority)` (0x3a3f48): the UI engine's
/// static constructor/destructor. Priority must be the whole 64-bit `0xffff`; `initialize != 0`
/// fills the UI colour table from [`OC1079_STORES`] (literal reads on demand at `gp - off`),
/// runs `UISound_BaseCtor(gp+0x2968)` and stores 2.0f to `gp+0x2974` then `gp+0x2970`; a zero
/// `initialize` only installs the sound-interface vtable at `gp+0x2968`. Returns the old live
/// `v0`: the priority on the wrong-priority path, the vtable on the destroy path, the sound
/// constructor's result on the init path.
pub fn oc1079_ui_engine_static_init_destroy(
    c: &mut Cpu,
    initialize_full: u64,
    priority_full: u64,
) -> R<u64> {
    if priority_full != INIT_PRIORITY_DEFAULT {
        return Ok(INIT_PRIORITY_DEFAULT);
    }
    if initialize_full == 0 {
        let gp = c.g[GP][0] as u32;
        wr32(c, gp.wrapping_add(GP_SOUND_NULL), UI_SOUND_INTERFACE_VTABLE);
        return Ok(UI_SOUND_INTERFACE_VTABLE as u64);
    }
    let gp = c.g[GP][0] as u32;
    for &(addr, src) in OC1079_STORES {
        let word = match src {
            Oc1079Src::Lit(off) => c.bus.read32(gp.wrapping_sub(off)),
            Oc1079Src::Bits(b) => b,
        };
        c.bus.write32(addr, word);
    }
    let gp = c.g[GP][0] as u32;
    c.f[12] = c.bus.read32(gp.wrapping_sub(GP_LEFTOVER_F12));
    c.f[13] = c.bus.read32(gp.wrapping_sub(GP_LEFTOVER_F13));
    let this = sx(gp.wrapping_add(GP_SOUND_NULL));
    let v = call_full(c, UI_SOUND_BASE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    c.bus
        .write32(gp.wrapping_add(GP_SHADOW_OFFSET_Y), TWO_F32_BITS);
    c.bus
        .write32(gp.wrapping_add(GP_SHADOW_OFFSET), TWO_F32_BITS);
    Ok(v)
}

// --- UIObject_ctor_2 (0x003a4900). -------------------------------------------------------------

/// `UIObject* UIObject_ctor_2(UIObject* self)` (0x3a4900): store the two self pointers at
/// `+0`/`+4` and the object vtable at `+8`, then run `UIObjectFlags_ctor(self+0x14)`. Returns
/// the whole incoming `self`.
pub fn ui_object_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(OBJECT_SELF_4), this_full);
    c.sw(this.wrapping_add(OBJECT_SELF_0), this_full);
    c.sw(this.wrapping_add(THING_VTABLE), UI_OBJECT_VTABLE as u64);
    call_full(
        c,
        UI_OBJECT_FLAGS_CTOR,
        [sx(this.wrapping_add(OBJECT_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- UISound_BaseDtor (0x003a4da8). ------------------------------------------------------------

/// `void UISound_BaseDtor(UISoundInterface* self, int flags)` (0x3a4da8): install the sound
/// base vtable in word 0 and call `operator delete(self)` when bit 0 of the whole `flags` is
/// set. Returns the vtable on the keep path or the delete callee's whole `v0`.
pub fn ui_sound_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this, UI_SOUND_INTERFACE_VTABLE as u64);
    let tail = flags_full & 1;
    if tail != 0 {
        return call_full(c, BUILTIN_DELETE, [this_full, tail, 0, 0, 0, 0, 0, 0]);
    }
    Ok(UI_SOUND_INTERFACE_VTABLE as u64)
}

// --- UIIcon_ctor_2 / UIIcon_ctor (0x003a4df0, 0x003a4e38). -------------------------------------

/// `UIIcon* UIIcon_ctor_2(UIIcon* self)` (0x3a4df0): `UIObject_ctor(self, 0, 0)`, install the
/// icon vtable at `+8`, then run the sub-object initializer on `self+0x74`. Returns the whole
/// incoming `self`.
pub fn uiicon_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(THING_VTABLE), UI_ICON_VTABLE as u64);
    call_full(
        c,
        UI_SUBOBJECT_INIT,
        [sx(this.wrapping_add(ICON_SUBOBJECT)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

/// `UIIcon* UIIcon_ctor(UIIcon* self, int a1, int a2)` (0x3a4e38): as [`uiicon_ctor_2`], with
/// the caller's whole `a1`/`a2` forwarded to `UIObject_ctor`, then the `-1`/`0` pair stored at
/// `+0x78`/`+0x7c`. Returns the whole incoming `self`.
pub fn uiicon_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(THING_VTABLE), UI_ICON_VTABLE as u64);
    call_full(
        c,
        UI_SUBOBJECT_INIT,
        [sx(this.wrapping_add(ICON_SUBOBJECT)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(ICON_FIELD_78), u64::MAX);
    c.sw(this.wrapping_add(ICON_FIELD_7C), 0);
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cui_vector_set_ui_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_vector_set_ui_data(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_uiicon_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiicon_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_vector_return_self(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_vector_return_self(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_oc1079_ui_engine_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = oc1079_ui_engine_static_init_destroy(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_object_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_object_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_sound_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_sound_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_uiicon_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiicon_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_uiicon_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiicon_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_34c0, a_cui_vector_set_ui_data, "cUIVector_setUIData"),
    (0x003a_4e80, a_uiicon_dtor, "UIIcon_dtor"),
    (0x003a_3f08, a_ui_vector_return_self, "UIVector_ReturnSelf"),
    (
        0x003a_3f48,
        a_oc1079_ui_engine_static_init_destroy,
        "UIEngine_StaticInitDestroy",
    ),
    (0x003a_4900, a_ui_object_ctor_2, "UIObject_ctor_2"),
    (0x003a_4da8, a_ui_sound_base_dtor, "UISound_BaseDtor"),
    (0x003a_4df0, a_uiicon_ctor_2, "UIIcon_ctor_2"),
    (0x003a_4e38, a_uiicon_ctor, "UIIcon_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uivector_2`).
    const GATE: u32 = DATA + 0x4130;
    const MAGIC: u32 = 0x5e28_0016;

    // This module's fixture range: DATA + 0x1740000 .. DATA + 0x1780000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG_ALLOC: u32 = FIX + 0x100;
    const OBJ: u32 = FIX + 0x1000;
    const OTHER: u32 = FIX + 0x2000;
    const ALLOC_BASE: u32 = FIX + 0x4000;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn lane(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_1234_5678,
            2 => 0xffff_ffff_0000_0001,
            _ => full64(r),
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);
        c.bus.write32(CFG_ALLOC, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_object_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_load),
                ssx3_ee::s13::f_0039fe00__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let record = c.g[A1][0];
        let v = fakes::mix(this as u64 ^ record.rotate_left(17) ^ 0x1111);
        c.bus.write32(this.wrapping_add(0x40), v as u32);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let idx = c.bus.read32(CFG_ALLOC);
        c.bus.write32(CFG_ALLOC, idx.wrapping_add(1));
        let ptr = ALLOC_BASE.wrapping_add(idx.wrapping_mul(0x400));
        c.g[V0][0] = 0xdead_beef_0000_0000u64 | ptr as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_dtor),
                ssx3_ee::s13::f_0039fc48__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let flags = c.g[A1][0];
        let v = fakes::mix(this as u64 ^ flags.rotate_left(23) ^ 0x2222);
        c.bus.write32(this.wrapping_add(0x8), v as u32);
        c.bus.write32(this.wrapping_add(0x40), flags as u32);
        c.g[V0][0] = 0xdead_beef_0000_0000u64 | v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_flags_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_flags_ctor),
                ssx3_ee::s13::f_003a6548__generated,
            );
        }
        let a0 = c.g[A0][0];
        let v = fakes::mix(a0 ^ 0x3333);
        c.bus.write32(a0 as u32, v as u32);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_ctor),
                ssx3_ee::s13::f_0039fb30__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let this = a0 as u32;
        let v = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(41) ^ 0x4444);
        c.bus.write32(this.wrapping_add(0x14), v as u32);
        c.bus.write32(this.wrapping_add(0x40), a2 as u32);
        c.bus.write32(this.wrapping_add(0x5c), a1 as u32);
        c.bus.write32(this.wrapping_add(0x8), 0x0049_4bd8);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_subobject_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_subobject_init),
                ssx3_ee::s05::f_0021ccc8__generated,
            );
        }
        let a0 = c.g[A0][0];
        let p = a0 as u32;
        let b = c.bus.read8(p) & 0xf0;
        c.bus.write8(p, b);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let v = fakes::mix(a0 ^ a1.rotate_left(29) ^ 0x5555);
        c.g[V0][0] = 0xdead_beef_0000_0000u64 | v;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
                fake_ui_object_load,
                prev_cell(fake_ui_object_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
                fake_ui_object_dtor,
                prev_cell(fake_ui_object_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6548),
                fake_ui_object_flags_ctor,
                prev_cell(fake_ui_object_flags_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FB30),
                fake_ui_object_ctor,
                prev_cell(fake_ui_object_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0021CCC8),
                fake_ui_subobject_init,
                prev_cell(fake_ui_subobject_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
        };
    }

    // --- cUIVector_setUIData (0x003a34c0). -----------------------------------------------------
    // Branches: fill bit set/clear, record count 0/positive/negative and count word, bits 2..16
    // zero/nonzero (triangle pointer store), 0..3 vertex copies, line allocation size; object and
    // record pointers with noncanonical high halves. Not reached: record/table aliasing.
    pair_u64!(
        old_cui_vector_set_ui_data,
        new_cui_vector_set_ui_data,
        ssx3_ee::s13::f_003a34c0__generated,
        a_cui_vector_set_ui_data
    );

    #[test]
    fn cui_vector_set_ui_data_boundary() {
        fakes::boundary(
            old_cui_vector_set_ui_data,
            new_cui_vector_set_ui_data,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_34c0);
                let this = OBJ + (seed % 8) * 0x20;
                let record = OTHER + (seed % 4) * 0x20;
                fill(c, &mut r, OBJ, 0x200);
                fill(c, &mut r, OTHER, 0x100);
                fill(c, &mut r, ALLOC_BASE, 0x2000);
                let count = match seed % 6 {
                    0 => 0u8,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xff,
                    _ => (seed as u8) & 0x7f,
                };
                put8(c, record + RECORD_COUNT, count);
                let loop_word = match seed % 5 {
                    0 => 0u8,
                    1 => 1,
                    2 => 0x7f,
                    3 => 0x80,
                    _ => (seed * 13) as u8,
                };
                put8(c, record + RECORD_LOOP_WORD, loop_word);
                let fill_word = ((seed / 4) as u8) & 1;
                put8(
                    c,
                    record + RECORD_FILL_BYTE,
                    fill_word | ((r.next_u32() as u8) & 0xfe),
                );
                put32(c, this + VECTOR_FLAGS, r.next_u32());
                let base = ZERO_VECTOR_TABLE;
                put32(c, base, 0x1122_3344 ^ seed);
                put32(c, base + 4, 0x5566_7788 ^ seed);
                put32(c, base + 8, 0x99aa_bbcc ^ seed);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | record as u64;
                c.g[A2][0] = lane(&mut r, seed + 2);
                c.g[A3][0] = lane(&mut r, seed + 3);
            },
        );
    }

    // --- UIIcon_dtor (0x003a4e80). -------------------------------------------------------------
    // Branches: straight-line; whole a1 flags (delete bit and high bits) forwarded to
    // UIObject_dtor, whose fake overwrites the vtable word and returns noncanonical v0.
    pair_u64!(
        old_uiicon_dtor,
        new_uiicon_dtor,
        ssx3_ee::s13::f_003a4e80__generated,
        a_uiicon_dtor
    );

    #[test]
    fn uiicon_dtor_boundary() {
        fakes::boundary(old_uiicon_dtor, new_uiicon_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_4e80);
            let this = OBJ + (seed % 8) * 0x20;
            fill(c, &mut r, OBJ, 0x200);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = lane(&mut r, seed + 1);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UIVector_ReturnSelf (0x003a3f08). -----------------------------------------------------
    // Branch: straight-line varargs leaf; varies self high bits and all spilled integer/float
    // argument lanes. The old body's spill writes below sp are dead scratch (stack window).
    pair_u64!(
        old_ui_vector_return_self,
        new_ui_vector_return_self,
        ssx3_ee::s13::f_003a3f08__generated,
        a_ui_vector_return_self
    );

    #[test]
    fn ui_vector_return_self_boundary() {
        fakes::boundary_mapped(
            old_ui_vector_return_self,
            new_ui_vector_return_self,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_3f08);
                c.g[A0][0] = lane(&mut r, seed);
                for reg in [A1, A2, A3, T0, T1, T2, T3] {
                    c.g[reg][0] = full64(&mut r);
                }
                for f in [12usize, 14, 16, 18] {
                    c.f[f] = r.edge_f32();
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIEngine_StaticInitDestroy (0x003a3f48). ----------------------------------------------
    // Branches: wrong priority (0xfffe, high half only, sign-extended -1), whole-64-bit
    // initialize zero/nonzero, destroy path (vtable store), init path (colour table stores,
    // real UISound_BaseCtor call, 2.0f shadow-offset stores).
    pair_u64!(
        old_oc1079_ui_engine_static_init_destroy,
        new_oc1079_ui_engine_static_init_destroy,
        ssx3_ee::s13::f_003a3f48__generated,
        a_oc1079_ui_engine_static_init_destroy
    );

    #[test]
    fn oc1079_ui_engine_static_init_destroy_boundary() {
        fakes::boundary(
            old_oc1079_ui_engine_static_init_destroy,
            new_oc1079_ui_engine_static_init_destroy,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_3f48);
                let lit = GAME_GP.wrapping_sub(0x2500);
                for i in 0..0x80u32 {
                    put32(c, lit + 4 * i, r.next_u32());
                }
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => 1 + (seed as u64 % 5),
                    2 => 0xdead_beef_0000_0000,
                    _ => 0xffff_ffff_0000_0001,
                };
                c.g[A1][0] = match seed % 6 {
                    0 => 0xfffe,
                    1 => 0xdead_beef_0000_ffff,
                    2 => 0xffff_ffff_ffff_ffff,
                    _ => 0xffff,
                };
            },
        );
    }

    // --- UIObject_ctor_2 (0x003a4900). ---------------------------------------------------------
    // Branches: straight-line; writes both self pointers and the object vtable, then calls the
    // flags constructor on self+0x14; returns whole self with noncanonical high bits.
    pair_u64!(
        old_ui_object_ctor_2,
        new_ui_object_ctor_2,
        ssx3_ee::s13::f_003a4900__generated,
        a_ui_object_ctor_2
    );

    #[test]
    fn ui_object_ctor_2_boundary() {
        fakes::boundary(
            old_ui_object_ctor_2,
            new_ui_object_ctor_2,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_4900);
                let this = OBJ + (seed % 8) * 0x20;
                fill(c, &mut r, OBJ, 0x200);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = lane(&mut r, seed + 1);
                c.g[A2][0] = lane(&mut r, seed + 2);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- UISound_BaseDtor (0x003a4da8). --------------------------------------------------------
    // Branches: flags bit 0 clear (vtable store only, v0 = vtable) vs set (vtable store then
    // operator delete; whole flags high bits masked away).
    pair_u64!(
        old_ui_sound_base_dtor,
        new_ui_sound_base_dtor,
        ssx3_ee::s13::f_003a4da8__generated,
        a_ui_sound_base_dtor
    );

    #[test]
    fn ui_sound_base_dtor_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x003a_4da8);
            let this = OBJ + (seed % 8) * 0x20;
            fill(c, &mut r, OBJ, 0x200);
            let flags = (full64(&mut r) & !1) | (seed & 1) as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(old_ui_sound_base_dtor, new_ui_sound_base_dtor, 32, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_ui_sound_base_dtor,
            new_ui_sound_base_dtor,
            32,
            1,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
        // A null object: the body does not test for it, the vtable goes to address 0 and the
        // deletion is called (which comes back or not).
        let null = |c: &mut Cpu, seed: u32| {
            setup(c, seed);
            c.g[A0][0] = 0;
            c.g[A1][0] = 1;
        };
        fakes::boundary(old_ui_sound_base_dtor, new_ui_sound_base_dtor, 1, &null);
        fakes::boundary_mapped_every_stop(
            old_ui_sound_base_dtor,
            new_ui_sound_base_dtor,
            1,
            &null,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // --- UIIcon_ctor_2 (0x003a4df0). -----------------------------------------------------------
    // Branches: straight-line; UIObject_ctor(this,0,0), icon vtable at +8 (over the fake's
    // marker), sub-object init at this+0x74; returns whole self.
    pair_u64!(
        old_uiicon_ctor_2,
        new_uiicon_ctor_2,
        ssx3_ee::s13::f_003a4df0__generated,
        a_uiicon_ctor_2
    );

    #[test]
    fn uiicon_ctor_2_boundary() {
        fakes::boundary(old_uiicon_ctor_2, new_uiicon_ctor_2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_4df0);
            let this = OBJ + (seed % 8) * 0x20;
            fill(c, &mut r, OBJ, 0x200);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = lane(&mut r, seed + 1);
            c.g[A2][0] = lane(&mut r, seed + 2);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UIIcon_ctor (0x003a4e38). -------------------------------------------------------------
    // Branches: straight-line; whole a1/a2 forwarded to UIObject_ctor, icon vtable, sub-object
    // init, then -1/0 at +0x78/+0x7c; returns whole self.
    pair_u64!(
        old_uiicon_ctor,
        new_uiicon_ctor,
        ssx3_ee::s13::f_003a4e38__generated,
        a_uiicon_ctor
    );

    #[test]
    fn uiicon_ctor_boundary() {
        fakes::boundary(old_uiicon_ctor, new_uiicon_ctor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_4e38);
            let this = OBJ + (seed % 8) * 0x20;
            fill(c, &mut r, OBJ, 0x200);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = lane(&mut r, seed + 1);
            c.g[A2][0] = lane(&mut r, seed + 2);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

//! The gcc 2.9x C++ RTTI runtime and the std exception classes, native
//! (`docs/plans/single-loop.md`, cluster n4, unit "rtti").
//!
//! Replaces, from `target/gate/native/n4/list-n4-rtti-1.txt`: `__throw_type_match`, the
//! `exception` / `bad_exception` / `bad_typeid` / `bad_cast` constructors and destructors,
//! `exception::what` (the slot call), the `type_info` members (`name`, `operator==`, `!=`,
//! `before`, constructor, destructor) and the four RCMP/codec `__tf*` type-info getters.
//!
//! Kept on purpose:
//! - Object layouts stay in guest RAM: a `type_info` is `{ const char *name; vtable }`, the other
//!   classes hold their vtable pointer at `+0`; the vtable addresses and the type-info registry
//!   slots are the game's data (named constants below).
//! - `operator delete` (`__builtin_delete`, 0x317e50), `strcmp`, `__rtti_user` and `__rtti_si`
//!   stay `gcall`s by address (their call logs are compared by the tests); `type_info::operator!=`
//!   calls `operator==` by address, as the old body did.
//!
//! List n4-rtti-3 adds the `__rtti_class` / `__rtti_ptr` builders, the three type-info constructors,
//! the `dcast` family (`__si_type_info_dcast`, `__class_type_info_dcast`), `__is_pointer`,
//! `__throw_type_match_rtti` and the pointer/attr/func/ptmf/builtin getters and destructors;
//! `__dynamic_cast` stays a `gcall` by address (a scripted fake in the tests).
//!
//! Not reproduced on purpose: cycle charges, stack frames and the saved registers.
//! Every function returns what the old body left in `v0` (a destructor: the vtable word, or
//! `operator delete`'s result when it deleted).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `operator delete(void *)` (`__builtin_delete`).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
#[cfg(test)]
const STRCMP: u32 = 0x0041_65a8;
const TYPE_INFO_EQ: u32 = 0x0041_4b98;

// --- Guest data. -------------------------------------------------------------------------------

/// Vtable words the constructors install (the dtors of the exception family all install
/// `exception`'s).
const VT_EXCEPTION: u32 = 0x004a_0000 - 0x6748;
const VT_BAD_EXCEPTION: u32 = 0x004a_0000 - 0x6760;
const VT_BAD_TYPEID: u32 = 0x004a_0000 - 0x65e8;
const VT_BAD_CAST: u32 = 0x004a_0000 - 0x65d0;
const VT_TYPE_INFO: u32 = 0x004a_0000 - 0x65b8;

/// `type_info`: the mangled-name pointer at `+0`, the vtable at `+4`.
const TI_NAME: u32 = 0;
const TI_VTABLE: u32 = 4;
/// `exception::what` is vtable slot 1: a plain function pointer at `vtable + 4`.
const EXC_WHAT_SLOT: u32 = 4;

/// Registry slots of the RCMP/codec type infos (built on first use) and the mangled names
/// handed to `__rtti_user`.
const NAME_BASE: u32 = 0x0049_0000;
const SLOT_BASE: u32 = 0x004a_0000;
const SLOT_CODEC: u32 = SLOT_BASE + 0x5ba0;
const SLOT_DECODER: u32 = SLOT_BASE + 0x5b90;
const SLOT_RCMP_SYSTEM: u32 = SLOT_BASE + 0x5b98;
const NAME_CODEC: u32 = NAME_BASE + 0x5410;
const NAME_DECODER: u32 = NAME_BASE + 0x53d8;
const NAME_RCMP_SYSTEM: u32 = NAME_BASE + 0x53c0;
/// `PS2_SONY_CODEC_INTERNAL`'s type info (a `__rtti_si` object in `.bss`) and its name.
const TI_SONY_CODEC: u32 = 0x0054_0000 - 0x1600;
const NAME_SONY_CODEC: u32 = NAME_BASE + 0x5420;

// --- Helpers. ----------------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Exception classes. --------------------------------------------------------------------------

/// `void *__throw_type_match(const char *a, const char *b, void *c)` (0x4103d8):
/// `strcmp(a, b) == 0 ? c : 0`.
pub fn throw_type_match(c: &mut Cpu, a: u32, b: u32, ptr: u32) -> R<u32> {
    Ok(if ssx3_game_libc::mem::call_strcmp(c, a, b)? == 0 {
        ptr
    } else {
        0
    })
}

/// `const char *exception::what() const` (0x412e10): call the `what` slot (`*(*ex + 4)`) and
/// return the string pointer the call's result points at.
pub fn exception_what(c: &mut Cpu, ex: u32) -> R<u32> {
    let vt = c.lw(ex) as u32;
    let f = c.lw(vt.wrapping_add(EXC_WHAT_SLOT)) as u32;
    let r = gcall(c, f, [ex])?;
    Ok(c.lw(r) as u32)
}

/// The shared destructor body: install `vtable` at `this`, then `operator delete(this)` when
/// the low bit of `flags` says the object is heap-owned.
fn exception_family_dtor(c: &mut Cpu, this: u32, flags: u32, vtable: u32) -> R<u32> {
    c.sw(this, vtable as u64);
    if flags & 1 != 0 {
        return gcall(c, BUILTIN_DELETE, [this, 1]);
    }
    Ok(vtable)
}

/// `bad_exception::~bad_exception(int)` (0x412e38): installs `exception`'s vtable, as the old
/// body did.
pub fn bad_exception_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    exception_family_dtor(c, this, flags, VT_EXCEPTION)
}

/// `exception::~exception(int)` (0x412ed0).
pub fn exception_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    exception_family_dtor(c, this, flags, VT_EXCEPTION)
}

/// `bad_typeid::~bad_typeid(int)` (0x415088): installs `exception`'s vtable, as the old body did.
pub fn bad_typeid_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    exception_family_dtor(c, this, flags, VT_EXCEPTION)
}

/// `bad_cast::~bad_cast(int)` (0x415120): installs `exception`'s vtable, as the old body did.
pub fn bad_cast_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    exception_family_dtor(c, this, flags, VT_EXCEPTION)
}

/// Install `vtable` at `this`; the constructor returns `this`.
fn vtable_ctor(c: &mut Cpu, this: u32, vtable: u32) -> u32 {
    c.sw(this, vtable as u64);
    this
}

/// `bad_exception::bad_exception(void)` (0x412e68).
pub fn bad_exception_ctor(c: &mut Cpu, this: u32) -> u32 {
    vtable_ctor(c, this, VT_BAD_EXCEPTION)
}

/// `exception::exception(void)` (0x412f00).
pub fn exception_ctor(c: &mut Cpu, this: u32) -> u32 {
    vtable_ctor(c, this, VT_EXCEPTION)
}

/// `bad_typeid::bad_typeid(void)` (0x4150b8).
pub fn bad_typeid_ctor(c: &mut Cpu, this: u32) -> u32 {
    vtable_ctor(c, this, VT_BAD_TYPEID)
}

/// `bad_cast::bad_cast(void)` (0x415150).
pub fn bad_cast_ctor(c: &mut Cpu, this: u32) -> u32 {
    vtable_ctor(c, this, VT_BAD_CAST)
}

// --- type_info. ----------------------------------------------------------------------------------

/// `type_info::~type_info(int)` (0x414b68): install the `type_info` vtable at `+4`, then
/// `operator delete` when `flags & 1`.
pub fn type_info_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    c.sw(this.wrapping_add(TI_VTABLE), VT_TYPE_INFO as u64);
    if flags & 1 != 0 {
        return gcall(c, BUILTIN_DELETE, [this, 1]);
    }
    Ok(VT_TYPE_INFO)
}

/// `bool type_info::operator==(const type_info &) const` (0x414b98): pointer identity, else
/// the mangled names compare equal with `strcmp`.
pub fn type_info_eq(c: &mut Cpu, this: u32, other: u32) -> R<u32> {
    if this == other {
        return Ok(1);
    }
    let a = c.lw(this.wrapping_add(TI_NAME)) as u32;
    let b = c.lw(other.wrapping_add(TI_NAME)) as u32;
    Ok((ssx3_game_libc::mem::call_strcmp(c, a, b)? == 0) as u32)
}

/// `bool type_info::operator!=(const type_info &) const` (0x4151b8): `!(*this == other)`.
pub fn type_info_ne(c: &mut Cpu, this: u32, other: u32) -> R<u32> {
    Ok(call_type_info_eq(c, this, other)? ^ 1)
}

/// `const char *type_info::name() const` (0x4151d8).
pub fn type_info_name(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(TI_NAME)) as u32
}

/// `type_info::type_info(const char *)` (0x4151e0): the name at `+0`, the vtable at `+4`.
pub fn type_info_ctor(c: &mut Cpu, this: u32, name: u32) -> u32 {
    c.sw(this.wrapping_add(TI_NAME), name as u64);
    c.sw(this.wrapping_add(TI_VTABLE), VT_TYPE_INFO as u64);
    this
}

/// `bool type_info::before(const type_info &) const` (0x415238): `strcmp(names) < 0`, as the
/// sign bit.
pub fn type_info_before(c: &mut Cpu, this: u32, other: u32) -> R<u32> {
    let a = c.lw(this.wrapping_add(TI_NAME)) as u32;
    let b = c.lw(other.wrapping_add(TI_NAME)) as u32;
    Ok(ssx3_game_libc::mem::call_strcmp(c, a, b)? >> 31)
}

// --- RCMP type_info getters. -----------------------------------------------------------------------

/// Shared body of the single-base getters: the registry `slot` is built with
/// `__rtti_user(slot, name)` when nothing installed it yet; the result is the slot's address.
fn tf_single_base(c: &mut Cpu, slot: u32, name: u32) -> R<u32> {
    if c.lw(slot) == 0 {
        call_rtti_user(c, slot, name)?;
    }
    Ok(slot)
}

/// `const type_info& __tfQ24RCMP5CODEC(void)` (0x42e2b0).
pub fn tfq24rcmp5codec(c: &mut Cpu) -> R<u32> {
    tf_single_base(c, SLOT_CODEC, NAME_CODEC)
}

/// `const type_info& __tfQ24RCMP7DECODER(void)` (0x42e458).
pub fn tfq24rcmp7decoder(c: &mut Cpu) -> R<u32> {
    tf_single_base(c, SLOT_DECODER, NAME_DECODER)
}

/// `const type_info& __tfQ24RCMP11RCMP_SYSTEM(void)` (0x42e4c8).
pub fn tfq24rcmp11rcmp_system(c: &mut Cpu) -> R<u32> {
    tf_single_base(c, SLOT_RCMP_SYSTEM, NAME_RCMP_SYSTEM)
}

/// `const type_info& __tf23PS2_SONY_CODEC_INTERNAL(void)` (0x42e200): built on first use (its
/// first word still null) as a single-inheritance type info on `RCMP::CODEC`'s, which is itself
/// built first when missing.
pub fn tf23ps2_sony_codec_internal(c: &mut Cpu) -> R<u32> {
    if c.lw(TI_SONY_CODEC) == 0 {
        if c.lw(SLOT_CODEC) == 0 {
            call_rtti_user(c, SLOT_CODEC, NAME_CODEC)?;
        }
        call_rtti_si(c, TI_SONY_CODEC, NAME_SONY_CODEC, SLOT_CODEC)?;
    }
    Ok(TI_SONY_CODEC)
}

// --- Type-info builders and the lazy `__tf*` singletons (list n4-rtti-2). -----------------------

/// Vtable words `__rtti_si` / `__rtti_user` / `__tfv` install.
const VT_SI: u32 = 0x004a_0000 - 0x6618;
const VT_USER: u32 = 0x004a_0000 - 0x6600;
const VT_VOID_A: u32 = 0x004a_0000 - 0x6458;
const VT_VOID_B: u32 = 0x004a_0000 - 0x6520;
/// The `void` type info (`__tfv`), a guarded object in `.bss`.
const TI_VOID: u32 = 0x0045_0000 + 0x4158;

/// Lazy singleton getters by address (`pre` runs first to build the base class's type info).
const TF9_EXCEPTION: u32 = 0x0041_2f18;
const TF9_TYPE_INFO: u32 = 0x0041_51f8;
const TF16_USER_TYPE_INFO: u32 = 0x0041_5018;

/// `void __rtti_si(void *obj, int name, int base)` (0x414c00): a single-inheritance type info:
/// name at `+0`, the `__si_type_info` vtable at `+4`, the base at `+8`. Nothing when `obj` is
/// null. The result is what the old body left in `v0`.
pub fn rtti_si(c: &mut Cpu, obj: u32, name: u32, base: u32) -> u32 {
    if obj == 0 {
        return 0x004a_0000;
    }
    c.sw(obj.wrapping_add(8), base as u64);
    c.sw(obj, name as u64);
    c.sw(obj.wrapping_add(4), VT_SI as u64);
    VT_SI
}

/// `void __rtti_user(void *obj, int name)` (0x414c20): a user type info: name at `+0`, the
/// `__user_type_info` vtable at `+4`.
pub fn rtti_user(c: &mut Cpu, obj: u32, name: u32) -> u32 {
    if obj == 0 {
        return 0x004a_0000;
    }
    c.sw(obj, name as u64);
    c.sw(obj.wrapping_add(4), VT_USER as u64);
    VT_USER
}

/// `void *__user_type_info::dcast(const type_info &want, int, void *, void *obj)` (0x414c40):
/// `*this == want ? obj : 0` (`type_info::operator==` by address).
pub fn user_type_info_dcast(c: &mut Cpu, this: u32, want: u32, obj: u32) -> R<u32> {
    Ok(if call_type_info_eq(c, this, want)? != 0 {
        obj
    } else {
        0
    })
}

/// A class's lazy type-info singleton: when the object's first word is still null, build the
/// base's first (`pre`, a getter called by address), then `__rtti_si(obj, name, base)` or, with
/// no base, `__rtti_user(obj, name)`. The result is the object's address.
fn lazy_type_info(c: &mut Cpu, obj: u32, pre: Option<u32>, name: u32, base: Option<u32>) -> R<u32> {
    if c.lw(obj) == 0 {
        if let Some(pre) = pre {
            gcall(c, pre, &[][..])?;
        }
        match base {
            Some(base) => call_rtti_si(c, obj, name, base)?,
            None => call_rtti_user(c, obj, name)?,
        };
    }
    Ok(obj)
}

/// `type_info &__tf13bad_exception(void)` (0x412e80).
pub fn tf13bad_exception(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea10,
        Some(TF9_EXCEPTION),
        0x0049_98d0,
        Some(0x004a_5ba8),
    )
}

/// `__tf9exception` (0x412f18): the root of the exception family.
pub fn tf9exception(c: &mut Cpu) -> R<u32> {
    lazy_type_info(c, 0x004a_5ba8, None, 0x0049_98e0, None)
}

/// `__tf9type_info` (0x4151f8): the root of the type infos.
pub fn tf9type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(c, 0x004a_5bb0, None, 0x0049_9ac0, None)
}

/// `__tf16__user_type_info` (0x415018).
pub fn tf16_user_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea40,
        Some(TF9_TYPE_INFO),
        0x0049_9a88,
        Some(0x004a_5bb0),
    )
}

/// `__tf17__class_type_info` (0x414f00).
pub fn tf17_class_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea60,
        Some(TF16_USER_TYPE_INFO),
        0x0049_9a58,
        Some(0x0053_ea40),
    )
}

/// `__tf14__si_type_info` (0x414f90).
pub fn tf14_si_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea50,
        Some(TF16_USER_TYPE_INFO),
        0x0049_9a70,
        Some(0x0053_ea40),
    )
}

/// `__tf10bad_typeid` (0x4150d0).
pub fn tf10bad_typeid(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea20,
        Some(TF9_EXCEPTION),
        0x0049_9aa0,
        Some(0x004a_5ba8),
    )
}

/// `__tf8bad_cast` (0x415168).
pub fn tf8bad_cast(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea30,
        Some(TF9_EXCEPTION),
        0x0049_9ab0,
        Some(0x004a_5ba8),
    )
}

/// `__tf17__array_type_info` (0x415ca8).
pub fn tf17_array_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_eaa0,
        Some(TF9_TYPE_INFO),
        0x0049_9bd8,
        Some(0x004a_5bb0),
    )
}

/// `__tf16__ptmd_type_info` (0x415d18).
pub fn tf16_ptmd_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_eac0,
        Some(TF9_TYPE_INFO),
        0x0049_9bf0,
        Some(0x004a_5bb0),
    )
}

/// `void *__tfv(void)` (0x4158f0): the `void` type info, filled on first use (name word still
/// null); the result is its address.
pub fn tfv(c: &mut Cpu) -> u32 {
    if c.lw(TI_VOID) == 0 {
        c.sw(TI_VOID.wrapping_add(4), VT_VOID_A as u64);
        c.sw(TI_VOID, VT_VOID_B as u64);
    }
    TI_VOID
}

/// The `__class_type_info` / `__si_type_info` / `__user_type_info` / `__array_type_info`
/// destructors (0x414f50, 0x414fe0, 0x415068, 0x415cf8): all just `type_info::~type_info`
/// (called by address) with the same arguments.
pub fn type_info_subclass_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    call_type_info_dtor(c, this, flags)
}

// --- Builders, dynamic-cast helpers and the pointer/attr/func getters (list n4-rtti-3). ------------

/// Vtable words `__rtti_class` / `__class_type_info` constructor / `__rtti_ptr` install.
const VT_CLASS: u32 = 0x004a_0000 - 0x6630;
const VT_PTR: u32 = 0x004a_0000 - 0x6438;

/// `__dynamic_cast` (0x415840) stays a `gcall` by address.
const DYNAMIC_CAST: u32 = 0x0041_5840;
/// The `__tf*` getters whose function addresses `__dynamic_cast` takes as the target type.
const TF16_FUNC_TYPE_INFO: u32 = 0x0041_5df8;
const TF16_ATTR_TYPE_INFO: u32 = 0x0041_5ed8;
const TF19_POINTER_TYPE_INFO: u32 = 0x0041_5f48;

/// `__class_type_info` layout: the bases table at `+8`, its length at `+0xc`; a base entry is
/// `{ type_info *type; unsigned flags }` (`flags >> 30 == 1`: public, bit 29: virtual, the low
/// 29 bits: the offset). `__pointer_type_info` / `__attr_type_info`: the pointee at `+8`, the
/// qualifier bits (1 const, 2 volatile) at `+0xc`.
const CT_BASES: u32 = 8;
const CT_COUNT: u32 = 0xc;
const PT_TYPE: u32 = 8;
const AT_ATTR: u32 = 0xc;
/// The `dcast` vtable slot: `{ short delta; short; fn }` at `vtable + 0x10`.
const DCAST_SLOT: u32 = 0x10;

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `gcall` with the fifth and sixth argument registers (`t0`, `t1`) set.
fn gcall6(c: &mut Cpu, f: u32, a: [u32; 4], t0: u32, t1: u32) -> R<u32> {
    c.g[T0][0] = ssx3_ee_rt::cpu::sx(t0);
    c.g[T1][0] = ssx3_ee_rt::cpu::sx(t1);
    gcall(c, f, a)
}

/// `ti->dcast(a1, a2, a3, t0, t1)`: the virtual call through the `dcast` slot of the type info's
/// vtable (`this` adjusted by the slot's delta).
fn dcast_call(c: &mut Cpu, ti: u32, a: [u32; 3], t0: u32, t1: u32) -> R<u32> {
    let vt = rd(c, ti.wrapping_add(TI_VTABLE));
    let delta = c.lh(vt.wrapping_add(DCAST_SLOT)) as u32;
    let f = rd(c, vt.wrapping_add(DCAST_SLOT + 4));
    gcall6(c, f, [ti.wrapping_add(delta), a[0], a[1], a[2]], t0, t1)
}

/// `dynamic_cast<T *>(obj)` of a type info to the class whose getter is `to`: null stays null,
/// else `__dynamic_cast(from, to, 1, obj + delta, __tf9type_info, obj)` with `from` and `delta`
/// from the object's vtable slot 0.
fn dyn_cast(c: &mut Cpu, obj: u32, to: u32) -> R<u32> {
    if obj == 0 {
        return Ok(0);
    }
    let vt = rd(c, obj.wrapping_add(TI_VTABLE));
    let delta = c.lh(vt) as u32;
    let from = rd(c, vt.wrapping_add(4));
    gcall6(
        c,
        DYNAMIC_CAST,
        [from, to, 1, obj.wrapping_add(delta)],
        TF9_TYPE_INFO,
        obj,
    )
}

/// Strip a cv-qualifier type info: `(the unqualified type, the qualifier bits)`.
fn strip_attr(c: &mut Cpu, ti: u32) -> R<(u32, u32)> {
    let a = dyn_cast(c, ti, TF16_ATTR_TYPE_INFO)?;
    Ok(if a != 0 {
        (
            rd(c, a.wrapping_add(PT_TYPE)),
            rd(c, a.wrapping_add(AT_ATTR)),
        )
    } else {
        (ti, 0)
    })
}

/// `void __rtti_class(void *obj, int name, int base_table, int count)` (0x414bd8): the
/// `__class_type_info` vtable at `+4`, the name at `+0`, the table at `+8`, its length at
/// `+0xc`; nothing when `obj` is null. The result is what the old body left in `v0`.
pub fn rtti_class(c: &mut Cpu, obj: u32, name: u32, bases: u32, count: u32) -> u32 {
    if obj == 0 {
        return 0x004a_0000;
    }
    c.sw(obj.wrapping_add(CT_COUNT), count as u64);
    c.sw(obj, name as u64);
    c.sw(obj.wrapping_add(TI_VTABLE), VT_CLASS as u64);
    c.sw(obj.wrapping_add(CT_BASES), bases as u64);
    VT_CLASS
}

/// `void *__rtti_ptr(void *obj, int name, int pointee)` (0x415778): the `__pointer_type_info`
/// vtable at `+4`, the name at `+0`, the pointee at `+8`; nothing when `obj` is null.
pub fn rtti_ptr(c: &mut Cpu, obj: u32, name: u32, pointee: u32) -> u32 {
    if obj == 0 {
        return 0x004a_0000;
    }
    c.sw(obj.wrapping_add(PT_TYPE), pointee as u64);
    c.sw(obj, name as u64);
    c.sw(obj.wrapping_add(TI_VTABLE), VT_PTR as u64);
    VT_PTR
}

/// `__class_type_info::__class_type_info(name, bases, count)` (0x414ee0); returns `this`.
pub fn class_type_info_ctor(c: &mut Cpu, this: u32, name: u32, bases: u32, count: u32) -> u32 {
    c.sw(this, name as u64);
    c.sw(this.wrapping_add(TI_VTABLE), VT_CLASS as u64);
    c.sw(this.wrapping_add(CT_BASES), bases as u64);
    c.sw(this.wrapping_add(CT_COUNT), count as u64);
    this
}

/// `__si_type_info::__si_type_info(name, base)` (0x414f70); returns `this`.
pub fn si_type_info_ctor(c: &mut Cpu, this: u32, name: u32, base: u32) -> u32 {
    c.sw(this, name as u64);
    c.sw(this.wrapping_add(TI_VTABLE), VT_SI as u64);
    c.sw(this.wrapping_add(8), base as u64);
    this
}

/// `__user_type_info::__user_type_info(name)` (0x415000); returns `this`.
pub fn user_type_info_ctor(c: &mut Cpu, this: u32, name: u32) -> u32 {
    c.sw(this, name as u64);
    c.sw(this.wrapping_add(TI_VTABLE), VT_USER as u64);
    this
}

/// `void *__si_type_info::dcast(want, pub, obj, sub, subp)` (0x414c70): `*this == want ?
/// obj : base->dcast(want, pub, obj, sub, subp)` with the base at `+8`.
pub fn si_type_info_dcast(
    c: &mut Cpu,
    this: u32,
    want: u32,
    public: u32,
    obj: u32,
    sub: u32,
    subp: u32,
) -> R<u32> {
    if call_type_info_eq(c, this, want)? != 0 {
        return Ok(obj);
    }
    let base = rd(c, this.wrapping_add(8));
    dcast_call(c, base, [want, public, obj], sub, subp)
}

/// `void *__class_type_info::dcast(desired, pub, obj, sub, subp)` (0x414d08): `*this ==
/// desired ? obj`, else the result of casting through each base (a public one only when `pub`),
/// the first hit kept; two different hits are resolved with `sub` (the sub-object the caller
/// wants): ambiguous (0) unless exactly one of them is `subp` after casting to `sub`.
pub fn class_type_info_dcast(
    c: &mut Cpu,
    this: u32,
    desired: u32,
    public: u32,
    obj: u32,
    sub: u32,
    subp: u32,
) -> R<u32> {
    if call_type_info_eq(c, this, desired)? != 0 {
        return Ok(obj);
    }
    let mut found = 0;
    if rd(c, this.wrapping_add(CT_COUNT)) != 0 {
        let mut i: u32 = 0;
        loop {
            let ent = rd(c, this.wrapping_add(CT_BASES)).wrapping_add(8 * i);
            'entry: {
                let flags = rd(c, ent.wrapping_add(4));
                if public != 0 && flags >> 30 != 1 {
                    break 'entry;
                }
                let mut at = obj.wrapping_add(flags & 0x1fff_ffff);
                if (flags >> 29) & 1 != 0 {
                    at = rd(c, at);
                }
                let base = rd(c, ent);
                let hit = dcast_call(c, base, [desired, public, at], sub, subp)?;
                if hit == 0 {
                    break 'entry;
                }
                if found == 0 {
                    found = hit;
                    break 'entry;
                }
                if found == hit {
                    break 'entry;
                }
                if sub == 0 {
                    return Ok(0);
                }
                let r1 = dcast_call(c, desired, [sub, 1, found], 0, 0)?;
                let r2 = dcast_call(c, desired, [sub, 1, hit], 0, 0)?;
                if r1 == r2 {
                    return Ok(0);
                }
                if r1 == subp {
                    break 'entry;
                }
                found = hit;
                if r2 != subp {
                    return Ok(0);
                }
            }
            i = i.wrapping_add(1);
            if (i as i32) >= rd(c, this.wrapping_add(CT_COUNT)) as i32 {
                break;
            }
        }
    }
    Ok(found)
}

/// `bool __is_pointer(const type_info *)` (0x415728): whether the type info is a
/// `__pointer_type_info` (`__dynamic_cast` on it; null is not).
pub fn is_pointer(c: &mut Cpu, ti: u32) -> R<u32> {
    let r = dyn_cast(c, ti, TF19_POINTER_TYPE_INFO)?;
    Ok(((r as i32) > 0) as u32)
}

/// `void *__throw_type_match_rtti(catch_type, throw_type, objptr)` (0x415260): whether a thrown
/// object can be caught by a handler of another type; the object pointer to bind, or 0.
/// Equal types match as they are. A class throw type is cast with its `dcast` (public bases
/// only). A pointer throw type needs a pointer catch type: the cv-qualifiers of both pointees
/// are stripped and the handler may not drop const or volatile; equal pointees match, a `void`
/// pointee catches any non-function pointee, a class pointee is cast with `dcast`, and
/// multi-level pointers are compared level by level (a level may add a qualifier only when
/// every level above is const).
pub fn throw_type_match_rtti_2(c: &mut Cpu, catch_t: u32, thrown: u32, objptr: u32) -> R<u32> {
    if call_type_info_eq(c, catch_t, thrown)? != 0 {
        return Ok(objptr);
    }
    let user = dyn_cast(c, thrown, TF16_USER_TYPE_INFO)?;
    if user != 0 {
        return dcast_call(c, user, [catch_t, 1, objptr], 0, 0);
    }
    let fr = dyn_cast(c, thrown, TF19_POINTER_TYPE_INFO)?;
    if fr == 0 {
        return Ok(0);
    }
    let to = dyn_cast(c, catch_t, TF19_POINTER_TYPE_INFO)?;
    if to == 0 {
        return Ok(0);
    }
    let subfr = rd(c, fr.wrapping_add(PT_TYPE));
    let subto = rd(c, to.wrapping_add(PT_TYPE));
    let (mut subfr, mut cvfrom) = strip_attr(c, subfr)?;
    let (mut subto, mut cvto) = strip_attr(c, subto)?;
    // The handler may not drop const or volatile.
    if (cvto & 1) < (cvfrom & 1) || (cvto & 2) < (cvfrom & 2) {
        return Ok(0);
    }
    if call_type_info_eq(c, subto, subfr)? != 0 {
        return Ok(objptr);
    }
    let void = call_tfv(c)?;
    if call_type_info_eq(c, subto, void)? != 0
        && (subfr == 0 || dyn_cast(c, subfr, TF16_FUNC_TYPE_INFO)? == 0)
    {
        return Ok(objptr);
    }
    let user = dyn_cast(c, subfr, TF16_USER_TYPE_INFO)?;
    if user != 0 {
        return dcast_call(c, user, [subto, 1, objptr], 0, 0);
    }
    // Multi-level pointer conversion.
    let pfr = dyn_cast(c, subfr, TF19_POINTER_TYPE_INFO)?;
    if pfr == 0 {
        return Ok(0);
    }
    let pto = dyn_cast(c, subto, TF19_POINTER_TYPE_INFO)?;
    if pto == 0 {
        return Ok(0);
    }
    let mut constp = cvto & 1 != 0;
    subto = rd(c, pto.wrapping_add(PT_TYPE));
    subfr = rd(c, pfr.wrapping_add(PT_TYPE));
    loop {
        (subfr, cvfrom) = strip_attr(c, subfr)?;
        (subto, cvto) = strip_attr(c, subto)?;
        if (cvto & 1) < (cvfrom & 1) || (cvto & 2) < (cvfrom & 2) {
            return Ok(0);
        }
        if !constp && ((cvfrom & 1) < (cvto & 1) || (cvfrom & 2) < (cvto & 2)) {
            return Ok(0);
        }
        if call_type_info_eq(c, subto, subfr)? != 0 {
            return Ok(objptr);
        }
        let pto = dyn_cast(c, subto, TF19_POINTER_TYPE_INFO)?;
        let pfr = dyn_cast(c, subfr, TF19_POINTER_TYPE_INFO)?;
        if pto == 0 || pfr == 0 {
            return Ok(0);
        }
        if cvto & 1 == 0 {
            constp = false;
        }
        subto = rd(c, pto.wrapping_add(PT_TYPE));
        subfr = rd(c, pfr.wrapping_add(PT_TYPE));
    }
}

/// `__tf16__ptmf_type_info` (0x415d88).
pub fn tf16_ptmf_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea90,
        Some(TF9_TYPE_INFO),
        0x0049_9c08,
        Some(0x004a_5bb0),
    )
}

/// `__tf16__func_type_info` (0x415df8).
pub fn tf16_func_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea70,
        Some(TF9_TYPE_INFO),
        0x0049_9c20,
        Some(0x004a_5bb0),
    )
}

/// `__tf19__builtin_type_info` (0x415e68).
pub fn tf19_builtin_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ead0,
        Some(TF9_TYPE_INFO),
        0x0049_9c38,
        Some(0x004a_5bb0),
    )
}

/// `__tf16__attr_type_info` (0x415ed8).
pub fn tf16_attr_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_ea80,
        Some(TF9_TYPE_INFO),
        0x0049_9c50,
        Some(0x004a_5bb0),
    )
}

/// `__tf19__pointer_type_info` (0x415f48).
pub fn tf19_pointer_type_info(c: &mut Cpu) -> R<u32> {
    lazy_type_info(
        c,
        0x0053_eab0,
        Some(TF9_TYPE_INFO),
        0x0049_9c68,
        Some(0x004a_5bb0),
    )
}

// --- Builders, the dynamic cast and the fundamental type infos (lists n4-rtti-4 and n4-rtti-5). --

/// Vtable words of the `__rtti_attr` / `__rtti_func` / `__rtti_ptmf` / `__rtti_ptmd` /
/// `__rtti_array` builders.
const VT_ATTR: u32 = 0x004a_0000 - 0x6448;
const VT_FUNC: u32 = 0x004a_0000 - 0x6468;
const VT_PTMF: u32 = 0x004a_0000 - 0x6478;
const VT_PTMD: u32 = 0x004a_0000 - 0x6488;
const VT_ARRAY: u32 = 0x004a_0000 - 0x6498;

/// A builder that only sets the name and the vtable; nothing when `obj` is null. The result is
/// what the old body left in `v0`.
fn rtti_simple(c: &mut Cpu, obj: u32, name: u32, vtable: u32) -> u32 {
    if obj == 0 {
        return 0x004a_0000;
    }
    c.sw(obj, name as u64);
    c.sw(obj.wrapping_add(TI_VTABLE), vtable as u64);
    vtable
}

/// `void __rtti_attr(void *obj, int name, int attr, int type)` (0x415798): an
/// `__attr_type_info`: the qualifier bits at `+0xc`, the type at `+8`.
pub fn rtti_attr(c: &mut Cpu, obj: u32, name: u32, attr: u32, ty: u32) -> u32 {
    if obj == 0 {
        return 0x004a_0000;
    }
    c.sw(obj.wrapping_add(AT_ATTR), attr as u64);
    c.sw(obj, name as u64);
    c.sw(obj.wrapping_add(TI_VTABLE), VT_ATTR as u64);
    c.sw(obj.wrapping_add(PT_TYPE), ty as u64);
    VT_ATTR
}

/// `__rtti_func(obj, name)` (0x4157c0): a `__func_type_info`.
pub fn rtti_func(c: &mut Cpu, obj: u32, name: u32) -> u32 {
    rtti_simple(c, obj, name, VT_FUNC)
}

/// `__rtti_ptmf(obj, name)` (0x4157e0): a `__ptmf_type_info`.
pub fn rtti_ptmf(c: &mut Cpu, obj: u32, name: u32) -> u32 {
    rtti_simple(c, obj, name, VT_PTMF)
}

/// `__rtti_ptmd(obj, name)` (0x415800): a `__ptmd_type_info`.
pub fn rtti_ptmd(c: &mut Cpu, obj: u32, name: u32) -> u32 {
    rtti_simple(c, obj, name, VT_PTMD)
}

/// `__rtti_array(obj, name)` (0x415820): an `__array_type_info`.
pub fn rtti_array(c: &mut Cpu, obj: u32, name: u32) -> u32 {
    rtti_simple(c, obj, name, VT_ARRAY)
}

/// `void *__dynamic_cast(type_info &(*from)(), type_info &(*to)(), int require_public,
/// void *address, type_info &(*sub)(), void *subptr)` (0x415840): get the three type infos
/// (the getters, called by address, `from` first), then call the `dcast` slot of `from`'s vtable
/// with `this` adjusted by the slot's delta (the delta is read before the second getter runs,
/// the function after the third, as the old body did). The result is the slot function's.
pub fn dynamic_cast(
    c: &mut Cpu,
    from: u32,
    to: u32,
    require_public: u32,
    address: u32,
    sub: u32,
    subptr: u32,
) -> R<u32> {
    let from_ti = gcall(c, from, &[][..])?;
    let slot = rd(c, from_ti.wrapping_add(TI_VTABLE)).wrapping_add(DCAST_SLOT);
    let delta = c.lh(slot) as u32;
    let to_ti = gcall(c, to, &[][..])?;
    let sub_ti = gcall(c, sub, &[][..])?;
    let f = rd(c, slot.wrapping_add(4));
    gcall6(
        c,
        f,
        [from_ti.wrapping_add(delta), to_ti, require_public, address],
        sub_ti,
        subptr,
    )
}

/// The registry slots of the fundamental types' type infos (`__tfx` ... `__tfSc`), eight bytes
/// apart from `0x454160`: `{ name word; vtable }`. Slot `k`'s name word is the address
/// `0x4a0000 - (0x6518 - 8k)` (the name string table entry), the vtable the `void` one.
const FUND_SLOTS: u32 = 0x0045_4160;

/// The fundamental type's getter number `k`: fill the slot on first use (name word still
/// null), return its address.
fn fundamental_ti(c: &mut Cpu, k: u32) -> u32 {
    let slot = FUND_SLOTS + 8 * k;
    if c.lw(slot) == 0 {
        c.sw(slot.wrapping_add(4), VT_VOID_A as u64);
        c.sw(slot, (0x004a_0000u32 - (0x6518 - 8 * k)) as u64);
    }
    slot
}

macro_rules! fundamental {
    ($name:ident, $k:literal, $doc:literal) => {
        #[doc = $doc]
        pub fn $name(c: &mut Cpu) -> u32 {
            fundamental_ti(c, $k)
        }
    };
}
fundamental!(tfx, 0, "`__tfx` (0x415928): the type info of `long long`.");
fundamental!(tfl, 1, "`__tfl` (0x415960).");
fundamental!(tfi, 2, "`__tfi` (0x415998).");
fundamental!(tfs, 3, "`__tfs` (0x4159d0).");
fundamental!(tfb, 4, "`__tfb` (0x415a08).");
fundamental!(tfc, 5, "`__tfc` (0x415a40).");
fundamental!(tfw, 6, "`__tfw` (0x415a78).");
fundamental!(tfr, 7, "`__tfr` (0x415ab0).");
fundamental!(tfd, 8, "`__tfd` (0x415ae8).");
fundamental!(tff, 9, "`__tff` (0x415b20).");
fundamental!(tfui, 10, "`__tfUi` (0x415b58).");
fundamental!(tful, 11, "`__tfUl` (0x415b90).");
fundamental!(tfux, 12, "`__tfUx` (0x415bc8).");
fundamental!(tfus, 13, "`__tfUs` (0x415c00).");
fundamental!(tfuc, 14, "`__tfUc` (0x415c38).");
fundamental!(tfsc, 15, "`__tfSc` (0x415c70).");

// --- Register adapters. --------------------------------------------------------------------------

fn a_throw_type_match(c: &mut Cpu) {
    adapt(c, e_throw_type_match)
}

fn e_throw_type_match(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(throw_type_match(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_exception_what(c: &mut Cpu) {
    adapt(c, e_exception_what)
}

fn e_exception_what(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(exception_what(c, a.w(0))?))
}

fn a_bad_exception_dtor(c: &mut Cpu) {
    adapt(c, e_bad_exception_dtor)
}

fn e_bad_exception_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bad_exception_dtor(c, a.w(0), a.w(1))?))
}

fn a_exception_dtor(c: &mut Cpu) {
    adapt(c, e_exception_dtor)
}

fn e_exception_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(exception_dtor(c, a.w(0), a.w(1))?))
}

fn a_bad_typeid_dtor(c: &mut Cpu) {
    adapt(c, e_bad_typeid_dtor)
}

fn e_bad_typeid_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bad_typeid_dtor(c, a.w(0), a.w(1))?))
}

fn a_bad_cast_dtor(c: &mut Cpu) {
    adapt(c, e_bad_cast_dtor)
}

fn e_bad_cast_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bad_cast_dtor(c, a.w(0), a.w(1))?))
}

fn a_type_info_dtor(c: &mut Cpu) {
    adapt(c, e_type_info_dtor)
}

fn e_type_info_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_dtor(c, a.w(0), a.w(1))?))
}

fn a_bad_exception_ctor(c: &mut Cpu) {
    adapt(c, e_bad_exception_ctor)
}

fn e_bad_exception_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bad_exception_ctor(c, a.w(0))))
}

fn a_exception_ctor(c: &mut Cpu) {
    adapt(c, e_exception_ctor)
}

fn e_exception_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(exception_ctor(c, a.w(0))))
}

fn a_bad_typeid_ctor(c: &mut Cpu) {
    adapt(c, e_bad_typeid_ctor)
}

fn e_bad_typeid_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bad_typeid_ctor(c, a.w(0))))
}

fn a_bad_cast_ctor(c: &mut Cpu) {
    adapt(c, e_bad_cast_ctor)
}

fn e_bad_cast_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bad_cast_ctor(c, a.w(0))))
}

fn a_type_info_name(c: &mut Cpu) {
    adapt(c, e_type_info_name)
}

fn e_type_info_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_name(c, a.w(0))))
}

fn a_type_info_eq(c: &mut Cpu) {
    adapt(c, e_type_info_eq)
}

fn e_type_info_eq(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_eq(c, a.w(0), a.w(1))?))
}

fn a_type_info_ne(c: &mut Cpu) {
    adapt(c, e_type_info_ne)
}

fn e_type_info_ne(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_ne(c, a.w(0), a.w(1))?))
}

fn a_type_info_before(c: &mut Cpu) {
    adapt(c, e_type_info_before)
}

fn e_type_info_before(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_before(c, a.w(0), a.w(1))?))
}

fn a_type_info_ctor(c: &mut Cpu) {
    adapt(c, e_type_info_ctor)
}

fn e_type_info_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_ctor(c, a.w(0), a.w(1))))
}

fn a_tfq24rcmp5codec(c: &mut Cpu) {
    adapt(c, e_tfq24rcmp5codec)
}

fn e_tfq24rcmp5codec(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfq24rcmp5codec(c)?))
}

fn a_tfq24rcmp7decoder(c: &mut Cpu) {
    adapt(c, e_tfq24rcmp7decoder)
}

fn e_tfq24rcmp7decoder(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfq24rcmp7decoder(c)?))
}

fn a_tfq24rcmp11rcmp_system(c: &mut Cpu) {
    adapt(c, e_tfq24rcmp11rcmp_system)
}

fn e_tfq24rcmp11rcmp_system(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfq24rcmp11rcmp_system(c)?))
}

fn a_tf23ps2_sony_codec_internal(c: &mut Cpu) {
    adapt(c, e_tf23ps2_sony_codec_internal)
}

fn e_tf23ps2_sony_codec_internal(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf23ps2_sony_codec_internal(c)?))
}

fn a_rtti_si(c: &mut Cpu) {
    adapt(c, e_rtti_si)
}

fn e_rtti_si(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_si(c, a.w(0), a.w(1), a.w(2))))
}

fn a_rtti_user(c: &mut Cpu) {
    adapt(c, e_rtti_user)
}

fn e_rtti_user(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_user(c, a.w(0), a.w(1))))
}

fn a_user_type_info_dcast(c: &mut Cpu) {
    adapt(c, e_user_type_info_dcast)
}

fn e_user_type_info_dcast(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(user_type_info_dcast(c, a.w(0), a.w(1), a.w(3))?))
}

fn a_tfv(c: &mut Cpu) {
    adapt(c, e_tfv)
}

fn e_tfv(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfv(c)))
}

fn a_tf13bad_exception(c: &mut Cpu) {
    adapt(c, e_tf13bad_exception)
}

fn e_tf13bad_exception(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf13bad_exception(c)?))
}

fn a_tf9exception(c: &mut Cpu) {
    adapt(c, e_tf9exception)
}

fn e_tf9exception(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf9exception(c)?))
}

fn a_tf9type_info(c: &mut Cpu) {
    adapt(c, e_tf9type_info)
}

fn e_tf9type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf9type_info(c)?))
}

fn a_tf16_user_type_info(c: &mut Cpu) {
    adapt(c, e_tf16_user_type_info)
}

fn e_tf16_user_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf16_user_type_info(c)?))
}

fn a_tf17_class_type_info(c: &mut Cpu) {
    adapt(c, e_tf17_class_type_info)
}

fn e_tf17_class_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf17_class_type_info(c)?))
}

fn a_tf14_si_type_info(c: &mut Cpu) {
    adapt(c, e_tf14_si_type_info)
}

fn e_tf14_si_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf14_si_type_info(c)?))
}

fn a_tf10bad_typeid(c: &mut Cpu) {
    adapt(c, e_tf10bad_typeid)
}

fn e_tf10bad_typeid(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf10bad_typeid(c)?))
}

fn a_tf8bad_cast(c: &mut Cpu) {
    adapt(c, e_tf8bad_cast)
}

fn e_tf8bad_cast(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf8bad_cast(c)?))
}

fn a_tf17_array_type_info(c: &mut Cpu) {
    adapt(c, e_tf17_array_type_info)
}

fn e_tf17_array_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf17_array_type_info(c)?))
}

fn a_tf16_ptmd_type_info(c: &mut Cpu) {
    adapt(c, e_tf16_ptmd_type_info)
}

fn e_tf16_ptmd_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf16_ptmd_type_info(c)?))
}

fn a_type_info_subclass_dtor(c: &mut Cpu) {
    adapt(c, e_type_info_subclass_dtor)
}

fn e_type_info_subclass_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(type_info_subclass_dtor(c, a.w(0), a.w(1))?))
}

// --- Adapters of list n4-rtti-3. -----------------------------------------------------------------

fn a_rtti_class(c: &mut Cpu) {
    adapt(c, e_rtti_class)
}

fn e_rtti_class(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_class(c, a.w(0), a.w(1), a.w(2), a.w(3))))
}

fn a_rtti_ptr(c: &mut Cpu) {
    adapt(c, e_rtti_ptr)
}

fn e_rtti_ptr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_ptr(c, a.w(0), a.w(1), a.w(2))))
}

fn a_class_type_info_ctor(c: &mut Cpu) {
    adapt(c, e_class_type_info_ctor)
}

fn e_class_type_info_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(class_type_info_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_si_type_info_ctor(c: &mut Cpu) {
    adapt(c, e_si_type_info_ctor)
}

fn e_si_type_info_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(si_type_info_ctor(c, a.w(0), a.w(1), a.w(2))))
}

fn a_user_type_info_ctor(c: &mut Cpu) {
    adapt(c, e_user_type_info_ctor)
}

fn e_user_type_info_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(user_type_info_ctor(c, a.w(0), a.w(1))))
}

fn a_si_type_info_dcast(c: &mut Cpu) {
    adapt(c, e_si_type_info_dcast)
}

fn e_si_type_info_dcast(c: &mut Cpu, args: &Args) -> Done {
    let a = [
        args.w(0),
        args.w(1),
        args.w(2),
        args.w(3),
        args.w(4),
        args.w(5),
    ];
    Ok(Out::word(si_type_info_dcast(
        c, a[0], a[1], a[2], a[3], a[4], a[5],
    )?))
}

fn a_class_type_info_dcast(c: &mut Cpu) {
    adapt(c, e_class_type_info_dcast)
}

fn e_class_type_info_dcast(c: &mut Cpu, args: &Args) -> Done {
    let a = [
        args.w(0),
        args.w(1),
        args.w(2),
        args.w(3),
        args.w(4),
        args.w(5),
    ];
    Ok(Out::word(class_type_info_dcast(
        c, a[0], a[1], a[2], a[3], a[4], a[5],
    )?))
}

fn a_is_pointer(c: &mut Cpu) {
    adapt(c, e_is_pointer)
}

fn e_is_pointer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_pointer(c, a.w(0))?))
}

fn a_throw_type_match_rtti_2(c: &mut Cpu) {
    adapt(c, e_throw_type_match_rtti_2)
}

fn e_throw_type_match_rtti_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(throw_type_match_rtti_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_tf16_ptmf_type_info(c: &mut Cpu) {
    adapt(c, e_tf16_ptmf_type_info)
}

fn e_tf16_ptmf_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf16_ptmf_type_info(c)?))
}

fn a_tf16_func_type_info(c: &mut Cpu) {
    adapt(c, e_tf16_func_type_info)
}

fn e_tf16_func_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf16_func_type_info(c)?))
}

fn a_tf19_builtin_type_info(c: &mut Cpu) {
    adapt(c, e_tf19_builtin_type_info)
}

fn e_tf19_builtin_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf19_builtin_type_info(c)?))
}

fn a_tf16_attr_type_info(c: &mut Cpu) {
    adapt(c, e_tf16_attr_type_info)
}

fn e_tf16_attr_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf16_attr_type_info(c)?))
}

fn a_tf19_pointer_type_info(c: &mut Cpu) {
    adapt(c, e_tf19_pointer_type_info)
}

fn e_tf19_pointer_type_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tf19_pointer_type_info(c)?))
}

// --- Adapters of lists n4-rtti-4 and n4-rtti-5. ---------------------------------------------------

fn a_rtti_attr(c: &mut Cpu) {
    adapt(c, e_rtti_attr)
}

fn e_rtti_attr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_attr(c, a.w(0), a.w(1), a.w(2), a.w(3))))
}

fn a_rtti_func(c: &mut Cpu) {
    adapt(c, e_rtti_func)
}

fn e_rtti_func(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_func(c, a.w(0), a.w(1))))
}

fn a_rtti_ptmf(c: &mut Cpu) {
    adapt(c, e_rtti_ptmf)
}

fn e_rtti_ptmf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_ptmf(c, a.w(0), a.w(1))))
}

fn a_rtti_ptmd(c: &mut Cpu) {
    adapt(c, e_rtti_ptmd)
}

fn e_rtti_ptmd(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_ptmd(c, a.w(0), a.w(1))))
}

fn a_rtti_array(c: &mut Cpu) {
    adapt(c, e_rtti_array)
}

fn e_rtti_array(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rtti_array(c, a.w(0), a.w(1))))
}

fn a_dynamic_cast(c: &mut Cpu) {
    adapt(c, e_dynamic_cast)
}

fn e_dynamic_cast(c: &mut Cpu, args: &Args) -> Done {
    let a = [
        args.w(0),
        args.w(1),
        args.w(2),
        args.w(3),
        args.w(4),
        args.w(5),
    ];
    Ok(Out::word(dynamic_cast(
        c, a[0], a[1], a[2], a[3], a[4], a[5],
    )?))
}

fn a_tfx(c: &mut Cpu) {
    adapt(c, e_tfx)
}

fn e_tfx(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfx(c)))
}

fn a_tfl(c: &mut Cpu) {
    adapt(c, e_tfl)
}

fn e_tfl(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfl(c)))
}

fn a_tfi(c: &mut Cpu) {
    adapt(c, e_tfi)
}

fn e_tfi(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfi(c)))
}

fn a_tfs(c: &mut Cpu) {
    adapt(c, e_tfs)
}

fn e_tfs(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfs(c)))
}

fn a_tfb(c: &mut Cpu) {
    adapt(c, e_tfb)
}

fn e_tfb(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfb(c)))
}

fn a_tfc(c: &mut Cpu) {
    adapt(c, e_tfc)
}

fn e_tfc(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfc(c)))
}

fn a_tfw(c: &mut Cpu) {
    adapt(c, e_tfw)
}

fn e_tfw(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfw(c)))
}

fn a_tfr(c: &mut Cpu) {
    adapt(c, e_tfr)
}

fn e_tfr(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfr(c)))
}

fn a_tfd(c: &mut Cpu) {
    adapt(c, e_tfd)
}

fn e_tfd(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfd(c)))
}

fn a_tff(c: &mut Cpu) {
    adapt(c, e_tff)
}

fn e_tff(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tff(c)))
}

fn a_tfui(c: &mut Cpu) {
    adapt(c, e_tfui)
}

fn e_tfui(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfui(c)))
}

fn a_tful(c: &mut Cpu) {
    adapt(c, e_tful)
}

fn e_tful(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tful(c)))
}

fn a_tfux(c: &mut Cpu) {
    adapt(c, e_tfux)
}

fn e_tfux(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfux(c)))
}

fn a_tfus(c: &mut Cpu) {
    adapt(c, e_tfus)
}

fn e_tfus(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfus(c)))
}

fn a_tfuc(c: &mut Cpu) {
    adapt(c, e_tfuc)
}

fn e_tfuc(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfuc(c)))
}

fn a_tfsc(c: &mut Cpu) {
    adapt(c, e_tfsc)
}

fn e_tfsc(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(tfsc(c)))
}

/// The replacements of this unit: (address, register adapter, name).
/// __rtti_si called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rtti_si(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rtti_si)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = rtti_si(c, x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __rtti_user called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rtti_user(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414c20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rtti_user)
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
        let v = rtti_user(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __is_pointer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_pointer(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00415728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_pointer)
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
        let r = is_pointer(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// type_info_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_type_info_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414b68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_type_info_dtor)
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
        let r = type_info_dtor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// type_info_eq called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_type_info_eq(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00414b98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_type_info_eq)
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
        let r = type_info_eq(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __throw_type_match_rtti_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_throw_type_match_rtti_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00415260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_throw_type_match_rtti_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = throw_type_match_rtti_2(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __tfv called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tfv(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004158f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tfv)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = tfv(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_03d8, a_throw_type_match, "__throw_type_match"),
    (0x0041_2e10, a_exception_what, "exception_what"),
    (0x0041_2e38, a_bad_exception_dtor, "bad_exception_dtor"),
    (0x0041_2e68, a_bad_exception_ctor, "bad_exception_ctor"),
    (0x0041_2ed0, a_exception_dtor, "exception_dtor"),
    (0x0041_2f00, a_exception_ctor, "exception_ctor"),
    (0x0041_4b68, a_type_info_dtor, "type_info_dtor"),
    (TYPE_INFO_EQ, a_type_info_eq, "type_info_eq"),
    (0x0041_51b8, a_type_info_ne, "type_info_ne"),
    (0x0041_51d8, a_type_info_name, "type_info_name"),
    (0x0041_51e0, a_type_info_ctor, "type_info_ctor"),
    (0x0041_5238, a_type_info_before, "type_info_before"),
    (0x0041_5088, a_bad_typeid_dtor, "bad_typeid_dtor"),
    (0x0041_50b8, a_bad_typeid_ctor, "bad_typeid_ctor"),
    (0x0041_5120, a_bad_cast_dtor, "bad_cast_dtor"),
    (0x0041_5150, a_bad_cast_ctor, "bad_cast_ctor"),
    (
        0x0042_e200,
        a_tf23ps2_sony_codec_internal,
        "__tf23PS2_SONY_CODEC_INTERNAL",
    ),
    (0x0042_e2b0, a_tfq24rcmp5codec, "__tfQ24RCMP5CODEC"),
    (0x0042_e458, a_tfq24rcmp7decoder, "__tfQ24RCMP7DECODER"),
    (
        0x0042_e4c8,
        a_tfq24rcmp11rcmp_system,
        "__tfQ24RCMP11RCMP_SYSTEM",
    ),
    (0x0041_2e80, a_tf13bad_exception, "__tf13bad_exception"),
    (TF9_EXCEPTION, a_tf9exception, "__tf9exception"),
    (0x0041_4c00, a_rtti_si, "__rtti_si"),
    (0x0041_4c20, a_rtti_user, "__rtti_user"),
    (
        0x0041_4c40,
        a_user_type_info_dcast,
        "__user_type_info_dcast",
    ),
    (
        0x0041_4f00,
        a_tf17_class_type_info,
        "__tf17__class_type_info",
    ),
    (
        0x0041_4f50,
        a_type_info_subclass_dtor,
        "__class_type_info_dtor",
    ),
    (0x0041_4f90, a_tf14_si_type_info, "__tf14__si_type_info"),
    (
        0x0041_4fe0,
        a_type_info_subclass_dtor,
        "__si_type_info_dtor",
    ),
    (
        TF16_USER_TYPE_INFO,
        a_tf16_user_type_info,
        "__tf16__user_type_info",
    ),
    (
        0x0041_5068,
        a_type_info_subclass_dtor,
        "__user_type_info_dtor",
    ),
    (0x0041_50d0, a_tf10bad_typeid, "__tf10bad_typeid"),
    (0x0041_5168, a_tf8bad_cast, "__tf8bad_cast"),
    (TF9_TYPE_INFO, a_tf9type_info, "__tf9type_info"),
    (0x0041_58f0, a_tfv, "__tfv"),
    (
        0x0041_5ca8,
        a_tf17_array_type_info,
        "__tf17__array_type_info",
    ),
    (
        0x0041_5cf8,
        a_type_info_subclass_dtor,
        "__array_type_info_dtor",
    ),
    (0x0041_5d18, a_tf16_ptmd_type_info, "__tf16__ptmd_type_info"),
    (0x0041_4bd8, a_rtti_class, "__rtti_class"),
    (0x0041_4c70, a_si_type_info_dcast, "__si_type_info_dcast"),
    (
        0x0041_4d08,
        a_class_type_info_dcast,
        "__class_type_info_dcast",
    ),
    (
        0x0041_4ee0,
        a_class_type_info_ctor,
        "__class_type_info_ctor",
    ),
    (0x0041_4f70, a_si_type_info_ctor, "__si_type_info_ctor"),
    (0x0041_5000, a_user_type_info_ctor, "__user_type_info_ctor"),
    (
        0x0041_5260,
        a_throw_type_match_rtti_2,
        "__throw_type_match_rtti_2",
    ),
    (0x0041_5728, a_is_pointer, "__is_pointer"),
    (0x0041_5778, a_rtti_ptr, "__rtti_ptr"),
    (
        0x0041_5d68,
        a_type_info_subclass_dtor,
        "__ptmd_type_info_dtor",
    ),
    (0x0041_5d88, a_tf16_ptmf_type_info, "__tf16__ptmf_type_info"),
    (
        0x0041_5dd8,
        a_type_info_subclass_dtor,
        "__ptmf_type_info_dtor",
    ),
    (0x0041_5df8, a_tf16_func_type_info, "__tf16__func_type_info"),
    (
        0x0041_5e48,
        a_type_info_subclass_dtor,
        "__func_type_info_dtor",
    ),
    (
        0x0041_5e68,
        a_tf19_builtin_type_info,
        "__tf19__builtin_type_info",
    ),
    (
        0x0041_5eb8,
        a_type_info_subclass_dtor,
        "__builtin_type_info_dtor",
    ),
    (0x0041_5ed8, a_tf16_attr_type_info, "__tf16__attr_type_info"),
    (
        0x0041_5f28,
        a_type_info_subclass_dtor,
        "__attr_type_info_dtor",
    ),
    (
        0x0041_5f48,
        a_tf19_pointer_type_info,
        "__tf19__pointer_type_info",
    ),
    (
        0x0041_5f98,
        a_type_info_subclass_dtor,
        "__pointer_type_info_dtor",
    ),
    (0x0041_5798, a_rtti_attr, "__rtti_attr"),
    (0x0041_57c0, a_rtti_func, "__rtti_func"),
    (0x0041_57e0, a_rtti_ptmf, "__rtti_ptmf"),
    (0x0041_5800, a_rtti_ptmd, "__rtti_ptmd"),
    (0x0041_5820, a_rtti_array, "__rtti_array"),
    (DYNAMIC_CAST, a_dynamic_cast, "__dynamic_cast"),
    (0x0041_5928, a_tfx, "__tfx"),
    (0x0041_5960, a_tfl, "__tfl"),
    (0x0041_5998, a_tfi, "__tfi"),
    (0x0041_59d0, a_tfs, "__tfs"),
    (0x0041_5a08, a_tfb, "__tfb"),
    (0x0041_5a40, a_tfc, "__tfc"),
    (0x0041_5a78, a_tfw, "__tfw"),
    (0x0041_5ab0, a_tfr, "__tfr"),
    (0x0041_5ae8, a_tfd, "__tfd"),
    (0x0041_5b20, a_tff, "__tff"),
    (0x0041_5b58, a_tfui, "__tfUi"),
    (0x0041_5b90, a_tful, "__tfUl"),
    (0x0041_5bc8, a_tfux, "__tfUx"),
    (0x0041_5c00, a_tfus, "__tfUs"),
    (0x0041_5c38, a_tfuc, "__tfUc"),
    (0x0041_5c70, a_tfsc, "__tfSc"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 64;
    /// Where the wrappers store the low word of `v0`.
    const RES: u32 = DATA + 0x3000;
    /// Scratch objects: two type_infos / exception objects, their names and a vtable.
    const OBJ_A: u32 = DATA + 0x100;
    const OBJ_B: u32 = DATA + 0x140;
    const STR_A: u32 = DATA + 0x400;
    const STR_B: u32 = DATA + 0x440;
    const VTAB: u32 = DATA + 0x200;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// `kernel_map`, with `strcmp` answered from the strings in RAM (so the equal / less /
    /// greater branches are reached whether the callee is faked or real).
    fn rtti_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == STRCMP {
            let (mut a, mut b) = (r[1] as u32, r[2] as u32);
            let ord = loop {
                let (x, y) = (c.lbu(a), c.lbu(b));
                if x != y {
                    break if x < y { -1i32 } else { 1 };
                }
                if x == 0 {
                    break 0;
                }
                a += 1;
                b += 1;
            };
            return Map::AsWith(*r, sx(ord as u32));
        }
        fakes::kernel_map(c, r)
    }

    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x7771_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            rtti_map,
            &[],
        );
    }

    fn put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// Two type_infos whose names are: seed % 4 = 0 the same object, 1 equal strings, 2 less,
    /// 3 greater. Returns nothing; `a0` / `a1` are set.
    fn two_infos(c: &mut Cpu, seed: u32) {
        c.bus.write32(OBJ_A, STR_A);
        c.bus.write32(OBJ_B, STR_B);
        put_str(c, STR_A, b"Q24RCMP5CODEC");
        let b: &[u8] = match seed % 4 {
            2 => b"Q24RCMP5CODED",
            3 => b"Q24RCMP5CODEB",
            _ => b"Q24RCMP5CODEC",
        };
        put_str(c, STR_B, b);
        c.g[A0][0] = OBJ_A as u64;
        c.g[A1][0] = (if seed % 4 == 0 { OBJ_A } else { OBJ_B }) as u64;
    }

    // __throw_type_match: equal names (returns the third argument) and different names (0).
    store_v0!(t_ttm, a_throw_type_match);
    #[test]
    fn throw_type_match_matches() {
        run(t_ttm, 0x0041_03d8, &|c, r, seed| {
            put_str(c, STR_A, b"typeA");
            put_str(c, STR_B, if seed % 2 == 0 { b"typeA" } else { b"typeB" });
            c.g[A0][0] = STR_A as u64;
            c.g[A1][0] = STR_B as u64;
            c.g[A2][0] = sx(r.next_u32());
        });
    }

    // exception_what: calls the slot (a fake: the target lies beyond the game image, so no
    // real code runs with a frame laid out differently by the two sides), reads the word its result points at.
    store_v0!(t_what, a_exception_what);
    #[test]
    fn exception_what_matches() {
        run(t_what, 0x0041_2e10, &|c, r, _seed| {
            c.bus.write32(OBJ_A, VTAB);
            c.bus
                .write32(VTAB + EXC_WHAT_SLOT, 0x0070_0000 + (r.next_u32() & 0xff0));
            c.g[A0][0] = OBJ_A as u64;
        });
    }

    // Destructors: a1 low bit set (delete called, its result returned) and clear (the vtable
    // word returned), both from the scrambled a1.
    macro_rules! dtor_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, seed| {
                    c.g[A0][0] = OBJ_A as u64;
                    let a1 = c.g[A1][0] as u32;
                    c.g[A1][0] = ((a1 & !1) | (seed & 1)) as u64;
                });
            }
        };
    }
    dtor_test!(
        bad_exception_dtor_matches,
        t_bed,
        a_bad_exception_dtor,
        0x0041_2e38
    );
    dtor_test!(exception_dtor_matches, t_ed, a_exception_dtor, 0x0041_2ed0);
    dtor_test!(type_info_dtor_matches, t_tid, a_type_info_dtor, 0x0041_4b68);
    dtor_test!(
        bad_typeid_dtor_matches,
        t_btd,
        a_bad_typeid_dtor,
        0x0041_5088
    );
    dtor_test!(bad_cast_dtor_matches, t_bcd, a_bad_cast_dtor, 0x0041_5120);

    // Constructors and `name`: straight-line stores.
    macro_rules! this_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, _seed| {
                    c.g[A0][0] = OBJ_A as u64;
                    c.bus.write32(OBJ_A, STR_A);
                });
            }
        };
    }
    this_test!(
        bad_exception_ctor_matches,
        t_bec,
        a_bad_exception_ctor,
        0x0041_2e68
    );
    this_test!(exception_ctor_matches, t_ec, a_exception_ctor, 0x0041_2f00);
    this_test!(
        bad_typeid_ctor_matches,
        t_btc,
        a_bad_typeid_ctor,
        0x0041_50b8
    );
    this_test!(bad_cast_ctor_matches, t_bcc, a_bad_cast_ctor, 0x0041_5150);
    this_test!(type_info_name_matches, t_tin, a_type_info_name, 0x0041_51d8);

    store_v0!(t_tic, a_type_info_ctor);
    #[test]
    fn type_info_ctor_matches() {
        run(t_tic, 0x0041_51e0, &|c, r, _seed| {
            c.g[A0][0] = OBJ_A as u64;
            c.g[A1][0] = (DATA + (r.next_u32() & 0xfff0)) as u64;
        });
    }

    // type_info ==, != and before: same object (no strcmp), equal strings, less, greater.
    macro_rules! pair_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, seed| two_infos(c, seed));
            }
        };
    }
    pair_test!(type_info_eq_matches, t_eq, a_type_info_eq, 0x0041_4b98);
    pair_test!(type_info_ne_matches, t_ne, a_type_info_ne, 0x0041_51b8);
    pair_test!(
        type_info_before_matches,
        t_bf,
        a_type_info_before,
        0x0041_5238
    );

    // The getters: the slot built (zero) and already installed (nonzero), by seed.
    macro_rules! tf_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal, $slot:expr) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, seed| {
                    c.bus
                        .write32($slot, if seed % 2 == 0 { 0 } else { 0x0050_1000 });
                });
            }
        };
    }
    tf_test!(
        tfq24rcmp5codec_matches,
        t_t1,
        a_tfq24rcmp5codec,
        0x0042_e2b0,
        SLOT_CODEC
    );
    tf_test!(
        tfq24rcmp7decoder_matches,
        t_t2,
        a_tfq24rcmp7decoder,
        0x0042_e458,
        SLOT_DECODER
    );
    tf_test!(
        tfq24rcmp11rcmp_system_matches,
        t_t3,
        a_tfq24rcmp11rcmp_system,
        0x0042_e4c8,
        SLOT_RCMP_SYSTEM
    );

    // PS2_SONY_CODEC_INTERNAL: info built (seed % 4 >= 2: nothing called), else the CODEC
    // slot missing (seed % 4 = 0: `__rtti_user` then `__rtti_si`) or present (1: `__rtti_si`).
    store_v0!(t_sony, a_tf23ps2_sony_codec_internal);
    #[test]
    fn tf23ps2_sony_codec_internal_matches() {
        run(t_sony, 0x0042_e200, &|c, _r, seed| {
            c.bus
                .write32(TI_SONY_CODEC, if seed % 4 >= 2 { 0x0050_2000 } else { 0 });
            c.bus
                .write32(SLOT_CODEC, if seed % 4 == 1 { 0x0050_1000 } else { 0 });
        });
    }

    // ---- list n4-rtti-2 ----

    // __rtti_si / __rtti_user: obj null (nothing written) and set, by seed.
    store_v0!(t_rsi, a_rtti_si);
    #[test]
    fn rtti_si_matches() {
        run(t_rsi, 0x0041_4c00, &|c, _r, seed| {
            c.g[A0][0] = if seed % 4 == 0 { 0 } else { OBJ_A as u64 };
        });
    }
    store_v0!(t_rus, a_rtti_user);
    #[test]
    fn rtti_user_matches() {
        run(t_rus, 0x0041_4c20, &|c, _r, seed| {
            c.g[A0][0] = if seed % 4 == 0 { 0 } else { OBJ_A as u64 };
        });
    }

    // dcast: same object, equal names (obj returned), less / greater (0).
    store_v0!(t_dcast, a_user_type_info_dcast);
    #[test]
    fn user_type_info_dcast_matches() {
        run(t_dcast, 0x0041_4c40, &|c, _r, seed| {
            two_infos(c, seed);
            c.g[A3][0] = (DATA + 0x500 + 4 * seed) as u64;
        });
    }

    // The four subclass destructors: flags bit set (delete) and clear.
    dtor_test!(
        class_type_info_dtor_matches,
        t_ctd,
        a_type_info_subclass_dtor,
        0x0041_4f50
    );
    dtor_test!(
        si_type_info_dtor_matches,
        t_std,
        a_type_info_subclass_dtor,
        0x0041_4fe0
    );
    dtor_test!(
        user_type_info_dtor_matches,
        t_utd,
        a_type_info_subclass_dtor,
        0x0041_5068
    );
    dtor_test!(
        array_type_info_dtor_matches,
        t_atd,
        a_type_info_subclass_dtor,
        0x0041_5cf8
    );

    // __tfv: the void type info empty (filled) or already filled.
    store_v0!(t_tfv, a_tfv);
    #[test]
    fn tfv_matches() {
        run(t_tfv, 0x0041_58f0, &|c, _r, seed| {
            c.bus
                .write32(TI_VOID, if seed % 2 == 0 { 0 } else { 0x0050_3000 });
        });
    }

    // The lazy singletons: the object empty (pre-call and `__rtti_*` run) or built, by seed;
    // the root object the `pre` getter checks is also empty or built, by another bit (so the
    // nested build and the nested no-op are both reached, whether the callees are faked or real).
    macro_rules! lazy_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal,
         $obj:expr, $root:expr) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, seed| {
                    c.bus
                        .write32($obj, if seed % 3 == 0 { 0x0050_4000 } else { 0 });
                    if let Some(root) = $root {
                        c.bus
                            .write32(root, if seed % 2 == 0 { 0x0050_5000 } else { 0 });
                    }
                });
            }
        };
    }
    lazy_test!(
        tf13bad_exception_matches,
        t_l1,
        a_tf13bad_exception,
        0x0041_2e80,
        0x0053_ea10,
        Some(0x004a_5ba8u32)
    );
    lazy_test!(
        tf9exception_matches,
        t_l2,
        a_tf9exception,
        0x0041_2f18,
        0x004a_5ba8,
        None::<u32>
    );
    lazy_test!(
        tf9type_info_matches,
        t_l3,
        a_tf9type_info,
        0x0041_51f8,
        0x004a_5bb0,
        None::<u32>
    );
    lazy_test!(
        tf16_user_type_info_matches,
        t_l4,
        a_tf16_user_type_info,
        0x0041_5018,
        0x0053_ea40,
        Some(0x004a_5bb0u32)
    );
    lazy_test!(
        tf17_class_type_info_matches,
        t_l5,
        a_tf17_class_type_info,
        0x0041_4f00,
        0x0053_ea60,
        Some(0x0053_ea40u32)
    );
    lazy_test!(
        tf14_si_type_info_matches,
        t_l6,
        a_tf14_si_type_info,
        0x0041_4f90,
        0x0053_ea50,
        Some(0x0053_ea40u32)
    );
    lazy_test!(
        tf10bad_typeid_matches,
        t_l7,
        a_tf10bad_typeid,
        0x0041_50d0,
        0x0053_ea20,
        Some(0x004a_5ba8u32)
    );
    lazy_test!(
        tf8bad_cast_matches,
        t_l8,
        a_tf8bad_cast,
        0x0041_5168,
        0x0053_ea30,
        Some(0x004a_5ba8u32)
    );
    lazy_test!(
        tf17_array_type_info_matches,
        t_l9,
        a_tf17_array_type_info,
        0x0041_5ca8,
        0x0053_eaa0,
        Some(0x004a_5bb0u32)
    );
    lazy_test!(
        tf16_ptmd_type_info_matches,
        t_l10,
        a_tf16_ptmd_type_info,
        0x0041_5d18,
        0x0053_eac0,
        Some(0x004a_5bb0u32)
    );

    // ---- list n4-rtti-3 ----

    // The six destructors of the further type-info subclasses: flags bit set (delete) and clear.
    dtor_test!(
        ptmd_type_info_dtor_matches,
        t_d1,
        a_type_info_subclass_dtor,
        0x0041_5d68
    );
    dtor_test!(
        ptmf_type_info_dtor_matches,
        t_d2,
        a_type_info_subclass_dtor,
        0x0041_5dd8
    );
    dtor_test!(
        func_type_info_dtor_matches,
        t_d3,
        a_type_info_subclass_dtor,
        0x0041_5e48
    );
    dtor_test!(
        builtin_type_info_dtor_matches,
        t_d4,
        a_type_info_subclass_dtor,
        0x0041_5eb8
    );
    dtor_test!(
        attr_type_info_dtor_matches,
        t_d5,
        a_type_info_subclass_dtor,
        0x0041_5f28
    );
    dtor_test!(
        pointer_type_info_dtor_matches,
        t_d6,
        a_type_info_subclass_dtor,
        0x0041_5f98
    );

    // The lazy getters: object empty (pre-call and `__rtti_si` run) or built, the root empty or
    // built, by seed.
    lazy_test!(
        tf16_ptmf_type_info_matches,
        t_g1,
        a_tf16_ptmf_type_info,
        0x0041_5d88,
        0x0053_ea90,
        Some(0x004a_5bb0u32)
    );
    lazy_test!(
        tf16_func_type_info_matches,
        t_g2,
        a_tf16_func_type_info,
        0x0041_5df8,
        0x0053_ea70,
        Some(0x004a_5bb0u32)
    );
    lazy_test!(
        tf19_builtin_type_info_matches,
        t_g3,
        a_tf19_builtin_type_info,
        0x0041_5e68,
        0x0053_ead0,
        Some(0x004a_5bb0u32)
    );
    lazy_test!(
        tf16_attr_type_info_matches,
        t_g4,
        a_tf16_attr_type_info,
        0x0041_5ed8,
        0x0053_ea80,
        Some(0x004a_5bb0u32)
    );
    lazy_test!(
        tf19_pointer_type_info_matches,
        t_g5,
        a_tf19_pointer_type_info,
        0x0041_5f48,
        0x0053_eab0,
        Some(0x004a_5bb0u32)
    );

    // __rtti_class / __rtti_ptr: obj null (nothing written, `0x4a0000` left in v0) and set.
    store_v0!(t_rcl, a_rtti_class);
    #[test]
    fn rtti_class_matches() {
        run(t_rcl, 0x0041_4bd8, &|c, _r, seed| {
            c.g[A0][0] = if seed % 4 == 0 { 0 } else { OBJ_A as u64 };
        });
    }
    store_v0!(t_rpt, a_rtti_ptr);
    #[test]
    fn rtti_ptr_matches() {
        run(t_rpt, 0x0041_5778, &|c, _r, seed| {
            c.g[A0][0] = if seed % 4 == 0 { 0 } else { OBJ_A as u64 };
        });
    }

    // The three constructors: straight-line stores, `this` returned.
    store_v0!(t_cc, a_class_type_info_ctor);
    #[test]
    fn class_type_info_ctor_matches() {
        run(t_cc, 0x0041_4ee0, &|c, _r, _seed| {
            c.g[A0][0] = OBJ_A as u64;
        });
    }
    store_v0!(t_sc, a_si_type_info_ctor);
    #[test]
    fn si_type_info_ctor_matches() {
        run(t_sc, 0x0041_4f70, &|c, _r, _seed| {
            c.g[A0][0] = OBJ_A as u64;
        });
    }
    store_v0!(t_uc, a_user_type_info_ctor);
    #[test]
    fn user_type_info_ctor_matches() {
        run(t_uc, 0x0041_5000, &|c, _r, _seed| {
            c.g[A0][0] = OBJ_A as u64;
        });
    }

    /// `run` with a seed count and a call map of its own.
    fn run_with(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x7773_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// The `dcast` slot target the fixtures' vtables point at (a fake: outside the game image).
    const FAKE_DCAST: u32 = 0x0070_0000;

    // __si_type_info::dcast: same object / equal names (obj returned, `type_info::operator==`
    // only), different names (the base's `dcast` slot called with `this + delta`, delta of
    // either sign, the result returned). `t0`, `t1` are the scrambled registers.
    store_v0!(t_sid, a_si_type_info_dcast);
    #[test]
    fn si_type_info_dcast_matches() {
        const BASE_T: u32 = DATA + 0x700;
        run(t_sid, 0x0041_4c70, &|c, r, seed| {
            two_infos(c, seed);
            c.bus.write32(OBJ_A + 8, BASE_T);
            c.bus.write32(BASE_T + 4, VTAB);
            c.bus.write16(
                VTAB + DCAST_SLOT,
                if seed % 2 == 0 { 0x0008 } else { 0xfff8u16 },
            );
            c.bus
                .write32(VTAB + DCAST_SLOT + 4, FAKE_DCAST + (r.next_u32() & 0xff0));
            c.g[A3][0] = (DATA + 0x500 + 4 * seed) as u64;
        });
    }

    // __class_type_info::dcast. A random class: 0 to 3 bases (public, private or protected by the
    // top bits of the flags, virtual or not, offsets 0x10, 0x20, 0x30), `pub` and `sub` set or
    // clear, the answers of the `dcast` slot fake taken from a table keyed on the object
    // argument (`a3`): 0, one of three addresses or `subp`. That reaches: the early return
    // (same object or equal names), no bases, a skipped non-public base, a virtual base, a miss, the
    // first hit, a repeated hit, and two different hits resolved through `sub` (no `sub`: 0;
    // equal re-casts: 0; the first is `subp`: keep; the second is `subp`: take it; neither: 0).
    const ANS: u32 = DATA + 0xa00;
    const CLS_BASES: u32 = DATA + 0x600;
    const BT: u32 = DATA + 0x700;
    const CLS_OBJ: u32 = DATA + 0x800;
    const SUBP: u32 = DATA + 0x900;
    const SUB: u32 = DATA + 0x910;
    const VALS: [u32; 3] = [DATA + 0xb00, DATA + 0xb10, DATA + 0xb20];
    static DESIRED_RECASTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn dcast_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == FAKE_DCAST {
            let key = r[4] as u32;
            let mut v = 0;
            for i in 0..8 {
                if c.bus.read32(ANS + 8 * i) == key {
                    v = c.bus.read32(ANS + 8 * i + 4);
                    break;
                }
            }
            if c.g[T1][0] as u32 == 0 {
                DESIRED_RECASTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            return Map::AsWith(*r, v as u64);
        }
        rtti_map(c, r)
    }

    store_v0!(t_cdc, a_class_type_info_dcast);
    #[test]
    fn class_type_info_dcast_matches() {
        run_with(t_cdc, 0x0041_4d08, 600, dcast_map, &|c, r, seed| {
            c.bus.write32(OBJ_A, STR_A);
            c.bus.write32(OBJ_B, STR_B);
            put_str(c, STR_A, b"A");
            put_str(c, STR_B, if seed % 6 == 0 { b"A" } else { b"B" });
            c.bus.write32(OBJ_A + 4, VTAB);
            c.bus.write32(OBJ_B + 4, VTAB);
            c.bus
                .write16(VTAB + DCAST_SLOT, [0u16, 8, 0xfff8][seed as usize % 3]);
            c.bus.write32(VTAB + DCAST_SLOT + 4, FAKE_DCAST);
            c.bus.write32(OBJ_A + CT_BASES, CLS_BASES);
            c.bus.write32(OBJ_A + CT_COUNT, r.next_u32() % 4);
            let vals = [0, VALS[0], VALS[1], VALS[2], SUBP];
            let mut ans: Vec<(u32, u32)> = Vec::new();
            for i in 0..3u32 {
                let top = [1u32, 1, 1, 2, 0, 3][(r.next_u32() % 6) as usize];
                let virt = r.next_u32() % 3 == 0;
                let off = 0x10 * (i + 1);
                let flags = top << 30 | (virt as u32) << 29 | off;
                c.bus.write32(CLS_BASES + 8 * i, BT + 0x40 * i);
                c.bus.write32(CLS_BASES + 8 * i + 4, flags);
                c.bus.write32(BT + 0x40 * i + 4, VTAB);
                let at = if virt {
                    let p = VALS[(r.next_u32() % 3) as usize];
                    c.bus.write32(CLS_OBJ + off, p);
                    p
                } else {
                    CLS_OBJ + off
                };
                ans.push((at, vals[(r.next_u32() % 5) as usize]));
            }
            for k in [VALS[0], VALS[1], VALS[2], SUBP] {
                ans.push((k, vals[(r.next_u32() % 5) as usize]));
            }
            for (i, (k, v)) in ans.iter().enumerate() {
                c.bus.write32(ANS + 8 * i as u32, *k);
                c.bus.write32(ANS + 8 * i as u32 + 4, *v);
            }
            c.g[A0][0] = OBJ_A as u64;
            c.g[A1][0] = (if seed % 7 == 0 { OBJ_A } else { OBJ_B }) as u64;
            c.g[A2][0] = (seed & 1) as u64;
            c.g[A3][0] = CLS_OBJ as u64;
            c.g[T0][0] = if (seed / 2) % 3 == 0 { 0 } else { SUB as u64 };
            c.g[T1][0] = SUBP as u64;
        });
        assert!(
            DESIRED_RECASTS.load(std::sync::atomic::Ordering::Relaxed) > 0,
            "the fixtures never reach the two-hit resolution"
        );
    }

    // __throw_type_match_rtti (the `_2` body). A pool of six type infos (the sixth lives at the
    // `void` type info's address, so `type_info::operator==` against `__tfv`'s result can hold)
    // with random names, a pointee at `+8` (a later object or none: the chains end) and
    // qualifier bits at `+0xc`. `__dynamic_cast` is a scripted fake (gated by a RAM word, it logs
    // its six argument registers in RAM and answers from a table of (object, target getter,
    // result)): each target kind succeeds for an object with a per-seed chance of 10, 50 or 90 %.
    // The thrown and catch types are random pool members. Together that reaches the equal
    // types, the class throw type, a non-pointer throw or catch type, the qualifier checks
    // (const and volatile each way), the pointee comparisons, `void` pointees (function or
    // not), the class pointee, a non-pointer or null pointee and the multi-level loop.
    const DC_GATE: u32 = DATA + 0x5000;
    const DC_MAGIC: u32 = 0x57a1_0002;
    const DC_N: u32 = DATA + 0x5004;
    const DC_LOG: u32 = DATA + 0x5100;
    const DC_SCRIPT: u32 = DATA + 0x6000;
    const POOL: u32 = DATA + 0x1000;
    const NAMES: u32 = DATA + 0x2000;
    const POOL_VT: u32 = DATA + 0x2400;
    static MAX_CASTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn fake_dyncast(c: &mut Cpu) {
        if c.bus.read32(DC_GATE) != DC_MAGIC {
            return fakes::fall_back(c);
        }
        let n = c.bus.read32(DC_N);
        for (i, reg) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
            let v = c.g[reg][0] as u32;
            c.bus.write32(DC_LOG + 32 * n + 4 * i as u32, v);
        }
        c.bus.write32(DC_N, n + 1);
        MAX_CASTS.fetch_max(n as usize + 1, std::sync::atomic::Ordering::Relaxed);
        let (obj, to) = (c.g[T1][0] as u32, c.g[A1][0] as u32);
        let mut res = 0;
        for i in 0..24 {
            let k = DC_SCRIPT + 12 * i;
            if c.bus.read32(k) == obj && c.bus.read32(k + 4) == to {
                res = c.bus.read32(k + 8);
                break;
            }
        }
        c.g[V0][0] = sx(res);
        c.pc = c.g[RA][0] as u32;
    }

    fn pool(i: u32) -> u32 {
        if i == 5 { TI_VOID } else { POOL + 0x40 * i }
    }

    store_v0!(t_rtti2, a_throw_type_match_rtti_2);
    #[test]
    fn throw_type_match_rtti_2_matches() {
        fakes::hook(0x0041_5840, fake_dyncast);
        run_with(t_rtti2, 0x0041_5260, 1500, rtti_map, &|c, r, seed| {
            for k in 0..8u32 {
                put_str(c, NAMES + 0x10 * k, &[b'n', b'0' + k as u8]);
            }
            c.bus.write16(POOL_VT, 8);
            c.bus.write32(POOL_VT + 4, 0x0070_0100);
            c.bus.write16(POOL_VT + DCAST_SLOT, 0xfff8u16);
            c.bus.write32(POOL_VT + DCAST_SLOT + 4, FAKE_DCAST + 0x200);
            for i in 0..6u32 {
                let o = pool(i);
                c.bus.write32(o, NAMES + 0x10 * (r.next_u32() % 8));
                c.bus.write32(o + 4, POOL_VT);
                let pointee = if i < 5 && r.next_u32() % 6 != 0 {
                    pool(i + 1 + r.next_u32() % (5 - i))
                } else {
                    0
                };
                c.bus.write32(o + PT_TYPE, pointee);
                c.bus.write32(o + AT_ATTR, r.next_u32() % 4);
            }
            let chance = [
                [10u32, 50, 90][(r.next_u32() % 3) as usize],
                [10u32, 50, 90][(r.next_u32() % 3) as usize],
                [10u32, 50, 90][(r.next_u32() % 3) as usize],
                [10u32, 50, 90][(r.next_u32() % 3) as usize],
            ];
            let kinds = [
                TF16_USER_TYPE_INFO,
                TF19_POINTER_TYPE_INFO,
                TF16_ATTR_TYPE_INFO,
                TF16_FUNC_TYPE_INFO,
            ];
            let mut at = DC_SCRIPT;
            for i in 0..6u32 {
                for (k, to) in kinds.iter().enumerate() {
                    let res = if r.next_u32() % 100 < chance[k] {
                        pool(i)
                    } else {
                        0
                    };
                    c.bus.write32(at, pool(i));
                    c.bus.write32(at + 4, *to);
                    c.bus.write32(at + 8, res);
                    at += 12;
                }
            }
            c.bus.write32(DC_GATE, DC_MAGIC);
            c.bus.write32(DC_N, 0);
            c.g[A0][0] = pool(r.next_u32() % 5) as u64;
            c.g[A1][0] = pool(r.next_u32() % 6) as u64;
            c.g[A2][0] = (DATA + 0x4000 + 4 * seed) as u64;
        });
        assert!(
            MAX_CASTS.load(std::sync::atomic::Ordering::Relaxed) >= 12,
            "the fixtures never reach the multi-level pointer loop"
        );
    }

    // __is_pointer: null (false, no call), and a type info whose cast answers 0 or an address.
    store_v0!(t_isp, a_is_pointer);
    #[test]
    fn is_pointer_matches() {
        fakes::hook(0x0041_5840, fake_dyncast);
        run(t_isp, 0x0041_5728, &|c, _r, seed| {
            c.bus
                .write16(POOL_VT, if seed % 2 == 0 { 8 } else { 0xfff8u16 });
            c.bus.write32(POOL_VT + 4, 0x0070_0100);
            c.bus.write32(POOL, NAMES);
            c.bus.write32(POOL + 4, POOL_VT);
            c.bus.write32(DC_SCRIPT, POOL);
            c.bus.write32(DC_SCRIPT + 4, TF19_POINTER_TYPE_INFO);
            c.bus
                .write32(DC_SCRIPT + 8, if seed % 3 == 0 { 0 } else { POOL });
            c.bus.write32(DC_GATE, DC_MAGIC);
            c.bus.write32(DC_N, 0);
            c.g[A0][0] = if seed % 5 == 0 { 0 } else { POOL as u64 };
        });
    }

    // --- Lists n4-rtti-4 and n4-rtti-5. ---

    // __rtti_attr / func / ptmf / ptmd / array: obj null (nothing written, `0x4a0000` in v0) and
    // set (all the stores, the vtable word returned).
    macro_rules! builder_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, seed| {
                    c.g[A0][0] = if seed % 4 == 0 { 0 } else { OBJ_A as u64 };
                });
            }
        };
    }
    builder_test!(rtti_attr_matches, t_ra, a_rtti_attr, 0x0041_5798);
    builder_test!(rtti_func_matches, t_rf, a_rtti_func, 0x0041_57c0);
    builder_test!(rtti_ptmf_matches, t_rpf, a_rtti_ptmf, 0x0041_57e0);
    builder_test!(rtti_ptmd_matches, t_rpd, a_rtti_ptmd, 0x0041_5800);
    builder_test!(rtti_array_matches, t_rar, a_rtti_array, 0x0041_5820);

    // The fundamental type infos: the slot empty (filled) or already filled, by seed.
    macro_rules! fund_test {
        ($test:ident, $typed:ident, $adapter:ident, $entry:literal, $k:literal) => {
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($typed, $entry, &|c, _r, seed| {
                    c.bus.write32(
                        FUND_SLOTS + 8 * $k,
                        if seed % 2 == 0 { 0 } else { 0x0050_3000 },
                    );
                });
            }
        };
    }
    fund_test!(tfx_matches, t_f0, a_tfx, 0x0041_5928, 0);
    fund_test!(tfl_matches, t_f1, a_tfl, 0x0041_5960, 1);
    fund_test!(tfi_matches, t_f2, a_tfi, 0x0041_5998, 2);
    fund_test!(tfs_matches, t_f3, a_tfs, 0x0041_59d0, 3);
    fund_test!(tfb_matches, t_f4, a_tfb, 0x0041_5a08, 4);
    fund_test!(tfc_matches, t_f5, a_tfc, 0x0041_5a40, 5);
    fund_test!(tfw_matches, t_f6, a_tfw, 0x0041_5a78, 6);
    fund_test!(tfr_matches, t_f7, a_tfr, 0x0041_5ab0, 7);
    fund_test!(tfd_matches, t_f8, a_tfd, 0x0041_5ae8, 8);
    fund_test!(tff_matches, t_f9, a_tff, 0x0041_5b20, 9);
    fund_test!(tfui_matches, t_f10, a_tfui, 0x0041_5b58, 10);
    fund_test!(tful_matches, t_f11, a_tful, 0x0041_5b90, 11);
    fund_test!(tfux_matches, t_f12, a_tfux, 0x0041_5bc8, 12);
    fund_test!(tfus_matches, t_f13, a_tfus, 0x0041_5c00, 13);
    fund_test!(tfuc_matches, t_f14, a_tfuc, 0x0041_5c38, 14);
    fund_test!(tfsc_matches, t_f15, a_tfsc, 0x0041_5c70, 15);

    // __dynamic_cast: the three getters are fakes outside the game image answered by the map
    // (the from / to / sub type infos); `from`'s vtable `dcast` slot (delta +8, -8 or 0 by seed)
    // points at another fake whose answer is a hash of `t0` and `t1`, so a wrong fifth or sixth
    // argument shows in the result; the call log compares `this + delta`, the target type info,
    // `require_public` and the address.
    const DC4_FROM: u32 = 0x0070_1000;
    const DC4_TO: u32 = 0x0070_2000;
    const DC4_SUB: u32 = 0x0070_3000;
    const DC4_SLOTFN: u32 = 0x0070_4000;
    const DC4_OBJ_SUB: u32 = DATA + 0x500;

    fn dc4_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            DC4_FROM => Map::AsWith(*r, OBJ_A as u64),
            DC4_TO => Map::AsWith(*r, OBJ_B as u64),
            DC4_SUB => Map::AsWith(*r, DC4_OBJ_SUB as u64),
            DC4_SLOTFN => {
                let (t0, t1) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
                let v = (t1 ^ t0.rotate_left(7)).wrapping_mul(0x9e37_79b1) | 1;
                Map::AsWith(*r, sx(v))
            }
            _ => rtti_map(c, r),
        }
    }

    store_v0!(t_dc4, a_dynamic_cast);
    #[test]
    fn dynamic_cast_matches() {
        run_with(t_dc4, 0x0041_5840, SEEDS, dc4_map, &|c, r, seed| {
            c.bus.write32(OBJ_A + TI_VTABLE, VTAB);
            let delta = [8u16, 0xfff8, 0][(seed % 3) as usize];
            c.bus.write16(VTAB + DCAST_SLOT, delta);
            c.bus.write32(VTAB + DCAST_SLOT + 4, DC4_SLOTFN);
            c.g[A0][0] = DC4_FROM as u64;
            c.g[A1][0] = DC4_TO as u64;
            c.g[A2][0] = (seed & 1) as u64;
            c.g[A3][0] = r.next_u32() as u64;
            c.g[T0][0] = DC4_SUB as u64;
            c.g[T1][0] = r.next_u32() as u64;
        });
    }
}

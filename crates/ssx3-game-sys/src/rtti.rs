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
//! Not reproduced on purpose: cycle charges, stack frames and the saved registers.
//! Every function returns what the old body left in `v0` (a destructor: the vtable word, or
//! `operator delete`'s result when it deleted).

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `operator delete(void *)` (`__builtin_delete`).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const STRCMP: u32 = 0x0041_65a8;
const RTTI_SI: u32 = 0x0041_4c00;
const RTTI_USER: u32 = 0x0041_4c20;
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
    Ok(if gcall(c, STRCMP, [a, b])? == 0 {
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
    Ok((gcall(c, STRCMP, [a, b])? == 0) as u32)
}

/// `bool type_info::operator!=(const type_info &) const` (0x4151b8): `!(*this == other)`.
pub fn type_info_ne(c: &mut Cpu, this: u32, other: u32) -> R<u32> {
    Ok(gcall(c, TYPE_INFO_EQ, [this, other])? ^ 1)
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
    Ok(gcall(c, STRCMP, [a, b])? >> 31)
}

// --- RCMP type_info getters. -----------------------------------------------------------------------

/// Shared body of the single-base getters: the registry `slot` is built with
/// `__rtti_user(slot, name)` when nothing installed it yet; the result is the slot's address.
fn tf_single_base(c: &mut Cpu, slot: u32, name: u32) -> R<u32> {
    if c.lw(slot) == 0 {
        gcall(c, RTTI_USER, [slot, name])?;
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
            gcall(c, RTTI_USER, [SLOT_CODEC, NAME_CODEC])?;
        }
        gcall(c, RTTI_SI, [TI_SONY_CODEC, NAME_SONY_CODEC, SLOT_CODEC])?;
    }
    Ok(TI_SONY_CODEC)
}

// --- Register adapters. --------------------------------------------------------------------------

fn a_throw_type_match(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = throw_type_match(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_exception_what(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = exception_what(c, arg(c, 0));
    done(c, ra, r);
}

macro_rules! dtor_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, arg(c, 0), arg(c, 1));
            done(c, ra, r);
        }
    };
}
dtor_adapter!(a_bad_exception_dtor, bad_exception_dtor);
dtor_adapter!(a_exception_dtor, exception_dtor);
dtor_adapter!(a_bad_typeid_dtor, bad_typeid_dtor);
dtor_adapter!(a_bad_cast_dtor, bad_cast_dtor);
dtor_adapter!(a_type_info_dtor, type_info_dtor);

macro_rules! this_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let v = $f(c, arg(c, 0));
            set_ret(c, v);
            ret(c);
        }
    };
}
this_adapter!(a_bad_exception_ctor, bad_exception_ctor);
this_adapter!(a_exception_ctor, exception_ctor);
this_adapter!(a_bad_typeid_ctor, bad_typeid_ctor);
this_adapter!(a_bad_cast_ctor, bad_cast_ctor);
this_adapter!(a_type_info_name, type_info_name);

macro_rules! pair_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, arg(c, 0), arg(c, 1));
            done(c, ra, r);
        }
    };
}
pair_adapter!(a_type_info_eq, type_info_eq);
pair_adapter!(a_type_info_ne, type_info_ne);
pair_adapter!(a_type_info_before, type_info_before);

fn a_type_info_ctor(c: &mut Cpu) {
    let v = type_info_ctor(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

macro_rules! tf_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c);
            done(c, ra, r);
        }
    };
}
tf_adapter!(a_tfq24rcmp5codec, tfq24rcmp5codec);
tf_adapter!(a_tfq24rcmp7decoder, tfq24rcmp7decoder);
tf_adapter!(a_tfq24rcmp11rcmp_system, tfq24rcmp11rcmp_system);
tf_adapter!(a_tf23ps2_sony_codec_internal, tf23ps2_sony_codec_internal);

/// The replacements of this unit: (address, register adapter, name).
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
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{Rng, DATA};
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
    store_v0!(o_ttm, ssx3_ee::s15::f_004103d8__generated);
    store_v0!(t_ttm, a_throw_type_match);
    #[test]
    fn throw_type_match_matches() {
        run(o_ttm, t_ttm, 0x0041_03d8, &|c, _r, seed| {
            put_str(c, STR_A, b"typeA");
            put_str(c, STR_B, if seed % 2 == 0 { b"typeA" } else { b"typeB" });
            c.g[A0][0] = STR_A as u64;
            c.g[A1][0] = STR_B as u64;
        });
    }

    // exception_what: calls the slot (a fake: the target lies beyond the game image, so no
    // real code runs with a frame laid out differently by the two sides), reads the word its result points at.
    store_v0!(o_what, ssx3_ee::s15::f_00412e10__generated);
    store_v0!(t_what, a_exception_what);
    #[test]
    fn exception_what_matches() {
        run(o_what, t_what, 0x0041_2e10, &|c, r, _seed| {
            c.bus.write32(OBJ_A, VTAB);
            c.bus
                .write32(VTAB + EXC_WHAT_SLOT, 0x0070_0000 + (r.next_u32() & 0xff0));
            c.g[A0][0] = OBJ_A as u64;
        });
    }

    // Destructors: a1 low bit set (delete called, its result returned) and clear (the vtable
    // word returned), both from the scrambled a1.
    macro_rules! dtor_test {
        ($test:ident, $old:ident, $typed:ident, $gen:ident, $adapter:ident, $entry:literal) => {
            store_v0!($old, ssx3_ee::s15::$gen);
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($old, $typed, $entry, &|c, _r, seed| {
                    c.g[A0][0] = OBJ_A as u64;
                    let a1 = c.g[A1][0] as u32;
                    c.g[A1][0] = ((a1 & !1) | (seed & 1)) as u64;
                });
            }
        };
    }
    dtor_test!(
        bad_exception_dtor_matches,
        o_bed,
        t_bed,
        f_00412e38__generated,
        a_bad_exception_dtor,
        0x0041_2e38
    );
    dtor_test!(
        exception_dtor_matches,
        o_ed,
        t_ed,
        f_00412ed0__generated,
        a_exception_dtor,
        0x0041_2ed0
    );
    dtor_test!(
        type_info_dtor_matches,
        o_tid,
        t_tid,
        f_00414b68__generated,
        a_type_info_dtor,
        0x0041_4b68
    );
    dtor_test!(
        bad_typeid_dtor_matches,
        o_btd,
        t_btd,
        f_00415088__generated,
        a_bad_typeid_dtor,
        0x0041_5088
    );
    dtor_test!(
        bad_cast_dtor_matches,
        o_bcd,
        t_bcd,
        f_00415120__generated,
        a_bad_cast_dtor,
        0x0041_5120
    );

    // Constructors and `name`: straight-line stores.
    macro_rules! this_test {
        ($test:ident, $old:ident, $typed:ident, $gen:ident, $adapter:ident, $entry:literal) => {
            store_v0!($old, ssx3_ee::s15::$gen);
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($old, $typed, $entry, &|c, _r, _seed| {
                    c.g[A0][0] = OBJ_A as u64;
                    c.bus.write32(OBJ_A, STR_A);
                });
            }
        };
    }
    this_test!(
        bad_exception_ctor_matches,
        o_bec,
        t_bec,
        f_00412e68__generated,
        a_bad_exception_ctor,
        0x0041_2e68
    );
    this_test!(
        exception_ctor_matches,
        o_ec,
        t_ec,
        f_00412f00__generated,
        a_exception_ctor,
        0x0041_2f00
    );
    this_test!(
        bad_typeid_ctor_matches,
        o_btc,
        t_btc,
        f_004150b8__generated,
        a_bad_typeid_ctor,
        0x0041_50b8
    );
    this_test!(
        bad_cast_ctor_matches,
        o_bcc,
        t_bcc,
        f_00415150__generated,
        a_bad_cast_ctor,
        0x0041_5150
    );
    this_test!(
        type_info_name_matches,
        o_tin,
        t_tin,
        f_004151d8__generated,
        a_type_info_name,
        0x0041_51d8
    );

    store_v0!(o_tic, ssx3_ee::s15::f_004151e0__generated);
    store_v0!(t_tic, a_type_info_ctor);
    #[test]
    fn type_info_ctor_matches() {
        run(o_tic, t_tic, 0x0041_51e0, &|c, r, _seed| {
            c.g[A0][0] = OBJ_A as u64;
            c.g[A1][0] = (DATA + (r.next_u32() & 0xfff0)) as u64;
        });
    }

    // type_info ==, != and before: same object (no strcmp), equal strings, less, greater.
    macro_rules! pair_test {
        ($test:ident, $old:ident, $typed:ident, $gen:ident, $adapter:ident, $entry:literal) => {
            store_v0!($old, ssx3_ee::s15::$gen);
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($old, $typed, $entry, &|c, _r, seed| two_infos(c, seed));
            }
        };
    }
    pair_test!(
        type_info_eq_matches,
        o_eq,
        t_eq,
        f_00414b98__generated,
        a_type_info_eq,
        0x0041_4b98
    );
    pair_test!(
        type_info_ne_matches,
        o_ne,
        t_ne,
        f_004151b8__generated,
        a_type_info_ne,
        0x0041_51b8
    );
    pair_test!(
        type_info_before_matches,
        o_bf,
        t_bf,
        f_00415238__generated,
        a_type_info_before,
        0x0041_5238
    );

    // The getters: the slot built (zero) and already installed (nonzero), by seed.
    macro_rules! tf_test {
        ($test:ident, $old:ident, $typed:ident, $gen:ident, $adapter:ident, $entry:literal, $slot:expr) => {
            store_v0!($old, ssx3_ee::s15::$gen);
            store_v0!($typed, $adapter);
            #[test]
            fn $test() {
                run($old, $typed, $entry, &|c, _r, seed| {
                    c.bus
                        .write32($slot, if seed % 2 == 0 { 0 } else { 0x0050_1000 });
                });
            }
        };
    }
    tf_test!(
        tfq24rcmp5codec_matches,
        o_t1,
        t_t1,
        f_0042e2b0__generated,
        a_tfq24rcmp5codec,
        0x0042_e2b0,
        SLOT_CODEC
    );
    tf_test!(
        tfq24rcmp7decoder_matches,
        o_t2,
        t_t2,
        f_0042e458__generated,
        a_tfq24rcmp7decoder,
        0x0042_e458,
        SLOT_DECODER
    );
    tf_test!(
        tfq24rcmp11rcmp_system_matches,
        o_t3,
        t_t3,
        f_0042e4c8__generated,
        a_tfq24rcmp11rcmp_system,
        0x0042_e4c8,
        SLOT_RCMP_SYSTEM
    );

    // PS2_SONY_CODEC_INTERNAL: info built (seed % 4 >= 2: nothing called), else the CODEC
    // slot missing (seed % 4 = 0: `__rtti_user` then `__rtti_si`) or present (1: `__rtti_si`).
    store_v0!(o_sony, ssx3_ee::s15::f_0042e200__generated);
    store_v0!(t_sony, a_tf23ps2_sony_codec_internal);
    #[test]
    fn tf23ps2_sony_codec_internal_matches() {
        run(o_sony, t_sony, 0x0042_e200, &|c, _r, seed| {
            c.bus
                .write32(TI_SONY_CODEC, if seed % 4 >= 2 { 0x0050_2000 } else { 0 });
            c.bus
                .write32(SLOT_CODEC, if seed % 4 == 1 { 0x0050_1000 } else { 0 });
        });
    }
}

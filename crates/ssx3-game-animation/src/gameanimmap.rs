//! `src/animation/gameanimmap.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-gameanimmap-1`): the animation map's static initialisers and constructor
//! stubs, the heading-offset setter and the two trivial hooks.
//!
//! The two static initialisers (`AnimTables_StaticInitDestroy`, `AnimMath_StaticInitDestroy`)
//! only store constants into guest globals that register-level code reads (the animation curve
//! tables at `0x4fe420..0x4fefe0`, the invalid-anim key at `gp + 0x2860`). The old bodies load
//! most constants from the game's literal pool (`gp - 0x3400 ..`, which never changes) and store
//! them in a fixed order; the tables below are those stores with the pool loads resolved against
//! the game image (`orig/SLUS_207.72`), in the old store order. They act only for
//! `initialize != 0` and priority `0xffff`.
//!
//! `XForm_SetRotationZ` (`cRiderAnimBase::setHeadingOffset`) builds a quaternion from half the
//! negated angle: the sine and cosine come from `Math_SinCos` (a guest call by address, with the
//! two result slots lent guest memory, `scratch::lend`), the axis is `t4vect_ZAxis`. The multiplies go
//! through [`FpuF32`] in the old operation order.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register-save spills, the scratch
//! values the old bodies left in registers (the initialisers' `f` and `gpr` leftovers, `v0` of the
//! void functions), event delivery. `AnimData_Identity` returns its first argument and nothing
//! else is observable (the old body only spilled the argument registers to its own frame).

/// `AnimMath_StaticInitDestroy(init, priority)` and `AnimTables_StaticInitDestroy(init,
/// priority)`, called by the constructor stubs.
#[cfg(test)]
const ANIM_MATH_STATIC_INIT: u32 = 0x0031_50f8;
use crate::abi::{arg, ret};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// The priority the static initialisers act on.
const INIT_PRIORITY: u32 = 0xffff;
/// `t4vect_Origin` and `t4vect_ZAxis`.
const T4VECT_ORIGIN: u32 = 0x004f_f130;
const T4VECT_ZAXIS: u32 = 0x004f_f160;
/// The result slots of `Math_SinCos` in the lent memory.
const SINCOS_SIN: u32 = 0x0;
const SINCOS_COS: u32 = 0x4;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The words `AnimTables_StaticInitDestroy` writes, in store order: (address, value), the literal-pool loads resolved against the game image.
const TABLES_WORDS: &[(u32, u32)] = &[
    (0x004fe95c, 0x3e99999a),
    (0x004fe97c, 0x3e80155d),
    (0x004fe99c, 0x3f6298bb),
    (0x004fe920, 0x00000000),
    (0x004fe93c, 0x3e4ccccd),
    (0x004fe940, 0x00000000),
    (0x004fe948, 0x3ecccccd),
    (0x004fe950, 0x3f19999a),
    (0x004fe954, 0x3f99999a),
    (0x004fe960, 0x00000000),
    (0x004fe964, 0x3e4ccccd),
    (0x004fe968, 0x42221206),
    (0x004fe96c, 0x3f4e38b9),
    (0x004fe970, 0x424bc7c8),
    (0x004fe974, 0x3eb64fdb),
    (0x004fe980, 0x00000000),
    (0x004fe984, 0x3fe019e3),
    (0x004fe988, 0x42458069),
    (0x004fe98c, 0x3fde0fe4),
    (0x004fe990, 0x429ff141),
    (0x004fe994, 0x3fe022bc),
    (0x004fe9a0, 0x00000000),
    (0x004fe924, 0x3e4ccccd),
    (0x004fe928, 0x3ecccccd),
    (0x004fe92c, 0x3ecccccd),
    (0x004fe930, 0x3f19999a),
    (0x004fe934, 0x3ecccccd),
    (0x004fe938, 0x3f800000),
    (0x004fe944, 0x3e99999a),
    (0x004fe94c, 0x3f99999a),
    (0x004fe958, 0x3f800000),
    (0x004fe978, 0x42f00000),
    (0x004fe998, 0x42f00000),
    (0x004fe9a4, 0x4223d6a1),
    (0x004fe9bc, 0x41200000),
    (0x004fea1c, 0x3f6741c0),
    (0x004fe9a8, 0x41a69f56),
    (0x004fe9b0, 0x424855b5),
    (0x004fe9c0, 0x00000000),
    (0x004fe9c4, 0x3f87dc48),
    (0x004fe9c8, 0x41a53d08),
    (0x004fe9cc, 0x3f8d21ff),
    (0x004fe9d0, 0x42880000),
    (0x004fe9d4, 0x3f82edbb),
    (0x004fe9dc, 0x3f800000),
    (0x004fe9e0, 0x00000000),
    (0x004fe9e8, 0x41b4ecc0),
    (0x004fe9f0, 0x4226daa0),
    (0x004fe9fc, 0x00000000),
    (0x004fea00, 0x00000000),
    (0x004fea04, 0x3f737c03),
    (0x004fea08, 0x423671f9),
    (0x004fea0c, 0x3f73f195),
    (0x004fea10, 0x42c87439),
    (0x004fea14, 0x3f735771),
    (0x004fea20, 0x00000000),
    (0x004fea24, 0x3f4dd0fa),
    (0x004fea28, 0x422063d7),
    (0x004fe9ac, 0x41200000),
    (0x004fe9b4, 0x41200000),
    (0x004fe9b8, 0x42f00000),
    (0x004fe9d8, 0x42f00000),
    (0x004fe9f8, 0x42f00000),
    (0x004fe9e4, 0x00000000),
    (0x004fe9ec, 0x00000000),
    (0x004fe9f4, 0x00000000),
    (0x004fea18, 0x42f00000),
    (0x004fea2c, 0x3f439d1b),
    (0x004fea3c, 0x3f3334e7),
    (0x004fea50, 0x3effeeb3),
    (0x004fea60, 0x3e04a01b),
    (0x004fea70, 0x3e65a6c6),
    (0x004fea7c, 0x39d349bf),
    (0x004fea80, 0x3eee2fbe),
    (0x004fea90, 0x3e36323c),
    (0x004feaa0, 0x3ee1e18f),
    (0x004feab0, 0x3f004157),
    (0x004feaac, 0x3ee1309c),
    (0x004fea30, 0x42b5cfab),
    (0x004fea34, 0x3f43fe8f),
    (0x004fea40, 0x3f800000),
    (0x004fea4c, 0x3f000000),
    (0x004fea5c, 0x00000000),
    (0x004fea6c, 0x00000000),
    (0x004fea74, 0x3f70b2fb),
    (0x004fea78, 0x3f0ae1ac),
    (0x004fea84, 0x3ea4b685),
    (0x004fea88, 0x3f7e8d54),
    (0x004fea8c, 0x00000000),
    (0x004fea9c, 0x00000000),
    (0x004feaa4, 0x3ed3e8de),
    (0x004feaa8, 0x3ea46aa1),
    (0x004fea38, 0x42f00000),
    (0x004fea44, 0x3f800000),
    (0x004fea48, 0x3f800000),
    (0x004fea54, 0x3f800000),
    (0x004fea58, 0x3f800000),
    (0x004fea64, 0x3f800000),
    (0x004fea68, 0x3f800000),
    (0x004fea94, 0x3f800000),
    (0x004fea98, 0x3f800000),
    (0x004feab4, 0x3e7e75bc),
    (0x004feac0, 0x3e8dc24c),
    (0x004fead0, 0x3f64c5da),
    (0x004feadc, 0x3f5e6517),
    (0x004feb0c, 0x3f0ccccd),
    (0x004feabc, 0x3f800000),
    (0x004feac8, 0x3e0975f3),
    (0x004feac4, 0x3f23ba56),
    (0x004feacc, 0x00000000),
    (0x004fead8, 0x3f01512f),
    (0x004fead4, 0x3f06bead),
    (0x004feae0, 0x3f800000),
    (0x004feaec, 0x3f800000),
    (0x004feaf0, 0x3f800000),
    (0x004feafc, 0x00000000),
    (0x004feb00, 0x3f800000),
    (0x004feb08, 0x3f08f5c3),
    (0x004feb10, 0x3f800000),
    (0x004feb1c, 0x3f800000),
    (0x004feb20, 0x3f800000),
    (0x004feb2c, 0x3f800000),
    (0x004feb30, 0x00000000),
    (0x004feab8, 0x3f800000),
    (0x004feae4, 0x3f800000),
    (0x004feae8, 0x3f800000),
    (0x004feaf4, 0x00000000),
    (0x004feaf8, 0x00000000),
    (0x004feb04, 0x3f0ccccd),
    (0x004feb14, 0x3f800000),
    (0x004feb18, 0x3f800000),
    (0x004feb24, 0x3f800000),
    (0x004feb28, 0x3f800000),
    (0x004feb34, 0x3b83126f),
    (0x004feb38, 0x42200000),
    (0x004feb3c, 0x3c8b4396),
    (0x004feb8c, 0x3eb333b9),
    (0x004feb4c, 0x3d8f5c29),
    (0x004feb50, 0x00000000),
    (0x004feb6c, 0x3d8f5c29),
    (0x004feb70, 0x00000000),
    (0x004feb74, 0x3c447e4a),
    (0x004feb78, 0x41c80000),
    (0x004feb7c, 0x3e08897f),
    (0x004feb80, 0x42a20000),
    (0x004feb84, 0x3e88891a),
    (0x004feb90, 0x00000000),
    (0x004febac, 0x3d8f5c29),
    (0x004febb0, 0x00000000),
    (0x004feb48, 0x42f00000),
    (0x004feb40, 0x42a00000),
    (0x004feb44, 0x3d23d70a),
    (0x004feb68, 0x42f00000),
    (0x004feb54, 0x3b83126f),
    (0x004feb58, 0x42200000),
    (0x004feb5c, 0x3c8b4396),
    (0x004feb60, 0x42a00000),
    (0x004feb64, 0x3d23d70a),
    (0x004feb88, 0x42f00000),
    (0x004feba8, 0x42f00000),
    (0x004feb94, 0x3b83126f),
    (0x004feb98, 0x42200000),
    (0x004feb9c, 0x3c8b4396),
    (0x004feba0, 0x42a00000),
    (0x004feba4, 0x3d23d70a),
    (0x004febb8, 0x42860000),
    (0x004febbc, 0x3e15ec81),
    (0x004febc0, 0x42ca0000),
    (0x004febb4, 0x00000000),
    (0x004febc4, 0x3ed37e91),
    (0x004febec, 0x3d906b38),
    (0x004fec0c, 0x3fd5c28f),
    (0x004febcc, 0x3f6666aa),
    (0x004febd0, 0x00000000),
    (0x004febd4, 0x3b7c5048),
    (0x004febd8, 0x41900000),
    (0x004febe0, 0x42a40000),
    (0x004febf0, 0x00000000),
    (0x004febfc, 0x3e8369db),
    (0x004fec00, 0x42c20000),
    (0x004fec04, 0x3f41b4ee),
    (0x004fec10, 0x00000000),
    (0x004fec2c, 0x3f6666aa),
    (0x004fec30, 0x00000000),
    (0x004febc8, 0x42f00000),
    (0x004febdc, 0x3d906b38),
    (0x004febe4, 0x3d906b38),
    (0x004febe8, 0x42f00000),
    (0x004febf8, 0x42860000),
    (0x004fec08, 0x42f00000),
    (0x004febf4, 0x3c8b4396),
    (0x004fec18, 0x42860000),
    (0x004fec1c, 0x3e15ec81),
    (0x004fec20, 0x42ca0000),
    (0x004fec24, 0x3ed37e91),
    (0x004fec28, 0x42f00000),
    (0x004fec14, 0x00000000),
    (0x004fec38, 0x42860000),
    (0x004fec3c, 0x3e15ec81),
    (0x004fec40, 0x42ca0000),
    (0x004fec44, 0x3ed37e91),
    (0x004fec48, 0x42f00000),
    (0x004fec34, 0x00000000),
    (0x004fec4c, 0x3f6666aa),
    (0x004fec6c, 0x3e088872),
    (0x004fecac, 0x3ea2222d),
    (0x004feccc, 0x3dfc9603),
    (0x004fec50, 0x00000000),
    (0x004fec58, 0x41f00000),
    (0x004fec5c, 0x3d4ccccd),
    (0x004fec64, 0x3deeee95),
    (0x004fec70, 0x00000000),
    (0x004fec8c, 0x3d8f5c29),
    (0x004fec90, 0x00000000),
    (0x004fec94, 0x3c453f3a),
    (0x004fec98, 0x41e00000),
    (0x004fec9c, 0x3e0888b5),
    (0x004feca0, 0x42a60000),
    (0x004feca4, 0x3e888894),
    (0x004fecb0, 0x00000000),
    (0x004fecb8, 0x42480000),
    (0x004fecbc, 0x3d681b3d),
    (0x004fecc0, 0x42a13333),
    (0x004fecd0, 0x00000000),
    (0x004fec68, 0x42f00000),
    (0x004fec54, 0x00000000),
    (0x004fec60, 0x42a00000),
    (0x004fec88, 0x42f00000),
    (0x004fec74, 0x3b83126f),
    (0x004fec78, 0x42200000),
    (0x004fec7c, 0x3c8b4396),
    (0x004fec80, 0x42a00000),
    (0x004fec84, 0x3d23d70a),
    (0x004feca8, 0x42f00000),
    (0x004fecc8, 0x42f00000),
    (0x004fecb4, 0x3d681b3d),
    (0x004fecc4, 0x3dfc9603),
    (0x004fecd4, 0x00000000),
    (0x004fed4c, 0x3d8f5c29),
    (0x004fecec, 0x3f6666aa),
    (0x004fecf0, 0x00000000),
    (0x004fed0c, 0x3f6666aa),
    (0x004fed10, 0x00000000),
    (0x004fed2c, 0x3f6666aa),
    (0x004fed30, 0x00000000),
    (0x004fed34, 0x3b83126f),
    (0x004fed38, 0x42200000),
    (0x004fed3c, 0x3c8b4396),
    (0x004fed40, 0x42a00000),
    (0x004fed44, 0x3d23d70a),
    (0x004fed50, 0x00000000),
    (0x004fed58, 0x42860000),
    (0x004fecd8, 0x42860000),
    (0x004fecdc, 0x3e15ec81),
    (0x004fece0, 0x42ca0000),
    (0x004fece4, 0x3ed37e91),
    (0x004fece8, 0x42f00000),
    (0x004fecf8, 0x42860000),
    (0x004fecfc, 0x3e15ec81),
    (0x004fed00, 0x42ca0000),
    (0x004fed04, 0x3ed37e91),
    (0x004fed08, 0x42f00000),
    (0x004fecf4, 0x00000000),
    (0x004fed18, 0x42860000),
    (0x004fed1c, 0x3e15ec81),
    (0x004fed20, 0x42ca0000),
    (0x004fed24, 0x3ed37e91),
    (0x004fed28, 0x42f00000),
    (0x004fed14, 0x00000000),
    (0x004fed48, 0x42f00000),
    (0x004fed54, 0x00000000),
    (0x004fed5c, 0x3e15ec81),
    (0x004fed6c, 0x3f6666aa),
    (0x004fedcc, 0x3f000000),
    (0x004feddc, 0x3d233376),
    (0x004fed60, 0x42ca0000),
    (0x004fed64, 0x3ed37e91),
    (0x004fed68, 0x42f00000),
    (0x004fed70, 0x3f800000),
    (0x004fed7c, 0x00000000),
    (0x004fed80, 0x3f800000),
    (0x004fed8c, 0x00000000),
    (0x004fed90, 0x3f800000),
    (0x004fed9c, 0x3f800000),
    (0x004feda0, 0x3f800000),
    (0x004fedac, 0x3f000000),
    (0x004fedb0, 0x3f800000),
    (0x004fedbc, 0x3f000000),
    (0x004fedc0, 0x3f800000),
    (0x004fedd0, 0x3f800000),
    (0x004fedd4, 0x3f48665e),
    (0x004fedd8, 0x3d7ccd10),
    (0x004fede0, 0x3f800000),
    (0x004fed74, 0x00000000),
    (0x004fed78, 0x00000000),
    (0x004fed84, 0x00000000),
    (0x004fed88, 0x00000000),
    (0x004fed94, 0x3f800000),
    (0x004fed98, 0x3f800000),
    (0x004feda4, 0x3f000000),
    (0x004feda8, 0x3f800000),
    (0x004fedb4, 0x3f000000),
    (0x004fedb8, 0x3f800000),
    (0x004fedc4, 0x3f000000),
    (0x004fedc8, 0x3f800000),
    (0x004fede4, 0x3f800000),
    (0x004fedf0, 0x3f7d198b),
    (0x004fee3c, 0x3d266666),
    (0x004fee5c, 0x3eb5332b),
    (0x004fede8, 0x3f4c7fdc),
    (0x004fedec, 0x00000000),
    (0x004fedf4, 0x3f6c4d01),
    (0x004fedf8, 0x3eafad08),
    (0x004fedfc, 0x00000000),
    (0x004fee00, 0x3f800000),
    (0x004fee0c, 0x3f800000),
    (0x004fee10, 0x3f800000),
    (0x004fee18, 0x3f4c3255),
    (0x004fee1c, 0x00000000),
    (0x004fee20, 0x3f800000),
    (0x004fee24, 0x3f6c19b1),
    (0x004fee28, 0x3eaf0004),
    (0x004fee2c, 0x00000000),
    (0x004fee30, 0x3f800000),
    (0x004fee34, 0x3f48e64b),
    (0x004fee38, 0x3d780022),
    (0x004fee40, 0x3f800000),
    (0x004fee48, 0x3ee66666),
    (0x004fee4c, 0x3f800000),
    (0x004fee50, 0x3f800000),
    (0x004fee54, 0x3ea80022),
    (0x004fee60, 0x3f800000),
    (0x004fee04, 0x3f800000),
    (0x004fee08, 0x3f800000),
    (0x004fee14, 0x3f800000),
    (0x004fee44, 0x3f4ccccd),
    (0x004fee58, 0x3f800000),
    (0x004fee64, 0x3f800000),
    (0x004fee68, 0x3f800000),
    (0x004fee6c, 0x3f800000),
    (0x004feed0, 0x3f336178),
    (0x004feeec, 0x3d29d51b),
    (0x004fee70, 0x3f800000),
    (0x004fee7c, 0x3f800000),
    (0x004fee80, 0x3f800000),
    (0x004fee84, 0x3f5c800f),
    (0x004fee88, 0x3ec332f0),
    (0x004fee8c, 0x00000000),
    (0x004fee90, 0x3f800000),
    (0x004fee9c, 0x3f800000),
    (0x004feea0, 0x3f800000),
    (0x004feea4, 0x3ea61cbd),
    (0x004feeac, 0x00000000),
    (0x004feeb0, 0x3f800000),
    (0x004feebc, 0x3f800000),
    (0x004feec0, 0x3f800000),
    (0x004feecc, 0x00000000),
    (0x004feedc, 0x00000000),
    (0x004feee0, 0x3f800000),
    (0x004feee4, 0x3f48690e),
    (0x004feee8, 0x3d7b84dc),
    (0x004feef0, 0x3f800000),
    (0x004fee74, 0x3f800000),
    (0x004fee78, 0x3f800000),
    (0x004fee94, 0x3f800000),
    (0x004fee98, 0x3f800000),
    (0x004feea8, 0x3f800000),
    (0x004feeb4, 0x3f800000),
    (0x004feeb8, 0x3f800000),
    (0x004feec4, 0x3f800000),
    (0x004feec8, 0x00000000),
    (0x004feed4, 0x00000000),
    (0x004feed8, 0x00000000),
    (0x004feef4, 0x3ea65626),
    (0x004feefc, 0x3eb4a255),
    (0x004fef1c, 0x3efbccd1),
    (0x004fef3c, 0x3f4ccccd),
    (0x004fef00, 0x3f800000),
    (0x004fef08, 0x3f4c386d),
    (0x004fef0c, 0x00000000),
    (0x004fef10, 0x3f800000),
    (0x004fef14, 0x3efcccab),
    (0x004fef20, 0x3f800000),
    (0x004fef2c, 0x3f800000),
    (0x004fef30, 0x3f800000),
    (0x004fef40, 0x3f800000),
    (0x004fef4c, 0x00000000),
    (0x004fef50, 0x3f800000),
    (0x004fef5c, 0x00000000),
    (0x004fef60, 0x3f800000),
    (0x004fef6c, 0x00000000),
    (0x004fef70, 0x3f800000),
    (0x004fef74, 0x3ea7995f),
    (0x004feef8, 0x3f800000),
    (0x004fef04, 0x3f800000),
    (0x004fef18, 0x3f800000),
    (0x004fef24, 0x3f800000),
    (0x004fef28, 0x3f800000),
    (0x004fef34, 0x3f4ccccd),
    (0x004fef38, 0x3f800000),
    (0x004fef44, 0x3f800000),
    (0x004fef48, 0x00000000),
    (0x004fef54, 0x3f800000),
    (0x004fef58, 0x00000000),
    (0x004fef64, 0x3f800000),
    (0x004fef68, 0x00000000),
    (0x004fef78, 0x3f800000),
    (0x004fef7c, 0x3eb53309),
    (0x004fef8c, 0x3d1fbe77),
    (0x004fefcc, 0x3c8fffbd),
    (0x004fefdc, 0x3d219978),
    (0x004fef80, 0x3f800000),
    (0x004fef88, 0x3d79db23),
    (0x004fef90, 0x3f800000),
    (0x004fef98, 0x3f4cccab),
    (0x004fef9c, 0x00000000),
    (0x004fefa0, 0x3f800000),
    (0x004fefa4, 0x3f757ffa),
    (0x004fefa8, 0x3f1d47f1),
    (0x004fefac, 0x00000000),
    (0x004fefb0, 0x3f800000),
    (0x004fefb4, 0x3f6db329),
    (0x004fefb8, 0x3eae1262),
    (0x004fefbc, 0x00000000),
    (0x004fefc0, 0x3f800000),
    (0x004fefc4, 0x3f5fb2ff),
    (0x004fefc8, 0x3e7f4cf5),
    (0x004fefd0, 0x3f800000),
    (0x004fefd4, 0x3f48ccbc),
    (0x004fefd8, 0x3d7b3312),
    (0x004fefe0, 0x3f800000),
    (0x004fefec, 0x00000000),
    (0x004feff0, 0x3f800000),
    (0x004feff4, 0x3f800000),
    (0x004feffc, 0x00000000),
    (0x004fef84, 0x3f800000),
    (0x004fef94, 0x3f800000),
    (0x004fefe4, 0x00000000),
    (0x004fefe8, 0x3f800000),
    (0x004feff8, 0x00000000),
];
/// The words `AnimMath_StaticInitDestroy` writes, in store order.
const MATH_WORDS: &[(u32, u32)] = &[
    (0x004fe430, 0x3effeeb3),
    (0x004fe440, 0x3e04a01b),
    (0x004fe450, 0x3e65a6c6),
    (0x004fe45c, 0x39d349bf),
    (0x004fe460, 0x3eee2fbe),
    (0x004fe470, 0x3e36323c),
    (0x004fe480, 0x3ee1e18f),
    (0x004fe48c, 0x3ee1309c),
    (0x004fe490, 0x3f004157),
    (0x004a5950, 0xffffffff),
    (0x004fe420, 0x3f800000),
    (0x004fe42c, 0x3f000000),
    (0x004fe43c, 0x00000000),
    (0x004fe44c, 0x00000000),
    (0x004fe454, 0x3f70b2fb),
    (0x004fe458, 0x3f0ae1ac),
    (0x004fe464, 0x3ea4b685),
    (0x004fe468, 0x3f7e8d54),
    (0x004fe46c, 0x00000000),
    (0x004fe47c, 0x00000000),
    (0x004fe484, 0x3ed3e8de),
    (0x004fe488, 0x3ea46aa1),
    (0x004fe494, 0x3e7e75bc),
    (0x004fe424, 0x3f800000),
    (0x004fe428, 0x3f800000),
    (0x004fe434, 0x3f800000),
    (0x004fe438, 0x3f800000),
    (0x004fe444, 0x3f800000),
    (0x004fe448, 0x3f800000),
    (0x004fe474, 0x3f800000),
    (0x004fe478, 0x3f800000),
    (0x004fe498, 0x3f800000),
    (0x004fe4a0, 0x3e8dc24c),
    (0x004fe4b0, 0x3f64c5da),
    (0x004fe4bc, 0x3f5e6517),
    (0x004fe4ec, 0x3f0ccccd),
    (0x004fe49c, 0x3f800000),
    (0x004fe4a4, 0x3f23ba56),
    (0x004fe4a8, 0x3e0975f3),
    (0x004fe4ac, 0x00000000),
    (0x004fe4b4, 0x3f06bead),
    (0x004fe4b8, 0x3f01512f),
    (0x004fe4c0, 0x3f800000),
    (0x004fe4cc, 0x3f800000),
    (0x004fe4d0, 0x3f800000),
    (0x004fe4dc, 0x00000000),
    (0x004fe4e0, 0x3f800000),
    (0x004fe4e8, 0x3f08f5c3),
    (0x004fe4f0, 0x3f800000),
    (0x004fe4fc, 0x3f800000),
    (0x004fe500, 0x3f800000),
    (0x004fe50c, 0x3f800000),
    (0x004fe510, 0x3f800000),
    (0x004fe51c, 0x00000000),
    (0x004fe4c4, 0x3f800000),
    (0x004fe4c8, 0x3f800000),
    (0x004fe4d4, 0x00000000),
    (0x004fe4d8, 0x00000000),
    (0x004fe4e4, 0x3f0ccccd),
    (0x004fe4f4, 0x3f800000),
    (0x004fe4f8, 0x3f800000),
    (0x004fe504, 0x3f800000),
    (0x004fe508, 0x3f800000),
    (0x004fe514, 0x00000000),
    (0x004fe518, 0x00000000),
    (0x004fe520, 0x3f800000),
    (0x004fe56c, 0x3f000000),
    (0x004fe57c, 0x3d233376),
    (0x004fe590, 0x3f7d198b),
    (0x004fe52c, 0x00000000),
    (0x004fe530, 0x3f800000),
    (0x004fe53c, 0x3f800000),
    (0x004fe540, 0x3f800000),
    (0x004fe54c, 0x3f000000),
    (0x004fe550, 0x3f800000),
    (0x004fe55c, 0x3f000000),
    (0x004fe560, 0x3f800000),
    (0x004fe570, 0x3f800000),
    (0x004fe574, 0x3f48665e),
    (0x004fe578, 0x3d7ccd10),
    (0x004fe580, 0x3f800000),
    (0x004fe588, 0x3f4c7fdc),
    (0x004fe58c, 0x00000000),
    (0x004fe594, 0x3f6c4d01),
    (0x004fe598, 0x3eafad08),
    (0x004fe59c, 0x00000000),
    (0x004fe5a0, 0x3f800000),
    (0x004fe524, 0x00000000),
    (0x004fe528, 0x00000000),
    (0x004fe534, 0x3f800000),
    (0x004fe538, 0x3f800000),
    (0x004fe544, 0x3f000000),
    (0x004fe548, 0x3f800000),
    (0x004fe554, 0x3f000000),
    (0x004fe558, 0x3f800000),
    (0x004fe564, 0x3f000000),
    (0x004fe568, 0x3f800000),
    (0x004fe584, 0x3f800000),
    (0x004fe5a4, 0x3f800000),
    (0x004fe5a8, 0x3f800000),
    (0x004fe5dc, 0x3d266666),
    (0x004fe5fc, 0x3eb5332b),
    (0x004fe5ac, 0x3f800000),
    (0x004fe5b0, 0x3f800000),
    (0x004fe5b8, 0x3f4c3255),
    (0x004fe5bc, 0x00000000),
    (0x004fe5c0, 0x3f800000),
    (0x004fe5c4, 0x3f6c19b1),
    (0x004fe5c8, 0x3eaf0004),
    (0x004fe5cc, 0x00000000),
    (0x004fe5d0, 0x3f800000),
    (0x004fe5d4, 0x3f48e64b),
    (0x004fe5d8, 0x3d780022),
    (0x004fe5e0, 0x3f800000),
    (0x004fe5e8, 0x3ee66666),
    (0x004fe5ec, 0x3f800000),
    (0x004fe5f0, 0x3f800000),
    (0x004fe5f4, 0x3ea80022),
    (0x004fe600, 0x3f800000),
    (0x004fe60c, 0x3f800000),
    (0x004fe610, 0x3f800000),
    (0x004fe61c, 0x3f800000),
    (0x004fe620, 0x3f800000),
    (0x004fe624, 0x3f5c800f),
    (0x004fe628, 0x3ec332f0),
    (0x004fe62c, 0x00000000),
    (0x004fe5b4, 0x3f800000),
    (0x004fe5e4, 0x3f4ccccd),
    (0x004fe5f8, 0x3f800000),
    (0x004fe604, 0x3f800000),
    (0x004fe608, 0x3f800000),
    (0x004fe614, 0x3f800000),
    (0x004fe618, 0x3f800000),
    (0x004fe630, 0x3f800000),
    (0x004fe670, 0x3f336178),
    (0x004fe68c, 0x3d29d51b),
    (0x004fe69c, 0x3eb4a255),
    (0x004fe63c, 0x3f800000),
    (0x004fe640, 0x3f800000),
    (0x004fe644, 0x3ea61cbd),
    (0x004fe64c, 0x00000000),
    (0x004fe650, 0x3f800000),
    (0x004fe65c, 0x3f800000),
    (0x004fe660, 0x3f800000),
    (0x004fe66c, 0x00000000),
    (0x004fe67c, 0x00000000),
    (0x004fe680, 0x3f800000),
    (0x004fe684, 0x3f48690e),
    (0x004fe688, 0x3d7b84dc),
    (0x004fe690, 0x3f800000),
    (0x004fe694, 0x3ea65626),
    (0x004fe6a0, 0x3f800000),
    (0x004fe6a8, 0x3f4c386d),
    (0x004fe6ac, 0x00000000),
    (0x004fe6b0, 0x3f800000),
    (0x004fe6b4, 0x3efcccab),
    (0x004fe634, 0x3f800000),
    (0x004fe638, 0x3f800000),
    (0x004fe648, 0x3f800000),
    (0x004fe654, 0x3f800000),
    (0x004fe658, 0x3f800000),
    (0x004fe664, 0x3f800000),
    (0x004fe668, 0x00000000),
    (0x004fe674, 0x00000000),
    (0x004fe678, 0x00000000),
    (0x004fe698, 0x3f800000),
    (0x004fe6a4, 0x3f800000),
    (0x004fe6b8, 0x3f800000),
    (0x004fe6bc, 0x3efbccd1),
    (0x004fe6dc, 0x3f4ccccd),
    (0x004fe71c, 0x3eb53309),
    (0x004fe72c, 0x3d1fbe77),
    (0x004fe6c0, 0x3f800000),
    (0x004fe6cc, 0x3f800000),
    (0x004fe6d0, 0x3f800000),
    (0x004fe6e0, 0x3f800000),
    (0x004fe6ec, 0x00000000),
    (0x004fe6f0, 0x3f800000),
    (0x004fe6fc, 0x00000000),
    (0x004fe700, 0x3f800000),
    (0x004fe70c, 0x00000000),
    (0x004fe710, 0x3f800000),
    (0x004fe714, 0x3ea7995f),
    (0x004fe720, 0x3f800000),
    (0x004fe728, 0x3d79db23),
    (0x004fe730, 0x3f800000),
    (0x004fe738, 0x3f4cccab),
    (0x004fe73c, 0x00000000),
    (0x004fe6c4, 0x3f800000),
    (0x004fe6c8, 0x3f800000),
    (0x004fe6d4, 0x3f4ccccd),
    (0x004fe6d8, 0x3f800000),
    (0x004fe6e4, 0x3f800000),
    (0x004fe6e8, 0x00000000),
    (0x004fe6f4, 0x3f800000),
    (0x004fe6f8, 0x00000000),
    (0x004fe704, 0x3f800000),
    (0x004fe708, 0x00000000),
    (0x004fe718, 0x3f800000),
    (0x004fe724, 0x3f800000),
    (0x004fe734, 0x3f800000),
    (0x004fe740, 0x3f800000),
    (0x004fe76c, 0x3c8fffbd),
    (0x004fe77c, 0x3d219978),
    (0x004fe744, 0x3f757ffa),
    (0x004fe748, 0x3f1d47f1),
    (0x004fe74c, 0x00000000),
    (0x004fe750, 0x3f800000),
    (0x004fe754, 0x3f6db329),
    (0x004fe758, 0x3eae1262),
    (0x004fe75c, 0x00000000),
    (0x004fe760, 0x3f800000),
    (0x004fe764, 0x3f5fb2ff),
    (0x004fe768, 0x3e7f4cf5),
    (0x004fe770, 0x3f800000),
    (0x004fe774, 0x3f48ccbc),
    (0x004fe778, 0x3d7b3312),
    (0x004fe780, 0x3f800000),
    (0x004fe78c, 0x00000000),
    (0x004fe790, 0x3f800000),
    (0x004fe794, 0x3f800000),
    (0x004fe79c, 0x00000000),
    (0x004fe784, 0x00000000),
    (0x004fe788, 0x3f800000),
    (0x004fe798, 0x00000000),
];
/// The byte stores of `AnimMath_StaticInitDestroy`: (address, value).
const MATH_BYTES: &[(u32, u8)] = &[(0x004a5950, 0xff)];

/// Store the words of a table in order.
fn store_words(c: &mut Cpu, words: &[(u32, u32)]) {
    for &(at, v) in words {
        wr32(c, at, v);
    }
}

/// `void AnimTables_StaticInitDestroy(int initialize, int priority)` (0x315a20): for
/// `initialize != 0` and priority `0xffff`, writes the static animation tables (the balance-rate,
/// cruise and turn curves, 440 words) into their globals.
pub fn tables_static_init(c: &mut Cpu, initialize: u32, priority: u32) {
    if priority != INIT_PRIORITY || initialize == 0 {
        return;
    }
    store_words(c, TABLES_WORDS);
}

/// `void AnimMath_StaticInitDestroy(int initialize, int priority)` (0x3150f8): for
/// `initialize != 0` and priority `0xffff`, sets the invalid-anim byte and word at `gp + 0x2860`
/// to -1 (the byte store first, as the old body did) and fills the static colour and ramp table at
/// `0x4fe420..0x4fe7a0`.
pub fn math_static_init(c: &mut Cpu, initialize: u32, priority: u32) {
    if priority != INIT_PRIORITY || initialize == 0 {
        return;
    }
    for &(at, v) in MATH_BYTES {
        c.sb(at, v as u64);
    }
    store_words(c, MATH_WORDS);
}

/// `void AnimMath_GlobalCtors(void)` (0x315a00): the unit's constructor stub,
/// `AnimMath_StaticInitDestroy(1, 0xffff)`.
pub fn math_global_ctors(c: &mut Cpu) -> R<u32> {
    call_math_static_init(c, 1, INIT_PRIORITY)
}

/// `void AnimTables_GlobalCtors(void)` (0x316878): the unit's constructor stub,
/// `AnimTables_StaticInitDestroy(1, 0xffff)`.
pub fn tables_global_ctors(c: &mut Cpu) -> R<u32> {
    call_tables_static_init(c, 1, INIT_PRIORITY)
}

/// `void XForm_SetRotationZ(XForm* self, float angle)` (0x3158e8, `cRiderAnimBase::
/// setHeadingOffset`): the position is the origin, the orientation a rotation of `-angle` about
/// the Z axis: `(sin * axis.xyz, cos)` of half the negated angle.
pub fn xform_set_rotation_z(c: &mut Cpu, this: u32, angle: FpuF32) -> R<()> {
    let negated = -angle;
    // The position is the origin (all four words).
    let mut origin = [0.0f32; 4];
    for (k, w) in origin.iter_mut().enumerate() {
        *w = FpuF32(rd32(c, T4VECT_ORIGIN + 4 * k as u32)).to_f32();
    }
    with_anim(c, this, |a| a.orientation_offset[0] = origin);
    let half = negated * FpuF32(0x3f00_0000);
    c.f[12] = half.0;
    let (sin, cos) = lend(c, 0x10, |c, buf| {
        ssx3_game_util::math_sincos::call_sin_cos(c, buf + SINCOS_SIN, buf + SINCOS_COS, c.f[12])?;
        Ok::<_, Unwound>((rd32(c, buf + SINCOS_SIN), rd32(c, buf + SINCOS_COS)))
    })?;
    let sin = FpuF32(sin);
    let ax = FpuF32(rd32(c, T4VECT_ZAXIS));
    let ay = FpuF32(rd32(c, T4VECT_ZAXIS + 4));
    let az = FpuF32(rd32(c, T4VECT_ZAXIS + 8));
    let (x, y, z) = (sin * ax, sin * ay, sin * az);
    let orientation = [x, y, z, FpuF32(cos)].map(FpuF32::to_f32);
    with_anim(c, this, |a| a.orientation_offset[1] = orientation);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `AnimData_EmptyHook` (0x3150b0): does nothing.
fn a_empty_hook(c: &mut Cpu) {
    ret(c);
}

/// `AnimData_Identity` (0x3150b8): returns its first argument.
fn a_identity(c: &mut Cpu) {
    adapt(c, e_identity)
}

fn e_identity(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(arg(c, 0)))
}

fn a_tables_static_init(c: &mut Cpu) {
    adapt(c, e_tables_static_init)
}

fn e_tables_static_init(c: &mut Cpu, a: &Args) -> Done {
    tables_static_init(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_math_static_init(c: &mut Cpu) {
    adapt(c, e_math_static_init)
}

fn e_math_static_init(c: &mut Cpu, a: &Args) -> Done {
    math_static_init(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_math_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = math_global_ctors(c).map(|_| ());
    done(c, ra, r);
}

fn a_tables_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tables_global_ctors(c).map(|_| ());
    done(c, ra, r);
}

fn a_xform_set_rotation_z(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let angle = FpuF32(c.f[12]);
    let r = xform_set_rotation_z(c, arg(c, 0), angle);
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// AnimMath_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_math_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003150f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_math_static_init)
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
        math_static_init(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimTables_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tables_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00315a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tables_static_init)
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
        tables_static_init(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimData_EmptyHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_empty_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003150b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_empty_hook)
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
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_50b0, a_empty_hook, "AnimData_EmptyHook"),
    (
        0x0031_5a20,
        a_tables_static_init,
        "AnimTables_StaticInitDestroy",
    ),
    (
        0x0031_50f8,
        a_math_static_init,
        "AnimMath_StaticInitDestroy",
    ),
    (0x0031_58e8, a_xform_set_rotation_z, "XForm_SetRotationZ"),
    (0x0031_5a00, a_math_global_ctors, "AnimMath_GlobalCtors"),
    (0x0031_6878, a_tables_global_ctors, "AnimTables_GlobalCtors"),
    (0x0031_50b8, a_identity, "AnimData_Identity"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_ee_rt::cpu::sx;

    /// The gate of the fake `Math_SinCos` (the real body runs when it is off).
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x5d06_0a01;
    /// The object the heading offset is set on.
    const OBJ: u32 = DATA + 0x100;

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d06_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero (the old bodies pass entry registers on to their callees, which the call
    /// log compares).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    /// `Math_SinCos(angle, &sin, &cos)`: writes a sine and a cosine that depend on the angle.
    fn fake_sincos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let angle = f32::from_bits(c.f[12]);
        let (s, k) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        c.bus.write32(s, (angle * 0.5 + 0.25).to_bits());
        c.bus.write32(k, (1.0 - angle).to_bits());
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_be50, fake_sincos);
        c.bus.write32(GATE, MAGIC);
    }

    #[test]
    fn empty_hook_boundary() {
        run(a_empty_hook, 0x0031_50b0, 20, &|_, _, _| {});
    }

    /// `AnimData_Identity` stores `v0` (its first argument) for the comparison.
    #[test]
    fn identity_boundary() {
        const RES: u32 = DATA + 0x6000;
        fn t(c: &mut Cpu) {
            a_identity(c);
            let v = c.g[V0][0] as u32;
            c.bus.write32(RES, v);
        }
        run(t, 0x0031_50b8, 60, &|c, r, _| {
            args(
                c,
                &[
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                ],
            );
        });
    }

    /// Initialise with the priority (any non-zero flag), without initialising, and with another
    /// priority; the game's image is loaded (the old bodies read its literal pool).
    fn static_init_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        elf_image(c);
        // First store of each GP-relative literal, in pool order.
        if c.pc == ANIM_MATH_STATIC_INIT {
            let stores = [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 14, 15, 16, 17, 20, 21, 22, 32, 33, 34, 35, 37, 38, 40,
                41, 47, 67, 68, 78, 79, 81, 83, 84, 100, 101, 112, 104, 107, 108, 111, 114, 117,
                123, 124, 127, 134, 135, 136, 139, 147, 148, 150, 152, 155, 168, 170, 171, 182,
                184, 186, 202, 203, 204, 205, 208, 209, 212, 213, 215, 216,
            ];
            crate::difftest::put_words(c, 0x0049_fed0, &stores.map(|i| MATH_WORDS[i].1));
        } else {
            let stores = [
                0, 1, 2, 4, 6, 7, 8, 11, 12, 13, 14, 16, 17, 18, 19, 20, 33, 35, 36, 37, 39, 40,
                41, 43, 46, 47, 50, 51, 52, 53, 54, 56, 57, 67, 68, 69, 70, 71, 72, 73, 74, 75, 77,
                76, 78, 79, 84, 85, 86, 87, 90, 91, 101, 102, 103, 104, 105, 108, 107, 111, 110,
                117, 133, 135, 137, 136, 141, 151, 145, 166, 143, 169, 178, 206, 218, 221, 222,
                180, 170, 171, 172, 174, 204, 205, 209, 210, 214, 216, 274, 290, 291, 306, 307,
                308, 309, 311, 312, 317, 320, 321, 324, 325, 327, 330, 335, 340, 341, 345, 346,
                351, 359, 360, 373, 374, 375, 378, 381, 392, 407, 408, 409, 410, 412, 414, 417,
                418, 421, 422, 425, 426, 428, 429,
            ];
            crate::difftest::put_words(c, 0x0049_ffe4, &stores.map(|i| TABLES_WORDS[i].1));
        }
        let (init, prio) = match seed % 4 {
            0 | 1 => (pick(r, &[1, 5, 0xffff_ffff]), INIT_PRIORITY),
            2 => (0, INIT_PRIORITY),
            _ => (1, pick(r, &[0, 1, 0xfffe, 0x1_0000, 0xffff_0000])),
        };
        args(c, &[init, prio]);
    }

    /// Branches: the tables are written (seeds 0, 1), `initialize == 0` (2), another priority (3).
    #[test]
    fn tables_static_init_boundary() {
        run(a_tables_static_init, 0x0031_5a20, 60, &static_init_fixture);
    }

    /// As the tables: the byte and word at `gp + 0x2860` and the table words.
    #[test]
    fn math_static_init_boundary() {
        run(a_math_static_init, 0x0031_50f8, 60, &static_init_fixture);
    }

    /// The stub calls the initialiser with `(1, 0xffff)` (the real body runs on both sides).
    #[test]
    fn math_global_ctors_boundary() {
        run(a_math_global_ctors, 0x0031_5a00, 20, &|c, _, _| {
            elf_image(c)
        });
    }

    #[test]
    fn tables_global_ctors_boundary() {
        run(a_tables_global_ctors, 0x0031_6878, 20, &|c, _, _| {
            elf_image(c)
        });
    }

    /// `Math_SinCos` is faked (sine and cosine depend on the angle); the origin and the Z axis
    /// are random, so every output word differs. `a1..a3` are zero: the callee takes `a0` and
    /// `f12` only, and the old body leaves the caller's stale `a2`/`a3` set.
    #[test]
    fn xform_set_rotation_z_boundary() {
        run(a_xform_set_rotation_z, 0x0031_58e8, 200, &|c, r, seed| {
            arm(c);
            for k in 0..4 {
                c.bus.write32(T4VECT_ORIGIN + 4 * k, r.next_u32());
                c.bus.write32(T4VECT_ZAXIS + 4 * k, r.next_u32());
            }
            if seed % 2 == 0 {
                for (k, w) in [0, 0, 0x3f80_0000, 0].into_iter().enumerate() {
                    c.bus.write32(T4VECT_ZAXIS + 4 * k as u32, w);
                }
            }
            for k in 0..0x20 {
                c.bus.write32(OBJ + 4 * k, r.next_u32());
            }
            args(c, &[OBJ]);
            c.f[12] = r.f32(6.0);
        });
    }
}

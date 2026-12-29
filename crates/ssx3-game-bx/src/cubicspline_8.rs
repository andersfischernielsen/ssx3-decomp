//! `cubicspline_8` (bx): the translation unit's static initialiser/destructor
//! `EACore_StaticInitDestroy` (`__sti__all_in_one_bx_cpp`, cluster n29, list
//! `list-n29-bx-cubicspline-8`).
//!
//! The function takes `init` and `priority` as whole 64-bit lanes: only priority `0xffff` does
//! anything, `init != 0` constructs the bx globals (the block manager, both random generators,
//! the colour/vector/matrix/quaternion/pose constants and the dynamic memory manager) and
//! `init == 0` destroys the dynamic memory manager. The globals stay in guest RAM at their real
//! addresses and layouts, reached through the named symbol addresses and field offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit calls included), so the call logs match the generated
//! bodies'.
//!
//! The constant stores are raw `f32` bit patterns (no arithmetic, so no `FpuF32`); the old body's
//! `lq`/`sq` copy of `t4vect_Origin` and `tquat_Identity` into `tPose_Identity` is the same eight
//! words written directly. The exact store order inside the initialiser block is not observable:
//! no call happens between the stores, and every target word is distinct.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, stale
//! argument registers for callees that ignore them, and volatile FPU/scratch register leftovers.
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBlockMan` constructor (0x316a00).
const BLOCK_MAN_CTOR: u32 = 0x0031_6a00;
/// `cRandom` constructor (`Rand_GetDefaultState`, 0x317930).
const RAND_GET_DEFAULT_STATE: u32 = 0x0031_7930;
/// `cDynamicMemMan` constructor (0x31ff20).
const EACORE_GLOBAL_CTOR: u32 = 0x0031_ff20;
/// `cDynamicMemMan` destructor (0x31ff38).
const EACORE_GLOBAL_DTOR: u32 = 0x0031_ff38;

// --- Guest data, global symbols and field offsets. ---------------------------------------------

/// `DEFAULT_INIT_PRIORITY`, compared whole 64-bit.
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;

/// Global symbol addresses written by the static initialiser.
const G_BLOCK_MAN: u32 = 0x004f_f000;
const BX_RANDOM: u32 = 0x004f_f018;
const AI_RANDOM: u32 = 0x004f_f030;
const T_RGB_K_RED: u32 = 0x004f_f048;
const T_RGB_K_BLUE: u32 = 0x004f_f058;
const T_RGB_K_YELLOW: u32 = 0x004f_f068;
const T_RGB_K_PURPLE: u32 = 0x004f_f078;
const T_RGB_K_GREEN: u32 = 0x004f_f088;
const T_RGB_K_ORANGE: u32 = 0x004f_f098;
const T_RGB_K_BLACK: u32 = 0x004f_f0a8;
const T_RGB_K_WHITE: u32 = 0x004f_f0b8;
const T_RGB_K_GRAY: u32 = 0x004f_f0c8;
const T3VECT_ZERO: u32 = 0x004f_f0d8;
const T3VECT_XAXIS: u32 = 0x004f_f0e8;
const T3VECT_YAXIS: u32 = 0x004f_f0f8;
const T3VECT_ZAXIS: u32 = 0x004f_f108;
const T4VECT_ZERO: u32 = 0x004f_f120;
const T4VECT_ORIGIN: u32 = 0x004f_f130;
const T4VECT_XAXIS: u32 = 0x004f_f140;
const T4VECT_YAXIS: u32 = 0x004f_f150;
const T4VECT_ZAXIS: u32 = 0x004f_f160;
const T3MAT_IDENTITY: u32 = 0x004f_f170;
const T4MAT_IDENTITY: u32 = 0x004f_f1a0;
const T4MAT_ZERO: u32 = 0x004f_f1e0;
const TQUAT_IDENTITY: u32 = 0x004f_f220;
const TPOSE_IDENTITY: u32 = 0x004f_f230;
const THE_DYNAMIC_MEM_MAN: u32 = 0x004f_f250;

const BX_IOP_INSTANCE: u32 = 0x004a_3e94;
const BX_IOP_OBJECT: u32 = 0x004a_5958;
const T2VECT_ZERO: u32 = 0x004a_5960;
const T2VECT_XAXIS: u32 = 0x004a_5968;
const T2VECT_YAXIS: u32 = 0x004a_5970;

/// `sV2`/`sV3`/`sV4`/`sQ` component offsets (the quaternion's `w` is at `+0xc`, as its
/// constructor stores it first).
const VEC_X: u32 = 0x00;
const VEC_Y: u32 = 0x04;
const VEC_Z: u32 = 0x08;
const VEC_W: u32 = 0x0c;

/// `sM33_0550`/`sM44_0550` row and column strides.
const MAT3_ROW: u32 = 0x0c;
const MAT3_COL: u32 = 0x04;
const MAT4_ROW: u32 = 0x10;
const MAT4_COL: u32 = 0x04;

/// Exact `f32` bit patterns stored by the constant initialisers.
const F32_ZERO: u32 = 0x0000_0000;
const F32_QUARTER: u32 = 0x3e80_0000;
const F32_HALF: u32 = 0x3f00_0000;
const F32_ONE: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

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

fn write_vec2(c: &mut Cpu, base: u32, x: u32, y: u32) {
    wr32(c, base + VEC_X, x);
    wr32(c, base + VEC_Y, y);
}

fn write_vec3(c: &mut Cpu, base: u32, x: u32, y: u32, z: u32) {
    wr32(c, base + VEC_X, x);
    wr32(c, base + VEC_Y, y);
    wr32(c, base + VEC_Z, z);
}

fn write_vec4(c: &mut Cpu, base: u32, x: u32, y: u32, z: u32, w: u32) {
    wr32(c, base + VEC_X, x);
    wr32(c, base + VEC_Y, y);
    wr32(c, base + VEC_Z, z);
    wr32(c, base + VEC_W, w);
}

fn write_mat3_scalar(c: &mut Cpu, base: u32, d: u32) {
    for row in 0..3u32 {
        for col in 0..3u32 {
            let v = if row == col { d } else { F32_ZERO };
            wr32(c, base + row * MAT3_ROW + col * MAT3_COL, v);
        }
    }
}

fn write_mat4_scalar(c: &mut Cpu, base: u32, d: u32) {
    for row in 0..4u32 {
        for col in 0..4u32 {
            let v = if row == col { d } else { F32_ZERO };
            wr32(c, base + row * MAT4_ROW + col * MAT4_COL, v);
        }
    }
}

/// Write every bx constant global the C++ static initialiser constructs (colours, `bxIop`
/// singleton pointer, 2/3/4-vectors, 3x3/4x4 matrices, quaternion and pose).
fn init_bx_globals(c: &mut Cpu) {
    write_vec3(c, T_RGB_K_RED, F32_ONE, F32_ZERO, F32_ZERO);
    write_vec3(c, T_RGB_K_BLUE, F32_ZERO, F32_ZERO, F32_ONE);
    write_vec3(c, T_RGB_K_YELLOW, F32_ONE, F32_ONE, F32_ZERO);
    write_vec3(c, T_RGB_K_PURPLE, F32_ONE, F32_ZERO, F32_ONE);
    write_vec3(c, T_RGB_K_GREEN, F32_ZERO, F32_ONE, F32_ZERO);
    write_vec3(c, T_RGB_K_ORANGE, F32_ONE, F32_HALF, F32_ZERO);
    write_vec3(c, T_RGB_K_BLACK, F32_ZERO, F32_ZERO, F32_ZERO);
    write_vec3(c, T_RGB_K_WHITE, F32_ONE, F32_ONE, F32_ONE);
    write_vec3(c, T_RGB_K_GRAY, F32_QUARTER, F32_QUARTER, F32_QUARTER);

    wr32(c, BX_IOP_INSTANCE, BX_IOP_OBJECT);

    write_vec2(c, T2VECT_ZERO, F32_ZERO, F32_ZERO);
    write_vec2(c, T2VECT_XAXIS, F32_ONE, F32_ZERO);
    write_vec2(c, T2VECT_YAXIS, F32_ZERO, F32_ONE);

    write_vec3(c, T3VECT_ZERO, F32_ZERO, F32_ZERO, F32_ZERO);
    write_vec3(c, T3VECT_XAXIS, F32_ONE, F32_ZERO, F32_ZERO);
    write_vec3(c, T3VECT_YAXIS, F32_ZERO, F32_ONE, F32_ZERO);
    write_vec3(c, T3VECT_ZAXIS, F32_ZERO, F32_ZERO, F32_ONE);

    write_vec4(c, T4VECT_ZERO, F32_ZERO, F32_ZERO, F32_ZERO, F32_ZERO);
    write_vec4(c, T4VECT_ORIGIN, F32_ZERO, F32_ZERO, F32_ZERO, F32_ONE);
    write_vec4(c, T4VECT_XAXIS, F32_ONE, F32_ZERO, F32_ZERO, F32_ZERO);
    write_vec4(c, T4VECT_YAXIS, F32_ZERO, F32_ONE, F32_ZERO, F32_ZERO);
    write_vec4(c, T4VECT_ZAXIS, F32_ZERO, F32_ZERO, F32_ONE, F32_ZERO);

    write_mat3_scalar(c, T3MAT_IDENTITY, F32_ONE);
    write_mat4_scalar(c, T4MAT_IDENTITY, F32_ONE);
    write_mat4_scalar(c, T4MAT_ZERO, F32_ZERO);

    write_vec4(c, TQUAT_IDENTITY, F32_ZERO, F32_ZERO, F32_ZERO, F32_ONE);
    write_vec4(c, TPOSE_IDENTITY, F32_ZERO, F32_ZERO, F32_ZERO, F32_ONE);
    write_vec4(
        c,
        TPOSE_IDENTITY + 0x10,
        F32_ZERO,
        F32_ZERO,
        F32_ZERO,
        F32_ONE,
    );
}

// --- EACore_StaticInitDestroy (0x00320550). ----------------------------------------------------

/// `void EACore_StaticInitDestroy(int init, int priority)` (0x00320550, the compiler's
/// `__sti__all_in_one_bx_cpp`): for priority `0xffff`, `init != 0` constructs `gBlockMan`, both
/// random generators, the constant globals and `TheDynamicMemMan`; `init == 0` destroys
/// `TheDynamicMemMan` (flags 2). Any other priority does nothing and returns `0xffff`. Returns
/// the last callee's whole 64-bit `v0` on the paths that call one, and `0xffff` otherwise.
pub fn eacore_static_init_destroy(c: &mut Cpu, init: u64, priority: u64) -> R<u64> {
    if priority != DEFAULT_INIT_PRIORITY {
        return Ok(0xffff);
    }
    if init != 0 {
        call_full(c, BLOCK_MAN_CTOR, [G_BLOCK_MAN as u64, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            RAND_GET_DEFAULT_STATE,
            [BX_RANDOM as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            RAND_GET_DEFAULT_STATE,
            [AI_RANDOM as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        init_bx_globals(c);
        call_full(
            c,
            EACORE_GLOBAL_CTOR,
            [THE_DYNAMIC_MEM_MAN as u64, 0, 0, 0, 0, 0, 0, 0],
        )
    } else {
        call_full(
            c,
            EACORE_GLOBAL_DTOR,
            [THE_DYNAMIC_MEM_MAN as u64, 2, 0, 0, 0, 0, 0, 0],
        )
    }
}

// --- Adapters. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_eacore_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let init = arg64(c, 0);
    let priority = arg64(c, 1);
    let r = eacore_static_init_destroy(c, init, priority);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// EACore_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eacore_static_init_destroy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00320550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eacore_static_init_destroy)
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
        let ra = c.g[RA][0];
        let init = ssx3_ee_rt::cpu::sx(x0);
        let priority = ssx3_ee_rt::cpu::sx(x1);
        let r = eacore_static_init_destroy(c, init, priority);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0032_0550,
    a_eacore_static_init_destroy,
    "EACore_StaticInitDestroy",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `cubicspline_8`).
    const GATE: u32 = DATA + 0x4260;
    const MAGIC: u32 = 0x5e29_0012;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x100;

    const CFG_RET_BLOCK: u32 = 0x00;
    const CFG_RET_RAND: u32 = 0x08;
    const CFG_RET_CTOR: u32 = 0x10;
    const CFG_RET_DTOR: u32 = 0x18;
    const CFG_UNWIND: u32 = 0x20;
    const CFG_UNWIND_SKIP: u32 = 0x24;
    const CFG_RAND_SEEN: u32 = 0x28;

    fn cfg64(c: &mut Cpu, off: u32, v: u64) {
        c.bus.write64(CFG + off, v);
    }

    fn cfg32(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(CFG + off, v);
    }

    /// Deterministic whole-register answer with nonzero high garbage, varied by seed and target.
    fn answer(seed: u32, tag: u32) -> u64 {
        let lo = 0x9e37_79b9u32
            .wrapping_mul(seed ^ tag)
            .wrapping_add(tag.rotate_left(11));
        let hi = 0xdead_0000u32
            .wrapping_add(seed.wrapping_mul(0x0101_0101))
            .wrapping_add(tag.rotate_left(23));
        ((hi as u64) << 32) | lo as u64
    }

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $gen:path, $ret:ident, $counter:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                let unwind = c.bus.read32(CFG + CFG_UNWIND) == $target;
                let skip = c.bus.read32(CFG + CFG_UNWIND_SKIP);
                let n = $counter(c);
                c.g[V0][0] = c.bus.read64(CFG + $ret);
                if unwind && n == skip {
                    c.pc = 0xdead_0000;
                    return;
                }
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fn no_counter(c: &mut Cpu) -> u32 {
        let _ = c;
        0
    }

    fn rand_counter(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG + CFG_RAND_SEEN);
        c.bus.write32(CFG + CFG_RAND_SEEN, n.wrapping_add(1));
        n
    }

    gated_fake!(
        fake_block_man,
        BLOCK_MAN_CTOR,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_RET_BLOCK,
        no_counter
    );
    gated_fake!(
        fake_rand,
        RAND_GET_DEFAULT_STATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_RET_RAND,
        rand_counter
    );
    gated_fake!(
        fake_core_ctor,
        EACORE_GLOBAL_CTOR,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_RET_CTOR,
        no_counter
    );
    gated_fake!(
        fake_core_dtor,
        EACORE_GLOBAL_DTOR,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_RET_DTOR,
        no_counter
    );

    fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_6a00, fake_block_man, prev_cell(fake_block_man));
            hook(0x0031_7930, fake_rand, prev_cell(fake_rand));
            hook(0x0031_ff20, fake_core_ctor, prev_cell(fake_core_ctor));
            hook(0x0031_ff38, fake_core_dtor, prev_cell(fake_core_dtor));
        });
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- EACore_StaticInitDestroy (0x00320550). ------------------------------------------------
    // Branches: priority != 0xffff (low mismatch and high-word-only mismatch), priority == 0xffff
    // destroy path (with and without unwind at the dtor), construct path with low-word, high-word
    // and mixed 64-bit init values, and unwind at BlockMan_ctor, the first Rand, the second Rand
    // and EACoreGlobal_ctor. The construct path writes every colour, bxIop_instance, 2/3/4-vector,
    // matrix, quaternion and pose global; the prefill junk around them checks every word.

    pair!(new_static_init_destroy, a_eacore_static_init_destroy);

    #[test]
    fn eacore_static_init_destroy_boundary() {
        install();
        fakes::boundary(new_static_init_destroy, 96, &|c, seed| {
            let _ = fakes::machine(c, seed, 0x0032_0550, 0);
            let mut off = 0u32;
            while off < 0x140 {
                c.bus.write64(CFG + off, 0);
                off += 8;
            }
            c.bus.write32(GATE, MAGIC);
            c.pc = 0x0032_0550;

            // Junk the globals this initialiser overwrites, so every store is observable.
            for i in 0..0x180u32 {
                let junk = 0xdead_0000u32
                    .wrapping_add(seed.wrapping_mul(0x0101_0101))
                    .wrapping_add(i.wrapping_mul(0x0001_0001))
                    | 1;
                c.bus.write32(0x004f_f000 + 4 * i, junk);
            }
            c.bus.write32(BX_IOP_INSTANCE, 0xfeed_face);
            for i in 0..6u32 {
                c.bus.write32(T2VECT_ZERO + 4 * i, 0xfeed_cafe ^ i);
            }

            cfg64(c, CFG_RET_BLOCK, answer(seed, 0x1));
            cfg64(c, CFG_RET_RAND, answer(seed, 0x2));
            cfg64(c, CFG_RET_CTOR, answer(seed, 0x3));
            cfg64(c, CFG_RET_DTOR, answer(seed, 0x4));

            let kind = seed % 12;
            let init: u64 = match kind {
                0 | 1 | 2 | 3 | 11 => 0,
                4 => 1,
                5 => 0x1_0000_0000,
                6 => 0xdead_beef_0000_0001,
                _ => (answer(seed, 0x5) | 1) & 0xffff_ffff_ffff_ffff,
            };
            let priority: u64 = match kind {
                0 => 0,
                1 => 0x1_0000_ffff,
                11 => answer(seed, 0x6),
                _ => 0xffff,
            };
            // Seed 8 unwinds at the first Rand, seed 9 at the second.
            let unwind = match kind {
                3 => EACORE_GLOBAL_DTOR,
                7 => BLOCK_MAN_CTOR,
                8 | 9 => RAND_GET_DEFAULT_STATE,
                10 => EACORE_GLOBAL_CTOR,
                _ => 0,
            };
            cfg32(c, CFG_UNWIND, unwind);
            cfg32(c, CFG_UNWIND_SKIP, if kind == 9 { 1 } else { 0 });

            c.g[A0][0] = init;
            c.g[A1][0] = priority;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}

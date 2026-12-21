//! `wscriptcache_13` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-13`): the two RCMP static init/destroy thunks, the Sony codec
//! frame-number getter, the MPEG-2 group-of-pictures header parser and the RCMP codec/system
//! destructors.
//!
//! The MPEG-2 decoder state stays in guest RAM: the active `sMpegLayer` pointer at `LD_PTR`
//! (`D_0050A088`), the base-layer object at `D_00509648`, the temporal-reference words around
//! `0x0044C378` and the parsed GOP fields `D_00509628`..`D_00509640`. The RCMP objects keep their
//! v-table words at `this + 0x0` (codec) and `this + 0xc` (system), and the free hook pointer at
//! `D_00509434`. Calls into code that is still register-level (the static init/destroy routine,
//! the MPEG bit reader and marker/extension parsers, the free hook and `operator_delete__FPi`)
//! stay calls by address with whole 64-bit lanes, so the call logs match the generated bodies'.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, caller-saved
//! register leftovers (the masked `flags` word, the stale `a1`..`a3` lanes, `v1`) and the
//! callee-unwind bookkeeping `ra` (typed calls use `JOB_RA`). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RCMP_STATIC_INIT_DESTROY: u32 = 0x003b_0770;
const MPEG2_GET_BITS: u32 = 0x003b_1300;
const MPEG2_MARKER_BIT: u32 = 0x003b_2360;
const MPEG2_EXTENSION_AND_USER_DATA: u32 = 0x003b_1988;
const RCMP_OPERATOR_DELETE: u32 = 0x0031_7e50;

/// `D_00509434[0]`: the RCMP free hook pointer (called with the object pointer).
const RCMP_FREE_HOOK: u32 = 0x0050_9434;

// --- RCMP static init arguments and object layouts. --------------------------------------------

const RCMP_STATIC_INIT: u32 = 1;
const RCMP_STATIC_DESTROY: u32 = 0;
/// Only priority `0xffff` acts in `__sti__rcmpbase_cpp`.
const RCMP_STATIC_PRIORITY_ALL: u32 = 0xffff;

/// `RCMP_CODEC_vtbl` (`D_00456810`), stored at `RCMP_CODEC + 0x0`.
const RCMP_CODEC_VTABLE: u32 = 0x0045_6810;
/// `RCMP_SYSTEM` (`D_00456890`) v-table word, stored at `RCMP_SYSTEM + 0xc`.
const RCMP_SYSTEM_VTABLE: u32 = 0x0045_6890;
const RCMP_SYSTEM_VTABLE_OFFSET: u32 = 0x0c;

// --- MPEG-2 decoder globals and offsets. -------------------------------------------------------

/// `PS2_SONY_CODEC_INTERNAL::mCurrentFrameNumber` (`+0x10`).
const CODEC_CURRENT_FRAME_NUMBER: u32 = 0x10;

/// `D_0050A088`: pointer to the active `sMpegLayer`.
const LD_PTR: u32 = 0x0050_a088;
/// `D_00509648`: the base layer (`&mpeg2_base`).
const MPEG2_BASE: u32 = 0x0050_9648;

/// Temporal-reference words: last-frame input at `0x0044C37C`, base output at `0x0044C378`,
/// GOP-reset flag at `0x0044C380`.
const TEMPORAL_REFERENCE_LAST: u32 = 0x0044_c37c;
const TEMPORAL_REFERENCE_BASE: u32 = 0x0044_c378;
const TEMPORAL_REFERENCE_GOP_RESET: u32 = 0x0044_c380;

/// Parsed GOP fields (`D_00509628`..`D_00509640`).
const GROUP_DROP_FLAG: u32 = 0x0050_9628;
const GROUP_HOUR: u32 = 0x0050_962c;
const GROUP_MINUTE: u32 = 0x0050_9630;
const GROUP_SECOND: u32 = 0x0050_9634;
const GROUP_FRAME: u32 = 0x0050_9638;
const GROUP_CLOSED_GOP: u32 = 0x0050_963c;
const GROUP_BROKEN_LINK: u32 = 0x0050_9640;

/// `str_group_of_pictures_header` passed to `MPEG2_marker_bit` (`0x490000 + 0x5468`).
const STR_GROUP_OF_PICTURES_HEADER: u32 = 0x0049_5468;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- RCMP_GlobalCtors / RCMP_GlobalDtors. ------------------------------------------------------

/// `void* RCMP_GlobalCtors(void)` (0x3b07b8): run the unit's static constructors
/// (`__sti__rcmpbase_cpp(1, 0xffff)`) and return its whole `v0`.
pub fn rcmp_global_ctors(c: &mut Cpu) -> R<u64> {
    gcall(
        c,
        RCMP_STATIC_INIT_DESTROY,
        [RCMP_STATIC_INIT, RCMP_STATIC_PRIORITY_ALL],
    )?;
    Ok(c.g[V0][0])
}

/// `void* RCMP_GlobalDtors(void)` (0x3b07d8): run the unit's static destructors
/// (`__sti__rcmpbase_cpp(0, 0xffff)`) and return its whole `v0`.
pub fn rcmp_global_dtors(c: &mut Cpu) -> R<u64> {
    gcall(
        c,
        RCMP_STATIC_INIT_DESTROY,
        [RCMP_STATIC_DESTROY, RCMP_STATIC_PRIORITY_ALL],
    )?;
    Ok(c.g[V0][0])
}

// --- PS2_SONY_CODEC_INTERNAL_v05 (GetCurrentFrameNumber). -------------------------------------

/// `u32 PS2_SONY_CODEC_INTERNAL::GetCurrentFrameNumber()` (0x3b0fa0): load the frame counter word
/// at `this + 0x10` (sign-extended, as `lw` leaves it).
pub fn ps2_sony_codec_internal_v05_003b0fa0(c: &mut Cpu, self_: u32) -> u64 {
    c.lw(self_.wrapping_add(CODEC_CURRENT_FRAME_NUMBER))
}

// --- MPEG2_group_of_pictures_header. ----------------------------------------------------------

/// `void MPEG2_group_of_pictures_header(void)` (0x3b16e0): on the base layer
/// (`*D_0050A088 == &mpeg2_base`) bump the temporal-reference base and flag a GOP reset, then
/// read the GOP fields through `MPEG2_Get_Bits` into `D_00509628`..`D_00509640`, check the marker
/// bit with `str_group_of_pictures_header` and finish with `MPEG2_extension_and_user_data`.
/// Returns the whole `v0` of the last call.
pub fn mpeg2_group_of_pictures_header_2(c: &mut Cpu) -> R<u64> {
    if c.lw(LD_PTR) == sx(MPEG2_BASE) {
        let base = (c.lw(TEMPORAL_REFERENCE_LAST) as u32).wrapping_add(1);
        c.sw(TEMPORAL_REFERENCE_GOP_RESET, 1);
        c.sw(TEMPORAL_REFERENCE_BASE, base as u64);
    }

    let drop_flag = gcall(c, MPEG2_GET_BITS, [1])?;
    c.sw(GROUP_DROP_FLAG, drop_flag as u64);
    let hour = gcall(c, MPEG2_GET_BITS, [5])?;
    c.sw(GROUP_HOUR, hour as u64);
    let minute = gcall(c, MPEG2_GET_BITS, [6])?;
    c.sw(GROUP_MINUTE, minute as u64);
    gcall(c, MPEG2_MARKER_BIT, [STR_GROUP_OF_PICTURES_HEADER])?;
    let second = gcall(c, MPEG2_GET_BITS, [6])?;
    c.sw(GROUP_SECOND, second as u64);
    let frame = gcall(c, MPEG2_GET_BITS, [6])?;
    c.sw(GROUP_FRAME, frame as u64);
    let closed_gop = gcall(c, MPEG2_GET_BITS, [1])?;
    c.sw(GROUP_CLOSED_GOP, closed_gop as u64);
    let broken_link = gcall(c, MPEG2_GET_BITS, [1])?;
    c.sw(GROUP_BROKEN_LINK, broken_link as u64);
    gcall(c, MPEG2_EXTENSION_AND_USER_DATA, [])?;
    Ok(c.g[V0][0])
}

// --- RCMP_CODEC_dtor / RCMP_SYSTEM_dtor. -------------------------------------------------------

/// `RCMP_CODEC::~RCMP_CODEC(this, flags)` (0x42e278): store the codec v-table word
/// (`0x456810`) at `this`, then, when bit 0 of `flags` is set, call the free hook at
/// `D_00509434[0]` with the whole `this` pointer. Returns the hook's whole `v0`, or the v-table
/// word when the hook does not run.
pub fn rcmp_codec_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<u64> {
    let this = self_full as u32;
    let vtable = sx(RCMP_CODEC_VTABLE);
    c.sw(this, vtable);
    if flags_full & 1 != 0 {
        let target = c.lw(RCMP_FREE_HOOK) as u32;
        call_full(c, target, [self_full, 0, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(vtable)
    }
}

/// `RCMP_SYSTEM::~RCMP_SYSTEM(this, flags)` (0x42e498): store the system v-table word
/// (`0x456890`) at `this + 0xc`, then, when bit 0 of `flags` is set, delete the object through
/// `operator_delete__FPi` (0x317e50) with the whole `this` pointer. Returns the delete's whole
/// `v0`, or the v-table word when the delete does not run.
pub fn rcmp_system_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<u64> {
    let this = self_full as u32;
    let vtable = sx(RCMP_SYSTEM_VTABLE);
    c.sw(this.wrapping_add(RCMP_SYSTEM_VTABLE_OFFSET), vtable);
    if flags_full & 1 != 0 {
        call_full(c, RCMP_OPERATOR_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(vtable)
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rcmp_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_global_ctors(c);
    done_u64(c, ra, r);
}

fn a_rcmp_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_global_dtors(c);
    done_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_v05_003b0fa0(c: &mut Cpu) {
    let v = ps2_sony_codec_internal_v05_003b0fa0(c, arg(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_mpeg2_group_of_pictures_header_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mpeg2_group_of_pictures_header_2(c);
    done_u64(c, ra, r);
}

fn a_rcmp_codec_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_codec_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_rcmp_system_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_system_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_07b8, a_rcmp_global_ctors, "RCMP_GlobalCtors"),
    (0x003b_07d8, a_rcmp_global_dtors, "RCMP_GlobalDtors"),
    (
        0x003b_0fa0,
        a_ps2_sony_codec_internal_v05_003b0fa0,
        "PS2_SONY_CODEC_INTERNAL_v05",
    ),
    (
        0x003b_16e0,
        a_mpeg2_group_of_pictures_header_2,
        "MPEG2_group_of_pictures_header",
    ),
    (0x0042_e278, a_rcmp_codec_dtor, "RCMP_CODEC_dtor"),
    (0x0042_e498, a_rcmp_system_dtor, "RCMP_SYSTEM_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_13`).
    const GATE: u32 = DATA + 0x4420;
    const MAGIC: u32 = 0x5e30_0017;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const OBJECT: u32 = BASE + 0x100;
    const END: u32 = BASE + 0x1000;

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

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_static_init),
                ssx3_ee::s13::f_003b0770__generated,
            );
        }
        fakes::fake_call(c, 0x003b_0770);
    }

    fn fake_get_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_bits),
                ssx3_ee::s13::f_003b1300__generated,
            );
        }
        fakes::fake_call(c, 0x003b_1300);
    }

    fn fake_marker_bit(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_marker_bit),
                ssx3_ee::s13::f_003b2360__generated,
            );
        }
        fakes::fake_call(c, 0x003b_2360);
    }

    fn fake_extension_and_user_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_extension_and_user_data),
                ssx3_ee::s13::f_003b1988__generated,
            );
        }
        fakes::fake_call(c, 0x003b_1988);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        fakes::fake_call(c, 0x0031_7e50);
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0770),
                fake_static_init,
                prev_cell(fake_static_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1300),
                fake_get_bits,
                prev_cell(fake_get_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2360),
                fake_marker_bit,
                prev_cell(fake_marker_bit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1988),
                fake_extension_and_user_data,
                prev_cell(fake_extension_and_user_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        let mut a = BASE;
        while a < END {
            c.bus.write32(a, 0);
            a += 4;
        }
        c.bus.write64(RESULT, 0);
        r
    }

    fn seed_decoder_globals(c: &mut Cpu, seed: u32) {
        let mut w = 0x0050_9400u32;
        while w < 0x0051_0000 {
            let v = 0xa5a5_0000 | ((w ^ seed.wrapping_mul(0x9e37_79b9)) & 0xffff);
            c.bus.write32(w, v);
            w += 4;
        }
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- RCMP_GlobalCtors. ---------------------------------------------------------------------
    // Branches: none in the body (straight-line call `RCMP_StaticInitDestroy(1, 0xffff)`); the
    // callee-unwind early return is not reached by deterministic boundary fakes (they always
    // return). Whole callee `v0` compared via RESULT.

    pair!(
        old_rcmp_global_ctors,
        new_rcmp_global_ctors,
        ssx3_ee::s13::f_003b07b8__generated,
        a_rcmp_global_ctors
    );

    #[test]
    fn rcmp_global_ctors_boundary() {
        fakes::boundary(
            old_rcmp_global_ctors,
            new_rcmp_global_ctors,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_07b8);
            },
        );
    }

    // --- RCMP_GlobalDtors. ---------------------------------------------------------------------
    // Branches: none in the body (straight-line call `RCMP_StaticInitDestroy(0, 0xffff)`); the
    // callee-unwind early return is not reached by deterministic boundary fakes. Whole callee
    // `v0` compared via RESULT.

    pair!(
        old_rcmp_global_dtors,
        new_rcmp_global_dtors,
        ssx3_ee::s13::f_003b07d8__generated,
        a_rcmp_global_dtors
    );

    #[test]
    fn rcmp_global_dtors_boundary() {
        fakes::boundary(
            old_rcmp_global_dtors,
            new_rcmp_global_dtors,
            16,
            &|c, seed| {
                prepare(c, seed, 0x003b_07d8);
            },
        );
    }

    // --- PS2_SONY_CODEC_INTERNAL_v05 (GetCurrentFrameNumber). ----------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: none
    // (straight-line sign-extended word load at `this + 0x10`); high pointer bits ignored,
    // sign-extended result compared through RESULT.

    pair!(
        old_ps2_sony_codec_internal_v05,
        new_ps2_sony_codec_internal_v05,
        ssx3_ee::s13::f_003b0fa0__generated,
        a_ps2_sony_codec_internal_v05_003b0fa0
    );

    #[test]
    fn ps2_sony_codec_internal_v05_boundary() {
        fakes::boundary_mapped(
            old_ps2_sony_codec_internal_v05,
            new_ps2_sony_codec_internal_v05,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0fa0);
                fill(c, &mut r, OBJECT, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJECT as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MPEG2_group_of_pictures_header. -------------------------------------------------------
    // Branches: base-layer first-GOP check equal (`*D_0050A088 == 0x00509648`, stores GOP reset
    // = 1 and base = old + 1) vs not equal (0, 0x00509649, 0x80000000, random; skips both
    // stores); all seven `MPEG2_Get_Bits` stores, the marker-bit call with
    // `str_group_of_pictures_header`, and `MPEG2_extension_and_user_data`; the callee-unwind
    // early returns are not reached by deterministic boundary fakes. Whole final `v0` compared
    // via RESULT.

    pair!(
        old_mpeg2_group_of_pictures_header,
        new_mpeg2_group_of_pictures_header,
        ssx3_ee::s13::f_003b16e0__generated,
        a_mpeg2_group_of_pictures_header_2
    );

    #[test]
    fn mpeg2_group_of_pictures_header_boundary() {
        fakes::boundary(
            old_mpeg2_group_of_pictures_header,
            new_mpeg2_group_of_pictures_header,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_16e0);
                seed_decoder_globals(c, seed);
                fill(c, &mut r, 0x0044_c370, 0x20 / 4);
                let ld = if seed % 2 == 0 {
                    0x0050_9648
                } else {
                    match seed % 8 {
                        1 => 0,
                        3 => 0x0050_9649,
                        5 => 0x8000_0000,
                        _ => r.next_u32(),
                    }
                };
                c.bus.write32(LD_PTR, ld);
            },
        );
    }

    // --- RCMP_CODEC_dtor. ----------------------------------------------------------------------
    // Branches: flags bit 0 clear (no free-hook load/call, v0 = vtable 0x456810) vs set (loads
    // `D_00509434[0]` and calls it with the whole `this` pointer; v0 from the hook); each arm
    // sees all pointer high-bit variants, the store lands at `this + 0x0`; free-hook unwind path
    // not reached by deterministic boundary fakes.

    pair!(
        old_rcmp_codec_dtor,
        new_rcmp_codec_dtor,
        ssx3_ee::s15::f_0042e278__generated,
        a_rcmp_codec_dtor
    );

    #[test]
    fn rcmp_codec_dtor_boundary() {
        fakes::boundary(old_rcmp_codec_dtor, new_rcmp_codec_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0042_e278);
            fill(c, &mut r, OBJECT, 0x80 / 4);
            c.bus.write32(RCMP_FREE_HOOK, RCMP_OPERATOR_DELETE);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJECT as u64;
            c.g[A1][0] = (full64(&mut r) & !1) | ((seed >> 2) & 1) as u64;
        });
    }

    // --- RCMP_SYSTEM_dtor. ---------------------------------------------------------------------
    // Branches: flags bit 0 clear (no delete call, v0 = vtable 0x456890) vs set (calls
    // `operator_delete__FPi` at 0x317e50 with the whole `this` pointer; v0 from the delete);
    // each arm sees all pointer high-bit variants, the store lands at `this + 0xc`; delete-unwind
    // path not reached by deterministic boundary fakes.

    pair!(
        old_rcmp_system_dtor,
        new_rcmp_system_dtor,
        ssx3_ee::s15::f_0042e498__generated,
        a_rcmp_system_dtor
    );

    #[test]
    fn rcmp_system_dtor_boundary() {
        fakes::boundary(
            old_rcmp_system_dtor,
            new_rcmp_system_dtor,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_e498);
                fill(c, &mut r, OBJECT, 0x80 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJECT as u64;
                c.g[A1][0] = (full64(&mut r) & !1) | ((seed >> 2) & 1) as u64;
            },
        );
    }
}

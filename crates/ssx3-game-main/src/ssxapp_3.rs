//! `ssxapp_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-3`): applying the display options to the BE graphics interface and
//! flushing the pad queue.
//!
//! The options record at `0x535610`, the `gp + 0x2a90` graphics manager and its vtable at
//! `+0x10d8` stay at their guest addresses and layouts, reached through the named offsets below.
//! Calls into code that is still register-level go through `call_full` by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies'. The options record's
//! three by-value `GetOptions()` copies to the old stack frame only feed the display mode and
//! the two option bytes, so the typed body reads those words/bytes directly from `0x535610` at
//! the same points (after the BE calls and after the first graphics-manager call); it does not
//! write the stack copies.
//!
//! Floats: none; the display mode is bit extraction and the option bytes are signed bytes.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back or passed across calls; the old register-level bodies stay in `ssx3-game`):
//!
//! - `CrowdMan2d_InitSlot` (0x00229910): its `0x160`-byte frame holds the four corner positions
//!   at `frame+0x40..frame+0x6f`. The graphics-manager virtual call (vtable slot 0x308, function
//!   at `vt+0x30c`) receives `a3 = frame+0x40` and fills the four 12-byte corners; the body then
//!   reads them back (three floats per corner) to transform them by the model matrix.
//!   Frontier: `frame+0x40..frame+0x6f`.
//! - `SSXApp_ParseCommandLine` (0x00227bf0): its `0xc0`-byte frame holds two 4-byte `cBXString`
//!   objects at `frame+0x00` (the track string) and `frame+0x10` (the temp), written by legacy
//!   `cBXString` constructors (0x3182d8/0x319028/0x3190a8/0x3184e8), passed across calls to the
//!   legacy search/assign/destructor methods (0x318ca0/0x318c18/0x318448/0x318260) and read back
//!   for the separators and extension. Frontier: `frame+0x00..frame+0x03` and
//!   `frame+0x10..frame+0x13`.
//! - `ssx_LoadNetModules` (0x00228ee0): its `0x140`-byte frame holds the `0x100`-byte `sprintf`
//!   buffer at `frame+0x00..frame+0xff`. Legacy `sprintf` (0x417828) writes the NETCNF and
//!   SPDUART argument strings into it, and the body passes the buffer with its lengths to legacy
//!   `bxIop_loadModule` (0x319718). Frontier: `frame+0x00..frame+0xff`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and the incidental `v0` of the void paths
//! (the adapter leaves the last callee result untouched). Kernel services: none.

use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBE_getBE()` (0x14dc80).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x14dd58).
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `PadQueue_Flush(queue)` (0x326c60).
const PAD_QUEUE_FLUSH: u32 = 0x0032_6c60;

// --- Guest globals, data and field offsets. ----------------------------------------------------

/// `gp - 0x850`: the pad queue pointer.
const GP_PAD_QUEUE: u32 = 0x850;
/// `gp + 0x2a90`: the graphics manager singleton.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `cGraphicsMan` vtable pointer at `+0x10d8`.
const GFX_VTABLE: u32 = 0x10d8;

/// `D_00535610`: the `0x288`-byte options record.
const OPTIONS: u32 = 0x0053_5610;
const OPTIONS_B5: u32 = 5;
const OPTIONS_B6: u32 = 6;
const OPTIONS_MODE_SHIFT: u32 = 20;
const OPTIONS_MODE_MASK: u32 = 3;

/// BE interface kind 4 (graphics).
const BE_GRAPHICS_INTERFACE: u64 = 4;

/// Graphics-manager vtable slots: mode (`v40(int)`) and (b6, b5) parameters.
const GFX_SET_MODE_SLOT: u32 = 0x140;
const GFX_SET_PARAMS_SLOT: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_plus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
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

// --- SSXApp_ApplyDisplayOptions (0x00228c08). -------------------------------------------------

/// `void SSXApp_ApplyDisplayOptions(void)` (0x228c08): ask and ignore the BE graphics interface,
/// read the display mode from the options record (`word0 >> 20 & 3`, mapping 1 -> 1, 2 -> 2,
/// else 0) and call the graphics manager's `v40(mode)` slot (`vt+0x140`). Then re-read the
/// graphics manager, read the options bytes `b6` and `b5` (sign-extended) and call the second
/// slot (`vt+0x60`) with `(this, b6, b5)`.
pub fn ssx_app_apply_display_options(c: &mut Cpu) -> R<()> {
    let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    call_full(
        c,
        BE_GET_INTERFACE,
        [be, BE_GRAPHICS_INTERFACE, 0, 0, 0, 0, 0, 0],
    )?;

    let word = c.lw(OPTIONS) as u32;
    let raw_mode = (word >> OPTIONS_MODE_SHIFT) & OPTIONS_MODE_MASK;
    let mode = match raw_mode {
        1 | 2 => raw_mode as u64,
        _ => 0,
    };
    let gfx = c.lw(gp_plus(c, GP_GRAPHICS_MAN)) as u32;
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(GFX_SET_MODE_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(GFX_SET_MODE_SLOT + 4)) as u32;
    let recv = sx(gfx.wrapping_add(delta));
    call_full(c, target, [recv, mode, 0, 0, 0, 0, 0, 0])?;

    let gfx = c.lw(gp_plus(c, GP_GRAPHICS_MAN)) as u32;
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let fn_at = sx(vt.wrapping_add(GFX_SET_PARAMS_SLOT + 4));
    let delta = c.lh(vt.wrapping_add(GFX_SET_PARAMS_SLOT)) as u32;
    let recv = sx(gfx.wrapping_add(delta));
    let b6 = c.lb(OPTIONS.wrapping_add(OPTIONS_B6));
    let b5 = c.lb(OPTIONS.wrapping_add(OPTIONS_B5));
    let target = c.lw(fn_at as u32) as u32;
    call_full(c, target, [recv, b6, b5, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SSXApp_FlushTicks (0x00227e68). ----------------------------------------------------------

/// `int SSXApp_FlushTicks(void)` (0x227e68): when the pad-queue global (`gp-0x850`) is nonzero,
/// call `PadQueue_Flush(queue)` with that whole loaded value as `a0` and return its result; else
/// return 0.
pub fn ssx_app_flush_ticks(c: &mut Cpu) -> R<u64> {
    let queue = c.lw(gp_minus(c, GP_PAD_QUEUE));
    if queue == 0 {
        return Ok(0);
    }
    call_full(c, PAD_QUEUE_FLUSH, [queue, 0, 0, 0, 0, 0, 0, 0])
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

fn a_ssx_app_apply_display_options(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_app_apply_display_options(c);
    done_void(c, ra, r);
}

fn a_ssx_app_flush_ticks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_app_flush_ticks(c);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0022_8c08,
        a_ssx_app_apply_display_options,
        "SSXApp_ApplyDisplayOptions",
    ),
    (0x0022_7e68, a_ssx_app_flush_ticks, "SSXApp_FlushTicks"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{GP, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`, row `ssxapp_3`).
    const GATE: u32 = DATA + 0x35e0;
    const MAGIC: u32 = 0x5e24_002f;

    /// This module's private fixture range: DATA + 0x128_0000 .. DATA + 0x12c_0000.
    const F: u32 = DATA + 0x128_0000;
    const GFX: u32 = F + 0x1000;
    const VT: u32 = F + 0x4000;
    const QUEUE: u32 = F + 0x5000;

    const ENTRY_APPLY_DISPLAY_OPTIONS: u32 = 0x0022_8c08;
    const ENTRY_FLUSH_TICKS: u32 = 0x0022_7e68;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(fake_be_get, 0x0014_dc80, s01, f_0014dc80__generated);
    gated_fake!(fake_be_iface, 0x0014_dd58, s01, f_0014dd58__generated);
    gated_fake!(
        fake_pad_queue_flush,
        0x0032_6c60,
        s10,
        f_00326c60__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get,
                prev_cell(fake_be_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_iface,
                prev_cell(fake_be_iface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00326C60),
                fake_pad_queue_flush,
                prev_cell(fake_pad_queue_flush),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    // --- SSXApp_ApplyDisplayOptions. ---------------------------------------------------------
    // Branches: all four display modes 0/1/2/3 (the 1, 0, 2 and default arms), both BE calls, both
    // graphics vtable slots with signed deltas, and signed/unsigned option bytes b5/b6. Not
    // reached: the unaligned copy loops (the options record at 0x535610 is always 8-aligned) and
    // unwind returns (`fake_det` always returns to `ra`).

    fn old_apply_display_options(c: &mut Cpu) {
        ssx3_ee::s05::f_00228c08__generated(c);
    }

    fn new_apply_display_options(c: &mut Cpu) {
        a_ssx_app_apply_display_options(c);
    }

    #[test]
    fn ssx_app_apply_display_options_boundary() {
        fakes::boundary(
            old_apply_display_options,
            new_apply_display_options,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_APPLY_DISPLAY_OPTIONS);
                fill(c, &mut r, VT, 0x180 / 4);
                let d1 = ((seed % 9) as i32 - 4) * 4;
                let d2 = ((seed / 3) as i32 % 9 - 4) * 4;
                put16(c, VT.wrapping_add(GFX_SET_MODE_SLOT), d1 as i16 as u16);
                put32(c, VT.wrapping_add(GFX_SET_MODE_SLOT + 4), fakes::FAKE);
                put16(c, VT.wrapping_add(GFX_SET_PARAMS_SLOT), d2 as i16 as u16);
                put32(c, VT.wrapping_add(GFX_SET_PARAMS_SLOT + 4), fakes::FAKE);
                put32(c, GFX.wrapping_add(GFX_VTABLE), VT);
                put32(c, GAME_GP.wrapping_add(GP_GRAPHICS_MAN), GFX);

                fill(c, &mut r, OPTIONS, 0x288 / 4);
                let w0 = (r.next_u32() & !(3 << OPTIONS_MODE_SHIFT))
                    | ((seed % 4) << OPTIONS_MODE_SHIFT);
                put32(c, OPTIONS, w0);
                let bytes = [0x00u8, 0x01, 0x7f, 0x80, 0xff, 0x5a, 0xa5];
                put8(
                    c,
                    OPTIONS.wrapping_add(OPTIONS_B5),
                    bytes[(seed % bytes.len() as u32) as usize],
                );
                put8(
                    c,
                    OPTIONS.wrapping_add(OPTIONS_B6),
                    bytes[((seed / 4 + 2) % bytes.len() as u32) as usize],
                );
            },
        );
    }

    // --- SSXApp_FlushTicks. ------------------------------------------------------------------
    // Branches: pad-queue global zero (return 0, no call) and nonzero (call PadQueue_Flush with
    // the loaded queue pointer). Not reached: unwind returns (`fake_det` always returns to `ra`).

    fn old_flush_ticks(c: &mut Cpu) {
        ssx3_ee::s05::f_00227e68__generated(c);
    }

    fn new_flush_ticks(c: &mut Cpu) {
        a_ssx_app_flush_ticks(c);
    }

    #[test]
    fn ssx_app_flush_ticks_boundary() {
        fakes::boundary(old_flush_ticks, new_flush_ticks, 48, &|c, seed| {
            let _ = prepare(c, seed, ENTRY_FLUSH_TICKS);
            let queue = if seed % 3 == 0 { 0 } else { QUEUE };
            put32(c, GAME_GP.wrapping_sub(GP_PAD_QUEUE), queue);
        });
    }
}

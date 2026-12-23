//! `avalanche_5` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-avalanche-5`): `Avalanche_Stop`, `Avalanche_ExportHistoryFiles`, the two
//! held history-file functions and `Avalanche_DebugDrawInstance`.
//!
//! Guest objects, the danger-manager chain, the render-state stack records and the line-record
//! table stay in guest RAM at their real addresses and layouts, reached through named offsets.
//! Calls into code that is still register-level (same-unit callees included) stay `gcall`/
//! `call_full` calls by address with whole 64-bit lanes, so the call logs match the generated
//! bodies'. `Avalanche_Stop` keeps the old body's final `v0` (`0` when already stopped, else the
//! sign-extended decremented danger count). `Avalanche_DebugDrawInstance` copies the old render
//! state's 0x14-byte record with the unaligned `ldl`/`ldr` -> `sdl`/`sdr` order and writes each
//! line record's colour words and position quadword. Its inlined rotation-matrix/VU0 work only
//! fed the old stack frame and VU0 scratch (never the table or any other guest RAM), but the old
//! body leaves its `sin * axis.x` and `sin * axis.z` rotation scratch in `f12`/`f13` for the draw
//! call; the old `Math_SinCos` call (0x0031be50) is folded to the same pure core to produce
//! those values (and dropped from the boundary call log).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back or passed on across calls; the old register-level bodies stay in `ssx3-game`):
//! - `Avalanche_WriteHistoryFile` (0x002d83b8): its `0x180`-byte frame holds the `0x100`-byte
//!   filename at `frame+0x00..frame+0xff`, written by legacy `sprintf` (0x00417828) and passed as
//!   `a0` to legacy `FILESYS_opensync` (0x003debf0), and the fd out-word at
//!   `frame+0x104..frame+0x107`, written through `a3` by `opensync` and read back for the
//!   `Avalanche_WriteData` calls and `FILESYS_closesync`. Frontier: `frame+0x00..frame+0xff`
//!   and `frame+0x104..frame+0x107`.
//! - `Avalanche_LoadHistoryFile` (0x002d87d0): its `0x140`-byte frame holds the same `0x100`-byte
//!   filename at `frame+0x00..frame+0xff` (legacy `sprintf` -> legacy `FILESYS_opensync`) and the
//!   fd out-word at `frame+0x100..frame+0x103`, written by `opensync` and read back for
//!   `FILESYS_readsync`/`FILESYS_closesync`. Frontier: `frame+0x00..frame+0xff` and
//!   `frame+0x100..frame+0x103`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), the dead stack/VU0 rotation scratch of `Avalanche_DebugDrawInstance`
//! (including its uninitialised first-iteration `frame+0xb0` read), the dead stack-local
//! `Math_SinCos` outputs, and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::arg;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const AVALANCHE_RELEASE_INSTANCE: u32 = 0x002d_7dd8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_AVALANCHE: u32 = 0x0029_def0;
const AVALANCHE_WRITE_HISTORY_FILE: u32 = 0x002d_83b8;

/// The history file name suffixes written by `Avalanche_ExportHistoryFiles`.
const HISTORY_SUFFIX_XAV: u32 = 0x004a_3ad0;
const HISTORY_SUFFIX_SAV: u32 = 0x004a_3ad8;
const HISTORY_SUFFIX_GAV: u32 = 0x004a_3ae0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `tActiveAvalanche` fields used by `Avalanche_Stop`.
const STOP_LIVE: u32 = 0x00;
const STOP_INSTANCES: u32 = 0x04;
const STOP_SPAWN_BUFFER: u32 = 0x08;
const INSTANCE_NEXT: u32 = 0x2e4;

/// Danger-manager chain read through `gp - 0x848`.
const GP_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const GAME_VIEW_MAN: u32 = 0x0c;
#[cfg(all(test, feature = "ee-reference"))]
const VIEW_MAN_DANGER: u32 = 0xa8;
const DANGER_AVALANCHES: u32 = 0x708;

/// `Avalanche_DebugDrawInstance` globals and layouts.
const GP_RENDERER: u32 = 0x854;
const GP_DEBUG_LINES: u32 = 0x968;
const GP_AXIS_SCALE: u32 = 0x3cd0;
const GP_ANGLE_SCALE: u32 = 0x3ccc;
const RENDER_STATE_TOP: u32 = 0xe84;
const RENDER_VTABLE: u32 = 0x10d8;
const RENDER_STATE_SIZE: u32 = 0x14;
const RENDER_STATE_FLAGS: u32 = 0x04;
const RENDER_STATE_FLAGS_KEEP: u32 = 0xffff_ff83;
const RENDER_STATE_FLAGS_SET: u32 = 0x04;
const VT_DRAW_LINES: u32 = 0x248;
const NODE_OBJ: u32 = 0x2e0;
const OBJ_RECS: u32 = 0xfc;
const OBJ_COUNT: u32 = 0x100;
const OBJ_POS: u32 = 0xe0;
const REC_SIZE: u32 = 0x0a;
const REC_DX: u32 = 0x00;
const REC_DY: u32 = 0x01;
const REC_DZ: u32 = 0x02;
const REC_COLOR_R: u32 = 0x03;
const REC_COLOR_G: u32 = 0x04;
const REC_COLOR_B: u32 = 0x05;
const REC_AX: u32 = 0x06;
const REC_AY: u32 = 0x07;
const REC_AZ: u32 = 0x08;
const REC_ANGLE: u32 = 0x09;
const LINE_TABLE: u32 = 0x004d_5b70;
const LINE_RECORD_SIZE: u32 = 0x30;
const LINE_RECORD_R: u32 = 0x10;
const LINE_RECORD_G: u32 = 0x14;
const LINE_RECORD_B: u32 = 0x18;
const LINE_RECORD_POS: u32 = 0x20;

/// The pure `Math_SinCos` constants (`.lit4` 0x4a0230..0x4a0244).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The pure `Math_SinCos` range reduction: `n = round(x * 2/pi)` (ties away from zero) and
/// `p = x - n * pi/2`.
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

/// The pure `Math_SinCos` core (same operation order as the game's leaf and typed owner).
fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

/// Push the renderer's 0x14-byte state record: copy the old top record to the next slot with the
/// unaligned doubleword pairs, advance the top pointer and patch the new record's flags.
fn push_render_state(c: &mut Cpu, gp: u32) {
    let renderer = rd32(c, gp.wrapping_sub(GP_RENDERER));
    let top = rd32(c, renderer.wrapping_add(RENDER_STATE_TOP));
    let q0 = Addr(top).read_u64_unaligned(c);
    let q1 = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
    let word = rd32(c, top.wrapping_add(0x10));
    Addr(top.wrapping_add(RENDER_STATE_SIZE)).write_u64_unaligned(c, q0);
    Addr(top.wrapping_add(RENDER_STATE_SIZE + 8)).write_u64_unaligned(c, q1);
    c.sw(top.wrapping_add(RENDER_STATE_SIZE + 0x10), word as u64);
    let renderer = rd32(c, gp.wrapping_sub(GP_RENDERER));
    let old_top = rd32(c, renderer.wrapping_add(RENDER_STATE_TOP));
    c.sw(
        renderer.wrapping_add(RENDER_STATE_TOP),
        sx(old_top.wrapping_add(RENDER_STATE_SIZE)) as u64,
    );
    let renderer = rd32(c, gp.wrapping_sub(GP_RENDERER));
    let new_top = rd32(c, renderer.wrapping_add(RENDER_STATE_TOP));
    let flags = rd32(c, new_top.wrapping_add(RENDER_STATE_FLAGS));
    c.sw(
        new_top.wrapping_add(RENDER_STATE_FLAGS),
        ((flags & RENDER_STATE_FLAGS_KEEP) | RENDER_STATE_FLAGS_SET) as u64,
    );
}

/// Pop the render-state record and return the old body's tail value (the restored top).
fn pop_render_state(c: &mut Cpu, gp: u32) -> u64 {
    let renderer = rd32(c, gp.wrapping_sub(GP_RENDERER));
    let top = rd32(c, renderer.wrapping_add(RENDER_STATE_TOP));
    let old_top = sx(top.wrapping_sub(RENDER_STATE_SIZE)) as u64;
    c.sw(renderer.wrapping_add(RENDER_STATE_TOP), old_top);
    old_top
}

// --- Avalanche_Stop (0x002d81b0). --------------------------------------------------------------

/// `void Avalanche_Stop(tActiveAvalanche* self)` (0x2d81b0): free the spawn buffer (`+8`), and
/// when the active flag (`+0`) is set release every instance on the `+4` chain with force 1,
/// clear the flag, stop the avalanche sound through the audio interface and decrement the
/// danger manager's active-avalanche count when it is nonzero. Returns the old body's final
/// `v0`: 0 when there was nothing active, otherwise the sign-extended decremented count.
pub fn avalanche_stop(c: &mut Cpu, this: u32) -> R<u64> {
    let spawn = rd32(c, this.wrapping_add(STOP_SPAWN_BUFFER));
    if spawn != 0 {
        let _ = gcall(c, EA_MEM_FREE, [spawn])?;
        c.sw(this.wrapping_add(STOP_SPAWN_BUFFER), 0);
    }
    let live = rd32(c, this.wrapping_add(STOP_LIVE));
    if live == 0 {
        return Ok(sx(live));
    }
    let mut inst = rd32(c, this.wrapping_add(STOP_INSTANCES));
    while inst != 0 {
        let _ = gcall(c, AVALANCHE_RELEASE_INSTANCE, [inst, 1])?;
        inst = rd32(c, inst.wrapping_add(INSTANCE_NEXT));
    }
    c.sw(this.wrapping_add(STOP_LIVE), 0);
    let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(c, SSX_AUDIO_AVALANCHE, [audio, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(GP_WORLD));
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let danger = c.read_object::<Ai, _>(ai, |a| a.danger_man);
    let count = rd32(c, danger.wrapping_add(DANGER_AVALANCHES));
    let next = count.wrapping_sub(1);
    if count != 0 {
        c.sw(danger.wrapping_add(DANGER_AVALANCHES), sx(next) as u64);
    }
    Ok(sx(next))
}

// --- Avalanche_ExportHistoryFiles (0x002d8258). ------------------------------------------------

/// `void Avalanche_ExportHistoryFiles(void)` (0x2d8258): write the three history files (`xav`,
/// `sav`, `gav`), the first two little-endian and the third big-endian.
pub fn avalanche_export_history_files(c: &mut Cpu) -> R<()> {
    let _ = gcall(c, AVALANCHE_WRITE_HISTORY_FILE, [1, HISTORY_SUFFIX_XAV])?;
    let _ = gcall(c, AVALANCHE_WRITE_HISTORY_FILE, [1, HISTORY_SUFFIX_SAV])?;
    let _ = gcall(c, AVALANCHE_WRITE_HISTORY_FILE, [0, HISTORY_SUFFIX_GAV])?;
    Ok(())
}

// --- Avalanche_WriteHistoryFile (0x002d83b8) and Avalanche_LoadHistoryFile (0x002d87d0) are
// held out of TYPED under Rule 4 (see the module doc for their exact frontiers).

// --- Avalanche_DebugDrawInstance (0x002d8a00). ------------------------------------------------

/// `void Avalanche_DebugDrawInstance(tAvalancheNode* node)` (0x2d8a00): after pushing the render
/// state, when `gp+0x968` is set walk the node instance's 10-byte records: advance the running
/// position by twice the record's signed byte offset on the PS2 VU add, and store the record's
/// colour bytes and new position into the 0x30-byte line table. Then call the renderer's draw
/// slot (`vt+0x248`) with `(count, table, 0)` and pop the render state.
pub fn avalanche_debug_draw_instance(c: &mut Cpu, node: u32) -> R<u64> {
    let obj = rd32(c, node.wrapping_add(NODE_OBJ));
    if obj == 0 {
        return Ok(0x0050_0000);
    }
    let gp = c.g[GP][0] as u32;
    push_render_state(c, gp);
    if rd32(c, gp.wrapping_add(GP_DEBUG_LINES)) != 0 {
        let obj = rd32(c, node.wrapping_add(NODE_OBJ));
        let mut pos = c.bus.read128(obj.wrapping_add(OBJ_POS));
        let count = FpuF32(c.bus.read32(obj.wrapping_add(OBJ_COUNT))).to_i32();
        if count > 0 {
            let axis_scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_AXIS_SCALE)));
            let mut i: u32 = 0;
            let mut rec_off: u32 = 0;
            loop {
                let obj = rd32(c, node.wrapping_add(NODE_OBJ));
                let recs = rd32(c, obj.wrapping_add(OBJ_RECS));
                let rec = recs.wrapping_add(rec_off);
                let dx = FpuF32::from_i32(c.bus.read8(rec.wrapping_add(REC_DX)) as i8 as i32);
                let dy = FpuF32::from_i32(c.bus.read8(rec.wrapping_add(REC_DY)) as i8 as i32);
                let dz = FpuF32::from_i32(c.bus.read8(rec.wrapping_add(REC_DZ)) as i8 as i32);
                let step_x = dx + dx;
                let step_y = dy + dy;
                let step_z = dz + dz;
                let old = [
                    pos as u32,
                    (pos >> 32) as u32,
                    (pos >> 64) as u32,
                    (pos >> 96) as u32,
                ];
                let added = [
                    (VuF32(old[0]) + VuF32(step_x.0)).0,
                    (VuF32(old[1]) + VuF32(step_y.0)).0,
                    (VuF32(old[2]) + VuF32(step_z.0)).0,
                    (VuF32(old[3]) + VuF32(0)).0,
                ];
                pos = (added[0] as u128)
                    | ((added[1] as u128) << 32)
                    | ((added[2] as u128) << 64)
                    | ((added[3] as u128) << 96);

                let obj = rd32(c, node.wrapping_add(NODE_OBJ));
                let recs = rd32(c, obj.wrapping_add(OBJ_RECS));
                let rec = recs.wrapping_add(rec_off);
                let ax = FpuF32::from_i32(c.bus.read8(rec.wrapping_add(REC_AX)) as i8 as i32);
                let ay = FpuF32::from_i32(c.bus.read8(rec.wrapping_add(REC_AY)) as i8 as i32);
                let az = FpuF32::from_i32(c.bus.read8(rec.wrapping_add(REC_AZ)) as i8 as i32);
                let ax_s = ax * axis_scale;
                let ay_s = ay * axis_scale;
                let az_s = az * axis_scale;
                let x2 = ax_s * ax_s;
                let y2 = ay_s * ay_s;
                let z2 = az_s * az_s;
                let norm = ((x2 + y2) + z2).sqrt();
                let (vx, vz) = if norm.eq_s(FpuF32::ZERO) {
                    (ax_s, az_s)
                } else {
                    let inv = FpuF32::ONE.div(norm);
                    (ax_s * inv, az_s * inv)
                };

                let angle_scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_ANGLE_SCALE)));
                let angle_byte = c.bus.read8(rec.wrapping_add(REC_ANGLE)) as i32;
                let angle = FpuF32::from_i32(angle_byte) * angle_scale;
                let sin = sin_cos(angle).0;
                c.f[13] = (sin * vz).0;
                c.f[12] = (sin * vx).0;

                let table = LINE_TABLE.wrapping_add(i.wrapping_mul(LINE_RECORD_SIZE));
                let obj = rd32(c, node.wrapping_add(NODE_OBJ));
                let recs = rd32(c, obj.wrapping_add(OBJ_RECS));
                let rec = recs.wrapping_add(rec_off);
                let r = c.bus.read8(rec.wrapping_add(REC_COLOR_R)) as u32;
                c.sw(table.wrapping_add(LINE_RECORD_R), r as u64);
                let obj = rd32(c, node.wrapping_add(NODE_OBJ));
                let recs = rd32(c, obj.wrapping_add(OBJ_RECS));
                let rec = recs.wrapping_add(rec_off);
                let g = c.bus.read8(rec.wrapping_add(REC_COLOR_G)) as u32;
                c.sw(table.wrapping_add(LINE_RECORD_G), g as u64);
                let obj = rd32(c, node.wrapping_add(NODE_OBJ));
                let recs = rd32(c, obj.wrapping_add(OBJ_RECS));
                let rec = recs.wrapping_add(rec_off);
                let b = c.bus.read8(rec.wrapping_add(REC_COLOR_B)) as u32;
                c.sw(table.wrapping_add(LINE_RECORD_B), b as u64);
                c.bus.write128(table.wrapping_add(LINE_RECORD_POS), pos);

                i = i.wrapping_add(1);
                let obj = rd32(c, node.wrapping_add(NODE_OBJ));
                let count = FpuF32(c.bus.read32(obj.wrapping_add(OBJ_COUNT))).to_i32();
                rec_off = rec_off.wrapping_add(REC_SIZE);
                if !((i as i64) < (count as i64)) {
                    break;
                }
            }
        }
        let obj = rd32(c, node.wrapping_add(NODE_OBJ));
        let count = FpuF32(c.bus.read32(obj.wrapping_add(OBJ_COUNT))).to_i32();
        let renderer = rd32(c, gp.wrapping_sub(GP_RENDERER));
        let vt = rd32(c, renderer.wrapping_add(RENDER_VTABLE));
        let delta = c.lh(vt.wrapping_add(VT_DRAW_LINES)) as u32;
        let func = rd32(c, vt.wrapping_add(VT_DRAW_LINES + 4));
        let this = renderer.wrapping_add(delta);
        let _ = gcall(c, func, [this, count as u32, LINE_TABLE, 0])?;
    }
    Ok(pop_render_state(c, gp))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_avalanche_stop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_stop(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_avalanche_export_history_files(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_export_history_files(c);
    done_void(c, ra, r);
}

fn a_avalanche_debug_draw_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_debug_draw_instance(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_81b0, a_avalanche_stop, "Avalanche_Stop"),
    (
        0x002d_8258,
        a_avalanche_export_history_files,
        "Avalanche_ExportHistoryFiles",
    ),
    (
        0x002d_8a00,
        a_avalanche_debug_draw_instance,
        "Avalanche_DebugDrawInstance",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `avalanche_5`).
    const GATE: u32 = DATA + 0x3cf0;
    const MAGIC: u32 = 0x5e27_0007;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x177_f000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const AUDIO_RET: u32 = F + 0x3e000;
    const DRAW_TARGET: u32 = F + 0x3e800;
    const MATH_SIN_COS: u32 = 0x0031_be50;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! log_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*
        };
    }

    log_fakes! {
        fake_00317e98, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_ee::s10::f_00317e98__generated;
        fake_002d7dd8, AVALANCHE_RELEASE_INSTANCE, ssx3_ee::s09::OVERRIDE_002D7DD8, ssx3_ee::s09::f_002d7dd8__generated;
        fake_0029def0, SSX_AUDIO_AVALANCHE, ssx3_ee::s08::OVERRIDE_0029DEF0, ssx3_ee::s08::f_0029def0__generated;
        fake_002d83b8, AVALANCHE_WRITE_HISTORY_FILE, ssx3_ee::s09::OVERRIDE_002D83B8, ssx3_ee::s09::f_002d83b8__generated;
    }

    fn fake_0028b180(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_0028b180),
                ssx3_ee::s07::f_0028b180__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AUDIO_GET_INSTANCE, ra);
        c.g[V0][0] = c.bus.read64(AUDIO_RET);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_00317e98,
                prev_cell(fake_00317e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D7DD8),
                fake_002d7dd8,
                prev_cell(fake_002d7dd8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029DEF0),
                fake_0029def0,
                prev_cell(fake_0029def0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D83B8),
                fake_002d83b8,
                prev_cell(fake_002d83b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_0028b180,
                prev_cell(fake_0028b180),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_stop(c: &mut Cpu) {
        ssx3_ee::s09::f_002d81b0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_stop(c: &mut Cpu) {
        a_avalanche_stop(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // --- Avalanche_Stop (0x2d81b0). ------------------------------------------------------------
    // Branches reached: spawn buffer zero/nonzero (including sign-bit pointer); active flag zero
    // vs 1/0x80000000; instance chain empty/1/2/3 nodes; whole-64-bit noncanonical `self` high
    // bits; danger count 0 (no store, v0 = -1), 1, 5, 0x80000000, 0xffffffff; audio pointer
    // zero/noncanonical/high-bit forwarded whole to the sound call. Not reached: loop back-edge
    // event delivery (no cycles charged) and callee unwind paths.
    #[test]
    fn avalanche_stop_boundary() {
        fakes::boundary_mapped(
            old_stop,
            new_stop,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_81b0);
                let this = F + 0x100;
                let nodes = F + 0x1400;
                let count = (seed / 3) % 4;
                let mut head = 0u32;
                for k in (0..count).rev() {
                    let node = nodes + 0x100 * k;
                    c.bus.write32(node.wrapping_add(INSTANCE_NEXT), head);
                    c.bus.write32(node, r.next_u32());
                    head = node;
                }
                let spawn = match seed % 4 {
                    0 => 0,
                    1 => F + 0x1000,
                    2 => 0x8000_1000,
                    _ => F + 0x1100,
                };
                let live = match (seed / 5) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                };
                c.bus.write32(this, live);
                c.bus.write32(this.wrapping_add(STOP_INSTANCES), head);
                c.bus.write32(this.wrapping_add(STOP_SPAWN_BUFFER), spawn);

                let world = F + 0x3000;
                let game = F + 0x3100;
                let view_man = F + 0x3200;
                let danger = F + 0x3300;
                c.bus.write32(GAME_GP.wrapping_sub(GP_WORLD), world);
                c.bus.write32(world.wrapping_add(WORLD_GAME), game);
                c.bus.write32(game.wrapping_add(GAME_VIEW_MAN), view_man);
                c.bus
                    .write32(view_man.wrapping_add(VIEW_MAN_DANGER), danger);
                let danger_count = match (seed / 7) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    3 => 0x8000_0000,
                    _ => 0xffff_ffff,
                };
                c.bus
                    .write32(danger.wrapping_add(DANGER_AVALANCHES), danger_count);
                let audio = match seed % 5 {
                    0 => 0,
                    1 => 0xdead_beef_1234_5678,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0x8000_0000_0000_0040,
                    _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
                };
                c.bus.write64(AUDIO_RET, audio);
                c.g[A0][0] = (this as u64)
                    | (if (seed / 11) % 4 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    });
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_export(c: &mut Cpu) {
        ssx3_ee::s09::f_002d8258__generated(c);
    }

    fn new_export(c: &mut Cpu) {
        a_avalanche_export_history_files(c);
    }

    // --- Avalanche_ExportHistoryFiles (0x002d8258). --------------------------------------------
    // Branches reached: every seed makes all three calls in order with (1, xav), (1, sav) and
    // (0, gav); no branches, no guest RAM writes outside the stack frame. Not reached: unwind
    // paths.
    #[test]
    fn avalanche_export_history_files_boundary() {
        fakes::boundary_mapped(
            old_export,
            new_export,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002d_8258);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == MATH_SIN_COS {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn old_debug_draw(c: &mut Cpu) {
        ssx3_ee::s09::f_002d8a00__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_debug_draw(c: &mut Cpu) {
        a_avalanche_debug_draw_instance(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // --- Avalanche_DebugDrawInstance (0x2d8a00). -----------------------------------------------
    // Branches reached: node->obj null vs set; debug flag gp+0x968 zero vs nonzero; count float
    // <=0 (0, -1) and positive 1..5 (and 2.5 truncating to 2); zero-length axis bytes (old
    // branch) and nonzero; top address 4-byte aligned with unaligned-to-8 doubleword pairs;
    // signed delta and target function in the draw slot; whole noncanonical node high bits;
    // folded Math_SinCos sin*axis.x and sin*axis.z left in f12/f13 for the draw call (its old
    // call is dropped from the log); final v0 (0x500000 for no object, restored top otherwise).
    // Not reached: loop events (no cycles charged) and unwind paths.
    #[test]
    fn avalanche_debug_draw_instance_boundary() {
        fakes::boundary_mapped(
            old_debug_draw,
            new_debug_draw,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_8a00);
                for i in 0..0x400u32 / 4 {
                    c.bus
                        .write32(crate::difftest::SP.wrapping_sub(0x400) + 4 * i, 0);
                }
                let node = F + 0x100;
                let obj = F + 0x2000;
                let recs = F + 0x3000;
                let renderer = F + 0x4000;
                let state_base = F + 0x5000;
                let vt = F + 0x6000;

                // Math_SinCos `.lit4` constants and the debug-draw gp constants.
                c.bus.write32(GAME_GP.wrapping_sub(0x2ec0), 0x3f22_f983);
                c.bus.write32(GAME_GP.wrapping_sub(0x2ebc), 0x3fc9_0fdb);
                c.bus.write32(GAME_GP.wrapping_sub(0x2eb8), 0x3638_ef1f);
                c.bus.write32(GAME_GP.wrapping_sub(0x2eb4), 0xb950_0d03);
                c.bus.write32(GAME_GP.wrapping_sub(0x2eb0), 0x3c08_8889);
                c.bus.write32(GAME_GP.wrapping_sub(0x2eac), 0xbe2a_aaab);
                c.bus.write32(
                    GAME_GP.wrapping_sub(GP_AXIS_SCALE),
                    0.007_874_016f32.to_bits(),
                );
                c.bus.write32(
                    GAME_GP.wrapping_sub(GP_ANGLE_SCALE),
                    0.008_213_315f32.to_bits(),
                );
                for i in 0..16u32 {
                    c.bus.write32(0x004f_f1a0 + 4 * i, r.edge_f32());
                }
                for i in 0..4u32 {
                    c.bus.write32(0x004f_f130 + 4 * i, r.edge_f32());
                }

                let top_off = 4 * (seed % 2);
                for i in 0..0x40u32 {
                    c.bus.write8(state_base.wrapping_add(i), r.next_u32() as u8);
                }
                let top = state_base + top_off;
                c.bus.write32(renderer.wrapping_add(RENDER_STATE_TOP), top);
                c.bus.write32(renderer.wrapping_add(RENDER_VTABLE), vt);
                let delta = match seed % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => (r.next_u32() as i16) & !3,
                };
                c.bus.write16(vt.wrapping_add(VT_DRAW_LINES), delta as u16);
                c.bus
                    .write32(vt.wrapping_add(VT_DRAW_LINES + 4), DRAW_TARGET);
                c.bus.write32(GAME_GP.wrapping_sub(GP_RENDERER), renderer);
                c.bus.write32(
                    GAME_GP.wrapping_add(GP_DEBUG_LINES),
                    if seed % 8 == 1 { 0 } else { r.next_u32() | 1 },
                );

                c.bus.write32(
                    node.wrapping_add(NODE_OBJ),
                    if seed % 8 == 0 { 0 } else { obj },
                );
                c.bus.write32(obj.wrapping_add(OBJ_RECS), recs);
                let count = match (seed / 4) % 8 {
                    0 => 0.0f32,
                    1 => -1.0,
                    2 => 1.0,
                    3 => 2.0,
                    4 => 3.0,
                    5 => 4.0,
                    6 => 5.0,
                    _ => 2.5,
                };
                c.bus.write32(obj.wrapping_add(OBJ_COUNT), count.to_bits());
                for i in 0..4u32 {
                    c.bus
                        .write32(obj.wrapping_add(OBJ_POS) + 4 * i, r.next_u32());
                }
                for i in 0..0x80u32 {
                    c.bus.write8(recs.wrapping_add(i), r.next_u32() as u8);
                }
                if seed % 3 == 0 {
                    for k in 0..4u32 {
                        let base = recs + k * REC_SIZE + 6;
                        c.bus.write8(base, 0);
                        c.bus.write8(base + 1, 0);
                        c.bus.write8(base + 2, 0);
                    }
                }
                c.g[A0][0] = (node as u64)
                    | (if (seed / 13) % 4 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    });
            },
            drop_sin_cos,
            &[],
        );
    }
}

//! `avalanche_5` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-avalanche-5`): `Avalanche_Stop`, `Avalanche_ExportHistoryFiles`, the two
//! history-file functions and `Avalanche_DebugDrawInstance`.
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
//! `Avalanche_WriteHistoryFile` (0x002d83b8) and `Avalanche_LoadHistoryFile` (0x002d87d0) are
//! typed too: the course's file name is formatted in Rust (`sprintf_guest_format`) and lent to
//! the owned `ea_file_open_value` core as a NUL-terminated `scratch::lend` buffer, the open handle
//! is a Rust value (no out-word), and `ea_file_read`/`ea_file_close` are called directly. The
//! only lent cells are the source buffers of `Avalanche_WriteData` (the magic, the size and the
//! 16-bit headers), a `scratch::lend` buffer typed code fills and lends to one call.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), the dead stack/VU0 rotation scratch of `Avalanche_DebugDrawInstance`
//! (including its uninitialised first-iteration `frame+0xb0` read), the dead stack-local
//! `Math_SinCos` outputs, and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::eafile::{ea_file_close, ea_file_open_value, ea_file_read};
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
#[cfg(test)]
const AVALANCHE_RELEASE_INSTANCE: u32 = 0x002d_7dd8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_AVALANCHE: u32 = 0x0029_def0;
#[cfg(test)]
const AVALANCHE_WRITE_HISTORY_FILE: u32 = 0x002d_83b8;
const CBE_GET_BE: u32 = 0x0014_dc80;
const CBE_GET_INTERFACE: u32 = 0x0014_dd58;
const LOCATION_GET_ID: u32 = 0x0014_4be0;
const LOCATION_GET_FILE: u32 = 0x0014_4c48;
const AVALANCHE_WRITE_DATA: u32 = 0x002d_82a0;
const AVALANCHE_FREE_HISTORIES: u32 = 0x002d_9a80;
const AVALANCHE_APPLY_HISTORY_DATA: u32 = 0x002d_a028;
const OPERATOR_NEW_TAG: u32 = 0x0031_7e30;

/// The history file name suffixes written by `Avalanche_ExportHistoryFiles`.
const HISTORY_SUFFIX_XAV: u32 = 0x004a_3ad0;
const HISTORY_SUFFIX_SAV: u32 = 0x004a_3ad8;
const HISTORY_SUFFIX_GAV: u32 = 0x004a_3ae0;
/// The history file path format (`"%s%s.j"`-style: course location file, then the suffix).
const HISTORY_PATH_FORMAT: u32 = 0x004a_3af0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `tActiveAvalanche` fields used by `Avalanche_Stop`.
const STOP_LIVE: u32 = 0x00;
const STOP_INSTANCES: u32 = 0x04;
const STOP_SPAWN_BUFFER: u32 = 0x08;
const INSTANCE_NEXT: u32 = 0x2e4;

/// Danger-manager chain read through `gp - 0x848`.
const GP_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_VIEW_MAN: u32 = 0x0c;
#[cfg(test)]
const VIEW_MAN_DANGER: u32 = 0xa8;
const DANGER_AVALANCHES: u32 = 0x708;

/// History-file globals (`gp + n`): the avalanche list head, the save/load request flags, the
/// resolve/bad-cookie flags and the loaded file data pointer with its ownership flag.
const GP_SAVE: u32 = 0x958;
const GP_LOAD: u32 = 0x95c;
const GP_AVALANCHE_LIST: u32 = 0x9c0;
const GP_FILE_DATA: u32 = 0x9c4;
const GP_FILE_OWNED: u32 = 0x9c8;
const GP_RESOLVED: u32 = 0x9cc;
const GP_BAD_COOKIE: u32 = 0x9d4;
/// `tAvalanche`: node list, next avalanche, collision and ground-collision counts, the
/// collision `(time, instance)` pairs and the ground-collision `(time, node id)` halfword pairs.
const AV_NODES: u32 = 0x04;
const AV_NEXT: u32 = 0x08;
const AV_NUM_COLLISIONS: u32 = 0x0c;
const AV_NUM_GROUND: u32 = 0x0e;
const AV_COLLISIONS: u32 = 0x10;
const AV_GROUND: u32 = 0x110;
/// `tAvalancheNode`: start vector, history pointer, next node and the life (a float).
const ND_START: u32 = 0xe0;
const ND_NEXT: u32 = 0xf4;
const ND_HISTORY: u32 = 0xfc;
const ND_LIFE: u32 = 0x100;
/// A collision's instance record: the resource id.
const INST_RID: u32 = 0x78;
/// The history file magic, the open flags and the I/O priority (ticks).
const HISTORY_MAGIC: u32 = 0x02be_ef00;
const HISTORY_NODE_MARKER: u32 = 0xbeef;
const OPEN_WRITE_FLAGS: u32 = 0x26;
const OPEN_READ_FLAGS: u32 = 1;
const FILE_PRIORITY: u32 = 100;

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
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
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
        let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, spawn)?;
        c.sw(this.wrapping_add(STOP_SPAWN_BUFFER), 0);
    }
    let live = rd32(c, this.wrapping_add(STOP_LIVE));
    if live == 0 {
        return Ok(sx(live));
    }
    let mut inst = rd32(c, this.wrapping_add(STOP_INSTANCES));
    while inst != 0 {
        let _ = crate::avalanche::call_avalanche_release_instance(c, inst, 1)?;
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
    let _ = call_avalanche_write_history_file(c, 1, HISTORY_SUFFIX_XAV)?;
    let _ = call_avalanche_write_history_file(c, 1, HISTORY_SUFFIX_SAV)?;
    let _ = call_avalanche_write_history_file(c, 0, HISTORY_SUFFIX_GAV)?;
    Ok(())
}

// --- The history files (0x002d83b8, 0x002d87d0). -----------------------------------------------

/// The history file path of the current course: `sprintf(buf, "%s%s.j", locationFile, suffix)`
/// as owned bytes, from the location interface's file name.
fn history_path(c: &mut Cpu, suffix: u32) -> R<Vec<u8>> {
    let be = call_full(c, CBE_GET_BE, [0; 8])?;
    let iface = call_full(c, CBE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let id = call_full(c, LOCATION_GET_ID, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let file = call_full(c, LOCATION_GET_FILE, [iface, id, 0, 0, 0, 0, 0, 0])?;
    Ok(sprintf_guest_format(
        c,
        HISTORY_PATH_FORMAT,
        &[Arg::GuestStr(file as u32), Arg::GuestStr(suffix)],
    ))
}

/// Run `f` with `path` lent as a NUL-terminated guest string (the file layer takes a pointer).
fn with_path<T>(c: &mut Cpu, path: &[u8], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let bytes = (path.len() as u32 + 1 + 15) & !15;
    lend(c, bytes, |c, buf| {
        for (i, b) in path.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(path.len() as u32), 0);
        f(c, buf)
    })
}

/// `int Avalanche_WriteData(direct, handle, offset, src, stride, rows)` (0x2d82a0) by address:
/// the number of bytes it covers (its 32-bit result).
fn write_data(
    c: &mut Cpu,
    direct: u64,
    fd: u32,
    offset: u32,
    src: u32,
    stride: u32,
    rows: u64,
) -> R<u32> {
    let r = call_full(
        c,
        AVALANCHE_WRITE_DATA,
        [
            direct,
            sx(fd),
            sx(offset),
            sx(src),
            stride as u64,
            rows,
            0,
            0,
        ],
    )?;
    Ok(r as u32)
}

/// The size of the history file body: per node `0x10 + life * 10`, per avalanche `4`, `8` per
/// collision and `4` per ground collision (32-bit wrapping sums, as the old body's).
fn history_size(c: &mut Cpu, list: u32) -> u32 {
    let mut size = 0u32;
    let mut avalanche = list;
    while avalanche != 0 {
        let mut node = rd32(c, avalanche.wrapping_add(AV_NODES));
        while node != 0 {
            let life = FpuF32(rd32(c, node.wrapping_add(ND_LIFE))).to_i32();
            size = size
                .wrapping_add(0x10)
                .wrapping_add(life.wrapping_mul(10) as u32);
            node = rd32(c, node.wrapping_add(ND_NEXT));
        }
        let collisions = c.lhu(avalanche.wrapping_add(AV_NUM_COLLISIONS)) as u32;
        let ground = c.lhu(avalanche.wrapping_add(AV_NUM_GROUND)) as u32;
        size = size
            .wrapping_add(4)
            .wrapping_add(collisions.wrapping_mul(8))
            .wrapping_add(ground.wrapping_mul(4));
        avalanche = rd32(c, avalanche.wrapping_add(AV_NEXT));
    }
    size
}

/// The body of `Avalanche_WriteHistoryFile` once the file is open: the magic, the size, then
/// every avalanche's nodes (marker, byte length, start vector, history rows), counts,
/// collisions and ground collisions, each written at the running offset.
fn write_history_body(c: &mut Cpu, direct: u64, fd: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    // `cell`: the lent source words of `Avalanche_WriteData`: +0 header, +4 magic, +8 size.
    lend(c, 0x10, |c, cell| {
        let header = cell;
        let list = rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST));
        let size = history_size(c, list);
        c.sw(cell.wrapping_add(4), HISTORY_MAGIC as u64);
        c.sw(cell.wrapping_add(8), size as u64);
        write_data(c, direct, fd, 0, cell.wrapping_add(4), 4, 1)?;
        write_data(c, direct, fd, 4, cell.wrapping_add(8), 4, 1)?;
        let mut off = 8u32;
        let mut avalanche = list;
        while avalanche != 0 {
            let mut node = rd32(c, avalanche.wrapping_add(AV_NODES));
            while node != 0 {
                c.sh(header, HISTORY_NODE_MARKER as u64);
                off = off.wrapping_add(write_data(c, direct, fd, off, header, 2, 1)?);
                let life = FpuF32(rd32(c, node.wrapping_add(ND_LIFE))).to_i32();
                let bytes = (life.wrapping_mul(10) as u32).wrapping_add(0xc);
                c.sh(header, bytes as u64);
                off = off.wrapping_add(write_data(c, direct, fd, off, header, 2, 1)?);
                off = off.wrapping_add(write_data(
                    c,
                    direct,
                    fd,
                    off,
                    node.wrapping_add(ND_START),
                    4,
                    3,
                )?);
                let life = FpuF32(rd32(c, node.wrapping_add(ND_LIFE))).to_i32();
                let history = rd32(c, node.wrapping_add(ND_HISTORY));
                off = off.wrapping_add(write_data(c, 1, fd, off, history, 10, sx(life as u32))?);
                node = rd32(c, node.wrapping_add(ND_NEXT));
            }
            let collisions = c.lhu(avalanche.wrapping_add(AV_NUM_COLLISIONS)) as u32;
            c.sh(header, collisions as u64);
            off = off.wrapping_add(write_data(c, direct, fd, off, header, 2, 1)?);
            let ground = c.lhu(avalanche.wrapping_add(AV_NUM_GROUND)) as u32;
            c.sh(header, ground as u64);
            off = off.wrapping_add(write_data(c, direct, fd, off, header, 2, 1)?);
            for k in 0..collisions {
                let slot = avalanche.wrapping_add(AV_COLLISIONS).wrapping_add(8 * k);
                off = off.wrapping_add(write_data(c, direct, fd, off, slot, 4, 1)?);
                let inst = rd32(c, slot.wrapping_add(4));
                off = off.wrapping_add(write_data(
                    c,
                    direct,
                    fd,
                    off,
                    inst.wrapping_add(INST_RID),
                    4,
                    1,
                )?);
            }
            for k in 0..ground {
                let slot = avalanche.wrapping_add(AV_GROUND).wrapping_add(4 * k);
                off = off.wrapping_add(write_data(c, direct, fd, off, slot.wrapping_add(2), 2, 1)?);
                off = off.wrapping_add(write_data(c, direct, fd, off, slot, 2, 1)?);
            }
            avalanche = rd32(c, avalanche.wrapping_add(AV_NEXT));
        }
        Ok(())
    })
}

/// `void Avalanche_WriteHistoryFile(bool direct, const char* name)` (0x2d83b8,
/// `cAvalanche::SaveData`): when the avalanche list exists, open the course's history file
/// (`<location file><name>`), write the magic, the size and then every avalanche's nodes,
/// collisions and ground collisions (`direct` is forwarded whole to the data writer; node
/// histories are always written as they are), close it and clear the save request. With no
/// list nothing happens, not even the request flag.
pub fn avalanche_write_history_file(c: &mut Cpu, direct: u64, name: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_AVALANCHE_LIST)) == 0 {
        return Ok(());
    }
    let path = history_path(c, name)?;
    with_path(c, &path, |c, buf| {
        let (opened, fd) = ea_file_open_value(c, buf, OPEN_WRITE_FLAGS, FILE_PRIORITY)?;
        if opened {
            write_history_body(c, direct, fd)?;
            ea_file_close(c, fd, FILE_PRIORITY)?;
        }
        Ok(())
    })?;
    c.sw(gp.wrapping_add(GP_SAVE), 0);
    Ok(())
}

/// The opened-file branch of `Avalanche_LoadHistoryFile`: free the old histories and (when
/// owned) the old file data, read the 8-byte header into a new buffer and, when its magic
/// matches, read the history into a new buffer of the stored size and close the file. A bad
/// magic drops the file data and leaves the file open (as the old body does). `tag` is the
/// path buffer the allocations are named with.
fn load_history_file_data(c: &mut Cpu, gp: u32, tag: u32, fd: u32) -> R<()> {
    call_full(c, AVALANCHE_FREE_HISTORIES, [0; 8])?;
    let data = rd32(c, gp.wrapping_add(GP_FILE_DATA));
    let owned = rd32(c, gp.wrapping_add(GP_FILE_OWNED));
    if data != 0 && owned != 0 {
        call_full(c, EA_MEM_FREE, [sx(data), 0, 0, 0, 0, 0, 0, 0])?;
    }
    let header = call_full(c, OPERATOR_NEW_TAG, [8, sx(tag), 0, 0, 0, 0, 0, 0])?;
    ea_file_read(c, fd, 0, header as u32, 8, FILE_PRIORITY)?;
    if rd32(c, header as u32) != HISTORY_MAGIC {
        if header != 0 {
            call_full(c, EA_MEM_FREE, [header, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.sw(gp.wrapping_add(GP_FILE_DATA), 0);
        c.sw(gp.wrapping_add(GP_FILE_OWNED), 0);
        return Ok(());
    }
    let size = rd32(c, (header as u32).wrapping_add(4));
    if header != 0 {
        call_full(c, EA_MEM_FREE, [header, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let body = call_full(c, OPERATOR_NEW_TAG, [sx(size), sx(tag), 0, 0, 0, 0, 0, 0])?;
    c.sw(gp.wrapping_add(GP_FILE_OWNED), 1);
    c.sw(gp.wrapping_add(GP_FILE_DATA), body as u32 as u64);
    ea_file_read(c, fd, 0, body as u32, size.wrapping_add(8), FILE_PRIORITY)?;
    ea_file_close(c, fd, FILE_PRIORITY)?;
    c.sw(gp.wrapping_add(GP_BAD_COOKIE), 0);
    Ok(())
}

/// `void Avalanche_LoadHistoryFile(void)` (0x2d87d0): mark the history unresolved and bad,
/// open the course's `sav` history file and, when it opens, (re)load the file data; then clear
/// the load request and apply the loaded history.
pub fn avalanche_load_history_file(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let path = history_path(c, HISTORY_SUFFIX_SAV)?;
    c.sw(gp.wrapping_add(GP_RESOLVED), 0);
    c.sw(gp.wrapping_add(GP_BAD_COOKIE), 1);
    with_path(c, &path, |c, buf| {
        let (opened, fd) = ea_file_open_value(c, buf, OPEN_READ_FLAGS, FILE_PRIORITY)?;
        if opened {
            load_history_file_data(c, gp, buf, fd)?;
        }
        Ok(())
    })?;
    c.sw(gp.wrapping_add(GP_LOAD), 0);
    call_full(c, AVALANCHE_APPLY_HISTORY_DATA, [0; 8])?;
    Ok(())
}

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
    adapt(c, e_avalanche_stop)
}

fn e_avalanche_stop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(avalanche_stop(c, a.w(0))?))
}

fn a_avalanche_export_history_files(c: &mut Cpu) {
    adapt(c, e_avalanche_export_history_files)
}

fn e_avalanche_export_history_files(c: &mut Cpu, _: &Args) -> Done {
    avalanche_export_history_files(c)?;
    Ok(Out::VOID)
}

fn a_avalanche_write_history_file(c: &mut Cpu) {
    adapt(c, e_avalanche_write_history_file)
}

fn e_avalanche_write_history_file(c: &mut Cpu, a: &Args) -> Done {
    avalanche_write_history_file(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_avalanche_load_history_file(c: &mut Cpu) {
    adapt(c, e_avalanche_load_history_file)
}

fn e_avalanche_load_history_file(c: &mut Cpu, _: &Args) -> Done {
    avalanche_load_history_file(c)?;
    Ok(Out::VOID)
}

fn a_avalanche_debug_draw_instance(c: &mut Cpu) {
    adapt(c, e_avalanche_debug_draw_instance)
}

fn e_avalanche_debug_draw_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(avalanche_debug_draw_instance(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// Avalanche_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d81b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_stop)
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
        let r = avalanche_stop(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_WriteHistoryFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_write_history_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d83b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_write_history_file)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let r = avalanche_write_history_file(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_ExportHistoryFiles called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_export_history_files(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d8258;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_export_history_files)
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
        let ra = c.g[RA][0];
        let r = avalanche_export_history_files(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_LoadHistoryFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_load_history_file(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d87d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_load_history_file)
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
        let ra = c.g[RA][0];
        let r = avalanche_load_history_file(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_81b0, a_avalanche_stop, "Avalanche_Stop"),
    (
        0x002d_8258,
        a_avalanche_export_history_files,
        "Avalanche_ExportHistoryFiles",
    ),
    (
        0x002d_83b8,
        a_avalanche_write_history_file,
        "Avalanche_WriteHistoryFile",
    ),
    (
        0x002d_87d0,
        a_avalanche_load_history_file,
        "Avalanche_LoadHistoryFile",
    ),
    (
        0x002d_8a00,
        a_avalanche_debug_draw_instance,
        "Avalanche_DebugDrawInstance",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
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
    // The history-file fixtures: the location file name, the guest name, the open-succeeded
    // word, the bump allocator, the file image the read fake copies and the avalanche objects.
    const LOC_FILE: u32 = F + 0x10000;
    const NAME: u32 = F + 0x10100;
    const OPEN_OK: u32 = F + 0x10200;
    const ALLOC_COUNT: u32 = F + 0x30000;
    const IMAGE: u32 = F + 0x30100;
    const HEAP: u32 = F + 0x20000;
    const AVALANCHES: u32 = F + 0x11000;
    const NODES: u32 = F + 0x13000;
    const INSTANCES: u32 = F + 0x14000;
    const HISTORIES: u32 = F + 0x15000;
    const QUEUE_OPEN: u32 = 0x003d_d4e8;
    const QUEUE_CLOSE: u32 = 0x003d_d5a0;
    const WAIT_REQUEST: u32 = 0x003d_d1d8;
    const GET_REQUEST_STATUS: u32 = 0x003d_ce90;
    const RELEASE_REQUEST: u32 = 0x003d_d310;
    const TRANSFER_CHUNKED: u32 = 0x003d_eb50;
    const EA_FILE_OPEN: u32 = 0x003d_ebf0;
    const EA_FILE_READ: u32 = 0x003d_ec60;
    const EA_FILE_CLOSE: u32 = 0x003d_eca0;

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
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*
        };
    }

    log_fakes! {
        fake_00317e98, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002d7dd8, AVALANCHE_RELEASE_INSTANCE, ssx3_ee::s09::OVERRIDE_002D7DD8, ssx3_game_base::difftest::fakes::deleted_body;
        fake_0029def0, SSX_AUDIO_AVALANCHE, ssx3_ee::s08::OVERRIDE_0029DEF0, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002d83b8, AVALANCHE_WRITE_HISTORY_FILE, ssx3_ee::s09::OVERRIDE_002D83B8, ssx3_game_base::difftest::fakes::deleted_body;
        fake_0014dc80, CBE_GET_BE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body;
        fake_0014dd58, CBE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body;
        fake_00144be0, LOCATION_GET_ID, ssx3_ee::s01::OVERRIDE_00144BE0, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002d9a80, AVALANCHE_FREE_HISTORIES, ssx3_ee::s09::OVERRIDE_002D9A80, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002da028, AVALANCHE_APPLY_HISTORY_DATA, ssx3_ee::s09::OVERRIDE_002DA028, ssx3_game_base::difftest::fakes::deleted_body;
        fake_003dd4e8, QUEUE_OPEN, ssx3_ee::s14::OVERRIDE_003DD4E8, ssx3_game_base::difftest::fakes::deleted_body;
        fake_003dd5a0, QUEUE_CLOSE, ssx3_ee::s14::OVERRIDE_003DD5A0, ssx3_game_base::difftest::fakes::deleted_body;
        fake_003dd1d8, WAIT_REQUEST, ssx3_ee::s14::OVERRIDE_003DD1D8, ssx3_game_base::difftest::fakes::deleted_body;
        fake_003dd310, RELEASE_REQUEST, ssx3_ee::s14::OVERRIDE_003DD310, ssx3_game_base::difftest::fakes::deleted_body;
    }

    /// `cBENewRaceInterface_getLocationFile`: the fixture's location file name.
    fn fake_00144c48(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LOCATION_GET_FILE, ra);
        c.g[V0][0] = sx(LOC_FILE);
    }

    /// `Avalanche_WriteData`: answers `stride * rows`, the byte count it covers.
    fn fake_002d82a0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        let size = (c.g[T0][0] as u32).wrapping_mul(c.g[T1][0] as u32);
        fakes::fake(c, AVALANCHE_WRITE_DATA, ra);
        c.g[V0][0] = sx(size);
    }

    /// `FILESYS_getstatus`: 1 (the open succeeded) when the fixture says so.
    fn fake_003dce90(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GET_REQUEST_STATUS, ra);
        c.g[V0][0] = c.bus.read32(OPEN_OK) as u64;
    }

    /// The chunked transfer behind `EAFile_Read`: copies the fixture's file image into the
    /// buffer (`a2`), at most `a3` bytes (and 0x100).
    fn fake_003deb50(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        let (buffer, bytes) = (c.g[A2][0] as u32, (c.g[A3][0] as u32).min(0x100));
        fakes::fake(c, TRANSFER_CHUNKED, ra);
        for i in 0..bytes {
            let b = c.bus.read8(IMAGE + i);
            c.bus.write8(buffer.wrapping_add(i), b);
        }
    }

    /// `operator_new_tag`: the next 0x400-byte block of the fixture heap.
    fn fake_00317e30(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW_TAG, ra);
        let n = c.bus.read32(ALLOC_COUNT);
        c.bus.write32(ALLOC_COUNT, n + 1);
        c.g[V0][0] = sx(HEAP + 0x400 * n);
    }

    /// `sprintf`: the real producer, folded (the typed side formats the path in Rust).
    fn fake_00417828(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
    }

    /// The file layer's own entries run real code on the old side (their queue calls are the
    /// fakes above, which the typed side's owned cores call as well) and are not compared.
    fn file_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            EA_FILE_OPEN | EA_FILE_READ | EA_FILE_CLOSE => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn fake_0028b180(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AUDIO_GET_INSTANCE, ra);
        c.g[V0][0] = c.bus.read64(AUDIO_RET);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7e98, fake_00317e98);
            hook(0x002d_7dd8, fake_002d7dd8);
            hook(0x0029_def0, fake_0029def0);
            hook(0x002d_83b8, fake_002d83b8);
            hook(0x0028_b180, fake_0028b180);
            hook(0x0014_dc80, fake_0014dc80);
            hook(0x0014_dd58, fake_0014dd58);
            hook(0x0014_4be0, fake_00144be0);
            hook(0x0014_4c48, fake_00144c48);
            hook(0x002d_82a0, fake_002d82a0);
            hook(0x002d_9a80, fake_002d9a80);
            hook(0x002d_a028, fake_002da028);
            hook(0x0031_7e30, fake_00317e30);
            hook(0x0041_7828, fake_00417828);
            hook(0x003d_d4e8, fake_003dd4e8);
            hook(0x003d_d5a0, fake_003dd5a0);
            hook(0x003d_d1d8, fake_003dd1d8);
            hook(0x003d_d310, fake_003dd310);
            hook(0x003d_ce90, fake_003dce90);
            hook(0x003d_eb50, fake_003deb50);
        });
        c.bus.write32(GATE, MAGIC);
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

    fn put_str(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + text.len() as u32, 0);
    }

    /// The path fixtures shared by both history tests: the format and suffix strings (read-only
    /// data is zero in the test machine), the location file name, the open result.
    fn history_fixture(c: &mut Cpu, seed: u32) {
        put_str(c, HISTORY_PATH_FORMAT, b"%s%s.j");
        put_str(c, HISTORY_SUFFIX_XAV, b"xav");
        put_str(c, HISTORY_SUFFIX_SAV, b"sav");
        put_str(c, HISTORY_SUFFIX_GAV, b"gav");
        put_str(c, LOC_FILE, b"course/ara1/");
        put_str(c, NAME, b"nme");
        c.bus.write32(OPEN_OK, if seed % 5 == 4 { 0 } else { 1 });
        c.bus.write32(ALLOC_COUNT, 0);
    }

    /// Build `0..=2` avalanches with `0..=2` nodes each (lives from truncating to saturating),
    /// collisions and ground collisions; returns the list head.
    fn build_avalanches(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let lives = [0.0f32, -1.0, 1.0, 2.5, 3.0, 7.9, 1.0e10];
        let count = (seed / 3) % 3;
        let mut head = 0u32;
        let mut node_n = 0u32;
        for i in (0..count).rev() {
            let av = AVALANCHES + 0x400 * i;
            let nodes = (seed / 2 + i) % 3;
            let mut node_head = 0u32;
            for _ in 0..nodes {
                let node = NODES + 0x200 * node_n;
                let life = lives[(r.next_u32() % lives.len() as u32) as usize];
                c.bus.write32(node + ND_LIFE, life.to_bits());
                c.bus.write32(node + ND_HISTORY, HISTORIES + 0x40 * node_n);
                c.bus.write32(node + ND_NEXT, node_head);
                for k in 0..3 {
                    c.bus.write32(node + ND_START + 4 * k, r.next_u32());
                }
                node_head = node;
                node_n += 1;
            }
            let collisions = (seed + i) % 4;
            let ground = (seed / 4 + i) % 3;
            c.bus.write32(av + AV_NODES, node_head);
            c.bus.write32(av + AV_NEXT, head);
            c.bus.write16(av + AV_NUM_COLLISIONS, collisions as u16);
            c.bus.write16(av + AV_NUM_GROUND, ground as u16);
            for k in 0..collisions {
                let inst = INSTANCES + 0x100 * (4 * i + k);
                c.bus.write32(av + AV_COLLISIONS + 8 * k, r.next_u32());
                c.bus.write32(av + AV_COLLISIONS + 8 * k + 4, inst);
                c.bus.write32(inst + INST_RID, r.next_u32());
            }
            for k in 0..ground {
                c.bus.write16(av + AV_GROUND + 4 * k, r.next_u32() as u16);
                c.bus
                    .write16(av + AV_GROUND + 4 * k + 2, r.next_u32() as u16);
            }
            head = av;
        }
        head
    }

    fn new_write_history(c: &mut Cpu) {
        a_avalanche_write_history_file(c);
    }

    // --- Avalanche_WriteHistoryFile (0x002d83b8). ----------------------------------------------
    // Branches reached: no avalanche list (nothing happens, the save flag stays set) and a list
    // of 1..2 avalanches; open failing (no writes, no close, flag cleared) and succeeding;
    // direct 0 / 1 / noncanonical high bits forwarded whole to the data writer; avalanches with
    // 0..2 nodes (lives 0, -1, 1, 2.5, 3, 7.9 and a saturating 1e10: the size sum and the
    // per-node byte length wrap as in the old body), 0..3 collisions and 0..2 ground
    // collisions (the ground pair is written time-halfword first). The old `sprintf` and the
    // file layer's own entries are folded/dropped: the typed side formats the path in Rust and
    // calls the owned open/close cores, whose queue calls are the same fakes. Not reached:
    // unwind paths and loop events (no cycles charged).
    #[test]
    fn avalanche_write_history_file_boundary() {
        fakes::boundary_mapped(
            new_write_history,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_83b8);
                history_fixture(c, seed);
                let list = if seed % 8 == 0 {
                    0
                } else {
                    build_avalanches(c, &mut r, seed)
                };
                c.bus.write32(GAME_GP.wrapping_add(GP_AVALANCHE_LIST), list);
                c.bus.write32(GAME_GP.wrapping_add(GP_SAVE), 1);
                c.g[A0][0] = (seed % 2) as u64
                    | (if (seed / 7) % 4 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    });
                c.g[A1][0] = NAME as u64;
            },
            file_map,
            &[],
        );
    }

    fn new_load_history(c: &mut Cpu) {
        a_avalanche_load_history_file(c);
    }

    // --- Avalanche_LoadHistoryFile (0x002d87d0). -----------------------------------------------
    // Branches reached: open failing (flags set, nothing else) and succeeding; old file data
    // absent, owned (freed) and unowned (kept); file magic good (size 0 / 0x10 / 0x24: body
    // allocated, read with size + 8, file closed, bad-cookie cleared) and bad (header freed,
    // file data and ownership cleared, file left open). Not reached: a null header buffer (the
    // fixture allocator never answers 0) and unwind paths. Allocations are named with the lent
    // path buffer (a stack pointer, equal in the comparison).
    #[test]
    fn avalanche_load_history_file_boundary() {
        fakes::boundary_mapped(
            new_load_history,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_87d0);
                history_fixture(c, seed);
                let magic = if seed % 3 == 2 {
                    r.next_u32() | 1
                } else {
                    HISTORY_MAGIC
                };
                let size = [0u32, 0x10, 0x24][(seed / 3 % 3) as usize];
                c.bus.write32(IMAGE, magic);
                c.bus.write32(IMAGE + 4, size);
                for i in 0..0x30u32 {
                    c.bus.write8(IMAGE + 8 + i, r.next_u32() as u8);
                }
                let data = match seed % 4 {
                    0 => 0,
                    _ => F + 0x3a000,
                };
                c.bus.write32(GAME_GP.wrapping_add(GP_FILE_DATA), data);
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_FILE_OWNED), (seed / 2) % 2);
                c.bus.write32(GAME_GP.wrapping_add(GP_LOAD), 1);
                c.bus.write32(GAME_GP.wrapping_add(GP_RESOLVED), 1);
                c.bus.write32(GAME_GP.wrapping_add(GP_BAD_COOKIE), 0);
            },
            file_map,
            &[],
        );
    }
}

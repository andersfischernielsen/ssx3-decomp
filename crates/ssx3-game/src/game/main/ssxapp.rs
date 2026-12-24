//! `src/main/ssxapp.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::VSlot;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::render::particle::gp;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    // 0x0022_6900 ssx_app_init (SSXApp_Init) is ported but left out: its
    // callees (graphics manager creation, the boot shape load from disc)
    // cannot be bounded in a differential test.





];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Crowd / section manager.

// ---------------------------------------------------------------------------
// The application tick.

// ---------------------------------------------------------------------------
// VU0.

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// Crowd manager.

/// `void SSXApp_Init(SSXApp* self, int argc, char** argv)` (0x226900): boot
/// the application. Registers the app at `gp-0x848`, creates the pad queue
/// (`gp-0x850`), the PS2 graphics manager (`gp-0x854`, then its vtable slot
/// 0x10 init), the light and bezier managers, the small allocations (the byte
/// at `gp-0x844`, the two 0x2a4-byte pad records at +0xa8), parses the command
/// line, sets the graphics mode (slot 0x160, 0x100), loads the boot shape
/// (`SHPS_Find` + slot 0x170) into the app's +0xa0, makes the 0x1c-byte tint
/// (+0xa4, white), hands the pre-start screen to `App_SetNextState`, and
/// records the game mode manager (+0xc0) and the async front end manager
/// (+0x11c).
///
/// Not in `OVERRIDES`: its callees (graphics manager creation and init, the
/// boot shape load from disc) cannot be bounded in a differential test; the
/// port is otherwise exact (see the ignored `ssx_app_init_matches`).
pub fn ssx_app_init(c: &mut Cpu) {
    /// `SSXApp::mPadRecords[2]` (0x2a4 bytes each).
    const PAD_RECORDS: u32 = 0xa8;
    /// What `func_002C7440` (statemachine.cpp) returns.
    const STATE_CONFIG: u32 = 0x9c;
    const BOOT_SHAPE: u32 = 0xa0;
    const TINT: u32 = 0xa4;
    const GAME_MODE_MAN: u32 = 0xc0;
    const FE_ASYNC_MANAGER: u32 = 0x11c;
    /// `PS2GraphicsMan::vtable` pointer.
    const GFX_VTABLE: u32 = 0x10d8;
    /// `EA_MemAllocNamed(size, name, 0, 0)`.
    const ALLOC: u32 = 0x0031_7d70;
    guest(c, |c| {
        c.cycles += 48;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S2, 0x60);
        frame.save(c, S3, 0x50);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S4, 0x40);
        c.g[S3][0] = c.g[A2][0];
        frame.save(c, S0, 0x80);
        c.g[S4][0] = c.g[A1][0];
        frame.save(c, S1, 0x70);
        let app = r32(c, S2);
        c.g[S0][0] = sx(app.wrapping_add(PAD_RECORDS));
        frame.save(c, S5, 0x30);
        c.g[S1][0] = 1;
        frame.save_ra(c, 0x20);
        c.g[S5][0] = 0x0048_0000;
        Addr(gp(c, -0x848)).sw(c, c.g[S2][0]);
        // func_002C7440: the state machine configuration.
        call_ptr(c, 0x002c_7440, 0x0022_6940)?;

        // The pad queue (0x2efc bytes), kept in a stack slot.
        alloc_args(c, 0x2efc, 0x0047_9a40);
        Addr(app).off(STATE_CONFIG).sw(c, c.g[V0][0]);
        call_ptr(c, ALLOC, 0x0022_695c)?;
        Addr(sp(c)).sw(c, c.g[V0][0]);
        c.g[A0][0] = Addr(sp(c)).lw(c);
        // PadQueue_ctor
        call_ptr(c, 0x0032_6a28, 0x0022_696c)?;
        c.g[V0][0] = Addr(sp(c)).lw(c);
        Addr(gp(c, -0x850)).sw(c, c.g[V0][0]);

        // The graphics manager, then its init method (vtable slot 0x10).
        // PS2GraphicsMan_Create
        call_ptr(c, 0x0037_5a08, 0x0022_6978)?;
        let gfx = c.g[V0][0];
        c.g[V1][0] = Addr(gfx as u32).off(GFX_VTABLE).lw(c);
        Addr(gp(c, -0x854)).sw(c, gfx);
        let init = VSlot::read(c, c.g[V1][0], 0x10);
        c.g[A1][0] = init.func;
        c.g[A0][0] = init.this(gfx);
        call_ptr(c, init.func as u32, 0x0022_6990)?;
        // LightMan_construct, BezierMan_construct
        call_ptr(c, 0x0038_dbd0, 0x0022_6998)?;
        call_ptr(c, 0x0038_aef8, 0x0022_69a0)?;

        // One byte at gp-0x844.
        alloc_args(c, 1, 0x0047_9a50);
        call_ptr(c, ALLOC, 0x0022_69b8)?;
        Addr(gp(c, -0x844)).sw(c, c.g[V0][0]);

        // The two pad records, each with its first word cleared.
        loop {
            c.cycles += 10;
            c.g[A0][0] = 0x2a4;
            c.g[A1][0] = sx(r32(c, S5).wrapping_sub(0x65a0));
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            call_ptr(c, ALLOC, 0x0022_69d4)?;
            c.g[S1][0] = sx(r32(c, S1).wrapping_sub(1));
            let record = r32(c, V0);
            Addr(r32(c, S0)).sw(c, c.g[V0][0]);
            Addr(record).sw(c, 0);
            let more = (c.g[S1][0] as i64) >= 0;
            c.g[S0][0] = sx(r32(c, S0).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0022_69c0);
            }
        }

        c.cycles += 94;
        Addr(app).off(0x84).sw(c, 0);
        c.g[A2][0] = c.g[S3][0];
        Addr(app).off(0x80).sw(c, 0);
        c.g[A0][0] = c.g[S2][0];
        Addr(app).off(0x7c).sw(c, 0);
        c.g[A1][0] = c.g[S4][0];
        // SSXApp_ParseCommandLine(self, argc, argv)
        call_ptr(c, 0x0022_7bf0, 0x0022_6a04)?;

        // Graphics vtable slot 0x160 (0x100).
        c.g[A2][0] = Addr(gp(c, -0x854)).lw(c);
        c.g[A1][0] = 0x100;
        c.g[V0][0] = Addr(r32(c, A2)).off(GFX_VTABLE).lw(c);
        let mode = VSlot::read(c, c.g[V0][0], 0x160);
        c.g[V1][0] = mode.func;
        c.g[A0][0] = mode.this(c.g[A2][0]);
        call_ptr(c, mode.func as u32, 0x0022_6a20)?;

        // The boot shape: SHPS_Find(0x47ab40, 0x4a28b0), then slot 0x170
        // loads it (name 0x479a70, 0, 1, -1).
        c.g[S0][0] = Addr(gp(c, -0x854)).lw(c);
        c.g[A0][0] = 0x0047_ab40;
        c.g[A1][0] = 0x004a_28b0;
        c.g[S1][0] = Addr(r32(c, S0)).off(GFX_VTABLE).lw(c);
        c.g[V0][0] = Addr(r32(c, S1)).off(0x170).lh(c);
        c.g[S0][0] = sx(r32(c, S0).wrapping_add(r32(c, V0)));
        call_ptr(c, 0x003b_39b8, 0x0022_6a44)?;
        c.g[T2][0] = Addr(r32(c, S1)).off(0x174).lw(c);
        c.g[T0][0] = 1;
        c.g[T1][0] = 0xffff_ffff_ffff_ffff;
        c.g[A1][0] = c.g[V0][0];
        c.g[A2][0] = 0x0047_9a70;
        c.g[A0][0] = c.g[S0][0];
        c.g[A3][0] = 0;
        call_ptr(c, r32(c, T2), 0x0022_6a68)?;
        c.g[V1][0] = Addr(gp(c, -0x848)).lw(c);
        c.g[A0][0] = Addr(gp(c, -0x854)).lw(c);
        Addr(r32(c, V1)).off(BOOT_SHAPE).sw(c, c.g[V0][0]);
        // func_00369FF8(gfx)
        call_ptr(c, 0x0036_9ff8, 0x0022_6a78)?;

        // The tint: { 0, 0, 0, 1.0, 1.0, 1.0, 1.0 }, built on the stack.
        alloc_args(c, 0x1c, 0x0047_9a80);
        call_ptr(c, ALLOC, 0x0022_6a90)?;
        let tint = r32(c, V0);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 0);
        c.g[A1][0] = 0x0048_0000;
        Addr(tint).sw(c, 0);
        c.g[A2][0] = 0x100;
        frame_swc1(c, 0x1c);
        c.g[A3][0] = 0;
        frame_swc1(c, 0x10);
        c.g[A1][0] = 0x0047_9a90;
        frame_swc1(c, 0x14);
        frame_swc1(c, 0x18);
        Addr(tint).off(4).sw(c, 0);
        Addr(tint).off(8).sw(c, 0);
        Addr(app).off(TINT).sw(c, c.g[V0][0]);
        // The unaligned doubleword copy (ldl/ldr, sdl/sdr) of the four
        // floats into +0xc..+0x1c.
        c.g[V1][0] = c.ld(sp(c).wrapping_add(0x10));
        c.g[T0][0] = c.ld(sp(c).wrapping_add(0x18));
        let (lo, hi) = (c.g[V1][0], c.g[T0][0]);
        Addr(tint).off(0xc).sw(c, lo);
        Addr(tint).off(0x10).sw(c, lo >> 32);
        Addr(tint).off(0x14).sw(c, hi);
        Addr(tint).off(0x18).sw(c, hi >> 32);

        // The pre-start screen (0xc bytes, flags 0x100) as the next state.
        c.g[A0][0] = 0xc;
        call_ptr(c, ALLOC, 0x0022_6af0)?;
        c.g[A0][0] = c.g[V0][0];
        // PreStartScreen_ctor
        call_ptr(c, 0x0023_2328, 0x0022_6af8)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S2][0];
        // App_SetNextState(self, screen)
        call_ptr(c, 0x0031_6ef8, 0x0022_6b04)?;
        // GameModeMan_GetGM
        call_ptr(c, 0x0023_7cf8, 0x0022_6b0c)?;
        alloc_args(c, 0x590, 0x0047_9aa0);
        Addr(app).off(GAME_MODE_MAN).sw(c, c.g[V0][0]);
        call_ptr(c, ALLOC, 0x0022_6b28)?;

        // The async front end manager: construct, store, start.
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x001a_3590, 0x0022_6b30)?;
        Addr(app).off(FE_ASYNC_MANAGER).sw(c, c.g[V0][0]);
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x001a_3648, 0x0022_6b3c)?;

        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `EA_MemAllocNamed(size, name, 0, 0)` arguments as `SSXApp_Init` sets
/// them (`a0` last).
fn alloc_args(c: &mut Cpu, size: u64, name: u64) {
    c.g[A1][0] = name;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    c.g[A0][0] = size;
}

/// `swc1 f0, off(sp)`.
fn frame_swc1(c: &mut Cpu, off: u32) {
    c.swc1(0, sp(c).wrapping_add(off));
}

// ---------------------------------------------------------------------------
// Nash_ClassifyEffect: a jump-table dispatcher (VU0 setup, then three
// per-effect registration lists).
//
// The port follows the generated `__entries` twin block for block, so a
// thread switch that resumes it at any of the table's case labels behaves
// like the generated function.

// ---------------------------------------------------------------------------
// 2D crowd.

// ---------------------------------------------------------------------------
// Crowd.

// ---------------------------------------------------------------------------
// Crowd manager.

// ---------------------------------------------------------------------------
// 2D crowd camera flashes.

/// `CrowdMan2d` fields of the flash sprites.
mod crowd2d {}

pub(crate) mod nash {}

// ------------------------------------------------- CrowdMan2d_RenderSprites

pub(crate) mod nash_callee {}

pub(crate) mod nash_fx {}

// ---------------------------------------------------------------------------
// Nash_ClassifyPatches (0x22a408)

// ---------------------------------------------------------------------------
// CrowdMan2d_Remove (0x2297d8)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// CrowdMan2d_BindInstanceFrame (0x00229820)

/// `base + off` as a 32-bit guest address.
#[inline(always)]
pub(crate) fn oc429_at(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

/// `ssx_LoadNetModules()` (0x228ee0): load the network IOP modules through
/// the module loader (`0x319718(loader, path, wait, arglen, args)`, loader at
/// `gp + 0xda4`): USBD, USBKB, DEV9, (`0x319930`), INET, NETCNF (its argument
/// string built by `sprintf`), INETCTL, SMAP, PPP, SPDUART (another
/// `sprintf`), PPPOE (only when both the SMAP and the SPDUART load worked);
/// then, if any network adapter loaded (`gp - 0x704`), `yield(10)` and the
/// LIBNET / DRTYSCKF / LGAUD / VOIPF modules and the voice start/stop
/// (`0x3f6a40` or `0x3f6ab0`); finally `0x266788()`. All modules go through
/// `call_ptr`: the constants are string addresses in the `0x47xxxx` data.
pub fn ssx_load_net_modules(c: &mut Cpu) {
    if c.pc != 0x00228ee0 {
        return ssx_load_net_modules_resume(c);
    }
    guest(c, |c| {
        const LOAD: u32 = 0x0031_9718;
        const SPRINTF: u32 = 0x0041_7828;
        c.cycles += 77;
        let frame = Frame::open(c, 0x140);
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x48_0000;
        c.g[T0][0] = 0x48_0000;
        frame.save(c, S0, 0x130);
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5678)));
        frame.save(c, S1, 0x120);
        c.g[T0][0] = sx(oc429_at(c.g[T0][0], 0u32.wrapping_sub(0x5668)));
        frame.save(c, S2, 0x110);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x100);
        c.g[A3][0] = 0x2b;
        call_ptr(c, LOAD, 0x0022_8f14)?; // USBD.IRX ("hub")
        c.g[S2][0] = 0;
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x48_0000;
        c.g[T0][0] = 0x48_0000;
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5638)));
        c.g[T0][0] = sx(oc429_at(c.g[T0][0], 0u32.wrapping_sub(0x5628)));
        c.g[A2][0] = 0;
        c.g[A3][0] = 0x10;
        call_ptr(c, LOAD, 0x0022_8f38)?; // USBKB.IRX ("keybd")
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x48_0000;
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5618)));
        c.g[T0][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        call_ptr(c, LOAD, 0x0022_8f54)?; // DEV9.IRX
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        call_ptr(c, 0x0031_9930, 0x0022_8f5c)?;
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x48_0000;
        c.g[T0][0] = 0x48_0000;
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5608)));
        c.g[T0][0] = sx(oc429_at(c.g[T0][0], 0u32.wrapping_sub(0x55f8)));
        c.g[A2][0] = 1;
        c.g[A3][0] = 0x12;
        call_ptr(c, LOAD, 0x0022_8f7c)?; // INET.IRX ("mem=96KB")
                                         // sprintf(buf, "icon...", ...)
        c.g[V1][0] = 0x48_0000;
        c.g[V0][0] = 0x4a_0000;
        c.g[S0][0] = sx(oc429_at(c.g[V1][0], 0u32.wrapping_sub(0x66e8)));
        c.g[S1][0] = sx(oc429_at(c.g[V0][0], 0x29f0));
        c.g[A1][0] = 0x48_0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[T1][0] = c.g[S0][0];
        c.g[T2][0] = c.g[S1][0];
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x55e0)));
        c.g[A2][0] = c.g[S0][0];
        c.g[A3][0] = c.g[S1][0];
        c.g[T0][0] = 0;
        call_ptr(c, SPRINTF, 0x0022_8fb0)?;
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x48_0000;
        c.g[T0][0] = c.g[SP][0];
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x55a8)));
        c.g[A3][0] = sx(oc429_at(c.g[V0][0], 1));
        c.g[A2][0] = 1;
        call_ptr(c, LOAD, 0x0022_8fcc)?; // NETCNF.IRX (buf)
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x48_0000;
        c.g[T0][0] = 0x48_0000;
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5598)));
        c.g[T0][0] = sx(oc429_at(c.g[T0][0], 0u32.wrapping_sub(0x5588)));
        c.g[A2][0] = 1;
        c.g[A3][0] = 0x14;
        call_ptr(c, LOAD, 0x0022_8fec)?; // INETCTL.IRX ("-no_auto")
        c.g[A1][0] = 0x48_0000;
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5570)));
        c.sw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x704)), 0);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        call_ptr(c, LOAD, 0x0022_900c)?; // SMAP.IRX
        let smap_failed = (c.g[V0][0] as i64) < 0;
        c.g[V0][0] = 1;
        if !smap_failed {
            c.cycles += 2;
            c.g[S2][0] = 1;
            c.sw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x704)), c.g[V0][0]);
        }
        // PPP, then the dial-up string and SPDUART.
        c.cycles += 23;
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = 0x4a_0000;
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0x29f8));
        c.g[A2][0] = 1;
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        call_ptr(c, LOAD, 0x0022_9038)?; // PPP.IRX
        c.g[A1][0] = 0x48_0000;
        c.g[A2][0] = c.g[S0][0];
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5560)));
        c.g[A3][0] = c.g[S1][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0;
        call_ptr(c, SPRINTF, 0x0022_9054)?;
        c.g[A1][0] = 0x48_0000;
        c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
        c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5538)));
        c.g[A3][0] = sx(oc429_at(c.g[V0][0], 1));
        c.g[A2][0] = 0;
        c.g[T0][0] = c.g[SP][0];
        call_ptr(c, LOAD, 0x0022_9070)?; // SPDUART.IRX (buf)
        let spd_failed = (c.g[V0][0] as i64) < 0;
        c.g[V0][0] = 1;
        if !spd_failed {
            c.cycles += 1;
            c.sw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x704)), c.g[V0][0]);
        }
        // PPPOE when an adapter loaded and the SMAP one did.
        'pppoe: {
            c.cycles += 3;
            c.g[V0][0] = c.lw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x704)));
            if c.g[V0][0] == 0 {
                break 'pppoe;
            }
            c.cycles += 2;
            let no_smap = c.g[S2][0] == 0;
            c.g[A1][0] = 0x48_0000;
            if no_smap {
                break 'pppoe;
            }
            c.cycles += 6;
            c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
            c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5528)));
            c.g[A2][0] = 1;
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, LOAD, 0x0022_90a8)?; // PPPOE.IRX
        }
        c.cycles += 5;
        c.g[A0][0] = 10;
        call_ptr(c, 0x003e_52b0, 0x0022_90b0)?; // THREAD_yieldticks(10)
        c.g[V0][0] = c.lw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x704)));
        if c.g[V0][0] != 0 {
            'voip: {
                c.cycles += 35;
                c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
                call_ptr(c, 0x0031_97d0, 0x0022_90c4)?;
                c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
                c.g[A1][0] = 0x48_0000;
                c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5518)));
                c.g[A2][0] = 1;
                c.g[A3][0] = 0;
                c.g[T0][0] = 0;
                call_ptr(c, LOAD, 0x0022_90e0)?; // LIBNET.IRX
                c.g[A0][0] = 0;
                call_ptr(c, 0x0040_b130, 0x0022_90e8)?;
                c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
                c.g[A1][0] = 0x48_0000;
                c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x5508)));
                c.g[T0][0] = 0;
                c.g[A2][0] = 1;
                c.g[A3][0] = 0;
                call_ptr(c, LOAD, 0x0022_9104)?; // DRTYSCKF.IRX
                c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
                c.g[A1][0] = 0x48_0000;
                c.g[T0][0] = 0x48_0000;
                c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x54f8)));
                c.g[T0][0] = sx(oc429_at(c.g[T0][0], 0u32.wrapping_sub(0x54e8)));
                c.g[A2][0] = 0;
                c.g[A3][0] = 0x12;
                call_ptr(c, LOAD, 0x0022_9124)?; // LGAUD.IRX ("rpc=0")
                c.g[A1][0] = 0x48_0000;
                c.g[A0][0] = c.lw(oc429_at(c.g[GP][0], 0xda4));
                c.g[A1][0] = sx(oc429_at(c.g[A1][0], 0u32.wrapping_sub(0x54d0)));
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.g[T0][0] = 0;
                call_ptr(c, LOAD, 0x0022_9140)?; // VOIPF.IRX
                if (c.g[V0][0] as i64) >= 0 {
                    c.cycles += 4;
                    call_ptr(c, 0x003f_6a40, 0x0022_9150)?;
                    break 'voip;
                }
                c.cycles += 2;
                call_ptr(c, 0x003f_6ab0, 0x0022_9160)?;
            }
        }
        c.cycles += 8;
        call_ptr(c, 0x0026_6788, 0x0022_9168)?;
        frame.restore(c, S0, 0x130);
        frame.restore(c, S1, 0x120);
        frame.restore(c, S2, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `ssx_load_net_modules` (converted from the `entries` body): any entry
/// other than 0x00228ee0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_load_net_modules_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00228ee0 => {
                    c.cycles += 77;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = 0x480000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5678));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x5668));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[A2][0] = 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x100), c.g[RA][0]);
                    c.g[RA][0] = sx(0x00228f14);
                    c.g[A3][0] = 0x2b;
                    call_ptr(c, 0x00319718, 0x00228f14)?;
                    c.g[S2][0] = 0u64;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5638));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x5628));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00228f38);
                    c.g[A3][0] = 0x10;
                    call_ptr(c, 0x00319718, 0x00228f38)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5618));
                    c.g[T0][0] = 0u64;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00228f54);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x00228f54)?;
                    c.g[RA][0] = sx(0x00228f5c);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    call_ptr(c, 0x00319930, 0x00228f5c)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5608));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x55f8));
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x00228f7c);
                    c.g[A3][0] = 0x12;
                    call_ptr(c, 0x00319718, 0x00228f7c)?;
                    c.g[V1][0] = 0x480000;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x66e8));
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x29f0));
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[T1][0] = c.g[S0][0];
                    c.g[T2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x55e0));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A3][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00228fb0);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00417828, 0x00228fb0)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x55a8));
                    c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x00228fcc);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x00319718, 0x00228fcc)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5598));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x5588));
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x00228fec);
                    c.g[A3][0] = 0x14;
                    call_ptr(c, 0x00319718, 0x00228fec)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5570));
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x704), 0u64);
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0022900c);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x0022900c)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0022901c;
                        continue;
                    }
                    pc = 0x00229014;
                    continue;
                }
                0x00229014 => {
                    c.cycles += 2;
                    c.g[S2][0] = 0x1;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x704), c.g[V0][0]);
                    pc = 0x0022901c;
                    continue;
                }
                0x0022901c => {
                    c.cycles += 23;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x29f8));
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00229038);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x00229038)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5560));
                    c.g[A3][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00229054);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00417828, 0x00229054)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5538));
                    c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00229070);
                    c.g[T0][0] = c.g[SP][0];
                    call_ptr(c, 0x00319718, 0x00229070)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0022907c;
                        continue;
                    }
                    pc = 0x00229078;
                    continue;
                }
                0x00229078 => {
                    c.cycles += 1;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x704), c.g[V0][0]);
                    pc = 0x0022907c;
                    continue;
                }
                0x0022907c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x704));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x002290a8;
                        continue;
                    }
                    pc = 0x00229088;
                    continue;
                }
                0x00229088 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[A1][0] = 0x480000;
                    if t {
                        pc = 0x002290a8;
                        continue;
                    }
                    pc = 0x00229090;
                    continue;
                }
                0x00229090 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5528));
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002290a8);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x002290a8)?;
                    pc = 0x002290a8;
                    continue;
                }
                0x002290a8 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002290b0);
                    c.g[A0][0] = 0xa;
                    call_ptr(c, 0x003e52b0, 0x002290b0)?;
                    pc = 0x002290b0;
                    continue;
                }
                0x002290b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x704));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x00229160;
                        continue;
                    }
                    pc = 0x002290bc;
                    continue;
                }
                0x002290bc => {
                    c.cycles += 35;
                    c.g[RA][0] = sx(0x002290c4);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    call_ptr(c, 0x003197d0, 0x002290c4)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5518));
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002290e0);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x002290e0)?;
                    c.g[RA][0] = sx(0x002290e8);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x0040b130, 0x002290e8)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5508));
                    c.g[T0][0] = 0u64;
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x00229104);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x00229104)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = 0x480000;
                    c.g[T0][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x54f8));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x54e8));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00229124);
                    c.g[A3][0] = 0x12;
                    call_ptr(c, 0x00319718, 0x00229124)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xda4));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x54d0));
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00229140);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x00319718, 0x00229140)?;
                    let t = (c.g[V0][0] as i64) < 0;

                    if t {
                        pc = 0x00229158;
                        continue;
                    }
                    pc = 0x00229148;
                    continue;
                }
                0x00229148 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00229150);
                    call_ptr(c, 0x003f6a40, 0x00229150)?;
                    let t = true;

                    if t {
                        pc = 0x00229160;
                        continue;
                    }
                    pc = 0x00229158;
                    continue;
                }
                0x00229158 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00229160);
                    call_ptr(c, 0x003f6ab0, 0x00229160)?;
                    pc = 0x00229160;
                    continue;
                }
                0x00229160 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x00229168);
                    call_ptr(c, 0x00266788, 0x00229168)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x100));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00228ee0, 0x00229180);
                    return Ok(());
                }
            }
        }
    });
}

/// `lui 0x480000`: the string and global pool that the generated code
/// reaches with `0x480000 - off`.
pub(crate) const BOOT_HI_DATA: u32 = 0x0048_0000;

/// `lui 0x4a0000`: the second string pool (`D_004A29xx`).
pub(crate) const BOOT_HI_STR2: u32 = 0x004a_0000;

/// `lui 0x440000`: the texture-name table at `+0x2100`.
pub(crate) const BOOT_HI_TEX: u32 = 0x0044_0000;

/// `lui 0x530000`: the BE option struct at `+0x5610` (copied by `Cfg_82D0()`).
pub(crate) const BOOT_HI_BEOPT: u32 = 0x0053_0000;

/// Offset of the BE option struct from `BOOT_HI_BEOPT` (the `Cfg_82D0()` source).
pub(crate) const BOOT_BEOPT_OFF: u32 = 0x5610;

/// SSXApp fields the load writes or reads.
pub(crate) const BOOT_SELF_BE: u32 = 0x78;

pub(crate) const BOOT_SELF_FONTS: u32 = 0x88;

pub(crate) const BOOT_SELF_ANIM_DB: u32 = 0x90;

pub(crate) const BOOT_SELF_ANIM_MAP: u32 = 0x94;

pub(crate) const BOOT_SELF_PADS: u32 = 0xa8;

pub(crate) const BOOT_SELF_PLAYERS: u32 = 0xb0;

pub(crate) const BOOT_SELF_INPUT_MAPS: u32 = 0xb8;

pub(crate) const BOOT_SELF_CMDLINE_TRACK: u32 = 0xcc;

pub(crate) const BOOT_SELF_BIG_TEX: u32 = 0xec;

pub(crate) const BOOT_SELF_BIG_RWRD: u32 = 0x118;

/// The SSXApp pointer as the register holds it (read after every call).
#[inline(always)]
pub(crate) fn boot_self(c: &Cpu) -> u32 {
    c.g[S4][0] as u32
}

/// `if (BXFILE_exists(name)) FILESYS_addbigsync(name, 0, 100, &self->field)`:
/// one of the four generated blocks that open the audio big files. `pre` is
/// the cycles charged at the block head, `name_lo` the string at
/// `0x480000 - name_lo`, `field` the self field the handle goes to.
pub(crate) fn boot_big_if_exists(
    c: &mut Cpu,
    pre: u64,
    name_lo: u32,
    field: u32,
    ret_exists: u32,
    ret_add: u32,
) -> Flow {
    c.cycles += pre;
    c.g[V0][0] = BOOT_HI_DATA as u64;
    c.g[S0][0] = sx(BOOT_HI_DATA.wrapping_sub(name_lo));
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0031_7f38, ret_exists)?; // BXFILE_exists
    let found = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S0][0];
    if found {
        c.cycles += 4;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0x64;
        c.g[A3][0] = sx(boot_self(c).wrapping_add(field));
        call_ptr(c, 0x003d_ed50, ret_add)?; // FILESYS_addbigsync
    }
    Ok(())
}

/// The inline copy of the 0x288-byte BE option snapshot (`Cfg_82D0()` by
/// value) into the stack buffer at SP, as the generated code does it. `src`
/// is the source register; its address is advanced in 32-byte steps. Aligned
/// sources (`src & 7 == 0`) use `ld`/`sd` with the registers `al`; unaligned
/// ones use `ldl`/`ldr`/`sdl`/`sdr` with `ua`. The 8-byte tail is copied by
/// the next block (see [`boot_cfg_tail`]). `heads` are the two loop heads for
/// the event checks.
pub(crate) fn boot_cfg_copy(
    c: &mut Cpu,
    src: usize,
    ua: [usize; 4],
    al: [usize; 4],
    heads: (u32, u32),
) {
    c.g[V0][0] = c.g[src][0] & 0x7;
    let aligned = c.g[V0][0] == 0;
    c.g[V1][0] = c.g[SP][0];
    if !aligned {
        c.cycles += 1;
        c.g[V0][0] = sx((c.g[src][0] as u32).wrapping_add(0x280));
        loop {
            c.cycles += 19;
            let s = c.g[src][0] as u32;
            let d = c.g[V1][0] as u32;
            for k in 0..4 {
                let off = (8 * k) as u32;
                c.ldl(ua[k], s.wrapping_add(off + 7));
                c.ldr(ua[k], s.wrapping_add(off));
            }
            for k in 0..4 {
                let off = (8 * k) as u32;
                c.sdl(ua[k], d.wrapping_add(off + 7));
                c.sdr(ua[k], d.wrapping_add(off));
            }
            c.g[src][0] = sx(s.wrapping_add(0x20));
            let more = c.g[src][0] != c.g[V0][0];
            c.g[V1][0] = sx(d.wrapping_add(0x20));
            if more {
                if event_due(c) {
                    deliver_event_here(c, heads.0);
                }
                continue;
            }
            c.cycles += 2;
            return;
        }
    }
    c.cycles += 1;
    c.g[V0][0] = sx((c.g[src][0] as u32).wrapping_add(0x280));
    loop {
        c.cycles += 11;
        let s = c.g[src][0] as u32;
        let d = c.g[V1][0] as u32;
        for k in 0..4 {
            c.g[al[k]][0] = c.ld(s.wrapping_add((8 * k) as u32));
        }
        for k in 0..4 {
            c.sd(d.wrapping_add((8 * k) as u32), c.g[al[k]][0]);
        }
        c.g[src][0] = sx(s.wrapping_add(0x20));
        let more = c.g[src][0] != c.g[V0][0];
        c.g[V1][0] = sx(d.wrapping_add(0x20));
        if more {
            if event_due(c) {
                deliver_event_here(c, heads.1);
            }
            continue;
        }
        return;
    }
}

/// The 8-byte tail of a [`boot_cfg_copy`] (`ldl`/`ldr` from the end of the
/// source into `reg`, then `sdl`/`sdr` to SP+0x280). The caller charges the
/// block's cycles.
pub(crate) fn boot_cfg_tail(c: &mut Cpu, src: usize, reg: usize) {
    let s = c.g[src][0] as u32;
    let d = c.g[V1][0] as u32;
    c.ldl(reg, s.wrapping_add(7));
    c.ldr(reg, s);
    c.sdl(reg, d.wrapping_add(7));
    c.sdr(reg, d);
}

/// `cSSXApp_initload(SSXApp* self)` (0x2282d0, `SSXApp_BootLoad`): the game's
/// one-time load. Starts the net modules (`initOnline`), opens the big files
/// that exist, the scripts, the 11 character textures and `rwrdps2.big`,
/// creates the ScriptEngine, loads `input.map` and `input2.map` into the
/// input maps and gives both players a cInput on the first map, loads the
/// fonts, applies the display options and the locale, builds the animation
/// data, starts the audio with the saved volumes, inits the world triggers
/// and copies a non-empty command-line track.
///
/// `Cfg_82D0()` by value is the inline copy of the BE option struct, five
/// times: each `cSSXAudio_*` argument is read from the stack copy.
pub fn ssxapp_boot_load(c: &mut Cpu) {
    if c.pc != 0x002282d0 {
        return ssxapp_boot_load_resume(c);
    }
    guest(c, ssxapp_boot_load_body);
}

/// Native resume of `ssxapp_boot_load` (converted from the `entries` body): any entry
/// other than 0x002282d0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssxapp_boot_load_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002282d0 => {
                    c.cycles += 13;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x330));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x2e0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x310));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x300));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x2f0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x2d0));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x2c0));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x2b0));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x2a0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x290), c.g[RA][0]);
                    c.g[RA][0] = sx(0x00228304);
                    c.g[S4][0] = c.g[A0][0];
                    Callee {
                        addr: 0x00228ee0,
                        f: ee::s05::ssx_LoadNetModules,
                    }
                    .call(c, 0x00228304)?;
                    pc = 0x00228304;
                    continue;
                }
                0x00228304 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x480000;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x57d8));
                    c.g[RA][0] = sx(0x00228314);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317f38, 0x00228314)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0022832c;
                        continue;
                    }
                    pc = 0x0022831c;
                    continue;
                }
                0x0022831c => {
                    c.cycles += 4;
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0x64;
                    c.g[RA][0] = sx(0x0022832c);
                    c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xd8));
                    call_ptr(c, 0x003ded50, 0x0022832c)?;
                    pc = 0x0022832c;
                    continue;
                }
                0x0022832c => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x480000;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x57c0));
                    c.g[RA][0] = sx(0x0022833c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317f38, 0x0022833c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x00228354;
                        continue;
                    }
                    pc = 0x00228344;
                    continue;
                }
                0x00228344 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0x64;
                    c.g[RA][0] = sx(0x00228354);
                    c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xdc));
                    call_ptr(c, 0x003ded50, 0x00228354)?;
                    pc = 0x00228354;
                    continue;
                }
                0x00228354 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x480000;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x57a8));
                    c.g[RA][0] = sx(0x00228364);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317f38, 0x00228364)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0022837c;
                        continue;
                    }
                    pc = 0x0022836c;
                    continue;
                }
                0x0022836c => {
                    c.cycles += 4;
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0x64;
                    c.g[RA][0] = sx(0x0022837c);
                    c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xd4));
                    call_ptr(c, 0x003ded50, 0x0022837c)?;
                    pc = 0x0022837c;
                    continue;
                }
                0x0022837c => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x480000;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5790));
                    c.g[RA][0] = sx(0x0022838c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317f38, 0x0022838c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x002283a4;
                        continue;
                    }
                    pc = 0x00228394;
                    continue;
                }
                0x00228394 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0x64;
                    c.g[RA][0] = sx(0x002283a4);
                    c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xe0));
                    call_ptr(c, 0x003ded50, 0x002283a4)?;
                    pc = 0x002283a4;
                    continue;
                }
                0x002283a4 => {
                    c.cycles += 21;
                    c.g[RA][0] = sx(0x002283ac);
                    c.g[S6][0] = sx((c.g[S4][0] as u32).wrapping_add(0x118));
                    call_ptr(c, 0x00256188, 0x002283ac)?;
                    c.g[A0][0] = 0x480000;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x5778));
                    c.g[A2][0] = 0x64;
                    c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xe4));
                    c.g[RA][0] = sx(0x002283c8);
                    c.g[S3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xb0));
                    call_ptr(c, 0x003ded50, 0x002283c8)?;
                    c.g[S5][0] = sx((c.g[S4][0] as u32).wrapping_add(0xa8));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x728));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0x64;
                    c.g[RA][0] = sx(0x002283e0);
                    c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0xe8));
                    call_ptr(c, 0x003ded50, 0x002283e0)?;
                    c.g[FP][0] = sx((c.g[S4][0] as u32).wrapping_add(0x88));
                    c.g[V1][0] = 0x440000;
                    c.g[S7][0] = 0x530000;
                    c.g[S2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2100));
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0xec));
                    c.g[S1][0] = 0xa;
                    pc = 0x002283f8;
                    continue;
                }
                0x002283f8 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A3][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0022840c);
                    c.g[A2][0] = 0x64;
                    call_ptr(c, 0x003ded50, 0x0022840c)?;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[S1][0] as i64) >= 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002283f8) {
                            return Ok(());
                        }
                        pc = 0x002283f8;
                        continue;
                    }
                    pc = 0x0022841c;
                    continue;
                }
                0x0022841c => {
                    c.cycles += 29;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x724));
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00228430);
                    c.g[A2][0] = 0x64;
                    call_ptr(c, 0x003ded50, 0x00228430)?;
                    c.g[S2][0] = c.g[S5][0];
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5730));
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0xa50;
                    c.g[RA][0] = sx(0x00228450);
                    c.g[S5][0] = 0x1;
                    call_ptr(c, 0x00317d70, 0x00228450)?;
                    c.g[RA][0] = sx(0x00228458);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00277f20, 0x00228458)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00228464);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x84c), c.g[V0][0]);
                    call_ptr(c, 0x00278210, 0x00228464)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x00228474);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5720));
                    Callee {
                        addr: 0x00226b60,
                        f: ee::s05::InputMap_LoadFromFile,
                    }
                    .call(c, 0x00228474)?;
                    c.g[A1][0] = 0x480000;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0xb8), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5708));
                    c.g[RA][0] = sx(0x00228488);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00226b60,
                        f: ee::s05::InputMap_LoadFromFile,
                    }
                    .call(c, 0x00228488)?;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0xbc), c.g[V0][0]);
                    pc = 0x00228490;
                    continue;
                }
                0x00228490 => {
                    c.cycles += 19;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = 0x8;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x29d0));
                    c.g[RA][0] = sx(0x002284ac);
                    c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x1));
                    call_ptr(c, 0x00317d70, 0x002284ac)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[S1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xb8));
                    c.g[RA][0] = sx(0x002284c0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00244400, 0x002284c0)?;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002284d0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00244408, 0x002284d0)?;
                    c.sw(c.g[S3][0] as u32, c.g[S0][0]);
                    let t = (c.g[S5][0] as i64) >= 0;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00228490) {
                            return Ok(());
                        }
                        pc = 0x00228490;
                        continue;
                    }
                    pc = 0x002284dc;
                    continue;
                }
                0x002284dc => {
                    c.cycles += 11;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x44;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x56f0));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x002284f4);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x002284f4)?;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[A1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = 0x3;
                    pc = 0x00228508;
                    continue;
                }
                0x00228508 => {
                    c.cycles += 7;
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), 0u64);
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                    let t = c.g[A0][0] != c.g[A1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xc));
                    if t {
                        if back_edge_unwinds(c, 0x00228508) {
                            return Ok(());
                        }
                        pc = 0x00228508;
                        continue;
                    }
                    pc = 0x00228524;
                    continue;
                }
                0x00228524 => {
                    c.cycles += 78;
                    c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = 0x4a0000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x29d8));
                    c.sb((c.g[V0][0] as u32).wrapping_add(0x34), 0u64);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x38), 0u64);
                    c.g[S0][0] = 0x480000;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x3c), 0u64);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x56d8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x40), 0u64);
                    c.g[RA][0] = sx(0x00228550);
                    c.g[S1][0] = 0x480000;
                    call_ptr(c, 0x00317670, 0x00228550)?;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x56c0));
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x88));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A3][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00228568);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x003984b0, 0x00228568)?;
                    c.g[S2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x5610));
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x00228578);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x29e0));
                    call_ptr(c, 0x00317670, 0x00228578)?;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x88));
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0022858c);
                    c.g[A3][0] = c.g[V0][0];
                    call_ptr(c, 0x003984b0, 0x0022858c)?;
                    c.g[RA][0] = sx(0x00228594);
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x88));
                    call_ptr(c, 0x00398568, 0x00228594)?;
                    c.g[RA][0] = sx(0x0022859c);
                    call_ptr(c, 0x0014dc80, 0x0022859c)?;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                    c.g[RA][0] = sx(0x002285a8);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00228c08,
                        f: ee::s05::SSXApp_ApplyDisplayOptions,
                    }
                    .call(c, 0x002285a8)?;
                    c.g[RA][0] = sx(0x002285b0);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00228a78,
                        f: ee::s05::SSXApp_LoadLocale,
                    }
                    .call(c, 0x002285b0)?;
                    c.g[RA][0] = sx(0x002285b8);
                    call_ptr(c, 0x00311870, 0x002285b8)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x56a8));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002285d0);
                    c.g[A0][0] = 0x1848;
                    call_ptr(c, 0x00317d70, 0x002285d0)?;
                    c.g[RA][0] = sx(0x002285d8);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00314d98, 0x002285d8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x002285e4);
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x94), c.g[V0][0]);
                    call_ptr(c, 0x00314dd8, 0x002285e4)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5698));
                    c.g[RA][0] = sx(0x002285fc);
                    c.g[A0][0] = 0x3fc;
                    call_ptr(c, 0x00317d70, 0x002285fc)?;
                    c.g[RA][0] = sx(0x00228604);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00311048, 0x00228604)?;
                    c.g[RA][0] = sx(0x0022860c);
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x90), c.g[V0][0]);
                    call_ptr(c, 0x0014dc80, 0x0022860c)?;
                    c.g[A1][0] = 0x4;
                    c.g[RA][0] = sx(0x00228618);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x00228618)?;
                    c.g[RA][0] = sx(0x00228620);
                    call_ptr(c, 0x0028b180, 0x00228620)?;
                    c.g[A1][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x5610));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 12);
                    c.g[RA][0] = sx(0x00228634);
                    c.g[A1][0] = c.g[A1][0] & 0x3;
                    call_ptr(c, 0x00289d08, 0x00228634)?;
                    c.g[RA][0] = sx(0x0022863c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00284bb0, 0x0022863c)?;
                    c.g[RA][0] = sx(0x00228644);
                    call_ptr(c, 0x0031a6b8, 0x00228644)?;
                    c.g[RA][0] = sx(0x0022864c);
                    call_ptr(c, 0x0028b180, 0x0022864c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V0][0] = c.g[S2][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.g[SP][0];
                    if t {
                        pc = 0x002286b4;
                        continue;
                    }
                    pc = 0x0022865c;
                    continue;
                }
                0x0022865c => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x280));
                    pc = 0x00228660;
                    continue;
                }
                0x00228660 => {
                    c.cycles += 19;
                    c.ldl(5, (c.g[S2][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[S2][0] as u32);
                    c.ldl(6, (c.g[S2][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[S2][0] as u32).wrapping_add(0x8));
                    c.ldl(7, (c.g[S2][0] as u32).wrapping_add(0x17));
                    c.ldr(7, (c.g[S2][0] as u32).wrapping_add(0x10));
                    c.ldl(8, (c.g[S2][0] as u32).wrapping_add(0x1f));
                    c.ldr(8, (c.g[S2][0] as u32).wrapping_add(0x18));
                    c.sdl(5, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[V1][0] as u32);
                    c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x20));
                    let t = c.g[S2][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x00228660) {
                            return Ok(());
                        }
                        pc = 0x00228660;
                        continue;
                    }
                    pc = 0x002286ac;
                    continue;
                }
                0x002286ac => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x002286e4;
                        continue;
                    }
                    pc = 0x002286b4;
                    continue;
                }
                0x002286b4 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x280));
                    pc = 0x002286b8;
                    continue;
                }
                0x002286b8 => {
                    c.cycles += 11;
                    c.g[T1][0] = c.ld(c.g[S2][0] as u32);
                    c.g[A1][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[V1][0] as u32, c.g[T1][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[A3][0]);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x20));
                    let t = c.g[S2][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x002286b8) {
                            return Ok(());
                        }
                        pc = 0x002286b8;
                        continue;
                    }
                    pc = 0x002286e4;
                    continue;
                }
                0x002286e4 => {
                    c.cycles += 14;
                    c.ldl(8, (c.g[S2][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[S2][0] as u32);
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(8, c.g[V1][0] as u32);
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[RA][0] = sx(0x00228700);
                    c.g[A1][0] = c.g[A1][0] & 0xf;
                    call_ptr(c, 0x00287410, 0x00228700)?;
                    c.g[RA][0] = sx(0x00228708);
                    call_ptr(c, 0x0028b180, 0x00228708)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.g[SP][0];
                    if t {
                        pc = 0x00228774;
                        continue;
                    }
                    pc = 0x0022871c;
                    continue;
                }
                0x0022871c => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                    pc = 0x00228720;
                    continue;
                }
                0x00228720 => {
                    c.cycles += 19;
                    c.ldl(6, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(6, c.g[A1][0] as u32);
                    c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x17));
                    c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x1f));
                    c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(6, c.g[V1][0] as u32);
                    c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.sdr(9, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x00228720) {
                            return Ok(());
                        }
                        pc = 0x00228720;
                        continue;
                    }
                    pc = 0x0022876c;
                    continue;
                }
                0x0022876c => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x002287a4;
                        continue;
                    }
                    pc = 0x00228774;
                    continue;
                }
                0x00228774 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                    pc = 0x00228778;
                    continue;
                }
                0x00228778 => {
                    c.cycles += 11;
                    c.g[A2][0] = c.ld(c.g[A1][0] as u32);
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[V1][0] as u32, c.g[A2][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T0][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x00228778) {
                            return Ok(());
                        }
                        pc = 0x00228778;
                        continue;
                    }
                    pc = 0x002287a4;
                    continue;
                }
                0x002287a4 => {
                    c.cycles += 15;
                    c.ldl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[A1][0] as u32);
                    c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[V1][0] as u32);
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 8);
                    c.g[RA][0] = sx(0x002287c4);
                    c.g[A1][0] = c.g[A1][0] & 0xf;
                    call_ptr(c, 0x00287488, 0x002287c4)?;
                    c.g[RA][0] = sx(0x002287cc);
                    call_ptr(c, 0x0028b180, 0x002287cc)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.g[SP][0];
                    if t {
                        pc = 0x00228838;
                        continue;
                    }
                    pc = 0x002287e0;
                    continue;
                }
                0x002287e0 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                    pc = 0x002287e4;
                    continue;
                }
                0x002287e4 => {
                    c.cycles += 19;
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(9, c.g[A1][0] as u32);
                    c.ldl(6, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x17));
                    c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x1f));
                    c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(9, c.g[V1][0] as u32);
                    c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x002287e4) {
                            return Ok(());
                        }
                        pc = 0x002287e4;
                        continue;
                    }
                    pc = 0x00228830;
                    continue;
                }
                0x00228830 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00228868;
                        continue;
                    }
                    pc = 0x00228838;
                    continue;
                }
                0x00228838 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                    pc = 0x0022883c;
                    continue;
                }
                0x0022883c => {
                    c.cycles += 11;
                    c.g[T1][0] = c.ld(c.g[A1][0] as u32);
                    c.g[A2][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[V1][0] as u32, c.g[T1][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x0022883c) {
                            return Ok(());
                        }
                        pc = 0x0022883c;
                        continue;
                    }
                    pc = 0x00228868;
                    continue;
                }
                0x00228868 => {
                    c.cycles += 14;
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(9, c.g[A1][0] as u32);
                    c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(9, c.g[V1][0] as u32);
                    c.g[A1][0] = c.lbu(c.g[SP][0] as u32);
                    c.g[RA][0] = sx(0x00228884);
                    c.g[A1][0] = c.g[A1][0] >> 4;
                    call_ptr(c, 0x00287520, 0x00228884)?;
                    c.g[RA][0] = sx(0x0022888c);
                    call_ptr(c, 0x0028b180, 0x0022888c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.g[SP][0];
                    if t {
                        pc = 0x002288f8;
                        continue;
                    }
                    pc = 0x002288a0;
                    continue;
                }
                0x002288a0 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                    pc = 0x002288a4;
                    continue;
                }
                0x002288a4 => {
                    c.cycles += 19;
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[A1][0] as u32);
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.ldl(6, (c.g[A1][0] as u32).wrapping_add(0x17));
                    c.ldr(6, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x1f));
                    c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(8, c.g[V1][0] as u32);
                    c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(9, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.sdr(6, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x002288a4) {
                            return Ok(());
                        }
                        pc = 0x002288a4;
                        continue;
                    }
                    pc = 0x002288f0;
                    continue;
                }
                0x002288f0 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00228928;
                        continue;
                    }
                    pc = 0x002288f8;
                    continue;
                }
                0x002288f8 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                    pc = 0x002288fc;
                    continue;
                }
                0x002288fc => {
                    c.cycles += 11;
                    c.g[T0][0] = c.ld(c.g[A1][0] as u32);
                    c.g[T1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[V1][0] as u32, c.g[T0][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[T1][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[A3][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x002288fc) {
                            return Ok(());
                        }
                        pc = 0x002288fc;
                        continue;
                    }
                    pc = 0x00228928;
                    continue;
                }
                0x00228928 => {
                    c.cycles += 14;
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[A1][0] as u32);
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(8, c.g[V1][0] as u32);
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 17) as u32);
                    c.g[RA][0] = sx(0x00228948);
                    c.g[A1][0] = c.g[A1][0] & 0x1;
                    call_ptr(c, 0x00287558, 0x00228948)?;
                    c.g[RA][0] = sx(0x00228950);
                    c.g[S2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x5610));
                    call_ptr(c, 0x0028b180, 0x00228950)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V0][0] = c.g[S2][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.g[SP][0];
                    if t {
                        pc = 0x002289b8;
                        continue;
                    }
                    pc = 0x00228960;
                    continue;
                }
                0x00228960 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x280));
                    pc = 0x00228964;
                    continue;
                }
                0x00228964 => {
                    c.cycles += 19;
                    c.ldl(7, (c.g[S2][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[S2][0] as u32);
                    c.ldl(8, (c.g[S2][0] as u32).wrapping_add(0xf));
                    c.ldr(8, (c.g[S2][0] as u32).wrapping_add(0x8));
                    c.ldl(9, (c.g[S2][0] as u32).wrapping_add(0x17));
                    c.ldr(9, (c.g[S2][0] as u32).wrapping_add(0x10));
                    c.ldl(5, (c.g[S2][0] as u32).wrapping_add(0x1f));
                    c.ldr(5, (c.g[S2][0] as u32).wrapping_add(0x18));
                    c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[V1][0] as u32);
                    c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.sdr(9, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sdl(5, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.sdr(5, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x20));
                    let t = c.g[S2][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x00228964) {
                            return Ok(());
                        }
                        pc = 0x00228964;
                        continue;
                    }
                    pc = 0x002289b0;
                    continue;
                }
                0x002289b0 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x002289e8;
                        continue;
                    }
                    pc = 0x002289b8;
                    continue;
                }
                0x002289b8 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x280));
                    pc = 0x002289bc;
                    continue;
                }
                0x002289bc => {
                    c.cycles += 11;
                    c.g[A2][0] = c.ld(c.g[S2][0] as u32);
                    c.g[A3][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[T0][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[T1][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[V1][0] as u32, c.g[A2][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T0][0]);
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x20));
                    let t = c.g[S2][0] != c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x002289bc) {
                            return Ok(());
                        }
                        pc = 0x002289bc;
                        continue;
                    }
                    pc = 0x002289e8;
                    continue;
                }
                0x002289e8 => {
                    c.cycles += 15;
                    c.ldl(2, (c.g[S2][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[S2][0] as u32);
                    c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[V1][0] as u32);
                    c.g[A1][0] = c.lh((c.g[SP][0] as u32).wrapping_add(0x2));
                    c.g[RA][0] = sx(0x00228a04);
                    c.g[A1][0] = c.g[A1][0] & 0x1;
                    call_ptr(c, 0x002875d0, 0x00228a04)?;
                    c.g[RA][0] = sx(0x00228a0c);
                    call_ptr(c, 0x002b4b08, 0x00228a0c)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xcc));
                    c.g[RA][0] = sx(0x00228a1c);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x29e8));
                    call_ptr(c, 0x004165a8, 0x00228a1c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
                    if t {
                        pc = 0x00228a48;
                        continue;
                    }
                    pc = 0x00228a24;
                    continue;
                }
                0x00228a24 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x00228a2c);
                    call_ptr(c, 0x0014dc80, 0x00228a2c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00228a38);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00228a38)?;
                    c.g[A0][0] = sx((c.g[GP][0] as u32).wrapping_add(0x1bc8));
                    c.g[RA][0] = sx(0x00228a44);
                    c.g[A1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xcc));
                    call_ptr(c, 0x003184e8, 0x00228a44)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
                    pc = 0x00228a48;
                    continue;
                }
                0x00228a48 => {
                    c.cycles += 11;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x310));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x300));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x2f0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x2e0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x2d0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x2c0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x2b0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x2a0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x290));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x330));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002282d0, 0x00228a74);
                    return Ok(());
                }
            }
        }
    });
}

pub(crate) fn ssxapp_boot_load_body(c: &mut Cpu) -> Flow {
    ssx3_ee_rt::prof::enter(c, 0x0022_82d0);
    c.cycles += 19;
    let frame = Frame::open(c, 0x330);
    frame.save(c, 20, 0x2e0);
    frame.save(c, 16, 0x320);
    frame.save(c, 17, 0x310);
    frame.save(c, 18, 0x300);
    frame.save(c, 19, 0x2f0);
    frame.save(c, 21, 0x2d0);
    frame.save(c, 22, 0x2c0);
    frame.save(c, 23, 0x2b0);
    frame.save(c, 30, 0x2a0);
    frame.save_ra(c, 0x290);

    // initOnline(): net modules.
    c.g[S4][0] = c.g[A0][0];
    Callee {
        addr: 0x0022_8ee0,
        f: ee::s05::f_00228ee0,
    }
    .call(c, 0x0022_8304)?;

    // The four audio big files (music, music2, audio, speech).
    boot_big_if_exists(c, 0, 0x57d8, 0xd8, 0x0022_8314, 0x0022_832c)?;
    boot_big_if_exists(c, 6, 0x57c0, 0xdc, 0x0022_833c, 0x0022_8354)?;
    boot_big_if_exists(c, 6, 0x57a8, 0xd4, 0x0022_8364, 0x0022_837c)?;
    boot_big_if_exists(c, 6, 0x5790, 0xe0, 0x0022_838c, 0x0022_83a4)?;

    // func_00256188(); scdat.big; D_004A29C8 (mdlps2.big).
    c.cycles += 21;
    c.g[RA][0] = sx(0x0022_83ac);
    c.g[S6][0] = sx(boot_self(c).wrapping_add(BOOT_SELF_BIG_RWRD));
    call_ptr(c, 0x0025_6188, 0x0022_83ac)?;
    c.g[A0][0] = BOOT_HI_DATA as u64;
    c.g[A1][0] = 0;
    c.g[A0][0] = sx(BOOT_HI_DATA.wrapping_sub(0x5778));
    c.g[A2][0] = 0x64;
    c.g[A3][0] = sx(boot_self(c).wrapping_add(0xe4));
    c.g[S3][0] = sx(boot_self(c).wrapping_add(BOOT_SELF_PLAYERS));
    call_ptr(c, 0x003d_ed50, 0x0022_83c8)?;
    c.g[S5][0] = sx(boot_self(c).wrapping_add(BOOT_SELF_PADS));
    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x728));
    c.g[A1][0] = 0;
    c.g[A2][0] = 0x64;
    c.g[A3][0] = sx(boot_self(c).wrapping_add(0xe8));
    call_ptr(c, 0x003d_ed50, 0x0022_83e0)?;

    // The 11 character textures (D_00442100[i] into fEC[i]).
    c.g[FP][0] = sx(boot_self(c).wrapping_add(BOOT_SELF_FONTS));
    c.g[V1][0] = BOOT_HI_TEX as u64;
    c.g[S7][0] = BOOT_HI_BEOPT as u64;
    c.g[S2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2100));
    c.g[S0][0] = sx(boot_self(c).wrapping_add(BOOT_SELF_BIG_TEX));
    c.g[S1][0] = 0xa;
    loop {
        c.cycles += 9;
        c.g[A0][0] = c.lw(c.g[S2][0] as u32);
        c.g[A3][0] = c.g[S0][0];
        c.g[A1][0] = 0;
        c.g[A2][0] = 0x64;
        call_ptr(c, 0x003d_ed50, 0x0022_840c)?;
        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(4));
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(1));
        let more = (c.g[S1][0] as i64) >= 0;
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(4));
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0022_83f8);
            }
            continue;
        }
        break;
    }

    // rwrdps2.big (D_004A29CC into f118).
    c.cycles += 29;
    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x724));
    c.g[A1][0] = 0;
    c.g[A3][0] = c.g[S6][0];
    c.g[A2][0] = 0x64;
    call_ptr(c, 0x003d_ed50, 0x0022_8430)?;

    // ScriptEngine: alloc, construct, InitOnce.
    c.g[S2][0] = c.g[S5][0];
    c.g[A1][0] = sx(BOOT_HI_DATA.wrapping_sub(0x5730));
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    c.g[A0][0] = 0xa50;
    c.g[S5][0] = 0x1;
    call_ptr(c, 0x0031_7d70, 0x0022_8450)?; // cMemMan_alloc
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0027_7f20, 0x0022_8458)?; // cSSXScriptEngine ctor
    c.g[A0][0] = c.g[V0][0];
    c.sw((c.g[GP][0] as u32).wrapping_sub(0x84c), c.g[V0][0]); // ScriptEngine = sm
    call_ptr(c, 0x0027_8210, 0x0022_8464)?; // cSSXScriptEngine_InitOnce

    // input.map and input2.map into the two input maps.
    c.g[A1][0] = BOOT_HI_DATA as u64;
    c.g[A0][0] = c.g[S4][0];
    c.g[A1][0] = sx(BOOT_HI_DATA.wrapping_sub(0x5720));
    Callee {
        addr: 0x0022_6b60,
        f: ee::s05::f_00226b60,
    }
    .call(c, 0x0022_8474)?; // cSSXApp_loadInputMap
    c.g[A1][0] = BOOT_HI_DATA as u64;
    c.sw(boot_self(c).wrapping_add(BOOT_SELF_INPUT_MAPS), c.g[V0][0]);
    c.g[A1][0] = sx(BOOT_HI_DATA.wrapping_sub(0x5708));
    c.g[A0][0] = c.g[S4][0];
    Callee {
        addr: 0x0022_6b60,
        f: ee::s05::f_00226b60,
    }
    .call(c, 0x0022_8488)?;
    c.sw(
        boot_self(c).wrapping_add(BOOT_SELF_INPUT_MAPS + 4),
        c.g[V0][0],
    );

    // Two cInputs (setPad, setMap) on fB0[j], j = 0, 1.
    loop {
        c.cycles += 19;
        c.g[V0][0] = BOOT_HI_STR2 as u64;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[A0][0] = 0x8;
        c.g[A1][0] = sx(BOOT_HI_STR2.wrapping_add(0x29d0));
        c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_sub(1));
        call_ptr(c, 0x0031_7d70, 0x0022_84ac)?; // cMemMan_alloc (str_Input)
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = c.lw(c.g[S2][0] as u32);
        c.g[S1][0] = c.lw(boot_self(c).wrapping_add(BOOT_SELF_INPUT_MAPS));
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0024_4400, 0x0022_84c0)?; // cInput_setPad
        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(4));
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0024_4408, 0x0022_84d0)?; // cInput_setMap
        c.sw(c.g[S3][0] as u32, c.g[S0][0]);
        let more = (c.g[S5][0] as i64) >= 0;
        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(4));
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0022_8490);
            }
            continue;
        }
        break;
    }

    // Font interface: alloc 0x44, zero the four entries and the counters.
    c.cycles += 11;
    c.g[A1][0] = BOOT_HI_DATA as u64;
    c.g[A0][0] = 0x44;
    c.g[A1][0] = sx(BOOT_HI_DATA.wrapping_sub(0x56f0));
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, 0x0031_7d70, 0x0022_84f4)?; // cMemMan_alloc (cUIFontInterface)
    c.sw(c.g[V0][0] as u32, 0);
    c.g[A1][0] = u64::MAX;
    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(4));
    c.g[A0][0] = 0x3;
    loop {
        c.cycles += 7;
        c.sw(c.g[V1][0] as u32, 0);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
        c.sw((c.g[V1][0] as u32).wrapping_add(4), 0);
        c.sw((c.g[V1][0] as u32).wrapping_add(8), 0);
        let more = c.g[A0][0] != c.g[A1][0];
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xc));
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0022_8508);
            }
            continue;
        }
        break;
    }

    // Font interface fields, then the two font entries.
    c.cycles += 78;
    c.sw(c.g[FP][0] as u32, c.g[V0][0]); // self->fonts = new interface
    c.g[A0][0] = sx(BOOT_HI_STR2.wrapping_add(0x29d8));
    c.sb((c.g[V0][0] as u32).wrapping_add(0x34), 0);
    c.sw((c.g[V0][0] as u32).wrapping_add(0x38), 0);
    c.g[S0][0] = BOOT_HI_DATA as u64;
    c.sw((c.g[V0][0] as u32).wrapping_add(0x3c), 0);
    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x56d8));
    c.sw((c.g[V0][0] as u32).wrapping_add(0x40), 0);
    c.g[S1][0] = BOOT_HI_DATA as u64;
    call_ptr(c, 0x0031_7670, 0x0022_8550)?; // name the interface (str_cUIFontInterface)
    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x56c0));
    c.g[A0][0] = c.lw(boot_self(c).wrapping_add(BOOT_SELF_FONTS));
    c.g[A2][0] = c.g[S0][0];
    c.g[A3][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    call_ptr(c, 0x0039_84b0, 0x0022_8568)?; // cUIFontInterface_addFontEntry(fefont)
    c.g[S2][0] = sx((c.g[S7][0] as u32).wrapping_add(BOOT_BEOPT_OFF));
    c.g[A0][0] = sx(BOOT_HI_STR2.wrapping_add(0x29e0));
    call_ptr(c, 0x0031_7670, 0x0022_8578)?;
    c.g[A0][0] = c.lw(boot_self(c).wrapping_add(BOOT_SELF_FONTS));
    c.g[A1][0] = 1;
    c.g[A2][0] = c.g[S1][0];
    c.g[A3][0] = c.g[V0][0];
    call_ptr(c, 0x0039_84b0, 0x0022_858c)?; // cUIFontInterface_addFontEntry(hudfont)
    c.g[A0][0] = c.lw(boot_self(c).wrapping_add(BOOT_SELF_FONTS));
    call_ptr(c, 0x0039_8568, 0x0022_8594)?; // cUIFontInterface_loadFonts
    call_ptr(c, 0x0014_dc80, 0x0022_859c)?; // cBE_getBE
    c.sw(boot_self(c).wrapping_add(BOOT_SELF_BE), c.g[V0][0]);

    // BE options, the locale, the animation data.
    c.g[A0][0] = c.g[S4][0];
    Callee {
        addr: 0x0022_8c08,
        f: ee::s05::f_00228c08,
    }
    .call(c, 0x0022_85a8)?; // SSXApp_ApplyDisplayOptions
    c.g[A0][0] = c.g[S4][0];
    Callee {
        addr: 0x0022_8a78,
        f: ee::s05::f_00228a78,
    }
    .call(c, 0x0022_85b0)?; // SSXApp_LoadLocale
    call_ptr(c, 0x0031_1870, 0x0022_85b8)?; // cRiderAnimBase_initAIAnimEventMap
    c.g[A1][0] = BOOT_HI_DATA as u64;
    c.g[A2][0] = 0;
    c.g[A1][0] = sx(BOOT_HI_DATA.wrapping_sub(0x56a8));
    c.g[A3][0] = 0;
    c.g[A0][0] = 0x1848;
    call_ptr(c, 0x0031_7d70, 0x0022_85d0)?; // cMemMan_alloc (GameAnimMap)
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0031_4d98, 0x0022_85d8)?; // cGameAnimMap ctor
    c.g[A0][0] = c.g[V0][0];
    c.sw(boot_self(c).wrapping_add(BOOT_SELF_ANIM_MAP), c.g[V0][0]);
    call_ptr(c, 0x0031_4dd8, 0x0022_85e4)?; // cGameAnimMap_initMap
    c.g[A1][0] = BOOT_HI_DATA as u64;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    c.g[A1][0] = sx(BOOT_HI_DATA.wrapping_sub(0x5698));
    c.g[A0][0] = 0x3fc;
    call_ptr(c, 0x0031_7d70, 0x0022_85fc)?; // cMemMan_alloc (AnimDataBase)
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0031_1048, 0x0022_8604)?; // cAnimDataBase ctor
    c.sw(boot_self(c).wrapping_add(BOOT_SELF_ANIM_DB), c.g[V0][0]);
    call_ptr(c, 0x0014_dc80, 0x0022_860c)?; // cBE_getBE
    c.g[A1][0] = 4;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0014_dd58, 0x0022_8618)?; // cBE_getInterface(be, 4)

    // Audio: SSXAUDIO_Init with the saved output mode, then the volumes.
    call_ptr(c, 0x0028_b180, 0x0022_8620)?; // cAudioInterface_bxAudio
    c.g[A1][0] = c.lw((c.g[S7][0] as u32).wrapping_add(BOOT_BEOPT_OFF));
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 12);
    c.g[A1][0] = c.g[A1][0] & 0x3;
    call_ptr(c, 0x0028_9d08, 0x0022_8634)?; // cSSXAudio_BEAudioModeToAudioMode
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0028_4bb0, 0x0022_863c)?; // SSXAUDIO_Init
    call_ptr(c, 0x0031_a6b8, 0x0022_8644)?; // func_0031A6B8
    call_ptr(c, 0x0028_b180, 0x0022_864c)?; // cAudioInterface_bxAudio
    c.g[A0][0] = c.g[V0][0];

    // Cfg_82D0().sfxVol: copy A, its tail, then func_00287410.
    boot_cfg_copy(
        c,
        18,
        [5, 6, 7, 8],
        [9, 5, 6, 7],
        (0x0022_8660, 0x0022_86b8),
    );
    c.cycles += 14;
    boot_cfg_tail(c, 18, 8);
    c.g[A1][0] = c.lw(sp(c)) & 0xf;
    call_ptr(c, 0x0028_7410, 0x0022_8700)?; // func_00287410 (sfxVol)

    // Cfg_82D0().speechVol: copy B, its tail, then cSSXAudio_SetSFXVolume.
    call_ptr(c, 0x0028_b180, 0x0022_8708)?; // cAudioInterface_bxAudio
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = sx(BOOT_HI_BEOPT.wrapping_add(BOOT_BEOPT_OFF));
    boot_cfg_copy(c, 5, [6, 7, 8, 9], [6, 7, 8, 9], (0x0022_8720, 0x0022_8778));
    c.cycles += 15;
    boot_cfg_tail(c, 5, 2);
    c.g[A1][0] = sx((c.lw(sp(c)) as u32) >> 8);
    c.g[A1][0] = c.g[A1][0] & 0xf;
    call_ptr(c, 0x0028_7488, 0x0022_87c4)?; // cSSXAudio_SetSFXVolume (speechVol)

    // Cfg_82D0().musicVol: copy C, its tail, then func_00287520.
    call_ptr(c, 0x0028_b180, 0x0022_87cc)?; // cAudioInterface_bxAudio
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = sx(BOOT_HI_BEOPT.wrapping_add(BOOT_BEOPT_OFF));
    boot_cfg_copy(c, 5, [9, 6, 7, 8], [9, 6, 7, 8], (0x0022_87e4, 0x0022_883c));
    c.cycles += 14;
    boot_cfg_tail(c, 5, 9);
    c.g[A1][0] = c.lbu(sp(c)) >> 4;
    call_ptr(c, 0x0028_7520, 0x0022_8884)?; // func_00287520 (musicVol)

    // Cfg_82D0().iUseDJSpeech: copy D, its tail, then cSSXAudio_SetDJSpeech.
    call_ptr(c, 0x0028_b180, 0x0022_888c)?; // cAudioInterface_bxAudio
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = sx(BOOT_HI_BEOPT.wrapping_add(BOOT_BEOPT_OFF));
    boot_cfg_copy(c, 5, [8, 9, 6, 7], [8, 9, 6, 7], (0x0022_88a4, 0x0022_88fc));
    c.cycles += 14;
    boot_cfg_tail(c, 5, 8);
    c.g[A1][0] = sx(((c.lw(sp(c)) as u32) as i32 >> 17) as u32);
    c.g[A1][0] = c.g[A1][0] & 0x1;
    call_ptr(c, 0x0028_7558, 0x0022_8948)?; // cSSXAudio_SetDJSpeech

    // Cfg_82D0().iUseArcadeSFX: copy E, its tail, then cSSXAudio_SetArcadeSFX.
    c.g[S2][0] = sx(BOOT_HI_BEOPT.wrapping_add(BOOT_BEOPT_OFF));
    call_ptr(c, 0x0028_b180, 0x0022_8950)?; // cAudioInterface_bxAudio
    c.g[A0][0] = c.g[V0][0];
    boot_cfg_copy(
        c,
        18,
        [7, 8, 9, 5],
        [6, 7, 8, 9],
        (0x0022_8964, 0x0022_89bc),
    );
    c.cycles += 15;
    boot_cfg_tail(c, 18, 2);
    c.g[A1][0] = c.lh(sp(c).wrapping_add(0x2));
    c.g[A1][0] = c.g[A1][0] & 0x1;
    call_ptr(c, 0x0028_75d0, 0x0022_8a04)?; // cSSXAudio_SetArcadeSFX

    // WORLDTRIGGERMANAGER_Init, then the command-line track.
    call_ptr(c, 0x002b_4b08, 0x0022_8a0c)?; // WORLDTRIGGERMANAGER_Init
    c.g[A1][0] = BOOT_HI_STR2 as u64;
    c.g[A0][0] = c.lw(boot_self(c).wrapping_add(BOOT_SELF_CMDLINE_TRACK));
    c.g[A1][0] = sx(BOOT_HI_STR2.wrapping_add(0x29e8));
    call_ptr(c, 0x0041_65a8, 0x0022_8a1c)?; // strcmp(fCC, D_004A29E8)
    let same = c.g[V0][0] == 0;
    frame.restore(c, 16, 0x320);
    if !same {
        c.cycles += 9;
        call_ptr(c, 0x0014_dc80, 0x0022_8a2c)?; // cBE_getBE
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x0014_dd58, 0x0022_8a38)?; // cBE_getInterface(be, 0)
        c.g[A0][0] = sx((c.g[GP][0] as u32).wrapping_add(0x1bc8));
        c.g[A1][0] = c.lw(boot_self(c).wrapping_add(BOOT_SELF_CMDLINE_TRACK));
        call_ptr(c, 0x0031_84e8, 0x0022_8a44)?; // cBXString_operator=
        frame.restore(c, 16, 0x320);
    }

    // Epilogue.
    c.cycles += 11;
    frame.restore(c, 17, 0x310);
    frame.restore(c, 18, 0x300);
    frame.restore(c, 19, 0x2f0);
    frame.restore(c, 20, 0x2e0);
    frame.restore(c, 21, 0x2d0);
    frame.restore(c, 22, 0x2c0);
    frame.restore(c, 23, 0x2b0);
    frame.restore(c, 30, 0x2a0);
    frame.restore_ra(c, 0x290);
    frame.close(c);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::heap_init_5 as heap_init;

    pub(crate) use crate::game::fe::fepopupmisc::tests::setup;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------
    // World triggers.

    // -------------------------------------------------------------- crowd

    /// The real boot callees (graphics manager creation and init, the boot
    /// shape load from disc) do not finish in the test machine, so this is
    /// ignored and `ssx_app_init` stays out of `OVERRIDES`; run it with
    /// `--ignored` when trying a richer fixture.
    #[test]
    #[ignore]
    fn ssx_app_init_matches() {
        check(ssx3_ee::s05::f_00226900, ssx_app_init, 4, &|c, seed| {
            let _r = setup(c, seed, 0x226900);
            elf_image(c);
            heap_init(c);
            c.g[A0][0] = DATA as u64;
            // No command line arguments.
            c.g[A1][0] = 0;
            c.g[A2][0] = (DATA + 0x800) as u64;
            c.bus.write32(DATA + 0x800, 0);
        });
    }

    // ------------------------------------------- replay / audio jump tables

    // ------------------------------------------------ Nash octree classifiers

    // ---------------------------------------------------- Nash_ClassifyEffect

    // ---------------------------------------------------------------- Crowd.

    use ssx3_ee_rt::Cpu;

    // ------------------------------------------------------------ Nash pass

    // ------------------------------------------------- CrowdMan2d_RenderSprites

    // ---------------------------------------------------- Nash_ClassifyPatches

    use crate::difftest::fakes;

    pub(crate) fn oc429_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    pub(crate) fn oc429_gp(off: i32) -> u32 {
        (GAME_GP as i32 + off) as u32
    }

    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes::fake;
    use crate::difftest::RA as DT_RA;
    use ssx3_ee_rt::funcs::register_functions;
    use ssx3_ee_rt::funcs::FnEntry;

    /// Environment switch of the child process (see the test).
    pub(crate) const OC672_CHILD_ENV: &str = "SSX3_OC672_CHILD";

    /// Stub controls: the BXFILE_exists answer bits (+0), its call counter
    /// (+4), the strcmp answer (+8).
    pub(crate) const OC672_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC672_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC672_TRACK: u32 = DATA + 0x2000;

    /// `BXFILE_exists`: bit n of the control word answers call n.
    pub(crate) fn oc672_stub_exists(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        let n = c.bus.read32(OC672_CTRL + 4);
        c.bus.write32(OC672_CTRL + 4, n + 1);
        fake(c, 0x0031_7f38, ret);
        if c.pc == ret {
            let mask = c.bus.read32(OC672_CTRL);
            c.g[V0][0] = ((mask >> (n & 31)) & 1) as u64;
        }
    }

    /// `strcmp`: 0 (same track) or 1.
    pub(crate) fn oc672_stub_strcmp(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        fake(c, 0x0041_65a8, ret);
        if c.pc == ret {
            c.g[V0][0] = (c.bus.read32(OC672_CTRL + 8) != 0) as u64;
        }
    }

    pub(crate) static OC672_STUBS: [FnEntry; 2] = [
        FnEntry {
            start: 0x0031_7f38,
            end: 0x0031_7f3c,
            f: oc672_stub_exists,
        },
        FnEntry {
            start: 0x0041_65a8,
            end: 0x0041_65ac,
            f: oc672_stub_strcmp,
        },
    ];

    /// A direct callee replaced by a logging fake (child process only).
    pub(crate) fn oc672_fake_net(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        fake(c, 0x0022_8ee0, ra)
    }

    pub(crate) fn oc672_fake_display(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        fake(c, 0x0022_8c08, ra)
    }

    pub(crate) fn oc672_fake_locale(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        fake(c, 0x0022_8a78, ra)
    }

    /// Child process only: a function table with just the two answer stubs,
    /// and fakes in the slots of the directly called ported functions.
    pub(crate) fn oc672_install() {
        if std::env::var_os(OC672_CHILD_ENV).is_none() {
            return;
        }
        register_functions(&OC672_STUBS);
        // SAFETY: the child process runs this one test, single-threaded.
        unsafe {
            ee::s05::OVERRIDE_00228EE0 = oc672_fake_net;
            ee::s05::OVERRIDE_00228C08 = oc672_fake_display;
            ee::s05::OVERRIDE_00228A78 = oc672_fake_locale;
        }
    }

    pub(crate) fn oc672_setup(c: &mut Cpu, seed: u32) {
        oc672_install();
        let mut r = machine(c, seed, 0x22_82d0, 90);
        c.pc = 0x0022_82d0;
        c.g[RA][0] = DT_RA as u64;
        c.g[A0][0] = OC672_SELF as u64;
        // Which of the four big files exist; same or different track.
        c.bus.write32(OC672_CTRL, r.next_u32());
        c.bus.write32(OC672_CTRL + 4, 0);
        c.bus
            .write32(OC672_CTRL + 8, (r.next_u32() & 1) | (seed & 1));
        c.bus
            .write32(OC672_SELF + BOOT_SELF_CMDLINE_TRACK, OC672_TRACK);
        c.bus
            .write32(OC672_SELF + BOOT_SELF_INPUT_MAPS, r.next_u32());
        for off in [0x728u32, 0x724] {
            c.bus.write32(GAME_GP.wrapping_sub(off), r.next_u32());
        }
        // The BE option snapshot (0x288 bytes) with random volumes and modes.
        fill(c, &mut r, BOOT_HI_BEOPT + BOOT_BEOPT_OFF, 0x288 / 4);
    }

    /// `cSSXApp_initload` against the generated body: the one-time game load.
    /// All ~70 callees are logging fakes (the child process's function table
    /// holds only the `BXFILE_exists` and `strcmp` answer stubs; the ported
    /// direct callees get fakes in their slots), so the diff compares every
    /// call's registers, the BE option copies and the unwinds at random call
    /// indices. The option struct sits at a constant aligned address, so the
    /// unaligned ldl/ldr copy paths are unreachable.
    #[test]
    fn ssxapp_boot_load_matches() {
        if std::env::var_os(OC672_CHILD_ENV).is_some() {
            return covered(
                ee::s05::f_002282d0__generated,
                ssxapp_boot_load,
                160,
                &oc672_setup,
            );
        }
        let name = format!(
            "{}::ssxapp_boot_load_matches",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC672_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    use crate::difftest;
    use crate::difftest::fresh;

    /// Gate word of this test's callee fakes and their mailbox (in the machine's own RAM,
    /// outside the random arena).
    pub(crate) const OC1468_CTRL: u32 = DATA + 0x0f_0000;

    pub(crate) const OC1468_MAGIC: u32 = 0x1468_0b00;

    /// The random arena: words that are pointers into it, floats, small integers or zero.
    pub(crate) const OC1468_ARENA: u32 = DATA;

    pub(crate) const OC1468_ARENA_WORDS: u32 = 0x1_0000;

    pub(crate) const OC1468_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC1468_GFX: u32 = DATA + 0x4000;

    pub(crate) const OC1468_TOP: u32 = DATA + 0x6000;

    pub(crate) const OC1468_X: u32 = DATA + 0x6400;

    pub(crate) const OC1468_VIEWS: u32 = DATA + 0x7000;

    pub(crate) const OC1468_HUD: u32 = DATA + 0x7400;

    pub(crate) const OC1468_TARGET: u32 = DATA + 0x7800;

    pub(crate) const OC1468_CAMS: u32 = DATA + 0x8000;

    /// Every callee of `GameModule_Render` with an override slot (all are faked: the real
    /// draw passes run away on random data).
    pub(crate) const OC1468_ADDRS: [u32; 23] = [
        0x0022_e8b8,
        0x0022_e920,
        0x0023_1d60,
        0x0036_a1e8,
        0x0022_c830,
        0x0031_b6c8,
        0x0022_add8,
        0x0023_0640,
        0x0022_9ba8,
        0x0034_4138,
        0x0035_7c50,
        0x0022_c078,
        0x0022_c708,
        0x0022_c790,
        0x0022_c620,
        0x002c_c098,
        0x002c_c350,
        0x0039_7df8,
        0x0030_b4b8,
        0x0027_89c0,
        0x001f_31e0,
        0x0028_5bf8,
        0x002b_5d78,
    ];

    pub(crate) fn oc1468_idx(addr: u32) -> u32 {
        OC1468_ADDRS
            .iter()
            .position(|&a| a == addr)
            .expect("fake address") as u32
    }

    /// The result the fixture forces for callee `addr` (a word in the mailbox).
    pub(crate) fn oc1468_result_word(addr: u32) -> u32 {
        OC1468_CTRL + 0x100 + 4 * oc1468_idx(addr)
    }

    /// A slot fake: logs the call like `fakes::fake_call`, then returns the forced result;
    /// the matrix inverse also writes a random matrix to its output (so the view box grows).
    pub(crate) fn oc1468_slot_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let res = c.bus.read32(oc1468_result_word(addr));
        c.g[V0][0] = res as u64;
        if addr == 0x0031_b6c8 {
            for i in 0..16u32 {
                let h = fakes::mix((a0 as u64) << 8 ^ (i as u64) ^ (n as u64) << 40);
                let f = ((h >> 8) as u32 % 2000) as f32 / 100.0 - 10.0;
                c.bus.write32(a0 + 4 * i, f.to_bits());
            }
        }
    }

    macro_rules! oc1468_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1468_CTRL) != OC1468_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1468_slot_call(c, $addr);
                }
            )*
            fn oc1468_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1468_fakes!(
        (
            oc1468_f_prefetch,
            OC1468_P_PREFETCH,
            ee::s05::OVERRIDE_0022E8B8,
            ee::s05::f_0022e8b8__generated,
            0x0022_e8b8
        ),
        (
            oc1468_f_ready,
            OC1468_P_READY,
            ee::s05::OVERRIDE_0022E920,
            ee::s05::f_0022e920__generated,
            0x0022_e920
        ),
        (
            oc1468_f_231d60,
            OC1468_P_231D60,
            ee::s06::OVERRIDE_00231D60,
            ee::s06::f_00231d60__generated,
            0x0023_1d60
        ),
        (
            oc1468_f_36a1e8,
            OC1468_P_36A1E8,
            ee::s12::OVERRIDE_0036A1E8,
            ee::s12::f_0036a1e8__generated,
            0x0036_a1e8
        ),
        (
            oc1468_f_ui,
            OC1468_P_UI,
            ee::s05::OVERRIDE_0022C830,
            ee::s05::f_0022c830__generated,
            0x0022_c830
        ),
        (
            oc1468_f_invert,
            OC1468_P_INVERT,
            ee::s10::OVERRIDE_0031B6C8,
            ee::s10::f_0031b6c8__generated,
            0x0031_b6c8
        ),
        (
            oc1468_f_gather,
            OC1468_P_GATHER,
            ee::s05::OVERRIDE_0022ADD8,
            ee::s05::f_0022add8__generated,
            0x0022_add8
        ),
        (
            oc1468_f_230640,
            OC1468_P_230640,
            ee::s06::OVERRIDE_00230640,
            ee::s06::f_00230640__generated,
            0x0023_0640
        ),
        (
            oc1468_f_crowd,
            OC1468_P_CROWD,
            ee::s05::OVERRIDE_00229BA8,
            ee::s05::f_00229ba8__generated,
            0x0022_9ba8
        ),
        (
            oc1468_f_344138,
            OC1468_P_344138,
            ee::s11::OVERRIDE_00344138,
            ee::s11::f_00344138__generated,
            0x0034_4138
        ),
        (
            oc1468_f_357c50,
            OC1468_P_357C50,
            ee::s11::OVERRIDE_00357C50,
            ee::s11::f_00357c50__generated,
            0x0035_7c50
        ),
        (
            oc1468_f_models,
            OC1468_P_MODELS,
            ee::s05::OVERRIDE_0022C078,
            ee::s05::f_0022c078__generated,
            0x0022_c078
        ),
        (
            oc1468_f_fog,
            OC1468_P_FOG,
            ee::s05::OVERRIDE_0022C708,
            ee::s05::f_0022c708__generated,
            0x0022_c708
        ),
        (
            oc1468_f_flares,
            OC1468_P_FLARES,
            ee::s05::OVERRIDE_0022C790,
            ee::s05::f_0022c790__generated,
            0x0022_c790
        ),
        (
            oc1468_f_patches,
            OC1468_P_PATCHES,
            ee::s05::OVERRIDE_0022C620,
            ee::s05::f_0022c620__generated,
            0x0022_c620
        ),
        (
            oc1468_f_2cc098,
            OC1468_P_2CC098,
            ee::s09::OVERRIDE_002CC098,
            ee::s09::f_002cc098__generated,
            0x002c_c098
        ),
        (
            oc1468_f_2cc350,
            OC1468_P_2CC350,
            ee::s09::OVERRIDE_002CC350,
            ee::s09::f_002cc350__generated,
            0x002c_c350
        ),
        (
            oc1468_f_397df8,
            OC1468_P_397DF8,
            ee::s13::OVERRIDE_00397DF8,
            ee::s13::f_00397df8__generated,
            0x0039_7df8
        ),
        (
            oc1468_f_30b4b8,
            OC1468_P_30B4B8,
            ee::s10::OVERRIDE_0030B4B8,
            ee::s10::f_0030b4b8__generated,
            0x0030_b4b8
        ),
        (
            oc1468_f_2789c0,
            OC1468_P_2789C0,
            ee::s07::OVERRIDE_002789C0,
            ee::s07::f_002789c0__generated,
            0x0027_89c0
        ),
        (
            oc1468_f_1f31e0,
            OC1468_P_1F31E0,
            ee::s04::OVERRIDE_001F31E0,
            ee::s04::f_001f31e0__generated,
            0x001f_31e0
        ),
        (
            oc1468_f_285bf8,
            OC1468_P_285BF8,
            ee::s07::OVERRIDE_00285BF8,
            ee::s07::f_00285bf8__generated,
            0x0028_5bf8
        ),
        (
            oc1468_f_2b5d78,
            OC1468_P_2B5D78,
            ee::s08::OVERRIDE_002B5D78,
            ee::s08::f_002b5d78__generated,
            0x002b_5d78
        ),
    );

    /// The miss hook (the vtable and function-pointer calls): logs like `fakes::fake_call`;
    /// the fixture's mask word zeroes the result of some of the first 32 calls.
    pub(crate) fn oc1468_miss(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc == ra && n < 32 && c.bus.read32(OC1468_CTRL + 4) >> n & 1 != 0 {
            c.g[V0][0] = 0;
        }
    }

    /// A game object `cGame` with its graphics object, view manager, camera array, HUD and
    /// target, all in a random arena (every pointer chain stays inside it); the seed picks
    /// the view count (0-3), the early exits (not ready, loader not ready, UI-only frame),
    /// the menu branch, the HUD-off branch and the unwinding callee.
    pub(crate) fn oc1468_setup(c: &mut Cpu, seed: u32) {
        oc1468_install_fakes();
        let mut r = fakes::machine(c, seed, 0x1468_0b00, 90);
        c.hooks.miss = oc1468_miss;
        difftest::elf_image(c);
        for i in 0..OC1468_ARENA_WORDS {
            let w = match r.next_u32() % 10 {
                0..=5 => OC1468_ARENA + (r.next_u32() & 0x3_fff0),
                6 | 7 => r.f32(300.0),
                8 => r.next_u32() % 9,
                _ => 0,
            };
            c.bus.write32(OC1468_ARENA + 4 * i, w);
        }
        for a in 0..0x200u32 {
            c.bus.write32(OC1468_CTRL + 4 * a, 0);
        }
        c.bus.write32(OC1468_CTRL, OC1468_MAGIC);
        // Zeroed results of the first calls: sparse, and the first (isReady) only now and then.
        let mut mask = r.next_u32() & r.next_u32() & r.next_u32();
        if seed % 17 != 16 {
            mask &= !1;
        }
        c.bus.write32(OC1468_CTRL + 4, mask);
        c.bus
            .write32(oc1468_result_word(0x0022_e920), seed >> 1 & 1);
        c.bus
            .write32(oc1468_result_word(0x0023_1d60), (seed % 13 == 12) as u32);
        c.bus
            .write32(oc1468_result_word(0x002c_c098), seed >> 3 & 1);
        // Globals: the graphics object, the 004a28a4 object and the three plain globals.
        c.bus.write32(GAME_GP - 0x854, OC1468_GFX);
        c.bus.write32(GAME_GP - 0x84c, OC1468_X);
        c.bus.write32(GAME_GP + 0x1450, seed >> 2 & 1);
        c.bus.write32(GAME_GP + 0x410, OC1468_ARENA + 0x1_2340);
        c.bus.write32(GAME_GP + 0x21e4, OC1468_ARENA + 0x2_3450);
        // 004a28a4 + 0x504: a UI-only frame for some seeds.
        c.bus
            .write32(OC1468_X + 0x504, ((seed / 4) % 3 == 2) as u32);
        // The graphics object: vtable, render-state block, layer indices.
        c.bus.write32(OC1468_GFX + 0x10d8, OC1468_ARENA + 0x2_0000);
        c.bus.write32(OC1468_GFX + 0xe84, OC1468_TOP);
        c.bus.write32(OC1468_GFX + 0x24, r.next_u32() % 4);
        c.bus.write32(OC1468_GFX + 0x44, r.next_u32() % 4);
        // The game object.
        let s = OC1468_SELF;
        c.bus.write32(s + 0x84, OC1468_VIEWS);
        c.bus.write32(s + 0x1c, OC1468_TARGET);
        c.bus.write32(s + 0x24, OC1468_HUD);
        c.bus.write32(s + 0x9c, (seed >> 2 & 1) ^ 1);
        c.bus.write32(OC1468_VIEWS + 0x10, seed % 4);
        // Three cameras at views+4..+0x10 (views+0x10 is the view count: a fourth
        // pointer there made the loop endless).
        for i in 0..3u32 {
            c.bus
                .write32(OC1468_VIEWS + 4 + 4 * i, OC1468_CAMS + 0x80 * i);
            // The camera: fov, near and far clip, then the view matrix at +0x40.
            for k in 0..0x20u32 {
                let f = match k {
                    0 => 0.9f32,
                    1 => 0.5 + (r.next_u32() % 8) as f32,
                    2 => 100.0 + (r.next_u32() % 900) as f32,
                    _ => ((r.next_u32() % 2000) as f32 - 1000.0) / 100.0,
                };
                c.bus.write32(OC1468_CAMS + 0x80 * i + 4 * k, f.to_bits());
            }
        }
        for k in 0..0x10u32 {
            let f = (r.next_u32() % 400) as f32 / 100.0;
            c.bus.write32(OC1468_HUD + 4 * k, f.to_bits());
        }
        c.g[A0][0] = s as u64;
        c.pc = 0x0022_b008;
    }

    /// The seeds reach the early exits, the view loop (0-3 views) and the tail: several
    /// distinct cycle totals, some normal returns and some long runs.
    #[test]
    fn game_module_render_paths() {
        let mut seen = std::collections::BTreeSet::new();
        let (mut returned, mut long) = (0, 0);
        for seed in 0..48 {
            let mut c = fresh();
            oc1468_setup(&mut c, seed);
            let before = c.cycles;
            difftest::run_generated(&mut c, ee::s05::f_0022b008__generated);
            seen.insert(c.cycles - before);
            returned += (c.pc == difftest::RA) as u32;
            long += (c.cycles - before > 1500) as u32;
        }
        assert!(seen.len() >= 8, "paths {seen:?}");
        assert!(returned >= 8, "returned {returned}");
        assert!(long >= 4, "long runs {long}");
    }
}

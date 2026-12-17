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

pub(crate) use crate::game::fe::festaterewards::at_4 as at;

use crate::game::input::inputmap::COMPILE_BINDINGS as IM671_BINDINGS;
use crate::game::input::inputmap::STR_INPUT_MAP as IM671_STR_INPUT_MAP;
pub(crate) use crate::game::movie::movieplayer::p;

pub(crate) use crate::game::render::particle::gp;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    // 0x0022_6900 ssx_app_init (SSXApp_Init) is ported but left out: its
    // callees (graphics manager creation, the boot shape load from disc)
    // cannot be bounded in a differential test.
    (0x0022_9e58, crowdman2d_load_state, "CrowdMan2d_LoadState"),
    (0x0022_add8, nash_gather_visible, "Nash_GatherVisible"),
    (0x0022_9910, crowd_man_2d_init_slot, "CrowdMan2d_InitSlot"),
    (
        0x0022_7bf0,
        ssx_app_parse_command_line,
        "SSXApp_ParseCommandLine",
    ),
    (0x0022_8ee0, ssx_load_net_modules, "ssx_LoadNetModules"),
    (
        0x0022_6b60,
        oc671_input_map_load_from_file,
        "InputMap_LoadFromFile",
    ),
    (0x0022_b008, game_module_render, "GameModule_Render"),
];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {
    use super::{ee, Callee};

    pub const NASH_CULL_NODE: Callee = Callee {
        addr: 0x0022_a830,
        f: ee::s05::Nash_CullNode,
    };

    pub const VU0_UPLOAD_MATRIX_PAIR: Callee = Callee {
        addr: 0x0022_9f30,
        f: ee::s05::Vu0_UploadMatrixPair,
    };

    pub const NASH_EMPTY_HOOK: Callee = Callee {
        addr: 0x0022_9f80,
        f: ee::s05::Nash_EmptyHook,
    };

    pub const NASH_COLLECT_PATCHES: Callee = Callee {
        addr: 0x0022_a698,
        f: ee::s05::Nash_CollectPatches,
    };

    pub const NASH_COLLECT_INSTANCES: Callee = Callee {
        addr: 0x0022_a5a0,
        f: ee::s05::Nash_CollectInstances,
    };

    pub const NASH_COLLECT_EFFECTS: Callee = Callee {
        addr: 0x0022_a770,
        f: ee::s05::Nash_CollectEffects,
    };

    pub const NASH_CLASSIFY_PATCHES: Callee = Callee {
        addr: 0x0022_a408,
        f: ee::s05::Nash_ClassifyPatches,
    };

    pub const NASH_CLASSIFY_INSTANCES: Callee = Callee {
        addr: 0x0022_a368,
        f: ee::s05::Nash_ClassifyInstances,
    };

    pub const NASH_CLASSIFY_EFFECTS: Callee = Callee {
        addr: 0x0022_a4a8,
        f: ee::s05::Nash_ClassifyEffects,
    };

    pub const WORLD_PAINTER_GET_SUN_TEXTURE: Callee = Callee {
        addr: 0x002e_e220,
        f: ee::s09::WorldPainter_GetSunTexture,
    };

    pub const WORLD_PAINTER_GET_SUN_AZIMUTH: Callee = Callee {
        addr: 0x002e_e0b8,
        f: ee::s09::WorldPainter_GetSunAzimuth,
    };

    pub const WORLD_PAINTER_GET_SUN_ELEVATION: Callee = Callee {
        addr: 0x002e_e070,
        f: ee::s09::WorldPainter_GetSunElevation,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {

    /// `OcclusionMan_BuildVisible(man, arg)`.
    pub const OCCLUSION_MAN_BUILD_VISIBLE: u32 = 0x0024_25c0;

    /// `Math_SinCos(angle f12, float* sin, float* cos)`.
    pub const MATH_SIN_COS: u32 = 0x0031_be50;
}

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

/// `void CrowdMan2d_LoadState(CrowdMan2d* self, CrowdState* state)` (0x229e58):
/// clear the crowd, fetch the id table and re-create every live slot.
pub fn crowdman2d_load_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x250);
        frame.save(c, S3, 0x210);
        frame.save(c, S0, 0x240);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S1, 0x230);
        frame.save(c, S2, 0x220);
        frame.save_ra(c, 0x200);
        c.g[S0][0] = c.g[A1][0];
        call_ptr(c, 0x0022_9398, 0x0022_9e7c)?;
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, 0x0022_92e0, 0x0022_9e84)?;
        c.g[V1][0] = 0xffff_ffff_ffff_0000;
        c.g[A1][0] = 0xffff_ffff_ffff_ffff;
        c.g[V0][0] = c.g[SP][0];
        c.g[A0][0] = 0x7f;
        c.g[V1][0] = c.g[V1][0] | 0xffff;
        loop {
            c.cycles += 7;
            Addr(r32(c, V0)).sw(c, c.g[V1][0]);
            c.g[A0][0] = sx(r32(c, A0).wrapping_sub(1));
            let more = c.g[A0][0] != c.g[A1][0];
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0022_9e98);
            }
        }
        c.cycles += 13;
        c.g[V0][0] = Addr(r32(c, S0)).lw(c);
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = 0x200;
        c.g[S2][0] = 0xffff_ffff_ffff_0000;
        c.g[A0][0] = Addr(p(r32(c, V0), 0x10)).lh(c);
        c.g[S1][0] = 0;
        c.g[V1][0] = Addr(p(r32(c, V0), 0x14)).lw(c);
        c.g[S2][0] = c.g[S2][0] | 0xffff;
        let read = r32(c, V1);
        c.g[A0][0] = sx(p(r32(c, S0), r32(c, A0)));
        call_ptr(c, read, 0x0022_9edc)?;
        c.g[S0][0] = c.g[SP][0];
        c.g[V0][0] = Addr(r32(c, S0)).lw(c);
        loop {
            c.cycles += 6;
            c.g[A1][0] = c.g[S1][0];
            c.g[S1][0] = sx(r32(c, S1).wrapping_add(1));
            c.g[A0][0] = c.g[S3][0];
            c.g[A2][0] = c.g[V0][0];
            let empty = c.g[V0][0] == c.g[S2][0];
            c.g[S0][0] = sx(r32(c, S0).wrapping_add(4));
            if !empty {
                c.cycles += 2;
                call_ptr(c, 0x0022_9910, 0x0022_9f08)?;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S1][0] as i64) < 128i64) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            c.g[V0][0] = Addr(r32(c, S0)).lw(c);
            if event_due(c) {
                deliver_event_here(c, 0x0022_9ee8);
            }
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x240);
        frame.restore(c, S1, 0x230);
        frame.restore(c, S2, 0x220);
        frame.restore(c, S3, 0x210);
        frame.restore_ra(c, 0x200);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 2D crowd camera flashes.

/// `CrowdMan2d` fields of the flash sprites.
mod crowd2d {}

pub(crate) mod nash {

    /// The occlusion manager (`OcclusionMan*`), +0x110 its occluder mask.
    pub const OCCLUSION: u32 = 0x00;

    /// Argument passed on to `OcclusionMan_BuildVisible` / the empty hook.
    pub const HOOK_ARG: u32 = 0x04;

    /// The camera view matrix (4 quads).
    pub const VIEW_MATRIX: u32 = 0x10;

    /// The world view matrix (4 quads, copied from graphics +0x5800).
    pub const WORLD_MATRIX: u32 = 0x50;

    /// Section tables (`*tables` = section/logical-section state arrays).
    pub const SECTION_TABLES: u32 = 0x90;

    /// Fully visible nodes: count, then (node, clipped) pairs.
    pub const VISIBLE_COUNT: u32 = 0x94;

    pub const VISIBLE: u32 = 0x98;

    /// Partially visible nodes: count, then (node, clipped) pairs.
    pub const PARTIAL_COUNT: u32 = 0x1098;

    pub const PARTIAL: u32 = 0x109c;

    /// Every list count the pass resets, in the original store order.
    pub const CLEARED: [u32; 13] = [
        0x94, 0x1098, 0x209c, 0x40a0, 0x50a8, 0x70ac, 0x78b4, 0x7abc, 0x7bc0, 0x7fc4, 0x50a4,
        0x78b0, 0x7ab8,
    ];
}

/// gp offset (negative) of the graphics object (`D_004A289C`): the camera
/// interface's vtable at +0x10d8, the world view matrix at +0x5800.
pub(crate) const GRAPHICS_GP: u32 = 0x854;

/// Copy a 4x4 matrix through VU0 registers vf1..vf4 (`lqc2` x4, `sqc2` x4).
pub(crate) fn copy_matrix_vu0(c: &mut Cpu, src: u32, dst: u32) {
    for (k, vf) in (1..=4).enumerate() {
        c.lqc2(vf, src.wrapping_add(0x10 * k as u32));
    }
    for (k, vf) in (1..=4).enumerate() {
        c.sqc2(vf, dst.wrapping_add(0x10 * k as u32));
    }
}

/// `Nash* Nash_GatherVisible(Nash* this, NashRoot roots[8], OcclusionMan*
/// occ, void* hook_arg, SectionTables* tables)` (0x22add8): the world
/// pass. Stores its arguments, clears every visible list, copies the camera
/// view matrix (graphics camera interface slot 43, returned on the stack)
/// to +0x10 and the graphics world matrix (+0x5800) to +0x50, builds the
/// occluder set, uploads both matrices to VU0 data memory, then culls the
/// eight octant roots (`Nash_CullNode(ctx, node, cell)`; roots are 0x14
/// apart: cell at +0, node at +0x10) with the context `{this, occ,
/// occ->mask (+0x110), inside = 0}` on the stack, and collects / classifies
/// the patches, instances and effects of the visible (+0x98) and partial
/// (+0x109c) node lists. Returns `this`.
pub fn nash_gather_visible(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 67;
        let frame = Frame::open(c, 0x90);
        c.g[T1][0] = c.lw(r32(c, GP).wrapping_sub(GRAPHICS_GP));
        frame.save(c, S2, 0x60);
        frame.save(c, S1, 0x70);
        c.g[S2][0] = c.g[A0][0]; // this
        frame.save(c, S3, 0x50);
        c.g[A0][0] = c.g[SP][0]; // the returned matrix at sp+0
        frame.save(c, S0, 0x80);
        c.g[S3][0] = c.g[A1][0]; // roots
        frame.save_ra(c, 0x40);
        c.g[S1][0] = sx(at(c, S2, nash::VIEW_MATRIX));
        let this = r32(c, S2);
        c.sw(this.wrapping_add(nash::OCCLUSION), c.g[A2][0]);
        c.sw(this.wrapping_add(nash::HOOK_ARG), c.g[A3][0]);
        c.sw(this.wrapping_add(nash::SECTION_TABLES), c.g[T0][0]);
        for off in nash::CLEARED {
            c.sw(this.wrapping_add(off), 0);
        }
        // The camera view matrix: graphics camera interface slot 43.
        let vt = c.lw(at(c, T1, 0x10d8));
        c.g[V0][0] = vt;
        c.g[A1][0] = c.lh((vt as u32).wrapping_add(0x158));
        c.g[V1][0] = c.lw((vt as u32).wrapping_add(0x15c));
        let method = r32(c, V1);
        c.g[A1][0] = sx(r32(c, T1).wrapping_add(r32(c, A1)));
        call_ptr(c, method, 0x0022_ae58)?;
        copy_matrix_vu0(c, sp(c), r32(c, S1));
        // The world matrix.
        c.g[V0][0] = c.lw(r32(c, GP).wrapping_sub(GRAPHICS_GP));
        c.g[S0][0] = sx(at(c, S2, nash::WORLD_MATRIX));
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x5800));
        copy_matrix_vu0(c, r32(c, V0), r32(c, S0));
        c.g[A0][0] = c.lw(at(c, S2, nash::OCCLUSION));
        c.g[A1][0] = c.lw(at(c, S2, nash::HOOK_ARG));
        call_ptr(c, table_callee::OCCLUSION_MAN_BUILD_VISIBLE, 0x0022_aeb0)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[S1][0];
        callee::VU0_UPLOAD_MATRIX_PAIR.call(c, 0x0022_aebc)?;
        c.g[A0][0] = c.lw(at(c, S2, nash::HOOK_ARG));
        callee::NASH_EMPTY_HOOK.call(c, 0x0022_aec4)?;
        // The cull context at sp+0: {this, occ, occ->mask, inside = 0}.
        let occ = c.lw(at(c, S2, nash::OCCLUSION));
        c.g[V0][0] = occ;
        c.g[A1][0] = c.lw(at(c, S3, 0x10)); // root 0's node
        c.g[V1][0] = c.lw((occ as u32).wrapping_add(0x110));
        let ctx = sp(c);
        c.sw(ctx.wrapping_add(4), c.g[V0][0]);
        c.sw(ctx.wrapping_add(8), c.g[V1][0]);
        c.sw(ctx, c.g[S2][0]);
        c.sw(ctx.wrapping_add(0xc), 0);
        if c.g[A1][0] != 0 {
            c.cycles += 3;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = c.g[S3][0];
            callee::NASH_CULL_NODE.call(c, 0x0022_aef0)?;
        }
        for k in 1..8u32 {
            let root = 0x14 * k;
            c.cycles += 3;
            c.g[A1][0] = c.lw(at(c, S3, root + 0x10));
            c.g[A2][0] = sx(at(c, S3, root));
            if c.g[A1][0] != 0 {
                c.cycles += 2;
                c.g[A0][0] = c.g[SP][0];
                callee::NASH_CULL_NODE.call(c, 0x0022_aef0 + root)?;
            }
        }
        // Collect from the visible list, classify the partial list.
        c.cycles += 34;
        c.g[S0][0] = sx(at(c, S2, nash::VISIBLE));
        for (f, ret_addr) in [
            (callee::NASH_COLLECT_PATCHES, 0x0022_af90),
            (callee::NASH_COLLECT_INSTANCES, 0x0022_afa4),
            (callee::NASH_COLLECT_EFFECTS, 0x0022_afb4),
        ] {
            if ret_addr == 0x0022_afa4 {
                c.g[S1][0] = sx(at(c, S2, nash::PARTIAL));
            }
            c.g[A2][0] = c.lw(at(c, S2, nash::VISIBLE_COUNT));
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S0][0];
            f.call(c, ret_addr)?;
        }
        for (f, ret_addr) in [
            (callee::NASH_CLASSIFY_PATCHES, 0x0022_afc4),
            (callee::NASH_CLASSIFY_INSTANCES, 0x0022_afd4),
            (callee::NASH_CLASSIFY_EFFECTS, 0x0022_afe4),
        ] {
            c.g[A2][0] = c.lw(at(c, S2, nash::PARTIAL_COUNT));
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S1][0];
            f.call(c, ret_addr)?;
        }
        c.g[V0][0] = c.g[S2][0];
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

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

/// `void CrowdMan2d_InitSlot(CrowdMan2d* self, int index, int rid)`
/// (0x229910): store the model handle for a crowd slot, look its model up
/// and derive the slot's billboard position and axes from the model's quad
/// corners (graphics vtable slot 97).
pub fn crowd_man_2d_init_slot(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x160));
        c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S2][0] = c.g[A0][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[A0][0] = 0x3;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x110), c.g[RA][0]);
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.sw((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A2][0]);
        c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[V0][0] = 0xffffffffffffffff;
        'l_229950: loop {
            c.cycles += 7;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
            let t = c.g[A0][0] != c.g[V0][0];
            c.g[T2][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a90));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x00229950);
                }
                continue 'l_229950;
            } else {
                'b_2299dc: {
                    'b_2299b8: {
                        c.cycles += 17;
                        c.g[S3][0] = sx((c.g[A1][0] as u32) << 6);
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x16c8));
                        c.g[V1][0] = 0x3;
                        c.g[A0][0] = 0xffffffffffffffff;
                        c.g[V1][0] = 0x3;
                        c.g[A0][0] = 0xffffffffffffffff;
                        c.g[V1][0] = 0x3;
                        c.g[A0][0] = 0xffffffffffffffff;
                        c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                        c.g[V1][0] = c.g[A2][0] & 0xff;
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                        if c.g[V1][0] != 0u64 {
                            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                            break 'b_2299b8;
                        } else {
                            c.cycles += 2;
                            let t = true;
                            c.g[S0][0] = 0u64;
                            if t {
                                break 'b_2299dc;
                            } else {
                                break 'b_2299b8;
                            }
                        }
                    }
                    'b_2299d8: {
                        c.cycles += 7;
                        c.g[V0][0] = sx((c.g[A2][0] as u32) >> 8);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                        c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                        let t = c.g[V0][0] == 0u64;
                        c.g[A1][0] = 0u64;
                        if t {
                            break 'b_2299d8;
                        } else {
                            c.cycles += 1;
                            c.g[A1][0] = sx((c.g[V0][0] as u32) << 2);
                            break 'b_2299d8;
                        }
                    }
                    c.cycles += 1;
                    c.g[S0][0] = c.g[A1][0];
                    break 'b_2299dc;
                }
                c.cycles += 15;
                c.g[V0][0] = c.lw((c.g[T2][0] as u32).wrapping_add(0x10d8));
                c.g[A3][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0u64;
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x308));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x30c));
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x002299fc)?;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 2);
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[A3][0] = c.g[S1][0];
                c.g[A0][0] = c.g[SP][0];
                c.g[T0][0] = 0x3;
                'l_229a18: loop {
                    c.cycles += 24;
                    c.lwc1(1, c.g[A3][0] as u32);
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x1));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.lwc1(0, (c.g[A3][0] as u32).wrapping_add(0x4));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xe4));
                    c.lwc1(1, (c.g[A3][0] as u32).wrapping_add(0x8));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xec));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0xc));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                    c.lqc2(8, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.lqc2(4, c.g[V1][0] as u32);
                    c.lqc2(5, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.sq(2, c.g[A0][0] as u32);
                    let t = (c.g[T0][0] as i64) >= 0;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00229a18);
                        }
                        continue 'l_229a18;
                    } else {
                        c.cycles += 69;
                        c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.lqc2(4, c.g[SP][0] as u32);
                        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.g[AT][0] = 0x3f000000;
                        c.mtc1(1, 0);
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S2][0] as u32));
                        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x51f0));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.mfc1(4, 0);
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.qmtc2(4, 3);
                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.g[AT][0] = 0x43160000;
                        c.mtc1(1, 2);
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.lqc2(3, c.g[SP][0] as u32);
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
                        c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x210));
                        c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lqc2(4, c.g[SP][0] as u32);
                        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.mfc1(4, 1);
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.qmtc2(4, 3);
                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
                        c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x220));
                        c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.lqc2(4, c.g[SP][0] as u32);
                        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.mfc1(4, 1);
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.qmtc2(4, 3);
                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
                        c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x230));
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xd8));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0xd0), 0u64);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0xd4), 0u64);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0xdc), 0u64);
                        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x120));
                        c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x210));
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
                        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                        c.sqc2(5, (c.g[V1][0] as u32).wrapping_add(0x210));
                        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x110));
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
    });
}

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

/// `void SSXApp_ParseCommandLine(SSXApp* self, int argc, char** argv)`
/// (0x227bf0): scan the arguments from 1. An option (`-name`, matched with
/// `strcasecmp` in the order track, username, password, realfe, nohud,
/// autolobby) acts as follows: `-track <path>` stores the file name
/// without directory and extension at `self + 0xcc` (a `cBXString` built,
/// trimmed at the last `/`, `\` or `:` and at the last `.`); `-username`
/// and `-password` take the next argument (`cBXString` at `self + 0xc4` /
/// `0xc8`); `-realfe` sets `self + 0x60 = 1`, `-nohud` clears `self +
/// 0x64`, `-autolobby` sets `self + 0x74 = 1` (only when the last compare
/// result is 0). Finally `gp + 0x1450 = (self->+0x64 == 0)` (disable-HUD).
///
/// A dispatcher-shaped function (its generated body is a `match pc` loop):
/// the port is the same state machine, with the original's addresses as
/// state names; a resume `pc` other than the entry runs the generated body
/// (at install: its `__generated` alias).
pub fn ssx_app_parse_command_line(c: &mut Cpu) {
    if c.pc != 0x0022_7bf0 {
        return ssx_app_parse_command_line_resume(c);
    }
    // The states (blocks of the original), named by address.
    const CHECK_ARG: u32 = 0x0022_7de0;
    const ARG_DASH: u32 = 0x0022_7dec;
    const OPTION: u32 = 0x0022_7dfc;
    const NEXT_ARG: u32 = 0x0022_7ddc;
    const TRACK_OPT: u32 = 0x0022_7c40;
    const TRACK_TRIM_DIR: u32 = 0x0022_7c94;
    const TRACK_FIND_DOT: u32 = 0x0022_7cc4;
    const TRACK_TRIM_EXT: u32 = 0x0022_7cdc;
    const TRACK_STORE: u32 = 0x0022_7d00;
    const IS_USERNAME: u32 = 0x0022_7d20;
    const USERNAME_ARG: u32 = 0x0022_7d34;
    const USERNAME_STORE: u32 = 0x0022_7d44;
    const IS_PASSWORD: u32 = 0x0022_7d58;
    const PASSWORD_ARG: u32 = 0x0022_7d6c;
    const PASSWORD_STORE: u32 = 0x0022_7d7c;
    const IS_REALFE: u32 = 0x0022_7d90;
    const SET_REALFE: u32 = 0x0022_7da4;
    const IS_NOHUD: u32 = 0x0022_7dac;
    const CLEAR_NOHUD: u32 = 0x0022_7dc0;
    const IS_AUTOLOBBY: u32 = 0x0022_7dc8;
    const SKIP: u32 = 0x0022_7dd8;
    const TRACK_NEXT: u32 = 0x0022_7e18;
    const FINISH: u32 = 0x0022_7e28;
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S2, 0x90);
        frame.save(c, S3, 0x80);
        c.g[S2][0] = sx(oc429_at(c.g[A2][0], 4));
        frame.save(c, S4, 0x70);
        c.g[S3][0] = 1;
        frame.save(c, S5, 0x60);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, 22, 0x50);
        c.g[S5][0] = sx(oc429_at(c.g[SP][0], 0x10));
        frame.save(c, S7, 0x40);
        c.g[S6][0] = c.g[A1][0];
        frame.save(c, FP, 0x30);
        c.g[S7][0] = 1;
        frame.save(c, S0, 0xb0);
        c.g[FP][0] = 0x48_0000;
        frame.save(c, S1, 0xa0);
        frame.save_ra(c, 0x20);
        let mut pc = CHECK_ARG;
        loop {
            match pc {
                CHECK_ARG => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let done = c.g[V0][0] == 0;
                    c.g[V1][0] = 0x2d;
                    pc = if done { FINISH } else { ARG_DASH };
                }
                ARG_DASH => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V0][0] = c.lb(c.g[A0][0] as u32);
                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[S2][0] = sx(oc429_at(c.g[S2][0], 4));
                        if back_edge_unwinds(c, NEXT_ARG) {
                            return Ok(());
                        }
                        pc = NEXT_ARG;
                    } else {
                        pc = OPTION;
                    }
                }
                OPTION => {
                    // `-track`?
                    c.cycles += 7;
                    c.g[S0][0] = sx(oc429_at(c.g[A0][0], 1));
                    c.g[V0][0] = 0x4a_0000;
                    c.g[A1][0] = sx(oc429_at(c.g[V0][0], 0x29b0));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0041_aa88, 0x0022_7e10)?; // strcasecmp
                    let other = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x48_0000;
                    if other {
                        if back_edge_unwinds(c, IS_USERNAME) {
                            return Ok(());
                        }
                        pc = IS_USERNAME;
                    } else {
                        pc = TRACK_NEXT;
                    }
                }
                TRACK_NEXT => {
                    c.cycles += 4;
                    c.g[S3][0] = sx(oc429_at(c.g[S3][0], 1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[S2][0] = sx(oc429_at(c.g[S2][0], 4));
                    if more {
                        if back_edge_unwinds(c, TRACK_OPT) {
                            return Ok(());
                        }
                        pc = TRACK_OPT;
                    } else {
                        pc = FINISH;
                    }
                }
                TRACK_OPT => {
                    // `cBXString track(argv[i])`; separators `/`, `\`, `:`.
                    c.cycles += 21;
                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x0031_82d8, 0x0022_7c4c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x2f;
                    call_ptr(c, 0x0031_8ca0, 0x0022_7c58)?; // FindFirstOf
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x5c;
                    call_ptr(c, 0x0031_8ca0, 0x0022_7c68)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x3a;
                    call_ptr(c, 0x0031_8ca0, 0x0022_7c78)?;
                    c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    if c.g[V1][0] == 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[V1][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S1][0] as i64)) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S1][0];
                    }
                    let no_sep = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = c.lw(sp(c));
                    pc = if no_sep {
                        TRACK_FIND_DOT
                    } else {
                        TRACK_TRIM_DIR
                    };
                }
                TRACK_TRIM_DIR => {
                    // track = track.right(len - sep - 1).
                    c.cycles += 12;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[A2][0] = c.lw(oc429_at(c.g[V0][0], 0u32.wrapping_sub(8)));
                    c.g[A2][0] = sx(oc429_at(c.g[A2][0], 0u32.wrapping_sub(c.g[V1][0] as u32)));
                    c.g[A2][0] = sx(oc429_at(c.g[A2][0], 0u32.wrapping_sub(1)));
                    call_ptr(c, 0x0031_9028, 0x0022_7cac)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, 0x0031_8448, 0x0022_7cb8)?; // operator=
                    c.g[A0][0] = c.g[S5][0];
                    c.g[A1][0] = 2;
                    call_ptr(c, 0x0031_8260, 0x0022_7cc4)?; // ~cBXString
                    pc = TRACK_FIND_DOT;
                }
                TRACK_FIND_DOT => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x2e;
                    c.g[A2][0] = 0;
                    call_ptr(c, 0x0031_8c18, 0x0022_7cd4)?; // FindLastOf
                    let no_dot = (c.g[V0][0] as i64) < 0;
                    c.g[A1][0] = c.g[SP][0];
                    pc = if no_dot { TRACK_STORE } else { TRACK_TRIM_EXT };
                }
                TRACK_TRIM_EXT => {
                    // track = track.left(dot).
                    c.cycles += 9;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x0031_90a8, 0x0022_7ce8)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, 0x0031_8448, 0x0022_7cf4)?;
                    c.g[A0][0] = c.g[S5][0];
                    c.g[A1][0] = 2;
                    call_ptr(c, 0x0031_8260, 0x0022_7d00)?;
                    pc = TRACK_STORE;
                }
                TRACK_STORE => {
                    c.cycles += 8;
                    c.g[A0][0] = sx(oc429_at(c.g[S4][0], 0xcc));
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x0031_8448, 0x0022_7d0c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 2;
                    call_ptr(c, 0x0031_8260, 0x0022_7d18)?;
                    c.g[S2][0] = sx(oc429_at(c.g[S2][0], 4));
                    pc = NEXT_ARG;
                }
                IS_USERNAME => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx(oc429_at(c.g[V0][0], 0u32.wrapping_sub(0x5828)));
                    call_ptr(c, 0x0041_aa88, 0x0022_7d2c)?;
                    let other = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x48_0000;
                    pc = if other { IS_PASSWORD } else { USERNAME_ARG };
                }
                USERNAME_ARG | PASSWORD_ARG => {
                    // The option's value is the next argument.
                    c.cycles += 4;
                    c.g[S3][0] = sx(oc429_at(c.g[S3][0], 1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let missing = c.g[V0][0] == 0;
                    c.g[S2][0] = sx(oc429_at(c.g[S2][0], 4));
                    pc = if missing {
                        FINISH
                    } else if pc == USERNAME_ARG {
                        USERNAME_STORE
                    } else {
                        PASSWORD_STORE
                    };
                }
                USERNAME_STORE | PASSWORD_STORE => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                    let field = if pc == USERNAME_STORE { 0xc4 } else { 0xc8 };
                    c.g[A0][0] = sx(oc429_at(c.g[S4][0], field));
                    call_ptr(
                        c,
                        0x0031_84e8,
                        if pc == USERNAME_STORE {
                            0x0022_7d50
                        } else {
                            0x0022_7d88
                        },
                    )?;
                    c.g[S2][0] = sx(oc429_at(c.g[S2][0], 4));
                    pc = NEXT_ARG;
                }
                IS_PASSWORD => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx(oc429_at(c.g[V0][0], 0u32.wrapping_sub(0x5818)));
                    call_ptr(c, 0x0041_aa88, 0x0022_7d64)?;
                    let other = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x4a_0000;
                    pc = if other { IS_REALFE } else { PASSWORD_ARG };
                }
                IS_REALFE => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx(oc429_at(c.g[V0][0], 0x29b8));
                    call_ptr(c, 0x0041_aa88, 0x0022_7d9c)?;
                    let other = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x4a_0000;
                    pc = if other { IS_NOHUD } else { SET_REALFE };
                }
                SET_REALFE => {
                    c.cycles += 2;
                    c.sw(oc429_at(c.g[S4][0], 0x60), c.g[S7][0]);
                    pc = SKIP;
                }
                IS_NOHUD => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx(oc429_at(c.g[V0][0], 0x29c0));
                    call_ptr(c, 0x0041_aa88, 0x0022_7db8)?;
                    let other = c.g[V0][0] != 0;
                    c.g[A0][0] = c.g[S0][0];
                    pc = if other { IS_AUTOLOBBY } else { CLEAR_NOHUD };
                }
                CLEAR_NOHUD => {
                    c.cycles += 2;
                    c.sw(oc429_at(c.g[S4][0], 0x64), 0);
                    pc = SKIP;
                }
                IS_AUTOLOBBY => {
                    c.cycles += 4;
                    c.g[A1][0] = sx(oc429_at(c.g[FP][0], 0u32.wrapping_sub(0x5808)));
                    call_ptr(c, 0x0041_aa88, 0x0022_7dd0)?;
                    if c.g[V0][0] == 0 {
                        c.sw(oc429_at(c.g[S4][0], 0x74), c.g[S7][0]);
                    }
                    pc = SKIP;
                }
                SKIP => {
                    c.cycles += 1;
                    c.g[S2][0] = sx(oc429_at(c.g[S2][0], 4));
                    pc = NEXT_ARG;
                }
                NEXT_ARG => {
                    c.cycles += 1;
                    c.g[S3][0] = sx(oc429_at(c.g[S3][0], 1));
                    pc = CHECK_ARG;
                }
                _ => {
                    // FINISH
                    debug_assert_eq!(pc, FINISH);
                    break;
                }
            }
        }
        c.cycles += 15;
        c.g[V0][0] = c.lw(oc429_at(c.g[S4][0], 0x64));
        frame.restore(c, S0, 0xb0);
        c.g[V0][0] = (c.g[V0][0] < 1) as u64;
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore(c, S5, 0x60);
        frame.restore(c, 22, 0x50);
        frame.restore(c, S7, 0x40);
        frame.restore(c, FP, 0x30);
        frame.restore_ra(c, 0x20);
        c.sw(oc429_at(c.g[GP][0], 0x1450), c.g[V0][0]);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `ssx_app_parse_command_line` (converted from the `generated` body): any entry
/// other than 0x00227bf0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_app_parse_command_line_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00227bf0 => {
                    c.cycles += 19;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S3][0] = 0x1;
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S6][0] = c.g[A1][0];
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S7][0] = 0x1;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[FP][0] = 0x480000;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    let t = true;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    if t {
                        pc = 0x00227de0;
                        continue;
                    }
                    pc = 0x00227c3c;
                    continue;
                }
                0x00227c3c => {
                    c.cycles += 1;
                    pc = 0x00227c40;
                    continue;
                }
                0x00227c40 => {
                    c.cycles += 21;
                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x00227c4c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x003182d8, 0x00227c4c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00227c58);
                    c.g[A1][0] = 0x2f;
                    call_ptr(c, 0x00318ca0, 0x00227c58)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00227c68);
                    c.g[A1][0] = 0x5c;
                    call_ptr(c, 0x00318ca0, 0x00227c68)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00227c78);
                    c.g[A1][0] = 0x3a;
                    call_ptr(c, 0x00318ca0, 0x00227c78)?;
                    c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    if c.g[V1][0] == 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[V1][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S1][0] as i64)) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S1][0];
                    }
                    let t = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    if t {
                        pc = 0x00227cc4;
                        continue;
                    }
                    pc = 0x00227c94;
                    continue;
                }
                0x00227c94 => {
                    c.cycles += 12;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0x8));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x00227cac);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                    call_ptr(c, 0x00319028, 0x00227cac)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00227cb8);
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, 0x00318448, 0x00227cb8)?;
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00227cc4);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x00227cc4)?;
                    pc = 0x00227cc4;
                    continue;
                }
                0x00227cc4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x2e;
                    c.g[RA][0] = sx(0x00227cd4);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x00318c18, 0x00227cd4)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[A1][0] = c.g[SP][0];
                    if t {
                        pc = 0x00227d00;
                        continue;
                    }
                    pc = 0x00227cdc;
                    continue;
                }
                0x00227cdc => {
                    c.cycles += 9;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00227ce8);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x003190a8, 0x00227ce8)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00227cf4);
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, 0x00318448, 0x00227cf4)?;
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00227d00);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x00227d00)?;
                    pc = 0x00227d00;
                    continue;
                }
                0x00227d00 => {
                    c.cycles += 8;
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(0xcc));
                    c.g[RA][0] = sx(0x00227d0c);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x00318448, 0x00227d0c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00227d18);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x00227d18)?;
                    let t = true;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00227ddc;
                        continue;
                    }
                    pc = 0x00227d20;
                    continue;
                }
                0x00227d20 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00227d2c);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5828));
                    call_ptr(c, 0x0041aa88, 0x00227d2c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00227d58;
                        continue;
                    }
                    pc = 0x00227d34;
                    continue;
                }
                0x00227d34 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00227e28;
                        continue;
                    }
                    pc = 0x00227d44;
                    continue;
                }
                0x00227d44 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x00227d50);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(0xc4));
                    call_ptr(c, 0x003184e8, 0x00227d50)?;
                    let t = true;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00227ddc;
                        continue;
                    }
                    pc = 0x00227d58;
                    continue;
                }
                0x00227d58 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00227d64);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5818));
                    call_ptr(c, 0x0041aa88, 0x00227d64)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00227d90;
                        continue;
                    }
                    pc = 0x00227d6c;
                    continue;
                }
                0x00227d6c => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00227e28;
                        continue;
                    }
                    pc = 0x00227d7c;
                    continue;
                }
                0x00227d7c => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x00227d88);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(0xc8));
                    call_ptr(c, 0x003184e8, 0x00227d88)?;
                    let t = true;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00227ddc;
                        continue;
                    }
                    pc = 0x00227d90;
                    continue;
                }
                0x00227d90 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00227d9c);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x29b8));
                    call_ptr(c, 0x0041aa88, 0x00227d9c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00227dac;
                        continue;
                    }
                    pc = 0x00227da4;
                    continue;
                }
                0x00227da4 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x60), c.g[S7][0]);
                    if t {
                        pc = 0x00227dd8;
                        continue;
                    }
                    pc = 0x00227dac;
                    continue;
                }
                0x00227dac => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00227db8);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x29c0));
                    call_ptr(c, 0x0041aa88, 0x00227db8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x00227dc8;
                        continue;
                    }
                    pc = 0x00227dc0;
                    continue;
                }
                0x00227dc0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x64), 0u64);
                    if t {
                        pc = 0x00227dd8;
                        continue;
                    }
                    pc = 0x00227dc8;
                    continue;
                }
                0x00227dc8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00227dd0);
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x5808));
                    call_ptr(c, 0x0041aa88, 0x00227dd0)?;

                    if c.g[V0][0] == 0u64 {
                        c.sw((c.g[S4][0] as u32).wrapping_add(0x74), c.g[S7][0]);
                        pc = 0x00227dd8;
                        continue;
                    }
                    pc = 0x00227dd8;
                    continue;
                }
                0x00227dd8 => {
                    c.cycles += 1;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    pc = 0x00227ddc;
                    continue;
                }
                0x00227ddc => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x00227de0;
                    continue;
                }
                0x00227de0 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = 0x2d;
                    if t {
                        pc = 0x00227e28;
                        continue;
                    }
                    pc = 0x00227dec;
                    continue;
                }
                0x00227dec => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V0][0] = c.lb(c.g[A0][0] as u32);

                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                        if back_edge_unwinds(c, 0x00227ddc) {
                            return Ok(());
                        }
                        pc = 0x00227ddc;
                        continue;
                    }
                    pc = 0x00227dfc;
                    continue;
                }
                0x00227dfc => {
                    c.cycles += 7;
                    c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x29b0));
                    c.g[RA][0] = sx(0x00227e10);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00227e10)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        if back_edge_unwinds(c, 0x00227d20) {
                            return Ok(());
                        }
                        pc = 0x00227d20;
                        continue;
                    }
                    pc = 0x00227e18;
                    continue;
                }
                0x00227e18 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00227c40) {
                            return Ok(());
                        }
                        pc = 0x00227c40;
                        continue;
                    }
                    pc = 0x00227e28;
                    continue;
                }
                0x00227e28 => {
                    c.cycles += 15;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x64));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[V0][0] = (c.g[V0][0] < 0x1u64) as u64;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x1450), c.g[V0][0]);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00227bf0, 0x00227e64);
                    return Ok(());
                }
            }
        }
    });
}

/// `void InputMap_LoadFromFile(void *self, const char *path)` (0x226b60),
/// `cSSXApp_loadInputMap` in the reference. Reads the map file at `path`
/// (its `#include`s expanded) into a new 0x18-byte `InputMap` initialised for
/// 205 bindings, frees the text, compiles the bindings and purges the file.
/// Returns the map in v0.
///
/// The first callee, `InputPreproc_Run` (0x325f48), has no slot; the test runs
/// it for real with its own callees (`InputPreproc_ProcessFile`, the
/// allocators) faked in their slots.
pub fn oc671_input_map_load_from_file(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        c.g[A0][0] = c.g[SP][0];
        frame.save(c, S1, 0x30);
        frame.save_ra(c, 0x20);
        // `size` out-parameter in the frame.
        c.g[A2][0] = sx(frame.at(c, 0x10));
        call_ptr(c, 0x0032_5f48, 0x0022_6b7c)?;
        c.g[S1][0] = c.g[V0][0];

        // `new InputMap` (0x18 bytes, tagged str_InputMap), then `init(205)`.
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[A1][0] = IM671_STR_INPUT_MAP;
        c.g[A0][0] = 0x18;
        call_ptr(c, 0x0031_7d70, 0x0022_6b98)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = 0xcd;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0032_0ca0, 0x0022_6ba8)?;

        // loadMapFile(map, data, size): the size is read back from the frame.
        c.g[A2][0] = Addr(frame.at(c, 0x10)).lw(c);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, 0x0032_0db0, 0x0022_6bb8)?;

        // Free the text when the loader returned one.
        c.g[A2][0] = 0x0048_0000;
        if c.g[S1][0] != 0 {
            c.cycles += 3;
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x0031_7e98, 0x0022_6bc8)?;
            c.g[A2][0] = 0x0048_0000;
        }
        c.cycles += 1032;

        // compileMap(map, index, name) for every binding; a1 and a2 are left
        // as the last call set them.
        for (index, &(ret, name, _)) in IM671_BINDINGS.iter().enumerate() {
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = index as u64;
            c.g[A2][0] = sx(name);
            call_ptr(c, 0x0032_0e18, ret)?;
        }

        // purgeMapFile(map); the result is the map.
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0032_0f10, 0x0022_7bd4)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x30);
        frame.restore(c, S0, 0x40);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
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

/// `GameModule_Render` (`cGame::render`, 0x0022b008): draws one game frame (the draw path: per view it
/// sets the camera and render state, gathers the visible world and calls the model, fog, flare and
/// bezier-patch passes; then the HUD and menu overlay and the frame-counter tick): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
#[allow(unused_assignments, unused_variables, unused_labels, unreachable_code)]
pub fn game_module_render(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_22c02c: {
            'b_22b078: {
                c.cycles += 26;
                c.g[T4][0] = 0x83e0;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(c.g[T4][0] as u32));
                c.g[T5][0] = sx((c.g[T4][0] as u32).wrapping_add(c.g[SP][0] as u32));
                c.sq(18, (c.g[T5][0] as u32).wrapping_sub(0x50));
                c.sq(16, (c.g[T5][0] as u32).wrapping_sub(0x30));
                c.g[S2][0] = c.g[A0][0];
                c.sq(17, (c.g[T5][0] as u32).wrapping_sub(0x40));
                c.sq(19, (c.g[T5][0] as u32).wrapping_sub(0x60));
                c.sq(20, (c.g[T5][0] as u32).wrapping_sub(0x70));
                c.sq(21, (c.g[T5][0] as u32).wrapping_sub(0x80));
                c.sq(22, (c.g[T5][0] as u32).wrapping_sub(0x90));
                c.sq(23, (c.g[T5][0] as u32).wrapping_sub(0xa0));
                c.sq(30, (c.g[T5][0] as u32).wrapping_sub(0xb0));
                c.sd((c.g[T5][0] as u32).wrapping_sub(0xc0), c.g[RA][0]);
                c.swc1(23, (c.g[T5][0] as u32).wrapping_sub(0x8));
                c.swc1(22, (c.g[T5][0] as u32).wrapping_sub(0x10));
                c.swc1(21, (c.g[T5][0] as u32).wrapping_sub(0x18));
                c.swc1(20, (c.g[T5][0] as u32).wrapping_sub(0x20));
                c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x88));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8c));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x0022b068);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0022b068)?;
                let t = c.g[V0][0] != 0u64;
                c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                if t {
                    break 'b_22b078;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        break 'b_22c02c;
                    } else {
                        break 'b_22b078;
                    }
                }
            }
            'b_22b0d8: {
                c.cycles += 16;
                c.g[A1][0] = 0xffffffffffffffff;
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x10d8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x3a0));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x3a4));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x0022b090);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0022b090)?;
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x98));
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                c.g[V0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x14));
                c.g[RA][0] = sx(0x0022b0ac);
                c.g[S0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                Callee {
                    addr: 0x0022e8b8,
                    f: ee::s05::GameViewMan_PrefetchViews,
                }
                .call(c, 0x0022b0ac)?;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x9c));
                let t = c.g[V0][0] != 0u64;
                c.g[A1][0] = 0u64;
                if t {
                    break 'b_22b0d8;
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0022b0c0);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                    Callee {
                        addr: 0x0022e920,
                        f: ee::s05::GameViewMan_AllViewsReady,
                    }
                    .call(c, 0x0022b0c0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = 0x1;
                    if t {
                        break 'b_22b0d8;
                    } else {
                        c.cycles += 4;
                        c.g[V0][0] = 0x1;
                        c.g[A1][0] = 0u64;
                        c.sw((c.g[S2][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x9c), c.g[V0][0]);
                        break 'b_22b0d8;
                    }
                }
            }
            c.cycles += 5;
            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x0022b0e4);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, t, 0x0022b0e4)?;
            let t = c.g[V0][0] == 0u64;
            c.g[V0][0] = 0x1;
            if t {
                break 'b_22c02c;
            } else {
                c.cycles += 4;
                c.g[RA][0] = sx(0x0022b0f4);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x00231d60, 0x0022b0f4)?;
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0x1;
                if t {
                    break 'b_22c02c;
                } else {
                    'b_22b11c: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x504));
                        let t = c.g[V1][0] == 0u64;

                        if t {
                            break 'b_22b11c;
                        } else {
                            c.cycles += 4;
                            c.g[RA][0] = sx(0x0022b114);
                            c.g[A0][0] = c.g[S2][0];
                            Callee {
                                addr: 0x0022c830,
                                f: ee::s05::GameModule_RenderUI,
                            }
                            .call(c, 0x0022b114)?;
                            let t = true;
                            c.g[V0][0] = 0x1;
                            if t {
                                break 'b_22c02c;
                            } else {
                                break 'b_22b11c;
                            }
                        }
                    }
                    'b_22bcbc: {
                        c.cycles += 25;
                        c.g[RA][0] = sx(0x0022b124);
                        c.g[S3][0] = 0u64;
                        call_ptr(c, 0x0036a1e8, 0x0022b124)?;
                        c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x24));
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0xf50));
                        c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x44));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                        c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.sw((c.g[A2][0] as u32).wrapping_add(0x10a8), c.g[A1][0]);
                        c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                        c.sw((c.g[A2][0] as u32).wrapping_add(0x10ac), c.g[V0][0]);
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                        c.sw((c.g[A0][0] as u32).wrapping_add(0x6490), c.g[V0][0]);
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                        c.sw((c.g[A2][0] as u32).wrapping_add(0x270), c.g[V0][0]);
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                        let t = c.g[V0][0] == 0u64;
                        c.g[V0][0] = 0x8310;
                        if t {
                            break 'b_22bcbc;
                        } else {
                            c.cycles += 24;
                            c.g[V1][0] = 0xfffffffffe7f0000;
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[SP][0] as u32));
                            c.g[A2][0] = c.g[V1][0] | 0xffff;
                            c.sw(c.g[V0][0] as u32, c.g[A2][0]);
                            c.g[A1][0] = 0xfffffffffff00000;
                            c.g[A0][0] = 0x8314;
                            c.g[A3][0] = c.g[A1][0] | 0xfff;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[SP][0] as u32));
                            c.g[V0][0] = 0x8318;
                            c.sw(c.g[A0][0] as u32, c.g[A3][0]);
                            c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[SP][0] as u32));
                            c.g[FP][0] = 0xffffffffffcf0000;
                            c.g[AT][0] = 0x3f800000;
                            c.mtc1(1, 22);
                            c.g[FP][0] = c.g[FP][0] | 0xffff;
                            c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                            c.g[S1][0] = c.g[SP][0];
                            c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                            c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                            c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                            c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                            'l_22b1e0: loop {
                                'b_22b584: {
                                    c.cycles += 232;
                                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10d8));
                                    c.sw((c.g[A0][0] as u32).wrapping_add(0x274), c.g[S3][0]);
                                    c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x210));
                                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x214));
                                    let t = c.g[A1][0] as u32;
                                    c.g[RA][0] = sx(0x0022b1f8);
                                    c.g[A0][0] =
                                        sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    call_ptr(c, t, 0x0022b1f8)?;
                                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                                    c.g[A1][0] = sx((c.g[S3][0] as u32) << 4);
                                    c.g[T1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x18));
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[S3][0]);
                                    c.g[A2][0] = 0x1;
                                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                                    c.g[A3][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x10d8));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                                    c.g[A1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    c.g[A0][0] = c.lh((c.g[A3][0] as u32).wrapping_add(0xc0));
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                    c.g[T0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xc4));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[A0][0] =
                                        sx((c.g[T1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    let t = c.g[T0][0] as u32;
                                    c.g[RA][0] = sx(0x0022b23c);
                                    c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                    call_ptr(c, t, 0x0022b23c)?;
                                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x40));
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x10d8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x110));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x114));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0022b258);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0022b258)?;
                                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.mov_s(13, 22);
                                    c.lwc1(12, c.g[S0][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                                    c.lwc1(14, (c.g[S0][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0022b27c);
                                    c.g[A0][0] =
                                        sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0022b27c)?;
                                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.g[A0][0] = 0x8310;
                                    c.g[A0][0] =
                                        sx((c.g[A0][0] as u32).wrapping_add(c.g[SP][0] as u32));
                                    c.g[A2][0] = 0x800000;
                                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                                    c.g[A3][0] = 0x300000;
                                    c.g[A0][0] = c.lw(c.g[A0][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[A0][0] = 0x8314;
                                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                                    c.g[A0][0] =
                                        sx((c.g[A0][0] as u32).wrapping_add(c.g[SP][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[A0][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                                    c.g[V0][0] = c.g[V0][0] | 0xd000;
                                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0022b2f4);
                                    c.g[A0][0] =
                                        sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0022b2f4)?;
                                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.lwc1(12, c.g[S0][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                                    c.lwc1(13, (c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
                                    c.lwc1(14, (c.g[S0][0] as u32).wrapping_add(0x8));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0022b318);
                                    c.g[A0][0] =
                                        sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0022b318)?;
                                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x10d8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x3a0));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x3a4));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0022b334);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0022b334)?;
                                    c.g[A2][0] = 0x8318;
                                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.g[A2][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[SP][0] as u32));
                                    c.g[A3][0] = 0xfffffffffffffc1f;
                                    c.g[A0][0] = c.lw(c.g[A2][0] as u32);
                                    c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                                    c.g[T0][0] = 0xfffffffffffff07f;
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                                    c.g[V0][0] = c.g[V0][0] | 0x80;
                                    c.sw((c.g[A2][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x24));
                                    c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                    c.g[A1][0] =
                                        sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xf50));
                                    c.sh((c.g[A2][0] as u32).wrapping_add(0x12), c.g[V0][0]);
                                    c.g[A2][0] = 0x800000;
                                    c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    c.g[A1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xe84));
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                                    c.g[V0][0] = c.g[V0][0] | 0x380;
                                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xe84));
                                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                    c.g[V0][0] = c.g[V0][0] | 0x30;
                                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                                    c.g[V1][0] = 0x8310;
                                    c.g[A1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xe84));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[SP][0] as u32));
                                    c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[A2][0] = 0x8314;
                                    c.g[A1][0] = 0x300000;
                                    c.g[A2][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[SP][0] as u32));
                                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xe84));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[V1][0] = 0xfffffffffffffc1f;
                                    c.g[A1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xe84));
                                    c.g[A2][0] = c.lw(c.g[A2][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                                    c.g[V0][0] = c.g[V0][0] | 0xd000;
                                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                    c.g[A2][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xe84));
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                                    c.g[V0][0] = c.g[V0][0] | 0x80;
                                    c.sw((c.g[A2][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10d8));
                                    c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x158));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x15c));
                                    let t = c.g[V0][0] as u32;
                                    c.g[RA][0] = sx(0x0022b428);
                                    c.g[A1][0] =
                                        sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    call_ptr(c, t, 0x0022b428)?;
                                    c.g[A1][0] = 0x8318;
                                    c.lwc1(20, (c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[A1][0] =
                                        sx((c.g[A1][0] as u32).wrapping_add(c.g[SP][0] as u32));
                                    c.lwc1(21, (c.g[S0][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                                    c.g[A1][0] = c.lw(c.g[A1][0] as u32);
                                    c.lqc2(1, c.g[A1][0] as u32);
                                    c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                                    c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                                    c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                                    c.sqc2(1, c.g[A0][0] as u32);
                                    c.sqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                                    c.sqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                                    c.sqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                                    c.g[RA][0] = sx(0x0022b468);
                                    call_ptr(c, 0x0031b6c8, 0x0022b468)?;
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    c.lq(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                                    c.lq(4, (c.g[SP][0] as u32).wrapping_add(0x80));
                                    c.lq(5, (c.g[SP][0] as u32).wrapping_add(0x90));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                    c.sq(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                    c.sq(5, (c.g[SP][0] as u32).wrapping_add(0xd0));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 20);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, c.g[SP][0] as u32);
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 20);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lwc1(0, c.g[SP][0] as u32);
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.c_lt_s(1, 0);
                                    let t = !c.fcc();
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    if t {
                                        break 'b_22b584;
                                    } else {
                                        c.cycles += 1;
                                        c.swc1(1, c.g[SP][0] as u32);
                                        break 'b_22b584;
                                    }
                                }
                                'b_22b59c: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                                        break 'b_22b59c;
                                    } else {
                                        break 'b_22b59c;
                                    }
                                }
                                'b_22b5b4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        break 'b_22b5b4;
                                    } else {
                                        break 'b_22b5b4;
                                    }
                                }
                                'b_22b5cc: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                                        break 'b_22b5cc;
                                    } else {
                                        break 'b_22b5cc;
                                    }
                                }
                                'b_22b5e4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                                        break 'b_22b5e4;
                                    } else {
                                        break 'b_22b5e4;
                                    }
                                }
                                'b_22b5fc: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x18));
                                        break 'b_22b5fc;
                                    } else {
                                        break 'b_22b5fc;
                                    }
                                }
                                'b_22b680: {
                                    c.cycles += 32;
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 20);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lwc1(0, c.g[SP][0] as u32);
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.c_lt_s(1, 0);
                                    let t = !c.fcc();
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    if t {
                                        break 'b_22b680;
                                    } else {
                                        c.cycles += 1;
                                        c.swc1(1, c.g[SP][0] as u32);
                                        break 'b_22b680;
                                    }
                                }
                                'b_22b698: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                                        break 'b_22b698;
                                    } else {
                                        break 'b_22b698;
                                    }
                                }
                                'b_22b6b0: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        break 'b_22b6b0;
                                    } else {
                                        break 'b_22b6b0;
                                    }
                                }
                                'b_22b6c8: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                                        break 'b_22b6c8;
                                    } else {
                                        break 'b_22b6c8;
                                    }
                                }
                                'b_22b6e0: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_22b6e0;
                                    } else {
                                        break 'b_22b6e0;
                                    }
                                }
                                'b_22b6f8: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                                        break 'b_22b6f8;
                                    } else {
                                        break 'b_22b6f8;
                                    }
                                }
                                'b_22b77c: {
                                    c.cycles += 33;
                                    c.lqc2(3, c.g[S4][0] as u32);
                                    c.lqc2(4, c.g[S5][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, c.g[S7][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, c.g[S6][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 20);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, c.g[S1][0] as u32);
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, c.g[S1][0] as u32);
                                        break 'b_22b77c;
                                    } else {
                                        break 'b_22b77c;
                                    }
                                }
                                'b_22b794: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x4));
                                        break 'b_22b794;
                                    } else {
                                        break 'b_22b794;
                                    }
                                }
                                'b_22b7ac: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                                        break 'b_22b7ac;
                                    } else {
                                        break 'b_22b7ac;
                                    }
                                }
                                'b_22b7c4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x10));
                                        break 'b_22b7c4;
                                    } else {
                                        break 'b_22b7c4;
                                    }
                                }
                                'b_22b7dc: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_22b7dc;
                                    } else {
                                        break 'b_22b7dc;
                                    }
                                }
                                'b_22b7f4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                                        break 'b_22b7f4;
                                    } else {
                                        break 'b_22b7f4;
                                    }
                                }
                                'b_22b878: {
                                    c.cycles += 33;
                                    c.lqc2(3, c.g[S4][0] as u32);
                                    c.lqc2(4, c.g[S5][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, c.g[S7][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, c.g[S6][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 21);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, c.g[S1][0] as u32);
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, c.g[S1][0] as u32);
                                        break 'b_22b878;
                                    } else {
                                        break 'b_22b878;
                                    }
                                }
                                'b_22b890: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x4));
                                        break 'b_22b890;
                                    } else {
                                        break 'b_22b890;
                                    }
                                }
                                'b_22b8a8: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                                        break 'b_22b8a8;
                                    } else {
                                        break 'b_22b8a8;
                                    }
                                }
                                'b_22b8c0: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x10));
                                        break 'b_22b8c0;
                                    } else {
                                        break 'b_22b8c0;
                                    }
                                }
                                'b_22b8d8: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_22b8d8;
                                    } else {
                                        break 'b_22b8d8;
                                    }
                                }
                                'b_22b8f0: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                                        break 'b_22b8f0;
                                    } else {
                                        break 'b_22b8f0;
                                    }
                                }
                                'b_22b974: {
                                    c.cycles += 33;
                                    c.lqc2(3, c.g[S4][0] as u32);
                                    c.lqc2(4, c.g[S5][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, c.g[S7][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, c.g[S6][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 21);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, c.g[S1][0] as u32);
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, c.g[S1][0] as u32);
                                        break 'b_22b974;
                                    } else {
                                        break 'b_22b974;
                                    }
                                }
                                'b_22b98c: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x4));
                                        break 'b_22b98c;
                                    } else {
                                        break 'b_22b98c;
                                    }
                                }
                                'b_22b9a4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                                        break 'b_22b9a4;
                                    } else {
                                        break 'b_22b9a4;
                                    }
                                }
                                'b_22b9bc: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x10));
                                        break 'b_22b9bc;
                                    } else {
                                        break 'b_22b9bc;
                                    }
                                }
                                'b_22b9d4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_22b9d4;
                                    } else {
                                        break 'b_22b9d4;
                                    }
                                }
                                'b_22b9ec: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                                        break 'b_22b9ec;
                                    } else {
                                        break 'b_22b9ec;
                                    }
                                }
                                'b_22ba70: {
                                    c.cycles += 33;
                                    c.lqc2(3, c.g[S4][0] as u32);
                                    c.lqc2(4, c.g[S5][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, c.g[S7][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, c.g[S6][0] as u32);
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 21);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, c.g[S1][0] as u32);
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, c.g[S1][0] as u32);
                                        break 'b_22ba70;
                                    } else {
                                        break 'b_22ba70;
                                    }
                                }
                                'b_22ba88: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x4));
                                        break 'b_22ba88;
                                    } else {
                                        break 'b_22ba88;
                                    }
                                }
                                'b_22baa0: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                                        break 'b_22baa0;
                                    } else {
                                        break 'b_22baa0;
                                    }
                                }
                                'b_22bab8: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x10));
                                        break 'b_22bab8;
                                    } else {
                                        break 'b_22bab8;
                                    }
                                }
                                'b_22bad0: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_22bad0;
                                    } else {
                                        break 'b_22bad0;
                                    }
                                }
                                'b_22bae8: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                                        break 'b_22bae8;
                                    } else {
                                        break 'b_22bae8;
                                    }
                                }
                                'b_22bb6c: {
                                    c.cycles += 33;
                                    c.lqc2(3, c.g[S4][0] as u32);
                                    c.lqc2(4, c.g[S5][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                                    c.lqc2(4, c.g[S7][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x110));
                                    c.lqc2(4, c.g[S6][0] as u32);
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.mfc1(3, 21);
                                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x100));
                                    c.qmtc2(3, 3);
                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xec));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, c.g[S1][0] as u32);
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, c.g[S1][0] as u32);
                                        break 'b_22bb6c;
                                    } else {
                                        break 'b_22bb6c;
                                    }
                                }
                                'b_22bb84: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x4));
                                        break 'b_22bb84;
                                    } else {
                                        break 'b_22bb84;
                                    }
                                }
                                'b_22bb9c: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x8));
                                    c.c_lt_s(1, 0);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                                        break 'b_22bb9c;
                                    } else {
                                        break 'b_22bb9c;
                                    }
                                }
                                'b_22bbb4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x10));
                                        break 'b_22bbb4;
                                    } else {
                                        break 'b_22bbb4;
                                    }
                                }
                                'b_22bbcc: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_22bbcc;
                                    } else {
                                        break 'b_22bbcc;
                                    }
                                }
                                'b_22bbe4: {
                                    c.cycles += 6;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.c_lt_s(0, 1);
                                    if c.fcc() {
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                                        break 'b_22bbe4;
                                    } else {
                                        break 'b_22bbe4;
                                    }
                                }
                                c.cycles += 54;
                                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
                                c.g[T0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                                c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8c));
                                c.g[A3][0] = c.g[SP][0];
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                                c.g[RA][0] = sx(0x0022bc00);
                                c.g[A0][0] = c.g[S0][0];
                                Callee {
                                    addr: 0x0022add8,
                                    f: ee::s05::Nash_GatherVisible,
                                }
                                .call(c, 0x0022bc00)?;
                                c.g[RA][0] = sx(0x0022bc08);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x00230640, 0x0022bc08)?;
                                c.g[RA][0] = sx(0x0022bc10);
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x38));
                                Callee {
                                    addr: 0x00229ba8,
                                    f: ee::s05::CrowdMan2d_RenderSprites,
                                }
                                .call(c, 0x0022bc10)?;
                                c.g[RA][0] = sx(0x0022bc18);
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3c));
                                call_ptr(c, 0x00344138, 0x0022bc18)?;
                                c.g[RA][0] = sx(0x0022bc20);
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                call_ptr(c, 0x00357c50, 0x0022bc20)?;
                                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                c.g[A2][0] = 0xfffffffffffffc1f;
                                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
                                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                                c.g[V0][0] = c.g[V0][0] | 0x80;
                                c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xcc));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x0022bc54);
                                c.g[A0][0] =
                                    sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x0022bc54)?;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[RA][0] = sx(0x0022bc60);
                                c.g[A1][0] = c.g[S0][0];
                                Callee {
                                    addr: 0x0022c078,
                                    f: ee::s05::GameModule_RenderModels,
                                }
                                .call(c, 0x0022bc60)?;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[RA][0] = sx(0x0022bc6c);
                                c.g[A1][0] = c.g[S0][0];
                                Callee {
                                    addr: 0x0022c708,
                                    f: ee::s05::GameModule_RenderFogParticles,
                                }
                                .call(c, 0x0022bc6c)?;
                                c.g[A2][0] = c.g[S3][0];
                                c.g[A0][0] = c.g[S2][0];
                                c.g[A1][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x0022bc80);
                                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                Callee {
                                    addr: 0x0022c790,
                                    f: ee::s05::GameModule_RenderLensFlares,
                                }
                                .call(c, 0x0022bc80)?;
                                c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                c.g[A3][0] = 0xfffffffffffffc1f;
                                c.g[A1][0] = c.g[S0][0];
                                c.g[A0][0] = c.g[S2][0];
                                c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0xe84));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                                c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                                c.g[V0][0] = c.g[V0][0] | 0x40;
                                c.g[RA][0] = sx(0x0022bca8);
                                c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                Callee {
                                    addr: 0x0022c620,
                                    f: ee::s05::GameModule_RenderBezierPatches,
                                }
                                .call(c, 0x0022bca8)?;
                                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x84));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                                c.g[V0][0] = (c.g[S3][0] < c.g[V0][0]) as u64;
                                if c.g[V0][0] != 0u64 {
                                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0022b1e0);
                                    }
                                    continue 'l_22b1e0;
                                } else {
                                    break 'b_22bcbc;
                                }
                            }
                        }
                    }
                    'b_22bd14: {
                        'b_22bcf8: {
                            c.cycles += 11;
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10d8));
                            c.g[V0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xb8));
                            c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xbc));
                            c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                            c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x0022bce0);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                            call_ptr(c, t, 0x0022bce0)?;
                            let t = (c.g[V0][0] as i64) < 0;
                            c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                            if t {
                                break 'b_22bcf8;
                            } else {
                                c.cycles += 4;
                                c.mtc1(2, 20);
                                c.cvt_s_w(20, 20);
                                let t = true;
                                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                                if t {
                                    break 'b_22bd14;
                                } else {
                                    break 'b_22bcf8;
                                }
                            }
                        }
                        c.cycles += 7;
                        c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                        c.g[V0][0] = c.g[V0][0] & 0x1;
                        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                        c.mtc1(2, 20);
                        c.cvt_s_w(20, 20);
                        c.add_s(20, 20, 20);
                        c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                        break 'b_22bd14;
                    }
                    'b_22bd50: {
                        'b_22bd3c: {
                            c.cycles += 6;
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x0022bd24);
                            c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x0022bd24)?;
                            let t = (c.g[V0][0] as i64) < 0;
                            c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                            if t {
                                break 'b_22bd3c;
                            } else {
                                c.cycles += 4;
                                c.mtc1(2, 15);
                                c.cvt_s_w(15, 15);
                                let t = true;

                                if t {
                                    break 'b_22bd50;
                                } else {
                                    break 'b_22bd3c;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[V0][0] = c.g[V0][0] & 0x1;
                        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                        c.mtc1(2, 15);
                        c.cvt_s_w(15, 15);
                        c.add_s(15, 15, 15);
                        break 'b_22bd50;
                    }
                    'b_22bef0: {
                        c.cycles += 81;
                        c.mtc1(0, 12);
                        c.g[A0][0] = c.g[S0][0];
                        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                        c.mov_s(14, 20);
                        c.mov_s(21, 12);
                        c.mov_s(13, 12);
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 23);
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x0022bd78);
                        c.g[A1][0] = 0x1;
                        call_ptr(c, t, 0x0022bd78)?;
                        c.g[S0][0] = 0xfffffffffffffc1f;
                        c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        c.g[A1][0] = 0u64;
                        c.g[AT][0] = 0x44200000;
                        c.mtc1(1, 14);
                        c.g[A2][0] = 0u64;
                        c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10d8));
                        c.mov_s(16, 21);
                        c.g[AT][0] = 0x43f00000;
                        c.mtc1(1, 15);
                        c.mov_s(17, 23);
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xd0));
                        c.mov_s(12, 21);
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xd4));
                        c.mov_s(13, 21);
                        c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x0022bdc0);
                        c.g[S1][0] = 0xffffffffffffff83;
                        call_ptr(c, t, 0x0022bdc0)?;
                        c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x51e4));
                        c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        c.g[A1][0] = 0x500000;
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xe60));
                        c.g[AT][0] = 0x40000000;
                        c.mtc1(1, 22);
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x10d8));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x110));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x114));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x0022bdec);
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x0022bdec)?;
                        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                        c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
                        c.g[V0][0] = c.g[V0][0] | 0x300;
                        c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                        c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                        c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
                        c.g[V0][0] = c.g[V0][0] | 0x14;
                        c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                        c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x30));
                        c.lwc1(1, (c.g[V1][0] as u32).wrapping_add(0x34));
                        c.mul_s(0, 0, 20);
                        c.mul_s(1, 1, 20);
                        c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x38));
                        c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x3c));
                        c.swc1(22, c.g[SP][0] as u32);
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                        c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(3, c.g[SP][0] as u32);
                        c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x2f));
                        c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x28));
                        c.swc1(23, c.g[SP][0] as u32);
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(7, c.g[SP][0] as u32);
                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                        c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x47));
                        c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x40));
                        c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x4f));
                        c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x48));
                        c.g[RA][0] = sx(0x0022be8c);
                        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xa4));
                        call_ptr(c, 0x002cc098, 0x0022be8c)?;
                        let t = c.g[V0][0] == 0u64;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        if t {
                            break 'b_22bef0;
                        } else {
                            c.cycles += 23;
                            c.g[RA][0] = sx(0x0022be9c);
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xa4));
                            call_ptr(c, 0x002cc350, 0x0022be9c)?;
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                            c.swc1(22, c.g[SP][0] as u32);
                            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x4));
                            c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                            c.ldr(6, c.g[SP][0] as u32);
                            c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x2f));
                            c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x28));
                            c.swc1(23, c.g[SP][0] as u32);
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc));
                            c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x7));
                            c.ldr(5, c.g[SP][0] as u32);
                            c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                            c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                            c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x47));
                            c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x40));
                            c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x4f));
                            c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                            break 'b_22bef0;
                        }
                    }
                    'b_22bfd8: {
                        c.cycles += 47;
                        c.g[V1][0] = 0x500000;
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1420));
                        c.ldl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                        c.ldr(5, c.g[V0][0] as u32);
                        c.ldl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                        c.ldr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                        c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                        c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                        c.sdr(5, c.g[A0][0] as u32);
                        c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                        c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                        c.sw((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                        c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
                        c.g[V0][0] = c.g[V0][0] | 0x300;
                        c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                        c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xe84));
                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                        c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
                        c.g[V0][0] = c.g[V0][0] | 0x14;
                        c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                        c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                        c.swc1(22, c.g[SP][0] as u32);
                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(3, c.g[SP][0] as u32);
                        c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x2f));
                        c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x28));
                        c.swc1(23, c.g[SP][0] as u32);
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(7, c.g[SP][0] as u32);
                        c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                        c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x47));
                        c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x40));
                        c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x4f));
                        c.sdr(2, (c.g[V1][0] as u32).wrapping_add(0x48));
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1450));
                        let t = c.g[V0][0] != 0u64;

                        if t {
                            break 'b_22bfd8;
                        } else {
                            c.cycles += 11;
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x24));
                            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x4));
                            c.swc1(21, c.g[SP][0] as u32);
                            c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                            c.ldr(6, c.g[SP][0] as u32);
                            c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x2f));
                            c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x28));
                            c.g[RA][0] = sx(0x0022bfd0);
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x48));
                            call_ptr(c, 0x00397df8, 0x0022bfd0)?;
                            c.g[RA][0] = sx(0x0022bfd8);
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                            call_ptr(c, 0x0030b4b8, 0x0022bfd8)?;
                            break 'b_22bfd8;
                        }
                    }
                    c.cycles += 21;
                    c.g[RA][0] = sx(0x0022bfe0);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    call_ptr(c, 0x002789c0, 0x0022bfe0)?;
                    c.g[RA][0] = sx(0x0022bfe8);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x94));
                    call_ptr(c, 0x001f31e0, 0x0022bfe8)?;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xa0));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0022c000);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0022c000)?;
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0xac));
                    c.cvt_s_w(0, 0);
                    c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x51e0));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x410));
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x0022c01c);
                    c.mul_s(12, 0, 12);
                    call_ptr(c, 0x00285bf8, 0x0022c01c)?;
                    c.g[RA][0] = sx(0x0022c024);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x21e4));
                    call_ptr(c, 0x002b5d78, 0x0022c024)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0xac), 0u64);
                    c.g[V0][0] = 0x1;
                    break 'b_22c02c;
                }
            }
        }
        c.cycles += 18;
        c.g[T4][0] = 0x83e0;
        c.g[T5][0] = sx((c.g[T4][0] as u32).wrapping_add(c.g[SP][0] as u32));
        c.lq(16, (c.g[T5][0] as u32).wrapping_sub(0x30));
        c.lq(17, (c.g[T5][0] as u32).wrapping_sub(0x40));
        c.lq(18, (c.g[T5][0] as u32).wrapping_sub(0x50));
        c.lq(19, (c.g[T5][0] as u32).wrapping_sub(0x60));
        c.lq(20, (c.g[T5][0] as u32).wrapping_sub(0x70));
        c.lq(21, (c.g[T5][0] as u32).wrapping_sub(0x80));
        c.lq(22, (c.g[T5][0] as u32).wrapping_sub(0x90));
        c.lq(23, (c.g[T5][0] as u32).wrapping_sub(0xa0));
        c.lq(30, (c.g[T5][0] as u32).wrapping_sub(0xb0));
        c.g[RA][0] = c.ld((c.g[T5][0] as u32).wrapping_sub(0xc0));
        c.lwc1(23, (c.g[T5][0] as u32).wrapping_sub(0x8));
        c.lwc1(22, (c.g[T5][0] as u32).wrapping_sub(0x10));
        c.lwc1(21, (c.g[T5][0] as u32).wrapping_sub(0x18));
        c.lwc1(20, (c.g[T5][0] as u32).wrapping_sub(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[T4][0] as u32));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::game::wscript::wscriptman::tests::oc429_install_fakes;

    use crate::difftest::elf_image;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::SP;

    pub(crate) use crate::game::ai::rider::tests::clear_2;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::heap_init_5 as heap_init;

    pub(crate) use crate::game::fe::fepopupmisc::tests::setup;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::w;

    pub(crate) use crate::game::sound::soundsys::tests::base_9 as base_4;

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

    #[test]
    fn crowdman2d_load_state_matches() {
        check(
            ee::s05::f_00229e58__generated,
            crowdman2d_load_state,
            8,
            &|c, seed| {
                let mut r = base_4(c, seed, 0x229e58, 2);
                let this = DATA;
                clear_2(c, this, 0x1000);
                let state = DATA + 0x800;
                clear_2(c, state, 0x100);
                let vt = vtable(c, &mut r, &[0x10]);
                w(c, state, vt);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = state as u64;
                for i in 0..128u32 {
                    w(c, SP - 0x250 + 4 * i, 0xffff_ffff);
                }
            },
        );
    }

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// A random float in [-range, range) as bits.
    pub(crate) fn f(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    // ------------------------------------------------------------ Nash pass

    /// `Nash_GatherVisible` input: the world at `this`, the eight roots
    /// (each present with probability 1/2; small octrees of level 11..12
    /// with empty instance / patch / effect lists), an occlusion manager
    /// with no views (`OcclusionMan_BuildVisible` takes its short path),
    /// the graphics object with a fake camera interface slot 43 and a world
    /// matrix. `Nash_CullNode` runs on the hand-written VU0 routines.
    pub(crate) fn gather_setup(c: &mut Cpu, r: &mut Rng) {
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_vu::vu::vu0lib::run);
        let this = DATA + 0x20000;
        let roots = DATA + 0x300;
        let occ = DATA + 0x600;
        let tables = DATA + 0x700;
        let gfx = DATA + 0x30000;
        let vt = DATA + 0x38000;
        c.bus.write32(GAME_GP - 0x854, gfx);
        c.bus.write32(gfx + 0x10d8, vt);
        let delta = (r.next_u32() as i16 as i32 % 64) & !3;
        c.bus.write16(vt + 0x158, delta as u16);
        c.bus.write32(vt + 0x15c, FAKE);
        for i in 0..16 {
            c.bus.write32(gfx + 0x5800 + 4 * i, f(r, 2.0));
        }
        // Stale list counts and patch counts (the pass clears them).
        for off in [0x94u32, 0x1098, 0x209c, 0x50a8, 0x7fc4] {
            c.bus.write32(this + off, r.next_u32() % 50);
        }
        c.bus.write32(occ + 4, 0);
        c.bus.write32(occ + 0x110, r.next_u32());
        c.bus.write32(tables, DATA + 0x800);
        let mut next = DATA + 0x10000;
        fn tree(c: &mut Cpu, r: &mut Rng, next: &mut u32, depth: u32) -> u32 {
            let node = *next;
            *next += 0x40;
            for k in 0..8 {
                let child = if depth > 0 && r.next_u32() % 2 == 0 {
                    tree(c, r, next, depth - 1)
                } else {
                    0
                };
                c.bus.write32(node + 4 * k, child);
            }
            node
        }
        for k in 0..8u32 {
            let cell = roots + 0x14 * k;
            let level = 11 + r.next_u32() % 2;
            c.bus.write32(cell, level);
            for a in 1..4u32 {
                c.bus
                    .write32(cell + 4 * a, ((r.next_u32() % 9) as i32 - 4) as u32);
            }
            let node = if r.next_u32() % 2 == 0 {
                tree(c, r, &mut next, level - 11)
            } else {
                0
            };
            c.bus.write32(cell + 0x10, node);
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(roots);
        c.g[A2][0] = sx(occ);
        c.g[A3][0] = r.next_u32() as u64;
        c.g[T0][0] = sx(tables);
    }

    #[test]
    fn nash_gather_visible_matches() {
        covered(
            ssx3_ee::s05::f_0022add8__generated,
            super::nash_gather_visible,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x6761_7468, 1);
                gather_setup(c, &mut r);
            },
        );
    }

    // ------------------------------------------------- CrowdMan2d_RenderSprites

    // ---------------------------------------------------- Nash_ClassifyPatches

    pub(crate) use crate::game::ai::ai::tests::OC414_SOUP;

    pub(crate) use crate::game::ai::ai::tests::oc414_env;

    /// `CrowdMan2d_InitSlot`: a model handle that resolves (a model block with a
    /// matrix) or not, several slot indices; the graphics vtable is the
    /// pointer soup, so the quad fetch is a fake call.
    #[test]
    fn crowd_man_2d_init_slot_matches() {
        check(
            ee::s05::f_00229910__generated,
            crowd_man_2d_init_slot,
            48,
            &|c, seed| {
                let mut r = machine(c, seed, 0x229910, 0);
                oc414_env(c);
                c.pc = 0x0022_9910;
                let this = DATA + 0x100;
                // The handle: low byte selects a table slot, high bits a
                // sub-entry; the model block is at `model`.
                let id = (seed % 3) | ((seed % 5) << 8);
                let model = DATA + 0x3000;
                let (g, h, x, y) = (DATA + 0x2000, DATA + 0x2100, DATA + 0x2200, DATA + 0x2300);
                c.bus.write32(GAME_GP + 0x16c8, g);
                c.bus.write32(g, h);
                if seed % 4 != 0 {
                    c.bus.write32(h + 8 + 4 * (id & 0xff), x);
                    c.bus.write32(x + 0x1c, y);
                    let z = if seed % 7 == 0 {
                        0
                    } else {
                        ((model >> 2) << 8) | 1
                    };
                    c.bus.write32(y + 4 * (id >> 8), z);
                }
                for k in 0..0x30u32 {
                    c.bus.write32(model + 4 * k, r.f32(100.0));
                }
                c.bus.write32(GAME_GP + 0x2a90, OC414_SOUP);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (seed % 8) as u64;
                c.g[A2][0] = id as u64;
            },
        );
    }

    use crate::difftest::fakes;

    /// Base of the fixtures: above the fakes' pointer range
    /// (`DATA..DATA + 0x40000`), so a callee writing through a fake's result
    /// cannot hit a fixture.
    pub(crate) const OC429_FX: u32 = DATA + 0x8_0000;

    /// Gate word of this module's callee fakes.
    pub(crate) const OC429_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC429_MAGIC: u32 = 0x0c42_9a11;

    /// Result queues of the faked callees: `[head, len, values: u64 x 30]`,
    /// 0x100 bytes per callee, in the order of `OC429_CALLEES`.
    pub(crate) const OC429_QUEUES: u32 = OC429_CTRL + 0x100;

    pub(crate) fn oc429_queue_base(addr: u32) -> u32 {
        let i = OC429_CALLEES
            .iter()
            .position(|&a| a == addr)
            .expect("callee without a fake");
        OC429_QUEUES + 0x100 * i as u32
    }

    /// The faked callee `addr` returns `values` (64-bit, in v0) from its next
    /// calls, then its default hashed pointer.
    pub(crate) fn oc429_force(c: &mut Cpu, addr: u32, values: &[u64]) {
        let q = oc429_queue_base(addr);
        c.bus.write32(q, 0);
        c.bus.write32(q + 4, values.len() as u32);
        for (i, v) in values.iter().enumerate() {
            c.bus.write64(q + 8 + 8 * i as u32, *v);
        }
    }

    /// Scrambled machine with the gated fakes on (and `pc` at `entry`);
    /// `calls` bounds the call index at which a fake may unwind.
    pub(crate) fn oc429_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc429_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.pc = entry;
        c.bus.write32(OC429_CTRL, OC429_MAGIC);
        r
    }

    pub(crate) fn oc429_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    pub(crate) fn oc429_gp(off: i32) -> u32 {
        (GAME_GP as i32 + off) as u32
    }

    pub(crate) const OC429_CALLEES: &[u32] = &[
        0x0010_f1c0,
        0x0014_4bc0,
        0x0014_dc80,
        0x0014_dd58,
        0x0015_4278,
        0x0015_4588,
        0x0015_6a60,
        0x0015_89b0,
        0x0015_8a50,
        0x0016_9340,
        0x0016_94a8,
        0x0016_94b8,
        0x0016_9cf8,
        0x0016_a458,
        0x0016_ad38,
        0x0026_d628,
        0x0026_e950,
        0x0027_2488,
        0x0027_29a8,
        0x0027_3938,
        0x0027_39b8,
        0x0027_43c8,
        0x0027_5718,
        0x0027_57f0,
        0x0027_5b98,
        0x0027_5cf8,
        0x0027_7450,
        0x0027_76e0,
        0x0027_7dd8,
        0x0027_97a0,
        0x0028_2338,
        0x0028_2bf0,
        0x0028_2c88,
        0x0028_2cb0,
        0x0028_3bb8,
        0x0028_3d28,
        0x0028_3d70,
        0x0030_9568,
        0x0031_7d70,
        0x0031_7e30,
        0x0031_7e50,
        0x0031_7e98,
        0x0031_8260,
        0x0031_82d8,
        0x0031_8448,
        0x0031_84e8,
        0x0031_9028,
        0x0031_90a8,
        0x0032_84b8,
        0x0032_8c20,
        0x0032_8f28,
        0x0035_81b8,
        0x003a_6c68,
        0x003a_6c98,
        0x003a_9800,
        0x003e_2580,
        0x003e_6448,
        0x0041_66f4,
        0x0041_aa88,
    ];

    /// `SSXApp_ParseCommandLine`: 1..5 arguments of every kind (`-track`,
    /// `-username`, `-password`, `-realfe`, `-nohud`, `-autolobby`, an unknown
    /// option, a plain word), options missing their value, the track path
    /// with and without a separator or an extension. The `cBXString`
    /// constructor / assignments and `strcasecmp` are fakes (`strcasecmp` with
    /// forced results: the test walks the argument list as the function does
    /// to queue them); the separator searches run for real.
    #[test]
    fn ssx_app_parse_command_line_matches() {
        covered(
            ee::s05::f_00227bf0__generated,
            ssx_app_parse_command_line,
            200,
            &|c, seed| {
                let mut r = oc429_machine(c, seed, 0x227bf0, 24, 0x0022_7bf0);
                let this = OC429_FX + 0x400;
                let argv = OC429_FX + 0x2000;
                let argc = 1 + (r.next_u32() % 5);
                // Kind per argument: 0 track, 1 username, 2 password, 3 realfe,
                // 4 nohud, 5 autolobby, 6 unknown option, 7 plain word.
                let kinds: Vec<u32> = (0..argc).map(|_| r.next_u32() % 8).collect();
                for i in 0..argc {
                    let s = OC429_FX + 0x2100 + 0x10 * i;
                    oc429_w(c, argv + 4 * i, s);
                    let dash = kinds[i as usize] != 7;
                    c.bus.write8(s, if dash { b'-' } else { b'a' });
                    c.bus.write8(s + 1, b'x');
                    c.bus.write8(s + 2, 0);
                }
                let mut strcmp: Vec<u64> = vec![];
                let mut i = 1;
                while i < argc {
                    let k = kinds[i as usize];
                    if k != 7 {
                        // strcasecmp: 1 for each option before the match, then 0.
                        for opt in 0..6u32 {
                            if opt == k {
                                strcmp.push(0);
                                break;
                            }
                            strcmp.push(1);
                        }
                        match k {
                            0 => {
                                i += 1;
                                if i >= argc {
                                    break;
                                }
                            }
                            1 | 2 => {
                                i += 1;
                                if i >= argc {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    i += 1;
                }
                oc429_force(c, 0x0041_aa88, &strcmp);
                // The track string object at the frame base (sp = SP - 0xc0):
                // its character data pointer (length word in front). The
                // `cBXString` search functions run for real on it; the
                // constructor is a fake, so the string is whatever is here.
                let text: &[u8] = [
                    &b"dir/trk.ext\0"[..],
                    &b"a\\b\\c.d\0"[..],
                    &b"c:foo\0"[..],
                    &b"plain\0"[..],
                    &b"x.y/z.w:v\0"[..],
                    &b".hidden\0"[..],
                ][(seed % 6) as usize];
                c.bus.write32(crate::difftest::SP - 0xc0, OC429_FX + 0x1000);
                oc429_w(c, OC429_FX + 0x1000 - 8, text.len() as u32 - 1);
                for (k, b) in text.iter().enumerate() {
                    c.bus.write8(OC429_FX + 0x1000 + k as u32, *b);
                }
                oc429_w(c, this + 0x64, r.next_u32() % 2);
                oc429_w(c, this + 0x60, r.next_u32());
                oc429_w(c, this + 0x74, r.next_u32());
                c.g[A0][0] = this as u64;
                c.g[A1][0] = argc as u64;
                c.g[A2][0] = argv as u64;
            },
        );
    }

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes::fake;
    use crate::difftest::RA as DT_RA;
    use ssx3_ee_rt::funcs::register_functions;
    use ssx3_ee_rt::funcs::FnEntry;

    /// Gate of the callee fakes (otherwise the body they replaced runs).
    pub(crate) const OC671_CTRL: u32 = DATA + 0x000e_4000;

    pub(crate) const OC671_MAGIC: u32 = 0x494d_5036;

    /// Call index at which the `operator_new_named` fake returns 0.
    pub(crate) const OC671_ZERO_AT: u32 = DATA + 0x000e_4004;

    pub(crate) const OC671_PATH: u32 = DATA + 0x2000;

    /// A gated fake for one callee slot: logs the call and returns.
    macro_rules! oc671_fake {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC671_CTRL) != OC671_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let n = c.bus.read32(fakes::LOG_COUNT);
                fakes::fake_call(c, $addr);
                if $addr == 0x0031_7e30 && n == c.bus.read32(OC671_ZERO_AT) {
                    c.g[V0][0] = 0;
                }
            }
        };
    }

    oc671_fake!(
        oc671_f_new,
        OC671_PREV_NEW,
        0x0031_7e30,
        ee::s10::f_00317e30__generated
    );

    oc671_fake!(
        oc671_f_alloc,
        OC671_PREV_ALLOC,
        0x0031_7d70,
        ee::s10::f_00317d70__generated
    );

    oc671_fake!(
        oc671_f_free,
        OC671_PREV_FREE,
        0x0031_7e98,
        ee::s10::f_00317e98__generated
    );

    oc671_fake!(
        oc671_f_init,
        OC671_PREV_INIT,
        0x0032_0ca0,
        ee::s10::f_00320ca0__generated
    );

    oc671_fake!(
        oc671_f_parser,
        OC671_PREV_PARSER,
        0x0032_0db0,
        ee::s10::f_00320db0__generated
    );

    oc671_fake!(
        oc671_f_compile,
        OC671_PREV_COMPILE,
        0x0032_0e18,
        ee::s10::f_00320e18__generated
    );

    oc671_fake!(
        oc671_f_purge,
        OC671_PREV_PURGE,
        0x0032_0f10,
        ee::s10::f_00320f10__generated
    );

    oc671_fake!(
        oc671_f_process,
        OC671_PREV_PROCESS,
        0x0032_6078,
        ee::s10::f_00326078__generated
    );

    pub(crate) fn oc671_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc671_f_new,
            &OC671_PREV_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc671_f_alloc,
            &OC671_PREV_ALLOC,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc671_f_free,
            &OC671_PREV_FREE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320CA0),
            oc671_f_init,
            &OC671_PREV_INIT,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320DB0),
            oc671_f_parser,
            &OC671_PREV_PARSER,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320E18),
            oc671_f_compile,
            &OC671_PREV_COMPILE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320F10),
            oc671_f_purge,
            &OC671_PREV_PURGE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00326078),
            oc671_f_process,
            &OC671_PREV_PROCESS,
        );
    }

    /// `InputMap_LoadFromFile(self, path)`: loads the input map file (205
    /// bindings) through the preprocessor, allocates and compiles the map.
    /// `InputPreproc_Run` runs for real; the file reader and every allocator
    /// and map call is a gated fake. Fixture: a path with or without a
    /// directory part, a zero text pointer (no free) on some seeds, and
    /// unwinds at random calls.
    #[test]
    fn oc671_input_map_load_from_file_matches() {
        oc671_install_fakes();
        check(
            ee::s05::f_00226b60__generated,
            oc671_input_map_load_from_file,
            90,
            &|c, seed| {
                let _ = fakes::machine(c, seed, 0x0671_0000, 215);
                c.pc = 0x0022_6b60;
                c.bus.write32(OC671_CTRL, OC671_MAGIC);
                // The 3rd allocation call of the preprocessor is the text copy
                // (new #0, ProcessFile #1, new #2); zero it on every 3rd seed.
                let zero = if seed % 3 == 0 { 2 } else { u32::MAX };
                c.bus.write32(OC671_ZERO_AT, zero);
                let path: &[u8] = if seed % 2 == 0 {
                    b"data/input/ssx.map\0"
                } else {
                    b"ssx.map\0"
                };
                c.bus.write_bytes(OC671_PATH, path);
                c.g[A0][0] = sx(DATA + 0x3000);
                c.g[A1][0] = sx(OC671_PATH);
            },
        );
    }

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

    /// `GameModule_Render` against the generated body: random arenas, every callee faked.
    #[test]
    fn game_module_render_matches() {
        crate::difftest::check(
            ee::s05::f_0022b008__generated,
            game_module_render,
            48,
            &|c, seed| oc1468_setup(c, seed),
        );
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

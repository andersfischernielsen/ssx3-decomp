//! `src/object/railmodifier.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::ai::computer::sd;
pub(crate) use crate::game::be::beintnetwork::ldl;
pub(crate) use crate::game::be::beintnetwork::sdl;

pub(crate) use crate::game::fe::fepopup::at as at_3;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw_4;
pub(crate) use crate::game::fe::fepopup::sh;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw;

pub(crate) use crate::game::visualfx::worldlightman::DELETE;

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
    (
        0x0036_4360,
        defer_man_emit_default_state,
        "DeferMan_EmitDefaultState",
    ),
    (
        0x0036_3c20,
        defer_man_emit_state_change,
        "DeferMan_EmitStateChange",
    ),
    (0x0035_da70, roller_modifier_ctor, "RollerModifier_ctor"),
    (
        0x0035_edc8,
        roller_modifier_collide,
        "RollerModifier_CollideWorld",
    ),
    (
        0x0036_3490,
        ps2_graphics_man_render_frame,
        "PS2GraphicsMan_RenderFrame",
    ),
];

/// The matrix record table of `DeferMan_InternMatrixRecord`.
pub(crate) mod matrix {}

// ---------------------------------------------------------------- UV scroll

/// `UVScrollModifier` fields.
pub(crate) mod uv {}

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::fe::fepopup::callee::C003625C0;
    pub(crate) use crate::game::fe::fepopup::callee::C003626D8;
    pub(crate) use crate::game::fe::fepopup::callee::C003627A8;
    pub(crate) use crate::game::fe::fepopup::callee::C00364CD0;

    pub(crate) use crate::game::fe::fepopup::callee::C00362478;
    pub(crate) use crate::game::fe::fepopup::callee::C00362660;
}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// UV scroll modifier.

// ---------------------------------------------------------------------------
// AnimObject / AnimDelta destructors.

// ---------------------------------------------------------------------------
// World objects.

/// Direct callees of `RollerModifier_Update`.
mod roller_callee {}

/// `RollerModifier` fields used by the update.
mod roller {}

// ---------------------------------------------------------------------------
// SyncProcess_IdLessEqual.

// ---------------------------------------------------------------------------
// DeferMan_ComputeSortKey.

// ---------------------------------------------------------------------------
// The "reset the vtable, then delete when asked" destructor shape.

/// `*(void**)((char*)self + DISP) = VTABLE; if (flags & 1) operator delete(self);`
/// — the body of the seventeen object/table destructors below. The `0x490000`
/// page is loaded into `v0` first (the literal the compiler shared across the
/// object files), then the final vtable address.
pub(crate) fn reset_vtable_and_delete(c: &mut Cpu, ret: u32, vtable: u32, disp: u32) -> Flow {
    c.cycles += 7;
    c.g[V0][0] = 0x0049_0000;
    let frame = Frame::open(c, 0x10);
    c.g[V0][0] = sx(vtable);
    frame.save_ra(c, 0);
    c.g[A1][0] &= 0x1;
    let keep = c.g[A1][0] == 0;
    Addr(r32(c, A0).wrapping_add(disp)).sw(c, c.g[V0][0]);
    if !keep {
        c.cycles += 2;
        call_ptr(c, DELETE, ret)?;
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// IntcTable_Vu1Handler.

// ---------------------------------------------------------------------------
// Interrupts and textures.

// ---------------------------------------------------------------------------
// Graphics (s12).

// ---------------------------------------------------------------------------
// Processes, rail modifiers and anim objects.

// ---------------------------------------------------------------------------
// Objects, audio and script.

// ---------------------------------------------------------------------------
// Texture flip modifier.

// ---------------------------------------------------------------------------
// Interrupts, VRAM and graphics.

// ---------------------------------------------------------------------------
// Replay, audio, INI, mission scan, lobby and widget hooks.

// ---------------------------------------------------------------------------
// Modifiers and misc leaf-ish helpers.

// ---------------------------------------------------------------------------
// Roller modifier.

// ---------------------------------------------------------------------------
// Heap, parser and engine teardown.

// ---------------------------------------------------------------------------
// Roller modifier.

// ---------------------------------------------------------------------------
// Vram heap.

// ---------------------------------------------------------------------------
// Tex-flip modifier.

// ---------------------------------------------------------------------------
// Functions.

// ---------------------------------------------------------------------------
// Rail roller modifier.

/// `void func_00364360(void* self, void** pp)` (0x364360): emit the default
/// render state: a state packet from the GS state word, the alpha, clamp,
/// zbuffer and test packets for both passes, and the finishing packet.
pub fn defer_man_emit_default_state(c: &mut Cpu) {
    let frame = Frame::open(c, 0x90);
    c.cycles += 16;
    c.g[A2][0] = 0xffffffffffffffff;
    frame.save(c, S2, 0x60);
    c.g[V1][0] = sx(at_3(c, SP, 0x10));
    frame.save(c, S3, 0x50);
    c.g[S2][0] = c.g[A1][0];
    frame.save(c, S4, 0x40);
    c.g[A1][0] = 0u64;
    frame.save(c, S1, 0x70);
    c.g[S4][0] = c.g[A0][0];
    frame.save(c, S0, 0x80);
    c.g[A0][0] = c.g[SP][0];
    frame.save_ra(c, 0x30);
    c.g[S1][0] = sx(at_3(c, SP, 0x20));
    c.g[S3][0] = lw_4(c, at_3(c, GP, 0x2a90));
    'l_3643a0: loop {
        c.cycles += 7;
        sh(c, r32(c, V1), c.g[A2][0]);
        c.g[A1][0] = sx(at_3(c, A1, 0x1));
        c.g[V0][0] = (c.g[A1][0] < 0x2u64) as u64;
        let t = c.g[V0][0] != 0u64;
        c.g[V1][0] = sx(at_3(c, V1, 0x2));
        if t {
            if event_due(c) {
                deliver_event_here(c, 0x003643a0);
            }
            continue 'l_3643a0;
        } else {
            c.cycles += 126;
            c.g[A1][0] = 0u64;
            c.g[RA][0] = sx(0x003643c8);
            c.g[A2][0] = 0x10;
            if call_ptr(c, 0x00416210, 0x003643c8).is_err() {
                return;
            }
            c.g[S0][0] = 0xf0000;
            c.g[A0][0] = lw_4(c, r32(c, S2));
            c.g[V0][0] = 0x500000;
            c.g[T0][0] = sx(at_3(c, V0, 0x1420));
            ldl(c, 5, r32(c, T0));
            ldl(c, 6, at_3(c, T0, 0x8));
            c.g[A3][0] = lw_4(c, at_3(c, T0, 0x10));
            sdl(c, 5, r32(c, SP));
            sdl(c, 6, at_3(c, SP, 0x8));
            sw(c, at_3(c, SP, 0x10), c.g[A3][0]);
            c.g[V1][0] = 0x10000000;
            c.g[V1][0] = c.g[V1][0] | 0x1;
            sd(c, r32(c, A0), c.g[V1][0]);
            c.g[A1][0] = 0x8000;
            c.g[A1][0] = c.g[A1][0] << 45;
            c.g[T1][0] = 0x3fff0000;
            c.g[T0][0] = c.g[S2][0];
            c.g[V1][0] = lw_4(c, r32(c, S2));
            c.g[T1][0] = c.g[T1][0] | 0xffff;
            c.g[A0][0] = c.g[S4][0];
            c.g[A2][0] = 0u64;
            sd(c, at_3(c, V1, 0x8), 0u64);
            c.g[S0][0] = c.g[S0][0] | 0xf000;
            c.g[V0][0] = lw_4(c, r32(c, S2));
            sd(c, at_3(c, V0, 0x10), 0u64);
            c.g[V1][0] = lw_4(c, r32(c, S2));
            sd(c, at_3(c, V1, 0x18), c.g[A1][0]);
            c.g[A1][0] = lw_4(c, r32(c, SP));
            c.g[V0][0] = lw_4(c, r32(c, S2));
            c.g[A3][0] = lw_4(c, at_3(c, SP, 0xc));
            c.g[A1][0] = c.g[A1][0] & 0x3c0;
            c.g[V0][0] = sx(at_3(c, V0, 0x20));
            c.g[A1][0] = sx(r32(c, A1) >> 6);
            c.g[A3][0] = c.g[A3][0] & c.g[T1][0];
            c.g[RA][0] = sx(0x00364468);
            sw(c, r32(c, S2), c.g[V0][0]);
            if callee::C00364CD0.call(c, 0x00364468).is_err() {
                return;
            }
            c.g[V1][0] = lw_4(c, r32(c, S2));
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = lw_4(c, r32(c, SP));
            c.g[A2][0] = 0u64;
            c.g[V0][0] = sx(at_3(c, V1, 0x30));
            sw(c, at_3(c, SP, 0x20), 0u64);
            c.g[A1][0] = c.g[A1][0] & 0xc;
            sw(c, at_3(c, SP, 0x24), c.g[V0][0]);
            sw(c, at_3(c, SP, 0x28), c.g[V1][0]);
            c.g[RA][0] = sx(0x00364494);
            c.g[A1][0] = sx(r32(c, A1) >> 2);
            if callee::C003625C0.call(c, 0x00364494).is_err() {
                return;
            }
            c.g[A1][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = lw_4(c, r32(c, SP));
            c.g[A3][0] = 0u64;
            c.g[A1][0] = c.g[A1][0] & 0x7c;
            c.g[A2][0] = sx(r32(c, A2) >> 12);
            c.g[A1][0] = sx(r32(c, A1) >> 2);
            c.g[RA][0] = sx(0x003644b8);
            c.g[A2][0] = c.g[A2][0] & 0xff;
            if callee::C00362478.call(c, 0x003644b8).is_err() {
                return;
            }
            c.g[A3][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = lw_4(c, at_3(c, S3, 0x5a80));
            c.g[T0][0] = 0u64;
            c.g[A2][0] = lw_4(c, at_3(c, S3, 0x5a40));
            c.g[A3][0] = sx(r32(c, A3) >> 22);
            c.g[RA][0] = sx(0x003644d8);
            c.g[A3][0] = c.g[A3][0] & 0x1;
            if callee::C00362660.call(c, 0x003644d8).is_err() {
                return;
            }
            c.g[A2][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[T0][0] = 0u64;
            c.g[A0][0] = c.g[S1][0];
            c.g[A3][0] = c.g[A2][0] & c.g[S0][0];
            c.g[A1][0] = sx(r32(c, A2) >> 23);
            c.g[A2][0] = sx(r32(c, A2) >> 20);
            c.g[A3][0] = sx(r32(c, A3) >> 12);
            c.g[A1][0] = c.g[A1][0] & 0x3;
            c.g[RA][0] = sx(0x00364500);
            c.g[A2][0] = c.g[A2][0] & 0x3;
            if callee::C003626D8.call(c, 0x00364500).is_err() {
                return;
            }
            c.g[A1][0] = lw_4(c, r32(c, SP));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = 0x1;
            c.g[A1][0] = c.g[A1][0] & 0x30;
            c.g[RA][0] = sx(0x00364518);
            c.g[A1][0] = sx(r32(c, A1) >> 4);
            if callee::C003625C0.call(c, 0x00364518).is_err() {
                return;
            }
            c.g[A1][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = lw_4(c, r32(c, SP));
            c.g[A3][0] = 0x1;
            c.g[A1][0] = c.g[A1][0] & 0xf80;
            c.g[A2][0] = sx(r32(c, A2) >> 20);
            c.g[A1][0] = sx(r32(c, A1) >> 7);
            c.g[RA][0] = sx(0x0036453c);
            c.g[A2][0] = c.g[A2][0] & 0xff;
            if callee::C00362478.call(c, 0x0036453c).is_err() {
                return;
            }
            c.g[A3][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = lw_4(c, at_3(c, S3, 0x5a40));
            c.g[T0][0] = 0x1;
            c.g[A1][0] = lw_4(c, at_3(c, S3, 0x5a80));
            c.g[A3][0] = sx(r32(c, A3) >> 23);
            c.g[RA][0] = sx(0x0036455c);
            c.g[A3][0] = c.g[A3][0] & 0x1;
            if callee::C00362660.call(c, 0x0036455c).is_err() {
                return;
            }
            c.g[A2][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[T0][0] = 0x1;
            c.g[S0][0] = c.g[A2][0] & c.g[S0][0];
            c.g[A1][0] = sx(r32(c, A2) >> 25);
            c.g[A2][0] = sx(r32(c, A2) >> 22);
            c.g[A3][0] = sx(r32(c, S0) >> 12);
            c.g[A1][0] = c.g[A1][0] & 0x3;
            c.g[RA][0] = sx(0x00364584);
            c.g[A2][0] = c.g[A2][0] & 0x3;
            if callee::C003626D8.call(c, 0x00364584).is_err() {
                return;
            }
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x00364594);
            c.g[A2][0] = 0x1;
            if callee::C003627A8.call(c, 0x00364594).is_err() {
                return;
            }
            frame.restore(c, S0, 0x80);
            frame.restore(c, S1, 0x70);
            frame.restore(c, S2, 0x60);
            frame.restore(c, S3, 0x50);
            frame.restore(c, S4, 0x40);
            c.g[RA][0] = ld(c, at_3(c, SP, 0x30));
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx(at_3(c, SP, 0x90));
            c.pc = t;
            return;
        }
    }
}

pub(crate) mod uv_scroll {}

pub(crate) mod oc230_defer {}

// ---------------------------------------------------------------------------
// TexMan_ResetUsageTable (0x3666f8)

// ---------------------------------------------------------------------------
// PositionModifier_GetMatrix (0x361940)

// ------------------------------------------------ RailModifier_UpdateBounds

// ---------------------------------------------------------------------------
// ModObj_GetMatrices (0x361098)

// ---------------------------------------------------------------------------
// VramHeap_NodesFromScratchpad (railmodifier.cpp).

// ------------------------------------------------ VramHeap_NodesToScratchpad

// ---------------------------------------------------------------------------
// UVScrollModifier_Save (0x35fd98)

// ---------------------------------------------------------------------------
// ModifierBlock_FreeTransform (0x3530d0)

// ---------------------------------------------------------------------------
// ModifierBlock_FreeBoost (0x353188).

// ---------------------------------------------------------------------------
// SyncProcess_IdEquals (0x360840)

// ---------------------------------------------------------------------------
// ModifierBlock_FreeTexFlip (0x353150)

// ----------------------------------------------- ModifierBlock_FreeUVScroll

// ---------------------------------------------------------------------------
// RailModifier_BuildRailNodes (0x35c0e8)

// ---------------------------------------------------------------------------
// Object_v01 (0x361038)

// ---------------------------------------------------------------------------
// IntersectInfo_dtor_2 (0x361290)

// ---------------------------------------------------------------------------
// IntersectInfo_ResetMatrix (0x3612c0)

// ---------------------------------------------------------------------------
// Particle_v01 (0x361d50)

// ---------------------------------------------------- SplineModifier_v01

// ---------------------------------------------------------------------------
// Debounce_v01 (0x3614d0)

// ---------------------------------------------------------------------------
// RestoreNode_dtor (0x360ab8)

// ---------------------------------------------------------------------------
// RailModifier_FindClosestPoint (0x35c698)

// --------------------------------------------- RailModifier_GetWorldMatrix

/// A guest address for one of the body's memory operations: absolute, or
/// relative to the stack pointer after the prologue.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) enum WoMem {
    Abs(u32),
    Sp(u32),
    Gp(u32),
}

/// One step of the static-init body, in the generated order. Registers are
/// the generated body's values: a constant (`Gpr`), or the stack pointer plus
/// an offset (`GprSp`). Float literals come from the literal pool at
/// `gp - off` (`Lit`), so the test's pool contents decide the stored bits.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) enum WoOp {
    Gpr(usize, u64),
    GprSp(usize, u32),
    GprGp(usize, u32),
    Fpr(usize, u32),
    Lit(usize, u32),
    Lwc1(usize, WoMem),
    Swc1(usize, WoMem),
    Sw(WoMem, u64),
    Ldl(usize, WoMem),
    Ldr(usize, WoMem),
    Sdl(usize, WoMem),
    Sdr(usize, WoMem),
}

// Calls made with `call_ptr` (the original's `call_indirect`).

// Direct calls (the original's `jal`).

/// The callees of the state emitter, each reached through its override slot.
pub(crate) const CHG_MATERIAL_SETUP: Callee = Callee {
    addr: 0x0036_4cd0,
    f: ee::s12::DeferMan_EmitMaterialSetup,
};

pub(crate) const CHG_SCISSOR: Callee = Callee {
    addr: 0x0036_23d8,
    f: ee::s12::GsPkt_AddScissor,
};

pub(crate) const CHG_ZBUF: Callee = Callee {
    addr: 0x0036_2660,
    f: ee::s12::GsPkt_AddZbuf,
};

pub(crate) const CHG_TEST: Callee = Callee {
    addr: 0x0036_26d8,
    f: ee::s12::GsPkt_AddTest,
};

pub(crate) const CHG_CLAMP: Callee = Callee {
    addr: 0x0036_25c0,
    f: ee::s12::GsPkt_AddClamp,
};

pub(crate) const CHG_ALPHA: Callee = Callee {
    addr: 0x0036_2478,
    f: ee::s12::GsPkt_AddAlpha,
};

pub(crate) const CHG_FINISH: Callee = Callee {
    addr: 0x0036_27a8,
    f: ee::s12::GsPkt_Finish,
};

/// `void DeferMan_EmitStateChange(DeferMan* self, u32* state, int layer,
/// void** pp)` (0x363c20): writes the packets that take the GS state from the
/// last emitted one (the context block at `self + 0x68000`) to `state`. The
/// material setup comes first (mode 0 when the material changed, mode 1 when
/// only the layer changed, mode 2 when the key word changed), then one
/// scissor, zbuffer, test, clamp and alpha packet for each field that
/// differs, then the finish packet. `state` becomes the last state.
pub fn defer_man_emit_state_change(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x80);
        c.cycles += 32;
        c.g[V1][0] = 0x1000_0001;
        frame.save(c, S1, 0x60);
        frame.save(c, S3, 0x40);
        c.g[S1][0] = c.g[A2][0];
        frame.save(c, S4, 0x30);
        c.g[S3][0] = c.g[A1][0];
        frame.save(c, S5, 0x20);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S0, 0x70);
        c.g[S5][0] = c.g[A3][0];
        frame.save(c, S2, 0x50);
        c.g[A3][0] = 0x8000u64 << 45;
        frame.save_ra(c, 0x10);

        // The packet header: the GIF tag 0x10000001 at the write pointer, two
        // zero quadwords, the A+D tag 0x1000000000000000 at +0x18, and the
        // write pointer moved by 0x20.
        c.g[V0][0] = c.lw(r32(c, S5));
        c.sd(r32(c, V0), c.g[V1][0]);
        c.g[V0][0] = c.lw(r32(c, S5));
        c.sd(r32(c, V0).wrapping_add(0x8), 0);
        c.g[V1][0] = c.lw(r32(c, S5));
        c.sd(r32(c, V1).wrapping_add(0x10), 0);
        c.g[A0][0] = c.lw(r32(c, S5));
        c.sd(r32(c, A0).wrapping_add(0x18), c.g[A3][0]);
        c.g[V0][0] = c.lw(r32(c, S5));
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x20));
        c.sw(r32(c, S5), c.g[V0][0]);

        material_section(c)?;
        scissor_section(c)?;
        zbuf_section(c)?;
        test_section(c)?;
        clamp_wrap_s(c)?;
        alpha_wrap_7c(c)?;
        clamp_wrap_t(c)?;
        alpha_wrap_f80(c)?;

        // The last state becomes `state` (a 128-bit unaligned copy of its
        // first quadword, then the words at +0x10), then the finish packet.
        c.cycles += 25;
        c.g[A1][0] = c.g[S5][0];
        c.g[V0][0] = c.g[V0][0] | 0x8000;
        c.g[A0][0] = c.g[SP][0];
        c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.ldl(V1, r32(c, S3).wrapping_add(0x7));
        c.ldr(V1, r32(c, S3));
        c.ldl(A3, r32(c, S3).wrapping_add(0xf));
        c.ldr(A3, r32(c, S3).wrapping_add(0x8));
        c.g[T0][0] = c.lw(r32(c, S3).wrapping_add(0x10));
        c.sdl(V1, r32(c, V0).wrapping_add(0x1caf));
        c.sdr(V1, r32(c, V0).wrapping_add(0x1ca8));
        c.sdl(A3, r32(c, V0).wrapping_add(0x1cb7));
        c.sdr(A3, r32(c, V0).wrapping_add(0x1cb0));
        c.sw(r32(c, V0).wrapping_add(0x1cb8), c.g[T0][0]);
        c.g[A2][0] = 0x1;
        CHG_FINISH.call(c, 0x0036_402c)?;

        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore(c, S5, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The material block: the material index is bits 6..9 of the state's first
/// word. Nothing happens for material 0. Otherwise the last material key
/// (`+0x69cbc`) and layer (`+0x69cc0`) decide which of the three setup modes
/// runs.
pub(crate) fn material_section(c: &mut Cpu) -> Flow {
    'b_363d7c: {
        c.g[V1][0] = c.lw(r32(c, S3));
        c.g[V1][0] = c.g[V1][0] & 0x3c0;
        c.g[A2][0] = sx(r32(c, V1) >> 6);
        let t = c.g[A2][0] == 0u64;
        c.g[V1][0] = 0x6_0000;
        if t {
            break 'b_363d7c;
        }
        'b_363d44: {
            'b_363d04: {
                c.cycles += 10;
                c.g[A0][0] = 0x3fff_0000;
                c.g[V1][0] = c.g[V1][0] | 0x9ca8;
                c.g[A1][0] = c.lw(r32(c, S3).wrapping_add(0xc));
                c.g[V1][0] = sx(r32(c, S4).wrapping_add(r32(c, V1)));
                c.g[A0][0] = c.g[A0][0] | 0xffff;
                c.g[V0][0] = c.lw(r32(c, V1));
                c.g[V0][0] = c.g[V0][0] & 0x3c0;
                c.g[V0][0] = sx(r32(c, V0) >> 6);
                let t = c.g[V0][0] == c.g[A2][0];
                c.g[S0][0] = c.g[A1][0] & c.g[A0][0];
                if t {
                    break 'b_363d04;
                }
                // Mode 0: the material changed.
                c.cycles += 15;
                c.g[V0][0] = 0x6_0000;
                c.g[A0][0] = c.g[S4][0];
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[A2][0] = 0u64;
                c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
                c.g[A3][0] = c.g[S0][0];
                c.sw(r32(c, V0).wrapping_add(0x1cbc), c.g[S0][0]);
                c.g[T0][0] = c.g[S5][0];
                c.sw(r32(c, V0).wrapping_add(0x1cc0), c.g[S1][0]);
                c.g[A1][0] = c.lw(r32(c, S3));
                c.g[A1][0] = c.g[A1][0] & 0x3c0;
                c.g[A1][0] = sx(r32(c, A1) >> 6);
                CHG_MATERIAL_SETUP.call(c, 0x0036_3cfc)?;
                c.g[V0][0] = 0x6_0000;
                break 'b_363d44;
            }
            'b_363d40: {
                // Mode 1: the material kept, the layer changed.
                c.cycles += 6;
                c.g[V0][0] = 0x6_0000;
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
                c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x1cc0));
                let t = c.g[S1][0] == c.g[V1][0];
                c.g[A0][0] = c.g[S4][0];
                if t {
                    break 'b_363d40;
                }
                c.cycles += 9;
                c.sw(r32(c, V0).wrapping_add(0x1cbc), c.g[S0][0]);
                c.sw(r32(c, V0).wrapping_add(0x1cc0), c.g[S1][0]);
                c.g[A2][0] = 0x1;
                c.g[A3][0] = c.g[S0][0];
                c.g[T0][0] = c.g[S5][0];
                c.g[A1][0] = c.lw(r32(c, S3));
                c.g[A1][0] = c.g[A1][0] & 0x3c0;
                c.g[A1][0] = sx(r32(c, A1) >> 6);
                CHG_MATERIAL_SETUP.call(c, 0x0036_3d40)?;
                break 'b_363d40;
            }
            c.cycles += 1;
            c.g[V0][0] = 0x6_0000;
        }
        // Mode 2: the key word changed.
        c.cycles += 5;
        c.g[V0][0] = c.g[V0][0] | 0x8000;
        c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x1cbc));
        let t = c.g[V1][0] == c.g[S0][0];
        c.g[A3][0] = c.g[S0][0];
        if t {
            break 'b_363d7c;
        }
        c.cycles += 9;
        c.sw(r32(c, V0).wrapping_add(0x1cc0), c.g[S1][0]);
        c.sw(r32(c, V0).wrapping_add(0x1cbc), c.g[S0][0]);
        c.g[A0][0] = c.g[S4][0];
        c.g[A2][0] = 0x2;
        c.g[T0][0] = c.g[S5][0];
        c.g[A1][0] = c.lw(r32(c, S3));
        c.g[A1][0] = c.g[A1][0] & 0x3c0;
        c.g[A1][0] = sx(r32(c, A1) >> 6);
        CHG_MATERIAL_SETUP.call(c, 0x0036_3d7c)?;
    }
    Ok(())
}

/// The scissor packet: the state's third word (its low five bits) indexes
/// the scissor rectangle table at `self + 0x68000 + 8 * index`, used when the
/// index differs from the last one (`+0x69cc4`).
pub(crate) fn scissor_section(c: &mut Cpu) -> Flow {
    'b_363de8: {
        c.cycles += 13;
        c.g[A0][0] = c.lw(r32(c, S5));
        c.g[V0][0] = 0x6_0000;
        c.sw(r32(c, SP), 0);
        c.g[V0][0] = c.g[V0][0] | 0x8000;
        c.g[V1][0] = sx(r32(c, A0).wrapping_add(0x30));
        c.sw(r32(c, SP).wrapping_add(0x8), c.g[A0][0]);
        c.sw(r32(c, SP).wrapping_add(0x4), c.g[V1][0]);
        c.g[A1][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(0x8));
        c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(0x1cc4));
        c.g[V0][0] = c.g[V0][0] & 0x1f;
        if c.g[V0][0] == c.g[V1][0] {
            c.g[V0][0] = 0x6_0000;
            break 'b_363de8;
        }
        'b_363de4: {
            c.cycles += 2;
            let t = (c.g[V0][0] as i64) < 0;
            c.sw(r32(c, A1).wrapping_add(0x1cc4), c.g[V0][0]);
            if t {
                break 'b_363de4;
            }
            c.cycles += 11;
            c.g[V0][0] = sx(r32(c, V0) << 3);
            c.g[A0][0] = c.g[SP][0];
            c.g[T1][0] = sx(r32(c, A1).wrapping_add(r32(c, V0)));
            c.g[V1][0] = c.g[T1][0];
            c.g[T0][0] = c.lhu(r32(c, T1).wrapping_add(0x2eda));
            c.g[A3][0] = c.g[V1][0];
            c.g[V0][0] = c.g[V1][0];
            c.g[A2][0] = c.lhu(r32(c, A3).wrapping_add(0x2ed8));
            c.g[A1][0] = c.lhu(r32(c, V1).wrapping_add(0x2ed4));
            c.g[A3][0] = c.lhu(r32(c, V0).wrapping_add(0x2ed6));
            CHG_SCISSOR.call(c, 0x0036_3de4)?;
        }
        c.cycles += 1;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// The zbuffer packet, when the zbuffer-enable bit (0x400000 of word 1)
/// changed: two `GsPkt_AddZbuf` calls, for context 0 and then 1, from the
/// zbuffer object at `*(gp + 0x2a90)`.
pub(crate) fn zbuf_section(c: &mut Cpu) -> Flow {
    'b_363e44: {
        c.cycles += 9;
        c.g[V1][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
        c.g[S1][0] = 0x40_0000;
        c.g[S2][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.g[V1][0] & c.g[S1][0];
        c.g[V0][0] = c.lw(r32(c, S2).wrapping_add(0x4));
        c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
        let t = c.g[V0][0] == c.g[V1][0];
        c.g[A3][0] = sx(r32(c, V1) >> 22);
        if t {
            break 'b_363e44;
        }
        c.cycles += 14;
        c.g[S0][0] = c.lw(r32(c, GP).wrapping_add(0x2a90));
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0u64;
        c.g[A1][0] = c.lw(r32(c, S0).wrapping_add(0x5a80));
        c.g[A2][0] = c.lw(r32(c, S0).wrapping_add(0x5a40));
        CHG_ZBUF.call(c, 0x0036_3e24)?;
        c.g[A3][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = c.lw(r32(c, S0).wrapping_add(0x5a40));
        c.g[T0][0] = 0x1;
        c.g[A3][0] = c.g[A3][0] & c.g[S1][0];
        c.g[A1][0] = c.lw(r32(c, S0).wrapping_add(0x5a80));
        c.g[A3][0] = sx(r32(c, A3) >> 22);
        CHG_ZBUF.call(c, 0x0036_3e44)?;
    }
    Ok(())
}

/// The test packets (alpha test and depth test fields of word 1, the two
/// contexts), when the bits 0x1800000, 0x300000 or 0xff000 of word 1 differ
/// from the last state. Nothing is written when none differ.
pub(crate) fn test_section(c: &mut Cpu) -> Flow {
    'b_363ef0: {
        'b_363e90: {
            c.cycles += 7;
            c.g[A1][0] = c.lw(r32(c, S2).wrapping_add(0x4));
            c.g[V0][0] = 0x180_0000;
            c.g[A0][0] = c.lw(r32(c, S3).wrapping_add(0x4));
            c.g[V1][0] = c.g[A1][0] & c.g[V0][0];
            c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
            if c.g[V1][0] != c.g[V0][0] {
                c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
                break 'b_363e90;
            }
            c.cycles += 5;
            c.g[V0][0] = 0x30_0000;
            c.g[V1][0] = c.g[A0][0] & c.g[V0][0];
            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
            if c.g[V0][0] != c.g[V1][0] {
                c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
                break 'b_363e90;
            }
            c.cycles += 6;
            c.g[V0][0] = 0xf0000;
            c.g[V0][0] = c.g[V0][0] | 0xf000;
            c.g[V1][0] = c.g[A0][0] & c.g[V0][0];
            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
            let t = c.g[V0][0] == c.g[V1][0];
            c.g[V0][0] = 0x6_0000;
            if t {
                break 'b_363ef0;
            }
            c.cycles += 1;
            c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        }
        c.cycles += 24;
        c.g[S0][0] = 0xf0000;
        c.g[S1][0] = 0x180_0000;
        c.g[S0][0] = c.g[S0][0] | 0xf000;
        c.g[A1][0] = c.g[A2][0] & c.g[S1][0];
        c.g[A3][0] = c.g[A2][0] & c.g[S0][0];
        c.g[S2][0] = 0x30_0000;
        c.g[A1][0] = sx(r32(c, A1) >> 23);
        c.g[A2][0] = c.g[A2][0] & c.g[S2][0];
        c.g[A3][0] = sx(r32(c, A3) >> 12);
        c.g[A2][0] = sx(r32(c, A2) >> 20);
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0u64;
        CHG_TEST.call(c, 0x0036_3ec4)?;
        c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0x1;
        c.g[S0][0] = c.g[A2][0] & c.g[S0][0];
        c.g[S1][0] = c.g[A2][0] & c.g[S1][0];
        c.g[A2][0] = c.g[A2][0] & c.g[S2][0];
        c.g[A1][0] = sx(r32(c, S1) >> 23);
        c.g[A2][0] = sx(r32(c, A2) >> 20);
        c.g[A3][0] = sx(r32(c, S0) >> 12);
        CHG_TEST.call(c, 0x0036_3eec)?;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// The first wrap-mode clamp packet (word 0, bits 2..3), when it differs.
pub(crate) fn clamp_wrap_s(c: &mut Cpu) -> Flow {
    'b_363f1c: {
        c.cycles += 8;
        c.g[V1][0] = c.lw(r32(c, S3));
        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
        c.g[S0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.g[V1][0] & 0xc;
        c.g[V0][0] = c.lw(r32(c, S0));
        c.g[V0][0] = c.g[V0][0] & 0xc;
        let t = c.g[V0][0] == c.g[V1][0];
        c.g[A1][0] = sx(r32(c, V1) >> 2);
        if t {
            break 'b_363f1c;
        }
        c.cycles += 3;
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 0u64;
        CHG_CLAMP.call(c, 0x0036_3f1c)?;
    }
    Ok(())
}

/// The first alpha packet (word 1 bits 2..6 and word 0 bits 12..19): the
/// first check compares the alpha bits; the second skips the packet when the
/// alpha value also matches.
pub(crate) fn alpha_wrap_7c(c: &mut Cpu) -> Flow {
    'b_363f70: {
        'b_363f54: {
            c.cycles += 6;
            c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(0x4));
            c.g[V1][0] = c.lw(r32(c, S0).wrapping_add(0x4));
            c.g[V0][0] = c.g[V0][0] & 0x7c;
            c.g[V1][0] = c.g[V1][0] & 0x7c;
            let t = c.g[V1][0] != c.g[V0][0];
            c.g[A1][0] = sx(r32(c, V0) >> 2);
            if t {
                break 'b_363f54;
            }
            c.cycles += 8;
            c.g[V1][0] = c.lw(r32(c, S0));
            c.g[V0][0] = c.lw(r32(c, S3));
            c.g[V1][0] = sx(r32(c, V1) >> 12);
            c.g[V0][0] = sx(r32(c, V0) >> 12);
            c.g[V1][0] = c.g[V1][0] & 0xff;
            c.g[V0][0] = c.g[V0][0] & 0xff;
            let t = c.g[V1][0] == c.g[V0][0];
            c.g[V0][0] = 0x6_0000;
            if t {
                break 'b_363f70;
            }
        }
        c.cycles += 7;
        c.g[A2][0] = c.lw(r32(c, S3));
        c.g[A0][0] = c.g[SP][0];
        c.g[A3][0] = 0u64;
        c.g[A2][0] = sx(r32(c, A2) >> 12);
        c.g[A2][0] = c.g[A2][0] & 0xff;
        CHG_ALPHA.call(c, 0x0036_3f6c)?;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// The second wrap-mode clamp packet (word 0, bits 4..5), when it differs.
pub(crate) fn clamp_wrap_t(c: &mut Cpu) -> Flow {
    'b_363f9c: {
        c.cycles += 8;
        c.g[V1][0] = c.lw(r32(c, S3));
        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
        c.g[S0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.g[V1][0] & 0x30;
        c.g[V0][0] = c.lw(r32(c, S0));
        c.g[V0][0] = c.g[V0][0] & 0x30;
        let t = c.g[V0][0] == c.g[V1][0];
        c.g[A1][0] = sx(r32(c, V1) >> 4);
        if t {
            break 'b_363f9c;
        }
        c.cycles += 3;
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 0x1;
        CHG_CLAMP.call(c, 0x0036_3f9c)?;
    }
    Ok(())
}

/// The second alpha packet (word 1 bits 7..11 and word 0 bits 20..27), with
/// the same two checks as `alpha_wrap_7c`.
pub(crate) fn alpha_wrap_f80(c: &mut Cpu) -> Flow {
    'b_363fec: {
        'b_363fd4: {
            c.cycles += 7;
            c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(0x4));
            c.g[V1][0] = c.lw(r32(c, S0).wrapping_add(0x4));
            c.g[V0][0] = c.g[V0][0] & 0xf80;
            c.g[A2][0] = c.lw(r32(c, S3));
            c.g[V1][0] = c.g[V1][0] & 0xf80;
            let t = c.g[V1][0] != c.g[V0][0];
            c.g[A1][0] = sx(r32(c, V0) >> 7);
            if t {
                break 'b_363fd4;
            }
            c.cycles += 7;
            c.g[V0][0] = c.lw(r32(c, S0));
            c.g[V1][0] = sx(r32(c, A2) >> 20);
            c.g[V1][0] = c.g[V1][0] & 0xff;
            c.g[V0][0] = sx(r32(c, V0) >> 20);
            c.g[V0][0] = c.g[V0][0] & 0xff;
            let t = c.g[V0][0] == c.g[V1][0];
            c.g[V0][0] = 0x6_0000;
            if t {
                break 'b_363fec;
            }
        }
        c.cycles += 6;
        c.g[A2][0] = sx(r32(c, A2) >> 20);
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = c.g[A2][0] & 0xff;
        c.g[A3][0] = 0x1;
        CHG_ALPHA.call(c, 0x0036_3fe8)?;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// `RollerModifier_MemberCtorStub` (0x35cfe8): the member constructor for the
/// body at `this + 0x30`.
pub(crate) const ROLLER_MEMBER_CTOR_STUB: u32 = 0x0035_cfe8;

/// `SphereTree_ctor` (0x32c508): the bounding sphere tree at `this + 0xe0`.
pub(crate) const SPHERE_TREE_CTOR: u32 = 0x0032_c508;

/// `RollerModifier_CopyMatrixBlock` (0x327cc8): copy a 4x4 block into the
/// bounding sphere tree.
pub(crate) const ROLLER_COPY_MATRIX_BLOCK: u32 = 0x0032_7cc8;

/// `Mat4_ToPosQuat` (0x31b748).
pub(crate) const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;

/// `RollerModifier_GetPose` (0x35e770).
pub(crate) const ROLLER_GET_POSE: u32 = 0x0035_e770;

/// `RollerModifier_UpdateInertia` (0x35e248).
pub(crate) const ROLLER_UPDATE_INERTIA: u32 = 0x0035_e248;

/// `RollerModifier_UpdateMomentum` (0x35d288).
pub(crate) const ROLLER_UPDATE_MOMENTUM: u32 = 0x0035_d288;

/// `RollerModifier_InitBody` (0x35dde8).
pub(crate) const ROLLER_INIT_BODY: u32 = 0x0035_dde8;

/// `cRollerModifier::cRollerModifier(const tAddRollerData& rdata,
/// const tIntersectInfo* ii, const tCollideInfo* ci)` (0x35da70): build the
/// modifier at `this` (a0). It sets the vtable, constructs the member body at
/// `this + 0x30` and the bounding tree at `this + 0xe0`, copies the matrix
/// block from the intersect info (`ii + 0x48`), derives the body's inverse
/// radius from the rdata (`rdata + 4`) and copies the sample pose from the
/// body at `ii + 0x50` (quad moves and the VU0 transform of the inertia), then
/// computes the pose and inertia and initialises the body with the collide
/// info (`ci`).
pub fn roller_modifier_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 221;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
        let frame_sp = c.g[SP][0] as u32;
        c.g[V0][0] = 0x490000;
        c.sq(16, frame_sp.wrapping_add(0xd0));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x13f8));
        c.g[S0][0] = c.g[A0][0];
        let this = c.g[S0][0] as u32;
        c.sq(21, frame_sp.wrapping_add(0x80));
        c.sq(17, frame_sp.wrapping_add(0xc0));
        c.g[S5][0] = sx(this.wrapping_add(0x30));
        c.sq(18, frame_sp.wrapping_add(0xb0));
        c.g[A0][0] = c.g[S5][0];
        c.sq(19, frame_sp.wrapping_add(0xa0));
        c.g[S2][0] = c.g[A1][0];
        c.sq(20, frame_sp.wrapping_add(0x90));
        c.g[S1][0] = sx(this.wrapping_add(0xe0));
        c.sq(22, frame_sp.wrapping_add(0x70));
        c.g[S4][0] = c.g[A2][0];
        c.sd(frame_sp.wrapping_add(0x60), c.g[RA][0]);
        c.g[S6][0] = c.g[A3][0];
        c.sw(this, c.g[V0][0]);
        c.g[S3][0] = sx(this.wrapping_add(0x4));
        call_ptr(c, ROLLER_MEMBER_CTOR_STUB, 0x0035_dac4)?;

        c.g[V0][0] = 0x490000;
        c.g[A0][0] = c.g[S1][0];
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xf80));
        c.sw(this, c.g[V0][0]);
        call_ptr(c, SPHERE_TREE_CTOR, 0x0035_dad8)?;

        c.sw(this.wrapping_add(0x20), 0);
        c.g[A0][0] = c.g[S1][0];
        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x50));
        c.sw(this.wrapping_add(0xd0), c.g[V0][0]);
        c.g[A1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x48));
        call_ptr(c, ROLLER_COPY_MATRIX_BLOCK, 0x0035_daf0)?;

        c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x4));
        c.g[A0][0] = sx(frame_sp.wrapping_add(0x10));
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 1);
        c.swc1(0, this.wrapping_add(0x8));
        c.g[V1][0] = c.lw(this.wrapping_add(0x178));
        c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x8));
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(1, 3);
        c.swc1(2, this.wrapping_add(0xc));
        c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
        c.div_s(1, 1, 0);
        c.swc1(1, this.wrapping_add(0x70));
        let body = c.g[V1][0] as u32;
        c.lwc1(0, body.wrapping_add(0x2c));
        c.swc1(0, frame_sp);
        c.lwc1(1, body.wrapping_add(0x30));
        c.swc1(1, frame_sp.wrapping_add(0x4));
        c.lwc1(0, body.wrapping_add(0x34));
        c.sw(frame_sp.wrapping_add(0xc), 0);
        c.swc1(0, frame_sp.wrapping_add(0x8));
        // The 12-byte sample (x, y, z, w) is moved with unaligned quad moves.
        c.lq(2, frame_sp);
        c.sq(2, this.wrapping_add(0x2b0));
        c.ldl(2, body.wrapping_add(0x63));
        c.ldr(2, body.wrapping_add(0x5c));
        c.ldl(5, body.wrapping_add(0x6b));
        c.ldr(5, body.wrapping_add(0x64));
        c.ldl(6, body.wrapping_add(0x73));
        c.ldr(6, body.wrapping_add(0x6c));
        c.ldl(7, body.wrapping_add(0x7b));
        c.ldr(7, body.wrapping_add(0x74));
        c.sdl(2, this.wrapping_add(0x287));
        c.sdr(2, this.wrapping_add(0x280));
        c.sdl(5, this.wrapping_add(0x28f));
        c.sdr(5, this.wrapping_add(0x288));
        c.sdl(6, this.wrapping_add(0x297));
        c.sdr(6, this.wrapping_add(0x290));
        c.sdl(7, this.wrapping_add(0x29f));
        c.sdr(7, this.wrapping_add(0x298));
        c.g[V0][0] = c.lw(body.wrapping_add(0x7c));
        c.sw(this.wrapping_add(0x2a0), c.g[V0][0]);
        // Scale the four halves of the sample by 0.5 (f3).
        c.lwc1(5, this.wrapping_add(0x280));
        c.lwc1(7, this.wrapping_add(0x284));
        c.lwc1(8, this.wrapping_add(0x288));
        c.mul_s(5, 5, 3);
        c.lwc1(6, this.wrapping_add(0x28c));
        c.mul_s(7, 7, 3);
        c.lwc1(4, this.wrapping_add(0x290));
        c.mul_s(8, 8, 3);
        c.lwc1(2, this.wrapping_add(0x294));
        c.mul_s(6, 6, 3);
        c.lwc1(0, this.wrapping_add(0x298));
        c.mul_s(4, 4, 3);
        c.lwc1(1, this.wrapping_add(0x29c));
        c.mul_s(2, 2, 3);
        c.mul_s(0, 0, 3);
        c.swc1(5, this.wrapping_add(0x280));
        c.mul_s(1, 1, 3);
        c.swc1(7, this.wrapping_add(0x284));
        c.swc1(8, this.wrapping_add(0x288));
        c.swc1(6, this.wrapping_add(0x28c));
        c.swc1(4, this.wrapping_add(0x290));
        c.swc1(2, this.wrapping_add(0x294));
        c.swc1(0, this.wrapping_add(0x298));
        c.swc1(1, this.wrapping_add(0x29c));
        c.lwc1(0, this.wrapping_add(0x2a0));
        c.g[A1][0] = c.lw(this.wrapping_add(0xd0));
        c.mul_s(0, 0, 3);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
        c.swc1(0, this.wrapping_add(0x2a0));
        call_ptr(c, MAT4_TO_POS_QUAT, 0x0035_dc08)?;

        // Quaternion to matrix (VU0): the pose at sp+0x10 and the sample.
        c.lqc2(4, frame_sp.wrapping_add(0x20));
        c.lqc2(5, this.wrapping_add(0x2b0));
        c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
        c.vu0().opmula(4, 5);
        c.vu0().opmsub(6, 5, 4);
        c.vu0().opmula(4, 6);
        c.vu0().opmsub(7, 6, 4);
        c.vu0().mula(0b1110, 5, Src::Bc(0, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 7, Src::Bc(0, W));
        c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
        c.sqc2(8, frame_sp.wrapping_add(0x30));
        c.g[A0][0] = sx(frame_sp.wrapping_add(0x30));
        c.lq(2, frame_sp.wrapping_add(0x30));
        c.g[A1][0] = c.g[S0][0];
        c.sq(2, frame_sp);
        c.lqc2(4, frame_sp.wrapping_add(0x20));
        c.lqc2(5, frame_sp);
        c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
        c.vu0().opmula(4, 5);
        c.vu0().opmsub(6, 5, 4);
        c.vu0().opmula(4, 6);
        c.vu0().opmsub(7, 6, 4);
        c.vu0().mula(0b1110, 5, Src::Bc(0, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 7, Src::Bc(0, W));
        c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
        c.sqc2(8, frame_sp.wrapping_add(0x50));
        c.lq(2, frame_sp.wrapping_add(0x50));
        c.sq(2, frame_sp.wrapping_add(0x40));
        c.lqc2(3, frame_sp.wrapping_add(0x10));
        c.lqc2(4, frame_sp.wrapping_add(0x40));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame_sp.wrapping_add(0x10));
        c.lq(2, frame_sp.wrapping_add(0x10));
        c.lq(3, frame_sp.wrapping_add(0x20));
        c.sq(2, this.wrapping_add(0x30));
        c.sq(3, this.wrapping_add(0x40));
        call_ptr(c, ROLLER_GET_POSE, 0x0035_dcac)?;

        // Pose matrix into the body's transform block at +0x240.
        c.g[V0][0] = sx(this.wrapping_add(0x240));
        c.lqc2(4, frame_sp.wrapping_add(0x40));
        c.lqc2(3, frame_sp.wrapping_add(0x30));
        c.vu0().add(0b1110, 1, 0, Src::Bc(0, W));
        c.vu0().add(0b1110, 5, 4, Src::Vec(4));
        c.vu0().sub(0b0001, 10, 10, Src::Vec(10));
        c.vu0().sub(0b0001, 11, 11, Src::Vec(11));
        c.vu0().sub(0b0001, 12, 12, Src::Vec(12));
        c.vu0().mul(0b1110, 6, 5, Src::Vec(4));
        c.vu0().mul(0b1110, 7, 5, Src::Bc(4, W));
        c.vu0().opmula(5, 4);
        c.vu0().madd(0b1110, 8, 0, Src::Vec(0));
        c.vu0().suba(0b1000, 1, Src::Bc(6, Y));
        c.vu0().msub(0b1000, 10, 1, Src::Bc(6, Z));
        c.vu0().suba(0b0100, 1, Src::Bc(6, Z));
        c.vu0().msub(0b0100, 11, 1, Src::Bc(6, X));
        c.vu0().suba(0b0010, 1, Src::Bc(6, X));
        c.vu0().msub(0b0010, 12, 1, Src::Bc(6, Y));
        c.vu0().adda(0b0100, 0, Src::Bc(8, Z));
        c.vu0().madd(0b0100, 10, 1, Src::Bc(7, Z));
        c.vu0().adda(0b0010, 0, Src::Bc(8, X));
        c.vu0().madd(0b0010, 11, 1, Src::Bc(7, X));
        c.vu0().adda(0b0100, 0, Src::Bc(8, X));
        c.vu0().msub(0b0100, 12, 1, Src::Bc(7, X));
        c.vu0().adda(0b0010, 0, Src::Bc(8, Y));
        c.vu0().msub(0b0010, 10, 1, Src::Bc(7, Y));
        c.vu0().adda(0b1000, 0, Src::Bc(8, Z));
        c.vu0().msub(0b1000, 11, 1, Src::Bc(7, Z));
        c.vu0().adda(0b1000, 0, Src::Bc(8, Y));
        c.vu0().madd(0b1000, 12, 1, Src::Bc(7, Y));
        let pose = c.g[V0][0] as u32;
        c.sqc2(3, pose.wrapping_add(0x30));
        c.sqc2(10, pose);
        c.sqc2(11, pose.wrapping_add(0x10));
        c.sqc2(12, pose.wrapping_add(0x20));

        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, ROLLER_UPDATE_INERTIA, 0x0035_dd3c)?;
        c.g[A0][0] = c.g[S5][0];
        call_ptr(c, ROLLER_UPDATE_MOMENTUM, 0x0035_dd44)?;

        // Default damping and limits from the globals, then the body init.
        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x29fc));
        c.g[A3][0] = 0xffff_ffff_ffff_0000;
        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x29f8));
        c.g[A3][0] = c.g[A3][0] | 0xffdf;
        c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x29f4));
        c.g[T0][0] = 0xffff_ffff_ffff_0000;
        c.swc1(0, this.wrapping_add(0x14));
        c.g[T0][0] = c.g[T0][0] | 0xfffd;
        c.swc1(1, this.wrapping_add(0x18));
        c.g[A1][0] = c.g[S6][0];
        c.swc1(2, this.wrapping_add(0x1c));
        c.g[A2][0] = c.g[S4][0];
        c.sw(this.wrapping_add(0x10), 0);
        c.g[A0][0] = c.g[S0][0];
        c.g[V1][0] = c.lw(this.wrapping_add(0xd0));
        let owner_body = c.g[V1][0] as u32;
        c.g[V0][0] = c.lw(owner_body.wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
        c.g[V0][0] = c.g[V0][0] | 0x40;
        c.sw(owner_body.wrapping_add(0x8), c.g[V0][0]);
        c.g[A3][0] = c.lw(this.wrapping_add(0xd0));
        let a3_body = c.g[A3][0] as u32;
        c.g[V0][0] = c.lw(a3_body.wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
        c.g[V0][0] = c.g[V0][0] | 0x4;
        c.sw(a3_body.wrapping_add(0x8), c.g[V0][0]);
        c.g[V1][0] = c.lw(this.wrapping_add(0xd0));
        let v1_body = c.g[V1][0] as u32;
        c.g[V0][0] = c.lw(v1_body.wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] | 0x1;
        c.sw(v1_body.wrapping_add(0x8), c.g[V0][0]);
        call_ptr(c, ROLLER_INIT_BODY, 0x0035_ddb8)?;

        c.g[V0][0] = c.g[S0][0];
        c.lq(17, frame_sp.wrapping_add(0xc0));
        c.lq(16, frame_sp.wrapping_add(0xd0));
        c.lq(18, frame_sp.wrapping_add(0xb0));
        c.lq(19, frame_sp.wrapping_add(0xa0));
        c.lq(20, frame_sp.wrapping_add(0x90));
        c.lq(21, frame_sp.wrapping_add(0x80));
        c.lq(22, frame_sp.wrapping_add(0x70));
        c.g[RA][0] = c.ld(frame_sp.wrapping_add(0x60));
        c.g[SP][0] = sx(frame_sp.wrapping_add(0xe0));
        ret(c);
        Ok(())
    })
}

/// `cRollerModifier::collide(void)` (0x35edc8): one collision step of a roller
/// against the world. It builds a temporary bounding tree at the stack, finds
/// the closest contact of the roller's nash (`World_GetNash`) within the
/// radius, moves the roller out of the contact (`RollerModifier_Translate`,
/// `RollerModifier_ResolveContact`) and updates the contact's depth and
/// timer, then destroys the temporary tree.
pub fn roller_modifier_collide(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1a0));
        let frame_sp = c.g[SP][0] as u32;
        c.g[A2][0] = 0x1;
        c.sq(18, frame_sp.wrapping_add(0x160));
        c.sq(16, frame_sp.wrapping_add(0x180));
        c.g[S2][0] = c.g[A0][0];
        let this = c.g[S2][0] as u32;
        c.sq(17, frame_sp.wrapping_add(0x170));
        c.g[S0][0] = sx(frame_sp.wrapping_add(0x80));
        c.g[S1][0] = sx(this.wrapping_add(0xe0));
        c.sq(19, frame_sp.wrapping_add(0x150));
        c.swc1(21, frame_sp.wrapping_add(0x198));
        c.g[A0][0] = c.g[S0][0];
        c.swc1(20, frame_sp.wrapping_add(0x190));
        c.g[A1][0] = c.g[S1][0];
        c.sd(frame_sp.wrapping_add(0x140), c.g[RA][0]);
        c.g[S3][0] = c.g[S0][0];
        call_ptr(c, 0x0033_03f0, 0x0035_ee08)?; // CollSphereTree_ctor

        c.mtc1(0, 21);
        call_ptr(c, 0x002d_1be0, 0x0035_ee14)?; // World_GetNash
        c.g[A0][0] = c.g[V0][0];
        c.g[A3][0] = sx(this.wrapping_add(0x2c0));
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x0033_6850, 0x0035_ee28)?; // Nash_FindClosestContact
        c.mov_s(20, 0);
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0032_c5a8, 0x0035_ee34)?; // SphereTree_GetHalfLeafRadius
        c.sub_s(20, 20, 0);
        c.c_lt_s(21, 20);
        let t = !c.fcc();
        c.g[A0][0] = c.g[S2][0];
        'b088: {
            'b084: {
                if t {
                    break 'b084;
                }
                c.cycles += 110;
                c.g[AT][0] = 0x4000_0000;
                c.mtc1(1, 0);
                c.g[A1][0] = sx(frame_sp.wrapping_add(0xf0));
                c.add_s(0, 20, 0);
                c.mfc1(3, 0);
                c.lqc2(4, frame_sp.wrapping_add(0x10));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame_sp.wrapping_add(0x100));
                c.lq(2, frame_sp.wrapping_add(0x100));
                c.sq(2, frame_sp.wrapping_add(0xf0));
                call_ptr(c, 0x0035_ed90, 0x0035_ee78)?; // RollerModifier_Translate
                c.lwc1(10, (c.g[GP][0] as u32).wrapping_sub(0x29d4));
                c.g[A0][0] = sx(this.wrapping_add(0x30));
                c.mfc1(3, 10);
                c.lqc2(4, this.wrapping_add(0x60));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame_sp.wrapping_add(0x110));
                c.lq(2, frame_sp.wrapping_add(0x110));
                c.lwc1(4, this.wrapping_add(0x80));
                c.sq(2, this.wrapping_add(0x60));
                c.lwc1(9, this.wrapping_add(0x8c));
                c.lwc1(1, this.wrapping_add(0x60));
                c.lwc1(5, this.wrapping_add(0x64));
                c.lwc1(2, this.wrapping_add(0x84));
                c.mul_s(4, 4, 1);
                c.lwc1(6, this.wrapping_add(0x90));
                c.mul_s(9, 9, 5);
                c.lwc1(0, this.wrapping_add(0x88));
                c.mul_s(2, 2, 1);
                c.lwc1(3, this.wrapping_add(0x94));
                c.mul_s(6, 6, 5);
                c.mul_s(0, 0, 1);
                c.lwc1(7, this.wrapping_add(0x68));
                c.mul_s(3, 3, 5);
                c.lwc1(8, this.wrapping_add(0x98));
                c.lwc1(5, this.wrapping_add(0x9c));
                c.add_s(2, 2, 6);
                c.lwc1(1, this.wrapping_add(0xa0));
                c.add_s(4, 4, 9);
                c.add_s(0, 0, 3);
                c.lwc1(6, this.wrapping_add(0x6c));
                c.mul_s(1, 1, 7);
                c.sq(2, frame_sp.wrapping_add(0x100));
                c.mul_s(8, 8, 7);
                c.swc1(6, frame_sp.wrapping_add(0x13c));
                c.mul_s(5, 5, 7);
                c.add_s(0, 0, 1);
                c.add_s(4, 4, 8);
                c.add_s(2, 2, 5);
                c.swc1(0, frame_sp.wrapping_add(0x138));
                c.swc1(4, frame_sp.wrapping_add(0x130));
                c.swc1(2, frame_sp.wrapping_add(0x134));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, this.wrapping_add(0xc0));
                c.sq(2, frame_sp.wrapping_add(0x120));
                c.mfc1(3, 10);
                c.lqc2(4, this.wrapping_add(0xb0));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame_sp.wrapping_add(0x110));
                c.lq(2, frame_sp.wrapping_add(0x110));
                c.sq(2, frame_sp.wrapping_add(0x100));
                c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x40));
                c.mfc1(2, 0);
                c.qmtc2(2, 3);
                c.vu0().div(0, 3, 3, 0);
                c.lqc2(4, frame_sp.wrapping_add(0x100));
                c.vu0().waitq();
                c.vu0().mul(0b1111, 4, 4, Src::Q);
                c.sqc2(4, frame_sp.wrapping_add(0x120));
                c.lq(3, frame_sp.wrapping_add(0x120));
                c.lq(2, frame_sp.wrapping_add(0x100));
                c.sq(3, this.wrapping_add(0x50));
                c.sq(2, this.wrapping_add(0xb0));
                c.sq(3, frame_sp.wrapping_add(0x110));
                c.lqc2(3, frame_sp);
                c.lqc2(4, this.wrapping_add(0x30));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame_sp.wrapping_add(0x130));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, frame_sp.wrapping_add(0x120));
                c.lqc2(4, this.wrapping_add(0xc0));
                c.lqc2(5, frame_sp.wrapping_add(0x120));
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                c.sqc2(6, frame_sp.wrapping_add(0x130));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, frame_sp.wrapping_add(0x110));
                c.lqc2(3, this.wrapping_add(0xb0));
                c.lqc2(4, frame_sp.wrapping_add(0x110));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame_sp.wrapping_add(0x130));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, frame_sp.wrapping_add(0x100));
                c.lqc2(3, frame_sp.wrapping_add(0x100));
                c.lqc2(5, frame_sp.wrapping_add(0x10));
                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                c.qmfc2(3, 4);
                c.mtc1(3, 0);
                c.c_lt_s(0, 21);
                if !c.fcc() {
                    c.g[A0][0] = c.g[S3][0];
                    break 'b088;
                }
                'b044: {
                    c.cycles += 16;
                    c.lwc1(0, this.wrapping_add(0x1c));
                    c.lqc2(3, this.wrapping_add(0xb0));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().sqrt(4, 0);
                    c.vu0().waitq();
                    c.cfc2(2, 22);
                    c.mtc1(2, 1);
                    c.lwc1(12, this.wrapping_add(0x14));
                    c.c_lt_s(1, 0);
                    let t = !c.fcc();
                    c.lwc1(13, this.wrapping_add(0x18));
                    if t {
                        break 'b044;
                    }
                    c.cycles += 1;
                    c.mov_s(12, 21);
                }
                c.cycles += 13;
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = sx(frame_sp.wrapping_add(0x10));
                call_ptr(c, 0x0035_d4a0, 0x0035_f050)?; // RollerModifier_ResolveContact
                c.lwc1(0, this.wrapping_add(0x28));
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x29d0));
                c.lwc1(3, this.wrapping_add(0x20));
                c.g[AT][0] = 0x40a0_0000;
                c.mtc1(1, 1);
                c.add_s(0, 0, 2);
                c.c_lt_s(1, 3);
                let t = !c.fcc();
                c.swc1(0, this.wrapping_add(0x28));
                if t {
                    break 'b084;
                }
                c.cycles += 3;
                c.g[AT][0] = 0x4120_0000;
                c.mtc1(1, 0);
                c.swc1(0, this.wrapping_add(0x20));
            }
            c.cycles += 1;
            c.g[A0][0] = c.g[S3][0];
        }
        c.cycles += 11;
        c.g[RA][0] = sx(0x0035_f090);
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x0033_04e8, 0x0035_f090)?; // CollSphereTree_dtor
        c.lq(16, frame_sp.wrapping_add(0x180));
        c.lq(17, frame_sp.wrapping_add(0x170));
        c.lq(18, frame_sp.wrapping_add(0x160));
        c.lq(19, frame_sp.wrapping_add(0x150));
        c.g[RA][0] = c.ld(frame_sp.wrapping_add(0x140));
        c.lwc1(21, frame_sp.wrapping_add(0x198));
        c.lwc1(20, frame_sp.wrapping_add(0x190));
        c.g[SP][0] = sx(frame_sp.wrapping_add(0x1a0));
        ret(c);
        Ok(())
    })
}

/// `void PS2GraphicsMan_RenderFrame(cPS2DeferManager* self, int* pktAddr, int* out1, int* path, int* out2)`
/// (0x00363490): the frame's draw-packet builder. Sorts the deferred draw
/// buckets by pass, emits state changes, texture binds and DMA tags per
/// bucket, and runs the depth-fog, bloom and colour-filter passes at the
/// pass boundaries. Converted from the generated body (every register, cycle
/// and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ps2_graphics_man_render_frame(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_363b08: {
            c.cycles += 68;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[FP][0] = c.g[A0][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), c.g[A2][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[T0][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A1][0]);
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
            c.g[RA][0] = sx(0x003634d4);
            c.g[S5][0] = c.g[A3][0];
            Callee {
                addr: 0x00362de8,
                f: ee::s12::DeferMan_BuildBuckets,
            }
            .call(c, 0x003634d4)?;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
            c.g[A2][0] = 0x30000000;
            c.g[V1][0] = 0x60000;
            c.g[A3][0] = 0x500000;
            c.sw(c.g[V0][0] as u32, 0u64);
            c.g[V1][0] = c.g[V1][0] | 0x9ca8;
            c.g[V1][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
            c.sw(c.g[A0][0] as u32, 0u64);
            c.g[A0][0] = c.g[FP][0];
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
            c.g[V0][0] = c.lw(c.g[A1][0] as u32);
            c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
            c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1420));
            c.ldl(6, (c.g[V0][0] as u32).wrapping_add(0x7));
            c.ldr(6, c.g[V0][0] as u32);
            c.ldl(8, (c.g[V0][0] as u32).wrapping_add(0xf));
            c.ldr(8, (c.g[V0][0] as u32).wrapping_add(0x8));
            c.g[T1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
            c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.sdr(6, c.g[V1][0] as u32);
            c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0xf));
            c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x8));
            c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T1][0]);
            c.g[RA][0] = sx(0x00363540);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            Callee {
                addr: 0x00364360,
                f: ee::s12::DeferMan_EmitDefaultState,
            }
            .call(c, 0x00363540)?;
            c.g[RA][0] = sx(0x00363548);
            c.g[A0][0] = c.g[FP][0];
            Callee {
                addr: 0x00364050,
                f: ee::s12::DeferMan_SortBuckets,
            }
            .call(c, 0x00363548)?;
            c.g[RA][0] = sx(0x00363550);
            Callee {
                addr: 0x003666f8,
                f: ee::s12::TexMan_ResetUsageTable,
            }
            .call(c, 0x00363550)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            c.g[A1][0] = 0x5;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x34), c.g[V1][0]);
            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x38), c.g[A0][0]);
            c.g[RA][0] = sx(0x0036356c);
            c.g[A0][0] = c.g[V1][0];
            Callee {
                addr: 0x0038f300,
                f: ee::s12::SprStream_SetMode,
            }
            .call(c, 0x0036356c)?;
            c.g[S3][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a90));
            c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x18f4));
            c.g[A0][0] = c.g[A1][0];
            c.g[RA][0] = sx(0x00363580);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x3c), c.g[A1][0]);
            call_ptr(c, 0x00396128, 0x00363580)?;
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
            c.g[RA][0] = sx(0x0036358c);
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1f60));
            Callee {
                addr: 0x00365f68,
                f: ee::s12::VramHeap_NodesToScratchpad,
            }
            .call(c, 0x0036358c)?;
            c.g[V0][0] = 0x60000;
            c.g[A0][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x7ca4));
            let t = c.g[V0][0] == 0u64;
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            if t {
                break 'b_363b08;
            } else {
                'b_363640: {
                    c.cycles += 4;
                    c.g[V1][0] = 0u64;
                    c.g[S2][0] = 0u64;
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x58), c.g[A3][0]);
                    if t {
                        break 'b_363640;
                    } else {
                        c.cycles += 4;
                        c.g[T1][0] = c.g[A0][0];
                        c.g[T3][0] = 0x540000;
                        c.g[T2][0] = sx((c.g[T1][0] as u32).wrapping_add(0x7cac));
                        c.g[V0][0] = sx((c.g[V1][0] as u32) << 3);
                        'l_3635c0: loop {
                            'b_36362c: {
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[T2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                let t = c.g[A1][0] == 0u64;
                                c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_36362c;
                                } else {
                                    c.cycles += 2;
                                    c.g[A2][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x5480));
                                    c.g[A3][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
                                    'l_3635d8: loop {
                                        'b_3635fc: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lh((c.g[A1][0] as u32).wrapping_add(0x4));
                                            let t = (c.g[V0][0] as i64) < 0;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                            if t {
                                                break 'b_3635fc;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                                c.sw(c.g[A0][0] as u32, c.g[S2][0]);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A3][0] as u32));
                                                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                                c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                                                break 'b_3635fc;
                                            }
                                        }
                                        'b_363620: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lh((c.g[A1][0] as u32).wrapping_add(0x6));
                                            let t = (c.g[V0][0] as i64) < 0;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                            if t {
                                                break 'b_363620;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                                c.sw(c.g[A0][0] as u32, c.g[S2][0]);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A3][0] as u32));
                                                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                                c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                                                break 'b_363620;
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x18));
                                        let t = c.g[A1][0] != 0u64;
                                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x003635d8);
                                            }
                                            continue 'l_3635d8;
                                        } else {
                                            break 'b_36362c;
                                        }
                                    }
                                }
                            }
                            c.cycles += 5;
                            c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x7ca4));
                            c.g[V1][0] = c.g[T0][0];
                            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 3);
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x003635c0);
                                }
                                continue 'l_3635c0;
                            } else {
                                break 'b_363640;
                            }
                        }
                    }
                }
                c.cycles += 12;
                c.g[V0][0] = 0x4a0000;
                c.g[V1][0] = 0x60000;
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4058));
                c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                c.ldr(8, c.g[A1][0] as u32);
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x7));
                c.sdr(8, c.g[SP][0] as u32);
                c.g[T7][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[A0][0] = 0u64;
                c.g[S1][0] = c.g[T7][0];
                c.g[T5][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[S0][0] = c.g[T5][0];
                'l_363670: loop {
                    'b_36368c: {
                        'b_363688: {
                            c.cycles += 2;
                            let t = c.g[A0][0] == 0u64;
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                            if t {
                                break 'b_363688;
                            } else {
                                c.cycles += 4;
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                c.g[V0][0] =
                                    sx((c.g[T5][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                let t = true;
                                c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                                if t {
                                    break 'b_36368c;
                                } else {
                                    break 'b_363688;
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[A3][0] = 0u64;
                        break 'b_36368c;
                    }
                    'b_363708: {
                        c.cycles += 9;
                        c.g[T0][0] = c.lw((c.g[T7][0] as u32).wrapping_add(0x7ca4));
                        c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                        c.g[T1][0] = c.g[V0][0];
                        c.g[T6][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = sx((c.g[T5][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = sx((c.g[T0][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                        c.g[V1][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                        let t = c.g[V1][0] != 0u64;
                        c.sw(c.g[V0][0] as u32, 0u64);
                        if t {
                            break 'b_363708;
                        } else {
                            c.cycles += 4;
                            c.g[T4][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[T1][0] as u32));
                            c.g[T3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x7cac));
                            c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[T1][0] as u32));
                            c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[T0][0] as u32));
                            'l_3636c0: loop {
                                'b_3636f8: {
                                    c.cycles += 13;
                                    c.g[A2][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                                    c.sw(c.g[T4][0] as u32, c.g[A2][0]);
                                    c.g[V1][0] = sx((c.g[A2][0] as u32) << 3);
                                    c.g[V1][0] =
                                        sx((c.g[T3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    c.g[A1][0] = c.lw(c.g[T2][0] as u32);
                                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                                    c.g[V0][0] = c.g[V0][0] & 0x3e0;
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 5);
                                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[A3][0] = c.g[A2][0];
                                        break 'b_3636f8;
                                    } else {
                                        c.cycles += 1;
                                        c.g[T0][0] = c.g[A2][0];
                                        break 'b_3636f8;
                                    }
                                }
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[T0][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                                c.g[V0][0] = ((c.g[V0][0] as i64) < 2i64) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[T0][0] as u32));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x003636c0);
                                    }
                                    continue 'l_3636c0;
                                } else {
                                    break 'b_363708;
                                }
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[T5][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[A0][0] = c.g[T6][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 2i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.sw(c.g[V1][0] as u32, c.g[T0][0]);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00363670);
                        }
                        continue 'l_363670;
                    } else {
                        c.cycles += 19;
                        c.g[V0][0] = 0x60000;
                        c.g[V1][0] = 0x60000;
                        c.g[V0][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = c.g[V1][0] | 0x8000;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                        c.g[V1][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[A1][0] = 0xffffffffffffffff;
                        c.g[T2][0] = 0u64;
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7ca4));
                        c.g[S2][0] = 0u64;
                        c.g[V0][0] = 0x60000;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x48), c.g[V1][0]);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
                        c.sw((c.g[V1][0] as u32).wrapping_add(0x1cc4), c.g[A1][0]);
                        c.g[V0][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[V0][0]);
                        c.g[A0][0] = 0u64;
                        'l_363768: loop {
                            'b_363788: {
                                'b_363784: {
                                    c.cycles += 2;
                                    let t = c.g[A0][0] == 0u64;
                                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                                    if t {
                                        break 'b_363784;
                                    } else {
                                        c.cycles += 5;
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x58));
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                        c.g[V0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        let t = true;
                                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                        if t {
                                            break 'b_363788;
                                        } else {
                                            break 'b_363784;
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[V1][0] = 0u64;
                                break 'b_363788;
                            }
                            'b_363898: {
                                c.cycles += 9;
                                c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x58));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[S7][0] = c.lw(c.g[V0][0] as u32);
                                c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S7][0] as i64)) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x50), c.g[A0][0]);
                                if t {
                                    break 'b_363898;
                                } else {
                                    c.cycles += 5;
                                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x7cac));
                                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[T0][0]);
                                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                                    'l_3637c0: loop {
                                        'b_363888: {
                                            c.cycles += 5;
                                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 3);
                                            c.g[V0][0] =
                                                sx((c.g[T1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                                            let t = c.g[S1][0] == 0u64;
                                            c.g[S6][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                            if t {
                                                break 'b_363888;
                                            } else {
                                                c.cycles += 3;
                                                c.g[S4][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x24));
                                                c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                                                'l_3637e0: loop {
                                                    'b_3637fc: {
                                                        c.cycles += 2;
                                                        let t = c.g[S0][0] == c.g[T2][0];
                                                        c.g[A0][0] = c.g[FP][0];
                                                        if t {
                                                            break 'b_3637fc;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[A2][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[A1][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x003637f8);
                                                            c.g[A3][0] = sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            Callee { addr: 0x00363c20, f: ee::s12::DeferMan_EmitStateChange }.call(c, 0x003637f8)?;
                                                            c.g[T2][0] = c.g[S0][0];
                                                            break 'b_3637fc;
                                                        }
                                                    }
                                                    'b_36387c: {
                                                        c.cycles += 16;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x4));
                                                        c.g[A3][0] = c.g[S2][0];
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x3c));
                                                        c.g[T0][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                        c.sw(
                                                            (c.g[SP][0] as u32).wrapping_add(0x24),
                                                            c.g[V0][0],
                                                        );
                                                        c.g[T1][0] = c.g[S5][0];
                                                        c.g[S2][0] =
                                                            sx((c.g[S2][0] as u32)
                                                                .wrapping_add(0x1));
                                                        c.g[A2][0] = c.lhu(
                                                            (c.g[S4][0] as u32).wrapping_add(0x2),
                                                        );
                                                        c.g[A1][0] = c
                                                            .lh((c.g[SP][0] as u32)
                                                                .wrapping_add(0x24));
                                                        c.g[A2][0] = sx((c.g[A2][0] as u32) << 16);
                                                        c.sq(
                                                            10,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        c.g[RA][0] = sx(0x00363830);
                                                        c.g[A2][0] =
                                                            sx(((c.g[A2][0] as u32) as i32 >> 16)
                                                                as u32);
                                                        Callee {
                                                            addr: 0x00368660,
                                                            f: ee::s12::TexMan_BindTextures,
                                                        }
                                                        .call(c, 0x00363830)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0xc));
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.lq(
                                                            10,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        if t {
                                                            break 'b_36387c;
                                                        } else {
                                                            c.cycles += 16;
                                                            c.g[A0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            c.g[V1][0] = 0x50000000;
                                                            c.g[V0][0] = c.g[V0][0] << 32;
                                                            c.g[A1][0] = 0x60000000;
                                                            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                            c.sd(c.g[A0][0] as u32, c.g[V0][0]);
                                                            c.g[A0][0] = 0x30000000;
                                                            c.g[V1][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            c.sd(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                0u64,
                                                            );
                                                            c.g[V0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
                                                            c.sd(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                0u64,
                                                            );
                                                            c.sd(c.g[V1][0] as u32, c.g[A1][0]);
                                                            break 'b_36387c;
                                                        }
                                                    }
                                                    c.cycles += 3;
                                                    c.g[S1][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                                    if c.g[S1][0] != 0u64 {
                                                        c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x003637e0);
                                                        }
                                                        continue 'l_3637e0;
                                                    } else {
                                                        break 'b_363888;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[V1][0] = c.g[S6][0];
                                        c.g[V0][0] =
                                            ((c.g[V1][0] as i64) < (c.g[S7][0] as i64)) as u64;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x003637c0);
                                            }
                                            continue 'l_3637c0;
                                        } else {
                                            break 'b_363898;
                                        }
                                    }
                                }
                            }
                            'b_363b00: {
                                'b_363af8: {
                                    'b_36398c: {
                                        'b_3638c0: {
                                            c.cycles += 6;
                                            c.g[A2][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x54));
                                            c.g[V1][0] = 0x6;
                                            c.g[V0][0] =
                                                sx((c.g[SP][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                            c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                            let t = c.g[A0][0] == c.g[V1][0];
                                            c.g[V0][0] = 0x9;
                                            if t {
                                                break 'b_3638c0;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[A0][0] == c.g[V0][0];
                                                c.g[A0][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x50));
                                                if t {
                                                    break 'b_36398c;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[V0][0] =
                                                        ((c.g[A0][0] as i64) < 3i64) as u64;
                                                    if t {
                                                        break 'b_363b00;
                                                    } else {
                                                        break 'b_3638c0;
                                                    }
                                                }
                                            }
                                        }
                                        'b_3638fc: {
                                            c.cycles += 5;
                                            c.g[A3][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                            c.g[S0][0] = 0u64;
                                            c.g[V0][0] =
                                                c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                            let t = (c.g[V0][0] as i64) <= 0;
                                            c.g[S1][0] =
                                                sx((c.g[A3][0] as u32).wrapping_add(0x1f4c));
                                            if t {
                                                break 'b_3638fc;
                                            } else {
                                                c.cycles += 1;
                                                c.g[A1][0] = c.g[S0][0];
                                                'l_3638d8: loop {
                                                    c.cycles += 9;
                                                    c.g[A0][0] = c.g[S3][0];
                                                    c.g[A2][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                                    c.g[RA][0] = sx(0x003638e8);
                                                    c.g[A3][0] = c.g[S5][0];
                                                    Callee {
                                                        addr: 0x0036ac00,
                                                        f: ee::s12::PS2GraphicsMan_RenderDepthFog,
                                                    }
                                                    .call(c, 0x003638e8)?;
                                                    c.g[S0][0] =
                                                        sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S3][0] as u32)
                                                            .wrapping_add(0x59c0));
                                                    c.g[V0][0] = ((c.g[S0][0] as i64)
                                                        < (c.g[V0][0] as i64))
                                                        as u64;
                                                    let t = c.g[V0][0] != 0u64;
                                                    c.g[A1][0] = c.g[S0][0];
                                                    if t {
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x003638d8);
                                                        }
                                                        continue 'l_3638d8;
                                                    } else {
                                                        break 'b_3638fc;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 25;
                                        c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                                        c.g[T1][0] = 0xffffffffffffffff;
                                        c.g[V1][0] = 0x500000;
                                        c.g[T2][0] = 0u64;
                                        c.sw((c.g[T0][0] as u32).wrapping_add(0x1cc4), c.g[T1][0]);
                                        c.g[A0][0] = c.g[FP][0];
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                                        c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1420));
                                        c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0x7));
                                        c.ldr(5, c.g[T0][0] as u32);
                                        c.ldl(6, (c.g[T0][0] as u32).wrapping_add(0xf));
                                        c.ldr(6, (c.g[T0][0] as u32).wrapping_add(0x8));
                                        c.g[A3][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                                        c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                                        c.sdr(5, c.g[V0][0] as u32);
                                        c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                                        c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                                        c.sq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                        c.g[RA][0] = sx(0x00363950);
                                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                        Callee {
                                            addr: 0x00364360,
                                            f: ee::s12::DeferMan_EmitDefaultState,
                                        }
                                        .call(c, 0x00363950)?;
                                        c.lq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                        c.g[A0][0] = 0xffffffffffffffff;
                                        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                        c.g[V1][0] = 0x1;
                                        'l_363960: loop {
                                            c.cycles += 7;
                                            c.sw(c.g[V0][0] as u32, c.g[A0][0]);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                            let t = (c.g[V1][0] as i64) >= 0;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x00363960);
                                                }
                                                continue 'l_363960;
                                            } else {
                                                c.cycles += 4;
                                                c.g[T1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                                c.g[V0][0] = 0xffffffffffffffff;
                                                let t = true;
                                                c.sw(
                                                    (c.g[T1][0] as u32).wrapping_add(0x1f54),
                                                    c.g[V0][0],
                                                );
                                                if t {
                                                    break 'b_363af8;
                                                } else {
                                                    break 'b_36398c;
                                                }
                                            }
                                        }
                                    }
                                    'b_363a34: {
                                        c.cycles += 31;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[V1][0] = 0x70000000;
                                        c.g[A0][0] = 0x20000000;
                                        c.g[A3][0] = 0x70000000;
                                        c.sd(c.g[V0][0] as u32, c.g[V1][0]);
                                        c.g[A1][0] = 0xfff0000;
                                        c.g[A1][0] = c.g[A1][0] | 0xffff;
                                        c.g[S0][0] = 0u64;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                        c.sd((c.g[V0][0] as u32).wrapping_add(0x8), 0u64);
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                                        c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                                        c.sd((c.g[V0][0] as u32).wrapping_add(0x8), 0u64);
                                        c.sd(c.g[V0][0] as u32, c.g[A3][0]);
                                        c.g[V1][0] = c.lw(c.g[S5][0] as u32);
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                                        c.sw(c.g[S5][0] as u32, c.g[V1][0]);
                                        c.g[A0][0] = c.g[A0][0] & c.g[A1][0];
                                        c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                                        c.sw(c.g[T0][0] as u32, c.g[A0][0]);
                                        c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                                        c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.sw(c.g[T1][0] as u32, c.g[V0][0]);
                                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.g[S1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1f4c));
                                        if t {
                                            break 'b_363a34;
                                        } else {
                                            c.cycles += 2;
                                            c.g[A1][0] = c.g[S0][0];
                                            'l_363a10: loop {
                                                c.cycles += 9;
                                                c.g[A0][0] = c.g[S3][0];
                                                c.g[A2][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                                c.g[RA][0] = sx(0x00363a20);
                                                c.g[A3][0] = c.g[S5][0];
                                                Callee {
                                                    addr: 0x0036c790,
                                                    f: ee::s12::PS2GraphicsMan_RenderBloom,
                                                }
                                                .call(c, 0x00363a20)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                c.g[V0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                                c.g[V0][0] = ((c.g[S0][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[A1][0] = c.g[S0][0];
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x00363a10);
                                                    }
                                                    continue 'l_363a10;
                                                } else {
                                                    break 'b_363a34;
                                                }
                                            }
                                        }
                                    }
                                    'b_363a6c: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                        let t = (c.g[V0][0] as i64) <= 0;
                                        c.g[S0][0] = 0u64;
                                        if t {
                                            break 'b_363a6c;
                                        } else {
                                            c.cycles += 2;
                                            c.g[A1][0] = c.g[S0][0];
                                            'l_363a48: loop {
                                                c.cycles += 9;
                                                c.g[A0][0] = c.g[S3][0];
                                                c.g[A2][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                                c.g[RA][0] = sx(0x00363a58);
                                                c.g[A3][0] = c.g[S5][0];
                                                Callee {
                                                    addr: 0x003904a0,
                                                    f: ee::s12::PS2GraphicsMan_RenderColorFilter,
                                                }
                                                .call(c, 0x00363a58)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                c.g[V0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                                c.g[V0][0] = ((c.g[S0][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                if c.g[V0][0] != 0u64 {
                                                    c.g[A1][0] = c.g[S0][0];
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x00363a48);
                                                    }
                                                    continue 'l_363a48;
                                                } else {
                                                    break 'b_363a6c;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 25;
                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = 0xffffffffffffffff;
                                    c.g[A2][0] = 0x500000;
                                    c.g[T2][0] = 0u64;
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1cc4), c.g[V1][0]);
                                    c.g[A0][0] = c.g[FP][0];
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1420));
                                    c.ldl(7, (c.g[V0][0] as u32).wrapping_add(0x7));
                                    c.ldr(7, c.g[V0][0] as u32);
                                    c.ldl(8, (c.g[V0][0] as u32).wrapping_add(0xf));
                                    c.ldr(8, (c.g[V0][0] as u32).wrapping_add(0x8));
                                    c.g[T1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                                    c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
                                    c.sdr(7, c.g[A1][0] as u32);
                                    c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0xf));
                                    c.sdr(8, (c.g[A1][0] as u32).wrapping_add(0x8));
                                    c.sw((c.g[A1][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                                    c.sq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    c.g[RA][0] = sx(0x00363ac0);
                                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                    Callee {
                                        addr: 0x00364360,
                                        f: ee::s12::DeferMan_EmitDefaultState,
                                    }
                                    .call(c, 0x00363ac0)?;
                                    c.lq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    c.g[A0][0] = 0xffffffffffffffff;
                                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.g[V1][0] = 0x1;
                                    'l_363ad0: loop {
                                        c.cycles += 7;
                                        c.sw(c.g[V0][0] as u32, c.g[A0][0]);
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                        let t = (c.g[V1][0] as i64) >= 0;
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x00363ad0);
                                            }
                                            continue 'l_363ad0;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                            c.g[A0][0] = 0xffffffffffffffff;
                                            c.sw(
                                                (c.g[V1][0] as u32).wrapping_add(0x1f54),
                                                c.g[A0][0],
                                            );
                                            break 'b_363af8;
                                        }
                                    }
                                }
                                c.cycles += 2;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x50));
                                c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                                break 'b_363b00;
                            }
                            c.cycles += 2;
                            let t = c.g[V0][0] != 0u64;

                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x00363768);
                                }
                                continue 'l_363768;
                            } else {
                                break 'b_363b08;
                            }
                        }
                    }
                }
            }
        }
        'b_363b4c: {
            c.cycles += 4;
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
            c.g[V0][0] = c.lw(c.g[A1][0] as u32);
            let t = c.g[V0][0] != 0u64;
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
            if t {
                break 'b_363b4c;
            } else {
                c.cycles += 13;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = 0x70000000;
                c.g[A0][0] = 0xfff0000;
                c.sd(c.g[V1][0] as u32, c.g[V0][0]);
                c.g[A0][0] = c.g[A0][0] | 0xffff;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.g[V0][0] & c.g[A0][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                c.sw(c.g[A1][0] as u32, c.g[A0][0]);
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                break 'b_363b4c;
            }
        }
        'b_363b80: {
            c.cycles += 3;
            c.g[V0][0] = c.lw(c.g[A2][0] as u32);
            let t = c.g[V0][0] != 0u64;
            c.g[V1][0] = c.lw(c.g[S5][0] as u32);
            if t {
                break 'b_363b80;
            } else {
                c.cycles += 10;
                c.g[V0][0] = 0x20000000;
                c.g[A0][0] = 0x70000000;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                c.sd(c.g[V1][0] as u32, c.g[A0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                c.sw(c.g[S5][0] as u32, c.g[V0][0]);
                c.sw(c.g[A2][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw(c.g[S5][0] as u32);
                break 'b_363b80;
            }
        }
        c.cycles += 39;
        c.g[V0][0] = 0x20000000;
        c.g[A2][0] = 0x70000000;
        c.g[A0][0] = 0xfff0000;
        c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
        c.g[A0][0] = c.g[A0][0] | 0xffff;
        c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
        c.sd(c.g[V1][0] as u32, c.g[A2][0]);
        c.g[V0][0] = c.lw(c.g[S5][0] as u32);
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
        c.sw(c.g[S5][0] as u32, c.g[V0][0]);
        c.sd(c.g[A1][0] as u32, c.g[A2][0]);
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
        c.g[A0][0] = c.g[V0][0] & c.g[A0][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
        c.sw(c.g[A3][0] as u32, c.g[A0][0]);
        c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
        c.g[RA][0] = sx(0x00363be0);
        c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1f60));
        Callee {
            addr: 0x00365fa8,
            f: ee::s12::VramHeap_NodesFromScratchpad,
        }
        .call(c, 0x00363be0)?;
        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x34));
        c.g[RA][0] = sx(0x00363bec);
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x38));
        Callee {
            addr: 0x0038f300,
            f: ee::s12::SprStream_SetMode,
        }
        .call(c, 0x00363bec)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::put_words;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::ai::ai::tests::be_library;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_9;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ UV scroll

    /// The shared destructor fixture: half the seeds free a null object (the
    /// `operator delete` path stays off the heap manager) and half keep a real
    /// pointer with the flag cleared.
    pub(crate) fn destructor_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 2);
        be_library(c);
        if seed % 2 == 1 {
            c.g[A0][0] = 0;
            c.g[A1][0] = 1;
        } else {
            c.g[A0][0] = sx(DATA + (r.next_u32() & 0xfff0));
            c.g[A1][0] = sx(r.next_u32() & !1);
        }
    }

    // -----------------------------------------------------------------------
    // 0x3617b8 Floating_v27.

    // ------------------------------------------------------------------
    // Interrupts and textures.

    // ------------------------------------------------------------------
    // Graphics.

    pub(crate) fn h(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    // ------------------------------------------------------- object transforms

    // ------------------------------------------------------------------
    // Misc.

    // returns 1

    // ------------------------------------------------------------- momentum

    // -------------------------------------------------------- tex flip

    pub(crate) const DEFER: u32 = DATA + 0x1_0000;

    #[test]
    fn defer_man_emit_default_state_matches() {
        check_all(
            ee::s12::f_00364360__generated,
            defer_man_emit_default_state,
            20,
            &|c, seed| {
                let mut r = base_9(c, seed, 0x3643_60, 10);
                let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
                let pp = DATA + 0x1_1000;
                c.g[A0][0] = sx(DEFER);
                c.g[A1][0] = sx(pp);
                c.bus.write32(pp, DATA + 0x1_2000);
                // The GS state words the packet is built from.
                put_words(
                    c,
                    0x0050_1420,
                    &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                );
                put_words(c, DATA + 0x1_2000, &[0, 0, 0, 0, 0, 0, 0, 0]);
                put_words(c, 0x0050_1400, &[0, 0, 0, 0]);
                let _ = sp;
            },
        );
    }

    // ------------------------------------------------ RailModifier_UpdateBounds

    // (fakes imported above)

    // ------------------------------------------------------- vram heap

    // -- 0x00361290 IntersectInfo_dtor_2 -------------------------------------

    // -- 0x3612c0 IntersectInfo_ResetMatrix --------------------------------

    // -- Particle_v01 --------------------------------------------------------

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // -------------------------------------------- RailModifier_GetWorldMatrix

    // ------------------------------------------------------- FXLoader_ctor.

    // ------------------------------------------------ TexMan_CopyToTempTex.

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) const SELF: u32 = DATA;

    pub(crate) const PP: u32 = DATA + 0x10_0000;

    pub(crate) const PKT: u32 = DATA + 0x10_0100;

    /// `(self, type, mode, view)` with the jump table (0x492040) the game
    /// binary holds, the view-state index and a packet cursor.
    pub(crate) fn setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x4cd0, 0);
        let table = [
            0x365e20u32,
            0x364d3c,
            0x364e38,
            0x365190,
            0x365314,
            0x365624,
            0x3658d4,
            0x365d7c,
            0x365e20,
        ];
        for (i, t) in table.iter().enumerate() {
            c.bus.write32(0x0049_2040 + 4 * i as u32, *t);
        }
        for i in 0..0x400u32 {
            c.bus.write32(SELF + 0x69_cc0 + 4 * i, r.next_u32());
        }
        c.bus.write32(SELF + 0x69_cc0, r.next_u32() % 4);
        c.bus.write32(PP, PKT);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = (seed % 10) as u64;
        c.g[A2][0] = (seed / 10 % 3) as u64;
        c.g[A3][0] = (r.next_u32() % 3) as u64;
        c.g[T0][0] = PP as u64;
        c.pc = 0x0036_4cd0;
    }

    #[test]
    fn defer_man_emit_material_setup_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s12::f_00364cd0__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 12, "paths: {seen:?}");
    }

    use crate::game::fe::fepopup::tests::base_14;

    /// The render state (`this`): its context block is at `this + 0x68000`.
    pub(crate) const THIS: u32 = DATA;

    /// The three words of the state (param 2).
    pub(crate) const STATE: u32 = DATA + 0x7_0000;

    /// The write pointer slot (`pp`) and the packet buffer it points at.
    pub(crate) const PP_2: u32 = DATA + 0x7_1000;

    pub(crate) const PKT_2: u32 = DATA + 0x7_2000;

    /// The zbuffer object that `*(gp + 0x2a90)` points at.
    pub(crate) const ZBUF_OBJ: u32 = DATA + 0x7_3000;

    /// The jump table of `DeferMan_EmitMaterialSetup` (0x492040).
    pub(crate) const MATERIAL_TABLE: [u32; 9] = [
        0x365e20, 0x364d3c, 0x364e38, 0x365190, 0x365314, 0x365624, 0x3658d4, 0x365d7c, 0x365e20,
    ];

    /// Random render state, last-state words equal to the new ones in some
    /// fields and random in others, every material index 0..=8 (0 takes the
    /// early exit), every layer, and the three setup modes.
    pub(crate) fn setup_2(c: &mut Cpu, seed: u32) {
        let mut r = base_14(c, seed, 0x363c20, 0);
        for (i, t) in MATERIAL_TABLE.iter().enumerate() {
            c.bus.write32(0x0049_2040 + 4 * i as u32, *t);
        }
        for i in 0..0x400u32 {
            c.bus.write32(THIS + 0x69_cc0 + 4 * i, r.next_u32());
        }
        for i in 0..0x80u32 {
            c.bus
                .write32(THIS + 0x68000 + 0x2ec0 + 4 * i, r.next_u32() & 0xffff);
        }
        c.bus.write32(GAME_GP + 0x2a90, ZBUF_OBJ);

        let mat = seed % 9;
        let mut state = [0u32; 5];
        for w in state.iter_mut() {
            *w = r.next_u32();
        }
        state[0] = (state[0] & !0x3c0) | (mat << 6);
        put_words(c, STATE, &state);
        for k in 0..5u32 {
            let v = if (seed >> k) & 1 == 0 {
                state[k as usize]
            } else {
                r.next_u32()
            };
            c.bus.write32(THIS + 0x69ca8 + 4 * k, v);
        }
        let layer = (seed / 2) % 3;
        c.bus.write32(
            THIS + 0x69cbc,
            if seed % 3 == 0 {
                state[3] & 0x3fff_ffff
            } else {
                r.next_u32()
            },
        );
        c.bus.write32(
            THIS + 0x69cc0,
            if seed % 4 < 2 {
                layer
            } else {
                r.next_u32() % 3
            },
        );
        c.bus.write32(
            THIS + 0x69cc4,
            if seed % 5 < 2 {
                state[2] & 0x1f
            } else {
                r.next_u32() % 32
            },
        );
        c.bus.write32(PP_2, PKT_2);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(STATE);
        c.g[A2][0] = layer as u64;
        c.g[A3][0] = sx(PP_2);
        c.pc = 0x0036_3c20;
    }

    #[test]
    fn defer_man_emit_state_change_matches() {
        check(
            ee::s12::f_00363c20__generated,
            defer_man_emit_state_change,
            200,
            &setup_2,
        );
    }

    #[test]
    fn roller_modifier_ctor_matches() {
        check(
            ee::s11::f_0035da70__generated,
            roller_modifier_ctor,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35da_70, 0);
                let this = DATA + 0x1000;
                let rdata = DATA + 0x2000;
                let ii = DATA + 0x3000;
                let ci = DATA + 0x3800;
                let body = DATA + 0x5000;
                let owner = DATA + 0x6000;
                let matrix = DATA + 0x7000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(rdata);
                c.g[A2][0] = sx(ii);
                c.g[A3][0] = sx(ci);
                fill(c, &mut r, this, 0x80);
                fill(c, &mut r, rdata, 0x10);
                fill(c, &mut r, ii, 0x40);
                fill(c, &mut r, ci, 0x40);
                fill(c, &mut r, body, 0x40);
                fill(c, &mut r, owner, 0x40);
                fill(c, &mut r, matrix, 0x40);
                c.bus.write32(this + 0x178, body);
                c.bus.write32(ii + 0x50, owner);
                c.bus.write32(ii + 0x48, matrix);
                c.bus.write32(rdata + 4, r.edge_f32());
                c.bus.write32(rdata + 8, r.edge_f32());
                for g in [0x29fc, 0x29f8, 0x29f4] {
                    c.bus.write32(GAME_GP - g, r.edge_f32());
                }
            },
        );
    }

    #[test]
    fn roller_modifier_collide_matches() {
        check(
            ee::s11::f_0035edc8__generated,
            roller_modifier_collide,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35ed_c8, 0);
                let this = DATA + 0x1000;
                let world = DATA + 0x8000;
                c.g[A0][0] = sx(this);
                fill(c, &mut r, this, 0xc0);
                fill(c, &mut r, world, 0x40);
                for off in (0..0x300u32).step_by(4) {
                    c.bus.write32(this + off, r.f32(4.0));
                }
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                for g in [0x29d4, 0x29d0] {
                    c.bus.write32(GAME_GP - g, r.edge_f32());
                }
            },
        );
    }

    use crate::difftest::SP as OC1473_SP0;

    pub(crate) const OC1473_CTRL: u32 = DATA + 0x7_f800;

    pub(crate) const OC1473_MAGIC: u32 = 0x1473_c0de;

    pub(crate) const OC1473_SELF: u32 = DATA;

    pub(crate) const OC1473_GS: u32 = DATA + 0x7_0000;

    pub(crate) const OC1473_TEXMAN: u32 = DATA + 0x7_8000;

    pub(crate) const OC1473_STATES: u32 = DATA + 0x7_c000;

    pub(crate) const OC1473_NODES: u32 = DATA + 0x7_d000;

    pub(crate) const OC1473_TAILS: u32 = DATA + 0x7_e000;

    pub(crate) const OC1473_CELLS: u32 = DATA + 0x7_f000;

    pub(crate) const OC1473_PKT: u32 = DATA + 0x8_0000;

    /// Gated fake of a callee slot: logs the call (all registers) like
    /// `fakes::fake`, only when this test's gate word is set.
    macro_rules! oc1473_fake {
        ($name:ident, $prev:ident, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1473_CTRL) != OC1473_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let target = c.pc;
                let ret = c.g[RA][0] as u32;
                fakes::fake(c, target, ret);
            }
        };
    }

    oc1473_fake!(
        oc1473_f_build,
        OC1473_P_BUILD,
        ee::s12::f_00362de8__generated
    );

    oc1473_fake!(
        oc1473_f_default,
        OC1473_P_DEFAULT,
        ee::s12::f_00364360__generated
    );

    oc1473_fake!(oc1473_f_sort, OC1473_P_SORT, ee::s12::f_00364050__generated);

    oc1473_fake!(
        oc1473_f_reset,
        OC1473_P_RESET,
        ee::s12::f_003666f8__generated
    );

    oc1473_fake!(oc1473_f_mode, OC1473_P_MODE, ee::s12::f_0038f300__generated);

    oc1473_fake!(
        oc1473_f_to_spr,
        OC1473_P_TO_SPR,
        ee::s12::f_00365f68__generated
    );

    oc1473_fake!(
        oc1473_f_state,
        OC1473_P_STATE,
        ee::s12::f_00363c20__generated
    );

    oc1473_fake!(oc1473_f_bind, OC1473_P_BIND, ee::s12::f_00368660__generated);

    oc1473_fake!(oc1473_f_fog, OC1473_P_FOG, ee::s12::f_0036ac00__generated);

    oc1473_fake!(
        oc1473_f_bloom,
        OC1473_P_BLOOM,
        ee::s12::f_0036c790__generated
    );

    oc1473_fake!(
        oc1473_f_filter,
        OC1473_P_FILTER,
        ee::s12::f_003904a0__generated
    );

    oc1473_fake!(
        oc1473_f_from_spr,
        OC1473_P_FROM_SPR,
        ee::s12::f_00365fa8__generated
    );

    oc1473_fake!(
        oc1473_f_invalidate,
        OC1473_P_INV,
        ee::s13::f_00396128__generated
    );

    pub(crate) fn oc1473_install() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00362DE8),
            oc1473_f_build,
            &OC1473_P_BUILD,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00364360),
            oc1473_f_default,
            &OC1473_P_DEFAULT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00364050),
            oc1473_f_sort,
            &OC1473_P_SORT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003666F8),
            oc1473_f_reset,
            &OC1473_P_RESET,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F300),
            oc1473_f_mode,
            &OC1473_P_MODE,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00365F68),
            oc1473_f_to_spr,
            &OC1473_P_TO_SPR,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00363C20),
            oc1473_f_state,
            &OC1473_P_STATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00368660),
            oc1473_f_bind,
            &OC1473_P_BIND,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0036AC00),
            oc1473_f_fog,
            &OC1473_P_FOG,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0036C790),
            oc1473_f_bloom,
            &OC1473_P_BLOOM,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003904A0),
            oc1473_f_filter,
            &OC1473_P_FILTER,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00365FA8),
            oc1473_f_from_spr,
            &OC1473_P_FROM_SPR,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00396128),
            oc1473_f_invalidate,
            &OC1473_P_INV,
        );
    }

    pub(crate) fn oc1473_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// 0..5 buckets of 0..3 nodes each (some empty), nodes sharing a few
    /// states and texture keys (with and without a packet), pass types from a
    /// table that includes the fog (6) and bloom/filter (9) passes, 0..2
    /// views; fakes for every callee, unwinding at call `calls` (0: never).
    pub(crate) fn oc1473_setup(c: &mut Cpu, seed: u32, calls: u32) {
        oc1473_install();
        let mut r: Rng = fakes::machine(c, seed, 0x1473, calls);
        c.pc = 0x0036_3490;
        oc1473_w(c, OC1473_CTRL, OC1473_MAGIC);
        let gp = GAME_GP;
        oc1473_w(c, gp + 0x2a90, OC1473_GS);
        oc1473_w(c, gp + 0x1384, OC1473_CELLS + 0x100);
        let ring = r.next_u32();
        oc1473_w(c, OC1473_CELLS + 0x100, ring);
        oc1473_w(c, OC1473_GS + 0x18f4, OC1473_TEXMAN);
        oc1473_w(c, OC1473_GS + 0x59c0, (seed / 3) % 3);
        let n = seed % 5;
        oc1473_w(c, OC1473_SELF + 0x6_7ca4, n);
        let pa = [3u32, 6, 6, 9, 12, 0][(r.next_u32() % 6) as usize];
        let pb = [6u32, 9, 9, 3, 31, 9][(r.next_u32() % 6) as usize];
        let pc = [0u32, 6, 9, 5][(r.next_u32() % 4) as usize];
        oc1473_w(c, 0x004a_4058, pa);
        oc1473_w(c, 0x004a_405c, pb);
        oc1473_w(c, OC1473_SP0 - 0x110 + 8, pc);
        for s in 0..4u32 {
            let bits = (r.next_u32() % 32) << 5 | (r.next_u32() & !0x3e0);
            oc1473_w(c, OC1473_STATES + 0x40 * s + 8, bits);
        }
        let tex = |r: &mut Rng| -> u32 {
            if r.next_u32() % 4 == 0 {
                0xffff
            } else {
                r.next_u32() % 16
            }
        };
        let mut k = 0u32;
        for i in 0..n {
            let len = if r.next_u32() % 6 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            let head = if len == 0 { 0 } else { OC1473_NODES + 0x40 * k };
            oc1473_w(c, OC1473_SELF + 0x6_7cac + 8 * i, head);
            for j in 0..len {
                let node = OC1473_NODES + 0x40 * k;
                let state = OC1473_STATES + 0x40 * (r.next_u32() % 4);
                oc1473_w(c, node, state);
                let key = tex(&mut r) | tex(&mut r) << 16;
                oc1473_w(c, node + 4, key);
                oc1473_w(c, node + 8, r.next_u32());
                let packet = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                oc1473_w(c, node + 0xc, packet);
                oc1473_w(c, node + 0x10, OC1473_TAILS + 0x10 * k);
                let link = if j + 1 < len {
                    OC1473_NODES + 0x40 * (k + 1)
                } else {
                    0
                };
                oc1473_w(c, node + 0x18, link);
                k += 1;
            }
        }
        oc1473_w(c, OC1473_CELLS, OC1473_PKT + 0x10 * (r.next_u32() % 4));
        c.g[A0][0] = sx(OC1473_SELF);
        c.g[A1][0] = sx(OC1473_CELLS);
        c.g[A2][0] = sx(OC1473_CELLS + 0x10);
        c.g[A3][0] = sx(OC1473_CELLS + 0x30);
        c.g[T0][0] = sx(OC1473_CELLS + 0x20);
    }

    /// `PS2GraphicsMan_RenderFrame` against the generated body, fakes
    /// unwinding after any call.
    #[test]
    fn ps2_graphics_man_render_frame_matches() {
        fakes::covered(
            ee::s12::f_00363490__generated,
            ps2_graphics_man_render_frame,
            300,
            &|c, seed| oc1473_setup(c, seed, 40),
        );
    }

    /// Every call arm of the body is reached (return addresses of the calls).
    #[test]
    fn ps2_graphics_man_render_frame_reaches_every_call() {
        fakes::check_reaching(
            ee::s12::f_00363490__generated,
            ps2_graphics_man_render_frame,
            300,
            &[
                0x0036_34d4,
                0x0036_3540,
                0x0036_3548,
                0x0036_3550,
                0x0036_356c,
                0x0036_3580,
                0x0036_358c,
                0x0036_37f8,
                0x0036_3830,
                0x0036_38e8,
                0x0036_3950,
                0x0036_3a20,
                0x0036_3a58,
                0x0036_3ac0,
                0x0036_3be0,
                0x0036_3bec,
            ],
            &|c, seed| oc1473_setup(c, seed, 0),
        );
    }

    /// The seeds make many different paths (distinct cycle totals).
    #[test]
    fn ps2_graphics_man_render_frame_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1473_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s12::f_00363490__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 30, "only {} distinct paths", seen.len());
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }
}

//! `src/object/railmodifier.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;

use crate::call::Flow;
use crate::call::Frame;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// `operator delete` (`__builtin_delete`, 0x317e50).
pub(crate) const DELETE: u32 = 0x0031_7e50;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// The matrix record table of `DeferMan_InternMatrixRecord`.
pub(crate) mod matrix {}

// ---------------------------------------------------------------- UV scroll

/// `UVScrollModifier` fields.
pub(crate) mod uv {}

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;

    pub(crate) use crate::game::bx::bxstringctor::tests::be_library;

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

    // ------------------------------------------------------- object transforms

    // ------------------------------------------------------------------
    // Misc.

    // returns 1

    // ------------------------------------------------------------- momentum

    // -------------------------------------------------------- tex flip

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

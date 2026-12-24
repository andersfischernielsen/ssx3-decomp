//! `src/render/graphicsman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {}

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Emitters.

/// Emitter (descriptor) fields used by `Emitter_Update`.
pub(crate) mod emitter {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Emitters

// ---------------------------------------------------------------------------
// Emitter_Render (0x3708c0).

// ---------------------------------------------------------------------------
// Render, UI and world accessors.

// ---------------------------------------------------------------------------
// Emitter_SetDescCurveB.

// ---------------------------------------------------------------------------
// Emitter curve.

// ---------------------------------------------------------------------------
// Graphics.

// ---------------------------------------------------------------------------
// `Emitter_SetDescPathCoeffs` (0x36cef8): build the emitter's three descriptor
// vectors from the (b, c) pair — `a - 3*(b + c)`, `2*b`, `2*c` — with the
// original's COP2 macro operations.

// ---------------------------------------------------------------------------
// Plant sway matrices.

// ---------------------------------------------------------------------------
// Memory accessors: the original's `lw rt, off(base)` and friends.

// ---------------------------------------------------------------------------
// Functions.

// ---------------------------------------------------------------------------
// Emitter_UpdateDescriptor (0x36d428, graphicsman.cpp)

// ---------------------------------------------------------------------------
// DeferredDelete_AdvanceFrame (0x36a1e8, graphicsman.cpp)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_ResetBloomParams (0x36c740)

// ---------------------------------------------------------------------------
// Emitter_Save (0x370aa8)

// ---------------------------------------------------------------------------
// Emitter_BuildDescriptor.

// ---------------------------------------------------------------------------
// Emitter_RandomizeDescSeeds (0x36ccb8)

pub(crate) mod emitter_setup_callee {}

// ---------------------------------------------------------------------------
// Emitter_SetDescVelocityCurve (0x36d318)

// ---------------------------------------------------------------------------
// Emitter_InitDescriptor (0x36cbf8)

// ---------------------------------------------------------------------------
// DynamicEmitter_ctor (0x370b60)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Emitter_ctor (0x370018)
// ---------------------------------------------------------------------------

// -------------------------------------------- GraphicsMan_DestroyGridMesh

// ---------------------------------------------------------------------------
// PS2GraphicsMan_AllocBlendedMatrixHistory (0x3698e0)

pub(crate) mod oc1058_callee {}

pub(crate) mod oc1059_blur {}

// ---------------------------------------------------------------------------
// GraphicsMan_DrawIndexedTriangles (0x369cf8)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_EmitDepthFogZCopy (0x36ae20), PS2GraphicsMan_EmitDepthFogBlend (0x36b158)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::game::seg::seg_1dcd10::tests::oc1483_hook;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    // -------------------------------------------------------- emitter / UI text

    // --------------------------------------------------------- graphics

    // --------------------------------------------------------- memory card

    use crate::difftest::fakes;

    // ---- RenderBloom ------------------------------------------------------

    /// Gate word of this module's fakes (own address and magic in the machine's
    /// RAM: other tests' machines run the real callee bodies).
    pub(crate) const OC1483_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1483_MAGIC: u32 = 0x1483_f00d;

    /// Fixture layout (everything above the fakes' result pointers at
    /// `DATA..DATA+0x40100` and below the call log at `DATA+0x100000`).
    pub(crate) const OC1483_GM: u32 = DATA + 0x6_0000;

    pub(crate) const OC1483_STATE: u32 = DATA + 0x7_0000;

    pub(crate) const OC1483_CNT: u32 = DATA + 0x7_4000;

    pub(crate) const OC1483_STREAM: u32 = DATA + 0x7_8000;

    pub(crate) const OC1483_OBJ: u32 = DATA + 0x7_9000;

    pub(crate) const OC1483_PATH: u32 = DATA + 0x7_d000;

    pub(crate) const OC1483_HM: u32 = DATA + 0x8_0000;

    pub(crate) const OC1483_ARR: u32 = DATA + 0x8_8000;

    pub(crate) fn oc1483_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The display-list cursor, the packet counter block (below or above the
    /// 2600-packet limit) and the display state words the packet writers use.
    pub(crate) fn oc1483_common(c: &mut Cpu, r: &mut crate::difftest::Rng, seed: u32) {
        oc1483_w(c, OC1483_CTRL, OC1483_MAGIC);
        oc1483_w(c, GAME_GP + 0x1384, OC1483_STREAM);
        oc1483_w(c, OC1483_GM + 0xe84, OC1483_STATE);
        oc1483_w(c, OC1483_GM + 0x18f0, OC1483_CNT);
        oc1483_w(c, OC1483_GM + 0x5a00, r.next_u32());
        fill(c, r, OC1483_STATE, 8);
        let n = if seed % 4 == 0 {
            2600 + r.next_u32() % 8
        } else {
            r.next_u32() % 8
        };
        oc1483_w(c, OC1483_CNT, n);
        fill(c, r, OC1483_CNT + 0x6_8000 + 0x1cc0, 4);
    }

    /// `PS2GraphicsMan_RenderDepthFog(gm, i, fp, path)`: with the fog enabled
    /// (gp flags), rebuilds the depth-fog CLUT and queues the CLUT upload, the
    /// z copy and the blend packet around VRAM heap allocation; exits early
    /// when disabled or when the fog parameters of slot `i` are unset.
    pub(crate) fn oc1483_fog_setup(c: &mut Cpu, seed: u32) {
        oc1483_hook();
        let mut r = fakes::machine(c, seed, 0x1483_0001, 16);
        oc1483_common(c, &mut r, seed);
        oc1483_w(c, GAME_GP + 0x1234, (seed % 5 != 0) as u32);
        oc1483_w(c, GAME_GP + 0x1238, r.next_u32() & 1);
        let i = r.next_u32() % 3;
        oc1483_w(c, OC1483_GM + 0x10d8, OC1483_OBJ);
        c.bus.write16(OC1483_OBJ + 0x58, 0);
        oc1483_w(c, OC1483_OBJ + 0x5c, fakes::FAKE);
        oc1483_w(c, OC1483_GM + 0x5a80, r.next_u32());
        oc1483_w(c, OC1483_GM + 0x5a84, r.next_u32());
        oc1483_w(c, OC1483_GM + 0x18f4, OC1483_HM);
        oc1483_w(c, OC1483_HM + 0x3f50, OC1483_ARR);
        fill(c, &mut r, OC1483_ARR, 0x40);
        let rec = OC1483_GM + 0x6c64 + 32 * i;
        match seed % 3 {
            0 => {
                oc1483_w(c, rec + 0xc, 0);
                oc1483_w(c, rec + 8, 1);
            }
            1 => {
                oc1483_w(c, rec + 0xc, 0);
                oc1483_w(c, rec + 8, 0);
            }
            _ => {
                oc1483_w(c, rec + 0xc, 0x3f80_0000);
                oc1483_w(c, rec + 8, r.next_u32() & 1);
            }
        }
        oc1483_w(c, OC1483_PATH, r.next_u32());
        c.g[A0][0] = OC1483_GM as u64;
        c.g[A1][0] = i as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = OC1483_PATH as u64;
        c.pc = 0x0036_ac00;
    }
}

//! `src/fe/feridermanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::ai::computer::lh_2 as lh;

pub(crate) use crate::game::fe::fepopup::at as at_3;
pub(crate) use crate::game::fe::fepopup::lb;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lq;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw;
pub(crate) use crate::game::fe::fepopup::sb;
pub(crate) use crate::game::fe::fepopup::sq;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_f908,
        fe_module_rider_preview_load_shape_textures,
        "FEModule_RiderPreviewLoadShapeTextures",
    ),
    (
        0x0019_ee88,
        fe_module_rider_preview_render,
        "FEModule_RiderPreviewRender",
    ),
    (
        0x001a_0100,
        fe_module_rider_preview_poll_models,
        "FEModule_RiderPreviewPollModels",
    ),
    (
        0x0019_fbe0,
        fe_module_rider_preview_request_bolt_textures,
        "FEModule_RiderPreviewRequestBoltTextures",
    ),
    (
        0x0019_e7f0,
        femodule_rider_preview_request_extra_textures,
        "FEModule_RiderPreviewRequestExtraTextures",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::fe::fepopup::callee::C0019F878;
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Front-end module: preview visibility.

// ---------------------------------------------------------------------------
// Front end: preview characters.

// ---------------------------------------------------------------------------
// Rider previews: two slots 0xce0 bytes apart.

// ---------------------------------------------------------------------------
// FE module teardown, text scroll and group focus.

// ---------------------------------------------------------------------------
// Front-end rider preview.

// ---------------------------------------------------------------------------
// Rider preview bones.

/// `void func_0019F908(void* self, sPkg* pkg, int replace)` (0x19f908): load a
/// rider preview's shape textures: for every entry of the package, bind the
/// data to the already-known model id (replace) or append the entry's name
/// and a fresh id to `self`'s table.
pub fn fe_module_rider_preview_load_shape_textures(c: &mut Cpu) {
    let frame = Frame::open(c, 0xb0);
    'b_19fa48: {
        c.cycles += 17;
        frame.save(c, S0, 0xa0);
        frame.save(c, S2, 0x80);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S4, 0x60);
        c.g[S2][0] = 0u64;
        frame.save(c, S7, 0x30);
        c.g[S4][0] = c.g[A1][0];
        frame.save(c, S1, 0x90);
        frame.save(c, S3, 0x70);
        frame.save(c, S6, 0x40);
        sq(c, 30, at_3(c, SP, 0x20));
        frame.save_ra(c, 0x10);
        frame.save(c, S5, 0x50);
        c.g[S5][0] = lw(c, at_3(c, S4, 0x8));
        let t = (c.g[S5][0] as i64) <= 0;
        c.g[S7][0] = c.g[A2][0];
        if t {
            break 'b_19fa48;
        } else {
            c.cycles += 3;
            c.g[S6][0] = 0xc;
            c.g[S3][0] = sx(at_3(c, S4, 0x14));
            c.g[FP][0] = 0x4a0000;
            'l_19f958: loop {
                'b_19fa3c: {
                    'b_19fa38: {
                        'b_19f9dc: {
                            c.cycles += 21;
                            c.g[V0][0] = lw(c, r32(c, S3));
                            c.g[V1][0] = 0x4a0000;
                            c.g[A0][0] = sx(at_3(c, SP, 0x2));
                            c.g[A1][0] = 0u64;
                            c.g[S1][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
                            c.g[T1][0] = sx(at_3(c, V1, 0x19a8));
                            c.g[V0][0] = lb(c, r32(c, T1));
                            c.g[A3][0] = lb(c, at_3(c, T1, 0x1));
                            sb(c, r32(c, SP), c.g[V0][0]);
                            sb(c, at_3(c, SP, 0x1), c.g[A3][0]);
                            c.g[RA][0] = sx(0x0019f988);
                            c.g[A2][0] = 0x6;
                            if call_ptr(c, 0x00416210, 0x0019f988).is_err() {
                                return;
                            }
                            c.g[A0][0] = c.g[S4][0];
                            c.g[A1][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x0019f998);
                            c.g[A2][0] = c.g[SP][0];
                            if call_ptr(c, 0x003b3d00, 0x0019f998).is_err() {
                                return;
                            }
                            c.g[A0][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x0019f9a4);
                            c.g[A1][0] = c.g[SP][0];
                            if callee::C0019F878.call(c, 0x0019f9a4).is_err() {
                                return;
                            }
                            if (c.g[V0][0] as i64) < 0 {
                                c.g[A0][0] = lw(c, at_3(c, S0, 0x18));
                                break 'b_19f9dc;
                            } else {
                                c.cycles += 2;
                                let t = c.g[S7][0] == 0u64;
                                c.g[T0][0] = lw(c, r32(c, GP).wrapping_sub(0x854));
                                if t {
                                    break 'b_19fa38;
                                } else {
                                    c.cycles += 10;
                                    c.g[A1][0] = c.g[V0][0];
                                    c.g[A2][0] = c.g[S1][0];
                                    c.g[A3][0] = 0x1;
                                    c.g[V0][0] = lw(c, at_3(c, T0, 0x10d8));
                                    c.g[A0][0] = lh(c, at_3(c, V0, 0x180));
                                    c.g[V1][0] = lw(c, at_3(c, V0, 0x184));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0019f9d4);
                                    c.g[A0][0] = sx(r32(c, T0).wrapping_add(r32(c, A0)));
                                    if call_ptr(c, t, 0x0019f9d4).is_err() {
                                        return;
                                    }
                                    let t = true;
                                    c.g[S2][0] = sx(at_3(c, S2, 0x1));
                                    if t {
                                        break 'b_19fa3c;
                                    } else {
                                        break 'b_19f9dc;
                                    }
                                }
                            }
                        }
                        c.cycles += 23;
                        c.g[A1][0] = c.g[SP][0];
                        c.mult(0, V0, A0, S6);
                        c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, S0)));
                        c.g[RA][0] = sx(0x0019f9f0);
                        c.g[A0][0] = sx(at_3(c, A0, 0x20));
                        if call_ptr(c, 0x004166f4, 0x0019f9f0).is_err() {
                            return;
                        }
                        c.g[T2][0] = lw(c, r32(c, GP).wrapping_sub(0x854));
                        c.g[A1][0] = c.g[S1][0];
                        c.g[A2][0] = sx(at_3(c, FP, 0x19b0));
                        c.g[A3][0] = 0u64;
                        c.g[V1][0] = lw(c, at_3(c, T2, 0x10d8));
                        c.g[T0][0] = 0x1;
                        c.g[T1][0] = 0xffffffffffffffff;
                        c.g[A0][0] = lh(c, at_3(c, V1, 0x170));
                        c.g[V0][0] = lw(c, at_3(c, V1, 0x174));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x0019fa1c);
                        c.g[A0][0] = sx(r32(c, T2).wrapping_add(r32(c, A0)));
                        if call_ptr(c, t, 0x0019fa1c).is_err() {
                            return;
                        }
                        c.g[V1][0] = lw(c, at_3(c, S0, 0x18));
                        c.mult(0, A0, V1, S6);
                        c.g[V1][0] = sx(r32(c, A0).wrapping_add(r32(c, S0)));
                        sw(c, at_3(c, V1, 0x1c), c.g[V0][0]);
                        c.g[V0][0] = lw(c, at_3(c, S0, 0x18));
                        c.g[V0][0] = sx(at_3(c, V0, 0x1));
                        sw(c, at_3(c, S0, 0x18), c.g[V0][0]);
                        break 'b_19fa38;
                    }
                    c.cycles += 1;
                    c.g[S2][0] = sx(at_3(c, S2, 0x1));
                    break 'b_19fa3c;
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S5][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S3][0] = sx(at_3(c, S3, 0x8));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x0019f958);
                    }
                    continue 'l_19f958;
                } else {
                    break 'b_19fa48;
                }
            }
        }
    }
    c.cycles += 12;
    frame.restore(c, S0, 0xa0);
    frame.restore(c, S1, 0x90);
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore(c, S4, 0x60);
    frame.restore(c, S5, 0x50);
    frame.restore(c, S6, 0x40);
    frame.restore(c, S7, 0x30);
    lq(c, 30, at_3(c, SP, 0x20));
    c.g[RA][0] = ld(c, at_3(c, SP, 0x10));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at_3(c, SP, 0xb0));
    c.pc = t;
    return;
}

// ---------------------------------------------------------------------------
// Irradiance_AddCameraRelativeLight (0x389cb8).

// ---------------------------------------------------------------------------
// FEModule_RiderPreviewApplyTransform (0x19f2d0)

/// Preview fields: the rider model, the two pose halves (0x20 bytes each),
/// the two bones reset to the identity, the "single pose" flag, dirty flag.
pub(crate) const RIDER_PREVIEW_MODEL: u32 = 0x8;

pub(crate) const RIDER_PREVIEW_DIRTY: u32 = 0x14;

// ---------------------------------------------------------------------------
// FEModule_RiderPreviewRender (0x19ee88)

/// Preview fields read by the render: the rider type, a pending load, the
/// "outfit" override, the draw layer and the attached effects.
pub(crate) const RIDER_PREVIEW_TYPE: u32 = 0x0;

pub(crate) const RIDER_PREVIEW_LAYER: u32 = 0xc2c;

pub(crate) const RIDER_PREVIEW_FX: u32 = 0xc70;

pub(crate) const RIDER_PREVIEW_OUTFIT: u32 = 0xcd0;

pub(crate) const RIDER_PREVIEW_PENDING: u32 = 0xcd4;

/// `void FEModule_RiderPreviewRender(FERiderPreview* self)` (0x19ee88): draw
/// the front-end rider preview once it is loaded and posed: build its light
/// set (the irradiance entry for its type, types 7/8 and outfit-overridden
/// 0/7/8 using type 6's, plus a light relative to the root bone), set it on
/// the graphics manager, draw the model (at the preview's layer, if any) and
/// its attached effects, then restore the draw state's layer field.
pub fn fe_module_rider_preview_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0xe0);
        frame.save(c, S0, 0xd0);
        frame.save(c, S1, 0xc0);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0xb0);
        'exit: {
            let s0 = c.g[S0][0] as u32;
            c.g[V0][0] = c.lw(s0.wrapping_add(RIDER_PREVIEW_PENDING));
            if (c.g[V0][0] as i64) >= 0 {
                break 'exit;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw(s0.wrapping_add(RIDER_PREVIEW_MODEL));
            if c.g[V0][0] == 0 {
                break 'exit;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw(s0.wrapping_add(RIDER_PREVIEW_DIRTY));
            if c.g[V0][0] == 0 {
                break 'exit;
            }
            c.cycles += 5;
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x0038_9260, 0x0019_eec8)?; // Irradiance_Clear(&lights)
                                                    // The light type (a0).
            let s0 = c.g[S0][0] as u32;
            c.g[V0][0] = c.lw(s0.wrapping_add(RIDER_PREVIEW_OUTFIT));
            let outfit = c.g[V0][0] != 0;
            c.g[A0][0] = c.lw(s0.wrapping_add(RIDER_PREVIEW_TYPE));
            let lt = |c: &mut Cpu, n: i64| ((c.g[A0][0] as i64) < n) as u64;
            // 0: from 0x19eef8 (v0 = type < 9), 1: 0x19eefc (v0 set), 2: 0x19ef0c.
            let mut stage = 0;
            if outfit {
                c.cycles += 2;
                if c.g[A0][0] == 0 {
                    c.g[A0][0] = 0x6;
                } else {
                    c.cycles += 2;
                    let negative = (c.g[A0][0] as i64) < 0;
                    c.g[V0][0] = lt(c, 9);
                    if !negative {
                        c.cycles += 2;
                        let big = c.g[V0][0] == 0;
                        c.g[V0][0] = lt(c, 7);
                        if big {
                            stage = 2;
                        } else {
                            c.cycles += 2;
                            let small = c.g[V0][0] != 0;
                            c.g[V0][0] = lt(c, 9);
                            if small {
                                stage = 1;
                            } else {
                                c.cycles += 1;
                                c.g[A0][0] = 0x6;
                            }
                        }
                    }
                }
            }
            if stage == 0 {
                c.cycles += 1;
                c.g[V0][0] = lt(c, 9);
                stage = 1;
            }
            if stage == 1 {
                c.cycles += 2;
                let big = c.g[V0][0] == 0;
                c.g[V1][0] = lt(c, 7);
                if !big {
                    c.cycles += 2;
                    c.g[V0][0] = 0x6;
                    if c.g[V1][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                }
            }
            // The type's irradiance entry (jump table at 0x460b40).
            c.cycles += 3;
            c.g[V0][0] = (c.g[A0][0] < 0xa) as u64;
            let in_table = c.g[V0][0] != 0;
            c.g[V0][0] = 0x46_0000;
            if in_table {
                c.cycles += 6;
                c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xb40));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                let (cycles, name) = match c.g[A0][0] as u32 {
                    0x0019_ef30 => (5, 0x1620),
                    0x0019_ef44 => (5, 0x1628),
                    0x0019_ef58 => (5, 0x1980),
                    0x0019_ef6c => (5, 0x1638),
                    0x0019_ef80 => (5, 0x1640),
                    0x0019_ef94 => (5, 0x1988),
                    0x0019_efa8 => (5, 0x1650),
                    0x0019_efbc => (5, 0x1990),
                    0x0019_efd0 => (5, 0x1660),
                    0x0019_efe4 => (4, 0x1998),
                    t => {
                        c.jump_out(t, 0x0019_ee88, 0x0019_f134);
                        return Ok(());
                    }
                };
                c.cycles += cycles;
                c.g[A0][0] = 0x50_0000;
                c.g[A1][0] = 0x4a_0000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x47f8));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(name));
                c.cycles += 11;
                rider_preview_add_light(c, 0x0019_effc, 0x0019_f018)?;
            } else {
                c.cycles += 13;
                c.g[A0][0] = 0x50_0000;
                c.g[A1][0] = 0x4a_0000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x47f8));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x19a0));
                rider_preview_add_light(c, 0x0019_f034, 0x0019_f050)?;
            }
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RIDER_PREVIEW_MODEL));
            // A light at the root bone.
            c.cycles += 30;
            c.g[A2][0] = 0x4a_0000;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1978));
            c.g[A1][0] = 0;
            call_ptr(c, 0x0031_0c48, 0x0019_f064)?; // RiderModel_GetBoneSkelIndex(model, 0, name)
            let sp_ = sp(c);
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RIDER_PREVIEW_MODEL));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 12);
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
            c.g[A1][0] = sx(sp_.wrapping_add(0xa0));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
            // The skeleton is a typed array: write it back before reading its block.
            c.release_object(c.g[A2][0] as u32);
            c.lq(V1, c.g[V0][0] as u32);
            c.sq(V1, sp_.wrapping_add(0xa0));
            call_ptr(c, 0x0038_9cb8, 0x0019_f090)?; // Irradiance_AddCameraRelativeLight
                                                    // GrMan->SetLights(&lights, 1) (vtable slot 0x228).
            let gp = c.g[GP][0] as u32;
            c.g[A3][0] = c.lw(gp.wrapping_sub(0x854));
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = 0x1;
            c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10d8));
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x228));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x22c));
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0019_f0b0)?;
            // The draw state's layer field (bits 5..9): keep the old one in s1.
            let gp = c.g[GP][0] as u32;
            c.g[V0][0] = c.lw(gp.wrapping_sub(0x854));
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RIDER_PREVIEW_LAYER));
            c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
            c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = c.g[A0][0] & 0x3e0;
            let no_layer = (c.g[V1][0] as i64) < 0;
            c.g[S1][0] = sx((c.g[V0][0] as u32) >> 5);
            if !no_layer {
                c.cycles += 6;
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V0][0] = 0xffff_ffff_ffff_fc1f;
                c.g[V0][0] &= c.g[A0][0];
                c.g[V1][0] &= 0x3e0;
                c.g[V0][0] |= c.g[V1][0];
                c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            }
            c.cycles += 16;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RIDER_PREVIEW_MODEL));
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            call_ptr(c, 0x0031_0640, 0x0019_f0f8)?; // RiderModel_Render(model, 0, 0, 0)
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RIDER_PREVIEW_FX));
            call_ptr(c, 0x002f_2088, 0x0019_f100)?; // AttachedEmitterFX_Render
            let gp = c.g[GP][0] as u32;
            c.g[A0][0] = c.lw(gp.wrapping_sub(0x854));
            c.g[A1][0] = 0xffff_ffff_ffff_fc1f;
            c.g[A2][0] = sx((c.g[S1][0] as u32) << 5);
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
            c.g[V0][0] &= c.g[A1][0];
            c.g[V0][0] |= c.g[A2][0];
            c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        }
        frame.restore(c, S0, 0xd0);
        c.cycles += 4;
        frame.restore(c, S1, 0xc0);
        frame.restore_ra(c, 0xb0);
        frame.close(c);
        Ok(())
    })
}

/// `Irradiance_AddScaled(&lights, Irradiance_GetEntryByName(set, name),
/// 0x504810, 1.0)` (a0/a1 = set, name are set).
pub(crate) fn rider_preview_add_light(
    c: &mut Cpu,
    ret_get: u32,
    ret_add: u32,
) -> crate::call::Flow {
    call_ptr(c, 0x0038_ac20, ret_get)?; // Irradiance_GetEntryByName
    c.g[A2][0] = 0x50_0000;
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 12);
    c.g[A1][0] = c.g[V0][0];
    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4810));
    c.g[A0][0] = c.g[SP][0];
    call_ptr(c, 0x0038_9590, ret_add)?; // Irradiance_AddScaled
    Ok(())
}

/// `int FEModule_RiderPreviewPollModels(RiderPreview* self)` (the C++ `cFERider_isDoneLoadingModels`): once per poll, checks that every bolt file holding one of the rider's profile parts is loaded; when all are, builds each part's model from the bolt's MDF archive, adds it to the preview's anim model, releases the file and clears the slot. Returns 1 when done (or already done, +0xcbc set), else 0.
/// Transcribed from the generated body (registers, cycles and call order kept).
#[allow(
    unused_variables,
    unused_assignments,
    unreachable_code,
    unused_parens,
    unused_mut
)]
pub fn fe_module_rider_preview_poll_models(c: &mut Cpu) {
    ssx3_ee_rt::prof::enter(c, 0x001a0100);
    'b_1a032c: {
        'b_1a0328: {
            c.cycles += 15;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[S2][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xcbc));
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = 0x1;
            if t {
                break 'b_1a0328;
            } else {
                'b_1a01cc: {
                    c.cycles += 17;
                    c.g[RA][0] = sx(0x001a0144);
                    c.pc = 0x0014dc80;
                    call_indirect(c, 0x0014dc80);
                    if c.pc != 0x001a0144 {
                        return;
                    }
                    c.g[V1][0] = 0x1;
                    c.g[A0][0] = c.g[V0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.g[RA][0] = sx(0x001a0158);
                    c.g[A1][0] = 0x9;
                    c.pc = 0x0014dd58;
                    call_indirect(c, 0x0014dd58);
                    if c.pc != 0x001a0158 {
                        return;
                    }
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001a0168);
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32));
                    c.pc = 0x0014ad28;
                    call_indirect(c, 0x0014ad28);
                    if c.pc != 0x001a0168 {
                        return;
                    }
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[S6][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28c));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x7c));
                    let t = (c.g[S6][0] as i64) <= 0;
                    c.g[S7][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1a70));
                    if t {
                        break 'b_1a01cc;
                    } else {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
                        c.g[S0][0] = c.g[S6][0];
                        c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        'l_1a0190: loop {
                            'b_1a01c0: {
                                c.cycles += 6;
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1788));
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                                c.g[RA][0] = sx(0x001a01a0);
                                c.g[A2][0] = c.lh((c.g[S1][0] as u32));
                                c.pc = 0x0019cbe0;
                                ee::s03::f_0019cbe0(c);
                                if c.pc != 0x001a01a0 {
                                    return;
                                }
                                let t = (c.g[V0][0] as i64) < 0;
                                c.g[A2][0] = c.g[V0][0];
                                if t {
                                    break 'b_1a01c0;
                                } else {
                                    c.cycles += 6;
                                    c.g[A1][0] = c.lw((c.g[S2][0] as u32));
                                    c.g[RA][0] = sx(0x001a01b4);
                                    c.g[A0][0] = c.g[S7][0];
                                    c.pc = 0x0019e238;
                                    ee::s03::f_0019e238(c);
                                    if c.pc != 0x001a01b4 {
                                        return;
                                    }
                                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                                    if c.g[V0][0] == 0 {
                                        c.g[V1][0] = 0u64;
                                    }
                                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                                    break 'b_1a01c0;
                                }
                            }
                            c.cycles += 3;
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                            let t = c.g[S0][0] != 0u64;
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x001a0190);
                                }
                                continue 'l_1a0190;
                            } else {
                                break 'b_1a01cc;
                            }
                        }
                    }
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                let t = c.g[V0][0] == 0u64;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                if t {
                    break 'b_1a032c;
                } else {
                    c.cycles += 2;
                    let t = (c.g[S6][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        break 'b_1a0328;
                    } else {
                        c.cycles += 2;
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
                        'l_1a01e8: loop {
                            'b_1a0318: {
                                c.cycles += 11;
                                c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1788));
                                c.g[S1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                                c.g[A2][0] = c.lh((c.g[S1][0] as u32));
                                c.g[RA][0] = sx(0x001a0208);
                                c.g[FP][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.pc = 0x0019cbe0;
                                ee::s03::f_0019cbe0(c);
                                if c.pc != 0x001a0208 {
                                    return;
                                }
                                c.g[S4][0] = c.g[V0][0];
                                if (c.g[S4][0] as i64) < 0 {
                                    c.g[S0][0] = c.g[FP][0];
                                    break 'b_1a0318;
                                } else {
                                    'b_1a0240: {
                                        c.cycles += 9;
                                        c.g[RA][0] = sx(0x001a021c);
                                        c.g[A0][0] = c.g[SP][0];
                                        c.pc = 0x00314978;
                                        call_indirect(c, 0x00314978);
                                        if c.pc != 0x001a021c {
                                            return;
                                        }
                                        c.g[A1][0] = c.lw((c.g[S2][0] as u32));
                                        c.g[A0][0] = c.g[S7][0];
                                        c.g[RA][0] = sx(0x001a022c);
                                        c.g[A2][0] = c.g[S4][0];
                                        c.pc = 0x0019e2b0;
                                        ee::s03::f_0019e2b0(c);
                                        if c.pc != 0x001a022c {
                                            return;
                                        }
                                        c.g[S5][0] = c.g[V0][0];
                                        let t = c.g[S5][0] == 0u64;
                                        c.g[A0][0] = c.g[SP][0];
                                        if t {
                                            break 'b_1a0240;
                                        } else {
                                            c.cycles += 2;
                                            c.g[RA][0] = sx(0x001a0240);
                                            c.g[A1][0] = c.g[S5][0];
                                            c.pc = 0x00314a40;
                                            call_indirect(c, 0x00314a40);
                                            if c.pc != 0x001a0240 {
                                                return;
                                            }
                                            break 'b_1a0240;
                                        }
                                    }
                                    'b_1a030c: {
                                        c.cycles += 3;
                                        c.g[V0][0] =
                                            ((c.g[S0][0] as i64) < (c.g[S6][0] as i64)) as u64;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[A0][0] = c.g[SP][0];
                                        if t {
                                            break 'b_1a030c;
                                        } else {
                                            c.cycles += 1;
                                            c.g[S3][0] = sx((c.g[S6][0] as u32)
                                                .wrapping_sub((c.g[S0][0] as u32)));
                                            'l_1a0250: loop {
                                                'b_1a0300: {
                                                    c.cycles += 6;
                                                    c.g[A0][0] = c
                                                        .lw((c.g[GP][0] as u32)
                                                            .wrapping_sub(0x1788));
                                                    c.g[A1][0] =
                                                        c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                                                    c.g[RA][0] = sx(0x001a0260);
                                                    c.g[A2][0] = c.lh((c.g[S1][0] as u32));
                                                    c.pc = 0x0019cbe0;
                                                    ee::s03::f_0019cbe0(c);
                                                    if c.pc != 0x001a0260 {
                                                        return;
                                                    }
                                                    if c.g[V0][0] != c.g[S4][0] {
                                                        c.g[S3][0] =
                                                            sx((c.g[S3][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        break 'b_1a0300;
                                                    } else {
                                                        'b_1a02dc: {
                                                            c.cycles += 2;
                                                            if c.g[S5][0] == 0u64 {
                                                                c.g[A1][0] =
                                                                    c.lw((c.g[S2][0] as u32));
                                                                break 'b_1a02dc;
                                                            } else {
                                                                'b_1a02ac: {
                                                                    'b_1a029c: {
                                                                        c.cycles += 9;
                                                                        c.g[RA][0] = sx(0x001a0278);
                                                                        c.pc = 0x0014bdb8;
                                                                        call_indirect(
                                                                            c, 0x0014bdb8,
                                                                        );
                                                                        if c.pc != 0x001a0278 {
                                                                            return;
                                                                        }
                                                                        c.g[S0][0] = c.g[V0][0];
                                                                        c.g[A1][0] =
                                                                            c.lw(
                                                                                (c.g[S2][0] as u32)
                                                                            );
                                                                        c.g[A2][0] =
                                                                            c.lh(
                                                                                (c.g[S1][0] as u32)
                                                                            );
                                                                        c.g[RA][0] = sx(0x001a028c);
                                                                        c.g[A0][0] = c.g[S0][0];
                                                                        c.pc = 0x0014d448;
                                                                        call_indirect(
                                                                            c, 0x0014d448,
                                                                        );
                                                                        if c.pc != 0x001a028c {
                                                                            return;
                                                                        }
                                                                        let t = (c.g[V0][0] as i64)
                                                                            >= 0;
                                                                        c.g[A0][0] = c.g[V0][0];
                                                                        if t {
                                                                            break 'b_1a029c;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            let t = true;
                                                                            c.g[S0][0] = 0u64;
                                                                            if t {
                                                                                break 'b_1a02ac;
                                                                            } else {
                                                                                break 'b_1a029c;
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 4;
                                                                    c.g[V0][0] = 0x38;
                                                                    c.g[V1][0] = c
                                                                        .lw((c.g[S0][0] as u32)
                                                                            .wrapping_add(0x4));
                                                                    c.mult(0, 2, 4, 2);
                                                                    c.g[S0][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            (c.g[V0][0] as u32),
                                                                        ));
                                                                    break 'b_1a02ac;
                                                                }
                                                                c.cycles += 3;
                                                                c.g[A1][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x18));
                                                                if c.g[A1][0] == 0u64 {
                                                                    c.g[A1][0] =
                                                                        c.lw((c.g[S2][0] as u32));
                                                                    break 'b_1a02dc;
                                                                } else {
                                                                    'b_1a02d8: {
                                                                        c.cycles += 4;
                                                                        c.g[RA][0] = sx(0x001a02c0);
                                                                        c.g[A0][0] = c.g[SP][0];
                                                                        c.pc = 0x00314c00;
                                                                        call_indirect(
                                                                            c, 0x00314c00,
                                                                        );
                                                                        if c.pc != 0x001a02c0 {
                                                                            return;
                                                                        }
                                                                        let t = c.g[V0][0] == 0u64;
                                                                        c.g[A2][0] = c.g[V0][0];
                                                                        if t {
                                                                            break 'b_1a02d8;
                                                                        } else {
                                                                            c.cycles += 4;
                                                                            c.g[A3][0] = c.lb((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(0x1));
                                                                            c.g[A0][0] = c.lw((c.g
                                                                                [S2][0]
                                                                                as u32)
                                                                                .wrapping_add(0x8));
                                                                            c.g[RA][0] =
                                                                                sx(0x001a02d8);
                                                                            c.g[A1][0] = 0u64;
                                                                            c.pc = 0x0030d8b8;
                                                                            call_indirect(
                                                                                c, 0x0030d8b8,
                                                                            );
                                                                            if c.pc != 0x001a02d8 {
                                                                                return;
                                                                            }
                                                                            break 'b_1a02d8;
                                                                        }
                                                                    }
                                                                    c.cycles += 1;
                                                                    c.g[A1][0] =
                                                                        c.lw((c.g[S2][0] as u32));
                                                                    break 'b_1a02dc;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 9;
                                                        c.g[A0][0] = c.g[S7][0];
                                                        c.g[RA][0] = sx(0x001a02e8);
                                                        c.g[A2][0] = c.g[S4][0];
                                                        c.pc = 0x0019dc20;
                                                        ee::s03::f_0019dc20(c);
                                                        if c.pc != 0x001a02e8 {
                                                            return;
                                                        }
                                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32)
                                                            .wrapping_sub(0x1788));
                                                        c.g[A3][0] = 0xffffffffffffffff;
                                                        c.g[A1][0] = c
                                                            .lw((c.g[S2][0] as u32)
                                                                .wrapping_add(0x4));
                                                        c.g[RA][0] = sx(0x001a02fc);
                                                        c.g[A2][0] = c.lh((c.g[S1][0] as u32));
                                                        c.pc = 0x0019cc30;
                                                        ee::s03::f_0019cc30(c);
                                                        if c.pc != 0x001a02fc {
                                                            return;
                                                        }
                                                        c.g[S3][0] =
                                                            sx((c.g[S3][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        break 'b_1a0300;
                                                    }
                                                }
                                                c.cycles += 2;
                                                let t = c.g[S3][0] != 0u64;
                                                c.g[S1][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x001a0250);
                                                    }
                                                    continue 'l_1a0250;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[A0][0] = c.g[SP][0];
                                                    break 'b_1a030c;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 3;
                                    c.g[RA][0] = sx(0x001a0314);
                                    c.g[A1][0] = 0x2;
                                    c.pc = 0x00314988;
                                    call_indirect(c, 0x00314988);
                                    if c.pc != 0x001a0314 {
                                        return;
                                    }
                                    c.g[S0][0] = c.g[FP][0];
                                    break 'b_1a0318;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S6][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x001a01e8);
                                }
                                continue 'l_1a01e8;
                            } else {
                                c.cycles += 1;
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                                break 'b_1a0328;
                            }
                        }
                    }
                }
            }
        }
        c.cycles += 1;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
        break 'b_1a032c;
    }
    c.cycles += 11;
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
    c.pc = t;
    return;
}

/// `void FEModule_RiderPreviewRequestBoltTextures(FERider* self, BoltList* list,
/// ?, bool keepLoaded)` (0x19fbe0, frame 0x190): releases the rider's current
/// bolt textures, clears the two done flags (+0xcb8, +0xcc0), then for every
/// body-part entry of the character whose bolt has no texture slot yet and
/// carries flag 0x10, builds its file name, acquires the bolt file and records
/// the slot; finally prioritises the character's textures.
pub fn fe_module_rider_preview_request_bolt_textures(c: &mut Cpu) {
    guest(c, |c| {
        'b_19fd20: {
            c.cycles += 37;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x190));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
            c.g[S1][0] = c.g[A0][0];
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
            c.g[S4][0] = c.g[A1][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x100), c.g[RA][0]);
            c.g[RA][0] = sx(0x0019fc18);
            c.g[S7][0] = c.g[A3][0];
            call_ptr(c, 0x0014dc80, 0x0019fc18)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x0019fc24);
            c.g[A1][0] = 0x9;
            call_ptr(c, 0x0014dd58, 0x0019fc24)?;
            c.g[RA][0] = sx(0x0019fc2c);
            c.g[S6][0] = c.g[V0][0];
            call_ptr(c, 0x0014bdb8, 0x0019fc2c)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            c.g[S0][0] = c.g[V0][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S4][0];
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x7c));
            c.g[RA][0] = sx(0x0019fc48);
            c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1a70));
            call_ptr(c, 0x0019fa78, 0x0019fc48)?;
            c.g[A1][0] = c.lw(c.g[S1][0] as u32);
            c.g[A0][0] = c.g[S0][0];
            c.sw((c.g[S1][0] as u32).wrapping_add(0xcb8), 0u64);
            c.g[RA][0] = sx(0x0019fc5c);
            c.sw((c.g[S1][0] as u32).wrapping_add(0xcc0), 0u64);
            call_ptr(c, 0x0014d988, 0x0019fc5c)?;
            c.g[A1][0] = c.lw(c.g[S1][0] as u32);
            c.g[S3][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x0019fc6c);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x0014d998, 0x0019fc6c)?;
            let empty = (c.g[S3][0] as i64) <= 0;
            c.g[S2][0] = c.g[V0][0];
            if empty {
                break 'b_19fd20;
            }
            c.cycles += 1;
            'l_19fc78: loop {
                'b_19fca4: {
                    'b_19fca0: {
                        c.cycles += 7;
                        c.g[V0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x4));
                        c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x288));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[V0][0] = c.lh(c.g[V0][0] as u32);
                        let neg = (c.g[V0][0] as i64) < 0;
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        if neg {
                            break 'b_19fca0;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        break 'b_19fca4;
                    }
                    c.cycles += 1;
                    c.g[S0][0] = 0u64;
                }
                'b_19fd18: {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1788));
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x0019fcb4);
                    c.g[A2][0] = c.lh(c.g[S0][0] as u32);
                    call_ptr(c, 0x0019cce8, 0x0019fcb4)?;
                    if (c.g[V0][0] as i64) >= 0 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1));
                        break 'b_19fd18;
                    }
                    'b_19fd14: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x2));
                        c.g[V0][0] &= 0x10;
                        let no_flag = c.g[V0][0] == 0u64;
                        c.g[A0][0] = c.g[S6][0];
                        if no_flag {
                            break 'b_19fd14;
                        }
                        c.cycles += 7;
                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        c.g[A2][0] = c.lw(c.g[S1][0] as u32);
                        c.g[A3][0] = c.g[S2][0];
                        c.g[RA][0] = sx(0x0019fce0);
                        c.g[T0][0] = c.g[SP][0];
                        call_ptr(c, 0x0014b988, 0x0019fce0)?;
                        let no_name = c.g[V0][0] == 0u64;
                        c.g[A0][0] = c.g[S5][0];
                        if no_name {
                            break 'b_19fd14;
                        }
                        c.cycles += 11;
                        c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                        c.g[A2][0] = c.g[SP][0];
                        c.g[A3][0] = 0xb;
                        c.g[T0][0] = c.g[S7][0];
                        c.g[RA][0] = sx(0x0019fd00);
                        c.g[T1][0] = 0x1;
                        call_ptr(c, 0x0019da10, 0x0019fd00)?;
                        c.g[A2][0] = c.lh(c.g[S0][0] as u32);
                        c.g[A3][0] = c.g[V0][0];
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1788));
                        c.g[RA][0] = sx(0x0019fd14);
                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        call_ptr(c, 0x0019cd38, 0x0019fd14)?;
                    }
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1));
                }
                c.cycles += 2;
                let more = c.g[S3][0] != 0u64;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x38));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0019fc78);
                    }
                    continue 'l_19fc78;
                }
                break 'b_19fd20;
            }
        }
        c.cycles += 14;
        c.g[A1][0] = c.lw(c.g[S1][0] as u32);
        c.g[RA][0] = sx(0x0019fd2c);
        c.g[A0][0] = c.g[S5][0];
        call_ptr(c, 0x0019e070, 0x0019fd2c)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x100));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
        c.pc = t;
        Ok(())
    })
}

/// `void FEModule_RiderPreviewRequestExtraTextures(FEModule* self)`
/// (0x19e7f0): for the character's bolt entries of type 6, request the
/// texture of each one that has no texture slot yet (`BoltFile_Acquire` +
/// `SetTextureSlot`).
pub fn femodule_rider_preview_request_extra_textures(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 35;
        let frame = Frame::open(c, 0x190);
        c.g[V0][0] = c.lw(r32(c, GP).wrapping_sub(0x848));
        frame.save(c, S0, 0x180);
        frame.save(c, S1, 0x170);
        frame.save(c, S2, 0x160);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S4, 0x140);
        frame.save(c, S5, 0x130);
        frame.save(c, S6, 0x120);
        frame.save(c, S3, 0x150);
        frame.save(c, S7, 0x110);
        frame.save_ra(c, 0x100);
        c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x7c));
        c.g[S6][0] = sx(r32(c, V1).wrapping_add(0x1a70));
        call_ptr(c, 0x0014_dc80, 0x0019_e82c)?; // cBE_getBE
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 9;
        call_ptr(c, 0x0014_dd58, 0x0019_e838)?; // BELibrary_GetInterface
        c.g[S5][0] = c.g[V0][0];
        call_ptr(c, 0x0014_bdb8, 0x0019_e840)?; // Bolts_GetDB
        c.g[A2][0] = c.lw(r32(c, S1));
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = c.lw(r32(c, S1).wrapping_add(4));
        c.g[A0][0] = c.g[S5][0];
        call_ptr(c, 0x0014_ad28, 0x0019_e854)?; // BE_GetCharProfileData
        c.g[A1][0] = c.lw(r32(c, S1));
        c.g[A0][0] = c.g[S0][0];
        c.g[S4][0] = c.g[V0][0];
        call_ptr(c, 0x0014_d998, 0x0019_e864)?; // Bolts_GetCharBolts
        c.g[A1][0] = c.lw(r32(c, S1));
        c.g[S2][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0014_d988, 0x0019_e874)?; // Bolts_GetCharBoltCount
        let empty = (c.g[V0][0] as i64) <= 0;
        c.sw(r32(c, S1).wrapping_add(0xcb8), 0);
        if !empty {
            c.cycles += 3;
            c.g[S3][0] = c.g[V0][0];
            c.g[S7][0] = 6;
            loop {
                'next_bolt: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lb(r32(c, S2).wrapping_add(3));
                    if c.g[V0][0] != c.g[S7][0] {
                        c.g[S3][0] = sx(r32(c, S3).wrapping_sub(1));
                        break 'next_bolt;
                    }
                    'have_tex: {
                        'no_tex: {
                            c.cycles += 7;
                            c.g[V0][0] = c.lh(r32(c, S2).wrapping_add(4));
                            c.g[V1][0] = c.lw(r32(c, S4).wrapping_add(0x288));
                            c.g[V0][0] = sx(r32(c, V0) << 1);
                            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
                            c.g[V0][0] = c.lh(r32(c, V0));
                            let neg = (c.g[V0][0] as i64) < 0;
                            c.g[V0][0] = sx(r32(c, V0) << 2);
                            if neg {
                                break 'no_tex;
                            }
                            c.cycles += 3;
                            c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x290));
                            c.g[S0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
                            break 'have_tex;
                        }
                        c.cycles += 1;
                        c.g[S0][0] = 0;
                    }
                    c.cycles += 6;
                    c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x1788));
                    c.g[A1][0] = c.lw(r32(c, S1).wrapping_add(4));
                    c.g[A2][0] = c.lh(r32(c, S0));
                    call_ptr(c, 0x0019_cce8, 0x0019_e8d0)?; // GetTextureSlot
                    if (c.g[V0][0] as i64) >= 0 {
                        c.g[S3][0] = sx(r32(c, S3).wrapping_sub(1));
                        break 'next_bolt;
                    }
                    'request: {
                        c.cycles += 8;
                        c.g[A1][0] = c.lw(r32(c, S1).wrapping_add(4));
                        c.g[A0][0] = c.g[S5][0];
                        c.g[A2][0] = c.lw(r32(c, S1));
                        c.g[A3][0] = c.g[S2][0];
                        c.g[T0][0] = c.g[SP][0];
                        call_ptr(c, 0x0014_b988, 0x0019_e8f0)?; // GetBoltTextureName
                        let none = c.g[V0][0] == 0;
                        c.g[A0][0] = c.g[S6][0];
                        if none {
                            break 'request;
                        }
                        c.cycles += 11;
                        c.g[A1][0] = c.lw(r32(c, S1));
                        c.g[A2][0] = c.g[SP][0];
                        c.g[A3][0] = 0xb;
                        c.g[T0][0] = 1;
                        c.g[T1][0] = 1;
                        call_ptr(c, 0x0019_da10, 0x0019_e910)?; // BoltFile_Acquire
                        c.g[A2][0] = c.lh(r32(c, S0));
                        c.g[A3][0] = c.g[V0][0];
                        c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x1788));
                        c.g[A1][0] = c.lw(r32(c, S1).wrapping_add(4));
                        call_ptr(c, 0x0019_cd38, 0x0019_e924)?; // SetTextureSlot
                    }
                    c.cycles += 1;
                    c.g[S3][0] = sx(r32(c, S3).wrapping_sub(1));
                }
                c.cycles += 2;
                let more = c.g[S3][0] != 0;
                c.g[S2][0] = sx(r32(c, S2).wrapping_add(0x38));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0019_e888);
                }
            }
        }
        c.cycles += 11;
        frame.restore(c, S0, 0x180);
        frame.restore(c, S1, 0x170);
        frame.restore(c, S2, 0x160);
        frame.restore(c, S3, 0x150);
        frame.restore(c, S4, 0x140);
        frame.restore(c, S5, 0x130);
        frame.restore(c, S6, 0x120);
        frame.restore(c, S7, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_lohi;

    pub(crate) use crate::game::sound::soundsys::tests::oc749_install;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_2;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    use ssx3_ee as ee;

    pub(crate) const RIDER_TABLE: u32 = DATA + 0x1_0000;

    pub(crate) const TEX_PKG: u32 = DATA + 0x1_1000;

    #[test]
    fn fe_module_rider_preview_load_shape_textures_matches() {
        check_all(
            ee::s03::f_0019f908__generated,
            fe_module_rider_preview_load_shape_textures,
            24,
            &|c, seed| {
                let mut r = base_2(c, seed, 0x19f9_08, 10);
                c.g[A0][0] = sx(RIDER_TABLE);
                c.g[A1][0] = sx(TEX_PKG);
                c.g[A2][0] = sx(seed % 2);
                c.bus.write32(TEX_PKG + 0x8, (seed % 3) as u32); // entry count
                c.bus.write32(RIDER_TABLE + 0x4, seed % 3); // stored entry count
                if seed % 2 == 0 {
                    c.bus.write32(TEX_PKG + 0xc, 0x10); // first entry offset
                    c.bus.write32(TEX_PKG + 0x10, 0x20);
                }
                let _ = &mut r;
            },
        );
    }

    use crate::difftest::fakes::covered;
    use crate::difftest::put_words;

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    pub(crate) use crate::game::ai::rider::tests::oc396_fake;
    pub(crate) use crate::game::ai::rider::tests::oc396_fake_call;
    pub(crate) use crate::game::ai::rider::tests::OC396_CTRL;
    pub(crate) use crate::game::ai::rider::tests::OC396_MAGIC;
    pub(crate) use crate::game::ai::rider::tests::OC396_RET;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// A NUL-terminated string at `at`.
    pub(crate) fn put_str_oc396(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    oc396_fake!(
        oc396_fake_irr_clear,
        OC396_PREV_IRR_CLEAR,
        0x0038_9260,
        ee::s12::f_00389260__generated
    );

    oc396_fake!(
        oc396_fake_irr_entry,
        OC396_PREV_IRR_ENTRY,
        0x0038_ac20,
        ee::s12::f_0038ac20__generated
    );

    oc396_fake!(
        oc396_fake_irr_add,
        OC396_PREV_IRR_ADD,
        0x0038_9590,
        ee::s12::f_00389590__generated
    );

    oc396_fake!(
        oc396_fake_irr_cam,
        OC396_PREV_IRR_CAM,
        0x0038_9cb8,
        ee::s12::f_00389cb8__generated
    );

    oc396_fake!(
        oc396_fake_model_render,
        OC396_PREV_MODEL_RENDER,
        0x0031_0640,
        ee::s10::f_00310640__generated
    );

    oc396_fake!(
        oc396_fake_fx_render,
        OC396_PREV_FX_RENDER,
        0x002f_2088,
        ee::s09::f_002f2088__generated
    );

    fn hook_preview_render_callees() {
        hook(
            addr_of_mut!(ee::s12::OVERRIDE_00389260),
            oc396_fake_irr_clear,
            &OC396_PREV_IRR_CLEAR,
        );
        hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038AC20),
            oc396_fake_irr_entry,
            &OC396_PREV_IRR_ENTRY,
        );
        hook(
            addr_of_mut!(ee::s12::OVERRIDE_00389590),
            oc396_fake_irr_add,
            &OC396_PREV_IRR_ADD,
        );
        hook(
            addr_of_mut!(ee::s12::OVERRIDE_00389CB8),
            oc396_fake_irr_cam,
            &OC396_PREV_IRR_CAM,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00310640),
            oc396_fake_model_render,
            &OC396_PREV_MODEL_RENDER,
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002F2088),
            oc396_fake_fx_render,
            &OC396_PREV_FX_RENDER,
        );
    }

    fn preview_render_fixture(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x0019_ee88, 7);
        c.pc = 0x0019_ee88;
        c.bus.write32(OC396_CTRL, OC396_MAGIC);
        fill(c, &mut r, OC396_RET, 8);
        put_words(
            c,
            0x0046_0b40,
            &[
                0x19ef30, 0x19ef44, 0x19ef58, 0x19ef6c, 0x19ef80, 0x19ef94, 0x19efa8, 0x19efbc,
                0x19efd0, 0x19efe4,
            ],
        );
        let this = DATA + 0x100;
        let model = DATA + 0x1000;
        let ready = seed % 8 != 0;
        c.bus.write32(
            this + RIDER_PREVIEW_PENDING,
            if ready { u32::MAX } else { seed % 3 },
        );
        c.bus.write32(
            this + RIDER_PREVIEW_MODEL,
            if seed % 16 == 1 { 0 } else { model },
        );
        c.bus.write32(
            this + RIDER_PREVIEW_DIRTY,
            if seed % 16 == 2 { 0 } else { 1 },
        );
        c.bus
            .write32(this + RIDER_PREVIEW_TYPE, (seed / 2 % 13).wrapping_sub(1));
        c.bus.write32(this + RIDER_PREVIEW_OUTFIT, seed % 2);
        c.bus.write32(
            this + RIDER_PREVIEW_LAYER,
            if r.next_u32() % 3 == 0 {
                u32::MAX
            } else {
                r.next_u32() % 32
            },
        );
        c.bus.write32(this + RIDER_PREVIEW_FX, r.next_u32());
        // The model's skeleton: the root bone's name list.
        put_str_oc396(c, 0x004a_1978, b"root");
        c.bus.write32(model + 0x1c, DATA + 0x1100);
        c.bus.write32(DATA + 0x1100, 0);
        c.bus.write32(model + 0xc, DATA + 0x1200);
        let skel = DATA + 0x1200;
        let n = r.next_u32() % 3;
        c.bus.write32(skel + 0x44, n);
        c.bus.write32(skel + 0x38, DATA + 0x1400);
        c.bus.write32(skel + 4, r.next_u32() % 4);
        for k in 0..2 {
            let name: &[u8] = if r.next_u32() % 2 == 0 {
                b"root"
            } else {
                b"spine"
            };
            put_str_oc396(c, DATA + 0x1400 + 0x50 * k, name);
        }
        c.bus.write32(model + 0x2c, DATA + 0x1800);
        fill(c, &mut r, DATA + 0x17e0, 0x30);
        // The graphics manager: vtable slot 0x228, draw state.
        let gr = DATA + 0x2000;
        c.bus.write32(GAME_GP - 0x854, gr);
        c.bus.write32(gr + 0x10d8, DATA + 0x2100);
        c.bus.write16(DATA + 0x2100 + 0x228, 0);
        c.bus
            .write32(DATA + 0x2100 + 0x22c, crate::difftest::fakes::FAKE);
        c.bus.write32(gr + 0xe84, DATA + 0x2200);
        c.bus.write32(DATA + 0x2208, r.next_u32());
        c.g[A0][0] = sx(this);
    }

    /// The preview render: not ready (pending, no model, not posed) or every
    /// rider type with and without the outfit override; the root bone found
    /// or not (real lookup, `strcmp`); with and without a layer.
    #[test]
    fn fe_module_rider_preview_render_matches() {
        hook_preview_render_callees();
        covered(
            ee::s03::f_0019ee88__generated,
            fe_module_rider_preview_render,
            300,
            &preview_render_fixture,
        );
    }

    /// The skeleton's typed array has moved on from its block: the light goes where the bone is.
    #[test]
    fn preview_light_is_at_the_typed_root_bone() {
        use crate::difftest::fakes::LOG_UNWIND_AT;
        use ssx3_game_animation::animmodel::SkelPoses;
        const BONES: u32 = DATA + 0x1800;
        hook_preview_render_callees();
        let mut c = crate::difftest::fresh();
        preview_render_fixture(&mut c, 3);
        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
        // The model's one bone, number 0, is the root.
        c.bus.write32(DATA + 0x1200 + 0x4, 0);
        c.bus.write32(DATA + 0x1200 + 0x44, 1);
        put_str_oc396(&mut c, DATA + 0x1400, b"root");
        c.note_block(BONES, 0x20);
        let bone = [40f32, 50.0, -60.0, 1.0, 0.0, 0.0, 0.0, 1.0].map(f32::to_bits);
        assert!(c.array::<SkelPoses>(BONES).unwrap().set(0, bone));
        fe_module_rider_preview_render(&mut c);
        // The position lent to `Irradiance_AddCameraRelativeLight`, at 0xa0 of the 0xe0 frame.
        let at = crate::difftest::SP - 0xe0 + 0xa0;
        let light = [0, 4, 8, 12].map(|i| c.bus.read32(at + i));
        assert_eq!(light, bone[..4]);
    }

    pub(crate) use crate::game::sound::soundsys::tests::oc749_gate;
    pub(crate) use crate::game::sound::soundsys::tests::oc749_res;

    pub(crate) use crate::game::sound::soundsys::tests::OC749_FIND_BOLT;
    pub(crate) use crate::game::sound::soundsys::tests::OC749_GET_DATA;
    pub(crate) use crate::game::sound::soundsys::tests::OC749_IS_LOADED;

    pub(crate) use crate::game::sound::soundsys::tests::OC749_MODEL_SLOT;

    /// `FEModule_RiderPreviewPollModels`: the preview's bolt list (+0x28c count,
    /// ids at +0x290), the bolt-file model-slot table, the loaded flags (some
    /// files not loaded: returns 0), archives (with and without a package), the
    /// bolt DB entries (file 0 or not, index -1 or valid) and the real
    /// `BoltFile_Release` on slots with a high refcount.
    #[test]
    fn fe_module_rider_preview_poll_models_matches() {
        oc749_install();
        check_lohi(
            ee::s03::f_001a0100__generated,
            fe_module_rider_preview_poll_models,
            300,
            &|c, seed| {
                let mut r = Rng(0x001a_0100 ^ (seed as u64) << 12);
                scramble(c, &mut r);
                c.g[GP][0] = sx(GAME_GP);
                oc749_gate(c, &mut r);
                let this = DATA + 0x100;
                let lst = DATA + 0x1000;
                let db = DATA + 0x2000;
                let arr = DATA + 0x2100;
                let s7 = DATA + 0x30000;
                let world = DATA + 0x200;
                c.g[A0][0] = sx(this);
                c.bus.write32(this, r.next_u32() % 2);
                c.bus.write32(this + 4, r.next_u32() % 3);
                c.bus.write32(this + 8, DATA + 0x180);
                c.bus.write32(
                    this + 0xcbc,
                    if seed % 9 == 0 { r.next_u32() | 1 } else { 0 },
                );
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x7c, s7 - 0x1a70);
                c.bus.write32(GAME_GP.wrapping_sub(0x1788), DATA + 0x400);
                for file in 0..2u32 {
                    for slot in 0..4u32 {
                        c.bus.write32(s7 + 0x12000 * file + 0x120 * slot + 0x114, 9);
                    }
                }
                c.bus.write32(lst + 0x28c, r.next_u32() % 4);
                for i in 0..4u32 {
                    let word = (r.next_u32() & 0xffff_0000) | (r.next_u32() % 8);
                    c.bus.write32(lst + 0x290 + 4 * i, word);
                }
                for k in 0..8u32 {
                    let slot = if r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() % 4
                    };
                    c.bus.write32(OC749_MODEL_SLOT + 4 * k, slot);
                    c.bus
                        .write32(OC749_IS_LOADED + 4 * k, (r.next_u32() % 6 != 0) as u32);
                    let data = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        DATA + 0x6000
                    };
                    c.bus.write32(OC749_GET_DATA + 4 * k, data);
                    let idx = if r.next_u32() % 4 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() % 3
                    };
                    c.bus.write32(OC749_FIND_BOLT + 4 * k, idx);
                }
                oc749_res(c, 0x14dc80, DATA + 0x500);
                oc749_res(c, 0x14dd58, DATA + 0x510);
                oc749_res(c, 0x14ad28, lst);
                oc749_res(c, 0x14bdb8, db);
                c.bus.write32(db + 4, arr);
                for e in 0..3u32 {
                    c.bus.write8(arr + 0x38 * e + 1, r.next_u32() as u8);
                    let file = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    c.bus.write32(arr + 0x38 * e + 0x18, file);
                }
                let part = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    DATA + 0x7000
                };
                oc749_res(c, 0x314c00, part);
                oc749_res(c, 0x30d8b8, r.next_u32());
            },
        );
    }

    use crate::difftest::elf_image;
    use crate::difftest::fakes;

    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_index;

    pub(crate) use crate::game::fe::uitemplatemap::tests::OC777_PAT;

    // -- FEModule_RiderPreviewPollTextures -------------------------------

    /// Script the results of the fake at `addr`: calls k with bit k of `mask`
    /// set return `value` in `v0`.
    pub(crate) fn oc777_pat(c: &mut Cpu, addr: u32, mask: u32, value: u32) {
        let idx = oc777_index(addr);
        c.bus.write32(OC777_PAT + 8 * idx, mask);
        c.bus.write32(OC777_PAT + 8 * idx + 4, value);
    }

    /// Gated fakes (the suite runs tests in parallel): a fake runs only while
    /// this magic is in the machine's RAM, else the body its slot held.
    pub(crate) const OC781_CTRL: u32 = DATA + 0x2b_0000;

    pub(crate) const OC781_MAGIC: u32 = 0x0781_c001;

    /// Per-callee forced results, one word per fake at `OC781_MAIL + (addr & 0xffffc)`.
    pub(crate) const OC781_MAIL: u32 = DATA + 0x2c_0000;

    /// Result table of the texture-slot fake (0x19cce8: 8 words, indexed by
    /// the id argument & 7).
    pub(crate) const OC781_TABLES: u32 = OC781_CTRL + 0x100;

    pub(crate) fn oc781_mail(addr: u32) -> u32 {
        OC781_MAIL + (addr & 0xf_fffc)
    }

    /// Make the fake for `addr` return `v` in `v0` (sign-extended).
    pub(crate) fn oc781_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc781_mail(addr), v.wrapping_add(3));
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (else the fake's pointer) unless it unwound.
    pub(crate) fn oc781_fake_body(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let mail = c.bus.read32(oc781_mail(addr));
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match addr {
            0x0019_cce8 => c.g[V0][0] = sx(c.bus.read32(OC781_TABLES + 4 * (a2 & 7))),
            _ if mail != 0 => c.g[V0][0] = sx(mail.wrapping_sub(3)),
            _ => {}
        }
    }

    macro_rules! oc781_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC781_CTRL) != OC781_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc781_fake_body(c, $addr);
                }
            )*
            pub(crate) fn oc781_install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc781_fakes!(
        (
            oc781_fake_14dc80,
            OC781_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc781_fake_14dd58,
            OC781_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc781_fake_14bdb8,
            OC781_PREV_14BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            oc781_fake_14d988,
            OC781_PREV_14D988,
            ee::s01::OVERRIDE_0014D988,
            ee::s01::f_0014d988__generated,
            0x0014_d988
        ),
        (
            oc781_fake_14d998,
            OC781_PREV_14D998,
            ee::s01::OVERRIDE_0014D998,
            ee::s01::f_0014d998__generated,
            0x0014_d998
        ),
        (
            oc781_fake_14b988,
            OC781_PREV_14B988,
            ee::s01::OVERRIDE_0014B988,
            ee::s01::f_0014b988__generated,
            0x0014_b988
        ),
        (
            oc781_fake_19cce8,
            OC781_PREV_19CCE8,
            ee::s03::OVERRIDE_0019CCE8,
            ee::s03::f_0019cce8__generated,
            0x0019_cce8
        ),
        (
            oc781_fake_19da10,
            OC781_PREV_19DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10
        ),
        (
            oc781_fake_19cd38,
            OC781_PREV_19CD38,
            ee::s03::OVERRIDE_0019CD38,
            ee::s03::f_0019cd38__generated,
            0x0019_cd38
        ),
        (
            oc781_fake_19dc20,
            OC781_PREV_19DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            oc781_fake_418ef8,
            OC781_PREV_418EF8,
            ee::s15::OVERRIDE_00418EF8,
            ee::s15::f_00418ef8__generated,
            0x0041_8ef8
        ),
        (
            oc781_fake_417828,
            OC781_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc781_fake_317d70,
            OC781_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc781_fake_317e30,
            OC781_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc781_fake_2b4a20,
            OC781_PREV_2B4A20,
            ee::s08::OVERRIDE_002B4A20,
            ee::s08::f_002b4a20__generated,
            0x002b_4a20
        ),
        (
            oc781_fake_2b21e0,
            OC781_PREV_2B21E0,
            ee::s08::OVERRIDE_002B21E0,
            ee::s08::f_002b21e0__generated,
            0x002b_21e0
        ),
        (
            oc781_fake_3b5910,
            OC781_PREV_3B5910,
            ee::s13::OVERRIDE_003B5910,
            ee::s13::f_003b5910__generated,
            0x003b_5910
        ),
        (
            oc781_fake_3e57f8,
            OC781_PREV_3E57F8,
            ee::s14::OVERRIDE_003E57F8,
            ee::s14::f_003e57f8__generated,
            0x003e_57f8
        ),
    );

    /// Common start of a fixture: scrambled registers, the fake hooks, the
    /// gate word and the game's gp.
    pub(crate) fn oc781_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc781_install();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC781_CTRL, OC781_MAGIC);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    pub(crate) const BOLTTEX_THIS: u32 = DATA + 0x2000;

    pub(crate) const BOLTTEX_LIST: u32 = DATA + 0x3000;

    pub(crate) const BOLTTEX_MAP: u32 = DATA + 0x3800;

    pub(crate) const BOLTTEX_PARTS: u32 = DATA + 0x4000;

    /// A character with -1..5 body parts (the 0x19fa78 release and the 0x19e070
    /// prioritise run for real; the file manager, slot table and name builder
    /// are gated fakes), bolts mapped to list items or to none (-1), texture
    /// slots present or not, items with and without the 0x10 flag, names found
    /// or not, a negative char or profile index now and then (the release
    /// returns early) and a fake unwinding in some call.
    #[test]
    fn fe_module_rider_preview_request_bolt_textures_matches() {
        covered(
            ee::s03::f_0019fbe0__generated,
            fe_module_rider_preview_request_bolt_textures,
            200,
            &|c, seed| {
                let mut r = oc781_machine(c, seed, 0x0019_fbe0, 14);
                let world = DATA + 0x1000;
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(world + 0x7c, DATA + 0x1800);
                c.bus.write32(GAME_GP - 0x1788, r.next_u32());
                let char_id = if seed % 10 == 0 {
                    u32::MAX
                } else {
                    r.next_u32() % 8
                };
                let profile = if seed % 7 == 0 {
                    u32::MAX
                } else {
                    r.next_u32() % 8
                };
                c.bus.write32(BOLTTEX_THIS, char_id);
                c.bus.write32(BOLTTEX_THIS + 4, profile);
                c.bus.write32(BOLTTEX_THIS + 0xcb8, r.next_u32());
                c.bus.write32(BOLTTEX_THIS + 0xcc0, r.next_u32());
                let n: i32 = [-1, 0, 1, 2, 3, 4, 5][(seed / 3 % 7) as usize];
                oc781_force(c, 0x0014_d988, n as u32);
                oc781_force(c, 0x0014_d998, BOLTTEX_PARTS);
                oc781_force(c, 0x0014_b988, (seed / 2) % 2);
                c.bus.write32(BOLTTEX_LIST + 0x288, BOLTTEX_MAP);
                for j in 0..5u32 {
                    let v: u16 = if r.next_u32() % 4 == 0 {
                        0xffff
                    } else {
                        (r.next_u32() % 5) as u16
                    };
                    c.bus.write16(BOLTTEX_MAP + 2 * j, v);
                    let flags =
                        (r.next_u32() & 0xe0) | if r.next_u32() % 2 == 0 { 0x10 } else { 0 };
                    c.bus
                        .write16(BOLTTEX_LIST + 0x290 + 4 * j, r.next_u32() as u16);
                    c.bus.write16(BOLTTEX_LIST + 0x292 + 4 * j, flags as u16);
                }
                for i in 0..5u32 {
                    let part = BOLTTEX_PARTS + 0x38 * i;
                    c.bus
                        .write8(part + 3, if r.next_u32() % 3 == 0 { 6 } else { 2 });
                    c.bus.write16(part + 4, (r.next_u32() % 5) as u16);
                }
                for k in 0..8u32 {
                    let slot = if r.next_u32() % 3 == 0 {
                        u32::MAX
                    } else {
                        r.next_u32() % 8
                    };
                    c.bus.write32(OC781_TABLES + 4 * k, slot);
                }
                c.g[A0][0] = sx(BOLTTEX_THIS);
                c.g[A1][0] = sx(BOLTTEX_LIST);
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    /// `PATH_PlatInit` (`path_plat_init_2` in `bankmonitor.rs`): clears the 24 path
    /// records over random data, publishes the tables and callbacks and makes
    /// the two (faked) calls, one of which unwinds in some seeds.
    #[test]
    fn path_plat_init_matches() {
        covered(
            ee::s08::f_002ae048__generated,
            crate::game::sound::bankmonitor::path_plat_init_2,
            48,
            &|c, seed| {
                let mut r = oc781_machine(c, seed, 0x002a_e048, 2);
                for i in 0..24u32 {
                    c.bus.write32(0x004d_3e98 + 4 * i, r.next_u32());
                    for k in 0..10u32 {
                        c.bus.write32(0x004d_3ef8 + 0x28 * i + 4 * k, r.next_u32());
                    }
                }
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.pc = 0x002a_e048;
            },
        );
    }

    pub(crate) const SONGCREATE_P: u32 = DATA + 0x5000;

    pub(crate) const SONGCREATE_Q: u32 = DATA + 0x5400;

    pub(crate) const SONGCREATE_R: u32 = DATA + 0x6000;

    pub(crate) const SONGCREATE_V: u32 = DATA + 0x7000;

    /// `SongInstance_Create` (`song_instance_create_2` in `bankmonitor.rs`): allocation
    /// (fake) and the real `SongInstance_ctor` with random volume tables,
    /// section index, option words, a stack argument that is zero or not (the
    /// update call) and a fake unwinding in some call.
    #[test]
    fn song_instance_create_matches() {
        covered(
            ee::s08::f_002b1b98__generated,
            crate::game::sound::bankmonitor::song_instance_create_2,
            120,
            &|c, seed| {
                let mut r = oc781_machine(c, seed, 0x002b_1b98, 6);
                elf_image(c);
                c.bus.write32(OC781_CTRL, OC781_MAGIC);
                c.bus.write32(GAME_GP + 0x6fc, DATA + 0x8000);
                c.bus.write32(DATA + 0x8000, DATA + 0x8100);
                c.bus.write32(DATA + 0x8100, DATA + 0x8200);
                for off in (0..0x100u32).step_by(4) {
                    c.bus.write32(SONGCREATE_P + off, r.next_u32());
                }
                c.bus.write32(SONGCREATE_P + 0x88, r.next_u32() % 256);
                c.bus.write32(SONGCREATE_P + 0xa4, seed % 2);
                c.bus.write32(SONGCREATE_Q + 0x1c, r.next_u32() % 4);
                c.bus.write32(SONGCREATE_Q + 0x20, SONGCREATE_R);
                c.bus.write32(SONGCREATE_Q + 0x38, SONGCREATE_V);
                for i in 0..0x40u32 {
                    c.bus.write32(SONGCREATE_R + 4 * i, r.next_u32());
                }
                for i in 0..4u32 {
                    let v: u32 =
                        [0, 1, 126, 127, 128, 200, 0xffff_ffff, 50][(r.next_u32() % 8) as usize];
                    c.bus.write32(SONGCREATE_V + 4 * i, v);
                }
                c.g[A0][0] = sx(DATA + 0x9000);
                c.g[A1][0] = sx(DATA + 0x9100);
                c.g[A2][0] = sx(SONGCREATE_P);
                c.g[A3][0] = sx(SONGCREATE_Q);
                c.g[T0][0] = r.next_u32() as u64;
                c.g[T1][0] = r.next_u32() as u64;
                c.g[T2][0] = r.next_u32() as u64;
                c.g[T3][0] = if seed % 3 == 0 {
                    0
                } else {
                    r.next_u32() as u64
                };
                c.pc = 0x002b_1b98;
            },
        );
    }

    /// Gate and mailboxes of the oc859 fakes.
    pub(crate) const OC859_CTRL: u32 = DATA + 0x20_1000;

    pub(crate) const OC859_MAGIC: u32 = 0x0c85_9001;

    /// The fake callee `idx`: logs the call (all registers) and returns the
    /// next scripted result (`list[count]`: 0 = the fake's pointer,
    /// otherwise `value + 1` sign-extended).
    pub(crate) fn oc859_fake_call(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(OC859_CTRL + 0x40 + 4 * idx);
        c.bus.write32(OC859_CTRL + 0x40 + 4 * idx, n + 1);
        let mail = c.bus.read32(OC859_CTRL + 0x100 + 0x40 * idx + 4 * (n % 16));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = sx(mail.wrapping_sub(1));
        }
    }

    macro_rules! oc859_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC859_CTRL) != OC859_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc859_fake_call(c, $addr, $idx);
                }
            )*
            fn oc859_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc859_fakes!(
        (
            oc859_fake_14dc80,
            OC859_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80,
            0
        ),
        (
            oc859_fake_14dd58,
            OC859_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58,
            1
        ),
        (
            oc859_fake_14bdb8,
            OC859_PREV_14BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8,
            2
        ),
        (
            oc859_fake_14ad28,
            OC859_PREV_14AD28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28,
            3
        ),
        (
            oc859_fake_14d998,
            OC859_PREV_14D998,
            ee::s01::OVERRIDE_0014D998,
            ee::s01::f_0014d998__generated,
            0x0014_d998,
            4
        ),
        (
            oc859_fake_14d988,
            OC859_PREV_14D988,
            ee::s01::OVERRIDE_0014D988,
            ee::s01::f_0014d988__generated,
            0x0014_d988,
            5
        ),
        (
            oc859_fake_14b988,
            OC859_PREV_14B988,
            ee::s01::OVERRIDE_0014B988,
            ee::s01::f_0014b988__generated,
            0x0014_b988,
            6
        ),
        (
            oc859_fake_19da10,
            OC859_PREV_19DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10,
            7
        ),
        (
            oc859_fake_19cce8,
            OC859_PREV_19CCE8,
            ee::s03::OVERRIDE_0019CCE8,
            ee::s03::f_0019cce8__generated,
            0x0019_cce8,
            8
        ),
        (
            oc859_fake_19cd38,
            OC859_PREV_19CD38,
            ee::s03::OVERRIDE_0019CD38,
            ee::s03::f_0019cd38__generated,
            0x0019_cd38,
            9
        ),
    );

    /// Script the results of fake `idx`.
    pub(crate) fn oc859_script(c: &mut Cpu, idx: u32, results: &[u32]) {
        for (i, v) in results.iter().enumerate() {
            c.bus
                .write32(OC859_CTRL + 0x100 + 0x40 * idx + 4 * i as u32, *v);
        }
    }

    /// `RequestExtraTextures`: the bolt-info callees are scripted fakes.
    /// Zero, one or several entries of type 6 or other types, texture
    /// indices negative or not, textures already slotted (result >= 0) or
    /// not, and bolt texture names found or not.
    #[test]
    fn femodule_rider_preview_request_extra_textures_matches() {
        oc859_install_fakes();
        check(
            ee::s03::f_0019e7f0__generated,
            femodule_rider_preview_request_extra_textures,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x19e7f0, 0);
                c.pc = 0x0019_e7f0;
                c.bus.write32(OC859_CTRL, OC859_MAGIC);
                let world = DATA + 0x500;
                let this = DATA + 0x1000;
                let prof = DATA + 0x2000;
                let table = DATA + 0x3000;
                let bolts = DATA + 0x4000;
                c.bus.write32(world + 0x7c, r.next_u32());
                c.bus.write32(this, r.next_u32());
                c.bus.write32(this + 4, r.next_u32());
                c.bus.write32(prof + 0x288, table);
                for i in 0..8u32 {
                    c.bus.write16(
                        table + 2 * i,
                        [0xffffu16, 0, 1, 2, 3, 0xffff, 1, 2][i as usize],
                    );
                    c.bus
                        .write16(prof + 0x290 + 4 * i, 0x100 + r.next_u32() as u16 % 0x400);
                }
                let count = [0u32, 1, 3, 4][(seed % 4) as usize];
                for i in 0..4u32 {
                    let e = bolts + 0x38 * i;
                    c.bus
                        .write8(e + 3, if r.next_u32() % 3 == 0 { 2 } else { 6 });
                    c.bus.write16(e + 4, (r.next_u32() % 8) as u16);
                }
                oc859_script(c, 3, &[prof + 1]);
                oc859_script(c, 4, &[bolts + 1]);
                oc859_script(c, 5, &[count + 1]);
                let mut slot_results = [0u32; 4];
                let mut name_results = [0u32; 4];
                for i in 0..4 {
                    // GetTextureSlot: -1 (+1 = 0 is "pointer", so use -2) or >= 0.
                    slot_results[i] = if r.next_u32() % 2 == 0 {
                        0xffff_ffff
                    } else {
                        6
                    };
                    name_results[i] = if r.next_u32() % 2 == 0 { 1 } else { 0x1234 };
                }
                oc859_script(c, 8, &slot_results);
                oc859_script(c, 6, &name_results);
                let mut rr = Rng(seed as u64 | 1);
                fill(c, &mut rr, crate::difftest::SP - 0x1c0, 0x40);
                c.g[A0][0] = sx(this);
            },
        );
    }
}

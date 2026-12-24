//! `boardwakefx_16` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-16`): the dynamic snow-spray effect constructor.
//!
//! The constructor installs the three owner hook pointers (on the `inCharge == 0` path it copies
//! and patches the two static vtable tables into a scratch frame of the old body's size `0x190`
//! and publishes the frame address into the owner's `+0x6e8`/`+0x6c0` fields), constructs the
//! optional embedded rider, allocates the emitter array and the ten spray parameter blocks and
//! fills the blocks with their fixed words, allocates the `BoneIndicies` block, and runs the
//! configure/setup/reset calls. It returns its whole incoming `this`.
//!
//! Guest objects, the static vtable tables and the gp-relative `.sdata` float literals stay at
//! their real addresses and layouts; the spray-table words are exact bit patterns (the twenty
//! gp-loaded words are embedded as their real ELF literal bits; no float arithmetic happens here).
//! Calls into register-level code go by address with whole 64-bit register arguments where they
//! carry data.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the published vtable-table scratch), stale argument registers for callees that ignore them,
//! and the constructors' incidental scratch registers. Loop back edges keep the old event
//! checks, though native code charges no cycles so the 60 Hz fixtures never make an event due.
//! Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_CTOR: u32 = 0x0011_b698;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EMITTER_CTOR: u32 = 0x0037_14b8;
const CONFIGURE_FOR_RIDER: u32 = 0x002e_26b8;
const SETUP_EMITTERS: u32 = 0x002d_f448;
const SPRAY_FX_RESET: u32 = 0x002d_f3b0;

// --- cDynamicSprayFX layout, vtable tables and scratch frame. ---------------------------------

const FX_VBASE: u32 = 0x00;
const FX_F8: u32 = 0x08;
const FX_IC: u32 = 0x0c;
const FX_I10: u32 = 0x10;
const FX_I14: u32 = 0x14;
const FX_I18: u32 = 0x18;
const FX_I20: u32 = 0x20;
const FX_I24: u32 = 0x24;
const FX_EM: u32 = 0x28;
const FX_P2C: u32 = 0x2c;
const FX_I60: u32 = 0x60;
const FX_BONE: u32 = 0x7c;
const FX_IE0: u32 = 0xe0;
const FX_I110: u32 = 0x110;

/// `mSprayParams` is at `+0x2c`; the embedded rider virtual base is at `+0x130`.
const RIDER_OFFSET: u32 = 0x130;
const FRAME_SIZE: u32 = 0x190;

/// Owner hook fields patched on the virtual base.
const OWNER_HOOK_6E8: u32 = 0x6e8;
const OWNER_HOOK_6D0: u32 = 0x6d0;
const OWNER_HOOK_6C0: u32 = 0x6c0;
const OWNER_HOOK_STATIC_6D0: u32 = 0x0045_9b90;

/// Static vtable tables copied and delta-patched on the `inCharge == 0` path.
const DYNAMIC_TABLE_A: u32 = 0x0048_8360;
const DYNAMIC_TABLE_B: u32 = 0x0048_83a8;
const TABLE_CHUNK: u32 = 0x20;
const TABLE_A_LOOP_BYTES: u32 = 0x40;
const TABLE_B_LOOP_BYTES: u32 = 0xa0;
const TABLE_B_DST_OFFSET: u32 = 0x50;
const TABLE_DELTA_OFFSET: u32 = 0x08;
const TABLE_B_PATCH_OFFSET: u32 = 0x58;
const COPY_LOOP_HEAD: u32 = 0x002d_e544;
const FILL_LOOP_HEAD: u32 = 0x002d_e5a8;
const EMITTER_LOOP_HEAD: u32 = 0x002d_e660;

/// Default owner words written before the allocations.
const FX_F8_BITS: u32 = 0x4248_0000;

/// Allocations and the emitter array header.
const EMITTER_POOL_SIZE: u32 = 0x14b0;
const EMITTER_NAME: u32 = 0x0048_7998;
const EMITTER_COUNT: u32 = 10;
const EMITTER_ARRAY_OFFSET: u32 = 0x10;
const EMITTER_STRIDE: u32 = 0x210;
const SPRAY_DATA_SIZE: u32 = 0x910;
const SPRAY_STRIDE: u32 = 0xe8;
const SPRAY_DATA_NAME: u32 = 0x0048_79b0;
const BONE_SIZE: u32 = 0x78;
const BONE_NAME: u32 = 0x0048_79c8;

/// `f12`/`f13` leftovers of the old spray-table stores (`mtc1` 5.0 and 10.0) seen by the final
/// calls.
const F12_LEFTOVER: u32 = 0x40a0_0000;
const F13_LEFTOVER: u32 = 0x4120_0000;

// --- sSprayParams layout, default block and the ten configured blocks. -------------------------

const SPRAY_F00: u32 = 0x00;
const SPRAY_F04: u32 = 0x04;
const SPRAY_F08: u32 = 0x08;
const SPRAY_F0C: u32 = 0x0c;
const SPRAY_F10: u32 = 0x10;
const SPRAY_F14: u32 = 0x14;
const SPRAY_F18: u32 = 0x18;
const SPRAY_F1C: u32 = 0x1c;
const SPRAY_F20: u32 = 0x20;
const SPRAY_F24: u32 = 0x24;
const SPRAY_F28: u32 = 0x28;
const SPRAY_F2C: u32 = 0x2c;
const SPRAY_F30: u32 = 0x30;
const SPRAY_F34: u32 = 0x34;
const SPRAY_F38: u32 = 0x38;
const SPRAY_F3C: u32 = 0x3c;
const SPRAY_F40: u32 = 0x40;
const SPRAY_F44: u32 = 0x44;
const SPRAY_F48: u32 = 0x48;
const SPRAY_F4C: u32 = 0x4c;
const SPRAY_F50: u32 = 0x50;
const SPRAY_F54: u32 = 0x54;
const SPRAY_F58: u32 = 0x58;
const SPRAY_F5C: u32 = 0x5c;
const SPRAY_F60: u32 = 0x60;
const SPRAY_F64: u32 = 0x64;
const SPRAY_F68: u32 = 0x68;
const SPRAY_F6C: u32 = 0x6c;
const SPRAY_F70: u32 = 0x70;
const SPRAY_F74: u32 = 0x74;
const SPRAY_F78: u32 = 0x78;
const SPRAY_F7C: u32 = 0x7c;
const SPRAY_F80: u32 = 0x80;
const SPRAY_F84: u32 = 0x84;
const SPRAY_F88: u32 = 0x88;
const SPRAY_F8C: u32 = 0x8c;
const SPRAY_F90: u32 = 0x90;
const SPRAY_F94: u32 = 0x94;
const SPRAY_F98: u32 = 0x98;
const SPRAY_F9C: u32 = 0x9c;
const SPRAY_FA0: u32 = 0xa0;
const SPRAY_FA4: u32 = 0xa4;
const SPRAY_FA8: u32 = 0xa8;
const SPRAY_FAC: u32 = 0xac;
const SPRAY_FB0: u32 = 0xb0;
const SPRAY_FB4: u32 = 0xb4;
const SPRAY_FB8: u32 = 0xb8;
const SPRAY_FBC: u32 = 0xbc;
const SPRAY_FC0: u32 = 0xc0;
const SPRAY_FC4: u32 = 0xc4;
const SPRAY_FC8: u32 = 0xc8;
const SPRAY_FCC: u32 = 0xcc;
const SPRAY_FD0: u32 = 0xd0;
const SPRAY_FD4: u32 = 0xd4;
const SPRAY_VELOCITY_SCALE: u32 = 0xd8;
const SPRAY_NORMAL_SCALE: u32 = 0xdc;
const SPRAY_NORMAL_SPEED_SCALE: u32 = 0xe0;
const SPRAY_SIDE_SPEED_SCALE: u32 = 0xe4;
#[derive(Clone, Copy)]
struct SprayBlock {
    f00: u32,
    f04: u32,
    f08: u32,
    f0c: u32,
    f10: u32,
    f14: u32,
    f18: u32,
    f1c: u32,
    f20: u32,
    f24: u32,
    f28: u32,
    f2c: u32,
    f30: u32,
    f34: u32,
    f38: u32,
    f3c: u32,
    f40: u32,
    f44: u32,
    f48: u32,
    f4c: u32,
    f50: u32,
    f54: u32,
    f58: u32,
    f5c: u32,
    f60: u32,
    f64: u32,
    f68: u32,
    f6c: u32,
    f70: u32,
    f74: u32,
    f78: u32,
    f7c: u32,
    f80: u32,
    f84: u32,
    f88: u32,
    f8c: u32,
    f90: u32,
    f94: u32,
    f98: u32,
    f9c: u32,
    fa0: u32,
    fa4: u32,
    fa8: u32,
    fac: u32,
    fb0: u32,
    fb4: u32,
    fb8: u32,
    fbc: u32,
    fc0: u32,
    fc4: u32,
    fc8: u32,
    fcc: u32,
    fd0: u32,
    fd4: u32,
    velocity_scale: u32,
    normal_scale: u32,
    normal_speed_scale: u32,
    side_speed_scale: u32,
}
impl SprayBlock {
    const ZERO: SprayBlock = SprayBlock {
        f00: 0,
        f04: 0,
        f08: 0,
        f0c: 0,
        f10: 0,
        f14: 0,
        f18: 0,
        f1c: 0,
        f20: 0,
        f24: 0,
        f28: 0,
        f2c: 0,
        f30: 0,
        f34: 0,
        f38: 0,
        f3c: 0,
        f40: 0,
        f44: 0,
        f48: 0,
        f4c: 0,
        f50: 0,
        f54: 0,
        f58: 0,
        f5c: 0,
        f60: 0,
        f64: 0,
        f68: 0,
        f6c: 0,
        f70: 0,
        f74: 0,
        f78: 0,
        f7c: 0,
        f80: 0,
        f84: 0,
        f88: 0,
        f8c: 0,
        f90: 0,
        f94: 0,
        f98: 0,
        f9c: 0,
        fa0: 0,
        fa4: 0,
        fa8: 0,
        fac: 0,
        fb0: 0,
        fb4: 0,
        fb8: 0,
        fbc: 0,
        fc0: 0,
        fc4: 0,
        fc8: 0,
        fcc: 0,
        fd0: 0,
        fd4: 0,
        velocity_scale: 0,
        normal_scale: 0,
        normal_speed_scale: 0,
        side_speed_scale: 0,
    };
}
const SPRAY_BLOCKS: [SprayBlock; 10] = [
    SprayBlock {
        f00: 0x0000_0002,
        f08: 0xbf80_0000,
        f0c: 0x4020_0000,
        f10: 0x4120_0000,
        f14: 0x3f19_999a,
        f18: 0x4120_0000,
        f30: 0x40a0_0000,
        f34: 0x40a0_0000,
        f38: 0x40a0_0000,
        f54: 0x4248_0000,
        f64: 0x4248_0000,
        f74: 0x4248_0000,
        f80: 0xc316_0000,
        f84: 0x3ecc_cccd,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0005,
        fc8: 0x0000_0001,
        fcc: 0x420c_0000,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        velocity_scale: 0x3ecc_cccd,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0005,
        f08: 0xbf80_0000,
        f0c: 0x3f80_0000,
        f10: 0x4100_0000,
        f14: 0x3f80_0000,
        f18: 0x40c0_0000,
        f54: 0x4348_0000,
        f64: 0x4348_0000,
        f74: 0x4348_0000,
        f80: 0xc53b_8000,
        f84: 0x3f80_0000,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f94: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_000e,
        fc8: 0x0000_0001,
        fd0: 0x0000_0008,
        fd4: 0x41f0_0000,
        velocity_scale: 0x3ecc_cccd,
        normal_scale: 0x447a_0000,
        normal_speed_scale: 0x3ca3_d70a,
        side_speed_scale: 0x3e19_999a,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0006,
        f08: 0xbf80_0000,
        f0c: 0x3f80_0000,
        f10: 0x4020_0000,
        f14: 0x3f80_0000,
        f18: 0x3f99_999a,
        f54: 0x4348_0000,
        f64: 0x4348_0000,
        f74: 0x4348_0000,
        f80: 0xc53b_8000,
        f84: 0x3f80_0000,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f94: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_000e,
        fc8: 0x0000_0001,
        fcc: 0x4020_0000,
        fd0: 0x0000_0008,
        fd4: 0x4234_0000,
        velocity_scale: 0x3ecc_cccd,
        normal_scale: 0x447a_0000,
        normal_speed_scale: 0x3ca3_d70a,
        side_speed_scale: 0x3e99_999a,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0003,
        f08: 0xbf80_0000,
        f0c: 0x3f80_0000,
        f10: 0x4060_0000,
        f14: 0x3f80_0000,
        f18: 0x3f99_999a,
        f54: 0x42c8_0000,
        f64: 0x42c8_0000,
        f74: 0x42c8_0000,
        f80: 0xc51c_4000,
        f84: 0x3f80_0000,
        f88: 0x3e4c_cccd,
        f8c: 0x3e4c_cccd,
        f90: 0x3e4c_cccd,
        f94: 0x3f80_0000,
        f98: 0x3e4c_cccd,
        f9c: 0x3e4c_cccd,
        fa0: 0x3e4c_cccd,
        fc4: 0x0000_000e,
        fc8: 0x0000_0001,
        fd0: 0x0000_0008,
        fd4: 0x4234_0000,
        velocity_scale: 0x3f80_0000,
        normal_scale: 0x4461_0000,
        normal_speed_scale: 0x3df5_c28f,
        side_speed_scale: 0x3e80_0000,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0001,
        f08: 0xbf80_0000,
        f0c: 0x3f8c_cccd,
        f10: 0x40a0_0000,
        f14: 0x3ee6_6666,
        f54: 0x4220_0000,
        f60: 0x4220_0000,
        f74: 0x4220_0000,
        f80: 0x4396_0000,
        f84: 0x3da3_d70a,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0019,
        fc8: 0x0000_0001,
        fcc: 0x4200_0000,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        velocity_scale: 0x3f80_0000,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0002,
        f08: 0xbf80_0000,
        f0c: 0x4080_0000,
        f10: 0x425c_0000,
        f14: 0x3f80_0000,
        f18: 0x41c8_0000,
        f30: 0x4270_0000,
        f34: 0x4270_0000,
        f38: 0x4120_0000,
        f50: 0x43c8_0000,
        f54: 0x43fa_0000,
        f64: 0x43fa_0000,
        f74: 0x4348_0000,
        f80: 0xc4e1_0000,
        f84: 0x3f19_999a,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0006,
        fc8: 0x0000_0001,
        fcc: 0x432a_0000,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0001,
        f08: 0xbf80_0000,
        f0c: 0x4080_0000,
        f10: 0x41f0_0000,
        f14: 0x3f80_0000,
        f18: 0x41a0_0000,
        f30: 0x4120_0000,
        f34: 0x4120_0000,
        f50: 0x4348_0000,
        f54: 0x4270_0000,
        f64: 0x4270_0000,
        f80: 0xc49c_4000,
        f84: 0x3f00_0000,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0006,
        fc8: 0x0000_0001,
        fcc: 0x4270_0000,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0002,
        f08: 0xbf80_0000,
        f0c: 0x3fc0_0000,
        f10: 0x41f0_0000,
        f14: 0x3f19_999a,
        f18: 0x4170_0000,
        f54: 0x4220_0000,
        f64: 0x4220_0000,
        f74: 0x4220_0000,
        f80: 0xc1a0_0000,
        f84: 0x3e99_999a,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0005,
        fc8: 0x0000_0001,
        fcc: 0x4282_0000,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        velocity_scale: 0x3f26_6666,
        normal_scale: 0x41a0_0000,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0001,
        f08: 0xbf80_0000,
        f0c: 0x3fe0_0054,
        f10: 0x4220_0000,
        f14: 0x3f4c_cccd,
        f18: 0x4120_0000,
        f84: 0x3eb3_3333,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0005,
        fc8: 0x0000_0001,
        fcc: 0x4282_0000,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        velocity_scale: 0x3e99_999a,
        ..SprayBlock::ZERO
    },
    SprayBlock {
        f00: 0x0000_0002,
        f08: 0xbf80_0000,
        f0c: 0x3fc0_0000,
        f10: 0x3727_c5ac,
        f14: 0x3ecc_cccd,
        f54: 0x4348_0000,
        f64: 0x4348_0000,
        f74: 0x4348_0000,
        f84: 0x3e80_0000,
        f88: 0x3f80_0000,
        f8c: 0x3f80_0000,
        f90: 0x3f80_0000,
        f98: 0x3f80_0000,
        f9c: 0x3f80_0000,
        fa0: 0x3f80_0000,
        fc4: 0x0000_0005,
        fc8: 0x0000_0001,
        fcc: 0x424c_e148,
        fd0: 0x0000_0001,
        fd4: 0x41a0_0000,
        velocity_scale: 0x3f4c_cccd,
        ..SprayBlock::ZERO
    },
];
fn write_spray_block(c: &mut Cpu, base: u32, b: &SprayBlock) {
    c.bus.write32(base.wrapping_add(SPRAY_F00), b.f00);
    c.bus.write32(base.wrapping_add(SPRAY_F04), b.f04);
    c.bus.write32(base.wrapping_add(SPRAY_F08), b.f08);
    c.bus.write32(base.wrapping_add(SPRAY_F0C), b.f0c);
    c.bus.write32(base.wrapping_add(SPRAY_F10), b.f10);
    c.bus.write32(base.wrapping_add(SPRAY_F14), b.f14);
    c.bus.write32(base.wrapping_add(SPRAY_F18), b.f18);
    c.bus.write32(base.wrapping_add(SPRAY_F1C), b.f1c);
    c.bus.write32(base.wrapping_add(SPRAY_F20), b.f20);
    c.bus.write32(base.wrapping_add(SPRAY_F24), b.f24);
    c.bus.write32(base.wrapping_add(SPRAY_F28), b.f28);
    c.bus.write32(base.wrapping_add(SPRAY_F2C), b.f2c);
    c.bus.write32(base.wrapping_add(SPRAY_F30), b.f30);
    c.bus.write32(base.wrapping_add(SPRAY_F34), b.f34);
    c.bus.write32(base.wrapping_add(SPRAY_F38), b.f38);
    c.bus.write32(base.wrapping_add(SPRAY_F3C), b.f3c);
    c.bus.write32(base.wrapping_add(SPRAY_F40), b.f40);
    c.bus.write32(base.wrapping_add(SPRAY_F44), b.f44);
    c.bus.write32(base.wrapping_add(SPRAY_F48), b.f48);
    c.bus.write32(base.wrapping_add(SPRAY_F4C), b.f4c);
    c.bus.write32(base.wrapping_add(SPRAY_F50), b.f50);
    c.bus.write32(base.wrapping_add(SPRAY_F54), b.f54);
    c.bus.write32(base.wrapping_add(SPRAY_F58), b.f58);
    c.bus.write32(base.wrapping_add(SPRAY_F5C), b.f5c);
    c.bus.write32(base.wrapping_add(SPRAY_F60), b.f60);
    c.bus.write32(base.wrapping_add(SPRAY_F64), b.f64);
    c.bus.write32(base.wrapping_add(SPRAY_F68), b.f68);
    c.bus.write32(base.wrapping_add(SPRAY_F6C), b.f6c);
    c.bus.write32(base.wrapping_add(SPRAY_F70), b.f70);
    c.bus.write32(base.wrapping_add(SPRAY_F74), b.f74);
    c.bus.write32(base.wrapping_add(SPRAY_F78), b.f78);
    c.bus.write32(base.wrapping_add(SPRAY_F7C), b.f7c);
    c.bus.write32(base.wrapping_add(SPRAY_F80), b.f80);
    c.bus.write32(base.wrapping_add(SPRAY_F84), b.f84);
    c.bus.write32(base.wrapping_add(SPRAY_F88), b.f88);
    c.bus.write32(base.wrapping_add(SPRAY_F8C), b.f8c);
    c.bus.write32(base.wrapping_add(SPRAY_F90), b.f90);
    c.bus.write32(base.wrapping_add(SPRAY_F94), b.f94);
    c.bus.write32(base.wrapping_add(SPRAY_F98), b.f98);
    c.bus.write32(base.wrapping_add(SPRAY_F9C), b.f9c);
    c.bus.write32(base.wrapping_add(SPRAY_FA0), b.fa0);
    c.bus.write32(base.wrapping_add(SPRAY_FA4), b.fa4);
    c.bus.write32(base.wrapping_add(SPRAY_FA8), b.fa8);
    c.bus.write32(base.wrapping_add(SPRAY_FAC), b.fac);
    c.bus.write32(base.wrapping_add(SPRAY_FB0), b.fb0);
    c.bus.write32(base.wrapping_add(SPRAY_FB4), b.fb4);
    c.bus.write32(base.wrapping_add(SPRAY_FB8), b.fb8);
    c.bus.write32(base.wrapping_add(SPRAY_FBC), b.fbc);
    c.bus.write32(base.wrapping_add(SPRAY_FC0), b.fc0);
    c.bus.write32(base.wrapping_add(SPRAY_FC4), b.fc4);
    c.bus.write32(base.wrapping_add(SPRAY_FC8), b.fc8);
    c.bus.write32(base.wrapping_add(SPRAY_FCC), b.fcc);
    c.bus.write32(base.wrapping_add(SPRAY_FD0), b.fd0);
    c.bus.write32(base.wrapping_add(SPRAY_FD4), b.fd4);
    c.bus
        .write32(base.wrapping_add(SPRAY_VELOCITY_SCALE), b.velocity_scale);
    c.bus
        .write32(base.wrapping_add(SPRAY_NORMAL_SCALE), b.normal_scale);
    c.bus.write32(
        base.wrapping_add(SPRAY_NORMAL_SPEED_SCALE),
        b.normal_speed_scale,
    );
    c.bus.write32(
        base.wrapping_add(SPRAY_SIDE_SPEED_SCALE),
        b.side_speed_scale,
    );
}

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy one `0x20`-byte chunk as four 8-byte loads followed by four stores (the old grouping).
#[inline]
fn copy_chunk(c: &mut Cpu, src: u32, dst: u32) {
    let q = [
        c.bus.read64(src),
        c.bus.read64(src.wrapping_add(8)),
        c.bus.read64(src.wrapping_add(0x10)),
        c.bus.read64(src.wrapping_add(0x18)),
    ];
    for (i, w) in q.into_iter().enumerate() {
        c.bus.write64(dst.wrapping_add((8 * i) as u32), w);
    }
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Write the three hook pointers on the virtual base, then (when `in_charge == 0`) copy and
/// delta-patch the two static vtable tables into `frame` and repoint `+0x6e8`/`+0x6c0`.
fn install_rider_tables(c: &mut Cpu, this: u32, in_charge: u64, frame: u32) {
    let vbase = c.bus.read32(this.wrapping_add(FX_VBASE));
    c.bus
        .write32(vbase.wrapping_add(OWNER_HOOK_6E8), DYNAMIC_TABLE_A);
    let vbase = c.bus.read32(this.wrapping_add(FX_VBASE));
    c.bus
        .write32(vbase.wrapping_add(OWNER_HOOK_6D0), OWNER_HOOK_STATIC_6D0);
    let vbase = c.bus.read32(this.wrapping_add(FX_VBASE));
    c.bus
        .write32(vbase.wrapping_add(OWNER_HOOK_6C0), DYNAMIC_TABLE_B);
    if in_charge != 0 {
        return;
    }

    // Table A: 0x40-byte loop plus one trailing 8-byte word.
    let end_a = DYNAMIC_TABLE_A.wrapping_add(TABLE_A_LOOP_BYTES);
    let mut src = DYNAMIC_TABLE_A;
    let mut dst = frame;
    while src != end_a {
        copy_chunk(c, src, dst);
        src = src.wrapping_add(TABLE_CHUNK);
        dst = dst.wrapping_add(TABLE_CHUNK);
        if src != end_a && event_due(c) {
            deliver_event_here(c, COPY_LOOP_HEAD);
        }
    }
    let owner = c.bus.read32(this.wrapping_add(FX_VBASE));
    let tail = c.bus.read64(src);
    c.bus.write64(dst, tail);
    c.bus.write32(owner.wrapping_add(OWNER_HOOK_6E8), frame);

    let rider = c.bus.read32(this.wrapping_add(FX_VBASE));
    let offset = this.wrapping_sub(rider.wrapping_sub(RIDER_OFFSET));
    let patch_a = (c
        .bus
        .read16(DYNAMIC_TABLE_A.wrapping_add(TABLE_DELTA_OFFSET)) as u32)
        .wrapping_add(offset);
    c.bus
        .write16(frame.wrapping_add(TABLE_DELTA_OFFSET), patch_a as u16);

    // Table B: 0xa0-byte loop plus two trailing 8-byte words at frame+0x50.
    let end_b = DYNAMIC_TABLE_B.wrapping_add(TABLE_B_LOOP_BYTES);
    let mut src = DYNAMIC_TABLE_B;
    let mut dst = frame.wrapping_add(TABLE_B_DST_OFFSET);
    while src != end_b {
        copy_chunk(c, src, dst);
        src = src.wrapping_add(TABLE_CHUNK);
        dst = dst.wrapping_add(TABLE_CHUNK);
        if src != end_b && event_due(c) {
            deliver_event_here(c, FILL_LOOP_HEAD);
        }
    }
    let owner = c.bus.read32(this.wrapping_add(FX_VBASE));
    let patch_base = c
        .bus
        .read16(DYNAMIC_TABLE_B.wrapping_add(TABLE_DELTA_OFFSET)) as u32;
    let w0 = c.bus.read64(src);
    let w1 = c.bus.read64(src.wrapping_add(8));
    c.bus.write64(dst, w0);
    c.bus.write64(dst.wrapping_add(8), w1);
    c.bus.write32(
        owner.wrapping_add(OWNER_HOOK_6C0),
        frame.wrapping_add(TABLE_B_DST_OFFSET),
    );
    let patch_b = patch_base.wrapping_add(offset);
    c.bus
        .write16(frame.wrapping_add(TABLE_B_PATCH_OFFSET), patch_b as u16);
}

// --- cDynamicSprayFX_ctor (0x2de4a8). ----------------------------------------------------------

/// `cDynamicSprayFX* cDynamicSprayFX_ctor(cDynamicSprayFX* this, int inCharge)` (0x2de4a8):
/// construct the embedded rider when `inCharge` is nonzero and install its vtable base, install
/// the three owner hooks (or the stack table copies on the zero path), write the default owner
/// words, allocate the emitter pool and run its ten constructors, allocate and fill the ten
/// spray parameter blocks, allocate the bone-index block, call
/// `cDynamicSprayFX_tuneBurstEmitters`, `cDynamicSprayFX_reinitEmitters` and
/// `cDynamicSprayFX_reset`, and return the whole incoming `this`.
pub fn dynamic_spray_fx_ctor(c: &mut Cpu, this_full: u64, in_charge_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, FRAME_SIZE, |c, frame| {
        if in_charge_full != 0 {
            let rider = this.wrapping_add(RIDER_OFFSET);
            c.bus.write32(this.wrapping_add(FX_VBASE), rider);
            let _ = gcall(c, RIDER_CTOR, [rider])?;
        }

        install_rider_tables(c, this, in_charge_full, frame);

        c.bus.write32(this.wrapping_add(FX_I10), 0);
        c.bus.write32(this.wrapping_add(FX_I14), 0);
        c.bus.write32(this.wrapping_add(FX_I18), 0);
        c.bus.write32(this.wrapping_add(FX_I20), 0);
        c.bus.write32(this.wrapping_add(FX_I24), 0);
        c.bus.write32(this.wrapping_add(FX_IE0), 0);
        c.bus.write32(this.wrapping_add(FX_I110), 0);
        c.bus.write32(this.wrapping_add(FX_F8), FX_F8_BITS);
        c.bus.write32(this.wrapping_add(FX_IC), 1);
        c.bus.write32(this.wrapping_add(FX_I60), 1);

        let emitter_pool = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [EMITTER_POOL_SIZE, EMITTER_NAME, 0, 0],
        )?;
        c.bus.write32(emitter_pool, EMITTER_COUNT);
        let emitter_array = emitter_pool.wrapping_add(EMITTER_ARRAY_OFFSET);
        let mut elem = emitter_array;
        for i in 0..EMITTER_COUNT {
            let _ = gcall(c, EMITTER_CTOR, [elem])?;
            elem = elem.wrapping_add(EMITTER_STRIDE);
            if i + 1 < EMITTER_COUNT && event_due(c) {
                deliver_event_here(c, EMITTER_LOOP_HEAD);
            }
        }
        c.bus.write32(this.wrapping_add(FX_EM), emitter_array);

        let spray = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [SPRAY_DATA_SIZE, SPRAY_DATA_NAME, 0, 0],
        )?;
        c.bus.write32(this.wrapping_add(FX_P2C), spray);
        let mut block = spray;
        for b in &SPRAY_BLOCKS {
            write_spray_block(c, block, b);
            block = block.wrapping_add(SPRAY_STRIDE);
        }

        c.f[12] = F12_LEFTOVER;
        c.f[13] = F13_LEFTOVER;
        let bone = gcall(c, OPERATOR_NEW_NAMED, [BONE_SIZE, BONE_NAME, 0, 0])?;
        c.bus.write32(this.wrapping_add(FX_BONE), bone);

        let _ = call_full(c, CONFIGURE_FOR_RIDER, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SETUP_EMITTERS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SPRAY_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })?;
    Ok(this_full)
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_dynamic_spray_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002d_e4a8, a_dynamic_spray_fx_ctor, "cDynamicSprayFX_ctor")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_16`).
    const GATE: u32 = DATA + 0x3e80;
    const MAGIC: u32 = 0x5e27_0020;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x174_0000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    /// The gp-relative `.sdata` literal words read by the old body (`gp - 0x3bd8..0x3b8c`).
    const GP_LITERALS: [(u32, u32); 20] = [
        (0x3bd8, 0x3f19_999a),
        (0x3bd4, 0x3ecc_cccd),
        (0x3bd0, 0xc53b_8000),
        (0x3bcc, 0x3ca3_d70a),
        (0x3bc8, 0x3f99_999a),
        (0x3bc4, 0x3e19_999a),
        (0x3bc0, 0x3e99_999a),
        (0x3bbc, 0xc51c_4000),
        (0x3bb8, 0x3e4c_cccd),
        (0x3bb4, 0x3df5_c28f),
        (0x3bb0, 0x3f8c_cccd),
        (0x3bac, 0x3ee6_6666),
        (0x3ba8, 0x3da3_d70a),
        (0x3ba4, 0xc49c_4000),
        (0x3ba0, 0x3f26_6666),
        (0x3b9c, 0x3f4c_cccd),
        (0x3b98, 0x3fe0_0054),
        (0x3b94, 0x3eb3_3333),
        (0x3b90, 0x3727_c5ac),
        (0x3b8c, 0x424c_e148),
    ];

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! gated_fake {
        ($name:ident, $addr:expr, $slot:path, $gen:path;) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    gated_fake!(
        fake_rider_ctor,
        0x0011_b698,
        ssx3_ee::s00::OVERRIDE_0011B698,
        ssx3_ee::s00::f_0011b698__generated;
    );
    gated_fake!(
        fake_operator_new_named,
        0x0031_7e30,
        ssx3_ee::s10::OVERRIDE_00317E30,
        ssx3_ee::s10::f_00317e30__generated;
    );
    gated_fake!(
        fake_emitter_ctor,
        0x0037_14b8,
        ssx3_ee::s12::OVERRIDE_003714B8,
        ssx3_ee::s12::f_003714b8__generated;
    );
    gated_fake!(
        fake_configure_for_rider,
        0x002e_26b8,
        ssx3_ee::s09::OVERRIDE_002E26B8,
        ssx3_ee::s09::f_002e26b8__generated;
    );
    gated_fake!(
        fake_setup_emitters,
        0x002d_f448,
        ssx3_ee::s09::OVERRIDE_002DF448,
        ssx3_ee::s09::f_002df448__generated;
    );
    gated_fake!(
        fake_spray_reset,
        0x002d_f3b0,
        ssx3_ee::s09::OVERRIDE_002DF3B0,
        ssx3_ee::s09::f_002df3b0__generated;
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B698),
                fake_rider_ctor,
                prev_cell(fake_rider_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003714B8),
                fake_emitter_ctor,
                prev_cell(fake_emitter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E26B8),
                fake_configure_for_rider,
                prev_cell(fake_configure_for_rider),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DF448),
                fake_setup_emitters,
                prev_cell(fake_setup_emitters),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DF3B0),
                fake_spray_reset,
                prev_cell(fake_spray_reset),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_dynamic_spray_fx_ctor(c: &mut Cpu) {
        ssx3_ee::s09::f_002de4a8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dynamic_spray_fx_ctor(c: &mut Cpu) {
        a_dynamic_spray_fx_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: inCharge zero copies/patches both vtable tables into the scratch frame and
    // repoints `+0x6e8`/`+0x6c0`, while inCharge 1, 2, all-ones, high-only and noncanonical
    // values construct the rider at `this + 0x130`, write `vbase` and keep the static hooks;
    // four virtual-base choices exercise zero/positive/negative patch deltas; the ten emitter
    // constructors, the three allocations, the ten spray blocks (with the twenty gp-relative
    // literal words seeded to their real ELF bits) and the three final calls all run; the whole
    // noncanonical `this` is returned. Not reached: callee unwinds and event delivery at the
    // copy/emitter loop back edges (the 60 Hz fixture has no due event).

    #[test]
    fn dynamic_spray_fx_ctor_boundary() {
        fakes::boundary_mapped(
            old_dynamic_spray_fx_ctor,
            new_dynamic_spray_fx_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_e4a8);
                let this = F + 0x1000;
                fill(c, &mut r, F + 0x0200, 0x18000 / 4);
                fill(c, &mut r, DYNAMIC_TABLE_A, 0x48 / 4);
                fill(c, &mut r, DYNAMIC_TABLE_B, 0xb0 / 4);
                for (offset, bits) in GP_LITERALS {
                    c.bus.write32(GAME_GP.wrapping_sub(offset), bits);
                }
                let vbase = match (seed / 8) % 4 {
                    0 => this + RIDER_OFFSET,
                    1 => F + 0x0800,
                    2 => F + 0x2100,
                    _ => F + 0x3000,
                };
                c.bus.write32(this, vbase);
                let in_charge = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 1u64 << 32,
                    5 => 0xdead_beef_0000_0002,
                    6 => 0,
                    _ => full64(&mut r) | 1,
                };
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = in_charge;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[15] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}

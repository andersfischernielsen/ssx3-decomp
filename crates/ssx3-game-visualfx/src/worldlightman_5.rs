//! `worldlightman_5` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-5`): the first half of the attached-emitter type-table
//! static initialiser from `src/visualfx/worldlightman.cpp`.
//!
//! `AttachedEmitterTypeData_InitPart1` (`0x002f83b0`) fills types 0..9 of the
//! `tAttachedEmitterTypeData` array whose pointer sits at `gp + 0xac0`. Each type is `0x110`
//! bytes (68 words: 54 `particle` fields then 14 emitter fields). The table stays in guest RAM
//! at its real layout and is written through the named field offsets below. The old body
//! loaded its float constants from `gp - 0x3770 .. gp - 0x370c` (`.lit4`) and stored each
//! word directly; the typed body embeds the exact 32-bit words and stores all 68 fields of
//! each type in field order (the old store order differed only because constants were kept in
//! registers; the addresses are distinct and there are no intervening reads or calls).
//! `v0` is the whole sign-extended base pointer loaded from `gp + 0xac0`.
//!
//! Not reproduced on purpose: cycle charges; the `0x10`-byte stack frame and the saved `f20`/
//! `f21` pairs; FPU/GPR scratch leftovers and the intermediate `.lit4` loads. Kernel services:
//! none.

use crate::abi::ret;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp + 0xac0`: `cAttachedEmitterFX_mEmitterDataArray` pointer.
const GP_TYPE_DATA_ARRAY: u32 = 0xac0;
/// Size of one `tAttachedEmitterTypeData` record and the number of types filled here.
const ETD_STRIDE: u32 = 0x110;
const ETD_TYPE_COUNT: usize = 10;

// `tAttachedEmitterTypeData.particle` field offsets (54 words, `0x00..0xd4`).
const ETD_NUM_PARTICLES: u32 = 0x00;
const ETD_NUM_BLUR: u32 = 0x04;
const ETD_DURATION: u32 = 0x08;
const ETD_DAMP: u32 = 0x0c;
const ETD_SIZE: u32 = 0x10;
const ETD_LIFE: u32 = 0x14;
const ETD_SIZE_R: u32 = 0x18;
const ETD_LIFE_R: u32 = 0x1c;
const ETD_BLUR_STEP: u32 = 0x20;
const ETD_PARTICLE_OFF_X: u32 = 0x24;
const ETD_PARTICLE_OFF_Y: u32 = 0x28;
const ETD_PARTICLE_OFF_Z: u32 = 0x2c;
const ETD_R0_X: u32 = 0x30;
const ETD_R0_Y: u32 = 0x34;
const ETD_R0_Z: u32 = 0x38;
const ETD_R1_X: u32 = 0x3c;
const ETD_R1_Y: u32 = 0x40;
const ETD_R1_Z: u32 = 0x44;
const ETD_VEL_X: u32 = 0x48;
const ETD_VEL_Y: u32 = 0x4c;
const ETD_VEL_Z: u32 = 0x50;
const ETD_R0_V_X: u32 = 0x54;
const ETD_R0_V_Y: u32 = 0x58;
const ETD_R0_V_Z: u32 = 0x5c;
const ETD_R1_V_X: u32 = 0x60;
const ETD_R1_V_Y: u32 = 0x64;
const ETD_R1_V_Z: u32 = 0x68;
const ETD_R2_V_X: u32 = 0x6c;
const ETD_R2_V_Y: u32 = 0x70;
const ETD_R2_V_Z: u32 = 0x74;
const ETD_FORCE_X: u32 = 0x78;
const ETD_FORCE_Y: u32 = 0x7c;
const ETD_FORCE_Z: u32 = 0x80;
const ETD_START_COL_A: u32 = 0x84;
const ETD_START_COL_R: u32 = 0x88;
const ETD_START_COL_G: u32 = 0x8c;
const ETD_START_COL_B: u32 = 0x90;
const ETD_END_COL_A: u32 = 0x94;
const ETD_END_COL_R: u32 = 0x98;
const ETD_END_COL_G: u32 = 0x9c;
const ETD_END_COL_B: u32 = 0xa0;
const ETD_R0_A: u32 = 0xa4;
const ETD_R0_R: u32 = 0xa8;
const ETD_R0_G: u32 = 0xac;
const ETD_R0_B: u32 = 0xb0;
const ETD_R1_A: u32 = 0xb4;
const ETD_R1_R: u32 = 0xb8;
const ETD_R1_G: u32 = 0xbc;
const ETD_R1_B: u32 = 0xc0;
const ETD_TEXTURE_ID: u32 = 0xc4;
const ETD_BLEND_MODE: u32 = 0xc8;
const ETD_SIZE_FINAL: u32 = 0xcc;
const ETD_NUM_FLIP_TEXTURES: u32 = 0xd0;
const ETD_FLIP_TEXTURE_RATE: u32 = 0xd4;

// `tAttachedEmitterTypeData` outer field offsets (14 words, `0xd8..0x10c`).
const ETD_VEL_SCALE: u32 = 0xd8;
const ETD_NRM_SCALE: u32 = 0xdc;
const ETD_NRM_SPEED_SCALE: u32 = 0xe0;
const ETD_OFF_X: u32 = 0xe4;
const ETD_OFF_Y: u32 = 0xe8;
const ETD_OFF_Z: u32 = 0xec;
const ETD_DIR_X: u32 = 0xf0;
const ETD_DIR_Y: u32 = 0xf4;
const ETD_DIR_Z: u32 = 0xf8;
const ETD_MIN_SPEED: u32 = 0xfc;
const ETD_MAX_SPEED: u32 = 0x100;
const ETD_CHANCE: u32 = 0x104;
const ETD_PULSE: u32 = 0x108;
const ETD_PULSE_RATE: u32 = 0x10c;

// --- Table data. -------------------------------------------------------------------------------

/// `tAttachedEmitterTypeData.particle`: integer fields and IEEE-754 float bit patterns.
#[derive(Clone, Copy)]
struct EmitterParticle {
    num_particles: u32,
    num_blur: u32,
    duration: u32,
    damp: u32,
    size: u32,
    life: u32,
    size_r: u32,
    life_r: u32,
    blur_step: u32,
    off_x: u32,
    off_y: u32,
    off_z: u32,
    r0_x: u32,
    r0_y: u32,
    r0_z: u32,
    r1_x: u32,
    r1_y: u32,
    r1_z: u32,
    vel_x: u32,
    vel_y: u32,
    vel_z: u32,
    r0_vx: u32,
    r0_vy: u32,
    r0_vz: u32,
    r1_vx: u32,
    r1_vy: u32,
    r1_vz: u32,
    r2_vx: u32,
    r2_vy: u32,
    r2_vz: u32,
    force_x: u32,
    force_y: u32,
    force_z: u32,
    start_col_a: u32,
    start_col_r: u32,
    start_col_g: u32,
    start_col_b: u32,
    end_col_a: u32,
    end_col_r: u32,
    end_col_g: u32,
    end_col_b: u32,
    r0_a: u32,
    r0_r: u32,
    r0_g: u32,
    r0_b: u32,
    r1_a: u32,
    r1_r: u32,
    r1_g: u32,
    r1_b: u32,
    texture_id: u32,
    blend_mode: u32,
    size_final: u32,
    num_flip_textures: u32,
    flip_texture_rate: u32,
}

/// One `tAttachedEmitterTypeData` record: the particle fields plus the emitter fields.
#[derive(Clone, Copy)]
struct EmitterTypeData {
    particle: EmitterParticle,
    vel_scale: u32,
    nrm_scale: u32,
    nrm_speed_scale: u32,
    off_x: u32,
    off_y: u32,
    off_z: u32,
    dir_x: u32,
    dir_y: u32,
    dir_z: u32,
    min_speed: u32,
    max_speed: u32,
    chance: u32,
    pulse: u32,
    pulse_rate: u32,
}

/// The defaults for types 0..9 in table order.
const ETD_TYPES: [EmitterTypeData; 10] = [
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 1,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x42200000,
            life: 0x3f800000,
            size_r: 0x00000000,
            life_r: 0x00000000,
            blur_step: 0x00000000,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x43160000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x43160000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x43160000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x00000000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3f800000,
            start_col_g: 0x3f800000,
            start_col_b: 0x3f800000,
            end_col_a: 0x3f800000,
            end_col_r: 0x3f800000,
            end_col_g: 0x3f800000,
            end_col_b: 0x3f800000,
            r0_a: 0x00000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 5,
            blend_mode: 1,
            size_final: 0x41a00000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f800000,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0x00000000,
        off_y: 0x00000000,
        off_z: 0x00000000,
        dir_x: 0x00000000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 1,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3fc00000,
            size: 0x428c0000,
            life: 0x3e800000,
            size_r: 0x42480000,
            life_r: 0x00000000,
            blur_step: 0x00000000,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x41200000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x41200000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x42c80000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x42c80000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x42c80000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x44d34000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3f800000,
            start_col_g: 0x3f800000,
            start_col_b: 0x3f800000,
            end_col_a: 0x00000000,
            end_col_r: 0x3f800000,
            end_col_g: 0x00000000,
            end_col_b: 0x00000000,
            r0_a: 0x00000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 24,
            blend_mode: 0,
            size_final: 0x00000000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f800000,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0x40400000,
        off_y: 0x00000000,
        off_z: 0x40400000,
        dir_x: 0x00000000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 1,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x41f00000,
            life: 0x3e28f862,
            size_r: 0x00000000,
            life_r: 0x00000000,
            blur_step: 0x00000000,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x42480000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x42c80000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x42c80000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x4423c000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3f800000,
            start_col_g: 0x3f800000,
            start_col_b: 0x3f800000,
            end_col_a: 0x00000000,
            end_col_r: 0x3f800000,
            end_col_g: 0x00000000,
            end_col_b: 0x00000000,
            r0_a: 0x00000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 24,
            blend_mode: 0,
            size_final: 0x00000000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f800000,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0x41200000,
        off_y: 0x00000000,
        off_z: 0x00000000,
        dir_x: 0x00000000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 1,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x425e3542,
            life: 0x3dcccccd,
            size_r: 0x00000000,
            life_r: 0x00000000,
            blur_step: 0x00000000,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x42480000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x43fa0000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x43fa0000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0xc3480000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3f800000,
            start_col_g: 0x3e4ccccd,
            start_col_b: 0x3e4ccccd,
            end_col_a: 0x00000000,
            end_col_r: 0x3f800000,
            end_col_g: 0x3e4ccccd,
            end_col_b: 0x3e4ccccd,
            r0_a: 0x00000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 24,
            blend_mode: 0,
            size_final: 0x00000000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f800000,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0x41200000,
        off_y: 0x00000000,
        off_z: 0x00000000,
        dir_x: 0x00000000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 2,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x42c80000,
            life: 0x3ecccccd,
            size_r: 0x00000000,
            life_r: 0x00000000,
            blur_step: 0x00000000,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x42c80000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x42c80000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x42c80000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x43fa0000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3f800000,
            start_col_g: 0x3f800000,
            start_col_b: 0x3f800000,
            end_col_a: 0x00000000,
            end_col_r: 0x3f800000,
            end_col_g: 0x00000000,
            end_col_b: 0x00000000,
            r0_a: 0x00000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 24,
            blend_mode: 0,
            size_final: 0x42200000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3fa00000,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0x00000000,
        off_y: 0x41000000,
        off_z: 0x00000000,
        dir_x: 0x00000000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 1,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3fc00000,
            size: 0x41200000,
            life: 0x3f000000,
            size_r: 0x00000000,
            life_r: 0x00000000,
            blur_step: 0x00000000,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x42200000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x42200000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x42200000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x43fa0000,
            start_col_a: 0x3f7fbe77,
            start_col_r: 0x3ecc8b44,
            start_col_g: 0x3ecccccd,
            start_col_b: 0x3ecccccd,
            end_col_a: 0x00000000,
            end_col_r: 0x3dca3d71,
            end_col_g: 0x3deb851f,
            end_col_b: 0x3ddc28f6,
            r0_a: 0x00000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 25,
            blend_mode: 1,
            size_final: 0x42f00000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f4ccccd,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0x00000000,
        off_y: 0x40e00000,
        off_z: 0x00000000,
        dir_x: 0x00000000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 2,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x41c00000,
            life: 0x3dcccccd,
            size_r: 0x40c00000,
            life_r: 0x3dcccccd,
            blur_step: 0x3db851ec,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x00000000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x00000000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x00000000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x00000000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3d3851ec,
            start_col_g: 0x3c0f5c29,
            start_col_b: 0x3f800000,
            end_col_a: 0x00000000,
            end_col_r: 0x3f800000,
            end_col_g: 0x3f777cee,
            end_col_b: 0x3f800000,
            r0_a: 0x3f000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 5,
            blend_mode: 0,
            size_final: 0x00000000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f99999a,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0xc1ac0000,
        off_y: 0xc15c0000,
        off_z: 0xc1ac0000,
        dir_x: 0xc3ba6000,
        dir_y: 0x00000000,
        dir_z: 0xc0400000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x00000000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 2,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x41c00000,
            life: 0x3dcccccd,
            size_r: 0x40c00000,
            life_r: 0x3dcccccd,
            blur_step: 0x3db851ec,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x00000000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x00000000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x00000000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x00000000,
            r1_vy: 0x00000000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x00000000,
            r2_vz: 0x00000000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x00000000,
            start_col_a: 0x3f800000,
            start_col_r: 0x3d3851ec,
            start_col_g: 0x3c0f5c29,
            start_col_b: 0x3f800000,
            end_col_a: 0x00000000,
            end_col_r: 0x3f800000,
            end_col_g: 0x3f777cee,
            end_col_b: 0x3f800000,
            r0_a: 0x3f000000,
            r0_r: 0x00000000,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 5,
            blend_mode: 0,
            size_final: 0x00000000,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f99999a,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0xc1ac0000,
        off_y: 0x41820000,
        off_z: 0xc1ac0000,
        dir_x: 0xc3ba6000,
        dir_y: 0x00000000,
        dir_z: 0xc0400000,
        min_speed: 0x00000000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x425a0000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 3,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x40df3b79,
            life: 0x3dcccccd,
            size_r: 0x40c6a7f0,
            life_r: 0x3dcccccd,
            blur_step: 0x3c23d70a,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x40c00000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x40c00000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x00000000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x42af0000,
            r1_vy: 0x00000000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x43870000,
            r2_vz: 0x00000000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x00000000,
            start_col_a: 0x3f6c9ba6,
            start_col_r: 0x3f800000,
            start_col_g: 0x3f800000,
            start_col_b: 0x3ed9374c,
            end_col_a: 0x00000000,
            end_col_r: 0x3f6f8d50,
            end_col_g: 0x00000000,
            end_col_b: 0x00000000,
            r0_a: 0x00000000,
            r0_r: 0x3deb851f,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 5,
            blend_mode: 0,
            size_final: 0x41a4cccd,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f99999a,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0xc21e0000,
        off_y: 0x00000000,
        off_z: 0xc1ac0000,
        dir_x: 0xc3c52000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x00000000,
        max_speed: 0x42dc0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
    EmitterTypeData {
        particle: EmitterParticle {
            num_particles: 8,
            num_blur: 0,
            duration: 0xbf800000,
            damp: 0x3f800000,
            size: 0x40df3b79,
            life: 0x3e4ccccd,
            size_r: 0x40c6a7f0,
            life_r: 0x3e4ccccd,
            blur_step: 0x3c23d70a,
            off_x: 0x00000000,
            off_y: 0x00000000,
            off_z: 0x00000000,
            r0_x: 0x40c00000,
            r0_y: 0x00000000,
            r0_z: 0x00000000,
            r1_x: 0x00000000,
            r1_y: 0x40c00000,
            r1_z: 0x00000000,
            vel_x: 0x00000000,
            vel_y: 0x00000000,
            vel_z: 0x00000000,
            r0_vx: 0x00000000,
            r0_vy: 0x00000000,
            r0_vz: 0x00000000,
            r1_vx: 0x42af0000,
            r1_vy: 0x00000000,
            r1_vz: 0x00000000,
            r2_vx: 0x00000000,
            r2_vy: 0x43870000,
            r2_vz: 0x00000000,
            force_x: 0x00000000,
            force_y: 0x00000000,
            force_z: 0x00000000,
            start_col_a: 0x3f6c9ba6,
            start_col_r: 0x3f800000,
            start_col_g: 0x3f800000,
            start_col_b: 0x3ed9374c,
            end_col_a: 0x00000000,
            end_col_r: 0x3f6f8d50,
            end_col_g: 0x00000000,
            end_col_b: 0x00000000,
            r0_a: 0x00000000,
            r0_r: 0x3deb851f,
            r0_g: 0x00000000,
            r0_b: 0x00000000,
            r1_a: 0x00000000,
            r1_r: 0x00000000,
            r1_g: 0x00000000,
            r1_b: 0x00000000,
            texture_id: 5,
            blend_mode: 0,
            size_final: 0x41a4cccd,
            num_flip_textures: 1,
            flip_texture_rate: 0x41a00000,
        },
        vel_scale: 0x3f99999a,
        nrm_scale: 0x00000000,
        nrm_speed_scale: 0x00000000,
        off_x: 0xc21e0000,
        off_y: 0x00000000,
        off_z: 0xc1ac0000,
        dir_x: 0xc3c52000,
        dir_y: 0x00000000,
        dir_z: 0x00000000,
        min_speed: 0x42dc0000,
        max_speed: 0x430c0000,
        chance: 0x3f800000,
        pulse: 0x3f800000,
        pulse_rate: 0x3f800000,
    },
];

// --- Helpers. ----------------------------------------------------------------------------------

fn write_entry(c: &mut Cpu, base: u32, entry: &EmitterTypeData) {
    let p = &entry.particle;
    let words = [
        (ETD_NUM_PARTICLES, p.num_particles),
        (ETD_NUM_BLUR, p.num_blur),
        (ETD_DURATION, p.duration),
        (ETD_DAMP, p.damp),
        (ETD_SIZE, p.size),
        (ETD_LIFE, p.life),
        (ETD_SIZE_R, p.size_r),
        (ETD_LIFE_R, p.life_r),
        (ETD_BLUR_STEP, p.blur_step),
        (ETD_PARTICLE_OFF_X, p.off_x),
        (ETD_PARTICLE_OFF_Y, p.off_y),
        (ETD_PARTICLE_OFF_Z, p.off_z),
        (ETD_R0_X, p.r0_x),
        (ETD_R0_Y, p.r0_y),
        (ETD_R0_Z, p.r0_z),
        (ETD_R1_X, p.r1_x),
        (ETD_R1_Y, p.r1_y),
        (ETD_R1_Z, p.r1_z),
        (ETD_VEL_X, p.vel_x),
        (ETD_VEL_Y, p.vel_y),
        (ETD_VEL_Z, p.vel_z),
        (ETD_R0_V_X, p.r0_vx),
        (ETD_R0_V_Y, p.r0_vy),
        (ETD_R0_V_Z, p.r0_vz),
        (ETD_R1_V_X, p.r1_vx),
        (ETD_R1_V_Y, p.r1_vy),
        (ETD_R1_V_Z, p.r1_vz),
        (ETD_R2_V_X, p.r2_vx),
        (ETD_R2_V_Y, p.r2_vy),
        (ETD_R2_V_Z, p.r2_vz),
        (ETD_FORCE_X, p.force_x),
        (ETD_FORCE_Y, p.force_y),
        (ETD_FORCE_Z, p.force_z),
        (ETD_START_COL_A, p.start_col_a),
        (ETD_START_COL_R, p.start_col_r),
        (ETD_START_COL_G, p.start_col_g),
        (ETD_START_COL_B, p.start_col_b),
        (ETD_END_COL_A, p.end_col_a),
        (ETD_END_COL_R, p.end_col_r),
        (ETD_END_COL_G, p.end_col_g),
        (ETD_END_COL_B, p.end_col_b),
        (ETD_R0_A, p.r0_a),
        (ETD_R0_R, p.r0_r),
        (ETD_R0_G, p.r0_g),
        (ETD_R0_B, p.r0_b),
        (ETD_R1_A, p.r1_a),
        (ETD_R1_R, p.r1_r),
        (ETD_R1_G, p.r1_g),
        (ETD_R1_B, p.r1_b),
        (ETD_TEXTURE_ID, p.texture_id),
        (ETD_BLEND_MODE, p.blend_mode),
        (ETD_SIZE_FINAL, p.size_final),
        (ETD_NUM_FLIP_TEXTURES, p.num_flip_textures),
        (ETD_FLIP_TEXTURE_RATE, p.flip_texture_rate),
        (ETD_VEL_SCALE, entry.vel_scale),
        (ETD_NRM_SCALE, entry.nrm_scale),
        (ETD_NRM_SPEED_SCALE, entry.nrm_speed_scale),
        (ETD_OFF_X, entry.off_x),
        (ETD_OFF_Y, entry.off_y),
        (ETD_OFF_Z, entry.off_z),
        (ETD_DIR_X, entry.dir_x),
        (ETD_DIR_Y, entry.dir_y),
        (ETD_DIR_Z, entry.dir_z),
        (ETD_MIN_SPEED, entry.min_speed),
        (ETD_MAX_SPEED, entry.max_speed),
        (ETD_CHANCE, entry.chance),
        (ETD_PULSE, entry.pulse),
        (ETD_PULSE_RATE, entry.pulse_rate),
    ];
    for (offset, word) in words {
        c.sw(base.wrapping_add(offset), word as u64);
    }
}

// --- AttachedEmitterTypeData_InitPart1 (0x002f83b0). -------------------------------------------

/// `void AttachedEmitterTypeData_InitPart1(void)` (0x002f83b0): fill types 0..9 of
/// `cAttachedEmitterFX_mEmitterDataArray` (`gp + 0xac0`) with their static defaults. Returns
/// the whole sign-extended table pointer the old body left in `v0`.
pub fn attached_emitter_type_data_init_part1(c: &mut Cpu) -> u64 {
    let base = c.lw((c.g[GP][0] as u32).wrapping_add(GP_TYPE_DATA_ARRAY));
    let base32 = base as u32;
    for i in 0..ETD_TYPE_COUNT {
        let entry_base = base32.wrapping_add((i as u32).wrapping_mul(ETD_STRIDE));
        write_entry(c, entry_base, &ETD_TYPES[i]);
    }
    base
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn a_attached_emitter_type_data_init_part1(c: &mut Cpu) {
    adapt(c, e_attached_emitter_type_data_init_part1)
}

fn e_attached_emitter_type_data_init_part1(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(attached_emitter_type_data_init_part1(c)))
}

/// The replacements of this unit: (address, adapter, name).
/// AttachedEmitterTypeData_InitPart1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_type_data_init_part1(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f83b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_type_data_init_part1)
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
        let v = attached_emitter_type_data_init_part1(c);
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002f_83b0,
    a_attached_emitter_type_data_init_part1,
    "AttachedEmitterTypeData_InitPart1",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_5`).
    const GATE: u32 = DATA + 0x3f70;
    const MAGIC: u32 = 0x5e27_002f;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const TABLE: u32 = FIX + 0x1000;
    const ENTRY: u32 = 0x002f_83b0;

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- AttachedEmitterTypeData_InitPart1 (0x002f83b0). ---------------------------------------
    // Leaf, no branches. The 16-seed fixture loads the ELF image for the 26 gp-relative `.lit4`
    // constants the old body reads, points `gp + 0xac0` at a seed-shifted table in the private
    // range and fills all 680 table words randomly, so every default word is observed; the
    // table pointer is returned to RESULT (whole 64-bit v0). Callee unwind is not applicable.

    fn new_init_part1(c: &mut Cpu) {
        a_attached_emitter_type_data_init_part1(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn attached_emitter_type_data_init_part1_boundary() {
        fakes::boundary_mapped(
            new_init_part1,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed);
                elf_image(c);
                // Populate GP-relative operands from the existing record fields.
                crate::difftest::put_words(
                    c,
                    0x0049_f980,
                    &[
                        ETD_TYPES[1].particle.force_z,
                        ETD_TYPES[2].particle.life,
                        ETD_TYPES[2].particle.force_z,
                        ETD_TYPES[3].particle.life,
                        ETD_TYPES[3].particle.size,
                        ETD_TYPES[3].particle.start_col_g,
                        ETD_TYPES[4].particle.life,
                        ETD_TYPES[5].particle.end_col_g,
                        ETD_TYPES[5].particle.start_col_a,
                        ETD_TYPES[5].particle.start_col_r,
                        ETD_TYPES[5].particle.end_col_r,
                        ETD_TYPES[5].particle.end_col_b,
                        ETD_TYPES[5].vel_scale,
                        ETD_TYPES[6].particle.blur_step,
                        ETD_TYPES[6].vel_scale,
                        ETD_TYPES[6].particle.start_col_r,
                        ETD_TYPES[6].particle.start_col_g,
                        ETD_TYPES[6].particle.end_col_g,
                        ETD_TYPES[6].dir_x,
                        ETD_TYPES[8].particle.size,
                        ETD_TYPES[8].particle.size_r,
                        ETD_TYPES[8].particle.blur_step,
                        ETD_TYPES[8].particle.start_col_a,
                        ETD_TYPES[8].particle.start_col_b,
                        ETD_TYPES[8].particle.end_col_r,
                        ETD_TYPES[8].particle.size_final,
                        ETD_TYPES[8].dir_x,
                    ],
                );
                c.g[GP][0] = GAME_GP as u64;
                let table = TABLE + 0x40 * (seed % 16);
                c.bus.write32(GAME_GP + GP_TYPE_DATA_ARRAY, table);
                fill(c, &mut r, table, ETD_TYPE_COUNT as u32 * ETD_STRIDE / 4);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

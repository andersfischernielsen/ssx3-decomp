//! `src/sound/ps2soundman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_9988,
        snd_play_params_set_radius_vanish,
        "SndPlayParams_SetRadiusVanish",
    ),
    (0x002a_9350, snd_play_params_ctor, "SndPlayParams_ctor"),
    (
        0x002a_97c0,
        snd_play_params_dtor_ported,
        "SndPlayParams_dtor",
    ),
];

/// Direct calls through the generated function (which dispatches into the
/// replacement when one is installed).
pub(crate) mod callee {}

/// `cSndPlayOpts::cSndPlayOpts(this, inchrg, heap)` (`SndPlayParams_ctor`,
/// 0x2a9350, frame 0x50): constructs the sound-manager ref at +0x88 when
/// `inchrg` is set, points the object's vtable at its (stack copy of the)
/// 0x483be0 table when not, then allocates the play-option arrays (current
/// 0x60 bytes, nine 0x10-byte per-depth arrays, the 0x40 envelope array, five
/// more 0x10 arrays), pushes one level (`depth` +0x1c from -1 to 0), seeds its
/// fields (volume 127, envelope 100/90/50, ...), runs `SNDplaysetdef` on the
/// level's descriptor, copies the result back into the object's current
/// options (+4..+0x1c) and pops the level.
pub fn snd_play_params_ctor(c: &mut Cpu) {
    guest(c, |c| {
        'b_2a9380: {
            c.cycles += 8;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S0][0] = c.g[A1][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.g[S1][0] = c.g[A0][0];
            let t = c.g[S0][0] == 0u64;
            c.g[A1][0] = c.g[A2][0];
            if t {
                break 'b_2a9380;
            } else {
                c.cycles += 4;
                c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x88));
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x002a9380);
                c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                Callee {
                    addr: 0x002ade88,
                    f: ee::s08::f_002ade88,
                }
                .call(c, 0x002a9380)?;
                break 'b_2a9380;
            }
        }
        'b_2a93d4: {
            c.cycles += 5;
            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
            c.g[V1][0] = 0x480000;
            c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3be0));
            let t = c.g[S0][0] != 0u64;
            c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A3][0]);
            if t {
                break 'b_2a93d4;
            } else {
                c.cycles += 16;
                c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x3be0));
                c.g[V0][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x18));
                c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                c.sd(c.g[SP][0] as u32, c.g[A2][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[SP][0]);
                c.g[V1][0] = c.lhu((c.g[A3][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x88));
                c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sh((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                break 'b_2a93d4;
            }
        }
        c.cycles += 251;
        c.g[V0][0] = 0xffffffffffffffff;
        c.g[A1][0] = 0x480000;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3178));
        c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
        c.g[A0][0] = 0x60;
        c.g[A2][0] = 0u64;
        c.g[A3][0] = 0u64;
        c.g[RA][0] = sx(0x002a93f8);
        c.g[S0][0] = 0x18;
        call_ptr(c, 0x00317e30, 0x002a93f8)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x20), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3188));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a9414);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9414)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x34), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3198));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a9430);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9430)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x38), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31a8));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a944c);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a944c)?;
        c.g[A1][0] = 0x4a0000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x3c), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3750));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a9468);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9468)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x60), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31b8));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a9484);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9484)?;
        c.g[A1][0] = 0x4a0000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x64), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3758));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a94a0);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a94a0)?;
        c.g[A1][0] = 0x4a0000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x68), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3760));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a94bc);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a94bc)?;
        c.g[A1][0] = 0x4a0000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3768));
        c.g[A0][0] = 0x40;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a94d8);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a94d8)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x70), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31c8));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a94f4);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a94f4)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x74), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31d8));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a9510);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9510)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x78), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31e8));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a952c);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a952c)?;
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x7c), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31f8));
        c.g[A0][0] = 0x10;
        c.g[A2][0] = 0u64;
        c.g[RA][0] = sx(0x002a9548);
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9548)?;
        c.g[A1][0] = 0x480000;
        c.g[A3][0] = 0u64;
        c.g[A0][0] = 0x10;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x80), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3208));
        c.g[RA][0] = sx(0x002a9564);
        c.g[A2][0] = 0u64;
        call_ptr(c, 0x00317e30, 0x002a9564)?;
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[A1][0] = 0u64;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x84), c.g[V0][0]);
        c.g[A2][0] = 0x8;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
        c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.mult(0, 2, 2, 16);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.ldl(3, (c.g[S1][0] as u32).wrapping_add(0xb));
        c.ldr(3, (c.g[S1][0] as u32).wrapping_add(0x4));
        c.ldl(4, (c.g[S1][0] as u32).wrapping_add(0x13));
        c.ldr(4, (c.g[S1][0] as u32).wrapping_add(0xc));
        c.ldl(7, (c.g[S1][0] as u32).wrapping_add(0x1b));
        c.ldr(7, (c.g[S1][0] as u32).wrapping_add(0x14));
        c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
        c.sdr(3, c.g[V0][0] as u32);
        c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0xf));
        c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x8));
        c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x17));
        c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x24), 0u64);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x34));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, 0u64);
        c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
        c.g[A3][0] = sx((c.g[A3][0] as u32) << 2);
        c.mult(0, 4, 4, 16);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
        c.g[V1][0] = c.lb(c.g[A0][0] as u32);
        c.sw(c.g[A3][0] as u32, c.g[V1][0]);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x3c));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, 0u64);
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[A0][0] = sx((c.g[A0][0] as u32) << 3);
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.g[RA][0] = sx(0x002a9630);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
        call_ptr(c, 0x00416210, 0x002a9630)?;
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[A0][0] = 0x64;
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
        c.g[A1][0] = 0x5a;
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[A2][0] = 0x32;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A3][0] = 0x7f;
        c.sw(c.g[V1][0] as u32, 0u64);
        c.g[T0][0] = 0x1;
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, 0u64);
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x68));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw(c.g[V1][0] as u32, 0u64);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, 0u64);
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x4), 0u64);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, c.g[A0][0]);
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A1][0]);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw((c.g[V0][0] as u32).wrapping_add(0xc), c.g[A2][0]);
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x74));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw(c.g[V1][0] as u32, 0u64);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, 0u64);
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw(c.g[V1][0] as u32, 0u64);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x78));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, c.g[A3][0]);
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x7c));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw(c.g[V1][0] as u32, c.g[T0][0]);
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
        c.mult(0, 4, 4, 16);
        c.g[RA][0] = sx(0x002a975c);
        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, 0x003ba020, 0x002a975c)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V0][0] = c.g[S1][0];
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
        c.mult(0, 4, 4, 16);
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.ldl(3, (c.g[A0][0] as u32).wrapping_add(0x7));
        c.ldr(3, c.g[A0][0] as u32);
        c.ldl(5, (c.g[A0][0] as u32).wrapping_add(0xf));
        c.ldr(5, (c.g[A0][0] as u32).wrapping_add(0x8));
        c.ldl(6, (c.g[A0][0] as u32).wrapping_add(0x17));
        c.ldr(6, (c.g[A0][0] as u32).wrapping_add(0x10));
        c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0xb));
        c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x4));
        c.sdl(5, (c.g[S1][0] as u32).wrapping_add(0x13));
        c.sdr(5, (c.g[S1][0] as u32).wrapping_add(0xc));
        c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x1b));
        c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x14));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
        c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = t;
        Ok(())
    })
}

/// `void SndPlayParams_dtor(SndPlayParams *p, int flags)` (0x002a97c0): frees the
/// pointer members (`flags` gates the sound-manager reference and the object).
/// Converted from the generated labelled-block body: every register, cycle and
/// call kept.
pub fn snd_play_params_dtor_ported(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_2a982c: {
            c.cycles += 11;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
            c.g[V1][0] = 0x480000;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3be0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S0][0] = c.g[A0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.g[S1][0] = c.g[A1][0];
            c.g[V0][0] = c.lw(c.g[S0][0] as u32);
            let t = c.g[S1][0] != 0u64;
            c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A3][0]);
            if t {
                break 'b_2a982c;
            } else {
                c.cycles += 16;
                c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x3be0));
                c.g[V0][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x18));
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                c.sd(c.g[SP][0] as u32, c.g[A2][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[SP][0]);
                c.g[V1][0] = c.lhu((c.g[A3][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x88));
                c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sh((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                break 'b_2a982c;
            }
        }
        'b_2a9844: {
            c.cycles += 3;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x20));
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                break 'b_2a9844;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9840);
                call_ptr(c, 0x00317e98, 0x002a9840)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                break 'b_2a9844;
            }
        }
        'b_2a9858: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                break 'b_2a9858;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9854);
                call_ptr(c, 0x00317e98, 0x002a9854)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                break 'b_2a9858;
            }
        }
        'b_2a986c: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                break 'b_2a986c;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9868);
                call_ptr(c, 0x00317e98, 0x002a9868)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                break 'b_2a986c;
            }
        }
        'b_2a9880: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x60));
                break 'b_2a9880;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a987c);
                call_ptr(c, 0x00317e98, 0x002a987c)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x60));
                break 'b_2a9880;
            }
        }
        'b_2a9894: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64));
                break 'b_2a9894;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9890);
                call_ptr(c, 0x00317e98, 0x002a9890)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64));
                break 'b_2a9894;
            }
        }
        'b_2a98a8: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x68));
                break 'b_2a98a8;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a98a4);
                call_ptr(c, 0x00317e98, 0x002a98a4)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x68));
                break 'b_2a98a8;
            }
        }
        'b_2a98bc: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                break 'b_2a98bc;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a98b8);
                call_ptr(c, 0x00317e98, 0x002a98b8)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                break 'b_2a98bc;
            }
        }
        'b_2a98d0: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x70));
                break 'b_2a98d0;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a98cc);
                call_ptr(c, 0x00317e98, 0x002a98cc)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x70));
                break 'b_2a98d0;
            }
        }
        'b_2a98e4: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                break 'b_2a98e4;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a98e0);
                call_ptr(c, 0x00317e98, 0x002a98e0)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                break 'b_2a98e4;
            }
        }
        'b_2a98f8: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                break 'b_2a98f8;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a98f4);
                call_ptr(c, 0x00317e98, 0x002a98f4)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                break 'b_2a98f8;
            }
        }
        'b_2a990c: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x7c));
                break 'b_2a990c;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9908);
                call_ptr(c, 0x00317e98, 0x002a9908)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x7c));
                break 'b_2a990c;
            }
        }
        'b_2a9920: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x80));
                break 'b_2a9920;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a991c);
                call_ptr(c, 0x00317e98, 0x002a991c)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x80));
                break 'b_2a9920;
            }
        }
        'b_2a9934: {
            c.cycles += 2;
            if c.g[A0][0] == 0u64 {
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x84));
                break 'b_2a9934;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9930);
                call_ptr(c, 0x00317e98, 0x002a9930)?;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x84));
                break 'b_2a9934;
            }
        }
        'b_2a9948: {
            c.cycles += 2;
            let t = c.g[A0][0] == 0u64;
            c.g[V0][0] = c.g[S1][0] & 0x2;
            if t {
                break 'b_2a9948;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9944);
                call_ptr(c, 0x00317e98, 0x002a9944)?;
                c.g[V0][0] = c.g[S1][0] & 0x2;
                break 'b_2a9948;
            }
        }
        'b_2a9960: {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.g[V0][0] = c.g[S1][0] & 0x1;
            if t {
                break 'b_2a9960;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                c.g[RA][0] = sx(0x002a995c);
                c.g[A1][0] = 0u64;
                Callee {
                    addr: 0x002adee8,
                    f: ee::s08::SoundManagerRef_dtor,
                }
                .call(c, 0x002a995c)?;
                c.g[V0][0] = c.g[S1][0] & 0x1;
                break 'b_2a9960;
            }
        }
        'b_2a9974: {
            c.cycles += 2;
            if c.g[V0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                break 'b_2a9974;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x002a9970);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00317e50, 0x002a9970)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                break 'b_2a9974;
            }
        }
        c.cycles += 4;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    /// SndPlayParams_SetRadiusVanish: random slot and tables, edge-case
    /// radii (negative, zero, -0, NaN-like) for both branches.
    #[test]
    fn snd_play_params_set_radius_vanish_matches() {
        check(
            ee::s08::f_002a9988__generated,
            snd_play_params_set_radius_vanish,
            300,
            &|c, seed| {
                let mut r = Rng(0x2a_9988 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                c.pc = 0x002a_9988;
                let params = DATA;
                c.bus.write32(params + SPP_SLOT, r.next_u32() % 16);
                c.bus.write32(params + SPP_RADII, DATA + 0x100);
                let vanish_table = if seed % 5 == 0 {
                    DATA + 0x100
                } else {
                    DATA + 0x200
                };
                c.bus.write32(params + SPP_VANISH_RADII, vanish_table);
                c.f[12] = r.edge_f32();
                c.f[13] = match seed % 3 {
                    0 => r.f32(100.0) | 0x8000_0000,
                    1 => r.f32(100.0) & 0x7fff_ffff,
                    _ => r.edge_f32(),
                };
                c.g[A0][0] = sx(params);
            },
        );
    }

    pub(crate) use crate::game::sound::soundsys::tests::oc769_install_fakes;
    pub(crate) use crate::game::sound::soundsys::tests::oc769_machine;

    pub(crate) use crate::game::sound::soundsys::tests::OC769_THIS;

    /// `SndPlayParams_ctor` with `inchrg` 1 (sound-manager ref constructed)
    /// and 0 (vtable copy on the stack, `this` pointing at a vtable slot
    /// area), a zeroed object, the fifteen allocations and the level setup
    /// (real `memset`, faked allocator and `SNDplaysetdef`), and a fake
    /// unwinding in one of the first calls.
    #[test]
    fn snd_play_params_ctor_matches() {
        oc769_install_fakes();
        check(
            ee::s08::f_002a9350__generated,
            snd_play_params_ctor,
            80,
            &|c, seed| {
                let mut r = oc769_machine(c, seed, 18);
                c.bus.write32(OC769_THIS, OC769_THIS + 0x4000);
                for i in 1..0x30 {
                    c.bus.write32(OC769_THIS + 4 * i, r.next_u32());
                }
                c.bus.write32(OC769_THIS, OC769_THIS + 0x4000);
                // The constant table the vtable copy reads.
                for i in 0..0x10 {
                    c.bus.write32(0x0048_3be0 + 4 * i, r.next_u32());
                }
                c.g[A0][0] = sx(OC769_THIS);
                c.g[A1][0] = (seed % 2) as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.pc = 0x002a_9350;
            },
        );
    }

    use crate::difftest::fakes::machine;

    pub(crate) use crate::game::sound::streamsys::tests::oc1036_gate_on;
    pub(crate) use crate::game::sound::streamsys::tests::oc1036_install;

    pub(crate) use crate::game::sound::streamsys::tests::SELF;

    #[test]
    fn snd_play_params_dtor_ported_matches() {
        const OBJ: u32 = SELF;
        const FIRST: u32 = DATA + 0x21_0000;
        const MEMBER: u32 = DATA + 0x22_0000;
        oc1036_install();
        check(
            ee::s08::f_002a97c0__generated,
            snd_play_params_dtor_ported,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_97c0, 3);
                oc1036_gate_on(c);
                c.pc = 0x002a_97c0;
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = (seed % 8) as u64;
                c.bus.write32(OBJ, FIRST);
                // The member pointers: null or a live-looking block.
                for off in [
                    0x20, 0x34, 0x38, 0x3c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80,
                    0x84,
                ] {
                    let v = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        MEMBER + off
                    };
                    c.bus.write32(OBJ + off, v);
                }
            },
        );
    }
}

// ---------------------------------------------------------------------------
// SndPlayParams_SetRadiusVanish (0x2a9988)

/// Index of the current voice slot.
pub(crate) const SPP_SLOT: u32 = 0x1c;

/// Per-slot vanish (outer) and audible (inner) radius tables.
pub(crate) const SPP_VANISH_RADII: u32 = 0x68;

pub(crate) const SPP_RADII: u32 = 0x6c;

/// The address of entry `slot` of the float table at `params + table`
/// (left in v0, the table in v1, as the original does).
pub(crate) fn spp_slot_entry(c: &mut Cpu, params: u32, table: u32) -> u32 {
    let slot = Addr(params).off(SPP_SLOT).lw(c);
    let base = Addr(params).off(table).lw(c);
    c.g[V1][0] = base;
    let entry = (slot as u32) << 2;
    let entry = entry.wrapping_add(base as u32);
    c.g[V0][0] = sx(entry);
    entry
}

/// `void SndPlayParams_SetRadiusVanish(SndPlayParams* p, float radius,
/// float vanish)` (0x2a9988): sets the current slot's radius, and its
/// vanish radius to `vanish`, or to `radius` when `vanish` is negative.
pub fn snd_play_params_set_radius_vanish(c: &mut Cpu) {
    c.cycles += 8;
    let params = r32(c, A0);
    let radius = crate::abi::farg(c, 0);
    let vanish = crate::abi::farg(c, 1);
    let zero = crate::ps2f::FpuF32::ZERO;
    crate::abi::set_fpr(c, 0, zero);
    let entry = spp_slot_entry(c, params, SPP_RADII);
    let use_radius = crate::abi::c_lt_s(c, vanish, zero);
    Addr(entry).write_fpu(c, radius);
    c.cycles += 6;
    let entry = spp_slot_entry(c, params, SPP_VANISH_RADII);
    Addr(entry).write_fpu(c, if use_radius { radius } else { vanish });
    ret(c);
}
